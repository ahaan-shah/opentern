//! A file's undo and redo. Ours and not the text field's: it keeps what the
//! editor changes itself (a list's next item, bold, a picture put in or made
//! wider, Replace all) and what the agent wrote as steps of their own, it's
//! there for the buttons and with nothing focused, and moving the cursor is
//! no step.

/// Where the selection starts and ends (characters).
type Sel = (usize, usize);

/// Typing goes on in the same step for this long (seconds).
const PAUSE: f64 = 1.5;
/// What's kept, in bytes of changed text, and in steps.
const MOST: usize = 24_000_000;
const STEPS: usize = 2_000;

/// One change: at byte `at`, `old` became `new`.
#[derive(Debug)]
struct Step {
    at: usize,
    old: String,
    new: String,
    before: Sel,
    after: Sel,
    time: f64,
    /// A letter or so, typed or deleted: the next one may join it.
    small: bool,
}

#[derive(Debug, Default)]
pub(crate) struct History {
    past: Vec<Step>,
    future: Vec<Step>,
    /// The text and selection as last seen.
    last: Option<String>,
    sel: Sel,
}

impl History {
    /// Takes note of the text as it is now. Whether it changed.
    pub(crate) fn note(&mut self, text: &str, sel: Sel, now: f64) -> bool {
        let Some(last) = &self.last else {
            self.last = Some(text.to_string());
            self.sel = sel;
            return false;
        };
        if last == text {
            if sel != self.sel {
                self.sel = sel;
                if let Some(s) = self.past.last_mut() {
                    s.small = false;
                }
            }
            return false;
        }
        let same = last.bytes().zip(text.bytes()).take_while(|(a, b)| a == b).count();
        let start = (0..=same)
            .rev()
            .find(|i| last.is_char_boundary(*i) && text.is_char_boundary(*i))
            .unwrap_or(0);
        let most = (last.len() - start).min(text.len() - start);
        let tail = last.bytes().rev().zip(text.bytes().rev());
        let tail = tail.take(most).take_while(|(a, b)| a == b).count();
        let tail = (0..=tail)
            .rev()
            .find(|i| last.is_char_boundary(last.len() - i) && text.is_char_boundary(text.len() - i))
            .unwrap_or(0);
        let old = &last[start..last.len() - tail];
        let new = &text[start..text.len() - tail];
        let few = |s: &str| s.chars().count() <= 3 && !s.contains('\n');
        let small = few(old) && few(new) && (old.is_empty() || new.is_empty());

        let joins = small
            && self
                .past
                .last_mut()
                .filter(|s| s.small && now - s.time < PAUSE)
                .is_some_and(|s| {
                    if old.is_empty() && s.old.is_empty() && start == s.at + s.new.len() {
                        // A word at a time.
                        if s.new.ends_with(char::is_whitespace) && !new.starts_with(char::is_whitespace) {
                            return false;
                        }
                        s.new.push_str(new);
                    } else if new.is_empty() && s.new.is_empty() && start + old.len() == s.at {
                        s.old.insert_str(0, old);
                        s.at = start;
                    } else if new.is_empty() && s.new.is_empty() && start == s.at {
                        s.old.push_str(old);
                    } else {
                        return false;
                    }
                    s.after = sel;
                    s.time = now;
                    true
                });
        if !joins {
            self.past.push(Step {
                at: start,
                old: old.to_string(),
                new: new.to_string(),
                before: self.sel,
                after: sel,
                time: now,
                small,
            });
            let mut size: usize = self.past.iter().map(|s| s.old.len() + s.new.len()).sum();
            while self.past.len() > 1 && (size > MOST || self.past.len() > STEPS) {
                let s = self.past.remove(0);
                size -= s.old.len() + s.new.len();
            }
        }
        self.future.clear();
        self.last = Some(text.to_string());
        self.sel = sel;
        true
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

    /// Takes the last change back from `text` (as last noted), or puts it
    /// in again (`redo`). What to select then.
    pub(crate) fn step(&mut self, text: &mut String, redo: bool) -> Option<Sel> {
        if self.last.as_deref() != Some(text.as_str()) {
            return None;
        }
        let mut s = if redo { self.future.pop() } else { self.past.pop() }?;
        s.small = false;
        let (from, to, sel) = match redo {
            true => (&s.old, &s.new, s.after),
            false => (&s.new, &s.old, s.before),
        };
        text.replace_range(s.at..s.at + from.len(), to);
        self.last = Some(text.clone());
        self.sel = sel;
        if redo { &mut self.past } else { &mut self.future }.push(s);
        Some(sel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_words_and_single_edits() {
        let mut h = History::default();
        let mut t = String::new();
        h.note(&t, (0, 0), 0.0);
        let mut now = 0.0;
        for c in "één two".chars() {
            t.push(c);
            now += 0.1;
            let n = t.chars().count();
            assert!(h.note(&t, (n, n), now));
        }
        // A whole-text change is one step, with where the cursor was.
        t = t.replace("two", "**two**\nx");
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
