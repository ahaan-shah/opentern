//! The agent at work in the rest of the app: its cursor (a dot of light,
//! `dot.rs`; the chart's too, see `chart/agent.rs`) glides to the tab, box, filter or button a tool call
//! used and presses it, and what came of it comes in piece by piece (the
//! screener's rows, the Lab's results, the report's numbers, a map's tiles).
//!
//! What the user sees change at once (a tab, the symbol, a panel's size, a
//! replay) waits for the click: [`Cursor::lead`] plays the way there and the
//! tool runs as the cursor presses (`App::poll_leads`), a third of a second
//! later. The rest is done at once and played back ([`Cursor::play`]): what
//! the cursor hasn't reached yet isn't painted, or shows as it [`was`]. A
//! place that isn't on screen is passed over, and a press of the mouse shows
//! everything at once.
//!
//! The app's own widgets say where they are with [`mark`] and ask how much
//! of them shows with [`shown`] and [`part`]; with nothing playing those
//! cost a lookup.
//!
//! Settings → General → "Agent animations" turns it off (`App::agent_anim`).

use super::control::{PanelSize, norm, num, st};
use super::tag::Tag;
use crate::app::App;
use crate::chart::ChartStyle;
use crate::desk::Piece;
use crate::lab::ParamRow;
use crate::motion;
use crate::screener::ScreenSetup;
use crate::shell::{Tab, Widget};
use crate::theme::Theme;
use egui::{Color32, Context, CornerRadius, Id, Pos2, Rect, Stroke, Ui, vec2};
use opentern_core::{Bar, Timeframe};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The move to the next place, and the press once there.
const TRAVEL: f64 = 0.3;
/// The same when it has only just come on screen.
const ENTER: f64 = 0.24;
const PRESS: f64 = 0.12;
/// Between steps.
const GAP: f64 = 0.04;
/// How long a place gets to come on screen (a panel sliding open).
const MISSING: f64 = 0.45;
/// The same for a place that's on screen already or not at all, and for one
/// the chart is scrolling to.
const MISSING_LEAD: f64 = 0.1;
const MISSING_SLIDE: f64 = 0.9;
/// Something it removes fades over this long.
const ERASE: f64 = 0.22;
/// Dragging an alert's line across the chart.
const DRAG: f64 = 0.45;
/// A panel's edge moves to its new place over this long.
const GLIDE: f64 = 0.32;
/// One chart type melts into another over this long.
const MELT: f64 = 0.35;
/// An alert's line fades once the alert is made.
const SETTLE: f64 = 0.5;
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
/// The same while a tool call waits for it.
const MOST_LEAD: f64 = 1.8;
/// A tool call goes ahead without the cursor after this.
const LEAD_MOST: Duration = Duration::from_millis(3500);

/// A place the cursor can go to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Spot {
    PanelTab(Tab),
    /// The bottom panel's top edge and the side panel's left one.
    PanelEdge,
    SideEdge,
    Rail(Widget),
    /// A button of the top bar ("ticker", "interval", "overview").
    Bar(&'static str),
    /// An interval's own button there.
    Interval(Timeframe),
    ScreenUniverse,
    ScreenInterval,
    ScreenScript(usize),
    ScreenFilter(usize),
    ScreenRun,
    ScreenHidden,
    LabMode(u8),
    LabInput(usize),
    /// An input's from, to and step.
    LabRange(usize),
    LabRun,
    ReportSettings,
    ReportDates,
    Index(u64),
    PaperOrder,
    /// The market overview: its market, chart and period, the heatmap's
    /// button, a sector's title there, the way out of one, and a line of
    /// Performance's legend.
    OverMarket,
    OverChart,
    OverMap,
    OverPeriod(opentern_data::overview::Period),
    OverSector(u64),
    OverBack,
    OverLine(u64),
    /// A symbol's flag in the watchlist (`Spot::flag`).
    Flag(u64),
    /// The theme's button in the top bar.
    Theme,
    /// Where a repaint starts and ends on a chart (its id).
    PaintFrom(u64),
    PaintTo(u64),
    /// A watchlist row (`Spot::watch`).
    Watch(u64),
    /// On a chart (its id): a study's legend row, a drawing, a button of the
    /// replay's bar.
    Study(u64, u64),
    Drawing(u64, u64),
    Replay(&'static str),
    /// The two ends of the line it draws for a price alert.
    AlertFrom,
    AlertTo,
    /// The bar a replay starts from.
    ReplayCut,
    /// A workspace's pill (0-based).
    Workspace(usize),
    /// Where a chart setting shows, on a chart (its id).
    Setting(u64, Place),
}

/// The parts of a chart its settings change.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Place {
    /// The symbol's row of the legend, and the volume at its end.
    Legend,
    Volume,
    /// The last price's tag, and the price scale it's on.
    Price,
    Scale,
}

impl Spot {
    /// A symbol's row in the watchlist.
    pub fn watch(id: &str) -> Spot {
        Spot::Watch(hash(id))
    }

    pub fn flag(id: &str) -> Spot {
        Spot::Flag(hash(id))
    }

    /// An index in the Indices tab's list, by its ticker.
    pub fn index(ticker: &str) -> Spot {
        Spot::Index(hash(ticker))
    }

    pub fn sector(name: &str) -> Spot {
        Spot::OverSector(hash(name))
    }

    pub fn line(key: &str) -> Spot {
        Spot::OverLine(hash(key))
    }
}

fn hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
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

/// What the cursor does once it's there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Press,
    /// It puts the thing there: not painted until the cursor comes.
    Add,
    /// It takes the thing away: it fades.
    Erase,
    /// It gets there with the button held (the line it draws follows).
    Drag,
    /// It presses and stays on it while it moves (a panel's edge).
    Hold,
}

/// One thing for the cursor to do.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Step {
    pub spot: Spot,
    /// Where to go when that isn't on screen.
    pub or: Option<Spot>,
    pub act: Act,
    /// What comes in once it's pressed.
    pub then: Option<Scene>,
    /// A tool call waits for this one.
    lead: bool,
    /// How long the place gets to come on screen.
    patience: f64,
}

impl Step {
    fn new(spot: Spot, act: Act) -> Step {
        Step {
            spot,
            or: None,
            act,
            then: None,
            lead: false,
            patience: MISSING,
        }
    }

    pub fn press(spot: Spot) -> Step {
        Step::new(spot, Act::Press)
    }

    pub fn add(spot: Spot) -> Step {
        Step::new(spot, Act::Add)
    }

    pub fn erase(spot: Spot) -> Step {
        Step::new(spot, Act::Erase)
    }

    pub fn or(self, spot: Spot) -> Step {
        Step { or: Some(spot), ..self }
    }

    pub fn then(self, scene: Scene) -> Step {
        Step {
            then: Some(scene),
            ..self
        }
    }

    /// From setting off to being there.
    fn travel(&self, entering: bool) -> f64 {
        match self.act {
            Act::Drag => DRAG,
            _ if entering => ENTER,
            _ => TRAVEL,
        }
    }

    /// From being there to its effect, and to the next step.
    fn after(&self) -> (f64, f64) {
        match self.act {
            Act::Press | Act::Add => (0.0, PRESS + GAP),
            Act::Erase => (ERASE, ERASE + GAP),
            Act::Drag => (0.0, GAP),
            Act::Hold => (0.0, GLIDE + PRESS),
        }
    }
}

struct Cur {
    step: Step,
    /// When its turn came, and when the cursor set off (the place was on
    /// screen), from where and for how long.
    since: f64,
    go: Option<(f64, Pos2, f64)>,
    /// It got there; its effect has happened.
    there: bool,
    fired: bool,
}

/// The line drawn for a price alert: the chart, the price, and when the
/// alert was made.
#[derive(Clone, Copy)]
struct AlertDraw {
    chart: u64,
    price: f64,
    done: Option<f64>,
}

/// How charts look, by their ids.
type Looks = Vec<(u64, Arc<ChartStyle>)>;

/// How a chart's bars were before the agent changed their type (`bars`:
/// when those changed too, as Heikin Ashi's do).
#[derive(Clone)]
pub struct Was {
    pub style: Arc<ChartStyle>,
    pub bars: Option<Arc<Vec<Bar>>>,
}

/// What this frame's widgets need to know.
#[derive(Default)]
struct Stage {
    now: f64,
    /// Where the cursor goes next, until it sets off.
    target: Option<Spot>,
    /// Added, not reached yet.
    hidden: Vec<Spot>,
    /// All it has yet to do something to, and how some of them looked.
    pending: Vec<Spot>,
    was: Vec<(Spot, String)>,
    /// Reached: (place, when, whether it was added).
    popped: Vec<(Spot, f64, bool)>,
    /// Taken away, and since when.
    erased: Vec<(Spot, f64)>,
    /// Results: when they began to come in; `None`: waiting for the press.
    scenes: Vec<(Scene, Option<f64>)>,
    /// Where the cursor is.
    at: Option<Pos2>,
    /// The alert's line, and how far it's drawn.
    alert: Option<(AlertDraw, f32)>,
    /// The chart and bar time a replay is about to start from, and whether
    /// the cursor is on its way there.
    cut: Option<(u64, i64, bool)>,
    /// The charts being repainted, as they were, and how far it is.
    paint: Looks,
    painted: f32,
    /// Charts whose bars are melting into another type, since when.
    fades: Vec<(u64, Was, f64)>,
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
    // A chart in a window of its own: the cursor is the main window's.
    if ui.ctx().viewport_id() != egui::ViewportId::ROOT {
        return;
    }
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

/// The same for a place drawn over the edge of what `ui` may paint in.
pub fn mark_free(ui: &Ui, spot: Spot, rect: Rect) {
    if stage(ui.ctx()).is_some() && ui.ctx().viewport_id() == egui::ViewportId::ROOT {
        ui.ctx()
            .data_mut(|d| d.get_temp_mut_or_default::<Marks>(marks_id()).insert(spot, rect));
    }
}

/// Whether the cursor is at work (a place worth working out).
pub fn at_work(ctx: &Context) -> bool {
    stage(ctx).is_some_and(|s| !s.pending.is_empty())
}

/// The same for something on the chart, by its painter: `at` is on it.
pub fn mark_at(p: &egui::Painter, spot: Spot, at: Pos2) {
    if stage(p.ctx()).is_some() && p.ctx().viewport_id() == egui::ViewportId::ROOT {
        let r = Rect::from_center_size(at, vec2(8.0, 8.0));
        p.ctx()
            .data_mut(|d| d.get_temp_mut_or_default::<Marks>(marks_id()).insert(spot, r));
    }
}

/// How much of a place shows (0–1): none of one the cursor has yet to add,
/// less and less of one it takes away.
pub fn shown(ui: &Ui, spot: Spot) -> f32 {
    shown_in(ui.ctx(), spot)
}

pub fn shown_in(ctx: &Context, spot: Spot) -> f32 {
    let Some(s) = stage(ctx) else { return 1.0 };
    if s.hidden.contains(&spot) {
        return 0.0;
    }
    if let Some((_, at)) = s.erased.iter().find(|(p, _)| *p == spot) {
        return 1.0 - motion::ease_out(((s.now - at) / ERASE) as f32);
    }
    match s.popped.iter().find(|(p, _, adds)| *p == spot && *adds) {
        Some((_, at, _)) => motion::ease_out(((s.now - at) / POP) as f32),
        None => 1.0,
    }
}

/// Whether the cursor has yet to get to a place.
pub fn pending(ui: &Ui, spot: Spot) -> bool {
    stage(ui.ctx()).is_some_and(|s| s.pending.contains(&spot))
}

/// What a place said before the tool call, until the cursor gets there.
pub fn was(ui: &Ui, spot: Spot) -> Option<String> {
    let s = stage(ui.ctx())?;
    if !s.pending.contains(&spot) {
        return None;
    }
    s.was.iter().find(|(p, _)| *p == spot).map(|(_, w)| w.clone())
}

/// The alert line the agent is drawing on chart `id`: its price, how far
/// across it is (0–1) and how opaque.
pub fn alert_line(ui: &Ui, id: u64) -> Option<(f64, f32, f32)> {
    let s = stage(ui.ctx())?;
    let (a, far) = s.alert.filter(|(a, _)| a.chart == id)?;
    let left = a
        .done
        .map_or(1.0, |t| 1.0 - ((s.now - t) / SETTLE).clamp(0.0, 1.0) as f32);
    Some((a.price, far, left))
}

/// The bar (its time) the agent is about to start a replay from on chart
/// `id`, and where its cursor is while it's on its way there.
pub fn replay_cut(ui: &Ui, id: u64) -> Option<(i64, Option<Pos2>)> {
    let s = stage(ui.ctx())?;
    let (_, time, going) = s.cut.filter(|(c, _, _)| *c == id)?;
    Some((time, s.at.filter(|_| going)))
}

/// How chart `id` looked before the agent repainted it, and how far across
/// (0–1) its new look has come.
pub fn old_look(ui: &Ui, id: u64) -> Option<(Arc<ChartStyle>, f32)> {
    let s = stage(ui.ctx())?;
    let (_, style) = s.paint.iter().find(|(c, _)| *c == id)?;
    Some((style.clone(), s.painted))
}

/// How chart `id`'s bars were before the agent changed their type, and how
/// far (0–1) the new ones have come in.
pub fn fading(ui: &Ui, id: u64) -> Option<(Was, f32)> {
    let s = stage(ui.ctx())?;
    let (_, was, at) = s.fades.iter().find(|(c, _, _)| *c == id)?;
    Some((was.clone(), motion::smooth(((s.now - at) / MELT) as f32)))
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
    /// Who the step under way is for.
    tag: Tag,
    /// What's to come, and who each step is for.
    queue: VecDeque<(Step, Tag)>,
    cur: Option<Cur>,
    popped: Vec<(Spot, f64, bool)>,
    scenes: Vec<(Scene, Option<f64>)>,
    /// Scenes asked for outside a frame: they start on the next one.
    start: Vec<Scene>,
    at: Option<Pos2>,
    shown: f64,
    idle: Option<f64>,
    trail: VecDeque<(f64, Pos2)>,
    /// The place it's going to, or was at last.
    on: Option<Spot>,
    /// When and where it last pressed.
    press: Option<(f64, Pos2)>,
    /// Played this much faster (many steps queued).
    pace: f64,
    was: Vec<(Spot, String)>,
    erased: Vec<(Spot, f64)>,
    alert: Option<AlertDraw>,
    cut: Option<(u64, i64)>,
    paint: Looks,
    fades: Vec<(u64, Was, f64)>,
    /// Pressed for a tool call that's still waiting (`App::agent_pressed`).
    pressed: Vec<Spot>,
    /// Panel edges on the move: where from, since when.
    glides: Vec<(Spot, f32, f64)>,
    /// Frames drawn: none while the window is hidden.
    pub frames: u64,
}

impl Cursor {
    /// Plays the way to what the agent `tag` is about to do. The tool call
    /// waits while [`Cursor::leading`].
    pub fn lead(&mut self, tag: &Tag, mut steps: Vec<Step>) {
        for s in &mut steps {
            s.lead = true;
            s.patience = s.patience.min(MISSING_LEAD);
            if s.spot == Spot::ReplayCut {
                s.patience = MISSING_SLIDE;
            }
        }
        self.play(tag, steps);
    }

    /// A tool call is still waiting for the cursor.
    pub fn leading(&self) -> bool {
        self.todo().any(|s| s.lead)
    }

    /// The tool call didn't wait any longer.
    pub fn unlead(&mut self) {
        self.queue.retain(|(s, _)| !s.lead);
        self.cur.take_if(|c| c.step.lead);
    }

    /// The tool call has run: what it took away is gone.
    pub fn acted(&mut self, now: f64) {
        self.erased.clear();
        self.cut = None;
        if let Some(a) = &mut self.alert {
            a.done.get_or_insert(now);
        }
    }

    /// The steps whose effect is still to come.
    fn todo(&self) -> impl Iterator<Item = Step> + '_ {
        let cur = self.cur.iter().filter(|c| !c.fired).map(|c| c.step);
        cur.chain(self.queue.iter().map(|(s, _)| *s))
    }

    /// An alert's line at `price` is about to be drawn on chart `id`.
    pub fn draw_alert(&mut self, id: u64, price: f64) {
        self.alert = Some(AlertDraw {
            chart: id,
            price,
            done: None,
        });
    }

    /// Charts just got a new look: the cursor sweeps it on, over how they
    /// were. `on` is the one it's seen on.
    pub fn repaint(&mut self, on: u64, was: Looks) -> Vec<Step> {
        self.paint = was;
        let to = Spot::PaintTo(on);
        vec![Step::press(Spot::PaintFrom(on)), Step::new(to, Act::Drag)]
    }

    /// Chart `id`'s bars changed type: they melt from how they `was`.
    pub fn melt(&mut self, id: u64, was: Was, now: f64) {
        self.fades.retain(|(c, _, _)| *c != id);
        self.fades.push((id, was, now));
    }

    #[cfg(test)]
    pub fn melting(&self, id: u64) -> bool {
        self.fades.iter().any(|(c, _, _)| *c == id)
    }

    /// What `spot` said before the tool call: it does until the cursor gets
    /// there.
    pub fn was(&mut self, spot: Spot, text: String) {
        self.was.retain(|(s, _)| *s != spot);
        self.was.push((spot, text));
    }

    /// A panel's edge moves from `size` to where the layout has it now.
    pub fn glide(&mut self, edge: Spot, size: f32, now: f64) {
        self.glides.retain(|(s, _, _)| *s != edge);
        self.glides.push((edge, size, now));
    }

    /// The size a panel is drawn at on the way to `to`.
    pub fn glided(&self, edge: Spot, to: f32, now: f64) -> f32 {
        match self.glides.iter().find(|(s, _, _)| *s == edge) {
            Some((_, from, at)) => egui::lerp(*from..=to, motion::ease_in_out(((now - at) / GLIDE) as f32)),
            None => to,
        }
    }

    /// Queues what the agent `tag` just did.
    pub fn play(&mut self, tag: &Tag, steps: impl IntoIterator<Item = Step>) {
        for s in steps {
            // The same again, still to come: once is enough.
            if self.queue.back().is_some_and(|(q, _)| *q == s) {
                continue;
            }
            if let Some(scene) = s.then {
                self.scenes.retain(|(x, _)| *x != scene);
                self.scenes.push((scene, None));
            }
            self.queue.push_back((s, tag.clone()));
        }
        self.idle = None;
        let long: f64 = self.queue.iter().map(|(s, _)| s.travel(false) + s.after().1).sum();
        let most = if self.leading() { MOST_LEAD } else { MOST };
        self.pace = (long / most).max(1.0);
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
        self.playing()
            || self.idle.is_some()
            || !self.popped.is_empty()
            || !self.glides.is_empty()
            || !self.fades.is_empty()
            || self.alert.is_some()
    }

    /// Something is still to be shown.
    pub fn playing(&self) -> bool {
        self.cur.is_some() || !self.queue.is_empty() || !self.scenes.is_empty()
    }

    /// Shows everything at once.
    pub fn finish(&mut self) {
        *self = Cursor {
            frames: self.frames,
            ..Cursor::default()
        };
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
        self.frames += 1;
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
        if self.todo().next().is_none() {
            for s in std::mem::take(&mut self.start) {
                self.fire(Some(s), now);
            }
        }
        self.popped.retain(|(_, at, _)| now - at < LIT);
        self.scenes
            .retain(|(_, at)| at.is_none_or(|at| now - at < (SPREAD + PIECE).max(SWEEP)));
        self.glides.retain(|(_, _, at)| now - at < GLIDE);
        self.fades.retain(|(_, _, at)| now - at < MELT);
        self.alert.take_if(|a| a.done.is_some_and(|t| now - t > SETTLE));
        let pending: Vec<Spot> = self.todo().map(|s| s.spot).collect();
        self.was.retain(|(s, _)| pending.contains(s));
        // How far a line is drawn, or a chart painted.
        let dragged = |to: fn(&Spot) -> bool| match &self.cur {
            Some(Cur {
                step,
                go: Some((at, _, travel)),
                ..
            }) if to(&step.spot) => motion::ease_in_out(((now - at) / travel) as f32),
            _ if pending.iter().any(to) => 0.0,
            _ => 1.0,
        };
        let line = dragged(|s| *s == Spot::AlertTo);
        let painted = dragged(|s| matches!(s, Spot::PaintTo(_)));
        if painted >= 1.0 {
            self.paint.clear();
        }
        let going = |spot| {
            self.cur
                .as_ref()
                .is_some_and(|c| c.step.spot == spot && c.go.is_some() && !c.there)
        };
        let s = Stage {
            now,
            target: self.cur.as_ref().filter(|c| c.go.is_none()).map(|c| c.step.spot),
            hidden: self.todo().filter(|s| s.act == Act::Add).map(|s| s.spot).collect(),
            pending,
            was: self.was.clone(),
            popped: self.popped.clone(),
            erased: self.erased.clone(),
            scenes: self.scenes.clone(),
            at: self.at,
            paint: self.paint.clone(),
            painted,
            fades: self.fades.clone(),
            alert: self.alert.map(|a| (a, line)),
            cut: self.cut.map(|(c, t)| (c, t, going(Spot::ReplayCut))),
        };
        ctx.data_mut(|d| {
            d.insert_temp(stage_id(), Some(Arc::new(s)));
            d.insert_temp(marks_id(), Marks::new());
        });
    }

    /// After the frame's widgets: moves on and paints the cursor over them.
    /// `from` is where the chart's own cursor was, if it just worked; `hold`:
    /// it's in the middle of a drawing, so this one waits.
    pub fn end(&mut self, ctx: &Context, t: &Theme, from: Option<Pos2>, hold: bool) {
        if !self.active() {
            return;
        }
        let now = ctx.input(|i| i.time);
        let marks: Marks = ctx.data(|d| d.get_temp(marks_id())).unwrap_or_default();
        if hold && let Some(c) = self.cur.as_mut().filter(|c| c.go.is_none()) {
            c.since = now;
        } else {
            self.advance(now, &marks, from, ctx.content_rect());
        }
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("agent-cursor")));
        // What it pressed stays lit for a moment.
        let ink = self.tag.agent.accent(t);
        for (spot, at, _) in &self.popped {
            let Some(r) = marks.get(spot) else { continue };
            let left = 1.0 - ((now - at) / LIT).clamp(0.0, 1.0) as f32;
            let grown = r.expand(1.0 + 3.0 * (1.0 - left));
            p.rect_stroke(
                grown,
                CornerRadius::same(8),
                Stroke::new(1.5, motion::with_alpha(ink, 0.8 * left)),
                egui::StrokeKind::Outside,
            );
        }
        // Where it's headed or rests, and all that's written there.
        let place = self.on.and_then(|s| {
            let r = *marks.get(&s)?;
            // The countdown is under the price.
            let all = match s {
                Spot::Setting(_, Place::Price) => r.with_max_y(r.bottom() + 16.0),
                _ => r,
            };
            (r.height() >= 14.0).then_some((all, tip(s, r)))
        });
        self.paint(&p, t, now, place);
        ctx.request_repaint();
    }

    fn advance(&mut self, now: f64, marks: &Marks, from: Option<Pos2>, screen: Rect) {
        let pace = self.pace.max(1.0);
        let (mut then, mut done) = (None, false);
        if let Some(c) = &mut self.cur {
            let find = |s: Spot| marks.get(&s).map(|r| (s, tip(s, *r)));
            let mut target = find(c.step.spot);
            if target.is_none() && (c.go.is_some() || now - c.since > 0.03) {
                target = c.step.or.and_then(find);
            }
            if let Some((s, _)) = target {
                self.on = Some(s);
            }
            let target = target.map(|(_, at)| at);
            match (c.go, target) {
                (None, Some(to)) => {
                    let start = self.at.or(from).unwrap_or(to + vec2(-90.0, 60.0));
                    let entering = self.at.is_none();
                    if entering {
                        self.shown = now;
                    }
                    c.go = Some((now, start, c.step.travel(entering) / pace));
                    self.at = Some(start);
                }
                // It isn't on screen: on to its effect.
                (None, None) if now - c.since > c.step.patience => {
                    c.fired = true;
                    then = c.step.then;
                    done = true;
                }
                (None, None) => {}
                (Some((since, start, travel)), target) => {
                    let e = now - since;
                    if let Some(to) = target {
                        let u = motion::ease_in_out((e / travel) as f32);
                        self.at = Some(start.lerp(to, u));
                    }
                    if e >= travel && !c.there {
                        c.there = true;
                        if c.step.act != Act::Drag {
                            self.press = self.at.map(|at| (now, at));
                            self.popped.push((c.step.spot, now, c.step.act == Act::Add));
                        }
                        if c.step.lead && c.step.act == Act::Press {
                            self.pressed.push(c.step.spot);
                        }
                        if c.step.act == Act::Erase {
                            self.erased.push((c.step.spot, now));
                        }
                    }
                    let (fire, next) = c.step.after();
                    if e >= travel + fire / pace && !c.fired {
                        c.fired = true;
                        then = c.step.then;
                    }
                    // Holding on to a panel's edge takes as long as it moves.
                    let next = if c.step.act == Act::Hold { next } else { next / pace };
                    done = e >= travel + next;
                }
            }
        }
        if then.is_some() {
            self.fire(then, now);
        }
        if done {
            self.cur = None;
        }
        if self.cur.is_none() {
            self.cur = self.queue.pop_front().map(|(step, tag)| {
                self.tag = tag;
                Cur {
                    step,
                    since: now,
                    go: None,
                    there: false,
                    fired: false,
                }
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

    fn paint(&mut self, p: &egui::Painter, t: &Theme, now: f64, place: Option<(Rect, Pos2)>) {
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
        let dot = super::dot::Dot {
            tag: &self.tag,
            at,
            trail: &self.trail,
            alpha,
            pressed: self.press,
            now,
            rest: place.map_or(at, |(_, rest)| rest),
            place: place.map(|(r, _)| r),
            bounds: p.ctx().content_rect(),
        };
        super::dot::paint(p, t, dot);
    }
}

/// Where the dot rests for a place, never on what's written there: before
/// a row of the legend or the price's tag, as a bullet, and on the lower
/// edge of a button or a row (near the left of a wide one, where its name
/// is). Something small (a drawing's point) or tall (a panel's edge) it's
/// right on.
fn tip(spot: Spot, r: Rect) -> Pos2 {
    if matches!(
        spot,
        Spot::Study(..) | Spot::Setting(_, Place::Legend | Place::Volume | Place::Price)
    ) {
        return egui::pos2(r.left() - 7.0, r.center().y);
    }
    let x = r.center().x.min(r.left() + 90.0);
    let y = if (14.0..=48.0).contains(&r.height()) {
        r.bottom()
    } else {
        r.center().y
    };
    egui::pos2(x, y)
}

/// A soft accent wash over a piece that's coming in.
pub fn wash(ui: &Ui, t: &Theme, rect: Rect, alpha: f32) {
    if alpha > 0.0 && alpha < 1.0 {
        let c: Color32 = motion::with_alpha(t.accent, 0.16 * (1.0 - alpha));
        ui.painter().rect_filled(rect, 4, c);
    }
}

/// A tool call waiting for the cursor to press what it's about to change,
/// or for the calls before it.
pub struct LeadCall {
    pub(super) chat: u64,
    request: String,
    id: Value,
    name: String,
    args: Value,
    /// When the cursor set off, and the frames drawn by then.
    started: Option<(Instant, u64)>,
}

/// The panel's setup before a tool call, to tell what it changed.
#[derive(Default)]
pub(crate) struct Before {
    screen: Option<(ScreenSetup, String)>,
    lab: Option<(u8, Vec<ParamRow>)>,
    /// The market overview was open.
    overview: bool,
    /// The theme, and every chart on screen's look.
    look: Option<(&'static str, Looks)>,
    /// Those charts' bars, when the call may change their type.
    bars: Vec<(u64, Arc<Vec<Bar>>)>,
}

/// The most things the cursor takes away one by one.
const ERASES: usize = 8;

impl App {
    pub(crate) fn agent_before(&mut self, tool: &str, a: &Value) -> Before {
        let mut b = Before::default();
        let (tool, action) = alias(tool, a);
        match tool {
            _ if !self.agent_anim => {}
            "appearance" | "templates" | "undo" | "settings" | "chart_view" => {
                b.look = Some(self.looks_now());
                if matches!(tool, "templates" | "undo") || action == "charttype" {
                    let others = self.slots.iter().flatten().map(|s| &s.chart);
                    let charts = std::iter::once(&self.chart).chain(others);
                    b.bars = charts.map(|c| (c.id, Arc::new(c.bars.clone()))).collect();
                }
            }
            "screener" => b.screen = Some((self.screener.setup.clone(), self.universe_name())),
            "strategy_lab" => b.lab = Some((self.lab_mode(), self.lab_rows())),
            "market_overview" => b.overview = self.overview_open(),
            _ => {}
        }
        b
    }

    /// The theme, and how the charts on screen look.
    fn looks_now(&self) -> (&'static str, Looks) {
        let others = self.slots.iter().flatten().map(|s| &s.chart);
        let charts = std::iter::once(&self.chart).chain(others);
        let looks = charts.map(|c| (c.id, Arc::new(c.style.clone()))).collect();
        (self.theme_now().name, looks)
    }

    /// Where the cursor goes before a tool call runs: what the user would
    /// press for it. Nothing when it changes nothing they'd see change, or
    /// is wrong.
    pub(super) fn agent_leads(&mut self, tool: &str, a: &Value) -> Vec<Step> {
        let (tool, action) = alias(tool, a);
        let has = |k: &str| a.get(k).is_some_and(|v| !v.is_null());
        let on = self.tab_about(tool);
        let tab = |t: Tab| -> Vec<Step> {
            (on != Some(t) && self.on_desk(Piece::Tab(t)))
                .then(|| Step::press(Spot::PanelTab(t)))
                .into_iter()
                .collect()
        };
        let chart = self.chart.id;
        let one = |s: Spot| vec![Step::press(s)];
        match tool {
            "screener" if action == "run" && on != Some(Tab::Screener) => tab(Tab::Screener),
            "screener" if matches!(action.as_str(), "set" | "run") && on == Some(Tab::Screener) => {
                let hidden = &self.screener.setup.hidden;
                match self.screen_hidden(a) {
                    Ok(Some(h)) if !same(&h, hidden) => one(Spot::ScreenHidden),
                    _ => Vec::new(),
                }
            }
            "strategy_lab" if action == "run" => tab(Tab::Lab),
            "strategy_report" if !self.writing_script() && self.strategy_for(a).is_some() => tab(Tab::Report),
            "strategy_settings" if on == Some(Tab::Report) && (has("set") || has("reset")) => one(Spot::ReportSettings),
            "strategy_settings" if on == Some(Tab::Report) && has("range") => one(Spot::ReportDates),
            "open_in_editor" => tab(Tab::Editor),
            "editor" if action == "open" => tab(Tab::Editor),
            "custom_index" if action == "open" => match self.index_named(st(a, "name")) {
                _ if on != Some(Tab::Indices) => tab(Tab::Indices),
                Some(d) if self.indices.open.as_ref() != Some(&d.ticker) || self.indices.compare => {
                    one(Spot::index(&d.ticker))
                }
                _ => Vec::new(),
            },
            "market_overview" if action == "close" && self.overview_open() => one(Spot::Bar("overview")),
            "market_overview" if matches!(action.as_str(), "open" | "show" | "set") => self.overview_steps(a),
            "order_flow" if action == "open" && self.layout.widget != Some(Widget::Dom) => one(Spot::Rail(Widget::Dom)),
            "open_symbol" => {
                let q = st(a, "symbol").to_uppercase();
                let s = &self.chart.symbol;
                if q.is_empty() || s.id.to_uppercase() == q || s.ticker().to_uppercase() == q {
                    return Vec::new();
                }
                one(Spot::Bar("ticker"))
            }
            "set_timeframe" => match Timeframe::parse(st(a, "timeframe")) {
                Some(tf) if tf != self.chart.tf => vec![Step::press(Spot::Interval(tf)).or(Spot::Bar("interval"))],
                _ => Vec::new(),
            },
            "open_panel" => self.agent_leads_panel(a),
            // The sun or moon, when it goes from light to dark or back.
            "appearance" if action == "theme" => match self.theme_named(st(a, "name")) {
                Ok(n) if crate::theme::Theme::by_name(n).dark != self.theme_now().dark => one(Spot::Theme),
                _ => Vec::new(),
            },
            "replay" => self.agent_leads_replay(&action, a),
            "settings" if action == "set" => self.agent_leads_settings(a),
            "workspaces" => self.agent_leads_workspaces(&action, a),
            "layouts" if !matches!(action.as_str(), "" | "list") => one(Spot::Bar("layout")),
            "chart_view" => self.agent_leads_view(&action, a),
            "snapshot" if !matches!(norm(st(a, "to")).as_str(), "" | "agent" | "me") => one(Spot::Bar("snapshot")),
            "templates" if action == "apply" && norm(st(a, "kind")).starts_with("indicator") => {
                one(Spot::Bar("templates"))
            }
            "alerts" if action == "create" => {
                let Ok(alert) = self.alert_from(a) else {
                    return Vec::new();
                };
                if let Some(id) = num(a, "drawing") {
                    return one(Spot::Drawing(chart, id as u64));
                }
                let opentern_engine::alerts::Condition::Price { value: price, .. } = alert.condition else {
                    return Vec::new();
                };
                if alert.symbol != self.chart.symbol.id {
                    return Vec::new();
                }
                self.cursor.draw_alert(chart, price);
                vec![Step::press(Spot::AlertFrom), Step::new(Spot::AlertTo, Act::Drag)]
            }
            "paper_trading" if on == Some(Tab::Paper) && action == "order" => one(Spot::PaperOrder),
            "remove_from_chart" => self
                .find_study(st(a, "name"))
                .map(|uid| Step::erase(Spot::Study(chart, uid)))
                .into_iter()
                .collect(),
            // Its name in the legend, as a click there opens its settings.
            "indicator" if matches!(action.as_str(), "set" | "style" | "visibility" | "defaults") => self
                .find_study(st(a, "name"))
                .map(|uid| Step::press(Spot::Study(chart, uid)))
                .into_iter()
                .collect(),
            "drawings" if matches!(action.as_str(), "remove" | "clear") => {
                let ids: Vec<u64> = match a.get("ids").and_then(Value::as_array) {
                    Some(v) if action == "remove" => v.iter().filter_map(Value::as_u64).collect(),
                    _ if action == "clear" => self.chart.drawings.iter().map(|d| d.id).collect(),
                    _ => Vec::new(),
                };
                let going = self.drawings_in_view(&ids).into_iter().take(ERASES);
                going.map(|id| Step::erase(Spot::Drawing(chart, id))).collect()
            }
            // Its row in the legend, where the user's own eye button is.
            "indicator" if matches!(action.as_str(), "show" | "hide") => {
                let named = ["name", "title", "study", "id", "file"].map(|k| st(a, k));
                let uid = named
                    .into_iter()
                    .find(|v| !v.is_empty())
                    .and_then(|n| self.find_study(n));
                let on = action == "show";
                match self.chart.studies.iter().find(|s| Some(s.uid) == uid) {
                    Some(s) if s.visible && !on => vec![Step::erase(Spot::Study(chart, s.uid))],
                    Some(s) if !s.visible && on => one(Spot::Study(chart, s.uid)),
                    _ => Vec::new(),
                }
            }
            "watchlist" if action == "remove" => {
                let Some(k) = self.list_index(st(a, "name")).filter(|k| self.agent_sees_list(*k)) else {
                    return Vec::new();
                };
                let gone = self.watch_matches(k, a).into_iter().take(ERASES);
                gone.map(|id| Step::erase(Spot::watch(&id))).collect()
            }
            _ => Vec::new(),
        }
    }

    /// A workspace's pill, or "+" for a new one; only when it changes
    /// something.
    fn agent_leads_workspaces(&self, action: &str, a: &Value) -> Vec<Step> {
        let n = self.ws.list.len();
        let pick = num(a, "number")
            .map(|v| v.round() as usize)
            .filter(|v| (1..=n).contains(v))
            .map(|v| v - 1);
        let here = self.ws.current;
        let pill = |i: usize| vec![Step::press(Spot::Workspace(i))];
        match action {
            "switch" => pick.filter(|i| *i != here).map(pill).unwrap_or_default(),
            "new" | "reopen" => vec![Step::press(Spot::Bar("new_workspace"))],
            "close" if n > 1 => pill(pick.unwrap_or(here)),
            "rename" | "duplicate" => pill(pick.unwrap_or(here)),
            "move" => pick.map(pill).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// The top bar's or the drawing toolbar's button for a chart_view
    /// call; only when it changes something. `action` is `norm`ed.
    fn agent_leads_view(&self, action: &str, a: &Value) -> Vec<Step> {
        let flag = |k: &str| a.get(k).and_then(Value::as_bool);
        let one = |b: &'static str| vec![Step::press(Spot::Bar(b))];
        let l = &self.layout;
        match action {
            "charttype" => {
                let want = norm(st(a, "type"));
                let k = crate::chart::style::SeriesKind::ALL
                    .into_iter()
                    .find(|k| norm(k.name()) == want || norm(&format!("{k:?}")) == want);
                match k {
                    Some(k) if k != self.chart.style.kind => one("bars"),
                    _ => Vec::new(),
                }
            }
            "layout" => match num(a, "charts") {
                Some(c) if c.round() as usize != self.chart_count() => one("grid"),
                _ => Vec::new(),
            },
            // (Sync and how new charts start change nothing on screen.)
            "maximize" | "resetsizes" if self.chart_count() > 1 => one("grid"),
            "compare" | "removecompare" => one("compare"),
            "indicatortemplate" => one("templates"),
            "magnet" if flag("on") != Some(l.magnet) => one("magnet"),
            "drawingsvisible" if flag("on").is_some_and(|on| on == l.hide_drawings) => one("hide_drawings"),
            "lockdrawings" if flag("on").unwrap_or(!l.lock_drawings) != l.lock_drawings => one("lock_drawings"),
            _ => Vec::new(),
        }
    }

    /// The tab a call is about, if it's in sight (a desk of one's own can
    /// have several); else the one that was opened last.
    fn tab_about(&self, tool: &str) -> Option<Tab> {
        let about = match tool {
            "screener" => Tab::Screener,
            "strategy_lab" => Tab::Lab,
            "strategy_report" | "strategy_settings" => Tab::Report,
            "custom_index" => Tab::Indices,
            "paper_trading" => Tab::Paper,
            "open_in_editor" | "editor" => Tab::Editor,
            "seasonality" => Tab::Seasonality,
            _ => return self.layout.tab,
        };
        Some(about).filter(|t| self.tab_shows(*t)).or(self.layout.tab)
    }

    /// The bottom panel's tab or edge, and the side panel's edge.
    fn agent_leads_panel(&mut self, a: &Value) -> Vec<Step> {
        let Ok(p) = self.panel_plan(a) else { return Vec::new() };
        let mut steps = Vec::new();
        let on = self.layout.tab;
        if p.bottom {
            if p.tab != on {
                let t = p.tab.or(on).unwrap_or(self.last_tab);
                steps.push(Step::press(Spot::PanelTab(t)));
            } else if on.is_some() {
                steps.extend(match p.size {
                    Some(PanelSize::Max) if !self.panel_whole() => {
                        Some(Step::press(Spot::PanelTab(on.unwrap_or(self.last_tab))))
                    }
                    Some(PanelSize::Share(_)) => Some(Step::new(Spot::PanelEdge, Act::Hold)),
                    _ => None,
                });
            }
        }
        if steps.is_empty()
            && let Some(x) = p.widget.filter(|x| *x != self.layout.widget)
        {
            steps.extend(x.or(self.layout.widget).map(|w| Step::press(Spot::Rail(w))));
        }
        // One call, one click: the side panel moves along with the rest.
        if steps.is_empty() && p.side.is_some() && self.layout.widget.is_some() {
            steps.push(Step::new(Spot::SideEdge, Act::Hold));
        }
        // A panel this desk doesn't have opens over it: no button to press.
        let here = steps.iter().all(|s| match s.spot {
            Spot::PanelTab(t) => self.on_desk(Piece::Tab(t)),
            Spot::Rail(w) => self.on_desk(Piece::Widget(w)),
            _ => true,
        });
        if here { steps } else { Vec::new() }
    }

    /// The bar a replay starts from (the chart scrolls there first), or the
    /// button of the replay's bar.
    fn agent_leads_replay(&mut self, action: &str, a: &Value) -> Vec<Step> {
        if action == "start" {
            let Some(t) = a.get("time").and_then(super::control::parse_time) else {
                return Vec::new();
            };
            // The tool loads the bars first; then this is asked again.
            if a.get("_waited").is_none() && self.needs_history(t) {
                return Vec::new();
            }
            let bars = &self.chart.bars;
            let i = bars.partition_point(|b| b.time <= t).saturating_sub(1);
            if i + 1 >= bars.len() {
                return Vec::new();
            }
            let time = bars[i].time;
            let (i, span, right) = (i as f64, self.visible_bars(), self.chart.view.right);
            if i < right - span * 0.95 || i > right - span * 0.05 {
                self.chart.agent.slide(right, i + span * 0.35);
            }
            self.cursor.cut = Some((self.chart.id, time));
            return vec![Step::press(Spot::ReplayCut)];
        }
        let Some(r) = self.chart.replay.as_ref().filter(|r| !r.selecting) else {
            return Vec::new();
        };
        let speed = crate::chart::replay::speed_named(st(a, "speed"));
        let button = match action {
            "play" if !r.playing => "play",
            "play" if speed.is_some_and(|s| s != r.speed) => "speed",
            "pause" if r.playing => "play",
            "step" => "step",
            "stop" => "close",
            _ => return Vec::new(),
        };
        vec![Step::press(Spot::Replay(button))]
    }

    /// Whether the watchlist on screen is list `k`.
    pub(crate) fn agent_sees_list(&self, k: usize) -> bool {
        self.widget_shows(Widget::Watchlist) && self.flag_view.is_none() && self.active_list == k
    }

    /// Runs a tool call, or has it wait for the cursor (or for the calls
    /// before it): then `None`, and `poll_leads` runs and answers it.
    pub(crate) fn claude_tool(&mut self, chat: u64, request: &str, id: &Value, name: &str, a: &Value) -> Option<Value> {
        if a.get("_live").is_none() && !self.live_for(name, a) {
            self.claude.waiting.push(super::control::Waiting {
                chat,
                request: request.to_string(),
                id: id.clone(),
                wait: super::control::Wait::Live {
                    name: name.to_string(),
                    args: a.clone(),
                },
                since: Instant::now(),
            });
            self.egui_ctx.request_repaint_after(Duration::from_millis(100));
            return None;
        }
        let free = self.claude.leads.is_empty() && !self.stepping();
        let steps = if free && self.agent_anim {
            self.agent_leads(name, a)
        } else {
            Vec::new()
        };
        if free && steps.is_empty() {
            return self.tool_now(chat, request, id, name, a);
        }
        let started = (!steps.is_empty()).then(|| self.agent_sets_off(chat, steps));
        self.cursor.pressed.clear();
        self.claude.leads.push_back(LeadCall {
            chat,
            request: request.to_string(),
            id: id.clone(),
            name: name.to_string(),
            args: a.clone(),
            started,
        });
        self.egui_ctx.request_repaint();
        None
    }

    fn agent_sets_off(&mut self, chat: u64, steps: Vec<Step>) -> (Instant, u64) {
        let tag = self.claude.tag(chat);
        self.cursor.lead(&tag, steps);
        (Instant::now(), self.cursor.frames)
    }

    /// Runs the calls whose press has come. Every logic pass.
    pub(crate) fn poll_leads(&mut self) {
        while let Some(l) =
            (self.claude.leads.front()).filter(|l| !self.stepping() && self.chat_window(l.chat) == self.desks.who)
        {
            match l.started {
                Some((at, frames)) => {
                    // A hidden window draws no frames, so no cursor either.
                    let hidden = self.cursor.frames == frames && at.elapsed() > Duration::from_millis(300);
                    // Several presses for one call: each does its part.
                    let pressed = std::mem::take(&mut self.cursor.pressed);
                    let overview = l.name == "market_overview" && norm(st(&l.args, "action")) != "close";
                    if overview || l.name == "settings" {
                        let args = l.args.clone();
                        if !pressed.is_empty() {
                            let (chat, request, id, name) = (l.chat, l.request.clone(), l.id.clone(), l.name.clone());
                            self.undo_before(chat, &request, &id, &name, &args);
                        }
                        for spot in pressed {
                            if overview {
                                self.overview_pressed(spot, &args);
                            } else {
                                self.settings_pressed(spot, &args);
                            }
                        }
                    }
                    if self.cursor.leading() {
                        if !hidden && at.elapsed() < LEAD_MOST {
                            self.egui_ctx.request_repaint();
                            return;
                        }
                        self.cursor.unlead();
                    }
                }
                None => {
                    let (chat, name, args) = (l.chat, l.name.clone(), l.args.clone());
                    let steps = if self.agent_anim {
                        self.agent_leads(&name, &args)
                    } else {
                        Vec::new()
                    };
                    if !steps.is_empty() {
                        let started = self.agent_sets_off(chat, steps);
                        if let Some(l) = self.claude.leads.front_mut() {
                            l.started = Some(started);
                        }
                        continue;
                    }
                }
            }
            let Some(l) = self.claude.leads.pop_front() else { return };
            if let Some(r) = self.tool_now(l.chat, &l.request, &l.id, &l.name, &l.args) {
                self.tool_answer(l.chat, &l.request, &l.id, r);
            }
        }
        if !self.claude.leads.is_empty() {
            self.egui_ctx.request_repaint();
        }
    }

    fn tool_now(&mut self, chat: u64, request: &str, id: &Value, name: &str, a: &Value) -> Option<Value> {
        let left = self.chat_left(chat);
        if left.is_some() && crate::desk::acts_here(name, a) {
            self.chat_was_here(chat);
            return Some(crate::desk::not_there(left.as_ref()));
        }
        let before = self.agent_before(name, a);
        let tab = self.layout.tab;
        if name != "undo" {
            self.undo_before(chat, request, id, name, a);
        }
        let answer = self.run_tool(chat, request, id, name, a);
        let answer = answer.map(|r| crate::desk::said_there(r, left.as_ref()));
        self.chat_was_here(chat);
        if answer.is_some() {
            self.undo_after(chat, request, id);
        }
        let failed = answer.as_ref().is_some_and(|r| r["isError"].as_bool().unwrap_or(false));
        self.cursor.acted(self.egui_ctx.input(|i| i.time));
        if !failed && self.agent_anim {
            self.agent_plays(chat, name, a, before, tab);
        }
        answer
    }

    /// Plays back the rest of what a tool call just did: the settings it
    /// changed (only those), Run, and what came in. `tab`: the one that was
    /// open before.
    fn agent_plays(&mut self, chat: u64, tool: &str, a: &Value, before: Before, tab: Option<Tab>) {
        let (tool, action) = alias(tool, a);
        let has = |k: &str| a.get(k).is_some_and(|v| !v.is_null());
        let on = self.tab_about(tool);
        let opened = on.is_some() && self.layout.tab != tab;
        let mut steps: Vec<Step> = Vec::new();
        match tool {
            "screener" if matches!(action.as_str(), "set" | "run") && on == Some(Tab::Screener) => {
                if let Some((was, universe)) = before.screen {
                    let now = &self.screener.setup;
                    if now.universe != was.universe {
                        steps.push(Step::press(Spot::ScreenUniverse));
                        self.cursor.was(Spot::ScreenUniverse, universe);
                    }
                    if now.tf != was.tf {
                        steps.push(Step::press(Spot::ScreenInterval));
                        self.cursor.was(Spot::ScreenInterval, was.tf);
                    }
                    let filled = |c: &crate::screener::ScriptCol| c.script != crate::screener::ScreenScript::None;
                    let new = now.scripts.iter().enumerate();
                    let new = new.filter(|(_, c)| filled(c) && !was.scripts.contains(c));
                    steps.extend(new.map(|(k, _)| Step::add(Spot::ScreenScript(k))));
                    let new = now.filters.iter().enumerate();
                    let new = new.filter(|(_, f)| !was.filters.contains(f));
                    steps.extend(new.map(|(k, _)| Step::add(Spot::ScreenFilter(k))));
                }
                if action == "run" {
                    steps.push(Step::press(Spot::ScreenRun).then(Scene::Screener));
                }
            }
            "strategy_lab" if matches!(action.as_str(), "set" | "run") && on == Some(Tab::Lab) => {
                if let Some((mode, rows)) = before.lab {
                    let now = self.lab_mode();
                    if now != mode {
                        steps.push(Step::press(Spot::LabMode(now)));
                        self.cursor.was(Spot::LabMode(now), mode.to_string());
                    }
                    // Only the inputs it switched, and the ranges it changed.
                    for (k, r) in self.lab_rows().iter().enumerate() {
                        let Some(old) = rows.iter().find(|o| o.id == r.id) else {
                            continue;
                        };
                        if old.on != r.on {
                            steps.push(Step::press(Spot::LabInput(k)));
                            self.cursor.was(Spot::LabInput(k), String::new());
                        }
                        if r.on && old.range != r.range {
                            steps.push(Step::add(Spot::LabRange(k)));
                        }
                    }
                }
                if action == "run" {
                    steps.push(Step::press(Spot::LabRun));
                }
            }
            "appearance" | "templates" | "undo" | "settings" | "chart_view" if before.look.is_some() => {
                let (theme, mut was) = before.look.unwrap_or_default();
                let (now, looks) = self.looks_now();
                // A new theme fades in over the whole window instead.
                let still = theme != now || self.overview_open();
                // New colours are brushed on; another type of bars melts
                // in. Anything else just changes, where it shows.
                was.retain(|(id, s)| {
                    let Some((_, n)) = looks.iter().find(|(c, _)| c == id) else {
                        return false;
                    };
                    let same_bars = n.transform_key() == s.transform_key();
                    if !still && same_bars && tool != "settings" && n.colors() != s.colors() {
                        return true;
                    }
                    let old = before.bars.iter().find(|(c, _)| c == id).map(|(_, b)| b.clone());
                    if !still && self.melts(*id, s, n, same_bars, old.as_deref()) {
                        let was = Was {
                            style: s.clone(),
                            bars: old.filter(|_| !same_bars),
                        };
                        let now = self.egui_ctx.input(|i| i.time);
                        self.cursor.melt(*id, was, now);
                    }
                    false
                });
                if !was.is_empty() {
                    let here = was.iter().find(|w| w.0 == self.chart.id).unwrap_or(&was[0]).0;
                    steps = self.cursor.repaint(here, was);
                }
            }
            "strategy_report" if opened => self.cursor.reveal(Scene::Report),
            "custom_index" if matches!(action.as_str(), "open" | "show") && on == Some(Tab::Indices) => {
                self.cursor.reveal(Scene::Index);
            }
            "custom_index" if matches!(action.as_str(), "edit" | "rebalance") => {
                return self.agent_shows_index(chat, false);
            }
            "market_overview" if action == "open" && self.overview.chart.is_none() && !before.overview => {
                self.cursor.reveal(Scene::Overview);
            }
            "seasonality" if on == Some(Tab::Seasonality) && (has("from_year") || has("to_year")) => {
                self.cursor.reveal(Scene::Seasonality);
            }
            "open_panel" if opened => {
                let scene = match on {
                    Some(Tab::Screener) => Some(Scene::Screener),
                    Some(Tab::Seasonality) => Some(Scene::Seasonality),
                    Some(Tab::Indices) => Some(Scene::Index),
                    Some(Tab::Report) => Some(Scene::Report),
                    Some(Tab::Lab) => Some(Scene::Lab),
                    _ => None,
                };
                if let Some(s) = scene {
                    self.cursor.reveal(s);
                }
            }
            _ => {}
        }
        self.agent_steps(chat, steps);
    }

    /// Whether chart `id`'s bars look different in `new` and can be shown
    /// going there from `old`: the same bars, or Heikin Ashi's of them
    /// (bricks and lines have other bars altogether).
    fn melts(&self, id: u64, old: &ChartStyle, new: &ChartStyle, same_bars: bool, was: Option<&Vec<Bar>>) -> bool {
        use crate::chart::style::SeriesKind;
        let shape = |s: &ChartStyle| {
            (
                (s.kind, s.line_width, s.baseline_level),
                (s.show_body, s.show_borders, s.show_wick, s.color_on_prev_close),
            )
        };
        if shape(old) == shape(new) || [old.kind, new.kind].contains(&SeriesKind::Footprint) {
            return false;
        }
        if same_bars {
            return true;
        }
        let one_each = |s: &ChartStyle| matches!(s.transform_key().as_str(), "" | "ha");
        let others = self.slots.iter().flatten().map(|s| &s.chart);
        let chart = std::iter::once(&self.chart).chain(others).find(|c| c.id == id);
        one_each(old) && one_each(new) && chart.is_some_and(|c| was.is_some_and(|w| w.len() == c.bars.len()))
    }

    /// The Indices tab with the index the agent made, changed or opened.
    pub(crate) fn agent_shows_index(&mut self, chat: u64, made: bool) {
        if !self.agent_anim || self.layout.tab != Some(Tab::Indices) {
            return;
        }
        let mut steps = Vec::new();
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

    pub(crate) fn agent_steps(&mut self, chat: u64, steps: Vec<Step>) {
        if !steps.is_empty() {
            let tag = self.claude.tag(chat);
            self.cursor.play(&tag, steps);
        }
        if self.cursor.active() {
            self.egui_ctx.request_repaint();
        }
    }
}

/// A call as the cursor plays it: applying a screener template is a run of
/// the screener.
fn alias<'a>(tool: &'a str, a: &Value) -> (&'a str, String) {
    let action = norm(st(a, "action"));
    if tool == "templates" && action == "apply" && norm(st(a, "kind")).starts_with("screen") {
        return ("screener", "run".into());
    }
    (tool, action)
}

/// The same columns, in any order.
fn same(a: &[crate::screener::Field], b: &[crate::screener::Field]) -> bool {
    a.len() == b.len() && a.iter().all(|f| b.contains(f))
}

#[cfg(test)]
mod tests {
    use super::super::Agent;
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
        c.play(&Tag::default(), [Step::add(a), Step::press(b).then(Scene::Screener)]);
        let m = marks(&[a, b]);
        let now = run(&mut c, &m, 0.0, 0.5);
        assert_eq!(c.popped[0].0, a);
        assert_eq!(c.scenes, [(Scene::Screener, None)], "not before Run is pressed");
        run(&mut c, &m, now, 0.8);
        assert!(c.scenes[0].1.is_some());
        assert!(c.cur.is_none() && c.queue.is_empty());
    }

    /// Two chats at work: each step has its own chat's name.
    #[test]
    fn each_step_has_its_own_name() {
        let mut c = Cursor::default();
        let (a, b) = (Spot::ScreenFilter(0), Spot::ScreenRun);
        let opus = Tag::new(Agent::Claude, "", "claude-opus-5-6");
        let terra = Tag::new(Agent::Codex, "", "gpt-6.1-terra");
        c.play(&opus, [Step::press(a)]);
        c.play(&terra, [Step::press(b)]);
        let m = marks(&[a, b]);
        let now = run(&mut c, &m, 0.0, 0.2);
        assert_eq!(c.tag, opus, "still on the first one's");
        run(&mut c, &m, now, 1.0);
        assert_eq!(c.tag, terra);
    }

    #[test]
    fn a_place_off_screen_is_passed_over() {
        let mut c = Cursor::default();
        c.play(
            &Tag::default(),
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
        c.play(&Tag::default(), spots.iter().map(|s| Step::add(*s)));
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
        filters_at(1)
    }

    fn filters_at(v: i32) -> Value {
        json!({"action": "set", "filters": [
            {"field": "rsi", "op": "above", "value": v}, {"field": "change", "op": "above", "value": -90 - v}]})
    }

    /// Starts a call that waits for the cursor.
    fn leads(d: &mut Driver, name: &str, args: Value) {
        let r = d.app.claude_tool(1, "r", &json!(1), name, &args);
        assert!(r.is_none(), "{name} didn't wait: {r:?}");
        assert!(d.app.cursor.leading(), "{name}");
    }

    /// Frames until `f`, and the seconds that took.
    #[track_caller]
    fn until(d: &mut Driver, f: impl Fn(&App) -> bool) -> f64 {
        for k in 0..240 {
            if f(&d.app) {
                return k as f64 / 60.0;
            }
            d.frame(vec![]);
        }
        panic!("never happened");
    }

    /// The cursor says which model is at work, in its agent's colours
    /// whatever that name is.
    #[test]
    fn the_cursor_carries_its_models_name() {
        use super::super::Agent;
        let mut d = Driver::new("cursor-model");
        d.wait(|a| a.chart.bars.len() > 80);
        call(&mut d, "open_panel", json!({"tab": "screener"}));
        for (k, (agent, model, want)) in [
            (Agent::Claude, "claude-opus-5-6", "Opus"),
            (Agent::Codex, "gpt-6.1-terra", "Terra"),
            (Agent::Antigravity, "claude-sonnet-5", "Sonnet"),
            (Agent::OpenCode, "ollama/qwen3-coder:30b", "Qwen"),
            // It hasn't said yet.
            (Agent::OpenCode, "", "OpenCode"),
        ]
        .into_iter()
        .enumerate()
        {
            frames(&mut d, 4.0);
            assert!(!d.app.cursor.active());
            d.app.claude.set_chat(70 + k as u64, agent, model);
            let _ = d
                .app
                .claude_tool(70 + k as u64, "r", &json!(1), "screener", &filters_at(k as i32 + 1));
            until(&mut d, |a| a.cursor.at.is_some() && a.cursor.cur.is_some());
            frames(&mut d, 0.4);
            let t = d.app.theme_now();
            let shapes = d.shapes();
            let name = shapes
                .iter()
                .rev()
                .find_map(|s| match s {
                    egui::Shape::Text(x) if x.galley.text() == want => Some(x.visual_bounding_rect().center()),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no {want} on screen"));
            let pill = shapes.iter().rev().find_map(|s| match s {
                egui::Shape::Rect(r) if r.fill.a() > 0 && r.rect.contains(name) => Some(r.fill),
                _ => None,
            });
            assert_eq!(pill, Some(agent.accent(&t)), "{want} in {agent:?}'s colour");
        }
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
        assert!(d.app.cursor.at.is_some(), "on its way");
        assert!(d.text_rect("Claude").is_some(), "its name beside it");
        frames(&mut d, 0.45);
        assert!(seen(&d, 0) && !seen(&d, 1), "one after the other");
        frames(&mut d, 4.0);
        assert!(!d.app.cursor.active() && stage(&d.ctx).is_none());

        // Running it on another list: the rows come in after Run is pressed.
        let mut few = d.app.watchlists[0].clone();
        (few.id, few.name) = (77, "Few".into());
        d.app.watchlists.push(few);
        call(&mut d, "screener", json!({"action": "run", "universe": "Few"}));
        frames(&mut d, 5.0);
        assert!(!d.app.cursor.playing());

        // The same filters again: nothing changes, so nothing plays.
        call(&mut d, "screener", filters());
        assert!(!d.app.cursor.playing());

        // A press of the mouse shows everything at once.
        call(&mut d, "screener", filters_at(2));
        d.frame(vec![]);
        assert!(d.app.cursor.playing());
        d.click(egui::pos2(500.0, 300.0));
        assert!(!d.app.cursor.active() && stage(&d.ctx).is_none());

        // Turned off: nothing plays.
        d.app.agent_anim = false;
        call(&mut d, "screener", filters_at(3));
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
        assert!(d.app.panel_whole());
        call(&mut d, "open_panel", json!({"size": 50}));
        assert!(!d.app.panel_whole());
        assert!((chart(&mut d) - half).abs() < 1.0);
        let r = d
            .app
            .claude_tool(1, "r", &json!(1), "open_panel", &json!({"size": "enormous"}));
        assert!(r.unwrap()["isError"].as_bool().unwrap());
        call(&mut d, "open_panel", json!({"tab": "none"}));
        assert_eq!(d.app.layout.tab, None);
    }

    #[test]
    fn it_happens_as_the_cursor_presses() {
        let mut d = Driver::new("cursor-lead");
        d.wait(|a| a.chart.bars.len() > 80);
        // The tab opens with the press, not before and not long after.
        leads(&mut d, "open_panel", json!({"tab": "lab"}));
        d.frame(vec![]);
        d.frame(vec![]);
        assert_eq!(d.app.layout.tab, None);
        let t = until(&mut d, |a| a.layout.tab == Some(Tab::Lab));
        assert!((0.15..0.5).contains(&t), "{t}");
        let (_, pressed, _) = *d.app.cursor.popped.last().expect("pressed");
        let now = d.ctx.input(|i| i.time);
        assert!(now - pressed < 0.05, "{}", now - pressed);

        // So does the interval; a second call waits its turn.
        let tf = Timeframe::parse("1D").unwrap();
        let n = d.app.claude.answers.len();
        leads(&mut d, "set_timeframe", json!({"timeframe": "1D"}));
        let r = d.app.claude_tool(1, "r", &json!(2), "get_chart", &json!({}));
        assert!(r.is_none() && d.app.chart.tf != tf);
        until(&mut d, |a| a.chart.tf == tf);
        d.wait(|a| a.claude.answers.len() == n + 2);
        // `get_chart`, called second, saw the new interval.
        let all = d.app.claude.answers[n..]
            .iter()
            .map(Value::to_string)
            .collect::<String>();
        assert!(all.contains("The chart is on 1D now"), "{all}");
        assert!(all.contains("\\\"timeframe\\\":\\\"1D\\\""), "{all}");
        // Already on it: nothing to press.
        assert!(
            d.app
                .agent_leads("set_timeframe", &json!({"timeframe": "1D"}))
                .is_empty()
        );

        // A click of the user's: it happens at once.
        frames(&mut d, 2.0);
        leads(&mut d, "open_panel", json!({"tab": "none"}));
        d.frame(vec![]);
        d.click(egui::pos2(500.0, 300.0));
        d.frame(vec![]);
        assert_eq!(d.app.layout.tab, None);

        // A hidden window draws no frames: the call runs without the cursor.
        leads(&mut d, "open_panel", json!({"tab": "report"}));
        std::thread::sleep(Duration::from_millis(350));
        let ctx = d.ctx.clone();
        d.app.run_logic(&ctx);
        assert_eq!(d.app.layout.tab, Some(Tab::Report));
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn it_clicks_only_what_changes_in_the_lab() {
        let mut d = Driver::new("cursor-lab-inputs");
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
        let rows = |a: &str, b: &str| {
            json!([{"input": "Fast", "from": 3, "to": 6, "step": 1, "on": a == "on"},
                {"input": "Slow", "from": 18, "to": 22, "step": 2, "on": b == "on"}])
        };
        let set = |x: &str, rows: Value| json!({"action": x, "mode": "optimize", "method": "grid", "params": rows});
        call(&mut d, "open_panel", json!({"tab": "lab"}));
        call(&mut d, "strategy_lab", set("set", rows("on", "on")));
        frames(&mut d, 4.0);
        // Run, with everything as it is: only Run.
        let todo = |d: &Driver| d.app.cursor.todo().map(|s| s.spot).collect::<Vec<_>>();
        assert!(
            d.app
                .claude_tool(1, "r", &json!(1), "strategy_lab", &set("run", rows("on", "on")))
                .is_none()
        );
        assert_eq!(todo(&d), [Spot::LabRun]);
        d.frame(vec![]);
        assert!(d.text_rect("Stop").is_none(), "not running before Run is pressed");
        d.wait(|a| a.claude.waiting.is_empty());
        frames(&mut d, 4.0);
        // Leave one out: that one, then Run.
        let _ = d
            .app
            .claude_tool(1, "r", &json!(1), "strategy_lab", &set("run", rows("on", "off")));
        assert_eq!(todo(&d), [Spot::LabInput(1), Spot::LabRun]);
        assert!(!d.app.lab_rows()[1].on);
        d.wait(|a| a.claude.waiting.is_empty());
        frames(&mut d, 4.0);
        assert!(!d.app.lab_rows()[1].on, "showing it as it was didn't switch it");
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn the_agent_hides_screener_columns() {
        use crate::screener::Field;
        let mut d = Driver::new("cursor-columns");
        d.wait(|a| a.chart.bars.len() > 80);
        call(&mut d, "open_panel", json!({"tab": "screener"}));
        call(
            &mut d,
            "screener",
            json!({"action": "set", "scripts": [{"builtin": "rsi"}, {"builtin": "macd"}]}),
        );
        frames(&mut d, 3.0);
        // "Hide everything but price, % change and the indicators."
        leads(
            &mut d,
            "screener",
            json!({"action": "set", "columns": ["price", "% change", "scripts"]}),
        );
        assert!(d.app.screener.setup.hidden.is_empty());
        until(&mut d, |a| !a.screener.setup.hidden.is_empty());
        let shown = |d: &Driver| {
            let s = &d.app.screener.setup;
            let all = Field::all(&s.scripts).into_iter();
            all.filter(|f| !s.hidden.contains(f)).collect::<Vec<_>>()
        };
        assert_eq!(
            shown(&d),
            [Field::Last, Field::Change, Field::Script(0), Field::Script(1)]
        );
        call(
            &mut d,
            "screener",
            json!({"action": "set", "hide": ["script_2"], "show": ["volume"]}),
        );
        assert_eq!(shown(&d), [Field::Last, Field::Change, Field::Volume, Field::Script(0)]);
        call(&mut d, "screener", json!({"action": "set", "columns": ["all"]}));
        assert!(d.app.screener.setup.hidden.is_empty());
        let r = d.app.claude_tool(
            1,
            "r",
            &json!(1),
            "screener",
            &json!({"action": "set", "hide": ["nonsense"]}),
        );
        assert!(r.unwrap()["isError"].as_bool().unwrap());
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn the_agent_sizes_the_side_panel() {
        let mut d = Driver::new("cursor-side");
        d.wait(|a| a.chart.bars.len() > 80);
        d.app.layout.widget = Some(Widget::Watchlist);
        d.app.layout.tab = Some(Tab::Lab);
        frames(&mut d, 1.0);
        let chart = d.app.chart_ui.main_rect.width();
        let was = d.app.layout.widget_w;
        leads(&mut d, "open_panel", json!({"side_width": "max"}));
        assert_eq!(d.app.layout.widget_w, was);
        until(&mut d, |a| a.layout.widget_w == crate::shell::SIDE_MAX);
        frames(&mut d, 0.1);
        let mid = chart - d.app.chart_ui.main_rect.width();
        assert!(mid > 2.0 && mid < 255.0, "it moves there: {mid}");
        frames(&mut d, 2.0);
        assert!((chart - d.app.chart_ui.main_rect.width() - 260.0).abs() < 2.0);
        assert_eq!(d.app.layout.tab, Some(Tab::Lab), "the bottom panel stays");
        // 20% of 1400, with the bottom panel in the same call.
        call(&mut d, "open_panel", json!({"size": "half", "side_width": 20}));
        assert_eq!(d.app.layout.widget_w, 280.0);
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn it_works_the_replay() {
        let mut d = Driver::new("cursor-replay");
        d.wait(|a| a.chart.bars.len() > 300);
        let n = d.app.chart.bars.len();
        let at = |d: &Driver, k: usize| crate::claude::control::iso(d.app.chart.bars[k].time);
        // A bar in view: the cut goes there with the cursor.
        let start = at(&d, n - 30);
        leads(&mut d, "replay", json!({"action": "start", "time": start}));
        d.frame(vec![]);
        d.frame(vec![]);
        assert!(!d.app.chart.replaying());
        let t = until(&mut d, |a| a.chart.replaying());
        assert!(t < 0.5, "{t}");
        assert_eq!(d.app.chart.bars.len(), n - 29);
        frames(&mut d, 0.5);
        // Forward ten bars, one after another.
        leads(&mut d, "replay", json!({"action": "step", "bars": 10}));
        until(&mut d, |a| a.chart.bars.len() == n - 28);
        let asked = d.app.claude.answers.len();
        d.wait(|a| a.claude.answers.len() > asked);
        assert_eq!(d.app.chart.bars.len(), n - 19);
        assert!(
            d.app.claude.answers[asked]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("\"stepped\":10")
        );
        call(&mut d, "replay", json!({"action": "play", "speed": "10s"}));
        assert!(d.app.chart.replay.as_ref().unwrap().playing);
        call(&mut d, "replay", json!({"action": "pause"}));
        assert!(!d.app.chart.replay.as_ref().unwrap().playing);
        call(&mut d, "replay", json!({"action": "stop"}));
        assert!(!d.app.chart.replaying());
        frames(&mut d, 2.0);
        // One far off: the chart scrolls to it first.
        let start = at(&d, 60);
        leads(&mut d, "replay", json!({"action": "start", "time": start}));
        until(&mut d, |a| a.chart.replaying());
        assert!(d.app.cursor.popped.iter().any(|(s, _, _)| *s == Spot::ReplayCut));
        assert_eq!(d.app.chart.bars.len(), 61);
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn it_draws_an_alert_and_takes_things_away() {
        let mut d = Driver::new("cursor-alert");
        d.wait(|a| a.chart.bars.len() > 80);
        let last = d.app.chart.bars.last().unwrap().close;
        leads(&mut d, "alerts", json!({"action": "create", "value": last}));
        let t = until(&mut d, |a| !a.alerts.list.is_empty());
        assert!((0.5..1.2).contains(&t), "{t}");
        assert!(d.app.cursor.alert.is_some());
        frames(&mut d, 3.0);
        assert!(!d.app.cursor.active() && d.app.cursor.alert.is_none());
        // An indicator's alert has no line.
        assert!(
            d.app
                .agent_leads("alerts", &json!({"action": "create", "value": 1, "indicator": "x"}))
                .is_empty()
        );

        // Drawings go one by one, then for good.
        let (a, b) = (30, 10);
        call(
            &mut d,
            "drawings",
            json!({"action": "add", "drawings": [
                {"tool": "trend_line", "points": [{"bars_ago": a, "price": last}, {"bars_ago": b, "price": last}]},
                {"tool": "horizontal_line", "points": [{"bars_ago": b, "price": last}]}]}),
        );
        frames(&mut d, 5.0);
        leads(&mut d, "drawings", json!({"action": "clear"}));
        assert_eq!(d.app.cursor.queue.len(), 2);
        until(&mut d, |a| a.cursor.erased.len() == 1);
        assert_eq!(d.app.chart.drawings.len(), 2);
        until(&mut d, |a| a.chart.drawings.is_empty());
        frames(&mut d, 2.0);

        // An indicator, from its name in the legend.
        call(&mut d, "add_indicator", json!({"id": "rsi"}));
        frames(&mut d, 3.0);
        // Its settings change as the cursor presses its name; reading them
        // needs no cursor.
        let length = |a: &App| {
            let s = a.chart.studies.iter().find(|s| s.meta().id == "rsi").unwrap();
            s.title(true)
        };
        let was = length(&d.app);
        leads(
            &mut d,
            "indicator",
            json!({"action": "set", "name": "RSI", "inputs": {"length": 21}}),
        );
        assert_eq!(length(&d.app), was);
        let t = until(&mut d, |a| length(a) != was);
        assert!((0.2..1.0).contains(&t), "{t}");
        frames(&mut d, 2.0);
        let get = json!({"action": "get", "name": "RSI"});
        assert!(d.app.claude_tool(1, "r", &json!(1), "indicator", &get).is_some());
        let n = d.app.chart.studies.len();
        leads(&mut d, "remove_from_chart", json!({"name": "RSI"}));
        until(&mut d, |a| a.cursor.erased.len() == 1);
        until(&mut d, |a| a.chart.studies.len() == n - 1);
        frames(&mut d, 2.0);

        // Watchlist rows, in and out.
        d.app.layout.widget = Some(Widget::Watchlist);
        frames(&mut d, 1.0);
        let first = d.app.watchlists[d.app.active_list].symbols()[0].id.clone();
        leads(&mut d, "watchlist", json!({"action": "remove", "symbols": [first]}));
        let has = |a: &App| a.watchlists[a.active_list].symbols().iter().any(|s| s.id == first);
        assert!(has(&d.app));
        until(&mut d, |a| !has(a));
        let n = d.app.claude.answers.len();
        let _ = d.app.claude_tool(
            1,
            "r",
            &json!(1),
            "watchlist",
            &json!({"action": "add", "symbols": [first]}),
        );
        d.wait(|a| a.claude.answers.len() > n);
        assert!(has(&d.app));
        assert!(d.app.cursor.popped.iter().any(|(_, _, adds)| *adds) || d.app.cursor.playing());
        frames(&mut d, 3.0);
        assert!(!d.app.cursor.active());
        assert_eq!(d.app.panics, 0);
    }
}
