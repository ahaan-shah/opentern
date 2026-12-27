//! What every market data source provides, plus the shared HTTP and
//! websocket plumbing.

use crate::limits;
use opentern_core::{Bar, Symbol, Timeframe};
use std::net::TcpStream;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::time::Duration;

#[derive(Debug)]
pub enum Error {
    /// Couldn't reach the service at all.
    Offline,
    /// The service answered with something we can't use.
    Bad(String),
    /// The service is down or too slow while the internet works; the
    /// message names it.
    Down(String),
    /// The service won't serve this region at all (HTTP 451): the answer
    /// won't change by asking again, only by leaving through another exit.
    Blocked,
}

impl Error {
    /// Whether asking again could change the answer: a region block won't
    /// (a reconnect only fills the log), a lost connection or a busy
    /// service will.
    pub fn permanent(&self) -> bool {
        matches!(self, Error::Blocked)
    }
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

/// How long a source that refused this region waits before asking again:
/// long enough not to fill the log, short enough to come back by itself once
/// the connection leaves through somewhere else (another VPN server).
pub const BLOCKED_RETRY: Duration = Duration::from_secs(300);

/// What a service says when it won't serve this region at all (HTTP 451, as
/// Binance answers the United States, to REST and to its streams alike):
/// asking again or asking its mirror changes nothing, only another exit does.
pub const REGION_BLOCKED: &str = "This data service doesn't serve your region. Another proxy or VPN server may work.";

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Something else answered lately (a stream, another request):
            // the internet works, this service doesn't.
            Error::Offline if net_ok() => write!(f, "{UNREACHABLE}"),
            Error::Offline => write!(f, "{NO_INTERNET}"),
            Error::Bad(m) | Error::Down(m) => write!(f, "{m}"),
            Error::Blocked => write!(f, "{REGION_BLOCKED}"),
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
    /// Sources with different bars for the same ticker need distinct cache keys.
    fn cache_id(&self, sym: &Symbol) -> String {
        sym.id.clone()
    }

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
    /// Whether the cache holds history the source can't give again (open
    /// interest: recorded as it comes, or kept only for a while there).
    /// Its cache is then never thrown away, and a reading from the stream
    /// (a bar of one value) goes into the bar it falls in instead of
    /// replacing it (`oi::observe`).
    fn recorded(&self) -> bool {
        false
    }
    /// Whether `latest` reaches back to the listing's first bar when asked
    /// for more than there is: a shorter reply is then the whole history.
    /// False for sources that serve only their newest bars (Kraken's 720,
    /// Hyperliquid's 5000): a short reply there starts mid-history, and its
    /// first week or month is only part of one (issue #100).
    fn whole_history(&self, _tf: Timeframe) -> bool {
        true
    }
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
    /// The service is limiting requests (or paused for that, or this
    /// chart closed): what to say.
    Limited(String),
    /// Connected but no answer in time.
    Slow,
    /// No connection (or a network that intercepts the host).
    Connect,
    Other(String),
}

/// A GET with an optional time limit of its own, in its turn at the
/// service (`limits`).
fn fetch_json(agent: &ureq::Agent, url: &str, limit: Option<Duration>) -> std::result::Result<serde_json::Value, Fail> {
    limits::wait(limits::service(url)).map_err(|e| Fail::Limited(e.to_string()))?;
    send_json(agent, url, limit)
}

/// `fetch_json` once its turn has come.
fn send_json(agent: &ureq::Agent, url: &str, limit: Option<Duration>) -> std::result::Result<serde_json::Value, Fail> {
    let svc = limits::service(url);
    let mut req = agent.get(url).config().http_status_as_error(false);
    if let Some(d) = limit {
        req = req.timeout_global(Some(d));
    }
    read_json(svc, req.build().call())
}

/// What a failed request says, for the usual callers.
fn fail_error(f: Fail) -> Error {
    match f {
        // A region block, as `get_json_refusal` reads it: the caller waits
        // long before asking again.
        Fail::Status(451) => Error::Blocked,
        Fail::Status(c) => Error::Bad(format!("The data service answered with an error ({c}).")),
        Fail::Limited(m) => Error::Down(m),
        Fail::Slow | Fail::Connect => Error::Offline,
        Fail::Other(m) => Error::Bad(m),
    }
}

/// A POST of a JSON body, for APIs that take their query that way
/// (Hyperliquid's `/info`). Errors read as `get_json`'s do.
pub(crate) fn post_json(agent: &ureq::Agent, url: &str, body: &serde_json::Value) -> Result<serde_json::Value> {
    let svc = limits::service(url);
    limits::wait(svc)?;
    let resp = agent
        .post(url)
        .header("Content-Type", "application/json")
        .config()
        .http_status_as_error(false)
        .build()
        .send(body.to_string());
    read_json(svc, resp).map_err(fail_error)
}

/// A reply's body as JSON, or why there's none. A reply saying "too
/// many requests" pauses `svc` (`limits`).
fn read_json(
    svc: &limits::Service,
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
    let status = resp.status().as_u16();
    // Bybit's 403 is its IP ban, unless it's the country block (its
    // CDN's page says it's the visitor's; Bybit refuses the United States
    // and mainland China): that's no reason to wait, and it reads as the
    // region block it is (as a 451 would), not "an error (403)".
    if status == 403 && svc.limits(403) {
        let page = resp
            .body_mut()
            .with_config()
            .limit(64 * 1024)
            .read_to_string()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if blocks_the_country(&page) {
            return Err(Fail::Status(451));
        }
    }
    if let Some(f) = limited(svc, &resp) {
        return Err(f);
    }
    if status >= 400 {
        return Err(Fail::Status(status));
    }
    let text = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_string()
        .map_err(|_| Fail::Slow)?;
    mark_ok();
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| Fail::Other(format!("Unexpected reply from the data service: {e}")))?;
    if svc.body_limits(&v) {
        let now = now_ms();
        svc.limited(now, None);
        return Err(Fail::Limited(svc.message(now)));
    }
    svc.answered();
    Ok(v)
}

/// Whether a refusal page (in lower case) says it's about where the visitor
/// is. A page that only mentions a region (its own server's, say) isn't
/// that, and taking it for one would keep asking through an IP ban (issue
/// #145).
fn blocks_the_country(page: &str) -> bool {
    let words: Vec<&str> = page
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let page = words.join(" ");
    let place = ["country", "region", "location", "jurisdiction"];
    place.iter().any(|p| {
        ["your", "your current", "this", "certain", "some", "restricted"]
            .iter()
            .any(|w| format!(" {page} ").contains(&format!(" {w} {p} ")))
    }) || page.contains("country or region")
        || page.contains("countries or regions")
        || page.contains("restricted countries")
        || page.contains("restricted regions")
}

/// A reply whose status says "too many requests": pauses `svc` for as
/// long as it asks (`Retry-After`).
fn limited(svc: &limits::Service, resp: &ureq::http::Response<ureq::Body>) -> Option<Fail> {
    if !svc.limits(resp.status().as_u16()) {
        return None;
    }
    let now = now_ms();
    let after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| limits::retry_after(v, now));
    svc.limited(now, after);
    Some(Fail::Limited(svc.message(now)))
}

pub(crate) fn get_json(agent: &ureq::Agent, url: &str) -> Result<serde_json::Value> {
    if let Some(path) = YAHOO.iter().find_map(|h| url.strip_prefix(h)) {
        return yahoo_get(agent, &YAHOO, &YAHOO_AT, YAHOO_FIRST, path);
    }
    get_json_refusal(agent, url).map_err(|(e, _)| e)
}

/// `get_json` for a request that waited for its turn itself
/// (`limits::wait_for`).
pub(crate) fn get_json_in_turn(agent: &ureq::Agent, url: &str) -> Result<serde_json::Value> {
    send_json(agent, url, None).map_err(fail_error)
}

/// Whether a service is pausing its requests now (`limits`): a stream
/// waiting to reconnect waits too.
pub(crate) fn paused(url: &str) -> bool {
    limits::service(url).paused(now_ms())
}

/// A file to read as it comes: its size and contents, or `None` when
/// there's no such file. Big ones take longer than a request may, so only
/// a stall ends it.
pub(crate) fn download(url: &str) -> Result<Option<(u64, impl std::io::Read + 'static + use<>)>> {
    let svc = limits::service(url);
    limits::wait(svc)?;
    static AGENT: std::sync::Mutex<Option<(opentern_core::net::Route, ureq::Agent)>> = std::sync::Mutex::new(None);
    let agent = {
        let route = opentern_core::net::route();
        let mut a = AGENT.lock().unwrap_or_else(|e| e.into_inner());
        match &*a {
            Some((r, a)) if *r == route => a.clone(),
            _ => {
                let new: ureq::Agent = opentern_core::net::agent_builder()
                    .timeout_connect(Some(Duration::from_secs(8)))
                    .timeout_recv_response(Some(Duration::from_secs(20)))
                    .timeout_recv_body(Some(Duration::from_secs(600)))
                    .http_status_as_error(false)
                    .build()
                    .into();
                *a = Some((route, new.clone()));
                new
            }
        }
    };
    let resp = agent.get(url).call().map_err(|_| Error::Offline)?;
    if limited(svc, &resp).is_some() {
        return Err(Error::Down(svc.message(now_ms())));
    }
    match resp.status().as_u16() {
        200 => {}
        // Storage servers say 403 for a file that isn't there.
        403 | 404 => return Ok(None),
        451 => return Err(Error::Blocked),
        c => return Err(Error::Bad(format!("The data service answered with an error ({c})."))),
    }
    mark_ok();
    let size = resp.body().content_length().unwrap_or(0);
    Ok(Some((size, resp.into_body().into_reader())))
}

/// `get_json`, also saying whether the host refused the request itself
/// (400 or 404, or limited): a mirror of the same API would refuse it
/// too, so there's no point asking another host.
pub(crate) fn get_json_refusal(
    agent: &ureq::Agent,
    url: &str,
) -> std::result::Result<serde_json::Value, (Error, bool)> {
    fetch_json(agent, url, None).map_err(|f| match f {
        // A region block (451, as Binance answers the United States) is the
        // same at its mirrors and won't lift by asking again: no other host
        // is worth asking, and the caller waits long before retrying.
        Fail::Status(451) => (Error::Blocked, true),
        Fail::Status(c) => (
            Error::Bad(format!("The data service answered with an error ({c}).")),
            matches!(c, 400 | 404),
        ),
        Fail::Limited(m) => (Error::Down(m), true),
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

/// Yahoo's pause (`limits::YAHOO`), for requests made elsewhere
/// (`fundamentals::text`): Err while it's on, else after this one's turn.
pub(crate) fn yahoo_hold() -> Result<()> {
    limits::wait(&limits::YAHOO)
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
    let start = at.load(Ordering::Relaxed);
    let mut last = Fail::Connect;
    for k in 0..hosts.len() {
        let i = (start + k) % hosts.len();
        let limit = (k == 0).then_some(first);
        match fetch_json(agent, &format!("{}{path}", hosts[i]), limit) {
            Ok(v) => {
                at.store(i, Ordering::Relaxed);
                return Ok(v);
            }
            // Limited: the other host is the same Yahoo (paused already).
            Err(Fail::Limited(m)) => return Err(Error::Down(m)),
            Err(Fail::Status(404)) => {
                return Err(Error::Bad(format!("{GONE}. It may have been renamed or delisted.")));
            }
            Err(Fail::Status(c)) if c < 500 => {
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
        Fail::Limited(m) => Error::Down(m),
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
    let (ws, _) = tungstenite::client_tls_with_config(url, tcp, Some(limits), None).map_err(|e| refusal(&e))?;
    handle
        .set_read_timeout(Some(Duration::from_millis(250)))
        .map_err(|_| Error::Offline)?;
    Ok((ws, handle))
}

/// Why a websocket handshake failed: refused for this region (HTTP 451, as
/// Binance's streams answer the United States) is as permanent as the same
/// answer to REST; anything else is a connection to try again.
fn refusal<R: tungstenite::handshake::HandshakeRole>(e: &tungstenite::HandshakeError<R>) -> Error {
    match e {
        tungstenite::HandshakeError::Failure(tungstenite::Error::Http(r)) if r.status().as_u16() == 451 => {
            Error::Blocked
        }
        _ => Error::Offline,
    }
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
    limits::wait(limits::service(url))?;
    get_json_with_in_turn(agent, url, headers)
}

/// `get_json_with` for a request that waited for its turn itself.
pub(crate) fn get_json_with_in_turn(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(&str, &str)],
) -> Result<serde_json::Value> {
    let svc = limits::service(url);
    // These carry the user's keys (some in headers of the service's own
    // naming, which a redirect would pass on): never follow one elsewhere.
    let mut req = agent
        .get(url)
        .config()
        .max_redirects(0)
        .http_status_as_error(false)
        .build();
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    read_json(svc, req.call()).map_err(|f| match f {
        Fail::Status(401 | 403) => Error::Bad(KEY_REFUSED.into()),
        f => fail_error(f),
    })
}

/// Up to `n` bars older than `end`, for APIs that return the newest page
/// ending at a time: `fetch(end_inclusive)` gives bars oldest first.
pub(crate) fn page_back(mut fetch: impl FnMut(i64) -> Result<Vec<Bar>>, end: i64, n: usize) -> Result<Vec<Bar>> {
    let mut out: Vec<Bar> = Vec::new();
    let mut end = end - 1;
    // (No market is older than 1970, and the exchanges refuse a time before
    // it.)
    while out.len() < n && end >= 0 {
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

/// Up to `n` bars older than `end`, as `page_back`, but asking for several
/// pages at once: `fetch(e)` gives the bars up to `e` (inclusive) of a
/// window about `span` ms long, and the windows are laid end to end back
/// from `end`. A window with fewer bars (a quiet market) only leaves more
/// to ask for in the next round; a round whose oldest window is empty has
/// reached the start of the history. No window ends before 1970: the
/// exchanges refuse such a time (issue #145), and one refused page would
/// lose them all. The source's own spacing
/// (`limits`) keeps them to its rate.
pub(crate) fn page_back_at_once(
    fetch: impl Fn(i64) -> Result<Vec<Bar>> + Sync,
    end: i64,
    n: usize,
    span: i64,
    per_page: usize,
) -> Result<Vec<Bar>> {
    // A closed chart's flag goes with each page's thread.
    let cancel = limits::cancel_flag();
    let span = span.max(1);
    let per_page = per_page.max(1);
    let mut out: std::collections::BTreeMap<i64, Bar> = std::collections::BTreeMap::new();
    let mut e = end - 1;
    while out.len() < n && e >= 0 {
        let pages = (n - out.len()).div_ceil(per_page).clamp(1, 32);
        let ends: Vec<i64> = (0..pages as i64)
            .map(|k| e - k * span)
            .take_while(|&e| e >= 0)
            .collect();
        let pages = ends.len();
        let got: Vec<Result<Vec<Bar>>> = std::thread::scope(|sc| {
            let hs: Vec<_> = ends
                .iter()
                .map(|&e| {
                    let (fetch, cancel) = (&fetch, cancel.clone());
                    sc.spawn(move || {
                        if let Some(c) = cancel {
                            limits::set_cancel(c);
                        }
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

/// RFC 3339 / ISO text (any offset, any fraction) → ms.
pub(crate) fn parse_time(s: &str) -> Option<i64> {
    s.parse::<jiff::Timestamp>().ok().map(|t| t.as_millisecond())
}

/// "BTCUSDT" → ("BTC", "USDT"), splitting at a known quote currency of
/// `exchange` (`opentern_core::split_quote`).
pub(crate) fn split_pair<'a>(exchange: &str, t: &'a str) -> Option<(&'a str, &'a str)> {
    opentern_core::split_quote(exchange, t)
}

#[cfg(test)]
mod yahoo_host_tests {
    use super::*;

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

    #[test]
    fn too_many_requests_pauses_the_service_without_asking_again() {
        let agent = agent();
        let busy = serve(429, "", Duration::ZERO);
        let e = get_json(&agent, &format!("{busy}/a")).unwrap_err().to_string();
        assert!(e.starts_with("The data service is limiting requests"), "{e}");
        // Paused: refused at once, nothing sent (the same answer, quickly).
        let t = std::time::Instant::now();
        assert!(get_json(&agent, &format!("{busy}/b")).is_err());
        assert!(t.elapsed() < Duration::from_millis(100));
        assert!(paused(&busy));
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
        assert_eq!(split_pair("BINANCE", "BTCUSDT"), Some(("BTC", "USDT")));
        assert_eq!(split_pair("BINANCE", "ETHBTC"), Some(("ETH", "BTC")));
        assert_eq!(split_pair("BINANCE", "BTCFDUSD"), Some(("BTC", "FDUSD")));
        // Elsewhere there are no BUSD or TUSD pairs: ARB and DOT in dollars.
        assert_eq!(split_pair("COINBASE", "ARBUSD"), Some(("ARB", "USD")));
        assert_eq!(split_pair("KRAKEN", "DOTUSD"), Some(("DOT", "USD")));
        assert_eq!(split_pair("KRAKEN", "BTCCAD"), Some(("BTC", "CAD")));
        assert_eq!(split_pair("HYPERLIQUID", "HYPEUSDT0"), Some(("HYPE", "USDT0")));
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

    /// More bars than fit since 1970 (Binance's 1W at 5,000): no window
    /// ends before it, which the exchanges refuse, and nothing is lost.
    #[test]
    fn pages_never_ask_for_a_time_before_1970() {
        let times: Vec<i64> = (500..1_000).collect();
        let asked = |e: i64| -> Result<Vec<Bar>> {
            if e < 0 {
                return Err(Error::Bad("refused".into()));
            }
            let i = times.partition_point(|&t| t <= e);
            Ok(times[i.saturating_sub(10)..i].iter().map(|&t| bar(t)).collect())
        };
        for n in [400, 1_000, 5_000, 100_000] {
            let got = page_back_at_once(asked, 1_000, n, 10, 10).unwrap();
            assert_eq!(got.len(), n.min(500), "n {n}");
            let got = page_back_at_once(asked, 1_000, n, 400, 10).unwrap();
            assert!(!got.is_empty(), "n {n}");
        }
        // A source with bars from the very start.
        let all = |e: i64| {
            assert!(e >= 0);
            Ok((0..=e)
                .rev()
                .take(10)
                .map(bar)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect())
        };
        assert_eq!(page_back(all, 35, 100).unwrap().len(), 35);
        assert_eq!(page_back_at_once(all, 35, 100, 10, 10).unwrap().len(), 35);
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
        for n in [1, 9, 10, 11, 95, 500, 12_000, 50_000] {
            for end in [20_000, 10_070, 1_005] {
                let want = page_back(count_before, end, n).unwrap();
                let got = page_back_at_once(count_before, end, n, 10, 10).unwrap();
                assert_eq!(got, want, "count pages, n {n}, end {end}");
                let want = page_back(window, end, n).unwrap();
                let got = page_back_at_once(window, end, n, 10, 10).unwrap();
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
}

#[cfg(test)]
mod refusal_tests {
    use super::*;
    use tungstenite::handshake::client::ClientHandshake;

    #[test]
    fn a_stream_refused_for_the_region_is_a_block() {
        type Failed = tungstenite::HandshakeError<ClientHandshake<TcpStream>>;
        let answer = |code: u16| -> Failed {
            let r = tungstenite::http::Response::builder().status(code).body(None).unwrap();
            tungstenite::HandshakeError::Failure(tungstenite::Error::Http(Box::new(r)))
        };
        assert!(matches!(refusal(&answer(451)), Error::Blocked));
        assert!(
            matches!(refusal(&answer(503)), Error::Offline),
            "a busy service is worth asking again"
        );
        let lost: Failed = tungstenite::HandshakeError::Failure(tungstenite::Error::ConnectionClosed);
        assert!(matches!(refusal(&lost), Error::Offline));
    }
}

/// Bybit's two 403s: its country block, and its IP ban.
#[cfg(test)]
mod forbidden_tests {
    use super::*;
    use std::io::{Read, Write};

    /// Answers one request with a 403 and `page`.
    fn forbidden(page: &'static str) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut b = [0u8; 4096];
            let _ = c.read(&mut b);
            let head = format!(
                "HTTP/1.1 403 Forbidden\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                page.len()
            );
            let _ = c.write_all(head.as_bytes());
            let _ = c.write_all(page.as_bytes());
        });
        format!("http://127.0.0.1:{port}/v5/market/kline")
    }

    #[test]
    fn a_country_block_is_no_rate_limit() {
        let agent: ureq::Agent = ureq::Agent::config_builder().build().into();
        let ask = |svc: &limits::Service, url: &str| {
            read_json(svc, agent.get(url).config().http_status_as_error(false).build().call())
        };
        let svc = limits::Service::new("Bybit", 0)
            .first_pause(10 * 60_000)
            .forbidden_is_limit();
        let page = "<HTML><BODY><H1>403 ERROR</H1>The request could not be satisfied. The Amazon \
                    CloudFront distribution is configured to block access from your country.</BODY></HTML>";
        let r = ask(&svc, &forbidden(page));
        assert!(matches!(r, Err(Fail::Status(451))), "the region block");
        assert!(matches!(fail_error(Fail::Status(451)), Error::Blocked));
        assert!(!svc.paused(now_ms()), "nothing waits on it");
        assert!(blocks_the_country("not available in your country/region."));
        assert!(blocks_the_country("service is restricted in your current location"));
        // A page that only mentions one isn't about where the user is.
        assert!(!blocks_the_country("blocked by waf. server region: us-east-1"));
        assert!(!blocks_the_country("select country: <option>france</option>"));
        // Any other 403 is the IP ban: every request waits 10 minutes.
        let r = ask(&svc, &forbidden("access too frequent (edge region: ap-southeast-1)"));
        assert!(matches!(r, Err(Fail::Limited(_))));
        assert!(svc.paused(now_ms() + 9 * 60_000) && !svc.paused(now_ms() + 11 * 60_000));
    }
}
