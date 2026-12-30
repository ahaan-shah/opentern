//! A file's undo and redo. Ours and not the text field's: it keeps what the
//! editor changes itself (a list's next item, bold, a picture put in or made
//! wider, Replace all) and what the agent wrote as steps of their own, it's
//! there for the buttons and with nothing focused, and moving the cursor is
//! no step. A table's edits are kept as what changed in the file: a million
//! rows sorted is their order, not the text twice.

use super::csv::Change;
use super::grid;
use super::text::Text;

/// Where the selection starts and ends (characters).
type Sel = (usize, usize);

/// Typing goes on in the same step for this long (seconds).
const PAUSE: f64 = 1.5;
/// What's kept, in bytes of changed text (a big file's steps can be twice
/// its size), and in steps.
const MOST: usize = 24_000_000;
const STEPS: usize = 2_000;

/// Rows or columns that came or went, for what a table keeps about them
/// (what's filtered out, how wide).
#[derive(Clone, Debug)]
pub(crate) enum Moved {
    RowsIn { at: usize, count: usize },
    RowsOut(Vec<usize>),
    ColumnsIn { at: usize, count: usize },
    ColumnsOut(Vec<usize>),
}

/// An edit made in a table.
#[derive(Clone, Debug)]
pub(crate) struct TableStep {
    pub changes: Vec<Change>,
    pub moved: Vec<Moved>,
    pub before: grid::Sel,
    pub after: grid::Sel,
}

#[derive(Debug)]
pub(crate) enum What {
    /// At byte `at`, `old` became `new`.
    Text {
        at: usize,
        old: String,
        new: String,
    },
    Table(TableStep),
}

/// One change.
#[derive(Debug)]
pub(crate) struct Step {
    pub what: What,
    before: Sel,
    after: Sel,
    time: f64,
    /// A letter or so, typed or deleted: the next one may join it.
    small: bool,
}

impl Step {
    pub fn size(&self) -> usize {
        match &self.what {
            What::Text { old, new, .. } => old.len() + new.len(),
            What::Table(s) => s.changes.iter().map(Change::size).sum(),
        }
    }

    /// Takes it back from `text`, or puts it in again.
    pub fn apply(&self, text: &mut String, redo: bool) {
        match &self.what {
            What::Text { at, old, new } => {
                let (from, to) = if redo { (old, new) } else { (new, old) };
                text.replace_range(*at..*at + from.len(), to);
            }
            What::Table(s) if redo => s.changes.iter().for_each(|c| c.apply(text, false)),
            What::Table(s) => s.changes.iter().rev().for_each(|c| c.apply(text, true)),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct History {
    past: Vec<Step>,
    future: Vec<Step>,
    /// The text and selection as last seen.
    last: Option<Text>,
    sel: Sel,
}

/// How many bytes two texts have in common from the start (`back`: from the
/// end), a block at a time first.
fn common(a: &[u8], b: &[u8], back: bool) -> usize {
    const BLOCK: usize = 4096;
    let most = a.len().min(b.len());
    let part = |x: &'_ [u8], from: usize, n: usize| -> std::ops::Range<usize> {
        if back {
            x.len() - from - n..x.len() - from
        } else {
            from..from + n
        }
    };
    let mut n = 0;
    while n + BLOCK <= most && a[part(a, n, BLOCK)] == b[part(b, n, BLOCK)] {
        n += BLOCK;
    }
    while n < most && a[part(a, n, 1)] == b[part(b, n, 1)] {
        n += 1;
    }
    n
}

impl History {
    /// Takes note of the text as it is now. Whether it changed.
    pub(crate) fn note(&mut self, text: &Text, sel: Sel, now: f64) -> bool {
        let Some(last) = &self.last else {
            self.last = Some(text.clone());
            self.sel = sel;
            return false;
        };
        if last == text {
            // (Next time it's known at once.)
            self.last = Some(text.clone());
            if sel != self.sel {
                self.sel = sel;
                if let Some(s) = self.past.last_mut() {
                    s.small = false;
                }
            }
            return false;
        }
        let same = common(last.as_bytes(), text.as_bytes(), false);
        let start = (0..=same)
            .rev()
            .find(|i| last.is_char_boundary(*i) && text.is_char_boundary(*i))
            .unwrap_or(0);
        let tail = common(&last.as_bytes()[start..], &text.as_bytes()[start..], true);
        let tail = (0..=tail)
            .rev()
            .find(|i| last.is_char_boundary(last.len() - i) && text.is_char_boundary(text.len() - i))
            .unwrap_or(0);
        let old = &last[start..last.len() - tail];
        let new = &text[start..text.len() - tail];
        let few = |s: &str| s.len() <= 12 && s.chars().count() <= 3 && !s.contains('\n');
        let small = few(old) && few(new) && (old.is_empty() || new.is_empty());

        let joins = small
            && self
                .past
                .last_mut()
                .filter(|s| s.small && now - s.time < PAUSE)
                .is_some_and(|s| {
                    let What::Text { at, old: had, new: has } = &mut s.what else {
                        return false;
                    };
                    if old.is_empty() && had.is_empty() && start == *at + has.len() {
                        // A word at a time.
                        if has.ends_with(char::is_whitespace) && !new.starts_with(char::is_whitespace) {
                            return false;
                        }
                        has.push_str(new);
                    } else if new.is_empty() && has.is_empty() && start + old.len() == *at {
                        had.insert_str(0, old);
                        *at = start;
                    } else if new.is_empty() && has.is_empty() && start == *at {
                        had.push_str(old);
                    } else {
                        return false;
                    }
                    s.after = sel;
                    s.time = now;
                    true
                });
        if !joins {
            let what = What::Text {
                at: start,
                old: old.to_string(),
                new: new.to_string(),
            };
            self.push(what, sel, now, small, text.len());
        }
        self.future.clear();
        self.last = Some(text.clone());
        self.sel = sel;
        true
    }

    fn push(&mut self, what: What, after: Sel, time: f64, small: bool, len: usize) {
        self.past.push(Step {
            what,
            before: self.sel,
            after,
            time,
            small,
        });
        let mut size: usize = self.past.iter().map(Step::size).sum();
        while self.past.len() > 1 && (size > MOST.max(2 * len) || self.past.len() > STEPS) {
            size -= self.past.remove(0).size();
        }
    }

    /// Lets go of the text before it's changed: it needn't be copied then.
    pub(crate) fn release(&mut self) {
        self.last = None;
    }

    /// An edit made in a table, which left `text`.
    pub(crate) fn table(&mut self, step: TableStep, text: &Text, now: f64) {
        self.push(What::Table(step), self.sel, now, false, text.len());
        self.future.clear();
        self.last = Some(text.clone());
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.past.is_empty() && self.future.is_empty()
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// The step to take back or put in again from `text` (as last noted),
    /// for a table to do; `put` it back after.
    pub(crate) fn take(&mut self, text: &Text, redo: bool) -> Option<Step> {
        if self.last.as_ref().is_some_and(|l| l != text) {
            return None;
        }
        let mut s = if redo { self.future.pop() } else { self.past.pop() }?;
        s.small = false;
        self.last = None;
        Some(s)
    }

    pub(crate) fn put(&mut self, step: Step, text: &Text, redo: bool) {
        self.sel = if redo { step.after } else { step.before };
        self.last = Some(text.clone());
        if redo { &mut self.past } else { &mut self.future }.push(step);
    }

    /// Takes the last change back from `text` (as last noted), or puts it
    /// in again (`redo`). What to select then.
    pub(crate) fn step(&mut self, text: &mut Text, redo: bool) -> Option<Sel> {
        let s = self.take(text, redo)?;
        s.apply(text, redo);
        self.put(s, text, redo);
        Some(self.sel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_words_and_single_edits() {
        let mut h = History::default();
        let mut t = Text::default();
        h.note(&t, (0, 0), 0.0);
        let mut now = 0.0;
        for c in "één two".chars() {
            t.push(c);
            now += 0.1;
            let n = t.chars().count();
            assert!(h.note(&t, (n, n), now));
        }
        // A whole-text change is one step, with where the cursor was.
        t = t.replace("two", "**two**\nx").into();
        h.note(&t, (6, 9), now);
        assert_eq!(h.step(&mut t, false), Some((7, 7)));
        assert_eq!(t, "één two");
        assert_eq!(h.step(&mut t, false), Some((4, 4)));
        assert_eq!(t, "één ");
        h.step(&mut t, false);
        assert_eq!((t.as_str(), h.can_undo(), h.can_redo()), ("", false, true));
        assert_eq!(h.step(&mut t, false), None);
        for _ in 0..3 {
            h.step(&mut t, true);
        }
        assert_eq!(t, "één **two**\nx");
        assert!(!h.can_redo());
        // Backspaces join; something new typed ends what could be redone.
        for _ in 0..3 {
            t.pop();
            now += 0.1;
            let n = t.chars().count();
            h.note(&t, (n, n), now);
        }
        h.step(&mut t, false);
        assert!(h.can_redo());
        t.push('!');
        h.note(&t, (1, 1), now);
        assert!(!h.can_redo());
    }
}
