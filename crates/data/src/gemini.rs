//! Gemini spot: REST candles for history (only the latest of each
//! interval: a day of 1m bars, about a year of daily ones; Gemini has no
//! paging, so scrolling back stops there) and the v2 market data
//! websocket's trades for live bars. No key needed.
//!
//! Gemini's candles are finished bars only (a minute shows 10–45 s after
//! it ends, an hour or a day once it's over), and its candle stream sends
//! one a minute. So the forming bar is made here: its finished minutes
//! from REST ([`Gemini::forming`]), then every trade after them.

use crate::builder::BarBuilder;
use crate::provider::{self, Error, Live, Provider, Result, num};
use opentern_core::{AssetKind, Bar, Symbol, Timeframe, Unit};
use std::time::Duration;

const REST: &str = "https://api.gemini.com";
pub(crate) const WS_HOST: &str = "api.gemini.com";
/// Public requests: Gemini allows 120 a minute per address.
static PACE: provider::Pace = provider::Pace::new(Duration::from_millis(520));

pub struct Gemini {
    agent: provider::Shared,
}

impl Default for Gemini {
    fn default() -> Self {
        Gemini {
            agent: provider::Shared,
        }
    }
}

/// The REST and websocket names of an interval.
fn interval(tf: Timeframe) -> Option<(&'static str, &'static str)> {
    Some(match (tf.unit, tf.count) {
        (Unit::Minute, 1) => ("1m", "1m"),
        (Unit::Minute, 5) => ("5m", "5m"),
        (Unit::Minute, 15) => ("15m", "15m"),
        (Unit::Minute, 30) => ("30m", "30m"),
        (Unit::Hour, 1) => ("1hr", "1h"),
        (Unit::Hour, 6) => ("6hr", "6h"),
        (Unit::Day, 1) => ("1day", "1d"),
        _ => return None,
    })
}

/// "GEMINI:BTCUSD" → "BTCUSD" (the websocket's name; REST takes it in
/// lower case).
pub fn pair(sym: &Symbol) -> String {
    sym.ticker().to_ascii_uppercase()
}

fn row(r: &serde_json::Value) -> Option<Bar> {
    Some(Bar {
        time: r.get(0)?.as_i64()?,
        open: num(r.get(1)?)?,
        high: num(r.get(2)?)?,
        low: num(r.get(3)?)?,
        close: num(r.get(4)?)?,
        volume: num(r.get(5)?)?,
        quote_volume: None,
    })
}

/// A candles reply (`[[time, o, h, l, c, v], …]`, newest first), oldest
/// first. Errors come as `{"result": "error", "message": …}`.
pub(crate) fn parse_candles(v: &serde_json::Value) -> Result<Vec<Bar>> {
    if v["result"].as_str() == Some("error") {
        let why = v["message"].as_str().or(v["reason"].as_str()).unwrap_or("error");
        return Err(Error::Bad(format!("Gemini: {why}")));
    }
    let rows = v
        .as_array()
        .ok_or_else(|| Error::Bad("Gemini: unexpected reply".into()))?;
    let mut bars: Vec<Bar> = rows.iter().filter_map(row).collect();
    bars.sort_by_key(|b| b.time);
    bars.dedup_by_key(|b| b.time);
    Ok(bars)
}

/// A `trade` (live, or in the first `l2_updates`' list): time, price,
/// quantity.
pub(crate) fn parse_trade(t: &serde_json::Value) -> Option<(i64, f64, f64)> {
    Some((t["timestamp"].as_i64()?, num(&t["price"])?, num(&t["quantity"])?))
}

/// Finished minutes folded into the bar starting at `start`, and when
/// they stop covering it (the end of the newest one, or `start`).
pub(crate) fn fold(minutes: &[Bar], start: i64) -> (Option<Bar>, i64) {
    let mut bar: Option<Bar> = None;
    let mut until = start;
    for m in minutes.iter().filter(|m| m.time >= start) {
        until = m.time + 60_000;
        match &mut bar {
            Some(b) => {
                b.high = b.high.max(m.high);
                b.low = b.low.min(m.low);
                b.close = m.close;
                b.volume += m.volume;
            }
            None => bar = Some(Bar { time: start, ..*m }),
        }
    }
    (bar, until)
}

impl Gemini {
    fn get(&self, path: &str) -> Result<serde_json::Value> {
        PACE.wait();
        provider::get_json(&self.agent, &format!("{REST}{path}"))
    }

    fn candles(&self, sym: &Symbol, tf: Timeframe) -> Result<Vec<Bar>> {
        let (rest, _) = interval(tf).ok_or_else(|| Error::Bad(format!("Gemini has no {} bars", tf.label())))?;
        parse_candles(&self.get(&format!("/v2/candles/{}/{rest}", pair(sym).to_ascii_lowercase()))?)
    }

    /// The bar forming now (from its finished minutes), and the time from
    /// which trades go on from them. None before its first trade.
    fn forming(&self, sym: &Symbol, tf: Timeframe) -> Result<(Option<Bar>, i64)> {
        let start = BarBuilder::new(tf, jiff::tz::TimeZone::UTC, None).bucket(provider::now_ms());
        let one = Timeframe::parse("1m").expect("1m");
        Ok(fold(&self.candles(sym, one)?, start))
    }

    /// Finished bars, with the forming one after them when there is one.
    fn with_forming(&self, sym: &Symbol, tf: Timeframe) -> Result<Vec<Bar>> {
        let mut bars = self.candles(sym, tf)?;
        if tf.millis() != Some(60_000)
            && let (Some(now), _) = self.forming(sym, tf)?
            && bars.last().is_none_or(|l| l.time < now.time)
        {
            bars.push(now);
        }
        Ok(bars)
    }

    /// Every spot pair trading now. Gemini gives each pair's details (its
    /// two currencies and tick) on its own, so this takes a few minutes
    /// within the rate limit; it runs on the lists' own thread, daily.
    pub fn symbols(&self) -> Result<Vec<Symbol>> {
        let names = self.get("/v1/symbols")?;
        let mut out = Vec::new();
        let mut failed = 0;
        for n in names.as_array().into_iter().flatten().filter_map(|n| n.as_str()) {
            // A pair missing from the list counts as delisted (a watchlist
            // moves it to another exchange), so a list with gaps isn't kept:
            // it's asked for again later. One odd pair is let go.
            let d = match self.get(&format!("/v1/symbols/details/{n}")) {
                Ok(d) => d,
                Err(e) => {
                    failed += 1;
                    if failed > 3 {
                        return Err(e);
                    }
                    continue;
                }
            };
            let open = d["status"]
                .as_str()
                .is_some_and(|s| matches!(s, "open" | "post_only" | "limit_only"));
            if !open || d["product_type"].as_str() != Some("spot") {
                continue;
            }
            let (Some(sym), Some(base), Some(quote), Some(tick)) = (
                d["symbol"].as_str(),
                d["base_currency"].as_str(),
                d["quote_currency"].as_str(),
                num(&d["quote_increment"]),
            ) else {
                continue;
            };
            out.push(Symbol {
                id: format!("GEMINI:{}", sym.to_ascii_uppercase()),
                description: format!("{base} / {quote}"),
                kind: AssetKind::Crypto,
                currency: quote.into(),
                tick_size: tick,
                min_qty: 0.0,
                timezone: "UTC".into(),
            });
        }
        Ok(out)
    }
}

impl Provider for Gemini {
    fn natives(&self) -> Vec<Timeframe> {
        ["1m", "5m", "15m", "30m", "1h", "6h", "1D"]
            .iter()
            .filter_map(|s| Timeframe::parse(s))
            .collect()
    }

    fn latest(&self, sym: &Symbol, tf: Timeframe, n: usize) -> Result<Vec<Bar>> {
        let mut bars = self.with_forming(sym, tf)?;
        if bars.len() > n {
            bars.drain(..bars.len() - n);
        }
        Ok(bars)
    }

    fn since(&self, sym: &Symbol, tf: Timeframe, start: i64) -> Result<Vec<Bar>> {
        let mut bars = self.with_forming(sym, tf)?;
        bars.retain(|b| b.time >= start);
        Ok(bars)
    }

    fn before(&self, _: &Symbol, _: Timeframe, _: i64, _: usize) -> Result<Vec<Bar>> {
        // Gemini serves only its latest candles.
        Ok(Vec::new())
    }

    fn stream(&self, sym: &Symbol, tf: Timeframe, sink: &mut dyn FnMut(Live) -> bool) -> Result<()> {
        interval(tf).ok_or_else(|| Error::Bad(format!("Gemini has no {} bars", tf.label())))?;
        // Trades come with the book (`l2`); its first message also lists
        // the latest trades, which cover the minutes REST hasn't got yet.
        let (mut ws, _tcp) = provider::websocket(WS_HOST, 443, "/v2/marketdata")?;
        let sub = serde_json::json!({"type": "subscribe", "subscriptions": [{"name": "l2", "symbols": [pair(sym)]}]});
        provider::send_text(&mut ws, &sub.to_string())?;
        let (base, from) = self.forming(sym, tf)?;
        let mut builder = BarBuilder::new(tf, jiff::tz::TimeZone::UTC, base);
        let mut alive = provider::Alive::default();
        loop {
            let v = provider::read_text(&mut ws, &mut alive)?
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
            let mut trades: Vec<(i64, f64, f64)> = match v.as_ref().and_then(|v| v["type"].as_str()) {
                Some("trade") => v.as_ref().and_then(parse_trade).into_iter().collect(),
                Some("l2_updates") => v.as_ref().map_or(Vec::new(), |v| {
                    v["trades"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(parse_trade)
                        .collect()
                }),
                _ => Vec::new(),
            };
            trades.retain(|t| t.0 >= from);
            trades.sort_by_key(|t| t.0);
            let mut go = true;
            if trades.is_empty() {
                go = sink(Live::Idle);
            }
            for (t, p, q) in trades {
                go &= sink(Live::Bar(builder.trade(t, p, q)));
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
    fn parses_candles_and_updates() {
        let v: serde_json::Value =
            serde_json::from_str("[[1700000060000,10,13,9,12,2.5],[1700000000000,8,11,7,10,1]]").unwrap();
        let b = parse_candles(&v).unwrap();
        assert_eq!(
            (b[1].time, b[1].open, b[1].high, b[1].low, b[1].close, b[1].volume),
            (1_700_000_060_000, 10.0, 13.0, 9.0, 12.0, 2.5)
        );
        assert!(
            parse_candles(&serde_json::json!({"result": "error", "reason": "InvalidSymbol", "message": "no"})).is_err()
        );
        assert_eq!(pair(&Symbol::bare("GEMINI:2ZRLUSD")), "2ZRLUSD");
    }

    #[test]
    fn the_forming_bar_is_its_finished_minutes() {
        let m = |t: i64, o: f64, h: f64, l: f64, c: f64, v: f64| Bar {
            time: t,
            open: o,
            high: h,
            low: l,
            close: c,
            volume: v,
            quote_volume: None,
        };
        let minutes = [
            m(3_540_000, 9.0, 9.0, 9.0, 9.0, 5.0),
            m(3_600_000, 10.0, 12.0, 9.5, 11.0, 1.0),
            m(3_660_000, 11.0, 11.5, 8.0, 8.5, 2.0),
        ];
        let (bar, until) = fold(&minutes, 3_600_000);
        assert_eq!(bar, Some(m(3_600_000, 10.0, 12.0, 8.0, 8.5, 3.0)));
        assert_eq!(until, 3_720_000);
        assert_eq!(fold(&minutes, 7_200_000), (None, 7_200_000));
        let t = serde_json::json!({"type":"trade","price":"101","quantity":"0.3","side":"buy","timestamp": 5});
        assert_eq!(parse_trade(&t), Some((5, 101.0, 0.3)));
    }
}
