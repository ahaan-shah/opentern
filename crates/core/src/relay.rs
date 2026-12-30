//! A small proxy on this computer for the agent panel's CLIs (Claude Code,
//! Codex, agy), so they reach the internet the way the app does
//! (`net::route()`: the proxy typed in Settings, or the computer's).
//!
//! Why a relay instead of handing them the proxy itself: the CLIs only
//! speak to HTTP proxies (Claude Code has no SOCKS at all), and the
//! proxy's password would sit in their environment, where every command
//! they run can read it. Here they get `http://opentern:<token>@127.0.0.1:<port>`
//! and the relay speaks whichever kind the real proxy is.
//!
//! Kept small on purpose:
//! - It listens on 127.0.0.1 only: nothing on the network can reach it.
//! - Every request needs the token (random, new for each relay, compared
//!   in constant time); without it, a 407 and nothing is opened.
//! - It only forwards: `CONNECT host:port` tunnels (what HTTPS uses, still
//!   encrypted end to end) and plain `http://` requests. It reads no
//!   traffic past a request's head and keeps no log of it.
//! - At most [`MAX_CONNS`] connections at once.
//! - It runs only while something holds it ([`shared`]); the last holder
//!   gone, it stops taking connections.

use crate::net;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

/// The user name in the relay's address (any would do; the token counts).
const USER: &str = "opentern";
/// Connections open at once, at most.
pub const MAX_CONNS: usize = 128;
/// A request's head, at most.
const HEAD_LIMIT: usize = 16 * 1024;
/// How long a client may take to send its request, and the relay to reach
/// the target.
const WAIT: Duration = Duration::from_secs(15);

/// A running relay; stops when dropped.
pub struct Relay {
    addr: SocketAddr,
    token: String,
    stop: Arc<AtomicBool>,
}

impl Relay {
    /// Starts one on a free port of 127.0.0.1.
    pub fn start() -> std::io::Result<Relay> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        let mut bytes = [0u8; 24];
        getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let login = net::base64(&format!("{USER}:{token}"));
        let stop = Arc::new(AtomicBool::new(false));
        let live = Arc::new(AtomicUsize::new(0));
        let s = stop.clone();
        std::thread::Builder::new().name("proxy-relay".into()).spawn(move || {
            for conn in listener.incoming() {
                if s.load(Ordering::Acquire) {
                    break;
                }
                let Ok(mut conn) = conn else { continue };
                // Only this computer (the address already makes it so).
                if !conn.peer_addr().is_ok_and(|a| a.ip().is_loopback()) {
                    continue;
                }
                if live.fetch_add(1, Ordering::AcqRel) >= MAX_CONNS {
                    live.fetch_sub(1, Ordering::AcqRel);
                    let _ = reply(&mut conn, "503 Service Unavailable", "");
                    continue;
                }
                let (login, live2) = (login.clone(), live.clone());
                let spawned = std::thread::Builder::new()
                    .name("proxy-relay-conn".into())
                    .spawn(move || {
                        let _ = serve(conn, &login);
                        live2.fetch_sub(1, Ordering::AcqRel);
                    });
                if spawned.is_err() {
                    live.fetch_sub(1, Ordering::AcqRel);
                }
            }
        })?;
        Ok(Relay { addr, token, stop })
    }

    /// The address to give a CLI, its token in it.
    pub fn url(&self) -> String {
        format!("http://{USER}:{}@{}", self.token, self.addr)
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wakes the accept loop so it sees the flag and lets the port go.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(500));
    }
}

static SHARED: Mutex<Weak<Relay>> = Mutex::new(Weak::new());

/// The relay the app's CLIs share: the running one, or a new one. It stops
/// once every holder has let it go.
pub fn shared() -> std::io::Result<Arc<Relay>> {
    let mut g = SHARED.lock().map_err(|_| std::io::Error::other("relay lock"))?;
    if let Some(r) = g.upgrade() {
        return Ok(r);
    }
    let r = Arc::new(Relay::start()?);
    *g = Arc::downgrade(&r);
    Ok(r)
}

/// Whether two byte strings match, in time that doesn't depend on where
/// they differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn reply(c: &mut TcpStream, status: &str, extra: &str) -> std::io::Result<()> {
    c.write_all(format!("HTTP/1.1 {status}\r\n{extra}Content-Length: 0\r\nConnection: close\r\n\r\n").as_bytes())
}

/// A request's head, byte by byte so nothing past it is taken.
fn read_head(c: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > HEAD_LIMIT || c.read(&mut b)? == 0 {
            return Err(std::io::Error::other("no request"));
        }
        head.push(b[0]);
    }
    Ok(head)
}

/// `host:port` (`[v6]:port` too), the port given or `default`.
fn host_port(s: &str, default: Option<u16>) -> Option<(String, u16)> {
    let (host, port) = match s.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') || s.starts_with('[') => match p.parse::<u16>() {
            Ok(p) => (h, p),
            // A bare IPv6 address, no port.
            Err(_) => (s, default?),
        },
        _ => (s, default?),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    (!host.is_empty() && port != 0).then(|| (host.to_string(), port))
}

fn serve(mut c: TcpStream, login: &str) -> std::io::Result<()> {
    c.set_read_timeout(Some(WAIT))?;
    c.set_write_timeout(Some(WAIT))?;
    let head = read_head(&mut c)?;
    let text = String::from_utf8_lossy(&head);
    let mut lines = text.split("\r\n").filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or("");
    let headers: Vec<&str> = lines.collect();
    let header = |name: &str| {
        headers.iter().find_map(|l| {
            l.split_once(':')
                .filter(|(k, _)| k.trim().eq_ignore_ascii_case(name))
                .map(|(_, v)| v.trim())
        })
    };
    let allowed = header("proxy-authorization")
        .and_then(|v| v.split_once(' '))
        .is_some_and(|(scheme, creds)| {
            scheme.eq_ignore_ascii_case("basic") && same(creds.trim().as_bytes(), login.as_bytes())
        });
    if !allowed {
        return reply(
            &mut c,
            "407 Proxy Authentication Required",
            "Proxy-Authenticate: Basic realm=\"opentern\"\r\n",
        );
    }
    let mut parts = first.split(' ');
    let (method, target, version) = (
        parts.next().unwrap_or(""),
        parts.next().unwrap_or(""),
        parts.next().unwrap_or("HTTP/1.1"),
    );
    if method.eq_ignore_ascii_case("CONNECT") {
        let Some((host, port)) = host_port(target, None) else {
            return reply(&mut c, "400 Bad Request", "");
        };
        let Ok(up) = net::dial(&host, port, WAIT) else {
            return reply(&mut c, "502 Bad Gateway", "");
        };
        c.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
        return pipe(c, up);
    }
    // A plain `http://` request: sent on as the target's own (path only,
    // the proxy's headers left out), one request per connection.
    let Some(rest) = target
        .get(..7)
        .filter(|s| s.eq_ignore_ascii_case("http://"))
        .map(|_| &target[7..])
    else {
        return reply(&mut c, "400 Bad Request", "");
    };
    let cut = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(cut);
    let authority = authority.rsplit_once('@').map_or(authority, |(_, a)| a);
    let Some((host, port)) = host_port(authority, Some(80)) else {
        return reply(&mut c, "400 Bad Request", "");
    };
    let path = match path {
        "" => "/".to_string(),
        p if p.starts_with('?') => format!("/{p}"),
        p => p.to_string(),
    };
    let Ok(mut up) = net::dial(&host, port, WAIT) else {
        return reply(&mut c, "502 Bad Gateway", "");
    };
    let mut out = format!("{method} {path} {version}\r\n");
    for l in &headers {
        let name = l.split_once(':').map_or("", |(k, _)| k.trim());
        if ["proxy-authorization", "proxy-connection", "connection", "keep-alive"]
            .iter()
            .any(|h| name.eq_ignore_ascii_case(h))
        {
            continue;
        }
        out.push_str(l);
        out.push_str("\r\n");
    }
    out.push_str("Connection: close\r\n\r\n");
    up.write_all(out.as_bytes())?;
    pipe(c, up)
}

/// Copies both ways until either side ends, then closes both.
pub(crate) fn pipe(a: TcpStream, b: TcpStream) -> std::io::Result<()> {
    for s in [&a, &b] {
        s.set_read_timeout(None)?;
        s.set_write_timeout(None)?;
    }
    let (mut a2, mut b2) = (a.try_clone()?, b.try_clone()?);
    let other = std::thread::Builder::new()
        .name("proxy-relay-pipe".into())
        .spawn(move || {
            let _ = std::io::copy(&mut a2, &mut b2);
            let _ = a2.shutdown(Shutdown::Both);
            let _ = b2.shutdown(Shutdown::Both);
        })?;
    let (mut a, mut b) = (a, b);
    let _ = std::io::copy(&mut b, &mut a);
    let _ = a.shutdown(Shutdown::Both);
    let _ = b.shutdown(Shutdown::Both);
    let _ = other.join();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn login(r: &Relay) -> String {
        format!("Basic {}", net::base64(&format!("{USER}:{}", r.token)))
    }

    /// Sends a request head to the relay; the reply's status line and the
    /// open connection.
    fn ask(r: &Relay, head: &str) -> (String, TcpStream) {
        let mut c = TcpStream::connect(r.addr()).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        c.write_all(head.as_bytes()).unwrap();
        let reply = read_head(&mut c).unwrap_or_default();
        let line = String::from_utf8_lossy(&reply).lines().next().unwrap_or("").to_string();
        (line, c)
    }

    /// An echo server on this machine; counts its connections.
    fn echo() -> (u16, Arc<AtomicUsize>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                n2.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let mut c = c;
                    let mut buf = [0u8; 64];
                    while let Ok(k) = c.read(&mut buf) {
                        if k == 0 || c.write_all(&buf[..k]).is_err() {
                            break;
                        }
                    }
                });
            }
        });
        (port, n)
    }

    #[test]
    fn only_this_computer_can_reach_it() {
        let r = Relay::start().unwrap();
        assert!(r.addr().ip().is_loopback());
        let lan: Vec<_> = if_addrs::get_if_addrs()
            .unwrap_or_default()
            .into_iter()
            .map(|i| i.ip())
            .filter(|ip| !ip.is_loopback())
            .collect();
        for ip in lan {
            let tried = TcpStream::connect_timeout(&SocketAddr::new(ip, r.addr().port()), Duration::from_millis(500));
            assert!(tried.is_err(), "reachable on {ip}");
        }
    }

    #[test]
    fn a_wrong_or_missing_password_is_refused() {
        let r = Relay::start().unwrap();
        let (port, seen) = echo();
        let target = format!("127.0.0.1:{port}");
        let (line, _) = ask(&r, &format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n"));
        assert!(line.contains("407"), "{line}");
        let wrong = format!("Basic {}", net::base64(&format!("{USER}:{}", "0".repeat(48))));
        let (line, _) = ask(
            &r,
            &format!("CONNECT {target} HTTP/1.1\r\nProxy-Authorization: {wrong}\r\n\r\n"),
        );
        assert!(line.contains("407"), "{line}");
        let (line, _) = ask(
            &r,
            &format!(
                "GET http://{target}/ HTTP/1.1\r\nProxy-Authorization: Bearer {}\r\n\r\n",
                r.token
            ),
        );
        assert!(line.contains("407"), "{line}");
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(seen.load(Ordering::SeqCst), 0, "nothing was opened");
    }

    #[test]
    fn tunnels_and_plain_requests_reach_their_target() {
        let r = Relay::start().unwrap();
        let (port, _) = echo();
        let (line, mut c) = ask(
            &r,
            &format!(
                "CONNECT 127.0.0.1:{port} HTTP/1.1\r\nproxy-authorization: {}\r\n\r\n",
                login(&r)
            ),
        );
        assert!(line.contains("200"), "{line}");
        c.write_all(b"ping").unwrap();
        let mut back = [0u8; 4];
        c.read_exact(&mut back).unwrap();
        assert_eq!(&back, b"ping");

        // A plain request arrives as the server's own: path only, no proxy
        // login, one request per connection.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let web = l.local_addr().unwrap().port();
        let got = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let head = read_head(&mut s).unwrap();
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").unwrap();
            String::from_utf8_lossy(&head).to_string()
        });
        let (line, mut c) = ask(
            &r,
            &format!(
                "GET http://127.0.0.1:{web}/x?y=1 HTTP/1.1\r\nHost: 127.0.0.1:{web}\r\nProxy-Authorization: {}\r\nProxy-Connection: keep-alive\r\n\r\n",
                login(&r)
            ),
        );
        assert!(line.contains("200 OK"), "{line}");
        let mut body = String::new();
        let _ = c.read_to_string(&mut body);
        assert_eq!(body, "ok");
        let head = got.join().unwrap();
        assert!(head.starts_with("GET /x?y=1 HTTP/1.1\r\n"), "{head}");
        assert!(!head.to_ascii_lowercase().contains("proxy-"), "{head}");
        assert!(head.contains("Connection: close"), "{head}");
    }

    /// A SOCKS5 proxy that records where it was asked to go, then echoes.
    fn socks() -> (u16, Arc<Mutex<String>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let asked = Arc::new(Mutex::new(String::new()));
        let a = asked.clone();
        std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut hello = [0u8; 3];
            c.read_exact(&mut hello).unwrap();
            c.write_all(&[5, 0]).unwrap();
            let mut h = [0u8; 5];
            c.read_exact(&mut h).unwrap();
            let mut name = vec![0u8; h[4] as usize + 2];
            c.read_exact(&mut name).unwrap();
            let n = name.len();
            let port = u16::from_be_bytes([name[n - 2], name[n - 1]]);
            *a.lock().unwrap() = format!("{}:{port}", String::from_utf8_lossy(&name[..n - 2]));
            c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
            let mut buf = [0u8; 4];
            c.read_exact(&mut buf).unwrap();
            c.write_all(&buf).unwrap();
        });
        (port, asked)
    }

    #[test]
    fn an_http_client_gets_through_a_socks_proxy() {
        let _typing = net::TYPING.lock().unwrap_or_else(|e| e.into_inner());
        let (port, asked) = socks();
        net::set_typed(Some(&format!("socks5://127.0.0.1:{port}")));
        let r = Relay::start().unwrap();
        let (line, mut c) = ask(
            &r,
            &format!(
                "CONNECT example.com:443 HTTP/1.1\r\nProxy-Authorization: {}\r\n\r\n",
                login(&r)
            ),
        );
        net::set_typed(None);
        assert!(line.contains("200"), "{line}");
        assert_eq!(*asked.lock().unwrap(), "example.com:443");
        c.write_all(b"pong").unwrap();
        let mut back = [0u8; 4];
        c.read_exact(&mut back).unwrap();
        assert_eq!(&back, b"pong");
    }

    #[test]
    fn it_stops_once_no_one_holds_it() {
        let a = shared().unwrap();
        let b = shared().unwrap();
        assert_eq!(a.addr(), b.addr(), "one relay for everyone");
        let addr = a.addr();
        drop(a);
        assert!(TcpStream::connect(addr).is_ok(), "still held");
        drop(b);
        let gone = (0..40).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            TcpStream::connect(addr).is_err()
        });
        assert!(gone, "the port is let go");
    }

    #[test]
    fn addresses_read_with_and_without_ports() {
        assert_eq!(host_port("a.com:443", None), Some(("a.com".into(), 443)));
        assert_eq!(host_port("[::1]:8080", None), Some(("::1".into(), 8080)));
        assert_eq!(host_port("a.com", Some(80)), Some(("a.com".into(), 80)));
        assert_eq!(host_port("a.com", None), None);
        assert_eq!(host_port("a.com:0", None), None);
    }
}
