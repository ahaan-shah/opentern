//! A CSV file open in the Editor as a table: `grid.rs` shows it and takes the
//! keys, `csv.rs` finds its cells and writes what changes, and this holds
//! them together. The file's text (`Doc::text`) stays what everything works
//! from; the index only says where its rows are, and is made again whenever
//! the text changed in another way (typed as text, by the agent, on disk).
//!
//! What goes through a big file's every row runs on a thread of its own
//! (`Doc::job`). The table takes nothing in until it's done (keys wait), and
//! what comes back only counts for the text it was made from.

use super::csv::{Index, Op};
use super::filter::{Card, Rule};
use super::grid::{Ask, Cells, Chord, Grid, Sel, Whole};
use super::history::{Moved, Step, TableStep, What};
use super::text::Text;
use super::values::{Key, Stats, Style, from_clipboard, number, to_clipboard};
use super::{Doc, code_colors, filter};
use crate::app::App;
use crate::keys::Ed;
use crate::scripting::Lang;
use crate::theme::Theme;
use crate::widgets as w;
use crossbeam_channel::{Receiver, bounded};
use egui::{Id, Modifiers, Rect, Ui, pos2, vec2};
use rayon::prelude::*;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

/// From this many bytes on, what goes through every row has its own thread.
const BIG: usize = 1_000_000;
/// And what touches this many rows or cells.
const MANY: usize = 5_000;
/// The rows shown while a big file is read.
const FIRST: usize = 2_000;
/// The most a table can be shown as text: past it, a frame takes too long.
const MOST_TEXT: usize = 4_000_000;

/// What the first rows say of a column.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    style: Style,
    right: bool,
}

#[derive(Default)]
pub(crate) struct Table {
    pub grid: Grid,
    index: Arc<Index>,
    /// The text `index` is of.
    rev: u64,
    /// Only the first rows of it, while the rest is read.
    part: bool,
    /// The first row is the headings: as it looks, or as it was set.
    header: bool,
    header_set: Option<bool>,
    look: Vec<Look>,
    pub rules: BTreeMap<usize, Rule>,
    /// The rows shown, while some are filtered out.
    view: Option<Arc<Vec<u32>>>,
    /// Goes up when what's shown changes other than by the text.
    turn: u64,
    pub card: Option<Card>,
    values: Later<Vec<(String, usize)>>,
    job: Option<Job>,
    /// Filter again once the job is over.
    refilter: bool,
    stats: Later<Stats>,
    stats_of: Option<(u64, u64, Sel)>,
    pub hits: Later<Hits>,
    hits_of: Option<(u64, u64, super::find::Query)>,
    /// A place in the text to select once it's read.
    go: Option<usize>,
    measured: bool,
}

/// The cells Find found: rows of the file and columns, in order. None: the
/// expression doesn't read.
pub(crate) type Hits = Option<Vec<(u32, u32)>>;

/// Something worked out on a thread of its own.
pub(crate) struct Later<T> {
    rx: Option<Receiver<T>>,
    pub got: Option<T>,
}

impl<T> Default for Later<T> {
    fn default() -> Self {
        Later { rx: None, got: None }
    }
}

impl<T: Send + 'static> Later<T> {
    fn start(&mut self, ctx: &egui::Context, heavy: bool, work: impl FnOnce() -> T + Send + 'static) {
        self.rx = None;
        if heavy {
            self.got = None;
            self.rx = Some(on_thread(ctx, work));
        } else {
            self.got = Some(work());
        }
    }

    fn poll(&mut self) -> bool {
        let Some(got) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return false;
        };
        (self.rx, self.got) = (None, Some(got));
        true
    }
}

fn on_thread<T: Send + 'static>(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = bounded(1);
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(work());
        ctx.request_repaint();
    });
    rx
}

struct Job {
    rx: Receiver<Done>,
    /// The text it's made from.
    rev: u64,
    since: f64,
}

enum Done {
    Read(Index),
    Edited(Box<Edited>),
    Undone(Box<Undone>),
    Shown(Vec<u32>),
    Copied(Copied, bool),
}

struct Edited {
    text: Text,
    index: Index,
    step: TableStep,
}

struct Undone {
    text: Text,
    /// None: to be read again.
    index: Option<Index>,
    step: Step,
    redo: bool,
}

/// What was copied last, and its size: a clipboard can't tell a last row
/// that's empty from the line break after it.
#[derive(Clone)]
struct Copied {
    text: String,
    rows: usize,
    columns: usize,
}

fn copied_id() -> Id {
    Id::new("table-copied")
}

impl Default for Index {
    fn default() -> Index {
        Index::read("")
    }
}

/// A table as the grid sees it.
struct Shown<'a> {
    text: &'a str,
    index: &'a Index,
    view: Option<&'a [u32]>,
    header: bool,
    look: &'a [Look],
    rules: &'a BTreeMap<usize, Rule>,
}

impl Shown<'_> {
    /// The file's row on a line.
    fn row_of(&self, line: usize) -> usize {
        self.view
            .map_or(line, |v| v.get(line).map_or(usize::MAX, |r| *r as usize))
    }

    fn line_of(&self, row: usize) -> Option<usize> {
        match self.view {
            None => (row < self.index.len()).then_some(row),
            Some(v) => v.binary_search(&u32::try_from(row).ok()?).ok(),
        }
    }
}

impl Cells for Shown<'_> {
    fn lines(&self) -> usize {
        self.view.map_or(self.index.len(), <[u32]>::len)
    }

    fn columns(&self) -> usize {
        self.index.columns()
    }

    fn cell(&self, line: usize, column: usize) -> Cow<'_, str> {
        self.index.cell(self.text, self.row_of(line), column)
    }

    fn row(&self, line: usize) -> Vec<Cow<'_, str>> {
        self.index.cells(self.text, self.row_of(line))
    }

    fn number(&self, line: usize) -> usize {
        self.row_of(line).saturating_add(1)
    }

    fn header(&self) -> bool {
        self.header
    }

    fn grows(&self) -> bool {
        self.view.is_none()
    }

    fn right(&self, column: usize, cell: &str) -> bool {
        number(cell, self.look.get(column).is_some_and(|l| l.style.comma)).is_some()
    }

    fn right_heading(&self, column: usize) -> bool {
        self.look.get(column).is_some_and(|l| l.right)
    }

    fn filtered(&self, column: usize) -> bool {
        self.rules.get(&column).is_some_and(|r| !r.idle())
    }
}

/// The rows a table is judged by: fewer when they're wide.
fn sample(index: &Index) -> usize {
    index.len().min((6_000 / index.columns().max(1)).clamp(20, 300))
}

fn look(text: &str, index: &Index, header: bool) -> Vec<Look> {
    let rows: Vec<Vec<Cow<str>>> = (usize::from(header)..sample(index))
        .map(|i| index.cells(text, i))
        .collect();
    (0..index.columns())
        .map(|c| {
            let cells = || rows.iter().filter_map(|r| r.get(c)).filter(|s| !s.trim().is_empty());
            let style = Style::of(cells().map(AsRef::as_ref));
            let numbers = cells().filter(|s| number(s, style.comma).is_some()).count();
            Look {
                style,
                right: numbers > 0 && numbers * 2 >= cells().count(),
            }
        })
        .collect()
}

/// Whether the first row is the columns' headings: it is unless it looks
/// like the rows under it.
fn headed(text: &str, index: &Index) -> bool {
    if index.len() < 2 {
        // One row alone: headings, when they're all words.
        let row = index.cells(text, 0);
        let words = |s: &Cow<str>| !s.trim().is_empty() && matches!(Key::of(s, Style::default()), Key::Text(_));
        return row.len() > 1 && row.iter().all(words);
    }
    let kind = |s: &str| match Key::of(s, Style::default()) {
        Key::Number(..) => 0,
        Key::Date(_) => 1,
        Key::Text(_) => 2,
        Key::Blank => 3,
    };
    // (A year, or another plain whole number, can head a column.)
    let year = |s: &str| s.trim().len() == 4 && s.trim().bytes().all(|b| b.is_ascii_digit());
    let first = index.cells(text, 0);
    if first.iter().all(|s| s.trim().is_empty()) {
        return false;
    }
    if first.iter().all(|s| kind(s) >= 2 || year(s)) {
        // Words over numbers or dates, or only words: names each used once.
        return true;
    }
    // Numbers or dates of its own: a row like the others, unless what's
    // under them is of another kind.
    let rows: Vec<Vec<Cow<str>>> = (1..sample(index)).map(|i| index.cells(text, i)).collect();
    first.iter().enumerate().filter(|(_, s)| kind(s) < 2).all(|(c, s)| {
        let same = rows
            .iter()
            .filter_map(|r| r.get(c))
            .filter(|x| kind(x) == kind(s))
            .count();
        same * 2 < rows.len()
    })
}

impl Table {
    /// The cell being typed in has something new in it.
    pub fn pending(&self) -> bool {
        self.grid.pending()
    }

    pub fn typing(&self) -> bool {
        self.grid.edit.is_some()
    }

    /// The text goes with it: nothing is typed in what's gone.
    pub fn drop_edit(&mut self) {
        self.grid.edit = None;
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn filtered(&self) -> bool {
        self.view.is_some()
    }

    pub fn header(&self) -> bool {
        self.header
    }

    fn shown<'a>(&'a self, text: &'a str) -> Shown<'a> {
        Shown {
            text,
            index: &self.index,
            view: self.view.as_ref().map(|v| v.as_slice()),
            header: self.header && self.index.len() > 0,
            look: &self.look,
            rules: &self.rules,
        }
    }

    fn from(&self) -> usize {
        usize::from(self.header && self.index.len() > 0)
    }

    fn style(&self, column: usize) -> Style {
        self.look.get(column).map_or_else(Style::default, |l| l.style)
    }

    /// What's kept about rows and columns goes with them.
    fn follow(&mut self, moved: &[Moved], back: bool) {
        let shift = |rules: &mut BTreeMap<usize, Rule>, to: &dyn Fn(usize) -> Option<usize>| {
            *rules = std::mem::take(rules)
                .into_iter()
                .filter_map(|(c, r)| Some((to(c)?, r)))
                .collect();
        };
        let all: Vec<&Moved> = if back {
            moved.iter().rev().collect()
        } else {
            moved.iter().collect()
        };
        for m in all {
            match m {
                Moved::RowsIn { at, count } => match back {
                    false => self.rows_in(&(*at..at + count).collect::<Vec<_>>()),
                    true => self.rows_out(&(*at..at + count).collect::<Vec<_>>()),
                },
                Moved::RowsOut(rows) if back => self.rows_in(rows),
                Moved::RowsOut(rows) => self.rows_out(rows),
                Moved::ColumnsIn { .. } | Moved::ColumnsOut(_) => {
                    let columns: Vec<usize> = match m {
                        Moved::ColumnsIn { at, count } => (*at..at + count).collect(),
                        Moved::ColumnsOut(c) => c.clone(),
                        _ => Vec::new(),
                    };
                    let comes = matches!(m, Moved::ColumnsIn { .. }) != back;
                    if comes {
                        for c in &columns {
                            shift(&mut self.rules, &|k| Some(if k >= *c { k + 1 } else { k }));
                            if *c < self.grid.widths.len() {
                                self.grid.widths.insert(*c, 0.0);
                            }
                        }
                    } else {
                        for c in columns.iter().rev() {
                            let lost = self.rules.contains_key(c);
                            self.refilter |= lost;
                            shift(&mut self.rules, &|k| match k.cmp(c) {
                                std::cmp::Ordering::Less => Some(k),
                                std::cmp::Ordering::Equal => None,
                                std::cmp::Ordering::Greater => Some(k - 1),
                            });
                            if *c < self.grid.widths.len() {
                                self.grid.widths.remove(*c);
                            }
                        }
                    }
                }
            }
        }
    }

    /// New rows show, whatever the filter says of them.
    fn rows_in(&mut self, rows: &[usize]) {
        let Some(view) = &mut self.view else { return };
        let mut new = Vec::with_capacity(view.len() + rows.len());
        let mut k = 0;
        for v in view.iter() {
            let mut v = *v as usize + k;
            while let Some(r) = rows.get(k).filter(|r| **r <= v) {
                new.push(*r as u32);
                k += 1;
                v += 1;
            }
            new.push(v as u32);
        }
        new.extend(rows[k..].iter().map(|r| *r as u32));
        *view = Arc::new(new);
    }

    fn rows_out(&mut self, rows: &[usize]) {
        let Some(view) = &mut self.view else { return };
        let mut new = Vec::with_capacity(view.len());
        let mut k = 0;
        for v in view.iter().map(|v| *v as usize) {
            while rows.get(k).is_some_and(|r| *r < v) {
                k += 1;
            }
            if rows.get(k) != Some(&v) {
                new.push((v - k) as u32);
            }
        }
        *view = Arc::new(new);
    }
}

/// What can be done with the rows, columns and cells selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tool {
    RowsAbove,
    RowsBelow,
    DeleteRows,
    ColumnsLeft,
    ColumnsRight,
    DeleteColumns,
    SortUp,
    SortDown,
    ClearFilters,
    Header,
    Cut,
    Copy,
    Paste,
    Clear,
}

impl Doc {
    /// Shown as a table (it's one, and not looked at as text).
    pub(crate) fn as_table(&self) -> bool {
        self.lang == Lang::Csv && self.preview
    }

    pub(super) fn too_big_for_text(&self) -> bool {
        self.text.len() > MOST_TEXT
    }

    fn big(&self) -> bool {
        self.text.len() > BIG
    }

    pub(super) fn table_heading(&self, column: usize) -> String {
        let name = match self.table.header {
            true => self.table.index.cell(&self.text, 0, column).into_owned(),
            false => String::new(),
        };
        if name.trim().is_empty() {
            super::grid::letters(column)
        } else {
            name
        }
    }

    fn time(ctx: &egui::Context) -> f64 {
        ctx.input(|i| i.time)
    }

    /// Runs `work`, on a thread when it's `heavy`.
    fn job(&mut self, ctx: &egui::Context, heavy: bool, work: impl FnOnce() -> Done + Send + 'static) {
        if heavy {
            self.table.job = Some(Job {
                rx: on_thread(ctx, work),
                rev: self.text.rev(),
                since: Doc::time(ctx),
            });
        } else {
            self.done(ctx, work());
        }
    }

    /// Takes in what a job made, waiting for it (before the file is saved,
    /// closed or left) or not.
    pub(super) fn poll_table(&mut self, ctx: &egui::Context, wait: bool) {
        while let Some(job) = &self.table.job {
            let got = match wait {
                true => job.rx.recv().ok(),
                false => match job.rx.try_recv() {
                    Ok(d) => Some(d),
                    Err(crossbeam_channel::TryRecvError::Empty) => return,
                    Err(crossbeam_channel::TryRecvError::Disconnected) => None,
                },
            };
            let rev = job.rev;
            self.table.job = None;
            // Made from a text that isn't there any more: nothing of it is
            // wanted (an undo's step goes back where it was).
            match got {
                Some(d) if rev == self.text.rev() => self.done(ctx, d),
                Some(Done::Undone(u)) => {
                    let text = self.text.clone();
                    self.history.put(u.step, &text, !u.redo);
                }
                _ => {}
            }
        }
    }

    fn done(&mut self, ctx: &egui::Context, done: Done) {
        match done {
            Done::Read(index) => self.has_read(ctx, index),
            Done::Edited(e) => {
                if e.step.changes.is_empty() {
                    self.table.grid.select(e.step.after);
                    return;
                }
                self.text = e.text;
                self.table.index = Arc::new(e.index);
                self.has_edited(ctx, e.step);
            }
            Done::Undone(u) => {
                self.text = u.text;
                let known = u.index.is_some();
                if let Some(index) = u.index {
                    self.table.index = Arc::new(index);
                    self.table.rev = self.text.rev();
                }
                self.has_undone(ctx, u.step, u.redo, known);
            }
            Done::Shown(rows) => {
                let idle = self.table.rules.values().all(Rule::idle);
                self.table.view = (!idle).then(|| Arc::new(rows));
                self.table.turn += 1;
                self.clamp();
            }
            Done::Copied(c, cut) => {
                ctx.copy_text(c.text.clone());
                ctx.data_mut(|m| m.insert_temp(copied_id(), Arc::new(c)));
                if cut {
                    self.clear_cells(ctx);
                }
            }
        }
    }

    fn clamp(&mut self) {
        let cells = self.table.shown(&self.text);
        let (l, c) = (cells.lines(), cells.columns());
        self.table.grid.clamp(l, c);
    }

    /// Reads the text again when it isn't what the table is of.
    pub(super) fn read_table(&mut self, ctx: &egui::Context) {
        self.poll_table(ctx, false);
        if self.table.rev == self.text.rev() && !self.table.part || self.table.job.is_some() {
            if self.table.job.is_none() && std::mem::take(&mut self.table.refilter) {
                self.filter_again(ctx);
            }
            return;
        }
        let heavy = self.big();
        if heavy {
            self.table.index = Arc::new(Index::read_some(&self.text, FIRST));
            self.table.part = true;
            self.settle_look();
            self.table.view = None;
        }
        let text = self.text.clone();
        self.job(ctx, heavy, move || Done::Read(Index::read(&text)));
    }

    fn has_read(&mut self, ctx: &egui::Context, index: Index) {
        let was = self.table.index.columns();
        self.table.index = Arc::new(index);
        self.table.rev = self.text.rev();
        self.table.part = false;
        self.settle_look();
        let columns = self.table.index.columns();
        if columns != was {
            self.table.measured = false;
        }
        self.table.rules.retain(|c, _| *c < columns);
        self.table.view = None;
        self.table.turn += 1;
        self.clamp();
        if let Some(at) = self.table.go.take() {
            let row = self.table.index.row_at(at);
            let column = self.table.index.column_at(&self.text, row, at);
            self.table.grid.select(Sel::cell(row, column));
            self.clamp();
        }
        self.filter_again(ctx);
    }

    fn settle_look(&mut self) {
        let t = &mut self.table;
        t.header = t.header_set.unwrap_or_else(|| headed(&self.text, &t.index));
        t.look = look(&self.text, &t.index, t.header);
    }

    /// The rows the filters let through, again.
    fn filter_again(&mut self, ctx: &egui::Context) {
        if self.table.rules.values().all(Rule::idle) {
            self.table.rules.clear();
            if self.table.view.take().is_some() {
                self.table.turn += 1;
            }
            return;
        }
        if self.table.job.is_some() {
            self.table.refilter = true;
            return;
        }
        let (text, index) = (self.text.clone(), self.table.index.clone());
        let (rules, from) = (self.table.rules.clone(), self.table.from());
        let heavy = self.big();
        self.job(ctx, heavy, move || {
            Done::Shown(filter::rows(&text, &index, from, &rules))
        });
    }

    pub(super) fn set_rule(&mut self, ctx: &egui::Context, column: usize, rule: Rule) {
        self.commit_cell(ctx);
        // The same row stays selected if it can.
        self.table.rules.insert(column, rule);
        self.filter_again(ctx);
    }

    /// Writes the cell being typed in.
    pub(super) fn commit_cell(&mut self, ctx: &egui::Context) {
        if let Some((line, column, text)) = self.table.grid.commit() {
            self.write_cell(ctx, line, column, text);
        }
    }

    fn write_cell(&mut self, ctx: &egui::Context, line: usize, column: usize, text: String) {
        // (Nothing else could have changed the file: a cell being typed in
        // counts as a change that isn't saved.)
        self.poll_table(ctx, true);
        self.read_table(ctx);
        self.poll_table(ctx, true);
        let row = self.table.shown(&self.text).row_of(line);
        if row == usize::MAX {
            return;
        }
        // Undo selects this cell; the selection may have gone on already.
        let (sel, reveal) = (self.table.grid.sel, self.table.grid.reveal);
        let here = Sel::cell(line, column);
        self.table.grid.sel = here;
        self.edit_table(ctx, false, here, move |_, _| {
            (vec![Op::Set(vec![(row, column, text)])], Vec::new())
        });
        (self.table.grid.sel, self.table.grid.reveal) = (sel, reveal);
    }

    /// Makes an edit: what `ops` says, as one step of undo.
    fn edit_table(
        &mut self,
        ctx: &egui::Context,
        heavy: bool,
        after: Sel,
        ops: impl FnOnce(&str, &Index) -> (Vec<Op>, Vec<Moved>) + Send + 'static,
    ) {
        let before = self.table.grid.sel;
        if heavy {
            let (mut text, index) = (self.text.clone(), self.table.index.clone());
            return self.job(ctx, true, move || {
                let mut index = Arc::unwrap_or_clone(index);
                let (ops, moved) = ops(&text, &index);
                let changes = index.edit(&mut text, &ops);
                Done::Edited(Box::new(Edited {
                    text,
                    index,
                    step: TableStep {
                        changes,
                        moved,
                        before,
                        after,
                    },
                }))
            });
        }
        let (ops, moved) = ops(&self.text, &self.table.index);
        self.history.release();
        let index = Arc::make_mut(&mut self.table.index);
        let changes = index.edit(&mut self.text, &ops);
        self.table.rev = self.text.rev();
        if changes.is_empty() {
            self.table.grid.put(after);
            return;
        }
        self.has_edited(
            ctx,
            TableStep {
                changes,
                moved,
                before,
                after,
            },
        );
    }

    fn has_edited(&mut self, ctx: &egui::Context, step: TableStep) {
        self.table.rev = self.text.rev();
        self.table.follow(&step.moved, false);
        self.table.grid.put(step.after);
        self.changed = Doc::time(ctx);
        self.history.table(step, &self.text, self.changed);
        self.table.look = look(&self.text, &self.table.index, self.table.header);
        self.table.turn += 1;
    }

    /// Undo and redo while it's shown as a table.
    pub(super) fn undo_table(&mut self, ctx: &egui::Context, redo: bool) {
        self.commit_cell(ctx);
        self.poll_table(ctx, true);
        self.read_table(ctx);
        self.poll_table(ctx, true);
        let Some(step) = self.history.take(&self.text, redo) else {
            return;
        };
        let known = matches!(step.what, What::Table(_));
        let heavy = self.big()
            && match &step.what {
                What::Text { .. } => step.size() > BIG,
                What::Table(s) => step.size() > BIG || s.changes.iter().any(|c| c.many()),
            };
        if !heavy {
            // In place: a big file isn't copied for one cell.
            match &step.what {
                What::Text { .. } => step.apply(&mut self.text, redo),
                What::Table(s) => {
                    let index = Arc::make_mut(&mut self.table.index);
                    match redo {
                        true => s.changes.iter().for_each(|c| index.apply(&mut self.text, c, false)),
                        false => s
                            .changes
                            .iter()
                            .rev()
                            .for_each(|c| index.apply(&mut self.text, c, true)),
                    }
                    self.table.rev = self.text.rev();
                }
            }
            return self.has_undone(ctx, step, redo, known);
        }
        let (mut text, index) = (self.text.clone(), self.table.index.clone());
        self.job(ctx, true, move || {
            let index = match &step.what {
                What::Text { .. } => {
                    step.apply(&mut text, redo);
                    None
                }
                What::Table(s) => {
                    let mut index = Arc::unwrap_or_clone(index);
                    match redo {
                        true => s.changes.iter().for_each(|c| index.apply(&mut text, c, false)),
                        false => s.changes.iter().rev().for_each(|c| index.apply(&mut text, c, true)),
                    }
                    Some(index)
                }
            };
            Done::Undone(Box::new(Undone {
                text,
                index,
                step,
                redo,
            }))
        });
    }

    fn has_undone(&mut self, ctx: &egui::Context, step: Step, redo: bool, known: bool) {
        self.changed = Doc::time(ctx);
        match &step.what {
            What::Table(s) if known => {
                self.table.follow(&s.moved, !redo);
                self.table.grid.select(if redo { s.after } else { s.before });
                self.table.look = look(&self.text, &self.table.index, self.table.header);
                self.table.turn += 1;
            }
            What::Text { at, .. } => self.table.go = Some(*at),
            What::Table(_) => {}
        }
        self.history.put(step, &self.text, redo);
        self.read_table(ctx);
    }

    /// The selection's lines and columns, of what's there.
    fn area(&self) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let cells = self.table.shown(&self.text);
        let (l, c) = (cells.lines(), cells.columns());
        let (ls, cs) = self.table.grid.sel.area(l, c);
        (ls.start.min(l)..ls.end.min(l), cs.start.min(c)..cs.end.min(c))
    }

    fn rows_on(&self, lines: std::ops::Range<usize>) -> Vec<usize> {
        let cells = self.table.shown(&self.text);
        lines.map(|l| cells.row_of(l)).filter(|r| *r != usize::MAX).collect()
    }

    /// Empties the cells selected (of the rows that show).
    fn clear_cells(&mut self, ctx: &egui::Context) {
        let (lines, columns) = self.area();
        let sel = self.table.grid.sel;
        if lines.is_empty() || columns.is_empty() {
            return;
        }
        let rows = self.rows_on(lines);
        let heavy = self.big() && rows.len() > MANY;
        self.edit_table(ctx, heavy, sel, move |_, _| {
            let op = Op::Fill {
                rows,
                column: columns.start,
                width: columns.len(),
                block: vec![vec![String::new()]],
            };
            (vec![op], Vec::new())
        });
        self.table.grid.sel = sel;
    }

    /// The cells selected, for the clipboard.
    fn copy_cells(&mut self, ctx: &egui::Context, cut: bool) {
        let (lines, columns) = self.area();
        let size = (lines.len().max(1), columns.len().max(1));
        let rows = self.rows_on(lines);
        let heavy = self.big() && rows.len() * columns.len() > MANY;
        let (text, index) = (self.text.clone(), self.table.index.clone());
        self.job(ctx, heavy, move || {
            let line = |r: &usize| -> Vec<String> {
                let mut cells: Vec<String> = index
                    .cells(&text, *r)
                    .into_iter()
                    .skip(columns.start)
                    .take(columns.len())
                    .map(Cow::into_owned)
                    .collect();
                cells.resize(columns.len(), String::new());
                cells
            };
            let copied = Copied {
                text: to_clipboard(rows.iter().map(line)),
                rows: size.0,
                columns: size.1,
            };
            Done::Copied(copied, cut)
        });
    }

    /// Pastes cells: one fills the selection, a block goes from its corner
    /// on (as often as it fits, where the selection is so many times its
    /// size). With a filter on, only rows that show are written to; what's
    /// left over comes after the last row.
    fn paste_cells(&mut self, ctx: &egui::Context, pasted: String) {
        if pasted.is_empty() {
            return;
        }
        let mut block = from_clipboard(&pasted);
        if let Some(c) = ctx.data(|m| m.get_temp::<Arc<Copied>>(copied_id()))
            && c.text == pasted
            && c.rows > block.len()
        {
            block.resize(c.rows, vec![String::new(); c.columns]);
        }
        let (h, w) = (block.len(), block.iter().map(Vec::len).max().unwrap_or(1).max(1));
        for r in &mut block {
            r.resize(w, String::new());
        }
        let cells = self.table.shown(&self.text);
        let (n, columns) = (cells.lines(), cells.columns());
        let sel = self.table.grid.sel;
        let (ls, cs) = sel.area(n.max(1), columns.max(1));
        let fits = |have: usize, of: usize| have >= of && have.is_multiple_of(of);
        let many = (ls.len(), cs.len()) != (h, w) && fits(ls.len(), h) && fits(cs.len(), w);
        let (high, wide) = if many { (ls.len(), cs.len()) } else { (h, w) };
        let lines = ls.start..ls.start + high;
        let after = match sel.whole {
            Whole::No => Sel {
                at: (ls.start, cs.start),
                to: (ls.start + high - 1, cs.start + wide - 1),
                whole: Whole::No,
            },
            _ if many => sel,
            _ => Sel {
                at: (ls.start, cs.start),
                to: (ls.start + high - 1, cs.start + wide - 1),
                whole: Whole::No,
            },
        };
        let mut rows: Vec<usize> = Vec::with_capacity(high);
        let (mut ops, mut moved) = (Vec::new(), Vec::new());
        if self.table.view.is_some() {
            rows.extend(lines.clone().take_while(|l| *l < n).map(|l| cells.row_of(l)));
            let (at, count) = (self.table.index.len(), high - rows.len());
            if count > 0 {
                rows.extend(at..at + count);
                ops.push(Op::InsertRows { at, count });
                moved.push(Moved::RowsIn { at, count });
            }
        } else {
            rows.extend(lines);
        }
        let heavy = self.big() && high > MANY || high * wide > 20 * MANY;
        self.edit_table(ctx, heavy, after, move |_, _| {
            ops.push(Op::Fill {
                rows,
                column: cs.start,
                width: wide,
                block,
            });
            (ops, moved)
        });
    }

    /// Whether a tool has something to do now.
    pub(super) fn can(&self, tool: Tool) -> bool {
        let t = &self.table;
        let cells = t.shown(&self.text);
        let (n, columns) = (cells.lines(), cells.columns());
        let (lines, across) = self.area();
        let from = t.from();
        if t.part || t.busy() {
            // Known in a moment; it doesn't flicker meanwhile.
            return !matches!(tool, Tool::ClearFilters) || t.filtered();
        }
        match tool {
            Tool::RowsAbove => self.index_row().is_none_or(|r| r >= from) && n > 0,
            Tool::RowsBelow | Tool::Paste | Tool::Copy | Tool::Cut => true,
            Tool::DeleteRows => !self.doomed().is_empty(),
            Tool::ColumnsLeft | Tool::ColumnsRight => columns > 0,
            // Not every column while rows are hidden: they'd go with them.
            Tool::DeleteColumns => !across.is_empty() && (across.len() < columns || !t.filtered()),
            Tool::SortUp | Tool::SortDown => n > from + 1 && t.grid.sel.at.1 < columns,
            Tool::ClearFilters => t.rules.values().any(|r| !r.idle()),
            Tool::Header => t.index.len() > 0,
            Tool::Clear => !lines.is_empty() && !across.is_empty(),
        }
    }

    /// The file's row the selection starts on; None past the last.
    fn index_row(&self) -> Option<usize> {
        let cells = self.table.shown(&self.text);
        let (ls, _) = self.table.grid.sel.area(cells.lines(), cells.columns());
        (ls.start < cells.lines()).then(|| cells.row_of(ls.start))
    }

    /// The rows Delete takes: those selected that show, never a hidden one,
    /// nor the headings along with the rows under them.
    fn doomed(&self) -> Vec<usize> {
        let (lines, _) = self.area();
        let from = self.table.from();
        let start = if lines.end > from {
            lines.start.max(from)
        } else {
            lines.start
        };
        self.rows_on(start..lines.end)
    }

    pub(super) fn use_tool(&mut self, ctx: &egui::Context, tool: Tool) {
        self.commit_cell(ctx);
        self.poll_table(ctx, true);
        if !self.can(tool) {
            return;
        }
        let sel = self.table.grid.sel;
        let (big, from, len) = (self.big(), self.table.from(), self.table.index.len());
        let cells = self.table.shown(&self.text);
        let (n, columns) = (cells.lines(), cells.columns());
        let (ls, cs) = sel.area(n, columns);
        match tool {
            Tool::RowsAbove | Tool::RowsBelow => {
                // As many as are selected, as in a spreadsheet.
                let count = match sel.whole {
                    Whole::Columns | Whole::All => 1,
                    _ => ls.len().max(1),
                };
                let line = match tool {
                    Tool::RowsAbove => ls.start.max(from),
                    _ => ls.end.max(from),
                };
                let last = |l: usize| if l == 0 { 0 } else { cells.row_of(l - 1) + 1 };
                let at = match tool {
                    _ if line >= n && self.table.view.is_none() => line.min(n),
                    Tool::RowsAbove if line < n => cells.row_of(line),
                    _ => last(line.min(n)),
                };
                // Where they'll show.
                let line = line.min(n);
                let after = Sel {
                    at: (line, sel.at.1),
                    to: (line + count - 1, sel.at.1),
                    whole: if sel.whole == Whole::Rows {
                        Whole::Rows
                    } else {
                        Whole::No
                    },
                };
                let after = if after.whole == Whole::No {
                    Sel::cell(line, sel.at.1)
                } else {
                    after
                };
                self.edit_table(ctx, false, after, move |_, _| {
                    (vec![Op::InsertRows { at, count }], vec![Moved::RowsIn { at, count }])
                });
            }
            Tool::DeleteRows => {
                let rows = self.doomed();
                let line = if ls.end > from { ls.start.max(from) } else { ls.start };
                let left = n - rows.len();
                let line = line.min(left.saturating_sub(1).max(from.min(left)));
                let after = Sel::cell(line, sel.at.1);
                let heavy = big && rows.len() > MANY;
                self.edit_table(ctx, heavy, after, move |_, _| {
                    (vec![Op::DeleteRows(rows.clone())], vec![Moved::RowsOut(rows)])
                });
            }
            Tool::ColumnsLeft | Tool::ColumnsRight => {
                let count = if sel.whole == Whole::Columns {
                    cs.len().max(1)
                } else {
                    1
                };
                let at = match tool {
                    Tool::ColumnsLeft => cs.start,
                    _ => cs.end,
                }
                .min(columns);
                let after = match sel.whole {
                    Whole::Columns => Sel {
                        at: (sel.at.0, at),
                        to: (sel.to.0, at + count - 1),
                        whole: Whole::Columns,
                    },
                    _ => Sel::cell(sel.at.0, at),
                };
                self.edit_table(ctx, big, after, move |_, _| {
                    (
                        vec![Op::InsertColumns { at, count }],
                        vec![Moved::ColumnsIn { at, count }],
                    )
                });
            }
            Tool::DeleteColumns => {
                let gone: Vec<usize> = (cs.start..cs.end.min(columns)).collect();
                let left = columns - gone.len();
                let after = Sel::cell(sel.at.0, cs.start.min(left.saturating_sub(1)));
                self.edit_table(ctx, big, after, move |_, index| {
                    let op = match gone.len() == columns {
                        true => Op::DeleteRows((0..index.len()).collect()),
                        false => Op::DeleteColumns(gone.clone()),
                    };
                    (vec![op], vec![Moved::ColumnsOut(gone)])
                });
            }
            Tool::SortUp | Tool::SortDown => {
                let (column, down) = (sel.at.1, tool == Tool::SortDown);
                let view = self.table.view.clone();
                self.edit_table(ctx, big, sel, move |text, index| {
                    let rows: Vec<u32> = match view {
                        Some(v) => v[from.min(v.len())..].to_vec(),
                        None => (from as u32..len as u32).collect(),
                    };
                    (
                        vec![Op::Order(sorted(text, index, from, &rows, column, down))],
                        Vec::new(),
                    )
                });
                if !self.table.busy() {
                    self.table.grid.sel = sel;
                }
            }
            Tool::ClearFilters => {
                // What was selected stays so, where it now is.
                let row = self.index_row();
                self.table.rules.clear();
                self.table.card = None;
                self.filter_again(ctx);
                if let Some(row) = row {
                    self.table.grid.select(Sel::cell(row, sel.at.1));
                }
            }
            Tool::Header => {
                self.table.header_set = Some(!self.table.header);
                self.settle_look();
                self.table.turn += 1;
                self.filter_again(ctx);
            }
            Tool::Copy => self.copy_cells(ctx, false),
            Tool::Cut => self.copy_cells(ctx, true),
            Tool::Paste => ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste),
            Tool::Clear => self.clear_cells(ctx),
        }
    }

    /// Opens a column's filter under `at`.
    pub(super) fn open_filter(&mut self, ctx: &egui::Context, column: usize, at: Rect) {
        self.commit_cell(ctx);
        if self.table.part || column >= self.table.index.columns() {
            return;
        }
        self.table.card = Some(Card::new(column, at));
        let (text, index) = (self.text.clone(), self.table.index.clone());
        let (rules, from) = (self.table.rules.clone(), self.table.from());
        let heavy = self.big();
        self.table
            .values
            .start(ctx, heavy, move || filter::values(&text, &index, from, &rules, column));
        if !heavy {
            self.values_came();
        }
    }

    fn values_came(&mut self) {
        if let Some(c) = &mut self.table.card {
            c.values = self.table.values.got.take();
        }
    }

    /// What's selected added up, when it's several numbers; for the status
    /// bar.
    pub(super) fn table_stats(&mut self, ctx: &egui::Context) -> Option<Stats> {
        self.table.stats.poll();
        if self.table.grid.sel.single() || self.table.part {
            return None;
        }
        let key = (self.text.rev(), self.table.turn, self.table.grid.sel);
        if self.table.stats_of != Some(key) {
            self.table.stats_of = Some(key);
            let (lines, columns) = self.area();
            // (A column's heading isn't one of its numbers.)
            let start = lines.start.max(self.table.from()).min(lines.end);
            let lines = start..lines.end;
            let heavy = lines.len() * columns.len() > MANY;
            let (text, index, view) = (self.text.clone(), self.table.index.clone(), self.table.view.clone());
            let styles: Vec<Style> = (0..columns.end).map(|c| self.table.style(c)).collect();
            self.table.stats.start(ctx, heavy, move || {
                let add = |mut s: Stats, l: usize| {
                    let row = view.as_ref().map_or(l, |v| v[l] as usize);
                    for (c, cell) in index
                        .cells(&text, row)
                        .iter()
                        .enumerate()
                        .take(columns.end)
                        .skip(columns.start)
                    {
                        s.add(cell, styles[c]);
                    }
                    s
                };
                lines
                    .into_par_iter()
                    .fold(Stats::default, add)
                    .reduce(Stats::default, Stats::with)
            });
        }
        self.table.stats.got.as_ref().copied().filter(|s| s.count > 1)
    }

    /// "3 of 12 rows", while some are filtered out.
    pub(super) fn rows_shown(&self) -> Option<(usize, usize)> {
        let v = self.table.view.as_ref()?;
        let from = self.table.from();
        Some((
            v.len().saturating_sub(from),
            self.table.index.len().saturating_sub(from),
        ))
    }

    /// Where the selection is: "B3", as in a spreadsheet.
    pub(super) fn table_place(&self) -> String {
        let cells = self.table.shown(&self.text);
        let (l, c) = self.table.grid.sel.at;
        let row = if l < cells.lines() { cells.number(l) } else { l + 1 };
        format!("{}{row}", super::grid::letters(c))
    }

    /// Goes to "B12" or "12"; false when it doesn't read.
    pub(super) fn go_to_cell(&mut self, ctx: &egui::Context, place: &str) -> bool {
        self.commit_cell(ctx);
        let Some((row, column)) = super::grid::place(place) else {
            return false;
        };
        let cells = self.table.shown(&self.text);
        let row = row.min(self.table.index.len().max(1)) - 1;
        // A hidden one: the next that shows.
        let line = match &self.table.view {
            Some(v) => v
                .partition_point(|r| (*r as usize) < row)
                .min(v.len().saturating_sub(1)),
            None => row,
        };
        let column = column
            .unwrap_or(self.table.grid.sel.at.1)
            .min(cells.columns().max(1) - 1);
        self.table.grid.select(Sel::cell(line, column));
        true
    }

    pub(super) fn table_rows(&self) -> usize {
        self.table.index.len()
    }

    /// Looks for cells again when what's looked for or the table changed;
    /// whether it did.
    pub(super) fn find_cells(&mut self, ctx: &egui::Context, query: &super::find::Query) -> bool {
        // (It may have changed while another file was in front.)
        self.read_table(ctx);
        let rev = self.text.rev();
        if self.table.hits_of.as_ref().is_some_and(|(r, ..)| *r != rev) {
            (self.table.hits, self.table.hits_of) = Default::default();
        }
        let came = self.table.hits.poll();
        let key = (rev, self.table.turn);
        if self.table.part
            || self.table.rev != rev
            || self
                .table
                .hits_of
                .as_ref()
                .is_some_and(|(r, v, q)| (*r, *v) == key && q == query)
        {
            return came;
        }
        self.table.hits_of = Some((key.0, key.1, query.clone()));
        let (text, index, view) = (self.text.clone(), self.table.index.clone(), self.table.view.clone());
        let query = query.clone();
        let heavy = self.big();
        self.table.hits.start(ctx, heavy, move || {
            let find = query.matcher()?;
            let n = view.as_ref().map_or(index.len(), |v| v.len());
            let row = |l: usize| view.as_ref().map_or(l, |v| v[l] as usize);
            let hits = (0..n).into_par_iter().flat_map_iter(|l| {
                let r = row(l);
                let cells = index.cells(&text, r);
                let has: Vec<(u32, u32)> = cells
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| find(s))
                    .map(|(c, _)| (r as u32, c as u32))
                    .collect();
                has
            });
            Some(hits.collect())
        });
        true
    }

    pub(super) fn cell_hits(&self) -> &[(u32, u32)] {
        self.table.hits.got.as_ref().and_then(|h| h.as_deref()).unwrap_or(&[])
    }

    /// The found cell that's selected.
    pub(super) fn cell_hit(&self) -> Option<usize> {
        let (l, c) = self.table.grid.sel.at;
        let row = self.table.shown(&self.text).row_of(l);
        self.cell_hits()
            .binary_search(&(u32::try_from(row).ok()?, c as u32))
            .ok()
    }

    /// Selects the found cell after the selected one (`back`: before), round
    /// the end; `here`: that one, if it's found.
    pub(super) fn step_hit(&mut self, back: bool, here: bool) {
        let (l, c) = self.table.grid.sel.at;
        let row = self.table.shown(&self.text).row_of(l).min(u32::MAX as usize);
        let at = (row as u32, c as u32);
        let hits = self.cell_hits();
        let to = match (back, here) {
            (true, _) => hits[..hits.partition_point(|h| *h < at)].last().or(hits.last()),
            (_, true) => hits.get(hits.partition_point(|h| *h < at)).or(hits.first()),
            _ => hits.get(hits.partition_point(|h| *h <= at)).or(hits.first()),
        };
        if let Some((r, c)) = to.copied()
            && let Some(l) = self.table.shown(&self.text).line_of(r as usize)
        {
            self.table.grid.select(Sel::cell(l, c as usize));
        }
    }

    /// Replaces what's found: in the selected cell, or in all of them.
    pub(super) fn replace_cells(&mut self, ctx: &egui::Context, query: &super::find::Query, with: &str, all: bool) {
        self.commit_cell(ctx);
        self.poll_table(ctx, true);
        let hits: Vec<(u32, u32)> = match all {
            true => self.cell_hits().to_vec(),
            false => self.cell_hit().map(|k| self.cell_hits()[k]).into_iter().collect(),
        };
        if hits.is_empty() {
            return;
        }
        let (query, with, sel) = (query.clone(), with.to_string(), self.table.grid.sel);
        let heavy = self.big() && hits.len() > MANY;
        self.edit_table(ctx, heavy, sel, move |text, index| {
            let new = |h: &(u32, u32)| {
                let (r, c) = (h.0 as usize, h.1 as usize);
                (r, c, query.replaced(&index.cell(text, r, c), &with))
            };
            (vec![Op::Set(hits.par_iter().map(new).collect())], Vec::new())
        });
    }
}

/// Every row's place, these `rows` in order by a column and the others where
/// they are.
fn sorted(text: &str, index: &Index, from: usize, rows: &[u32], column: usize, down: bool) -> Vec<u32> {
    let style = filter::style_of(text, index, from, column);
    let mut keys: Vec<(Key, u32)> = rows
        .par_iter()
        .map(|r| (Key::of(&index.cell(text, *r as usize, column), style), *r))
        .collect();
    keys.par_sort_by(|a, b| a.0.order(&b.0, down));
    let mut out: Vec<u32> = (0..index.len() as u32).collect();
    for (to, (_, r)) in rows.iter().zip(&keys) {
        out[*to as usize] = *r;
    }
    out
}

impl App {
    /// The open file, when it's shown as a table (the agent's typing shows
    /// as text).
    pub(super) fn table_doc(&self) -> Option<&Doc> {
        self.editor
            .doc()
            .filter(|d| d.as_table() && self.typing_view(&d.key).is_none())
    }

    pub(super) fn table_doc_mut(&mut self) -> Option<&mut Doc> {
        self.table_doc()?;
        self.editor.docs.get_mut(self.editor.active)
    }

    /// The table's keys, before anything else hears them; the Editor's own
    /// (Save, Undo) are put back for it, in their turn.
    pub(super) fn table_keys(&mut self, ctx: &egui::Context) {
        let quiet = self.modal.is_some() || self.editor_asks() || self.asks_to_leave();
        let keys = &self.keys;
        let editors = Ed::ALL.map(|e| (e, keys.editor(e)));
        let second = keys.second_redo();
        let Some(k) = self.table_doc().is_some().then_some(self.editor.active) else {
            return;
        };
        let d = &mut self.editor.docs[k];
        d.read_table(ctx);
        if d.table.values.poll() {
            d.values_came();
        }
        let id = Id::new(("code", &d.key));
        if quiet || egui::Popup::is_any_open(ctx) || !ctx.memory(|m| m.has_focus(id)) {
            // Somebody else has the keyboard: what waited was for here.
            if !ctx.memory(|m| m.has_focus(id)) {
                d.table.grid.forget_keys();
            }
            return;
        }
        d.table.grid.hear(ctx);
        let chord = |key: egui::Key, m: Modifiers| -> Chord {
            let same = |c: &Option<crate::keys::Chord>| c.is_some_and(|c| c.is(key, m) && c.then.is_none());
            if same(&second) {
                return Chord::Field;
            }
            match editors.iter().find(|(e, c)| !not_here(*e) && same(c)) {
                Some((Ed::Undo | Ed::Redo, _)) => Chord::Field,
                Some(_) => Chord::Ends,
                None => Chord::Other,
            }
        };
        while !d.table.busy() && !d.table.part {
            let shown = Shown {
                text: &d.text,
                index: &d.table.index,
                view: d.table.view.as_ref().map(|v| v.as_slice()),
                header: d.table.header && d.table.index.len() > 0,
                look: &d.table.look,
                rules: &d.table.rules,
            };
            let Some(ask) = d.table.grid.next(ctx, id, &shown, &chord) else {
                break;
            };
            d.answer(ctx, ask);
        }
        if d.table.grid.waiting() {
            ctx.request_repaint();
        }
    }

    /// The table, in `rect`.
    pub(super) fn table_view(&mut self, ui: &mut Ui, t: &Theme, rect: Rect) {
        let a = self.editor.active;
        let ctx = ui.ctx().clone();
        let id = Id::new(("code", &self.editor.docs[a].key));
        self.find_keys(ui, id);
        self.find_refresh();
        let c = code_colors(t);
        ui.painter().rect_filled(rect, egui::CornerRadius::ZERO, c.bg);
        let free = self.typing_view(&self.editor.docs[a].key).is_none();
        let d = &mut self.editor.docs[a];
        d.read_table(&ctx);
        let mut used = None;
        let mut grid = std::mem::take(&mut d.table.grid);
        d.table.grid.sel = grid.sel;
        let shown = d.table.shown(&d.text);
        if !d.table.measured || grid.widths.is_empty() {
            grid.fit_all(ui, &shown);
        }
        // New columns are as wide as what came with them.
        let made = grid.widths.len().min(shown.columns())..shown.columns();
        let blank: Vec<usize> = (0..grid.widths.len()).filter(|c| grid.widths[*c] <= 0.0).collect();
        for c in made.chain(blank) {
            grid.fit_new(ui, &shown, c);
        }
        let can = |tool| d.can(tool);
        let asks = grid.show(ui, t, &c, rect, id, &shown, free && !d.table.busy(), &mut |ui, over| {
            super::table_bar::menu(ui, t, over, &can, &mut used);
        });
        d.table.grid = grid;
        d.table.measured = !d.table.part;
        for ask in asks {
            d.answer(&ctx, ask);
        }
        // Clicked away from: what was typed is kept.
        if d.table.typing() && !ctx.memory(|m| m.has_focus(id)) && !egui::Popup::is_any_open(&ctx) {
            d.commit_cell(&ctx);
        }
        if let Some(tool) = used {
            d.use_tool(&ctx, tool);
            ctx.memory_mut(|m| m.request_focus(id));
        }
        if let Some(job) = &d.table.job {
            let wait = 0.15 - (Doc::time(&ctx) - job.since) as f32;
            if wait > 0.0 {
                ctx.request_repaint_after_secs(wait);
            } else {
                let at = rect.right_bottom() - vec2(22.0, 22.0);
                ui.painter().circle_filled(at, 13.0, t.popup());
                ui.painter().circle_stroke(at, 13.0, egui::Stroke::new(1.0, t.edge()));
                w::paint_spinner(ui, Rect::from_center_size(pos2(at.x, at.y), vec2(14.0, 14.0)), t.text2);
            }
        }
        self.filter_card(ui, t, id);
        self.find_bar(ui, t, rect, id);
    }

    /// Cells being typed in in files that aren't in front any more.
    pub(super) fn commit_left(&mut self, ctx: &egui::Context) {
        let (k, table) = (self.editor.active, self.table_doc().is_some());
        for (i, d) in self.editor.docs.iter_mut().enumerate() {
            if d.table.typing() && !(i == k && table) {
                d.commit_cell(ctx);
            }
        }
    }
}

/// Keys that mean something in code or a note, nothing in a table.
fn not_here(e: Ed) -> bool {
    matches!(
        e,
        Ed::Comment | Ed::AddComment | Ed::Uncomment | Ed::Suggest | Ed::Bold | Ed::Italic | Ed::Hidden
    )
}

impl Doc {
    fn answer(&mut self, ctx: &egui::Context, ask: Ask) {
        match ask {
            Ask::Write(l, c, s) => self.write_cell(ctx, l, c, s),
            Ask::Clear => self.clear_cells(ctx),
            Ask::Copy => self.copy_cells(ctx, false),
            Ask::Cut => self.copy_cells(ctx, true),
            Ask::Paste(s) => self.paste_cells(ctx, s),
            Ask::Filter(column, at) => self.open_filter(ctx, column, at),
        }
    }
}

/// Made-up companies, for the stills.
fn made_up() -> String {
    const ROWS: [&str; 8] = [
        "ALDR,Alder Freight,Industrials,84.20,-1.35%,\"12,480,000,000\",2026-03-14,",
        "BRKN,Brackenridge Foods,Consumer staples,41.07,0.62%,\"6,120,500,000\",2026-01-09,Reports in February",
        "CORV,Corvid Systems,Technology,312.55,2.48%,\"98,300,000,000\",2025-11-21,\"Watch the gap at 298, then the 50-day average\"",
        "DUNE,Dunemark Solar,Energy,17.90,-4.10%,\"2,045,000,000\",2026-06-02,",
        "ELMW,Elmwood Health,Health care,129.00,0.05%,\"31,700,000,000\",2026-02-27,",
        "FJRD,Fjord Marine,Industrials,63.48,1.17%,\"8,900,250,000\",2025-12-18,Dividend raised",
        "GLNT,Glint Optics,Technology,205.11,-0.44%,\"44,210,000,000\",2026-04-30,",
        "HALC,Halcyon Media,Communication,9.36,7.21%,\"870,000,000\",2026-08-11,Thin volume",
    ];
    let mut s = String::from("Ticker,Company,Sector,Price,Change,Market cap,Added,Notes\n");
    for i in 0..40 {
        s += ROWS[i % ROWS.len()];
        s.push('\n');
    }
    s
}

#[cfg(test)]
impl super::Editor {
    /// Where the cells of the table in front are, row numbers and headings too.
    pub(crate) fn table_area(&self) -> Option<Rect> {
        let b = self.doc()?.table.grid.body?;
        Some(Rect::from_min_max(b.min - vec2(60.0, super::grid::HEAD_H), b.max))
    }
}

impl App {
    /// `OPENTERN_STILL=table`: a sample CSV; `:folded` without its tools,
    /// `:select` with cells selected, `:edit` one being typed in, `:filter`
    /// a column's filter open, `:find` and `:replace` with Find. True: again next frame, once it's on screen.
    pub(crate) fn still_table(&mut self, what: &str) -> bool {
        const FILE: &str = "holdings.csv";
        let ctx = self.egui_ctx.clone();
        if self.table_doc().is_none_or(|d| d.key != FILE) {
            let dir = self.scripts_dir();
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join(FILE), made_up());
            self.open_in_editor(FILE);
            self.layout.tab = Some(crate::shell::Tab::Editor);
            self.layout.panel_h = self.layout.panel_h.max(430.0);
            self.editor.table_bar = Some(what != "table:folded");
            return self.table_doc().is_some();
        }
        let Some(d) = self.table_doc_mut() else { return false };
        if d.table.grid.body.is_none() {
            return true;
        }
        let id = Id::new(("code", &d.key));
        d.table.grid.select(match what {
            "table:select" => Sel {
                to: (9, 5),
                ..Sel::cell(2, 3)
            },
            "table:edit" => Sel::cell(3, 7),
            "table:filter" => Sel::cell(1, 2),
            _ => Sel::cell(1, 0),
        });
        if what == "table:edit" {
            let mut grid = std::mem::take(&mut d.table.grid);
            grid.open(&ctx, id, &d.table.shown(&d.text), false);
            d.table.grid = grid;
        }
        ctx.memory_mut(|m| m.request_focus(id));
        if what == "table:filter" {
            self.filter_here(&ctx);
        }
        if what == "table:find" || what == "table:replace" {
            if let Some(d) = self.table_doc_mut() {
                d.find.query.text = "Technology".into();
            }
            self.open_find(&ctx, id, what == "table:replace");
        }
        false
    }
}

#[cfg(test)]
mod tests;
