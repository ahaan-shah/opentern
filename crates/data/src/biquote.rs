//! Biquote market data provider: free, keyless forex and spot metals over
//! REST (`/api/...`) and SignalR over WebSocket (`/hubs/tick`).
//!
//! Supported native intervals: `1m`, `5m`, `15m`, `30m`, `1h`, `4h`, `1d`.
//! Higher/other intervals (`3m`, `45m`, `2h`, `3h`, `1W`, `1M`, ...) are
//! resampled locally by `resample`.
//!
//! Maximum available server history on `/api/{symbol}/ohlc` (verified live):
//! - `1m`: ~301 bars (~5 hours)
//! - `5m`: ~289 bars (~24 hours)
//! - `15m`: ~193 bars (~2 days)
//! - `30m`: ~193 bars (~4 days)
//! - `1h`: ~169 bars (~7-9 days)
//! - `4h`: ~181 bars (~1+ month)
//! - `1d`: ~500 bars (~1.5+ years of trading days)
//!
//! Because server retention is rolling, Opentern's SQLite cache (`Cache`)
//! preserves previously downloaded candles across sessions and merges
//! incremental updates without clearing older history.

use crate::builder::BarBuilder;
use crate::provider::{self, Error, Live, Provider, Result, num};
use jiff::tz::TimeZone;
use opentern_core::{AssetKind, Bar, Symbol, Timeframe, Unit};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

const BASE: &str = "https://biquote.io";
const WS_HOST: &str = "biquote.io";
const WS_PORT: u16 = 443;
const MAX_OHLC_LIMIT: usize = 1000;
const SIGNALR_SEP: char = '\x1e';
const SIGNALR_PING_EVERY: Duration = Duration::from_secs(15);

/// Prioritized Forex and Gold instruments (in canonical display order).
pub const PRIORITIZED: [&str; 8] = [
    "EURUSD", "GBPUSD", "USDJPY", "USDCHF", "AUDUSD", "USDCAD", "NZDUSD", "XAUUSD",
];

/// Global SignalR connection state for UI status display.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ConnState {
    #[default]
    Idle,
    Connecting,
    Connected,
    Reconnecting(String),
    Closed,
}

/// Live quote and freshness metadata per Biquote symbol.
#[derive(Clone, Debug, PartialEq)]
pub struct Freshness {
    pub symbol: String,
    pub bid: f64,
    pub ask: f64,
    pub mid: f64,
    pub spread: f64,
    pub quote_time_ms: i64,
    pub received_at_ms: i64,
    pub market_state: Option<String>,
    pub stale: Option<bool>,
    pub quote_age_secs: Option<i64>,
    pub source: Option<String>,
    pub via_signalr: bool,
}

static CONN_STATE: OnceLock<RwLock<ConnState>> = OnceLock::new();
static FRESHNESS: OnceLock<RwLock<HashMap<String, Freshness>>> = OnceLock::new();
static INVOCATION_SEQ: AtomicU64 = AtomicU64::new(1);

fn conn_lock() -> &'static RwLock<ConnState> {
    CONN_STATE.get_or_init(|| RwLock::new(ConnState::Idle))
}

fn freshness_lock() -> &'static RwLock<HashMap<String, Freshness>> {
    FRESHNESS.get_or_init(|| RwLock::new(HashMap::new()))
}

fn set_conn_state(state: ConnState) {
    if let Ok(mut g) = conn_lock().write() {
        *g = state;
    }
}

/// Current Biquote SignalR connection state.
pub fn connection_status() -> ConnState {
    conn_lock().read().map(|g| g.clone()).unwrap_or(ConnState::Idle)
}

/// Latest known quote/freshness snapshot for `sym` (if seen in this run).
pub fn freshness(sym: &Symbol) -> Option<Freshness> {
    let key = biquote_symbol(sym);
    freshness_lock().read().ok()?.get(&key).cloned()
}

fn record_tick(tick: &BiquoteTick, via_signalr: bool) {
    let now = provider::now_ms();
    if let Ok(mut g) = freshness_lock().write() {
        let prev = g.get(&tick.symbol).cloned();
        let market_state = tick
            .market_state
            .clone()
            .or_else(|| prev.as_ref().and_then(|p| p.market_state.clone()));
        let quote_age_secs = Some(
            tick.quote_age_secs
                .filter(|age| *age >= 0)
                .unwrap_or_else(|| (now.saturating_sub(tick.time_ms) / 1000).max(0)),
        );
        let closed = market_state
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("closed"));
        let stale = match (tick.stale, quote_age_secs) {
            (Some(true), _) => Some(true),
            (_, Some(age)) => Some(age > 300 || closed),
            (Some(false), None) => Some(false),
            (None, None) => prev.as_ref().and_then(|p| p.stale),
        };
        g.insert(
            tick.symbol.clone(),
            Freshness {
                symbol: tick.symbol.clone(),
                bid: tick.bid,
                ask: tick.ask,
                mid: tick.mid,
                spread: tick.spread,
                quote_time_ms: tick.time_ms,
                received_at_ms: now,
                market_state,
                stale,
                quote_age_secs,
                source: tick.source.clone().or_else(|| prev.and_then(|p| p.source)),
                via_signalr,
            },
        );
    }
}

fn record_sub_state(state: &SubState) {
    let now = provider::now_ms();
    if let Ok(mut g) = freshness_lock().write() {
        let entry = g.entry(state.symbol.clone()).or_insert_with(|| Freshness {
            symbol: state.symbol.clone(),
            bid: 0.0,
            ask: 0.0,
            mid: 0.0,
            spread: 0.0,
            quote_time_ms: now.saturating_sub(
                state
                    .quote_age_secs
                    .filter(|age| *age >= 0)
                    .unwrap_or(0)
                    .saturating_mul(1000),
            ),
            received_at_ms: now,
            market_state: None,
            stale: Some(true),
            quote_age_secs: None,
            source: None,
            via_signalr: true,
        });
        entry.market_state = Some(state.state.clone());
        entry.quote_age_secs = state.quote_age_secs.filter(|age| *age >= 0);
        let has_quote = entry.bid.is_finite() && entry.bid > 0.0 && entry.ask.is_finite() && entry.ask > 0.0;
        if !has_quote {
            entry.stale = Some(true);
        } else if let Some(age) = entry.quote_age_secs {
            entry.stale = Some(age > 300 || state.state.eq_ignore_ascii_case("closed"));
        } else if state.state.eq_ignore_ascii_case("closed") {
            entry.stale = Some(true);
        }
        entry.received_at_ms = now;
        entry.via_signalr = true;
    }
}

/// Whether `f` represents a fresh (non-delayed) quote at `now_ms`.
pub fn is_fresh(f: &Freshness, now_ms: i64) -> bool {
    if f.market_state
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("closed"))
    {
        return false;
    }
    if f.stale == Some(true) {
        return false;
    }
    let quote_age_ms = now_ms.saturating_sub(f.quote_time_ms);
    let recv_age_ms = now_ms.saturating_sub(f.received_at_ms);
    (0..120_000).contains(&quote_age_ms) && (0..120_000).contains(&recv_age_ms)
}

pub struct Biquote {
    agent: provider::Shared,
    base: String,
}

impl Default for Biquote {
    fn default() -> Self {
        Biquote {
            agent: provider::Shared,
            base: BASE.to_string(),
        }
    }
}

/// Maps an OpenTern [`Symbol`] to the Biquote instrument ticker:
/// - `BIQUOTE:EURUSD` -> `EURUSD`
/// - `BIQUOTE:XAUUSD` -> `XAUUSD`
/// - `FX:EURUSD` / `FX:EURUSD=X` -> `EURUSD`
/// - `FX:INR` -> `USDINR`
/// - `OANDA:EUR_USD` -> `EURUSD`
pub fn biquote_symbol(sym: &Symbol) -> String {
    let upper = normalize_ticker(sym.ticker());
    if sym.exchange() == "FX" && upper.len() == 3 {
        return format!("USD{upper}");
    }
    upper
}

/// Normalizes provider ticker variants to Biquote's compact instrument name.
pub fn normalize_ticker(ticker: &str) -> String {
    let ticker = ticker.trim();
    let ticker = ticker.strip_suffix("=X").unwrap_or(ticker);
    ticker
        .chars()
        .filter(|c| *c != '_' && *c != '/')
        .collect::<String>()
        .to_ascii_uppercase()
}

/// Maps an OpenTern [`Timeframe`] to a Biquote OHLC interval parameter.
pub fn interval(tf: Timeframe) -> Option<&'static str> {
    Some(match (tf.unit, tf.count) {
        (Unit::Minute, 1) => "1m",
        (Unit::Minute, 5) => "5m",
        (Unit::Minute, 15) => "15m",
        (Unit::Minute, 30) => "30m",
        (Unit::Hour, 1) => "1h",
        (Unit::Hour, 4) => "4h",
        (Unit::Day, 1) => "1d",
        _ => return None,
    })
}

/// Cache refresh point, half the observed rolling retention to leave overlap.
pub(crate) fn refresh_after(tf: Timeframe) -> Option<usize> {
    Some(match (tf.unit, tf.count) {
        (Unit::Minute, 1) => 150,
        (Unit::Minute, 5) => 144,
        (Unit::Minute, 15 | 30) => 96,
        (Unit::Hour, 1) => 84,
        (Unit::Hour, 4) => 90,
        (Unit::Day, 1) => 250,
        _ => return None,
    })
}

/// Parsed live or latest Biquote quote tick.
#[derive(Clone, Debug, PartialEq)]
pub struct BiquoteTick {
    pub symbol: String,
    pub time_ms: i64,
    pub bid: f64,
    pub ask: f64,
    pub mid: f64,
    pub spread: f64,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub day_diff_pct: Option<f64>,
    pub market_state: Option<String>,
    pub stale: Option<bool>,
    pub quote_age_secs: Option<i64>,
    pub source: Option<String>,
}

/// SignalR `ReceiveSubscriptionState` element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubState {
    pub symbol: String,
    pub state: String,
    pub quote_age_secs: Option<i64>,
    pub seeded: bool,
}

/// Decoded SignalR JSON Hub Protocol message.
#[derive(Clone, Debug, PartialEq)]
pub enum SignalrMsg {
    ReceiveTick(BiquoteTick),
    SubscriptionState(Vec<SubState>),
    Ping,
    Close(Option<String>),
    Completion(Option<String>),
    Other,
}

fn valid_price(p: f64) -> bool {
    p.is_finite() && p > 0.0
}

/// Parses a Biquote `/api/{symbol}/ohlc` response into bars sorted oldest-first,
/// deduplicated by timestamp, and filtered for valid OHLC data.
pub(crate) fn parse_ohlc(v: &serde_json::Value) -> Result<Vec<Bar>> {
    let Some(rows) = v["bars"].as_array() else {
        let msg = v["message"]
            .as_str()
            .or_else(|| v["error"].as_str())
            .or_else(|| v["title"].as_str())
            .unwrap_or("unexpected reply");
        return Err(Error::Bad(format!("Biquote: {msg}.")));
    };
    let mut bars: Vec<Bar> = rows
        .iter()
        .filter_map(|r| {
            let time = provider::parse_time(r["openTime"].as_str()?)?;
            let open = num(&r["open"])?;
            let high = num(&r["high"])?;
            let low = num(&r["low"])?;
            let close = num(&r["close"])?;
            if !valid_price(open)
                || !valid_price(high)
                || !valid_price(low)
                || !valid_price(close)
                || high < low
                || high < open.max(close)
                || low > open.min(close)
            {
                return None;
            }
            let vol = num(&r["volume"]).filter(|x| x.is_finite() && *x > 0.0);
            let tick_vol = num(&r["tickVolume"]).filter(|x| x.is_finite() && *x >= 0.0);
            let volume = vol.or(tick_vol).unwrap_or(0.0);
            Some(Bar {
                time,
                open,
                high,
                low,
                close,
                volume,
            })
        })
        .collect();
    if !rows.is_empty() && bars.is_empty() {
        return Err(Error::Bad("Biquote returned no valid bars.".into()));
    }
    // Preserve the newest occurrence if duplicate timestamps appear.
    bars.sort_by_key(|b| b.time);
    let mut deduped: Vec<Bar> = Vec::with_capacity(bars.len());
    for b in bars {
        if let Some(last) = deduped.last_mut()
            && last.time == b.time
        {
            *last = b;
        } else {
            deduped.push(b);
        }
    }
    Ok(deduped)
}

/// Parses one Biquote tick object (from REST `/api/{symbol}`, `/api/latest`,
/// or SignalR `ReceiveTick`).
pub(crate) fn parse_tick(v: &serde_json::Value) -> Option<BiquoteTick> {
    let symbol = normalize_ticker(v["symbol"].as_str()?);
    if symbol.is_empty() {
        return None;
    }
    let time_ms = provider::parse_time(v["timestamp"].as_str()?)?;
    let bid_raw = num(&v["bid"]).filter(|x| valid_price(*x));
    let ask_raw = num(&v["ask"]).filter(|x| valid_price(*x));
    let mid_raw = num(&v["mid"]).filter(|x| valid_price(*x));
    let mid = match (mid_raw, bid_raw, ask_raw) {
        (Some(m), _, _) => m,
        (None, Some(b), Some(a)) => (b + a) / 2.0,
        (None, Some(b), None) => b,
        (None, None, Some(a)) => a,
        (None, None, None) => return None,
    };
    let bid = bid_raw.unwrap_or(mid);
    let ask = ask_raw.unwrap_or(mid);
    let spread = num(&v["spread"])
        .filter(|x| x.is_finite() && *x >= 0.0)
        .unwrap_or_else(|| (ask - bid).max(0.0));
    Some(BiquoteTick {
        symbol,
        time_ms,
        bid,
        ask,
        mid,
        spread,
        high: num(&v["high"]).filter(|x| valid_price(*x)),
        low: num(&v["low"]).filter(|x| valid_price(*x)),
        day_diff_pct: num(&v["dayDiffPercent"]).filter(|x| x.is_finite()),
        market_state: v["marketState"].as_str().map(str::to_string),
        stale: v["stale"].as_bool(),
        quote_age_secs: v["quoteAgeSeconds"].as_i64().filter(|age| *age >= 0),
        source: v["source"].as_str().map(str::to_string),
    })
}

/// Parses `/api/latest?symbols=...` response map.
pub(crate) fn parse_latest_map(v: &serde_json::Value) -> HashMap<String, BiquoteTick> {
    let Some(obj) = v.as_object() else {
        return HashMap::new();
    };
    let mut out = HashMap::with_capacity(obj.len());
    for (k, val) in obj {
        if let Some(t) = parse_tick(val) {
            out.insert(normalize_ticker(k), t);
        }
    }
    out
}

/// Parses a raw SignalR WebSocket text payload (possibly containing multiple
/// `\x1e`-separated JSON messages).
pub(crate) fn parse_signalr_frames(raw: &str) -> Vec<SignalrMsg> {
    let mut out = Vec::new();
    for chunk in raw.split(SIGNALR_SEP) {
        let trimmed = chunk.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let msg = match v["type"].as_i64() {
            Some(1) => match v["target"].as_str() {
                Some("ReceiveTick") => v["arguments"]
                    .get(0)
                    .and_then(parse_tick)
                    .map(SignalrMsg::ReceiveTick)
                    .unwrap_or(SignalrMsg::Other),
                Some("ReceiveSubscriptionState") => {
                    let states = v["arguments"]
                        .get(0)
                        .and_then(|a| a.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|item| {
                                    Some(SubState {
                                        symbol: normalize_ticker(item["symbol"].as_str()?),
                                        state: item["state"].as_str()?.to_string(),
                                        quote_age_secs: item["quoteAgeSeconds"].as_i64().filter(|age| *age >= 0),
                                        seeded: item["seeded"].as_bool().unwrap_or(false),
                                    })
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    SignalrMsg::SubscriptionState(states)
                }
                _ => SignalrMsg::Other,
            },
            Some(3) => SignalrMsg::Completion(v["error"].as_str().map(str::to_string)),
            Some(6) => SignalrMsg::Ping,
            Some(7) => SignalrMsg::Close(v["error"].as_str().map(str::to_string)),
            _ => SignalrMsg::Other,
        };
        out.push(msg);
    }
    out
}

/// Parses Biquote `/api/symbols?quotedWithinDays=7` list into OpenTern symbols
/// (Forex and non-USDT Commodity spot instruments, excluding local Turkish
/// `_HRM`/`_HKN` bazaar suffixes).
pub(crate) fn parse_symbols(v: &serde_json::Value) -> Result<Vec<Symbol>> {
    let Some(rows) = v.as_array() else {
        return Err(Error::Bad("Biquote: unexpected symbol list.".into()));
    };
    let mut out = Vec::new();
    for r in rows {
        let Some(name) = r["name"].as_str().map(str::trim).filter(|n| {
            !n.is_empty() && n.is_ascii() && n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'/'))
        }) else {
            continue;
        };
        let normalized_name = normalize_ticker(name);
        let kind = match r["type"].as_str() {
            Some("Forex") if normalized_name.len() == 6 && normalized_name.bytes().all(|b| b.is_ascii_alphabetic()) => {
                AssetKind::Forex
            }
            Some("Commodity") if !name.to_ascii_uppercase().ends_with("USDT") => AssetKind::Commodity,
            _ => continue,
        };
        if r["isActive"].as_bool() == Some(false) {
            continue;
        }
        let upper = if kind == AssetKind::Forex {
            normalized_name
        } else {
            name.to_ascii_uppercase()
        };
        let tick = num(&r["tickSize"])
            .filter(|t| t.is_finite() && *t > 0.0)
            .unwrap_or_else(|| {
                if kind == AssetKind::Forex {
                    opentern_core::forex_tick(&upper)
                } else {
                    0.01
                }
            });
        let currency = if kind == AssetKind::Forex {
            upper.get(3..).unwrap_or_default().to_string()
        } else {
            r["currency"]
                .as_str()
                .filter(|c| !c.is_empty())
                .unwrap_or("USD")
                .to_string()
        };
        let description = r["description"]
            .as_str()
            .filter(|d| !d.is_empty())
            .unwrap_or(&upper)
            .to_string();
        out.push(Symbol {
            id: format!("BIQUOTE:{upper}"),
            description,
            kind,
            currency,
            tick_size: tick,
            min_qty: 0.0,
            timezone: "UTC".into(),
        });
    }
    Ok(out)
}

/// Percent-encodes a SignalR `connectionToken` for a URL query parameter.
fn url_encode_token(token: &str) -> String {
    let mut out = String::with_capacity(token.len());
    for b in token.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Derives previous daily close from `mid` and `dayDiffPercent`.
fn prev_from_tick(tick: &BiquoteTick) -> f64 {
    match tick.day_diff_pct {
        Some(pct) if (1.0 + pct / 100.0).abs() > 1e-6 => tick.mid / (1.0 + pct / 100.0),
        _ => tick.mid,
    }
}

/// Formats `GET /api/{symbol}/ohlc?...` with Biquote's documented error codes.
fn get_biquote(agent: &ureq::Agent, url: &str) -> Result<serde_json::Value> {
    let mut req = agent.get(url);
    req = req.config().timeout_global(Some(Duration::from_secs(20))).build();
    let mut resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(429)) => {
            return Err(Error::Down(
                "Biquote is limiting requests. Trying again shortly.".into(),
            ));
        }
        Err(ureq::Error::StatusCode(503)) => {
            return Err(Error::Down("Biquote market data is temporarily unavailable.".into()));
        }
        Err(ureq::Error::StatusCode(404)) => {
            return Err(Error::Bad("Biquote has no data for this symbol.".into()));
        }
        Err(ureq::Error::StatusCode(c)) => {
            return Err(Error::Bad(format!("Biquote answered with an error ({c}).")));
        }
        Err(
            ureq::Error::Timeout(_)
            | ureq::Error::BodyStalled
            | ureq::Error::Io(_)
            | ureq::Error::HostNotFound
            | ureq::Error::ConnectionFailed
            | ureq::Error::Tls(_)
            | ureq::Error::Rustls(_)
            | ureq::Error::Protocol(_),
        ) => return Err(Error::Offline),
        Err(e) => return Err(Error::Bad(e.to_string())),
    };
    let text = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_string()
        .map_err(|_| Error::Offline)?;
    provider::mark_ok();
    serde_json::from_str(&text).map_err(|e| Error::Bad(format!("Unexpected reply from Biquote: {e}.")))
}

impl Biquote {
    #[cfg(test)]
    pub(crate) fn with_base(base: &str) -> Biquote {
        Biquote {
            agent: provider::Shared,
            base: base.trim_end_matches('/').to_string(),
        }
    }

    fn ohlc(&self, sym: &Symbol, tf: Timeframe, query: &str) -> Result<Vec<Bar>> {
        let iv = interval(tf).ok_or_else(|| Error::Bad(format!("Biquote has no {} bars", tf.label())))?;
        let ticker = biquote_symbol(sym);
        let url = format!("{}/api/{ticker}/ohlc?interval={iv}{query}", self.base);
        parse_ohlc(&get_biquote(&self.agent, &url)?)
    }

    /// Active Forex and Spot Metals symbols quoted in the last 7 days.
    pub fn symbols(&self) -> Result<Vec<Symbol>> {
        let url = format!("{}/api/symbols?quotedWithinDays=7", self.base);
        parse_symbols(&get_biquote(&self.agent, &url)?)
    }

    /// Single quote from `/api/{symbol}`.
    pub fn quote(&self, sym: &Symbol) -> Result<BiquoteTick> {
        let ticker = biquote_symbol(sym);
        let url = format!("{}/api/{ticker}", self.base);
        let v = get_biquote(&self.agent, &url)?;
        let tick = parse_tick(&v).ok_or_else(|| Error::Bad(format!("Biquote returned no quote for {ticker}.")))?;
        record_tick(&tick, false);
        Ok(tick)
    }

    /// Batch latest quotes for many symbols via `GET /api/latest?symbols=A&symbols=B`.
    pub fn latest_quotes(&self, tickers: &[&str]) -> Result<HashMap<String, BiquoteTick>> {
        if tickers.is_empty() {
            return Ok(HashMap::new());
        }
        let mut out = HashMap::new();
        for chunk in tickers.chunks(80) {
            let qs: String = chunk
                .iter()
                .map(|t| format!("symbols={}", url_encode_token(t)))
                .collect::<Vec<_>>()
                .join("&");
            let url = format!("{}/api/latest?{qs}", self.base);
            let map = parse_latest_map(&get_biquote(&self.agent, &url)?);
            for t in map.values() {
                record_tick(t, false);
            }
            out.extend(map);
        }
        Ok(out)
    }

    /// Negotiates a SignalR connection token and returns the WebSocket path.
    fn negotiate_ws_path(&self) -> Result<String> {
        let url = format!("{}/hubs/tick/negotiate?negotiateVersion=1", self.base);
        let resp = provider::post_json(&self.agent, &url, &serde_json::json!({}))?;
        let token = resp["connectionToken"]
            .as_str()
            .or_else(|| resp["connectionId"].as_str())
            .filter(|t| !t.is_empty())
            .ok_or_else(|| Error::Bad("Biquote SignalR negotiate failed.".into()))?;
        Ok(format!("/hubs/tick?id={}", url_encode_token(token)))
    }
}

/// Events emitted by [`run_signalr_ws`].
enum SignalrEvent<'a> {
    Tick(&'a BiquoteTick),
    State(&'a SubState),
    Idle,
}

/// Runs a SignalR JSON session over an already-connected WebSocket `ws` for
/// `tickers`, performing the SignalR handshake, subscribing, and handling ticks,
/// subscription state, and SignalR pings.
fn run_signalr_ws(
    ws: &mut provider::Socket,
    tickers: &[String],
    mut on_event: impl FnMut(SignalrEvent<'_>) -> Result<bool>,
) -> Result<()> {
    let handshake = format!("{{\"protocol\":\"json\",\"version\":1}}{SIGNALR_SEP}");
    provider::send_text(ws, &handshake)?;

    // Wait briefly for the SignalR handshake response `{}\x1e`.
    let mut alive = provider::Alive::default();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut handshaked = false;
    while !handshaked {
        if Instant::now() >= deadline {
            return Err(Error::Offline);
        }
        if let Some(txt) = provider::read_text(ws, &mut alive)? {
            for chunk in txt.split(SIGNALR_SEP) {
                let trimmed = chunk.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
                    if let Some(err) = v["error"].as_str() {
                        return Err(Error::Bad(format!("Biquote SignalR error: {err}.")));
                    }
                    handshaked = true;
                    break;
                }
            }
        }
    }

    set_conn_state(ConnState::Connected);
    let inv_id = INVOCATION_SEQ.fetch_add(1, Ordering::Relaxed).to_string();
    let sub = serde_json::json!({
        "type": 1,
        "invocationId": inv_id,
        "target": "Subscribe",
        "arguments": [tickers],
    });
    provider::send_text(ws, &format!("{sub}{SIGNALR_SEP}"))?;

    let mut last_ping = Instant::now();
    loop {
        if last_ping.elapsed() >= SIGNALR_PING_EVERY {
            provider::send_text(ws, &format!("{{\"type\":6}}{SIGNALR_SEP}"))?;
            last_ping = Instant::now();
        }
        match provider::read_text(ws, &mut alive)? {
            Some(txt) => {
                let msgs = parse_signalr_frames(&txt);
                let mut had_data = false;
                for msg in msgs {
                    match msg {
                        SignalrMsg::ReceiveTick(tick) => {
                            had_data = true;
                            record_tick(&tick, true);
                            if !on_event(SignalrEvent::Tick(&tick))? {
                                let _ = unsub_and_close(ws, tickers);
                                return Ok(());
                            }
                        }
                        SignalrMsg::SubscriptionState(states) => {
                            had_data = true;
                            for st in &states {
                                record_sub_state(st);
                                if !on_event(SignalrEvent::State(st))? {
                                    let _ = unsub_and_close(ws, tickers);
                                    return Ok(());
                                }
                            }
                        }
                        SignalrMsg::Close(reason) => {
                            let msg = reason.unwrap_or_else(|| "Biquote closed the stream.".into());
                            set_conn_state(ConnState::Reconnecting(msg.clone()));
                            return Err(Error::Offline);
                        }
                        SignalrMsg::Completion(Some(err)) => {
                            return Err(Error::Bad(format!("Biquote SignalR error: {err}.")));
                        }
                        SignalrMsg::Ping | SignalrMsg::Completion(None) | SignalrMsg::Other => {}
                    }
                }
                if !had_data && !on_event(SignalrEvent::Idle)? {
                    let _ = unsub_and_close(ws, tickers);
                    return Ok(());
                }
            }
            None => {
                if !on_event(SignalrEvent::Idle)? {
                    let _ = unsub_and_close(ws, tickers);
                    return Ok(());
                }
            }
        }
    }
}

fn unsub_and_close(ws: &mut provider::Socket, tickers: &[String]) -> Result<()> {
    let inv_id = INVOCATION_SEQ.fetch_add(1, Ordering::Relaxed).to_string();
    let unsub = serde_json::json!({
        "type": 1,
        "invocationId": inv_id,
        "target": "Unsubscribe",
        "arguments": [tickers],
    });
    let _ = provider::send_text(ws, &format!("{unsub}{SIGNALR_SEP}"));
    let _ = ws.close(None);
    Ok(())
}

/// Streams live watchlist quotes (`(symbol_id, last_mid, prev_close)`) for all
/// watched Biquote-routed symbols over ONE shared SignalR connection.
/// Seeds initial prices via `GET /api/latest` first so closed/weekend symbols
/// populate immediately.
pub(crate) fn stream_quotes(symbols: &[Symbol], tx: &crossbeam_channel::Sender<(String, f64, f64)>, stop: &AtomicBool) {
    if symbols.is_empty() {
        return;
    }
    let bq = Biquote::default();
    let mut by_ticker: HashMap<String, Vec<String>> = HashMap::new();
    let mut tickers: Vec<String> = Vec::new();
    for s in symbols {
        let t = biquote_symbol(s);
        let ids = by_ticker.entry(t.clone()).or_default();
        if ids.is_empty() {
            tickers.push(t);
        }
        if !ids.contains(&s.id) {
            ids.push(s.id.clone());
        }
    }
    let ticker_refs: Vec<&str> = tickers.iter().map(String::as_str).collect();
    let mut prevs: HashMap<String, f64> = HashMap::new();
    if let Ok(seed) = bq.latest_quotes(&ticker_refs) {
        for (ticker, tick) in seed {
            let prev = prev_from_tick(&tick);
            prevs.insert(ticker.clone(), prev);
            if let Some(ids) = by_ticker.get(&ticker) {
                for id in ids {
                    let _ = tx.send((id.clone(), tick.mid, prev));
                }
            }
        }
    }

    let mut last_sent: HashMap<String, (Instant, f64)> = HashMap::new();
    let mut backoff = Duration::from_secs(1);
    while !stop.load(Ordering::Relaxed) {
        let started = Instant::now();
        let res = (|| -> Result<()> {
            let path = bq.negotiate_ws_path()?;
            let (mut ws, _) = provider::websocket(WS_HOST, WS_PORT, &path)?;
            run_signalr_ws(&mut ws, &tickers, |ev| match ev {
                SignalrEvent::Tick(tick) => {
                    if stop.load(Ordering::Relaxed) {
                        return Ok(false);
                    }
                    let prev = prevs.entry(tick.symbol.clone()).or_insert_with(|| prev_from_tick(tick));
                    if tick.day_diff_pct.is_some() {
                        *prev = prev_from_tick(tick);
                    }
                    let send_now = match last_sent.get(&tick.symbol) {
                        Some((at, px)) => *px != tick.mid && at.elapsed() >= Duration::from_secs(1),
                        None => true,
                    };
                    if send_now {
                        last_sent.insert(tick.symbol.clone(), (Instant::now(), tick.mid));
                        if let Some(ids) = by_ticker.get(&tick.symbol) {
                            for id in ids {
                                let _ = tx.send((id.clone(), tick.mid, *prev));
                            }
                        }
                    }
                    Ok(true)
                }
                SignalrEvent::State(_) | SignalrEvent::Idle => Ok(!stop.load(Ordering::Relaxed)),
            })
        })();
        if stop.load(Ordering::Relaxed) {
            return;
        }
        if started.elapsed() > Duration::from_secs(60) {
            backoff = Duration::from_secs(1);
        }
        if res.is_err() {
            let until = Instant::now() + backoff;
            while Instant::now() < until && !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(200));
            }
            backoff = (backoff * 2).min(Duration::from_secs(30));
        }
    }
}

impl Provider for Biquote {
    fn natives(&self) -> Vec<Timeframe> {
        ["1m", "5m", "15m", "30m", "1h", "4h", "1D"]
            .iter()
            .filter_map(|s| Timeframe::parse(s))
            .collect()
    }

    fn latest(&self, sym: &Symbol, tf: Timeframe, n: usize) -> Result<Vec<Bar>> {
        let mut bars = self.ohlc(sym, tf, &format!("&limit={}", n.clamp(1, MAX_OHLC_LIMIT)))?;
        // Biquote may return limit + 1 when the open bar is included; keep the newest `n`.
        if bars.len() > n {
            let skip = bars.len() - n;
            bars.drain(..skip);
        }
        // Also refresh quote freshness once if available without failing the OHLC load.
        let _ = self.quote(sym);
        Ok(bars)
    }

    fn since(&self, sym: &Symbol, tf: Timeframe, start: i64) -> Result<Vec<Bar>> {
        let mut out: Vec<Bar> = Vec::new();
        let mut from = start;
        loop {
            let page = self.ohlc(
                sym,
                tf,
                &format!("&from={}&limit={MAX_OHLC_LIMIT}", provider::rfc3339(from)),
            )?;
            let count = page.len();
            for b in page {
                if b.time >= start && out.last().is_none_or(|l| b.time > l.time) {
                    out.push(b);
                } else if let Some(last) = out.last_mut()
                    && last.time == b.time
                {
                    *last = b;
                }
            }
            match out.last() {
                Some(l) if count >= MAX_OHLC_LIMIT && l.time.saturating_add(1) > from => {
                    from = l.time.saturating_add(1)
                }
                _ => return Ok(out),
            }
        }
    }

    fn before(&self, sym: &Symbol, tf: Timeframe, end: i64, n: usize) -> Result<Vec<Bar>> {
        let mut out: Vec<Bar> = Vec::new();
        let mut cursor = end.saturating_sub(1);
        while out.len() < n {
            let want = (n - out.len()).clamp(1, MAX_OHLC_LIMIT);
            let page: Vec<Bar> = self
                .ohlc(sym, tf, &format!("&to={}&limit={want}", provider::rfc3339(cursor)))?
                .into_iter()
                .filter(|b| b.time <= cursor)
                .collect();
            let Some(first) = page.first() else {
                break;
            };
            cursor = first.time.saturating_sub(1);
            out.splice(0..0, page);
        }
        if out.len() > n {
            out.drain(..out.len() - n);
        }
        Ok(out)
    }

    fn stream(&self, sym: &Symbol, tf: Timeframe, sink: &mut dyn FnMut(Live) -> bool) -> Result<()> {
        let last = self.latest(sym, tf, 1)?.pop();
        let last_bar_time = last.map(|b| b.time);
        let last_bar_close = last.map(|b| b.close);
        let tf_ms = tf.millis().unwrap_or(86_400_000);
        let mut builder = BarBuilder::new(tf, TimeZone::UTC, last);

        set_conn_state(ConnState::Connecting);
        let path = match self.negotiate_ws_path() {
            Ok(p) => p,
            Err(e) => {
                set_conn_state(ConnState::Reconnecting(e.to_string()));
                return Err(e);
            }
        };
        let (mut ws, _) = match provider::websocket(WS_HOST, WS_PORT, &path) {
            Ok(s) => s,
            Err(e) => {
                set_conn_state(ConnState::Reconnecting(e.to_string()));
                return Err(e);
            }
        };

        let ticker = biquote_symbol(sym);
        let mut last_tick_ms: i64 = i64::MIN;
        let mut market_closed = false;

        let res = run_signalr_ws(&mut ws, std::slice::from_ref(&ticker), |ev| match ev {
            SignalrEvent::Tick(tick) => {
                if tick.symbol != ticker {
                    return Ok(true);
                }
                // Drop out-of-order ticks older than already seen.
                if tick.time_ms < last_tick_ms {
                    return Ok(true);
                }
                last_tick_ms = tick.time_ms;
                // Do not let an old weekend seed tick rewind or falsely move a closed bar.
                if let Some(lt) = last_bar_time
                    && tick.time_ms < lt
                {
                    return Ok(true);
                }
                if market_closed
                    && let (Some(lt), Some(lc)) = (last_bar_time, last_bar_close)
                    && tick.time_ms <= lt + tf_ms
                    && (tick.mid - lc).abs() < 1e-12
                {
                    return Ok(true);
                }
                let bar = builder.trade(tick.time_ms, tick.mid, 1.0);
                Ok(sink(Live::Bar(bar)))
            }
            SignalrEvent::State(st) => {
                if st.symbol == ticker {
                    if st.state == "unknown" {
                        return Err(Error::Bad(format!("Biquote has no data for {}.", sym.ticker())));
                    }
                    market_closed = st.state == "closed";
                }
                Ok(true)
            }
            SignalrEvent::Idle => Ok(sink(Live::Idle)),
        });

        match &res {
            Ok(()) => set_conn_state(ConnState::Closed),
            Err(e) => set_conn_state(ConnState::Reconnecting(e.to_string())),
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use tungstenite::stream::MaybeTlsStream;

    #[test]
    fn symbol_mapping_covers_forex_and_gold() {
        for (id, want) in [
            ("BIQUOTE:EURUSD", "EURUSD"),
            ("BIQUOTE:GBPUSD", "GBPUSD"),
            ("BIQUOTE:USDJPY", "USDJPY"),
            ("BIQUOTE:USDCHF", "USDCHF"),
            ("BIQUOTE:AUDUSD", "AUDUSD"),
            ("BIQUOTE:USDCAD", "USDCAD"),
            ("BIQUOTE:NZDUSD", "NZDUSD"),
            ("BIQUOTE:XAUUSD", "XAUUSD"),
            ("FX:EURUSD", "EURUSD"),
            ("FX:EURUSD=X", "EURUSD"),
            ("FX:INR", "USDINR"),
            ("OANDA:XAU_USD", "XAUUSD"),
        ] {
            assert_eq!(biquote_symbol(&Symbol::bare(id)), want, "{id}");
        }
    }

    #[test]
    fn every_major_and_minor_pair_normalizes_from_supported_formats() {
        for symbol in opentern_core::biquote_symbols()
            .into_iter()
            .filter(|s| s.kind == AssetKind::Forex)
        {
            let pair = symbol.ticker();
            let (base, quote) = pair.split_at(3);
            for input in [
                format!("BIQUOTE:{pair}"),
                format!("BIQUOTE:{base}/{quote}"),
                format!("BIQUOTE:{base}_{quote}"),
                format!("biquote:{pair}").to_ascii_lowercase(),
            ] {
                assert_eq!(biquote_symbol(&Symbol::bare(&input)), pair, "{input}");
            }
        }
    }

    #[test]
    fn interval_mapping_covers_m1_to_d1() {
        for (label, want) in [
            ("1m", Some("1m")),
            ("5m", Some("5m")),
            ("15m", Some("15m")),
            ("30m", Some("30m")),
            ("1h", Some("1h")),
            ("4h", Some("4h")),
            ("1D", Some("1d")),
            ("1W", None),
            ("2h", None),
        ] {
            let tf = Timeframe::parse(label).unwrap();
            assert_eq!(interval(tf), want, "{label}");
        }
    }

    #[test]
    fn parses_ohlc_oldest_first_deduped_and_validated() {
        // Biquote returns newest-first; includes invalid/NaN/high<low & duplicate rows.
        let v = serde_json::json!({
            "symbol": "EURUSD",
            "interval": "1h",
            "bars": [
                {"openTime": "2026-12-04T21:00:00Z", "open": 1.0830, "high": 1.0835, "low": 1.0825, "close": 1.0828, "volume": 0, "tickVolume": 1329, "isOpen": true},
                {"openTime": "2026-12-04T20:00:00Z", "open": 1.0831, "high": 1.0834, "low": 1.0829, "close": 1.0830, "volume": 0, "tickVolume": 2334, "isOpen": false},
                // Duplicate timestamp (keep newest in sorted order)
                {"openTime": "2026-12-04T20:00:00Z", "open": 1.0831, "high": 1.0834, "low": 1.0829, "close": 1.0832, "volume": 0, "tickVolume": 2400, "isOpen": false},
                // Invalid: high < low
                {"openTime": "2026-12-04T19:00:00Z", "open": 1.08, "high": 1.07, "low": 1.09, "close": 1.08, "volume": 0, "tickVolume": 10},
                // Invalid: zero price
                {"openTime": "2026-12-04T18:00:00Z", "open": 0.0, "high": 1.08, "low": 1.07, "close": 1.08, "volume": 0, "tickVolume": 10},
                {"openTime": "2026-12-04T17:00:00Z", "open": 1.0820, "high": 1.0825, "low": 1.0815, "close": 1.0822, "volume": 0, "tickVolume": 1500, "isOpen": false}
            ]
        });
        let bars = parse_ohlc(&v).unwrap();
        assert_eq!(bars.len(), 3);
        assert_eq!(
            bars[0].time,
            "2026-12-04T17:00:00Z"
                .parse::<jiff::Timestamp>()
                .unwrap()
                .as_millisecond()
        );
        assert_eq!(bars[0].volume, 1500.0);
        assert_eq!(
            bars[1].time,
            "2026-12-04T20:00:00Z"
                .parse::<jiff::Timestamp>()
                .unwrap()
                .as_millisecond()
        );
        assert_eq!(
            bars[2].time,
            "2026-12-04T21:00:00Z"
                .parse::<jiff::Timestamp>()
                .unwrap()
                .as_millisecond()
        );
        assert_eq!(bars[2].volume, 1329.0);
        assert!(parse_ohlc(&serde_json::json!({"message": "Invalid interval"})).is_err());
        assert!(
            parse_ohlc(&serde_json::json!({
                "bars": [
                    {"openTime": "not a timestamp", "open": 1.0, "high": 1.0, "low": 1.0, "close": 1.0}
                ]
            }))
            .is_err()
        );
    }

    #[test]
    fn parses_ticks_latest_map_and_signalr_frames() {
        let tick_json = serde_json::json!({
            "symbol": "XAUUSD",
            "bid": 3795.01,
            "ask": 3795.15,
            "mid": 3795.08,
            "spread": 0.14,
            "dayDiffPercent": 4.194,
            "timestamp": "2026-12-04T21:57:39Z",
            "source": "ScoreCM.com",
            "marketState": "closed",
            "stale": true,
            "quoteAgeSeconds": 89027
        });
        let tick = parse_tick(&tick_json).unwrap();
        assert_eq!(tick.symbol, "XAUUSD");
        assert_eq!(tick.bid, 3795.01);
        assert_eq!(tick.ask, 3795.15);
        assert_eq!(tick.mid, 3795.08);
        assert_eq!(tick.market_state.as_deref(), Some("closed"));
        assert_eq!(tick.stale, Some(true));
        assert_eq!(
            tick.time_ms,
            "2026-12-04T21:57:39Z"
                .parse::<jiff::Timestamp>()
                .unwrap()
                .as_millisecond()
        );

        // Missing mid derives from (bid + ask) / 2
        let no_mid = serde_json::json!({
            "symbol": "EURUSD",
            "bid": 1.08000,
            "ask": 1.08020,
            "timestamp": "2026-12-04T21:58:00Z"
        });
        let derived = parse_tick(&no_mid).unwrap();
        assert!((derived.mid - 1.08010).abs() < 1e-12);
        assert!((derived.spread - 0.00020).abs() < 1e-12);

        // Invalid tick rejected
        assert!(
            parse_tick(&serde_json::json!({"symbol": "EURUSD", "bid": 0.0, "timestamp": "2026-12-04T21:58:00Z"}))
                .is_none()
        );

        // Latest map
        let map = parse_latest_map(&serde_json::json!({"EURUSD": no_mid, "XAUUSD": tick_json}));
        assert_eq!(map.len(), 2);

        // Multiple SignalR messages in one WebSocket text frame
        let raw = format!(
            "{{\"type\":1,\"target\":\"ReceiveTick\",\"arguments\":[{tick_json}]}}{SIGNALR_SEP}\
             {{\"type\":1,\"target\":\"ReceiveSubscriptionState\",\"arguments\":[[{{\"symbol\":\"XAUUSD\",\"state\":\"open\",\"quoteAgeSeconds\":0,\"seeded\":true}}]]}}{SIGNALR_SEP}\
             {{\"type\":6}}{SIGNALR_SEP}"
        );
        let msgs = parse_signalr_frames(&raw);
        assert_eq!(msgs.len(), 3);
        assert!(matches!(&msgs[0], SignalrMsg::ReceiveTick(t) if t.symbol == "XAUUSD"));
        assert!(matches!(&msgs[1], SignalrMsg::SubscriptionState(s) if s[0].state == "open"));
        assert!(matches!(&msgs[2], SignalrMsg::Ping));
    }

    #[test]
    fn parses_symbols_and_rejects_malformed_identifiers() {
        let symbols = parse_symbols(&serde_json::json!([
            {"name":"EURUSD","type":"Forex","isActive":true,"tickSize":0.00001},
            {"name":"XAUUSD","type":"Commodity","isActive":true,"currency":"USD"},
            {"name":"EURUSD_HRM","type":"Forex","isActive":true},
            {"name":"BTCUSDT","type":"Commodity","isActive":true},
            {"name":"EURUSD","type":"Forex","isActive":false},
            {"name":"ABéUSD","type":"Forex","isActive":true}
        ]))
        .unwrap();
        assert_eq!(symbols.len(), 2);
        assert_eq!(symbols[0].id, "BIQUOTE:EURUSD");
        assert_eq!(symbols[0].kind, AssetKind::Forex);
        assert_eq!(symbols[0].currency, "USD");
        assert_eq!(symbols[0].tick_size, 0.00001);
        assert_eq!(symbols[1].id, "BIQUOTE:XAUUSD");
        assert_eq!(symbols[1].kind, AssetKind::Commodity);
        assert!(parse_symbols(&serde_json::json!({"symbols": []})).is_err());
    }

    #[test]
    fn parses_catalog_fixture_for_all_major_and_minor_pairs() {
        let fallback = opentern_core::biquote_symbols();
        let fixture: Vec<_> = fallback
            .iter()
            .filter(|s| s.kind == AssetKind::Forex)
            .enumerate()
            .map(|(i, s)| {
                let pair = s.ticker();
                let (base, quote) = pair.split_at(3);
                let name = match i % 3 {
                    1 => format!("{base}/{quote}"),
                    2 => format!("{base}_{quote}"),
                    _ => pair.to_string(),
                };
                serde_json::json!({
                    "name": name,
                    "type": "Forex",
                    "isActive": true,
                    "tickSize": s.tick_size,
                    "description": s.description,
                })
            })
            .collect();
        let parsed = parse_symbols(&serde_json::Value::Array(fixture)).unwrap();
        assert_eq!(parsed.len(), 28);
        for pair in parsed {
            let ticker = pair.ticker();
            assert_eq!(pair.kind, AssetKind::Forex, "{ticker}");
            assert_eq!(pair.currency, &ticker[3..], "{ticker}");
            assert_eq!(pair.tick_size, opentern_core::forex_tick(ticker), "{ticker}");
            assert!(pair.description.contains('/'), "{ticker}");
        }
    }

    #[test]
    fn freshness_respects_quote_age_closed_markets_and_clock_skew() {
        let now = 2_000_000;
        let fresh = Freshness {
            symbol: "EURUSD".into(),
            bid: 1.0,
            ask: 1.0,
            mid: 1.0,
            spread: 0.0,
            quote_time_ms: now - 60_000,
            received_at_ms: now - 1_000,
            market_state: Some("open".into()),
            stale: Some(false),
            quote_age_secs: Some(60),
            source: None,
            via_signalr: true,
        };
        assert!(is_fresh(&fresh, now));
        assert!(!is_fresh(&fresh, now + 120_000));
        let mut future_quote = fresh.clone();
        future_quote.quote_time_ms = now + 1;
        assert!(!is_fresh(&future_quote, now));

        let mut delayed = fresh.clone();
        delayed.stale = Some(true);
        assert!(!is_fresh(&delayed, now));

        let mut closed = fresh.clone();
        closed.market_state = Some("Closed".into());
        assert!(!is_fresh(&closed, now));
    }

    #[test]
    fn quote_age_marks_a_recently_timestamped_signalr_quote_delayed() {
        let tick = BiquoteTick {
            symbol: "BIQUOTE_TEST_STALE_AGE".into(),
            time_ms: provider::now_ms(),
            bid: 1.0,
            ask: 1.0,
            mid: 1.0,
            spread: 0.0,
            high: None,
            low: None,
            day_diff_pct: None,
            market_state: Some("open".into()),
            stale: None,
            quote_age_secs: Some(600),
            source: None,
        };
        record_tick(&tick, true);
        let freshness = freshness_lock().read().unwrap().get(&tick.symbol).cloned().unwrap();
        assert_eq!(freshness.stale, Some(true));
        assert!(!is_fresh(&freshness, tick.time_ms));
    }

    #[test]
    fn subscription_state_without_a_quote_is_not_fresh() {
        let state = SubState {
            symbol: "BIQUOTE_TEST_NO_QUOTE".into(),
            state: "open".into(),
            quote_age_secs: Some(0),
            seeded: true,
        };
        record_sub_state(&state);
        let freshness = freshness_lock().read().unwrap().get(&state.symbol).cloned().unwrap();
        assert_eq!((freshness.bid, freshness.ask), (0.0, 0.0));
        assert!(!is_fresh(&freshness, freshness.received_at_ms));
    }

    #[test]
    fn aggregates_ticks_and_ignores_out_of_order_updates() {
        let tf = Timeframe::parse("5m").unwrap();
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let initial = Bar {
            time: ms("2026-12-04T12:00:00Z"),
            open: 1.0800,
            high: 1.0805,
            low: 1.0798,
            close: 1.0802,
            volume: 10.0,
        };
        let mut builder = BarBuilder::new(tf, TimeZone::UTC, Some(initial));
        // Tick inside same 5m bar
        let b1 = builder.trade(ms("2026-12-04T12:03:15Z"), 1.0810, 1.0);
        assert_eq!(
            (b1.time, b1.open, b1.high, b1.close, b1.volume),
            (initial.time, 1.0800, 1.0810, 1.0810, 11.0)
        );
        // Tick in next 5m bar
        let b2 = builder.trade(ms("2026-12-04T12:05:02Z"), 1.0812, 1.0);
        assert_eq!(
            (b2.time, b2.open, b2.close, b2.volume),
            (ms("2026-12-04T12:05:00Z"), 1.0812, 1.0812, 1.0)
        );
        // Out-of-order tick from older bar must not alter older or current bar
        let b3 = builder.trade(ms("2026-12-04T12:04:50Z"), 1.9999, 1.0);
        assert_eq!(b3, b2);
    }

    #[test]
    fn historical_loading_pagination_and_cache_dedup() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut buf = [0u8; 4096];
                let n = c.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let body = if first_line.contains("/api/EURUSD/ohlc") && first_line.contains("to=") {
                    r#"{"symbol":"EURUSD","interval":"1h","bars":[]}"#
                } else if first_line.contains("/api/EURUSD/ohlc") {
                    r#"{"symbol":"EURUSD","interval":"1h","bars":[
                        {"openTime":"2026-12-04T14:00:00Z","open":1.082,"high":1.083,"low":1.081,"close":1.0825,"volume":0,"tickVolume":500,"isOpen":true},
                        {"openTime":"2026-12-04T13:00:00Z","open":1.081,"high":1.082,"low":1.080,"close":1.0820,"volume":0,"tickVolume":600,"isOpen":false}
                    ]}"#
                } else if first_line.contains("/api/EURUSD") {
                    r#"{"symbol":"EURUSD","bid":1.0824,"ask":1.0826,"mid":1.0825,"spread":0.0002,"timestamp":"2026-12-04T14:15:00Z","marketState":"open","stale":false,"quoteAgeSeconds":0}"#
                } else {
                    "{}"
                };
                let _ = write!(
                    c,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });

        let bq = Biquote::with_base(&format!("http://{addr}"));
        let sym = Symbol::bare("BIQUOTE:EURUSD");
        let tf = Timeframe::parse("1h").unwrap();
        let bars = bq.latest(&sym, tf, 100).unwrap();
        assert_eq!(bars.len(), 2);
        assert!(bars[0].time < bars[1].time);

        // Saving into SQLite cache twice avoids duplicate records and preserves timestamps
        let dir = tempfile::tempdir().unwrap();
        let cache = crate::cache::Cache::open(dir.path()).unwrap();
        cache.save(&sym.id, tf, &bars).unwrap();
        cache.save(&sym.id, tf, &bars).unwrap();
        let cached = cache.last(&sym.id, tf, 10).unwrap();
        assert_eq!(cached.len(), 2);
        assert_eq!(cached[0].time, bars[0].time);
        assert_eq!(cached[1].time, bars[1].time);

        // Paging before history limits terminates cleanly with empty vec
        let older = bq.before(&sym, tf, bars[0].time, 100).unwrap();
        assert!(older.is_empty());
    }

    #[test]
    fn signalr_stream_receives_ticks_and_reconnects_on_close() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(tcp).unwrap();
            // Handshake
            let hs = ws.read().unwrap().to_string();
            assert!(hs.contains("json"));
            ws.send(tungstenite::Message::Text(format!("{{}}{SIGNALR_SEP}").into()))
                .unwrap();
            // Subscribe
            let sub = ws.read().unwrap().to_string();
            assert!(sub.contains("Subscribe"));
            let state = format!(
                "{{\"type\":1,\"target\":\"ReceiveSubscriptionState\",\"arguments\":[[{{\"symbol\":\"EURUSD\",\"state\":\"open\",\"quoteAgeSeconds\":0,\"seeded\":true}}]]}}{SIGNALR_SEP}"
            );
            let tick1 = format!(
                "{{\"type\":1,\"target\":\"ReceiveTick\",\"arguments\":[{{\"symbol\":\"EURUSD\",\"bid\":1.0840,\"ask\":1.0842,\"mid\":1.0841,\"spread\":0.0002,\"timestamp\":\"2026-12-04T15:00:05Z\"}}]}}{SIGNALR_SEP}"
            );
            // Out-of-order tick (older timestamp) should be ignored
            let tick_old = format!(
                "{{\"type\":1,\"target\":\"ReceiveTick\",\"arguments\":[{{\"symbol\":\"EURUSD\",\"bid\":1.0800,\"ask\":1.0802,\"mid\":1.0801,\"spread\":0.0002,\"timestamp\":\"2026-12-04T15:00:01Z\"}}]}}{SIGNALR_SEP}"
            );
            let close = format!("{{\"type\":7,\"error\":\"reset\"}}{SIGNALR_SEP}");
            ws.send(tungstenite::Message::Text(
                format!("{state}{tick1}{tick_old}{close}").into(),
            ))
            .unwrap();
        });

        let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (mut ws, _) = tungstenite::client(format!("ws://127.0.0.1:{port}/"), MaybeTlsStream::Plain(tcp)).unwrap();
        if let MaybeTlsStream::Plain(t) = ws.get_ref() {
            t.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        }
        let mut received = Vec::new();
        let mut last_ms = i64::MIN;
        let res = run_signalr_ws(&mut ws, &["EURUSD".to_string()], |ev| match ev {
            SignalrEvent::Tick(tick) => {
                if tick.time_ms >= last_ms {
                    last_ms = tick.time_ms;
                    received.push(tick.clone());
                }
                Ok(true)
            }
            SignalrEvent::State(_) | SignalrEvent::Idle => Ok(true),
        });
        assert_eq!(received.len(), 1);
        assert_eq!(received[0].mid, 1.0841);
        // Server Close frame returns Err(Offline) so Session reconnects with backoff
        assert!(matches!(res, Err(Error::Offline)));
    }
}
