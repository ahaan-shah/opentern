//! Markdown notes in the Editor, with live preview (as Obsidian's): the
//! text being written is the rendered page. Headings, lists, links,
//! tables and pictures show as they'll read, and the markup of a piece
//! shows only while the cursor is in it.
//!
//! It's one text field over the file's own text, so selecting, copying,
//! undo and Find work as in code. [`Page::read`] finds each piece of
//! Markdown and where it is; [`lay`] lays the lines out one by one, markup
//! that's hidden in a font too small to see (the field needs every
//! character), and puts them under each other with their indents and gaps;
//! what isn't text (bullets, boxes, tables, pictures) is painted over the
//! room left for it.

use super::{App, CodeColors, code_colors, highlight_cached};
use crate::i18n::{msg, nt};
use crate::icons::ph;
use crate::keys::Ed;
use crate::scripting::Lang;
use crate::theme::{self, Theme};
use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use egui::{
    Align2, Color32, CornerRadius, FontId, Galley, Id, Key, Modifiers, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2,
};
use pulldown_cmark::{Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

const SIZE: f32 = 14.5;
const LINE: f32 = 23.0;
/// Headings' sizes, # to ######, and the room above them.
const HEAD: [f32; 6] = [27.0, 22.5, 19.0, 17.0, 15.5, 14.5];
const HEAD_GAP: [f32; 6] = [14.0, 12.0, 9.0, 6.0, 4.0, 4.0];
/// How far above a row's middle its small letters' middle is.
const RISE: f32 = 2.0;
/// A readable measure, centred in a wide editor.
const MEASURE: f32 = 760.0;
/// A list level's and a quote level's indent, and a code block's padding.
const LIST: f32 = 24.0;
const QUOTE: f32 = 18.0;
const CODE_PAD: f32 = 14.0;
const CELL: Vec2 = vec2(12.0, 7.0);
/// Room beside inline code, and above and below a callout.
const WASH: f32 = 3.0;
const CALLOUT: f32 = 9.0;

// What a byte of the text is (`Page::style`); headings' level is in the low
// three bits.
const HEADING: u16 = 0b111;
const BOLD: u16 = 1 << 3;
const ITALIC: u16 = 1 << 4;
const STRIKE: u16 = 1 << 5;
const CODE: u16 = 1 << 6;
const LINK: u16 = 1 << 7;
const LIT: u16 = 1 << 8;
const DIM: u16 = 1 << 9;
const MONO: u16 = 1 << 10;
/// A task that's done.
const DONE: u16 = 1 << 11;
/// Part of what's read, not markup.
const TEXT: u16 = 1 << 12;

/// Markup, hidden unless the selection touches `near`.
#[derive(Debug, Clone, PartialEq)]
struct Mark {
    at: Range<usize>,
    near: Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
struct Link {
    at: Range<usize>,
    /// What's read of it.
    text: Range<usize>,
    to: String,
}

#[derive(Debug, Clone, PartialEq)]
struct Pic {
    at: Range<usize>,
    to: String,
    /// `![name|300](…)`: this wide.
    wide: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Kind {
    #[default]
    Text,
    /// A code block's ``` line, and a line inside one.
    Fence(usize),
    Code(usize),
    Table(usize),
    Rule,
}

#[derive(Debug, Clone, Default)]
struct Line {
    at: Range<usize>,
    kind: Kind,
    quote: u8,
    /// How many lists it's in, and its own marker ("- ", "12. ") if it
    /// starts an item.
    depth: u8,
    marker: Option<Range<usize>>,
    /// Leading spaces its indent stands for.
    cut: usize,
}

#[derive(Debug, Clone)]
struct Block {
    lines: Range<usize>,
    at: Range<usize>,
    lang: String,
}

#[derive(Debug, Clone)]
struct Table {
    lines: Range<usize>,
    at: Range<usize>,
    align: Vec<Alignment>,
    /// (line, its cells).
    rows: Vec<(usize, Vec<Range<usize>>)>,
}

/// A note's Markdown: what each piece is, and where. Places are bytes.
#[derive(Debug, Default)]
pub(crate) struct Page {
    style: Vec<u16>,
    marks: Vec<Mark>,
    /// Bold, italic and struck text: which, all of it, and how long the
    /// marks at its ends are.
    spans: Vec<(u16, Range<usize>, usize)>,
    links: Vec<Link>,
    pics: Vec<Pic>,
    /// Task boxes: the "[ ]", and whether it's ticked.
    tasks: Vec<(Range<usize>, bool)>,
    bullets: Vec<usize>,
    lines: Vec<Line>,
    /// Inline code, and lit text (true): their washes are painted under.
    washes: Vec<(Range<usize>, bool)>,
    codes: Vec<Block>,
    tables: Vec<Table>,
    /// GitHub's "[!NOTE]" quotes: their lines, and which.
    callouts: Vec<(Range<usize>, BlockQuoteKind, Range<usize>)>,
    /// Each byte's character, and each character's byte.
    chars: Vec<u32>,
    bytes: Vec<u32>,
}

fn level(h: HeadingLevel) -> u16 {
    match h {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Web addresses in plain text.
fn web_links(text: &str) -> Vec<Range<usize>> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"https?://[^\s<>]+[^\s<>.,;:!?)\]}'\x22*_~]").expect("a pattern"));
    re.find_iter(text).map(|m| m.range()).collect()
}

/// `==lit==`.
fn lit_spans(text: &str) -> Vec<Range<usize>> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"==[^=\s](?:[^=\n]*[^=\s])?==").expect("a pattern"));
    re.find_iter(text).map(|m| m.range()).collect()
}

impl Page {
    /// Reads `text`. `scripts`: files whose names are links.
    pub(crate) fn read(text: &str, scripts: &[String]) -> Page {
        let mut p = Page {
            style: vec![0; text.len()],
            ..Page::default()
        };
        p.chars = Vec::with_capacity(text.len() + 1);
        for (n, (i, c)) in text.char_indices().enumerate() {
            p.bytes.push(i as u32);
            for _ in 0..c.len_utf8() {
                p.chars.push(n as u32);
            }
        }
        p.chars.push(p.bytes.len() as u32);
        p.bytes.push(text.len() as u32);
        let mut at = 0;
        for l in text.split('\n') {
            p.lines.push(Line {
                at: at..at + l.len(),
                ..Line::default()
            });
            at += l.len() + 1;
        }

        let options = Options::ENABLE_TABLES
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_GFM
            | Options::ENABLE_WIKILINKS
            | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
        // Links and pictures being read: (whole, where, what's inside it so
        // far, a picture).
        type Open = (Range<usize>, String, Option<Range<usize>>, bool);
        let mut open: Vec<Open> = Vec::new();
        for (ev, r) in Parser::new_ext(text, options).into_offset_iter() {
            let r = r.start..r.start + text[r.clone()].trim_end().len();
            let mut inside = |r: &Range<usize>| {
                if let Some((_, _, t, _)) = open.last_mut() {
                    *t = Some(t.as_ref().map_or(r.clone(), |t| t.start.min(r.start)..t.end.max(r.end)));
                }
            };
            match ev {
                Event::Start(tag) => {
                    if !matches!(tag, Tag::Link { .. } | Tag::Image { .. }) {
                        inside(&r);
                    }
                    match tag {
                        Tag::Link {
                            dest_url, link_type, ..
                        } => {
                            inside(&r);
                            let to = match link_type {
                                LinkType::Email => format!("mailto:{dest_url}"),
                                _ => dest_url.to_string(),
                            };
                            open.push((r, to, None, false));
                        }
                        Tag::Image { dest_url, .. } => {
                            inside(&r);
                            open.push((r, dest_url.to_string(), None, true));
                        }
                        tag => p.start(text, tag, r),
                    }
                }
                Event::End(pulldown_cmark::TagEnd::Link | pulldown_cmark::TagEnd::Image) => {
                    let Some((at, to, t, pic)) = open.pop() else { continue };
                    p.link(text, at, to, t, pic);
                }
                Event::End(_) => {}
                Event::Text(_) => {
                    inside(&r);
                    p.add(&r, TEXT);
                    if open.is_empty() && p.style.get(r.start).is_some_and(|s| s & MONO == 0) {
                        p.words(text, &r, scripts);
                    }
                }
                Event::Code(_) => {
                    inside(&r);
                    let n = text[r.clone()].bytes().take_while(|b| *b == b'`').count();
                    let code = r.start + n..r.end.saturating_sub(n).max(r.start + n);
                    p.add(&code, CODE | TEXT);
                    p.washes.push((code.clone(), false));
                    if open.is_empty()
                        && let Some(f) = crate::claude::script_link(&text[code.clone()], scripts)
                    {
                        p.add(&code, LINK);
                        p.links.push(Link {
                            at: code.clone(),
                            text: code.clone(),
                            to: f,
                        });
                    }
                    p.ends(&r, n);
                }
                Event::Html(_) | Event::InlineHtml(_) => p.add(&r, DIM | TEXT),
                Event::FootnoteReference(_) => p.add(&r, LINK | TEXT),
                Event::Rule => {
                    let l = p.line_of(r.start);
                    p.lines[l].kind = Kind::Rule;
                }
                Event::TaskListMarker(on) => {
                    let l = p.line_of(r.start);
                    if on {
                        let rest = (r.end + 1).min(p.lines[l].at.end)..p.lines[l].at.end;
                        p.add(&rest, DONE);
                    }
                    // The box stands for the bullet too.
                    if let Some(m) = p.lines[l].marker.as_mut() {
                        let dash = m.start..r.start;
                        let to = text[r.end..].len() - text[r.end..].trim_start_matches(' ').len();
                        m.end = r.end + to;
                        let near = m.start..r.end;
                        p.bullets.retain(|b| *b != dash.start);
                        p.marks.retain(|k| k.at.start != dash.start);
                        p.marks.push(Mark { at: dash, near });
                    }
                    p.tasks.push((r, on));
                }
                _ => {}
            }
        }

        // Lit text, and backslashes that only keep a character as it is.
        for r in lit_spans(text) {
            if p.style[r.clone()].iter().all(|s| s & (CODE | MONO) == 0) {
                p.add(&(r.start + 2..r.end - 2), LIT);
                p.washes.push((r.start + 2..r.end - 2, true));
                p.ends(&r, 2);
            }
        }
        let b = text.as_bytes();
        for i in 0..b.len().saturating_sub(1) {
            if b[i] == b'\\' && b[i + 1].is_ascii_punctuation() && p.style[i] & (TEXT | MONO) == 0 {
                p.mark(i..i + 1, i..i + 2);
            }
        }
        p.marks.sort_by_key(|m| m.at.start);
        p.pics.sort_by_key(|x| x.at.start);
        p
    }

    fn add(&mut self, r: &Range<usize>, what: u16) {
        for s in &mut self.style[r.clone()] {
            *s |= what;
        }
    }

    fn mark(&mut self, at: Range<usize>, near: Range<usize>) {
        if !at.is_empty() {
            self.marks.push(Mark { at, near });
        }
    }

    /// Markup `n` long at both ends of `r`.
    fn ends(&mut self, r: &Range<usize>, n: usize) {
        if r.len() >= 2 * n {
            self.mark(r.start..r.start + n, r.clone());
            self.mark(r.end - n..r.end, r.clone());
        }
    }

    fn line_of(&self, b: usize) -> usize {
        self.lines.partition_point(|l| l.at.start <= b).saturating_sub(1)
    }

    /// The lines `r` is on.
    fn lines_of(&self, r: &Range<usize>) -> Range<usize> {
        self.line_of(r.start)..self.line_of(r.end) + 1
    }

    fn start(&mut self, text: &str, tag: Tag, r: Range<usize>) {
        let t = &text[r.clone()];
        match tag {
            Tag::Heading { level: h, .. } => {
                if t.starts_with('#') {
                    // To the line's end, spaces too: one just typed is
                    // still the heading's.
                    let r = r.start..self.lines[self.line_of(r.start)].at.end;
                    let t = &text[r.clone()];
                    self.add(&r, level(h));
                    let n = t.len() - t.trim_start_matches('#').trim_start().len();
                    self.mark(r.start..r.start + n, r.clone());
                    return;
                }
                self.add(&r, level(h));
                if let Some(k) = t.rfind('\n') {
                    // Underlined with === or ---.
                    self.mark(r.start + k + 1..r.end, r.clone());
                }
            }
            Tag::Strong => {
                self.add(&r, BOLD);
                self.ends(&r, 2);
                self.spans.push((BOLD, r, 2));
            }
            Tag::Emphasis => {
                self.add(&r, ITALIC);
                self.ends(&r, 1);
                self.spans.push((ITALIC, r, 1));
            }
            Tag::Strikethrough => {
                self.add(&r, STRIKE);
                let n = if t.starts_with("~~") { 2 } else { 1 };
                self.ends(&r, n);
                self.spans.push((STRIKE, r, n));
            }
            Tag::BlockQuote(kind) => {
                let lines = self.lines_of(&r);
                for l in lines.clone() {
                    let line = &mut self.lines[l];
                    let s = &text[line.at.clone()];
                    // This level's ">", after the ones before it.
                    let mut k = 0;
                    for _ in 0..=line.quote {
                        let rest = &s[k..];
                        let lead = rest.len() - rest.trim_start().len();
                        if !rest[lead..].starts_with('>') {
                            break;
                        }
                        k += lead + 1;
                    }
                    k += s[k..].starts_with(' ') as usize;
                    line.quote += 1;
                    let at = line.at.start..line.at.start + k;
                    if k > 0 {
                        self.marks.retain(|m| m.at.start != at.start || m.at.end > at.end);
                        self.mark(at.clone(), at);
                    }
                }
                if let Some(kind) = kind
                    && let Some(i) = t.find("[!")
                    && let Some(j) = t[i..].find(']')
                {
                    let (a, b) = (r.start + i, r.start + i + j + 1);
                    self.add(&(a..b), BOLD);
                    self.mark(a..a + 2, a..b);
                    self.mark(b - 1..b, a..b);
                    self.callouts.push((lines, kind, a..b));
                }
            }
            Tag::CodeBlock(kind) => {
                let lines = self.lines_of(&r);
                let k = self.codes.len();
                let (lang, fenced) = match &kind {
                    CodeBlockKind::Fenced(l) => (l.split([' ', ',']).next().unwrap_or("").to_string(), true),
                    CodeBlockKind::Indented => (String::new(), false),
                };
                for l in lines.clone() {
                    let at = self.lines[l].at.clone();
                    self.add(&at, MONO);
                    let s = text[at].trim_start_matches([' ', '>']);
                    let closes = l + 1 == lines.end && (s.starts_with("```") || s.starts_with("~~~"));
                    self.lines[l].kind = if fenced && (l == lines.start || closes) {
                        Kind::Fence(k)
                    } else {
                        Kind::Code(k)
                    };
                }
                self.codes.push(Block { lines, at: r, lang });
            }
            Tag::Item => {
                let lines = self.lines_of(&r);
                let n = t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len() + 1;
                let gap = t[n.min(t.len())..].len() - t[n.min(t.len())..].trim_start_matches(' ').len();
                let marker = r.start..(r.start + n + gap).min(r.end.max(r.start + n));
                let column = marker.end - self.lines[lines.start].at.start;
                for l in lines.clone() {
                    let line = &mut self.lines[l];
                    line.depth += 1;
                    let s = &text[line.at.clone()];
                    let lead = s.len() - s.trim_start_matches(' ').len();
                    line.cut = lead.min(column);
                }
                self.lines[lines.start].marker = Some(marker.clone());
                if n == 1 {
                    self.bullets.push(marker.start);
                }
            }
            Tag::Table(align) => {
                let lines = self.lines_of(&r);
                let k = self.tables.len();
                for l in lines.clone() {
                    self.lines[l].kind = Kind::Table(k);
                }
                self.tables.push(Table {
                    lines,
                    at: r,
                    align,
                    rows: Vec::new(),
                });
            }
            Tag::TableHead | Tag::TableRow => {
                let l = self.line_of(r.start);
                if let Some(tb) = self.tables.last_mut() {
                    tb.rows.push((l, Vec::new()));
                }
            }
            Tag::TableCell => {
                if let Some((_, cells)) = self.tables.last_mut().and_then(|tb| tb.rows.last_mut()) {
                    // Without the space around it.
                    let lead = t.len() - t.trim_start().len();
                    cells.push(r.start + lead..r.end);
                }
            }
            Tag::MetadataBlock(_) => {
                for l in self.lines_of(&r) {
                    let at = self.lines[l].at.clone();
                    self.add(&at, DIM | MONO);
                }
            }
            Tag::HtmlBlock => self.add(&r, DIM),
            _ => {}
        }
    }

    fn link(&mut self, text: &str, at: Range<usize>, to: String, t: Option<Range<usize>>, pic: bool) {
        if pic {
            // Its name, "chart|300" for a width.
            let name = t.map(|t| &text[t]).unwrap_or_default();
            let wide = name.rsplit_once('|').map_or(name, |(_, w)| w);
            let wide = wide.split('x').next().and_then(|w| w.trim().parse::<f32>().ok());
            self.pics.push(Pic {
                at: at.clone(),
                to: to.clone(),
                wide: wide.filter(|w| *w >= 8.0),
            });
            // One on the web isn't fetched: a link to it.
            if !web(&to) {
                return;
            }
        }
        let Some(inner) = self.read_part(text, &at) else {
            self.add(&at, LINK);
            return;
        };
        self.add(&inner, LINK);
        self.mark(at.start..inner.start, at.clone());
        self.mark(inner.end..at.end, at.clone());
        self.links.push(Link { at, text: inner, to });
    }

    /// What's read of a link: "text" of `[text](to)`, `[[to|text]]` or
    /// `<to>`; `None` when there's nothing to read.
    fn read_part(&self, text: &str, at: &Range<usize>) -> Option<Range<usize>> {
        let first = (at.clone()).find(|i| self.style[*i] & TEXT != 0)?;
        let last = (at.clone()).rev().find(|i| self.style[*i] & TEXT != 0)?;
        // Bold and the like around it stays inside.
        let (mut a, mut b) = (first, last + 1);
        for m in &self.marks {
            if m.near.start >= at.start && m.near.end <= at.end {
                a = a.min(m.at.start);
                b = b.max(m.at.end);
            }
        }
        text.get(a..b).filter(|s| !s.is_empty())?;
        Some(a..b)
    }

    /// Web addresses and scripts' names in plain text.
    fn words(&mut self, text: &str, r: &Range<usize>, scripts: &[String]) {
        let t = &text[r.clone()];
        let mut found: Vec<(Range<usize>, String)> = web_links(t)
            .into_iter()
            .map(|u| (u.clone(), t[u].to_string()))
            .collect();
        if t.contains('.') {
            let mut at = 0;
            for word in t.split_inclusive(char::is_whitespace) {
                let w = word.trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '-' | '/'));
                let from = at + (w.as_ptr() as usize - word.as_ptr() as usize);
                at += word.len();
                let known = found.iter().any(|(f, _)| f.contains(&from));
                if !known && let Some(f) = crate::claude::script_link(w, scripts) {
                    found.push((from..from + w.len(), f));
                }
            }
        }
        for (u, to) in found {
            let at = r.start + u.start..r.start + u.end;
            self.add(&at, LINK);
            self.links.push(Link {
                at: at.clone(),
                text: at,
                to,
            });
        }
    }

    fn char_of(&self, b: usize) -> usize {
        self.chars.get(b).or(self.chars.last()).map_or(0, |c| *c as usize)
    }

    fn byte_of(&self, c: usize) -> usize {
        self.bytes.get(c).or(self.bytes.last()).map_or(0, |b| *b as usize)
    }
}

/// A network path (`\\server\share`, or with slashes), as Windows reads it.
fn on_the_network(p: &Path) -> bool {
    let p = p.to_string_lossy().replace('\\', "/");
    p.starts_with("//")
}

fn web(to: &str) -> bool {
    let to = to.to_ascii_lowercase();
    to.starts_with("https://") || to.starts_with("http://")
}

/// Whether the selection (bytes) is in `r` or at its edge.
fn touches(sel: Option<(usize, usize)>, r: &Range<usize>) -> bool {
    sel.is_some_and(|(a, b)| a <= r.end && b >= r.start)
}

/// How things look, for a frame.
struct Ink<'a> {
    t: &'a Theme,
    c: CodeColors,
}

impl Ink<'_> {
    fn format(&self, s: u16, size: f32, line: f32) -> TextFormat {
        let c = &self.c;
        let h = (s & HEADING) as usize;
        let (size, line) = match h {
            0 => (size, line),
            h => (HEAD[h - 1], (HEAD[h - 1] * 1.4).round()),
        };
        let code = s & (CODE | MONO) != 0;
        let font = if code {
            FontId::monospace(size * 0.92)
        } else if h > 0 || s & BOLD != 0 {
            theme::semibold(size)
        } else {
            theme::regular(size)
        };
        let mut f = TextFormat {
            font_id: font,
            color: if s & MONO != 0 { c.text } else { self.t.text },
            italics: s & ITALIC != 0,
            line_height: Some(line),
            ..TextFormat::default()
        };
        if s & CODE != 0 {
            f.color = c.number;
            f.background = self.t.text.gamma_multiply(0.07);
            f.expand_bg = 2.0;
        }
        if s & LIT != 0 {
            f.background = self.t.warn.gamma_multiply(0.28);
        }
        if s & LINK != 0 {
            f.color = self.t.accent;
        }
        if s & DIM != 0 {
            f.color = c.dim;
        }
        if s & DONE != 0 {
            f.color = c.dim;
        }
        if s & (STRIKE | DONE) != 0 {
            f.strikethrough = Stroke::new(1.0, f.color);
        }
        f
    }

    /// Markup while it shows.
    fn markup(&self, s: u16, size: f32, line: f32) -> TextFormat {
        TextFormat {
            color: self.c.dim,
            background: Color32::TRANSPARENT,
            strikethrough: Stroke::NONE,
            ..self.format(s & !(LINK | DONE), size, line)
        }
    }
}

/// Text that takes no room, on a row `line` high.
fn unseen(line: f32) -> TextFormat {
    TextFormat {
        font_id: FontId::proportional(0.01),
        color: Color32::TRANSPARENT,
        line_height: Some(line),
        ..TextFormat::default()
    }
}

/// A table laid out: its columns, and each row's top, height and cells.
#[derive(Clone)]
struct Grid {
    widths: Vec<f32>,
    rows: Vec<(f32, Vec<Arc<Galley>>)>,
}

/// A note laid out.
pub(crate) struct Laid {
    pub galley: Arc<Galley>,
    /// Each line's rows in the galley.
    rows: Vec<Range<usize>>,
    grids: Vec<Option<Grid>>,
    /// Pictures that show: which, how big, and whether below the line (its
    /// markup is showing) or in place of it.
    pics: Vec<(usize, Vec2, bool)>,
    width: f32,
    /// Each line on its own, and the room round it (`lay`'s `places`).
    lines: Vec<(Arc<Galley>, Place)>,
    /// Only some lines are wrapped at this width: the others, out of sight,
    /// are as they were at another.
    partly: bool,
}

/// The room above a line and below it, and its rows' indents (the first
/// one's, the others').
type Place = (f32, f32, f32, f32);

/// What a page was laid out from: the same, and it's the same layout.
#[derive(Clone, PartialEq)]
struct LaidFrom {
    /// (Which `Page` it is, kept alive in `Kept`.)
    page: usize,
    sel: Option<(usize, usize)>,
    width: f32,
    pics: Vec<Option<Vec2>>,
    /// The picture being sized.
    sizing: Option<(usize, f32)>,
    theme: Theme,
    ppp: f32,
}

/// The last layouts (a panel folded and opened again needs both of its
/// widths). They're good while egui has the same fonts (`theme::fonts_made`).
#[derive(Default)]
struct Kept {
    all: Vec<(LaidFrom, Arc<Page>, Arc<Laid>)>,
    fonts: u64,
    /// How many were made, for tests: a page takes long.
    #[cfg(test)]
    made: usize,
    /// How many of a few lines only.
    #[cfg(test)]
    parts: usize,
}

impl Kept {
    /// `sight`: the lines that are enough for now (with the rest from the
    /// last layout, if that was of the same page).
    fn get(
        &mut self,
        ui: &Ui,
        from: LaidFrom,
        page: &Arc<Page>,
        sight: Option<Range<usize>>,
        make: impl FnOnce(Option<(&Laid, Range<usize>)>) -> Laid,
    ) -> Arc<Laid> {
        let fonts = theme::fonts_made(ui.ctx());
        if self.fonts != fonts {
            self.all.clear();
            self.fonts = fonts;
        }
        if let Some(k) = self.all.iter().position(|(f, ..)| *f == from) {
            let found = self.all.remove(k);
            if sight.is_some() || !found.2.partly {
                let laid = found.2.clone();
                self.all.push(found);
                return laid;
            }
        }
        let last = self.all.last().filter(|(f, ..)| {
            LaidFrom {
                width: from.width,
                ..f.clone()
            } == from
        });
        let last = last.map(|l| l.2.clone());
        let part = last.as_deref().zip(sight);
        #[cfg(test)]
        match part {
            Some(_) => self.parts += 1,
            None => self.made += 1,
        }
        let laid = Arc::new(make(part));
        // (A width it's dragged through isn't come back to.)
        while self.all.len() > 1 {
            self.all.remove(0);
        }
        self.all.push((from, page.clone(), laid.clone()));
        laid
    }
}

/// Where the page is across its panel, and what was at the top of it, while
/// the panel gets wider or narrower.
#[derive(Default)]
struct Column {
    of: String,
    /// The room it will have, and had last, and the margin left of it then.
    to: f32,
    full: f32,
    side: f32,
    /// Those last two as it set off.
    from: (f32, f32),
    /// How far it's scrolled, and what's drawn.
    y: f32,
    drawn: Option<(Arc<Page>, Arc<Laid>)>,
    /// It was on its way last frame.
    moving: bool,
    /// The width it had before, where it was scrolled to then, and to where
    /// the same words are now: there again while it's still there.
    before: Option<(f32, f32, f32)>,
}

/// The room over a page.
const TOP: f32 = 22.0;

impl Column {
    /// The width text wraps at in `full`, and the margin beside it.
    fn at(full: f32) -> (f32, f32) {
        let body = (full - 2.0 * 24.0).clamp(80.0, MEASURE);
        (body, ((full - body) / 2.0).max(24.0))
    }

    /// The width text wraps at, and the margin beside it, in `full` of room
    /// on the way to `to`: even, from wherever it was. True when it just set
    /// off.
    fn go(&mut self, key: &str, full: f32, to: f32) -> (f32, f32, bool) {
        // (The same but for rounding: wrapping it anew for that is dear.)
        let same = |a: f32, b: f32| (a - b).abs() < 0.1;
        let to = if self.of == key && same(self.to, to) {
            self.to
        } else {
            to
        };
        let there = same(full, to);
        let (body, rest) = Column::at(to);
        if self.of != key {
            *self = Column {
                of: key.to_string(),
                to,
                full,
                side: rest,
                from: (full, rest),
                ..Column::default()
            };
        }
        let off = self.to != to;
        if off {
            (self.from, self.to) = ((self.full, self.side), to);
        }
        let (was, side) = self.from;
        let way = to - was;
        let k = if there || way.abs() < 1.0 {
            1.0
        } else {
            ((full - was) / way).clamp(0.0, 1.0)
        };
        (self.full, self.side) = (full, egui::lerp(side..=rest, k));
        (body, self.side, off && !there)
    }

    /// Where to scroll `laid` so the words at the top stay there.
    fn stay(&mut self, laid: &Laid) -> Option<f32> {
        let (_, old) = self.drawn.as_ref()?;
        // (Whole at last at the width it has.)
        let same = old.width == laid.width;
        if (same && !old.partly) || self.y <= TOP {
            return None;
        }
        let back = self.before.filter(|b| b.0 == laid.width && (b.2 - self.y).abs() < 1.0);
        let y = match back {
            Some((_, y, _)) => y,
            None => {
                let top = self.y - TOP;
                let n = old.galley.rows.partition_point(|r| r.max_y() <= top);
                let row = old.galley.rows.get(n)?;
                let c = old.galley.cursor_from_pos(vec2(0.0, row.rect().center().y));
                let now = laid.galley.layout_from_cursor(CCursor {
                    index: c.index,
                    prefer_next_row: true,
                });
                let now = laid.galley.rows.get(now.row)?;
                now.min_y() + (top - row.min_y()).clamp(-LINE, now.size.y) + TOP
            }
        };
        self.before = match self.before {
            Some((w, from, _)) if same => Some((w, from, y)),
            _ => Some((old.width, self.y, y)),
        };
        Some(y)
    }

    /// The lines in sight, and well beyond (wider, more of them are).
    fn sight(&self, high: f32) -> Option<Range<usize>> {
        let (_, old) = self.drawn.as_ref()?;
        let top = self.y - TOP;
        let first = old
            .rows
            .partition_point(|r| r.start < old.galley.rows.len() && old.galley.rows[r.start].max_y() < top - high);
        let last = old.rows.partition_point(|r| {
            r.start < old.galley.rows.len() && old.galley.rows[r.start].min_y() < top + 4.0 * high
        });
        Some(first.saturating_sub(1)..last)
    }
}

/// A run of bytes in one format, after `space`.
type Run = (Range<usize>, f32, TextFormat);

/// The runs of `r` (one line, or a table's cell).
fn runs(page: &Page, ink: &Ink, r: Range<usize>, sel: Option<(usize, usize)>, size: f32, line: f32) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let first = page.marks.partition_point(|m| m.at.start + 4096 < r.start);
    let marks: Vec<&Mark> = page.marks[first..]
        .iter()
        .take_while(|m| m.at.start < r.end)
        .filter(|m| m.at.end > r.start)
        .collect();
    // What a byte is: its style, and whether it's markup (hidden or not).
    let of = |b: usize| {
        let m = marks.iter().filter(|m| m.at.contains(&b));
        let m = m.fold(0u8, |k, m| k.max(if touches(sel, &m.near) { 1 } else { 2 }));
        (page.style[b] & !TEXT, m)
    };
    let mut at = r.start;
    while at < r.end {
        let what = of(at);
        let end = (at + 1..r.end).find(|b| of(*b) != what).unwrap_or(r.end);
        let f = match what.1 {
            0 => ink.format(what.0, size, line),
            1 => ink.markup(what.0, size, line),
            _ => unseen(1.0),
        };
        out.push((at..end, 0.0, f));
        at = end;
    }
    out
}

/// Gives the bytes `r` another look, with `space` before them.
fn restyle(runs: &mut Vec<Run>, r: &Range<usize>, space: f32, f: impl Fn(&TextFormat) -> TextFormat) {
    let mut out = Vec::with_capacity(runs.len() + 2);
    let mut space = space;
    for (at, s, fmt) in runs.drain(..) {
        let (a, b) = (at.start.max(r.start), at.end.min(r.end));
        if a >= b {
            out.push((at, s, fmt));
            continue;
        }
        if at.start < a {
            out.push((at.start..a, s, fmt.clone()));
        }
        out.push((a..b, std::mem::take(&mut space), f(&fmt)));
        if b < at.end {
            out.push((b..at.end, 0.0, fmt));
        }
    }
    *runs = out;
}

fn job(text: &str, r: &Range<usize>, runs: &[Run], wrap: f32, empty: TextFormat) -> LayoutJob {
    let mut j = LayoutJob::default();
    for (at, space, f) in runs {
        j.append(&text[at.clone()], *space, f.clone());
    }
    if r.is_empty() {
        j.append("", 0.0, empty);
    }
    j.wrap.max_width = wrap;
    j.keep_trailing_whitespace = true;
    j
}

/// The language a code block names, for its colours.
fn code_lang(name: &str) -> Option<Lang> {
    Some(match name.to_ascii_lowercase().as_str() {
        "pine" | "pinescript" | "pine-script" => Lang::Pine,
        "py" | "python" | "python3" => Lang::Python,
        "lua" | "luau" => Lang::Luau,
        "js" | "javascript" | "json" => Lang::Js,
        "ts" | "typescript" => Lang::Ts,
        _ => return None,
    })
}

/// Columns for a table `avail` wide: as wide as their text when they fit,
/// else the wide ones share what the others leave.
fn columns(natural: &[f32], avail: f32) -> Vec<f32> {
    if natural.iter().sum::<f32>() <= avail {
        return natural.to_vec();
    }
    let mut out = vec![0.0; natural.len()];
    let mut left = avail;
    let mut todo: Vec<usize> = (0..natural.len()).collect();
    while !todo.is_empty() {
        let share = left / todo.len() as f32;
        let (fit, wide): (Vec<usize>, Vec<usize>) = todo.iter().partition(|i| natural[**i] <= share);
        if fit.is_empty() {
            wide.iter().for_each(|i| out[*i] = share);
            break;
        }
        for i in fit {
            out[i] = natural[i];
            left -= natural[i];
        }
        todo = wide;
    }
    out
}

/// Lays `text` out `width` wide. `sel` (bytes): whose markup shows.
/// `pic`: a picture's size in pixels, once it's loaded. `wide`: the width of
/// the one at a byte while it's dragged.
#[allow(clippy::too_many_arguments)]
fn lay(
    ui: &Ui,
    ink: &Ink,
    page: &Page,
    text: &str,
    sel: Option<(usize, usize)>,
    width: f32,
    pic: &dyn Fn(&str) -> Option<Vec2>,
    wide: &dyn Fn(usize) -> Option<f32>,
    part: Option<(&Laid, Range<usize>)>,
) -> Laid {
    let t = ink.t;
    let old = |i: usize| part.as_ref().filter(|(_, r)| !r.contains(&i)).map(|(l, _)| *l);
    let mut grids = Vec::new();
    for (k, tb) in page.tables.iter().enumerate() {
        // (A table is wrapped whole or not at all.)
        if let Some((was, r)) = &part
            && (tb.lines.end <= r.start || tb.lines.start >= r.end)
        {
            grids.push(was.grids[k].clone());
            continue;
        }
        grids.push((!touches(sel, &tb.at)).then(|| {
            let first = &page.lines[tb.lines.start];
            let avail = width - first.quote as f32 * QUOTE - first.depth as f32 * LIST;
            let cell = |r: &Range<usize>, head: bool, wrap: f32| {
                let mut rs = runs(page, ink, r.clone(), None, 13.5, 20.0);
                if head {
                    restyle(&mut rs, r, 0.0, |f| TextFormat {
                        font_id: match f.font_id.size {
                            s if s < 1.0 => f.font_id.clone(),
                            s => theme::semibold(s),
                        },
                        ..f.clone()
                    });
                }
                let j = job(text, r, &rs, wrap, ink.format(0, 13.5, 20.0));
                ui.fonts_mut(|f| f.layout_job(j))
            };
            let cols = tb.rows.iter().map(|(_, c)| c.len()).max().unwrap_or(0);
            let mut natural = vec![24.0 + 2.0 * CELL.x; cols];
            for (k, (_, cells)) in tb.rows.iter().enumerate() {
                for (i, r) in cells.iter().enumerate() {
                    let w = cell(r, k == 0, f32::INFINITY).size().x;
                    natural[i] = natural[i].max((w + 2.0 * CELL.x + 1.0).ceil());
                }
            }
            let widths = columns(&natural, avail.max(60.0));
            let rows = tb.rows.iter().enumerate().map(|(k, (_, cells))| {
                let gs: Vec<_> = cells
                    .iter()
                    .zip(&widths)
                    .map(|(r, w)| cell(r, k == 0, (w - 2.0 * CELL.x).max(8.0)))
                    .collect();
                let h = gs.iter().map(|g| g.size().y).fold(20.0, f32::max) + 2.0 * CELL.y;
                (h, gs)
            });
            let rows = rows.collect();
            Grid { widths, rows }
        }));
    }
    let colours: Vec<Option<LayoutJob>> = page
        .codes
        .iter()
        .map(|b| {
            let lang = code_lang(&b.lang)?;
            let at = page.lines[b.lines.start].at.start..page.lines[b.lines.end - 1].at.end;
            Some(highlight_cached(&text[at], lang, t, FontId::monospace(SIZE * 0.92)))
        })
        .collect();

    let mut pics = Vec::new();
    let mut galleys = Vec::with_capacity(page.lines.len());
    let mut places: Vec<Place> = Vec::with_capacity(page.lines.len());
    for (i, l) in page.lines.iter().enumerate() {
        let r = l.at.clone();
        let table = match l.kind {
            Kind::Table(k) => page.tables[k].lines.clone(),
            _ => i..i + 1,
        };
        if let Some(was) = table.clone().all(|i| old(i).is_some()).then(|| old(i)).flatten() {
            galleys.push(was.lines[i].0.clone());
            places.push(was.lines[i].1);
            let here = |p: &&(usize, Vec2, bool)| r.contains(&page.pics[p.0].at.start);
            pics.extend(was.pics.iter().filter(here).copied());
            continue;
        }
        let quote = l.quote as f32 * QUOTE;
        let col = quote + l.depth as f32 * LIST;
        let (mut above, mut below) = (0.0, 0.0);
        let mut wrap = (width - col).max(40.0);
        let mut x = (col, col);
        let mut rs;
        let empty = ink.format(
            0,
            SIZE,
            if r.is_empty() && l.kind == Kind::Text {
                18.0
            } else {
                LINE
            },
        );
        match l.kind {
            Kind::Table(k) if grids[k].is_some() => {
                let h = match (&grids[k], page.tables[k].rows.iter().position(|(n, _)| *n == i)) {
                    (Some(g), Some(n)) => g.rows[n].0,
                    _ => 1.0,
                };
                rs = vec![(r.clone(), 0.0, unseen(h))];
                let lines = &page.tables[k].lines;
                above = if i == lines.start { 6.0 } else { 0.0 };
                below = if i + 1 == lines.end { 8.0 } else { 0.0 };
            }
            Kind::Table(_) => {
                rs = vec![(r.clone(), 0.0, ink.format(MONO, SIZE, LINE))];
                // Its text stands out from its lines.
                let line = &text[r.clone()];
                let ruler = line.bytes().all(|b| b"|-: >".contains(&b));
                for (k, c) in line.char_indices().filter(|(_, c)| ruler || *c == '|') {
                    let at = r.start + k..r.start + k + c.len_utf8();
                    restyle(&mut rs, &at, 0.0, |f| TextFormat {
                        color: ink.c.dim,
                        ..f.clone()
                    });
                }
            }
            Kind::Rule if !touches(sel, &r) => rs = vec![(r.clone(), 0.0, unseen(LINE))],
            Kind::Fence(k) if !touches(sel, &page.codes[k].at) => {
                let edge = i == page.codes[k].lines.start;
                // Room for the language's name beside the first line.
                rs = vec![(r.clone(), 0.0, unseen(10.0))];
                above = if edge { 4.0 } else { 0.0 };
                below = if edge { 0.0 } else { 6.0 };
            }
            Kind::Fence(_) => {
                rs = vec![(r.clone(), 0.0, ink.format(DIM | MONO, SIZE, LINE))];
                x = (col + CODE_PAD, col + CODE_PAD);
            }
            Kind::Code(k) => {
                rs = vec![(r.clone(), 0.0, ink.format(MONO, SIZE, 21.0))];
                if let Some(j) = &colours[k] {
                    let from = page.lines[page.codes[k].lines.start].at.start;
                    let secs = &j.sections;
                    let n = secs.partition_point(|s| s.byte_range.end.0 + from <= r.start);
                    for s in &secs[n..] {
                        let at = s.byte_range.start.0 + from..s.byte_range.end.0 + from;
                        if at.start >= r.end {
                            break;
                        }
                        restyle(&mut rs, &at, 0.0, |f| TextFormat {
                            color: s.format.color,
                            italics: s.format.italics,
                            ..f.clone()
                        });
                    }
                }
                if l.cut > 0 {
                    restyle(&mut rs, &(r.start..r.start + l.cut), 0.0, |_| unseen(1.0));
                }
                wrap = (wrap - 2.0 * CODE_PAD).max(40.0);
                x = (col + CODE_PAD, col + CODE_PAD);
            }
            Kind::Text | Kind::Rule => {
                rs = runs(page, ink, r.clone(), sel, SIZE, LINE);
                // (Painted under, not as tall as the row.)
                rs.iter_mut().for_each(|(_, _, f)| f.background = Color32::TRANSPARENT);
                let head = (page.style.get(r.start).copied().unwrap_or(0) & HEADING) as usize;
                if head > 0 && i > 0 {
                    above += HEAD_GAP[head - 1];
                }
                if l.cut > 0 {
                    restyle(&mut rs, &(r.start..r.start + l.cut), 0.0, |_| unseen(1.0));
                }
                for (w, _) in page.washes.iter().filter(|(w, _)| r.start <= w.start && w.end <= r.end) {
                    for at in [w.start, w.end] {
                        let next = text[at..r.end].chars().next().map_or(0, char::len_utf8);
                        restyle(&mut rs, &(at..at + next), WASH, TextFormat::clone);
                    }
                }
                for (lines, _, at) in &page.callouts {
                    above += if lines.start == i { CALLOUT } else { 0.0 };
                    below += if lines.end == i + 1 { CALLOUT } else { 0.0 };
                    if lines.start == i && !touches(sel, at) {
                        restyle(&mut rs, at, 0.0, |_| unseen(LINE));
                    }
                }
                // Bullets and boxes are painted over their characters.
                for b in page.bullets.iter().filter(|b| r.contains(b)) {
                    let at = *b..*b + 1;
                    if !touches(sel, &at) {
                        restyle(&mut rs, &at, 0.0, |f| TextFormat {
                            color: Color32::TRANSPARENT,
                            ..f.clone()
                        });
                    }
                }
                for (at, _) in page.tasks.iter().filter(|(at, _)| r.contains(&at.start)) {
                    if !touches(sel, at) {
                        restyle(&mut rs, at, 0.0, |_| TextFormat {
                            color: Color32::TRANSPARENT,
                            // As wide ticked as not.
                            font_id: FontId::monospace(10.5),
                            ..ink.format(0, SIZE, LINE)
                        });
                    }
                }
                let n = page.pics.partition_point(|p| p.at.start < r.start);
                for (k, p) in page.pics.iter().enumerate().skip(n) {
                    if p.at.start >= r.end {
                        break;
                    }
                    let Some(size) = pic(&p.to) else {
                        if !web(&p.to) {
                            let at = p.at.start..p.at.end.min(r.end);
                            restyle(&mut rs, &at, 0.0, |f| TextFormat {
                                color: ink.c.dim,
                                ..f.clone()
                            });
                        }
                        continue;
                    };
                    let most = wide(p.at.start).or(p.wide).unwrap_or(size.x).min(wrap - 4.0).max(8.0);
                    let size = size * (most / size.x.max(1.0));
                    let showing = touches(sel, &p.at);
                    if !showing {
                        let at = p.at.start..p.at.end.min(r.end);
                        restyle(&mut rs, &at, size.x, |_| unseen(size.y + 10.0));
                    } else if text[r.clone()].trim().len() == p.at.len() {
                        below += size.y + 10.0;
                    } else {
                        continue;
                    }
                    pics.push((k, size, showing));
                }
                // An item's marker hangs left of its text, which wraps in
                // its own column.
                if let Some(m) = &l.marker {
                    let end = m.end.min(r.end);
                    let lead: Vec<Run> = rs
                        .iter()
                        .filter(|(at, _, _)| at.start < end)
                        .map(|(at, s, f)| (at.start..at.end.min(end), *s, f.clone()))
                        .collect();
                    let j = job(text, &(r.start..end), &lead, f32::INFINITY, empty.clone());
                    let w = ui.fonts_mut(|f| f.layout_job(j)).size().x;
                    let from = (col - w).max(col - LIST);
                    x = (from, from + w);
                    wrap = (width - x.1).max(40.0);
                }
            }
        }
        let j = job(text, &r, &rs, wrap, empty);
        galleys.push(ui.fonts_mut(|f| f.layout_job(j)));
        places.push((above, below, x.0, x.1));
    }

    // (A job with no section counts as empty, and isn't drawn.)
    let whole = LayoutJob::simple(text.to_string(), theme::regular(SIZE), ink.c.text, width);
    let ppp = ui.ctx().pixels_per_point();
    let mut g = Galley::concat(Arc::new(whole), &galleys, ppp);
    let mut rows = Vec::with_capacity(galleys.len());
    let (mut k, mut down) = (0, 0.0);
    g.rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 0.0));
    g.mesh_bounds = Rect::NOTHING;
    for (line, (above, below, x0, x1)) in galleys.iter().zip(places.iter().copied()) {
        down += above;
        let n = line.rows.len();
        for (j, row) in g.rows[k..k + n].iter_mut().enumerate() {
            let x = if j == 0 { x0 } else { x1 };
            row.pos = pos2(
                egui::emath::GuiRounding::round_to_pixels(row.pos.x + x, ppp),
                egui::emath::GuiRounding::round_to_pixels(row.pos.y + down, ppp),
            );
            g.rect |= row.rect();
            g.mesh_bounds |= row.visuals.mesh_bounds.translate(row.pos.to_vec2());
        }
        rows.push(k..k + n);
        k += n;
        down += below;
        g.rect.max.y += below;
    }
    Laid {
        galley: Arc::new(g),
        rows,
        grids,
        pics,
        width,
        lines: galleys.into_iter().zip(places).collect(),
        partly: part.is_some(),
    }
}

impl Laid {
    /// Line `i`'s top and bottom.
    fn span(&self, i: usize) -> egui::Rangef {
        let r = &self.galley.rows[self.rows[i].clone()];
        match (r.first(), r.last()) {
            (Some(a), Some(b)) => egui::Rangef::new(a.min_y(), b.max_y()),
            _ => egui::Rangef::new(0.0, 0.0),
        }
    }

    /// The selection from character `a` to `b`, as the code's looks: each
    /// row washed as far as its own text, and a little more for the line's
    /// end. The rows meet, with one straight left edge. `reach` is how far
    /// across a line goes that shows something other than its text.
    fn selected(&self, a: usize, b: usize, reach: impl Fn(usize) -> Option<f32>) -> Vec<Rect> {
        let at = |c: usize, next: bool| {
            let l = self.galley.layout_from_cursor(CCursor {
                index: c.into(),
                prefer_next_row: next,
            });
            (l.row, l.column.0, self.galley.pos_from_layout_cursor(&l).left())
        };
        let ((ra, ca, xa), (rb, cb, xb)) = (at(a, true), at(b, false));
        // Rows sit a little low around their letters.
        let top = |k: usize| self.galley.rows[k].min_y() - RISE;
        let row = |k: usize| {
            let r = &self.galley.rows[k];
            let i = self.rows.partition_point(|l| l.end <= k);
            let starts = self.rows.get(i).is_some_and(|l| l.start == k);
            let left = if k == ra && (ca > 0 || !starts || ra == rb) {
                xa
            } else {
                0.0
            };
            let right = match reach(i) {
                _ if k == rb && cb == 0 => left,
                Some(x) => x,
                None if k == rb => xb,
                None => r.rect().right() + if r.ends_with_newline { LINE / 2.0 } else { 0.0 },
            };
            let low = if k < rb { top(k + 1) } else { r.max_y() - RISE };
            Rect::from_min_max(pos2(left, top(k)), pos2(right, low))
        };
        (ra..=rb).map(row).filter(|r| r.is_positive()).collect()
    }

    /// The text with characters `a` to `b` in `colour`, as egui shows what's
    /// selected; what's hidden stays so.
    fn lit(&self, a: usize, b: usize, colour: Color32) -> Arc<Galley> {
        let mut g = (*self.galley).clone();
        let min = g.layout_from_cursor(CCursor::new(a));
        let max = g.layout_from_cursor(CCursor::new(b));
        for k in min.row..=max.row {
            let row = Arc::make_mut(&mut g.rows[k].row);
            let end = row.visuals.glyph_vertex_range.end;
            let vertex = |i: usize| row.glyphs.get(i).map_or(end, |g| g.first_vertex as usize);
            let from = vertex(if k == min.row { min.column.0 } else { 0 });
            let to = vertex(if k == max.row { max.column.0 } else { row.glyphs.len() });
            for v in row.visuals.mesh.vertices.get_mut(from..to).into_iter().flatten() {
                if v.color != Color32::TRANSPARENT {
                    v.color = colour;
                }
            }
        }
        Arc::new(g)
    }

    /// Where the cursor is drawn: around the letters beside it.
    fn caret(&self, c: CCursor) -> Rect {
        let l = self.galley.layout_from_cursor(c);
        let x = self.galley.pos_from_layout_cursor(&l).left();
        let row = &self.galley.rows[l.row];
        // The letter before it, or the next that isn't hidden.
        let shows = |g: &&egui::epaint::text::Glyph| g.font_height > 2.0;
        let i = l.column.0.min(row.glyphs.len());
        let near = row.glyphs[..i].iter().rev().find(shows);
        let near = near.or_else(|| row.glyphs[i..].iter().find(shows));
        let (mid, tall) = match near {
            // (Its place is its baseline's.)
            Some(g) => (row.pos.y + g.pos.y - g.font_ascent * 0.36, g.font_height * 1.02),
            None => (row.rect().center().y - RISE, SIZE * 1.24),
        };
        Rect::from_center_size(pos2(x, mid), vec2(2.0, tall))
    }

    /// Characters `a` to `b`, a rect for each row they're on.
    fn rects(&self, a: usize, b: usize) -> Vec<Rect> {
        let at = |c: usize, next: bool| {
            let cur = CCursor {
                index: c.into(),
                prefer_next_row: next,
            };
            let l = self.galley.layout_from_cursor(cur);
            (l.row, self.galley.pos_from_layout_cursor(&l))
        };
        let ((ra, pa), (rb, _)) = (at(a, true), at(b, false));
        let end = self.galley.layout_from_cursor(CCursor {
            index: b.into(),
            prefer_next_row: false,
        });
        (ra..=rb.max(ra))
            .filter_map(|k| {
                let row = self.galley.rows.get(k)?;
                let x0 = if k == ra { pa.left() } else { row.rect().left() };
                let x1 = match end.column.0.checked_sub(1).and_then(|c| row.glyphs.get(c)) {
                    Some(g) if k == rb => row.pos.x + g.max_x(),
                    _ if k == rb => row.rect().left(),
                    _ => row.rect().right(),
                };
                (x1 > x0).then(|| Rect::from_x_y_ranges(x0..=x1, row.rect().y_range()))
            })
            .collect()
    }
}

/// How solid the cursor is `s` seconds after it last moved, and when to
/// look again: a soft blink, still right after typing.
fn blink(s: f64) -> (f32, f32) {
    const FADE: f64 = 0.12;
    let s = s.max(0.0) % 1.1;
    match s {
        s if s < 0.6 => (1.0, (0.6 - s) as f32 + 0.001),
        s if s < 0.6 + FADE => (1.0 - ((s - 0.6) / FADE) as f32, 0.016),
        s if s < 1.1 - FADE => (0.0, (1.1 - FADE - s) as f32 + 0.001),
        s => (((s - 1.1 + FADE) / FADE) as f32, 0.016),
    }
}

/// The character of the table's text under `at` (across from its left).
fn cell_at(page: &Page, tb: &Table, g: &Grid, at: egui::Pos2, top: impl Fn(usize) -> f32) -> Option<usize> {
    for ((l, cells), (h, gs)) in tb.rows.iter().zip(&g.rows) {
        let y = top(*l);
        if !(y..y + h).contains(&at.y) {
            continue;
        }
        let mut x = 0.0;
        for (i, (r, cell)) in cells.iter().zip(gs).enumerate() {
            let w = g.widths[i];
            if (x..x + w).contains(&at.x) {
                let inside = vec2(at.x - x - CELL.x - shift(tb, i, w, cell), at.y - y - CELL.y);
                return Some(page.char_of(r.start) + cell.cursor_from_pos(inside).index.0);
            }
            x += w;
        }
    }
    None
}

/// How far a cell's text is in from its left, for its column's side.
fn shift(tb: &Table, i: usize, w: f32, cell: &Galley) -> f32 {
    let spare = (w - 2.0 * CELL.x - cell.size().x).max(0.0);
    match tb.align.get(i) {
        Some(Alignment::Right) => spare,
        Some(Alignment::Center) => spare / 2.0,
        _ => 0.0,
    }
}

// ----------------------------------------------------------- pictures

/// The pictures a note can show.
pub(super) const PICTURES: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"];
/// The largest side a picture is kept at, and the most of a file that's read.
const LARGEST: u32 = 2048;
const MOST_BYTES: u64 = 64 * 1024 * 1024;
/// Pictures stay sharp when shown smaller than they are.
const SMOOTH: egui::TextureOptions = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
/// Pictures kept ready; past this, those not on show go.
const KEPT: usize = 48;

pub(crate) fn is_picture(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| PICTURES.contains(&e.to_ascii_lowercase().as_str()))
}

enum Slot {
    /// Its size, from the file's first bytes, so its room is there at once.
    Loading(Option<Vec2>),
    Ready(egui::TextureHandle, Vec2),
    /// It isn't a picture we can read.
    Bad,
}

struct Shown {
    slot: Slot,
    changed: Option<SystemTime>,
    used: Instant,
}

/// A picture read on another thread: its file, and the image with its own
/// size (it may be kept smaller).
type Read = (PathBuf, Option<(egui::ColorImage, Vec2)>);

/// A picture being resized: in which note, the byte its markup starts at,
/// and how wide it is for now.
#[derive(Clone, Debug)]
struct Sizing {
    note: String,
    at: usize,
    wide: f32,
}

/// What the edges of a picture ask for.
enum Pull {
    To(f32),
    Done(f32),
    /// A double click: as big as it is.
    Reset,
}

/// A picture's right and bottom edge and the corner between them, to drag:
/// it keeps its shape. They show while the pointer is on it.
fn size_handles(ui: &Ui, p: &egui::Painter, t: &Theme, id: Id, r: Rect, most: f32, shown: bool) -> Option<Pull> {
    const GRAB: f32 = 7.0;
    let side = Rect::from_min_max(
        pos2(r.right() - GRAB, r.top()),
        pos2(r.right() + GRAB, r.bottom() - GRAB),
    );
    let low = Rect::from_min_max(
        pos2(r.left(), r.bottom() - GRAB),
        pos2(r.right() - GRAB, r.bottom() + 4.0),
    );
    let corner = Rect::from_min_max(r.max - vec2(2.0 * GRAB, 2.0 * GRAB), r.max + vec2(GRAB, 4.0));
    let shape = r.width() / r.height().max(1.0);
    let mut out = None;
    let mut busy = false;
    let edges = [
        (side, egui::CursorIcon::ResizeHorizontal),
        (low, egui::CursorIcon::ResizeVertical),
        (corner, egui::CursorIcon::ResizeNwSe),
    ];
    for (i, (edge, icon)) in edges.into_iter().enumerate() {
        let resp = ui
            .interact(edge, id.with(i), Sense::click_and_drag())
            .on_hover_cursor(icon);
        busy |= resp.hovered() || resp.dragged();
        // From where it was grabbed, so it doesn't jump.
        let start = resp.id.with("from");
        if resp.drag_started() {
            ui.data_mut(|d| d.insert_temp(start, r.size()));
        }
        let was = ui.data(|d| d.get_temp::<Vec2>(start)).unwrap_or(r.size());
        let pull = resp.total_drag_delta().unwrap_or_default();
        let wide = match i {
            0 => was.x + pull.x,
            1 => (was.y + pull.y) * shape,
            _ => (was.x + pull.x).max((was.y + pull.y) * shape),
        };
        let wide = wide.clamp(40.0, most.max(40.0)).round();
        if resp.drag_stopped() {
            // (How far it went isn't told any more: as last shown.)
            out = Some(Pull::Done(r.width().round()));
        } else if resp.dragged() {
            ui.ctx().set_cursor_icon(icon);
            out = Some(Pull::To(wide));
        } else if resp.double_clicked() {
            out = Some(Pull::Reset);
        }
    }
    let on = shown || busy || ui.rect_contains_pointer(r);
    let k = crate::motion::toggle(ui.ctx(), id.with("shown"), on, crate::motion::MICRO);
    if k > 0.0 {
        // A short bar in the edge's middle, light on a dark rim: it shows on
        // any picture.
        let len = (r.height() * 0.4).clamp(12.0, 44.0);
        let bar = Rect::from_center_size(pos2(r.right() - 7.0, r.center().y), vec2(4.0, len));
        p.rect_filled(bar.expand(1.5), 4, Color32::from_black_alpha((110.0 * k) as u8));
        let light = if busy { t.accent } else { Color32::WHITE };
        p.rect_filled(bar, 2, light.gamma_multiply(k));
    }
    out
}

pub(crate) struct Live {
    page: Option<(u64, Arc<Page>)>,
    kept: Kept,
    column: Column,
    /// Whose markup shows (characters): the cursor's. It stays as it is while
    /// the mouse is down, just after a click (it may be a double click) and
    /// while something is selected, so the text never moves under a
    /// selection being made.
    near: Option<(usize, usize)>,
    /// The selection a click left, and until when `near` waits on it.
    held: (Option<(usize, usize)>, f64),
    /// The selection before that click: a link that was clicked is followed,
    /// not written in.
    before: Option<(usize, usize)>,
    /// The note `near` is in.
    of: String,
    /// The cursor, and when it last moved or typed (it doesn't blink then).
    caret: (usize, usize, f64),
    /// The open note's length when `near` was last set.
    len: usize,
    shown: HashMap<PathBuf, Shown>,
    /// Where a note's picture is, looked up again every second.
    found: HashMap<(String, String), (Instant, Option<PathBuf>)>,
    channel: (crossbeam_channel::Sender<Read>, crossbeam_channel::Receiver<Read>),
    /// "Insert a picture" in the menu, picking.
    pub(super) picker: Option<crossbeam_channel::Receiver<Vec<PathBuf>>>,
    /// Where the note is on screen: files dropped there are its pictures.
    pub(crate) area: Option<Rect>,
    /// Ctrl+V went down (with no text on the clipboard, no paste comes, and
    /// its release asks for a picture), and when text last came.
    v_down: bool,
    pasted: f64,
    /// The picture whose edge is held.
    sizing: Option<Sizing>,
    /// Pictures' edges show without the pointer (a still).
    pub(super) edges: bool,
    /// Characters picked for a screenshot (`OPENTERN_STILL=pick:<from>-<to>`).
    pub(crate) still: Option<(usize, usize)>,
    #[cfg(test)]
    pub(crate) asked_clipboard: usize,
}

#[cfg(test)]
impl Live {
    /// How many times a page was laid out; how far down the note is scrolled,
    /// the words there, and the left edge of its text.
    pub(crate) fn seen(&self) -> (usize, f32, String, f32) {
        let c = &self.column;
        let words = c.drawn.as_ref().map(|(page, laid)| {
            let rows = &laid.galley.rows;
            let n = rows.partition_point(|r| r.max_y() <= c.y - TOP);
            let at = laid.galley.cursor_from_pos(vec2(0.0, rows[n].rect().center().y));
            let text: String = laid.galley.text().chars().skip(at.index.0).take(24).collect();
            let _ = page;
            text
        });
        (self.kept.made, c.y, words.unwrap_or_default(), c.side)
    }
}

impl Default for Live {
    fn default() -> Self {
        Live {
            page: None,
            kept: Kept::default(),
            column: Column::default(),
            near: None,
            sizing: None,
            edges: false,
            held: (None, 0.0),
            before: None,
            of: String::new(),
            caret: (0, 0, 0.0),
            len: 0,
            shown: HashMap::new(),
            found: HashMap::new(),
            channel: crossbeam_channel::unbounded(),
            picker: None,
            area: None,
            v_down: false,
            pasted: f64::NEG_INFINITY,
            still: None,
            #[cfg(test)]
            asked_clipboard: 0,
        }
    }
}

/// Reads a picture file, scaled down to `LARGEST`.
fn read_picture(path: &Path) -> Option<(egui::ColorImage, Vec2)> {
    if std::fs::metadata(path).ok()?.len() > MOST_BYTES {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
        return read_svg(&data);
    }
    let mut r = image::ImageReader::new(std::io::Cursor::new(&data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    limits.max_alloc = Some(512 * 1024 * 1024);
    r.limits(limits);
    let mut img = r.decode().ok()?;
    let size = vec2(img.width() as f32, img.height() as f32);
    if img.width().max(img.height()) > LARGEST {
        img = img.resize(LARGEST, LARGEST, image::imageops::FilterType::Triangle);
    }
    let px = img.to_rgba8();
    let dims = [px.width() as usize, px.height() as usize];
    Some((egui::ColorImage::from_rgba_unmultiplied(dims, px.as_raw()), size))
}

fn read_svg(data: &[u8]) -> Option<(egui::ColorImage, Vec2)> {
    use resvg::{tiny_skia, usvg};
    let mut opts = usvg::Options::default();
    // Nothing it names outside itself is opened.
    opts.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree = usvg::Tree::from_data(data, &opts).ok()?;
    let size = vec2(tree.size().width(), tree.size().height());
    let k = (LARGEST as f32 / size.x.max(size.y)).min(2.0);
    let mut pix = tiny_skia::Pixmap::new((size.x * k).ceil() as u32, (size.y * k).ceil() as u32)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pix.as_mut());
    let dims = [pix.width() as usize, pix.height() as usize];
    Some((egui::ColorImage::from_rgba_premultiplied(dims, pix.data()), size))
}

impl Live {
    /// The note as read, kept while its text (and the scripts' names) stay.
    fn page(&mut self, text: &str, scripts: &[String]) -> Arc<Page> {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (text, scripts).hash(&mut h);
        let key = h.finish();
        if let Some((k, p)) = &self.page
            && *k == key
        {
            return p.clone();
        }
        let p = Arc::new(Page::read(text, scripts));
        self.page = Some((key, p.clone()));
        p
    }

    /// Pictures that were read, and those no longer needed put away.
    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((path, img)) = self.channel.1.try_recv() {
            if let Some(s) = self.shown.get_mut(&path) {
                s.slot = match img {
                    Some((img, size)) => {
                        let name = format!("note:{}", path.display());
                        Slot::Ready(ctx.load_texture(name, img, SMOOTH), size)
                    }
                    None => Slot::Bad,
                };
            }
        }
        if self.shown.len() > KEPT {
            self.shown.retain(|_, s| s.used.elapsed() < Duration::from_secs(5));
        }
    }

    /// The picture `path` in the middle of `rect`: its own size, or smaller
    /// to fit.
    pub(super) fn picture(&mut self, ui: &mut Ui, t: &Theme, rect: Rect, path: &Path) {
        self.poll(ui.ctx());
        self.want(ui.ctx(), path);
        match self.shown.get(path).map(|s| &s.slot) {
            Some(Slot::Ready(tex, size)) => {
                let room = rect.shrink(24.0).size().max(vec2(1.0, 1.0));
                let size = *size * (room / *size).min_elem().min(1.0);
                let r = Rect::from_center_size(rect.center(), size);
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                let shape = egui::epaint::RectShape::filled(r, CornerRadius::same(6), Color32::WHITE);
                ui.painter().with_clip_rect(rect).add(shape.with_texture(tex.id(), uv));
            }
            Some(Slot::Bad) => {
                let mut e = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(20.0)));
                crate::widgets::empty_state(&mut e, t, ph::IMAGE_BROKEN, crate::i18n::tr("Couldn't open this image"));
            }
            _ => {}
        }
    }

    /// Reads `path` if it's new or changed.
    fn want(&mut self, ctx: &egui::Context, path: &Path) {
        let changed = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if let Some(s) = self.shown.get_mut(path) {
            s.used = Instant::now();
            if s.changed == changed {
                return;
            }
            s.changed = changed;
        } else {
            let new = Shown {
                slot: Slot::Loading(
                    image::image_dimensions(path)
                        .ok()
                        .map(|(w, h)| vec2(w as f32, h as f32)),
                ),
                changed,
                used: Instant::now(),
            };
            self.shown.insert(path.to_path_buf(), new);
        }
        let (tx, path, ctx) = (self.channel.0.clone(), path.to_path_buf(), ctx.clone());
        rayon::spawn(move || {
            // A broken file must not end the app.
            let img = std::panic::catch_unwind(|| read_picture(&path)).ok().flatten();
            let _ = tx.send((path, img));
            ctx.request_repaint();
        });
    }
}

// ------------------------------------------------------------- keys

/// What Enter carries on to the next line: a list's marker (the next
/// number, an empty box) or a quote's. `None`: nothing to carry on.
/// `Some(None)`: the item is empty, so it ends the list.
fn carry_on(line: &str) -> Option<Option<String>> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"^(\s*(?:>\s?)*)(?:([-*+])|(\d{1,9})([.)]))?(\s+)?(\[[ xX]\]\s+)?").expect("a pattern")
    });
    let c = re.captures(line)?;
    let lead = c.get(1).map_or("", |m| m.as_str());
    let gap = c.get(5).map(|m| m.as_str());
    let marker = match (c.get(2), c.get(3), gap) {
        (Some(b), _, Some(_)) => b.as_str().to_string(),
        (_, Some(n), Some(_)) => format!("{}{}", n.as_str().parse::<u64>().ok()? + 1, &c[4]),
        _ if lead.contains('>') => {
            let empty = line.trim_start_matches([' ', '>']).is_empty();
            return Some((!empty).then(|| lead.to_string()));
        }
        _ => return None,
    };
    if line[c.get(0)?.end()..].trim().is_empty() {
        return Some(None);
    }
    let tick = if c.get(6).is_some() { "[ ] " } else { "" };
    Some(Some(format!("{lead}{marker}{}{tick}", gap.unwrap_or(" "))))
}

/// How far Tab moves a list's line: to under its text, where a list inside
/// it starts. `None` outside lists.
fn step_of(line: &str) -> Option<usize> {
    let l = line.trim_start_matches([' ', '>']);
    if l.starts_with("- ") || l.starts_with("* ") || l.starts_with("+ ") {
        return Some(2);
    }
    let n = l.len() - l.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    (n > 0 && (l[n..].starts_with(". ") || l[n..].starts_with(") "))).then_some(n + 2)
}

/// Where what's written on a line starts: after its quote marks, list
/// marker, task box or heading's #s.
fn written_from(line: &str) -> usize {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"^[ \t>]*(?:(?:[-*+]|\d+[.)])[ \t]+)?(?:\[[ xX]\][ \t]+)?(?:#{1,6}[ \t]+)?")
            .expect("a pattern")
    });
    re.find(line).map_or(0, |m| m.end())
}

/// Makes characters `s` to `e` bold (or italic), or plain again when all of
/// it already is. It goes by what's read, not by where the markup is: part
/// of a bold phrase, or one selected with some of its marks, works too. With
/// nothing selected it's the phrase the cursor is in; at that phrase's end,
/// typing goes on outside it. The new selection.
fn emphasize(text: &mut String, page: &Page, s: usize, e: usize, style: u16) -> (usize, usize) {
    let with = if style == BOLD { "**" } else { "*" };
    let n = with.len();
    let (a, b) = (page.byte_of(s), page.byte_of(e));
    let inner = |(_, r, n): &(u16, Range<usize>, usize)| r.start + n..r.end - n;
    let own: Vec<(Range<usize>, Range<usize>)> = (page.spans.iter())
        .filter(|x| x.0 == style)
        .map(|x| (x.1.clone(), inner(x)))
        .collect();
    if s == e {
        return emphasize_at(text, page, s, &own, with);
    }

    // The marks that go, and those of other styles and links, which the new
    // ones may not cross.
    let mut gone: Vec<Range<usize>> = Vec::new();
    for (full, inner) in own.iter().filter(|(f, _)| f.start < b && f.end > a) {
        gone.push(full.start..inner.start);
        gone.push(inner.end..full.end);
    }
    let others: Vec<(Range<usize>, Range<usize>)> = (page.spans.iter())
        .filter(|x| x.0 != style)
        .map(|x| (x.1.clone(), inner(x)))
        .chain((page.links.iter().filter(|l| l.at != l.text)).map(|l| (l.at.clone(), l.text.clone())))
        .collect();
    let is_mark =
        |i: usize| gone.iter().any(|r| r.contains(&i)) || others.iter().any(|(f, t)| f.contains(&i) && !t.contains(&i));
    let whole = text.clone();
    let blank = |i: usize| whole.as_bytes()[i].is_ascii_whitespace();
    // Without spaces or dropped marks at its ends.
    let trim = |mut r: Range<usize>| {
        let off = |i: usize| blank(i) || gone.iter().any(|g| g.contains(&i));
        while r.start < r.end && off(r.start) {
            r.start += 1;
        }
        while r.end > r.start && off(r.end - 1) {
            r.end -= 1;
        }
        r
    };
    let split = |r: Range<usize>| {
        let mut out = vec![r];
        for (f, t) in &others {
            let mut next = Vec::new();
            for r in out {
                let apart = r.end <= f.start || r.start >= f.end;
                let holds = r.start <= f.start && r.end >= f.end;
                let within = r.start >= t.start && r.end <= t.end;
                if apart || holds || within {
                    next.push(r);
                } else {
                    next.push(r.start..r.end.min(f.start));
                    next.push(r.start.max(t.start)..r.end.min(t.end));
                    next.push(r.start.max(f.end)..r.end);
                }
            }
            out = next;
        }
        out.into_iter()
            .filter(|r| r.start < r.end)
            .map(trim)
            .filter(|r| r.start < r.end)
            .collect::<Vec<_>>()
    };

    // What's selected, line by line (and cell by cell).
    let mut picked = Vec::new();
    for l in &page.lines[page.line_of(a)..=page.line_of(b)] {
        let line = &whole[l.at.clone()];
        if matches!(l.kind, Kind::Code(_) | Kind::Fence(_) | Kind::Rule) {
            continue;
        }
        let mut from = l.at.start + written_from(line);
        let mut cells = Vec::new();
        if matches!(l.kind, Kind::Table(_)) {
            if line.chars().all(|c| "|-: \t".contains(c)) {
                continue;
            }
            for (i, _) in line.match_indices('|') {
                cells.push(from..l.at.start + i);
                from = l.at.start + i + 1;
            }
        }
        cells.push(from..l.at.end);
        for c in cells {
            let mut r = c.start.max(a)..c.end.min(b);
            if r.start >= r.end {
                continue;
            }
            // Inline code and pictures are in or out as a whole.
            let code = page.washes.iter().filter(|(_, lit)| !lit).map(|(w, _)| {
                let ticks = |t: &str| t.len() - t.trim_start_matches('`').len();
                let before = whole[..w.start].len() - whole[..w.start].trim_end_matches('`').len();
                w.start - before..w.end + ticks(&whole[w.end..])
            });
            for w in code.chain(page.pics.iter().map(|p| p.at.clone())) {
                if r.start < w.end && r.end > w.start && w.start >= c.start && w.end <= c.end {
                    r = r.start.min(w.start)..r.end.max(w.end);
                }
            }
            picked.extend(split(r));
        }
    }
    let (Some(first), Some(last)) = (picked.first().cloned(), picked.last().cloned()) else {
        return (s, e);
    };

    let on = (picked.iter().cloned().flatten())
        .filter(|i| !blank(*i) && !is_mark(*i))
        .all(|i| own.iter().any(|(_, t)| t.contains(&i)));
    let mut keep: Vec<Range<usize>> = (own.iter())
        .filter(|(f, _)| f.start < b && f.end > a)
        .map(|(_, t)| t.clone())
        .collect();
    if on {
        for p in &picked {
            keep = (keep.into_iter())
                .flat_map(|k| [k.start..k.end.min(p.start), k.start.max(p.end)..k.end])
                .filter(|k| k.start < k.end)
                .collect();
        }
    } else {
        keep.extend(picked.iter().cloned());
        keep.sort_by_key(|k| k.start);
        let mut joined: Vec<Range<usize>> = Vec::new();
        for k in keep {
            match joined.last_mut() {
                Some(j) if (j.end..k.start).all(|i| gone.iter().any(|g| g.contains(&i))) => j.end = j.end.max(k.end),
                _ => joined.push(k),
            }
        }
        keep = joined;
    }
    let keep: Vec<Range<usize>> = keep.into_iter().flat_map(split).collect();

    let mut out = String::with_capacity(whole.len() + 4 * keep.len());
    for (i, c) in whole.char_indices() {
        let here = keep.iter().filter(|k| k.start == i || k.end == i).count();
        (0..here).for_each(|_| out.push_str(with));
        if !gone.iter().any(|g| g.contains(&i)) {
            out.push(c);
        }
    }
    if keep.iter().any(|k| k.end == whole.len()) {
        out.push_str(with);
    }
    *text = out;
    // The selection stays on what was picked, inside its marks.
    let moved = |at: usize, after: bool| {
        let cut: usize = gone.iter().map(|g| g.end.min(at).saturating_sub(g.start)).sum();
        let put = (keep.iter().flat_map(|k| [k.start, k.end]))
            .filter(|p| *p < at || (after && *p == at))
            .count();
        whole[..at].chars().count() - cut + put * n
    };
    (moved(first.start, true), moved(last.end, false))
}

/// `emphasize` with nothing selected, the cursor at character `s`.
fn emphasize_at(
    text: &mut String,
    page: &Page,
    s: usize,
    own: &[(Range<usize>, Range<usize>)],
    with: &str,
) -> (usize, usize) {
    let n = with.len();
    let c = page.byte_of(s);
    let l = &page.lines[page.line_of(c)];
    if matches!(l.kind, Kind::Code(_) | Kind::Fence(_) | Kind::Rule) && !text[l.at.clone()].contains(with) {
        return (s, s);
    }
    if let Some((full, inner)) = own.iter().rfind(|(f, _)| f.start <= c && c <= f.end) {
        let to = |b: usize| (page.char_of(b), page.char_of(b));
        if c == full.end {
            return to(inner.end);
        }
        if c >= inner.end {
            return to(full.end);
        }
        let at = page.char_of(c.max(inner.start)) - n;
        text.replace_range(inner.end..full.end, "");
        text.replace_range(full.start..inner.start, "");
        return (at, at);
    }
    let mark = with.chars().next();
    let (before, after) = (&text[l.at.start..c], &text[c..l.at.end]);
    if let (Some(x), Some(y)) = (before.strip_suffix(with), after.strip_prefix(with)) {
        // Nothing was written between them. One * inside two isn't italic's.
        if !(x.chars().next_back() == mark && y.chars().next() == mark) {
            text.replace_range(c - n..c + n, "");
            return (s - n, s - n);
        }
    } else if after.starts_with(with)
        && let Some(k) = before.rfind(with)
        && !before[k + n..].trim().is_empty()
    {
        // "**word |**": the space goes outside, or it isn't bold.
        let word = before.trim_end().len() + l.at.start;
        let space = text[word..c].to_string();
        text.replace_range(word..c + n, &format!("{with}{space}"));
        return (s + n, s + n);
    }
    text.insert_str(c, &with.repeat(2));
    (s + n, s + n)
}

/// A picture's markup with its width set (`![name|300](to)`, as Obsidian
/// writes it), or as it was made (`None`). `None` for one that names its
/// file elsewhere (`![name][a]`).
fn with_width(mark: &str, wide: Option<f32>) -> Option<String> {
    let (open, name, rest) = if let Some(inner) = mark.strip_prefix("![[") {
        ("![[", inner.strip_suffix("]]")?, "]]")
    } else {
        let inner = mark.strip_prefix("![")?;
        let k = inner.find("](")?;
        ("![", &inner[..k], &inner[k..])
    };
    let is_width = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || "x. ".contains(c));
    let name = match name.rsplit_once('|') {
        Some((n, w)) if is_width(w) => n,
        None if open == "![" && is_width(name) => "",
        _ => name,
    };
    let wide = wide.map(|w| format!("|{}", w.round())).unwrap_or_default();
    Some(format!("{open}{name}{wide}{rest}"))
}

/// `text` without these pieces of markup; a line with nothing else on it
/// goes with them.
pub(super) fn without(text: &str, marks: &[String]) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if !marks.iter().any(|m| line.contains(m.as_str())) {
            out.push_str(line);
            continue;
        }
        let mut rest = line.to_string();
        for m in marks {
            rest = rest.replace(m.as_str(), "");
        }
        if !rest.trim().is_empty() {
            out.push_str(&rest);
        }
    }
    out
}

/// What Backspace (or Delete: `ahead`) takes with a picture at the cursor or
/// half selected (bytes): all of its markup, and its line if it has it to
/// itself. `None` when it's plain text being deleted.
fn picture_cut(text: &str, page: &Page, (a, b): (usize, usize), ahead: bool) -> Option<Range<usize>> {
    let hit = |p: &&Pic| {
        let (from, to) = (p.at.start, p.at.end);
        match a == b {
            true => a == if ahead { from } else { to },
            // Not inside it: that's its name being edited.
            false => a < to && b > from && (a <= from || b >= to),
        }
    };
    let mut cut = a..b;
    for p in page.pics.iter().filter(hit) {
        cut = cut.start.min(p.at.start)..cut.end.max(p.at.end);
    }
    if cut == (a..b) && a == b {
        return None;
    }
    let (first, last) = (
        &page.lines[page.line_of(cut.start)].at,
        &page.lines[page.line_of(cut.end)].at,
    );
    let alone = text[first.start..cut.start].trim().is_empty() && text[cut.end..last.end].trim().is_empty();
    if a == b && alone {
        // With its line break: the one after it, or before the last line's.
        if last.end < text.len() {
            cut = first.start..last.end + 1;
        } else {
            cut = first.start.saturating_sub(1)..last.end;
        }
    }
    (cut != (a..b)).then_some(cut)
}

/// The system's picker for pictures, without blocking the UI.
pub(super) fn pick_pictures() -> crossbeam_channel::Receiver<Vec<PathBuf>> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    // Made here (some platforms need the UI thread), awaited on another.
    let fut = rfd::AsyncFileDialog::new()
        .set_title(crate::i18n::tr("Insert an image"))
        .add_filter(crate::i18n::tr("Images"), &PICTURES)
        .pick_files();
    std::thread::spawn(move || {
        let files = pollster::block_on(fut).unwrap_or_default();
        let _ = tx.send(files.into_iter().map(|h| h.path().to_path_buf()).collect());
    });
    rx
}

impl App {
    fn live_keys(&mut self, ui: &Ui, id: Id) {
        let bold = self.keys.pressed(ui, Ed::Bold);
        let italic = self.keys.pressed(ui, Ed::Italic);
        super::no_line_keys(ui);
        self.delete_picture(ui, id);
        let (untab, tab, enter) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::SHIFT, Key::Tab),
                i.consume_key(Modifiers::NONE, Key::Tab),
                i.consume_key(Modifiers::NONE, Key::Enter),
            )
        });
        if !(untab || tab || enter || bold || italic) {
            return;
        }
        let scripts = self.explorer_files();
        let doc = &mut self.editor.docs[self.editor.active];
        let page = self.editor.live.page(&doc.text, &scripts);
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let n = doc.text.chars().count();
        let (s, e) = state.cursor.char_range().map_or((n, n), |r| {
            let (x, y) = (r.primary.index.0.min(n), r.secondary.index.0.min(n));
            (x.min(y), x.max(y))
        });
        let (a, b) = (page.byte_of(s), page.byte_of(e));
        let l = &page.lines[page.line_of(a)];
        let code = matches!(l.kind, Kind::Code(_) | Kind::Fence(_));
        let line = doc.text[l.at.clone()].to_string();
        self.editor.rise |= enter;
        let new = if bold || italic {
            emphasize(&mut doc.text, &page, s, e, if bold { BOLD } else { ITALIC })
        } else if enter {
            let carried = if code {
                let lead = line.len() - line.trim_start_matches([' ', '\t']).len();
                Some(Some(line[..lead.min(a - l.at.start)].to_string()))
            } else {
                carry_on(&line).filter(|c| match c {
                    // Only from inside the item, not in front of it.
                    Some(_) => a - l.at.start > line.len() - line.trim_start_matches([' ', '>']).len(),
                    None => s == e,
                })
            };
            match carried {
                Some(None) => {
                    let from = page.char_of(l.at.start);
                    doc.text.replace_range(l.at.clone(), "");
                    (from, from)
                }
                more => {
                    let ins = format!("\n{}", more.flatten().unwrap_or_default());
                    doc.text.replace_range(a..b, &ins);
                    let c = s + ins.chars().count();
                    (c, c)
                }
            }
        } else if !code
            && page.lines[page.line_of(a)..=page.line_of(b)]
                .iter()
                .any(|l| step_of(&doc.text[l.at.clone()]).is_some())
        {
            // The items move a level in or out, and the selection with them.
            let (first, last) = (page.line_of(a), page.line_of(b));
            let (mut from, mut to) = (s as isize, e as isize);
            for k in (first..=last).rev() {
                let at = page.lines[k].at.clone();
                let t = &doc.text[at.clone()];
                let lead = t.len() - t.trim_start_matches(' ').len();
                // As far as the item above it needs to hold it.
                let above = (0..k)
                    .rev()
                    .map(|j| &doc.text[page.lines[j].at.clone()])
                    .find_map(step_of);
                let by = match tab {
                    true => above.or(step_of(t)).unwrap_or(2),
                    false => lead.min(above.or(step_of(t)).unwrap_or(2)),
                };
                let by = if tab {
                    doc.text.insert_str(at.start, &" ".repeat(by));
                    by as isize
                } else {
                    doc.text.replace_range(at.start..at.start + by, "");
                    -(by as isize)
                };
                if k == first {
                    from = (from + by).max(page.char_of(at.start) as isize);
                }
                to += by;
            }
            (from as usize, to.max(from) as usize)
        } else {
            return self.edit_keys(ui, id, untab, tab, false);
        };
        let range = CCursorRange::two(CCursor::new(new.0), CCursor::new(new.1));
        state.cursor.set_char_range(Some(range));
        state.store(ui.ctx(), id);
    }

    /// Backspace or Delete at a picture, or with part of one selected, takes
    /// all of it: half its markup is of no use.
    fn delete_picture(&mut self, ui: &Ui, id: Id) {
        let pressed = |k| ui.input(|i| i.modifiers.is_none() && i.key_pressed(k));
        let (back, ahead) = (pressed(Key::Backspace), pressed(Key::Delete));
        if !back && !ahead {
            return;
        }
        let scripts = self.explorer_files();
        let (s, e) = self.code_selection(ui.ctx(), id);
        let doc = &mut self.editor.docs[self.editor.active];
        let page = self.editor.live.page(&doc.text, &scripts);
        let n = doc.text.chars().count();
        let sel = (page.byte_of(s.min(n)), page.byte_of(e.min(n)));
        let Some(cut) = picture_cut(&doc.text, &page, sel, ahead) else {
            return;
        };
        ui.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::Backspace);
            i.consume_key(Modifiers::NONE, Key::Delete);
        });
        let at = page.char_of(cut.start);
        doc.text.replace_range(cut, "");
        self.select_code(ui.ctx(), id, (at, at));
    }

    /// The notes that show the picture `file` (its path in the files
    /// folder), and its markup in each.
    pub(super) fn picture_in_notes(&self, file: &str) -> Vec<(String, Vec<String>)> {
        let path = self.scripts_dir().join(file);
        let mut out = Vec::new();
        for note in self.explorer_files() {
            if Lang::of_file(&note) != Some(Lang::Markdown) {
                continue;
            }
            let open = self.editor.docs.iter().find(|d| d.key == note);
            let text = match open {
                Some(d) => d.text.clone(),
                None => std::fs::read_to_string(self.scripts_dir().join(&note))
                    .unwrap_or_default()
                    .into(),
            };
            if !text.contains("![") {
                continue;
            }
            let page = Page::read(&text, &[]);
            let shows = |p: &&Pic| {
                self.picture_file(&note, &p.to)
                    .is_some_and(|f| super::same_file(&f, &path))
            };
            let marks: Vec<String> = page
                .pics
                .iter()
                .filter(shows)
                .map(|p| text[p.at.clone()].into())
                .collect();
            if !marks.is_empty() {
                out.push((note, marks));
            }
        }
        out
    }

    /// Puts `what` in the open note at the cursor, on a line of its own when
    /// it can.
    fn insert_in_note(&mut self, ctx: &egui::Context, id: Id, what: &str) {
        let (s, e) = self.code_selection(ctx, id);
        let doc = &mut self.editor.docs[self.editor.active];
        let n = doc.text.chars().count();
        let (s, e) = (s.min(n), e.min(n));
        let (a, b) = (super::byte_at(&doc.text, s), super::byte_at(&doc.text, e));
        let before = if a == 0 || doc.text[..a].ends_with('\n') {
            ""
        } else {
            "\n"
        };
        let ins = format!("{before}{what}\n");
        doc.text.replace_range(a..b, &ins);
        let c = s + ins.chars().count();
        self.select_code(ctx, id, (c, c));
        ctx.memory_mut(|m| m.request_focus(id));
    }

    /// Copies pictures into the attachments folder (one that's in it, or
    /// beside the notes, stays where it is) and puts them in the open note.
    pub(super) fn add_pictures(&mut self, ctx: &egui::Context, id: Id, files: &[PathBuf]) {
        let Some(key) = self.editor.doc().map(|d| d.key.clone()) else {
            return;
        };
        let (root, dir) = (self.scripts_dir(), self.attachments_dir());
        let mut lines = Vec::new();
        for f in files.iter().filter(|f| is_picture(f)) {
            let kept = if f.starts_with(&root) || f.starts_with(&dir) {
                Ok(f.clone())
            } else {
                keep(&dir, f)
            };
            match kept {
                Ok(p) => {
                    let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    let name: String = stem.chars().filter(|c| !"[]|\\".contains(*c)).collect();
                    let to = link_to(&root.join(super::parent_dir(&key)), &root, &p);
                    lines.push(format!("![{name}]({to})"));
                }
                Err(e) => self.editor.status = msg!("Couldn't save: {e}"),
            }
        }
        if !lines.is_empty() {
            self.insert_in_note(ctx, id, &lines.join("\n"));
        }
    }

    /// The clipboard's picture, or the picture files copied.
    #[cfg_attr(test, allow(dead_code))]
    fn paste_picture(&mut self, ctx: &egui::Context, id: Id) {
        // Nothing there we know: Ctrl+V does nothing, as everywhere.
        if let Ok(files) = crate::claude::attach::from_clipboard(&self.attachments_dir()) {
            self.add_pictures(ctx, id, &files);
        }
    }

    /// Where the picture `to` of the note `key` is: beside the note, in the
    /// files folder, or by its name in the attachments folder (so a note
    /// that moved, or came from elsewhere, still finds it).
    fn picture_file(&self, key: &str, to: &str) -> Option<PathBuf> {
        if web(to) {
            return None;
        }
        let p = match to.strip_prefix("file://") {
            Some(uri) => crate::claude::attach::uri_path(uri)?,
            None => PathBuf::from(percent_encoding::percent_decode_str(to).decode_utf8().ok()?.as_ref()),
        };
        let root = self.scripts_dir();
        let named = self.attachments_dir().join(p.file_name()?);
        // Another computer's folder: a note never makes Windows sign in to
        // one by itself.
        let here = if on_the_network(&p) {
            vec![named]
        } else {
            vec![root.join(super::parent_dir(key)).join(&p), root.join(&p), named]
        };
        here.into_iter().find(|p| is_picture(p) && p.is_file())
    }

    /// Pictures dropped on the note, pasted into it or picked from the menu.
    fn take_pictures(&mut self, ui: &Ui, id: Id) {
        let ctx = ui.ctx().clone();
        let picked = self.editor.live.picker.as_ref().map(|rx| rx.try_recv());
        match picked {
            Some(Ok(files)) => {
                self.editor.live.picker = None;
                self.add_pictures(&ctx, id, &files);
            }
            Some(Err(crossbeam_channel::TryRecvError::Disconnected)) => self.editor.live.picker = None,
            Some(Err(_)) => ctx.request_repaint_after(Duration::from_millis(200)),
            None => {}
        }
        if self.drop_is_for_note(&ctx) {
            let files: Vec<PathBuf> = ui.input(|i| {
                let f = i.raw.dropped_files.iter().map(|f| f.path().to_path_buf());
                f.filter(|p| p.is_file()).collect()
            });
            self.add_pictures(&ctx, id, &files);
        }
        if !ctx.memory(|m| m.has_focus(id)) {
            self.editor.live.v_down = false;
            return;
        }
        // A picture on the clipboard brings no paste: V's release after a
        // Ctrl+V that brought no text asks for it (as in the agent panel).
        let now = ui.input(|i| i.time);
        let mut files = None;
        let mut picture = false;
        let live = &mut self.editor.live;
        ui.input_mut(|i| {
            i.events.retain(|e| match e {
                egui::Event::Paste(text) => {
                    live.pasted = now;
                    files = crate::claude::attach::pasted_files(text)
                        .filter(|f| !f.is_empty() && f.iter().all(|f| is_picture(f)));
                    files.is_none()
                }
                egui::Event::Key {
                    key: Key::V,
                    pressed,
                    repeat: false,
                    ..
                } => {
                    if *pressed {
                        live.v_down = true;
                    } else if live.v_down {
                        live.v_down = false;
                    } else {
                        picture = now - live.pasted > 1.0;
                    }
                    true
                }
                _ => true,
            });
        });
        if let Some(f) = files {
            self.add_pictures(&ctx, id, &f);
        }
        if picture {
            // Tests count it rather than read the real clipboard.
            #[cfg(test)]
            {
                self.editor.live.asked_clipboard += 1;
            }
            #[cfg(not(test))]
            self.paste_picture(&ctx, id);
        }
    }

    /// Files dropped now go to the open note, not the agent's prompt.
    pub(crate) fn drop_is_for_note(&self, ctx: &egui::Context) -> bool {
        let at = ctx.input(|i| i.pointer.latest_pos());
        let open = self.tab_shows(crate::shell::Tab::Editor) && self.settings.is_none();
        open && self.editor.live.area.zip(at).is_some_and(|(r, p)| r.contains(p))
    }

    /// The open note, written and read in one place.
    pub(super) fn live_view(&mut self, ui: &mut Ui, t: &Theme, rect: Rect) {
        let a = self.editor.active;
        let Some(doc) = self.editor.docs.get(a) else { return };
        let c = code_colors(t);
        let key = doc.key.clone();
        // The agent writing in it (`claude/typing.rs`): it shows as it's
        // written, and can't be edited meanwhile.
        let typing = self.typing_view(&key);
        let readonly = doc.readonly || typing.is_some();
        let id = Id::new(("code", &key));
        self.editor.complete = None;
        self.editor.chord = None;
        self.editor.live.area = Some(rect);
        self.editor.live.poll(ui.ctx());
        if !readonly {
            self.take_pictures(ui, id);
        }
        if let Some(r) = self.editor.live.still {
            self.select_code(ui.ctx(), id, r);
            ui.memory_mut(|m| m.request_focus(id));
        }
        self.find_keys(ui, id);
        let focused = ui.memory(|m| m.has_focus(id));
        if focused {
            self.page_keys(ui, id, LINE);
        }
        if focused && !readonly {
            self.live_keys(ui, id);
        }
        self.find_refresh();
        let current_hit = self.find_current(ui.ctx(), id);
        let reveal = self.editor.docs[a].find.reveal.take();
        let rise = std::mem::take(&mut self.editor.rise);
        let gone_to = self.line_gone_to();
        let covered = self.find_covers();
        let scripts = self.listed_files();
        if let Some(line) = self.editor.docs[a].jump.take() {
            let text = &self.editor.docs[a].text;
            let ci: usize = text.split('\n').take(line).map(|l| l.chars().count() + 1).sum();
            self.select_code(ui.ctx(), id, (ci, ci));
            self.editor.docs[a].find.reveal = None;
            ui.memory_mut(|m| m.request_focus(id));
            ui.data_mut(|d| d.insert_temp(id.with("scroll-to"), line));
        }

        // The pictures it shows, read as needed.
        let page = self.editor.live.page(&self.editor.docs[a].text, &scripts);
        let mut sizes: HashMap<String, (PathBuf, Vec2)> = HashMap::new();
        for p in &page.pics {
            let k = (key.clone(), p.to.clone());
            let old = self.editor.live.found.get(&k);
            let path = match old {
                Some((at, p)) if at.elapsed() < Duration::from_secs(1) => p.clone(),
                _ => {
                    let f = self.picture_file(&key, &p.to);
                    if let Some(f) = &f {
                        self.editor.live.want(ui.ctx(), f);
                    }
                    self.editor.live.found.insert(k, (Instant::now(), f.clone()));
                    f
                }
            };
            if let Some(path) = path
                && let Some(s) = self.editor.live.shown.get_mut(&path)
            {
                s.used = Instant::now();
                if let Slot::Ready(_, size) | Slot::Loading(Some(size)) = &s.slot {
                    sizes.insert(p.to.clone(), (path, *size));
                }
            }
        }

        // Whose markup shows: where the cursor is, or the match Find is on.
        let down = ui.input(|i| i.pointer.primary_down());
        let finding = self.editor.docs[a].find.bar.is_some();
        let sel = (focused || finding).then(|| self.code_selection(ui.ctx(), id));
        let now = ui.input(|i| i.time);
        let live = &mut self.editor.live;
        if live.of != key {
            live.of = key.clone();
            live.near = None;
        }
        let one = sel.is_some_and(|(a, b)| a == b);
        let wait = live.held.1 - now;
        if down {
            if live.held.1 < now {
                live.before = sel;
            }
            live.held = (None, now + 0.3);
        } else if one && wait > 0.0 && live.held.0.is_none_or(|h| sel == Some(h)) {
            live.held.0 = sel;
            ui.ctx().request_repaint_after_secs(wait as f32 + 0.01);
        } else if one || sel.is_none() || !focused {
            live.near = sel;
            live.len = page.bytes.len();
        }
        let edges = live.edges;
        let (near, len) = match &typing {
            Some(v) => (Some((v.caret, v.caret)), page.bytes.len()),
            None => (live.near, live.len),
        };
        // A picture being made wider or narrower.
        let sizing = live.sizing.clone().filter(|s| s.note == key && !readonly);
        let mut sized: Option<(Range<usize>, Option<f32>)> = None;
        let mut held: Option<Sizing> = None;

        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt(("live-scroll", &key))
            .auto_shrink([false; 2]);
        let ink = Ink { t, c };
        let lay_out = |ui: &Ui, live: &mut Live, page: &Arc<Page>, text: &str, body: f32, all: bool| {
            // Typed since: the cursor moved along.
            let moved = page.bytes.len() as isize - len as isize;
            let to = |c: usize| page.byte_of((c as isize + moved).max(0) as usize);
            let sel = near.map(|(a, b)| (to(a), to(b)));
            let pic = |to: &str| sizes.get(to).map(|(_, s)| *s);
            let wide = |at: usize| sizing.as_ref().filter(|s| s.at == at).map(|s| s.wide);
            let from = LaidFrom {
                page: Arc::as_ptr(page) as usize,
                sel,
                width: body,
                pics: page.pics.iter().map(|p| pic(&p.to)).collect(),
                sizing: sizing.as_ref().map(|s| (s.at, s.wide)),
                theme: *t,
                ppp: ui.ctx().pixels_per_point(),
            };
            let sight = if all { None } else { live.column.sight(rect.height()) };
            live.kept.get(ui, from, page, sight, |part| {
                lay(ui, &ink, page, text, sel, body, &pic, &wide, part)
            })
        };
        // While its panel moves, it's wrapped as it will be at the end, and
        // only its margin goes along. The words at the top stay there. What's
        // out of sight waits until it's still.
        let to = rect.width() + self.desks.settled.map_or(0.0, |s| s.x);
        let (body, side, off) = self.editor.live.column.go(&key, rect.width(), to);
        let live = &mut self.editor.live;
        let partly = live.column.drawn.as_ref().is_some_and(|(_, l)| l.partly);
        let whole = self.desks.settled.is_none() && !(partly && std::mem::take(&mut live.column.moving));
        live.column.moving |= self.desks.settled.is_some();
        if partly && !whole {
            ui.ctx().request_repaint();
        }
        if off || (whole && partly) {
            let laid = lay_out(&child, live, &page, &self.editor.docs[a].text, body, whole);
            if let Some(y) = live.column.stay(&laid) {
                child.data_mut(|d| d.insert_temp(id.with("tall"), laid.galley.size().y));
                scroll = scroll.vertical_scroll_offset(y);
            }
        }
        if let Some(y) = self.editor.minimap_to.take() {
            scroll = scroll.vertical_scroll_offset(y);
        }
        let mut follow: Option<String> = None;
        let mut tick: Option<(usize, bool)> = None;
        let mut caret = None;
        let mut cell: Option<usize> = None;
        // Read again when it's typed in, so it's right the same frame.
        let laid: std::cell::RefCell<Option<(Arc<Page>, Arc<Laid>)>> = Default::default();
        let mut changed = false;
        let editor = &mut self.editor;
        let (live, doc) = (std::cell::RefCell::new(&mut editor.live), &mut editor.docs[a]);
        let hits = &doc.find.hits;
        let out = scroll.show(&mut child, |ui| {
            let view = ui.clip_rect();
            ui.horizontal_top(|ui| {
                ui.add_space(side);
                let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, _: f32| {
                    let mut live = live.borrow_mut();
                    let page = live.page(text.as_str(), &scripts);
                    let l = lay_out(ui, &mut live, &page, text.as_str(), body, whole);
                    let g = l.galley.clone();
                    *laid.borrow_mut() = Some((page, l));
                    g
                };
                // As tall as the page was last frame (a new one isn't known:
                // tall enough for wherever it was scrolled to).
                let tall = ui.data(|d| d.get_temp::<f32>(id.with("tall"))).unwrap_or(1e5);
                let height = super::with_room(TOP + tall, view.height());
                fn edit(text: &mut dyn egui::TextBuffer, id: Id, width: f32, height: f32) -> egui::TextEdit<'_> {
                    egui::TextEdit::multiline(text)
                        .id(id)
                        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                            left: 0,
                            right: 0,
                            top: TOP as i8,
                            bottom: 0,
                        }))
                        .font(theme::regular(SIZE))
                        .lock_focus(true)
                        .desired_width(width)
                        .desired_rows(1)
                        .min_size(vec2(0.0, height))
                }
                // The field takes the input; the page is drawn below (its own
                // selection covers markup that's hidden, and colours).
                let out = ui
                    .scope(|ui| {
                        ui.set_opacity(0.0);
                        if readonly {
                            let mut ro: &str = doc.text.as_str();
                            edit(&mut ro, id, body, height).layouter(&mut layouter).show(ui)
                        } else {
                            edit(&mut doc.text, id, body, height).layouter(&mut layouter).show(ui)
                        }
                    })
                    .inner;
                changed = out.response.response.changed();
                crate::widgets::drag_autoscroll(ui, id, view);
                let Some((page, laid)) = laid.borrow_mut().take() else {
                    return;
                };
                live.borrow_mut().column.drawn = Some((page.clone(), laid.clone()));
                let now_tall = laid.galley.size().y;
                if now_tall != tall {
                    ui.data_mut(|d| d.insert_temp(id.with("tall"), now_tall));
                    ui.ctx().request_repaint();
                }
                let origin = egui::emath::GuiRounding::round_to_pixels(out.galley_pos, ui.ctx().pixels_per_point());
                let origin = origin.to_vec2();
                if let Some(cr) = out.cursor_range {
                    let b = page.byte_of(cr.primary.index.0);
                    let l = page.line_of(b);
                    let col = page.char_of(b) - page.char_of(page.lines[l].at.start);
                    caret = Some((l + 1, col + 1));
                }
                let moved = page.bytes.len() as isize - len as isize;
                let to = |c: usize| page.byte_of((c as isize + moved).max(0) as usize);
                let sel = near.map(|(a, b)| (to(a), to(b)));

                // Only what's in view is painted.
                let seen = egui::Rangef::new(view.top() - origin.y, view.bottom() - origin.y);
                let in_view = |i: usize| laid.span(i).intersects(seen);
                let first = (0..page.lines.len()).find(|i| in_view(*i)).unwrap_or(0);
                let last = (first..page.lines.len())
                    .take_while(|i| in_view(*i))
                    .last()
                    .unwrap_or(first);
                let bytes = page.lines[first].at.start..page.lines[last].at.end + 1;
                let mut under: Vec<egui::Shape> = Vec::new();
                let mut over: Vec<(egui::Pos2, &str, FontId, Color32)> = Vec::new();
                // Callouts' first lines, and where their names end.
                let mut named: Vec<(usize, f32)> = Vec::new();
                let p = ui.painter().clone();
                let rects = |r: &Range<usize>| -> Vec<Rect> {
                    let rs = laid.rects(page.char_of(r.start), page.char_of(r.end));
                    rs.into_iter().map(|r| r.translate(origin)).collect()
                };
                let place = |b: usize| {
                    let cur = CCursor {
                        index: page.char_of(b).into(),
                        prefer_next_row: true,
                    };
                    laid.galley.pos_from_cursor(cur).translate(origin)
                };

                if let Some(l) = gone_to.filter(|l| *l < page.lines.len()) {
                    let y = laid.span(l);
                    let r = Rect::from_x_y_ranges(view.x_range(), y.min + origin.y..=y.max + origin.y);
                    under.push(egui::Shape::rect_filled(r, 0.0, c.current));
                }
                for (k, h) in hits
                    .iter()
                    .enumerate()
                    .filter(|(_, h)| h.bytes.start < bytes.end && h.bytes.end > bytes.start)
                {
                    let wash = t
                        .accent
                        .gamma_multiply(if current_hit == Some(k) { 0.45 } else { 0.18 });
                    for r in laid.rects(h.chars.0, h.chars.1) {
                        under.push(egui::Shape::rect_filled(r.translate(origin), 2.0, wash));
                    }
                }
                for (r, lit) in page.washes.iter().filter(|(r, _)| bytes.contains(&r.start)) {
                    if matches!(page.lines[page.line_of(r.start)].kind, Kind::Table(_)) {
                        continue;
                    }
                    let wash = match lit {
                        true => t.warn.gamma_multiply(0.28),
                        false => t.text.gamma_multiply(0.07),
                    };
                    for r in rects(r) {
                        let h = r.height().min(19.0);
                        let at = pos2(r.center().x, r.center().y - RISE);
                        let r = Rect::from_center_size(at, vec2(r.width() + 2.0 * WASH, h));
                        under.push(egui::Shape::rect_filled(r, CornerRadius::same(4), wash));
                    }
                }
                // Code blocks, and their language at the top right.
                for b in page
                    .codes
                    .iter()
                    .filter(|b| b.lines.start <= last && b.lines.end > first)
                {
                    let l = &page.lines[b.lines.start];
                    let x = origin.x + l.quote as f32 * QUOTE + l.depth as f32 * LIST;
                    let (top, end) = (laid.span(b.lines.start).min, laid.span(b.lines.end - 1).max);
                    let r = Rect::from_min_max(pos2(x, top + origin.y), pos2(origin.x + laid.width, end + origin.y));
                    under.push(egui::Shape::rect_filled(
                        r,
                        CornerRadius::same(8),
                        t.text.gamma_multiply(0.05),
                    ));
                    if !b.lang.is_empty() && !touches(sel, &b.at) {
                        p.text(
                            r.right_top() + vec2(-10.0, 6.0),
                            Align2::RIGHT_TOP,
                            &b.lang,
                            theme::regular(11.0),
                            c.dim,
                        );
                    }
                }
                // Callouts: a wash of their colour, and their name.
                for (lines, kind, at) in &page.callouts {
                    if lines.start > last || lines.end <= first {
                        continue;
                    }
                    let l = &page.lines[lines.start];
                    let x = origin.x + (l.quote as f32 - 1.0) * QUOTE + l.depth as f32 * LIST;
                    let (top, end) = (laid.span(lines.start).min, laid.span(lines.end - 1).max);
                    let r = Rect::from_min_max(
                        pos2(x, top + origin.y - CALLOUT),
                        pos2(origin.x + laid.width, end + origin.y + CALLOUT),
                    );
                    let (colour, icon, name) = callout(t, *kind);
                    under.push(egui::Shape::rect_filled(
                        r,
                        CornerRadius::same(6),
                        colour.gamma_multiply(0.09),
                    ));
                    let bar = Rect::from_min_size(r.min, vec2(3.0, r.height()));
                    let round = CornerRadius {
                        nw: 6,
                        ne: 0,
                        sw: 6,
                        se: 0,
                    };
                    under.push(egui::Shape::rect_filled(bar, round, colour));
                    if !touches(sel, at) {
                        let y = laid.span(lines.start).center() + origin.y - RISE;
                        let left = x + QUOTE;
                        over.push((pos2(left, y), icon, theme::regular(16.0), colour));
                        let name = crate::i18n::tr(name);
                        let font = theme::semibold(SIZE);
                        let wide = p.layout_no_wrap(name.to_string(), font.clone(), colour).size().x;
                        named.push((lines.start, left + 23.0 + wide));
                        over.push((pos2(left + 23.0, y), name, font, colour));
                    }
                }
                // Quotes' bars, joined from line to line.
                for i in first..=last {
                    let q = page.lines[i].quote;
                    let next = page.lines.get(i + 1).map_or(0, |l| l.quote);
                    let y = laid.span(i);
                    for k in 0..q {
                        let named = page.callouts.iter().find(|(l, ..)| l.contains(&i));
                        if named.is_some_and(|(l, ..)| page.lines[l.start].quote == k + 1) {
                            continue;
                        }
                        let end = if next > k { laid.span(i + 1).min } else { y.max };
                        let x = origin.x + k as f32 * QUOTE;
                        let r = Rect::from_min_max(pos2(x, y.min + origin.y), pos2(x + 3.0, end + origin.y));
                        let top = if i > 0 && page.lines[i - 1].quote > k { 0 } else { 2 };
                        let low = if next > k { 0 } else { 2 };
                        let round = CornerRadius {
                            nw: top,
                            ne: top,
                            sw: low,
                            se: low,
                        };
                        under.push(egui::Shape::rect_filled(r, round, t.text3.gamma_multiply(0.45)));
                    }
                }
                for (i, l) in page.lines.iter().enumerate().take(last + 1).skip(first) {
                    if l.kind == Kind::Rule && !touches(sel, &l.at) {
                        let x = origin.x + l.quote as f32 * QUOTE + l.depth as f32 * LIST;
                        let y = laid.span(i).center() + origin.y;
                        under.push(egui::Shape::hline(
                            x..=origin.x + laid.width,
                            y,
                            Stroke::new(1.0, t.border),
                        ));
                    }
                }
                // The selection, over what's behind the text.
                let picked = out.cursor_range.map(|r| r.as_sorted_char_range());
                let picked = picked.map(|r| (r.start.0, r.end.0)).filter(|(a, b)| a < b);
                let wash = ui.visuals().selection.bg_fill;
                let chosen = |r: &Range<usize>| {
                    picked.is_some_and(|(a, b)| page.byte_of(a) <= r.start && page.byte_of(b) >= r.end)
                };
                let mut galley = laid.galley.clone();
                if let Some((a, b)) = picked {
                    // Tables, rules and callouts' names stand in for their
                    // lines' text.
                    let reach = |i: usize| {
                        let l = &page.lines[i];
                        let x = l.quote as f32 * QUOTE + l.depth as f32 * LIST;
                        match l.kind {
                            Kind::Table(k) => laid.grids[k].as_ref().map(|g| x + g.widths.iter().sum::<f32>()),
                            Kind::Rule if !touches(sel, &l.at) => Some(laid.width),
                            _ => named
                                .iter()
                                .find(|(n, _)| *n == i)
                                .map(|(_, x)| x - origin.x + LINE / 2.0),
                        }
                    };
                    for r in laid.selected(a, b, reach) {
                        let r = r.translate(origin);
                        if r.intersects(view) {
                            under.push(egui::Shape::rect_filled(r, 0, wash));
                        }
                    }
                    galley = laid.lit(a, b, ui.visuals().selection.stroke.color);
                }
                p.add(egui::Shape::Vec(under));
                p.galley(origin.to_pos2(), galley, t.text);
                for (at, text, font, colour) in over {
                    p.text(at, Align2::LEFT_CENTER, text, font, colour);
                }

                for b in page.bullets.iter().filter(|b| bytes.contains(b)) {
                    if !touches(sel, &(*b..*b + 1)) {
                        let r = place(*b);
                        // A dot, a ring inside it, a small square inside that.
                        let at = pos2(r.left() + 3.0, r.center().y - RISE);
                        match page.lines[page.line_of(*b)].depth {
                            0 | 1 => p.circle_filled(at, 2.4, c.text2),
                            2 => p.circle_stroke(at, 2.2, Stroke::new(1.1, c.text2)),
                            _ => p.rect_filled(Rect::from_center_size(at, vec2(4.0, 4.0)), 0, c.text2),
                        };
                    }
                }
                for (at, on) in page.tasks.iter().filter(|(at, _)| bytes.contains(&at.start)) {
                    if touches(sel, at) {
                        continue;
                    }
                    let r = place(at.start);
                    let r = Rect::from_min_size(pos2(r.left(), r.center().y - RISE - 7.5), vec2(15.0, 15.0));
                    let resp = ui.interact(r.expand(3.0), id.with(("task", at.start)), Sense::click_and_drag());
                    task_box(&p, t, r, *on, resp.hovered());
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.clicked() && !readonly {
                        tick = Some((at.start + 1, !on));
                    }
                }
                for (k, g) in laid.grids.iter().enumerate() {
                    let tb = &page.tables[k];
                    let Some(g) = g.as_ref().filter(|_| tb.lines.start <= last && tb.lines.end > first) else {
                        continue;
                    };
                    let l = &page.lines[tb.lines.start];
                    let x = origin.x + l.quote as f32 * QUOTE + l.depth as f32 * LIST;
                    paint_table(&p, t, tb, g, x, |line| laid.span(line).min + origin.y);
                    let at = ui.input(|i| i.pointer.interact_pos());
                    if out.response.response.clicked()
                        && let Some(at) = at.filter(|at| view.contains(*at))
                        && let Some(c) = cell_at(&page, tb, g, at - vec2(x, 0.0), |line| laid.span(line).min + origin.y)
                    {
                        cell = Some(c);
                    }
                }
                for (k, size, below) in &laid.pics {
                    let pic = &page.pics[*k];
                    if !bytes.contains(&pic.at.start) && !*below {
                        continue;
                    }
                    let r = if *below {
                        let i = page.line_of(pic.at.start);
                        Rect::from_min_size(
                            pos2(place(pic.at.start).left(), laid.span(i).max + origin.y + 5.0),
                            *size,
                        )
                    } else {
                        let r = place(pic.at.start);
                        Rect::from_min_size(pos2(r.left() - size.x, r.top() + 5.0), *size)
                    };
                    let live = live.borrow();
                    if let Some((path, _)) = sizes.get(&pic.to)
                        && let Some(Shown {
                            slot: Slot::Ready(tex, _),
                            ..
                        }) = live.shown.get(path)
                    {
                        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                        p.add(
                            egui::epaint::RectShape::filled(r, CornerRadius::same(6), Color32::WHITE)
                                .with_texture(tex.id(), uv),
                        );
                    } else {
                        p.rect_filled(r, CornerRadius::same(6), t.text.gamma_multiply(0.05));
                    }
                    if chosen(&pic.at) {
                        p.rect_filled(r, CornerRadius::same(6), wash);
                    }
                    if !readonly && with_width(&doc.text[pic.at.clone()], None).is_some() {
                        let most = body - (r.left() - origin.x) - 4.0;
                        match size_handles(ui, &p, t, id.with(("size", *k)), r, most, edges) {
                            Some(Pull::To(wide)) => {
                                held = Some(Sizing {
                                    note: key.clone(),
                                    at: pic.at.start,
                                    wide,
                                });
                            }
                            Some(Pull::Done(wide)) => sized = Some((pic.at.clone(), Some(wide))),
                            Some(Pull::Reset) => sized = Some((pic.at.clone(), None)),
                            None => {}
                        }
                    }
                }
                // Links, unless the cursor is in one (then it's being edited).
                for (n, l) in page.links.iter().enumerate() {
                    let table = page.tables.iter().zip(&laid.grids);
                    let hidden = table
                        .into_iter()
                        .any(|(t, g)| g.is_some() && t.at.contains(&l.at.start));
                    if !bytes.contains(&l.at.start) || touches(sel, &l.at) || hidden {
                        continue;
                    }
                    for (k, r) in rects(&l.text).into_iter().enumerate() {
                        let resp = ui.interact(r, id.with(("link", n, k)), Sense::click());
                        if resp.hovered() {
                            p.hline(r.x_range(), r.bottom() - 4.0, Stroke::new(1.0, t.accent));
                        }
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.clicked() {
                            follow = Some(l.to.clone());
                        }
                    }
                }

                if let Some(v) = &typing {
                    // What it wrote lit faintly (what goes, red), its caret,
                    // and its name past the line's end.
                    let p = p.with_clip_rect(view);
                    let wash = |(a, b): (usize, usize), color: Color32| {
                        if b > a {
                            let (from, to) = (page.line_of(page.byte_of(a)), page.line_of(page.byte_of(b)));
                            let y = laid.span(from).min + origin.y..=laid.span(to).max + origin.y;
                            let x = origin.x - 10.0..=origin.x + laid.width + 10.0;
                            p.rect_filled(Rect::from_x_y_ranges(x, y), CornerRadius::same(6), color);
                        }
                    };
                    wash(v.typed, t.accent.gamma_multiply(0.05));
                    if let Some(d) = v.doomed {
                        wash(d, t.neg.gamma_multiply(0.16));
                    }
                    let r = laid.caret(CCursor::new(v.caret)).translate(origin);
                    p.rect_filled(r, 1, t.accent);
                    let end = page.lines[page.line_of(page.byte_of(v.caret))].at.end;
                    let eol = laid
                        .galley
                        .pos_from_cursor(CCursor::new(page.char_of(end)))
                        .translate(origin);
                    let x = if (eol.center().y - r.center().y).abs() < LINE / 2.0 {
                        eol.right()
                    } else {
                        r.right()
                    };
                    let at = pos2(x + 14.0, r.center().y - 10.0);
                    crate::chart::agent::pill_at(&p, t, at, &v.agent, 1.0);
                    ui.scroll_to_rect(r.expand2(vec2(0.0, LINE * 3.0)), None);
                }

                // A new line goes up from the bottom edge.
                if let Some(cr) = out.cursor_range.filter(|_| rise || changed) {
                    let r = laid.galley.pos_from_cursor(cr.primary).translate(origin);
                    if let Some(to) = super::keep_clear(r, view, LINE, rise) {
                        ui.scroll_to_rect(to, None);
                    }
                }

                // The cursor: as tall as the text it's in, not as the row.
                if let Some(cr) = out.cursor_range.filter(|r| r.is_empty() && !readonly)
                    && ui.memory(|m| m.has_focus(id))
                    && (ui.input(|i| i.focused) || live.borrow().still.is_some())
                {
                    let mut live = live.borrow_mut();
                    let now = ui.input(|i| i.time);
                    let is = (cr.primary.index.0, page.bytes.len());
                    if (live.caret.0, live.caret.1) != is || ui.input(|i| i.pointer.any_pressed()) {
                        live.caret = (is.0, is.1, now);
                    }
                    let (on, wake) = blink(if live.still.is_some() { 0.0 } else { now - live.caret.2 });
                    if on > 0.0 {
                        let r = laid.caret(cr.primary).translate(origin);
                        let r = egui::emath::GuiRounding::round_to_pixels(r, ui.ctx().pixels_per_point());
                        p.rect_filled(r, 1, t.accent.gamma_multiply(on));
                    }
                    ui.ctx().request_repaint_after_secs(wake);
                }

                if let Some((a, b)) = reveal {
                    let at = |ci: usize| laid.galley.pos_from_cursor(CCursor::new(ci)).translate(origin);
                    let spot = at(a).union(at(b));
                    let seen = Rect::from_min_max(pos2(view.left(), view.top() + covered), view.max);
                    if !seen.contains_rect(spot) {
                        ui.scroll_to_rect(spot.expand2(vec2(0.0, view.height() * 0.35)), None);
                    }
                }
                let to = ui.data_mut(|d| d.remove_temp::<usize>(id.with("scroll-to")));
                if let Some(line) = to.filter(|l| *l < page.lines.len()) {
                    let y = laid.span(line);
                    let r = Rect::from_x_y_ranges(view.x_range(), y.min + origin.y - 12.0..=y.max + origin.y);
                    ui.scroll_to_rect(r, Some(egui::Align::Min));
                }
            });
        });
        self.editor.scrolled = (out.state.offset.y, out.inner_rect.height());
        let column = &mut self.editor.live.column;
        column.y = out.state.offset.y;
        if (off || (whole && partly))
            && let Some(b) = &mut column.before
        {
            // (As far as it goes.)
            b.2 = column.y;
        }
        if let Some(cr) = caret {
            self.editor.docs[a].caret = cr;
        }
        if let Some(c) = cell {
            self.select_code(ui.ctx(), id, (c, c));
            self.editor.docs[a].find.reveal = None;
            self.editor.live.held.0 = Some((c, c));
        }
        self.editor.live.sizing = held;
        if let Some((at, wide)) = sized {
            let d = &mut self.editor.docs[a];
            let new = d.text.get(at.clone()).and_then(|m| with_width(m, wide));
            if let Some(new) = new {
                // (The cursor stays where it is in the text.)
                let (s, e) = self.code_selection(ui.ctx(), id);
                let d = &mut self.editor.docs[a];
                let from = d.text[..at.start].chars().count();
                let (was, now) = (d.text[at.clone()].chars().count(), new.chars().count());
                let to = |c: usize| match c {
                    c if c >= from + was => c - was + now,
                    c => c.min(from + now),
                };
                d.text.replace_range(at, &new);
                self.select_code(ui.ctx(), id, (to(s), to(e)));
                self.editor.docs[a].find.reveal = None;
                self.editor.live.near = None;
            }
            ui.ctx().request_repaint();
        }
        if let Some((at, on)) = tick {
            let d = &mut self.editor.docs[a];
            if d.text.as_bytes().get(at).is_some_and(|b| b.is_ascii()) {
                d.text.replace_range(at..at + 1, if on { "x" } else { " " });
            }
        }
        if follow.is_some() {
            match self.editor.live.before {
                Some(b) => self.select_code(ui.ctx(), id, b),
                None => ui.memory_mut(|m| m.surrender_focus(id)),
            }
            self.editor.docs[a].find.reveal = None;
        }
        if self.find_refresh() || changed || sel.is_some_and(|s| s != self.code_selection(ui.ctx(), id)) {
            ui.ctx().request_repaint();
        }
        self.find_bar(ui, t, rect, id);
        // Last: it can open another file.
        if let Some(to) = follow {
            self.follow_link(ui.ctx(), &key, &to);
        }
    }

    /// A link in the note `key` was clicked: the web opens in the browser, a
    /// heading scrolls to it, a file of the Editor's opens here. Nothing
    /// else is opened: a note can come from anywhere.
    fn follow_link(&mut self, ctx: &egui::Context, key: &str, to: &str) {
        if web(to) || to.starts_with("mailto:") {
            ctx.open_url(egui::OpenUrl::new_tab(to));
            return;
        }
        let to = percent_encoding::percent_decode_str(to)
            .decode_utf8_lossy()
            .into_owned();
        let (file, part) = to.split_once('#').unwrap_or((&to, ""));
        if !file.is_empty() {
            let files = self.explorer_files();
            let Some(f) = linked_file(key, file, &files) else {
                self.editor.status = msg!("Couldn't find {file}.");
                return;
            };
            self.open_in_editor(&f);
        }
        if !part.is_empty()
            && let Some(d) = self.editor.docs.get_mut(self.editor.active)
        {
            let slug = |s: &str| -> String {
                let s = s.to_lowercase();
                s.chars().filter(|c| c.is_alphanumeric()).collect()
            };
            let heads = super::outline(&d.text, d.lang);
            d.jump = heads.iter().find(|(_, h, _)| slug(h) == slug(part)).map(|(l, _, _)| *l);
        }
    }
}

/// The Editor's file a link in the note `key` means: a path from the note
/// or from the top, with or without ".md", or just its name.
fn linked_file(key: &str, to: &str, files: &[String]) -> Option<String> {
    let mut parts: Vec<&str> = super::parent_dir(key).split('/').filter(|p| !p.is_empty()).collect();
    for p in to.split(['/', '\\']) {
        match p {
            "" | "." => {}
            ".." => drop(parts.pop()),
            p => parts.push(p),
        }
    }
    let here = parts.join("/");
    let top = to.trim_start_matches("./");
    let same = |f: &&String, want: &str| f.as_str() == want || f.strip_suffix(".md") == Some(want);
    files
        .iter()
        .find(|f| same(f, &here))
        .or_else(|| files.iter().find(|f| same(f, top)))
        .or_else(|| {
            let name = |f: &&String| {
                let base = super::base_name(f);
                base.eq_ignore_ascii_case(top) || base.strip_suffix(".md").is_some_and(|b| b.eq_ignore_ascii_case(top))
            };
            files.iter().find(name)
        })
        .cloned()
}

/// Copies `f` into `dir` under its own name, or with a number when another
/// file has it.
fn keep(dir: &Path, f: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let stem = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = f.extension().unwrap_or_default().to_string_lossy().into_owned();
    let data = std::fs::read(f)?;
    let mut to = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while to.exists() {
        // The same picture again: once is enough.
        if std::fs::read(&to).is_ok_and(|d| d == data) {
            return Ok(to);
        }
        to = dir.join(format!("{stem}-{n}.{ext}"));
        n += 1;
    }
    std::fs::write(&to, data)?;
    Ok(to)
}

/// A link to `file` from a note in `from`: relative when both are in the
/// files folder, so the folder can move; else the whole path.
fn link_to(from: &Path, root: &Path, file: &Path) -> String {
    let path = match (from.strip_prefix(root), file.strip_prefix(root)) {
        (Ok(a), Ok(b)) => {
            let (a, b): (Vec<_>, Vec<_>) = (a.components().collect(), b.components().collect());
            let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
            let up = std::iter::repeat_n("..".to_string(), a.len() - same);
            let down = b[same..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned());
            up.chain(down).collect::<Vec<_>>().join("/")
        }
        _ => file.to_string_lossy().replace('\\', "/"),
    };
    // What would end the link early.
    let mut out = String::new();
    for c in path.chars() {
        match c {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '%' => out.push_str("%25"),
            c => out.push(c),
        }
    }
    out
}

fn callout(t: &Theme, k: BlockQuoteKind) -> (Color32, &'static str, &'static str) {
    match k {
        BlockQuoteKind::Note => (t.accent, ph::INFO, nt!("Note")),
        BlockQuoteKind::Tip => (t.pos, ph::LIGHTBULB, nt!("Tip")),
        BlockQuoteKind::Important => (t.accent, ph::CHAT_CENTERED_TEXT, nt!("Important")),
        BlockQuoteKind::Warning => (t.warn, ph::WARNING, nt!("Warning")),
        BlockQuoteKind::Caution => (t.neg, ph::WARNING_OCTAGON, nt!("Caution")),
    }
}

/// A task's box, as the app's checkboxes look, a little smaller.
fn task_box(p: &egui::Painter, t: &Theme, r: Rect, on: bool, hovered: bool) {
    let edge = if on || hovered { t.accent } else { t.text3 };
    let fill = if on { t.accent } else { Color32::TRANSPARENT };
    p.rect(
        r,
        CornerRadius::same(4),
        fill,
        Stroke::new(1.2, edge),
        egui::StrokeKind::Inside,
    );
    if on {
        let at = |x: f32, y: f32| r.min + vec2(x, y);
        let tick = vec![at(3.8, 7.8), at(6.4, 10.3), at(11.2, 5.0)];
        p.line(tick, Stroke::new(1.7, crate::widgets::ink_on(t.accent)));
    }
}

/// A table over the room its lines left: a ruled grid, the header shaded.
fn paint_table(p: &egui::Painter, t: &Theme, tb: &Table, g: &Grid, x: f32, top: impl Fn(usize) -> f32) {
    let Some(first) = tb.rows.first() else { return };
    let width: f32 = g.widths.iter().sum();
    let line = Stroke::new(1.0, t.border);
    let y0 = top(first.0);
    let end = tb
        .rows
        .last()
        .zip(g.rows.last())
        .map_or(y0, |((l, _), (h, _))| top(*l) + h);
    let all = Rect::from_min_max(pos2(x, y0), pos2(x + width, end));
    let head = Rect::from_min_size(all.min, vec2(width, g.rows[0].0));
    let round = CornerRadius {
        nw: 6,
        ne: 6,
        sw: 0,
        se: 0,
    };
    p.rect_filled(head, round, t.text.gamma_multiply(0.05));
    for (k, ((l, _), (h, cells))) in tb.rows.iter().zip(&g.rows).enumerate() {
        let y = top(*l);
        let mut at = x;
        for (i, cell) in cells.iter().enumerate() {
            let w = g.widths[i];
            p.galley(
                pos2(at + CELL.x + shift(tb, i, w, cell), y + CELL.y + 1.5),
                cell.clone(),
                t.text,
            );
            at += w;
        }
        if k > 0 {
            p.hline(all.x_range(), y, line);
        }
        let _ = h;
    }
    let mut at = x;
    for w in &g.widths[..g.widths.len().saturating_sub(1)] {
        at += w;
        p.vline(at, all.y_range(), line);
    }
    p.rect_stroke(all, CornerRadius::same(6), line, egui::StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Driver;

    /// The markup that's hidden with nothing selected, as text.
    fn hidden(text: &str) -> Vec<&str> {
        let p = Page::read(text, &[]);
        p.marks.iter().map(|m| &text[m.at.clone()]).collect()
    }

    #[test]
    fn markup_is_found_where_it_is() {
        assert_eq!(
            hidden("## Head\n\n**b** *i* ~~s~~ `c` ==l=="),
            ["## ", "**", "**", "*", "*", "~~", "~~", "`", "`", "==", "=="]
        );
        assert_eq!(
            hidden("[a **b**](https://x.example \"t\")"),
            ["[", "**", "**", "](https://x.example \"t\")"]
        );
        assert_eq!(hidden("[[ideas|Ideas]]"), ["[[ideas|", "]]"]);
        assert_eq!(hidden("> one\n> two"), ["> ", "> "]);
        // Not markup: a code block's content, an escaped star's star.
        assert_eq!(hidden("```\n**x** ==y==\n```"), [""; 0]);
        assert_eq!(hidden("\\*x\\*"), ["\\", "\\"]);
    }

    /// A space just typed in a heading is part of it: nothing changes size
    /// or goes into hiding until the next letter.
    #[test]
    fn a_heading_reaches_its_lines_end() {
        for (text, n) in [("# So this ", 2), ("## ", 3), ("- # a  ", 2)] {
            let p = Page::read(text, &[]);
            let from = text.find('#').unwrap();
            assert!(p.style[from..text.len()].iter().all(|s| s & HEADING != 0), "{text:?}");
            let m = p.marks.iter().find(|m| m.at.start == from).unwrap();
            assert_eq!((m.at.len(), m.near.end), (n, text.len()), "{text:?}");
        }
    }

    #[test]
    fn lists_tasks_tables_and_pictures_are_read() {
        let text = "- a\n  - b\n- [x] done\n\n| p | q |\n|:--|--:|\n| 1 | **2** |\n\n![c|200](a%20b.png)\n";
        let p = Page::read(text, &[]);
        assert_eq!(p.lines[1].depth, 2);
        assert_eq!(p.bullets.len(), 2, "the task's box stands for its bullet");
        assert_eq!(p.tasks.len(), 1);
        assert!(p.tasks[0].1);
        let cells: Vec<&str> = p.tables[0]
            .rows
            .iter()
            .flat_map(|(_, c)| c.iter().map(|r| &text[r.clone()]))
            .collect();
        assert_eq!(cells, ["p", "q", "1", "**2**"]);
        assert_eq!((p.pics[0].to.as_str(), p.pics[0].wide), ("a%20b.png", Some(200.0)));
    }

    /// Anything at all can be read, at every step of typing it, in any
    /// alphabet.
    #[test]
    fn half_typed_markdown_never_breaks() {
        let text = "# é **日本** `ю`\n> - [ ] [a](b \"c\") ![x|9](y)\n> > 1. ``` \n\n| ab | ✓ |\n|-|-|\n|*é*|[[w|z]]\n\n```pine\nplot(\"é\")\n```\n---\na: b\n---\n[^1]: n <b>h</b> \\* ==ü==";
        let d = Driver::new("live-any");
        let ends = text.char_indices().map(|(i, _)| i).chain([text.len()]);
        let t = d.app.theme.current;
        let mut ui = Ui::new(d.ctx.clone(), Id::new("any"), egui::UiBuilder::new());
        ui.set_max_width(500.0);
        let ink = Ink {
            c: code_colors(&t),
            t: &t,
        };
        for e in ends {
            for part in [&text[..e], &text[e..]] {
                let p = Page::read(part, &[]);
                for sel in [None, Some((0, 0)), Some((part.len(), part.len()))] {
                    let l = lay(
                        &ui,
                        &ink,
                        &p,
                        part,
                        sel,
                        300.0,
                        &|_| Some(vec2(40.0, 20.0)),
                        &|_| None,
                        None,
                    );
                    assert_eq!(l.galley.end().index.0, part.chars().count(), "{part:?}");
                    assert_eq!(l.rows.len(), p.lines.len());
                }
            }
        }
    }

    #[test]
    fn enter_carries_lists_on() {
        let on = |l: &str| carry_on(l).map(|c| c.unwrap_or("(ends)".into()));
        assert_eq!(on("- a").as_deref(), Some("- "));
        assert_eq!(on("  9. a").as_deref(), Some("  10. "));
        assert_eq!(on("- [x] a").as_deref(), Some("- [ ] "));
        assert_eq!(on("> a").as_deref(), Some("> "));
        assert_eq!(on("- ").as_deref(), Some("(ends)"));
        assert_eq!(on("- [ ] ").as_deref(), Some("(ends)"));
        assert_eq!(on("plain"), None);
        assert_eq!(on("**bold** start"), None);
        assert_eq!(on("2026 was"), None);
    }

    /// `[` and `]` are the selection, `|` the cursor.
    fn emphasized(from: &str, style: u16) -> String {
        let at = |c: char| {
            from.chars()
                .filter(|x| *x == c || !"[]|".contains(*x))
                .position(|x| x == c)
        };
        let mut text: String = from.chars().filter(|c| !"[]|".contains(*c)).collect();
        let (s, e) = match at('|') {
            Some(c) => (c, c),
            None => (at('[').unwrap(), at(']').unwrap()),
        };
        let page = Page::read(&text, &[]);
        let (s, e) = emphasize(&mut text, &page, s, e, style);
        let mut out: Vec<char> = text.chars().collect();
        if s == e {
            out.insert(s, '|');
        } else {
            out.insert(e, ']');
            out.insert(s, '[');
        }
        out.into_iter().collect()
    }

    #[test]
    fn bold_goes_on_and_off() {
        let b = |t: &str| emphasized(t, BOLD);
        let i = |t: &str| emphasized(t, ITALIC);
        assert_eq!(b("a [bé] c"), "a **[bé]** c");
        // Off again, however much of the marks is selected with it.
        for t in [
            "a **[bé]** c",
            "a [**bé**] c",
            "a **[bé**] c",
            "a [**bé]** c",
            "a[ **bé** ]c",
            "a *[*bé*]* c",
        ] {
            assert_eq!(b(t), "a [bé] c", "{t}");
        }
        // Some of a bold phrase, and more than one.
        assert_eq!(b("**one [two] three**"), "**one** [two] **three**");
        assert_eq!(b("**one [two]**"), "**one** [two]");
        assert_eq!(b("[**one** two]"), "**[one two]**");
        assert_eq!(b("**one**[ two]"), "**one** **[two]**");
        // Italic inside bold is its own, and the other way round.
        assert_eq!(i("a **[bé]** c"), "a ***[bé]*** c");
        assert_eq!(i("a ***[bé]*** c"), "a **[bé]** c");
        assert_eq!(b("a ***[bé]*** c"), "a *[bé]* c");
        assert_eq!(i("a [*bé*] c"), "a [bé] c");
        // Marks never cross other markup.
        assert_eq!(b("[a *b] c*"), "**[a** ***b]** c*");
        assert_eq!(b("[see `a]b` x"), "**[see `ab`]** x");
        // Each line has its own, and none around its marker.
        assert_eq!(b("[- one\n- two]"), "- **[one**\n- **two]**");
        assert_eq!(b("[- **one**\n- **two**]"), "- [one\n- two]");
        assert_eq!(b("[# one]"), "# **[one]**");
        assert_eq!(b("```\n[a]\n```"), "```\n[a]\n```");
    }

    #[test]
    fn bold_at_the_cursor() {
        let b = |t: &str| emphasized(t, BOLD);
        // Typing: on, off with nothing written, and out at the end.
        assert_eq!(b("a |"), "a **|**");
        assert_eq!(b("a **|** c"), "a | c");
        assert_eq!(b("a **bé|**"), "a **bé**|");
        assert_eq!(b("a **bé |**"), "a **bé** |");
        assert_eq!(b("a **bé**|"), "a **bé|**");
        // Anywhere else in it, the phrase is plain again.
        assert_eq!(b("a **on|e two** c"), "a on|e two c");
        assert_eq!(b("a **|one** c"), "a |one c");
        assert_eq!(emphasized("a *on|e* c", ITALIC), "a on|e c");
        assert_eq!(emphasized("a **on|e** c", ITALIC), "a **on*|*e** c");
    }

    #[test]
    fn a_notes_end_scrolls_up() {
        let text = "line\n\n".repeat(60);
        let (mut d, id) = note("live-room", text.trim_end());
        let n = text.trim_end().chars().count();
        pick(&mut d, id, n, n);
        // (The scroll to the cursor comes to rest first.)
        for _ in 0..60 {
            d.frame(vec![]);
        }
        d.app.editor.minimap_to = Some(1e6);
        for _ in 0..5 {
            d.frame(vec![]);
        }
        let (offset, view) = d.app.editor.scrolled;
        let tall: f32 = d.ctx.data(|x| x.get_temp(id.with("tall"))).unwrap();
        let end = 22.0 + tall - offset;
        assert!(end > LINE && end < view * 0.4, "{end} of {view}");
        // Written there, it stays there.
        d.frame(vec![egui::Event::Text("more".into())]);
        d.frame(vec![]);
        assert_eq!(d.app.editor.scrolled.0, offset);
    }

    #[test]
    fn links_to_pictures_are_from_the_note() {
        let l = |from: &str, file: &str| link_to(Path::new(from), Path::new("/w"), Path::new(file));
        assert_eq!(l("/w", "/w/attachments/a b.png"), "attachments/a%20b.png");
        assert_eq!(l("/w/x/y", "/w/attachments/a.png"), "../../attachments/a.png");
        assert_eq!(l("/w", "/other/a(1).png"), "/other/a%281%29.png");
    }

    #[test]
    fn links_open_only_the_editors_files() {
        let files = ["ideas.md".to_string(), "x/plan.md".into(), "x/a.pine".into()];
        let l = |key: &str, to: &str| linked_file(key, to, &files);
        assert_eq!(l("n.md", "ideas").as_deref(), Some("ideas.md"));
        assert_eq!(l("x/n.md", "a.pine").as_deref(), Some("x/a.pine"));
        assert_eq!(l("x/n.md", "../ideas.md").as_deref(), Some("ideas.md"));
        assert_eq!(l("n.md", "Plan").as_deref(), Some("x/plan.md"));
        assert_eq!(l("n.md", "../../etc/passwd"), None);
    }

    /// A note open in the app, its panel tall.
    fn note(name: &str, text: &str) -> (Driver, Id) {
        let mut d = Driver::new(name);
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("n.md"), text).unwrap();
        d.app.open_in_editor("n.md");
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        d.app.layout.panel_h = 420.0;
        for _ in 0..60 {
            d.frame(vec![]);
        }
        (d, Id::new(("code", "n.md")))
    }

    fn pick(d: &mut Driver, id: Id, a: usize, b: usize) {
        let ctx = d.ctx.clone();
        d.app.select_code(&ctx, id, (a, b));
        ctx.memory_mut(|m| m.request_focus(id));
        d.frame(vec![]);
        d.frame(vec![]);
    }

    #[test]
    fn a_note_is_written_in_place() {
        use egui::{Event, Key, Modifiers};
        let (mut d, id) = note("live-write", "# Plan\n\n- [ ] wait\n- one");
        let text = |d: &Driver| d.app.editor.docs[0].text.clone();
        // Enter carries the list on, and a second one ends it.
        pick(&mut d, id, 24, 24);
        d.key(Key::Enter, Modifiers::NONE);
        d.frame(vec![Event::Text("two".into())]);
        assert_eq!(text(&d), "# Plan\n\n- [ ] wait\n- one\n- two");
        d.key(Key::Enter, Modifiers::NONE);
        d.key(Key::Enter, Modifiers::NONE);
        assert_eq!(text(&d), "# Plan\n\n- [ ] wait\n- one\n- two\n");
        // Tab puts an item inside the one above, Shift Tab takes it out.
        pick(&mut d, id, 30, 30);
        d.key(Key::Tab, Modifiers::NONE);
        assert!(text(&d).contains("- one\n  - two"), "{}", text(&d));
        d.key(Key::Tab, Modifiers::SHIFT);
        assert!(text(&d).contains("- one\n- two"), "{}", text(&d));
        // Bold by Ctrl B, with the files still beside it.
        let files = d.app.editor.sidebar;
        pick(&mut d, id, 22, 25);
        d.key(Key::B, Modifiers::COMMAND);
        assert!(text(&d).contains("**"), "{}", text(&d));
        assert_eq!(d.app.editor.sidebar, files);
    }

    #[test]
    fn a_task_is_ticked_by_a_click() {
        let (mut d, _) = note("live-tick", "- [ ] wait for it\n");
        let r = d.app.editor.live.area.expect("the note");
        // Its box: at the left of the page, on the first row.
        let body = (r.width() - 48.0).min(MEASURE);
        let left = r.left() + ((r.width() - body) / 2.0).max(24.0);
        d.click(pos2(left + 9.0, r.top() + 22.0 + LINE / 2.0));
        d.frame(vec![]);
        assert_eq!(d.app.editor.docs[0].text, "- [x] wait for it\n");
        // The box stays a box: the cursor didn't go into it.
        for _ in 0..40 {
            d.frame(vec![]);
        }
        assert_eq!(d.app.editor.live.near, None);
    }

    #[test]
    fn selecting_moves_nothing() {
        let (mut d, id) = note("live-select", "one **two** three\n\n## Four\n\nfive");
        pick(&mut d, id, 0, 0);
        let len = d.app.editor.docs[0].text.chars().count();
        let before = d.app.editor.live.near;
        pick(&mut d, id, 0, len);
        assert_eq!(d.app.editor.live.near, before, "no markup comes out");
        // The cursor in bold shows its stars.
        pick(&mut d, id, 7, 7);
        assert_eq!(d.app.editor.live.near, Some((7, 7)));
    }

    /// A selection is drawn row by row, as the code's is.
    #[test]
    fn a_selection_follows_its_lines() {
        let text = "a much longer first line\n\nshort";
        let (mut d, id) = note("live-rows", text);
        pick(&mut d, id, 2, text.len());
        let wash = d.ctx.global_style().visuals.selection.bg_fill;
        let rows: Vec<Rect> = d
            .filled_rects()
            .into_iter()
            .filter(|(_, c)| *c == wash)
            .map(|(r, _)| r)
            .collect();
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert!(rows[0].left() > rows[1].left() && rows[1].left() == rows[2].left());
        assert!(rows[0].right() > rows[2].right() && rows[2].right() > rows[1].right());
        assert!(rows[1].width() > 6.0, "an empty line shows too");
        assert!((rows[0].bottom() - rows[1].top()).abs() < 0.1 && (rows[1].bottom() - rows[2].top()).abs() < 0.1);
    }

    #[test]
    fn pictures_are_kept_and_shown() {
        let (mut d, id) = note("live-pictures", "# Note\n");
        let from = d.dir.join("my shot.png");
        image::RgbaImage::new(60, 30).save(&from).unwrap();
        pick(&mut d, id, 7, 7);
        let ctx = d.ctx.clone();
        for _ in 0..2 {
            // The same one twice is kept once.
            d.app.add_pictures(&ctx, id, &[from.clone(), d.dir.join("notes.txt")]);
        }
        assert_eq!(std::fs::read_dir(d.app.attachments_dir()).unwrap().count(), 1);
        assert!(
            d.app.editor.docs[0]
                .text
                .contains("![my shot](attachments/my%20shot.png)\n"),
            "{}",
            d.app.editor.docs[0].text
        );
        d.wait(|a| {
            a.editor
                .live
                .shown
                .values()
                .any(|s| matches!(s.slot, Slot::Ready(_, z) if z == vec2(60.0, 30.0)))
        });
        // The explorer has them too: the folder last, each opening as a
        // picture, which is never saved over.
        let (at, note) = (d.text_rect("attachments"), d.text_rects("n.md"));
        let at = at.expect("the folder");
        assert!(
            note.iter().any(|n| n.left() < at.right() && n.bottom() <= at.top()),
            "{at:?} {note:?}"
        );
        d.click(at.center());
        for _ in 0..30 {
            d.frame(vec![]);
        }
        let pic = d.text_rect("my shot.png").expect("the picture's row");
        d.click(pic.center());
        d.frame(vec![]);
        assert_eq!(d.app.editor.doc().unwrap().lang, crate::scripting::Lang::Image);
        let file = d.app.attachments_dir().join("my shot.png");
        let was = std::fs::read(&file).unwrap();
        assert!(!d.app.save_script());
        assert_eq!(std::fs::read(&file).unwrap(), was);
        // By its full path, as another app writes it (`file:///C:/…` on
        // Windows).
        let full = file.to_string_lossy().replace('\\', "/").replace(' ', "%20");
        let uri = format!("file:///{}", full.trim_start_matches('/'));
        assert_eq!(d.app.picture_file("n.md", &uri), Some(file.clone()));
        // Never another computer's folder.
        assert!(on_the_network(Path::new("//host/share/a.png")) && on_the_network(Path::new(r"\\host\share\a.png")));
        assert_eq!(d.app.picture_file("n.md", "//host/share/none.png"), None);
        // One on the web is a link, never fetched.
        assert_eq!(d.app.picture_file("n.md", "https://x.example/a.png"), None);
    }

    #[test]
    fn a_pictures_width_and_its_markup() {
        let w = |m: &str, wide: Option<f32>| with_width(m, wide);
        assert_eq!(
            w("![a b](x/a%20b.png)", Some(300.4)).as_deref(),
            Some("![a b|300](x/a%20b.png)")
        );
        assert_eq!(w("![a|200](a.png)", Some(300.0)).as_deref(), Some("![a|300](a.png)"));
        assert_eq!(w("![a|200x90](a.png)", None).as_deref(), Some("![a](a.png)"));
        assert_eq!(w("![a|b](a.png)", Some(50.0)).as_deref(), Some("![a|b|50](a.png)"));
        assert_eq!(w("![[a.png]]", Some(50.0)).as_deref(), Some("![[a.png|50]]"));
        assert_eq!(w("![[a.png|20]]", None).as_deref(), Some("![[a.png]]"));
        assert_eq!(w("![a][b]", Some(50.0)), None);

        let m = ["![a](a.png)".to_string()];
        assert_eq!(without("x\n![a](a.png)\ny ![a](a.png) z\n", &m), "x\ny  z\n");

        let cut = |t: &str, sel: (usize, usize), ahead: bool| {
            let p = Page::read(t, &[]);
            picture_cut(t, &p, sel, ahead).map(|r| format!("{}{}", &t[..r.start], &t[r.end..]))
        };
        let t = "x\n![a](a.png)\ny";
        assert_eq!(cut(t, (13, 13), false).as_deref(), Some("x\ny"));
        assert_eq!(cut(t, (2, 2), true).as_deref(), Some("x\ny"));
        assert_eq!(cut("x\n![a](a.png)", (13, 13), false).as_deref(), Some("x"));
        assert_eq!(cut("x ![a](a.png) y", (13, 13), false).as_deref(), Some("x  y"));
        // Half of it selected: all of it goes. Inside it, text is text.
        assert_eq!(cut(t, (0, 6), false).as_deref(), Some("\ny"));
        assert_eq!(cut(t, (4, 5), false), None);
        assert_eq!(cut(t, (8, 8), false), None);
        assert_eq!(cut(t, (2, 2), false), None);
    }

    #[test]
    fn a_picture_is_dragged_wider_and_goes_with_its_file() {
        let (mut d, id) = note("live-size", "# Note\n");
        let from = d.dir.join("shot.png");
        image::RgbaImage::new(200, 100).save(&from).unwrap();
        pick(&mut d, id, 7, 7);
        let ctx = d.ctx.clone();
        d.app.add_pictures(&ctx, id, std::slice::from_ref(&from));
        d.wait(|a| (a.editor.live.shown.values()).any(|s| matches!(s.slot, Slot::Ready(..))));
        pick(&mut d, id, 0, 0);
        for _ in 0..40 {
            d.frame(vec![]);
        }
        // Its right edge, by where it's laid out.
        let r = d.app.editor.live.area.expect("the note");
        let left = r.left() + ((r.width() - (r.width() - 48.0).min(MEASURE)) / 2.0).max(24.0);
        let line = d.text_rect("shot.png").is_some();
        assert!(!line, "its folder is shut");
        let edge = (0..40)
            .map(|k| pos2(left + 199.0, r.top() + 60.0 + 4.0 * k as f32))
            .find(|at| {
                d.move_to(*at);
                d.frame(vec![]);
                d.frame(vec![]);
                d.ctx.output(|o| o.cursor_icon) == egui::CursorIcon::ResizeHorizontal
                    || d.ctx.interaction_snapshot(|i| {
                        i.hovered.iter().any(|h| *h == id.with(("size", 0usize)).with(0usize))
                    })
            })
            .expect("an edge to grab");
        d.drag(edge, edge + vec2(-80.0, 0.0));
        let text = d.app.editor.docs[0].text.clone();
        assert_eq!(text, "# Note\n![shot|120](attachments/shot.png)\n");
        // Undone as one step.
        d.frame(vec![]);
        d.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(d.app.editor.docs[0].text, "# Note\n![shot](attachments/shot.png)\n");
        // The file deleted: every note that shows it lets it go.
        d.app.save_script();
        let root = d.app.scripts_dir();
        std::fs::write(
            root.join("other.md"),
            "a\n![x|50](attachments/shot.png)\nb ![y](no.png)\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("notes/deep")).unwrap();
        let up = "a\n![x](../../attachments/shot.png)\nb\n";
        std::fs::write(root.join("notes/deep/plan.md"), up).unwrap();
        d.app.delete_rows(&["attachments/shot.png".to_string()]);
        let left = std::fs::read_to_string(root.join("notes/deep/plan.md")).unwrap();
        assert_eq!(left, "a\nb\n", "a note in a folder names it with ..");
        assert_eq!(d.app.editor.docs[0].text, "# Note\n");
        assert_eq!(std::fs::read_to_string(root.join("n.md")).unwrap(), "# Note\n");
        assert_eq!(
            std::fs::read_to_string(root.join("other.md")).unwrap(),
            "a\nb ![y](no.png)\n"
        );
    }

    #[test]
    fn a_new_line_comes_up_from_the_bottom() {
        let text = "line\n\n".repeat(60);
        let (mut d, id) = note("live-rise", text.trim_end());
        let n = text.trim_end().chars().count();
        pick(&mut d, id, n, n);
        for _ in 0..60 {
            d.frame(vec![]);
        }
        for _ in 0..3 {
            d.key(Key::Enter, Modifiers::NONE);
        }
        for _ in 0..60 {
            d.frame(vec![]);
        }
        let (offset, view) = d.app.editor.scrolled;
        let tall: f32 = d.ctx.data(|x| x.get_temp(id.with("tall"))).unwrap();
        let end = 22.0 + tall - offset;
        assert!(end > view * 0.4 && end < view * 0.65, "{end} of {view}");
    }

    /// A long note stays quick to draw.
    #[test]
    #[ignore = "a timing"]
    fn a_long_note_is_quick() {
        let part = "## Head\n\nSome **bold** text with `code` and a [link](x.md) that goes on for a while, to wrap.\n\n- a\n- [ ] b\n\n| a | b |\n|-|-|\n| 1 | 2 |\n\n```pine\nplot(close)\n```\n\n";
        let (mut d, id) = note("live-long", &part.repeat(200));
        pick(&mut d, id, 40, 40);
        let t0 = Instant::now();
        for _ in 0..50 {
            d.frame(vec![]);
        }
        eprintln!("{:?} a frame, {} lines", t0.elapsed() / 50, 200 * 15);
    }
}
