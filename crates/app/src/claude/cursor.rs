//! The agent at work in the rest of the app: its cursor (the chart's, see
//! `chart/agent.rs`) glides to the tab, box, filter or button a tool call
//! used and presses it, and what came of it comes in piece by piece (the
//! screener's rows, the Lab's results, the report's numbers, a map's tiles).
//!
//! The tool did its work and answered at once; this only plays it back, so
//! the agent never waits on it. What the cursor hasn't reached yet isn't
//! painted. A place that isn't on screen is passed over, and a press of the
//! mouse shows everything at once.
//!
//! A tool call queues [`Step`]s ([`Cursor::play`]). The app's own widgets
//! say where they are with [`mark`] and ask how much of them shows with
//! [`shown`] and [`part`]; with nothing playing those cost a lookup.
//!
//! Settings → General → "Agent animations" turns it off (`App::agent_anim`).

use super::control::norm;
use crate::app::App;
use crate::motion;
use crate::shell::{Tab, Widget};
use crate::theme::Theme;
use egui::{Color32, Context, CornerRadius, Id, Pos2, Rect, Stroke, Ui, vec2};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

/// The move to the next place, and the press once there.
const TRAVEL: f64 = 0.3;
const PRESS: f64 = 0.12;
/// Between steps.
const GAP: f64 = 0.04;
/// How long a place gets to come on screen (a panel sliding open).
const MISSING: f64 = 0.45;
/// A place the cursor reached comes in over this long, and stays lit.
const POP: f64 = 0.26;
const LIT: f64 = 0.7;
/// Pieces of a result: how far apart they start, all of them at most, and
/// how long each takes.
const STAGGER: f64 = 0.035;
const SPREAD: f64 = 0.7;
const PIECE: f64 = 0.3;
/// A curve draws in from the left over this long.
const SWEEP: f64 = 0.9;
/// The cursor stays this long after the last step, then fades.
const LINGER: f64 = 1.2;
const FADE: f64 = 0.35;
/// Many steps in a row are played faster, to take about this long at most.
const MOST: f64 = 3.6;
const GHOSTS: [f64; 3] = [0.05, 0.1, 0.15];

/// A place the cursor can go to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Spot {
    PanelTab(Tab),
    PanelSize,
    Rail(Widget),
    /// A button of the top bar ("ticker", "interval", "indicators", …).
    Bar(&'static str),
    ScreenUniverse,
    ScreenInterval,
    ScreenScript(usize),
    ScreenFilter(usize),
    ScreenRun,
    LabMode(u8),
    LabInput(usize),
    LabRun,
    ReportSettings,
    Index(u64),
    PaperOrder,
}

impl Spot {
    /// An index in the Indices tab's list, by its ticker.
    pub fn index(ticker: &str) -> Spot {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        ticker.hash(&mut h);
        Spot::Index(h.finish())
    }
}

/// A result that comes in piece by piece.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Scene {
    Screener,
    /// The last of the screener's symbols came in: its rows light up.
    Screened,
    Lab,
    Report,
    Index,
    Overview,
    Seasonality,
}

/// One thing for the cursor to do.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Step {
    pub spot: Spot,
    /// Not painted until the cursor gets there (a filter it adds).
    pub adds: bool,
    /// What comes in once it's pressed.
    pub then: Option<Scene>,
}

impl Step {
    pub fn press(spot: Spot) -> Step {
        Step {
            spot,
            adds: false,
            then: None,
        }
    }

    pub fn add(spot: Spot) -> Step {
        Step {
            adds: true,
            ..Step::press(spot)
        }
    }

    pub fn then(self, scene: Scene) -> Step {
        Step {
            then: Some(scene),
            ..self
        }
    }
}

struct Cur {
    step: Step,
    /// When its turn came, and when the cursor set off (the place was on
    /// screen), from where.
    since: f64,
    go: Option<(f64, Pos2)>,
}

/// What this frame's widgets need to know.
#[derive(Default)]
struct Stage {
    now: f64,
    /// Where the cursor goes next, until it sets off.
    target: Option<Spot>,
    /// Added, not reached yet.
    hidden: Vec<Spot>,
    /// Reached: (place, when, whether it was added).
    popped: Vec<(Spot, f64, bool)>,
    /// Results: when they began to come in; `None`: waiting for the press.
    scenes: Vec<(Scene, Option<f64>)>,
}

/// Where the places are this frame.
type Marks = HashMap<Spot, Rect>;

fn stage_id() -> Id {
    Id::new("agent-cursor-stage")
}

fn marks_id() -> Id {
    Id::new("agent-cursor-marks")
}

fn stage(ctx: &Context) -> Option<Arc<Stage>> {
    ctx.data(|d| d.get_temp::<Option<Arc<Stage>>>(stage_id())).flatten()
}

/// Says where a place is, while the cursor is at work. Scrolled out of a
/// list, it's brought into view when it's next.
pub fn mark(ui: &Ui, spot: Spot, rect: Rect) {
    let Some(stage) = stage(ui.ctx()) else { return };
    let seen = rect.intersect(ui.clip_rect());
    if seen.width() < 4.0 || seen.height() < rect.height().min(20.0) * 0.6 {
        if stage.target == Some(spot) {
            ui.scroll_to_rect(rect, Some(egui::Align::Center));
        }
        return;
    }
    ui.ctx()
        .data_mut(|d| d.get_temp_mut_or_default::<Marks>(marks_id()).insert(spot, seen));
}

/// How much of a place shows (0–1): none of one the cursor has yet to add.
pub fn shown(ui: &Ui, spot: Spot) -> f32 {
    let Some(s) = stage(ui.ctx()) else { return 1.0 };
    if s.hidden.contains(&spot) {
        return 0.0;
    }
    match s.popped.iter().find(|(p, _, adds)| *p == spot && *adds) {
        Some((_, at, _)) => motion::ease_out(((s.now - at) / POP) as f32),
        None => 1.0,
    }
}

/// How much of a result's piece `k` shows (0–1).
pub fn part(ui: &Ui, scene: Scene, k: usize) -> f32 {
    let Some(s) = stage(ui.ctx()) else { return 1.0 };
    match s.scenes.iter().find(|(x, _)| *x == scene) {
        Some((_, Some(at))) => piece(s.now - at, k),
        Some((_, None)) => 0.0,
        None => 1.0,
    }
}

fn piece(since: f64, k: usize) -> f32 {
    let late = (k as f64 * STAGGER).min(SPREAD);
    motion::ease_out(((since - late) / PIECE) as f32)
}

/// How far a result's curve has been drawn from the left (0–1).
pub fn swept(ui: &Ui, scene: Scene) -> f32 {
    let Some(s) = stage(ui.ctx()) else { return 1.0 };
    match s.scenes.iter().find(|(x, _)| *x == scene) {
        Some((_, Some(at))) => motion::ease_out(((s.now - at) / SWEEP) as f32),
        Some((_, None)) => 0.0,
        None => 1.0,
    }
}

/// `rect` as far as the curve in it has been drawn.
pub fn clip(ui: &Ui, scene: Scene, rect: Rect) -> Rect {
    let mut r = rect;
    r.set_width(rect.width() * swept(ui, scene));
    r
}

/// Draws `add` at `alpha` of what it would be (and as usual at 1).
pub fn faded<R>(ui: &mut Ui, alpha: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    if alpha >= 1.0 {
        return add(ui);
    }
    let before = ui.opacity();
    ui.set_opacity(before * alpha);
    let r = add(ui);
    ui.set_opacity(before);
    r
}

/// The agent's cursor over the app.
#[derive(Default)]
pub struct Cursor {
    name: String,
    queue: VecDeque<Step>,
    cur: Option<Cur>,
    popped: Vec<(Spot, f64, bool)>,
    scenes: Vec<(Scene, Option<f64>)>,
    /// Scenes asked for outside a frame: they start on the next one.
    start: Vec<Scene>,
    at: Option<Pos2>,
    shown: f64,
    idle: Option<f64>,
    trail: VecDeque<(f64, Pos2)>,
    /// Played this much faster (many steps queued).
    pace: f64,
}

impl Cursor {
    /// Queues what the agent `name` just did.
    pub fn play(&mut self, name: &str, steps: impl IntoIterator<Item = Step>) {
        for s in steps {
            // The same again, still to come: once is enough.
            if self.queue.back() == Some(&s) {
                continue;
            }
            if let Some(scene) = s.then {
                self.scenes.retain(|(x, _)| *x != scene);
                self.scenes.push((scene, None));
            }
            self.queue.push_back(s);
        }
        self.name = name.to_string();
        self.idle = None;
        let long = self.queue.len() as f64 * (TRAVEL + PRESS + GAP);
        self.pace = (long / MOST).max(1.0);
    }

    /// A result is in: it comes in from now (or once the cursor has pressed
    /// what asked for it).
    pub fn reveal(&mut self, scene: Scene) {
        if self.scenes.iter().any(|(s, at)| *s == scene && at.is_none()) {
            return;
        }
        self.scenes.retain(|(s, _)| *s != scene);
        self.scenes.push((scene, None));
        self.start.push(scene);
    }

    /// Anything to play, or a cursor still on screen.
    pub fn active(&self) -> bool {
        self.playing() || self.idle.is_some() || !self.popped.is_empty()
    }

    /// Something is still to be shown.
    pub fn playing(&self) -> bool {
        self.cur.is_some() || !self.queue.is_empty() || !self.scenes.is_empty()
    }

    /// Shows everything at once.
    pub fn finish(&mut self) {
        *self = Cursor::default();
    }

    fn fire(&mut self, scene: Option<Scene>, now: f64) {
        for (s, at) in &mut self.scenes {
            if Some(*s) == scene {
                at.get_or_insert(now);
            }
        }
    }

    /// Before the frame's widgets: what they may show.
    pub fn begin(&mut self, ctx: &Context) {
        if !self.active() {
            if stage(ctx).is_some() {
                ctx.data_mut(|d| {
                    d.insert_temp::<Option<Arc<Stage>>>(stage_id(), None);
                    d.remove_temp::<Marks>(marks_id());
                });
            }
            return;
        }
        let now = ctx.input(|i| i.time);
        // A press of the mouse: the user wants to get on.
        if ctx.input(|i| i.pointer.any_pressed()) {
            self.finish();
            return self.begin(ctx);
        }
        // A result waits for the cursor to have pressed everything.
        if self.cur.is_none() && self.queue.is_empty() {
            for s in std::mem::take(&mut self.start) {
                self.fire(Some(s), now);
            }
        }
        self.popped.retain(|(_, at, _)| now - at < LIT);
        self.scenes
            .retain(|(_, at)| at.is_none_or(|at| now - at < (SPREAD + PIECE).max(SWEEP)));
        let hidden = self
            .cur
            .iter()
            .map(|c| c.step)
            .chain(self.queue.iter().copied())
            .filter(|s| s.adds)
            .map(|s| s.spot)
            .collect();
        let s = Stage {
            now,
            target: self.cur.as_ref().filter(|c| c.go.is_none()).map(|c| c.step.spot),
            hidden,
            popped: self.popped.clone(),
            scenes: self.scenes.clone(),
        };
        ctx.data_mut(|d| {
            d.insert_temp(stage_id(), Some(Arc::new(s)));
            d.insert_temp(marks_id(), Marks::new());
        });
    }

    /// After the frame's widgets: moves on and paints the cursor over them.
    /// `from` is where the chart's own cursor was, if it just worked.
    pub fn end(&mut self, ctx: &Context, t: &Theme, from: Option<Pos2>) {
        if !self.active() {
            return;
        }
        let now = ctx.input(|i| i.time);
        let marks: Marks = ctx.data(|d| d.get_temp(marks_id())).unwrap_or_default();
        self.advance(now, &marks, from, ctx.content_rect());
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("agent-cursor")));
        // What it pressed stays lit for a moment.
        for (spot, at, _) in &self.popped {
            let Some(r) = marks.get(spot) else { continue };
            let left = 1.0 - ((now - at) / LIT).clamp(0.0, 1.0) as f32;
            let grown = r.expand(1.0 + 3.0 * (1.0 - left));
            p.rect_stroke(
                grown,
                CornerRadius::same(8),
                Stroke::new(1.5, motion::with_alpha(t.accent, 0.8 * left)),
                egui::StrokeKind::Outside,
            );
        }
        self.paint(&p, t, now);
        ctx.request_repaint();
    }

    fn advance(&mut self, now: f64, marks: &Marks, from: Option<Pos2>, screen: Rect) {
        let pace = self.pace.max(1.0);
        let (travel, press, gap) = (TRAVEL / pace, PRESS / pace, GAP / pace);
        if let Some(c) = &mut self.cur {
            let target = marks.get(&c.step.spot).map(|r| tip(*r));
            let done = match (c.go, target) {
                (None, Some(to)) => {
                    let start = self.at.or(from).unwrap_or(to + vec2(-90.0, 60.0));
                    if self.at.is_none() {
                        self.shown = now;
                    }
                    c.go = Some((now, start));
                    self.at = Some(start);
                    false
                }
                (None, None) => now - c.since > MISSING,
                (Some((since, start)), target) => {
                    let e = now - since;
                    if let Some(to) = target {
                        let u = motion::ease_in_out((e / travel) as f32);
                        self.at = Some(start.lerp(to, u));
                    }
                    if e >= travel && !self.popped.iter().any(|(s, at, _)| *s == c.step.spot && *at >= since) {
                        self.popped.push((c.step.spot, now, c.step.adds));
                    }
                    e >= travel + press + gap
                }
            };
            if done {
                let then = c.step.then;
                self.cur = None;
                self.fire(then, now);
            }
        }
        if self.cur.is_none() {
            self.cur = self.queue.pop_front().map(|step| Cur {
                step,
                since: now,
                go: None,
            });
            if self.cur.is_some() {
                self.idle = None;
            } else if self.idle.is_none() && self.at.is_some() {
                self.idle = Some(now);
            }
        }
        if self.idle.is_some_and(|t| now - t > LINGER + FADE) {
            self.idle = None;
            self.at = None;
            self.trail.clear();
        }
        // The window got smaller.
        if let Some(a) = &mut self.at {
            *a = a.clamp(screen.min, screen.max);
        }
    }

    fn paint(&mut self, p: &egui::Painter, t: &Theme, now: f64) {
        let Some(at) = self.at else {
            self.trail.clear();
            return;
        };
        let came = motion::ease_out(((now - self.shown) / 0.25) as f32);
        let left = self
            .idle
            .map_or(1.0, |t| 1.0 - ((now - t - LINGER) / FADE).clamp(0.0, 1.0) as f32);
        let alpha = came * left;
        if self.trail.back().is_none_or(|(_, q)| *q != at) {
            self.trail.push_back((now, at));
        }
        while self.trail.front().is_some_and(|(w, _)| now - w > 0.3) {
            self.trail.pop_front();
        }
        let name = if self.name.is_empty() { "Agent" } else { &self.name };
        for (k, back) in GHOSTS.iter().enumerate().rev() {
            let Some(&(_, q)) = self.trail.iter().rev().find(|(w, _)| *w <= now - back) else {
                continue;
            };
            if q.distance(at) >= 6.0 {
                crate::chart::agent::pill(p, t, q, name, alpha * [0.32, 0.18, 0.09][k], false);
            }
        }
        // The press: a ring that opens from the tip.
        if let Some((_, when, _)) = self.popped.last() {
            let u = ((now - when) / 0.35).clamp(0.0, 1.0) as f32;
            if u < 1.0 {
                p.circle_stroke(
                    at,
                    4.0 + 14.0 * motion::ease_out(u),
                    Stroke::new(2.0, motion::with_alpha(t.accent, (1.0 - u) * alpha)),
                );
            }
        }
        crate::chart::agent::pill(p, t, at, name, alpha, true);
        crate::chart::agent::pointer(p, at, alpha);
    }
}

/// Where on a place the cursor points: its middle, or near the left of a
/// wide one (its name is there).
fn tip(r: Rect) -> Pos2 {
    egui::pos2(
        r.center().x.min(r.left() + 90.0),
        r.center().y + (r.height() * 0.15).min(4.0),
    )
}

/// A soft accent wash over a piece that's coming in.
pub fn wash(ui: &Ui, t: &Theme, rect: Rect, alpha: f32) {
    if alpha > 0.0 && alpha < 1.0 {
        let c: Color32 = motion::with_alpha(t.accent, 0.16 * (1.0 - alpha));
        ui.painter().rect_filled(rect, 4, c);
    }
}

/// The arrangement before a tool call, to tell what it changed.
#[derive(Clone, Copy)]
pub(crate) struct Before {
    tab: Option<Tab>,
    widget: Option<Widget>,
    size: (bool, f32),
}

impl App {
    pub(crate) fn agent_before(&self) -> Before {
        Before {
            tab: self.layout.tab,
            widget: self.layout.widget,
            size: (self.layout.panel_max, self.layout.panel_h),
        }
    }

    /// Plays back what a tool call just did.
    pub(crate) fn agent_plays(&mut self, chat: u64, tool: &str, a: &Value, before: Before) {
        if !self.agent_anim {
            return;
        }
        let action = norm(a.get("action").and_then(Value::as_str).unwrap_or(""));
        let has = |k: &str| a.get(k).is_some_and(|v| !v.is_null());
        let on = self.layout.tab;
        // The tab it opened, if it wasn't open.
        let opened = on
            .filter(|t| before.tab != Some(*t))
            .map(|t| Step::press(Spot::PanelTab(t)));
        let mut steps: Vec<Step> = Vec::new();
        match tool {
            "screener" if matches!(action.as_str(), "set" | "run") && on == Some(Tab::Screener) => {
                // Just opened: all of the setup is new to look at.
                let all = opened.is_some();
                steps.extend(opened);
                if has("universe") {
                    steps.push(Step::press(Spot::ScreenUniverse));
                }
                if has("timeframe") {
                    steps.push(Step::press(Spot::ScreenInterval));
                }
                let setup = &self.screener.setup;
                if all || has("scripts") || has("script") {
                    let filled = |c: &crate::screener::ScriptCol| c.script != crate::screener::ScreenScript::None;
                    let which = setup.scripts.iter().enumerate().filter(|(_, c)| filled(c));
                    steps.extend(which.map(|(k, _)| Step::add(Spot::ScreenScript(k))));
                }
                if all || has("filters") {
                    steps.extend((0..setup.filters.len()).map(|k| Step::add(Spot::ScreenFilter(k))));
                }
                if action == "run" {
                    steps.push(Step::press(Spot::ScreenRun).then(Scene::Screener));
                }
            }
            "strategy_lab" if matches!(action.as_str(), "set" | "run") && on == Some(Tab::Lab) => {
                let all = opened.is_some();
                steps.extend(opened);
                if all || has("mode") {
                    steps.push(Step::press(Spot::LabMode(self.lab_mode())));
                }
                if all || has("params") {
                    steps.extend(self.lab_varied().into_iter().map(|k| Step::press(Spot::LabInput(k))));
                }
                if action == "run" {
                    steps.push(Step::press(Spot::LabRun));
                }
            }
            "strategy_report" if on == Some(Tab::Report) => {
                steps.extend(opened);
                self.cursor.reveal(Scene::Report);
            }
            "strategy_settings" if action == "set" && on == Some(Tab::Report) => {
                steps.push(Step::press(Spot::ReportSettings));
            }
            "custom_index" if matches!(action.as_str(), "edit" | "open" | "show" | "rebalance") => {
                return self.agent_shows_index(chat, before, false);
            }
            "market_overview" if action == "open" => {
                steps.push(Step::press(Spot::Bar("overview")).then(Scene::Overview));
            }
            "seasonality" if on == Some(Tab::Seasonality) => self.cursor.reveal(Scene::Seasonality),
            "open_panel" => {
                let scene = match on {
                    Some(Tab::Screener) => Some(Scene::Screener),
                    Some(Tab::Seasonality) => Some(Scene::Seasonality),
                    Some(Tab::Indices) => Some(Scene::Index),
                    Some(Tab::Report) => Some(Scene::Report),
                    Some(Tab::Lab) => Some(Scene::Lab),
                    _ => None,
                };
                if let (Some(s), Some(scene)) = (opened, scene) {
                    steps.push(s.then(scene));
                } else {
                    steps.extend(opened);
                }
                if on.is_some() && before.size != (self.layout.panel_max, self.layout.panel_h) {
                    steps.push(Step::press(Spot::PanelSize));
                }
            }
            "open_symbol" => steps.push(Step::press(Spot::Bar("ticker"))),
            "set_timeframe" => steps.push(Step::press(Spot::Bar("interval"))),
            "add_indicator" | "add_script_to_chart" => steps.push(Step::press(Spot::Bar("indicators"))),
            "replay" if action == "start" || action == "stop" => steps.push(Step::press(Spot::Bar("replay"))),
            "alerts" if action == "create" => steps.push(Step::press(Spot::Bar("alert"))),
            "paper_trading" if on == Some(Tab::Paper) && action == "order" => {
                steps.push(Step::press(Spot::PaperOrder));
            }
            _ => {
                // Whatever else opened a tab.
                steps.extend(opened);
            }
        }
        // A side panel it opened (the watchlist, Order flow, …).
        if let Some(w) = self.layout.widget
            && before.widget != Some(w)
        {
            steps.push(Step::press(Spot::Rail(w)));
        }
        self.agent_steps(chat, steps);
    }

    /// The Indices tab with the index the agent made, changed or opened.
    pub(crate) fn agent_shows_index(&mut self, chat: u64, before: Before, made: bool) {
        if !self.agent_anim || self.layout.tab != Some(Tab::Indices) {
            return;
        }
        let mut steps = Vec::new();
        if before.tab != Some(Tab::Indices) {
            steps.push(Step::press(Spot::PanelTab(Tab::Indices)));
        }
        if let Some(t) = self.indices.open.as_deref().filter(|_| !self.indices.compare) {
            let spot = Spot::index(t);
            let step = if made { Step::add(spot) } else { Step::press(spot) };
            steps.push(step.then(Scene::Index));
        }
        self.agent_steps(chat, steps);
    }

    /// A result a call waited for is in.
    pub(crate) fn agent_reveals(&mut self, scene: Scene) {
        if self.agent_anim {
            self.cursor.reveal(scene);
            self.egui_ctx.request_repaint();
        }
    }

    fn agent_steps(&mut self, chat: u64, steps: Vec<Step>) {
        if !steps.is_empty() {
            let name = self.claude.chat_agent(chat).name();
            self.cursor.play(name, steps);
        }
        if self.cursor.active() {
            self.egui_ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(spots: &[Spot]) -> Marks {
        spots
            .iter()
            .enumerate()
            .map(|(k, s)| {
                (
                    *s,
                    Rect::from_min_size(egui::pos2(100.0 * k as f32, 50.0), vec2(80.0, 24.0)),
                )
            })
            .collect()
    }

    fn run(c: &mut Cursor, m: &Marks, from: f64, secs: f64) -> f64 {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 640.0));
        let mut now = from;
        while now < from + secs {
            c.advance(now, m, None, screen);
            now += 1.0 / 60.0;
        }
        now
    }

    #[test]
    fn it_presses_each_place_then_the_result_comes_in() {
        let mut c = Cursor::default();
        let (a, b) = (Spot::ScreenFilter(0), Spot::ScreenRun);
        c.play("Claude", [Step::add(a), Step::press(b).then(Scene::Screener)]);
        let m = marks(&[a, b]);
        let now = run(&mut c, &m, 0.0, 0.5);
        assert_eq!(c.popped[0].0, a);
        assert_eq!(c.scenes, [(Scene::Screener, None)], "not before Run is pressed");
        run(&mut c, &m, now, 0.8);
        assert!(c.scenes[0].1.is_some());
        assert!(c.cur.is_none() && c.queue.is_empty());
    }

    #[test]
    fn a_place_off_screen_is_passed_over() {
        let mut c = Cursor::default();
        c.play(
            "Claude",
            [
                Step::press(Spot::LabRun),
                Step::press(Spot::ScreenRun).then(Scene::Screener),
            ],
        );
        run(&mut c, &marks(&[]), 0.0, 1.2);
        assert!(c.scenes[0].1.is_some(), "its result still shows");
        assert!(c.at.is_none(), "no cursor with nowhere to go");
        assert!(c.cur.is_none() && c.queue.is_empty());
    }

    #[test]
    fn many_steps_are_played_faster() {
        let mut c = Cursor::default();
        let spots: Vec<Spot> = (0..40).map(Spot::ScreenFilter).collect();
        c.play("Claude", spots.iter().map(|s| Step::add(*s)));
        run(&mut c, &marks(&spots), 0.0, MOST + 2.0);
        assert!(c.queue.is_empty() && c.cur.is_none());
    }

    #[test]
    fn pieces_come_in_one_after_another() {
        assert_eq!(piece(0.0, 0), 0.0);
        assert!(piece(0.1, 0) > piece(0.1, 2));
        assert_eq!(piece(SPREAD + PIECE, 500), 1.0, "the last ones don't wait long");
    }
}

#[cfg(test)]
mod drive_tests {
    use super::*;
    use crate::drive::Driver;
    use serde_json::json;

    fn call(d: &mut Driver, name: &str, args: Value) {
        let n = d.app.claude.answers.len();
        let r = match d.app.claude_tool(1, "r", &json!(1), name, &args) {
            Some(r) => r,
            None => {
                d.wait(|a| a.claude.answers.len() > n);
                d.app.claude.answers[n].clone()
            }
        };
        assert!(!r["isError"].as_bool().unwrap_or(false), "{name}: {r}");
    }

    fn frames(d: &mut Driver, secs: f64) {
        for _ in 0..(secs * 60.0) as usize {
            d.frame(vec![]);
        }
    }

    fn filters() -> Value {
        json!({"action": "set", "filters": [
            {"field": "rsi", "op": "above", "value": 1}, {"field": "change", "op": "above", "value": -90}]})
    }

    #[test]
    fn the_cursor_works_the_screener() {
        let mut d = Driver::new("cursor-screener");
        d.wait(|a| a.chart.bars.len() > 80);
        call(&mut d, "open_panel", json!({"tab": "screener"}));
        frames(&mut d, 4.0);
        assert!(!d.app.cursor.active(), "done and gone");
        call(&mut d, "screener", filters());
        d.frame(vec![]);
        d.frame(vec![]);
        let seen = |d: &Driver, k| {
            let s = stage(&d.ctx).expect("playing");
            !s.hidden.contains(&Spot::ScreenFilter(k))
        };
        assert!(!seen(&d, 0) && !seen(&d, 1), "added as the cursor gets there");
        frames(&mut d, 0.2);
        assert!(d.text_rect("Claude").is_some(), "its name is on the cursor");
        frames(&mut d, 0.45);
        assert!(seen(&d, 0) && !seen(&d, 1), "one after the other");
        frames(&mut d, 4.0);
        assert!(!d.app.cursor.active() && stage(&d.ctx).is_none());

        // Running it: the rows come in after Run is pressed.
        call(
            &mut d,
            "screener",
            json!({"action": "run", "universe": "Crypto majors"}),
        );
        frames(&mut d, 5.0);
        assert!(!d.app.cursor.playing());

        // A press of the mouse shows everything at once.
        call(&mut d, "screener", filters());
        d.frame(vec![]);
        assert!(d.app.cursor.playing());
        d.click(egui::pos2(500.0, 300.0));
        assert!(!d.app.cursor.active() && stage(&d.ctx).is_none());

        // Turned off: nothing plays.
        d.app.agent_anim = false;
        call(&mut d, "screener", filters());
        assert!(!d.app.cursor.active());
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn the_cursor_works_the_report_and_the_lab() {
        let mut d = Driver::new("cursor-lab");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("cross.pine"),
            "//@version=6\nstrategy(\"Cross\", overlay = true)\n\
             fast = input.int(5, \"Fast\")\nslow = input.int(20, \"Slow\")\n\
             if ta.crossover(ta.sma(close, fast), ta.sma(close, slow))\n    strategy.entry(\"L\", strategy.long)\n\
             if ta.crossunder(ta.sma(close, fast), ta.sma(close, slow))\n    strategy.close(\"L\")\n",
        )
        .unwrap();
        d.app.add_script("cross.pine");
        d.wait(|a| a.strategies.runs.iter().any(|r| !r.broker.trades.is_empty()));
        // Reading the report shows it, beside the chart.
        call(&mut d, "strategy_report", json!({}));
        assert_eq!(d.app.layout.tab, Some(Tab::Report));
        call(&mut d, "open_panel", json!({"tab": "report", "size": "half"}));
        d.frame(vec![]);
        assert!(d.app.cursor.playing());
        frames(&mut d, 5.0);
        assert!(!d.app.cursor.active());
        let trades = d.app.strategies.runs[0].report.all.total_trades.to_string();
        assert!(d.text_rect(&trades).is_some(), "its numbers are all there");
        assert!(d.app.chart_ui.main_rect.height() > 80.0, "the chart shows too");
        // The Lab: its inputs, Run, and the results once they're in.
        call(
            &mut d,
            "strategy_lab",
            json!({"action": "run", "mode": "optimize", "params": [{"input": "Fast", "from": 3, "to": 6, "step": 1}]}),
        );
        frames(&mut d, 8.0);
        assert!(!d.app.cursor.active());
        // A picture of the window has all of it.
        call(&mut d, "strategy_lab", json!({"action": "set", "mode": "walk_forward"}));
        assert!(d.app.cursor.playing());
        let _ = d.app.claude_tool(1, "r", &json!(1), "snapshot", &json!({}));
        assert!(!d.app.cursor.active());
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn the_cursor_shows_an_index_and_the_overview() {
        let mut d = Driver::new("cursor-index");
        d.wait(|a| a.chart.bars.len() > 80);
        call(
            &mut d,
            "custom_index",
            json!({"action": "create", "name": "Majors", "symbols": ["BTCUSDT", "ETHUSDT"], "weighting": "equal"}),
        );
        assert_eq!(d.app.layout.tab, Some(Tab::Indices));
        frames(&mut d, 5.0);
        assert!(!d.app.cursor.active());
        call(&mut d, "market_overview", json!({"action": "open", "market": "crypto"}));
        d.frame(vec![]);
        assert!(d.app.cursor.playing());
        frames(&mut d, 5.0);
        assert!(!d.app.cursor.active());
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn the_agent_sizes_the_bottom_panel() {
        let mut d = Driver::new("cursor-panel");
        d.wait(|a| a.chart.bars.len() > 80);
        let chart = |d: &mut Driver| {
            frames(d, 1.0);
            d.app.chart_ui.main_rect.height()
        };
        call(&mut d, "open_panel", json!({"tab": "lab", "size": "small"}));
        let small = chart(&mut d);
        call(&mut d, "open_panel", json!({"size": "half"}));
        assert_eq!(d.app.layout.tab, Some(Tab::Lab), "the open tab stays");
        let half = chart(&mut d);
        assert!(half < small && half > 60.0, "{half} of {small}");
        call(&mut d, "open_panel", json!({"size": "max"}));
        assert!(d.app.layout.panel_max);
        call(&mut d, "open_panel", json!({"size": 50}));
        assert!(!d.app.layout.panel_max);
        assert!((chart(&mut d) - half).abs() < 1.0);
        let r = d
            .app
            .claude_tool(1, "r", &json!(1), "open_panel", &json!({"size": "enormous"}));
        assert!(r.unwrap()["isError"].as_bool().unwrap());
        call(&mut d, "open_panel", json!({"tab": "none"}));
        assert_eq!(d.app.layout.tab, None);
    }
}
