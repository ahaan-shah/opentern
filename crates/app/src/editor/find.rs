//! Find, Replace and Go to line in the Script Editor: a small bar over the
//! code's top right corner, with Pine Editor's keys (Ctrl+F, Ctrl+H, Ctrl+G,
//! F3). The match the bar is on
//! is simply the code's selection, so closing it leaves the cursor there.
//! In a table's file it's a row of its own instead (`find_row.rs`).
//!
//! Every open file has its own (`Doc::find`); what's only about the bar on
//! screen is the Editor's (`Shown`).

use super::{CRUMB_H, code_colors};
use crate::app::App;
use crate::i18n::{tr, trf};
use crate::icons::ph;
use crate::keys::{Action, Chord, Ed};
use crate::motion;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets as w;
use egui::text::{CCursor, CCursorRange};
use egui::{Align2, CornerRadius, Id, Key, Modifiers, Rect, Sense, Stroke, Ui, pos2, vec2};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

/// A row of the bar, and how far it reaches up over the breadcrumbs.
const ROW: f32 = 42.0;
const LIFT: f32 = CRUMB_H - 2.0;

/// Which bar is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bar {
    Find,
    Line,
}

/// A field in the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Find,
    Replace,
    Line,
}

/// Whose Find it is: a number no other has, so one renamed keeps its fields'
/// undo and one closed and opened again starts afresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Of(u64);

impl Default for Of {
    fn default() -> Of {
        static LAST: AtomicU64 = AtomicU64::new(1);
        Of(LAST.fetch_add(1, Ordering::Relaxed))
    }
}

impl Of {
    fn field(self, field: Field) -> Id {
        Id::new(("editor-find", self.0, field as u8))
    }
}

/// What's looked for, and how.
#[derive(Clone, Debug, Default, Hash, PartialEq, Eq)]
pub(crate) struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

/// A match: its bytes, its characters, and the (line, column) it starts and
/// ends at, 0-based.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Hit {
    pub bytes: Range<usize>,
    pub chars: (usize, usize),
    pub from: (usize, usize),
    pub to: (usize, usize),
}

/// An open file's Find, kept while the file is open.
#[derive(Default)]
pub(crate) struct Find {
    of: Of,
    pub bar: Option<Bar>,
    /// The Replace row is open.
    pub replacing: bool,
    pub query: Query,
    pub with: String,
    /// The line typed in Go to line.
    line: String,
    pub hits: Vec<Hit>,
    /// The regular expression doesn't read (it may be half typed).
    bad: bool,
    /// What `hits` were found in and for.
    seen: u64,
    /// The code's selection (first and last character), kept while it doesn't
    /// have the keyboard: egui drops a field's when it loses it.
    selected: Option<(usize, usize)>,
    /// Characters of the code to bring into view.
    pub(super) reveal: Option<(usize, usize)>,
    /// The bar that was open last: it's still there as it slides shut.
    last: Option<Bar>,
}

/// The bar on screen: what's about the frame, not the file.
#[derive(Default)]
pub(crate) struct Shown {
    /// The file in front.
    of: Option<Of>,
    /// Its text or its bar had the keyboard last frame: Esc takes the focus
    /// away before any widget runs.
    near: bool,
    /// The search options' menu is open.
    options: bool,
    /// Give a field the keyboard, selecting what's in it or not.
    focus: Option<(Of, Field, bool)>,
    /// The bar's row, in a table's file.
    row: Option<row::Row>,
}

const SHOWN: &str = "editor-find-shown";
const UNFOLD: &str = "editor-find-unfold";

impl Query {
    fn compile(&self) -> Option<regex::Regex> {
        let pattern = if self.regex {
            self.text.clone()
        } else {
            regex::escape(&self.text)
        };
        regex::RegexBuilder::new(&pattern)
            .case_insensitive(!self.case)
            .multi_line(true)
            .crlf(true)
            .build()
            .ok()
    }

    /// Whether a cell has a match; None when the expression doesn't read.
    pub(super) fn matcher(&self) -> Option<impl Fn(&str) -> bool + Send + Sync + use<>> {
        // (With nothing to look for, every match is empty.)
        let (re, word) = (self.compile()?, self.word);
        Some(move |s: &str| {
            re.find_iter(s)
                .any(|m| !m.is_empty() && (!word || whole_word(s, &m.range())))
        })
    }

    /// `cell` with its matches replaced.
    pub(super) fn replaced(&self, cell: &str, with: &str) -> String {
        let (Some(re), Some(hits)) = (self.compile(), self.find(cell)) else {
            return cell.to_string();
        };
        let mut out = String::with_capacity(cell.len());
        let mut last = 0;
        for h in &hits {
            out.push_str(&cell[last..h.bytes.start]);
            out.push_str(&self.replacement(&re, cell, h, with));
            last = h.bytes.end;
        }
        out + &cell[last..]
    }

    /// Every match in `text`, in order; None when the expression doesn't
    /// read. Empty matches (`^`, `a*`) are left out.
    pub(crate) fn find(&self, text: &str) -> Option<Vec<Hit>> {
        if self.text.is_empty() {
            return Some(Vec::new());
        }
        let re = self.compile()?;
        let (mut byte, mut ci, mut line, mut col) = (0, 0, 0, 0);
        // Counts on from the last place to `to`, so the text is read once.
        let mut place = |to: usize| {
            for c in text[byte..to].chars() {
                ci += 1;
                col += 1;
                if c == '\n' {
                    line += 1;
                    col = 0;
                }
            }
            byte = to;
            (ci, (line, col))
        };
        Some(
            re.find_iter(text)
                .map(|m| m.range())
                .filter(|r| !r.is_empty() && (!self.word || whole_word(text, r)))
                .map(|r| {
                    let (a, from) = place(r.start);
                    let (b, to) = place(r.end);
                    Hit {
                        bytes: r,
                        chars: (a, b),
                        from,
                        to,
                    }
                })
                .collect(),
        )
    }

    /// What replaces `hit`: `with` as typed, or with its `$1`, `$&` and `\n`
    /// filled in when it's a regular expression.
    fn replacement(&self, re: &regex::Regex, text: &str, hit: &Hit, with: &str) -> String {
        match re.captures_at(text, hit.bytes.start).filter(|_| self.regex) {
            Some(caps) => expand(with, &caps),
            None => with.to_string(),
        }
    }
}

/// What was asked of the bar this frame.
#[derive(Default)]
struct Did {
    changed: bool,
    /// To the next match, or the one before (true).
    step: Option<bool>,
    one: bool,
    all: bool,
    close: bool,
}

impl super::Editor {
    /// The Find of the file in front.
    pub(crate) fn find(&self) -> Option<&Find> {
        self.doc().map(|d| &d.find)
    }

    fn find_mut(&mut self) -> Option<&mut Find> {
        self.docs.get_mut(self.active).map(|d| &mut d.find)
    }

    /// Gives a field of its bar the keyboard, once it's drawn.
    fn focus_find(&mut self, field: Field, all: bool) {
        self.find_shown.focus = self.find().map(|f| (f.of, field, all));
    }

    /// The search options, under their button. True: one was changed.
    fn find_options(&mut self, t: &Theme, more: &egui::Response) -> bool {
        let mut changed = false;
        let Some(f) = self.find_mut() else { return false };
        let q = &mut f.query;
        let menu = egui::Popup::menu(more)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(220.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                for (on, label) in [
                    (&mut q.case, tr("Match case")),
                    (&mut q.word, tr("Whole word")),
                    (&mut q.regex, tr("Regular expression")),
                ] {
                    let icon = if *on { ph::CHECK } else { " " };
                    if w::menu_item(ui, t, Some(icon), label, "", *on).clicked() {
                        *on = !*on;
                        changed = true;
                    }
                }
            });
        self.find_shown.options = menu.is_some();
        if more.clicked() || changed {
            // Typing stays in the field, not symbol search.
            self.focus_find(Field::Find, false);
        }
        changed
    }
}

impl Find {
    /// The id of a field of its bar.
    pub(crate) fn id(&self, field: Field) -> Id {
        self.of.field(field)
    }

    /// Something of it would be missed.
    pub(super) fn in_use(&self) -> bool {
        let q = &self.query;
        self.bar.is_some()
            || !(q.text.is_empty() && self.with.is_empty() && self.line.is_empty())
            || q.case
            || q.word
            || q.regex
    }

    /// The file was read again as `text`: nothing points past its end.
    pub(super) fn reread(&mut self, text: &str) {
        self.reveal = None;
        if let Some((a, b)) = self.selected {
            let n = text.chars().count();
            self.selected = Some((a.min(n), b.min(n)));
        }
    }

    /// Where it is: "3 of 12".
    fn count(&self, current: Option<usize>, total: usize) -> String {
        match current {
            _ if self.query.text.is_empty() => String::new(),
            _ if self.bad => tr("Invalid pattern").to_string(),
            _ if total == 0 => tr("No matches").to_string(),
            Some(k) => trf!("{n} of {total}", n = k + 1),
            None => trf!("{n} of {total}", n = "–"),
        }
    }
}

/// Neither end of `r` is inside a longer word.
fn whole_word(text: &str, r: &Range<usize>) -> bool {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let m = &text[r.clone()];
    !(word(text[..r.start].chars().next_back()) && word(m.chars().next()))
        && !(word(m.chars().next_back()) && word(text[r.end..].chars().next()))
}

/// A replacement as VS Code and Pine Editor read it: `$1` to `$99`, `$&` (or
/// `$0`) for the whole match, `$$` for a dollar, `\n`, `\t` and `\\`. (The
/// regex crate's own reads `$1a` as a group called "1a".)
fn expand(with: &str, caps: &regex::Captures) -> String {
    let group = |n: usize| caps.get(n).map_or("", |m| m.as_str());
    let cs: Vec<char> = with.chars().collect();
    let digit = |i: usize| cs.get(i).and_then(|c| c.to_digit(10)).map(|d| d as usize);
    let mut out = String::new();
    let mut i = 0;
    while i < cs.len() {
        let next = cs.get(i + 1).copied();
        let mut used = 2;
        match (cs[i], next) {
            ('$', Some('$')) => out.push('$'),
            ('$', Some('&')) => out.push_str(group(0)),
            ('\\', Some('n')) => out.push('\n'),
            ('\\', Some('t')) => out.push('\t'),
            ('\\', Some('\\')) => out.push('\\'),
            ('$', _) if digit(i + 1).is_some_and(|d| d < caps.len()) => {
                let one = digit(i + 1).unwrap_or(0);
                match digit(i + 2).map(|d| one * 10 + d) {
                    Some(two) if one > 0 && two < caps.len() => {
                        out.push_str(group(two));
                        used = 3;
                    }
                    _ => out.push_str(group(one)),
                }
            }
            (c, _) => {
                out.push(c);
                used = 1;
            }
        }
        i += used;
    }
    out
}

/// "120" or "120:5" as a 0-based line and column.
fn parse_line(s: &str) -> Option<(usize, usize)> {
    let (line, col) = s.trim().split_once([':', ',']).unwrap_or((s.trim(), ""));
    let line: usize = line.trim().parse().ok()?;
    let col: usize = match col.trim() {
        "" => 1,
        c => c.parse().ok()?,
    };
    Some((line.saturating_sub(1), col.saturating_sub(1)))
}

/// The word that character `at` is in or beside, first to last character.
fn word_at(text: &str, at: usize) -> Option<(usize, usize)> {
    let cs: Vec<char> = text.chars().collect();
    let at = at.min(cs.len());
    let word = |c: &&char| c.is_alphanumeric() || **c == '_';
    let start = at - cs[..at].iter().rev().take_while(word).count();
    let end = at + cs[at..].iter().take_while(word).count();
    (start < end).then_some((start, end))
}

/// A field's selection as egui has it, first to last character.
fn selection(ctx: &egui::Context, id: Id) -> (usize, usize) {
    egui::TextEdit::load_state(ctx, id)
        .and_then(|s| s.cursor.char_range())
        .map(|r| {
            let (a, b) = (r.primary.index.0, r.secondary.index.0);
            (a.min(b), a.max(b))
        })
        .unwrap_or((0, 0))
}

impl App {
    /// Each frame, once it's known which file is in front. Another one than
    /// last frame shows its bar as it was left: nothing slides, and no key
    /// meant for the other's is taken here.
    pub(super) fn find_in_front(&mut self, ctx: &egui::Context) {
        let of = self.editor.find().map(|f| f.of);
        let s = &mut self.editor.find_shown;
        s.row = None;
        if s.of == of {
            return;
        }
        *s = Shown {
            of,
            focus: s.focus.filter(|(f, ..)| Some(*f) == of),
            ..Default::default()
        };
        motion::snap(ctx, Id::new(SHOWN));
        motion::snap(ctx, Id::new(UNFOLD));
    }

    /// How far its bar is open, and its Replace.
    fn find_motion(&self, ctx: &egui::Context) -> (f32, f32) {
        let (open, replacing) = self.editor.find().map_or((false, false), |f| {
            (f.bar.is_some(), f.bar == Some(Bar::Find) && f.replacing)
        });
        let shown = motion::glide(ctx, Id::new(SHOWN), open);
        let unfold = motion::glide(ctx, Id::new(UNFOLD), replacing && !self.find_readonly());
        (shown, unfold)
    }

    fn find_readonly(&self) -> bool {
        self.editor
            .doc()
            .is_none_or(|d| d.readonly || self.typing_view(&d.key).is_some())
    }

    /// Finds again when the code or what's looked for changed.
    pub(super) fn find_refresh(&mut self) -> bool {
        let (ctx, table) = (self.egui_ctx.clone(), self.table_doc().is_some());
        let Some(doc) = self.editor.docs.get_mut(self.editor.active) else {
            return false;
        };
        if table && doc.find.bar == Some(Bar::Find) {
            let query = doc.find.query.clone();
            let new = doc.find_cells(&ctx, &query);
            let bad = matches!(doc.table.hits.got, Some(None));
            let f = &mut doc.find;
            (f.bad, f.seen) = (bad, 0);
            f.hits.clear();
            return new;
        }
        let f = &mut doc.find;
        if f.bar != Some(Bar::Find) {
            f.hits.clear();
            f.seen = 0;
            return false;
        }
        let mut h = std::hash::DefaultHasher::new();
        (doc.text.rev(), &f.query).hash(&mut h);
        let now = h.finish();
        if f.seen == now {
            return false;
        }
        f.seen = now;
        let found = f.query.find(&doc.text);
        f.bad = found.is_none();
        f.hits = found.unwrap_or_default();
        true
    }

    /// The code's selection, also while the bar has the keyboard.
    pub(super) fn code_selection(&self, ctx: &egui::Context, id: Id) -> (usize, usize) {
        match self.editor.find().and_then(|f| f.selected) {
            Some(sel) if !ctx.memory(|m| m.has_focus(id)) => sel,
            _ => selection(ctx, id),
        }
    }

    /// The match that's selected in the code.
    pub(super) fn find_current(&self, ctx: &egui::Context, id: Id) -> Option<usize> {
        if let Some(d) = self.table_doc() {
            return d.cell_hit();
        }
        let sel = self.code_selection(ctx, id);
        self.editor.find()?.hits.iter().position(|h| h.chars == sel)
    }

    /// Selects characters `a` to `b` of the code and brings them into view.
    pub(super) fn select_code(&mut self, ctx: &egui::Context, id: Id, (a, b): (usize, usize)) {
        if self.table_doc().is_some() {
            return;
        }
        let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
        state.store(ctx, id);
        if let Some(d) = self.editor.docs.get_mut(self.editor.active) {
            d.find.selected = Some((a, b));
            d.find.reveal = Some((a, b));
            // The status bar's, which the code only sets while it has the
            // keyboard.
            let (mut line, mut col) = (1, 1);
            for c in d.text.chars().take(b) {
                col += 1;
                if c == '\n' {
                    line += 1;
                    col = 1;
                }
            }
            d.caret = (line, col);
        }
        ctx.request_repaint();
    }

    /// To the next match (or the one before), round the end.
    fn find_step(&mut self, ctx: &egui::Context, id: Id, back: bool) {
        self.find_refresh();
        if let Some(d) = self.table_doc_mut() {
            d.step_hit(back, false);
            return ctx.request_repaint();
        }
        let (s, e) = self.code_selection(ctx, id);
        let hits = self.editor.find().map_or(&[][..], |f| &f.hits);
        let to = if back {
            hits.iter().rev().find(|h| h.chars.1 <= s).or(hits.last())
        } else {
            hits.iter().find(|h| h.chars.0 >= e).or(hits.first())
        };
        if let Some(c) = to.map(|h| h.chars) {
            self.select_code(ctx, id, c);
        }
    }

    /// To the first match from where the cursor is, as it's typed.
    fn find_typed(&mut self, ctx: &egui::Context, id: Id) {
        self.find_refresh();
        if let Some(d) = self.table_doc_mut() {
            d.step_hit(false, true);
            return ctx.request_repaint();
        }
        let (s, _) = self.code_selection(ctx, id);
        let hits = self.editor.find().map_or(&[][..], |f| &f.hits);
        if let Some(c) = hits.iter().find(|h| h.chars.0 >= s).or(hits.first()).map(|h| h.chars) {
            self.select_code(ctx, id, c);
        }
    }

    /// Replaces the selected match and goes to the next; with none selected,
    /// only goes to it.
    fn replace_one(&mut self, ctx: &egui::Context, id: Id) {
        self.find_refresh();
        let Some(k) = self.find_current(ctx, id) else {
            return self.find_step(ctx, id, false);
        };
        let Some(re) = self.editor.find().and_then(|f| f.query.compile()) else {
            return;
        };
        if self.find_readonly() {
            return;
        }
        if self.table_doc().is_some() {
            self.replace_in_table(ctx, false);
            return self.find_step(ctx, id, false);
        }
        let doc = &mut self.editor.docs[self.editor.active];
        let f = &doc.find;
        let hit = f.hits[k].clone();
        let new = f.query.replacement(&re, &doc.text, &hit, &f.with);
        doc.text.replace_range(hit.bytes, &new);
        let end = hit.chars.0 + new.chars().count();
        self.select_code(ctx, id, (end, end));
        self.find_step(ctx, id, false);
    }

    /// Replaces every match, as one step of undo. The code takes the
    /// keyboard, so Ctrl+Z takes it back.
    fn replace_all(&mut self, ctx: &egui::Context, id: Id) {
        self.find_refresh();
        if self.table_doc().is_some() {
            self.replace_in_table(ctx, true);
            return ctx.memory_mut(|m| m.request_focus(id));
        }
        let Some(re) = self.editor.find().and_then(|f| f.query.compile()) else {
            return;
        };
        if self.find_readonly() || self.editor.find().is_none_or(|f| f.hits.is_empty()) {
            return;
        }
        let (s, _) = self.code_selection(ctx, id);
        let doc = &mut self.editor.docs[self.editor.active];
        let f = &doc.find;
        let mut out = String::with_capacity(doc.text.len());
        let mut last = 0;
        for h in &f.hits {
            out.push_str(&doc.text[last..h.bytes.start]);
            out.push_str(&f.query.replacement(&re, &doc.text, h, &f.with));
            last = h.bytes.end;
        }
        out.push_str(&doc.text[last..]);
        let at = s.min(out.chars().count());
        doc.text = out.into();
        self.find_refresh();
        self.select_code(ctx, id, (at, at));
        ctx.memory_mut(|m| m.request_focus(id));
    }

    fn replace_in_table(&mut self, ctx: &egui::Context, all: bool) {
        if let Some(d) = self.table_doc_mut() {
            let (query, with) = (d.find.query.clone(), d.find.with.clone());
            d.replace_cells(ctx, &query, &with, all);
        }
    }

    /// Opens the bar, looking for what's selected in the code, or the word the
    /// cursor is in.
    pub(crate) fn open_find(&mut self, ctx: &egui::Context, id: Id, replace: bool) {
        let in_bar = [Field::Find, Field::Replace].contains(&self.find_field(ctx).unwrap_or(Field::Line));
        // (In a table it looks for what it last did.)
        let table = self.table_doc().is_some();
        let (mut s, mut e) = if table { (0, 0) } else { self.code_selection(ctx, id) };
        if s == e
            && !in_bar
            && !table
            && let Some(word) = self.editor.doc().and_then(|d| word_at(&d.text, s))
        {
            (s, e) = word;
            self.select_code(ctx, id, word);
        }
        let picked: String = match self.editor.doc() {
            Some(d) if !in_bar && !table => d.text.chars().skip(s).take(e - s).collect(),
            _ => String::new(),
        };
        let readonly = self.find_readonly();
        let Some(f) = self.editor.find_mut() else { return };
        if !picked.is_empty() && !picked.contains('\n') {
            f.query.text = if f.query.regex { regex::escape(&picked) } else { picked };
        }
        let was_open = f.bar == Some(Bar::Find);
        f.bar = Some(Bar::Find);
        f.replacing = (replace || (was_open && f.replacing)) && !readonly;
        let to_replace = f.replacing && replace && was_open && !f.query.text.is_empty();
        let field = if to_replace { Field::Replace } else { Field::Find };
        self.editor.focus_find(field, true);
        self.find_refresh();
    }

    pub(super) fn open_go_to_line(&mut self) {
        let Some(f) = self.editor.find_mut() else { return };
        f.bar = Some(Bar::Line);
        f.line.clear();
        self.editor.focus_find(Field::Line, true);
    }

    fn close_find(&mut self, ctx: &egui::Context, id: Id) {
        let sel = self.code_selection(ctx, id);
        self.select_code(ctx, id, sel);
        if let Some(f) = self.editor.find_mut() {
            f.bar = None;
        }
        self.find_refresh();
        ctx.memory_mut(|m| m.request_focus(id));
    }

    /// Goes to the line typed, past the end to the last one.
    fn go_to_line(&mut self, ctx: &egui::Context, id: Id) {
        if let Some(d) = self.table_doc_mut() {
            let place = d.find.line.clone();
            d.go_to_cell(ctx, &place);
            return self.editor.focus_find(Field::Line, true);
        }
        let Some(d) = self.editor.doc() else { return };
        let Some((line, col)) = parse_line(&d.find.line) else {
            return;
        };
        let lines: Vec<usize> = d.text.split('\n').map(|l| l.chars().count()).collect();
        let line = line.min(lines.len() - 1);
        let at = lines[..line].iter().map(|n| n + 1).sum::<usize>() + col.min(lines[line]);
        self.select_code(ctx, id, (at, at));
        // It stays for the next line; Esc closes it.
        self.editor.focus_find(Field::Line, true);
    }

    /// The bar's field with the keyboard.
    pub(super) fn find_field(&self, ctx: &egui::Context) -> Option<Field> {
        let (on, f) = (ctx.memory(|m| m.focused())?, self.editor.find()?);
        [Field::Find, Field::Replace, Field::Line]
            .into_iter()
            .find(|k| f.id(*k) == on)
    }

    /// The keys, before the code and the bar's fields see them. Another
    /// field with the keyboard (the agent's prompt) keeps its own.
    pub(super) fn find_keys(&mut self, ui: &Ui, id: Id) {
        let ctx = ui.ctx().clone();
        let on = ctx.memory(|m| m.focused());
        let field = self.find_field(&ctx);
        if self.modal.is_some() || (on.is_some() && on != Some(id) && field.is_none()) {
            return;
        }
        let find = self.keys.pressed(ui, Ed::Find);
        let replace = self.keys.pressed(ui, Ed::Replace);
        let line = self.keys.pressed(ui, Ed::Line);
        if find || replace {
            self.open_find(&ctx, id, replace);
        } else if line {
            self.open_go_to_line();
        }
        let looking = self.editor.find().is_some_and(|f| !f.query.text.is_empty());
        if looking && (self.editor.find_shown.near || on.is_some()) {
            // (Cmd G and Cmd Shift G step too on macOS, until they're given
            // to something.)
            let mac = |e: Ed, m: Modifiers| {
                let free = !Ed::ALL
                    .iter()
                    .any(|o| self.keys.editor(*o) == Some(Chord::new(Key::G, m)));
                cfg!(target_os = "macos")
                    && free
                    && self.keys.is_default(Action::Editor(e))
                    && ui.input_mut(|i| i.consume_key(m, Key::G))
            };
            let back = self.keys.pressed(ui, Ed::Previous) || mac(Ed::Previous, Modifiers::COMMAND | Modifiers::SHIFT);
            let next = self.keys.pressed(ui, Ed::Next) || mac(Ed::Next, Modifiers::COMMAND);
            if back || next {
                if let Some(f) = self.editor.find_mut() {
                    f.bar = Some(Bar::Find);
                }
                self.find_step(&ctx, id, back);
            }
        }
        // Esc closes the options' menu first, then the bar.
        if self.editor.find_shown.options && ui.input(|i| i.key_pressed(Key::Escape)) {
            return self.editor.focus_find(Field::Find, false);
        }
        // Esc has taken the focus already, so it goes by last frame's.
        if self.editor.find().is_some_and(|f| f.bar.is_some())
            && self.editor.find_shown.near
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            return self.close_find(&ctx, id);
        }
        if let Some(field) = field {
            let replacing = self.editor.find().is_some_and(|f| f.replacing) && !self.find_readonly();
            let (back, enter, tab) = ui.input_mut(|i| {
                (
                    i.consume_key(Modifiers::SHIFT, Key::Enter),
                    i.consume_key(Modifiers::NONE, Key::Enter),
                    replacing
                        && field != Field::Line
                        && (i.consume_key(Modifiers::SHIFT, Key::Tab) || i.consume_key(Modifiers::NONE, Key::Tab)),
                )
            });
            match field {
                Field::Find if back || enter => self.find_step(&ctx, id, back),
                Field::Replace if enter => self.replace_one(&ctx, id),
                Field::Line if enter => self.go_to_line(&ctx, id),
                Field::Find if tab => self.editor.focus_find(Field::Replace, true),
                Field::Replace if tab => self.editor.focus_find(Field::Find, true),
                _ => {}
            }
        }
    }

    /// The line Go to line went to, lit while its field has the keyboard.
    pub(super) fn line_gone_to(&self) -> Option<usize> {
        let d = self.editor.doc()?;
        let here = d.find.bar == Some(Bar::Line) && d.find.selected.is_some();
        here.then(|| d.caret.0.saturating_sub(1))
    }

    /// How much of the code's top the bar covers.
    pub(super) fn find_covers(&self) -> f32 {
        let Some(f) = self.editor.find().filter(|_| self.editor.find_shown.row.is_none()) else {
            return 0.0;
        };
        match f.bar {
            Some(Bar::Find) if f.replacing => 2.0 * ROW - LIFT + 8.0,
            Some(_) => ROW - LIFT + 8.0,
            None => 0.0,
        }
    }

    /// The bar, made as Bar Replay's controls are (`chart/replay.rs`: the same
    /// buttons, rules, padding and corners): one surface at the top right, up over the breadcrumbs' empty
    /// end, so a single row only covers the end of the code's (`area`) first line.
    pub(super) fn find_bar(&mut self, ui: &mut Ui, t: &Theme, area: Rect, id: Id) {
        if let Some(row) = self.editor.find_shown.row {
            return self.find_row(ui, t, row, id);
        }
        const BTN: f32 = 32.0;
        const RULE: f32 = 9.0;
        const GUTTER: f32 = 40.0;
        const PAD: f32 = 5.0;
        let ctx = ui.ctx().clone();
        let readonly = self.find_readonly();
        self.keep_selection(&ctx, id);
        let (shown, unfold) = self.find_motion(&ctx);
        let Some(f) = self.editor.find() else { return };
        let (of, replacing) = (f.of, f.bar == Some(Bar::Find) && f.replacing && !readonly);
        let Some(bar) = f.bar else {
            self.editor.find_shown.near = ctx.memory(|m| m.has_focus(id));
            return;
        };
        let wide = if bar == Bar::Find { 430.0 } else { 250.0 };
        let width = f32::min(wide, area.width() - 20.0);
        // It settles down into place as it opens.
        let top = area.top() - LIFT - 5.0 * (1.0 - shown);
        let r = Rect::from_min_size(
            pos2(area.right() - 10.0 - width, top),
            vec2(width, ROW * (1.0 + unfold)),
        );
        let round = CornerRadius::same(12);
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(("editor-find", of)));
        ui.multiply_opacity(shown);
        ui.painter().add(ui.visuals().popup_shadow.as_shape(r, round));
        ui.painter().rect(
            r,
            round,
            t.popup(),
            Stroke::new(1.0, t.edge()),
            egui::StrokeKind::Inside,
        );
        // The code under it takes no clicks.
        ui.interact(r, Id::new("editor-find-bar"), Sense::click_and_drag());
        // The Replace row is uncovered as the bar grows.
        ui.set_clip_rect(r.intersect(ui.clip_rect()));
        let painter = ui.painter().clone();
        let glyph = |y: f32, glyph: &str| {
            let at = pos2(r.left() + GUTTER / 2.0 + 1.0, y + ROW / 2.0);
            painter.text(at, Align2::CENTER_CENTER, glyph, theme::regular(17.0), t.text3);
        };

        let mut at =
            |r: Rect, salt: &str| ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(("editor-find", salt)));
        // No box of its own: the bar is the field.
        let input = |ui: &mut Ui, text: &mut String, field: Field, hint: &str, bad: bool| {
            let font = theme::regular(13.0);
            let row = ui.fonts_mut(|f| f.row_height(&font));
            let color = if bad { t.warn } else { t.text };
            ui.add(
                w::field(text)
                    .id(of.field(field))
                    .frame(
                        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, ((ROW - row) / 2.0).round() as i8)),
                    )
                    .hint_text(egui::RichText::new(hint).color(t.text3))
                    .font(font)
                    .text_color(color)
                    .desired_width(f32::INFINITY)
                    // Tab goes to the other field (`find_keys`).
                    .lock_focus(replacing),
            )
        };
        let square = |right: f32, y: f32| Rect::from_min_size(pos2(right - BTN, y + (ROW - BTN) / 2.0), vec2(BTN, BTN));
        let x = r.left() + GUTTER;

        let rule = |right: &mut f32| {
            let x = *right - RULE / 2.0;
            painter.vline(x, top + PAD + 6.0..=top + ROW - PAD - 6.0, Stroke::new(1.0, t.border));
            *right -= RULE;
        };

        if bar == Bar::Line {
            glyph(top, ph::HASH);
            let table = self.table_doc().map(super::Doc::table_rows);
            let lines = table.unwrap_or_else(|| self.editor.doc().map_or(1, |d| d.text.split('\n').count()));
            let range = painter.text(
                pos2(r.right() - PAD - BTN - 6.0, top + ROW / 2.0),
                Align2::RIGHT_CENTER,
                format!("1–{lines}"),
                theme::regular(12.0),
                t.text3,
            );
            let row = Rect::from_min_max(pos2(x, top), pos2(range.left() - 8.0, top + ROW));
            let Some(f) = self.editor.find_mut() else { return };
            let reads = match table {
                Some(_) => super::grid::place(&f.line).is_some(),
                None => parse_line(&f.line).is_some(),
            };
            let bad = !f.line.trim().is_empty() && !reads;
            let hint = if table.is_some() {
                tr("Go to cell")
            } else {
                tr("Go to line")
            };
            input(&mut at(row, "line"), &mut f.line, Field::Line, hint, bad);
            let b = square(r.right() - PAD, top);
            if w::tool_button(&mut at(b, "close"), t, ph::X, tr("Close"), false, BTN).clicked() {
                self.close_find(&ctx, id);
            }
        } else {
            glyph(top, ph::MAGNIFYING_GLASS);
            let current = self.find_current(&ctx, id);
            let total = self.find_total();
            // From the right: close, replace, the arrows, a hairline, how it
            // looks, the count; the rest is the field's.
            let mut right = r.right() - PAD;
            let b = square(right, top);
            let close = w::tool_button(&mut at(b, "close"), t, ph::X, tr("Close"), false, BTN).clicked();
            right -= BTN;
            if !readonly {
                let tip = self.keys.tip(tr("Replace"), Action::Editor(Ed::Replace));
                let b = square(right, top);
                if w::tool_button(&mut at(b, "replace"), t, ph::REPEAT, &tip, replacing, BTN).clicked() {
                    if let Some(f) = self.editor.find_mut() {
                        f.replacing = !replacing;
                    }
                    let to = if replacing { Field::Find } else { Field::Replace };
                    self.editor.focus_find(to, true);
                }
                right -= BTN;
            }
            rule(&mut right);
            let mut step = None;
            for (glyph, tip, back) in [
                (ph::CARET_DOWN, trf!("Next match ({})", "Enter"), false),
                (ph::CARET_UP, trf!("Previous match ({})", "Shift Enter"), true),
            ] {
                let b = square(right, top);
                let mut child = at(b, glyph);
                if total == 0 {
                    child.disable();
                }
                if w::tool_button(&mut child, t, glyph, &tip, false, BTN).clicked() {
                    step = Some(back);
                }
                right -= BTN;
            }
            rule(&mut right);
            let q = self.editor.find().map(|f| &f.query);
            let mut changed = false;
            // How it looks, in words rather than three cryptic buttons; lit
            // while any of them is on.
            let on = q.is_some_and(|q| q.case || q.word || q.regex);
            let b = square(right, top);
            let tip = tr("Search options");
            let more = w::tool_button(&mut at(b, "options"), t, ph::SLIDERS_HORIZONTAL, tip, on, BTN);
            right -= BTN;
            changed |= self.editor.find_options(t, &more);
            let Some(f) = self.editor.find_mut() else { return };
            // Where it is: "3 of 12".
            let count = f.count(current, total);
            let count = painter.text(
                pos2(right - 6.0, top + ROW / 2.0),
                Align2::RIGHT_CENTER,
                count,
                theme::regular(12.0),
                if f.bad { t.warn } else { t.text3 },
            );
            let field = Rect::from_min_max(pos2(x, top), pos2(count.left() - 8.0, top + ROW));
            changed |= input(
                &mut at(field, "find"),
                &mut f.query.text,
                Field::Find,
                tr("Find"),
                f.bad,
            )
            .changed();

            let (mut one, mut all) = (false, false);
            if replacing {
                let y = top + ROW;
                painter.hline(r.left() + 1.0..=r.right() - 1.0, y, Stroke::new(1.0, t.border));
                glyph(y, ph::REPEAT);
                let mut right = r.right() - PAD;
                for (label, tip, hit) in [(tr("Replace all"), "", &mut all), (tr("Replace"), "Enter", &mut one)] {
                    let font = theme::medium(12.5);
                    let wide = w::widest(&at(r, "measure"), font.clone(), [label]) + 18.0;
                    let b = Rect::from_min_max(pos2(right - wide, y + PAD), pos2(right, y + ROW - PAD));
                    let mut child = at(b, label);
                    if total == 0 {
                        child.disable();
                    }
                    let (b, resp) = child.allocate_exact_size(b.size(), Sense::click());
                    let hover = motion::hover(&resp);
                    let p = child.painter();
                    p.rect_filled(b, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), hover));
                    let c = motion::lerp_color(t.text2, t.text, hover);
                    p.text(b.center(), Align2::CENTER_CENTER, label, font, c);
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    *hit = if tip.is_empty() { resp } else { resp.tip(tip) }.clicked();
                    right -= wide + 2.0;
                }
                let field = Rect::from_min_max(pos2(x, y), pos2(right - 6.0, y + ROW));
                input(
                    &mut at(field, "with"),
                    &mut f.with,
                    Field::Replace,
                    tr("Replace with"),
                    false,
                );
            }
            let did = Did {
                changed,
                step,
                one,
                all,
                close,
            };
            self.find_did(&ctx, id, did);
        }

        self.find_focus(&ctx, id);
    }

    /// Notes the text's selection while it has the keyboard.
    fn keep_selection(&mut self, ctx: &egui::Context, id: Id) {
        if ctx.memory(|m| m.has_focus(id))
            && let Some(f) = self.editor.find_mut()
        {
            f.selected = Some(selection(ctx, id));
        }
    }

    /// How many matches there are.
    fn find_total(&self) -> usize {
        let hits = self.editor.find().map_or(0, |f| f.hits.len());
        self.table_doc().map_or(hits, |d| d.cell_hits().len())
    }

    /// Does what was asked of the bar.
    fn find_did(&mut self, ctx: &egui::Context, id: Id, did: Did) {
        if did.changed {
            self.find_typed(ctx, id);
        }
        if let Some(back) = did.step {
            self.find_step(ctx, id, back);
            self.editor.focus_find(Field::Find, false);
        }
        if did.one {
            self.replace_one(ctx, id);
            self.editor.focus_find(Field::Replace, false);
        } else if did.all {
            self.replace_all(ctx, id);
        }
        if did.close {
            self.close_find(ctx, id);
        }
    }

    /// Gives a field the keyboard, when one is to have it.
    fn find_focus(&mut self, ctx: &egui::Context, id: Id) {
        let asked = self.editor.find_shown.focus.take();
        if let (Some((of, field, all)), Some(f)) = (asked, self.editor.find())
            && of == f.of
        {
            let id = f.id(field);
            ctx.memory_mut(|m| m.request_focus(id));
            if all {
                let text = match field {
                    Field::Find => &f.query.text,
                    Field::Replace => &f.with,
                    Field::Line => &f.line,
                };
                let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
                state.cursor.set_char_range(Some(CCursorRange::two(
                    CCursor::new(0),
                    CCursor::new(text.chars().count()),
                )));
                state.store(ctx, id);
            }
            ctx.request_repaint();
        }
        let on = self.find_field(ctx);
        self.editor.find_shown.near = on.is_some() || ctx.memory(|m| m.has_focus(id));
    }

    /// The `find` stills: the bar open on the sample script.
    pub(crate) fn still_find(&mut self, what: &str) {
        let Some(id) = self.editor.doc().map(|d| Id::new(("code", &d.key))) else {
            return;
        };
        if what.starts_with("find:line") {
            return self.open_go_to_line();
        }
        let ctx = self.egui_ctx.clone();
        if let Some(f) = self.editor.find_mut() {
            f.query.text = "fast".into();
        }
        self.open_find(&ctx, id, what.starts_with("find:replace"));
        self.find_typed(&ctx, id);
    }

    /// Marks on the minimap where the matches are.
    pub(super) fn find_marks(&self, ui: &Ui, t: &Theme, r: Rect, line_h: f32) {
        let p = ui.painter().with_clip_rect(r);
        let mut last = None;
        for h in self.editor.find().map_or(&[][..], |f| &f.hits) {
            // One mark per pixel is plenty.
            let y = (r.top() + 4.0 + h.from.0 as f32 * line_h).round();
            if last != Some(y) {
                let mark = Rect::from_min_size(pos2(r.right() - 5.0, y), vec2(4.0, 2.0));
                p.rect_filled(mark, 0.0, t.accent.gamma_multiply(0.8));
                last = Some(y);
            }
        }
    }

    /// "Ln 3, Col 5" in the status bar opens Go to line.
    pub(super) fn caret_button(&mut self, ui: &Ui, t: &Theme, text: &str, r: Rect) {
        let resp = ui
            .interact(r, Id::new("editor-caret"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .tip(self.keys.tip(
                if self.table_doc().is_some() {
                    tr("Go to cell")
                } else {
                    tr("Go to line")
                },
                Action::Editor(Ed::Line),
            ));
        let c = if resp.hovered() { t.text } else { code_colors(t).dim };
        ui.painter()
            .text(r.left_center(), Align2::LEFT_CENTER, text, theme::regular(11.5), c);
        if resp.clicked() && self.editor.doc().is_some() {
            self.open_go_to_line();
        }
    }
}

#[path = "find_row.rs"]
mod row;
#[cfg(test)]
mod tests;
