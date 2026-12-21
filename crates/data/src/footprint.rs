//! Volume footprints: what was bought and sold at each price inside each
//! bar, from the exchange's own trades. Exact or nothing: only exchanges
//! that say which side started each trade, and a bar with a minute missing
//! has no footprint at all.
//!
//! Trades are added up per minute and price tick and kept in the bar cache,
//! so any interval from a minute up and any row size comes out of one
//! download. Past days come from the exchanges' daily files (Binance,
//! Bybit, OKX); today, and Kraken, from their trades API; the minute being
//! traded is asked for every few seconds, carrying on from the last trade's
//! id, so none is missed or counted twice.
//!
//! One [`Footprints`] per chart (or script) that wants them: a thread that
//! works from the newest bar back and publishes as bars complete.

use crate::cache::Cache;
use crate::limits;
use crate::provider::{self, Error, Result, now_ms, num};
use opentern_core::{Bar, Symbol};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MIN: i64 = 60_000;
const DAY: i64 = 86_400_000;
/// A minute is over this long after its end: its last trades are listed.
const SETTLE: i64 = 3_000;
/// What one chart may download: days of files, and pages of trades.
const MAX_BYTES: u64 = 400 * 1024 * 1024;
const MAX_PAGES: usize = 1_500;
/// The most of the cache footprints take.
const MAX_CACHE: i64 = 600 * 1024 * 1024;
/// Minutes missing from a past day that are quicker by the page than by
/// the day's file.
const BY_PAGE: usize = 90;

pub use opentern_core::footprint::{Footprint, Row};

/// What a chart wants: its bars (oldest first) with when each ends, and
/// how many ticks a row is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ask {
    pub bars: Vec<(Bar, i64)>,
    pub ticks: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Loading,
    Ready,
    /// No exchange tells who started this symbol's trades.
    Unsupported,
    Failed(String),
}

/// What's there so far.
#[derive(Clone, Debug)]
pub struct Shot {
    /// Ticks per row, and a row's height in price.
    pub ticks: u32,
    pub size: f64,
    /// By the bars' times; a bar that isn't whole is left out.
    pub bars: Arc<HashMap<i64, Arc<Footprint>>>,
    pub state: State,
    /// Bumped on every change.
    pub version: u64,
}

pub type Wake = Arc<dyn Fn() + Send + Sync>;

struct Shared {
    ask: Mutex<Ask>,
    /// The ask changed, or it's time to stop.
    bell: Condvar,
    shot: Mutex<Arc<Shot>>,
    stop: Arc<AtomicBool>,
    version: AtomicU64,
}

/// Footprints for one symbol; dropping it stops its thread.
pub struct Footprints {
    shared: Arc<Shared>,
    demo: bool,
    pub symbol: String,
}

/// Whether a symbol's exchange gives trades with their side, past and live.
pub fn supported(sym: &Symbol) -> bool {
    Source::of(sym).is_some()
}

/// The price step rows are counted in.
pub fn tick_of(sym: &Symbol) -> f64 {
    if sym.tick_size > 0.0 { sym.tick_size } else { 0.01 }
}

impl Footprints {
    /// `dir`: the cache's folder. `wake` is called when there's more to show.
    pub fn start(sym: &Symbol, dir: PathBuf, demo: bool, wake: Wake) -> Footprints {
        let shared = Arc::new(Shared {
            ask: Mutex::default(),
            bell: Condvar::new(),
            shot: Mutex::new(Arc::new(Shot {
                ticks: 1,
                size: tick_of(sym),
                bars: Arc::default(),
                state: State::Loading,
                version: 0,
            })),
            stop: Arc::new(AtomicBool::new(false)),
            version: AtomicU64::new(0),
        });
        let (s, sym2) = (shared.clone(), sym.clone());
        let _ = std::thread::Builder::new()
            .name("data-footprint".into())
            .spawn(move || run(&sym2, &dir, demo, &s, &wake));
        Footprints {
            shared,
            demo,
            symbol: sym.id.clone(),
        }
    }

    pub fn ask(&self, mut ask: Ask) {
        // Only their times matter (made-up rows follow the bar itself): a
        // price moving in the last one isn't a new question.
        if !self.demo {
            for (b, _) in &mut ask.bars {
                *b = Bar {
                    open: 0.0,
                    high: 0.0,
                    low: 0.0,
                    close: 0.0,
                    quote_volume: None,
                    volume: 0.0,
                    ..*b
                };
            }
        }
        let mut a = self.shared.ask.lock().unwrap_or_else(|e| e.into_inner());
        if *a != ask {
            *a = ask;
            self.shared.bell.notify_all();
        }
    }

    pub fn shot(&self) -> Arc<Shot> {
        self.shared.shot.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for Footprints {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.bell.notify_all();
    }
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn wanted(&self) -> Ask {
        self.ask.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Waits for a new ask, or until it's time to look again.
    fn nap(&self, was: &Ask, d: Duration) {
        let a = self.ask.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self.bell.wait_timeout_while(a, d, |a| *a == *was && !self.stopped());
    }

    fn publish(&self, sym: &Symbol, ticks: u32, bars: HashMap<i64, Arc<Footprint>>, state: State, wake: &Wake) {
        let mut s = self.shot.lock().unwrap_or_else(|e| e.into_inner());
        if s.ticks == ticks && s.state == state && *s.bars == bars {
            return;
        }
        *s = Arc::new(Shot {
            ticks,
            size: tick_of(sym) * ticks as f64,
            bars: Arc::new(bars),
            state,
            version: self.version.fetch_add(1, Ordering::Relaxed) + 1,
        });
        drop(s);
        wake();
    }
}

// ------------------------------------------------------------- a minute

/// Amounts in hundred-millionths, so sums stay exact.
const UNIT: f64 = 1e8;

/// A minute's trades: price in ticks → (bought, sold).
type Minute = BTreeMap<i64, (u128, u128)>;

#[derive(Clone, Copy, Debug)]
struct Trade {
    time: i64,
    price: f64,
    qty: f64,
    buy: bool,
}

fn put(m: &mut Minute, t: &Trade, tick: f64) {
    let e = m.entry((t.price / tick).round() as i64).or_default();
    let q = (t.qty * UNIT).round().max(0.0) as u128;
    if t.buy {
        e.0 += q;
    } else {
        e.1 += q;
    }
}

fn varint(out: &mut Vec<u8>, mut v: u128) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn unvarint(b: &mut &[u8]) -> Option<u128> {
    let mut v = 0u128;
    for shift in (0..126).step_by(7) {
        let (x, rest) = b.split_first()?;
        *b = rest;
        v |= ((x & 0x7f) as u128) << shift;
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// The tick it was counted in, then each row: how far up from the last,
/// bought, sold.
fn pack(m: &Minute, tick: f64) -> Vec<u8> {
    let mut out = tick.to_le_bytes().to_vec();
    let mut last = 0i64;
    for (at, (b, s)) in m {
        let d = at - last;
        varint(&mut out, ((d << 1) ^ (d >> 63)) as u64 as u128);
        varint(&mut out, *b);
        varint(&mut out, *s);
        last = *at;
    }
    out
}

/// None for one counted in another tick (the exchange changed it), or
/// damaged: it's downloaded again.
fn unpack(b: &[u8], tick: f64, mut row: impl FnMut(i64, u128, u128)) -> Option<()> {
    let (head, mut rest) = b.split_at_checked(8)?;
    if f64::from_le_bytes(head.try_into().ok()?) != tick {
        return None;
    }
    let mut at = 0i64;
    while !rest.is_empty() {
        let z = unvarint(&mut rest)? as u64;
        at = at.checked_add((z >> 1) as i64 ^ -((z & 1) as i64))?;
        let (b, s) = (unvarint(&mut rest)?, unvarint(&mut rest)?);
        row(at, b, s);
    }
    Some(())
}

/// Adds a minute's rows to a bar's, `ticks` to a row.
fn add(bar: &mut Minute, at: i64, b: u128, s: u128, ticks: u32) {
    let e = bar.entry(at.div_euclid(ticks.max(1) as i64)).or_default();
    e.0 += b;
    e.1 += s;
}

fn finish(bar: &Minute) -> Footprint {
    Footprint {
        rows: bar
            .iter()
            .map(|(at, (b, s))| Row {
                at: *at,
                buy: *b as f64 / UNIT,
                sell: *s as f64 / UNIT,
            })
            .collect(),
    }
}

// ------------------------------------------------------------- exchanges

#[derive(Clone, Copy, Debug, PartialEq)]
enum Venue {
    Binance,
    Bybit,
    Okx,
    Kraken,
}

/// Where the next trade carries on: from a time, or after a trade.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cursor {
    time: i64,
    id: Option<u64>,
    /// Kraken pages by time (ns), and lists the last page's last trade
    /// again: `id` tells them apart.
    since: u64,
}

impl Cursor {
    fn at(time: i64) -> Cursor {
        Cursor {
            time,
            id: None,
            since: (time.max(1) as u64).saturating_mul(1_000_000) - 1,
        }
    }
}

struct Source {
    venue: Venue,
    pair: String,
    perp: bool,
    /// Coins per contract (OKX's perpetuals), once asked for.
    coins: Option<f64>,
    agent: provider::Shared,
    /// Bybit: the trades the last page listed.
    seen: HashSet<String>,
}

/// Why trades didn't come.
enum Miss {
    /// The exchange doesn't list them (yet).
    None,
    Err(Error),
}

impl From<Error> for Miss {
    fn from(e: Error) -> Miss {
        Miss::Err(e)
    }
}

/// A day's file: where, and the time it covers.
struct File {
    url: String,
    from: i64,
    to: i64,
}

impl Source {
    fn of(sym: &Symbol) -> Option<Source> {
        if opentern_core::oi_perp(&sym.id).is_some() {
            return None;
        }
        let (venue, pair) = match sym.exchange() {
            "BINANCE" => (Venue::Binance, crate::binance::pair(sym).to_string()),
            "BYBIT" => (Venue::Bybit, crate::binance::pair(sym).to_string()),
            "OKX" => (Venue::Okx, crate::okx::inst_id(sym)),
            "KRAKEN" if !crate::binance::is_perp(sym) => (Venue::Kraken, crate::kraken::pairs(sym).0),
            _ => return None,
        };
        // Pairs go into addresses: nothing but letters and digits.
        if pair.is_empty() || !pair.chars().all(|c| c.is_alphanumeric() || c == '-') {
            return None;
        }
        Some(Source {
            venue,
            pair,
            perp: crate::binance::is_perp(sym),
            coins: None,
            agent: provider::Shared,
            seen: HashSet::new(),
        })
    }

    /// The day file with minute `t` in it, when the exchange makes them.
    fn file(&self, t: i64) -> Option<File> {
        // OKX's days run on Hong Kong time.
        let shift = if self.venue == Venue::Okx { 8 * 3_600_000 } else { 0 };
        let from = (t + shift).div_euclid(DAY) * DAY - shift;
        let date = jiff::Timestamp::from_millisecond(from + shift).ok()?;
        let day = date.to_zoned(jiff::tz::TimeZone::UTC).strftime("%Y-%m-%d").to_string();
        let p = &self.pair;
        let url = match (self.venue, self.perp) {
            (Venue::Binance, perp) => {
                let kind = if perp { "futures/um" } else { "spot" };
                format!("https://data.binance.vision/data/{kind}/daily/aggTrades/{p}/{p}-aggTrades-{day}.zip")
            }
            (Venue::Bybit, true) => format!("https://public.bybit.com/trading/{p}/{p}{day}.csv.gz"),
            (Venue::Bybit, false) => format!("https://public.bybit.com/spot/{p}/{p}_{day}.csv.gz"),
            (Venue::Okx, _) => format!(
                "https://static.okx.com/cdn/okex/traderecords/trades/daily/{}/{p}-trades-{day}.zip",
                day.replace('-', "")
            ),
            (Venue::Kraken, _) => return None,
        };
        Some(File {
            url,
            from,
            to: from + DAY,
        })
    }

    /// How often the minute being traded is asked for: well inside each
    /// exchange's limits with a few charts open.
    fn every(&self) -> Duration {
        Duration::from_millis(match (self.venue, self.perp) {
            (Venue::Binance, false) => 1_500,
            (Venue::Binance, true) => 4_000,
            (Venue::Bybit, false) => 1_000,
            (Venue::Bybit, true) | (Venue::Okx, _) => 2_000,
            (Venue::Kraken, _) => 5_000,
        })
    }

    /// The most minutes fetched by the page before they're saved and
    /// shown: Binance's perpetuals allow 2 pages a second, and a busy hour
    /// of them is over a minute's paging.
    fn span(&self) -> i64 {
        if self.venue == Venue::Binance && self.perp {
            10 * MIN
        } else {
            60 * MIN
        }
    }

    /// Coins in one unit of size.
    fn coins(&mut self) -> Result<f64> {
        if self.venue != Venue::Okx || !self.perp {
            return Ok(1.0);
        }
        if self.coins.is_none() {
            self.coins = Some(crate::book::okx_contract(&self.pair)?);
        }
        Ok(self.coins.unwrap_or(1.0))
    }

    /// Every trade from `from` up to time `to`, in any order; returns where
    /// to carry on. `pages` is what's left to spend.
    fn trades(
        &mut self,
        from: Cursor,
        to: i64,
        pages: &mut usize,
        sink: &mut dyn FnMut(Trade),
    ) -> std::result::Result<Cursor, Miss> {
        let coins = self.coins()?;
        let mut at = from;
        let mut top = from.id;
        // OKX lists backwards: the trade its next page comes before.
        let mut before: Option<u64> = None;
        loop {
            if *pages == 0 {
                return Err(Miss::None);
            }
            *pages -= 1;
            match self.venue {
                Venue::Binance => {
                    let end = (at.time + 3_600_000 - 1).min(to - 1);
                    let q = match at.id {
                        Some(id) => format!("fromId={}", id + 1),
                        None => format!("startTime={}&endTime={end}", at.time),
                    };
                    let p = &self.pair;
                    let v = if self.perp {
                        // 20 of the 2,400 a minute each.
                        std::thread::sleep(Duration::from_millis(500));
                        crate::binance::get_futures(
                            &self.agent,
                            &format!("/fapi/v1/aggTrades?symbol={p}&{q}&limit=1000"),
                        )?
                    } else {
                        crate::binance::get(&self.agent, &format!("/api/v3/aggTrades?symbol={p}&{q}&limit=1000"))?
                    };
                    let rows = v.as_array().ok_or_else(odd)?;
                    for r in rows {
                        let (t, id) = (r["T"].as_i64().ok_or_else(odd)?, r["a"].as_u64().ok_or_else(odd)?);
                        if t >= to {
                            return Ok(at);
                        }
                        sink(Trade {
                            time: t,
                            price: num(&r["p"]).ok_or_else(odd)?,
                            qty: num(&r["q"]).ok_or_else(odd)?,
                            buy: !r["m"].as_bool().ok_or_else(odd)?,
                        });
                        at.time = t;
                        at.id = Some(id);
                    }
                    if rows.is_empty() && at.id.is_none() {
                        // A quiet hour.
                        if end + 1 >= to.min(now_ms()) {
                            return Ok(at);
                        }
                        at.time = end + 1;
                    } else if rows.len() < 1000 && q.starts_with("from") {
                        return Ok(at);
                    }
                }
                Venue::Kraken => {
                    let since = at.since;
                    let url = format!(
                        "https://api.kraken.com/0/public/Trades?pair={}&since={since}&count=1000",
                        self.pair
                    );
                    let v = provider::get_json(&self.agent, &url)?;
                    let res = v["result"].as_object().ok_or_else(odd)?;
                    let rows = res.iter().find(|(k, _)| *k != "last").and_then(|(_, r)| r.as_array());
                    let rows = rows.ok_or_else(odd)?;
                    for r in rows {
                        let t = (r[2].as_f64().ok_or_else(odd)? * 1000.0) as i64;
                        let id = r[6].as_u64().ok_or_else(odd)?;
                        if at.id.is_some_and(|last| id <= last) {
                            continue;
                        }
                        if t >= to {
                            return Ok(at);
                        }
                        at.id = Some(id);
                        sink(Trade {
                            time: t,
                            price: num(&r[0]).ok_or_else(odd)?,
                            qty: num(&r[1]).ok_or_else(odd)?,
                            buy: r[3].as_str() == Some("b"),
                        });
                    }
                    let last = res.get("last").and_then(|l| l.as_str()).and_then(|l| l.parse().ok());
                    if rows.is_empty() {
                        return Ok(at);
                    }
                    at.since = last.ok_or_else(odd)?;
                    if rows.len() < 1000 {
                        return Ok(at);
                    }
                }
                Venue::Okx => {
                    let page = match before {
                        Some(id) => format!("&type=1&after={id}"),
                        None if to < now_ms() => format!("&type=2&after={to}"),
                        None => String::new(),
                    };
                    let path = format!("/api/v5/market/history-trades?instId={}&limit=100{page}", self.pair);
                    let v = crate::okx::Okx::default().get(&path)?;
                    let rows = v["data"].as_array().ok_or_else(odd)?;
                    let mut done = rows.is_empty();
                    for r in rows {
                        let id = num(&r["tradeId"]).ok_or_else(odd)? as u64;
                        let t = num(&r["ts"]).ok_or_else(odd)? as i64;
                        if t < from.time || from.id.is_some_and(|f| id <= f) {
                            done = true;
                            break;
                        }
                        top = top.max(Some(id));
                        before = Some(id);
                        if t < to {
                            sink(Trade {
                                time: t,
                                price: num(&r["px"]).ok_or_else(odd)?,
                                qty: num(&r["sz"]).ok_or_else(odd)? * coins,
                                buy: r["side"].as_str() == Some("buy"),
                            });
                        }
                    }
                    if done {
                        return Ok(Cursor { id: top, ..from });
                    }
                }
                Venue::Bybit => {
                    // Only the latest trades are listed: enough for the
                    // minute being traded, asked for often.
                    let (cat, n) = if self.perp { ("linear", 1000) } else { ("spot", 60) };
                    let url = format!(
                        "https://api.bybit.com/v5/market/recent-trade?category={cat}&symbol={}&limit={n}",
                        self.pair
                    );
                    let v = provider::get_json(&self.agent, &url)?;
                    let rows = v["result"]["list"].as_array().ok_or_else(odd)?;
                    let mut page = HashSet::with_capacity(rows.len());
                    let mut oldest = i64::MAX;
                    let mut fresh = Vec::new();
                    for r in rows {
                        let id = r["execId"].as_str().ok_or_else(odd)?.to_string();
                        let t = num(&r["time"]).ok_or_else(odd)? as i64;
                        oldest = oldest.min(t);
                        if t >= from.time && (to != i64::MAX || !self.seen.contains(&id)) {
                            fresh.push(Trade {
                                time: t,
                                price: num(&r["price"]).ok_or_else(odd)?,
                                qty: num(&r["size"]).ok_or_else(odd)?,
                                buy: r["side"].as_str() == Some("Buy"),
                            });
                        }
                        page.insert(id);
                    }
                    // It has to reach back to what's known, or some between
                    // are missing.
                    let past = to != i64::MAX;
                    let joined = oldest < from.time || (!past && page.iter().any(|id| self.seen.contains(id)));
                    if !past {
                        self.seen = if joined { page } else { HashSet::new() };
                    }
                    if !joined {
                        return Err(Miss::None);
                    }
                    fresh.into_iter().filter(|t| t.time < to).for_each(sink);
                    return Ok(from);
                }
            }
        }
    }

    /// Reads a day's file into `sink`. Returns what it weighed; `room` is
    /// the most it may.
    fn read_file(
        &mut self,
        f: &File,
        room: u64,
        stop: &AtomicBool,
        sink: &mut dyn FnMut(Trade),
    ) -> std::result::Result<u64, Miss> {
        let coins = self.coins()?;
        let (size, body) = match provider::download(&f.url)? {
            Some(d) => d,
            None => return Err(Miss::None),
        };
        if size > room {
            return Err(Miss::None);
        }
        let mut body = BufReader::with_capacity(1 << 16, body);
        let inner: Box<dyn Read> = if f.url.ends_with(".zip") {
            zip_entry(&mut body)?;
            Box::new(flate2::bufread::DeflateDecoder::new(body))
        } else {
            Box::new(flate2::bufread::MultiGzDecoder::new(body))
        };
        let mut lines = BufReader::with_capacity(1 << 16, inner);
        let mut line = String::new();
        let mut n = 0u32;
        loop {
            line.clear();
            // A file cut short fails here (the packing says where it ends).
            if lines.read_line(&mut line).map_err(|_| Error::Offline)? == 0 {
                return Ok(size);
            }
            n += 1;
            if n.is_multiple_of(4096) && stop.load(Ordering::Relaxed) {
                return Err(Miss::Err(Error::Down(limits::STOPPED.into())));
            }
            match self.line(&line, coins) {
                Some(t) => sink(t),
                // The column names.
                None if n == 1 => {}
                None => return Err(odd().into()),
            }
        }
    }

    /// One line of a day's file.
    fn line(&self, line: &str, coins: f64) -> Option<Trade> {
        let mut c = [""; 8];
        for (k, v) in line.trim_end().split(',').take(8).enumerate() {
            c[k] = v;
        }
        let f = |k: usize| c[k].parse::<f64>().ok().filter(|v| v.is_finite());
        let side = |k: usize| match c[k] {
            "buy" | "Buy" => Some(true),
            "sell" | "Sell" => Some(false),
            _ => None,
        };
        Some(match (self.venue, self.perp) {
            (Venue::Binance, _) => Trade {
                // Spot files count in millionths of a second since 2025.
                time: c[5]
                    .parse::<i64>()
                    .ok()
                    .map(|t| if t > 100_000_000_000_000 { t / 1000 } else { t })?,
                price: f(1)?,
                qty: f(2)?,
                buy: match c[6] {
                    "true" | "True" => false,
                    "false" | "False" => true,
                    _ => return None,
                },
            },
            (Venue::Bybit, true) => Trade {
                time: (f(0)? * 1000.0) as i64,
                price: f(4)?,
                qty: f(3)?,
                buy: side(2)?,
            },
            (Venue::Bybit, false) => Trade {
                time: c[1].parse().ok()?,
                price: f(2)?,
                qty: f(3)?,
                buy: side(4)?,
            },
            (Venue::Okx, _) => Trade {
                time: c[5].parse().ok()?,
                price: f(3)?,
                qty: f(4)? * coins,
                buy: side(2)?,
            },
            (Venue::Kraken, _) => return None,
        })
    }
}

fn odd() -> Error {
    Error::Bad("Unexpected reply from the data service.".into())
}

/// Reads past a zip's first entry's header (these files hold one, packed
/// the usual way).
fn zip_entry(r: &mut impl Read) -> Result<()> {
    let mut h = [0u8; 30];
    r.read_exact(&mut h).map_err(|_| Error::Offline)?;
    if h[..4] != *b"PK\x03\x04" || h[8..10] != [8, 0] {
        return Err(odd());
    }
    let n = u16::from_le_bytes([h[26], h[27]]) as u64 + u16::from_le_bytes([h[28], h[29]]) as u64;
    let skipped = std::io::copy(&mut r.take(n), &mut std::io::sink()).map_err(|_| Error::Offline)?;
    if skipped == n { Ok(()) } else { Err(Error::Offline) }
}

// ---------------------------------------------------------------- the thread

/// The minute being traded, and ones since that aren't in the cache yet.
struct Tail {
    start: i64,
    cursor: Cursor,
    minutes: BTreeMap<i64, Minute>,
}

impl Tail {
    fn new(start: i64) -> Tail {
        Tail {
            start,
            cursor: Cursor::at(start),
            minutes: BTreeMap::new(),
        }
    }
}

/// One download at a time per symbol: a second chart waits, then finds it
/// in the cache.
fn turn(sym: &str) -> Arc<Mutex<()>> {
    static TURNS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut m = TURNS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    m.entry(sym.to_string()).or_default().clone()
}

fn floor(t: i64) -> i64 {
    t.div_euclid(MIN) * MIN
}

fn run(sym: &Symbol, dir: &std::path::Path, demo: bool, sh: &Shared, wake: &Wake) {
    limits::set_cancel(sh.stop.clone());
    let source = Source::of(sym);
    let (Some(mut src), Ok(cache)) = (source, Cache::open(dir)) else {
        sh.publish(sym, 1, HashMap::new(), State::Unsupported, wake);
        return;
    };
    if !demo {
        static TRIM: std::sync::Once = std::sync::Once::new();
        TRIM.call_once(|| {
            let _ = cache.trim_prints(MAX_CACHE);
        });
    }
    let tick = tick_of(sym);
    let turn = turn(&sym.id);
    // Whole bars at this row size; the one forming, up to its last whole
    // minute: bar → (up to, rows).
    let mut have: HashMap<i64, Arc<Footprint>> = HashMap::new();
    let mut part: HashMap<i64, (i64, Minute)> = HashMap::new();
    let mut ticks = 0;
    let mut tail: Option<Tail> = None;
    // Minutes the exchange doesn't list, and when to ask again.
    let mut absent: HashMap<i64, Instant> = HashMap::new();
    let (mut bytes, mut pages) = (MAX_BYTES, MAX_PAGES);
    // When the minute being traded was last asked for (never yet: `None`;
    // not `now - 1h`, which panics on Windows and macOS in the computer's
    // first hour, issue #147).
    let mut asked: Option<Instant> = None;
    let since = |a: Option<Instant>| a.map_or(Duration::MAX, |a| a.elapsed());
    let mut oldest = i64::MAX;
    while !sh.stopped() {
        let ask = sh.wanted();
        if ask.bars.is_empty() || ask.ticks == 0 {
            sh.nap(&ask, Duration::from_secs(3600));
            continue;
        }
        if ask.ticks != ticks {
            have.clear();
            part.clear();
            ticks = ask.ticks;
        }
        // Scrolled further back: that's another look, with its own spending.
        if ask.bars[0].0.time < oldest {
            oldest = ask.bars[0].0.time;
            (bytes, pages) = (MAX_BYTES, MAX_PAGES);
        }
        if demo {
            let bars = ask.bars.iter();
            let made = bars
                .map(|(b, _)| (b.time, Arc::new(demo_rows(b, tick, ticks))))
                .collect();
            sh.publish(sym, ticks, made, State::Ready, wake);
            sh.nap(&ask, Duration::from_secs(3600));
            continue;
        }
        let now = now_ms();
        // What's on screen includes now: its trades are followed.
        let live = ask.bars.last().is_some_and(|(_, end)| *end > now);
        let mut trouble = None;
        if !live || since(asked) > Duration::from_secs(120) {
            tail = None;
        }
        if live && since(asked) >= src.every() {
            asked = Some(Instant::now());
            let t = tail.get_or_insert_with(|| Tail::new(floor(now)));
            let mut got: Vec<Trade> = Vec::new();
            let mut few = 200;
            match src.trades(t.cursor, i64::MAX, &mut few, &mut |x| got.push(x)) {
                Ok(c) => {
                    t.cursor = c;
                    for x in got {
                        put(t.minutes.entry(floor(x.time).max(t.start)).or_default(), &x, tick);
                    }
                    // Minutes that were over when it asked are whole.
                    let over = floor(now - SETTLE);
                    let mut done = Vec::new();
                    let mut m = t.start;
                    while m < over {
                        done.push((m, pack(&t.minutes.remove(&m).unwrap_or_default(), tick)));
                        m += MIN;
                    }
                    t.start = m;
                    let _ = cache.save_prints(&sym.id, &done);
                }
                // Some were missed: from the next whole minute on.
                Err(Miss::None) => tail = Some(Tail::new(floor(now_ms()) + MIN)),
                Err(Miss::Err(e)) => {
                    // Half a page may have come in: this minute starts over.
                    trouble = Some(e);
                    src.seen.clear();
                    let start = t.start;
                    tail = Some(Tail::new(start));
                }
            }
        }
        let over = floor(now - SETTLE);
        let until = tail.as_ref().map_or(over, |t| t.start.min(over));
        part.retain(|t, _| ask.bars.iter().any(|(b, end)| b.time == *t && *end > until));
        // Newest first: the bars that are whole, and the newest minutes
        // missing from the rest.
        let mut missing: Vec<i64> = Vec::new();
        let mut seen: i64 = 0;
        for (b, end) in ask.bars.iter().rev() {
            if have.contains_key(&b.time) {
                continue;
            }
            let (from, to) = (floor(b.time), (*end).min(until));
            // Bars shorter than a minute have none; a week's is too much
            // to download.
            if !(MIN..=DAY).contains(&(end - b.time)) || from != b.time {
                continue;
            }
            let forming = *end > until;
            let (mut at, mut rows) = part.remove(&b.time).unwrap_or((from, Minute::new()));
            let stored = cache.prints(&sym.id, at, to).unwrap_or_default();
            let mut whole = true;
            let mut next = at;
            for (t, blob) in stored {
                let mut m = Vec::new();
                if unpack(&blob, tick, |p, b, s| m.push((p, b, s))).is_none() {
                    continue;
                }
                while next < t {
                    missing.push(next);
                    next += MIN;
                    whole = false;
                }
                for (p, b, s) in m {
                    add(&mut rows, p, b, s, ticks);
                }
                next = t + MIN;
            }
            while next < to {
                missing.push(next);
                next += MIN;
                whole = false;
            }
            if whole {
                at = to.max(at);
                if forming {
                    part.insert(b.time, (at, rows));
                } else {
                    have.insert(b.time, Arc::new(finish(&rows)));
                }
            }
            // Enough to be getting on with: the newest are fetched first.
            seen += to - from;
            if sh.stopped() || (missing.len() > 2_000 && seen > 2 * DAY) {
                break;
            }
        }
        let due = |t: &i64| absent.get(t).is_none_or(|i| i.elapsed() > Duration::from_secs(600));
        missing.retain(due);
        missing.sort_unstable_by(|a, b| b.cmp(a));
        // The forming bar: its whole minutes and the one being traded.
        let mut shown: HashMap<i64, Arc<Footprint>> = HashMap::new();
        for (b, _) in &ask.bars {
            if let Some(f) = have.get(&b.time) {
                shown.insert(b.time, f.clone());
            }
        }
        for (t, (at, rows)) in &part {
            let Some(tl) = tail.as_ref().filter(|tl| *at >= tl.start) else {
                continue;
            };
            let mut rows = rows.clone();
            let end = ask.bars.iter().find(|(b, _)| b.time == *t).map_or(0, |(_, e)| *e);
            for (_, m) in tl.minutes.range(*at..end.max(*at)) {
                for (p, (b, s)) in m {
                    add(&mut rows, *p, *b, *s, ticks);
                }
            }
            shown.insert(*t, Arc::new(finish(&rows)));
        }
        let state = match &trouble {
            Some(e) => State::Failed(e.to_string()),
            None if missing.is_empty() || pages == 0 => State::Ready,
            None => State::Loading,
        };
        sh.publish(sym, ticks, shown, state, wake);
        let Some(&newest) = missing.first() else {
            let rest = src.every().saturating_sub(since(asked)).max(Duration::from_millis(50));
            sh.nap(&ask, if live { rest } else { Duration::from_secs(600) });
            continue;
        };
        if pages == 0 || trouble.is_some() {
            sh.nap(&ask, Duration::from_secs(if trouble.is_some() { 10 } else { 600 }));
            continue;
        }
        let _one = turn.lock().unwrap_or_else(|e| e.into_inner());
        // Another chart may have fetched it while this one waited.
        if cache.prints(&sym.id, newest, newest + MIN).is_ok_and(|p| !p.is_empty())
            && cache
                .prints(&sym.id, newest, newest + MIN)
                .is_ok_and(|p| unpack(&p[0].1, tick, |_, _, _| {}).is_some())
        {
            continue;
        }
        let r = fetch(
            &mut src,
            &cache,
            sym,
            &missing,
            tick,
            (&mut bytes, &mut pages),
            &sh.stop,
        );
        match r {
            Ok(()) => {}
            Err((Miss::None, from, to)) => {
                for t in missing.iter().filter(|t| (from..to).contains(*t)) {
                    absent.insert(*t, Instant::now());
                }
            }
            Err((Miss::Err(_), ..)) if sh.stopped() => return,
            Err((Miss::Err(e), ..)) => {
                let shot = sh.shot.lock().unwrap_or_else(|e| e.into_inner()).clone();
                sh.publish(sym, ticks, (*shot.bars).clone(), State::Failed(e.to_string()), wake);
                drop(_one);
                sh.nap(&ask, Duration::from_secs(10));
            }
        }
    }
}

/// Downloads the newest missing minutes (and their neighbours) into the
/// cache: the day's file when much of a past day is missing, else up to an
/// hour by the page. An error says which time it was about.
fn fetch(
    src: &mut Source,
    cache: &Cache,
    sym: &Symbol,
    missing: &[i64],
    tick: f64,
    (bytes, pages): (&mut u64, &mut usize),
    stop: &AtomicBool,
) -> std::result::Result<(), (Miss, i64, i64)> {
    let newest = missing[0];
    let now = now_ms();
    if let Some(f) = src.file(newest)
        && f.to <= now
        && (missing.iter().filter(|t| **t >= f.from).count() > BY_PAGE || src.venue == Venue::Bybit)
    {
        let n = ((f.to - f.from) / MIN) as usize;
        let mut day: Vec<Minute> = vec![Minute::new(); n];
        let r = src.read_file(&f, *bytes, stop, &mut |t| {
            // A trade on the stroke of midnight can be in either file.
            let k = ((t.time - f.from).div_euclid(MIN)).clamp(0, n as i64 - 1) as usize;
            put(&mut day[k], &t, tick);
        });
        match r {
            Ok(size) => {
                *bytes = bytes.saturating_sub(size);
                let rows: Vec<(i64, Vec<u8>)> = day
                    .iter()
                    .enumerate()
                    .map(|(k, m)| (f.from + k as i64 * MIN, pack(m, tick)))
                    .collect();
                let _ = cache.save_prints(&sym.id, &rows);
                return Ok(());
            }
            // Not out yet (yesterday's, for a few hours), or too big.
            Err(Miss::None) if src.venue != Venue::Bybit && now - f.to < 2 * DAY => {}
            Err(e) => return Err((e, f.from, f.to)),
        }
    }
    // The run of missing minutes that ends at the newest.
    let mut from = newest;
    for t in &missing[1..] {
        if *t != from - MIN || newest - *t >= src.span() {
            break;
        }
        from = *t;
    }
    let to = newest + MIN;
    let mut got: BTreeMap<i64, Minute> = BTreeMap::new();
    src.trades(Cursor::at(from), to, pages, &mut |t| {
        put(got.entry(floor(t.time)).or_default(), &t, tick);
    })
    .map_err(|e| (e, from, to))?;
    let rows: Vec<(i64, Vec<u8>)> = (0..(to - from) / MIN)
        .map(|k| from + k * MIN)
        .map(|t| (t, pack(&got.remove(&t).unwrap_or_default(), tick)))
        .collect();
    let _ = cache.save_prints(&sym.id, &rows);
    Ok(())
}

/// Demo mode's made-up rows: a bar's volume over its range, most of it in
/// the middle, the same each time.
fn demo_rows(b: &Bar, tick: f64, ticks: u32) -> Footprint {
    let size = tick * ticks as f64;
    let (lo, hi) = ((b.low / size).floor() as i64, (b.high / size).floor() as i64);
    if !b.volume.is_finite() || !(0..5_000).contains(&(hi - lo)) {
        return Footprint::default();
    }
    let mut seed = b.time as u64 ^ 0x9E37_79B9_7F4A_7C15;
    let mut roll = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let mid = (hi + lo) as f64 / 2.0;
    let half = (hi - lo) as f64 / 2.0 + 1.0;
    let lean = if b.close >= b.open { 0.56 } else { 0.44 };
    let raw: Vec<(i64, f64, f64)> = (lo..=hi)
        .map(|at| {
            let w = (1.0 - (at as f64 - mid).abs() / half) * (0.3 + roll());
            let up = (lean + 0.5 * (roll() - 0.5)).clamp(0.02, 0.98);
            (at, w * up, w * (1.0 - up))
        })
        .collect();
    let all: f64 = raw.iter().map(|r| r.1 + r.2).sum();
    let k = if all > 0.0 { b.volume / all } else { 0.0 };
    Footprint {
        rows: raw
            .into_iter()
            .map(|(at, u, d)| Row {
                at,
                buy: u * k,
                sell: d * k,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minutes_pack_exactly() {
        let mut m = Minute::new();
        for (p, q, buy) in [
            (45091.85, 0.0213, true),
            (45091.85, 0.00013, false),
            (45090.01, 1e12, true),
        ] {
            let (time, price, qty) = (0, p, q);
            put(&mut m, &Trade { time, price, qty, buy }, 0.01);
        }
        let blob = pack(&m, 0.01);
        let mut back = Minute::new();
        unpack(&blob, 0.01, |at, b, s| add(&mut back, at, b, s, 1)).unwrap();
        assert_eq!(back, m);
        assert_eq!(back[&4509185], (2_130_000, 13_000));
        // Another tick, or cut short: not used.
        assert!(unpack(&blob, 0.1, |_, _, _| {}).is_none());
        assert!(unpack(&blob[..blob.len() - 1], 0.01, |_, _, _| {}).is_none());
        assert!(unpack(&[1, 2], 0.01, |_, _, _| {}).is_none());
        // 100 ticks to a row: both prices' rows.
        let mut rows = Minute::new();
        unpack(&blob, 0.01, |at, b, s| add(&mut rows, at, b, s, 100)).unwrap();
        assert_eq!(rows.keys().copied().collect::<Vec<_>>(), [45090, 45091]);
    }

    #[test]
    fn every_exchanges_files_read() {
        let src = |id: &str| Source::of(&Symbol::bare(id)).unwrap();
        let t = 1_797_465_609_951; // 17 Dec 2026
        for (id, line, time, price, qty, buy, url) in [
            (
                "BINANCE:BTCUSDT",
                "205003439,0.00977200,0.95900000,291307527,291307527,1797465609951543,False,True",
                t,
                0.009772,
                0.959,
                true,
                "https://data.binance.vision/data/spot/daily/aggTrades/BTCUSDT/BTCUSDT-aggTrades-2026-12-17.zip",
            ),
            (
                "BINANCE:ATOMUSDT.P",
                "356169809,0.927,136.73,887025448,887025449,1797465603198,true",
                1_797_465_603_198,
                0.927,
                136.73,
                false,
                "https://data.binance.vision/data/futures/um/daily/aggTrades/ATOMUSDT/ATOMUSDT-aggTrades-2026-12-17.zip",
            ),
            (
                "BYBIT:ATOMUSDT.P",
                "1797465602.0243,ATOMUSDT,Sell,85.8,0.9260,ZeroMinusTick,de3b2ab7,7.9e+09,85.8,79.4508,0",
                1_797_465_602_024,
                0.926,
                85.8,
                false,
                "https://public.bybit.com/trading/ATOMUSDT/ATOMUSDT2026-12-17.csv.gz",
            ),
            (
                "BYBIT:ATOMUSDT",
                "1,1797465654021,0.929,295.85,buy,0",
                1_797_465_654_021,
                0.929,
                295.85,
                true,
                "https://public.bybit.com/spot/ATOMUSDT/ATOMUSDT_2026-12-17.csv.gz",
            ),
            (
                "OKX:ATOMUSDT",
                "ATOM-USDT,71822652,buy,0.929,2.9e-05,1797523199677,0",
                1_797_523_199_677,
                0.929,
                2.9e-5,
                true,
                "https://static.okx.com/cdn/okex/traderecords/trades/daily/20261217/ATOM-USDT-trades-2026-12-17.zip",
            ),
        ] {
            let s = src(id);
            let x = s.line(line, 1.0).unwrap_or_else(|| panic!("{id}"));
            assert_eq!((x.time, x.price, x.qty, x.buy), (time, price, qty, buy), "{id}");
            let f = s.file(time).unwrap();
            assert_eq!(f.url, url);
            assert!((f.from..f.to).contains(&time), "{id}");
        }
        assert!(
            src("BINANCE:BTCUSDT")
                .line("agg_trade_id,price,quantity", 1.0)
                .is_none()
        );
        // OKX's day starts at 16:00 UTC the day before.
        let f = src("OKX:ATOMUSDT").file(1_797_436_800_139).unwrap();
        assert_eq!(f.from, 1_797_436_800_000);
        assert!(f.url.ends_with("2026-12-17.zip"));
        assert!(src("KRAKEN:BTCUSD").file(t).is_none());
    }

    #[test]
    fn only_where_trades_say_their_side() {
        for id in ["NASDAQ:AAPL", "NSE:TCS", "FX:EURUSD", "COINBASE:BTCUSD", "BINANCE:../x"] {
            assert!(!supported(&Symbol::bare(id)), "{id}");
        }
    }

    #[test]
    fn made_up_rows_add_up_to_the_bar() {
        let b = Bar {
            time: 1_000,
            open: 10.0,
            high: 10.5,
            low: 9.75,
            close: 10.2,
            quote_volume: None,
            volume: 300.0,
        };
        let f = demo_rows(&b, 0.01, 5);
        assert!((f.buy() + f.sell() - 300.0).abs() < 1e-6);
        assert_eq!(f, demo_rows(&b, 0.01, 5));
        assert_eq!((f.rows[0].at, f.rows.last().unwrap().at), (195, 210));
    }
}
