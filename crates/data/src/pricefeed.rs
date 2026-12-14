//! Watchlist prices from the crypto exchanges' own streams (issue #76).
//! Each exchange gets one connection (another only past what one may
//! carry), and the pairs on it change by subscribe and unsubscribe
//! messages: a new symbol costs one message and one request (its previous
//! close), and every other pair carries on untouched. Before, each change
//! of list (a coin switched on the chart counts) reconnected every pair
//! and asked each for its bars again, and Bybit blocked a user who
//! switched coins a few times.
//!
//! No pair is left on an old price: one the stream hasn't moved for
//! `STALE` (a quiet market, or a subscription the exchange dropped) is
//! asked for over REST, and so is every pair while the connection is down.

use crate::provider::{self, Result, Socket, num};
use crossbeam_channel::{Receiver, Sender, TryRecvError, unbounded};
use opentern_core::Symbol;
use std::collections::{HashMap, HashSet};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const DAY: i64 = 86_400_000;
/// A pair the stream hasn't moved for this long is asked for over REST.
const STALE: Duration = Duration::from_secs(120);
/// A pair still without its previous close is asked again after this.
const RETRY: Duration = Duration::from_secs(30);
/// The least time between two prices sent for one pair (Coinbase sends
/// every trade).
const SEND_GAP: Duration = Duration::from_millis(250);
/// How often the book is looked over (due requests, prices to send).
const TEND: Duration = Duration::from_millis(50);
/// Longest wait before the next connection. A stream that carried prices
/// for `STEADY` resets the wait: a shaky proxy used to push this to half a
/// minute.
const BACKOFF_MAX: Duration = Duration::from_secs(10);
/// How long a connection has to carry prices to count as working: one that
/// drops right after its first price would otherwise reconnect every second.
const STEADY: Duration = Duration::from_secs(10);
/// Binance spot's stream gives the day's open, its previous-close stand-in:
/// REST is asked only if the stream says nothing for this long.
const GRACE: Duration = Duration::from_secs(5);

/// One price from a stream: the pair (the exchange's name for it), the
/// daily bar's start or the trade's time, and the price.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Tick {
    pub key: String,
    pub time: i64,
    pub close: f64,
    /// The day's open, when the message has it.
    pub open: Option<f64>,
    /// A trade (its time is the trade's), not a daily bar.
    pub trade: bool,
}

/// A pair's daily bars over REST: today's start, open and close, and the
/// day before's close.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Snapshot {
    pub day: i64,
    pub open: f64,
    pub close: f64,
    pub prev: f64,
}

/// Channel numbers an exchange gives its subscriptions (Bitfinex), and
/// the pair each carries.
pub(crate) type Chans = HashMap<i64, String>;

/// One exchange's protocol for many pairs' live daily prices on one
/// connection.
pub(crate) trait Feed: Send + Sync {
    /// For thread names.
    fn name(&self) -> &'static str;
    /// Its REST API: while that's paused (`limits`), no reconnects either.
    fn rest(&self) -> &'static str;
    fn connect(&self) -> Result<(Socket, TcpStream)>;
    /// The pair's name in messages.
    fn key(&self, sym: &Symbol) -> String;
    fn subscribe(&self, keys: &[String]) -> Vec<String>;
    fn unsubscribe(&self, keys: &[String], chans: &Chans) -> Vec<String>;
    fn parse(&self, v: &serde_json::Value, chans: &mut Chans) -> Vec<Tick>;
    /// A keep-alive message and how often.
    fn ping(&self) -> Option<(&'static str, Duration)> {
        None
    }
    /// Pairs one connection may carry.
    fn capacity(&self) -> usize {
        200
    }
    /// The day's open stands for the previous close (Binance spot, as its
    /// quotes always had it); no REST needed.
    fn open_is_prev(&self) -> bool {
        false
    }
    /// The least time between two messages sent (Binance takes 5 a second).
    fn send_gap(&self) -> Duration {
        Duration::ZERO
    }
}

/// A pair's daily bars over REST.
pub(crate) type Snap = Arc<dyn Fn(&Symbol) -> Option<Snapshot> + Send + Sync>;
/// Where prices go: (symbol id, last, previous close).
pub(crate) type Out = Sender<(String, f64, f64)>;

/// One pair's price, as the streams and REST told it.
struct Pair {
    sym: Symbol,
    key: String,
    added: Instant,
    today: Option<i64>,
    close: Option<f64>,
    prev: Option<f64>,
    /// `prev` is the real previous close, not today's open standing in.
    exact: bool,
    /// The newest trade taken (trade feeds; an older one is late).
    last_trade: i64,
    /// When anything (stream or REST) last gave a price.
    heard: Option<Instant>,
    streamed: Option<Instant>,
    sent: Option<Instant>,
    pending: bool,
    asked: Option<Instant>,
    asking: bool,
}

/// Every pair on one connection.
struct Book {
    pairs: HashMap<String, Pair>,
    by_key: HashMap<String, String>,
    open_is_prev: bool,
}

impl Book {
    fn new(open_is_prev: bool) -> Book {
        Book {
            pairs: HashMap::new(),
            by_key: HashMap::new(),
            open_is_prev,
        }
    }

    fn add(&mut self, sym: Symbol, key: String, now: Instant) -> bool {
        if self.pairs.contains_key(&sym.id) {
            return false;
        }
        self.by_key.insert(key.clone(), sym.id.clone());
        self.pairs.insert(
            sym.id.clone(),
            Pair {
                sym,
                key,
                added: now,
                today: None,
                close: None,
                prev: None,
                exact: false,
                last_trade: 0,
                heard: None,
                streamed: None,
                sent: None,
                pending: false,
                asked: None,
                asking: false,
            },
        );
        true
    }

    /// Takes a pair off; its key, to unsubscribe.
    fn remove(&mut self, id: &str) -> Option<String> {
        let p = self.pairs.remove(id)?;
        self.by_key.remove(&p.key);
        Some(p.key)
    }

    fn keys(&self) -> Vec<String> {
        self.pairs.values().map(|p| p.key.clone()).collect()
    }

    fn tick(&mut self, t: Tick, now: Instant) {
        let Some(p) = self.by_key.get(&t.key).and_then(|id| self.pairs.get_mut(id)) else {
            return;
        };
        if !(t.close > 0.0 && t.close.is_finite()) {
            return;
        }
        if t.trade {
            if t.time < p.last_trade {
                return;
            }
            p.last_trade = t.time;
        }
        let day = t.time - t.time.rem_euclid(DAY);
        match p.today {
            Some(d) if day < d => return,
            // A new day: the last price is its base.
            Some(d) if day > d => {
                if let Some(c) = p.close {
                    p.prev = Some(c);
                    p.exact = true;
                }
            }
            _ => {}
        }
        p.today = Some(day);
        p.close = Some(t.close);
        if let Some(o) = t.open.filter(|o| *o > 0.0 && o.is_finite()) {
            if self.open_is_prev {
                p.prev = Some(o);
                p.exact = true;
            } else if p.prev.is_none() {
                // Shown until REST gives the real one (they're close).
                p.prev = Some(o);
            }
        }
        p.heard = Some(now);
        p.streamed = Some(now);
        p.pending = true;
    }

    /// REST's answer to a request made at `asked` (`asked_ms`).
    fn snapshot(&mut self, id: &str, asked: Instant, asked_ms: i64, got: Option<Snapshot>, now: Instant) {
        let Some(p) = self.pairs.get_mut(id) else { return };
        p.asking = false;
        let Some(s) = got else { return };
        if !(s.close > 0.0 && s.close.is_finite()) {
            return;
        }
        p.heard = Some(now);
        // The stream is on a later day already.
        if p.today.is_some_and(|d| s.day < d) {
            return;
        }
        // The stream moved since this was asked: its price is newer.
        let streamed = p.streamed.is_some_and(|t| t > asked) && p.today == Some(s.day);
        p.today = Some(s.day);
        if !streamed {
            p.close = Some(s.close);
        }
        let prev = if self.open_is_prev { s.open } else { s.prev };
        if prev > 0.0 && prev.is_finite() {
            p.prev = Some(prev);
            p.exact = true;
        }
        // Trades from before the request are in it already.
        p.last_trade = p.last_trade.max(asked_ms);
        p.pending = true;
    }

    /// Pairs to ask REST for now: new ones (after `GRACE` where the stream
    /// gives all), ones without their previous close, and ones gone quiet.
    fn due(&mut self, now: Instant) -> Vec<Symbol> {
        let grace = if self.open_is_prev { GRACE } else { Duration::ZERO };
        let mut out = Vec::new();
        for p in self.pairs.values_mut() {
            if p.asking {
                continue;
            }
            let since = p.asked.map(|a| now.saturating_duration_since(a));
            let missing = p.close.is_none() || p.prev.is_none() || !p.exact;
            let go = if missing {
                match since {
                    None => now.saturating_duration_since(p.added) >= grace,
                    Some(d) => d >= RETRY,
                }
            } else {
                p.heard.is_none_or(|h| now.saturating_duration_since(h) >= STALE) && since.is_none_or(|d| d >= STALE)
            };
            if go {
                p.asking = true;
                p.asked = Some(now);
                out.push(p.sym.clone());
            }
        }
        out
    }

    /// Prices to send: each pair's newest, at most every `SEND_GAP`.
    fn flush(&mut self, now: Instant) -> Vec<(String, f64, f64)> {
        let mut out = Vec::new();
        for (id, p) in &mut self.pairs {
            if !p.pending || p.sent.is_some_and(|s| now.saturating_duration_since(s) < SEND_GAP) {
                continue;
            }
            if let (Some(c), Some(pr)) = (p.close, p.prev) {
                out.push((id.clone(), c, pr));
                p.pending = false;
                p.sent = Some(now);
            }
        }
        out
    }
}

enum Cmd {
    Add(Vec<Symbol>),
    Remove(Vec<String>),
}

type Asked = (Symbol, Instant, i64);
type Answer = (String, Instant, i64, Option<Snapshot>);

/// One connection's thread: its pairs, its REST helper, where prices go.
struct Shard {
    feed: Arc<dyn Feed>,
    book: Book,
    cmds: Receiver<Cmd>,
    ask: Sender<Asked>,
    answers: Receiver<Answer>,
    out: Out,
    tended: Option<Instant>,
    /// A price came through on the connection now open: it works, and so
    /// does whatever it goes through, so the next one needn't wait long.
    heard: bool,
}

/// How a connection ended.
enum End {
    /// Its pairs are all gone (the list changed or the app stops).
    Done,
    Dropped,
    /// The service refused this region (HTTP 451 at the handshake): asking
    /// again soon won't change it.
    Blocked,
}

impl Shard {
    /// Takes commands, REST answers, asks what's due and sends prices.
    /// Returns the keys added and taken off, or None once the shard is
    /// done.
    fn tend(&mut self) -> Option<(Vec<String>, Vec<String>)> {
        let now = Instant::now();
        let (mut added, mut removed) = (Vec::new(), Vec::new());
        loop {
            match self.cmds.try_recv() {
                Ok(Cmd::Add(v)) => {
                    for s in v {
                        let k = self.feed.key(&s);
                        if self.book.add(s, k.clone(), now) {
                            added.push(k);
                        }
                    }
                }
                Ok(Cmd::Remove(ids)) => removed.extend(ids.iter().filter_map(|id| self.book.remove(id))),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return None,
            }
        }
        while let Ok((id, at, ms, s)) = self.answers.try_recv() {
            self.book.snapshot(&id, at, ms, s, now);
        }
        if self.tended.is_none_or(|t| now.saturating_duration_since(t) >= TEND) || !added.is_empty() {
            self.tended = Some(now);
            let ms = provider::now_ms();
            for s in self.book.due(now) {
                let _ = self.ask.send((s, now, ms));
            }
            for q in self.book.flush(now) {
                let _ = self.out.send(q);
            }
        }
        Some((added, removed))
    }

    fn send_all(&self, ws: &mut Socket, msgs: Vec<String>) -> Result<()> {
        for (i, m) in msgs.iter().enumerate() {
            if i > 0 && !self.feed.send_gap().is_zero() {
                std::thread::sleep(self.feed.send_gap());
            }
            provider::send_text(ws, m)?;
        }
        Ok(())
    }

    /// One connection, until it drops or the shard is done.
    fn connection(&mut self) -> End {
        let (mut ws, _tcp) = match self.feed.connect() {
            Ok(c) => c,
            Err(e) if e.permanent() => return End::Blocked,
            Err(_) => return End::Dropped,
        };
        let mut chans = Chans::new();
        if self.send_all(&mut ws, self.feed.subscribe(&self.book.keys())).is_err() {
            return End::Dropped;
        }
        let mut alive = provider::Alive::default();
        let mut pinged = Instant::now();
        loop {
            let Some((added, removed)) = self.tend() else {
                let _ = ws.close(None);
                return End::Done;
            };
            if !removed.is_empty() {
                let msgs = self.feed.unsubscribe(&removed, &chans);
                chans.retain(|_, k| !removed.contains(k));
                if self.send_all(&mut ws, msgs).is_err() {
                    return End::Dropped;
                }
            }
            if !added.is_empty() && self.send_all(&mut ws, self.feed.subscribe(&added)).is_err() {
                return End::Dropped;
            }
            if let Some((msg, every)) = self.feed.ping()
                && pinged.elapsed() >= every
            {
                if provider::send_text(&mut ws, msg).is_err() {
                    return End::Dropped;
                }
                pinged = Instant::now();
            }
            match provider::read_text(&mut ws, &mut alive) {
                Ok(Some(text)) => {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                        let now = Instant::now();
                        let ticks = self.feed.parse(&v, &mut chans);
                        self.heard |= !ticks.is_empty();
                        for t in ticks {
                            self.book.tick(t, now);
                        }
                    }
                }
                Ok(None) => {}
                Err(_) => return End::Dropped,
            }
        }
    }

    /// Connects, and reconnects with backoff; between connections REST
    /// keeps the prices coming.
    fn run(mut self) {
        let mut backoff = Duration::from_secs(1);
        let mut retry_at: Option<Instant> = None;
        loop {
            if self.tend().is_none() {
                return;
            }
            let waiting = self.book.pairs.is_empty()
                || retry_at.is_some_and(|t| Instant::now() < t)
                || provider::paused(self.feed.rest());
            if waiting {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            let started = Instant::now();
            // Whether this connection carries a price, not how long it lasts,
            // is what says it works.
            self.heard = false;
            match self.connection() {
                End::Done => return,
                End::Dropped => {
                    // Prices that kept coming mean the connection (and the
                    // proxy) is fine: no reason to wait long for the next.
                    if (self.heard && started.elapsed() > STEADY) || started.elapsed() > Duration::from_secs(60) {
                        backoff = Duration::from_secs(1);
                    }
                    retry_at = Some(Instant::now() + backoff);
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                }
                End::Blocked => retry_at = Some(Instant::now() + provider::BLOCKED_RETRY),
            }
        }
    }
}

struct ShardHandle {
    cmds: Sender<Cmd>,
    ids: HashSet<String>,
}

/// One exchange's pairs, on as few connections as its limits allow.
/// Dropping it closes them all.
pub(crate) struct Streams {
    feed: Arc<dyn Feed>,
    snap: Snap,
    out: Out,
    shards: Vec<ShardHandle>,
}

impl Streams {
    pub(crate) fn new(feed: Arc<dyn Feed>, snap: Snap, out: Out) -> Streams {
        Streams {
            feed,
            snap,
            out,
            shards: Vec::new(),
        }
    }

    /// Follows exactly `syms`: new ones go where there's room, gone ones
    /// are taken off, the rest carry on as they were.
    pub(crate) fn set(&mut self, syms: &[Symbol]) {
        let want: HashSet<&str> = syms.iter().map(|s| s.id.as_str()).collect();
        for h in &mut self.shards {
            let gone: Vec<String> = h.ids.iter().filter(|id| !want.contains(id.as_str())).cloned().collect();
            if !gone.is_empty() {
                for g in &gone {
                    h.ids.remove(g);
                }
                let _ = h.cmds.send(Cmd::Remove(gone));
            }
        }
        let mut new: Vec<Symbol> = Vec::new();
        for s in syms {
            if !self.shards.iter().any(|h| h.ids.contains(&s.id)) && !new.iter().any(|n| n.id == s.id) {
                new.push(s.clone());
            }
        }
        let cap = self.feed.capacity().max(1);
        for h in &mut self.shards {
            let room = cap.saturating_sub(h.ids.len()).min(new.len());
            if room > 0 {
                let take: Vec<Symbol> = new.drain(..room).collect();
                h.ids.extend(take.iter().map(|s| s.id.clone()));
                let _ = h.cmds.send(Cmd::Add(take));
            }
        }
        // Emptied connections close (dropping the handle ends the thread).
        self.shards.retain(|h| !h.ids.is_empty());
        while !new.is_empty() {
            let take: Vec<Symbol> = new.drain(..cap.min(new.len())).collect();
            self.spawn(take);
        }
    }

    fn spawn(&mut self, syms: Vec<Symbol>) {
        let (tx, cmds) = unbounded();
        let (ask, asked) = unbounded::<Asked>();
        let (answer, answers) = unbounded::<Answer>();
        let snap = self.snap.clone();
        let name = self.feed.name();
        // REST on a thread of its own, so a slow answer never holds the
        // stream up; it ends with the shard.
        let _ = std::thread::Builder::new()
            .name(format!("quotes-{name}-rest"))
            .spawn(move || {
                for (sym, at, ms) in asked {
                    let got = snap(&sym);
                    if answer.send((sym.id.clone(), at, ms, got)).is_err() {
                        return;
                    }
                }
            });
        let ids = syms.iter().map(|s| s.id.clone()).collect();
        let _ = tx.send(Cmd::Add(syms));
        let shard = Shard {
            feed: self.feed.clone(),
            book: Book::new(self.feed.open_is_prev()),
            cmds,
            ask,
            answers,
            out: self.out.clone(),
            tended: None,
            heard: false,
        };
        if std::thread::Builder::new()
            .name(format!("quotes-{name}"))
            .spawn(move || shard.run())
            .is_ok()
        {
            self.shards.push(ShardHandle { cmds: tx, ids });
        }
    }

    /// Connections open (or opening) now.
    #[cfg(test)]
    fn connections(&self) -> usize {
        self.shards.len()
    }
}

/// Which feed streams a symbol's quotes, by name (one `Streams` each).
pub(crate) fn feed_of(sym: &Symbol) -> Option<&'static str> {
    // Open interest isn't a price: it's asked for (its two daily bars).
    if opentern_core::oi_perp(&sym.id).is_some() {
        return None;
    }
    let perp = sym.ticker().ends_with(".P");
    Some(match sym.exchange() {
        "BINANCE" if perp => "binance-perp",
        "BINANCE" => "binance",
        "BYBIT" if perp => "bybit-perp",
        "BYBIT" => "bybit",
        "OKX" => "okx",
        "COINBASE" => "coinbase",
        "KRAKEN" => "kraken",
        "BITFINEX" => "bitfinex",
        "GEMINI" => "gemini",
        "HYPERLIQUID" => "hyperliquid",
        _ => return None,
    })
}

/// The feed named by `feed_of`.
pub(crate) fn feed(name: &str) -> Option<Arc<dyn Feed>> {
    Some(match name {
        "binance" => Arc::new(Binance { perp: false }),
        "binance-perp" => Arc::new(Binance { perp: true }),
        "bybit" => Arc::new(Bybit { perp: false }),
        "bybit-perp" => Arc::new(Bybit { perp: true }),
        "okx" => Arc::new(Okx),
        "coinbase" => Arc::new(Coinbase),
        "kraken" => Arc::new(Kraken),
        "bitfinex" => Arc::new(Bitfinex),
        "gemini" => Arc::new(Gemini),
        "hyperliquid" => Arc::new(Hyperliquid),
        _ => return None,
    })
}

fn json(v: serde_json::Value) -> String {
    v.to_string()
}

/// Binance: daily klines, subscribed on a plain `/ws` connection (spot
/// takes 1,024 streams a connection and 5 messages a second; futures 200
/// and 10).
struct Binance {
    perp: bool,
}

static BINANCE_ID: AtomicU64 = AtomicU64::new(1);

impl Binance {
    fn msgs(&self, method: &str, keys: &[String]) -> Vec<String> {
        keys.chunks(100)
            .map(|c| {
                let params: Vec<String> = c.iter().map(|k| format!("{}@kline_1d", k.to_lowercase())).collect();
                json(serde_json::json!({
                    "method": method,
                    "params": params,
                    "id": BINANCE_ID.fetch_add(1, Ordering::Relaxed),
                }))
            })
            .collect()
    }
}

impl Feed for Binance {
    fn name(&self) -> &'static str {
        if self.perp { "binance-perp" } else { "binance" }
    }
    fn rest(&self) -> &'static str {
        if self.perp {
            "https://fapi.binance.com"
        } else {
            "https://data-api.binance.vision"
        }
    }
    fn connect(&self) -> Result<(Socket, TcpStream)> {
        if self.perp {
            // Futures market streams live under /market (Nov 2026).
            crate::binance::futures_websocket("/market/ws")
        } else {
            crate::binance::spot_websocket("/ws")
        }
    }
    fn key(&self, sym: &Symbol) -> String {
        crate::binance::pair(sym).to_ascii_uppercase()
    }
    fn subscribe(&self, keys: &[String]) -> Vec<String> {
        self.msgs("SUBSCRIBE", keys)
    }
    fn unsubscribe(&self, keys: &[String], _: &Chans) -> Vec<String> {
        self.msgs("UNSUBSCRIBE", keys)
    }
    fn parse(&self, v: &serde_json::Value, _: &mut Chans) -> Vec<Tick> {
        let e = if v.get("data").is_some() { &v["data"] } else { v };
        if e["e"] != "kline" {
            return Vec::new();
        }
        let k = &e["k"];
        (|| {
            Some(Tick {
                key: k["s"].as_str()?.to_string(),
                time: k["t"].as_i64()?,
                close: num(&k["c"])?,
                open: num(&k["o"]),
                trade: false,
            })
        })()
        .into_iter()
        .collect()
    }
    fn capacity(&self) -> usize {
        if self.perp { 200 } else { 1000 }
    }
    fn open_is_prev(&self) -> bool {
        !self.perp
    }
    fn send_gap(&self) -> Duration {
        Duration::from_millis(250)
    }
}

/// Bybit: `kline.D.<pair>`, at most 10 a subscribe message (spot's limit).
struct Bybit {
    perp: bool,
}

impl Feed for Bybit {
    fn name(&self) -> &'static str {
        if self.perp { "bybit-perp" } else { "bybit" }
    }
    fn rest(&self) -> &'static str {
        "https://api.bybit.com"
    }
    fn connect(&self) -> Result<(Socket, TcpStream)> {
        let path = if self.perp {
            "/v5/public/linear"
        } else {
            "/v5/public/spot"
        };
        provider::websocket(crate::bybit::WS_HOST, 443, path)
    }
    fn key(&self, sym: &Symbol) -> String {
        crate::bybit::pair(sym).to_string()
    }
    fn subscribe(&self, keys: &[String]) -> Vec<String> {
        keys.chunks(10)
            .map(|c| {
                let args: Vec<String> = c.iter().map(|k| format!("kline.D.{k}")).collect();
                json(serde_json::json!({"op": "subscribe", "args": args}))
            })
            .collect()
    }
    fn unsubscribe(&self, keys: &[String], _: &Chans) -> Vec<String> {
        keys.chunks(10)
            .map(|c| {
                let args: Vec<String> = c.iter().map(|k| format!("kline.D.{k}")).collect();
                json(serde_json::json!({"op": "unsubscribe", "args": args}))
            })
            .collect()
    }
    fn parse(&self, v: &serde_json::Value, _: &mut Chans) -> Vec<Tick> {
        let Some(key) = v["topic"].as_str().and_then(|t| t.strip_prefix("kline.D.")) else {
            return Vec::new();
        };
        v["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| {
                Some(Tick {
                    key: key.to_string(),
                    time: k["start"].as_i64()?,
                    close: num(&k["close"])?,
                    open: num(&k["open"]),
                    trade: false,
                })
            })
            .collect()
    }
    fn ping(&self) -> Option<(&'static str, Duration)> {
        Some((r#"{"op":"ping"}"#, Duration::from_secs(20)))
    }
}

/// OKX: `candle1Dutc` per instrument (spot and swaps alike).
struct Okx;

impl Okx {
    fn msgs(op: &str, keys: &[String]) -> Vec<String> {
        keys.chunks(50)
            .map(|c| {
                let args: Vec<serde_json::Value> = c
                    .iter()
                    .map(|k| serde_json::json!({"channel": "candle1Dutc", "instId": k}))
                    .collect();
                json(serde_json::json!({"op": op, "args": args}))
            })
            .collect()
    }
}

impl Feed for Okx {
    fn name(&self) -> &'static str {
        "okx"
    }
    fn rest(&self) -> &'static str {
        "https://www.okx.com"
    }
    fn connect(&self) -> Result<(Socket, TcpStream)> {
        provider::websocket(crate::okx::WS_HOST, 443, "/ws/v5/business")
    }
    fn key(&self, sym: &Symbol) -> String {
        crate::okx::inst_id(sym)
    }
    fn subscribe(&self, keys: &[String]) -> Vec<String> {
        Okx::msgs("subscribe", keys)
    }
    fn unsubscribe(&self, keys: &[String], _: &Chans) -> Vec<String> {
        Okx::msgs("unsubscribe", keys)
    }
    fn parse(&self, v: &serde_json::Value, _: &mut Chans) -> Vec<Tick> {
        if v["arg"]["channel"] != "candle1Dutc" {
            return Vec::new();
        }
        let Some(key) = v["arg"]["instId"].as_str() else {
            return Vec::new();
        };
        v["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                Some(Tick {
                    key: key.to_string(),
                    time: num(r.get(0)?)? as i64,
                    close: num(r.get(4)?)?,
                    open: r.get(1).and_then(num),
                    trade: false,
                })
            })
            .collect()
    }
    fn ping(&self) -> Option<(&'static str, Duration)> {
        Some(("ping", Duration::from_secs(20)))
    }
}

/// Kraken (v2): `ohlc` at 1,440 minutes.
struct Kraken;

impl Kraken {
    fn msgs(method: &str, keys: &[String]) -> Vec<String> {
        keys.chunks(50)
            .map(|c| {
                json(serde_json::json!({
                    "method": method,
                    "params": {"channel": "ohlc", "symbol": c, "interval": 1440},
                }))
            })
            .collect()
    }
}

impl Feed for Kraken {
    fn name(&self) -> &'static str {
        "kraken"
    }
    fn rest(&self) -> &'static str {
        "https://api.kraken.com"
    }
    fn connect(&self) -> Result<(Socket, TcpStream)> {
        provider::websocket(crate::kraken::WS_HOST, 443, "/v2")
    }
    fn key(&self, sym: &Symbol) -> String {
        crate::kraken::pairs(sym).1
    }
    fn subscribe(&self, keys: &[String]) -> Vec<String> {
        Kraken::msgs("subscribe", keys)
    }
    fn unsubscribe(&self, keys: &[String], _: &Chans) -> Vec<String> {
        Kraken::msgs("unsubscribe", keys)
    }
    fn parse(&self, v: &serde_json::Value, _: &mut Chans) -> Vec<Tick> {
        if v["channel"] != "ohlc" {
            return Vec::new();
        }
        let mut out: Vec<Tick> = v["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| {
                Some(Tick {
                    key: k["symbol"].as_str()?.to_string(),
                    time: provider::parse_time(k["interval_begin"].as_str()?)?,
                    close: num(&k["close"])?,
                    open: num(&k["open"]),
                    trade: false,
                })
            })
            .collect();
        // The snapshot lists past days too: oldest first.
        out.sort_by_key(|t| t.time);
        out
    }
    fn ping(&self) -> Option<(&'static str, Duration)> {
        Some((r#"{"method":"ping"}"#, Duration::from_secs(30)))
    }
}

/// Coinbase: every trade (`matches`).
struct Coinbase;

impl Feed for Coinbase {
    fn name(&self) -> &'static str {
        "coinbase"
    }
    fn rest(&self) -> &'static str {
        "https://api.exchange.coinbase.com"
    }
    fn connect(&self) -> Result<(Socket, TcpStream)> {
        provider::websocket(crate::coinbase::WS_HOST, 443, "/")
    }
    fn key(&self, sym: &Symbol) -> String {
        crate::coinbase::product(sym)
    }
    fn subscribe(&self, keys: &[String]) -> Vec<String> {
        keys.chunks(50)
            .map(|c| json(serde_json::json!({"type": "subscribe", "product_ids": c, "channels": ["matches"]})))
            .collect()
    }
    fn unsubscribe(&self, keys: &[String], _: &Chans) -> Vec<String> {
        keys.chunks(50)
            .map(|c| json(serde_json::json!({"type": "unsubscribe", "product_ids": c, "channels": ["matches"]})))
            .collect()
    }
    fn parse(&self, v: &serde_json::Value, _: &mut Chans) -> Vec<Tick> {
        let Some((time, price, _)) = crate::coinbase::parse_match(v) else {
            return Vec::new();
        };
        let Some(key) = v["product_id"].as_str() else {
            return Vec::new();
        };
        vec![Tick {
            key: key.to_string(),
            time,
            close: price,
            open: None,
            trade: true,
        }]
    }
    fn capacity(&self) -> usize {
        100
    }
}

/// Bitfinex: `trades` per pair, on numbered channels; 25 a connection.
struct Bitfinex;

impl Feed for Bitfinex {
    fn name(&self) -> &'static str {
        "bitfinex"
    }
    fn rest(&self) -> &'static str {
        "https://api-pub.bitfinex.com"
    }
    fn connect(&self) -> Result<(Socket, TcpStream)> {
        provider::websocket(crate::bitfinex::WS_HOST, 443, "/ws/2")
    }
    fn key(&self, sym: &Symbol) -> String {
        crate::bitfinex::symbol(sym)
    }
    fn subscribe(&self, keys: &[String]) -> Vec<String> {
        keys.iter()
            .map(|k| json(serde_json::json!({"event": "subscribe", "channel": "trades", "symbol": k})))
            .collect()
    }
    fn unsubscribe(&self, keys: &[String], chans: &Chans) -> Vec<String> {
        chans
            .iter()
            .filter(|(_, k)| keys.contains(k))
            .map(|(c, _)| json(serde_json::json!({"event": "unsubscribe", "chanId": c})))
            .collect()
    }
    fn parse(&self, v: &serde_json::Value, chans: &mut Chans) -> Vec<Tick> {
        if v["event"] == "subscribed" {
            if let (Some(c), Some(k)) = (v["chanId"].as_i64(), v["symbol"].as_str()) {
                chans.insert(c, k.to_string());
            }
            return Vec::new();
        }
        let Some(key) = v.get(0).and_then(|c| c.as_i64()).and_then(|c| chans.get(&c)) else {
            return Vec::new();
        };
        let trade = |t: &serde_json::Value| -> Option<Tick> {
            Some(Tick {
                key: key.clone(),
                time: t.get(1)?.as_i64()?,
                close: num(t.get(3)?)?,
                open: None,
                trade: true,
            })
        };
        if let Some((time, close, _)) = crate::bitfinex::parse_trade(v) {
            return vec![Tick {
                key: key.clone(),
                time,
                close,
                open: None,
                trade: true,
            }];
        }
        // The first message: recent trades, newest first. The newest will do.
        match v.get(1).and_then(|s| s.as_array()) {
            Some(rows) => rows
                .iter()
                .filter_map(trade)
                .max_by_key(|t| t.time)
                .into_iter()
                .collect(),
            None => Vec::new(),
        }
    }
    fn ping(&self) -> Option<(&'static str, Duration)> {
        Some((r#"{"event":"ping"}"#, Duration::from_secs(20)))
    }
    fn capacity(&self) -> usize {
        25
    }
}

/// Gemini: trades come with the book (`l2`).
struct Gemini;

impl Feed for Gemini {
    fn name(&self) -> &'static str {
        "gemini"
    }
    fn rest(&self) -> &'static str {
        "https://api.gemini.com"
    }
    fn connect(&self) -> Result<(Socket, TcpStream)> {
        provider::websocket(crate::gemini::WS_HOST, 443, "/v2/marketdata")
    }
    fn key(&self, sym: &Symbol) -> String {
        crate::gemini::pair(sym)
    }
    fn subscribe(&self, keys: &[String]) -> Vec<String> {
        keys.chunks(50)
            .map(|c| json(serde_json::json!({"type": "subscribe", "subscriptions": [{"name": "l2", "symbols": c}]})))
            .collect()
    }
    fn unsubscribe(&self, keys: &[String], _: &Chans) -> Vec<String> {
        keys.chunks(50)
            .map(|c| json(serde_json::json!({"type": "unsubscribe", "subscriptions": [{"name": "l2", "symbols": c}]})))
            .collect()
    }
    fn parse(&self, v: &serde_json::Value, _: &mut Chans) -> Vec<Tick> {
        let trades: Vec<&serde_json::Value> = match v["type"].as_str() {
            Some("trade") => vec![v],
            Some("l2_updates") => v["trades"].as_array().map(|a| a.iter().collect()).unwrap_or_default(),
            _ => return Vec::new(),
        };
        let Some(key) = v["symbol"].as_str() else {
            return Vec::new();
        };
        let mut out: Vec<Tick> = trades
            .into_iter()
            .filter_map(crate::gemini::parse_trade)
            .map(|(time, close, _)| Tick {
                key: key.to_string(),
                time,
                close,
                open: None,
                trade: true,
            })
            .collect();
        out.sort_by_key(|t| t.time);
        out
    }
    fn capacity(&self) -> usize {
        50
    }
}

/// Hyperliquid: `candle` at `1d` per coin.
struct Hyperliquid;

impl Hyperliquid {
    fn msgs(method: &str, keys: &[String]) -> Vec<String> {
        keys.iter()
            .map(|k| {
                json(serde_json::json!({
                    "method": method,
                    "subscription": {"type": "candle", "coin": k, "interval": "1d"},
                }))
            })
            .collect()
    }
}

impl Feed for Hyperliquid {
    fn name(&self) -> &'static str {
        "hyperliquid"
    }
    fn rest(&self) -> &'static str {
        "https://api.hyperliquid.xyz/info"
    }
    fn connect(&self) -> Result<(Socket, TcpStream)> {
        provider::websocket(crate::hyperliquid::WS_HOST, 443, "/ws")
    }
    fn key(&self, sym: &Symbol) -> String {
        crate::hyperliquid::coin(sym)
    }
    fn subscribe(&self, keys: &[String]) -> Vec<String> {
        Hyperliquid::msgs("subscribe", keys)
    }
    fn unsubscribe(&self, keys: &[String], _: &Chans) -> Vec<String> {
        Hyperliquid::msgs("unsubscribe", keys)
    }
    fn parse(&self, v: &serde_json::Value, _: &mut Chans) -> Vec<Tick> {
        if v["channel"] != "candle" {
            return Vec::new();
        }
        let one = |k: &serde_json::Value| -> Option<Tick> {
            Some(Tick {
                key: k["s"].as_str()?.to_string(),
                time: k["t"].as_i64()?,
                close: num(&k["c"])?,
                open: num(&k["o"]),
                trade: false,
            })
        };
        match &v["data"] {
            serde_json::Value::Array(a) => a.iter().filter_map(one).collect(),
            k => one(k).into_iter().collect(),
        }
    }
    fn ping(&self) -> Option<(&'static str, Duration)> {
        // The server drops a connection that's quiet for a minute.
        Some((r#"{"method":"ping"}"#, Duration::from_secs(30)))
    }
}

#[cfg(test)]
mod tests;
