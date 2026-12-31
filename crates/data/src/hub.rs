//! The data hub: the UI sends requests, and background threads answer with
//! events. One session thread per symbol and interval on show, whatever
//! shows it (cache first, then network, then the live stream, reconnecting
//! as needed; `shared.rs`), one thread for watchlist quotes, one for symbol
//! search. Nothing here blocks the UI.

use crate::binance::Binance;
use crate::cache::Cache;
pub use crate::creds::Credentials;
use crate::creds::{Market, Source};
use crate::demo::{self, Demo};
use crate::provider::{Error, Live, Provider};
use crate::resample;
use crate::shared::{Shape, Shared, State};
use crate::yahoo::Yahoo;
use crossbeam_channel::{Receiver, Sender, unbounded};
use jiff::tz::TimeZone;
use opentern_core::{Bar, SearchFilter, Symbol, Timeframe};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

/// Bars shown when a chart opens; more load as you scroll back.
const INITIAL: usize = 5000;
/// Base bars fetched at most for a resampled interval.
const MAX_BASE: usize = 40_000;
/// The same for a one-off fetch (`Request::Fetch`: scripts' feeds, the
/// bar magnifier's lower timeframe, which TradingView lets reach 200,000
/// bars). Refreshes take only the newest from the provider; the rest is
/// the cache's.
const FETCH_MAX_BASE: usize = 200_000;
/// Bars per "load more" step.
const MORE: usize = 5000;

pub type Waker = Arc<dyn Fn() + Send + Sync>;

pub enum Request {
    Open {
        chart: u64,
        symbol: Symbol,
        tf: Timeframe,
        /// US stocks on Yahoo: pre- and after-hours bars too.
        ext: bool,
    },
    /// Load older history for a chart.
    More {
        chart: u64,
    },
    Close {
        chart: u64,
    },
    /// Follow last price and change for these symbols (replaces the list).
    Quotes {
        symbols: Vec<Symbol>,
    },
    /// `filter` narrows it: the matches it lets through come back, up to
    /// the usual number.
    Search {
        seq: u64,
        query: String,
        filter: SearchFilter,
    },
    /// Keys for the providers that need an account (from the keychain).
    Credentials(Credentials),
    /// Price and previous close once, for symbol search's rows; answered
    /// in parts (`Event::Peek`) as each source replies.
    Peek {
        seq: u64,
        symbols: Vec<Symbol>,
    },
    /// One-off history, no streaming (screener, portfolio backtests, other
    /// symbols in `request.security`): the latest `count` bars.
    Fetch {
        seq: u64,
        symbol: Symbol,
        tf: Timeframe,
        count: usize,
        like: Like,
    },
    /// One stretch of the past, from the bar holding `from` up to `to` (ms),
    /// answered as a `Fetch` is: a replay's shorter candles. A few bars from
    /// before it come too, where there are any. (`ext`: extended hours.)
    Stretch {
        seq: u64,
        symbol: Symbol,
        tf: Timeframe,
        from: i64,
        to: i64,
        ext: bool,
    },
    /// A company's fundamentals (custom indices).
    Fundamentals {
        seq: u64,
        symbol: Symbol,
    },
    /// Top movers for the Hotlists widget.
    Hotlist {
        seq: u64,
        market: crate::feeds::HotMarket,
        kind: crate::feeds::HotKind,
    },
    /// Headlines for a symbol (the News widget).
    News {
        seq: u64,
        symbol: Symbol,
    },
    /// A market's heatmap: every index member's sector, cap and changes.
    Overview {
        seq: u64,
        market: crate::overview::Market,
    },
    /// The latest prices for an open heatmap's members (`Member::key`).
    OverviewPrices {
        seq: u64,
        market: crate::overview::Market,
        keys: Vec<String>,
    },
    /// A perpetual future's funding rate (`….P` symbols).
    Funding {
        symbol: Symbol,
    },
}

/// How a one-off fetch's bars are made, to go with a chart's: plain by
/// default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Like {
    /// With pre- and after-hours bars, on intervals that have them (EXT).
    pub ext: bool,
    /// Adjusted for these dividends (ADJ), and for the splits the prices
    /// don't reflect yet. Weeks and months are built from adjusted days: a
    /// dividend inside one moves only the days before it.
    pub adjust: Option<Arc<Adjust>>,
}

/// Dividends and splits: (day, amount or ratio).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Adjust {
    pub dividends: Vec<(i64, f64)>,
    pub splits: Vec<(i64, f64)>,
}

impl Adjust {
    /// Tells one list from another: bars adjusted for different ones don't
    /// go together.
    pub fn id(&self) -> u64 {
        Adjust::id_of(&self.dividends, &self.splits)
    }

    pub fn id_of(dividends: &[(i64, f64)], splits: &[(i64, f64)]) -> u64 {
        // FNV-1a over the dates' and amounts' bits.
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut eat = |v: u64| {
            for b in v.to_le_bytes() {
                h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        for list in [dividends, splits] {
            eat(list.len() as u64);
            for (day, v) in list {
                eat(*day as u64);
                eat(v.to_bits());
            }
        }
        h
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Loading,
    Live,
    /// Showing cached or partial data; the message says why.
    Offline(String),
    Error(String),
}

pub enum Event {
    /// The chart's whole series (replaces what it had). `complete` means no
    /// older history is available.
    Bars {
        chart: u64,
        bars: Vec<Bar>,
        complete: bool,
    },
    /// The forming bar changed, or a new one started.
    Tick {
        chart: u64,
        bar: Bar,
    },
    Status {
        chart: u64,
        status: Status,
    },
    /// Nothing is missing from the chart's bars, which were downloaded after
    /// `pauses` pauses of the process; `None`: they may have a hole since the
    /// connection was lost (`awake::Fresh`).
    Loaded {
        chart: u64,
        pauses: Option<u64>,
    },
    Quote {
        id: String,
        last: f64,
        prev: f64,
        /// When `last` traded, at the earliest (ms), where the source tells:
        /// the start of its daily bar's session, or the trade's own time.
        traded: Option<i64>,
    },
    /// A perpetual's funding rate (a fraction per period, e.g. 0.0001 =
    /// 0.01%) and when it's next paid (ms).
    Funding {
        id: String,
        result: Result<(f64, i64), String>,
    },
    /// A crypto pair its exchange no longer trades (it left the exchange's
    /// list) and the same coin where it still does: charts and quotes
    /// carry on with `to`.
    Replaced {
        from: Symbol,
        to: Symbol,
    },
    /// A pair asked for that its exchange no longer trades, found once the
    /// exchanges' lists came in (`hub::is_delisted`): its chart says so.
    Delisted {
        id: String,
    },
    /// A US stock's pre-market or after-hours price (`None` once those
    /// hours are over), for symbols in `Request::Quotes`.
    Extended {
        id: String,
        ext: Option<crate::yahoo::Ext>,
    },
    /// Symbol search results. Those from the symbols already known come
    /// first (`done: false`); the full answer follows.
    Search {
        seq: u64,
        results: Vec<Symbol>,
        done: bool,
    },
    /// The chart symbol's minimum quantity (lot step), when it wasn't
    /// known at open: strategies round their sizes down to it.
    Lot {
        chart: u64,
        min_qty: f64,
    },
    /// A stock's dividends and splits (for the chart's markers and ADJ).
    Corporate {
        chart: u64,
        corporate: crate::yahoo::Corporate,
    },
    Hotlist {
        seq: u64,
        result: Result<Vec<crate::feeds::HotRow>, String>,
    },
    News {
        seq: u64,
        result: Result<Vec<crate::feeds::NewsItem>, String>,
    },
    /// The answer to a `Request::Overview`.
    Overview {
        seq: u64,
        market: crate::overview::Market,
        result: Result<crate::overview::Board, String>,
    },
    /// The answer to a `Request::OverviewPrices`.
    OverviewPrices {
        seq: u64,
        market: crate::overview::Market,
        result: Result<HashMap<String, crate::overview::Price>, String>,
    },
    /// Part of the answer to a `Request::Peek`: (id, last, previous close).
    Peek {
        seq: u64,
        quotes: Vec<(String, f64, f64)>,
    },
    /// The answer to a `Request::Fundamentals`.
    Fundamentals {
        seq: u64,
        symbol: String,
        result: Result<crate::fundamentals::Fundamentals, String>,
    },
    /// The answer to a `Request::Fetch`.
    Fetched {
        seq: u64,
        symbol: String,
        tf: Timeframe,
        result: Result<Vec<Bar>, String>,
    },
}

pub struct Hub {
    tx: Sender<Request>,
    rx: Receiver<Event>,
}

impl Hub {
    /// Starts the hub. `dir` is the cache folder; `demo` serves made-up
    /// prices with no network at all; `wake` asks the UI to repaint.
    pub fn start(dir: PathBuf, demo: bool, wake: Waker) -> Hub {
        let _ = CACHE_DIR.set(dir.clone());
        DEMO.store(demo, std::sync::atomic::Ordering::Relaxed);
        let (tx, req_rx) = unbounded();
        let (ev_tx, rx) = unbounded();
        let out = Out { tx: ev_tx, wake };
        crate::awake::start();
        std::thread::Builder::new()
            .name("data-hub".into())
            .spawn(move || manager(dir, demo, req_rx, out))
            .expect("spawn data hub");
        Hub { tx, rx }
    }

    pub fn send(&self, r: Request) {
        let _ = self.tx.send(r);
    }

    /// A handle for sending requests from another thread.
    pub fn sender(&self) -> Sender<Request> {
        self.tx.clone()
    }

    /// Everything that arrived since the last call.
    pub fn poll(&self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }
}

#[derive(Clone)]
pub(crate) struct Out {
    tx: Sender<Event>,
    wake: Waker,
}

impl Out {
    pub(crate) fn send(&self, e: Event) {
        if self.tx.send(e).is_ok() {
            (self.wake)();
        }
    }
}

enum Cmd {
    /// Older bars for this viewer.
    More(u64),
    Stop,
}

/// What a session serves. Two charts with the same key get the same bars,
/// so they share it. Everything a session settles when it starts is in
/// here: what reopens a chart on the same symbol to change any of it gets
/// a new session, not the old one back.
#[derive(Clone, PartialEq)]
struct FeedKey {
    id: String,
    kind: opentern_core::AssetKind,
    timezone: String,
    /// Demo prices are rounded to it (0 otherwise: it can differ between
    /// two charts of one symbol).
    tick_size: f64,
    tf: Timeframe,
    ext: bool,
    /// A delisted pair opened as it is (`keep`).
    kept: bool,
    /// The custom indices' weights it was made with (`customs_changed`; 0
    /// without one).
    customs: u64,
    /// The proxy it connects through.
    route: opentern_core::net::Route,
}

impl FeedKey {
    fn new(symbol: &Symbol, tf: Timeframe, ext: bool, demo: bool) -> FeedKey {
        FeedKey {
            id: symbol.id.clone(),
            kind: symbol.kind,
            timezone: symbol.timezone.clone(),
            tick_size: if demo { symbol.tick_size } else { 0.0 },
            tf,
            ext: ext && has_ext(symbol, tf, demo),
            kept: kept(&symbol.id),
            customs: if symbol.id.contains(crate::expr::CUSTOM) {
                crate::expr::customs_changed()
            } else {
                0
            },
            route: opentern_core::net::route(),
        }
    }
}

/// After a cache name: the series with pre- and after-hours bars.
const EXT_CACHE: &str = "#ext";

/// Whether EXT changes a chart's bars: US stocks and funds on intraday
/// intervals have pre- and after-hours ones.
fn has_ext(symbol: &Symbol, tf: Timeframe, demo: bool) -> bool {
    !demo && tf.is_intraday() && opentern_core::calendar::Market::of(symbol) == opentern_core::calendar::Market::Us
}

/// A session, as the manager holds it.
struct Feed {
    key: FeedKey,
    symbol: Symbol,
    shared: Arc<Shared>,
    cmds: Sender<Cmd>,
    /// Set when the last chart closes (another symbol picked): its
    /// downloads stop at their next request (`limits::set_cancel`) instead
    /// of fetching history nobody will see.
    cancel: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Feed {
    /// Stops it; who was looking.
    fn stop(self) -> Vec<u64> {
        let charts = self.shared.empty();
        self.cancel.store(true, Ordering::Relaxed);
        let _ = self.cmds.send(Cmd::Stop);
        charts
    }

    fn ended(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }
}

/// The open sessions. Only the manager adds and removes viewers.
struct Feeds {
    list: Vec<Feed>,
    dir: PathBuf,
    demo: bool,
    out: Out,
}

impl Feeds {
    fn start(&mut self, symbol: Symbol, tf: Timeframe, ext: bool, charts: &[u64]) {
        let key = FeedKey::new(&symbol, tf, ext, self.demo);
        let shared = Arc::new(Shared::new(charts, self.out.clone()));
        let (cmds, cmd_rx) = unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let (flag, dir, demo, out) = (cancel.clone(), self.dir.clone(), self.demo, self.out.clone());
        let (asked, sh, ext) = (symbol.clone(), shared.clone(), key.ext);
        let thread = std::thread::Builder::new()
            .name(format!("data-{}", symbol.ticker()))
            .spawn(move || {
                crate::limits::set_cancel(flag);
                let symbol = carry_on(&dir, demo, vec![asked.clone()], &out).remove(0);
                if symbol.id != asked.id {
                    sh.replaced(asked, symbol.clone());
                }
                Session::run(sh, symbol, tf, ext, dir, demo, cmd_rx)
            })
            .ok();
        self.list.push(Feed {
            key,
            symbol,
            shared,
            cmds,
            cancel,
            thread,
        });
    }

    fn open(&mut self, chart: u64, symbol: Symbol, tf: Timeframe, ext: bool) {
        self.close(chart);
        let key = FeedKey::new(&symbol, tf, ext, self.demo);
        let Some(i) = self.list.iter().position(|f| f.key == key) else {
            return self.start(symbol, tf, ext, &[chart]);
        };
        // One that gave up (no such bars) or crashed starts over for all.
        if self.list[i].ended() {
            let mut charts = self.list.swap_remove(i).stop();
            charts.push(chart);
            return self.start(symbol, tf, ext, &charts);
        }
        self.list[i].shared.join(chart);
    }

    fn close(&mut self, chart: u64) {
        if let Some(i) = self.list.iter().position(|f| f.shared.has(chart))
            && self.list[i].shared.leave(chart)
        {
            self.list.swap_remove(i).stop();
        }
    }

    fn more(&self, chart: u64) {
        if let Some(f) = self.list.iter().find(|f| f.shared.has(chart)) {
            let _ = f.cmds.send(Cmd::More(chart));
        }
    }

    /// Every session again (they may come from another source now).
    fn restart(&mut self) {
        for f in std::mem::take(&mut self.list) {
            let (symbol, tf, ext) = (f.symbol.clone(), f.key.tf, f.key.ext);
            let charts = f.stop();
            self.start(symbol, tf, ext, &charts);
        }
    }
}

fn manager(dir: PathBuf, demo: bool, rx: Receiver<Request>, out: Out) {
    let mut feeds = Feeds {
        list: Vec::new(),
        dir: dir.clone(),
        demo,
        out: out.clone(),
    };
    let mut quotes: Option<Sender<QuoteCmd>> = None;
    let (search_tx, search_rx) = unbounded::<(u64, String, SearchFilter)>();
    {
        let (dir, out) = (dir.clone(), out.clone());
        std::thread::Builder::new()
            .name("data-search".into())
            .spawn(move || search_worker(dir, demo, search_rx, out))
            .expect("spawn search");
    }
    // A few threads answer one-off fetches, so a screener over a hundred
    // symbols doesn't start a hundred threads.
    let (fetch_tx, fetch_rx) = unbounded::<(u64, Symbol, Timeframe, Part, Like)>();
    for k in 0..4 {
        let (dir, out, rx) = (dir.clone(), out.clone(), fetch_rx.clone());
        let _ = std::thread::Builder::new()
            .name(format!("data-fetch-{k}"))
            .spawn(move || {
                for (seq, symbol, tf, part, like) in rx {
                    let result = match part {
                        Part::Newest(count) => fetch_like(&dir, demo, &symbol, tf, count, &like),
                        Part::Stretch(from, to) => fetch_stretch(demo, &symbol, tf, (from, to), like.ext),
                    };
                    let result = result.map_err(|e| e.to_string());
                    out.send(Event::Fetched {
                        seq,
                        symbol: symbol.id.clone(),
                        tf,
                        result,
                    });
                }
            });
    }
    // Fundamentals one at a time: Yahoo limits bursts.
    let (fund_tx, fund_rx) = unbounded::<(u64, Symbol)>();
    {
        let out = out.clone();
        let _ = std::thread::Builder::new()
            .name("data-fundamentals".into())
            .spawn(move || {
                for (seq, symbol) in fund_rx {
                    let result = crate::fundamentals::fetch(&symbol, demo).map_err(|e| e.to_string());
                    out.send(Event::Fundamentals {
                        seq,
                        symbol: symbol.id.clone(),
                        result,
                    });
                }
            });
    }
    for req in rx {
        match req {
            Request::Fetch {
                seq,
                symbol,
                tf,
                count,
                like,
            } => {
                let _ = fetch_tx.send((seq, symbol, tf, Part::Newest(count), like));
            }
            Request::Stretch {
                seq,
                symbol,
                tf,
                from,
                to,
                ext,
            } => {
                let like = Like { ext, adjust: None };
                let _ = fetch_tx.send((seq, symbol, tf, Part::Stretch(from, to), like));
            }
            Request::Fundamentals { seq, symbol } => {
                let _ = fund_tx.send((seq, symbol));
            }
            Request::Hotlist { seq, market, kind } => {
                let out = out.clone();
                let dir = dir.clone();
                let _ = std::thread::Builder::new().name("data-hotlist".into()).spawn(move || {
                    let result = crate::feeds::hotlist(market, kind, demo, &dir).map_err(|e| e.to_string());
                    out.send(Event::Hotlist { seq, result });
                });
            }
            Request::Peek { seq, symbols } => {
                let out = out.clone();
                let _ = std::thread::Builder::new()
                    .name("data-peek".into())
                    .spawn(move || peek(seq, symbols, demo, &out));
            }
            Request::Overview { seq, market } => {
                let out = out.clone();
                let dir = dir.clone();
                let _ = std::thread::Builder::new().name("data-overview".into()).spawn(move || {
                    let result = crate::overview::board(market, &dir, demo).map_err(|e| e.to_string());
                    out.send(Event::Overview { seq, market, result });
                });
            }
            Request::OverviewPrices { seq, market, keys } => {
                let out = out.clone();
                let _ = std::thread::Builder::new().name("data-overview".into()).spawn(move || {
                    let result = crate::overview::prices(market, &keys, demo).map_err(|e| e.to_string());
                    out.send(Event::OverviewPrices { seq, market, result });
                });
            }
            Request::News { seq, symbol } => {
                let out = out.clone();
                let _ = std::thread::Builder::new().name("data-news".into()).spawn(move || {
                    let result = crate::feeds::news(&symbol, demo).map_err(|e| e.to_string());
                    out.send(Event::News { seq, result });
                });
            }
            Request::Funding { symbol } => {
                let out = out.clone();
                let _ = std::thread::Builder::new().name("data-funding".into()).spawn(move || {
                    let result = funding(&symbol, demo).map_err(|e| e.to_string());
                    out.send(Event::Funding {
                        id: symbol.id.clone(),
                        result,
                    });
                });
            }
            Request::Open { chart, symbol, tf, ext } => {
                if symbol.min_qty == 0.0
                    && !demo
                    && !crate::binance::is_perp(&symbol)
                    && opentern_core::oi_perp(&symbol.id).is_none()
                    && let Some(ticker) = symbol.id.strip_prefix("BINANCE:").map(str::to_string)
                {
                    let out = out.clone();
                    let _ = std::thread::Builder::new().name("data-lot".into()).spawn(move || {
                        if let Ok(min_qty) = Binance::default().min_qty(&ticker) {
                            out.send(Event::Lot { chart, min_qty });
                        }
                    });
                }
                feeds.open(chart, symbol, tf, ext);
            }
            Request::More { chart } => feeds.more(chart),
            Request::Close { chart } => feeds.close(chart),
            Request::Quotes { symbols } => {
                // One worker for good: a new list changes what it follows
                // (issue #76), it doesn't start over.
                if quotes.is_none() {
                    let (tx, cmd_rx) = unbounded();
                    let (out, dir) = (out.clone(), dir.clone());
                    if std::thread::Builder::new()
                        .name("data-quotes".into())
                        .spawn(move || quote_worker(demo, dir, cmd_rx, out))
                        .is_ok()
                    {
                        quotes = Some(tx);
                    }
                }
                if let Some(q) = &quotes {
                    let _ = q.send(QuoteCmd::Set(symbols));
                }
            }
            Request::Search { seq, query, filter } => {
                let _ = search_tx.send((seq, query, filter));
            }
            Request::Credentials(c) => {
                let changed = *creds().read().unwrap_or_else(|e| e.into_inner()) != c;
                *creds().write().unwrap_or_else(|e| e.into_inner()) = c;
                // Charts may now come from another source: restart them.
                if changed {
                    QUOTE_GENERATION.fetch_add(1, Ordering::Release);
                    // Fetch the new key's symbol list now, so it's in by
                    // the time search opens.
                    let _ = search_tx.send((KEYS_CHANGED, String::new(), SearchFilter::default()));
                    feeds.restart();
                }
            }
        }
    }
    // The app closed its hub.
    for f in feeds.list {
        f.stop();
    }
}

/// Where to top cached bars up from: a few bars before the newest, so the
/// answer overlaps bars the cache holds as final (see `history_changed`).
fn overlap_start(cached: &[Bar]) -> i64 {
    cached[cached.len().saturating_sub(3)].time
}

/// A closed bar's close that moved by more than this between the cache and
/// the provider means the provider re-adjusted its history.
const READJUSTED: f64 = 0.02;

/// True when the provider's copy of bars the cache holds as final differs:
/// it adjusted a split or bonus into its history since they were cached,
/// so everything cached is in the old units (a 2-for-1 split would read
/// as a 50% fall). The newest cached bar may have been saved while it was
/// still forming, so it doesn't count.
pub(crate) fn history_changed(cached: &[Bar], fresh: &[Bar]) -> bool {
    let settled = &cached[..cached.len().saturating_sub(1)];
    fresh.iter().any(|f| {
        settled.binary_search_by_key(&f.time, |b| b.time).is_ok_and(|i| {
            let c = settled[i].close;
            c > 0.0 && f.close > 0.0 && (f.close / c - 1.0).abs() > READJUSTED
        })
    })
}

/// The latest `count` bars of a symbol: from the cache, topped up from
/// the network (and saved back), resampled to `tf`.
/// Symbols the source said it no longer has (Yahoo's 404), since this
/// run started; cleared when one answers again. Their cached bars still
/// serve, so this is how they're told apart.
static GONE_IDS: OnceLock<RwLock<std::collections::HashSet<String>>> = OnceLock::new();

fn gone_ids() -> &'static RwLock<std::collections::HashSet<String>> {
    GONE_IDS.get_or_init(Default::default)
}

/// Whether the source said it no longer has `id` (renamed or delisted).
pub fn is_gone(id: &str) -> bool {
    gone_ids().read().is_ok_and(|g| g.contains(id))
}

/// The workspace the hub caches bars in (set when it starts).
static CACHE_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Bars through the cache when the hub runs (custom index members), else
/// straight from the source.
pub(crate) fn fetch_cached(
    symbol: &Symbol,
    tf: Timeframe,
    count: usize,
    demo: bool,
) -> crate::provider::Result<Vec<Bar>> {
    match CACHE_DIR.get() {
        Some(dir) => fetch_bars(dir, demo, symbol, tf, count),
        None => provider_for(symbol, demo).latest(symbol, tf, count),
    }
}

#[cfg(test)]
fn fetch_once(
    dir: &std::path::Path,
    demo: bool,
    symbol: &Symbol,
    tf: Timeframe,
    count: usize,
) -> Result<Vec<Bar>, String> {
    fetch_bars(dir, demo, symbol, tf, count).map_err(|e| e.to_string())
}

/// The newest `count` bars of `tf`: the cache first, topped up from the
/// source (or downloaded again when a split changed the past).
fn fetch_bars(
    dir: &std::path::Path,
    demo: bool,
    symbol: &Symbol,
    tf: Timeframe,
    count: usize,
) -> crate::provider::Result<Vec<Bar>> {
    fetch_bars_from(&*provider_for(symbol, demo), dir, demo, symbol, tf, count, false)
}

/// Which bars a one-off fetch is for: the newest, or those between two times.
enum Part {
    Newest(usize),
    Stretch(i64, i64),
}

/// The most bars of a stretch asked of a source.
const STRETCH_MAX: i64 = 20_000;

/// The bars of `tf` from the one holding `from` up to `to`, and a few from
/// before (they tell that nothing is missing at its start). Straight from
/// the source: the cache holds each history in one piece, without holes.
fn fetch_stretch(
    demo: bool,
    symbol: &Symbol,
    tf: Timeframe,
    (from, to): (i64, i64),
    ext: bool,
) -> crate::provider::Result<Vec<Bar>> {
    let provider = (ext && has_ext(symbol, tf, demo))
        .then(|| extended_provider(symbol, tf))
        .flatten()
        .unwrap_or_else(|| provider_for(symbol, demo));
    stretch_from(&*provider, symbol, tf, (from, to))
}

fn stretch_from(
    provider: &dyn Provider,
    symbol: &Symbol,
    tf: Timeframe,
    (from, to): (i64, i64),
) -> crate::provider::Result<Vec<Bar>> {
    const DAY: i64 = 86_400_000;
    const BEFORE: i64 = 20;
    let base = resample::choose_base(tf, &provider.natives()).ok_or_else(|| {
        crate::provider::Error::Bad(format!("{} bars aren't available for {}.", tf.label(), symbol.ticker()))
    })?;
    let ms = base.millis().unwrap_or(30 * DAY).max(1);
    let few = BEFORE * resample::base_per_bar(tf, base) as i64;
    let n = ((to - from).max(0) / ms + few).min(STRETCH_MAX) as usize;
    let mut bars = provider.before(symbol, base, to, n)?;
    bars.retain(|b| b.time < to);
    if bars.first().is_none_or(|b| b.time > from) {
        // Yahoo and the like don't page back: everything since then (a long
        // weekend earlier, for a bar from before it).
        let mut since = provider.since(symbol, base, from - 5 * DAY)?;
        since.retain(|b| b.time < to);
        if since.first().map(|b| b.time) < bars.first().map(|b| b.time) || bars.is_empty() {
            bars = since;
        }
    }
    if base == tf {
        return Ok(bars);
    }
    let tz = TimeZone::get(&symbol.timezone).unwrap_or(TimeZone::UTC);
    let day = day_starts(symbol);
    Ok(resample::resample_on(
        resample::whole_periods(&bars, tf, &tz, day),
        tf,
        &tz,
        day,
    ))
}

/// The newest `count` bars of `tf`, made `like` a chart's.
fn fetch_like(
    dir: &std::path::Path,
    demo: bool,
    symbol: &Symbol,
    tf: Timeframe,
    count: usize,
    like: &Like,
) -> crate::provider::Result<Vec<Bar>> {
    let extended = (like.ext && has_ext(symbol, tf, demo))
        .then(|| extended_provider(symbol, tf))
        .flatten();
    let ext = extended.is_some();
    let provider = extended.unwrap_or_else(|| provider_for(symbol, demo));
    fetch_like_from(&*provider, dir, demo, symbol, tf, count, (ext, like.adjust.as_deref()))
}

/// `fetch_like` from a given source (`ext`: its extended-hours bars).
fn fetch_like_from(
    provider: &dyn Provider,
    dir: &std::path::Path,
    demo: bool,
    symbol: &Symbol,
    tf: Timeframe,
    count: usize,
    (ext, adjust): (bool, Option<&Adjust>),
) -> crate::provider::Result<Vec<Bar>> {
    let fetch = |tf, count| fetch_bars_from(provider, dir, demo, symbol, tf, count, ext);
    let Some(adjust) = adjust else {
        return fetch(tf, count);
    };
    let tz = TimeZone::get(&symbol.timezone).unwrap_or(TimeZone::UTC);
    let adjusted = |bars: Vec<Bar>| {
        let bars = crate::yahoo::split_adjust(&bars, &adjust.splits, &tz).unwrap_or(bars);
        crate::yahoo::dividend_adjust(&bars, &adjust.dividends, &tz)
    };
    let day = Timeframe::new(1, opentern_core::Unit::Day);
    if tf.is_intraday() || tf == day {
        return Ok(adjusted(fetch(tf, count)?));
    }
    let ratio = resample::base_per_bar(tf, day);
    let wanted = (count.max(1) * ratio + ratio).min(FETCH_MAX_BASE);
    let days = adjusted(fetch(day, wanted)?);
    let starts = day_starts(symbol);
    // Fewer than asked for: the listing's first days, whose week or month
    // is rightly short. Else the oldest one may lack its first days.
    let whole = days.len() < wanted && provider.whole_history(day);
    let days = if whole {
        &days[..]
    } else {
        resample::whole_periods(&days, tf, &tz, starts)
    };
    let mut bars = resample::resample_on(days, tf, &tz, starts);
    let skip = bars.len().saturating_sub(count);
    bars.drain(..skip);
    Ok(bars)
}

/// `fetch_bars` from a given source; `ext`: it's asked for extended hours,
/// whose bars are cached apart (as a chart's, `Session::run`).
fn fetch_bars_from(
    provider: &dyn Provider,
    dir: &std::path::Path,
    demo: bool,
    symbol: &Symbol,
    tf: Timeframe,
    count: usize,
    ext: bool,
) -> crate::provider::Result<Vec<Bar>> {
    let base = resample::choose_base(tf, &provider.natives()).ok_or_else(|| {
        crate::provider::Error::Bad(format!("{} bars aren't available for {}.", tf.label(), symbol.ticker()))
    })?;
    let ratio = resample::base_per_bar(tf, base);
    let wanted = (count.max(1) * ratio + ratio).min(FETCH_MAX_BASE);
    let cache = if demo || crate::expr::is_custom(&symbol.id) {
        None
    } else {
        Cache::open(dir).ok()
    };
    let mut cache_id = provider.cache_id(symbol);
    if ext {
        cache_id.push_str(EXT_CACHE);
    }
    let mut bars = cache
        .as_ref()
        .and_then(|c| c.last(&cache_id, base, wanted).ok())
        .unwrap_or_default();
    let recorded = provider.recorded();
    // The cached bars a fresh download takes the place of.
    let mut replaced = Vec::new();
    let mut readjusted = false;
    let fresh = match bars.last() {
        // History the source can't give again is kept, whatever the gap.
        Some(_) if recorded => provider
            .since(symbol, base, overlap_start(&bars))
            .map(|f| crate::oi::observe_all(&bars, f)),
        Some(last) if bars.len() >= wanted / 2 => {
            let behind = bars_behind(last.time, base);
            if behind > wanted {
                replaced = std::mem::take(&mut bars);
                provider.latest(symbol, base, wanted)
            } else {
                match provider.since(symbol, base, overlap_start(&bars)) {
                    // A split or bonus adjusted in since the bars were cached.
                    Ok(f) if history_changed(&bars, &f) => {
                        readjusted = true;
                        replaced = std::mem::take(&mut bars);
                        provider.latest(symbol, base, wanted)
                    }
                    other => other,
                }
            }
        }
        _ => {
            replaced = std::mem::take(&mut bars);
            provider.latest(symbol, base, wanted)
        }
    };
    if let Ok(mut g) = gone_ids().write() {
        match &fresh {
            Err(e) if e.to_string().starts_with(crate::provider::GONE) => g.insert(symbol.id.clone()),
            Ok(_) => g.remove(&symbol.id),
            Err(_) => false,
        };
    }
    // (Also when the cache was too old to top up: what's older than the
    // download stays there.)
    readjusted |= !recorded && fresh.as_ref().is_ok_and(|f| history_changed(&replaced, f));
    if fresh.as_ref().is_ok_and(|f| f.is_empty()) {
        // An empty answer doesn't take the place of what's there.
        bars = replaced;
    } else if readjusted && let Some(c) = &cache {
        let _ = c.clear(&cache_id, base);
    }
    // A fresh download shorter than asked for is the source's whole
    // history (no cached bars are left when it came from `latest`), unless
    // the source only serves its newest bars.
    let whole =
        !recorded && bars.is_empty() && provider.whole_history(base) && fresh.as_ref().is_ok_and(|f| f.len() < wanted);
    let fresh = match fresh {
        Ok(f) => f,
        // Offline: what the cache has is better than nothing.
        Err(_) if !bars.is_empty() => Vec::new(),
        Err(e) => return Err(e),
    };
    if let Some(c) = &cache {
        let _ = c.save(&cache_id, base, &fresh);
    }
    for b in fresh {
        match bars.last() {
            Some(l) if l.time == b.time => *bars.last_mut().expect("non-empty") = b,
            Some(l) if l.time > b.time => match bars.binary_search_by_key(&b.time, |x| x.time) {
                Ok(i) => bars[i] = b,
                Err(i) => bars.insert(i, b),
            },
            _ => bars.push(b),
        }
    }
    let tz = TimeZone::get(&symbol.timezone).unwrap_or(TimeZone::UTC);
    let mut series = if base == tf {
        bars
    } else {
        let day = day_starts(symbol);
        // Older history exists: the oldest period may lack its first days.
        let bars = if whole {
            &bars[..]
        } else {
            resample::whole_periods(&bars, tf, &tz, day)
        };
        resample::resample_on(bars, tf, &tz, day)
    };
    let skip = series.len().saturating_sub(count);
    series.drain(..skip);
    Ok(series)
}

// Polling timestamps belong to a particular source. A switch also
// invalidates outstanding responses from the previous credentials.
static QUOTE_GENERATION: AtomicU64 = AtomicU64::new(0);

/// The keys the app handed over (one hub per process).
fn creds() -> &'static RwLock<Credentials> {
    static C: OnceLock<RwLock<Credentials>> = OnceLock::new();
    C.get_or_init(|| RwLock::new(Credentials::default()))
}

/// A provider that can't be used yet, and says why.
struct Missing(String);

impl Provider for Missing {
    fn cache_id(&self, sym: &Symbol) -> String {
        format!("{}#missing", sym.id)
    }

    fn natives(&self) -> Vec<Timeframe> {
        ["1m", "1h", "1D"].iter().filter_map(|s| Timeframe::parse(s)).collect()
    }
    fn latest(&self, _: &Symbol, _: Timeframe, _: usize) -> crate::provider::Result<Vec<Bar>> {
        Err(crate::provider::Error::Bad(self.0.clone()))
    }
    fn since(&self, _: &Symbol, _: Timeframe, _: i64) -> crate::provider::Result<Vec<Bar>> {
        Err(crate::provider::Error::Bad(self.0.clone()))
    }
    fn before(&self, _: &Symbol, _: Timeframe, _: i64, _: usize) -> crate::provider::Result<Vec<Bar>> {
        Err(crate::provider::Error::Bad(self.0.clone()))
    }
    fn stream(
        &self,
        _: &Symbol,
        _: Timeframe,
        _: &mut dyn FnMut(crate::provider::Live) -> bool,
    ) -> crate::provider::Result<()> {
        Err(crate::provider::Error::Bad(self.0.clone()))
    }
}

/// Why a chart can't have `tf` bars of `sym`.
fn no_bars(sym: &Symbol, tf: Timeframe) -> String {
    if opentern_core::daily_only(&sym.id) {
        crate::nyfed::DAILY_ONLY.into()
    } else {
        format!("{} bars aren't available for this symbol.", tf.label())
    }
}

/// Which source serves a symbol: by its exchange prefix, using an account
/// provider (Alpaca for US stocks, Upstox for NSE/BSE) when its keys are
/// set, else Yahoo.
pub(crate) fn provider_for(sym: &Symbol, demo: bool) -> Arc<dyn Provider> {
    if crate::expr::is_custom(&sym.id) {
        return match crate::expr::custom_segments(&sym.id)
            .and_then(|s| crate::expr::ExprProvider::from_segments(&s, demo))
        {
            Some(p) => Arc::new(p),
            None => Arc::new(Missing("This index no longer exists.".into())),
        };
    }
    if crate::expr::is_expr(&sym.id)
        && let Some(p) = crate::expr::ExprProvider::new(sym, demo)
    {
        return Arc::new(p);
    }
    if sym.id == crate::nyfed::ID {
        return Arc::new(crate::nyfed::NyFed::new(demo));
    }
    if demo {
        return Arc::new(Demo);
    }
    if let Some(p) = crate::oi::OpenInterest::for_symbol(sym) {
        return Arc::new(p);
    }
    Arc::new(crate::sane::Checked(source_provider(sym)))
}

/// `provider_for` a symbol of a market's, before its candles are checked.
fn source_provider(sym: &Symbol) -> Arc<dyn Provider> {
    let c = creds().read().unwrap_or_else(|e| e.into_inner()).clone();
    match sym.exchange() {
        "BINANCE" if crate::binance::is_perp(sym) => Arc::new(Binance::perp()),
        "BINANCE" => Arc::new(Binance::default()),
        "BYBIT" if crate::binance::is_perp(sym) => Arc::new(crate::bybit::Bybit::perp()),
        "BYBIT" => Arc::new(crate::bybit::Bybit::default()),
        "OKX" => Arc::new(crate::okx::Okx::default()),
        "COINBASE" => Arc::new(crate::coinbase::Coinbase::default()),
        "KRAKEN" => Arc::new(crate::kraken::Kraken::default()),
        "BITFINEX" => Arc::new(crate::bitfinex::Bitfinex::default()),
        "GEMINI" => Arc::new(crate::gemini::Gemini::default()),
        "HYPERLIQUID" => Arc::new(crate::hyperliquid::Hyperliquid::default()),
        "OANDA" => match &c.oanda {
            Some((token, account, live)) => Arc::new(crate::oanda::Oanda::new(token, account, *live)),
            None => Arc::new(Missing(
                "Add your OANDA API token in Settings → Data providers to see OANDA prices.".into(),
            )),
        },
        "IBKR" => Arc::new(crate::ibkr::Ibkr::new(
            c.ibkr.as_deref().unwrap_or("https://localhost:5000"),
        )),
        e => match Market::of_exchange(e) {
            Some(m) => market_provider(&c, m, false),
            None => Arc::new(Yahoo::default()),
        },
    }
}

/// The exchanges whose whole list of pairs is kept (refreshed daily): a
/// pair missing from its list has stopped trading there.
fn listed_source(exchange: &str) -> Option<&'static str> {
    Some(match exchange {
        "BINANCE" => "binance",
        "BYBIT" => "bybit",
        "OKX" => "okx",
        "COINBASE" => "coinbase",
        "KRAKEN" => "kraken",
        "BITFINEX" => "bitfinex",
        "GEMINI" => "gemini",
        _ => return None,
    })
}

/// Where a crypto pair carries on when its exchange stopped trading it:
/// the same coin on the best other exchange (USDT/USD first; Binance,
/// Coinbase, Bybit, OKX, Kraken, Bitfinex, Gemini). None while it still trades, when the
/// exchange's list isn't in yet, or when no exchange has the coin.
pub fn successor(known: &[Symbol], sym: &Symbol) -> Option<Symbol> {
    // Perpetuals carry on as perpetuals or not at all (no spot stand-in).
    if sym.kind != opentern_core::AssetKind::Crypto
        || crate::binance::is_perp(sym)
        || opentern_core::oi_perp(&sym.id).is_some()
    {
        return None;
    }
    listed_source(sym.exchange())?;
    let prefix = format!("{}:", sym.exchange());
    let mut has_list = false;
    for s in known {
        if s.id == sym.id {
            return None;
        }
        has_list |= s.id.starts_with(&prefix);
    }
    if !has_list {
        return None;
    }
    let base = crate::overview::coin_ticker(&crate::asset::coin(sym)?);
    crate::overview::crypto_pairs(known).remove(&base)
}

/// A perpetual's funding rate and next payment, from its exchange.
fn funding(sym: &Symbol, demo: bool) -> crate::provider::Result<(f64, i64)> {
    if demo {
        let next = (crate::provider::now_ms() / 28_800_000 + 1) * 28_800_000;
        return Ok((0.0001, next));
    }
    match sym.exchange() {
        "BINANCE" => Binance::perp().funding(sym),
        "BYBIT" => crate::bybit::Bybit::perp().funding(sym),
        "OKX" => crate::okx::Okx::default().funding(sym),
        "HYPERLIQUID" => crate::hyperliquid::Hyperliquid::default().funding(sym),
        _ => Err(crate::provider::Error::Bad("No funding rate for this symbol.".into())),
    }
}

/// Whether `sym`'s exchange stopped trading it: its list of trading pairs
/// (spot or perpetuals, as `sym` is) is in `known` and doesn't have it.
pub fn stopped(known: &[Symbol], sym: &Symbol) -> bool {
    if sym.kind != opentern_core::AssetKind::Crypto
        || opentern_core::oi_perp(&sym.id).is_some()
        || listed_source(sym.exchange()).is_none()
    {
        return false;
    }
    let prefix = format!("{}:", sym.exchange());
    let perp = crate::binance::is_perp(sym);
    let mut has_list = false;
    for s in known {
        if s.id == sym.id {
            return false;
        }
        has_list |= s.kind == opentern_core::AssetKind::Crypto
            && s.id.starts_with(&prefix)
            && crate::binance::is_perp(s) == perp;
    }
    has_list
}

static DELISTED: OnceLock<RwLock<std::collections::HashSet<String>>> = OnceLock::new();

fn delisted_ids() -> &'static RwLock<std::collections::HashSet<String>> {
    DELISTED.get_or_init(Default::default)
}

/// The crypto pairs asked for this run with nowhere to carry on, so they
/// can be checked again once newer lists are in.
static ASKED: OnceLock<Mutex<HashMap<String, Symbol>>> = OnceLock::new();

/// After the exchanges' lists changed: marks the pairs asked for this run
/// that are delisted now, or listed again; a newly delisted one is sent
/// out, so its chart shows it.
fn recheck_delisted(known: &[Symbol], out: &Out) {
    let asked: Vec<Symbol> = ASKED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .cloned()
        .collect();
    for s in asked {
        let now = stopped(known, &s);
        let Ok(mut d) = delisted_ids().write() else { return };
        let changed = if now { d.insert(s.id.clone()) } else { d.remove(&s.id) };
        drop(d);
        if changed && now {
            out.send(Event::Delisted { id: s.id.clone() });
        }
    }
}

/// Whether a pair is one its exchange stopped trading: its own list of
/// such pairs says so, or a pair asked for this run is missing from its
/// list with nowhere else to carry on. Its chart ends where trading stopped.
pub fn is_delisted(id: &str) -> bool {
    delisted_ids().read().is_ok_and(|d| d.contains(id)) || ended_ids().read().is_ok_and(|d| d.contains(id))
}

/// The pairs exchanges list as no longer trading (`Cache::delisted`).
static ENDED: OnceLock<RwLock<std::collections::HashSet<String>>> = OnceLock::new();

fn ended_ids() -> &'static RwLock<std::collections::HashSet<String>> {
    ENDED.get_or_init(Default::default)
}

/// Pairs picked knowing they're delisted (from search): opened as they
/// are, not swapped for the same coin elsewhere.
static KEPT: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();

/// Opens `id` as it is from now on, though its exchange stopped trading it.
pub fn keep(id: &str) {
    KEPT.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.to_string());
}

fn kept(id: &str) -> bool {
    KEPT.get()
        .is_some_and(|k| k.lock().unwrap_or_else(|e| e.into_inner()).contains(id))
}

/// Swaps delisted pairs for their successors, saying so once each; those
/// with none are marked delisted (`is_delisted`).
fn carry_on(dir: &std::path::Path, demo: bool, symbols: Vec<Symbol>, out: &Out) -> Vec<Symbol> {
    if demo || !symbols.iter().any(|s| s.kind == opentern_core::AssetKind::Crypto) {
        return symbols;
    }
    let known = Cache::open(dir).ok().and_then(|c| c.symbols().ok()).unwrap_or_default();
    symbols
        .into_iter()
        .map(|s| match (!kept(&s.id)).then(|| successor(&known, &s)).flatten() {
            Some(to) => {
                out.send(Event::Replaced {
                    from: s,
                    to: to.clone(),
                });
                to
            }
            None => {
                ASKED
                    .get_or_init(Default::default)
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(s.id.clone(), s.clone());
                if let Ok(mut d) = delisted_ids().write() {
                    if stopped(&known, &s) {
                        d.insert(s.id.clone());
                    } else {
                        d.remove(&s.id);
                    }
                }
                s
            }
        })
        .collect()
}

pub(crate) static DEMO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How many minutes behind the exchange a symbol's free prices are, when
/// known: CME's and ICE's futures (our commodities and futures, from Yahoo) reach free
/// sources at least 10 minutes late. Daily closes are the settlements.
/// B3's reach Yahoo 15 minutes late.
pub fn delayed_minutes(sym: &Symbol) -> Option<u32> {
    if DEMO.load(std::sync::atomic::Ordering::Relaxed) || !yahoo_routed(sym) {
        return None;
    }
    yahoo_delay(sym)
}

fn yahoo_delay(sym: &Symbol) -> Option<u32> {
    match sym.kind {
        opentern_core::AssetKind::Commodity | opentern_core::AssetKind::Futures => Some(10),
        _ if sym.exchange() == opentern_core::b3::EXCHANGE => Some(15),
        // (One known by its id alone doesn't say it's a future.)
        _ if matches!(
            sym.exchange(),
            "CME" | "CME_MINI" | "CBOT" | "CBOT_MINI" | "COMEX" | "NYMEX" | "ICEUS" | "ICEEUR"
        ) =>
        {
            Some(10)
        }
        _ => None,
    }
}

/// [`delayed_minutes`] in ms, 0 when they're on time. A price that comes at
/// `now` traded at `now - late(sym)`: the candle it's on goes by that, not
/// by the clock.
pub fn late(sym: &Symbol) -> i64 {
    i64::from(delayed_minutes(sym).unwrap_or(0)) * 60_000
}

/// A market's chosen source (Settings → Data providers → Sources), for
/// charts, extended hours, quotes and the settings' test. A source picked
/// without its keys says so on the chart: no silent fallback.
fn market_provider(c: &Credentials, m: Market, ext: bool) -> Arc<dyn Provider> {
    let missing = |what: &str| -> Arc<dyn Provider> { Arc::new(Missing(what.into())) };
    match c.source(m) {
        Source::Ibkr => match &c.ibkr {
            Some(url) => Arc::new(crate::ibkr::Ibkr::new(url).outside_rth(ext)),
            None => missing("Enable the IBKR gateway first."),
        },
        Source::Alpaca => match &c.alpaca {
            Some((key, secret, sip)) => Arc::new(crate::alpaca::Alpaca::new(key, secret, *sip).extended(ext)),
            None => missing("Enter the Alpaca key ID and secret key."),
        },
        Source::Upstox => match &c.upstox {
            Some(token) => Arc::new(crate::upstox::Upstox::new(token)),
            None => missing("Add your Upstox access token in Settings → Data providers."),
        },
        Source::Oanda => match &c.oanda {
            Some((token, account, live)) => Arc::new(crate::oanda::Oanda::new(token, account, *live)),
            None => missing("Add your OANDA API token in Settings → Data providers to see OANDA prices."),
        },
        Source::Yahoo | Source::Auto if ext => Arc::new(Yahoo::extended()),
        Source::Yahoo | Source::Auto => Arc::new(Yahoo::default()),
    }
}

/// Two daily bars of the market's sample symbol from the source in `c`
/// (unsaved settings included), uncached: Settings' Test.
pub fn check_source(c: &Credentials, m: Market) -> crate::provider::Result<()> {
    let tf = Timeframe::parse("1D").expect("1D parses");
    let bars = market_provider(c, m, false).latest(&Symbol::bare(m.sample()), tf, 2)?;
    if bars.is_empty() {
        return Err(Error::Bad("No bars came back.".into()));
    }
    Ok(())
}

/// The source for a US stock's pre-market and after-hours bars (EXT): the
/// one that serves it, asked for those hours. `None` where it has none.
fn extended_provider(sym: &Symbol, tf: Timeframe) -> Option<Arc<dyn Provider>> {
    let p = extended_source(sym, tf)?;
    Some(Arc::new(crate::sane::Checked(p)))
}

fn extended_source(sym: &Symbol, tf: Timeframe) -> Option<Arc<dyn Provider>> {
    if yahoo_routed(sym) {
        let hour = Timeframe::new(1, opentern_core::Unit::Hour);
        let plain = Yahoo::extended();
        let from_hours = tf != hour && resample::choose_base(tf, &plain.natives()) == Some(hour);
        return Some(Arc::new(if from_hours { Yahoo::extended_long() } else { plain }));
    }
    let c = creds().read().unwrap_or_else(|e| e.into_inner()).clone();
    match sym.exchange() {
        "IBKR" => Some(Arc::new(
            crate::ibkr::Ibkr::new(c.ibkr.as_deref().unwrap_or("https://localhost:5000")).outside_rth(true),
        )),
        e => match Market::of_exchange(e) {
            // Upstox and OANDA have no extended hours.
            Some(m) if matches!(c.source(m), Source::Alpaca | Source::Ibkr) => Some(market_provider(&c, m, true)),
            _ => None,
        },
    }
}

/// Where a symbol's intraday days begin (`resample::resample_on`): crypto
/// trades round the clock, so at midnight; currency pairs at 17:00 New
/// York sharp; the futures filed with forex at their first bar from then
/// (an 18:00 reopen); everything else at its session open.
pub(crate) fn day_starts(sym: &Symbol) -> resample::Day {
    use opentern_core::calendar::Market;
    match Market::of(sym) {
        Market::Crypto => resample::Day::Midnight,
        Market::Forex if opentern_core::bartime::forex_grid(sym.exchange(), sym.kind) => resample::Day::Forex,
        Market::Forex | Market::Futures(_) => resample::Day::Futures,
        Market::Us => resample::Day::Us,
        _ => resample::Day::FirstBar,
    }
}

pub(crate) fn yahoo_routed(sym: &Symbol) -> bool {
    let c = creds().read().unwrap_or_else(|e| e.into_inner());
    match sym.exchange() {
        "BINANCE" | "BYBIT" | "OKX" | "COINBASE" | "KRAKEN" | "BITFINEX" | "GEMINI" | "HYPERLIQUID" | "OANDA"
        | "IBKR" | "NYFED" => false,
        e => Market::of_exchange(e).is_none_or(|m| c.source(m) == Source::Yahoo),
    }
}

/// Whether a refresh of `sym`'s bars nobody is waiting for may go now (its
/// turn is then taken); else how long until it may be asked about again.
/// One budget for the whole app, whatever asks: such refreshes get a part
/// of each service's limit, after the charts and everything else.
pub fn spare(sym: &Symbol) -> std::result::Result<(), Duration> {
    if DEMO.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok(());
    }
    // A formula's or an index's bars are its legs'.
    let (_, legs) = quote_legs(vec![sym.clone()]);
    let mut needs: Vec<(&'static crate::limits::Service, i64)> = Vec::new();
    for l in &legs {
        for (s, cost) in crate::limits::needs(&source_of(l)) {
            match needs.iter_mut().find(|(x, _)| std::ptr::eq(*x, s)) {
                Some((_, n)) => *n += cost,
                None => needs.push((s, cost)),
            }
        }
    }
    crate::limits::spare(&needs, crate::provider::now_ms()).map_err(|ms| Duration::from_millis(ms as u64))
}

/// Which service `sym`'s bars come from.
fn source_of(sym: &Symbol) -> String {
    if let Some(f) = crate::pricefeed::feed_of(sym) {
        return f.to_string();
    }
    if opentern_core::oi_perp(&sym.id).is_some() {
        return format!("{}-oi", sym.exchange().to_lowercase());
    }
    if sym.id == crate::nyfed::ID {
        return "nyfed".into();
    }
    let c = creds().read().unwrap_or_else(|e| e.into_inner());
    match (sym.exchange(), Market::of_exchange(sym.exchange())) {
        ("OANDA", _) => "oanda".into(),
        ("IBKR", _) => "ibkr".into(),
        (_, Some(m)) => format!("{:?}", c.source(m)).to_lowercase(),
        _ => "yahoo".into(),
    }
}

/// Whether `sym`'s days are London's, midnight to midnight: a pair's from
/// Yahoo (OANDA's end at 17:00 New York, like TradingView's).
pub fn london_days(sym: &Symbol) -> bool {
    sym.exchange() == "FX" && source_of(sym) == "yahoo"
}

/// A pair's two latest daily bars, for its quote stream
/// (`pricefeed`): today's start, open and close, and the day before's
/// close.
fn daily_snapshot(sym: &Symbol) -> Option<crate::pricefeed::Snapshot> {
    let p = provider_for(sym, false);
    let bars = p.latest(sym, Timeframe::parse("1D")?, 2).ok()?;
    let last = bars.last()?;
    let prev = if bars.len() >= 2 {
        bars[bars.len() - 2].close
    } else {
        last.open
    };
    Some(crate::pricefeed::Snapshot {
        day: last.time,
        open: last.open,
        close: last.close,
        prev,
    })
}

/// Last price and previous close, and when that price traded at the
/// earliest (`Event::Quote`).
type Priced = (f64, f64, Option<i64>);

/// A quote from the source's daily bars (for sources without a quote API).
fn daily_quote(sym: &Symbol) -> Option<Priced> {
    let p = provider_for(sym, false);
    let day = Timeframe::parse("1D")?;
    let bars = p.latest(sym, day, 2).ok()?;
    let last = bars.last()?;
    let tz = jiff::tz::TimeZone::get(&sym.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
    let market = opentern_core::calendar::Market::of(sym);
    let opened = opentern_core::bartime::bar_opens(day, last.time, &tz, market);
    let prev = if bars.len() >= 2 {
        bars[bars.len() - 2].close
    } else {
        last.open
    };
    Some((last.close, prev, Some(opened)))
}

/// Last price and previous close of symbols Upstox serves, in one request.
/// None when it didn't answer.
fn upstox_prices(syms: &[&Symbol], age: i64) -> Option<HashMap<String, Priced>> {
    let c = creds().read().unwrap_or_else(|e| e.into_inner()).clone();
    crate::upstox::Upstox::new(c.upstox.as_ref()?).prices(syms, age).ok()
}

/// Prices for symbol search's rows, by the cheapest route per source:
/// Binance pairs in one trading-day batch (the watchlist's daily change),
/// Yahoo symbols in one spark batch (shared with the quote feed's
/// cache), anything else from its two latest daily bars. Each source's
/// part is sent as soon as it's in.
fn peek(seq: u64, symbols: Vec<Symbol>, demo: bool, out: &Out) {
    if demo {
        let quotes = symbols
            .iter()
            .map(|s| {
                let (last, prev) = demo::quote(s);
                (s.id.clone(), last, prev)
            })
            .collect();
        out.send(Event::Peek { seq, quotes });
        return;
    }
    let mut pairs = Vec::new();
    let mut yahoo = Vec::new();
    let mut rest = Vec::new();
    for s in symbols {
        if crate::expr::is_expr(&s.id) {
            continue;
        }
        if s.exchange() == "BINANCE" && !s.ticker().ends_with(".P") && opentern_core::oi_perp(&s.id).is_none() {
            pairs.push(s);
        } else if yahoo_routed(&s) && !crate::yahoo::ticker(&s.id).ends_with("=X") {
            yahoo.push(s);
        } else {
            rest.push(s);
        }
    }
    std::thread::scope(|sc| {
        sc.spawn(|| {
            if pairs.is_empty() {
                return;
            }
            let tickers: Vec<String> = pairs.iter().map(|s| s.ticker().to_string()).collect();
            let days = crate::overview::binance_days(&tickers);
            let quotes: Vec<_> = pairs
                .iter()
                .filter_map(|s| days.get(s.ticker()).map(|(open, last)| (s.id.clone(), *last, *open)))
                .filter(|(_, last, _)| *last > 0.0)
                .collect();
            out.send(Event::Peek { seq, quotes });
        });
        sc.spawn(|| {
            if yahoo.is_empty() {
                return;
            }
            let tickers: Vec<String> = yahoo.iter().map(|s| crate::yahoo::ticker(&s.id)).collect();
            let sparks = crate::overview::sparks(&tickers, "5d");
            let quotes: Vec<_> = yahoo
                .iter()
                .zip(&tickers)
                .filter_map(|(s, t)| {
                    let indian = matches!(s.exchange(), "NSE" | "BSE");
                    let (last, prev) = sparks.get(t)?.quote(indian)?;
                    Some((s.id.clone(), last, prev))
                })
                .collect();
            out.send(Event::Peek { seq, quotes });
        });
        let (upstox, rest): (Vec<&Symbol>, Vec<&Symbol>) = rest.iter().partition(|s| source_of(s) == "upstox");
        sc.spawn(move || {
            if upstox.is_empty() {
                return;
            }
            let prices = upstox_prices(&upstox, QUOTE_EVERY).unwrap_or_default();
            let quotes = prices
                .into_iter()
                .map(|(id, (last, prev, _))| (id, last, prev))
                .collect();
            out.send(Event::Peek { seq, quotes });
        });
        for s in rest {
            sc.spawn(move || {
                if let Some((last, prev, _)) = daily_quote(s) {
                    out.send(Event::Peek {
                        seq,
                        quotes: vec![(s.id.clone(), last, prev)],
                    });
                }
            });
        }
    });
}

/// Exchanges in the order their symbols are offered when names tie.
fn exchange_rank(ex: &str) -> u32 {
    match ex {
        "BINANCE" => 0,
        "NASDAQ" | "NYSE" | "AMEX" | "NSE" | opentern_core::b3::EXCHANGE => 1,
        "COINBASE" => 2,
        "BYBIT" => 3,
        "OKX" => 4,
        "KRAKEN" => 5,
        "BITFINEX" => 6,
        "GEMINI" => 7,
        "HYPERLIQUID" => 8,
        _ => 9,
    }
}

/// How long a stream has to have carried prices before its next reconnect
/// starts again from the shortest wait.
const STEADY: Duration = Duration::from_secs(10);

/// One symbol and interval's data, for everyone looking at it (`shared`):
/// cache, fetch, stream, reconnect.
struct Session {
    shared: Arc<Shared>,
    /// The cache's name for the series (pre/post-hours bars apart).
    cache_id: String,
    symbol: Symbol,
    tf: Timeframe,
    base: Timeframe,
    provider: Arc<dyn Provider>,
    cache: Option<Cache>,
    /// The newest cached bar, when the chart went unopened too long and
    /// only the newest bars were downloaded: older history comes from the
    /// source until it reaches this bar, then from the cache, so the days
    /// between aren't skipped.
    gap: Option<i64>,
    cmds: Receiver<Cmd>,
}

/// How long a symbol's dividends, splits and earnings serve its other
/// charts (and a switch back to it).
const CORPORATE_FOR: i64 = 60 * 60_000;

/// How long after an answer with something missing it's asked for again.
const CORPORATE_AGAIN: i64 = 50_000;
/// When a session asks again, in seconds after the last time.
const CORPORATE_RETRIES: [u64; 5] = [60, 120, 300, 900, 1800];

/// A symbol's dividends, splits and earnings, asked for once however many
/// charts show it (issue #137: three charts of one symbol on three
/// intervals asked three times on every switch, four requests each, and
/// Yahoo blocked after a few switches). A chart that asks while another is
/// fetching waits for that answer. `fetch` says whether every source
/// answered: a whole answer serves for an hour, one with something missing
/// (a block) for under a minute, with what's known from before in place of
/// what's missing. Returns whether it's whole.
fn shared_corporate(
    id: &str,
    now: i64,
    fetch: impl FnOnce() -> (crate::yahoo::Corporate, bool),
) -> (crate::yahoo::Corporate, bool) {
    type Slot = Arc<Mutex<Option<(i64, crate::yahoo::Corporate, bool)>>>;
    static KEPT: OnceLock<Mutex<HashMap<String, Slot>>> = OnceLock::new();
    let slot = KEPT
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(id.to_string())
        .or_default()
        .clone();
    let mut kept = slot.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, c, whole)) = kept.as_ref()
        && now - at < if *whole { CORPORATE_FOR } else { CORPORATE_AGAIN }
    {
        return (c.clone(), *whole);
    }
    let (mut c, whole) = fetch();
    if !whole && let Some((_, last, _)) = kept.take() {
        if c.dividends.is_empty() && c.splits.is_empty() {
            (c.dividends, c.splits) = (last.dividends, last.splits);
        }
        if c.earnings.len() < last.earnings.len() {
            c.earnings = last.earnings;
        }
    }
    *kept = Some((now, c.clone(), whole));
    (c, whole)
}

/// The symbol's events from Yahoo, or from another chart of it.
fn ask_corporate(symbol: &Symbol, cache: Option<&Cache>) -> (crate::yahoo::Corporate, bool) {
    shared_corporate(&symbol.id, crate::provider::now_ms(), || {
        let events = Yahoo::default().corporate(symbol);
        let mut whole = events.is_ok();
        let mut c = events.unwrap_or_default();
        if crate::earnings::applies(symbol) {
            let (earnings, all) = crate::earnings::fetch(symbol, cache);
            c.earnings = earnings;
            whole &= all;
        }
        (c, whole)
    })
}

/// Gives the charts of `symbol` its events, bars adjusted for the splits.
fn give_corporate(shared: &Shared, symbol: &Symbol, c: crate::yahoo::Corporate) {
    if !c.splits.is_empty() {
        let mut st = shared.lock();
        st.splits = c.splits.clone();
        let tz = TimeZone::get(&symbol.timezone).unwrap_or(TimeZone::UTC);
        if crate::yahoo::split_adjust(&st.bars, &st.splits, &tz).is_some() {
            shared.publish(&mut st);
        }
    }
    if !c.dividends.is_empty() || !c.splits.is_empty() || !c.earnings.is_empty() {
        shared.corporate(c);
    }
}

/// Asks again, on a thread of its own, until everything came or the charts
/// are gone. It used to wait for another interval or symbol (issue #165).
fn retry_corporate(shared: Arc<Shared>, symbol: Symbol, cache: Option<Cache>, mut had: crate::yahoo::Corporate) {
    std::thread::spawn(move || {
        for secs in CORPORATE_RETRIES {
            for _ in 0..secs {
                std::thread::sleep(Duration::from_secs(1));
                if !shared.watched() {
                    return;
                }
            }
            let (c, whole) = ask_corporate(&symbol, cache.as_ref());
            if c != had {
                give_corporate(&shared, &symbol, c.clone());
                had = c;
            }
            if whole {
                return;
            }
        }
    });
}

impl Session {
    fn run(
        shared: Arc<Shared>,
        symbol: Symbol,
        tf: Timeframe,
        ext: bool,
        dir: PathBuf,
        demo: bool,
        cmds: Receiver<Cmd>,
    ) {
        // Pre- and after-hours bars, for US stocks and funds on intraday
        // intervals, from whichever source serves the symbol (Yahoo,
        // Alpaca or IBKR). Cached apart from the regular-hours ones.
        let ext = ext && has_ext(&symbol, tf, demo);
        let extended = ext.then(|| extended_provider(&symbol, tf)).flatten();
        let ext = extended.is_some();
        let provider: Arc<dyn Provider> = extended.unwrap_or_else(|| provider_for(&symbol, demo));
        let mut cache_id = provider.cache_id(&symbol);
        if ext {
            cache_id.push_str(EXT_CACHE);
        }
        let Some(base) = resample::choose_base(tf, &provider.natives()) else {
            shared.status(Status::Error(no_bars(&symbol, tf)));
            return;
        };
        // Demo data is made up on the spot; never cache it. Nor a custom
        // index: its members and weights can change under the same name.
        let cache = if demo || crate::expr::is_custom(&symbol.id) {
            None
        } else {
            Cache::open(&dir).ok()
        };
        Session::new(shared, cache_id, symbol, tf, base, provider, cache, cmds).main();
    }

    #[allow(clippy::too_many_arguments)]
    fn new(
        shared: Arc<Shared>,
        cache_id: String,
        symbol: Symbol,
        tf: Timeframe,
        base: Timeframe,
        provider: Arc<dyn Provider>,
        cache: Option<Cache>,
        cmds: Receiver<Cmd>,
    ) -> Session {
        let s = Session {
            shared,
            cache_id,
            symbol,
            tf,
            base,
            provider,
            cache,
            gap: None,
            cmds,
        };
        s.shared.shape(Shape {
            symbol: s.symbol.clone(),
            tf,
            base,
            tz: TimeZone::get(&s.symbol.timezone).unwrap_or(TimeZone::UTC),
            whole: s.provider.whole_history(base),
            first: s.wanted(),
        });
        s
    }

    fn status(&self, status: Status) {
        self.shared.status(status);
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.shared.lock()
    }

    /// Base bars wanted for the first view.
    fn wanted(&self) -> usize {
        if self.base == self.tf {
            return INITIAL;
        }
        (INITIAL / 2 * resample::base_per_bar(self.tf, self.base)).min(MAX_BASE)
    }

    fn save(&self, bars: &[Bar]) {
        if let Some(c) = &self.cache {
            let _ = c.save(&self.cache_id, self.base, bars);
        }
    }

    /// Gets the series up to date: cache first (shown at once), then the
    /// missing tail from the network.
    fn load(&mut self) -> Result<(), Error> {
        let wanted = self.wanted();
        let blank = self.state().bars.is_empty();
        if let Some(c) = self.cache.as_ref().filter(|_| blank) {
            let cached = c.last(&self.cache_id, self.base, wanted).unwrap_or_default();
            if !cached.is_empty() {
                let mut st = self.state();
                st.bars = cached;
                self.shared.publish(&mut st);
            }
        }
        // (Never held during a request: see `shared.rs`.)
        let (last, start) = {
            let st = self.state();
            let last = st.bars.last().map(|b| b.time);
            (last, last.map_or(0, |_| overlap_start(&st.bars)))
        };
        // Whether the answer takes the place of the bars there are.
        let mut anew = false;
        let fresh = match last {
            // History the source can't give again is kept, whatever the
            // gap (the source tops up only so far back).
            Some(_) if self.provider.recorded() => {
                let fresh = self.provider.since(&self.symbol, self.base, start)?;
                crate::oi::observe_all(&self.state().bars, fresh)
            }
            Some(cached) if bars_behind(cached, self.base) > wanted => {
                // Too far behind to patch: the newest bars first. The
                // cached ones stay (the source may no longer have
                // them); scrolling back fills the days between first.
                let fresh = self.provider.latest(&self.symbol, self.base, wanted)?;
                // An empty answer doesn't take the place of what's there.
                if let Some(f) = fresh.first() {
                    anew = true;
                    self.gap = (f.time > cached).then_some(cached);
                    // They meet, and don't agree: a split since (as below).
                    if history_changed(&self.state().bars, &fresh)
                        && let Some(c) = &self.cache
                    {
                        let _ = c.clear(&self.cache_id, self.base);
                    }
                }
                fresh
            }
            Some(_) => {
                let fresh = self.provider.since(&self.symbol, self.base, start)?;
                let changed = history_changed(&self.state().bars, &fresh);
                if changed {
                    // A split or bonus was adjusted into the provider's
                    // history: the cached bars are in old units.
                    let fresh = self.provider.latest(&self.symbol, self.base, wanted)?;
                    if !fresh.is_empty() {
                        if let Some(c) = &self.cache {
                            let _ = c.clear(&self.cache_id, self.base);
                        }
                        anew = true;
                    }
                    fresh
                } else {
                    fresh
                }
            }
            None => self.provider.latest(&self.symbol, self.base, wanted)?,
        };
        self.save(&fresh);
        {
            let mut st = self.state();
            if anew {
                st.bars.clear();
                st.complete = false;
            }
            for b in fresh {
                st.upsert(b);
            }
            self.shared.publish(&mut st);
        }
        // A new listing's few days don't fill one week, so nothing shows
        // until the source says there's nothing older.
        for chart in self.shared.blank() {
            self.more(chart);
        }
        Ok(())
    }

    /// Older history for one viewer: what another has already loaded, else
    /// from the cache if it has some, else the network.
    fn more(&mut self, chart: u64) {
        let n = if self.base == self.tf { MORE } else { self.wanted() / 2 };
        let Some(loaded) = self.shared.before(chart) else {
            return;
        };
        let failed = (loaded < n).then(|| self.older(n)).flatten();
        self.shared.reach_back(chart, n);
        if let Some(e) = failed {
            self.shared.status_of(chart, Status::Offline(e.to_string()));
        }
    }

    /// Loads up to `n` bars from before the first one; the error when the
    /// source couldn't be asked (bars the cache had are in all the same).
    fn older(&mut self, n: usize) -> Option<Error> {
        let first = {
            let st = self.state();
            if st.complete {
                return None;
            }
            st.bars.first()?.time
        };
        // The days between the cached bars and the newest download: from
        // the source, only bars inside the hole (nothing twice).
        if let Some(gap) = self.gap {
            match self.provider.before(&self.symbol, self.base, first, n) {
                Ok(mut net) => {
                    net.retain(|b| b.time < first);
                    let reached = net.first().map(|b| b.time);
                    let cached = self.cache.as_ref().filter(|_| reached.is_some_and(|t| t <= gap));
                    let cached = cached.and_then(|c| c.before(&self.cache_id, self.base, gap + 1, n.max(2)).ok());
                    let cached = cached.unwrap_or_default();
                    if history_changed(&cached, &net) {
                        // A split or bonus was adjusted in since they were
                        // cached: none of them fits what's here.
                        if let Some(c) = &self.cache {
                            let _ = c.clear(&self.cache_id, self.base);
                        }
                        self.gap = None;
                        let mut st = self.state();
                        st.bars.splice(0..0, net);
                        self.save(&st.bars);
                        return None;
                    }
                    let met = net.iter().any(|b| b.time > gap);
                    net.retain(|b| b.time > gap);
                    // Reached the cache, or the source has no more. (The
                    // newest cached bar may have been forming: it tells
                    // nothing about the rest, so one page more.)
                    let told = cached.len() < 2 || reached.is_some_and(|t| t <= cached[cached.len() - 2].time);
                    if !met || (reached.is_none_or(|t| t <= gap) && told) {
                        self.gap = None;
                    }
                    if !net.is_empty() {
                        self.save(&net);
                        self.state().bars.splice(0..0, net);
                        return None;
                    }
                }
                // The cache's older bars would skip the hole: ask again.
                Err(e) => return Some(e),
            }
        }
        let mut older = self
            .cache
            .as_ref()
            .and_then(|c| c.before(&self.cache_id, self.base, first, n).ok())
            .unwrap_or_default();
        let mut failed = None;
        if older.len() < n {
            let end = older.first().map(|b| b.time).unwrap_or(first);
            match self.provider.before(&self.symbol, self.base, end, n - older.len()) {
                Ok(net) => {
                    if net.is_empty() {
                        self.state().complete = true;
                    }
                    self.save(&net);
                    older.splice(0..0, net);
                }
                // The cache's bars still show (issue #70); the chart asks
                // again once they're in, and stops when there are none.
                Err(e) => failed = Some(e),
            }
        }
        self.state().bars.splice(0..0, older);
        failed
    }

    /// Waits `d` before the next attempt, still answering More and Stop; a
    /// chart that joins meanwhile ends the wait. False once all have closed.
    fn wait(&mut self, d: Duration) -> bool {
        let until = Instant::now() + d;
        while Instant::now() < until {
            if !self.handle_cmds() {
                return false;
            }
            if self.shared.retry() {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        true
    }

    /// Drains pending commands. Returns false when every chart closed.
    fn handle_cmds(&mut self) -> bool {
        while let Ok(cmd) = self.cmds.try_recv() {
            match cmd {
                Cmd::More(chart) => self.more(chart),
                Cmd::Stop => return false,
            }
        }
        true
    }

    /// Dividends, splits and earnings, for stocks and funds (from Yahoo,
    /// whichever source serves the prices). Demo stocks get
    /// made-up earnings.
    fn corporate(&mut self, demo: bool) {
        use opentern_core::AssetKind;
        let stocky = matches!(self.symbol.kind, AssetKind::Stock | AssetKind::Fund)
            && matches!(
                self.symbol.exchange(),
                "NASDAQ" | "NYSE" | "AMEX" | "NSE" | "BSE" | "YAHOO" | opentern_core::b3::EXCHANGE
            );
        if !stocky {
            return;
        }
        if demo {
            if crate::earnings::applies(&self.symbol) {
                self.shared.corporate(crate::yahoo::Corporate {
                    earnings: crate::earnings::made_up(&self.symbol, crate::provider::now_ms()),
                    ..Default::default()
                });
            }
            return;
        }
        let (c, whole) = ask_corporate(&self.symbol, self.cache.as_ref());
        if !whole {
            let cache = self.cache.as_ref().and_then(Cache::again);
            retry_corporate(self.shared.clone(), self.symbol.clone(), cache, c.clone());
        }
        give_corporate(&self.shared, &self.symbol, c);
    }

    fn main(&mut self) {
        let mut backoff = Duration::from_secs(1);
        let mut asked_corporate = false;
        loop {
            let mut blocked = false;
            // Whoever joined before this attempt is served by it.
            self.shared.retry();
            let mut pauses = crate::awake::pauses();
            let mut loaded_at = crate::provider::now_ms();
            // Whether the bars there are lack none.
            let mut whole = false;
            match self.load() {
                Ok(()) => {
                    whole = true;
                    self.shared.loaded(pauses);
                    // The answer came: any earlier error goes away now,
                    // not when the stream's first price arrives.
                    self.status(Status::Live);
                    if !asked_corporate {
                        asked_corporate = true;
                        self.corporate(self.cache.is_none());
                    }
                }
                // Closed mid-download: nothing more to say (the same
                // chart may already be showing its new session).
                Err(_) if crate::limits::cancelled() => return,
                // A region block is the same answer however often it's asked:
                // reconnecting every few seconds only fills the log, so say
                // why and wait long before trying again.
                Err(e) if e.permanent() => {
                    blocked = true;
                    let msg = e.to_string();
                    if self.state().bars.is_empty() {
                        self.status(Status::Error(msg));
                    } else {
                        self.status(Status::Offline(msg));
                    }
                }
                Err(e) if self.state().bars.is_empty() => self.status(Status::Error(e.to_string())),
                Err(e) => self.status(Status::Offline(e.to_string())),
            }
            if !self.handle_cmds() {
                return;
            }
            if blocked {
                // Nothing to stream: the service that would stream is the one
                // refusing.
                if !self.wait(crate::provider::BLOCKED_RETRY) {
                    return;
                }
                continue;
            }
            let started = Instant::now();
            let mut live = false;
            let mut closed = false;
            let mut paused = false;
            let mut tried = Instant::now();
            let mut again = RELOAD;
            // A second handle, so requests handled mid-stream (older
            // history) can still use the provider.
            let provider = self.provider.clone();
            let (symbol, base) = (self.symbol.clone(), self.base);
            let result = provider.stream(&symbol, base, &mut |item| {
                // The computer slept: what came meanwhile is missing, and
                // the connection is likely dead without saying so.
                if crate::awake::pauses() != pauses {
                    paused = true;
                    return false;
                }
                if let Live::Bar(b) = item {
                    // The bars that are missing: the download failed though
                    // the stream works, or a bar ended between the two.
                    let ended = !live && whole && self.ended_since(&b, loaded_at);
                    if ended || (!whole && tried.elapsed() >= again) {
                        (tried, again) = (Instant::now(), (again * 2).min(RELOAD * 6));
                        let (p, at) = (crate::awake::pauses(), crate::provider::now_ms());
                        whole = self.load().is_ok();
                        if whole {
                            (pauses, loaded_at) = (p, at);
                            self.shared.loaded(p);
                        } else {
                            self.shared.hole();
                        }
                    }
                    if !live {
                        live = true;
                        self.status(Status::Live);
                    }
                    self.tick(b);
                }
                if !self.handle_cmds() {
                    closed = true;
                    return false;
                }
                true
            });
            if closed {
                let last = self.state().bars.last().copied();
                if let Some(last) = last {
                    self.save(&[last]);
                }
                return;
            }
            if paused {
                self.status(Status::Offline("The live connection closed. Reconnecting…".into()));
                backoff = Duration::from_secs(1);
                continue;
            }
            // A stream that carried prices for a while is healthy: the next
            // reconnect needn't wait (an unstable proxy used to push this to
            // 30 s). One that drops right after its first price isn't, or a
            // network that keeps cutting it would reconnect, and download
            // the history again, every second.
            if (live && started.elapsed() > STEADY) || started.elapsed() > Duration::from_secs(60) {
                backoff = Duration::from_secs(1);
            }
            // The stream refused for this region (at its handshake): the same
            // long wait as a refused download, without "Reconnecting…".
            if let Err(e) = &result
                && e.permanent()
            {
                self.status(Status::Offline(e.to_string()));
                if !self.wait(crate::provider::BLOCKED_RETRY) {
                    return;
                }
                continue;
            }
            let msg = match result {
                Err(e) => e.to_string(),
                Ok(()) => "The live connection closed.".into(),
            };
            self.status(Status::Offline(format!("{msg} Reconnecting…")));
            if !self.wait(backoff) {
                return;
            }
            backoff = (backoff * 2).min(Duration::from_secs(10));
        }
    }

    /// Whether the newest bar there is ended after it was downloaded (at
    /// `at`) and `b`, a stream's first, is a later one: its last prices were
    /// never heard.
    fn ended_since(&self, b: &Bar, at: i64) -> bool {
        let Some(last) = self.state().bars.last().map(|l| l.time) else {
            return false;
        };
        b.time > last && self.base.millis().is_some_and(|step| at < last + step)
    }

    fn tick(&mut self, b: Bar) {
        let mut st = self.state();
        let prev = st.bars.last().copied();
        // A day that's over came again with other numbers: it takes the
        // place of the one shown (a tick only moves the newest bar). Not in
        // an index of the user's: each member's would redraw it.
        if let Some(p) = prev
            && b.time < p.time
            && st.bars.first().is_some_and(|f| b.time >= f.time)
            && !self.base.is_intraday()
            && !self.provider.recorded()
            && !crate::expr::is_custom(&self.symbol.id)
        {
            let i = st.bars.binary_search_by_key(&b.time, |x| x.time);
            if i.map_or(true, |i| st.bars[i] != b) {
                st.upsert(b);
                self.shared.publish(&mut st);
                drop(st);
                self.save(&[b]);
            }
            return;
        }
        let b = match prev {
            Some(p) if self.provider.recorded() => crate::oi::observe(&p, &b),
            _ => b,
        };
        let started = st.upsert(b);
        self.shared.tick(&mut st, b);
        drop(st);
        // A new bar started, so the previous one is final: keep it.
        if let Some(p) = prev.filter(|_| started) {
            self.save(&[p]);
        }
    }
}

/// How soon a download that failed is tried again while the stream works;
/// longer each time.
const RELOAD: Duration = Duration::from_secs(10);

/// Sends quotes, and derives quotes for formulas (`BTCUSDT/ETHUSDT`) from
/// their legs' quotes.
struct Quoter {
    out: Out,
    exprs: Vec<(String, crate::expr::Expr, Vec<String>)>,
    last: HashMap<String, Priced>,
    /// The symbols followed now (None: any): a late answer for one taken
    /// off the list isn't sent.
    wanted: Option<std::collections::HashSet<String>>,
    /// Set once its worker stops: nothing more is sent.
    stopped: Arc<AtomicBool>,
}

/// A quote as it can be (`sane`): None when its price can't, and an
/// impossible previous close is the one `had` before, else 0 (unknown: no
/// change is shown).
fn possible(id: &str, (last, prev, traded): Priced, had: Option<Priced>) -> Option<Priced> {
    let prices = crate::sane::Prices::of(id);
    let near = had.map(|h| h.0).or(Some(prev).filter(|p| p.is_finite() && *p != 0.0));
    if !prices.can_be(last, near) {
        return None;
    }
    let prev = match prices.can_be(prev, Some(last)) {
        true => prev,
        false => had.map_or(0.0, |h| h.1),
    };
    Some((last, prev, traded))
}

impl Quoter {
    fn emit(&self, e: Event) {
        if !self.stopped.load(Ordering::Relaxed) {
            self.out.send(e);
        }
    }

    fn send(&mut self, id: String, q: Priced) {
        self.set(id.clone(), q);
        self.formulas(&[id]);
    }

    /// A symbol's quote, without working out the formulas that use it (a
    /// batch does that once, at the end).
    fn set(&mut self, id: String, q: Priced) {
        if self.wanted.as_ref().is_some_and(|w| !w.contains(&id)) {
            return;
        }
        let Some(q) = possible(&id, q, self.last.get(&id).copied()) else {
            return;
        };
        self.last.insert(id.clone(), q);
        let (last, prev, traded) = q;
        self.emit(Event::Quote { id, last, prev, traded });
    }

    /// Quotes for the formulas (custom indices) using any of `changed`.
    fn formulas(&self, changed: &[String]) {
        for (eid, e, legs) in &self.exprs {
            if !legs.iter().any(|l| changed.contains(l)) {
                continue;
            }
            let qs: Option<Vec<Priced>> = legs.iter().map(|l| self.last.get(l).copied()).collect();
            if let Some(qs) = qs {
                let l: Vec<f64> = qs.iter().map(|q| q.0).collect();
                let p: Vec<f64> = qs.iter().map(|q| q.1).collect();
                self.emit(Event::Quote {
                    id: eid.clone(),
                    last: e.eval(&l),
                    prev: e.eval(&p),
                    // As old as its oldest leg.
                    traded: qs.iter().map(|q| q.2).min().flatten(),
                });
            }
        }
    }
}

/// How many `base` bars the cache's last bar (opened at `last`) is behind
/// now. A bar from the future (this computer's clock running behind the
/// exchange's) counts as none behind: it used to wrap round to a huge
/// number and throw the whole cache away on every load.
fn bars_behind(last: i64, base: Timeframe) -> usize {
    let gap = (crate::provider::now_ms() - last).max(0);
    usize::try_from(gap / base.millis().unwrap_or(86_400_000).max(1)).unwrap_or(usize::MAX)
}

/// A Yahoo quote is asked for this often while its market trades (US
/// stocks: with pre-market and after hours), from 5 minutes before the
/// open to 5 minutes after the close (`calendar::near_trading`)…
const QUOTE_EVERY: i64 = 30_000;
/// …and this often while it's shut, as a safety net (one more look right
/// after the close catches the final price).
const QUOTE_SHUT: i64 = 300_000;

/// How often a keyed provider's quote (two daily bars, one request) is
/// asked for while its market trades, within each provider's published
/// limits: OANDA allows 120 requests a second; Alpaca's free plan 200 a
/// minute; Upstox 250 a minute and 1,000 per 30 minutes; IBKR's history
/// 50 a minute. Those three also carry the charts' own polls, so they
/// stay at 30 s.
///
/// With `n` symbols from `source`: these cost a request each, so a long
/// list slows down rather than use up what the charts need (Alpaca: 60 of
/// its 200 a minute, IBKR: 20 of 50). Upstox takes 500 in one.
fn keyed_every(source: &str, n: usize) -> i64 {
    let n = n as i64;
    match source {
        "oanda" => 10_000.max(n * 100),
        "alpaca" => QUOTE_EVERY.max(n * 1_000),
        "ibkr" => QUOTE_EVERY.max(n * 3_000),
        _ => QUOTE_EVERY,
    }
}

/// Whether a keyed symbol last asked for at `at` is due at `now`: at its
/// provider's pace while its market trades (5 minutes either side
/// included), one more look after the close, else every 5 minutes.
fn keyed_due(sym: &Symbol, every: i64, at: Option<i64>, now: i64) -> bool {
    let Some(at) = at else { return true };
    let m = opentern_core::calendar::Market::of(sym);
    let age = now - at;
    age >= QUOTE_SHUT.max(every)
        || (age >= every
            && (opentern_core::calendar::near_trading(m, now) || opentern_core::calendar::closed_between(m, at, now)))
}

/// The quote worker's Yahoo symbols, fetched together: spark answers
/// twenty a request and shares its replies with the market overview
/// (`overview::sparks`); a ticker spark leaves out is asked on its own.
struct YahooQuotes {
    syms: Arc<Vec<Symbol>>,
    /// When each symbol was last asked for (ms).
    tried: HashMap<String, i64>,
    /// The newest spark used per ticker (fetched here or by the overview).
    seen: HashMap<String, Instant>,
    /// When each symbol's extended-hours price was last asked for on its
    /// own (ms): every US stock's overnight, and in pre-market and after
    /// hours those of the stocks Alpaca or IBKR serve.
    beside: HashMap<String, i64>,
    round: Option<Instant>,
}

/// How often `n` Yahoo symbols are asked for while they trade (ms): a
/// request takes 20, and a long list (a screen over an index) slows down
/// rather than ask more than 30 times a minute.
fn yahoo_every(n: usize) -> i64 {
    QUOTE_EVERY.max(n.div_ceil(20) as i64 * 2_000)
}

impl YahooQuotes {
    fn due(&self, s: &Symbol, now: i64, every: i64) -> bool {
        let Some(&at) = self.tried.get(&s.id) else {
            return true;
        };
        let m = opentern_core::calendar::Market::of(s);
        let age = now - at;
        age >= QUOTE_SHUT
            || (age >= every
                && (opentern_core::calendar::near_trading(m, now)
                    || opentern_core::calendar::closed_between(m, at, now)))
    }

    /// The extended-hours prices that don't come with a quote.
    fn poll_beside(&mut self, q: &Mutex<Quoter>, now: i64) {
        use opentern_core::calendar::Extended;
        let Some(session) = opentern_core::calendar::us_extended(now) else {
            return;
        };
        let night = session == Extended::Night;
        let mine: Vec<(&Symbol, String)> = self
            .syms
            .iter()
            .filter(|s| night || !yahoo_routed(s))
            .filter_map(|s| Some((s, crate::night::ticker(s)?)))
            .collect();
        let age = |id: &str| self.beside.get(id).map_or(i64::MAX, |at| now - at);
        if !mine.iter().any(|(s, _)| age(&s.id) >= QUOTE_EVERY) {
            return;
        }
        // (Those nearly due go along: one request for the list.)
        let due: Vec<(&Symbol, String)> = mine
            .into_iter()
            .filter(|(s, _)| age(&s.id) >= QUOTE_EVERY / 2)
            .collect();
        let tickers: Vec<String> = due.iter().map(|(_, t)| t.clone()).collect();
        let prices: HashMap<String, Option<crate::yahoo::Ext>> = match night {
            true => crate::night::prices(&tickers)
                .into_iter()
                .map(|(t, n)| (t, n.ext(now)))
                .collect(),
            false => crate::overview::sparks(&tickers, "5d")
                .into_iter()
                .map(|(t, s)| (t, crate::yahoo::Ext::at(now, s.price, s.regular)))
                .collect(),
        };
        let ids: Vec<String> = due.iter().map(|(s, _)| s.id.clone()).collect();
        for (id, t) in ids.into_iter().zip(&tickers) {
            // (No answer: what's shown stays until it's too old.)
            if let Some(ext) = prices.get(t) {
                lock(q).emit(Event::Extended {
                    id: id.clone(),
                    ext: *ext,
                });
            }
            self.beside.insert(id, now);
        }
    }

    fn poll(&mut self, yahoo: &Yahoo, q: &Mutex<Quoter>) {
        if self.round.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.round = Some(Instant::now());
        self.poll_beside(q, crate::provider::now_ms());
        let generation = QUOTE_GENERATION.load(Ordering::Acquire);
        let now = crate::provider::now_ms();
        let mut sent = Vec::new();
        // Sparks the market overview fetched since: used at once (and the
        // symbol's next turn counted from them), so the watchlist and the
        // map change together instead of up to 30 s apart.
        let routed: Vec<(Symbol, String)> = self
            .syms
            .iter()
            .filter(|s| yahoo_routed(s))
            .map(|s| (s.clone(), crate::yahoo::ticker(&s.id)))
            .filter(|(_, t)| !t.ends_with("=X"))
            .collect();
        let tickers: Vec<String> = routed.iter().map(|(_, t)| t.clone()).collect();
        let fresh = crate::overview::cached_sparks(&tickers);
        for (s, t) in &routed {
            let Some((at, sp)) = fresh.get(t) else { continue };
            if self.seen.get(t).is_some_and(|seen| seen >= at) {
                continue;
            }
            self.seen.insert(t.clone(), *at);
            self.tried.insert(s.id.clone(), now - at.elapsed().as_millis() as i64);
            if let Some((last, prev)) = sp.quote(matches!(s.exchange(), "NSE" | "BSE")) {
                lock(q).set(s.id.clone(), (last, prev, sp.traded()));
                sent.push(s.id.clone());
            }
            if opentern_core::calendar::has_extended_hours(s) && !opentern_core::calendar::us_night(now) {
                let ext = crate::yahoo::Ext::at(now, sp.price, sp.regular);
                lock(q).emit(Event::Extended { id: s.id.clone(), ext });
            }
        }
        // Symbols a keyed provider serves (keys can change while running)
        // are the worker's other loop's.
        let every = yahoo_every(self.syms.iter().filter(|s| yahoo_routed(s)).count());
        let due: Vec<Symbol> = self
            .syms
            .iter()
            .filter(|s| yahoo_routed(s) && self.due(s, now, every))
            .cloned()
            .collect();
        if due.is_empty() {
            lock(q).formulas(&sent);
            return;
        }
        let tickers: Vec<String> = due.iter().map(|s| crate::yahoo::ticker(&s.id)).collect();
        // Spark rounds currencies to four decimals (EURUSD's 1.099288
        // came as 1.0993): they're asked on their own.
        let batched: Vec<String> = tickers.iter().filter(|t| !t.ends_with("=X")).cloned().collect();
        let sparks = crate::overview::sparks(&batched, "5d");
        let got = Instant::now();
        for t in sparks.keys() {
            self.seen.insert(t.clone(), got);
        }
        for (s, t) in due.iter().zip(&tickers) {
            self.tried.insert(s.id.clone(), now);
            let spark = sparks.get(t);
            let quote = match spark {
                Some(sp) => {
                    let q = sp.quote(matches!(s.exchange(), "NSE" | "BSE"));
                    q.map(|(last, prev)| (last, prev, sp.traded()))
                }
                // Nothing came back at all: the network, not the ticker.
                None if sparks.is_empty() && !batched.is_empty() => None,
                None => yahoo.quote_at(s).ok(),
            };
            if generation != QUOTE_GENERATION.load(Ordering::Acquire) {
                return;
            }
            if let Some(quote) = quote {
                lock(q).set(s.id.clone(), quote);
                sent.push(s.id.clone());
            }
            if opentern_core::calendar::has_extended_hours(s)
                && !opentern_core::calendar::us_night(now)
                && (spark.is_some() || opentern_core::calendar::us_extended(now).is_none())
            {
                let ext = spark.and_then(|sp| crate::yahoo::Ext::at(now, sp.price, sp.regular));
                lock(q).emit(Event::Extended { id: s.id.clone(), ext });
            }
        }
        lock(q).formulas(&sent);
    }
}

/// What the quote worker is told.
enum QuoteCmd {
    /// Follow these symbols (and only these) from now on.
    Set(Vec<Symbol>),
}

/// A list of symbols a polling thread reads each round.
type List = Arc<RwLock<Arc<Vec<Symbol>>>>;

/// Follows the prices of the list `Request::Quotes` last gave, for as long
/// as the app runs. A new list (a coin switched on the chart counts)
/// starts only what's new and stops only what's gone (issue #76): the
/// exchanges' streams take or drop single pairs on their connections
/// (`pricefeed`), and Yahoo and the keyed providers keep each symbol's
/// last ask, so a symbol back on the list is asked for when it's due, not
/// at once. Before, every list started everything over: each pair
/// reconnected, every Yahoo symbol and keyed symbol was asked for again,
/// and a user switching coins got blocked by Bybit.
fn quote_worker(demo: bool, dir: PathBuf, cmds: Receiver<QuoteCmd>, out: Out) {
    let stopped = Arc::new(AtomicBool::new(false));
    // However this worker ends, its threads and streams stop with it.
    let _stop = StopOnDrop(stopped.clone());
    let q = Arc::new(Mutex::new(Quoter {
        out: out.clone(),
        exprs: Vec::new(),
        last: HashMap::new(),
        wanted: Some(Default::default()),
        stopped: stopped.clone(),
    }));
    // Every streamed price comes through one channel and is handed on the
    // moment it arrives (`hand_on`); each source runs on a thread of its
    // own, so a slow one (Yahoo taking seconds to answer) never holds up
    // the others' prices (issue #52).
    let (tx, rx) = unbounded();
    let snap: crate::pricefeed::Snap = Arc::new(daily_snapshot);
    let mut feeds: HashMap<&'static str, crate::pricefeed::Streams> = HashMap::new();
    let polled: List = Default::default();
    let mut polling = false;
    let mut current: (Vec<String>, u64) = Default::default();
    let mut set = |symbols: Vec<Symbol>, weights: u64| {
        let symbols = carry_on(&dir, demo, symbols, &out);
        let ids: Vec<String> = symbols.iter().map(|s| s.id.clone()).collect();
        // (The same list still counts when an index's weights changed.)
        if (&ids, &weights) == (&current.0, &current.1) {
            return;
        }
        current = (ids, weights);
        let (exprs, plain) = quote_legs(symbols);
        {
            let mut q = lock(&q);
            q.wanted = Some(plain.iter().map(|s| s.id.clone()).collect());
            // New formulas from legs already quoted, at once.
            let legs: Vec<String> = exprs.iter().flat_map(|(_, _, l)| l.clone()).collect();
            q.exprs = exprs;
            q.formulas(&legs);
        }
        if demo {
            let now = crate::provider::now_ms();
            let mut q = lock(&q);
            for s in &plain {
                let (last, prev) = demo::quote(s);
                q.send(s.id.clone(), (last, prev, Some(now)));
                // US stocks and funds: extended-hours prices beside the
                // regular ones.
                if opentern_core::calendar::has_extended_hours(s) {
                    let ext = crate::yahoo::Ext::made_up(now, last * (1.0 + (last.fract() - 0.5) * 0.03), last);
                    q.emit(Event::Extended { id: s.id.clone(), ext });
                }
            }
            return;
        }
        // The crypto exchanges' streams, one set of connections each.
        let mut groups: HashMap<&'static str, Vec<Symbol>> = HashMap::new();
        let mut asked: Vec<Symbol> = Vec::new();
        for s in plain {
            match crate::pricefeed::feed_of(&s) {
                Some(f) => groups.entry(f).or_default().push(s),
                None => asked.push(s),
            }
        }
        feeds.retain(|name, _| groups.contains_key(name));
        for (name, syms) in &groups {
            if !feeds.contains_key(name) {
                let Some(feed) = crate::pricefeed::feed(name) else {
                    continue;
                };
                feeds.insert(name, crate::pricefeed::Streams::new(feed, snap.clone(), tx.clone()));
            }
            if let Some(f) = feeds.get_mut(name) {
                f.set(syms);
            }
        }
        // The rest are asked for: Yahoo's symbols, and the keyed providers'
        // (Alpaca, Upstox, OANDA, …), each on a thread of its own. Which
        // ones are whose can change while running (keys added or removed),
        // so both get them all and pick theirs each round.
        *polled.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(asked);
        if !polling {
            polling = true;
            let (yl, yq, ys) = (polled.clone(), q.clone(), stopped.clone());
            spawn_named("quote-yahoo", move || yahoo_quotes(&yl, &yq, &ys));
            for part in KEYED {
                let (kl, kq, ks) = (polled.clone(), q.clone(), stopped.clone());
                spawn_named("quote-keyed", move || keyed_quotes(part, &kl, &kq, &ks));
            }
        }
    };
    // The list as last given, and the weights its indices were read with.
    let mut list: Vec<Symbol> = Vec::new();
    let mut weights = crate::expr::customs_changed();
    hand_on(&q, &rx, &mut || {
        let mut new = false;
        loop {
            match cmds.try_recv() {
                Ok(QuoteCmd::Set(symbols)) => (list, new) = (symbols, true),
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => return true,
            }
        }
        let now = crate::expr::customs_changed();
        let index = |s: &Symbol| crate::expr::is_custom(&s.id);
        if new || (now != weights && list.iter().any(index)) {
            weights = now;
            set(list.clone(), now);
        }
        false
    });
}

/// Formulas (custom indices too) and the plain symbols to follow: every
/// symbol not a formula, and every formula's legs.
type Formulas = Vec<(String, crate::expr::Expr, Vec<String>)>;

fn quote_legs(symbols: Vec<Symbol>) -> (Formulas, Vec<Symbol>) {
    let mut exprs = Vec::new();
    let mut plain: Vec<Symbol> = Vec::new();
    for s in symbols {
        let formula = crate::expr::custom_formula(&s.id).unwrap_or_else(|| s.id.clone());
        match crate::expr::parse(&formula) {
            Some((e, legs)) if crate::expr::is_expr(&formula) => {
                for l in &legs {
                    if !plain.iter().any(|p| p.id == *l) {
                        plain.push(Symbol {
                            timezone: crate::expr::guess_tz(l),
                            ..Symbol::bare(l)
                        });
                    }
                }
                exprs.push((s.id.clone(), e, legs));
            }
            _ => {
                if !plain.iter().any(|p| p.id == s.id) {
                    plain.push(s);
                }
            }
        }
    }
    (exprs, plain)
}

/// Sets its flag when dropped: the quote worker's threads stop with it,
/// even if it panics.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn spawn_named(name: &str, f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(f);
}

/// The quoter, whichever thread holds it last (a panic there leaves the
/// last prices as they were, still good).
fn lock(q: &Mutex<Quoter>) -> std::sync::MutexGuard<'_, Quoter> {
    q.lock().unwrap_or_else(|e| e.into_inner())
}

/// Hands streamed prices on as they arrive, with the formulas using them,
/// until `stop`.
fn hand_on(q: &Mutex<Quoter>, rx: &Receiver<(String, f64, f64)>, stop: &mut dyn FnMut() -> bool) {
    use crossbeam_channel::RecvTimeoutError;
    while !stop() {
        let first = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(item) => item,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
        };
        let mut q = lock(q);
        let mut changed: Vec<String> = Vec::new();
        for (id, last, prev) in std::iter::once(first).chain(rx.try_iter()) {
            if !changed.contains(&id) {
                changed.push(id.clone());
            }
            // (Streamed: it has just traded, in a market that never shuts.)
            q.set(id, (last, prev, Some(crate::provider::now_ms())));
        }
        q.formulas(&changed);
    }
}

/// Yahoo's symbols among the list: asked for in batches at their
/// markets' pace (`YahooQuotes`), until `stopped`. The list can change
/// between rounds; each symbol's last ask is kept.
fn yahoo_quotes(list: &List, q: &Mutex<Quoter>, stopped: &AtomicBool) {
    let yahoo = Yahoo::default();
    let mut yq = YahooQuotes {
        syms: Arc::default(),
        tried: HashMap::new(),
        seen: HashMap::new(),
        beside: HashMap::new(),
        round: None,
    };
    let mut generation = QUOTE_GENERATION.load(Ordering::Acquire);
    while !stopped.load(Ordering::Relaxed) {
        let current = QUOTE_GENERATION.load(Ordering::Acquire);
        if current != generation {
            generation = current;
            yq.tried.clear();
            yq.seen.clear();
            yq.beside.clear();
            yq.round = None;
        }
        yq.syms = list.read().unwrap_or_else(|e| e.into_inner()).clone();
        yq.poll(&yahoo, q);
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The keyed services with a thread each, since a long list is asked for
/// slowly and would hold up the others' prices; "" has the rest.
const KEYED: [&str; 4] = ["alpaca", "ibkr", "oanda", ""];

fn keyed_part(source: &str) -> &str {
    if KEYED.contains(&source) { source } else { "" }
}

/// The keyed providers' symbols among `syms` (Alpaca, Upstox, OANDA, …):
/// two daily bars each, as often as the provider's limits allow while the
/// market trades (`keyed_due`), until `stopped`.
fn keyed_quotes(part: &str, list: &List, q: &Mutex<Quoter>, stopped: &AtomicBool) {
    // When each symbol's quote was last asked for (ms), kept across lists.
    let mut tried: HashMap<String, i64> = HashMap::new();
    // Those Upstox answered without a price for: from their daily bars.
    let mut alone: HashMap<String, i64> = HashMap::new();
    let mut generation = QUOTE_GENERATION.load(Ordering::Acquire);
    while !stopped.load(Ordering::Relaxed) {
        let current = QUOTE_GENERATION.load(Ordering::Acquire);
        if current != generation {
            generation = current;
            tried.clear();
            alone.clear();
        }
        let syms = list.read().unwrap_or_else(|e| e.into_inner()).clone();
        let now = crate::provider::now_ms();
        let mine: Vec<(&Symbol, String)> = syms
            .iter()
            .filter(|s| !yahoo_routed(s))
            .map(|s| (s, source_of(s)))
            .filter(|(_, source)| keyed_part(source) == part)
            .collect();
        let mut many: HashMap<&str, usize> = HashMap::new();
        for (_, source) in &mine {
            *many.entry(source).or_default() += 1;
        }
        let due = |s: &Symbol, source: &str, tried: &HashMap<String, i64>| {
            keyed_due(s, keyed_every(source, many[source]), tried.get(&s.id).copied(), now)
        };
        // Upstox's together.
        let upstox: Vec<&Symbol> = mine
            .iter()
            .filter(|(s, source)| source == "upstox" && due(s, source, &tried))
            .map(|(s, _)| *s)
            .collect();
        if !upstox.is_empty() {
            tried.extend(upstox.iter().map(|s| (s.id.clone(), now)));
            if let Some(prices) = upstox_prices(&upstox, QUOTE_EVERY / 2)
                && generation == QUOTE_GENERATION.load(Ordering::Acquire)
            {
                let without: Vec<&Symbol> = upstox.into_iter().filter(|s| !prices.contains_key(&s.id)).collect();
                for (id, quote) in prices {
                    lock(q).send(id, quote);
                }
                let every = 60_000.max(without.len() as i64 * 10_000);
                for s in without {
                    if stopped.load(Ordering::Relaxed) {
                        return;
                    }
                    if alone.get(&s.id).is_some_and(|at| now - at < every) {
                        continue;
                    }
                    alone.insert(s.id.clone(), now);
                    if let Some(quote) = daily_quote(s) {
                        lock(q).send(s.id.clone(), quote);
                    }
                }
            }
        }
        for (s, source) in &mine {
            if stopped.load(Ordering::Relaxed) {
                return;
            }
            if source == "upstox" || !due(s, source, &tried) {
                continue;
            }
            tried.insert(s.id.clone(), now);
            if let Some(quote) = daily_quote(s)
                && generation == QUOTE_GENERATION.load(Ordering::Acquire)
            {
                lock(q).send(s.id.clone(), quote);
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// What an open interest search is for: the query without its "_OI", " OI"
/// or " OPEN INTEREST" (uppercase already).
fn oi_query(q: &str) -> Option<String> {
    let base = q
        .strip_suffix("_OI")
        .or_else(|| q.strip_suffix(" OPEN INTEREST"))
        .or_else(|| q.strip_suffix(" OI"))?
        .trim();
    (!base.is_empty()).then(|| base.to_string())
}

/// What search compares a symbol by, worked out once per list (not per
/// keystroke): its ticker and name in capitals without accents, the same
/// without punctuation, and a coin's full name.
struct Keys {
    full: String,
    t: String,
    d: String,
    ct: String,
    cd: String,
    coin: Option<String>,
}

fn keys(s: &Symbol) -> Keys {
    let full = s.ticker().to_uppercase();
    let mut t = full.clone();
    // A Hyperliquid builder dex's market ranks by its own name: "GOLD"
    // finds XYZ_GOLDUSDC.P as it finds GOLDUSDT.
    if s.exchange() == "HYPERLIQUID"
        && let Some((_, rest)) = t.split_once('_')
    {
        t = rest.to_string();
    }
    // "ITAUSA" finds "Itaúsa S.A.", "PETRÓLEO" finds "Petroleo".
    let d = unaccent(&s.description.to_uppercase());
    let coin = (s.kind == opentern_core::AssetKind::Crypto)
        .then(|| d.split_once(" / "))
        .flatten()
        .and_then(|(base, _)| {
            let base = base.trim();
            crate::feeds::COINS
                .iter()
                .find(|(b, n)| *b == base || n.to_uppercase() == base)
                .map(|(_, n)| n.to_uppercase())
        });
    Keys {
        ct: compact(&t),
        cd: compact(&d),
        full,
        t,
        d,
        coin,
    }
}

/// Ranks a symbol against a query: lower is better, None is no match. A
/// crypto pair whose base asset is the query ("ETH" → ETHUSDT) ranks just
/// after an exact ticker, with USDT pairs first.
fn rank(s: &Symbol, q: &str) -> Option<u32> {
    rank_by(s, &keys(s), &unaccent(q))
}

/// `work` on `items` split across the cores, the parts' answers joined in
/// order (search ranks tens of thousands of symbols per keystroke).
fn in_parts<T: Sync, R: Send>(items: &[T], work: impl Fn(&[T]) -> Vec<R> + Sync) -> Vec<R> {
    let n = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    if items.len() < 4096 || n < 2 {
        return work(items);
    }
    let size = items.len().div_ceil(n);
    std::thread::scope(|sc| {
        let parts: Vec<_> = items.chunks(size).map(|c| sc.spawn(|| work(c))).collect();
        parts.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    })
}

/// `rank` with the symbol's keys already worked out (`q` in capitals,
/// without accents).
fn rank_by(s: &Symbol, k: &Keys, q: &str) -> Option<u32> {
    let (full, t, d) = (&k.full, &k.t, &k.d);
    if *t == q {
        return Some(0);
    }
    // Other names for it ("fed funds" → EFFR).
    let aliases = opentern_core::search_aliases(&s.id);
    if aliases.contains(&q) {
        return Some(1);
    }
    if q.len() >= 3 && aliases.iter().any(|a| a.starts_with(q)) {
        return Some(30);
    }
    if s.id.starts_with("BINANCE:")
        && let Some(quote) = t.strip_prefix(q)
    {
        let pref = ["USDT", "USDC", "FDUSD", "BTC", "ETH", "EUR", "TRY"];
        if let Some(i) = pref.iter().position(|p| *p == quote) {
            return Some(1 + i as u32);
        }
    }
    let score = if t.starts_with(q) {
        20 + (t.len() - q.len()) as u32
    } else if full != t && full.starts_with(q) {
        20 + (full.len() - q.len()) as u32
    } else if let Some(r) = coin_name_rank(s, k, q) {
        r
    } else if d.starts_with(q) {
        50
    } else if word_starts(d, q) {
        55
    } else if t.contains(q) {
        70
    } else if d.contains(q) {
        90
    } else {
        return loose_rank(s, k, q).or_else(|| typo_rank(&k.ct, d, q));
    };
    Some(score)
}

/// Upper-case Latin letters without their accents (Á → A, Ç → C).
fn unaccent(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'A',
            'Ç' => 'C',
            'È' | 'É' | 'Ê' | 'Ë' => 'E',
            'Ì' | 'Í' | 'Î' | 'Ï' => 'I',
            'Ñ' => 'N',
            'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' => 'O',
            'Ù' | 'Ú' | 'Û' | 'Ü' => 'U',
            c => c,
        })
        .collect()
}

/// A word of `d` (after a space, a dash or a bracket) starts with `q`:
/// "MAHINDRA" in "KOTAK MAHINDRA BANK".
fn word_starts(d: &str, q: &str) -> bool {
    d.match_indices(q)
        .any(|(i, _)| i == 0 || d[..i].ends_with(|c: char| !c.is_alphanumeric()))
}

/// A coin found by its name ("BITCOIN", "SOL" → "SOLANA" too): the
/// exchanges describe pairs as "BTC / USDT", without it. Ranked like a
/// ticker match, preferring the same quotes.
fn coin_name_rank(s: &Symbol, k: &Keys, q: &str) -> Option<u32> {
    if q.len() < 3 {
        return None;
    }
    // "BTC / USDT" from the exchanges, "Bitcoin / TetherUS" in the starter
    // list (TradingView's wording): either names the coin (`keys`).
    let name = k.coin.as_ref()?;
    let (_, quote) = k.d.split_once(" / ")?;
    if !(name.starts_with(q) || compact(name).starts_with(&compact(q))) {
        return None;
    }
    let pref = ["USDT", "USDC", "FDUSD", "BTC", "ETH", "EUR", "TRY"];
    let quote = match quote.trim().trim_end_matches(" PERPETUAL") {
        "TETHERUS" => "USDT",
        q => q,
    };
    // The whole name first: "BITCOIN" is BTC before Bitcoin Cash.
    let whole = if compact(name) == compact(q) { 30 } else { 45 };
    Some(whole + pref.iter().position(|p| *p == quote).unwrap_or(9) as u32 + 10 * u32::from(s.ticker().ends_with(".P")))
}

/// A query one or two letters off a ticker or a word of the name
/// ("RELAINCE", "TESLE"): ranked after every real match. One edit for
/// short queries, two from seven letters; the start of a word is
/// compared too, so it works while still typing ("RELAIN").
fn typo_rank(ct: &str, d: &str, q: &str) -> Option<u32> {
    let n = q.chars().count();
    if n < 4 || !q.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let most = if n >= 7 { 2 } else { 1 };
    let close = |w: &str| {
        let w: Vec<char> = w.chars().collect();
        if w.len() + most < n {
            return false;
        }
        let whole = edits(&w, q, most) <= most;
        whole || (w.len() > n && edits(&w[..n], q, most) <= most)
    };
    if close(ct) {
        return Some(97);
    }
    d.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 4)
        .any(close)
        .then_some(99)
}

/// Edits (insert, delete, change, swap two neighbours) from `a` to `b`,
/// giving up past `most`.
fn edits(a: &[char], b: &str, most: usize) -> usize {
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > most {
        return most + 1;
    }
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        let mut low = usize::MAX;
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = v;
            low = low.min(v);
        }
        if low > most {
            return most + 1;
        }
    }
    d[n][m]
}

/// Letters and digits only: "S&P 500" and "SP500" read the same.
fn compact(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// A query that doesn't match as a whole: every word of it found in the
/// ticker, the name or the exchange ("NSE VIX" → India VIX, "nifty bank",
/// "apple nasdaq"), or the query with spaces and punctuation dropped
/// ("SP 500"). Ranks after whole matches.
fn loose_rank(s: &Symbol, k: &Keys, q: &str) -> Option<u32> {
    let ex = s.exchange().to_uppercase();
    let (ct, cd) = (&k.ct, &k.cd);
    let cq = compact(q);
    if !cq.is_empty() && (ct.contains(&cq) || cd.contains(&cq)) {
        return Some(if ct.starts_with(&cq) || cd.starts_with(&cq) {
            92
        } else {
            95
        });
    }
    let words: Vec<String> = q.split_whitespace().map(compact).filter(|w| !w.is_empty()).collect();
    if words.len() < 2 {
        return None;
    }
    let mut on_ticker = false;
    for w in &words {
        let in_ticker = ct.contains(w.as_str());
        let found = in_ticker || cd.contains(w.as_str()) || ex == *w || (w.len() >= 3 && ex.starts_with(w.as_str()));
        if !found {
            return None;
        }
        on_ticker |= in_ticker;
    }
    Some(if on_ticker { 96 } else { 98 })
}

/// Searches numbered from here are each answered, even when newer ones are
/// waiting (the agent's lookups); below it only the latest is (typing).
pub const SEARCH_ALL: u64 = 1 << 40;

/// Not a search: the keys changed, so the keyed symbol lists are fetched
/// at once rather than at the next search.
const KEYS_CHANGED: u64 = u64::MAX;

/// Binance pairs worth asking about when a search found no coin for `q`:
/// the query as a pair, and its USDT pair. Nothing for queries that can't
/// be a ticker or that already matched a coin.
pub(crate) fn coin_lookups(q: &str, hits: &[&Symbol]) -> Vec<String> {
    if q.len() < 2 || q.len() > 20 || !q.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Vec::new();
    }
    let coin = |s: &&&Symbol| s.kind == opentern_core::AssetKind::Crypto;
    if hits.iter().filter(coin).any(|s| s.ticker().starts_with(q)) {
        return Vec::new();
    }
    let quoted = ["USDT", "USDC", "FDUSD", "BTC", "ETH", "BNB", "TRY", "EUR"]
        .iter()
        .any(|x| q.len() > x.len() && q.ends_with(x));
    if quoted {
        vec![q.to_string()]
    } else {
        vec![format!("{q}USDT")]
    }
}

/// The Hyperliquid perpetuals that follow a US share or fund
/// (`NASDAQ:TSLA` → `HYPERLIQUID:XYZ_TSLAUSDC.P`).
fn hyperliquid_of(known: &[Symbol], s: &Symbol) -> Vec<Symbol> {
    use opentern_core::AssetKind;
    if !matches!(s.kind, AssetKind::Stock | AssetKind::Fund)
        || !matches!(s.exchange(), "NASDAQ" | "NYSE" | "AMEX" | "ARCA" | "BATS")
    {
        return Vec::new();
    }
    known
        .iter()
        .filter(|k| crate::hyperliquid::underlying(k) == Some(s.ticker()))
        .cloned()
        .collect()
}

/// A company in the results ("tesla" finds NASDAQ:TSLA) brings its
/// Hyperliquid perpetuals, ranked as it is so they sit right after it.
fn with_hyperliquid(known: &[Symbol], hits: &mut Vec<(u32, Symbol)>) {
    let lifts: Vec<(u32, Symbol)> = hits
        .iter()
        .flat_map(|(r, s)| hyperliquid_of(known, s).into_iter().map(move |p| (*r, p)))
        .collect();
    for (r, p) in lifts {
        // Already found by a looser match: moved up beside its company.
        match hits.iter_mut().find(|(_, h)| h.id == p.id) {
            Some(hit) => hit.0 = hit.0.min(r),
            None => hits.push((r, p)),
        }
    }
}

/// Exchanges whose listings Yahoo's search finds (stocks, funds, pairs).
const YAHOO_EXCHANGES: [&str; 6] = ["NASDAQ", "NYSE", "AMEX", "NSE", "BSE", "FX"];

/// Whether a search under `f` asks Yahoo: anything but coins, on any
/// exchange or one of Yahoo's.
fn asks_yahoo(f: &SearchFilter) -> bool {
    f.kind != Some(opentern_core::AssetKind::Crypto)
        && f.perp.is_none()
        && (f.exchanges.is_empty() || f.exchanges.iter().any(|e| YAHOO_EXCHANGES.contains(&e.as_str())))
}

/// How many symbols an exchange's prefix alone lists ("BINANCE:").
const BROWSE: usize = 500;

/// The coins listed first when browsing an exchange, biggest first.
const MAJORS: [&str; 24] = [
    "BTC", "ETH", "XRP", "BNB", "SOL", "DOGE", "TRX", "ADA", "HYPE", "LINK", "AVAX", "SUI", "XLM", "BCH", "TON", "LTC",
    "DOT", "SHIB", "UNI", "NEAR", "APT", "AAVE", "PEPE", "ETC",
];

/// The picked exchanges' known symbols (an exchange's prefix alone, or
/// exchanges picked with nothing typed): the major coins first (each one's
/// USDT, USDC, then USD pair, spot before perpetual), then the rest by
/// ticker.
fn browse(known: &[Symbol], f: &SearchFilter) -> Vec<Symbol> {
    let quotes = ["USDT", "USDC", "USD"];
    let key = |s: &Symbol| {
        let t = s.ticker().to_uppercase();
        let perp = t.ends_with(".P");
        let pair = t.trim_end_matches(".P");
        let (base, q) = quotes
            .iter()
            .enumerate()
            .find_map(|(i, q)| {
                pair.strip_suffix(q)
                    .filter(|b| !b.is_empty())
                    .map(|b| (b.to_string(), i))
            })
            .unwrap_or_else(|| (pair.to_string(), quotes.len()));
        // Hyperliquid's thousand-unit coins (kPEPE) rank as their coin.
        let base = base
            .strip_prefix('K')
            .filter(|b| MAJORS.contains(b))
            .map_or(base.clone(), str::to_string);
        let major = MAJORS.iter().position(|m| *m == base).unwrap_or(MAJORS.len());
        (major, q, perp, t)
    };
    let mut list: Vec<(_, Symbol)> = known
        .iter()
        .filter(|s| !f.exchanges.is_empty() && f.admits(s))
        .map(|s| (key(s), s.clone()))
        .collect();
    list.sort_by(|a, b| a.0.cmp(&b.0));
    list.into_iter().take(BROWSE).map(|(_, s)| s).collect()
}

fn search_worker(dir: PathBuf, demo: bool, rx: Receiver<(u64, String, SearchFilter)>, out: Out) {
    let cache = Cache::open(&dir).ok();
    // The symbol lists refresh on their own threads (`lists`), so a search
    // never waits for their downloads (OKX alone can time out). A search
    // that finds no coin also asks Binance about it right away, so a new
    // listing shows up the day it lists.
    let (fresh_tx, fresh_rx) = crossbeam_channel::bounded::<()>(1);
    let mut lists = crate::lists::Lists::new(dir.clone(), demo, fresh_tx, || {
        creds().read().unwrap_or_else(|e| e.into_inner()).clone()
    });
    lists.refresh(&cache, Some(crate::lists::DAY), false);
    let mut checked = std::time::Instant::now();
    // Coins asked of Binance that it didn't have, and when.
    let mut missed: HashMap<String, std::time::Instant> = HashMap::new();
    let load = |cache: &Option<Cache>| {
        let mut known: Vec<Symbol> = opentern_core::starter_watchlist();
        known.extend(opentern_core::commodities());
        known.extend(opentern_core::spot_commodities());
        known.extend(opentern_core::futures());
        known.extend(opentern_core::indices());
        known.extend(opentern_core::b3::symbols());
        known.extend(crate::overview::listed_stocks());
        if let Some(c) = cache {
            known.extend(c.symbols().unwrap_or_default());
        }
        known.sort_by(|a, b| a.id.cmp(&b.id));
        known.dedup_by(|a, b| a.id == b.id);
        known
    };
    let mut known = load(&cache);
    // Pairs exchanges stopped trading: matched by search, never browsed,
    // and after trading ones that rank the same.
    let load_gone = |cache: &Option<Cache>| {
        let gone = cache.as_ref().and_then(|c| c.delisted().ok()).unwrap_or_default();
        if let Ok(mut g) = ended_ids().write() {
            *g = gone.iter().map(|s| s.id.clone()).collect();
        }
        gone
    };
    let mut gone = load_gone(&cache);
    // Every symbol's search keys (`known`, then `gone`), worked out again
    // only when the lists change.
    let mut index: Option<Vec<Keys>> = None;
    // Results from the symbols already known go out at once (`done:
    // false`); Binance lookups and Yahoo's search run on their own thread
    // and their merged answer follows (`done: true`). One typed search is
    // asked of the network at a time; while it runs, only the latest
    // query waits for its turn, so typing never queues up round trips.
    struct Job {
        seq: u64,
        q: String,
        f: SearchFilter,
        hits: Vec<(u32, Symbol)>,
        coins: Vec<(String, Option<Symbol>)>,
        found: Option<Vec<Symbol>>,
    }
    let (net_tx, net_rx) = crossbeam_channel::unbounded::<Job>();
    let start = |seq: u64, q: String, f: SearchFilter, hits: Vec<(u32, Symbol)>, asks: Vec<String>| {
        // One exchange, typed or picked, has its own lookups (B3, IBKR).
        let want_ex = (f.exchanges.len() == 1).then(|| f.exchanges[0].clone());
        let net_tx = net_tx.clone();
        let _ = std::thread::Builder::new().name("symbol-search".into()).spawn(move || {
            let (coins, found) = std::thread::scope(|s| {
                let coins = (!asks.is_empty()).then(|| {
                    s.spawn(|| {
                        asks.iter()
                            .map(|t| (t.clone(), Binance::default().symbol(t)))
                            .collect::<Vec<_>>()
                    })
                });
                let found = if !demo && want_ex.as_deref() == Some(opentern_core::b3::EXCHANGE) {
                    // "BMFBOVESPA:ITSA" searches Yahoo for B3 listings only.
                    let mut found: Vec<Symbol> = Yahoo::default()
                        .search(&q)
                        .ok()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|s| s.exchange() == opentern_core::b3::EXCHANGE)
                        .collect();
                    // "BMFBOVESPA:BOVA11" in full: Yahoo's search misses some
                    // B3 tickers its charts have (ETFs), so ask the chart.
                    if q.len() >= 4
                        && q.chars().all(|c| c.is_ascii_alphanumeric())
                        && !hits.iter().any(|(_, h)| h.ticker() == q)
                        && !found.iter().any(|s| s.ticker() == q)
                        && let Some(s) = Yahoo::default().b3_listing(&q)
                    {
                        found.push(s);
                    }
                    Some(found)
                } else if !demo && want_ex.as_deref() == Some("IBKR") {
                    // "IBKR:VOD" asks the gateway, when one is set up.
                    let url = creds().read().unwrap_or_else(|e| e.into_inner()).ibkr.clone();
                    url.and_then(|u| crate::ibkr::Ibkr::new(&u).search(&q).ok())
                } else if !demo && asks_yahoo(&f) {
                    Yahoo::default()
                        .search(&q)
                        .ok()
                        .map(|l| l.into_iter().filter(|s| f.admits(s)).collect())
                } else {
                    None
                };
                (coins.and_then(|h| h.join().ok()).unwrap_or_default(), found)
            });
            let _ = net_tx.send(Job {
                seq,
                q,
                f,
                hits,
                coins,
                found,
            });
        });
    };
    let sorted = |mut hits: Vec<(u32, Symbol)>, f: &SearchFilter| -> Vec<Symbol> {
        hits.retain(|(_, s)| f.admits(s));
        hits.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(is_delisted(&a.1.id).cmp(&is_delisted(&b.1.id)))
                .then(exchange_rank(a.1.exchange()).cmp(&exchange_rank(b.1.exchange())))
                .then(a.1.id.len().cmp(&b.1.id.len()))
        });
        hits.into_iter().take(60).map(|(_, s)| s).collect()
    };
    type Waiting = (u64, String, SearchFilter, Vec<(u32, Symbol)>, Vec<String>);
    // A typed search's network part is running; the latest one waiting.
    let mut busy = false;
    let mut waiting: Option<Waiting> = None;
    let mut queue: std::collections::VecDeque<(u64, String, SearchFilter)> = Default::default();
    // The last typed search, to answer again when a list arrives within
    // a minute of it (the results just shown were computed without it).
    let mut last: Option<(u64, String, SearchFilter, std::time::Instant)> = None;
    loop {
        crossbeam_channel::select! {
            recv(rx) -> r => {
                let Ok(r) = r else { break };
                queue.push_back(r);
            }
            recv(fresh_rx) -> f => {
                let Ok(()) = f else { continue };
                known = load(&cache);
                gone = load_gone(&cache);
                index = None;
                recheck_delisted(&known, &out);
                if let Some((seq, q, f, at)) = last.take()
                    && at.elapsed() < std::time::Duration::from_secs(60)
                {
                    queue.push_back((seq, q, f));
                }
            }
            recv(net_rx) -> j => {
                let Ok(j) = j else { continue };
                let Job { seq, q, f, mut hits, coins, found } = j;
                let mut new_coin = false;
                for (t, got) in coins {
                    match got {
                        Some(s) => {
                            new_coin = true;
                            if let Some(r) = rank(&s, &q) {
                                hits.push((r, s.clone()));
                            }
                            known.push(s);
                            index = None;
                        }
                        None => {
                            missed.insert(t, std::time::Instant::now());
                        }
                    }
                }
                if new_coin {
                    // The other exchanges may list it too: fetch their lists again.
                    lists.refresh(&cache, Some(crate::lists::SOON), true);
                }
                if let Some(found) = found {
                    for s in found {
                        // IBKR's answer replaces the "as typed" guess.
                        if let Some(h) = hits.iter_mut().find(|(_, h)| h.id == s.id && h.exchange() == "IBKR") {
                            h.1 = s;
                        } else if !hits.iter().any(|(_, h)| h.id == s.id)
                            && let Some(r) = rank(&s, &q).or(Some(80))
                        {
                            hits.push((r, s));
                        }
                    }
                }
                with_hyperliquid(&known, &mut hits);
                out.send(Event::Search { seq, results: sorted(hits, &f), done: true });
                if seq < SEARCH_ALL {
                    busy = false;
                    if let Some((seq, q, f, hits, asks)) = waiting.take() {
                        busy = true;
                        start(seq, q, f, hits, asks);
                    }
                }
                continue;
            }
        }
        // Typing in the search box: only the latest query matters. Lookups
        // numbered from `SEARCH_ALL` (the agent's) all get answers.
        queue.extend(rx.try_iter());
        if let Some(last) = queue.iter().rposition(|(s, _, _)| *s < SEARCH_ALL) {
            let mut k = 0;
            queue.retain(|(s, _, _)| {
                k += 1;
                *s >= SEARCH_ALL || k - 1 == last
            });
        }
        while let Some(req) = queue.pop_front() {
            // A window left open for days still gets each day's lists.
            // A key set or changed is fetched for at once.
            let due = (checked.elapsed() > std::time::Duration::from_secs(600)).then(|| {
                checked = std::time::Instant::now();
                crate::lists::DAY
            });
            lists.refresh(&cache, due, false);
            if req.0 == KEYS_CHANGED {
                continue;
            }
            if fresh_rx.try_recv().is_ok() {
                known = load(&cache);
                gone = load_gone(&cache);
                index = None;
                recheck_delisted(&known, &out);
            }
            let (seq, query, filter) = req;
            if seq < SEARCH_ALL {
                last = Some((seq, query.clone(), filter.clone(), std::time::Instant::now()));
            }
            if crate::expr::is_expr(&query) {
                // A formula: offer it as the first result.
                let results = crate::expr::symbol(&query, &known).into_iter().collect();
                out.send(Event::Search {
                    seq,
                    results,
                    done: true,
                });
                continue;
            }
            let q = query.trim().to_uppercase();
            // "OKX:BTC" searches one exchange (whatever the filter's).
            let (exchanges, q) = match q.split_once(':') {
                Some((e, t)) => (vec![e.trim().to_string()], t.trim().to_string()),
                None => (filter.exchanges.clone(), q),
            };
            // One exchange, typed or picked: OANDA and IBKR take it as typed.
            let want_ex = (exchanges.len() == 1).then(|| exchanges[0].clone());
            let f = SearchFilter { exchanges, ..filter };
            if q.is_empty() {
                // "HYPERLIQUID:" alone (or exchanges picked) lists their symbols.
                let results = if f.exchanges.is_empty() {
                    opentern_core::starter_watchlist()
                        .into_iter()
                        .filter(|s| f.admits(s))
                        .collect()
                } else {
                    browse(&known, &f)
                };
                out.send(Event::Search {
                    seq,
                    results,
                    done: true,
                });
                continue;
            }
            // "BTCUSDT.P_OI", "BTC OI", "SOL open interest": the open
            // interest of the perpetuals the rest finds.
            if let Some(base) = oi_query(&q) {
                let hits: Vec<(u32, Symbol)> = known
                    .iter()
                    .filter(|s| opentern_core::OI_EXCHANGES.contains(&s.exchange()) && s.ticker().ends_with(".P"))
                    .filter_map(|s| Some((rank(s, &base)?, opentern_core::open_interest(s))))
                    .collect();
                out.send(Event::Search {
                    seq,
                    results: sorted(hits, &f),
                    done: true,
                });
                continue;
            }
            // OANDA's spot commodities only once there's a key to chart them.
            let oanda = creds().read().unwrap_or_else(|e| e.into_inner()).oanda.is_some();
            let all: Vec<&Symbol> = known.iter().chain(&gone).collect();
            let index = index.get_or_insert_with(|| in_parts(&all, |s| s.iter().map(|s| keys(s)).collect()));
            let plain = unaccent(&q);
            let pairs: Vec<(&Symbol, &Keys)> = all.iter().copied().zip(index.iter()).collect();
            let mut hits: Vec<(u32, Symbol)> = in_parts(&pairs, |part| {
                part.iter()
                    .filter(|(s, _)| f.admits(s))
                    .filter(|(s, _)| oanda || s.exchange() != "OANDA")
                    .filter_map(|(s, k)| Some((rank_by(s, k, &plain)?, (*s).clone())))
                    .collect()
            });
            // Sources without a symbol list: take "OANDA:EURUSD" as typed.
            if let Some(e) = want_ex.as_deref()
                && matches!(e, "OANDA" | "IBKR")
                && !hits.iter().any(|(_, h)| h.ticker() == q)
            {
                let forex = e == "OANDA";
                let spot = opentern_core::spot_commodities().into_iter().find(|s| s.ticker() == q);
                hits.push((
                    0,
                    spot.unwrap_or_else(|| Symbol {
                        id: format!("{e}:{q}"),
                        description: if forex {
                            "OANDA".into()
                        } else {
                            "Interactive Brokers".into()
                        },
                        kind: if forex {
                            opentern_core::AssetKind::Forex
                        } else {
                            opentern_core::AssetKind::Stock
                        },
                        currency: if forex {
                            q.get(3..).unwrap_or("USD").into()
                        } else {
                            "USD".into()
                        },
                        tick_size: if forex { opentern_core::forex_tick(&q) } else { 0.01 },
                        min_qty: 0.0,
                        timezone: if forex { "UTC".into() } else { "America/New_York".into() },
                    }),
                ));
            }
            // No coin by that name yet: perhaps it listed today.
            let binance_spot = (f.exchanges.is_empty() || f.exchanges.iter().any(|e| e == "BINANCE"))
                && f.kind.is_none_or(|k| k == opentern_core::AssetKind::Crypto)
                && f.perp != Some(true);
            let asks: Vec<String> = if !demo && binance_spot {
                coin_lookups(&q, &hits.iter().map(|(_, s)| s).collect::<Vec<_>>())
                    .into_iter()
                    .filter(|t| {
                        missed
                            .get(t)
                            .is_none_or(|at| at.elapsed() > std::time::Duration::from_secs(600))
                    })
                    .collect()
            } else {
                Vec::new()
            };
            if f.exchanges.is_empty() || f.exchanges.iter().any(|e| e == "HYPERLIQUID") {
                with_hyperliquid(&known, &mut hits);
            }
            let ibkr =
                want_ex.as_deref() == Some("IBKR") && creds().read().unwrap_or_else(|e| e.into_inner()).ibkr.is_some();
            let network = !asks.is_empty()
                || (!demo && (ibkr || want_ex.as_deref() == Some(opentern_core::b3::EXCHANGE) || asks_yahoo(&f)));
            out.send(Event::Search {
                seq,
                results: sorted(hits.clone(), &f),
                done: !network,
            });
            if !network {
                continue;
            }
            if seq >= SEARCH_ALL {
                start(seq, q, f, hits, asks);
            } else if busy {
                waiting = Some((seq, q, f, hits, asks));
            } else {
                busy = true;
                start(seq, q, f, hits, asks);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn futures_are_late_by_their_id_alone() {
        let late = |id: &str| yahoo_delay(&Symbol::bare(id));
        assert_eq!(late("CME_MINI:ES1!"), Some(10));
        assert_eq!(late("COMEX:GC1!"), Some(10));
        assert_eq!(late("BMFBOVESPA:PETR4"), Some(15));
        assert_eq!(late("NASDAQ:AAPL"), None);
        assert_eq!(late("BINANCE:BTCUSDT"), None);
    }

    /// Yahoo's prices slow down for long lists: never more than 30
    /// requests a minute, whatever a screen runs on.
    #[test]
    fn long_lists_of_stocks_are_asked_for_less_often() {
        assert_eq!((yahoo_every(1), yahoo_every(300)), (30_000, 30_000));
        assert_eq!(yahoo_every(500), 50_000);
        for n in [1usize, 60, 301, 500, 2_000] {
            let a_minute = n.div_ceil(20) as f64 * 60_000.0 / yahoo_every(n) as f64;
            assert!(a_minute <= 30.0, "{n}: {a_minute}");
        }
    }

    #[test]
    fn a_refresh_counts_against_the_service_its_bars_come_from() {
        let of = |id: &str| source_of(&Symbol::bare(id));
        assert_eq!(of("BINANCE:BTCUSDT"), "binance");
        assert_eq!(of("BINANCE:BTCUSDT.P"), "binance-perp");
        assert_eq!(of("IBKR:AAPL"), "ibkr");
        assert_eq!(of("NASDAQ:AAPL"), "yahoo");
        assert_eq!(of("NSE:TCS"), "yahoo");
        // Open interest and the Fed's rate come from elsewhere than prices.
        let needs = |id: &str| crate::limits::needs(&of(id));
        let at = |url: &str| crate::limits::service(url);
        let same = |id: &str, urls: &[&str]| {
            let n = needs(id);
            n.len() == urls.len() && n.iter().zip(urls).all(|((s, _), u)| std::ptr::eq(*s, at(u)))
        };
        let binance = [
            "https://fapi.binance.com/futures/data/openInterestHist?x",
            "https://fapi.binance.com/fapi/v1/openInterest?x",
        ];
        assert!(same("BINANCE:BTCUSDT.P_OI", &binance));
        let okx = [
            "https://www.okx.com/api/v5/rubik/stat/x",
            "https://www.okx.com/api/v5/public/open-interest?x",
        ];
        assert!(same("OKX:BTCUSDT.P_OI", &okx));
        assert!(same(
            "BYBIT:BTCUSDT.P_OI",
            &["https://api.bybit.com/v5/market/open-interest?x"]
        ));
        assert!(same(crate::nyfed::ID, &["https://markets.newyorkfed.org/api/x"]));
        assert!(same("NASDAQ:AAPL", &["https://query1.finance.yahoo.com/x"]));
    }

    /// Issue #137: three charts of a symbol opening at once ask once.
    #[test]
    fn a_symbols_events_are_asked_for_once() {
        use crate::yahoo::Corporate;
        use std::sync::atomic::AtomicUsize;
        let asked = Arc::new(AtomicUsize::new(0));
        let some = || Corporate {
            dividends: vec![(1, 0.5)],
            ..Default::default()
        };
        let charts: Vec<_> = (0..3)
            .map(|_| {
                let asked = asked.clone();
                std::thread::spawn(move || {
                    shared_corporate("TEST:ONCE", 1_000, || {
                        asked.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(100));
                        (some(), true)
                    })
                })
            })
            .collect();
        for c in charts {
            assert_eq!(c.join().unwrap(), (some(), true));
        }
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        // Within the hour: kept. After it: asked again.
        let again = |now: i64, answer: (Corporate, bool)| {
            let asked = asked.clone();
            shared_corporate("TEST:ONCE", now, move || {
                asked.fetch_add(1, Ordering::SeqCst);
                answer
            })
        };
        assert_eq!(
            again(1_000 + CORPORATE_FOR - 1, (Corporate::default(), true)),
            (some(), true)
        );
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        // Refused (a block): the last answer stays, and isn't replaced.
        let later = 1_000 + CORPORATE_FOR;
        assert_eq!(again(later, (Corporate::default(), false)), (some(), false));
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        // The other charts don't ask at once again, but soon.
        assert_eq!(again(later + 1, (Corporate::default(), true)), (some(), false));
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        // Dividends came, earnings didn't (issue #165): not kept as whole.
        let more = Corporate {
            dividends: vec![(1, 0.5), (2, 0.6)],
            ..Default::default()
        };
        let soon = later + CORPORATE_AGAIN;
        assert_eq!(again(soon, (more.clone(), false)), (more, false));
        let none = (Corporate::default(), true);
        assert_eq!(again(soon + CORPORATE_AGAIN, none.clone()), none);
        assert_eq!(asked.load(Ordering::SeqCst), 4);
    }

    fn pair(id: &str) -> Symbol {
        let (ex, t) = id.split_once(':').unwrap();
        let (b, q) = crate::provider::split_pair(ex, t).unwrap();
        Symbol {
            id: id.into(),
            description: format!("{b} / {q}"),
            kind: opentern_core::AssetKind::Crypto,
            currency: q.into(),
            tick_size: 0.01,
            min_qty: 0.0,
            timezone: "UTC".into(),
        }
    }

    /// A slow source (Yahoo taking seconds to answer) holds up no streamed
    /// price: each is handed on as it comes, formulas mixing the two follow
    /// both, the worker stops at once when told to, and a source still
    /// busy then sends nothing after (issue #52). Waits on events, not on
    /// timings, so a slow machine can't fail it.
    #[test]
    fn a_slow_source_holds_up_no_streamed_price() {
        let (etx, erx) = unbounded();
        let stopped = Arc::new(AtomicBool::new(false));
        let (e, legs) = crate::expr::parse("BINANCE:BTCUSDT/NASDAQ:AAPL").unwrap();
        let q = Arc::new(Mutex::new(Quoter {
            out: Out {
                tx: etx,
                wake: Arc::new(|| {}),
            },
            exprs: vec![("F".into(), e, legs)],
            last: HashMap::new(),
            wanted: None,
            stopped: stopped.clone(),
        }));
        let (tx, rx) = unbounded();
        // A stream ticking every 10 ms…
        let ticking = Arc::new(AtomicBool::new(true));
        let ticker = {
            let (tx, ticking) = (tx.clone(), ticking.clone());
            std::thread::spawn(move || {
                let mut p = 100.0;
                while ticking.load(Ordering::Relaxed) {
                    let _ = tx.send(("BINANCE:BTCUSDT".to_string(), p, 99.0));
                    p += 1.0;
                    std::thread::sleep(Duration::from_millis(10));
                }
            })
        };
        // …and a poll stuck on its reply until `answer` lets it go.
        let (answer, answered) = unbounded::<f64>();
        let slow = {
            let q = q.clone();
            std::thread::spawn(move || {
                for price in answered {
                    lock(&q).send("NASDAQ:AAPL".into(), (price, 190.0, None));
                }
            })
        };
        let (ctx, crx) = unbounded();
        let main = {
            let q = q.clone();
            std::thread::spawn(move || {
                hand_on(&q, &rx, &mut || crx.try_iter().any(|c| matches!(c, Cmd::Stop)));
            })
        };
        type Quotes = [(String, f64)];
        // Takes quotes until `done` (20 s at most: a slow machine is fine).
        fn wait_for(erx: &Receiver<Event>, seen: &mut Vec<(String, f64)>, what: &str, done: &dyn Fn(&Quotes) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !done(seen) {
                assert!(Instant::now() < deadline, "{what}: {seen:?}");
                if let Ok(Event::Quote { id, last, .. }) = erx.recv_timeout(Duration::from_millis(50)) {
                    seen.push((id, last));
                }
            }
        }
        let mut seen: Vec<(String, f64)> = Vec::new();
        let count = |v: &[(String, f64)], id: &str| v.iter().filter(|(i, _)| i == id).count();
        // While the poll is stuck, streamed prices keep coming.
        wait_for(&erx, &mut seen, "streamed prices while the poll waits", &|v| {
            count(v, "BINANCE:BTCUSDT") >= 20
        });
        assert_eq!(count(&seen, "NASDAQ:AAPL"), 0);
        // Its answer comes in, and the formula follows both legs.
        answer.send(200.0).unwrap();
        wait_for(&erx, &mut seen, "the poll's answer", &|v| count(v, "NASDAQ:AAPL") == 1);
        let at = seen.len();
        wait_for(&erx, &mut seen, "the formula", &|v| {
            v[at..].iter().any(|(i, _)| i == "F")
        });
        ticking.store(false, Ordering::Relaxed);
        ticker.join().unwrap();
        // Everything the stream sent is handed on: the last formula is the
        // last BTC price over AAPL's.
        std::thread::sleep(Duration::from_millis(300));
        seen.extend(erx.try_iter().filter_map(|e| match e {
            Event::Quote { id, last, .. } => Some((id, last)),
            _ => None,
        }));
        let last = |id: &str| seen.iter().rev().find(|(i, _)| i == id).unwrap().1;
        let (btc, f) = (last("BINANCE:BTCUSDT"), last("F"));
        assert!((f - btc / 200.0).abs() < 1e-9, "{f} vs {btc} / 200");
        // Told to stop, it does (it looks at least every 200 ms).
        ctx.send(Cmd::Stop).unwrap();
        let asked = Instant::now();
        main.join().unwrap();
        assert!(asked.elapsed() < Duration::from_secs(5), "{:?}", asked.elapsed());
        // The worker's flag silences a source still busy when it stopped.
        drop(StopOnDrop(stopped.clone()));
        answer.send(1.0).unwrap();
        drop(answer);
        slow.join().unwrap();
        assert!(erx.try_iter().next().is_none(), "sent after the worker stopped");
    }

    /// A cached bar stamped ahead of this computer's clock is up to date,
    /// not billions of bars behind (issue #52).
    #[test]
    fn a_bar_from_the_future_is_not_behind() {
        let m = Timeframe::parse("1m").unwrap();
        let now = crate::provider::now_ms();
        assert_eq!(bars_behind(now + 5 * 60_000, m), 0);
        assert_eq!(bars_behind(now - 10 * 60_000 - 1, m), 10);
    }

    /// Keyed quotes follow market hours: at the provider's pace while it
    /// trades (OANDA 10 s, the rest 30 s), every 5 minutes while shut.
    #[test]
    fn keyed_quotes_follow_market_hours() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let (ibkr, fx) = (Symbol::bare("IBKR:AAPL"), Symbol::bare("OANDA:EUR_USD"));
        // Wed 2 Dec 2026, 15:00 UTC: New York and forex both trade.
        let open = ms("2026-12-02T15:00:00Z");
        let (every, fx_every) = (keyed_every("ibkr", 5), keyed_every("oanda", 5));
        assert!(keyed_due(&ibkr, every, None, open));
        assert!(!keyed_due(&ibkr, every, Some(open - 20_000), open));
        assert!(keyed_due(&ibkr, every, Some(open - QUOTE_EVERY), open));
        assert!(keyed_due(&fx, fx_every, Some(open - 10_000), open));
        // Saturday: both shut, so 5 minutes apart.
        let sat = ms("2026-12-05T15:00:00Z");
        assert!(!keyed_due(&ibkr, every, Some(sat - QUOTE_EVERY), sat));
        assert!(!keyed_due(&fx, fx_every, Some(sat - QUOTE_EVERY), sat));
        assert!(keyed_due(&fx, fx_every, Some(sat - QUOTE_SHUT), sat));
        // A long list never asks for more than its part, open or shut.
        for (source, most) in [("alpaca", 60.0), ("ibkr", 20.0), ("oanda", 600.0)] {
            for n in [1, 10, 50, 500, 2_000] {
                let every = keyed_every(source, n);
                assert!(n as f64 * 60_000.0 / every as f64 <= most, "{source} {n}");
                assert!(!keyed_due(&ibkr, every, Some(sat - every + 1), sat) || every < QUOTE_SHUT);
            }
        }
    }

    /// EXT comes from the source that serves the symbol: IBKR asks its
    /// gateway; crypto and India have no extended hours to ask for.
    #[test]
    fn extended_hours_come_from_the_symbols_source() {
        assert!(extended_provider(&Symbol::bare("IBKR:AAPL"), Timeframe::parse("5m").unwrap()).is_some());
        assert!(extended_provider(&Symbol::bare("BINANCE:BTCUSDT"), Timeframe::parse("5m").unwrap()).is_none());
        assert!(extended_provider(&Symbol::bare("OANDA:EURUSD"), Timeframe::parse("5m").unwrap()).is_none());
    }

    #[test]
    fn a_delisted_pair_carries_on_where_the_coin_still_trades() {
        let xmr = pair("BINANCE:XMRUSDT");
        let known = vec![pair("BINANCE:BTCUSDT"), pair("KRAKEN:XMRUSD"), pair("KRAKEN:XMREUR")];
        // Binance's list no longer has it: Kraken's USD pair.
        assert_eq!(successor(&known, &xmr).map(|s| s.id), Some("KRAKEN:XMRUSD".into()));
        // Still listed: stays.
        assert_eq!(successor(&known, &pair("BINANCE:BTCUSDT")), None);
        // Binance's list not in yet: no guessing.
        let no_binance = vec![pair("KRAKEN:XMRUSD")];
        assert_eq!(successor(&no_binance, &xmr), None);
        // Nowhere else: stays (and shows it's stale).
        assert_eq!(successor(&[pair("BINANCE:BTCUSDT")], &xmr), None);
        // Not crypto: never.
        let mut stock = pair("BINANCE:XMRUSDT");
        stock.kind = opentern_core::AssetKind::Stock;
        assert_eq!(successor(&known, &stock), None);
    }

    /// A pair is delisted when its exchange's list of trading pairs (of
    /// its kind, spot or perpetual) is in and doesn't have it.
    #[test]
    fn a_pair_missing_from_its_exchange_list_is_stopped() {
        let perp = |id: &str| Symbol {
            description: "Perpetual".into(),
            kind: opentern_core::AssetKind::Crypto,
            ..Symbol::bare(id)
        };
        let cream = pair("BINANCE:CREAMUSDT");
        let known = vec![pair("BINANCE:BTCUSDT"), perp("BYBIT:BTCUSDT.P")];
        assert!(stopped(&known, &cream));
        assert!(!stopped(&known, &pair("BINANCE:BTCUSDT")));
        // No list for its exchange, or for its kind: no guessing.
        assert!(!stopped(&known, &pair("OKX:CREAMUSDT")));
        assert!(!stopped(&known, &perp("BINANCE:CREAMUSDT.P")));
        assert!(stopped(&known, &perp("BYBIT:CREAMUSDT.P")));
        // Exchanges without lists (Hyperliquid) and other kinds: never.
        assert!(!stopped(&known, &perp("HYPERLIQUID:CREAMUSDC.P")));
        let mut stock = pair("BINANCE:CREAMUSDT");
        stock.kind = opentern_core::AssetKind::Stock;
        assert!(!stopped(&known, &stock));
    }

    /// Kraken lists Nano as NANO; Binance and the rest as XNO. Same coin,
    /// both ways.
    #[test]
    fn a_delisted_pair_finds_nano_under_either_name() {
        let next = |known: &[&str], id| {
            let known: Vec<Symbol> = known.iter().map(|k| pair(k)).collect();
            successor(&known, &pair(id)).map(|s| s.id)
        };
        let kraken = next(&["BINANCE:BTCUSDT", "KRAKEN:NANOUSD"], "BINANCE:XNOUSDT");
        assert_eq!(kraken, Some("KRAKEN:NANOUSD".into()));
        let binance = next(&["KRAKEN:BTCUSD", "BINANCE:XNOUSDT"], "KRAKEN:NANOUSD");
        assert_eq!(binance, Some("BINANCE:XNOUSDT".into()));
    }

    /// Real Yahoo: a cache holding pre-split prices (HDFC Bank's 1:1 bonus,
    /// Aug 2025, undone by doubling what's cached) is replaced.
    #[test]
    #[ignore]
    fn live_cache_from_before_a_bonus_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let sym = Symbol {
            timezone: "Asia/Kolkata".into(),
            ..Symbol::bare("NSE:HDFCBANK")
        };
        let tf = Timeframe::parse("1D").unwrap();
        let first = fetch_once(dir.path(), false, &sym, tf, 300).unwrap();
        let c = Cache::open(dir.path()).unwrap();
        let mut stale = c.last(&sym.id, tf, 10_000).unwrap();
        stale.pop();
        for b in &mut stale {
            b.close *= 2.0;
        }
        c.save(&sym.id, tf, &stale).unwrap();
        let again = fetch_once(dir.path(), false, &sym, tf, 300).unwrap();
        let (a, b) = (first[first.len() - 30].close, again[again.len() - 30].close);
        assert!((a / b - 1.0).abs() < 0.01, "{a} vs {b}");
    }

    /// Real Yahoo: Bajaj Finance's hourly bars jump ×5 on 16 Jun 2025 (a
    /// split plus a bonus listed as "2:1"); they come out continuous.
    #[test]
    #[ignore]
    fn live_intraday_split_and_bonus_is_adjusted() {
        let dir = tempfile::tempdir().unwrap();
        let sym = Symbol {
            timezone: "Asia/Kolkata".into(),
            ..Symbol::bare("NSE:BAJFINANCE")
        };
        let bars = fetch_once(dir.path(), false, &sym, Timeframe::parse("1h").unwrap(), 5000).unwrap();
        let worst = bars
            .windows(2)
            .map(|w| (w[1].open / w[0].close).ln().abs())
            .fold(0.0, f64::max);
        assert!(
            bars.len() > 3000 && worst < 0.2,
            "{} bars, worst gap {worst}",
            bars.len()
        );
    }

    #[test]
    fn a_split_adjusted_in_after_caching_is_noticed() {
        let bar = |t: i64, c: f64| Bar {
            time: t,
            open: c,
            high: c,
            low: c,
            close: c,
            quote_volume: None,
            volume: 1.0,
        };
        let cached = vec![bar(1, 200.0), bar(2, 202.0), bar(3, 204.0), bar(4, 206.0)];
        assert_eq!(overlap_start(&cached), 2);
        // Same history: the newest bar was still forming when cached.
        assert!(!history_changed(
            &cached,
            &[bar(2, 202.0), bar(3, 204.0), bar(4, 230.0), bar(5, 210.0)]
        ));
        // The provider halved its history for a 2-for-1 split.
        assert!(history_changed(
            &cached,
            &[bar(2, 101.0), bar(3, 102.0), bar(4, 103.0), bar(5, 104.0)]
        ));
    }

    #[test]
    fn a_coin_search_with_no_match_asks_binance() {
        let coin = |id: &str| Symbol {
            id: id.into(),
            description: String::new(),
            kind: opentern_core::AssetKind::Crypto,
            currency: "USDT".into(),
            tick_size: 0.01,
            min_qty: 0.0,
            timezone: "UTC".into(),
        };
        assert_eq!(coin_lookups("NEWCOIN", &[]), vec!["NEWCOINUSDT".to_string()]);
        assert_eq!(coin_lookups("NEWCOINUSDT", &[]), vec!["NEWCOINUSDT".to_string()]);
        assert_eq!(coin_lookups("NEWBTC", &[]), vec!["NEWBTC".to_string()]);
        let btc = coin("BINANCE:BTCUSDT");
        assert!(coin_lookups("BTC", &[&btc]).is_empty());
        assert!(coin_lookups("BTCUSDT", &[&btc]).is_empty());
        assert!(coin_lookups("M&M", &[]).is_empty());
        assert!(coin_lookups("A", &[]).is_empty());
        // A stock with the same letters doesn't count as the coin.
        let mut stock = coin("NASDAQ:NEWC");
        stock.kind = opentern_core::AssetKind::Stock;
        assert_eq!(coin_lookups("NEWC", &[&stock]), vec!["NEWCUSDT".to_string()]);
    }

    /// A company the stock search finds by name brings its Hyperliquid
    /// perpetuals ("tesla" → NASDAQ:TSLA, then XYZ_TSLAUSDC.P); SpaceX,
    /// with no listing, is found by the name Hyperliquid's list carries.
    #[test]
    fn searching_a_company_finds_its_hyperliquid_perpetual() {
        let known = vec![
            Symbol::bare("HYPERLIQUID:XYZ_TSLAUSDC.P"),
            Symbol::bare("HYPERLIQUID:IO_NVDAUSDC.P"),
            Symbol::bare("HYPERLIQUID:BTCUSDC.P"),
            Symbol {
                description: "SpaceX / USDC Perpetual (XYZ)".into(),
                ..Symbol::bare("HYPERLIQUID:XYZ_SPCXUSDC.P")
            },
        ];
        let stock = |id: &str| Symbol {
            kind: opentern_core::AssetKind::Stock,
            ..Symbol::bare(id)
        };
        let ids = |v: Vec<Symbol>| v.into_iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(
            ids(hyperliquid_of(&known, &stock("NASDAQ:TSLA"))),
            ["HYPERLIQUID:XYZ_TSLAUSDC.P"]
        );
        assert_eq!(
            ids(hyperliquid_of(&known, &stock("NASDAQ:NVDA"))),
            ["HYPERLIQUID:IO_NVDAUSDC.P"]
        );
        assert!(hyperliquid_of(&known, &stock("NSE:TSLA")).is_empty());
        // Wherever the company came from, its perpetual sits right after it.
        let mut hits = vec![(20, stock("NASDAQ:TSLA")), (30, stock("NASDAQ:AAPL"))];
        with_hyperliquid(&known, &mut hits);
        assert_eq!(
            hits.last().map(|(r, s)| (*r, s.id.as_str())),
            Some((20, "HYPERLIQUID:XYZ_TSLAUSDC.P"))
        );
        with_hyperliquid(&known, &mut hits);
        assert_eq!(hits.len(), 3, "added once");
        // Found already by a loose match: moved up beside the company.
        let mut hits = vec![(99, known[0].clone()), (50, stock("NASDAQ:TSLA"))];
        with_hyperliquid(&known, &mut hits);
        assert_eq!(hits[0].0, 50);
        assert!(rank(&known[3], "SPACEX").is_some());
    }

    /// An exchange's prefix alone lists that exchange only, the major
    /// coins first (spot, then perpetual), the rest by ticker.
    #[test]
    fn an_exchange_prefix_alone_lists_its_symbols() {
        let ids = [
            "HYPERLIQUID:XYZ_GOLDUSDC.P",
            "HYPERLIQUID:ATOMUSDC.P",
            "HYPERLIQUID:kPEPEUSDC.P",
            "HYPERLIQUID:ETHUSDC.P",
            "HYPERLIQUID:BTCUSDC.P",
            "BINANCE:BTCUSDT.P",
            "BINANCE:ETHBTC",
            "BINANCE:BTCUSDT",
            "BINANCE:ETHUSDT",
            "OKX:BTCUSDT",
        ];
        let known: Vec<Symbol> = ids.iter().map(|id| Symbol::bare(id)).collect();
        let on = |e: &[&str]| SearchFilter {
            exchanges: e.iter().map(|e| e.to_string()).collect(),
            ..SearchFilter::default()
        };
        let got = |e: &str| browse(&known, &on(&[e])).into_iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(
            got("HYPERLIQUID"),
            [
                "HYPERLIQUID:BTCUSDC.P",
                "HYPERLIQUID:ETHUSDC.P",
                "HYPERLIQUID:kPEPEUSDC.P",
                "HYPERLIQUID:ATOMUSDC.P",
                "HYPERLIQUID:XYZ_GOLDUSDC.P",
            ]
        );
        assert_eq!(
            got("BINANCE"),
            [
                "BINANCE:BTCUSDT",
                "BINANCE:BTCUSDT.P",
                "BINANCE:ETHUSDT",
                "BINANCE:ETHBTC"
            ]
        );
        assert!(got("KRAKEN").is_empty());
        // Two exchanges: both, majors first.
        let both: Vec<String> = browse(&known, &on(&["OKX", "HYPERLIQUID"]))
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(both[..2], ["OKX:BTCUSDT", "HYPERLIQUID:BTCUSDC.P"]);
        assert_eq!(both.len(), 6);
        // An exchange with a type picked: its perpetuals only.
        let perps = SearchFilter {
            perp: Some(true),
            ..on(&["BINANCE"])
        };
        let known: Vec<Symbol> = known
            .into_iter()
            .map(|s| Symbol {
                kind: opentern_core::AssetKind::Crypto,
                ..s
            })
            .collect();
        let ids: Vec<String> = browse(&known, &perps).into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["BINANCE:BTCUSDT.P"]);
    }

    /// Hyperliquid's builder-dex markets are found by the asset's name,
    /// by the forex pair as people type it, and by their full ticker.
    #[test]
    fn search_finds_hyperliquid_builder_markets() {
        let mk = |id: &str, d: &str| Symbol {
            description: d.into(),
            ..Symbol::bare(id)
        };
        let gold = mk("HYPERLIQUID:XYZ_GOLDUSDC.P", "GOLD / USDC Perpetual (XYZ)");
        let eur = mk("HYPERLIQUID:XYZ_EURUSDC.P", "EUR / USDC Perpetual (XYZ)");
        let sp = mk("HYPERLIQUID:XYZ_SP500USDC.P", "SP500 / USDC Perpetual (XYZ)");
        let crude = mk("HYPERLIQUID:XYZ_BRENTOILUSDC.P", "BRENTOIL / USDC Perpetual (XYZ)");
        assert!(rank(&gold, "GOLD").unwrap() < 30, "a prefix match");
        assert!(rank(&sp, "SP500").unwrap() < 30);
        assert!(rank(&crude, "BRENT").unwrap() < 30);
        assert!(rank(&eur, "EURUSD").unwrap() < 30);
        assert!(rank(&gold, "XYZ_GOLD").unwrap() < 30);
        assert_eq!(rank(&gold, "SILVER"), None);
    }

    #[test]
    fn open_interest_searches() {
        assert_eq!(oi_query("BTCUSDT.P_OI").as_deref(), Some("BTCUSDT.P"));
        assert_eq!(oi_query("BTC OI").as_deref(), Some("BTC"));
        assert_eq!(oi_query("SOL OPEN INTEREST").as_deref(), Some("SOL"));
        assert_eq!(oi_query("COIN"), None);
        assert_eq!(oi_query(" OI"), None);
        // An open interest ticker never carries on as the coin's spot pair.
        let known = [Symbol::bare("BINANCE:BTCUSDT"), Symbol::bare("BINANCE:ETHUSDT")];
        assert!(successor(&known, &Symbol::bare("BINANCE:BTCUSDT.P_OI")).is_none());
    }

    #[test]
    fn search_ranks_exact_then_prefix() {
        let mk = |id: &str, d: &str| Symbol {
            description: d.into(),
            ..Symbol::bare(id)
        };
        let btc = mk("BINANCE:BTCUSDT", "BTC / USDT");
        let btcfdusd = mk("BINANCE:BTCFDUSD", "BTC / FDUSD");
        let aapl = mk("NASDAQ:AAPL", "Apple Inc.");
        assert!(rank(&btc, "BTC").unwrap() < rank(&btcfdusd, "BTC").unwrap());
        assert_eq!(rank(&aapl, "AAPL"), Some(0));
        assert!(rank(&aapl, "APPLE").is_some());
        assert_eq!(rank(&aapl, "MSFT"), None);
        // Words in any order, across ticker, name and exchange.
        let vix = mk("NSE:INDIAVIX", "India VIX");
        assert!(rank(&vix, "NSE VIX").is_some());
        assert!(rank(&vix, "VIX INDIA").is_some());
        assert!(rank(&vix, "INDIA VIX").is_some());
        assert_eq!(rank(&vix, "NSE APPLE"), None);
        assert!(rank(&aapl, "APPLE NASDAQ").is_some());
        let spx = mk("SP:SPX", "S&P 500");
        assert!(rank(&spx, "SP500").is_some());
        // The Fed funds rate by its other names.
        let effr = opentern_core::fed_funds();
        for q in [
            "EFFR",
            "FED FUNDS",
            "FEDFUNDS",
            "INTEREST RATE",
            "FED FU",
            "FEDERAL FUNDS",
        ] {
            assert!(rank(&effr, q).is_some_and(|r| r <= 55), "{q}: {:?}", rank(&effr, q));
        }
        assert_eq!(rank(&aapl, "FED FUNDS"), None);
        // Accents don't matter, either way.
        let itsa = mk("BMFBOVESPA:ITSA4", "Itaúsa S.A.");
        assert!(rank(&itsa, "ITAUSA").unwrap() <= 50, "a name prefix");
        assert!(rank(&itsa, "ITAÚSA").unwrap() <= 50);
        assert_eq!(rank(&itsa, "ITSA4"), Some(0));
    }

    #[test]
    fn b3_symbols_are_known_to_search() {
        let all = opentern_core::b3::symbols();
        let find = |q: &str| {
            let mut hits: Vec<_> = all.iter().filter_map(|s| Some((rank(s, q)?, s.id.as_str()))).collect();
            hits.sort();
            hits.first().map(|h| h.1.to_string())
        };
        assert_eq!(find("PETR4").as_deref(), Some("BMFBOVESPA:PETR4"));
        assert_eq!(
            find("BOVA11").as_deref(),
            Some("BMFBOVESPA:BOVA11"),
            "ETFs Yahoo's search misses"
        );
        assert_eq!(
            find("ITAUSA").as_deref().map(|s| s.starts_with("BMFBOVESPA:ITSA")),
            Some(true)
        );
    }

    #[test]
    fn search_finds_names_words_and_typos() {
        let mk = |id: &str, d: &str, kind| Symbol {
            description: d.into(),
            kind,
            ..Symbol::bare(id)
        };
        use opentern_core::AssetKind::{Crypto, Stock};
        let btc = mk("BINANCE:BTCUSDT", "BTC / USDT", Crypto);
        let btceur = mk("BINANCE:BTCEUR", "BTC / EUR", Crypto);
        let perp = mk("BYBIT:BTCUSDT.P", "BTC / USDT Perpetual", Crypto);
        let bch = mk("BINANCE:BCHUSDT", "BCH / USDT", Crypto);
        // Coins by name, the USDT pair first, spot before perpetuals.
        let r = |s: &Symbol, q: &str| rank(s, q).unwrap_or(u32::MAX);
        assert!(r(&btc, "BITCOIN") < r(&btceur, "BITCOIN"));
        assert!(r(&btc, "BITCOIN") < r(&perp, "BITCOIN"));
        assert!(r(&btc, "BITCOIN") < r(&bch, "BITCOIN"));
        // The starter list's wording ranks the same, ahead of other exchanges.
        let starter = mk("BINANCE:BTCUSDT", "Bitcoin / TetherUS", Crypto);
        let coinbase = mk("COINBASE:BTCUSDT", "BTC / USDT", Crypto);
        assert_eq!(r(&starter, "BITCOIN"), r(&coinbase, "BITCOIN"));
        assert!(rank(&btc, "BITC").is_some());
        assert!(rank(&btc, "BI").is_none());
        // A word of the name.
        let kotak = mk("NSE:KOTAKBANK", "Kotak Mahindra Bank", Stock);
        let mm = mk("NSE:M&M", "Mahindra & Mahindra", Stock);
        assert!(r(&kotak, "MAHINDRA") < 70);
        assert!(r(&mm, "MAHINDRA") < r(&kotak, "MAHINDRA"));
        // Typos, ranked after every real match.
        let rel = mk("NSE:RELIANCE", "Reliance Industries", Stock);
        assert!(rank(&rel, "RELAINCE").is_some());
        assert!(rank(&rel, "RELAIN").is_some());
        assert!(rank(&rel, "RELIENCE").is_some());
        assert!(r(&rel, "RELAINCE") > 95);
        assert!(rank(&rel, "RXLXXNCE").is_none());
        assert!(rank(&rel, "REL").is_some());
        let tsla = mk("NASDAQ:TSLA", "Tesla, Inc.", Stock);
        assert!(rank(&tsla, "TESLE").is_some());
        assert!(rank(&tsla, "TSAL").is_some());
        assert!(rank(&tsla, "AAPL").is_none());
    }

    /// Chart 1's session, before it has loaded anything.
    fn session(
        sym: &Symbol,
        (tf, base): (Timeframe, Timeframe),
        provider: Arc<dyn Provider>,
        cache: Option<Cache>,
        bars: Vec<Bar>,
        cmds: Receiver<Cmd>,
        tx: Sender<Event>,
    ) -> Session {
        let out = Out {
            tx,
            wake: Arc::new(|| {}),
        };
        let shared = Arc::new(Shared::new(&[1], out));
        shared.lock().bars = bars;
        Session::new(shared, sym.id.clone(), sym.clone(), tf, base, provider, cache, cmds)
    }

    /// Held by tests that set the custom indices: they're one list for the
    /// whole process, and setting it replaces every one.
    static CUSTOMS: Mutex<()> = Mutex::new(());

    fn feeds() -> (Feeds, Receiver<Event>) {
        let (tx, rx) = unbounded();
        let out = Out {
            tx,
            wake: Arc::new(|| {}),
        };
        let f = Feeds {
            list: Vec::new(),
            dir: std::env::temp_dir(),
            demo: true,
            out,
        };
        (f, rx)
    }

    /// Reads events until `done` says so, for up to 10 s.
    fn until(rx: &Receiver<Event>, mut done: impl FnMut(Event) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while let Ok(e) = rx.recv_deadline(end) {
            if done(e) {
                return;
            }
        }
        panic!("it never came");
    }

    /// Charts on the same symbol and interval share one session, however
    /// they come and go, and each hears only while it's open.
    #[test]
    fn the_same_chart_twice_is_one_session() {
        let (mut f, rx) = feeds();
        let sym = opentern_core::starter_watchlist().remove(0);
        let (h1, h4) = (Timeframe::parse("1h").unwrap(), Timeframe::parse("4h").unwrap());
        f.open(1, sym.clone(), h1, false);
        f.open(2, sym.clone(), h1, true);
        f.open(3, sym.clone(), h4, false);
        assert_eq!(f.list.len(), 2, "EXT changes nothing here; the interval does");
        // The two see the same prices, tick for tick.
        let (mut a, mut b) = (Vec::new(), Vec::new());
        until(&rx, |e| {
            match e {
                Event::Tick { chart: 1, bar } => a.push(bar.close),
                Event::Tick { chart: 2, bar } => b.push(bar.close),
                _ => {}
            }
            b.len() == 3
        });
        assert_eq!(a, b);
        // One closes: the other goes on, and nothing more comes for it.
        f.close(1);
        rx.try_iter().count();
        let mut n = 0;
        until(&rx, |e| {
            assert!(!matches!(
                e,
                Event::Tick { chart: 1, .. } | Event::Bars { chart: 1, .. } | Event::Status { chart: 1, .. }
            ));
            n += usize::from(matches!(e, Event::Tick { chart: 2, .. }));
            n == 2
        });
        // It comes back, and moves to the other interval.
        f.open(1, sym.clone(), h1, false);
        assert_eq!(f.list.len(), 2);
        until(
            &rx,
            |e| matches!(e, Event::Bars { chart: 1, bars, .. } if bars.len() > 100),
        );
        f.open(1, sym.clone(), h4, false);
        f.close(2);
        assert_eq!(f.list.len(), 1, "nobody looks at 1h any more");
        // New keys: the session starts over for both.
        let old = f.list[0].shared.clone();
        f.restart();
        assert_eq!(f.list.len(), 1);
        assert!(!Arc::ptr_eq(&old, &f.list[0].shared));
        assert!(old.empty().is_empty());
        let mut got = std::collections::HashSet::new();
        rx.try_iter().count();
        until(&rx, |e| {
            if let Event::Tick { chart, .. } = e {
                got.insert(chart);
            }
            got.len() == 2
        });
        f.close(1);
        f.close(3);
        f.close(99);
        assert!(f.list.is_empty());
    }

    /// What reopens a chart on the same symbol for something new gets it:
    /// an index's new weights, a delisted pair kept as it is.
    #[test]
    fn a_change_to_the_symbol_is_a_new_session() {
        let _alone = CUSTOMS.lock().unwrap_or_else(|e| e.into_inner());
        let id = "CUSTOM:SHARED";
        let weights =
            |u: f64| crate::expr::set_customs([(id.to_string(), vec![(i64::MIN, format!("{u}*NASDAQ:AAPL"))])]);
        let tf = Timeframe::parse("1D").unwrap();
        let key = |id: &str| FeedKey::new(&Symbol::bare(id), tf, false, false);
        weights(1.0);
        let (index, sum) = (key(id), key("CUSTOM:SHARED/NASDAQ:MSFT"));
        weights(2.0);
        assert!(index != key(id) && sum != key("CUSTOM:SHARED/NASDAQ:MSFT"));
        let pair = key("BINANCE:SHAREDUSDT");
        assert!(pair == key("BINANCE:SHAREDUSDT"));
        keep("BINANCE:SHAREDUSDT");
        assert!(pair != key("BINANCE:SHAREDUSDT"));
        // EXT is another series on US stocks' intraday intervals only.
        let us = |tf: &str, ext| FeedKey::new(&Symbol::bare("NASDAQ:AAPL"), Timeframe::parse(tf).unwrap(), ext, false);
        assert!(us("5m", true) != us("5m", false));
        assert!(us("1D", true) == us("1D", false));
        // A price step that follows the price (Hyperliquid) doesn't matter.
        let mut fine = Symbol::bare("HYPERLIQUID:BTCUSDC.P");
        let coarse = FeedKey::new(&fine, tf, false, false);
        fine.tick_size = 0.5;
        assert!(coarse == FeedKey::new(&fine, tf, false, false));
    }

    /// A source with minute bars up to now that counts what it's asked,
    /// and can be made to hang.
    struct Counts {
        bars: Vec<Bar>,
        latest: AtomicU64,
        before: AtomicU64,
        streams: AtomicU64,
        hang: AtomicBool,
    }

    impl Counts {
        fn new(n: i64) -> Arc<Counts> {
            let now = crate::provider::now_ms() / 60_000 * 60_000;
            Arc::new(Counts {
                bars: (0..n)
                    .map(|i| Bar {
                        time: now - (n - 1 - i) * 60_000,
                        open: 1.0,
                        high: 2.0,
                        low: 0.5,
                        close: 1.0,
                        volume: 1.0,
                        quote_volume: None,
                    })
                    .collect(),
                latest: AtomicU64::new(0),
                before: AtomicU64::new(0),
                streams: AtomicU64::new(0),
                hang: AtomicBool::new(false),
            })
        }
    }

    impl Provider for Arc<Counts> {
        fn natives(&self) -> Vec<Timeframe> {
            vec![Timeframe::new(1, opentern_core::Unit::Minute)]
        }
        fn latest(&self, _: &Symbol, _: Timeframe, n: usize) -> crate::provider::Result<Vec<Bar>> {
            self.latest.fetch_add(1, Ordering::Relaxed);
            Ok(self.bars[self.bars.len().saturating_sub(n)..].to_vec())
        }
        fn since(&self, _: &Symbol, _: Timeframe, t: i64) -> crate::provider::Result<Vec<Bar>> {
            Ok(self.bars.iter().filter(|b| b.time >= t).copied().collect())
        }
        fn before(&self, _: &Symbol, _: Timeframe, end: i64, n: usize) -> crate::provider::Result<Vec<Bar>> {
            self.before.fetch_add(1, Ordering::Relaxed);
            while self.hang.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
            }
            let z = self.bars.partition_point(|b| b.time < end);
            Ok(self.bars[z.saturating_sub(n)..z].to_vec())
        }
        fn stream(&self, _: &Symbol, _: Timeframe, sink: &mut dyn FnMut(Live) -> bool) -> crate::provider::Result<()> {
            self.streams.fetch_add(1, Ordering::Relaxed);
            while sink(Live::Idle) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        }
    }

    fn bars_of(rx: &Receiver<Event>, chart: u64) -> (usize, bool) {
        let mut got = (0, false);
        until(rx, |e| match e {
            Event::Bars {
                chart: c,
                bars,
                complete,
            } if c == chart => {
                assert!(bars.windows(2).all(|w| w[0].time < w[1].time));
                got = (bars.len(), complete);
                true
            }
            _ => false,
        });
        got
    }

    /// Older history goes to the chart that asked. Another that joins gets
    /// the newest bars, as if it were alone, at once even while the session
    /// waits for its source; what one has loaded serves the other's own
    /// scrolling back without asking the source again.
    #[test]
    fn each_chart_has_its_own_history() {
        let source = Counts::new(INITIAL as i64 + 2 * MORE as i64);
        let tf = Timeframe::new(1, opentern_core::Unit::Minute);
        let (tx, rx) = unbounded();
        let (cmd, cmds) = unbounded();
        let sym = pair("BINANCE:BTCUSDT");
        let mut s = session(&sym, (tf, tf), Arc::new(source.clone()), None, Vec::new(), cmds, tx);
        let shared = s.shared.clone();
        let run = std::thread::spawn(move || s.main());
        assert_eq!(bars_of(&rx, 1), (INITIAL, false));
        cmd.send(Cmd::More(1)).unwrap();
        assert_eq!(bars_of(&rx, 1), (INITIAL + MORE, false));
        // The next step hangs on the network; a second chart isn't held up.
        source.hang.store(true, Ordering::Relaxed);
        cmd.send(Cmd::More(1)).unwrap();
        while source.before.load(Ordering::Relaxed) < 2 {
            std::thread::sleep(Duration::from_millis(5));
        }
        let t = Instant::now();
        shared.join(2);
        assert_eq!(bars_of(&rx, 2), (INITIAL, false));
        assert!(t.elapsed() < Duration::from_secs(1));
        source.hang.store(false, Ordering::Relaxed);
        assert_eq!(bars_of(&rx, 1), (INITIAL + 2 * MORE, false));
        // The second one's own steps: nothing goes out for them.
        cmd.send(Cmd::More(2)).unwrap();
        assert_eq!(bars_of(&rx, 2), (INITIAL + MORE, false));
        cmd.send(Cmd::More(2)).unwrap();
        assert_eq!(bars_of(&rx, 2), (INITIAL + 2 * MORE, false));
        assert_eq!(source.before.load(Ordering::Relaxed), 2);
        // The source has no more: each learns it when it asks.
        cmd.send(Cmd::More(1)).unwrap();
        assert_eq!(bars_of(&rx, 1), (INITIAL + 2 * MORE, true));
        cmd.send(Cmd::More(2)).unwrap();
        assert_eq!(bars_of(&rx, 2), (INITIAL + 2 * MORE, true));
        assert_eq!(source.before.load(Ordering::Relaxed), 3);
        shared.join(3);
        assert_eq!(bars_of(&rx, 3), (INITIAL, false));
        assert_eq!(source.latest.load(Ordering::Relaxed), 1);
        assert_eq!(source.streams.load(Ordering::Relaxed), 1);
        // One that left asks for nothing.
        assert!(!shared.leave(2));
        cmd.send(Cmd::More(2)).unwrap();
        cmd.send(Cmd::Stop).unwrap();
        run.join().unwrap();
        assert!(!rx.try_iter().any(|e| matches!(e, Event::Bars { .. })));
    }

    #[test]
    fn demo_session_loads_and_ticks() {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::start(dir.path().to_path_buf(), true, Arc::new(|| {}));
        let sym = opentern_core::starter_watchlist().remove(0);
        hub.send(Request::Open {
            chart: 1,
            symbol: sym,
            tf: Timeframe::parse("7m").unwrap(),
            ext: false,
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        let (mut got_bars, mut got_tick) = (false, false);
        while Instant::now() < deadline && !(got_bars && got_tick) {
            for e in hub.poll() {
                match e {
                    Event::Bars { bars, .. } => {
                        assert!(bars.len() > 100);
                        assert!(bars.windows(2).all(|w| w[0].time < w[1].time));
                        got_bars = true;
                    }
                    Event::Tick { .. } => got_tick = true,
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(got_bars && got_tick);
        hub.send(Request::Close { chart: 1 });
    }

    /// A service that refuses the region (HTTP 451) is asked once, says why,
    /// and isn't asked again for minutes; the chart still closes at once.
    #[test]
    fn a_region_block_waits_instead_of_retrying() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Refuses(Arc<AtomicUsize>);
        impl Refuses {
            fn ask<T>(&self) -> crate::provider::Result<T> {
                self.0.fetch_add(1, Ordering::Relaxed);
                Err(Error::Blocked)
            }
        }
        impl Provider for Refuses {
            fn natives(&self) -> Vec<Timeframe> {
                vec![Timeframe::new(1, opentern_core::Unit::Minute)]
            }
            fn latest(&self, _: &Symbol, _: Timeframe, _: usize) -> crate::provider::Result<Vec<Bar>> {
                self.ask()
            }
            fn since(&self, _: &Symbol, _: Timeframe, _: i64) -> crate::provider::Result<Vec<Bar>> {
                self.ask()
            }
            fn before(&self, _: &Symbol, _: Timeframe, _: i64, _: usize) -> crate::provider::Result<Vec<Bar>> {
                self.ask()
            }
            fn stream(&self, _: &Symbol, _: Timeframe, _: &mut dyn FnMut(Live) -> bool) -> crate::provider::Result<()> {
                self.ask()
            }
        }
        let asked = Arc::new(AtomicUsize::new(0));
        let tf = Timeframe::new(1, opentern_core::Unit::Minute);
        let sym = pair("BINANCE:BTCUSDT");
        let (etx, erx) = unbounded();
        let (ctx, crx) = unbounded();
        let mut s = session(
            &sym,
            (tf, tf),
            Arc::new(Refuses(asked.clone())),
            None,
            Vec::new(),
            crx,
            etx,
        );
        let shared = s.shared.clone();
        let run = std::thread::spawn(move || s.main());
        // A few seconds: the old loop had asked again by then.
        std::thread::sleep(Duration::from_millis(2500));
        assert_eq!(asked.load(Ordering::Relaxed), 1, "asked once, then waited");
        let said = erx.try_iter().any(
            |e| matches!(e, Event::Status { status: Status::Error(m), .. } if m == crate::provider::REGION_BLOCKED),
        );
        assert!(said, "the status says why");
        // Another chart opens on it: the source is asked again now, as a
        // session of its own would have, and both hear.
        shared.join(2);
        std::thread::sleep(Duration::from_millis(1000));
        assert_eq!(asked.load(Ordering::Relaxed), 2, "asked again, once");
        let told: Vec<u64> = erx
            .try_iter()
            .filter_map(|e| match e {
                Event::Status {
                    chart,
                    status: Status::Error(_),
                } => Some(chart),
                _ => None,
            })
            .collect();
        assert_eq!(told, [2, 1, 2]);
        ctx.send(Cmd::Stop).unwrap();
        let t = Instant::now();
        run.join().unwrap();
        assert!(
            t.elapsed() < Duration::from_secs(2),
            "closing doesn't wait the minutes out"
        );
    }

    /// Issue #100: a source that serves only its newest days (Kraken's
    /// 720) answers short of what weeks ask for. Its first week starts
    /// mid-week, so it's left out; a source whose short reply is the whole
    /// history keeps a listing's first, partial week.
    #[test]
    fn a_capped_source_never_shows_a_partial_first_week() {
        const DAY: i64 = 86_400_000;
        struct Days {
            whole: bool,
        }
        impl Provider for Days {
            fn natives(&self) -> Vec<Timeframe> {
                vec![Timeframe::new(1, opentern_core::Unit::Day)]
            }
            fn latest(&self, _: &Symbol, _: Timeframe, n: usize) -> crate::provider::Result<Vec<Bar>> {
                // 720 days ending on a Monday (day 19_996 from 1970), so the
                // first is a Wednesday.
                Ok((19_996 - 719.min(n as i64 - 1)..=19_996)
                    .map(|d| Bar {
                        time: d * DAY,
                        open: d as f64,
                        high: d as f64 + 1.0,
                        low: d as f64 - 1.0,
                        close: d as f64,
                        volume: 1.0,
                        quote_volume: None,
                    })
                    .collect())
            }
            fn since(&self, _: &Symbol, _: Timeframe, _: i64) -> crate::provider::Result<Vec<Bar>> {
                Ok(Vec::new())
            }
            fn before(&self, _: &Symbol, _: Timeframe, _: i64, _: usize) -> crate::provider::Result<Vec<Bar>> {
                Ok(Vec::new())
            }
            fn stream(&self, _: &Symbol, _: Timeframe, _: &mut dyn FnMut(Live) -> bool) -> crate::provider::Result<()> {
                Ok(())
            }
            fn whole_history(&self, _: Timeframe) -> bool {
                self.whole
            }
        }
        let dir = std::env::temp_dir().join(format!("opentern-capped-{}", std::process::id()));
        let sym = pair("KRAKEN:BTCUSD");
        let week = Timeframe::new(1, opentern_core::Unit::Week);
        let first_open = |whole: bool| {
            let bars = fetch_bars_from(&Days { whole }, &dir, true, &sym, week, INITIAL, false).unwrap();
            assert!((bars[0].time / DAY + 3).rem_euclid(7) == 0, "weeks start on Monday");
            bars[0].open
        };
        // Capped: the first week shown is the first whole one.
        assert_eq!(first_open(false), (19_996 - 719 + 5) as f64);
        // Whole history: the listing's partial first week stays.
        assert_eq!(first_open(true), (19_996 - 719) as f64);
    }

    #[test]
    fn each_market_routes_to_its_source_without_silent_fallback() {
        let us = Symbol::bare("NASDAQ:AAPL");
        let nse = Symbol::bare("NSE:RELIANCE");
        let fx = Symbol::bare("FX:EURUSD");
        let id = |c: &Credentials, m, s: &Symbol, ext| market_provider(c, m, ext).cache_id(s);
        let mut c = Credentials::default();
        for ext in [false, true] {
            c = Credentials::default();
            assert_eq!(id(&c, Market::Us, &us, ext), us.id);
            assert_eq!(id(&c, Market::India, &nse, ext), nse.id);
            assert_eq!(id(&c, Market::Forex, &fx, ext), fx.id);
            c.alpaca = Some(("key".into(), "secret".into(), false));
            c.upstox = Some("token".into());
            c.oanda = Some(("token".into(), "101".into(), false));
            assert_eq!(id(&c, Market::Us, &us, ext), "NASDAQ:AAPL#alpaca-iex");
            assert_eq!(id(&c, Market::India, &nse, ext), "NSE:RELIANCE#upstox");
            assert_eq!(id(&c, Market::Forex, &fx, ext), "FX:EURUSD#oanda");
            c.set_source(Market::Us, Source::Yahoo);
            assert_eq!(id(&c, Market::Us, &us, ext), us.id);
            for m in [Market::Us, Market::India] {
                c.set_source(m, Source::Ibkr);
                c.ibkr = None;
                assert!(check_source(&c, m).is_err());
                c.ibkr = Some("https://localhost:5000".into());
                assert!(id(&c, m, &nse, ext).ends_with("#ibkr"));
            }
            c.set_source(Market::Us, Source::Alpaca);
            c.alpaca = None;
            assert!(check_source(&c, Market::Us).is_err());
            assert_ne!(id(&c, Market::Us, &us, ext), us.id);
        }
        c.set_source(Market::Forex, Source::Oanda);
        c.oanda = None;
        assert!(check_source(&c, Market::Forex).is_err());
    }

    #[test]
    fn distinct_us_feeds_do_not_share_cached_bars() {
        let sym = Symbol::bare("NASDAQ:AAPL");
        let iex = crate::alpaca::Alpaca::new("k", "s", false);
        let sip = crate::alpaca::Alpaca::new("k", "s", true);
        let yahoo = Yahoo::default().cache_id(&sym);
        assert_eq!(yahoo, sym.id);
        assert_ne!(iex.cache_id(&sym), yahoo);
        assert_ne!(sip.cache_id(&sym), yahoo);
        assert_ne!(sip.cache_id(&sym), iex.cache_id(&sym));
    }

    /// Scrolling back offline still shows the older bars the cache has
    /// (issue #70), then stops asking once it has none.
    #[test]
    fn more_shows_cached_bars_offline() {
        struct Down;
        impl Provider for Down {
            fn natives(&self) -> Vec<Timeframe> {
                vec![Timeframe::new(1, opentern_core::Unit::Minute)]
            }
            fn latest(&self, _: &Symbol, _: Timeframe, _: usize) -> crate::provider::Result<Vec<Bar>> {
                Err(Error::Offline)
            }
            fn since(&self, _: &Symbol, _: Timeframe, _: i64) -> crate::provider::Result<Vec<Bar>> {
                Err(Error::Offline)
            }
            fn before(&self, _: &Symbol, _: Timeframe, _: i64, _: usize) -> crate::provider::Result<Vec<Bar>> {
                Err(Error::Offline)
            }
            fn stream(&self, _: &Symbol, _: Timeframe, _: &mut dyn FnMut(Live) -> bool) -> crate::provider::Result<()> {
                Err(Error::Offline)
            }
        }
        let bar = |i: i64| Bar {
            time: i * 60_000,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
            quote_volume: None,
        };
        let dir = std::env::temp_dir().join(format!("opentern-more-offline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tf = Timeframe::new(1, opentern_core::Unit::Minute);
        let cache = Cache::open(&dir).unwrap();
        let sym = pair("BINANCE:BTCUSDT");
        cache.save(&sym.id, tf, &(0..100).map(bar).collect::<Vec<_>>()).unwrap();
        let (etx, erx) = unbounded();
        let (_ctx, crx) = unbounded();
        let mut s = session(
            &sym,
            (tf, tf),
            Arc::new(Down),
            Some(cache),
            (100..110).map(bar).collect(),
            crx,
            etx,
        );
        let events = |erx: &Receiver<Event>| {
            let (mut bars, mut offline) = (None, false);
            for e in erx.try_iter() {
                match e {
                    Event::Bars { bars: b, complete, .. } => {
                        assert!(!complete);
                        bars = Some(b.len());
                    }
                    Event::Status {
                        status: Status::Offline(_),
                        ..
                    } => offline = true,
                    _ => {}
                }
            }
            (bars, offline)
        };
        s.more(1);
        assert_eq!(events(&erx), (Some(110), true), "the cached bars show");
        s.more(1);
        assert_eq!(events(&erx), (None, true), "nothing more to show");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The computer slept mid-stream: the session downloads what it missed
    /// before it's live again, and says from when its bars can be relied on.
    /// So does one whose bar ended between the download and the first price,
    /// and one whose download failed though the stream works.
    #[test]
    fn bars_missed_are_downloaded_before_its_live_again() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        const MIN: i64 = 60_000;
        let now = crate::provider::now_ms() / MIN * MIN;
        let bar = move |k: i64, close: f64| Bar {
            time: now + k * MIN,
            open: close,
            high: close,
            low: close,
            close,
            volume: 1.0,
            quote_volume: None,
        };
        struct Naps {
            loads: AtomicUsize,
            streams: AtomicUsize,
            bar: Box<dyn Fn(i64, f64) -> Bar + Send + Sync>,
        }
        impl Provider for Naps {
            fn natives(&self) -> Vec<Timeframe> {
                vec![Timeframe::new(1, opentern_core::Unit::Minute)]
            }
            fn latest(&self, s: &Symbol, tf: Timeframe, _: usize) -> crate::provider::Result<Vec<Bar>> {
                self.since(s, tf, 0)
            }
            fn since(&self, _: &Symbol, _: Timeframe, _: i64) -> crate::provider::Result<Vec<Bar>> {
                let bar = &self.bar;
                Ok(match self.loads.fetch_add(1, Ordering::Relaxed) {
                    0 => vec![bar(-1, 10.0), bar(0, 11.0)],
                    // After the nap.
                    1 => vec![bar(0, 12.0), bar(1, 13.0), bar(2, 14.0)],
                    // After its bar ended unheard.
                    _ => vec![bar(2, 15.0), bar(3, 16.0)],
                })
            }
            fn before(&self, _: &Symbol, _: Timeframe, _: i64, _: usize) -> crate::provider::Result<Vec<Bar>> {
                Ok(Vec::new())
            }
            fn stream(
                &self,
                _: &Symbol,
                _: Timeframe,
                sink: &mut dyn FnMut(Live) -> bool,
            ) -> crate::provider::Result<()> {
                if self.streams.fetch_add(1, Ordering::Relaxed) == 0 {
                    assert!(sink(Live::Bar((self.bar)(0, 11.5))));
                    crate::awake::MADE_UP.with(|m| m.set(1));
                    assert!(!sink(Live::Bar((self.bar)(2, 99.0))), "the old connection is left");
                    return Ok(());
                }
                assert!(sink(Live::Bar((self.bar)(3, 16.5))));
                while sink(Live::Idle) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(())
            }
        }
        let tf = Timeframe::new(1, opentern_core::Unit::Minute);
        let sym = pair("BINANCE:BTCUSDT");
        let (etx, erx) = unbounded();
        let (ctx, crx) = unbounded();
        let naps = Naps {
            loads: AtomicUsize::new(0),
            streams: AtomicUsize::new(0),
            bar: Box::new(bar),
        };
        let mut s = session(&sym, (tf, tf), Arc::new(naps), None, Vec::new(), crx, etx);
        let run = std::thread::spawn(move || s.main());
        let (mut said, mut bars, before) = (Vec::new(), Vec::new(), crate::awake::pauses());
        until(&erx, |e| {
            match e {
                Event::Bars { bars: b, .. } => {
                    said.push("bars".to_string());
                    bars = b;
                }
                Event::Tick { bar, .. } => said.push(format!("{}", bar.close)),
                Event::Loaded { pauses, .. } => said.push(match pauses {
                    Some(n) => format!("whole {}", n - before),
                    None => "hole".into(),
                }),
                Event::Status { status, .. } => said.push(match status {
                    Status::Live => "live".into(),
                    Status::Loading => "loading".into(),
                    _ => "lost".into(),
                }),
                _ => {}
            }
            said.last().is_some_and(|s| s == "16.5")
        });
        ctx.send(Cmd::Stop).unwrap();
        run.join().unwrap();
        let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
        assert_eq!(closes, [10.0, 12.0, 13.0, 15.0, 16.0], "nothing is missing");
        let want = [
            "loading", "bars", "whole 0", "live", "live", "11.5", "lost", "bars", "whole 1", "live", "bars", "whole 1",
            "live", "16.5",
        ];
        assert_eq!(said, want);
    }

    /// Issue #130: a source that answers with no bars doesn't wipe the ones
    /// there are, however old they are.
    #[test]
    fn an_empty_answer_keeps_the_bars() {
        struct Empty;
        impl Provider for Empty {
            fn natives(&self) -> Vec<Timeframe> {
                vec![Timeframe::new(1, opentern_core::Unit::Minute)]
            }
            fn latest(&self, _: &Symbol, _: Timeframe, _: usize) -> crate::provider::Result<Vec<Bar>> {
                Ok(Vec::new())
            }
            fn since(&self, _: &Symbol, _: Timeframe, _: i64) -> crate::provider::Result<Vec<Bar>> {
                Ok(Vec::new())
            }
            fn before(&self, _: &Symbol, _: Timeframe, _: i64, _: usize) -> crate::provider::Result<Vec<Bar>> {
                Ok(Vec::new())
            }
            fn stream(&self, _: &Symbol, _: Timeframe, _: &mut dyn FnMut(Live) -> bool) -> crate::provider::Result<()> {
                Ok(())
            }
        }
        let tf = Timeframe::new(1, opentern_core::Unit::Minute);
        let now = crate::provider::now_ms() / 60_000 * 60_000;
        for newest in [now, now - 400 * 86_400_000] {
            let bars: Vec<Bar> = (0..10)
                .map(|i| Bar {
                    time: newest - (9 - i) * 60_000,
                    open: 1.0,
                    high: 1.0,
                    low: 1.0,
                    close: 1.0,
                    volume: 1.0,
                    quote_volume: None,
                })
                .collect();
            let sym = pair("BINANCE:BTCUSDT");
            let (etx, erx) = unbounded();
            let (_ctx, crx) = unbounded();
            let mut s = session(&sym, (tf, tf), Arc::new(Empty), None, bars, crx, etx);
            s.load().unwrap();
            assert!(
                erx.try_iter()
                    .any(|e| matches!(e, Event::Bars { bars, .. } if bars.len() == 10))
            );
        }
    }

    /// A listing two days old on weekly bars shows its one partial week at
    /// once: the chart can't ask for older bars while it has none.
    #[test]
    fn a_new_listing_shows_its_first_week() {
        const DAY: i64 = 86_400_000;
        struct TwoDays(Vec<Bar>);
        impl Provider for TwoDays {
            fn natives(&self) -> Vec<Timeframe> {
                vec![Timeframe::new(1, opentern_core::Unit::Day)]
            }
            fn latest(&self, _: &Symbol, _: Timeframe, _: usize) -> crate::provider::Result<Vec<Bar>> {
                Ok(self.0.clone())
            }
            fn since(&self, _: &Symbol, _: Timeframe, _: i64) -> crate::provider::Result<Vec<Bar>> {
                Ok(self.0.clone())
            }
            fn before(&self, _: &Symbol, _: Timeframe, _: i64, _: usize) -> crate::provider::Result<Vec<Bar>> {
                Ok(Vec::new())
            }
            fn stream(&self, _: &Symbol, _: Timeframe, _: &mut dyn FnMut(Live) -> bool) -> crate::provider::Result<()> {
                Ok(())
            }
        }
        // 1 January 1970 was a Thursday: days 6 and 7 are a Wednesday and
        // a Thursday.
        let bars = [6, 7].map(|i| Bar {
            time: i * DAY,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
            quote_volume: None,
        });
        let sym = pair("BINANCE:BTCUSDT");
        let (etx, erx) = unbounded();
        let (_ctx, crx) = unbounded();
        let mut s = session(
            &sym,
            (
                Timeframe::new(1, opentern_core::Unit::Week),
                Timeframe::new(1, opentern_core::Unit::Day),
            ),
            Arc::new(TwoDays(bars.to_vec())),
            None,
            Vec::new(),
            crx,
            etx,
        );
        s.load().unwrap();
        let shown = erx
            .try_iter()
            .filter_map(|e| match e {
                Event::Bars { bars, .. } => Some(bars.len()),
                _ => None,
            })
            .last();
        assert_eq!(shown, Some(1));
    }

    /// A chart unopened for longer than one download: its cached bars stay,
    /// and scrolling back fills the days between from the source before
    /// the cache's, each bar once.
    #[test]
    fn a_long_unopened_chart_fills_its_hole() {
        let min = 60_000;
        let now = crate::provider::now_ms() / min * min;
        let start = now - 10 * 1440 * min;
        let bar = |t: i64| Bar {
            time: t,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: (t / min) as f64,
            volume: 1.0,
            quote_volume: None,
        };
        // The source has every minute of the last 10 days.
        let all: Vec<Bar> = (0..10 * 1440).map(|i| bar(start + i * min)).collect();
        struct Source(Vec<Bar>);
        impl Provider for Source {
            fn natives(&self) -> Vec<Timeframe> {
                vec![Timeframe::new(1, opentern_core::Unit::Minute)]
            }
            fn latest(&self, _: &Symbol, _: Timeframe, n: usize) -> crate::provider::Result<Vec<Bar>> {
                Ok(self.0[self.0.len().saturating_sub(n)..].to_vec())
            }
            fn since(&self, _: &Symbol, _: Timeframe, t: i64) -> crate::provider::Result<Vec<Bar>> {
                Ok(self.0.iter().filter(|b| b.time >= t).copied().collect())
            }
            fn before(&self, _: &Symbol, _: Timeframe, end: i64, n: usize) -> crate::provider::Result<Vec<Bar>> {
                let z = self.0.partition_point(|b| b.time < end);
                Ok(self.0[z.saturating_sub(n)..z].to_vec())
            }
            fn stream(&self, _: &Symbol, _: Timeframe, _: &mut dyn FnMut(Live) -> bool) -> crate::provider::Result<()> {
                Err(Error::Offline)
            }
        }
        let dir = std::env::temp_dir().join(format!("opentern-hole-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tf = Timeframe::new(1, opentern_core::Unit::Minute);
        let cache = Cache::open(&dir).unwrap();
        let sym = pair("BINANCE:BTCUSDT");
        // Cached: the first day, plus 100 bars from before the source's reach.
        let older: Vec<Bar> = (1..=100).map(|i| bar(start - i * min)).rev().collect();
        cache.save(&sym.id, tf, &older).unwrap();
        cache.save(&sym.id, tf, &all[..1440]).unwrap();
        let (etx, _erx) = unbounded();
        let (_ctx, crx) = unbounded();
        let mut s = session(
            &sym,
            (tf, tf),
            Arc::new(Source(all.clone())),
            Some(Cache::open(&dir).unwrap()),
            Vec::new(),
            crx,
            etx,
        );
        s.load().unwrap();
        assert_eq!(s.state().bars.len(), INITIAL, "the newest bars first");
        assert!(s.gap.is_some());
        for _ in 0..20 {
            s.more(1);
        }
        let want: Vec<i64> = older.iter().chain(&all).map(|b| b.time).collect();
        let got: Vec<i64> = s.state().bars.iter().map(|b| b.time).collect();
        assert_eq!(got, want, "every minute once, in order");
        let kept = cache.last(&sym.id, tf, 1_000_000).unwrap();
        assert_eq!(kept.len(), want.len(), "the cache kept its old bars, none twice");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A source with every bar it's given, all of them adjusted for a split.
    struct Has(Vec<Bar>);
    impl Provider for Has {
        fn natives(&self) -> Vec<Timeframe> {
            vec![Timeframe::new(1, opentern_core::Unit::Minute)]
        }
        fn latest(&self, _: &Symbol, _: Timeframe, n: usize) -> crate::provider::Result<Vec<Bar>> {
            Ok(self.0[self.0.len().saturating_sub(n)..].to_vec())
        }
        fn since(&self, _: &Symbol, _: Timeframe, t: i64) -> crate::provider::Result<Vec<Bar>> {
            Ok(self.0.iter().filter(|b| b.time >= t).copied().collect())
        }
        fn before(&self, _: &Symbol, _: Timeframe, end: i64, n: usize) -> crate::provider::Result<Vec<Bar>> {
            let z = self.0.partition_point(|b| b.time < end);
            Ok(self.0[z.saturating_sub(n)..z].to_vec())
        }
        fn stream(&self, _: &Symbol, _: Timeframe, _: &mut dyn FnMut(Live) -> bool) -> crate::provider::Result<()> {
            Err(Error::Offline)
        }
    }

    fn priced(time: i64, price: f64) -> Bar {
        Bar {
            time,
            open: price,
            high: price,
            low: price,
            close: price,
            volume: 1.0,
            quote_volume: None,
        }
    }

    /// A stretch of the past, whether the source pages back or not, with a
    /// few bars from before it and none from after.
    #[test]
    fn a_stretch_of_the_past() {
        let min = 60_000;
        let all: Vec<Bar> = (0..20_000).map(|i| priced(i * min, i as f64)).collect();
        let sym = Symbol::bare("BINANCE:BTCUSDT");
        struct Newer(Has);
        impl Provider for Newer {
            fn natives(&self) -> Vec<Timeframe> {
                self.0.natives()
            }
            fn latest(&self, s: &Symbol, t: Timeframe, n: usize) -> crate::provider::Result<Vec<Bar>> {
                self.0.latest(s, t, n)
            }
            fn since(&self, s: &Symbol, tf: Timeframe, t: i64) -> crate::provider::Result<Vec<Bar>> {
                self.0.since(s, tf, t)
            }
            fn before(&self, _: &Symbol, _: Timeframe, _: i64, _: usize) -> crate::provider::Result<Vec<Bar>> {
                Ok(Vec::new())
            }
            fn stream(&self, _: &Symbol, _: Timeframe, _: &mut dyn FnMut(Live) -> bool) -> crate::provider::Result<()> {
                Err(Error::Offline)
            }
        }
        let (from, to) = (9_000 * min, 9_600 * min);
        let five = Timeframe::new(5, opentern_core::Unit::Minute);
        let sources: [Box<dyn Provider>; 2] = [Box::new(Has(all.clone())), Box::new(Newer(Has(all.clone())))];
        for p in &sources {
            let got = stretch_from(&**p, &sym, five, (from, to)).unwrap();
            assert!(got[0].time < from && got.windows(2).all(|w| w[1].time - w[0].time == 5 * min));
            assert_eq!(got.last().map(|b| (b.time, b.close)), Some((to - 5 * min, 9_599.0)));
        }
    }

    /// Issue #169: a split while a chart went unopened too long to top up
    /// its cache. No bar at the old price is shown or kept, whether the
    /// download meets the cache at once, on scrolling back, or in a fetch.
    #[test]
    fn a_split_shows_however_long_the_chart_was_away() {
        let min = 60_000;
        let tf = Timeframe::new(1, opentern_core::Unit::Minute);
        let now = crate::provider::now_ms() / min * min;
        let sym = Symbol::bare("NASDAQ:AAPL");
        // A minute in every twenty, as a thin stock trades.
        let n = INITIAL + 4_000;
        let at = |i: usize| now - (n - i) as i64 * 20 * min;
        let all: Vec<Bar> = (0..n).map(|i| priced(at(i), 50.0)).collect();
        for (name, cached) in [("meets", all.len() - 1_000), ("later", all.len() - INITIAL - 1_700)] {
            let dir = std::env::temp_dir().join(format!("opentern-split-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let cache = Cache::open(&dir).unwrap();
            let old: Vec<Bar> = all[..cached].iter().map(|b| priced(b.time, 100.0)).collect();
            cache.save(&sym.id, tf, &old).unwrap();
            let (etx, _erx) = unbounded();
            let (_ctx, crx) = unbounded();
            let source = Arc::new(Has(all.clone()));
            let own = Some(Cache::open(&dir).unwrap());
            let mut s = session(&sym, (tf, tf), source.clone(), own, Vec::new(), crx, etx);
            assert!(bars_behind(old.last().unwrap().time, tf) > s.wanted(), "{name}");
            s.load().unwrap();
            assert_eq!(s.gap.is_some(), name == "later");
            for _ in 0..12 {
                s.more(1);
            }
            let got = s.state().bars.clone();
            assert_eq!(got.len(), all.len(), "{name}");
            assert!(got.iter().all(|b| b.close == 50.0), "{name}");
            let kept = cache.last(&sym.id, tf, 1_000_000).unwrap();
            assert!(kept.len() > INITIAL && kept.iter().all(|b| b.close == 50.0), "{name}");
            // A one-off fetch, on a cache just as old.
            cache.clear(&sym.id, tf).unwrap();
            cache.save(&sym.id, tf, &old).unwrap();
            let n = all.len() - cached + 500;
            fetch_bars_from(source.as_ref(), &dir, false, &sym, tf, n, false).unwrap();
            let kept = cache.last(&sym.id, tf, 1_000_000).unwrap();
            assert!(kept.iter().all(|b| b.close == 50.0), "{name}: a fetch");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Issue #169: a split inside the forming week. Each tick sends the week
    /// as the chart first got it, not with the days before at the old price.
    #[test]
    fn a_tick_keeps_the_split_in_the_forming_week() {
        const DAY: i64 = 86_400_000;
        let (day, week) = (
            Timeframe::new(1, opentern_core::Unit::Day),
            Timeframe::new(1, opentern_core::Unit::Week),
        );
        // From Monday 5 January 1970; a 2:1 split on Wednesday the 14th.
        let days: Vec<Bar> = [4, 5, 6, 7, 8, 11, 12, 13]
            .iter()
            .map(|&d| priced(d * DAY, if d < 13 { 100.0 } else { 50.0 }))
            .collect();
        let (etx, erx) = unbounded();
        let (_ctx, crx) = unbounded();
        let mut s = session(
            &Symbol::bare("NASDAQ:AAPL"),
            (week, day),
            Arc::new(Has(Vec::new())),
            None,
            days,
            crx,
            etx,
        );
        s.state().splits = vec![(13 * DAY, 2.0)];
        s.shared.publish(&mut s.shared.lock());
        s.tick(Bar {
            volume: 3.0,
            ..priced(13 * DAY, 51.0)
        });
        let (mut shown, mut tick) = (None, None);
        for e in erx.try_iter() {
            match e {
                Event::Bars { bars, .. } => shown = bars.last().copied(),
                Event::Tick { bar, .. } => tick = Some(bar),
                _ => {}
            }
        }
        let (shown, tick) = (shown.unwrap(), tick.unwrap());
        assert_eq!((shown.open, shown.high, shown.volume), (50.0, 50.0, 5.0));
        assert_eq!((tick.time, tick.open), (shown.time, 50.0));
        assert_eq!((tick.high, tick.low, tick.close, tick.volume), (51.0, 50.0, 51.0, 7.0));
        // Next week it's over, and costs nothing.
        s.tick(priced(18 * DAY, 60.0));
        let last = erx.try_iter().filter_map(|e| match e {
            Event::Tick { bar, .. } => Some(bar),
            _ => None,
        });
        assert_eq!(last.last().map(|b| (b.open, b.volume)), Some((60.0, 1.0)));
    }

    /// Issue #186: what a source sends with a part missing is neither shown
    /// nor saved so, and the right day takes its place while the chart is
    /// open, on a week too.
    #[test]
    fn a_day_sent_in_part_is_put_right_when_it_comes_whole() {
        const DAY: i64 = 86_400_000;
        let (day, week) = (
            Timeframe::new(1, opentern_core::Unit::Day),
            Timeframe::new(1, opentern_core::Unit::Week),
        );
        let row = |d: i64, o: f64, h: f64, l: f64, c: f64| Bar {
            open: o,
            high: h,
            low: l,
            ..priced(d * DAY, c)
        };
        let sym = Symbol::bare("CME_MINI:ES1!");
        // Monday 5 January 1970 on.
        let sent = vec![row(4, 7450.0, 7472.0, 7359.0, 7391.5), row(5, 0.0, 0.0, 0.0, 7377.5)];
        let whole = row(5, 7387.75, 7401.0, 7370.0, 7380.0);
        for tf in [day, week] {
            let dir = tempfile::tempdir().unwrap();
            let cache = Cache::open(dir.path()).unwrap();
            let p: Arc<dyn Provider> = Arc::new(crate::sane::Checked(Arc::new(Has(sent.clone()))));
            let (etx, erx) = unbounded();
            let (_ctx, crx) = unbounded();
            let mut s = session(&sym, (tf, day), p, Some(cache), Vec::new(), crx, etx);
            s.load().unwrap();
            let shown = |erx: &Receiver<Event>| {
                let all = erx.try_iter().filter_map(|e| match e {
                    Event::Bars { bars, .. } => Some(bars),
                    _ => None,
                });
                all.last()
            };
            let saved = |s: &Session| s.cache.as_ref().unwrap().last(&s.cache_id, day, 9).unwrap();
            assert!(shown(&erx).unwrap().iter().all(|b| b.low >= 7359.0));
            let flat = saved(&s)[1];
            assert_eq!(
                (flat.open, flat.high, flat.low, flat.close),
                (7377.5, 7377.5, 7377.5, 7377.5)
            );
            // The next day is on when the real one comes.
            s.tick(row(6, 7380.0, 7390.0, 7379.0, 7385.0));
            erx.try_iter().for_each(drop);
            s.tick(whole);
            let bars = shown(&erx).expect("sent again");
            if tf == day {
                assert_eq!(bars[1], whole);
            } else {
                assert_eq!((bars[0].high, bars[0].low, bars[0].close), (7472.0, 7359.0, 7385.0));
            }
            assert_eq!(saved(&s)[1], whole);
            // The same again changes nothing, and nothing is sent.
            s.tick(whole);
            assert_eq!(erx.try_iter().count(), 0);
        }
    }

    #[test]
    fn a_quote_that_cant_be_isnt_one() {
        let had = Some((7391.5, 7455.0, None));
        let ok = |id: &str, last: f64, prev: f64, had| possible(id, (last, prev, None), had).map(|q| (q.0, q.1));
        for id in ["CME_MINI:ES1!", "NASDAQ:AAPL", "BINANCE:BTCUSDT"] {
            assert_eq!(ok(id, 0.0, 7391.5, None), None, "{id}");
            assert_eq!(ok(id, 0.0, 0.0, had), None, "{id}");
            assert_eq!(ok(id, f64::NAN, 7391.5, had), None, "{id}");
            assert_eq!(ok(id, 7377.5, 0.0, had), Some((7377.5, 7455.0)), "{id}");
            assert_eq!(ok(id, 7377.5, f64::NAN, None), Some((7377.5, 0.0)), "{id}");
            assert_eq!(ok(id, 7377.5, 7391.5, had), Some((7377.5, 7391.5)), "{id}");
        }
        assert_eq!(ok("NYMEX:CL1!", -37.63, 18.27, None), Some((-37.63, 18.27)));
        assert_eq!(ok("TVC:US03MY", 0.0, 0.003, None), Some((0.0, 0.003)));
        assert_eq!(ok("BINANCE:BTCUSDT.P_OI", 0.0, 90.0, None), Some((0.0, 90.0)));
    }

    /// ADJ's weeks are made of adjusted days: a dividend on a Wednesday
    /// moves that week's Monday and Tuesday and not the rest, which scaling
    /// the week as a whole gets wrong. EXT's bars are cached apart.
    #[test]
    fn a_fetch_is_made_like_the_chart() {
        const DAY: i64 = 86_400_000;
        struct Days;
        impl Provider for Days {
            fn natives(&self) -> Vec<Timeframe> {
                vec![Timeframe::new(1, opentern_core::Unit::Day)]
            }
            fn latest(&self, _: &Symbol, _: Timeframe, n: usize) -> crate::provider::Result<Vec<Bar>> {
                // Weekdays from Monday 5 January 1970, at 100 and flat; the
                // high grows a little through the week.
                let all: Vec<Bar> = (4..200)
                    .filter(|d| (d + 3) % 7 < 5)
                    .map(|d| Bar {
                        time: d * DAY,
                        open: 100.0,
                        high: if (d + 3) % 7 == 2 { 120.0 } else { 110.0 },
                        low: 90.0,
                        close: 100.0,
                        volume: 1.0,
                        quote_volume: None,
                    })
                    .collect();
                Ok(all[all.len().saturating_sub(n)..].to_vec())
            }
            fn since(&self, s: &Symbol, tf: Timeframe, t: i64) -> crate::provider::Result<Vec<Bar>> {
                Ok(self.latest(s, tf, 1000)?.into_iter().filter(|b| b.time >= t).collect())
            }
            fn before(&self, _: &Symbol, _: Timeframe, _: i64, _: usize) -> crate::provider::Result<Vec<Bar>> {
                Ok(Vec::new())
            }
            fn stream(&self, _: &Symbol, _: Timeframe, _: &mut dyn FnMut(Live) -> bool) -> crate::provider::Result<()> {
                Ok(())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let mut sym = Symbol::bare("NASDAQ:KO");
        sym.timezone = "America/New_York".into();
        let week = Timeframe::new(1, opentern_core::Unit::Week);
        // Monday 6 July 1970 is day 186; a dividend of 10 the Wednesday
        // after, and a later split the prices have already.
        let adjust = Adjust {
            dividends: vec![(188 * DAY, 10.0)],
            splits: vec![(150 * DAY, 2.0)],
        };
        let get = |n, adjust| fetch_like_from(&Days, dir.path(), true, &sym, week, n, (false, adjust)).unwrap();
        let plain = get(1000, None);
        let adj = get(1000, Some(&adjust));
        assert_eq!(plain.len(), adj.len());
        assert!(plain.iter().zip(&adj).all(|(a, b)| a.time == b.time));
        let k = adj.iter().position(|b| b.time == 186 * DAY).unwrap();
        // Up to Tuesday at 90%, then as it was: the high is Wednesday's.
        assert_eq!((adj[k].open, adj[k].high, adj[k].close), (90.0, 120.0, 100.0));
        assert!((adj[k].low - 81.0).abs() < 1e-9);
        assert!((adj[k - 1].close - 90.0).abs() < 1e-9 && adj[k + 1] == plain[k + 1]);
        assert_eq!(get(5, Some(&adjust)), adj[adj.len() - 5..]);
        // The lists' fingerprints tell them apart.
        let other = Adjust {
            dividends: vec![(188 * DAY, 10.5)],
            ..adjust.clone()
        };
        assert!(adjust.id() == adjust.clone().id() && adjust.id() != other.id());
        assert_ne!(adjust.id(), Adjust::default().id());

        let day = Timeframe::new(1, opentern_core::Unit::Day);
        for ext in [false, true] {
            fetch_bars_from(&Days, dir.path(), false, &sym, day, 50, ext).unwrap();
        }
        let cache = Cache::open(dir.path()).unwrap();
        for id in ["NASDAQ:KO", "NASDAQ:KO#ext"] {
            assert!(!cache.last(id, day, 10).unwrap().is_empty(), "{id}");
        }
    }

    /// An index's price follows its new weights at once, on the same list.
    #[test]
    fn an_index_is_quoted_on_its_weights_now() {
        let _alone = CUSTOMS.lock().unwrap_or_else(|e| e.into_inner());
        let id = "CUSTOM:REWEIGHED";
        let formula =
            |u: f64| crate::expr::set_customs([(id.to_string(), vec![(i64::MIN, format!("{u}*NASDAQ:AAPL"))])]);
        formula(1.0);
        let (cmd, cmds) = unbounded();
        let (tx, rx) = unbounded();
        let out = Out {
            tx,
            wake: Arc::new(|| {}),
        };
        let worker = std::thread::spawn(move || quote_worker(true, std::env::temp_dir(), cmds, out));
        let price = || {
            let soon = Instant::now() + Duration::from_secs(5);
            while let Ok(e) = rx.recv_deadline(soon) {
                if let Event::Quote { id: i, last, .. } = e
                    && i == id
                {
                    return last;
                }
            }
            panic!("no quote")
        };
        cmd.send(QuoteCmd::Set(vec![Symbol::bare(id)])).unwrap();
        let before = price();
        formula(2.0);
        // (The made-up price moves on a little meanwhile.)
        assert!((price() / before - 2.0).abs() < 0.2);
        drop(cmd);
        worker.join().unwrap();
    }
}
