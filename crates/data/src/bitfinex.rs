//! Bitfinex spot: REST candles for history (up to 10,000 a request, back
//! to each pair's listing) and the public v2 websocket's trades, built
//! into live bars: its `candles` channel updates a day's bar rarely (none
//! in 75 s, Dec 2026), so it isn't used. No key needed.
//!
//! Bitfinex calls USDT "UST" and writes pairs with a colon when either
//! side isn't three letters (`tAAVE:USD`); our tickers say USDT and drop
//! the colon (`BITFINEX:AAVEUSDT`), and [`symbol`] turns them back.
//! Candle rows are `[time, open, CLOSE, HIGH, LOW, volume]`, newest first.

use crate::builder::BarBuilder;
use crate::provider::{self, Error, Live, Provider, Result, num};
use opentern_core::{AssetKind, Bar, Symbol, Timeframe, Unit};
use std::time::Duration;

const REST: &str = "https://api-pub.bitfinex.com";
pub(crate) const WS_HOST: &str = "api-pub.bitfinex.com";
const PAGE: usize = 10_000;
/// Candle requests: Bitfinex allows 30 a minute per address.
static PACE: provider::Pace = provider::Pace::new(Duration::from_millis(2_000));

/// Our quote names and Bitfinex's, longest first (so USDT wins over USD).
const QUOTES: [(&str, &str); 7] = [
    ("USDT", "UST"),
    ("XAUT", "XAUT"),
    ("USD", "USD"),
    ("EUR", "EUR"),
    ("GBP", "GBP"),
    ("BTC", "BTC"),
    ("ETH", "ETH"),
];

pub struct Bitfinex {
    agent: provider::Shared,
}

impl Default for Bitfinex {
    fn default() -> Self {
        Bitfinex {
            agent: provider::Shared,
        }
    }
}

fn interval(tf: Timeframe) -> Option<&'static str> {
    Some(match (tf.unit, tf.count) {
        (Unit::Minute, 1) => "1m",
        (Unit::Minute, 5) => "5m",
        (Unit::Minute, 15) => "15m",
        (Unit::Minute, 30) => "30m",
        (Unit::Hour, 1) => "1h",
        (Unit::Hour, 3) => "3h",
        (Unit::Hour, 6) => "6h",
        (Unit::Hour, 12) => "12h",
        (Unit::Day, 1) => "1D",
        _ => return None,
    })
}

/// A ticker's base and Bitfinex's quote code: "AAVEUSDT" → ("AAVE", "UST").
fn split(ticker: &str) -> Option<(&str, &'static str)> {
    QUOTES
        .iter()
        .find_map(|(q, code)| ticker.strip_suffix(q).filter(|b| !b.is_empty()).map(|b| (b, *code)))
}

/// "BITFINEX:BTCUSDT" → "tBTCUST"; "BITFINEX:AAVEUSD" → "tAAVE:USD".
pub fn symbol(sym: &Symbol) -> String {
    let t = sym.ticker();
    match split(t) {
        Some((b, q)) if b.len() == 3 && q.len() == 3 => format!("t{b}{q}"),
        Some((b, q)) => format!("t{b}:{q}"),
        None => format!("t{t}"),
    }
}

/// A Bitfinex pair ("BTCUST", "AAVE:USD") as our ticker and its base and
/// quote: ("BTCUSDT", "BTC", "USDT").
fn ticker_of(pair: &str) -> Option<(String, String, String)> {
    let (b, q) = match pair.split_once(':') {
        Some((b, q)) => (b, q),
        None if pair.len() == 6 => pair.split_at(3),
        None => return None,
    };
    let q = QUOTES.iter().find(|(_, code)| *code == q)?.0;
    Some((format!("{b}{q}"), b.to_string(), q.to_string()))
}

fn row(r: &serde_json::Value) -> Option<Bar> {
    Some(Bar {
        time: r.get(0)?.as_i64()?,
        open: num(r.get(1)?)?,
        close: num(r.get(2)?)?,
        high: num(r.get(3)?)?,
        low: num(r.get(4)?)?,
        volume: num(r.get(5)?)?,
        quote_volume: None,
    })
}

/// A candles reply, oldest first. Errors come as `["error", code, text]`.
pub(crate) fn parse_candles(v: &serde_json::Value) -> Result<Vec<Bar>> {
    let rows = v
        .as_array()
        .ok_or_else(|| Error::Bad("Bitfinex: unexpected reply".into()))?;
    if rows.first().and_then(|e| e.as_str()) == Some("error") {
        let why = rows.get(2).and_then(|e| e.as_str()).unwrap_or("error");
        return Err(Error::Bad(format!("Bitfinex: {why}")));
    }
    let mut bars: Vec<Bar> = rows.iter().filter_map(row).collect();
    bars.sort_by_key(|b| b.time);
    bars.dedup_by_key(|b| b.time);
    Ok(bars)
}

/// A `te` trade message (`[chan, "te", [id, time, amount, price]]`):
/// time, price, quantity. Other messages give None.
pub(crate) fn parse_trade(v: &serde_json::Value) -> Option<(i64, f64, f64)> {
    if v.get(1)?.as_str()? != "te" {
        return None;
    }
    let t = v.get(2)?;
    Some((t.get(1)?.as_i64()?, num(t.get(3)?)?, num(t.get(2)?)?.abs()))
}

/// Bitfinex prices have 5 significant digits (and at most 8 decimals):
/// the tick at a price.
pub(crate) fn tick_at(price: f64) -> f64 {
    if !(price > 0.0 && price.is_finite()) {
        return 1e-8;
    }
    // 1 / 10^k rather than 10^-k: the nearest double to the decimal.
    let e = price.log10().floor() as i32 - 4;
    let t = if e < 0 { 1.0 / 10f64.powi(-e) } else { 10f64.powi(e) };
    t.max(1e-8)
}

impl Bitfinex {
    fn get(&self, path: &str) -> Result<serde_json::Value> {
        provider::get_json(&self.agent, &format!("{REST}{path}"))
    }

    /// Candles ending at `end` (inclusive) or, with `start`, from it
    /// forward; oldest first.
    fn page(&self, sym: &Symbol, tf: Timeframe, end: Option<i64>, start: Option<i64>, n: usize) -> Result<Vec<Bar>> {
        let tf = interval(tf).ok_or_else(|| Error::Bad(format!("Bitfinex has no {} bars", tf.label())))?;
        let mut path = format!("/v2/candles/trade:{tf}:{}/hist?limit={}", symbol(sym), n.clamp(1, PAGE));
        if let Some(e) = end {
            path += &format!("&end={e}");
        }
        if let Some(s) = start {
            path += &format!("&start={s}&sort=1");
        }
        PACE.wait();
        parse_candles(&self.get(&path)?)
    }

    /// Every pair trading now, with its tick from the latest price.
    pub fn symbols(&self) -> Result<Vec<Symbol>> {
        let pairs = self.get("/v2/conf/pub:list:pair:exchange")?;
        // Bitfinex's own names for some coins (DSH is DASH).
        let names = self.get("/v2/conf/pub:map:currency:sym").unwrap_or_default();
        let name = |code: &str| -> String {
            names[0]
                .as_array()
                .into_iter()
                .flatten()
                .find(|m| m[0].as_str() == Some(code))
                .and_then(|m| m[1].as_str())
                .filter(|n| n.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
                .unwrap_or(code)
                .to_string()
        };
        let prices: std::collections::HashMap<String, f64> = self
            .get("/v2/tickers?symbols=ALL")?
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| {
                let s = t[0].as_str()?.strip_prefix('t')?;
                Some((s.to_string(), num(&t[7])?))
            })
            .collect();
        Ok(pairs[0]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let pair = p.as_str()?;
                if pair.starts_with("TEST") {
                    return None;
                }
                let (ticker, base, quote) = ticker_of(pair)?;
                let price = *prices.get(pair)?;
                Some(Symbol {
                    id: format!("BITFINEX:{ticker}"),
                    description: format!("{} / {quote}", name(&base)),
                    kind: AssetKind::Crypto,
                    currency: quote,
                    tick_size: tick_at(price),
                    min_qty: 0.0,
                    timezone: "UTC".into(),
                })
            })
            .collect())
    }
}

impl Provider for Bitfinex {
    fn natives(&self) -> Vec<Timeframe> {
        ["1m", "5m", "15m", "30m", "1h", "3h", "6h", "12h", "1D"]
            .iter()
            .filter_map(|s| Timeframe::parse(s))
            .collect()
    }

    fn latest(&self, sym: &Symbol, tf: Timeframe, n: usize) -> Result<Vec<Bar>> {
        let mut bars = self.page(sym, tf, None, None, n)?;
        if bars.len() < n
            && bars.len() == n.min(PAGE)
            && let Some(first) = bars.first().map(|b| b.time)
        {
            let older = self.before(sym, tf, first, n - bars.len())?;
            bars.splice(0..0, older);
        }
        Ok(bars)
    }

    fn since(&self, sym: &Symbol, tf: Timeframe, start: i64) -> Result<Vec<Bar>> {
        let mut out: Vec<Bar> = Vec::new();
        let mut from = start;
        loop {
            let page = self.page(sym, tf, None, Some(from), PAGE)?;
            let full = page.len() == PAGE;
            for b in page {
                if b.time >= from && out.last().is_none_or(|l| b.time > l.time) {
                    out.push(b);
                }
            }
            match out.last() {
                Some(l) if full && l.time + 1 > from => from = l.time + 1,
                _ => return Ok(out),
            }
        }
    }

    fn before(&self, sym: &Symbol, tf: Timeframe, end: i64, n: usize) -> Result<Vec<Bar>> {
        provider::page_back(|e| self.page(sym, tf, Some(e), None, n.min(PAGE)), end, n)
    }

    fn stream(&self, sym: &Symbol, tf: Timeframe, sink: &mut dyn FnMut(Live) -> bool) -> Result<()> {
        // Continue the forming bar from history (Bitfinex's has it), so
        // its open stays right; then each trade.
        let last = self.page(sym, tf, None, None, 1)?.pop();
        let mut builder = BarBuilder::new(tf, jiff::tz::TimeZone::UTC, last);
        let (mut ws, _tcp) = provider::websocket(WS_HOST, 443, "/ws/2")?;
        let sub = serde_json::json!({"event": "subscribe", "channel": "trades", "symbol": symbol(sym)});
        provider::send_text(&mut ws, &sub.to_string())?;
        let mut alive = provider::Alive::default();
        let mut pinged = std::time::Instant::now();
        loop {
            if pinged.elapsed() >= Duration::from_secs(20) {
                provider::send_text(&mut ws, r#"{"event":"ping"}"#)?;
                pinged = std::time::Instant::now();
            }
            let item = provider::read_text(&mut ws, &mut alive)?
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .and_then(|v| parse_trade(&v))
                .map(|(t, p, q)| Live::Bar(builder.trade(t, p, q)))
                .unwrap_or(Live::Idle);
            if !sink(item) {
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
    fn names_go_both_ways() {
        let s = |id: &str| symbol(&Symbol::bare(id));
        assert_eq!(s("BITFINEX:BTCUSD"), "tBTCUSD");
        assert_eq!(s("BITFINEX:BTCUSDT"), "tBTCUST");
        assert_eq!(s("BITFINEX:AAVEUSD"), "tAAVE:USD");
        assert_eq!(s("BITFINEX:AVAXUSDT"), "tAVAX:UST");
        assert_eq!(s("BITFINEX:XAUTUSD"), "tXAUT:USD");
        assert_eq!(s("BITFINEX:ETHBTC"), "tETHBTC");
        assert_eq!(s("BITFINEX:BTCXAUT"), "tBTC:XAUT");
        for pair in [
            "BTCUSD",
            "BTCUST",
            "AAVE:USD",
            "AVAX:UST",
            "XAUT:USD",
            "ETHBTC",
            "BTC:XAUT",
            "ALT2612:UST",
        ] {
            let (t, _, _) = ticker_of(pair).unwrap();
            assert_eq!(s(&format!("BITFINEX:{t}")), format!("t{pair}"), "{pair}");
        }
        assert_eq!(
            ticker_of("ADAUST"),
            Some(("ADAUSDT".into(), "ADA".into(), "USDT".into()))
        );
        assert_eq!(ticker_of("TESTBTC:TESTUSD"), None);
    }

    #[test]
    fn parses_candles_in_bitfinex_order() {
        let v: serde_json::Value =
            serde_json::from_str("[[1700000060000,10,12,13,9,2.5],[1700000000000,8,10,11,7,1]]").unwrap();
        let b = parse_candles(&v).unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!(
            (b[1].time, b[1].open, b[1].high, b[1].low, b[1].close, b[1].volume),
            (1_700_000_060_000, 10.0, 13.0, 9.0, 12.0, 2.5)
        );
        assert!(parse_candles(&serde_json::json!(["error", 10020, "limit: invalid"])).is_err());
        let te = serde_json::json!([9, "te", [1, 1700000000123i64, -0.25, 50100]]);
        assert_eq!(parse_trade(&te), Some((1_700_000_000_123, 50100.0, 0.25)));
        assert_eq!(
            parse_trade(&serde_json::json!([9, "tu", [1, 1700000000123i64, -0.25, 50100]])),
            None
        );
    }

    #[test]
    fn ticks_are_five_significant_digits() {
        assert_eq!(tick_at(50642.0), 1.0);
        assert_eq!(tick_at(1497.8), 0.1);
        assert_eq!(tick_at(0.012345), 1e-6);
        assert_eq!(tick_at(0.0), 1e-8);
    }
}
