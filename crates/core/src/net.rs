//! Outside connections through a proxy, when there is one.
//!
//! - A proxy typed in Settings → Data providers is always used. One that
//!   doesn't answer is an error, not a quiet switch to a direct connection:
//!   whoever set it may rely on it to keep their traffic private.
//! - Otherwise the computer's own proxy (the environment's `ALL_PROXY`,
//!   `HTTPS_PROXY` or `HTTP_PROXY`; macOS's, GNOME's or Windows' settings)
//!   is used while it answers, and connections go direct once two probes in
//!   a row fail: one is a proxy restarting, not an outage.
//! - Nothing set: direct, as before.
//!
//! [`route`] never waits for a probe; the last verdict stands until a fresh
//! one replaces it, and reaching the proxy for a tunnel (or not) counts as
//! one. A proxy that refuses one site is still up.
//!
//! Connections to this machine never go through a proxy. `http://` and
//! `socks5://` proxies (`socks5h://` too); the proxy looks up host names,
//! as networks that block a site often answer its name falsely.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant};

static TYPED: RwLock<Option<String>> = RwLock::new(None);

/// Sets (or clears) the proxy typed in Settings.
pub fn set_typed(url: Option<&str>) {
    let url = url.map(str::trim).filter(|u| !u.is_empty()).map(normalize);
    if let Ok(mut t) = TYPED.write() {
        *t = url;
    }
}

/// The proxy typed in Settings.
pub fn typed() -> Option<String> {
    TYPED.read().ok().and_then(|t| t.clone())
}

/// `host:port` alone means an HTTP proxy.
pub fn normalize(url: &str) -> String {
    let url = url.trim();
    if url.contains("://") {
        url.to_string()
    } else {
        format!("http://{url}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Http,
    Socks5,
}

/// A proxy's address and login.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub kind: Kind,
    pub host: String,
    pub port: u16,
    pub login: Option<(String, String)>,
}

/// Reads `http://[user:pass@]host:port` or `socks5[h]://…`; None for
/// anything else (an `https://` proxy, a missing port).
pub fn parse(url: &str) -> Option<Spec> {
    let url = normalize(url);
    let (scheme, rest) = url.split_once("://")?;
    let kind = match scheme.to_ascii_lowercase().as_str() {
        "http" => Kind::Http,
        "socks5" | "socks5h" => Kind::Socks5,
        _ => return None,
    };
    let rest = rest.trim_end_matches('/');
    let (login, addr) = match rest.rsplit_once('@') {
        Some((l, a)) => {
            let (u, p) = l.split_once(':').unwrap_or((l, ""));
            (Some((decode(u), decode(p))), a)
        }
        None => (None, rest),
    };
    let (host, port) = addr.rsplit_once(':')?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let port: u16 = port.parse().ok()?;
    if host.is_empty() || port == 0 {
        return None;
    }
    Some(Spec {
        kind,
        host: host.to_string(),
        port,
        login,
    })
}

/// A proxy address without its password, and the password (kept in the
/// keychain, the rest in settings).
pub fn split_password(url: &str) -> (String, Option<String>) {
    let url = normalize(url);
    let Some((scheme, rest)) = url.split_once("://") else {
        return (url, None);
    };
    match rest.rsplit_once('@') {
        Some((login, addr)) => match login.split_once(':') {
            Some((u, p)) if !p.is_empty() => (format!("{scheme}://{u}@{addr}"), Some(p.to_string())),
            _ => (url.clone(), None),
        },
        None => (url.clone(), None),
    }
}

/// Puts a kept password back into an address with a user name.
pub fn join_password(url: &str, password: &str) -> String {
    let url = normalize(url);
    match url.split_once("://") {
        Some((scheme, rest)) => match rest.rsplit_once('@') {
            Some((user, addr)) if !user.contains(':') => format!("{scheme}://{user}:{password}@{addr}"),
            _ => url.clone(),
        },
        None => url,
    }
}

/// `%40` and the like in a login.
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Where a connection goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Direct,
    Proxy(Spec),
}

/// The route for outside connections right now.
///
/// Never waits: the last verdict about the computer's proxy stands while a
/// stale one is asked again in the background (blocking here used to stall a
/// stream for 1.5 s, and a single failed probe blanked every source for 30 s).
pub fn route() -> Route {
    if let Some(u) = typed() {
        // Typed but unreadable: Settings refuses those, so this is an old
        // save; going direct would ignore it silently, so go nowhere.
        return parse(&u).map_or(Route::Proxy(unusable()), Route::Proxy);
    }
    match system().and_then(|u| parse(&u)) {
        Some(s) if current(&s) => Route::Proxy(s),
        _ => Route::Direct,
    }
}

/// A proxy no connection gets through.
fn unusable() -> Spec {
    Spec {
        kind: Kind::Http,
        host: "0.0.0.0".into(),
        port: 9,
        login: None,
    }
}

/// The proxy for a ureq agent (None: direct, which also stops ureq from
/// using an environment proxy that doesn't answer). Connections to this
/// machine skip it.
pub fn ureq_proxy() -> Option<ureq::Proxy> {
    match route() {
        // One that can't be built mustn't turn into a direct connection.
        Route::Proxy(s) => for_ureq(&s).or_else(|| for_ureq(&unusable())),
        Route::Direct => None,
    }
}

fn for_ureq(s: &Spec) -> Option<ureq::Proxy> {
    let host = if s.host.contains(':') {
        format!("[{}]", s.host)
    } else {
        s.host.clone()
    };
    let mut b = ureq::Proxy::builder(match s.kind {
        Kind::Http => ureq::ProxyProtocol::Http,
        Kind::Socks5 => ureq::ProxyProtocol::Socks5h,
    })
    .host(&host)
    .port(s.port)
    .no_proxy("localhost,127.0.0.1,::1")
    .resolve_target(false);
    if let Some((u, p)) = &s.login {
        b = b.username(u).password(p);
    }
    b.build().ok()
}

/// An agent builder with the proxy set: every outside agent starts here.
pub fn agent_builder() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    ureq::Agent::config_builder().proxy(ureq_proxy())
}

/// A plain agent with the proxy (for one-off requests).
pub fn agent() -> ureq::Agent {
    agent_builder().build().into()
}

/// An agent kept for longer than one job: built again when the route
/// changes, so a proxy set meanwhile isn't gone around.
pub struct Kept {
    build: fn() -> ureq::Agent,
    now: Mutex<Option<(Route, ureq::Agent)>>,
}

impl Kept {
    pub const fn new(build: fn() -> ureq::Agent) -> Kept {
        Kept {
            build,
            now: Mutex::new(None),
        }
    }

    pub fn get(&self) -> ureq::Agent {
        let route = route();
        let mut now = self.now.lock().unwrap_or_else(|e| e.into_inner());
        match &*now {
            Some((r, a)) if *r == route => a.clone(),
            _ => {
                let a = (self.build)();
                *now = Some((route, a.clone()));
                a
            }
        }
    }
}

/// For a library that only connects by itself (email's): a port on this
/// machine that leads to `host:port` the way [`dial`] goes, for the one
/// connection made to it within `timeout`.
pub fn forward(host: &str, port: u16, timeout: Duration) -> std::io::Result<u16> {
    let up = dial(host, port, timeout)?;
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    let at = listener.local_addr()?.port();
    listener.set_nonblocking(true)?;
    std::thread::Builder::new()
        .name("proxy-forward".into())
        .spawn(move || {
            let end = Instant::now() + timeout;
            while Instant::now() < end {
                if let Ok((c, _)) = listener.accept() {
                    drop(listener);
                    if c.set_nonblocking(false).is_ok() {
                        let _ = crate::relay::pipe(c, up);
                    }
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        })?;
    Ok(at)
}

/// A TCP connection to `host:port`, through the proxy when there is one
/// (a tunnel the caller then speaks TLS over).
pub fn dial(host: &str, port: u16, timeout: Duration) -> std::io::Result<TcpStream> {
    let local = matches!(host.to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "::1");
    match route() {
        Route::Proxy(s) if !local => tunnel(&s, host, port, timeout),
        _ => connect(host, port, timeout),
    }
}

/// A connection through the proxy, tunneled and ready for the caller's TLS.
///
/// Reaching the proxy, or not, counts as a probe. A proxy that answers but
/// won't open this one site (a school's or an office's that blocks it) is
/// still working: it isn't marked down, or everything would go around it.
fn tunnel(s: &Spec, host: &str, port: u16, timeout: Duration) -> std::io::Result<TcpStream> {
    let started = Instant::now();
    let reached = connect(&s.host, s.port, timeout);
    note(s, reached.is_ok(), started);
    let mut tcp = reached?;
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(timeout))?;
    match s.kind {
        Kind::Http => http_connect(&mut tcp, s, host, port)?,
        Kind::Socks5 => socks5_connect(&mut tcp, s, host, port)?,
    }
    tcp.set_read_timeout(None)?;
    tcp.set_write_timeout(None)?;
    Ok(tcp)
}

fn connect(host: &str, port: u16, timeout: Duration) -> std::io::Result<TcpStream> {
    let mut last = std::io::Error::new(std::io::ErrorKind::NotFound, "no address");
    for a in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&a, timeout) {
            Ok(s) => return Ok(s),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn refused(what: &str) -> std::io::Error {
    std::io::Error::other(format!("the proxy refused the connection ({what})"))
}

/// An HTTP proxy's tunnel: `CONNECT host:port`, then a 200.
fn http_connect(tcp: &mut TcpStream, s: &Spec, host: &str, port: u16) -> std::io::Result<()> {
    let target = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut req = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some((u, p)) = &s.login {
        req.push_str(&format!(
            "Proxy-Authorization: Basic {}\r\n",
            base64(&format!("{u}:{p}"))
        ));
    }
    req.push_str("\r\n");
    tcp.write_all(req.as_bytes())?;
    // The reply's head, byte by byte so nothing past it is taken.
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 8192 || tcp.read(&mut b)? == 0 {
            return Err(refused("no reply"));
        }
        head.push(b[0]);
    }
    let line = String::from_utf8_lossy(&head);
    let code = line.split_whitespace().nth(1).unwrap_or("");
    if code == "200" { Ok(()) } else { Err(refused(code)) }
}

/// A SOCKS5 proxy's tunnel (RFC 1928), the host name sent for the proxy to
/// look up; a login by RFC 1929.
fn socks5_connect(tcp: &mut TcpStream, s: &Spec, host: &str, port: u16) -> std::io::Result<()> {
    let methods: &[u8] = if s.login.is_some() { &[0, 2] } else { &[0] };
    let mut hello = vec![5, methods.len() as u8];
    hello.extend_from_slice(methods);
    tcp.write_all(&hello)?;
    let mut r = [0u8; 2];
    tcp.read_exact(&mut r)?;
    match (r[0], r[1], &s.login) {
        (5, 0, _) => {}
        (5, 2, Some((u, p))) => {
            if u.len() > 255 || p.len() > 255 {
                return Err(refused("login too long"));
            }
            let mut auth = vec![1, u.len() as u8];
            auth.extend_from_slice(u.as_bytes());
            auth.push(p.len() as u8);
            auth.extend_from_slice(p.as_bytes());
            tcp.write_all(&auth)?;
            tcp.read_exact(&mut r)?;
            if r[1] != 0 {
                return Err(refused("wrong login"));
            }
        }
        _ => return Err(refused("no usable sign-in")),
    }
    if host.len() > 255 {
        return Err(refused("host name too long"));
    }
    let mut req = vec![5, 1, 0, 3, host.len() as u8];
    req.extend_from_slice(host.as_bytes());
    req.extend_from_slice(&port.to_be_bytes());
    tcp.write_all(&req)?;
    let mut rep = [0u8; 4];
    tcp.read_exact(&mut rep)?;
    if rep[1] != 0 {
        return Err(refused(&format!("code {}", rep[1])));
    }
    // The bound address, read and dropped.
    let skip = match rep[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut n = [0u8; 1];
            tcp.read_exact(&mut n)?;
            n[0] as usize
        }
        _ => return Err(refused("bad reply")),
    };
    let mut rest = vec![0u8; skip + 2];
    tcp.read_exact(&mut rest)?;
    Ok(())
}

pub(crate) fn base64(s: &str) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let b = s.as_bytes();
    let mut out = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            if k <= c.len() {
                out.push(T[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// What's known about one proxy: probes in a row that failed, and when it was
/// last judged.
struct Health {
    host: String,
    port: u16,
    fails: u8,
    at: Instant,
}

static SEEN: Mutex<Vec<Health>> = Mutex::new(Vec::new());

/// A verdict older than this is dropped.
const KEEP: Duration = Duration::from_secs(600);

/// Failed probes in a row that make a proxy down: one is a proxy restarting
/// or a busy port, no reason to send traffic around it.
const DOWN_AFTER: u8 = 2;

/// Whether a proxy with this many failures in a row is taken to work.
fn up(fails: u8) -> bool {
    fails < DOWN_AFTER
}

/// The table of verdicts; a panic elsewhere while it was held doesn't lose
/// it (a poisoned lock used to read as "never asked": up).
fn seen() -> std::sync::MutexGuard<'static, Vec<Health>> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// How long a verdict stands: a proxy that just failed is asked again in 3 s,
/// one that works every 30 s.
fn ttl(fails: u8) -> Duration {
    Duration::from_secs(if fails == 0 { 30 } else { 3 })
}

/// The last verdict about `s`: probes in a row that failed, and when.
fn known(s: &Spec) -> Option<(u8, Instant)> {
    seen()
        .iter()
        .find(|h| h.host == s.host && h.port == s.port)
        .map(|h| (h.fails, h.at))
}

/// Records whether a probe, or a tunnel on its way, reached the proxy.
fn note(s: &Spec, ok: bool, started: Instant) {
    let mut g = seen();
    g.retain(|h| h.at.elapsed() < KEEP);
    match g.iter_mut().find(|h| h.host == s.host && h.port == s.port) {
        Some(h) => {
            // Connections that were already on their way when the last miss
            // was noted (a burst of requests while the proxy restarts) are
            // that same miss, not one each: else the burst alone makes it
            // down.
            let same_miss = !ok && h.fails > 0 && started < h.at;
            h.at = Instant::now();
            if ok {
                h.fails = 0;
            } else if !same_miss {
                h.fails = h.fails.saturating_add(1);
            }
        }
        None => g.push(Health {
            host: s.host.clone(),
            port: s.port,
            fails: u8::from(!ok),
            at: Instant::now(),
        }),
    }
}

/// A verdict stale enough to ask about again.
fn stale(s: &Spec) -> bool {
    !known(s).is_some_and(|(fails, at)| at.elapsed() < ttl(fails))
}

/// Asks the proxy in the background, one probe at a time.
fn ask(s: &Spec) {
    static ASKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if ASKING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let s = s.clone();
    let spawned = std::thread::Builder::new().name("proxy-check".into()).spawn(move || {
        probe(&s);
        ASKING.store(false, std::sync::atomic::Ordering::Release);
    });
    if spawned.is_err() {
        ASKING.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// Whether the proxy is taken to work right now, a stale verdict asked again
/// in the background; never waits (an unasked proxy gets the benefit of the
/// doubt).
fn current(s: &Spec) -> bool {
    if stale(s) {
        ask(s);
    }
    known(s).is_none_or(|(fails, _)| up(fails))
}

/// Whether the proxy takes a connection, recording the answer; blocks for the
/// asking: background threads and `check`, not the UI thread.
fn probe(s: &Spec) -> bool {
    let started = Instant::now();
    let ok = connect(&s.host, s.port, Duration::from_millis(1500)).is_ok();
    note(s, ok, started);
    ok
}

/// Whether the proxy at `url` is taken to work (None: not an address); asked
/// now, blocking for the asking: not for the UI thread.
pub fn check(url: &str) -> Option<bool> {
    let s = parse(url)?;
    probe(&s);
    Some(known(&s).is_none_or(|(fails, _)| up(fails)))
}

/// For the UI: what's known about a proxy without waiting (None: not yet);
/// a stale answer is asked again in the background.
pub fn answering_now(url: &str) -> Option<bool> {
    let s = parse(url)?;
    if stale(&s) {
        ask(&s);
    }
    known(&s).map(|(fails, _)| up(fails))
}

static SYSTEM: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);

/// The computer's own proxy, looked up at most every five minutes (runs
/// the system's settings tools: not for the UI thread).
pub fn system() -> Option<String> {
    if let Ok(g) = SYSTEM.lock()
        && let Some((at, v)) = g.as_ref()
        && at.elapsed() < Duration::from_secs(300)
    {
        return v.clone();
    }
    let v = from_env().or_else(from_os);
    if let Ok(mut g) = SYSTEM.lock() {
        *g = Some((Instant::now(), v.clone()));
    }
    v
}

/// For the UI: the computer's proxy as last looked up, looked up again in
/// the background when stale.
pub fn system_now() -> Option<String> {
    let known = SYSTEM.lock().ok().and_then(|g| g.clone());
    if !known
        .as_ref()
        .is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(300))
    {
        static ASKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !ASKING.swap(true, std::sync::atomic::Ordering::AcqRel) {
            let _ = std::thread::Builder::new().name("proxy-system".into()).spawn(|| {
                // Always looks again (the cache is what's stale).
                let v = from_env().or_else(from_os);
                if let Ok(mut g) = SYSTEM.lock() {
                    *g = Some((Instant::now(), v));
                }
                ASKING.store(false, std::sync::atomic::Ordering::Release);
            });
        }
    }
    known.and_then(|(_, v)| v)
}

fn from_env() -> Option<String> {
    [
        "ALL_PROXY",
        "all_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
    ]
    .iter()
    .filter_map(|k| std::env::var(k).ok())
    .map(|v| v.trim().to_string())
    .find(|v| !v.is_empty() && parse(v).is_some())
}

/// Runs a settings tool and gives back what it printed.
#[cfg(not(target_os = "windows"))]
fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(cmd).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(target_os = "macos")]
fn from_os() -> Option<String> {
    // `scutil --proxy`: "HTTPSEnable : 1", "HTTPSProxy : 127.0.0.1", …
    let text = run("scutil", &["--proxy"])?;
    let get = |k: &str| {
        text.lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(a, _)| a.trim() == k)
            .map(|(_, b)| b.trim().to_string())
    };
    for (on, host, port, scheme) in [
        ("HTTPSEnable", "HTTPSProxy", "HTTPSPort", "http"),
        ("SOCKSEnable", "SOCKSProxy", "SOCKSPort", "socks5"),
        ("HTTPEnable", "HTTPProxy", "HTTPPort", "http"),
    ] {
        if get(on).as_deref() == Some("1")
            && let (Some(h), Some(p)) = (get(host), get(port))
        {
            return Some(format!("{scheme}://{h}:{p}"));
        }
    }
    None
}

#[cfg(all(unix, not(target_os = "macos")))]
fn from_os() -> Option<String> {
    // GNOME (and desktops that share its settings): manual mode only.
    let g = |key: &str| {
        run("gsettings", &["get", "org.gnome.system.proxy", key]).map(|s| s.trim().trim_matches('\'').to_string())
    };
    if g("mode")? != "manual" {
        return None;
    }
    for (schema, scheme) in [("https", "http"), ("socks", "socks5"), ("http", "http")] {
        let path = format!("org.gnome.system.proxy.{schema}");
        let host = run("gsettings", &["get", &path, "host"]).map(|s| s.trim().trim_matches('\'').to_string());
        let port = run("gsettings", &["get", &path, "port"]).and_then(|s| s.trim().parse::<u16>().ok());
        if let (Some(h), Some(p)) = (host, port)
            && !h.is_empty()
            && p > 0
        {
            return Some(format!("{scheme}://{h}:{p}"));
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn from_os() -> Option<String> {
    use std::os::windows::process::CommandExt;
    // No console window flashing up.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";
    let query = |v: &str| {
        std::process::Command::new("reg")
            .args(["query", key, "/v", v])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let value = |text: String| {
        text.lines()
            .find_map(|l| l.split_whitespace().nth(2).map(str::to_string))
    };
    if value(query("ProxyEnable")?)? != "0x1" {
        return None;
    }
    // "host:port", or "http=host:port;https=…;socks=…".
    let server = value(query("ProxyServer")?)?;
    if !server.contains('=') {
        return Some(format!("http://{server}"));
    }
    let parts: Vec<(&str, &str)> = server.split(';').filter_map(|p| p.split_once('=')).collect();
    for (want, scheme) in [("https", "http"), ("socks", "socks5"), ("http", "http")] {
        if let Some((_, a)) = parts.iter().find(|(k, _)| k.eq_ignore_ascii_case(want)) {
            return Some(format!("{scheme}://{a}"));
        }
    }
    None
}

/// Held by tests that set the typed proxy: there's one for the process.
#[cfg(test)]
pub(crate) static TYPING: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever is typed, a request never gets an agent without a proxy.
    #[test]
    fn a_typed_proxy_is_never_dropped() {
        let _typing = TYPING.lock().unwrap_or_else(|e| e.into_inner());
        for (typed, host) in [
            ("http://proxy.example:8080", "proxy.example"),
            ("socks5://[::1]:1080", "[::1]"),
            ("socks5://me:p%40ss@10.0.0.1:1080", "10.0.0.1"),
            // Can't be built, or read: nowhere.
            ("http://not a host:8080", "0.0.0.0"),
            ("https://proxy.example:443", "0.0.0.0"),
        ] {
            set_typed(Some(typed));
            let p = ureq_proxy();
            set_typed(None);
            assert_eq!(p.expect(typed).host(), host, "{typed}");
        }
    }

    /// An agent that's kept follows a proxy set after it was made.
    #[test]
    fn a_kept_agent_follows_the_proxy() {
        static KEPT: Kept = Kept::new(agent);
        let _typing = TYPING.lock().unwrap_or_else(|e| e.into_inner());
        let host = || KEPT.get().config().proxy().map(|p| p.host().to_string());
        for typed in ["one.example", "two.example"] {
            set_typed(Some(&format!("http://{typed}:8080")));
            let got = host();
            set_typed(None);
            assert_eq!(got.as_deref(), Some(typed));
        }
    }
    use std::net::TcpListener;

    #[test]
    fn proxy_addresses_read_as_people_write_them() {
        let s = parse("127.0.0.1:7890").unwrap();
        assert_eq!((s.kind, s.host.as_str(), s.port), (Kind::Http, "127.0.0.1", 7890));
        let s = parse("socks5h://me:p%40ss@proxy.example:1080/").unwrap();
        assert_eq!(s.kind, Kind::Socks5);
        assert_eq!(s.login, Some(("me".into(), "p@ss".into())));
        assert_eq!((s.host.as_str(), s.port), ("proxy.example", 1080));
        assert!(parse("https://proxy:443").is_none());
        assert!(parse("socks5://proxy").is_none());
    }

    #[test]
    fn a_password_is_kept_apart() {
        let (u, p) = split_password("socks5://me:secret@127.0.0.1:7890");
        assert_eq!(u, "socks5://me@127.0.0.1:7890");
        assert_eq!(p.as_deref(), Some("secret"));
        assert_eq!(join_password(&u, "secret"), "socks5://me:secret@127.0.0.1:7890");
        assert_eq!(split_password("127.0.0.1:7890"), ("http://127.0.0.1:7890".into(), None));
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64("me:pass"), "bWU6cGFzcw==");
        assert_eq!(base64("ab"), "YWI=");
        assert_eq!(base64("abc"), "YWJj");
    }

    /// A tiny proxy on this machine: answers one tunnel request, then
    /// echoes. Returns its port.
    fn fake(socks: bool) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            if socks {
                let mut b = [0u8; 3];
                c.read_exact(&mut b).unwrap();
                c.write_all(&[5, 0]).unwrap();
                let mut h = [0u8; 5];
                c.read_exact(&mut h).unwrap();
                let mut name = vec![0u8; h[4] as usize + 2];
                c.read_exact(&mut name).unwrap();
                assert_eq!(&name[..name.len() - 2], b"example.com");
                c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
            } else {
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    c.read_exact(&mut b).unwrap();
                    head.push(b[0]);
                }
                assert!(String::from_utf8_lossy(&head).starts_with("CONNECT example.com:443 "));
                c.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").unwrap();
            }
            let mut buf = [0u8; 4];
            c.read_exact(&mut buf).unwrap();
            c.write_all(&buf).unwrap();
        });
        port
    }

    #[test]
    fn tunnels_go_through_http_and_socks_proxies() {
        for socks in [false, true] {
            let port = fake(socks);
            let s = Spec {
                kind: if socks { Kind::Socks5 } else { Kind::Http },
                host: "127.0.0.1".into(),
                port,
                login: None,
            };
            let mut t = connect("127.0.0.1", port, Duration::from_secs(2)).unwrap();
            if socks {
                socks5_connect(&mut t, &s, "example.com", 443).unwrap();
            } else {
                http_connect(&mut t, &s, "example.com", 443).unwrap();
            }
            t.write_all(b"ping").unwrap();
            let mut back = [0u8; 4];
            t.read_exact(&mut back).unwrap();
            assert_eq!(&back, b"ping");
        }
    }

    #[test]
    fn a_proxy_that_does_not_answer_is_noticed() {
        // A port nothing listens on.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        let s = Spec {
            kind: Kind::Http,
            host: "127.0.0.1".into(),
            port,
            login: None,
        };
        assert!(!probe(&s), "the first failure is a blip");
        assert!(current(&s), "one failed probe keeps the route");
        assert!(!probe(&s));
        assert!(!current(&s), "two in a row: down");
        note(&s, true, Instant::now());
        assert!(current(&s), "a tunnel got through: back");
    }

    /// Connections that fail together, as when the proxy restarts under a
    /// burst of requests, are one miss: the proxy isn't down from that alone.
    #[test]
    fn failures_at_once_are_one_miss() {
        let s = Spec {
            kind: Kind::Http,
            host: "127.0.0.1".into(),
            port: 1,
            login: None,
        };
        let started = Instant::now();
        for _ in 0..4 {
            note(&s, false, started);
        }
        assert_eq!(known(&s).map(|k| k.0), Some(1));
        assert!(known(&s).is_some_and(|k| up(k.0)), "one miss keeps the route");
        note(&s, false, Instant::now());
        assert!(!known(&s).is_some_and(|k| up(k.0)), "a later miss: down");
    }

    /// A proxy that won't open one site (an office's that blocks it) still
    /// answers: it isn't marked down, so traffic doesn't go around it.
    #[test]
    fn a_proxy_that_refuses_a_site_stays_up() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut buf = [0u8; 1024];
                let _ = c.read(&mut buf);
                let _ = c.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
            }
        });
        let s = Spec {
            kind: Kind::Http,
            host: "127.0.0.1".into(),
            port,
            login: None,
        };
        for _ in 0..3 {
            assert!(tunnel(&s, "example.com", 443, Duration::from_secs(2)).is_err());
        }
        assert_eq!(known(&s).map(|k| k.0), Some(0), "reached every time");
        assert!(current(&s));
    }
}
