//! Runs a compiled script bar by bar. Every series variable lives in a
//! frame slot; slots that are read with `[n]` keep a ring of past values,
//! pushed once at the end of each bar in which the slot was set (so a
//! function's locals only grow history on bars where it was called, as in
//! Pine). The whole state is `Clone`, which is how the forming bar is
//! computed and rolled back.

use crate::compile::{Bin, Block, Conv, E, Field, Func, Layout, MethodCand, Program, S, This};
use crate::heap::{Drawings, Heap, Obj};

/// `chart.point` is a built-in object type with these fields.
pub(crate) const CHART_POINT: u16 = u16::MAX - 1;
pub(crate) const CHART_POINT_FIELDS: [&str; 3] = ["index", "time", "price"];
use crate::natives::{self, NatDef, Ta};
use crate::value::{self, V};
use crate::{Cut, Env, Error, Want};
use opentern_core::bartime::local_day_in;
use opentern_core::bartime::{DAY, date_of, days_to, midnight, session_on};
pub(crate) use opentern_core::bartime::{bar_closes, bar_opens, day_of, local_day, market_of};
use opentern_core::calendar::Market;
use opentern_core::{Bar, Timeframe, Unit};
use opentern_engine::{Broker, Props};
use opentern_series::study::{Ctx, Inputs, Out, Study};
use std::collections::VecDeque;
use std::sync::Arc;

/// The most loop iterations allowed on one bar.
const MAX_OPS: u64 = 5_000_000;
/// Bound chains of orders that cause further intrabar recalculations.
const MAX_FILL_EXECUTIONS: usize = 10_000;
/// A colour that draws nothing (alpha 0; never 0, which means "palette").
pub(crate) const INVISIBLE: u32 = 0xFFFF_FF00;

/// What an `input.source` reads: a field of the bar, or another indicator's
/// plot on the chart (the input is linked; see `opentern_series::study::link_key`).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Src {
    Field(Field),
    /// Linked: the values come with each bar (`Ctx::links`), by input id.
    Link(&'static str),
}

#[derive(Clone, Debug)]
pub(crate) struct Ring<T> {
    buf: VecDeque<T>,
    cap: usize,
}

impl<T: Clone> Ring<T> {
    pub fn new(cap: usize) -> Ring<T> {
        Ring {
            buf: VecDeque::new(),
            cap: cap.max(1),
        }
    }

    pub fn push(&mut self, x: T) {
        if self.buf.len() == self.cap {
            self.buf.pop_front();
        }
        self.buf.push_back(x);
    }

    /// `k` = 0 is the newest.
    pub fn get(&self, k: usize) -> Option<&T> {
        let n = self.buf.len();
        (k < n).then(|| &self.buf[n - 1 - k])
    }

    pub fn get_mut(&mut self, k: usize) -> Option<&mut T> {
        let n = self.buf.len();
        (k < n).then(|| &mut self.buf[n - 1 - k])
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.buf.iter()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Frame {
    pub v: Vec<V>,
    pub hist: Vec<Option<Ring<V>>>,
    /// The bar number each slot was last set on.
    pub touched: Vec<u32>,
    pub inited: Vec<bool>,
    pub st: Vec<Option<Ta>>,
    pub calls: Vec<Option<Box<Frame>>>,
    pub secs: Vec<crate::natives::Contexts>,
}

impl Frame {
    pub fn new(l: &Layout) -> Frame {
        Frame {
            v: vec![V::Na; l.slots],
            hist: l.hist.iter().map(|&h| (h > 0).then(|| Ring::new(h))).collect(),
            touched: vec![0; l.slots],
            inited: vec![false; l.slots],
            st: vec![None; l.states],
            calls: vec![None; l.calls.len()],
            secs: vec![Default::default(); l.secs],
        }
    }

    fn hist(&self, slot: u16, k: usize) -> V {
        if k == 0 {
            return self.v[slot as usize].clone();
        }
        match &self.hist[slot as usize] {
            Some(r) => r.get(k - 1).cloned().unwrap_or(V::Na),
            None => V::Na,
        }
    }

    /// Takes over the `varip` values another run of the same bar left.
    /// (Objects stay with the run that made them.)
    fn carry(&mut self, from: &Frame, l: &Layout, funcs: &[Func]) {
        for &s in &l.varips {
            let s = s as usize;
            if from.inited[s] && !matches!(from.v[s], V::Ref(_) | V::Tuple(_)) {
                self.v[s] = from.v[s].clone();
                self.inited[s] = true;
            }
        }
        for (k, c) in from.calls.iter().enumerate() {
            let Some(c) = c else { continue };
            let l = &funcs[l.calls[k] as usize].layout;
            if l.varips.is_empty() && l.calls.is_empty() {
                continue;
            }
            self.calls[k]
                .get_or_insert_with(|| Box::new(Frame::new(l)))
                .carry(c, l, funcs);
        }
    }

    /// Pushes this bar's values into the histories (recursively for the
    /// call sites that ran).
    pub fn commit(&mut self, l: &Layout, funcs: &[Func], bar: u32) {
        for (i, h) in self.hist.iter_mut().enumerate() {
            if let Some(r) = h
                && self.touched[i] == bar
            {
                r.push(self.v[i].clone());
            }
        }
        for (k, c) in self.calls.iter_mut().enumerate() {
            if let Some(c) = c {
                c.commit(&funcs[l.calls[k] as usize].layout, funcs, bar);
            }
        }
    }

    /// A copy without the histories, which change only when a bar is
    /// committed, so a recalculation can take them back from the frame.
    fn snapshot(&self) -> Frame {
        Frame {
            v: self.v.clone(),
            hist: Vec::new(),
            touched: self.touched.clone(),
            inited: self.inited.clone(),
            st: self.st.clone(),
            calls: self
                .calls
                .iter()
                .map(|c| c.as_ref().map(|c| Box::new(c.snapshot())))
                .collect(),
            secs: self.secs.clone(),
        }
    }

    /// Moves the histories of `from`, the same frame later in the bar, into
    /// a [`Frame::snapshot`].
    fn take_hist(&mut self, from: &mut Frame, l: &Layout, funcs: &[Func]) {
        self.hist = std::mem::take(&mut from.hist);
        for (site, c) in self.calls.iter_mut().enumerate() {
            if let Some(c) = c {
                let layout = &funcs[l.calls[site] as usize].layout;
                match from.calls.get_mut(site).and_then(|f| f.as_deref_mut()) {
                    Some(f) => c.take_hist(f, layout, funcs),
                    // A frame never goes away during a bar; if one did, its
                    // histories had nothing committed.
                    None => c.take_hist(&mut Frame::new(layout), layout, funcs),
                }
            }
        }
    }

    fn retain_varip(&mut self, previous: &Frame, l: &Layout, funcs: &[Func], roots: &mut Vec<u32>) {
        for &slot in &l.varips {
            let i = slot as usize;
            self.v[i] = previous.v[i].clone();
            self.inited[i] = previous.inited[i];
            // Set on an execution that was rolled back, it still goes into
            // the history (TradingView, conditional_state oracle).
            self.touched[i] = previous.touched[i];
            if let V::Ref(id) = self.v[i] {
                roots.push(id);
            }
        }
        for (site, prior) in previous.calls.iter().enumerate() {
            if let Some(prior) = prior {
                let layout = &funcs[l.calls[site] as usize].layout;
                self.calls[site]
                    .get_or_insert_with(|| Box::new(Frame::new(layout)))
                    .retain_varip(prior, layout, funcs, roots);
            }
        }
    }

    pub fn refs(&self, out: &mut Vec<u32>) {
        self.v.iter().for_each(|v| v.refs(out));
        for r in self.hist.iter().flatten() {
            r.iter().for_each(|v| v.refs(out));
        }
        for c in self.calls.iter().flatten() {
            c.refs(out);
        }
        for s in &self.secs {
            s.refs(out);
        }
        for t in self.st.iter().flatten() {
            t.refs(out);
        }
    }
}

/// This bar's outputs.
#[derive(Clone, Debug, Default)]
pub(crate) struct OutBuf {
    pub vals: Vec<f64>,
    pub cols: Vec<u8>,
    pub raw: Vec<u32>,
    pub auxiliary: Vec<[u32; 2]>,
    pub fill_cols: Vec<u8>,
    pub fill_raw: Vec<u32>,
}

impl OutBuf {
    fn reset(&mut self) {
        self.vals.fill(f64::NAN);
        self.cols.fill(0);
        self.raw.fill(0);
        self.auxiliary.fill([0; 2]);
        self.fill_cols.fill(0);
        self.fill_raw.fill(0);
    }
}

fn auxiliary_color(value: &V) -> u32 {
    value.color().filter(|color| *color != 0).unwrap_or(INVISIBLE)
}

/// An `alert()` call or a triggered `alertcondition`.
#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    pub bar: usize,
    pub time: i64,
    /// The chart's bar it was raised on: later than `time` for a script on a
    /// longer timeframe of its own.
    pub at: i64,
    /// Its bar had closed.
    pub closed: bool,
    pub message: String,
    /// The `alertcondition` title, empty for `alert()`.
    pub title: String,
    /// "all", "once_per_bar", "once_per_bar_close".
    pub freq: String,
}

/// Where the bar being run stands in its own series, when that isn't the
/// chart's: a request's, or that of a script on a timeframe of its own.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    /// The stamp of the series' newest bar.
    pub end: i64,
    /// How many bars it has, when a feed says so.
    pub total: Option<usize>,
    /// The chart's bars still to come after this one.
    pub left: usize,
    pub realtime: bool,
}

/// How a bar of such a series is run.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Phase {
    pub forming: bool,
    pub realtime: bool,
    pub left: usize,
}

impl Phase {
    /// A bar from before the chart's first.
    pub const PAST: Phase = Phase {
        forming: false,
        realtime: false,
        left: usize::MAX / 2,
    };
}

/// Everything a running script holds besides its frames.
#[derive(Clone, Debug)]
pub(crate) struct G {
    pub env: Arc<Env>,
    pub tz: jiff::tz::TimeZone,
    pub version: u8,
    pub bars: Ring<Bar>,
    pub index: usize,
    pub bar_no: u32,
    pub count: usize,
    /// Bars when the script started (see `Ctx::loaded`).
    pub loaded: usize,
    /// The chart's bars start at the symbol's first (`Ctx::whole_history`).
    pub whole_history: bool,
    /// The first bar's time, and the bars in view (`Ctx::visible`).
    pub first_time: i64,
    pub visible: Option<(i64, i64)>,
    /// The chart's type (`chart.is_*`).
    pub kind: opentern_series::study::ChartKind,
    /// How the chart's bars differ from the ones a feed has (`Ctx::about`).
    pub adjusted: Option<u64>,
    pub extended: bool,
    pub replay: bool,
    /// A replay's moment (`About::now`).
    pub now: Option<i64>,
    pub forming: bool,
    pub new_session: bool,
    pub tf: Timeframe,
    pub broker: Option<Broker>,
    pub heap: Heap,
    pub out: OutBuf,
    pub line: u32,
    pub ops: u64,
    pub logs: Vec<String>,
    pub alerts: Vec<Alert>,
    /// This bar's `alertcondition`s, before their text is written.
    pub pending_alerts: Vec<(usize, Alert)>,
    pub ntypes: usize,
    /// The chart's last bar (`last_bar_time`).
    pub last_time: i64,
    /// The chart's interval (`tf` is a request's own while one runs).
    pub main_tf: Timeframe,
    /// The finished bars before this one, kept when the script makes
    /// requests.
    pub all: Arc<Vec<Bar>>,
    /// The same as they traded, on a Heikin Ashi chart.
    pub all_real: Arc<Vec<Bar>>,
    pub keep_all: bool,
    /// Inside a request: nothing is drawn, ordered, logged or alerted.
    pub quiet: bool,
    /// Other indicators' plots the linked `input.source`s read, and the
    /// chart bar they're read at (from the `Ctx` of the bar being run).
    pub links: opentern_series::study::Links,
    pub link_at: usize,
    /// The chart bar's time, and where the bar being run stands when it
    /// isn't that one.
    pub chart_time: i64,
    pub place: Option<Place>,
    /// The bar being run as it traded, when the chart shows it changed
    /// (Heikin Ashi; `Ctx::real`).
    pub real: Option<Bar>,
    /// How many requests are running inside each other (a request whose
    /// prelude or post calls a function holding another one nests them).
    pub sec_nest: usize,
    /// The feeds (symbol as written, timeframe) the requests actually read:
    /// a feed's refresh only has to step the charts that read it.
    pub feeds_read: Vec<Want>,
    /// The local day of the newest bar, and the day's first bar's time.
    pub day: (i64, i64),
    /// Series `request.security` asked for that aren't loaded yet.
    pub wanted: Vec<Want>,
    /// Longer bars of the chart's own symbol whose history before the
    /// chart's first bar a request can use ([`PineStudy::older`]).
    pub older: Vec<Want>,
    /// The footprints `request.footprint` asked for, and why the last one
    /// had nothing (None: only this bar has none).
    pub prints: Vec<crate::PrintWant>,
    pub no_print: Option<crate::NoPrints>,
    /// The chart symbol's market (for when daily bars really close).
    pub market: Market,
    /// Intraday bars counted from 17:00 New York sharp, as the chart's own
    /// are (`opentern_core::bartime::forex_grid`): a currency pair.
    pub forex_grid: bool,
    /// How many loops the code running is inside: a call there can run
    /// more than once on a bar.
    pub loops: u32,
}

impl G {
    pub fn new(env: Arc<Env>, version: u8, bar_hist: usize) -> G {
        let tz = jiff::tz::TimeZone::get(&env.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
        let market = market_of(&env.tickerid, &env.kind);
        let forex_grid = forex_grid(market, env.prefix(), &env.kind);
        G {
            env,
            tz,
            version,
            bars: Ring::new(bar_hist),
            index: 0,
            bar_no: 0,
            count: 0,
            loaded: 0,
            whole_history: false,
            first_time: 0,
            visible: None,
            kind: Default::default(),
            forming: false,
            new_session: false,
            tf: Timeframe::new(1, Unit::Day),
            broker: None,
            heap: Heap::default(),
            out: OutBuf::default(),
            line: 0,
            ops: 0,
            logs: Vec::new(),
            alerts: Vec::new(),
            pending_alerts: Vec::new(),
            ntypes: 0,
            last_time: 0,
            main_tf: Timeframe::new(1, Unit::Day),
            all: Arc::default(),
            all_real: Arc::default(),
            keep_all: false,
            quiet: false,
            links: Vec::new(),
            link_at: 0,
            chart_time: 0,
            place: None,
            real: None,
            sec_nest: 0,
            feeds_read: Vec::new(),
            older: Vec::new(),
            adjusted: None,
            extended: false,
            replay: false,
            now: None,
            day: (i64::MIN, 0),
            wanted: Vec::new(),
            prints: Vec::new(),
            no_print: None,
            market,
            forex_grid,
            loops: 0,
        }
    }

    /// For folding constants at compile time.
    pub fn scratch(env: Arc<Env>, version: u8) -> G {
        G::new(env, version, 1)
    }

    pub fn bar(&self) -> Bar {
        self.bars.get(0).copied().unwrap_or(Bar {
            time: 0,
            open: f64::NAN,
            high: f64::NAN,
            low: f64::NAN,
            close: f64::NAN,
            quote_volume: None,
            volume: f64::NAN,
        })
    }

    pub fn log(&mut self, s: String) {
        if self.logs.len() >= 500 {
            self.logs.remove(0);
        }
        self.logs.push(s);
    }

    /// The bar magnifier (`use_bar_magnifier`): the prices historical bar
    /// `b` went through, from the chart symbol's lower-timeframe bars inside
    /// it ([`opentern_engine::magnifier_tf`], TradingView's table). The feed
    /// is asked for like `request.security`'s; until it's in, and for a bar
    /// it doesn't cover end to end, None: the usual open → high/low → close.
    fn magnified(&mut self, b: &Bar, higher: bool) -> Option<Vec<f64>> {
        let br = self.broker.as_ref()?;
        // History only; a script on a timeframe of its own runs on its own
        // bars; a Heikin Ashi chart's fills are on its own bars.
        if !br.props.magnifier || self.forming || higher || (self.real.is_some() && !br.props.standard_ohlc) {
            return None;
        }
        let tf = opentern_engine::magnifier_tf(self.main_tf)?;
        let feed = self.feed(Want::plain(&self.env.tickerid, tf))?;
        let (from, to) = (self.open_time(b.time), self.close_time(b.time));
        let covered = feed.first()?.time <= from && feed.last()?.time + tf.millis()? >= to;
        let a = feed.partition_point(|x| x.time < from);
        let z = feed.partition_point(|x| x.time < to);
        (covered && z > a).then(|| Broker::intrabar_path(&feed[a..z]))
    }

    /// How the chart's own symbol's `tf` bars are made to match the chart's.
    pub fn own_cut(&self, tf: Timeframe) -> Cut {
        Cut {
            adjusted: self.adjusted,
            // (A day's bar is its regular hours either way.)
            extended: self.extended && tf.is_intraday(),
        }
    }

    /// A feed the script can't do without: noted as read, or asked for.
    pub fn feed(&mut self, want: Want) -> Option<Arc<Vec<Bar>>> {
        let feed = self.env.feeds.read().ok().and_then(|m| m.get(&want.key()).cloned());
        let list = match &feed {
            Some(_) => &mut self.feeds_read,
            None => &mut self.wanted,
        };
        if !list.contains(&want) {
            list.push(want);
        }
        feed
    }

    /// Whether the bars being run on are a chart's bricks (Renko and the
    /// like): longer bars can't be made of those, only of the real prices.
    pub fn on_bricks(&self) -> bool {
        use opentern_series::study::ChartKind;
        !matches!(self.kind, ChartKind::Standard | ChartKind::HeikinAshi)
    }

    /// When the bar stamped `t` really opens. Daily and longer bars are
    /// stamped at 00:00 UTC of their local date; a script sees their
    /// session's open, as on TradingView.
    pub fn open_time(&self, t: i64) -> i64 {
        bar_opens(self.tf, t, &self.tz, self.market)
    }

    /// When the bar stamped `t` really closes.
    pub fn close_time(&self, t: i64) -> i64 {
        bar_closes(self.tf, t, &self.tz, self.market, self.extended)
    }

    /// Whether the `tf` period stamped `key`, built from chart bars, is
    /// whole when the chart's first bar is the one stamped `t`: the chart
    /// opens no later than the period's first session (a stock's month
    /// from Monday the 3rd after a weekend is whole), or its history starts
    /// there anyway (a listing's first month is rightly short). Otherwise
    /// the period would be built from its last days only (a wrong open,
    /// high, low and volume), so it's left out.
    pub fn starts_whole(&self, tf: Timeframe, key: i64, t: i64) -> bool {
        self.whole_history || self.open_time(t) <= bar_opens(tf, key, &self.tz, self.market)
    }

    /// The symbol's own `tf` bars from before the chart's first bar, for what
    /// is built from the chart's bars and would start with it: the finished
    /// ones, and the one the chart starts inside, if it does. The feed is
    /// asked for (`older`), not waited for. `real`: it's made of a Heikin Ashi
    /// chart's bars as they traded. None when the chart's bars are of
    /// another kind than the feed's, or the periods don't line up.
    pub fn before(&mut self, tf: Timeframe, first: i64, real: bool) -> Option<(Arc<Vec<Bar>>, usize, Option<Bar>)> {
        if self.whole_history
            || (!real && self.kind != opentern_series::study::ChartKind::Standard)
            || crate::natives::security::approx_ms(tf) <= crate::natives::security::approx_ms(self.tf)
        {
            return None;
        }
        let own = Want {
            symbol: self.env.tickerid.clone(),
            tf,
            cut: self.own_cut(tf),
        };
        let key = own.key();
        if !self.older.contains(&own) {
            self.older.push(own);
        }
        let feed = self.env.feeds.read().ok().and_then(|m| m.get(&key).cloned())?;
        let start = self.bucket(tf, first);
        let at = feed.partition_point(|b| b.time < start);
        let cut = feed.get(at).copied().filter(|b| b.time == start)?;
        let cut = (!self.starts_whole(tf, start, first)).then_some(cut);
        Some((feed, at, cut))
    }

    /// Whether the bar being run is one that came live, so what a feed says
    /// of its period so far was known by then.
    pub fn live(&self) -> bool {
        !self.replay && self.link_at + 1 >= self.loaded
    }

    /// How the bar `behind` chart bars ago is run now.
    pub fn phase(&self, behind: usize) -> Phase {
        Phase {
            forming: self.forming && behind == 0,
            realtime: self.link_at + 1 >= self.loaded + behind,
            left: self.count.saturating_sub(self.link_at + 1) + behind,
        }
    }

    /// The stamp of the newest bar of the series being run on.
    pub fn newest(&self) -> i64 {
        self.place.map_or(self.last_time, |p| p.end)
    }

    /// `barstate.islast`.
    pub fn is_last(&self) -> bool {
        match self.place {
            None => self.forming || self.index + 1 == self.count,
            Some(p) => self.bar().time >= p.end,
        }
    }

    /// `barstate.isrealtime`: the bar came in while the script was running.
    pub fn is_realtime(&self) -> bool {
        match self.place {
            None => self.forming || self.index + 1 >= self.loaded,
            Some(p) => p.realtime,
        }
    }

    /// `barstate.islastconfirmedhistory`.
    pub fn is_last_history(&self) -> bool {
        !self.is_realtime()
            && match self.place {
                None => self.index + 2 == self.loaded,
                // The newest one on a closed market, the one before it on an
                // open one.
                Some(_) if self.is_last() => true,
                Some(_) => self.count >= self.loaded && self.index + 2 == self.bars_here(),
            }
    }

    /// How many bars the series being run on has (`last_bar_index` + 1).
    /// For one made of the chart's bars that's only known at its end; before
    /// it, it's what the chart's bars still to come make.
    pub fn bars_here(&self) -> usize {
        use crate::natives::security::approx_ms;
        let Some(p) = self.place else { return self.count };
        if self.is_last() {
            return self.index + 1;
        }
        let left = || {
            let ms = approx_ms(self.tf).max(1);
            if self.tf.is_intraday() {
                (p.left as u64)
                    .saturating_mul(approx_ms(self.main_tf) as u64)
                    .div_ceil(ms as u64) as usize
            } else {
                let n = (p.end - self.bar().time) as f64 / ms as f64;
                let weekends = self.tf.unit == Unit::Day && self.market != Market::Crypto;
                (if weekends { n * 5.0 / 7.0 } else { n }).round() as usize
            }
        };
        let n = p.total.unwrap_or_else(|| self.index + 1 + left());
        n.max(self.index + 2)
    }

    /// The newest bar's open time.
    pub fn now(&self) -> i64 {
        self.open_time(self.bar().time)
    }

    /// Which `tf` bar the bar stamped `t` is part of: the stamp that bar
    /// has. Intraday bars are counted from the day's first (a session's
    /// open, or midnight), as the chart's own are.
    pub fn bucket(&self, tf: Timeframe, t: i64) -> i64 {
        if !tf.is_intraday() {
            return calendar_bucket(day_key(self.market, self.tf, t, &self.tz), tf, self.market);
        }
        if !self.tf.is_intraday() {
            return self.open_time(t);
        }
        let ms = tf.millis().unwrap_or(60_000).max(1);
        let anchor = self.anchor(self.day_key(t));
        anchor + (t - anchor).div_euclid(ms) * ms
    }

    /// Whether an intraday bar is in regular trading hours (always, for
    /// markets without set ones).
    pub fn in_hours(&self, t: i64) -> bool {
        match session_on(self.market, local_day_in(self.market, t)) {
            Some((open, close)) => {
                // A bar that's under way at the open counts.
                t < close && t + self.tf.millis().unwrap_or(0) > open
            }
            None => true,
        }
    }

    /// The day an intraday bar at `t` counts its higher intervals in: its
    /// local date, or for forex and the futures filed with it, the trading
    /// day from 17:00 New York (as the chart's own bars, `resample`).
    pub fn day_key(&self, t: i64) -> i64 {
        day_key(self.market, self.tf, t, &self.tz)
    }

    /// A chart bar at `t`: a new day starts with it, unless it's in the
    /// one under way. The chart's first bar may be inside one: with EXT on,
    /// that day began before the open.
    fn enter_day(&mut self, t: i64) {
        let day = self.day_key(t);
        if day != self.day.0 {
            let cut = self.day.0 == i64::MIN && self.extended && self.market == Market::Us;
            let from = if cut {
                opentern_core::calendar::us_counted_from(t, true)
            } else {
                t
            };
            self.day = (day, from);
        }
    }

    /// Where a local day's intraday bars are counted from.
    fn anchor(&self, day: i64) -> i64 {
        let first = (self.day.0 == day).then_some(self.day.1);
        if self.market.opens_evening() {
            let open = opentern_core::bartime::forex_day_open(day);
            return if self.forex_grid { open } else { first.unwrap_or(open) };
        }
        let open = session_on(self.market, day).map(|(o, _)| o);
        // Counted from 20:00 or 4:00, as the chart's own (`resample::Day::Us`).
        let first = first.map(|f| match self.market {
            Market::Us => opentern_core::calendar::us_counted_from(f, false),
            _ => f,
        });
        match (open, first) {
            (Some(o), Some(f)) => o.min(f),
            (Some(o), None) => o,
            _ => midnight(day, &self.tz),
        }
    }
}

/// The trading day a bar is in, for any context (`request.security`'s own):
/// what its higher intervals and its sessions are counted in
/// (`bartime::trading_day`).
pub(crate) fn day_key(market: Market, tf: Timeframe, t: i64, tz: &jiff::tz::TimeZone) -> i64 {
    match tf.is_intraday() {
        true => opentern_core::bartime::trading_day(market, t, tz),
        false => day_of(tf, t, tz),
    }
}

/// Whether a symbol's intraday bars sit on the 17:00 New York grid
/// (`opentern_core::bartime::forex_grid`).
pub(crate) fn forex_grid(market: Market, prefix: &str, kind: &str) -> bool {
    market == Market::Forex
        && opentern_core::bartime::forex_grid(
            prefix,
            if kind == "forex" {
                opentern_core::AssetKind::Forex
            } else {
                opentern_core::AssetKind::Stock
            },
        )
}

/// The stamp of the daily-or-longer bar a local date falls in (as the
/// chart's own are grouped; see `opentern_data::resample`).
pub(crate) fn calendar_bucket(day: i64, tf: Timeframe, market: Market) -> i64 {
    let n = tf.count.max(1) as i64;
    match tf.unit {
        Unit::Week => {
            // 1970-01-01 was a Thursday; weeks start on Monday.
            let monday = day - (day + 3).rem_euclid(7);
            let week = (monday + 3).div_euclid(7);
            (week.div_euclid(n) * n * 7 - 3) * DAY
        }
        Unit::Month => {
            let d = date_of(day);
            let m = (d.year() as i64 * 12 + d.month() as i64 - 1).div_euclid(n) * n;
            let first = jiff::civil::date(m.div_euclid(12) as i16, (m.rem_euclid(12) + 1) as i8, 1);
            days_to(first) * DAY
        }
        // Several days hold that many sessions (weekdays), but for crypto.
        _ if n > 1 && market != Market::Crypto => opentern_core::bartime::weekdays_of(day, n).0 * DAY,
        _ => day.div_euclid(n) * n * DAY,
    }
}

pub(crate) fn field(b: &Bar, f: Field, index: i64, g: &G) -> V {
    if b.time == 0 && b.open.is_nan() {
        return V::Na;
    }
    match f {
        Field::Open => V::Float(b.open),
        Field::High => V::Float(b.high),
        Field::Low => V::Float(b.low),
        Field::Close => V::Float(b.close),
        Field::Volume => V::Float(b.volume),
        Field::Hl2 => V::Float((b.high + b.low) / 2.0),
        Field::Hlc3 => V::Float((b.high + b.low + b.close) / 3.0),
        Field::Ohlc4 => V::Float((b.open + b.high + b.low + b.close) / 4.0),
        Field::Hlcc4 => V::Float((b.high + b.low + b.close + b.close) / 4.0),
        Field::Time => V::Int(g.open_time(b.time)),
        Field::TimeClose => V::Int(g.close_time(b.time)),
        Field::BarIndex => V::Int(index),
    }
}

pub(crate) fn parse_hex(s: &str) -> Option<u32> {
    let h = s.trim().trim_start_matches('#');
    match h.len() {
        6 => u32::from_str_radix(h, 16).ok().map(value::opaque),
        8 => u32::from_str_radix(h, 16).ok(),
        _ => None,
    }
}

pub(crate) fn neg(v: &V) -> V {
    match v {
        V::Int(i) => V::Int(i.wrapping_neg()),
        V::Float(f) => V::Float(-f),
        _ => V::Na,
    }
}

pub(crate) fn binary(op: Bin, a: &V, b: &V) -> V {
    if let (V::Display(a), V::Display(b)) = (a, b) {
        return match op {
            Bin::Add => V::Display(a.union(*b)),
            Bin::Sub => V::Display(a.without(*b)),
            Bin::Eq => V::Bool(a == b),
            Bin::Ne => V::Bool(a != b),
            _ => V::Na,
        };
    }
    match op {
        Bin::Eq => V::Bool(a.equals(b)),
        // IEEE semantics, as Pine's runtime: `na != x` is true.
        Bin::Ne => V::Bool(match (a, b) {
            (V::Na, _) | (_, V::Na) => true,
            _ => !a.equals(b),
        }),
        Bin::Lt | Bin::Le | Bin::Gt | Bin::Ge => {
            if let (V::Str(x), V::Str(y)) = (a, b) {
                let o = x.cmp(y);
                return V::Bool(match op {
                    Bin::Lt => o.is_lt(),
                    Bin::Le => o.is_le(),
                    Bin::Gt => o.is_gt(),
                    _ => o.is_ge(),
                });
            }
            if let (V::Int(x), V::Int(y)) = (a, b) {
                return V::Bool(match op {
                    Bin::Lt => x < y,
                    Bin::Le => x <= y,
                    Bin::Gt => x > y,
                    _ => x >= y,
                });
            }
            let (x, y) = (a.f(), b.f());
            V::Bool(match op {
                Bin::Lt => x < y,
                Bin::Le => x <= y,
                Bin::Gt => x > y,
                _ => x >= y,
            })
        }
        Bin::Add if matches!(a, V::Str(_)) || matches!(b, V::Str(_)) => {
            // na adds nothing, as on TradingView: `"5.22" + (pct ? " %" : na)`
            // is "5.22" (tables often build their cells so).
            let s = |v: &V| match v {
                V::Str(s) => s.to_string(),
                V::Na => String::new(),
                other => value::fmt_num(other.f()),
            };
            V::str(s(a) + &s(b))
        }
        _ => {
            if a.is_na() || b.is_na() {
                return V::Na;
            }
            if let (V::Int(x), V::Int(y)) = (a, b) {
                return match op {
                    Bin::Add => V::Int(x.wrapping_add(*y)),
                    Bin::Sub => V::Int(x.wrapping_sub(*y)),
                    Bin::Mul => V::Int(x.wrapping_mul(*y)),
                    Bin::Div => {
                        if *y == 0 {
                            V::Na
                        } else {
                            V::Float(*x as f64 / *y as f64)
                        }
                    }
                    Bin::Mod => {
                        if *y == 0 {
                            V::Na
                        } else {
                            V::Int(x.wrapping_rem(*y))
                        }
                    }
                    _ => V::Na,
                };
            }
            let (x, y) = (a.f(), b.f());
            V::Float(match op {
                Bin::Add => x + y,
                Bin::Sub => x - y,
                Bin::Mul => x * y,
                Bin::Div => {
                    if y == 0.0 {
                        f64::NAN
                    } else {
                        x / y
                    }
                }
                Bin::Mod => {
                    if y == 0.0 {
                        f64::NAN
                    } else {
                        x % y
                    }
                }
                _ => f64::NAN,
            })
        }
    }
}

/// Why evaluation stopped early.
#[derive(Debug)]
pub(crate) enum Stop {
    Err(String),
    Break,
    Continue,
}

impl From<String> for Stop {
    fn from(s: String) -> Stop {
        Stop::Err(s)
    }
}

type R<T> = Result<T, Stop>;

/// Call arguments, without a heap allocation for the usual few.
pub(crate) type Args = smallvec::SmallVec<[V; 6]>;

/// One step's evaluator.
pub(crate) struct X<'a> {
    pub p: &'a Program,
    pub inputs: &'a [V],
    pub srcs: &'a [Src],
    pub g: &'a mut G,
}

/// Text that doubles in a loop would outgrow memory.
fn sized(v: V) -> R<V> {
    match &v {
        V::Str(s) if s.len() > 1_000_000 => Err(Stop::Err("This text is over a million characters long.".into())),
        _ => Ok(v),
    }
}

/// A history offset; a `na` one reads `na`.
fn index_of(v: &V) -> R<Option<usize>> {
    match v.i() {
        Some(k) if k >= 0 => Ok(Some(k as usize)),
        Some(_) => Err(Stop::Err("History offsets can't be negative.".into())),
        None => Ok(None),
    }
}

impl X<'_> {
    pub fn eval(&mut self, e: &E, f: &mut Frame, root: Option<&Frame>) -> R<V> {
        Ok(match e {
            E::K(v) => v.clone(),
            E::L(s) => f.v[*s as usize].clone(),
            E::G(s) => root.map(|r| r.v[*s as usize].clone()).unwrap_or_default(),
            E::Bar(fld) => {
                let b = self.g.bar();
                field(&b, *fld, self.g.index as i64, self.g)
            }
            E::In(i) => self.inputs[*i as usize].clone(),
            E::InSrc(i) => self.src_value(*i, 0)?,
            E::Neg(x) => neg(&self.eval(x, f, root)?),
            E::Not(x) => V::Bool(!self.eval(x, f, root)?.truthy()),
            E::Bin(op, a, b) => {
                // Constants are compared in place (no clone of strings).
                let v = match (&**a, &**b) {
                    (a, E::K(kb)) => binary(*op, &self.eval(a, f, root)?, kb),
                    (E::K(ka), b) => binary(*op, ka, &self.eval(b, f, root)?),
                    (a, b) => {
                        let a = self.eval(a, f, root)?;
                        binary(*op, &a, &self.eval(b, f, root)?)
                    }
                };
                return sized(v);
            }
            E::And(a, b, lazy) => {
                let x = self.eval(a, f, root)?.truthy();
                if *lazy && !x {
                    return Ok(V::Bool(false));
                }
                let y = self.eval(b, f, root)?.truthy();
                V::Bool(x && y)
            }
            E::Or(a, b, lazy) => {
                let x = self.eval(a, f, root)?.truthy();
                if *lazy && x {
                    return Ok(V::Bool(true));
                }
                let y = self.eval(b, f, root)?.truthy();
                V::Bool(x || y)
            }
            E::Tern(c, a, b) => {
                if self.eval(c, f, root)?.truthy() {
                    self.eval(a, f, root)?
                } else {
                    self.eval(b, f, root)?
                }
            }
            E::Call { f: fid, site, args } => self.eval_call(*fid, *site, args, f, root)?,
            E::Nat { f: def, args, site } => self.eval_nat(def, args, *site, f, root)?,
            e => return self.eval_rest(e, f, root),
        })
    }

    /// The less common expressions, so `eval`'s stack frame stays small.
    #[inline(never)]
    fn eval_rest(&mut self, e: &E, f: &mut Frame, root: Option<&Frame>) -> R<V> {
        Ok(match e {
            E::LH(s, i) => {
                let Some(k) = index_of(&self.eval(i, f, root)?)? else {
                    return Ok(V::Na);
                };
                f.hist(*s, k)
            }
            E::GH(s, i) => {
                let Some(k) = index_of(&self.eval(i, f, root)?)? else {
                    return Ok(V::Na);
                };
                root.map(|r| r.hist(*s, k)).unwrap_or_default()
            }
            E::BarH(fld, i) => {
                let Some(k) = index_of(&self.eval(i, f, root)?)? else {
                    return Ok(V::Na);
                };
                self.bar_back(*fld, k)
            }
            E::InSrcH(i, k) => {
                let Some(k) = index_of(&self.eval(k, f, root)?)? else {
                    return Ok(V::Na);
                };
                self.src_value(*i, k)?
            }
            E::If(branches, otherwise) => {
                for (c, b) in branches {
                    if self.eval(c, f, root)?.truthy() {
                        return self.exec(b, f, root);
                    }
                }
                match otherwise {
                    Some(b) => self.exec(b, f, root)?,
                    None => V::Na,
                }
            }
            E::Switch(subject, cases) => {
                let subj = match subject {
                    Some(s) => Some(self.eval(s, f, root)?),
                    None => None,
                };
                for (c, b) in cases {
                    let hit = match (c, &subj) {
                        (None, _) => true,
                        (Some(E::K(k)), Some(s)) => k.same(s),
                        (Some(c), Some(s)) => self.eval(c, f, root)?.same(s),
                        (Some(c), None) => self.eval(c, f, root)?.truthy(),
                    };
                    if hit {
                        return self.exec(b, f, root);
                    }
                }
                V::Na
            }
            E::Tuple(items) => {
                let mut vals = Vec::with_capacity(items.len());
                for a in items {
                    vals.push(self.eval(a, f, root)?);
                }
                V::Tuple(vals.into())
            }
            E::HistOf { slot, val, idx } => {
                let v = self.eval(val, f, root)?;
                let s = *slot as usize;
                f.v[s] = v;
                f.touched[s] = self.g.bar_no;
                let Some(k) = index_of(&self.eval(idx, f, root)?)? else {
                    return Ok(V::Na);
                };
                f.hist(*slot, k)
            }
            E::Get(obj, name) => {
                let o = self.eval(obj, f, root)?;
                self.get_field(&o, name)?
            }
            E::New(ty, vals) => {
                let mut fields = Vec::with_capacity(vals.len());
                for a in vals {
                    fields.push(self.eval(a, f, root)?);
                }
                V::Ref(self.g.heap.alloc(Obj::Udt { ty: *ty, fields }))
            }
            E::Method { recv, args, site } => self.eval_method(
                (&site.name, &site.native, site.repeats),
                recv,
                args,
                &site.names,
                (&site.user, site.hint.as_deref()),
                f,
                root,
            )?,
            E::Security(sec) => natives::security(self, sec, f, root)?,
            E::Loop(s) => self.stmt(s, f, root)?,
            e => return self.eval(e, f, root),
        })
    }

    // The call arms live outside `eval` so its stack frame stays small
    // (it recurses for every node).

    #[inline(never)]
    fn eval_call(&mut self, fid: u16, site: u16, args: &[E], f: &mut Frame, root: Option<&Frame>) -> R<V> {
        let mut vals = Args::new();
        for a in args {
            vals.push(self.eval(a, f, root)?);
        }
        self.call_user(fid, site, vals, f, root)
    }

    #[inline(never)]
    fn eval_nat(&mut self, def: &NatDef, args: &[E], site: u16, f: &mut Frame, root: Option<&Frame>) -> R<V> {
        let mut vals = Args::new();
        for a in args {
            vals.push(self.eval(a, f, root)?);
        }
        if self.g.quiet && def.effect {
            return Ok(V::Na);
        }
        let mut none = None;
        let st = if site == u16::MAX {
            &mut none
        } else {
            &mut f.st[site as usize]
        };
        // A window whose length is a series.
        let replay = def.window && vals.len() > def.params.len();
        // A random number is new on every call, loop or not.
        let looped = self.g.loops > 0 && site != u16::MAX && def.name != "math.random";
        let (bar, g) = (self.g.bar_no, &mut *self.g);
        let mut run = |st: &mut Option<natives::Ta>| match replay {
            true => natives::replay(def, g, &vals, st),
            false => natives::call(def, g, &vals, st),
        };
        let v = if looped { natives::again(bar, st, run) } else { run(st) }?;
        if replay { Ok(v) } else { sized(v) }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn eval_method(
        &mut self,
        dispatch: (&str, &natives::NativeMethods, bool),
        recv: &E,
        args: &[E],
        names: &[Option<Arc<str>>],
        user: (&[MethodCand], Option<&str>),
        f: &mut Frame,
        root: Option<&Frame>,
    ) -> R<V> {
        let r = self.eval(recv, f, root)?;
        let mut vals = Args::new();
        vals.push(r);
        for a in args {
            vals.push(self.eval(a, f, root)?);
        }
        let (name, native, repeats) = dispatch;
        // The arguments are bound by the rules of the call's own version.
        let _repeats = crate::args::Repeats::allow(repeats);
        self.method((name, native), vals, names, user, f, root)
    }
}

/// A method's arguments in parameter order (`args::bind`): the receiver,
/// then positional ones, then named ones in their slots; `None` where
/// nothing was passed.
fn order_args(fname: &str, params: &[&str], vals: Args, names: &[Option<Arc<str>>]) -> R<Vec<Option<V>>> {
    let mut it = vals.into_iter();
    let recv = it.next().map(|v| (None, v));
    let rest = it.zip(names).map(|(v, n)| (n.as_deref(), v));
    crate::args::bind(fname, params, recv.into_iter().chain(rest)).map_err(Stop::Err)
}

impl X<'_> {
    /// An `input.source` `k` bars back: a bar field, or a linked
    /// indicator's plot.
    fn src_value(&self, i: u16, k: usize) -> R<V> {
        match self.srcs[i as usize] {
            Src::Field(fld) if k == 0 => {
                let b = self.g.bar();
                Ok(field(&b, fld, self.g.index as i64, self.g))
            }
            Src::Field(fld) => Ok(self.bar_back(fld, k)),
            Src::Link(id) => {
                // The plot has this chart's bars; a request runs on others.
                if self.g.quiet {
                    return Err(Stop::Err(
                        "request.security() can't read another indicator's plot: it has this chart's bars only.".into(),
                    ));
                }
                let v = self
                    .g
                    .links
                    .iter()
                    .find(|(key, _)| key == id)
                    .and_then(|(_, series)| series.get(self.g.link_at.checked_sub(k)?).copied())
                    .unwrap_or(f64::NAN);
                Ok(if v.is_finite() { V::Float(v) } else { V::Na })
            }
        }
    }

    fn bar_back(&self, fld: Field, k: usize) -> V {
        match self.g.bars.get(k) {
            Some(b) => field(b, fld, self.g.index as i64 - k as i64, self.g),
            None => V::Na,
        }
    }

    /// The position of field `name` in an object of user type `ty`.
    pub fn field_index(&self, ty: u16, name: &str) -> R<usize> {
        let index = if ty == CHART_POINT {
            CHART_POINT_FIELDS.iter().position(|&f| f == name)
        } else {
            self.p
                .types
                .get(ty as usize)
                .and_then(|t| t.fields.iter().position(|f| f == name))
        };
        index.ok_or_else(|| Stop::Err(format!("This object has no field called \"{name}\".")))
    }

    pub fn get_field(&self, o: &V, name: &str) -> R<V> {
        match o {
            V::Ref(r) => match self.g.heap.get(*r) {
                Some(Obj::Udt { ty, fields }) => {
                    let k = self.field_index(*ty, name)?;
                    Ok(fields.get(k).cloned().unwrap_or_default())
                }
                _ => Err(Stop::Err("This value has no fields.".into())),
            },
            V::Na => Err(Stop::Err("Can't read a field of an object that is na.".into())),
            _ => Err(Stop::Err("This value has no fields.".into())),
        }
    }

    pub fn call_user(&mut self, fid: u16, site: u16, vals: Args, f: &mut Frame, root: Option<&Frame>) -> R<V> {
        let func = &self.p.funcs[fid as usize];
        let mut child = f.calls[site as usize]
            .take()
            .unwrap_or_else(|| Box::new(Frame::new(&func.layout)));
        let bar = self.g.bar_no;
        for (k, v) in vals.into_iter().enumerate().take(child.v.len()) {
            child.v[k] = v;
            child.touched[k] = bar;
        }
        let saved_line = self.g.line;
        // A library's function runs by its own version's rules.
        let version = std::mem::replace(&mut self.g.version, func.version);
        let r = {
            let globals: &Frame = match root {
                Some(r) => r,
                None => &*f,
            };
            self.exec(&func.body, &mut child, Some(globals))
        };
        f.calls[site as usize] = Some(child);
        self.g.version = version;
        let r = match (r, &func.lib) {
            // The line is the library's own: the script's is this call's.
            (Err(Stop::Err(m)), Some(lib)) => {
                let e = Error::at(self.g.line as usize, m);
                Err(Stop::Err(crate::compile::in_library(lib, &e)))
            }
            // An error stays on its line in the function.
            (Err(Stop::Err(m)), None) => return Err(Stop::Err(m)),
            (r, _) => r,
        };
        self.g.line = saved_line;
        match r {
            Ok(v) => Ok(v),
            Err(Stop::Break | Stop::Continue) => Ok(V::Na),
            Err(e) => Err(e),
        }
    }

    fn method(
        &mut self,
        dispatch: (&str, &natives::NativeMethods),
        mut vals: Args,
        names: &[Option<Arc<str>>],
        user: (&[MethodCand], Option<&str>),
        f: &mut Frame,
        root: Option<&Frame>,
    ) -> R<V> {
        let (name, native) = dispatch;
        // The receiver's type: a user type id, or a built-in family.
        let (tid, family) = match &vals[0] {
            V::Ref(r) => match self.g.heap.get(*r) {
                Some(Obj::Udt { ty, .. }) => (Some(*ty), ""),
                Some(Obj::Array(_) | Obj::Slice { .. }) => (None, "array"),
                Some(Obj::Map(_)) => (None, "map"),
                Some(Obj::Matrix { .. }) => (None, "matrix"),
                Some(Obj::Label(_)) => (None, "label"),
                Some(Obj::Line(_)) => (None, "line"),
                Some(Obj::Box(_)) => (None, "box"),
                Some(Obj::Table(_)) => (None, "table"),
                Some(Obj::Linefill { .. }) => (None, "linefill"),
                Some(Obj::Polyline(_)) => (None, "polyline"),
                Some(Obj::Footprint(_)) => (None, "footprint"),
                Some(Obj::VolumeRow(..)) => (None, "volume_row"),
                None => (None, ""),
            },
            V::Str(_) => (None, "str"),
            V::Color(_) => (None, "color"),
            V::Int(_) | V::Float(_) => (None, "math"),
            _ => (None, ""),
        };
        // A user method for this type: the closest fit.
        let (cands, hint) = user;
        let pick = cands
            .iter()
            .filter_map(|c| Some((self.fits(&c.this, &vals[0], tid, family, hint)?, c)))
            .min_by_key(|(cost, _)| *cost)
            .map(|(_, c)| c);
        if let Some(c) = pick {
            let func = &self.p.funcs[c.f as usize];
            let params: Vec<&str> = func.params.iter().map(|s| s.as_str()).collect();
            let mut out = Vec::new();
            for (k, v) in order_args(name, &params, vals, names)?.into_iter().enumerate() {
                out.push(match (v, c.defaults.get(k).and_then(|d| d.as_ref())) {
                    (Some(v), _) => v,
                    (None, Some(d)) => self.eval(d, f, root)?,
                    (None, None) => V::default(),
                });
            }
            let vals = out.into_iter().collect();
            return self.call_user(c.f, c.site, vals, f, root);
        }
        // Every user-type object has copy().
        if tid.is_some() && name == "copy" {
            let V::Ref(r) = &vals[0] else { unreachable!() };
            return Ok(self.g.heap.shallow_copy(*r).map(V::Ref).unwrap_or(V::Na));
        }
        if family.is_empty() {
            // A drawing that isn't there (na, deleted or pushed out by
            // `max_*_count`): nothing happens, as in Pine.
            let gone = matches!(vals[0], V::Ref(r) if self.g.heap.get(r).is_none());
            if (gone || matches!(vals[0], V::Na)) && native.accepts_na {
                return Ok(V::Na);
            }
            if matches!(vals[0], V::Na)
                && !self.g.prints.is_empty()
                && ["footprint", "volume_row"]
                    .iter()
                    .any(|f| native.for_family(f).is_some())
            {
                return Err(Stop::Err(natives::footprint::none_here(self.g, name)));
            }
            if matches!(vals[0], V::Na) {
                return Err(Stop::Err(format!("Can't call {name}() on a value that is na.")));
            }
            return Err(Stop::Err(format!("No method called {name}() for this value.")));
        }
        match native.for_family(family) {
            Some(def) if self.g.quiet && def.effect => Ok(V::Na),
            Some(def) if !def.state => {
                if def.params != ["*"] {
                    // Which were left out, for drawings (`natives::OMITTED_MASK`).
                    let mut mask = 0i64;
                    if names.iter().all(Option::is_none) {
                        // Positional arguments are already in order. The receiver
                        // is present, and omitted parameters must still read as na.
                        debug_assert_eq!(vals.len(), names.len() + 1);
                        for k in vals.len()..def.params.len() {
                            mask |= 1 << k;
                        }
                        if vals.len() < def.params.len() {
                            vals.resize(def.params.len(), V::Na);
                        }
                    } else {
                        let ordered = order_args(def.name, def.params, vals, names)?;
                        for (k, v) in ordered.iter().enumerate() {
                            if v.is_none() {
                                mask |= 1 << k;
                            }
                        }
                        vals = ordered.into_iter().map(Option::unwrap_or_default).collect();
                    }
                    if natives::OMITTED_MASK.contains(&def.name) {
                        vals.resize(def.params.len(), V::Na);
                        vals.push(V::Int(mask));
                    }
                }
                let mut none = None;
                Ok(natives::call(def, self.g, &vals, &mut none)?)
            }
            _ => Err(Stop::Err(format!("No method called {name}() for {family} values."))),
        }
    }

    /// How well a method for `this` takes a receiver (lower is better), if
    /// it does.
    fn fits(&self, this: &This, v: &V, tid: Option<u16>, family: &str, hint: Option<&str>) -> Option<u8> {
        let (want, elem) = match this {
            This::Any => return Some(9),
            This::Udt(t) => {
                // A na receiver: what the source says it is.
                let hinted = || hint.is_some_and(|h| self.p.types.get(*t as usize).is_some_and(|x| x.name == h));
                return match tid {
                    Some(id) => (id == *t).then_some(0),
                    None if matches!(v, V::Na) => Some(if hinted() { 0 } else { 5 }),
                    None => None,
                };
            }
            This::Of(want, elem) => (&**want, elem.as_deref()),
        };
        let kind = |v: &V| match v {
            V::Bool(_) => "bool",
            V::Int(_) => "int",
            V::Float(_) => "float",
            V::Str(_) => "string",
            V::Color(_) => "color",
            _ => "",
        };
        let like = |have: &str, want: &str| match (have, want) {
            (a, b) if a == b => Some(0),
            ("int", "float") => Some(1),
            _ => None,
        };
        match v {
            V::Na => match hint {
                Some(h) if h == want || h.split('<').next() == Some(want) => Some(0),
                Some(h) if h != "na" => like(h, want).map(|c: u8| c + 1),
                _ => Some(5),
            },
            V::Ref(_) if family == want => {
                let (Some(elem), V::Ref(r)) = (elem, v) else {
                    return Some(0);
                };
                if let Some(h) = hint
                    .and_then(|h| h.strip_prefix("array<"))
                    .and_then(|h| h.strip_suffix('>'))
                {
                    return Some(if h == elem { 0 } else { 4 });
                }
                let first = self.g.heap.items(*r).and_then(|a| a.iter().find(|x| !x.is_na()));
                match first {
                    None => Some(3),
                    Some(x @ V::Ref(id)) => {
                        let _ = x;
                        let name = match self.g.heap.get(*id) {
                            Some(Obj::Udt { ty, .. }) => self.p.types.get(*ty as usize).map(|t| t.name.as_str()),
                            _ => None,
                        };
                        Some(if name == Some(elem) { 0 } else { 4 })
                    }
                    Some(x) => Some(like(kind(x), elem).unwrap_or(6)),
                }
            }
            V::Ref(_) => None,
            // A float variable can hold a whole number.
            v => like(kind(v), want).or((hint == Some("int") && want == "float").then_some(1)),
        }
    }

    fn set(&mut self, f: &mut Frame, slot: u16, v: V) {
        let s = slot as usize;
        f.v[s] = v;
        f.touched[s] = self.g.bar_no;
    }

    fn tick(&mut self) -> R<()> {
        self.g.ops += 1;
        if self.g.ops > MAX_OPS {
            return Err(Stop::Err(format!(
                "A loop ran more than {} times on one bar. Is it endless?",
                MAX_OPS
            )));
        }
        Ok(())
    }

    /// Runs a block; its value is the last statement's.
    pub fn exec(&mut self, b: &Block, f: &mut Frame, root: Option<&Frame>) -> R<V> {
        let mut last = V::Na;
        for (line, s) in b {
            self.g.line = *line;
            last = self.stmt(s, f, root)?;
        }
        Ok(last)
    }

    fn stmt(&mut self, s: &S, f: &mut Frame, root: Option<&Frame>) -> R<V> {
        if matches!(s, S::For { .. } | S::ForIn { .. } | S::While { .. }) {
            self.g.loops += 1;
            let r = self.step(s, f, root);
            self.g.loops -= 1;
            return r;
        }
        self.step(s, f, root)
    }

    fn step(&mut self, s: &S, f: &mut Frame, root: Option<&Frame>) -> R<V> {
        match s {
            S::Let(slot, e) => {
                let v = self.eval(e, f, root)?;
                self.set(f, *slot, v.clone());
                Ok(v)
            }
            S::Var(slot, e) => {
                let i = *slot as usize;
                if !f.inited[i] {
                    let v = self.eval(e, f, root)?;
                    f.v[i] = v;
                    f.inited[i] = true;
                }
                f.touched[i] = self.g.bar_no;
                Ok(f.v[i].clone())
            }
            S::LetTuple(slots, e) => {
                let v = self.eval(e, f, root)?;
                match &v {
                    V::Tuple(items) if items.len() != slots.len() => {
                        return Err(Stop::Err(format!(
                            "There are {} names on the left, but {} values on the right.",
                            slots.len(),
                            items.len()
                        )));
                    }
                    V::Tuple(items) => {
                        for (k, s) in slots.iter().enumerate() {
                            if let Some(s) = s {
                                self.set(f, *s, items.get(k).cloned().unwrap_or_default());
                            }
                        }
                    }
                    V::Na => {
                        for s in slots.iter().flatten() {
                            self.set(f, *s, V::Na);
                        }
                    }
                    other => {
                        return Err(Stop::Err(format!(
                            "Expected several values on the right (a tuple), got one {}.",
                            other.type_name()
                        )));
                    }
                }
                Ok(v)
            }
            S::Set(slot, op, e) => {
                let v = self.eval(e, f, root)?;
                let nv = match op {
                    None => v,
                    Some(op) => sized(binary(*op, &f.v[*slot as usize], &v))?,
                };
                self.set(f, *slot, nv.clone());
                Ok(nv)
            }
            S::SetField(obj, name, op, e) => {
                let o = self.eval(obj, f, root)?;
                let v = self.eval(e, f, root)?;
                let V::Ref(r) = o else {
                    return Err(Stop::Err("Can't set a field of an object that is na.".into()));
                };
                let ty = match self.g.heap.get(r) {
                    Some(Obj::Udt { ty, .. }) => *ty,
                    _ => return Err(Stop::Err("This value has no fields.".into())),
                };
                let k = self.field_index(ty, name)?;
                match self.g.heap.get_mut(r) {
                    Some(Obj::Udt { fields, .. }) => {
                        if k >= fields.len() {
                            fields.resize(k + 1, V::Na);
                        }
                        let nv = match op {
                            None => v,
                            Some(op) => sized(binary(*op, &fields[k], &v))?,
                        };
                        fields[k] = nv.clone();
                        Ok(nv)
                    }
                    _ => Err(Stop::Err("This value has no fields.".into())),
                }
            }
            S::Expr(e) => self.eval(e, f, root),
            S::For {
                var,
                from,
                to,
                step,
                body,
            } => {
                let a = self.eval(from, f, root)?;
                let mut b = self.eval(to, f, root)?;
                if a.is_na() || b.is_na() {
                    return Ok(V::Na);
                }
                let st = match step {
                    Some(s) => self.eval(s, f, root)?,
                    None => V::Int(1),
                };
                let ints = matches!((&a, &b, &st), (V::Int(_), V::Int(_), V::Int(_)));
                let up = a.f() <= b.f();
                let stepf = st.f().abs();
                if stepf == 0.0 || stepf.is_nan() {
                    return Err(Stop::Err("A for loop's step can't be 0.".into()));
                }
                let mut i = a.f();
                let mut last = V::Na;
                loop {
                    if self.g.version >= 6 && !matches!(to, E::K(_)) && i != a.f() {
                        b = self.eval(to, f, root)?;
                    }
                    let end = b.f();
                    if (up && i > end) || (!up && i < end) || end.is_nan() {
                        break;
                    }
                    self.tick()?;
                    let iv = if ints { V::Int(i as i64) } else { V::Float(i) };
                    self.set(f, *var, iv);
                    match self.exec(body, f, root) {
                        Ok(v) => last = v,
                        Err(Stop::Break) => break,
                        Err(Stop::Continue) => {}
                        Err(e) => return Err(e),
                    }
                    i += if up { stepf } else { -stepf };
                }
                Ok(last)
            }
            S::ForIn { idx, var, over, body } => {
                let o = self.eval(over, f, root)?;
                // An array is read as the loop goes: it may change under it.
                if let V::Ref(r) = &o
                    && self.g.heap.items(*r).is_some()
                {
                    let mut last = V::Na;
                    let mut k = 0;
                    loop {
                        let item = self.g.heap.items(*r).and_then(|a| a.get(k).cloned());
                        let Some(v) = item else { break };
                        self.tick()?;
                        if let Some(i) = idx {
                            self.set(f, *i, V::Int(k as i64));
                        }
                        self.set(f, *var, v);
                        match self.exec(body, f, root) {
                            Ok(v) => last = v,
                            Err(Stop::Break) => break,
                            Err(Stop::Continue) => {}
                            Err(e) => return Err(e),
                        }
                        k += 1;
                    }
                    return Ok(last);
                }
                let items: Vec<(V, V)> = match &o {
                    V::Ref(r) => match self.g.heap.get(*r) {
                        Some(Obj::Map(m)) => m.keys.iter().cloned().zip(m.vals.iter().cloned()).collect(),
                        Some(Obj::Matrix { rows, cols, data }) => {
                            let (rows, cols) = (*rows, *cols);
                            let data = data.clone();
                            (0..rows)
                                .map(|r| {
                                    let row = data[r * cols..(r + 1) * cols].to_vec();
                                    (V::Int(r as i64), V::Ref(self.g.heap.alloc(Obj::Array(row))))
                                })
                                .collect()
                        }
                        _ => return Err(Stop::Err("for…in needs an array, a map or a matrix.".into())),
                    },
                    V::Na => Vec::new(),
                    _ => return Err(Stop::Err("for…in needs an array, a map or a matrix.".into())),
                };
                let mut last = V::Na;
                for (k, v) in items {
                    self.tick()?;
                    if let Some(i) = idx {
                        self.set(f, *i, k);
                    }
                    self.set(f, *var, v);
                    match self.exec(body, f, root) {
                        Ok(v) => last = v,
                        Err(Stop::Break) => break,
                        Err(Stop::Continue) => {}
                        Err(e) => return Err(e),
                    }
                }
                Ok(last)
            }
            S::While { cond, body } => {
                let mut last = V::Na;
                while self.eval(cond, f, root)?.truthy() {
                    self.tick()?;
                    match self.exec(body, f, root) {
                        Ok(v) => last = v,
                        Err(Stop::Break) => break,
                        Err(Stop::Continue) => {}
                        Err(e) => return Err(e),
                    }
                }
                Ok(last)
            }
            S::Break => Err(Stop::Break),
            S::Continue => Err(Stop::Continue),
            S::Plot {
                i,
                val,
                color,
                text_color,
            } => {
                let v = self.eval(val, f, root)?;
                let i = *i as usize;
                self.g.out.vals[i] = v.f();
                if let Some(c) = color {
                    let c = self.eval(c, f, root)?;
                    self.plot_color(i, &c);
                }
                if let Some(c) = text_color {
                    let color = self.eval(c, f, root)?;
                    self.g.out.auxiliary[i][0] = auxiliary_color(&color);
                }
                Ok(V::Na)
            }
            S::ColorPlot { i, color } => {
                let i = *i as usize;
                let c = self.eval(color, f, root)?;
                // `na` or a fully transparent colour paints nothing.
                if c.color().is_some_and(|c| c & 0xFF != 0) {
                    self.g.out.vals[i] = 1.0;
                    self.plot_color(i, &c);
                }
                Ok(V::Na)
            }
            S::Arrow { i, val, up, down } => {
                let x = self.eval(val, f, root)?.f();
                let i = *i as usize;
                if x > 0.0 {
                    self.g.out.vals[i] = x;
                } else if x < 0.0 {
                    self.g.out.vals[i + 1] = x;
                }
                for (i, color) in [(i, up), (i + 1, down)] {
                    if let Some(color) = color {
                        let color = self.eval(color, f, root)?;
                        self.plot_color(i, &color);
                    }
                }
                Ok(V::Na)
            }
            S::Candle {
                i,
                o,
                h,
                l,
                c,
                color,
                wick,
                border,
            } => {
                let i = *i as usize;
                let vals = [
                    self.eval(o, f, root)?,
                    self.eval(h, f, root)?,
                    self.eval(l, f, root)?,
                    self.eval(c, f, root)?,
                ];
                for (k, v) in vals.iter().enumerate() {
                    self.g.out.vals[i + k] = v.f();
                }
                if let Some(c) = color {
                    let c = self.eval(c, f, root)?;
                    self.plot_color(i, &c);
                }
                for (channel, color) in [wick, border].into_iter().enumerate() {
                    if let Some(color) = color {
                        let color = self.eval(color, f, root)?;
                        self.g.out.auxiliary[i][channel] = auxiliary_color(&color);
                    }
                }
                Ok(V::Na)
            }
            S::FillColor { i, color } => {
                let c = self.eval(color, f, root)?;
                let i = *i as usize;
                let pal = &self.p.fills[i].palette;
                match c.color() {
                    Some(c) => match pal.iter().position(|p| *p == c) {
                        Some(k) if k < 256 => self.g.out.fill_cols[i] = k as u8,
                        Some(_) => self.g.out.fill_raw[i] = c,
                        None => self.g.out.fill_raw[i] = if c == 0 { INVISIBLE } else { c },
                    },
                    None => self.g.out.fill_raw[i] = INVISIBLE,
                }
                Ok(V::Na)
            }
            S::Many(v) => {
                for s in v {
                    self.stmt(s, f, root)?;
                }
                Ok(V::Na)
            }
            S::AlertCond { i, cond } => {
                if self.eval(cond, f, root)?.truthy() {
                    let d = &self.p.alertconditions[*i as usize];
                    let b = self.g.bar();
                    let alert = Alert {
                        bar: self.g.index,
                        time: b.time,
                        at: self.g.chart_time,
                        closed: !self.g.forming,
                        message: String::new(),
                        title: d.title.clone(),
                        freq: "once_per_bar".into(),
                    };
                    self.g.pending_alerts.push((*i as usize, alert));
                }
                Ok(V::Na)
            }
        }
    }

    fn plot_color(&mut self, i: usize, c: &V) {
        let pal = &self.p.plots[i].palette;
        match c.color() {
            Some(c) => match pal.iter().position(|p| *p == c) {
                Some(k) if k < 256 => self.g.out.cols[i] = k as u8,
                Some(_) => self.g.out.raw[i] = c,
                None => self.g.out.raw[i] = if c == 0 { INVISIBLE } else { c },
            },
            None => self.g.out.raw[i] = INVISIBLE,
        }
    }
}

/// A Pine script running on a series: the study the chart steps.
#[derive(Clone)]
pub struct PineStudy {
    prog: Arc<Program>,
    inputs: Arc<[V]>,
    srcs: Arc<[Src]>,
    root: Frame,
    g: G,
    error: Option<Error>,
    /// `indicator(timeframe = …)`: the bar of it being built.
    higher: Option<Higher>,
}

/// The longer bars an indicator with a `timeframe` runs on.
#[derive(Clone)]
struct Higher {
    tf: Timeframe,
    bar: Bar,
    open: Option<(i64, i64)>,
    done: i64,
    count: usize,
    last: OutBuf,
    /// The finished ones' stamps: what a drawing's bar index stands for.
    times: Arc<Vec<i64>>,
    /// The one the chart starts inside, from the feed, and how many there
    /// are up to the chart's last bar.
    cut: Option<Bar>,
    total: Option<usize>,
    /// On a Heikin Ashi chart, made of the real bars: the last finished
    /// one's open and close.
    ha: Option<Option<(f64, f64)>>,
}

impl Higher {
    fn new(tf: Timeframe, bar: Bar, last: OutBuf) -> Higher {
        Higher {
            tf,
            bar,
            open: None,
            done: i64::MIN,
            count: 0,
            last,
            times: Arc::default(),
            cut: None,
            total: None,
            ha: None,
        }
    }

    /// The bar as the script sees it.
    fn shown(&self) -> Bar {
        self.ha
            .map_or(self.bar, |prev| natives::security::heikin_ashi(prev, &self.bar))
    }

    /// Gives the period the chart starts inside what it had before that.
    fn complete(&mut self) {
        if let Some(c) = self.cut.filter(|c| self.open.is_some_and(|(k, _)| k == c.time)) {
            self.bar.high = self.bar.high.max(c.high);
            self.bar.low = self.bar.low.min(c.low);
            self.bar.volume = self.bar.volume.max(c.volume);
        }
    }

    /// The stamp of bar `i`, also to either side of the ones there are.
    fn time(&self, i: i64) -> i64 {
        let step = natives::security::approx_ms(self.tf);
        let n = self.times.len() as i64;
        match usize::try_from(i) {
            Ok(k) if i < n => self.times[k],
            Ok(_) => self
                .bar
                .time
                .saturating_add((i - (self.count as i64).min(n)).saturating_mul(step)),
            Err(_) => {
                let first = self.times.first().copied().unwrap_or(self.bar.time);
                first.saturating_add(i.saturating_mul(step))
            }
        }
    }
}

impl PineStudy {
    /// How many bars back `strategy(max_bars_back = …)` says it looks (0:
    /// it doesn't).
    pub fn max_bars_back(&self) -> usize {
        let v = self.prog.props.get("max_bars_back").and_then(|v| v.as_u64());
        v.unwrap_or(0) as usize
    }

    pub(crate) fn new(prog: Arc<Program>, inputs: &Inputs) -> PineStudy {
        let mut vals = Vec::new();
        let mut srcs = Vec::new();
        for d in &prog.inputs {
            let id = d.spec.id;
            let v = d.conv.read(id, &d.spec.default, &prog.env, inputs);
            if d.conv == Conv::Source {
                let t = v.as_str().unwrap_or("");
                srcs.push(match Field::by_name(t) {
                    Some(f) => Src::Field(f),
                    None if opentern_series::study::parse_link(t).is_some() => Src::Link(id),
                    None => Src::Field(Field::Close),
                });
            } else {
                srcs.push(Src::Field(Field::Close));
            }
            vals.push(v);
        }
        let mut g = G::new(prog.env.clone(), prog.version, prog.bar_hist);
        g.ntypes = prog.types.len();
        g.keep_all = prog.requests;
        g.heap.limits = prog.limits;
        g.logs = prog.notes.iter().map(|n| n.message.clone()).collect();
        if prog.kind == crate::Kind::Strategy {
            g.broker = Some(Broker::new(Props::from_json(
                &prog.props,
                prog.env.mintick,
                prog.env.mincontract(),
            )));
        }
        g.out = OutBuf {
            vals: vec![f64::NAN; prog.plots.len()],
            cols: vec![0; prog.plots.len()],
            raw: vec![0; prog.plots.len()],
            auxiliary: vec![[0; 2]; prog.plots.len()],
            fill_cols: vec![0; prog.fills.len()],
            fill_raw: vec![0; prog.fills.len()],
        };
        PineStudy {
            root: Frame::new(&prog.layout),
            prog,
            inputs: vals.into(),
            srcs: srcs.into(),
            g,
            error: None,
            higher: None,
        }
    }

    /// The runtime error that stopped the script, if any.
    pub fn error(&self) -> Option<&Error> {
        self.error.as_ref()
    }

    /// The script's top-level variables, (name, line), in the order
    /// they're written (for the debugger).
    pub fn variables(&self) -> Vec<(String, usize)> {
        self.prog.vars.iter().map(|(n, l, _)| (n.clone(), *l)).collect()
    }

    /// Each top-level variable's value now, as text (in the order of
    /// [`PineStudy::variables`]); a long one is cut short.
    pub fn values(&self) -> Vec<String> {
        const MAX: usize = 120;
        self.prog
            .vars
            .iter()
            .map(|(_, _, slot)| {
                let v = self.root.v.get(*slot as usize).cloned().unwrap_or(V::Na);
                let mut s = match &v {
                    V::Na => "na".to_string(),
                    V::Float(f) if f.is_nan() => "na".to_string(),
                    V::Color(c) => format!("#{:08X}", c),
                    _ => crate::natives::text_of(&self.g, &v, None),
                };
                if s.chars().count() > MAX {
                    s = format!("{}…", s.chars().take(MAX - 1).collect::<String>());
                }
                s
            })
            .collect()
    }

    /// How the chart layers this script's visuals (`behind_chart`,
    /// `explicit_plot_zorder`).
    pub fn draw_order(&self) -> &crate::DrawOrder {
        &self.prog.draw
    }

    /// The strategy's broker (orders, trades, equity), for strategies.
    pub fn broker(&self) -> Option<&Broker> {
        self.g.broker.as_ref()
    }

    pub fn drawings(&self) -> Drawings {
        let mut d = self.g.heap.drawings();
        // A script on a timeframe of its own counts its own bars.
        if let Some(h) = &self.higher {
            d.index_to_time(|i| bar_opens(h.tf, h.time(i), &self.g.tz, self.g.market));
        }
        // Daily and longer bars are stamped at 00:00 UTC of their date;
        // the script sees their session's open.
        if !self.g.main_tf.is_intraday() {
            d.map_times(|t| local_day(t, &self.g.tz) * DAY);
        }
        d
    }

    /// Other symbols' or timeframes' bars `request.security` asked for and
    /// didn't find in `Env::feeds`. The app fetches them and reruns the script.
    pub fn wanted(&self) -> &[Want] {
        &self.g.wanted
    }

    /// Longer bars of the chart's own symbol the requests build from the
    /// chart's. With the feed there, they start with its
    /// history from before the chart's first bar (issue #161); without it
    /// they start with the chart. A script never has to wait for them.
    pub fn older(&self) -> &[Want] {
        &self.g.older
    }

    /// The footprints `request.footprint` asked for: the app fills
    /// `Env::prints` with them.
    pub fn prints(&self) -> &[crate::PrintWant] {
        &self.g.prints
    }

    /// Whether the script asks which bars are in view, so it has to run
    /// again when those change.
    pub fn reads_view(&self) -> bool {
        self.prog.reads_view
    }

    /// The feeds the requests read. A feed
    /// that changes only needs the charts whose scripts read it re-run.
    pub fn read_feeds(&self) -> &[Want] {
        &self.g.feeds_read
    }

    /// `log.*` output, newest last.
    pub fn logs(&self) -> &[String] {
        &self.g.logs
    }

    pub fn alerts(&self) -> &[Alert] {
        &self.g.alerts
    }

    /// Runs on a whole series at once (tests, screeners, backtests): every
    /// bar is final.
    pub fn run(&mut self, bars: &[Bar], tf: Timeframe) -> opentern_series::study::Output {
        let tz = self.g.tz.clone();
        let sessions = opentern_series::study::sessions(bars, tf, &tz);
        self.run_with(bars, &sessions, tf)
    }

    /// As [`PineStudy::run`], with the session starts already known.
    pub fn run_with(&mut self, bars: &[Bar], sessions: &[bool], tf: Timeframe) -> opentern_series::study::Output {
        let n_plots = self.prog.plots.len();
        let n_fills = self.prog.fills.len();
        let mut out = opentern_series::study::Output {
            plots: vec![Vec::with_capacity(bars.len()); n_plots],
            colors: vec![Vec::with_capacity(bars.len()); n_plots],
            fills: vec![Vec::with_capacity(bars.len()); n_fills],
            raw: vec![Vec::with_capacity(bars.len()); n_plots],
            auxiliary: self
                .prog
                .plots
                .iter()
                .map(|p| p.options.auxiliary_colors.then(|| Vec::with_capacity(bars.len())))
                .collect(),
            fill_raw: vec![Vec::with_capacity(bars.len()); n_fills],
            bg: Vec::with_capacity(bars.len()),
            bar: Vec::with_capacity(bars.len()),
        };
        let mut o = Out {
            values: vec![f64::NAN; n_plots],
            colors: vec![0; n_plots],
            fills: vec![0; n_fills],
            raw: vec![0; n_plots],
            auxiliary: vec![[0; 2]; n_plots],
            fill_raw: vec![0; n_fills],
            bg: 0,
            bar: 0,
            past: Vec::new(),
        };
        for (i, b) in bars.iter().enumerate() {
            let c = Ctx {
                bar: b,
                index: i,
                new_session: sessions.get(i).copied().unwrap_or(false),
                tf,
                forming: false,
                count: bars.len(),
                last_time: bars.last().map_or(0, |b| b.time),
                // Every bar is closed history here.
                loaded: bars.len() + 1,
                links: &[],
                daily: None,
                about: Default::default(),
                real: None,
                whole_history: false,
                visible: None,
            };
            o.values.fill(f64::NAN);
            o.colors.fill(0);
            o.fills.fill(0);
            o.raw.fill(0);
            o.auxiliary.fill([0; 2]);
            o.fill_raw.fill(0);
            o.bg = 0;
            o.bar = 0;
            o.past.clear();
            self.step(&c, &mut o);
            for k in 0..n_plots {
                out.plots[k].push(o.values[k]);
                out.colors[k].push(o.colors[k]);
                out.raw[k].push(o.raw[k]);
                if let Some(colors) = &mut out.auxiliary[k] {
                    colors.push(o.auxiliary[k]);
                }
            }
            for k in 0..n_fills {
                out.fills[k].push(o.fills[k]);
                out.fill_raw[k].push(o.fill_raw[k]);
            }
            out.bg.push(o.bg);
            out.bar.push(o.bar);
            out.write_past(i, &o.past);
        }
        out
    }

    /// The longer interval an `indicator(timeframe = …)` runs on.
    fn higher_tf(&self, chart: Timeframe) -> Option<Result<Timeframe, String>> {
        let s = self.prog.timeframe.as_deref()?;
        let Some(tf) = natives::parse_tf(s) else {
            return Some(Err(format!("\"{s}\" isn't a timeframe.")));
        };
        if tf == chart {
            return None;
        }
        if natives::approx_ms(tf) < natives::approx_ms(chart) {
            return Some(Err(format!(
                "This script runs on a timeframe of \"{s}\", which is shorter than the chart's."
            )));
        }
        Some(Ok(tf))
    }

    /// Runs the script on the longer bar `h` stands at (the newest there will
    /// be is stamped `end`); for good with `keep`.
    fn run_higher(&mut self, h: &mut Higher, end: i64, keep: bool, phase: Phase) -> Result<(), Error> {
        let (chart, day, forming) = (self.g.tf, self.g.day, self.g.forming);
        self.g.tf = h.tf;
        self.g.forming = phase.forming;
        self.g.place = Some(Place {
            end,
            total: h.total,
            left: phase.left,
            realtime: phase.realtime,
        });
        let shown = h.shown();
        let r = self.bar(shown, h.count, true);
        (self.g.tf, self.g.day, self.g.forming, self.g.place) = (chart, day, forming, None);
        r?;
        h.last = self.g.out.clone();
        if keep {
            h.count += 1;
            if h.ha.is_some() {
                h.ha = Some(Some((shown.open, shown.close)));
            }
            Arc::make_mut(&mut h.times).push(h.bar.time);
            if let Some((k, _)) = h.open.take() {
                h.done = k;
            }
        }
        Ok(())
    }

    /// The same on a chart of bricks, whose longer bars are the symbol's own
    /// from a feed (as a request's, `security::from_feed`): every one that's
    /// over by this brick's close, and on the forming one the one under way.
    fn higher_fed(&mut self, c: &Ctx, tf: Timeframe) -> Result<bool, Error> {
        let want = Want {
            symbol: self.g.env.tickerid.clone(),
            tf,
            cut: self.g.own_cut(tf),
        };
        let Some(feed) = self.g.feed(want) else {
            return Ok(false);
        };
        let (tz, market, ext) = (self.g.tz.clone(), self.g.market, self.g.extended);
        let opens = |b: &Bar| bar_opens(tf, b.time, &tz, market);
        let (from, to) = (self.g.open_time(c.bar.time), self.g.close_time(c.bar.time));
        // The feed can go on past the chart (a replay's).
        let last = self.g.close_time(c.last_time.max(c.bar.time));
        let total = feed.partition_point(|b| opens(b) < last);
        let end = total.checked_sub(1).map_or(i64::MAX, |k| feed[k].time);
        let mut h = self
            .higher
            .take()
            .unwrap_or_else(|| Higher::new(tf, *c.bar, self.g.out.clone()));
        h.total = Some(total);
        let mut ran = false;
        while let Some(b) = feed
            .get(h.count)
            .filter(|b| bar_closes(tf, b.time, &tz, market, ext) <= to)
        {
            h.bar = *b;
            let now = opens(b) >= from;
            let phase = Phase {
                forming: c.forming && now && h.count + 1 == feed.len(),
                realtime: now && self.g.phase(0).realtime,
                left: 0,
            };
            self.run_higher(&mut h, end, true, phase)?;
            ran = true;
        }
        if c.forming
            && let Some(b) = feed.get(h.count).filter(|b| opens(b) < to)
        {
            // (The forming bar runs on a copy of the study, thrown away.)
            h.bar = *b;
            let phase = self.g.phase(0);
            self.run_higher(&mut h, end, false, phase)?;
            ran = true;
        }
        self.higher = Some(h);
        Ok(ran)
    }

    /// Adds a chart bar to the longer one being built, and runs the script
    /// when that one is done (or as it stands, on the forming bar). Returns
    /// whether it ran.
    fn higher_bar(&mut self, c: &Ctx, tf: Timeframe) -> Result<bool, Error> {
        if self.g.on_bricks() {
            return self.higher_fed(c, tf);
        }
        let real = c
            .real
            .filter(|_| c.about.kind == opentern_series::study::ChartKind::HeikinAshi);
        let bar = real.unwrap_or(c.bar);
        self.g.enter_day(c.bar.time);
        let key = self.g.bucket(tf, c.bar.time);
        let end = self.g.bucket(tf, c.last_time).max(key);
        let mut ran = false;
        let run = |me: &mut PineStudy, h: &mut Higher, keep: bool, phase: Phase| me.run_higher(h, end, keep, phase);
        let mut h = match self.higher.take() {
            Some(h) => h,
            None => {
                let mut h = Higher::new(tf, *bar, self.g.out.clone());
                h.ha = real.map(|_| None);
                // Its history from before the chart's first bar, as a
                // request's (issue #161).
                if let Some((feed, n, cut)) = self.g.before(tf, c.bar.time, real.is_some()) {
                    h.total = Some(feed.partition_point(|b| b.time <= end));
                    for b in &feed[..n] {
                        h.bar = *b;
                        run(self, &mut h, true, Phase::PAST)?;
                    }
                    h.cut = cut;
                }
                h
            }
        };
        if h.open.is_some_and(|(k, _)| k != key) {
            h.complete();
            let phase = self.g.phase(1);
            run(self, &mut h, true, phase)?;
            ran = true;
        }
        // The chart starts inside the first period: it waits for the next,
        // unless the feed knows how it began.
        if h.count == 0
            && h.cut.is_none()
            && h.open.is_none()
            && h.done == i64::MIN
            && !self.g.starts_whole(tf, key, c.bar.time)
        {
            h.done = key;
        }
        // Nor are bars after its close part of it, or for days and longer the
        // ones outside the session (as in a request's `fold_open`).
        if (h.open.is_none() && key == h.done)
            || (!tf.is_intraday() && c.tf.is_intraday() && !self.g.in_hours(c.bar.time))
        {
            self.higher = Some(h);
            return Ok(ran);
        }
        match h.open {
            Some(_) => {
                h.bar.high = h.bar.high.max(bar.high);
                h.bar.low = h.bar.low.min(bar.low);
                h.bar.close = bar.close;
                h.bar.volume += bar.volume;
            }
            None => {
                h.bar = Bar { time: key, ..*bar };
                if let Some(cut) = h.cut.filter(|cut| cut.time == key) {
                    h.bar.open = cut.open;
                    h.bar.high = h.bar.high.max(cut.open);
                    h.bar.low = h.bar.low.min(cut.open);
                }
                h.open = Some((key, bar_closes(tf, key, &self.g.tz, self.g.market, self.g.extended)));
            }
        }
        let done = h.open.is_some_and(|(_, end)| self.g.close_time(c.bar.time) >= end);
        if done || c.forming {
            // The forming bar runs on a copy of the study, thrown away.
            if done || self.g.live() {
                h.complete();
            }
            let phase = self.g.phase(0);
            run(self, &mut h, done, phase)?;
            ran = true;
        }
        self.higher = Some(h);
        Ok(ran)
    }

    /// Runs the script on a bar.
    fn bar(&mut self, b: Bar, index: usize, new_session: bool) -> Result<(), Error> {
        let g = &mut self.g;
        if g.keep_all
            && let Some(prev) = g.bars.get(0).copied()
        {
            Arc::make_mut(&mut g.all).push(prev);
        }
        g.bars.push(b);
        g.index = index;
        g.bar_no += 1;
        g.new_session = new_session;
        g.ops = 0;
        g.enter_day(b.time);
        if new_session
            && let Some(br) = &mut g.broker
            && !br.fill_bar_started()
        {
            br.new_day();
        }
        // A strategy that only calculates at the close shows nothing on a
        // forming bar until a fill runs it (`calc_on_order_fills`), not the
        // last bar's plots again. A resumed bar keeps its last callback's.
        if g.forming
            && let Some(br) = &g.broker
            && !br.props.calc_on_every_tick
            && !br.fill_bar_started()
        {
            g.out.reset();
        }
        // A forming bar's later updates resume where the last one left off
        // (`resume_fill_bar`), with or without recalculating on fills.
        // `fill_orders_on_standard_ohlc` on a Heikin Ashi chart: orders
        // fill on the bar as it traded; the script still runs on the chart's.
        let fills = match (&g.broker, g.real) {
            (Some(br), Some(r)) if br.props.standard_ohlc && r.time == b.time => r,
            _ => b,
        };
        let path = g.magnified(&fills, self.higher.is_some());
        let result = if g
            .broker
            .as_ref()
            .is_some_and(|br| br.props.calc_on_order_fills || br.fill_bar_started())
        {
            self.fill_bar(index, &fills, path)
        } else {
            if let Some(br) = &mut g.broker {
                match path {
                    Some(path) => br.open_bar_on(index, &fills, &path),
                    None => br.open_bar(index, &fills),
                }
            }
            let result = if g.forming && g.broker.as_ref().is_some_and(|br| !br.props.calc_on_every_tick) {
                Ok(())
            } else {
                self.execute()
            };
            result.map(|()| {
                if let Some(br) = &mut self.g.broker {
                    br.close_bar(&fills);
                }
            })
        };
        if let Err(e) = result {
            let msg = match e {
                Stop::Err(m) => m,
                Stop::Break | Stop::Continue => "break/continue outside a loop.".into(),
            };
            return Err(Error::at(self.g.line as usize, msg));
        }
        self.root.commit(&self.prog.layout, &self.prog.funcs, self.g.bar_no);
        if self.g.heap.wants_gc() {
            self.collect();
        }
        Ok(())
    }

    fn execute(&mut self) -> R<()> {
        self.g.out.reset();
        self.g.pending_alerts.clear();
        let prog = &*self.prog;
        let mut x = X {
            p: prog,
            inputs: &self.inputs,
            srcs: &self.srcs,
            g: &mut self.g,
        };
        x.exec(&prog.root, &mut self.root, None)?;
        // Their text can name any plot, so it's written last.
        for (i, alert) in std::mem::take(&mut self.g.pending_alerts) {
            let message = natives::alert_placeholders(&self.g, &prog.alertconditions[i].message, &prog.plots);
            self.g.alerts.push(Alert { message, ..alert });
        }
        Ok(())
    }

    fn fill_bar(&mut self, index: usize, bar: &Bar, path: Option<Vec<f64>>) -> R<()> {
        let broker = self.g.broker.as_mut().unwrap();
        if !broker.fill_bar_started() {
            match path {
                Some(path) => broker.begin_fill_bar_on(index, bar, path),
                None => broker.begin_fill_bar(index, bar),
            }
        }
        let recalc = broker.props.calc_on_order_fills;
        let ordinary = !self.g.forming || broker.props.calc_on_every_tick;
        self.g.heap.begin_recalculations();
        // The last committed Pine state, saved only on a bar the script can
        // run on more than once: copying it is most of the cost.
        let mut committed: Option<(Frame, Heap)> = None;
        let mut executions = 0;

        // Restore the last committed Pine state while keeping the broker,
        // logs, alerts and intrabar-persistent values from the current bar.
        // `again`: another calculation can follow this one.
        let mut calculate = |study: &mut PineStudy, again: bool| -> R<()> {
            if executions == MAX_FILL_EXECUTIONS {
                return Err(Stop::Err("Too many order fill recalculations on one bar.".into()));
            }
            match &committed {
                Some((frame, heap)) if executions != 0 => {
                    let (layout, funcs) = (&study.prog.layout, &study.prog.funcs);
                    let mut root = frame.clone();
                    root.take_hist(&mut study.root, layout, funcs);
                    let mut refs = Vec::new();
                    root.retain_varip(&study.root, layout, funcs, &mut refs);
                    study.root = root;
                    study.g.heap = heap.rollback(std::mem::take(&mut study.g.heap), &study.prog.types, refs);
                }
                None if executions != 0 => {
                    // Only a calculation that can be followed saves the
                    // state; never carry on from one that should have been
                    // undone.
                    return Err(Stop::Err(
                        "Opentern couldn't recalculate this bar after an order fill.".into(),
                    ));
                }
                None if again => committed = Some((study.root.snapshot(), study.g.heap.clone())),
                _ => {}
            }
            executions += 1;
            study.execute()
        };

        let result = (|| {
            while self.g.broker.as_mut().unwrap().next_bar_fill_group() {
                if recalc {
                    calculate(self, true)?;
                }
            }
            // Keep the ordinary closing calculation after the path's last
            // callback. Orders it fills at the close don't run the script
            // again: TradingView shows the position from the next bar
            // (closing_tick oracle with process_orders_on_close).
            if ordinary {
                calculate(self, false)?;
                let broker = self.g.broker.as_mut().unwrap();
                broker.begin_close_fills();
                while broker.next_bar_fill_group() {}
            }
            let broker = self.g.broker.as_mut().unwrap();
            broker.finish_fill_bar(bar);
            Ok(())
        })();
        self.g.heap.end_recalculations();
        result
    }

    fn carry_from(&mut self, last: &dyn std::any::Any, bar: Option<&Bar>) {
        if let Some(p) = last.downcast_ref::<PineStudy>()
            && Arc::ptr_eq(&p.prog, &self.prog)
        {
            self.root.carry(&p.root, &p.prog.layout, &p.prog.funcs);
            if let Some(bar) = bar
                && p.error.is_none()
                && let (Some(broker), Some(last)) = (&mut self.g.broker, &p.g.broker)
                && (broker.props.calc_on_every_tick || broker.props.calc_on_order_fills)
                // Filling on the traded bars: its fills start again from
                // them (the chart's bars here are Heikin Ashi's).
                && !broker.props.standard_ohlc
                && let Some(previous) = p.g.bars.get(0)
                && previous.time == bar.time
            {
                broker.resume_fill_bar(last, previous, bar);
                if last.props.calc_on_order_fills && !last.props.calc_on_every_tick {
                    // A tick with no new fill still shows the last callback's output.
                    self.g.out.clone_from(&p.g.out);
                }
            }
        }
    }

    fn collect(&mut self) {
        let mut roots = Vec::new();
        self.root.refs(&mut roots);
        self.g.heap.gc(&mut roots.into_iter());
    }
}

impl Study for PineStudy {
    fn step(&mut self, c: &Ctx, o: &mut Out) {
        if self.error.is_some() {
            return;
        }
        let g = &mut self.g;
        // Linked sources line up with the chart's bars, not with a script
        // that runs on a higher timeframe of its own.
        let links: &[(String, Arc<Vec<f64>>)] = if self.higher.is_none() { c.links } else { &[] };
        let same = g.links.len() == links.len()
            && g.links
                .iter()
                .zip(links)
                .all(|(a, b)| a.0 == b.0 && Arc::ptr_eq(&a.1, &b.1));
        if !same {
            g.links = links.to_vec();
        }
        g.link_at = c.index;
        g.chart_time = c.bar.time;
        // A script on a timeframe of its own runs on its own bars.
        if g.keep_all
            && let Some(last) = g.real
        {
            Arc::make_mut(&mut g.all_real).push(last);
        }
        g.real = c.real.copied().filter(|_| self.prog.timeframe.is_none());
        g.main_tf = c.tf;
        g.last_time = c.last_time;
        g.loaded = c.loaded;
        g.whole_history = c.whole_history;
        g.visible = c.visible;
        g.kind = c.about.kind;
        (g.adjusted, g.extended, g.replay) = (c.about.adjusted, c.about.extended, c.about.replay);
        g.now = c.about.now;
        if let Some(br) = &mut g.broker {
            br.span = c.about.trade;
        }
        if c.index == 0 {
            g.first_time = c.bar.time;
        }
        g.count = c.count;
        g.forming = c.forming;
        g.tf = c.tf;
        let wrote = match self.higher_tf(c.tf) {
            None => self.bar(*c.bar, c.index, c.new_session).map(|_| true),
            Some(Ok(tf)) => self.higher_bar(c, tf),
            Some(Err(e)) => Err(Error::at(0, e)),
        };
        let wrote = match wrote {
            Ok(w) => w,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let out = match &self.higher {
            Some(h) if !wrote && self.prog.timeframe_gaps => &OutBuf {
                vals: vec![f64::NAN; h.last.vals.len()],
                ..h.last.clone()
            },
            Some(h) => &h.last,
            None => &self.g.out,
        };
        for (d, v) in o.values.iter_mut().zip(&out.vals) {
            *d = if v.is_infinite() { f64::NAN } else { *v };
        }
        o.colors.copy_from_slice(&out.cols);
        o.raw.copy_from_slice(&out.raw);
        o.auxiliary.copy_from_slice(&out.auxiliary);
        o.fills.copy_from_slice(&out.fill_cols);
        o.fill_raw.copy_from_slice(&out.fill_raw);
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn drawings(&self) -> Option<Drawings> {
        Some(PineStudy::drawings(self))
    }

    fn carry(&mut self, last: &dyn std::any::Any) {
        self.carry_from(last, None);
    }

    fn carry_bar(&mut self, last: &dyn std::any::Any, bar: &Bar) {
        self.carry_from(last, Some(bar));
    }

    fn levels(&self) -> Vec<(f64, Option<u32>)> {
        let mut g = G::scratch(self.prog.env.clone(), self.prog.version);
        let mut f = Frame::new(&Layout::default());
        let mut x = X {
            p: &self.prog,
            inputs: &self.inputs,
            srcs: &self.srcs,
            g: &mut g,
        };
        let mut eval = |e: &E| x.eval(e, &mut f, None).unwrap_or_default();
        self.prog
            .levels
            .iter()
            .map(|(p, c)| (eval(p).f(), c.as_ref().and_then(|c| eval(c).color())))
            .collect()
    }
}
