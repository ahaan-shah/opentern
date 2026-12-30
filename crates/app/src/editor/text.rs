//! An open file's text. Copies share it until one changes, so what's saved,
//! what undo last saw and what a thread reads cost nothing more; and it
//! knows whether it changed without being read again (a table of a million
//! rows was compared several times a frame).

use egui::text::CharIndex;
use std::ops::{Deref, DerefMut, Range};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Debug)]
pub struct Text {
    s: Arc<String>,
    /// The same number, the same text (not the other way round).
    rev: u64,
}

fn next() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(1);
    LAST.fetch_add(1, Ordering::Relaxed)
}

impl Text {
    pub fn rev(&self) -> u64 {
        self.rev
    }
}

impl Default for Text {
    fn default() -> Text {
        String::new().into()
    }
}

impl From<String> for Text {
    fn from(s: String) -> Text {
        Text {
            s: Arc::new(s),
            rev: next(),
        }
    }
}

impl From<&str> for Text {
    fn from(s: &str) -> Text {
        s.to_string().into()
    }
}

impl Deref for Text {
    type Target = String;

    fn deref(&self) -> &String {
        &self.s
    }
}

/// To change it: a text of its own from here on.
impl DerefMut for Text {
    fn deref_mut(&mut self) -> &mut String {
        self.rev = next();
        Arc::make_mut(&mut self.s)
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Text) -> bool {
        self.rev == other.rev || Arc::ptr_eq(&self.s, &other.s) || self.s == other.s
    }
}

impl std::fmt::Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.s)
    }
}

impl PartialEq<Text> for String {
    fn eq(&self, other: &Text) -> bool {
        *self == *other.s
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.s.as_str() == other
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.s.as_str() == *other
    }
}

impl PartialEq<String> for Text {
    fn eq(&self, other: &String) -> bool {
        *self.s == *other
    }
}

/// Only what's typed changes it: a text field asks for its text every frame.
impl egui::TextBuffer for Text {
    fn is_mutable(&self) -> bool {
        true
    }

    fn as_str(&self) -> &str {
        &self.s
    }

    fn insert_text(&mut self, text: &str, at: CharIndex) -> usize {
        match text {
            "" => 0,
            _ => egui::TextBuffer::insert_text(&mut **self, text, at),
        }
    }

    fn delete_char_range(&mut self, range: Range<CharIndex>) {
        if range.start < range.end {
            egui::TextBuffer::delete_char_range(&mut **self, range);
        }
    }

    fn type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<Text>()
    }
}
