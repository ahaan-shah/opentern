//! A table of cells to look at, select in and type into. It knows cells,
//! sizes and keys and nothing of files: what it shows comes through `Cells`
//! and what should happen to it goes back as an `Ask`. CSV files are behind
//! it today (`table.rs`).
//!
//! A line is a row as shown: line 0 is the pinned heading when the cells have
//! one. Past the last line and column there's room to write in, as in any
//! spreadsheet.

use super::CodeColors;
use crate::motion;
use crate::theme::{self, Theme};
use crate::widgets as w;
use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, Event, Id, Key, Modifiers, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2,
};
use std::borrow::Cow;
use std::collections::VecDeque;
use std::ops::Range;

pub(crate) const ROW_H: f32 = 26.0;
pub(crate) const HEAD_H: f32 = 28.0;
const PAD: f32 = 9.0;
/// A column nothing is in yet, the narrowest, and the widest one gets by
/// itself.
const EMPTY_W: f32 = 96.0;
const LEAST_W: f32 = 36.0;
const MOST_W: f32 = 320.0;
/// How far past the end the arrows go.
const BEYOND: usize = 10_000;

/// What a grid shows.
pub(crate) trait Cells: Sync {
    fn lines(&self) -> usize;
    fn columns(&self) -> usize;
    fn cell(&self, line: usize, column: usize) -> Cow<'_, str>;
    /// A line's cells from the first on, as many as it has.
    fn row(&self, line: usize) -> Vec<Cow<'_, str>>;
    /// The row it is in the file, from 1.
    fn number(&self, line: usize) -> usize;
    /// Line 0 is the columns' headings.
    fn header(&self) -> bool;
    /// It can be written in past its last line.
    fn grows(&self) -> bool;
    /// Lined up at the right: numbers.
    fn right(&self, column: usize, cell: &str) -> bool;
    /// A heading over mostly numbers.
    fn right_heading(&self, column: usize) -> bool;
    fn filtered(&self, column: usize) -> bool;
}

/// Whole rows, whole columns, or everything.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Whole {
    #[default]
    No,
    Rows,
    Columns,
    All,
}

/// What's selected: from the active cell to where it was drawn out to
/// (line, column).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Sel {
    pub at: (usize, usize),
    pub to: (usize, usize),
    pub whole: Whole,
}

impl Sel {
    pub fn cell(line: usize, column: usize) -> Sel {
        Sel {
            at: (line, column),
            to: (line, column),
            whole: Whole::No,
        }
    }

    /// Its lines and columns, of a table this big.
    pub fn area(&self, lines: usize, columns: usize) -> (Range<usize>, Range<usize>) {
        let span = |a: usize, b: usize| a.min(b)..a.max(b) + 1;
        let all_lines = matches!(self.whole, Whole::Columns | Whole::All);
        let all_columns = matches!(self.whole, Whole::Rows | Whole::All);
        (
            if all_lines {
                0..lines
            } else {
                span(self.at.0, self.to.0)
            },
            if all_columns {
                0..columns
            } else {
                span(self.at.1, self.to.1)
            },
        )
    }

    pub fn single(&self) -> bool {
        self.whole == Whole::No && self.at == self.to
    }
}

/// A cell being typed in.
#[derive(Clone, Debug)]
pub(crate) struct Edit {
    pub line: usize,
    pub column: usize,
    pub text: String,
    was: String,
    /// Begun by typing over it: arrows go on to the next cell.
    typed: bool,
    /// Lined up at the right, as the cell was.
    right: bool,
}

/// What the keys or the pointer want done.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ask {
    Write(usize, usize, String),
    Clear,
    Copy,
    Cut,
    Paste(String),
    /// Its filter, under its heading (the rect).
    Filter(usize, Rect),
}

/// Where a right click was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Over {
    Cells,
    Rows,
    Headings,
}

#[derive(Default)]
pub(crate) struct Grid {
    pub sel: Sel,
    pub edit: Option<Edit>,
    /// Column widths; those past the end have the usual one.
    pub widths: Vec<f32>,
    /// Keys to go through, in the order they came.
    queue: VecDeque<Event>,
    /// An input method is putting a word together.
    composing: bool,
    /// The cell's field got its keys this frame.
    fed: bool,
    /// Scrolled to, and the size of the view: last frame's.
    offset: Vec2,
    view: Vec2,
    /// Clicked: it has the keyboard from here on.
    grab: bool,
    /// Bring the selection's end into view.
    pub reveal: bool,
    /// The column Tab started from: Enter goes back under it.
    tab_from: Option<usize>,
    /// The column being made wider, and by how much it's off the pointer.
    sizing: Option<(usize, f32)>,
    /// Where the cells are (tests, and what opens at them).
    #[allow(dead_code)]
    pub body: Option<Rect>,
}

impl Grid {
    /// The cell typed in, closed: what to write, if it changed.
    pub fn commit(&mut self) -> Option<(usize, usize, String)> {
        let e = self.edit.take()?;
        self.composing = false;
        (e.text != e.was).then_some((e.line, e.column, e.text))
    }

    pub fn pending(&self) -> bool {
        self.edit.as_ref().is_some_and(|e| e.text != e.was)
    }

    /// The selection, inside a table this big.
    pub fn clamp(&mut self, lines: usize, columns: usize) {
        let most = (lines.saturating_sub(1), columns.saturating_sub(1));
        for p in [&mut self.sel.at, &mut self.sel.to] {
            *p = (p.0.min(most.0), p.1.min(most.1));
        }
    }

    pub fn select(&mut self, sel: Sel) {
        self.sel = sel;
        self.tab_from = None;
        self.reveal = true;
    }

    pub fn width(&self, column: usize) -> f32 {
        self.widths.get(column).copied().unwrap_or(EMPTY_W)
    }

    /// Opens the selected cell to type in: what it has, or nothing (`typed`).
    pub fn open(&mut self, ctx: &egui::Context, id: Id, cells: &dyn Cells, typed: bool) {
        let (line, column) = self.sel.at;
        if line >= cells.lines() && !cells.grows() {
            return;
        }
        let was = cells.cell(line, column).into_owned();
        self.sel = Sel::cell(line, column);
        let right = match was.is_empty() || (cells.header() && line == 0) {
            true => cells.right_heading(column),
            false => cells.right(column, &was),
        };
        let text = if typed { String::new() } else { was.clone() };
        let end = CCursor::new(text.chars().count());
        self.edit = Some(Edit {
            line,
            column,
            text,
            was,
            typed,
            right,
        });
        self.reveal = true;
        cursor(ctx, id, Some(end));
        ctx.memory_mut(|m| m.request_focus(id));
    }

    /// Takes the keyboard's events to go through one by one: several can come
    /// in a frame, and what's typed after Enter is the next cell's.
    pub fn hear(&mut self, ctx: &egui::Context) {
        self.fed = false;
        ctx.input_mut(|i| {
            let ours = |e: &Event| {
                matches!(
                    e,
                    Event::Key { pressed: true, .. }
                        | Event::Text(_)
                        | Event::Ime(_)
                        | Event::Copy
                        | Event::Cut
                        | Event::Paste(_)
                )
            };
            let (mine, rest) = std::mem::take(&mut i.events).into_iter().partition(ours);
            i.events = rest;
            self.queue.extend::<Vec<Event>>(mine);
        });
    }

    /// Whether keys are left for the next frame.
    pub fn waiting(&self) -> bool {
        !self.queue.is_empty()
    }

    pub fn forget_keys(&mut self) {
        self.queue.clear();
    }

    /// Goes through the keys up to the next thing to do; None when there's
    /// no more for now. `chord`: a key of the Editor's own (Save, Undo).
    pub fn next(
        &mut self,
        ctx: &egui::Context,
        id: Id,
        cells: &dyn Cells,
        chord: &dyn Fn(Key, Modifiers) -> Chord,
    ) -> Option<Ask> {
        while !self.fed || self.edit.is_some() {
            let e = self.queue.front()?.clone();
            if self.edit.is_some() {
                let ends = match &e {
                    Event::Key { key, modifiers: m, .. } if !self.composing => self.ends(*key, *m, chord),
                    _ => false,
                };
                if ends {
                    // What came before it is in the field first.
                    if self.fed {
                        return None;
                    }
                    let Event::Key { key, modifiers, .. } = e else {
                        return None;
                    };
                    if key == Key::Escape {
                        self.queue.pop_front();
                        self.edit = None;
                        cursor(ctx, id, None);
                        continue;
                    }
                    let done = self.commit();
                    cursor(ctx, id, None);
                    if chord(key, modifiers) == Chord::Other {
                        self.queue.pop_front();
                        self.travel(cells, key, modifiers);
                    }
                    if let Some((line, column, text)) = done {
                        return Some(Ask::Write(line, column, text));
                    }
                    continue;
                }
                self.queue.pop_front();
                self.feed(ctx, e);
                continue;
            }
            let types = match &e {
                Event::Text(text) | Event::Ime(egui::ImeEvent::Preedit { text, .. } | egui::ImeEvent::Commit(text)) => {
                    !text.is_empty()
                }
                _ => false,
            };
            if types {
                self.open(ctx, id, cells, true);
                if self.edit.is_none() {
                    self.queue.pop_front();
                }
                continue;
            }
            match e {
                Event::Ime(_) => {
                    self.queue.pop_front();
                    self.feed(ctx, e);
                    self.fed = false;
                }
                Event::Copy => {
                    self.queue.pop_front();
                    return Some(Ask::Copy);
                }
                Event::Cut => {
                    self.queue.pop_front();
                    return Some(Ask::Cut);
                }
                Event::Paste(ref text) => {
                    let text = text.clone();
                    self.queue.pop_front();
                    return Some(Ask::Paste(text));
                }
                Event::Key { key, modifiers, .. } => {
                    self.queue.pop_front();
                    if chord(key, modifiers) != Chord::Other {
                        // One at a time: what's after it is for what it leaves.
                        ctx.input_mut(|i| i.events.push(e));
                        self.fed = true;
                        return None;
                    }
                    match key {
                        Key::F2 if modifiers.is_none() => self.open(ctx, id, cells, false),
                        Key::Delete | Key::Backspace if !modifiers.command && !modifiers.alt => {
                            return Some(Ask::Clear);
                        }
                        Key::A if modifiers.command_only() => {
                            self.sel.whole = Whole::All;
                        }
                        // Nothing to cancel.
                        Key::Escape => {}
                        _ => {
                            if !self.travel(cells, key, modifiers) {
                                ctx.input_mut(|i| i.events.push(e));
                            }
                        }
                    }
                }
                _ => {
                    self.queue.pop_front();
                }
            }
        }
        None
    }

    /// Whether this key is the end of typing in a cell.
    fn ends(&self, key: Key, m: Modifiers, chord: &dyn Fn(Key, Modifiers) -> Chord) -> bool {
        let typed = self.edit.as_ref().is_some_and(|e| e.typed);
        match key {
            _ if chord(key, m) == Chord::Ends => true,
            Key::Enter => !m.alt && !m.command,
            Key::Tab => !m.command && !m.alt,
            Key::Escape => true,
            Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight => typed && m.is_none(),
            Key::PageUp | Key::PageDown => typed && m.is_none(),
            _ => false,
        }
    }

    /// Gives the cell's field an event.
    fn feed(&mut self, ctx: &egui::Context, e: Event) {
        match &e {
            Event::Ime(egui::ImeEvent::Preedit { text, .. }) => self.composing = !text.is_empty(),
            Event::Ime(egui::ImeEvent::Commit(_)) => self.composing = false,
            // Keys the input method is using.
            Event::Key {
                key: Key::Enter | Key::Tab | Key::Escape,
                ..
            } if self.composing => return,
            _ => {}
        }
        let e = match e {
            Event::Key {
                key: Key::Enter,
                modifiers,
                ..
            } if modifiers.alt => Event::Paste("\n".into()),
            e => e,
        };
        self.fed = true;
        ctx.input_mut(|i| i.events.push(e));
    }

    /// Moves the selection by a key; false when it isn't one that does.
    fn travel(&mut self, cells: &dyn Cells, key: Key, m: Modifiers) -> bool {
        if m.alt {
            return false;
        }
        let (lines, columns) = (cells.lines(), cells.columns());
        // As far as there's something to go to.
        let last = if cells.grows() {
            lines + BEYOND
        } else {
            lines.saturating_sub(1)
        };
        let side = columns + 1_000;
        let page = ((self.view.y / ROW_H) as usize).saturating_sub(1).max(1);
        let from = if m.shift { self.sel.to } else { self.sel.at };
        let (l, c) = from;
        let tab = self.tab_from.take();
        let to = match key {
            Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight if m.command => edge(cells, from, key),
            Key::ArrowUp => (l.saturating_sub(1), c),
            Key::ArrowDown => ((l + 1).min(last), c),
            Key::ArrowLeft => (l, c.saturating_sub(1)),
            Key::ArrowRight => (l, (c + 1).min(side)),
            Key::Home if m.command => (0, 0),
            Key::End if m.command => (lines.saturating_sub(1), columns.saturating_sub(1)),
            Key::Home => (l, 0),
            Key::End => (l, columns.saturating_sub(1)),
            Key::PageUp => (l.saturating_sub(page), c),
            Key::PageDown => ((l + page).min(last.min(lines.max(l + 1) - 1).max(l)), c),
            Key::Tab if !m.command => {
                let to = match m.shift {
                    true => (l, self.sel.at.1.saturating_sub(1)),
                    false => (l, (c + 1).min(side)),
                };
                let at = self.sel.at.0;
                self.select(Sel::cell(at, to.1));
                self.tab_from = tab.or(Some(c));
                return true;
            }
            Key::Enter if !m.command => {
                let (l, c) = self.sel.at;
                let c = tab.filter(|_| !m.shift).unwrap_or(c);
                let l = if m.shift {
                    l.saturating_sub(1)
                } else {
                    (l + 1).min(last)
                };
                self.select(Sel::cell(l, c));
                return true;
            }
            _ => {
                self.tab_from = tab;
                return false;
            }
        };
        if m.shift {
            // From whole rows or columns, more of them; from everything, cells.
            if self.sel.whole == Whole::All {
                self.sel.whole = Whole::No;
            }
            self.sel.to = to;
            self.reveal = true;
        } else {
            self.select(Sel::cell(to.0, to.1));
        }
        true
    }

    /// The first rows' cells decide how wide columns are.
    pub fn fit_all(&mut self, ui: &Ui, cells: &dyn Cells) {
        let columns = cells.columns();
        self.widths = vec![LEAST_W.max(48.0); columns];
        for line in 0..cells.lines().min(300) {
            for (c, cell) in cells.row(line).iter().enumerate().take(columns) {
                let w = measure(ui, cell, line == 0 && cells.header());
                self.widths[c] = self.widths[c].max(w.min(MOST_W));
            }
        }
    }

    /// Makes a column as wide as what's in it: its longest cells of the
    /// first rows and of those in view.
    pub fn fit(&mut self, ui: &Ui, cells: &dyn Cells, column: usize) {
        let near = (self.offset.y / ROW_H) as usize;
        let lines = cells.lines();
        let some = (0..lines.min(2_000)).chain(near.min(lines)..(near + 200).min(lines));
        let mut long: Vec<(usize, usize)> = some.map(|l| (cells.cell(l, column).chars().count(), l)).collect();
        long.sort_unstable_by(|a, b| b.cmp(a));
        long.dedup();
        let head = cells.header().then_some(0);
        let wide = long
            .iter()
            .take(40)
            .map(|x| x.1)
            .chain(head)
            .map(|l| measure(ui, &cells.cell(l, column), l == 0 && cells.header()))
            .fold(LEAST_W, f32::max);
        self.set_width(column, wide.min(900.0));
    }

    /// A new column: as wide as what's in it, and no narrower than an empty
    /// one.
    pub fn fit_new(&mut self, ui: &Ui, cells: &dyn Cells, column: usize) {
        self.fit(ui, cells, column);
        let w = self.width(column).clamp(EMPTY_W, MOST_W);
        self.set_width(column, w);
    }

    /// Where a column's heading is on screen.
    pub fn heading(&self, column: usize) -> Rect {
        let body = self.body.unwrap_or(Rect::ZERO);
        let x: f32 = (0..column).map(|c| self.width(c)).sum::<f32>() + body.left() - self.offset.x;
        let x = x.clamp(body.left(), (body.right() - 40.0).max(body.left()));
        Rect::from_min_size(pos2(x, body.top() - HEAD_H), vec2(self.width(column), HEAD_H))
    }

    /// Selects without losing where Tab started.
    pub fn put(&mut self, sel: Sel) {
        self.sel = sel;
        self.reveal = true;
    }

    fn set_width(&mut self, column: usize, w: f32) {
        if self.widths.len() <= column {
            self.widths.resize(column + 1, EMPTY_W);
        }
        self.widths[column] = w.max(LEAST_W);
    }

    /// Draws the table in `rect` and hears the pointer. `menu` fills a right
    /// click's menu. What it all asks for.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        t: &Theme,
        c: &CodeColors,
        rect: Rect,
        id: Id,
        cells: &dyn Cells,
        free: bool,
        menu: &mut dyn FnMut(&mut Ui, Over),
    ) -> Vec<Ask> {
        let mut asks = Vec::new();
        let (lines, columns) = (cells.lines(), cells.columns());
        let focused = ui.memory(|m| m.has_focus(id));
        let number_font = theme::regular(11.0);
        let most = cells.number(lines.max(1) - 1).max(lines).max(99);
        let digits = most.to_string().len() as f32;
        let gutter = (digits * ui.fonts_mut(|f| f.glyph_width(&number_font, '0')) + 18.0).min(rect.width() / 3.0);
        let head = HEAD_H.min(rect.height());
        let body = Rect::from_min_max(rect.min + vec2(gutter, head), rect.max);
        self.body = Some(body);
        if body.width() < 8.0 || body.height() < 2.0 {
            // No room for cells; what's being typed is kept.
            return asks;
        }

        // How far the table goes: all of its cells, and room to write in.
        let (far_line, far_column) = (self.sel.at.0.max(self.sel.to.0), self.sel.at.1.max(self.sel.to.1));
        let shown_lines = match cells.grows() {
            true => (lines + 1)
                .max(far_line + 1)
                .max((body.height() / ROW_H).ceil() as usize),
            false => lines,
        };
        // (The heading is pinned: the body starts after it.)
        let skip = usize::from(cells.header());
        let mut at = vec![0.0f32];
        let mut x = 0.0;
        let mut k = 0;
        while k <= columns || k <= far_column || (x < body.width() && k < columns + 200) {
            x += self.width(k);
            at.push(x);
            k += 1;
        }
        let shown_columns = at.len() - 1;
        let size = vec2(x, (shown_lines.saturating_sub(skip)) as f32 * ROW_H);

        // Brings the end of the selection into view.
        let mut to = None;
        if std::mem::take(&mut self.reveal) {
            let (l, col) = self.sel.to;
            let mut o = self.offset;
            if self.sel.whole != Whole::Rows && col < shown_columns {
                let (a, b) = (at[col], at[col + 1]);
                o.x = o.x.max(b.min(a + body.width()) - body.width()).min(a);
            }
            if self.sel.whole != Whole::Columns && l >= skip {
                let y = (l - skip) as f32 * ROW_H;
                o.y = o.y.max(y + ROW_H - body.height()).min(y);
            }
            to = Some(vec2(
                o.x.clamp(0.0, (size.x - body.width()).max(0.0)),
                o.y.clamp(0.0, (size.y - body.height()).max(0.0)),
            ));
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt("grid"));
        child.set_clip_rect(body.intersect(ui.clip_rect()));
        // Cells go to the edge, under the bars: what scrolls into view is all
        // in view.
        child.spacing_mut().scroll.floating_allocated_width = 0.0;
        let mut area = egui::ScrollArea::both()
            .id_salt(id)
            .auto_shrink([false; 2])
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::containers::scroll_area::DragScroll::Never,
                ..Default::default()
            });
        if let Some(to) = to {
            area = area.scroll_offset(to);
        }
        let line = c.line.gamma_multiply(0.75);
        let font = theme::regular(12.5);
        let head_font = theme::semibold(12.5);
        let mut tip: Option<(Rect, String)> = None;
        let pointer = ui.input(|i| i.pointer.latest_pos());

        let out = area.show_viewport(&mut child, |ui, view| {
            // (Named: one by its place changes as the bar over it opens, and
            // a click then was lost.)
            let (r, _) = ui.allocate_exact_size(size.max(view.size()), Sense::hover());
            let resp = ui.interact(r, id.with("cells"), Sense::click_and_drag());
            // From the first line in view, not the top of the table: far down
            // a long one, positions are too coarse to add up.
            let first = (view.top() / ROW_H).floor().max(0.0) as usize;
            let gone = (f64::from(view.top()) - first as f64 * f64::from(ROW_H)) as f32;
            let top = body.top() - gone;
            let left = body.left() - view.left();
            let y_of = |l: usize| top + (l as f32 - (first + skip) as f32) * ROW_H;
            let last = (first + skip + (view.height() / ROW_H).ceil() as usize + 1).min(shown_lines);
            let from = at.partition_point(|x| *x <= view.left()).saturating_sub(1);
            let upto = at.partition_point(|x| *x < view.right()).min(shown_columns);
            let over = |p: egui::Pos2| -> (usize, usize) {
                let y = ((p.y - top) / ROW_H).floor() as i64 + (first + skip) as i64;
                let l = y.clamp(
                    skip.min(shown_lines.saturating_sub(1)) as i64,
                    shown_lines.max(1) as i64 - 1,
                );
                let col = at.partition_point(|x| *x <= p.x - left).saturating_sub(1);
                (l as usize, col.min(shown_columns.saturating_sub(1)))
            };

            // The pointer first, so what's drawn is what's selected.
            if free {
                self.pointer(ui, &resp, body, cells, &over, id, &mut asks);
            }
            let (sel_lines, sel_columns) = self.sel.area(shown_lines, shown_columns);
            let p = ui.painter();
            if last > first + skip {
                let r = Rect::from_min_max(
                    pos2(
                        left + at[sel_columns.start.min(shown_columns)],
                        y_of(sel_lines.start.max(first + skip)),
                    ),
                    pos2(
                        left + at[sel_columns.end.min(shown_columns)],
                        y_of(sel_lines.end.min(last)),
                    ),
                );
                if !self.sel.single() && r.is_positive() {
                    p.rect_filled(
                        r,
                        CornerRadius::ZERO,
                        t.accent.gamma_multiply(if focused { 0.12 } else { 0.07 }),
                    );
                }
            }
            for l in first + skip..last {
                let y = y_of(l);
                let row = if l < lines { cells.row(l) } else { Vec::new() };
                for (col, s) in row.iter().enumerate().take(upto).skip(from) {
                    if s.is_empty() || self.edit.as_ref().is_some_and(|e| (e.line, e.column) == (l, col)) {
                        continue;
                    }
                    let r = Rect::from_min_max(pos2(left + at[col], y), pos2(left + at[col + 1], y + ROW_H));
                    let cut = text(p, s, &font, c.text, r, cells.right(col, s));
                    if cut && pointer.is_some_and(|x| r.contains(x)) && ui.rect_contains_pointer(r) {
                        tip = Some((r, s.to_string()));
                    }
                }
                p.hline(p.clip_rect().x_range(), y + ROW_H - 0.5, Stroke::new(1.0, line));
            }
            for x in &at[from + 1..=upto.max(from + 1).min(shown_columns)] {
                p.vline(left + x - 0.5, p.clip_rect().y_range(), Stroke::new(1.0, line));
            }
            // The active cell, and what's drawn out from it.
            let ink = if focused {
                t.accent
            } else {
                t.accent.gamma_multiply(0.5)
            };
            let box_of = |ls: &Range<usize>, cs: &Range<usize>| {
                let (a, b) = (at[cs.start.min(shown_columns)], at[cs.end.min(shown_columns)]);
                Rect::from_min_max(
                    pos2(
                        left + a - 1.0,
                        y_of(ls.start.max((first + skip).saturating_sub(1))) - 1.0,
                    ),
                    pos2(left + b, y_of(ls.end.min(last + 1))),
                )
            };
            let single = |(l, col): (usize, usize)| box_of(&(l..l + 1), &(col..col + 1));
            if sel_lines.end > skip {
                let r = box_of(&(sel_lines.start.max(skip)..sel_lines.end), &sel_columns);
                if self.sel.single() {
                    p.rect_stroke(
                        r,
                        CornerRadius::same(2),
                        Stroke::new(1.5, ink),
                        egui::StrokeKind::Inside,
                    );
                } else {
                    p.rect_stroke(
                        r,
                        CornerRadius::same(2),
                        Stroke::new(1.0, ink.gamma_multiply(0.8)),
                        egui::StrokeKind::Inside,
                    );
                    if self.sel.at.0 >= skip && self.sel.whole == Whole::No {
                        let r = single(self.sel.at);
                        p.rect_stroke(
                            r,
                            CornerRadius::same(2),
                            Stroke::new(1.5, ink),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
            }
            let menu_at = resp.clone();
            egui::Popup::context_menu(&menu_at).show(|ui| menu(ui, Over::Cells));
            // Where the typed-in cell is, on screen.
            let (l, col) = self.edit.as_ref().map_or(self.sel.at, |e| (e.line, e.column));
            let shown = col < shown_columns;
            let x = if shown { left + at[col] } else { left };
            let y = if l >= skip { y_of(l) } else { body.top() - head };
            let h = if l >= skip { ROW_H } else { head };
            (
                Rect::from_min_size(pos2(x, y), vec2(self.width(col), h)),
                view.min.to_vec2(),
            )
        });
        self.offset = out.state.offset;
        self.view = body.size();
        // (Where it was drawn: the wheel has moved it for the next frame.)
        let (cell, offset) = out.inner;
        let left = body.left() - offset.x;
        let (sel_lines, sel_columns) = self.sel.area(shown_lines, shown_columns);

        // The headings over the cells, the numbers beside them, the corner.
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let top = Rect::from_min_max(pos2(body.left(), rect.top()), pos2(rect.right(), body.top()));
        let side = Rect::from_min_max(pos2(rect.left(), body.top()), pos2(body.left(), rect.bottom()));
        let corner = Rect::from_min_max(rect.min, body.min);
        p.rect_filled(top, CornerRadius::ZERO, c.side);
        p.rect_filled(side, CornerRadius::ZERO, c.side);
        p.rect_filled(corner, CornerRadius::ZERO, c.side);
        let hot = |on: bool, r: Rect, p: &egui::Painter| {
            if on {
                p.rect_filled(
                    r,
                    CornerRadius::ZERO,
                    t.accent.gamma_multiply(if focused { 0.14 } else { 0.08 }),
                );
            }
        };

        let heads = p.with_clip_rect(top.intersect(p.clip_rect()));
        let head_resp = ui.interact(top, id.with("headings"), Sense::click_and_drag());
        let column_at = |x: f32| {
            at.partition_point(|a| *a <= x - left)
                .saturating_sub(1)
                .min(shown_columns - 1)
        };
        // The edge under the pointer: the column at its left.
        let edge_at = |x: f32| {
            let near = |k: usize| (1..=shown_columns).contains(&k) && (left + at[k] - x).abs() <= 4.0;
            let k = column_at(x);
            [k + 1, k].into_iter().find(|k| near(*k)).map(|k| k - 1)
        };
        // (Over a filter's button too, which lies on the heading.)
        let hovered = pointer.filter(|p| free && top.contains(*p) && ui.rect_contains_pointer(top));
        let mut button = None;
        let first_line = if cells.header() { cells.row(0) } else { Vec::new() };
        for col in at.partition_point(|x| *x <= offset.x).saturating_sub(1)..shown_columns {
            let r = Rect::from_min_max(pos2(left + at[col], top.top()), pos2(left + at[col + 1], top.bottom()));
            if r.left() > top.right() {
                break;
            }
            let lit = sel_columns.contains(&col) && !(sel_lines.start >= lines && self.sel.whole == Whole::Columns);
            hot(lit, r, &heads);
            let filtered = cells.filtered(col);
            let over = hovered.is_some_and(|p| r.contains(p)) || (filtered && col < columns);
            let shows_button = col < columns && over && r.width() >= 56.0 && lines > skip;
            // The button's beside the name, on the side it doesn't start from.
            let right = cells.right_heading(col);
            let room = match right {
                _ if !shows_button => r,
                true => r.with_min_x(r.left() + 16.0),
                false => r.with_max_x(r.right() - 16.0),
            };
            let name = first_line.get(col).filter(|s| !s.trim().is_empty());
            let typing = self
                .edit
                .as_ref()
                .is_some_and(|e| cells.header() && (e.line, e.column) == (0, col));
            match name {
                _ if typing => {}
                Some(s) => {
                    let cut = text(&heads, s, &head_font, c.text, room, right);
                    if cut && hovered.is_some_and(|p| r.contains(p)) {
                        tip = Some((r, s.to_string()));
                    }
                }
                None if !cells.header() || col < columns => {
                    heads.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        letters(col),
                        theme::regular(11.5),
                        if lit { c.text2 } else { c.dim },
                    );
                }
                None => {}
            }
            heads.vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, c.line));
            if shows_button {
                button = button.or(hovered.filter(|p| r.contains(*p)).map(|_| col));
                let x = if right { r.left() + 13.0 } else { r.right() - 13.0 };
                let b = Rect::from_center_size(pos2(x, r.center().y), vec2(20.0, 20.0));
                let resp = ui
                    .interact(b.intersect(top), id.with(("filter", col)), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                let hover = motion::hover(&resp);
                heads.rect_filled(b, CornerRadius::same(5), motion::with_alpha(t.hover_wash(), hover));
                let ink = if filtered {
                    t.accent
                } else {
                    motion::lerp_color(c.dim, c.text, hover)
                };
                heads.text(
                    b.center(),
                    Align2::CENTER_CENTER,
                    crate::icons::ph::FUNNEL,
                    theme::regular(13.0),
                    ink,
                );
                if resp.clicked() && free {
                    asks.push(Ask::Filter(col, r));
                }
            }
        }
        // The heading that's selected, as its cell is.
        if cells.header() && self.sel.at.0 == 0 && self.sel.whole == Whole::No && sel_lines.len() == 1 {
            let (a, b) = (at[sel_columns.start], at[sel_columns.end.min(shown_columns)]);
            let r = Rect::from_min_max(pos2(left + a - 1.0, top.top()), pos2(left + b, top.bottom() - 1.0));
            let ink = if focused {
                t.accent
            } else {
                t.accent.gamma_multiply(0.5)
            };
            heads.rect_stroke(
                r,
                CornerRadius::same(2),
                Stroke::new(1.5, ink),
                egui::StrokeKind::Inside,
            );
        }

        let numbers = p.with_clip_rect(side.intersect(p.clip_rect()));
        let side_resp = ui.interact(side, id.with("numbers"), Sense::click_and_drag());
        let first = (offset.y / ROW_H).floor().max(0.0) as usize;
        let gone = (f64::from(offset.y) - first as f64 * f64::from(ROW_H)) as f32;
        let line_at = |y: f32| {
            let k = ((y - side.top() + gone) / ROW_H).floor().max(0.0) as usize + first + skip;
            k.min(shown_lines.saturating_sub(1))
        };
        for l in first + skip..shown_lines {
            let y = side.top() - gone + (l - first - skip) as f32 * ROW_H;
            if y > side.bottom() {
                break;
            }
            let r = Rect::from_min_max(pos2(side.left(), y), pos2(side.right(), y + ROW_H));
            let lit = sel_lines.contains(&l);
            hot(lit, r, &numbers);
            let ink = if lit {
                c.text2
            } else {
                c.dim.gamma_multiply(if l < lines { 1.0 } else { 0.6 })
            };
            let n = if l < lines { cells.number(l) } else { l + 1 };
            numbers.text(
                pos2(r.right() - 8.0, r.center().y),
                Align2::RIGHT_CENTER,
                n.to_string(),
                number_font.clone(),
                ink,
            );
            numbers.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, line));
        }
        p.hline(rect.x_range(), body.top() - 0.5, Stroke::new(1.0, c.line));
        p.vline(body.left() - 0.5, rect.y_range(), Stroke::new(1.0, c.line));

        if free {
            self.headings(ui, &head_resp, id, cells, &mut asks, &column_at, &edge_at);
            self.numbers(ui, &side_resp, &mut asks, &line_at);
            let all = ui.interact(corner, id.with("all"), Sense::click());
            if all.hovered() || self.sel.whole == Whole::All {
                let r = Rect::from_center_size(corner.center(), vec2(8.0, 8.0));
                let ink = if self.sel.whole == Whole::All { t.accent } else { c.dim };
                let tri = vec![r.right_top(), r.right_bottom(), r.left_bottom()];
                p.add(egui::Shape::convex_polygon(tri, ink, Stroke::NONE));
            }
            if all.clicked() {
                self.finish(&mut asks);
                self.sel.whole = Whole::All;
                self.grab = true;
            }
        }
        egui::Popup::context_menu(&head_resp).show(|ui| menu(ui, Over::Headings));
        egui::Popup::context_menu(&side_resp).show(|ui| menu(ui, Over::Rows));

        self.typing(ui, t, c, rect, body, cell, id, cells, free);
        // Last: a press or click that isn't on the field takes the focus from it.
        if std::mem::take(&mut self.grab) {
            ui.memory_mut(|m| m.request_focus(id));
        }
        if let Some((r, s)) = tip.filter(|_| self.edit.is_none() && !ui.input(|i| i.pointer.any_down())) {
            let s: String = s.chars().take(2_000).collect();
            crate::tip::at(
                ui.ctx(),
                ui.layer_id(),
                Id::new("grid-tip"),
                Some(r),
                &crate::tip::plain(&s),
            );
        }
        asks
    }

    /// Closes the cell being typed in, to be written.
    fn finish(&mut self, asks: &mut Vec<Ask>) {
        if let Some((l, c, s)) = self.commit() {
            asks.push(Ask::Write(l, c, s));
        }
    }

    /// Clicks and drags over the cells.
    #[allow(clippy::too_many_arguments)]
    fn pointer(
        &mut self,
        ui: &Ui,
        resp: &egui::Response,
        body: Rect,
        cells: &dyn Cells,
        over: &dyn Fn(egui::Pos2) -> (usize, usize),
        id: Id,
        asks: &mut Vec<Ask>,
    ) {
        let pressed = resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.any_pressed());
        if resp.dragged() {
            w::drag_autoscroll(ui, resp.id, body);
        }
        let Some(p) = resp.interact_pointer_pos().or(ui.input(|i| i.pointer.latest_pos())) else {
            return;
        };
        let (shift, second) = ui.input(|i| (i.modifiers.shift, i.pointer.button_down(egui::PointerButton::Secondary)));
        if pressed || resp.secondary_clicked() {
            let cell = over(p);
            self.finish(asks);
            self.tab_from = None;
            let (ls, cs) = self
                .sel
                .area(cells.lines().max(cell.0 + 1), cells.columns().max(cell.1 + 1));
            let inside = ls.contains(&cell.0) && cs.contains(&cell.1);
            if (second || resp.secondary_clicked()) && inside {
                // Its menu is about what's selected.
            } else if shift {
                self.sel.whole = Whole::No;
                self.sel.to = cell;
            } else {
                self.sel = Sel::cell(cell.0, cell.1);
            }
            self.grab = true;
        } else if resp.dragged_by(egui::PointerButton::Primary) {
            self.sel.to = over(p);
        }
        self.grab |= resp.clicked();
        if resp.double_clicked() {
            self.sel = Sel::cell(self.sel.at.0, self.sel.at.1);
            self.open(ui.ctx(), id, cells, false);
        }
        if resp.contains_pointer() {
            ui.ctx().set_cursor_icon(CursorIcon::Default);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn headings(
        &mut self,
        ui: &Ui,
        resp: &egui::Response,
        id: Id,
        cells: &dyn Cells,
        asks: &mut Vec<Ask>,
        column_at: &dyn Fn(f32) -> usize,
        edge_at: &dyn Fn(f32) -> Option<usize>,
    ) {
        let Some(p) = resp.interact_pointer_pos().or(resp.hover_pos()) else {
            self.sizing = None;
            return;
        };
        let edge = edge_at(p.x);
        if self.sizing.is_some() || (edge.is_some() && resp.hovered()) {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeColumn);
        }
        let down = resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed());
        let (shift, second) = ui.input(|i| (i.modifiers.shift, i.pointer.secondary_pressed()));
        if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.any_pressed()) {
            self.finish(asks);
        }
        if down && let Some(k) = edge {
            self.sizing = Some((k, self.width(k) - p.x));
        } else if down || (second && resp.is_pointer_button_down_on()) || resp.secondary_clicked() {
            let k = column_at(p.x);
            let (_, cs) = self.sel.area(1, cells.columns());
            let kept = !down && self.sel.whole == Whole::Columns && cs.contains(&k);
            if !kept {
                self.sel.whole = Whole::Columns;
                if shift && down {
                    self.sel.to.1 = k;
                } else {
                    let line = usize::from(cells.header());
                    (self.sel.at, self.sel.to) = ((line, k), (line, k));
                }
            }
            self.tab_from = None;
            self.grab = true;
        }
        if resp.dragged_by(egui::PointerButton::Primary) {
            match self.sizing {
                Some((k, off)) => self.set_width(k, p.x + off),
                None => {
                    self.sel.to.1 = column_at(p.x);
                    self.follow(ui, !resp.rect.x_range().contains(p.x));
                }
            }
        }
        self.grab |= resp.clicked();
        if resp.drag_stopped() || !ui.input(|i| i.pointer.any_down()) {
            self.sizing = None;
        }
        if resp.double_clicked() {
            match edge {
                Some(k) => self.fit(ui, cells, k),
                None if cells.header() => {
                    self.sel = Sel::cell(0, column_at(p.x));
                    self.open(ui.ctx(), id, cells, false);
                }
                None => {}
            }
        }
    }

    /// A drag past the edge scrolls on.
    fn follow(&mut self, ui: &Ui, past: bool) {
        if past {
            self.reveal = true;
            ui.ctx().request_repaint();
        }
    }

    fn numbers(&mut self, ui: &Ui, resp: &egui::Response, asks: &mut Vec<Ask>, line_at: &dyn Fn(f32) -> usize) {
        let Some(p) = resp.interact_pointer_pos().or(resp.hover_pos()) else {
            return;
        };
        let (shift, pressed) = ui.input(|i| (i.modifiers.shift, i.pointer.any_pressed()));
        let down = resp.is_pointer_button_down_on() && pressed;
        self.grab |= resp.clicked();
        if down || resp.secondary_clicked() {
            self.finish(asks);
            let l = line_at(p.y);
            let (ls, _) = self.sel.area(l + 1, 1);
            let right = resp.secondary_clicked() || ui.input(|i| i.pointer.secondary_down());
            if !(right && self.sel.whole == Whole::Rows && ls.contains(&l)) {
                self.sel.whole = Whole::Rows;
                if shift && !right {
                    self.sel.to.0 = l;
                } else {
                    (self.sel.at, self.sel.to) = ((l, 0), (l, 0));
                }
            }
            self.tab_from = None;
            self.grab = true;
        } else if resp.dragged_by(egui::PointerButton::Primary) {
            self.sel.to.0 = line_at(p.y);
            self.follow(ui, !resp.rect.y_range().contains(p.y));
        }
    }

    /// The field over the cell being typed in. With none, it's still there,
    /// out of sight: that's what an input method needs to write the first
    /// character of a cell.
    #[allow(clippy::too_many_arguments)]
    fn typing(
        &mut self,
        ui: &mut Ui,
        t: &Theme,
        c: &CodeColors,
        rect: Rect,
        body: Rect,
        cell: Rect,
        id: Id,
        cells: &dyn Cells,
        free: bool,
    ) {
        let font = theme::regular(12.5);
        let focused = ui.memory(|m| m.has_focus(id));
        let Some(e) = &mut self.edit else {
            let at = pos2(
                cell.left().clamp(body.left(), body.right() - 6.0) + 2.0,
                cell.top().clamp(rect.top(), (rect.bottom() - 6.0).max(rect.top())) + 2.0,
            );
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(at, vec2(4.0, 4.0))));
            child.set_clip_rect(rect.intersect(ui.clip_rect()));
            child.visuals_mut().text_cursor.stroke = Stroke::NONE;
            child.visuals_mut().selection.bg_fill = Color32::TRANSPARENT;
            let mut nothing = String::new();
            child.add(
                egui::TextEdit::multiline(&mut nothing)
                    .id(id)
                    .frame(egui::Frame::NONE)
                    .font(egui::FontId::proportional(1.0))
                    .text_color(Color32::TRANSPARENT)
                    .desired_width(2.0)
                    .desired_rows(1)
                    .min_size(vec2(2.0, 2.0))
                    .interactive(focused)
                    .event_filter(filter()),
            );
            return;
        };
        // As wide as it takes, then as high. It grows away from the text,
        // which stays where the cell had it.
        let heading = cells.header() && e.line == 0;
        let font = if heading { theme::semibold(12.5) } else { font };
        let natural = ui.fonts_mut(|f| f.layout_no_wrap(e.text.clone(), font.clone(), c.text).size().x);
        let inner = 2.0 * PAD;
        let need = natural + inner + 2.0;
        let edge = rect.right() - 1.0;
        let end = cell.right().min(edge);
        let room = match e.right {
            true => end - body.left(),
            false => edge - cell.left().max(body.left()),
        };
        // (Too near the view's edge to read: it moves in.)
        let all = (edge - body.left()).max(40.0);
        let widest = room.min(cell.width().max(460.0)).max(need.min(120.0)).min(all);
        let wide = need.clamp(cell.width().min(widest), widest);
        let x = if e.right { end - wide } else { cell.left() };
        let x = x.min(edge - wide).max(body.left());
        let wrapped = ui.fonts_mut(|f| f.layout(e.text.clone(), font.clone(), c.text, wide - inner).size().y);
        let row = ui.fonts_mut(|f| f.row_height(&font));
        let tall = (wrapped + cell.height() - row).max(cell.height());
        let tall = tall.min((rect.height() - 8.0).clamp(cell.height(), 220.0));
        let y = cell.top().min(rect.bottom() - 4.0 - tall).max(rect.top());
        let r = Rect::from_min_size(pos2(x - 1.0, y - 1.0), vec2(wide + 1.0, tall + 1.0));
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        p.add(
            egui::Shadow {
                offset: [0, 2],
                blur: 10,
                spread: 0,
                color: t.shadow().gamma_multiply(0.6),
            }
            .as_shape(r, CornerRadius::same(3)),
        );
        p.rect_filled(r, CornerRadius::same(3), c.bg);
        let inside = r.shrink(2.0);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inside).id_salt("cell"));
        child.set_clip_rect(inside.intersect(p.clip_rect()));
        child.interact(r, id.with("cell"), Sense::click_and_drag());
        let above = ((cell.height() - row) / 2.0 - 1.0).round() as i8;
        egui::ScrollArea::vertical()
            .id_salt("cell-scroll")
            .auto_shrink([false; 2])
            .show(&mut child, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut e.text)
                        .id(id)
                        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                            left: PAD as i8 - 1,
                            right: PAD as i8 - 2,
                            top: above,
                            bottom: above,
                        }))
                        .horizontal_align(if e.right { egui::Align::RIGHT } else { egui::Align::LEFT })
                        .font(font)
                        .text_color(c.text)
                        .desired_width(inside.width())
                        .desired_rows(1)
                        .interactive(free)
                        .event_filter(filter()),
                );
            });
        p.rect_stroke(
            r,
            CornerRadius::same(3),
            Stroke::new(1.5, t.accent),
            egui::StrokeKind::Inside,
        );
    }
}

/// The keys that stay the table's: egui moves the focus with none of them.
fn filter() -> egui::EventFilter {
    egui::EventFilter {
        tab: true,
        horizontal_arrows: true,
        vertical_arrows: true,
        escape: true,
    }
}

/// What a key of the Editor's does to a cell being typed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Chord {
    /// Not one of them.
    Other,
    /// It's written first (Save, Find).
    Ends,
    /// The field has its own (Undo).
    Field,
}

/// Starts the field afresh, its cursor there: it keeps its own undo, which
/// is for one cell only.
fn cursor(ctx: &egui::Context, id: Id, at: Option<CCursor>) {
    let mut state = egui::text_edit::TextEditState::default();
    state
        .cursor
        .set_char_range(Some(CCursorRange::one(at.unwrap_or_default())));
    state.store(ctx, id);
}

/// One line of text in a cell, cut with "…" when it's longer. Whether it is.
fn text(p: &egui::Painter, s: &str, font: &egui::FontId, color: Color32, r: Rect, right: bool) -> bool {
    let mut job = LayoutJob::single_section(line(s), TextFormat::simple(font.clone(), color));
    job.wrap = TextWrapping::truncate_at_width((r.width() - 2.0 * PAD).max(4.0));
    let g = p.layout_job(job);
    let y = r.center().y - g.size().y / 2.0;
    let x = match right && !g.elided {
        true => r.right() - PAD - g.size().x,
        false => r.left() + PAD,
    };
    let cut = g.elided || s.contains('\n') || s.len() > 400;
    p.galley(pos2(x, y), g, color);
    cut
}

fn measure(ui: &Ui, s: &str, heading: bool) -> f32 {
    let font = if heading {
        theme::semibold(12.5)
    } else {
        theme::regular(12.5)
    };
    let w = ui.fonts_mut(|f| f.layout_no_wrap(line(s), font, Color32::WHITE).size().x);
    // (A heading's filter button has room beside it.)
    (w + 2.0 * PAD + if heading { 18.0 } else { 3.0 }).ceil()
}

/// A cell on one line, and no longer than a row could ever show.
fn line(s: &str) -> String {
    s.chars()
        .take(400)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Where Ctrl and an arrow go: to the end of what's filled, or over what's
/// empty to the next that isn't.
fn edge(cells: &dyn Cells, (l, c): (usize, usize), key: Key) -> (usize, usize) {
    use rayon::prelude::*;
    let (lines, columns) = (cells.lines(), cells.columns());
    let full = |l: usize, c: usize| l < lines && c < columns && !cells.cell(l, c).is_empty();
    let up_down = matches!(key, Key::ArrowUp | Key::ArrowDown);
    let (at, end) = if up_down { (l, lines) } else { (c, columns) };
    let has = |k: usize| if up_down { full(k, c) } else { full(l, k) };
    let on = has(at);
    let to = if matches!(key, Key::ArrowDown | Key::ArrowRight) {
        let next = at + 1;
        if next >= end {
            at.max(end.saturating_sub(1))
        } else {
            // On a filled cell with a filled one next: the last before a gap.
            let run = on && has(next);
            let found = (next..end).into_par_iter().find_first(|k| has(*k) != run);
            found.map_or(end - 1, |k| if run { k - 1 } else { k })
        }
    } else if at == 0 {
        0
    } else {
        let run = on && has(at - 1);
        let found = (0..at).into_par_iter().find_last(|k| has(*k) != run);
        found.map_or(0, |k| if run { k + 1 } else { k })
    };
    if up_down { (to, c) } else { (l, to) }
}

/// A column's name where it has none: A to Z, AA and so on.
pub(crate) fn letters(mut column: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (column % 26) as u8);
        if column < 26 {
            break;
        }
        column = column / 26 - 1;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// "B12" (or "12") as a row from 1 and a column.
pub(crate) fn place(s: &str) -> Option<(usize, Option<usize>)> {
    let s = s.trim().to_ascii_uppercase();
    let k = s.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(s.len());
    let (name, row) = s.split_at(k);
    let column = match name.len() {
        0 => None,
        1..=3 => Some(name.bytes().fold(0, |n, b| n * 26 + usize::from(b - b'A') + 1) - 1),
        _ => return None,
    };
    let row = row.trim();
    match row {
        "" if column.is_some() => Some((1, column)),
        _ => row.parse().ok().filter(|r| *r > 0).map(|r| (r, column)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_have_letters_and_places_read() {
        for (n, s) in [
            (0, "A"),
            (25, "Z"),
            (26, "AA"),
            (51, "AZ"),
            (52, "BA"),
            (701, "ZZ"),
            (702, "AAA"),
        ] {
            assert_eq!(letters(n), s);
            assert_eq!(place(&format!("{s}7")), Some((7, Some(n))));
        }
        assert_eq!(place(" b12 "), Some((12, Some(1))));
        assert_eq!(place("12"), Some((12, None)));
        assert_eq!(place("C"), Some((1, Some(2))));
        for s in ["", "0", "B0", "12B", "ABCD1", "x y"] {
            assert_eq!(place(s), None, "{s}");
        }
    }
}
