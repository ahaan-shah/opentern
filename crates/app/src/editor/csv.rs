//! Reads CSV as Excel and Python do, and writes changes to it. The text is
//! gone through once to find where each row starts; a row's cells are read
//! when they're asked for, so a file of a million rows costs little more
//! than its own size.
//!
//! An edit changes the text only where a cell did: what nobody touched stays
//! as it was, byte for byte, quotes and line breaks included. And what's
//! saved reads back as the same table (`settle`, `empty`): tested with
//! random tables and edits at the end of this file.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// What may stand between two cells, the likeliest first.
const BETWEEN: [u8; 4] = *b",;\t|";
/// The rows looked at to tell which one it is, and no further than this.
const SAMPLE: usize = 100;
const WINDOW: usize = 256 * 1024;
/// From this many rows touched on, the whole file is read again.
const MANY: usize = 5_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    at: usize,
    /// Its text's length, its line break left out.
    len: u32,
    cells: u32,
}

impl Row {
    fn end(&self) -> usize {
        self.at + self.len as usize
    }
}

/// Where a CSV text's rows are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Index {
    pub between: u8,
    /// The file names it itself, in a line of its own (`sep=;`).
    said: bool,
    rows: Vec<Row>,
    /// How many rows have how many cells.
    counts: BTreeMap<u32, usize>,
    /// The quote nobody closed.
    lone: Option<usize>,
}

/// What an edit asks for. Rows and columns are the file's, in order.
#[derive(Clone, Debug)]
pub(crate) enum Op {
    /// Cells here and there, by row.
    Set(Vec<(usize, usize, String)>),
    /// `block` over these rows from a column on, repeated as often as it
    /// takes. Rows past the end are made.
    Fill {
        rows: Vec<usize>,
        column: usize,
        width: usize,
        block: Vec<Vec<String>>,
    },
    InsertRows {
        at: usize,
        count: usize,
    },
    DeleteRows(Vec<usize>),
    InsertColumns {
        at: usize,
        count: usize,
    },
    DeleteColumns(Vec<usize>),
    /// Which row goes to each place.
    Order(Vec<u32>),
}

/// A change made to the text, both ways.
#[derive(Clone, Debug)]
pub(crate) enum Change {
    /// At each spot (in the text before it), some of `old` became some of
    /// `new`.
    Patch { spots: Vec<Spot>, old: String, new: String },
    /// The rows moved: which one went to each place. (Line breaks stay.)
    Order { from: Vec<u32>, between: u8, said: bool },
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Spot {
    at: usize,
    old: u32,
    new: u32,
}

impl Change {
    /// The bytes it keeps.
    pub fn size(&self) -> usize {
        match self {
            Change::Patch { spots, old, new } => spots.len() * size_of::<Spot>() + old.len() + new.len(),
            Change::Order { from, .. } => from.len() * 4,
        }
    }

    /// Whether it's in so many places that it takes a while.
    pub fn many(&self) -> bool {
        match self {
            Change::Patch { spots, .. } => spots.len() > MANY,
            Change::Order { .. } => true,
        }
    }

    /// Each spot in the text as it is before (`back`: after) the change:
    /// where, what's there and what comes instead.
    fn spots(&self, back: bool) -> impl Iterator<Item = (usize, &str, &str)> {
        let (spots, old, new) = match self {
            Change::Patch { spots, old, new } => (spots.as_slice(), old.as_str(), new.as_str()),
            Change::Order { .. } => (&[][..], "", ""),
        };
        let (mut a, mut b) = (0, 0);
        spots.iter().map(move |s| {
            let was = &old[a..a + s.old as usize];
            let is = &new[b..b + s.new as usize];
            let at = if back { s.at + b - a } else { s.at };
            a += was.len();
            b += is.len();
            if back { (at, is, was) } else { (at, was, is) }
        })
    }

    /// Changes `text`, and nothing else (`Index::apply` keeps an index too).
    pub fn apply(&self, text: &mut String, back: bool) {
        match self {
            Change::Patch { spots, .. } if spots.len() <= 4 => {
                // From the last, so the others stay where they are.
                let all: Vec<_> = self.spots(back).collect();
                for (at, was, is) in all.into_iter().rev() {
                    text.replace_range(at..at + was.len(), is);
                }
            }
            Change::Patch { old, new, .. } => {
                let mut out = String::with_capacity(text.len() + old.len().max(new.len()));
                let mut done = 0;
                for (at, was, is) in self.spots(back) {
                    out.push_str(&text[done..at]);
                    out.push_str(is);
                    done = at + was.len();
                }
                out.push_str(&text[done..]);
                *text = out;
            }
            Change::Order { between, said, .. } => {
                let mut index = Index::parse(text, *between, *said);
                index.apply(text, self, back);
            }
        }
    }
}

/// The cell that starts at `at`: its end, and whether it's in quotes. `lone`
/// is the first quote found to have no other end than the file's: it's part
/// of its cell, or it would swallow the rest.
fn one(b: &[u8], between: u8, at: usize, lone: &mut Option<usize>) -> (usize, bool) {
    let mut i = at;
    let mut quoted = false;
    if b.get(i) == Some(&b'"') && lone.is_none_or(|l| l != i) {
        let mut k = i + 1;
        loop {
            match b.get(k) {
                None => {
                    *lone = Some(i);
                    break;
                }
                Some(b'"') if b.get(k + 1) == Some(&b'"') => k += 2,
                Some(b'"') => {
                    quoted = true;
                    i = k + 1;
                    break;
                }
                Some(_) => k += 1,
            }
        }
    }
    while let Some(c) = b.get(i)
        && *c != between
        && !matches!(c, b'\n' | b'\r')
    {
        i += 1;
    }
    (i, quoted)
}

/// Goes through the row that starts at `at`: where it ends, where the next
/// one starts, and each cell's range (`cell`: its start, its end, whether
/// it's in quotes).
fn row(
    b: &[u8],
    between: u8,
    at: usize,
    lone: &mut Option<usize>,
    mut cell: impl FnMut(usize, usize, bool),
) -> (usize, usize) {
    let mut i = at;
    loop {
        let (end, quoted) = one(b, between, i, lone);
        cell(i, end, quoted);
        match b.get(end) {
            Some(b'\r') if b.get(end + 1) == Some(&b'\n') => return (end, end + 2),
            Some(b'\r' | b'\n') => return (end, end + 1),
            None => return (end, end),
            Some(_) => i = end + 1,
        }
    }
}

/// How well `between` splits the first rows: how many have the same number
/// of cells, more than one, in thousandths of those looked at. First of the
/// rows whose quotes are all where they belong (`a;"1,5"` isn't two cells
/// with a comma between them), then of all of them.
fn fit(b: &[u8], between: u8, cut: bool) -> (usize, usize) {
    let mut seen: Vec<(usize, bool)> = Vec::new();
    let (mut at, mut lone) = (0, None);
    while at < b.len() && seen.len() < SAMPLE {
        let (mut n, mut clean) = (0, true);
        let (end, next) = row(b, between, at, &mut lone, |a, z, quoted| {
            n += 1;
            clean &= well_quoted(&b[a..z], quoted);
        });
        // (A row the window cuts in two says nothing.)
        if cut && end >= b.len() && !seen.is_empty() {
            break;
        }
        if end > at {
            seen.push((n, clean));
        }
        at = next;
    }
    let most = |clean: bool| {
        let counted = |s: &&(usize, bool)| s.0 > 1 && (s.1 || !clean);
        let same = |n: usize| seen.iter().filter(counted).filter(|s| s.0 == n).count();
        let best = seen.iter().filter(counted).map(|s| same(s.0)).max().unwrap_or(0);
        best * 1000 / seen.len().max(1)
    };
    (most(true), most(false))
}

/// Whether a cell's quotes are only round it, or it has none.
fn well_quoted(cell: &[u8], quoted: bool) -> bool {
    match quoted {
        false => !cell.contains(&b'"'),
        true => {
            // The closing one is the last: an even number inside.
            let inside = cell.len() >= 2 && cell.ends_with(b"\"");
            inside && {
                let (mut k, inner) = (0, &cell[1..cell.len() - 1]);
                while k < inner.len() {
                    if inner[k] == b'"' {
                        if inner.get(k + 1) != Some(&b'"') {
                            return false;
                        }
                        k += 1;
                    }
                    k += 1;
                }
                true
            }
        }
    }
}

/// What stands between this text's cells, by its first rows.
fn guess(text: &str) -> u8 {
    let b = &text.as_bytes()[..text.len().min(WINDOW)];
    // (The first of the best: a comma unless another fits better.)
    let all = BETWEEN.map(|c| (fit(b, c, b.len() < text.len()), c));
    let best = all.iter().map(|x| x.0).max().unwrap_or_default();
    all.iter().find(|x| x.0 == best).map_or(b',', |x| x.1)
}

/// The separator a file names in its first line, for Excel.
fn said(text: &str) -> Option<u8> {
    match text.as_bytes() {
        [b's', b'e', b'p', b'=', c, rest @ ..] if matches!(rest.first(), None | Some(b'\r' | b'\n')) => {
            Some(*c).filter(|c| c.is_ascii() && !matches!(c, b'"' | b'\r' | b'\n'))
        }
        _ => None,
    }
}

/// `value` as it's written in a file: in quotes only when it has to be.
fn quote(value: &str, between: u8) -> Cow<'_, str> {
    match value.bytes().any(|b| b == between || matches!(b, b'"' | b'\n' | b'\r')) {
        true => Cow::Owned(format!("\"{}\"", value.replace('"', "\"\""))),
        false => Cow::Borrowed(value),
    }
}

/// What a cell says, without its quotes.
fn unquote(s: &str, quoted: bool) -> Cow<'_, str> {
    if !quoted {
        return Cow::Borrowed(s);
    }
    // `"a ""b"""`, and what may follow its last quote.
    let mut rest = &s[1..];
    if let Some(k) = rest.find('"')
        && k + 1 == rest.len()
    {
        return Cow::Borrowed(&rest[..k]);
    }
    let mut inside = String::with_capacity(s.len());
    while let Some(k) = rest.find('"') {
        inside.push_str(&rest[..k]);
        let more = rest[k + 1..].strip_prefix('"');
        rest = more.unwrap_or(&rest[k + 1..]);
        if more.is_none() {
            break;
        }
        inside.push('"');
    }
    inside.push_str(rest);
    Cow::Owned(inside)
}

/// A row being changed: its cells as they're written.
struct Pieces<'a> {
    cells: Vec<Cow<'a, str>>,
    /// Which are in quotes, of those it had.
    quoted: Vec<bool>,
    between: u8,
}

impl Pieces<'_> {
    fn set(&mut self, column: usize, value: &str) {
        match self.cells.get(column) {
            Some(c) if unquote(c, self.quoted[column]) == value => return,
            None if value.is_empty() => return,
            Some(_) => {}
            None => {
                self.cells.resize(column + 1, Cow::Borrowed(""));
                self.quoted.resize(column + 1, false);
            }
        }
        let new = quote(value, self.between).into_owned();
        self.quoted[column] = new.starts_with('"');
        self.cells[column] = Cow::Owned(new);
    }

    /// Puts a cell in quotes that has none (or not where they belong).
    fn force_quotes(&mut self, column: usize) {
        let value = unquote(&self.cells[column], self.quoted[column]).replace('"', "\"\"");
        self.cells[column] = Cow::Owned(format!("\"{value}\""));
        self.quoted[column] = true;
    }
}

/// Collects a patch, spot by spot.
#[derive(Default)]
struct Plan {
    spots: Vec<Spot>,
    old: String,
    new: String,
}

impl Plan {
    fn add(&mut self, at: usize, old: &str, new: &str) {
        if old == new {
            return;
        }
        let n = |s: &str| u32::try_from(s.len()).unwrap_or(u32::MAX);
        self.spots.push(Spot {
            at,
            old: n(old),
            new: n(new),
        });
        self.old.push_str(old);
        self.new.push_str(new);
    }

    /// Only what differs between the two.
    fn add_trimmed(&mut self, at: usize, old: &str, new: &str) {
        if old == new {
            return;
        }
        let (a, b) = (old.as_bytes(), new.as_bytes());
        let most = a.len().min(b.len());
        let mut head = 0;
        while head < most && a[head] == b[head] {
            head += 1;
        }
        while !old.is_char_boundary(head) || !new.is_char_boundary(head) {
            head -= 1;
        }
        let mut tail = 0;
        while tail < most - head && a[a.len() - 1 - tail] == b[b.len() - 1 - tail] {
            tail += 1;
        }
        while !old.is_char_boundary(old.len() - tail) || !new.is_char_boundary(new.len() - tail) {
            tail -= 1;
        }
        self.add(at + head, &old[head..old.len() - tail], &new[head..new.len() - tail]);
    }

    fn done(self) -> Option<Change> {
        (!self.spots.is_empty()).then_some(Change::Patch {
            spots: self.spots,
            old: self.old,
            new: self.new,
        })
    }
}

impl Index {
    pub fn read(text: &str) -> Index {
        match said(text) {
            Some(c) => Index::parse(text, c, true),
            None => Index::parse(text, guess(text), false),
        }
    }

    fn parse(text: &str, between: u8, said: bool) -> Index {
        Index::parse_some(text, between, said, usize::MAX)
    }

    /// The first rows only, to show while the rest is read.
    pub fn read_some(text: &str, most: usize) -> Index {
        let (between, said) = said(text).map_or_else(|| (guess(text), false), |c| (c, true));
        // (A quote nobody closes is looked for in this much.)
        let mut end = text.len().min(4 * WINDOW);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let mut index = Index::parse_some(&text[..end], between, said, most);
        if end < text.len() && index.rows.len() > 1 && index.rows.len() < most {
            index.rows.pop();
        }
        index
    }

    fn parse_some(text: &str, between: u8, said: bool, most: usize) -> Index {
        let b = text.as_bytes();
        let mut index = Index {
            between,
            said,
            rows: Vec::new(),
            counts: BTreeMap::new(),
            lone: None,
        };
        let mut at = match said {
            true => row(b, between, 0, &mut None, |_, _, _| {}).1,
            false => 0,
        };
        // (Mostly the same number in a row: not a map's lookup each time.)
        let mut run = (0u32, 0usize);
        while at < b.len() && index.rows.len() < most {
            let mut cells = 0;
            let (end, next) = row(b, between, at, &mut index.lone, |_, _, _| cells += 1);
            index.rows.push(Row {
                at,
                len: u32::try_from(end - at).unwrap_or(u32::MAX),
                cells,
            });
            if run.0 != cells {
                index.count(run.0, run.1);
                run = (cells, 0);
            }
            run.1 += 1;
            at = next;
        }
        index.count(run.0, run.1);
        index
    }

    fn count(&mut self, cells: u32, rows: usize) {
        if rows > 0 {
            *self.counts.entry(cells).or_default() += rows;
        }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// The cells in the longest row.
    pub fn columns(&self) -> usize {
        self.counts.last_key_value().map_or(0, |(n, _)| *n as usize)
    }

    /// The cells most rows have: what a new one gets.
    fn usual(&self) -> usize {
        self.counts
            .iter()
            .max_by_key(|(_, n)| **n)
            .map_or(1, |(c, _)| *c as usize)
    }

    /// The row a place in the text is in.
    pub fn row_at(&self, at: usize) -> usize {
        self.rows.partition_point(|r| r.at <= at).saturating_sub(1)
    }

    /// The cell of row `i` a place in the text is in.
    pub fn column_at(&self, text: &str, i: usize, at: usize) -> usize {
        let Some(r) = self.rows.get(i) else { return 0 };
        let (mut k, mut end) = (0, r.at);
        let mut found = 0;
        self.each(text, i, |s, _| {
            if end <= at {
                found = k;
            }
            (k, end) = (k + 1, end + s.len() + 1);
        });
        found
    }

    /// Goes through row `i`'s cells as they're written, till `cell` has
    /// had enough.
    fn each<'a>(&self, text: &'a str, i: usize, mut cell: impl FnMut(&'a str, bool)) {
        let Some(r) = self.rows.get(i) else { return };
        let line = &text[r.at..r.end()];
        // (Its own lone quote is found again: nothing after it in the row
        // closes it either.)
        let mut lone = self.lone.and_then(|l| l.checked_sub(r.at));
        row(line.as_bytes(), self.between, 0, &mut lone, |a, z, quoted| {
            cell(&line[a..z], quoted);
        });
    }

    /// Row `i`'s cells, without their quotes.
    pub fn cells<'a>(&self, text: &'a str, i: usize) -> Vec<Cow<'a, str>> {
        let mut out = Vec::with_capacity(self.rows.get(i).map_or(0, |r| r.cells as usize));
        self.each(text, i, |s, quoted| out.push(unquote(s, quoted)));
        out
    }

    /// One cell; nothing where the row is shorter.
    pub fn cell<'a>(&self, text: &'a str, i: usize, column: usize) -> Cow<'a, str> {
        let Some(r) = self.rows.get(i).filter(|r| (column as u64) < u64::from(r.cells)) else {
            return Cow::Borrowed("");
        };
        let line = &text[r.at..r.end()];
        let b = line.as_bytes();
        let mut lone = self.lone.and_then(|l| l.checked_sub(r.at));
        // As `row`, stopping at the cell.
        let (mut at, mut k) = (0, 0);
        loop {
            let (end, quoted) = one(b, self.between, at, &mut lone);
            if k == column {
                return unquote(&line[at..end], quoted);
            }
            if end >= b.len() {
                return Cow::Borrowed("");
            }
            (at, k) = (end + 1, k + 1);
        }
    }

    /// The line break after row `i`; none after the last one, maybe.
    fn ending<'a>(&self, text: &'a str, i: usize) -> &'a str {
        let next = self.rows.get(i + 1).map_or(text.len(), |r| r.at);
        &text[self.rows[i].end()..next]
    }

    /// The line break for a row made next to row `i`.
    fn break_near(&self, text: &str, i: usize) -> String {
        let of = |i: usize| self.rows.get(i).map(|_| self.ending(text, i)).filter(|e| !e.is_empty());
        let first =
            || text[..self.rows.first().map_or(text.len(), |r| r.at)].trim_start_matches(|c| !matches!(c, '\r' | '\n'));
        of(i)
            .or_else(|| of(i.checked_sub(1)?))
            .or_else(|| Some(first()).filter(|e| !e.is_empty()))
            .unwrap_or("\n")
            .to_string()
    }

    /// Whether row `i` can be nothing at all: not where it would be the end
    /// of the file, nor between the two halves of a line break.
    fn may_be_bare(before: &str, after: &str) -> bool {
        !after.is_empty() && !(before == "\r" && after.starts_with('\n'))
    }

    fn before<'a>(&self, text: &'a str, i: usize) -> &'a str {
        i.checked_sub(1).map_or("", |p| self.ending(text, p))
    }

    /// Makes the asked-for changes, each on what the last one left. The
    /// changes to take back; none when everything was so already.
    pub fn edit(&mut self, text: &mut String, ops: &[Op]) -> Vec<Change> {
        let mut done = Vec::new();
        for op in ops {
            if let Some(op) = self.grow(op) {
                self.run(text, &op, &mut done);
            }
            self.run(text, op, &mut done);
        }
        if !done.is_empty() {
            self.settle(text, &mut done);
        }
        done
    }

    /// The rows to make first, when an edit writes past the last one.
    fn grow(&self, op: &Op) -> Option<Op> {
        let last = match op {
            Op::Set(cells) => cells.iter().filter(|c| !c.2.is_empty()).map(|c| c.0).max(),
            Op::Fill { rows, block, width, .. } => {
                let says = |i: &usize| {
                    block
                        .get(i % block.len().max(1))
                        .is_some_and(|r| r.iter().take(*width).any(|c| !c.is_empty()))
                };
                rows.iter().enumerate().rev().find(|(i, _)| says(i)).map(|(_, r)| *r)
            }
            _ => None,
        }?;
        (last >= self.len()).then(|| Op::InsertRows {
            at: self.len(),
            count: last + 1 - self.len(),
        })
    }

    fn run(&mut self, text: &mut String, op: &Op, done: &mut Vec<Change>) {
        let mut change = self.plan(text, op);
        // A quote nobody closed would be, by one written after it.
        let closes = match &change {
            Some(Change::Patch { new, .. }) => new.contains('"'),
            Some(Change::Order { .. }) => true,
            None => false,
        };
        if closes && let Some(fix) = self.lone.and_then(|l| self.close(text, l)) {
            self.apply(text, &fix, false);
            done.push(fix);
            change = self.plan(text, op);
        }
        // Rows that can't be bare where they're going.
        if let Some(Change::Order { from, .. }) = &change {
            let bare: Vec<usize> = (0..from.len())
                .filter(|p| self.rows[from[*p] as usize].len == 0)
                .filter(|p| !Index::may_be_bare(self.before(text, *p), self.ending(text, *p)))
                .map(|p| from[p] as usize)
                .collect();
            let fix = self.rewrite(text, bare.into_iter().collect::<BTreeSet<_>>(), |_, p| {
                p.force_quotes(0);
            });
            if let Some(fix) = fix {
                self.apply(text, &fix, false);
                done.push(fix);
            }
        }
        if let Some(c) = change {
            self.apply(text, &c, false);
            done.push(c);
        }
    }

    /// Closes the quote at `lone` as it should be.
    fn close(&self, text: &str, lone: usize) -> Option<Change> {
        let i = self.rows.partition_point(|r| r.at <= lone).checked_sub(1)?;
        let line = &text[self.rows[i].at..self.rows[i].end()];
        let start = lone - self.rows[i].at;
        self.rewrite(text, [i], |_, p| {
            let mut at = 0;
            for k in 0..p.cells.len() {
                if at == start {
                    debug_assert!(line[at..].starts_with('"'));
                    p.quoted[k] = false;
                    return p.force_quotes(k);
                }
                at += p.cells[k].len() + 1;
            }
        })
    }

    /// Changes rows cell by cell (`rows` in order).
    fn rewrite(
        &self,
        text: &str,
        rows: impl IntoIterator<Item = usize>,
        mut change: impl FnMut(usize, &mut Pieces<'_>),
    ) -> Option<Change> {
        let mut plan = Plan::default();
        let mut p = Pieces {
            cells: Vec::new(),
            quoted: Vec::new(),
            between: self.between,
        };
        let mut new = String::new();
        for i in rows {
            let Some(r) = self.rows.get(i) else { continue };
            p.cells.clear();
            p.quoted.clear();
            self.each(text, i, |s, quoted| {
                p.cells.push(Cow::Borrowed(s));
                p.quoted.push(quoted);
            });
            change(i, &mut p);
            new.clear();
            for (k, c) in p.cells.iter().enumerate() {
                if k > 0 {
                    new.push(char::from(self.between));
                }
                new.push_str(c);
            }
            if new.is_empty() && r.len > 0 && !Index::may_be_bare(self.before(text, i), self.ending(text, i)) {
                new.push_str("\"\"");
            }
            plan.add_trimmed(r.at, &text[r.at..r.end()], &new);
        }
        plan.done()
    }

    fn plan(&self, text: &str, op: &Op) -> Option<Change> {
        match op {
            Op::Set(cells) => {
                let mut rows: Vec<usize> = cells.iter().map(|c| c.0).collect();
                rows.dedup();
                let mut next = 0;
                self.rewrite(text, rows, |i, p| {
                    while let Some(c) = cells.get(next).filter(|c| c.0 <= i) {
                        if c.0 == i {
                            p.set(c.1, &c.2);
                        }
                        next += 1;
                    }
                })
            }
            Op::Fill {
                rows,
                column,
                width,
                block,
            } => {
                let mut at = rows.iter().enumerate();
                self.rewrite(text, rows.iter().copied(), |i, p| {
                    let Some((k, _)) = at.by_ref().find(|(_, r)| **r == i) else {
                        return;
                    };
                    let from = &block[k % block.len()];
                    let across = block.iter().map(Vec::len).max().unwrap_or(1).max(1);
                    // Cells the row doesn't have are empty already.
                    for j in 0..*width {
                        p.set(column + j, from.get(j % across).map_or("", String::as_str));
                    }
                })
            }
            Op::InsertRows { at, count } => self.plan_rows(text, (*at).min(self.len()), *count),
            Op::DeleteRows(rows) => self.plan_delete(text, rows),
            Op::InsertColumns { at, count } => self.rewrite(text, 0..self.len(), |_, p| {
                let blank = p.cells.len() == 1 && p.cells[0].is_empty();
                if *at <= p.cells.len() && !blank {
                    let none = std::iter::repeat_n(Cow::Borrowed(""), *count);
                    p.cells.splice(at..at, none);
                }
            }),
            Op::DeleteColumns(columns) => self.rewrite(text, 0..self.len(), |_, p| {
                for c in columns.iter().rev().filter(|c| **c < p.cells.len()).collect::<Vec<_>>() {
                    p.cells.remove(*c);
                }
            }),
            Op::Order(from) => {
                // (Rows that say the same change places unseen.)
                let row = |i: usize| self.rows.get(i).map_or("", |r| &text[r.at..r.at + r.len as usize]);
                let moved = from.len() == self.len()
                    && from
                        .iter()
                        .enumerate()
                        .any(|(i, f)| i != *f as usize && row(i) != row(*f as usize));
                moved.then(|| Change::Order {
                    from: from.clone(),
                    between: self.between,
                    said: self.said,
                })
            }
        }
    }

    fn plan_rows(&self, text: &str, at: usize, count: usize) -> Option<Change> {
        let mut plan = Plan::default();
        let mut cells = String::from(char::from(self.between)).repeat(self.usual().saturating_sub(1));
        let end = self.break_near(text, at.min(self.len().saturating_sub(1)));
        let open = !text.is_empty() && !text.ends_with(['\n', '\r'])
            || self.rows.last().is_some_and(|r| r.end() == text.len());
        let new = if at == self.len() && open {
            // After a last row that has no line break: nor has the new one.
            let last = if cells.is_empty() { "\"\"" } else { cells.as_str() };
            let mut new = format!("{end}{cells}").repeat(count.saturating_sub(1));
            if count > 0 {
                new.push_str(&end);
                new.push_str(last);
            }
            new
        } else {
            if cells.is_empty() && !Index::may_be_bare(self.before(text, at), &end) {
                cells.push_str("\"\"");
            }
            format!("{cells}{end}").repeat(count)
        };
        plan.add(self.rows.get(at).map_or(text.len(), |r| r.at), "", &new);
        plan.done()
    }

    fn plan_delete(&self, text: &str, rows: &[usize]) -> Option<Change> {
        let mut plan = Plan::default();
        let mut k = 0;
        // The bare row that has been given quotes.
        let mut quoted = None;
        // The line break before what's left.
        while k < rows.len() {
            let from = rows[k];
            let mut to = from + 1;
            k += 1;
            while rows.get(k) == Some(&to) {
                to += 1;
                k += 1;
            }
            let (Some(first), Some(_)) = (self.rows.get(from), self.rows.get(to - 1)) else {
                return plan.done();
            };
            let start = first.at;
            let end = self.rows.get(to).map_or(text.len(), |r| r.at);
            let open = to == self.len() && self.rows[to - 1].end() == text.len();
            if open && from > 0 {
                // The last row stays without its line break.
                let last = &self.rows[from - 1];
                plan.add(
                    last.end(),
                    &text[last.end()..end],
                    if last.len == 0 && quoted != Some(from - 1) {
                        "\"\""
                    } else {
                        ""
                    },
                );
            } else {
                // The blank row after them, between two halves of a break.
                let next = self.rows.get(to).filter(|r| r.len == 0);
                let bare = next.is_none_or(|_| Index::may_be_bare(self.before(text, from), self.ending(text, to)));
                plan.add(start, &text[start..end], if bare { "" } else { "\"\"" });
                quoted = (!bare).then_some(to);
            }
        }
        plan.done()
    }

    /// Makes `change` (or takes it back) in the text and here.
    pub fn apply(&mut self, text: &mut String, change: &Change, back: bool) {
        match change {
            Change::Order { from, between, said } => {
                if (*between, *said) != (self.between, self.said) || from.len() != self.len() {
                    *self = Index::parse(text, *between, *said);
                    if from.len() != self.len() {
                        return;
                    }
                }
                let turned = back.then(|| {
                    let mut to = vec![0u32; from.len()];
                    for (p, f) in (0u32..).zip(from) {
                        to[*f as usize] = p;
                    }
                    to
                });
                self.reorder(text, turned.as_ref().unwrap_or(from));
            }
            Change::Patch { spots, .. } => {
                let touched = self.touched(text, change.spots(back).map(|(at, was, _)| at..at + was.len()));
                let Some(touched) = touched.filter(|_| spots.len() <= MANY) else {
                    change.apply(text, back);
                    *self = Index::parse(text, self.between, self.said);
                    return;
                };
                // Where things are now: what comes before moves them.
                let moves: Vec<(usize, isize)> = change
                    .spots(back)
                    .map(|(at, was, is)| (at, is.len() as isize - was.len() as isize))
                    .collect();
                // (In a row that changed, it's looked for again.)
                let row = |l: usize| self.rows.partition_point(|r| r.at <= l).saturating_sub(1);
                let lone = self.lone.filter(|l| !touched.iter().any(|t| t.contains(&row(*l))));
                let shift = |p: usize| -> isize { moves.iter().take_while(|m| m.0 <= p).map(|m| m.1).sum() };
                self.lone = lone.map(|l| l.wrapping_add_signed(shift(l)));
                let ends: Vec<usize> = touched
                    .iter()
                    .map(|t| self.rows.get(t.end).map_or(text.len(), |r| r.at))
                    .collect();
                let starts: Vec<usize> = touched
                    .iter()
                    .map(|t| self.rows.get(t.start).map_or(text.len(), |r| r.at))
                    .collect();
                change.apply(text, back);
                self.reread(text, &touched, &starts, &ends, &moves);
            }
        }
    }

    /// The runs of rows that spots in the text touch; `None` when it's
    /// simpler to read it all again.
    fn touched(&self, text: &str, spots: impl Iterator<Item = Range<usize>>) -> Option<Vec<Range<usize>>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        let mut rows = 0;
        for s in spots {
            let first = self.rows.partition_point(|r| r.at <= s.start).checked_sub(1)?;
            let closed = self.rows.last().is_some_and(|r| r.end() < text.len());
            let run = if closed && s.start >= text.len() {
                self.len()..self.len()
            } else {
                let last = self.rows.partition_point(|r| r.at < s.end.max(s.start + 1));
                first..last.max(first + 1)
            };
            match out.last_mut() {
                Some(l) if run.start < l.end => l.end = l.end.max(run.end),
                _ => out.push(run.clone()),
            }
            rows += run.len();
            if rows > MANY {
                return None;
            }
        }
        Some(out)
    }

    fn reread(
        &mut self,
        text: &str,
        touched: &[Range<usize>],
        starts: &[usize],
        ends: &[usize],
        moves: &[(usize, isize)],
    ) {
        let b = text.as_bytes();
        let mut fresh: Vec<Vec<Row>> = Vec::with_capacity(touched.len());
        // How far everything before a place moved; `ends` moves with what's
        // changed before it (never with a change that starts there).
        let (mut k, mut by) = (0, 0isize);
        let mut after = Vec::with_capacity(touched.len());
        for (i, t) in touched.iter().enumerate() {
            let mut at = starts[i].wrapping_add_signed(by);
            let last = t.end >= self.rows.len();
            while let Some(m) = moves.get(k).filter(|m| m.0 < ends[i] || last) {
                by += m.1;
                k += 1;
            }
            after.push(by);
            let to = ends[i].wrapping_add_signed(by);
            let mut rows = Vec::new();
            while at < to {
                let mut cells = 0;
                let (end, next) = row(b, self.between, at, &mut self.lone, |_, _, _| cells += 1);
                rows.push(Row {
                    at,
                    len: u32::try_from(end - at).unwrap_or(u32::MAX),
                    cells,
                });
                at = next;
            }
            if at != to {
                *self = Index::parse(text, self.between, self.said);
                return;
            }
            fresh.push(rows);
        }
        for t in touched {
            for i in t.clone() {
                let cells = self.rows[i].cells;
                if let Some(n) = self.counts.get_mut(&cells) {
                    *n -= 1;
                    if *n == 0 {
                        self.counts.remove(&cells);
                    }
                }
            }
        }
        for r in fresh.iter().flatten() {
            *self.counts.entry(r.cells).or_default() += 1;
        }
        let same = touched.iter().zip(&fresh).all(|(t, f)| t.len() == f.len());
        if same {
            for (i, t) in touched.iter().enumerate() {
                self.rows[t.clone()].copy_from_slice(&fresh[i]);
                let next = touched.get(i + 1).map_or(self.rows.len(), |n| n.start);
                if after[i] != 0 {
                    for r in &mut self.rows[t.end..next] {
                        r.at = r.at.wrapping_add_signed(after[i]);
                    }
                }
            }
            return;
        }
        let mut rows: Vec<Row> = Vec::with_capacity(self.rows.len() + fresh.iter().map(Vec::len).sum::<usize>());
        rows.extend_from_slice(&self.rows[..touched.first().map_or(self.rows.len(), |t| t.start)]);
        for (i, t) in touched.iter().enumerate() {
            rows.extend_from_slice(&fresh[i]);
            let next = touched.get(i + 1).map_or(self.rows.len(), |n| n.start);
            let from = rows.len();
            rows.extend_from_slice(&self.rows[t.end..next]);
            if after[i] != 0 {
                for r in &mut rows[from..] {
                    r.at = r.at.wrapping_add_signed(after[i]);
                }
            }
        }
        self.rows = rows;
    }

    fn reorder(&mut self, text: &mut String, from: &[u32]) {
        let Some(first) = self.rows.first().map(|r| r.at) else {
            return;
        };
        let mut out = String::with_capacity(text.len());
        out.push_str(&text[..first]);
        let mut rows = Vec::with_capacity(self.rows.len());
        for (p, f) in from.iter().enumerate() {
            let r = self.rows[*f as usize];
            rows.push(Row { at: out.len(), ..r });
            out.push_str(&text[r.at..r.end()]);
            out.push_str(self.ending(text, p));
        }
        self.lone = None;
        *text = out;
        self.rows = rows;
    }

    /// What's saved must read back as the same table: the first line mustn't
    /// name a separator, and the one in use must still be the one it's taken
    /// to have. Mostly there's nothing to do.
    fn settle(&mut self, text: &mut String, done: &mut Vec<Change>) {
        if self.said {
            return;
        }
        let mut fix = |index: &mut Index, text: &mut String, change: Option<Change>| {
            let made = change.is_some();
            if let Some(c) = change {
                index.apply(text, &c, false);
                done.push(c);
            }
            made
        };
        if said(text).is_some() {
            let c = self.rewrite(text, [0], |_, p| p.force_quotes(0));
            self.unlone(text, &mut fix);
            fix(self, text, c);
        }
        for turn in 0..8 {
            let g = guess(text);
            if g == self.between {
                return;
            }
            // (In good quotes it's no matter.)
            let holds = |p: &Pieces<'_>, k: usize| {
                let b = p.cells[k].as_bytes();
                b.contains(&g) && !(p.quoted[k] && well_quoted(b, true))
            };
            let quote_all = |_: usize, p: &mut Pieces<'_>| {
                for k in 0..p.cells.len() {
                    if holds(p, k) {
                        p.force_quotes(k);
                    }
                }
            };
            // The rows it's judged by.
            let sample: Vec<usize> = (0..self.len()).filter(|i| self.rows[*i].len > 0).take(SAMPLE).collect();
            let change = self.rewrite(text, sample.iter().copied(), quote_all);
            if change.is_some() {
                self.unlone(text, &mut fix);
                let change = self.rewrite(text, sample.iter().copied(), quote_all);
                fix(self, text, change);
                continue;
            }
            if self.columns() <= 1 {
                // One column reads the same with any, if no cell holds it.
                if text.as_bytes().contains(&g) {
                    self.unlone(text, &mut fix);
                    let change = self.rewrite(text, 0..self.len(), quote_all);
                    fix(self, text, change);
                }
                return;
            }
            // Quotes where they belong, then rows of the same length.
            self.unlone(text, &mut fix);
            let most = sample
                .iter()
                .map(|i| self.rows[*i].cells as usize)
                .max()
                .unwrap_or(0)
                .max(2);
            let change = self.rewrite(text, sample.iter().copied(), |_, p| {
                for k in 0..p.cells.len() {
                    if !well_quoted(p.cells[k].as_bytes(), p.quoted[k]) {
                        p.force_quotes(k);
                    }
                }
                if turn > 3 && p.cells.len() < most {
                    p.cells.resize(most, Cow::Borrowed(""));
                }
            });
            if !fix(self, text, change) && turn > 3 {
                return;
            }
        }
    }

    /// Closes the quote nobody did, before others are written.
    fn unlone(&mut self, text: &mut String, fix: &mut impl FnMut(&mut Index, &mut String, Option<Change>) -> bool) {
        if let Some(l) = self.lone {
            let c = self.close(text, l);
            fix(self, text, c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(text: &str, c: &Index) -> Vec<Vec<String>> {
        let own = |i| c.cells(text, i).into_iter().map(String::from).collect::<Vec<_>>();
        (0..c.len()).map(own).collect()
    }

    fn all(text: &str) -> Vec<Vec<String>> {
        let c = Index::read(text);
        let all = table(text, &c);
        assert_eq!(all.iter().map(Vec::len).max().unwrap_or(0), c.columns());
        for (i, r) in all.iter().enumerate() {
            for k in 0..=r.len() {
                assert_eq!(c.cell(text, i, k), r.get(k).map_or("", String::as_str));
            }
        }
        all
    }

    fn edit(text: &str, ops: &[Op]) -> String {
        let (mut now, mut index) = (text.to_string(), Index::read(text));
        let done = index.edit(&mut now, ops);
        let mut back = now.clone();
        done.iter().rev().for_each(|c| c.apply(&mut back, true));
        assert_eq!(back, text);
        now
    }

    fn set(row: usize, column: usize, s: &str) -> Op {
        Op::Set(vec![(row, column, s.to_string())])
    }

    #[test]
    fn only_the_cell_changes() {
        let t = "\"a\",b;c\r\n007, x,\"q\"\n\nlong,er,row,1.50\r\n5\" pipe,2";
        assert_eq!(edit(t, &[set(1, 1, " x")]), t);
        assert_eq!(edit(t, &[set(0, 0, "a")]), t);
        assert_eq!(edit(t, &[set(1, 0, "1e5")]), t.replace("007", "1e5"));
        assert_eq!(edit(t, &[set(1, 1, "a,b")]), t.replace(" x", "\"a,b\""));
        assert_eq!(edit(t, &[set(4, 1, "")]), t.strip_suffix('2').unwrap());
        assert_eq!(edit(t, &[set(2, 1, "z")]), t.replace("\n\n", "\n,z\n"));
        assert_eq!(
            edit(t, &[set(4, 0, "say \"hi\"")]),
            t.replace("5\" pipe", "\"say \"\"hi\"\"\"")
        );
        // New rows and columns, as the file has them.
        assert_eq!(edit("a;b\r\n1;2\r\n", &[set(3, 0, "x")]), "a;b\r\n1;2\r\n;\r\nx;\r\n");
        assert_eq!(edit("a;b\r\n1;2", &[set(2, 1, "x")]), "a;b\r\n1;2\r\n;x");
        assert_eq!(edit("", &[set(1, 1, "x")]), "\n,x\n");
        assert_eq!(edit("a,b\n1,2", &[Op::DeleteRows(vec![1])]), "a,b");
        assert_eq!(
            edit("a,b\n1,2\n", &[Op::InsertColumns { at: 2, count: 1 }]),
            "a,b,\n1,2,\n"
        );
        assert_eq!(
            edit("a,b,c\n1\n", &[Op::DeleteColumns(vec![0, 2])]),
            "b\n\"\"\n".replace("\"\"", "")
        );
        // Rows move, their line breaks stay.
        assert_eq!(edit("h\r\nb\na", &[Op::Order(vec![0, 2, 1])]), "h\r\na\nb");
    }

    #[test]
    fn what_would_read_back_as_another_table() {
        // An empty last row, a first line that names a separator, cells full
        // of another one, a quote nobody closed.
        assert_eq!(edit("a\nb", &[set(1, 0, "")]), "a\n\"\"");
        assert_eq!(edit("a\nb\n", &[set(0, 0, "sep=;")]), "\"sep=;\"\nb\n");
        assert_eq!(
            edit("a\nb\n", &[set(0, 0, "x;1"), set(1, 0, "y;2")]),
            "\"x;1\"\n\"y;2\"\n"
        );
        assert_eq!(edit("a;b\n\"1,5\";2\n", &[set(0, 0, "x,y")]), "x,y;b\n\"1,5\";2\n");
        assert_eq!(edit("a,b\n\"1,2\n3,4\n", &[set(2, 0, "5")]), "a,b\n\"1,2\n5,4\n");
        assert_eq!(
            edit("a,b\n\"1,2\n3,4\n", &[set(2, 0, "5\"")]),
            "a,b\n\"\"\"1\",2\n\"5\"\"\",4\n"
        );
        assert_eq!(edit("a\rb\nc\n", &[set(1, 0, "")]), "a\r\"\"\nc\n");
    }

    /// Random files, some of them broken ones, and random edits, against a
    /// plain list of rows: the cells, what's read back, the index kept
    /// along the way, and undoing and redoing it all.
    #[test]
    fn random_tables_and_edits() {
        let trim = |rows: &[Vec<String>]| -> Vec<Vec<String>> {
            let one = |r: &Vec<String>| r[..r.iter().rposition(|c| !c.is_empty()).map_or(0, |k| k + 1)].to_vec();
            rows.iter().map(one).collect()
        };
        let bits = [
            "a",
            "7",
            "é😀",
            "\"",
            "\"\"",
            ",",
            ",",
            ",",
            ";",
            ";",
            "\t",
            "|",
            "\n",
            "\n",
            "\r\n",
            "\r",
            " ",
            "1.50",
            "sep=",
            "\"x\"",
            "\"p;q\"",
            "\"two\nlines\"",
        ];
        let words = [
            "",
            "",
            "a",
            "B",
            "10",
            "9",
            "x;y",
            "x,y",
            "p|q",
            "t\tt",
            "say \"hi\"",
            "\"",
            "two\nlines",
            "\r",
            "sep=;",
            "é",
            " s ",
            "sep=",
            "007",
            "1;2;3",
        ];
        let runs = std::env::var("CSV_RUNS")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(4_000u64);
        for seed in 0..runs {
            let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA5A5;
            let mut roll = |n: usize| {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (x >> 33) as usize % n
            };
            let start: String = match roll(3) {
                0 => (0..roll(40)).map(|_| bits[roll(bits.len())]).collect(),
                _ => {
                    // A tidy one, with its own separator and line breaks.
                    let (by, end) = ([",", ";", "\t", "|"][roll(4)], ["\n", "\r\n", "\r"][roll(3)]);
                    let columns = 1 + roll(4);
                    let mut t = if roll(8) == 0 {
                        format!("sep={by}{end}")
                    } else {
                        String::new()
                    };
                    for _ in 0..roll(8) {
                        let r: Vec<_> = (0..columns)
                            .map(|_| quote(words[roll(words.len())], by.as_bytes()[0]).into_owned())
                            .collect();
                        t += &r.join(by);
                        t += end;
                    }
                    if roll(3) == 0 {
                        t.trim_end_matches(['\r', '\n']).to_string()
                    } else {
                        t
                    }
                }
            };
            let mut index = Index::read(&start);
            let mut text = start.clone();
            let mut model = table(&text, &index);
            let mut done: Vec<Vec<Change>> = Vec::new();
            for _ in 0..1 + roll(8) {
                let (n, w) = (model.len(), model.iter().map(Vec::len).max().unwrap_or(0));
                let mut some = |of: usize| -> Vec<usize> { (0..of).filter(|_| roll(3) == 0).collect() };
                let (some_rows, some_columns) = (some(n), some(w));
                let write = |model: &mut Vec<Vec<String>>, r: usize, c: usize, v: &str| {
                    if v.is_empty() && model.get(r).is_none_or(|r| r.len() <= c) {
                        return;
                    }
                    if model.len() <= r {
                        model.resize(r + 1, Vec::new());
                    }
                    if model[r].len() <= c {
                        model[r].resize(c + 1, String::new());
                    }
                    model[r][c] = v.to_string();
                };
                let op = match roll(9) {
                    0..=2 => {
                        let (r, c, v) = (roll(n + 2), roll(w + 2), words[roll(words.len())]);
                        write(&mut model, r, c, v);
                        set(r, c, v)
                    }
                    3 => {
                        let (r, c) = (roll(n + 1), roll(w + 1));
                        let (h, width) = (1 + roll(3), 1 + roll(3));
                        let rows: Vec<usize> = (r..r + h).collect();
                        let block: Vec<Vec<String>> = (0..1 + roll(2))
                            .map(|_| (0..1 + roll(2)).map(|_| words[roll(words.len())].to_string()).collect())
                            .collect();
                        let across = block.iter().map(Vec::len).max().unwrap();
                        for (k, r) in rows.iter().enumerate() {
                            for j in 0..width {
                                let v = block[k % block.len()].get(j % across).map_or("", String::as_str);
                                write(&mut model, *r, c + j, v);
                            }
                        }
                        Op::Fill {
                            rows,
                            column: c,
                            width,
                            block,
                        }
                    }
                    4 => {
                        let (at, count) = (roll(n + 1), 1 + roll(2));
                        model.splice(at..at, std::iter::repeat_n(Vec::new(), count));
                        Op::InsertRows { at, count }
                    }
                    5 => {
                        for r in some_rows.iter().rev() {
                            model.remove(*r);
                        }
                        Op::DeleteRows(some_rows)
                    }
                    6 => {
                        let (at, count) = (roll(w + 1), 1 + roll(2));
                        for r in model.iter_mut().filter(|r| r.len() >= at) {
                            r.splice(at..at, std::iter::repeat_n(String::new(), count));
                        }
                        Op::InsertColumns { at, count }
                    }
                    7 => {
                        for r in &mut model {
                            for c in some_columns.iter().rev().filter(|c| **c < r.len()).collect::<Vec<_>>() {
                                r.remove(*c);
                            }
                        }
                        Op::DeleteColumns(some_columns)
                    }
                    _ => {
                        let mut from: Vec<u32> = (0..n as u32).collect();
                        for i in (1..n).rev() {
                            from.swap(i, roll(i + 1));
                        }
                        model = from.iter().map(|f| model[*f as usize].clone()).collect();
                        Op::Order(from)
                    }
                };
                let was = text.clone();
                let made = index.edit(&mut text, std::slice::from_ref(&op));
                let tell = || format!("seed {seed}: {was:?}\n{op:?}\n{text:?}");
                assert_eq!(trim(&table(&text, &index)), trim(&model), "cells, {}", tell());
                assert_eq!(
                    index,
                    Index::parse(&text, index.between, index.said),
                    "index, {}",
                    tell()
                );
                let again = Index::read(&text);
                assert_eq!(trim(&table(&text, &again)), trim(&model), "read back, {}", tell());
                assert_eq!(made.is_empty(), was == text, "{}", tell());
                if !made.is_empty() {
                    done.push(made);
                }
                // Some of it back and in again on the way.
                if roll(4) == 0
                    && let Some(last) = done.last()
                {
                    let now = text.clone();
                    last.iter().rev().for_each(|c| index.apply(&mut text, c, true));
                    assert_eq!(
                        index,
                        Index::parse(&text, index.between, index.said),
                        "undo, seed {seed}"
                    );
                    last.iter().for_each(|c| index.apply(&mut text, c, false));
                    assert_eq!(text, now, "redo, seed {seed}");
                    assert_eq!(
                        index,
                        Index::parse(&text, index.between, index.said),
                        "redo, seed {seed}"
                    );
                }
            }
            let end = text.clone();
            for c in done.iter().rev().flat_map(|s| s.iter().rev()) {
                index.apply(&mut text, c, true);
            }
            assert_eq!(text, start, "all undone, seed {seed}");
            for c in done.iter().flatten() {
                index.apply(&mut text, c, false);
            }
            assert_eq!(text, end, "all redone, seed {seed}");
        }
    }

    #[test]
    fn cells_quotes_and_line_breaks() {
        assert_eq!(
            all("a,b,c\r\n1,\"x, y\",\"say \"\"hi\"\"\"\n2,\"two\nlines\",\n"),
            [
                vec!["a", "b", "c"],
                vec!["1", "x, y", "say \"hi\""],
                vec!["2", "two\nlines", ""],
            ]
        );
        // No line break at the end, an empty file, old Macs' line breaks,
        // an empty row, a last cell that's only quotes.
        assert_eq!(all("a,b"), [["a", "b"]]);
        assert!(all("").is_empty());
        assert_eq!(all("a,b\r1,2\r"), [["a", "b"], ["1", "2"]]);
        assert_eq!(all("a,b\n\n1,2\n"), [vec!["a", "b"], vec![""], vec!["1", "2"]]);
        assert_eq!(all("a\n\"\""), [["a"], [""]]);
        assert_eq!(all("\"\"\"\",\"a\"b\n"), [["\"", "ab"]]);
        // A quote inside a cell is part of it, and one nobody closed doesn't
        // swallow the rest of the file.
        assert_eq!(all("5\" pipe,2\nx,3\n"), [["5\" pipe", "2"], ["x", "3"]]);
        assert_eq!(all("a,b\n\"1,2\n3,4\n"), [["a", "b"], ["\"1", "2"], ["3", "4"]]);
    }

    #[test]
    fn what_stands_between_cells() {
        // Excel where a comma is the decimal point.
        assert_eq!(all("a;b\n1,5;2\n1,7;3\n"), [["a", "b"], ["1,5", "2"], ["1,7", "3"]]);
        assert_eq!(all("a\tb\n1\t2, 3\n"), [["a", "b"], ["1", "2, 3"]]);
        assert_eq!(all("a|b\n1|2\n"), [["a", "b"], ["1", "2"]]);
        assert_eq!(all("sep=;\r\na;b,c\r\n"), [["a", "b,c"]]);
        // Commas, whatever the cells hold; one column.
        assert_eq!(all("a,b\n\"x;y\",1;2\n\"z;w\",3;4\n")[1], ["x;y", "1;2"]);
        assert_eq!(all("note\nhello; there\nplain\n")[2], ["plain"]);
        assert_eq!(all("one\ntwo\n"), [["one"], ["two"]]);
    }

    /// Whatever the cells hold, written out and read back they're the same.
    #[test]
    fn written_cells_read_back() {
        let bits = [
            "a", "é😀", "\"", ",", ";", "\n", "\r\n", "\r", " ", "1.5", "", "|", "\t",
        ];
        let mut x = 7u64;
        let mut roll = |n: usize| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (x >> 33) as usize % n
        };
        for between in [',', ';', '\t', '|'] {
            for _ in 0..500 {
                let cols = 2 + roll(4);
                let cell =
                    |roll: &mut dyn FnMut(usize) -> usize| (0..roll(5)).map(|_| bits[roll(bits.len())]).collect();
                let rows: Vec<Vec<String>> = (0..1 + roll(6))
                    .map(|_| (0..cols).map(|_| cell(&mut roll)).collect())
                    .collect();
                let mut text = format!("sep={between}\n");
                for r in &rows {
                    let quoted: Vec<String> = r.iter().map(|c| format!("\"{}\"", c.replace('"', "\"\""))).collect();
                    text += &quoted.join(&between.to_string());
                    text.push('\n');
                }
                assert_eq!(all(&text), rows, "{text:?}");
            }
        }
    }
}
