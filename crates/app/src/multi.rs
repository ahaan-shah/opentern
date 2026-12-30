//! Multi-chart layouts (TradingView's "Select layout"): 1–8 charts in a
//! grid, with symbol, interval, crosshair, time and date range synced
//! between them as asked.
//!
//! One chart is active: it lives in `App::chart` (with its UI state,
//! scripts and strategy runs), so everything that works on "the chart"
//! works on the active one. The others wait in `App::slots`; to paint or
//! update one, it's swapped into place for the call (`App::with_slot`).
//!
//! Charts in their own windows (for another monitor) are slots too, after
//! the grid's: `slots[grid_count()..]`, one per `Multi::windows`. They get
//! data, scripts and saving like any chart; only the grid leaves them out.

use crate::app::App;
use crate::chart::ui::ChartUi;
use crate::chart::{Chart, ChartState};
use crate::i18n::{tr, trf};
use crate::icons::ph;
use crate::theme::Theme;
use crate::tip::Tip;
use egui::{CornerRadius, Rect, Sense, Stroke, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};

/// How the charts are arranged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Grid {
    #[default]
    One,
    TwoCols,
    TwoRows,
    ThreeCols,
    ThreeRows,
    BigLeftTwo,
    BigTopTwo,
    Four,
    FourCols,
    BigLeftThree,
    Five,
    Six,
    SixRows,
    Seven,
    Eight,
}

impl Grid {
    pub const ALL: [Grid; 15] = [
        Grid::One,
        Grid::TwoCols,
        Grid::TwoRows,
        Grid::ThreeCols,
        Grid::ThreeRows,
        Grid::BigLeftTwo,
        Grid::BigTopTwo,
        Grid::Four,
        Grid::FourCols,
        Grid::BigLeftThree,
        Grid::Five,
        Grid::Six,
        Grid::SixRows,
        Grid::Seven,
        Grid::Eight,
    ];

    pub fn count(self) -> usize {
        self.unit_cells().len()
    }

    /// The cells as fractions of the area (x0, y0, x1, y1).
    fn unit_cells(self) -> Vec<[f32; 4]> {
        let cols = |n: usize, y0: f32, y1: f32| -> Vec<[f32; 4]> {
            (0..n)
                .map(|i| [i as f32 / n as f32, y0, (i + 1) as f32 / n as f32, y1])
                .collect()
        };
        let rows = |n: usize| -> Vec<[f32; 4]> {
            (0..n)
                .map(|i| [0.0, i as f32 / n as f32, 1.0, (i + 1) as f32 / n as f32])
                .collect()
        };
        match self {
            Grid::One => vec![[0.0, 0.0, 1.0, 1.0]],
            Grid::TwoCols => cols(2, 0.0, 1.0),
            Grid::TwoRows => rows(2),
            Grid::ThreeCols => cols(3, 0.0, 1.0),
            Grid::ThreeRows => rows(3),
            Grid::BigLeftTwo => vec![[0.0, 0.0, 0.5, 1.0], [0.5, 0.0, 1.0, 0.5], [0.5, 0.5, 1.0, 1.0]],
            Grid::BigTopTwo => vec![[0.0, 0.0, 1.0, 0.5], [0.0, 0.5, 0.5, 1.0], [0.5, 0.5, 1.0, 1.0]],
            Grid::Four => [cols(2, 0.0, 0.5), cols(2, 0.5, 1.0)].concat(),
            Grid::FourCols => cols(4, 0.0, 1.0),
            Grid::BigLeftThree => {
                let mut v = vec![[0.0, 0.0, 0.5, 1.0]];
                v.extend((0..3).map(|i| [0.5, i as f32 / 3.0, 1.0, (i + 1) as f32 / 3.0]));
                v
            }
            Grid::Five => [cols(3, 0.0, 0.5), cols(2, 0.5, 1.0)].concat(),
            Grid::Six => [cols(3, 0.0, 0.5), cols(3, 0.5, 1.0)].concat(),
            Grid::SixRows => [
                cols(2, 0.0, 1.0 / 3.0),
                cols(2, 1.0 / 3.0, 2.0 / 3.0),
                cols(2, 2.0 / 3.0, 1.0),
            ]
            .concat(),
            Grid::Seven => [cols(4, 0.0, 0.5), cols(3, 0.5, 1.0)].concat(),
            Grid::Eight => [cols(4, 0.0, 0.5), cols(4, 0.5, 1.0)].concat(),
        }
    }

    /// The cells laid out in `r`, a pixel apart.
    pub fn cells(self, r: Rect) -> Vec<Rect> {
        cells_in(&self.unit_cells(), r)
    }
}

/// Unit cells (x0, y0, x1, y1) laid out in `r`, a pixel apart.
fn cells_in(unit: &[[f32; 4]], r: Rect) -> Vec<Rect> {
    unit.iter()
        .map(|&[x0, y0, x1, y1]| {
            let px = |f: f32| (r.left() + r.width() * f).round();
            let py = |f: f32| (r.top() + r.height() * f).round();
            let inset = |f: f32, a: f32| if f > 0.0 && f < 1.0 { a } else { 0.0 };
            Rect::from_min_max(
                pos2(px(x0) + inset(x0, 0.5), py(y0) + inset(y0, 0.5)),
                pos2(px(x1) - inset(x1, 0.5), py(y1) - inset(y1, 0.5)),
            )
        })
        .collect()
}

/// The smallest a chart gets when its neighbours are dragged into it:
/// room for its price scale and a plot (across), its legend, a plot and
/// the time axis (down).
const MIN_W: f32 = 260.0;
const MIN_H: f32 = 180.0;

/// An edge between charts: on the x axis (`vertical`, a line top to
/// bottom) or the y axis, at fraction `at`. Dragging it moves every cell
/// edge there, so the grid stays tiled.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Divider {
    vertical: bool,
    at: f32,
}

/// The dividers of a tiling, each with the pieces of edge it's made of (as
/// fractions along the other axis).
fn dividers(cells: &[[f32; 4]]) -> Vec<(Divider, Vec<(f32, f32)>)> {
    let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
    let mut out: Vec<(Divider, Vec<(f32, f32)>)> = Vec::new();
    for &[x0, y0, x1, y1] in cells {
        // Each cell's right and bottom edges, when inside the area.
        for (vertical, at, span) in [(true, x1, (y0, y1)), (false, y1, (x0, x1))] {
            if at >= 1.0 - 1e-4 {
                continue;
            }
            match out.iter_mut().find(|(d, _)| d.vertical == vertical && near(d.at, at)) {
                Some((_, spans)) => spans.push(span),
                None => out.push((Divider { vertical, at }, vec![span])),
            }
        }
    }
    out
}

/// Moves divider `d` to `to` (a fraction), as far as the cells on both
/// sides keep `min` (a fraction too). False when it can't move.
fn move_divider(cells: &mut [[f32; 4]], d: Divider, to: f32, min: f32) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
    let (lo_i, hi_i) = if d.vertical { (0, 2) } else { (1, 3) };
    // The room: the cells ending at it can shrink to `min`, as can the ones
    // starting there.
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    for c in cells.iter() {
        if near(c[hi_i], d.at) {
            lo = lo.max(c[lo_i] + min);
        }
        if near(c[lo_i], d.at) {
            hi = hi.min(c[hi_i] - min);
        }
    }
    if lo > hi {
        return false;
    }
    let to = to.clamp(lo, hi);
    if near(to, d.at) {
        return false;
    }
    for c in cells.iter_mut() {
        if near(c[hi_i], d.at) {
            c[hi_i] = to;
        }
        if near(c[lo_i], d.at) {
            c[lo_i] = to;
        }
    }
    true
}

/// The cell beside cell `from` in direction (`dx`, `dy`): of those that
/// way, the ones in line with it first (sharing some of its height for a
/// step across, its width for a step up or down), then the nearest. None
/// that way: the farthest the other way, in line (it wraps round).
fn neighbour(cells: &[[f32; 4]], from: usize, dx: i32, dy: i32) -> Option<usize> {
    const EPS: f32 = 1e-4;
    let a = *cells.get(from)?;
    let across = dx != 0;
    // Along the step's axis: start and end of a cell; across it: the span.
    let (s0, s1, o0, o1) = if across { (0, 2, 1, 3) } else { (1, 3, 0, 2) };
    let dir = if across { dx } else { dy } as f32;
    let overlap = |c: &[f32; 4]| c[o1].min(a[o1]) - c[o0].max(a[o0]) > EPS;
    let centre = |c: &[f32; 4], i0: usize, i1: usize| (c[i0] + c[i1]) / 2.0;
    let off = |c: &[f32; 4]| (centre(c, o0, o1) - centre(&a, o0, o1)).abs();
    let others = || cells.iter().enumerate().filter(move |(i, _)| *i != from);
    let ahead = others()
        .filter(|(_, c)| {
            if dir > 0.0 {
                c[s0] >= a[s1] - EPS
            } else {
                c[s1] <= a[s0] + EPS
            }
        })
        .min_by(|(_, x), (_, y)| {
            let key = |c: &[f32; 4]| {
                let gap = if dir > 0.0 { c[s0] - a[s1] } else { a[s0] - c[s1] };
                (!overlap(c), gap, off(c))
            };
            let (kx, ky) = (key(x), key(y));
            kx.0.cmp(&ky.0).then(kx.1.total_cmp(&ky.1)).then(kx.2.total_cmp(&ky.2))
        })
        .map(|(i, _)| i);
    ahead.or_else(|| {
        // Wrap: the far end the other way, in line with it.
        others()
            .filter(|(_, c)| overlap(c))
            .max_by(|(_, x), (_, y)| {
                let far = |c: &[f32; 4]| -dir * centre(c, s0, s1);
                far(x).total_cmp(&far(y)).then(off(y).total_cmp(&off(x)))
            })
            .map(|(i, _)| i)
    })
}

/// Whether saved cells still fit `n` charts: inside the area, none
/// empty, adding up to all of it.
fn cells_fit(cells: &[[f32; 4]], n: usize) -> bool {
    cells.len() == n
        && cells
            .iter()
            .all(|c| c.iter().all(|v| v.is_finite() && (-1e-4..=1.0 + 1e-4).contains(v)) && c[2] > c[0] && c[3] > c[1])
        && (cells.iter().map(|c| (c[2] - c[0]) * (c[3] - c[1])).sum::<f32>() - 1.0).abs() < 1e-3
}

/// What's kept in step between the charts of a layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sync {
    pub symbol: bool,
    pub interval: bool,
    pub crosshair: bool,
    pub time: bool,
    pub date_range: bool,
}

impl Default for Sync {
    fn default() -> Self {
        Sync {
            symbol: false,
            interval: false,
            crosshair: true,
            time: false,
            date_range: false,
        }
    }
}

/// What a cell that was never shown starts with: the layout menu's
/// "New charts".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NewChart {
    /// The active chart whole: symbol, interval, indicators, panes, look.
    #[default]
    CopyActive,
    /// Its symbol and interval, with nothing on it.
    Blank,
}

/// A saved layout: the grid and every chart in it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayoutState {
    pub version: u32,
    #[serde(default)]
    pub grid: Grid,
    #[serde(default)]
    pub sync: Sync,
    #[serde(default)]
    pub active: usize,
    /// The cells as dragged (fractions of the area); none = the grid's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cells: Option<Vec<[f32; 4]>>,
    pub charts: Vec<ChartState>,
    /// Charts in their own windows, with where those were.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::saving::each_that_reads"
    )]
    pub windows: Vec<WindowState>,
    /// The layout's drawings, by symbol id. None in layouts saved before
    /// drawings belonged to layouts: they show the workspace-wide ones
    /// (the old `drawings` table) until saved again.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::saving::drawings_that_read"
    )]
    pub drawings: Option<std::collections::BTreeMap<String, Vec<crate::chart::draw::Drawing>>>,
}

/// A chart in its own window, as saved.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WindowState {
    pub chart: ChartState,
    /// The window's outer position and size (x, y, w, h), in points:
    /// its normal place, kept while it's maximized.
    #[serde(default)]
    pub rect: Option<[f32; 4]>,
    /// It was maximized.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub maximized: bool,
    /// (None in windows saved before they had any.)
    #[serde(default, skip_serializing_if = "WindowBars::is_none")]
    pub bars: WindowBars,
}

/// Which of a desk's two chart bars a chart window has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowBars {
    pub toolbar: bool,
    pub ranges: bool,
}

impl WindowBars {
    fn is_none(&self) -> bool {
        *self == WindowBars::default()
    }
}

/// A chart window on screen (its chart is the matching slot after the
/// grid's).
#[derive(Clone, Debug)]
pub struct ChartWindow {
    /// Names its OS window (stays the same while it's open).
    pub key: u64,
    /// Its normal place, to save: not updated while it's maximized,
    /// minimized or fullscreen.
    pub rect: Option<[f32; 4]>,
    pub maximized: bool,
    /// Where it opened (`rect` and `maximized` then). The window is built
    /// from this alone: egui moves and resizes a window whenever its
    /// builder changes, and one fed its own maximized size every frame
    /// could never be restored (issue #74).
    pub opened: (Option<[f32; 4]>, bool),
    /// The chart toolbar and date ranges it has.
    pub bars: WindowBars,
}

impl LayoutState {
    /// Every chart: the grid's, the ones it has no room for, and those in
    /// their own windows.
    pub fn all_charts(&self) -> impl Iterator<Item = &ChartState> {
        self.charts.iter().chain(self.windows.iter().map(|w| &w.chart))
    }

    pub fn all_charts_mut(&mut self) -> impl Iterator<Item = &mut ChartState> {
        self.charts
            .iter_mut()
            .chain(self.windows.iter_mut().map(|w| &mut w.chart))
    }

    /// Reads a layout, including ones saved before there were grids (a
    /// single chart's state).
    pub fn parse(json: &str) -> Option<LayoutState> {
        if let Ok(l) = serde_json::from_str::<LayoutState>(json)
            && !l.charts.is_empty()
        {
            return Some(l);
        }
        serde_json::from_str::<ChartState>(json).ok().map(|c| LayoutState {
            version: 2,
            grid: Grid::One,
            sync: Sync::default(),
            active: 0,
            cells: None,
            charts: vec![c],
            windows: Vec::new(),
            drawings: None,
        })
    }
}

/// A chart that isn't the active one, with everything that goes with it.
pub struct Slot {
    pub chart: Chart,
    pub ui: ChartUi,
    pub scripts: Vec<crate::scripting::ScriptRun>,
    pub strategies: crate::strategy::Strategies,
    pub drawings_saved: u64,
}

impl Slot {
    pub fn new(chart: Chart) -> Slot {
        Slot {
            chart,
            ui: ChartUi::default(),
            scripts: Vec::new(),
            strategies: Default::default(),
            drawings_saved: 0,
        }
    }
}

/// Every chart's plot width and whether it has bars.
pub(crate) type SyncKey = Vec<(u32, bool)>;

/// Sync state carried between frames.
#[derive(Default)]
pub struct Multi {
    pub grid: Grid,
    pub sync: Sync,
    /// The cells as dragged (fractions of the area); none = the grid's own.
    pub cells: Option<Vec<[f32; 4]>>,
    /// The chart shown alone (Alt+Enter), the others kept as they are.
    pub maximized: Option<usize>,
    /// The divider being dragged.
    dragging: Option<Divider>,
    /// The crosshair on whichever chart the pointer is over: its time, and
    /// the price under it (none on an indicator's pane).
    pub cross: Option<(i64, Option<f64>)>,
    /// The symbol of the chart that crosshair is on: only charts of the
    /// same symbol mirror its price (on another, it would mean nothing).
    pub cross_symbol: String,
    /// What was last pushed to the others (a resize, or a chart's bars
    /// coming in, re-syncs).
    pub(crate) last_view: Option<SyncKey>,
    /// Each chart's view (right edge, bar width, bar count) after the last
    /// sync: a chart leads when its own view changes.
    seen: Vec<(f64, f32, usize)>,
    /// The charts the last sync moved: their next change is them settling
    /// (clamped to their bars), not a lead.
    synced: Vec<usize>,
    /// Bumped on grid and sync changes (they're saved with the layout).
    pub changed: u64,
    /// Charts a smaller grid hides, by cell: their state only (no bars, no
    /// scripts), so a bigger grid shows them again as they were left
    /// instead of copying the active chart over them.
    pub(crate) dormant: Vec<Option<ChartState>>,
    /// Cells a bigger grid made new this run, with the state they started
    /// in: one hidden again still as it started isn't kept, so the next
    /// bigger grid makes it as NEW CHARTS says then.
    pub(crate) made: Vec<(usize, ChartState)>,
    /// Of those, the ones made while the grid menu is open: until something
    /// about one changes, the menu's NEW CHARTS can still say what it should
    /// be (the menu's diagrams come before NEW CHARTS and it stays open, so
    /// a person often picks `Copy this chart` after the new cell is there).
    pub(crate) fresh: Vec<usize>,
    /// The pass the grid menu last drew in: `fresh` lasts while it stays
    /// open, so picking Copy later doesn't reach cells grown long before.
    pub(crate) menu_pass: u64,
    /// Charts in their own windows (`App::slots` after the grid's).
    pub windows: Vec<ChartWindow>,
    /// The window (its `key`) whose own toolbar or date ranges are being
    /// drawn; none for the desk's.
    pub(crate) own_bar: Option<u64>,
    /// The window (or `ROOT`) that menus and dialogs show in: where the
    /// last one was opened.
    pub overlay_in: egui::ViewportId,
}

impl Multi {
    /// Keeps cell `i`'s state, for a bigger grid to show it again.
    pub(crate) fn keep(&mut self, i: usize, state: ChartState) {
        if self.dormant.len() <= i {
            self.dormant.resize(i + 1, None);
        }
        self.dormant[i] = Some(state);
    }

    /// Takes what cell `i` kept, if anything.
    pub(crate) fn take_kept(&mut self, i: usize) -> Option<ChartState> {
        self.dormant.get_mut(i).and_then(Option::take)
    }

    /// The charts a smaller grid hides, by cell: their state is all there
    /// is of them, so "every chart" work has to reach them too.
    pub(crate) fn hidden(&mut self) -> impl Iterator<Item = &mut ChartState> {
        self.dormant.iter_mut().flatten()
    }
}

impl App {
    fn swap_slot(&mut self, s: &mut Slot) {
        std::mem::swap(&mut self.chart, &mut s.chart);
        std::mem::swap(&mut self.chart_ui, &mut s.ui);
        std::mem::swap(&mut self.scripts, &mut s.scripts);
        std::mem::swap(&mut self.strategies, &mut s.strategies);
        std::mem::swap(&mut self.drawings_saved, &mut s.drawings_saved);
    }

    /// Runs `f` with chart `i` in the active chart's place (the active
    /// chart itself when `i` is active). A panic inside still puts
    /// everything back before it carries on up.
    pub fn with_slot<R>(&mut self, i: usize, f: impl FnOnce(&mut App) -> R) -> Option<R> {
        if i == self.active {
            return Some(f(self));
        }
        let mut s = self.slots.get_mut(i)?.take()?;
        let saved = s.drawings_saved;
        self.swap_slot(&mut s);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self)));
        self.swap_slot(&mut s);
        // Drawings saved meanwhile reach the other charts on the symbol
        // (`save_drawings`), but the active chart was out of the slots then
        // (issue #100: it kept the older ones and saved them over these).
        if s.drawings_saved != saved
            && s.chart.symbol.id == self.chart.symbol.id
            && s.chart.drawings != self.chart.drawings
        {
            self.chart.set_drawings(s.chart.drawings.clone());
            self.drawings_saved = self.chart.drawings_changed;
        }
        self.slots[i] = Some(s);
        match r {
            Ok(v) => Some(v),
            Err(p) => std::panic::resume_unwind(p),
        }
    }

    /// Runs `f` on every chart of the layout, the active one included.
    pub fn each_chart(&mut self, mut f: impl FnMut(&mut App)) {
        for i in 0..self.chart_count() {
            self.with_slot(i, &mut f);
        }
    }

    /// Every chart: the grid's and the windows'.
    pub fn chart_count(&self) -> usize {
        self.slots.len().max(1)
    }

    /// The charts in the main window's grid: the grid's count. A layout
    /// remembers more cells than it shows (a smaller grid hides the rest).
    pub fn grid_count(&self) -> usize {
        self.multi.grid.count().max(1)
    }

    /// Whether the active chart is one in its own window.
    pub fn active_in_window(&self) -> bool {
        !self.multi.windows.is_empty() && self.active >= self.grid_count()
    }

    /// Makes chart `i` the active one.
    pub fn activate(&mut self, i: usize) {
        if i == self.active || i >= self.slots.len() {
            return;
        }
        // Edits held back while a drawing is selected (`save_drawings`)
        // reach the other charts on the symbol before this one takes over.
        self.save_drawings_now();
        let Some(mut s) = self.slots[i].take() else { return };
        // A right-click that brought us here cancelled it (issue #166).
        let dropped = self.chart_ui.draw.in_hand();
        self.chart_ui.draw.cancel();
        self.study_menu = None;
        self.swap_slot(&mut s);
        self.chart_ui.draw.dropped_elsewhere = dropped;
        self.slots[self.active] = Some(s);
        self.active = i;
        if self.multi.maximized.is_some() {
            self.multi.maximized = Some(i);
        }
        self.multi.last_view = None;
        self.multi.changed += 1;
    }

    /// Alt+arrows: the chart beside the active one that way (`dx`, `dy`
    /// are -1, 0 or 1), the nearest in line first. Past the edge it wraps
    /// round to the far side, as a browser's tabs do.
    pub fn step_chart(&mut self, dx: i32, dy: i32) {
        let n = self.grid_count();
        if n <= 1 || self.active >= n {
            return;
        }
        if let Some(i) = neighbour(&self.unit_cells(), self.active, dx, dy) {
            self.activate(i);
        }
    }

    /// Alt+Enter: the active chart alone in the chart area, or back to the
    /// grid.
    pub fn toggle_maximized(&mut self) {
        if self.grid_count() > 1 && !self.active_in_window() {
            self.multi.maximized = match self.multi.maximized {
                Some(_) => None,
                None => Some(self.active),
            };
            self.multi.last_view = None;
        }
    }

    /// The cells as fractions of the chart area: as dragged, or the grid's.
    fn unit_cells(&self) -> Vec<[f32; 4]> {
        let n = self.grid_count();
        self.multi
            .cells
            .clone()
            .filter(|c| cells_fit(c, n))
            .unwrap_or_else(|| self.multi.grid.unit_cells())
    }

    /// Bumps on any change worth saving in the layout.
    pub(crate) fn layout_version(&self) -> u64 {
        let others: u64 = self
            .slots
            .iter()
            .flatten()
            .map(|s| s.chart.changed + s.chart.drawings_changed)
            .sum();
        self.chart.changed + self.chart.drawings_changed + others + self.multi.changed + self.ws.changed
    }

    /// The layout's drawings with every chart's as they are now.
    pub(crate) fn drawings_now(&self) -> std::collections::BTreeMap<String, Vec<crate::chart::draw::Drawing>> {
        let mut all = self.layout_drawings.clone();
        let charts = self.slots.iter().flatten().map(|s| &s.chart).chain([&self.chart]);
        // The active chart last: it's the one being drawn on.
        for c in charts {
            if c.symbol.id.is_empty() {
                continue;
            }
            if c.drawings.is_empty() {
                all.remove(&c.symbol.id);
            } else {
                all.insert(c.symbol.id.clone(), c.drawings.clone());
            }
        }
        all
    }

    pub(crate) fn layout_state(&self) -> LayoutState {
        let state = |i: usize| {
            if i == self.active {
                Some(self.chart.state())
            } else {
                self.slots.get(i)?.as_ref().map(|s| s.chart.state())
            }
        };
        let grid = self.grid_count();
        let mut charts: Vec<ChartState> = (0..grid).filter_map(state).collect();
        // Cells a smaller grid hides keep their place after the shown ones,
        // so a bigger grid brings each back where it was.
        for (i, kept) in self.multi.dormant.iter().enumerate() {
            if i >= grid
                && i >= charts.len()
                && let Some(s) = kept
            {
                while charts.len() < i {
                    // (A copy, not the same chart twice.)
                    let first = ChartState {
                        key: 0,
                        ..charts[0].clone()
                    };
                    charts.push(first);
                }
                charts.push(s.clone());
            }
        }
        let windows = self
            .multi
            .windows
            .iter()
            .enumerate()
            .filter_map(|(k, w)| {
                Some(WindowState {
                    chart: state(grid + k)?,
                    rect: w.rect,
                    maximized: w.maximized,
                    bars: w.bars,
                })
            })
            .collect();
        LayoutState {
            version: 2,
            grid: self.multi.grid,
            sync: self.multi.sync,
            // A window's chart opens in the window again, the grid's first
            // one active.
            active: if self.active < grid { self.active } else { 0 },
            cells: self.multi.cells.clone().filter(|c| cells_fit(c, grid)),
            charts,
            windows,
            drawings: Some(self.drawings_now()),
        }
    }

    /// Puts a whole layout on screen: the active chart in place, the rest in
    /// slots, all of them opened.
    pub(crate) fn install_layout(&mut self, l: LayoutState) {
        // Close what's there now.
        self.save_drawings_now();
        for i in 0..self.slots.len() {
            if i != self.active {
                self.with_slot(i, |a| {
                    a.save_drawings_now();
                    a.close_chart_data();
                });
            }
        }
        self.close_chart_data();
        // The new layout's drawings (an old layout's are the workspace-wide ones).
        self.layout_drawings = l.drawings.unwrap_or_else(|| self.legacy_drawings());
        let n = l.grid.count();
        let mut charts: Vec<ChartState> = l.charts;
        while charts.len() < n {
            let first = ChartState {
                key: 0,
                ..charts[0].clone()
            };
            charts.push(first);
        }
        let active = l.active.min(n - 1);
        // Cells this layout keeps beyond the grid it shows: a bigger grid
        // brings each back where it was, unless a new chart would have all
        // of it (`set_grid`).
        let mut dormant: Vec<Option<ChartState>> = vec![None; n];
        dormant.extend(charts.split_off(n).into_iter().map(Some));
        self.multi.dormant = dormant;
        self.multi.made.clear();
        self.multi.fresh.clear();
        self.multi.grid = l.grid;
        self.multi.sync = l.sync;
        self.multi.cells = l.cells.filter(|c| cells_fit(c, n));
        self.multi.maximized = None;
        self.multi.dragging = None;
        self.multi.last_view = None;
        self.slots = charts.into_iter().map(|c| Some(Slot::new(Chart::back(c)))).collect();
        // The active one moves into place.
        if let Some(mut s) = self.slots[active].take() {
            self.swap_slot(&mut s);
            self.chart_ui = Default::default();
            self.scripts = Vec::new();
            self.strategies = Default::default();
        }
        self.active = active;
        if n == 1 {
            self.slots = vec![None];
        }
        self.multi.windows.clear();
        for w in l.windows {
            self.slots.push(Some(Slot::new(Chart::back(w.chart))));
            self.multi.windows.push(ChartWindow {
                key: crate::chart::new_session_id(),
                rect: w.rect,
                maximized: w.maximized,
                opened: (w.rect, w.maximized),
                bars: w.bars,
            });
        }
        self.multi.overlay_in = egui::ViewportId::ROOT;
        self.each_chart(|a| {
            a.reload_drawings();
            a.open_chart_data();
        });
        self.multi.changed += 1;
    }

    /// What's kept in step between the charts (the layout menu's "Keep
    /// in sync"). Turning symbol or interval sync on brings the others in
    /// line.
    pub(crate) fn set_sync(&mut self, s: Sync) {
        if s == self.multi.sync {
            return;
        }
        let was = self.multi.sync;
        self.multi.sync = s;
        self.multi.changed += 1;
        self.multi.last_view = None;
        if s.symbol && !was.symbol {
            let sym = self.chart.symbol.clone();
            self.open_symbol_synced(sym);
        }
        if s.interval && !was.interval {
            let tf = self.chart.tf;
            self.set_interval_synced(tf);
        }
    }

    /// The chart a cell that was never shown starts with (the layout menu's
    /// "New charts"): the active one whole, or its symbol and interval with
    /// nothing on it, in the workspace's look (the active chart's: a
    /// chart's Settings changes its whole workspace).
    pub(crate) fn new_chart(&mut self) -> Chart {
        if self.layout.new_chart == NewChart::CopyActive {
            return Chart::from_state(0, self.chart.state());
        }
        let mut c = Chart::new(0, self.chart.symbol.clone(), self.chart.tf);
        c.style = self.chart.style.clone();
        c.style_own = self.chart.style_own;
        c.style_given = self.chart.style_given.clone();
        c.ext = self.chart.ext;
        c.apply_timezone();
        c
    }

    /// Changes the grid. A smaller one hides its extra charts (state kept,
    /// data and scripts stopped); a bigger one shows them again as they
    /// were, and only cells that were never shown start as "New charts"
    /// says.
    pub fn set_grid(&mut self, g: Grid) {
        if g == self.multi.grid {
            return;
        }
        let n = g.count();
        if self.slots.is_empty() {
            self.slots = vec![None];
        }
        let was = self.grid_count();
        // A chart about to be hidden (or a window's, whose slot the grid
        // reorders) can't stay the active one.
        if self.active >= n.min(was) {
            self.activate(0);
        }
        // The windows' charts stay as they are, after the grid's.
        let windows = self.slots.split_off(was);
        // Hide charts that no longer fit: their state (with the view as it
        // is now, before the bars go) waits for a bigger grid.
        while self.slots.len() > n {
            let i = self.slots.len() - 1;
            let kept = self.with_slot(i, |a| {
                let state = a.chart.state();
                a.save_drawings_now();
                a.close_chart_data();
                state
            });
            // A cell made new and never touched since isn't kept: the next
            // bigger grid makes it as NEW CHARTS says by then.
            let start = self.multi.made.iter().position(|(c, _)| *c == i);
            let untouched = start
                .zip(kept.as_ref())
                .is_some_and(|(k, state)| state.same_chart(&self.multi.made[k].1));
            if let Some(k) = start {
                self.multi.made.remove(k);
            }
            if let Some(state) = kept.filter(|_| !untouched) {
                self.multi.keep(i, state);
            }
            self.slots.pop();
        }
        while self.slots.len() < n {
            let i = self.slots.len();
            // A hidden chart comes back as it was left, unless the new chart
            // NEW CHARTS would make has all of it already (an empty cell, or
            // an old copy from before the active chart had its indicators):
            // then the new one takes its place, and nothing is lost.
            let new = self.new_chart();
            let chart = match self.multi.take_kept(i) {
                Some(state) if !new.state().covers(&state) => Chart::back(state),
                _ => {
                    // NEW CHARTS can still change it until it does.
                    self.multi.made.push((i, new.state()));
                    self.multi.fresh.push(i);
                    new
                }
            };
            self.slots.push(Some(Slot::new(chart)));
            self.with_slot(i, |a| {
                a.reload_drawings();
                a.open_chart_data();
            });
        }
        self.multi.made.retain(|(i, _)| *i < n);
        self.multi.fresh.retain(|i| *i < n);
        self.slots.extend(windows);
        self.multi.grid = g;
        self.multi.cells = None;
        self.multi.maximized = None;
        self.multi.dragging = None;
        self.multi.last_view = None;
        self.multi.changed += 1;
    }

    /// "Copy this chart" picked after the grid was made bigger: the cells
    /// that grid just made, still as they started, take the active chart
    /// now. One that was changed in the meantime (another symbol, an
    /// indicator, a look of its own) is left as it is.
    pub(crate) fn copy_into_fresh_cells(&mut self) {
        let fresh = std::mem::take(&mut self.multi.fresh);
        if fresh.is_empty() {
            return;
        }
        let source = self.chart.state();
        for i in fresh {
            // The active chart is the one copied.
            if i == self.active {
                continue;
            }
            let Some(k) = self.multi.made.iter().position(|(c, _)| *c == i) else {
                continue;
            };
            let Some(state) = self.with_slot(i, |a| a.chart.state()) else {
                continue;
            };
            if !state.same_chart(&self.multi.made[k].1) {
                continue;
            }
            self.replace_slot(i, Chart::from_state(0, source.clone()));
            // It starts again, as a copy.
            if let Some(now) = self.with_slot(i, |a| a.chart.state()) {
                self.multi.made[k].1 = now;
            }
        }
    }

    /// Puts `chart` in cell `i` in place of what was there; the old one's
    /// data and scripts stop first.
    fn replace_slot(&mut self, i: usize, chart: Chart) {
        if i == self.active {
            self.close_chart_data();
            self.scripts.clear();
            self.strategies = Default::default();
            self.chart_ui.draw.cancel();
            self.study_menu = None;
            self.chart = chart;
            self.chart_ui = Default::default();
            self.reload_drawings();
            self.open_chart_data();
        } else if self.slots.get(i).is_some_and(Option::is_some) {
            self.with_slot(i, |a| {
                a.save_drawings_now();
                a.close_chart_data();
            });
            self.slots[i] = Some(Slot::new(chart));
            self.with_slot(i, |a| {
                a.reload_drawings();
                a.open_chart_data();
            });
        }
    }

    /// A click on something that opens a symbol's chart: a heatmap's tile, a
    /// Screener row, an index's member.
    pub(crate) fn open_on_chart(&mut self, symbol: opentern_core::Symbol) {
        self.change_symbol(symbol);
        self.show_chart();
    }

    /// A symbol picked from a list of them, for whatever is about it.
    pub(crate) fn pick_symbol(&mut self, symbol: opentern_core::Symbol) {
        self.change_symbol(symbol);
        self.show_picked();
    }

    /// (The one it already has loads again only if it couldn't before.)
    fn change_symbol(&mut self, symbol: opentern_core::Symbol) {
        use opentern_data::hub::Status;
        self.layout.overview = false;
        let failed = matches!(self.chart.status, Status::Offline(_) | Status::Error(_));
        if self.chart.symbol.id != symbol.id || failed {
            self.open_symbol_by_hand(symbol);
        }
    }

    /// `open_symbol_synced` for a symbol the user picked: a step Ctrl+Z
    /// goes back over (issue #166), one for all the charts it moves. What
    /// changes symbols by itself (the agent, a layout, sync being turned
    /// on) doesn't go through here.
    pub(crate) fn open_symbol_by_hand(&mut self, symbol: opentern_core::Symbol) {
        self.layout.overview = false;
        let change = crate::chart::new_session_id();
        if self.multi.sync.symbol {
            self.each_chart(|a| a.change_symbol_by_hand(change, symbol.clone()));
        } else {
            self.change_symbol_by_hand(change, symbol);
        }
    }

    fn change_symbol_by_hand(&mut self, change: u64, symbol: opentern_core::Symbol) {
        let from = self.chart.symbol.clone();
        // (A blank chart has nothing to go back to.)
        if from.id.is_empty() || from.id == symbol.id {
            return self.open_symbol(symbol);
        }
        let left = self.chart.drawings.clone();
        let history = self.chart.take_history();
        self.open_symbol(symbol);
        self.chart.changed_symbol(history, change, from, left);
    }

    /// Undo (`back`) or redo of symbol change `change`, on every chart it
    /// moved that hasn't gone elsewhere since.
    pub(crate) fn cross_symbols(&mut self, back: bool, change: u64) {
        self.each_chart(|a| {
            if let Some((c, history)) = a.chart.cross(back, change) {
                a.open_symbol(c.symbol.clone());
                a.chart.crossed(c, history);
            }
        });
    }

    /// Applies a symbol to the active chart, and to all of them when the
    /// symbol is synced. What the user clicks goes through `open_on_chart`
    /// or `pick_symbol`, which also bring the chart into view.
    pub fn open_symbol_synced(&mut self, symbol: opentern_core::Symbol) {
        // Picking a symbol anywhere shows its chart.
        self.layout.overview = false;
        if self.multi.sync.symbol {
            let s = symbol.clone();
            self.each_chart(move |a| a.open_symbol(s.clone()));
        } else {
            self.open_symbol(symbol);
        }
    }

    pub fn set_interval_synced(&mut self, tf: opentern_core::Timeframe) {
        if self.multi.sync.interval {
            self.each_chart(move |a| a.set_interval(tf));
        } else {
            self.set_interval(tf);
        }
    }

    /// Lays out and paints every chart of the grid. Pressing on a chart
    /// makes it active.
    pub(crate) fn chart_grid(&mut self, ui: &mut Ui, t: &Theme) {
        let full = ui.max_rect();
        self.grid_rect = full;
        self.favbar.charts_pass = ui.ctx().cumulative_pass_nr();
        let n = self.grid_count();
        if n <= 1 {
            self.multi.cross = None;
            // The grid's chart (the active one may be in a window).
            self.with_slot(0, |a| a.chart_cell(ui, t, full, 0));
            // Charts in their own windows still follow this one (issue #100).
            if self.chart_count() > 1 {
                self.sync_views(None);
            }
            self.grid_was_drawn(ui, full);
            return;
        }
        let unit = self.unit_cells();
        // One chart alone (Alt+Enter): the others aren't painted, but keep
        // their place for when it goes back.
        let cells: Vec<Rect> = match self.multi.maximized.filter(|m| *m < n) {
            Some(m) => (0..n).map(|i| if i == m { full } else { Rect::NOTHING }).collect(),
            None => cells_in(&unit, full),
        };
        ui.painter().rect_filled(full, CornerRadius::ZERO, t.border);
        let pointer = ui.ctx().pointer_hover_pos().filter(|_| !self.desks.beneath);
        let pressed = ui.input(|i| i.pointer.any_pressed()) && !self.desks.beneath;
        // The edges between charts, a few pixels either side.
        let edges = if self.multi.maximized.is_some() {
            Vec::new()
        } else {
            dividers(&unit)
        };
        let edge_rect = |d: &Divider, (a, b): (f32, f32)| {
            if d.vertical {
                let x = (full.left() + full.width() * d.at).round();
                Rect::from_x_y_ranges(
                    x - 4.0..=x + 4.0,
                    full.top() + full.height() * a..=full.top() + full.height() * b,
                )
            } else {
                let y = (full.top() + full.height() * d.at).round();
                Rect::from_x_y_ranges(
                    full.left() + full.width() * a..=full.left() + full.width() * b,
                    y - 4.0..=y + 4.0,
                )
            }
        };
        let on_edge = pointer.is_some_and(|p| {
            edges
                .iter()
                .any(|(d, spans)| spans.iter().any(|s| edge_rect(d, *s).contains(p)))
        });
        // Which chart the pointer is over, for the crosshair and the press.
        let over = pointer
            .filter(|_| !on_edge && self.multi.dragging.is_none())
            .and_then(|p| cells.iter().position(|c| c.contains(p)));
        // Not through something floating over the chart (the right-click
        // menu, the drawing bar and its panels): its buttons would lose the
        // click to the chart behind.
        let on_top = pointer.is_some_and(|p| ui.ctx().layer_id_at(p).is_some_and(|l| l != ui.layer_id()));
        if pressed
            && let Some(i) = over
            && i != self.active
            && !on_top
            && self.modal.is_none()
            && self.chart_menu.is_none()
            && self.drawing_menu.is_none()
            && !egui::Popup::is_any_open(ui.ctx())
        {
            self.activate(i);
        }
        let mut cross = None;
        for (i, cell) in cells.iter().enumerate() {
            if !cell.is_positive() {
                continue;
            }
            let sync = if self.multi.sync.crosshair && over != Some(i) {
                self.multi.cross
            } else {
                None
            };
            let leader = self.multi.cross_symbol.clone();
            let hover = self
                .with_slot(i, |a| {
                    let same = a.chart.symbol.id == leader;
                    a.chart_ui.sync_cross = sync.map(|(t, price)| (t, price.filter(|_| same)));
                    a.chart_cell(ui, t, *cell, i);
                    a.chart_ui
                        .hover_time
                        .map(|t| ((t, a.chart_ui.hover_price), a.chart.symbol.id.clone()))
                })
                .flatten();
            if over == Some(i) {
                cross = hover;
            }
        }
        let (cross, symbol) = cross.unzip();
        if self.multi.cross != cross {
            self.multi.cross = cross;
            ui.ctx().request_repaint();
        }
        if let Some(symbol) = symbol {
            self.multi.cross_symbol = symbol;
        }
        // The active chart's outline (none when it's shown alone).
        if let Some(r) = cells.get(self.active).filter(|_| self.multi.maximized.is_none()) {
            // Rounded where it meets the chart area's own rounded corners,
            // square between charts.
            let round = |x: bool, y: bool| if x && y { crate::shell::CARD_R as u8 } else { 0 };
            let near = |a: f32, b: f32| (a - b).abs() < 1.5;
            let (l, rt, tp, bt) = (
                near(r.left(), full.left()),
                near(r.right(), full.right()),
                near(r.top(), full.top()),
                near(r.bottom(), full.bottom()),
            );
            let corners = CornerRadius {
                nw: round(l, tp),
                ne: round(rt, tp),
                sw: round(l, bt),
                se: round(rt, bt),
            };
            // Whole pixels for its edges and its width, so every side is as
            // thick as the others (half pixels round unevenly).
            let ppp = ui.ctx().pixels_per_point();
            let width = (1.5 * ppp).round().max(1.0) / ppp;
            // The chart area's own border is drawn over its outer edge: on
            // the sides that meet it, the outline sits inside it, so it
            // shows as thick there as between charts.
            let edge = 1.0;
            let inner = egui::Rect::from_min_max(
                pos2(
                    r.left() + if l { edge } else { 0.0 },
                    r.top() + if tp { edge } else { 0.0 },
                ),
                pos2(
                    r.right() - if rt { edge } else { 0.0 },
                    r.bottom() - if bt { edge } else { 0.0 },
                ),
            );
            ui.painter().rect_stroke(
                egui::emath::GuiRounding::round_to_pixels(inner, ppp),
                corners,
                Stroke::new(width, t.accent),
                egui::StrokeKind::Inside,
            );
        }
        // Drag an edge to resize the charts on both sides. Made after the
        // charts, so the edge wins the press.
        // As fractions of the area (a grid with no room for them can't be
        // dragged at all).
        let min_x = MIN_W / full.width().max(1.0);
        let min_y = MIN_H / full.height().max(1.0);
        for (k, (d, spans)) in edges.iter().enumerate() {
            let mut lit = self.multi.dragging == Some(*d);
            for (j, span) in spans.iter().enumerate() {
                let r = edge_rect(d, *span);
                let resp = ui.interact(r, ui.id().with(("chart-edge", k, j)), Sense::drag());
                lit |= resp.hovered();
                if resp.hovered() || resp.dragged() {
                    ui.ctx().set_cursor_icon(if d.vertical {
                        egui::CursorIcon::ResizeHorizontal
                    } else {
                        egui::CursorIcon::ResizeVertical
                    });
                }
                if resp.drag_started() {
                    self.multi.dragging = Some(*d);
                }
                if resp.dragged()
                    && let Some(p) = resp.interact_pointer_pos()
                {
                    let to = if d.vertical {
                        (p.x - full.left()) / full.width()
                    } else {
                        (p.y - full.top()) / full.height()
                    };
                    let mut cells = unit.clone();
                    if move_divider(&mut cells, *d, to, if d.vertical { min_x } else { min_y }) {
                        // It moved: keep it lit at its new place.
                        let at = dividers(&cells)
                            .into_iter()
                            .map(|(nd, _)| nd)
                            .filter(|nd| nd.vertical == d.vertical)
                            .min_by(|a, b| (a.at - to).abs().total_cmp(&(b.at - to).abs()));
                        self.multi.dragging = at;
                        self.multi.cells = Some(cells);
                        self.multi.changed += 1;
                        ui.ctx().request_repaint();
                    }
                }
                if resp.drag_stopped() {
                    self.multi.dragging = None;
                }
            }
            if lit {
                for span in spans {
                    let r = edge_rect(d, *span);
                    let c = r.center();
                    let line = Stroke::new(2.0, t.accent.gamma_multiply(0.75));
                    if d.vertical {
                        ui.painter().vline(c.x, r.y_range(), line);
                    } else {
                        ui.painter().hline(r.x_range(), c.y, line);
                    }
                }
            }
        }
        self.sync_views(over);
        self.grid_was_drawn(ui, full);
    }

    /// For a picture of the charts (the active one's own window has its own).
    fn grid_was_drawn(&mut self, ui: &Ui, full: Rect) {
        if !self.active_in_window() {
            self.charts_were_drawn(ui.painter(), full);
        }
    }

    fn chart_cell(&mut self, ui: &mut Ui, t: &Theme, rect: Rect, _i: usize) {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        self.chart_area_in(&mut child, t);
        self.max_button(&mut child, t, rect);
    }

    /// The chart's own maximize button, at its top right (as on TradingView):
    /// there while the pointer is on the chart, and while one fills the area.
    fn max_button(&mut self, ui: &mut Ui, t: &Theme, cell: Rect) {
        let plot = self.chart_ui.main_rect;
        if self.grid_count() <= 1 || !plot.is_positive() || self.modal.is_some() {
            return;
        }
        let alone = self.multi.maximized.is_some();
        let hovered = !self.desks.beneath && ui.ctx().pointer_hover_pos().is_some_and(|p| cell.contains(p));
        if !alone && !hovered {
            return;
        }
        let mut r = Rect::from_min_size(pos2(plot.right() - 30.0, cell.top() + 6.0), vec2(24.0, 24.0));
        // The favourite drawings bar takes that corner too: step aside.
        let bar = self.favbar.at.bar;
        if bar.is_positive() && r.intersects(bar) {
            r = if bar.width() >= bar.height() {
                r.translate(vec2(0.0, bar.bottom() + 6.0 - r.top()))
            } else {
                r.translate(vec2(bar.left() - 6.0 - r.right(), 0.0))
            };
        }
        if !cell.contains_rect(r) {
            return;
        }
        let (icon, tip) = if alone {
            (ph::ARROWS_IN, tr("Show all charts"))
        } else {
            (ph::ARROWS_OUT, tr("Maximize this chart"))
        };
        let resp = ui.interact(r, egui::Id::new(("chart-maximize", self.chart.id)), Sense::click());
        if crate::widgets::tool_button_look(ui, t, resp, icon, tip, false).clicked() {
            self.toggle_maximized();
        }
    }

    /// Time and date-range sync. A chart leads when its own view moves
    /// (dragged, scrolled, zoomed, keys, Go to date): the one under the
    /// pointer first, then the active one. Pointing at a chart moves nothing,
    /// and neither does a new bar coming in. A resize, or a chart's bars
    /// coming in, pushes the active chart's view again.
    fn sync_views(&mut self, over: Option<usize>) {
        let s = self.multi.sync;
        let now: Vec<(f64, f32, usize)> = (0..self.chart_count())
            .map(|i| {
                self.with_slot(i, |a| (a.chart.view.right, a.chart.view.bar_w, a.chart.bars.len()))
                    .unwrap_or((0.0, 0.0, 0))
            })
            .collect();
        let seen = std::mem::replace(&mut self.multi.seen, now.clone());
        let synced = std::mem::take(&mut self.multi.synced);
        if !(s.time || s.date_range) {
            return;
        }
        let moved = |i: usize| {
            !synced.contains(&i)
                && seen
                    .get(i)
                    .zip(now.get(i))
                    .is_some_and(|(a, b)| a.2 == b.2 && (a.0 != b.0 || a.1 != b.1))
        };
        let widths: Vec<(u32, bool)> = (0..self.chart_count())
            .map(|i| {
                self.with_slot(i, |a| (a.chart_ui.main_rect.width() as u32, !a.chart.bars.is_empty()))
                    .unwrap_or((0, false))
            })
            .collect();
        // The chart under the pointer, then the active one, then any other
        // that moved: a window's chart scrolled without focus (issue #100).
        let lead = match over
            .into_iter()
            .chain([self.active])
            .chain(0..self.chart_count())
            .find(|&i| moved(i))
        {
            Some(i) => i,
            None if self.multi.last_view.as_ref() != Some(&widths) => self.active,
            None => return,
        };
        self.multi.last_view = Some(widths);
        let Some((right_t, span_t)) = self
            .with_slot(lead, |a| view_times(&a.chart, a.chart_ui.main_rect.width()))
            .flatten()
        else {
            return;
        };
        for i in 0..self.chart_count() {
            if i == lead {
                continue;
            }
            let wrote = self.with_slot(i, |a| {
                let c = &mut a.chart;
                if c.bars.is_empty() {
                    return None;
                }
                let right = match c.tf.millis() {
                    Some(step) => index_at(&c.bars, step, right_t),
                    // Months: the candle holding that time (no date range).
                    None if !s.date_range => c.crosshair_index(right_t)?,
                    None => return None,
                };
                if s.date_range {
                    let step = c.tf.millis()?;
                    let left = index_at(&c.bars, step, right_t - span_t);
                    let bars = (right - left).max(5.0);
                    let width = a.chart_ui.main_rect.width().max(100.0);
                    c.view.bar_w = (width / bars as f32).clamp(0.4, 80.0);
                }
                c.view.right = right;
                Some((c.view.right, c.view.bar_w, c.bars.len()))
            });
            if let Some(Some(v)) = wrote {
                self.multi.synced.push(i);
                if let Some(slot) = self.multi.seen.get_mut(i) {
                    *slot = v;
                }
            }
        }
    }

    /// The "Select layout" menu: grid choices drawn as little diagrams and
    /// what to sync.
    pub(crate) fn grid_menu(&mut self, ui: &mut Ui, t: &Theme) {
        ui.set_min_width(250.0);
        // Opened again: cells grown before are no longer the menu's to change.
        let pass = ui.ctx().cumulative_pass_nr();
        if pass > self.multi.menu_pass + 1 {
            self.multi.fresh.clear();
        }
        self.multi.menu_pass = pass;
        crate::widgets::menu_heading(ui, t, tr("CHARTS IN THIS WINDOW"));
        let per_row = 5;
        for row in Grid::ALL.chunks(per_row) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for g in row {
                    let (r, resp) = ui.allocate_exact_size(vec2(42.0, 32.0), Sense::click());
                    let on = self.multi.grid == *g;
                    let hov = crate::motion::toggle(ui.ctx(), resp.id, resp.hovered(), crate::motion::MICRO);
                    let p = ui.painter();
                    if on {
                        p.rect_filled(r, CornerRadius::same(6), t.accent_soft());
                    } else {
                        p.rect_filled(r, CornerRadius::same(6), crate::motion::with_alpha(t.hover_wash(), hov));
                    }
                    let inner = r.shrink2(vec2(8.0, 7.0));
                    let col = if on { t.accent } else { t.text2 };
                    for c in g.cells(inner) {
                        p.rect_stroke(
                            c.shrink(0.5),
                            CornerRadius::same(1),
                            Stroke::new(1.0, col),
                            egui::StrokeKind::Inside,
                        );
                    }
                    let resp = resp.tip(match g.count() {
                        1 => tr("1 chart").to_string(),
                        n => trf!("{n} charts"),
                    });
                    if resp.clicked() {
                        self.set_grid(*g);
                    }
                }
            });
        }
        crate::widgets::menu_rule(ui, t);
        if crate::widgets::menu_item(
            ui,
            t,
            Some(ph::ARROW_SQUARE_OUT),
            tr("Open chart in new window"),
            "",
            false,
        )
        .clicked()
        {
            self.open_chart_window();
            ui.close();
        }
        if self.grid_count() > 1 {
            crate::widgets::menu_rule(ui, t);
            let alone = self.multi.maximized.is_some();
            let (icon, label) = if alone {
                (ph::ARROWS_IN, tr("Show all charts"))
            } else {
                (ph::ARROWS_OUT, tr("Maximize this chart"))
            };
            let hint = crate::keys::Chord::parse("Alt Enter")
                .map(|c| c.label())
                .unwrap_or_default();
            if crate::widgets::menu_item(ui, t, Some(icon), label, &hint, false).clicked() {
                self.toggle_maximized();
            }
            if self.multi.cells.is_some()
                && crate::widgets::menu_item(
                    ui,
                    t,
                    Some(ph::ARROW_COUNTER_CLOCKWISE),
                    tr("Reset chart sizes"),
                    "",
                    false,
                )
                .clicked()
            {
                self.multi.cells = None;
                self.multi.last_view = None;
                self.multi.changed += 1;
            }
        }
        crate::widgets::menu_rule(ui, t);
        crate::widgets::menu_heading(ui, t, tr("KEEP IN SYNC"));
        let mut s = self.multi.sync;
        crate::widgets::checkbox(ui, &mut s.symbol, tr("Symbol"));
        crate::widgets::checkbox(ui, &mut s.interval, tr("Interval"));
        crate::widgets::checkbox(ui, &mut s.crosshair, tr("Crosshair"));
        crate::widgets::checkbox(ui, &mut s.time, tr("Time"));
        crate::widgets::checkbox(ui, &mut s.date_range, tr("Date range"));
        self.set_sync(s);
        crate::widgets::menu_rule(ui, t);
        crate::widgets::menu_heading(ui, t, tr("NEW CHARTS"));
        let mut choice = self.layout.new_chart;
        let mut copy_clicked = false;
        for (mode, label) in [
            (NewChart::CopyActive, tr("Copy this chart")),
            (NewChart::Blank, tr("Blank chart")),
        ] {
            if crate::widgets::menu_item(ui, t, None, label, "", choice == mode).clicked() {
                choice = mode;
                copy_clicked = copy_clicked || mode == NewChart::CopyActive;
            }
        }
        if choice != self.layout.new_chart {
            self.layout.new_chart = choice;
            self.multi.changed += 1;
        }
        // Picking Copy is a fresh instruction even when it was already the
        // selected mode: cells grown while this menu is open, still as they
        // started, take the active chart now.
        if copy_clicked {
            self.copy_into_fresh_cells();
        }
        let _ = ph::LAYOUT;
    }
}

/// The chart's right-edge time and the time span across its plot, `width`
/// pixels wide (its own, so the others show the same dates).
fn view_times(c: &Chart, width: f32) -> Option<(i64, i64)> {
    let step = c.tf.millis()?;
    if c.bars.is_empty() {
        return None;
    }
    let t_at = |i: f64| {
        let n = c.bars.len() as f64;
        let last = n - 1.0;
        if i <= 0.0 {
            c.bars[0].time + (i * step as f64) as i64
        } else if i >= last {
            c.bars[c.bars.len() - 1].time + ((i - last) * step as f64) as i64
        } else {
            let k = i.floor() as usize;
            let f = i - k as f64;
            let (a, b) = (c.bars[k].time, c.bars[k + 1].time);
            a + ((b - a) as f64 * f) as i64
        }
    };
    let width = if width > 1.0 { width as f64 } else { 800.0 };
    let bars = width / c.view.bar_w as f64;
    let right = t_at(c.view.right);
    Some((right, right - t_at(c.view.right - bars)))
}

/// The fractional bar index of time `t` (extrapolated past the ends).
pub fn index_at(bars: &[opentern_core::Bar], step: i64, t: i64) -> f64 {
    if bars.is_empty() {
        return 0.0;
    }
    let step = step.max(1) as f64;
    let last = bars.len() - 1;
    if t <= bars[0].time {
        return (t - bars[0].time) as f64 / step;
    }
    if t >= bars[last].time {
        return last as f64 + (t - bars[last].time) as f64 / step;
    }
    match bars.binary_search_by_key(&t, |b| b.time) {
        Ok(i) => i as f64,
        Err(i) => {
            let (a, b) = (bars[i - 1].time, bars[i].time);
            (i - 1) as f64 + (t - a) as f64 / (b - a).max(1) as f64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crosshair_contains_time_across_fixed_and_calendar_intervals() {
        let sym = opentern_core::starter_watchlist().remove(0);
        let start = "2024-01-01T00:00:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond();
        let intervals = [
            "1s", "5s", "30s", "1m", "3m", "45m", "75m", "90m", "1h", "6h", "8h", "12h", "1D", "2D", "3D", "1W", "2W",
            "1M", "2M", "3M", "6M", "12M",
        ];
        for tf in intervals {
            let mut c = Chart::new(1, sym.clone(), opentern_core::Timeframe::parse(tf).unwrap());
            c.bars.push(opentern_core::Bar {
                time: start,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 1.0,
                quote_volume: None,
            });
            for i in 1..8 {
                let time = c.slot_time(i).unwrap();
                c.bars.push(opentern_core::Bar { time, ..c.bars[0] });
            }
            for i in 0..10 {
                let open = c.slot_time(i).unwrap();
                let next = c.slot_time(i + 1).unwrap();
                for time in [open, open + (next - open) / 2, next - 1] {
                    assert_eq!(c.crosshair_index(time), Some(i as f64), "{tf}, slot {i}, time {time}");
                }
                assert_eq!(c.crosshair_index(next), Some((i + 1) as f64), "{tf}, boundary {i}");
            }
            assert_eq!(c.crosshair_index(start - 1), Some(-1.0), "{tf}, before history");
        }
    }

    #[test]
    fn december_crosshair_stays_in_its_month_and_quarter() {
        let stamp = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let sym = opentern_core::starter_watchlist().remove(0);
        for (tf, opens) in [
            (
                "1M",
                vec!["2026-10-01T00:00:00Z", "2026-11-01T00:00:00Z", "2026-12-01T00:00:00Z"],
            ),
            (
                "3M",
                vec!["2026-04-01T00:00:00Z", "2026-07-01T00:00:00Z", "2026-10-01T00:00:00Z"],
            ),
        ] {
            let mut c = Chart::new(1, sym.clone(), opentern_core::Timeframe::parse(tf).unwrap());
            c.bars = opens
                .iter()
                .map(|s| opentern_core::Bar {
                    time: stamp(s),
                    open: 1.0,
                    high: 1.0,
                    low: 1.0,
                    close: 1.0,
                    volume: 1.0,
                    quote_volume: None,
                })
                .collect();
            for time in ["2026-12-01T00:00:00Z", "2026-12-11T18:00:00Z", "2026-12-31T18:00:00Z"] {
                assert_eq!(c.crosshair_index(stamp(time)), Some(2.0), "{tf}: {time}");
            }
            assert_eq!(c.crosshair_index(stamp("2027-01-01T00:00:00Z")), Some(3.0));
            // Before the final loaded bar: containing, never nearest.
            assert_eq!(
                c.crosshair_index(stamp("2026-09-30T18:00:00Z")),
                Some(if tf == "1M" { -1.0 } else { 1.0 })
            );
        }
    }

    #[test]
    fn hovering_and_leaving_charts_never_navigates_their_views() {
        let mut d = crate::drive::Driver::new("multi-time-hover-no-navigation");
        d.app.set_grid(Grid::TwoCols);
        d.app.multi.sync.time = false;
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        d.app.with_slot(0, |a| a.chart.view.right = 300.0);
        d.app.with_slot(1, |a| a.chart.view.right = 300.0);
        d.frame(vec![]);
        let before: Vec<_> = (0..2)
            .map(|i| {
                d.app
                    .with_slot(i, |a| (a.chart.view.right, a.chart.view.bar_w))
                    .unwrap()
            })
            .collect();
        d.app.multi.sync.time = true;
        let full = d.app.grid_rect;
        for p in [
            pos2(full.left() + full.width() * 0.25, full.center().y),
            pos2(full.left() + full.width() * 0.75, full.center().y),
            pos2(full.right() + 10.0, full.center().y),
            pos2(full.left() + full.width() * 0.25, full.center().y),
        ] {
            d.move_to(p);
            d.frame(vec![]);
            for (i, expected) in before.iter().enumerate() {
                assert_eq!(
                    d.app.with_slot(i, |a| (a.chart.view.right, a.chart.view.bar_w)),
                    Some(*expected)
                );
            }
        }
    }

    #[test]
    fn dragging_one_chart_moves_the_other_and_pointing_does_not() {
        let mut d = crate::drive::Driver::new("multi-time-drag-follows");
        d.app.set_grid(Grid::TwoCols);
        d.app.multi.sync.time = true;
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        d.app.each_chart(|a| {
            a.close_chart_data();
            a.chart.id = crate::chart::new_session_id();
        });
        let bars = d.app.chart.bars.clone();
        d.app.with_slot(1, |a| a.chart.bars = bars.clone());
        d.app.with_slot(0, |a| a.chart.view.right = 300.0);
        d.frame(vec![]);
        let right = |d: &mut crate::drive::Driver, i| d.app.with_slot(i, |a| a.chart.view.right).unwrap();
        assert!(
            (right(&mut d, 1) - 300.0).abs() < 1e-6,
            "the active chart's move is pushed"
        );
        // Pointing at the other chart moves nothing.
        let other = d.app.with_slot(1, |a| a.chart_ui.main_rect.center()).unwrap();
        d.move_to(other);
        d.frame(vec![]);
        assert!((right(&mut d, 0) - 300.0).abs() < 1e-6);
        assert!((right(&mut d, 1) - 300.0).abs() < 1e-6);
        // Dragging it moves both, by the same bars.
        d.drag(other, other + vec2(120.0, 0.0));
        d.frame(vec![]);
        let (a, b) = (right(&mut d, 0), right(&mut d, 1));
        assert!(b < 300.0, "the dragged chart moved");
        assert!((a - b).abs() < 1e-6, "the other followed: {a} vs {b}");
        // And nothing drifts afterwards.
        for _ in 0..5 {
            d.frame(vec![]);
        }
        assert!((right(&mut d, 0) - a).abs() < 1e-6);
        assert!((right(&mut d, 1) - b).abs() < 1e-6);
    }

    /// Issue #100: a drawing just placed (still selected, so its save waits)
    /// on one of two charts of a symbol survives switching to the other
    /// chart at once: it shows there and stays in the layout.
    #[test]
    fn a_fresh_drawing_survives_switching_charts_on_its_symbol() {
        use crate::chart::draw::Tool;
        let mut d = crate::drive::Driver::new("multi-drawing-switch-same-symbol");
        d.app.set_grid(Grid::TwoCols);
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        let sym = d.app.chart.symbol.clone();
        assert_eq!(d.app.with_slot(1, |a| a.chart.symbol.id.clone()).unwrap(), sym.id);
        d.pick(Tool::HorizontalLine);
        d.click(d.at(0.5, 0.5));
        d.frame(vec![]);
        assert_eq!(d.app.chart.drawings.len(), 1);
        assert!(d.app.chart_ui.draw.selected.is_some());
        // Held back: the other chart hasn't got it yet.
        assert_eq!(d.app.with_slot(1, |a| a.chart.drawings.len()).unwrap(), 0);
        d.app.activate(1);
        for _ in 0..3 {
            d.frame(vec![]);
        }
        assert_eq!(d.app.active, 1);
        assert_eq!(d.app.chart.drawings.len(), 1, "the chart switched to shows it");
        assert_eq!(
            d.app.drawings_now().get(&sym.id).map(Vec::len),
            Some(1),
            "the layout keeps it"
        );
    }

    #[test]
    fn arrows_step_to_the_chart_that_way() {
        // 2×2: 0 1 / 2 3.
        let c = Grid::Four.unit_cells();
        assert_eq!(neighbour(&c, 0, 1, 0), Some(1));
        assert_eq!(neighbour(&c, 0, 0, 1), Some(2));
        assert_eq!(neighbour(&c, 3, 0, -1), Some(1));
        assert_eq!(neighbour(&c, 3, -1, 0), Some(2));
        assert_eq!(neighbour(&c, 1, 1, 0), Some(0), "wraps round");
        assert_eq!(neighbour(&c, 2, 0, 1), Some(0));
        // A big chart at the left and three stacked at the right.
        let c = Grid::BigLeftThree.unit_cells();
        assert_eq!(neighbour(&c, 0, 1, 0), Some(2), "the one level with its middle");
        assert_eq!(neighbour(&c, 3, -1, 0), Some(0));
        assert_eq!(neighbour(&c, 1, 0, 1), Some(2));
        assert_eq!(neighbour(&c, 0, 0, 1), None, "nothing above or below the big one");
        // Two side by side: up and down go nowhere.
        assert_eq!(neighbour(&Grid::TwoCols.unit_cells(), 0, 0, 1), None);
    }

    #[test]
    fn dividers_move_and_keep_the_grid_tiled() {
        let mut cells = Grid::Four.unit_cells();
        let ds = dividers(&cells);
        assert_eq!(ds.len(), 2, "one across, one down: {ds:?}");
        let down = ds.iter().find(|(d, _)| d.vertical).unwrap().0;
        assert!(move_divider(&mut cells, down, 0.7, 0.1));
        assert!(cells_fit(&cells, 4));
        assert_eq!(cells[0][2], 0.7);
        assert_eq!(cells[3][0], 0.7, "both rows move together");
        let down = Divider {
            vertical: true,
            at: 0.7,
        };
        assert!(move_divider(&mut cells, down, 0.99, 0.1));
        assert!(
            (cells[1][2] - cells[1][0] - 0.1).abs() < 1e-4,
            "stops at the smallest size"
        );
        assert!(!cells_fit(&cells[..3], 4));
        let mut bad = cells.clone();
        bad[0][2] = 0.2;
        assert!(!cells_fit(&bad, 4), "a gap");
    }

    #[test]
    fn grids_have_their_counts_and_fill_the_area() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0));
        for g in Grid::ALL {
            let cells = g.cells(r);
            assert_eq!(cells.len(), g.count());
            let area: f32 = cells.iter().map(|c| c.area()).sum();
            assert!(area > r.area() * 0.98 && area <= r.area() + 1.0, "{g:?}");
        }
        let counts: Vec<usize> = Grid::ALL.iter().map(|g| g.count()).collect();
        for n in 1..=8 {
            assert!(counts.contains(&n), "no grid with {n} charts");
        }
    }

    #[test]
    fn old_single_chart_layouts_still_load() {
        let sym = opentern_core::starter_watchlist().remove(0);
        let c = Chart::new(1, sym, opentern_core::Timeframe::parse("1h").unwrap());
        let old = serde_json::to_string(&c.state()).unwrap();
        let l = LayoutState::parse(&old).unwrap();
        assert_eq!(l.charts.len(), 1);
        assert_eq!(l.grid, Grid::One);
    }
}
