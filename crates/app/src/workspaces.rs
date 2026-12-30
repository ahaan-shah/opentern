//! Workspaces: the row of numbered pills above the top bar, like a
//! browser's tabs. Each has one named layout open (its grid, indicators and
//! drawings; several may have the same one, each on its own symbols:
//! `looking.rs`), and the layout menu works on the shown one.
//! Only the shown one is live; the others are kept as their state
//! (`LayoutState`) until they're shown again, so ten or more stay cheap.
//! The row itself (each workspace's name and layout) is saved apart, under
//! `ROWS_KEY`. Layouts saved before this held every workspace at once
//! (`LayoutSet`); `migrate` splits them into a layout each.

use crate::app::App;
use crate::i18n::tr;
use crate::icons::ph;
use crate::keys::Action;
use crate::looking::Looking;
use crate::multi::{Grid, LayoutState};
use crate::saving::Unsaved;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets as w;
use crate::work::Work;
use egui::{Align2, CornerRadius, Sense, Stroke, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};

/// The row's height.
pub const BAR_H: f32 = 30.0;

/// How many closed workspaces Ctrl+Shift+T can bring back.
const KEEP_CLOSED: usize = 10;

/// One workspace. The shown one's charts are live in `App` (`saved` is
/// none, and its layout is `App::layout_id`/`layout_name`); the others
/// wait as their state, unsaved changes and all.
#[derive(Default)]
pub struct Ws {
    /// A name the person gave it; none follows its main chart's symbol.
    pub name: Option<String>,
    pub saved: Option<LayoutState>,
    /// The layout it has open (kept up to date only while it isn't shown).
    pub layout_id: i64,
    pub layout_name: String,
    /// How its layout was when opened or last saved (`App::layout_clean`).
    pub clean: Option<serde_json::Value>,
    /// The files and the chat it has open (while it isn't shown). None, as
    /// saved before 0.4: it leaves the panels as they are.
    pub work: Option<Work>,
}

/// Settings key: the row of workspaces (`Rows`).
pub const ROWS_KEY: &str = "workspaces";

/// The row as saved: each workspace's name and layout, and the shown one.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Rows {
    pub current: usize,
    pub list: Vec<Row>,
    /// `Workspaces::last_layout`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_layout: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Row {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its layout's id, or `UNTITLED`.
    pub layout: i64,
    /// An Untitled workspace's charts (kept with the row: no layout holds
    /// them).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<LayoutState>,
    /// What it's looking at on its layout. None, as saved before 0.4.1: what
    /// the layout was last saved with.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::saving::if_it_reads"
    )]
    pub view: Option<Looking>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::saving::if_it_reads"
    )]
    pub work: Option<Work>,
}

/// The layout id of a workspace's throwaway Untitled layout: never saved
/// as a layout, kept only with its workspace (no store id is 0).
pub const UNTITLED: i64 = 0;

/// A saved layout's charts: an old layout with several workspaces gives
/// the one it showed.
pub fn parse_layout(json: &str) -> Option<LayoutState> {
    let mut set = LayoutSet::parse(json)?;
    let k = set.current.min(set.workspaces.len() - 1);
    Some(set.workspaces.swap_remove(k).layout)
}

/// Splits layouts saved with several workspaces into a layout each (the
/// shown one keeps its name; the others are named after their workspace,
/// or "<layout> 2", "<layout> 3"…) and returns the row the layout last
/// open had, as workspaces now. Run once, while there's no saved row.
pub fn migrate(store: &mut opentern_core::Store, open: i64) -> Option<Rows> {
    let layouts: Vec<(i64, String)> = store.layouts().iter().map(|l| (l.id, l.name.clone())).collect();
    let mut rows = None;
    for (id, name) in layouts {
        let Some(set) = store.layout_json(id).ok().flatten().and_then(|j| LayoutSet::parse(&j)) else {
            continue;
        };
        let current = set.current.min(set.workspaces.len() - 1);
        let mut list = Vec::new();
        for (k, w) in set.workspaces.into_iter().enumerate() {
            let json = serde_json::to_string(&w.layout).unwrap_or_default();
            let layout = if k == current {
                let _ = store.save_layout(id, &name, &json);
                id
            } else {
                let own = w.name.clone().unwrap_or_else(|| format!("{name} {}", k + 1));
                match store.create_layout(&own, &json) {
                    Ok(new) => new,
                    Err(_) => continue,
                }
            };
            list.push(Row {
                name: w.name,
                layout,
                state: None,
                view: None,
                work: None,
            });
        }
        if id == open {
            let current = list.iter().position(|r| r.layout == id).unwrap_or(0);
            rows = Some(Rows {
                current,
                list,
                last_layout: None,
            });
        }
    }
    rows
}

pub struct Workspaces {
    pub list: Vec<Ws>,
    pub current: usize,
    /// Bumped on any change worth saving (switch, add, close, rename, move).
    pub changed: u64,
    /// The saved layout last shown in it: what a new workspace opens on,
    /// also from an Untitled one.
    pub(crate) last_layout: Option<i64>,
    /// Closed ones, newest last, with where they were.
    closed: Vec<(usize, Ws)>,
    /// The pill being renamed, and its text so far.
    renaming: Option<(usize, String)>,
    /// The pill being dragged to a new place.
    dragging: Option<usize>,
    /// `changed` as the row was last saved (`save_rows`), and the shown
    /// one's files and chat then.
    rows_saved: u64,
    work_saved: Option<Work>,
    /// When a panel's view changed, not saved yet.
    panels_since: Option<std::time::Instant>,
    /// Scroll the shown pill into sight (after a switch).
    reveal: bool,
    /// The row's rect as last drawn: a watchlist symbol dropped there
    /// opens in a new workspace.
    pub(crate) bar: egui::Rect,
    /// The ticker of a watchlist symbol dragged over the row, and the pass
    /// it was seen in: the row shows the workspace it would open.
    pub(crate) incoming: Option<(String, u64)>,
}

impl Default for Workspaces {
    fn default() -> Self {
        Workspaces {
            list: vec![Ws::default()],
            current: 0,
            changed: 0,
            last_layout: None,
            closed: Vec::new(),
            renaming: None,
            dragging: None,
            rows_saved: 0,
            work_saved: None,
            panels_since: None,
            reveal: true,
            bar: egui::Rect::NOTHING,
            incoming: None,
        }
    }
}

impl Workspaces {
    /// A row of one Untitled workspace holding `state`, not shown yet.
    pub(crate) fn untitled(state: LayoutState) -> Workspaces {
        let mut row = Workspaces::default();
        row.list[0].saved = Some(state);
        row.list[0].layout_name = tr("Untitled").to_string();
        row
    }

    /// The chat that was open with it (`Work::chat`).
    pub(crate) fn chat(&self) -> Option<u64> {
        self.list.get(self.current)?.work.as_ref()?.chat
    }

    /// Layout `id` was deleted: the workspaces closed with it reopen with
    /// their charts as Untitled ones.
    pub(crate) fn layout_gone(&mut self, id: i64) {
        self.last_layout = self.last_layout.filter(|l| *l != id);
        for (_, w) in self.closed.iter_mut().filter(|(_, w)| w.layout_id == id) {
            w.layout_id = UNTITLED;
            w.layout_name = tr("Untitled").to_string();
            w.clean = None;
        }
    }

    /// Every workspace, the closed ones too.
    pub(crate) fn all_mut(&mut self) -> impl Iterator<Item = &mut Ws> {
        self.list.iter_mut().chain(self.closed.iter_mut().map(|(_, w)| w))
    }
}

/// A named layout as saved: its workspaces and the one that was shown.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayoutSet {
    pub version: u32,
    #[serde(default)]
    pub current: usize,
    pub workspaces: Vec<SavedWs>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedWs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub layout: LayoutState,
}

impl LayoutSet {
    /// Reads a saved layout, including ones from before workspaces (a
    /// single `LayoutState`, or older still a single chart): one workspace.
    pub fn parse(json: &str) -> Option<LayoutSet> {
        if let Ok(s) = serde_json::from_str::<LayoutSet>(json)
            && !s.workspaces.is_empty()
        {
            return Some(s);
        }
        LayoutState::parse(json).map(LayoutSet::one)
    }

    pub fn one(layout: LayoutState) -> LayoutSet {
        LayoutSet {
            version: 3,
            current: 0,
            workspaces: vec![SavedWs { name: None, layout }],
        }
    }
}

impl App {
    /// The row as it should be saved.
    pub(crate) fn rows(&self) -> Rows {
        let mut now = Some(self.layout_state());
        let list = self
            .ws
            .list
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let shown = i == self.ws.current;
                let layout = if shown { self.layout_id } else { w.layout_id };
                let charts = if shown { now.take() } else { w.saved.clone() };
                let (state, view) = match layout {
                    UNTITLED => (charts, None),
                    _ => (None, charts.as_ref().map(Looking::of)),
                };
                Row {
                    name: w.name.clone(),
                    layout,
                    state,
                    view,
                    work: if shown { Some(self.work_now()) } else { w.work.clone() },
                }
            })
            .collect();
        Rows {
            current: self.ws.current,
            list,
            last_layout: self.last_layout(),
        }
    }

    /// Saves the row when it changed, or `force` (its charts changed: what
    /// it's looking at is kept with it). Whatever Autosave says.
    pub(crate) fn save_rows(&mut self, force: bool) {
        // One that failed is tried again by `retry_saves`, not every frame.
        let work = self.work_now();
        if self.ws.work_saved.is_none() && work.is_clean() {
            // Nothing was opened yet, so there's nothing to keep.
            self.ws.work_saved = Some(work.clone());
        }
        let same_work = self.ws.work_saved.as_ref() == Some(&work);
        let same = self.ws.changed == self.ws.rows_saved && same_work;
        // A panel's view can change every frame (a slider): not more than
        // about once a second.
        let files = |w: &Work| (w.files.clone(), w.file.clone(), w.chat);
        if !same
            && !force
            && self.ws.changed == self.ws.rows_saved
            && self.ws.work_saved.as_ref().is_some_and(|w| files(w) == files(&work))
        {
            const EVERY: std::time::Duration = std::time::Duration::from_millis(800);
            let since = self.ws.panels_since.get_or_insert_with(std::time::Instant::now);
            if since.elapsed() < EVERY {
                self.egui_ctx.request_repaint_after(EVERY);
                return;
            }
        }
        self.ws.panels_since = None;
        if !force && (same || self.is_unsaved(Unsaved::Rows)) {
            return;
        }
        if let Ok(j) = serde_json::to_string(&self.rows()) {
            let key = self.desks.rows_key();
            let result = self.store.set_value(&key, &j);
            if !self.saving(Unsaved::Rows, result.map_err(|e| e.to_string())) {
                return;
            }
            if self.desks.who.is_none() {
                self.save_value("layout_id", &self.layout_id.to_string());
            }
        }
        self.ws.rows_saved = self.ws.changed;
        self.ws.work_saved = Some(work);
    }

    /// An import's layout is the one to look at: in the row, and shown.
    pub(crate) fn with_layout(mut rows: Rows, layout: i64) -> Rows {
        let at = rows.list.iter().position(|r| r.layout == layout);
        rows.current = at.unwrap_or_else(|| {
            rows.list.push(Row {
                name: None,
                layout,
                state: None,
                view: None,
                work: None,
            });
            rows.list.len() - 1
        });
        // On the file's symbols.
        rows.list[rows.current].view = None;
        rows
    }

    /// Puts the saved row on screen: each workspace's layout, the shown
    /// one live. Workspaces whose layout is gone are left out; false when
    /// none is left.
    pub(crate) fn install_rows(&mut self, rows: Rows) -> bool {
        let Some(row) = self.read_rows(rows) else { return false };
        let chat = row.chat();
        self.show_row(row);
        if let Some(id) = chat {
            self.claude.show_chat(id);
        }
        true
    }

    /// A saved row, none of it shown yet. None when no layout of it is left.
    /// Says which ones can't be read, so call it once for a row.
    pub(crate) fn read_rows(&mut self, rows: Rows) -> Option<Workspaces> {
        let mut current = rows.current;
        let last_layout = rows.last_layout;
        let mut list: Vec<Ws> = Vec::new();
        let mut unreadable = Vec::new();
        for (k, r) in rows.list.into_iter().enumerate() {
            if r.layout == UNTITLED {
                list.push(Ws {
                    name: r.name,
                    saved: Some(r.state.unwrap_or_else(|| self.blank_state())),
                    layout_id: UNTITLED,
                    layout_name: tr("Untitled").to_string(),
                    clean: None,
                    work: r.work,
                });
                continue;
            }
            let info = self.store.layouts().iter().find(|l| l.id == r.layout).cloned();
            let state = self
                .store
                .layout_json(r.layout)
                .ok()
                .flatten()
                .and_then(|j| parse_layout(&j));
            match (info, state) {
                (Some(info), Some(mut state)) => {
                    if let Some(view) = r.view {
                        view.put_on(&mut state);
                    }
                    list.push(Ws {
                        name: r.name,
                        saved: Some(state),
                        layout_id: info.id,
                        layout_name: info.name,
                        clean: None,
                        work: r.work,
                    });
                }
                (info, _) => {
                    unreadable.extend(info.map(|l| l.name).filter(|n| !unreadable.contains(n)));
                    if k < rows.current {
                        current = current.saturating_sub(1);
                    }
                }
            }
        }
        for name in unreadable {
            self.unreadable_layout(&name);
        }
        if list.is_empty() {
            return None;
        }
        Some(Workspaces {
            current: current.min(list.len() - 1),
            list,
            last_layout,
            ..Workspaces::default()
        })
    }

    /// Takes the whole row off the screen, the shown workspace as its state
    /// like the rest (another desk's row comes next).
    pub(crate) fn park_row(&mut self) -> Workspaces {
        self.share_layout(false);
        let state = self.layout_state();
        let clean = self.layout_clean.take();
        let work = self.work_now();
        self.nothing_unsaved(Unsaved::Layout);
        let w = &mut self.ws.list[self.ws.current];
        w.saved = Some(state);
        w.clean = clean;
        w.layout_id = self.layout_id;
        w.layout_name = self.layout_name.clone();
        w.work = Some(work);
        // The count goes on, so what comes next is seen as a change.
        let next = Workspaces {
            changed: self.ws.changed + 1,
            ..Workspaces::default()
        };
        std::mem::replace(&mut self.ws, next)
    }

    /// Puts a row that was parked back, its shown workspace live.
    pub(crate) fn show_row(&mut self, mut row: Workspaces) {
        let k = row.current;
        let shown = row.list[k].saved.take();
        let clean = row.list[k].clean.take();
        let work = row.list[k].work.take();
        self.layout_id = row.list[k].layout_id;
        self.layout_name = row.list[k].layout_name.clone();
        row.changed = self.ws.changed.max(row.changed) + 1;
        row.renaming = None;
        row.dragging = None;
        row.reveal = true;
        self.ws = row;
        if let Some(l) = shown {
            self.install_layout(l);
        }
        match clean {
            Some(c) => self.layout_clean = Some(c),
            None => self.mark_clean(),
        }
        if let Some(w) = work {
            self.show_work(&w);
        }
    }

    /// The charts on screen stay as they are, live, as the Untitled layout
    /// of a new row's one workspace (a new desk's). They're new charts: the
    /// row that was parked has the ones they were.
    pub(crate) fn keep_charts_as_untitled(&mut self) {
        self.layout_id = UNTITLED;
        self.layout_name = tr("Untitled").to_string();
        self.each_chart(|a| a.chart.key = crate::chart::new_session_id());
        self.multi.dormant.iter_mut().flatten().for_each(|c| c.key = 0);
        self.ws.changed += 1;
        self.mark_clean();
    }

    /// A new layout in the store holding `state`; its id and name. None
    /// (and the user is told) when it couldn't be saved.
    pub(crate) fn create_layout_with(&mut self, name: String, state: &LayoutState) -> Option<(i64, String)> {
        let json = serde_json::to_string(state).unwrap_or_default();
        match self.store.create_layout(&name, &json) {
            Ok(id) => {
                self.layout_made(id);
                Some((id, name))
            }
            Err(e) => {
                self.couldnt_save(e);
                None
            }
        }
    }

    /// The workspaces that have layout `id` open, counted from 1 (never an
    /// Untitled one's).
    pub(crate) fn workspaces_with(&self, id: i64) -> Vec<usize> {
        let layout = |i: usize| match i == self.ws.current {
            true => self.layout_id,
            false => self.ws.list[i].layout_id,
        };
        let all = (0..self.ws.list.len()).filter(|i| id != UNTITLED && layout(*i) == id);
        all.map(|i| i + 1).collect()
    }

    /// Shows workspace `i`: the shown one is kept as its saved state and
    /// closed (nothing of it streams), `i`'s charts open.
    pub fn switch_workspace(&mut self, i: usize) {
        let cur = self.ws.current;
        if i == cur || i >= self.ws.list.len() {
            return;
        }
        if self.ws.list[i].saved.is_none() {
            return;
        }
        self.chart_ui.draw.cancel();
        self.study_menu = None;
        self.compare_menu = None;
        self.price_menu = None;
        self.alert_menu = None;
        self.chart_menu = None;
        self.drawing_menu = None;
        self.layout.overview = false;
        // Its charts stay in memory: saved from there if that failed.
        if !self.save_if_auto() {
            self.later(Unsaved::OtherLayouts);
        }
        self.nothing_unsaved(Unsaved::Layout);
        self.share_layout(false);
        let Some(next) = self.ws.list[i].saved.take() else {
            return;
        };
        let state = self.layout_state();
        let clean = self.layout_clean.take();
        let work = self.work_now();
        let leaving = &mut self.ws.list[cur];
        leaving.work = Some(work);
        leaving.saved = Some(state);
        leaving.clean = clean;
        leaving.layout_id = self.layout_id;
        leaving.layout_name = self.layout_name.clone();
        self.layout_id = self.ws.list[i].layout_id;
        self.layout_name = self.ws.list[i].layout_name.clone();
        self.ws.current = i;
        self.ws.renaming = None;
        self.ws.reveal = true;
        self.install_layout(next);
        match self.ws.list[i].clean.take() {
            Some(c) => self.layout_clean = Some(c),
            None => self.mark_clean(),
        }
        if let Some(w) = self.ws.list[i].work.take() {
            self.show_work(&w);
        }
        self.ws.changed += 1;
    }

    /// Ctrl+Tab / Ctrl+Shift+Tab: the next or previous one, round the row.
    pub fn step_workspace(&mut self, by: i32) {
        let n = self.ws.list.len() as i32;
        if n > 1 {
            self.switch_workspace((self.ws.current as i32 + by).rem_euclid(n) as usize);
        }
    }

    /// Ctrl+T: a new workspace at the end of the row, for whatever the desk
    /// is for: the layout last used, on the symbols it was last on, with the
    /// files there were (the maintainer, 26 Dec 2026, issue #168; New layout
    /// makes it a blank chart), or on a desk without charts, no files open
    /// yet. The chat stays. A desk with no saved layout gives a blank chart.
    pub fn new_workspace(&mut self) {
        let last = self.last_layout().filter(|_| self.desk_has_charts());
        match last.and_then(|id| self.another_on(id)) {
            Some(w) => self.add_workspace_with(w),
            None => self.add_blank_workspace(),
        }
    }

    /// The saved layout last used on this desk: the one shown, else the one
    /// before it, else (a row saved before this was kept) the last changed.
    fn last_layout(&self) -> Option<i64> {
        let all = self.store.layouts();
        let there = |id: &i64| all.iter().any(|l| l.id == *id);
        let shown = (!self.untitled()).then_some(self.layout_id);
        shown.or(self.ws.last_layout).filter(there).or_else(|| {
            let here = self.layouts_here();
            here.iter().max_by_key(|l| l.updated).map(|l| l.id)
        })
    }

    /// One more workspace on saved layout `id`, as it is now where it's open
    /// (unsaved changes too), else as it was saved. None: it can't be read.
    fn another_on(&self, id: i64) -> Option<Ws> {
        let layout_name = self.store.layouts().iter().find(|l| l.id == id)?.name.clone();
        let saved = || parse_layout(&self.store.layout_json(id).ok().flatten()?);
        let (state, clean) = if id == self.layout_id {
            (self.layout_state().for_another(), self.layout_clean.clone())
        } else if let Some(l) = self.layout_open_elsewhere(id) {
            (l, saved().map(|s| crate::layouts::comparable(&s)))
        } else {
            (saved()?.for_another(), None)
        };
        Some(Ws {
            name: None,
            saved: Some(state),
            layout_id: id,
            layout_name,
            clean,
            work: Some(self.work_now()),
        })
    }

    /// A new workspace at the end of the row with `symbol`'s chart (a
    /// watchlist row's Open in new workspace, an alert's chart), on the
    /// layout last used; the one shown before keeps its charts.
    pub fn open_in_new_workspace(&mut self, symbol: opentern_core::Symbol) {
        self.new_workspace();
        self.open_symbol_synced(symbol);
        self.show_chart();
    }

    /// Adds and shows a workspace with the throwaway Untitled layout.
    pub(crate) fn add_blank_workspace(&mut self) {
        let mut layout = self.blank_state();
        // (The panels stay as they are: from here on they're its own.)
        let mut work = Work {
            panels: self.work_now().panels,
            ..Work::default()
        };
        if self.desk_has_charts() {
            work = self.work_now();
        } else {
            // Out of sight, scripts still run on a market.
            layout
                .charts
                .iter_mut()
                .for_each(|c| c.symbol = self.chart.symbol.clone());
        }
        self.insert_workspace(
            self.ws.list.len(),
            Ws {
                name: None,
                saved: Some(layout),
                layout_id: UNTITLED,
                layout_name: tr("Untitled").to_string(),
                clean: None,
                work: Some(work),
            },
        );
    }

    /// An Untitled layout's charts: one blank chart on the active chart's
    /// interval, in the app's chart look (Settings → Chart), with no
    /// indicators and no drawings.
    pub(crate) fn blank_state(&self) -> LayoutState {
        let mut c = crate::chart::Chart::new(0, opentern_core::Symbol::bare(""), self.chart.tf);
        if let Some(s) = self.app_chart_look() {
            c.style = s;
            c.apply_timezone();
        }
        c.ext = self.app_chart_ext();
        LayoutState {
            version: 2,
            grid: Grid::One,
            sync: Default::default(),
            active: 0,
            cells: None,
            charts: vec![c.state()],
            windows: Vec::new(),
            drawings: Some(Default::default()),
        }
    }

    /// Another workspace like `i`, right after it, on the same layout (an
    /// Untitled one's charts are copied: it's only ever one workspace's).
    pub fn duplicate_workspace(&mut self, i: usize) {
        let layout = match self.ws.list.get(i) {
            Some(w) if i != self.ws.current => w.saved.clone(),
            Some(_) => Some(self.layout_state()),
            None => None,
        };
        let (layout_id, layout_name) = match self.ws.list.get(i) {
            Some(w) if i != self.ws.current => (w.layout_id, w.layout_name.clone()),
            _ => (self.layout_id, self.layout_name.clone()),
        };
        let clean = match self.ws.list.get(i) {
            Some(w) if i != self.ws.current => w.clean.clone(),
            _ => self.layout_clean.clone(),
        };
        let name = self.ws.list.get(i).and_then(|w| w.name.clone());
        let work = match self.ws.list.get(i) {
            Some(w) if i != self.ws.current => w.work.clone(),
            _ => Some(self.work_now()),
        };
        if let Some(mut layout) = layout {
            // New charts, not the same ones twice.
            layout.all_charts_mut().for_each(|c| c.key = 0);
            self.insert_workspace(
                i + 1,
                Ws {
                    name,
                    saved: Some(layout),
                    layout_id,
                    layout_name,
                    clean,
                    work,
                },
            );
        }
    }

    /// One more at the end of the row, shown.
    pub(crate) fn add_workspace_with(&mut self, w: Ws) {
        self.insert_workspace(self.ws.list.len(), w);
    }

    fn insert_workspace(&mut self, at: usize, w: Ws) {
        let at = at.min(self.ws.list.len());
        self.ws.list.insert(at, w);
        if at <= self.ws.current {
            self.ws.current += 1;
        }
        self.ws.changed += 1;
        self.switch_workspace(at);
    }

    /// Ctrl+W: closes workspace `i` (not the last one). Closing the shown
    /// one shows its neighbour, the next one first.
    pub fn close_workspace(&mut self, i: usize) {
        let n = self.ws.list.len();
        if n <= 1 || i >= n {
            return;
        }
        if i == self.ws.current {
            self.switch_workspace(if i + 1 < n { i + 1 } else { i - 1 });
        }
        // Not while its layout can't be saved: closing would lose it.
        if self.is_unsaved(Unsaved::OtherLayouts) && self.layout_autosave && !self.save_other_workspaces() {
            return;
        }
        let w = self.ws.list.remove(i);
        if self.ws.current > i {
            self.ws.current -= 1;
        }
        self.ws.closed.push((i, w));
        if self.ws.closed.len() > KEEP_CLOSED {
            self.ws.closed.remove(0);
        }
        self.ws.renaming = None;
        self.ws.changed += 1;
    }

    /// Closes every workspace but `i` (and shows it).
    pub fn close_other_workspaces(&mut self, i: usize) {
        self.switch_workspace(i);
        for k in (0..self.ws.list.len()).rev() {
            if k != self.ws.current {
                self.close_workspace(k);
            }
        }
    }

    /// Ctrl+Shift+T: the last one closed, back where it was.
    pub fn reopen_workspace(&mut self) {
        if let Some((at, w)) = self.ws.closed.pop() {
            self.insert_workspace(at, w);
        }
    }

    /// Opens the name field on workspace `i`'s pill.
    pub fn start_rename(&mut self, i: usize) {
        if i < self.ws.list.len() {
            self.ws.renaming = Some((i, self.ws_title(i)));
        }
    }

    /// Names workspace `i`; an empty name goes back to its symbol.
    pub fn rename_workspace(&mut self, i: usize, name: &str) {
        if let Some(w) = self.ws.list.get_mut(i) {
            let name = name.trim();
            w.name = (!name.is_empty()).then(|| name.to_string());
            self.ws.changed += 1;
        }
    }

    /// Moves workspace `from` to place `to` (dragging a pill).
    pub fn move_workspace(&mut self, from: usize, to: usize) {
        let n = self.ws.list.len();
        if from >= n || to >= n || from == to {
            return;
        }
        let w = self.ws.list.remove(from);
        self.ws.list.insert(to, w);
        let c = self.ws.current;
        self.ws.current = if c == from {
            to
        } else if from < c && to >= c {
            c - 1
        } else if from > c && to <= c {
            c + 1
        } else {
            c
        };
        self.ws.changed += 1;
    }

    /// Workspace `i`'s main chart (the first of its grid, the big one where
    /// there is one): its symbol's ticker and interval.
    fn ws_main(&self, i: usize) -> Option<(String, String)> {
        if i == self.ws.current {
            let c = if self.active == 0 {
                &self.chart
            } else {
                &self.slots.first()?.as_ref()?.chart
            };
            return Some((c.symbol.ticker().to_string(), c.tf.label()));
        }
        let c = self.ws.list.get(i)?.saved.as_ref()?.charts.first()?;
        Some((c.symbol.ticker().to_string(), c.tf.label()))
    }

    /// The chart settings dialog's "Apply to all charts in current
    /// workspace": `style` on every chart of the shown workspace (its grid
    /// and windows).
    pub(crate) fn style_in_workspace(&mut self, style: &crate::chart::style::ChartStyle) {
        self.each_chart(|a| a.set_chart_style(style.clone()));
        // The charts a smaller grid hides are this workspace's too.
        for c in self.multi.hidden() {
            c.style = style.clone();
        }
    }

    /// EXT on or off for every chart of the shown workspace.
    pub(crate) fn ext_in_workspace(&mut self, on: bool) {
        self.each_chart(|a| a.set_ext(on));
        for c in self.multi.hidden() {
            c.ext = on;
        }
    }

    /// Settings → Chart's "Apply to all charts": `style` on every chart of
    /// every workspace. They all follow workspace 1's look again afterwards.
    pub(crate) fn style_everywhere(&mut self, style: &crate::chart::style::ChartStyle) {
        let first = self.ws.current == 0;
        self.each_chart(|a| {
            a.set_chart_style(style.clone());
            a.chart.style_own = false;
            a.chart.style_given = (!first).then(|| style.clone());
        });
        // The charts a smaller grid hides have no live chart behind them.
        for c in self.multi.hidden() {
            c.style = style.clone();
            c.own_style = false;
        }
        let current = self.ws.current;
        for (i, w) in self.ws.list.iter_mut().enumerate() {
            if i == current {
                continue;
            }
            for c in w.saved.iter_mut().flat_map(|s| s.all_charts_mut()) {
                c.style = style.clone();
                c.own_style = false;
            }
        }
        self.ws.changed += 1;
        if self.layout_autosave {
            self.save_other_workspaces();
        }
    }

    /// EXT on or off for every chart of every workspace (Settings → Chart
    /// with "Apply to all charts").
    pub(crate) fn ext_everywhere(&mut self, on: bool) {
        self.each_chart(|a| a.set_ext(on));
        for c in self.multi.hidden() {
            c.ext = on;
        }
        let current = self.ws.current;
        for (i, w) in self.ws.list.iter_mut().enumerate() {
            if i == current {
                continue;
            }
            for c in w.saved.iter_mut().flat_map(|s| s.all_charts_mut()) {
                c.ext = on;
            }
        }
        self.ws.changed += 1;
        if self.layout_autosave {
            self.save_other_workspaces();
        }
    }

    /// On a desk without charts: the file or the chat it has open.
    fn work_title(&self, i: usize) -> Option<String> {
        use crate::shell::{Tab, Widget};
        let work = if i == self.ws.current {
            self.work_now()
        } else {
            self.ws.list.get(i)?.work.clone()?
        };
        let has = |p| self.desk_tree().is_some_and(|n| n.has(p));
        let file = work.file.filter(|_| has(crate::desk::Piece::Tab(Tab::Editor)));
        // (The chat is the window's, whichever workspace is shown.)
        let chat = self.claude.chat_shown();
        let chat = chat.filter(|_| has(crate::desk::Piece::Widget(Widget::Claude)));
        let name = match file {
            Some(f) => self.editor.title_of(&f),
            None => self.claude.title_of(chat?)?.to_string(),
        };
        Some(crate::format::elide(&name, 26))
    }

    /// What its pill says: the name given, else its main chart's symbol
    /// (without charts, its file or chat).
    pub fn ws_title(&self, i: usize) -> String {
        if let Some(n) = self.ws.list.get(i).and_then(|w| w.name.clone()) {
            return n;
        }
        if !self.desk_has_charts() {
            return self.work_title(i).unwrap_or_else(|| tr("New").to_string());
        }
        self.ws_main(i)
            .map(|m| m.0)
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| tr("New").to_string())
    }

    /// The row above the top bar.
    pub(crate) fn workspace_bar(&mut self, ui: &mut Ui, t: &Theme) {
        let n = self.ws.list.len();
        let charts = self.desk_has_charts();
        // The whole row, its side margins too, takes a dropped symbol.
        self.ws.bar = ui.max_rect().expand2(vec2(10.0, 0.0));
        // Set by the watchlist, drawn after this row: last pass's, while
        // the drag goes on.
        let pass = ui.ctx().cumulative_pass_nr();
        let incoming = self
            .ws
            .incoming
            .as_ref()
            .filter(|(_, seen)| seen + 2 >= pass)
            .map(|(s, _)| s.clone());
        // What a press must reach rather than move the window (macOS:
        // the row sits in the titlebar; `titlebar_drag`).
        let mut solid: Vec<egui::Rect> = Vec::new();
        let mut switch = None;
        let mut close = None;
        let mut close_others = None;
        let mut duplicate = None;
        let mut rename = None;
        let mut drop = None;
        let pointer = ui.ctx().pointer_interact_pos();
        let mut centres = Vec::with_capacity(n);
        let mut cur_rect = None;
        // The app's buttons at the right (laid out first, so the pills only
        // get what's left), the pills from the left.
        // Windows and Linux: the row is the title bar (`titlebar.rs`). Its
        // empty part moves the window: laid down first, under the pills.
        let own = self.own_titlebar && crate::titlebar::shown(ui.ctx());
        if own {
            crate::titlebar::drag_area(ui, ui.max_rect(), self.titlebar_drag);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if own {
                crate::titlebar::buttons(ui, t);
                solid.push(ui.min_rect());
            }
            if own {
                w::vdivider(ui, t);
            }
            self.window_buttons(ui, t);
            // Off the main desk: what its rail had.
            if self.desk_tree().is_some() {
                self.desk_side_buttons(ui, t);
            }
            if self.updater.prompt() {
                ui.add_space(4.0);
                self.update_pill(ui, t);
            }
            solid.push(ui.min_rect());
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                // Room for the window buttons (macOS, while windowed).
                ui.add_space(traffic_lights_room(ui.ctx()));
                solid.push(self.desk_button(ui, t));
                solid.extend(self.visit_button(ui, t));
                w::vdivider(ui, t);
                // More pills than room: they scroll sideways (the wheel
                // too), and the shown one is kept in sight.
                let reveal = std::mem::take(&mut self.ws.reveal);
                egui::ScrollArea::horizontal()
                    .id_salt("workspace-pills")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if ui.rect_contains_pointer(ui.clip_rect()) {
                                let dy = ui.input(|i| i.smooth_scroll_delta.y);
                                if dy != 0.0 {
                                    ui.scroll_with_delta(vec2(dy, 0.0));
                                }
                            }
                            for i in 0..n {
                                let title = self.ws_title(i);
                                let on = i == self.ws.current;
                                // Renaming: a field in the pill's place.
                                if let Some((k, text)) = self.ws.renaming.as_mut()
                                    && *k == i
                                {
                                    // The pill as it looks when shown, with a ring while
                                    // it's being edited, and the name editable in place.
                                    let font = theme::medium(12.5);
                                    let tw = ui
                                        .painter()
                                        .layout_no_wrap(text.clone(), font.clone(), t.text)
                                        .size()
                                        .x
                                        .max(48.0);
                                    let (pr, _) = ui.allocate_exact_size(vec2(tw + 41.0, 24.0), Sense::hover());
                                    solid.push(pr.intersect(ui.clip_rect()));
                                    let p = ui.painter();
                                    p.rect_filled(pr, CornerRadius::same(7), t.accent_soft());
                                    p.rect_stroke(
                                        pr,
                                        CornerRadius::same(7),
                                        Stroke::new(1.0, t.accent.gamma_multiply(0.7)),
                                        egui::StrokeKind::Inside,
                                    );
                                    let k = egui::Rect::from_min_size(
                                        pos2(pr.left() + 4.0, pr.center().y - 8.5),
                                        vec2(17.0, 17.0),
                                    );
                                    p.rect_filled(k, CornerRadius::same(5), t.accent);
                                    p.text(
                                        k.center(),
                                        Align2::CENTER_CENTER,
                                        (i + 1).to_string(),
                                        theme::semibold(10.5),
                                        t.on_accent,
                                    );
                                    // One text line tall, centred in the pill like the names.
                                    let line = ui.fonts_mut(|f| f.row_height(&font));
                                    let field = egui::Rect::from_min_max(
                                        pos2(k.right() + 7.0, pr.center().y - line / 2.0),
                                        pos2(pr.right() - 6.0, pr.center().y + line / 2.0),
                                    );
                                    let r = ui.put(
                                        field,
                                        egui::TextEdit::singleline(text)
                                            .font(font)
                                            .frame(egui::Frame::NONE)
                                            .margin(vec2(0.0, 0.0))
                                            .text_color(t.accent)
                                            .desired_width(field.width()),
                                    );
                                    if !r.has_focus() && !r.lost_focus() {
                                        r.request_focus();
                                    }
                                    let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                                    if esc {
                                        self.ws.renaming = None;
                                    } else if r.lost_focus() {
                                        rename = Some((i, text.clone()));
                                    }
                                    centres.push(pr.center().x);
                                    continue;
                                }
                                let font = if on { theme::medium(12.5) } else { theme::regular(12.5) };
                                let text_w = ui
                                    .painter()
                                    .layout_no_wrap(title.clone(), font.clone(), t.text)
                                    .size()
                                    .x;
                                let (r, resp) =
                                    ui.allocate_exact_size(vec2(text_w + 35.0, 24.0), Sense::click_and_drag());
                                solid.push(r.intersect(ui.clip_rect()));
                                crate::claude::cursor::mark(ui, crate::claude::cursor::Spot::Workspace(i), r);
                                if on {
                                    cur_rect = Some(r);
                                }
                                centres.push(r.center().x);
                                let hover = crate::motion::hover(&resp);
                                let p = ui.painter();
                                // The shown one stands out; the others stay quiet.
                                if on {
                                    p.rect_filled(r, CornerRadius::same(7), t.accent_soft());
                                } else {
                                    p.rect_filled(
                                        r,
                                        CornerRadius::same(7),
                                        crate::motion::with_alpha(t.hover_wash(), hover),
                                    );
                                }
                                let k = egui::Rect::from_min_size(
                                    pos2(r.left() + 4.0, r.center().y - 8.5),
                                    vec2(17.0, 17.0),
                                );
                                let (kbg, kfg) = if on {
                                    (t.accent, t.on_accent)
                                } else {
                                    (t.hover_wash(), t.text3)
                                };
                                p.rect_filled(k, CornerRadius::same(5), kbg);
                                p.text(
                                    k.center(),
                                    Align2::CENTER_CENTER,
                                    (i + 1).to_string(),
                                    theme::semibold(10.5),
                                    kfg,
                                );
                                let fg = if on {
                                    t.accent
                                } else {
                                    crate::motion::lerp_color(t.text3, t.text2, hover)
                                };
                                p.text(
                                    pos2(k.right() + 7.0, r.center().y),
                                    Align2::LEFT_CENTER,
                                    &title,
                                    font,
                                    fg,
                                );
                                // Dragging it shows where it would go.
                                if resp.dragged() {
                                    self.ws.dragging = Some(i);
                                }
                                if resp.drag_stopped()
                                    && let Some(from) = self.ws.dragging.take()
                                    && let Some(x) = pointer
                                {
                                    drop = Some((from, x.x));
                                }
                                let tip = {
                                    let main = self.ws_main(i).filter(|(s, _)| charts && !s.is_empty());
                                    let main = main.map(|(s, tf)| format!("{s} · {tf}")).unwrap_or_default();
                                    let key = if i < 9 {
                                        self.keys.label(Action::Workspace(i as u8 + 1))
                                    } else {
                                        String::new()
                                    };
                                    crate::tip::keys(&main, &key)
                                };
                                let resp = if self.ws.dragging.is_none() {
                                    resp.tip(tip)
                                } else {
                                    resp
                                };
                                if resp.clicked() {
                                    switch = Some(i);
                                }
                                if resp.double_clicked() {
                                    self.ws.renaming = Some((i, title.clone()));
                                }
                                if resp.middle_clicked() && n > 1 {
                                    close = Some(i);
                                }
                                egui::Popup::context_menu(&resp).show(|ui| {
                                    ui.set_width(200.0);
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    if w::menu_item(ui, t, Some(ph::PENCIL_SIMPLE), tr("Rename"), "", false).clicked() {
                                        self.ws.renaming = Some((i, title.clone()));
                                        ui.close();
                                    }
                                    if w::menu_item(ui, t, Some(ph::COPY), tr("Duplicate"), "", false).clicked() {
                                        duplicate = Some(i);
                                        ui.close();
                                    }
                                    w::menu_rule(ui, t);
                                    let key = self.keys.label(Action::CloseWorkspace);
                                    let hint = if on { key.as_str() } else { "" };
                                    if w::menu_row(ui, t, Some(ph::X), tr("Close"), hint, false, n > 1).clicked() {
                                        close = Some(i);
                                        ui.close();
                                    }
                                    if w::menu_row(ui, t, Some(ph::X_SQUARE), tr("Close others"), "", false, n > 1)
                                        .clicked()
                                    {
                                        close_others = Some(i);
                                        ui.close();
                                    }
                                });
                            }
                            // A watchlist symbol held over the row: the
                            // workspace it opens, at the end, as if shown.
                            if let Some(ticker) = &incoming {
                                let r = incoming_pill(ui, t, n + 1, ticker);
                                ui.scroll_to_rect(r.with_max_x(r.right() + 34.0), None);
                            }
                            let tip = self.keys.tip(tr("New workspace"), Action::NewWorkspace);
                            let plus = w::tool_button(ui, t, ph::PLUS, &tip, false, 24.0);
                            crate::claude::cursor::mark(
                                ui,
                                crate::claude::cursor::Spot::Bar("new_workspace"),
                                plus.rect,
                            );
                            solid.push(plus.rect.intersect(ui.clip_rect()));
                            if plus.clicked() {
                                self.new_workspace();
                            }
                            if reveal && let Some(r) = cur_rect {
                                // With room for "+" after it, when it's the last.
                                ui.scroll_to_rect(r.with_max_x(r.right() + 34.0), None);
                            }
                        });
                    });
            });
        });
        // Chosen before a press and kept until release, so a pill dragged
        // across a gap still reorders, and a window drag over a pill still
        // moves the window. A menu or dialog over the row takes its presses.
        if !ui.input(|i| i.pointer.any_down()) {
            let ctx = ui.ctx();
            self.titlebar_drag = !ctx.pointer_hover_pos().is_some_and(|p| {
                solid.iter().any(|r| r.contains(p)) || ctx.layer_id_at(p).is_some_and(|l| l != ui.layer_id())
            });
        }
        // Where a dragged pill would land: a short accent bar in the gap.
        if let (Some(from), Some(p)) = (self.ws.dragging, pointer) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            let to = drop_index(&centres, from, p.x);
            let x = gap_x(&centres, to, from);
            let y = ui.max_rect().center().y;
            ui.painter().vline(x, y - 9.0..=y + 9.0, Stroke::new(2.0, t.accent));
        }
        if let Some((from, x)) = drop {
            self.move_workspace(from, drop_index(&centres, from, x));
        } else if let Some(i) = switch {
            self.switch_workspace(i);
        }
        if let Some((i, name)) = rename {
            self.ws.renaming = None;
            self.rename_workspace(i, &name);
        }
        if let Some(i) = duplicate {
            self.duplicate_workspace(i);
        }
        if let Some(i) = close {
            self.close_workspace(i);
        }
        if let Some(i) = close_others {
            self.close_other_workspaces(i);
        }
    }
}

/// The pill of the workspace a dragged watchlist symbol would open: the
/// shown pill's look with a ring, numbered `number`.
fn incoming_pill(ui: &mut Ui, t: &Theme, number: usize, ticker: &str) -> egui::Rect {
    let font = theme::medium(12.5);
    let tw = ui
        .painter()
        .layout_no_wrap(ticker.to_string(), font.clone(), t.text)
        .size()
        .x;
    let (r, _) = ui.allocate_exact_size(vec2(tw + 35.0, 24.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(7), t.accent_soft());
    p.rect_stroke(
        r,
        CornerRadius::same(7),
        Stroke::new(1.0, t.accent.gamma_multiply(0.7)),
        egui::StrokeKind::Inside,
    );
    let k = egui::Rect::from_min_size(pos2(r.left() + 4.0, r.center().y - 8.5), vec2(17.0, 17.0));
    p.rect_filled(k, CornerRadius::same(5), t.accent);
    p.text(
        k.center(),
        Align2::CENTER_CENTER,
        number.to_string(),
        theme::semibold(10.5),
        t.on_accent,
    );
    p.text(
        pos2(k.right() + 7.0, r.center().y),
        Align2::LEFT_CENTER,
        ticker,
        font,
        t.accent,
    );
    r
}

/// Room left of the pills for macOS's window buttons, which sit over the
/// row while windowed (they span about 70 of the system's points, whatever
/// egui's zoom). None in fullscreen or elsewhere.
fn traffic_lights_room(ctx: &egui::Context) -> f32 {
    // (Other windows have the system's title bar there.)
    if ctx.viewport_id() != egui::ViewportId::ROOT {
        return 0.0;
    }
    if cfg!(target_os = "macos") && !ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
        (80.0 / ctx.zoom_factor() - 10.0).max(0.0)
    } else {
        0.0
    }
}

/// The place a pill dragged from `from` lands with the pointer at `x`:
/// how many of the other pills' middles are left of it.
pub(crate) fn drop_index(centres: &[f32], from: usize, x: f32) -> usize {
    centres
        .iter()
        .enumerate()
        .filter(|(i, c)| *i != from && **c < x)
        .count()
}

/// Where to draw the drop mark for place `to`: between the pills that
/// would be either side of it.
pub(crate) fn gap_x(centres: &[f32], to: usize, from: usize) -> f32 {
    let others: Vec<f32> = centres
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != from)
        .map(|(_, c)| *c)
        .collect();
    match (to.checked_sub(1).and_then(|k| others.get(k)), others.get(to)) {
        (Some(a), Some(b)) => (a + b) / 2.0,
        (Some(a), None) => a + 40.0,
        (None, Some(b)) => b - 40.0,
        (None, None) => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_layouts_load_as_one_workspace() {
        let one = LayoutSet::one(
            LayoutState::parse(r#"{"version":2,"charts":[]}"#).unwrap_or_else(|| LayoutState {
                version: 2,
                grid: Grid::One,
                sync: Default::default(),
                active: 0,
                cells: None,
                charts: Vec::new(),
                windows: Vec::new(),
                drawings: None,
            }),
        );
        let j = serde_json::to_string(&one).unwrap();
        let back = LayoutSet::parse(&j).unwrap();
        assert_eq!(back.workspaces.len(), 1);
        assert_eq!(back.current, 0);
    }

    /// "Apply to all charts" reaches every chart of the grid and the
    /// workspaces not shown.
    #[test]
    fn a_look_applied_to_all_charts() {
        let mut d = crate::drive::Driver::new("style-everywhere");
        d.app.new_workspace();
        d.frame(vec![]);
        d.app.set_grid(Grid::TwoCols);
        d.frame(vec![]);
        d.app.switch_workspace(0);
        d.frame(vec![]);
        // Cells a smaller grid hides take it too (they're state, not charts).
        // Each given a symbol of its own: one hidden as it was made isn't kept.
        d.app.set_grid(Grid::Four);
        d.frame(vec![]);
        let eth = opentern_core::starter_watchlist().remove(1);
        for i in [2, 3] {
            d.app.with_slot(i, |a| a.open_symbol(eth.clone()));
        }
        d.app.set_grid(Grid::TwoCols);
        d.frame(vec![]);
        assert_eq!(d.app.multi.dormant.iter().flatten().count(), 2, "two hidden");
        let mut st = d.app.chart.style.clone();
        st.up_body = opentern_series::Rgba::hex(0x123456);
        d.app.style_everywhere(&st);
        let mut seen = 0;
        d.app.each_chart(|a| {
            assert_eq!(a.chart.style.up_body, st.up_body);
            seen += 1;
        });
        assert!(seen >= 1);
        assert!(
            d.app
                .multi
                .dormant
                .iter()
                .flatten()
                .all(|c| c.style.up_body == st.up_body && !c.own_style),
            "the hidden cells too"
        );
        let other = d.app.ws.list[1].saved.as_ref().expect("saved");
        assert_eq!(other.charts.len(), 2, "both charts of its grid");
        assert!(
            other
                .charts
                .iter()
                .all(|c| c.style.up_body == st.up_body && !c.own_style)
        );
    }

    /// Extended hours from Chart settings: one chart, or with "Apply to all
    /// charts" every chart of the grid and the workspaces not shown; the
    /// dialog's Cancel puts this chart back.
    #[test]
    fn extended_hours_for_one_chart_or_all() {
        let mut d = crate::drive::Driver::new("ext-everywhere");
        d.app.new_workspace();
        d.frame(vec![]);
        d.app.set_grid(Grid::TwoCols);
        d.frame(vec![]);
        d.app.switch_workspace(0);
        d.frame(vec![]);
        let dialog = crate::dialogs::ChartSettings::new(&d.app);
        d.app.set_ext(true);
        assert!(d.app.chart.ext);
        dialog.cancel(&mut d.app);
        assert!(!d.app.chart.ext, "Cancel: back as it was");
        d.app.ext_everywhere(true);
        let mut seen = 0;
        d.app.each_chart(|a| {
            assert!(a.chart.ext);
            seen += 1;
        });
        assert!(seen >= 1);
        let other = d.app.ws.list[1].saved.as_ref().expect("saved");
        assert!(other.charts.len() == 2 && other.charts.iter().all(|c| c.ext));
        d.app.ext_everywhere(false);
        assert!(!d.app.chart.ext);
        assert!(d.app.ws.list[1].saved.as_ref().unwrap().charts.iter().all(|c| !c.ext));
    }

    /// A new workspace goes at the end of the row, whichever one is shown.
    #[test]
    fn new_workspaces_go_last() {
        let mut d = crate::drive::Driver::new("ws-last");
        d.app.new_workspace();
        d.app.modal = None;
        d.app.new_workspace();
        d.app.modal = None;
        assert_eq!(d.app.ws.list.len(), 3);
        d.app.switch_workspace(0);
        d.frame(vec![]);
        d.app.new_workspace();
        assert_eq!(d.app.ws.list.len(), 4);
        assert_eq!(d.app.ws.current, 3, "the new one, at the end");
    }

    /// It opens on the layout last used, on the symbols that was on there,
    /// and from then on on its own; from an Untitled one too, and after a
    /// restart. New layout makes it a blank one.
    #[test]
    fn new_workspaces_open_on_the_last_layout() {
        let mut d = crate::drive::Driver::new("ws-last-layout");
        let eth = opentern_core::starter_watchlist().remove(1);
        let main = d.app.layout_id;
        d.app.save_layout_now();
        let state = d.app.layout_state();
        let (swing, _) = d.app.create_layout_with("Swing".into(), &state).unwrap();
        d.app.load_layout(swing);
        d.app.add_study(opentern_series::builtins::by_id("rsi").unwrap());
        let (first, studies) = (d.app.chart.symbol.id.clone(), d.app.chart.studies.len());
        assert_ne!(first, eth.id);

        d.app.new_workspace();
        d.frame(vec![]);
        assert_eq!((d.app.layout_id, d.app.layout_name.as_str()), (swing, "Swing"));
        assert_eq!(d.app.chart.symbol.id, first);
        assert_eq!(d.app.chart.studies.len(), studies);
        d.app.open_symbol(eth.clone());
        d.app.switch_workspace(0);
        assert_eq!(d.app.chart.symbol.id, first, "each on its own symbol");

        // Starting from nothing: New layout, not asked about anything.
        d.app.new_workspace();
        d.app.new_layout();
        assert!(matches!(d.app.modal, Some(crate::dialogs::Modal::Symbol(_))));
        d.app.modal = None;
        assert!(d.app.untitled() && d.app.chart.symbol.id.is_empty() && d.app.chart.studies.is_empty());
        // And from there, the layout before it.
        d.app.new_workspace();
        assert_eq!(d.app.layout_id, swing);
        d.app.switch_workspace(2);
        assert!(d.app.untitled());
        d.app.open_symbol(eth.clone());

        d.app.on_exit_for_tests();
        let dir = d.dir.clone();
        std::mem::forget(d);
        let mut d = crate::drive::Driver::open(dir);
        assert!(d.app.untitled());
        d.app.load_layout(main);
        d.app.new_layout();
        d.app.modal = None;
        d.app.new_workspace();
        assert_eq!(d.app.layout_id, main, "the last one shown, not the last one made");
        // A symbol opened in one of its own has the layout's setup.
        d.app.load_layout(swing);
        d.app.open_in_new_workspace(eth.clone());
        assert_eq!((d.app.layout_id, &d.app.chart.symbol.id), (swing, &eth.id));
        assert_eq!(d.app.chart.studies.len(), studies);
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn drops_land_between_the_pills() {
        let c = [10.0, 60.0, 110.0, 160.0];
        assert_eq!(drop_index(&c, 0, 130.0), 2, "past two others");
        assert_eq!(drop_index(&c, 3, 0.0), 0);
        assert_eq!(drop_index(&c, 1, 200.0), 3, "to the end");
    }
}
