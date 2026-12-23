//! The window's arrangement, after TradingView's (traders already know it):
//! top bar, drawing toolbar on the left, chart in the middle, a widget panel
//! and icon rail on the right, the date-range bar under the chart, and a
//! bottom panel with tabs (screener, script editor, strategy report, paper
//! trading, alerts). See docs/design.md §4a.

use crate::app::App;
use crate::chart::draw::{Group, Tool};
use crate::chart::style::SeriesKind;
use crate::claude::cursor::{self, Spot};
use crate::dialogs::{Modal, TemplateKind};
use crate::i18n::{nt, tr, trf, trm};
use crate::icons::ph;
use crate::keys::{Action, Hold};
use crate::motion;
use crate::theme::{self, Theme};
use crate::widgets as w;
use egui::{Align, Align2, CornerRadius, Id, Layout, Margin, Rect, Sense, Stroke, Ui, pos2, vec2};
use opentern_core::{Timeframe, Unit};
use serde::{Deserialize, Serialize};

pub const TOP_H: f32 = 32.0;
pub const TOOLBAR_W: f32 = 48.0;
pub const RAIL_W: f32 = 46.0;
pub const RANGE_H: f32 = 32.0;
pub const TABS_H: f32 = 40.0;
/// The gap between cards, and their corner radius.
pub const GAP: f32 = 5.0;
/// The least the chart keeps when the bottom panel grows (legend, a few
/// bars, the time scale).
const CHART_MIN: f32 = 180.0;

/// The bottom panel's tallest content height for a window this tall.
fn panel_max_h(window_h: f32) -> f32 {
    (window_h - crate::workspaces::BAR_H - TOP_H - RANGE_H - TABS_H - GAP - CHART_MIN).max(140.0)
}
pub(crate) const CARD_R: f32 = 9.0;

/// The side panel's width: at first, and as far as it goes.
pub(crate) const SIDE_W: f32 = 300.0;
pub(crate) const SIDE_MIN: f32 = 220.0;
pub(crate) const SIDE_MAX: f32 = 560.0;

/// Widgets the right rail opens in the widget panel.
#[derive(Clone, Copy, Debug, PartialEq, Hash, Eq, Serialize, Deserialize)]
pub enum Widget {
    Watchlist,
    Alerts,
    ObjectTree,
    Hotlists,
    Dom,
    Calendar,
    News,
    Notifications,
    Claude,
}

impl Widget {
    pub const ALL: [Widget; 9] = [
        Widget::Watchlist,
        Widget::Alerts,
        Widget::ObjectTree,
        Widget::Hotlists,
        Widget::Dom,
        Widget::Calendar,
        Widget::News,
        Widget::Notifications,
        Widget::Claude,
    ];

    pub(crate) fn icon(self) -> &'static str {
        match self {
            Widget::Watchlist => ph::LIST_BULLETS,
            Widget::Alerts => ph::ALARM,
            Widget::ObjectTree => ph::STACK,
            Widget::Hotlists => ph::FIRE,
            Widget::Dom => ph::ROWS,
            Widget::Calendar => ph::CALENDAR_DOTS,
            Widget::News => ph::NEWSPAPER,
            Widget::Notifications => ph::BELL_SIMPLE,
            Widget::Claude => ph::SPARKLE,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Widget::Watchlist => nt!("Watchlist"),
            Widget::Alerts => nt!("Alerts"),
            Widget::ObjectTree => nt!("Object tree and data window"),
            Widget::Hotlists => nt!("Hotlists"),
            Widget::Dom => nt!("Order flow"),
            Widget::Calendar => nt!("Calendar"),
            Widget::News => nt!("News"),
            Widget::Notifications => nt!("Notifications"),
            Widget::Claude => nt!("Agent"),
        }
    }
}

/// The favourites kind for starred indicator templates.
pub(crate) const TEMPLATE_FAVS: &str = "indicator_template";

/// Tabs of the bottom panel.
#[derive(Clone, Copy, Debug, PartialEq, Hash, Eq, Serialize, Deserialize)]
pub enum Tab {
    Screener,
    Seasonality,
    Indices,
    Editor,
    Report,
    Lab,
    Paper,
}

impl Tab {
    pub const ALL: [Tab; 7] = [
        Tab::Screener,
        Tab::Seasonality,
        Tab::Indices,
        Tab::Editor,
        Tab::Report,
        Tab::Lab,
        Tab::Paper,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Screener => nt!("Screener"),
            Tab::Seasonality => nt!("Seasonality"),
            Tab::Indices => nt!("Indices"),
            Tab::Editor => nt!("Editor"),
            Tab::Report => nt!("Strategy Report"),
            Tab::Lab => nt!("Strategy Lab"),
            Tab::Paper => nt!("Paper Trading"),
        }
    }
}

/// Everything about the arrangement that's remembered between launches.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Arrangement {
    pub widget: Option<Widget>,
    pub widget_w: f32,
    #[serde(deserialize_with = "known_tab")]
    pub tab: Option<Tab>,
    pub panel_h: f32,
    pub tool: Tool,
    /// The tool each toolbar group shows (the last one picked from it).
    pub group_tools: Vec<(Group, Tool)>,
    pub magnet: bool,
    pub lock_drawings: bool,
    pub hide_drawings: bool,
    /// The bottom panel takes nearly all the height (the chart keeps a sliver).
    pub panel_max: bool,
    /// The drawing toolbar on the left is showing.
    pub toolbar: bool,
    /// The market overview has the chart area (and the bottom panel's).
    pub overview: bool,
    /// The favourite drawings toolbar floats over the charts (off until
    /// turned on in the drawing toolbar).
    pub fav_toolbar: bool,
    /// It stands upright rather than lying flat.
    pub fav_toolbar_vertical: bool,
    /// Where it sits over the charts, as fractions of the room it has to
    /// move in (so it keeps its place as the window resizes); `None` until
    /// it's first moved.
    pub fav_toolbar_at: Option<[f32; 2]>,
    /// Folded down to its handle.
    pub fav_toolbar_collapsed: bool,
    /// What a cell that was never shown, or a chart in its own window,
    /// starts with (the layout menu's "New charts").
    pub new_chart: crate::multi::NewChart,
}

/// A tab that's gone (the Alerts log, now in the Alerts panel) reads as
/// none, so the rest of the arrangement is kept.
fn known_tab<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Tab>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Tab(Tab),
        Gone(serde::de::IgnoredAny),
    }
    Ok(match Option::<Saved>::deserialize(d)? {
        Some(Saved::Tab(t)) => Some(t),
        _ => None,
    })
}

impl Default for Arrangement {
    fn default() -> Self {
        Arrangement {
            widget: Some(Widget::Watchlist),
            widget_w: SIDE_W,
            tab: None,
            panel_h: 280.0,
            tool: Tool::Cross,
            group_tools: Vec::new(),
            magnet: false,
            lock_drawings: false,
            hide_drawings: false,
            panel_max: false,
            toolbar: true,
            overview: false,
            fav_toolbar: false,
            fav_toolbar_vertical: false,
            fav_toolbar_at: None,
            fav_toolbar_collapsed: false,
            new_chart: crate::multi::NewChart::default(),
        }
    }
}

impl App {
    /// Lays out the whole window. Panel order matters: the ones added first
    /// take the full width or height.
    pub(crate) fn shell(&mut self, ui: &mut Ui) {
        let t = self.t();
        // A desk of one's own arranges the window itself (`desk/`); what
        // follows is the main desk.
        if self.desks.building {
            return self.desk_builder(ui, &t);
        }
        if self.desk_tree().is_some() {
            return self.desk_shell(ui, &t);
        }
        self.workspace_panel(ui, &t);
        egui::Panel::top("top-bar")
            .exact_size(TOP_H)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(t.sidebar).inner_margin(Margin::symmetric(8, 0)))
            .show(ui, |ui| self.top_bar(ui, &t));

        egui::Panel::right("rail")
            .exact_size(RAIL_W)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(t.sidebar).inner_margin(Margin::symmetric(0, 6)))
            .show(ui, |ui| self.rail(ui, &t));

        // The widget panel slides in and out; its width is dragged by its
        // left edge.
        // The chart, the widget panel and the open bottom panel are cards
        // on the darker frame, with a small gap between them: the regions
        // read apart at a glance (docs/design.md §4a).
        let mut cards: Vec<Rect> = Vec::new();
        // The market overview takes the charts' place and the bottom
        // panel's; the side panel stays.
        let ov = self.overview_open();
        // Maximized, the bottom panel takes the chart's place too (and the
        // range bar's): everything under the top bar.
        let full = self.layout.panel_max && self.layout.tab.is_some();
        // What hides the bottom panel (and the range bar) for now, leaving
        // the layout as it is: the overview, or Settings, which takes the
        // side panel's and the drawing toolbar's place too, so it's always
        // the same size. Closing it brings them back as they were.
        let set = self.settings.is_some();
        let covered = ov || set;
        let pk = motion::toggle(
            ui.ctx(),
            Id::new("panel-open"),
            self.layout.tab.is_some(),
            motion::STANDARD,
        );
        let now = ui.input(|i| i.time);
        let panel_h = self.cursor.glided(Spot::PanelEdge, self.panel_shown(), now);
        let open = self.layout.widget.is_some() && !set;
        let k = motion::toggle(ui.ctx(), Id::new("widget-open"), open, motion::STANDARD);
        if k > 0.001 {
            let now = ui.input(|i| i.time);
            let width = self.cursor.glided(Spot::SideEdge, self.layout.widget_w, now) * k;
            egui::Panel::right("widget-panel")
                .exact_size(width)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(t.sidebar).inner_margin(Margin {
                    left: GAP as i8,
                    right: 0,
                    top: GAP as i8,
                    bottom: GAP as i8,
                }))
                .show(ui, |ui| {
                    cards.push(ui.max_rect());
                    ui.set_opacity(k);
                    self.widget_panel(ui, &t)
                });
        }

        // Bottom panel: the tab strip always shows; the content slides up
        // when a tab is open.
        let k = pk;
        if !covered {
            egui::Panel::bottom("bottom-panel")
                .exact_size(TABS_H + panel_h * k)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(t.sidebar))
                .show(ui, |ui| cards.push(self.bottom_panel(ui, &t, k)));
        }

        if !full && !covered {
            egui::Panel::bottom("range-bar")
                .exact_size(RANGE_H)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(t.sidebar).inner_margin(Margin::symmetric(8, 0)))
                .show(ui, |ui| self.range_bar(ui, &t));
        }

        // The drawing toolbar slides in and out, like the other panels.
        let tk = motion::toggle(
            ui.ctx(),
            Id::new("toolbar-open"),
            self.layout.toolbar && !covered,
            motion::STANDARD,
        );
        if tk > 0.001 {
            egui::Panel::left("drawing-toolbar")
                .exact_size(TOOLBAR_W * tk)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(t.sidebar).inner_margin(Margin::symmetric(0, 6)))
                .show(ui, |ui| {
                    ui.set_opacity(tk);
                    // Keep the tools at full width while it slides.
                    let r = ui.max_rect();
                    let full = Rect::from_min_size(pos2(r.right() - TOOLBAR_W, r.top()), vec2(TOOLBAR_W, r.height()));
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(full));
                    child.set_clip_rect(r.intersect(ui.clip_rect()));
                    self.drawing_toolbar(&mut child, &t, false)
                });
        }

        egui::CentralPanel::no_frame()
            .frame(egui::Frame::new().fill(t.sidebar).inner_margin(Margin {
                left: (GAP * (1.0 - tk)).round() as i8,
                right: if open { 0 } else { GAP as i8 },
                top: GAP as i8,
                bottom: if covered { GAP as i8 } else { 0 },
            }))
            .show(ui, |ui| {
                // A maximized panel leaves no room for the chart.
                if ui.max_rect().height() < 60.0 {
                    return;
                }
                cards.push(ui.max_rect());
                if self.settings.is_some() {
                    self.settings_page(ui, &t);
                } else if ov {
                    self.overview_page(ui, &t);
                } else {
                    self.chart_grid(ui, &t)
                }
            });

        // Round the cards' corners and edge them, drawn last so they sit
        // over what the panels painted (and under popups and dialogs).
        let p = ui
            .ctx()
            .layer_painter(egui::LayerId::new(egui::Order::Middle, Id::new("cards")));
        for r in cards {
            if r.width() > 2.0 * CARD_R && r.height() > 2.0 * CARD_R {
                round_corners(&p, r, CARD_R, t.sidebar);
                p.rect_stroke(
                    r,
                    CornerRadius::same(CARD_R as u8),
                    Stroke::new(1.0, motion::with_alpha(t.border, 0.9)),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }

    /// The workspaces, above everything (they hold the rest).
    pub(crate) fn workspace_panel(&mut self, ui: &mut Ui, t: &Theme) {
        egui::Panel::top("workspaces")
            .exact_size(crate::workspaces::BAR_H)
            .resizable(false)
            .show_separator_line(false)
            // The top bar's colour, so the two read as one band.
            .frame(
                egui::Frame::new()
                    .fill(t.sidebar)
                    // 8 at the right, as the top bar: the window buttons
                    // sit over its right end.
                    .inner_margin(Margin {
                        left: 10,
                        right: 8,
                        top: 0,
                        bottom: 0,
                    }),
            )
            .show(ui, |ui| self.workspace_bar(ui, t));
    }

    // ------------------------------------------------------------ top bar

    /// The charts' own buttons, at the right of the chart toolbar: the
    /// multi-chart view, the layout menu and snapshot. Laid out right to
    /// left. (The app's are in the title row: `window_buttons`.)
    fn chart_buttons(&mut self, ui: &mut Ui, t: &Theme, compact: bool) {
        ui.spacing_mut().item_spacing.x = w::SQUARE_GAP;
        let snap = w::bar_square(ui, t, ph::CAMERA, tr("Take a snapshot (Alt+S)"), false);
        cursor::mark(ui, Spot::Bar("snapshot"), snap.rect);
        egui::Popup::menu(&snap).show(|ui| {
            ui.set_width(220.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            if w::menu_item(ui, t, Some(ph::DOWNLOAD_SIMPLE), tr("Download image"), "", false).clicked() {
                self.take_snapshot(crate::snapshot::Snap::Save);
                ui.close();
            }
            if w::menu_item(ui, t, Some(ph::COPY), tr("Copy image"), "", false).clicked() {
                self.take_snapshot(crate::snapshot::Snap::Copy);
                ui.close();
            }
            if w::menu_item(ui, t, Some(ph::FOLDER_OPEN), tr("Open snapshots folder"), "", false).clicked() {
                let dir = self.snapshots_dir();
                let _ = std::fs::create_dir_all(&dir);
                crate::app::open_path(&dir.join("."));
                ui.close();
            }
        });
        // The layout's name with a caret, as on TradingView; a folder
        // icon when the bar is short of room.
        let name = elide(&self.layout_name, 18);
        let resp = if compact {
            w::bar_square(ui, t, ph::FOLDER_SIMPLE, tr("Layouts"), false)
        } else {
            w::bar_button(
                ui,
                t,
                None,
                &format!("{name}  {}", ph::CARET_DOWN),
                tr("Layouts"),
                false,
            )
        };
        cursor::mark(ui, Spot::Bar("layout"), resp.rect);
        self.still_open(ui, &resp, "layout");
        egui::Popup::menu(&resp)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| self.layout_menu(ui, t));
        let resp = w::bar_square(ui, t, ph::LAYOUT, tr("Multi-chart view"), self.chart_count() > 1);
        cursor::mark(ui, Spot::Bar("grid"), resp.rect);
        egui::Popup::menu(&resp)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| self.grid_menu(ui, t));
    }

    /// The app's own buttons, in the title row before the window's: the
    /// overview, the theme, Settings and full screen, on every desk. Laid
    /// out right to left.
    pub(crate) fn window_buttons(&mut self, ui: &mut Ui, t: &Theme) {
        ui.spacing_mut().item_spacing.x = w::SQUARE_GAP;
        let full = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
        let glyph = if full { ph::CORNERS_IN } else { ph::CORNERS_OUT };
        if w::bar_square(ui, t, glyph, tr("Fullscreen mode (Shift F)"), full).clicked() {
            crate::titlebar::toggle_fullscreen(ui.ctx(), self.own_titlebar);
        }
        let open = self.settings.is_some();
        let gear = w::bar_square(ui, t, ph::GEAR_SIX, tr("Settings"), open);
        cursor::mark(ui, Spot::Bar("settings"), gear.rect);
        if gear.clicked() {
            if open {
                self.settings = None;
            } else {
                self.open_settings(crate::settings::Cat::General);
            }
        }
        let (glyph, tip) = if t.dark {
            (ph::SUN, tr("Switch to light theme"))
        } else {
            (ph::MOON, tr("Switch to dark theme"))
        };
        let other = w::bar_square(ui, t, glyph, tip, false);
        cursor::mark(ui, Spot::Theme, other.rect);
        if other.clicked() {
            self.toggle_dark(ui.ctx());
        }
        // A desk with the overview on it has it there.
        if self.desk_tree().is_none_or(|n| !n.has(crate::desk::Piece::Overview)) {
            let ov = self.overview_open();
            let resp = crate::overview::button(ui, t, ov, &self.keys);
            self.overview.drawn.borrow_mut().button = Some(resp.rect);
            cursor::mark(ui, Spot::Bar("overview"), resp.rect);
            if resp.clicked() {
                self.set_overview(!ov);
            }
        }
    }

    pub(crate) fn top_bar(&mut self, ui: &mut Ui, t: &Theme) {
        // Narrow windows drop the labels next to icons first.
        let compact = ui.available_width() < 1240.0;
        let label = |s: &'static str| if compact { "" } else { s };
        // The right-hand group is laid out first, so the left one can only
        // take the space that's left and never runs underneath it.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            self.chart_buttons(ui, t, compact);

            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                ui.spacing_mut().item_spacing.x = 2.0;

                // What fits: each item's width as last drawn; when they don't
                // all fit, the starred bars styles and intervals other than
                // the current one go first (styles, then intervals, from the
                // right), then the tools one by one from the right, down to
                // the ticker and the interval.
                let widths_id = Id::new("top-bar-widths");
                let mut widths: std::collections::HashMap<String, f32> =
                    ui.data(|d| d.get_temp(widths_id)).unwrap_or_default();
                let intervals = self.intervals();
                let tf_now = self.chart.tf;
                let styles = self.bars_styles();
                let kind = self.chart.style.kind;
                // (key, priority: 0 always stays, higher goes first)
                let mut plan: Vec<(String, u32)> = vec![("ticker".into(), 0), ("compare".into(), 83)];
                for tf in &intervals {
                    plan.push((format!("iv:{}", tf.label()), if *tf == tf_now { 0 } else { 100 }));
                }
                if !intervals.contains(&tf_now) {
                    plan.push(("iv-now".into(), 0));
                }
                plan.push(("iv-menu".into(), 0));
                // Starred styles keep the order they were starred in; the
                // current one stays in its place and goes with the menu.
                for k in &styles {
                    plan.push((format!("bs:{}", k.key()), if *k == kind { 0 } else { 101 }));
                }
                plan.push(("bars".into(), 84));
                for (key, pri) in [
                    ("indicators", 85),
                    ("templates", 86),
                    ("alert", 87),
                    ("replay", 88),
                    ("undo", 89),
                    ("redo", 90),
                ] {
                    plan.push((key.into(), pri));
                }
                let width_of = |k: &str| widths.get(k).copied().unwrap_or(34.0);
                // Dividers sit before the interval, style, alert and undo groups.
                let div_w = widths.get("div").copied().unwrap_or(9.0);
                let groups: [&[&str]; 4] = [
                    &["iv"],
                    &["bs:", "bars", "indicators", "templates"],
                    &["alert", "replay"],
                    &["undo", "redo"],
                ];
                let in_group = |k: &str, g: &[&str]| {
                    g.iter().any(|p| {
                        k == *p || (p.ends_with(':') && k.starts_with(p)) || (*p == "iv" && k.starts_with("iv"))
                    })
                };
                let mut shown: Vec<bool> = vec![true; plan.len()];
                let room = ui.available_width();
                loop {
                    let mut total: f32 = plan
                        .iter()
                        .zip(&shown)
                        .filter(|(_, on)| **on)
                        .map(|((k, _), _)| width_of(k))
                        .sum();
                    for g in groups {
                        if plan.iter().zip(&shown).any(|((k, _), on)| *on && in_group(k, g)) {
                            total += div_w;
                        }
                    }
                    if total <= room {
                        break;
                    }
                    // The highest priority still shown, the rightmost of equals.
                    let drop = plan
                        .iter()
                        .enumerate()
                        .filter(|(i, (_, p))| shown[*i] && *p > 0)
                        .max_by_key(|(i, (_, p))| (*p, *i))
                        .map(|(i, _)| i);
                    match drop {
                        Some(i) => {
                            shown[i] = false;
                            if plan[i].0 == "bars" {
                                let now = format!("bs:{}", kind.key());
                                if let Some(j) = plan.iter().position(|(k, _)| *k == now) {
                                    shown[j] = false;
                                }
                            }
                        }
                        None => break,
                    }
                }
                #[cfg(test)]
                {
                    let keys: Vec<String> = plan
                        .iter()
                        .zip(&shown)
                        .filter(|(_, on)| **on)
                        .map(|((k, _), _)| k.clone())
                        .collect();
                    ui.data_mut(|d| d.insert_temp(Id::new("top-bar-shown"), keys));
                }
                let show = |k: &str| plan.iter().zip(&shown).any(|((key, _), on)| *on && key == k);
                let group_shown = |g: &[&str]| plan.iter().zip(&shown).any(|((k, _), on)| *on && in_group(k, g));
                macro_rules! measured {
                    ($key:expr, $body:block) => {{
                        let x0 = ui.cursor().min.x;
                        $body;
                        let x1 = ui.cursor().min.x;
                        widths.insert($key.to_string(), x1 - x0);
                        let spot = match $key.to_string().as_str() {
                            "ticker" => Some("ticker"),
                            // An interval without a button of its own.
                            "iv-menu" => Some("interval"),
                            "bars" => Some("bars"),
                            "compare" => Some("compare"),
                            "templates" => Some("templates"),
                            _ => None,
                        }
                        .map(Spot::Bar);
                        let spot = spot.or_else(|| {
                            let label = $key.to_string();
                            let tf = intervals
                                .iter()
                                .find(|tf| label.strip_prefix("iv:") == Some(&tf.label()));
                            tf.map(|tf| Spot::Interval(*tf))
                        });
                        if let Some(s) = spot {
                            let row = ui.max_rect();
                            let r =
                                Rect::from_x_y_ranges(x0..=(x1 - 2.0).max(x0), row.y_range()).shrink2(vec2(0.0, 5.0));
                            cursor::mark(ui, s, r);
                        }
                    }};
                }

                // Symbol search: TradingView opens it when you start typing.
                let ticker = self.chart.symbol.ticker().to_string();
                measured!("ticker", {
                    if w::bar_button(
                        ui,
                        t,
                        Some(ph::MAGNIFYING_GLASS),
                        &ticker,
                        tr("Symbol search (start typing anywhere)"),
                        false,
                    )
                    .clicked()
                    {
                        self.modal = Some(Modal::Symbol(crate::dialogs::SymbolSearch::new("")));
                    }
                });
                // The chart's own controls stand down while the overview
                // shows (search stays: picking a symbol opens its chart).
                if self.overview_open() {
                    ui.disable();
                }
                if show("compare") {
                    measured!("compare", {
                        if w::bar_button(ui, t, Some(ph::PLUS_CIRCLE), "", tr("Compare or add symbol"), false).clicked()
                        {
                            self.modal = Some(Modal::Symbol(crate::dialogs::SymbolSearch::for_compare()));
                        }
                    });
                }
                measured!("div", {
                    w::vdivider(ui, t);
                });

                // Starred intervals inline, the rest in the menu; the
                // current one always shows, beside the menu when not starred.
                for tf in &intervals {
                    let key = format!("iv:{}", tf.label());
                    if show(&key) {
                        measured!(key, {
                            if w::bar_button(ui, t, None, &tf.label(), "", tf_now == *tf).clicked() {
                                self.set_interval_synced(*tf);
                            }
                        });
                    }
                }
                if !intervals.contains(&tf_now) {
                    measured!("iv-now", {
                        w::bar_button(ui, t, None, &tf_now.label(), "", true);
                    });
                }
                measured!("iv-menu", {
                    self.interval_menu(ui, t);
                });

                // Bars styles the same way: starred ones inline in the order
                // they were starred, the current one beside the menu when
                // not starred, then the menu.
                if group_shown(groups[1]) {
                    w::vdivider(ui, t);
                }
                for k in &styles {
                    let key = format!("bs:{}", k.key());
                    if show(&key) {
                        measured!(key, {
                            let k = *k;
                            let paint = |p: &egui::Painter, r: Rect, c: egui::Color32| {
                                crate::chart::style::paint_kind_icon(p, r, k, c)
                            };
                            if w::bar_icon_toggle(ui, t, tr(k.name()), k == kind, paint).clicked() {
                                self.set_bars_style(k);
                            }
                        });
                    }
                }
                if show("bars") {
                    measured!("bars", {
                        if !styles.contains(&kind) {
                            let paint = |p: &egui::Painter, r: Rect, c: egui::Color32| {
                                crate::chart::style::paint_kind_icon(p, r, kind, c)
                            };
                            w::bar_icon_toggle(ui, t, tr(kind.name()), true, paint);
                        }
                        self.chart_type_menu(ui, t);
                    });
                }
                if show("indicators") {
                    measured!("indicators", {
                        if w::bar_button(
                            ui,
                            t,
                            Some(ph::FUNCTION),
                            tr("Indicators"),
                            tr("Indicators, metrics and strategies (/)"),
                            false,
                        )
                        .clicked()
                        {
                            let has = !self.store.favorites("indicator").is_empty();
                            self.modal = Some(Modal::Indicators(crate::dialogs::Indicators::new(has)));
                        }
                    });
                }
                if show("templates") {
                    measured!("templates", {
                        self.templates_menu(ui, t);
                    });
                }
                if group_shown(groups[2]) {
                    w::vdivider(ui, t);
                }
                if show("alert") {
                    measured!("alert", {
                        if w::bar_button(
                            ui,
                            t,
                            Some(ph::ALARM),
                            label(tr("Alert")),
                            tr("Create alert (Alt+A)"),
                            false,
                        )
                        .clicked()
                        {
                            self.open_alert_dialog(None);
                        }
                    });
                }
                if show("replay") {
                    measured!("replay", {
                        if w::bar_button(
                            ui,
                            t,
                            Some(ph::REWIND),
                            label(tr("Replay")),
                            tr("Bar replay"),
                            self.chart.replay.is_some(),
                        )
                        .clicked()
                        {
                            self.chart.toggle_replay();
                        }
                    });
                }
                if group_shown(groups[3]) {
                    w::vdivider(ui, t);
                }
                // Undo and redo look like the drawing toolbar's buttons.
                if show("undo") {
                    measured!("undo", {
                        let undo_tip = self.keys.tip(tr("Undo"), Action::Undo);
                        let can_undo = self.chart.can_undo();
                        if ui
                            .add_enabled_ui(can_undo, |ui| {
                                w::tool_button(ui, t, ph::ARROW_U_UP_LEFT, &undo_tip, false, 30.0)
                            })
                            .inner
                            .clicked()
                        {
                            self.undo_step();
                        }
                    });
                }
                if show("redo") {
                    measured!("redo", {
                        let redo_tip = self.keys.tip(tr("Redo"), Action::Redo);
                        let can_redo = self.chart.can_redo();
                        if ui
                            .add_enabled_ui(can_redo, |ui| {
                                w::tool_button(ui, t, ph::ARROW_U_UP_RIGHT, &redo_tip, false, 30.0)
                            })
                            .inner
                            .clicked()
                        {
                            self.redo_step();
                        }
                    });
                }
                ui.data_mut(|d| d.insert_temp(widths_id, widths));
            });
        });
    }

    /// The top bar's "more intervals" menu (its rows: `interval_rows`).
    fn interval_menu(&mut self, ui: &mut Ui, t: &Theme) {
        let resp = w::bar_button(ui, t, Some(ph::CARET_DOWN), "", tr("Intervals"), false);
        // A fixed id: starring or unstarring changes the buttons before
        // this one, and the menu must stay open (as the bars style menu).
        let menu_id = Id::new("interval-menu");
        if self.still_menu.as_deref() == Some("interval") {
            self.still_menu = None;
            egui::Popup::open_id(ui.ctx(), menu_id);
        }
        egui::Popup::menu(&resp)
            .id(menu_id)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                if self.interval_rows(ui, t) {
                    ui.close();
                }
            });
    }

    /// The intervals menu's rows: every standard interval by unit, a star
    /// beside each to pin it to the top bar, and a field for a custom one
    /// ("7m", "3h"). Returns whether one was picked (the menu closes).
    fn interval_rows(&mut self, ui: &mut Ui, t: &Theme) -> bool {
        ui.set_width(196.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        let favs = self.intervals();
        let mut last = None;
        for tf in Timeframe::STANDARD {
            let unit = match tf.unit {
                Unit::Second | Unit::Minute => tr("MINUTES"),
                Unit::Hour => tr("HOURS"),
                _ => tr("DAYS"),
            };
            if last != Some(unit) {
                if last.is_some() {
                    w::menu_rule(ui, t);
                }
                w::menu_heading(ui, t, unit);
                last = Some(unit);
            }
            let fav = favs.contains(tf);
            let (pick, star) = interval_row(ui, t, *tf, self.chart.tf == *tf, fav);
            if star {
                self.toggle_interval_favorite(*tf);
            } else if pick {
                self.set_interval_synced(*tf);
                return true;
            }
        }
        w::menu_rule(ui, t);
        let id = Id::new("custom-interval");
        let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        let r = ui.add(
            w::field(&mut text)
                .hint_text(tr("Custom: 7m, 3h, 2D"))
                .desired_width(f32::INFINITY),
        );
        let mut picked = false;
        if r.lost_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter))
            && let Some(tf) = Timeframe::parse(&text)
        {
            self.set_interval_synced(tf);
            text.clear();
            picked = true;
        }
        ui.data_mut(|d| d.insert_temp(id, text));
        picked
    }

    /// The intervals menu from the interval in a chart's legend (`Action::
    /// IntervalMenu`): the top bar's rows, for any chart, in its own window
    /// too.
    pub(crate) fn legend_interval_menu(&mut self, ctx: &egui::Context) {
        if self.interval_menu.is_some_and(|(chart, _)| chart != self.chart.id) {
            self.interval_menu = None;
        }
        crate::chart::ui::set_interval_menu_open(ctx, self.interval_menu.map(|(chart, _)| chart));
        let Some((_, at)) = self.interval_menu else {
            return;
        };
        let t = self.t();
        let mut picked = false;
        let area = egui::Area::new(Id::new("legend-interval-menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(at.left_bottom() + egui::vec2(0.0, 4.0))
            .constrain(true)
            .show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| picked = self.interval_rows(ui, &t));
            });
        // A press on the interval itself is its toggle's (`Action::
        // IntervalMenu`), not a click outside: closing here would reopen it.
        let outside = ctx
            .input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten())
            .is_some_and(|p| !area.response.rect.contains(p) && !at.contains(p));
        if picked || outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.interval_menu = None;
            crate::chart::ui::set_interval_menu_open(ctx, None);
        }
    }

    /// The bars style menu, from the caret after the styles: every style, a
    /// star beside each to pin it to the top bar (as the interval menu).
    fn chart_type_menu(&mut self, ui: &mut Ui, t: &Theme) {
        let resp = w::bar_button(ui, t, Some(ph::CARET_DOWN), "", tr("Bars style"), false);
        // A fixed id: starring changes the buttons before this one, and the
        // menu must stay open.
        let menu_id = Id::new("bars-style-menu");
        if self.still_menu.as_deref() == Some("type") {
            self.still_menu = None;
            egui::Popup::open_id(ui.ctx(), menu_id);
        }
        let favs = self.bars_styles();
        egui::Popup::menu(&resp)
            .id(menu_id)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(236.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                for k in SeriesKind::ALL {
                    if k == SeriesKind::HeikinAshi {
                        w::menu_rule(ui, t);
                    }
                    let on = self.chart.style.kind == k;
                    let paint =
                        |p: &egui::Painter, r: Rect, c: egui::Color32| crate::chart::style::paint_kind_icon(p, r, k, c);
                    let row = w::menu_item_painted_trailing(ui, t, paint, tr(k.name()), on, 32.0);
                    if row_star(ui, t, &row, favs.contains(&k)) {
                        self.toggle_bars_style_favorite(k);
                    } else if row.clicked() {
                        self.set_bars_style(k);
                        ui.close();
                    }
                }
            });
    }

    /// Indicator templates: save the current set, apply, star or delete
    /// saved ones. Starred ones sit beside the button.
    fn templates_menu(&mut self, ui: &mut Ui, t: &Theme) {
        let resp = w::bar_button(ui, t, Some(ph::SQUARES_FOUR), "", tr("Indicator templates"), false);
        self.still_open(ui, &resp, "templates");
        egui::Popup::menu(&resp)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(250.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                if w::menu_item(ui, t, Some(ph::FLOPPY_DISK), tr("Save indicator template"), "", false).clicked() {
                    self.modal = Some(Modal::SaveTemplate {
                        kind: TemplateKind::Indicators,
                        name: String::new(),
                        keep_text: false,
                        look: None,
                    });
                    ui.close();
                }
                let list = self.store.templates("indicators").to_vec();
                if !list.is_empty() {
                    w::menu_rule(ui, t);
                }
                let favs = self.store.favorites(TEMPLATE_FAVS).to_vec();
                for tpl in list {
                    let n = tpl.name.clone();
                    let fav = favs.contains(&n);
                    let resp = w::menu_item(ui, t, Some(" "), &n, "", false);
                    let star_r = Rect::from_center_size(resp.rect.left_center() + vec2(18.0, 0.0), vec2(24.0, 24.0));
                    let star = ui.interact(star_r, resp.id.with("star"), Sense::click());
                    let c = if fav {
                        t.warn
                    } else {
                        motion::lerp_color(t.text3, t.text, motion::hover(&star))
                    };
                    if fav {
                        w::filled_star(ui.painter(), star_r.center(), 6.5, c);
                    } else {
                        ui.painter().text(
                            star_r.center(),
                            Align2::CENTER_CENTER,
                            ph::STAR,
                            theme::regular(14.0),
                            c,
                        );
                    }
                    let bin = Rect::from_center_size(resp.rect.right_center() - vec2(16.0, 0.0), vec2(24.0, 24.0));
                    let b = ui.interact(bin, resp.id.with("del"), Sense::click());
                    let near = motion::hover_if(&resp, resp.hovered() || b.hovered() || star.hovered());
                    if near > 0.0 {
                        ui.painter().text(
                            bin.center(),
                            Align2::CENTER_CENTER,
                            ph::TRASH,
                            theme::regular(14.0),
                            motion::with_alpha(motion::lerp_color(t.text3, t.neg, motion::hover(&b)), near),
                        );
                    }
                    if star
                        .on_hover_text(if fav {
                            tr("Remove from the top bar")
                        } else {
                            tr("Show in the top bar")
                        })
                        .clicked()
                    {
                        self.toggle_favorite(TEMPLATE_FAVS, &n);
                    } else if b.clicked() {
                        if fav {
                            self.toggle_favorite(TEMPLATE_FAVS, &n);
                        }
                        self.delete_template(TemplateKind::Indicators, &n);
                    } else if resp.clicked() {
                        self.apply_indicator_template(&n);
                        ui.close();
                    }
                }
            });
        // Starred templates, one click each.
        let names: Vec<String> = self
            .store
            .templates("indicators")
            .iter()
            .map(|t| t.name.clone())
            .collect();
        for n in self.store.favorites(TEMPLATE_FAVS).to_vec() {
            if names.contains(&n) && w::bar_button(ui, t, None, &elide(&n, 16), &n, false).clicked() {
                self.apply_indicator_template(&n);
            }
        }
    }

    // ---------------------------------------------------- drawing toolbar

    /// The drawing tools, one under another, or in a row when `flat`.
    pub(crate) fn drawing_toolbar(&mut self, ui: &mut Ui, t: &Theme, flat: bool) {
        let area = if flat {
            egui::ScrollArea::horizontal()
        } else {
            egui::ScrollArea::vertical()
        };
        area.scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                if flat {
                    ui.horizontal_centered(|ui| self.drawing_tools(ui, t, true));
                } else {
                    ui.vertical_centered(|ui| self.drawing_tools(ui, t, false));
                }
            });
    }

    fn drawing_tools(&mut self, ui: &mut Ui, t: &Theme, flat: bool) {
        let rule = |ui: &mut Ui| {
            if flat {
                w::vdivider(ui, t);
            } else {
                w::hdivider(ui, t, TOOLBAR_W);
            }
        };
        {
            ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
            for group in Group::ALL {
                self.tool_group(ui, t, group);
            }
            rule(ui);
            let measure = Tool::Measure;
            let m_resp = w::tool_button(
                ui,
                t,
                ph::RULER,
                tr("Measure (or Shift+drag)"),
                self.layout.tool == measure,
                36.0,
            );
            if m_resp.clicked() {
                self.pick_tool(measure);
            }
            let m_fav = self.is_tool_favorite(measure);
            egui::Popup::context_menu(&m_resp).show(|ui| {
                ui.set_width(180.0);
                let label = if m_fav {
                    tr("Remove from favorites")
                } else {
                    tr("Add to favorites")
                };
                if w::menu_item(ui, t, Some(ph::STAR), label, "", false).clicked() {
                    self.toggle_favorite_tool(measure);
                    ui.close();
                }
            });
            let zoom = Tool::Zoom;
            let z_resp = w::tool_button(
                ui,
                t,
                ph::MAGNIFYING_GLASS_PLUS,
                tr("Zoom in (drag a range)"),
                self.layout.tool == zoom,
                36.0,
            );
            if z_resp.clicked() {
                self.pick_tool(zoom);
            }
            let z_fav = self.is_tool_favorite(zoom);
            egui::Popup::context_menu(&z_resp).show(|ui| {
                ui.set_width(180.0);
                let label = if z_fav {
                    tr("Remove from favorites")
                } else {
                    tr("Add to favorites")
                };
                if w::menu_item(ui, t, Some(ph::STAR), label, "", false).clicked() {
                    self.toggle_favorite_tool(zoom);
                    ui.close();
                }
            });
            rule(ui);
            let tip = self
                .keys
                .tip(tr("Magnet mode: snap to open, high, low, close"), Action::Magnet);
            // Lit as it works now: flipped while its key is held.
            let held = self.keys.held(Hold::Magnet, ui.input(|i| i.modifiers));
            let l = &mut self.layout;
            let magnet = w::tool_button(ui, t, ph::MAGNET, &tip, l.magnet != held, 36.0);
            cursor::mark(ui, Spot::Bar("magnet"), magnet.rect);
            if magnet.clicked() {
                self.layout.magnet = !self.layout.magnet;
            }
            // TradingView's pencil: the same switch as Settings → Drawings →
            // After drawing (on = keep the tool).
            if w::tool_button(
                ui,
                t,
                ph::PENCIL_SIMPLE,
                tr("Stay in drawing mode"),
                !self.back_to_cursor,
                36.0,
            )
            .clicked()
            {
                self.set_after_drawing(!self.back_to_cursor);
            }
            let l = &mut self.layout;
            let lock = if l.lock_drawings {
                ph::LOCK_SIMPLE
            } else {
                ph::LOCK_SIMPLE_OPEN
            };
            let locked = w::tool_button(ui, t, lock, tr("Lock all drawings"), l.lock_drawings, 36.0);
            cursor::mark(ui, Spot::Bar("lock_drawings"), locked.rect);
            if locked.clicked() {
                self.layout.lock_drawings = !self.layout.lock_drawings;
            }
            let l = &mut self.layout;
            let eye = if l.hide_drawings { ph::EYE_SLASH } else { ph::EYE };
            let hide = l.hide_drawings;
            let eye = w::tool_button(
                ui,
                t,
                eye,
                &self.keys.tip(tr("Hide all drawings"), Action::HideDrawings),
                hide,
                36.0,
            );
            cursor::mark(ui, Spot::Bar("hide_drawings"), eye.rect);
            if eye.clicked() {
                self.layout.hide_drawings = !self.layout.hide_drawings;
            }
            let l = &mut self.layout;
            let fav_tip = if l.fav_toolbar {
                tr("Hide favorite drawings toolbar")
            } else {
                tr("Show favorite drawings toolbar")
            };
            if w::tool_button(ui, t, ph::STAR, fav_tip, l.fav_toolbar, 36.0).clicked() {
                l.fav_toolbar = !l.fav_toolbar;
            }
            rule(ui);
            let resp = w::tool_button(ui, t, ph::TRASH, tr("Remove drawings or indicators"), false, 36.0);
            egui::Popup::menu(&resp).show(|ui| {
                ui.set_width(220.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                let n = self.chart.drawings.len();
                let label = if n == 1 {
                    tr("Remove 1 drawing").to_string()
                } else {
                    trf!("Remove {n} drawings")
                };
                if w::menu_row(ui, t, Some(ph::PENCIL_SIMPLE_SLASH), &label, "", false, n > 0).clicked() {
                    self.chart.push_undo();
                    self.chart.drawings.clear();
                    self.chart.drawings_changed += 1;
                    ui.close();
                }
                let k = self.chart.studies.len();
                let label = if k == 1 {
                    tr("Remove 1 indicator").to_string()
                } else {
                    trf!("Remove {k} indicators")
                };
                if w::menu_row(ui, t, Some(ph::FUNCTION), &label, "", false, k > 0).clicked() {
                    let ids: Vec<u64> = self.chart.studies.iter().map(|s| s.uid).collect();
                    for id in ids {
                        self.chart.remove_study(id);
                    }
                    ui.close();
                }
            });
        }
    }

    /// The tool a group shows: the last one picked from it (one of its
    /// own: layouts saved before Measure and Zoom had no group may hold
    /// one of them as the Cursors' tool).
    pub(crate) fn group_tool(&self, g: Group) -> Tool {
        self.layout
            .group_tools
            .iter()
            .find(|(x, t)| *x == g && g.tools().contains(t))
            .map(|(_, t)| *t)
            .unwrap_or(g.tools()[0])
    }

    pub(crate) fn pick_tool(&mut self, tool: Tool) {
        if let Some(g) = tool.group() {
            self.layout.group_tools.retain(|(x, _)| *x != g);
            self.layout.group_tools.push((g, tool));
        }
        self.layout.tool = tool;
        self.chart_ui.draw.cancel();
    }

    /// One toolbar button with a flyout of the group's tools: a click uses
    /// the shown tool, and a click on it once it's in use, or a right-click,
    /// opens the list (where tools are starred, too).
    fn tool_group(&mut self, ui: &mut Ui, t: &Theme, g: Group) {
        let shown = self.group_tool(g);
        let active = self.layout.tool.group() == Some(g);
        let resp = w::tool_button(
            ui,
            t,
            shown.icon(),
            &format!("{} ({})", tr(shown.name()), tr(g.name())),
            active,
            36.0,
        );
        let open_id = Id::new(("tool-flyout", g));
        if resp.clicked() {
            if active && self.layout.tool == shown {
                egui::Popup::toggle_id(ui.ctx(), open_id);
            } else {
                self.pick_tool(shown);
            }
        }
        if resp.secondary_clicked() {
            egui::Popup::toggle_id(ui.ctx(), open_id);
        }
        egui::Popup::from_response(&resp)
            .id(open_id)
            .open_memory(None)
            .align(egui::RectAlign::RIGHT_START)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                // As wide as its longest row (name, shortcut and star).
                let width = g
                    .tools()
                    .iter()
                    .map(|tool| {
                        let keys = self.keys.label(Action::Tool(*tool));
                        w::menu_row_width(ui, true, tr(tool.name()), &keys, STAR_W)
                    })
                    .fold(230.0_f32, f32::max);
                ui.set_width(width.ceil());
                ui.spacing_mut().item_spacing.y = 1.0;
                w::menu_heading(ui, t, &tr(g.name()).to_uppercase());
                for tool in g.tools() {
                    let on = self.layout.tool == *tool;
                    let fav = self.is_tool_favorite(*tool);
                    let keys = self.keys.label(Action::Tool(*tool));
                    let (item_resp, star_resp) = tool_menu_row(ui, t, *tool, &keys, on, fav);
                    if star_resp.clicked() {
                        self.toggle_favorite_tool(*tool);
                    } else if item_resp.clicked() {
                        self.pick_tool(*tool);
                        ui.close();
                    }
                }
            });
    }

    // --------------------------------------------------------------- rail

    fn rail(&mut self, ui: &mut Ui, t: &Theme) {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for wd in Widget::ALL {
                // Settings covers the side panel: its button there leaves
                // Settings and shows it.
                let active = self.layout.widget == Some(wd) && self.settings.is_none();
                let resp = if wd == Widget::Claude {
                    crate::claude::mark::rail_button(ui, t, tr(wd.title()), active, 34.0)
                } else {
                    w::tool_button(ui, t, wd.icon(), tr(wd.title()), active, 34.0)
                };
                cursor::mark(ui, Spot::Rail(wd), resp.rect);
                // An agent waiting for an answer, or done meanwhile.
                if wd == Widget::Claude
                    && let Some(c) = self.claude.dot(t)
                {
                    let dot = resp.rect.right_top() + vec2(-8.0, 8.0);
                    ui.painter().circle_filled(dot, 3.5, c);
                }
                if wd == Widget::Notifications && self.notes.unread > 0 {
                    let dot = resp.rect.right_top() + vec2(-8.0, 8.0);
                    ui.painter().circle_filled(dot, 3.5, t.accent);
                }
                if resp.clicked() {
                    self.layout.widget = if active { None } else { Some(wd) };
                    self.settings = None;
                }
            }
            ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let on = self
                    .settings
                    .as_ref()
                    .is_some_and(|s| s.cat == crate::settings::Cat::Shortcuts);
                if w::tool_button(ui, t, ph::KEYBOARD, tr("Keyboard shortcuts"), on, 34.0).clicked() {
                    self.open_settings(crate::settings::Cat::Shortcuts);
                }
                if self.updater.prompt() {
                    self.update_button(ui, t);
                }
            });
        });
    }

    /// The quiet update prompt: an icon with an accent dot. Click to update;
    /// while it downloads, a ring around it fills with the progress; once
    /// installed, a full ring and a restart icon. Never installs on its own.
    pub(crate) fn update_button(&mut self, ui: &mut Ui, t: &Theme) {
        use crate::updater::Phase;
        let tip = match &self.updater.phase {
            Phase::Available(r) => trf!("Opentern {} is available. Click to update.", r.version),
            Phase::Manual(r, why) => trf!("Opentern {} is available. {why}.", r.version, why = trm(why)),
            Phase::Installing(r) => match self.updater.step {
                opentern_core::update::Step::Checking => tr("Checking the download").into(),
                opentern_core::update::Step::Installing => trf!("Installing {}", r.version),
                opentern_core::update::Step::Retrying => tr("Connection dropped, trying again").into(),
                _ => trf!("Downloading {} ({:.0}%)", r.version, self.updater.progress * 100.0),
            },
            Phase::Retry(_, why) => trf!(
                "Couldn't update: {}. Click to try again.",
                trm(why).trim_end_matches('.')
            ),
            Phase::Ready(r) => trf!("Opentern {} is installed. Click to restart.", r.version),
            _ => String::new(),
        };
        let size = 34.0;
        let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
        let hover = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::MICRO);
        let installing = matches!(self.updater.phase, Phase::Installing(_));
        let ready = matches!(self.updater.phase, Phase::Ready(_));
        // The ring eases towards the download's progress.
        let target = if ready {
            1.0
        } else {
            self.updater.progress.clamp(0.0, 1.0)
        };
        let shown = motion::tween(ui.ctx(), resp.id.with("ring"), target, motion::STANDARD);
        let c = rect.center();
        // Pointed out from the "Update available" card: its highlight
        // breathes a few times, so it's easy to find.
        if let Some(at) = self.update_pulse {
            const BREATHS: f32 = 3.0;
            const BREATH: f32 = 1.6;
            let el = at.elapsed().as_secs_f32();
            if el >= BREATHS * BREATH || resp.clicked() {
                self.update_pulse = None;
            } else {
                // 0 → 1 → 0 each breath, smooth at both ends.
                let b = (std::f32::consts::PI * el / BREATH).sin().powi(2);
                let p = ui.painter();
                // A highlight on the button itself: a faint wash and a
                // firmer edge, no wider than the button.
                p.rect_filled(rect, CornerRadius::same(7), motion::with_alpha(t.accent, 0.12 * b));
                p.rect_stroke(
                    rect,
                    CornerRadius::same(7),
                    Stroke::new(2.0, motion::with_alpha(t.accent, 0.6 * b)),
                    egui::StrokeKind::Inside,
                );
                ui.ctx().request_repaint();
            }
        }
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), hover));
        let retry = matches!(self.updater.phase, Phase::Retry(..));
        let glyph = if ready || retry {
            ph::ARROW_CLOCKWISE
        } else if installing {
            ph::ARROW_DOWN
        } else {
            ph::ARROW_CIRCLE_UP
        };
        let col = motion::lerp_color(t.text2, t.text, hover.max(if installing || ready { 1.0 } else { 0.0 }));
        let icon_size = if installing || ready { 13.0 } else { 18.0 };
        p.text(c, Align2::CENTER_CENTER, glyph, theme::regular(icon_size), col);
        if installing || ready {
            let rad = 12.0;
            let ring = if ready { t.pos } else { t.accent };
            p.circle_stroke(c, rad, Stroke::new(1.8, motion::with_alpha(t.text3, 0.35)));
            let arc = |from: f32, len: f32| -> Vec<egui::Pos2> {
                let n = 48;
                (0..=n)
                    .map(|k| {
                        let a = from + len * k as f32 / n as f32;
                        c + vec2(a.cos(), a.sin()) * rad
                    })
                    .collect()
            };
            let top = -std::f32::consts::FRAC_PI_2;
            let waiting = !matches!(self.updater.step, opentern_core::update::Step::Downloading(_));
            if installing && (self.updater.progress <= 0.0 || waiting) {
                // Waiting for the first bytes: a short arc going round.
                let spin = ui.input(|i| i.time) as f32 * 4.0;
                p.add(egui::Shape::line(arc(top + spin, 1.4), Stroke::new(1.8, ring)));
            } else if shown > 0.0 {
                p.add(egui::Shape::line(
                    arc(top, shown * std::f32::consts::TAU),
                    Stroke::new(1.8, ring),
                ));
            }
            if installing {
                ui.ctx().request_repaint();
            }
        } else {
            let dot = rect.right_top() + vec2(-8.0, 8.0);
            p.circle_filled(dot, 3.5, if retry { t.warn } else { t.accent });
        }
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip);
        if resp.clicked() {
            self.update_action(ui.ctx());
        }
    }

    // ------------------------------------------------------- widget panel

    fn widget_panel(&mut self, ui: &mut Ui, t: &Theme) {
        let full = ui.max_rect();
        ui.painter().rect_filled(full, CornerRadius::ZERO, t.bg);
        // The gap to the chart's left is the drag handle.
        let d = w::drag_handle(
            ui,
            t,
            Rect::from_min_max(
                pos2(full.left() - GAP, full.top()),
                pos2(full.left() + 1.0, full.bottom()),
            ),
            "widget-resize",
            true,
        );
        let edge = pos2(full.left() - GAP / 2.0, full.center().y);
        cursor::mark_free(ui, Spot::SideEdge, Rect::from_center_size(edge, vec2(8.0, 30.0)));
        if d != 0.0 {
            self.layout.widget_w = (self.layout.widget_w - d).clamp(SIDE_MIN, SIDE_MAX);
        }
        let Some(widget) = self.layout.widget else { return };
        // A child of exactly the panel's size, clipped: content that's too
        // wide (a long indicator name) must never widen the panel, or it
        // slides under the chart card.
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(full));
        child.set_clip_rect(full.intersect(ui.clip_rect()));
        let ui = &mut child;
        self.widget_body(ui, t, widget);
    }

    /// A widget's title and contents, filling `ui`.
    pub(crate) fn widget_body(&mut self, ui: &mut Ui, t: &Theme, widget: Widget) {
        egui::Frame::new()
            // Scrolled lists fade into this.
            .fill(t.bg)
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if !matches!(widget, Widget::Watchlist | Widget::Alerts | Widget::Claude) {
                    ui.horizontal(|ui| {
                        ui.set_height(26.0);
                        ui.label(egui::RichText::new(tr(widget.title())).font(theme::semibold(14.0)));
                        if widget == Widget::Calendar {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                self.calendar_picker(ui, t);
                            });
                        }
                        if widget == Widget::Notifications && !self.notes.list.is_empty() {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if small_button(ui, t, tr("Clear all"), false).clicked() {
                                    self.notes.list.clear();
                                }
                            });
                        }
                    });
                    ui.add_space(6.0);
                }
                match widget {
                    Widget::Watchlist => self.watchlist_widget(ui, t),
                    Widget::ObjectTree => self.objects_widget(ui, t),
                    Widget::Alerts => self.alerts_widget(ui, t),
                    Widget::Notifications => self.notifications_widget(ui, t),
                    Widget::Claude => self.claude_widget(ui, t),
                    Widget::Hotlists => self.hotlists_widget(ui, t),
                    Widget::Dom => self.dom_widget(ui, t),
                    Widget::News => self.news_widget(ui, t),
                    Widget::Calendar => self.calendar_widget(ui, t),
                }
            });
    }

    // --------------------------------------------------------- range bar

    /// Auto scale on the main pane (Alt U).
    pub(crate) fn toggle_auto_scale(&mut self) {
        if let Some(p) = self.chart.panes.first_mut() {
            p.scale.auto = !p.scale.auto;
        }
    }

    /// Log scale (Alt L, as on TradingView).
    pub(crate) fn toggle_log_scale(&mut self) {
        self.chart.log = !self.chart.log;
        self.chart.percent = false;
        if let Some(p) = self.chart.panes.first_mut() {
            p.scale.auto = true;
        }
        self.chart.touch();
    }

    /// Upside down: high at the bottom (Alt I, as on TradingView).
    pub(crate) fn toggle_invert_scale(&mut self) {
        self.chart.invert = !self.chart.invert;
        self.chart.touch();
    }

    /// Percent scale (Alt P, as on TradingView).
    pub(crate) fn toggle_percent_scale(&mut self) {
        self.chart.percent = !self.chart.percent;
        self.chart.log = false;
    }

    pub(crate) fn range_bar(&mut self, ui: &mut Ui, t: &Theme) {
        let roomy = ui.available_width() > 760.0;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let auto = self.chart.panes.first().is_some_and(|p| p.scale.auto);
            if small_button(ui, t, tr("auto"), auto)
                .on_hover_text(self.keys.tip(tr("Auto (fits data to screen)"), Action::AutoScale))
                .clicked()
            {
                self.toggle_auto_scale();
            }
            if small_button(ui, t, tr("log"), self.chart.log)
                .on_hover_text(self.keys.tip(tr("Log scale"), Action::LogScale))
                .clicked()
            {
                self.toggle_log_scale();
            }
            let has_divs = self.chart.corporate.as_ref().is_some_and(|c| !c.dividends.is_empty());
            if has_divs
                && small_button(ui, t, tr("ADJ"), self.chart.adj)
                    .on_hover_text(tr("Adjust prices for dividends"))
                    .clicked()
            {
                let on = !self.chart.adj;
                self.chart.set_adj(on);
            }
            if self.chart.can_ext() {
                let ext = small_button(ui, t, tr("EXT"), self.chart.ext).on_hover_text(tr("Extended trading hours"));
                cursor::mark(ui, Spot::Bar("ext"), ext.rect);
                if ext.clicked() {
                    self.toggle_ext();
                }
            }
            if small_button(ui, t, "%", self.chart.percent)
                .on_hover_text(self.keys.tip(tr("Percent scale"), Action::PercentScale))
                .clicked()
            {
                self.toggle_percent_scale();
            }
            if roomy {
                w::vdivider(ui, t);
                // Minutes only, repainting on the minute: a seconds clock
                // would cost a frame every second while idle.
                let now = jiff::Timestamp::now().to_zoned(self.chart.tz.clone());
                let clock = format!(
                    "{}  {}",
                    now.strftime("%H:%M"),
                    crate::timezones::offset_label(&self.chart.tz)
                );
                let resp = small_button(ui, t, &clock, false)
                    .on_hover_text(crate::timezones::choice_name(&self.chart.style.timezone));
                cursor::mark(ui, Spot::Bar("clock"), resp.rect);
                self.still_open(ui, &resp, "timezone");
                egui::Popup::menu(&resp)
                    .align(egui::RectAlign::TOP_END)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        ui.set_width(250.0);
                        let mut choice = self.chart.style.timezone.clone();
                        let exchange = self.chart.sym_tz.clone();
                        if crate::timezones::picker(ui, t, Id::new("clock-tz-search"), &mut choice, &exchange) {
                            let mut s = self.chart.style.clone();
                            s.timezone = choice;
                            self.set_chart_style(s);
                        }
                    });
                let secs = 60 - (now.second() as u64).min(59);
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(secs));
                // Trading sessions, when the Calendar's Sessions view puts
                // them here; the date ranges keep their room.
                if self.sessions_in_bar() {
                    self.session_chips(ui, t, 340.0);
                }
            }
            w::vdivider(ui, t);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                ui.spacing_mut().item_spacing.x = 0.0;
                // Under the toolbar's column: hide or show the drawing toolbar.
                // The ranges then start where the chart does. (A desk of
                // one's own has the toolbar where it was put.)
                if self.desk_tree().is_none() {
                    let shown = self.layout.toolbar;
                    let (glyph, tip) = if shown {
                        (ph::CARET_DOUBLE_LEFT, tr("Hide the drawing toolbar"))
                    } else {
                        (ph::CARET_DOUBLE_RIGHT, tr("Show the drawing toolbar"))
                    };
                    let col = TOOLBAR_W - 8.0;
                    ui.add_space(((col - 26.0) / 2.0).max(0.0));
                    if w::tool_button(ui, t, glyph, tip, false, 26.0).clicked() {
                        self.layout.toolbar = !shown;
                    }
                    ui.add_space(((col - 26.0) / 2.0).max(0.0) + if shown { 0.0 } else { 4.0 });
                }
                // TradingView's date ranges: each picks an interval and
                // fits that much history on screen.
                for (label, tf, days) in [
                    ("1D", "1m", 1),
                    ("5D", "5m", 5),
                    ("1M", "30m", 30),
                    ("3M", "1h", 91),
                    ("6M", "2h", 182),
                    (nt!("YTD"), "1D", 0),
                    ("1Y", "1D", 365),
                    ("5Y", "1W", 1826),
                    (nt!("All"), "1M", -1),
                ] {
                    if small_button(ui, t, tr(label), false).clicked()
                        && let Some(tf) = Timeframe::parse(tf)
                    {
                        self.set_interval_synced(tf);
                        self.chart.fit_days = Some(days);
                    }
                }
            });
        });
    }

    // ------------------------------------------------------ bottom panel

    /// The height the chart and the bottom panel's content share.
    fn shared_h(&self) -> f32 {
        panel_max_h(self.egui_ctx.content_rect().height()) + CHART_MIN
    }

    /// How tall the panel's content is drawn.
    pub(crate) fn panel_shown(&self) -> f32 {
        let window = self.egui_ctx.content_rect().height();
        let most = panel_max_h(window);
        if self.layout.panel_max && self.layout.tab.is_some() {
            (window - crate::workspaces::BAR_H - TOP_H - TABS_H - GAP).max(140.0)
        } else if self.layout.panel_max {
            most
        } else {
            self.layout.panel_h.min(most)
        }
    }

    /// Sets how tall the panel is (the agent's `open_panel`).
    pub(crate) fn size_panel(&mut self, size: crate::claude::control::PanelSize) {
        use crate::claude::control::PanelSize;
        self.layout.panel_max = size == PanelSize::Max;
        if let PanelSize::Share(s) = size {
            let most = panel_max_h(self.egui_ctx.content_rect().height());
            self.layout.panel_h = (self.shared_h() * s).clamp(140.0, most);
        }
    }

    /// The panel's share of that height, in percent; `None` when it's
    /// maximized.
    pub(crate) fn panel_share(&self) -> Option<u32> {
        (!self.layout.panel_max).then(|| {
            let most = panel_max_h(self.egui_ctx.content_rect().height());
            (self.layout.panel_h.min(most) / self.shared_h() * 100.0).round() as u32
        })
    }

    /// The tab strip and, when a tab is open, its body, all one card: a slim
    /// one while it's closed. Returns the card's rect.
    fn bottom_panel(&mut self, ui: &mut Ui, t: &Theme, k: f32) -> Rect {
        let full = ui.max_rect();
        self.panel_rect = None;
        let card = Rect::from_min_max(
            pos2(full.left() + GAP, full.top()),
            pos2(
                full.right() - if self.layout.widget.is_some() { 0.0 } else { GAP },
                full.bottom() - GAP,
            ),
        );
        ui.painter().rect_filled(card, CornerRadius::ZERO, t.bg);
        if k > 0.0 {
            let edge = pos2(full.center().x, full.top());
            cursor::mark_free(ui, Spot::PanelEdge, Rect::from_center_size(edge, vec2(30.0, 8.0)));
            let d = w::drag_handle(
                ui,
                t,
                Rect::from_min_max(
                    pos2(full.left(), full.top() - 4.0),
                    pos2(full.right(), full.top() + 4.0),
                ),
                "panel-resize",
                false,
            );
            if d != 0.0 {
                if self.layout.panel_max {
                    // Dragging a maximized panel starts from its full height.
                    self.layout.panel_max = false;
                    self.layout.panel_h = full.height() - TABS_H;
                }
                let most = panel_max_h(ui.ctx().content_rect().height());
                // From what shows (a window made shorter may have shrunk it).
                self.layout.panel_h = (self.layout.panel_h.min(most) - d).clamp(140.0, most);
            }
        }
        let strip = card.with_max_y(card.top() + TABS_H - GAP);
        ui.scope_builder(egui::UiBuilder::new().max_rect(strip.shrink2(vec2(6.0, 0.0))), |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let room = (ui.available_width() - 64.0).max(60.0);
                w::tab_scroll(ui, "panel-tabs", self.layout.tab, room, |ui, reveal| {
                    for tab in Tab::ALL {
                        let active = self.layout.tab == Some(tab);
                        let r = small_button(ui, t, tr(tab.title()), active);
                        cursor::mark(ui, Spot::PanelTab(tab), r.rect);
                        if active && reveal {
                            r.scroll_to_me(Some(Align::Center));
                        }
                        if r.clicked() {
                            self.layout.tab = if active { None } else { Some(tab) };
                            // Opened to work in it.
                            self.editor.home = tab == Tab::Editor && !active;
                        }
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let open = self.layout.tab.is_some();
                    let glyph = if open { ph::CARET_DOWN } else { ph::CARET_UP };
                    let tip = if open { tr("Collapse panel") } else { tr("Open panel") };
                    if w::tool_button(ui, t, glyph, tip, false, 26.0).clicked() {
                        self.layout.tab = if open { None } else { Some(self.last_tab) };
                    }
                    let max = self.layout.panel_max;
                    let (g, tip) = if max {
                        (ph::ARROWS_IN_SIMPLE, tr("Restore panel"))
                    } else {
                        (ph::ARROWS_OUT_SIMPLE, tr("Maximize panel"))
                    };
                    let size = w::tool_button(ui, t, g, tip, max, 26.0);
                    cursor::mark(ui, Spot::PanelSize, size.rect);
                    if size.clicked() {
                        self.layout.panel_max = !max;
                        if !max && self.layout.tab.is_none() {
                            self.layout.tab = Some(self.last_tab);
                        }
                    }
                });
            });
        });
        if let Some(tab) = self.layout.tab {
            self.last_tab = tab;
        }
        if k > 0.01 {
            let body = card.with_min_y(strip.bottom());
            ui.painter().hline(
                body.x_range(),
                body.top() - 0.5,
                Stroke::new(1.0, motion::with_alpha(t.border, k)),
            );
            ui.scope(|ui| {
                ui.set_opacity(k);
                self.tab_body(ui, t, self.last_tab, body);
            });
        }
        card
    }

    /// A tab's contents in `body`.
    pub(crate) fn tab_body(&mut self, ui: &mut Ui, t: &Theme, tab: Tab, body: Rect) {
        // A child that can't grow the panel: content taller than the panel
        // is clipped (and scrolls where it's long), never pushes the tab
        // strip under the range bar.
        // The editor runs edge to edge, like an IDE; the rest get a margin.
        let inner = if tab == Tab::Editor {
            self.panel_rect = Some(body);
            body
        } else {
            body.shrink(12.0)
        };
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        child.set_clip_rect(body.intersect(ui.clip_rect()));
        let ui = &mut child;
        match tab {
            Tab::Screener => self.screener_tab(ui, t),
            Tab::Seasonality => {
                let body = cursor::clip(ui, cursor::Scene::Seasonality, ui.clip_rect());
                ui.set_clip_rect(body);
                self.seasonal_tab(ui, t)
            }
            Tab::Indices => self.indices_tab(ui, t),
            Tab::Editor => self.editor_tab(ui, t),
            Tab::Report => self.report_tab(ui, t),
            Tab::Lab => self.lab_tab(ui, t),
            Tab::Paper => self.paper_tab(ui, t),
        }
    }

    // ------------------------------------------------------------- chart

    /// One chart in `ui`'s rect (the active one, or a slot swapped in).
    pub(crate) fn chart_area_in(&mut self, ui: &mut Ui, t: &Theme) {
        // Its colours are the app theme's (each theme keeps its own).
        if self.chart.style.follow_theme(t) {
            if let Some(g) = &mut self.chart.style_given {
                g.follow_theme(t);
            }
            self.chart.touch();
        }
        let (up, down) = (self.chart.style.up_body, self.chart.style.down_body);
        let mut bars = false;
        for s in &mut self.chart.studies {
            let meta = s.meta();
            bars |= s.look.follow_bars(meta, up, down);
        }
        if bars {
            self.chart.touch();
        }
        let interactive = self.modal.is_none()
            && self.study_menu.is_none()
            && self.compare_menu.is_none()
            && self.price_menu.is_none()
            && self.chart_menu.is_none()
            && self.interval_menu.is_none()
            && !self.desks.building
            && !egui::Popup::is_any_open(ui.ctx());
        let saved = self.draw_styles.clone();
        let styles = move |tool| {
            saved
                .get(&tool)
                .cloned()
                .unwrap_or_else(|| crate::chart::draw::DrawStyle::for_tool(tool))
        };
        let mods = ui.input(|i| i.modifiers);
        let tools = crate::chart::drawing_ui::Tools {
            tool: self.layout.tool,
            // Holding the magnet's key turns it on, or off, for the moment.
            magnet: self.layout.magnet != self.keys.held(Hold::Magnet, mods),
            straight: self.keys.held(Hold::Straight, mods),
            lock_all: self.layout.lock_drawings,
            hide_all: self.layout.hide_drawings,
            style: &styles,
            logos: Some(&self.logos),
        };
        let actions = crate::chart::ui::show(ui, &mut self.chart, &mut self.chart_ui, t, interactive, &tools);
        // Not on the chart when its shortcut was pressed: just picked.
        self.chart_ui.draw.place_now = false;
        let finished = self.chart_ui.draw.finished;
        // A drawing tool stays picked until another is (or Esc), unless
        // Settings → Drawings says back to the cursor; zooming and measuring
        // are always one go, as on TradingView.
        if finished
            && (matches!(self.layout.tool, Tool::Zoom | Tool::Measure)
                || (self.back_to_cursor && self.layout.tool.is_drawing() && !self.layout.tool.is_brush()))
        {
            self.layout.tool = Tool::Cross;
        }
        self.chart_actions(actions);
    }
}

/// Shortens `s` to `max` characters with an ellipsis.
fn elide(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max - 1).collect::<String>())
    }
}

/// A compact text button for the range bar and panel tabs.
pub(crate) fn small_button(ui: &mut Ui, t: &Theme, text: &str, active: bool) -> egui::Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::medium(12.5), t.text);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 16.0, 26.0), Sense::click());
    let hover = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::MICRO);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        // Inset, so two lit buttons side by side (log, auto) never touch.
        let pill = rect.shrink2(vec2(2.0, 0.0));
        p.rect_filled(pill, CornerRadius::same(6), motion::with_alpha(t.hover_wash(), hover));
        if active {
            p.rect_filled(pill, CornerRadius::same(6), t.accent_soft());
        }
        let color = if active {
            t.accent
        } else {
            motion::lerp_color(t.text2, t.text, hover)
        };
        p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, color);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// "1 minute", "3 hours", "1 week": TradingView's long interval names.
#[cfg(test)]
pub(crate) fn interval_name_for_tests(tf: Timeframe) -> String {
    interval_name(tf)
}

fn interval_name(tf: Timeframe) -> String {
    let n = tf.count;
    match (tf.unit, n) {
        (Unit::Second, 1) => tr("1 second").into(),
        (Unit::Second, _) => trf!("{n} seconds"),
        (Unit::Minute, 1) => tr("1 minute").into(),
        (Unit::Minute, _) => trf!("{n} minutes"),
        (Unit::Hour, 1) => tr("1 hour").into(),
        (Unit::Hour, _) => trf!("{n} hours"),
        (Unit::Day, 1) => tr("1 day").into(),
        (Unit::Day, _) => trf!("{n} days"),
        (Unit::Week, 1) => tr("1 week").into(),
        (Unit::Week, _) => trf!("{n} weeks"),
        (Unit::Month, 1) => tr("1 month").into(),
        (Unit::Month, _) => trf!("{n} months"),
    }
}

/// The star at a menu row's right end that pins it to the top bar: filled
/// when starred, else a quiet outline on every row (so it's plain that a
/// style can be starred), brighter while the row is pointed at. True when
/// it was clicked.
fn row_star(ui: &mut Ui, t: &Theme, row: &egui::Response, fav: bool) -> bool {
    let star_rect = Rect::from_center_size(pos2(row.rect.right() - 16.0, row.rect.center().y), vec2(24.0, 24.0));
    let star = ui.interact(star_rect, row.id.with("star"), Sense::click());
    let hover = motion::toggle(
        ui.ctx(),
        row.id.with("star-row"),
        row.hovered() || star.hovered(),
        motion::MICRO,
    );
    let star_alpha = if fav { 1.0 } else { 0.45 + 0.55 * hover };
    {
        let p = ui.painter();
        if fav {
            w::filled_star(p, star_rect.center(), 6.5, t.warn);
        } else {
            let c = motion::lerp_color(t.text3, t.text, motion::hover(&star));
            p.text(
                star_rect.center(),
                Align2::CENTER_CENTER,
                ph::STAR,
                theme::regular(14.0),
                motion::with_alpha(c, star_alpha),
            );
        }
    }
    star.on_hover_text(if fav {
        tr("Remove from the top bar")
    } else {
        tr("Show in the top bar")
    })
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .clicked()
}

/// One row of the interval menu. The star sits at the row's right end, a
/// quiet outline until starred (as the bars style menu's `row_star`).
/// Returns (picked, star clicked).
fn interval_row(ui: &mut Ui, t: &Theme, tf: Timeframe, current: bool, fav: bool) -> (bool, bool) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let star_rect = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(24.0, 24.0));
    let star = ui.interact(star_rect, resp.id.with("star"), Sense::click());
    let hover = motion::toggle(ui.ctx(), resp.id, resp.hovered() || star.hovered(), motion::MICRO);
    let p = ui.painter();
    if current {
        p.rect_filled(rect, CornerRadius::same(7), t.accent_soft());
    }
    p.rect_filled(rect, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), hover));
    p.text(
        pos2(rect.left() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        interval_name(tf),
        theme::regular(13.5),
        if current { t.accent } else { t.text },
    );
    // A quiet star on every row (brighter under the pointer), so it's plain
    // that intervals can be starred; filled once starred.
    let star_alpha = if fav { 1.0 } else { 0.45 + 0.55 * hover };
    {
        let c = if fav {
            t.warn
        } else {
            motion::lerp_color(t.text3, t.text, motion::hover(&star))
        };
        if fav {
            w::filled_star(p, star_rect.center(), 6.5, c);
        } else {
            p.text(
                star_rect.center(),
                Align2::CENTER_CENTER,
                ph::STAR,
                theme::regular(14.0),
                motion::with_alpha(c, star_alpha),
            );
        }
    }
    let star = star
        .on_hover_text(if fav {
            tr("Remove from the top bar")
        } else {
            tr("Show in the top bar")
        })
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    (resp.clicked(), star.clicked())
}

/// Fills the four corners of `r` outside a rounded rect of radius `rad`
/// with `fill`, so a panel painted square looks rounded.
pub(crate) fn round_corners(p: &egui::Painter, r: Rect, rad: f32, fill: egui::Color32) {
    use std::f32::consts::FRAC_PI_2;
    let corners = [
        (r.left_top(), pos2(r.left() + rad, r.top() + rad), 2.0),
        (r.right_top(), pos2(r.right() - rad, r.top() + rad), 3.0),
        (r.right_bottom(), pos2(r.right() - rad, r.bottom() - rad), 0.0),
        (r.left_bottom(), pos2(r.left() + rad, r.bottom() - rad), 1.0),
    ];
    let steps = 10;
    let mut mesh = egui::Mesh::default();
    for (corner, centre, q) in corners {
        let base = mesh.vertices.len() as u32;
        mesh.colored_vertex(corner, fill);
        for k in 0..=steps {
            let a = (q + k as f32 / steps as f32) * FRAC_PI_2;
            mesh.colored_vertex(centre + vec2(a.cos(), a.sin()) * rad, fill);
        }
        for k in 0..steps as u32 {
            mesh.add_triangle(base, base + 1 + k, base + 2 + k);
        }
    }
    p.add(mesh);
}

/// The room a flyout row keeps at its right end for the star.
const STAR_W: f32 = 28.0;

/// One row in a drawing-tool group's flyout: the tool, its shortcut and a
/// star that adds it to (or takes it off) the favourites toolbar. Returns
/// the row's and the star's responses.
fn tool_menu_row(
    ui: &mut Ui,
    t: &Theme,
    tool: Tool,
    keys: &str,
    selected: bool,
    fav: bool,
) -> (egui::Response, egui::Response) {
    let resp = w::menu_item_trailing(ui, t, Some(tool.icon()), tr(tool.name()), keys, selected, STAR_W);
    let star_r = Rect::from_center_size(resp.rect.right_center() - vec2(18.0, 0.0), vec2(24.0, 24.0));
    let star = ui.interact(star_r, resp.id.with("star"), Sense::click());
    if ui.is_rect_visible(resp.rect) {
        let p = ui.painter();
        let lit = motion::hover(&star);
        if fav {
            w::filled_star(p, star_r.center(), 6.5, motion::lerp_color(t.warn, t.text, lit * 0.25));
        } else {
            // An outline star shows on the row under the pointer.
            let near = motion::hover_if(&resp, resp.hovered() || star.hovered());
            if near > 0.0 {
                let c = motion::lerp_color(t.text3, t.warn, lit);
                p.text(
                    star_r.center(),
                    Align2::CENTER_CENTER,
                    ph::STAR,
                    theme::regular(14.0),
                    motion::with_alpha(c, near),
                );
            }
        }
    }
    let tip = if fav {
        tr("Remove from favorites")
    } else {
        tr("Add to favorites")
    };
    let star = star.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip);
    (resp, star)
}
