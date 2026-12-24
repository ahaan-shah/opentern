//! Watches alerts with no chart: a data session per (symbol, interval) an
//! alert needs (each symbol of a watchlist alert's list), and each plot or
//! script alert's study run on those bars, per symbol.
//! The app uses it for alerts whose symbol or study isn't on the chart;
//! the background process (`opentern --daemon`) for every alert. Nothing
//! here touches the UI.

use opentern_core::{Bar, Symbol, Timeframe};
use opentern_data::{Event, Request};
use opentern_engine::alerts::{Alert, Condition};
use opentern_pine::PineStudy;
use opentern_series::study::{Inputs, Instance, sessions};
use std::collections::HashMap;
use std::path::PathBuf;

/// What an alert sees now.
pub enum Probe {
    /// (value, level, bar time) for price, line, plot and move alerts.
    Values(f64, f64, i64),
    /// Script alerts: every (bar time, message, alertcondition title) the
    /// script raised, and the forming bar's time.
    Script(Vec<(i64, String, String)>, i64),
    /// Not known yet (no bars, or the study failed).
    Nothing,
}

struct Feed {
    session: u64,
    symbol: Symbol,
    tf: Timeframe,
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
}

struct Run {
    /// The spec and feed it was built for (rebuilt if either changes).
    key: String,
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
    /// Each alert's study, per symbol it watches.
    runs: HashMap<(i64, String), Run>,
    scripts: PathBuf,
}

/// The data an alert needs for one symbol: that symbol on its interval.
fn feed_key(symbol: &str, tf: &str) -> String {
    format!("{symbol}|{tf}")
}

/// The symbols an alert watches, with their details: its own, or every
/// one in its watchlist.
pub fn targets(a: &Alert) -> Vec<Symbol> {
    match &a.list {
        Some(l) => l.symbols.clone(),
        None => vec![a.sym.clone().unwrap_or_else(|| Symbol::bare(&a.symbol))],
    }
}

impl Watcher {
    pub fn new(scripts: PathBuf) -> Watcher {
        Watcher {
            feeds: HashMap::new(),
            runs: HashMap::new(),
            scripts,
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
        let mut wanted: HashMap<String, (Symbol, Timeframe)> = HashMap::new();
        let mut ids = Vec::new();
        for a in alerts {
            ids.push(a.id);
            let Some(tf) = Timeframe::parse(&a.tf) else { continue };
            for sym in targets(a) {
                wanted.entry(feed_key(&sym.id, &a.tf)).or_insert((sym, tf));
            }
        }
        self.feeds.retain(|k, f| {
            let keep = wanted.contains_key(k);
            if !keep {
                send(Request::Close { chart: f.session });
            }
            keep
        });
        for (k, (symbol, tf)) in wanted {
            if self.feeds.contains_key(&k) {
                continue;
            }
            let session = crate::chart::new_session_id();
            send(Request::Open {
                chart: session,
                symbol: symbol.clone(),
                tf,
                ext: false,
            });
            let tz = jiff::tz::TimeZone::get(&symbol.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
            self.feeds.insert(
                k,
                Feed {
                    session,
                    symbol,
                    tf,
                    bars: Vec::new(),
                    sessions: Vec::new(),
                    tz,
                    version: 0,
                    resets: 0,
                    live: false,
                },
            );
        }
        self.runs.retain(|(id, _), _| ids.contains(id));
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
        self.runs.retain(|(_, id), _| !on(id));
    }

    /// Takes the hub events meant for its sessions; hands back the rest.
    pub fn apply(&mut self, e: Event) -> Option<Event> {
        let chart = match &e {
            Event::Bars { chart, .. } | Event::Tick { chart, .. } | Event::Lot { chart, .. } => *chart,
            Event::Status { chart, .. } | Event::Corporate { chart, .. } => *chart,
            _ => return Some(e),
        };
        let Some(f) = self.feeds.values_mut().find(|f| f.session == chart) else {
            return Some(e);
        };
        match e {
            Event::Bars { bars, .. } => {
                f.sessions = sessions(&bars, f.tf, &f.tz);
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
                        let tail = sessions(&f.bars[n.saturating_sub(2)..], f.tf, &f.tz);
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

    /// The latest price of a symbol it follows, on any interval.
    pub fn price(&self, symbol: &str) -> Option<f64> {
        self.feeds
            .values()
            .filter(|f| f.symbol.id == symbol && f.live)
            .filter_map(|f| f.bars.last())
            .max_by_key(|b| b.time)
            .map(|b| b.close)
    }

    /// A study's error, if its alert's study couldn't be built (for any
    /// of its symbols).
    pub fn error(&self, id: i64) -> Option<&str> {
        self.runs
            .iter()
            .find(|((a, _), r)| *a == id && r.error.is_some())
            .and_then(|(_, r)| r.error.as_deref())
    }

    /// What the alert sees now (on its own symbol).
    pub fn probe(&mut self, a: &Alert, now: i64) -> Probe {
        let symbol = a.symbol.clone();
        self.probe_on(a, &symbol, now)
    }

    /// What the alert sees now on `symbol` (one of a watchlist alert's).
    pub fn probe_on(&mut self, a: &Alert, symbol: &str, now: i64) -> Probe {
        let Some(f) = self.feeds.get(&feed_key(symbol, &a.tf)).filter(|f| f.live) else {
            return Probe::Nothing;
        };
        let Some(last) = f.bars.last() else {
            return Probe::Nothing;
        };
        let (price, bucket) = (last.close, last.time);
        match &a.condition {
            Condition::Price { value, .. } => Probe::Values(price, *value, bucket),
            Condition::Line { .. } => match a.condition.line_price(now) {
                Some(l) => Probe::Values(price, l, bucket),
                None => Probe::Nothing,
            },
            Condition::Move { .. } => {
                let closes: Vec<f64> = f
                    .bars
                    .iter()
                    .rev()
                    .take(a.condition.move_bars() + 1)
                    .rev()
                    .map(|b| b.close)
                    .collect();
                match a.condition.move_from(&closes) {
                    Some((v, l)) => Probe::Values(v, l, bucket),
                    None => Probe::Nothing,
                }
            }
            Condition::Plot { plot, value, .. } => {
                let (plot, value) = (*plot, *value);
                let Some(inst) = self.run(a, symbol) else {
                    return Probe::Nothing;
                };
                match inst.out.plots.get(plot).and_then(|p| p.last()) {
                    Some(v) => Probe::Values(*v, value.unwrap_or(price), bucket),
                    None => Probe::Nothing,
                }
            }
            Condition::Script { .. } => {
                let Some(inst) = self.run(a, symbol) else {
                    return Probe::Nothing;
                };
                script_alerts(inst).map_or(Probe::Nothing, |list| Probe::Script(list, bucket))
            }
        }
    }

    /// The alert's study, built on first use and brought up to date with
    /// its feed.
    fn run(&mut self, a: &Alert, symbol: &str) -> Option<&Instance> {
        let spec = a.study_spec.as_ref()?;
        let fk = feed_key(symbol, &a.tf);
        let f = self.feeds.get(&fk)?;
        let key = format!("{fk}|{}|{}", spec.id, spec.inputs);
        let rk = (a.id, symbol.to_string());
        let stale = self.runs.get(&rk).is_none_or(|r| r.key != key);
        if stale {
            let built = build(&self.scripts, &spec.id, &spec.inputs, &f.symbol);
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
        let last_forming = !crate::strategy::is_pine_strategy(inst)
            || crate::strategy::last_bar_forming(&f.symbol, f.tf, &f.bars, false);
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
                        about: Default::default(),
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
        r.inst.as_ref()
    }
}

/// A built-in by id, or a script file (`pine:rsi.pine`) in `scripts`.
fn build(scripts: &std::path::Path, id: &str, inputs: &serde_json::Value, sym: &Symbol) -> Result<Instance, String> {
    let inputs: Option<Inputs> = serde_json::from_value(inputs.clone()).ok();
    if let Some(meta) = opentern_series::builtins::by_id(id) {
        let inputs = inputs
            .map(|i| i.normalized(meta))
            .unwrap_or_else(|| meta.default_inputs());
        return Ok(Instance::new(meta, &inputs));
    }
    let file = id.split_once(':').map(|(_, f)| f).unwrap_or(id);
    let inputs = inputs.unwrap_or_default();
    crate::pine_host::instance_for_file(scripts, file, sym, &inputs)
}

/// Every alert a script raised so far, from any language.
pub fn script_alerts(inst: &Instance) -> Option<Vec<(i64, String, String)>> {
    let st = inst.latest_state()?;
    if let Some(p) = st.downcast_ref::<PineStudy>() {
        Some(
            p.alerts()
                .iter()
                .map(|a| (a.time, a.message.clone(), a.title.clone()))
                .collect(),
        )
    } else {
        st.downcast_ref::<opentern_script::ScriptStudy>().map(|p| {
            p.alerts()
                .iter()
                .map(|a| (a.time, a.message.clone(), String::new()))
                .collect()
        })
    }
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
        let Probe::Values(v, _, t) = w.probe(&a, 0) else {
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
        assert_eq!(f.sessions, sessions(&f.bars, f.tf, &f.tz));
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
}
