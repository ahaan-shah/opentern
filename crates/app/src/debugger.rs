//! The Pine debugger in the Script Editor: the open script runs over the
//! chart's bars on a thread of its own, and every top-level variable's
//! value is kept after each bar. The Debug tab under the code shows them
//! for one bar at a time: step with the arrows, or point at a bar on the
//! chart. The bar shown is marked on the chart with a crosshair line.

use crate::app::App;
use crate::i18n::{msg, nt, tr, trf, trm};
use crate::icons::ph;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use egui::{Align2, CornerRadius, FontId, Rect, Sense, Ui, pos2, vec2};
use opentern_core::{Bar, Timeframe};
use opentern_series::study::Inputs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

/// The most bars whose values are kept (the newest): the script still runs
/// from the first bar.
const MAX_BARS: usize = 20_000;

/// What a debug run found.
pub struct Trace {
    /// The script file it ran.
    pub key: String,
    /// Top-level variables: (name, line).
    pub vars: Vec<(String, usize)>,
    /// The chart bar the first kept one is.
    pub first: usize,
    /// The kept bars' times, oldest first, and each one's values.
    pub times: Vec<i64>,
    pub values: Vec<Vec<String>>,
    /// The bar the script stopped on with an error, and the error.
    pub error: Option<(usize, String)>,
    /// The chart it ran on: its symbol and interval.
    pub chart: (String, Timeframe),
}

impl Trace {
    /// Whether it still describes the chart's bars: same symbol and
    /// interval, its first bar where it was (new ticks and bars are fine).
    fn fits(&self, c: &crate::chart::Chart) -> bool {
        self.chart == (c.symbol.id.clone(), c.tf)
            && c.bars.get(self.first).map(|b| b.time) == self.times.first().copied()
    }
}

/// A finished run, or why it couldn't run.
type Outcome = Result<Trace, String>;

#[derive(Default)]
pub struct Debugger {
    pub trace: Option<Trace>,
    /// The bar shown (an index into `trace.times`).
    pub at: usize,
    job: Option<(Arc<AtomicBool>, mpsc::Receiver<Outcome>)>,
    /// What went wrong starting a run (English; shown translated).
    pub status: String,
    /// The chart's crosshair line is ours (cleared when the tab goes).
    marked: bool,
    /// The pass the Debug tab was last drawn in.
    shown_pass: u64,
}

impl Debugger {
    pub fn running(&self) -> bool {
        self.job.is_some()
    }
}

/// Runs a script bar by bar and keeps its variables' values.
#[allow(clippy::too_many_arguments)]
fn run(
    src: &str,
    key: &str,
    env: opentern_pine::Env,
    inputs: Option<Inputs>,
    bars: &[Bar],
    sessions: &[bool],
    tf: Timeframe,
    stop: &AtomicBool,
    chart: (String, Timeframe),
    kind: opentern_series::study::ChartKind,
) -> Result<Option<Trace>, String> {
    let script = opentern_pine::compile(src, key, env).map_err(|e| e.to_string())?;
    let meta = script.meta();
    let inputs = inputs
        .map(|i| i.normalized(meta))
        .unwrap_or_else(|| meta.default_inputs());
    let mut inst = opentern_series::study::Instance::with_factory(meta, &inputs, script.factory());
    inst.set_about(opentern_series::study::About {
        kind,
        ..Default::default()
    });
    let n = bars.len();
    let first = n.saturating_sub(MAX_BARS);
    let mut trace = Trace {
        key: key.to_string(),
        vars: Vec::new(),
        first,
        times: Vec::with_capacity(n - first),
        values: Vec::with_capacity(n - first),
        error: None,
        chart,
    };
    for k in 1..=n {
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        inst.update_with_last(&bars[..k], &sessions[..k], tf, false);
        let Some(st) = inst
            .latest_state()
            .and_then(|s| s.downcast_ref::<opentern_pine::PineStudy>())
        else {
            break;
        };
        if trace.vars.is_empty() {
            trace.vars = st.variables();
        }
        if k > first {
            trace.times.push(bars[k - 1].time);
            trace.values.push(st.values());
        }
        if let Some(e) = st.error() {
            trace.error = Some((trace.times.len().saturating_sub(1), e.to_string()));
            break;
        }
    }
    Ok(Some(trace))
}

impl App {
    /// Debug: runs the open Pine script over the active chart's bars, with
    /// the inputs it has on the chart (else its defaults), and opens the
    /// Debug tab.
    pub(crate) fn debug_script(&mut self) {
        let Some(d) = self.editor.doc() else { return };
        if d.lang != crate::scripting::Lang::Pine {
            return;
        }
        let (src, key) = (d.text.clone(), d.key.clone());
        if let Some((stop, _)) = self.editor.debug.job.take() {
            stop.store(true, Ordering::Relaxed);
        }
        let inputs = self
            .scripts
            .iter()
            .find(|r| r.file == key)
            .and_then(|r| r.uid)
            .and_then(|uid| self.chart.studies.iter().find(|s| s.uid == uid))
            .map(|s| s.inst.inputs.clone());
        let env = opentern_pine::Env {
            libraries: crate::pine_host::libraries_in(&self.scripts_dir()),
            ..crate::pine_host::env_of(&self.chart.symbol)
        };
        let bars = Arc::new(self.chart.bars.clone());
        let sessions = Arc::new(opentern_series::study::sessions(
            &bars,
            self.chart.tf,
            &self.chart.sym_tz,
        ));
        let (tf, chart) = (self.chart.tf, (self.chart.symbol.id.clone(), self.chart.tf));
        let kind = self.chart.style.kind.for_scripts();
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let ctx = self.egui_ctx.clone();
        let halt = stop.clone();
        let spawned = std::thread::Builder::new()
            .name("pine-debug".into())
            .stack_size(32 << 20)
            .spawn(move || {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run(&src, &key, env, inputs, &bars, &sessions, tf, &halt, chart, kind)
                }));
                let r = match r {
                    Ok(Ok(Some(t))) => Ok(t),
                    Ok(Ok(None)) => return,
                    Ok(Err(e)) => Err(e),
                    Err(_) => Err(nt!("The script crashed.").to_string()),
                };
                let _ = tx.send(r);
                ctx.request_repaint();
            });
        match spawned {
            Ok(_) => {
                self.editor.debug.job = Some((stop, rx));
                self.editor.debug.status.clear();
            }
            Err(e) => self.editor.debug.status = msg!("Couldn't start the debugger: {e}"),
        }
        self.editor.panel_open = true;
        self.editor.panel_tab = 2;
    }

    /// The Debug tab is on screen, or a run is under way.
    pub(crate) fn debugging(&self) -> bool {
        let d = &self.editor.debug;
        d.running() || (self.editor.panel_open && self.editor.panel_tab == 2)
    }

    /// Takes in a finished run; lets go of the chart's line when the Debug
    /// tab is no longer on screen.
    pub(crate) fn poll_debugger(&mut self, pass: u64) {
        let dbg = &mut self.editor.debug;
        if let Some((_, rx)) = &dbg.job {
            match rx.try_recv() {
                Ok(Ok(t)) => {
                    dbg.at = t.error.as_ref().map_or(t.times.len().saturating_sub(1), |(k, _)| *k);
                    dbg.trace = Some(t);
                    dbg.job = None;
                }
                Ok(Err(e)) => {
                    dbg.status = e;
                    dbg.trace = None;
                    dbg.job = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => dbg.job = None,
            }
        }
        if dbg.marked && dbg.shown_pass + 1 < pass {
            dbg.marked = false;
            self.chart_ui.sync_cross = None;
        }
    }

    /// The Debug tab: the bar shown and its stepper, then every variable
    /// with its value on that bar (changed since the bar before: in the
    /// accent colour).
    pub(crate) fn debug_panel(&mut self, ui: &mut Ui, t: &Theme, body: Rect) {
        let c = crate::editor::code_colors(t);
        self.editor.debug.shown_pass = ui.ctx().cumulative_pass_nr();
        let key = self.editor.doc().map(|d| d.key.clone()).unwrap_or_default();
        let mono = FontId::monospace(crate::editor::CODE_SIZE - 1.0);
        let row = Rect::from_min_size(body.min, vec2(body.width(), 30.0));
        let dbg = &self.editor.debug;
        let Some(tr_) = dbg.trace.as_ref().filter(|x| x.key == key) else {
            let (text, col) = if dbg.running() {
                (tr("Running…").to_string(), c.dim)
            } else {
                (trm(&dbg.status).into_owned(), t.warn)
            };
            ui.painter().text(
                pos2(row.left() + 4.0, row.center().y),
                Align2::LEFT_CENTER,
                text,
                theme::regular(12.5),
                col,
            );
            self.unmark();
            return;
        };
        let n = tr_.times.len();
        if n == 0 {
            self.unmark();
            return;
        }
        let stale = !tr_.fits(&self.chart);
        // A bar pointed at on the chart, else the one stepped to.
        let hovered = self
            .chart_ui
            .hover_time
            .filter(|_| !stale)
            .map(|h| tr_.times.partition_point(|&x| x <= h).saturating_sub(1));
        let at = hovered.unwrap_or(self.editor.debug.at).min(n - 1);
        let time = tr_.times[at];
        let label = {
            let when = crate::format::crosshair_time(time, self.chart.tf, &self.chart.tz);
            trf!("Bar {} · {when}", tr_.first + at)
        };
        // The stepper.
        let mut step: Option<isize> = None;
        let mut to_last = false;
        let mut x = row.left();
        for (glyph, tip, what) in [
            (ph::CARET_LEFT, tr("Previous bar"), -1isize),
            (ph::CARET_RIGHT, tr("Next bar"), 1),
            (ph::CARET_LINE_RIGHT, tr("Last bar"), 0),
        ] {
            let r = Rect::from_min_size(pos2(x, row.top() + 2.0), vec2(26.0, 26.0));
            let mut b = ui.new_child(egui::UiBuilder::new().max_rect(r));
            if crate::widgets::tool_button(&mut b, t, glyph, tip, false, 26.0).clicked() {
                if what == 0 {
                    to_last = true;
                } else {
                    step = Some(what);
                }
            }
            x += 28.0;
        }
        let g = ui.painter().text(
            pos2(x + 8.0, row.center().y),
            Align2::LEFT_CENTER,
            label,
            theme::medium(12.5),
            c.text,
        );
        let note = if let Some((_, e)) = tr_.error.as_ref().filter(|(k, _)| *k == at) {
            Some((trf!("Stopped here: {}", trm(e)), t.warn))
        } else if stale {
            Some((
                tr("The chart has changed: debug again to follow it.").to_string(),
                c.dim,
            ))
        } else {
            None
        };
        if let Some((text, col)) = note {
            ui.painter().text(
                pos2(g.right() + 14.0, row.center().y),
                Align2::LEFT_CENTER,
                text,
                theme::regular(12.0),
                col,
            );
        }
        // The variables.
        let list = Rect::from_min_max(pos2(body.left(), row.bottom() + 2.0), body.max);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list));
        child.set_clip_rect(list.intersect(ui.clip_rect()));
        let names_w = tr_
            .vars
            .iter()
            .map(|(name, _)| name.chars().count())
            .max()
            .unwrap_or(4)
            .clamp(4, 28) as f32
            * 7.6
            + 56.0;
        let now = &tr_.values[at];
        let before = at.checked_sub(1).map(|k| &tr_.values[k]);
        egui::ScrollArea::vertical()
            .id_salt("debug-vars")
            .auto_shrink([false; 2])
            .show_rows(&mut child, 22.0, tr_.vars.len(), |ui, range| {
                for k in range {
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
                    let hover = crate::motion::hover_if(&resp, ui.rect_contains_pointer(r));
                    ui.painter().rect_filled(
                        r,
                        CornerRadius::same(4),
                        crate::motion::with_alpha(t.hover_wash(), hover),
                    );
                    let (name, line) = &tr_.vars[k];
                    let p = ui.painter();
                    let g = p.text(
                        pos2(r.left() + 6.0, r.center().y),
                        Align2::LEFT_CENTER,
                        name,
                        mono.clone(),
                        c.text,
                    );
                    p.text(
                        pos2(g.right() + 8.0, r.center().y),
                        Align2::LEFT_CENTER,
                        trf!("Ln {line}"),
                        theme::regular(10.5),
                        c.dim,
                    );
                    let v = now.get(k).map(String::as_str).unwrap_or("");
                    let changed = before.is_some_and(|b| b.get(k).map(String::as_str) != Some(v));
                    let col = if changed { t.accent } else { c.text };
                    let room = r.right() - (r.left() + names_w) - 8.0;
                    let shown = crate::format::elide_to(p, &v.replace('\n', " "), &mono, room);
                    p.text(
                        pos2(r.left() + names_w, r.center().y),
                        Align2::LEFT_CENTER,
                        shown,
                        mono.clone(),
                        col,
                    );
                    // A click goes to where it's written.
                    if resp.tip(v).clicked()
                        && let Some(d) = self.editor.docs.get_mut(self.editor.active)
                    {
                        d.jump = Some(line.saturating_sub(1));
                    }
                }
            });
        // Mark the bar on the chart (while the pointer isn't on it).
        if !stale && hovered.is_none() {
            self.chart_ui.sync_cross = Some((time, None));
            self.editor.debug.marked = true;
        }
        let dbg = &mut self.editor.debug;
        if to_last {
            dbg.at = n - 1;
        } else if let Some(s) = step {
            dbg.at = (at as isize + s).clamp(0, n as isize - 1) as usize;
        }
    }

    fn unmark(&mut self) {
        if std::mem::take(&mut self.editor.debug.marked) {
            self.chart_ui.sync_cross = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_keeps_every_bars_values() {
        let bars: Vec<Bar> = (0..50)
            .map(|i| {
                let c = 100.0 + i as f64;
                Bar {
                    time: i * 3_600_000,
                    open: c,
                    high: c + 1.0,
                    low: c - 1.0,
                    close: c,
                    quote_volume: None,
                    volume: 1.0,
                }
            })
            .collect();
        let sess = vec![false; bars.len()];
        let src = "//@version=6\nindicator(\"d\")\nvar n = 0\nn += 1\nx = close * 2\nk = chart.is_kagi\nplot(x)\n";
        let tf = Timeframe::parse("1h").unwrap();
        let t = run(
            src,
            "d.pine",
            Default::default(),
            None,
            &bars,
            &sess,
            tf,
            &AtomicBool::new(false),
            ("X".into(), tf),
            opentern_series::study::ChartKind::Kagi,
        )
        .unwrap()
        .unwrap();
        assert_eq!(t.vars.iter().map(|v| v.0.as_str()).collect::<Vec<_>>(), ["n", "x", "k"]);
        assert_eq!(t.times.len(), 50);
        assert_eq!(t.values[0], ["1", "200", "true"]);
        assert_eq!(t.values[49], ["50", "298", "true"]);
        assert!(t.error.is_none());
        // A runtime error stops it on its bar.
        let src = "//@version=6\nindicator(\"d\")\na = array.new<float>(0)\nv = bar_index > 10 ? array.get(a, 3) : 0.0\nplot(v)\n";
        let t = run(
            src,
            "d.pine",
            Default::default(),
            None,
            &bars,
            &sess,
            tf,
            &AtomicBool::new(false),
            ("X".into(), tf),
            Default::default(),
        )
        .unwrap()
        .unwrap();
        let (k, e) = t.error.expect("stopped");
        assert_eq!(k, 11, "{e}");
        // A compile error is said as it is.
        let e = run(
            "plot(",
            "d.pine",
            Default::default(),
            None,
            &bars,
            &sess,
            tf,
            &AtomicBool::new(false),
            ("X".into(), tf),
            Default::default(),
        )
        .err()
        .expect("an error");
        assert!(!e.is_empty());
    }

    /// Debug in the editor: the Debug tab lists the variables on the last
    /// bar, the stepper moves the bar, and the chart marks it until the
    /// tab goes.
    #[test]
    fn the_debug_tab_steps_and_marks_the_chart() {
        let mut d = crate::drive::Driver::new("pine-debug");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("dbg.pine"),
            "//@version=6\nindicator(\"d\")\nvar barsSeen = 0\nbarsSeen += 1\nplot(close)\n",
        )
        .unwrap();
        d.app.open_in_editor("dbg.pine");
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        d.app.layout.panel_h = 460.0;
        for _ in 0..30 {
            d.frame(vec![]);
        }
        d.app.debug_script();
        d.wait(|a| a.editor.debug.trace.is_some());
        let n = d.app.chart.bars.len();
        let last = d
            .app
            .editor
            .debug
            .trace
            .as_ref()
            .unwrap()
            .values
            .last()
            .unwrap()
            .clone();
        assert_eq!(last, [n.to_string()]);
        assert!(d.text_rect("barsSeen").is_some(), "the variable is listed");
        assert!(d.text_rect(&n.to_string()).is_some(), "with its value on the last bar");
        let t_last = *d.app.editor.debug.trace.as_ref().unwrap().times.last().unwrap();
        d.frame(vec![]);
        assert_eq!(
            d.app.chart_ui.sync_cross,
            Some((t_last, None)),
            "the bar is marked on the chart"
        );
        // A bar back.
        let back = d.text_rect(crate::icons::ph::CARET_LEFT).expect("the stepper");
        d.click(back.center());
        d.frame(vec![]);
        assert!(d.text_rect(&(n - 1).to_string()).is_some());
        assert_ne!(d.app.chart_ui.sync_cross, Some((t_last, None)));
        // Away from the editor: the chart's line goes.
        d.app.layout.tab = None;
        // (The panel slides shut first.)
        for _ in 0..90 {
            d.frame(vec![]);
        }
        assert_eq!(d.app.chart_ui.sync_cross, None);
    }
}
