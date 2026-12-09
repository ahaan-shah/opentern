//! What every market data source provides, plus the shared HTTP and
//! websocket plumbing.

use opentern_core::{Bar, Symbol, Timeframe};
use std::net::TcpStream;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub enum Error {
    /// Couldn't reach the service at all.
    Offline,
    /// The service answered with something we can't use.
    Bad(String),
    /// The service is down or too slow while the internet works; the
    /// message names it.
    Down(String),
}

/// What an `Offline` error says when nothing has answered lately: the
/// only case that blames the connection.
pub const NO_INTERNET: &str = "Couldn't connect. Check your internet connection or proxy (Settings → General).";

/// What an `Offline` error says while other services answer: this one may
/// be blocked on this network, which a proxy gets around.
pub const UNREACHABLE: &str =
    "Couldn't reach the data service. If your network blocks it, use a proxy (Settings → General).";

/// What a keyed request says when the service refused the key (401, 403);
/// `check` tells it apart by this.
pub const KEY_REFUSED: &str = "The data service refused the key. Check it in Settings → Data providers.";

/// The start of what Yahoo's 404 says: a symbol it no longer has.
pub const GONE: &str = "Yahoo has no data for this symbol";

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Something else answered lately (a stream, another request):
            // the internet works, this service doesn't.
            Error::Offline if net_ok() => write!(f, "{UNREACHABLE}"),
            Error::Offline => write!(f, "{NO_INTERNET}"),
            Error::Bad(m) | Error::Down(m) => write!(f, "{m}"),
        }
    }
}

/// When any service last answered (ms since the epoch).
static LAST_OK: AtomicI64 = AtomicI64::new(0);

/// Notes that a service answered: the internet works.
pub(crate) fn mark_ok() {
    LAST_OK.store(now_ms(), Ordering::Relaxed);
}

/// Whether anything answered in the last two minutes.
pub fn net_ok() -> bool {
    now_ms() - LAST_OK.load(Ordering::Relaxed) < 120_000
}

pub type Result<T> = std::result::Result<T, Error>;

/// One message from a live stream.
pub enum Live {
    /// The forming (or just-closed) bar of the streamed interval.
    Bar(Bar),
    /// Nothing arrived for a moment: a chance to handle requests.
    Idle,
}

pub trait Provider: Send + Sync {
    /// Intervals the source serves directly; others are resampled.
    fn natives(&self) -> Vec<Timeframe>;
    /// The newest `n` bars, oldest first.
    fn latest(&self, sym: &Symbol, tf: Timeframe, n: usize) -> Result<Vec<Bar>>;
    /// Bars from `start` (inclusive) up to now.
    fn since(&self, sym: &Symbol, tf: Timeframe, start: i64) -> Result<Vec<Bar>>;
    /// Up to `n` bars older than `end`; empty when history runs out.
    fn before(&self, sym: &Symbol, tf: Timeframe, end: i64, n: usize) -> Result<Vec<Bar>>;
    /// Streams the forming bar until `sink` returns false or the connection
    /// drops (then the caller reconnects).
    fn stream(&self, sym: &Symbol, tf: Timeframe, sink: &mut dyn FnMut(Live) -> bool) -> Result<()>;
}

/// The agent a long-lived source keeps: always the one for the proxy route
/// now, built again when the route changes (a proxy set in Settings, or
/// the computer's proxy stopping answering), so no source is left on the
/// old one.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Shared;

impl std::ops::Deref for Shared {
    type Target = ureq::Agent;

    fn deref(&self) -> &ureq::Agent {
        type Current = Option<(opentern_core::net::Route, &'static ureq::Agent)>;
        static CURRENT: std::sync::RwLock<Current> = std::sync::RwLock::new(None);
        let route = opentern_core::net::route();
        if let Ok(g) = CURRENT.read()
            && let Some((r, a)) = g.as_ref()
            && *r == route
        {
            return a;
        }
        // Kept for good: routes change rarely, and a request still in
        // flight may hold the old one.
        let a: &'static ureq::Agent = Box::leak(Box::new(agent()));
        if let Ok(mut g) = CURRENT.write() {
            *g = Some((route, a));
        }
        a
    }
}

pub(crate) fn agent() -> ureq::Agent {
    opentern_core::net::agent_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        // A blocked host often swallows the connection attempt; give up on
        // it soon so a fallback host gets its turn.
        .timeout_connect(Some(Duration::from_secs(8)))
        .user_agent(concat!(
            "Mozilla/5.0 (compatible; opentern/",
            env!("CARGO_PKG_VERSION"),
            ")"
        ))
        .build()
        .into()
}

/// Why a GET failed, before it's put in words.
#[derive(Debug)]
enum Fail {
    Status(u16),
    /// Connected but no answer in time.
    Slow,
    /// No connection (or a network that intercepts the host).
    Connect,
    Other(String),
}

/// A GET with an optional time limit of its own.
fn fetch_json(agent: &ureq::Agent, url: &str, limit: Option<Duration>) -> std::result::Result<serde_json::Value, Fail> {
    let mut req = agent.get(url);
    if let Some(d) = limit {
        req = req.config().timeout_global(Some(d)).build();
    }
    read_json(req.call())
}

/// A POST of a JSON body, for APIs that take their query that way
/// (Hyperliquid's `/info`). Errors read as `get_json`'s do.
pub(crate) fn post_json(agent: &ureq::Agent, url: &str, body: &serde_json::Value) -> Result<serde_json::Value> {
    let resp = agent
        .post(url)
        .header("Content-Type", "application/json")
        .send(body.to_string());
    read_json(resp).map_err(|f| match f {
        Fail::Status(c) => Error::Bad(format!("The data service answered with an error ({c}).")),
        Fail::Slow | Fail::Connect => Error::Offline,
        Fail::Other(m) => Error::Bad(m),
    })
}

/// A reply's body as JSON, or why there's none.
fn read_json(
    resp: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> std::result::Result<serde_json::Value, Fail> {
    let mut resp = resp.map_err(|e| match e {
        ureq::Error::StatusCode(c) => Fail::Status(c),
        ureq::Error::Timeout(_) | ureq::Error::BodyStalled => Fail::Slow,
        ureq::Error::Io(_)
        | ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        // A network that intercepts a blocked host fails the handshake or
        // answers with something that isn't the service.
        | ureq::Error::Tls(_)
        | ureq::Error::Rustls(_)
        | ureq::Error::Protocol(_) => Fail::Connect,
        e => Fail::Other(e.to_string()),
    })?;
    let text = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_string()
        .map_err(|_| Fail::Slow)?;
    mark_ok();
    serde_json::from_str(&text).map_err(|e| Fail::Other(format!("Unexpected reply from the data service: {e}")))
}

pub(crate) fn get_json(agent: &ureq::Agent, url: &str) -> Result<serde_json::Value> {
    if let Some(path) = YAHOO.iter().find_map(|h| url.strip_prefix(h)) {
        return yahoo_get(agent, &YAHOO, &YAHOO_AT, YAHOO_FIRST, path);
    }
    get_json_refusal(agent, url).map_err(|(e, _)| e)
}

/// `get_json`, also saying whether the host refused the request itself
/// (400 or 404): a mirror of the same API would refuse it too, so there's
/// no point asking another host.
pub(crate) fn get_json_refusal(
    agent: &ureq::Agent,
    url: &str,
) -> std::result::Result<serde_json::Value, (Error, bool)> {
    fetch_json(agent, url, None).map_err(|f| match f {
        Fail::Status(c) => (
            Error::Bad(format!("The data service answered with an error ({c}).")),
            matches!(c, 400 | 404),
        ),
        Fail::Slow | Fail::Connect => (Error::Offline, false),
        Fail::Other(m) => (Error::Bad(m), false),
    })
}

/// Yahoo's two API hosts; the same data on each.
const YAHOO: [&str; 2] = ["https://query1.finance.yahoo.com", "https://query2.finance.yahoo.com"];
/// Which of them answered last (asked first).
static YAHOO_AT: AtomicUsize = AtomicUsize::new(0);
/// How long the first host gets before the other is asked.
const YAHOO_FIRST: Duration = Duration::from_secs(5);

/// Yahoo's throttle, shared by every request to it: the first 429 pauses
/// them all (2 minutes, doubling on each block after, up to 15) instead of
/// every chart retrying on both hosts, which can stretch a block. After a
/// pause requests go out half a second apart for a minute, so a dozen
/// charts reloading don't arrive as a burst. Yahoo publishes no limits.
pub(crate) struct Cool {
    /// Until when nothing is sent (ms).
    until: AtomicI64,
    /// Blocks in a row (reset by an answer).
    strikes: AtomicUsize,
    /// The next free send time while easing back in (ms).
    next: std::sync::Mutex<i64>,
}

const COOL_FIRST: i64 = 2 * 60_000;
const COOL_MAX: i64 = 15 * 60_000;
const COOL_EASE: i64 = 60_000;
const COOL_GAP: i64 = 500;

impl Cool {
    pub(crate) const fn new() -> Cool {
        Cool {
            until: AtomicI64::new(0),
            strikes: AtomicUsize::new(0),
            next: std::sync::Mutex::new(0),
        }
    }

    /// Err while paused; else how long to wait before sending (ms).
    pub(crate) fn hold(&self, now: i64) -> Result<i64> {
        let until = self.until.load(Ordering::Relaxed);
        if now < until {
            let min = (until - now + 59_999) / 60_000;
            return Err(Error::Down(format!(
                "Yahoo is limiting requests. Trying again in {min} min."
            )));
        }
        if until == 0 || now >= until + COOL_EASE {
            return Ok(0);
        }
        let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
        let slot = (*next).max(now);
        *next = slot + COOL_GAP;
        Ok((slot - now).min(COOL_EASE))
    }

    /// A 429: pause everything. Answers already on their way while paused
    /// don't count as another block.
    pub(crate) fn limited(&self, now: i64) {
        if now < self.until.load(Ordering::Relaxed) {
            return;
        }
        let n = self.strikes.fetch_add(1, Ordering::Relaxed).min(3) as u32;
        let until = now + (COOL_FIRST << n).min(COOL_MAX);
        self.until.store(until, Ordering::Relaxed);
        *self.next.lock().unwrap_or_else(|e| e.into_inner()) = until;
    }

    /// Yahoo answered.
    pub(crate) fn answered(&self) {
        self.strikes.store(0, Ordering::Relaxed);
    }
}

pub(crate) static YAHOO_COOL: Cool = Cool::new();

/// Waits out Yahoo's pause (`Cool`), or says it's on.
pub(crate) fn yahoo_hold() -> Result<()> {
    let wait = YAHOO_COOL.hold(now_ms())?;
    if wait > 0 {
        std::thread::sleep(Duration::from_millis(wait as u64));
    }
    Ok(())
}

/// A Yahoo GET on whichever host answers: the one that answered last gets
/// `YAHOO_FIRST`, then the other is asked (a slow or failing host, seen
/// for NSE charts in Nov 2026: 502s after 15 s on query1 while query2
/// answered at once). A 404 or other refusal is the same on both.
fn yahoo_get(
    agent: &ureq::Agent,
    hosts: &[&str],
    at: &AtomicUsize,
    first: Duration,
    path: &str,
) -> Result<serde_json::Value> {
    yahoo_hold()?;
    let start = at.load(Ordering::Relaxed);
    let mut last = Fail::Connect;
    for k in 0..hosts.len() {
        let i = (start + k) % hosts.len();
        let limit = (k == 0).then_some(first);
        match fetch_json(agent, &format!("{}{path}", hosts[i]), limit) {
            Ok(v) => {
                at.store(i, Ordering::Relaxed);
                YAHOO_COOL.answered();
                return Ok(v);
            }
            // Limited: the other host is the same Yahoo, so pause instead.
            Err(Fail::Status(429)) => {
                YAHOO_COOL.limited(now_ms());
                return Err(Error::Down("Yahoo is limiting requests. Trying again in 2 min.".into()));
            }
            Err(Fail::Status(404)) => {
                return Err(Error::Bad(format!("{GONE}. It may have been renamed or delisted.")));
            }
            Err(Fail::Status(c)) if c < 500 && c != 429 => {
                return Err(Error::Bad(format!("Yahoo answered with an error ({c}).")));
            }
            Err(f) => last = f,
        }
    }
    Err(match last {
        Fail::Status(c) => Error::Down(format!("Yahoo isn't answering right now (error {c}).")),
        Fail::Slow => Error::Down("Yahoo is too slow to answer right now.".into()),
        Fail::Connect if net_ok() => Error::Down("Couldn't reach Yahoo.".into()),
        Fail::Connect => Error::Offline,
        Fail::Other(m) => Error::Bad(m),
    })
}

/// The largest websocket message accepted (Binance's combined quote stream
/// sends well under 100 KB).
const WS_MAX_MESSAGE: usize = 8 << 20;

pub(crate) type Socket = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

/// Opens a TLS websocket. Returns the socket and a second handle on the
/// TCP stream, used to set a short read timeout so the stream loop can
/// handle requests between messages.
pub(crate) fn websocket(host: &str, port: u16, path: &str) -> Result<(Socket, TcpStream)> {
    // Without a timeout a blocked host keeps a connect hanging for minutes.
    // Through the proxy when there is one.
    let tcp = opentern_core::net::dial(host, port, Duration::from_secs(8)).map_err(|_| Error::Offline)?;
    tcp.set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|_| Error::Offline)?;
    let handle = tcp.try_clone().map_err(|_| Error::Offline)?;
    let url = format!("wss://{host}:{port}{path}");
    // Market data comes in small messages; a service (or anything posing as
    // one) can't make the app hold more than this at once.
    let limits = tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(WS_MAX_MESSAGE))
        .max_frame_size(Some(WS_MAX_MESSAGE));
    let (ws, _) = tungstenite::client_tls_with_config(url, tcp, Some(limits), None).map_err(|_| Error::Offline)?;
    handle
        .set_read_timeout(Some(Duration::from_millis(250)))
        .map_err(|_| Error::Offline)?;
    Ok((ws, handle))
}

/// How long a websocket may stay silent before it's asked for a pong, and
/// how long that pong may take before the connection counts as dead.
const QUIET: Duration = Duration::from_secs(30);
const PONG_WAIT: Duration = Duration::from_secs(20);

/// Notices a connection that died without closing (the laptop slept, the
/// network changed): reads only time out then, and without this the chart
/// stayed "live" on frozen prices for good.
pub(crate) struct Alive {
    heard: std::time::Instant,
    pinged: Option<std::time::Instant>,
    quiet: Duration,
    pong_wait: Duration,
}

impl Default for Alive {
    fn default() -> Alive {
        Alive::within(QUIET, PONG_WAIT)
    }
}

impl Alive {
    fn within(quiet: Duration, pong_wait: Duration) -> Alive {
        Alive {
            heard: std::time::Instant::now(),
            pinged: None,
            quiet,
            pong_wait,
        }
    }

    /// After a read timed out: ping a quiet connection, give up on one
    /// that didn't answer.
    fn quiet(&mut self, ws: &mut Socket) -> Result<()> {
        match self.pinged {
            Some(at) if at.elapsed() >= self.pong_wait => Err(Error::Offline),
            None if self.heard.elapsed() >= self.quiet => {
                ws.send(tungstenite::Message::Ping(Vec::new().into()))
                    .map_err(|_| Error::Offline)?;
                self.pinged = Some(std::time::Instant::now());
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

/// Reads one text message, or `None` on a read timeout or a non-text
/// frame. Errors mean the connection is gone, including one that went
/// silent and didn't answer a ping (`Alive`).
pub(crate) fn read_text(ws: &mut Socket, alive: &mut Alive) -> Result<Option<String>> {
    use tungstenite::Message;
    let got = match ws.read() {
        Ok(Message::Text(t)) => Some(t.to_string()),
        Ok(Message::Close(_)) => return Err(Error::Offline),
        Ok(_) => None,
        Err(tungstenite::Error::Io(e))
            if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
        {
            alive.quiet(ws)?;
            return Ok(None);
        }
        Err(_) => return Err(Error::Offline),
    };
    alive.heard = std::time::Instant::now();
    alive.pinged = None;
    mark_ok();
    Ok(got)
}

pub(crate) fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// A JSON number or numeric string as f64 (Binance sends prices as strings).
pub(crate) fn num(v: &serde_json::Value) -> Option<f64> {
    match v {
        serde_json::Value::String(s) => s.parse().ok(),
        serde_json::Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// GET with extra headers (API keys, bearer tokens).
pub(crate) fn get_json_with(agent: &ureq::Agent, url: &str, headers: &[(&str, &str)]) -> Result<serde_json::Value> {
    // These carry the user's keys (some in headers of the service's own
    // naming, which a redirect would pass on): never follow one elsewhere.
    let mut req = agent.get(url).config().max_redirects(0).build();
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let mut resp = req.call().map_err(|e| match e {
        ureq::Error::StatusCode(401 | 403) => Error::Bad(KEY_REFUSED.into()),
        ureq::Error::StatusCode(c) => Error::Bad(format!("The data service answered with an error ({c}).")),
        ureq::Error::Io(_)
        | ureq::Error::Timeout(_)
        | ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::BodyStalled
        // A network that intercepts a blocked host fails the handshake or
        // answers with something that isn't the service.
        | ureq::Error::Tls(_)
        | ureq::Error::Rustls(_)
        | ureq::Error::Protocol(_) => Error::Offline,
        e => Error::Bad(e.to_string()),
    })?;
    let text = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_string()
        .map_err(|_| Error::Offline)?;
    mark_ok();
    serde_json::from_str(&text).map_err(|e| Error::Bad(format!("Unexpected reply from the data service: {e}")))
}

/// Up to `n` bars older than `end`, for APIs that return the newest page
/// ending at a time: `fetch(end_inclusive)` gives bars oldest first.
pub(crate) fn page_back(mut fetch: impl FnMut(i64) -> Result<Vec<Bar>>, end: i64, n: usize) -> Result<Vec<Bar>> {
    let mut out: Vec<Bar> = Vec::new();
    let mut end = end - 1;
    while out.len() < n {
        let page: Vec<Bar> = fetch(end)?.into_iter().filter(|b| b.time <= end).collect();
        let Some(first) = page.first() else { break };
        end = first.time - 1;
        out.splice(0..0, page);
    }
    if out.len() > n {
        out.drain(..out.len() - n);
    }
    Ok(out)
}

/// Spaces one source's requests at least `gap` apart, across every thread
/// (its published rate limit), so pages can be asked for at once.
pub(crate) struct Pace {
    next: std::sync::Mutex<Option<Instant>>,
    gap: Duration,
}

impl Pace {
    pub(crate) const fn new(gap: Duration) -> Pace {
        Pace {
            next: std::sync::Mutex::new(None),
            gap,
        }
    }

    /// Waits for this request's turn.
    pub(crate) fn wait(&self) {
        let at = {
            let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            let at = next.map_or(now, |n| n.max(now));
            *next = Some(at + self.gap);
            at
        };
        std::thread::sleep(at.saturating_duration_since(Instant::now()));
    }
}

/// Up to `n` bars older than `end`, as `page_back`, but asking for several
/// pages at once: `fetch(e)` gives the bars up to `e` (inclusive) of a
/// window about `span` ms long, and the windows are laid end to end back
/// from `end`. A window with fewer bars (a quiet market) only leaves more
/// to ask for in the next round; a round whose oldest window is empty has
/// reached the start of the history. `pace` keeps to the source's limit.
pub(crate) fn page_back_at_once(
    fetch: impl Fn(i64) -> Result<Vec<Bar>> + Sync,
    end: i64,
    n: usize,
    span: i64,
    per_page: usize,
    pace: &Pace,
) -> Result<Vec<Bar>> {
    let span = span.max(1);
    let per_page = per_page.max(1);
    let mut out: std::collections::BTreeMap<i64, Bar> = std::collections::BTreeMap::new();
    let mut e = end - 1;
    while out.len() < n {
        let pages = (n - out.len()).div_ceil(per_page).clamp(1, 32);
        let ends: Vec<i64> = (0..pages as i64).map(|k| e - k * span).collect();
        let got: Vec<Result<Vec<Bar>>> = std::thread::scope(|sc| {
            let hs: Vec<_> = ends
                .iter()
                .map(|&e| {
                    let fetch = &fetch;
                    sc.spawn(move || {
                        pace.wait();
                        fetch(e)
                    })
                })
                .collect();
            hs.into_iter()
                .map(|h| h.join().unwrap_or(Err(Error::Offline)))
                .collect()
        });
        let mut oldest_empty = false;
        let mut first = e;
        for (k, (r, &we)) in got.into_iter().zip(&ends).enumerate() {
            let page = r?;
            if k == pages - 1 && page.iter().all(|b| b.time > we) {
                oldest_empty = true;
            }
            for b in page.into_iter().filter(|b| b.time <= we) {
                first = first.min(b.time);
                out.insert(b.time, b);
            }
        }
        if oldest_empty || first >= e {
            break;
        }
        // Next round: from before everything fetched (windows that came
        // back short leave their gap to this round's last window).
        e = (e - pages as i64 * span).min(first - 1);
    }
    let mut out: Vec<Bar> = out.into_values().collect();
    if out.len() > n {
        out.drain(..out.len() - n);
    }
    Ok(out)
}

/// Bars from `start` to `until` (now, usually), for APIs that take a time
/// window: `fetch(from, to)` gives bars oldest first; windows are `span` ms.
pub(crate) fn page_forward(
    mut fetch: impl FnMut(i64, i64) -> Result<Vec<Bar>>,
    start: i64,
    until: i64,
    span: i64,
) -> Result<Vec<Bar>> {
    let mut out: Vec<Bar> = Vec::new();
    let mut from = start;
    let span = span.max(1);
    while from <= until {
        let to = from + span - 1;
        let page = fetch(from, to)?;
        for b in page {
            if b.time >= from && out.last().is_none_or(|l| b.time > l.time) {
                out.push(b);
            }
        }
        from = to + 1;
    }
    Ok(out)
}

/// Sends a text frame.
pub(crate) fn send_text(ws: &mut Socket, text: &str) -> Result<()> {
    ws.send(tungstenite::Message::Text(text.into()))
        .map_err(|_| Error::Offline)
}

/// A websocket stream of candles: subscribe, keep alive with `ping` every
/// `every`, and pass each parsed bar to `sink`.
pub(crate) fn ws_candles(
    host: &str,
    port: u16,
    path: &str,
    subscribe: &str,
    ping: Option<(&str, Duration)>,
    parse: impl Fn(&serde_json::Value) -> Vec<Bar>,
    sink: &mut dyn FnMut(Live) -> bool,
) -> Result<()> {
    let (mut ws, _tcp) = websocket(host, port, path)?;
    if !subscribe.is_empty() {
        send_text(&mut ws, subscribe)?;
    }
    let mut last_ping = std::time::Instant::now();
    let mut alive = Alive::default();
    loop {
        if let Some((msg, every)) = ping
            && last_ping.elapsed() >= every
        {
            send_text(&mut ws, msg)?;
            last_ping = std::time::Instant::now();
        }
        let bars = match read_text(&mut ws, &mut alive)? {
            Some(text) => serde_json::from_str::<serde_json::Value>(&text)
                .map(|v| parse(&v))
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let mut go = true;
        if bars.is_empty() {
            go = sink(Live::Idle);
        }
        for b in bars {
            go &= sink(Live::Bar(b));
        }
        if !go {
            let _ = ws.close(None);
            return Ok(());
        }
    }
}

/// RFC 3339 text for a time in ms (UTC).
pub(crate) fn rfc3339(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .map(|t| t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_default()
}

/// RFC 3339 / ISO text (any offset, any fraction) → ms.
/// Unix seconds from a reply → ms, for a time a market could have (1900
/// to 2200); None for anything else (a hostile or broken reply's
/// `i64::MAX` would overflow the multiplication).
pub(crate) fn secs_ms(s: i64) -> Option<i64> {
    (-2_208_988_800..=7_258_118_400).contains(&s).then(|| s * 1000)
}

/// A time in ms from a reply, if it's in that range.
pub(crate) fn sane_ms(ms: i64) -> Option<i64> {
    (-2_208_988_800_000..=7_258_118_400_000).contains(&ms).then_some(ms)
}

pub(crate) fn parse_time(s: &str) -> Option<i64> {
    s.parse::<jiff::Timestamp>().ok().map(|t| t.as_millisecond())
}

/// "BTCUSDT" → ("BTC", "USDT"), splitting at a known quote currency.
pub(crate) fn split_pair(t: &str) -> Option<(&str, &str)> {
    const QUOTES: [&str; 12] = [
        "USDT", "USDC", "FDUSD", "BUSD", "DAI", "USD", "EUR", "GBP", "JPY", "BTC", "ETH", "TRY",
    ];
    QUOTES
        .iter()
        .find_map(|q| t.strip_suffix(q).filter(|b| !b.is_empty()).map(|b| (b, *q)))
}

#[cfg(test)]
mod yahoo_host_tests {
    use super::*;

    #[test]
    fn a_block_pauses_every_yahoo_request_then_eases_back() {
        let c = Cool::new();
        let t = 1_000_000;
        assert_eq!(c.hold(t).unwrap(), 0);
        c.limited(t);
        let e = c.hold(t + 1_000).unwrap_err().to_string();
        assert!(e.contains("2 min"), "{e}");
        // Other requests' 429s during the pause don't lengthen it.
        c.limited(t + 5_000);
        assert!(c.hold(t + COOL_FIRST - 1).is_err());
        // After it: half a second apart for a minute.
        let back = t + COOL_FIRST;
        assert_eq!(c.hold(back).unwrap(), 0);
        assert_eq!(c.hold(back).unwrap(), COOL_GAP);
        assert_eq!(c.hold(back).unwrap(), 2 * COOL_GAP);
        assert_eq!(c.hold(back + COOL_EASE).unwrap(), 0);
        // A second block in a row: twice as long, then up to 15 minutes.
        c.limited(back + COOL_EASE);
        assert!(c.hold(back + COOL_EASE + 2 * COOL_FIRST - 1).is_err());
        assert!(c.hold(back + COOL_EASE + 2 * COOL_FIRST).is_ok());
        let mut now = back + COOL_EASE + 2 * COOL_FIRST;
        for _ in 0..5 {
            c.limited(now);
            now += COOL_MAX;
        }
        c.limited(now);
        assert!(c.hold(now + COOL_MAX - 1).is_err());
        assert!(c.hold(now + COOL_MAX).is_ok());
        // An answer resets the count: the next block is 2 minutes again.
        c.answered();
        let later = now + COOL_MAX + COOL_EASE;
        c.limited(later);
        assert!(c.hold(later + COOL_FIRST).is_ok());
    }
    use std::io::{Read, Write};

    /// A local server answering every request with `status` and `body`
    /// after `wait`.
    fn serve(status: u16, body: &'static str, wait: Duration) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    let _ = c.read(&mut buf);
                    std::thread::sleep(wait);
                    let _ = write!(
                        c,
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                });
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn a_slow_or_failing_host_falls_back_and_is_remembered() {
        let agent = agent();
        let good = serve(200, r#"{"ok":true}"#, Duration::ZERO);
        let at = AtomicUsize::new(0);
        // Slow: given up on after the first host's limit.
        let slow = serve(200, r#"{"ok":false}"#, Duration::from_secs(3));
        let t = std::time::Instant::now();
        let v = yahoo_get(&agent, &[&slow, &good], &at, Duration::from_millis(300), "/x").unwrap();
        assert_eq!(v["ok"], true);
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        assert_eq!(
            at.load(Ordering::Relaxed),
            1,
            "the host that answered goes first next time"
        );
        // A server error on one host: the other.
        let at = AtomicUsize::new(0);
        let broken = serve(502, "", Duration::ZERO);
        assert_eq!(
            yahoo_get(&agent, &[&broken, &good], &at, Duration::from_secs(5), "/x").unwrap()["ok"],
            true
        );
        // A 404 is the same on both: said at once, as a symbol that's gone.
        let gone = serve(404, "", Duration::ZERO);
        let e = yahoo_get(
            &agent,
            &[&gone, &good],
            &AtomicUsize::new(0),
            Duration::from_secs(5),
            "/x",
        )
        .unwrap_err();
        assert!(e.to_string().starts_with(GONE), "{e}");
        // Both failing while the internet works: Yahoo is named, not the
        // connection.
        mark_ok();
        let e = yahoo_get(
            &agent,
            &[&broken, &broken],
            &AtomicUsize::new(0),
            Duration::from_secs(5),
            "/x",
        )
        .unwrap_err();
        assert_eq!(e.to_string(), "Yahoo isn't answering right now (error 502).");
        assert!(
            !Error::Offline.to_string().contains("internet"),
            "something answered just now"
        );
    }
}

#[cfg(test)]
mod paging_tests {
    use super::*;

    fn bar(t: i64) -> Bar {
        Bar {
            time: t,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            quote_volume: None,
            volume: 0.0,
        }
    }

    #[test]
    fn pages_back_and_forward() {
        // A source with a bar every 10 ms from 0 to 990, pages of 7.
        let all: Vec<Bar> = (0..100).map(|i| bar(i * 10)).collect();
        let back = page_back(
            |end| {
                let v: Vec<Bar> = all.iter().filter(|b| b.time <= end).cloned().collect();
                Ok(v[v.len().saturating_sub(7)..].to_vec())
            },
            500,
            20,
        )
        .unwrap();
        assert_eq!(back.len(), 20);
        assert_eq!((back[0].time, back[19].time), (300, 490));
        let fwd = page_forward(
            |from, to| Ok(all.iter().filter(|b| b.time >= from && b.time <= to).cloned().collect()),
            955,
            1000,
            30,
        );
        let fwd = fwd.unwrap();
        assert_eq!(fwd.first().map(|b| b.time), Some(960));
        assert_eq!(fwd.last().map(|b| b.time), Some(990));
        assert_eq!(split_pair("BTCUSDT"), Some(("BTC", "USDT")));
        assert_eq!(split_pair("ETHBTC"), Some(("ETH", "BTC")));
        assert_eq!(parse_time("2024-01-02T14:30:00.000000000Z"), Some(1_704_205_800_000));
        assert_eq!(rfc3339(1_704_205_800_000), "2024-01-02T14:30:00Z");
    }
}

#[cfg(test)]
mod alive_tests {
    use super::*;
    use std::net::TcpListener;
    use tungstenite::stream::MaybeTlsStream;

    /// A local server that answers pings only when `answers`, else holds
    /// the connection open and silent (a dead network looks like that).
    fn client(answers: bool) -> Socket {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(tcp).unwrap();
            if answers {
                // Reading is what makes tungstenite answer a ping.
                while ws.read().is_ok() {}
            } else {
                std::thread::sleep(Duration::from_secs(5));
            }
        });
        let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (ws, _) = tungstenite::client(format!("ws://127.0.0.1:{port}/"), MaybeTlsStream::Plain(tcp)).unwrap();
        if let MaybeTlsStream::Plain(t) = ws.get_ref() {
            t.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        }
        ws
    }

    fn run(ws: &mut Socket, for_ms: u64) -> Result<()> {
        let mut alive = Alive::within(Duration::from_millis(100), Duration::from_millis(200));
        let until = std::time::Instant::now() + Duration::from_millis(for_ms);
        while std::time::Instant::now() < until {
            read_text(ws, &mut alive)?;
        }
        Ok(())
    }

    #[test]
    fn a_silent_connection_that_ignores_pings_counts_as_gone() {
        assert!(matches!(run(&mut client(false), 2000), Err(Error::Offline)));
    }

    #[test]
    fn a_quiet_connection_that_answers_pings_stays() {
        assert!(run(&mut client(true), 1000).is_ok());
    }
}

/// Through a real proxy (network): a small forwarding proxy in this test
/// only, then Yahoo over HTTP and a Binance live stream through it; and a
/// computer proxy that doesn't answer falls back to a direct connection.
#[cfg(test)]
mod proxy_live {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// An HTTP `CONNECT` proxy on this machine; counts the tunnels it made.
    fn forwarder() -> (u16, Arc<AtomicUsize>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        std::thread::spawn(move || {
            for client in l.incoming().flatten() {
                let c = c.clone();
                std::thread::spawn(move || {
                    let mut client = client;
                    let mut head = Vec::new();
                    let mut b = [0u8; 1];
                    while !head.ends_with(b"\r\n\r\n") {
                        if client.read(&mut b).unwrap_or(0) == 0 {
                            return;
                        }
                        head.push(b[0]);
                    }
                    let line = String::from_utf8_lossy(&head).to_string();
                    let target = line.split_whitespace().nth(1).unwrap_or("").to_string();
                    let Ok(up) = TcpStream::connect(&target) else { return };
                    c.fetch_add(1, Ordering::SeqCst);
                    client.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
                    let (mut a, mut b2) = (client.try_clone().unwrap(), up.try_clone().unwrap());
                    let mut up2 = up;
                    let mut cl2 = client;
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut a, &mut up2);
                    });
                    let _ = std::io::copy(&mut b2, &mut cl2);
                });
            }
        });
        (port, count)
    }

    #[test]
    #[ignore]
    fn requests_and_streams_go_through_the_proxy() {
        let (port, count) = forwarder();
        opentern_core::net::set_typed(Some(&format!("http://127.0.0.1:{port}")));
        // HTTP: Yahoo, through the shared agent.
        let v = get_json(
            &Shared,
            "https://query1.finance.yahoo.com/v8/finance/chart/AAPL?range=5d&interval=1d",
        )
        .expect("Yahoo through the proxy");
        assert!(v["chart"]["result"][0]["meta"]["regularMarketPrice"].is_number());
        let after_http = count.load(Ordering::SeqCst);
        assert!(after_http >= 1, "the request went through the proxy");
        // A live stream: Binance's, through the same proxy.
        let (mut ws, _) =
            websocket("data-stream.binance.vision", 443, "/ws/btcusdt@trade").expect("stream through the proxy");
        assert!(
            count.load(Ordering::SeqCst) > after_http,
            "the stream went through the proxy"
        );
        let mut got = false;
        for _ in 0..40 {
            if let Ok(tungstenite::Message::Text(_)) = ws.read() {
                got = true;
                break;
            }
        }
        assert!(got, "a trade came through");
        // A typed proxy that doesn't answer: no quiet direct connection.
        let dead = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_port = dead.local_addr().unwrap().port();
        drop(dead);
        opentern_core::net::set_typed(Some(&format!("http://127.0.0.1:{dead_port}")));
        assert!(
            get_json(
                &Shared,
                "https://query1.finance.yahoo.com/v8/finance/chart/AAPL?range=5d&interval=1d"
            )
            .is_err()
        );
        // The computer's proxy that doesn't answer: direct.
        opentern_core::net::set_typed(None);
        // SAFETY: this ignored test runs alone.
        unsafe {
            std::env::set_var("HTTPS_PROXY", format!("http://127.0.0.1:{dead_port}"));
        }
        let v = get_json(
            &Shared,
            "https://query1.finance.yahoo.com/v8/finance/chart/AAPL?range=5d&interval=1d",
        )
        .expect("direct when the computer's proxy is down");
        assert!(v["chart"]["result"][0]["meta"]["regularMarketPrice"].is_number());
    }
}

#[cfg(test)]
mod paging_at_once_tests {
    use super::*;

    fn bar(t: i64) -> Bar {
        Bar {
            time: t,
            open: t as f64,
            high: t as f64,
            low: t as f64,
            close: t as f64,
            volume: 1.0,
            quote_volume: None,
        }
    }

    /// Asking for pages at once gives exactly what one page at a time
    /// does: with gaps in the market, at the start of the history, and
    /// for both kinds of source (n bars before a time, or a time window).
    #[test]
    fn pages_at_once_match_one_at_a_time() {
        // Bars from t=1000 to 19_999, with a quiet spell and a few
        // missing ones.
        let times: Vec<i64> = (1_000..20_000)
            .filter(|t| !(10_000..10_060).contains(t) && t % 97 != 0)
            .collect();
        let count_before = |e: i64| -> Result<Vec<Bar>> {
            let i = times.partition_point(|&t| t <= e);
            Ok(times[i.saturating_sub(10)..i].iter().map(|&t| bar(t)).collect())
        };
        let window = |e: i64| -> Result<Vec<Bar>> {
            Ok(times
                .iter()
                .filter(|&&t| t > e - 10 && t <= e)
                .map(|&t| bar(t))
                .collect())
        };
        let pace = Pace::new(Duration::ZERO);
        for n in [1, 9, 10, 11, 95, 500, 12_000, 50_000] {
            for end in [20_000, 10_070, 1_005] {
                let want = page_back(count_before, end, n).unwrap();
                let got = page_back_at_once(count_before, end, n, 10, 10, &pace).unwrap();
                assert_eq!(got, want, "count pages, n {n}, end {end}");
                let want = page_back(window, end, n).unwrap();
                let got = page_back_at_once(window, end, n, 10, 10, &pace).unwrap();
                // One at a time stops at the first empty window (the quiet
                // hour); at once only stops at an empty oldest one, so it
                // reaches further back past the gap, never less.
                assert!(
                    got.len() >= want.len() && got.ends_with(&want),
                    "windows, n {n}, end {end}"
                );
                let mut expect: Vec<Bar> = times.iter().filter(|&&t| t < end).map(|&t| bar(t)).collect();
                if expect.len() > n {
                    expect.drain(..expect.len() - n);
                }
                assert!(expect.ends_with(&got), "windows are the real bars, n {n}, end {end}");
            }
        }
    }

    #[test]
    fn the_pace_spaces_requests() {
        let pace = Pace::new(Duration::from_millis(20));
        let t = Instant::now();
        std::thread::scope(|s| {
            for _ in 0..5 {
                s.spawn(|| pace.wait());
            }
        });
        assert!(t.elapsed() >= Duration::from_millis(80));
    }
}
