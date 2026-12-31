//! Watches alerts with no chart: a data session per (symbol, interval) an
//! alert needs (each symbol of a watchlist alert's list), and each plot or
//! script alert's study run on those bars, per symbol.
//! The app uses it for alerts whose symbol or study isn't on the chart;
//! the background process (`opentern --daemon`) for every alert. Nothing
//! here touches the UI.

use opentern_core::{Bar, Symbol, Timeframe};
use opentern_data::awake::Fresh;
use opentern_data::hub::Like;
use opentern_data::yahoo::Ext;
use opentern_data::{Event, Request};
use opentern_engine::alerts::{Alert, Closed, Condition, Freq};
use opentern_pine::PineStudy;
use opentern_series::study::{Inputs, Instance};
use std::collections::HashMap;
use std::path::PathBuf;

/// What an alert sees now.
pub enum Probe {
    /// (value, level, bar) for price, line, plot and move alerts.
    Values(f64, f64, OnBar),
    /// Script alerts: everything the script raised, and the newest bar.
    Script(Vec<Raised>, OnBar),
    /// Not known yet (no bars, or the study failed).
    Nothing,
}

/// What an alert sees now, and the bars that closed since it last judged one.
pub struct Look {
    pub probe: Probe,
    pub closes: Vec<Closed>,
}

impl Look {
    /// `closes` gives the bars from the first moment up to (not with) the
    /// second; asked only when any can have closed since `from`.
    pub fn with(probe: Probe, from: Option<i64>, now: i64, closes: impl FnOnce((i64, i64)) -> Vec<Closed>) -> Look {
        let closes = match (&probe, from) {
            (Probe::Values(_, _, on) | Probe::Script(_, on), Some(from)) => {
                let until = on.time + i64::from(now >= on.settles);
                if from < until {
                    closes((from, until))
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        };
        Look { probe, closes }
    }
}

/// Whether an alert needs its bars whole, not just the price now.
pub fn needs_bars(a: &Alert) -> bool {
    a.several() || a.freq == Freq::OncePerBarClose || !a.condition.on_price()
}

/// A condition that can't be true now (a line past its end): not known for
/// an alert that has only it, false among several.
pub fn untrue(a: &Alert, price: f64, on: OnBar) -> Probe {
    match a.several() {
        true => Probe::Values(price, f64::NAN, on),
        false => Probe::Nothing,
    }
}

/// The bar an alert's look is on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct OnBar {
    pub time: i64,
    /// When nothing can change it any more (`strategy::bar_end`).
    pub ends: i64,
    /// When it counts as closed with no newer one in
    /// (`strategy::settles_at`).
    pub settles: i64,
}

impl OnBar {
    pub fn of(symbol: &Symbol, tf: Timeframe, time: i64, ext: bool) -> OnBar {
        OnBar {
            time,
            ends: crate::strategy::bar_end(symbol, tf, time, ext),
            settles: crate::strategy::settles_at(symbol, tf, time, ext),
        }
    }

    /// One that's over for nobody yet.
    #[cfg(test)]
    pub fn open(time: i64) -> OnBar {
        OnBar {
            time,
            ends: i64::MAX,
            settles: i64::MAX,
        }
    }
}

/// What a batch of events has brought a price of since the last look at the
/// alerts, so each price can be seen before the next one takes its place.
#[derive(Default)]
pub struct Priced(std::collections::HashSet<(u64, String)>);

impl Priced {
    /// Whether `e` is another price of something that has one already: look
    /// at the prices so far before applying it.
    pub fn again(&mut self, e: &Event) -> bool {
        // By chart or feed session, or by symbol.
        let key = match e {
            Event::Tick { chart, .. } => (*chart, String::new()),
            Event::Quote { id, .. } => (0, id.clone()),
            Event::Extended { id, .. } => (1, id.clone()),
            _ => return false,
        };
        let again = self.0.contains(&key);
        if again {
            self.0.clear();
        }
        self.0.insert(key);
        again
    }
}

/// One alert a script raised.
pub struct Raised {
    /// Its bar's time: a longer interval's, for a script that runs on one.
    pub time: i64,
    /// The bar of the alert's interval it came on.
    pub at: i64,
    /// Whether its bar had closed, when the script says so.
    pub closed: Option<bool>,
    pub message: String,
    /// Its `alertcondition`'s, or empty.
    pub title: String,
}

/// Sequence numbers of the bars its scripts' requests read (below the
/// charts', `feeds::SEQ_BASE`, and above the Strategy Lab's).
const SEQ_BASE: u64 = (1 << 42) - (1 << 32);

/// A series an alert's script reads besides its own bars.
struct Series {
    seq: u64,
    /// As the script wrote it.
    symbol: String,
    tf: Timeframe,
    like: Like,
    asked: std::time::Instant,
    pending: bool,
    /// Bars that came in, and were asked for (as `feeds::FeedReq`).
    count: usize,
    want: usize,
    failed: bool,
    /// When its bars came (ms), and whether they were from before the first
    /// bar they're read on (`FeedReq::again`).
    at: i64,
    again: bool,
}

/// What the scripts need of a series.
struct Needed {
    symbol: String,
    tf: Timeframe,
    like: Like,
    count: usize,
    /// It's kept up to date.
    fresh: bool,
    /// The first bar of what it's put before.
    first: i64,
}

struct Feed {
    session: u64,
    symbol: Symbol,
    tf: Timeframe,
    /// Asked for with extended hours.
    ext: bool,
    bars: Vec<Bar>,
    /// The first bar of each day, kept along with `bars` (it took a pass
    /// over the whole history on every tick).
    sessions: Vec<bool>,
    tz: jiff::tz::TimeZone,
    /// Bumped on every change; `resets` when the whole series is replaced.
    version: u64,
    resets: u64,
    /// The session's fresh data has come (`Status::Live`). Before it the
    /// bars are the cache's, whose last close can be hours old; alerts
    /// wait, or they fired on it.
    live: bool,
    /// Nor are they to go by after a pause, or with a hole in them.
    fresh: Fresh,
}

impl Feed {
    /// What an alert goes by is there, and not from before a pause.
    fn ready(&self, a: &Alert) -> bool {
        let fresh = if needs_bars(a) {
            self.fresh.bars()
        } else {
            self.fresh.price()
        };
        self.live && fresh
    }

    /// Which of `bars` open a trading day (US stocks: with their night).
    fn day_starts(&self, bars: &[Bar]) -> Vec<bool> {
        let market = opentern_core::calendar::Market::of(&self.symbol);
        opentern_series::study::sessions_from(bars, self.tf, &self.tz, market)
    }
}

struct Run {
    /// The spec and feed it was built for (rebuilt if either changes).
    key: String,
    /// Its bars' feed.
    feed: String,
    inst: Option<Instance>,
    version: u64,
    resets: u64,
    error: Option<String>,
    /// A whole-history run under way off the UI thread (the alert waits
    /// for it; it's stepped over the ticks since once it's back).
    job: Option<crate::chart::jobs::Job>,
}

pub struct Watcher {
    feeds: HashMap<String, Feed>,
    /// Each alert's study, per symbol it watches and condition.
    runs: HashMap<(i64, String, usize), Run>,
    /// US stocks' extended-hours prices, as the quotes bring them.
    extended: HashMap<String, Ext>,
    scripts: PathBuf,
    /// The bars their `request.security` calls read, by `feed_key`: its own,
    /// as a chart's follow that chart.
    store: opentern_pine::Feeds,
    series: HashMap<String, Series>,
    next_seq: u64,
}

/// The data an alert needs for one symbol: that symbol on its interval,
/// with extended hours if it asks for them.
fn feed_key(a: &Alert, symbol: &str) -> String {
    let ext = if a.ext == Some(true) { "|ext" } else { "" };
    format!("{symbol}|{}{ext}", a.tf)
}

/// The extended-hours price an alert goes by when its bars leave it out:
/// (price, the time of the bar it counts in).
pub fn beside(e: Option<Ext>, last: Option<i64>, tf: Timeframe, now: i64) -> Option<(f64, i64)> {
    let e = e.filter(|e| e.fresh(now) && crate::chart::leaves_out(e, last, tf, now))?;
    let bar = match tf.millis().filter(|_| tf.is_intraday()) {
        Some(step) => now.div_euclid(step) * step,
        None => last.unwrap_or(0),
    };
    Some((e.price, bar))
}

/// The symbols an alert watches, with their details: its own, or every
/// one in its watchlist.
pub fn targets(a: &Alert) -> Vec<Symbol> {
    match &a.list {
        Some(l) => l.symbols.clone(),
        None => vec![a.sym.clone().unwrap_or_else(|| Symbol::bare(&a.symbol))],
    }
}

/// Whether any symbol it watches trades outside regular hours.
pub fn extendable(a: &Alert) -> bool {
    targets(a).iter().any(opentern_core::calendar::has_extended_hours)
}

impl Watcher {
    pub fn new(scripts: PathBuf) -> Watcher {
        Watcher {
            feeds: HashMap::new(),
            runs: HashMap::new(),
            extended: HashMap::new(),
            scripts,
            store: Default::default(),
            series: HashMap::new(),
            next_seq: SEQ_BASE,
        }
    }

    pub fn set_scripts_dir(&mut self, dir: PathBuf) {
        if dir != self.scripts {
            self.scripts = dir;
            self.runs.clear();
        }
    }

    /// The symbols the alerts watch (one on two intervals twice).
    pub fn symbols(&self) -> impl Iterator<Item = &Symbol> {
        self.feeds.values().map(|f| &f.symbol)
    }

    /// Opens sessions for these alerts' symbols and closes the rest.
    pub fn sync<'a>(&mut self, alerts: impl Iterator<Item = &'a Alert>, send: &dyn Fn(Request)) {
        let mut wanted: HashMap<String, (Symbol, Timeframe, bool)> = HashMap::new();
        let mut ids: HashMap<i64, usize> = HashMap::new();
        for a in alerts {
            ids.insert(a.id, a.parts());
            let Some(tf) = Timeframe::parse(&a.tf) else { continue };
            for sym in targets(a) {
                let ext = a.extended(&sym);
                wanted.entry(feed_key(a, &sym.id)).or_insert((sym, tf, ext));
            }
        }
        self.feeds.retain(|k, f| {
            let keep = wanted.contains_key(k);
            if !keep {
                send(Request::Close { chart: f.session });
            }
            keep
        });
        for (k, (symbol, tf, ext)) in wanted {
            if self.feeds.contains_key(&k) {
                continue;
            }
            let session = crate::chart::new_session_id();
            send(Request::Open {
                chart: session,
                symbol: symbol.clone(),
                tf,
                ext,
            });
            let tz = jiff::tz::TimeZone::get(&symbol.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
            self.feeds.insert(
                k,
                Feed {
                    session,
                    symbol,
                    tf,
                    ext,
                    bars: Vec::new(),
                    sessions: Vec::new(),
                    tz,
                    version: 0,
                    resets: 0,
                    live: false,
                    fresh: Fresh::default(),
                },
            );
        }
        self.runs.retain(|(id, _, k), _| ids.get(id).is_some_and(|n| k < n));
    }

    /// Forgets these symbols' data (indices whose weights changed): `sync`
    /// opens them again.
    pub fn start_over(&mut self, symbols: &[Symbol], send: &dyn Fn(Request)) {
        let on = |id: &str| symbols.iter().any(|s| s.id == id);
        self.feeds.retain(|_, f| {
            if on(&f.symbol.id) {
                send(Request::Close { chart: f.session });
            }
            !on(&f.symbol.id)
        });
        self.runs.retain(|(_, id, _), _| !on(id));
    }

    /// Asks for the bars its scripts' requests read, and for new ones once
    /// a minute, as the charts do (`App::request_feeds`). `resolve` turns a
    /// symbol as a script writes it into one.
    pub fn sync_series(&mut self, resolve: &dyn Fn(&str) -> Symbol, send: &dyn Fn(Request)) {
        let mut need: HashMap<String, Needed> = HashMap::new();
        for r in self.runs.values() {
            let Some(p) = r.inst.as_ref().and_then(pine) else {
                continue;
            };
            let Some(f) = self.feeds.get(&r.feed).filter(|f| f.live) else {
                continue;
            };
            let read = p.wanted().iter().chain(p.read_feeds()).map(|x| (x, true));
            for (want, fresh) in read.chain(p.older().iter().map(|x| (x, false))) {
                let count = crate::feeds::bars_needed(&f.bars, f.tf, want.tf);
                let e = need.entry(want.key()).or_insert_with(|| Needed {
                    symbol: want.symbol.clone(),
                    tf: want.tf,
                    like: crate::feeds::like_of(want.cut),
                    count: 0,
                    fresh: false,
                    first: i64::MIN,
                });
                e.count = e.count.max(count);
                e.fresh |= fresh;
                if let Some(b) = f.bars.first().filter(|_| !fresh) {
                    e.first = e.first.max(b.time);
                }
            }
        }
        let dropped = |k: &String| !need.contains_key(k);
        if self.series.keys().any(dropped) {
            self.series.retain(|k, s| !dropped(k) || s.pending);
            let mut store = self.store.write().unwrap_or_else(|e| e.into_inner());
            store.retain(|k, _| self.series.contains_key(k));
        }
        let now = std::time::Instant::now();
        for (key, n) in need {
            let s = self.series.entry(key).or_insert_with(|| {
                self.next_seq += 1;
                Series {
                    seq: self.next_seq,
                    symbol: n.symbol,
                    tf: n.tf,
                    like: n.like,
                    asked: now,
                    pending: false,
                    count: 0,
                    want: 0,
                    failed: false,
                    at: 0,
                    again: false,
                }
            });
            let old = now - s.asked > crate::feeds::REFRESH;
            let short = s.count == 0 || s.count + crate::feeds::SHORT < n.count;
            let stale = s.at < n.first;
            if s.pending
                || !(if s.failed {
                    old
                } else {
                    short || stale || (n.fresh && old)
                })
            {
                continue;
            }
            s.again |= stale && s.count > 0;
            (s.asked, s.pending, s.want) = (now, true, n.count);
            send(Request::Fetch {
                seq: s.seq,
                symbol: resolve(&s.symbol),
                tf: s.tf,
                count: n.count,
                like: s.like.clone(),
            });
        }
    }

    /// Bars its scripts read came in.
    fn series_fetched(&mut self, seq: u64, result: Result<Vec<Bar>, String>) {
        use crate::feeds::CatchUp;
        let Some((key, s)) = self.series.iter_mut().find(|(_, s)| s.seq == seq) else {
            return;
        };
        s.pending = false;
        s.failed = result.is_err();
        let bars = match result {
            Ok(b) => b,
            Err(e) => {
                crate::diag::crumb(format!("alerts: couldn't load {key} for a script: {e}"));
                return;
            }
        };
        s.count = s.count.max(s.want);
        s.at = jiff::Timestamp::now().as_millisecond();
        let again = std::mem::take(&mut s.again);
        let how = match crate::feeds::store_feed(&mut self.store.write().unwrap_or_else(|e| e.into_inner()), key, bars)
        {
            CatchUp::Step if again => CatchUp::Replay,
            how => how,
        };
        for r in self.runs.values_mut() {
            let Some(p) = r.inst.as_ref().and_then(pine) else {
                continue;
            };
            let mut read = p.wanted().iter().chain(p.read_feeds()).chain(p.older());
            if !read.any(|w| w.key() == *key) {
                continue;
            }
            match how {
                // From the first bar, whatever is under way.
                CatchUp::Replay => (r.job, r.version, r.resets) = (None, 0, u64::MAX),
                CatchUp::Step => r.version = 0,
                CatchUp::None => {}
            }
        }
    }

    /// Takes the hub events meant for its sessions; hands back the rest.
    pub fn apply(&mut self, e: Event) -> Option<Event> {
        let e = match e {
            Event::Fetched { seq, result, .. } if (SEQ_BASE..crate::feeds::SEQ_BASE).contains(&seq) => {
                self.series_fetched(seq, result);
                return None;
            }
            e => e,
        };
        if let Event::Extended { id, ext } = &e {
            match ext {
                Some(x) => self.extended.insert(id.clone(), *x),
                None => self.extended.remove(id),
            };
            return Some(e);
        }
        let chart = match &e {
            Event::Bars { chart, .. } | Event::Tick { chart, .. } | Event::Lot { chart, .. } => *chart,
            Event::Status { chart, .. } | Event::Corporate { chart, .. } => *chart,
            Event::Loaded { chart, .. } => *chart,
            _ => return Some(e),
        };
        let Some(f) = self.feeds.values_mut().find(|f| f.session == chart) else {
            return Some(e);
        };
        f.fresh.hear(&e);
        match e {
            Event::Bars { bars, .. } => {
                f.sessions = f.day_starts(&bars);
                f.bars = bars;
                f.version += 1;
                f.resets += 1;
            }
            Event::Tick { bar, .. } => {
                match f.bars.last_mut() {
                    Some(last) if last.time == bar.time => *last = bar,
                    Some(last) if last.time > bar.time => return None,
                    _ => {
                        f.bars.push(bar);
                        let n = f.bars.len();
                        let tail = f.day_starts(&f.bars[n.saturating_sub(2)..]);
                        f.sessions.push(tail.last().copied().unwrap_or(true));
                    }
                }
                f.version += 1;
            }
            Event::Lot { min_qty, .. } => f.symbol.min_qty = min_qty,
            Event::Status { status, .. } => f.live = status == opentern_data::hub::Status::Live,
            _ => {}
        }
        None
    }

    /// The symbols followed with extended hours: whose prices the alerts
    /// need when the bars have none.
    pub fn extended_symbols(&self) -> Vec<Symbol> {
        let mut out: Vec<Symbol> = Vec::new();
        for f in self.feeds.values().filter(|f| f.ext) {
            if !out.iter().any(|s| s.id == f.symbol.id) {
                out.push(f.symbol.clone());
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// The price an alert watching extended hours goes by while its bars
    /// leave it out.
    pub fn price_beside(&self, a: &Alert, symbol: &str) -> Option<f64> {
        let f = self.feeds.get(&feed_key(a, symbol)).filter(|f| f.ext && a.on_price())?;
        let last = f.bars.last().map(|b| b.time);
        let now = jiff::Timestamp::now().as_millisecond();
        beside(self.extended.get(symbol).copied(), last, f.tf, now).map(|p| p.0)
    }

    /// The latest price of a symbol: the alert's own bars' (what it fired
    /// on; another interval's may be a price ahead or behind), else any's.
    pub fn price(&self, a: &Alert, symbol: &str) -> Option<f64> {
        let own = self.feeds.get(&feed_key(a, symbol)).filter(|f| f.live);
        own.and_then(|f| f.bars.last())
            .or_else(|| {
                self.feeds
                    .values()
                    .filter(|f| f.symbol.id == symbol && f.live)
                    .filter_map(|f| f.bars.last())
                    .max_by_key(|b| b.time)
            })
            .map(|b| b.close)
    }

    /// A study's error, if its alert's study couldn't be built (for any
    /// of its symbols).
    pub fn error(&self, id: i64) -> Option<&str> {
        self.runs
            .iter()
            .find(|((a, ..), r)| *a == id && r.error.is_some())
            .and_then(|(_, r)| r.error.as_deref())
    }

    /// What the alert sees now (on its own symbol).
    #[cfg(test)]
    pub fn probe(&mut self, a: &Alert, now: i64) -> Probe {
        let symbol = a.symbol.clone();
        self.probe_on(a, 0, &symbol, now)
    }

    /// What the alert's condition `k` sees now on `symbol` (one of a
    /// watchlist alert's).
    pub fn probe_on(&mut self, a: &Alert, k: usize, symbol: &str, now: i64) -> Probe {
        let Some(f) = self.feeds.get(&feed_key(a, symbol)).filter(|f| f.ready(a)) else {
            return Probe::Nothing;
        };
        let Some(last) = f.bars.last() else {
            return Probe::Nothing;
        };
        let (mut price, mut bucket) = (last.close, last.time);
        // (With an indicator among several, they all go by its bars.)
        if f.ext
            && a.on_price()
            && let Some(x) = beside(self.extended.get(symbol).copied(), Some(last.time), f.tf, now)
        {
            (price, bucket) = x;
        }
        let bucket = OnBar::of(&f.symbol, f.tf, bucket, f.ext);
        let condition = a.part(k);
        match condition {
            Condition::Price { value, .. } => Probe::Values(price, *value, bucket),
            Condition::Line { .. } => match condition.line_price(now) {
                Some(l) => Probe::Values(price, l, bucket),
                None => untrue(a, price, bucket),
            },
            Condition::Move { .. } => {
                let closes: Vec<f64> = f
                    .bars
                    .iter()
                    .rev()
                    .take(condition.move_bars() + 1)
                    .rev()
                    .map(|b| b.close)
                    .collect();
                match condition.move_from(&closes) {
                    Some((v, l)) => Probe::Values(v, l, bucket),
                    None => untrue(a, price, bucket),
                }
            }
            Condition::Plot { plot, value, .. } => {
                let (plot, value) = (*plot, *value);
                let Some(inst) = self.run(a, k, symbol) else {
                    return Probe::Nothing;
                };
                match inst.out.plots.get(plot).and_then(|p| p.last()) {
                    Some(v) => Probe::Values(*v, value.unwrap_or(price), bucket),
                    None => Probe::Nothing,
                }
            }
            Condition::Script { .. } => {
                let until = a.spec(k).and_then(|s| s.until);
                if until.is_some_and(|t| last.time >= t) {
                    return Probe::Nothing;
                }
                let Some(inst) = self.run(a, k, symbol) else {
                    return Probe::Nothing;
                };
                script_alerts(inst).map_or(Probe::Nothing, |list| Probe::Script(list, bucket))
            }
        }
    }

    /// What the alert's condition `k` sees now on `symbol`, with the bars
    /// that closed from `from` on.
    pub fn look(&mut self, a: &Alert, k: usize, symbol: &str, now: i64, from: Option<i64>) -> Look {
        let probe = self.probe_on(a, k, symbol, now);
        Look::with(probe, from, now, |span| self.closed(a, k, symbol, span))
    }

    fn closed(&self, a: &Alert, k: usize, symbol: &str, span: (i64, i64)) -> Vec<Closed> {
        let Some(f) = self.feeds.get(&feed_key(a, symbol)) else {
            return Vec::new();
        };
        let plot = match a.part(k) {
            Condition::Plot { plot, .. } => self
                .runs
                .get(&(a.id, symbol.to_string(), runs_as(a, k)))
                .and_then(|r| r.inst.as_ref()?.out.plots.get(*plot)),
            _ => None,
        };
        let end = |t| crate::strategy::bar_end(&f.symbol, f.tf, t, f.ext);
        a.part(k)
            .closed(span, &f.bars, &f.bars, plot.map(|p| p.as_slice()), end)
    }

    /// The study of the alert's condition `k`, built on first use and brought
    /// up to date with its feed.
    fn run(&mut self, a: &Alert, k: usize, symbol: &str) -> Option<&Instance> {
        let k = runs_as(a, k);
        let spec = a.spec(k)?;
        let fk = feed_key(a, symbol);
        let f = self.feeds.get(&fk)?;
        let key = format!("{fk}|{}|{}", spec.id, spec.inputs);
        let rk = (a.id, symbol.to_string(), k);
        let stale = self.runs.get(&rk).is_none_or(|r| r.key != key);
        if stale {
            let built = build(&self.scripts, &spec.id, &spec.inputs, &f.symbol, &self.store).map(|mut i| {
                i.set_about(about(f));
                i
            });
            let (inst, error) = match built {
                Ok(i) => (Some(i), None),
                Err(e) => {
                    crate::diag::crumb(format!("alert {}: {e}", a.id));
                    (None, Some(e))
                }
            };
            self.runs.insert(
                rk.clone(),
                Run {
                    key,
                    feed: fk.clone(),
                    inst,
                    version: 0,
                    resets: u64::MAX,
                    error,
                    job: None,
                },
            );
        }
        let r = self.runs.get_mut(&rk)?;
        let inst = r.inst.as_mut()?;
        let last_forming = !inst.runs_elsewhere() || crate::strategy::last_bar_forming(&f.symbol, f.tf, &f.bars, f.ext);
        // A whole-history run that's back: kept if the bars it ran on are
        // still there (then stepped over the ticks since, below).
        if let Some(job) = &r.job {
            match job.poll() {
                None => return None,
                Some(Ok(done)) if crate::chart::jobs::fits(&job.bars, &f.bars) => {
                    // Its forming bar mustn't run twice (`varip` counts runs).
                    let same = *job.bars == f.bars;
                    *inst = done;
                    r.job = None;
                    r.version = if same { f.version } else { 0 };
                }
                Some(Ok(_)) => {
                    r.job = None;
                    r.resets = u64::MAX;
                }
                Some(Err(why)) => {
                    r.job = None;
                    r.error = Some(why);
                    r.inst = None;
                    return None;
                }
            }
        }
        if r.version != f.version || inst.last_is_closed() == last_forming {
            if r.resets != f.resets {
                r.resets = f.resets;
                // The whole history, off the UI thread when it can.
                if crate::chart::jobs::by_default() && crate::chart::jobs::available() {
                    let work = crate::chart::jobs::Work {
                        meta: inst.meta,
                        inputs: inst.inputs.clone(),
                        factory: inst.factory(),
                        links: Default::default(),
                        // The watcher runs on the bars as they traded.
                        real: None,
                        daily: None,
                        about: about(f),
                        bars: std::sync::Arc::new(f.bars.clone()),
                        sessions: std::sync::Arc::new(f.sessions.clone()),
                        tf: f.tf,
                        last_forming,
                        // Alerts look at the newest bars: a cut-off first
                        // period stays out, as by default.
                        whole_history: false,
                        visible: None,
                    };
                    if let Some(job) = crate::chart::jobs::Job::start(a.id as u64, work) {
                        r.job = Some(job);
                        return None;
                    }
                }
                inst.recompute_with_last(&f.bars, &f.sessions, f.tf, last_forming);
            } else {
                inst.update_with_last(&f.bars, &f.sessions, f.tf, last_forming);
            }
            r.version = f.version;
        }
        // What it says before the bars its requests read are in isn't what
        // it will say (one that can't be loaded is `na` for good).
        let inst = r.inst.as_ref()?;
        let waits = crate::feeds::missing_feeds(inst).any(|k| {
            let s = self.series.get(&k);
            s.is_none_or(|s| !s.failed && (s.count == 0 || s.again))
        });
        (!waits).then_some(inst)
    }
}

/// The condition whose study `k` shares: the first one on the same study.
fn runs_as(a: &Alert, k: usize) -> usize {
    (0..k).find(|j| a.spec(*j) == a.spec(k)).unwrap_or(k)
}

/// What its study is told of the feed's bars.
fn about(f: &Feed) -> opentern_series::study::About {
    opentern_series::study::About {
        tick: Some((f.symbol.tick_size, f.symbol.precision())),
        extended: f.ext,
        ..Default::default()
    }
}

/// The Pine script an instance runs.
fn pine(inst: &Instance) -> Option<&PineStudy> {
    inst.latest_state()?.downcast_ref()
}

/// A built-in by id, or a script file (`pine:rsi.pine`) in `scripts`.
fn build(
    scripts: &std::path::Path,
    id: &str,
    inputs: &serde_json::Value,
    sym: &Symbol,
    feeds: &opentern_pine::Feeds,
) -> Result<Instance, String> {
    let inputs: Option<Inputs> = serde_json::from_value(inputs.clone()).ok();
    if let Some(meta) = opentern_series::builtins::by_id(id) {
        let inputs = inputs
            .map(|i| i.normalized(meta))
            .unwrap_or_else(|| meta.default_inputs());
        return Ok(Instance::new(meta, &inputs));
    }
    let file = id.split_once(':').map(|(_, f)| f).unwrap_or(id);
    let inputs = inputs.unwrap_or_default();
    crate::pine_host::instance_for_file(scripts, file, sym, &inputs, feeds)
}

/// Every alert a script raised so far, from any language.
pub fn script_alerts(inst: &Instance) -> Option<Vec<Raised>> {
    if let Some(p) = pine(inst) {
        let raised = p.alerts().iter().map(|a| Raised {
            time: a.time,
            at: a.at,
            closed: Some(a.closed),
            message: a.message.clone(),
            title: a.title.clone(),
        });
        return Some(raised.collect());
    }
    let p = inst.latest_state()?.downcast_ref::<opentern_script::ScriptStudy>()?;
    let raised = p.alerts().iter().map(|a| Raised {
        time: a.time,
        at: a.time,
        closed: None,
        message: a.message.clone(),
        title: String::new(),
    });
    Some(raised.collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentern_engine::alerts::{Op, StudySpec};

    fn bar(t: i64, c: f64) -> Bar {
        Bar {
            time: t,
            open: c,
            high: c,
            low: c,
            close: c,
            quote_volume: None,
            volume: 1.0,
        }
    }

    #[test]
    fn a_plot_alert_runs_its_study_off_chart() {
        let mut w = Watcher::new(std::env::temp_dir());
        let a = Alert {
            id: 7,
            symbol: "BINANCE:BTCUSDT".into(),
            tf: "1h".into(),
            condition: Condition::Plot {
                uid: 1,
                study: "SMA".into(),
                plot: 0,
                title: "SMA".into(),
                op: Op::Crossing,
                value: Some(0.0),
            },
            study_spec: Some(StudySpec {
                id: "sma".into(),
                inputs: serde_json::Value::Null,
                until: None,
            }),
            ..Alert::default()
        };
        let sent = std::cell::RefCell::new(Vec::new());
        w.sync(std::iter::once(&a), &|r| sent.borrow_mut().push(r));
        let session = match sent.borrow().first() {
            Some(Request::Open { chart, .. }) => *chart,
            _ => panic!("no session opened"),
        };
        assert!(matches!(w.probe(&a, 0), Probe::Nothing));
        let bars: Vec<Bar> = (0..40).map(|i| bar(i * 3_600_000, 100.0 + i as f64)).collect();
        assert!(
            w.apply(Event::Bars {
                chart: session,
                bars,
                complete: true
            })
            .is_none()
        );
        // The cache's bars come first: the alert waits for the fresh ones.
        assert!(matches!(w.probe(&a, 0), Probe::Nothing));
        live(&mut w, session);
        let Probe::Values(v, _, OnBar { time: t, .. }) = w.probe(&a, 0) else {
            panic!("no value")
        };
        // SMA 9 of 131..139 (the default length) is 135.
        assert!((v - 135.0).abs() < 1e-9, "{v}");
        assert_eq!(t, 39 * 3_600_000);
        // A tick moves it.
        w.apply(Event::Tick {
            chart: session,
            bar: bar(39 * 3_600_000, 148.0),
        });
        let Probe::Values(v, _, _) = w.probe(&a, 0) else {
            panic!("no value")
        };
        assert!((v - 136.0).abs() < 1e-9, "{v}");
        // Dropping the alert closes the session.
        w.sync(std::iter::empty(), &|r| sent.borrow_mut().push(r));
        assert!(matches!(sent.borrow().last(), Some(Request::Close { .. })));
    }

    /// A strategy's `alert()` calls go on with dates that end today, and are
    /// quiet once picked ones are over.
    #[test]
    fn a_strategys_alerts_end_with_its_dates() {
        let dir = std::env::temp_dir().join(format!("opentern-alert-dates-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("calls.pine"),
            "//@version=6\nstrategy(\"Calls\")\nalert(\"now\", alert.freq_all)\n",
        )
        .unwrap();
        const H: i64 = 3_600_000;
        for (until, heard) in [(None, true), (Some(40 * H), true), (Some(39 * H), false)] {
            let mut w = Watcher::new(dir.clone());
            let a = Alert {
                condition: Condition::Script {
                    uid: 1,
                    study: "Calls".into(),
                    title: None,
                },
                study_spec: Some(StudySpec {
                    id: "pine:calls.pine".into(),
                    inputs: serde_json::Value::Null,
                    until,
                }),
                ..sma_alert()
            };
            let session = opened(&mut w, &a);
            w.apply(Event::Bars {
                chart: session,
                bars: (0..40).map(|i| bar(i * H, 100.0)).collect(),
                complete: true,
            });
            live(&mut w, session);
            let probe = w.probe(&a, 0);
            assert_eq!(
                matches!(probe, Probe::Script(ref l, _) if !l.is_empty()),
                heard,
                "{until:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Only a second price of the same thing calls for a look in between.
    #[test]
    fn a_second_price_calls_for_a_look() {
        let tick = |chart| Event::Tick {
            chart,
            bar: bar(0, 1.0),
        };
        let quote = || Event::Quote {
            id: "TEST:X".into(),
            last: 1.0,
            prev: 1.0,
            traded: None,
        };
        let night = || Event::Extended {
            id: "TEST:X".into(),
            ext: None,
        };
        let mut p = Priced::default();
        assert!(!p.again(&tick(7)) && !p.again(&tick(8)) && !p.again(&quote()) && !p.again(&night()));
        assert!(p.again(&tick(7)));
        // Everything so far was looked at with it.
        assert!(!p.again(&tick(8)) && !p.again(&night()));
        assert!(p.again(&night()));
    }

    fn sma_alert() -> Alert {
        Alert {
            id: 8,
            symbol: "BINANCE:BTCUSDT".into(),
            tf: "1h".into(),
            condition: Condition::Plot {
                uid: 1,
                study: "SMA".into(),
                plot: 0,
                title: "SMA".into(),
                op: Op::Crossing,
                value: Some(0.0),
            },
            study_spec: Some(StudySpec {
                id: "sma".into(),
                inputs: serde_json::Value::Null,
                until: None,
            }),
            ..Alert::default()
        }
    }

    fn live(w: &mut Watcher, session: u64) {
        w.apply(Event::Status {
            chart: session,
            status: opentern_data::hub::Status::Live,
        });
    }

    fn opened(w: &mut Watcher, a: &Alert) -> u64 {
        let sent = std::cell::RefCell::new(Vec::new());
        w.sync(std::iter::once(a), &|r| sent.borrow_mut().push(r));
        match sent.borrow().first() {
            Some(Request::Open { chart, .. }) => *chart,
            _ => panic!("no session opened"),
        }
    }

    /// The day marks kept along with the ticks are the ones a pass over
    /// the whole history gives (they used to be found again every tick).
    #[test]
    fn sessions_follow_the_ticks() {
        let mut w = Watcher::new(std::env::temp_dir());
        let a = sma_alert();
        let session = opened(&mut w, &a);
        let bars: Vec<Bar> = (0..30).map(|i| bar(i * 3_600_000, 100.0)).collect();
        w.apply(Event::Bars {
            chart: session,
            bars,
            complete: true,
        });
        for i in 29..100 {
            w.apply(Event::Tick {
                chart: session,
                bar: bar(i * 3_600_000, 101.0),
            });
        }
        let f = w.feeds.values().next().unwrap();
        assert_eq!(f.bars.len(), 100);
        assert_eq!(f.sessions, f.day_starts(&f.bars));
        assert!(f.sessions.iter().filter(|s| **s).count() >= 4, "crossed days");
    }

    /// The study's whole-history run goes off the UI thread: the alert
    /// waits for it, then sees what it would have in place.
    #[test]
    fn a_plot_alert_waits_for_its_run_off_the_ui_thread() {
        crate::chart::jobs::IN_TESTS.with(|b| b.set(true));
        let mut w = Watcher::new(std::env::temp_dir());
        let a = sma_alert();
        let session = opened(&mut w, &a);
        let bars: Vec<Bar> = (0..40).map(|i| bar(i * 3_600_000, 100.0 + i as f64)).collect();
        w.apply(Event::Bars {
            chart: session,
            bars,
            complete: true,
        });
        live(&mut w, session);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let v = loop {
            match w.probe(&a, 0) {
                Probe::Values(v, _, _) => break v,
                _ => {
                    assert!(std::time::Instant::now() < deadline, "the run never came back");
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
        };
        crate::chart::jobs::IN_TESTS.with(|b| b.set(false));
        assert!((v - 135.0).abs() < 1e-9, "{v}");
        // A tick then steps it in place.
        w.apply(Event::Tick {
            chart: session,
            bar: bar(39 * 3_600_000, 148.0),
        });
        let Probe::Values(v, _, _) = w.probe(&a, 0) else {
            panic!("no value")
        };
        assert!((v - 136.0).abs() < 1e-9, "{v}");
    }

    /// A script's alert off the chart sees the other symbols it asks for:
    /// it used to see `na` there. It says nothing before they're in.
    #[test]
    fn a_script_alert_reads_other_symbols_and_older_weeks() {
        use std::cell::RefCell;
        let dir = std::env::temp_dir().join(format!("opentern-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("eth.pine"),
            "//@version=6\nindicator(\"E\")\ne = request.security(\"BINANCE:ETHUSDT\", timeframe.period, close)\nw = request.security(syminfo.tickerid, \"1W\", ta.sma(close, 20))\nplot(nz(e) + nz(w) * 1000)\nif barstate.isconfirmed\n    alert(\"now \" + str.tostring(e))\n",
        )
        .unwrap();
        let hour = 3_600_000;
        // Wednesday 3 January 2024, 100 hours.
        let t0 = 1_704_240_000_000;
        let bars = |c: f64| -> Vec<Bar> { (0..100).map(|i| bar(t0 + i * hour, c)).collect() };
        let mut w = Watcher::new(dir.clone());
        let mut a = sma_alert();
        a.study_spec = Some(StudySpec {
            id: "pine:eth.pine".into(),
            inputs: serde_json::Value::Null,
            until: None,
        });
        let session = opened(&mut w, &a);
        w.apply(Event::Bars {
            chart: session,
            bars: bars(5.0),
            complete: false,
        });
        live(&mut w, session);
        let sent = RefCell::new(Vec::new());
        let ask = |w: &mut Watcher| {
            sent.borrow_mut().clear();
            w.sync_series(&|t| Symbol::bare(t), &|r| {
                if let Request::Fetch { seq, symbol, tf, .. } = r {
                    sent.borrow_mut().push((seq, symbol.id, tf));
                }
            });
        };
        assert!(matches!(w.probe(&a, 0), Probe::Nothing), "nothing to go by yet");
        ask(&mut w);
        let mut asked = sent.borrow().clone();
        asked.sort_by_key(|x| x.1.clone());
        assert_eq!(asked.len(), 2);
        assert_eq!(
            (asked[0].1.as_str(), asked[1].1.as_str()),
            ("BINANCE:BTCUSDT", "BINANCE:ETHUSDT")
        );
        assert!(matches!(w.probe(&a, 0), Probe::Nothing), "they're on their way");
        // The weeks before, Mondays from 1 January 2024 back.
        let week = 7 * 24 * hour;
        let weeks = (0..60).rev().map(|i| bar(1_704_067_200_000 - i * week, 2.0)).collect();
        let answer = |w: &mut Watcher, k: usize, bars: Vec<Bar>| {
            let e = Event::Fetched {
                seq: asked[k].0,
                symbol: asked[k].1.clone(),
                tf: asked[k].2,
                result: Ok(bars),
            };
            assert!(w.apply(e).is_none(), "it's the watcher's");
        };
        answer(&mut w, 0, weeks);
        assert!(matches!(w.probe(&a, 0), Probe::Nothing), "one of them isn't in");
        answer(&mut w, 1, bars(7.0));
        let value = |w: &mut Watcher| match w.probe(&a, 0) {
            Probe::Values(v, _, _) => v,
            _ => panic!("no value"),
        };
        // Twenty finished weeks at 2. The last hour is long over, so its week
        // so far (at 5) doesn't count, as on every finished bar.
        let w20 = 2.0;
        assert!((value(&mut w) - (7.0 + w20 * 1000.0)).abs() < 1e-6);
        // Nothing more to ask, until a minute is over; then only for ETH.
        ask(&mut w);
        assert!(sent.borrow().is_empty());
        for s in w.series.values_mut() {
            s.asked -= crate::feeds::REFRESH * 2;
        }
        ask(&mut w);
        assert_eq!(sent.borrow().len(), 1);
        let mut eth = bars(7.0);
        eth[99].close = 8.0;
        answer(&mut w, 1, eth);
        assert!((value(&mut w) - (8.0 + w20 * 1000.0)).abs() < 1e-6);
        // One that can't be loaded is `na` for good: the alert goes on.
        w.sync(std::iter::empty(), &|_| {});
        assert!(w.runs.is_empty());
        ask(&mut w);
        assert!(w.series.is_empty(), "nobody reads them now");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
