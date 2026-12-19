//! Whole-history runs of scripts, and of built-ins over long histories,
//! off the UI thread.
//!
//! A study on a chart runs from the first bar whenever its history, its
//! inputs or its code change. For a heavy one over thousands of bars that
//! takes hundreds of milliseconds, too long for a frame. Those runs go to a
//! small pool of threads (all charts at once); the chart keeps showing the
//! last result and takes the new one when it's back, stepping it over the
//! few ticks that came in meanwhile (`Chart::poll_jobs`). Prices are never
//! held back. A newer run for the same study cancels the older one, and a
//! script that panics stops only itself.

use opentern_core::{Bar, Timeframe};
use opentern_series::study::{About, Daily, Factory, Inputs, Instance, Links, Meta};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, OnceLock, mpsc};

/// Wakes the UI when a run is back (so an idle app stays idle meanwhile).
static WAKE: OnceLock<egui::Context> = OnceLock::new();

/// One fewer thread than the computer has cores (the UI keeps one), at most
/// eight. Pine evaluates nested expressions recursively, hence the stack.
static POOL: LazyLock<Option<rayon::ThreadPool>> = LazyLock::new(|| {
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    rayon::ThreadPoolBuilder::new()
        .num_threads(cores.saturating_sub(1).clamp(1, 8))
        .stack_size(32 << 20)
        .thread_name(|i| format!("study-{i}"))
        .build()
        .inspect_err(|e| crate::diag::crumb(format!("couldn't start the study threads: {e}")))
        .ok()
});

#[cfg(test)]
thread_local! {
    /// Lets a test on this thread have its charts run scripts off the UI
    /// thread, as the app does (tests otherwise read results at once).
    pub static IN_TESTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a new chart runs scripts' whole histories off the UI thread.
pub fn by_default() -> bool {
    #[cfg(test)]
    return IN_TESTS.with(|b| b.get());
    #[cfg(not(test))]
    true
}

pub fn set_waker(ctx: &egui::Context) {
    let _ = WAKE.set(ctx.clone());
}

/// Whether runs can go off the UI thread (the pool started).
pub fn available() -> bool {
    POOL.is_some()
}

/// From how many bars a built-in's whole-history run goes off the UI
/// thread too. Below it a run takes well under a millisecond; above it ten
/// built-ins over 50,000 bars held a frame for ~35 ms.
pub const BUILTIN_BARS: usize = 5_000;

/// Whether `inst`'s whole-history runs go off the UI thread on a chart of
/// `bars` bars: scripts always, built-ins on long histories. Python
/// scripts run in their own process anyway.
pub fn goes_elsewhere(inst: &Instance, bars: usize) -> bool {
    inst.runs_elsewhere() || (!inst.is_external() && inst.factory().is_none() && bars >= BUILTIN_BARS)
}

/// What a study is run with, as it stood when the run was asked for.
pub(crate) struct Work {
    pub meta: &'static Meta,
    pub inputs: Inputs,
    /// A script's; `None` for a built-in.
    pub factory: Option<Factory>,
    pub links: Links,
    /// The bars as they traded, on a Heikin Ashi chart (`Instance::set_real`).
    pub real: Option<Arc<Vec<Bar>>>,
    /// The symbol's daily bars, when it reads them (`Instance::set_daily`).
    pub daily: Option<Daily>,
    /// What the chart knows of its symbol (`Instance::set_about`).
    pub about: About,
    pub bars: Arc<Vec<Bar>>,
    pub sessions: Arc<Vec<bool>>,
    pub tf: Timeframe,
    pub last_forming: bool,
    /// The bars start at the symbol's first (`Instance::set_whole_history`).
    pub whole_history: bool,
    /// The bars in view (`Instance::set_visible`).
    pub visible: Option<(i64, i64)>,
}

/// A run under way. Dropping it cancels it.
pub(crate) struct Job {
    pub uid: u64,
    /// The bars it runs on: it's still good if the chart's bars only grew
    /// at the end since (or its forming bar changed).
    pub bars: Arc<Vec<Bar>>,
    pub started: std::time::Instant,
    stop: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<Instance, String>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Job {
    pub fn start(uid: u64, w: Work) -> Option<Job> {
        let pool = POOL.as_ref()?;
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let bars = w.bars.clone();
        let cancel = stop.clone();
        pool.spawn(move || {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut inst = match w.factory {
                    Some(f) => Instance::with_factory(w.meta, &w.inputs, f),
                    None => Instance::new(w.meta, &w.inputs),
                };
                inst.set_links(w.links);
                inst.set_real(w.real);
                inst.set_daily(w.daily);
                inst.set_about(w.about);
                inst.set_whole_history(w.whole_history);
                inst.set_visible(w.visible);
                let done = inst.recompute_until_with_last(&w.bars, &w.sessions, w.tf, w.last_forming, &cancel);
                // Lent for the run only: the chart updates them each tick.
                inst.set_real(None);
                done.then_some(inst)
            }));
            let sent = match run {
                Ok(Some(inst)) => tx.send(Ok(inst)),
                // Cancelled: nobody wants it.
                Ok(None) => return,
                Err(p) => {
                    let why = p
                        .downcast_ref::<&str>()
                        .map(|s| s.to_string())
                        .or_else(|| p.downcast_ref::<String>().cloned())
                        .unwrap_or_default();
                    crate::diag::crumb(format!("a script panicked on its study thread: {why}"));
                    tx.send(Err(why))
                }
            };
            if sent.is_ok()
                && let Some(ctx) = WAKE.get()
            {
                ctx.request_repaint();
            }
        });
        Some(Job {
            uid,
            bars,
            started: std::time::Instant::now(),
            stop,
            rx,
        })
    }

    /// The result, once it's back: the study, or why it couldn't run.
    pub fn poll(&self) -> Option<Result<Instance, String>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(String::new())),
        }
    }
}

/// Whether a run on `snapshot` still fits `bars`: every bar it treated as
/// closed is unchanged (later bars, and its last one, are stepped after).
pub(crate) fn fits(snapshot: &[Bar], bars: &[Bar]) -> bool {
    let k = snapshot.len().saturating_sub(1);
    bars.len() >= snapshot.len() && bars[..k] == snapshot[..k]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::{Chart, StudyLook};
    use opentern_data::Event;
    use opentern_series::study::Value;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    /// Heavy enough to notice, with what a background run must carry over
    /// exactly: `var` and `varip` state, drawings, a strategy's trades.
    const SCRIPT: &str = r#"//@version=6
strategy("Jobs", overlay=true)
n = input.int(20, "Length")
varip int seen = 0
seen += 1
var int count = 0
count += 1
float acc = 0.0
for i = 0 to 150
    acc += close[i % 40] / (i + 1)
if bar_index % 13 == 0 and strategy.position_size == 0
    strategy.entry("L", strategy.long)
if bar_index % 13 == 6 and strategy.position_size > 0
    strategy.close("L")
if bar_index % 50 == 0
    label.new(bar_index, high, str.tostring(count))
plot(ta.sma(close, n) + acc * 0)
plot(acc)
plot(seen)
"#;

    /// The same without the strategy (its lines move with older history).
    const INDICATOR: &str = r#"//@version=6
indicator("Jobs", overlay=true)
n = input.int(20, "Length")
float acc = 0.0
for i = 0 to 150
    acc += close[i % 40] / (i + 1)
if bar_index % 50 == 0
    label.new(bar_index, high, str.tostring(acc))
plot(ta.sma(close, n))
plot(acc)
"#;

    fn bar(i: i64, nudge: f64) -> Bar {
        let p = 100.0 + ((i * 7919) % 23) as f64 * 0.5 + (i as f64 / 300.0).sin() * 4.0 + nudge;
        Bar {
            time: 1_700_000_000_000 + i * 60_000,
            open: p,
            high: p + 1.0,
            low: p - 1.0,
            close: p + 0.25,
            quote_volume: None,
            volume: 10.0 + (i % 5) as f64,
        }
    }

    fn history(from: i64, to: i64) -> Event {
        Event::Bars {
            chart: 1,
            bars: (from..to).map(|i| bar(i, 0.0)).collect(),
            complete: true,
        }
    }

    fn tick(i: i64, nudge: f64) -> Event {
        Event::Tick {
            chart: 1,
            bar: bar(i, nudge),
        }
    }

    /// Holds the runs on study threads while set (to see what the chart
    /// does meanwhile); `panics` makes them panic instead.
    struct Gate {
        hold: Arc<AtomicBool>,
    }

    fn chart(background: bool, gate: Option<&Gate>, panics: bool) -> (Chart, u64) {
        chart_of(SCRIPT, background, gate, panics)
    }

    fn chart_of(src: &str, background: bool, gate: Option<&Gate>, panics: bool) -> (Chart, u64) {
        let script = opentern_pine::compile(src, "jobs.pine", Default::default()).unwrap();
        let meta = script.meta();
        let inner = script.factory();
        let hold = gate.map(|g| g.hold.clone());
        let factory: Factory = Arc::new(move |inputs| {
            let on_pool = std::thread::current().name().is_some_and(|n| n.starts_with("study-"));
            if on_pool {
                if panics {
                    panic!("a test script that always panics");
                }
                while hold.as_ref().is_some_and(|h| h.load(Ordering::Relaxed)) {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            inner(inputs)
        });
        let mut c = Chart::new(
            1,
            opentern_core::Symbol::bare("TEST:JOBS"),
            Timeframe::parse("1m").unwrap(),
        );
        c.background = background;
        let inst = Instance::with_factory(meta, &meta.default_inputs(), factory);
        let uid = c.add_instance(inst, StudyLook::defaults(meta), None, true);
        (c, uid)
    }

    fn finish(c: &mut Chart) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !c.jobs.is_empty() {
            assert!(Instant::now() < deadline, "a run never came back");
            c.poll_jobs();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Plots bit for bit, drawings, and the strategy's fills and trades.
    fn same(a: &Chart, b: &Chart) {
        same_plots(a, b);
        let (x, y) = (&a.studies[0].inst, &b.studies[0].inst);
        for forming in [false, true] {
            let p = crate::strategy::closed_broker(x, &a.bars, forming).unwrap();
            let q = crate::strategy::closed_broker(y, &b.bars, forming).unwrap();
            assert!(!p.trades.is_empty());
            assert_eq!(p.fills, q.fills);
            assert_eq!(p.trades, q.trades);
        }
    }

    fn same_plots(a: &Chart, b: &Chart) {
        assert_eq!(a.bars, b.bars);
        let (x, y) = (&a.studies[0].inst, &b.studies[0].inst);
        let bits = |i: &Instance| -> Vec<Vec<u64>> {
            i.out
                .plots
                .iter()
                .map(|p| p.iter().map(|v| v.to_bits()).collect())
                .collect()
        };
        assert_eq!(bits(x), bits(y));
        assert_eq!(x.drawings, y.drawings);
    }

    #[test]
    fn a_run_off_the_ui_thread_matches_one_in_place_with_ticks_during_it() {
        let gate = Gate {
            hold: Arc::new(AtomicBool::new(true)),
        };
        let (mut bg, _) = chart(true, Some(&gate), false);
        let (mut inline, _) = chart(false, None, false);
        // While the run is held: the bars, and every tick, go up at once.
        let t = Instant::now();
        bg.apply(history(0, 3000));
        let took = t.elapsed();
        assert_eq!(bg.bars.len(), 3000);
        assert!(bg.computing(bg.studies[0].uid));
        let ticks = [(2999, 0.5), (2999, 1.0), (3000, 0.0), (3000, -0.5), (3001, 0.2)];
        for (i, x) in ticks {
            bg.apply_deferred(tick(i, x));
        }
        bg.settle();
        assert_eq!(bg.bars.len(), 3002);
        assert_eq!(bg.studies[0].inst.out.plots[0].len(), 3002);
        gate.hold.store(false, Ordering::Relaxed);
        finish(&mut bg);
        inline.apply(history(0, 3000));
        for (i, x) in ticks {
            inline.apply(tick(i, x));
        }
        // `seen` (varip) counts runs of the forming bar: the batch above
        // stepped once where in place each tick did, so compare the rest.
        bg.studies[0].inst.out.plots[2].clear();
        inline.studies[0].inst.out.plots[2].clear();
        same(&bg, &inline);
        assert!(took < Duration::from_millis(50), "the UI waited {took:?} for the run");
        // And on from there, tick by tick, as one.
        for (i, x) in [(3001, 0.4), (3002, 0.0), (3003, 0.1)] {
            bg.apply(tick(i, x));
            inline.apply(tick(i, x));
        }
        bg.studies[0].inst.out.plots[2].clear();
        inline.studies[0].inst.out.plots[2].clear();
        same(&bg, &inline);
    }

    #[test]
    fn varip_counts_every_tick_applied_one_at_a_time() {
        let (mut bg, _) = chart(true, None, false);
        let (mut inline, _) = chart(false, None, false);
        bg.apply(history(0, 800));
        finish(&mut bg);
        inline.apply(history(0, 800));
        for k in 0..4 {
            bg.apply(tick(799, k as f64 * 0.1));
            inline.apply(tick(799, k as f64 * 0.1));
        }
        same(&bg, &inline);
    }

    #[test]
    fn a_newer_run_cancels_the_older_and_only_the_newest_shows() {
        let gate = Gate {
            hold: Arc::new(AtomicBool::new(true)),
        };
        let (mut bg, uid) = chart(true, Some(&gate), false);
        let (mut inline, iuid) = chart(false, None, false);
        bg.apply(history(0, 2000));
        let mut inputs = bg.studies[0].inst.inputs.clone();
        let id = bg.studies[0].meta().inputs[0].id;
        let first = bg.studies[0].inst.out.plots[0].clone();
        for n in [5, 9, 31] {
            inputs.set(id, Value::Int(n));
            bg.set_inputs(uid, &inputs);
        }
        assert_eq!(bg.studies[0].inst.inputs.int(id), 31);
        assert_eq!(bg.jobs.len(), 1);
        gate.hold.store(false, Ordering::Relaxed);
        finish(&mut bg);
        inline.apply(history(0, 2000));
        inline.set_inputs(iuid, &inputs);
        same(&bg, &inline);
        // The SMA's length really changed.
        assert_ne!(
            first.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            bg.studies[0].inst.out.plots[0]
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn new_inputs_keep_the_last_result_up_until_the_run_is_back() {
        let gate = Gate {
            hold: Arc::new(AtomicBool::new(false)),
        };
        let (mut bg, uid) = chart(true, Some(&gate), false);
        bg.apply(history(0, 1200));
        finish(&mut bg);
        let before = bg.studies[0].inst.out.plots[1].clone();
        let trades = crate::strategy::closed_broker(&bg.studies[0].inst, &bg.bars, false)
            .unwrap()
            .trades;
        gate.hold.store(true, Ordering::Relaxed);
        let mut inputs = bg.studies[0].inst.inputs.clone();
        let id = bg.studies[0].meta().inputs[0].id;
        inputs.set(id, Value::Int(7));
        bg.set_inputs(uid, &inputs);
        assert!(bg.computing(uid));
        // The inputs are the new ones; what's drawn is the last result.
        assert_eq!(bg.studies[0].inst.inputs.int(id), 7);
        let shown = &bg.studies[0].inst.out.plots[1];
        assert_eq!(shown.len(), before.len());
        assert!(shown.iter().zip(&before).all(|(a, b)| a.to_bits() == b.to_bits()));
        let held = crate::strategy::closed_broker(&bg.studies[0].inst, &bg.bars, false)
            .unwrap()
            .trades;
        assert_eq!(held, trades);
        gate.hold.store(false, Ordering::Relaxed);
        finish(&mut bg);
        let (mut inline, iuid) = chart(false, None, false);
        inline.apply(history(0, 1200));
        inline.set_inputs(iuid, &inputs);
        same(&bg, &inline);
    }

    #[test]
    fn older_history_in_front_keeps_the_shown_lines_in_place() {
        let gate = Gate {
            hold: Arc::new(AtomicBool::new(false)),
        };
        let (mut bg, _) = chart_of(INDICATOR, true, Some(&gate), false);
        bg.apply(history(500, 1500));
        finish(&mut bg);
        let before: Vec<u64> = bg.studies[0].inst.out.plots[1].iter().map(|v| v.to_bits()).collect();
        let label_x = |c: &Chart| c.studies[0].inst.drawings.as_ref().unwrap().labels[0].x;
        let x0 = label_x(&bg);
        gate.hold.store(true, Ordering::Relaxed);
        // "Load more": 500 older bars arrive while the run is held.
        bg.apply(history(0, 1500));
        assert!(bg.computing(bg.studies[0].uid));
        let shown: Vec<u64> = bg.studies[0].inst.out.plots[1].iter().map(|v| v.to_bits()).collect();
        assert_eq!(shown.len(), 1500);
        assert_eq!(&shown[500..], &before[..]);
        assert!(shown[..500].iter().all(|v| f64::from_bits(*v).is_nan()));
        assert_eq!(label_x(&bg), x0 + 500);
        gate.hold.store(false, Ordering::Relaxed);
        finish(&mut bg);
        assert!(
            bg.studies[0]
                .inst
                .drawings
                .as_ref()
                .is_some_and(|d| !d.labels.is_empty())
        );
        let (mut inline, _) = chart_of(INDICATOR, false, None, false);
        inline.apply(history(0, 1500));
        same_plots(&bg, &inline);
    }

    #[test]
    fn a_script_that_panics_stops_only_itself() {
        let (mut bg, uid) = chart(true, None, true);
        let sma = opentern_series::builtins::by_id("sma").unwrap();
        let sma_uid = bg.add_instance(
            Instance::new(sma, &sma.default_inputs()),
            StudyLook::defaults(sma),
            None,
            true,
        );
        bg.apply(history(0, 1000));
        finish(&mut bg);
        assert!(bg.crashed.contains_key(&uid));
        assert!(!bg.computing(uid));
        // The data and the other indicator keep going.
        bg.apply(tick(1000, 0.0));
        assert_eq!(bg.bars.len(), 1001);
        let s = bg.studies.iter().find(|s| s.uid == sma_uid).unwrap();
        assert!(s.inst.out.plots[0][1000].is_finite());
        // New inputs try again (and it panics again, on its own thread).
        let inputs = bg.studies[0].inst.inputs.clone();
        bg.set_inputs(uid, &inputs);
        assert!(!bg.crashed.contains_key(&uid));
        finish(&mut bg);
        assert!(bg.crashed.contains_key(&uid));
    }

    #[test]
    fn a_live_brick_chart_steps_scripts_instead_of_starting_over() {
        let (mut bg, uid) = chart(true, None, false);
        bg.style.kind = crate::chart::style::SeriesKind::Renko;
        bg.style.box_size = Some(1.0);
        bg.style_changed();
        bg.apply(history(0, 1500));
        finish(&mut bg);
        let bricks = bg.bars.len();
        // A tick that moves the price less than a brick: nothing closed
        // changes, so no run from the first bar.
        let last = *bg.raw.last().unwrap();
        bg.apply(Event::Tick {
            chart: 1,
            bar: Bar {
                close: last.close + 0.1,
                high: last.high.max(last.close + 0.1),
                ..last
            },
        });
        assert!(!bg.computing(uid));
        assert_eq!(bg.bars.len(), bricks);
        assert_eq!(bg.studies[0].inst.out.plots[0].len(), bricks);
    }

    /// The UI thread's longest frame while four charts load a heavy script
    /// (as switching from one chart to four does), in place and off the UI
    /// thread. `cargo test --release -p opentern four_heavy_charts -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn four_heavy_charts_frame_times() {
        const HEAVY: &str = r#"//@version=5
indicator("Heavy", overlay=true, max_boxes_count=500)
len = input.int(200, "Profile length")
rows = input.int(24, "Rows")
var obs = array.new<box>()
ph = ta.pivothigh(high, 5, 5)
pl = ta.pivotlow(low, 5, 5)
if not na(ph)
    obs.push(box.new(bar_index - 5, ph, bar_index, ph * 0.998))
if not na(pl)
    obs.push(box.new(bar_index - 5, pl * 1.002, bar_index, pl))
if obs.size() > 0
    for i = obs.size() - 1 to 0
        b = obs.get(i)
        if close > b.get_top() * 1.02 or close < b.get_bottom() * 0.98
            b.delete()
            obs.remove(i)
        else
            b.set_right(bar_index)
hi = ta.highest(high, len)
lo = ta.lowest(low, len)
vp = array.new_float(rows, 0)
float poc = na
if bar_index > len and hi > lo
    step = (hi - lo) / rows
    for j = 0 to len - 1
        k = int(math.min(rows - 1, math.floor((close[j] - lo) / step)))
        vp.set(k, vp.get(k) + volume[j])
    poc := lo + (vp.indexof(vp.max()) + 0.5) * step
plot(poc, "POC")
"#;
        for background in [false, true] {
            IN_TESTS.with(|b| b.set(background));
            let mut d = crate::drive::Driver::new(&format!("four-heavy-{background}"));
            let dir = d.app.scripts_dir();
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("heavy.pine"), HEAVY).unwrap();
            d.app.add_script("heavy.pine");
            let ready = |a: &crate::app::App| {
                let mut all = vec![&a.chart];
                all.extend(a.slots.iter().flatten().map(|s| &s.chart));
                all.iter().all(|c| {
                    !c.bars.is_empty()
                        && c.studies.iter().any(|s| {
                            s.inst
                                .out
                                .plots
                                .first()
                                .is_some_and(|p| p.iter().any(|v| v.is_finite()))
                        })
                        && c.jobs.is_empty()
                })
            };
            d.wait(ready);
            let bars = d.app.chart.bars.len();
            d.app.set_grid(crate::multi::Grid::Four);
            let (start, mut worst, mut frames) = (Instant::now(), Duration::ZERO, 0);
            while !ready(&d.app) {
                assert!(start.elapsed() < Duration::from_secs(60), "the charts never finished");
                let t = Instant::now();
                d.frame(vec![]);
                worst = worst.max(t.elapsed());
                frames += 1;
                std::thread::sleep(Duration::from_millis(5));
            }
            println!(
                "{}: {bars} bars, 4 charts ready in {:.0} ms, longest frame {:.0} ms ({frames} frames)",
                if background {
                    "off the UI thread"
                } else {
                    "in place (before)"
                },
                start.elapsed().as_secs_f64() * 1e3,
                worst.as_secs_f64() * 1e3
            );
        }
        IN_TESTS.with(|b| b.set(false));
    }

    fn builtins(background: bool) -> Chart {
        let mut c = Chart::new(
            1,
            opentern_core::Symbol::bare("TEST:JOBS"),
            Timeframe::parse("1m").unwrap(),
        );
        c.background = background;
        for id in ["ema", "rsi", "bb", "supertrend", "ichimoku"] {
            let meta = opentern_series::builtins::by_id(id).expect("a built-in");
            c.add_instance(
                Instance::new(meta, &meta.default_inputs()),
                StudyLook::defaults(meta),
                None,
                true,
            );
        }
        c
    }

    /// Built-ins over a long history run off the UI thread too, with
    /// exactly what they'd show in place, ticks during the run included.
    #[test]
    fn builtins_over_long_histories_run_off_the_ui_thread() {
        let n = (BUILTIN_BARS + 2000) as i64;
        let mut bg = builtins(true);
        let mut inline = builtins(false);
        bg.apply(history(0, n));
        inline.apply(history(0, n));
        assert!(!bg.jobs.is_empty(), "the built-ins ran in place");
        for (i, x) in [(n - 1, 0.5), (n, 0.0), (n + 1, 0.3)] {
            bg.apply_deferred(tick(i, x));
            inline.apply_deferred(tick(i, x));
        }
        bg.settle();
        inline.settle();
        finish(&mut bg);
        assert_eq!(bg.bars, inline.bars);
        for (a, b) in bg.studies.iter().zip(&inline.studies) {
            let bits = |i: &Instance| -> Vec<Vec<u64>> {
                i.out
                    .plots
                    .iter()
                    .map(|p| p.iter().map(|v| v.to_bits()).collect())
                    .collect()
            };
            assert_eq!(bits(&a.inst), bits(&b.inst), "{}", a.meta().id);
        }
        // A short history stays in place (a run there is instant).
        let mut short = builtins(true);
        short.apply(history(0, 500));
        assert!(short.jobs.is_empty());
    }

    /// On a Heikin Ashi chart a strategy with `fill_orders_on_standard_ohlc`
    /// fills at the bars as they traded, run in place or on a study thread,
    /// and after ticks; without it, at the chart's (issue #51).
    #[test]
    fn heikin_ashi_strategies_can_fill_on_the_traded_bars() {
        let src = |flag: bool| {
            format!(
                "//@version=6\nstrategy(\"HA\", fill_orders_on_standard_ohlc = {flag})\nif bar_index == 5\n    strategy.entry(\"L\", strategy.long)\nplot(close)\n"
            )
        };
        for background in [false, true] {
            for flag in [true, false] {
                let (mut c, _) = chart_of(&src(flag), background, None, false);
                c.apply(history(0, 200));
                c.style.kind = crate::chart::style::SeriesKind::HeikinAshi;
                c.style_changed();
                finish(&mut c);
                for k in 0..3 {
                    c.apply(tick(200, k as f64 * 0.1));
                }
                c.settle();
                finish(&mut c);
                let br = crate::strategy::closed_broker(&c.studies[0].inst, &c.bars, false).expect("a broker");
                let price = br.lots.first().map(|l| l.price).expect("an entry");
                let want = if flag { bar(6, 0.0).open } else { c.bars[6].open };
                assert_ne!(bar(6, 0.0).open, c.bars[6].open, "Heikin Ashi moved the open");
                assert_eq!(price, want, "flag {flag}, on a study thread {background}");
            }
        }
    }

    /// Renko is built from every bar: a backlog of ticks (a window back
    /// from hours hidden) builds it once, not once per tick (that froze
    /// the app for seconds).
    #[test]
    fn a_backlog_of_ticks_builds_renko_once() {
        let mut c = builtins(false);
        c.apply(history(0, 3000));
        c.style.kind = crate::chart::style::SeriesKind::Renko;
        c.style_changed();
        let mut alone = builtins(false);
        alone.apply(history(0, 3000));
        alone.style.kind = crate::chart::style::SeriesKind::Renko;
        alone.style_changed();
        let t = Instant::now();
        for k in 0..20_000 {
            c.apply_deferred(tick(3000 + k / 40, (k % 40) as f64 * 0.05));
        }
        c.settle();
        assert!(
            t.elapsed() < Duration::from_secs(2),
            "20,000 ticks took {:?}",
            t.elapsed()
        );
        // The same bricks as one by one.
        for k in 0..20_000 {
            alone.apply(tick(3000 + k / 40, (k % 40) as f64 * 0.05));
        }
        assert_eq!(c.bars, alone.bars);
    }
}
