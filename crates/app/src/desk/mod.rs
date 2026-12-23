//! Desks: the outermost level. A desk is a whole interface, made of the
//! pieces someone put on it (`tree.rs`) with their own row of workspaces,
//! and so their own layouts. The first one, TernDesk, is Opentern's usual
//! arrangement (`shell.rs`) and always there; the rest are made in the
//! builder (`build.rs`). Only those on screen are live: the main window's,
//! and those with a window of their own (`window.rs`).
//!
//! What asks for a panel that isn't on the desk (a shortcut, the agent, an
//! alert) still gets it: it opens as a drawer over the desk.

mod build;
mod tree;
mod wall;
mod window;

pub(crate) use build::Builder;
pub use tree::{Node, Piece};
pub(crate) use window::{charts, charts_mut};

use crate::app::App;
use crate::claude::cursor::{self, Spot};
use crate::i18n::{nt, tr, trf};
use crate::icons::ph;
use crate::motion;
use crate::shell::{CARD_R, GAP, SIDE_MAX, SIDE_MIN, Tab, Widget, round_corners, small_button};
use crate::theme::{self, Theme};
use crate::widgets as w;
use crate::workspaces::Workspaces;
use egui::{Align, Align2, CornerRadius, Id, Layout, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use opentern_core::Store;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tree::{FOLDED, STACK_H, Seam, Shown, TAB, TAB_GAP, TAB_PAD};

/// Settings key: the desks (each one's workspaces are under its own key,
/// `Desks::rows_key`).
const KEY: &str = "desks";

/// The main desk's id, and its name until it's given another.
const MAIN: u64 = 0;
const MAIN_NAME: &str = "TernDesk";

/// The strip along a drawer's top.
const DRAWER_H: f32 = 34.0;

/// The drawing tools' end with the button that folds them.
const FOLD_ROOM: f32 = 38.0;

/// What was open in the panels, kept while another desk shows.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Open {
    widget: Option<Widget>,
    tab: Option<Tab>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Desk {
    pub id: u64,
    /// Empty for Main until it's renamed.
    #[serde(default)]
    pub name: String,
    /// What's on it; none is Opentern's usual arrangement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<Node>,
    /// The layouts saved on it (the main desk has every other one).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    layouts: Vec<i64>,
    #[serde(default)]
    open: Open,
    /// Its drawing tools are folded away to a strip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    tools_away: bool,
}

impl Desk {
    fn main() -> Desk {
        Desk {
            id: MAIN,
            name: String::new(),
            tree: None,
            layouts: Vec::new(),
            open: Open::default(),
            tools_away: false,
        }
    }

    pub fn title(&self) -> String {
        if self.name.is_empty() {
            MAIN_NAME.to_string()
        } else {
            self.name.clone()
        }
    }
}

/// Desks to start from on a blank one (names are English keys).
fn starters() -> Vec<(&'static str, Node)> {
    use tree::{LAST, Place, Side};
    let w = |x| Node::one(Piece::Widget(x));
    let tab = |x| Node::one(Piece::Tab(x));
    let beside = |n: &mut Node, load, path: &[usize], side| n.place(load, &Place::Beside(path.to_vec(), side));
    let charts = || Node::fresh(Piece::Charts, None);
    let tidy = |n: Node| n.tidy(false).unwrap_or(Node::Empty);

    let mut trading = charts();
    beside(&mut trading, Node::one(Piece::DrawBar), &[1], Side::Left);
    let mut trading = tidy(trading);
    beside(&mut trading, tab(Tab::Paper), &[], Side::Bottom);
    beside(&mut trading, w(Widget::Watchlist), &[], Side::Right);
    let mut trading = tidy(trading);
    beside(&mut trading, w(Widget::Dom), &[1], Side::Bottom);

    let mut strategies = tab(Tab::Editor);
    beside(&mut strategies, charts(), &[], Side::Right);
    let mut strategies = tidy(strategies);
    beside(&mut strategies, tab(Tab::Report), &[1], Side::Bottom);
    let mut strategies = tidy(strategies);
    if let Some(at) = strategies.path_of(Piece::Tab(Tab::Report)) {
        strategies.place(tab(Tab::Lab), &Place::Into(at, LAST));
        strategies.bring(Piece::Tab(Tab::Report));
    }

    let mut research = w(Widget::Claude);
    beside(&mut research, charts(), &[], Side::Right);
    let mut research = tidy(research);
    beside(&mut research, w(Widget::News), &[1], Side::Bottom);

    let mut markets = Node::one(Piece::Overview);
    beside(&mut markets, w(Widget::Watchlist), &[], Side::Right);
    beside(&mut markets, tab(Tab::Screener), &[0], Side::Bottom);
    let mut markets = tidy(markets);
    beside(&mut markets, w(Widget::Hotlists), &[1], Side::Bottom);

    vec![
        (nt!("Charts"), charts()),
        (nt!("Trading"), tidy(trading)),
        (nt!("Strategies"), tidy(strategies)),
        (nt!("Research"), tidy(research)),
        (nt!("Markets"), tidy(markets)),
    ]
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    /// The main window's.
    current: u64,
    /// The ones in windows of their own.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::saving::each_that_reads"
    )]
    windows: Vec<window::SavedWindow>,
    #[serde(deserialize_with = "crate::saving::each_that_reads")]
    list: Vec<Desk>,
}

pub struct Desks {
    /// Main first.
    pub list: Vec<Desk>,
    pub current: usize,
    /// The other desks' workspaces, once shown in this run: their charts'
    /// state, unsaved changes and all.
    parked: HashMap<u64, Workspaces>,
    /// The one being made or changed.
    pub(crate) build: Option<Builder>,
    /// The builder has the window (it's taken out of `build` while it draws).
    pub(crate) building: bool,
    /// When this desk came up, for its fade.
    shown_at: f64,
    /// The seam being dragged: its split and the part before it.
    seam: Option<(tree::Path, usize)>,
    /// What the drawers hold while they slide shut.
    drawer: Open,
    /// The tabs as last drawn, for the builder to take pieces by.
    tabs: Vec<(Piece, Rect)>,
    /// Where the desk was last drawn.
    area: Rect,
    /// The panel shown over the whole desk for now (and its stack's tabs).
    max: Option<Piece>,
    /// The desk being renamed in the menu, and its name so far.
    renaming: Option<(u64, String)>,
    /// The window whose desk this is (`window.rs`); none is the main one.
    pub(crate) who: Option<u64>,
    /// The others, each with its desk.
    pub(crate) windows: Vec<window::DeskWindow>,
    /// The window last worked in.
    front: Option<u64>,
    /// How many were opened in this run.
    opened: u64,
    /// One was moved or resized, still to save.
    moved: Option<std::time::Instant>,
    asked: Vec<window::Ask>,
    /// The ones to bring back, until the app is up.
    to_open: Vec<window::SavedWindow>,
}

impl Desks {
    /// How far the shown desk has faded in.
    pub(crate) fn faded_in(&self, ctx: &egui::Context) -> f32 {
        motion::appear(ctx, self.shown_at, 0.0, 0.25)
    }

    /// A desk other than the main one has this layout.
    pub(crate) fn has_layout(&self, id: i64) -> bool {
        self.list.iter().any(|d| d.layouts.contains(&id))
    }

    pub fn load(store: &mut Store) -> Desks {
        let raw = store.value(KEY).filter(|j| !j.is_empty());
        let saved: Saved = match raw.as_deref().map(serde_json::from_str) {
            Some(Ok(s)) => s,
            Some(Err(_)) => {
                // From a newer Opentern, perhaps: kept, not written over.
                let _ = store.set_value("desks_unreadable", raw.as_deref().unwrap_or_default());
                Saved::default()
            }
            None => Saved::default(),
        };
        let mut list = saved.list;
        // Nothing but the main one may be without a tree, and one from a
        // file (an import) can hold anything.
        for d in &mut list {
            d.tree = d.tree.take().filter(|_| d.id != MAIN).and_then(Node::sound);
        }
        list.retain(|d| d.id == MAIN || d.tree.is_some());
        if list.iter().all(|d| d.id != MAIN) {
            list.insert(0, Desk::main());
        }
        let current = list.iter().position(|d| d.id == saved.current).unwrap_or(0);
        Desks {
            list,
            current,
            parked: HashMap::new(),
            build: None,
            building: false,
            shown_at: 0.0,
            seam: None,
            drawer: Open::default(),
            tabs: Vec::new(),
            area: Rect::NOTHING,
            max: None,
            renaming: None,
            who: None,
            windows: Vec::new(),
            front: None,
            opened: 0,
            moved: None,
            asked: Vec::new(),
            to_open: saved.windows,
        }
    }

    fn now(&self) -> &Desk {
        &self.list[self.current]
    }

    /// Where the shown desk's workspaces are saved.
    pub(crate) fn rows_key(&self) -> String {
        Desks::key_of(self.now().id)
    }

    fn key_of(id: u64) -> String {
        match id {
            MAIN => crate::workspaces::ROWS_KEY.to_string(),
            id => format!("{}:{id}", crate::workspaces::ROWS_KEY),
        }
    }
}

impl App {
    /// What's on the shown desk; none for the main one.
    pub(crate) fn desk_tree(&self) -> Option<&Node> {
        self.desks.now().tree.as_ref()
    }

    fn desk_shows(&self, p: Piece) -> bool {
        self.desk_tree().is_some_and(|n| n.in_front(p))
    }

    /// The widget is on screen: in the side panel, a drawer or on the desk.
    pub(crate) fn widget_shows(&self, x: Widget) -> bool {
        self.layout.widget == Some(x) || self.desk_shows(Piece::Widget(x))
    }

    pub(crate) fn tab_shows(&self, x: Tab) -> bool {
        self.layout.tab == Some(x) || self.desk_shows(Piece::Tab(x))
    }

    /// The market overview is on screen: over the charts, or on the desk.
    pub(crate) fn overview_shows(&self) -> bool {
        self.overview_open() || (self.settings.is_none() && self.desk_shows(Piece::Overview))
    }

    /// The pills belong to the charts: a desk without charts has none.
    pub(crate) fn desk_has_charts(&self) -> bool {
        self.desk_tree().is_none_or(|n| n.has(Piece::Charts))
    }

    pub(crate) fn save_desks(&mut self) {
        let saved = self.desks.to_save(&self.layout);
        if let Ok(j) = serde_json::to_string(&saved) {
            self.save_value(KEY, &j);
        }
    }

    // ---------------------------------------------------------- layouts

    /// The layouts saved on the shown desk.
    pub(crate) fn layouts_here(&self) -> Vec<opentern_core::LayoutInfo> {
        let here = self.desks.now();
        self.store
            .layouts()
            .iter()
            .filter(|l| {
                if here.id == MAIN {
                    !self.desks.has_layout(l.id)
                } else {
                    here.layouts.contains(&l.id)
                }
            })
            .cloned()
            .collect()
    }

    /// A layout just made belongs to the desk it was made on.
    pub(crate) fn layout_made(&mut self, id: i64) {
        let k = self.desks.current;
        if self.desks.list[k].id != MAIN {
            self.desks.list[k].layouts.push(id);
            self.save_desks();
        }
    }

    // -------------------------------------------------------- switching

    /// Nothing that belongs to the charts on screen stays open.
    fn close_menus(&mut self) {
        self.chart_ui.draw.cancel();
        self.study_menu = None;
        self.compare_menu = None;
        self.price_menu = None;
        self.alert_menu = None;
        self.chart_menu = None;
        self.scale_menu = None;
        self.interval_menu = None;
    }

    /// Puts the shown desk's charts away. False when something couldn't be
    /// saved: leaving would lose it.
    fn leave_desk(&mut self) -> bool {
        self.close_menus();
        self.layout.overview = false;
        self.settings = None;
        if !self.save_if_auto() || (self.layout_autosave && !self.save_other_workspaces()) {
            return false;
        }
        self.save_rows(true);
        if self.is_unsaved(crate::saving::Unsaved::Rows) {
            return false;
        }
        let k = self.desks.current;
        self.desks.list[k].open = Open {
            widget: self.layout.widget,
            tab: self.layout.tab,
        };
        let row = self.park_row();
        self.desks.parked.insert(self.desks.list[k].id, row);
        true
    }

    /// Makes desk `k` the shown one, panels first (its charts are next).
    fn arrive_at(&mut self, k: usize) {
        self.desks.current = k;
        self.desks.shown_at = self.egui_ctx.input(|i| i.time);
        self.desks.seam = None;
        self.desks.drawer = Open::default();
        self.desks.max = None;
        let open = self.desks.list[k].open;
        self.layout.widget = open.widget;
        self.layout.tab = open.tab;
        self.panel_rect = None;
        self.save_desks();
        self.egui_ctx.request_repaint();
    }

    /// Shows desk `k` here, or the window it's already in.
    pub(crate) fn switch_desk(&mut self, k: usize) {
        if k == self.desks.current || k >= self.desks.list.len() {
            return;
        }
        if self.desks.elsewhere(k) {
            return self.show_window_of(k);
        }
        if self.leave_desk() {
            self.bring_desk(k);
        }
    }

    /// The next desk no other window shows, or the one before.
    pub(crate) fn step_desk(&mut self, by: isize) {
        let (n, at) = (self.desks.list.len() as isize, self.desks.current as isize);
        let next = (1..n).map(|i| (at + by * i).rem_euclid(n) as usize);
        if let Some(k) = { next }.find(|k| !self.desks.elsewhere(*k)) {
            self.switch_desk(k);
        }
    }

    /// Shows desk `k` in place of nothing: its charts as they were left.
    fn bring_desk(&mut self, k: usize) {
        self.arrive_at(k);
        let id = self.desks.list[k].id;
        if let Some(row) = self.desks.parked.remove(&id) {
            self.show_row(row);
            return;
        }
        let rows = self
            .store
            .value(&self.desks.rows_key())
            .and_then(|j| serde_json::from_str(&j).ok());
        if !rows.is_some_and(|r| self.install_rows(r)) {
            let state = self.blank_state();
            self.show_row(Workspaces::untitled(state));
        }
    }

    /// A new desk with `tree` on it, shown. It starts with the charts that
    /// were on screen (still live: nothing reloads), as an Untitled layout.
    pub(crate) fn add_desk(&mut self, name: &str, tree: Node) {
        if !self.leave_desk() {
            return;
        }
        let id = self.desks.list.iter().map(|d| d.id).max().unwrap_or(MAIN) + 1;
        self.desks.list.push(Desk {
            id,
            name: name.to_string(),
            tree: Some(tree),
            ..Desk::main()
        });
        self.arrive_at(self.desks.list.len() - 1);
        self.keep_charts_as_untitled();
    }

    pub(crate) fn rename_desk(&mut self, k: usize, name: &str) {
        let name = name.trim();
        if name.is_empty() || self.desks.list[k].name == name {
            return;
        }
        self.desks.list[k].name = name.to_string();
        self.save_desks();
    }

    /// "Desk 2", or the first number that's free.
    fn next_desk_name(&self) -> String {
        let taken = |s: &str| self.desks.list.iter().any(|d| d.name == s);
        let mut n = self.desks.list.len() + 1;
        while taken(&trf!("Desk {n}")) {
            n += 1;
        }
        trf!("Desk {n}")
    }

    /// For screenshots: `desk:blank` (the builder with nothing on it),
    /// `desk:build` (a few pieces on it), `desk:hold` (one more in the
    /// hand; `desk:tab` one over the Editor, to join it), and `desk:watch`, `desk:agent`, `desk:code` or `desk:tabs`
    /// (a desk in use), `desk:window` (one in a window of its own).
    pub(crate) fn desk_still(&mut self, what: &str) {
        use tree::{Place, Side};
        const WATCH: Piece = Piece::Widget(Widget::Watchlist);
        const AGENT: Piece = Piece::Widget(Widget::Claude);
        const EDITOR: Piece = Piece::Tab(Tab::Editor);
        let made = |all: &[Piece]| {
            let mut n: Option<Node> = None;
            for p in all {
                n = Node::with_usual(n, *p);
            }
            n
        };
        let build = made(&[Piece::Charts, WATCH, EDITOR]);
        match what {
            "blank" => self.open_builder(None, None),
            "build" => self.open_builder(build, None),
            "hold" => {
                self.open_builder(build, None);
                if let Some(b) = self.desks.build.as_mut() {
                    b.hold_for_still(AGENT, [0.09, 0.42]);
                }
            }
            "tab" => {
                self.open_builder(build, None);
                if let Some(b) = self.desks.build.as_mut() {
                    b.hold_for_still(Piece::Tab(Tab::Screener), [0.42, 0.8]);
                }
            }
            "agent" => {
                let mut n = Node::one(AGENT);
                n.put(Piece::Charts, &Place::Beside(Vec::new(), Side::Right));
                n.put(EDITOR, &Place::Beside(vec![1], Side::Bottom));
                self.add_desk("Research", n);
            }
            "code" => {
                let mut n = Node::one(EDITOR);
                n.put(AGENT, &Place::Beside(Vec::new(), Side::Right));
                self.add_desk("Strategies", n);
            }
            "tabs" => {
                let all = [
                    Piece::Charts,
                    Piece::DrawBar,
                    WATCH,
                    Piece::Widget(Widget::News),
                    Piece::Widget(Widget::Alerts),
                    EDITOR,
                    Piece::Tab(Tab::Report),
                ];
                if let Some(n) = made(&all) {
                    self.add_desk("Trading", n);
                }
            }
            "window" | "snap" => {
                let mut n = Node::one(EDITOR);
                n.put(Piece::Charts, &Place::Beside(Vec::new(), Side::Right));
                n.put(WATCH, &Place::Beside(vec![1], Side::Right));
                self.add_desk("Strategies", n);
                self.open_desk_window(self.desks.current);
                if what == "snap" {
                    self.with_desk(0, |a| a.take_snapshot(crate::snapshot::Snap::Save));
                }
            }
            _ => {
                if let Some(n) = build {
                    self.add_desk("Watch", n);
                }
            }
        }
    }

    // ---------------------------------------------------------- drawing

    /// The whole window, on any desk but the main one.
    pub(crate) fn desk_shell(&mut self, ui: &mut Ui, t: &Theme) {
        self.workspace_panel(ui, t);
        let area = ui.available_rect_before_wrap();
        self.desks.area = area;
        self.desk_follow();
        egui::CentralPanel::no_frame()
            .frame(egui::Frame::new().fill(t.sidebar))
            .show(ui, |ui| {
                // Settings and the overview take the desk's place for now.
                if self.settings.is_some() || self.overview_open() {
                    let card = area.shrink(GAP);
                    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("desk-page").max_rect(card));
                    child.set_clip_rect(card);
                    if self.settings.is_some() {
                        self.settings_page(&mut child, t);
                    } else {
                        self.overview_page(&mut child, t);
                    }
                    desk_card(ui, t, card);
                    return;
                }
                let Some(tree) = self.desk_tree().cloned() else { return };
                ui.multiply_opacity(self.desks.faded_in(ui.ctx()).max(0.02));
                self.panel_rect = None;
                let away = self.desks.now().tools_away;
                let open = motion::toggle(ui.ctx(), Id::new("desk-tools"), !away, motion::STANDARD);
                self.desks.max = self.desks.max.filter(|p| tree.has(*p));
                if let Some(p) = self.desks.max {
                    // One panel over the whole desk, with its tabs (the
                    // charts keep their bars).
                    let (tiles, _) = tree.carry(&tree.stack_of(p)).lay_open(area, open);
                    self.desk_tiles(ui, t, &tiles);
                } else {
                    let (tiles, seams) = tree.lay_open(area, open);
                    self.desk_tiles(ui, t, &tiles);
                    self.desk_seams(ui, t, &seams);
                }
                self.desk_drawers(ui.ctx(), t, area);
            });
    }

    fn desk_tiles(&mut self, ui: &mut Ui, t: &Theme, tiles: &[tree::Tile]) {
        self.desks.tabs.clear();
        for tile in tiles {
            self.desk_tile(ui, t, &tile.what, tile.rect);
        }
        // The drawing tools fold towards the side away from the charts.
        let charts = tiles
            .iter()
            .find(|x| matches!(&x.what, Shown::Stack(v, _) if v.contains(&Piece::Charts)));
        for tile in tiles {
            if let Shown::Bar(Piece::DrawBar, upright) = tile.what {
                let c = charts.map_or(ui.max_rect(), |x| x.rect).center() - tile.rect.center();
                let first = if upright { c.x > 0.0 } else { c.y > 0.0 };
                self.desk_tools_fold(ui, t, upright, first, tile.rect);
            }
        }
        // Esc gives the desk back, when nothing else wants it.
        if self.desks.max.is_some()
            && self.layout.widget.is_none_or(|x| self.desk_shows(Piece::Widget(x)))
            && self.layout.tab.is_none_or(|x| self.desk_shows(Piece::Tab(x)))
            && self.esc_is_free(ui.ctx())
        {
            self.desks.max = None;
        }
    }

    /// Esc was pressed and nothing on screen has a use for it.
    fn esc_is_free(&self, ctx: &egui::Context) -> bool {
        ctx.input(|i| i.key_pressed(egui::Key::Escape))
            && !self.typing_last
            && !self.overlay_open()
            && !self.asks_to_leave()
            && !egui::Popup::is_any_open(ctx)
            && self.layout.tool == crate::chart::draw::Tool::Cross
    }

    /// The button that folds the drawing tools away, at their end, or the
    /// strip that brings them back.
    fn desk_tools_fold(&mut self, ui: &mut Ui, t: &Theme, upright: bool, first: bool, rect: Rect) {
        let away = self.desks.now().tools_away;
        let glyph = match (upright, first != away) {
            (true, true) => ph::CARET_DOUBLE_LEFT,
            (true, false) => ph::CARET_DOUBLE_RIGHT,
            (false, true) => ph::CARET_DOUBLE_UP,
            (false, false) => ph::CARET_DOUBLE_DOWN,
        };
        let tip = if away {
            tr("Show the drawing toolbar")
        } else {
            tr("Hide the drawing toolbar")
        };
        let at = if upright {
            pos2(rect.center().x, rect.bottom() - FOLD_ROOM / 2.0)
        } else {
            pos2(rect.right() - FOLD_ROOM / 2.0, rect.center().y)
        };
        let place = if away {
            rect
        } else {
            Rect::from_center_size(at, vec2(26.0, 26.0))
        };
        let resp = ui.interact(place, ui.id().with("desk-tools-fold"), Sense::click());
        let lit = motion::hover(&resp);
        let p = ui.painter();
        let wash = if away {
            Rect::from_center_size(at, if upright { vec2(12.0, 34.0) } else { vec2(34.0, 12.0) })
        } else {
            place
        };
        p.rect_filled(wash, CornerRadius::same(6), motion::with_alpha(t.hover_wash(), lit));
        let size = if away { 10.0 } else { 14.0 };
        w::paint_icon(p, at, glyph, size, motion::lerp_color(t.text3, t.text, lit));
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip);
        if resp.clicked() {
            let k = self.desks.current;
            self.desks.list[k].tools_away = !away;
            self.save_desks();
        }
    }

    /// Panels asked for elsewhere (`layout.tab`, `layout.widget`) that are
    /// on the desk come to the front of their stack.
    fn desk_follow(&mut self) {
        let k = self.desks.current;
        let Some(tree) = self.desks.list[k].tree.as_mut() else {
            return;
        };
        let asked = [self.layout.tab.map(Piece::Tab), self.layout.widget.map(Piece::Widget)];
        for p in asked.into_iter().flatten() {
            if !tree.in_front(p) {
                tree.bring(p);
            }
        }
        if let Some(x) = self.layout.tab {
            self.last_tab = x;
        }
    }

    /// Brings a stack's tab to the front, as a click on it does.
    fn pick_piece(&mut self, front: Piece, p: Piece) {
        // The one that goes behind isn't the open panel any more, or it
        // would come straight back (`desk_follow`).
        match front {
            Piece::Tab(x) if self.layout.tab == Some(x) => self.layout.tab = None,
            Piece::Widget(x) if self.layout.widget == Some(x) => self.layout.widget = None,
            _ => {}
        }
        match p {
            Piece::Tab(x) => self.layout.tab = Some(x),
            Piece::Widget(x) => self.layout.widget = Some(x),
            _ => {}
        }
        self.editor.home = p == Piece::Tab(Tab::Editor);
        let k = self.desks.current;
        if let Some(tree) = self.desks.list[k].tree.as_mut() {
            tree.bring(p);
        }
        self.save_desks();
    }

    /// One tile of a desk, at `rect`.
    fn desk_tile(&mut self, ui: &mut Ui, t: &Theme, what: &Shown, rect: Rect) {
        match what {
            Shown::Empty => {}
            Shown::Bar(p, upright) => self.desk_bar(ui, t, *p, *upright, rect),
            Shown::Stack(pieces, on) => {
                if rect.width() < 24.0 || rect.height() < 24.0 {
                    return;
                }
                ui.painter().rect_filled(rect, CornerRadius::ZERO, t.bg);
                let front = pieces[*on];
                let mut body = rect;
                if pieces.len() > 1 {
                    body.min.y += STACK_H;
                    self.desk_tabs(ui, t, pieces, front, rect.with_max_y(body.top()));
                }
                self.desk_piece(ui, t, front, body);
                if pieces.len() > 1 {
                    // Over the panel, level with a toolbar's lower edge.
                    let line = Stroke::new(1.0, t.border);
                    ui.painter().hline(rect.x_range(), body.top() + 0.5, line);
                } else if !self.desks.building {
                    self.desk_grip(ui, t, front, rect);
                }
                desk_card(ui, t, rect);
            }
        }
    }

    /// A stack's tabs: an icon each. A click shows one, a double-click
    /// gives it the whole desk, and dragging one moves it (the strip beside
    /// them moves the whole stack).
    fn desk_tabs(&mut self, ui: &mut Ui, t: &Theme, pieces: &[Piece], front: Piece, strip: Rect) {
        let all = ui.interact(strip, ui.id().with(("desk-strip", pieces[0])), Sense::click_and_drag());
        let mut picked = None;
        let mut grab = None;
        let mut whole = None;
        let place = egui::UiBuilder::new()
            .id_salt(("desk-tabs", pieces[0]))
            .max_rect(strip.shrink2(vec2(TAB_PAD, 0.0)));
        ui.scope_builder(place, |ui| {
            ui.set_clip_rect(strip.intersect(ui.clip_rect()));
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = TAB_GAP;
                let room = ui.available_width();
                w::tab_scroll(ui, "desk-tabs", front, room, |ui, reveal| {
                    for p in pieces {
                        let resp = self.desk_tab(ui, t, *p, *p == front);
                        self.desks.tabs.push((*p, resp.rect));
                        if *p == front && reveal {
                            resp.scroll_to_me(Some(Align::Center));
                        }
                        if resp.clicked() && *p != front {
                            picked = Some(*p);
                        }
                        if resp.double_clicked() {
                            whole = Some(*p);
                        }
                        if resp.drag_started() {
                            grab = Some((vec![*p], resp.rect));
                        }
                        self.panel_menu(t, &resp, *p);
                    }
                });
            });
        });
        if all.drag_started() {
            grab = Some((pieces.to_vec(), strip));
        }
        if all.double_clicked() {
            whole = Some(front);
        }
        if let Some(p) = picked {
            self.pick_piece(front, p);
        }
        if let Some(p) = whole {
            self.toggle_whole(p);
        }
        if let Some((pieces, from)) = grab {
            self.grab_panel(&pieces, from);
        }
    }

    fn desk_tab(&self, ui: &mut Ui, t: &Theme, p: Piece, on: bool) -> egui::Response {
        let (r, resp) = ui.allocate_exact_size(vec2(TAB, TAB), Sense::click_and_drag());
        let tip = tr(p.title());
        let agent = p == Piece::Widget(Widget::Claude);
        let resp = if agent {
            crate::claude::mark::rail_look(ui, t, resp, tip, on)
        } else {
            w::tool_button_look(ui, t, resp, p.icon(), tip, on)
        };
        // Something new in there, as on the rail.
        let dot = match p {
            _ if agent => self.claude.dot(t),
            Piece::Widget(Widget::Notifications) => (self.notes.unread > 0).then_some(t.accent),
            _ => None,
        };
        if let Some(c) = dot {
            ui.painter().circle_filled(r.right_top() + vec2(-6.0, 6.0), 3.0, c);
        }
        match p {
            Piece::Tab(x) => cursor::mark(ui, Spot::PanelTab(x), r),
            Piece::Widget(x) => cursor::mark(ui, Spot::Rail(x), r),
            _ => {}
        }
        resp
    }

    /// A panel on its own has no tabs to take it by: a small handle shows
    /// at its top edge when the pointer comes near.
    fn desk_grip(&mut self, ui: &mut Ui, t: &Theme, p: Piece, rect: Rect) {
        let near = Rect::from_center_size(pos2(rect.center().x, rect.top() + 14.0), vec2(180.0, 36.0));
        let at = ui.ctx().pointer_hover_pos().filter(|p| near.contains(*p));
        let over = at.is_some_and(|p| ui.ctx().layer_id_at(p).is_none_or(|l| l == ui.layer_id()));
        let grab = Rect::from_min_size(pos2(rect.center().x - 34.0, rect.top()), vec2(68.0, 11.0));
        let id = ui.id().with(("desk-grip", p));
        let resp = ui.interact(grab, id, Sense::click_and_drag());
        let k = motion::toggle(ui.ctx(), id.with("near"), over, motion::STANDARD);
        let lit = motion::hover(&resp);
        if k > 0.0 {
            let pill = Rect::from_center_size(grab.center(), vec2(34.0 + 8.0 * lit, 4.0));
            let ink = motion::lerp_color(t.text3, t.accent, lit);
            ui.painter().rect_filled(
                pill,
                CornerRadius::same(2),
                motion::with_alpha(ink, k * (0.6 + 0.4 * lit)),
            );
        }
        let resp = resp.on_hover_cursor(egui::CursorIcon::Grab);
        self.panel_menu(t, &resp, p);
        if resp.double_clicked() {
            self.toggle_whole(p);
        }
        if resp.drag_started() {
            self.grab_panel(&[p], rect);
        }
    }

    /// A panel over the whole desk, or back in its place.
    fn toggle_whole(&mut self, p: Piece) {
        self.desks.max = match self.desks.max {
            Some(_) => None,
            None => Some(p),
        };
    }

    /// The right-click menu on a panel's tab or handle.
    fn panel_menu(&mut self, t: &Theme, resp: &egui::Response, p: Piece) {
        egui::Popup::context_menu(resp).show(|ui| {
            ui.set_width(200.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            let whole = self.desks.max.is_some();
            let (icon, label) = if whole {
                (ph::CORNERS_IN, tr("Restore panel"))
            } else {
                (ph::CORNERS_OUT, tr("Maximize panel"))
            };
            if w::menu_item(ui, t, Some(icon), label, "", false).clicked() {
                self.toggle_whole(p);
                ui.close();
            }
            // The last one stays: a desk isn't empty.
            let rest = self.desk_tree().and_then(|n| n.dropped(p)).filter(Node::has_panel);
            if w::menu_row(ui, t, Some(ph::X), tr("Take off this desk"), "", false, rest.is_some()).clicked() {
                self.take_off(p);
                ui.close();
            }
        });
    }

    fn take_off(&mut self, p: Piece) {
        let k = self.desks.current;
        let left = self.desks.list[k].tree.as_ref().and_then(|n| n.dropped(p));
        let Some(tree) = left.filter(Node::has_panel) else {
            return;
        };
        self.desks.list[k].tree = Some(tree);
        // Or it would open again, over the desk.
        match p {
            Piece::Tab(x) if self.layout.tab == Some(x) => self.layout.tab = None,
            Piece::Widget(x) if self.layout.widget == Some(x) => self.layout.widget = None,
            _ => {}
        }
        self.save_desks();
    }

    fn desk_bar(&mut self, ui: &mut Ui, t: &Theme, p: Piece, upright: bool, rect: Rect) {
        let mut inner = if upright {
            rect.shrink2(vec2(0.0, 6.0))
        } else {
            rect.shrink2(vec2(8.0, 0.0))
        };
        let mut shown = 1.0;
        if p == Piece::DrawBar {
            // Full size under the edge it slides behind, and room at its
            // end for the button that folds it.
            let full = p.thickness(upright, 1.0);
            let wide = if upright { rect.width() } else { rect.height() };
            shown = ((wide - FOLDED) / (full - FOLDED)).clamp(0.0, 1.0);
            if shown < 0.01 {
                return;
            }
            if upright {
                inner = Rect::from_center_size(inner.center(), vec2(full, inner.height()));
                inner.max.y -= FOLD_ROOM - 6.0;
            } else {
                inner = Rect::from_center_size(inner.center(), vec2(inner.width(), full));
                inner.max.x -= FOLD_ROOM - 8.0;
            }
        }
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("desk", p)).max_rect(inner));
        child.set_clip_rect(rect.intersect(inner.expand(2.0)).intersect(ui.clip_rect()));
        child.multiply_opacity(shown);
        match p {
            Piece::ChartBar => self.top_bar(&mut child, t),
            Piece::RangeBar => self.range_bar(&mut child, t),
            _ => self.drawing_toolbar(&mut child, t, !upright),
        }
    }

    /// A panel's contents in `body`.
    fn desk_piece(&mut self, ui: &mut Ui, t: &Theme, p: Piece, body: Rect) {
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("desk", p)).max_rect(body));
        child.set_clip_rect(body.intersect(ui.clip_rect()));
        let ui = &mut child;
        match p {
            Piece::Charts => self.chart_grid(ui, t),
            Piece::Overview => self.overview_page(ui, t),
            Piece::Widget(x) => self.widget_body(ui, t, x),
            Piece::Tab(x) => self.tab_body(ui, t, x, body),
            bar => self.desk_bar(ui, t, bar, false, body),
        }
    }

    /// The gaps between panels, dragged to share the room differently.
    fn desk_seams(&mut self, ui: &mut Ui, t: &Theme, seams: &[Seam]) {
        let k = self.desks.current;
        // (Gone if a drag on a panel has just begun: the builder has it.)
        let Some(mut tree) = self.desks.list[k].tree.take() else {
            return;
        };
        if drag_seams(ui, t, &mut tree, seams, &mut self.desks.seam) == Drag::Done {
            self.desks.list[k].tree = Some(tree);
            self.save_desks();
        } else {
            self.desks.list[k].tree = Some(tree);
        }
    }

    /// Panels that were asked for but aren't on the desk, over it: a widget
    /// from the right, a tab from the bottom.
    fn desk_drawers(&mut self, ctx: &egui::Context, t: &Theme, area: Rect) {
        let Some(tree) = self.desk_tree() else { return };
        let widget = self.layout.widget.filter(|x| !tree.has(Piece::Widget(*x)));
        let tab = self.layout.tab.filter(|x| !tree.has(Piece::Tab(*x)));
        // Esc puts them away, when nothing else wants it.
        let esc = self.esc_is_free(ctx);
        if esc && widget.is_some() {
            self.layout.widget = None;
        } else if esc && tab.is_some() {
            self.layout.tab = None;
        }
        let k = motion::toggle(ctx, Id::new("desk-drawer-tab"), tab.is_some(), motion::STANDARD);
        self.desks.drawer.tab = tab.or(self.desks.drawer.tab);
        if k > 0.001
            && let Some(x) = self.desks.drawer.tab
        {
            let most = area.height() * 0.9;
            let h = (self.layout.panel_h + DRAWER_H).min(most);
            let r = Rect::from_min_max(pos2(area.left(), area.bottom() - h), area.max).shrink(GAP);
            let r = r.translate(vec2(0.0, (1.0 - k) * 40.0));
            let d = self.desk_drawer(ctx, t, Piece::Tab(x), r, k);
            if d != 0.0 {
                self.layout.panel_h = (h - DRAWER_H - d).clamp(140.0, (most - DRAWER_H).max(140.0));
            }
        }
        let k = motion::toggle(ctx, Id::new("desk-drawer-side"), widget.is_some(), motion::STANDARD);
        self.desks.drawer.widget = widget.or(self.desks.drawer.widget);
        if k > 0.001
            && let Some(x) = self.desks.drawer.widget
        {
            let most = area.width() * 0.8;
            let wide = self.layout.widget_w.min(most);
            let r = Rect::from_min_max(pos2(area.right() - wide, area.top()), area.max).shrink(GAP);
            let r = r.translate(vec2((1.0 - k) * 40.0, 0.0));
            let d = self.desk_drawer(ctx, t, Piece::Widget(x), r, k);
            if d != 0.0 {
                self.layout.widget_w = (wide - d).clamp(SIDE_MIN, SIDE_MAX.min(most).max(SIDE_MIN));
            }
        }
    }

    /// Returns how far its inner edge was dragged this frame.
    fn desk_drawer(&mut self, ctx: &egui::Context, t: &Theme, p: Piece, r: Rect, k: f32) -> f32 {
        let side = matches!(p, Piece::Widget(_));
        let mut shut = false;
        let mut keep = false;
        let mut pulled = 0.0;
        egui::Area::new(drawer_id(side))
            .order(egui::Order::Middle)
            .constrain(false)
            .fixed_pos(r.min)
            .show(ctx, |ui| {
                ui.set_opacity(k);
                // Takes the clicks that would reach the desk behind.
                ui.allocate_rect(r, Sense::click_and_drag());
                let shade = egui::Shadow {
                    offset: [0, 10],
                    blur: 34,
                    spread: 0,
                    color: t.shadow(),
                };
                let round = CornerRadius::same(CARD_R as u8);
                ui.painter().add(shade.as_shape(r, round));
                ui.painter().rect_filled(r, round, t.bg);
                let strip = r.with_max_y(r.top() + DRAWER_H);
                ui.scope_builder(egui::UiBuilder::new().max_rect(strip.shrink2(vec2(8.0, 0.0))), |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        shut = w::tool_button(ui, t, ph::X, tr("Close"), false, 26.0).clicked();
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            keep =
                                small_button(ui, t, &format!("{}  {}", ph::PLUS, tr("Add to desk")), false).clicked();
                        });
                    });
                });
                ui.painter()
                    .hline(r.x_range(), strip.bottom() - 0.5, Stroke::new(1.0, t.border));
                self.desk_piece(ui, t, p, r.with_min_y(strip.bottom()).shrink2(vec2(1.0, 1.0)));
                round_edge(ui, t, r);
                // Its inner edge sizes it.
                let edge = if side {
                    r.with_max_x(r.left() + 6.0)
                } else {
                    r.with_max_y(r.top() + 6.0)
                };
                pulled = w::quiet_handle(ui, t, edge, "desk-drawer-edge", side);
            });
        if keep {
            let k = self.desks.current;
            self.desks.list[k].tree = Node::with_usual(self.desks.list[k].tree.take(), p);
            self.save_desks();
        }
        if shut {
            if side {
                self.layout.widget = None;
            } else {
                self.layout.tab = None;
            }
        }
        pulled
    }

    /// The click landed in the drawer with the bottom panels (the Editor's,
    /// say), which isn't in the window's own layer.
    pub(crate) fn in_tab_drawer(&self, layer: egui::LayerId) -> bool {
        self.desk_tree().is_some() && layer.id == drawer_id(false)
    }

    // ------------------------------------------------- the title row's

    /// The shown desk's name with a little map of it, before the pills:
    /// opens the desks. Returns where it is.
    pub(crate) fn desk_button(&mut self, ui: &mut Ui, t: &Theme) -> Rect {
        let desk = self.desks.now();
        let name = desk.title();
        let tree = desk.tree.clone().unwrap_or_else(Node::classic);
        let font = theme::semibold(12.5);
        let galley = ui.painter().layout_no_wrap(name, font, t.text);
        let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 59.0, 26.0), Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let lit = motion::hover(&resp);
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), lit));
        let map = Rect::from_min_size(pos2(r.left() + 7.0, r.center().y - 7.0), vec2(20.0, 14.0));
        mini_glyph(p, t, map, &tree, motion::lerp_color(t.text2, t.text, lit));
        let at = pos2(map.right() + 8.0, r.center().y - galley.size().y / 2.0);
        let end = at.x + galley.size().x;
        p.galley(at, galley, t.text);
        w::paint_icon(p, pos2(end + 11.0, r.center().y), ph::CARET_DOWN, 10.0, t.text3);
        self.still_open(ui, &resp, "desks");
        let open = egui::Popup::menu(&resp)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| self.desk_menu(ui, t));
        if open.is_none() {
            // A click outside keeps the name typed, like Enter.
            if let Some((id, name)) = self.desks.renaming.take()
                && let Some(k) = self.desks.list.iter().position(|d| d.id == id)
                && !ui.input(|i| i.key_pressed(egui::Key::Escape))
            {
                self.rename_desk(k, &name);
            }
        }
        r
    }

    /// The desks as small maps of themselves, two across, and a new one.
    fn desk_menu(&mut self, ui: &mut Ui, t: &Theme) {
        const CARD: egui::Vec2 = vec2(172.0, 128.0);
        const BETWEEN: f32 = 8.0;
        enum Do {
            Show(usize),
            Change(usize),
            Copy(usize),
            Delete(usize),
            Window(usize),
            New,
        }
        let mut act = None;
        let n = self.desks.list.len();
        let armed_id = Id::new("desk-delete-armed");
        let armed: Option<u64> = ui.data(|d| d.get_temp(armed_id)).flatten();
        ui.spacing_mut().item_spacing = vec2(BETWEEN, BETWEEN);
        ui.set_width(2.0 * CARD.x + BETWEEN);
        for row in 0..n / 2 + 1 {
            ui.horizontal(|ui| {
                for k in [row * 2, row * 2 + 1] {
                    if k > n {
                        continue;
                    }
                    let (r, resp) = ui.allocate_exact_size(CARD, Sense::click());
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    let over = ui.rect_contains_pointer(r);
                    let lit = motion::toggle(ui.ctx(), resp.id.with("lit"), over, motion::MICRO);
                    let map = Rect::from_min_size(r.min, vec2(CARD.x, CARD.y - 28.0));
                    let label = pos2(r.left() + 4.0, r.bottom() - 13.0);
                    let p = ui.painter().clone();
                    if k == n {
                        let c = motion::lerp_color(t.text3, t.accent, lit);
                        let round = CornerRadius::same(9);
                        p.rect_filled(map, round, motion::with_alpha(t.accent_soft(), lit * 0.6));
                        dashed(&p, map.shrink(0.5), 9.0, Stroke::new(1.2, motion::with_alpha(c, 0.7)));
                        w::paint_icon(&p, map.center(), ph::PLUS, 20.0, c);
                        p.text(
                            label,
                            Align2::LEFT_CENTER,
                            tr("New desk"),
                            theme::medium(12.5),
                            motion::lerp_color(t.text2, t.text, lit),
                        );
                        if resp.clicked() {
                            act = Some(Do::New);
                        }
                        continue;
                    }
                    let desk = &self.desks.list[k];
                    let on = k == self.desks.current;
                    // On screen in another window: a click goes there.
                    let away = self.desks.elsewhere(k);
                    let may_open = self.desks.may_have_window(k);
                    let tree = desk.tree.clone().unwrap_or_else(Node::classic);
                    mini_map(&p, t, map, &tree, lit);
                    let edge = if on {
                        Stroke::new(1.6, t.accent)
                    } else {
                        Stroke::new(1.0, motion::lerp_color(t.border, t.text3, lit * 0.6))
                    };
                    p.rect_stroke(map, CornerRadius::same(9), edge, StrokeKind::Inside);
                    let title = desk.title();
                    let (id, mine) = (desk.id, desk.id != MAIN);
                    let font = if on { theme::semibold(12.5) } else { theme::medium(12.5) };
                    let mut pressed = false;
                    // Its name, or the field to change it in.
                    let row = Rect::from_min_max(pos2(r.left() + 4.0, map.bottom() + 2.0), r.max);
                    if self.desks.renaming.as_ref().is_some_and(|(x, _)| *x == id) {
                        pressed = true;
                        if let Some(name) = self.desk_name_field(ui, t, row) {
                            self.rename_desk(k, &name);
                        }
                    } else {
                        let ink = if on {
                            t.text
                        } else {
                            motion::lerp_color(t.text2, t.text, lit)
                        };
                        let name = p.text(label, Align2::LEFT_CENTER, shorten(&title, 20), font, ink);
                        if away {
                            let at = pos2(name.right() + 11.0, label.y);
                            w::paint_icon(&p, at, ph::ARROW_SQUARE_OUT, 12.0, t.text3);
                        }
                        if over {
                            let b = Rect::from_center_size(pos2(r.right() - 11.0, label.y), vec2(22.0, 22.0));
                            let br = ui.interact(b, resp.id.with("rename"), Sense::click());
                            let h = motion::hover(&br);
                            p.rect_filled(b, CornerRadius::same(6), motion::with_alpha(t.hover_wash(), h));
                            let ink = motion::lerp_color(t.text3, t.text, h);
                            w::paint_icon(&p, b.center(), ph::PENCIL_SIMPLE, 13.0, ink);
                            if br.on_hover_text(tr("Rename")).clicked() {
                                self.desks.renaming = Some((id, title));
                                pressed = true;
                            }
                        }
                    }
                    // Its buttons, in the map's corner while it's pointed at.
                    if over {
                        let sure = armed == Some(id);
                        let trash = if sure {
                            tr("Click again to delete")
                        } else {
                            tr("Delete")
                        };
                        let all = [
                            (ph::TRASH, trash, mine, 0),
                            (ph::COPY, tr("Duplicate"), true, 1),
                            (ph::SQUARES_FOUR, tr("Rearrange"), mine && !away, 2),
                            (ph::ARROW_SQUARE_OUT, tr("Open in new window"), may_open, 3),
                        ];
                        let mut x = map.right() - 6.0;
                        for (icon, tip, there, what) in all {
                            if !there {
                                continue;
                            }
                            let b = Rect::from_min_size(pos2(x - 24.0, map.top() + 6.0), vec2(24.0, 24.0));
                            x -= 27.0;
                            let br = ui.interact(b, resp.id.with(icon), Sense::click()).on_hover_text(tip);
                            let h = motion::hover(&br);
                            let red = what == 0 && (sure || h > 0.0);
                            p.rect_filled(b, CornerRadius::same(6), motion::with_alpha(t.popup(), 0.94));
                            p.rect_filled(b, CornerRadius::same(6), motion::with_alpha(t.hover_wash(), h));
                            let ink = if red {
                                t.neg
                            } else {
                                motion::lerp_color(t.text2, t.text, h)
                            };
                            w::paint_icon(&p, b.center(), icon, 14.0, ink);
                            if br.clicked() {
                                pressed = true;
                                match what {
                                    0 if sure => act = Some(Do::Delete(k)),
                                    0 => {
                                        ui.data_mut(|d| d.insert_temp(armed_id, Some(id)));
                                    }
                                    1 => act = Some(Do::Copy(k)),
                                    3 => act = Some(Do::Window(k)),
                                    _ => act = Some(Do::Change(k)),
                                }
                            }
                        }
                    } else if armed == Some(id) {
                        ui.data_mut(|d| d.insert_temp(armed_id, None::<u64>));
                    }
                    if resp.clicked() && !pressed {
                        act = Some(Do::Show(k));
                    }
                }
            });
        }
        match act {
            None => return,
            Some(Do::Show(k)) => self.switch_desk(k),
            Some(Do::New) => self.open_builder(None, None),
            Some(Do::Copy(k)) => {
                let tree = self.desks.list[k].tree.clone().unwrap_or_else(Node::classic);
                self.open_builder(Some(tree), None);
            }
            Some(Do::Change(k)) => {
                self.switch_desk(k);
                if self.desks.current == k {
                    self.open_builder(self.desks.list[k].tree.clone(), Some(k));
                }
            }
            // The menu stays: it shows the desk is gone.
            Some(Do::Delete(k)) => return self.delete_desk(k),
            Some(Do::Window(k)) => self.open_desk_window(k),
        }
        ui.close();
    }

    /// The field a desk is renamed in, in its name's place: the name once
    /// Enter or a click elsewhere keeps it (Esc doesn't).
    fn desk_name_field(&mut self, ui: &mut Ui, t: &Theme, row: Rect) -> Option<String> {
        let (_, text) = self.desks.renaming.as_mut()?;
        let round = CornerRadius::same(6);
        let r = row.expand2(vec2(3.0, 0.0));
        ui.painter().rect_filled(r, round, t.field());
        ui.painter()
            .rect_stroke(r, round, Stroke::new(1.0, t.accent), StrokeKind::Inside);
        let id = Id::new("desk-rename");
        let resp = ui.put(
            row.shrink2(vec2(4.0, 3.0)),
            egui::TextEdit::singleline(text)
                .id(id)
                .font(theme::medium(12.5))
                .frame(egui::Frame::NONE)
                .margin(vec2(0.0, 0.0))
                .char_limit(40)
                .vertical_align(Align::Center),
        );
        if !resp.has_focus() && !resp.lost_focus() {
            resp.request_focus();
            let all = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(text.chars().count()),
            );
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), id);
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.desks.renaming = None;
            return None;
        }
        let done = resp.lost_focus().then(|| text.clone());
        if done.is_some() {
            self.desks.renaming = None;
        }
        done
    }

    /// In the title row on a desk of one's own: every panel that isn't in
    /// front, and the update button (the main desk has both in its rail).
    pub(crate) fn desk_side_buttons(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(tree) = self.desk_tree().cloned() else { return };
        let resp = w::bar_square(ui, t, ph::DOTS_NINE, tr("Panels"), false);
        egui::Popup::menu(&resp).show(|ui| {
            ui.set_width(220.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            let mut list: Vec<Piece> = Piece::ALL.into_iter().filter(|p| !p.is_bar()).collect();
            list.push(Piece::Widget(Widget::Notifications));
            for p in list {
                if p == Piece::Charts || tree.in_front(p) {
                    continue;
                }
                if w::menu_item(ui, t, Some(p.icon()), tr(p.title()), "", false).clicked() {
                    match p {
                        Piece::Tab(x) => self.layout.tab = Some(x),
                        Piece::Widget(x) => self.layout.widget = Some(x),
                        _ => self.set_overview(true),
                    }
                    self.settings = None;
                    ui.close();
                }
            }
        });
        if self.updater.prompt() {
            self.update_button(ui, t);
        }
    }
}

fn drawer_id(side: bool) -> Id {
    Id::new(("desk-drawer", side))
}

/// Shortens `s` to `max` characters with an ellipsis.
fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Rounds a panel's corners against the frame and edges it.
fn desk_card(ui: &Ui, t: &Theme, r: Rect) {
    round_corners(ui.painter(), r, CARD_R, t.sidebar);
    round_edge(ui, t, r);
}

fn round_edge(ui: &Ui, t: &Theme, r: Rect) {
    ui.painter().rect_stroke(
        r,
        CornerRadius::same(CARD_R as u8),
        Stroke::new(1.0, motion::with_alpha(t.border, 0.9)),
        StrokeKind::Inside,
    );
}

#[derive(PartialEq)]
enum Drag {
    None,
    Moving,
    Done,
}

/// Lets the seams be dragged; `held` is the one that is.
fn drag_seams(ui: &mut Ui, t: &Theme, tree: &mut Node, seams: &[Seam], held: &mut Option<(tree::Path, usize)>) -> Drag {
    let mut state = Drag::None;
    for s in seams {
        let key = (s.path.clone(), s.at);
        let grab = s.rect.expand(1.5);
        let resp = ui.interact(grab, ui.id().with(("desk-seam", &key)), Sense::click_and_drag());
        if resp.drag_started() {
            *held = Some(key.clone());
        }
        let mine = held.as_ref() == Some(&key);
        if resp.hovered() || mine {
            ui.ctx().set_cursor_icon(if s.across {
                egui::CursorIcon::ResizeHorizontal
            } else {
                egui::CursorIcon::ResizeVertical
            });
        }
        let mut caught = false;
        if mine
            && resp.dragged()
            && let Some(p) = resp.interact_pointer_pos()
        {
            // Alt moves it freely, past the halves and thirds.
            let free = ui.input(|i| i.modifiers.alt);
            caught = tree.slide(s, if s.across { p.x } else { p.y }, free);
            state = Drag::Moving;
            ui.ctx().request_repaint();
        }
        if resp.double_clicked() {
            tree.slide(s, (s.span.0 + s.span.1) / 2.0, false);
            state = Drag::Done;
        }
        if mine && !ui.input(|i| i.pointer.any_down()) {
            *held = None;
            state = Drag::Done;
        }
        let k = motion::toggle(ui.ctx(), resp.id.with("lit"), resp.hovered() || mine, motion::MICRO);
        if k > 0.0 {
            let c = s.rect.center();
            // A short bar at rest, the whole seam once it's on a half or third.
            let reach = if caught { 1.0 } else { 0.16 + 0.1 * k };
            let line = Stroke::new(3.0, motion::with_alpha(t.accent, 0.85 * k));
            if s.across {
                let h = s.rect.height() * reach / 2.0;
                ui.painter().vline(c.x, c.y - h..=c.y + h, line);
            } else {
                let w = s.rect.width() * reach / 2.0;
                ui.painter().hline(c.x - w..=c.x + w, c.y, line);
            }
        }
    }
    state
}

/// A desk's tiles at a scale: laid out at a window's size, then shrunk, so
/// the bars keep their thinness.
fn scaled(tree: &Node, r: Rect) -> Vec<(Rect, Shown)> {
    let k = 1280.0 / r.width().max(1.0);
    let big = Rect::from_min_size(egui::Pos2::ZERO, r.size() * k);
    let (tiles, _) = tree.lay(big);
    tiles
        .into_iter()
        .map(|x| {
            let s = Rect::from_min_max(r.min + x.rect.min.to_vec2() / k, r.min + x.rect.max.to_vec2() / k);
            (s, x.what)
        })
        .collect()
}

/// A small picture of a desk: its panels with their icons, a line of
/// prices where the charts are.
fn mini_map(p: &egui::Painter, t: &Theme, r: Rect, tree: &Node, lit: f32) {
    p.rect_filled(r, CornerRadius::same(9), t.sidebar);
    for (s, what) in scaled(tree, r.shrink(5.0)) {
        match what {
            Shown::Empty => {}
            Shown::Bar(..) => {
                let c = motion::with_alpha(t.text3, 0.45);
                let s = s.shrink2(if s.width() > s.height() {
                    vec2(2.0, s.height() * 0.32)
                } else {
                    vec2(s.width() * 0.32, 2.0)
                });
                p.rect_filled(s, CornerRadius::same(2), c);
            }
            Shown::Stack(v, on) => {
                let s = s.shrink(0.8);
                let fill = motion::lerp_color(t.card, t.elevated, 0.35 + lit * 0.4);
                p.rect_filled(s, CornerRadius::same(4), fill);
                if v[on] == Piece::Charts && s.width() > 30.0 && s.height() > 18.0 {
                    price_line(p, t, s.shrink2(vec2(4.0, s.height() * 0.24)));
                } else if s.width() > 13.0 && s.height() > 13.0 {
                    w::paint_icon(p, s.center(), v[on].icon(), 12.0, t.text3);
                }
            }
        }
    }
}

/// The same as an icon: outlines only.
fn mini_glyph(p: &egui::Painter, t: &Theme, r: Rect, tree: &Node, ink: egui::Color32) {
    for (s, what) in scaled(tree, r) {
        if let Shown::Stack(v, on) = what {
            let s = s.shrink(0.6);
            if v[on] == Piece::Charts {
                p.rect_filled(s, CornerRadius::same(2), t.accent);
            } else {
                p.rect_filled(s, CornerRadius::same(2), motion::with_alpha(ink, 0.55));
            }
        }
    }
}

/// A made-up rise in the accent colour, standing for a chart.
fn price_line(p: &egui::Painter, t: &Theme, r: Rect) {
    const Y: [f32; 12] = [0.8, 0.66, 0.74, 0.5, 0.58, 0.7, 0.44, 0.5, 0.26, 0.36, 0.14, 0.2];
    let at = |k: usize| {
        pos2(
            r.left() + r.width() * k as f32 / (Y.len() - 1) as f32,
            r.top() + r.height() * Y[k],
        )
    };
    let pts: Vec<_> = (0..Y.len()).map(at).collect();
    p.add(egui::Shape::line(pts, Stroke::new(1.4, t.accent)));
}

/// A dashed rounded outline.
fn dashed(p: &egui::Painter, r: Rect, rad: f32, stroke: Stroke) {
    use std::f32::consts::FRAC_PI_2;
    let mut pts = Vec::new();
    let corners = [
        (pos2(r.right() - rad, r.top() + rad), 3.0),
        (pos2(r.right() - rad, r.bottom() - rad), 0.0),
        (pos2(r.left() + rad, r.bottom() - rad), 1.0),
        (pos2(r.left() + rad, r.top() + rad), 2.0),
    ];
    for (c, q) in corners {
        for k in 0..=6 {
            let a = (q + k as f32 / 6.0) * FRAC_PI_2;
            pts.push(c + vec2(a.cos(), a.sin()) * rad);
        }
    }
    pts.push(pts[0]);
    p.extend(egui::Shape::dashed_line(&pts, stroke, 5.0, 4.0));
}

#[cfg(test)]
mod tests;
