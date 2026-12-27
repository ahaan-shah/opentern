//! Arrow keys in lists and menus (issue #106).
//!
//! One list at a time has the keyboard: from a press anywhere inside it
//! until a press somewhere else, and never while a text field has the
//! cursor, a menu is open or a dialog is up. Esc stays the app's (it backs
//! out of pages). Then ↑ ↓ move a cursor (its row lit), Home and End go to
//! the ends, Page Up and Page
//! Down a screen at a time, and Enter acts on the row. A list asks for more
//! with its `Claim`: letters to jump by name, ← → for folders, F2, Delete
//! (and Ctrl+Z to put it back), the clipboard. Keys a list claims never
//! reach the app's shortcuts (`claims`), so Delete in the watchlist doesn't
//! also delete the selected drawing.
//!
//! A list takes the keyboard as it opens (shows after a frame without
//! it), and when the list that had it closes, the next list drawn takes
//! it. The row the keys went to is lit as the pointer lights a row. The
//! pointer moving over a row puts the cursor there too, but leaves nothing
//! lit behind it.
//!
//! A list calls `List::begin` before its rows (the keys act on the rows
//! of the last frame), `row` for each row, and `end` after. Menus need
//! nothing: every `widgets::menu_*` row goes through `menu_row`.

use egui::{Context, Event, Id, Key, LayerId, Rect, Ui};

use crate::theme::Theme;

/// What a list asks for beyond the arrows, Home/End, Page Up/Down and
/// Enter.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Claim {
    /// A letter jumps to the next row whose name starts with it. Without
    /// it, typing opens symbol search as anywhere else.
    pub letters: bool,
    /// ← and →.
    pub sideways: bool,
    /// F2.
    pub rename: bool,
    /// Delete and Backspace.
    pub delete: bool,
    /// Ctrl+Z (Cmd+Z on a Mac).
    pub undo: bool,
    /// Ctrl+C, X and V.
    pub clipboard: bool,
}

#[derive(Clone, Debug)]
struct Owner {
    id: Id,
    pass: u64,
    claim: Claim,
}

fn owner_id() -> Id {
    Id::new("listnav-owner")
}

fn blocked_id() -> Id {
    Id::new("listnav-blocked")
}

fn owner(ctx: &Context) -> Option<Owner> {
    ctx.data(|d| d.get_temp::<Owner>(owner_id()))
}

/// While a dialog is up, no list has the keys (set each frame by the app).
pub fn block(ctx: &Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(blocked_id(), on));
}

/// Whether list `id` has the keyboard.
pub fn has(ctx: &Context, id: Id) -> bool {
    owner(ctx).is_some_and(|o| o.id == id)
}

/// Whether keys pressed now go to list `id`: it has the keyboard and was on
/// screen last frame. For keys of its own beyond its `Claim`.
pub fn hears(ctx: &Context, id: Id) -> bool {
    let pass = ctx.cumulative_pass_nr();
    owner(ctx).is_some_and(|o| o.id == id && pass.saturating_sub(o.pass) <= 1) && free(ctx)
}

/// Puts list `id`'s cursor on `key` before `List::begin`, for a list
/// that also moves it by other means (the explorer's paste).
pub fn put_cursor<K: Clone + PartialEq + Send + Sync + 'static>(ctx: &Context, id: Id, key: Option<K>) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<State<K>>(id.with("listnav")).cursor = key);
}

/// No list has the keyboard.
pub fn release(ctx: &Context) {
    ctx.data_mut(|d| d.remove::<Owner>(owner_id()));
}

/// Gives list `id` the keyboard, as a press inside it would (after one of
/// its own menus changed it: Clear list, then Ctrl+Z).
pub fn give(ctx: &Context, id: Id) {
    let o = Owner {
        id,
        pass: ctx.cumulative_pass_nr(),
        claim: Claim::default(),
    };
    ctx.data_mut(|d| d.insert_temp(owner_id(), o));
}

/// Whether the keys can reach a list now: no text field, menu or dialog.
pub fn free(ctx: &Context) -> bool {
    !ctx.data(|d| d.get_temp::<bool>(blocked_id()).unwrap_or(false))
        && ctx.memory(|m| m.focused().is_none())
        && !egui::Popup::is_any_open(ctx)
}

/// Whether `e` is for the list that has the keyboard (which was on screen
/// last frame): the app's shortcuts leave it alone.
pub fn claims(ctx: &Context, e: &Event) -> bool {
    let pass = ctx.cumulative_pass_nr();
    owner(ctx).is_some_and(|o| pass.saturating_sub(o.pass) <= 1 && free(ctx) && wanted(o.claim, e))
}

fn wanted(c: Claim, e: &Event) -> bool {
    match e {
        Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => {
            let plain = modifiers.is_none();
            match key {
                Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End | Key::PageUp | Key::PageDown | Key::Enter => {
                    plain
                }
                Key::ArrowLeft | Key::ArrowRight => c.sideways && plain,
                Key::F2 => c.rename && plain,
                Key::Delete | Key::Backspace => c.delete && plain,
                Key::Z => c.undo && modifiers.command && !modifiers.shift && !modifiers.alt,
                _ => false,
            }
        }
        Event::Text(s) => c.letters && !s.is_empty() && s.chars().all(|ch| ch.is_alphanumeric()),
        Event::Copy | Event::Cut | Event::Paste(_) => c.clipboard,
        _ => false,
    }
}

/// What the keys did this frame, in the rows' own keys.
#[derive(Debug)]
pub struct Nav<K> {
    /// The cursor moved here by the keys.
    pub moved: Option<K>,
    pub enter: Option<K>,
    pub delete: Option<K>,
    pub rename: Option<K>,
    pub left: Option<K>,
    pub right: Option<K>,
    pub undo: bool,
    /// Copy, cut and paste, as they came (`Claim::clipboard`).
    pub clipboard: Vec<Event>,
}

impl<K> Default for Nav<K> {
    fn default() -> Self {
        Nav {
            moved: None,
            enter: None,
            delete: None,
            rename: None,
            left: None,
            right: None,
            undo: false,
            clipboard: Vec::new(),
        }
    }
}

#[derive(Clone)]
struct State<K> {
    keys: Vec<K>,
    names: Vec<String>,
    current: Option<K>,
    cursor: Option<K>,
    /// The cursor moved by the keys: its row scrolls into view.
    scroll: bool,
    /// The keys put the cursor where it is, so its row is marked. One the
    /// pointer left behind isn't: the arrows go on from there, unseen.
    keyed: bool,
    /// The pass the list was last drawn in: one that wasn't drawn last
    /// frame has just opened.
    seen: Option<u64>,
    /// Rows a screen holds, for Page Up and Page Down.
    page: usize,
}

impl<K> Default for State<K> {
    fn default() -> Self {
        State {
            keys: Vec::new(),
            names: Vec::new(),
            current: None,
            cursor: None,
            scroll: false,
            keyed: false,
            seen: None,
            page: 10,
        }
    }
}

/// One list's rows for a frame.
pub struct List<K> {
    id: Id,
    area: Rect,
    st: State<K>,
    keys: Vec<K>,
    names: Vec<String>,
    current: Option<K>,
    /// Set by `order`: the rows' order is known whole (rows drawn only
    /// in view), so `row` doesn't build it.
    whole: bool,
    owned: bool,
    heights: (f32, usize),
}

impl<K: Clone + PartialEq + Send + Sync + 'static> List<K> {
    /// Starts list `id` filling `area`: a press inside it takes the
    /// keyboard, a press outside gives it back, and the keys act on the
    /// rows as they were last frame.
    pub fn begin(ui: &Ui, id: Id, area: Rect, claim: Claim) -> (List<K>, Nav<K>) {
        let ctx = ui.ctx().clone();
        let pass = ctx.cumulative_pass_nr();
        let mut own = owner(&ctx);
        let state_id = id.with("listnav");
        let mut st: State<K> = ctx.data(|d| d.get_temp(state_id)).unwrap_or_default();
        // Just opened, or the list that had the keys closed: this one
        // takes them.
        let opened = st.seen.is_none_or(|s| pass.saturating_sub(s) > 1);
        let orphaned = own
            .as_ref()
            .is_some_and(|o| o.id != id && pass.saturating_sub(o.pass) > 1);
        if opened || orphaned {
            own = Some(Owner { id, pass, claim });
        }
        st.seen = Some(pass);
        let press = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
        if let Some(p) = press {
            let layer = ctx.layer_id_at(p);
            if area.contains(p) && layer.is_none_or(|l| l == ui.layer_id()) {
                own = Some(Owner { id, pass, claim });
            } else if own.as_ref().is_some_and(|o| o.id == id)
                && !area.contains(p)
                && layer.is_none_or(|l| l.order != egui::Order::Foreground)
            {
                // Not a press in one of its own menus.
                own = None;
            }
        }
        let owned = own.as_ref().is_some_and(|o| o.id == id);
        // Undo the list only claims since this frame went to the app's own
        // (`claims` runs first): not a second one here.
        let claim_now = Claim {
            undo: claim.undo && own.as_ref().is_some_and(|o| o.claim.undo),
            ..claim
        };
        if let Some(o) = own.as_mut().filter(|o| o.id == id) {
            o.pass = pass;
            o.claim = claim;
        }
        let mut nav = Nav::default();
        if owned && free(&ctx) {
            let events = ui.input_mut(|i| {
                let mut taken = Vec::new();
                i.events.retain(|e| {
                    let mine = wanted(claim_now, e);
                    if mine {
                        taken.push(e.clone());
                    }
                    !mine
                });
                taken
            });
            for e in events {
                // An empty list moves nothing, but Ctrl+Z can still bring
                // back what was cleared out of it.
                let undo = matches!(e, Event::Key { key: Key::Z, .. });
                if !st.keys.is_empty() || undo {
                    step(&mut st, &mut nav, &e, claim);
                }
            }
            if let Some(k) = &nav.moved {
                st.cursor = Some(k.clone());
                st.scroll = true;
                st.keyed = true;
                ctx.request_repaint();
            }
        }
        match own {
            Some(o) => ctx.data_mut(|d| {
                d.insert_temp(owner_id(), o);
            }),
            None if owner(&ctx).is_some_and(|o| o.id == id) => release(&ctx),
            None => {}
        }
        let owned = has(&ctx, id);
        let list = List {
            id,
            area,
            st,
            keys: Vec::new(),
            names: Vec::new(),
            current: None,
            whole: false,
            owned,
            heights: (0.0, 0),
        };
        (list, nav)
    }

    /// The rows in order, when only those in view are drawn: `row` then
    /// just draws and doesn't add to the order.
    pub fn order(&mut self, keys: Vec<K>) {
        self.names = vec![String::new(); keys.len()];
        self.keys = keys;
        self.whole = true;
    }

    /// One row, at `rect`. `current` marks the row the list shows as
    /// picked (the chart's symbol): the keys start from it, and it gets no
    /// outline since its own fill marks it. Returns whether the cursor is
    /// on it.
    pub fn row(&mut self, ui: &Ui, t: &Theme, key: K, rect: Rect, current: bool) -> bool {
        self.row_named(ui, t, key, rect, current, "")
    }

    /// `row` with a name for the letters to jump to (`Claim::letters`).
    pub fn row_named(&mut self, ui: &Ui, t: &Theme, key: K, rect: Rect, current: bool, name: &str) -> bool {
        let (on, lit) = self.track(ui, key, rect, current, name);
        if lit && !current {
            highlight(ui, t, rect);
        }
        on
    }

    /// `row` for one that marks the keyboard's cursor itself (a card with
    /// its own corners): nothing is painted. Returns whether to mark it.
    pub fn marked(&mut self, ui: &Ui, key: K, rect: Rect, current: bool) -> bool {
        self.track(ui, key, rect, current, "").1
    }

    /// Whether the cursor is on this row, and whether the keys put it there
    /// (under the pointer the row lights itself).
    fn track(&mut self, ui: &Ui, key: K, rect: Rect, current: bool, name: &str) -> (bool, bool) {
        if current {
            self.current = Some(key.clone());
        }
        // A press on a row puts the cursor there.
        let pressed =
            ui.input(|i| i.pointer.any_pressed() && i.pointer.press_origin().is_some_and(|p| rect.contains(p)));
        // So does the pointer moving over it, so only one row is lit.
        let visible = ui.clip_rect().intersects(rect);
        let under = visible && ui.rect_contains_pointer(rect);
        if visible && (pressed || (under && self.owned && ui.input(|i| i.pointer.is_moving()))) {
            self.st.cursor = Some(key.clone());
            self.st.keyed = false;
        }
        let on = self.st.cursor.as_ref() == Some(&key);
        if on && self.st.scroll {
            ui.scroll_to_rect(rect, None);
            self.st.scroll = false;
        }
        if !self.whole {
            self.keys.push(key);
            self.names.push(name.to_lowercase());
        }
        self.heights.0 += rect.height();
        self.heights.1 += 1;
        (on, on && self.owned && self.st.keyed && !under)
    }

    /// For rows drawn only in view (`order`): scrolls to the cursor's row
    /// when the keys took it out of view. `first` is the first drawn row's
    /// rect (row `start`), `stride` the distance between rows.
    pub fn scroll_rows(&mut self, ui: &Ui, start: usize, first: Rect, stride: f32) {
        if !self.st.scroll {
            return;
        }
        let Some(i) = self
            .st
            .cursor
            .as_ref()
            .and_then(|c| self.keys.iter().position(|k| k == c))
        else {
            return;
        };
        let dy = (i as f32 - start as f32) * stride;
        ui.scroll_to_rect(first.translate(egui::vec2(0.0, dy)), None);
        self.st.scroll = false;
    }

    /// The row after `key` (before it, at the end) as of last frame: where
    /// the cursor goes when `key`'s row is deleted.
    pub fn neighbor(&self, key: &K) -> Option<K> {
        let i = self.st.keys.iter().position(|k| k == key)?;
        self.st
            .keys
            .get(i + 1)
            .or(i.checked_sub(1).and_then(|j| self.st.keys.get(j)))
            .cloned()
    }

    /// Puts the cursor on `key` (and its row in view).
    pub fn set_cursor(&mut self, key: K) {
        self.st.cursor = Some(key);
        self.st.scroll = true;
        self.st.keyed = true;
    }

    /// Keeps the rows for the next frame's keys.
    pub fn end(mut self, ui: &Ui) {
        if self.heights.1 > 0 {
            let row = self.heights.0 / self.heights.1 as f32;
            self.st.page = ((self.area.height().min(ui.clip_rect().height()) / row.max(1.0)) as usize)
                .saturating_sub(1)
                .max(1);
        }
        self.st.keys = self.keys;
        self.st.names = self.names;
        self.st.current = self.current;
        let id = self.id.with("listnav");
        ui.ctx().data_mut(|d| d.insert_temp(id, self.st));
    }
}

/// Applies one key to the cursor.
fn step<K: Clone + PartialEq>(st: &mut State<K>, nav: &mut Nav<K>, e: &Event, claim: Claim) {
    let n = st.keys.len();
    // Where the keys start: the cursor (moved this frame or before), else
    // the list's own pick.
    let at = nav
        .moved
        .as_ref()
        .or(st.cursor.as_ref())
        .and_then(|c| st.keys.iter().position(|k| k == c))
        .or_else(|| st.current.as_ref().and_then(|c| st.keys.iter().position(|k| k == c)));
    let here = at.and_then(|i| st.keys.get(i).cloned());
    let go = |i: usize, nav: &mut Nav<K>| {
        if let Some(k) = st.keys.get(i.min(n.saturating_sub(1))) {
            nav.moved = Some(k.clone());
        }
    };
    match e {
        Event::Key { key, .. } => match key {
            Key::ArrowDown => go(at.map_or(0, |i| i + 1), nav),
            Key::ArrowUp => go(at.map_or(0, |i| i.saturating_sub(1)), nav),
            Key::PageDown => go(at.map_or(0, |i| i + st.page), nav),
            Key::PageUp => go(at.map_or(0, |i| i.saturating_sub(st.page)), nav),
            Key::Home => go(0, nav),
            Key::End => go(n.saturating_sub(1), nav),
            Key::Enter => nav.enter = here,
            Key::F2 => nav.rename = here,
            Key::Delete | Key::Backspace => nav.delete = here,
            Key::ArrowLeft => nav.left = here,
            Key::ArrowRight => nav.right = here,
            Key::Z => nav.undo = true,
            _ => {}
        },
        Event::Text(s) if claim.letters => {
            let c = s.to_lowercase();
            let from = at.map_or(0, |i| i + 1);
            if let Some(i) = (0..n).map(|k| (from + k) % n).find(|&i| st.names[i].starts_with(&c)) {
                go(i, nav);
            }
        }
        Event::Copy | Event::Cut | Event::Paste(_) => nav.clipboard.push(e.clone()),
        _ => {}
    }
}

/// The keyboard cursor's row: lit as the pointer lights a row.
fn highlight(ui: &Ui, t: &Theme, r: Rect) {
    ui.painter().rect_filled(r, egui::CornerRadius::same(6), t.hover_wash());
}

// ------------------------------------------------------------------ menus

/// One menu's keyboard state, per frame.
#[derive(Clone, Default)]
struct Menu {
    pass: u64,
    /// Rows so far this frame, and whether each could be picked.
    rows: Vec<bool>,
    /// Last frame's rows.
    last: Vec<bool>,
    cursor: Option<usize>,
    /// Enter was pressed on this row: it reports a click.
    enter: Option<usize>,
}

fn top_id() -> Id {
    Id::new("menunav-top")
}

/// A row of an open menu (`widgets::menu_*`): ↑ ↓ move a highlight along
/// the topmost menu's rows, Home and End to its ends, and Enter clicks the
/// row as a click would. The pointer moves the highlight too, so there's
/// only ever one. Returns whether to light the row up (instead of its own
/// hover).
pub(crate) fn menu_row(ui: &Ui, resp: &mut egui::Response, enabled: bool) -> bool {
    let ctx = ui.ctx();
    let layer: LayerId = ui.layer_id();
    // Only in menus (popups), not in lists that borrow the menu's rows.
    if layer.order != egui::Order::Foreground || !egui::Popup::is_any_open(ctx) {
        return enabled && resp.hovered();
    }
    let pass = ctx.cumulative_pass_nr();
    let id = Id::new(("menunav", layer.id));
    let mut m: Menu = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    if m.pass != pass {
        // A menu just opened starts with nothing lit.
        if pass.saturating_sub(m.pass) > 1 {
            m = Menu::default();
        } else {
            m.last = std::mem::take(&mut m.rows);
        }
        m.pass = pass;
        let top = ctx.data(|d| d.get_temp::<(LayerId, u64)>(top_id()));
        let is_top = top.is_some_and(|(l, p)| l == layer && pass.saturating_sub(p) <= 1);
        if is_top && ctx.memory(|mm| mm.focused().is_none()) {
            menu_keys(ui, &mut m);
        }
    }
    let i = m.rows.len();
    m.rows.push(enabled);
    ctx.data_mut(|d| d.insert_temp(top_id(), (layer, pass)));
    if enabled && resp.hovered() && ui.input(|inp| inp.pointer.is_moving()) {
        m.cursor = Some(i);
    }
    let lit = enabled
        && match m.cursor {
            Some(c) => c == i,
            None => resp.hovered(),
        };
    if m.enter == Some(i) {
        m.enter = None;
        if enabled {
            resp.flags.insert(egui::response::Flags::FAKE_PRIMARY_CLICKED);
        }
    }
    ctx.data_mut(|d| d.insert_temp(id, m));
    lit
}

fn menu_keys(ui: &Ui, m: &mut Menu) {
    let has = m.cursor.is_some();
    let keys = ui.input_mut(|i| {
        let mut taken = Vec::new();
        i.events.retain(|e| {
            let mine = matches!(e, Event::Key { key, pressed: true, modifiers, .. }
                if modifiers.is_none()
                    && (matches!(key, Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End)
                        || (*key == Key::Enter && has)));
            if let (true, Event::Key { key, .. }) = (mine, e) {
                taken.push(*key);
            }
            !mine
        });
        taken
    });
    let n = m.last.len();
    let ok = |i: &usize| m.last.get(*i).copied().unwrap_or(false);
    for key in keys {
        m.cursor = match key {
            Key::ArrowDown => match m.cursor {
                Some(c) => (c + 1..n).find(ok).or(Some(c)),
                None => (0..n).find(ok),
            },
            Key::ArrowUp => match m.cursor {
                Some(c) => (0..c).rev().find(ok).or(Some(c)),
                None => (0..n).rev().find(ok),
            },
            Key::Home => (0..n).find(ok),
            Key::End => (0..n).rev().find(ok),
            _ => {
                m.enter = m.cursor;
                m.cursor
            }
        };
    }
}
