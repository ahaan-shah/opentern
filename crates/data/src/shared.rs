//! What the charts, comparisons and alerts on one symbol and interval
//! share: one session (`hub::Session`) downloads and streams, and this
//! holds its bars and passes them on to everyone looking.
//!
//! - Each viewer has its own window of the history (`Viewer::from`): one
//!   that scrolls back gets older bars, and the others don't, as a script's
//!   results would change under them.
//! - Whoever joins gets what's in at once, also while the session waits on
//!   a slow network: the lock is never held during a request.
//! - Events are sent under the lock, so a viewer sees its bars before the
//!   ticks on them, and nothing after it left.

use crate::hub::{Event, Out, Status, day_starts};
use crate::resample;
use crate::yahoo::Corporate;
use jiff::tz::TimeZone;
use opentern_core::{Bar, Symbol, Timeframe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

/// A chart, comparison or alert, by its session number.
struct Viewer {
    chart: u64,
    /// The first base bar it has; None until any are in.
    from: Option<i64>,
    /// It was told there's no older history than it has.
    whole: bool,
}

/// How a session's base bars become the ones its viewers get.
pub(crate) struct Shape {
    pub symbol: Symbol,
    pub tf: Timeframe,
    pub base: Timeframe,
    pub tz: TimeZone,
    /// `Provider::whole_history` of the base interval.
    pub whole: bool,
    /// Base bars in a viewer's first window.
    pub first: usize,
}

pub(crate) struct State {
    viewers: Vec<Viewer>,
    /// None until the session knows its source.
    shape: Option<Shape>,
    pub bars: Vec<Bar>,
    /// No older history than `bars` is available.
    pub complete: bool,
    /// Splits and bonus issues (date, ratio), for prices that don't
    /// reflect them yet (`yahoo::split_adjust`).
    pub splits: Vec<(i64, f64)>,
    corporate: Option<Corporate>,
    status: Status,
    /// How often the process had stood still when the bars were downloaded
    /// (`awake::pauses`); None once the connection has been lost.
    loaded: Option<u64>,
    /// The delisted pair it stands in for, and what it shows instead.
    replaced: Option<(Symbol, Symbol)>,
}

impl State {
    /// Where a viewer's window starts in `bars`.
    fn start(&self, v: &Viewer) -> usize {
        v.from.map_or(0, |t| self.bars.partition_point(|b| b.time < t))
    }

    /// The bars from `start` on, on the viewers' interval.
    fn series(&self, start: usize) -> Vec<Bar> {
        let Some(s) = &self.shape else { return Vec::new() };
        let bars = &self.bars[start.min(self.bars.len())..];
        let adjusted = crate::yahoo::split_adjust(bars, &self.splits, &s.tz);
        let bars = adjusted.as_deref().unwrap_or(bars);
        if s.base == s.tf {
            return bars.to_vec();
        }
        let day = day_starts(&s.symbol);
        // Until the source's history ends, the oldest period may lack
        // its first days: leave it out rather than show it wrong. A
        // source that only serves its newest bars ends mid-history.
        let bars = if self.complete && start == 0 && s.whole {
            bars
        } else {
            resample::whole_periods(bars, s.tf, &s.tz, day)
        };
        resample::resample_on(bars, s.tf, &s.tz, day)
    }

    /// The forming bar on the viewers' interval, as `series` ends with it:
    /// a split inside its period counts on the days before it too.
    fn forming(&self, s: &Shape) -> Option<Bar> {
        let day = day_starts(&s.symbol);
        let last = |bars: &[Bar]| resample::resample_last_on(bars, s.tf, &s.tz, day);
        let bar = last(&self.bars)?;
        // (Nearly always none: this runs on every tick. A day to spare for
        // the timezone.)
        let of_it = |&&(date, _): &&(i64, f64)| date > bar.time - 86_400_000;
        let splits: Vec<(i64, f64)> = self.splits.iter().filter(of_it).copied().collect();
        if splits.is_empty() {
            return Some(bar);
        }
        match crate::yahoo::split_adjust(&self.bars, &splits, &s.tz) {
            Some(bars) => last(&bars),
            None => Some(bar),
        }
    }

    /// Adds or replaces a bar, keeping the series sorted. True when it's a
    /// new one at the end.
    pub fn upsert(&mut self, b: Bar) -> bool {
        match self.bars.last() {
            Some(last) if last.time == b.time => {
                *self.bars.last_mut().expect("non-empty") = b;
                false
            }
            Some(last) if last.time > b.time => {
                // An older bar the series lacked (a special session's bar
                // built from the quote) goes in its place.
                match self.bars.binary_search_by_key(&b.time, |x| x.time) {
                    Ok(i) => self.bars[i] = b,
                    Err(i) => self.bars.insert(i, b),
                }
                false
            }
            _ => {
                self.bars.push(b);
                true
            }
        }
    }
}

pub(crate) struct Shared {
    state: Mutex<State>,
    /// Someone joined while the source wasn't answering: the session tries
    /// again now, as a session of its own would have.
    retry: AtomicBool,
    out: Out,
}

impl Shared {
    pub fn new(charts: &[u64], out: Out) -> Shared {
        let s = Shared {
            state: Mutex::new(State {
                viewers: charts
                    .iter()
                    .map(|&chart| Viewer {
                        chart,
                        from: None,
                        whole: false,
                    })
                    .collect(),
                shape: None,
                bars: Vec::new(),
                complete: false,
                splits: Vec::new(),
                corporate: None,
                status: Status::Loading,
                loaded: None,
                replaced: None,
            }),
            retry: AtomicBool::new(false),
            out,
        };
        s.status(Status::Loading);
        s
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn has(&self, chart: u64) -> bool {
        self.lock().viewers.iter().any(|v| v.chart == chart)
    }

    /// Adds a viewer and gives it what's in: the newest bars, as many as a
    /// session of its own would start with, and all that's known besides.
    pub fn join(&self, chart: u64) {
        let mut st = self.lock();
        let first = st.shape.as_ref().map_or(usize::MAX, |s| s.first);
        let start = st.bars.len().saturating_sub(first);
        let from = st.bars.get(start).map(|b| b.time);
        let whole = st.complete && start == 0 && !st.bars.is_empty();
        st.viewers.push(Viewer { chart, from, whole });
        if let Some((from, to)) = st.replaced.clone() {
            self.out.send(Event::Replaced { from, to });
        }
        if !st.bars.is_empty() {
            self.out.send(Event::Bars {
                chart,
                bars: st.series(start),
                complete: whole,
            });
        }
        if let Some(corporate) = st.corporate.clone() {
            self.out.send(Event::Corporate { chart, corporate });
        }
        if matches!(st.status, Status::Offline(_) | Status::Error(_)) {
            self.retry.store(true, Ordering::Release);
        }
        let pauses = st.loaded;
        self.out.send(Event::Loaded { chart, pauses });
        let status = st.status.clone();
        self.out.send(Event::Status { chart, status });
    }

    /// Nothing is sent to `chart` from here on. True when it was the last.
    pub fn leave(&self, chart: u64) -> bool {
        let mut st = self.lock();
        st.viewers.retain(|v| v.chart != chart);
        st.viewers.is_empty()
    }

    /// Whether any chart still shows this.
    pub fn watched(&self) -> bool {
        !self.lock().viewers.is_empty()
    }

    /// Everyone out (the session stops); who they were.
    pub fn empty(&self) -> Vec<u64> {
        std::mem::take(&mut self.lock().viewers)
            .into_iter()
            .map(|v| v.chart)
            .collect()
    }

    /// Whether to try again without waiting any longer; asking clears it.
    pub fn retry(&self) -> bool {
        self.retry.swap(false, Ordering::AcqRel)
    }

    pub fn shape(&self, shape: Shape) {
        self.lock().shape = Some(shape);
    }

    pub fn replaced(&self, from: Symbol, to: Symbol) {
        self.lock().replaced = Some((from, to));
    }

    /// The bars are all in, as of `pauses` (`awake::pauses`).
    pub fn loaded(&self, pauses: u64) {
        let mut st = self.lock();
        st.loaded = Some(pauses);
        for v in &st.viewers {
            self.out.send(Event::Loaded {
                chart: v.chart,
                pauses: st.loaded,
            });
        }
    }

    /// The bars lack some.
    pub fn hole(&self) {
        let mut st = self.lock();
        st.loaded = None;
        for v in &st.viewers {
            self.out.send(Event::Loaded {
                chart: v.chart,
                pauses: None,
            });
        }
    }

    pub fn status(&self, status: Status) {
        let mut st = self.lock();
        if status != Status::Live {
            st.loaded = None;
        }
        for v in &st.viewers {
            self.out.send(Event::Status {
                chart: v.chart,
                status: status.clone(),
            });
        }
        st.status = status;
    }

    /// Something only this viewer asked for didn't come.
    pub fn status_of(&self, chart: u64, status: Status) {
        let st = self.lock();
        if st.viewers.iter().any(|v| v.chart == chart) {
            self.out.send(Event::Status { chart, status });
        }
    }

    pub fn corporate(&self, corporate: Corporate) {
        let mut st = self.lock();
        for v in &st.viewers {
            self.out.send(Event::Corporate {
                chart: v.chart,
                corporate: corporate.clone(),
            });
        }
        st.corporate = Some(corporate);
    }

    /// Sends everyone their bars again.
    pub fn publish(&self, st: &mut State) {
        let oldest = st.bars.first().map(|b| b.time);
        // Most look at the same window: worked out once.
        let mut made: Option<(usize, Vec<Bar>)> = None;
        for i in 0..st.viewers.len() {
            let start = st.start(&st.viewers[i]);
            // From the first bar there is: its window starts there, so
            // bars another viewer loads before it stay out.
            if start == 0 {
                st.viewers[i].from = oldest;
            }
            let bars = match &made {
                Some((s, bars)) if *s == start => bars.clone(),
                _ => {
                    let bars = st.series(start);
                    if i + 1 < st.viewers.len() {
                        made = Some((start, bars.clone()));
                    }
                    bars
                }
            };
            let complete = st.complete && start == 0;
            st.viewers[i].whole = complete;
            self.out.send(Event::Bars {
                chart: st.viewers[i].chart,
                bars,
                complete,
            });
        }
    }

    /// The viewers with nothing to show though there are bars: a listing's
    /// few days don't fill one week.
    pub fn blank(&self) -> Vec<u64> {
        let st = self.lock();
        if st.bars.is_empty() || st.shape.as_ref().is_none_or(|s| s.base == s.tf) {
            return Vec::new();
        }
        st.viewers
            .iter()
            .filter(|v| st.series(st.start(v)).is_empty())
            .map(|v| v.chart)
            .collect()
    }

    /// How many loaded bars are older than `chart`'s window; None when it
    /// left, has no bars, or knows it has the whole history.
    pub fn before(&self, chart: u64) -> Option<usize> {
        let mut st = self.lock();
        let oldest = st.bars.first().map(|b| b.time);
        let i = st.viewers.iter().position(|v| v.chart == chart)?;
        let start = st.start(&st.viewers[i]);
        // (What's loaded next goes before its window.)
        if start == 0 {
            st.viewers[i].from = oldest;
        }
        (!st.bars.is_empty() && !st.viewers[i].whole).then_some(start)
    }

    /// Moves `chart`'s window back by up to `n` base bars, and sends it
    /// when that changed anything (or there turned out to be no more).
    pub fn reach_back(&self, chart: u64, n: usize) {
        let mut st = self.lock();
        let Some(i) = st.viewers.iter().position(|v| v.chart == chart) else {
            return;
        };
        let was = st.start(&st.viewers[i]);
        let start = was.saturating_sub(n);
        let complete = st.complete && start == 0;
        if start == was && !complete {
            return;
        }
        st.viewers[i].from = st.bars.get(start).map(|b| b.time);
        st.viewers[i].whole = complete;
        self.out.send(Event::Bars {
            chart,
            bars: st.series(start),
            complete,
        });
    }

    /// The forming bar moved: tells everyone. `b` is already in.
    pub fn tick(&self, st: &mut State, b: Bar) {
        // (The very first bars can come from the stream.)
        let oldest = st.bars.first().map(|b| b.time);
        for v in st.viewers.iter_mut().filter(|v| v.from.is_none()) {
            v.from = oldest;
        }
        let Some(s) = &st.shape else { return };
        let bar = if s.base == s.tf { Some(b) } else { st.forming(s) };
        if let Some(bar) = bar {
            for v in &st.viewers {
                self.out.send(Event::Tick { chart: v.chart, bar });
            }
        }
    }
}
