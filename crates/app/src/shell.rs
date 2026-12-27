//! The parts of the window: the charts' toolbar, the drawing toolbar, the
//! date ranges, every widget and every tab. Where each one goes is the desk's (`desk/`); the main desk
//! follows TradingView's arrangement, which traders already know. See
//! docs/design.md §4a.

use crate::app::App;
use crate::chart::draw::{Group, Tool};
use crate::chart::style::SeriesKind;
use crate::claude::cursor::{self, Spot};
use crate::desk::Piece;
use crate::dialogs::{Modal, TemplateKind};
use crate::i18n::{nt, tr, trf, trm};
use crate::icons::ph;
use crate::keys::{Action, Hold};
use crate::motion;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets as w;
use egui::{Align, Align2, CornerRadius, Id, Layout, Margin, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};
use opentern_core::{Timeframe, Unit};
use serde::{Deserialize, Serialize};

pub const TOP_H: f32 = 32.0;
pub const TOOLBAR_W: f32 = 48.0;
pub const RAIL_W: f32 = 46.0;
pub const RANGE_H: f32 = 32.0;
/// The bottom panel's tabs.
pub const STRIP_H: f32 = 35.0;
/// The gap between cards, and their corner radius.
pub const GAP: f32 = 5.0;
/// The least the chart keeps when the bottom panel grows (legend, a few
/// bars, the time scale).
pub(crate) const CHART_MIN: f32 = 180.0;

/// The bottom panel's tallest content height for a window this tall.
fn panel_max_h(window_h: f32) -> f32 {
    (window_h - crate::workspaces::BAR_H - TOP_H - RANGE_H - STRIP_H - 2.0 * GAP - CHART_MIN).max(140.0)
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
    /// The bottom panel's width beside the charts, and the side panel's
    /// height under them (the main desk's docks can be moved).
    pub panel_w: f32,
    pub widget_h: f32,
    /// How much of a desk without charts the chart over it takes (0: the
    /// usual).
    pub glance_w: f32,
    pub tool: Tool,
    /// The tool each toolbar group shows (the last one picked from it).
    pub group_tools: Vec<(Group, Tool)>,
    pub magnet: bool,
    pub lock_drawings: bool,
    pub hide_drawings: bool,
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
            panel_w: 480.0,
            widget_h: 280.0,
            glance_w: 0.0,
            tool: Tool::Cross,
            group_tools: Vec::new(),
            magnet: false,
            lock_drawings: false,
            hide_drawings: false,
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

/// One of TradingView's date ranges: it picks an interval and fits that much
/// history on screen.
pub(crate) struct DateRange {
    pub label: &'static str,
    tf: &'static str,
    /// 0 since New Year, -1 all there is.
    days: i64,
    /// What it shows, as its tooltip says.
    pub tip: &'static str,
}

const fn range(label: &'static str, tf: &'static str, days: i64, tip: &'static str) -> DateRange {
    DateRange { label, tf, days, tip }
}

pub(crate) const RANGES: [DateRange; 9] = [
    range("1D", "1m", 1, nt!("1 day in 1 minute intervals")),
    range("5D", "5m", 5, nt!("5 days in 5 minute intervals")),
    range("1M", "30m", 30, nt!("1 month in 30 minute intervals")),
    range("3M", "1h", 91, nt!("3 months in 1 hour intervals")),
    range("6M", "2h", 182, nt!("6 months in 2 hour intervals")),
    range(nt!("YTD"), "1D", 0, nt!("Year to date in 1 day intervals")),
    range("1Y", "1D", 365, nt!("1 year in 1 day intervals")),
    range("5Y", "1W", 1826, nt!("5 years in 1 week intervals")),
    range(nt!("All"), "1M", -1, nt!("All history in 1 month intervals")),
];

impl App {
    /// The whole window: the shown desk, or one being made.
    pub(crate) fn shell(&mut self, ui: &mut Ui) {
        let t = self.t();
        if self.desks.building {
            self.desk_builder(ui, &t)
        } else {
            self.desk_shell(ui, &t)
        }
    }

    /// The workspaces, above everything (they hold the rest).
    pub(crate) fn workspace_panel(&mut self, ui: &mut Ui, t: &Theme) {
        egui::Panel::top("workspaces")
            .exact_size(crate::workspaces::BAR_H)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(t.sidebar)
                    // 8 at the right: the window buttons line up with the
                    // rail under them.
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
                self.bar_snapshot(crate::snapshot::Snap::Save);
                ui.close();
            }
            if w::menu_item(ui, t, Some(ph::COPY), tr("Copy image"), "", false).clicked() {
                self.bar_snapshot(crate::snapshot::Snap::Copy);
                ui.close();
            }
            if w::menu_item(ui, t, Some(ph::FOLDER_OPEN), tr("Open snapshots folder"), "", false).clicked() {
                let dir = self.snapshots_dir();
                let _ = std::fs::create_dir_all(&dir);
                crate::app::open_path(&dir.join("."));
                ui.close();
            }
        });
        // A chart in its own window has no grid, and the layout is the desk's.
        if self.multi.own_bar.is_some() {
            return;
        }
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

    /// A picture of the charts, or of the one whose window's bar this is.
    fn bar_snapshot(&mut self, kind: crate::snapshot::Snap) {
        match self.multi.own_bar {
            Some(_) => self.snapshot_charts(kind),
            None => self.take_snapshot(kind),
        }
    }

    /// The id of something in the chart toolbar: a chart window's has its own.
    fn bar_id(&self, name: &'static str) -> Id {
        match self.multi.own_bar {
            Some(key) => Id::new((name, key)),
            None => Id::new(name),
        }
    }

    /// The app's own buttons, in the title row before the window's: the
    /// theme, Settings and full screen, and on the main desk the overview
    /// (others have it as a panel). Laid out right to left.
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
        if self.desk_tree().is_none() {
            let ov = self.overview_open();
            let resp = crate::overview::button(ui, t, ov, &self.keys);
            self.overview.drawn.borrow_mut().button = Some(resp.rect);
            cursor::mark(ui, Spot::Bar("overview"), resp.rect);
            if resp.clicked() {
                self.set_overview(!ov);
            }
        }
    }

    /// The charts' toolbar. Returns where its buttons are: between them the
    /// title row still moves the window.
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
                // the ticker and the interval. Tools that went are under "…".
                let widths_id = self.bar_id("top-bar-widths");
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
                let is_tool = |p: u32| (83..=90).contains(&p);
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
                    if plan.iter().zip(&shown).any(|((_, p), on)| !on && is_tool(*p)) {
                        total += w::SQUARE + 2.0;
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
                    ui.data_mut(|d| d.insert_temp(self.bar_id("top-bar-shown"), keys));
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
                if self.overview_open() && self.multi.own_bar.is_none() {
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
                let more: Vec<&str> = plan
                    .iter()
                    .zip(&shown)
                    .filter(|((_, p), on)| !**on && is_tool(*p))
                    .map(|((k, _), _)| k.as_str())
                    .collect();
                if !more.is_empty() {
                    self.more_tools(ui, t, &more);
                }
            });
        });
    }

    /// The toolbar's tools there's no room for, under one button.
    fn more_tools(&mut self, ui: &mut Ui, t: &Theme, more: &[&str]) {
        let resp = w::bar_square(ui, t, ph::DOTS_THREE, tr("More"), false);
        let id = self.bar_id("more-tools");
        // Which of its lists is open in its place, if any.
        let list_id = id.with("list");
        self.still_open(ui, &resp, "more");
        let open = egui::Popup::menu(&resp)
            .id(id)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                match ui.data(|d| d.get_temp::<&'static str>(list_id)) {
                    Some("bars") => return self.bars_style_rows(ui, t),
                    Some(_) => return self.template_rows(ui, t),
                    None => {}
                }
                ui.set_width(230.0);
                for k in more {
                    let (icon, label, action) = match *k {
                        "compare" => (ph::PLUS_CIRCLE, tr("Compare or add symbol"), None),
                        "bars" => (ph::CHART_BAR, tr("Bars style"), None),
                        "indicators" => (ph::FUNCTION, tr("Indicators"), None),
                        "templates" => (ph::SQUARES_FOUR, tr("Indicator templates"), None),
                        "alert" => (ph::ALARM, tr("Alert"), None),
                        "replay" => (ph::REWIND, tr("Replay"), None),
                        "undo" => (ph::ARROW_U_UP_LEFT, tr("Undo"), Some(Action::Undo)),
                        _ => (ph::ARROW_U_UP_RIGHT, tr("Redo"), Some(Action::Redo)),
                    };
                    let hint = action.map(|a| self.keys.label(a)).unwrap_or_default();
                    let can = match *k {
                        "undo" => self.chart.can_undo(),
                        "redo" => self.chart.can_redo(),
                        _ => true,
                    };
                    let on = *k == "replay" && self.chart.replay.is_some();
                    if !w::menu_row(ui, t, Some(icon), label, &hint, on, can).clicked() {
                        continue;
                    }
                    match *k {
                        "compare" => {
                            self.modal = Some(Modal::Symbol(crate::dialogs::SymbolSearch::for_compare()));
                        }
                        "bars" => {
                            ui.data_mut(|d| d.insert_temp(list_id, "bars"));
                            continue;
                        }
                        "templates" => {
                            ui.data_mut(|d| d.insert_temp(list_id, "templates"));
                            continue;
                        }
                        "indicators" => {
                            let has = !self.store.favorites("indicator").is_empty();
                            self.modal = Some(Modal::Indicators(crate::dialogs::Indicators::new(has)));
                        }
                        "alert" => self.open_alert_dialog(None),
                        "replay" => self.chart.toggle_replay(),
                        "undo" => self.undo_step(),
                        _ => self.redo_step(),
                    }
                    ui.close();
                }
            });
        if open.is_none() {
            ui.data_mut(|d| d.remove::<&'static str>(list_id));
        }
    }

    /// The top bar's "more intervals" menu (its rows: `interval_rows`).
    fn interval_menu(&mut self, ui: &mut Ui, t: &Theme) {
        let resp = w::bar_button(ui, t, Some(ph::CARET_DOWN), "", tr("Intervals"), false);
        // A fixed id: starring or unstarring changes the buttons before
        // this one, and the menu must stay open (as the bars style menu).
        let menu_id = self.bar_id("interval-menu");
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

    /// The intervals menu's rows: every interval by unit, a star beside each
    /// to pin it to the top bar, and a field for one of their own ("7m",
    /// "24h"), which keeps a row from then on. The star in the field pins
    /// what's typed; Enter goes to it. Returns whether one was picked (the
    /// menu closes).
    fn interval_rows(&mut self, ui: &mut Ui, t: &Theme) -> bool {
        ui.set_width(196.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        let favs = self.intervals();
        let list = self.menu_intervals();
        let mut click = None;
        // Room for the field and the bars above, in the smallest window.
        let most = (ui.ctx().content_rect().height() - 140.0).max(200.0);
        egui::ScrollArea::vertical()
            .max_height(most)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let mut last = None;
                for (tf, own) in list {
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
                    let c = interval_row(ui, t, tf, self.chart.tf == tf, favs.contains(&tf), own);
                    click = click.or(c.map(|c| (tf, c)));
                }
            });
        let mut picked = false;
        match click {
            Some((tf, RowClick::Star)) => self.toggle_interval_favorite(tf),
            Some((tf, RowClick::Remove)) => self.remove_interval(tf),
            Some((tf, RowClick::Pick)) => {
                self.set_interval_synced(tf);
                picked = true;
            }
            None => {}
        }
        w::menu_rule(ui, t);
        let id = Id::new("custom-interval");
        let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        let r = ui.add(
            w::field(&mut text)
                .hint_text(tr("Custom: 7m, 3h, 2D"))
                .desired_width(f32::INFINITY),
        );
        if let Some(tf) = App::typed_interval(&text) {
            if row_star(ui, t, &r, favs.contains(&tf)) {
                self.add_interval(tf);
                self.toggle_interval_favorite(tf);
                text.clear();
            } else if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.go_to_typed(tf);
                text.clear();
                picked = true;
            }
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
        let menu_id = self.bar_id("bars-style-menu");
        if self.still_menu.as_deref() == Some("type") {
            self.still_menu = None;
            egui::Popup::open_id(ui.ctx(), menu_id);
        }
        egui::Popup::menu(&resp)
            .id(menu_id)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| self.bars_style_rows(ui, t));
    }

    fn bars_style_rows(&mut self, ui: &mut Ui, t: &Theme) {
        let favs = self.bars_styles();
        ui.set_width(236.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        for k in SeriesKind::ALL {
            if k == SeriesKind::HeikinAshi {
                w::menu_rule(ui, t);
            }
            let on = self.chart.style.kind == k;
            let paint = |p: &egui::Painter, r: Rect, c: egui::Color32| crate::chart::style::paint_kind_icon(p, r, k, c);
            let row = w::menu_item_painted_trailing(ui, t, paint, tr(k.name()), on, 32.0);
            if row_star(ui, t, &row, favs.contains(&k)) {
                self.toggle_bars_style_favorite(k);
            } else if row.clicked() {
                self.set_bars_style(k);
                ui.close();
            }
        }
    }

    /// Indicator templates: save the current set, apply, star or delete
    /// saved ones. Starred ones sit beside the button.
    fn templates_menu(&mut self, ui: &mut Ui, t: &Theme) {
        let resp = w::bar_button(ui, t, Some(ph::SQUARES_FOUR), "", tr("Indicator templates"), false);
        self.still_open(ui, &resp, "templates");
        egui::Popup::menu(&resp)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| self.template_rows(ui, t));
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

    fn template_rows(&mut self, ui: &mut Ui, t: &Theme) {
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
                .tip(if fav {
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
    }

    // ---------------------------------------------------- drawing toolbar

    /// The drawing tools, one under another, or in a row when `flat`.
    /// Answers with how much room they'd take in all.
    pub(crate) fn drawing_toolbar(&mut self, ui: &mut Ui, t: &Theme, flat: bool) -> Vec2 {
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
            })
            .content_size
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

    /// The update pill, in the title row left of its buttons: click it to
    /// update; while it downloads it fills with the progress; once
    /// installed, it restarts Opentern. Never installs on its own.
    pub(crate) fn update_pill(&mut self, ui: &mut Ui, t: &Theme) {
        use crate::updater::Phase;
        use opentern_core::update::Step;
        const H: f32 = 24.0;
        const ICON_W: f32 = 26.0;
        let step = &self.updater.step;
        let loading = matches!(step, Step::Downloading(_));
        let percent = (self.updater.progress * 100.0).round();
        let (tip, label) = match &self.updater.phase {
            Phase::Available(r) => (
                trf!("Opentern {} is available. Click to update.", r.version),
                tr("Update available").to_string(),
            ),
            Phase::Manual(r, why) => (
                trf!("Opentern {} is available. {why}.", r.version, why = trm(why)),
                tr("Update available").to_string(),
            ),
            Phase::Installing(r) => (
                match step {
                    Step::Checking => tr("Checking the download").into(),
                    Step::Installing => trf!("Installing {}", r.version),
                    Step::Retrying => tr("Connection dropped, trying again").into(),
                    Step::Downloading(_) => trf!("Downloading {}", r.version),
                },
                match loading {
                    true => trf!("Updating {percent}%"),
                    false => tr("Updating").to_string(),
                },
            ),
            Phase::Retry(_, why) => (
                trf!(
                    "Couldn't update: {}. Click to try again.",
                    trm(why).trim_end_matches('.')
                ),
                tr("Update failed").to_string(),
            ),
            Phase::Ready(r) => (
                trf!("Opentern {} is installed. Click to restart.", r.version),
                tr("Restart Opentern").to_string(),
            ),
            _ => return,
        };
        let installing = matches!(self.updater.phase, Phase::Installing(_));
        let ready = matches!(self.updater.phase, Phase::Ready(_));
        let retry = matches!(self.updater.phase, Phase::Retry(..));
        let ink = if retry { t.warn } else { t.accent };
        let font = theme::medium(12.5);
        let text = ui.painter().layout_no_wrap(label, font.clone(), ink);
        // The percentage counts up without the pill changing its width.
        let widest = match installing && loading {
            true => {
                let most = trf!("Updating {percent}%", percent = 100);
                ui.painter().layout_no_wrap(most, font, ink).size().x
            }
            false => text.size().x,
        };
        // Only its icon where the row is short of room.
        let full = match ui.available_width() < 520.0 {
            true => ICON_W,
            false => ICON_W + widest + 11.0,
        };
        let id = Id::new("update-pill");
        // It comes in from the buttons, moving the workspaces' room along.
        let w = motion::tween_from(ui.ctx(), id.with("width"), 0.0, full, motion::STANDARD);
        let (rect, resp) = ui.allocate_exact_size(vec2(w, H), Sense::click());
        #[cfg(test)]
        ui.data_mut(|m| m.insert_temp(Id::new("update-pill-at"), rect));
        let hover = motion::toggle(ui.ctx(), id.with("hover"), resp.hovered() && !installing, motion::MICRO);
        let round = CornerRadius::same(7);
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let wash = |a: f32| motion::with_alpha(ink, a);
        p.rect_filled(rect, round, wash(if installing { 0.09 } else { 0.16 + 0.10 * hover }));
        if installing {
            let done = motion::tween(ui.ctx(), id.with("done"), self.updater.progress, motion::STANDARD);
            let part = rect.with_max_x(rect.left() + rect.width() * done.clamp(0.0, 1.0));
            p.with_clip_rect(part.intersect(p.clip_rect()))
                .rect_filled(rect, round, wash(0.20));
        }
        // Pointed out from the "Update available" card: its edge breathes a
        // few times.
        if let Some(at) = self.update_pulse {
            const BREATHS: f32 = 3.0;
            const BREATH: f32 = 1.6;
            let el = at.elapsed().as_secs_f32();
            if el >= BREATHS * BREATH || resp.clicked() {
                self.update_pulse = None;
            } else {
                // 0 → 1 → 0 each breath, smooth at both ends.
                let b = (std::f32::consts::PI * el / BREATH).sin().powi(2);
                p.rect_stroke(rect, round, Stroke::new(1.5, wash(0.75 * b)), egui::StrokeKind::Inside);
                ui.ctx().request_repaint();
            }
        }
        let c = pos2(rect.left() + ICON_W / 2.0, rect.center().y);
        if installing && (!loading || self.updater.progress <= 0.0) {
            // Nothing to count: a short arc going round.
            let spin = ui.input(|i| i.time) as f32 * 4.0;
            let arc = (0..=16).map(|k| {
                let a = spin + 4.2 * k as f32 / 16.0;
                c + vec2(a.cos(), a.sin()) * 5.0
            });
            p.add(egui::Shape::line(arc.collect(), Stroke::new(1.6, ink)));
        } else {
            let glyph = match ready || retry {
                true => ph::ARROW_CLOCKWISE,
                false if installing => ph::ARROW_DOWN,
                false => ph::ARROW_CIRCLE_UP,
            };
            p.text(c, Align2::CENTER_CENTER, glyph, theme::regular(15.0), ink);
        }
        if full > ICON_W {
            let at = pos2(rect.left() + ICON_W - 1.0, rect.center().y - text.size().y / 2.0);
            p.galley(at, text, ink);
        }
        if installing {
            ui.ctx().request_repaint();
        }
        let resp = match installing {
            true => resp,
            false => resp.on_hover_cursor(egui::CursorIcon::PointingHand),
        };
        if resp.tip(tip).clicked() {
            self.update_action(ui.ctx());
        }
    }

    // ------------------------------------------------------------ widgets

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
                        let font = theme::semibold(14.0);
                        let room = ui.available_width() - self.desks.corner;
                        let title = crate::format::elide_to(ui.painter(), tr(widget.title()), &font, room);
                        ui.label(egui::RichText::new(title).font(font));
                        if widget == Widget::Calendar {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(self.desks.corner);
                                self.calendar_picker(ui, t);
                            });
                        }
                        if widget == Widget::Notifications && !self.notes.list.is_empty() {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(self.desks.corner);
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
        self.chart.toggle_auto(0);
    }

    /// Log scale (Alt L, as on TradingView).
    pub(crate) fn toggle_log_scale(&mut self) {
        self.chart.toggle_log();
    }

    /// Upside down: high at the bottom (Alt I, as on TradingView).
    pub(crate) fn toggle_invert_scale(&mut self) {
        self.chart.invert = !self.chart.invert;
        self.chart.touch();
    }

    /// Percent scale (Alt P, as on TradingView).
    pub(crate) fn toggle_percent_scale(&mut self) {
        self.chart.toggle_percent();
    }

    /// Date ranges, and what they count in: adjusted, extended hours, the
    /// clock. (The scale's own buttons are in the chart's corner.)
    pub(crate) fn range_bar(&mut self, ui: &mut Ui, t: &Theme) {
        let roomy = ui.available_width() > 760.0;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let has_divs = self.chart.corporate.as_ref().is_some_and(|c| !c.dividends.is_empty());
            if has_divs
                && small_button(ui, t, tr("ADJ"), self.chart.adj)
                    .tip(tr("Adjust prices for dividends"))
                    .clicked()
            {
                let on = !self.chart.adj;
                self.chart.set_adj(on);
            }
            if self.chart.can_ext() {
                let ext = small_button(ui, t, tr("EXT"), self.chart.ext).tip(tr("Extended trading hours"));
                cursor::mark(ui, Spot::Bar("ext"), ext.rect);
                if ext.clicked() {
                    self.toggle_ext();
                }
            }
            if roomy {
                if ui.min_rect().width() > 0.0 {
                    w::vdivider(ui, t);
                }
                // Minutes only, repainting on the minute: a seconds clock
                // would cost a frame every second while idle.
                let now = jiff::Timestamp::now().to_zoned(self.chart.tz.clone());
                let clock = format!(
                    "{}  {}",
                    now.strftime("%H:%M"),
                    crate::timezones::offset_label(&self.chart.tz)
                );
                let resp =
                    small_button(ui, t, &clock, false).tip(crate::timezones::choice_name(&self.chart.style.timezone));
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
                            self.set_timezone(choice);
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
            if ui.min_rect().width() > 0.0 {
                w::vdivider(ui, t);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                ui.spacing_mut().item_spacing.x = 0.0;
                // Under the toolbar's column: hide the drawing toolbar. The
                // ranges then start where the chart does, and move along
                // with it. (A desk of one's own has the toolbar where it was
                // put.)
                let out = self.tools_out(ui.ctx());
                if self.desks.docked && out > 0.01 && self.multi.own_bar.is_none() {
                    let col = vec2((TOOLBAR_W - 8.0) * out, ui.available_height());
                    let (col, _) = ui.allocate_exact_size(col, Sense::hover());
                    let mut col_ui = ui.new_child(egui::UiBuilder::new().id_salt("tools-hide").max_rect(col));
                    col_ui.set_clip_rect(col.intersect(ui.clip_rect()));
                    col_ui.multiply_opacity(out);
                    let at = pos2(col.right() - (TOOLBAR_W - 8.0) / 2.0, col.center().y);
                    let (id, side) = (col_ui.id().with("button"), self.tools_side());
                    let tip = tr("Hide the drawing toolbar");
                    if crate::desk::fold_button(&col_ui, t, id, at, side, true, tip).clicked() {
                        self.show_tools(!self.layout.toolbar);
                    }
                }
                for r in &RANGES {
                    if small_button(ui, t, tr(r.label), false).tip(tr(r.tip)).clicked() {
                        self.show_range(r);
                    }
                }
                // Its shortcut opens the calendar where it was pressed.
                let own = self.active_window().map(|k| &self.multi.windows[k]);
                let own = own.filter(|w| w.bars.ranges).map(|w| w.key);
                let open = own == self.multi.own_bar && std::mem::take(&mut self.go_to_open);
                crate::chart::goto::button(ui, &mut self.chart, t, open);
            });
        });
    }

    /// Shows a date range on the active chart.
    pub(crate) fn show_range(&mut self, r: &DateRange) {
        if let Some(tf) = Timeframe::parse(r.tf) {
            self.set_interval_synced(tf);
            self.chart.fit_days = Some(r.days);
        }
    }

    // ------------------------------------------------------ bottom panel

    /// How far the bottom panel's contents can go, and what they share with
    /// the charts: heights, or widths once it's beside them.
    fn panel_room(&self) -> (f32, f32) {
        let window = self.egui_ctx.content_rect();
        if self.dock_upright(Piece::Tab(Tab::Editor)) {
            let side = Piece::Widget(Widget::Watchlist);
            let widget = self.layout.widget.filter(|_| self.dock_upright(side));
            let taken = 2.0 * RAIL_W + TOOLBAR_W + 2.0 * GAP + widget.map_or(0.0, |_| self.layout.widget_w);
            let all = (window.width() - taken).max(SIDE_MIN + 240.0);
            (all - 240.0, all)
        } else {
            let most = panel_max_h(window.height());
            (most, most + CHART_MIN)
        }
    }

    fn panel_size(&mut self) -> &mut f32 {
        if self.dock_upright(Piece::Tab(Tab::Editor)) {
            &mut self.layout.panel_w
        } else {
            &mut self.layout.panel_h
        }
    }

    /// How tall the panel's content is drawn (how wide, beside the charts).
    pub(crate) fn panel_shown(&self) -> f32 {
        let upright = self.dock_upright(Piece::Tab(Tab::Editor));
        let size = if upright {
            self.layout.panel_w
        } else {
            self.layout.panel_h
        };
        size.min(self.panel_room().0)
    }

    /// The bottom panel has the charts' place too.
    pub(crate) fn panel_whole(&self) -> bool {
        matches!(self.desks.max, Some(Piece::Tab(_)))
    }

    /// Sets how tall the panel is (the agent's `open_panel`).
    pub(crate) fn size_panel(&mut self, size: crate::claude::control::PanelSize) {
        use crate::claude::control::PanelSize;
        match size {
            PanelSize::Max => self.desks.max = Some(Piece::Tab(self.layout.tab.unwrap_or(self.last_tab))),
            PanelSize::Share(s) => {
                if self.panel_whole() {
                    self.leave_whole();
                }
                let (most, all) = self.panel_room();
                *self.panel_size() = (all * s).clamp(140.0, most);
            }
        }
    }

    /// The panel's share of that room, in percent; `None` when it has all of
    /// it.
    pub(crate) fn panel_share(&self) -> Option<u32> {
        (!self.panel_whole()).then(|| (self.panel_shown() / self.panel_room().1 * 100.0).round() as u32)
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
        self.follow_timezone();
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
            && !self.desks.beneath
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
        // Settings → Drawings says back to the cursor; Measure too. Zooming
        // is always one go, as on TradingView.
        if finished
            && (self.layout.tool == Tool::Zoom
                || (self.back_to_cursor
                    && (self.layout.tool == Tool::Measure
                        || (self.layout.tool.is_drawing() && !self.layout.tool.is_brush()))))
            || std::mem::take(&mut self.chart_ui.draw.leave)
        {
            self.layout.tool = Tool::Cross;
        }
        if let Some(id) = self.chart_ui.draw.restyled.take()
            && let Some(d) = self.chart.drawings.iter().find(|d| d.id == id)
        {
            let (tool, style) = (d.tool, d.style.clone());
            self.remember_drawing_style(tool, &style);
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
    small_button_for(ui, t, text, active, Sense::click())
}

/// One with a caret that opens a menu of choices, for the tightest rows.
/// Whether the choice changed.
pub(crate) fn small_menu<V: PartialEq + Clone>(
    ui: &mut Ui,
    t: &Theme,
    label: &str,
    current: &mut V,
    options: &[(V, &str)],
) -> egui::InnerResponse<bool> {
    let resp = small_button(ui, t, &format!("{label} {}", ph::CARET_DOWN), false);
    let mut changed = false;
    egui::Popup::menu(&resp).show(|ui| {
        ui.set_min_width(150.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        for (v, name) in options {
            changed |= crate::widgets::option_value(ui, current, v.clone(), *name).changed();
        }
    });
    egui::InnerResponse::new(changed, resp)
}

/// A row of them to pick from; a dropdown where there's no room for it.
pub(crate) fn small_buttons<V: PartialEq + Copy>(
    ui: &mut Ui,
    t: &Theme,
    id: &str,
    current: &mut V,
    options: &[(V, &str)],
) {
    let p = ui.painter();
    let text = |s: &str| p.layout_no_wrap(s.to_string(), theme::medium(12.5), t.text).size().x;
    let total: f32 = options.iter().map(|o| text(o.1) + 18.0).sum();
    if total > ui.available_width() {
        let room = ui.available_width();
        crate::widgets::folded(ui, egui::Id::new(id), current, options, room);
        return;
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (v, label) in options {
            if small_button(ui, t, label, *current == *v).clicked() {
                *current = *v;
            }
        }
    });
}

/// One that's a panel's tab: dragged, it takes the panel along.
pub(crate) fn panel_name(ui: &mut Ui, t: &Theme, text: &str, active: bool) -> egui::Response {
    small_button_for(ui, t, text, active, Sense::click_and_drag())
}

fn small_button_for(ui: &mut Ui, t: &Theme, text: &str, active: bool, sense: Sense) -> egui::Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::medium(12.5), t.text);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 16.0, 26.0), sense);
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
    star.tip(if fav {
        tr("Remove from the top bar")
    } else {
        tr("Show in the top bar")
    })
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .clicked()
}

/// What was clicked in a row of the intervals menu.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowClick {
    Pick,
    Star,
    Remove,
}

/// One row of the intervals menu: its name, the star at its right end, and
/// for one of their own a × beside the star while it's pointed at.
fn interval_row(ui: &mut Ui, t: &Theme, tf: Timeframe, current: bool, fav: bool, own: bool) -> Option<RowClick> {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let x_rect = Rect::from_center_size(pos2(rect.right() - 40.0, rect.center().y), vec2(24.0, 24.0));
    let x = own.then(|| ui.interact(x_rect, resp.id.with("remove"), Sense::click()));
    let over = resp.contains_pointer();
    let hover = motion::toggle(ui.ctx(), resp.id, over, motion::MICRO);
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
    let removed = x.is_some_and(|x| {
        let c = motion::lerp_color(t.text3, t.text, motion::hover(&x));
        ui.painter().text(
            x_rect.center(),
            Align2::CENTER_CENTER,
            ph::X,
            theme::regular(12.0),
            motion::with_alpha(c, hover),
        );
        x.tip(tr("Remove"))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    });
    let starred = row_star(ui, t, &resp, fav);
    let picked = resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    if starred {
        Some(RowClick::Star)
    } else if removed {
        Some(RowClick::Remove)
    } else {
        picked.then_some(RowClick::Pick)
    }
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
    let star = star.on_hover_cursor(egui::CursorIcon::PointingHand).tip(tip);
    (resp, star)
}
