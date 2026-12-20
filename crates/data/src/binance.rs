//! Binance spot and USDⓈ-M perpetual futures: REST klines for history,
//! websocket klines for live bars, exchangeInfo for the symbol lists.
//! Public endpoints, no key needed. Perpetuals are `BINANCE:BTCUSDT.P`
//! (TradingView's name), served by the futures API (`fapi`).

use crate::provider::{self, Error, Live, Provider, Result, num};
use opentern_core::{AssetKind, Bar, Follows, Symbol, Timeframe};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Binance's REST hosts. `data-api.binance.vision` is Binance's public
/// market-data mirror (the same data, nothing else), which some networks
/// that block `api.binance.com` still reach (Jio in India points its DNS
/// at a dead address). Opentern only reads public market data, so the
/// mirror goes first; the first host that answers is remembered.
const REST: [&str; 2] = ["https://data-api.binance.vision", "https://api.binance.com"];
static REST_AT: AtomicUsize = AtomicUsize::new(0);
/// Websocket hosts, in the same order.
const WS: [(&str, u16); 2] = [("data-stream.binance.vision", 443), ("stream.binance.com", 9443)];
static WS_AT: AtomicUsize = AtomicUsize::new(0);
const PAGE: usize = 1000;
/// The futures API (perpetuals): one host, and its stream host.
const FAPI: [&str; 1] = ["https://fapi.binance.com"];
static FAPI_AT: AtomicUsize = AtomicUsize::new(0);
const FSTREAM: (&str, u16) = ("fstream.binance.com", 443);

pub struct Binance {
    agent: provider::Shared,
    /// USDⓈ-M perpetual futures instead of spot.
    perp: bool,
}

impl Default for Binance {
    fn default() -> Self {
        Binance {
            agent: provider::Shared,
            perp: false,
        }
    }
}

/// "BINANCE:BTCUSDT" → "BTCUSDT"; "BINANCE:BTCUSDT.P" → "BTCUSDT".
pub(crate) fn pair(sym: &Symbol) -> &str {
    let t = sym.ticker();
    t.strip_suffix(".P").unwrap_or(t)
}

/// Whether a symbol is a perpetual future (`….P`, TradingView's name).
pub fn is_perp(sym: &Symbol) -> bool {
    sym.ticker().ends_with(".P")
}

/// GET `path` (e.g. `/api/v3/depth?…`) from whichever REST host answers.
/// Any failure tries the other host (`api.binance.com` refuses some
/// countries with an HTTP error); when both fail, an answer from the
/// service beats "couldn't connect".
pub(crate) fn get(agent: &ureq::Agent, path: &str) -> Result<serde_json::Value> {
    get_from(agent, &REST, &REST_AT, path)
}

/// GET `path` from the futures API (perpetuals: `/fapi/v1/…`).
pub(crate) fn get_futures(agent: &ureq::Agent, path: &str) -> Result<serde_json::Value> {
    get_from(agent, &FAPI, &FAPI_AT, path)
}

fn get_from(agent: &ureq::Agent, hosts: &[&str], at: &AtomicUsize, path: &str) -> Result<serde_json::Value> {
    let start = at.load(Ordering::Relaxed);
    let mut err = Error::Offline;
    for k in 0..hosts.len() {
        let i = (start + k) % hosts.len();
        match provider::get_json_refusal(agent, &format!("{}{path}", hosts[i])) {
            Ok(v) => {
                at.store(i, Ordering::Relaxed);
                return Ok(v);
            }
            // "Invalid symbol" and the like: every host says the same, and
            // asking the next one can mean a long connect timeout on a
            // network that blocks it (a coin lookup held search's Enter).
            Err((e, true)) => return Err(e),
            Err((Error::Offline, _)) => {}
            Err((e, _)) => err = e,
        }
    }
    Err(err)
}

/// Opens a websocket on `path` with whichever stream host answers.
fn websocket(path: &str) -> Result<(provider::Socket, std::net::TcpStream)> {
    let start = WS_AT.load(Ordering::Relaxed);
    let mut last = Error::Offline;
    for k in 0..WS.len() {
        let i = (start + k) % WS.len();
        match provider::websocket(WS[i].0, WS[i].1, path) {
            Ok(ws) => {
                WS_AT.store(i, Ordering::Relaxed);
                return Ok(ws);
            }
            // A region block (451) is the same at the other host, and a
            // timeout there mustn't hide it: the caller waits long on it.
            Err(e) if e.permanent() => return Err(e),
            Err(Error::Offline) => {}
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// A spot market-data websocket on `path` (the order book uses this).
pub(crate) fn spot_websocket(path: &str) -> Result<(provider::Socket, std::net::TcpStream)> {
    websocket(path)
}

/// A futures market-data websocket on `path`.
pub(crate) fn futures_websocket(path: &str) -> Result<(provider::Socket, std::net::TcpStream)> {
    provider::websocket(FSTREAM.0, FSTREAM.1, path)
}

/// Binance's name for an interval, if it has one.
pub fn interval(tf: Timeframe) -> Option<String> {
    use opentern_core::Unit::*;
    let s = match (tf.unit, tf.count) {
        (Second, 1) => "1s",
        (Minute, n @ (1 | 3 | 5 | 15 | 30)) => return Some(format!("{n}m")),
        (Hour, n @ (1 | 2 | 4 | 6 | 8 | 12)) => return Some(format!("{n}h")),
        (Day, 1) => "1d",
        (Day, 3) => "3d",
        (Week, 1) => "1w",
        (Month, 1) => "1M",
        _ => return None,
    };
    Some(s.to_string())
}

pub(crate) fn parse_klines(v: &serde_json::Value) -> Result<Vec<Bar>> {
    let rows = v
        .as_array()
        .ok_or_else(|| Error::Bad(format!("Binance: {}", v["msg"].as_str().unwrap_or("unexpected reply"))))?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            Some(Bar {
                time: r.get(0)?.as_i64()?,
                open: num(r.get(1)?)?,
                high: num(r.get(2)?)?,
                low: num(r.get(3)?)?,
                close: num(r.get(4)?)?,
                quote_volume: r.get(7).and_then(num),
                volume: num(r.get(5)?)?,
            })
        })
        .collect())
}

/// A kline websocket message → the bar it carries.
pub(crate) fn parse_ws_kline(v: &serde_json::Value) -> Option<Bar> {
    let k = &v["k"];
    Some(Bar {
        time: k["t"].as_i64()?,
        open: num(&k["o"])?,
        high: num(&k["h"])?,
        low: num(&k["l"])?,
        close: num(&k["c"])?,
        quote_volume: num(&k["q"]),
        volume: num(&k["v"])?,
    })
}

impl Binance {
    /// Perpetual futures.
    pub fn perp() -> Binance {
        Binance {
            perp: true,
            ..Binance::default()
        }
    }

    fn rest(&self, path: &str) -> Result<serde_json::Value> {
        if self.perp {
            get_from(&self.agent, &FAPI, &FAPI_AT, path)
        } else {
            get(&self.agent, path)
        }
    }

    fn klines(&self, sym: &Symbol, tf: Timeframe, query: &str) -> Result<Vec<Bar>> {
        let iv = interval(tf).ok_or_else(|| Error::Bad(format!("Binance has no {} bars", tf.label())))?;
        let api = if self.perp { "/fapi/v1" } else { "/api/v3" };
        let path = format!("{api}/klines?symbol={}&interval={iv}&limit={PAGE}{query}", pair(sym));
        parse_klines(&self.rest(&path)?)
    }

    /// Every USDⓈ-M perpetual trading now (`BINANCE:BTCUSDT.P`).
    pub fn perps(&self) -> Result<Vec<Symbol>> {
        self.perps_where(|status| status == "TRADING")
    }

    /// The USDⓈ-M perpetuals Binance stopped trading (settled or closed):
    /// search still finds them, marked delisted.
    pub fn delisted_perps(&self) -> Result<Vec<Symbol>> {
        self.perps_where(|status| !matches!(status, "TRADING" | "PENDING_TRADING"))
    }

    fn perps_where(&self, status: fn(&str) -> bool) -> Result<Vec<Symbol>> {
        let v = get_from(&self.agent, &FAPI, &FAPI_AT, "/fapi/v1/exchangeInfo")?;
        let list = v["symbols"]
            .as_array()
            .ok_or_else(|| Error::Bad("Binance: unexpected futures list".into()))?;
        Ok(list
            .iter()
            // Shares, commodities and currencies are `TRADIFI_PERPETUAL`.
            .filter(|s| {
                matches!(s["contractType"].as_str(), Some("PERPETUAL" | "TRADIFI_PERPETUAL"))
                    && s["status"].as_str().is_some_and(status)
            })
            .filter_map(|s| {
                let mut sym = listed(s)?;
                sym.id.push_str(".P");
                let follows = match s["underlyingType"].as_str() {
                    Some("EQUITY") => Some(Follows::Stock),
                    Some("COMMODITY") => Some(Follows::Commodity),
                    Some("FX") => Some(Follows::Forex),
                    _ => None,
                };
                sym.description = opentern_core::perp_description(
                    s["baseAsset"].as_str().unwrap_or_default(),
                    s["quoteAsset"].as_str().unwrap_or_default(),
                    follows,
                );
                Some(sym)
            })
            .collect())
    }

    /// A perpetual's funding rate (a fraction, per period) and when it's
    /// next paid (ms).
    pub fn funding(&self, sym: &Symbol) -> Result<(f64, i64)> {
        let v = get_from(
            &self.agent,
            &FAPI,
            &FAPI_AT,
            &format!("/fapi/v1/premiumIndex?symbol={}", pair(sym)),
        )?;
        let rate = num(&v["lastFundingRate"]).ok_or_else(|| Error::Bad("Binance: no funding rate".into()))?;
        let next = v["nextFundingTime"].as_i64().unwrap_or(0);
        Ok((rate, next))
    }

    /// One symbol's lot step (`LOT_SIZE` → `stepSize`), which TradingView
    /// uses as `syminfo.mincontract`: strategy sizes round down to it.
    pub fn min_qty(&self, ticker: &str) -> Result<f64> {
        let v = get(&self.agent, &format!("/api/v3/exchangeInfo?symbol={ticker}"))?;
        v["symbols"]
            .get(0)
            .and_then(lot_step)
            .ok_or_else(|| Error::Bad("Binance: no lot size".into()))
    }

    /// Every symbol currently trading on Binance spot.
    pub fn symbols(&self) -> Result<Vec<Symbol>> {
        let v = get(&self.agent, "/api/v3/exchangeInfo?symbolStatus=TRADING")?;
        let list = v["symbols"]
            .as_array()
            .ok_or_else(|| Error::Bad("Binance: unexpected symbol list".into()))?;
        Ok(list.iter().filter_map(listed).collect())
    }

    /// The spot pairs Binance stopped trading (`BREAK`): search still finds
    /// them, marked delisted, and their charts end where trading stopped.
    pub fn delisted(&self) -> Result<Vec<Symbol>> {
        let v = get(&self.agent, "/api/v3/exchangeInfo?symbolStatus=BREAK")?;
        let list = v["symbols"]
            .as_array()
            .ok_or_else(|| Error::Bad("Binance: unexpected symbol list".into()))?;
        Ok(list.iter().filter_map(listed).collect())
    }

    /// One pair, asked of Binance right away (a coin listed since the
    /// symbol lists were last fetched); `None` when it isn't trading.
    pub fn symbol(&self, ticker: &str) -> Option<Symbol> {
        if ticker.is_empty() || !ticker.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        let v = get(&self.agent, &format!("/api/v3/exchangeInfo?symbol={ticker}")).ok()?;
        v["symbols"]
            .as_array()?
            .iter()
            .find(|s| s["status"] == "TRADING")
            .and_then(listed)
    }
}

/// A pair from exchangeInfo.
fn listed(s: &serde_json::Value) -> Option<Symbol> {
    let ticker = s["symbol"].as_str()?;
    let base = s["baseAsset"].as_str()?;
    let quote = s["quoteAsset"].as_str()?;
    let tick = s["filters"]
        .as_array()?
        .iter()
        .find(|f| f["filterType"] == "PRICE_FILTER")
        .and_then(|f| num(&f["tickSize"]))
        .filter(|t| *t > 0.0)
        .unwrap_or(0.01);
    Some(Symbol {
        id: format!("BINANCE:{ticker}"),
        description: format!("{base} / {quote}"),
        kind: AssetKind::Crypto,
        currency: quote.to_string(),
        tick_size: tick,
        min_qty: lot_step(s).unwrap_or(0.0),
        timezone: "UTC".into(),
    })
}

/// A symbol's `LOT_SIZE` step from exchangeInfo.
fn lot_step(s: &serde_json::Value) -> Option<f64> {
    s["filters"]
        .as_array()?
        .iter()
        .find(|f| f["filterType"] == "LOT_SIZE")
        .and_then(|f| num(&f["stepSize"]))
        .filter(|t| *t > 0.0)
}

impl Provider for Binance {
    fn natives(&self) -> Vec<Timeframe> {
        [
            "1s", "1m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "6h", "8h", "12h", "1D", "3D", "1W", "1M",
        ]
        .iter()
        .filter_map(|s| Timeframe::parse(s))
        .collect()
    }

    fn latest(&self, sym: &Symbol, tf: Timeframe, n: usize) -> Result<Vec<Bar>> {
        let mut bars = self.klines(sym, tf, "")?;
        while bars.len() < n {
            let Some(first) = bars.first() else { break };
            let older = self.before(sym, tf, first.time, n - bars.len())?;
            if older.is_empty() {
                break;
            }
            bars.splice(0..0, older);
        }
        Ok(bars)
    }

    fn since(&self, sym: &Symbol, tf: Timeframe, start: i64) -> Result<Vec<Bar>> {
        let mut out = Vec::new();
        let mut from = start;
        loop {
            let page = self.klines(sym, tf, &format!("&startTime={from}"))?;
            let n = page.len();
            if let Some(last) = page.last() {
                from = last.time + 1;
            }
            out.extend(page);
            if n < PAGE {
                return Ok(out);
            }
        }
    }

    fn before(&self, sym: &Symbol, tf: Timeframe, end: i64, n: usize) -> Result<Vec<Bar>> {
        // Several pages at once on spot: a page weighs 2 of the 6,000 a
        // minute, and `limits` spaces them, so even the biggest load stays
        // far inside it. A perpetual's page weighs 10 of 2,400: those go
        // one after another.
        if let Some(ms) = tf.millis().filter(|_| !self.perp && n > PAGE) {
            return provider::page_back_at_once(
                |e| self.klines(sym, tf, &format!("&endTime={e}")),
                end,
                n,
                ms * PAGE as i64,
                PAGE,
            );
        }
        let mut out: Vec<Bar> = Vec::new();
        let mut end = end - 1;
        while out.len() < n {
            let page = self.klines(sym, tf, &format!("&endTime={end}"))?;
            let Some(first) = page.first() else { break };
            end = first.time - 1;
            let full = page.len() == PAGE;
            out.splice(0..0, page);
            if !full {
                break;
            }
        }
        if out.len() > n {
            out.drain(..out.len() - n);
        }
        Ok(out)
    }

    fn stream(&self, sym: &Symbol, tf: Timeframe, sink: &mut dyn FnMut(Live) -> bool) -> Result<()> {
        let iv = interval(tf).ok_or_else(|| Error::Bad(format!("Binance has no {} bars", tf.label())))?;
        let stream = format!("{}@kline_{iv}", pair(sym).to_lowercase());
        // Futures market streams moved under /market (checked Nov 2026: the
        // old /ws/ path still connects but sends nothing).
        let (mut ws, _tcp) = if self.perp {
            provider::websocket(FSTREAM.0, FSTREAM.1, &format!("/market/ws/{stream}"))?
        } else {
            websocket(&format!("/ws/{stream}"))?
        };
        let mut alive = provider::Alive::default();
        loop {
            let item = match provider::read_text(&mut ws, &mut alive)? {
                Some(text) => serde_json::from_str::<serde_json::Value>(&text)
                    .ok()
                    .as_ref()
                    .and_then(parse_ws_kline)
                    .map(Live::Bar)
                    .unwrap_or(Live::Idle),
                None => Live::Idle,
            };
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
    fn exact_quote_turnover_is_not_close_times_volume() {
        let bars = parse_klines(&serde_json::json!([[1, "1", "4", "1", "3", "10", 2, "21.5"]])).unwrap();
        assert_eq!(bars[0].quote_volume, Some(21.5));
        assert_ne!(bars[0].quote_volume, Some(bars[0].volume * bars[0].close));
        let live =
            parse_ws_kline(&serde_json::json!({"k":{"t":1,"o":"1","h":"4","l":"1","c":"3","v":"10","q":"21.5"}}))
                .unwrap();
        assert_eq!(live.quote_volume, Some(21.5));
    }

    #[test]
    fn parses_rest_klines() {
        let v: serde_json::Value = serde_json::from_str(
            r#"[[1700000000000,"36500.10","36600.00","36400.00","36550.50","12.5",1700000059999,"0",10,"0","0","0"]]"#,
        )
        .unwrap();
        let bars = parse_klines(&v).unwrap();
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].time, 1_700_000_000_000);
        assert_eq!(bars[0].open, 36500.10);
        assert_eq!(bars[0].volume, 12.5);
        let err: serde_json::Value = serde_json::from_str(r#"{"code":-1121,"msg":"Invalid symbol."}"#).unwrap();
        assert!(parse_klines(&err).is_err());
    }

    #[test]
    fn parses_ws_kline() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"e":"kline","E":1,"s":"BTCUSDT","k":{"t":1700000000000,"T":1700000059999,"s":"BTCUSDT","i":"1m","o":"1.0","c":"2.0","h":"3.0","l":"0.5","v":"10","x":false}}"#,
        )
        .unwrap();
        let b = parse_ws_kline(&v).unwrap();
        assert_eq!((b.open, b.high, b.low, b.close, b.volume), (1.0, 3.0, 0.5, 2.0, 10.0));
    }

    /// A one-shot HTTP server on localhost answering `body`.
    fn serve(body: &'static str) -> String {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut buf = [0u8; 4096];
                let _ = c.read(&mut buf);
                let _ = write!(
                    c,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn falls_back_to_a_host_that_answers_and_remembers_it() {
        // Nothing listens on a port that was bound and then dropped.
        let dead = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", l.local_addr().unwrap())
        };
        let live = serve(r#"{"ok":true}"#);
        let hosts = [dead.as_str(), live.as_str()];
        let at = AtomicUsize::new(0);
        let agent = provider::agent();
        assert_eq!(get_from(&agent, &hosts, &at, "/x").unwrap()["ok"], true);
        assert_eq!(at.load(Ordering::Relaxed), 1);
        // Both down: couldn't connect.
        let dead2 = [dead.as_str(), dead.as_str()];
        assert!(matches!(get_from(&agent, &dead2, &at, "/x"), Err(Error::Offline)));
    }

    /// A one-shot HTTP server on localhost answering `status` to everything.
    fn serve_status(status: &'static str) -> String {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut buf = [0u8; 4096];
                let _ = c.read(&mut buf);
                let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn a_region_block_stops_at_once_without_asking_the_mirror() {
        // Binance answers the United States with 451: the mirror would say
        // the same, so there's no point asking it, and only leaving through
        // somewhere else will help.
        let blocked = serve_status("451 Unavailable For Legal Reasons");
        let live = serve(r#"{"ok":true}"#);
        let hosts = [blocked.as_str(), live.as_str()];
        let at = AtomicUsize::new(0);
        let agent = provider::agent();
        assert!(
            matches!(get_from(&agent, &hosts, &at, "/x"), Err(Error::Blocked)),
            "a 451 reads as a region block, not a passing error"
        );
        assert_eq!(at.load(Ordering::Relaxed), 0, "the mirror wasn't asked");
        assert!(Error::Blocked.permanent(), "waiting won't change it");
    }

    #[test]
    fn interval_names() {
        let n = |s| interval(Timeframe::parse(s).unwrap());
        assert_eq!(n("1h").as_deref(), Some("1h"));
        assert_eq!(n("1D").as_deref(), Some("1d"));
        assert_eq!(n("1M").as_deref(), Some("1M"));
        assert_eq!(n("45m"), None);
    }
}
