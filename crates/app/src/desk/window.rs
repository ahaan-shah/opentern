//! Desks in windows of their own, to put on other monitors. Each window
//! shows one desk (a desk is on screen once at most), with everything the
//! main window has: its workspaces, panels, menus and shortcuts.
//!
//! `App`'s own fields hold one desk at a time: the main window's. What the
//! others have on screen waits in their `Live`, and is swapped into `App`
//! for as long as such a window draws or works (`with_desk`, as `with_slot`
//! does for one chart). So the rest of the app only ever sees "the" desk,
//! and what has to reach every chart goes through `each_desk` or `charts`.
//!
//! egui draws these windows during the main one's frame, as it does the
//! charts' own (`windows.rs`): while the main window is minimized, which
//! Windows and macOS report and Linux doesn't, they wait.

use super::{Desks, MAIN, Open, Piece, Saved, tree};
use crate::app::App;
use crate::chart::Chart;
use crate::chart::ui::ChartUi;
use crate::i18n::tr;
use crate::multi::{ChartWindow, Multi, Slot};
use crate::shell::{Arrangement, Tab};
use crate::workspaces::{UNTITLED, Workspaces};
use egui::{Rect, ViewportBuilder, ViewportCommand, ViewportId};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// A window is this small at least.
const LEAST: [f32; 2] = [720.0, 480.0];

/// A desk in a window of its own.
pub(crate) struct DeskWindow {
    /// Its OS window, and where that is.
    pub(super) at: ChartWindow,
    /// What it has on screen; while it's swapped in, what it was swapped
    /// for.
    live: Box<Live>,
}

impl DeskWindow {
    pub(super) fn shows(&self, k: usize) -> bool {
        self.live.current == k
    }
}

/// Such a window, as saved.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct SavedWindow {
    desk: u64,
    #[serde(default)]
    rect: Option<[f32; 4]>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    maximized: bool,
    #[serde(default)]
    layout: Option<Arrangement>,
}

/// What a window can't do to the others while it draws, done after.
pub(super) enum Ask {
    Open(u64),
    Delete(u64),
}

/// One desk on screen: the fields of `App` that are about it.
struct Live {
    /// The window it's in (`ChartWindow::key`); none is the main one.
    who: Option<u64>,
    chart: Chart,
    chart_ui: ChartUi,
    scripts: Vec<crate::scripting::ScriptRun>,
    strategies: crate::strategy::Strategies,
    drawings_saved: u64,
    slots: Vec<Option<Slot>>,
    active: usize,
    multi: Multi,
    layout_drawings: std::collections::BTreeMap<String, Vec<crate::chart::draw::Drawing>>,
    layout_id: i64,
    layout_name: String,
    layout_clean: Option<serde_json::Value>,
    saved: u64,
    saved_layout: (i64, String, String),
    saves: crate::saving::Saving,
    last_save: Instant,
    last_style_edit: Option<(u64, Instant)>,
    ws: Workspaces,
    layout: Arrangement,
    last_tab: Tab,
    settings: Option<crate::settings::SettingsPage>,
    titlebar_drag: bool,
    typing_last: bool,
    panel_rect: Option<Rect>,
    snap: Option<crate::snapshot::Snap>,
    snap_read: crate::snapshot::Read,
    shot: Option<crate::snapshot::Shot>,
    snap_desk: bool,
    grid_rect: Rect,
    favbar: crate::favbar::FavBar,
    editor: crate::editor::Editor,
    agent: crate::claude::Panel,
    dom: crate::dom::Dom,
    side: crate::side::Side,
    seasonal: crate::seasonal::Seasonal,
    screener: crate::screener::Screener,
    active_list: usize,
    flag_view: Option<crate::watchlists::Flag>,
    /// What the overview and the indices show (their data is everyone's).
    overview: crate::overview::Shown,
    index: crate::indices::Shown,
    // (Of `Desks`.)
    current: usize,
    shown_at: f64,
    seam: Option<(tree::Path, usize)>,
    drawer: Open,
    before: Open,
    view: super::Node,
    docked: bool,
    asked_for: Open,
    last_widget: crate::shell::Widget,
    glide: super::dock::Glide,
    clicked: Option<super::dock::Clicked>,
    tabs: Vec<(Piece, Rect)>,
    area: Rect,
    max: Option<Piece>,
    renaming: Option<(u64, String)>,
    build: Option<super::Builder>,
    building: bool,
    glance: bool,
}

impl Live {
    /// Nothing on screen yet, for window `who` (the `n`th of this run).
    fn blank(a: &App, who: u64, n: u64) -> Live {
        let mut layout = a.layout.clone();
        layout.overview = false;
        layout.widget = None;
        layout.tab = None;
        Live {
            who: Some(who),
            chart: Chart::back(a.blank_state().charts.remove(0)),
            chart_ui: ChartUi::default(),
            scripts: Vec::new(),
            strategies: Default::default(),
            drawings_saved: 0,
            slots: vec![None],
            active: 0,
            multi: Multi::default(),
            layout_drawings: Default::default(),
            layout_id: UNTITLED,
            layout_name: tr("Untitled").to_string(),
            layout_clean: None,
            saved: u64::MAX,
            saved_layout: Default::default(),
            saves: Default::default(),
            last_save: Instant::now(),
            last_style_edit: None,
            ws: Workspaces::default(),
            layout,
            last_tab: a.last_tab,
            settings: None,
            titlebar_drag: true,
            typing_last: false,
            panel_rect: None,
            snap: None,
            snap_read: Default::default(),
            shot: None,
            snap_desk: false,
            grid_rect: Rect::NOTHING,
            favbar: Default::default(),
            editor: a.editor.another(),
            agent: a.claude.another_panel(),
            dom: Default::default(),
            side: Default::default(),
            seasonal: crate::seasonal::Seasonal::apart(n),
            screener: crate::screener::Screener::apart(n),
            active_list: a.active_list,
            flag_view: None,
            overview: a.overview.shown(),
            index: a.indices.shown(),
            // (No desk yet: `bring_desk` is next.)
            current: usize::MAX,
            shown_at: 0.0,
            seam: None,
            drawer: Open::default(),
            before: Open::default(),
            view: super::Node::main(),
            docked: false,
            asked_for: Open::default(),
            last_widget: crate::shell::Widget::Watchlist,
            glide: super::dock::Glide::default(),
            clicked: None,
            tabs: Vec::new(),
            area: Rect::NOTHING,
            max: None,
            renaming: None,
            build: None,
            building: false,
            glance: false,
        }
    }

    fn swap(&mut self, a: &mut App) {
        use std::mem::swap;
        macro_rules! swap_all {
            ($with:expr; $($f:ident),* $(,)?) => { $(swap(&mut self.$f, &mut $with.$f);)* };
        }
        swap_all!(a; chart, chart_ui, scripts, strategies, drawings_saved, slots, active, multi, layout_drawings,
            layout_id, layout_name, layout_clean, saved, saved_layout, saves, last_save, last_style_edit, ws, layout,
            last_tab, settings, titlebar_drag, typing_last, panel_rect, snap, snap_read, shot, snap_desk, grid_rect, favbar, editor,
            dom, side, seasonal, screener, active_list, flag_view);
        swap_all!(a.desks; who, current, shown_at, seam, drawer, tabs, area, max, before, view, docked, asked_for,
            last_widget, glide, clicked, renaming, build, building, glance);
        let (overview, index) = (a.overview.shown(), a.indices.shown());
        a.overview.show(std::mem::replace(&mut self.overview, overview));
        a.indices.show(&std::mem::replace(&mut self.index, index));
        a.claude.swap_panel(&mut self.agent);
        // The Editor's settings and the files put aside are everyone's, and
        // so is which window menus show in.
        a.editor.keep_common(&mut self.editor);
        swap(&mut self.multi.overlay_in, &mut a.multi.overlay_in);
    }

    fn charts(&self) -> impl Iterator<Item = &Chart> {
        let slots = self.slots.iter().flatten().map(|s| &s.chart);
        std::iter::once(&self.chart).chain(slots)
    }

    fn charts_mut(&mut self) -> impl Iterator<Item = &mut Chart> {
        let slots = self.slots.iter_mut().flatten().map(|s| &mut s.chart);
        std::iter::once(&mut self.chart).chain(slots)
    }
}

/// Every chart on screen, in every window: `App`'s active one and slots,
/// then the other desks'.
pub(crate) fn charts<'a>(
    chart: &'a Chart,
    slots: &'a [Option<Slot>],
    desks: &'a Desks,
) -> impl Iterator<Item = &'a Chart> {
    let slots = slots.iter().flatten().map(|s| &s.chart);
    let away = desks.windows.iter().flat_map(|w| w.live.charts());
    std::iter::once(chart).chain(slots).chain(away)
}

pub(crate) fn charts_mut<'a>(
    chart: &'a mut Chart,
    slots: &'a mut [Option<Slot>],
    desks: &'a mut Desks,
) -> impl Iterator<Item = &'a mut Chart> {
    let slots = slots.iter_mut().flatten().map(|s| &mut s.chart);
    let away = desks.windows.iter_mut().flat_map(|w| w.live.charts_mut());
    std::iter::once(chart).chain(slots).chain(away)
}

impl Desks {
    /// Each desk on screen: its window (none is the main one), and its
    /// place in the list.
    fn on_screen(&self) -> impl Iterator<Item = (Option<u64>, usize)> {
        let away = self.windows.iter().map(|w| (w.live.who, w.live.current));
        std::iter::once((self.who, self.current)).chain(away)
    }

    /// Whether desk `k` is on screen in another window than this one.
    pub(super) fn elsewhere(&self, k: usize) -> bool {
        self.on_screen().any(|(w, c)| c == k && w != self.who)
    }

    pub(super) fn in_a_window(&self, k: usize) -> bool {
        self.on_screen().any(|(w, c)| c == k && w.is_some())
    }

    /// The main window's desk.
    pub(super) fn main_shows(&self) -> usize {
        let main = self.on_screen().find(|(w, _)| w.is_none());
        main.map_or(0, |(_, k)| k)
    }

    /// Every other desk's workspaces, as far as they were read.
    pub(crate) fn other_rows(&mut self) -> impl Iterator<Item = &mut crate::workspaces::Ws> {
        let away = self.windows.iter_mut().map(|w| &mut w.live.ws);
        self.parked.values_mut().chain(away).flat_map(Workspaces::all_mut)
    }

    /// The other desks' closed workspaces let go of a deleted layout.
    pub(super) fn layout_gone(&mut self, id: i64) {
        let away = self.windows.iter_mut().map(|w| &mut w.live.ws);
        self.parked.values_mut().chain(away).for_each(|w| w.layout_gone(id));
    }

    /// The names of the layouts that the desks in other windows show.
    pub(crate) fn shown_layout_renamed(&mut self, id: i64, name: &str) {
        for w in self.windows.iter_mut().filter(|w| w.live.layout_id == id) {
            w.live.layout_name = name.to_string();
        }
    }

    /// The workspaces of desk `k`, on screen in another window, and the
    /// charts it shows.
    pub(super) fn window_row(&mut self, k: usize) -> Option<(&mut Workspaces, super::reach::Row)> {
        let l = &mut self.windows.iter_mut().find(|w| w.live.current == k)?.live;
        let now = super::reach::shown(&l.chart, &l.slots, l.active);
        Some((&mut l.ws, now))
    }

    /// A desk no window shows, for the main one to go to.
    fn free(&self) -> Option<usize> {
        (0..self.list.len()).find(|k| self.on_screen().all(|(_, c)| c != *k))
    }

    /// Whether desk `k` can have a window of its own: the main one is never
    /// left without a desk.
    pub(super) fn may_have_window(&self, k: usize) -> bool {
        !self.in_a_window(k) && (k != self.main_shows() || self.free().is_some())
    }

    /// That window is open (none: the main one).
    pub(super) fn has_window(&self, who: Option<u64>) -> bool {
        who.is_none() || self.windows.iter().any(|w| Some(w.at.key) == who)
    }

    /// Something about that desk is still to be done (`Ask`).
    pub(super) fn asked_about(&self, desk: u64) -> bool {
        (self.asked.iter()).any(|x| matches!(x, Ask::Open(id) | Ask::Delete(id) if *id == desk))
    }

    /// The window last worked in, if it's still there.
    pub(super) fn front_window(&self) -> Option<u64> {
        self.front.filter(|k| self.has_window(Some(*k)))
    }

    /// The main window was clicked.
    pub(crate) fn main_in_front(&mut self) {
        self.front = None;
    }

    fn viewport(who: Option<u64>) -> ViewportId {
        who.map_or(ViewportId::ROOT, |key| ViewportId::from_hash_of(("desk-window", key)))
    }

    pub(super) fn to_save(&self, layout: &Arrangement) -> Saved {
        let main = self.main_shows();
        let windows = self.windows.iter().filter_map(|w| {
            // (Swapped in, its state is `App`'s.)
            let (k, layout) = if self.who == Some(w.at.key) {
                (self.current, layout)
            } else {
                let it = self.windows.iter().find(|x| x.live.who == Some(w.at.key))?;
                (it.live.current, &it.live.layout)
            };
            Some(SavedWindow {
                desk: self.list.get(k)?.id,
                rect: w.at.rect,
                maximized: w.at.maximized,
                layout: Some(layout.clone()),
            })
        });
        Saved {
            current: self.list.get(main).map_or(MAIN, |d| d.id),
            windows: windows.collect(),
            list: self.list.clone(),
        }
    }
}

impl App {
    /// Runs `f` with window `k`'s desk in place of the one that's there. A
    /// panic inside still puts everything back before it carries on up.
    pub(super) fn with_desk<R>(&mut self, k: usize, f: impl FnOnce(&mut App) -> R) -> R {
        self.swap_desk(k);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self)));
        self.swap_desk(k);
        r.unwrap_or_else(|p| std::panic::resume_unwind(p))
    }

    /// The other window that has desk `k` on screen, for `with_desk`.
    pub(super) fn window_with(&self, k: usize) -> Option<usize> {
        self.desks.windows.iter().position(|w| w.shows(k))
    }

    fn swap_desk(&mut self, k: usize) {
        // Out of the list only for the swap: `charts` finds what was swapped
        // out there while `f` runs.
        let mut w = self.desks.windows.remove(k);
        w.live.swap(self);
        self.desks.windows.insert(k, w);
    }

    /// Runs `f` for every desk on screen, this one first.
    pub(crate) fn each_desk(&mut self, mut f: impl FnMut(&mut App)) {
        f(self);
        for k in 0..self.desks.windows.len() {
            self.with_desk(k, &mut f);
        }
    }

    /// Runs `f` on every chart on screen, in every window.
    pub(crate) fn all_charts(&mut self, mut f: impl FnMut(&mut App)) {
        self.each_desk(|a| a.each_chart(&mut f));
    }

    /// Runs `f` with the desk last worked on: what the agent's tools act on.
    pub(crate) fn with_front(&mut self, f: impl FnOnce(&mut App)) {
        let front = self.desks.front;
        match self.desks.windows.iter().position(|w| Some(w.at.key) == front) {
            Some(k) => {
                // (Its cursor is only drawn in the main window.)
                let anim = std::mem::take(&mut self.agent_anim);
                self.with_desk(k, f);
                self.agent_anim = anim;
            }
            None => f(self),
        }
    }

    /// Runs `f` with the desk of window `who` (none: the main one's).
    pub(crate) fn in_window<R>(&mut self, who: Option<u64>, f: impl FnOnce(&mut App) -> R) -> R {
        // (Its state is with the window it was swapped for.)
        let there = self.desks.windows.iter().position(|w| w.live.who == who);
        match there.filter(|_| self.desks.who != who) {
            Some(k) => {
                let anim = std::mem::take(&mut self.agent_anim);
                let r = self.with_desk(k, f);
                self.agent_anim = anim;
                r
            }
            None => f(self),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_window<R>(&mut self, k: usize, f: impl FnOnce(&mut App) -> R) -> R {
        self.with_desk(k, f)
    }

    #[cfg(test)]
    pub(super) fn close_window(&mut self, k: usize) -> bool {
        self.close_desk_window(k)
    }

    // ------------------------------------------------- opening, closing

    /// Desk `k` gets a window of its own. The one it's in now takes another.
    pub(crate) fn open_desk_window(&mut self, k: usize) {
        let Some(id) = self.desks.list.get(k).map(|d| d.id) else {
            return;
        };
        if self.desks.who.is_some() {
            self.desks.asked.push(Ask::Open(id));
            return;
        }
        if self.desks.in_a_window(k) {
            return self.show_window_of(k);
        }
        if !self.desks.may_have_window(k) {
            return;
        }
        self.add_desk_window(k, None);
        self.save_desks();
    }

    fn add_desk_window(&mut self, k: usize, saved: Option<&SavedWindow>) {
        let key = crate::chart::new_session_id();
        self.desks.opened += 1;
        let mut live = Box::new(Live::blank(self, key, self.desks.opened));
        if let Some(l) = saved.and_then(|s| s.layout.clone()) {
            live.layout = l;
        }
        let (rect, maximized) = saved.map_or((None, false), |s| (s.rect, s.maximized));
        let at = ChartWindow {
            key,
            rect,
            maximized,
            opened: (rect, maximized),
            bars: Default::default(),
        };
        self.desks.windows.push(DeskWindow { at, live });
        let last = self.desks.windows.len() - 1;
        if k != self.desks.current {
            // Back after a restart, it has the chat it had; a new one goes on
            // with the one that's open.
            let chat = saved.and_then(|_| self.parked_row(k)?.chat());
            self.with_desk(last, |a| {
                a.bring_desk(k);
                if let Some(id) = chat {
                    a.claude.show_chat(id);
                }
            });
            return;
        }
        // The one on screen goes over as it is, live, and another takes its
        // place here (`may_have_window`: there is one).
        let next = self.desks.free().unwrap_or(0);
        self.close_menus();
        self.swap_desk(last);
        self.desks.who = None;
        self.desks.windows[last].live.who = Some(key);
        self.bring_desk(next);
    }

    /// The windows open when Opentern last closed.
    pub(crate) fn restore_desk_windows(&mut self) {
        for s in std::mem::take(&mut self.desks.to_open) {
            let k = self.desks.list.iter().position(|d| d.id == s.desk);
            if let Some(k) = k.filter(|k| self.desks.on_screen().all(|(_, c)| c != *k)) {
                self.add_desk_window(k, Some(&s));
            }
        }
    }

    /// Closes window `k`, keeping its desk. False when something on it
    /// couldn't be saved: it stays open.
    fn close_desk_window(&mut self, k: usize) -> bool {
        let left = self.with_desk(k, |a| {
            if !a.leave_desk() {
                return false;
            }
            a.each_chart(App::close_chart_data);
            a.show_files(&[], None);
            true
        });
        if left {
            let w = self.desks.windows.remove(k);
            if self.desks.front == Some(w.at.key) {
                self.desks.front = None;
            }
            self.multi.overlay_in = ViewportId::ROOT;
            self.save_desks();
        }
        left
    }

    /// Brings the window that shows desk `k` forward.
    pub(super) fn show_window_of(&mut self, k: usize) {
        let Some((who, _)) = self.desks.on_screen().find(|(_, c)| *c == k) else {
            return;
        };
        let vp = Desks::viewport(who);
        for c in [ViewportCommand::Minimized(false), ViewportCommand::Focus] {
            self.egui_ctx.send_viewport_cmd_to(vp, c);
        }
        self.desks.front = who;
    }

    /// Takes a desk away, off the screen first. Its saved layouts go to the
    /// main one.
    pub(crate) fn delete_desk(&mut self, k: usize) {
        let Some(id) = self.desks.list.get(k).map(|d| d.id).filter(|id| *id != MAIN) else {
            return;
        };
        if self.desks.who.is_some() {
            self.desks.asked.push(Ask::Delete(id));
            return;
        }
        let window = |a: &App, k: usize| a.desks.windows.iter().position(|w| w.live.current == k);
        if window(self, k).is_some_and(|w| !self.close_desk_window(w)) {
            return;
        }
        if k == self.desks.current {
            // To one no window has, or the main desk back from its window.
            let next = self.desks.free().unwrap_or(0);
            if window(self, next).is_some_and(|w| !self.close_desk_window(w)) {
                return;
            }
            self.switch_desk(next);
            if self.desks.current != next {
                return;
            }
        }
        self.desks.list.remove(k);
        let fix = |at: &mut usize| *at -= usize::from(*at > k);
        fix(&mut self.desks.current);
        self.desks.windows.iter_mut().for_each(|w| fix(&mut w.live.current));
        let here = self.desks.build.as_mut();
        let away = self.desks.windows.iter_mut().filter_map(|w| w.live.build.as_mut());
        here.into_iter().chain(away).for_each(|b| b.desk_gone(k));
        self.desks.parked.remove(&id);
        self.save_value(&Desks::key_of(id), "");
        self.save_desks();
    }

    // ------------------------------------------------------ every frame

    /// What isn't drawing, for the desks in other windows (`run_logic`).
    pub(crate) fn poll_desk_windows(&mut self, ctx: &egui::Context) {
        for ask in std::mem::take(&mut self.desks.asked) {
            let (Ask::Open(id) | Ask::Delete(id)) = ask;
            let Some(k) = self.desks.list.iter().position(|d| d.id == id) else {
                continue;
            };
            match ask {
                Ask::Open(_) => self.open_desk_window(k),
                Ask::Delete(_) => self.delete_desk(k),
            }
        }
        for k in 0..self.desks.windows.len() {
            let vp = Desks::viewport(Some(self.desks.windows[k].at.key));
            let pass = ctx.cumulative_pass_nr_for(vp);
            self.with_desk(k, |a| {
                a.autosave_files(ctx);
                a.poll_debugger(pass);
                a.poll_scripts();
                a.refresh_strategies();
                a.dom_tick();
                a.paper_lines();
                a.alert_lines();
                a.poll_other_charts();
                a.autosave(false);
                a.save_drawings(false);
            });
        }
        if self.desks.moved.is_some_and(|t| t.elapsed() > Duration::from_secs(1)) {
            self.desks.moved = None;
            self.save_desks();
        }
    }

    /// Every desk window's frame (in tests, inside the main one).
    pub(crate) fn desk_windows(&mut self, ctx: &egui::Context) {
        let mut close = Vec::new();
        for k in 0..self.desks.windows.len() {
            let w = &self.desks.windows[k];
            let vp = Desks::viewport(Some(w.at.key));
            let title = self.desks.list[w.live.current].title();
            let builder = builder(&w.at, title, self.own_titlebar);
            let closed = ctx.show_viewport_immediate(vp, builder, |ui, _class| {
                let closed = self.with_desk(k, |a| a.desk_window(ui, vp));
                let at = &mut self.desks.windows[k].at;
                let was = (at.rect, at.maximized);
                (at.rect, at.maximized) = ui.input(|i| crate::windows::kept(i.viewport(), was));
                if (at.rect, at.maximized) != was {
                    self.desks.moved = Some(Instant::now());
                }
                closed
            });
            if closed {
                close.push(k);
            }
        }
        for k in close.into_iter().rev() {
            self.close_desk_window(k);
        }
    }

    /// One window's frame, its desk swapped in. Whether it's to close.
    fn desk_window(&mut self, ui: &mut egui::Ui, vp: ViewportId) -> bool {
        let ctx = ui.ctx().clone();
        let bg = self.t().sidebar;
        ui.painter().rect_filled(ui.max_rect(), egui::CornerRadius::ZERO, bg);
        if ui.input(|i| i.pointer.any_pressed()) {
            self.desks.front = self.desks.who;
        }
        let had = self.overlay_open();
        self.shortcuts(&ctx);
        self.shell(ui);
        self.typing_last = ctx.egui_wants_keyboard_input();
        if !had && self.overlay_open() {
            self.multi.overlay_in = vp;
        }
        if !self.active_in_window() {
            self.drawing_bar(&ctx);
        }
        self.favorite_toolbar(&ctx);
        self.tools_pen(&ctx);
        if self.overlays_here(vp) {
            self.overlays(&ctx);
        }
        self.poll_snapshot(&ctx);
        self.chart_windows(&ctx);
        self.theme.finish(&ctx);
        if self.own_titlebar {
            crate::titlebar::resize_edges(&ctx);
        }
        ui.input(|i| i.viewport().close_requested())
    }
}

/// The window's builder: where it opened, never where it is now
/// (`ChartWindow::opened`), with our own title bar where the main one has it.
fn builder(w: &ChartWindow, title: String, own_titlebar: bool) -> ViewportBuilder {
    let b = crate::windows::builder(w, title).with_min_inner_size(LEAST);
    let b = if w.opened.0.is_none() {
        b.with_inner_size([1280.0, 800.0])
    } else {
        b
    };
    b.with_decorations(!own_titlebar)
}
