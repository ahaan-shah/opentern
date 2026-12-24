//! Alpaca market data for US stocks: REST bars (split-adjusted) and the
//! live trade stream, built into bars. The free plan's feed is IEX (a
//! slice of the market's volume); accounts with SIP get the full tape.
//! Needs an Alpaca key id and secret. Alpaca's intraday bars and trades
//! include pre-market and after hours: kept only when made `extended` (the
//! chart's EXT); otherwise regular hours, with hours and 4 hours built
//! from 30-minute bars so they start at 09:30 (Alpaca's start on the hour).
//!
//! The night (with EXT): since 6 Dec 2026 the SIP feed runs from 21:00 to
//! 04:00 New York too, so accounts with SIP have it like any other hours.
//! IEX has none; the free plan may ask for SIP's bars once they're 15
//! minutes old, which is where its nights come from (`nights`). From
//! Alpaca's documentation: not yet run against a real account.

use crate::builder::BarBuilder;
use crate::provider::{self, Error, Live, Provider, Result};
use crate::resample::to_utc_midnight;
use opentern_core::{Bar, Symbol, Timeframe, Unit};

const REST: &str = "https://data.alpaca.markets";
const WS_HOST: &str = "stream.data.alpaca.markets";
/// History goes back to 2016 on Alpaca.
const EPOCH: &str = "2016-01-01T00:00:00Z";
/// The exchanges' first night: 21:00 New York on 6 Dec 2026.
const NIGHTS_FROM: i64 = 1_796_608_800_000;
/// How old SIP's bars must be for a free plan (15 minutes), and a minute
/// for clocks that differ.
const SIP_DELAY: i64 = 16 * 60_000;
/// Pages of night bars per load, at most (their days come along).
const NIGHT_PAGES: usize = 5;

pub struct Alpaca {
    agent: provider::Shared,
    key: String,
    secret: String,
    sip: bool,
    /// Pre-market and after-hours bars and trades too (EXT on).
    extended: bool,
}

impl Alpaca {
    pub fn new(key: &str, secret: &str, sip: bool) -> Alpaca {
        Alpaca {
            agent: provider::Shared,
            key: key.into(),
            secret: secret.into(),
            sip,
            extended: false,
        }
    }

    /// With pre-market and after-hours bars and trades (the chart's EXT).
    pub fn extended(self, on: bool) -> Alpaca {
        Alpaca { extended: on, ..self }
    }

    fn feed(&self) -> &'static str {
        if self.sip { "sip" } else { "iex" }
    }

    fn get(&self, url: &str) -> Result<serde_json::Value> {
        provider::get_json_with(
            &self.agent,
            url,
            &[("APCA-API-KEY-ID", &self.key), ("APCA-API-SECRET-KEY", &self.secret)],
        )
    }

    /// One cheap request that needs the keys (`check`). Always the IEX
    /// feed: a free plan can't ask SIP for the latest bar, which says
    /// nothing about the keys.
    pub fn check(&self) -> Result<()> {
        self.get(&format!("{REST}/v2/stocks/bars/latest?symbols=SPY&feed=iex"))
            .map(|_| ())
    }

    fn bars_url(&self, sym: &Symbol, tf: Timeframe, limit: usize, range: &str, token: Option<&str>) -> Result<String> {
        self.feed_url(self.feed(), sym, tf, limit, range, token)
    }

    fn feed_url(
        &self,
        feed: &str,
        sym: &Symbol,
        tf: Timeframe,
        limit: usize,
        range: &str,
        token: Option<&str>,
    ) -> Result<String> {
        let iv = timeframe(tf).ok_or_else(|| Error::Bad(format!("Alpaca has no {} bars", tf.label())))?;
        // Alpaca rejects a repeated limit with HTTP 400, even on the first page.
        let mut url = format!(
            "{REST}/v2/stocks/{}/bars?timeframe={iv}&adjustment=split&feed={}&limit={limit}{range}",
            sym.ticker(),
            feed
        );
        if let Some(t) = token {
            // Tokens are base64: a raw `+` would reach Alpaca as a space.
            url += &format!("&page_token={}", crate::yahoo::urlencode(t));
        }
        Ok(url)
    }

    /// One request; returns bars (oldest first) and the next page token.
    fn bars(&self, sym: &Symbol, tf: Timeframe, url: &str) -> Result<(Vec<Bar>, Option<String>)> {
        let v = self.get(url)?;
        let tz = jiff::tz::TimeZone::get(&sym.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
        let mut bars = parse_bars(&v, !tf.is_intraday(), &tz)?;
        if tf.is_intraday() && !self.extended {
            bars.retain(|b| opentern_core::calendar::us_regular(b.time));
        }
        bars.sort_by_key(|b| b.time);
        Ok((bars, v["next_page_token"].as_str().map(|s| s.to_string())))
    }
}

/// The free plan's night bars between `from` and `to`, as a request's range:
/// none before there were nights, nor newer than it may ask for.
fn nights_range(from: i64, to: Option<i64>, now: i64) -> Option<(i64, i64)> {
    let start = from.max(NIGHTS_FROM);
    let end = to.unwrap_or(now).min(now - SIP_DELAY);
    // (No request over a day without a night in it.)
    let hour = 3_600_000;
    let any = || (0..=(end - start) / hour).any(|h| opentern_core::calendar::us_night(start + h * hour));
    (start < end && (end - start > 4 * 24 * hour || any() || opentern_core::calendar::us_night(end)))
        .then_some((start, end))
}

impl Alpaca {
    /// The night's bars IEX lacks, from SIP 15 minutes late. Best effort:
    /// a plan that may not ask, or a failure, leaves the chart as it was.
    fn nights(&self, sym: &Symbol, tf: Timeframe, from: i64, to: Option<i64>) -> Vec<Bar> {
        if self.sip || !self.extended || !tf.is_intraday() {
            return Vec::new();
        }
        let Some((start, end)) = nights_range(from, to, provider::now_ms()) else {
            return Vec::new();
        };
        // Newest first: when there's more than a load takes, the oldest
        // nights are the ones left out.
        let range = format!(
            "&start={}&end={}&sort=desc",
            provider::rfc3339(start),
            provider::rfc3339(end)
        );
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        for _ in 0..NIGHT_PAGES {
            let page = self
                .feed_url("sip", sym, tf, 10_000, &range, token.as_deref())
                .and_then(|url| self.bars(sym, tf, &url));
            let Ok((bars, next)) = page else { break };
            out.extend(bars.into_iter().filter(|b| opentern_core::calendar::us_night(b.time)));
            token = next;
            if token.is_none() {
                break;
            }
        }
        out
    }

    /// `bars` (oldest first) with the nights between them.
    fn with_nights(&self, sym: &Symbol, tf: Timeframe, bars: Vec<Bar>, from: i64, to: Option<i64>) -> Vec<Bar> {
        with_nights(bars, self.nights(sym, tf, from, to))
    }

    /// The newest `n` bars (before `end`, if given). Without EXT, intraday
    /// pages lose their pre-market and after-hours bars (`bars`), so pages
    /// are asked for until `n` regular-hours bars are in (issue #52: one
    /// page used to give well under half the bars asked for, and none at
    /// all for the stream's first bar outside market hours).
    fn newest(&self, sym: &Symbol, tf: Timeframe, end: Option<i64>, n: usize) -> Result<Vec<Bar>> {
        let limit = if tf.is_intraday() && !self.extended {
            n.saturating_mul(3).clamp(500, 10_000)
        } else {
            n.clamp(1, 10_000)
        };
        let until = end
            .map(|e| format!("&end={}", provider::rfc3339(e - 1000)))
            .unwrap_or_default();
        let range = format!("&start={EPOCH}{until}&sort=desc");
        let bars = gather(n, |token| {
            let url = self.bars_url(sym, tf, limit, &range, token)?;
            self.bars(sym, tf, &url)
        })?;
        let Some(from) = bars.first().map(|b| b.time) else {
            return Ok(bars);
        };
        let mut all = self.with_nights(sym, tf, bars, from, end);
        let skip = all.len().saturating_sub(n);
        Ok(all.split_off(skip))
    }
}

/// Bars of the day and of the night together, oldest first; at the same
/// time, the day's.
pub(crate) fn with_nights(mut bars: Vec<Bar>, nights: Vec<Bar>) -> Vec<Bar> {
    if nights.is_empty() {
        return bars;
    }
    bars.extend(nights);
    // (Stable: the day's come first.)
    bars.sort_by_key(|b| b.time);
    bars.dedup_by_key(|b| b.time);
    bars
}

/// At most this many pages for one `newest` (a symbol that hardly trades
/// in regular hours mustn't page through its whole history).
const MAX_PAGES: usize = 20;

/// The newest `n` bars (oldest first) from pages fetched newest first:
/// `fetch` takes the next page's token and returns a page and the token
/// after it. A page that fails once some bars are in ends the paging with
/// those bars.
fn gather(n: usize, mut fetch: impl FnMut(Option<&str>) -> Result<(Vec<Bar>, Option<String>)>) -> Result<Vec<Bar>> {
    let mut out: Vec<Bar> = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let (page, next) = match fetch(token.as_deref()) {
            Ok(p) => p,
            Err(e) if out.is_empty() => return Err(e),
            Err(_) => break,
        };
        out.extend(page);
        match next {
            Some(t) if out.len() < n => token = Some(t),
            _ => break,
        }
    }
    out.sort_by_key(|b| b.time);
    out.dedup_by_key(|b| b.time);
    let skip = out.len().saturating_sub(n);
    Ok(out.split_off(skip))
}

pub fn timeframe(tf: Timeframe) -> Option<String> {
    Some(match (tf.unit, tf.count) {
        (Unit::Minute, n @ 1..=59) => format!("{n}Min"),
        (Unit::Hour, n @ 1..=23) => format!("{n}Hour"),
        (Unit::Day, 1) => "1Day".into(),
        (Unit::Week, 1) => "1Week".into(),
        (Unit::Month, n @ (1 | 2 | 3 | 4 | 6 | 12)) => format!("{n}Month"),
        _ => return None,
    })
}

/// A bars reply → bars. Daily and longer bars are stamped at 00:00 UTC of
/// their exchange-local date, as everywhere else.
pub(crate) fn parse_bars(v: &serde_json::Value, daily: bool, tz: &jiff::tz::TimeZone) -> Result<Vec<Bar>> {
    if let Some(m) = v["message"].as_str() {
        return Err(Error::Bad(format!("Alpaca: {m}")));
    }
    let empty = Vec::new();
    Ok(v["bars"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter_map(|b| {
            let t = provider::parse_time(b["t"].as_str()?)?;
            Some(Bar {
                time: if daily { to_utc_midnight(t, tz) } else { t },
                open: b["o"].as_f64()?,
                high: b["h"].as_f64()?,
                low: b["l"].as_f64()?,
                close: b["c"].as_f64()?,
                // Average price × shares: the exact turnover.
                quote_volume: b["vw"].as_f64().map(|vw| vw * b["v"].as_f64().unwrap_or(0.0)),
                volume: b["v"].as_f64()?,
            })
        })
        .collect())
}

/// Trades in a stream message: (time, price, size).
pub(crate) fn parse_trades(v: &serde_json::Value) -> Vec<(i64, f64, f64)> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter(|m| m["T"] == "t")
                .filter_map(|m| {
                    Some((
                        provider::parse_time(m["t"].as_str()?)?,
                        m["p"].as_f64()?,
                        m["s"].as_f64()?,
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

impl Provider for Alpaca {
    fn cache_id(&self, sym: &Symbol) -> String {
        format!("{}#alpaca-{}", sym.id, self.feed())
    }

    fn natives(&self) -> Vec<Timeframe> {
        // Regular hours: Alpaca's hours start on the clock hour (09:00 holds
        // pre-market), so they're built from 30 minutes, from 09:30.
        ["1m", "5m", "15m", "30m", "1h", "4h", "1D", "1W", "1M"]
            .iter()
            .filter(|s| self.extended || !matches!(**s, "1h" | "4h"))
            .filter_map(|s| Timeframe::parse(s))
            .collect()
    }

    fn latest(&self, sym: &Symbol, tf: Timeframe, n: usize) -> Result<Vec<Bar>> {
        self.newest(sym, tf, None, n)
    }

    fn since(&self, sym: &Symbol, tf: Timeframe, start: i64) -> Result<Vec<Bar>> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        let range = format!("&start={}&sort=asc", provider::rfc3339(start));
        loop {
            let url = self.bars_url(sym, tf, 10_000, &range, token.as_deref())?;
            let (page, next) = self.bars(sym, tf, &url)?;
            out.extend(page);
            match next {
                Some(t) if out.len() < 200_000 => token = Some(t),
                _ => return Ok(self.with_nights(sym, tf, out, start, None)),
            }
        }
    }

    fn before(&self, sym: &Symbol, tf: Timeframe, end: i64, n: usize) -> Result<Vec<Bar>> {
        let mut bars = self.newest(sym, tf, Some(end), n)?;
        bars.retain(|b| b.time < end);
        Ok(bars)
    }

    fn stream(&self, sym: &Symbol, tf: Timeframe, sink: &mut dyn FnMut(Live) -> bool) -> Result<()> {
        let last = self.latest(sym, tf, 1)?.pop();
        let tz = jiff::tz::TimeZone::get(&sym.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
        let mut builder = BarBuilder::new(tf, tz, last).with_turnover();
        let (mut ws, _tcp) = provider::websocket(WS_HOST, 443, &format!("/v2/{}", self.feed()))?;
        let auth = serde_json::json!({"action": "auth", "key": self.key, "secret": self.secret});
        provider::send_text(&mut ws, &auth.to_string())?;
        let sub = serde_json::json!({"action": "subscribe", "trades": [sym.ticker()]});
        provider::send_text(&mut ws, &sub.to_string())?;
        let mut alive = provider::Alive::default();
        // The free plan's night, a minute at a time.
        let mut night_at = std::time::Instant::now();
        let mut night_from = last.map_or_else(provider::now_ms, |b| b.time);
        loop {
            if !self.sip && self.extended && night_at.elapsed() >= std::time::Duration::from_secs(60) {
                night_at = std::time::Instant::now();
                if opentern_core::calendar::us_night(provider::now_ms() - SIP_DELAY) {
                    for b in with_nights(Vec::new(), self.nights(sym, tf, night_from, None)) {
                        night_from = b.time;
                        if !sink(Live::Bar(b)) {
                            let _ = ws.close(None);
                            return Ok(());
                        }
                    }
                }
            }
            let msg = provider::read_text(&mut ws, &mut alive)?;
            let v = msg.and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
            if let Some(v) = &v
                && let Some(err) = v.as_array().and_then(|a| a.iter().find(|m| m["T"] == "error"))
            {
                return Err(Error::Bad(format!(
                    "Alpaca: {}",
                    err["msg"].as_str().unwrap_or("stream error")
                )));
            }
            let trades = v.as_ref().map(parse_trades).unwrap_or_default();
            let mut go = true;
            if trades.is_empty() {
                go = sink(Live::Idle);
            }
            for (t, p, s) in trades {
                if !self.extended && !opentern_core::calendar::us_regular(t) {
                    continue;
                }
                go &= sink(Live::Bar(builder.trade(t, p, s)));
            }
            if !go {
                let _ = ws.close(None);
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_has_one_page_limit() {
        let sym = Symbol::bare("NASDAQ:AAPL");
        let tf = Timeframe::parse("1D").unwrap();
        for (sip, limit, order) in [(false, 2, "desc"), (true, 10_000, "asc")] {
            let client = Alpaca::new("k", "s", sip);
            let url = client
                .bars_url(&sym, tf, limit, &format!("&start={EPOCH}&sort={order}"), Some("next"))
                .unwrap();
            assert_eq!(url.matches("&limit=").count(), 1);
            assert!(url.contains(&format!("&feed={}&limit={limit}&start=", client.feed())));
            assert!(url.ends_with(&format!("&sort={order}&page_token=next")));
        }
        let url = Alpaca::new("k", "s", false)
            .bars_url(&sym, tf, 2, "", Some("QUF+UEw/fA=="))
            .unwrap();
        assert!(url.ends_with("&page_token=QUF%2BUEw%2FfA%3D%3D"), "{url}");
    }

    /// Pages are asked for until `n` bars are in, newest kept, oldest
    /// first; a later page failing keeps what came (issue #52).
    #[test]
    fn newest_pages_until_enough_bars() {
        let bar = |t: i64| Bar {
            time: t,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            quote_volume: None,
            volume: 1.0,
        };
        // Pages of 2 regular-hours bars each (the rest filtered out),
        // newest first: [9, 8], [7, 6], [5, 4], …
        let page = |token: Option<&str>| -> Result<(Vec<Bar>, Option<String>)> {
            let k: i64 = token.map_or(0, |t| t.parse().unwrap());
            if k > 4 {
                return Err(Error::Offline);
            }
            let top = 9 - 2 * k;
            Ok((vec![bar(top - 1), bar(top)], Some((k + 1).to_string())))
        };
        let times = |v: Vec<Bar>| v.iter().map(|b| b.time).collect::<Vec<_>>();
        assert_eq!(times(gather(5, page).unwrap()), [5, 6, 7, 8, 9]);
        assert_eq!(times(gather(1, page).unwrap()), [9]);
        // Asked for more than there is: everything, then the failure ends it.
        assert_eq!(times(gather(100, page).unwrap()), (0..10).collect::<Vec<_>>());
        // A first page that fails is an error.
        assert!(gather(5, |_| Err(Error::Offline)).is_err());
        // No more pages: what came.
        assert_eq!(times(gather(5, |_| Ok((vec![bar(1)], None))).unwrap()), [1]);
    }

    /// The free plan's nights: SIP's bars, 15 minutes old, only since there
    /// are any, and only for a span with a night in it.
    #[test]
    fn a_free_plans_nights_come_late_from_sip() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        assert_eq!(NIGHTS_FROM, ms("2026-12-07T02:00:00Z"));
        let now = ms("2026-12-24T04:30:00Z");
        let range = |from: &str, to: Option<&str>| nights_range(ms(from), to.map(ms), now);
        assert_eq!(
            range("2026-11-01T00:00:00Z", None),
            Some((NIGHTS_FROM, now - SIP_DELAY))
        );
        assert_eq!(range("2026-11-01T00:00:00Z", Some("2026-11-20T00:00:00Z")), None);
        assert_eq!(
            range("2026-12-23T15:00:00Z", Some("2026-12-23T20:00:00Z")),
            None,
            "a day's hours"
        );
        assert_eq!(range("2026-12-24T04:20:00Z", None), None, "too new to ask for");
        let bar = |t: i64, c: f64| Bar {
            time: t,
            open: c,
            high: c,
            low: c,
            close: c,
            quote_volume: None,
            volume: 1.0,
        };
        let all = with_nights(vec![bar(1, 1.0), bar(5, 1.0)], vec![bar(5, 2.0), bar(3, 2.0)]);
        assert_eq!(
            all.iter().map(|b| (b.time, b.close)).collect::<Vec<_>>(),
            [(1, 1.0), (3, 2.0), (5, 1.0)]
        );
        // Nothing is asked for with EXT off, nor where SIP is live.
        let (sym, tf) = (Symbol::bare("NASDAQ:AAPL"), Timeframe::parse("5m").unwrap());
        assert!(Alpaca::new("k", "s", false).nights(&sym, tf, 0, None).is_empty());
        assert!(
            Alpaca::new("k", "s", true)
                .extended(true)
                .nights(&sym, tf, 0, None)
                .is_empty()
        );
    }

    /// Regular hours (EXT off) build hours from 30 minutes, from 09:30;
    /// with EXT, Alpaca's own hours (which start on the clock hour).
    #[test]
    fn regular_hours_build_hours_from_the_open() {
        let hour = Timeframe::parse("1h").unwrap();
        let plain = Alpaca::new("k", "s", false);
        assert!(!plain.natives().contains(&hour));
        assert_eq!(
            crate::resample::choose_base(hour, &plain.natives()),
            Timeframe::parse("30m")
        );
        assert!(Alpaca::new("k", "s", false).extended(true).natives().contains(&hour));
    }

    #[test]
    fn parses_bars_trades_and_errors() {
        let ny = jiff::tz::TimeZone::get("America/New_York").unwrap();
        let v = serde_json::json!({"bars":[{"t":"2024-01-02T05:00:00Z","o":187.15,"h":188.44,"l":183.89,"c":185.64,"v":82488674,"n":1,"vw":1}],
            "symbol":"AAPL","next_page_token":null});
        let b = parse_bars(&v, true, &ny).unwrap();
        // Stamped at 00:00 UTC of 2024-01-02.
        assert_eq!(b[0].time, 1_704_153_600_000);
        assert_eq!(b[0].close, 185.64);
        assert_eq!(b[0].quote_volume, Some(82488674.0));
        let intraday = parse_bars(
            &serde_json::json!({"bars":[{"t":"2024-01-02T14:30:00Z","o":1.0,"h":2.0,"l":0.5,"c":1.5,"v":10.0}]}),
            false,
            &ny,
        )
        .unwrap();
        assert_eq!(intraday[0].time, 1_704_205_800_000);
        assert!(parse_bars(&serde_json::json!({"message":"forbidden"}), false, &ny).is_err());
        let t = serde_json::json!([{"T":"t","S":"AAPL","p":185.5,"s":100,"t":"2024-01-02T14:30:01.5Z"},{"T":"success","msg":"authenticated"}]);
        assert_eq!(parse_trades(&t), vec![(1_704_205_801_500, 185.5, 100.0)]);
        assert_eq!(timeframe(Timeframe::parse("15m").unwrap()).as_deref(), Some("15Min"));
    }
}
