//! Open interest of perpetuals as tickers of their own, TradingView's way:
//! the perpetual's id and `_OI` (`BINANCE:BTCUSDT.P_OI`). Each bar opens
//! at the open interest when it starts and closes at the next bar's open
//! (the one at its end), with the high and low of the two, or of the
//! finer bars it's made from. Counted as TradingView counts them, so
//! scripts written there convert the same: Binance's and Bybit's in the
//! coin, OKX's and Hyperliquid's in dollars (`opentern_core::oi_in_usd`).
//!
//! Public endpoints, no key; terms checked Dec 2026 (`docs/notes/data.md`
//! → Open interest). How far back each keeps it:
//! - Bybit: 5m to 1D back to 2020 (`/v5/market/open-interest`).
//! - Binance: 5m to 1D, the last 30 days only (`/futures/data/openInterestHist`).
//! - OKX: 5m to 1D, the latest 1,440 of each (`/api/v5/rubik/stat/contracts/open-interest-history`).
//! - Hyperliquid: none; only the open interest now (`metaAndAssetCtxs`).
//!
//! Intervals without history (1m everywhere, all of Hyperliquid's) are
//! recorded: the open interest now, every 30 s while a chart or a script
//! follows it, into the bar it falls in, and the cache keeps them
//! (`Provider::recorded`). The cache is never thrown away for being
//! behind, since what the exchange no longer serves can't come back.

use crate::provider::{self, Error, Live, Provider, Result, num};
use opentern_core::{Bar, Symbol, Timeframe, Unit};
use std::collections::BTreeMap;
use std::time::Duration;

const DAY: i64 = 86_400_000;
/// How often the open interest now is asked for while followed.
const POLL: Duration = Duration::from_secs(30);
/// The furthest back a top-up reaches, in bars: a chart left closed for
/// longer starts again from there, leaving a gap.
const TOP_UP: i64 = 5_000;
/// Windows asked for at once.
const AT_ONCE: usize = 8;
/// 1 Jan 2020 UTC: before Bybit's open interest history starts.
const BYBIT_FROM: i64 = 1_577_836_800_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Venue {
    Binance,
    Bybit,
    Okx,
    Hyperliquid,
}

pub struct OpenInterest {
    venue: Venue,
    agent: provider::Shared,
}

/// The perpetual behind an open interest symbol (or the symbol itself).
fn perp(sym: &Symbol) -> Symbol {
    Symbol::bare(opentern_core::oi_perp(&sym.id).unwrap_or(&sym.id))
}

/// Bars from samples (time, open interest) taken every `period` ms, oldest
/// first: each opens at its sample and closes at the next one when that
/// follows straight on (at its own when there's a gap or none yet).
pub(crate) fn to_bars(samples: &[(i64, f64)], period: i64) -> Vec<Bar> {
    samples
        .iter()
        .enumerate()
        .map(|(i, &(t, v))| {
            let close = samples
                .get(i + 1)
                .filter(|(n, _)| *n == t + period)
                .map_or(v, |(_, c)| *c);
            Bar {
                time: t,
                open: v,
                high: v.max(close),
                low: v.min(close),
                close,
                volume: 0.0,
                quote_volume: None,
            }
        })
        .collect()
}

/// A bar of one reading.
fn flat(time: i64, v: f64) -> Bar {
    Bar {
        time,
        open: v,
        high: v,
        low: v,
        close: v,
        volume: 0.0,
        quote_volume: None,
    }
}

/// When the bar of `tf` holding `t` opens (UTC; weeks from Monday).
fn period_start(tf: Timeframe, t: i64) -> i64 {
    match (tf.unit, tf.millis()) {
        (Unit::Week | Unit::Month, _) | (_, None) => {
            let utc = jiff::tz::TimeZone::UTC;
            crate::resample::resample_on(&[flat(t, 0.0)], tf, &utc, crate::resample::Day::Midnight)
                .first()
                .map_or(t, |b| b.time)
        }
        (_, Some(p)) => t - t.rem_euclid(p),
    }
}

/// A Bybit reply → samples.
pub(crate) fn parse_bybit(v: &serde_json::Value) -> Result<Vec<(i64, f64)>> {
    if v["retCode"].as_i64() != Some(0) {
        return Err(Error::Bad(format!(
            "Bybit: {}",
            v["retMsg"].as_str().unwrap_or("unexpected reply")
        )));
    }
    Ok(v["result"]["list"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| Some((num(&r["timestamp"])? as i64, num(&r["openInterest"])?)))
                .collect()
        })
        .unwrap_or_default())
}

/// A Binance reply → samples (the coin: `sumOpenInterest`).
pub(crate) fn parse_binance(v: &serde_json::Value) -> Result<Vec<(i64, f64)>> {
    let Some(rows) = v.as_array() else {
        return Err(Error::Bad(format!(
            "Binance: {}",
            v["msg"].as_str().unwrap_or("unexpected reply")
        )));
    };
    Ok(rows
        .iter()
        .filter_map(|r| Some((num(&r["timestamp"])? as i64, num(&r["sumOpenInterest"])?)))
        .collect())
}

/// An OKX reply (`[ts, contracts, coins, dollars]` rows) → samples in
/// dollars.
pub(crate) fn parse_okx(v: &serde_json::Value) -> Result<Vec<(i64, f64)>> {
    if v["code"].as_str() != Some("0") {
        return Err(Error::Bad(format!(
            "OKX: {}",
            v["msg"].as_str().unwrap_or("unexpected reply")
        )));
    }
    Ok(v["data"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| Some((num(r.get(0)?)? as i64, num(r.get(3)?)?)))
                .collect()
        })
        .unwrap_or_default())
}

impl OpenInterest {
    /// The source for an open interest symbol; None for any other.
    pub fn for_symbol(sym: &Symbol) -> Option<OpenInterest> {
        let perp = opentern_core::oi_perp(&sym.id)?;
        let venue = match perp.split_once(':')?.0 {
            "BINANCE" => Venue::Binance,
            "BYBIT" => Venue::Bybit,
            "OKX" => Venue::Okx,
            "HYPERLIQUID" => Venue::Hyperliquid,
            _ => return None,
        };
        Some(OpenInterest {
            venue,
            agent: provider::Shared,
        })
    }

    /// The exchange's name for an interval it keeps history of.
    fn interval(&self, tf: Timeframe) -> Option<&'static str> {
        let key = (tf.unit, tf.count);
        Some(match self.venue {
            Venue::Bybit => match key {
                (Unit::Minute, 5) => "5min",
                (Unit::Minute, 15) => "15min",
                (Unit::Minute, 30) => "30min",
                (Unit::Hour, 1) => "1h",
                (Unit::Hour, 4) => "4h",
                (Unit::Day, 1) => "1d",
                _ => return None,
            },
            Venue::Binance => match key {
                (Unit::Minute, 5) => "5m",
                (Unit::Minute, 15) => "15m",
                (Unit::Minute, 30) => "30m",
                (Unit::Hour, 1) => "1h",
                (Unit::Hour, 2) => "2h",
                (Unit::Hour, 4) => "4h",
                (Unit::Hour, 6) => "6h",
                (Unit::Hour, 12) => "12h",
                (Unit::Day, 1) => "1d",
                _ => return None,
            },
            Venue::Okx => match key {
                (Unit::Minute, 5) => "5m",
                (Unit::Minute, 15) => "15m",
                (Unit::Minute, 30) => "30m",
                (Unit::Hour, 1) => "1H",
                (Unit::Hour, 2) => "2H",
                (Unit::Hour, 4) => "4H",
                (Unit::Hour, 6) => "6Hutc",
                (Unit::Hour, 12) => "12Hutc",
                (Unit::Day, 1) => "1Dutc",
                _ => return None,
            },
            Venue::Hyperliquid => return None,
        })
    }

    /// Months are made from days.
    fn monthly(&self, tf: Timeframe) -> bool {
        tf.unit == Unit::Month && tf.count == 1 && self.interval(day()).is_some()
    }

    /// Samples per request.
    fn page(&self) -> i64 {
        match self.venue {
            Venue::Bybit => 200,
            Venue::Binance => 500,
            Venue::Okx => 100,
            Venue::Hyperliquid => 1,
        }
    }

    /// The oldest sample the exchange still serves at `period`.
    fn earliest(&self, period: i64, now: i64) -> i64 {
        match self.venue {
            // "Only the data of the latest 1 month is available."
            Venue::Binance => now - 30 * DAY + 3_600_000,
            // "The latest 1,440 data entries."
            Venue::Okx => now - 1_439 * period,
            // Back to 2020 (BTCUSDT's starts 5 Aug 2020): nothing earlier
            // to page through.
            Venue::Bybit => BYBIT_FROM,
            Venue::Hyperliquid => 0,
        }
    }

    /// One window's samples, `a` to `b` inclusive.
    fn window_samples(&self, perp: &Symbol, iv: &str, a: i64, b: i64) -> Result<Vec<(i64, f64)>> {
        match self.venue {
            Venue::Bybit => parse_bybit(&provider::get_json(
                &self.agent,
                &format!(
                    "https://api.bybit.com/v5/market/open-interest?category=linear&symbol={}&intervalTime={iv}&startTime={a}&endTime={b}&limit=200",
                    crate::bybit::pair(perp)
                ),
            )?),
            Venue::Binance => parse_binance(&crate::binance::get_futures(
                &self.agent,
                &format!(
                    "/futures/data/openInterestHist?symbol={}&period={iv}&limit=500&startTime={a}&endTime={b}",
                    crate::binance::pair(perp)
                ),
            )?),
            Venue::Okx => parse_okx(&crate::okx::Okx::default().get(&format!(
                "/api/v5/rubik/stat/contracts/open-interest-history?instId={}&period={iv}&begin={}&end={}&limit=100",
                crate::okx::inst_id(perp),
                a - 1,
                b + 1
            ))?),
            Venue::Hyperliquid => Ok(Vec::new()),
        }
    }

    /// Samples from `start` to `end` (inclusive) at `tf`, oldest first,
    /// in windows of a page each, several at once.
    fn samples(&self, perp: &Symbol, tf: Timeframe, iv: &str, start: i64, end: i64) -> Result<Vec<(i64, f64)>> {
        let p = tf.millis().unwrap_or(DAY).max(1);
        let earliest = self.earliest(p, provider::now_ms());
        let start = start.max(earliest + (p - earliest.rem_euclid(p)) % p);
        if start > end {
            return Ok(Vec::new());
        }
        let span = self.page() * p;
        let windows: Vec<(i64, i64)> = (0..)
            .map(|k| start + k * span)
            .take_while(|a| *a <= end)
            .map(|a| (a, (a + span - p).min(end)))
            .collect();
        let cancel = crate::limits::cancel_flag();
        let mut out: BTreeMap<i64, f64> = BTreeMap::new();
        for chunk in windows.chunks(AT_ONCE) {
            let got: Vec<Result<Vec<(i64, f64)>>> = std::thread::scope(|sc| {
                let hs: Vec<_> = chunk
                    .iter()
                    .map(|&(a, b)| {
                        let cancel = cancel.clone();
                        sc.spawn(move || {
                            if let Some(c) = cancel {
                                crate::limits::set_cancel(c);
                            }
                            self.window_samples(perp, iv, a, b)
                        })
                    })
                    .collect();
                hs.into_iter()
                    .map(|h| h.join().unwrap_or(Err(Error::Offline)))
                    .collect()
            });
            for r in got {
                for (t, v) in r? {
                    if (start..=end).contains(&t) {
                        out.insert(t, v);
                    }
                }
            }
        }
        Ok(out.into_iter().collect())
    }

    /// The open interest now.
    fn current(&self, perp: &Symbol) -> Result<f64> {
        let none = || Error::Bad("No open interest for this symbol.".into());
        match self.venue {
            Venue::Bybit => {
                let v = provider::get_json(
                    &self.agent,
                    &format!(
                        "https://api.bybit.com/v5/market/tickers?category=linear&symbol={}",
                        crate::bybit::pair(perp)
                    ),
                )?;
                num(&v["result"]["list"][0]["openInterest"]).ok_or_else(none)
            }
            Venue::Binance => {
                let v = crate::binance::get_futures(
                    &self.agent,
                    &format!("/fapi/v1/openInterest?symbol={}", crate::binance::pair(perp)),
                )?;
                num(&v["openInterest"]).ok_or_else(none)
            }
            Venue::Okx => {
                let v = crate::okx::Okx::default().get(&format!(
                    "/api/v5/public/open-interest?instType=SWAP&instId={}",
                    crate::okx::inst_id(perp)
                ))?;
                num(&v["data"][0]["oiUsd"]).ok_or_else(none)
            }
            Venue::Hyperliquid => crate::hyperliquid::Hyperliquid::default().open_interest(perp),
        }
    }

    /// The bars of `tf` opening from `start` to `end`.
    fn window(&self, sym: &Symbol, tf: Timeframe, start: i64, end: i64) -> Result<Vec<Bar>> {
        let perp = perp(sym);
        let now = provider::now_ms();
        if self.monthly(tf) {
            let days = self.window(sym, day(), period_start(tf, start), end.saturating_add(32 * DAY))?;
            let utc = jiff::tz::TimeZone::UTC;
            let mut months = crate::resample::resample_on(&days, tf, &utc, crate::resample::Day::Midnight);
            let from = period_start(tf, start);
            months.retain(|b| (from..=end).contains(&b.time));
            return Ok(months);
        }
        let Some(iv) = self.interval(tf) else {
            // Recorded: only the bar forming now.
            let t = period_start(tf, now);
            if t < period_start(tf, start) || t > end {
                return Ok(Vec::new());
            }
            return Ok(vec![flat(t, self.current(&perp)?)]);
        };
        let p = tf.millis().unwrap_or(DAY).max(1);
        let from = period_start(tf, start);
        let samples = self.samples(&perp, tf, iv, from, end.saturating_add(p))?;
        let mut bars = to_bars(&samples, p);
        bars.retain(|b| (from..=end).contains(&b.time));
        // The forming bar closes at the open interest now.
        if let Some(last) = bars.last_mut()
            && last.time == period_start(tf, now)
            && let Ok(v) = self.current(&perp)
        {
            last.close = v;
            last.high = last.high.max(v);
            last.low = last.low.min(v);
        }
        Ok(bars)
    }

    /// How far back `n` bars of `tf` reach from `end`.
    fn back(tf: Timeframe, end: i64, n: usize) -> i64 {
        let p = tf.millis().unwrap_or(31 * DAY);
        end.saturating_sub(p.saturating_mul(n as i64))
    }
}

fn day() -> Timeframe {
    Timeframe {
        count: 1,
        unit: Unit::Day,
    }
}

impl Provider for OpenInterest {
    fn natives(&self) -> Vec<Timeframe> {
        let mut v: Vec<Timeframe> = ["1m", "5m", "15m", "30m", "1h", "2h", "4h", "6h", "12h", "1D", "1M"]
            .iter()
            .filter_map(|s| Timeframe::parse(s))
            .filter(|tf| self.interval(*tf).is_some() || self.monthly(*tf))
            .collect();
        // Recorded as it comes; every other interval is made from it there.
        v.insert(
            0,
            Timeframe {
                count: 1,
                unit: Unit::Minute,
            },
        );
        v
    }

    fn recorded(&self) -> bool {
        true
    }

    fn latest(&self, sym: &Symbol, tf: Timeframe, n: usize) -> Result<Vec<Bar>> {
        let now = provider::now_ms();
        let start = Self::back(tf, period_start(tf, now), n.saturating_sub(1));
        let mut bars = self.window(sym, tf, start, now)?;
        bars.drain(..bars.len().saturating_sub(n));
        Ok(bars)
    }

    fn since(&self, sym: &Symbol, tf: Timeframe, start: i64) -> Result<Vec<Bar>> {
        let now = provider::now_ms();
        let start = start.max(Self::back(tf, now, TOP_UP as usize));
        self.window(sym, tf, start, now)
    }

    fn before(&self, sym: &Symbol, tf: Timeframe, end: i64, n: usize) -> Result<Vec<Bar>> {
        if self.interval(tf).is_none() && !self.monthly(tf) {
            return Ok(Vec::new());
        }
        let mut bars = self.window(sym, tf, Self::back(tf, end, n), end - 1)?;
        bars.retain(|b| b.time < end);
        bars.drain(..bars.len().saturating_sub(n));
        Ok(bars)
    }

    fn stream(&self, sym: &Symbol, tf: Timeframe, sink: &mut dyn FnMut(Live) -> bool) -> Result<()> {
        let perp = perp(sym);
        loop {
            let v = self.current(&perp)?;
            let t = period_start(tf, provider::now_ms());
            if !sink(Live::Bar(flat(t, v))) {
                return Ok(());
            }
            for _ in 0..(POLL.as_millis() / 200) {
                std::thread::sleep(Duration::from_millis(200));
                if !sink(Live::Idle) {
                    return Ok(());
                }
            }
        }
    }
}

/// A reading (a bar with one value, from `stream` or a recorded interval)
/// taken into the bar it falls in: the bar keeps its open and widens its
/// range, and closes at the reading. A bar from history replaces it.
pub(crate) fn observe(had: &Bar, b: &Bar) -> Bar {
    let reading = b.open == b.close && b.high == b.close && b.low == b.close;
    if !reading || had.time != b.time {
        return *b;
    }
    Bar {
        high: had.high.max(b.close),
        low: had.low.min(b.close),
        close: b.close,
        ..*had
    }
}

/// `fresh` with each reading taken into the cached bar it falls in. The
/// newest bar is still forming: it keeps the highs and lows read live
/// while it was followed, which its history (two samples) can't show.
pub(crate) fn observe_all(cached: &[Bar], fresh: Vec<Bar>) -> Vec<Bar> {
    let n = fresh.len();
    fresh
        .into_iter()
        .enumerate()
        .map(|(k, b)| match cached.binary_search_by_key(&b.time, |x| x.time) {
            Ok(i) if k + 1 == n => {
                let had = &cached[i];
                let b = observe(had, &b);
                Bar {
                    high: b.high.max(had.high),
                    low: b.low.min(had.low),
                    ..b
                }
            }
            Ok(i) => observe(&cached[i], &b),
            Err(_) => b,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_open_at_their_sample_and_close_at_the_next() {
        let s = [(0, 10.0), (5, 12.0), (10, 9.0), (20, 11.0)];
        let b = to_bars(&s, 5);
        assert_eq!(b.len(), 4);
        assert_eq!((b[0].open, b[0].high, b[0].low, b[0].close), (10.0, 12.0, 10.0, 12.0));
        assert_eq!((b[1].open, b[1].high, b[1].low, b[1].close), (12.0, 12.0, 9.0, 9.0));
        // A gap (15 missing): the bar closes where it opened.
        assert_eq!(b[2].close, 9.0);
        assert_eq!(b[3].close, 11.0);
    }

    #[test]
    fn readings_go_into_their_bar() {
        let had = Bar {
            time: 60,
            open: 10.0,
            high: 11.0,
            low: 9.5,
            close: 10.5,
            volume: 0.0,
            quote_volume: None,
        };
        let up = observe(&had, &flat(60, 12.0));
        assert_eq!((up.open, up.high, up.low, up.close), (10.0, 12.0, 9.5, 12.0));
        let down = observe(&up, &flat(60, 9.0));
        assert_eq!((down.open, down.high, down.low, down.close), (10.0, 12.0, 9.0, 9.0));
        // Another bar's reading, or a bar from history, stands as it is.
        assert_eq!(observe(&had, &flat(120, 8.0)).open, 8.0);
        let hist = Bar { open: 10.2, ..had };
        assert_eq!(observe(&had, &hist), hist);
        let merged = observe_all(&[had], vec![flat(60, 13.0), flat(120, 7.0)]);
        assert_eq!((merged[0].open, merged[0].close, merged[1].open), (10.0, 13.0, 7.0));
        // The forming bar from history (sampled open, closing now) keeps
        // the extremes read live; an older one from history replaces it.
        let older = Bar { time: 0, ..had };
        let forming = Bar {
            open: 10.1,
            high: 10.4,
            low: 10.1,
            close: 10.4,
            ..had
        };
        let merged = observe_all(&[older, had], vec![Bar { high: 10.6, ..older }, forming]);
        assert_eq!((merged[0].high, merged[0].low), (10.6, 9.5));
        let f = merged[1];
        assert_eq!((f.open, f.high, f.low, f.close), (10.1, 11.0, 9.5, 10.4));
    }

    #[test]
    fn bybit_history_starts_in_2020() {
        let oi = OpenInterest::for_symbol(&Symbol::bare("BYBIT:BTCUSDT.P_OI")).expect("an OI symbol");
        assert_eq!(oi.earliest(DAY, provider::now_ms()), BYBIT_FROM);
    }

    #[test]
    fn periods_start_on_utc_boundaries() {
        let tf = |s| Timeframe::parse(s).unwrap();
        let t = 1_796_924_731_080; // 2026-12-10 16:25:31 UTC
        assert_eq!(period_start(tf("5m"), t), 1_796_924_700_000);
        assert_eq!(period_start(tf("1D"), t), 1_796_860_800_000);
        // December 2026, from the 1st.
        assert_eq!(period_start(tf("1M"), t), 1_796_083_200_000);
    }

    #[test]
    fn parses_each_exchange() {
        let bybit: serde_json::Value = serde_json::from_str(
            r#"{"retCode":0,"retMsg":"OK","result":{"symbol":"BTCUSDT","category":"linear","list":[
                {"openInterest":"71754.647","singleOpenInterest":"35877.324","timestamp":"1796924700000"},
                {"openInterest":"71763.521","singleOpenInterest":"35881.761","timestamp":"1796924400000"}]}}"#,
        )
        .unwrap();
        assert_eq!(
            parse_bybit(&bybit).unwrap(),
            [(1_796_924_700_000, 71754.647), (1_796_924_400_000, 71763.521)]
        );
        assert!(parse_bybit(&serde_json::json!({"retCode":10001,"retMsg":"params error"})).is_err());
        let binance: serde_json::Value = serde_json::from_str(
            r#"[{"symbol":"BTCUSDT","sumOpenInterest":"20403.637","sumOpenInterestValue":"150570784.07","CMCCirculatingSupply":"165880.538","timestamp":"1583127900000"},
                {"symbol":"BTCUSDT","sumOpenInterest":"20401.367","sumOpenInterestValue":"149940752.14","timestamp":1583128200000}]"#,
        )
        .unwrap();
        assert_eq!(
            parse_binance(&binance).unwrap(),
            [(1_583_127_900_000, 20403.637), (1_583_128_200_000, 20401.367)]
        );
        assert!(parse_binance(&serde_json::json!({"code":-1121,"msg":"Invalid symbol."})).is_err());
        let okx: serde_json::Value = serde_json::from_str(
            r#"{"code":"0","msg":"","data":[["1701417600000","731377.575","111","8888888"],["1701417500000","731377.5","110","8888800"]]}"#,
        )
        .unwrap();
        assert_eq!(
            parse_okx(&okx).unwrap(),
            [(1_701_417_600_000, 8_888_888.0), (1_701_417_500_000, 8_888_800.0)]
        );
        let hl = serde_json::json!([
            {"universe": [{"name": "BTC"}, {"name": "SOL"}]},
            [{"openInterest": "100", "markPx": "50000"}, {"openInterest": "2000.5", "markPx": "150"}]
        ]);
        assert_eq!(crate::hyperliquid::parse_open_interest(&hl, "SOL"), Some(300_075.0));
        assert_eq!(crate::hyperliquid::parse_open_interest(&hl, "ETH"), None);
    }

    #[test]
    fn only_open_interest_symbols_get_it() {
        let src = |id| OpenInterest::for_symbol(&Symbol::bare(id)).map(|p| p.venue);
        assert_eq!(src("BINANCE:BTCUSDT.P_OI"), Some(Venue::Binance));
        assert_eq!(src("HYPERLIQUID:BTCUSDC.P_OI"), Some(Venue::Hyperliquid));
        assert_eq!(src("BINANCE:BTCUSDT.P"), None);
        let natives = |id| {
            OpenInterest::for_symbol(&Symbol::bare(id))
                .unwrap()
                .natives()
                .iter()
                .map(|t| t.label())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            natives("BYBIT:BTCUSDT.P_OI"),
            ["1m", "5m", "15m", "30m", "1h", "4h", "1D", "1M"]
        );
        assert_eq!(natives("HYPERLIQUID:BTCUSDC.P_OI"), ["1m"]);
        assert_eq!(perp(&Symbol::bare("OKX:BTCUSDT.P_OI")).id, "OKX:BTCUSDT.P");
    }
}
