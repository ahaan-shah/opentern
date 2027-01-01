//! The Strategy Lab tab: the quant tools (`opentern_engine::quant`) on the
//! chart's strategy. Optimize (grid, random or Bayesian, as a list or a
//! heatmap), Walk-forward, Monte Carlo and Portfolio (one strategy on a
//! watchlist or preset). Long runs go to a background thread (which fans
//! out on rayon) with a progress bar and Stop; the UI never waits.
//!
//! Strategies are rerun headlessly from the chart study's own factory, so
//! any in-process language (Pine, Luau, JS) works. Python strategies run in
//! their own process and aren't rerun here.

use crate::app::App;
use crate::claude::cursor;
use crate::i18n::{msg, nt, tr, trf, trm};
use crate::icons::ph;
use crate::shell::small_button;
use crate::strategy::{Fmt, closed_broker, kpi, num, pct, table, time_text, tone};
use crate::theme::{self, Theme};
use crate::tip::Tip;
use egui::{Align, Align2, Color32, CornerRadius, Layout, Rect, Sense, Stroke, Ui, pos2, vec2};
use opentern_core::{Bar, Symbol, Timeframe};
use opentern_engine::Broker;
use opentern_engine::quant::montecarlo::{McResult, McSetup, Resample};
use opentern_engine::quant::optimize::{self, Method, Outcome, Setup};
use opentern_engine::quant::portfolio::{self, PortfolioResult};
use opentern_engine::quant::walkforward::{self, WalkResult, WalkSetup};
use opentern_engine::quant::{Objective, PValue, Param, Progress, Range, export};
use opentern_pine::Want;
use opentern_series::study::{Factory, InputKind, Inputs, Instance, Meta, Source, Value, within};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// How wide a run's progress is.
const PROGRESS: f32 = 120.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Optimize,
    WalkForward,
    MonteCarlo,
    Portfolio,
}

impl Mode {
    const ALL: [Mode; 4] = [Mode::Optimize, Mode::WalkForward, Mode::MonteCarlo, Mode::Portfolio];

    fn title(self) -> &'static str {
        match self {
            Mode::Optimize => nt!("Optimize"),
            Mode::WalkForward => nt!("Walk-forward"),
            Mode::MonteCarlo => nt!("Monte Carlo"),
            Mode::Portfolio => nt!("Portfolio"),
        }
    }

    fn file(self) -> &'static str {
        match self {
            Mode::Optimize => "optimizer",
            Mode::WalkForward => "walk-forward",
            Mode::MonteCarlo => "monte carlo",
            Mode::Portfolio => "portfolio",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MethodKind {
    #[default]
    Grid,
    Random,
    Bayesian,
}

/// One input in the parameter table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamRow {
    pub id: String,
    pub title: String,
    pub on: bool,
    pub range: Range,
}

/// Saved between launches (settings key `lab`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LabSetup {
    pub mode: Mode,
    pub method: MethodKind,
    pub trials: usize,
    pub objective: Objective,
    pub min_trades: usize,
    pub in_sample: usize,
    pub out_sample: usize,
    pub anchored: bool,
    pub mc: McSetup,
    pub universe: crate::universe::Universe,
    pub port_bars: usize,
    /// Parameter tables by study id (`pine:file.pine`, …).
    pub params: HashMap<String, Vec<ParamRow>>,
}

impl Default for LabSetup {
    fn default() -> Self {
        LabSetup {
            mode: Mode::Optimize,
            method: MethodKind::Grid,
            trials: 150,
            objective: Objective::NetProfit,
            min_trades: 1,
            in_sample: 500,
            out_sample: 100,
            anchored: false,
            mc: McSetup::default(),
            universe: Default::default(),
            port_bars: 2000,
            params: HashMap::new(),
        }
    }
}

enum Done {
    Opt(Result<(Setup, Outcome), String>),
    Walk(Result<(Setup, WalkResult), String>),
    Mc(Result<McResult, String>),
    Port(PortDone),
}

/// The result, and why any symbols are left out.
type PortDone = Result<(PortfolioResult, Vec<String>), String>;

struct Job {
    progress: Arc<Progress>,
    rx: Receiver<Done>,
    started: Instant,
    /// Where a portfolio run gets the bars its scripts read: its fetches'
    /// numbers start here.
    series: Option<(u64, Sender<Answer>)>,
}

/// A fetch's number and what came of it.
type Answer = (u64, Result<Vec<Bar>, String>);

/// Bars being fetched for a portfolio run.
struct PortFetch {
    seq_base: u64,
    tf: Timeframe,
    want: Vec<Symbol>,
    got: Vec<(Symbol, Result<Vec<Bar>, String>)>,
    target: Target,
    capital: f64,
}

/// A portfolio run's fetches: up to this many symbols, then the series
/// their scripts read, 10,000 in all.
const PORT_SERIES: u64 = 5_000;
const PORT_FETCHES: u64 = 10_000;
/// Symbols whose own series are held at a time: a script may read 200,000
/// shorter bars of each.
const PORT_BATCH: usize = 16;
/// No answer for this long: what's still out counts as not loaded.
const PORT_PATIENCE: Duration = Duration::from_secs(300);

/// A symbol of a portfolio run whose script reads more than its bars.
struct PortLeg {
    symbol: Symbol,
    bars: Vec<Bar>,
    meta: &'static Meta,
    factory: Factory,
    /// What it reads or could use (`PineStudy::wanted`, `older`, …).
    reads: Vec<Want>,
}

/// A symbol after a run on its own bars.
type LegFirst = (PortLeg, Result<Broker, String>);

/// The series a portfolio run's scripts read, fetched once each.
struct PortSeries {
    hub: crossbeam_channel::Sender<opentern_data::Request>,
    answers: Receiver<Answer>,
    /// The store the scripts read.
    feeds: opentern_pine::Feeds,
    /// Symbols a script may mean by a bare ticker.
    known: Vec<Symbol>,
    /// The bars asked for, by series.
    asked: HashMap<String, usize>,
    next: u64,
    last: u64,
    tf: Timeframe,
}

impl PortSeries {
    /// The longest history any of `legs` needs of each series it reads.
    fn needs(&self, legs: &[PortLeg]) -> HashMap<String, (Want, usize)> {
        let mut out: HashMap<String, (Want, usize)> = HashMap::new();
        for leg in legs {
            for w in &leg.reads {
                let n = crate::feeds::bars_needed(&leg.bars, self.tf, w.tf);
                let e = out.entry(w.key()).or_insert_with(|| (w.clone(), 0));
                e.1 = e.1.max(n);
            }
        }
        out
    }

    /// Whether `leg` reads something that hasn't been asked for.
    fn lacks(&self, leg: &PortLeg) -> bool {
        leg.reads.iter().any(|w| !self.asked.contains_key(&w.key()))
    }

    /// Fetches what `legs` read and isn't in, as far back as `most` has it,
    /// and waits for it. False when the run was stopped.
    fn load(&mut self, legs: &[PortLeg], most: &HashMap<String, (Want, usize)>, p: &Progress) -> bool {
        let mut due: HashMap<u64, String> = HashMap::new();
        for (key, (w, n)) in self.needs(legs) {
            let n = most.get(&key).map_or(n, |m| m.1.max(n));
            if self.asked.get(&key).is_some_and(|had| had + crate::feeds::SHORT >= n) || self.next >= self.last {
                continue;
            }
            let own = legs.iter().map(|l| l.symbol.clone());
            let sent = self.hub.send(opentern_data::Request::Fetch {
                seq: self.next,
                symbol: crate::feeds::resolve(&w.symbol, self.known.iter().cloned().chain(own)),
                tf: w.tf,
                count: n,
                like: crate::feeds::like_of(w.cut),
            });
            self.asked.insert(key.clone(), n);
            if sent.is_ok() {
                due.insert(self.next, key);
            }
            self.next += 1;
        }
        let mut heard = Instant::now();
        while !due.is_empty() && heard.elapsed() < PORT_PATIENCE {
            if p.cancelled() {
                return false;
            }
            match self.answers.recv_timeout(Duration::from_millis(100)) {
                Ok((seq, bars)) => {
                    heard = Instant::now();
                    if let (Some(key), Ok(bars)) = (due.remove(&seq), bars)
                        && !bars.is_empty()
                    {
                        let mut feeds = self.feeds.write().unwrap_or_else(|e| e.into_inner());
                        feeds.insert(key, Arc::new(bars));
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                // (The app is closing.)
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return false,
            }
        }
        true
    }

    /// Lets go of what only the `done` symbols read.
    fn forget(&mut self, done: HashMap<String, (Want, usize)>, rest: &[PortLeg]) {
        let kept = self.needs(rest);
        let mut feeds = self.feeds.write().unwrap_or_else(|e| e.into_inner());
        for key in done.into_keys().filter(|k| !kept.contains_key(k)) {
            feeds.remove(&key);
            self.asked.remove(&key);
        }
    }
}

/// A portfolio leg's run on its own: its broker, and what its script reads
/// that isn't there (`Err`: it can't do without some of it).
fn run_leg(leg: &mut PortLeg, inputs: &Inputs, tf: Timeframe, trade: Option<(i64, i64)>) -> Result<Broker, String> {
    let sym = &leg.symbol;
    let tz = jiff::tz::TimeZone::get(&sym.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
    let ins = inputs.normalized(leg.meta);
    let forming_at = crate::strategy::last_bar_forming(sym, tf, &leg.bars, false)
        .then(|| leg.bars.last().map(|b| b.time))
        .flatten();
    let lent = Lent {
        about: opentern_series::study::About {
            trade,
            ..Default::default()
        },
        ..Default::default()
    };
    let (inst, b) = run_instance(leg.meta, &ins, &leg.factory, &lent, &leg.bars, tf, &tz, forming_at)
        .ok_or(nt!("The script failed on this symbol."))?;
    let missed = missed_bars(inst.latest_state(), &sym.id, tf);
    leg.reads = reads(inst.latest_state(), &sym.id, tf);
    if trade.is_some() && b.window(&leg.bars).is_empty() {
        return Err(nt!("No candles in these dates.").into());
    }
    if missed {
        return Err(nt!("The bars its script reads couldn't be loaded.").into());
    }
    Ok(b)
}

/// Runs every symbol of a portfolio, loading what the scripts read besides
/// each symbol's own bars (another symbol's, another interval's): a first
/// run says what that is.
fn run_portfolio(f: PortFetch, mut series: PortSeries, p: &Progress) -> Done {
    use rayon::prelude::*;
    let n = f.got.len();
    p.add_total(n);
    let build = f.target.build.clone().expect("checked");
    let extra = serde_json::json!({ "initial_capital": f.capital / n as f64 });
    let inputs = &f.target.inputs;
    let stopped = || LegRun::Err(nt!("Stopped.").into());
    let mut runs: Vec<(Symbol, LegRun)> = Vec::new();
    let mut waiting: Vec<PortLeg> = Vec::new();
    let first: Vec<(Symbol, Result<LegFirst, String>)> = f
        .got
        .into_par_iter()
        .map(|(sym, bars)| {
            let r = bars.and_then(|bars| {
                if p.cancelled() {
                    return Err(nt!("Stopped.").into());
                }
                let (meta, factory) = build(&sym, &extra)?;
                let mut leg = PortLeg {
                    symbol: sym.clone(),
                    bars,
                    meta,
                    factory,
                    reads: Vec::new(),
                };
                let r = run_leg(&mut leg, inputs, f.tf, f.target.lent.about.trade);
                Ok((leg, r))
            });
            (sym, r)
        })
        .collect();
    for (sym, r) in first {
        match r {
            Ok((leg, _)) if !leg.reads.is_empty() => waiting.push(leg),
            Ok((leg, r)) => {
                p.tick();
                runs.push((sym, r.map(|b| (leg.bars, b))));
            }
            Err(e) => {
                p.tick();
                runs.push((sym, Err(e)));
            }
        }
    }
    // A few symbols at a time, so what only they read can go again.
    let most = series.needs(&waiting);
    while !waiting.is_empty() {
        let mut batch: Vec<PortLeg> = waiting.drain(..waiting.len().min(PORT_BATCH)).collect();
        let mut done = HashMap::new();
        while !batch.is_empty() {
            if !series.load(&batch, &most, p) || p.cancelled() {
                for leg in batch.drain(..).chain(waiting.drain(..)) {
                    p.tick();
                    runs.push((leg.symbol, stopped()));
                }
                break;
            }
            let ran: Vec<LegFirst> = std::mem::take(&mut batch)
                .into_par_iter()
                .map(|mut leg| {
                    let r = run_leg(&mut leg, inputs, f.tf, f.target.lent.about.trade);
                    (leg, r)
                })
                .collect();
            for (leg, r) in ran {
                // With the first series in, it may ask for more.
                if series.lacks(&leg) && series.next < series.last {
                    batch.push(leg);
                    continue;
                }
                done.extend(series.needs(std::slice::from_ref(&leg)));
                p.tick();
                runs.push((leg.symbol, r.map(|b| (leg.bars, b))));
            }
        }
        series.forget(done, &waiting);
    }
    let mut errors = Vec::new();
    let ok: Vec<(String, Vec<Bar>, Broker)> = runs
        .into_iter()
        .filter_map(|(s, r)| match r {
            Ok((bars, b)) => Some((s.ticker().to_string(), bars, b)),
            Err(e) => {
                errors.push(format!("{}: {e}", s.ticker()));
                None
            }
        })
        .collect();
    if ok.is_empty() {
        return Done::Port(Err(nt!("No symbol could be tested.").into()));
    }
    let legs: Vec<portfolio::Leg> = ok
        .iter()
        .map(|(s, bars, b)| portfolio::Leg {
            symbol: s.clone(),
            bars,
            broker: b,
        })
        .collect();
    Done::Port(Ok((portfolio::combine(&legs), errors)))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum OptView {
    #[default]
    List,
    Heatmap,
}

/// The tab's state.
#[derive(Default)]
pub struct Lab {
    pub setup: LabSetup,
    loaded: bool,
    job: Option<Job>,
    fetch: Option<PortFetch>,
    runs: u64,
    pub status: String,
    opt: Option<(Setup, Outcome, u64)>,
    walk: Option<(Setup, WalkResult)>,
    mc: Option<McResult>,
    port: Option<PortfolioResult>,
    port_errors: Vec<String>,
    view: OptView,
    heat: (usize, usize),
    selected: Option<usize>,
    /// The study the running optimization is for.
    pending_uid: u64,
    /// For stills: run once the strategy is on the chart.
    autorun: bool,
    /// Height of the results area (charts size to it).
    view_h: f32,
}

/// A symbol's bars and its strategy run, or why it couldn't run.
type LegRun = Result<(Vec<Bar>, Broker), String>;

/// How to build the strategy: on the chart (its factory), or compiled
/// afresh for another symbol (with properties overridden).
pub(crate) type Build =
    Arc<dyn Fn(&Symbol, &serde_json::Value) -> Result<(&'static Meta, Factory), String> + Send + Sync>;

/// What the chart lends a study's run besides its bars, so a run here gives
/// what the Strategy Report shows.
#[derive(Clone, Default)]
struct Lent {
    /// The chart's bars: the rest has a value for each.
    on: Arc<Vec<Bar>>,
    /// The lines it reads from other indicators.
    links: opentern_series::study::Links,
    /// The bars as they traded, on a Heikin Ashi chart.
    real: Option<Arc<Vec<Bar>>>,
    /// What a script is told of the chart's bars.
    about: opentern_series::study::About,
    /// Whose trading days its sessions are.
    market: opentern_core::calendar::Market,
}

impl Lent {
    /// Lends `inst` the part that goes with `bars`, a stretch of `on`.
    fn lend(&self, inst: &mut Instance, bars: &[Bar]) {
        inst.set_about(self.about);
        let Some(first) = bars.first().filter(|_| !self.links.is_empty() || self.real.is_some()) else {
            return;
        };
        // (Renko and the like have several bars at one time.)
        let mut from = self.on.partition_point(|b| b.time < first.time);
        while self.on.get(from).is_some_and(|b| b.time == first.time && b != first) {
            from += 1;
        }
        fn cut<T: Clone>(v: &Arc<Vec<T>>, from: usize, n: usize) -> Arc<Vec<T>> {
            if from == 0 && v.len() == n {
                return v.clone();
            }
            Arc::new(v.iter().skip(from).take(n).cloned().collect())
        }
        let n = bars.len();
        inst.set_links(self.links.iter().map(|(id, v)| (id.clone(), cut(v, from, n))).collect());
        inst.set_real(self.real.as_ref().map(|r| cut(r, from, n)));
    }
}

#[derive(Clone)]
struct Target {
    uid: u64,
    meta: &'static Meta,
    inputs: Inputs,
    factory: Factory,
    build: Option<Build>,
    /// Where scripts compiled by `build` look for other series.
    feeds: opentern_pine::Feeds,
    lent: Lent,
    tf: Timeframe,
    /// The exchange's time zone: its trading days.
    tz: jiff::tz::TimeZone,
    /// The chart's forming bar's time, so a run ending there uses the
    /// Strategy Report's forming-bar projection.
    forming_at: Option<i64>,
    /// The bars before its dates, or before a walk-forward window, it warms
    /// up on.
    lead: usize,
}

fn to_value(spec: Option<&InputKind>, v: &PValue) -> Value {
    match (spec, v) {
        (Some(InputKind::Float { .. } | InputKind::Price { .. }), PValue::Int(x)) => Value::Float(*x as f64),
        (_, PValue::Int(x)) => Value::Int(*x),
        (_, PValue::Float(x)) => Value::Float(*x),
        (_, PValue::Bool(x)) => Value::Bool(*x),
        (_, PValue::Text(s)) => Value::Text(s.clone()),
    }
}

/// `base` with `values` set for `params`.
fn inputs_with(meta: &Meta, base: &Inputs, params: &[Param], values: &[PValue]) -> Inputs {
    let mut ins = base.clone();
    for (p, v) in params.iter().zip(values) {
        ins.set(&p.id, to_value(meta.input(&p.id).map(|s| &s.kind), v));
    }
    ins
}

/// How many of `symbol`'s `tf` bars go back to `from`, and the ones before
/// it to warm up on: by its market's own hours, so a source isn't asked for
/// more than that.
fn bars_since(symbol: &Symbol, tf: Timeframe, from: i64, warm: usize) -> usize {
    use jiff::ToSpan;
    use opentern_core::calendar::{self, Market};
    const DAY: i64 = 86_400_000;
    let m = Market::of(symbol);
    let now = jiff::Timestamp::now();
    let days = ((now.as_millisecond() - from) / DAY).clamp(1, 366 * 200) + 1;
    // Its open hours over the last four weeks.
    let today = now.to_zoned(jiff::tz::TimeZone::UTC).date();
    let open: Vec<i64> = (0..28)
        .flat_map(|d| calendar::windows_on(m, today.saturating_sub(d.days())))
        .map(|(a, b)| b - a)
        .collect();
    let n = match tf.millis().filter(|_| tf.is_intraday()) {
        Some(ms) if open.is_empty() => days * DAY / ms.max(1),
        // (A bar cut short by the close is one too.)
        Some(ms) => open.iter().map(|o| (o + ms - 1) / ms.max(1)).sum::<i64>() * days / 28,
        None => days * DAY / tf.millis().unwrap_or(28 * DAY).max(DAY),
    };
    n as usize + n as usize / 20 + warm
}

/// Runs the study on `bars` and returns its broker.
#[allow(clippy::too_many_arguments)]
fn run_study(
    meta: &'static Meta,
    inputs: &Inputs,
    factory: &Factory,
    lent: &Lent,
    bars: &[Bar],
    tf: Timeframe,
    tz: &jiff::tz::TimeZone,
    forming_at: Option<i64>,
) -> Option<Broker> {
    run_instance(meta, inputs, factory, lent, bars, tf, tz, forming_at).map(|(_, b)| b)
}

/// [`run_study`] with the study as the run left it.
#[allow(clippy::too_many_arguments)]
fn run_instance(
    meta: &'static Meta,
    inputs: &Inputs,
    factory: &Factory,
    lent: &Lent,
    bars: &[Bar],
    tf: Timeframe,
    tz: &jiff::tz::TimeZone,
    forming_at: Option<i64>,
) -> Option<(Instance, Broker)> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut inst = Instance::with_factory(meta, inputs, factory.clone());
        lent.lend(&mut inst, bars);
        let sess = opentern_series::study::sessions_from(bars, tf, tz, lent.market);
        let forming = forming_at.is_some() && bars.last().map(|b| b.time) == forming_at;
        inst.recompute_with_last(bars, &sess, tf, forming);
        let broker = closed_broker(&inst, bars, forming)?;
        Some((inst, broker))
    }))
    .ok()
    .flatten()
}

fn pine(state: Option<&dyn std::any::Any>) -> Option<&opentern_pine::PineStudy> {
    state.and_then(|s| s.downcast_ref())
}

/// The shorter bars of its own the bar magnifier reads: they only make
/// fills finer, and a portfolio run doesn't load them.
fn finer(p: &opentern_pine::PineStudy, tf: Timeframe) -> Option<Timeframe> {
    p.broker()
        .filter(|b| b.props.magnifier)
        .and_then(|_| opentern_engine::magnifier_tf(tf))
}

/// Whether a run read bars it didn't get: another symbol's, or shorter ones.
fn missed_bars(state: Option<&dyn std::any::Any>, own: &str, tf: Timeframe) -> bool {
    pine(state).is_some_and(|p| {
        let finer = finer(p, tf);
        p.wanted().iter().any(|w| !(w.symbol == own && Some(w.tf) == finer))
    })
}

/// The series a run's script reads besides the bars it runs on, or could
/// use, there or not.
fn reads(state: Option<&dyn std::any::Any>, own: &str, tf: Timeframe) -> Vec<Want> {
    let Some(p) = pine(state) else { return Vec::new() };
    let finer = finer(p, tf);
    let mut out: Vec<Want> = Vec::new();
    for w in p.wanted().iter().chain(p.read_feeds()).chain(p.older()) {
        if !(w.symbol == own && Some(w.tf) == finer) && !out.contains(w) {
            out.push(w.clone());
        }
    }
    out
}

/// A sensible starting range for an input.
fn default_row(spec: &opentern_series::study::InputSpec) -> Option<ParamRow> {
    let range = match (&spec.kind, &spec.default) {
        (InputKind::Int { min, max, .. }, d) => {
            let d = match d {
                Value::Int(v) => *v,
                Value::Float(v) => *v as i64,
                _ => 10,
            };
            let (from, to) = if d > 0 { ((d / 2).max(1), d * 2) } else { (0, 10) };
            let (from, to) = (within(from, *min, *max), within(to, *min, *max));
            Range::Int {
                from,
                to,
                step: ((to - from) / 10).max(1),
            }
        }
        (InputKind::Float { min, max, step } | InputKind::Price { min, max, step }, d) => {
            let d = match d {
                Value::Float(v) => *v,
                Value::Int(v) => *v as f64,
                _ => 1.0,
            };
            let (from, to) = if d != 0.0 { (d / 2.0, d * 2.0) } else { (0.0, 1.0) };
            let (from, to) = (within(from.min(to), *min, *max), within(from.max(to), *min, *max));
            let raw = (to - from) / 10.0;
            let mag = 10f64.powf(raw.abs().max(1e-9).log10().floor());
            let st = ((raw / mag).round().max(1.0) * mag).max(*step);
            Range::Float { from, to, step: st }
        }
        (InputKind::Bool, _) => Range::Bool,
        (
            InputKind::Choice(opts)
            | InputKind::NumericChoice { options: opts, .. }
            | InputKind::Timeframe {
                options: Some(opts), ..
            }
            | InputKind::Session { options: Some(opts) },
            _,
        ) => Range::Choice(opts.iter().map(|s| s.to_string()).collect()),
        (InputKind::Source, _) => Range::Choice(Source::ALL.iter().map(|s| s.name().to_string()).collect()),
        _ => return None,
    };
    Some(ParamRow {
        id: spec.id.to_string(),
        title: spec.title.to_string(),
        on: false,
        range,
    })
}

fn safe_name(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

const STILL_LOADING: &str = nt!("The strategy's history is still loading.");

impl App {
    fn lab_load(&mut self) {
        if self.lab.loaded {
            return;
        }
        self.lab.loaded = true;
        if let Some(s) = self
            .store
            .value("lab")
            .and_then(|j| serde_json::from_str::<LabSetup>(&j).ok())
        {
            self.lab.setup = s;
        }
    }

    fn lab_save(&mut self) {
        if let Ok(j) = serde_json::to_string(&self.lab.setup) {
            self.save_value("lab", &j);
        }
    }

    /// The strategy the lab works on: the one picked in the report.
    fn lab_target(&self) -> Result<Target, String> {
        let Some(run) = self.strategies.current() else {
            return Err(
                nt!("Add a strategy to the chart first. A strategy is a script that starts with strategy(…).").into(),
            );
        };
        let study = self
            .chart
            .studies
            .iter()
            .find(|s| s.uid == run.uid)
            .ok_or(nt!("The strategy isn't on the chart any more."))?;
        let Some(factory) = study.inst.factory() else {
            return Err(
                nt!("Python strategies run in their own process, so the lab can't rerun them yet. Pine, Luau and JavaScript strategies work.")
                    .into(),
            );
        };
        let script = self.scripts.iter().find(|r| r.uid == Some(run.uid));
        let feeds = opentern_pine::Feeds::default();
        let build = script.and_then(|s| self.strategy_builder(s, &feeds));
        Ok(Target {
            uid: run.uid,
            meta: study.inst.meta,
            inputs: study.inst.inputs.clone(),
            factory,
            build,
            feeds,
            lent: {
                let (links, real) = self.chart.lent_to(run.uid);
                Lent {
                    on: Arc::new(self.chart.bars.clone()),
                    links,
                    real,
                    about: opentern_series::study::About {
                        trade: study.trade,
                        ..self.chart.about()
                    },
                    market: opentern_core::calendar::Market::of(&self.chart.symbol),
                }
            },
            tf: self.chart.tf,
            tz: self.chart.sym_tz.clone(),
            forming_at: self
                .chart
                .last_forming()
                .then(|| self.chart.bars.last().map(|b| b.time))
                .flatten(),
            lead: crate::chart::range::lead(study),
        })
    }

    /// Compiles a script for another symbol with properties overridden
    /// (portfolio runs), whatever its language.
    /// Pine scripts read other series from `feeds`.
    fn strategy_builder(&self, run: &crate::scripting::ScriptRun, feeds: &opentern_pine::Feeds) -> Option<Build> {
        let src = std::fs::read_to_string(self.scripts_dir().join(&run.file)).ok()?;
        let file = run.file.clone();
        let over = self.strategy_overrides(&file);
        match run.lang {
            crate::scripting::Lang::Pine => {
                let libraries = self.pine_env_for(&self.chart.symbol).libraries;
                let envs: Arc<dyn Fn(&Symbol) -> opentern_pine::Env + Send + Sync> = {
                    let (libs, feeds) = (libraries.clone(), feeds.clone());
                    Arc::new(move |s: &Symbol| {
                        let mut e = crate::pine_host::env_of(s);
                        e.libraries = libs.clone();
                        e.feeds = feeds.clone();
                        e
                    })
                };
                Some(Arc::new(move |s: &Symbol, extra: &serde_json::Value| {
                    let script = opentern_pine::compile(&src, &file, envs(s)).map_err(|e| e.to_string())?;
                    let script = script.with_props(&opentern_engine::merge_json(&over, extra));
                    Ok((script.meta(), script.factory()))
                }))
            }
            _ => crate::scripting::other_builder(run.lang, src, file, over),
        }
    }

    /// The mode picked and the inputs it varies, for the agent's cursor.
    pub(crate) fn lab_mode(&self) -> u8 {
        self.lab.setup.mode as u8
    }

    /// The ids of the inputs it can vary.
    pub(crate) fn lab_inputs(&mut self) -> Vec<String> {
        match self.lab_target() {
            Ok(t) => self.lab_params(t.meta).iter().map(|r| r.id.to_string()).collect(),
            Err(_) => Vec::new(),
        }
    }

    /// The inputs it can vary, as the table has them.
    pub(crate) fn lab_rows(&mut self) -> Vec<ParamRow> {
        match self.lab_target() {
            Ok(t) => self.lab_params(t.meta).clone(),
            Err(_) => Vec::new(),
        }
    }

    /// Keeps the parameter table in step with the strategy's inputs.
    fn lab_params(&mut self, meta: &'static Meta) -> &mut Vec<ParamRow> {
        let fresh: Vec<ParamRow> = meta.inputs.iter().filter_map(default_row).collect();
        let rows = self.lab.setup.params.entry(meta.id.to_string()).or_default();
        let same = rows.len() == fresh.len() && rows.iter().zip(&fresh).all(|(a, b)| a.id == b.id);
        if !same {
            let old = std::mem::take(rows);
            *rows = fresh
                .into_iter()
                .map(|f| old.iter().find(|o| o.id == f.id).cloned().unwrap_or(f))
                .collect();
        }
        rows
    }

    fn lab_opt_setup(&mut self, meta: &'static Meta) -> Setup {
        let s = self.lab.setup.clone();
        let params = self
            .lab_params(meta)
            .iter()
            .filter(|r| r.on)
            .map(|r| Param {
                id: r.id.clone(),
                title: r.title.clone(),
                range: r.range.clone(),
            })
            .collect();
        Setup {
            params,
            method: match s.method {
                MethodKind::Grid => Method::Grid,
                MethodKind::Random => Method::Random { trials: s.trials },
                MethodKind::Bayesian => Method::Bayesian { trials: s.trials },
            },
            objective: s.objective,
            min_trades: s.min_trades,
            seed: 42,
        }
    }

    fn lab_start(&mut self, f: impl FnOnce(Arc<Progress>) -> Done + Send + 'static) {
        let progress = Arc::new(Progress::default());
        let (tx, rx) = channel();
        let p = progress.clone();
        let ctx = self.egui_ctx.clone();
        let spawned = std::thread::Builder::new().name("lab".into()).spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(p)));
            let done = r.unwrap_or_else(|_| Done::Opt(Err(nt!("Something went wrong in the run.").into())));
            let _ = tx.send(done);
            ctx.request_repaint();
        });
        if spawned.is_err() {
            self.lab.status = nt!("Couldn't start the run.").into();
            return;
        }
        self.lab.job = Some(Job {
            progress,
            rx,
            started: Instant::now(),
            series: None,
        });
        self.lab.status = nt!("Running…").into();
    }

    pub(crate) fn lab_run(&mut self) {
        if self.lab.job.is_some() || self.lab.fetch.is_some() {
            return;
        }
        self.lab_save();
        let target = match self.lab_target() {
            Ok(t) => t,
            Err(e) => {
                self.lab.status = e;
                return;
            }
        };
        // On its way: a run now would be on other candles than the report's.
        if self.lab_waits() {
            self.lab.status = STILL_LOADING.into();
            return;
        }
        let bars = Arc::new(self.chart.bars.clone());
        match self.lab.setup.mode {
            Mode::Optimize => {
                let setup = self.lab_opt_setup(target.meta);
                self.lab.selected = None;
                self.lab.pending_uid = target.uid;
                self.lab_start(move |p| {
                    let run = runner(&target, &setup.params);
                    Done::Opt(optimize::optimize(&setup, &bars, &run, &p).map(|o| (setup, o)))
                });
            }
            Mode::WalkForward => {
                let w = WalkSetup {
                    optimize: self.lab_opt_setup(target.meta),
                    in_sample: self.lab.setup.in_sample,
                    out_sample: self.lab.setup.out_sample,
                    anchored: self.lab.setup.anchored,
                };
                self.lab_start(move |p| {
                    let r = walk(&target, &w, &bars, &p);
                    Done::Walk(r.map(|r| (w.optimize, r)))
                });
            }
            Mode::MonteCarlo => {
                let Some(run) = self.strategies.current() else { return };
                let trades = run.broker.trades.clone();
                let (cap, sizing) = (run.broker.props.initial_capital, run.broker.props.qty_type);
                let s = self.lab.setup.mc.clone();
                self.lab_start(move |_| {
                    Done::Mc(opentern_engine::quant::montecarlo::monte_carlo(
                        &trades, cap, sizing, &s,
                    ))
                });
            }
            Mode::Portfolio => self.lab_portfolio(target),
        }
    }

    fn lab_portfolio(&mut self, target: Target) {
        if target.build.is_none() {
            self.lab.status = nt!("This strategy can't be compiled for other symbols.").into();
            return;
        }
        if !target.lent.links.is_empty() {
            self.lab.status = nt!("This strategy reads another indicator, so it can't run on other symbols.").into();
            return;
        }
        let Some((universe, _)) = self.universe(&self.lab.setup.universe) else {
            self.lab.status = nt!("Create a watchlist or an index first").into();
            return;
        };
        let symbols = self.universe_symbols(&universe);
        self.lab.setup.universe = universe;
        let capital = self
            .strategies
            .current()
            .map(|r| r.broker.props.initial_capital)
            .unwrap_or(1_000_000.0);
        self.lab.runs += 1;
        let seq_base = (1 << 41) + self.lab.runs * PORT_FETCHES;
        let tf = target.tf;
        let symbols: Vec<Symbol> = symbols.into_iter().take(PORT_SERIES as usize).collect();
        // The strategy's dates are every symbol's (with no first day: from the
        // chart's own first candle).
        let trade = target.lent.about.trade;
        let from = trade.map(|(from, _)| match from {
            i64::MIN => target.lent.on.first().map_or(0, |b| b.time),
            t => t,
        });
        for (k, s) in symbols.iter().enumerate() {
            let count = match from {
                Some(from) => bars_since(s, tf, from, target.lead),
                None => self.lab.setup.port_bars.clamp(100, 20_000),
            };
            self.hub.send(opentern_data::Request::Fetch {
                seq: seq_base + k as u64,
                symbol: s.clone(),
                tf,
                count,
                like: Default::default(),
            });
        }
        self.lab.status = msg!("Loading {} symbols…", symbols.len());
        self.lab.fetch = Some(PortFetch {
            seq_base,
            tf,
            want: symbols,
            got: Vec::new(),
            target,
            capital,
        });
    }

    /// Bars for a portfolio run arrived.
    pub(crate) fn lab_fetched(&mut self, seq: u64, id: &str, result: Result<Vec<Bar>, String>) {
        // One of the series the run's scripts read.
        if let Some((base, tx)) = self.lab.job.as_ref().and_then(|j| j.series.as_ref())
            && (*base..base + PORT_FETCHES - PORT_SERIES).contains(&seq)
        {
            let _ = tx.send((seq, result));
            return;
        }
        let Some(f) = &mut self.lab.fetch else { return };
        if seq < f.seq_base || seq >= f.seq_base + PORT_SERIES {
            return;
        }
        let Some(sym) = f.want.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        if f.got.iter().any(|(s, _)| s.id == id) {
            return;
        }
        f.got.push((sym, result));
        self.lab.status = msg!("Loaded {} of {}…", f.got.len(), f.want.len());
        if f.got.len() < f.want.len() {
            return;
        }
        let Some(f) = self.lab.fetch.take() else { return };
        let (tx, answers) = channel();
        let base = f.seq_base + PORT_SERIES;
        let series = PortSeries {
            hub: self.hub.sender(),
            answers,
            feeds: f.target.feeds.clone(),
            known: self.watchlists.iter().flat_map(|w| w.symbols()).collect(),
            asked: HashMap::new(),
            next: base,
            last: f.seq_base + PORT_FETCHES,
            tf: f.tf,
        };
        self.lab_start(move |p| run_portfolio(f, series, &p));
        if let Some(j) = &mut self.lab.job {
            j.series = Some((base, tx));
        }
    }

    /// For stills (`OPENTERN_STILL=lab:<mode>`): picks the mode, varies the
    /// first two inputs and runs as soon as the strategy has bars.
    pub(crate) fn lab_autorun(&mut self, mode: &str) {
        self.lab_load();
        self.lab.setup.mode = Mode::ALL
            .into_iter()
            .find(|m| {
                m.title()
                    .to_lowercase()
                    .replace('-', "")
                    .starts_with(&mode.to_lowercase().replace('-', ""))
            })
            .unwrap_or_default();
        if matches!(mode, "heatmap" | "map") {
            self.lab.view = OptView::Heatmap;
        }
        // `map` only opens it, for a run that's still to come.
        self.lab.autorun = mode != "map";
    }

    /// Whether the strategy's dates still wait for their history, or, for
    /// Monte Carlo, its trades are still being worked out (it takes them from
    /// the report, where the last inputs' stay until then).
    fn lab_waits(&self) -> bool {
        self.strategies.current().is_some_and(|r| {
            let on_chart = |s: &crate::chart::StudyView| s.uid == r.uid && s.waits;
            let trades = self.lab.setup.mode == Mode::MonteCarlo && self.chart.computing(r.uid);
            r.loading || trades || self.chart.studies.iter().any(on_chart)
        })
    }

    /// Picks up finished runs.
    pub(crate) fn poll_lab(&mut self) {
        self.lab_load();
        if self.lab.status == STILL_LOADING && !self.lab_waits() {
            self.lab.status.clear();
        }
        if self.lab.autorun
            && !self.lab_waits()
            && self.chart.bars.len() > 300
            && let Some(meta) = self.lab_target().ok().map(|t| t.meta)
        {
            self.lab.autorun = false;
            for (k, r) in self.lab_params(meta).iter_mut().enumerate() {
                r.on = k < 2;
            }
            self.lab_run();
        }
        let Some(job) = &self.lab.job else { return };
        let Ok(done) = job.rx.try_recv() else { return };
        let secs = job.started.elapsed().as_secs_f32();
        let cancelled = job.progress.cancelled();
        self.lab.job = None;
        let took = if secs < 10.0 {
            format!("{secs:.1} s")
        } else {
            format!("{secs:.0} s")
        };
        let stopped = if cancelled { "Stopped. " } else { "" };
        self.lab.status = match done {
            Done::Opt(Ok((s, o))) => {
                let msg = format!("{stopped}{}", msg!("{} runs in {took}.", o.trials.len()));
                let uid = self.lab.pending_uid;
                if s.params.len() >= 2 {
                    self.lab.heat = (0, 1);
                }
                self.lab.opt = Some((s, o, uid));
                msg
            }
            Done::Walk(Ok((s, r))) => {
                let msg = format!("{stopped}{}", msg!("{} windows in {took}.", r.windows.len()));
                self.lab.walk = Some((s, r));
                msg
            }
            Done::Mc(Ok(r)) => {
                let msg = msg!("{} runs in {took}.", r.runs);
                self.lab.mc = Some(r);
                msg
            }
            Done::Port(Ok((r, errors))) => {
                let msg = if errors.is_empty() {
                    msg!("{} symbols in {took}.", r.legs.len())
                } else {
                    msg!("{} symbols in {took}; {} couldn't run.", r.legs.len(), errors.len())
                };
                self.lab.port = Some(r);
                self.lab.port_errors = errors;
                msg
            }
            Done::Opt(Err(e)) | Done::Walk(Err(e)) | Done::Mc(Err(e)) | Done::Port(Err(e)) => e,
        };
    }

    /// Puts a trial's inputs on the chart's strategy.
    fn lab_apply(&mut self, values: &[PValue]) {
        let Some((setup, _, uid)) = &self.lab.opt else { return };
        let Some(s) = self.chart.studies.iter().find(|s| s.uid == *uid) else {
            self.lab.status = nt!("The strategy isn't on the chart any more.").into();
            return;
        };
        let ins = inputs_with(s.inst.meta, &s.inst.inputs, &setup.params, values);
        let uid = *uid;
        self.chart.set_inputs(uid, &ins);
        self.lab.status = nt!("Applied to the chart.").into();
    }

    fn lab_export(&mut self, json: bool) {
        let mode = self.lab.setup.mode;
        let name = self.strategies.current().map(|r| r.name.clone()).unwrap_or_default();
        let text =
            match (mode, json) {
                (Mode::Optimize, false) => self.lab.opt.as_ref().map(|(s, o, _)| export::optimizer_csv(s, o)),
                (Mode::Optimize, true) => self.lab.opt.as_ref().and_then(|(s, o, _)| {
                    serde_json::to_string_pretty(&serde_json::json!({"setup": s, "result": o})).ok()
                }),
                (Mode::WalkForward, false) => self.lab.walk.as_ref().map(|(s, r)| export::walk_forward_csv(s, r)),
                (Mode::WalkForward, true) => self.lab.walk.as_ref().and_then(|(s, r)| {
                    serde_json::to_string_pretty(&serde_json::json!({"setup": s, "result": r})).ok()
                }),
                (Mode::MonteCarlo, false) => self.lab.mc.as_ref().map(export::monte_carlo_csv),
                (Mode::MonteCarlo, true) => self.lab.mc.as_ref().and_then(|r| serde_json::to_string_pretty(r).ok()),
                (Mode::Portfolio, false) => self.lab.port.as_ref().map(export::portfolio_csv),
                (Mode::Portfolio, true) => self
                    .lab
                    .port
                    .as_ref()
                    .and_then(|r| serde_json::to_string_pretty(r).ok()),
            };
        let Some(text) = text else { return };
        let dir = self.store.dir().join("exports");
        let ext = if json { "json" } else { "csv" };
        let path = dir.join(format!("{} {}.{ext}", safe_name(&name), mode.file()));
        let r = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, text));
        self.tell_export(nt!("Results saved"), path, r);
    }

    /// A file written to the exports folder: a click on the notification
    /// opens it.
    pub(crate) fn tell_export(&mut self, saved: &str, path: std::path::PathBuf, r: std::io::Result<()>) {
        match r {
            Ok(()) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.notify(ph::DOWNLOAD_SIMPLE, saved, &name, Some(path));
            }
            Err(e) => self.notify(ph::WARNING, nt!("Couldn't export."), &e.to_string(), None),
        }
    }

    // ------------------------------------------------------- the agent

    pub(crate) fn lab_busy(&self) -> bool {
        self.lab.job.is_some() || self.lab.fetch.is_some()
    }

    pub(crate) fn lab_stop(&mut self) {
        if let Some(j) = &self.lab.job {
            j.progress.cancel.store(true, Ordering::Relaxed);
        }
        if self.lab.fetch.take().is_some() {
            self.lab.status = nt!("Stopped.").into();
        }
    }

    /// The `strategy_lab` tool's set: changes the setup the way the tab's
    /// controls would.
    pub(crate) fn lab_configure(&mut self, a: &serde_json::Value) -> Result<(), String> {
        use crate::claude::control::norm;
        self.lab_load();
        let st = |k: &str| a.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let n = |k: &str| a.get(k).and_then(|v| v.as_f64());
        let s = &mut self.lab.setup;
        if !st("mode").is_empty() {
            let want = norm(&st("mode"));
            s.mode = Mode::ALL
                .into_iter()
                .find(|m| norm(m.title()) == want || norm(&format!("{m:?}")) == want)
                .ok_or_else(|| {
                    format!(
                        "No lab mode \"{}\": optimize, walk_forward, monte_carlo or portfolio.",
                        st("mode")
                    )
                })?;
        }
        match norm(&st("method")).as_str() {
            "" => {}
            "grid" => s.method = MethodKind::Grid,
            "random" => s.method = MethodKind::Random,
            "bayesian" => s.method = MethodKind::Bayesian,
            m => return Err(format!("No method \"{m}\": grid, random or bayesian.")),
        }
        if !st("objective").is_empty() {
            let want = norm(&st("objective"));
            s.objective = Objective::ALL
                .into_iter()
                .find(|o| norm(&format!("{o:?}")) == want || norm(o.name()) == want)
                .ok_or_else(|| format!("No objective \"{}\".", st("objective")))?;
        }
        if let Some(v) = n("trials") {
            s.trials = v.clamp(1.0, 50_000.0) as usize;
        }
        if let Some(v) = n("min_trades") {
            s.min_trades = v.max(0.0) as usize;
        }
        if let Some(v) = n("in_sample") {
            s.in_sample = v.max(10.0) as usize;
        }
        if let Some(v) = n("out_sample") {
            s.out_sample = v.max(1.0) as usize;
        }
        if let Some(v) = a.get("anchored").and_then(|v| v.as_bool()) {
            s.anchored = v;
        }
        if let Some(v) = n("mc_runs") {
            s.mc.runs = v.clamp(10.0, 100_000.0) as usize;
        }
        match norm(&st("mc_method")).as_str() {
            "" => {}
            "bootstrap" => s.mc.method = Resample::Bootstrap,
            "shuffle" => s.mc.method = Resample::Shuffle,
            m => return Err(format!("No mc_method \"{m}\": shuffle or bootstrap.")),
        }
        if let Some(v) = n("ruin_pct") {
            s.mc.ruin_pct = v.clamp(1.0, 100.0);
        }
        if let Some(v) = n("bars") {
            s.port_bars = v.clamp(100.0, 20_000.0) as usize;
        }
        let u = st("universe");
        if !u.is_empty() {
            self.lab.setup.universe = self.universe_named(&u)?;
        }
        if let Some(ps) = a.get("params").and_then(|v| v.as_array()) {
            let meta = self.lab_target()?.meta;
            let rows = self.lab_params(meta);
            // Listed inputs are switched on unless they say otherwise.
            for p in ps {
                let name = p.get("input").or(p.get("id")).and_then(|v| v.as_str()).unwrap_or("");
                let row = rows
                    .iter_mut()
                    .find(|r| r.id == name || norm(&r.title) == norm(name))
                    .ok_or_else(|| format!("The strategy has no input \"{name}\" the lab can vary."))?;
                row.on = p.get("on").and_then(|v| v.as_bool()).unwrap_or(true);
                let f = |k: &str| p.get(k).and_then(|v| v.as_f64());
                match &mut row.range {
                    Range::Int { from, to, step } => {
                        if let Some(v) = f("from") {
                            *from = v.round() as i64;
                        }
                        if let Some(v) = f("to") {
                            *to = v.round() as i64;
                        }
                        if let Some(v) = f("step") {
                            *step = (v.round() as i64).max(1);
                        }
                    }
                    Range::Float { from, to, step } => {
                        if let Some(v) = f("from") {
                            *from = v;
                        }
                        if let Some(v) = f("to") {
                            *to = v;
                        }
                        if let Some(v) = f("step") {
                            *step = v.abs();
                        }
                    }
                    _ => {}
                }
            }
        }
        self.lab_save();
        Ok(())
    }

    /// The setup and the strategy's inputs, for the agent.
    pub(crate) fn lab_describe(&mut self) -> serde_json::Value {
        use serde_json::json;
        self.lab_load();
        let params = match self.lab_target() {
            Ok(t) => json!(self.lab_params(t.meta).clone()),
            Err(e) => json!(e),
        };
        let range = self.strategies.current().map(|r| self.range_json(r.uid));
        let s = &self.lab.setup;
        let out = json!({
            "strategy": self.strategies.current().map(|r| r.name.clone()),
            "mode": format!("{:?}", s.mode),
            "method": format!("{:?}", s.method),
            "trials": s.trials,
            "objective": format!("{:?}", s.objective),
            "min_trades": s.min_trades,
            "in_sample": s.in_sample,
            "out_sample": s.out_sample,
            "anchored": s.anchored,
            "monte_carlo": s.mc,
            "portfolio_universe": self.universe(&s.universe).map(|u| u.1),
            "portfolio_bars": s.port_bars,
            "range": range,
            "params": params,
            "status": self.lab.status,
        });
        json!({"content": [{"type": "text", "text": serde_json::to_string(&out).unwrap_or_default()}]})
    }

    /// The latest results of the current mode, trimmed for the agent.
    pub(crate) fn lab_results(&self) -> serde_json::Value {
        use serde_json::json;
        let titled = |s: &Setup, values: &[PValue]| -> serde_json::Map<String, serde_json::Value> {
            s.params
                .iter()
                .zip(values)
                .map(|(p, v)| (p.title.clone(), json!(v.to_string())))
                .collect()
        };
        let out = match self.lab.setup.mode {
            Mode::Optimize => self.lab.opt.as_ref().map(|(s, o, _)| {
                json!({
                    "runs": o.trials.len(),
                    "objective": s.objective.name(),
                    "best_first": o.trials.iter().take(10).enumerate().map(|(k, t)| json!({
                        "rank": k + 1,
                        "inputs": titled(s, &t.values),
                        // (NaN is null.)
                        "score": Objective::shown(t.score),
                        "summary": t.summary,
                    })).collect::<Vec<_>>(),
                })
            }),
            Mode::WalkForward => self.lab.walk.as_ref().map(|(s, r)| {
                json!({
                    "windows": r.windows.iter().map(|w| json!({
                        "in_sample": [crate::claude::control::iso(w.in_time.0), crate::claude::control::iso(w.in_time.1)],
                        "out_of_sample": [crate::claude::control::iso(w.out_time.0), crate::claude::control::iso(w.out_time.1)],
                        "best_inputs": w.values.as_ref().map(|v| titled(s, v)),
                        "in_net": w.in_net,
                        "in_net_pct": w.in_pct,
                        "out_net": w.out_net,
                        "out_net_pct": w.out_pct,
                        "out_trades": w.out_trades,
                    })).collect::<Vec<_>>(),
                    "out_of_sample_net": r.out_net,
                    "out_of_sample_trades": r.out_trades,
                    "out_of_sample_percent_profitable": r.out_percent_profitable,
                    "out_of_sample_max_drawdown": r.out_max_drawdown,
                    "efficiency_pct": r.efficiency,
                    "profitable_windows_pct": r.profitable_windows,
                })
            }),
            Mode::MonteCarlo => self.lab.mc.as_ref().map(|r| {
                json!({
                    "runs": r.runs,
                    "trades": r.trades,
                    "actual_net": r.actual_net,
                    "actual_max_drawdown": r.actual_max_drawdown,
                    "net_profit_percentiles": r.net_profit,
                    "max_drawdown_percentiles": r.max_drawdown,
                    "max_drawdown_pct_percentiles": r.max_drawdown_pct,
                    "longest_losing_streak_percentiles": r.longest_losing_streak,
                    "chance_of_loss_pct": r.prob_loss,
                    "chance_of_ruin_pct": r.prob_ruin,
                })
            }),
            Mode::Portfolio => self.lab.port.as_ref().map(|r| {
                json!({
                    "legs": r.legs,
                    "net_profit": r.net_profit,
                    "net_profit_pct": r.net_profit_pct,
                    "total_trades": r.total_trades,
                    "percent_profitable": r.percent_profitable,
                    "profit_factor": r.profit_factor,
                    "max_drawdown": r.max_drawdown,
                    "max_drawdown_pct": r.max_drawdown_pct,
                    "sharpe": r.sharpe,
                    "cagr": r.cagr,
                    "buy_hold_pct": r.buy_hold_pct,
                    "errors": self.lab.port_errors,
                })
            }),
        };
        let mut o = out.unwrap_or_else(|| json!({"results": null}));
        o["mode"] = json!(self.lab.setup.mode.title());
        o["status"] = json!(self.lab.status);
        json!({"content": [{"type": "text", "text": serde_json::to_string(&o).unwrap_or_default()}]})
    }

    /// Puts the optimizer's `rank`th result on the chart.
    pub(crate) fn lab_apply_rank(&mut self, rank: usize) -> Result<String, String> {
        let (values, title) = {
            let (s, o, _) = self.lab.opt.as_ref().ok_or("Run the optimizer first.")?;
            let t = o
                .trials
                .get(rank - 1)
                .filter(|t| !t.score.is_nan())
                .ok_or("There's no scored result at that rank.")?;
            let title: Vec<String> = s
                .params
                .iter()
                .zip(&t.values)
                .map(|(p, v)| format!("{} {v}", p.title))
                .collect();
            (t.values.clone(), title.join(", "))
        };
        self.lab_apply(&values);
        if self.lab.status == nt!("Applied to the chart.") {
            Ok(format!("Applied {title} to the strategy on the chart."))
        } else {
            Err(self.lab.status.clone())
        }
    }

    // ---------------------------------------------------------------- UI

    pub(crate) fn lab_tab(&mut self, ui: &mut Ui, t: &Theme) {
        self.lab_load();
        // The agent has yet to press its new mode: the old one shows.
        let now = self.lab.setup.mode;
        let was = cursor::was(ui, cursor::Spot::LabMode(now as u8))
            .and_then(|w| Mode::ALL.into_iter().find(|m| (*m as u8).to_string() == w));
        if let Some(was) = was {
            self.lab.setup.mode = was;
        }
        self.lab_page(ui, t);
        if was == Some(self.lab.setup.mode) {
            self.lab.setup.mode = now;
        }
    }

    fn lab_page(&mut self, ui: &mut Ui, t: &Theme) {
        // The agent has yet to press Run: it isn't running, to the user.
        let running =
            (self.lab.job.is_some() || self.lab.fetch.is_some()) && !cursor::pending(ui, cursor::Spot::LabRun);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            // Run keeps its room; the modes scroll in what's left.
            let run =
                crate::widgets::widest(ui, theme::medium(13.0), [tr("Run"), tr("Stop")]) + 56.0 + self.desks.corner;
            // So do the dates, and Export or a run's progress: before either
            // is there too, or the modes would change place with every run.
            let dates = (self.strategies.current().map(|r| r.uid)).map_or(0.0, |u| self.dates_width(ui, u) + 6.0);
            let export = crate::widgets::widest(ui, theme::medium(12.5), [tr("Export")]) + 24.0;
            let room = (ui.available_width() - run - dates - export.max(PROGRESS + 6.0)).max(60.0);
            // A tile too small for them folds them into a dropdown.
            let modes = Mode::ALL.map(|m| (m, tr(m.title())));
            let need: f32 = modes
                .iter()
                .map(|m| crate::widgets::widest(ui, theme::medium(12.5), [m.1]) + 18.0)
                .sum();
            if need > room {
                let id = egui::Id::new("lab-mode");
                let r = crate::widgets::folded(ui, id, &mut self.lab.setup.mode, &modes, room).response;
                for m in Mode::ALL {
                    cursor::mark(ui, cursor::Spot::LabMode(m as u8), r.rect);
                }
            } else {
                crate::widgets::tab_scroll(ui, "lab-modes", self.lab.setup.mode as u8, room, |ui, reveal| {
                    ui.horizontal(|ui| {
                        for m in Mode::ALL {
                            let on = self.lab.setup.mode == m;
                            let r = small_button(ui, t, tr(m.title()), on);
                            cursor::mark(ui, cursor::Spot::LabMode(m as u8), r.rect);
                            if on && reveal {
                                r.scroll_to_me(Some(Align::Center));
                            }
                            if r.clicked() {
                                self.lab.setup.mode = m;
                            }
                        }
                    });
                });
            }
            ui.add_space(10.0);
            if let Some(r) = self.strategies.current()
                && ui.available_width() > 760.0
            {
                ui.label(egui::RichText::new(&r.name).font(theme::semibold(13.0)).color(t.text2));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_space(self.desks.corner);
                if let Some(uid) = self.strategies.current().map(|r| r.uid) {
                    ui.add_enabled_ui(!running, |ui| self.dates_button(ui, t, uid));
                }
                if running {
                    let stop = small_button(ui, t, tr("Stop"), false);
                    // The agent pressed Run, which is this by now.
                    cursor::mark(ui, cursor::Spot::LabRun, stop.rect);
                    if stop.clicked() {
                        if let Some(j) = &self.lab.job {
                            j.progress.cancel.store(true, Ordering::Relaxed);
                        }
                        if self.lab.fetch.take().is_some() {
                            self.lab.status = nt!("Stopped.").into();
                        }
                    }
                    let frac = self.lab.job.as_ref().map(|j| j.progress.fraction()).unwrap_or(0.0);
                    let (r, _) = ui.allocate_exact_size(vec2(PROGRESS, 6.0), Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(r, CornerRadius::same(3), t.hover_wash());
                    p.rect_filled(
                        Rect::from_min_size(r.min, vec2(r.width() * frac, r.height())),
                        CornerRadius::same(3),
                        t.accent,
                    );
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                } else {
                    let run =
                        crate::widgets::button(ui, crate::widgets::Kind::Primary, true, Some(ph::PLAY), tr("Run"));
                    cursor::mark(ui, cursor::Spot::LabRun, run.rect);
                    if run.clicked() {
                        self.lab_run();
                    }
                    ui.multiply_opacity(cursor::part(ui, cursor::Scene::Lab, 0));
                    let has = match self.lab.setup.mode {
                        Mode::Optimize => self.lab.opt.is_some(),
                        Mode::WalkForward => self.lab.walk.is_some(),
                        Mode::MonteCarlo => self.lab.mc.is_some(),
                        Mode::Portfolio => self.lab.port.is_some(),
                    };
                    if has {
                        let resp = small_button(ui, t, tr("Export"), false);
                        self.still_open(ui, &resp, "lab-export");
                        egui::Popup::menu(&resp).align(egui::RectAlign::BOTTOM_END).show(|ui| {
                            ui.set_width(110.0);
                            ui.spacing_mut().item_spacing.y = 1.0;
                            for (name, json) in [(tr("CSV"), false), (tr("JSON"), true)] {
                                if crate::widgets::menu_item(ui, t, None, name, "", false).clicked() {
                                    self.lab_export(json);
                                    ui.close();
                                }
                            }
                        });
                    }
                }
                let status = match self.lab.status.strip_prefix("Stopped. ") {
                    Some(rest) => format!("{} {}", tr("Stopped."), trm(rest)),
                    None => trm(&self.lab.status).into_owned(),
                };
                if ui.available_width() > 40.0 {
                    ui.add(egui::Label::new(egui::RichText::new(status).color(t.text3).size(11.5)).truncate());
                }
            });
        });
        ui.add_space(6.0);
        let target = self.lab_target();
        let meta = target.as_ref().ok().map(|t| t.meta);
        if self.strategies.runs.is_empty() {
            crate::widgets::empty_state(ui, t, ph::FLASK, tr("No strategy on the chart"));
            return;
        }
        // No room side by side: the setup, then the results below it, the
        // whole scrolling when the panel is short.
        if ui.available_width() < crate::paper::STACKED {
            egui::ScrollArea::vertical()
                .id_salt("lab-stacked")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let size = vec2(ui.available_width(), ui.available_height().max(560.0));
                    let (full, _) = ui.allocate_exact_size(size, Sense::hover());
                    let top = Rect::from_min_size(full.min, vec2(full.width(), full.height() * 0.5));
                    let below = Rect::from_min_max(pos2(full.left(), top.bottom() + 14.0), full.max);
                    ui.painter()
                        .hline(full.x_range(), top.bottom() + 7.0, Stroke::new(1.0, t.border));
                    self.lab_halves(ui, t, (top, below), running, meta, &target);
                });
            return;
        }
        let full = ui.available_rect_before_wrap();
        let setup_w = (full.width() * 0.36).clamp(280.0, 380.0);
        let left = Rect::from_min_size(full.min, vec2(setup_w, full.height()));
        let right = Rect::from_min_max(pos2(left.right() + 14.0, full.top()), full.max);
        ui.painter()
            .vline(left.right() + 7.0, full.y_range(), Stroke::new(1.0, t.border));
        self.lab_halves(ui, t, (left, right), running, meta, &target);
        ui.allocate_rect(full, Sense::hover());
    }

    /// The setup in `left` and the results in `right`.
    fn lab_halves(
        &mut self,
        ui: &mut Ui,
        t: &Theme,
        (left, right): (Rect, Rect),
        running: bool,
        meta: Option<&'static Meta>,
        target: &Result<Target, String>,
    ) {
        let setup_w = left.width();
        let mut lu = ui.new_child(egui::UiBuilder::new().max_rect(left));
        lu.set_clip_rect(left.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical().id_salt("lab-setup").show(&mut lu, |ui| {
            ui.set_width(setup_w - 12.0);
            ui.add_enabled_ui(!running, |ui| self.lab_setup_ui(ui, t, meta, target));
        });
        let mut ru = ui.new_child(egui::UiBuilder::new().max_rect(right));
        ru.set_clip_rect(right.intersect(ui.clip_rect()));
        // Nothing of the agent's results before its cursor presses Run.
        ru.multiply_opacity(cursor::part(ui, cursor::Scene::Lab, 0));
        self.lab.view_h = right.height();
        match self.lab.setup.mode {
            // The optimizer's list scrolls itself; the others scroll as a whole.
            Mode::Optimize => self.lab_opt_results(&mut ru, t),
            mode => {
                egui::ScrollArea::vertical()
                    .id_salt("lab-results")
                    .auto_shrink([false, false])
                    .show(&mut ru, |ui| match mode {
                        Mode::WalkForward => self.lab_walk_results(ui, t),
                        Mode::MonteCarlo => self.lab_mc_results(ui, t),
                        _ => self.lab_port_results(ui, t),
                    });
            }
        }
    }

    /// Charts take about half the results area.
    fn chart_h(&self) -> f32 {
        (self.lab.view_h * 0.55).clamp(150.0, 340.0)
    }

    fn fmt(&self) -> Fmt {
        Fmt {
            ccy: if self.chart.symbol.currency.is_empty() {
                "USD".into()
            } else {
                self.chart.symbol.currency.clone()
            },
            tz: self.chart.tz.clone(),
        }
    }

    fn lab_setup_ui(&mut self, ui: &mut Ui, t: &Theme, meta: Option<&'static Meta>, target: &Result<Target, String>) {
        let mode = self.lab.setup.mode;
        if let Err(e) = target
            && mode != Mode::MonteCarlo
        {
            ui.label(egui::RichText::new(trm(e)).color(t.text3));
            return;
        }
        match mode {
            Mode::Optimize | Mode::WalkForward => {
                let Some(meta) = meta else { return };
                self.param_table(ui, t, meta);
                ui.add_space(8.0);
                let s = &mut self.lab.setup;
                row(ui, t, tr("Maximize"), |ui| {
                    crate::widgets::combo("lab-objective")
                        .selected_text(tr(s.objective.name()))
                        .width(ui.available_width().min(150.0))
                        .truncate()
                        .show_ui(ui, |ui| {
                            for o in Objective::ALL {
                                crate::widgets::option_value(ui, &mut s.objective, o, tr(o.name()));
                            }
                        });
                });
                row(ui, t, tr("Search"), |ui| {
                    crate::widgets::combo("lab-method")
                        .selected_text(match s.method {
                            MethodKind::Grid => tr("Every combination"),
                            MethodKind::Random => tr("Random"),
                            MethodKind::Bayesian => tr("Bayesian"),
                        })
                        .width(ui.available_width().min(150.0))
                        .truncate()
                        .show_ui(ui, |ui| {
                            crate::widgets::option_value(ui, &mut s.method, MethodKind::Grid, tr("Every combination"));
                            crate::widgets::option_value(ui, &mut s.method, MethodKind::Random, tr("Random"));
                            crate::widgets::option_value(ui, &mut s.method, MethodKind::Bayesian, tr("Bayesian"));
                        });
                });
                if s.method != MethodKind::Grid {
                    row(ui, t, tr("Runs"), |ui| {
                        crate::widgets::whole(ui, egui::Id::new("lab-trials"), &mut s.trials, 10.0, 10.0, 5000.0, "");
                    });
                }
                row(ui, t, tr("Fewest trades"), |ui| {
                    crate::widgets::whole(
                        ui,
                        egui::Id::new("lab-min-trades"),
                        &mut s.min_trades,
                        1.0,
                        0.0,
                        10_000.0,
                        "",
                    );
                });
                if mode == Mode::WalkForward {
                    row(ui, t, tr("In-sample bars"), |ui| {
                        crate::widgets::whole(
                            ui,
                            egui::Id::new("lab-in-sample"),
                            &mut s.in_sample,
                            50.0,
                            20.0,
                            1_000_000.0,
                            "",
                        );
                    });
                    row(ui, t, tr("Out-of-sample bars"), |ui| {
                        crate::widgets::whole(
                            ui,
                            egui::Id::new("lab-out-sample"),
                            &mut s.out_sample,
                            10.0,
                            5.0,
                            1_000_000.0,
                            "",
                        );
                    });
                    row(ui, t, tr("Anchored"), |ui| {
                        crate::widgets::checkbox(ui, &mut s.anchored, "")
                            .tip(tr("Every in-sample window starts at the first bar"));
                    });
                }
                let setup = self.lab_opt_setup(meta);
                let combos = optimize::combinations(&setup.params);
                let per = optimize::planned(&setup);
                let trade = target.as_ref().ok().and_then(|t| t.lent.about.trade);
                let n = in_dates(&self.chart.bars, trade).len();
                let text = match (setup.params.len(), per) {
                    (0, _) => tr("Tick the inputs to vary.").to_string(),
                    (_, None) => {
                        trf!("{combos} combinations: too many for every combination. Use Random or Bayesian.")
                    }
                    (_, Some(p)) if mode == Mode::WalkForward => {
                        let w = walkforward::windows(
                            n,
                            &WalkSetup {
                                optimize: setup.clone(),
                                in_sample: self.lab.setup.in_sample,
                                out_sample: self.lab.setup.out_sample,
                                anchored: self.lab.setup.anchored,
                            },
                        )
                        .len();
                        trf!("{w} windows × {p} runs on the chart's {n} bars.")
                    }
                    (_, Some(p)) => trf!("{p} runs of {combos} combinations on the chart's {n} bars."),
                };
                ui.add_space(6.0);
                ui.label(egui::RichText::new(text).color(t.text3).size(11.5));
            }
            Mode::MonteCarlo => {
                let s = &mut self.lab.setup.mc;
                row(ui, t, tr("Runs"), |ui| {
                    crate::widgets::whole(
                        ui,
                        egui::Id::new("lab-mc-runs"),
                        &mut s.runs,
                        100.0,
                        100.0,
                        100_000.0,
                        "",
                    );
                });
                row(ui, t, tr("Method"), |ui| {
                    crate::widgets::combo("lab-mc")
                        .selected_text(match s.method {
                            Resample::Shuffle => tr("Shuffle the order"),
                            Resample::Bootstrap => tr("Draw with replacement"),
                        })
                        .width(ui.available_width().min(150.0))
                        .truncate()
                        .show_ui(ui, |ui| {
                            crate::widgets::option_value(ui, &mut s.method, Resample::Shuffle, tr("Shuffle the order"));
                            crate::widgets::option_value(
                                ui,
                                &mut s.method,
                                Resample::Bootstrap,
                                tr("Draw with replacement"),
                            );
                        });
                });
                row(ui, t, tr("Ruin at drawdown"), |ui| {
                    crate::widgets::amount(ui, egui::Id::new("lab-ruin"), &mut s.ruin_pct, 1.0, 1.0, 100.0, 2, "%");
                });
            }
            Mode::Portfolio => {
                let now = self.lab.setup.universe.clone();
                row(ui, t, tr("Symbols"), |ui| {
                    let width = ui.available_width().min(150.0);
                    let empty = tr("Create a watchlist or an index first");
                    if let Some(u) = self.universe_picker(ui, "lab-universe", width, &now, None, Some(empty)) {
                        self.lab.setup.universe = u;
                    }
                });
                let s = &mut self.lab.setup;
                // (With dates of its own, those say how many.)
                let dated = target.as_ref().is_ok_and(|t| t.lent.about.trade.is_some());
                if !dated {
                    row(ui, t, tr("Bars per symbol"), |ui| {
                        crate::widgets::whole(
                            ui,
                            egui::Id::new("lab-port-bars"),
                            &mut s.port_bars,
                            100.0,
                            100.0,
                            20_000.0,
                            "",
                        );
                    });
                }
                ui.add_space(6.0);
            }
        }
    }

    fn param_table(&mut self, ui: &mut Ui, t: &Theme, meta: &'static Meta) {
        ui.label(
            egui::RichText::new(tr("INPUTS TO VARY"))
                .font(theme::semibold(11.0))
                .color(t.text3),
        );
        ui.add_space(2.0);
        let rows = self.lab_params(meta);
        if rows.is_empty() {
            ui.label(egui::RichText::new(tr("This strategy has no inputs to vary.")).color(t.text3));
            return;
        }
        for (k, r) in rows.iter_mut().enumerate() {
            let spot = cursor::Spot::LabInput(k);
            // The agent has yet to switch it: it shows as it was.
            let late = cursor::pending(ui, spot);
            let mut on = r.on != late;
            let title = egui::RichText::new(&r.title).color(if on { t.text } else { t.text2 });
            let tick = crate::widgets::checkbox(ui, &mut on, title);
            if tick.changed() {
                r.on = on;
            }
            cursor::mark(ui, spot, tick.rect);
            if !on {
                continue;
            }
            // The range on its own line under the name, so it fits narrow panels.
            let range = cursor::Spot::LabRange(k);
            let line = ui.horizontal(|ui| {
                ui.multiply_opacity(cursor::shown(ui, range));
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.add_space(24.0);
                let word = |ui: &mut Ui, w: &str| {
                    ui.label(egui::RichText::new(w).color(t.text3));
                };
                match &mut r.range {
                    Range::Int { from, to, step } => {
                        word(ui, tr("from"));
                        let by = (*step).max(1) as f64;
                        crate::widgets::whole(ui, egui::Id::new(("lab-from", k)), from, by, -1e15, 1e15, "");
                        word(ui, tr("to"));
                        crate::widgets::whole(ui, egui::Id::new(("lab-to", k)), to, by, -1e15, 1e15, "");
                        word(ui, tr("by"));
                        crate::widgets::whole(ui, egui::Id::new(("lab-step", k)), step, 1.0, 1.0, 1_000_000.0, "");
                    }
                    Range::Float { from, to, step } => {
                        word(ui, tr("from"));
                        let by = *step;
                        let amount = crate::widgets::amount;
                        amount(ui, egui::Id::new(("lab-from", k)), from, by, -1e15, 1e15, 6, "");
                        word(ui, tr("to"));
                        amount(ui, egui::Id::new(("lab-to", k)), to, by, -1e15, 1e15, 6, "");
                        word(ui, tr("by"));
                        amount(ui, egui::Id::new(("lab-step", k)), step, by, 1e-9, 1e9, 6, "");
                    }
                    Range::Bool => word(ui, tr("Tries on and off")),
                    Range::Choice(c) => word(ui, &trf!("Tries all {} choices", c.len())),
                }
            });
            cursor::mark(ui, range, line.response.rect);
            ui.add_space(2.0);
        }
    }

    // ---- results

    fn lab_opt_results(&mut self, ui: &mut Ui, t: &Theme) {
        let Some((setup, outcome, _)) = &self.lab.opt else {
            return;
        };
        let setup = setup.clone();
        let mut apply: Option<Vec<PValue>> = None;
        // Headline: the best run, and how to look at the rest.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if setup.params.len() >= 2 {
                if small_button(ui, t, tr("List"), self.lab.view == OptView::List).clicked() {
                    self.lab.view = OptView::List;
                }
                if small_button(ui, t, tr("Heatmap"), self.lab.view == OptView::Heatmap).clicked() {
                    self.lab.view = OptView::Heatmap;
                }
                ui.add_space(8.0);
            }
            match outcome.best() {
                Some(b) => {
                    let vals: Vec<String> = setup
                        .params
                        .iter()
                        .zip(&b.values)
                        .map(|(p, v)| format!("{} {v}", p.title))
                        .collect();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if small_button(ui, t, tr("Apply best"), false)
                            .tip(tr("Put the best inputs on the chart's strategy"))
                            .clicked()
                        {
                            apply = Some(b.values.clone());
                        }
                        ui.add_space(6.0);
                        let text = trf!(
                            "Best: {}  →  {} ({}), {} trades",
                            vals.join(" · "),
                            crate::strategy::grouped(b.summary.net_profit, 2),
                            pct(b.summary.net_profit_pct),
                            b.summary.total_trades
                        );
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(egui::Label::new(egui::RichText::new(&text).color(t.text2)).truncate())
                                .tip(&text);
                        });
                    });
                }
                None => {
                    ui.label(
                        egui::RichText::new(tr("No run met the conditions (too few trades, or the script failed)."))
                            .color(t.text3),
                    );
                }
            }
        });
        ui.add_space(6.0);
        let view = if setup.params.len() >= 2 {
            self.lab.view
        } else {
            OptView::List
        };
        match view {
            OptView::List => {
                if let Some(v) = self.opt_list(ui, t, &setup) {
                    apply = Some(v);
                }
            }
            OptView::Heatmap => {
                if let Some(v) = self.opt_heatmap(ui, t, &setup) {
                    apply = Some(v);
                }
            }
        }
        if let Some(v) = apply {
            self.lab_apply(&v);
        }
    }

    /// The trials as a table; a click selects, a double-click applies.
    fn opt_list(&mut self, ui: &mut Ui, t: &Theme, setup: &Setup) -> Option<Vec<PValue>> {
        let (_, outcome, _) = self.lab.opt.as_ref()?;
        let mut apply = None;
        let score_col = setup.objective != Objective::NetProfit;
        let heads: Vec<String> = std::iter::once("#".to_string())
            .chain(setup.params.iter().map(|p| p.title.clone()))
            .chain(score_col.then(|| tr(setup.objective.name()).to_string()))
            .chain(
                [
                    tr("Net P&L"),
                    tr("Trades"),
                    tr("Win %"),
                    tr("Profit factor"),
                    tr("Max DD"),
                ]
                .iter()
                .map(|s| s.to_string()),
            )
            .collect();
        let w = ui.available_width();
        // "#" is narrow; the rest share the width (and scroll when tight).
        let num_w = 36.0;
        let col_w = ((w - num_w) / (heads.len() - 1) as f32).clamp(92.0, 150.0);
        let row_h = 24.0;
        let table_w = num_w + col_w * (heads.len() - 1) as f32;
        let x_at = |k: usize| {
            if k == 0 {
                num_w - 8.0
            } else {
                num_w + col_w * k as f32 - 8.0
            }
        };
        egui::ScrollArea::horizontal().id_salt("lab-opt-h").show(ui, |ui| {
            ui.set_min_width(table_w);
            let (r, _) = ui.allocate_exact_size(vec2(table_w, row_h), Sense::hover());
            // Long input titles are cut to their column (whole on hover), or
            // neighbours run into each other.
            let font = theme::medium(12.0);
            for (k, h) in heads.iter().enumerate() {
                let room = if k == 0 { num_w } else { col_w } - 14.0;
                let shown = crate::format::elide_to(ui.painter(), h, &font, room);
                let x = r.left() + x_at(k);
                let cell = egui::Rect::from_min_max(pos2(x - room, r.top()), pos2(x, r.bottom()));
                ui.painter().text(
                    pos2(x, r.center().y),
                    Align2::RIGHT_CENTER,
                    &shown,
                    font.clone(),
                    t.text3,
                );
                if shown != *h {
                    ui.interact(cell, ui.id().with(("lab-head", k)), Sense::hover()).tip(h);
                }
            }
            ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, t.border));
            egui::ScrollArea::vertical()
                .id_salt("lab-opt-rows")
                .auto_shrink([false, false])
                .show_rows(ui, row_h, outcome.trials.len(), |ui, range| {
                    for i in range {
                        let trial = &outcome.trials[i];
                        let (r, resp) = ui.allocate_exact_size(vec2(table_w, row_h), Sense::click());
                        let alpha = cursor::part(ui, cursor::Scene::Lab, i);
                        cursor::wash(ui, t, r, alpha);
                        let mut p = ui.painter().clone();
                        p.multiply_opacity(alpha);
                        if self.lab.selected == Some(i) {
                            p.rect_filled(r, CornerRadius::same(4), t.accent_soft());
                        } else {
                            p.rect_filled(
                                r,
                                CornerRadius::same(4),
                                crate::motion::with_alpha(t.hover_wash(), crate::motion::hover(&resp)),
                            );
                        }
                        let s = &trial.summary;
                        let mut cells: Vec<(String, Color32)> = vec![((i + 1).to_string(), t.text3)];
                        cells.extend(trial.values.iter().map(|v| (v.to_string(), t.text)));
                        if trial.failed {
                            cells.push((tr("Script failed").into(), t.text3));
                        } else {
                            if score_col {
                                cells.push((num(Objective::shown(trial.score), 2), t.text));
                            }
                            cells.extend([
                                (crate::strategy::grouped(s.net_profit, 2), tone(t, s.net_profit)),
                                (s.total_trades.to_string(), t.text),
                                (pct(s.percent_profitable), t.text),
                                (num(s.profit_factor, 3), t.text),
                                (crate::strategy::grouped(s.max_drawdown, 2), t.text),
                            ]);
                        }
                        for (k, (c, col)) in cells.iter().enumerate() {
                            p.text(
                                pos2(r.left() + x_at(k), r.center().y),
                                Align2::RIGHT_CENTER,
                                c,
                                theme::regular(12.5),
                                *col,
                            );
                        }
                        if resp.double_clicked() {
                            apply = Some(trial.values.clone());
                        } else if resp.clicked() {
                            self.lab.selected = Some(i);
                        }
                        resp.tip(tr("Double-click to put these inputs on the chart"));
                    }
                });
        });
        apply
    }

    fn opt_heatmap(&mut self, ui: &mut Ui, t: &Theme, setup: &Setup) -> Option<Vec<PValue>> {
        let n = setup.params.len();
        let (mut px, mut py) = self.lab.heat;
        px = px.min(n - 1);
        py = py.min(n - 1);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tr("Across")).color(t.text3));
            crate::widgets::combo("heat-x")
                .selected_text(&setup.params[px].title)
                .show_ui(ui, |ui| {
                    for (k, p) in setup.params.iter().enumerate() {
                        crate::widgets::option_value(ui, &mut px, k, &p.title);
                    }
                });
            ui.label(egui::RichText::new("down").color(t.text3));
            crate::widgets::combo("heat-y")
                .selected_text(&setup.params[py].title)
                .show_ui(ui, |ui| {
                    for (k, p) in setup.params.iter().enumerate() {
                        crate::widgets::option_value(ui, &mut py, k, &p.title);
                    }
                });
        });
        self.lab.heat = (px, py);
        if px == py {
            ui.label(egui::RichText::new(tr("Pick two different inputs.")).color(t.text3));
            return None;
        }
        let (_, outcome, _) = self.lab.opt.as_ref()?;
        let heat = optimize::heatmap(setup, &outcome.trials, px, py)?;
        let area = ui.available_rect_before_wrap();
        let (left, bottom) = (64.0, 22.0);
        let grid = Rect::from_min_max(
            pos2(area.left() + left, area.top() + 4.0),
            pos2(area.right() - 8.0, area.bottom() - bottom),
        );
        if grid.width() < 40.0 || grid.height() < 40.0 {
            return None;
        }
        let resp = ui.allocate_rect(area, Sense::click());
        let (cols, rows) = (heat.xs.len(), heat.ys.len());
        let cw = grid.width() / cols as f32;
        let ch = grid.height() / rows as f32;
        // (An endless score, with no losing trade, is as good as the best of
        // the others: on its scale they'd all be one colour.)
        let vals: Vec<f64> = (heat.cells.iter().flatten())
            .map(|v| Objective::shown(*v))
            .filter(|v| !v.is_nan())
            .collect();
        let (lo, hi) = vals
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
        let p = ui.painter_at(area);
        let hover = resp.hover_pos();
        let mut hovered = None;
        for (y, row) in heat.cells.iter().enumerate() {
            for (x, v) in row.iter().enumerate() {
                // Highest values at the top.
                // The agent's run fills in from the bottom left.
                let alpha = cursor::part(ui, cursor::Scene::Lab, x + y);
                let mut p = p.clone();
                p.multiply_opacity(alpha);
                let r = Rect::from_min_size(
                    pos2(grid.left() + cw * x as f32, grid.bottom() - ch * (y + 1) as f32),
                    vec2(cw, ch),
                )
                .shrink(if cw > 6.0 && ch > 6.0 { 0.5 } else { 0.0 });
                let c = if v.is_nan() {
                    t.hover_wash()
                } else {
                    let k = if hi > lo {
                        ((v - lo) / (hi - lo)).min(1.0) as f32
                    } else {
                        1.0
                    };
                    heat_color(t, k)
                };
                p.rect_filled(r, CornerRadius::ZERO, c);
                if hover.is_some_and(|h| r.contains(h)) {
                    hovered = Some((x, y, *v));
                    p.rect_stroke(
                        r,
                        CornerRadius::ZERO,
                        Stroke::new(1.5, t.text),
                        egui::StrokeKind::Inside,
                    );
                }
                if cw > 46.0 && ch > 16.0 && !v.is_nan() {
                    p.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        num(Objective::shown(*v), 1),
                        theme::regular(10.5),
                        t.text,
                    );
                }
            }
        }
        // Axis labels, thinned to fit.
        let every_x = ((40.0 / cw).ceil() as usize).max(1);
        for (x, v) in heat.xs.iter().enumerate().step_by(every_x) {
            p.text(
                pos2(grid.left() + cw * (x as f32 + 0.5), grid.bottom() + 4.0),
                Align2::CENTER_TOP,
                v.to_string(),
                theme::regular(11.0),
                t.text3,
            );
        }
        let every_y = ((16.0 / ch).ceil() as usize).max(1);
        for (y, v) in heat.ys.iter().enumerate().step_by(every_y) {
            p.text(
                pos2(grid.left() - 6.0, grid.bottom() - ch * (y as f32 + 0.5)),
                Align2::RIGHT_CENTER,
                v.to_string(),
                theme::regular(11.0),
                t.text3,
            );
        }
        let mut apply = None;
        if let Some((x, y, v)) = hovered {
            let cell = format!(
                "{} {} · {} {}",
                setup.params[px].title, heat.xs[x], setup.params[py].title, heat.ys[y]
            );
            let value = if v.is_nan() {
                tr("Not run").to_string()
            } else {
                num(Objective::shown(v), 2)
            };
            let value = crate::tip::row(tr(setup.objective.name()), &value);
            let how = tr("Click to put the best of these on the chart");
            let resp = resp.tip(crate::tip::titled(&cell, &format!("{value}\n{how}")));
            if resp.clicked() && !v.is_nan() {
                apply = heat.best[y][x].map(|k| outcome.trials[k].values.clone());
            }
        }
        apply
    }

    fn lab_walk_results(&mut self, ui: &mut Ui, t: &Theme) {
        let Some((setup, r)) = &self.lab.walk else {
            return;
        };
        let f = self.fmt();
        let cards = [
            (tr("Out-of-sample P&L"), f.money(r.out_net), tone(t, r.out_net)),
            (tr("Efficiency"), pct(r.efficiency), t.text),
            (tr("Profitable windows"), pct(r.profitable_windows), t.text),
            (tr("Trades"), r.out_trades.to_string(), t.text),
            (tr("Max drawdown"), f.money(r.out_max_drawdown), t.text),
        ];
        cards_row(ui, t, &cards);
        let tips = tr(
            "Efficiency: out-of-sample profit per bar as a share of in-sample profit per bar. Above 50% is usually read as robust.",
        );
        ui.label(egui::RichText::new(tips).color(t.text3).size(11.5));
        ui.add_space(4.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), self.chart_h()), Sense::hover());
        let xs: Vec<f64> = r.equity.iter().map(|e| e.0 as f64).collect();
        let ys: Vec<f64> = r.equity.iter().map(|e| e.1).collect();
        curve_chart(
            ui,
            t,
            rect,
            &xs,
            &[(&ys, t.accent)],
            None,
            r.initial_capital,
            resp.hover_pos(),
            &|x| time_text(x as i64, &f.tz),
        );
        ui.add_space(6.0);
        let mut heads = vec![tr("Out of sample").to_string()];
        heads.extend(setup.params.iter().map(|p| p.title.clone()));
        heads.extend([tr("In-sample P&L"), tr("Out-of-sample P&L"), tr("Trades")].map(String::from));
        let rows: Vec<Vec<(String, Color32)>> = r
            .windows
            .iter()
            .map(|w| {
                let mut v = vec![(
                    format!("{} — {}", date(w.out_time.0, &f.tz), date(w.out_time.1, &f.tz)),
                    t.text2,
                )];
                for i in 0..setup.params.len() {
                    let s = w.values.as_ref().and_then(|v| v.get(i)).map(|v| v.to_string());
                    v.push((s.unwrap_or_else(|| "—".into()), t.text));
                }
                // Orders sized by equity: the in-sample account and the
                // curve's aren't one size, so only percentages compare.
                for (net, share) in [(w.in_net, w.in_pct), (w.out_net, w.out_pct)] {
                    let shown = if r.sized { pct(share) } else { f.money(net) };
                    v.push((shown, tone(t, share)));
                }
                v.push((w.out_trades.to_string(), t.text));
                v
            })
            .collect();
        grid_table(ui, t, "lab-walk", &heads, &rows);
    }

    fn lab_mc_results(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(r) = &self.lab.mc else {
            return;
        };
        let f = self.fmt();
        // Shuffling never changes the total, so its cards are about drawdowns.
        let cards = if self.lab.setup.mc.method == Resample::Shuffle {
            vec![
                (
                    tr("Net P&L (every run)"),
                    f.money(r.net_profit.p50),
                    tone(t, r.net_profit.p50),
                ),
                (tr("Backtest's max drawdown"), f.money(r.actual_max_drawdown), t.text),
                (tr("Median max drawdown"), pct(r.max_drawdown_pct.p50), t.text),
                (tr("Max drawdown, worst 5%"), pct(r.max_drawdown_pct.p95), t.text),
                (
                    tr("Losing streak, worst 5%"),
                    num(r.longest_losing_streak.p95, 0),
                    t.text,
                ),
                (tr("Chance of ruin"), pct(r.prob_ruin), t.text),
            ]
        } else {
            vec![
                (tr("Median P&L"), f.money(r.net_profit.p50), tone(t, r.net_profit.p50)),
                (tr("P&L, worst 5%"), f.money(r.net_profit.p5), tone(t, r.net_profit.p5)),
                (tr("Median max drawdown"), pct(r.max_drawdown_pct.p50), t.text),
                (tr("Max drawdown, worst 5%"), pct(r.max_drawdown_pct.p95), t.text),
                (tr("Chance of a loss"), pct(r.prob_loss), t.text),
                (tr("Chance of ruin"), pct(r.prob_ruin), t.text),
            ]
        };
        cards_row(ui, t, &cards);
        ui.add_space(4.0);
        let w = ui.available_width();
        let side = w >= 700.0;
        let table_w = if side { 380.0f32.min(w * 0.45) } else { w };
        let chart_w = if side { w - table_w - 12.0 } else { w };
        let (rect, resp) = ui.allocate_exact_size(vec2(chart_w, self.chart_h()), Sense::hover());
        let xs: Vec<f64> = (0..r.bands.len()).map(|i| i as f64).collect();
        let lo: Vec<f64> = r.bands.iter().map(|b| b.0).collect();
        let mid: Vec<f64> = r.bands.iter().map(|b| b.1).collect();
        let hi: Vec<f64> = r.bands.iter().map(|b| b.2).collect();
        curve_chart(
            ui,
            t,
            rect,
            &xs,
            &[(&mid, t.accent)],
            Some((&lo, &hi)),
            r.initial_capital,
            resp.hover_pos(),
            &|x| trf!("After trade {}", x as usize),
        );
        let right = if side {
            Rect::from_min_max(
                pos2(rect.right() + 12.0, rect.top()),
                pos2(rect.right() + 12.0 + table_w, rect.bottom()),
            )
        } else {
            ui.add_space(6.0);
            let (r, _) = ui.allocate_exact_size(vec2(w, 28.0 * 5.0 + 4.0), Sense::hover());
            r
        };
        let mut cu = ui.new_child(egui::UiBuilder::new().max_rect(right));
        let rows = [
            (tr("Net profit"), &r.net_profit, true),
            (tr("Max drawdown"), &r.max_drawdown, true),
            (tr("Max drawdown %"), &r.max_drawdown_pct, false),
            (tr("Losing streak"), &r.longest_losing_streak, false),
        ];
        let rows: Vec<(&str, Vec<(String, Color32)>)> = rows
            .iter()
            .map(|(name, s, money)| {
                let v = |x: f64| {
                    if *money {
                        (crate::strategy::grouped(x, 0), t.text)
                    } else if name.ends_with('%') {
                        (pct(x), t.text)
                    } else {
                        (num(x, 0), t.text)
                    }
                };
                (*name, vec![v(s.p5), v(s.p50), v(s.p95)])
            })
            .collect();
        table(&mut cu, t, "lab-mc", &["5th", tr("Median"), "95th"], &rows);
    }

    fn lab_port_results(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(r) = &self.lab.port else {
            return;
        };
        let f = self.fmt();
        let cards = [
            (tr("Total P&L"), f.money(r.net_profit), tone(t, r.net_profit)),
            (tr("Return"), pct(r.net_profit_pct), tone(t, r.net_profit_pct)),
            (tr("Max drawdown"), pct(r.max_drawdown_pct), t.text),
            (tr("Trades"), r.total_trades.to_string(), t.text),
            (tr("Sharpe"), num(r.sharpe, 3), t.text),
            (tr("Buy & hold"), pct(r.buy_hold_pct), tone(t, r.buy_hold_pct)),
        ];
        cards_row(ui, t, &cards);
        if !self.lab.port_errors.is_empty() {
            ui.label(
                egui::RichText::new(self.lab.port_errors.join(" · "))
                    .color(t.text3)
                    .size(11.5),
            )
            .tip(self.lab.port_errors.join("\n"));
        }
        ui.add_space(4.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), self.chart_h()), Sense::hover());
        let xs: Vec<f64> = r.equity.iter().map(|e| e.0 as f64).collect();
        let ys: Vec<f64> = r.equity.iter().map(|e| e.1).collect();
        curve_chart(
            ui,
            t,
            rect,
            &xs,
            &[(&ys, t.accent)],
            None,
            r.initial_capital,
            resp.hover_pos(),
            &|x| time_text(x as i64, &f.tz),
        );
        ui.add_space(6.0);
        let heads: Vec<String> = [
            tr("Symbol"),
            tr("Net profit"),
            tr("Return"),
            tr("Trades"),
            tr("Profitable"),
            tr("Max drawdown"),
            tr("Buy & hold"),
        ]
        .map(String::from)
        .to_vec();
        let rows: Vec<Vec<(String, Color32)>> = r
            .legs
            .iter()
            .map(|l| {
                let s = &l.summary;
                vec![
                    (l.symbol.clone(), t.text),
                    (f.money(s.net_profit), tone(t, s.net_profit)),
                    (pct(s.net_profit_pct), tone(t, s.net_profit_pct)),
                    (s.total_trades.to_string(), t.text),
                    (pct(s.percent_profitable), t.text),
                    (pct(s.max_drawdown_pct), t.text),
                    (pct(l.buy_hold_pct), tone(t, l.buy_hold_pct)),
                ]
            })
            .collect();
        grid_table(ui, t, "lab-port", &heads, &rows);
    }
}

fn date(ms: i64, tz: &jiff::tz::TimeZone) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .map(|ts| ts.to_zoned(tz.clone()).strftime("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// Which of `bars` a strategy with these dates trades on.
fn in_dates(bars: &[Bar], trade: Option<(i64, i64)>) -> std::ops::Range<usize> {
    let Some((from, to)) = trade else { return 0..bars.len() };
    let a = bars.partition_point(|b| b.time < from);
    a..bars.partition_point(|b| b.time < to).max(a)
}

/// A walk-forward over the strategy's dates, or all of `bars`: each window
/// has the candles there are before it to warm up on.
fn walk(target: &Target, w: &WalkSetup, bars: &[Bar], p: &Progress) -> Result<WalkResult, String> {
    let dates = in_dates(bars, target.lent.about.trade);
    let run = |v: &[PValue], b: &[Bar], from: Option<i64>| {
        let mut t = target.clone();
        if let Some(from) = from {
            let to = t.lent.about.trade.map_or(i64::MAX, |d| d.1);
            t.lent.about.trade = Some((from, to));
        }
        runner(&t, &w.optimize.params)(v, b)
    };
    walkforward::walk_forward_in(w, bars, dates, target.lead, &run, p)
}

/// The headless runner for the optimizer: the chart's strategy with some
/// inputs replaced.
fn runner(target: &Target, params: &[Param]) -> impl Fn(&[PValue], &[Bar]) -> Option<Broker> + Sync + use<> {
    let (meta, base, factory, lent, tf, tz, forming_at) = (
        target.meta,
        target.inputs.clone(),
        target.factory.clone(),
        target.lent.clone(),
        target.tf,
        target.tz.clone(),
        target.forming_at,
    );
    let params = params.to_vec();
    move |values: &[PValue], bars: &[Bar]| {
        let ins = inputs_with(meta, &base, &params, values);
        run_study(meta, &ins, &factory, &lent, bars, tf, &tz, forming_at)
    }
}

fn row(ui: &mut Ui, t: &Theme, label: &str, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        // The label column fits the longest label, in any language.
        let labels = [
            tr("Maximize"),
            tr("Search"),
            tr("Runs"),
            tr("Fewest trades"),
            tr("In-sample bars"),
            tr("Out-of-sample bars"),
            tr("Anchored"),
            tr("Method"),
            tr("Ruin at drawdown"),
            tr("Symbols"),
            tr("Bars per symbol"),
        ];
        let w = (crate::widgets::widest(ui, theme::regular(13.0), labels) + 10.0).clamp(118.0, 175.0);
        let (r, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
        let text = crate::format::elide_to(ui.painter(), label, &theme::regular(13.0), w - 6.0);
        if text != label {
            resp.tip(label);
        }
        ui.painter().text(
            r.left_center(),
            Align2::LEFT_CENTER,
            text,
            theme::regular(13.0),
            t.text2,
        );
        control(ui);
    });
}

/// Low → high: from a faint wash to the accent.
fn heat_color(t: &Theme, k: f32) -> Color32 {
    let k = k.clamp(0.0, 1.0);
    let base = t.card;
    let lerp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * (0.12 + 0.88 * k)) as u8;
    Color32::from_rgb(
        lerp(base.r(), t.accent.r()),
        lerp(base.g(), t.accent.g()),
        lerp(base.b(), t.accent.b()),
    )
}

fn cards_row(ui: &mut Ui, t: &Theme, cards: &[(&str, String, Color32)]) {
    let gap = 8.0;
    let avail = ui.available_width();
    let per_row = (((avail + gap) / (150.0 + gap)).floor() as usize).clamp(1, cards.len());
    let w = (avail - gap * (per_row - 1) as f32) / per_row as f32;
    let mut nth = 0;
    for chunk in cards.chunks(per_row) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (label, value, c) in chunk {
                let alpha = cursor::part(ui, cursor::Scene::Lab, nth);
                nth += 1;
                cursor::faded(ui, alpha, |ui| kpi(ui, t, w, false, label, value, "", *c));
            }
        });
        ui.add_space(gap * 0.6);
    }
}

/// Each column's width in a `grid_table`: its values always fit, its
/// heading as far as `HEAD_MOST` (a long input's name is cut short). Room
/// to spare is shared out, up to `SPREAD` a column.
fn column_widths(ui: &Ui, heads: &[String], rows: &[Vec<(String, Color32)>], avail: f32) -> Vec<f32> {
    const HEAD_MOST: f32 = 124.0;
    const SPREAD: f32 = 160.0;
    let (head, cell) = (theme::medium(12.0), theme::regular(12.5));
    let mut widths: Vec<f32> = (0..heads.len())
        .map(|k| {
            let values = rows.iter().filter_map(|r| r.get(k)).map(|(s, _)| s.as_str());
            let values = crate::widgets::widest(ui, cell.clone(), values);
            let title = crate::widgets::widest(ui, head.clone(), [heads[k].as_str()]).min(HEAD_MOST);
            (values.max(title) + 18.0).ceil().max(64.0)
        })
        .collect();
    let spare = (avail - widths.iter().sum::<f32>()).max(0.0) / widths.len().max(1) as f32;
    for w in &mut widths {
        *w = (*w + spare).min(w.max(SPREAD));
    }
    widths
}

/// A simple table with a header, rows scrolling under it. Too wide for the
/// panel, it scrolls sideways.
fn grid_table(ui: &mut Ui, t: &Theme, id: &str, heads: &[String], rows: &[Vec<(String, Color32)>]) {
    let widths = column_widths(ui, heads, rows, ui.available_width());
    let table_w = widths.iter().sum::<f32>();
    let row_h = 24.0;
    // Column `k`'s cell in a row, without its padding: the first column
    // reads from the left, the rest from the right.
    let cell = |k: usize, r: Rect| {
        let left = r.left() + widths[..k].iter().sum::<f32>();
        Rect::from_x_y_ranges(left + 6.0..=left + widths[k] - 8.0, r.y_range())
    };
    let anchor = |k: usize, c: Rect| {
        if k == 0 {
            (c.left_center(), Align2::LEFT_CENTER)
        } else {
            (c.right_center(), Align2::RIGHT_CENTER)
        }
    };
    egui::ScrollArea::horizontal().id_salt((id, "h")).show(ui, |ui| {
        ui.set_min_width(table_w);
        let (r, _) = ui.allocate_exact_size(vec2(table_w, row_h), Sense::hover());
        let font = theme::medium(12.0);
        for (k, h) in heads.iter().enumerate() {
            let c = cell(k, r);
            let shown = crate::format::elide_to(ui.painter(), h, &font, c.width());
            let (at, align) = anchor(k, c);
            ui.painter().text(at, align, &shown, font.clone(), t.text3);
            if shown != *h {
                ui.interact(c, ui.id().with((id, "head", k)), Sense::hover()).tip(h);
            }
        }
        ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, t.border));
        for (nth, row) in rows.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(table_w, row_h), Sense::hover());
            let alpha = cursor::part(ui, cursor::Scene::Lab, nth);
            cursor::wash(ui, t, r, alpha);
            let mut p = ui.painter().clone();
            p.multiply_opacity(alpha);
            p.rect_filled(
                r,
                CornerRadius::same(4),
                crate::motion::with_alpha(t.hover_wash(), crate::motion::hover(&resp)),
            );
            for (k, (text, color)) in row.iter().enumerate() {
                let (at, align) = anchor(k, cell(k, r));
                p.text(at, align, text, theme::regular(12.5), *color);
            }
        }
    });
}

/// Lines (and an optional shaded band) over `xs`, with a dashed baseline
/// and a hover read-out.
#[allow(clippy::too_many_arguments)]
fn curve_chart(
    ui: &Ui,
    t: &Theme,
    rect: Rect,
    xs: &[f64],
    lines: &[(&[f64], Color32)],
    band: Option<(&[f64], &[f64])>,
    base: f64,
    hover: Option<egui::Pos2>,
    x_label: &dyn Fn(f64) -> String,
) {
    let p = ui.painter_at(cursor::clip(ui, cursor::Scene::Lab, rect));
    p.rect(
        rect,
        CornerRadius::same(8),
        t.card,
        Stroke::new(1.0, t.border),
        egui::StrokeKind::Inside,
    );
    let n = xs.len();
    if n < 2 {
        return;
    }
    let plot = Rect::from_min_max(rect.min + vec2(10.0, 10.0), rect.max - vec2(84.0, 22.0));
    let mut lo = base;
    let mut hi = base;
    for v in lines
        .iter()
        .flat_map(|(ys, _)| ys.iter())
        .chain(band.iter().flat_map(|(a, b)| a.iter().chain(b.iter())))
    {
        if v.is_finite() {
            lo = lo.min(*v);
            hi = hi.max(*v);
        }
    }
    if hi <= lo {
        hi = lo + 1.0;
    }
    let pad = (hi - lo) * 0.06;
    let (lo, hi) = (lo - pad, hi + pad);
    let (x0, x1) = (xs[0], xs[n - 1]);
    let sx = |x: f64| plot.left() + ((x - x0) / (x1 - x0).max(1e-9)) as f32 * plot.width();
    let sy = |y: f64| plot.bottom() - ((y - lo) / (hi - lo)) as f32 * plot.height();
    // Grid and price labels.
    for k in 0..=4 {
        let v = lo + (hi - lo) * k as f64 / 4.0;
        let y = sy(v);
        p.hline(plot.x_range(), y, Stroke::new(1.0, t.border.gamma_multiply(0.5)));
        p.text(
            pos2(plot.right() + 8.0, y),
            Align2::LEFT_CENTER,
            crate::strategy::grouped(v, 0),
            theme::regular(11.0),
            t.text3,
        );
    }
    let by = sy(base);
    let mut x = plot.left();
    while x < plot.right() {
        p.hline(x..=(x + 4.0).min(plot.right()), by, Stroke::new(1.0, t.text3));
        x += 8.0;
    }
    // At most ~2 points per pixel.
    let step = (n / (plot.width() as usize * 2).max(1)).max(1);
    if let Some((a, b)) = band {
        let mut mesh = egui::Mesh::default();
        let fill = t.accent.gamma_multiply(0.15);
        let idx: Vec<usize> = (0..n).step_by(step).chain(std::iter::once(n - 1)).collect();
        for (k, &i) in idx.iter().enumerate() {
            mesh.colored_vertex(pos2(sx(xs[i]), sy(a[i])), fill);
            mesh.colored_vertex(pos2(sx(xs[i]), sy(b[i])), fill);
            if k > 0 {
                let j = (k as u32) * 2;
                mesh.add_triangle(j - 2, j - 1, j);
                mesh.add_triangle(j - 1, j, j + 1);
            }
        }
        p.add(mesh);
    }
    for (ys, c) in lines {
        let pts: Vec<egui::Pos2> = (0..n)
            .step_by(step)
            .chain(std::iter::once(n - 1))
            .filter(|i| ys[*i].is_finite())
            .map(|i| pos2(sx(xs[i]), sy(ys[i])))
            .collect();
        p.add(egui::Shape::line(pts, Stroke::new(1.6, *c)));
    }
    if let Some(h) = hover.filter(|h| plot.contains(*h)) {
        let x = x0 + ((h.x - plot.left()) / plot.width()) as f64 * (x1 - x0);
        let i = xs.partition_point(|v| *v < x).min(n - 1);
        let px = sx(xs[i]);
        p.vline(px, plot.y_range(), Stroke::new(1.0, t.text3));
        let mut text = x_label(xs[i]);
        for (ys, _) in lines {
            text.push_str(&format!("\n{}", crate::strategy::grouped(ys[i], 2)));
        }
        if let Some((a, b)) = band {
            text.push_str(&format!(
                "\n5–95%: {} – {}",
                crate::strategy::grouped(a[i], 0),
                crate::strategy::grouped(b[i], 0)
            ));
        }
        let g = p.layout_no_wrap(text, theme::regular(11.5), t.text);
        let size = g.size() + vec2(14.0, 10.0);
        let mut at = pos2(px + 10.0, plot.top() + 6.0);
        if at.x + size.x > rect.right() {
            at.x = px - 10.0 - size.x;
        }
        let r = Rect::from_min_size(at, size);
        p.rect(
            r,
            CornerRadius::same(6),
            t.elevated,
            Stroke::new(1.0, t.border),
            egui::StrokeKind::Inside,
        );
        p.galley(r.min + vec2(7.0, 5.0), g, t.text);
    }
    p.text(
        pos2(plot.left(), rect.bottom() - 6.0),
        Align2::LEFT_BOTTOM,
        x_label(x0),
        theme::regular(11.0),
        t.text3,
    );
    p.text(
        pos2(plot.right(), rect.bottom() - 6.0),
        Align2::RIGHT_BOTTOM,
        x_label(x1),
        theme::regular(11.0),
        t.text3,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_ranges_bracket_the_default() {
        let spec = opentern_series::study::InputSpec {
            id: "len",
            title: "Length",
            kind: InputKind::Int {
                min: 1,
                max: 500,
                step: 1,
            },
            default: Value::Int(14),
            group: None,
            presentation: Default::default(),
        };
        let r = default_row(&spec).expect("row");
        assert_eq!(
            r.range,
            Range::Int {
                from: 7,
                to: 28,
                step: 2
            }
        );
        let f = opentern_series::study::InputSpec {
            id: "mult",
            title: "Mult",
            kind: InputKind::Float {
                min: 0.0,
                max: 50.0,
                step: 0.1,
            },
            default: Value::Float(2.0),
            group: None,
            presentation: Default::default(),
        };
        match default_row(&f).expect("row").range {
            Range::Float { from, to, step } => {
                assert_eq!((from, to), (1.0, 4.0));
                assert!((step - 0.3).abs() < 1e-9, "{step}");
            }
            r => panic!("{r:?}"),
        }
    }

    /// The optimizer reruns a real Pine strategy headlessly, and the best
    /// run's inputs reproduce its numbers on the chart.
    #[test]
    fn optimizes_a_pine_strategy() {
        let src = r#"//@version=5
strategy("Cross", overlay=true, initial_capital=10000)
fast = input.int(5, "Fast", minval=1)
slow = input.int(20, "Slow", minval=1)
if ta.crossover(ta.sma(close, fast), ta.sma(close, slow))
    strategy.entry("L", strategy.long)
if ta.crossunder(ta.sma(close, fast), ta.sma(close, slow))
    strategy.close("L")
"#;
        let script = opentern_pine::compile(src, "cross.pine", opentern_pine::Env::default()).expect("compiles");
        let meta = script.meta();
        let bars: Vec<Bar> = (0..800)
            .map(|i| {
                let x = i as f64;
                let c = 100.0 + x * 0.03 + (x / 9.0).sin() * 5.0 + (x / 31.0).cos() * 7.0;
                Bar {
                    time: 1_600_000_000_000 + i as i64 * 3_600_000,
                    open: c - 0.2,
                    high: c + 1.0,
                    low: c - 1.0,
                    close: c,
                    quote_volume: None,
                    volume: 10.0,
                }
            })
            .collect();
        let target = Target {
            uid: 1,
            meta,
            inputs: meta.default_inputs(),
            factory: script.factory(),
            build: None,
            feeds: Default::default(),
            lent: Lent::default(),
            tf: Timeframe::parse("1h").expect("tf"),
            tz: jiff::tz::TimeZone::UTC,
            forming_at: None,
            lead: 0,
        };
        let setup = Setup {
            params: vec![
                Param {
                    id: meta.inputs[0].id.to_string(),
                    title: "Fast".into(),
                    range: Range::Int {
                        from: 3,
                        to: 12,
                        step: 3,
                    },
                },
                Param {
                    id: meta.inputs[1].id.to_string(),
                    title: "Slow".into(),
                    range: Range::Int {
                        from: 20,
                        to: 50,
                        step: 10,
                    },
                },
            ],
            method: Method::Grid,
            objective: Objective::NetProfit,
            min_trades: 1,
            seed: 1,
        };
        let run = runner(&target, &setup.params);
        let out = optimize::optimize(&setup, &bars, &run, &Progress::default()).expect("runs");
        assert_eq!(out.trials.len(), 16);
        assert!(out.trials.iter().all(|t| !t.failed));
        let best = out.best().expect("best");
        let ins = inputs_with(meta, &meta.default_inputs(), &setup.params, &best.values);
        let b = run_study(
            meta,
            &ins,
            &script.factory(),
            &target.lent,
            &bars,
            target.tf,
            &target.tz,
            None,
        )
        .expect("runs");
        let s = opentern_engine::quant::Summary::of_run(&b, &bars);
        assert_eq!(s.net_profit, best.summary.net_profit);
        // Different inputs give different results.
        let distinct: std::collections::HashSet<String> = out
            .trials
            .iter()
            .map(|t| format!("{:.6}", t.summary.net_profit))
            .collect();
        assert!(distinct.len() > 4, "{distinct:?}");
    }

    /// A strategy that reads another indicator, or fills on a Heikin Ashi
    /// chart's traded bars, gives in the lab what its Strategy Report has,
    /// whatever time zone the chart shows.
    #[test]
    fn a_lab_run_matches_the_report() {
        let mut d = crate::drive::Driver::new("lab-lent");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("lent.pine"),
            "//@version=6\nstrategy(\"Lent\", overlay = true, fill_orders_on_standard_ohlc = true)\n\
             src = input.source(close, \"Source\")\nlen = input.int(5, \"Length\")\n\
             if chart.is_heikinashi and ta.crossover(src, ta.sma(src, len))\n    strategy.entry(\"L\", strategy.long)\n\
             if session.isfirstbar\n    strategy.close(\"L\")\n",
        )
        .unwrap();
        d.app.set_interval(Timeframe::parse("1h").unwrap());
        let mut style = d.app.chart.style.clone();
        style.kind = crate::chart::style::SeriesKind::HeikinAshi;
        d.app.set_chart_style(style);
        d.app.add_study(opentern_series::builtins::by_id("rsi").unwrap());
        d.app.add_script("lent.pine");
        d.wait(|a| a.strategies.runs.iter().any(|r| !r.broker.trades.is_empty()));
        let rsi = d
            .app
            .chart
            .studies
            .iter()
            .find(|s| s.inst.meta.id == "rsi")
            .unwrap()
            .uid;
        let uid = d.app.strategies.runs[0].uid;
        let study = d.app.chart.studies.iter().find(|s| s.uid == uid).unwrap();
        let (meta, mut ins) = (study.inst.meta, study.inst.inputs.clone());
        ins.set(meta.inputs[0].id, Value::Text(format!("study:{rsi}:0")));
        // (As many trades by chance isn't the same ones.)
        let made = |a: &crate::app::App| -> Vec<i64> {
            let t = &a.strategies.runs[0].broker.trades;
            t.iter().map(|t| t.entry_time).collect()
        };
        let before = made(&d.app);
        d.app.chart.set_inputs(uid, &ins);
        d.app.chart.tz = jiff::tz::TimeZone::get("Asia/Kolkata").unwrap();
        d.wait(|a| made(a) != before);
        for _ in 0..5 {
            d.frame(vec![]);
        }
        let target = d.app.lab_target().unwrap();
        let bars = d.app.chart.bars.clone();
        let run = |bars: &[Bar]| runner(&target, &[])(&[], bars).unwrap();
        let (lab, report) = (run(&bars), &d.app.strategies.runs[0].broker);
        assert!(report.trades.len() > 5, "{}", report.trades.len());
        assert_eq!(lab.trades.len(), report.trades.len());
        for (a, b) in lab.trades.iter().zip(&report.trades) {
            assert_eq!(
                (a.entry_time, a.entry_price, a.exit_price),
                (b.entry_time, b.entry_price, b.exit_price)
            );
        }
        // A stretch of the bars reads the same stretch of the RSI: with the
        // average warmed up, it trades where the whole run does.
        let from = bars.len() / 2;
        let part = run(&bars[from..]);
        let settled = bars[from + 60].time;
        let after =
            |b: &Broker| -> Vec<i64> { b.trades.iter().map(|t| t.entry_time).filter(|t| *t > settled).collect() };
        assert!(!after(&part).is_empty());
        assert_eq!(after(&part), after(&lab));
        // Another symbol has no such line: the portfolio says so.
        d.app.lab.setup.mode = Mode::Portfolio;
        d.app.lab_run();
        assert!(
            d.app.lab.status.contains("reads another indicator"),
            "{}",
            d.app.lab.status
        );
    }

    /// The same with dates of its own: the optimizer's and the walk-forward's
    /// runs, and the portfolio's, are the report's.
    #[test]
    fn the_lab_runs_on_the_strategys_dates() {
        use crate::chart::range::TestRange;
        let mut d = crate::drive::Driver::new("lab-dates");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("dated.pine"),
            "//@version=6\nstrategy(\"Dated\", overlay = true)\nlen = input.int(5, \"Length\")\n\
             if ta.crossover(close, ta.sma(close, len))\n    strategy.entry(\"L\", strategy.long)\n\
             if ta.crossunder(close, ta.sma(close, len))\n    strategy.close(\"L\")\n",
        )
        .unwrap();
        d.app.set_interval(Timeframe::parse("1h").unwrap());
        d.app.add_script("dated.pine");
        d.wait(|a| a.strategies.runs.iter().any(|r| !r.broker.trades.is_empty()));
        let uid = d.app.strategies.runs[0].uid;
        d.app.chart.set_range(uid, Some(TestRange::Months3));
        // Not while its history is on the way (the demo has it all at once),
        // which it says only until then.
        d.app.chart.studies.iter_mut().for_each(|s| s.waits = s.uid == uid);
        d.app.lab_run();
        assert!(d.app.lab.job.is_none());
        assert_eq!(d.app.lab.status, STILL_LOADING);
        d.wait(|a| {
            let r = &a.strategies.runs[0];
            !r.loading && r.broker.span.is_some() && !r.broker.trades.is_empty()
        });
        d.wait(|a| a.lab.status.is_empty());
        let run = &d.app.strategies.runs[0];
        let bars = d.app.chart.bars.clone();
        let w = run.broker.window(&bars);
        assert!(w.start >= crate::chart::range::WARM && w.end == bars.len(), "{w:?}");
        assert!(run.curves.time[0] == bars[w.start].time && run.curves.pnl.len() == w.len());
        assert_eq!(run.curves.at, w.start);
        assert!(run.broker.fills.iter().all(|f| w.contains(&f.bar)));
        // The optimizer: the inputs as they are come to the report.
        let target = d.app.lab_target().unwrap();
        let b = runner(&target, &[])(&[], &bars).unwrap();
        assert_eq!(b.trades, run.broker.trades);
        assert_eq!(
            format!("{:?}", opentern_engine::Report::new(&b, &bars)),
            format!("{:?}", run.report)
        );
        let net = run.report.all.net_profit;
        d.app.lab.setup.mode = Mode::Optimize;
        d.app.lab_params(target.meta)[0].on = true;
        d.app.lab_params(target.meta)[0].range = Range::Int {
            from: 5,
            to: 7,
            step: 1,
        };
        d.app.lab_run();
        d.wait(|a| a.lab.opt.is_some());
        let (_, o, _) = d.app.lab.opt.as_ref().unwrap();
        let five = o.trials.iter().find(|t| t.values == [PValue::Int(5)]).unwrap();
        assert_eq!(five.summary.net_profit, net);
        // Walk-forward keeps to the dates, warmed up from its first window:
        // the first in-sample piece trades as the report does.
        d.app.lab.setup.mode = Mode::WalkForward;
        (d.app.lab.setup.in_sample, d.app.lab.setup.out_sample) = (400, 200);
        d.app.lab_params(target.meta)[0].range = Range::Int {
            from: 5,
            to: 5,
            step: 1,
        };
        d.app.lab_run();
        d.wait(|a| a.lab.walk.is_some());
        let (_, r) = d.app.lab.walk.as_ref().unwrap();
        assert_eq!(r.windows[0].in_time.0, bars[w.start].time);
        assert_eq!(r.windows.last().unwrap().out_time.1, bars[w.end - 1].time);
        let cut = r.windows[0].in_time.1;
        let there = d.app.strategies.runs[0]
            .broker
            .trades
            .iter()
            .filter(|t| t.exit_time <= cut);
        assert_eq!(r.windows[0].in_sample.total_trades, there.count());
        // The portfolio's other symbols go back as far.
        d.app.lab.setup.mode = Mode::Portfolio;
        d.app.lab_run();
        d.wait(|a| a.lab.port.is_some());
        let r = d.app.lab.port.as_ref().unwrap();
        let rows: f64 = r.legs.iter().map(|l| l.summary.net_profit).sum();
        assert!((r.net_profit - rows).abs() < 1e-6, "{} {rows}", r.net_profit);
        let from = run_from(&d.app);
        assert!(
            r.equity[0].0 >= from && r.equity[0].0 < from + 4 * 86_400_000,
            "{from} {:?}",
            r.equity[0]
        );
        assert!(r.legs.iter().filter(|l| l.summary.total_trades > 0).count() > 1);
    }

    /// Without dates too: a walk-forward window warms up on the candles
    /// before it and trades only its own, whatever the language.
    #[test]
    fn windows_warm_up_in_every_language() {
        let pine = "//@version=6\nstrategy(\"Mean\", overlay = true, initial_capital = 10000, \
                    default_qty_type = strategy.percent_of_equity, default_qty_value = 100)\n\
                    len = input.int(100, \"Length\")\nm = ta.sma(close, len)\n\
                    if close > m and strategy.position_size == 0\n    strategy.entry(\"L\", strategy.long)\n\
                    if close < m\n    strategy.close(\"L\")\n";
        let luau = "strategy(\"Mean\", { overlay = true, initial_capital = 10000, margin_long = 100, \
                    default_qty_type = \"percent_of_equity\", default_qty_value = 100 })\n\
                    local len = input.int(\"Length\", 100)\nfunction on_bar(bar)\n  local m = ta.sma(bar.close, len)\n  \
                    if bar.close > m and strategy.position_size() == 0 then strategy.entry(\"L\", \"long\") end\n  \
                    if bar.close < m then strategy.close(\"L\") end\nend\n";
        let js = "strategy(\"Mean\", { overlay: true, initial_capital: 10000, margin_long: 100, \
                  default_qty_type: \"percent_of_equity\", default_qty_value: 100 });\n\
                  const len = input.int(\"Length\", 100);\nfunction on_bar(bar) {\n  const m = ta.sma(bar.close, len);\n  \
                  if (bar.close > m && strategy.position_size() == 0) strategy.entry(\"L\", \"long\");\n  \
                  if (bar.close < m) strategy.close(\"L\");\n}\n";
        let mut nets = Vec::new();
        for (name, src) in [("mean.pine", pine), ("mean.luau", luau), ("mean.js", js)] {
            let mut d = crate::drive::Driver::new(&format!("lab-warm-{}", name.replace('.', "-")));
            let dir = d.app.scripts_dir();
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(name), src).unwrap();
            d.app.add_script(name);
            d.wait(|a| a.strategies.runs.iter().any(|r| !r.broker.trades.is_empty()));
            let target = d.app.lab_target().unwrap();
            let bars = d.app.chart.bars.clone();
            assert!(target.lent.about.trade.is_none() && target.lead >= crate::chart::range::WARM);
            // From bar 300 on, its 100 bars are in: it trades at once.
            let mut t = target.clone();
            t.lent.about.trade = Some((bars[300].time, i64::MAX));
            let b = runner(&t, &[])(&[], &bars[..600]).unwrap();
            assert!(b.fills.iter().all(|f| f.bar > 300), "{name}");
            assert!(b.fills[0].bar < 400, "{name}: {}", b.fills[0].bar);
            assert_eq!(b.equity[300], b.props.initial_capital);
            let w = WalkSetup {
                optimize: Setup {
                    params: vec![Param {
                        id: target.meta.inputs[0].id.to_string(),
                        title: "Length".into(),
                        range: Range::Int {
                            from: 50,
                            to: 100,
                            step: 50,
                        },
                    }],
                    method: Method::Grid,
                    objective: Objective::NetProfit,
                    min_trades: 1,
                    seed: 1,
                },
                in_sample: 200,
                out_sample: 50,
                anchored: false,
            };
            let r = walk(&target, &w, &bars, &Progress::default()).unwrap();
            assert!(r.sized && r.windows.len() > 3, "{name}");
            // What a window trades in-sample is what its warmed-up run does.
            let win = r
                .windows
                .iter()
                .find(|w| w.in_from >= 100 && w.values.is_some())
                .unwrap();
            let mut t = target.clone();
            t.lent.about.trade = Some((bars[win.in_from].time, i64::MAX));
            let from = win.in_from.saturating_sub(target.lead);
            let b = runner(&t, &w.optimize.params)(win.values.as_ref().unwrap(), &bars[from..win.out_to]).unwrap();
            let at = |k: usize| b.equity[k - from - 1];
            assert!(
                (win.in_net - (at(win.in_to) - b.props.initial_capital)).abs() < 1e-6,
                "{name}"
            );
            assert!(
                (win.out_pct - (at(win.out_to) / at(win.in_to) - 1.0) * 100.0).abs() < 1e-9,
                "{name}"
            );
            nets.push((r.out_net, r.efficiency, r.out_trades));
        }
        for n in &nets[1..] {
            assert!((n.0 - nets[0].0).abs() < 1e-6 && n.2 == nets[0].2, "{nets:?}");
        }
    }

    /// What the warm-up costs, on a grid of a few hundred.
    #[test]
    #[ignore = "prints timings"]
    fn walk_forward_timing() {
        let src = "//@version=6\nstrategy(\"Cross\")\na = input.int(5, \"A\")\nb = input.int(20, \"B\")\n\
                   if ta.crossover(ta.sma(close, a), ta.sma(close, b))\n    strategy.entry(\"L\", strategy.long)\n\
                   if ta.crossunder(ta.sma(close, a), ta.sma(close, b))\n    strategy.close(\"L\")\n";
        let mut d = crate::drive::Driver::new("lab-timing");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("timing.pine"), src).unwrap();
        d.app.add_script("timing.pine");
        d.wait(|a| a.strategies.runs.iter().any(|r| !r.broker.trades.is_empty()));
        let mut target = d.app.lab_target().unwrap();
        let ids: Vec<&str> = target.meta.inputs.iter().map(|i| i.id).collect();
        let (a, b) = (ids[0].to_string(), ids[1].to_string());
        let by = |id: String, from: i64, to: i64| Param {
            title: id.clone(),
            id,
            range: Range::Int { from, to, step: 1 },
        };
        let w = WalkSetup {
            optimize: Setup {
                params: vec![by(a, 3, 17), by(b, 20, 39)],
                method: Method::Grid,
                objective: Objective::NetProfit,
                min_trades: 1,
                seed: 1,
            },
            in_sample: 500,
            out_sample: 100,
            anchored: false,
        };
        let one = d.app.chart.bars.clone();
        let step = one[1].time - one[0].time;
        let bars: Vec<Bar> = (0..2500)
            .map(|i| Bar {
                time: one[0].time + i as i64 * step,
                ..one[i % one.len()]
            })
            .collect();
        for lead in [0, 500, 0, 500] {
            target.lead = lead;
            let at = Instant::now();
            let r = walk(&target, &w, &bars, &Progress::default()).unwrap();
            println!(
                "{} windows × 300 runs, {lead} to warm up: {:?}",
                r.windows.len(),
                at.elapsed()
            );
        }
    }

    fn run_from(a: &crate::app::App) -> i64 {
        a.chart.studies.iter().find_map(|s| s.trade).unwrap().0
    }

    /// The whole flow in the real app: Strategy settings override the
    /// script's properties, and every lab mode runs and shows its results.
    #[test]
    fn strategy_settings_and_every_lab_mode() {
        let mut d = crate::drive::Driver::new("lab");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("cross.pine"),
            "//@version=5\nstrategy(\"Cross\", overlay = true, initial_capital = 20000)\n\
             fast = input.int(5, \"Fast\", minval = 1)\nslow = input.int(20, \"Slow\", minval = 1)\n\
             f = ta.sma(close, fast)\ns = ta.sma(close, slow)\n\
             if ta.crossover(f, s)\n    strategy.entry(\"L\", strategy.long)\nif ta.crossunder(f, s)\n    strategy.close(\"L\")\n",
        )
        .unwrap();
        d.app.add_script("cross.pine");
        d.wait(|a| a.strategies.runs.iter().any(|r| !r.broker.trades.is_empty()));
        assert_eq!(d.app.strategies.runs[0].broker.props.initial_capital, 20_000.0);

        // Strategy settings: the dialog opens; overrides rerun the script.
        let uid = d.app.strategies.runs[0].uid;
        d.app.open_strategy_props(uid);
        assert!(matches!(d.app.modal, Some(crate::dialogs::Modal::StrategyProps(_))));
        d.frame(vec![]);
        d.app.modal = None;
        d.app.set_strategy_overrides(
            "cross.pine",
            serde_json::json!({"initial_capital": 5000.0, "commission_value": 0.1}),
        );
        d.wait(|a| {
            a.strategies
                .runs
                .first()
                .is_some_and(|r| r.broker.props.initial_capital == 5000.0)
        });
        assert_eq!(d.app.strategies.runs[0].broker.props.commission_value, 0.1);
        assert_eq!(d.app.strategy_overrides("cross.pine")["initial_capital"], 5000.0);

        // Optimize, then put the best inputs on the chart.
        d.app.layout.tab = Some(crate::shell::Tab::Lab);
        d.app.lab_autorun("optimize");
        d.wait(|a| a.lab.opt.is_some());
        let best = d
            .app
            .lab
            .opt
            .as_ref()
            .and_then(|(_, o, _)| o.best().cloned())
            .expect("a best run");
        d.app.lab_apply(&best.values);
        d.wait(|a| {
            a.strategies
                .runs
                .first()
                .is_some_and(|r| (r.report.all.net_profit - best.summary.net_profit).abs() < 1e-6)
        });
        d.app.lab.view = OptView::Heatmap;
        for _ in 0..3 {
            d.frame(vec![]);
        }

        // The other modes.
        d.app.lab.setup.in_sample = 200;
        d.app.lab.setup.out_sample = 50;
        for (mode, done) in [
            (Mode::WalkForward, (|a: &App| a.lab.walk.is_some()) as fn(&App) -> bool),
            (Mode::MonteCarlo, |a: &App| a.lab.mc.is_some()),
            (Mode::Portfolio, |a: &App| a.lab.port.is_some()),
        ] {
            d.app.lab.setup.mode = mode;
            d.app.lab_run();
            d.wait(done);
            assert!(d.app.lab.job.is_none());
            for _ in 0..3 {
                d.frame(vec![]);
            }
        }
        let walk = &d.app.lab.walk.as_ref().unwrap().1;
        assert!(!walk.windows.is_empty(), "{}", d.app.lab.status);
        let port = d.app.lab.port.as_ref().unwrap();
        assert!(port.legs.len() >= 2, "{}", d.app.lab.status);
        // Each symbol got an equal share of the (overridden) capital.
        assert!((port.initial_capital - 5000.0).abs() < 1e-6);
        // Exports land in the workspace.
        d.app.lab_export(false);
        let n = &d.app.notes.list[0];
        assert_eq!(n.title, "Results saved");
        assert!(n.path.as_ref().is_some_and(|p| p.is_file()), "{}", n.body);
        assert_eq!(d.app.panics, 0);
    }

    /// Monte Carlo takes the report's trades, so not while new inputs' are
    /// still being worked out: it would shuffle the last inputs'.
    #[test]
    fn monte_carlo_waits_for_the_strategys_trades() {
        let mut d = crate::drive::Driver::new("lab-mc-waits");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("waits.pine"),
            "//@version=5\nstrategy(\"Waits\", overlay = true)\nn = input.int(5, \"Length\", minval = 1)\n\
             if ta.crossover(close, ta.sma(close, n))\n    strategy.entry(\"L\", strategy.long)\n\
             if ta.crossunder(close, ta.sma(close, n))\n    strategy.close(\"L\")\n",
        )
        .unwrap();
        d.app.add_script("waits.pine");
        d.wait(|a| a.strategies.runs.iter().any(|r| !r.broker.trades.is_empty()));
        let uid = d.app.strategies.runs[0].uid;
        let before = d.app.strategies.runs[0].broker.trades.len();
        let study = d.app.chart.studies.iter().find(|s| s.uid == uid).unwrap();
        let mut inputs = study.inst.inputs.clone();
        let first = study.inst.meta.inputs[0].id;
        inputs.set(first, opentern_series::study::Value::Int(40));
        d.app.lab.setup.mode = Mode::MonteCarlo;
        // As in the app: off the UI thread.
        d.app.chart.background = true;
        d.app.chart.set_inputs(uid, &inputs);
        d.app.lab_run();
        assert!(d.app.lab.job.is_none());
        assert_eq!(d.app.lab.status, STILL_LOADING);
        d.wait(|a| a.lab.status.is_empty());
        d.app.lab_run();
        d.wait(|a| a.lab.mc.is_some());
        let now = d.app.strategies.runs[0].broker.trades.len();
        assert_ne!(before, now);
        assert_eq!(d.app.lab.mc.as_ref().unwrap().trades, now);
    }

    /// The modes, Export, Run and the dates never lie over each other, in the
    /// smallest window too, before a run as after one.
    #[test]
    fn the_top_row_fits_the_smallest_window() {
        let mut d = crate::drive::Driver::new("lab-row");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("row.pine"),
            "//@version=5\nstrategy(\"Row\", overlay = true)\nn = input.int(5, \"Length\", minval = 1)\n\
             if ta.crossover(close, ta.sma(close, n))\n    strategy.entry(\"L\", strategy.long)\n\
             if ta.crossunder(close, ta.sma(close, n))\n    strategy.close(\"L\")\n",
        )
        .unwrap();
        d.app.add_script("row.pine");
        d.wait(|a| a.strategies.runs.iter().any(|r| !r.broker.trades.is_empty()));
        d.app.layout.tab = Some(crate::shell::Tab::Lab);
        d.app.layout.panel_h = 320.0;
        for ran in [false, true] {
            if ran {
                d.app.lab_autorun("monte carlo");
                d.wait(|a| a.lab.mc.is_some());
            }
            for width in [1000.0, 1100.0, 1200.0, 1400.0, 1800.0] {
                d.screen = vec2(width, 640.0);
                for _ in 0..40 {
                    d.frame(vec![]);
                }
                let uid = d.app.strategies.runs[0].uid;
                let dates = d.app.dates_text(uid);
                let run = d
                    .text_rect(&format!("{}  Run", ph::PLAY))
                    .unwrap_or_else(|| panic!("no Run at {width}"));
                let mut row = vec![run, d.text_rect(&dates).expect("the dates")];
                row.extend(Mode::ALL.iter().flat_map(|m| d.text_rects(m.title())));
                row.extend(d.text_rects("Export"));
                row.retain(|r| (r.center().y - run.center().y).abs() < 8.0);
                assert!(row.len() >= 3 + usize::from(ran), "{width}: {row:?}");
                row.sort_by(|a, b| a.left().total_cmp(&b.left()));
                for w in row.windows(2) {
                    assert!(w[0].right() < w[1].left(), "{width}, ran {ran}: {row:?}");
                }
            }
        }
    }

    /// A portfolio run of `src` over three symbols whose series `answer`
    /// makes, and what was fetched.
    fn portfolio_of(
        src: &'static str,
        answer: impl Fn(&Symbol, Timeframe, usize) -> Option<Result<Vec<Bar>, String>>,
        cancel: bool,
    ) -> (PortDone, Vec<(String, String)>) {
        let feeds = opentern_pine::Feeds::default();
        let store = feeds.clone();
        let build: Build = Arc::new(move |s: &Symbol, extra: &serde_json::Value| {
            let mut e = crate::pine_host::env_of(s);
            e.feeds = store.clone();
            let script = opentern_pine::compile(src, "p.pine", e)
                .map_err(|e| e.to_string())?
                .with_props(extra);
            Ok((script.meta(), script.factory()))
        });
        let symbols: Vec<Symbol> = ["BINANCE:BTCUSDT", "BINANCE:ETHUSDT", "BINANCE:SOLUSDT"]
            .iter()
            .map(|id| crate::feeds::resolve(id, []))
            .collect();
        let (meta, factory) = build(&symbols[0], &serde_json::json!({})).unwrap();
        let tf = Timeframe::parse("1h").unwrap();
        let f = PortFetch {
            seq_base: 0,
            tf,
            want: symbols.clone(),
            got: symbols.iter().map(|s| (s.clone(), Ok(hours(400, 600)))).collect(),
            target: Target {
                uid: 1,
                meta,
                inputs: meta.default_inputs(),
                factory,
                build: Some(build),
                feeds: feeds.clone(),
                lent: Lent::default(),
                tf,
                tz: jiff::tz::TimeZone::UTC,
                forming_at: None,
                lead: 0,
            },
            capital: 30_000.0,
        };
        let (hub, requests) = crossbeam_channel::unbounded();
        let (tx, answers) = channel();
        let series = PortSeries {
            hub,
            answers,
            feeds: feeds.clone(),
            known: Vec::new(),
            asked: HashMap::new(),
            next: PORT_SERIES,
            last: PORT_FETCHES,
            tf,
        };
        let progress = Progress::default();
        let mut asked = Vec::new();
        let done = std::thread::scope(|s| {
            let run = s.spawn(|| run_portfolio(f, series, &progress));
            // (Ends when the run lets go of its sender.)
            for r in requests {
                let opentern_data::Request::Fetch {
                    seq, symbol, tf, count, ..
                } = r
                else {
                    panic!("only fetches")
                };
                asked.push((symbol.id.clone(), tf.label()));
                if cancel {
                    progress.cancel.store(true, Ordering::Relaxed);
                } else if let Some(a) = answer(&symbol, tf, count) {
                    tx.send((seq, a)).unwrap();
                }
            }
            run.join().unwrap()
        });
        // Nothing is kept once every symbol has run.
        assert!(cancel || feeds.read().unwrap().is_empty());
        let Done::Port(r) = done else { panic!("a portfolio") };
        asked.sort();
        (r, asked)
    }

    /// Hourly bars `from..from + n` of a rising price.
    fn hours(from: i64, n: i64) -> Vec<Bar> {
        (from..from + n)
            .map(|i| Bar {
                time: 1_704_067_200_000 + i * 3_600_000,
                open: 100.0 + i as f64,
                high: 101.5 + i as f64,
                low: 99.0 + i as f64,
                close: 101.0 + i as f64,
                volume: 1.0,
                quote_volume: None,
            })
            .collect()
    }

    /// A portfolio run loads what its script reads: another symbol, and days
    /// from before the run's first bar. Each series is fetched once.
    #[test]
    fn a_portfolio_loads_what_its_script_reads() {
        const READS: &str = "//@version=6\nstrategy(\"P\")\n\
            d = request.security(syminfo.tickerid, \"1D\", ta.sma(close, 15))\n\
            o = request.security(\"BINANCE:XRPUSDT\", timeframe.period, close)\n\
            if bar_index == 2 and not na(d) and not na(o)\n    strategy.entry(\"L\", strategy.long)\n\
            if bar_index == 9\n    strategy.close(\"L\")\n";
        let days = || -> Vec<Bar> {
            hours(0, 1008)
                .chunks(24)
                .map(|c| Bar {
                    close: c[23].close,
                    high: c[23].high,
                    ..c[0]
                })
                .collect()
        };
        let (r, asked) = portfolio_of(
            READS,
            |_, tf, _| Some(Ok(if tf.is_intraday() { hours(0, 1000) } else { days() })),
            false,
        );
        let (port, errors) = r.unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(port.legs.len(), 3);
        // Every symbol had its 15-day average on the third bar, and traded.
        assert_eq!(port.total_trades, 3);
        let id = |s: &str| format!("BINANCE:{s}USDT");
        let day = Timeframe::parse("1D").unwrap().label();
        let hour = Timeframe::parse("1h").unwrap().label();
        let mut want = vec![
            (id("BTC"), day.clone()),
            (id("ETH"), day.clone()),
            (id("SOL"), day),
            (id("XRP"), hour),
        ];
        want.sort();
        assert_eq!(asked, want);

        // One it can't do without didn't load: it says so. Older days that
        // didn't are only missing.
        let (r, _) = portfolio_of(
            READS,
            |s, _, _| (s.id != id("XRP")).then(|| Ok(days())).or(Some(Err("down".into()))),
            false,
        );
        assert_eq!(r.err().as_deref(), Some("No symbol could be tested."));
        let (r, _) = portfolio_of(
            READS,
            |_, tf, _| {
                Some(if tf.is_intraday() {
                    Ok(hours(0, 1000))
                } else {
                    Err("down".into())
                })
            },
            false,
        );
        let (port, errors) = r.unwrap();
        assert!(errors.is_empty() && port.legs.len() == 3 && port.total_trades == 0);

        // Stop while they load: it stops.
        let (r, _) = portfolio_of(READS, |_, _, _| None, true);
        assert!(r.is_err());
    }

    /// The same in the app, on the demo's prices.
    #[test]
    fn a_portfolio_run_fetches_from_the_hub() {
        let mut d = crate::drive::Driver::new("lab-reads");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("reads.pine"),
            "//@version=6\nstrategy(\"Reads\")\n\
             w = request.security(syminfo.tickerid, \"1W\", ta.sma(close, 30))\n\
             e = request.security(\"BINANCE:ETHUSDT\", timeframe.period, close)\n\
             if bar_index == 5 and not na(w) and not na(e)\n    strategy.entry(\"L\", strategy.long)\n\
             if bar_index == 9\n    strategy.close(\"L\")\n",
        )
        .unwrap();
        d.app.set_interval(Timeframe::parse("1h").unwrap());
        d.app.add_script("reads.pine");
        d.wait(|a| a.strategies.runs.iter().any(|r| !r.broker.trades.is_empty()));
        d.app.lab.setup.mode = Mode::Portfolio;
        d.app.lab.setup.port_bars = 500;
        d.app.lab_run();
        d.wait(|a| a.lab.job.is_none() && a.lab.fetch.is_none());
        let port = d.app.lab.port.as_ref().expect("ran");
        assert!(d.app.lab.port_errors.is_empty(), "{:?}", d.app.lab.port_errors);
        assert!(port.legs.len() >= 2);
        assert_eq!(port.total_trades, port.legs.len());
        assert_eq!(d.app.panics, 0);
    }
}
