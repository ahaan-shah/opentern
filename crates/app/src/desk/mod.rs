//! Desks: the outermost level. A desk is a whole interface, made of the
//! pieces someone put on it (`tree.rs`) with their own row of workspaces,
//! and so their own layouts. The first one, TernDesk, has everything and is
//! always there: the charts and two docks, one with every widget, one with
//! every tab (`dock.rs`). The rest are made in the builder (`build.rs`).
//! Only those on screen are live: the main window's, and those with a window
//! of their own (`window.rs`).
//!
//! What asks for a panel that isn't on the desk (a shortcut, the agent, an
//! alert) still gets it: it opens as a drawer over the desk.

mod agent;
mod build;
mod dock;
mod glance;
mod kept;
mod pen;
pub(crate) use pen::Pen;
mod reach;
mod sight;
mod tree;
mod wall;
mod window;

pub(crate) use agent::{Settles, Visit};
pub(crate) use build::Builder;
pub(crate) use dock::fold_button;
pub(crate) use kept::{kind, rows_kinds};
pub(crate) use reach::ChartAt;
pub(crate) use sight::{NOT_DONE, Place, acts_here, not_there, said_there};
pub use tree::{Node, Piece};
pub(crate) use tree::{STACK_H, Side, TOP_GAP};
pub(crate) use window::{charts, charts_mut};

use crate::app::App;
use crate::claude::cursor::{self, Spot};
use crate::i18n::{nt, tr, trf};
use crate::icons::ph;
use crate::motion;
use crate::shell::{CARD_R, GAP, SIDE_MAX, SIDE_MIN, Tab, Widget, round_corners, small_button};
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets as w;
use crate::workspaces::Workspaces;
use dock::{CORNER, Drawn};
use egui::{Align, Align2, CornerRadius, Id, Layout, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use opentern_core::Store;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tree::{Seam, Shown, TAB, TAB_GAP, TAB_PAD};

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
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Open {
    pub(crate) widget: Option<Widget>,
    pub(crate) tab: Option<Tab>,
    /// The chart, over a desk that has none (`glance.rs`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) chart: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Desk {
    pub id: u64,
    /// Empty for Main until it's renamed.
    #[serde(default)]
    pub name: String,
    /// What's on it; none is the main desk, which has everything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<Node>,
    /// The main desk's own arrangement, once its docks were moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plan: Option<Node>,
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
            plan: None,
            layouts: Vec::new(),
            open: Open::default(),
            tools_away: false,
        }
    }

    /// What its small pictures show: its panels where they are.
    fn picture(&self) -> Node {
        let own = self.tree.as_ref().or(self.plan.as_ref());
        own.cloned().unwrap_or_else(Node::classic)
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
    let tidy = |n: Node| n.tidy(false).unwrap_or(Node::Empty).gathered();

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
    pub(crate) area: Rect,
    /// The panel shown over the whole desk for now (and its stack's tabs).
    pub(crate) max: Option<Piece>,
    /// What the main desk's docks showed before one of them (or the charts)
    /// got all of it.
    pub(crate) before: Open,
    /// The arrangement as last drawn, whole.
    view: Node,
    /// The main desk is drawn: its docks, not a desk of one's own.
    pub(crate) docked: bool,
    /// What was asked for last frame (`desk_follow`).
    asked_for: Open,
    /// The widget the main desk's side panel opens with.
    pub(crate) last_widget: Widget,
    glide: dock::Glide,
    /// How much wider and taller the panel being drawn will be once its tile
    /// stops moving (none at rest): text wraps for that once, not anew every
    /// frame.
    pub(crate) settled: Option<egui::Vec2>,
    /// For a screenshot: a panel that folds (or opens) after some frames,
    /// and stops on its way.
    still_fold: Option<(Piece, bool, u32)>,
    /// The hidden drawing tools' button.
    pub(crate) pen: Pen,
    /// The panel's icon just clicked, till a second click can't come.
    clicked: Option<dock::Clicked>,
    /// The room a panel's first row leaves at its right for the button that
    /// folds it.
    pub(crate) corner: f32,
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
    /// The agent took the user somewhere for a job (`agent.rs`).
    pub(crate) visit: Option<Visit>,
    /// Some saved ones couldn't be read (they're kept aside, `kept.rs`).
    pub(crate) unreadable: bool,
    /// The chart is over the desk, which has none (`glance.rs`).
    pub(crate) glance: bool,
    /// The charts are being drawn beneath the desk, for a picture of them.
    pub(crate) beneath: bool,
    /// Scripts for charts on other desks, by the chart's key (`reach.rs`).
    to_run: Vec<(u64, String)>,
}

/// Why a layout is still there.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum NotDeleted {
    /// A workspace of that desk has it open.
    OpenOn(String),
    /// It couldn't be written (they've been told).
    Failed,
}

impl Desks {
    /// How far the shown desk has faded in.
    pub(crate) fn faded_in(&self, ctx: &egui::Context) -> f32 {
        motion::appear(ctx, self.shown_at, 0.0, 0.25)
    }

    /// No desk has layout `id` any more. Whether one had.
    fn forget_layout(&mut self, id: i64) -> bool {
        let mut had = false;
        for d in &mut self.list {
            had |= d.layouts.contains(&id);
            d.layouts.retain(|l| *l != id);
        }
        had
    }

    /// A desk other than the main one has this layout.
    pub(crate) fn has_layout(&self, id: i64) -> bool {
        self.list.iter().any(|d| d.layouts.contains(&id))
    }

    pub fn load(store: &Store) -> Desks {
        let raw = store.value(KEY).filter(|j| !j.is_empty());
        // (One that doesn't read was kept aside: `crate::kept`.)
        let saved: Saved = raw.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        let mut list = saved.list;
        // Nothing but the main one may be without a tree, and one from a
        // file (an import) can hold anything.
        for d in &mut list {
            d.tree = d.tree.take().filter(|_| d.id != MAIN).and_then(Node::sound);
            d.tree = d.tree.take().map(Node::gathered);
            d.plan = d.plan.take().filter(|_| d.id == MAIN).and_then(Node::main_sound);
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
            before: Open::default(),
            view: Node::main(),
            docked: true,
            asked_for: Open::default(),
            last_widget: Widget::Watchlist,
            glide: dock::Glide::default(),
            settled: None,
            still_fold: None,
            pen: Pen::default(),
            clicked: None,
            corner: 0.0,
            renaming: None,
            who: None,
            windows: Vec::new(),
            front: None,
            opened: 0,
            moved: None,
            asked: Vec::new(),
            to_open: saved.windows,
            visit: None,
            glance: false,
            beneath: false,
            to_run: Vec::new(),
            unreadable: false,
        }
    }

    pub(crate) fn now(&self) -> &Desk {
        &self.list[self.current]
    }

    /// This is the desk last worked on, the one the agent's tools act on.
    pub(crate) fn at_front(&self) -> bool {
        self.front == self.who
    }

    /// A script waits for this chart (`run_on_chart`).
    pub(crate) fn sent_to(&self, chart: u64) -> bool {
        self.to_run.iter().any(|(k, _)| *k == chart)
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
        // (A deleted one's number is used again: it's nobody else's now.)
        let had = self.desks.forget_layout(id);
        if self.desks.list[k].id != MAIN {
            self.desks.list[k].layouts.push(id);
            self.save_desks();
        } else if had {
            self.save_desks();
        }
    }

    /// The desk a saved layout is on.
    pub(crate) fn desk_of_layout(&self, id: i64) -> String {
        let k = self.desks.list.iter().position(|d| d.layouts.contains(&id));
        self.desks.list[k.unwrap_or(0)].title()
    }

    /// The desk with a workspace that has saved layout `id` open, whether or
    /// not that desk was shown in this run.
    fn layout_open_on(&mut self, id: i64) -> Option<String> {
        if !self.workspaces_with(id).is_empty() {
            return Some(self.desks.now().title());
        }
        for k in 0..self.desks.list.len() {
            if k == self.desks.current {
                continue;
            }
            let open = match self.window_with(k) {
                Some(w) => self.with_desk(w, |a| !a.workspaces_with(id).is_empty()),
                None => {
                    let row = self.parked_row(k);
                    row.is_some_and(|r| r.list.iter().any(|w| w.layout_id == id))
                }
            };
            if open {
                return Some(self.desks.list[k].title());
            }
        }
        None
    }

    /// Deletes a saved layout, unless a workspace of any desk has it open.
    pub(crate) fn delete_layout(&mut self, id: i64) -> Result<(), NotDeleted> {
        if let Some(desk) = self.layout_open_on(id) {
            return Err(NotDeleted::OpenOn(desk));
        }
        if let Err(e) = self.store.delete_layout(id) {
            self.couldnt_save(e);
            return Err(NotDeleted::Failed);
        }
        self.ws.layout_gone(id);
        self.desks.layout_gone(id);
        if self.desks.forget_layout(id) {
            self.save_desks();
        }
        Ok(())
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
        self.drawing_menu = None;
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
            chart: self.desks.glance,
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
        self.desks.before = Open::default();
        self.desks.glide = dock::Glide::default();
        self.desks.clicked = None;
        let open = self.desks.list[k].open;
        self.layout.widget = open.widget;
        self.layout.tab = open.tab;
        self.desks.glance = open.chart;
        self.desks.asked_for = open;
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
        self.show_its_charts(k);
    }

    fn show_its_charts(&mut self, k: usize) {
        self.parked_row(k);
        let id = self.desks.list[k].id;
        let row = self.desks.parked.remove(&id);
        let row = row.unwrap_or_else(|| Workspaces::untitled(self.blank_state()));
        self.show_row(row);
    }

    /// The workspaces of a desk that isn't on screen, read from where
    /// they're saved the first time. None: it has none yet.
    fn parked_row(&mut self, k: usize) -> Option<&mut Workspaces> {
        let id = self.desks.list[k].id;
        if !self.desks.parked.contains_key(&id) {
            let rows = self.store.value(&Desks::key_of(id));
            let rows = rows.and_then(|j| serde_json::from_str(&j).ok())?;
            // (Read once: none of it left is a blank workspace from here on.)
            let row = self.read_rows(rows);
            let row = row.unwrap_or_else(|| Workspaces::untitled(self.blank_state()));
            self.desks.parked.insert(id, row);
        }
        self.desks.parked.get_mut(&id)
    }

    /// A new desk with `tree` on it, shown. It starts with the charts that
    /// were on screen (still live: nothing reloads), as an Untitled layout.
    pub(crate) fn add_desk(&mut self, name: &str, tree: Node) {
        if !self.leave_desk() {
            return;
        }
        let id = self.free_desk_id();
        self.desks.list.push(Desk {
            id,
            name: name.to_string(),
            tree: Some(tree.gathered()),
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
    /// `desk:build` (a few pieces on it), `desk:hold` (one more in the hand;
    /// `desk:tab` one over the Editor, to join it), `desk:watch`,
    /// `desk:agent`, `desk:code`, `desk:tabs`, `desk:stack`, `desk:trade`,
    /// `desk:write`, `desk:lab`, `desk:screen`, `desk:markets`, `desk:scan` or
    /// `desk:many` (twelve small tiles; a desk in use),
    /// `desk:window` (one in a window of its own), `desk:folded` (a side
    /// panel folded), `desk:glance` (the chart over a desk without one), `desk:below`, `desk:side` or `desk:swap` (the main
    /// desk's docks moved), and `desk:visit` (the agent on another desk;
    /// look within two seconds).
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
            "chartless" => {
                self.add_desk("Research", made(&[EDITOR, WATCH]).unwrap_or(Node::Empty));
                self.bar_needs_charts(Piece::ChartBar);
            }
            "chartless-build" => {
                self.open_builder(made(&[EDITOR, WATCH]), None);
                self.bar_needs_charts(Piece::RangeBar);
            }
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
                n.give(AGENT, true, 0.36);
                self.add_desk("Research", n);
            }
            "code" => {
                let mut n = Node::one(EDITOR);
                n.put(AGENT, &Place::Beside(Vec::new(), Side::Right));
                self.add_desk("Strategies", n);
            }
            "many" => {
                let tab = |t| Node::one(Piece::Tab(t));
                let side = |w| Node::one(Piece::Widget(w));
                let row = |parts: Vec<Node>| Node::split(true, parts.into_iter().map(|n| (1.0, n)).collect());
                let n = Node::split(
                    false,
                    vec![
                        (
                            0.36,
                            row(vec![
                                side(Widget::Hotlists),
                                Node::one(Piece::Charts),
                                tab(Tab::Screener),
                                Node::one(Piece::Overview),
                            ]),
                        ),
                        (
                            0.34,
                            row(vec![
                                side(Widget::Calendar),
                                tab(Tab::Editor),
                                tab(Tab::Lab),
                                side(Widget::ObjectTree),
                            ]),
                        ),
                        (
                            0.30,
                            row(vec![
                                side(Widget::Claude),
                                tab(Tab::Paper),
                                tab(Tab::Report),
                                side(Widget::Watchlist),
                            ]),
                        ),
                    ],
                );
                self.add_desk("Everything", n);
            }
            // The charts sharing a tile, their toolbar under the tabs.
            "stack" => {
                let mut n = made(&[Piece::Charts, Piece::DrawBar, AGENT]).unwrap_or(Node::Empty);
                let at = n.path_of(Piece::Charts).unwrap_or_default();
                for p in [Piece::Tab(Tab::Screener), Piece::Tab(Tab::Indices), Piece::Overview] {
                    n.place(Node::one(p), &Place::Into(at.clone(), tree::LAST));
                }
                n.bring(Piece::Charts);
                self.add_desk("Trading", n);
            }
            // The website's: a chart with its tools, a report below it, and
            // the prices and the order book beside it.
            "trade" => {
                let report = Piece::Tab(Tab::Report);
                if let Some(mut n) = made(&[Piece::Charts, Piece::DrawBar, WATCH, report]) {
                    let at = n.path_of(WATCH).unwrap_or_default();
                    n.put(Piece::Widget(Widget::Dom), &Place::Beside(at, Side::Bottom));
                    n.give(WATCH, true, 0.26);
                    n.give(report, false, 0.38);
                    self.add_desk("Day trading", n);
                }
            }
            // The toolbar and the date ranges taken off.
            "bare" => {
                let n = made(&[Piece::Charts, Piece::DrawBar, WATCH, EDITOR]);
                if let Some(n) = n.and_then(|n| n.without_all(&[Piece::ChartBar, Piece::RangeBar])) {
                    self.add_desk("Trading", n);
                }
            }
            // The website's too, each around the one panel it shows.
            "write" | "lab" | "screen" | "markets" => {
                let tab = |t| Node::one(Piece::Tab(t));
                let side = |w| Node::one(Piece::Widget(w));
                let charts = || Node::one(Piece::Charts);
                let across = |k: f32, a, b| Node::split(true, vec![(k, a), (1.0 - k, b)]);
                let down = |k: f32, a, b| Node::split(false, vec![(k, a), (1.0 - k, b)]);
                let (name, n) = match what {
                    "write" => {
                        let left = down(0.64, tab(Tab::Editor), tab(Tab::Report));
                        ("Strategies", across(0.6, left, charts()))
                    }
                    "lab" => {
                        let top = across(0.42, charts(), tab(Tab::Report));
                        ("Optimize", down(0.44, top, tab(Tab::Lab)))
                    }
                    "screen" => {
                        let right = down(0.6, charts(), side(Widget::Watchlist));
                        ("Screening", across(0.56, tab(Tab::Screener), right))
                    }
                    _ => {
                        let right = down(0.5, side(Widget::Watchlist), side(Widget::Calendar));
                        ("Markets", across(0.7, Node::one(Piece::Overview), right))
                    }
                };
                self.add_desk(name, n);
            }
            "scan" => self.add_desk("Scan", Node::one(Piece::Tab(Tab::Screener))),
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
            // The charts behind the Editor, and a picture of them saved all
            // the same (`Shot`): the desk doesn't change for it.
            "behind" => {
                let mut n = Node::one(Piece::Charts);
                n.put(EDITOR, &Place::Into(Vec::new(), tree::LAST));
                n.put(WATCH, &Place::Beside(Vec::new(), Side::Right));
                self.add_desk("Strategies", n);
                let _ = self.reveal(EDITOR);
                self.snapshot_charts(crate::snapshot::Snap::Save);
            }
            // The main desk's docks moved: the side panel below, or the
            // bottom one at the side; or both.
            "below" | "side" | "swap" => {
                let mut n = self.arrangement();
                if what != "side" {
                    let v = n.stack_of(WATCH);
                    let load = n.carry(&v);
                    n = n.without_all(&v).unwrap_or(n);
                    let (tiles, _) = n.lay(Rect::from_min_size(egui::Pos2::ZERO, vec2(1400.0, 800.0)));
                    let there = tiles.iter().find(|x| x.what.stack().contains(&EDITOR));
                    let path = there.map(|x| x.path.clone()).unwrap_or_default();
                    n.place(load, &Place::Beside(path, Side::Right));
                }
                if what != "below" {
                    let v = n.stack_of(EDITOR);
                    let load = n.carry(&v);
                    n = n.without_all(&v).unwrap_or(n);
                    n.place(load, &Place::Beside(Vec::new(), Side::Right));
                }
                self.arrange_desk(0, n);
                self.layout.tab = Some(Tab::Screener);
                self.layout.widget = Some(Widget::Watchlist);
            }
            // The agent took the chart to the desk made for the job (for a
            // moment: no agent is at work).
            "visit" => {
                if let Some(n) = made(&[Piece::Tab(Tab::Lab), AGENT]) {
                    self.add_desk("Optimize", n);
                }
                if let Some(n) = made(&[Piece::Charts, AGENT]) {
                    self.add_desk("Focus", n);
                }
                let _ = self.desk_visit(0, &serde_json::json!({"desk": "Optimize"}));
            }
            // A chart over a desk that has none.
            "glance" => {
                if let Some(n) = made(&[EDITOR, WATCH]) {
                    self.add_desk("Code", n);
                    self.glance_at_chart();
                }
            }
            // A note with the prices beside it, folding or opening.
            "closing" | "opening" => {
                let mut n = Node::one(EDITOR);
                n.put(WATCH, &Place::Beside(Vec::new(), Side::Right));
                n.fold(WATCH, what == "opening");
                self.add_desk("Notes", n);
                self.desks.still_fold = Some((WATCH, what == "closing", 30));
            }
            "folded" => {
                if let Some(n) = build {
                    self.add_desk("Watch", n);
                    self.fold_panel(WATCH, true);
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

    /// The whole window: the title row, and the desk under it.
    pub(crate) fn desk_shell(&mut self, ui: &mut Ui, t: &Theme) {
        if let Some((p, away, left)) = self.desks.still_fold.take() {
            if left > 0 {
                self.desks.still_fold = Some((p, away, left - 1));
            } else {
                self.desks.glide.hold = Some(0.4);
                self.fold_panel(p, away);
            }
        }
        self.desk_follow();
        self.workspace_panel(ui, t);
        let area = ui.available_rect_before_wrap();
        self.desks.area = area;
        self.desks.docked = self.desk_tree().is_none();
        egui::CentralPanel::no_frame()
            .frame(egui::Frame::new().fill(t.sidebar))
            .show(ui, |ui| {
                self.panel_rect = None;
                self.charts_beneath(ui, t);
                // Settings and the overview take the desk's place for now
                // (on the main one, the charts': its icons stay).
                let page = self.settings.is_some() || self.overview_open();
                if page && !self.desks.docked {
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
                let whole = self.arrangement();
                self.desks.max = self.desks.max.filter(|p| whole.has(*p));
                self.desks.view = whole;
                let fit = self.desk_fit(ui.ctx());
                ui.multiply_opacity(self.desks.faded_in(ui.ctx()).max(0.02));
                let tree = self.shown_tree(page);
                let (tiles, seams) = tree.lay_fit(area, &fit);
                let tiles = self.desks.glide.step(ui.ctx(), tiles);
                self.desk_tiles(ui, t, &tiles);
                if self.desks.docked {
                    self.mark_edges(ui, &seams);
                }
                if self.desks.max.is_none() || self.desks.docked {
                    self.desk_seams(ui, t, &seams);
                }
                self.catch_second_click(ui);
                self.desk_drawers(ui.ctx(), t, area);
            });
    }

    /// The arrangement with only what shows for now: a maximized panel, or
    /// what a page (Settings, the overview) on the main desk leaves.
    fn shown_tree(&self, page: bool) -> Node {
        use tree::{Place, Side};
        let view = &self.desks.view;
        if !self.desks.docked {
            return match self.desks.max {
                // One panel over the whole desk, with its tabs (the charts
                // keep their bars).
                Some(p) => view.carry(&view.stack_of(p)),
                None => view.clone(),
            };
        }
        const WIDGETS: Piece = Piece::Widget(Widget::Watchlist);
        const TABS: Piece = Piece::Tab(Tab::Editor);
        let dock = |p: Piece| view.carry(&view.stack_of(p));
        // One thing in the middle, with a dock where it is on the desk.
        let with = |mut n: Node, p: Piece, folded: bool| {
            let mut d = dock(p);
            if folded || view.is_folded(p) {
                d.fold(p, true);
            }
            n.place(d, &Place::Beside(Vec::new(), view.side_of(p).unwrap_or(Side::Right)));
            n
        };
        match self.desks.max {
            // (Under the toolbar, whose search leads back to a chart.)
            _ if page => {
                let card = vec![(0.0, Node::Bar(Piece::ChartBar)), (1.0, Node::one(Piece::Charts))];
                with(Node::split(false, card), WIDGETS, self.settings.is_some())
            }
            Some(p @ Piece::Widget(_)) => with(dock(p), TABS, false),
            Some(p @ Piece::Tab(_)) => with(dock(p), WIDGETS, false),
            // (The charts have their docks folded, not gone.)
            _ => view.clone(),
        }
    }

    fn desk_tiles(&mut self, ui: &mut Ui, t: &Theme, tiles: &[Drawn]) {
        self.desks.tabs.clear();
        for tile in tiles {
            self.desk_tile(ui, t, tile);
        }
        for tile in tiles {
            if let Shown::Bar(Piece::DrawBar, upright) = tile.what {
                self.desk_tools_fold(ui, t, upright, tile.rect);
            }
        }
        // Esc gives the desk back, when nothing else wants it.
        let drawers = !self.desks.docked
            && (self.glancing()
                || self.layout.widget.is_some_and(|x| !self.desk_shows(Piece::Widget(x)))
                || self.layout.tab.is_some_and(|x| !self.desk_shows(Piece::Tab(x))));
        if self.desks.max.is_some() && !self.desks.building && !drawers && self.esc_is_free(ui.ctx()) {
            self.leave_whole();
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

    /// What a workspace had open: the main desk's docks, or the fronts of
    /// another's stacks.
    pub(crate) fn show_open(&mut self, open: Open, max: Option<Piece>, before: Open, fronts: &[(Piece, bool)]) {
        (self.layout.widget, self.layout.tab) = (open.widget, open.tab);
        self.desks.glance = open.chart;
        self.desks.asked_for = open;
        self.desks.clicked = None;
        (self.desks.max, self.desks.before) = (max, before);
        let k = self.desks.current;
        if let Some(tree) = self.desks.list.get_mut(k).and_then(|d| d.tree.as_mut()) {
            tree.show_fronts(fronts);
        }
    }

    /// The button that hides the drawing tools, at their end (`pen.rs` has
    /// what brings them back).
    fn desk_tools_fold(&mut self, ui: &mut Ui, t: &Theme, upright: bool, rect: Rect) {
        let out = self.tools_out(ui.ctx());
        if out < 0.01 {
            return;
        }
        let at = if upright {
            pos2(rect.center().x, rect.bottom() - FOLD_ROOM / 2.0)
        } else {
            pos2(rect.right() - FOLD_ROOM / 2.0, rect.center().y)
        };
        let place = egui::UiBuilder::new().id_salt("desk-tools-fold").max_rect(rect);
        let mut ui = ui.new_child(place);
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        ui.multiply_opacity(out);
        let (id, side) = (ui.id().with("button"), self.tools_side());
        if fold_button(&ui, t, id, at, side, true, tr("Hide the drawing toolbar")).clicked() {
            self.show_tools(self.tools_away());
        }
    }

    /// Panels asked for elsewhere (`layout.tab`, `layout.widget`) that are
    /// on the desk come to the front of their stack.
    fn desk_follow(&mut self) {
        if let Some(x) = self.layout.tab {
            self.last_tab = x;
        }
        if let Some(x) = self.layout.widget {
            self.desks.last_widget = x;
        }
        let was = self.desks.asked_for;
        let now = Open {
            widget: self.layout.widget,
            tab: self.layout.tab,
            chart: self.desks.glance,
        };
        self.desks.asked_for = now;
        // The whole desk is one panel's: asking for another gives it back.
        // (On the main one it opens beside a dock, in the charts' place.)
        let main = self.desk_tree().is_none();
        match self.desks.max {
            Some(Piece::Charts) if main => {
                if now.widget.is_some() || now.tab.is_some() {
                    self.desks.max = None;
                    self.desks.before = Open::default();
                }
            }
            Some(Piece::Tab(_)) if main && now.tab.is_none() => self.leave_whole(),
            Some(Piece::Widget(_)) if main && now.widget.is_none() => self.leave_whole(),
            Some(p) if !main => {
                let asked = [
                    now.tab.filter(|_| now.tab != was.tab).map(Piece::Tab),
                    now.widget.filter(|_| now.widget != was.widget).map(Piece::Widget),
                ];
                let with = self.arrangement().stack_of(p);
                let tree = self.desk_tree();
                let other = |x: Piece| !with.contains(&x) && tree.is_some_and(|n| n.has(x));
                if asked.into_iter().flatten().any(other) {
                    self.desks.max = None;
                }
            }
            _ => {}
        }
        let k = self.desks.current;
        let Some(tree) = self.desks.list[k].tree.as_mut() else {
            return;
        };
        let asked = [self.layout.tab.map(Piece::Tab), self.layout.widget.map(Piece::Widget)];
        for p in asked.into_iter().flatten() {
            if !tree.in_front(p) && tree.bring(p) {
                tree.fold(p, false);
            }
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

    /// One tile of a desk.
    fn desk_tile(&mut self, ui: &mut Ui, t: &Theme, d: &Drawn) {
        let rect = d.rect;
        let (pieces, on) = match &d.what {
            Shown::Empty | Shown::Inside(_) => return,
            Shown::Bar(p, upright) => {
                // The drawing tools move by whatever of them isn't a button.
                let moves = *p == Piece::DrawBar && !self.desks.docked && !self.desks.building;
                let resp = moves.then(|| ui.interact(rect, ui.id().with("desk-tools-move"), Sense::click_and_drag()));
                self.desk_bar(ui, t, *p, *upright, rect);
                if let Some(resp) = resp {
                    self.tools_grip(ui, t, *upright, rect, resp);
                }
                return;
            }
            Shown::Folded(v, on, upright) if self.desks.docked => return self.dock(ui, t, d, v, *on, Some(*upright)),
            Shown::Folded(v, on, upright) => return self.folded(ui, t, d, v, *on, *upright),
            Shown::Stack(v, on) if self.desks.docked && !v.contains(&Piece::Charts) => {
                return self.dock(ui, t, d, v, *on, None);
            }
            Shown::Stack(v, on) => (v, *on),
        };
        if rect.width() < 24.0 || rect.height() < 24.0 {
            return;
        }
        // (The main desk's tiles go to the window's edges, for its rails.)
        let area = self.desks.area.shrink2(vec2(GAP, 0.0));
        let docked = self.desks.docked;
        let kept = |r: Rect| if docked { r.intersect(area) } else { r };
        let rect = kept(rect);
        ui.painter().rect_filled(rect, CornerRadius::ZERO, t.bg);
        let front = pieces[on];
        let tabs = pieces.len() > 1;
        // The tabs, the chart toolbar under them, and the date ranges.
        let head = if tabs { STACK_H } else { 0.0 };
        let [over, beneath] = d.bars;
        let under = |r: Rect| {
            let top = r.top() + head + over;
            Rect::from_min_max(pos2(r.left(), top), pos2(r.right(), (r.bottom() - beneath).max(top)))
        };
        let body = under(rect);
        if tabs {
            self.desk_tabs(ui, t, pieces, front, rect.with_max_y(rect.top() + head));
        }
        // A panel on its own keeps room in its first row for the button that
        // folds it; nothing folds while one has the whole desk.
        let corner = (!tabs && !self.desks.building && self.desks.max.is_none() && self.fold_side(front).is_some())
            .then(|| rect.right_top() + corner_at(front));
        self.desks.corner = if corner.is_some() { CORNER } else { 0.0 };
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("desk-body", front)).max_rect(body));
        child.set_clip_rect(body.intersect(ui.clip_rect()));
        child.multiply_opacity(d.fade());
        self.desks.settled = d.settled(body, |r| under(kept(r)));
        self.desk_piece(&mut child, t, front, d.body(body, under));
        (self.desks.settled, self.desks.corner) = (None, 0.0);
        // Over the panel: a line under the tabs, and one along each bar.
        let line = Stroke::new(1.0, t.border);
        // (Inside the card's own edge.)
        let wide = rect.shrink(1.0).x_range();
        if tabs {
            ui.painter().hline(wide, rect.top() + head + 0.5, line);
        }
        if over > 0.0 {
            let bar = Rect::from_min_max(pos2(rect.left(), rect.top() + head), pos2(rect.right(), body.top()));
            // The chart moves by whatever of its toolbar isn't a button.
            let page = docked && (self.settings.is_some() || self.overview_open());
            if !self.desks.building && !page {
                let resp = ui.interact(bar, ui.id().with("desk-chart-move"), Sense::click_and_drag());
                let resp = resp.on_hover_cursor(egui::CursorIcon::Grab);
                self.panel_menu(t, &resp, front);
                if resp.double_clicked() {
                    self.toggle_whole(front);
                }
                if resp.drag_started() {
                    self.grab_panel(&[front], bar);
                }
            }
            self.desk_bar(ui, t, Piece::ChartBar, false, bar);
            ui.painter().hline(wide, body.top() - 0.5, line);
        }
        if beneath > 0.0 {
            let bar = Rect::from_min_max(pos2(rect.left(), body.bottom()), rect.max);
            self.desk_bar(ui, t, Piece::RangeBar, false, bar);
            ui.painter().hline(wide, body.bottom() + 0.5, line);
        }
        if !tabs && !self.desks.building {
            if let Some(c) = corner {
                self.fold_corner(ui, t, front, c);
            }
            // (Below the chart's toolbar, off its buttons.)
            self.desk_grip(ui, t, front, rect.with_min_y(rect.top() + over));
        }
        desk_card(ui, t, rect);
    }

    /// A stack's tabs: an icon each. A click shows one (on the one in front
    /// it folds the panel to its icons), a double-click gives it the whole
    /// desk, and dragging one moves it (the strip beside them moves the
    /// whole stack). Above or below the rest, the row ends in the fold button.
    fn desk_tabs(&mut self, ui: &mut Ui, t: &Theme, pieces: &[Piece], front: Piece, strip: Rect) {
        let all = ui.interact(strip, ui.id().with(("desk-strip", pieces[0])), Sense::click_and_drag());
        let mut picked = None;
        let mut grab = None;
        let mut whole = None;
        let mut fold = None;
        let folds = !self.desks.building && self.desks.max.is_none() && self.fold_side(front).is_some();
        let button = self.row_side(front).filter(|_| !self.desks.building);
        let mut row = strip.shrink2(vec2(TAB_PAD, 0.0));
        if button.is_some() {
            row.max.x = strip.right() - dock::FOLD_END;
        }
        let place = egui::UiBuilder::new().id_salt(("desk-tabs", pieces[0])).max_rect(row);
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
                        if resp.double_clicked() {
                            whole = Some(*p);
                        } else if resp.clicked() && *p != front {
                            picked = Some(*p);
                        } else if resp.clicked() && folds {
                            // The one in front again.
                            fold = Some((*p, resp.rect));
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
        } else if let Some((p, at)) = fold {
            self.click_panel(ui.ctx(), p, at, true);
        }
        if button.is_some() {
            self.fold_corner(ui, t, front, dock::fold_end(strip));
        }
        if let Some((pieces, from)) = grab {
            self.grab_panel(&pieces, from);
        }
    }

    fn desk_tab(&self, ui: &mut Ui, t: &Theme, p: Piece, on: bool) -> egui::Response {
        let (_, resp) = ui.allocate_exact_size(vec2(TAB, TAB), Sense::click_and_drag());
        self.desk_tab_look(ui, t, p, on, resp)
    }

    /// A piece's icon on `resp`, with a dot when there's something new in it.
    fn desk_tab_look(&self, ui: &Ui, t: &Theme, p: Piece, on: bool, resp: egui::Response) -> egui::Response {
        let r = resp.rect;
        let tip = tr(p.title());
        let agent = p == Piece::Widget(Widget::Claude);
        let resp = if agent {
            crate::claude::mark::rail_look(ui, t, resp, tip, on)
        } else {
            w::tool_button_look(ui, t, resp, p.icon(), tip, on)
        };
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

    /// The same for the drawing tools, at their first end; `resp` is all of
    /// them that isn't a button.
    fn tools_grip(&mut self, ui: &mut Ui, t: &Theme, upright: bool, rect: Rect, resp: egui::Response) {
        if self.tools_out(ui.ctx()) < 1.0 {
            return;
        }
        let end = match upright {
            true => rect.with_max_y(rect.top() + 6.0),
            false => rect.with_max_x(rect.left() + 8.0),
        };
        let grab = ui.interact(end, resp.id.with("end"), Sense::click_and_drag());
        // (Only by the handle: over the tools it would be in the way.)
        let at = ui.ctx().pointer_hover_pos().filter(|p| end.expand(4.0).contains(*p));
        let over = at.is_some_and(|p| ui.ctx().layer_id_at(p).is_none_or(|l| l == ui.layer_id()));
        let k = motion::toggle(ui.ctx(), resp.id.with("near"), over, motion::STANDARD);
        if k > 0.0 {
            let lit = motion::hover(&grab);
            let long = 20.0 + 6.0 * lit;
            let size = if upright { vec2(long, 3.0) } else { vec2(3.0, long) };
            let ink = motion::lerp_color(t.text3, t.accent, lit);
            let ink = motion::with_alpha(ink, k * (0.6 + 0.4 * lit));
            let pill = Rect::from_center_size(end.center(), size);
            ui.painter().rect_filled(pill, CornerRadius::same(2), ink);
        }
        for resp in [resp, grab].map(|r| r.on_hover_cursor(egui::CursorIcon::Grab)) {
            if resp.drag_started() {
                self.grab_panel(&[Piece::DrawBar], rect);
            }
            egui::Popup::context_menu(&resp).show(|ui| {
                ui.set_width(200.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                if w::menu_item(ui, t, Some(ph::X), tr("Take off this desk"), "", false).clicked() {
                    self.take_off(Piece::DrawBar);
                    ui.close();
                }
            });
        }
    }

    /// A panel over the whole desk, or back in its place.
    pub(crate) fn toggle_whole(&mut self, p: Piece) {
        self.desks.clicked = None;
        if self.desks.max.is_some() {
            return self.leave_whole();
        }
        self.desks.max = Some(p);
        if self.desk_tree().is_none() {
            // The main desk's other dock folds; its icons can open it again.
            self.desks.before = Open {
                widget: self.layout.widget.filter(|_| !matches!(p, Piece::Widget(_))),
                tab: self.layout.tab.filter(|_| !matches!(p, Piece::Tab(_))),
                ..Open::default()
            };
            if self.desks.before.widget.is_some() {
                self.layout.widget = None;
            }
            if self.desks.before.tab.is_some() {
                self.layout.tab = None;
            }
        }
    }

    /// Gives the desk back from the panel that has all of it.
    pub(crate) fn leave_whole(&mut self) {
        self.desks.max = None;
        let before = std::mem::take(&mut self.desks.before);
        self.layout.widget = self.layout.widget.or(before.widget);
        self.layout.tab = self.layout.tab.or(before.tab);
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
            if self.fold_side(p).is_some() && !whole {
                let away = self.desks.view.is_folded(p);
                let label = if away { tr("Open panel") } else { tr("Collapse panel") };
                if w::menu_item(ui, t, Some(ph::SIDEBAR_SIMPLE), label, "", false).clicked() {
                    self.fold_panel(p, !away);
                    ui.close();
                }
            }
            // The main desk keeps everything.
            if self.desk_tree().is_none() {
                return;
            }
            // The last one stays: a desk isn't empty.
            let rest = self.desk_tree().and_then(|n| n.dropped(p)).filter(Node::has_panel);
            if w::menu_row(ui, t, Some(ph::X), tr("Take off this desk"), "", false, rest.is_some()).clicked() {
                self.take_off(p);
                ui.close();
            }
        });
    }

    pub(crate) fn take_off(&mut self, p: Piece) {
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
        if rect.width() < 1.0 || rect.height() < 1.0 {
            return;
        }
        let mut inner = if upright {
            rect.shrink2(vec2(0.0, 6.0))
        } else {
            rect.shrink2(vec2(8.0, 0.0))
        };
        let mut shown = 1.0;
        if p == Piece::DrawBar {
            // Full size under the edge it slides behind, and room at its
            // end for the button that folds it.
            let full = p.thickness(upright, &tree::Fit::default());
            let wide = if upright { rect.width() } else { rect.height() };
            shown = (wide / full).clamp(0.0, 1.0);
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
        self.multi.own_bar = None;
        match p {
            Piece::ChartBar => {
                self.top_bar(&mut child, t);
            }
            Piece::RangeBar => self.range_bar(&mut child, t),
            _ => {
                self.drawing_toolbar(&mut child, t, !upright);
            }
        }
    }

    /// A panel's contents in `body`.
    fn desk_piece(&mut self, ui: &mut Ui, t: &Theme, p: Piece, body: Rect) {
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("desk", p)).max_rect(body));
        child.set_clip_rect(body.intersect(ui.clip_rect()));
        let ui = &mut child;
        match p {
            Piece::Charts if self.desks.docked && self.settings.is_some() => self.settings_page(ui, t),
            Piece::Charts if self.desks.docked && self.overview_open() => self.overview_page(ui, t),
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
        let mut held = self.desks.seam.take();
        let drag = drag_seams(ui, t, seams, &mut held, |s, to, free| {
            if self.desk_tree().is_none() {
                return self.slide_dock(s, to, free);
            }
            let to = to.unwrap_or((s.span.0 + s.span.1) / 2.0);
            let tree = self.desks.list[k].tree.as_mut();
            tree.is_some_and(|n| n.slide(s, to, free))
        });
        self.desks.seam = held;
        // (The main desk's sizes are the layout's, which saves itself.)
        if drag == Drag::Done && self.desk_tree().is_some() {
            self.save_desks();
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
        } else if esc {
            self.desks.glance = false;
        }
        let k = motion::glide(ctx, Id::new("desk-drawer-tab"), tab.is_some());
        self.desks.drawer.tab = tab.or(self.desks.drawer.tab);
        let up = (self.layout.panel_h + DRAWER_H).min(area.height() * 0.9);
        self.chart_drawer(ctx, t, area, area.bottom() - up * k);
        if k > 0.001
            && let Some(x) = self.desks.drawer.tab
        {
            let most = area.height() * 0.9;
            let h = (self.layout.panel_h + DRAWER_H).min(most);
            let r = Rect::from_min_max(pos2(area.left(), area.bottom() - h), area.max).shrink(GAP);
            let r = r.translate(vec2(0.0, (1.0 - k) * 40.0));
            let d = self.desk_drawer(ctx, t, Piece::Tab(x), tree::Side::Bottom, r, k);
            if d != 0.0 {
                self.layout.panel_h = (h - DRAWER_H - d).clamp(140.0, (most - DRAWER_H).max(140.0));
            }
        }
        let k = motion::glide(ctx, Id::new("desk-drawer-side"), widget.is_some());
        self.desks.drawer.widget = widget.or(self.desks.drawer.widget);
        if k > 0.001
            && let Some(x) = self.desks.drawer.widget
        {
            let most = area.width() * 0.8;
            let wide = self.layout.widget_w.min(most);
            let r = Rect::from_min_max(pos2(area.right() - wide, area.top()), area.max).shrink(GAP);
            let r = r.translate(vec2((1.0 - k) * 40.0, 0.0));
            let d = self.desk_drawer(ctx, t, Piece::Widget(x), tree::Side::Right, r, k);
            if d != 0.0 {
                self.layout.widget_w = (wide - d).clamp(SIDE_MIN, SIDE_MAX.min(most).max(SIDE_MIN));
            }
        }
    }

    /// Returns how far its inner edge was dragged this frame.
    fn desk_drawer(&mut self, ctx: &egui::Context, t: &Theme, p: Piece, from: tree::Side, r: Rect, k: f32) -> f32 {
        let mut shut = false;
        let mut keep = false;
        let mut pulled = 0.0;
        egui::Area::new(drawer_id(p))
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
                let edge = glance::inner_edge(r, from);
                pulled = w::quiet_handle(ui, t, edge, "desk-drawer-edge", from.across());
            });
        if keep {
            self.put_on_desk(p, None);
        }
        if shut {
            match p {
                Piece::Widget(_) => self.layout.widget = None,
                Piece::Tab(_) => self.layout.tab = None,
                _ => self.desks.glance = false,
            }
        }
        pulled
    }

    /// The click landed in the drawer with the bottom panels (the Editor's,
    /// say), which isn't in the window's own layer.
    pub(crate) fn in_tab_drawer(&self, layer: egui::LayerId) -> bool {
        self.desk_tree().is_some() && layer.id == drawer_id(Piece::Tab(Tab::Editor))
    }

    // ------------------------------------------------- the title row's

    /// The shown desk's name with a little map of it, before the pills:
    /// opens the desks. Returns where it is.
    pub(crate) fn desk_button(&mut self, ui: &mut Ui, t: &Theme) -> Rect {
        let desk = self.desks.now();
        let name = desk.title();
        let tree = desk.picture();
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
                    let tree = desk.picture();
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
                            if br.tip(tr("Rename")).clicked() {
                                self.desks.renaming = Some((id, title));
                                pressed = true;
                            }
                        }
                    }
                    // Its buttons, in the map's corner while it's pointed at.
                    if over {
                        let all = [
                            (ph::TRASH, tr("Delete"), mine, 0),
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
                            let br = ui.interact(b, resp.id.with(icon), Sense::click()).tip(tip);
                            let h = motion::hover(&br);
                            let red = what == 0 && h > 0.0;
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
                                    // (The next desk moves up under the pointer: a
                                    // double-click deletes only the one.)
                                    0 => {
                                        let (id, now) = (Id::new("desk-deleted"), ui.input(|i| i.time));
                                        let last: Option<f64> = ui.data(|d| d.get_temp(id));
                                        if last.is_none_or(|t| now - t > 0.5) {
                                            ui.data_mut(|d| d.insert_temp(id, now));
                                            act = Some(Do::Delete(k));
                                        }
                                    }
                                    1 => act = Some(Do::Copy(k)),
                                    3 => act = Some(Do::Window(k)),
                                    _ => act = Some(Do::Change(k)),
                                }
                            }
                        }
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

    /// A piece that isn't on the desk: a panel or the chart opens over it,
    /// the charts' bars take their usual place on it.
    fn open_missing(&mut self, p: Piece) {
        self.settings = None;
        match p {
            Piece::Tab(x) => self.layout.tab = Some(x),
            Piece::Widget(x) => self.layout.widget = Some(x),
            Piece::Overview => self.set_overview(true),
            Piece::Charts => self.glance_at_chart(),
            // The drawing tools bring the charts they're for.
            Piece::DrawBar if !self.desk_has_charts() => {
                self.put_on_desk(Piece::Charts, None);
                self.put_on_desk(p, None);
            }
            _ => self.put_on_desk(p, None),
        }
    }

    /// Puts `p` on the desk (one of one's own) at `place`, or where it
    /// usually goes.
    pub(crate) fn put_on_desk(&mut self, p: Piece, place: Option<tree::Place>) {
        let k = self.desks.current;
        if self.desk_tree().is_some_and(|n| !n.takes(p)) {
            return self.bar_needs_charts(p);
        }
        let Some(tree) = self.desks.list[k].tree.take() else {
            return;
        };
        let old = tree.clone();
        let new = match place {
            None => Node::with_usual(Some(tree), p),
            Some(place) => {
                let load = Node::fresh(p, Some(&tree));
                let mut n = tree;
                n.place(load, &place);
                n.tidy(false)
            }
        };
        self.desks.list[k].tree = Some(new.unwrap_or(old).gathered());
        self.desks.max = None;
        self.ws.changed += 1;
        self.save_desks();
    }

    /// Someone wants the chart toolbar or the date ranges on a desk with no
    /// charts: nothing is added, and a message says what it takes.
    pub(super) fn bar_needs_charts(&mut self, p: Piece) {
        let title = match p {
            Piece::RangeBar => nt!("Add a chart to have the date ranges"),
            _ => nt!("Add a chart to have the chart toolbar"),
        };
        // (Asked again while it's up, it stays the one card.)
        self.notify_once(p.icon(), title);
    }

    /// In the title row on a desk of one's own: what isn't on it (the main
    /// desk has it all in its rail).
    pub(crate) fn desk_side_buttons(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(tree) = self.desk_tree() else { return };
        let list = missing(tree);
        if !list.is_empty() {
            let resp = w::bar_square(ui, t, ph::DOTS_NINE, tr("Panels"), false);
            self.still_open(ui, &resp, "panels");
            egui::Popup::menu(&resp).show(|ui| {
                ui.set_width(220.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                // (A small window hasn't the height for all of them.)
                let most = ui.ctx().content_rect().height() - 80.0;
                let all = egui::ScrollArea::vertical().max_height(most).min_scrolled_height(most);
                all.show(ui, |ui| {
                    for p in &list {
                        if w::menu_item(ui, t, Some(p.icon()), tr(p.title()), "", false).clicked() {
                            self.open_missing(*p);
                            ui.close();
                        }
                    }
                });
            });
        }
    }
}

/// What a desk of one's own doesn't have, in the tray's order.
fn missing(tree: &Node) -> Vec<Piece> {
    let mut all = Piece::ALL.to_vec();
    all.push(Piece::Widget(Widget::Notifications));
    all.retain(|p| !tree.has(*p));
    all
}

/// Where the button that folds a panel sits, from its top right corner: in
/// line with the panel's own first row.
fn corner_at(p: Piece) -> egui::Vec2 {
    match p {
        Piece::Widget(Widget::Watchlist) => vec2(-25.0, 25.0),
        Piece::Widget(Widget::Claude) => vec2(-25.0, 32.0),
        Piece::Widget(_) => vec2(-25.0, 23.0),
        Piece::Tab(Tab::Editor) => vec2(-19.0, 18.0),
        Piece::Tab(Tab::Lab | Tab::Screener | Tab::Indices) => vec2(-25.0, 28.0),
        Piece::Overview => vec2(-23.0, 22.0),
        _ => vec2(-25.0, 25.0),
    }
}

fn drawer_id(p: Piece) -> Id {
    let kind = match p {
        Piece::Widget(_) => 0,
        Piece::Tab(_) => 1,
        _ => 2,
    };
    Id::new(("desk-drawer", kind))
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
/// `slide` moves one to a place along its split (none: a double-click, back
/// to where it was at first) and says whether something caught it there.
fn drag_seams(
    ui: &mut Ui,
    t: &Theme,
    seams: &[Seam],
    held: &mut Option<(tree::Path, usize)>,
    mut slide: impl FnMut(&Seam, Option<f32>, bool) -> bool,
) -> Drag {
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
            caught = slide(s, Some(if s.across { p.x } else { p.y }), free);
            state = Drag::Moving;
            ui.ctx().request_repaint();
        }
        if resp.double_clicked() {
            slide(s, None, false);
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
            Shown::Bar(..) | Shown::Inside(_) => {
                let c = motion::with_alpha(t.text3, 0.45);
                let s = s.shrink2(if s.width() > s.height() {
                    vec2(2.0, s.height() * 0.32)
                } else {
                    vec2(s.width() * 0.32, 2.0)
                });
                p.rect_filled(s, CornerRadius::same(2), c);
            }
            Shown::Stack(v, on) | Shown::Folded(v, on, _) => {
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

/// The most panels an icon of a desk shows as they are.
const GLYPH_MOST: usize = 4;

/// The same as an icon: a block for each panel, the charts in green. More
/// panels than it can show are four even blocks.
fn mini_glyph(p: &egui::Painter, t: &Theme, r: Rect, tree: &Node, ink: egui::Color32) {
    let px = 1.0 / p.pixels_per_point();
    let snap = |v: f32| (v / px).round() * px;
    let r = Rect::from_min_size(
        pos2(snap(r.left()), snap(r.top())),
        vec2(snap(r.width()), snap(r.height())),
    );
    for (s, piece) in glyph_blocks(tree, r, snap(2.0).max(px), px) {
        let fill = match piece {
            Piece::Charts => t.accent,
            _ => motion::with_alpha(ink, 0.55),
        };
        p.rect_filled(s, CornerRadius::same(2), fill);
    }
}

/// An icon's blocks: the desk's own panels, or four even ones where it has
/// more than would read.
fn glyph_blocks(tree: &Node, r: Rect, gap: f32, px: f32) -> Vec<(Rect, Piece)> {
    const OTHER: Piece = Piece::Tab(Tab::Editor);
    let own = tree.blocks(r, gap, px);
    if own.len() <= GLYPH_MOST {
        return own;
    }
    let first = if tree.has(Piece::Charts) { Piece::Charts } else { OTHER };
    let row = |a| Node::split(true, vec![(0.5, Node::one(a)), (0.5, Node::one(OTHER))]);
    Node::split(false, vec![(0.5, row(first)), (0.5, row(OTHER))]).blocks(r, gap, px)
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
pub(crate) fn dashed(p: &egui::Painter, r: Rect, rad: f32, stroke: Stroke) {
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
mod glide_tests;
#[cfg(test)]
mod tests;
