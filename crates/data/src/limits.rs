//! Each data service's request limits, shared by every request to it
//! (charts, prices, search, the market overview), since services count
//! them per IP address (issue #76: Bybit blocked a user who switched coins
//! a few times). Requests are spaced to the service's published rate, and
//! the first "too many requests" pauses them all, for as long as the
//! service asks (`Retry-After`), else 2 minutes doubling up to 15 (Bybit:
//! 10, its own ban). Live streams already open are not touched by a
//! pause; only new requests wait.
//!
//! A chart that closes (another symbol picked) stops its downloads at the
//! next request: its thread is marked (`set_cancel`) and `wait` refuses.

use crate::provider::{Error, Result, now_ms};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// When a service doesn't say how long to wait: the first pause, doubled
/// for each block in a row, up to `PAUSE_MAX`.
const PAUSE_FIRST: i64 = 2 * 60_000;
const PAUSE_MAX: i64 = 15 * 60_000;
/// The longest `Retry-After` taken at its word.
const RETRY_AFTER_MAX: i64 = 60 * 60_000;
/// After a pause requests go out at least this far apart for `EASE`, so a
/// dozen charts reloading don't arrive as one burst.
const EASE: i64 = 60_000;
const EASE_GAP: i64 = 500;

/// What `wait` says on a chart that closed; never shown.
pub(crate) const STOPPED: &str = "Stopped.";

/// One service's limits and its state.
pub(crate) struct Service {
    /// As the pause's message names it ("" for an unknown host).
    pub name: &'static str,
    /// The least time between two requests (ms).
    gap: i64,
    /// The first pause when the service doesn't say (ms).
    first: i64,
    /// A 403 means "too many" here (Bybit's IP ban; no keys are sent there).
    forbidden_is_limit: bool,
    /// Whether a reply's body says "too many" (some answer 200 with it).
    body: fn(&serde_json::Value) -> bool,
    /// Until when nothing is sent (ms).
    until: AtomicI64,
    /// Blocks in a row (reset by an answer).
    strikes: AtomicUsize,
    /// The next free send time (ms).
    next: Mutex<i64>,
    /// The least time between two refreshes nobody is waiting for (ms):
    /// they only get a part of what the service allows.
    spare_gap: i64,
    /// When the next such refresh may go (ms).
    spare_next: Mutex<i64>,
}

/// The least `spare_gap`, however much a service allows.
const SPARE_MIN: i64 = 250;

fn never(_: &serde_json::Value) -> bool {
    false
}

impl Service {
    pub(crate) const fn new(name: &'static str, gap: i64) -> Service {
        Service {
            name,
            gap,
            first: PAUSE_FIRST,
            forbidden_is_limit: false,
            body: never,
            until: AtomicI64::new(0),
            strikes: AtomicUsize::new(0),
            next: Mutex::new(0),
            // A quarter of the service's pace.
            spare_gap: if gap * 4 > SPARE_MIN { gap * 4 } else { SPARE_MIN },
            spare_next: Mutex::new(0),
        }
    }

    const fn spare_every(mut self, ms: i64) -> Service {
        self.spare_gap = ms;
        self
    }

    /// How long until a refresh nobody is waiting for may go (ms; 0: now).
    /// It gives way to everything else: a pause, the easing after one, and
    /// requests already queued.
    fn spare_wait(&self, now: i64) -> i64 {
        let until = self.until.load(Ordering::Relaxed);
        if until != 0 && now < until + EASE {
            return until + EASE - now;
        }
        let queued = *self.next.lock().unwrap_or_else(|e| e.into_inner()) - now;
        let queued = if queued > self.gap.max(250) { queued } else { 0 };
        let turn = *self.spare_next.lock().unwrap_or_else(|e| e.into_inner()) - now;
        queued.max(turn).max(0)
    }

    fn spare_take(&self, now: i64, requests: i64) {
        *self.spare_next.lock().unwrap_or_else(|e| e.into_inner()) = now + self.spare_gap * requests;
    }

    pub(crate) const fn first_pause(mut self, ms: i64) -> Service {
        self.first = ms;
        self
    }

    pub(crate) const fn forbidden_is_limit(mut self) -> Service {
        self.forbidden_is_limit = true;
        self
    }

    const fn body(mut self, f: fn(&serde_json::Value) -> bool) -> Service {
        self.body = f;
        self
    }

    /// What a request says while the service is paused.
    pub(crate) fn message(&self, now: i64) -> String {
        let until = self.until.load(Ordering::Relaxed);
        let min = ((until - now).max(1) + 59_999) / 60_000;
        if self.name.is_empty() {
            format!("The data service is limiting requests. Trying again in {min} min.")
        } else {
            let name = self.name;
            format!("{name} is limiting requests. Trying again in {min} min.")
        }
    }

    /// Err while paused; else how long to wait before sending (ms).
    pub(crate) fn hold(&self, now: i64) -> Result<i64> {
        let until = self.until.load(Ordering::Relaxed);
        if now < until {
            return Err(Error::Down(self.message(now)));
        }
        let easing = until != 0 && now < until + EASE;
        let gap = if easing { self.gap.max(EASE_GAP) } else { self.gap };
        if gap == 0 {
            return Ok(0);
        }
        let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
        let slot = (*next).max(now);
        *next = slot + gap;
        Ok(slot - now)
    }

    /// Whether an HTTP status means "too many requests".
    pub(crate) fn limits(&self, status: u16) -> bool {
        status == 429 || status == 418 || (status == 403 && self.forbidden_is_limit)
    }

    /// Whether a reply's body means "too many requests".
    pub(crate) fn body_limits(&self, v: &serde_json::Value) -> bool {
        (self.body)(v)
    }

    /// The service said "too many": pause everything, for `retry_after`
    /// ms when it said. Replies to requests sent before the pause don't
    /// lengthen it.
    pub(crate) fn limited(&self, now: i64, retry_after: Option<i64>) {
        if now < self.until.load(Ordering::Relaxed) {
            return;
        }
        let n = self.strikes.fetch_add(1, Ordering::Relaxed).min(3) as u32;
        let pause = match retry_after {
            Some(ms) => ms.clamp(1_000, RETRY_AFTER_MAX),
            None => (self.first << n).min(PAUSE_MAX.max(self.first)),
        };
        let until = now + pause;
        self.until.store(until, Ordering::Relaxed);
        *self.next.lock().unwrap_or_else(|e| e.into_inner()) = until;
    }

    /// The service answered.
    pub(crate) fn answered(&self) {
        self.strikes.store(0, Ordering::Relaxed);
    }

    /// Whether it's paused now.
    pub(crate) fn paused(&self, now: i64) -> bool {
        now < self.until.load(Ordering::Relaxed)
    }
}

/// Bybit answers some limits with 200 and a code (`retCode` 10006 "Too
/// many visits", 10018 "exceeded the IP rate limit").
fn bybit_body(v: &serde_json::Value) -> bool {
    matches!(v["retCode"].as_i64(), Some(10006 | 10018))
}

/// OKX: code 50011 ("Too many requests") or 50061.
fn okx_body(v: &serde_json::Value) -> bool {
    matches!(v["code"].as_str(), Some("50011" | "50061"))
}

/// Kraken answers 200 with `EGeneral:Too many requests` or `EAPI:Rate
/// limit exceeded` in its error list.
fn kraken_body(v: &serde_json::Value) -> bool {
    v["error"].as_array().is_some_and(|e| {
        e.iter()
            .filter_map(|e| e.as_str())
            .any(|e| e.contains("Too many requests") || e.contains("Rate limit"))
    })
}

/// Bitfinex: `["error", 11010, "ratelimit: error"]`.
fn bitfinex_body(v: &serde_json::Value) -> bool {
    v.get(0).and_then(|e| e.as_str()) == Some("error") && v.get(1).and_then(|c| c.as_i64()) == Some(11010)
}

// Published limits, per IP address unless said (checked Dec 2026). The
// gaps keep well inside them, since the charts, the watchlist and search
// all share them.
/// Yahoo publishes none; it blocks bursts (issue #137: several charts
/// asking at the same moment), so requests leave a little apart, and
/// refreshes in the background at most 20 a minute.
pub(crate) static YAHOO: Service = Service::new("Yahoo", 100).spare_every(3_000);
/// Spot: 6,000 weight a minute; a page of klines weighs 2.
static BINANCE: Service = Service::new("Binance", 25);
/// Futures: 2,400 weight a minute; a page of 1,000 klines weighs 10.
static BINANCE_FUTURES: Service = Service::new("Binance", 250);
/// Futures statistics (open interest history): 1,000 requests per 5
/// minutes.
static BINANCE_FUTURES_DATA: Service = Service::new("Binance", 310);
/// 600 requests per 5 seconds; going over is a 403 and a ban of at least
/// 10 minutes.
static BYBIT: Service = Service::new("Bybit", 20)
    .first_pause(10 * 60_000)
    .forbidden_is_limit()
    .body(bybit_body);
/// History candles: 20 requests per 2 seconds.
static OKX: Service = Service::new("OKX", 110).body(okx_body);
/// Trading statistics (open interest history): 10 requests per 2 seconds.
static OKX_STATS: Service = Service::new("OKX", 220).body(okx_body);
/// 10 requests a second.
static COINBASE: Service = Service::new("Coinbase", 125);
/// About one public request a second.
static KRAKEN: Service = Service::new("Kraken", 1_000).body(kraken_body);
/// The exchanges' daily trade files (footprints): plain downloads, one at
/// a time.
static FILES: Service = Service::new("", 200);
/// Candles: 30 requests a minute.
static BITFINEX: Service = Service::new("Bitfinex", 2_000).body(bitfinex_body);
/// 120 requests a minute.
static GEMINI: Service = Service::new("Gemini", 520);
/// 1,200 weight a minute; a candle snapshot weighs 20 and more per row.
static HYPERLIQUID: Service = Service::new("Hyperliquid", 1_000);
/// The free plan: 200 requests a minute.
static ALPACA: Service = Service::new("Alpaca", 300);
/// 120 requests a second.
static OANDA: Service = Service::new("OANDA", 10);
/// 25 a second, 250 a minute.
static UPSTOX: Service = Service::new("Upstox", 240);

/// A gateway on this computer: IBKR allows 60 history requests per 10
/// minutes.
static GATEWAY: Service = Service::new("IBKR", 0).spare_every(15_000);

/// Whether refreshes nobody is waiting for may go to these services now
/// (with how many requests each); if so their turns are taken, else how
/// long to wait (ms).
pub(crate) fn spare(needs: &[(&'static Service, i64)], now: i64) -> std::result::Result<(), i64> {
    let wait = needs.iter().map(|(s, _)| s.spare_wait(now)).max().unwrap_or(0);
    if wait > 0 {
        return Err(wait);
    }
    for (s, n) in needs {
        s.spare_take(now, *n);
    }
    Ok(())
}

/// The service a symbol's bars come from, by its source's name.
pub(crate) fn of_source(source: &str) -> &'static Service {
    match source {
        "binance" => &BINANCE,
        "binance-perp" => &BINANCE_FUTURES,
        "bybit" | "bybit-perp" => &BYBIT,
        "okx" => &OKX,
        "coinbase" => &COINBASE,
        "kraken" => &KRAKEN,
        "bitfinex" => &BITFINEX,
        "gemini" => &GEMINI,
        "hyperliquid" => &HYPERLIQUID,
        "alpaca" => &ALPACA,
        "oanda" => &OANDA,
        "upstox" => &UPSTOX,
        "ibkr" => &GATEWAY,
        _ => &YAHOO,
    }
}

/// The host and port of a URL ("https://api.bybit.com/v5/…" →
/// "api.bybit.com").
fn authority(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    &rest[..end]
}

/// The service a URL belongs to. Hosts we don't know get one each (per
/// port: a local gateway's), which still pauses on a 429.
pub(crate) fn service(url: &str) -> &'static Service {
    let h = authority(url);
    // Statistics endpoints have tighter limits of their own.
    if h == "fapi.binance.com" && url.contains("/futures/data/") {
        return &BINANCE_FUTURES_DATA;
    }
    if url.contains("/api/v5/rubik/") && matches!(h, "www.okx.com" | "app.okx.com" | "my.okx.com") {
        return &OKX_STATS;
    }
    match h {
        "query1.finance.yahoo.com" | "query2.finance.yahoo.com" | "fc.yahoo.com" => &YAHOO,
        "api.binance.com" | "data-api.binance.vision" => &BINANCE,
        "fapi.binance.com" => &BINANCE_FUTURES,
        "api.bybit.com" => &BYBIT,
        "www.okx.com" | "app.okx.com" | "my.okx.com" => &OKX,
        "api.exchange.coinbase.com" | "api.coinbase.com" => &COINBASE,
        "api.kraken.com" => &KRAKEN,
        "data.binance.vision" | "public.bybit.com" | "static.okx.com" => &FILES,
        "api-pub.bitfinex.com" => &BITFINEX,
        "api.gemini.com" => &GEMINI,
        "api.hyperliquid.xyz" => &HYPERLIQUID,
        "data.alpaca.markets" => &ALPACA,
        "api-fxtrade.oanda.com" | "api-fxpractice.oanda.com" => &OANDA,
        "api.upstox.com" => &UPSTOX,
        _ => other(h),
    }
}

fn other(host: &str) -> &'static Service {
    static OTHERS: OnceLock<Mutex<HashMap<String, &'static Service>>> = OnceLock::new();
    let mut m = OTHERS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    // Kept for good: a handful of hosts per run.
    m.entry(host.to_string())
        .or_insert_with(|| Box::leak(Box::new(Service::new("", 0))))
}

thread_local! {
    /// Set on a chart's thread: its chart closed, so its downloads stop.
    static CANCEL: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

/// Marks this thread's requests as belonging to whatever `flag` stops.
pub(crate) fn set_cancel(flag: Arc<AtomicBool>) {
    CANCEL.with(|c| *c.borrow_mut() = Some(flag));
}

/// This thread's flag, to hand to threads it starts.
pub(crate) fn cancel_flag() -> Option<Arc<AtomicBool>> {
    CANCEL.with(|c| c.borrow().clone())
}

pub(crate) fn cancelled() -> bool {
    CANCEL.with(|c| c.borrow().as_ref().is_some_and(|f| f.load(Ordering::Relaxed)))
}

/// Waits for this request's turn at `s`; Err while it's paused, or once
/// this thread's chart closed.
pub(crate) fn wait(s: &Service) -> Result<()> {
    if cancelled() {
        return Err(Error::Down(STOPPED.into()));
    }
    let mut left = s.hold(now_ms())?;
    while left > 0 {
        let step = left.min(100);
        std::thread::sleep(Duration::from_millis(step as u64));
        left -= step;
        if cancelled() {
            return Err(Error::Down(STOPPED.into()));
        }
    }
    Ok(())
}

/// A `Retry-After` header's wait (seconds, or an HTTP date), in ms.
pub(crate) fn retry_after(value: &str, now: i64) -> Option<i64> {
    let v = value.trim();
    if let Ok(s) = v.parse::<i64>() {
        return Some(s.max(0).saturating_mul(1000));
    }
    let t = jiff::fmt::rfc2822::parse(v).ok()?.timestamp().as_millisecond();
    Some((t - now).max(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_pauses_every_request_then_eases_back() {
        let c = Service::new("Yahoo", 0);
        let t = 1_000_000;
        assert_eq!(c.hold(t).unwrap(), 0);
        c.limited(t, None);
        let e = c.hold(t + 1_000).unwrap_err().to_string();
        assert_eq!(e, "Yahoo is limiting requests. Trying again in 2 min.");
        // Other requests' blocks during the pause don't lengthen it.
        c.limited(t + 5_000, None);
        assert!(c.hold(t + PAUSE_FIRST - 1).is_err());
        // After it: half a second apart for a minute.
        let back = t + PAUSE_FIRST;
        assert_eq!(c.hold(back).unwrap(), 0);
        assert_eq!(c.hold(back).unwrap(), EASE_GAP);
        assert_eq!(c.hold(back).unwrap(), 2 * EASE_GAP);
        assert_eq!(c.hold(back + EASE).unwrap(), 0);
        // A second block in a row: twice as long, then up to 15 minutes.
        c.limited(back + EASE, None);
        assert!(c.hold(back + EASE + 2 * PAUSE_FIRST - 1).is_err());
        assert!(c.hold(back + EASE + 2 * PAUSE_FIRST).is_ok());
        let mut now = back + EASE + 2 * PAUSE_FIRST;
        for _ in 0..5 {
            c.limited(now, None);
            now += PAUSE_MAX;
        }
        c.limited(now, None);
        assert!(c.hold(now + PAUSE_MAX - 1).is_err());
        assert!(c.hold(now + PAUSE_MAX).is_ok());
        // An answer resets the count: the next block is 2 minutes again.
        c.answered();
        let later = now + PAUSE_MAX + EASE;
        c.limited(later, None);
        assert!(c.hold(later + PAUSE_FIRST).is_ok());
    }

    #[test]
    fn requests_are_spaced_and_the_service_says_how_long() {
        let s = Service::new("Bitfinex", 2_000);
        let t = 5_000_000;
        assert_eq!(s.hold(t).unwrap(), 0);
        assert_eq!(s.hold(t).unwrap(), 2_000);
        assert_eq!(s.hold(t + 500).unwrap(), 3_500);
        // Retry-After wins over the usual schedule.
        s.limited(t, Some(30_000));
        assert!(s.hold(t + 29_999).is_err());
        assert!(s.hold(t + 30_000).is_ok());
        assert_eq!(retry_after("120", 0), Some(120_000));
        assert_eq!(
            retry_after("Thu, 10 Dec 2026 10:00:30 GMT", 1_796_896_800_000),
            Some(30_000)
        );
        // Bybit's ban is 10 minutes, and a 403 there is one.
        assert!(BYBIT.limits(403) && !OKX.limits(403) && OKX.limits(429) && BINANCE.limits(418));
        BYBIT.limited(t, None);
        assert_eq!(
            BYBIT.hold(t + 1).unwrap_err().to_string(),
            "Bybit is limiting requests. Trying again in 10 min."
        );
        assert!(BYBIT.hold(t + 10 * 60_000).is_ok());
        // An unknown host: its own, unnamed.
        let o = service("https://example.org/x");
        assert!(std::ptr::eq(o, service("https://example.org/y?z")));
        assert!(!std::ptr::eq(o, service("https://example.org:8443/y")));
        o.limited(t, None);
        assert!(
            o.hold(t + 1)
                .unwrap_err()
                .to_string()
                .starts_with("The data service is limiting")
        );
    }

    #[test]
    fn bodies_that_mean_too_many() {
        assert!(bybit_body(
            &serde_json::json!({"retCode": 10006, "retMsg": "Too many visits!"})
        ));
        assert!(!bybit_body(&serde_json::json!({"retCode": 0})));
        assert!(okx_body(
            &serde_json::json!({"code": "50011", "msg": "Too Many Requests"})
        ));
        assert!(kraken_body(
            &serde_json::json!({"error": ["EGeneral:Too many requests"]})
        ));
        assert!(!kraken_body(
            &serde_json::json!({"error": ["EQuery:Unknown asset pair"]})
        ));
        assert!(bitfinex_body(&serde_json::json!(["error", 11010, "ratelimit: error"])));
        assert!(std::ptr::eq(
            service("https://api.bybit.com/v5/market/kline?x=1"),
            &BYBIT
        ));
    }

    /// Refreshes in the background keep to a part of the pace, and stand
    /// back for a pause and for requests somebody is waiting for.
    #[test]
    fn refreshes_in_the_background_only_get_what_is_spare() {
        static YAHOO: Service = Service::new("Yahoo", 100).spare_every(3_000);
        static KRAKEN: Service = Service::new("Kraken", 1_000);
        let t = 9_000_000;
        // An hour of asking every 50 ms: 20 a minute get through.
        let sent = (0..72_000)
            .filter(|k| spare(&[(&YAHOO, 1)], t + k * 50).is_ok())
            .count();
        assert_eq!(sent, 1_200);
        let t = t + 3_700_000;
        // One that takes three requests waits three turns after.
        assert_eq!(spare(&[(&YAHOO, 3)], t), Ok(()));
        assert_eq!(spare(&[(&YAHOO, 1)], t), Err(9_000));
        // Both services have to be free, and neither's turn is used up.
        assert_eq!(spare(&[(&YAHOO, 1), (&KRAKEN, 1)], t), Err(9_000));
        assert_eq!(spare(&[(&KRAKEN, 1)], t), Ok(()));
        // A chart's downloads are queued: they go first.
        let t = t + 60_000;
        for _ in 0..20 {
            YAHOO.hold(t).unwrap();
        }
        assert_eq!(spare(&[(&YAHOO, 1)], t), Err(2_000));
        assert_eq!(spare(&[(&YAHOO, 1)], t + 1_900), Ok(()));
        // Nothing at all while paused, nor in the minute after.
        let t = t + 60_000;
        YAHOO.limited(t, None);
        assert_eq!(spare(&[(&YAHOO, 1)], t), Err(PAUSE_FIRST + EASE));
        assert_eq!(spare(&[(&YAHOO, 1)], t + PAUSE_FIRST + EASE), Ok(()));
    }

    #[test]
    fn a_closed_chart_stops_waiting() {
        let s = Service::new("Bitfinex", 60_000);
        s.hold(now_ms()).unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        set_cancel(flag.clone());
        let f = flag.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            f.store(true, Ordering::Relaxed);
        });
        let t = std::time::Instant::now();
        let e = wait(&s).unwrap_err().to_string();
        assert_eq!(e, STOPPED);
        assert!(t.elapsed() < Duration::from_secs(2));
        CANCEL.with(|c| *c.borrow_mut() = None);
    }
}
