//! Live order books and trades for the Order flow panel.
//!
//! One [`Feed`] per open panel: a thread keeps a local copy of the
//! exchange's book, synced the way each exchange documents it (a snapshot
//! plus numbered updates, or a checksum), and starts again on a gap. Every
//! message goes into the numbers (what changed at each price, what traded
//! there); the screen gets a fresh [`Snapshot`] at most ~15 times a second.
//!
//! Book updates and trades arrive on their own schedules and are never
//! assumed to line up. Nothing is made up: a market without a free book
//! says so ([`Status::Unsupported`]), and a connection that's down or
//! resyncing says that too. Demo mode alone runs a made-up market.

mod venues;

#[cfg(test)]
mod tests;

use crate::provider::{self, Result};
use opentern_core::Symbol;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Who took liquidity in a trade: a buyer lifting asks or a seller
/// hitting bids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Buy,
    Sell,
}

/// Why a symbol has no live book.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsupported {
    /// Stocks, forex, indices: no free public book.
    Market,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Opening the connection, or waiting for the first snapshot.
    Connecting,
    Live,
    /// A gap or a bad checksum: starting again from a fresh snapshot.
    Resyncing,
    /// The connection dropped; trying again.
    Reconnecting,
    Unsupported(Unsupported),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trade {
    pub time: i64,
    pub price: f64,
    pub qty: f64,
    /// The aggressor, when the exchange says.
    pub side: Option<Side>,
}

/// One second of activity.
#[derive(Clone, Debug, Default)]
pub struct Slice {
    /// Unix seconds.
    pub sec: i64,
    /// Net change in the waiting amount: (bid side?, price bits) → amount.
    pub book: HashMap<(bool, u64), f64>,
    /// Traded: (price bits, aggressor) → amount.
    pub trades: HashMap<(u64, Option<Side>), f64>,
}

/// Traded since [`Snapshot::since`] at one price.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Traded {
    pub bought: f64,
    pub sold: f64,
}

/// What the screen draws from: a copy made on the feed's thread.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub status: Status,
    /// Best first: (price, amount).
    pub bids: Vec<(f64, f64)>,
    pub asks: Vec<(f64, f64)>,
    pub last: Option<Trade>,
    /// Oldest first, one per second; the newest is still filling.
    pub slices: Vec<Arc<Slice>>,
    /// Traded at each price (bits) since `since`.
    pub traded: Arc<HashMap<u64, Traded>>,
    /// When the traded totals started (ms).
    pub since: i64,
    /// When the book last resynced (ms): changes before it aren't real.
    pub book_since: i64,
    /// When the last message was applied (ms).
    pub heard: i64,
    /// Bumped on every publish.
    pub version: u64,
    /// How many times the book had to start again, and the last reason.
    pub resyncs: u32,
    pub resync_why: &'static str,
    /// Trades whose aggressor fit the book, and ones that didn't.
    pub sides: (u32, u32),
}

impl Snapshot {
    /// An empty book (also for tests elsewhere).
    pub fn new(status: Status) -> Snapshot {
        Snapshot::empty(status)
    }

    fn empty(status: Status) -> Snapshot {
        Snapshot {
            status,
            bids: Vec::new(),
            asks: Vec::new(),
            last: None,
            slices: Vec::new(),
            traded: Arc::default(),
            since: provider::now_ms(),
            book_since: provider::now_ms(),
            heard: 0,
            version: 0,
            resyncs: 0,
            resync_why: "",
            sides: (0, 0),
        }
    }
}

/// A running feed; dropping it stops the thread.
pub struct Feed {
    shared: Arc<Shared>,
    pub symbol: String,
}

struct Shared {
    snap: Mutex<Arc<Snapshot>>,
    stop: AtomicBool,
    reset: AtomicBool,
    /// Demo mode: the chart's price, which the made-up book follows.
    hint: AtomicU64,
}

pub type Wake = Arc<dyn Fn() + Send + Sync>;

impl Feed {
    /// Starts the feed for `sym`. `wake` is called (at most ~15 times a
    /// second) when there's something new to draw. `price` seeds demo mode
    /// (NaN: it waits for [`Feed::hint`]).
    pub fn start(sym: &Symbol, demo: bool, price: f64, wake: Wake) -> Feed {
        let shared = Arc::new(Shared {
            snap: Mutex::new(Arc::new(Snapshot::empty(Status::Connecting))),
            stop: AtomicBool::new(false),
            reset: AtomicBool::new(false),
            hint: AtomicU64::new(price.to_bits()),
        });
        let s = shared.clone();
        let sym2 = sym.clone();
        let _ = std::thread::Builder::new()
            .name("data-book".into())
            .spawn(move || run(&sym2, demo, &s, &wake));
        Feed {
            shared,
            symbol: sym.id.clone(),
        }
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.shared.snap.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Starts the traded totals again from now.
    pub fn reset_traded(&self) {
        self.shared.reset.store(true, Ordering::Relaxed);
    }

    /// Demo mode follows the chart's price.
    pub fn hint(&self, price: f64) {
        if price.is_finite() && price > 0.0 {
            self.shared.hint.store(price.to_bits(), Ordering::Relaxed);
        }
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

/// Coins per contract of an OKX swap.
pub(crate) fn okx_contract(inst: &str) -> Result<f64> {
    venues::Okx::contract_size(inst)
}

/// Every exchange's message handler on one message (the fuzz tests).
#[cfg(test)]
pub(crate) fn fuzz_messages(v: &serde_json::Value) {
    let text = v.to_string();
    let mut st = State::new();
    // Binance's handler fetches a snapshot, so only its parsers here.
    let _ = venues::binance_depth(v);
    let _ = venues::binance_trade(v);
    for id in [
        "BYBIT:BTCUSDT",
        "OKX:BTCUSDT",
        "COINBASE:BTCUSD",
        "KRAKEN:BTCUSD",
        "BITFINEX:BTCUSD",
        "GEMINI:BTCUSD",
        "HYPERLIQUID:BTCUSDC.P",
    ] {
        if let Ok(mut venue) = venues::for_symbol(&Symbol::bare(id)) {
            let _ = venue.on_text(&text, &mut st);
        }
    }
    let _ = st.snapshot();
}

/// How long changes are kept: the longest window offered (5 minutes).
pub const KEEP_SECS: i64 = 300;
/// How many levels a snapshot carries per side.
const SHOW_LEVELS: usize = 2000;
/// The fastest the screen is told about changes.
const PUBLISH_EVERY: Duration = Duration::from_millis(66);

fn key(p: f64) -> u64 {
    p.to_bits()
}

pub fn price_of(bits: u64) -> f64 {
    f64::from_bits(bits)
}

/// The feed thread's state: the local book and what's happened.
pub(crate) struct State {
    pub(crate) bids: BTreeMap<u64, f64>,
    pub(crate) asks: BTreeMap<u64, f64>,
    slices: VecDeque<Arc<Slice>>,
    open: Slice,
    traded: Arc<HashMap<u64, Traded>>,
    since: i64,
    book_since: i64,
    last: Option<Trade>,
    heard: i64,
    pub(crate) status: Status,
    version: u64,
    pub(crate) resyncs: u32,
    pub(crate) resync_why: &'static str,
    sides: (u32, u32),
    dirty: bool,
    published: Option<Instant>,
}

impl State {
    pub(crate) fn new() -> State {
        let now = provider::now_ms();
        State {
            bids: BTreeMap::new(),
            asks: BTreeMap::new(),
            slices: VecDeque::new(),
            open: Slice {
                sec: now.div_euclid(1000),
                ..Slice::default()
            },
            traded: Arc::default(),
            since: now,
            book_since: now,
            last: None,
            heard: 0,
            status: Status::Connecting,
            version: 0,
            resyncs: 0,
            resync_why: "",
            sides: (0, 0),
            dirty: true,
            published: None,
        }
    }

    fn side(&mut self, bid: bool) -> &mut BTreeMap<u64, f64> {
        if bid { &mut self.bids } else { &mut self.asks }
    }

    /// Sets one level to `qty` (0 removes it) and notes the change.
    pub(crate) fn set(&mut self, bid: bool, price: f64, qty: f64) {
        if !(price > 0.0 && price.is_finite() && qty >= 0.0 && qty.is_finite()) {
            return;
        }
        let k = key(price);
        let old = if qty == 0.0 {
            self.side(bid).remove(&k).unwrap_or(0.0)
        } else {
            self.side(bid).insert(k, qty).unwrap_or(0.0)
        };
        let d = qty - old;
        if d != 0.0 {
            *self.open.book.entry((bid, k)).or_insert(0.0) += d;
        }
        self.dirty = true;
    }

    /// A whole new book (a snapshot after connecting or resyncing): what
    /// changed before now can't be compared, so changes start again.
    pub(crate) fn replace(&mut self, bids: &[(f64, f64)], asks: &[(f64, f64)]) {
        let fill = |levels: &[(f64, f64)]| -> BTreeMap<u64, f64> {
            levels
                .iter()
                .filter(|(p, q)| *p > 0.0 && p.is_finite() && *q > 0.0 && q.is_finite())
                .map(|(p, q)| (key(*p), *q))
                .collect()
        };
        self.bids = fill(bids);
        self.asks = fill(asks);
        self.book_since = provider::now_ms();
        self.open.book.clear();
        self.dirty = true;
    }

    /// A whole book that's sent every time (Hyperliquid's top levels):
    /// changes are noted, except for levels that only moved out of the
    /// levels sent (they weren't pulled).
    pub(crate) fn refresh(&mut self, bids: &[(f64, f64)], asks: &[(f64, f64)]) {
        for (bid, levels) in [(true, bids), (false, asks)] {
            let Some(worst) = levels.last().map(|l| l.0) else {
                continue;
            };
            let inside = |p: f64| if bid { p >= worst } else { p <= worst };
            let new: HashMap<u64, f64> = levels.iter().map(|(p, q)| (key(*p), *q)).collect();
            let gone: Vec<u64> = self
                .side(bid)
                .keys()
                .copied()
                .filter(|k| !new.contains_key(k))
                .collect();
            for k in gone {
                if inside(price_of(k)) {
                    self.set(bid, price_of(k), 0.0);
                } else {
                    self.side(bid).remove(&k);
                }
            }
            for (p, q) in levels {
                self.set(bid, *p, *q);
            }
        }
    }

    /// Keeps only the best `n` levels per side (Kraken asks for this).
    pub(crate) fn truncate(&mut self, n: usize) {
        while self.bids.len() > n {
            self.bids.pop_first();
        }
        while self.asks.len() > n {
            self.asks.pop_last();
        }
    }

    pub(crate) fn trade(&mut self, t: Trade) {
        if !(t.price > 0.0 && t.price.is_finite() && t.qty > 0.0 && t.qty.is_finite()) {
            return;
        }
        // Exchanges that start with a list of recent trades: those were
        // before now, so they only set the last price.
        if t.time < self.since - 2000 {
            if self.last.is_none_or(|l| t.time >= l.time) {
                self.last = Some(t);
                self.dirty = true;
            }
            return;
        }
        // Does the aggressor fit the book? A buyer takes at or above the
        // middle, a seller at or below (a check on each exchange's flag).
        if let (Some(side), Some((b, _)), Some((a, _))) =
            (t.side, self.bids.last_key_value(), self.asks.first_key_value())
        {
            let mid = (price_of(*b) + price_of(*a)) / 2.0;
            let fits = match side {
                Side::Buy => t.price >= mid,
                Side::Sell => t.price <= mid,
            };
            if fits { self.sides.0 += 1 } else { self.sides.1 += 1 }
        }
        let k = key(t.price);
        *self.open.trades.entry((k, t.side)).or_insert(0.0) += t.qty;
        let traded = Arc::make_mut(&mut self.traded).entry(k).or_default();
        match t.side {
            Some(Side::Buy) => traded.bought += t.qty,
            Some(Side::Sell) => traded.sold += t.qty,
            None => {}
        }
        if self.last.is_none_or(|l| t.time >= l.time) {
            self.last = Some(t);
        }
        self.dirty = true;
    }

    pub(crate) fn heard(&mut self) {
        self.heard = provider::now_ms();
    }

    pub(crate) fn live(&mut self) {
        if self.status != Status::Live {
            self.status = Status::Live;
            self.dirty = true;
        }
    }

    fn reset_traded(&mut self) {
        self.traded = Arc::default();
        self.since = provider::now_ms();
        for s in &mut self.slices {
            if !s.trades.is_empty() {
                Arc::make_mut(s).trades.clear();
            }
        }
        self.open.trades.clear();
        self.dirty = true;
    }

    /// Starts a new second when the clock moves on and forgets old ones.
    pub(crate) fn tick(&mut self, now_ms: i64) {
        let sec = now_ms.div_euclid(1000);
        if sec > self.open.sec {
            let done = std::mem::replace(
                &mut self.open,
                Slice {
                    sec,
                    ..Slice::default()
                },
            );
            self.slices.push_back(Arc::new(done));
            self.dirty = true;
        }
        while self.slices.front().is_some_and(|s| s.sec < sec - KEEP_SECS) {
            self.slices.pop_front();
        }
    }

    pub(crate) fn snapshot(&mut self) -> Snapshot {
        self.version += 1;
        let mut slices: Vec<Arc<Slice>> = self.slices.iter().cloned().collect();
        slices.push(Arc::new(self.open.clone()));
        Snapshot {
            status: self.status.clone(),
            bids: self
                .bids
                .iter()
                .rev()
                .take(SHOW_LEVELS)
                .map(|(k, q)| (price_of(*k), *q))
                .collect(),
            asks: self
                .asks
                .iter()
                .take(SHOW_LEVELS)
                .map(|(k, q)| (price_of(*k), *q))
                .collect(),
            last: self.last,
            slices,
            traded: self.traded.clone(),
            since: self.since,
            book_since: self.book_since,
            heard: self.heard,
            version: self.version,
            resyncs: self.resyncs,
            resync_why: self.resync_why,
            sides: self.sides,
        }
    }

    /// Hands the screen a new snapshot if something changed and it's been
    /// long enough (or `now` is set).
    fn publish(&mut self, shared: &Shared, wake: &Wake, now: bool) {
        if !self.dirty {
            return;
        }
        if !now && self.published.is_some_and(|t| t.elapsed() < PUBLISH_EVERY) {
            return;
        }
        let snap = Arc::new(self.snapshot());
        *shared.snap.lock().unwrap_or_else(|e| e.into_inner()) = snap;
        self.dirty = false;
        self.published = Some(Instant::now());
        wake();
    }
}

/// What a message did to the book.
pub(crate) enum Flow {
    Ok,
    /// Out of step with the exchange: start again from a snapshot.
    Resync(&'static str),
}

/// One exchange's protocol.
pub(crate) trait Venue: Send {
    /// Connects and subscribes.
    fn open(&mut self) -> Result<Vec<(provider::Socket, std::net::TcpStream)>>;
    /// Applies one message.
    fn on_text(&mut self, text: &str, st: &mut State) -> Result<Flow>;
    /// A keep-alive message and how often to send it.
    fn ping(&self) -> Option<(&'static str, Duration)>;
}

fn run(sym: &Symbol, demo: bool, shared: &Shared, wake: &Wake) {
    let mut st = State::new();
    if demo {
        demo_session(&mut st, shared, wake);
        return;
    }
    let mut venue = match venues::for_symbol(sym) {
        Ok(v) => v,
        Err(why) => {
            st.status = Status::Unsupported(why);
            st.publish(shared, wake, true);
            return;
        }
    };
    run_venue(venue.as_mut(), &mut st, shared, wake);
}

/// Keeps one exchange's book: sessions, resyncs and reconnects, until
/// `shared` is stopped.
fn run_venue(venue: &mut dyn Venue, st: &mut State, shared: &Shared, wake: &Wake) {
    let mut wait = Duration::from_secs(1);
    while !shared.stop.load(Ordering::Relaxed) {
        match session(venue, st, shared, wake) {
            Ok(()) => return,
            Err(Resync) => {
                st.status = Status::Resyncing;
                st.resyncs += 1;
                wait = Duration::from_millis(500);
            }
            Err(Dropped) => st.status = Status::Reconnecting,
        }
        st.dirty = true;
        st.publish(shared, wake, true);
        let until = Instant::now() + wait;
        while Instant::now() < until {
            if shared.stop.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        wait = (wait * 2).min(Duration::from_secs(30));
        if st.status == Status::Resyncing {
            wait = Duration::from_millis(500);
        }
    }
}

enum Ended {
    Resync,
    Dropped,
}
use Ended::{Dropped, Resync};

fn session(v: &mut dyn Venue, st: &mut State, shared: &Shared, wake: &Wake) -> std::result::Result<(), Ended> {
    let socks = v.open().map_err(|_| Dropped)?;
    // One reader per connection, all into one queue, so a busy connection
    // never waits on a quiet one (and messages keep their order within each).
    let (tx, rx) = crossbeam_channel::unbounded::<Option<String>>();
    let done = Arc::new(AtomicBool::new(false));
    let ping = v.ping();
    for (mut ws, _tcp) in socks {
        let (tx, done) = (tx.clone(), done.clone());
        let _ = std::thread::Builder::new()
            .name("data-book-read".into())
            .spawn(move || {
                let _tcp = _tcp;
                let mut alive = provider::Alive::default();
                let mut pinged = Instant::now();
                while !done.load(Ordering::Relaxed) {
                    match provider::read_text(&mut ws, &mut alive) {
                        Ok(Some(text)) => {
                            if tx.send(Some(text)).is_err() {
                                break;
                            }
                        }
                        Ok(None) => {}
                        Err(_) => {
                            let _ = tx.send(None);
                            return;
                        }
                    }
                    if let Some((msg, every)) = ping
                        && pinged.elapsed() >= every
                    {
                        if provider::send_text(&mut ws, msg).is_err() {
                            let _ = tx.send(None);
                            return;
                        }
                        pinged = Instant::now();
                    }
                }
                let _ = ws.close(None);
            });
    }
    drop(tx);
    let end = |r| {
        done.store(true, Ordering::Relaxed);
        r
    };
    loop {
        if shared.stop.load(Ordering::Relaxed) {
            return end(Ok(()));
        }
        if shared.reset.swap(false, Ordering::Relaxed) {
            st.reset_traded();
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Some(text)) => match v.on_text(&text, st) {
                Ok(Flow::Ok) => {}
                Ok(Flow::Resync(why)) => {
                    st.resync_why = why;
                    return end(Err(Resync));
                }
                Err(_) => return end(Err(Dropped)),
            },
            Ok(None) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return end(Err(Dropped)),
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
        }
        st.tick(provider::now_ms());
        st.publish(shared, wake, false);
    }
}

/// Demo mode: a made-up market around the chart's price, labelled as demo
/// by the app. Deterministic steps, so it's calm to look at.
fn demo_session(st: &mut State, shared: &Shared, wake: &Wake) {
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let price = || f64::from_bits(shared.hint.load(Ordering::Relaxed));
    // No book until the chart has a price to make one around.
    while !(price().is_finite() && price() > 0.0) {
        if shared.stop.load(Ordering::Relaxed) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mid0 = price();
    let mut tick = demo_tick(mid0);
    // Prices are whole ticks (n × tick), so levels always meet exactly.
    let at = |n: i64, tick: f64| n as f64 * tick;
    let size = |rnd: &mut dyn FnMut() -> f64| 0.05 + rnd().powi(3) * 4.0;
    let snap = |mid: f64, tick: f64, rnd: &mut dyn FnMut() -> f64| {
        let n0 = (mid / tick).floor() as i64;
        let bids: Vec<(f64, f64)> = (0..400).map(|k| (at(n0 - k, tick), size(rnd))).collect();
        let asks: Vec<(f64, f64)> = (0..400).map(|k| (at(n0 + 1 + k, tick), size(rnd))).collect();
        (bids, asks)
    };
    let (b, a) = snap(mid0, tick, &mut rnd);
    st.replace(&b, &a);
    st.heard();
    st.live();
    st.publish(shared, wake, true);
    let mut mid = mid0;
    while !shared.stop.load(Ordering::Relaxed) {
        if shared.reset.swap(false, Ordering::Relaxed) {
            st.reset_traded();
        }
        let target = price();
        // A different price (the chart's arrived, or a new symbol): a new
        // book at its scale.
        if (target - mid).abs() > tick * 50.0 {
            mid = target;
            tick = demo_tick(mid);
            let (b, a) = snap(mid, tick, &mut rnd);
            st.replace(&b, &a);
        }
        // Follow the chart's price: levels the market moved through are
        // taken, and there's always a best bid and ask either side of it.
        mid += (target - mid) * 0.3 + (rnd() - 0.5) * tick;
        let n = (mid / tick).floor() as i64;
        let crossed_bids: Vec<u64> = st.bids.keys().copied().filter(|k| price_of(*k) > at(n, tick)).collect();
        for k in crossed_bids {
            st.set(true, price_of(k), 0.0);
        }
        let crossed_asks: Vec<u64> = st
            .asks
            .keys()
            .copied()
            .filter(|k| price_of(*k) < at(n + 1, tick))
            .collect();
        for k in crossed_asks {
            st.set(false, price_of(k), 0.0);
        }
        for (bid, p) in [(true, at(n, tick)), (false, at(n + 1, tick))] {
            let side = if bid { &st.bids } else { &st.asks };
            if !side.contains_key(&p.to_bits()) {
                let q = size(&mut rnd);
                st.set(bid, p, q);
            }
        }
        for _ in 0..6 {
            let bid = rnd() < 0.5;
            let off = (rnd().powi(2) * 40.0).floor() as i64;
            let p = if bid { at(n - off, tick) } else { at(n + 1 + off, tick) };
            // The best levels are never emptied, so the spread stays tight.
            let q = if off > 0 && rnd() < 0.15 { 0.0 } else { size(&mut rnd) };
            st.set(bid, p, q);
        }
        if rnd() < 0.6 {
            let buy = rnd() < 0.5;
            st.trade(Trade {
                time: provider::now_ms(),
                price: if buy { at(n + 1, tick) } else { at(n, tick) },
                qty: 0.001 + rnd().powi(4) * 2.0,
                side: Some(if buy { Side::Buy } else { Side::Sell }),
            });
        }
        st.heard();
        st.tick(provider::now_ms());
        st.publish(shared, wake, false);
        std::thread::sleep(Duration::from_millis(120));
    }
}

/// A tick size for the made-up book: about a hundred-thousandth of price,
/// rounded to 1, 2 or 5 of a power of ten.
fn demo_tick(price: f64) -> f64 {
    let raw = (price.abs().max(1e-6)) * 1e-5;
    let p = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * p)
        .find(|t| *t >= raw)
        .unwrap_or(p * 10.0)
}
