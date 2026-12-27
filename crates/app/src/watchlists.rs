//! Watchlists, laid out like TradingView's: the list's name (click for its
//! menu, double-click to rename), a strip of list names to switch, sections that
//! fold, rows dragged to reorder or move between sections, and live prices.
//! Saved in the workspace; a list is a JSON array of symbols and section
//! headers (older lists, plain symbol arrays, still load).
//!
//! Symbols can carry a coloured flag, as on TradingView: one per symbol,
//! the same in every list, and each colour a list of its own (the "Red
//! list") in the switcher. Saved as the `flags` setting.

use crate::app::App;
use crate::claude::cursor;
use crate::i18n::{msg, nt, tr, trf};
use crate::icons::ph;
use crate::motion;
use crate::saving::Unsaved;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use egui::{Align, Align2, Color32, CornerRadius, Layout, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use opentern_core::Symbol;
use serde::{Deserialize, Serialize};
use std::time::Instant;

/// One row of a list: a section header or a symbol.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Item {
    Section {
        section: String,
        #[serde(default)]
        collapsed: bool,
    },
    Symbol(Symbol),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Watchlist {
    pub id: i64,
    pub name: String,
    pub items: Vec<Item>,
}

impl Watchlist {
    /// Its symbols, in order, without the section headers.
    pub fn symbols(&self) -> Vec<Symbol> {
        self.items
            .iter()
            .filter_map(|i| match i {
                Item::Symbol(s) => Some(s.clone()),
                Item::Section { .. } => None,
            })
            .collect()
    }

    fn sections(&self) -> Vec<(usize, String)> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(k, i)| match i {
                Item::Section { section, .. } => Some((k, section.clone())),
                Item::Symbol(_) => None,
            })
            .collect()
    }
}

/// A flag's colour (TradingView's seven).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Flag {
    #[default]
    Red,
    Blue,
    Green,
    Orange,
    Purple,
    Cyan,
    Pink,
}

impl Flag {
    pub const ALL: [Flag; 7] = [
        Flag::Red,
        Flag::Blue,
        Flag::Green,
        Flag::Orange,
        Flag::Purple,
        Flag::Cyan,
        Flag::Pink,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Flag::Red => nt!("Red"),
            Flag::Blue => nt!("Blue"),
            Flag::Green => nt!("Green"),
            Flag::Orange => nt!("Orange"),
            Flag::Purple => nt!("Purple"),
            Flag::Cyan => nt!("Cyan"),
            Flag::Pink => nt!("Pink"),
        }
    }

    /// Its list's name.
    pub fn list_name(self) -> &'static str {
        match self {
            Flag::Red => nt!("Red list"),
            Flag::Blue => nt!("Blue list"),
            Flag::Green => nt!("Green list"),
            Flag::Orange => nt!("Orange list"),
            Flag::Purple => nt!("Purple list"),
            Flag::Cyan => nt!("Cyan list"),
            Flag::Pink => nt!("Pink list"),
        }
    }

    /// The same in every theme: a flag means its colour.
    pub fn color(self) -> Color32 {
        match self {
            Flag::Red => Color32::from_rgb(0xF2, 0x36, 0x45),
            Flag::Blue => Color32::from_rgb(0x29, 0x62, 0xFF),
            Flag::Green => Color32::from_rgb(0x08, 0x99, 0x81),
            Flag::Orange => Color32::from_rgb(0xFF, 0x98, 0x00),
            Flag::Purple => Color32::from_rgb(0x9C, 0x27, 0xB0),
            Flag::Cyan => Color32::from_rgb(0x00, 0xBC, 0xD4),
            Flag::Pink => Color32::from_rgb(0xE9, 0x1E, 0x63),
        }
    }
}

/// A flagged symbol. Kept in the order they were flagged (each colour's
/// list shows them so, until sorted).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Flagged {
    pub flag: Flag,
    pub symbol: Symbol,
}

/// The setting flags are saved in.
const FLAGS_KEY: &str = "flags";

pub(crate) fn flags_kind() -> crate::kept::Kind {
    crate::kept::Kind {
        key: FLAGS_KEY.into(),
        list: None,
        opens: crate::kept::reads_as::<Vec<serde_json::Value>>,
        reads: crate::kept::entry_reads::<Flagged>,
        same: |a, b| a["symbol"]["id"] == b["symbol"]["id"],
        named: None,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum SortBy {
    Symbol,
    Last,
    Change,
}

/// What a click in the widget asked for, applied after drawing.
enum Act {
    Pick(Symbol),
    /// Open chart.
    Open(Symbol),
    /// Open in new workspace.
    PickNew(Symbol),
    Remove(usize),
    ToTop(usize),
    /// Move item `from` to just after the section header at `to` (or the
    /// top when `None`).
    ToSection(usize, Option<usize>),
    /// Drag: move item `from` to slot `to` (an index among the items).
    Move(usize, usize),
    Fold(usize),
    RenameSection(usize),
    RemoveSection(usize),
    /// Symbol search for the section headed at this item.
    AddToSection(usize),
    /// Flag a symbol, or take its flag off (`None`).
    SetFlag(Symbol, Option<Flag>),
    /// Ctrl+Z after Delete.
    Undo(Undo),
    /// Ctrl+Z while a file or copied text is going into this list.
    StopImport(i64),
}

/// What Delete did in the list, for Ctrl+Z.
#[derive(Clone)]
enum Undo {
    /// Item `k` of list `id`.
    Removed(i64, usize, Item),
    /// A colour's list: the flag taken off.
    Unflagged(Symbol, Flag),
    /// Clear list: everything list `id` held.
    Cleared(i64, Vec<Item>),
    /// Import: what it put in list `id`.
    Imported(i64, Vec<Item>),
}

/// How many changes Ctrl+Z goes back through, over all lists.
const UNDOS: usize = 50;

/// Keeps `u` for Ctrl+Z.
fn keep_undo(ctx: &egui::Context, u: Undo) {
    ctx.data_mut(|d| {
        let all = d.get_temp_mut_or_default::<Vec<(Undo, Instant)>>(state_id("undo"));
        all.push((u, Instant::now()));
        if all.len() > UNDOS {
            all.remove(0);
        }
    });
}

/// An import into list `id` is done: Ctrl+Z takes `placed` out again.
pub(crate) fn keep_import(ctx: &egui::Context, id: i64, placed: Vec<Item>) {
    if !placed.is_empty() {
        keep_undo(ctx, Undo::Imported(id, placed));
    }
}

/// The list takes the keys: a menu of its own had them.
pub(crate) fn take_keys(ctx: &egui::Context) {
    crate::listnav::give(ctx, state_id("keys"));
}

/// Takes the last change `mine` picks out: Ctrl+Z only touches the list
/// that's open, so a cleared one waits for its own.
fn take_undo(ui: &Ui, mine: impl Fn(&Undo) -> bool) -> Option<Undo> {
    ui.data_mut(|d| {
        let all = d.get_temp_mut_or_default::<Vec<(Undo, Instant)>>(state_id("undo"));
        all.iter().rposition(|(u, _)| mine(u)).map(|k| all.remove(k).0)
    })
}

/// When the change `take_undo` would take was made.
fn undo_waits(ui: &Ui, mine: impl Fn(&Undo) -> bool) -> Option<Instant> {
    ui.data_mut(|d| {
        let all = d.get_temp_mut_or_default::<Vec<(Undo, Instant)>>(state_id("undo"));
        all.iter().rev().find(|(u, _)| mine(u)).map(|(_, at)| *at)
    })
}

/// Ids for the bits of edit state the widget keeps between frames.
fn state_id(what: &str) -> egui::Id {
    egui::Id::new(("watchlist", what))
}

impl App {
    pub(crate) fn load_watchlists(store: &opentern_core::Store) -> (Vec<Watchlist>, usize) {
        let mut lists: Vec<Watchlist> = store
            .watchlists()
            .iter()
            .filter_map(|w| {
                Some(Watchlist {
                    id: w.id,
                    name: w.name.clone(),
                    items: crate::saving::read_each(&w.json)?,
                })
            })
            .collect();
        if lists.is_empty() {
            lists.push(Watchlist {
                id: 1,
                name: tr("Watchlist").into(),
                items: opentern_core::starter_watchlist()
                    .into_iter()
                    .map(Item::Symbol)
                    .collect(),
            });
        }
        let active = store
            .value("watchlist_id")
            .and_then(|v| v.parse::<i64>().ok())
            .and_then(|id| lists.iter().position(|l| l.id == id))
            .unwrap_or(0);
        (lists, active)
    }

    pub fn watchlist(&self) -> Vec<Symbol> {
        self.watchlists[self.active_list].symbols()
    }

    pub(crate) fn load_flags(store: &opentern_core::Store) -> Vec<Flagged> {
        store
            .value(FLAGS_KEY)
            .and_then(|v| crate::saving::read_each(&v))
            .unwrap_or_default()
    }

    pub(crate) fn save_flags(&mut self) {
        let json = serde_json::to_string(&self.flags).unwrap_or_default();
        let result = self.store.set_value(FLAGS_KEY, &json);
        self.saving(Unsaved::Flags, result.map_err(|e| e.to_string()));
    }

    /// A symbol's flag, if it has one.
    pub(crate) fn flag_of(&self, id: &str) -> Option<Flag> {
        self.flags.iter().find(|f| f.symbol.id == id).map(|f| f.flag)
    }

    /// The symbols flagged `flag`, in their list's order.
    pub(crate) fn flagged(&self, flag: Flag) -> Vec<Symbol> {
        self.flags
            .iter()
            .filter(|f| f.flag == flag)
            .map(|f| f.symbol.clone())
            .collect()
    }

    /// Flags a symbol (a new colour goes to the end of that colour's
    /// list), or takes its flag off. A colour's list that's left empty
    /// while open closes, back to the list before it.
    pub(crate) fn set_flag(&mut self, s: &Symbol, flag: Option<Flag>) {
        let at = self.flags.iter().position(|f| f.symbol.id == s.id);
        match (at, flag) {
            (Some(k), Some(f)) if self.flags[k].flag == f => return,
            (Some(k), _) => {
                self.flags.remove(k);
            }
            (None, None) => return,
            (None, Some(_)) => {}
        }
        if let Some(f) = flag {
            self.flags.push(Flagged {
                flag: f,
                symbol: s.clone(),
            });
            self.last_flag = f;
        }
        if let Some(open) = self.flag_view
            && !self.flags.iter().any(|f| f.flag == open)
        {
            self.flag_view = None;
        }
        self.save_flags();
    }

    /// Opens a colour's list, or the watchlists again (`None`).
    pub(crate) fn show_flagged(&mut self, flag: Option<Flag>) {
        self.flag_view = flag;
    }

    /// What the rows show: the open colour's list, or the open watchlist.
    fn shown_list(&self) -> Watchlist {
        match self.flag_view {
            Some(f) => Watchlist {
                id: 0,
                name: tr(f.list_name()).to_string(),
                items: self.flagged(f).into_iter().map(Item::Symbol).collect(),
            },
            None => self.watchlists[self.active_list].clone(),
        }
    }

    pub(crate) fn save_watchlists(&mut self) {
        self.write_watchlists();
    }

    /// Writes the watchlists; false (and tried again later) if that failed.
    pub(crate) fn write_watchlists(&mut self) -> bool {
        let rows: Vec<(i64, String, String)> = self
            .watchlists
            .iter()
            .map(|w| {
                (
                    w.id,
                    w.name.clone(),
                    serde_json::to_string(&w.items).unwrap_or_default(),
                )
            })
            .collect();
        let result = self.store.save_watchlists(&rows);
        if !self.saving(Unsaved::Watchlists, result.map_err(|e| e.to_string())) {
            return false;
        }
        let id = self.watchlists[self.active_list].id;
        self.save_value("watchlist_id", &id.to_string());
        true
    }

    /// A crypto pair its exchange stopped trading carries on where the coin
    /// still trades (`hub::successor`): watchlists, charts and price alerts
    /// move to the new pair, and a notification says so once.
    /// Perpetuals' funding rates for the legend, asked once a minute per
    /// chart (and at once for a new symbol).
    pub(crate) fn poll_funding(&mut self) {
        let mut ask = Vec::new();
        for c in crate::desk::charts_mut(&mut self.chart, &mut self.slots, &mut self.desks) {
            if c.asleep || !opentern_data::binance::is_perp(&c.symbol) {
                continue;
            }
            let due = c
                .funding_asked
                .as_ref()
                .is_none_or(|(id, at)| *id != c.symbol.id || at.elapsed().as_secs() >= 60);
            if due {
                c.funding_asked = Some((c.symbol.id.clone(), std::time::Instant::now()));
                ask.push(c.symbol.clone());
            }
        }
        for symbol in ask {
            self.hub.send(opentern_data::Request::Funding { symbol });
        }
    }

    pub(crate) fn pair_replaced(&mut self, from: Symbol, to: Symbol) {
        let mut lists = false;
        for w in &mut self.watchlists {
            for item in &mut w.items {
                if let Item::Symbol(s) = item
                    && s.id == from.id
                {
                    *s = to.clone();
                    lists = true;
                }
            }
        }
        let mut flags = false;
        for f in &mut self.flags {
            if f.symbol.id == from.id {
                f.symbol = to.clone();
                flags = true;
            }
        }
        if flags {
            self.save_flags();
        }
        let mut charts = false;
        for c in crate::desk::charts_mut(&mut self.chart, &mut self.slots, &mut self.desks) {
            if c.symbol.id == from.id {
                c.symbol = to.clone();
                charts = true;
            }
        }
        let moved: Vec<_> = self
            .alerts
            .list
            .iter()
            .filter(|(a, _)| a.symbol == from.id)
            .map(|(a, _)| a.clone())
            .collect();
        for mut a in moved {
            a.symbol = to.id.clone();
            a.sym = Some(to.clone());
            let _ = self.alerts.save(&mut self.store, a);
        }
        if charts {
            self.save_layout_now();
        }
        if lists {
            self.save_watchlists();
        }
        if self.replaced_told.insert(from.id.clone()) {
            let name = |s: &Symbol| {
                let e = crate::dialogs::symbol::venue_name(s.exchange());
                (e.to_string(), s.description.clone())
            };
            let ((fe, fd), (te, td)) = (name(&from), name(&to));
            self.notify(
                ph::ARROWS_LEFT_RIGHT,
                &msg!("{fe} no longer trades {fd}"),
                &msg!("Showing {te}'s {td} instead."),
                None,
            );
        }
    }

    /// The symbols the rows show: the open colour's list, or the open
    /// watchlist.
    pub(crate) fn each_listed(&self, f: &mut dyn FnMut(&Symbol)) {
        match self.flag_view {
            Some(flag) => self.flags.iter().filter(|x| x.flag == flag).for_each(|x| f(&x.symbol)),
            None => self.watchlists[self.active_list].items.iter().for_each(|i| {
                if let Item::Symbol(s) = i {
                    f(s);
                }
            }),
        }
    }

    /// Adds it to the open list (a colour's list flags it).
    pub fn add_to_watchlist(&mut self, s: Symbol) {
        if let Some(f) = self.flag_view {
            self.set_flag(&s, Some(f));
            return;
        }
        let list = &mut self.watchlists[self.active_list];
        if !list.items.iter().any(|i| matches!(i, Item::Symbol(x) if x.id == s.id)) {
            list.items.push(Item::Symbol(s));
            self.save_watchlists();
        }
    }

    /// Adds it at the end of the section headed at `header` in list `list`
    /// (a section's Add symbol), opening the section if it was folded. A
    /// symbol already in the list moves there. If the section is gone, it
    /// goes to the open list as usual.
    pub(crate) fn add_to_section(&mut self, list: i64, header: usize, s: Symbol) {
        let Some(l) = self.watchlists.iter().position(|l| l.id == list) else {
            return self.add_to_watchlist(s);
        };
        let items = &mut self.watchlists[l].items;
        if !matches!(items.get(header), Some(Item::Section { .. })) {
            return self.add_to_watchlist(s);
        }
        let mut header = header;
        if let Some(k) = items.iter().position(|i| matches!(i, Item::Symbol(x) if x.id == s.id)) {
            items.remove(k);
            if k < header {
                header -= 1;
            }
        }
        if let Some(Item::Section { collapsed, .. }) = items.get_mut(header) {
            *collapsed = false;
        }
        let end = items[header + 1..]
            .iter()
            .position(|i| matches!(i, Item::Section { .. }))
            .map_or(items.len(), |k| header + 1 + k);
        items.insert(end, Item::Symbol(s));
        self.save_watchlists();
    }

    /// Whether the open list has this symbol.
    pub(crate) fn watching(&self, id: &str) -> bool {
        if let Some(f) = self.flag_view {
            return self.flag_of(id) == Some(f);
        }
        self.watchlists[self.active_list]
            .items
            .iter()
            .any(|i| matches!(i, Item::Symbol(x) if x.id == id))
    }

    /// Adds the symbol to the open list, or takes it out if it's there.
    pub(crate) fn toggle_watch(&mut self, s: &Symbol) {
        if self.flag_view.is_some() && self.watching(&s.id) {
            self.set_flag(s, None);
        } else if self.watching(&s.id) {
            self.watchlists[self.active_list]
                .items
                .retain(|i| !matches!(i, Item::Symbol(x) if x.id == s.id));
            self.save_watchlists();
        } else {
            self.add_to_watchlist(s.clone());
        }
    }

    /// Alt+W: the chart's symbol goes to the end of the open list's top
    /// section (the symbols before the first header, or the first header's
    /// own), from where it can be dragged anywhere.
    pub(crate) fn watch_chart_symbol(&mut self) {
        let s = self.chart.symbol.clone();
        let list = &mut self.watchlists[self.active_list];
        if list.items.iter().any(|i| matches!(i, Item::Symbol(x) if x.id == s.id)) {
            return;
        }
        let start = usize::from(matches!(list.items.first(), Some(Item::Section { .. })));
        let at = list.items[start..]
            .iter()
            .position(|i| matches!(i, Item::Section { .. }))
            .map_or(list.items.len(), |k| start + k);
        list.items.insert(at, Item::Symbol(s));
        self.save_watchlists();
    }

    /// Sorts each section on its own (a second click on a column reverses).
    fn sort_watchlist(&mut self, by: SortBy) {
        let quotes = self.quotes.clone();
        let chg = |s: &Symbol| {
            quotes
                .get(&s.id)
                .filter(|q| q.1 != 0.0)
                .map(|q| q.0 / q.1 - 1.0)
                .unwrap_or(f64::NEG_INFINITY)
        };
        let last = |s: &Symbol| quotes.get(&s.id).map(|q| q.0).unwrap_or(f64::NEG_INFINITY);
        let mut shown = self.shown_list().items;
        let items = match self.flag_view {
            Some(_) => &mut shown,
            None => &mut self.watchlists[self.active_list].items,
        };
        let before = items.clone();
        let sort = |run: &mut [Item], reverse: bool| {
            run.sort_by(|a, b| {
                let (Item::Symbol(a), Item::Symbol(b)) = (a, b) else {
                    return std::cmp::Ordering::Equal;
                };
                let o = match by {
                    SortBy::Symbol => a.ticker().cmp(b.ticker()),
                    SortBy::Last => last(b).total_cmp(&last(a)),
                    SortBy::Change => chg(b).total_cmp(&chg(a)),
                };
                if reverse { o.reverse() } else { o }
            });
        };
        for reverse in [false, true] {
            let mut start = 0;
            for k in 0..=items.len() {
                if k == items.len() || matches!(items[k], Item::Section { .. }) {
                    sort(&mut items[start..k], reverse);
                    start = k + 1;
                }
            }
            if *items != before {
                break;
            }
        }
        if let Some(f) = self.flag_view {
            // That colour's flags take the sorted order, the others stay.
            let order: Vec<String> = shown
                .iter()
                .filter_map(|i| match i {
                    Item::Symbol(s) => Some(s.id.clone()),
                    Item::Section { .. } => None,
                })
                .collect();
            let (mut mine, rest): (Vec<Flagged>, Vec<Flagged>) =
                std::mem::take(&mut self.flags).into_iter().partition(|x| x.flag == f);
            mine.sort_by_key(|x| order.iter().position(|id| *id == x.symbol.id));
            self.flags = rest;
            self.flags.extend(mine);
            self.save_flags();
            return;
        }
        self.save_watchlists();
    }

    /// Moves list `from` to place `to` (a dragged tab, or Move left/right
    /// on its menu); the open one stays open. Saved with the new order.
    pub(crate) fn move_watchlist(&mut self, from: usize, to: usize) {
        let n = self.watchlists.len();
        if from >= n || to >= n || from == to {
            return;
        }
        let open = self.watchlists[self.active_list].id;
        let l = self.watchlists.remove(from);
        self.watchlists.insert(to, l);
        self.active_list = self.watchlists.iter().position(|l| l.id == open).unwrap_or(0);
        self.save_watchlists();
    }

    fn new_watchlist(&mut self, ctx: &egui::Context) {
        self.new_watchlist_of(ctx, Vec::new());
    }

    /// A new list holding `symbols`, opened and ready to be named.
    pub(crate) fn new_watchlist_of(&mut self, ctx: &egui::Context, symbols: Vec<Symbol>) {
        self.flag_view = None;
        let id = self.watchlists.iter().map(|w| w.id).max().unwrap_or(0) + 1;
        let name = trf!("List {}", self.watchlists.len() + 1);
        self.watchlists.push(Watchlist {
            id,
            name: name.clone(),
            items: symbols.into_iter().map(Item::Symbol).collect(),
        });
        self.active_list = self.watchlists.len() - 1;
        self.save_watchlists();
        // Straight into naming it.
        ctx.data_mut(|d| d.insert_temp(state_id("rename"), Some(name)));
    }

    /// The watchlist widget.
    pub(crate) fn watchlist_widget(&mut self, ui: &mut Ui, t: &Theme) {
        self.watchlist_header(ui, t);
        ui.add_space(2.0);
        if self.watchlist_search(ui, t) {
            return;
        }
        self.watchlist_switcher(ui, t);
        ui.add_space(6.0);
        self.watchlist_rows(ui, t);
    }

    /// The list's name: a button with its menu (double-click renames), and
    /// the add button.
    fn watchlist_header(&mut self, ui: &mut Ui, t: &Theme) {
        let rename_id = state_id("rename");
        let mut renaming: Option<String> = ui.data(|d| d.get_temp(rename_id)).flatten();
        let mut open_rename = false;
        let mut add_section = false;
        let mut delete = false;
        let mut clear = false;
        ui.horizontal(|ui| {
            ui.set_height(30.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(self.desks.corner);
                if crate::widgets::tool_button(ui, t, ph::PLUS, "", false, 28.0).clicked() {
                    self.modal = Some(crate::dialogs::Modal::Symbol(crate::dialogs::SymbolSearch::adding()));
                }
                let id = state_id("search");
                let open = ui.data(|d| d.get_temp::<Option<String>>(id)).flatten().is_some();
                if self.watchlists.len() > 1
                    && crate::widgets::tool_button(ui, t, ph::MAGNIFYING_GLASS, "", open, 28.0).clicked()
                {
                    let next = if open { None } else { Some(String::new()) };
                    ui.data_mut(|d| {
                        d.insert_temp(id, next);
                        d.insert_temp(state_id("search-focus"), true);
                    });
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if let Some(text) = renaming.as_mut() {
                        let r = ui.add(
                            crate::widgets::field(text)
                                .font(theme::semibold(14.0))
                                .desired_width(ui.available_width() - 8.0),
                        );
                        if !r.has_focus() && !r.lost_focus() {
                            r.request_focus();
                        }
                        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            renaming = None;
                        } else if r.lost_focus() {
                            let name = text.trim().to_string();
                            if !name.is_empty() {
                                self.watchlists[self.active_list].name = name;
                                self.save_watchlists();
                            }
                            renaming = None;
                        }
                        return;
                    }
                    let flagged = self.flag_view;
                    let name = self.shown_list().name;
                    let resp = title_button(ui, t, &name, flagged);
                    if resp.double_clicked() && flagged.is_none() {
                        open_rename = true;
                    }
                    self.still_open(ui, &resp, "watchlist");
                    egui::Popup::menu(&resp)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            ui.set_width(210.0);
                            ui.spacing_mut().item_spacing.y = 1.0;
                            let w = crate::widgets::menu_item;
                            if flagged.is_none() && w(ui, t, Some(ph::PENCIL_SIMPLE), tr("Rename"), "", false).clicked()
                            {
                                open_rename = true;
                                ui.close();
                            }
                            if flagged.is_none() && w(ui, t, Some(ph::ROWS), tr("Add section"), "", false).clicked() {
                                add_section = true;
                                ui.close();
                            }
                            if w(ui, t, Some(ph::PLUS), tr("New list"), "", false).clicked() {
                                self.new_watchlist(ui.ctx());
                                ui.close();
                            }
                            // Import: a file, or copied text.
                            if flagged.is_none() && !self.importing_list() {
                                crate::widgets::submenu(ui, t, Some(ph::FILE_ARROW_UP), tr("Import"), 200.0, |ui| {
                                    if w(ui, t, Some(ph::FILE), tr("File"), "", false).clicked() {
                                        self.pick_list_file();
                                        take_keys(ui.ctx());
                                        ui.close();
                                    }
                                    if w(ui, t, Some(ph::CLIPBOARD_TEXT), tr("Paste"), "", false).clicked() {
                                        self.ask_for_paste();
                                        ui.close();
                                    }
                                });
                            }
                            if let Some(f) = flagged {
                                crate::widgets::menu_rule(ui, t);
                                if crate::widgets::menu_danger(ui, t, Some(crate::widgets::FLAG_ICON), tr("Clear list"))
                                    .clicked()
                                {
                                    self.flags.retain(|x| x.flag != f);
                                    self.flag_view = None;
                                    self.save_flags();
                                    ui.close();
                                }
                            } else {
                                let filled = !self.watchlists[self.active_list].items.is_empty();
                                let several = self.watchlists.len() > 1;
                                if filled || several {
                                    crate::widgets::menu_rule(ui, t);
                                }
                                // Empties it and keeps it (its name, place
                                // and alerts); Ctrl+Z brings the rows back.
                                if filled
                                    && crate::widgets::menu_danger(ui, t, Some(ph::BROOM), tr("Clear list")).clicked()
                                {
                                    clear = true;
                                    ui.close();
                                }
                                if several
                                    && crate::widgets::menu_danger(ui, t, Some(ph::TRASH), tr("Delete list")).clicked()
                                {
                                    delete = true;
                                    ui.close();
                                }
                            }
                        });
                });
            });
        });
        if open_rename {
            renaming = Some(self.watchlists[self.active_list].name.clone());
        }
        ui.data_mut(|d| d.insert_temp(rename_id, renaming));
        if add_section {
            let list = &mut self.watchlists[self.active_list];
            list.items.push(Item::Section {
                section: tr("New section").into(),
                collapsed: false,
            });
            let at = list.items.len() - 1;
            self.save_watchlists();
            ui.data_mut(|d| d.insert_temp(state_id("section-rename"), Some((at, tr("New section").to_string()))));
        }
        if clear {
            let l = &mut self.watchlists[self.active_list];
            let items = std::mem::take(&mut l.items);
            let id = l.id;
            // One still coming in ends there: nothing more goes in, and
            // Ctrl+Z is the whole list's.
            self.list_import.take_if(|i| i.list() == id);
            keep_undo(ui.ctx(), Undo::Cleared(id, items));
            // Its menu took the keys: back to the list, for Ctrl+Z.
            take_keys(ui.ctx());
            self.save_watchlists();
        }
        if delete && self.watchlists.len() > 1 {
            self.watchlists.remove(self.active_list);
            self.active_list = self.active_list.saturating_sub(1);
            self.save_watchlists();
        }
    }

    /// The lists' search, while open: a field, and the lists whose names
    /// match (by name, as initials alone don't tell many lists apart).
    /// Picking one switches to it and closes the search. True while it
    /// shows matches (they take the rows' place).
    fn watchlist_search(&mut self, ui: &mut Ui, t: &Theme) -> bool {
        let id = state_id("search");
        let Some(mut q) = ui.data(|d| d.get_temp::<Option<String>>(id)).flatten() else {
            return false;
        };
        let resp = crate::widgets::search_field(ui, t, &mut q, tr("Search lists"), ui.available_width());
        if ui
            .data_mut(|d| d.remove_temp::<bool>(state_id("search-focus")))
            .unwrap_or(false)
        {
            resp.request_focus();
        }
        let mut close = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
        let needle = q.trim().to_lowercase();
        let hits: Vec<usize> = (0..self.watchlists.len())
            .filter(|&k| self.watchlists[k].name.to_lowercase().contains(&needle))
            .collect();
        let mut switch = None;
        // Enter takes the first match.
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !needle.is_empty() {
            switch = hits.first().copied();
        }
        if needle.is_empty() {
            ui.data_mut(|d| d.insert_temp(id, if close { None } else { Some(q) }));
            return false;
        }
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .id_salt("watchlist-search")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for &k in &hits {
                    let l = &self.watchlists[k];
                    let n = l.symbols().len();
                    let hint = if n == 1 {
                        tr("1 symbol").to_string()
                    } else {
                        trf!("{n} symbols")
                    };
                    if crate::widgets::menu_item(ui, t, None, &l.name, &hint, k == self.active_list).clicked() {
                        switch = Some(k);
                    }
                }
                if hits.is_empty() {
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        ui.label(egui::RichText::new(tr("No lists match")).color(t.text3));
                    });
                }
            });
        if let Some(k) = switch {
            self.flag_view = None;
            self.active_list = k;
            ui.data_mut(|d| d.insert_temp::<Option<String>>(state_id("rename"), None));
            self.save_watchlists();
            close = true;
        }
        ui.data_mut(|d| d.insert_temp(id, if close { None } else { Some(q) }));
        true
    }

    /// The lists by name on one line that scrolls sideways (the wheel
    /// scrolls it too), the open one lit and kept in view, and a + for a new
    /// one. Hidden while there's only one list (its + is in the menu).
    fn watchlist_switcher(&mut self, ui: &mut Ui, t: &Theme) {
        let mut switch = None;
        let mut new = false;
        let mut flag_pick = None;
        let colours: Vec<(Flag, usize)> = Flag::ALL
            .into_iter()
            .map(|f| (f, self.flags.iter().filter(|x| x.flag == f).count()))
            .filter(|(_, n)| *n > 0)
            .collect();
        if self.watchlists.len() < 2 && colours.is_empty() {
            return;
        }
        let seen_id = state_id("switcher-seen");
        let seen: Option<usize> = ui.data(|d| d.get_temp(seen_id));
        // Which tab is lit: a list's index, or past them a colour's place.
        let lit = match self.flag_view {
            Some(f) => self.watchlists.len() + f as usize,
            None => self.active_list,
        };
        let reveal = seen != Some(lit);
        // A list's tab dragged sideways to a new place (as workspace pills
        // are), or moved one place by its menu.
        let drag_id = state_id("list-drag");
        let mut dragging: Option<usize> = ui.data(|d| d.get_temp(drag_id)).flatten();
        let pointer = ui.ctx().pointer_latest_pos();
        let n = self.watchlists.len();
        let mut centres = Vec::with_capacity(n);
        // The tabs' middle: the scroll area is as tall as the panel.
        let mut tab_y = None;
        let mut drop = None;
        let mut reorder = None;
        let row = egui::ScrollArea::horizontal()
            .id_salt("watchlist-switcher")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 0.0);
                    for (k, l) in self.watchlists.iter().enumerate() {
                        let on = k == self.active_list && self.flag_view.is_none();
                        let sense = if n > 1 { Sense::click_and_drag() } else { Sense::click() };
                        let mut r = list_tab(ui, t, &l.name, on, sense);
                        centres.push(r.rect.center().x);
                        tab_y = Some(r.rect.center().y);
                        if r.dragged() {
                            dragging = Some(k);
                        }
                        if r.drag_stopped()
                            && let Some(from) = dragging.take()
                            && let Some(p) = pointer
                        {
                            drop = Some((from, p.x));
                        }
                        if dragging.is_none() {
                            r = r.tip(trf!("{} · {} symbols", l.name, l.symbols().len()));
                        }
                        if on && reveal {
                            r.scroll_to_me(Some(Align::Center));
                        }
                        if r.clicked() && !on {
                            switch = Some(k);
                        }
                        if n > 1 {
                            egui::Popup::context_menu(&r).show(|ui| {
                                ui.set_width(200.0);
                                ui.spacing_mut().item_spacing.y = 1.0;
                                let w = crate::widgets::menu_item;
                                if k > 0 && w(ui, t, Some(ph::ARROW_LEFT), tr("Move left"), "", false).clicked() {
                                    reorder = Some((k, k - 1));
                                    ui.close();
                                }
                                if k + 1 < n && w(ui, t, Some(ph::ARROW_RIGHT), tr("Move right"), "", false).clicked() {
                                    reorder = Some((k, k + 1));
                                    ui.close();
                                }
                            });
                        }
                    }
                    for &(f, n) in &colours {
                        let on = self.flag_view == Some(f);
                        let tip = trf!("{} · {} symbols", tr(f.list_name()), n);
                        let r = flag_tab(ui, t, f, on).tip(tip);
                        if on && reveal {
                            r.scroll_to_me(Some(Align::Center));
                        }
                        if r.clicked() && !on {
                            flag_pick = Some(f);
                        }
                    }
                    if list_tab(ui, t, ph::PLUS, false, Sense::click()).clicked() {
                        new = true;
                    }
                    // A tab held near either end scrolls the row on, so it
                    // can go to a place out of view.
                    if dragging.is_some()
                        && let Some(p) = pointer
                    {
                        let view = ui.clip_rect();
                        let dir = if p.x < view.left() + 28.0 {
                            1.0
                        } else if p.x > view.right() - 28.0 {
                            -1.0
                        } else {
                            0.0
                        };
                        if dir != 0.0 {
                            let dt = ui.input(|i| i.stable_dt).min(0.05);
                            ui.scroll_with_delta_animation(
                                vec2(dir * 400.0 * dt, 0.0),
                                egui::style::ScrollAnimation::none(),
                            );
                            ui.ctx().request_repaint();
                        }
                    }
                });
            });
        ui.data_mut(|d| d.insert_temp(seen_id, lit));
        // A drag whose release this row didn't see (its tab gone) ends here.
        if !ui.input(|i| i.pointer.any_down()) {
            dragging = None;
        }
        ui.data_mut(|d| d.insert_temp(drag_id, dragging));
        // Where a dragged tab would land: a short accent bar in the gap.
        if let (Some(from), Some(p), Some(y)) = (dragging, pointer, tab_y) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            let x = crate::workspaces::gap_x(&centres, crate::workspaces::drop_index(&centres, from, p.x), from);
            ui.painter()
                .with_clip_rect(row.inner_rect)
                .vline(x, y - 9.0..=y + 9.0, Stroke::new(2.0, t.accent));
            #[cfg(test)]
            ui.data_mut(|d| d.insert_temp(state_id("drop-bar"), pos2(x, y)));
        }
        if let Some((from, x)) = drop {
            reorder = Some((from, crate::workspaces::drop_index(&centres, from, x)));
        }
        if let Some((from, to)) = reorder {
            self.move_watchlist(from, to);
            return;
        }
        if let Some(f) = flag_pick {
            ui.data_mut(|d| d.insert_temp::<Option<String>>(state_id("rename"), None));
            self.show_flagged(Some(f));
        }
        if let Some(k) = switch {
            self.flag_view = None;
            self.active_list = k;
            ui.data_mut(|d| d.insert_temp::<Option<String>>(state_id("rename"), None));
            self.save_watchlists();
        }
        if new {
            self.new_watchlist(ui.ctx());
        }
    }

    /// How long a symbol's price has gone without an update while its
    /// market is open, once that's `chart::STALE_AFTER` or more. A chart
    /// of the symbol counts as an update too (its price is the one shown).
    pub(crate) fn stale_quote(&self, s: &Symbol, now_ms: i64) -> Option<std::time::Duration> {
        if self.demo || !self.quotes.contains_key(&s.id) {
            return None;
        }
        let quiet = crate::desk::charts(&self.chart, &self.slots, &self.desks)
            .filter(|c| c.symbol.id == s.id)
            .filter_map(|c| c.moved_ago())
            .chain(self.quote_at.get(&s.id).map(|q| q.elapsed()))
            .min()?;
        (quiet >= crate::chart::STALE_AFTER && crate::chart::steadily_open(s, now_ms)).then_some(quiet)
    }

    fn watchlist_rows(&mut self, ui: &mut Ui, t: &Theme) {
        let list = self.shown_list();
        // A colour's list: no sections, no reordering, and × takes the flag off.
        let view = self.flag_view;
        if self.paste_area(ui, t, view.is_none().then_some(list.id)) {
            return;
        }
        let last_flag = self.last_flag;
        let now_ms = jiff::Timestamp::now().as_millisecond();
        if !self.demo && !self.quotes.is_empty() {
            // A stalled feed sends nothing that would repaint.
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(30));
        }
        // Prices first, so the columns can be sized to what they hold.
        let quotes = self.quotes.clone();
        let price = |s: &Symbol| match quotes.get(&s.id) {
            // A rate's day change in basis points, as rates are quoted.
            Some((last, prev)) if opentern_core::daily_only(&s.id) => {
                let ch = last - prev;
                (
                    crate::format::price(*last, s.precision_at(*last)),
                    crate::format::bp(ch),
                    if ch.abs() < 0.005 {
                        t.text2
                    } else if ch > 0.0 {
                        t.up()
                    } else {
                        t.down()
                    },
                )
            }
            Some((last, prev)) if *prev != 0.0 => {
                let pct = (last / prev - 1.0) * 100.0;
                (
                    crate::format::price(*last, s.precision_at(*last)),
                    crate::format::signed_pct(pct),
                    if pct >= 0.0 { t.up() } else { t.down() },
                )
            }
            _ => ("—".into(), "—".into(), t.text3),
        };
        let width_of = |text: &str, ui: &Ui| {
            ui.painter()
                .layout_no_wrap(text.to_string(), theme::regular(13.0), t.text)
                .size()
                .x
        };
        let symbols = list.symbols();
        let chg_w = symbols
            .iter()
            .map(|s| width_of(&price(s).1, ui))
            .fold(width_of(tr("Chg%"), ui), f32::max);
        let last_w = symbols
            .iter()
            .map(|s| width_of(&price(s).0, ui))
            .fold(width_of(tr("Last"), ui), f32::max);
        let w = ui.available_width();
        let (cols, _) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
        // The rows sit in a scroll area a little narrower than the header:
        // both columns line up with where the rows ended last frame.
        let right_id = state_id("row-right");
        let row_right = ui
            .data(|d| d.get_temp::<f32>(right_id))
            .filter(|r| *r <= cols.right() && *r > cols.left())
            .unwrap_or(cols.right());
        // On a desk the list can be narrower than its columns: the names stay,
        // and the change, then the price, makes room for them.
        let col_chg = row_right - 4.0;
        let names = cols.left() + 100.0;
        let with_chg = col_chg - chg_w - 20.0;
        let show_chg = with_chg - last_w - 12.0 >= names;
        let col_last = if show_chg { with_chg } else { col_chg };
        let show_last = col_last - last_w - 12.0 >= names;
        let name_right = if show_last { col_last - last_w - 12.0 } else { col_chg };
        let header = |ui: &mut Ui, x: f32, align: Align2, text: &str, id: &str| -> bool {
            let r = Rect::from_center_size(pos2(x, cols.center().y), vec2(70.0, 22.0));
            let r = match align {
                Align2::LEFT_CENTER => r.translate(vec2(31.0, 0.0)),
                _ => r.translate(vec2(-35.0, 0.0)),
            };
            let resp = ui.interact(r, ui.id().with(id), Sense::click());
            let col = motion::lerp_color(t.text3, t.text2, motion::hover(&resp));
            ui.painter()
                .text(pos2(x, cols.center().y), align, text, theme::medium(11.5), col);
            resp.clicked()
        };
        let mut sort = None;
        if header(ui, cols.left() + 4.0, Align2::LEFT_CENTER, tr("Symbol"), "h-sym") {
            sort = Some(SortBy::Symbol);
        }
        if show_last && header(ui, col_last, Align2::RIGHT_CENTER, tr("Last"), "h-last") {
            sort = Some(SortBy::Last);
        }
        if show_chg && header(ui, col_chg, Align2::RIGHT_CENTER, tr("Chg%"), "h-chg") {
            sort = Some(SortBy::Change);
        }
        if let Some(by) = sort {
            self.sort_watchlist(by);
        }

        // A file coming in: how far it's got.
        if let Some((done, all)) = self
            .list_import
            .as_ref()
            .filter(|i| self.flag_view.is_none() && i.list() == list.id)
            .map(|i| i.progress())
        {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(trf!("Adding {done} of {all}"))
                        .font(theme::regular(12.0))
                        .color(t.text3),
                );
            });
            ui.add_space(2.0);
            let w = ui.available_width() - 8.0;
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                crate::widgets::progress(ui, t, state_id("import"), vec2(w, 3.0), done as f32 / all.max(1) as f32);
            });
            ui.add_space(6.0);
        }
        if list.items.is_empty() {
            crate::widgets::empty_state(ui, t, ph::LIST_PLUS, tr("An empty list"));
            if self.flag_view.is_none() {
                let idle = !self.importing_list();
                let clicked = ui
                    .vertical_centered(|ui| {
                        crate::widgets::button(
                            ui,
                            crate::widgets::Kind::Secondary,
                            idle,
                            Some(ph::FILE_ARROW_UP),
                            tr("Import from file"),
                        )
                        .clicked()
                    })
                    .inner;
                if clicked && idle {
                    self.pick_list_file();
                }
            }
        }
        let sections = list.sections();
        let drag_id = state_id("drag");
        let section_edit_id = state_id("section-rename");
        let mut section_edit: Option<(usize, String)> = ui.data(|d| d.get_temp(section_edit_id)).flatten();
        // `OPENTERN_STILL=watch-drag` (`:bar`): the second symbol held over
        // the list (the workspace row), for screenshots.
        let still_at = self.still_watch_drag.map(|bar| {
            if bar {
                self.ws.bar.center()
            } else {
                ui.max_rect().center()
            }
        });
        let pointer = still_at.or(ui.ctx().pointer_interact_pos());
        if still_at.is_some()
            && let Some(k) = list
                .items
                .iter()
                .enumerate()
                .filter(|(_, i)| matches!(i, Item::Symbol(_)))
                .nth(1)
                .map(|(k, _)| k)
        {
            ui.data_mut(|d| d.insert_temp(drag_id, Some(k)));
        }
        let dragging: Option<usize> = ui.data(|d| d.get_temp(drag_id)).flatten();
        // A symbol held over the workspace row opens in a new workspace
        // when dropped there.
        let over_bar = pointer.is_some_and(|p| self.ws.bar.contains(p));
        let to_bar = dragging
            .and_then(|k| match list.items.get(k) {
                Some(Item::Symbol(s)) => Some(s.clone()),
                _ => None,
            })
            .filter(|_| over_bar);
        let mut acts: Vec<Act> = Vec::new();
        let mut slots: Vec<(usize, Rect)> = Vec::new();
        let mut hidden = false;
        // A row well out of view only takes its room (a long list drew
        // every row each frame); its place still counts for drops.
        let skipped = |ui: &mut Ui, k: usize| -> Option<Rect> {
            let r = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 30.0));
            (dragging != Some(k) && !ui.clip_rect().expand(90.0).intersects(r)).then(|| ui.allocate_space(r.size()).1)
        };
        // ↑ ↓ walk the symbols (skipping headers), Enter opens one;
        // Delete removes, Ctrl+Z puts it back.
        // It has the keys right after a click on a symbol: Ctrl+Z is the
        // list's only for a change of its own, made after the last symbol
        // change (else the chart goes back to the symbol before).
        let importing = view.is_none() && self.list_import.as_ref().is_some_and(|i| i.list() == list.id);
        let flags = self.flags.clone();
        let own = |u: &Undo| match u {
            Undo::Removed(id, ..) | Undo::Cleared(id, _) | Undo::Imported(id, _) => view.is_none() && *id == list.id,
            // A colour's list closes with its last flag.
            Undo::Unflagged(_, f) => view == Some(*f) || !flags.iter().any(|x| x.flag == *f),
        };
        let undo =
            importing || undo_waits(ui, own).is_some_and(|at| self.chart.symbol_changed_at().is_none_or(|s| at > s));
        let claim = crate::listnav::Claim {
            delete: true,
            undo,
            ..Default::default()
        };
        let (mut keys, nav) =
            crate::listnav::List::<String>::begin(ui, state_id("keys"), ui.available_rect_before_wrap(), claim);
        let symbol_at = |id: &str| {
            list.items.iter().enumerate().find_map(|(k, i)| match i {
                Item::Symbol(s) if s.id == id => Some((k, s.clone())),
                _ => None,
            })
        };
        if let Some((_, s)) = nav.enter.as_ref().and_then(|id| symbol_at(id)) {
            acts.push(Act::Pick(s));
        }
        if let Some(id) = &nav.delete
            && let Some((k, s)) = symbol_at(id)
        {
            if let Some(next) = keys.neighbor(id) {
                keys.set_cursor(next);
            }
            acts.push(match view {
                Some(_) => Act::SetFlag(s.clone(), None),
                None => Act::Remove(k),
            });
            let undo = match (view, self.flag_of(&s.id)) {
                (Some(_), Some(f)) => Some(Undo::Unflagged(s, f)),
                (Some(_), None) => None,
                (None, _) => Some(Undo::Removed(list.id, k, Item::Symbol(s))),
            };
            if let Some(u) = undo {
                keep_undo(ui.ctx(), u);
            }
        }
        if nav.undo && importing {
            acts.push(Act::StopImport(list.id));
        } else if nav.undo
            && let Some(u) = take_undo(ui, own)
        {
            acts.push(Act::Undo(u));
        }
        egui::ScrollArea::vertical().id_salt("watchlist-rows").show(ui, |ui| {
            // Rows wash a little past their left edge, into the panel's
            // margin, so a row's flag sits inside its highlight.
            ui.set_clip_rect(ui.clip_rect().with_min_x(ui.clip_rect().min.x - ROW_OUT));
            // The open section's rows, sliding out or back.
            let mut rows: Option<crate::widgets::Drawer> = None;
            let mut next: Option<(egui::Id, bool)> = None;
            for (k, item) in list.items.iter().enumerate() {
                match item {
                    Item::Section { section, collapsed } => {
                        if let Some(d) = rows.take() {
                            d.end(ui);
                        }
                        let fold = state_id("fold").with((list.id, section));
                        next = Some((fold, !*collapsed));
                        if section_edit.as_ref().is_none_or(|(at, _)| *at != k)
                            && let Some(r) = skipped(ui, k)
                        {
                            slots.push((k, r));
                            continue;
                        }
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click_and_drag());
                        slots.push((k, rect));
                        if let Some((at, text)) = section_edit.as_mut().filter(|(at, _)| *at == k) {
                            let field_id = state_id("section-field");
                            let r = ui.put(
                                rect.shrink2(vec2(2.0, 2.0)),
                                crate::widgets::field(text).id(field_id).font(theme::semibold(11.5)),
                            );
                            if !r.has_focus() && !r.lost_focus() {
                                r.request_focus();
                                // The name selected, so typing replaces it.
                                let all = egui::text::CCursorRange::two(
                                    egui::text::CCursor::new(0),
                                    egui::text::CCursor::new(text.chars().count()),
                                );
                                let mut state = egui::TextEdit::load_state(ui.ctx(), field_id).unwrap_or_default();
                                state.cursor.set_char_range(Some(all));
                                state.store(ui.ctx(), field_id);
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                section_edit = None;
                            } else if r.lost_focus() {
                                let at = *at;
                                acts.push(Act::RenameSection(at));
                            }
                            continue;
                        }
                        let inside = ui.rect_contains_pointer(rect);
                        let hov = motion::toggle(ui.ctx(), resp.id, inside, motion::MICRO);
                        let p = ui.painter();
                        let wash = rect.with_min_x(rect.left() - ROW_OUT);
                        p.rect_filled(wash, CornerRadius::same(6), motion::with_alpha(t.hover_wash(), hov));
                        let turn = motion::glide(ui.ctx(), fold, !*collapsed);
                        crate::widgets::caret(p, pos2(rect.left() + 10.0, rect.center().y), turn, 11.0, t.text3);
                        p.text(
                            pos2(rect.left() + 22.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            section.to_uppercase(),
                            theme::semibold(11.5),
                            t.text2,
                        );
                        // A "+" at the right while pointed at: symbol search
                        // for this section.
                        let mut plus_clicked = false;
                        if inside && dragging.is_none() {
                            let pr =
                                Rect::from_center_size(pos2(rect.right() - 12.0, rect.center().y), vec2(20.0, 20.0));
                            let plus = ui.interact(pr, resp.id.with("add"), Sense::click());
                            let c = motion::with_alpha(motion::lerp_color(t.text3, t.text, motion::hover(&plus)), hov);
                            ui.painter()
                                .text(pr.center(), Align2::CENTER_CENTER, ph::PLUS, theme::regular(12.0), c);
                            let plus = plus
                                .tip(tr("Add symbol"))
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if plus.clicked() {
                                acts.push(Act::AddToSection(k));
                                plus_clicked = true;
                            }
                        }
                        if resp.clicked() && !plus_clicked {
                            acts.push(Act::Fold(k));
                        }
                        if resp.double_clicked() && !plus_clicked {
                            section_edit = Some((k, section.clone()));
                        }
                        if resp.drag_started() {
                            ui.data_mut(|d| d.insert_temp(drag_id, Some(k)));
                        }
                        resp.on_hover_cursor(egui::CursorIcon::PointingHand).context_menu(|ui| {
                            ui.set_width(200.0);
                            ui.spacing_mut().item_spacing.y = 1.0;
                            if crate::widgets::menu_item(ui, t, Some(ph::PLUS), tr("Add symbol"), "", false).clicked() {
                                acts.push(Act::AddToSection(k));
                                ui.close();
                            }
                            if crate::widgets::menu_item(ui, t, Some(ph::PENCIL_SIMPLE), tr("Rename"), "", false)
                                .clicked()
                            {
                                section_edit = Some((k, section.clone()));
                                ui.close();
                            }
                            if crate::widgets::menu_danger(ui, t, Some(ph::TRASH), tr("Remove section")).clicked() {
                                acts.push(Act::RemoveSection(k));
                                ui.close();
                            }
                        });
                    }
                    Item::Symbol(s) => {
                        if let Some((fold, open)) = next.take() {
                            rows = crate::widgets::drawer(ui, fold, open);
                            hidden = rows.is_none();
                        }
                        if hidden {
                            continue;
                        }
                        let active = self.chart.symbol.id == s.id;
                        if let Some(r) = skipped(ui, k) {
                            cursor::mark(ui, cursor::Spot::watch(&s.id), r);
                            keys.row(ui, t, s.id.clone(), r.with_min_x(r.left() - ROW_OUT), active);
                            slots.push((k, r));
                            continue;
                        }
                        let (last, chg, col) = price(s);
                        let flag = self.flag_of(&s.id);
                        let stale = self.stale_quote(s, now_ms);
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click_and_drag());
                        slots.push((k, rect));
                        keys.row(ui, t, s.id.clone(), rect.with_min_x(rect.left() - ROW_OUT), active);
                        // The pointer, not `hovered()`: the × button on top would
                        // otherwise take the hover, hide itself and flicker.
                        // The wash reaches past the row's left edge, over its flag.
                        let wash = rect.with_min_x(rect.left() - ROW_OUT);
                        let fz = Rect::from_center_size(pos2(rect.left() + FLAG_X, rect.center().y), vec2(16.0, 24.0));
                        let inside = ui.rect_contains_pointer(wash) && dragging.is_none();
                        let hov = motion::toggle(ui.ctx(), resp.id, inside, motion::MICRO);
                        let lifted = dragging == Some(k);
                        // The agent putting it in or taking it out.
                        let spot = cursor::Spot::watch(&s.id);
                        cursor::mark(ui, spot, rect);
                        let mut p = ui.painter().clone();
                        p.multiply_opacity(cursor::shown(ui, spot));
                        let p = &p;
                        p.rect_filled(wash, CornerRadius::same(6), motion::with_alpha(t.hover_wash(), hov));
                        if active {
                            p.rect_filled(wash, CornerRadius::same(6), t.accent_soft());
                        }
                        if lifted {
                            p.rect_stroke(
                                wash,
                                CornerRadius::same(6),
                                Stroke::new(1.0, t.accent.gamma_multiply(0.6)),
                                egui::StrokeKind::Inside,
                            );
                        }
                        let y = rect.center().y;
                        ui.data_mut(|d| d.insert_temp(right_id, rect.right()));
                        let name_font = theme::medium(13.0);
                        self.logos.paint(p, t, s, pos2(rect.left() + 25.0, y), 9.0);
                        let room = name_right - rect.left() - 40.0;
                        let name = crate::format::elide_to(p, s.ticker(), &name_font, room);
                        p.text(
                            pos2(rect.left() + 40.0, y),
                            Align2::LEFT_CENTER,
                            name,
                            name_font,
                            if active { t.accent } else { t.text },
                        );
                        if show_last {
                            p.text(
                                pos2(col_last, y),
                                Align2::RIGHT_CENTER,
                                &last,
                                theme::regular(13.0),
                                if stale.is_some() { t.text3 } else { t.text },
                            );
                        }
                        // The flag at the left edge: its colour when set, an
                        // outline on hover to set one (the colour used last).
                        if flag.is_some() || inside {
                            let fr = ui.interact(fz, resp.id.with("flag"), Sense::click());
                            match flag {
                                Some(f) => {
                                    use crate::claude::cursor;
                                    let spot = cursor::Spot::flag(&s.id);
                                    cursor::mark(ui, spot, fz);
                                    let c = motion::with_alpha(f.color(), cursor::shown(ui, spot));
                                    paint_flag(ui.painter(), fz.center(), 13.0, c);
                                }
                                None => {
                                    // Only a hint of the colour on hover; it's full once flagged.
                                    let c = motion::lerp_color(t.text3, last_flag.color(), 0.4 * motion::hover(&fr));
                                    paint_flag_outline(ui.painter(), fz.center(), 13.0, motion::with_alpha(c, hov));
                                }
                            }
                            let tip = if flag.is_some() { tr("Remove flag") } else { tr("Flag") };
                            let fr = fr.tip(tip).on_hover_cursor(egui::CursorIcon::PointingHand);
                            if fr.clicked() {
                                acts.push(Act::SetFlag(
                                    s.clone(),
                                    if flag.is_some() { None } else { Some(last_flag) },
                                ));
                                continue;
                            }
                        }
                        if inside {
                            let x = Rect::from_center_size(pos2(rect.right() - 12.0, y), vec2(20.0, 20.0));
                            let xr = ui.interact(x, resp.id.with("x"), Sense::click());
                            let c = motion::with_alpha(motion::lerp_color(t.text3, t.neg, motion::hover(&xr)), hov);
                            ui.painter()
                                .text(x.center(), Align2::CENTER_CENTER, ph::X, theme::regular(12.0), c);
                            if xr.clicked() {
                                acts.push(match view {
                                    Some(_) => Act::SetFlag(s.clone(), None),
                                    None => Act::Remove(k),
                                });
                                continue;
                            }
                        } else if show_chg {
                            p.text(pos2(col_chg, y), Align2::RIGHT_CENTER, &chg, theme::regular(13.0), col);
                        }
                        if resp.drag_started() {
                            ui.data_mut(|d| d.insert_temp(drag_id, Some(k)));
                        }
                        let tip = match stale {
                            Some(d) => crate::tip::titled(
                                &s.description,
                                &trf!("No new prices for {}", crate::format::span(d)),
                            ),
                            None => s.description.clone(),
                        };
                        let resp = resp.tip(tip).on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.clicked() {
                            acts.push(Act::Pick(s.clone()));
                        }
                        resp.context_menu(|ui| {
                            ui.set_width(220.0);
                            ui.spacing_mut().item_spacing.y = 1.0;
                            let w = crate::widgets::menu_item;
                            if w(ui, t, Some(ph::CHART_LINE), tr("Open chart"), "", false).clicked() {
                                acts.push(Act::Open(s.clone()));
                                ui.close();
                            }
                            if w(ui, t, Some(ph::BROWSERS), tr("Open in new workspace"), "", false).clicked() {
                                acts.push(Act::PickNew(s.clone()));
                                ui.close();
                            }
                            crate::widgets::submenu(ui, t, Some(crate::widgets::FLAG_ICON), tr("Flag"), 170.0, |ui| {
                                for f in Flag::ALL {
                                    let paint =
                                        |p: &egui::Painter, r: Rect, _| paint_flag(p, r.center(), 14.0, f.color());
                                    let on = flag == Some(f);
                                    if crate::widgets::menu_item_painted_trailing(ui, t, paint, tr(f.name()), on, 0.0)
                                        .clicked()
                                    {
                                        acts.push(Act::SetFlag(s.clone(), if on { None } else { Some(f) }));
                                        ui.close();
                                    }
                                }
                                if flag.is_some() {
                                    crate::widgets::menu_rule(ui, t);
                                    if crate::widgets::menu_item(ui, t, Some(ph::X), tr("Remove flag"), "", false)
                                        .clicked()
                                    {
                                        acts.push(Act::SetFlag(s.clone(), None));
                                        ui.close();
                                    }
                                }
                            });
                            if view.is_none()
                                && w(ui, t, Some(ph::ARROW_LINE_UP), tr("Move to top"), "", false).clicked()
                            {
                                acts.push(Act::ToTop(k));
                                ui.close();
                            }
                            if view.is_none() && !sections.is_empty() {
                                crate::widgets::submenu(ui, t, Some(ph::ROWS), tr("Move to section"), 180.0, |ui| {
                                    for (at, name) in &sections {
                                        if crate::widgets::menu_item(ui, t, None, name, "", false).clicked() {
                                            acts.push(Act::ToSection(k, Some(*at)));
                                            ui.close();
                                        }
                                    }
                                    if crate::widgets::menu_item(ui, t, None, tr("No section"), "", false).clicked() {
                                        acts.push(Act::ToSection(k, None));
                                        ui.close();
                                    }
                                });
                            }
                            if view.is_none()
                                && crate::widgets::menu_danger(ui, t, Some(ph::TRASH), tr("Remove from watchlist"))
                                    .clicked()
                            {
                                acts.push(Act::Remove(k));
                                ui.close();
                            }
                        });
                    }
                }
            }
            if let Some(d) = rows.take() {
                d.end(ui);
            }
            // While dragging: a line where the row will land; dropping moves
            // it. Over the workspace row, the row shows where it goes instead.
            // A colour's list isn't reordered.
            if let Some(from) = dragging {
                let y = ui.input(|i| i.pointer.interact_pos().map(|p| p.y));
                if let Some(y) = y {
                    let slot = slots
                        .iter()
                        .find(|(_, r)| y < r.center().y)
                        .map(|(k, _)| *k)
                        .unwrap_or(list.items.len());
                    let line_y = slots
                        .iter()
                        .find(|(k, _)| *k == slot)
                        .map(|(_, r)| r.top())
                        .or_else(|| slots.last().map(|(_, r)| r.bottom()));
                    if let Some(ly) = line_y
                        && view.is_none()
                        && to_bar.is_none()
                    {
                        let r = ui.max_rect();
                        ui.painter()
                            .hline(r.x_range().shrink(4.0), ly, Stroke::new(2.0, t.accent));
                    }
                    if ui.input(|i| i.pointer.any_released()) {
                        if let Some(s) = &to_bar {
                            acts.push(Act::PickNew(s.clone()));
                        } else if view.is_none() && !over_bar {
                            acts.push(Act::Move(from, slot));
                        }
                        ui.data_mut(|d| d.insert_temp::<Option<usize>>(drag_id, None));
                    }
                } else {
                    ui.data_mut(|d| d.insert_temp::<Option<usize>>(drag_id, None));
                }
            }
            keys.end(ui);
        });

        let released = ui.input(|i| i.pointer.any_released());
        // The held symbol rides with the pointer.
        if let Some(Item::Symbol(s)) = dragging.and_then(|k| list.items.get(k))
            && let Some(at) = pointer
            && !released
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            self.drag_chip(ui, t, s, at, to_bar.is_some());
        }
        let held = to_bar.filter(|_| !released);
        let pass = ui.ctx().cumulative_pass_nr();
        self.ws.incoming = held.map(|s| (s.ticker().to_string(), pass));

        let mut changed = false;
        for a in acts {
            let items = &mut self.watchlists[self.active_list].items;
            match a {
                Act::Pick(s) => self.pick_symbol(s),
                Act::Open(s) => self.open_on_chart(s),
                Act::PickNew(s) => self.open_in_new_workspace(s),
                Act::Remove(k) => {
                    items.remove(k);
                    changed = true;
                }
                Act::ToTop(k) => {
                    let it = items.remove(k);
                    items.insert(0, it);
                    changed = true;
                }
                Act::ToSection(k, at) => {
                    let it = items.remove(k);
                    let to = match at {
                        Some(at) if at > k => at,
                        Some(at) => at + 1,
                        None => 0,
                    };
                    items.insert(to.min(items.len()), it);
                    changed = true;
                }
                Act::Move(from, to) => {
                    if from < items.len() && to != from && to != from + 1 {
                        let it = items.remove(from);
                        let to = if to > from { to - 1 } else { to };
                        items.insert(to.min(items.len()), it);
                        changed = true;
                    }
                }
                Act::Fold(k) => {
                    if let Some(Item::Section { collapsed, .. }) = items.get_mut(k) {
                        *collapsed = !*collapsed;
                        changed = true;
                    }
                }
                Act::RenameSection(k) => {
                    if let (Some((_, text)), Some(Item::Section { section, .. })) = (&section_edit, items.get_mut(k))
                        && !text.trim().is_empty()
                    {
                        *section = text.trim().to_string();
                        changed = true;
                    }
                    section_edit = None;
                }
                Act::RemoveSection(k) => {
                    items.remove(k);
                    changed = true;
                }
                Act::AddToSection(k) => {
                    let list = self.watchlists[self.active_list].id;
                    self.modal = Some(crate::dialogs::Modal::Symbol(
                        crate::dialogs::SymbolSearch::adding_to_section(list, k),
                    ));
                }
                Act::SetFlag(s, f) => self.set_flag(&s, f),
                Act::Undo(Undo::Unflagged(s, f)) => self.set_flag(&s, Some(f)),
                Act::Undo(Undo::Cleared(id, items)) => {
                    // Something new went in since: that's the list now.
                    if let Some(l) = self.watchlists.iter_mut().find(|l| l.id == id)
                        && l.items.is_empty()
                    {
                        l.items = items;
                        changed = true;
                    }
                }
                Act::Undo(Undo::Imported(id, placed)) => self.take_out(id, &placed),
                Act::StopImport(id) => self.stop_import(id),
                Act::Undo(Undo::Removed(id, k, item)) => {
                    if let Some(l) = self.watchlists.iter_mut().find(|l| l.id == id) {
                        l.items.insert(k.min(l.items.len()), item);
                        changed = true;
                    }
                }
            }
        }
        ui.data_mut(|d| d.insert_temp(section_edit_id, section_edit));
        if changed {
            self.save_watchlists();
        }
    }
}

impl App {
    /// A dragged row's card under the pointer: its logo and ticker on a
    /// small raised card, ringed in the accent over the workspace row
    /// (where dropping opens it in a new workspace).
    fn drag_chip(&self, ui: &Ui, t: &Theme, s: &Symbol, at: Pos2, to_bar: bool) {
        let ctx = ui.ctx();
        let id = egui::Id::new("watchlist-drag-chip");
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, id));
        let color = if to_bar { t.accent } else { t.text };
        let g = p.layout_no_wrap(s.ticker().to_string(), theme::medium(13.0), color);
        let size = vec2(g.size().x + 42.0, 30.0);
        // Below and right of the pointer; left of it near the window's edge
        // (the watchlist sits at the right).
        let mut min = at + vec2(14.0, 10.0);
        if min.x + size.x > ctx.content_rect().right() - 6.0 {
            min.x = at.x - 10.0 - size.x;
        }
        let r = Rect::from_min_size(min, size);
        let radius = CornerRadius::same(8);
        p.add(ui.visuals().popup_shadow.as_shape(r, radius));
        p.rect_filled(r, radius, t.popup());
        if to_bar {
            p.rect_filled(r, radius, t.accent_soft());
        }
        let ring = if to_bar { t.accent.gamma_multiply(0.7) } else { t.edge() };
        p.rect_stroke(r, radius, Stroke::new(1.0, ring), egui::StrokeKind::Inside);
        self.logos.paint(&p, t, s, pos2(r.left() + 17.0, r.center().y), 9.0);
        p.galley(pos2(r.left() + 32.0, r.center().y - g.size().y / 2.0), g, color);
    }
}

/// The list's name as a button: a soft wash on hover and while its menu is
/// open, and a caret that turns.
fn title_button(ui: &mut Ui, t: &Theme, name: &str, flag: Option<Flag>) -> egui::Response {
    let font = theme::semibold(14.0);
    let g = ui.painter().layout_no_wrap(name.to_string(), font, t.text);
    // A colour's list has its flag before the name.
    let lead = if flag.is_some() { 20.0 } else { 0.0 };
    let width = (g.size().x + 40.0 + lead).min(ui.available_width());
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let hover = motion::toggle(ui.ctx(), resp.id, resp.hovered() || open, motion::MICRO);
    let turn = motion::glide(ui.ctx(), resp.id.with("caret"), open);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(8), motion::with_alpha(t.hover_wash(), hover));
    if let Some(f) = flag {
        paint_flag(p, pos2(rect.left() + 16.0, rect.center().y), 14.0, f.color());
    }
    let room = rect.width() - 36.0 - lead;
    let shown = crate::format::elide_to(p, name, &theme::semibold(14.0), room);
    p.text(
        pos2(rect.left() + 8.0 + lead, rect.center().y),
        Align2::LEFT_CENTER,
        shown,
        theme::semibold(14.0),
        t.text,
    );
    let caret = pos2(rect.right() - 14.0, rect.center().y);
    crate::widgets::turned(p, caret, ph::CARET_DOWN, turn * std::f32::consts::PI, 11.5, t.text2);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .tip(tr("List menu (double-click to rename)"))
}

/// A list's name as a tab in the switcher: lit when it's the open list.
fn list_tab(ui: &mut Ui, t: &Theme, text: &str, on: bool, sense: egui::Sense) -> egui::Response {
    let font = theme::medium(12.5);
    let g = ui.painter().layout_no_wrap(text.to_string(), font, t.text);
    let w = (g.size().x + 20.0).min(180.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), sense);
    let hover = motion::toggle(ui.ctx(), resp.id.with("h"), resp.hovered(), motion::MICRO);
    let on_k = motion::toggle(ui.ctx(), resp.id.with("on"), on, motion::MICRO);
    let p = ui.painter();
    // The same corners as the other controls, not a pill.
    let r = egui::CornerRadius::same(7);
    p.rect_filled(rect, r, motion::with_alpha(t.hover_wash(), hover * (1.0 - on_k)));
    if on_k > 0.0 {
        p.rect(
            rect,
            r,
            motion::with_alpha(t.hover, on_k),
            Stroke::new(1.0, motion::with_alpha(t.edge(), on_k)),
            egui::StrokeKind::Inside,
        );
    }
    let c = motion::lerp_color(motion::lerp_color(t.text3, t.text2, hover), t.text, on_k);
    let label = crate::format::elide_to(p, text, &theme::medium(12.5), w - 20.0);
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        theme::medium(12.5),
        c,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A colour's list as a tab in the switcher: its flag, lit when open.
fn flag_tab(ui: &mut Ui, t: &Theme, f: Flag, on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 26.0), egui::Sense::click());
    let hover = motion::toggle(ui.ctx(), resp.id.with("h"), resp.hovered(), motion::MICRO);
    let on_k = motion::toggle(ui.ctx(), resp.id.with("on"), on, motion::MICRO);
    let p = ui.painter();
    let r = egui::CornerRadius::same(7);
    p.rect_filled(rect, r, motion::with_alpha(t.hover_wash(), hover * (1.0 - on_k)));
    if on_k > 0.0 {
        p.rect(
            rect,
            r,
            motion::with_alpha(t.hover, on_k),
            Stroke::new(1.0, motion::with_alpha(t.edge(), on_k)),
            egui::StrokeKind::Inside,
        );
    }
    paint_flag(p, rect.center(), 15.0, f.color());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// How far a watchlist row's highlight reaches past its left edge (into
/// the panel's margin), so the row's flag sits inside it.
const ROW_OUT: f32 = 8.0;

/// Where a row's flag is centred, from the row's left edge.
const FLAG_X: f32 = 4.0;

/// A filled flag in its colour, centred on `at`: a banner with a notch cut
/// into its right side, `size` wide.
pub(crate) fn paint_flag(p: &egui::Painter, at: egui::Pos2, size: f32, color: Color32) {
    // egui fills only convex shapes, so the flag is two halves that meet
    // (and overlap a pixel) on the notch's line.
    let g = FlagShape::new(at, size);
    let e = 1.0;
    let x = g.notch - (g.x1 - g.notch) * e / (g.mid - g.y0);
    let top = [
        pos2(g.x0, g.y0),
        pos2(g.x1, g.y0),
        pos2(x, g.mid + e),
        pos2(g.x0, g.mid + e),
    ];
    let bottom = [
        pos2(g.x0, g.mid - e),
        pos2(x, g.mid - e),
        pos2(g.x1, g.y1),
        pos2(g.x0, g.y1),
    ];
    let (rl, rt) = (g.round, g.round * 0.8);
    p.add(egui::Shape::convex_polygon(
        round_corners(&top, &[rl, rt, 0.0, 0.0]),
        color,
        Stroke::NONE,
    ));
    p.add(egui::Shape::convex_polygon(
        round_corners(&bottom, &[0.0, 0.0, rt, rl]),
        color,
        Stroke::NONE,
    ));
}

/// The same flag as an outline (the hover hint to set one).
pub(crate) fn paint_flag_outline(p: &egui::Painter, at: egui::Pos2, size: f32, color: Color32) {
    let g = FlagShape::new(at, size - 1.0);
    let pts = [
        pos2(g.x0, g.y0),
        pos2(g.x1, g.y0),
        pos2(g.notch, g.mid),
        pos2(g.x1, g.y1),
        pos2(g.x0, g.y1),
    ];
    let (rl, rt) = (g.round, g.round * 0.8);
    p.add(egui::Shape::closed_line(
        round_corners(&pts, &[rl, rt, 0.0, rt, rl]),
        Stroke::new(1.2, color),
    ));
}

/// Where a flag's edges fall.
struct FlagShape {
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
    mid: f32,
    notch: f32,
    round: f32,
}

impl FlagShape {
    fn new(at: egui::Pos2, w: f32) -> Self {
        let h = w * 0.72;
        Self {
            x0: at.x - w / 2.0,
            x1: at.x + w / 2.0,
            y0: at.y - h / 2.0,
            y1: at.y + h / 2.0,
            mid: at.y,
            notch: at.x + w / 2.0 - w * 0.24,
            round: (h * 0.14).max(1.0),
        }
    }
}

/// `pts` with each corner rounded by its radius (0 keeps it sharp).
fn round_corners(pts: &[egui::Pos2], radii: &[f32]) -> Vec<egui::Pos2> {
    let n = pts.len();
    let mut out = Vec::with_capacity(n * 6);
    for i in 0..n {
        let (a, c, b) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
        let (u, v) = ((a - c).normalized(), (b - c).normalized());
        let half = u.dot(v).clamp(-1.0, 1.0).acos() / 2.0;
        if radii[i] <= 0.0 || half < 1e-3 {
            out.push(c);
            continue;
        }
        // How far along each edge the curve starts, kept within half of it.
        let d = (radii[i] / half.tan()).min(0.5 * (a - c).length().min((b - c).length()));
        let r = d * half.tan();
        let centre = c + (u + v).normalized() * (r / half.sin());
        let (from, to) = ((c + u * d - centre).angle(), (c + v * d - centre).angle());
        let mut sweep = to - from;
        if sweep > std::f32::consts::PI {
            sweep -= std::f32::consts::TAU;
        } else if sweep < -std::f32::consts::PI {
            sweep += std::f32::consts::TAU;
        }
        for k in 0..=5 {
            let ang = from + sweep * k as f32 / 5.0;
            out.push(centre + r * egui::Vec2::angled(ang));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lists saved before sections (plain symbol arrays) still load, and
    /// sections round-trip.
    #[test]
    fn old_lists_load_and_sections_round_trip() {
        let old = serde_json::to_string(&opentern_core::starter_watchlist()[..2]).unwrap();
        let items: Vec<Item> = serde_json::from_str(&old).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|i| matches!(i, Item::Symbol(_))));
        let mut with = items.clone();
        with.insert(
            1,
            Item::Section {
                section: "Majors".into(),
                collapsed: true,
            },
        );
        let back: Vec<Item> = serde_json::from_str(&serde_json::to_string(&with).unwrap()).unwrap();
        assert_eq!(back, with);
        let w = Watchlist {
            id: 1,
            name: "x".into(),
            items: back,
        };
        assert_eq!(w.symbols().len(), 2);
        assert_eq!(w.sections(), vec![(1, "Majors".to_string())]);
    }
}

#[cfg(test)]
mod flag_tests {
    use super::*;
    use crate::drive::Driver;

    /// The row menu's Flag lines up with its other rows, and its colours
    /// open right beside it, not across the screen (issue #41 review).
    #[test]
    fn the_flag_menu_opens_beside_its_row() {
        let mut d = Driver::new("watch-flag-menu");
        d.frame(vec![]);
        let btc = d.app.watchlist()[0].clone();
        let r = d.text_rect(btc.ticker()).expect("the first row");
        d.right_click(r.center());
        let open = d.text_rect(tr("Open chart")).expect("the row menu");
        let flag = d.text_rect(tr("Flag")).expect("its Flag row");
        assert!((flag.left() - open.left()).abs() < 0.5, "{flag:?} vs {open:?}");
        d.move_to(flag.center());
        d.frame(vec![]);
        let red = d.text_rect(tr("Red")).expect("the colours");
        let pink = d.text_rect(tr("Pink")).expect("the last colour");
        // Next to the row, on whichever side has room, and its first
        // colour level with it.
        assert!((red.left() - flag.left()).abs() < 260.0, "{red:?} vs {flag:?}");
        assert!((red.center().y - flag.center().y).abs() < 12.0, "{red:?} vs {flag:?}");
        assert!(pink.top() > red.top());
    }

    /// A section header shows a "+" at its right while pointed at: it opens
    /// symbol search for that section and doesn't fold it.
    #[test]
    fn a_section_header_plus_adds_to_it() {
        let mut d = Driver::new("watch-section-plus");
        d.frame(vec![]);
        let btc = d.app.watchlist()[0].clone();
        let list_id = d.app.watchlists[d.app.active_list].id;
        d.app.watchlists[d.app.active_list].items = vec![
            Item::Symbol(btc),
            Item::Section {
                section: "Majors".into(),
                collapsed: false,
            },
        ];
        d.app.save_watchlists();
        d.frame(vec![]);
        let header = d.text_rect("MAJORS").expect("the Majors header");
        d.move_to(header.center());
        d.frame(vec![]);
        let plus = d
            .text_rects(ph::PLUS)
            .into_iter()
            .find(|r| (r.center().y - header.center().y).abs() < 6.0)
            .expect("the header's +");
        d.click(plus.center());
        d.frame(vec![]);
        match &d.app.modal {
            Some(crate::dialogs::Modal::Symbol(s)) => assert!(
                s.purpose
                    == crate::dialogs::SymbolPick::Section {
                        list: list_id,
                        header: 1
                    },
                "for Majors"
            ),
            _ => panic!("symbol search opens"),
        }
        assert!(matches!(
            d.app.watchlists[d.app.active_list].items[1],
            Item::Section { collapsed: false, .. }
        ));
        assert_eq!(d.app.panics, 0);
    }

    /// A new section's name starts selected: typing replaces it.
    #[test]
    fn a_new_sections_name_is_typed_over() {
        let mut d = Driver::new("watch-section-name");
        d.frame(vec![]);
        let name = d.app.watchlists[d.app.active_list].name.clone();
        let title = d.text_rect(&name).expect("the list's name");
        d.click(title.center());
        let item = d.text_rect(tr("Add section")).expect("its menu");
        d.click(item.center());
        d.frame(vec![]);
        for ch in "Alts".chars() {
            d.frame(vec![egui::Event::Text(ch.to_string())]);
        }
        d.key(egui::Key::Enter, egui::Modifiers::NONE);
        d.frame(vec![]);
        assert!(
            matches!(
                d.app.watchlists[d.app.active_list].items.last(),
                Some(Item::Section { section, .. }) if section == "Alts"
            ),
            "{:?}",
            d.app.watchlists[d.app.active_list].items.last()
        );
        assert_eq!(d.app.panics, 0);
    }

    /// Clear list, beside Delete list: the list stays (its name and id)
    /// with nothing in it, saved so; Ctrl+Z brings every row back in its
    /// place. An empty list doesn't offer it.
    #[test]
    fn clear_list_empties_it_and_undo_brings_it_back() {
        let mut d = Driver::new("watch-clear-list");
        d.frame(vec![]);
        let k = d.app.active_list;
        let (id, name) = (d.app.watchlists[k].id, d.app.watchlists[k].name.clone());
        d.app.watchlists[k].items.insert(
            1,
            Item::Section {
                section: "Majors".into(),
                collapsed: false,
            },
        );
        d.app.save_watchlists();
        let before = d.app.watchlists[k].items.clone();
        assert!(before.len() > 2);
        let open_menu = |d: &mut Driver| {
            let title = d
                .text_rects(&name)
                .into_iter()
                .min_by(|a, b| a.top().total_cmp(&b.top()));
            d.click(title.expect("the list's name").center());
            d.frame(vec![]);
        };
        open_menu(&mut d);
        let clear = d.text_rect(tr("Clear list")).expect("Clear list in the menu");
        assert!(d.text_rect(tr("Delete list")).is_none(), "one list: no Delete list");
        d.click(clear.center());
        d.frame(vec![]);
        let k = d
            .app
            .watchlists
            .iter()
            .position(|l| l.id == id)
            .expect("the list stays");
        assert_eq!(d.app.watchlists[k].name, name);
        assert!(d.app.watchlists[k].items.is_empty(), "emptied");
        let saved = &d
            .app
            .store
            .watchlists()
            .iter()
            .find(|l| l.id == id)
            .expect("saved")
            .json;
        assert_eq!(saved, "[]");
        // Ctrl+Z right after: back as it was.
        d.key(egui::Key::Z, egui::Modifiers::COMMAND);
        d.frame(vec![]);
        assert_eq!(d.app.watchlists[k].items, before, "undone");
        // Empty: nothing to clear.
        d.app.watchlists[k].items.clear();
        d.frame(vec![]);
        open_menu(&mut d);
        assert!(d.text_rect(tr("Clear list")).is_none());
        assert_eq!(d.app.panics, 0);
    }

    /// Ctrl+Z only touches the open list: a cleared one comes back however
    /// much changed in the others, but not once something new is in it.
    #[test]
    fn a_cleared_list_waits_for_its_own_undo() {
        let mut d = Driver::new("watch-clear-undo");
        d.frame(vec![]);
        let k = d.app.active_list;
        let before = d.app.watchlists[k].items.clone();
        let other: Vec<Item> = before.iter().take(3).cloned().collect();
        let ctx = d.ctx.clone();
        d.app.new_watchlist(&ctx);
        d.frame(vec![]);
        // Its name is being typed: Enter keeps it.
        d.key(egui::Key::Enter, egui::Modifiers::NONE);
        d.frame(vec![]);
        let o = d.app.active_list;
        assert_ne!(o, k);
        d.app.watchlists[o].items = other.clone();
        let clear = |d: &mut Driver, k: usize| {
            d.app.active_list = k;
            (0..3).for_each(|_| d.frame(vec![]));
            let name = d.app.watchlists[k].name.clone();
            let title = d
                .text_rects(&name)
                .into_iter()
                .min_by(|a, b| a.top().total_cmp(&b.top()));
            d.click(title.expect("the list's name").center());
            d.frame(vec![]);
            let c = d.text_rect(tr("Clear list")).expect("Clear list in the menu");
            d.click(c.center());
            d.frame(vec![]);
            assert!(d.app.watchlists[k].items.is_empty());
        };
        let undo = |d: &mut Driver, k: usize| {
            d.app.active_list = k;
            (0..3).for_each(|_| d.frame(vec![]));
            d.key(egui::Key::Z, egui::Modifiers::COMMAND);
            d.frame(vec![]);
        };
        clear(&mut d, k);
        clear(&mut d, o);
        undo(&mut d, k);
        assert_eq!(d.app.watchlists[k].items, before, "its own, not the last one cleared");
        assert!(d.app.watchlists[o].items.is_empty(), "the other waits");
        undo(&mut d, o);
        assert_eq!(d.app.watchlists[o].items, other);
        // Refilled: Ctrl+Z leaves what's new alone.
        clear(&mut d, o);
        d.app.watchlists[o].items = before[..1].to_vec();
        undo(&mut d, o);
        assert_eq!(d.app.watchlists[o].items, before[..1].to_vec());
        assert_eq!(d.app.panics, 0);
    }

    /// A section's Add symbol opens symbol search for that section, and
    /// what's picked lands at the section's end, not the list's. A symbol
    /// already in the list moves there, and a folded section opens.
    #[test]
    fn a_section_adds_a_symbol_to_itself() {
        let mut d = Driver::new("watch-section-add");
        d.frame(vec![]);
        let all = d.app.watchlist();
        let (btc, eth, spy, sol) = (all[0].clone(), all[1].clone(), all[3].clone(), all[2].clone());
        let sec = |name: &str, collapsed| Item::Section {
            section: name.into(),
            collapsed,
        };
        let list_id = d.app.watchlists[d.app.active_list].id;
        d.app.watchlists[d.app.active_list].items = vec![
            sec("Majors", false),
            Item::Symbol(btc.clone()),
            Item::Symbol(eth.clone()),
            sec("Stocks", false),
            Item::Symbol(spy.clone()),
        ];
        d.app.save_watchlists();
        d.frame(vec![]);
        let header = d.text_rect("MAJORS").expect("the Majors header");
        d.right_click(header.center());
        let item = d.text_rect(tr("Add symbol")).expect("the header's menu");
        d.click(item.center());
        d.frame(vec![]);
        let purpose = match &d.app.modal {
            Some(crate::dialogs::Modal::Symbol(s)) => s.purpose,
            _ => panic!("symbol search opens"),
        };
        assert!(
            purpose
                == crate::dialogs::SymbolPick::Section {
                    list: list_id,
                    header: 0
                },
            "for Majors"
        );
        // The pick, as the search applies it.
        d.app.modal = None;
        d.app.add_to_section(list_id, 0, sol.clone());
        let ids = |d: &Driver| {
            d.app.watchlists[d.app.active_list]
                .items
                .iter()
                .map(|i| match i {
                    Item::Symbol(s) => s.id.clone(),
                    Item::Section { section, .. } => format!("[{section}]"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(&d),
            ["[Majors]", &btc.id, &eth.id, &sol.id, "[Stocks]", &spy.id],
            "Majors' end"
        );
        // SPY, already in Stocks, moves to Majors; folded, Majors opens.
        if let Some(Item::Section { collapsed, .. }) = d.app.watchlists[d.app.active_list].items.get_mut(0) {
            *collapsed = true;
        }
        d.app.add_to_section(list_id, 0, spy.clone());
        assert_eq!(
            ids(&d),
            ["[Majors]", &btc.id, &eth.id, &sol.id, &spy.id, "[Stocks]"],
            "moved"
        );
        assert!(matches!(
            d.app.watchlists[d.app.active_list].items[0],
            Item::Section { collapsed: false, .. }
        ));
        // Saved.
        let saved = &d.app.store.watchlists().iter().find(|l| l.id == list_id).unwrap().json;
        assert!(saved.find(&spy.id) < saved.find("Stocks"), "saved in order");
        assert_eq!(d.app.panics, 0);
    }

    /// The lists' tabs reorder: a tab dragged past another lands there,
    /// Move right on a tab's menu moves it one place, the open list stays
    /// open, and the new order is saved.
    #[test]
    fn list_tabs_reorder() {
        let mut d = Driver::new("watch-reorder-lists");
        for (id, name) in [(901, "Alpha"), (902, "Beta"), (903, "Gamma")] {
            d.app.watchlists.push(Watchlist {
                id,
                name: name.into(),
                items: Vec::new(),
            });
        }
        // Gamma open: its name is also the title, the others only tabs.
        d.app.active_list = d.app.watchlists.len() - 1;
        d.app.save_watchlists();
        d.frame(vec![]);
        let names = |d: &Driver| d.app.watchlists.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
        let saved = |d: &Driver| {
            d.app
                .store
                .watchlists()
                .iter()
                .map(|l| l.name.clone())
                .collect::<Vec<_>>()
        };
        let first = names(&d)[0].clone();
        assert_eq!(names(&d)[1..], ["Alpha", "Beta", "Gamma"]);
        // Alpha held and moved past Beta: the drop bar shows in the gap
        // after Beta, level with the tabs; let go, it lands there.
        let alpha = d.text_rect("Alpha").expect("Alpha's tab");
        let beta = d.text_rect("Beta").expect("Beta's tab");
        let to = pos2(beta.right() + 6.0, beta.center().y);
        let press = |p, pressed| egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        d.move_to(alpha.center());
        d.frame(vec![press(alpha.center(), true)]);
        for k in 1..=8 {
            d.frame(vec![egui::Event::PointerMoved(
                alpha.center() + (to - alpha.center()) * (k as f32 / 8.0),
            )]);
        }
        let bar: Pos2 = d.ctx.data(|m| m.get_temp(state_id("drop-bar"))).expect("the drop bar");
        assert!(
            (bar.y - beta.center().y).abs() < 4.0,
            "level with the tabs: {bar:?} vs {beta:?}"
        );
        assert!(bar.x > beta.right() - 2.0, "after Beta: {bar:?} vs {beta:?}");
        d.frame(vec![press(to, false)]);
        d.frame(vec![]);
        assert_eq!(names(&d), [first.as_str(), "Beta", "Alpha", "Gamma"]);
        assert_eq!(saved(&d), names(&d), "saved");
        assert_eq!(
            d.app.watchlists[d.app.active_list].name, "Gamma",
            "the open list stays open"
        );
        // Beta's menu: Move right puts it back after Alpha.
        let beta = d.text_rect("Beta").expect("Beta's tab");
        d.right_click(beta.center());
        let item = d.text_rect(tr("Move right")).expect("its menu");
        d.click(item.center());
        d.frame(vec![]);
        assert_eq!(names(&d), [first.as_str(), "Alpha", "Beta", "Gamma"]);
        assert_eq!(saved(&d), names(&d), "saved");
        assert_eq!(d.app.watchlists[d.app.active_list].name, "Gamma");
        // The last tab's menu: Move left only. (Gamma is also the title,
        // above the tabs.)
        let tab = d
            .text_rects("Gamma")
            .into_iter()
            .max_by(|a, b| a.top().total_cmp(&b.top()))
            .expect("Gamma's tab");
        d.key(egui::Key::Escape, egui::Modifiers::NONE);
        d.right_click(tab.center());
        assert!(d.text_rect(tr("Move left")).is_some());
        assert!(
            d.text_rect(tr("Move right")).is_none(),
            "the last tab has no Move right"
        );
        assert_eq!(d.app.panics, 0);
    }

    /// A tab held at the end of a row too long to show scrolls the row on,
    /// and lets go at the end: the list lands last.
    #[test]
    fn list_tab_drag_scrolls_the_row() {
        let mut d = Driver::new("watch-reorder-scroll");
        for id in 0..12 {
            d.app.watchlists.push(Watchlist {
                id: 950 + id,
                name: format!("Long list name {id}"),
                items: Vec::new(),
            });
        }
        d.app.active_list = 0;
        d.app.save_watchlists();
        d.frame(vec![]);
        let last = d.text_rect("Long list name 11").expect("the last tab");
        assert!(last.left() > d.screen.x, "the last tab starts out of view: {last:?}");
        let from = d.text_rect("Long list name 0").expect("the first tab");
        let press = |p, pressed| egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        d.move_to(from.center());
        d.frame(vec![press(from.center(), true)]);
        // Past the row's right end, then held there: without the row
        // scrolling, the tabs out of view would stay right of the pointer.
        let end = pos2(d.screen.x - 2.0, from.center().y);
        for k in 1..=8 {
            d.frame(vec![egui::Event::PointerMoved(
                from.center() + (end - from.center()) * (k as f32 / 8.0),
            )]);
        }
        for _ in 0..240 {
            d.frame(vec![egui::Event::PointerMoved(end)]);
        }
        let row = d.app.watchlists.len();
        d.frame(vec![press(end, false)]);
        d.frame(vec![]);
        assert_eq!(d.app.watchlists.len(), row);
        assert_eq!(d.app.watchlists.last().unwrap().name, "Long list name 0", "landed last");
        let last = d.text_rect("Long list name 11").expect("the last tab");
        assert!(last.right() < d.screen.x, "the row scrolled on: {last:?}");
        assert_eq!(d.app.panics, 0);
    }

    /// A row's Open in new workspace opens its chart in a new workspace at
    /// the end of the row, with no symbol search; the one shown before
    /// keeps its chart.
    #[test]
    fn a_row_opens_in_a_new_workspace() {
        let mut d = Driver::new("watch-new-ws");
        d.frame(vec![]);
        let before = d.app.chart.symbol.id.clone();
        let other = d
            .app
            .watchlist()
            .into_iter()
            .find(|s| s.id != before)
            .expect("another symbol");
        let r = d.text_rect(other.ticker()).expect("its row");
        d.right_click(r.center());
        let item = d.text_rect(tr("Open in new workspace")).expect("the row menu's item");
        d.click(item.center());
        d.frame(vec![]);
        assert_eq!(d.app.ws.list.len(), 2);
        assert_eq!(d.app.ws.current, 1, "the new one is shown");
        assert_eq!(d.app.chart.symbol.id, other.id);
        assert!(d.app.modal.is_none(), "no symbol search");
        let first = d.app.ws.list[0].saved.as_ref().expect("the first one, kept");
        assert_eq!(first.charts[0].symbol.id, before);
    }

    /// A row dragged onto the workspace row opens in a new workspace
    /// there (the row shows it while held); the list keeps its order.
    #[test]
    fn a_row_dropped_on_the_workspaces_opens_there() {
        let mut d = Driver::new("watch-drag-ws");
        d.frame(vec![]);
        let before = d.app.chart.symbol.id.clone();
        let order: Vec<String> = d.app.watchlist().iter().map(|s| s.id.clone()).collect();
        let other = d
            .app
            .watchlist()
            .into_iter()
            .find(|s| s.id != before)
            .expect("another symbol");
        let row = d.text_rect(other.ticker()).expect("its row").center();
        let bar = pos2(d.screen.x / 2.0, crate::workspaces::BAR_H / 2.0);
        d.move_to(row);
        d.frame(vec![Driver::button(row, true)]);
        for k in 1..=8 {
            d.move_to(row + (bar - row) * (k as f32 / 8.0));
        }
        d.frame(vec![]);
        assert_eq!(
            d.app.ws.incoming.as_ref().map(|(s, _)| s.as_str()),
            Some(other.ticker()),
            "the row shows where it goes"
        );
        assert!(
            d.text_rects(other.ticker())
                .iter()
                .any(|r| r.top() < crate::workspaces::BAR_H),
            "its pill in the row"
        );
        d.frame(vec![Driver::button(bar, false)]);
        d.frame(vec![]);
        assert_eq!(d.app.ws.list.len(), 2);
        assert_eq!(d.app.ws.current, 1);
        assert_eq!(d.app.chart.symbol.id, other.id);
        assert!(d.app.ws.incoming.is_none());
        let after: Vec<String> = d.app.watchlist().iter().map(|s| s.id.clone()).collect();
        assert_eq!(after, order, "not moved in the list");
        assert_eq!(d.app.panics, 0);
    }

    /// Issue #106: the watchlist has the keys from the start; ↑ ↓ walk
    /// its symbols and Enter opens one; Delete removes the row and Ctrl+Z
    /// puts it back; a click elsewhere lets go of the keys.
    #[test]
    fn arrows_walk_the_watchlist() {
        use egui::{Key, Modifiers};
        let mut d = Driver::new("watch-keys");
        d.frame(vec![]);
        assert!(crate::listnav::has(&d.ctx, state_id("keys")), "no click needed");
        let list = d.app.watchlist();
        let r = d.text_rect(list[1].ticker()).expect("the second row");
        d.click(r.center());
        assert_eq!(d.app.chart.symbol.id, list[1].id);
        d.key(Key::ArrowDown, Modifiers::NONE);
        d.frame(vec![]);
        assert_eq!(d.app.chart.symbol.id, list[1].id, "the arrows only move");
        d.key(Key::ArrowDown, Modifiers::NONE);
        d.key(Key::ArrowUp, Modifiers::NONE);
        d.key(Key::Enter, Modifiers::NONE);
        d.frame(vec![]);
        assert_eq!(d.app.chart.symbol.id, list[2].id, "Enter opens");
        // Delete, then Ctrl+Z.
        let n = d.app.watchlist().len();
        d.key(Key::Delete, Modifiers::NONE);
        assert_eq!(d.app.watchlist().len(), n - 1);
        assert!(!d.app.watching(&list[2].id));
        d.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(d.app.watchlist(), list, "back where it was");
        // A click on the chart: the keys are no longer the list's.
        d.click(d.at(0.5, 0.5));
        let before = d.app.chart.symbol.id.clone();
        d.key(Key::ArrowDown, Modifiers::NONE);
        d.key(Key::Enter, Modifiers::NONE);
        d.frame(vec![]);
        assert_eq!(d.app.chart.symbol.id, before);
        assert_eq!(d.app.panics, 0);
    }

    /// Menus take ↑ ↓ and Enter (issue #106).
    #[test]
    fn menus_work_from_the_keyboard() {
        use egui::{Key, Modifiers};
        let mut d = Driver::new("watch-menu-keys");
        d.frame(vec![]);
        let list = d.app.watchlist();
        let r = d.text_rect(list[1].ticker()).expect("the second row");
        d.right_click(r.center());
        assert!(d.text_rect(tr("Open in new workspace")).is_some());
        // Open chart, then Open in new workspace.
        d.key(Key::ArrowDown, Modifiers::NONE);
        d.key(Key::ArrowDown, Modifiers::NONE);
        d.key(Key::Enter, Modifiers::NONE);
        d.frame(vec![]);
        assert_eq!(d.app.ws.list.len(), 2);
        assert_eq!(d.app.chart.symbol.id, list[1].id);
        assert_eq!(d.app.panics, 0);
    }

    /// A row's flag sets the colour used last, a colour's list shows only
    /// its symbols (adding to it flags, sorting sorts it), and its last
    /// flag taken off goes back to the watchlist. Saved as it changes.
    #[test]
    fn flags_mark_symbols_and_make_lists() {
        let mut d = Driver::new("watch-flags");
        d.frame(vec![]);
        let list = d.app.watchlist();
        let (btc, eth) = (list[0].clone(), list[1].clone());
        // A click on the row's left edge flags it.
        let r = d.text_rect(btc.ticker()).expect("the first row");
        d.move_to(r.center());
        d.click(egui::pos2(r.left() - 41.0, r.center().y));
        assert_eq!(d.app.flag_of(&btc.id), Some(Flag::Red));
        d.app.set_flag(&eth, Some(Flag::Blue));
        assert_eq!(d.app.last_flag, Flag::Blue);

        // The red list: only its symbol, under its name.
        d.app.show_flagged(Some(Flag::Red));
        d.frame(vec![]);
        assert!(d.text_rect(tr("Red list")).is_some());
        assert!(d.text_rect(btc.ticker()).is_some());
        assert!(
            d.text_rect(eth.ticker()).is_none(),
            "the blue one isn't in the red list"
        );
        // Adding flags; the watchlist stays as it was.
        let n = d.app.watchlists[d.app.active_list].items.len();
        let spy = Symbol::bare("AMEX:SPY");
        d.app.add_to_watchlist(spy.clone());
        assert!(d.app.watching(&spy.id));
        assert_eq!(d.app.watchlists[d.app.active_list].items.len(), n);
        let ids = |a: &App| a.flagged(Flag::Red).iter().map(|s| s.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&d.app), [btc.id.clone(), spy.id.clone()]);
        // Already A–Z by symbol: a click on the heading turns it round.
        d.frame(vec![]);
        let head = d.text_rect(tr("Symbol")).expect("the Symbol heading");
        d.click(head.center());
        assert_eq!(ids(&d.app), [spy.id.clone(), btc.id.clone()]);

        // Saved, the blue flag kept apart from the red list's order.
        let saved: Vec<Flagged> = serde_json::from_str(&d.app.store.value("flags").unwrap()).unwrap();
        assert_eq!(saved.len(), 3);
        assert_eq!(App::load_flags(&d.app.store), d.app.flags);

        // A pair moved to another exchange keeps its flag.
        let to = Symbol::bare("KRAKEN:XBTUSD");
        d.app.pair_replaced(btc.clone(), to.clone());
        assert_eq!(d.app.flag_of(&to.id), Some(Flag::Red));

        // The red list emptied: back to the watchlist.
        d.app.set_flag(&to, None);
        d.app.toggle_watch(&spy);
        assert_eq!(d.app.flag_of(&spy.id), None);
        assert_eq!(d.app.flag_view, None);
        d.frame(vec![]);
        assert!(d.text_rect(eth.ticker()).is_some());
        assert_eq!(d.app.panics, 0);
    }
}

#[cfg(test)]
mod timing {
    /// A frame's cost with a long watchlist open.
    /// `cargo test --release -p opentern long_watchlist -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn long_watchlist_frame_times() {
        let mut d = crate::drive::Driver::new("long-watchlist");
        d.app.layout.widget = Some(crate::shell::Widget::Watchlist);
        let list = d.app.active_list;
        for k in 0..400 {
            let s = opentern_core::Symbol::bare(&format!("BINANCE:T{k}USDT"));
            d.app.quotes.insert(s.id.clone(), (100.0 + k as f64, 99.0));
            d.app.watchlists[list].items.push(super::Item::Symbol(s));
        }
        for _ in 0..10 {
            d.frame(vec![]);
        }
        let start = std::time::Instant::now();
        for _ in 0..60 {
            d.frame(vec![]);
        }
        println!(
            "long watchlist: {:.2} ms a frame",
            start.elapsed().as_secs_f64() * 1e3 / 60.0
        );
    }
}
