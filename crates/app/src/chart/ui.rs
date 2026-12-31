//! The chart widget: lays out panes and scales, handles pan and zoom, and
//! paints series, studies, crosshair, legend and scale labels, the way
//! TradingView arranges them.

use super::input_markers::InputMarkers;
use super::paint::{self, Curve, XMap, YMap, band_quad, polyline, rect_mesh, snap, styled_hline, styled_vline};
use super::scale;
use super::scripted::Which;
use super::style::{ChartStyle, Palette, SeriesKind, c32, solid};
use super::{Chart, CompareMode, PaneScale, StudyView};
use crate::claude::cursor::{self, Place, Spot};
use crate::format;
use crate::i18n::{date, tr, trc, trf, trm};
use crate::icons::ph;
use crate::motion;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use egui::epaint::Mesh;
use egui::{Align2, Color32, CornerRadius, FontId, Id, Painter, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use opentern_core::Bar;
use opentern_data::Status;
use opentern_series::study::{Display, FillBetween, Format, LineStyle, Location, Placement, PlotStyle};

pub(crate) const TIME_AXIS_H: f32 = 28.0;
const DIVIDER: f32 = 1.0;
const LEGEND_ROW: f32 = 20.0;

/// What the chart asks the app to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    StudySettings(u64),
    SelectStudy(u64),
    ConfirmStudyInputs,
    RemoveStudy(u64),
    StudyMenu(u64, Pos2),
    /// The legend's code button: open the study's source in the editor.
    StudySource(u64),
    /// The options of a compared symbol (its "…" button, or a right-click
    /// on its legend row or price scale).
    CompareMenu(usize, Pos2),
    MoreHistory,
    RemoveCompare(usize),
    /// Chart trading: a paper order's line was dragged to a new price.
    PaperMove(u64, f64),
    PaperCancel(u64),
    /// The × on the position's line.
    PaperClose,
    /// The "+" beside the crosshair's price label: a menu to add an alert
    /// or a horizontal line at `price` (`text` as the scale shows it),
    /// with its top-right corner at the position.
    PriceMenu {
        price: f64,
        text: String,
        pos: Pos2,
    },
    /// A blank chart's "Pick a symbol" button.
    PickSymbol,
    /// The chart was right-clicked: its menu at `pos`, with the price there
    /// (on the main pane; none on a lower one).
    ChartMenu {
        pos: Pos2,
        price: Option<f64>,
    },
    /// A drawing was right-clicked: its menu at `pos`. `inside` its shape
    /// (not on a line of it) the chart's own menu is offered too, with the
    /// price there.
    DrawingMenu {
        id: u64,
        pos: Pos2,
        inside: bool,
        price: Option<f64>,
    },
    /// An alert line was right-clicked: its menu at the position.
    AlertMenu(i64, Pos2),
    /// An alert line (the alert, which of its conditions) was dragged to a
    /// new price.
    MoveAlert((i64, usize), f64),
    /// A pane's price scale was right-clicked: its menu (auto and log; the
    /// price chart's has price chart only, percent and scale settings too).
    ScaleMenu(u64, Pos2),
    /// An alert's tag on the price scale was clicked: edit that alert.
    EditAlert(i64),
    /// A pane's legend had no room for all its indicators: its "N more"
    /// opens the Object tree, which lists them all.
    ObjectTree,
    /// The interval in the legend's title was clicked: the intervals menu,
    /// under the interval's rect.
    IntervalMenu(Rect),
}

/// The space on each side of a "·" in the legend's title, wider than a
/// space so the interval's wash (`TITLE_WASH_X` past its text) keeps a few
/// points clear of the dots beside it.
const TITLE_GAP: f32 = 7.0;
/// How far the interval's wash reaches past its text on each side.
const TITLE_WASH_X: f32 = 3.0;

/// Which chart's legend interval has its menu open (`App::interval_menu`),
/// so its wash stays while it is.
pub fn set_interval_menu_open(ctx: &egui::Context, chart: Option<u64>) {
    let id = Id::new("legend-tf-open");
    if ctx.data(|d| d.get_temp::<Option<u64>>(id)).flatten() != chart {
        ctx.data_mut(|d| d.insert_temp(id, chart));
        ctx.request_repaint();
    }
}

fn interval_menu_open(ctx: &egui::Context) -> Option<u64> {
    ctx.data(|d| d.get_temp::<Option<u64>>(Id::new("legend-tf-open")))
        .flatten()
}

/// Interaction state that isn't worth saving.
pub struct ChartUi {
    pub draw: super::drawing_ui::DrawUi,
    /// A mouse button for a shortcut, clicked on the chart (`App::shortcuts`).
    pub(crate) click: Option<crate::keys::Click>,
    pub(crate) input_markers: InputMarkers,
    /// Where the main pane was last frame (the drawing toolbar sits on it).
    pub main_rect: Rect,
    /// The main pane's price scale as last drawn, and the chart (symbol and
    /// interval) it was for: where drawings are on screen, between frames.
    pub(crate) main_y: Option<(String, opentern_core::Timeframe, YMap)>,
    /// The bar under the crosshair (for the data window).
    pub hover_index: Option<usize>,
    /// Which pane a scale drag started on.
    scale_drag: Option<usize>,
    /// The time axis being dragged: the bar width and the pointer's x
    /// when it started.
    time_drag: Option<(f32, f32)>,
    divider_drag: Option<usize>,
    /// Another chart's crosshair to mirror (multi-chart sync): its time, and
    /// the price under it when that chart showed one.
    pub sync_cross: Option<(i64, Option<f64>)>,
    /// The time under this chart's crosshair, if the pointer is on it.
    pub hover_time: Option<i64>,
    /// The price under it, when the pointer is on the price pane.
    pub hover_price: Option<f64>,
    /// Seasonality's numbers, until the bars change.
    pub season: super::profile::SeasonCache,
    /// A paper order being dragged: (order, price under the pointer).
    pub paper_drag: Option<(u64, f64)>,
    /// The price the "+" menu is open at: its crosshair line stays while
    /// the menu is up (the chart takes no pointer then).
    pub pinned_price: Option<f64>,
    /// An alert line being dragged: (alert, price under the pointer).
    pub alert_drag: Option<((i64, usize), f64)>,
    /// The alerts' price tags as last painted, to right-click or drag.
    pub alert_tags: Vec<((i64, usize), Rect)>,
    /// Autoscale's last ranges with candles on screen, per pane, for the
    /// chart (symbol and interval) they were for: out in the empty future
    /// the price scale holds still on them.
    held_ranges: (String, Vec<(u64, f64, f64)>),
}

impl Default for ChartUi {
    fn default() -> Self {
        ChartUi {
            draw: Default::default(),
            click: None,
            input_markers: Default::default(),
            main_rect: Rect::NOTHING,
            main_y: None,
            hover_index: None,
            scale_drag: None,
            time_drag: None,
            divider_drag: None,
            sync_cross: None,
            hover_time: None,
            hover_price: None,
            season: Default::default(),
            paper_drag: None,
            pinned_price: None,
            alert_drag: None,
            alert_tags: Vec::new(),
            held_ranges: Default::default(),
        }
    }
}

/// One pane's place on screen and value range this frame.
pub(super) struct PaneGeo {
    pub(super) rect: Rect,
    pub(super) y: YMap,
    /// Decimals (or volume style) for this pane's labels.
    pub(super) format: Format,
    /// Base value for percent mode (main pane only).
    pub(super) pct_base: Option<f64>,
}

/// What's left of the last bar, for the countdown by the last price: only
/// while it can still change, or while the next one is due.
fn countdown_left(chart: &Chart) -> Option<i64> {
    if !chart.style.countdown || chart.status != Status::Live || chart.style.kind.time_free() {
        return None;
    }
    let b = chart.bars.last()?;
    let now = jiff::Timestamp::now().as_millisecond();
    crate::strategy::countdown_at(&chart.symbol, chart.tf, b.time, chart.shows_ext(), now)
}

/// How long until a countdown showing `left` ms (whole seconds, rounded
/// down) shows the next second, a few ms past so it has turned over.
/// A label on the price scale: its height, text, colour, a second line
/// (the countdown) and the alert it belongs to (right-click it).
type ScaleTag = (f32, String, Color32, Option<String>, Option<(i64, usize)>);

/// A rounded rectangle filled top to bottom from `top` to `bottom` (a fan
/// of triangles from its middle, each corner its own arc).
fn rounded_gradient(r: Rect, radius: f32, top: Color32, bottom: Color32) -> egui::Shape {
    let radius = radius.min(r.height() / 2.0).min(r.width() / 2.0);
    let mut pts = Vec::new();
    // Corners clockwise from the top left, each a quarter circle.
    let corners = [
        (pos2(r.left() + radius, r.top() + radius), std::f32::consts::PI),
        (pos2(r.right() - radius, r.top() + radius), 1.5 * std::f32::consts::PI),
        (pos2(r.right() - radius, r.bottom() - radius), 0.0),
        (pos2(r.left() + radius, r.bottom() - radius), 0.5 * std::f32::consts::PI),
    ];
    for (c, start) in corners {
        for k in 0..=8 {
            let a = start + std::f32::consts::FRAC_PI_2 * k as f32 / 8.0;
            pts.push(c + vec2(a.cos(), a.sin()) * radius);
        }
    }
    let colour = |p: Pos2| top.lerp_to_gamma(bottom, ((p.y - r.top()) / r.height()).clamp(0.0, 1.0));
    let mut mesh = egui::Mesh::default();
    let mid = r.center();
    mesh.colored_vertex(mid, colour(mid));
    for p in &pts {
        mesh.colored_vertex(*p, colour(*p));
    }
    let n = pts.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    egui::Shape::mesh(mesh)
}

fn next_second(left: i64) -> std::time::Duration {
    std::time::Duration::from_millis(left.rem_euclid(1000) as u64 + 5)
}

/// Where the crosshair's "+" sits: at the pointer's height, against the
/// price scale inside the main pane.
fn plus_rect(pane: Rect, y: f32) -> Rect {
    // Small, so it stays out of the way of the bars.
    const S: f32 = 18.0;
    let y = y.min(pane.bottom() - S / 2.0).max(pane.top() + S / 2.0);
    Rect::from_min_size(pos2(pane.right() - S - 3.0, y - S / 2.0), vec2(S, S))
}

fn zoom_price(scale: &mut PaneScale, log: bool, factor: f64) {
    let curve = Curve::of(log, scale.lo, scale.hi);
    let (lo, hi) = (curve.t(scale.lo), curve.t(scale.hi));
    let mid = (lo + hi) / 2.0;
    let half = (hi - lo) / 2.0 * factor;
    let (lo, hi) = (mid - half, mid + half);
    (scale.auto, scale.fit) = (false, false);
    (scale.lo, scale.hi) = (curve.inv(lo), curve.inv(hi));
}

pub(super) fn value_format(chart: &Chart, f: Format) -> impl Fn(f64) -> String {
    let p = chart.precision();
    let market = format::market_of(&chart.symbol);
    move |v: f64| match f {
        Format::Price => format::price(v, p),
        Format::Fixed(d) => format::price(v, d as usize),
        Format::Percent(d) => format::plot_percent(v, d as usize),
        Format::Volume => format::big(v, market),
    }
}

/// Values of a study plot at screen bars `first..=last`, accounting for
/// its offset. Yields (screen index, value, colour index).
/// A point's colour: from the plot's palette (editable in the Style tab),
/// or computed by a script.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Col {
    Pal(u8),
    Raw(u32),
}

fn plot_points<'a>(
    s: &'a StudyView,
    p: usize,
    first: usize,
    last: usize,
    n: usize,
) -> impl Iterator<Item = (usize, f64, Col)> + 'a {
    let off = s.inst.plot_offset(p);
    let vals = &s.inst.out.plots[p];
    let cols = &s.inst.out.colors[p];
    let raw = s.inst.out.raw.get(p);
    // Just after a switch the chart can have more bars than the study's
    // last run had (a test panicked here under load, Dec 2026).
    let n = n.min(vals.len());
    // Screen index j shows source index j - off; future bars (offset > 0)
    // can extend past the last real bar.
    let shift = off.max(0) as usize;
    let end = last.saturating_add(shift);
    (first.max(shift)..=end).filter_map(move |j| {
        let src = i64::try_from(j).ok()?.checked_sub(off)?;
        if src < 0 || src as usize >= n {
            return None;
        }
        let i = src as usize;
        let v = vals[i];
        let col = match raw.and_then(|r| r.get(i)).copied().unwrap_or(0) {
            0 => Col::Pal(cols.get(i).copied().unwrap_or(0)),
            c => Col::Raw(c),
        };
        v.is_finite().then_some((j, v, col))
    })
}

fn visible_plot_points(
    s: &StudyView,
    plot: usize,
    first: usize,
    last: usize,
    len: usize,
) -> impl Iterator<Item = (usize, f64, Col)> + '_ {
    plot_points(s, plot, first, last, len).filter(move |(j, _, _)| s.plot_source(plot, *j, len).is_some())
}

fn auxiliary(s: &StudyView, plot: usize, src: usize, channel: usize) -> Option<Color32> {
    let color = s.inst.out.auxiliary.get(plot)?.as_ref()?.get(src)?[channel];
    (color != 0).then(|| c32(opentern_series::Rgba(color)))
}

fn ohlc(s: &StudyView, plot: usize, src: usize) -> Option<[f64; 4]> {
    let values = [0, 1, 2, 3].map(|part| {
        s.inst
            .out
            .plots
            .get(plot + part)
            .and_then(|values| values.get(src))
            .copied()
            .unwrap_or(f64::NAN)
    });
    values.iter().all(|v| v.is_finite()).then_some(values)
}

fn tracked_source(s: &StudyView, plot: usize, n: usize) -> Option<usize> {
    let spec = s.inst.plot_spec(plot);
    if !spec.options.as_ref().is_some_and(|options| options.trackprice) {
        return None;
    }
    (0..n)
        .rev()
        .take_while(|&src| spec.shows_source(src, n, &s.inst.inputs))
        .find(|&src| s.inst.out.plots[plot].get(src).is_some_and(|v| v.is_finite()))
}

fn autoscale_plot(
    s: &StudyView,
    plot: usize,
    pane: u64,
    first: usize,
    last: usize,
    len: usize,
    mut grow: impl FnMut(f64),
) {
    let spec = s.inst.plot_spec(plot);
    if spec.pane(s.pane) != pane || !s.plot_shown(plot, Display::PANE) {
        return;
    }
    let style = s.look.plots[plot].style(spec);
    if style == PlotStyle::Hidden || spec.style.colors_only() {
        return;
    }
    // Shapes away from the price don't stretch the scale.
    if spec.style == PlotStyle::Shape
        && spec
            .shape
            .as_ref()
            .is_none_or(|shape| shape.location != Location::Absolute)
    {
        return;
    }
    if matches!(style, PlotStyle::Area | PlotStyle::Columns | PlotStyle::Histogram) {
        grow(spec.base);
    }
    if let Some(src) = tracked_source(s, plot, len) {
        grow(s.inst.out.plots[plot][src]);
    }
    for (j, v, _) in visible_plot_points(s, plot, first, last, len) {
        if matches!(spec.style, PlotStyle::Candle | PlotStyle::OhlcBar) {
            if let Some(values) = s.plot_source(plot, j, len).and_then(|src| ohlc(s, plot, src)) {
                for value in values {
                    grow(value);
                }
            }
        } else {
            grow(v);
        }
    }
}

/// Whether a fill is drawn: the script's `display`, and for an editable
/// one the user's choice too.
fn fill_shown(s: &StudyView, fi: usize) -> bool {
    let resolved = s.inst.fill_visible(fi);
    if s.meta().fills[fi].editable {
        s.look.fills[fi].visible(resolved)
    } else {
        resolved
    }
}

/// A shown fill's plots fit on its pane even when they're hidden
/// themselves, as on TradingView: `display.none` plots that only carry a
/// fill used to leave the pane at 0 to 1, the fill off it (issue #63).
fn autoscale_fill(
    s: &StudyView,
    fi: usize,
    pane: u64,
    first: usize,
    last: usize,
    len: usize,
    mut grow: impl FnMut(f64),
) {
    let FillBetween::Plots(a, b) = s.meta().fills[fi].between else {
        return;
    };
    if fill_pane(s, fi) != Some(pane) || !fill_shown(s, fi) {
        return;
    }
    for plot in [a, b] {
        for (_, v, _) in visible_plot_points(s, plot, first, last, len) {
            grow(v);
        }
    }
}

/// A plot's colour as drawn: its palette entry (as the user coloured
/// it) or the script's own colour that bar. `None` when invisible.
fn look_color(s: &StudyView, plot: usize, c: Col) -> Option<Color32> {
    let colors = &s.look.plots[plot].colors;
    let c = match c {
        Col::Pal(k) => *colors.get(k as usize).or(colors.first())?,
        Col::Raw(r) => opentern_series::Rgba(r),
    };
    (c.0 & 0xFF != 0).then(|| c32(c))
}

/// Background colours of the bars `first..=last` on pane `pane`: a
/// built-in's or another host's single background, and each Pine
/// `bgcolor` layer in order (translucent ones stack, as on TradingView).
#[allow(clippy::too_many_arguments)]
fn draw_bg(p: &Painter, s: &StudyView, pane: u64, x: &XMap, first: usize, last: usize, n: usize, rect: Rect) {
    let mut mesh = Mesh::default();
    let half = x.bar_w / 2.0;
    let band = |mesh: &mut Mesh, j: usize, c: Color32| {
        let cx = x.x(j as f64);
        let r = Rect::from_x_y_ranges((cx - half)..=(cx + half), rect.y_range());
        rect_mesh(mesh, r, c);
    };
    let bg = &s.inst.out.bg;
    if s.pane == pane && !bg.is_empty() {
        let end = last.min(bg.len().saturating_sub(1));
        for (j, &c) in bg.iter().enumerate().take(end + 1).skip(first) {
            if c != 0 {
                band(&mut mesh, j, c32(opentern_series::Rgba(c)));
            }
        }
    }
    for pi in 0..s.meta().plots.len() {
        let spec = s.inst.plot_spec(pi);
        if spec.style != PlotStyle::Background || spec.pane(s.pane) != pane || !s.plot_shown(pi, Display::PANE) {
            continue;
        }
        for (j, _, c) in visible_plot_points(s, pi, first, last, n) {
            if let Some(c) = look_color(s, pi, c) {
                band(&mut mesh, j, c);
            }
        }
    }
    p.add(mesh);
}

/// The colour `barcolor` gives the chart's bar `i`: the last script to set
/// one wins, from any pane (as on TradingView).
fn bar_override(chart: &Chart, i: usize) -> Option<Color32> {
    let n = chart.bars.len();
    let mut out = None;
    for s in chart.studies.iter().filter(|s| s.shown(chart.tf)) {
        if s.pane == 0
            && let Some(c) = s.inst.out.bar.get(i).copied().filter(|c| *c != 0)
        {
            out = Some(c32(opentern_series::Rgba(c)));
        }
        for pi in 0..s.meta().plots.len() {
            if s.inst.plot_spec(pi).style != PlotStyle::BarColor || !s.plot_shown(pi, Display::PANE) {
                continue;
            }
            if let Some((_, _, c)) = visible_plot_points(s, pi, i, i, n).next()
                && let Some(c) = look_color(s, pi, c)
            {
                out = Some(c);
            }
        }
    }
    out
}

fn bar_color(chart: &Chart, i: usize, b: &Bar) -> bool {
    if chart.style.color_on_prev_close && i > 0 {
        b.close >= chart.bars[i - 1].close
    } else {
        b.close >= b.open
    }
}

/// `interactive` is false while a dialog or menu is open over the chart, so
/// scrolling or clicking there never reaches the chart underneath.
pub fn show(
    ui: &mut Ui,
    chart: &mut Chart,
    cui: &mut ChartUi,
    t: &Theme,
    interactive: bool,
    tools: &super::drawing_ui::Tools,
) -> Vec<Action> {
    let Some((old, far)) = cursor::old_look(ui, chart.id) else {
        return show_as(ui, chart, cui, t, interactive, tools, None);
    };
    // The agent is repainting it: all as it was, but for the part its
    // cursor has been over.
    let new = std::mem::replace(&mut chart.style, (*old).clone());
    wear(chart);
    let actions = show_as(ui, chart, cui, t, interactive, tools, Some((&new, far)));
    chart.style = new;
    wear(chart);
    actions
}

/// Volume in the colours of the chart's bars, as `shell.rs` keeps it.
fn wear(chart: &mut Chart) {
    let (up, down) = (chart.style.up_body, chart.style.down_body);
    for s in &mut chart.studies {
        let meta = s.meta();
        s.look.follow_bars(meta, up, down);
    }
}

/// `painted`: a new look, and how far across the chart it is (0–1).
fn show_as(
    ui: &mut Ui,
    chart: &mut Chart,
    cui: &mut ChartUi,
    t: &Theme,
    interactive: bool,
    tools: &super::drawing_ui::Tools,
    painted: Option<(&ChartStyle, f32)>,
) -> Vec<Action> {
    let mut actions = Vec::new();
    chart.replay_drawn(ui.ctx());
    super::agent::Show::tick(chart, ui.ctx(), cui.main_rect.width());
    let now = ui.ctx().input(|i| i.time);
    let full = ui.max_rect();
    let pal = chart.style.palette(t);
    let painter = ui.painter_at(full);
    paint_backdrop(&painter, full, &pal);
    if let Some((style, far)) = painted {
        let to = cui.main_rect.left() + cui.main_rect.width() * far;
        let done = Rect::from_min_max(full.min, pos2(to, full.bottom()));
        paint_backdrop(&ui.painter_at(done), full, &style.palette(t));
    }
    let ppp = ui.ctx().pixels_per_point();
    let scale_font = theme::regular(chart.style.scale_font as f32 - 0.5);
    let small = theme::regular(11.5);

    // ---- layout: price scale width from the widest label it may show
    let prec = chart.precision();
    let widest = chart.bars.iter().rev().take(500).map(|b| b.high).fold(0.0f64, f64::max);
    let sample = format!("{}0", format::price(widest.max(1.0) * 10.0, prec));
    // An alert's tag has its alarm clock in front of the price.
    let sample = if chart.style.alert_tags && !chart.alerts.is_empty() {
        format!("{} {sample}", ph::ALARM)
    } else {
        sample
    };
    let label_w = painter.layout_no_wrap(sample, scale_font.clone(), pal.text).size().x;
    let scale_w = (label_w + 18.0).clamp(56.0, 140.0);
    // Compared symbols on a scale of their own get a column each, right of
    // the main scale (as on TradingView).
    let own: Vec<usize> = chart
        .compares
        .iter()
        .enumerate()
        .filter(|(_, c)| c.visible && c.mode == CompareMode::Scale && !c.shown().is_empty())
        .map(|(i, _)| i)
        .collect();
    let own_w: Vec<f32> = own
        .iter()
        .map(|&i| {
            let c = &chart.compares[i];
            let widest = c.shown().iter().rev().take(500).map(|b| b.high).fold(0.0f64, f64::max);
            let sample = format!("{}0", format::price(widest.max(1.0) * 10.0, c.symbol.precision()));
            let w = painter.layout_no_wrap(sample, scale_font.clone(), pal.text).size().x;
            (w + 18.0).clamp(56.0, 140.0)
        })
        .collect();
    let own_total: f32 = own_w.iter().sum();
    let plot_all = Rect::from_min_max(
        full.min,
        pos2(full.right() - scale_w - own_total, full.bottom() - TIME_AXIS_H),
    );
    let scale_col = Rect::from_min_max(
        pos2(plot_all.right(), full.top()),
        pos2(plot_all.right() + scale_w, plot_all.bottom()),
    );
    let time_axis = Rect::from_min_max(
        pos2(full.left(), plot_all.bottom()),
        pos2(plot_all.right(), full.bottom()),
    );

    if !chart.bars.is_empty() {
        let done = chart.status != Status::Loading;
        chart.fit_range(plot_all.width(), done);
        chart.land(plot_all.width());
    }

    // ---- horizontal map and visible range
    let min_right = (5.0f64).min(chart.last_index().max(0.0));
    let max_right = |chart: &Chart| chart.max_right(plot_all.width());
    chart.view.right = chart.view.right.clamp(min_right, max_right(chart).max(min_right));
    let autos = |chart: &Chart| chart.panes.iter().filter(|p| p.scale.auto).count();
    let was = (chart.view.right, chart.view.bar_w, autos(chart));
    let n = chart.bars.len();
    let x = XMap {
        right: plot_all.right(),
        right_index: chart.view.right,
        bar_w: chart.view.bar_w,
    };
    let first_f = x.index(plot_all.left()).floor();
    let first = first_f.max(0.0) as usize;
    let last = if n == 0 {
        0
    } else {
        (x.index(plot_all.right()).ceil().max(0.0) as usize).min(n - 1)
    };
    if chart.saw_bars(first, last) {
        ui.ctx().request_repaint_after(super::VIEW_RESTS);
    }
    if chart.wants_more(first_f) {
        actions.push(Action::MoreHistory);
    }
    // Scrolled past the newest bar into the empty future: no candles to fit.
    let only_future = n > 0 && first >= n;
    let held_key = format!("{}|{}", chart.symbol.id, chart.tf.label());
    if cui.held_ranges.0 != held_key {
        cui.held_ranges = (held_key, Vec::new());
    }

    // ---- panes
    let total_w: f32 = chart.panes.iter().map(|p| p.weight.max(0.05)).sum();
    let heights = pane_heights(ui.ctx(), chart, plot_all.height(), total_w);
    let mut y = plot_all.top();
    let mut geos: Vec<PaneGeo> = Vec::new();
    let pane_count = chart.panes.len();
    let mut settled: Vec<(usize, super::PaneScale)> = Vec::new();
    // Panes a one-time fit is done for: everything they show is in.
    let mut fitted: Vec<usize> = Vec::new();
    let all_in = chart.all_in();
    for (k, pane) in chart.panes.iter().enumerate() {
        let h = heights[k];
        let bottom = if k + 1 == pane_count { plot_all.bottom() } else { y + h };
        let rect = Rect::from_min_max(pos2(plot_all.left(), y), pos2(plot_all.right(), bottom));
        y = bottom;
        let main = pane.id == 0;
        // Autoscale: everything visible in the pane.
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut grow = |v: f64| {
            if v.is_finite() {
                lo = lo.min(v);
                hi = hi.max(v);
            }
        };
        if main && n > 0 {
            for (_, v) in compare_points(chart, first, last).into_iter().flat_map(|(_, pts)| pts) {
                grow(v);
            }
            // A chart narrower than a bar can have `last` before `first`.
            for b in chart.bars.get(first.min(n - 1)..=last).unwrap_or(&[]) {
                if chart.style.kind.is_line() {
                    grow(b.close);
                } else {
                    grow(b.high);
                    grow(b.low);
                }
            }
            // The Fed's target range behind the Fed funds rate.
            for (_, lo, hi) in target_band(chart, first, last) {
                grow(lo);
                grow(hi);
            }
            // The extended-hours price, while the latest bar shows, so its
            // label stays on the scale.
            if last + 1 >= n
                && chart.style.ext_price_label
                && let Some(e) = chart.extended_beside()
            {
                grow(e.price);
            }
        }
        // A compared symbol in this pane: its highs and lows.
        if n > 0 {
            for c in chart
                .compares
                .iter()
                .filter(|c| c.visible && c.mode == CompareMode::Pane && c.pane == pane.id)
            {
                for bar in chart.bars.iter().take(last + 1).skip(first.min(n - 1)) {
                    if let Some(b) = c.bar_at(bar.time) {
                        grow(b.high);
                        grow(b.low);
                    }
                }
            }
        }
        let mut format = Format::Price;
        let mut first_study = true;
        // Script labels near an edge need room beyond their point, so
        // the margin on that side grows just enough to show them whole:
        // (point, pixels toward higher prices, toward lower ones).
        let invert = main && chart.invert;
        let mut reach: Vec<(f64, f32, f32)> = Vec::new();
        let tm = super::draw::TimeMap {
            bars: &chart.bars,
            step: match chart.bars.as_slice() {
                [.., a, b] => (b.time - a.time).max(1),
                _ => 60_000,
            },
            x: XMap { ..x },
        };
        // "Scale price chart only": the main pane fits the candles (and
        // compared symbols) and leaves its indicators out.
        let price_only = main && chart.style.price_only;
        for s in chart
            .studies
            .iter()
            .filter(|s| !price_only && s.pane == pane.id && s.shown(chart.tf))
        {
            // On the price chart, volume and pane indicators moved there
            // keep scales of their own, their drawings too.
            if main && s.meta().placement != Placement::Overlay {
                // Their `force_overlay` drawings go on the price scale.
                fit_drawings(
                    chart,
                    s,
                    &tm,
                    first,
                    last,
                    main,
                    invert,
                    &mut grow,
                    &mut reach,
                    Which::Overlay,
                );
                continue;
            }
            // An overlay moved into a pane of its own keeps only its own
            // drawings there: its `force_overlay` ones fit the price chart.
            let which = if main { Which::All } else { Which::Own };
            fit_drawings(chart, s, &tm, first, last, main, invert, &mut grow, &mut reach, which);
            // Volume in a pane of its own stands on zero.
            if s.meta().placement == Placement::Bottom {
                grow(0.0);
            }
            if !main && first_study {
                format = s.meta().format;
                first_study = false;
            }
            if s.meta().id == "seasonality" {
                for yr in cui.season.get(chart, s.inst.inputs.len("years")) {
                    for (_, v) in &yr.points {
                        grow(*v);
                    }
                }
            }
            for pi in 0..s.meta().plots.len() {
                autoscale_plot(s, pi, pane.id, first, last, n, &mut grow);
            }
            for fi in 0..s.meta().fills.len() {
                autoscale_fill(s, fi, pane.id, first, last, n, &mut grow);
            }
            for h in s.look.hlines.iter().filter(|h| h.visible) {
                if !main {
                    grow(h.value);
                }
            }
        }
        if main && !price_only {
            for s in chart.studies.iter().filter(|s| s.pane != 0 && s.shown(chart.tf)) {
                fit_drawings(
                    chart,
                    s,
                    &tm,
                    first,
                    last,
                    main,
                    invert,
                    &mut grow,
                    &mut reach,
                    Which::Overlay,
                );
                for pi in 0..s.meta().plots.len() {
                    autoscale_plot(s, pi, pane.id, first, last, n, &mut grow);
                }
                for fi in 0..s.meta().fills.len() {
                    autoscale_fill(s, fi, pane.id, first, last, n, &mut grow);
                }
            }
        }
        let log = if main { chart.log } else { pane.log };
        let mut scale = pane.scale.clone();
        if scale.kept && n > 0 {
            scale.settle(main, log, lo, hi);
            if scale != pane.scale {
                settled.push((k, scale.clone()));
            }
        }
        let held = cui.held_ranges.1.iter().find(|h| h.0 == pane.id).map(|h| (h.1, h.2));
        if scale.fit && all_in && !only_future && lo.is_finite() {
            fitted.push(k);
        }
        let (lo, hi) = if scale.fitting()
            && only_future
            && let Some(range) = held
        {
            range
        } else if scale.fitting() {
            let (lo, hi) = match (lo.is_finite(), log) {
                (true, _) => (lo, hi),
                (false, true) => (1.0, 10.0),
                (false, false) => (0.0, 1.0),
            };
            let range = auto_range(&chart.style, lo, hi, log, &reach, rect.height());
            if !only_future {
                cui.held_ranges.1.retain(|h| h.0 != pane.id);
                cui.held_ranges.1.push((pane.id, range.0, range.1));
            }
            range
        } else {
            (scale.lo, scale.hi)
        };
        let pct_base = (main && chart.percent && n > 0).then(|| chart.bars[first.min(n - 1)].close);
        geos.push(PaneGeo {
            rect,
            y: YMap {
                top: rect.top(),
                bottom: rect.bottom(),
                lo,
                hi,
                log,
                invert: main && chart.invert,
            },
            format,
            pct_base,
        });
    }
    for (k, scale) in settled {
        chart.panes[k].scale = scale;
    }
    match &mut cui.main_y {
        _ if n == 0 => cui.main_y = None,
        Some((s, tf, y)) if *s == chart.symbol.id && *tf == chart.tf => *y = geos[0].y,
        kept => *kept = Some((chart.symbol.id.clone(), chart.tf, geos[0].y)),
    }
    // Keep the auto range in the pane state, so a drag starts from it.
    for (k, (pane, g)) in chart.panes.iter_mut().zip(&geos).enumerate() {
        if pane.scale.fitting() {
            pane.scale.lo = g.y.lo;
            pane.scale.hi = g.y.hi;
        }
        pane.scale.fit &= !pane.scale.auto && !fitted.contains(&k);
    }
    // Compared symbols' own scales: fitted like the main one unless dragged.
    let mut owns: Vec<(usize, Rect, YMap)> = Vec::new();
    {
        let mut cx = scale_col.right();
        for (k, &ci) in own.iter().enumerate() {
            let col = Rect::from_min_max(pos2(cx, full.top()), pos2(cx + own_w[k], plot_all.bottom()));
            cx += own_w[k];
            let y = own_ymap(chart, &chart.compares[ci], first, last, geos[0].rect);
            let done = chart.compares[ci].status != Status::Loading && !only_future;
            let sc = &mut chart.compares[ci].scale;
            if sc.fitting() {
                sc.lo = y.lo;
                sc.hi = y.hi;
            }
            sc.fit &= !sc.auto && !done;
            owns.push((ci, col, y));
        }
    }

    // Placement owns chart clicks until it finishes or is suspended.
    cui.input_markers.validate(chart);
    let placing = interactive && cui.input_markers.is_placing();
    let interactive = interactive && !placing;

    // ---- interaction
    let pointer = ui.ctx().pointer_hover_pos().filter(|_| interactive || placing);
    let sense = |s: Sense| if interactive { s } else { Sense::hover() };
    let plot_sense = if interactive || placing {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let plot_resp = ui.interact(plot_all, Id::new(("chart-plot", chart.id)), plot_sense);
    let choosing = chart.replay.as_ref().is_some_and(|r| r.selecting);
    let spent = cui
        .draw
        .right_click_cancels(ui, interactive && ui.rect_contains_pointer(full));
    let markers_used = cui.input_markers.drag(
        ui,
        chart,
        &geos,
        x,
        interactive && n > 0 && !choosing && !tools.tool.is_drawing() && !cui.draw.busy(),
        tools.magnet,
    );
    let main_x = XMap {
        right: plot_all.right(),
        right_index: chart.view.right,
        bar_w: chart.view.bar_w,
    };
    let on_main = plot_resp
        .interact_pointer_pos()
        .or(pointer)
        .is_some_and(|p| geos.first().is_some_and(|g| g.rect.contains(p)));
    // Chart trading: paper order tags drag their order; × cancels (or
    // closes the position). They sit above the plot, so they win the press.
    let mut paper_used = false;
    if interactive && let Some(g) = geos.first() {
        let tick = if chart.symbol.tick_size > 0.0 {
            chart.symbol.tick_size
        } else {
            0.01
        };
        for (k, l) in chart.paper.iter().enumerate() {
            let price = match (cui.paper_drag, l.order) {
                (Some((id, p)), Some(o)) if id == o => p,
                _ => l.price,
            };
            let yy = g.y.y(price);
            if yy < g.rect.top() || yy > g.rect.bottom() {
                continue;
            }
            let (_, tag, close) = paper_geom(ui.painter(), l.text(price), yy, g.rect);
            let x = ui.interact(close, Id::new(("paper-x", chart.id, k)), Sense::click());
            if x.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                paper_used = true;
            }
            if x.clicked() {
                actions.push(match l.order {
                    Some(o) => Action::PaperCancel(o),
                    None => Action::PaperClose,
                });
                paper_used = true;
                continue;
            }
            let Some(order) = l.order else { continue };
            let t = ui.interact(tag, Id::new(("paper-tag", chart.id, k)), Sense::drag());
            if t.hovered() || t.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                paper_used = true;
            }
            if t.dragged()
                && let Some(p) = t.interact_pointer_pos()
            {
                let v = (g.y.value(p.y) / tick).round() * tick;
                cui.paper_drag = Some((order, v));
            }
            if t.drag_stopped()
                && let Some((id, v)) = cui.paper_drag.take()
            {
                actions.push(Action::PaperMove(id, v));
            }
        }
    }
    // Alert lines: drag one to move its alert; a right-click opens its
    // menu. Only with the cross, so drawing over one still works, and
    // only while the lines show (the tags on the scale are on their own).
    // The handles of a selected drawing come before the lines, while no
    // line is held.
    let mut alert_used = false;
    let at = ui.input(|i| i.pointer.press_origin()).or(pointer);
    let own_handle = chart.style.alert_lines
        && !chart.alerts.is_empty()
        && cui.alert_drag.is_none()
        && at.zip(geos.first()).is_some_and(|(p, g)| {
            let geo = super::drawing_ui::geo(chart, main_x, g.y, g.rect);
            super::drawing_ui::on_own_handle(chart, &cui.draw, tools, &geo, p)
        });
    if interactive
        && chart.style.alert_lines
        && !own_handle
        && !paper_used
        && !tools.tool.is_drawing()
        && tools.tool != super::draw::Tool::Measure
        && !cui.draw.busy()
        && let Some(g) = geos.first()
    {
        let tick = if chart.symbol.tick_size > 0.0 {
            chart.symbol.tick_size
        } else {
            0.01
        };
        for a in &chart.alerts {
            let price = match cui.alert_drag {
                Some((id, v)) if id == a.id => v,
                _ => a.price,
            };
            let yy = g.y.y(price);
            if yy < g.rect.top() || yy > g.rect.bottom() {
                continue;
            }
            let band = Rect::from_x_y_ranges(g.rect.x_range(), yy - 4.0..=yy + 4.0);
            let r = ui.interact(band, Id::new(("alert-line", chart.id, a.id)), Sense::click_and_drag());
            if r.hovered() || r.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                alert_used = true;
            }
            if r.dragged()
                && let Some(p) = r.interact_pointer_pos()
            {
                cui.alert_drag = Some((a.id, (g.y.value(p.y) / tick).round() * tick));
            }
            if r.drag_stopped()
                && let Some((id, v)) = cui.alert_drag.take()
            {
                actions.push(Action::MoveAlert(id, v));
            }
            if r.secondary_clicked()
                && let Some(p) = r.interact_pointer_pos()
            {
                actions.push(Action::AlertMenu(a.id.0, p));
                alert_used = true;
            }
        }
    }
    // The "+" at the crosshair's height, by the price scale: it follows the
    // pointer and wins the press over the plot, like the paper tags.
    let mut plus: Option<(Rect, f32)> = None;
    let mut plus_used = false;
    if interactive
        && n > 0
        && !choosing
        && !tools.tool.is_drawing()
        && tools.tool != super::draw::Tool::Measure
        && !cui.draw.busy()
        && cui.paper_drag.is_none()
        && cui.alert_drag.is_none()
        && let (Some(p), Some(g)) = (pointer, geos.first())
        && g.rect.contains(p)
        && !plot_resp.dragged()
    {
        let r = plus_rect(g.rect, p.y);
        let resp = ui.interact(r, Id::new(("chart-plus", chart.id)), Sense::click_and_drag());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            let tick = if chart.symbol.tick_size > 0.0 {
                chart.symbol.tick_size
            } else {
                0.01
            };
            // The crosshair's price (the "+" only moves off it at the pane's edges).
            let price = (g.y.value(p.y) / tick).round() * tick;
            actions.push(Action::PriceMenu {
                price,
                text: format::price(price, chart.precision()),
                pos: pos2(r.right(), r.bottom() + 4.0),
            });
        }
        plus_used = resp.hovered() || resp.is_pointer_button_down_on() || resp.clicked();
        plus = Some((r, motion::hover(&resp)));
    }
    // Lit only while a click would take it: not under an alert's line or an
    // order's tag, nor once the pointer has left.
    cui.draw.hovered = None;
    if n == 0 {
        cui.draw.let_go();
    }
    let drawing_used = !markers_used
        && !paper_used
        && !alert_used
        && !plus_used
        && interactive
        && n > 0
        && !choosing
        && (on_main || tools.tool.is_drawing())
        && super::drawing_ui::handle(
            ui,
            chart,
            &mut cui.draw,
            tools,
            &plot_resp,
            main_x,
            geos[0].y,
            geos[0].rect,
        );
    // Holding the chart is a pan about to happen: a grabbing hand, as
    // TradingView's, until it's let go.
    if interactive
        && tools.tool == super::draw::Tool::Cross
        && plot_resp.is_pointer_button_down_on()
        && !markers_used
        && !drawing_used
        && !paper_used
        && !alert_used
        && !plus_used
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    if (tools.tool.is_drawing() || tools.tool == super::draw::Tool::Measure) && interactive {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    if interactive
        && plot_resp.clicked_by(egui::PointerButton::Primary)
        && !markers_used
        && !drawing_used
        && !paper_used
        && !alert_used
        && !plus_used
        && !choosing
    {
        cui.input_markers.select(None);
    }
    if plot_resp.dragged() && !spent && !markers_used && !drawing_used && !paper_used && !plus_used && !alert_used {
        let d = plot_resp.drag_delta();
        chart.view.right -= (d.x / chart.view.bar_w) as f64;
        // Dragging vertically pans the price only once autoscale is off
        // (by dragging the price scale or the "A" button), as on
        // TradingView: with it on, a drag only scrolls through time.
        if d.y.abs() > 0.0
            && let Some(k) = plot_resp
                .interact_pointer_pos()
                .and_then(|p| geos.iter().position(|g| g.rect.contains(p)))
            && !chart.panes[k].scale.auto
        {
            let g = &geos[k];
            let pane = &mut chart.panes[k];
            let dv = |v: f64| g.y.value(g.y.y(v) - d.y);
            let (lo, hi) = (dv(pane.scale.lo), dv(pane.scale.hi));
            pane.scale.lo = lo;
            pane.scale.hi = hi;
            pane.scale.fit = false;
        }
    }
    // A mouse button given to a shortcut; `App::shortcuts` runs it.
    if interactive && !choosing && plot_resp.contains_pointer() {
        cui.click = ui.input(crate::keys::Click::made).or(cui.click);
        if cui.click.is_some() {
            ui.ctx().request_repaint();
        }
    }
    if interactive && !spent && tools.tool == super::draw::Tool::Measure && plot_resp.secondary_clicked() {
        // Puts the Measure tool away, measure and all, instead of the menu.
        cui.draw.cancel_measure();
        cui.draw.leave = true;
    } else if interactive
        && plot_resp.secondary_clicked()
        && !alert_used
        && let Some(p) = plot_resp.interact_pointer_pos()
    {
        let tick = if chart.symbol.tick_size > 0.0 {
            chart.symbol.tick_size
        } else {
            0.01
        };
        let price = geos
            .first()
            .filter(|g| g.rect.contains(p))
            .map(|g| (g.y.value(p.y) / tick).round() * tick);
        let on = geos.first().filter(|g| g.rect.contains(p)).and_then(|g| {
            let geo = super::drawing_ui::geo(chart, main_x, g.y, g.rect);
            super::drawing_ui::right_clicked(chart, &cui.draw, tools, &geo, p)
        });
        actions.push(match on {
            Some((id, inside)) => Action::DrawingMenu {
                id,
                pos: p,
                inside,
                price,
            },
            None => Action::ChartMenu { pos: p, price },
        });
    }
    if plot_resp.hovered() && (interactive || placing) {
        let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
        let mut factor = zoom;
        if scroll.y != 0.0 {
            factor *= (scroll.y * 0.003).exp();
        }
        if factor != 1.0
            && let Some(p) = pointer
        {
            // Zoom around the bar under the pointer.
            let anchor = x.index(p.x);
            let new_w = (chart.view.bar_w * factor).clamp(0.4, chart.max_bar_w());
            chart.view.right = anchor + (chart.view.right - anchor) * (chart.view.bar_w / new_w) as f64;
            chart.view.bar_w = new_w;
        }
        if scroll.x != 0.0 {
            chart.view.right -= (scroll.x / chart.view.bar_w) as f64;
        }
    }
    let wheel = if interactive {
        ui.input(|i| i.smooth_scroll_delta.y)
    } else {
        0.0
    };
    let price_wheel = (wheel != 0.0).then(|| (-f64::from(wheel) * 0.003).exp());
    // Price scale: wheel or drag to zoom a pane's range, double-click for auto.
    let scale_resp = ui.interact(
        scale_col,
        Id::new(("chart-scale", chart.id)),
        sense(Sense::click_and_drag()),
    );
    if scale_resp.drag_started() {
        cui.scale_drag = scale_resp
            .interact_pointer_pos()
            .and_then(|p| geos.iter().position(|g| p.y >= g.rect.top() && p.y <= g.rect.bottom()));
    }
    if scale_resp.dragged()
        && let Some(k) = cui.scale_drag
    {
        let f = (f64::from(scale_resp.drag_delta().y) * 0.006).exp();
        zoom_price(&mut chart.panes[k].scale, geos[k].y.log, f);
    } else if ui.rect_contains_pointer(scale_col)
        && let Some(f) = price_wheel
        && let Some(k) = pointer.and_then(|p| geos.iter().position(|g| g.rect.y_range().contains(p.y)))
    {
        zoom_price(&mut chart.panes[k].scale, geos[k].y.log, f);
    }
    if scale_resp.drag_stopped() {
        cui.scale_drag = None;
    }
    if scale_resp.double_clicked()
        && let Some(k) = scale_resp
            .interact_pointer_pos()
            .and_then(|p| geos.iter().position(|g| p.y >= g.rect.top() && p.y <= g.rect.bottom()))
    {
        chart.panes[k].scale.auto = true;
    }
    // Right-click on a pane's scale: its menu.
    if scale_resp.secondary_clicked()
        && let Some(p) = scale_resp.interact_pointer_pos()
        && let Some(k) = geos.iter().position(|g| g.rect.y_range().contains(p.y))
    {
        actions.push(Action::ScaleMenu(chart.panes[k].id, p));
    }
    let scale_resp = scale_resp.on_hover_cursor(egui::CursorIcon::ResizeVertical);
    // An alert's tag on the scale (as last painted): click it to
    // edit the alert, drag it to move it, right-click for its menu. Made
    // after the scale's own response, so it wins the press.
    if interactive
        && !paper_used
        && !tools.tool.is_drawing()
        && !cui.draw.busy()
        && let Some(g) = geos.first()
    {
        let tick = if chart.symbol.tick_size > 0.0 {
            chart.symbol.tick_size
        } else {
            0.01
        };
        for (id, r) in cui.alert_tags.clone() {
            let resp = ui.interact(r, Id::new(("alert-tag", chart.id, id)), Sense::click_and_drag());
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
            if resp.clicked() {
                actions.push(Action::EditAlert(id.0));
            }
            let resp = match chart.alerts.iter().find(|a| a.id == id) {
                Some(a) if cui.alert_drag.is_none() => resp.tip(a.label.clone()),
                _ => resp,
            };
            if resp.dragged()
                && let Some(p) = resp.interact_pointer_pos()
            {
                cui.alert_drag = Some((id, (g.y.value(p.y) / tick).round() * tick));
            }
            if resp.drag_stopped()
                && let Some((id, v)) = cui.alert_drag.take()
            {
                actions.push(Action::MoveAlert(id, v));
            }
            if resp.secondary_clicked()
                && let Some(p) = resp.interact_pointer_pos()
            {
                actions.push(Action::AlertMenu(id.0, p));
            }
        }
    }
    // Own scales: zoom independently, double-click to fit, right-click for options.
    for (ci, col, y) in owns.iter_mut() {
        let resp = ui.interact(
            *col,
            Id::new(("own-scale", chart.id, *ci)),
            sense(Sense::click_and_drag()),
        );
        let sc = &mut chart.compares[*ci].scale;
        let factor = if resp.dragged() {
            Some((f64::from(resp.drag_delta().y) * 0.006).exp())
        } else if resp.hovered() {
            price_wheel
        } else {
            None
        };
        if let Some(f) = factor {
            zoom_price(sc, y.log, f);
            (y.lo, y.hi) = (sc.lo, sc.hi);
        }
        if resp.double_clicked() {
            sc.auto = true;
        }
        if resp.secondary_clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            actions.push(Action::CompareMenu(*ci, p));
        }
        let _ = resp
            .on_hover_cursor(egui::CursorIcon::ResizeVertical)
            .tip(tr("Drag to scale · double-click to fit · right-click for options"));
    }
    // A / L / % under each price scale (the main one, then each own scale).
    {
        let row = |col: Rect| Rect::from_min_max(pos2(col.left(), plot_all.bottom()), pos2(col.right(), full.bottom()));
        let main_on = [
            chart.panes.first().is_some_and(|p| p.scale.auto),
            chart.log,
            chart.percent,
        ];
        match axis_toggles(
            ui,
            &painter,
            t,
            &pal,
            row(scale_col),
            Id::new(("axis-main", chart.id)),
            main_on,
            interactive,
        ) {
            Some(0) => chart.toggle_auto(0),
            Some(1) => chart.toggle_log(),
            Some(_) => chart.toggle_percent(),
            None => {}
        }
        for (ci, col, _) in &owns {
            let c = &chart.compares[*ci];
            let on = [c.scale.auto, c.log, c.pct];
            if let Some(k) = axis_toggles(
                ui,
                &painter,
                t,
                &pal,
                row(*col),
                Id::new(("axis-own", chart.id, *ci)),
                on,
                interactive,
            ) {
                let c = &mut chart.compares[*ci];
                match k {
                    0 => (c.scale.auto, c.scale.fit) = (!c.scale.auto, false),
                    1 => {
                        c.log = !c.log;
                        c.scale.fit_once();
                    }
                    _ => {
                        c.pct = !c.pct;
                        c.scale.fit_once();
                    }
                }
                chart.touch();
            }
        }
    }
    // Time axis: wheel or drag to zoom, keeping the right edge. A drag
    // works as TradingView's: the bars' width follows the pointer's
    // distance from the right edge, so the date grabbed stays under it
    // (toward the edge squeezes the bars).
    let time_resp = ui.interact(
        time_axis,
        Id::new(("chart-time", chart.id)),
        sense(Sense::click_and_drag()),
    );
    if time_resp.drag_started() {
        let x0 = ui.input(|i| i.pointer.press_origin()).map(|p| p.x);
        cui.time_drag = x0.map(|x| (chart.view.bar_w, x));
    }
    if time_resp.dragged()
        && let (Some((w0, x0)), Some(p)) = (cui.time_drag, time_resp.interact_pointer_pos())
    {
        let right = plot_all.right();
        let (from, to) = (right - x0, right - p.x);
        if from > 1.0 && to > 1.0 {
            chart.view.bar_w = (w0 * to / from).clamp(0.4, chart.max_bar_w());
        }
    } else if time_resp.hovered() && wheel != 0.0 {
        chart.view.bar_w = (chart.view.bar_w * (wheel * 0.003).exp()).clamp(0.4, chart.max_bar_w());
    }
    if time_resp.drag_stopped() {
        cui.time_drag = None;
    }
    if time_resp.double_clicked() {
        chart.reset_view();
    }
    let _ = time_resp.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    // Pane dividers.
    for (k, g) in geos.iter().enumerate().skip(1) {
        // A folded pane keeps its size for when it opens again.
        if pane_folded(chart, chart.panes[k].id) || pane_folded(chart, chart.panes[k - 1].id) {
            continue;
        }
        let yk = g.rect.top();
        let r = Rect::from_min_max(pos2(plot_all.left(), yk - 3.0), pos2(full.right(), yk + 3.0));
        let resp = ui.interact(r, Id::new(("chart-divider", chart.id, k)), Sense::drag());
        if resp.drag_started() {
            cui.divider_drag = Some(k);
        }
        if resp.dragged() && cui.divider_drag == Some(k) {
            let dy = resp.drag_delta().y;
            let per_px = total_w / plot_all.height().max(1.0);
            let (a, b) = (chart.panes[k - 1].weight, chart.panes[k].weight);
            let dw = (dy * per_px).min(b - 0.1).max(0.1 - a);
            chart.panes[k - 1].weight = a + dw;
            chart.panes[k].weight = b - dw;
            chart.touch();
        }
        if resp.drag_stopped() {
            cui.divider_drag = None;
        }
        let _ = resp.on_hover_cursor(egui::CursorIcon::ResizeVertical);
    }
    // Keep the view sensible: some bars always on screen.
    chart.view.right = chart.view.right.clamp(min_right, max_right(chart).max(min_right));
    if (chart.view.right, chart.view.bar_w) != (was.0, was.1) || autos(chart) < was.2 {
        chart.moved_by_hand();
    }
    // Recompute the map after this frame's changes.
    let x = XMap {
        right: plot_all.right(),
        right_index: chart.view.right,
        bar_w: chart.view.bar_w,
    };
    for (g, pane) in geos.iter_mut().zip(&chart.panes) {
        if !pane.scale.auto {
            g.y.lo = pane.scale.lo;
            g.y.hi = pane.scale.hi;
        }
    }

    // ---- grid
    // Out to the right edge, empty future included.
    let last_slot = if n == 0 {
        0
    } else {
        let edge = x
            .index(plot_all.right())
            .ceil()
            .clamp(0.0, chart.max_right(plot_all.width()));
        (edge as usize).max(n - 1)
    };
    let ticks = scale::time_ticks_by(
        |i| chart.slot_time(i),
        first,
        last_slot,
        chart.view.bar_w,
        90.0,
        chart.tf,
        &chart.tz,
    );
    if chart.style.show_grid_vert {
        for tk in &ticks {
            let xx = snap(x.x(tk.index as f64), ppp);
            painter.vline(xx, plot_all.y_range(), Stroke::new(1.0, pal.grid_v));
        }
    }
    let mut pane_ticks: Vec<Vec<(f64, String)>> = Vec::new();
    for g in &geos {
        let fmt = value_format(chart, g.format);
        let list: Vec<(f64, String)> = match g.pct_base {
            Some(base) if base > 0.0 => {
                let (plo, phi) = ((g.y.lo / base - 1.0) * 100.0, (g.y.hi / base - 1.0) * 100.0);
                let (vals, step) = scale::price_ticks(plo, phi, g.rect.height(), 48.0);
                let d = format::decimals_for(step, 0);
                vals.into_iter()
                    .map(|p| {
                        let p = if p.abs() < step * 1e-6 { 0.0 } else { p };
                        (base * (1.0 + p / 100.0), format!("{p:.d$}%"))
                    })
                    .collect()
            }
            _ => {
                let (vals, step) = if g.y.log {
                    log_ticks(g.y.lo, g.y.hi, g.rect.height())
                } else {
                    scale::price_ticks(g.y.lo, g.y.hi, g.rect.height(), 48.0)
                };
                let d = format::decimals_for(step, 0);
                vals.into_iter()
                    .map(|v| {
                        // No "-0" labels.
                        let v = if v.abs() < step * 1e-6 { 0.0 } else { v };
                        let s = match g.format {
                            Format::Volume => format::compact_for(v, &chart.symbol),
                            Format::Price => format::price(v, d.max(chart.precision().min(d))),
                            Format::Fixed(_) => format::price(v, d),
                            Format::Percent(d) => format::plot_percent(v, d as usize),
                        };
                        (v, if s.is_empty() { fmt(v) } else { s })
                    })
                    .collect()
            }
        };
        if chart.style.show_grid_horz {
            for (v, _) in &list {
                let yy = snap(g.y.y(*v), ppp);
                if yy > g.rect.top() + 2.0 && yy < g.rect.bottom() - 2.0 {
                    painter.hline(g.rect.x_range(), yy, Stroke::new(1.0, pal.grid_h));
                }
            }
        }
        pane_ticks.push(list);
    }

    // ---- watermark
    let blank = chart.symbol.id.is_empty();
    if blank {
        // A new workspace's chart: no prices, so no scale numbers either.
        pane_ticks.iter_mut().for_each(Vec::clear);
    }
    if chart.style.watermark
        && !blank
        && let Some(g) = geos.first()
    {
        painter.text(
            g.rect.center(),
            Align2::CENTER_CENTER,
            format!("{}, {}", chart.symbol.ticker(), chart.tf.label()),
            theme::display((g.rect.width() / 12.0).clamp(18.0, 56.0)),
            motion::with_alpha(t.text, if t.dark { 0.05 } else { 0.06 }),
        );
    }

    // ---- main pane: bottom studies (volume), series, overlays
    let clip_painter = |r: Rect| painter.with_clip_rect(r);
    if let Some(g) = geos.first() {
        let p = clip_painter(g.rect);
        // Volume and friends: their own scale in the bottom fifth.
        for k in 0..chart.studies.len() {
            let s = &chart.studies[k];
            if s.pane != 0 || !s.shown(chart.tf) || s.meta().placement != Placement::Bottom {
                continue;
            }
            let mut vmax = 0.0f64;
            for pi in 0..s.look.plots.len() {
                if s.plot_shown(pi, Display::PANE) {
                    for (_, v, _) in plot_points(s, pi, first, last, n) {
                        vmax = vmax.max(v);
                    }
                }
            }
            let bottom_y = YMap {
                top: g.rect.bottom() - g.rect.height() * 0.2,
                bottom: g.rect.bottom(),
                lo: 0.0,
                hi: vmax.max(1e-12),
                log: false,
                invert: false,
            };
            let sp = swept(&p, chart, s.uid, g.rect, now);
            let draw = |clip: Rect, s: &StudyView| {
                let p = sp.with_clip_rect(clip.intersect(sp.clip_rect()));
                draw_study(&p, &chart.bars, s, 0, &bottom_y, &x, first, last, n, ppp, g.rect);
            };
            match painted {
                // What the agent's cursor has been over is in the new colours.
                Some((new, far)) => {
                    let to = g.rect.left() + g.rect.width() * far;
                    let (up, down) = (chart.style.up_body, chart.style.down_body);
                    let s = &mut chart.studies[k];
                    let meta = s.meta();
                    draw(g.rect.with_min_x(to), s);
                    s.look.follow_bars(meta, new.up_body, new.down_body);
                    draw(g.rect.with_max_x(to), s);
                    s.look.follow_bars(meta, up, down);
                }
                None => draw(sp.clip_rect(), s),
            }
        }
        // Pane indicators moved onto the price chart: their own scale, the
        // pane's whole height (an RSI over the candles).
        for s in chart
            .studies
            .iter()
            .filter(|s| s.pane == 0 && s.shown(chart.tf) && s.meta().placement == Placement::Pane)
        {
            let own_y = own_study_ymap(chart, s, &x, first, last, n, g.rect);
            draw_study(
                &swept(&p, chart, s.uid, g.rect, now),
                &chart.bars,
                s,
                0,
                &own_y,
                &x,
                first,
                last,
                n,
                ppp,
                g.rect,
            );
        }
        for s in chart.studies.iter().filter(|s| s.shown(chart.tf)) {
            draw_bg(&p, s, 0, &x, first, last, n, g.rect);
        }
        if chart.ext {
            draw_ext_hours(&p, chart, &x, first, last, g.rect);
        }
        draw_target_band(&p, chart, &g.y, &x, first, last, g.rect);
        if chart.style.kind == SeriesKind::Footprint {
            super::footprint::plan(chart, &g.y);
        }
        // Indicators on the price pane go behind the bars, as on
        // TradingView, unless a script sets `behind_chart = false`.
        let on_main = |s: &&StudyView| {
            s.shown(chart.tf)
                && ((s.pane == 0 && s.meta().placement == Placement::Overlay)
                    || (s.pane != 0
                        && (s.meta().plots.iter().any(|plot| plot.pane(s.pane) == 0) || overlay_drawings(s))))
        };
        for s in chart.studies.iter().filter(on_main).filter(|s| behind_bars(s)) {
            draw_study(
                &swept(&p, chart, s.uid, g.rect, now),
                &chart.bars,
                s,
                0,
                &g.y,
                &x,
                first,
                last,
                n,
                ppp,
                g.rect,
            );
        }
        match painted {
            Some((style, far)) => {
                let to = g.rect.left() + g.rect.width() * far;
                let clip = |r: Rect| p.with_clip_rect(r.intersect(p.clip_rect()));
                draw_series(
                    &clip(g.rect.with_min_x(to)),
                    chart,
                    &g.y,
                    &x,
                    first,
                    last,
                    ppp,
                    g.rect,
                    &pal,
                );
                let was = std::mem::replace(&mut chart.style, style.clone());
                draw_series(
                    &clip(g.rect.with_max_x(to)),
                    chart,
                    &g.y,
                    &x,
                    first,
                    last,
                    ppp,
                    g.rect,
                    &pal,
                );
                chart.style = was;
                let mid = g.rect.center().y;
                cursor::mark_at(&p, Spot::PaintFrom(chart.id), pos2(g.rect.left() + 12.0, mid));
                cursor::mark_at(&p, Spot::PaintTo(chart.id), pos2(g.rect.right() - 4.0, mid));
            }
            None => match cursor::fading(ui, chart.id) {
                // The agent changed the chart type: one melts into the other.
                Some((was, u)) => {
                    let mut old = p.clone();
                    old.multiply_opacity(1.0 - u * u);
                    let style = std::mem::replace(&mut chart.style, (*was.style).clone());
                    let bars = was.bars.map(|b| std::mem::replace(&mut chart.bars, (*b).clone()));
                    let end = last.min(chart.bars.len().saturating_sub(1));
                    draw_series(&old, chart, &g.y, &x, first, end, ppp, g.rect, &pal);
                    chart.style = style;
                    if let Some(b) = bars {
                        chart.bars = b;
                    }
                    let mut new = p.clone();
                    new.multiply_opacity(1.0 - (1.0 - u) * (1.0 - u));
                    draw_series(&new, chart, &g.y, &x, first, last, ppp, g.rect, &pal);
                }
                None => draw_series(&p, chart, &g.y, &x, first, last, ppp, g.rect, &pal),
            },
        }
        draw_compares(&p, chart, &g.y, &x, first, last, &owns);
        super::profile::paint_overlays(&p, chart, &g.y, &x, first, last, g.rect);
        for s in chart.studies.iter().filter(on_main).filter(|s| !behind_bars(s)) {
            draw_study(
                &swept(&p, chart, s.uid, g.rect, now),
                &chart.bars,
                s,
                0,
                &g.y,
                &x,
                first,
                last,
                n,
                ppp,
                g.rect,
            );
        }
        // Pane indicators moved onto the price chart: their `force_overlay`
        // drawings on the price scale.
        for s in chart
            .studies
            .iter()
            .filter(|s| s.pane == 0 && s.shown(chart.tf) && s.meta().placement != Placement::Overlay)
        {
            if let Some(d) = &s.inst.drawings {
                super::scripted::paint(&p, d, &chart.bars, &x, &g.y, g.rect, Which::Overlay);
            }
        }
        if let Some(m) = &chart.marks {
            draw_trades(&p, m, &chart.bars, &g.y, &x, first, last, g.rect);
        }
        if chart.style.event_marks {
            // Not through a dialog or anything else lying over the chart.
            let over = pointer.filter(|h| ui.ctx().layer_id_at(*h).is_none_or(|l| l == p.layer_id()));
            draw_corporate(&p, chart, &x, first, last, g.rect, over);
        }
        draw_paper(&p, t, &chart.paper, cui.paper_drag, &g.y, g.rect);
    }
    // ---- sub panes
    for (k, g) in geos.iter().enumerate().skip(1) {
        let pane_id = chart.panes[k].id;
        let p = clip_painter(g.rect);
        for s in chart.studies.iter().filter(|s| s.pane == pane_id && s.shown(chart.tf)) {
            draw_bg(&p, s, pane_id, &x, first, last, n, g.rect);
        }
        for c in chart
            .compares
            .iter()
            .filter(|c| c.visible && c.mode == CompareMode::Pane && c.pane == pane_id)
        {
            draw_compare_candles(&p, chart, c, &g.y, &x, first, last);
        }
        for s in chart.studies.iter().filter(|s| s.pane == pane_id && s.shown(chart.tf)) {
            if s.meta().id == "seasonality" {
                let years = cui.season.get(chart, s.inst.inputs.len("years"));
                super::profile::paint_seasonality(&p, years, &g.y, g.rect, pal.text2);
                continue;
            }
            draw_study(
                &swept(&p, chart, s.uid, g.rect, now),
                &chart.bars,
                s,
                pane_id,
                &g.y,
                &x,
                first,
                last,
                n,
                ppp,
                g.rect,
            );
        }
        // Divider line above the pane.
        painter.hline(
            full.x_range(),
            snap(g.rect.top(), ppp),
            Stroke::new(DIVIDER, pal.border),
        );
    }

    // ---- drawings, on the main pane
    if let Some(g) = geos.first() {
        super::drawing_ui::paint(&painter, chart, &cui.draw, tools, x, g.y, g.rect, pal.bg);
        cui.main_rect = g.rect;
    }

    // ---- scales
    painter.vline(
        snap(plot_all.right(), ppp),
        full.y_range(),
        Stroke::new(1.0, pal.border),
    );
    painter.hline(
        full.x_range(),
        snap(plot_all.bottom(), ppp),
        Stroke::new(1.0, pal.border),
    );
    for (g, list) in geos.iter().zip(&pane_ticks) {
        for (v, label) in list {
            let yy = g.y.y(*v);
            if yy > g.rect.top() + 6.0 && yy < g.rect.bottom() - 6.0 {
                painter.text(
                    pos2(scale_col.left() + 8.0, yy),
                    Align2::LEFT_CENTER,
                    label,
                    scale_font.clone(),
                    pal.scale_text,
                );
            }
        }
    }
    if let Some(g) = geos.first() {
        for (ci, col, y) in &owns {
            let c = &chart.compares[*ci];
            painter.vline(snap(col.left(), ppp), col.y_range(), Stroke::new(1.0, pal.border));
            let (vals, step) = if y.log {
                log_ticks(y.lo, y.hi, g.rect.height())
            } else {
                scale::price_ticks(y.lo, y.hi, g.rect.height(), 48.0)
            };
            let d = format::decimals_for(step, 0);
            let base = own_base(chart, c, first);
            for v in vals {
                let yy = y.y(v);
                if yy > g.rect.top() + 6.0 && yy < g.rect.bottom() - 6.0 {
                    painter.text(
                        pos2(col.left() + 8.0, yy),
                        Align2::LEFT_CENTER,
                        own_label(c, base, v, d.max(c.symbol.precision().min(d))),
                        scale_font.clone(),
                        pal.scale_text,
                    );
                }
            }
        }
    }
    for tk in &ticks {
        let xx = x.x(tk.index as f64);
        if xx > time_axis.left() + 16.0 && xx < time_axis.right() - 16.0 {
            let font = if tk.weight >= 60 {
                theme::semibold(12.0)
            } else {
                scale_font.clone()
            };
            painter.text(
                pos2(xx, time_axis.center().y),
                Align2::CENTER_CENTER,
                &tk.label,
                font,
                pal.scale_text,
            );
        }
    }

    // ---- last-value labels on the price scale
    let tag_h = 18.0;
    cui.alert_tags.clear();
    for (k, g) in geos.iter().enumerate() {
        let pane_id = chart.panes[k].id;
        let mut tags: Vec<ScaleTag> = Vec::new();
        if k == 0
            && let Some(b) = chart.bars.last()
        {
            let up = bar_color(chart, n - 1, b);
            let col = solid(if up { chart.style.up_body } else { chart.style.down_body });
            let yy = g.y.y(b.close);
            if yy >= g.rect.top() && yy <= g.rect.bottom() {
                let tag = Rect::from_min_size(
                    pos2(scale_col.left() + 1.0, yy - tag_h / 2.0),
                    vec2(scale_w - 2.0, tag_h),
                );
                cursor::mark_free(ui, Spot::Setting(chart.id, Place::Price), tag);
            }
            let scale = Rect::from_x_y_ranges(scale_col.x_range(), g.rect.y_range());
            cursor::mark_free(ui, Spot::Setting(chart.id, Place::Scale), scale);
            if chart.style.last_price_line && yy >= g.rect.top() && yy <= g.rect.bottom() {
                styled_hline(
                    &clip_painter(g.rect),
                    g.rect.left(),
                    g.rect.right(),
                    snap(yy, ppp),
                    Stroke::new(1.0, col),
                    opentern_series::study::LineStyle::Dotted,
                );
            }
            if chart.style.last_price_label {
                let text = match g.pct_base {
                    Some(base) if base > 0.0 => format::signed_pct((b.close / base - 1.0) * 100.0),
                    _ => format::price(b.close, prec),
                };
                let countdown = countdown_left(chart).map(format::countdown);
                tags.push((yy, text, col, countdown, None));
            }
            // A Long or Short position moved by its body: a line across the
            // chart at its entry and the entry on the scale, gone when it's
            // let go. Not while one of its points is dragged: the crosshair
            // already marks that point, and two lines would be one too many.
            if let Some(d) = cui
                .draw
                .dragging_body()
                .and_then(|id| chart.drawings.iter().find(|d| d.id == id))
                .filter(|d| {
                    matches!(
                        d.tool,
                        super::draw::Tool::LongPosition | super::draw::Tool::ShortPosition
                    )
                })
                && let Some(entry) = d.pts.first().map(|a| a.p)
            {
                let col = super::draw::POSITION_ENTRY;
                let yy = g.y.y(entry);
                if yy >= g.rect.top() && yy <= g.rect.bottom() {
                    styled_hline(
                        &clip_painter(g.rect),
                        g.rect.left(),
                        g.rect.right(),
                        snap(yy, ppp),
                        Stroke::new(1.0, col),
                        opentern_series::study::LineStyle::Dashed,
                    );
                }
                let text = match g.pct_base {
                    Some(base) if base > 0.0 => format::signed_pct((entry / base - 1.0) * 100.0),
                    _ => format::price(entry, prec),
                };
                tags.push((yy, text, col, None, None));
            }
            // Price alerts: an alarm clock and the price on the scale, and a line
            // under the other labels' lines when Alert lines are on (or
            // while its tag is dragged, to show where it's going).
            let a_col = c32(chart.style.alert_color);
            for a in &chart.alerts {
                let dragged = cui.alert_drag.is_some_and(|(id, _)| id == a.id);
                let price = match cui.alert_drag {
                    Some((id, v)) if id == a.id => v,
                    _ => a.price,
                };
                let yy = g.y.y(price);
                if yy < g.rect.top() || yy > g.rect.bottom() {
                    continue;
                }
                if chart.style.alert_lines || dragged {
                    styled_hline(
                        &clip_painter(g.rect),
                        g.rect.left(),
                        g.rect.right(),
                        snap(yy, ppp),
                        Stroke::new(chart.style.alert_width.max(1) as f32, a_col),
                        chart.style.alert_style,
                    );
                }
                let text = if chart.style.alert_tags {
                    format!("{} {}", ph::ALARM, format::price(price, prec))
                } else {
                    format::price(price, prec)
                };
                tags.push((yy, text, a_col, None, Some(a.id)));
                // Its name at the left while the pointer is on its line, as
                // the paper orders' tags (the tag's own tooltip names it
                // without the line).
                let near = (chart.style.alert_lines
                    && pointer.is_some_and(|p| g.rect.contains(p) && (p.y - yy).abs() <= 5.0))
                    || dragged;
                if near {
                    let text = format!("{}  {}", ph::ALARM, a.label);
                    let gal = painter.layout_no_wrap(text, theme::medium(11.5), paint::text_on(a_col));
                    let r = Rect::from_min_size(
                        pos2(g.rect.left() + 8.0, yy - gal.size().y / 2.0 - 3.0),
                        gal.size() + vec2(14.0, 6.0),
                    );
                    painter.rect_filled(r, CornerRadius::same(4), a_col);
                    painter.galley(r.min + vec2(7.0, 3.0), gal, paint::text_on(a_col));
                }
            }
            // One the agent is making: its cursor draws the line across, then
            // it's the alert's own (or goes, with Alert lines off).
            if let Some((price, far, left)) = cursor::alert_line(ui, chart.id) {
                let yy = g.y.y(price);
                if yy >= g.rect.top() && yy <= g.rect.bottom() {
                    let at = |x: f32| Rect::from_center_size(pos2(x, yy), vec2(8.0, 8.0));
                    let (from, to) = (g.rect.left() + g.rect.width() * 0.12, g.rect.right() - 84.0);
                    cursor::mark(ui, Spot::AlertFrom, at(from));
                    cursor::mark(ui, Spot::AlertTo, at(to));
                    // Done: the line reaches the scale.
                    let end = if far < 1.0 {
                        egui::lerp(from..=to, far)
                    } else {
                        g.rect.right()
                    };
                    if far > 0.0 {
                        styled_hline(
                            &clip_painter(g.rect),
                            g.rect.left(),
                            end,
                            snap(yy, ppp),
                            Stroke::new(chart.style.alert_width.max(1) as f32, motion::with_alpha(a_col, left)),
                            chart.style.alert_style,
                        );
                    }
                    if left >= 1.0 {
                        let text = format!("{} {}", ph::ALARM, format::price(price, prec));
                        tags.push((yy, text, a_col, None, None));
                    }
                }
            }
            // The extended-hours price, unless those bars show.
            if let Some(e) = chart.extended_beside() {
                let col = chart.style.session_color(t, e.session);
                let yy = g.y.y(e.price);
                if chart.style.ext_price_line && yy >= g.rect.top() && yy <= g.rect.bottom() {
                    styled_hline(
                        &clip_painter(g.rect),
                        g.rect.left(),
                        g.rect.right(),
                        snap(yy, ppp),
                        Stroke::new(1.0, col),
                        opentern_series::study::LineStyle::Dotted,
                    );
                }
                if chart.style.ext_price_label {
                    let text = match g.pct_base {
                        Some(base) if base > 0.0 => format::signed_pct((e.price / base - 1.0) * 100.0),
                        _ => format::price(e.price, prec),
                    };
                    tags.push((yy, text, col.to_opaque(), None, None));
                }
            }
        }
        if chart.style.study_labels {
            for s in chart
                .studies
                .iter()
                .filter(|s| s.shown(chart.tf) && s.look.labels_on_scale)
            {
                // Off the price scale: what has a scale of its own there.
                if (s.pane == 0 && s.meta().placement != Placement::Overlay) || n == 0 {
                    continue;
                }
                for pi in 0..s.look.plots.len() {
                    let spec = s.inst.plot_spec(pi);
                    if spec.pane(s.pane) != pane_id
                        || spec.style.colors_only()
                        || !s.plot_shown(pi, Display::PRICE_SCALE)
                    {
                        continue;
                    }
                    // Preserve the established offset policy for scale labels.
                    if s.inst.plot_offset(pi) != 0 {
                        continue;
                    }
                    let (tint, tagged) = s.plot_tint(pi);
                    if !tagged {
                        continue;
                    }
                    let Some(src) = s.plot_source(pi, n - 1, n) else {
                        continue;
                    };
                    let Some(v) = s.inst.out.plots[pi].get(src).copied().filter(|v| v.is_finite()) else {
                        continue;
                    };
                    let ci = s.inst.out.colors[tint][src] as usize;
                    let look = &s.look.plots[tint];
                    let col = c32(*look.colors.get(ci).unwrap_or(&look.colors[0])).to_opaque();
                    let fmt = value_format(chart, spec.format(s.meta().format));
                    let yy = g.y.y(v);
                    let yy = if !s.plot_shown(pi, Display::PANE) {
                        yy.clamp(g.rect.top(), g.rect.bottom())
                    } else {
                        yy
                    };
                    tags.push((yy, fmt(v), col, None, None));
                }
            }
        }
        for c in chart
            .compares
            .iter()
            .filter(|c| c.visible && c.mode == CompareMode::Pane && c.pane == pane_id)
        {
            if let Some(b) = c.shown().last() {
                tags.push((
                    g.y.y(b.close),
                    format::price(b.close, c.symbol.precision()),
                    c32(c.color),
                    None,
                    None,
                ));
            }
        }
        tags.retain(|t| t.0 >= g.rect.top() - 1.0 && t.0 <= g.rect.bottom() + 1.0);
        let mut boxes: Vec<(f32, f32, usize)> = tags
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let h = if t.3.is_some() { tag_h * 2.0 - 2.0 } else { tag_h };
                (t.0 - tag_h / 2.0, h, i)
            })
            .collect();
        paint::spread(&mut boxes, 1.0, g.rect.top(), g.rect.bottom());
        for (top, h, i) in boxes {
            let (_, text, col, countdown, alert) = &tags[i];
            let r = Rect::from_min_size(pos2(scale_col.left() + 1.0, top), vec2(scale_w - 2.0, h));
            if let Some(id) = alert {
                cui.alert_tags.push((*id, r));
            }
            let yy = top + tag_h / 2.0;
            painter.rect_filled(r, CornerRadius::same(3), *col);
            let fg = paint::text_on(*col);
            painter.text(
                pos2(r.left() + 7.0, yy),
                Align2::LEFT_CENTER,
                text,
                theme::medium(chart.style.scale_font as f32 - 0.5),
                fg,
            );
            if let Some(cd) = countdown {
                painter.text(
                    pos2(r.left() + 7.0, yy + tag_h - 3.0),
                    Align2::LEFT_CENTER,
                    cd,
                    small.clone(),
                    fg,
                );
            }
        }
    }
    if let Some(g) = geos.first() {
        for (ci, col, y) in &owns {
            let c = &chart.compares[*ci];
            let Some(b) = c.shown().last() else { continue };
            let yy = y.y(b.close);
            if yy >= g.rect.top() && yy <= g.rect.bottom() {
                let r = Rect::from_min_size(pos2(col.left() + 1.0, yy - tag_h / 2.0), vec2(col.width() - 2.0, tag_h));
                let bg = c32(c.color);
                painter.rect_filled(r, CornerRadius::same(3), bg);
                painter.text(
                    pos2(r.left() + 7.0, yy),
                    Align2::LEFT_CENTER,
                    own_label(c, own_base(chart, c, first), b.close, c.symbol.precision()),
                    theme::medium(chart.style.scale_font as f32 - 0.5),
                    paint::text_on(bg),
                );
            }
        }
    }
    // Wake when the countdown's second turns over, not a second after this
    // frame: price updates land at any moment, and a timer counted from
    // them drifted against the clock (a 1.8 s pause, then a 0.2 s step).
    if let Some(left) = countdown_left(chart) {
        ui.ctx().request_repaint_after(next_second(left));
    }

    // ---- the quick measure's ends, marked on both axes
    if let (Some(m), Some(g)) = (cui.draw.measure().filter(|_| n > 0), geos.first()) {
        let col = super::draw::measure_color(m.b.p >= m.a.p);
        let tm = super::draw::TimeMap {
            bars: &chart.bars,
            step: chart.tf.millis().unwrap_or(30 * 86_400_000),
            x: XMap { ..x },
        };
        let (ya, yb) = (g.y.y(m.a.p), g.y.y(m.b.p));
        let band = Rect::from_x_y_ranges(scale_col.x_range(), ya.min(yb)..=ya.max(yb)).intersect(g.rect);
        painter.rect_filled(band, CornerRadius::ZERO, col.gamma_multiply(0.18));
        let (xa, xb) = (tm.x(m.a.t), tm.x(m.b.t));
        let tband = Rect::from_x_y_ranges(xa.min(xb)..=xa.max(xb), time_axis.y_range()).intersect(time_axis);
        painter.rect_filled(tband, CornerRadius::ZERO, col.gamma_multiply(0.18));
        for (yy, v) in [(ya, m.a.p), (yb, m.b.p)] {
            if yy >= g.rect.top() && yy <= g.rect.bottom() {
                let r = Rect::from_min_size(
                    pos2(scale_col.left() + 1.0, yy - tag_h / 2.0),
                    vec2(scale_w - 2.0, tag_h),
                );
                painter.rect_filled(r, CornerRadius::same(3), col);
                painter.text(
                    pos2(r.left() + 7.0, yy),
                    Align2::LEFT_CENTER,
                    format::price(v, prec),
                    theme::medium(chart.style.scale_font as f32 - 0.5),
                    Color32::WHITE,
                );
            }
        }
        for (xx, tt) in [(xa, m.a.t), (xb, m.b.t)] {
            if xx >= time_axis.left() && xx <= time_axis.right() {
                let text = format::crosshair_time(tt, chart.tf, &chart.tz);
                let w = painter
                    .layout_no_wrap(text.clone(), small.clone(), Color32::WHITE)
                    .size()
                    .x
                    + 16.0;
                let r = Rect::from_center_size(pos2(xx, time_axis.center().y), vec2(w, tag_h + 2.0));
                painter.rect_filled(r, CornerRadius::same(3), col);
                painter.text(r.center(), Align2::CENTER_CENTER, text, small.clone(), Color32::WHITE);
            }
        }
    }

    // The "+" menu's price: its dashed line and price tag stay while the
    // menu is open.
    if pointer.is_none_or(|p| !plot_all.contains(p))
        && let (Some(v), Some(g)) = (cui.pinned_price, geos.first())
    {
        let y = snap(g.y.y(v), ppp);
        if g.rect.y_range().contains(y) {
            styled_hline(
                &painter,
                g.rect.left(),
                g.rect.right(),
                y,
                Stroke::new(1.0, pal.crosshair),
                chart.style.crosshair_style,
            );
            let text = match g.pct_base {
                Some(base) if base > 0.0 => format::signed_pct((v / base - 1.0) * 100.0),
                _ => value_format(chart, g.format)(v),
            };
            let r = Rect::from_min_size(
                pos2(scale_col.left() + 1.0, y - tag_h / 2.0),
                vec2(scale_w - 2.0, tag_h),
            );
            paint::scale_tag(&painter, r, &text, pal.label_bg, scale_font.clone());
        }
    }
    // ---- crosshair
    let hover_idx = pointer.filter(|p| plot_all.contains(*p)).map(|p| x.index(p.x).round());
    if let (Some(p), Some(hi)) = (pointer, hover_idx) {
        let xx = snap(x.x(hi), ppp);
        let stroke = Stroke::new(1.0, pal.crosshair);
        styled_vline(
            &painter,
            xx,
            plot_all.top(),
            plot_all.bottom(),
            stroke,
            chart.style.crosshair_style,
        );
        if let Some(g) = geos.iter().find(|g| g.rect.contains(p)) {
            let on_main = geos.first().is_some_and(|m| m.rect == g.rect);
            // With a drawing tool, the magnet pulls it to the bar's price.
            let p = if on_main {
                pos2(
                    p.x,
                    super::drawing_ui::cross_y(chart, &cui.draw, tools, x, g.y, g.rect, p),
                )
            } else {
                p
            };
            styled_hline(
                &painter,
                g.rect.left(),
                g.rect.right(),
                snap(p.y, ppp),
                stroke,
                chart.style.crosshair_style,
            );
            let v = g.y.value(p.y);
            let text = match g.pct_base {
                Some(base) if base > 0.0 => format::signed_pct((v / base - 1.0) * 100.0),
                _ => value_format(chart, g.format)(v),
            };
            let r = Rect::from_min_size(
                pos2(scale_col.left() + 1.0, p.y - tag_h / 2.0),
                vec2(scale_w - 2.0, tag_h),
            );
            paint::scale_tag(&painter, r, &text, pal.label_bg, scale_font.clone());
            if let Some((r, over)) = plus {
                // As an indicator row's button on its hovered backing
                // (`legend_backing`): the chart's background, a hairline
                // edge, the hover wash under a muted glyph. Dimmed until
                // the pointer is on it.
                let a = 0.45 + 0.55 * over;
                painter.rect(
                    r,
                    CornerRadius::same(4),
                    motion::with_alpha(pal.bg, 0.94),
                    Stroke::new(1.0, motion::with_alpha(t.border, a)),
                    egui::StrokeKind::Inside,
                );
                painter.rect_filled(
                    r.shrink(1.0),
                    CornerRadius::same(3),
                    motion::with_alpha(t.hover_wash(), over),
                );
                painter.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    ph::PLUS,
                    theme::regular(12.0),
                    motion::with_alpha(pal.text2, a),
                );
            }
            if on_main {
                for (ci, col, y) in &owns {
                    let c = &chart.compares[*ci];
                    let r = Rect::from_min_size(
                        pos2(col.left() + 1.0, p.y - tag_h / 2.0),
                        vec2(col.width() - 2.0, tag_h),
                    );
                    let text = own_label(c, own_base(chart, c, first), y.value(p.y), c.symbol.precision());
                    paint::scale_tag(&painter, r, &text, pal.label_bg, scale_font.clone());
                }
            }
        }
        // Time label: extrapolated past the last bar.
        let t = if n > 0 && hi >= 0.0 {
            chart.slot_time(hi as usize)
        } else {
            None
        };
        if let Some(t) = t {
            let text = format::crosshair_time(t, chart.tf, &chart.tz);
            let w = painter
                .layout_no_wrap(text.clone(), small.clone(), Color32::WHITE)
                .size()
                .x
                + 16.0;
            let r = Rect::from_center_size(pos2(xx, time_axis.center().y), vec2(w, tag_h + 2.0));
            paint::scale_tag(&painter, r, &text, pal.label_bg, small.clone());
        }
    }

    cui.hover_time = hover_idx.and_then(|hi| time_at_index(chart, hi));
    // The price the mirrored crosshair shows: only the price pane has one.
    cui.hover_price = match (hover_idx, pointer) {
        (Some(_), Some(p)) => geos.first().filter(|g| g.rect.contains(p)).map(|g| g.y.value(p.y)),
        _ => None,
    };
    // Resolve the foreign time once: the line and its displayed values
    // must refer to the same candle on this chart's own interval.
    let sync_idx = cui.sync_cross.and_then(|(time, _)| chart.crosshair_index(time));
    if hover_idx.is_none()
        && let Some((t0, price)) = cui.sync_cross
        && n > 0
    {
        // Another chart's crosshair, mirrored at the same time and price.
        let stroke = Stroke::new(1.0, pal.crosshair);
        let i = sync_idx.unwrap_or(0.0);
        let xx = snap(x.x(i), ppp);
        if xx >= plot_all.left() && xx <= plot_all.right() {
            styled_vline(
                &painter,
                xx,
                plot_all.top(),
                plot_all.bottom(),
                stroke,
                chart.style.crosshair_style,
            );
            // The time under it, as the chart's own crosshair shows it.
            let bar_time = if i >= 0.0 {
                chart.slot_time(i as usize).unwrap_or(t0)
            } else {
                t0
            };
            let text = format::crosshair_time(bar_time, chart.tf, &chart.tz);
            let w = painter
                .layout_no_wrap(text.clone(), small.clone(), Color32::WHITE)
                .size()
                .x
                + 16.0;
            let r = Rect::from_center_size(pos2(xx, time_axis.center().y), vec2(w, tag_h + 2.0));
            paint::scale_tag(&painter, r, &text, pal.label_bg, small.clone());
        }
        // Its price, when that chart had one: off this one's scale, no line.
        if let (Some(price), Some(g)) = (price, geos.first()) {
            let y = snap(g.y.y(price), ppp);
            if y >= g.rect.top() && y <= g.rect.bottom() {
                styled_hline(
                    &painter,
                    g.rect.left(),
                    g.rect.right(),
                    y,
                    stroke,
                    chart.style.crosshair_style,
                );
                // Its price on the scale, as the chart's own crosshair does.
                let text = match g.pct_base {
                    Some(base) if base > 0.0 => format::signed_pct((price / base - 1.0) * 100.0),
                    _ => value_format(chart, g.format)(price),
                };
                let r = Rect::from_min_size(
                    pos2(scale_col.left() + 1.0, y - tag_h / 2.0),
                    vec2(scale_w - 2.0, tag_h),
                );
                paint::scale_tag(&painter, r, &text, pal.label_bg, scale_font.clone());
            }
        }
    }
    // ---- bar replay: choosing where to start
    if !placing
        && choosing
        && let Some(hi) = hover_idx
        && n > 0
    {
        let i = hi.clamp(0.0, (n - 1) as f64);
        replay_cut_line(&painter, snap(x.x(i), ppp), plot_all, &pal, t);
        if plot_resp.clicked() {
            chart.replay_from(i as usize);
        }
    }

    // The agent choosing it: the cut goes with its cursor.
    if let Some((time, at)) = cursor::replay_cut(ui, chart.id)
        && let Some(i) = chart.crosshair_index(time)
        && !chart.agent.sliding()
    {
        let xx = snap(x.x(i), ppp);
        if plot_all.x_range().contains(xx) {
            let spot = pos2(xx, plot_all.top() + plot_all.height() * 0.4);
            cursor::mark(ui, Spot::ReplayCut, Rect::from_center_size(spot, vec2(8.0, 8.0)));
            let at = at.map_or(xx, |p| p.x.clamp(plot_all.left(), plot_all.right()));
            replay_cut_line(&painter, at, plot_all, &pal, t);
        }
    }

    if n > 0 {
        cui.input_markers.paint(ui, chart, &geos, x, scale_col, time_axis, t);
    }
    // ---- legend
    let legend_idx = hover_idx
        .or(sync_idx)
        .filter(|i| *i >= 0.0 && (*i as usize) < n)
        .map(|i| i as usize)
        .or(n.checked_sub(1));
    cui.hover_index = legend_idx;
    if !chart.symbol.id.is_empty() {
        if placing {
            let mut display = ui.new_child(egui::UiBuilder::new().disabled());
            legend(
                &mut display,
                chart,
                &geos,
                legend_idx,
                &pal,
                t,
                &mut actions,
                tools.logos,
            );
        } else {
            legend(ui, chart, &geos, legend_idx, &pal, t, &mut actions, tools.logos);
        }
    }
    if let Some(g) = geos.first() {
        super::drawing_ui::paint_measure(&painter, chart, &cui.draw, x, g.y, g.rect);
    }
    // The agent's cursor, over it all.
    if let Some(g) = geos.first()
        && chart.agent.active()
    {
        let mut show = std::mem::take(&mut chart.agent);
        let geo = super::drawing_ui::geo(chart, x, g.y, g.rect);
        show.paint(&painter, chart, &geo, t, now);
        chart.agent = show;
    }

    // ---- states with nothing to draw yet
    if chart.symbol.id.is_empty()
        && let Some(g) = geos.first()
    {
        // A new workspace's chart, before a symbol is picked: one button.
        let font = theme::medium(13.5);
        let label = format!("{}  {}", ph::MAGNIFYING_GLASS, tr("Pick a symbol"));
        let gal = painter.layout_no_wrap(label, font, t.text);
        let r = Rect::from_center_size(g.rect.center(), gal.size() + vec2(32.0, 18.0));
        let resp = ui.interact(r, Id::new(("chart-pick", chart.id)), Sense::click());
        // In the dialogs' look (Symbol search's): their fill, the green glow
        // at the top, their border and shadow.
        let hov = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::MICRO);
        let radius = 12;
        painter.add(
            egui::Shadow {
                offset: [0, 10],
                blur: 28,
                spread: 0,
                color: t.shadow(),
            }
            .as_shape(r, CornerRadius::same(radius)),
        );
        // The dialogs' glow (their accent tint, strongest at the top) as one
        // smooth gradient in the button's own rounded shape.
        let glow = {
            let a = t.accent;
            let q = |c: u8| (c as f32 * 0.25).round() as u8;
            let tint = if t.dark {
                Color32::from_rgb(q(a.r()), q(a.g()), q(a.b()))
            } else {
                a
            };
            t.popup().lerp_to_gamma(tint, if t.dark { 0.42 } else { 0.07 })
        };
        painter.add(rounded_gradient(r, radius as f32, glow, t.popup()));
        painter.rect_filled(r, CornerRadius::same(radius), motion::with_alpha(t.hover_wash(), hov));
        painter.rect_stroke(
            r,
            CornerRadius::same(radius),
            crate::dialogs::border_stroke(t),
            egui::StrokeKind::Inside,
        );
        painter.galley(r.center() - gal.size() / 2.0, gal, t.text);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            actions.push(Action::PickSymbol);
        }
    } else if n == 0
        && let Some(g) = geos.first()
    {
        let msg = match &chart.status {
            Status::Error(e) | Status::Offline(e) => trm(e).into_owned(),
            Status::Loading => tr("Loading…").to_string(),
            // The answer came, with no bars in it (issue #130).
            Status::Live => tr("No bars yet").to_string(),
        };
        painter.text(
            g.rect.center() + vec2(0.0, 48.0),
            Align2::CENTER_CENTER,
            msg,
            theme::regular(13.0),
            t.text3,
        );
        if chart.status == Status::Loading {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    // ---- scroll to the latest bar
    if n > 0 && !chart.following() {
        let r = Rect::from_center_size(
            pos2(plot_all.right() - 26.0, plot_all.bottom() - 26.0),
            vec2(28.0, 28.0),
        );
        let resp = ui.interact(r, Id::new(("chart-latest", chart.id)), Sense::click());
        let hov = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::MICRO);
        painter.rect_filled(r, CornerRadius::same(14), motion::lerp_color(t.elevated, t.hover, hov));
        painter.rect_stroke(
            r,
            CornerRadius::same(14),
            Stroke::new(1.0, t.border),
            egui::StrokeKind::Inside,
        );
        painter.text(
            r.center(),
            Align2::CENTER_CENTER,
            ph::CARET_DOUBLE_RIGHT,
            theme::regular(14.0),
            t.text2,
        );
        if resp.tip(tr("Scroll to the most recent bar")).clicked() {
            chart.view.right = chart.latest_right();
        }
    }
    if !placing
        && chart.replay.is_some()
        && let Some(g) = geos.first()
    {
        super::replay::controls(ui, chart, t, g.rect);
    }
    if let Some(g) = geos.first() {
        super::goto::progress(ui, chart, t, g.rect);
    }
    if placing
        && cui
            .input_markers
            .place(ui, chart, &geos, &plot_resp, x, t, tools.magnet)
    {
        actions.push(Action::ConfirmStudyInputs);
    }
    let _ = scale_resp;
    if spent {
        // Not the menu under the pointer either, at the press or the release.
        actions.retain(|a| {
            !matches!(
                a,
                Action::ChartMenu { .. }
                    | Action::DrawingMenu { .. }
                    | Action::ScaleMenu(..)
                    | Action::AlertMenu(..)
                    | Action::CompareMenu(..)
                    | Action::StudyMenu(..)
            )
        });
    }
    actions
}

/// The time at (fractional) bar index `i`, extrapolated past the last bar.
fn time_at_index(chart: &Chart, i: f64) -> Option<i64> {
    if i < 0.0 {
        return None;
    }
    chart.slot_time(i as usize)
}

/// Compared symbols' points on screen bars `first..=last`, in the main
/// pane's units: percent comparisons scaled to start where the chart's
/// first visible close is, plain ones as prices. Overlays (own scale) are
/// left out.
fn compare_points(chart: &Chart, first: usize, last: usize) -> Vec<(usize, Vec<(usize, f64)>)> {
    let n = chart.bars.len();
    if n == 0 || first >= n {
        return Vec::new();
    }
    let base_t = chart.bars[first].time;
    let base = chart.bars[first].close;
    chart
        .compares
        .iter()
        .enumerate()
        .filter(|(_, c)| c.visible && c.mode == CompareMode::Percent)
        .map(|(k, c)| {
            let cbase = c.close_at(base_t).or_else(|| c.shown().first().map(|b| b.close));
            let pts = (first..=last.min(n - 1))
                .filter_map(|j| {
                    let v = c.close_at(chart.bars[j].time)?;
                    match (chart.percent, cbase) {
                        (true, Some(cb)) if cb != 0.0 => Some((j, base * v / cb)),
                        (true, _) => None,
                        (false, _) => Some((j, v)),
                    }
                })
                .collect();
            (k, pts)
        })
        .collect()
}

/// Compared symbols as lines: on the main scale, or on their own.
fn draw_compares(
    p: &Painter,
    chart: &Chart,
    y: &YMap,
    x: &XMap,
    first: usize,
    last: usize,
    owns: &[(usize, Rect, YMap)],
) {
    for (k, pts) in compare_points(chart, first, last) {
        let c = &chart.compares[k];
        let line: Vec<Pos2> = pts.iter().map(|(j, v)| pos2(x.x(*j as f64), y.y(*v))).collect();
        polyline(p, line, Stroke::new(2.0, c32(c.color)));
    }
    let n = chart.bars.len();
    if n == 0 || first >= n {
        return;
    }
    for (ci, _, own) in owns {
        let c = &chart.compares[*ci];
        let line: Vec<Pos2> = (first..=last.min(n - 1))
            .filter_map(|j| c.close_at(chart.bars[j].time).map(|v| pos2(x.x(j as f64), own.y(v))))
            .collect();
        polyline(p, line, Stroke::new(2.0, c32(c.color)));
    }
}

/// What a script drew that's on screen, fitted into a scale: label
/// points (and with `reach`, the room each label takes beyond its point,
/// toward higher then lower prices), the parts of lines in view, boxes
/// overlapping the view and polyline points. `candles`: the scale holds
/// the candles, so labels above or below a bar count there too.
#[allow(clippy::too_many_arguments)]
fn fit_drawings(
    chart: &Chart,
    s: &StudyView,
    tm: &super::draw::TimeMap,
    first: usize,
    last: usize,
    candles: bool,
    invert: bool,
    grow: &mut impl FnMut(f64),
    reach: &mut Vec<(f64, f32, f32)>,
    which: Which,
) {
    use opentern_series::drawings::XLoc;
    let Some(d) = &s.inst.drawings else { return };
    let index = |xv: i64, loc: XLoc| match loc {
        XLoc::BarIndex => xv as f64,
        XLoc::BarTime => tm.index(xv),
    };
    let (a, b) = (first as f64 - 0.5, last as f64 + 0.5);
    let in_view = |i: f64| i >= a && i <= b;
    for l in d.labels.iter().filter(|l| which.takes(l.overlay)) {
        let i = index(l.x, l.xloc);
        if !in_view(i) {
            continue;
        }
        let at = match l.yloc.as_ref() {
            "price" => Some(l.y),
            yloc if candles => (i >= -0.5)
                .then(|| chart.bars.get(i.round() as usize))
                .flatten()
                .map(|b| if yloc == "belowbar" { b.low } else { b.high }),
            _ => None,
        };
        if let Some(v) = at.filter(|v| v.is_finite()) {
            grow(v);
            let (up, down) = super::scripted::label_reach(l, invert);
            reach.push(if invert { (v, down, up) } else { (v, up, down) });
        }
    }
    // A segment's part between the view's edges (not its extensions: a
    // steep extended line would stretch the scale without end).
    let mut segment = |(x1, y1): (f64, f64), (x2, y2): (f64, f64)| {
        if !y1.is_finite() || !y2.is_finite() {
            return;
        }
        let ((x1, y1), (x2, y2)) = if x1 <= x2 {
            ((x1, y1), (x2, y2))
        } else {
            ((x2, y2), (x1, y1))
        };
        if x2 < a || x1 > b {
            return;
        }
        let at = |x: f64| {
            if x2 - x1 < 1e-9 {
                y1
            } else {
                y1 + (y2 - y1) * (x - x1) / (x2 - x1)
            }
        };
        grow(at(x1.max(a)));
        grow(at(x2.min(b)));
    };
    for l in d.lines.iter().filter(|l| which.takes(l.overlay)) {
        segment((index(l.x1, l.xloc), l.y1), (index(l.x2, l.xloc), l.y2));
    }
    for p in d.polylines.iter().filter(|p| which.takes(p.overlay)) {
        for w in p.points.windows(2) {
            segment((index(w[0].0, p.xloc), w[0].1), (index(w[1].0, p.xloc), w[1].1));
        }
        // A single point: a segment of no length.
        if let [(x, y)] = p.points[..] {
            let i = index(x, p.xloc);
            segment((i, y), (i, y));
        }
    }
    for bx in d.boxes.iter().filter(|b| which.takes(b.overlay)) {
        let (l, r) = (index(bx.left, bx.xloc), index(bx.right, bx.xloc));
        if l.min(r) <= b && l.max(r) >= a {
            grow(bx.top);
            grow(bx.bottom);
        }
    }
}

/// Fit prices into the remaining pane height. `labels` (a point, then
/// the pixels a script label reaches toward higher and lower prices) widen
/// a margin only as far as one would otherwise be cut off at that edge, by
/// at most a tenth of the pane: a label at the very top of a short pane
/// may lose its top few pixels, so the plots keep their height (issue #91).
fn auto_range(
    style: &super::ChartStyle,
    lo: f64,
    hi: f64,
    log: bool,
    labels: &[(f64, f32, f32)],
    height: f32,
) -> (f64, f64) {
    // One value at or below zero has no height on a log scale either.
    let (lo, hi) = if log && lo <= 0.0 && hi - lo < 1e-12 {
        let d = if lo == 0.0 { 1.0 } else { lo.abs() * 0.01 };
        (lo - d, hi + d)
    } else {
        (lo, hi)
    };
    let curve = Curve::of(log, lo, hi);
    let (mut lo, mut hi) = (curve.t(lo), curve.t(hi));
    if hi - lo < 1e-12 {
        let d = if log {
            0.01
        } else if lo == 0.0 {
            1.0
        } else {
            lo.abs() * 0.01
        };
        lo -= d;
        hi += d;
    }
    let top = f64::from(style.top_margin.min(25)) / 100.0;
    let bottom = f64::from(style.bottom_margin.min(25)) / 100.0;
    let available = 1.0 - top - bottom;
    // A point at `r` of the way down from the highest price sits
    // `(top + et) + r * (available - et - eb)` of the height from the top;
    // solve each edge for its labels, twice as the edges trade space.
    let h = f64::from(height.max(1.0));
    let cap = 0.1;
    let (mut et, mut eb) = (0.0_f64, 0.0_f64);
    let t = |v: f64| curve.t(v);
    for _ in 0..2 {
        let (mut nt, mut nb) = (0.0_f64, 0.0_f64);
        for &(v, up, down) in labels {
            let r = ((hi - t(v)) / (hi - lo)).clamp(0.0, 1.0);
            // 2 px clear of the edge.
            let need_top = f64::from(up + 2.0) / h;
            if r < 0.999 {
                nt = nt.max((need_top - top - r * (available - eb)) / (1.0 - r));
            }
            let need_bottom = f64::from(down + 2.0) / h;
            let q = 1.0 - r;
            if q < 0.999 {
                nb = nb.max((need_bottom - bottom - q * (available - et)) / (1.0 - q));
            }
        }
        (et, eb) = (nt.clamp(0.0, cap), nb.clamp(0.0, cap));
    }
    let span = (hi - lo) / (available - et - eb);
    let (lo, hi) = (lo - span * (bottom + eb), hi + span * (top + et));
    (curve.inv(lo), curve.inv(hi))
}

/// A compared symbol's own scale over the main pane: fitted to what's in
/// view (TradingView's margins), or where it was dragged to.
/// A pane indicator's own scale over the price chart: fitted to what it
/// shows on screen, with the margins a pane leaves.
fn own_study_ymap(chart: &Chart, s: &StudyView, x: &XMap, first: usize, last: usize, n: usize, rect: Rect) -> YMap {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut grow = |v: f64| {
        if v.is_finite() {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    };
    for pi in 0..s.meta().plots.len() {
        autoscale_plot(s, pi, 0, first, last, n, &mut grow);
    }
    for fi in 0..s.meta().fills.len() {
        autoscale_fill(s, fi, 0, first, last, n, &mut grow);
    }
    for h in s.look.hlines.iter().filter(|h| h.visible) {
        grow(h.value);
    }
    let tm = super::draw::TimeMap {
        bars: &chart.bars,
        step: match chart.bars.as_slice() {
            [.., a, b] => (b.time - a.time).max(1),
            _ => 60_000,
        },
        x: XMap { ..*x },
    };
    let mut reach = Vec::new();
    fit_drawings(
        chart,
        s,
        &tm,
        first,
        last,
        false,
        false,
        &mut grow,
        &mut reach,
        Which::Own,
    );
    let (lo, hi) = if lo.is_finite() {
        auto_range(&chart.style, lo, hi, false, &reach, rect.height())
    } else {
        (0.0, 1.0)
    };
    YMap {
        top: rect.top(),
        bottom: rect.bottom(),
        lo,
        hi,
        log: false,
        invert: false,
    }
}

fn own_ymap(chart: &Chart, c: &super::Compare, first: usize, last: usize, rect: Rect) -> YMap {
    let n = chart.bars.len();
    let log = c.log;
    let (lo, hi) = if c.scale.fitting() && n > 0 && first < n {
        let (lo, hi) = (first..=last.min(n - 1))
            .filter_map(|j| c.close_at(chart.bars[j].time))
            .filter(|v| !log || *v > 0.0)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| (l.min(v), h.max(v)));
        if lo.is_finite() {
            auto_range(&chart.style, lo, hi, log, &[], 1.0)
        } else {
            (if log { 1.0 } else { 0.0 }, if log { 10.0 } else { 1.0 })
        }
    } else {
        (c.scale.lo, c.scale.hi)
    };
    YMap {
        top: rect.top(),
        bottom: rect.bottom(),
        lo,
        hi,
        log,
        invert: false,
    }
}

/// The close a compared symbol's percent labels count from: its close at
/// the first bar on screen.
fn own_base(chart: &Chart, c: &super::Compare, first: usize) -> Option<f64> {
    if !c.pct {
        return None;
    }
    chart
        .bars
        .get(first)
        .and_then(|b| c.close_at(b.time))
        .filter(|v| *v != 0.0)
}

fn own_label(c: &super::Compare, base: Option<f64>, v: f64, d: usize) -> String {
    match base {
        Some(b) => format::signed_pct((v / b - 1.0) * 100.0),
        None => format::price(v, d.max(c.symbol.precision().min(d))),
    }
}

/// Auto, log and percent toggles under a price scale. Returns which was
/// pressed (0, 1, 2).
#[allow(clippy::too_many_arguments)]
fn axis_toggles(
    ui: &mut Ui,
    painter: &Painter,
    t: &Theme,
    pal: &Palette,
    rect: Rect,
    id: Id,
    on: [bool; 3],
    live: bool,
) -> Option<usize> {
    let labels = ["A", "L", "%"];
    let tips = [tr("Auto (fits data to screen)"), tr("Log scale"), tr("Percent scale")];
    let w = ((rect.width() - 8.0) / 3.0).min(22.0);
    let x0 = rect.center().x - w * 1.5;
    let mut hit = None;
    for k in 0..3 {
        let r = Rect::from_center_size(pos2(x0 + w * (k as f32 + 0.5), rect.center().y), vec2(w - 3.0, 18.0));
        let resp = ui.interact(r, id.with(k), if live { Sense::click() } else { Sense::hover() });
        let hov = motion::hover_if(&resp, live && resp.hovered());
        if on[k] {
            painter.rect_filled(r, CornerRadius::same(4), t.accent_soft());
        } else {
            painter.rect_filled(r, CornerRadius::same(4), motion::with_alpha(t.hover_wash(), hov));
        }
        let col = if on[k] {
            t.accent
        } else {
            motion::lerp_color(pal.scale_text, pal.text, hov)
        };
        painter.text(r.center(), Align2::CENTER_CENTER, labels[k], theme::medium(11.0), col);
        if resp.tip(tips[k]).clicked() {
            hit = Some(k);
        }
    }
    hit
}

/// A compared symbol in its own pane, as candles in the chart's colours.
fn draw_compare_candles(p: &Painter, chart: &Chart, c: &super::Compare, y: &YMap, x: &XMap, first: usize, last: usize) {
    let n = chart.bars.len();
    if n == 0 || first >= n {
        return;
    }
    let bw = chart.view.bar_w;
    let body_w = (bw * 0.7).max(1.0);
    let up_c = c32(chart.style.up_body);
    let down_c = c32(chart.style.down_body);
    let mut mesh = egui::Mesh::default();
    let mut prev = None;
    for (j, bar) in chart.bars.iter().enumerate().take(last.min(n - 1) + 1).skip(first) {
        let Some(b) = c.bar_at(bar.time) else {
            continue;
        };
        // Each of its bars once (a daily stock bar under hourly crypto).
        if prev == Some(b.time) {
            continue;
        }
        prev = Some(b.time);
        let col = if b.close >= b.open { up_c } else { down_c };
        let cx = x.x(j as f64);
        let (yo, yc) = (y.y(b.open), y.y(b.close));
        let (yh, yl) = (y.y(b.high), y.y(b.low));
        mesh.add_colored_rect(Rect::from_min_max(pos2(cx - 0.5, yh), pos2(cx + 0.5, yl)), col);
        let (t, bt) = (yo.min(yc), yo.max(yc).max(yo.min(yc) + 1.0));
        mesh.add_colored_rect(
            Rect::from_min_max(pos2(cx - body_w / 2.0, t), pos2(cx + body_w / 2.0, bt)),
            col,
        );
    }
    p.add(egui::Shape::mesh(mesh));
}

/// Nice ticks for a log scale: a linear step chosen per decade.
fn log_ticks(lo: f64, hi: f64, height: f32) -> (Vec<f64>, f64) {
    let curve = Curve::of(true, lo, hi);
    if matches!(curve, Curve::Signed(_)) {
        // Through zero: zero, then round values from the largest down,
        // where there's room for them.
        let most = lo.abs().max(hi.abs());
        let top = most.log10().floor() as i32;
        let y = |v: f64| (curve.t(v) - curve.t(lo)) / (curve.t(hi) - curve.t(lo)) * f64::from(height);
        let mut out = vec![0.0];
        for by in [1.0, 5.0, 2.0] {
            for k in (top - 3..=top).rev() {
                for v in [by * 10f64.powi(k), -by * 10f64.powi(k)] {
                    if v >= lo && v <= hi && out.iter().all(|o| (y(v) - y(*o)).abs() >= 40.0) {
                        out.push(v);
                    }
                }
            }
        }
        let least = out.iter().filter(|v| **v != 0.0).fold(most, |a, v| a.min(v.abs()));
        out.retain(|v| (lo..=hi).contains(v));
        out.sort_by(f64::total_cmp);
        return (out, least.max(1e-12));
    }
    let (vals, step) = scale::price_ticks(lo, hi, height, 48.0);
    // Linear ticks crowd at the top on a log scale; thin them by spacing.
    let y = |v: f64| (v.ln() - lo.ln()) / (hi.ln() - lo.ln()) * height as f64;
    let mut out: Vec<f64> = Vec::new();
    for v in vals {
        if out.last().is_none_or(|p| y(v) - y(*p) >= 40.0) {
            out.push(v);
        }
    }
    (out, step)
}

/// The chart's background: a colour, or a gradient from top to bottom.
fn paint_backdrop(painter: &Painter, full: Rect, pal: &Palette) {
    match pal.bg2 {
        // Top to bottom, as one mesh.
        Some(bottom) => {
            let mut mesh = Mesh::default();
            let i = mesh.vertices.len() as u32;
            for (p, c) in [
                (full.left_top(), pal.bg),
                (full.right_top(), pal.bg),
                (full.right_bottom(), bottom),
                (full.left_bottom(), bottom),
            ] {
                mesh.colored_vertex(p, c);
            }
            mesh.add_triangle(i, i + 1, i + 2);
            mesh.add_triangle(i, i + 2, i + 3);
            painter.add(egui::Shape::mesh(mesh));
        }
        None => {
            painter.rect_filled(full, CornerRadius::ZERO, pal.bg);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_series(
    p: &Painter,
    chart: &Chart,
    y: &YMap,
    x: &XMap,
    first: usize,
    last: usize,
    ppp: f32,
    rect: Rect,
    pal: &Palette,
) {
    let n = chart.bars.len();
    if n == 0 || first >= n {
        return;
    }
    let st = &chart.style;
    let bw = chart.view.bar_w;
    let up_of = |i: usize| bar_color(chart, i, &chart.bars[i]);
    // A rate published once a day has no candles (open = high = low =
    // close): it steps from one value to the next.
    let kind = if opentern_core::daily_only(&chart.symbol.id) && !st.kind.is_line() {
        SeriesKind::StepLine
    } else {
        st.kind
    };
    match kind {
        SeriesKind::Line | SeriesKind::LineMarkers | SeriesKind::StepLine | SeriesKind::Area => {
            let mut pts: Vec<Pos2> = Vec::with_capacity((last - first + 1) * 2);
            for (i, bar) in chart.bars.iter().enumerate().take(last + 1).skip(first) {
                let q = pos2(x.x(i as f64), y.y(bar.close));
                if kind == SeriesKind::StepLine
                    && let Some(prev) = pts.last().copied()
                {
                    pts.push(pos2(q.x, prev.y));
                }
                pts.push(q);
            }
            if kind == SeriesKind::Area {
                let mut mesh = Mesh::default();
                paint::area_under(
                    &mut mesh,
                    &pts,
                    rect.bottom(),
                    c32(st.area_top),
                    c32(st.area_bottom),
                    rect.top(),
                );
                p.add(mesh);
            }
            let stroke = Stroke::new(st.line_width as f32, c32(st.line_color));
            if kind == SeriesKind::LineMarkers && bw >= 3.0 {
                let r = (st.line_width as f32 + 1.5).min(bw * 0.45);
                for q in &pts {
                    p.circle_filled(*q, r, stroke.color);
                }
            }
            polyline(p, pts, stroke);
        }
        SeriesKind::Baseline => {
            // TradingView's baseline: a level at a share of the pane's
            // height; the line and its fill are green above, red below.
            let base_y = rect.bottom() - rect.height() * st.baseline_level.min(100) as f32 / 100.0;
            let (up, down) = (c32(st.baseline_up), c32(st.baseline_down));
            let (up_f, down_f) = (up.gamma_multiply(0.28), down.gamma_multiply(0.28));
            let mut fill = Mesh::default();
            let mut above: Vec<Pos2> = Vec::new();
            let mut below: Vec<Pos2> = Vec::new();
            let mut segs: Vec<(Vec<Pos2>, bool)> = Vec::new();
            let mut cur: Vec<Pos2> = Vec::new();
            let mut cur_up = true;
            let mut prev: Option<Pos2> = None;
            for (i, bar) in chart.bars.iter().enumerate().take(last + 1).skip(first) {
                let q = pos2(x.x(i as f64), y.y(bar.close));
                let q_up = q.y <= base_y;
                if let Some(a) = prev {
                    let a_up = a.y <= base_y;
                    let mut pieces = vec![(a, q)];
                    if a_up != q_up && (q.y - a.y).abs() > 1e-3 {
                        let t = (base_y - a.y) / (q.y - a.y);
                        let m = pos2(a.x + (q.x - a.x) * t, base_y);
                        pieces = vec![(a, m), (m, q)];
                    }
                    for (u, v) in pieces {
                        let seg_up = (u.y + v.y) / 2.0 <= base_y;
                        band_quad(
                            &mut fill,
                            u.x,
                            u.y,
                            base_y,
                            v.x,
                            v.y,
                            base_y,
                            if seg_up { up_f } else { down_f },
                            ppp,
                        );
                        if cur.is_empty() || seg_up != cur_up {
                            if cur.len() >= 2 {
                                segs.push((std::mem::take(&mut cur), cur_up));
                            }
                            cur = vec![u];
                            cur_up = seg_up;
                        }
                        cur.push(v);
                    }
                }
                if q_up {
                    above.push(q);
                } else {
                    below.push(q);
                }
                prev = Some(q);
            }
            if cur.len() >= 2 {
                segs.push((cur, cur_up));
            }
            p.add(fill);
            for (pts, u) in segs {
                polyline(p, pts, Stroke::new(st.line_width as f32, if u { up } else { down }));
            }
            paint::styled_hline(
                p,
                rect.left(),
                rect.right(),
                snap(base_y, ppp),
                Stroke::new(1.0, Color32::from_gray(128).gamma_multiply(0.7)),
                opentern_series::study::LineStyle::Dotted,
            );
        }
        SeriesKind::Columns => {
            let mut mesh = Mesh::default();
            let bars = paint::BarPx::new(bw, ppp, 0.7, false);
            for i in first..=last {
                let up = if i > 0 {
                    chart.bars[i].close >= chart.bars[i - 1].close
                } else {
                    up_of(i)
                };
                let (left, right) = bars.span(x.x(i as f64));
                let (top, bottom) = bars.rows(y.y(chart.bars[i].close), rect.bottom());
                let c = c32(if up { st.up_body } else { st.down_body }).gamma_multiply(0.85);
                rect_mesh(&mut mesh, Rect::from_min_max(pos2(left, top), pos2(right, bottom)), c);
            }
            p.add(mesh);
        }
        SeriesKind::HighLow => {
            let mut mesh = Mesh::default();
            let bars = paint::BarPx::new(bw, ppp, 0.7, false);
            let c = c32(st.line_color);
            for (i, b) in chart.bars.iter().enumerate().take(last + 1).skip(first) {
                let (left, right) = bars.span(x.x(i as f64));
                let (top, bottom) = bars.rows(y.y(b.high), y.y(b.low));
                rect_mesh(&mut mesh, Rect::from_min_max(pos2(left, top), pos2(right, bottom)), c);
            }
            p.add(mesh);
            // High and low values over and under the bars, when there's room.
            if bw >= 38.0 {
                let font = theme::regular(10.5);
                for i in first..=last {
                    let b = &chart.bars[i];
                    let cx = x.x(i as f64);
                    let d = chart.precision();
                    let up = y.up();
                    let (over, under) = if up < 0.0 {
                        (Align2::CENTER_BOTTOM, Align2::CENTER_TOP)
                    } else {
                        (Align2::CENTER_TOP, Align2::CENTER_BOTTOM)
                    };
                    p.text(
                        pos2(cx, y.y(b.high) + up * 2.0),
                        over,
                        format::price(b.high, d),
                        font.clone(),
                        c,
                    );
                    p.text(
                        pos2(cx, y.y(b.low) - up * 2.0),
                        under,
                        format::price(b.low, d),
                        font.clone(),
                        c,
                    );
                }
            }
        }
        SeriesKind::Kagi => {
            // Thick (yang) once a stroke rises above the last shoulder,
            // thin (yin) once it falls below the last waist.
            let (up_c, down_c) = (c32(st.up_body), c32(st.down_body));
            let mut yang = chart.bars.first().is_some_and(|b| b.close >= b.open);
            let (mut shoulder, mut waist) = (f64::NAN, f64::NAN);
            let thick = (st.line_width as f32 + 1.0).max(2.0);
            for (i, bar) in chart.bars.iter().enumerate().take(last + 1) {
                let b = bar;
                let up = b.close >= b.open;
                // Where the stroke changes thickness, if it does.
                let flip = if up && !yang && shoulder.is_finite() && b.close > shoulder {
                    Some(shoulder)
                } else if !up && yang && waist.is_finite() && b.close < waist {
                    Some(waist)
                } else {
                    None
                };
                if i >= first {
                    let cx = x.x(i as f64);
                    let style = |yg: bool| Stroke::new(if yg { thick } else { 1.0 }, if yg { up_c } else { down_c });
                    if i > 0 {
                        let px0 = x.x(i as f64 - 1.0);
                        p.line_segment([pos2(px0, y.y(b.open)), pos2(cx, y.y(b.open))], style(yang));
                    }
                    match flip {
                        Some(lvl) => {
                            p.line_segment([pos2(cx, y.y(b.open)), pos2(cx, y.y(lvl))], style(yang));
                            p.line_segment([pos2(cx, y.y(lvl)), pos2(cx, y.y(b.close))], style(!yang));
                        }
                        None => {
                            p.line_segment([pos2(cx, y.y(b.open)), pos2(cx, y.y(b.close))], style(yang));
                        }
                    }
                }
                if flip.is_some() {
                    yang = !yang;
                }
                if up {
                    shoulder = b.close;
                } else {
                    waist = b.close;
                }
            }
        }
        SeriesKind::PointFigure => {
            let size = chart.brick;
            if size.is_nan() || size <= 0.0 {
                return;
            }
            let box_h = (y.y(0.0) - y.y(size)).abs();
            let cell = (bw * 0.8).min(box_h.max(2.0) * 1.2).max(2.0);
            let (up_c, down_c) = (c32(st.up_body), c32(st.down_body));
            let sw = if cell > 8.0 { 1.5 } else { 1.0 };
            for (i, bar) in chart.bars.iter().enumerate().take(last + 1).skip(first) {
                let b = bar;
                let up = b.close >= b.open;
                let cx = x.x(i as f64);
                let (lo, hi) = ((b.low / size).round() as i64, (b.high / size).round() as i64);
                let boxes = (hi - lo).clamp(0, 2000);
                for k in 0..=boxes {
                    let v = (lo + k) as f64 * size;
                    let cy = y.y(v);
                    if cy < rect.top() - cell || cy > rect.bottom() + cell {
                        continue;
                    }
                    let h = (box_h * 0.42).min(cell * 0.45);
                    let wv = cell * 0.4;
                    if up {
                        let s = Stroke::new(sw, up_c);
                        p.line_segment([pos2(cx - wv, cy - h), pos2(cx + wv, cy + h)], s);
                        p.line_segment([pos2(cx - wv, cy + h), pos2(cx + wv, cy - h)], s);
                    } else {
                        p.add(egui::Shape::ellipse_stroke(
                            pos2(cx, cy),
                            vec2(wv, h),
                            Stroke::new(sw, down_c),
                        ));
                    }
                }
            }
        }
        SeriesKind::Candles
        | SeriesKind::HollowCandles
        | SeriesKind::Bars
        | SeriesKind::HeikinAshi
        | SeriesKind::Renko
        | SeriesKind::LineBreak
        | SeriesKind::Footprint => {
            let bricks = matches!(st.kind, SeriesKind::Renko | SeriesKind::LineBreak);
            let mut bodies = Mesh::default();
            let mut wicks = Mesh::default();
            let bars = paint::BarPx::new(bw, ppp, 0.8, true);
            for i in first..=last {
                if st.kind == SeriesKind::Footprint && super::footprint::draw(p, chart, i, y, x, rect, ppp, pal) {
                    continue;
                }
                let b = &chart.bars[i];
                let up = bar_color(chart, i, b);
                let cx = x.x(i as f64);
                let (yo, yc, yh, yl) = (y.y(b.open), y.y(b.close), y.y(b.high), y.y(b.low));
                // `barcolor` from a script on the chart wins.
                let over = bar_override(chart, i);
                let pick = |u, d| over.unwrap_or_else(|| c32(if up { u } else { d }));
                if st.kind == SeriesKind::Bars {
                    let c = pick(st.up_body, st.down_body);
                    let (left, right) = paint::columns(cx, bars.wick, ppp);
                    let (hi, lo) = bars.rows(yh, yl);
                    rect_mesh(&mut wicks, Rect::from_min_max(pos2(left, hi), pos2(right, lo)), c);
                    // Ticks reach out as far as they can without
                    // touching the next bar.
                    let room = ((bw * ppp).floor() as u32).saturating_sub(bars.wick + 1) / 2;
                    let tick = bars.px(((bw * 0.4 * ppp).round() as u32).min(room).max(1));
                    let (o0, o1) = bars.band(yo, bars.wick);
                    let (c0, c1) = bars.band(yc, bars.wick);
                    rect_mesh(&mut wicks, Rect::from_min_max(pos2(left - tick, o0), pos2(left, o1)), c);
                    rect_mesh(
                        &mut wicks,
                        Rect::from_min_max(pos2(right, c0), pos2(right + tick, c1)),
                        c,
                    );
                    continue;
                }
                let (top, bot) = bars.rows(yo, yc);
                let hollow = st.kind == SeriesKind::HollowCandles && b.close > b.open;
                let filled = st.show_body && !hollow;
                let bc = pick(st.up_border, st.down_border);
                let fill = pick(st.up_body, st.down_body);
                // A border the same colour as the fill would be invisible,
                // unless there is no fill.
                let bordered = (st.show_borders || hollow) && bars.body.is_some() && (!filled || bc != fill);
                if st.show_wick && !bricks {
                    let (left, right) = bars.line(cx);
                    let (hi, lo) = bars.rows(yh, yl);
                    let color = pick(st.up_wick, st.down_wick);
                    // The wick stops at the body, as on TradingView; with
                    // nothing drawn there it runs through, high to low.
                    if filled || bordered {
                        rect_mesh(&mut wicks, Rect::from_min_max(pos2(left, hi), pos2(right, top)), color);
                        rect_mesh(&mut wicks, Rect::from_min_max(pos2(left, bot), pos2(right, lo)), color);
                    } else {
                        rect_mesh(&mut wicks, Rect::from_min_max(pos2(left, hi), pos2(right, lo)), color);
                    }
                }
                let (left, right) = bars.span(cx);
                let body = Rect::from_min_max(pos2(left, top), pos2(right, bot));
                if filled {
                    rect_mesh(&mut bodies, body, fill);
                }
                if bordered {
                    let w = bars.px(bars.wick);
                    rect_mesh(
                        &mut bodies,
                        Rect::from_min_max(body.min, pos2(body.right(), body.top() + w)),
                        bc,
                    );
                    rect_mesh(
                        &mut bodies,
                        Rect::from_min_max(pos2(body.left(), body.bottom() - w), body.max),
                        bc,
                    );
                    rect_mesh(
                        &mut bodies,
                        Rect::from_min_max(body.min, pos2(body.left() + w, body.bottom())),
                        bc,
                    );
                    rect_mesh(
                        &mut bodies,
                        Rect::from_min_max(pos2(body.right() - w, body.top()), body.max),
                        bc,
                    );
                }
            }
            p.add(wicks);
            p.add(bodies);
        }
    }
}

/// One bar's piece of a gradient fill between two plots: strips whose
/// colour runs from the top colour at the top value to the bottom colour
/// at the bottom value (held beyond them), as on TradingView.
fn gradient_band(
    mesh: &mut Mesh,
    x: &XMap,
    y: &YMap,
    (j0, a0, b0): (usize, f64, f64),
    (j1, a1, b1): (usize, f64, f64),
    ((top, top_c), (bottom, bottom_c)): ((f64, Color32), (f64, Color32)),
    ppp: f32,
) {
    const STRIPS: usize = 8;
    let at = |v: f64| {
        let t = if top == bottom {
            0.0
        } else {
            ((top - v) / (top - bottom)).clamp(0.0, 1.0) as f32
        };
        lerp_color(top_c, bottom_c, t)
    };
    let (x0, x1) = (x.x(j0 as f64), x.x(j1 as f64));
    let edge = |u: f64| {
        let (v0, v1) = (a0 + (b0 - a0) * u, a1 + (b1 - a1) * u);
        [(pos2(x0, y.y(v0)), at(v0)), (pos2(x1, y.y(v1)), at(v1))]
    };
    let mut strips: Vec<_> = (0..=STRIPS).map(|k| edge(k as f64 / STRIPS as f64)).collect();
    // The outer edges fade out over a pixel, as `paint::band_quad`'s do,
    // when the band doesn't cross over itself here.
    let (h0, h1) = (
        strips[0][0].0.y - strips[STRIPS][0].0.y,
        strips[0][1].0.y - strips[STRIPS][1].0.y,
    );
    let mut fringes = Vec::new();
    if h0 * h1 > 0.0 && (x1 - x0).abs() > 1e-4 {
        // Which way is out from the first edge: down when it's the lower.
        let out = h0.signum();
        for (k, dir) in [(0, out), (STRIPS, -out)] {
            let e = strips[k];
            let f = paint::feather(x1 - x0, e[1].0.y - e[0].0.y, ppp);
            let room = |h: f32| (h.abs() / (2.0 * STRIPS as f32)).min(f);
            let inner = [
                (e[0].0 - vec2(0.0, dir * room(h0)), e[0].1),
                (e[1].0 - vec2(0.0, dir * room(h1)), e[1].1),
            ];
            let outer = [e[0].0 + vec2(0.0, dir * f), e[1].0 + vec2(0.0, dir * f)];
            fringes.push((inner, outer));
            strips[k] = inner;
        }
    }
    for w in strips.windows(2) {
        let (prev, next) = (w[0], w[1]);
        let i = mesh.vertices.len() as u32;
        for (pos, c) in [prev[0], prev[1], next[1], next[0]] {
            mesh.colored_vertex(pos, c);
        }
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i, i + 2, i + 3);
    }
    let none = Color32::TRANSPARENT;
    for (inner, outer) in fringes {
        paint::quad(
            mesh,
            [
                (inner[0].0.x, inner[0].0.y, inner[0].1),
                (inner[1].0.x, inner[1].0.y, inner[1].1),
                (outer[1].x, outer[1].y, none),
                (outer[0].x, outer[0].y, none),
            ],
        );
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

/// One of a study's fills.
#[allow(clippy::too_many_arguments)]
fn draw_fill(
    p: &Painter,
    s: &StudyView,
    fi: usize,
    y: &YMap,
    x: &XMap,
    first: usize,
    last: usize,
    n: usize,
    rect: Rect,
) {
    let ppp = p.ctx().pixels_per_point();
    let f = &s.meta().fills[fi];
    let look = &s.look.fills[fi];
    if !fill_shown(s, fi) {
        return;
    }
    match f.between {
        FillBetween::HLines(a, b) => {
            let (ha, hb) = (&s.look.hlines[a], &s.look.hlines[b]);
            if !(ha.visible && hb.visible) {
                return;
            }
            let (ya, yb) = (y.y(ha.value), y.y(hb.value));
            let r = Rect::from_min_max(pos2(rect.left(), ya.min(yb)), pos2(rect.right(), ya.max(yb)));
            p.rect_filled(r, CornerRadius::ZERO, c32(look.colors[0]));
        }
        FillBetween::Plots(a, b) => {
            let pa: Vec<(usize, f64, Col)> = plot_points(s, a, first.saturating_sub(1), last + 1, n).collect();
            let pb: std::collections::HashMap<usize, f64> = plot_points(s, b, first.saturating_sub(1), last + 1, n)
                .map(|(j, v, _)| (j, v))
                .collect();
            // Bars where both plots have a value; `fillgaps` bridges the rest.
            let both: Vec<(usize, f64, f64)> = pa
                .iter()
                .filter_map(|&(j, va, _)| Some((j, va, *pb.get(&j)?)))
                .collect();
            let off_a = s.inst.plot_offset(a);
            let src_of = |j: usize| usize::try_from(j as i64 - off_a).ok();
            let start = f.show_last.map_or(0, |k| n.saturating_sub(k));
            let ends = |j: usize| {
                let [top, bottom] = f.gradient?;
                let src = src_of(j)?;
                let value = |k: usize| s.inst.out.plots[k].get(src).copied().filter(|v| v.is_finite());
                // A clear end is kept: fading to `color.new(c, 100)` is
                // the usual gradient, and dropping it drew nothing (#63).
                let color = |k: usize| {
                    let raw = s.inst.out.raw[k].get(src).copied().unwrap_or(0);
                    let c = if raw != 0 {
                        opentern_series::Rgba(raw)
                    } else {
                        let colors = &s.look.plots[k].colors;
                        let ci = s.inst.out.colors[k].get(src).copied().unwrap_or(0) as usize;
                        *colors.get(ci).or(colors.first())?
                    };
                    Some(c32(c))
                };
                Some(((value(top)?, color(top)?), (value(bottom)?, color(bottom)?)))
            };
            let mut mesh = Mesh::default();
            for w in both.windows(2) {
                let ((j0, a0, b0), (j1, a1, b1)) = (w[0], w[1]);
                if (j1 != j0 + 1 && !f.fill_gaps) || src_of(j1).is_none_or(|src| src < start) {
                    continue;
                }
                if f.gradient.is_some() {
                    if let Some(g) = ends(j0) {
                        gradient_band(&mut mesh, x, y, (j0, a0, b0), (j1, a1, b1), g, ppp);
                    }
                    continue;
                }
                let src = src_of(j0).unwrap_or(0);
                let ci = s.inst.out.fills[fi].get(src).copied().unwrap_or(0) as usize;
                let raw = s
                    .inst
                    .out
                    .fill_raw
                    .get(fi)
                    .and_then(|r| r.get(src))
                    .copied()
                    .unwrap_or(0);
                let col = if raw != 0 {
                    c32(opentern_series::Rgba(raw))
                } else {
                    c32(*look.colors.get(ci).unwrap_or(&look.colors[0]))
                };
                band_quad(
                    &mut mesh,
                    x.x(j0 as f64),
                    y.y(a0),
                    y.y(b0),
                    x.x(j1 as f64),
                    y.y(a1),
                    y.y(b1),
                    col,
                    ppp,
                );
            }
            p.add(mesh);
        }
    }
}

/// One of a study's horizontal lines (`hline`), when shown.
fn draw_hline(p: &Painter, h: &super::style::HLineLook, y: &YMap, ppp: f32, rect: Rect) {
    if !h.visible {
        return;
    }
    let yy = snap(y.y(h.value), ppp);
    styled_hline(
        p,
        rect.left(),
        rect.right(),
        yy,
        Stroke::new(h.width as f32, c32(h.color)),
        h.style,
    );
}

/// Where a replay would start: what comes after it greyed out.
fn replay_cut_line(p: &Painter, xx: f32, plot: Rect, pal: &Palette, t: &Theme) {
    let shade = Rect::from_min_max(pos2(xx, plot.top()), plot.max);
    p.rect_filled(shade, CornerRadius::ZERO, motion::with_alpha(pal.bg, 0.6));
    p.vline(xx, plot.y_range(), Stroke::new(1.5, t.accent));
    p.text(
        pos2(xx, plot.top() + 14.0),
        Align2::CENTER_CENTER,
        ph::SCISSORS,
        theme::regular(16.0),
        t.accent,
    );
}

/// A study's painter, cut to the part the agent's sweep has reached (or
/// left, when it's taking the study off).
fn swept(p: &Painter, chart: &Chart, uid: u64, rect: Rect, now: f64) -> Painter {
    // One it hides or takes away fades where it is.
    let left = cursor::shown_in(p.ctx(), Spot::Study(chart.id, uid));
    let mut p = p.clone();
    if left < 1.0 {
        p.multiply_opacity(left);
    }
    match chart.agent.sweep(uid, now) {
        Some(f) => p.with_clip_rect(Rect::from_min_max(
            rect.min,
            pos2(rect.left() + rect.width() * f, rect.bottom()),
        )),
        None => p,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_study(
    p: &Painter,
    bars: &[Bar],
    s: &StudyView,
    pane: u64,
    y: &YMap,
    x: &XMap,
    first: usize,
    last: usize,
    n: usize,
    ppp: f32,
    rect: Rect,
) {
    // As TradingView layers them: fills, plots, then hlines; or, with
    // `explicit_plot_zorder`, in the order the script makes them. Its
    // drawings (lines, boxes, labels, tables) go on top.
    let own = s.pane == pane;
    let order = pine_order(s).and_then(|o| o.layers.as_deref());
    let layer = |l: opentern_pine::Layer| match l {
        opentern_pine::Layer::Fill(i) if i < s.meta().fills.len() && fill_pane(s, i) == Some(pane) => {
            draw_fill(p, s, i, y, x, first, last, n, rect)
        }
        opentern_pine::Layer::Plot(i) if i < s.look.plots.len() => {
            draw_plot(p, bars, s, i, pane, y, x, first, last, n, ppp, rect)
        }
        opentern_pine::Layer::HLine(i) if own => {
            if let Some(h) = s.look.hlines.get(i) {
                draw_hline(p, h, y, ppp, rect)
            }
        }
        _ => {}
    };
    match order {
        Some(layers) => layers.iter().copied().for_each(layer),
        None => {
            (0..s.meta().fills.len()).for_each(|i| layer(opentern_pine::Layer::Fill(i)));
            (0..s.look.plots.len()).for_each(|i| layer(opentern_pine::Layer::Plot(i)));
            (0..s.look.hlines.len()).for_each(|i| layer(opentern_pine::Layer::HLine(i)));
        }
    }
    // Drawings with `force_overlay` go on the price chart; the rest on
    // the study's own pane (and scale).
    if let Some(d) = &s.inst.drawings {
        let which = if !own {
            Which::Overlay
        } else if pane == 0 && s.meta().placement == Placement::Overlay {
            Which::All
        } else {
            Which::Own
        };
        super::scripted::paint(p, d, bars, x, y, rect, which);
    }
}

/// Whether a study has drawings made with `force_overlay`.
fn overlay_drawings(s: &StudyView) -> bool {
    s.inst.drawings.as_ref().is_some_and(|d| {
        d.labels.iter().any(|l| l.overlay)
            || d.lines.iter().any(|l| l.overlay)
            || d.boxes.iter().any(|b| b.overlay)
            || d.polylines.iter().any(|p| p.overlay)
            || d.tables.iter().any(|t| t.overlay)
            || d.linefills.iter().any(|f| f.a.overlay)
    })
}

/// The pane a fill is drawn on: its plots' (two `force_overlay` plots put
/// it on the main chart, issue #63), or the study's for hlines. None when
/// its plots are on different panes.
fn fill_pane(s: &StudyView, fi: usize) -> Option<u64> {
    match s.meta().fills[fi].between {
        FillBetween::HLines(..) => Some(s.pane),
        FillBetween::Plots(a, b) => {
            let (pa, pb) = (s.inst.plot_spec(a).pane(s.pane), s.inst.plot_spec(b).pane(s.pane));
            (pa == pb).then_some(pa)
        }
    }
}

/// A Pine script's layering (`behind_chart`, `explicit_plot_zorder`);
/// None for a built-in or before its first run.
pub(super) fn pine_order(s: &StudyView) -> Option<&opentern_pine::DrawOrder> {
    s.inst
        .latest_state()
        .and_then(|a| a.downcast_ref::<opentern_pine::PineStudy>())
        .map(|p| p.draw_order())
}

/// Whether a study's visuals on the main pane go behind the bars, as
/// TradingView puts them unless a script sets `behind_chart = false`.
pub(super) fn behind_bars(s: &StudyView) -> bool {
    pine_order(s).is_none_or(|o| o.behind)
}

/// One of a study's plots, on `pane`.
#[allow(clippy::too_many_arguments)]
fn draw_plot(
    p: &Painter,
    bars: &[Bar],
    s: &StudyView,
    pi: usize,
    pane: u64,
    y: &YMap,
    x: &XMap,
    first: usize,
    last: usize,
    n: usize,
    ppp: f32,
    rect: Rect,
) {
    let look = &s.look.plots[pi];
    let spec = s.inst.plot_spec(pi);
    if spec.pane(s.pane) != pane || !s.plot_shown(pi, Display::PANE) {
        return;
    }
    let color = |c: Col| match c {
        Col::Pal(ci) => c32(*look.colors.get(ci as usize).unwrap_or(&look.colors[0])),
        Col::Raw(r) => c32(opentern_series::Rgba(r)),
    };
    let style = look.style(spec);
    let width = look.width(spec) as f32;
    let options = spec.options.as_ref();
    let pts: Vec<(usize, f64, Col)> = visible_plot_points(s, pi, first, last, n).collect();
    if let Some(src) = tracked_source(s, pi, n) {
        let ci = s
            .inst
            .out
            .raw
            .get(pi)
            .and_then(|c| c.get(src))
            .copied()
            .filter(|c| *c != 0)
            .map_or_else(|| Col::Pal(s.inst.out.colors[pi][src]), Col::Raw);
        styled_hline(
            p,
            rect.left(),
            rect.right(),
            y.y(s.inst.out.plots[pi][src]),
            Stroke::new(1.0, color(ci)),
            LineStyle::Dotted,
        );
    }
    if options.is_some_and(|o| o.join) && matches!(style, PlotStyle::Circles | PlotStyle::Cross) {
        for pair in pts.windows(2) {
            let [(j0, v0, _), (j1, v1, ci)] = [pair[0], pair[1]];
            p.line_segment(
                [pos2(x.x(j0 as f64), y.y(v0)), pos2(x.x(j1 as f64), y.y(v1))],
                Stroke::new(1.0, color(ci)),
            );
        }
    }
    match style {
        PlotStyle::Line
        | PlotStyle::LineBr
        | PlotStyle::StepLine
        | PlotStyle::StepLineDiamond
        | PlotStyle::StepLineBr => {
            let breaks = matches!(style, PlotStyle::LineBr | PlotStyle::StepLineBr);
            let step = matches!(
                style,
                PlotStyle::StepLine | PlotStyle::StepLineDiamond | PlotStyle::StepLineBr
            );
            let linestyle = look.line_style(spec);
            let mut run: Vec<Pos2> = Vec::new();
            let mut run_col = Col::Pal(0);
            let mut prev_j: Option<usize> = None;
            let flush = |run: &mut Vec<Pos2>, ci: Col| {
                plot_line(p, std::mem::take(run), Stroke::new(width, color(ci)), linestyle);
            };
            for (j, v, ci) in pts {
                let pt = pos2(x.x(j as f64), y.y(v));
                let gap = prev_j.is_some_and(|pj| j != pj + 1);
                if (gap && breaks) || (ci != run_col && !run.is_empty()) {
                    let last_pt = run.last().copied();
                    flush(&mut run, run_col);
                    // Colour changes keep the line joined.
                    if !(gap && breaks)
                        && let Some(lp) = last_pt
                    {
                        run.push(lp);
                    }
                }
                if step && let Some(lp) = run.last().copied() {
                    run.extend(step_turn(lp, pt));
                    if style == PlotStyle::StepLineDiamond && lp.y != pt.y {
                        let d = width.max(2.0);
                        p.add(egui::Shape::convex_polygon(
                            vec![
                                pt - vec2(d, 0.0),
                                pt - vec2(0.0, d),
                                pt + vec2(d, 0.0),
                                pt + vec2(0.0, d),
                            ],
                            color(ci),
                            Stroke::NONE,
                        ));
                    }
                }
                run.push(pt);
                run_col = ci;
                prev_j = Some(j);
            }
            flush(&mut run, run_col);
        }
        PlotStyle::Histogram | PlotStyle::Columns => {
            let base = spec.base;
            let yb = y.y(base).clamp(rect.top(), rect.bottom());
            let bars = paint::BarPx::new(x.bar_w, ppp, 0.8, false);
            // A histogram is a line `width` wide, in whole pixels.
            let line = ((width * ppp).round() as u32).max(1);
            let mut mesh = Mesh::default();
            for (j, v, ci) in pts {
                let cx = x.x(j as f64);
                let (left, right) = if style == PlotStyle::Columns {
                    bars.span(cx)
                } else {
                    paint::columns(cx, line, ppp)
                };
                let (top, bottom) = bars.rows(y.y(v), yb);
                rect_mesh(
                    &mut mesh,
                    Rect::from_min_max(pos2(left, top), pos2(right, bottom)),
                    color(ci),
                );
            }
            p.add(mesh);
        }
        PlotStyle::Area | PlotStyle::AreaBr => {
            let base = y.y(spec.base).clamp(rect.top(), rect.bottom());
            let mut mesh = Mesh::default();
            if options.is_some() {
                let linestyle = if style == PlotStyle::Area {
                    look.line_style(spec)
                } else {
                    LineStyle::Solid
                };
                let mut paths = Vec::new();
                let mut run: Vec<Pos2> = Vec::new();
                let mut run_color = Color32::TRANSPARENT;
                for pair in pts.windows(2) {
                    let [(j0, v0, _), (j1, v1, ci)] = [pair[0], pair[1]];
                    if style == PlotStyle::AreaBr && j1 != j0 + 1 {
                        if !run.is_empty() {
                            paths.push((std::mem::take(&mut run), run_color));
                        }
                        continue;
                    }
                    let line = [pos2(x.x(j0 as f64), y.y(v0)), pos2(x.x(j1 as f64), y.y(v1))];
                    let c = color(ci);
                    let fill = c.gamma_multiply(0.35);
                    paint::area_under(&mut mesh, &line, base, fill, fill, rect.top());
                    if c != run_color && !run.is_empty() {
                        paths.push((std::mem::take(&mut run), run_color));
                    }
                    if run.is_empty() {
                        run.push(line[0]);
                    }
                    run.push(line[1]);
                    run_color = c;
                }
                p.add(mesh);
                paths.push((run, run_color));
                for (line, c) in paths {
                    plot_line(p, line, Stroke::new(width, c), linestyle);
                }
            } else {
                let line = pts
                    .iter()
                    .map(|(j, v, _)| pos2(x.x(*j as f64), y.y(*v)))
                    .collect::<Vec<_>>();
                let c = color(pts.first().map_or(Col::Pal(0), |p| p.2));
                let fill = c.gamma_multiply(0.35);
                paint::area_under(&mut mesh, &line, base, fill, fill, rect.top());
                p.add(mesh);
                polyline(p, line, Stroke::new(width, c));
            }
        }
        PlotStyle::Circles => {
            for (j, v, ci) in pts {
                p.circle_filled(pos2(x.x(j as f64), y.y(v)), width.max(1.0) + 1.0, color(ci));
            }
        }
        PlotStyle::Cross => {
            for (j, v, ci) in pts {
                let c = pos2(x.x(j as f64), y.y(v));
                let r = 2.0 + width.max(1.0);
                let st = Stroke::new(1.5, color(ci));
                p.line_segment([c - vec2(r, 0.0), c + vec2(r, 0.0)], st);
                p.line_segment([c - vec2(0.0, r), c + vec2(0.0, r)], st);
            }
        }
        // Drawn behind the pane and on the bars (`draw_bg`, `bar_override`).
        PlotStyle::Hidden | PlotStyle::Background | PlotStyle::BarColor => {}
        PlotStyle::Candle | PlotStyle::OhlcBar => {
            let candles = style == PlotStyle::Candle;
            let bars = paint::BarPx::new(x.bar_w, ppp, 0.7, true);
            let mut mesh = Mesh::default();
            for (j, _, ci) in pts {
                let Some(src) = s.plot_source(pi, j, n) else { continue };
                let Some([o, h, l, c]) = ohlc(s, pi, src) else { continue };
                let (h, l) = (h.max(o).max(l).max(c), l.min(o).min(h).min(c));
                let col = color(ci);
                let wick = auxiliary(s, pi, src, 0).unwrap_or(col);
                let cx = x.x(j as f64);
                let (left, right) = paint::columns(cx, bars.wick, ppp);
                let (hi, lo) = bars.rows(y.y(h), y.y(l));
                rect_mesh(&mut mesh, Rect::from_min_max(pos2(left, hi), pos2(right, lo)), wick);
                if candles {
                    let (top, bottom) = bars.rows(y.y(o), y.y(c));
                    let (bl, br) = match bars.body {
                        Some(_) => bars.span(cx),
                        None => (left, right),
                    };
                    let body = Rect::from_min_max(pos2(bl, top), pos2(br, bottom));
                    if let Some(border) = auxiliary(s, pi, src, 1) {
                        let stroke = (1.0 / ppp).min(body.width() / 2.0).min(body.height() / 2.0);
                        // Draw the border around the body without covering a transparent fill.
                        for edge in [
                            Rect::from_min_max(body.min, pos2(body.right(), body.top() + stroke)),
                            Rect::from_min_max(pos2(body.left(), body.bottom() - stroke), body.max),
                            Rect::from_min_max(
                                pos2(body.left(), body.top() + stroke),
                                pos2(body.left() + stroke, body.bottom() - stroke),
                            ),
                            Rect::from_min_max(
                                pos2(body.right() - stroke, body.top() + stroke),
                                pos2(body.right(), body.bottom() - stroke),
                            ),
                        ] {
                            rect_mesh(&mut mesh, edge, border);
                        }
                        rect_mesh(&mut mesh, body.shrink(stroke), col);
                    } else {
                        rect_mesh(&mut mesh, body, col);
                    }
                } else {
                    let half = bars.body.map_or(0, |b| b.saturating_sub(bars.wick) / 2);
                    let tick = bars.px(half.max((2.0 * ppp).round() as u32));
                    let (o0, o1) = bars.band(y.y(o), bars.wick);
                    let (c0, c1) = bars.band(y.y(c), bars.wick);
                    rect_mesh(
                        &mut mesh,
                        Rect::from_min_max(pos2(left - tick, o0), pos2(left, o1)),
                        col,
                    );
                    rect_mesh(
                        &mut mesh,
                        Rect::from_min_max(pos2(right, c0), pos2(right + tick, c1)),
                        col,
                    );
                }
            }
            p.add(mesh);
        }
        PlotStyle::Shape => {
            let Some(shape) = &spec.shape else { return };
            let arrow = options.and_then(|o| o.arrow);
            let arrow_max = arrow.map(|arrow| {
                let other = if arrow.up { pi + 1 } else { pi - 1 };
                pts.iter()
                    .map(|p| p.1.abs())
                    .chain(visible_plot_points(s, other, first, last, n).map(|(_, v, _)| v.abs()))
                    .fold(0.0, f64::max)
            });
            for (j, v, ci) in pts {
                // Away from the price, a shape marks a true (non-zero) value.
                if shape.location != Location::Absolute && v == 0.0 {
                    continue;
                }
                let Some(src) = s.plot_source(pi, j, n) else { continue };
                let Some(b) = bars.get(src) else { continue };
                if let Some((arrow, max)) = arrow.zip(arrow_max) {
                    let len = arrow_length(v, max, arrow.min, arrow.max.max(arrow.min));
                    draw_plot_arrow(p, x.x(j as f64), b, y, len, arrow.up, color(ci));
                } else {
                    draw_shape(
                        p,
                        shape,
                        pos2(x.x(j as f64), 0.0),
                        v,
                        b,
                        y,
                        rect,
                        color(ci),
                        options.and_then(|o| o.character.as_deref()),
                        auxiliary(s, pi, src, 0),
                    );
                }
            }
        }
    }
}
/// A strategy's trades: dashed links from entry to exit, an arrow at each
/// fill, and its order label when there's room (TradingView's look).
#[allow(clippy::too_many_arguments)]
fn draw_trades(
    p: &Painter,
    m: &super::TradeMarks,
    bars: &[Bar],
    y: &YMap,
    x: &XMap,
    first: usize,
    last: usize,
    rect: Rect,
) {
    const BUY: Color32 = Color32::from_rgb(0x29, 0x62, 0xFF);
    const SELL: Color32 = Color32::from_rgb(0xF2, 0x36, 0x45);
    for &(a, pa, b, pb, won) in m.links.iter().filter(|_| m.style.links) {
        if b < first || a > last {
            continue;
        }
        let c = if won { BUY } else { SELL }.gamma_multiply(0.7);
        p.extend(egui::Shape::dashed_line(
            &[pos2(x.x(a as f64), y.y(pa)), pos2(x.x(b as f64), y.y(pb))],
            Stroke::new(1.0, c),
            4.0,
            3.0,
        ));
    }
    if m.style.trades {
        draw_execution_marks(p, m, bars, y, x, first, last, rect);
    }
    if let Some((avg, long)) = m.position.filter(|_| m.style.average) {
        let yy = y.y(avg);
        let c = if long { BUY } else { SELL };
        p.extend(egui::Shape::dashed_line(
            &[pos2(rect.left(), yy), pos2(rect.right(), yy)],
            Stroke::new(1.0, c),
            6.0,
            4.0,
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_execution_marks(
    p: &Painter,
    m: &super::TradeMarks,
    bars: &[Bar],
    y: &YMap,
    x: &XMap,
    first: usize,
    last: usize,
    rect: Rect,
) {
    const LONG: Color32 = Color32::from_rgb(0x29, 0x62, 0xFF);
    const SHORT: Color32 = Color32::from_rgb(0xFF, 0x17, 0x44);
    const EXIT: Color32 = Color32::from_rgb(0xD5, 0x00, 0xF9);
    const ARROW_HEIGHT: f32 = 14.0;
    let room = x.bar_w >= 6.0;
    let font = egui::FontId::proportional(10.5);
    let mut stack: std::collections::HashMap<(usize, bool), f32> = std::collections::HashMap::new();

    for f in m.fills.iter().filter(|f| f.bar >= first && f.bar <= last) {
        let Some(bar) = bars.get(f.bar) else { continue };
        let buy = f.qty > 0.0;
        let color = if f.exit {
            EXIT
        } else if buy {
            LONG
        } else {
            SHORT
        };
        let side = if buy { 1.0 } else { -1.0 };
        // Down the screen from a buy's low, up from a sell's high (the
        // other way on an inverted scale).
        let away = -side * y.up();
        let cx = x.x(f.bar as f64);
        let price_y = y.y(f.price);
        let edge = y.y(if buy { bar.low } else { bar.high });
        let candle_edge = if away > 0.0 {
            edge.max(price_y)
        } else {
            edge.min(price_y)
        };
        let offset = stack.entry((f.bar, buy)).or_default();
        let gap = if f.exit { 7.0 } else { 4.0 };
        let tip = candle_edge + away * (gap + *offset);
        let shoulder = tip + away * 5.0;
        let tail = tip + away * ARROW_HEIGHT;
        p.line_segment([pos2(cx, shoulder), pos2(cx, tail)], Stroke::new(3.0, color));
        p.add(egui::Shape::convex_polygon(
            vec![pos2(cx, tip), pos2(cx - 5.0, shoulder), pos2(cx + 5.0, shoulder)],
            color,
            Stroke::NONE,
        ));
        if f.exit {
            let crossbar = tip - away * 3.0;
            p.line_segment(
                [pos2(cx - 5.5, crossbar), pos2(cx + 5.5, crossbar)],
                Stroke::new(1.5, color),
            );
        }
        let price_tip = cx - side * 2.0;
        let price_base = price_tip - side * 5.0;
        p.add(egui::Shape::convex_polygon(
            vec![
                pos2(price_tip, price_y),
                pos2(price_base, price_y - 4.0),
                pos2(price_base, price_y + 4.0),
            ],
            color,
            Stroke::NONE,
        ));

        let mut end = tail;
        if room && (m.style.signal_labels || m.style.quantity) {
            end += away * 4.0;
            let signal = m.style.signal_labels.then(|| f.signal().to_owned());
            let quantity = m.style.quantity.then(|| {
                let sign = if f.qty > 0.0 { '+' } else { '-' };
                format!("{sign}{}", crate::strategy::qty_text(f.qty))
            });
            for text in signal.into_iter().chain(quantity) {
                // In the arrow's colour, as on TradingView.
                let galley = p.layout_no_wrap(text, font.clone(), color);
                let size = galley.size();
                let top = if away > 0.0 { end } else { end - size.y };
                let bounds = Rect::from_min_size(pos2(cx - size.x / 2.0, top), size);
                if bounds.intersects(rect) {
                    p.galley(bounds.min, galley, color);
                }
                end += away * size.y;
            }
        }
        // Stacking offsets include the arrow even when both text rows are hidden.
        *offset += (end - tip).abs() + 8.0;
    }
}

/// When in the day a report came out, or is expected.
pub(crate) fn earnings_when(w: opentern_data::earnings::When) -> &'static str {
    use opentern_data::earnings::When;
    match w {
        When::Before => tr("Before the open"),
        When::During => tr("During market hours"),
        When::After => tr("After the close"),
    }
}

/// One dividend (`D`), split (`S`), rollover (`R`) or earnings (`E` beat, `m` missed, `e`
/// to come) disc, as on TradingView; the Calendar draws the same.
pub(crate) fn corporate_mark(p: &Painter, center: Pos2, r: f32, kind: char) {
    let col = match kind {
        'D' => Color32::from_rgb(0x00, 0x89, 0x7B),
        'S' => Color32::from_rgb(0xFF, 0x98, 0x00),
        'R' => Color32::from_rgb(0x29, 0x62, 0xFF),
        'E' => Color32::from_rgb(0x08, 0x99, 0x81),
        'm' => Color32::from_rgb(0xF2, 0x36, 0x45),
        _ => Color32::from_rgb(0x78, 0x7B, 0x86),
    };
    let kind = if matches!(kind, 'e' | 'm') { 'E' } else { kind };
    p.circle_filled(center, r, col);
    p.text(
        center,
        Align2::CENTER_CENTER,
        kind.to_string(),
        egui::FontId::proportional(r * 1.36),
        Color32::WHITE,
    );
}

/// Dividends (D), splits (S), earnings (E) and a future's move to its next
/// contract (R) along the bottom of the price pane, as on TradingView, with the details on hover.
#[allow(clippy::too_many_arguments)]
fn draw_corporate(p: &Painter, chart: &Chart, x: &XMap, first: usize, last: usize, rect: Rect, hover: Option<Pos2>) {
    let (Some(oldest), Some(newest)) = (chart.bars.first(), chart.bars.last()) else {
        return;
    };
    let none = opentern_data::yahoo::Corporate::default();
    let c = chart.corporate.as_ref().unwrap_or(&none);
    // Those past, and the next one
    // (sugar's are up to five months apart).
    const AHEAD: i64 = 160 * 86_400_000;
    let mut rolls = opentern_core::rollover::rollovers(&chart.symbol.id, oldest.time, newest.time + AHEAD);
    let ahead = rolls.partition_point(|r| r.time <= newest.time);
    rolls.truncate(ahead + 1);
    let mut tip: Option<String> = None;
    let r = 7.0;
    let y = rect.bottom() - r - 6.0;
    let fmt_day = |d: i64| {
        jiff::Timestamp::from_millisecond(d)
            .map(|t| date(&t.to_zoned(jiff::tz::TimeZone::UTC), "%d %b %Y"))
            .unwrap_or_default()
    };
    let items = c
        .dividends
        .iter()
        .map(|(d, a)| {
            (
                *d,
                'D',
                trf!(
                    "Dividend {} {}\nEx-date {}",
                    trim_num(*a),
                    chart.symbol.currency,
                    fmt_day(*d)
                ),
            )
        })
        .chain(c.splits.iter().map(|(d, ratio)| {
            // Yahoo lists Indian bonus issues as splits too.
            let what = if matches!(chart.symbol.exchange(), "NSE" | "BSE") {
                tr("Split or bonus")
            } else {
                tr("Split")
            };
            let text = if *ratio >= 1.0 {
                format!("{what} {}:1", trim_num(*ratio))
            } else {
                trf!("Reverse split 1:{}", trim_num(1.0 / ratio))
            };
            (*d, 'S', trf!("{text}\n{}\nEarlier prices adjusted", fmt_day(*d)))
        }))
        .chain(rolls.iter().map(|r| {
            let text = trf!("Rollover {}", fmt_day(r.time));
            (r.time, 'R', format!("{text}\n{} → {}", r.from, r.to))
        }))
        .map(|(d, kind, text)| (d, None, kind, text));
    // Earnings: green when they beat the estimate, red when they missed,
    // grey when still to come.
    let earnings = c.earnings.iter().map(|e| {
        let num = |v: Option<f64>| v.map(trim_num).unwrap_or_else(|| "—".into());
        let text = match e.eps {
            Some(eps) => {
                let mut t = trf!(
                    "Earnings {}\nReported EPS {}\nEstimate {}",
                    fmt_day(e.time),
                    trim_num(eps),
                    num(e.estimate)
                );
                if let Some(s) = e.surprise {
                    t.push_str(&trf!("\nSurprise {}{:.2}%", if s >= 0.0 { "+" } else { "" }, s));
                }
                t
            }
            None => trf!("Next earnings {}\nEstimate {}", fmt_day(e.time), num(e.estimate)),
        };
        // When it came out, below the date.
        let text = match e.when(&chart.symbol) {
            Some(when) => text.replacen('\n', &format!("\n{}\n", earnings_when(when)), 1),
            None => text,
        };
        let kind = match (e.eps, e.estimate) {
            (None, _) => 'e',
            (Some(a), Some(est)) if a < est => 'm',
            _ => 'E',
        };
        (e.time, e.at, kind, text)
    });
    let (n, from, to) = (chart.bars.len(), first as f64, last as f64);
    for (day, moment, kind, text) in items.chain(earnings) {
        let Some(at) = chart.event_index(day, moment) else {
            continue;
        };
        // (Past the newest bar, the pane's edge decides below.)
        if at < from || (at > to && at < n as f64) {
            continue;
        }
        let center = pos2(x.x(at), y);
        if center.x < rect.left() || center.x > rect.right() {
            continue;
        }
        corporate_mark(p, center, r, kind);
        if hover.is_some_and(|h| h.distance(center) <= r + 2.0) {
            tip = Some(text);
        }
    }
    if let Some(text) = tip {
        crate::tip::at(p.ctx(), p.layer_id(), Id::new("corporate-tip"), None, &text);
    }
}

/// Pre-market, after-hours and overnight bars on a soft background, as on
/// TradingView with EXT on. The hours are the calendar's: after hours run
/// 13:00 to 17:00 New York when the market closes early (issue #155).
fn draw_ext_hours(p: &Painter, chart: &Chart, x: &XMap, first: usize, last: usize, rect: Rect) {
    if !chart.shows_ext() || chart.bars.is_empty() {
        return;
    }
    use opentern_core::calendar::{Extended, us_hours};
    let half = x.bar_w / 2.0;
    // The stretch the last bar was in, and when it ends.
    let mut hours: (Option<Extended>, i64) = (None, i64::MIN);
    let mut run: Option<(usize, usize, Color32)> = None;
    let flush = |run: Option<(usize, usize, Color32)>| {
        if let Some((a, b, c)) = run {
            let r = Rect::from_x_y_ranges(x.x(a as f64) - half..=x.x(b as f64) + half, rect.y_range());
            p.rect_filled(r.intersect(rect), 0.0, c);
        }
    };
    for (i, bar) in chart
        .bars
        .iter()
        .enumerate()
        .take(last.min(chart.bars.len() - 1) + 1)
        .skip(first)
    {
        if bar.time >= hours.1 {
            hours = us_hours(bar.time).unwrap_or((None, bar.time));
        }
        let c = hours.0.map(|e| chart.style.session_stripe(e));
        match (c, run) {
            (Some(c), Some((a, _, rc))) if rc == c => run = Some((a, i, c)),
            (Some(c), r) => {
                flush(r);
                run = Some((i, i, c));
            }
            (None, r) => {
                flush(r);
                run = None;
            }
        }
    }
    flush(run);
}

/// The FOMC's target range on each visible bar of the Fed funds rate
/// (the range on the bar's last day): (bar, from, to). Empty for other
/// symbols, or before the rate has loaded.
fn target_band(chart: &Chart, first: usize, last: usize) -> Vec<(usize, f64, f64)> {
    let n = chart.bars.len();
    if !opentern_core::daily_only(&chart.symbol.id) || n == 0 || first >= n {
        return Vec::new();
    }
    let days = opentern_data::nyfed::targets();
    let mut out = Vec::new();
    for i in first..=last.min(n - 1) {
        let end = chart.bars.get(i + 1).map_or(i64::MAX, |b| b.time);
        let k = days.partition_point(|d| d.time < end);
        if let Some((lo, hi)) = k.checked_sub(1).and_then(|k| days[k].target) {
            out.push((i, lo, hi));
        }
    }
    out
}

/// The target range as a soft band behind the rate, stepping where the
/// Fed moved it (a single target before Dec 2008 shows as a thin line).
#[allow(clippy::too_many_arguments)]
fn draw_target_band(p: &Painter, chart: &Chart, y: &YMap, x: &XMap, first: usize, last: usize, rect: Rect) {
    let band = target_band(chart, first, last);
    if band.is_empty() {
        return;
    }
    let fill = c32(chart.style.line_color).gamma_multiply(0.14);
    let half = x.bar_w / 2.0;
    let mut k = 0;
    while k < band.len() {
        // One rectangle per run of bars with the same range.
        let (a, lo, hi) = band[k];
        let mut b = a;
        while k + 1 < band.len() && band[k + 1].1 == lo && band[k + 1].2 == hi && band[k + 1].0 == b + 1 {
            k += 1;
            b = band[k].0;
        }
        let (top, bottom) = y.span(hi, lo);
        let r = Rect::from_x_y_ranges(
            x.x(a as f64) - half..=x.x(b as f64) + half,
            top.min(bottom - 1.0)..=bottom,
        );
        p.rect_filled(r.intersect(rect), 0.0, fill);
        k += 1;
    }
}

fn trim_num(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A paper line's tag at the left edge, and the × beside it.
fn paper_geom(p: &Painter, text: String, yy: f32, rect: Rect) -> (std::sync::Arc<egui::Galley>, Rect, Rect) {
    let g = p.layout_no_wrap(text, egui::FontId::proportional(11.0), Color32::PLACEHOLDER);
    let tag = Rect::from_min_size(
        pos2(rect.left() + 8.0, yy - g.size().y / 2.0 - 2.0),
        g.size() + vec2(10.0, 4.0),
    );
    let close = Rect::from_min_size(pos2(tag.right() + 2.0, tag.top()), vec2(tag.height(), tag.height()));
    (g, tag, close)
}

/// The paper account's position (solid) and orders (dashed), with a tag
/// at the left edge (drag an order's tag to move it; × cancels).
fn draw_paper(p: &Painter, t: &Theme, lines: &[super::PaperLine], drag: Option<(u64, f64)>, y: &YMap, rect: Rect) {
    const BUY: Color32 = Color32::from_rgb(0x29, 0x62, 0xFF);
    const SELL: Color32 = Color32::from_rgb(0xF2, 0x36, 0x45);
    for l in lines {
        let price = match (drag, l.order) {
            (Some((id, v)), Some(o)) if id == o => v,
            _ => l.price,
        };
        let yy = y.y(price);
        if yy < rect.top() || yy > rect.bottom() {
            continue;
        }
        // A take profit is a gain and a stop loss a loss, whichever side
        // the order is.
        let c = match l.exit {
            Some(e) if e.take_profit => t.up(),
            Some(_) => t.down(),
            None if l.buy => BUY,
            None => SELL,
        };
        let ink = l.exit.map_or(Color32::WHITE, |_| paint::text_on(c));
        if l.position {
            p.hline(rect.x_range(), yy, Stroke::new(1.0, c));
        } else {
            p.extend(egui::Shape::dashed_line(
                &[pos2(rect.left(), yy), pos2(rect.right(), yy)],
                Stroke::new(1.0, c),
                5.0,
                4.0,
            ));
        }
        let (g, r, close) = paper_geom(p, l.text(price), yy, rect);
        p.rect_filled(r, CornerRadius::same(3), c);
        p.galley(r.min + vec2(5.0, 2.0), g, ink);
        p.rect_filled(close, CornerRadius::same(3), c);
        let m = close.center();
        let s = 3.0;
        let st = Stroke::new(1.4, ink);
        p.line_segment([m + vec2(-s, -s), m + vec2(s, s)], st);
        p.line_segment([m + vec2(-s, s), m + vec2(s, -s)], st);
        if drag.is_some_and(|(id, _)| Some(id) == l.order) {
            // The price it will move to, at the right edge.
            let txt = p.layout_no_wrap(format!("{price}"), egui::FontId::proportional(11.0), ink);
            let pr = Rect::from_min_size(
                pos2(rect.right() - txt.size().x - 14.0, yy - txt.size().y / 2.0 - 2.0),
                txt.size() + vec2(10.0, 4.0),
            );
            p.rect_filled(pr, CornerRadius::same(3), c);
            p.galley(pr.min + vec2(5.0, 2.0), txt, ink);
        }
    }
}

/// One `plotshape`/`plotchar` marker.
#[allow(clippy::too_many_arguments)]
/// A step line turns halfway between bars, as on TradingView.
fn step_turn(from: Pos2, to: Pos2) -> [Pos2; 2] {
    let x = (from.x + to.x) / 2.0;
    [pos2(x, from.y), pos2(x, to.y)]
}

fn plot_line(p: &Painter, points: Vec<Pos2>, stroke: Stroke, style: LineStyle) {
    if points.len() < 2 {
        polyline(p, points, stroke);
        return;
    }
    match style {
        LineStyle::Solid => polyline(p, points, stroke),
        LineStyle::Dashed => p.extend(egui::Shape::dashed_line(&points, stroke, 6.0, 4.0)),
        LineStyle::Dotted => p.extend(egui::Shape::dotted_line(&points, stroke.color, 3.0, stroke.width / 2.0)),
    }
}

fn arrow_length(value: f64, largest: f64, min: f32, max: f32) -> f32 {
    let relative = if largest > 0.0 {
        (value.abs() / largest).min(1.0) as f32
    } else {
        0.0
    };
    min + (max - min) * relative
}

fn draw_plot_arrow(p: &Painter, x: f32, bar: &Bar, y: &YMap, len: f32, up: bool, color: Color32) {
    let (price, dir) = if up { (bar.low, -y.up()) } else { (bar.high, y.up()) };
    let tip = pos2(x, y.y(price) + 4.0 * dir);
    let head = len.min(7.0);
    let base = tip + vec2(0.0, head * dir);
    p.line_segment([base, tip + vec2(0.0, len * dir)], Stroke::new(2.0, color));
    p.add(egui::Shape::convex_polygon(
        vec![tip, base + vec2(head / 2.0, 0.0), base - vec2(head / 2.0, 0.0)],
        color,
        Stroke::NONE,
    ));
}

#[allow(clippy::too_many_arguments)]
fn draw_shape(
    p: &Painter,
    spec: &opentern_series::study::ShapeSpec,
    at: Pos2,
    v: f64,
    b: &Bar,
    y: &YMap,
    rect: Rect,
    c: Color32,
    character: Option<&str>,
    text_color: Option<Color32>,
) {
    use opentern_series::study::ShapeKind;
    let sz = spec.size;
    let gap = 4.0;
    let (cy, below) = match spec.location {
        Location::AboveBar => (y.y(b.high) + y.up() * (gap + sz / 2.0), y.invert),
        Location::BelowBar => (y.y(b.low) - y.up() * (gap + sz / 2.0), !y.invert),
        Location::Top => (rect.top() + gap + sz / 2.0, false),
        Location::Bottom => (rect.bottom() - gap - sz / 2.0, true),
        Location::Absolute => (y.y(v), false),
    };
    let c0 = pos2(at.x, cy);
    let h = sz / 2.0;
    let tri = |up: bool| {
        let d = if up { -1.0 } else { 1.0 };
        vec![c0 + vec2(0.0, d * h), c0 + vec2(h, -d * h), c0 + vec2(-h, -d * h)]
    };
    match spec.kind {
        ShapeKind::TriangleUp | ShapeKind::TriangleDown => {
            p.add(egui::Shape::convex_polygon(
                tri(spec.kind == ShapeKind::TriangleUp),
                c,
                Stroke::NONE,
            ));
        }
        ShapeKind::ArrowUp | ShapeKind::ArrowDown => {
            let d = if spec.kind == ShapeKind::ArrowUp { -1.0 } else { 1.0 };
            p.add(egui::Shape::convex_polygon(
                vec![c0 + vec2(0.0, d * h), c0 + vec2(h, 0.0), c0 - vec2(h, 0.0)],
                c,
                Stroke::NONE,
            ));
            p.line_segment([c0, c0 - vec2(0.0, d * h)], Stroke::new(sz / 3.0, c));
        }
        ShapeKind::Circle => {
            p.circle_filled(c0, h, c);
        }
        ShapeKind::Square => {
            p.rect_filled(Rect::from_center_size(c0, vec2(sz, sz)), CornerRadius::ZERO, c);
        }
        ShapeKind::Diamond => {
            p.add(egui::Shape::convex_polygon(
                vec![
                    c0 + vec2(0.0, -h),
                    c0 + vec2(h, 0.0),
                    c0 + vec2(0.0, h),
                    c0 + vec2(-h, 0.0),
                ],
                c,
                Stroke::NONE,
            ));
        }
        ShapeKind::Cross => {
            p.line_segment([c0 - vec2(h, 0.0), c0 + vec2(h, 0.0)], Stroke::new(2.0, c));
            p.line_segment([c0 - vec2(0.0, h), c0 + vec2(0.0, h)], Stroke::new(2.0, c));
        }
        ShapeKind::XCross => {
            p.line_segment([c0 - vec2(h, h), c0 + vec2(h, h)], Stroke::new(2.0, c));
            p.line_segment([c0 - vec2(h, -h), c0 + vec2(h, -h)], Stroke::new(2.0, c));
        }
        ShapeKind::Flag => {
            p.line_segment([c0 + vec2(-h * 0.6, h), c0 + vec2(-h * 0.6, -h)], Stroke::new(1.5, c));
            p.add(egui::Shape::convex_polygon(
                vec![
                    c0 + vec2(-h * 0.6, -h),
                    c0 + vec2(h, -h * 0.5),
                    c0 + vec2(-h * 0.6, 0.0),
                ],
                c,
                Stroke::NONE,
            ));
        }
        ShapeKind::LabelUp | ShapeKind::LabelDown => {
            let text = if spec.text.is_empty() { " " } else { spec.text };
            let text_color = text_color.unwrap_or_else(|| paint::text_on(c));
            let g = p.layout_no_wrap(text.to_string(), theme::medium(11.0), text_color);
            let r = Rect::from_center_size(c0, g.size() + vec2(10.0, 6.0));
            p.rect_filled(r, CornerRadius::same(3), c);
            p.galley(r.min + vec2(5.0, 3.0), g, text_color);
            return;
        }
        ShapeKind::Char => {
            p.text(
                c0,
                Align2::CENTER_CENTER,
                character.unwrap_or(spec.text),
                theme::medium(sz),
                c,
            );
            if character.is_none() {
                return;
            }
        }
    }
    if !spec.text.is_empty() {
        let ty = if below { c0.y + h + 8.0 } else { c0.y - h - 8.0 };
        p.text(
            pos2(c0.x, ty),
            Align2::CENTER_CENTER,
            spec.text,
            theme::regular(11.0),
            text_color.unwrap_or(c),
        );
    }
}

/// The status line of each pane: symbol and OHLC on the main pane, one row
/// per study with its values, and the eye / settings / remove buttons on
/// hover.
/// Room for a study row's buttons (eye, settings, source, remove, more).
const LEGEND_BUTTONS: f32 = 5.0 * (LEGEND_BTN + 2.0);
/// A study row's button, and the row's height.
const LEGEND_BTN: f32 = 24.0;
const STUDY_ROW: f32 = 24.0;

/// With the symbol's logo at the legend's left, the rows under it start
/// this far in, so their first letters sit under the logo's middle rather
/// than its edge. A compare row's smaller logo shares that middle.
const LOGO_TEXT_INSET: f32 = 4.0;

/// A row of the title block under the symbol's own row.
const LEGEND_SUB_ROW: f32 = 18.0;
/// Between cells on a row, and between the title block's two columns.
const CELL_GAP: f32 = 8.0;
const COLUMN_GAP: f32 = 14.0;

/// One cell of the legend's title block: a label and its value (or a lone
/// value), laid out, painted `gap` apart.
struct LegendCell {
    parts: Vec<std::sync::Arc<egui::Galley>>,
    gap: f32,
}

impl LegendCell {
    fn width(&self) -> f32 {
        self.parts.iter().map(|g| g.size().x).sum::<f32>() + self.gap * self.parts.len().saturating_sub(1) as f32
    }

    fn paint(self, painter: &egui::Painter, at: Pos2) -> Rect {
        let mut r = Rect::from_min_size(at, vec2(0.0, 0.0));
        let mut x = at.x;
        for g in self.parts {
            let size = g.size();
            painter.galley(pos2(x, at.y), g, Color32::PLACEHOLDER);
            r = r.union(Rect::from_min_size(pos2(x, at.y), size));
            x += size.x + self.gap;
        }
        r
    }
}

/// A row of an indicator's values under its name.
const STUDY_SUB_ROW: f32 = 20.0;

/// Where an indicator's values go, as (row, x) per value; row 0 is its
/// name's. Beside the name (from `beside`) while they all fit; else on
/// rows under it from `indent`, as many to a row as fit, so they keep
/// together rather than run off the pane. With no name shown they start
/// on its row.
fn study_values(widths: &[f32], beside: f32, indent: f32, right: f32) -> Vec<(usize, f32)> {
    let (mut row, mut x) = if beside + cells_span(widths) <= right || beside <= indent {
        (0, beside)
    } else {
        (1, indent)
    };
    let mut first = true;
    let mut out = Vec::with_capacity(widths.len());
    for &w in widths {
        if !first && x + w > right {
            row += 1;
            x = indent;
        }
        out.push((row, x));
        x += w + CELL_GAP;
        first = false;
    }
    out
}

/// The width of cells side by side.
fn cells_span(cells: &[f32]) -> f32 {
    cells.iter().sum::<f32>() + CELL_GAP * cells.len().saturating_sub(1) as f32
}

/// Where the cells after the symbol's title go, as (row, x) per cell;
/// row 0 is the title's own. `groups` hold cell widths: funding first when
/// shown, then from `first_value` the bar's values (O H L C, then change
/// and volume), which move as one. The narrower the pane, the further it
/// goes, one step at a time:
/// 1. on the title's row, after `inline_x`, in order while they fit (the
///    values only all together);
/// 2. under the title from `indent`, whole groups to a row, as many as fit;
/// 3. two aligned columns: a group's cells in pairs (O H, L C, change and
///    volume), a lone cell on its own row;
/// 4. one cell to a row.
///
/// A row never splits a cell, and the values never scatter one by one.
fn title_block(
    groups: &[Vec<f32>],
    first_value: usize,
    inline_x: f32,
    indent: f32,
    right: f32,
) -> Vec<Vec<(usize, f32)>> {
    let mut out: Vec<Vec<(usize, f32)>> = groups.iter().map(|g| Vec::with_capacity(g.len())).collect();
    let mut x = inline_x;
    let mut k = 0;
    while k < groups.len() {
        let upto = if k >= first_value { groups.len() } else { k + 1 };
        let cells: Vec<f32> = groups[k..upto].iter().flatten().copied().collect();
        if x + cells_span(&cells) > right {
            break;
        }
        for (g, group) in groups.iter().enumerate().take(upto).skip(k) {
            for &w in group {
                out[g].push((0, x));
                x += w + CELL_GAP;
            }
        }
        k = upto;
    }
    let rest = k..groups.len();
    if rest.is_empty() {
        return out;
    }
    // 2. Whole groups under the title.
    if groups[rest.clone()].iter().all(|g| indent + cells_span(g) <= right) {
        let (mut row, mut x) = (1, indent);
        for g in rest {
            if x > indent && x + cells_span(&groups[g]) > right {
                row += 1;
                x = indent;
            }
            for &w in &groups[g] {
                out[g].push((row, x));
                x += w + CELL_GAP;
            }
        }
        return out;
    }
    // 3. Two columns, shared by every group so they line up.
    let paired = |g: &Vec<f32>| g.len() > 1;
    let first_col = groups[rest.clone()]
        .iter()
        .filter(|g| paired(g))
        .flat_map(|g| g.iter().step_by(2))
        .fold(0.0f32, |a, &w| a.max(w));
    let second_x = indent + first_col + COLUMN_GAP;
    let fits = groups[rest.clone()]
        .iter()
        .filter(|g| paired(g))
        .flat_map(|g| g.iter().skip(1).step_by(2))
        .all(|&w| second_x + w <= right);
    let mut row = 0;
    for g in rest {
        for (j, _) in groups[g].iter().enumerate() {
            if fits && paired(&groups[g]) {
                if j % 2 == 0 {
                    row += 1;
                }
                out[g].push((row, if j % 2 == 0 { indent } else { second_x }));
            } else {
                // 4. One to a row.
                row += 1;
                out[g].push((row, indent));
            }
        }
    }
    out
}

/// A pane (not the main one) whose indicators are all hidden.
fn pane_folded(chart: &Chart, pane: u64) -> bool {
    let mut studies = chart.studies.iter().filter(|s| s.pane == pane).peekable();
    pane != 0 && studies.peek().is_some() && studies.all(|s| !s.visible)
}

/// Each pane's height. A pane whose indicators are all hidden eases down
/// to a strip that still shows their legend rows (so they can be shown
/// again), and back up when one is shown; the other panes share the
/// height it frees.
fn pane_heights(ctx: &egui::Context, chart: &Chart, total: f32, total_w: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(chart.panes.len());
    let mut open = Vec::with_capacity(chart.panes.len());
    let mut freed = 0.0;
    for p in &chart.panes {
        let full = total * p.weight.max(0.05) / total_w;
        let rows = chart.studies.iter().filter(|s| s.pane == p.id).count();
        let hidden = pane_folded(chart, p.id);
        let t = crate::motion::glide(ctx, Id::new(("pane-fold", chart.id, p.id)), hidden);
        let strip = (8.0 + rows as f32 * LEGEND_ROW + 4.0).min(full);
        let h = crate::motion::lerp(full, strip, t);
        freed += full - h;
        out.push(h);
        open.push(!hidden);
    }
    let room: f32 = out.iter().zip(&open).filter(|(_, o)| **o).map(|(h, _)| *h).sum();
    if room > 0.0 {
        for (h, o) in out.iter_mut().zip(&open) {
            if *o {
                *h += freed * *h / room;
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn legend(
    ui: &mut Ui,
    chart: &mut Chart,
    geos: &[PaneGeo],
    idx: Option<usize>,
    pal: &Palette,
    t: &Theme,
    actions: &mut Vec<Action>,
    logos: Option<&crate::logos::Logos>,
) {
    // Clipped to the plot, so a long legend never runs into the scale.
    let plot = geos.iter().fold(egui::Rect::NOTHING, |r, g| r.union(g.rect));
    let painter = ui.painter().with_clip_rect(plot);
    let font = theme::regular(12.5);
    let bold = theme::semibold(13.0);
    let n = chart.bars.len();
    let st = chart.style.clone();
    let prec = chart.precision();
    for (k, g) in geos.iter().enumerate() {
        // Each pane's legend stays inside its pane.
        let painter = painter.with_clip_rect(g.rect.intersect(plot));
        let pane_id = chart.panes[k].id;
        let mut pos = g.rect.left_top() + vec2(10.0, 8.0);
        // Rows' text starts under the logo's middle (`LOGO_TEXT_INSET`);
        // their backing and hover keep the legend's left edge.
        let inset = if logos.is_some() { LOGO_TEXT_INSET } else { 0.0 };
        if k == 0 && st.show_title {
            let slot = painter.add(egui::Shape::Noop);
            let tpos = match logos {
                Some(_) => pos + vec2(24.0, 0.0),
                None => pos,
            };
            // The title, one line: "BTCUSDT · 1h · BINANCE". The gaps around
            // its dots are wider than a space, so the interval's wash (a
            // button, below) stays clear of the dots on either side.
            let ticker = chart.symbol.ticker();
            let interval = chart.tf.label();
            let exchange = chart.symbol.exchange();
            let space = painter.layout_no_wrap(" ".into(), bold.clone(), pal.text).size().x;
            let lead = (TITLE_GAP - space).max(0.0);
            let title = |parts: &[&str]| {
                let format = egui::TextFormat::simple(bold.clone(), pal.text);
                let mut job = egui::text::LayoutJob::default();
                for (i, part) in parts.iter().enumerate() {
                    if i > 0 {
                        job.append(" ·", lead, format.clone());
                        job.append(" ", lead, format.clone());
                    }
                    job.append(part, 0.0, format.clone());
                }
                painter.layout_job(job)
            };
            let room = g.rect.right() - 6.0 - tpos.x;
            // On a pane too narrow for the whole title, the exchange goes.
            let mut galley = title(&[ticker, &interval, exchange]);
            if galley.size().x + 24.0 > room {
                galley = title(&[ticker, &interval]);
            }
            if let Some(l) = logos {
                l.paint(&painter, t, &chart.symbol, pos + vec2(9.0, 8.5), 9.0);
            }
            // Where the interval's glyphs are: one glyph a character, after
            // the ticker and " · ".
            let first = ticker.chars().count() + 3;
            let last = first + interval.chars().count().max(1) - 1;
            let tf_text = galley
                .rows
                .first()
                .and_then(|row| {
                    let (a, b) = (row.row.glyphs.get(first)?, row.row.glyphs.get(last)?);
                    let at = tpos + row.pos.to_vec2();
                    Some(Rect::from_x_y_ranges(
                        at.x + a.pos.x..=at.x + b.max_x(),
                        at.y..=at.y + row.row.size.y,
                    ))
                })
                .unwrap_or(Rect::NOTHING);
            let tf_slot = painter.add(egui::Shape::Noop);
            let r = Rect::from_min_size(tpos, galley.size());
            painter.galley(tpos, galley, pal.text);
            // The interval opens the intervals menu, so a chart with no top
            // bar of its own (in its own window) can change it too. Its wash
            // shows on hover and while its menu is open.
            let tf_rect = tf_text.expand2(vec2(TITLE_WASH_X, 1.0));
            let tf_resp = ui
                .interact(tf_rect, Id::new(("legend-tf", chart.id)), Sense::click())
                .tip(tr("Intervals"));
            if tf_resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if tf_resp.hovered() || interval_menu_open(ui.ctx()) == Some(chart.id) {
                painter.set(
                    tf_slot,
                    egui::epaint::RectShape::filled(tf_rect, CornerRadius::same(4), t.hover_wash()),
                );
            }
            if tf_resp.clicked() {
                actions.push(Action::IntervalMenu(tf_rect));
            }
            let mut xx = r.right() + 10.0;
            // The extended hours' name, where it would go, and its tooltip.
            let mut session_name = None;
            // Market open or closed (not for crypto, which never closes,
            // nor a rate published once a day).
            let market = opentern_core::calendar::Market::of(&chart.symbol);
            let daily_only = opentern_core::daily_only(&chart.symbol.id);
            if daily_only {
                xx = daily_rate_tags(ui, &painter, pal, chart, idx, xx, pos.y);
            } else if market != opentern_core::calendar::Market::Crypto {
                let now = jiff::Timestamp::now().as_millisecond();
                let state = opentern_core::calendar::state(market, now);
                let (col, tip) = match &state {
                    opentern_core::calendar::State::Open => (t.pos, tr("Market open").to_string()),
                    opentern_core::calendar::State::Closed(next) => {
                        let when = next
                            .and_then(|n| jiff::Timestamp::from_millisecond(n).ok())
                            .map(|ts| trf!(" · opens {}", date(&ts.to_zoned(chart.tz.clone()), "%a %H:%M")))
                            .unwrap_or_default();
                        (t.text3, trf!("Market closed{when}"))
                    }
                };
                let c = pos2(xx + 3.0, pos.y + 9.0);
                // Extended hours: TradingView's sun, moon, or moon and
                // stars, with the price in the tooltip.
                let mut name_at = None;
                let (tip, w) = match chart.extended_session() {
                    Some(session) => {
                        let col = st.session_color(t, session);
                        painter.text(
                            c + vec2(3.0, 0.0),
                            Align2::CENTER_CENTER,
                            crate::chart::extended_icon(session),
                            theme::regular(13.0),
                            col,
                        );
                        let name = tr(session.label());
                        if st.show_session {
                            let g = painter.layout_no_wrap(name.to_string(), font.clone(), col);
                            name_at = Some((g, xx + 17.0));
                        }
                        let tip = match chart.extended_now() {
                            Some(e) => {
                                let ch = e.price - e.base;
                                format!(
                                    "{name} {} {}{} ({})\n{tip}",
                                    format::price(e.price, prec),
                                    if ch >= 0.0 { "+" } else { "" },
                                    format::price(ch, prec),
                                    format::signed_pct(e.change()),
                                )
                            }
                            None => format!("{name}\n{tip}"),
                        };
                        (tip, 20.0)
                    }
                    None => {
                        painter.circle_filled(c, 3.5, col);
                        (tip, 14.0)
                    }
                };
                let hit = Rect::from_center_size(c + vec2((w - 14.0) / 2.0, 0.0), vec2(w, 14.0));
                ui.interact(hit, ui.id().with("market-state"), Sense::hover())
                    .tip(tip.clone());
                xx += w + 2.0;
                session_name = name_at.map(|(g, x)| (g, x, xx, tip));
            }
            // Free prices that run behind the exchange (CME's rule; B3 on Yahoo).
            if let Some(min) = opentern_data::hub::delayed_minutes(&chart.symbol) {
                let g = painter.layout_no_wrap(trf!("Delayed {min} min"), theme::regular(11.0), t.warn);
                let r = Rect::from_min_size(pos2(xx + 4.0, pos.y + 1.0), g.size() + vec2(10.0, 2.0));
                painter.rect_filled(r, CornerRadius::same(4), t.warn.gamma_multiply(0.14));
                painter.galley(r.min + vec2(5.0, 1.0), g, t.warn);
                let tip = if chart.symbol.exchange() == opentern_core::b3::EXCHANGE {
                    tr("B3 prices from Yahoo are 15 minutes behind the exchange.")
                } else {
                    tr(
                        "Futures prices from free sources are about 10 minutes behind the exchange. \
                     Daily closes are the official settlements.",
                    )
                };
                ui.interact(r, ui.id().with("delayed"), Sense::hover()).tip(tip);
                xx = r.right() + 8.0;
            }
            // A pair its exchange stopped trading: why the chart ends.
            if opentern_data::hub::is_delisted(&chart.symbol.id) {
                let g = painter.layout_no_wrap(tr("Delisted").to_string(), theme::regular(11.0), t.warn);
                let r = Rect::from_min_size(pos2(xx + 4.0, pos.y + 1.0), g.size() + vec2(10.0, 2.0));
                painter.rect_filled(r, CornerRadius::same(4), t.warn.gamma_multiply(0.14));
                painter.galley(r.min + vec2(5.0, 1.0), g, t.warn);
                let venue = crate::dialogs::symbol::venue_name(chart.symbol.exchange());
                ui.interact(r, ui.id().with("delisted"), Sense::hover()).tip(trf!(
                    "{venue} no longer trades this pair. Its chart ends where trading stopped."
                ));
                xx = r.right() + 8.0;
            }
            // After the title: a perpetual's funding, then the bar's values.
            // Each is a group of cells (a label and its value); the values'
            // groups are O H L C, then the change and volume. They sit on the
            // title's row while there's room, else under the title, from the
            // legend's left edge like the rows below (`title_block`).
            let mut groups: Vec<Vec<LegendCell>> = Vec::new();
            let mut funding_tip = false;
            if let Some((rate, next)) = chart.funding_now() {
                let left = ((next - jiff::Timestamp::now().as_millisecond()) / 60_000).max(0);
                let col = if rate >= 0.0 { t.up() } else { t.down() };
                let f = theme::regular(12.0);
                let lay = |s: String, c: Color32| painter.layout_no_wrap(s, f.clone(), c);
                groups.push(vec![LegendCell {
                    parts: vec![
                        lay(tr("Funding").to_string(), pal.text2),
                        lay(format!("{:+.4}%", rate * 100.0), col),
                        lay(format!("{}h {:02}m", left / 60, left % 60), pal.text2),
                    ],
                    gap: 4.0,
                }]);
                funding_tip = true;
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(20));
            }
            let first_value = groups.len();
            // Where the volume is, as (group, cell).
            let mut volume_at = None;
            if let Some(i) = idx {
                let b = chart.bars[i];
                let up = bar_color(chart, i, &b);
                let vc = solid(if up { st.up_body } else { st.down_body });
                let lay = |s: String, c: Color32| painter.layout_no_wrap(s, font.clone(), c);
                let pair = |l: &str, v: f64| LegendCell {
                    parts: vec![lay(l.to_string(), pal.text2), lay(format::price(v, prec), vc)],
                    gap: 3.0,
                };
                // A rate's open, high and low are its close: one value.
                if st.show_ohlc {
                    groups.push(if daily_only {
                        vec![pair(trc("ohlc", "C"), b.close)]
                    } else {
                        vec![
                            pair(trc("ohlc", "O"), b.open),
                            pair(trc("ohlc", "H"), b.high),
                            pair(trc("ohlc", "L"), b.low),
                            pair(trc("ohlc", "C"), b.close),
                        ]
                    });
                }
                let mut more = Vec::new();
                if st.show_bar_change {
                    let prev = if i > 0 { chart.bars[i - 1].close } else { b.open };
                    let ch = b.close - prev;
                    let pct = if prev != 0.0 { ch / prev * 100.0 } else { 0.0 };
                    let sign = if ch >= 0.0 { "+" } else { "" };
                    let text = if daily_only {
                        format::bp(ch)
                    } else {
                        format!("{sign}{} ({})", format::price(ch, prec), format::signed_pct(pct))
                    };
                    more.push(LegendCell {
                        parts: vec![lay(text, vc)],
                        gap: 0.0,
                    });
                }
                if st.show_volume {
                    let text = trf!("Vol {}", format::compact_for(b.volume, &chart.symbol));
                    volume_at = Some((groups.len(), more.len()));
                    more.push(LegendCell {
                        parts: vec![lay(text, pal.text2)],
                        gap: 0.0,
                    });
                }
                if !more.is_empty() {
                    groups.push(more);
                }
            }
            let widths: Vec<Vec<f32>> = groups
                .iter()
                .map(|g| g.iter().map(LegendCell::width).collect())
                .collect();
            let edge = g.rect.right() - 6.0;
            let mut places = title_block(&widths, first_value, xx, pos.x + inset, edge);
            // The extended hours' name, only in room nothing else needs: with
            // it, every value stays on its row. Once gone it's back when
            // there's a little more, so it doesn't blink as the values under
            // the pointer change width.
            if let Some((name, x, from, tip)) = session_name
                && from == xx
            {
                let shown = Id::new(("session-name", chart.id));
                let was = ui.data(|d| d.get_temp(shown)).unwrap_or(true);
                let spare = if was { 0.0 } else { 24.0 };
                let end = x + name.size().x;
                let beside = |spare: f32| title_block(&widths, first_value, end + 10.0 + spare, pos.x + inset, edge);
                let rows = |p: &[Vec<(usize, f32)>]| p.iter().flatten().map(|c| c.0).collect::<Vec<_>>();
                let fits = end + spare <= edge && rows(&beside(spare)) == rows(&places);
                if fits != was {
                    ui.data_mut(|d| d.insert_temp(shown, fits));
                }
                if fits {
                    let r = Rect::from_min_size(pos2(x, pos.y + 1.0), name.size());
                    ui.interact(r, ui.id().with("session-name"), Sense::hover()).tip(tip);
                    painter.galley(r.min, name, Color32::PLACEHOLDER);
                    places = beside(0.0);
                    xx = end + 10.0;
                }
            }
            let row_y = |row: usize| {
                if row == 0 {
                    pos.y
                } else {
                    pos.y + LEGEND_ROW + 2.0 + (row - 1) as f32 * LEGEND_SUB_ROW
                }
            };
            let mut right = xx - 10.0;
            let mut rows = 0;
            let mut volume = None;
            for (k, (group, at)) in groups.into_iter().zip(places).enumerate() {
                for (c, (cell, (row, x))) in group.into_iter().zip(at).enumerate() {
                    let r = cell.paint(&painter, pos2(x, row_y(row) + 1.0));
                    right = right.max(r.right());
                    rows = rows.max(row);
                    if volume_at == Some((k, c)) {
                        volume = Some(r);
                    }
                    if funding_tip && k == 0 {
                        ui.interact(r, ui.id().with("funding"), Sense::hover()).tip(tr(
                            "Paid between longs and shorts at the countdown's end. Positive: longs pay shorts.",
                        ));
                    }
                }
            }
            let height = LEGEND_ROW + 2.0 + rows as f32 * LEGEND_SUB_ROW;
            legend_backing(&painter, slot, pos, right, height, pal, t, false);
            let whole = Rect::from_min_max(pos, pos2(right, pos.y + height));
            cursor::mark(ui, Spot::Setting(chart.id, Place::Legend), whole);
            if let Some(r) = volume {
                cursor::mark(ui, Spot::Setting(chart.id, Place::Volume), r.expand(3.0));
            }
            pos.y += height;
            let note = match &chart.status {
                Status::Offline(m) => Some(m.clone()),
                Status::Error(m) if n > 0 => Some(m.clone()),
                _ => chart
                    .stale_for(jiff::Timestamp::now().as_millisecond())
                    .map(|d| trf!("No new prices for {}", format::span(d))),
            };
            // Nothing arrives on a stalled chart to wake the UI, so look
            // again now and then (a live chart repaints more often anyway).
            if chart.status == Status::Live {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(30));
            }
            if let Some(m) = note {
                // The no-signal icon only when the connection is what's wrong.
                let icon = if m.starts_with(opentern_data::provider::NO_INTERNET) {
                    ph::WIFI_SLASH
                } else {
                    ph::WARNING_CIRCLE
                };
                painter.text(
                    pos + vec2(inset, 0.0),
                    Align2::LEFT_TOP,
                    format!("{icon}  {}", trm(&m)),
                    theme::regular(12.0),
                    t.warn,
                );
                pos.y += LEGEND_ROW;
            }
            let gap = chart.data_gap(jiff::Timestamp::now().as_millisecond());
            for m in chart.print_note.clone().into_iter().chain(gap) {
                painter.text(
                    pos + vec2(inset, 0.0),
                    Align2::LEFT_TOP,
                    format!("{}  {}", ph::INFO, trm(&m)),
                    theme::regular(12.0),
                    t.text2,
                );
                pos.y += LEGEND_ROW;
            }
        }
        // Collapsed, the price pane's legend keeps only the symbol's row.
        let folded = k == 0 && chart.legend_collapsed;
        // They slide out from under the symbol's row and back.
        let fold = Id::new(("legend-fold", chart.id, k));
        let open = motion::glide(ui.ctx(), fold, !folded);
        let whole = painter.clone();
        let (from, mut painter) = (pos.y, painter);
        // (All the way folded there are no rows to slide.)
        let away = match open > 0.0 && open < 1.0 {
            true => ui.data(|d| d.get_temp::<f32>(fold)).unwrap_or(0.0) * (1.0 - open),
            false => 0.0,
        };
        if open < 1.0 {
            painter.set_clip_rect(whole.clip_rect().with_min_y(from - 3.0));
            painter.multiply_opacity(open);
            pos.y -= away;
        }
        if k == 0 && open > 0.0 {
            for ci in 0..chart.compares.len() {
                let c = &chart.compares[ci];
                let col = c32(c.color);
                let dim = if c.visible { 1.0 } else { 0.45 };
                let row_rect = Rect::from_min_size(pos - vec2(4.0, 2.0), vec2(g.rect.width() * 0.75, LEGEND_ROW));
                let hovered = ui.rect_contains_pointer(row_rect);
                let slot = painter.add(egui::Shape::Noop);
                let tpos = match logos {
                    Some(l) => {
                        l.paint(&painter, t, &c.symbol, pos + vec2(9.0, 8.0), 7.0);
                        pos + vec2(21.0, 0.0)
                    }
                    None => pos,
                };
                let r = painter.text(
                    tpos,
                    Align2::LEFT_TOP,
                    c.symbol.ticker(),
                    font.clone(),
                    motion::with_alpha(col, dim),
                );
                let mut xx = r.right() + 8.0;
                let value = idx
                    .and_then(|i| chart.bars.get(i))
                    .and_then(|b| c.close_at(b.time))
                    .or_else(|| c.shown().last().map(|b| b.close));
                let text = match (value, &c.status) {
                    (Some(v), _) => format::price(v, c.symbol.precision()),
                    (None, Status::Error(e)) | (None, Status::Offline(e)) => trm(e).into_owned(),
                    (None, Status::Loading) => tr("Loading…").into(),
                    (None, Status::Live) => "—".into(),
                };
                let r = painter.text(pos2(xx, pos.y), Align2::LEFT_TOP, text, font.clone(), col);
                // The name and value take a right-click; registered before the
                // buttons so they stay on top.
                let title = ui.interact(
                    Rect::from_min_max(pos - vec2(4.0, 2.0), pos2(r.right(), pos.y + LEGEND_ROW - 2.0)),
                    Id::new(("legend-cmp-row", chart.id, ci)),
                    Sense::click(),
                );
                if title.secondary_clicked() {
                    actions.push(Action::CompareMenu(ci, pos2(pos.x, pos.y + LEGEND_ROW)));
                }
                xx = r.right() + 8.0;
                if hovered {
                    let mut btn = |glyph: &str, tip: &str, id: &str| -> bool {
                        let r = Rect::from_min_size(pos2(xx, pos.y - 2.0), vec2(20.0, 18.0));
                        xx += 22.0;
                        let resp = ui.interact(r, Id::new(("legend-cmp", chart.id, ci, id)), Sense::click());
                        let over = motion::hover(&resp);
                        painter.rect_filled(r, CornerRadius::same(4), motion::with_alpha(t.hover_wash(), over));
                        painter.text(
                            r.center(),
                            Align2::CENTER_CENTER,
                            glyph,
                            theme::regular(13.0),
                            pal.text2,
                        );
                        resp.tip(tip).clicked()
                    };
                    let visible = c.visible;
                    let eye = btn(
                        if visible { ph::EYE } else { ph::EYE_SLASH },
                        if visible { tr("Hide") } else { tr("Show") },
                        "eye",
                    );
                    let remove = btn(ph::X, tr("Remove"), "remove");
                    let more = btn(ph::DOTS_THREE, tr("Scale and more"), "more");
                    if eye {
                        chart.compares[ci].visible = !visible;
                        chart.touch();
                    }
                    if more {
                        actions.push(Action::CompareMenu(ci, pos2(xx, pos.y + LEGEND_ROW)));
                    }
                    if remove {
                        actions.push(Action::RemoveCompare(ci));
                    }
                }
                legend_backing(&painter, slot, pos, xx - 8.0, LEGEND_ROW, pal, t, hovered);
                pos.y += LEGEND_ROW;
            }
        }
        let all: Vec<u64> = chart
            .studies
            .iter()
            .filter(|s| s.pane == pane_id)
            .map(|s| s.uid)
            .collect();
        let toggle = k == 0 && !(all.is_empty() && chart.compares.is_empty());
        let uids = if open <= 0.0 { Vec::new() } else { all };
        // Indicator rows: a touch larger than the symbol's, with buttons
        // big enough to hit easily.
        let sfont = theme::regular(13.5);
        // As many rows as the pane has room for; when they don't all fit,
        // the last one says how many more there are.
        // (and the collapse button under them).
        let bottom = g.rect.bottom() - 4.0 - if toggle { TOGGLE_ROW } else { 0.0 } - away;
        for (j, &uid) in uids.iter().enumerate() {
            let left = uids.len() - j;
            if left > 1 && pos.y + STUDY_ROW * left as f32 > bottom && pos.y + STUDY_ROW * 2.0 > bottom {
                more_row(ui, &painter, chart, &uids[j..], pos, inset, pal, t, actions);
                pos.y += STUDY_ROW;
                break;
            }
            let Some(s) = chart.studies.iter().find(|s| s.uid == uid) else {
                continue;
            };
            let title = chart.study_title(s, st.show_study_inputs);
            let dim = if s.visible { 1.0 } else { 0.45 };
            // A long title (a strategy with many inputs) is cut short so its
            // buttons always fit inside the pane.
            let tp = pos + vec2(inset, 0.0);
            let max_title = (g.rect.right() - tp.x - LEGEND_BUTTONS - 16.0).max(60.0);
            let galley = st.show_study_titles.then(|| {
                let mut job = egui::text::LayoutJob::single_section(
                    title.clone(),
                    egui::TextFormat::simple(sfont.clone(), motion::with_alpha(pal.text, dim)),
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(max_title);
                ui.fonts_mut(|f| f.layout_job(job))
            });
            let cut = galley.as_ref().is_some_and(|g| g.elided);
            let title_w = galley.as_ref().map_or(0.0, |g| g.size().x);
            let mut values = Vec::new();
            if st.show_study_values
                && s.visible
                && let Some(i) = idx
            {
                for pi in 0..s.look.plots.len() {
                    let spec = s.inst.plot_spec(pi);
                    let tint = s.plot_tint(pi).0;
                    let look = &s.look.plots[tint];
                    if spec.style.colors_only() || !s.plot_shown(pi, Display::STATUS_LINE) || !s.shown(chart.tf) {
                        continue;
                    }
                    let fmt = value_format(chart, spec.format(s.meta().format));
                    let (v, ci) = s
                        .plot_source(pi, i, n)
                        .and_then(|src| {
                            s.inst.out.plots[pi]
                                .get(src)
                                .map(|v| (*v, s.inst.out.colors[tint][src]))
                        })
                        .unwrap_or((f64::NAN, 0));
                    let col = c32(*look.colors.get(ci as usize).unwrap_or(&look.colors[0])).to_opaque();
                    let text = if v.is_finite() { fmt(v) } else { "—".into() };
                    values.push(painter.layout_no_wrap(text, sfont.clone(), col));
                }
            }
            // Beside the title (buttons or not, so pointing at a row never
            // moves its values) while they all fit, else on rows of their
            // own under it, lined up with it.
            let beside = if st.show_study_titles {
                tp.x + title_w + 8.0
            } else {
                tp.x
            };
            let widths: Vec<f32> = values.iter().map(|g| g.size().x).collect();
            let places = study_values(&widths, beside, tp.x, g.rect.right() - 6.0);
            let last_row = places.iter().map(|p| p.0).max().unwrap_or(0);
            let height = STUDY_ROW + last_row as f32 * STUDY_SUB_ROW;
            // Hover covers the title, its buttons and its values, however wide.
            let row_w = (g.rect.width() * 0.75).max(inset + title_w + 12.0 + LEGEND_BUTTONS);
            let row_rect = Rect::from_min_size(pos - vec2(4.0, 2.0), vec2(row_w, height));
            let hovered = ui.rect_contains_pointer(row_rect);
            let slot = painter.add(egui::Shape::Noop);
            let title_rect = match galley {
                Some(gal) => {
                    let r = Rect::from_min_size(tp, gal.size());
                    painter.galley(tp, gal, pal.text);
                    r
                }
                None => Rect::from_min_size(tp, vec2(0.0, 14.0)),
            };
            let mut xx = title_rect.right() + 8.0;
            // Buttons sit right after the title while hovered.
            if hovered {
                let mut btn = |glyph: &str, tip: &str, id: &str| -> bool {
                    let r = Rect::from_min_size(pos2(xx, pos.y - 3.0), vec2(LEGEND_BTN, LEGEND_BTN - 2.0));
                    xx += LEGEND_BTN + 2.0;
                    let resp = ui.interact(r, Id::new(("legend", chart.id, uid, id)), Sense::click());
                    let bg = motion::with_alpha(t.hover_wash(), motion::hover(&resp));
                    painter.rect_filled(r, CornerRadius::same(4), bg);
                    painter.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        glyph,
                        theme::regular(15.0),
                        pal.text2,
                    );
                    resp.tip(tip).clicked()
                };
                let eye = if s.visible { ph::EYE } else { ph::EYE_SLASH };
                let toggle = btn(eye, if s.visible { tr("Hide") } else { tr("Show") }, "eye");
                let settings = btn(ph::GEAR_SIX, tr("Settings"), "gear");
                let source = crate::app::App::has_source(s.meta().id) && btn(ph::CODE, tr("Source code"), "code");
                let remove = btn(ph::X, tr("Remove"), "remove");
                let more = btn(ph::DOTS_THREE, tr("More"), "more");
                if toggle && let Some(s) = chart.study_mut(uid) {
                    s.visible = !s.visible;
                    chart.touch();
                }
                if settings {
                    actions.push(Action::StudySettings(uid));
                }
                if source {
                    actions.push(Action::StudySource(uid));
                }
                if remove {
                    actions.push(Action::RemoveStudy(uid));
                }
                if more {
                    actions.push(Action::StudyMenu(uid, pos2(xx, pos.y + STUDY_ROW)));
                }
            }
            let row_y = |row: usize| {
                pos.y
                    + if row == 0 {
                        0.0
                    } else {
                        STUDY_ROW + (row - 1) as f32 * STUDY_SUB_ROW
                    }
            };
            let mut right = xx - 8.0;
            // Beside the title they follow its buttons while those show.
            let shift = xx - beside;
            for (gal, (row, x)) in values.into_iter().zip(places) {
                let x = if row == 0 { x + shift } else { x };
                let w = gal.size().x;
                painter.galley(pos2(x, row_y(row)), gal, Color32::PLACEHOLDER);
                right = right.max(x + w);
                xx = x + w + 8.0;
            }
            // A spinner or an error follows the last value.
            let y = row_y(last_row);
            // A script working through its history (off the UI thread),
            // once it takes long enough to notice.
            const SPIN_AFTER: std::time::Duration = std::time::Duration::from_millis(150);
            match chart.computing_for(uid) {
                Some(t) if t < SPIN_AFTER => ui.ctx().request_repaint_after(SPIN_AFTER - t),
                _ => {}
            }
            if chart.computing_for(uid).is_some_and(|t| t >= SPIN_AFTER) {
                let r = Rect::from_min_size(pos2(xx, y + 2.0), vec2(11.0, 11.0));
                crate::widgets::paint_spinner(ui, r, motion::with_alpha(pal.text, 0.5 * dim));
                xx = r.right() + 8.0;
                right = right.max(r.right());
            }
            if let Some(err) = chart.study_errors.get(&uid) {
                let first = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(err);
                let r = painter.text(
                    pos2(xx, y),
                    Align2::LEFT_TOP,
                    format!("{}  {}", ph::WARNING_CIRCLE, first.trim()),
                    sfont.clone(),
                    t.neg,
                );
                right = right.max(r.right());
            }
            legend_backing(&painter, slot, pos, right, height, pal, t, hovered);
            cursor::mark(ui, Spot::Study(chart.id, uid), title_rect);
            // Double-click the title for settings, as on TradingView.
            let mut title_resp = ui.interact(title_rect, Id::new(("legend-title", chart.id, uid)), Sense::click());
            if cut {
                title_resp = title_resp.tip(&title);
            }
            if title_resp.double_clicked() {
                actions.push(Action::StudySettings(uid));
            } else if title_resp.clicked() {
                actions.push(Action::SelectStudy(uid));
            }
            if title_resp.secondary_clicked() {
                actions.push(Action::StudyMenu(uid, title_rect.left_bottom()));
            }
            pos.y += height;
        }
        if open > 0.0 {
            ui.data_mut(|d| d.insert_temp(fold, pos.y + away - from));
        }
        if toggle {
            legend_toggle(ui, &whole, chart, pos, open, pal, t);
        }
    }
    let _ = FontId::default();
}

/// The collapse button's row under the price pane's legend.
const TOGGLE_ROW: f32 = 26.0;

/// Under the price pane's last legend row: folds the indicator rows away
/// (the symbol's row stays) or brings them back. Faint until pointed at.
fn legend_toggle(
    ui: &mut Ui,
    painter: &egui::Painter,
    chart: &mut Chart,
    pos: Pos2,
    open: f32,
    pal: &Palette,
    t: &Theme,
) {
    // Its left edge lines up with the rows' backing (`legend_backing`).
    let r = Rect::from_min_size(pos + vec2(-6.0, -1.0), vec2(30.0, 20.0));
    let resp = ui.interact(r, Id::new(("legend-toggle", chart.id)), Sense::click());
    let over = motion::hover(&resp);
    // Hovered, it's backed like a hovered legend row.
    let fill = motion::with_alpha(pal.bg, 0.72 + 0.22 * over);
    let stroke = Stroke::new(1.0, motion::with_alpha(t.border, 0.35 + 0.65 * over));
    painter.add(egui::epaint::RectShape::new(
        r,
        CornerRadius::same(5),
        fill,
        stroke,
        egui::StrokeKind::Inside,
    ));
    let collapsed = chart.legend_collapsed;
    // The size of the legend rows' own buttons.
    let ink = motion::with_alpha(pal.text2, 0.55 + 0.45 * over);
    let angle = open * std::f32::consts::PI;
    crate::widgets::turned(painter, r.center(), ph::CARET_DOWN, angle, 15.0, ink);
    let tip = if collapsed {
        tr("Show indicator legend")
    } else {
        tr("Hide indicator legend")
    };
    if resp.tip(tip).clicked() {
        chart.legend_collapsed = !collapsed;
        chart.touch();
    }
}

/// A legend's last row when its pane can't fit all the indicators: "N more",
/// their names in the tooltip, a click opening the Object tree.
#[allow(clippy::too_many_arguments)]
fn more_row(
    ui: &mut Ui,
    painter: &egui::Painter,
    chart: &Chart,
    hidden: &[u64],
    pos: Pos2,
    inset: f32,
    pal: &Palette,
    t: &Theme,
    actions: &mut Vec<Action>,
) {
    let slot = painter.add(egui::Shape::Noop);
    let galley = painter.layout_no_wrap(trf!("{} more", hidden.len()), theme::regular(13.5), pal.text2);
    let at = pos + vec2(inset, 0.0);
    let r = Rect::from_min_size(at, galley.size());
    let resp = ui.interact(
        r.expand(3.0),
        Id::new(("legend-more", chart.id, hidden[0])),
        Sense::click(),
    );
    painter.galley(at, galley, pal.text2);
    legend_backing(painter, slot, pos, r.right(), STUDY_ROW, pal, t, resp.hovered());
    let names: Vec<String> = hidden
        .iter()
        .filter_map(|u| chart.studies.iter().find(|s| s.uid == *u))
        .map(|s| chart.study_title(s, false))
        .collect();
    if resp.tip(names.join("\n")).clicked() {
        actions.push(Action::ObjectTree);
    }
}

/// A rate published once a day (the Fed funds rate): a "Daily" tag in
/// place of the market's open/closed dot, its source and terms in the
/// tooltip (the New York Fed's terms ask for both), and the FOMC's target
/// range on the bar under the crosshair. Returns where the row goes on.
#[allow(clippy::too_many_arguments)]
fn daily_rate_tags(
    ui: &mut Ui,
    painter: &egui::Painter,
    pal: &Palette,
    chart: &Chart,
    idx: Option<usize>,
    mut xx: f32,
    y: f32,
) -> f32 {
    let g = painter.layout_no_wrap(tr("Daily").to_string(), theme::regular(11.0), pal.text2);
    let r = Rect::from_min_size(pos2(xx + 2.0, y + 1.0), g.size() + vec2(10.0, 2.0));
    painter.rect_filled(r, CornerRadius::same(4), pal.text2.gamma_multiply(0.14));
    painter.galley(r.min + vec2(5.0, 1.0), g, pal.text2);
    let tip = format!(
        "{}\n{}\n\n{}",
        tr("Published by the New York Fed around 9:00 a.m. New York time, for the previous business day."),
        tr("Calculated from a broader set of trades since 1 March 2016; earlier values are as published then."),
        // The wording the New York Fed's terms ask for, kept in English.
        opentern_data::nyfed::NOTICE,
    );
    ui.interact(r, ui.id().with("daily-rate"), Sense::hover()).tip(tip);
    xx = r.right() + 8.0;
    // The range on the bar's last day (a week's or month's end).
    let end = idx
        .or(chart.bars.len().checked_sub(1))
        .map(|i| chart.bars.get(i + 1).map_or(i64::MAX, |b| b.time));
    if let Some((lo, hi)) = end.and_then(crate::chart::fed_target) {
        let text = if lo == hi {
            trf!("Target {lo:.2}%")
        } else {
            trf!("Target {lo:.2}–{hi:.2}%")
        };
        let r = painter.text(
            pos2(xx, y + 1.0),
            Align2::LEFT_TOP,
            text,
            theme::regular(12.0),
            pal.text2,
        );
        xx = r.right() + 10.0;
    }
    xx
}

/// A soft backing behind one legend row, so the text reads over candles
/// without a box around every line: the chart's background, mostly opaque,
/// a little stronger and edged while the row is hovered. Drawn into `slot`
/// (reserved before the row's text) so it sits underneath.
#[allow(clippy::too_many_arguments)]
fn legend_backing(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    pos: Pos2,
    right: f32,
    height: f32,
    pal: &Palette,
    t: &Theme,
    hovered: bool,
) {
    if right <= pos.x {
        return;
    }
    let r = Rect::from_min_max(pos2(pos.x - 6.0, pos.y - 3.0), pos2(right + 6.0, pos.y + height - 3.0));
    let fill = motion::with_alpha(pal.bg, if hovered { 0.94 } else { 0.72 });
    let stroke = if hovered {
        Stroke::new(1.0, t.border)
    } else {
        Stroke::NONE
    };
    painter.set(
        slot,
        egui::epaint::RectShape::new(r, CornerRadius::same(5), fill, stroke, egui::StrokeKind::Inside),
    );
}

#[cfg(test)]
mod tests {
    use super::next_second;
    use std::time::Duration;

    use super::*;
    use opentern_core::{Timeframe, Unit};
    use opentern_series::study::Instance;

    #[test]
    fn canvas_margins_are_fractions_of_pane_height() {
        let style = super::super::ChartStyle {
            top_margin: 25,
            bottom_margin: 5,
            ..Default::default()
        };
        for log in [false, true] {
            let (lo, hi) = auto_range(&style, 100.0, 150.0, log, &[], 1.0);
            let y = YMap {
                top: 0.0,
                bottom: 200.0,
                lo,
                hi,
                log,
                invert: false,
            };
            assert!((y.y(150.0) - 50.0).abs() < 1e-4);
            assert!((y.y(100.0) - 190.0).abs() < 1e-4);
        }
    }

    /// Issue #91: a label inside the pane leaves the scale alone; one at
    /// an edge widens only that edge, just enough to show it whole.
    #[test]
    fn labels_take_only_the_room_they_need() {
        let style = super::super::ChartStyle::default();
        let plain = auto_range(&style, 20.0, 80.0, false, &[], 150.0);
        // A bubble over a point in the middle fits under the top.
        assert_eq!(
            auto_range(&style, 20.0, 80.0, false, &[(52.0, 30.0, 0.0)], 150.0),
            plain
        );
        // Over the highest point: the top grows, the bottom stays put.
        for h in [80.0_f32, 150.0, 400.0] {
            let (lo, hi) = auto_range(&style, 20.0, 80.0, false, &[(80.0, 30.0, 0.0), (20.0, 0.0, 30.0)], h);
            let y = YMap {
                top: 0.0,
                bottom: h,
                lo,
                hi,
                log: false,
                invert: false,
            };
            let cap = 0.1 * h;
            let top_room = y.y(80.0);
            let bottom_room = h - y.y(20.0);
            assert!(top_room >= 31.9_f32.min(h * 0.1 + cap) - 0.01, "{h}: {top_room}");
            assert!(top_room <= 32.0_f32.max(h * 0.1) + 0.01, "{h}: {top_room}");
            assert!(bottom_room >= 31.9_f32.min(h * 0.08 + cap) - 0.01, "{h}: {bottom_room}");
            assert!(bottom_room <= 32.0_f32.max(h * 0.08) + 0.01, "{h}: {bottom_room}");
        }
        // Only the top edge's label: the lowest point keeps its margin.
        let (lo, hi) = auto_range(&style, 20.0, 80.0, false, &[(80.0, 30.0, 0.0)], 250.0);
        let y = YMap {
            top: 0.0,
            bottom: 250.0,
            lo,
            hi,
            log: false,
            invert: false,
        };
        assert!((250.0 - y.y(20.0) - 20.0).abs() < 0.01);
        assert!((y.y(80.0) - 32.0).abs() < 0.01);
        // A short pane gives a label at most a tenth of its height.
        let (lo, hi) = auto_range(&style, 20.0, 80.0, false, &[(80.0, 30.0, 0.0)], 150.0);
        let y = YMap {
            top: 0.0,
            bottom: 150.0,
            lo,
            hi,
            log: false,
            invert: false,
        };
        assert!((y.y(80.0) - 30.0).abs() < 0.01);
    }

    /// The symbol's row: funding and values beside the title while they
    /// fit, else under it from the title's text, whole groups to a row;
    /// narrower, two aligned columns; narrower still, one.
    #[test]
    fn the_title_block_wraps_by_groups() {
        let funding = vec![150.0];
        let ohlc = vec![70.0, 72.0, 68.0, 75.0];
        let more = vec![110.0, 60.0];
        let groups = [funding.clone(), ohlc.clone(), more.clone()];
        let rows = |p: &[Vec<(usize, f32)>]| {
            p.iter()
                .map(|g| g.iter().map(|c| c.0).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        };
        // Wide: one row.
        let p = title_block(&groups, 1, 200.0, 30.0, 1200.0);
        assert!(rows(&p).iter().flatten().all(|&r| r == 0));
        // Funding fits, the values don't: they go under, all on one row.
        let p = title_block(&groups, 1, 200.0, 30.0, 560.0);
        assert_eq!(rows(&p), vec![vec![0], vec![1; 4], vec![1, 1]]);
        assert_eq!(p[1][0].1, 30.0, "from the legend's left edge");
        // Narrower: O H L C on a row, change and volume on the next.
        let p = title_block(&groups, 1, 200.0, 30.0, 340.0);
        assert_eq!(rows(&p), vec![vec![1], vec![2; 4], vec![3, 3]]);
        // Narrower still: two columns, shared by every group.
        let p = title_block(&groups, 1, 200.0, 30.0, 230.0);
        assert_eq!(rows(&p), vec![vec![1], vec![2, 2, 3, 3], vec![4, 4]]);
        let second = 30.0 + 110.0 + COLUMN_GAP;
        assert_eq!((p[1][1].1, p[1][3].1, p[2][1].1), (second, second, second));
        assert_eq!((p[1][0].1, p[1][2].1, p[2][0].1), (30.0, 30.0, 30.0));
        // Too narrow for that: one cell to a row.
        let p = title_block(&groups, 1, 200.0, 30.0, 150.0);
        assert_eq!(rows(&p), vec![vec![1], vec![2, 3, 4, 5], vec![6, 7]]);
        // No funding: the values never split between the title's row and the next.
        let p = title_block(&[ohlc, more], 0, 200.0, 30.0, 560.0);
        assert!(rows(&p).iter().flatten().all(|&r| r == 1));
    }

    /// Each switch of the status line is its own: the volume and the change
    /// also show without O H L C (issue #147).
    #[test]
    fn the_status_lines_switches_are_their_own() {
        let mut d = crate::drive::Driver::new("legend-switches");
        // (The Volume indicator's own row starts with "Vol" too.)
        d.app.chart.studies.clear();
        d.screen = vec2(1600.0, 800.0);
        d.app.chart.funding = Some((
            d.app.chart.symbol.id.clone(),
            -0.007087,
            jiff::Timestamp::now().as_millisecond() + 3_600_000,
        ));
        for on in 0..8 {
            let (ohlc, change, volume) = (on & 1 != 0, on & 2 != 0, on & 4 != 0);
            let st = &mut d.app.chart.style;
            (st.show_ohlc, st.show_bar_change, st.show_volume) = (ohlc, change, volume);
            d.frame(vec![]);
            d.frame(vec![]);
            let plot = d.app.chart_ui.main_rect;
            let texts = d.all_texts();
            let top = |r: &Rect| plot.contains(r.left_top()) && r.top() < plot.top() + 60.0;
            let shown = |f: &dyn Fn(&str) -> bool| texts.iter().any(|(s, r)| top(r) && f(s));
            assert_eq!(shown(&|s| s == trc("ohlc", "O")), ohlc, "{on}");
            assert_eq!(shown(&|s| s.contains("%)")), change, "{on}");
            assert_eq!(shown(&|s| s.starts_with("Vol ")), volume, "{on}");
            assert!(shown(&|s| s == "Funding"), "{on}");
        }
    }

    /// On the real chart: the values sit beside the title on a wide chart,
    /// under it on a narrow one (funding shown), and never run past the
    /// plot; when O H L C take two rows, their columns line up.
    #[test]
    fn the_symbols_values_fit_narrow_charts() {
        let mut d = crate::drive::Driver::new("legend-narrow");
        d.app.chart.style.show_volume = true;
        let label = |s: &str| trc("ohlc", s).to_string();
        for (width, grid) in [
            (1600.0, crate::multi::Grid::One),
            (1000.0, crate::multi::Grid::One),
            (1000.0, crate::multi::Grid::TwoCols),
            (1000.0, crate::multi::Grid::ThreeCols),
        ] {
            d.app.set_grid(grid);
            d.app.chart.funding = Some((
                d.app.chart.symbol.id.clone(),
                -0.007087,
                jiff::Timestamp::now().as_millisecond() + 3_600_000,
            ));
            d.screen = vec2(width, 640.0);
            for _ in 0..3 {
                d.frame(vec![]);
            }
            let plot = d.app.chart_ui.main_rect;
            let texts: Vec<(String, Rect)> = d
                .all_texts()
                .into_iter()
                .filter(|(_, r)| plot.contains(r.left_top()) && r.top() < plot.top() + 160.0)
                .collect();
            let find = |s: &str| texts.iter().find(|(t, _)| t == s).map(|(_, r)| *r);
            let title = texts
                .iter()
                .find(|(s, _)| s.starts_with(d.app.chart.symbol.ticker()) && s.contains(" · "))
                .map(|(_, r)| *r)
                .expect("the title");
            let (o, h, l, c) = (
                find(&label("O")).expect("O"),
                find(&label("H")).expect("H"),
                find(&label("L")).expect("L"),
                find(&label("C")).expect("C"),
            );
            let vol = texts.iter().find(|(s, _)| s.starts_with("Vol ")).expect("volume").1;
            for r in [o, h, l, c, vol] {
                assert!(r.right() <= plot.right(), "{grid:?} at {width}: inside the plot");
            }
            if width == 1600.0 {
                assert!((o.top() - title.top()).abs() < 4.0, "beside the title on a wide chart");
            } else {
                assert!(o.top() > title.top() + 10.0, "{grid:?}: under the title");
            }
            if (o.top() - l.top()).abs() > 4.0 {
                assert_eq!((o.left(), h.left()), (l.left(), c.left()), "{grid:?}: columns line up");
            }
        }
        assert_eq!(d.app.panics, 0);
    }

    /// An indicator's values stay beside its name while they fit, else
    /// go under it together, as many to a row as fit.
    #[test]
    fn study_values_move_under_the_name_together() {
        let w = [60.0, 60.0, 60.0];
        assert_eq!(
            study_values(&w, 150.0, 10.0, 500.0),
            vec![(0, 150.0), (0, 218.0), (0, 286.0)]
        );
        assert_eq!(
            study_values(&w, 150.0, 10.0, 300.0),
            vec![(1, 10.0), (1, 78.0), (1, 146.0)]
        );
        assert_eq!(
            study_values(&w, 150.0, 10.0, 150.0),
            vec![(1, 10.0), (1, 78.0), (2, 10.0)]
        );
        // No name shown: they start on its row.
        assert_eq!(
            study_values(&w, 10.0, 10.0, 150.0),
            vec![(0, 10.0), (0, 78.0), (1, 10.0)]
        );
    }

    fn execution_marks_bar() -> Bar {
        Bar {
            time: 0,
            open: 100.0,
            high: 102.0,
            low: 98.0,
            close: 100.0,
            quote_volume: None,
            volume: 1.0,
        }
    }

    fn execution_marks_order(
        broker: &mut opentern_engine::Broker,
        id: &str,
        kind: opentern_engine::OrderKind,
        buy: bool,
        qty: f64,
        comment: &str,
    ) {
        let mut order = opentern_engine::Order::market(id, kind, buy);
        order.qty = Some(qty);
        order.comment = comment.into();
        broker.submit(order);
    }

    fn paint_execution_marks(marks: &super::super::TradeMarks, bar_w: f32) -> Vec<egui::Shape> {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(300.0, 300.0));
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let x = XMap {
                right: 200.0,
                right_index: 1.0,
                bar_w,
            };
            let y = YMap {
                top: 0.0,
                bottom: 300.0,
                lo: 90.0,
                hi: 110.0,
                log: false,
                invert: false,
            };
            let bars = [execution_marks_bar(); 2];
            draw_trades(ui.painter(), marks, &bars, &y, &x, 0, 1, rect);
        });
        out.textures_delta.clear();
        out.shapes.into_iter().map(|clipped| clipped.shape).collect()
    }

    fn execution_mark_heads(shapes: &[egui::Shape]) -> Vec<(Pos2, Color32)> {
        shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Path(p) if p.points.len() == 3 && p.points[1].y == p.points[2].y => {
                    Some((p.points[0], p.fill))
                }
                _ => None,
            })
            .collect()
    }

    fn execution_mark_text(shapes: &[egui::Shape]) -> Vec<(&str, f32)> {
        shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Text(t) => Some((t.galley.text(), t.pos.y)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn execution_marks_entry_and_partial_exit_use_broker_role_and_qty() {
        use opentern_engine::{Broker, OrderKind};
        let bar = execution_marks_bar();
        let observed = [true, false].map(|long| {
            let mut broker = Broker::new(Default::default());
            execution_marks_order(&mut broker, "E", OrderKind::Entry, long, 3.0, "");
            broker.open_bar(0, &bar);
            let mut tp = opentern_engine::Order::market("TP", OrderKind::Exit, !long);
            tp.from_entry = "E".into();
            tp.limit = Some(if long { 101.0 } else { 99.0 });
            tp.qty = Some(1.23456789);
            tp.comment = "Reduce".into();
            broker.submit(tp);
            broker.open_bar(1, &bar);
            assert_eq!(broker.position_size().abs(), 3.0 - 1.23456789);
            assert!(broker.fills[1].exit);
            let shapes = paint_execution_marks(&crate::strategy::marks(&broker), 50.0);
            let colors: Vec<_> = execution_mark_heads(&shapes).into_iter().map(|h| h.1).collect();
            let text = execution_mark_text(&shapes);
            (colors, text.iter().map(|t| t.0.to_owned()).collect::<Vec<_>>())
        });
        assert_eq!(
            observed,
            [
                (
                    vec![Color32::from_rgb(0x29, 0x62, 0xFF), Color32::from_rgb(0xD5, 0x00, 0xF9)],
                    vec![
                        "E".to_owned(),
                        "+3".to_owned(),
                        "Reduce".to_owned(),
                        "-1.234568".to_owned()
                    ]
                ),
                (
                    vec![Color32::from_rgb(0xFF, 0x17, 0x44), Color32::from_rgb(0xD5, 0x00, 0xF9)],
                    vec![
                        "E".to_owned(),
                        "-3".to_owned(),
                        "Reduce".to_owned(),
                        "+1.234568".to_owned()
                    ]
                ),
            ]
        );
    }

    #[test]
    fn execution_marks_reversal_composes_only_its_broker_legs() {
        use opentern_engine::{Broker, OrderKind, Props};
        for long in [true, false] {
            for resumable in [false, true] {
                for kind in [OrderKind::Entry, OrderKind::Order] {
                    let mut broker = Broker::new(Props {
                        pyramiding: 2,
                        ..Props::default()
                    });
                    let bar = execution_marks_bar();
                    execution_marks_order(&mut broker, "Old", OrderKind::Entry, long, 3.0, "");
                    broker.open_bar(0, &bar);
                    let qty = if kind == OrderKind::Entry { 2.0 } else { 5.0 };
                    execution_marks_order(&mut broker, "Reverse", kind, !long, qty, "Flip");
                    execution_marks_order(&mut broker, "Other", OrderKind::Entry, !long, 1.0, "");
                    if resumable {
                        broker.begin_fill_bar(1, &bar);
                        assert!(broker.next_bar_fill_group());
                        broker.finish_fill_bar(&bar);
                    } else {
                        broker.open_bar(1, &bar);
                    }
                    assert_eq!(broker.fills.len(), 4);
                    assert_eq!(broker.fills[1].time, broker.fills[3].time);
                    assert_eq!(broker.fills[1].price, broker.fills[3].price);
                    assert!(broker.fills[1].exit);
                    assert!(!broker.fills[2].exit);
                    let marks = crate::strategy::marks(&broker);
                    assert_eq!(
                        marks.fills.len(),
                        3,
                        "long={long}, resumable={resumable}, kind={kind:?}"
                    );
                    let shapes = paint_execution_marks(&marks, 50.0);
                    let heads = execution_mark_heads(&shapes);
                    assert_eq!(heads.len(), 3);
                    assert_eq!(heads[1].1, heads[2].1);
                    assert_ne!(heads[1].0, heads[2].0);
                    let rows = execution_mark_text(&shapes);
                    let qty = if long { "-5" } else { "+5" };
                    assert_eq!([rows[2].0, rows[3].0, rows[4].0], ["Flip", qty, "Other"]);
                    assert_eq!(rows[2].1 < rows[3].1, !long);
                }
            }
        }
    }

    #[test]
    fn execution_marks_independent_close_and_open_with_same_id_and_tick_stay_distinct() {
        use opentern_engine::{Broker, OrderKind};
        let bar = execution_marks_bar();
        let mut broker = Broker::new(Default::default());
        execution_marks_order(&mut broker, "Old", OrderKind::Entry, true, 3.0, "");
        broker.open_bar(0, &bar);
        execution_marks_order(&mut broker, "Same", OrderKind::Order, false, 3.0, "");
        execution_marks_order(&mut broker, "Same", OrderKind::Entry, false, 3.0, "");
        broker.open_bar(1, &bar);
        let [_, exit, entry] = broker.fills.as_slice() else {
            panic!("expected 3 fills")
        };
        assert_eq!(
            (&exit.id, exit.bar, exit.time, exit.price, exit.qty),
            (&entry.id, entry.bar, entry.time, entry.price, entry.qty)
        );
        assert!(exit.exit && !entry.exit);
        let marks = crate::strategy::marks(&broker);
        assert_eq!(marks.fills.len(), 3);
        let shapes = paint_execution_marks(&marks, 50.0);
        let heads = execution_mark_heads(&shapes);
        assert_eq!(heads[1].1, Color32::from_rgb(0xD5, 0x00, 0xF9));
        assert_eq!(heads[2].1, Color32::from_rgb(0xFF, 0x17, 0x44));
        assert_ne!(heads[1].0, heads[2].0);
    }

    #[test]
    fn execution_marks_zoom_keeps_all_heads_at_a_shared_tick() {
        use opentern_engine::{Broker, OrderKind, Props};
        let mut broker = Broker::new(Props {
            pyramiding: 2,
            ..Props::default()
        });
        execution_marks_order(&mut broker, "A", OrderKind::Entry, true, 1.0, "");
        execution_marks_order(&mut broker, "B", OrderKind::Entry, true, 2.0, "");
        broker.open_bar(1, &execution_marks_bar());
        let marks = crate::strategy::marks(&broker);
        assert_eq!(marks.fills.len(), 2);
        let shapes = paint_execution_marks(&marks, 5.0);
        let heads = execution_mark_heads(&shapes);
        assert_eq!(heads.len(), 2);
        assert_ne!(heads[0].0, heads[1].0);
        assert!(execution_mark_text(&shapes).is_empty());
    }

    #[test]
    fn execution_marks_toggle_combinations_keep_accessory_lines() {
        use opentern_engine::{Broker, OrderKind};
        let bar = execution_marks_bar();
        let mut broker = Broker::new(Default::default());
        execution_marks_order(&mut broker, "E", OrderKind::Entry, true, 3.0, "");
        broker.open_bar(0, &bar);
        execution_marks_order(&mut broker, "E", OrderKind::Close, false, 1.25, "Reduce");
        broker.open_bar(1, &bar);
        let mut marks = crate::strategy::marks(&broker);
        let mut accessories = marks.clone();
        accessories.fills.clear();
        let accessories = paint_execution_marks(&accessories, 50.0);
        assert!(!accessories.is_empty());
        for trades in [false, true] {
            for labels in [false, true] {
                for quantity in [false, true] {
                    marks.style = super::super::TradeMarkStyle {
                        trades,
                        signal_labels: labels,
                        quantity,
                        ..Default::default()
                    };
                    let shapes = paint_execution_marks(&marks, 50.0);
                    if !trades {
                        assert_eq!(shapes, accessories);
                    } else {
                        assert_eq!(execution_mark_heads(&shapes).len(), 2);
                    }
                    let actual: Vec<_> = execution_mark_text(&shapes).into_iter().map(|t| t.0).collect();
                    let expected: Vec<_> = [(labels, "E"), (quantity, "+3"), (labels, "Reduce"), (quantity, "-1.25")]
                        .into_iter()
                        .filter_map(|(on, s)| (trades && on).then_some(s))
                        .collect();
                    assert_eq!(actual, expected);
                }
            }
        }
    }

    #[test]
    fn trade_links_and_average_price_hide_on_their_own() {
        use opentern_engine::{Broker, OrderKind};
        let bar = execution_marks_bar();
        let mut broker = Broker::new(Default::default());
        execution_marks_order(&mut broker, "E", OrderKind::Entry, true, 3.0, "");
        broker.open_bar(0, &bar);
        execution_marks_order(&mut broker, "E", OrderKind::Close, false, 1.25, "Reduce");
        broker.open_bar(1, &bar);
        let mut marks = crate::strategy::marks(&broker);
        assert_eq!(marks.links.len(), 1);
        assert!(marks.position.is_some());
        marks.style.trades = false;
        let lines = |links, average| {
            let mut m = marks.clone();
            m.style.links = links;
            m.style.average = average;
            paint_execution_marks(&m, 50.0)
        };
        let both = lines(true, true);
        let link = lines(true, false);
        let average = lines(false, true);
        assert!(lines(false, false).is_empty());
        assert!(!link.is_empty() && !average.is_empty());
        assert_eq!(link.len() + average.len(), both.len());
        // The average line spans the chart; the link stays between its bars.
        let wide = |s: &[egui::Shape]| {
            let r = s.iter().fold(Rect::NOTHING, |r, s| r.union(s.visual_bounding_rect()));
            r.width() > 250.0
        };
        assert!(wide(&average) && !wide(&link));
        // Trade marks don't depend on either.
        marks.style.trades = true;
        let heads = |links, average| {
            let mut m = marks.clone();
            m.style.links = links;
            m.style.average = average;
            execution_mark_heads(&paint_execution_marks(&m, 50.0)).len()
        };
        assert_eq!(heads(false, false), heads(true, true));
    }

    fn study(source: &str) -> (StudyView, Vec<Bar>) {
        let script = opentern_pine::compile(source, "plots.pine", Default::default()).unwrap();
        let meta = script.meta();
        let mut inst = Instance::with_factory(meta, &meta.default_inputs(), script.factory());
        let bars = (0..5)
            .map(|i| Bar {
                time: 60_000 * i,
                open: 10.0 + i as f64,
                high: 12.0 + i as f64,
                low: 9.0 + i as f64,
                close: 11.0 + i as f64,
                quote_volume: None,
                volume: 100.0,
            })
            .collect::<Vec<_>>();
        inst.recompute(&bars, &[], Timeframe::new(1, Unit::Minute));
        (
            StudyView {
                uid: 3,
                inst,
                look: super::super::style::StudyLook::defaults(meta),
                visible: true,
                pane: 7,
                range: None,
                trade: None,
                waits: false,
            },
            bars,
        )
    }

    fn bounds(s: &StudyView, pi: usize, pane: u64) -> Vec<f64> {
        let mut values = Vec::new();
        autoscale_plot(s, pi, pane, 0, 4, 5, |value| values.push(value));
        values
    }

    /// A fill goes where its plots are (issue #63): between two
    /// `force_overlay` plots it's on the main chart, not the study's pane.
    #[test]
    fn a_fill_follows_its_plots_to_the_chart() {
        let (s, _) = study(
            r#"//@version=6
indicator("Forced fill", overlay=false)
p0 = plot(close)
p1 = plot(close * 1.01, force_overlay=true)
p2 = plot(close * 0.99, force_overlay=true)
fill(p1, p2, color=color.new(color.fuchsia, 80))
fill(p0, p1)
h1 = hline(1)
h2 = hline(2)
fill(h1, h2)
"#,
        );
        assert_eq!(fill_pane(&s, 0), Some(0), "on the chart, with its plots");
        assert_eq!(fill_pane(&s, 1), None, "plots on two panes");
        assert_eq!(fill_pane(&s, 2), Some(7), "hlines: the study's pane");
    }

    /// A fill between hidden plots fits its pane (issue #63): the plots
    /// don't stretch the scale themselves, the fill does.
    #[test]
    fn a_fill_between_hidden_plots_fits_its_pane() {
        let (s, _) = study(
            r#"//@version=6
indicator("Hidden fill", overlay=false)
p1 = plot(close * 10, display=display.none)
p2 = plot(close * 20, display=display.none)
fill(p1, p2, color=color.new(color.fuchsia, 60))
"#,
        );
        let mut plots = Vec::new();
        for pi in 0..2 {
            autoscale_plot(&s, pi, 7, 0, 4, 5, |v| plots.push(v));
        }
        assert!(plots.is_empty(), "hidden plots alone don't scale: {plots:?}");
        let mut fill = Vec::new();
        autoscale_fill(&s, 0, 7, 0, 4, 5, |v| fill.push(v));
        let (lo, hi) = fill
            .iter()
            .fold((f64::MAX, f64::MIN), |(l, h), &v| (l.min(v), h.max(v)));
        assert_eq!((lo, hi), (110.0, 300.0));
        autoscale_fill(&s, 0, 0, 0, 4, 5, |_| panic!("not on the main chart"));
    }

    #[test]
    fn plot_destinations_and_overlay_are_independent() {
        let (s, _) = study(
            r#"//@version=6
indicator("Display", overlay=false)
plot(close, display=display.status_line + display.data_window)
plot(close, display=display.price_scale, force_overlay=true)
plot(close, display=display.pane)
plot(close, display=display.pane, force_overlay=true)
plot(close, display=display.none)
"#,
        );
        let destinations = [
            Display::PANE,
            Display::STATUS_LINE,
            Display::DATA_WINDOW,
            Display::PRICE_SCALE,
        ];
        let expected = [
            [false, true, true, false],
            [false, false, false, true],
            [true, false, false, false],
            [true, false, false, false],
            [false, false, false, false],
        ];
        for (i, expected) in expected.into_iter().enumerate() {
            assert_eq!(destinations.map(|d| s.plot_shown(i, d)), expected);
        }
        assert!(bounds(&s, 0, 7).is_empty());
        assert!(bounds(&s, 1, 0).is_empty());
        assert!(bounds(&s, 2, 0).is_empty());
        assert_eq!(bounds(&s, 2, 7).len(), 5);
        assert!(bounds(&s, 3, 7).is_empty());
        assert_eq!(bounds(&s, 3, 0).len(), 5);
        assert!(bounds(&s, 4, 7).is_empty());

        // Port a pre-mask layout where the status-only plot had visible=false.
        let mut saved = s.look.clone();
        saved.version = 0;
        saved.plots[0].visible = Some(false);
        let restored = saved.fitted(s.meta(), &s.inst.inputs);
        assert_eq!(
            restored.plots[0].display(s.inst.plot_spec(0)),
            Display::STATUS_LINE.union(Display::DATA_WINDOW)
        );
        let current = serde_json::to_string(&restored).unwrap();
        let _: super::super::style::StudyLook = serde_json::from_str(&current).unwrap();
    }

    #[test]
    fn chart_plot_range_respects_source_window_ohlc_and_style() {
        let (s, _) = study(
            r#"//@version=6
indicator("Range")
plot(close, offset=1, show_last=2, style=plot.style_histogram, histbase=-10)
plot(close, style=plot.style_areabr, histbase=-30)
plot(close, style=plot.style_area, histbase=-40)
plotcandle(bar_index == 1 ? na : open, high, bar_index == 1 ? -999 : low, close)
plot(1.235, format=format.percent, precision=2, editable=false)
plot(close, show_last=1, offset=-99999, trackprice=true)
"#,
        );
        assert_eq!(
            visible_plot_points(&s, 0, 0, 4, 5).map(|p| p.0).collect::<Vec<_>>(),
            [4, 5]
        );
        assert_eq!(s.inst.out.plots[0].len(), 5);
        assert_eq!(bounds(&s, 0, 7), [-10.0, 14.0, 15.0]);
        assert!(!bounds(&s, 1, 7).contains(&-30.0));
        assert!(bounds(&s, 2, 7).contains(&-40.0));
        assert!(ohlc(&s, 3, 1).is_none());
        assert!(!bounds(&s, 3, 7).contains(&-999.0));
        assert!(bounds(&s, 5, 7).is_empty());
        assert!(!s.inst.plot_spec(7).editable());
        let mut overridden = s.look.clone();
        overridden.plots[7].visible = Some(false);
        assert!(
            overridden.fitted(s.meta(), &s.inst.inputs).plots[7]
                .display(s.inst.plot_spec(7))
                .contains(Display::PANE)
        );
        let spec = s.inst.plot_spec(7);
        let Format::Percent(d) = spec.format(s.meta().format) else {
            panic!("expected percent")
        };
        assert_eq!(format::plot_percent(s.inst.out.plots[7][0], d as usize), "1.24%");
        assert_eq!(s.inst.out.plots[7][0], 1.235);
        assert_eq!(bounds(&s, 8, 7), [15.0]);
    }

    #[test]
    fn standard_candle_wicks_stop_at_the_body() {
        let sym = opentern_core::starter_watchlist().remove(0);
        let mut chart = Chart::new(1, sym, Timeframe::parse("1h").unwrap());
        chart.style.kind = SeriesKind::Candles;
        chart.style.show_wick = true;
        chart.style.show_body = true;
        chart.style.show_borders = false;
        chart.bars = vec![Bar {
            time: 0,
            open: 8.0,
            high: 14.0,
            low: 6.0,
            close: 12.0,
            quote_volume: None,
            volume: 100.0,
        }];
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
        let x = XMap {
            right: 50.0,
            right_index: 0.0,
            bar_w: chart.view.bar_w,
        };
        let y = YMap {
            top: 0.0,
            bottom: 100.0,
            lo: 0.0,
            hi: 20.0,
            log: false,
            invert: false,
        };
        let ctx = egui::Context::default();
        for (open, close) in [(8.0, 12.0), (12.0, 8.0), (10.0, 10.0)] {
            chart.bars[0].open = open;
            chart.bars[0].close = close;
            let mut out = ctx.run_ui(Default::default(), |ui| {
                draw_series(
                    ui.painter(),
                    &chart,
                    &y,
                    &x,
                    0,
                    0,
                    1.0,
                    rect,
                    &chart.style.palette(&Theme::by_name("Tern Dark")),
                );
            });
            out.textures_delta.clear();
            let meshes: Vec<_> = out
                .shapes
                .into_iter()
                .filter_map(|clipped| match clipped.shape {
                    egui::Shape::Mesh(mesh) => Some(mesh),
                    _ => None,
                })
                .collect();
            let [wicks, body] = meshes.as_slice() else {
                panic!("expected wick and body meshes");
            };
            let body = body.calc_bounds();
            if open == close {
                assert_eq!(body.height(), 1.0);
            }
            let spans: Vec<_> = wicks
                .vertices
                .as_chunks::<4>()
                .0
                .iter()
                .map(|quad| {
                    let top = quad.iter().map(|v| v.pos.y).fold(f32::INFINITY, f32::min);
                    let bottom = quad.iter().map(|v| v.pos.y).fold(f32::NEG_INFINITY, f32::max);
                    (top, bottom)
                })
                .collect();
            assert_eq!(
                spans,
                [(y.y(14.0), body.top()), (body.bottom(), y.y(6.0))],
                "wick spans for open={open}, close={close}"
            );
        }
    }

    #[test]
    fn wicks_stop_at_any_drawn_body() {
        let sym = opentern_core::starter_watchlist().remove(0);
        let mut chart = Chart::new(1, sym, Timeframe::parse("1h").unwrap());
        chart.bars = vec![Bar {
            time: 0,
            open: 8.0,
            high: 14.0,
            low: 6.0,
            close: 12.0,
            quote_volume: None,
            volume: 100.0,
        }];
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
        let x = XMap {
            right: 50.0,
            right_index: 0.0,
            bar_w: 10.0,
        };
        let y = YMap {
            top: 0.0,
            bottom: 100.0,
            lo: 0.0,
            hi: 20.0,
            log: false,
            invert: false,
        };
        let ctx = egui::Context::default();
        // The wick quads' vertical spans (wicks are painted first).
        let spans = |chart: &Chart| {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                draw_series(
                    ui.painter(),
                    chart,
                    &y,
                    &x,
                    0,
                    0,
                    1.0,
                    rect,
                    &chart.style.palette(&Theme::by_name("Tern Dark")),
                );
            });
            out.textures_delta.clear();
            let egui::Shape::Mesh(wicks) = &out.shapes[0].shape else {
                panic!("expected the wick mesh first");
            };
            wicks
                .vertices
                .as_chunks::<4>()
                .0
                .iter()
                .map(|q| {
                    let ys = q.iter().map(|v| v.pos.y);
                    (
                        ys.clone().fold(f32::INFINITY, f32::min),
                        ys.fold(f32::NEG_INFINITY, f32::max),
                    )
                })
                .collect::<Vec<_>>()
        };
        let split = vec![(y.y(14.0), y.y(12.0)), (y.y(8.0), y.y(6.0))];
        let through = vec![(y.y(14.0), y.y(6.0))];
        // A rising hollow candle: an empty body inside a border.
        chart.style.kind = SeriesKind::HollowCandles;
        assert_eq!(spans(&chart), split);
        chart.style.kind = SeriesKind::HeikinAshi;
        assert_eq!(spans(&chart), split);
        // Nothing drawn where the body is: one wick, high to low.
        chart.style.kind = SeriesKind::Candles;
        chart.style.show_body = false;
        chart.style.show_borders = false;
        assert_eq!(spans(&chart), through);
        // Borders alone, even in the body's colour, still stop it.
        chart.style.show_borders = true;
        chart.style.up_border = chart.style.up_body;
        assert_eq!(spans(&chart), split);
    }

    fn painted(source: &str) -> Vec<egui::Shape> {
        let (s, bars) = study(source);
        paint_study(&s, &bars)
    }

    fn paint_study(s: &StudyView, bars: &[Bar]) -> Vec<egui::Shape> {
        paint_on(s, bars, 7)
    }

    /// `force_overlay` drawings of a pane indicator go on the price chart,
    /// the rest stay in its pane; the price scale fits only the first.
    #[test]
    fn overlay_drawings_go_on_the_price_chart() {
        let (s, bars) = study(
            "//@version=6\nindicator(\"T\")\nplot(close)\nif barstate.islast\n    line.new(bar_index - 1, 10, bar_index, 10, force_overlay = true)\n    label.new(bar_index, 5, \"in pane\")",
        );
        assert!(overlay_drawings(&s));
        let lines = |shapes: &[egui::Shape]| {
            shapes
                .iter()
                .filter(|x| matches!(x, egui::Shape::Path(p) if p.points.len() == 2 && p.points[0].y == p.points[1].y))
                .count()
        };
        let texts = |shapes: &[egui::Shape]| shapes.iter().filter(|x| matches!(x, egui::Shape::Text(_))).count();
        let (own, main) = (paint_on(&s, &bars, 7), paint_on(&s, &bars, 0));
        assert_eq!((texts(&own), texts(&main)), (1, 0));
        assert!(lines(&main) >= 1);
        // The price scale takes the overlay line's 10; the pane's doesn't.
        let tm = super::super::draw::TimeMap {
            bars: &bars,
            step: 60_000,
            x: XMap {
                right: 90.0,
                right_index: 4.0,
                bar_w: 20.0,
            },
        };
        let chart = Chart::new(
            1,
            opentern_core::starter_watchlist().remove(0),
            Timeframe::parse("1m").unwrap(),
        );
        let fit = |which| {
            let mut got = Vec::new();
            fit_drawings(
                &chart,
                &s,
                &tm,
                0,
                4,
                false,
                false,
                &mut |v| got.push(v),
                &mut Vec::new(),
                which,
            );
            got
        };
        assert!(fit(Which::Overlay).contains(&10.0) && !fit(Which::Own).contains(&10.0));
        assert!(fit(Which::Own).contains(&5.0));
    }

    /// An overlay indicator moved into a pane of its own: its
    /// `force_overlay` line stays on the price chart only, not twice
    /// (issue #133), while its other drawings follow it into the pane.
    #[test]
    fn a_moved_overlay_draws_its_overlay_drawings_once() {
        let (mut s, bars) = study(
            "//@version=6\nindicator(\"T\", overlay = true)\nplot(close)\nif barstate.islast\n    line.new(bar_index - 1, 10, bar_index, 10, force_overlay = true)\n    label.new(bar_index, 5, \"in pane\")",
        );
        assert_eq!(s.meta().placement, Placement::Overlay);
        let flat = |shapes: &[egui::Shape]| {
            shapes
                .iter()
                .filter(|x| matches!(x, egui::Shape::Path(p) if p.points.len() == 2 && p.points[0].y == p.points[1].y))
                .count()
        };
        let texts = |shapes: &[egui::Shape]| shapes.iter().filter(|x| matches!(x, egui::Shape::Text(_))).count();
        // Where it was made: both on the price chart.
        s.pane = 0;
        let home = paint_on(&s, &bars, 0);
        assert!(flat(&home) >= 1 && texts(&home) == 1);
        // Moved: the label in its pane, the line only on the price chart.
        s.pane = 7;
        let (own, main) = (paint_on(&s, &bars, 7), paint_on(&s, &bars, 0));
        assert_eq!((texts(&own), texts(&main)), (1, 0));
        assert!(flat(&main) >= 1);
        assert_eq!(flat(&own), flat(&home) - flat(&main), "the line is drawn twice");
    }

    fn paint_on(s: &StudyView, bars: &[Bar], pane: u64) -> Vec<egui::Shape> {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, crate::theme::FONTS[0].name);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
            let x = XMap {
                right: 90.0,
                right_index: 4.0,
                bar_w: 20.0,
            };
            let y = YMap {
                top: 0.0,
                bottom: 100.0,
                lo: 0.0,
                hi: 20.0,
                log: false,
                invert: false,
            };
            draw_study(ui.painter(), bars, s, pane, &y, &x, 0, 4, bars.len(), 1.0, rect);
        });
        out.textures_delta.clear();
        out.shapes.into_iter().map(|clipped| clipped.shape).collect()
    }

    /// Hiding every indicator in a pane folds it to a strip for its legend
    /// over a few frames, the main pane taking the room; showing one opens
    /// it again.
    #[test]
    fn a_pane_with_only_hidden_indicators_folds_to_its_legend() {
        let sym = opentern_core::starter_watchlist().remove(0);
        let mut chart = Chart::new(1, sym, Timeframe::parse("1h").unwrap());
        let rsi = opentern_series::builtins::by_id("rsi").unwrap();
        chart.add_study(rsi, &rsi.default_inputs(), super::super::StudyLook::defaults(rsi), None);
        assert_eq!(chart.panes.len(), 2);
        let ctx = egui::Context::default();
        let total_w: f32 = chart.panes.iter().map(|p| p.weight.max(0.05)).sum();
        let at = |chart: &Chart, time: f64| {
            let mut heights = Vec::new();
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| heights = pane_heights(ui.ctx(), chart, 600.0, total_w));
            out.textures_delta.clear();
            heights
        };
        let open = at(&chart, 0.0);
        assert!(open[1] > 100.0);
        chart.studies[0].visible = false;
        let _ = at(&chart, 0.0);
        let midway = at(&chart, 0.1);
        let folded = at(&chart, 1.0);
        let strip = 8.0 + LEGEND_ROW + 4.0;
        assert!(midway[1] < open[1] && midway[1] > strip);
        assert!((folded[1] - strip).abs() < 0.01);
        assert!((folded[0] + folded[1] - 600.0).abs() < 0.01);
        chart.studies[0].visible = true;
        let _ = at(&chart, 1.1);
        assert!((at(&chart, 2.0)[1] - open[1]).abs() < 0.01);
    }

    /// The fills' mesh triangles for a study on pane 7, and their colours.
    fn fill_mesh(s: &StudyView, bars: &[Bar]) -> Vec<Vec<Color32>> {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
            let x = XMap {
                right: 90.0,
                right_index: 4.0,
                bar_w: 20.0,
            };
            let y = YMap {
                top: 0.0,
                bottom: 100.0,
                lo: 0.0,
                hi: 20.0,
                log: false,
                invert: false,
            };
            for fi in 0..s.meta().fills.len() {
                draw_fill(ui.painter(), s, fi, &y, &x, 0, 4, bars.len(), rect);
            }
        });
        out.textures_delta.clear();
        out.shapes
            .into_iter()
            .filter_map(|c| match c.shape {
                egui::Shape::Mesh(m) => Some(m.vertices.iter().map(|v| v.color).collect()),
                _ => None,
            })
            .collect()
    }

    /// TradingView's gradient fill: top colour at the top value, bottom
    /// colour at the bottom value, not just the top colour.
    #[test]
    fn gradient_fills_run_from_top_to_bottom_colour() {
        let (s, bars) = study(
            r#"//@version=6
indicator("Gradient")
a = plot(high)
b = plot(low)
fill(a, b, top_value=high, bottom_value=low, top_color=color.red, bottom_color=color.blue)
"#,
        );
        let meshes = fill_mesh(&s, &bars);
        let colors: Vec<Color32> = meshes.concat();
        assert!(!colors.is_empty());
        // Pine's color.red and color.blue.
        let (red, blue) = (
            c32(opentern_series::Rgba(0xF23645FF)),
            c32(opentern_series::Rgba(0x2196F3FF)),
        );
        assert!(colors.contains(&red) && colors.contains(&blue), "{colors:?}");
        // Nothing shows the hidden top and bottom values.
        assert_eq!(s.meta().fills[0].gradient, Some([2, 3]));
        assert!(!s.plot_shown(2, Display::STATUS_LINE) && !s.plot_shown(3, Display::DATA_WINDOW));
    }

    /// TradingView's RSI fades its gradients to a clear colour, against a
    /// hidden, uneditable midline (issue #63): both are drawn.
    #[test]
    fn gradients_that_fade_to_clear_are_drawn() {
        let (s, bars) = study(
            r#"//@version=6
indicator("RSI fills")
p = plot(close)
mid = plot(12, color=na, editable=false, display=display.none)
fill(p, mid, 16, 12, top_color=color.new(color.green, 0), bottom_color=color.new(color.green, 100))
fill(p, mid, 12, 0, top_color=color.new(color.red, 100), bottom_color=color.new(color.red, 0))
"#,
        );
        let meshes = fill_mesh(&s, &bars);
        assert_eq!(meshes.len(), 2);
        assert!(meshes.iter().all(|m| !m.is_empty()), "{meshes:?}");
    }

    #[test]
    fn fills_follow_fillgaps_and_show_last() {
        let source = |extra: &str| {
            format!(
                "//@version=6\nindicator(\"Gaps\")\na = plot(bar_index == 2 ? na : high)\nb = plot(low)\nfill(a, b, color=color.red{extra})\n"
            )
        };
        let quads = |extra: &str| {
            let (s, bars) = study(&source(extra));
            // Each bar's piece is three quads of four corners: the fill
            // and its two soft edges.
            fill_mesh(&s, &bars).concat().len() / 12
        };
        // Bars 0-1 and 3-4 join; bar 2 is a gap.
        assert_eq!(quads(""), 2);
        assert_eq!(quads(", fillgaps=true"), 3);
        assert_eq!(quads(", show_last=2"), 1);
    }

    /// Background bands drawn for a study on pane 7, as (bar, colour).
    fn bands(s: &StudyView, bars: &[Bar]) -> Vec<(usize, Color32)> {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
            let x = XMap {
                right: 90.0,
                right_index: 4.0,
                bar_w: 20.0,
            };
            draw_bg(ui.painter(), s, 7, &x, 0, 4, bars.len(), rect);
        });
        out.textures_delta.clear();
        let mut found = Vec::new();
        for shape in out.shapes {
            if let egui::Shape::Mesh(m) = shape.shape {
                for quad in m.vertices.chunks(4) {
                    let bar = ((quad[0].pos.x - 90.0 + 10.0) / 20.0 + 4.0).floor() as usize;
                    found.push((bar, quad[0].color));
                }
            }
        }
        found
    }

    /// Each `bgcolor` is a layer of its own (TradingView stacks them), with
    /// its title, `show_last`, `offset` and `display`, and the Style tab's
    /// checkbox hides it.
    #[test]
    fn bgcolor_layers_stack_and_follow_their_options() {
        let (mut s, bars) = study(
            r#"//@version=6
indicator("Layers")
bgcolor(color.new(color.red, 80), title="Red")
bgcolor(bar_index == 1 ? color.blue : na, title="Blue", offset=2)
bgcolor(color.green, title="Green", show_last=1)
bgcolor(color.black, display=display.none)
barcolor(close > 12 ? color.yellow : na)
"#,
        );
        let titles: Vec<_> = s.meta().plots.iter().map(|p| p.title).collect();
        assert_eq!(titles, ["Red", "Blue", "Green", "Background", "Bar color"]);
        let got = bands(&s, &bars);
        let on = |bar: usize| got.iter().filter(|(b, _)| *b == bar).count();
        // Red on every bar; blue moved from bar 1 to 3; green on the last only.
        assert_eq!((0..5).map(on).collect::<Vec<_>>(), [1, 1, 1, 2, 2]);
        s.look.plots[0].visible = Some(false);
        assert_eq!(bands(&s, &bars).len(), 2);
        // Colour plots have no value to show anywhere else.
        assert!(bounds(&s, 0, 7).is_empty());
        assert!(paint_study(&s, &bars).iter().all(|shape| match shape {
            egui::Shape::Mesh(m) => m.vertices.is_empty(),
            egui::Shape::Vec(v) => v.is_empty(),
            _ => false,
        }));
    }

    #[test]
    fn input_var_display_toggles_plots_and_fill_in_the_painter() {
        use opentern_series::study::Value;
        let (mut s, bars) = study(
            r#"//@version=6
indicator("Display aliases")
show = input.bool(false, "Show")
var plotDisplay = show ? display.all : display.status_line
var fillDisplay = show ? display.all : display.none
p1 = plot(close, display=plotDisplay)
p2 = plot(close + 1, display=plotDisplay)
fill(p1, p2, display=fillDisplay)
"#,
        );
        for show in [false, true, false] {
            let mut inputs = s.inst.inputs.clone();
            inputs.set("show", Value::Bool(show));
            s.inst = s.inst.with_inputs(&inputs);
            s.inst.recompute(&bars, &[], Timeframe::new(1, Unit::Minute));
            assert_eq!(s.plot_shown(0, Display::PANE), show);
            assert!(s.plot_shown(0, Display::STATUS_LINE));

            let shapes = paint_study(&s, &bars);
            let plots = shapes
                .iter()
                .filter(|shape| matches!(shape, egui::Shape::Path(_)))
                .count();
            let fills = shapes
                .iter()
                .filter(|shape| matches!(shape, egui::Shape::Mesh(_)))
                .count();
            assert_eq!((plots, fills), if show { (2, 1) } else { (0, 0) });
        }
    }

    #[test]
    fn line_and_area_breaks_and_marker_join_reach_the_painter() {
        let script = |plot: &str| {
            format!(
                r#"//@version=6
indicator("Paint")
x = bar_index == 2 ? na : close
{plot}
"#
            )
        };
        let paths = |plot: &str| {
            painted(&script(plot))
                .iter()
                .filter(|s| matches!(s, egui::Shape::Path(_)))
                .count()
        };
        assert_eq!(paths("plot(x, style=plot.style_line)"), 1);
        assert_eq!(paths("plot(x, style=plot.style_linebr)"), 2);
        assert_eq!(paths("plot(x, style=plot.style_areabr)"), 2);
        assert_eq!(paths("plot(x, style=plot.style_area)"), 1);
        let segments = |plot: &str| {
            painted(&script(plot))
                .iter()
                .filter(|s| matches!(s, egui::Shape::LineSegment { .. }))
                .count()
        };
        assert!(
            segments("plot(x, style=plot.style_circles, join=true)") > segments("plot(x, style=plot.style_circles)")
        );
        assert!(segments("plot(x, linestyle=plot.linestyle_dashed)") > 0);
        // The Style tab's choice wins over the script's, both ways (issue #148).
        // (Dashes are segments, dots circles.)
        let restyled = |plot: &str, dash: LineStyle| {
            let (mut s, bars) = study(&script(plot));
            s.look.plots[0].line_style = Some(dash);
            let shapes = paint_study(&s, &bars);
            let count = |f: fn(&egui::Shape) -> bool| shapes.iter().filter(|s| f(s)).count();
            (
                count(|s| matches!(s, egui::Shape::LineSegment { .. })),
                count(|s| matches!(s, egui::Shape::Circle(_))),
            )
        };
        assert!(restyled("plot(x)", LineStyle::Dashed).0 > 0);
        assert!(restyled("plot(x)", LineStyle::Dotted).1 > 0);
        assert_eq!(
            restyled("plot(x, linestyle=plot.linestyle_dashed)", LineStyle::Solid),
            (0, 0)
        );
        let dots = |plot: &str| {
            painted(&script(plot))
                .iter()
                .filter(|s| matches!(s, egui::Shape::Circle(_)))
                .count()
        };
        assert!(
            dots("plot(x, show_last=1, offset=-99999, trackprice=true)") > dots("plot(x, show_last=1, offset=-99999)")
        );
        assert_eq!(paths("plot(x, display=display.data_window)"), 0);
    }

    #[test]
    fn input_line_geometry_follows_defaults_and_keeps_style_overrides() {
        use opentern_series::study::Value;
        let (mut s, bars) = study(
            r#"//@version=6
indicator("Input paint")
changed = input.bool(false, "Changed")
plot(bar_index == 2 ? na : close, linewidth=changed ? 4 : 1,
     style=changed ? plot.style_linebr : plot.style_line, offset=changed ? 1 : 0)
"#,
        );
        let lines = |s: &StudyView| {
            paint_study(s, &bars)
                .into_iter()
                .filter_map(|shape| {
                    if let egui::Shape::Path(path) = shape {
                        Some((path.stroke.width, path.points[0].x))
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(lines(&s), [(1.0, 10.0)]);
        let mut inputs = s.inst.inputs.clone();
        inputs.set("changed", Value::Bool(true));
        s.inst = s.inst.with_inputs(&inputs);
        s.inst.recompute(&bars, &[], Timeframe::new(1, Unit::Minute));
        assert_eq!(lines(&s), [(4.0, 30.0), (4.0, 90.0)]);
        assert_eq!(s.plot_source(0, 1, bars.len()), Some(0));

        // Choosing the old defaults manually while the input has changed still sets an override.
        s.look.plots[0].style = Some(PlotStyle::Line);
        s.look.plots[0].width = Some(1);
        let saved = serde_json::to_string(&s.look).unwrap();
        let restored: super::super::style::StudyLook = serde_json::from_str(&saved).unwrap();
        s.look = restored.fitted(s.meta(), &s.inst.inputs);
        assert_eq!(lines(&s), [(1.0, 30.0)]);
    }

    #[test]
    fn step_turn_and_arrow_lengths_are_deterministic() {
        assert_eq!(
            step_turn(pos2(0.0, 10.0), pos2(6.0, 15.0)),
            [pos2(3.0, 10.0), pos2(3.0, 15.0)]
        );
        assert_eq!(arrow_length(10.0, 10.0, 4.0, 24.0), 24.0);
        let small = arrow_length(-1.0, 10.0, 4.0, 24.0);
        assert!((4.0..arrow_length(5.0, 10.0, 4.0, 24.0)).contains(&small));
    }

    /// The countdown wakes just after its shown second turns over, whenever
    /// the frame that asks happens to be.
    #[test]
    fn the_countdown_wakes_on_the_second() {
        assert_eq!(next_second(59_870), Duration::from_millis(875));
        assert_eq!(next_second(59_001), Duration::from_millis(6));
        assert_eq!(next_second(59_000), Duration::from_millis(5));
        // Past the close, before the new bar arrives: still once a second.
        assert_eq!(next_second(-250), Duration::from_millis(755));
    }

    /// Past the newest bar there's about two years of empty chart to
    /// scroll into and draw on, with its dates on the time axis; the price
    /// scale holds still there instead of fitting nothing.
    #[test]
    fn the_chart_scrolls_two_years_ahead_with_dates() {
        let mut d = crate::drive::Driver::new("future-canvas");
        d.screen = vec2(1000.0, 640.0);
        d.app.set_interval(Timeframe::parse("1D").unwrap());
        d.wait(|a| a.chart.tf == Timeframe::parse("1D").unwrap() && a.chart.bars.len() > 300);
        // A year and a bit on screen: two years ahead is the limit then.
        d.app.chart.view.bar_w = 1.5;
        d.app.chart.view.right = d.app.chart.latest_right();
        d.frame(vec![]);
        d.frame(vec![]);
        let main = d.app.chart_ui.main_rect;
        // The price scale's strip only (`scale_w` is at most 140): the
        // watchlist beside it fills in quotes as they come (CI failed on
        // EURUSD's arriving between the two looks). The bar's countdown
        // ticks each second, so it's left out too.
        let scale = |d: &mut crate::drive::Driver| {
            let mut v: Vec<String> = d
                .all_texts()
                .into_iter()
                .filter(|(_, r)| {
                    r.left() >= main.right()
                        && r.right() <= main.right() + 140.0
                        && main.y_range().contains(r.center().y)
                })
                .filter(|(s, _)| !s.contains(':'))
                .map(|(s, _)| s)
                .collect();
            v.sort();
            v
        };
        let prices = scale(&mut d);
        assert!(!prices.is_empty());

        d.app.chart.view.right = 1e12;
        d.frame(vec![]);
        d.frame(vec![]);
        let chart = &d.app.chart;
        let right = chart.view.right;
        assert_eq!(right, chart.max_right(main.width()));
        assert_eq!(right, chart.last_index() + 0.5 + chart.future_slots());
        assert_eq!(chart.future_slots(), 730.0);
        // Every date under the empty chart is where it says: its month (or
        // a year's January) at the slot it's centred on.
        let bar_w = chart.view.bar_w;
        let (n, at) = (chart.bars.len(), |x: f32| right - f64::from((main.right() - x) / bar_w));
        let months = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let axis: Vec<(String, f64)> = d
            .all_texts()
            .into_iter()
            .filter(|(s, r)| {
                r.top() > main.bottom()
                    && r.right() < main.right()
                    && (months.contains(&s.as_str()) || s.parse::<i16>().is_ok())
            })
            .map(|(s, r)| (s, at(r.center().x)))
            .collect();
        assert!(axis.len() >= 3, "{axis:?}");
        let chart = &d.app.chart;
        for (label, i) in &axis {
            assert!(*i > n as f64, "{label} past the last bar");
            let date = jiff::Timestamp::from_millisecond(chart.slot_time(i.round() as usize).unwrap())
                .unwrap()
                .to_zoned(jiff::tz::TimeZone::UTC);
            let ok = match label.parse::<i16>() {
                Ok(y) => y == date.year() && date.month() == 1,
                Err(_) => months.get(date.month() as usize - 1) == Some(&label.as_str()),
            };
            assert!(ok, "{label} at {date}");
        }
        assert_eq!(scale(&mut d), prices, "the price scale holds still");
    }
}
