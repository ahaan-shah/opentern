//! The Script Editor tab, laid out like a small IDE: an explorer (the
//! workspace's scripts, plus the read-only Pine source of built-ins), open
//! files as tabs, a code view with line numbers, the current line and error
//! lines marked, Run (Ctrl+Enter: save and put on the chart, or update it),
//! auto-indent, Ctrl+/ or Ctrl+K comments, Find and Replace (`find.rs`), a console whose "Line N" errors jump to the
//! line, and a status bar. Files can also be edited in your own editor: the
//! chart reloads when they change.

use crate::app::App;
use crate::desk::{Side, fold_button};
use crate::i18n::{msg, tr, trf, trm};
use crate::icons::ph;
use crate::keys::{Action, Ed};
use crate::motion;
use crate::scripting::Lang;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use egui::{Align2, Color32, CornerRadius, FontId, Id, Key, Modifiers, Rect, Sense, Stroke, Ui, pos2, vec2};
use opentern_core::versions::By;
use std::time::SystemTime;

mod agent;
mod arrange;
pub(crate) mod ask;
mod broken;
mod csv;
mod diff;
pub(crate) mod encoding;
mod filter;
pub(crate) mod find;
mod grid;
mod history;
pub(crate) mod live;
pub(crate) mod past;
mod preview;
mod run_on;
pub(crate) mod table;
mod table_bar;
pub(crate) mod text;
mod values;

/// An open file (a tab).
pub struct Doc {
    /// The file name in the scripts folder, or `builtin:<id>`.
    pub key: String,
    pub title: String,
    pub lang: Lang,
    pub text: text::Text,
    saved: text::Text,
    /// How the file holds its text (it's saved the same way).
    encoding: encoding::Encoding,
    mtime: Option<SystemTime>,
    /// The other edit Save has warned about: once more replaces it.
    warned: Option<SystemTime>,
    pub readonly: bool,
    /// A line to move the cursor to on the next frame (0-based).
    pub(crate) jump: Option<usize>,
    /// What it was made as from the New script menu, for its watermark
    /// while empty.
    pub(crate) kind: Option<NewKind>,
    /// A CSV file shown as a table (`table.rs`), not as text; a picture.
    pub(crate) preview: bool,
    /// Undo and redo, and when it last changed (egui's time).
    history: history::History,
    changed: f64,
    pub(crate) table: table::Table,
    /// Its Find, Replace and Go to line.
    pub(crate) find: find::Find,
    /// Where the cursor is, for the status bar: (line, column), 1-based.
    pub(crate) caret: (usize, usize),
    /// Whether `text` was `saved`, for the two as they were then.
    same: std::cell::Cell<(u64, u64, bool)>,
}

impl Doc {
    pub(crate) fn dirty(&self) -> bool {
        !self.readonly && (!self.same_text() || self.table.pending())
    }

    /// The text is what's on disk (a cell being typed in aside).
    pub(crate) fn same_text(&self) -> bool {
        let now = (self.text.rev(), self.saved.rev());
        let (a, b, same) = self.same.get();
        if (a, b) == now {
            return same;
        }
        let same = self.text == self.saved;
        self.same.set((now.0, now.1, same));
        same
    }

    /// Shows `text` as what's on disk (the agent wrote it).
    pub(crate) fn reload(&mut self, (text, encoding): (String, encoding::Encoding), mtime: Option<SystemTime>) {
        self.encoding = encoding;
        self.saved = text.into();
        self.text = self.saved.clone();
        self.mtime = mtime;
        self.table.drop_edit();
        self.find.reread(&self.text);
    }

    /// Back to what's on disk.
    pub(crate) fn revert(&mut self) {
        self.text = self.saved.clone();
        self.find.reread(&self.text);
    }
}

/// Writes a file so it's always whole: the new text goes beside it and takes
/// its place, so a full disk or a crash in the middle leaves the old one.
/// (Where a file can't be made there, it's written in place.)
pub(crate) fn write_whole(path: &std::path::Path, text: impl AsRef<[u8]>) -> std::io::Result<()> {
    let text = text.as_ref();
    use std::io::Write;
    // A link stays one: what it points to is replaced.
    let to = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let part = to.with_file_name(format!(".{name}.saving"));
    let Ok(mut f) = std::fs::File::create(&part) else {
        return std::fs::write(&to, text);
    };
    let written = f.write_all(text).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = written {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    if let Ok(m) = std::fs::metadata(&to) {
        let _ = std::fs::set_permissions(&part, m.permissions());
    }
    if std::fs::rename(&part, &to).is_err() {
        let _ = std::fs::remove_file(&part);
        return std::fs::write(&to, text);
    }
    Ok(())
}

pub struct Editor {
    pub docs: Vec<Doc>,
    pub active: usize,
    pub status: String,
    /// The chart picked for a script ("Run on"), by the chart's key.
    run_on: std::collections::HashMap<String, u64>,
    /// The ⋯ beside Run.
    #[cfg(test)]
    more_at: egui::Rect,
    /// Its tools were clicked: the keyboard goes back to the file once it's
    /// drawn (a click anywhere takes it from a field).
    refocus: bool,
    /// An imported Python script Run has asked about once.
    pub trust_asked: Option<String>,
    filter: String,
    show_builtins: bool,
    /// (file, new name) while a file is being renamed in the explorer.
    pub(crate) renaming: Option<(String, String)>,
    /// The rename began on the file's row under Pinned, so that's where
    /// its field is.
    rename_pin: bool,
    /// A file whose Delete key was pressed once (press again to delete).
    deleting: Option<String>,
    /// A script on a chart whose Delete was chosen: "Delete …?" asks over
    /// the editor (`delete_prompt`).
    pub(crate) confirm_delete: Option<String>,
    /// Several picked rows whose Delete was chosen: the same dialog asks.
    pub(crate) confirm_many: Vec<String>,
    explorer_w: f32,
    /// The explorer is showing (Ctrl+B).
    sidebar: bool,
    /// What's in the scripts folder, as `list_files` read it: the files and
    /// folders the explorer shows, and all its files but the hidden ones.
    pub(crate) listed: (Vec<String>, Vec<String>, Vec<String>),
    /// The explorer is folding or opening.
    pub(crate) files_moving: bool,
    /// The explorer's filter field is open.
    filtering: bool,
    scripts_open: bool,
    /// The Outline is open: kept in the workspace, so one closed stays
    /// closed (read the first time the explorer shows).
    outline_open: bool,
    outline_read: bool,
    /// Hidden files show in the explorer (Ctrl+H there); read from the
    /// workspace the first time it shows.
    pub(crate) hidden: Option<bool>,
    /// Problems / Output under the code: open, and which (0, 1).
    pub(crate) panel_open: bool,
    pub(crate) panel_tab: u8,
    /// Its height while open (dragged by its top edge).
    panel_h: f32,
    /// Scroll the code here next frame (a minimap click).
    pub(crate) minimap_to: Option<f32>,
    /// The code as last scrolled: how far down, and how tall its view is.
    scrolled: (f32, f32),
    /// Where Page Up or Down last put the cursor and the column it keeps to,
    /// so a short line on the way doesn't lose it.
    paged: Option<(usize, usize)>,
    /// Ctrl+K was pressed in this file (and when): the next key finishes
    /// the chord (`CHORDS`).
    pub(crate) chord: Option<(String, f64)>,
    /// The last error shown, so a new one opens Problems once.
    seen_error: Option<String>,
    /// Folders open in the explorer (paths in the scripts folder).
    pub(crate) open_dirs: std::collections::HashSet<String>,
    /// Where new scripts go: the folder last picked ("" is the top).
    new_dir: String,
    /// Tried opening the first script once (an empty editor stays empty
    /// after the last tab is closed).
    pub(crate) started: bool,
    /// The explorer row the keys act on (a script or folder path). The
    /// explorer has the keyboard once a row is clicked (`listnav`).
    cursor: Option<String>,
    /// A script copied (false) or cut (true) for pasting into a folder.
    clip: Option<(String, bool)>,
    /// Rows picked with Ctrl or Shift held (two or more), for dragging,
    /// moving or deleting together; `anchor` is where Shift's run starts.
    picked: Vec<String>,
    anchor: Option<String>,
    /// Each folder's own order of its files and folders (names), once
    /// rearranged by dragging; others are alphabetical, folders first.
    /// Read from the workspace the first time the explorer shows.
    order: Option<std::collections::HashMap<String, Vec<String>>>,
    /// The open script the explorer last saw: switching tabs moves its
    /// lit row to the new one.
    seen_active: Option<String>,
    /// Completions open under the cursor, for this file (its key).
    pub(crate) complete: Option<(String, crate::complete::Popup)>,
    /// The Pine debugger (the Debug tab).
    pub(crate) debug: crate::debugger::Debugger,
    /// The Find bar on screen; what's in it is each file's own.
    find_shown: find::Shown,
    /// Markdown notes' live preview.
    pub(crate) live: live::Live,
    /// The last click was in the Editor: its shortcuts come before the
    /// app's (`editor_has_keys`).
    pub(crate) home: bool,
    /// "Save changes to …?" asks (`ask.rs`), and Opentern may close: it has.
    closing: Option<ask::Closing>,
    leaving: bool,
    /// Which kind of file Ctrl T makes, being asked: the row lit. The kind
    /// always made (Settings), and the one picked last.
    new_pick: Option<usize>,
    new_type: Option<Lang>,
    new_last: Option<Lang>,
    /// Files save themselves (Settings).
    autosave: bool,
    /// Enter was pressed: the new line scrolls up from the bottom edge.
    rise: bool,
    /// Scripts that were to go on the chart and don't work yet, and why:
    /// they aren't added, Problems says what's wrong (`broken.rs`).
    pub(crate) broken: std::collections::HashMap<String, String>,
    /// Files pinned to the top of the explorer, in order, read from the
    /// workspace the first time it shows (`arrange.rs`).
    pins: Option<Vec<String>>,
    /// Closed tabs, the last one at the end, for Ctrl Shift T.
    closed: Vec<String>,
    /// Files only other workspaces have open (`work.rs`).
    aside: Vec<Doc>,
    /// While leaving is asked about: what each window had open
    /// (`back_from_asking`).
    had: Vec<crate::work::Work>,
    /// A table's tools are open, once read from the workspace.
    table_bar: Option<bool>,
}

impl Default for Editor {
    fn default() -> Self {
        Editor {
            docs: Vec::new(),
            active: 0,
            status: String::new(),
            run_on: Default::default(),
            #[cfg(test)]
            more_at: egui::Rect::NOTHING,
            refocus: false,
            trust_asked: None,
            filter: String::new(),
            show_builtins: false,
            renaming: None,
            rename_pin: false,
            deleting: None,
            confirm_delete: None,
            confirm_many: Vec::new(),
            explorer_w: 250.0,
            sidebar: true,
            listed: Default::default(),
            files_moving: false,
            filtering: false,
            scripts_open: true,
            outline_open: true,
            outline_read: false,
            hidden: None,
            panel_open: false,
            panel_tab: 0,
            panel_h: PANEL_H,
            minimap_to: None,
            scrolled: (0.0, 0.0),
            paged: None,
            chord: None,
            seen_error: None,
            open_dirs: Default::default(),
            new_dir: String::new(),
            started: false,
            cursor: None,
            clip: None,
            picked: Vec::new(),
            anchor: None,
            order: None,
            seen_active: None,
            complete: None,
            debug: Default::default(),
            find_shown: Default::default(),
            live: Default::default(),
            home: false,
            closing: None,
            leaving: false,
            new_pick: None,
            new_type: None,
            new_last: None,
            autosave: false,
            rise: false,
            broken: Default::default(),
            pins: None,
            closed: Vec::new(),
            aside: Vec::new(),
            had: Vec::new(),
            table_bar: None,
        }
    }
}

impl Editor {
    /// Moves an open file's tab: `to` is its place among the others. The
    /// open file stays open.
    fn move_doc(&mut self, from: usize, to: usize) {
        if from >= self.docs.len() || from == to {
            return;
        }
        let open = self.docs.get(self.active).map(|d| d.key.clone());
        let d = self.docs.remove(from);
        self.docs.insert(to.min(self.docs.len()), d);
        if let Some(i) = self.docs.iter().position(|d| Some(&d.key) == open.as_ref()) {
            self.active = i;
        }
    }

    #[cfg(test)]
    pub(crate) fn show_files(&mut self, on: bool) {
        self.sidebar = on;
    }

    /// Another window's: nothing open, laid out like this one.
    pub(crate) fn another(&self) -> Editor {
        Editor {
            explorer_w: self.explorer_w,
            sidebar: self.sidebar,
            panel_h: self.panel_h,
            open_dirs: self.open_dirs.clone(),
            hidden: self.hidden,
            ..Default::default()
        }
    }

    /// Two windows' editors were swapped: what's common to them goes back.
    pub(crate) fn keep_common(&mut self, other: &mut Editor) {
        macro_rules! back {
            ($($f:ident),*) => { $(std::mem::swap(&mut self.$f, &mut other.$f);)* };
        }
        back!(
            aside, autosave, new_type, new_last, broken, pins, order, clip, leaving, run_on, table_bar
        );
    }

    /// The open files' keys, and the shown one's.
    pub(crate) fn open_files(&self) -> (Vec<String>, Option<String>) {
        let keys = self.docs.iter().map(|d| d.key.clone()).collect();
        (keys, self.doc().map(|d| d.key.clone()))
    }

    /// An open file's title (its name, when no tab has it).
    pub(crate) fn title_of(&self, key: &str) -> String {
        let open = self.docs.iter().chain(&self.aside).find(|d| d.key == key);
        let name = || key.rsplit(['/', ':']).next().unwrap_or(key).to_string();
        open.map(|d| d.title.clone()).unwrap_or_else(name)
    }

    /// Files with unsaved changes that only another workspace shows.
    pub(crate) fn unsaved_aside(&self) -> usize {
        self.aside.iter().filter(|d| d.dirty()).count()
    }

    /// Brings those in here, to be asked about.
    pub(crate) fn gather_unsaved(&mut self) {
        let (mut unsaved, rest) = self.aside.drain(..).partition(|d| d.dirty());
        self.docs.append(&mut unsaved);
        self.aside = rest;
    }

    pub fn doc(&self) -> Option<&Doc> {
        self.docs.get(self.active)
    }
}

// Sample scripts in each language, for the tests.
#[cfg(test)]
pub const PYTHON_TEMPLATE: &str = r##"from opentern import *

indicator("My indicator", overlay=True)
length = input.int(20, "Length")
src = input.source("close", "Source")

def compute(bars):
    basis = ta.sma(bars[src], length)
    plot(basis, "Basis", color="#2962FF", linewidth=2)
"##;

#[cfg(test)]
pub const PINE_TEMPLATE: &str = r##"//@version=6
indicator("My script", overlay=true)
length = input.int(20, "Length")
src = input.source(close, "Source")
basis = ta.sma(src, length)
plot(basis, "Basis", color=color.blue, linewidth=2)
"##;

#[cfg(test)]
pub const LUAU_TEMPLATE: &str = r##"indicator("My script", { overlay = true })
local length = input.int("Length", 20, { min = 1 })
local src = input.source("Source", "close")

-- Runs on every bar. Keep values that carry over to the next bar in `state`.
function on_bar(bar)
  local basis = ta.sma(bar[src], length)
  plot(basis, "Basis", { color = "#2962FF", linewidth = 2 })
end
"##;

#[cfg(test)]
pub const JS_TEMPLATE: &str = r##"indicator("My script", { overlay: true });
const length = input.int("Length", 20, { min: 1 });
const src = input.source("Source", "close");

// Runs on every bar. Keep values that carry over to the next bar in `state`.
function onBar(bar) {
  const basis = ta.sma(bar[src], length);
  plot(basis, "Basis", { color: "#2962FF", linewidth: 2 });
}
"##;

#[cfg(test)]
pub const TS_TEMPLATE: &str = r##"indicator("My script", { overlay: true });
const length: number = input.int("Length", 20, { min: 1 });
const src: string = input.source("Source", "close");

// Runs on every bar. Keep values that carry over to the next bar in `state`.
function onBar(bar: Record<string, number>): void {
  const basis: number = ta.sma(bar[src], length);
  plot(basis, "Basis", { color: "#2962FF", linewidth: 2 });
}
"##;

/// What a new script is: the "New script" menu's three kinds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NewKind {
    Indicator,
    Strategy,
    /// Pine only.
    Library,
}

impl NewKind {
    /// The watermark of an empty script made as this.
    fn watermark(self) -> (&'static str, &'static str) {
        match self {
            NewKind::Indicator => (ph::CHART_LINE_UP, tr("Write your indicator here")),
            NewKind::Strategy => (ph::STRATEGY, tr("Write your strategy here")),
            NewKind::Library => (ph::BOOKS, tr("Write your library here")),
        }
    }

    fn code(self) -> char {
        match self {
            NewKind::Indicator => 'i',
            NewKind::Strategy => 's',
            NewKind::Library => 'l',
        }
    }

    fn from_code(c: &str) -> NewKind {
        match c {
            "s" => NewKind::Strategy,
            "l" => NewKind::Library,
            _ => NewKind::Indicator,
        }
    }
}

const LANGS: [Lang; 5] = [Lang::Pine, Lang::Python, Lang::Luau, Lang::Js, Lang::Ts];

/// The "New script" menu's rows: Indicator and Strategy open the
/// languages; a library is Pine's. What was picked closes the menu.
fn new_script_rows(ui: &mut Ui, t: &Theme) -> Option<(Lang, NewKind)> {
    use crate::widgets as w;
    let mut picked = None;
    for (kind, icon, label) in [
        (NewKind::Indicator, ph::CHART_LINE_UP, tr("Indicator")),
        (NewKind::Strategy, ph::STRATEGY, tr("Strategy")),
    ] {
        let lang = w::submenu(ui, t, Some(icon), label, 210.0, |ui| {
            let mut pick = None;
            for lang in LANGS {
                let (icon, _) = file_icon(lang);
                if w::menu_item(ui, t, Some(icon), lang_name(lang), lang.ext(), false).clicked() {
                    pick = Some(lang);
                }
            }
            pick
        });
        if let Some(Some(lang)) = lang {
            picked = Some((lang, kind));
        }
    }
    if w::menu_item(ui, t, Some(ph::BOOKS), tr("Library"), Lang::Pine.ext(), false).clicked() {
        picked = Some((Lang::Pine, NewKind::Library));
    }
    // Notes, instructions for the agents and data: opened here, never run.
    w::menu_rule(ui, t);
    let text = w::submenu(ui, t, Some(ph::FILE_TEXT), tr("Text file"), 210.0, |ui| {
        let mut pick = None;
        for lang in [Lang::Text, Lang::Markdown, Lang::Csv] {
            let (icon, _) = file_icon(lang);
            if w::menu_item(ui, t, Some(icon), lang_name(lang), lang.ext(), false).clicked() {
                pick = Some(lang);
            }
        }
        pick
    });
    if let Some(Some(lang)) = text {
        picked = Some((lang, NewKind::Indicator));
    }
    if picked.is_some() {
        ui.close();
    }
    picked
}

const LUAU_KEYWORDS: &[&str] = &[
    "local", "function", "end", "if", "then", "else", "elseif", "for", "in", "do", "while", "repeat", "until",
    "return", "and", "or", "not", "true", "false", "nil", "break", "continue", "type", "export",
];
const JS_KEYWORDS: &[&str] = &[
    "const",
    "let",
    "var",
    "function",
    "return",
    "if",
    "else",
    "for",
    "of",
    "in",
    "while",
    "do",
    "break",
    "continue",
    "true",
    "false",
    "null",
    "undefined",
    "new",
    "typeof",
    "class",
    "switch",
    "case",
    "default",
    "interface",
    "type",
    "as",
    "number",
    "string",
    "boolean",
    "void",
    "export",
    "import",
];

const PY_KEYWORDS: &[&str] = &[
    "def", "return", "if", "elif", "else", "for", "while", "in", "not", "and", "or", "import", "from", "as", "True",
    "False", "None", "lambda", "class", "try", "except", "with", "pass", "break", "continue",
];
const PINE_KEYWORDS: &[&str] = &[
    "if", "else", "for", "to", "by", "while", "switch", "var", "varip", "and", "or", "not", "true", "false", "na",
    "import", "export", "method", "type", "int", "float", "bool", "string", "color", "series", "simple", "const", "in",
    "continue", "break",
];

/// The editor's colours, after Catppuccin: Mocha on dark themes, Latte on
/// light ones. The backgrounds come from the app's theme so the editor sits
/// in it.
#[derive(Clone, Copy, Hash)]
pub struct CodeColors {
    pub bg: Color32,
    pub side: Color32,
    pub line: Color32,
    pub current: Color32,
    pub guide: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub dim: Color32,
    pub keyword: Color32,
    pub func: Color32,
    pub ns: Color32,
    pub string: Color32,
    pub number: Color32,
    pub comment: Color32,
    pub op: Color32,
    pub punct: Color32,
    /// Brackets by how deep they are, going round, and one that closes
    /// nothing.
    pub brackets: [Color32; 3],
    pub stray: Color32,
}

pub fn code_colors(t: &Theme) -> CodeColors {
    let rgb = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
    let base = CodeColors {
        bg: t.bg,
        side: t.sidebar,
        line: t.border.gamma_multiply(0.7),
        current: t.text.gamma_multiply(0.045),
        guide: t.text.gamma_multiply(0.08),
        text: t.text,
        text2: t.text2,
        dim: t.text3,
        keyword: rgb(0),
        func: rgb(0),
        ns: rgb(0),
        string: rgb(0),
        number: rgb(0),
        comment: rgb(0),
        op: rgb(0),
        punct: rgb(0),
        brackets: [rgb(0); 3],
        stray: t.neg,
    };
    if t.dark {
        CodeColors {
            text: rgb(0xCDD6F4),
            keyword: rgb(0xCBA6F7),
            func: rgb(0x89B4FA),
            ns: rgb(0x94E2D5),
            string: rgb(0xA6E3A1),
            number: rgb(0xFAB387),
            comment: rgb(0x6C7086),
            op: rgb(0x89DCEB),
            punct: rgb(0x9399B2),
            brackets: [rgb(0xF9E2AF), rgb(0xF5C2E7), rgb(0x74C7EC)],
            ..base
        }
    } else {
        CodeColors {
            text: rgb(0x4C4F69),
            keyword: rgb(0x8839EF),
            func: rgb(0x1E66F5),
            ns: rgb(0x179299),
            string: rgb(0x40A02B),
            number: rgb(0xFE640B),
            comment: rgb(0x9CA0B0),
            op: rgb(0x04A5E5),
            punct: rgb(0x7C7F93),
            brackets: [rgb(0xDF8E1D), rgb(0xEA76CB), rgb(0x209FB5)],
            ..base
        }
    }
}

/// Constants each language spells out.
fn constants(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Python => &["True", "False", "None"],
        Lang::Pine => &["true", "false", "na"],
        Lang::Luau => &["true", "false", "nil"],
        Lang::Js | Lang::Ts => &["true", "false", "null", "undefined", "NaN", "Infinity"],
        Lang::Text | Lang::Markdown | Lang::Csv | Lang::Image => &[],
    }
}

/// Colours code: comments (italic), strings, numbers, keywords, constants,
/// namespaces, function calls, operators, punctuation and pairs of brackets.
/// [`highlight`], kept while the text, language and colours stay the same:
/// the editor and its minimap ask every frame, and colouring a long script
/// took milliseconds each time.
pub fn highlight_cached(text: &str, lang: Lang, t: &Theme, font: FontId) -> LayoutJob {
    use std::hash::{Hash, Hasher};
    thread_local! {
        static LAST: std::cell::RefCell<Vec<(u64, LayoutJob)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (text, lang, code_colors(t)).hash(&mut h);
    font.size.to_bits().hash(&mut h);
    font.family.hash(&mut h);
    let key = h.finish();
    LAST.with(|c| {
        let mut c = c.borrow_mut();
        if let Some((_, job)) = c.iter().find(|(k, _)| *k == key) {
            return job.clone();
        }
        let job = highlight(text, lang, t, font);
        // The open file, and the code blocks in the agent's replies.
        if c.len() >= 32 {
            c.remove(0);
        }
        c.push((key, job.clone()));
        job
    })
}

pub fn highlight(text: &str, lang: Lang, t: &Theme, font: FontId) -> LayoutJob {
    let c = code_colors(t);
    let mut job = LayoutJob::default();
    let fmt = |col: Color32, italics: bool| TextFormat {
        font_id: font.clone(),
        color: col,
        italics,
        ..Default::default()
    };
    let (line_comment, keywords) = match lang {
        Lang::Python => ("#", PY_KEYWORDS),
        Lang::Pine => ("//", PINE_KEYWORDS),
        Lang::Luau => ("--", LUAU_KEYWORDS),
        Lang::Js | Lang::Ts => ("//", JS_KEYWORDS),
        // Text as it is: Markdown's headings stand out (while the agent
        // types it; else it's shown live, `live.rs`), nothing else.
        Lang::Text | Lang::Markdown | Lang::Csv | Lang::Image => {
            for line in text.split_inclusive('\n') {
                let head = lang == Lang::Markdown && line.trim_start().starts_with('#');
                job.append(line, 0.0, fmt(if head { c.keyword } else { c.text }, false));
            }
            return job;
        }
    };
    let consts = constants(lang);
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    // The brackets open here, for a pair's colour.
    let mut depth: Vec<char> = Vec::new();
    let mut plain = String::new();
    let flush = |job: &mut LayoutJob, plain: &mut String| {
        if !plain.is_empty() {
            job.append(plain, 0.0, fmt(c.text, false));
            plain.clear();
        }
    };
    let take = |a: usize, b: usize| chars[a..b].iter().collect::<String>();
    while i < chars.len() {
        let ch = chars[i];
        let rest: String = chars[i..chars.len().min(i + 2)].iter().collect();
        if rest.starts_with(line_comment) {
            flush(&mut job, &mut plain);
            let end = chars[i..]
                .iter()
                .position(|c| *c == '\n')
                .map(|p| i + p)
                .unwrap_or(chars.len());
            job.append(&take(i, end), 0.0, fmt(c.comment, true));
            i = end;
        } else if ch == '"' || ch == '\'' || (ch == '`' && matches!(lang, Lang::Js | Lang::Ts)) {
            flush(&mut job, &mut plain);
            let mut j = i + 1;
            while j < chars.len() && chars[j] != ch && (chars[j] != '\n' || ch == '`') {
                if chars[j] == '\\' {
                    j += 1;
                }
                j += 1;
            }
            let end = (j + 1).min(chars.len());
            job.append(&take(i, end), 0.0, fmt(c.string, false));
            i = end;
        } else if ch.is_ascii_digit() && (i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_')) {
            flush(&mut job, &mut plain);
            let mut j = i;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '.' || chars[j] == '_') {
                j += 1;
            }
            job.append(&take(i, j), 0.0, fmt(c.number, false));
            i = j;
        } else if ch.is_alphabetic() || ch == '_' {
            let mut j = i;
            while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            let word = take(i, j);
            let next = chars[j..].iter().find(|c| **c != ' ').copied();
            let col = if keywords.contains(&word.as_str()) {
                Some((c.keyword, false))
            } else if consts.contains(&word.as_str()) {
                Some((c.number, false))
            } else if chars.get(j) == Some(&'.') {
                Some((c.ns, false))
            } else if next == Some('(') {
                Some((c.func, false))
            } else {
                None
            };
            match col {
                Some((col, it)) => {
                    flush(&mut job, &mut plain);
                    job.append(&word, 0.0, fmt(col, it));
                }
                None => plain.push_str(&word),
            }
            i = j;
        } else if "+-*/%=<>!&|^~?:".contains(ch) {
            flush(&mut job, &mut plain);
            let mut j = i;
            while j < chars.len()
                && "+-*/%=<>!&|^~?:".contains(chars[j])
                && !take(j, (j + 2).min(chars.len())).starts_with(line_comment)
            {
                j += 1;
            }
            let j = j.max(i + 1);
            job.append(&take(i, j), 0.0, fmt(c.op, false));
            i = j;
        } else if "()[]{},;.".contains(ch) {
            flush(&mut job, &mut plain);
            let nth = |n: usize| c.brackets[n % c.brackets.len()];
            let col = match ch {
                '(' | '[' | '{' => {
                    depth.push(ch);
                    nth(depth.len() - 1)
                }
                ')' | ']' | '}' => {
                    let open = match ch {
                        ')' => '(',
                        ']' => '[',
                        _ => '{',
                    };
                    match depth.last() == Some(&open) {
                        true => {
                            depth.pop();
                            nth(depth.len())
                        }
                        false => c.stray,
                    }
                }
                _ => c.punct,
            };
            job.append(&ch.to_string(), 0.0, fmt(col, false));
            i += 1;
        } else {
            plain.push(ch);
            i += 1;
        }
    }
    flush(&mut job, &mut plain);
    job
}

/// Each language's icon and colour, for the explorer, tabs and menus.
fn file_icon(lang: Lang) -> (&'static str, Color32) {
    match lang {
        Lang::Pine => (ph::TREE_EVERGREEN, Color32::from_rgb(0x4C, 0xB8, 0x7A)),
        Lang::Python => (ph::FILE_PY, Color32::from_rgb(0x5A, 0x9F, 0xE0)),
        Lang::Luau => (ph::MOON, Color32::from_rgb(0x7A, 0xA2, 0xF7)),
        Lang::Js => (ph::FILE_JS, Color32::from_rgb(0xE5, 0xC0, 0x4B)),
        Lang::Ts => (ph::FILE_TS, Color32::from_rgb(0x3C, 0x8C, 0xE7)),
        Lang::Text => (ph::FILE_TXT, Color32::from_rgb(0x9A, 0xA0, 0xA6)),
        Lang::Markdown => (ph::FILE_MD, Color32::from_rgb(0x6E, 0xA8, 0xD8)),
        Lang::Csv => (ph::FILE_CSV, Color32::from_rgb(0x4C, 0xB0, 0x6A)),
        Lang::Image => (ph::FILE_IMAGE, Color32::from_rgb(0xB4, 0x8E, 0xD6)),
    }
}

fn lang_name(lang: Lang) -> &'static str {
    match lang {
        Lang::Pine => "Pine Script",
        Lang::Python => "Python",
        Lang::Luau => "Luau",
        Lang::Js => "JavaScript",
        Lang::Ts => "TypeScript",
        Lang::Text => tr("Text"),
        Lang::Markdown => "Markdown",
        Lang::Csv => "CSV",
        Lang::Image => tr("Image"),
    }
}

fn indent_unit(lang: Lang) -> &'static str {
    match lang {
        Lang::Pine | Lang::Python => "    ",
        _ => "  ",
    }
}

/// "" for files with no comments (text, Markdown, CSV).
/// Keeps the text field's own Ctrl H, K, U and W (delete the letter before,
/// to the line's end, to its start, the word before) out of the Editor:
/// they're shortcuts here, and one that was moved must not start deleting.
fn no_line_keys(ui: &Ui) {
    ui.input_mut(|i| {
        // (Its undo too: ours is `history.rs`.)
        for k in [Key::H, Key::K, Key::U, Key::W, Key::Z, Key::Y] {
            if !i.modifiers.alt {
                i.consume_key(Modifiers::COMMAND, k);
            }
        }
    });
}

/// How tall a file `text` high is in a view: past its end there's room to
/// scroll the last lines up, so what's written there isn't stuck at the
/// bottom.
fn with_room(text: f32, view: f32) -> f32 {
    (text + view * 0.7).max(view)
}

/// What to scroll to so the cursor `at` isn't written at the bottom edge of
/// `view`: a new line goes up to around the middle, typing keeps a couple
/// of rows under it. `None` when it's clear already.
fn keep_clear(at: Rect, view: Rect, row_h: f32, rise: bool) -> Option<Rect> {
    let room = if rise {
        (view.height() * 0.45).max(row_h)
    } else {
        (2.0 * row_h).min(view.height() * 0.25)
    };
    let to = Rect::from_min_max(at.min, pos2(at.right() + 4.0, at.bottom() + room));
    (to.bottom() > view.bottom()).then_some(to)
}

fn comment_prefix(lang: Lang) -> &'static str {
    match lang {
        Lang::Python => "#",
        Lang::Luau => "--",
        Lang::Text | Lang::Markdown | Lang::Csv | Lang::Image => "",
        _ => "//",
    }
}

/// The line an error points at (1-based): in a Python traceback the last
/// frame in this file, else the first "Line N".
pub fn error_line(err: &str, file: &str) -> Option<usize> {
    let num = |s: &str| -> Option<usize> {
        let lower = s.to_lowercase();
        let i = lower.find("line ")?;
        lower[i + 5..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .ok()
    };
    let in_file = err.lines().filter(|l| l.contains(file)).filter_map(num).next_back();
    in_file.or_else(|| err.lines().find_map(num))
}

fn byte_at(s: &str, ci: usize) -> usize {
    s.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(s.len())
}

/// Char index of the start of the line holding char `ci`.
fn line_start(chars: &[char], ci: usize) -> usize {
    chars[..ci.min(chars.len())]
        .iter()
        .rposition(|c| *c == '\n')
        .map(|p| p + 1)
        .unwrap_or(0)
}

fn line_end(chars: &[char], ci: usize) -> usize {
    chars[ci.min(chars.len())..]
        .iter()
        .position(|c| *c == '\n')
        .map(|p| ci + p)
        .unwrap_or(chars.len())
}

/// What a comment key does to the lines.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Comment {
    /// Out, or back in when every one already is (Ctrl+/).
    Toggle,
    /// Out, even ones that already are (Ctrl+K Ctrl+C).
    Add,
    /// Back in, where they are (Ctrl+K Ctrl+U).
    Remove,
}

/// How long Ctrl+K waits for its second key, in seconds.
pub(crate) const CHORD_WAIT: f64 = 5.0;

/// Ctrl+K's second keys, as in VS Code and TradingView's Pine Editor. More
/// of the editor's tools can go here.
const CHORDS: [(Ed, Comment); 2] = [(Ed::AddComment, Comment::Add), (Ed::Uncomment, Comment::Remove)];

/// Comments the lines out (at their shared indentation) or back in.
fn toggle_comment(ls: &[&str], pre: &str, how: Comment) -> Vec<String> {
    let full = || ls.iter().filter(|l| !l.trim().is_empty());
    let remove = match how {
        Comment::Toggle => full().all(|l| l.trim_start().starts_with(pre)),
        Comment::Add => false,
        Comment::Remove => true,
    };
    // In characters: a space and an ideographic space differ in bytes.
    let lead = |l: &str| l.chars().take_while(|c| c.is_whitespace()).count();
    let indent = full().map(|l| lead(l)).min().unwrap_or(0);
    ls.iter()
        .map(|l| {
            if l.trim().is_empty() {
                l.to_string()
            } else if remove {
                let k = l.len() - l.trim_start().len();
                match l[k..].strip_prefix(pre) {
                    Some(rest) => format!("{}{}", &l[..k], rest.strip_prefix(' ').unwrap_or(rest)),
                    None => l.to_string(),
                }
            } else {
                let k = byte_at(l, indent);
                format!("{}{pre} {}", &l[..k], &l[k..])
            }
        })
        .collect()
}

/// Rewrites the whole lines from char `a` to char `b` with `f`; returns the
/// new block's char range (to select it).
fn edit_lines(text: &mut String, a: usize, b: usize, f: impl Fn(&[&str]) -> Vec<String>) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    let start = line_start(&chars, a);
    // A selection ending at the start of a line leaves that line alone.
    let b = if b > a && b > 0 && chars.get(b - 1) == Some(&'\n') {
        b - 1
    } else {
        b
    };
    let end = line_end(&chars, b);
    let block: String = chars[start..end].iter().collect();
    let lines: Vec<&str> = block.split('\n').collect();
    let new = f(&lines).join("\n");
    let (bs, be) = (byte_at(text, start), byte_at(text, end));
    text.replace_range(bs..be, &new);
    (start, start + new.chars().count())
}

/// The indentation for a new line typed after `line` (up to the cursor).
fn next_indent(line: &str, lang: Lang) -> String {
    let lead: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let s = line.trim_end();
    let first = s.split_whitespace().next().unwrap_or("");
    let opens = match lang {
        Lang::Text | Lang::Markdown | Lang::Csv | Lang::Image => false,
        Lang::Python => s.ends_with(':'),
        Lang::Pine => {
            s.ends_with("=>")
                || matches!(first, "if" | "else" | "for" | "while" | "switch" | "type" | "method")
                || (s.ends_with('=') && !s.ends_with("==") && first != "//")
        }
        Lang::Luau => {
            s.ends_with("then")
                || s.ends_with("do")
                || s.ends_with("else")
                || s.ends_with("repeat")
                || (s.contains("function") && s.ends_with(')'))
                || s.ends_with('{')
        }
        Lang::Js | Lang::Ts => s.ends_with('{') || s.ends_with('(') || s.ends_with('['),
    };
    if opens { lead + indent_unit(lang) } else { lead }
}

/// "ideas/rsi.pine" → "ideas" ("" at the top).
fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

/// "ideas/rsi.pine" → "rsi.pine".
fn base_name(path: &str) -> &str {
    path.rsplit_once('/').map(|(_, n)| n).unwrap_or(path)
}

fn join_path(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// A file's name and its extension, dot and all ("a.b.md" is "a.b" and
/// ".md").
fn split_ext(name: &str) -> (&str, &str) {
    name.split_at(name.rfind('.').unwrap_or(name.len()))
}

/// A row of the explorer's tree.
enum Node {
    /// "Pinned" and "Files".
    Pinned,
    Files,
    Dir {
        path: String,
        depth: usize,
        count: usize,
    },
    File {
        path: String,
        depth: usize,
    },
}

/// The explorer's rows: each folder's subfolders, then its scripts; a
/// closed folder's contents left out.
/// The explorer's rows in order: folders first, then files, each
/// alphabetical (`files` and `dirs` come sorted), unless the folder was
/// rearranged (`order`): then its names go in that order, anything not in
/// it after them.
fn tree(
    files: &[String],
    dirs: &[String],
    open: &std::collections::HashSet<String>,
    order: &std::collections::HashMap<String, Vec<String>>,
    last: &str,
) -> Vec<Node> {
    struct Tree<'a> {
        files: &'a [String],
        dirs: &'a [String],
        open: &'a std::collections::HashSet<String>,
        order: &'a std::collections::HashMap<String, Vec<String>>,
        last: &'a str,
    }
    fn level(at: &str, depth: usize, tr: &Tree, out: &mut Vec<Node>) {
        let kids = arrange::children(at, tr.files, tr.dirs, tr.order, tr.last);
        for (dir, p) in kids {
            if dir {
                let is_open = tr.open.contains(p);
                let count = tr.files.iter().filter(|f| f.starts_with(&format!("{p}/"))).count();
                out.push(Node::Dir {
                    path: p.clone(),
                    depth,
                    count,
                });
                if is_open {
                    level(p, depth + 1, tr, out);
                }
            } else {
                out.push(Node::File { path: p.clone(), depth });
            }
        }
    }
    let mut out = Vec::new();
    let tr = Tree {
        files,
        dirs,
        open,
        order,
        last,
    };
    level("", 0, &tr, &mut out);
    out
}

/// What's being dragged in the explorer: one row, or the picked rows.
#[derive(Clone, Debug)]
pub(crate) struct Lifted(pub Vec<String>);

/// Where dragged rows land: into a folder, or just before or after a row
/// (in that row's folder, rearranging it).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Place {
    Into(String),
    Before(String),
    After(String),
}

/// Whether two paths are one file or folder by name: in the same folder,
/// and alike but for the case where the disk doesn't tell it apart
/// (Windows, macOS). A link and what it points to are two.
pub(crate) fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    if a == b {
        return true;
    }
    let (Some(x), Some(y)) = (a.file_name(), b.file_name()) else {
        return false;
    };
    let folder = |p: &std::path::Path| p.parent().and_then(|p| p.canonicalize().ok());
    let Some(dir) = folder(a).filter(|d| folder(b).as_ref() == Some(d)) else {
        return false;
    };
    if x == y {
        return true;
    }
    if x.to_string_lossy().to_lowercase() != y.to_string_lossy().to_lowercase() || !a.exists() || !b.exists() {
        return false;
    }
    // Both names there: two files that differ in case.
    let names: Vec<_> = std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    !(names.iter().any(|n| n == x) && names.iter().any(|n| n == y))
}

impl App {
    /// Opens these files, in this order, and puts the others aside: another
    /// workspace's (`work.rs`).
    pub(crate) fn show_files(&mut self, files: &[String], shown: Option<&str>) {
        self.typing_over();
        let e = &mut self.editor;
        e.aside.append(&mut e.docs);
        (e.active, e.complete, e.renaming) = (0, None, None);
        for f in files {
            if let Some(k) = self.editor.aside.iter().position(|d| d.key == *f) {
                let d = self.editor.aside.remove(k);
                // (Deleted meanwhile, with nothing typed since.)
                if d.readonly || d.dirty() || self.scripts_dir().join(f).is_file() {
                    self.editor.docs.push(d);
                }
            } else if let Some(id) = f.strip_prefix("builtin:") {
                self.open_builtin_source(id);
            } else if crate::sources::BUNDLED.iter().any(|b| b.file == *f) || self.scripts_dir().join(f).is_file() {
                self.open_in_editor(f);
            }
        }
        // What nothing was typed in, in its Find neither, is read again when
        // it's wanted.
        let closed = std::mem::take(&mut self.editor.aside);
        let wanted = |d: &Doc| d.dirty() || !d.history.is_empty() || d.find.in_use();
        self.editor.aside = closed.into_iter().filter(wanted).collect();
        let at = shown.and_then(|k| self.doc_index(k));
        self.editor.active = at.unwrap_or(self.editor.docs.len().saturating_sub(1));
        self.editor.started |= !self.editor.docs.is_empty();
        if self.editor.autosave {
            self.save_aside();
        }
    }

    /// Files that save themselves do so as their workspace is left.
    fn save_aside(&mut self) {
        let shown = self.editor.active;
        let from = self.editor.docs.len();
        self.editor.gather_unsaved();
        let ctx = self.egui_ctx.clone();
        for i in (from..self.editor.docs.len()).rev() {
            self.editor.docs[i].commit_cell(&ctx);
            self.editor.docs[i].poll_table(&ctx, true);
            self.autosave_file(i);
            let d = self.editor.docs.remove(i);
            self.editor.aside.push(d);
        }
        self.editor.active = shown;
    }

    fn doc_index(&self, key: &str) -> Option<usize> {
        self.editor.docs.iter().position(|d| d.key == key)
    }

    /// Opens a script file in a tab (or switches to its tab).
    pub(crate) fn open_in_editor(&mut self, file: &str) {
        if let Some(i) = self.doc_index(file) {
            self.editor.active = i;
            return;
        }
        // Another workspace has it open: the same one, changes and all.
        if let Some(k) = self.editor.aside.iter().position(|d| d.key == file) {
            let d = self.editor.aside.remove(k);
            self.editor.docs.push(d);
            self.editor.active = self.editor.docs.len() - 1;
            return;
        }
        let Some(lang) = Lang::of_file(file) else { return };
        // A bundled built-in: its source, read-only, as the others'.
        if let Some(b) = crate::sources::BUNDLED.iter().find(|b| b.file == file) {
            self.editor.docs.push(Doc {
                key: file.to_string(),
                title: b.name.to_string(),
                lang,
                text: b.source.into(),
                saved: b.source.into(),
                encoding: Default::default(),
                mtime: None,
                warned: None,
                readonly: true,
                jump: None,
                kind: None,
                preview: false,
                history: Default::default(),
                changed: 0.0,
                table: Default::default(),
                find: Default::default(),
                caret: (1, 1),
                same: Default::default(),
            });
            self.editor.active = self.editor.docs.len() - 1;
            return;
        }
        let path = self.scripts_dir().join(file);
        let picture = lang == Lang::Image;
        let read = match picture {
            true => Ok(Default::default()),
            false => encoding::read(&path),
        };
        let (text, encoding) = match read {
            Ok(x) => x,
            // Not made yet.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
            // Never as an empty file: saving it would replace what's there.
            Err(e) => {
                let why = match e.kind() {
                    std::io::ErrorKind::InvalidData => tr("it isn't text").to_string(),
                    _ => e.to_string(),
                };
                self.editor.status = msg!("Couldn't open {file}: {why}.");
                return;
            }
        };
        let text = text::Text::from(text);
        self.editor.docs.push(Doc {
            key: file.to_string(),
            title: base_name(file).to_string(),
            lang,
            mtime: std::fs::metadata(&path).and_then(|m| m.modified()).ok(),
            warned: None,
            readonly: false,
            jump: None,
            kind: None,
            preview: preview::renders(lang),
            saved: text.clone(),
            encoding,
            text,
            history: Default::default(),
            changed: 0.0,
            table: Default::default(),
            find: Default::default(),
            caret: (1, 1),
            same: Default::default(),
        });
        self.editor.active = self.editor.docs.len() - 1;
        self.editor.status.clear();
    }

    /// Opens a built-in's Pine source, read-only.
    fn open_builtin_source(&mut self, id: &str) {
        let key = format!("builtin:{id}");
        if let Some(i) = self.doc_index(&key) {
            self.editor.active = i;
            return;
        }
        let Some(src) = crate::sources::of(id) else { return };
        let name = opentern_series::builtins::by_id(id).map(|m| m.name).unwrap_or(id);
        self.editor.docs.push(Doc {
            key,
            title: name.to_string(),
            lang: Lang::Pine,
            text: src.into(),
            saved: src.into(),
            encoding: Default::default(),
            mtime: None,
            warned: None,
            readonly: true,
            jump: None,
            kind: None,
            preview: false,
            history: Default::default(),
            changed: 0.0,
            table: Default::default(),
            find: Default::default(),
            caret: (1, 1),
            same: Default::default(),
        });
        self.editor.active = self.editor.docs.len() - 1;
    }

    /// The legend's code button: a script opens its file, a built-in its
    /// Pine source. Opens the Script Editor tab.
    pub(crate) fn open_study_source(&mut self, uid: u64) {
        if let Some(run) = self.scripts.iter().find(|r| r.uid == Some(uid)) {
            let file = run.file.clone();
            self.open_in_editor(&file);
        } else if let Some(s) = self.chart.studies.iter().find(|s| s.uid == uid) {
            let id = s.meta().id;
            if let Some(file) = id.split_once(':').map(|(_, f)| f.to_string()) {
                self.open_in_editor(&file);
            } else {
                self.open_builtin_source(id);
            }
        }
        self.editor.started = true;
        self.layout.tab = Some(crate::shell::Tab::Editor);
    }

    /// Whether a study has source the editor can show.
    pub(crate) fn has_source(id: &str) -> bool {
        id.contains(':') || crate::sources::of(id).is_some()
    }

    /// Notes whether a click landed in the Editor (before it draws, against
    /// last frame's place). Anywhere else takes the keys from it; one in an
    /// open menu or dialog changes nothing.
    pub(crate) fn editor_note_click(&mut self, ctx: &egui::Context) {
        let Some(at) = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.press_origin()).flatten()) else {
            return;
        };
        let had = self.editor.home;
        let inside = self.panel_rect.is_some_and(|r| r.contains(at));
        if inside
            && ctx
                .layer_id_at(at)
                .is_none_or(|l| l.order == egui::Order::Background || self.in_tab_drawer(l))
        {
            self.editor.home = true;
        } else if !inside && !egui::Popup::is_any_open(ctx) && !self.overlay_open() && !self.asks_to_leave() {
            self.editor.home = false;
            // Not every click lets go of the text (egui's doesn't, on what
            // isn't a widget), and what has the cursor has the keys.
            if had {
                ctx.memory_mut(|m| m.stop_text_input());
            }
        }
    }

    /// Whether these keys are the Editor's now, not the app's: the last
    /// click was there, and they do something anywhere in it.
    pub(crate) fn editor_has_keys(&self, c: crate::keys::Chord) -> bool {
        self.editor.home
            && self.tab_shows(crate::shell::Tab::Editor)
            && ([
                Ed::Run,
                Ed::Save,
                Ed::Close,
                Ed::Files,
                Ed::New,
                Ed::Reopen,
                Ed::Undo,
                Ed::Redo,
            ]
            .iter()
            .any(|e| self.keys.editor(*e) == Some(c))
                || self.keys.second_redo() == Some(c))
    }

    fn close_doc(&mut self, i: usize) {
        if i >= self.editor.docs.len() {
            return;
        }
        let key = self.editor.docs.remove(i).key;
        self.editor.closed.retain(|k| *k != key);
        self.editor.closed.push(key);
        if self.editor.active > i || self.editor.active >= self.editor.docs.len() {
            self.editor.active = self.editor.active.saturating_sub(1);
        }
    }

    /// Opens the tab closed last again (one open already, or whose file is
    /// gone, is passed over).
    fn reopen_doc(&mut self) {
        while let Some(k) = self.editor.closed.pop() {
            if self.doc_index(&k).is_some() {
                continue;
            }
            if let Some(id) = k.strip_prefix("builtin:") {
                self.open_builtin_source(id);
                return;
            }
            let bundled = crate::sources::BUNDLED.iter().any(|b| b.file == k);
            if bundled || self.scripts_dir().join(&k).is_file() {
                self.open_in_editor(&k);
                return;
            }
        }
    }

    /// A new, empty indicator, strategy or library (its watermark says
    /// which) in the folder last picked in the explorer; its name is ready
    /// to type.
    pub(crate) fn new_script(&mut self, lang: Lang, kind: NewKind) {
        let dir = self.editor.new_dir.clone();
        let _ = std::fs::create_dir_all(self.scripts_dir().join(&dir));
        let name = self.free_name(&dir, "Untitled", lang.ext());
        match std::fs::write(self.scripts_dir().join(&name), "") {
            Ok(()) => {
                self.open_in_editor(&name);
                if let Some(d) = self.editor.docs.iter_mut().find(|d| d.key == name) {
                    d.kind = Some(kind);
                }
                self.editor.renaming = Some((name.clone(), base_name(&name).to_string()));
                self.editor.rename_pin = false;
            }
            Err(e) => self.editor.status = msg!("Couldn't save: {e}"),
        }
    }

    /// A free "<stem>.ext" (or "<stem> 2.ext"…) in folder `dir`, as a path.
    fn free_name(&self, dir: &str, stem: &str, ext: &str) -> String {
        let root = self.scripts_dir();
        std::iter::once(format!("{stem}{ext}"))
            .chain((2..).map(|k| format!("{stem} {k}{ext}")))
            .map(|n| join_path(dir, &n))
            .find(|p| !root.join(p).exists())
            .expect("a free name")
    }

    /// Copies a read-only built-in source into the scripts folder.
    fn copy_builtin(&mut self) {
        let Some(d) = self.editor.doc() else { return };
        let (stem, text) = (d.title.clone(), d.text.clone());
        let dir = self.editor.new_dir.clone();
        let name = self.free_name(&dir, &stem, ".pine");
        let _ = std::fs::create_dir_all(self.scripts_dir().join(&dir));
        match std::fs::write(self.scripts_dir().join(&name), text.as_bytes()) {
            Ok(()) => {
                self.open_in_editor(&name);
                self.editor.status = msg!("Copied to {name}.");
            }
            Err(e) => self.editor.status = msg!("Couldn't copy it: {e}"),
        }
    }

    fn duplicate_script(&mut self, file: &str) {
        if Lang::of_file(file).is_none() {
            return;
        }
        let (stem, ext) = split_ext(base_name(file));
        let name = self.free_name(parent_dir(file), &format!("{stem} copy"), ext);
        let root = self.scripts_dir();
        match std::fs::copy(root.join(file), root.join(&name)) {
            Ok(_) => self.open_in_editor(&name),
            Err(e) => self.editor.status = msg!("Couldn't copy it: {e}"),
        }
    }

    /// Open tabs, and the explorer's state, follow a file or folder that
    /// moved from `from` to `to`.
    fn follow_move(&mut self, from: &str, to: &str) {
        self.past_moved(from, to);
        self.order_follow(from, to);
        self.pins_follow(from, to);
        for p in self.editor.picked.iter_mut().chain(self.editor.anchor.iter_mut()) {
            if p == from {
                *p = to.to_string();
            } else if let Some(rest) = p.strip_prefix(&format!("{from}/")) {
                *p = format!("{to}/{rest}");
            }
        }
        let moved = |k: &str| -> Option<String> {
            if k == from {
                Some(to.to_string())
            } else {
                k.strip_prefix(&format!("{from}/")).map(|rest| format!("{to}/{rest}"))
            }
        };
        let docs = self.editor.docs.iter_mut().chain(&mut self.editor.aside);
        for d in docs.filter(|d| !d.readonly) {
            if let Some(k) = moved(&d.key) {
                d.title = base_name(&k).to_string();
                d.lang = Lang::of_file(&k).unwrap_or(d.lang);
                if !d.lang.is_script() {
                    d.kind = None;
                }
                if !preview::renders(d.lang) {
                    d.preview = false;
                }
                d.key = k;
            }
        }
        for k in &mut self.editor.closed {
            if let Some(n) = moved(k) {
                *k = n;
            }
        }
        let broken = std::mem::take(&mut self.editor.broken).into_iter();
        self.editor.broken = broken.map(|(k, e)| (moved(&k).unwrap_or(k), e)).collect();
        let open: Vec<String> = self.editor.open_dirs.iter().cloned().collect();
        self.editor.open_dirs = open.into_iter().map(|d| moved(&d).unwrap_or(d)).collect();
        if let Some(k) = moved(&self.editor.new_dir) {
            self.editor.new_dir = k;
        }
    }

    /// Renames a file or folder in place (`to` is the new name only).
    fn rename_path(&mut self, from: &str, to: &str) {
        let to = to.trim();
        let root = self.scripts_dir();
        let is_dir = root.join(from).is_dir();
        // (A hidden name only while they show: the file would vanish.)
        let hides = to.starts_with('.') && self.editor.hidden != Some(true);
        if to.is_empty() || to.contains(['/', '\\']) || hides {
            return;
        }
        // A script keeps its language: "My RSI" becomes "My RSI.pine". A
        // picture never turns into text, nor text into a picture.
        let picture = |l: Option<Lang>| l == Some(Lang::Image);
        let name = match (Lang::of_file(from), Lang::of_file(to)) {
            (Some(was), is) if !is_dir && (is.is_none() || picture(Some(was)) != picture(is)) => {
                format!("{to}{}", split_ext(from).1)
            }
            _ => to.to_string(),
        };
        let dest = join_path(parent_dir(from), &name);
        if dest == from {
            return;
        }
        // (Windows and macOS find the file itself when only the case changes.)
        if root.join(&dest).exists() && !same_file(&root.join(from), &root.join(&dest)) {
            self.editor.status = msg!("There's already something called {name} there.");
            return;
        }
        if let Err(e) = std::fs::rename(root.join(from), root.join(&dest)) {
            self.editor.status = msg!("Couldn't rename it: {e}");
            return;
        }
        self.follow_move(from, &dest);
        self.follow_script_move(from, &dest);
    }

    /// Moves a script or a folder into folder `dir` ("" is the scripts
    /// folder itself). A folder never goes into itself or a folder of its own.
    fn move_script(&mut self, file: &str, dir: &str) {
        let dest = join_path(dir, base_name(file));
        if dest == file || parent_dir(file) == dir || dir == file || dir.starts_with(&format!("{file}/")) {
            return;
        }
        let root = self.scripts_dir();
        if root.join(&dest).exists() {
            self.editor.status = msg!("{dir} already has a {}.", base_name(file));
            return;
        }
        match std::fs::rename(root.join(file), root.join(&dest)) {
            Ok(()) => {
                self.follow_move(file, &dest);
                self.follow_script_move(file, &dest);
                if !dir.is_empty() {
                    self.editor.open_dirs.insert(dir.to_string());
                }
                self.editor.status = msg!("Moved to {}.", if dir.is_empty() { "scripts" } else { dir });
            }
            Err(e) => self.editor.status = msg!("Couldn't move it: {e}"),
        }
    }

    /// A new folder in `dir`, with its name ready to type.
    fn new_folder(&mut self, dir: &str) {
        let root = self.scripts_dir();
        let path = std::iter::once("New folder".to_string())
            .chain((2..).map(|k| format!("New folder {k}")))
            .map(|n| join_path(dir, &n))
            .find(|p| !root.join(p).exists())
            .expect("a free name");
        match std::fs::create_dir_all(root.join(&path)) {
            Ok(()) => {
                if !dir.is_empty() {
                    self.editor.open_dirs.insert(dir.to_string());
                }
                self.editor.scripts_open = true;
                self.editor.renaming = Some((path.clone(), base_name(&path).to_string()));
            }
            Err(e) => self.editor.status = msg!("Couldn't make the folder: {e}"),
        }
    }

    /// Deletes a folder, only when it's empty (scripts are never deleted
    /// in bulk).
    fn delete_folder(&mut self, dir: &str) {
        let path = self.scripts_dir().join(dir);
        let empty = std::fs::read_dir(&path)
            .map(|mut d| d.next().is_none())
            .unwrap_or(false);
        if !empty {
            self.editor.status = msg!("{dir} isn't empty: move or delete what's in it first.");
            return;
        }
        match std::fs::remove_dir(&path) {
            Ok(()) => {
                self.editor.open_dirs.remove(dir);
                if self.editor.new_dir == dir {
                    self.editor.new_dir = parent_dir(dir).to_string();
                }
                self.editor.status = msg!("Deleted the folder {dir}.");
            }
            Err(e) => self.editor.status = msg!("Couldn't delete it: {e}"),
        }
    }

    /// Whether any chart of the layout runs this script (or is about to:
    /// a layout's script waiting to start).
    pub(crate) fn script_on_a_chart(&mut self, file: &str) -> bool {
        let mut on = false;
        self.all_charts(|a| {
            on |= a.scripts.iter().any(|r| r.file == file)
                || a.chart
                    .pending_scripts
                    .iter()
                    .any(|s| s.id.split_once(':').is_some_and(|(_, f)| f == file));
        });
        on
    }

    /// Takes the script off every chart, then deletes it (the "Delete …?"
    /// dialog's Delete).
    pub(crate) fn delete_script_everywhere(&mut self, file: &str) {
        self.all_charts(|a| {
            let uids: Vec<u64> = a
                .scripts
                .iter()
                .filter(|r| r.file == file)
                .filter_map(|r| r.uid)
                .collect();
            for uid in uids {
                a.chart.remove_study(uid);
            }
            a.scripts.retain(|r| r.file != file);
            a.chart
                .pending_scripts
                .retain(|s| s.id.split_once(':').is_none_or(|(_, f)| f != file));
        });
        self.delete_script(file);
        if self.scripts_dir().join(file).exists() {
            return;
        }
        let f = file;
        self.editor.status = msg!("Deleted {f}.");
    }

    /// Deletes a file; a picture also goes from the notes that show it.
    fn delete_script(&mut self, file: &str) {
        let shown = match Lang::of_file(file) {
            Some(Lang::Image) => self.picture_in_notes(file),
            _ => Vec::new(),
        };
        match std::fs::remove_file(self.scripts_dir().join(file)) {
            Ok(()) => {
                self.past_sync(file);
                self.drop_from_notes(shown);
                self.unpin(file);
                self.editor.broken.remove(file);
                self.editor.aside.retain(|d| d.key != file);
                if let Some(i) = self.doc_index(file) {
                    self.close_doc(i);
                }
            }
            Err(e) => self.editor.status = msg!("Couldn't delete it: {e}"),
        }
    }

    /// Saves the open script; false when it couldn't be written (the status
    /// says why, and the edit stays unsaved).
    pub(crate) fn save_script(&mut self) -> bool {
        self.save_doc(self.editor.active)
    }

    /// Saves a file, with what's being typed in one of its cells.
    fn save_doc(&mut self, at: usize) -> bool {
        let ctx = self.egui_ctx.clone();
        if let Some(d) = self.editor.docs.get_mut(at) {
            d.commit_cell(&ctx);
            d.poll_table(&ctx, true);
        }
        self.write_doc(at, By::User)
    }

    fn write_doc(&mut self, at: usize, by: By) -> bool {
        let Some(d) = self.editor.docs.get(at) else {
            return false;
        };
        // Not while the agent types into it (it's writing the file itself).
        // A picture isn't text: writing it would empty the file.
        if d.readonly || d.lang == Lang::Image || self.typing_view(&d.key).is_some() {
            return false;
        }
        let file = d.key.clone();
        let path = self.scripts_dir().join(&file);
        // Somebody else (another editor, an agent) wrote it since it was
        // read here: their edit isn't replaced without a word.
        let now = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let theirs = (now.is_some() && now != d.mtime).then(|| std::fs::read(&path).ok());
        if let Some(b) = &theirs
            && now != d.warned
            && (b.clone().and_then(encoding::decode)).is_none_or(|(t, _)| d.saved != t && d.text != t)
        {
            self.editor.docs[at].warned = now;
            self.editor.status = msg!("{file} was changed outside Opentern. Save again to replace it with yours.");
            return false;
        }
        // What's replaced is a past version (`past.rs`).
        let old = match theirs {
            Some(b) => b.map(past::Held::Bytes),
            None => now.map(|_| past::Held::Text(d.saved.clone(), d.encoding)),
        };
        let (bytes, encoding) = encoding::encode(&d.text, d.encoding);
        match write_whole(&path, bytes) {
            Ok(()) => {
                let new = past::Held::Text(self.editor.docs[at].text.clone(), encoding);
                self.past_saved(&file, now, old.into_iter().collect(), new, by);
                let d = &mut self.editor.docs[at];
                d.encoding = encoding;
                d.saved = d.text.clone();
                d.mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                // (Not the agent's doing, if it's at work.)
                self.typing.mine(&file, d.mtime);
                self.editor.status = msg!("Saved {file}.");
                self.file_written(&file);
                true
            }
            Err(e) => {
                self.editor.status = msg!("Couldn't save: {e}");
                false
            }
        }
    }

    /// In-process scripts recompile on save; Python reloads by itself.
    fn file_written(&mut self, file: &str) {
        for i in 0..self.scripts.len() {
            if self.scripts[i].file == file && self.scripts[i].lang.in_process() {
                self.compile_pine(i);
            }
        }
        self.recheck_broken();
    }

    /// Run: save, then put the script on the chart or update it there.
    pub(crate) fn run_script(&mut self) {
        let Some(d) = self.editor.doc() else { return };
        if d.readonly {
            return;
        }
        // Text, Markdown and CSV only save.
        if !d.lang.is_script() {
            self.save_script();
            return;
        }
        let file = d.key.clone();
        if self.python_held(&file) {
            if self.editor.trust_asked.as_deref() != Some(&file) {
                self.editor.status = msg!(
                    "{file} was imported, and Python has full access to this computer. Press Run again if you trust it."
                );
                self.editor.trust_asked = Some(file);
                return;
            }
            self.editor.trust_asked = None;
            if let Some(to) = self.run_target(&file) {
                self.release_python(&file);
                return self.run_there(&file, &to);
            }
            self.trust_python(&file);
            self.editor.status = msg!("Added {file} to the chart.");
            self.glance_at_chart();
            return;
        }
        if !self.save_script() {
            return;
        }
        if let Some(to) = self.run_target(&file) {
            return self.run_there(&file, &to);
        }
        if !self.scripts.iter().any(|r| r.file == file) {
            if self.add_script(&file) {
                self.editor.status.clear();
            } else if !self.show_broken(&file) {
                self.editor.status = msg!("Added {file} to the chart.");
            }
        } else if self.runs_here(&file) {
            self.editor.status = msg!("Updated {file} on the chart.");
        } else {
            // A Python script that never ran starts over by itself.
            self.editor.status.clear();
        }
        if self.script_error(&file).is_none() {
            self.glance_at_chart();
        }
    }

    /// Picks up changes made in another editor (when nothing is unsaved here).
    fn sync_editor_files(&mut self) {
        let dir = self.scripts_dir();
        let mut changed = Vec::new();
        // The agent's typing ends on what's on disk (`claude/typing.rs`).
        let typing = self.typing.now.as_ref().map(|t| t.file.clone());
        for d in self
            .editor
            .docs
            .iter_mut()
            .filter(|d| !d.readonly && d.lang != Lang::Image && Some(&d.key) != typing.as_ref())
        {
            let now = std::fs::metadata(dir.join(&d.key)).and_then(|m| m.modified()).ok();
            // One that can't be read keeps what's open (it looked empty, and
            // saving it emptied the file).
            if now.is_some()
                && now != d.mtime
                && !d.dirty()
                && let Ok((text, encoding)) = encoding::read(&dir.join(&d.key))
            {
                d.reload((text, encoding), now);
                changed.push(d.key.clone());
            }
        }
        if !changed.is_empty() {
            self.recheck_broken();
        }
        for file in changed {
            self.editor.status = msg!("Reloaded {file}: it changed on disk.");
            for i in 0..self.scripts.len() {
                if self.scripts[i].file == file && self.scripts[i].lang.in_process() {
                    self.compile_pine(i);
                }
            }
        }
    }

    /// Shows or hides hidden files in the explorer, and remembers it.
    pub(crate) fn toggle_hidden_files(&mut self) {
        let on = !self.shows_hidden_files();
        self.editor.hidden = Some(on);
        if let Err(e) = self.store.set_value("editor_hidden", if on { "shown" } else { "" }) {
            self.editor.status = msg!("Couldn't save: {e}");
        }
        self.egui_ctx.request_repaint();
    }

    pub(crate) fn shows_hidden_files(&self) -> bool {
        let saved = || self.store.value("editor_hidden").as_deref() == Some("shown");
        self.editor.hidden.unwrap_or_else(saved)
    }

    pub(crate) fn editor_tab(&mut self, ui: &mut Ui, t: &Theme) {
        self.commit_left(ui.ctx());
        self.sync_editor_files();
        self.editor.hidden = Some(self.shows_hidden_files());
        self.list_files();
        let files = self.editor.listed.0.clone();
        if !self.editor.started {
            self.editor.started = true;
            if self.editor.docs.is_empty()
                && let Some(f) = files.iter().find(|f| Lang::of_file(f) != Some(Lang::Image))
            {
                self.open_in_editor(&f.clone());
            }
        }
        let in_note = self
            .editor
            .doc()
            .is_some_and(|d| d.lang == Lang::Markdown && ui.memory(|m| m.has_focus(Id::new(("code", &d.key)))));
        // Shortcuts that work anywhere in the tab; from elsewhere, only with
        // keys the app has no use for.
        if let Some(d) = self.editor.doc()
            && ui.memory(|m| m.has_focus(Id::new(("code", &d.key))))
        {
            self.editor.home = true;
        }
        self.note_changes(ui.ctx());
        self.table_keys(ui.ctx());
        // (A cell being typed in has its own undo.)
        let in_cell = self.table_doc().is_some_and(|d| d.table.typing());
        let asks = self.editor_asks() || self.asks_to_leave();
        // Enter, with or without Ctrl, belongs to the box being typed in: the
        // agent's sends with it.
        let typing =
            ui.memory(|m| m.has_focus(Id::new("claude-input"))) || (!self.editor.home && ui.ctx().text_edit_focused());
        let pressed = |a: &App, e| {
            let ours = match a.keys.editor(e) {
                Some(c) if c.key == Key::Enter && typing => false,
                Some(c) => a.editor.home || a.keys.action(c).is_none(),
                None => true,
            };
            a.modal.is_none() && !asks && ours && a.keys.pressed(ui, e)
        };
        let run = pressed(self, Ed::Run);
        let save = pressed(self, Ed::Save);
        // Held down, it closes one file, not all of them.
        let held = ui.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Key { repeat: true, .. }))
        });
        let close = pressed(self, Ed::Close) && !held;
        // (Shift first: Ctrl T is in Ctrl Shift T.)
        let reopen = pressed(self, Ed::Reopen);
        let new = pressed(self, Ed::New) && !held;
        // Undo is the open file's while its text has the cursor or nothing
        // does; a field being typed in has its own.
        let (mut undo, mut redo) = (false, false);
        let on = ui.memory(|m| m.focused());
        if !in_cell && (on.is_none() || on == self.editor.doc().map(|d| Id::new(("code", &d.key)))) {
            // (Shift first: Ctrl Z is in Ctrl Shift Z.)
            redo = pressed(self, Ed::Redo);
            if let Some(c) = self
                .keys
                .second_redo()
                .filter(|_| self.editor.home && !asks && self.modal.is_none())
            {
                redo |= ui.input_mut(|i| c.take(i));
            }
            undo = pressed(self, Ed::Undo);
        }
        // Ctrl+B in a note makes the text bold.
        let note_has = |e| {
            self.keys
                .editor(e)
                .is_some_and(|c| self.keys.editor(Ed::Files) == Some(c))
        };
        let side = !(in_note && (note_has(Ed::Bold) || note_has(Ed::Italic))) && pressed(self, Ed::Files);
        // The same keys are Replace's in the code (Ctrl+H).
        if crate::listnav::hears(ui.ctx(), Id::new("explorer-keys")) && pressed(self, Ed::Hidden) {
            self.toggle_hidden_files();
        }
        if run {
            self.run_script();
        } else if save {
            self.save_script();
        }
        if undo || redo {
            self.undo_code(ui.ctx(), redo);
        }
        if reopen {
            self.reopen_doc();
            self.focus_code(ui.ctx());
        } else if new {
            self.new_file(ui.ctx());
        }
        if close {
            let code = |a: &App| a.editor.doc().map(|d| Id::new(("code", &d.key)));
            let typing =
                code(self).is_some_and(|id| ui.memory(|m| m.has_focus(id))) || self.find_field(ui.ctx()).is_some();
            self.close_or_ask(self.editor.active);
            // The next file is ready to type in.
            if typing
                && !self.editor_asks()
                && let Some(id) = code(self)
            {
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
        if side {
            self.editor.sidebar = !self.editor.sidebar;
        }

        let full = ui.max_rect();
        // While it asks something, the editor under it takes no input.
        if self.editor_asks() || self.asks_to_leave() {
            ui.disable();
        }
        let c = code_colors(t);
        ui.painter().rect_filled(full, CornerRadius::ZERO, c.bg);
        let status = Rect::from_min_max(pos2(full.left(), full.bottom() - STATUS_H), full.max);
        let work = Rect::from_min_max(full.min, pos2(full.right(), status.top()));
        // The files fold and open as the panels do: uncovered at their width.
        let files_w = |of: f32| self.editor.explorer_w.clamp(170.0, (of * 0.45).max(170.0));
        let ew = files_w(work.width());
        let out = motion::glide(ui.ctx(), Id::new("editor-files-fold"), self.editor.sidebar);
        let main = Rect::from_min_max(pos2(work.left() + ew * out, work.top()), work.max);
        // What the code beside them will have in the end.
        let panel = self.desks.settled;
        let to = work.width() + panel.map_or(0.0, |s| s.x);
        let to = to - if self.editor.sidebar { files_w(to) } else { 0.0 };
        let moving = panel.is_some() || (out > 0.0 && out < 1.0);
        self.desks.settled = moving.then(|| vec2(to - main.width(), panel.map_or(0.0, |s| s.y)));
        self.editor.files_moving = out > 0.0 && out < 1.0;
        if out > 0.0 {
            let side = Rect::from_min_size(work.min, vec2(ew, work.height()));
            let seen = side.with_max_x(main.left());
            ui.painter().rect_filled(seen, CornerRadius::ZERO, c.side);
            ui.painter()
                .vline(seen.right() - 0.5, seen.y_range(), Stroke::new(1.0, c.line));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(side));
            child.set_clip_rect(seen.with_max_x(seen.right() - 1.0).intersect(ui.clip_rect()));
            if !self.editor.sidebar {
                child.disable();
            }
            self.explorer(&mut child, t, &files);
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(main));
        child.set_clip_rect(main.intersect(ui.clip_rect()));
        self.editor_main(&mut child, t, 1.0 - out);
        self.desks.settled = panel;
        self.drop_on_code(ui, t, main);
        // After the explorer and the code, so its line shows whole (as the
        // Problems panel's does) and it takes the pointer over them.
        if out >= 1.0 {
            let edge = Rect::from_min_max(
                pos2(main.left() - 3.0, work.top()),
                pos2(main.left() + 3.0, work.bottom()),
            );
            let d = crate::widgets::drag_handle(ui, t, edge, "explorer-resize", true);
            if d != 0.0 {
                self.editor.explorer_w = (ew + d).clamp(170.0, 460.0);
            }
        }
        self.status_bar(ui, t, status);
        // What was typed this frame, so it's known before anything saves it.
        self.note_changes(ui.ctx());
        self.editor_questions(ui, t, full);
    }

    /// Files dragged from the explorer onto the code open there (a file
    /// already open switches to its tab); folders are left out. The area
    /// is outlined while they're over it.
    fn drop_on_code(&mut self, ui: &Ui, t: &Theme, main: Rect) {
        let Some(l) = egui::DragAndDrop::payload::<Lifted>(ui.ctx()) else {
            return;
        };
        let Some(p) = ui.ctx().pointer_latest_pos() else { return };
        if !main.contains(p) {
            return;
        }
        let root = self.scripts_dir();
        let files: Vec<String> =
            l.0.iter()
                .filter(|f| Lang::of_file(f).is_some() && !root.join(f).is_dir())
                .cloned()
                .collect();
        // Pictures held over an open note go into it.
        let note = self.editor.doc().filter(|d| d.lang == Lang::Markdown);
        let note = note.filter(|_| files.iter().all(|f| Lang::of_file(f) == Some(Lang::Image)));
        let note = note.map(|d| Id::new(("code", &d.key)));
        if files.is_empty() {
            return;
        }
        let r = main.shrink(3.0);
        let painter = ui
            .ctx()
            .layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::new("code-drop")));
        painter.rect_filled(r, CornerRadius::same(8), t.accent_soft().gamma_multiply(0.5));
        painter.rect_stroke(
            r,
            CornerRadius::same(8),
            Stroke::new(1.5, t.accent.gamma_multiply(0.7)),
            egui::StrokeKind::Inside,
        );
        if ui.input(|i| i.pointer.any_released()) {
            egui::DragAndDrop::clear_payload(ui.ctx());
            if let Some(id) = note {
                let files: Vec<_> = files.iter().map(|f| root.join(f)).collect();
                return self.add_pictures(ui.ctx(), id, &files);
            }
            for f in &files {
                self.open_in_editor(f);
            }
        }
    }

    /// What dragging `path` lifts: the picked rows when it's one of them,
    /// else just it.
    fn lifted(&self, path: &str) -> Lifted {
        if self.editor.picked.len() > 1 && self.editor.picked.iter().any(|p| p == path) {
            Lifted(self.editor.picked.clone())
        } else {
            Lifted(vec![path.to_string()])
        }
    }

    /// A Ctrl click adds a row to the picked ones or takes it out; a Shift
    /// click picks every row from the last one clicked to this one, as the
    /// Object tree does. `order`: the rows as shown.
    fn pick_row(&mut self, order: &[(String, bool)], path: String, shift: bool) {
        let e = &mut self.editor;
        // The row lit before (the last one clicked, or the open file) is
        // where a run starts and what a first Ctrl click adds to.
        let lit = e
            .anchor
            .clone()
            .or_else(|| e.cursor.clone())
            .or_else(|| e.docs.get(e.active).map(|d| d.key.clone()))
            .filter(|p| order.iter().any(|(q, _)| q == p));
        let at = |p: &str| order.iter().position(|(q, _)| q == p);
        if shift && let Some(a) = lit.as_deref().and_then(at) {
            if let Some(b) = at(&path) {
                let (lo, hi) = (a.min(b), a.max(b));
                e.picked = order[lo..=hi].iter().map(|(p, _)| p.clone()).collect();
            }
        } else {
            if e.picked.is_empty()
                && let Some(l) = &lit
                && *l != path
            {
                e.picked.push(l.clone());
            }
            if let Some(i) = e.picked.iter().position(|p| *p == path) {
                e.picked.remove(i);
            } else {
                e.picked.push(path.clone());
            }
            e.anchor = Some(path.clone());
        }
        e.cursor = Some(path);
    }

    fn explorer(&mut self, ui: &mut Ui, t: &Theme, files: &[String]) {
        use crate::widgets as w;
        let c = code_colors(t);
        let full = ui.max_rect();
        // The keys, as in VS Code's: arrows move (Right opens a folder, Left
        // closes it or goes to its folder), Enter opens, F2 renames, Delete
        // deletes (asking first), Ctrl C / X / V copy, cut and paste a
        // script into the folder at the cursor, a letter jumps to the next
        // name starting with it.
        let claim = crate::listnav::Claim {
            letters: true,
            sideways: true,
            rename: true,
            delete: true,
            clipboard: true,
            ..Default::default()
        };
        let keys_id = Id::new("explorer-keys");
        // The cursor also moves by paste and by Left to a folder.
        crate::listnav::put_cursor(ui.ctx(), keys_id, self.editor.cursor.clone());
        let (mut keys, nav) = crate::listnav::List::<String>::begin(ui, keys_id, full, claim);
        if let Some(k) = &nav.moved {
            self.editor.cursor = Some(k.clone());
            self.editor.picked.clear();
            self.editor.anchor = Some(k.clone());
        }
        // Rows in the order shown: (path, is a folder).
        let mut order: Vec<(String, bool)> = Vec::new();
        let head = Rect::from_min_size(full.min, vec2(full.width(), 40.0));
        // (Four buttons of 26 beside it; without the room, they're all.)
        let font = theme::semibold(13.0);
        if w::widest(ui, font.clone(), [tr("Explorer")]) <= head.width() - 16.0 - 114.0 {
            ui.painter().text(
                pos2(head.left() + 16.0, head.center().y),
                Align2::LEFT_CENTER,
                tr("Explorer"),
                font,
                c.text,
            );
        }
        let mut bar = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(head.shrink2(vec2(8.0, 7.0)))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        bar.spacing_mut().item_spacing.x = 0.0;
        let hide = self.keys.tip(tr("Hide the sidebar"), Action::Editor(Ed::Files));
        let (at, _) = bar.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
        let id = bar.id().with("hide");
        if fold_button(&bar, t, id, at.center(), Side::Left, true, &hide).clicked() {
            self.editor.sidebar = false;
        }
        let find = self.editor.filtering;
        if w::tool_button(&mut bar, t, ph::MAGNIFYING_GLASS, "", find, 26.0).clicked() {
            self.editor.filtering = !find;
            self.editor.filter.clear();
        }
        if w::tool_button(&mut bar, t, ph::FOLDER_SIMPLE_PLUS, tr("New folder"), false, 26.0).clicked() {
            let dir = self.editor.new_dir.clone();
            self.new_folder(&dir);
        }
        let add = w::tool_button(&mut bar, t, ph::PLUS, tr("New file"), false, 26.0);
        let menu_id = Id::new("new-script-menu");
        if self.still_menu.as_deref() == Some("new-script") {
            self.still_menu = None;
            egui::Popup::open_id(ui.ctx(), menu_id);
        }
        egui::Popup::menu(&add).id(menu_id).show(|ui| {
            ui.set_width(180.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            if let Some((lang, kind)) = new_script_rows(ui, t) {
                self.new_script(lang, kind);
            }
        });

        let mut y = head.bottom();
        if self.editor.filtering {
            let r = Rect::from_min_size(pos2(full.left() + 10.0, y), vec2(full.width() - 20.0, 34.0));
            let mut f = ui.new_child(egui::UiBuilder::new().max_rect(r));
            let resp = w::search_field(&mut f, t, &mut self.editor.filter, tr("Search"), r.width());
            if !resp.has_focus() && self.editor.filter.is_empty() && f.input(|i| i.key_pressed(Key::Escape)) {
                self.editor.filtering = false;
            }
            y += 38.0;
        }

        if !self.editor.outline_read {
            self.editor.outline_read = true;
            self.editor.outline_open = self.store.value("editor_outline").as_deref() != Some("closed");
        }
        // The outline sits at the bottom, the files above it.
        let outline_items = self.editor.doc().map(|d| outline(&d.text, d.lang)).unwrap_or_default();
        let outline = motion::glide(ui.ctx(), Id::new("editor-outline-fold"), self.editor.outline_open);
        let tall = (HEAD + ROW * outline_items.len().max(1) as f32 + 6.0).min(full.height() * 0.4);
        let outline_h = motion::lerp(HEAD, tall.max(HEAD), outline);
        let files_rect = Rect::from_min_max(pos2(full.left(), y), pos2(full.right(), full.bottom() - outline_h));
        let outline_rect = Rect::from_min_max(pos2(full.left(), files_rect.bottom()), full.max);

        let q = self.editor.filter.trim().to_lowercase();
        let active_key = self.editor.doc().map(|d| d.key.clone());
        if active_key != self.editor.seen_active {
            self.editor.seen_active = active_key.clone();
            self.editor.cursor = None;
        }
        let mut open = None;
        let mut action: Option<(u8, String)> = None;
        let rows_order = self.explorer_order().clone();
        let attachments = self.attachments_row();
        let pins: Vec<String> = self.pins().iter().filter(|p| files.contains(p)).cloned().collect();
        let (ctrl, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
        // A Ctrl or Shift click (picking rows), handled once every row is
        // in `order`; where dragged rows would land, and where they did.
        let mut click: Option<String> = None;
        let mut hint: Option<(Place, Rect, usize)> = None;
        let mut dropped: Option<(Vec<String>, Place)> = None;
        let multi = self.editor.picked.len() > 1;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(files_rect));
        child.set_clip_rect(files_rect.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical()
            .id_salt("explorer")
            .auto_shrink([false; 2])
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                // The scripts folder as a tree; with a filter, matching
                // scripts as a flat list of paths.
                let dirs = self.editor.listed.1.clone();
                // One row is lit: the one last clicked or moved to with the
                // keys, else the open script.
                let lit = match &self.editor.cursor {
                    Some(c) if files.contains(c) || dirs.contains(c) => Some(c.clone()),
                    _ => active_key.clone(),
                };
                let root_open = self.editor.scripts_open || !q.is_empty();
                // A folder's files slide out and back; those of one that's
                // folding away are still drawn.
                let fold = |path: &str| Id::new(("explorer-fold", path));
                let root_shown = motion::glide(ui.ctx(), fold(""), root_open) > 0.0 || root_open;
                let shown_dirs: std::collections::HashSet<String> = dirs
                    .iter()
                    .filter(|d| {
                        let open = self.editor.open_dirs.contains(*d);
                        motion::glide(ui.ctx(), fold(d), open) > 0.0 || open
                    })
                    .cloned()
                    .collect();
                {
                    let file = |f: &String| Node::File {
                        path: f.clone(),
                        depth: 0,
                    };
                    let mut rows: Vec<Node> = Vec::new();
                    if q.is_empty() {
                        // Pinned files are at the top as well as in their
                        // folders.
                        if !pins.is_empty() {
                            rows.push(Node::Pinned);
                            rows.extend(pins.iter().map(file));
                        }
                        rows.push(Node::Files);
                        if root_shown {
                            rows.extend(tree(files, &dirs, &shown_dirs, &rows_order, &attachments));
                        }
                    } else {
                        rows.push(Node::Files);
                        rows.extend(files.iter().filter(|f| f.to_lowercase().contains(&q)).map(file));
                    }
                    // Pinned files whose own rows show too.
                    let twice: Vec<String> = rows
                        .iter()
                        .skip(pins.len() + 1)
                        .filter_map(|r| match r {
                            Node::File { path, .. } if q.is_empty() && pins.contains(path) => Some(path.clone()),
                            _ => None,
                        })
                        .collect();
                    // The open folders the row is in, by depth.
                    let mut drawers: Vec<(usize, w::Drawer)> = Vec::new();
                    for (n, row) in rows.into_iter().enumerate() {
                        let on_top = q.is_empty() && n <= pins.len() && !pins.is_empty();
                        let level = match &row {
                            Node::Dir { depth, .. } | Node::File { depth, .. } => depth + 1,
                            Node::Pinned | Node::Files => 0,
                        };
                        while drawers.last().is_some_and(|(d, _)| *d >= level) {
                            if let Some((_, d)) = drawers.pop() {
                                d.end(ui);
                            }
                        }
                        let (path, depth) = match &row {
                            Node::Dir { path, depth, .. } | Node::File { path, depth } => (path.clone(), *depth),
                            Node::Pinned => {
                                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD), Sense::hover());
                                ui.painter().text(
                                    pos2(r.left() + 12.0, r.center().y),
                                    Align2::LEFT_CENTER,
                                    tr("Pinned"),
                                    theme::semibold(12.5),
                                    c.text2,
                                );
                                continue;
                            }
                            Node::Files => {
                                let head = folder_row(ui, t, tr("Files"), root_open, files.len());
                                if head.clicked() {
                                    self.editor.scripts_open = !self.editor.scripts_open;
                                    self.editor.new_dir.clear();
                                    self.editor.cursor = None;
                                }
                                row_drop(ui, &head, "", true, true, 0, &mut hint, &mut dropped);
                                head.context_menu(|ui| folder_menu(ui, t, "", &dirs, &mut action));
                                drawers.extend(w::drawer(ui, fold(""), root_open).map(|d| (0, d)));
                                if files.is_empty() && dirs.is_empty() && root_open {
                                    ui.horizontal(|ui| {
                                        ui.add_space(30.0);
                                        let text = egui::RichText::new(tr("No scripts yet. Press + to start one."))
                                            .font(theme::regular(12.0))
                                            .color(c.dim);
                                        ui.add(egui::Label::new(text).wrap());
                                    });
                                }
                                continue;
                            }
                        };
                        // Being renamed: a field in the row's place.
                        if let Some((from, to)) = &mut self.editor.renaming
                            && *from == path
                            && (!twice.contains(&path) || self.editor.rename_pin == on_top)
                        {
                            // In the row's own place and height: its icon, then
                            // the name in a box whose text sits where the name
                            // does (as VS Code's).
                            let (rowr, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                            let x0 = rowr.left() + 14.0 + (depth + 1) as f32 * 14.0;
                            let is_dir = matches!(row, Node::Dir { .. });
                            let (glyph, col) = if is_dir {
                                (ph::FOLDER_SIMPLE, Color32::from_rgb(0xE0, 0xA8, 0x4E))
                            } else {
                                file_icon(Lang::of_file(&path).unwrap_or(Lang::Pine))
                            };
                            ui.painter().text(
                                pos2(x0 + 6.0, rowr.center().y),
                                Align2::CENTER_CENTER,
                                glyph,
                                theme::regular(14.0),
                                col,
                            );
                            let pad = 5.0;
                            let boxr = Rect::from_min_max(
                                pos2(x0 + 20.0 - pad, rowr.top() + 2.0),
                                pos2(pill(rowr).right(), rowr.bottom() - 2.0),
                            );
                            ui.painter().rect(
                                boxr,
                                CornerRadius::same(6),
                                t.field(),
                                egui::Stroke::new(1.0, motion::with_alpha(t.accent, 0.55)),
                                egui::StrokeKind::Inside,
                            );
                            ui.scope_builder(egui::UiBuilder::new().max_rect(boxr), |ui| {
                                let font = theme::regular(13.0);
                                let text_h = ui.fonts_mut(|f| f.row_height(&font));
                                // egui leaves out a frameless field's margin: the
                                // frame carries it, so the text lands on the name.
                                let my = ((boxr.height() - text_h) / 2.0).max(0.0);
                                let r = ui.add(
                                    egui::TextEdit::singleline(to)
                                        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                                            left: pad as i8,
                                            right: pad as i8,
                                            top: my.floor() as i8,
                                            bottom: my.ceil() as i8,
                                        }))
                                        .desired_width(boxr.width() - 2.0 * pad)
                                        .text_color(code_colors(t).text)
                                        .font(font),
                                );
                                if !r.has_focus() && !r.lost_focus() {
                                    r.request_focus();
                                }
                                let (enter, esc) =
                                    ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
                                if r.lost_focus() || enter || esc {
                                    action = Some(if esc { (9, String::new()) } else { (3, to.clone()) });
                                }
                            });
                            continue;
                        }
                        match row {
                            Node::Pinned | Node::Files => {}
                            Node::Dir { path, depth, count, .. } => {
                                let open = self.editor.open_dirs.contains(&path);
                                order.push((path.clone(), true));
                                let picked = if multi {
                                    self.editor.picked.contains(&path)
                                } else {
                                    lit.as_deref() == Some(path.as_str())
                                };
                                let resp = dir_row(ui, t, base_name(&path), open, depth + 1, count, picked);
                                keys.row_named(ui, t, path.clone(), pill(resp.rect), picked, base_name(&path));
                                if resp.clicked() {
                                    if ctrl || shift {
                                        click = Some(path.clone());
                                    } else {
                                        action = Some((15, path.clone()));
                                        self.editor.cursor = Some(path.clone());
                                        self.editor.picked.clear();
                                        self.editor.anchor = Some(path.clone());
                                    }
                                }
                                if resp.double_clicked() && !ctrl && !shift {
                                    action = Some((4, path.clone()));
                                }
                                if resp.drag_started() {
                                    resp.dnd_set_drag_payload(self.lifted(&path));
                                }
                                row_drop(ui, &resp, &path, true, open, depth + 1, &mut hint, &mut dropped);
                                resp.context_menu(|ui| folder_menu(ui, t, &path, &dirs, &mut action));
                                drawers.extend(w::drawer(ui, fold(&path), open).map(|d| (depth + 1, d)));
                            }
                            Node::File { path: f, depth } => {
                                let lang = Lang::of_file(&f).unwrap_or(Lang::Pine);
                                let on_chart = self.runs_here(&f);
                                let selected = lit.as_deref() == Some(f.as_str());
                                let mut docs = self.editor.docs.iter().chain(&self.editor.aside);
                                let dirty = docs.any(|d| d.key == f && d.dirty());
                                // Filtered: the path, so same names in two folders read apart.
                                let label = if q.is_empty() { base_name(&f) } else { f.as_str() };
                                let pinned = pins.contains(&f);
                                // The keys walk a file's own row when both show.
                                let walked = !on_top || !twice.contains(&f);
                                if walked {
                                    order.push((f.clone(), false));
                                }
                                let lifted =
                                    egui::DragAndDrop::payload::<Lifted>(ui.ctx()).is_some_and(|d| d.0.contains(&f));
                                let selected = if multi {
                                    self.editor.picked.contains(&f)
                                } else {
                                    selected
                                };
                                let resp = file_row(ui, t, lang, label, selected, on_chart, dirty, depth + 1, lifted);
                                // The open script's fill already marks it.
                                if walked {
                                    keys.row_named(ui, t, f.clone(), pill(resp.rect), selected, base_name(&f));
                                }
                                if resp.clicked() || resp.secondary_clicked() {
                                    self.editor.rename_pin = on_top;
                                }
                                if resp.drag_started() {
                                    resp.dnd_set_drag_payload(self.lifted(&f));
                                }
                                if !on_top {
                                    row_drop(ui, &resp, &f, false, false, depth + 1, &mut hint, &mut dropped);
                                }
                                if resp.clicked() {
                                    if ctrl || shift {
                                        click = Some(f.clone());
                                    } else {
                                        open = Some(f.clone());
                                        self.editor.cursor = Some(f.clone());
                                        self.editor.picked.clear();
                                        self.editor.anchor = Some(f.clone());
                                    }
                                }
                                if resp.double_clicked() && !ctrl && !shift {
                                    action = Some((4, f.clone()));
                                }
                                let mut menu = egui::Popup::context_menu(&resp);
                                if self.still_menu.as_deref() == Some("file") && lit.as_deref() == Some(f.as_str()) {
                                    menu = menu.at_position(resp.rect.center()).open(true);
                                }
                                menu.show(|ui| {
                                    ui.set_width(210.0);
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    let mut item = |ui: &mut Ui, icon, label: &str, what: u8| {
                                        if w::menu_item(ui, t, Some(icon), label, "", false).clicked() {
                                            action = Some((what, f.clone()));
                                            ui.close();
                                        }
                                    };
                                    if lang.is_script() {
                                        item(
                                            ui,
                                            ph::PLAY,
                                            if on_chart {
                                                tr("Update on chart")
                                            } else {
                                                tr("Add to chart")
                                            },
                                            1,
                                        );
                                    }
                                    match pinned {
                                        true => item(ui, ph::PUSH_PIN_SLASH, tr("Unpin"), 17),
                                        false => item(ui, ph::PUSH_PIN, tr("Pin"), 17),
                                    }
                                    item(ui, ph::COPY, tr("Duplicate"), 2);
                                    item(ui, ph::PENCIL_SIMPLE, tr("Rename"), 4);
                                    let mut moved = None;
                                    move_menu(ui, t, &f, &dirs, &mut moved);
                                    if self.past_item(ui, t, &f) {
                                        action = Some((18, f.clone()));
                                    }
                                    if w::menu_item(
                                        ui,
                                        t,
                                        Some(ph::ARROW_SQUARE_OUT),
                                        tr("Open in your editor"),
                                        "",
                                        false,
                                    )
                                    .clicked()
                                    {
                                        action = Some((5, f.clone()));
                                        ui.close();
                                    }
                                    if moved.is_some() {
                                        action = moved;
                                    }
                                    w::menu_rule(ui, t);
                                    if w::menu_danger(ui, t, Some(ph::TRASH), tr("Delete")).clicked() {
                                        action = Some((16, f.clone()));
                                        ui.close();
                                    }
                                });
                            }
                        }
                    }
                    for (_, d) in drawers.into_iter().rev() {
                        d.end(ui);
                    }
                }
                // Where dragged rows would land: a line between rows, or
                // a folder lit up.
                if let Some((place, r, depth)) = &hint {
                    drop_hint(ui, t, place, *r, *depth);
                }
                // Held near the top or bottom, the list scrolls on, so rows
                // can go anywhere in a long list.
                if egui::DragAndDrop::payload::<Lifted>(ui.ctx()).is_some()
                    && let Some(p) = ui.ctx().pointer_latest_pos()
                    && (files_rect.left()..=files_rect.right()).contains(&p.x)
                {
                    let edge = 28.0;
                    let dt = ui.input(|i| i.stable_dt).min(0.05);
                    let up = (files_rect.top() + edge - p.y).max(0.0);
                    let down = (p.y - (files_rect.bottom() - edge)).max(0.0);
                    let speed = |past: f32| {
                        if past > 0.0 {
                            (120.0 + past * 14.0).min(1600.0) * dt
                        } else {
                            0.0
                        }
                    };
                    let dy = speed(up) - speed(down);
                    if dy != 0.0 {
                        ui.scroll_with_delta_animation(vec2(0.0, dy), egui::style::ScrollAnimation::none());
                        ui.ctx().request_repaint();
                    }
                }
                // Built-ins' Pine source, read-only.
                let list: Vec<(&str, &str)> = crate::sources::SOURCES
                    .iter()
                    .filter_map(|(id, _)| opentern_series::builtins::by_id(id).map(|m| (*id, m.name)))
                    .filter(|(_, n)| q.is_empty() || n.to_lowercase().contains(&q))
                    .collect();
                let open_list = self.editor.show_builtins || !q.is_empty();
                if folder_row(ui, t, tr("Built-in indicators"), open_list, list.len()).clicked() {
                    self.editor.show_builtins = !self.editor.show_builtins;
                }
                if let Some(inside) = w::drawer(ui, Id::new("explorer-builtins-fold"), open_list) {
                    for (id, name) in list {
                        let key = format!("builtin:{id}");
                        let selected = lit.as_deref() == Some(key.as_str());
                        if file_row(ui, t, Lang::Pine, name, selected, false, false, 1, false).clicked() {
                            open = Some(key);
                            self.editor.cursor = None;
                        }
                    }
                    inside.end(ui);
                }
                ui.add_space(8.0);
            });

        // A script being dragged follows the pointer as a small chip.
        let dirs = &self.editor.listed.1;
        if let Some(l) = egui::DragAndDrop::payload::<Lifted>(ui.ctx())
            && let Some(f) = l.0.first()
            && (files.contains(f) || dirs.contains(f))
            && let Some(at) = ui.ctx().pointer_hover_pos()
        {
            // Several: the first one's name and how many more.
            let name = match l.0.len() {
                1 => base_name(f).to_string(),
                n => format!("{} +{}", base_name(f), n - 1),
            };
            let (icon, col) = if dirs.contains(f) {
                (ph::FOLDER_SIMPLE, Color32::from_rgb(0xE0, 0xA8, 0x4E))
            } else {
                file_icon(Lang::of_file(f).unwrap_or(Lang::Pine))
            };
            drag_chip(ui, t, at, icon, col, name);
        }

        // Outline: what's defined in the open file; a click goes there.
        ui.painter().hline(
            outline_rect.x_range(),
            outline_rect.top() + 0.5,
            Stroke::new(1.0, c.line),
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(outline_rect));
        child.set_clip_rect(outline_rect.intersect(ui.clip_rect()));
        child.spacing_mut().item_spacing.y = 0.0;
        if folder_row(
            &mut child,
            t,
            tr("Outline"),
            self.editor.outline_open,
            outline_items.len(),
        )
        .clicked()
        {
            self.editor.outline_open = !self.editor.outline_open;
            let v = if self.editor.outline_open { "open" } else { "closed" };
            if let Err(e) = self.store.set_value("editor_outline", v) {
                self.editor.status = msg!("Couldn't save: {e}");
            }
        }
        let mut jump = None;
        if outline > 0.0 {
            child.multiply_opacity(outline);
            egui::ScrollArea::vertical()
                .id_salt("outline")
                .auto_shrink([false; 2])
                .show(&mut child, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if outline_items.is_empty() {
                        ui.horizontal(|ui| {
                            ui.add_space(30.0);
                            let text = egui::RichText::new(tr("Nothing defined yet."))
                                .font(theme::regular(12.0))
                                .color(c.dim);
                            ui.add(egui::Label::new(text).truncate());
                        });
                    }
                    for (line, name, kind) in &outline_items {
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                        let hover = motion::hover_if(&resp, ui.rect_contains_pointer(r));
                        ui.painter().rect_filled(
                            pill(r),
                            CornerRadius::same(6),
                            motion::with_alpha(t.hover_wash(), hover),
                        );
                        let (icon, col) = match kind {
                            Outline::Function => (ph::CUBE, c.keyword),
                            Outline::Input => (ph::SLIDERS_HORIZONTAL, c.ns),
                            Outline::Type => (ph::BRACKETS_CURLY, c.number),
                            Outline::Variable => (ph::CUBE_TRANSPARENT, c.func),
                        };
                        let p = ui.painter();
                        p.text(
                            pos2(r.left() + 30.0, r.center().y),
                            Align2::CENTER_CENTER,
                            icon,
                            theme::regular(12.5),
                            col,
                        );
                        p.text(
                            pos2(r.left() + 44.0, r.center().y),
                            Align2::LEFT_CENTER,
                            name,
                            theme::regular(12.5),
                            c.text,
                        );
                        p.text(
                            pos2(r.right() - 12.0, r.center().y),
                            Align2::RIGHT_CENTER,
                            (line + 1).to_string(),
                            FontId::monospace(11.0),
                            c.dim,
                        );
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            jump = Some(*line);
                        }
                    }
                });
        }
        if let (Some(line), Some(d)) = (jump, self.editor.docs.get_mut(self.editor.active)) {
            d.jump = Some(line);
        }

        keys.end(ui);
        if self.editor.renaming.is_none() {
            self.tree_keys(ui, &order, nav, &mut open, &mut action);
        }
        if let Some(p) = click {
            self.pick_row(&order, p, shift);
        }
        if let Some((paths, place)) = dropped {
            self.place_rows(paths, place);
        }
        // With rows picked, the menu's Move to and Delete, and the Delete
        // key, act on all of them.
        let rows = self.editor.picked.clone();
        let all = |p: &str| multi && rows.iter().any(|q| q == p);
        match &action {
            Some((13, both)) => {
                if let Some((file, dir)) = both.split_once('\0')
                    && all(file)
                {
                    let picked = self.editor.picked.clone();
                    self.place_rows(picked, Place::Into(dir.to_string()));
                    action = None;
                }
            }
            Some((6 | 11 | 16, p)) if all(p) => {
                self.editor.deleting = None;
                self.editor.confirm_many = self.editor.picked.clone();
                action = None;
            }
            _ => {}
        }
        if let Some(k) = open {
            match k.strip_prefix("builtin:") {
                Some(id) => self.open_builtin_source(id),
                None => {
                    // New scripts go next to the one opened.
                    self.editor.new_dir = parent_dir(&k).to_string();
                    self.open_in_editor(&k);
                }
            }
        }
        match action {
            Some((1, f)) => {
                self.open_in_editor(&f);
                self.run_script();
            }
            Some((2, f)) => self.duplicate_script(&f),
            Some((3, to)) => {
                if let Some((from, _)) = self.editor.renaming.take() {
                    self.rename_path(&from, &to);
                }
            }
            Some((4, f)) => {
                let name = base_name(&f).to_string();
                self.editor.renaming = Some((f, name));
            }
            // Folders: a new folder or script in one, delete, open in the
            // file manager, open/close, and a script dropped on one.
            Some((10, dir)) => self.new_folder(&dir),
            Some((11, dir)) => self.delete_folder(&dir),
            Some((12, dir)) => {
                let path = self.scripts_dir().join(&dir);
                let _ = std::fs::create_dir_all(&path);
                crate::app::open_path(&path);
            }
            Some((13, both)) => {
                if let Some((file, dir)) = both.split_once('\0') {
                    self.move_script(file, dir);
                }
            }
            Some((14, all)) => {
                let mut parts = all.split('\0');
                if let (Some(dir), Some(ext), Some(kind)) = (parts.next(), parts.next(), parts.next())
                    && let Some(lang) = Lang::of_file(&format!("x{ext}"))
                {
                    self.editor.new_dir = dir.to_string();
                    if !dir.is_empty() {
                        self.editor.open_dirs.insert(dir.to_string());
                    }
                    self.new_script(lang, NewKind::from_code(kind));
                }
            }
            Some((15, dir)) => {
                if !self.editor.open_dirs.remove(&dir) {
                    self.editor.open_dirs.insert(dir.clone());
                }
                self.editor.new_dir = dir;
            }
            Some((18, f)) => self.open_past(&f),
            Some((5, f)) => crate::app::open_path(&self.scripts_dir().join(&f)),
            Some((17, f)) => self.toggle_pins(match all(&f) {
                true => rows.iter().filter(|p| files.contains(p)).cloned().collect(),
                false => vec![f],
            }),
            // The menu's Delete: at once, unless it's on a chart.
            Some((16, f)) => {
                self.editor.deleting = None;
                if self.script_on_a_chart(&f) {
                    self.editor.confirm_delete = Some(f);
                } else {
                    self.delete_script(&f);
                    self.editor.status = msg!("Deleted {f}.");
                }
            }
            // The Delete key: pressed twice, or asks when it's on a chart.
            Some((6, f)) => {
                if self.script_on_a_chart(&f) {
                    self.editor.deleting = None;
                    self.editor.confirm_delete = Some(f);
                } else if self.editor.deleting.as_deref() == Some(f.as_str()) {
                    self.editor.deleting = None;
                    self.delete_script(&f);
                    self.editor.status = msg!("Deleted {f}.");
                } else {
                    self.editor.status = msg!("Delete {f}? Choose Delete again to confirm.");
                    self.editor.deleting = Some(f);
                }
            }
            Some((9, _)) => self.editor.renaming = None,
            _ => {}
        }
    }

    /// What the explorer's keys did (`explorer` lists them).
    fn tree_keys(
        &mut self,
        ui: &mut Ui,
        order: &[(String, bool)],
        nav: crate::listnav::Nav<String>,
        open: &mut Option<String>,
        action: &mut Option<(u8, String)>,
    ) {
        let row = |p: &Option<String>| {
            p.as_ref()
                .and_then(|p| order.iter().position(|(q, _)| q == p))
                .map(|k| (k, order[k].0.clone(), order[k].1))
        };
        if let Some((k, p, dir)) = row(&nav.right)
            && dir
        {
            if self.editor.open_dirs.contains(&p) {
                if let Some((q, _)) = order.get(k + 1) {
                    self.editor.cursor = Some(q.clone());
                }
            } else {
                self.editor.open_dirs.insert(p);
            }
        }
        match row(&nav.left) {
            Some((_, p, true)) if self.editor.open_dirs.contains(&p) => {
                self.editor.open_dirs.remove(&p);
            }
            Some((_, p, _)) => {
                let up = parent_dir(&p).to_string();
                if !up.is_empty() {
                    self.editor.cursor = Some(up);
                }
            }
            None => {}
        }
        match row(&nav.enter) {
            Some((_, p, true)) => *action = Some((15, p)),
            Some((_, p, false)) => *open = Some(p),
            None => {}
        }
        if let Some((_, p, _)) = row(&nav.rename) {
            self.editor.rename_pin = false;
            *action = Some((4, p));
        }
        match row(&nav.delete) {
            Some((_, p, true)) => *action = Some((11, p)),
            Some((_, p, false)) => *action = Some((6, p)),
            None => {}
        }
        let here = row(&self.editor.cursor);
        for e in nav.clipboard {
            match e {
                egui::Event::Copy | egui::Event::Cut => {
                    if let Some((_, p, false)) = &here {
                        let cut = matches!(e, egui::Event::Cut);
                        self.editor.clip = Some((p.clone(), cut));
                        // Also as text, so Ctrl+V brings a paste event back.
                        ui.ctx().copy_text(p.clone());
                        self.editor.status = msg!(
                            "{} {p}. Paste it into a folder with Ctrl+V.",
                            if cut { "Cut" } else { "Copied" }
                        );
                    }
                }
                egui::Event::Paste(_) => {
                    let dir = match &here {
                        Some((_, p, true)) => p.clone(),
                        Some((_, p, false)) => parent_dir(p).to_string(),
                        None => String::new(),
                    };
                    if let Some((file, cut)) = self.editor.clip.clone() {
                        if cut {
                            self.move_script(&file, &dir);
                            self.editor.clip = None;
                        } else {
                            self.copy_script_to(&file, &dir);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Copies a script into folder `dir` (a free name if it's taken).
    fn copy_script_to(&mut self, file: &str, dir: &str) {
        if Lang::of_file(file).is_none() {
            return;
        }
        let (stem, ext) = split_ext(base_name(file));
        let stem = if parent_dir(file) == dir {
            format!("{stem} copy")
        } else {
            stem.to_string()
        };
        let dest = self.free_name(dir, &stem, ext);
        let root = self.scripts_dir();
        match std::fs::copy(root.join(file), root.join(&dest)) {
            Ok(_) => {
                if !dir.is_empty() {
                    self.editor.open_dirs.insert(dir.to_string());
                }
                self.editor.cursor = Some(dest.clone());
                self.editor.status = msg!("Pasted {dest}.");
            }
            Err(e) => self.editor.status = msg!("Couldn't paste it: {e}"),
        }
    }

    /// `alone`: how far the files are folded, 1 all the way.
    fn editor_main(&mut self, ui: &mut Ui, t: &Theme, alone: f32) {
        let c = code_colors(t);
        let full = ui.max_rect();
        self.editor.live.area = None;
        // Tabs, with the run and more buttons at the end.
        let bar = Rect::from_min_size(full.min, vec2(full.width(), TAB_H));
        ui.painter().rect_filled(bar, CornerRadius::ZERO, c.side);
        // ⋯, what's for its kind, then Save, Redo and Undo.
        let tools = self.editor.doc().map_or(0, |d| match d.lang {
            Lang::Pine if d.readonly => 3,
            _ if d.readonly => 2,
            Lang::Image => 1,
            Lang::Csv if !self.table_tools_fit(full.height()) => 4,
            Lang::Pine => 6,
            Lang::Text | Lang::Markdown => 4,
            _ => 5,
        });
        let count = tools;
        let tools_w = 28.0 * tools as f32 + 12.0 + self.desks.corner;
        let tabs_rect = Rect::from_min_max(bar.min, pos2(bar.right() - tools_w, bar.bottom()));
        if alone > 0.0 {
            // A way back to the files.
            let tip = self.keys.tip(tr("Show files"), Action::Editor(Ed::Files));
            let (at, id) = (bar.min + vec2(18.0, 18.0), ui.id().with("show-files"));
            let mut place = ui.new_child(egui::UiBuilder::new().max_rect(bar));
            place.multiply_opacity(alone);
            if self.editor.sidebar {
                place.disable();
            }
            if fold_button(&place, t, id, at, Side::Left, false, &tip).clicked() {
                self.editor.sidebar = true;
            }
        }
        self.doc_tabs(ui, t, tabs_rect.with_min_x(tabs_rect.left() + 36.0 * alone));
        let mut tools = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    pos2(tabs_rect.right(), bar.top()),
                    bar.max - vec2(6.0 + self.desks.corner, 0.0),
                ))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        self.editor_tools(&mut tools, t, count);
        ui.painter()
            .hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, c.line));

        if self.editor.docs.is_empty() {
            let rest = Rect::from_min_max(pos2(full.left(), bar.bottom()), full.max);
            let mut e = ui.new_child(egui::UiBuilder::new().max_rect(rest.shrink(20.0)));
            crate::widgets::empty_state(&mut e, t, ph::CODE, tr("No file open"));
            return;
        }

        self.find_in_front(ui.ctx());
        // A table's tools; what's under them goes down as they open.
        let csv = self.editor.doc().is_some_and(|d| d.lang == Lang::Csv && !d.readonly);
        let mut top = bar.bottom();
        if csv && self.table_tools_fit(full.height()) {
            let on = self.table_bar_open();
            let open = motion::glide(ui.ctx(), Id::new("editor-table-bar"), on);
            if open > 0.0 {
                let tools = Rect::from_min_size(pos2(full.left(), top), vec2(full.width(), table_bar::BAR_H * open));
                self.table_bar(ui, t, tools, open);
                top = tools.bottom();
            }
        }

        // Its Find is a row of its own, under them (as text too: nothing
        // moves with the switch).
        if csv {
            let room = Rect::from_min_max(pos2(full.left(), top), full.max);
            top += self.find_row_room(ui, room);
        }

        // Breadcrumbs: folder › file › the definition the cursor is in.
        // (A table's file is on its tab.)
        let crumb_h = if csv { 0.0 } else { CRUMB_H };
        let crumbs = Rect::from_min_size(pos2(full.left(), top), vec2(full.width(), crumb_h));
        if crumb_h > 0.0 {
            self.breadcrumbs(ui, t, crumbs);
        }

        // Problems / Output under the code.
        // Open, it's as tall as dragged, leaving the code a few lines.
        let tallest = (full.bottom() - crumbs.bottom() - 90.0).max(PANEL_H);
        // (Notes and data have no problems and print nothing.)
        let runs = self.editor.doc().is_none_or(|d| d.lang.is_script());
        let panel_h = if !runs {
            0.0
        } else {
            let open = motion::glide(ui.ctx(), Id::new("editor-panel-fold"), self.editor.panel_open);
            motion::lerp(28.0, self.editor.panel_h.clamp(PANEL_H, tallest), open)
        };
        let panel = Rect::from_min_max(pos2(full.left(), full.bottom() - panel_h), full.max);
        let end = pos2(full.right(), panel.top().max(crumbs.bottom()));
        let code = Rect::from_min_max(pos2(full.left(), crumbs.bottom()), end);
        // (Find's keys are the view's, so a table's is always there.)
        if csv || code.height() > 30.0 {
            // (The agent writes a table as text: then it's a table again.)
            if self.table_doc().is_some() {
                self.table_view(ui, t, code);
            } else if self.editor.doc().is_some_and(|d| d.lang == Lang::Image) {
                self.preview_view(ui, t, code);
            } else if self.editor.doc().is_some_and(|d| d.lang == Lang::Markdown) {
                self.live_view(ui, t, code);
            } else {
                self.code_view(ui, t, code);
            }
        }
        if std::mem::take(&mut self.editor.refocus) {
            self.focus_code(ui.ctx());
        }
        if !runs {
            return;
        }
        self.problems(ui, t, panel);
        if self.editor.panel_open {
            let edge = Rect::from_min_max(
                pos2(panel.left(), panel.top() - 3.0),
                pos2(panel.right(), panel.top() + 3.0),
            );
            let d = crate::widgets::quiet_handle(ui, t, edge, "problems-resize", false);
            if d != 0.0 {
                self.editor.panel_h = (self.editor.panel_h - d).clamp(PANEL_H, tallest);
            }
        }
    }

    /// Whether a panel this tall has room for a table's tools and a few of
    /// its rows.
    fn table_tools_fit(&self, height: f32) -> bool {
        height >= TAB_H + table_bar::BAR_H + 90.0
    }

    fn breadcrumbs(&self, ui: &mut Ui, t: &Theme, r: Rect) {
        let c = code_colors(t);
        let Some(d) = self.editor.doc() else { return };
        let p = ui.painter();
        let font = theme::regular(12.0);
        let y = r.center().y;
        let mut x = r.left() + 16.0;
        let mut put = |p: &egui::Painter, text: &str, col: Color32, font: &FontId| {
            let g = p.text(pos2(x, y), Align2::LEFT_CENTER, text, font.clone(), col);
            x = g.right() + 6.0;
        };
        put(p, if d.readonly { "built-in" } else { "scripts" }, c.dim, &font);
        put(p, ph::CARET_RIGHT, c.dim, &theme::regular(10.0));
        // The folders it's in.
        if !d.readonly {
            for part in parent_dir(&d.key).split('/').filter(|x| !x.is_empty()) {
                put(p, ph::FOLDER_SIMPLE, c.dim, &theme::regular(12.0));
                put(p, part, c.dim, &font);
                put(p, ph::CARET_RIGHT, c.dim, &theme::regular(10.0));
            }
        }
        let (icon, col) = file_icon(d.lang);
        put(p, icon, col, &theme::regular(13.0));
        put(p, &d.title, c.text2, &font);
        let line = d.caret.0.saturating_sub(1);
        if let Some((_, name, _)) = outline(&d.text, d.lang).into_iter().rev().find(|(l, _, _)| *l <= line) {
            put(p, ph::CARET_RIGHT, c.dim, &theme::regular(10.0));
            put(p, ph::CUBE, c.keyword, &theme::regular(12.0));
            put(p, &name, c.text2, &font);
        }
    }

    fn doc_tabs(&mut self, ui: &mut Ui, t: &Theme, rect: Rect) {
        let c = code_colors(t);
        let font = theme::regular(12.5);
        let n = self.editor.docs.len();
        if n == 0 {
            return;
        }
        // Each tab: [pad][icon][gap][name][gap][close][pad]. When they don't
        // fit the row scrolls sideways (wheel or two fingers), and goes to
        // the open file's tab when that changes.
        let fixed = 12.0 + 16.0 + 7.0 + 10.0 + 20.0 + 6.0;
        let mut pick = None;
        let mut close = None;
        // A tab being dragged, and where it was let go: (from, to).
        let mut lifted: Option<usize> = None;
        let mut dropped = false;
        let mut reorder = None;
        let active = self.editor.active;
        let seen_id = Id::new("doc-tabs-seen");
        let now = (
            self.editor.docs.get(active).map(|d| d.key.clone()),
            n,
            rect.width() as i32,
        );
        let reveal = ui.data(|d| d.get_temp(seen_id)).as_ref() != Some(&now);
        ui.data_mut(|d| d.insert_temp(seen_id, now));
        let tabs: Vec<(String, f32)> = self
            .editor
            .docs
            .iter()
            .map(|d| {
                let p = ui.painter();
                let label = if d.readonly {
                    format!("{}  {}", d.title, ph::LOCK_SIMPLE)
                } else {
                    d.title.clone()
                };
                let name = crate::format::elide_to(p, &label, &font, 200.0);
                let w = fixed + p.layout_no_wrap(name.clone(), font.clone(), c.text).size().x;
                (name, w)
            })
            .collect();
        let total: f32 = tabs.iter().map(|(_, w)| w).sum();
        let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        bar.set_clip_rect(rect.intersect(ui.clip_rect()));
        bar.style_mut().always_scroll_the_only_direction = true;
        egui::ScrollArea::horizontal()
            .id_salt("doc-tabs")
            .auto_shrink([false; 2])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(&mut bar, |ui| {
                let (row, _) = ui.allocate_exact_size(vec2(total, rect.height()), Sense::hover());
                let mut x = row.left();
                let mut rects = Vec::with_capacity(n);
                for (i, (d, (name, w))) in self.editor.docs.iter().zip(tabs).enumerate() {
                    let r = Rect::from_min_size(pos2(x, row.top()), vec2(w, row.height()));
                    x += w;
                    rects.push(r);
                    if reveal && i == active {
                        // With a bit of its neighbours, so it's clear there are more.
                        ui.scroll_to_rect(r.expand2(vec2(28.0, 0.0)), None);
                    }
                    let resp = ui.interact(r, Id::new(("doc-tab", &d.key)), Sense::click_and_drag());
                    if resp.dragged() || resp.drag_stopped() {
                        lifted = Some(i);
                        dropped = resp.drag_stopped();
                        // Held at either end of the row, it scrolls.
                        let view = rect.shrink2(vec2(24.0, 0.0)).expand2(vec2(0.0, 10_000.0));
                        crate::widgets::drag_autoscroll(ui, resp.id, view);
                    }
                    let on = i == self.editor.active;
                    let inside = ui.rect_contains_pointer(r);
                    let hover = motion::hover_if(&resp, inside);
                    let mut p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                    if resp.dragged() {
                        p.multiply_opacity(0.4);
                    }
                    if on {
                        p.rect_filled(r, CornerRadius::ZERO, c.bg);
                        p.hline(r.x_range(), r.bottom() - 1.0, Stroke::new(2.0, t.accent));
                    } else if hover > 0.0 {
                        p.rect_filled(r, CornerRadius::ZERO, t.hover_wash().gamma_multiply(0.6 * hover));
                    }
                    p.vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, c.line));
                    let cy = r.center().y;
                    let (icon, col) = file_icon(d.lang);
                    p.text(
                        pos2(r.left() + 20.0, cy),
                        Align2::CENTER_CENTER,
                        icon,
                        theme::regular(14.0),
                        col,
                    );
                    // On the chart: a green dot at the icon's corner.
                    if self.runs_here(&d.key) {
                        let at = pos2(r.left() + 26.0, cy + 6.0);
                        p.circle_filled(at, 4.5, if on { c.bg } else { c.side });
                        p.circle_filled(at, 3.0, t.pos);
                    }
                    p.text(
                        pos2(r.left() + 12.0 + 16.0 + 7.0, cy),
                        Align2::LEFT_CENTER,
                        name,
                        font.clone(),
                        if on { c.text } else { c.text2 },
                    );
                    let xr = Rect::from_center_size(pos2(r.right() - 16.0, cy), vec2(20.0, 20.0));
                    let xresp = ui.interact(xr, Id::new(("doc-x", &d.key)), Sense::click());
                    if d.dirty() && !inside {
                        p.circle_filled(xr.center(), 3.5, t.warn);
                    } else if inside || on {
                        let over = motion::hover(&xresp);
                        p.rect_filled(xr, CornerRadius::same(4), motion::with_alpha(t.hover_wash(), over));
                        let shown = if on { 1.0 } else { hover };
                        p.text(
                            xr.center(),
                            Align2::CENTER_CENTER,
                            ph::X,
                            theme::regular(12.0),
                            motion::with_alpha(c.text2, shown),
                        );
                    }
                    if xresp
                        .tip(self.keys.tip(tr("Close"), Action::Editor(Ed::Close)))
                        .clicked()
                        || resp.middle_clicked()
                    {
                        close = Some(i);
                    } else if resp.tip(if d.readonly { &d.title } else { &d.key }).clicked() {
                        pick = Some(i);
                    }
                }
                // A tab on the move: a line marks where it would land, and
                // its name follows the pointer.
                if let Some(from) = lifted
                    && let Some(at) = ui.ctx().pointer_latest_pos()
                {
                    let to = crate::favbar::drop_slot(&rects, from, at, false);
                    if dropped {
                        reorder = Some((from, to));
                    } else {
                        if to != from {
                            let x = if to < from { rects[to].left() } else { rects[to].right() };
                            let x = x.clamp(rect.left() + 1.0, rect.right() - 1.0);
                            ui.painter()
                                .vline(x, row.y_range().shrink(3.0), Stroke::new(2.0, t.accent));
                        }
                        let d = &self.editor.docs[from];
                        let (icon, col) = file_icon(d.lang);
                        drag_chip(ui, t, at, icon, col, d.title.clone());
                    }
                }
            });
        if let Some(i) = pick {
            self.editor.active = i;
        }
        if let Some((from, to)) = reorder {
            self.editor.move_doc(from, to);
        }
        if let Some(i) = close {
            self.close_or_ask(i);
        }
    }

    fn editor_tools(&mut self, ui: &mut Ui, t: &Theme, tools: usize) {
        use crate::widgets as w;
        let Some(d) = self.editor.doc() else { return };
        ui.spacing_mut().item_spacing.x = 0.0;
        let (file, readonly) = (d.key.clone(), d.readonly);
        let on_chart = self.runs_here(&file);
        let more = w::tool_button(ui, t, ph::DOTS_THREE, "", false, 28.0);
        self.still_open(ui, &more, "editor");
        if self.still_menu.as_deref() == Some("run-on") {
            egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&more));
        }
        #[cfg(test)]
        {
            self.editor.more_at = more.rect;
        }
        egui::Popup::menu(&more).show(|ui| {
            ui.set_width(230.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            if readonly {
                if w::menu_item(ui, t, Some(ph::COPY), tr("Make a copy to edit"), "", false).clicked() {
                    self.copy_builtin();
                    ui.close();
                }
                return;
            }
            let lang = self.editor.doc().map(|d| d.lang);
            if lang.is_some_and(Lang::is_script) {
                self.run_on_menu(ui, t, &file);
            }
            if lang == Some(Lang::Markdown)
                && w::menu_item(ui, t, Some(ph::IMAGE), tr("Insert an image"), "", false).clicked()
            {
                self.editor.live.picker = Some(live::pick_pictures());
                ui.close();
            }
            if self.past_item(ui, t, &file) {
                self.open_past(&file);
            }
            if w::menu_item(ui, t, Some(ph::ARROW_SQUARE_OUT), tr("Open in your editor"), "", false)
                .tip(tr("The chart reloads when you save there"))
                .clicked()
            {
                crate::app::open_path(&self.scripts_dir().join(&file));
                ui.close();
            }
            if w::menu_item(ui, t, Some(ph::FOLDER_OPEN), tr("Open the files folder"), "", false).clicked() {
                crate::app::open_path(&self.scripts_dir());
                ui.close();
            }
        });
        if readonly {
            if w::tool_button(ui, t, ph::COPY, tr("Make a copy to edit"), false, 28.0).clicked() {
                self.copy_builtin();
            }
            self.debug_button(ui, t);
            return;
        }
        let lang = self.editor.doc().map(|d| d.lang).unwrap_or(Lang::Pine);
        if !lang.is_script() {
            // Notes and data never run; a table has its tools.
            if lang == Lang::Csv && tools > 4 {
                self.table_bar_caret(ui, t);
            }
            if lang != Lang::Image {
                self.save_buttons(ui, t);
            }
            return;
        }
        let tip = if on_chart {
            tr("Save and update the chart")
        } else {
            tr("Save and add to the chart")
        };
        // The run button, green like an IDE's.
        let (r, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
        let hov = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::MICRO);
        ui.painter()
            .rect_filled(r, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), hov));
        // A play triangle with soft, rounded corners.
        let c = r.center() + vec2(0.8, 0.0);
        let tri = [
            (pos2(c.x - 4.2, c.y - 5.6), 1.8),
            (pos2(c.x + 5.0, c.y), 1.8),
            (pos2(c.x - 4.2, c.y + 5.6), 1.8),
        ];
        ui.painter()
            .add(egui::Shape::closed_line(rounded(&tri), Stroke::new(1.5, t.pos)));
        let to = resp.hovered().then(|| self.run_target(&file)).flatten();
        let tip = match to {
            Some(crate::desk::ChartAt { name, place, .. }) => trf!("Save and run on {name} in {place}"),
            None => tip.to_string(),
        };
        if resp
            .tip(self.keys.tip(&tip, Action::Editor(Ed::Run)))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            self.run_script();
        }
        self.debug_button(ui, t);
        self.save_buttons(ui, t);
    }

    /// Save, Redo and Undo (from the right); each dims when there's nothing
    /// for it to do.
    fn save_buttons(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(d) = self.editor.doc() else { return };
        let free = self.typing_view(&d.key).is_none();
        let buttons = [
            (Ed::Save, ph::FLOPPY_DISK, tr("Save"), d.dirty()),
            (Ed::Redo, ph::ARROW_U_UP_RIGHT, tr("Redo"), d.history.can_redo()),
            (Ed::Undo, ph::ARROW_U_UP_LEFT, tr("Undo"), d.history.can_undo()),
        ];
        for (e, icon, tip, on) in buttons {
            let tip = self.keys.tip(tip, Action::Editor(e));
            let (_, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
            let on = on && free;
            let mut b = ui.new_child(egui::UiBuilder::new().max_rect(resp.rect));
            if !on {
                b.disable();
            }
            crate::widgets::tool_button_look(&b, t, resp.clone(), icon, &tip, false);
            if on && resp.clicked() {
                self.editor.refocus = self.table_doc().is_some();
                match e {
                    Ed::Save => {
                        self.save_script();
                    }
                    _ => self.undo_code(ui.ctx(), e == Ed::Redo),
                }
            }
        }
    }

    /// Debug (Pine): runs the script bar by bar and opens the Debug tab.
    fn debug_button(&mut self, ui: &mut Ui, t: &Theme) {
        if !self.editor.doc().is_some_and(|d| d.lang == Lang::Pine) {
            return;
        }
        let busy = self.editor.debug.running();
        if crate::widgets::tool_button(
            ui,
            t,
            ph::BUG,
            tr("Debug: step through the bars and see every variable"),
            busy,
            28.0,
        )
        .clicked()
        {
            self.debug_script();
        }
    }

    fn code_view(&mut self, ui: &mut Ui, t: &Theme, rect: Rect) {
        let a = self.editor.active;
        let Some(doc) = self.editor.docs.get(a) else { return };
        let c = code_colors(t);
        let key = doc.key.clone();
        let lang = doc.lang;
        // The agent typing into it (`claude/typing.rs`): it can't be edited
        // meanwhile.
        let typing = self.typing_view(&key);
        let readonly = doc.readonly || typing.is_some();
        // An empty script's watermark: what it was made as, or for a library
        // just added by "Add this library", where its code goes.
        let watermark = (doc.text.is_empty() && !readonly && lang.is_script())
            .then(|| match opentern_pine::libs::versioned_path(&key) {
                Some(path) => Some((ph::BOOKS, trf!("Paste the code of {path} here."))),
                None => doc.kind.map(|k| {
                    let (icon, text) = k.watermark();
                    (icon, text.to_string())
                }),
            })
            .flatten();
        let err_line = self.script_error(&key).and_then(|e| error_line(&e, &key));
        let id = Id::new(("code", &key));
        let font = FontId::monospace(CODE_SIZE);
        let row_h = ui.fonts_mut(|f| f.row_height(&font));
        let char_w = ui.fonts_mut(|f| f.glyph_width(&font, 'm'));
        let lines = doc.text.split('\n').count();
        let digits = lines.to_string().len().max(3) as f32;
        let gutter_w = digits * char_w + 34.0;
        let mini_w = if rect.width() > 520.0 { MINIMAP_W } else { 0.0 };
        let text_rect = Rect::from_min_max(rect.min, pos2(rect.right() - mini_w, rect.bottom()));

        // Completions take ↑ ↓ Enter Tab and Esc while they're open;
        // Ctrl+Space opens them. Esc closes the list only: egui lets go of
        // the focus on Esc before any widget runs, so the code takes it back.
        if self.editor.complete.as_ref().is_some_and(|(k, _)| *k == key)
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.editor.complete = None;
            ui.memory_mut(|m| m.request_focus(id));
        }
        // Esc lets a Ctrl+K chord go, and the code keeps the focus.
        if self.editor.chord.as_ref().is_some_and(|(f, _)| *f == key)
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.editor.chord = None;
            ui.memory_mut(|m| m.request_focus(id));
        }
        let focused = ui.memory(|m| m.has_focus(id));
        // A chord's second key before anything else can take it.
        if focused && !readonly {
            self.chord_keys(ui, id, &key);
        } else if self.editor.chord.is_some() {
            self.editor.chord = None;
        }
        self.find_keys(ui, id);
        let focused = ui.memory(|m| m.has_focus(id));
        if self.editor.complete.as_ref().is_some_and(|(k, _)| *k != key) || !focused || readonly {
            self.editor.complete = None;
        }
        if focused && !readonly {
            self.completion_keys(ui, id, &key, lang);
        }
        if focused {
            self.page_keys(ui, id, row_h);
        }
        // Editing keys, before the text field sees them.
        if focused && !readonly {
            let comment = [
                (Ed::Comment, Comment::Toggle),
                (Ed::AddComment, Comment::Add),
                (Ed::Uncomment, Comment::Remove),
            ];
            let comment = comment.into_iter().find(|(e, _)| self.keys.pressed(ui, *e));
            no_line_keys(ui);
            let (untab, tab, enter) = ui.input_mut(|i| {
                (
                    i.consume_key(Modifiers::SHIFT, Key::Tab),
                    i.consume_key(Modifiers::NONE, Key::Tab),
                    i.consume_key(Modifiers::NONE, Key::Enter),
                )
            });
            if let Some((_, how)) = comment {
                self.comment_lines(ui, id, how);
            } else if untab || tab || enter {
                self.edit_keys(ui, id, untab, tab, enter);
            }
        }
        self.find_refresh();
        let current_hit = self.find_current(ui.ctx(), id);
        let reveal = self.editor.docs[a].find.reveal.take();
        let rise = std::mem::take(&mut self.editor.rise);
        let gone_to = self.line_gone_to();
        // What the bar covers.
        let covered = self.find_covers();
        let doc = &mut self.editor.docs[a];
        if let Some(line) = doc.jump.take() {
            let ci: usize = doc.text.split('\n').take(line).map(|l| l.chars().count() + 1).sum();
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(ci))));
            state.store(ui.ctx(), id);
            ui.memory_mut(|m| m.request_focus(id));
            ui.data_mut(|d| d.insert_temp(id.with("scroll-to"), line));
        }
        let hits = &doc.find.hits;

        // Drawn under the code, like the empty states elsewhere, but grey.
        if let Some((icon, text)) = &watermark {
            let at = text_rect.center() - vec2(0.0, 30.0);
            let p = ui.painter();
            p.text(at, Align2::CENTER_BOTTOM, *icon, theme::regular(34.0), t.text3);
            p.text(
                at + vec2(0.0, 6.0),
                Align2::CENTER_TOP,
                text,
                theme::semibold(14.0),
                c.dim,
            );
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(text_rect));
        child.set_clip_rect(text_rect.intersect(ui.clip_rect()));
        let tt = *t;
        let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, _wrap: f32| {
            let mut job = highlight_cached(text.as_str(), lang, &tt, FontId::monospace(CODE_SIZE));
            job.wrap.max_width = f32::INFINITY;
            ui.ctx().fonts_mut(|f| f.layout_job(job))
        };
        let unit = indent_unit(lang).len();
        let mut caret = None;
        // For completions: the cursor, whether a letter was typed, and
        // where the cursor is on screen.
        let mut typed_at: Option<(usize, bool, bool)> = None;
        let mut caret_rect: Option<Rect> = None;
        let typed = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(_))));
        // Where the word being completed starts (the list lines up with it).
        let word_start = self.editor.complete.as_ref().map(|(_, p)| p.start);
        let mut scroll = egui::ScrollArea::both()
            .id_salt(("code-scroll", &key))
            .auto_shrink([false; 2]);
        if let Some(y) = self.editor.minimap_to.take() {
            scroll = scroll.vertical_scroll_offset(y);
        }
        let out = scroll.show(&mut child, |ui| {
            let view = ui.clip_rect();
            let bg = ui.painter().add(egui::Shape::Noop);
            ui.horizontal_top(|ui| {
                ui.add_space(gutter_w);
                let width = (view.width() - gutter_w - 8.0).max(100.0);
                let height = with_room(28.0 + doc.text.split('\n').count() as f32 * row_h, view.height());
                fn edit(text: &mut dyn egui::TextBuffer, id: Id, width: f32, height: f32) -> egui::TextEdit<'_> {
                    egui::TextEdit::multiline(text)
                        .id(id)
                        .frame(egui::Frame::NONE)
                        .code_editor()
                        .lock_focus(true)
                        .desired_width(width)
                        .desired_rows(1)
                        .min_size(vec2(0.0, height))
                        .margin(egui::Margin {
                            left: 4,
                            right: 4,
                            top: 28,
                            bottom: 0,
                        })
                }
                let out = if readonly {
                    let mut ro: &str = doc.text.as_str();
                    edit(&mut ro, id, width, height).layouter(&mut layouter).show(ui)
                } else {
                    edit(&mut doc.text, id, width, height).layouter(&mut layouter).show(ui)
                };
                // Selecting past the top or bottom (or the sides) scrolls.
                let code = Rect::from_min_max(pos2(view.left() + gutter_w, view.top()), view.max);
                crate::widgets::drag_autoscroll(ui, id, code);
                let g = &out.galley;
                let origin = out.galley_pos;
                // Focus as egui's memory has it (a response's also needs
                // the OS window focused).
                if let Some(cr) = out.cursor_range
                    && ui.memory(|m| m.has_focus(id))
                {
                    let ci = cr.primary.index.0;
                    typed_at = Some((ci, out.response.response.changed(), typed));
                    let at = word_start.filter(|s| *s <= ci).unwrap_or(ci);
                    caret_rect = Some(g.pos_from_cursor(CCursor::new(at)).translate(origin.to_vec2()));
                }
                let full_x = view.x_range();
                let mut under = Vec::new();
                let mut over = Vec::new();
                let cursor_line = out.cursor_range.map(|cr| {
                    let ci = cr.primary.index.0;
                    let before: String = doc.text.chars().take(ci).collect();
                    let line = before.matches('\n').count();
                    let col = before.rsplit('\n').next().map(|l| l.chars().count()).unwrap_or(0);
                    caret = Some((line + 1, col + 1));
                    line
                });
                let focused = out.response.response.has_focus();
                let text_lines: Vec<&str> = doc.text.split('\n').collect();
                let mut last_indent = 0usize;
                for (line, row) in g.rows.iter().enumerate() {
                    let y = origin.y + row.pos.y;
                    if y + row_h < view.top() || y > view.bottom() {
                        continue;
                    }
                    let band = Rect::from_x_y_ranges(full_x, y..=y + row_h);
                    let cur = cursor_line.or(gone_to) == Some(line);
                    if cur && (focused || gone_to.is_some()) {
                        under.push(egui::Shape::rect_filled(band, 0.0, c.current));
                    }
                    // What Find found, the one it's on stronger.
                    let first = hits.partition_point(|h| h.to.0 < line);
                    for (k, h) in hits.iter().enumerate().skip(first) {
                        if h.from.0 > line {
                            break;
                        }
                        let x = |col: usize| origin.x + row.pos.x + row.x_offset(col.into());
                        let x0 = if h.from.0 == line { x(h.from.1) } else { x(0) };
                        let x1 = if h.to.0 == line { x(h.to.1) } else { x(usize::MAX) };
                        let wash = t
                            .accent
                            .gamma_multiply(if current_hit == Some(k) { 0.45 } else { 0.18 });
                        under.push(egui::Shape::rect_filled(
                            Rect::from_x_y_ranges(x0..=x1, y..=y + row_h),
                            2.0,
                            wash,
                        ));
                    }
                    let is_err = err_line == Some(line + 1);
                    if is_err {
                        under.push(egui::Shape::rect_filled(band, 0.0, t.neg.gamma_multiply(0.10)));
                        // A squiggle under the line's text.
                        let x0 = origin.x;
                        let x1 = origin.x + row.rect().width().max(char_w * 4.0);
                        let yb = y + row_h - 1.5;
                        let mut pts = Vec::new();
                        let mut x = x0;
                        let mut up = true;
                        while x <= x1 {
                            pts.push(pos2(x, if up { yb - 1.5 } else { yb + 1.0 }));
                            x += 2.5;
                            up = !up;
                        }
                        over.push(egui::Shape::line(pts, Stroke::new(1.0, t.neg)));
                    }
                    // Indent guides, carried across blank lines.
                    let text = text_lines.get(line).copied().unwrap_or("");
                    let lead = text.chars().take_while(|c| *c == ' ').count()
                        + 4 * text.chars().take_while(|c| *c == '\t').count();
                    let indent = if text.trim().is_empty() { last_indent } else { lead };
                    last_indent = indent;
                    for k in 1..=(indent / unit.max(1)) {
                        let gx = origin.x + ((k - 1) * unit) as f32 * char_w + 0.5;
                        if gx > view.left() + gutter_w - 4.0 {
                            under.push(egui::Shape::vline(gx, y..=y + row_h, Stroke::new(1.0, c.guide)));
                        }
                    }
                    let col = if is_err {
                        t.neg
                    } else if cur {
                        c.text
                    } else {
                        c.dim
                    };
                    let num =
                        ui.painter()
                            .layout_no_wrap((line + 1).to_string(), FontId::monospace(CODE_SIZE - 0.5), col);
                    let at = pos2(
                        view.left() + gutter_w - 18.0 - num.size().x,
                        y + (row_h - num.size().y) / 2.0,
                    );
                    over.push(egui::Shape::galley(at, num, col));
                }
                // The gutter stays put while the code scrolls sideways.
                let gutter = Rect::from_min_size(view.min, vec2(gutter_w - 6.0, view.height()));
                over.insert(0, egui::Shape::rect_filled(gutter, 0.0, c.bg));
                let mut agent_caret = None;
                if let Some(v) = &typing {
                    let at = |ci: usize| g.pos_from_cursor(CCursor::new(ci)).translate(origin.to_vec2());
                    let wash = |under: &mut Vec<egui::Shape>, (a, b): (usize, usize), color: Color32| {
                        if b > a {
                            let (ra, rb) = (at(a), at(b));
                            let r = Rect::from_x_y_ranges(full_x, ra.top()..=rb.bottom());
                            under.push(egui::Shape::rect_filled(r, 0.0, color));
                        }
                    };
                    wash(&mut under, v.typed, t.accent.gamma_multiply(0.07));
                    if let Some(d) = v.doomed {
                        wash(&mut under, d, t.neg.gamma_multiply(0.22));
                    }
                    let r = at(v.caret);
                    over.push(egui::Shape::rect_filled(
                        Rect::from_min_size(r.min, vec2(2.0, r.height())),
                        1.0,
                        t.accent,
                    ));
                    // The pill goes past the line's end, off the code.
                    let eol = doc.text.chars().skip(v.caret).take_while(|c| *c != '\n').count();
                    agent_caret = Some((r, at(v.caret + eol).right()));
                }
                ui.painter().set(bg, egui::Shape::Vec(under));
                // After the code, so code scrolled sideways goes under the
                // gutter, not over its line numbers.
                ui.painter().add(egui::Shape::Vec(over));
                if let (Some((r, eol)), Some(v)) = (agent_caret, &typing) {
                    let p = ui.painter().with_clip_rect(view);
                    crate::chart::agent::pill_at(&p, t, pos2(eol + 14.0, r.center().y - 10.0), &v.agent, 1.0);
                    // Keep it in sight, clear of the gutter.
                    let near = Rect::from_min_max(
                        pos2(r.left() - gutter_w - 24.0, r.top() - row_h * 3.0),
                        pos2(r.right() + 40.0, r.bottom() + row_h * 3.0),
                    );
                    ui.scroll_to_rect(near, None);
                }
                if let Some(cr) = out.cursor_range.filter(|_| rise || out.response.response.changed()) {
                    let r = g.pos_from_cursor(cr.primary).translate(origin.to_vec2());
                    if let Some(to) = keep_clear(r, view, row_h, rise) {
                        let left = r.left() - gutter_w - 24.0;
                        ui.scroll_to_rect(Rect::from_min_max(pos2(left, to.top()), to.max), None);
                    }
                }
                if let Some((a, b)) = reveal {
                    let at = |ci: usize| g.pos_from_cursor(CCursor::new(ci)).translate(origin.to_vec2());
                    let spot = at(a).union(at(b));
                    let seen = Rect::from_min_max(pos2(view.left() + gutter_w, view.top() + covered), view.max);
                    if !seen.contains_rect(spot) {
                        // Near the middle when it's off the top or bottom.
                        let air = if seen.y_range().contains(spot.top()) && seen.y_range().contains(spot.bottom()) {
                            0.0
                        } else {
                            view.height() * 0.35
                        };
                        let near = Rect::from_min_max(
                            pos2(spot.left() - gutter_w - 24.0, spot.top() - air),
                            pos2(spot.right() + 40.0, spot.bottom() + air),
                        );
                        ui.scroll_to_rect(near, None);
                    }
                }
                if let Some(line) = ui.data_mut(|d| d.remove_temp::<usize>(id.with("scroll-to")))
                    && let Some(row) = g.rows.get(line)
                {
                    let y = origin.y + row.pos.y;
                    ui.scroll_to_rect(Rect::from_x_y_ranges(full_x, y..=y + row_h), Some(egui::Align::Center));
                }
            });
        });
        if let Some(cr) = caret {
            self.editor.docs[a].caret = cr;
        }
        if !readonly && let Some((ci, changed, typed)) = typed_at {
            let open = self.editor.complete.as_ref().map(|(_, p)| p.at);
            let text = &self.editor.docs[a].text;
            if changed && (typed || open.is_some()) {
                // Typing (or deleting while it's open) narrows it.
                self.editor.complete = crate::complete::suggest(text, ci, lang, false).map(|p| (key.clone(), p));
            } else if open.is_some_and(|at| at != ci) {
                // The cursor moved away.
                self.editor.complete = None;
            }
        }
        if let Some(r) = caret_rect
            && self.editor.complete.is_some()
        {
            self.completion_list(ui, t, id, r);
        }
        self.editor.scrolled = (out.state.offset.y, out.inner_rect.height());
        if mini_w > 0.0 {
            let mini = Rect::from_min_max(pos2(rect.right() - mini_w, rect.top()), rect.max);
            let offset = out.state.offset.y;
            let view_h = out.inner_rect.height();
            self.minimap(ui, t, mini, row_h, offset, view_h);
        }
        // The code may have changed since they were found.
        if self.find_refresh() {
            ui.ctx().request_repaint();
        }
        self.find_bar(ui, t, text_rect, id);
    }

    /// The minimap: every line as thin coloured bars, the visible part
    /// shaded; click or drag to scroll there.
    fn minimap(&mut self, ui: &mut Ui, t: &Theme, r: Rect, row_h: f32, offset: f32, view_h: f32) {
        let c = code_colors(t);
        let Some(d) = self.editor.doc() else { return };
        let job = highlight_cached(&d.text, d.lang, t, FontId::monospace(CODE_SIZE));
        let n = d.text.split('\n').count().max(1);
        let lh = (r.height() / n as f32).min(2.6);
        let cw = 1.1;
        let p = ui.painter().with_clip_rect(r);
        p.vline(
            r.left() + 0.5,
            r.y_range(),
            Stroke::new(1.0, c.line.gamma_multiply(0.6)),
        );
        let mut shapes = Vec::new();
        let (mut line, mut col) = (0usize, 0usize);
        for s in &job.sections {
            let piece = &job.text[s.byte_range.start.0..s.byte_range.end.0];
            let colr = s.format.color.gamma_multiply(0.75);
            let mut run: Option<usize> = None;
            for ch in piece.chars().chain(std::iter::once('\0')) {
                let end_run = ch == '\n' || ch == '\0' || ch.is_whitespace();
                if let (true, Some(st)) = (end_run, run) {
                    let y = r.top() + 4.0 + line as f32 * lh;
                    let x0 = r.left() + 8.0 + st as f32 * cw;
                    let x1 = (r.left() + 8.0 + col as f32 * cw).min(r.right() - 4.0);
                    if x1 > x0 {
                        shapes.push(egui::Shape::rect_filled(
                            Rect::from_min_max(pos2(x0, y), pos2(x1, y + (lh * 0.7).max(1.0))),
                            0.0,
                            colr,
                        ));
                    }
                    run = None;
                }
                match ch {
                    '\0' => {}
                    '\n' => {
                        line += 1;
                        col = 0;
                    }
                    c if c.is_whitespace() => col += 1,
                    _ => {
                        run.get_or_insert(col);
                        col += 1;
                    }
                }
            }
        }
        p.extend(shapes);
        self.find_marks(ui, t, r, lh);
        // The visible part.
        let first = offset / row_h.max(1.0);
        let shown = view_h / row_h.max(1.0);
        let slider = Rect::from_min_max(
            pos2(r.left() + 1.0, r.top() + 4.0 + first * lh),
            pos2(r.right(), r.top() + 4.0 + (first + shown) * lh),
        );
        let resp = ui.interact(r, Id::new("minimap"), Sense::click_and_drag());
        let hov = motion::hover_if(&resp, resp.hovered() || resp.dragged());
        p.rect_filled(slider, CornerRadius::ZERO, t.text.gamma_multiply(0.05 + 0.05 * hov));
        if (resp.clicked() || resp.dragged())
            && let Some(pt) = resp.interact_pointer_pos()
        {
            let line = ((pt.y - r.top() - 4.0) / lh).max(0.0);
            self.editor.minimap_to = Some(((line - shown / 2.0) * row_h).max(0.0));
        }
    }

    /// Problems and Output, under the code (VS Code's bottom panel).
    fn problems(&mut self, ui: &mut Ui, t: &Theme, r: Rect) {
        let c = code_colors(t);
        let Some(d) = self.editor.doc() else { return };
        let (key, readonly, title) = (d.key.clone(), d.readonly, d.title.clone());
        let run = self.scripts.iter().find(|x| x.file == key);
        let on_chart = self.runs_here(&key);
        let errors: Vec<String> = self
            .script_error(&key)
            .map(|e| vec![e.trim().to_string()])
            .unwrap_or_default();
        let log = run.map(|x| x.log.trim().to_string()).unwrap_or_default();
        // A new error opens Problems (once; folding it again sticks).
        let first_err = errors.first().cloned();
        if first_err != self.editor.seen_error {
            if first_err.is_some() {
                self.editor.panel_open = true;
                self.editor.panel_tab = 0;
            }
            self.editor.seen_error = first_err;
        }
        ui.painter().hline(r.x_range(), r.top() + 0.5, Stroke::new(1.0, c.line));
        // Header: the two tabs and a caret to fold.
        let head = Rect::from_min_size(r.min, vec2(r.width(), 28.0));
        let mut x = head.left() + 14.0;
        // Debug is for Pine.
        let pine = self.editor.doc().is_some_and(|d| d.lang == Lang::Pine);
        if !pine && self.editor.panel_tab == 2 {
            self.editor.panel_tab = 0;
        }
        let mut tabs = vec![(0u8, tr("PROBLEMS"), errors.len()), (1u8, tr("OUTPUT"), 0)];
        if pine {
            tabs.push((2u8, tr("DEBUG"), 0));
        }
        for (k, label, count) in tabs {
            let on = self.editor.panel_tab == k && self.editor.panel_open;
            let g = ui
                .painter()
                .layout_no_wrap(label.to_string(), theme::medium(11.0), c.text);
            let w = g.size().x + if count > 0 { 26.0 } else { 0.0 };
            let tr = Rect::from_min_size(pos2(x, head.top()), vec2(w + 8.0, head.height()));
            let resp = ui.interact(tr, Id::new(("panel-tab", k)), Sense::click());
            let hover = motion::hover(&resp);
            let col = if on {
                c.text
            } else {
                motion::lerp_color(c.dim, c.text, hover)
            };
            ui.painter()
                .galley_with_override_text_color(pos2(x + 4.0, head.center().y - g.size().y / 2.0), g, col);
            if count > 0 {
                let b = Rect::from_center_size(pos2(x + w - 6.0, head.center().y), vec2(18.0, 16.0));
                ui.painter()
                    .rect_filled(b, CornerRadius::same(8), t.neg.gamma_multiply(0.85));
                ui.painter().text(
                    b.center(),
                    Align2::CENTER_CENTER,
                    count.to_string(),
                    theme::semibold(10.5),
                    Color32::WHITE,
                );
            }
            if on {
                ui.painter().hline(
                    tr.shrink2(vec2(4.0, 0.0)).x_range(),
                    head.bottom() - 1.0,
                    Stroke::new(1.5, t.accent),
                );
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                if self.editor.panel_open && self.editor.panel_tab == k {
                    self.editor.panel_open = false;
                } else {
                    self.editor.panel_open = true;
                    self.editor.panel_tab = k;
                }
            }
            x = tr.right() + 14.0;
        }
        let fold = Rect::from_center_size(pos2(head.right() - 18.0, head.center().y), vec2(24.0, 24.0));
        let mut b = ui.new_child(egui::UiBuilder::new().max_rect(fold));
        let glyph = if self.editor.panel_open {
            ph::CARET_DOWN
        } else {
            ph::CARET_UP
        };
        if crate::widgets::tool_button(&mut b, t, glyph, "", false, 24.0).clicked() {
            self.editor.panel_open = !self.editor.panel_open;
        }
        // (Folding away, what's in it goes with it.)
        if r.height() <= head.height() + 1.0 {
            return;
        }
        let body = Rect::from_min_max(pos2(r.left(), head.bottom()), r.max);
        if self.editor.panel_tab == 2 {
            let inner = body.shrink2(vec2(14.0, 4.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
            child.set_clip_rect(body.intersect(ui.clip_rect()));
            self.debug_panel(&mut child, t, inner);
            return;
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body.shrink2(vec2(14.0, 4.0))));
        child.set_clip_rect(body.intersect(ui.clip_rect()));
        let mut jump = None;
        let mut add_lib = None;
        egui::ScrollArea::both()
            .id_salt(("panel", self.editor.panel_tab))
            .auto_shrink([false; 2])
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let mono = FontId::monospace(CODE_SIZE - 1.0);
                if self.editor.panel_tab == 0 {
                    if readonly {
                        ui.label(
                            egui::RichText::new(tr("Built-in source, read-only. Make a copy to change and run it."))
                                .font(theme::regular(12.5))
                                .color(c.dim),
                        );
                    } else if errors.is_empty() {
                        let msg = if on_chart {
                            tr("No problems. Running on the chart.")
                        } else {
                            tr("No problems found.")
                        };
                        ui.label(egui::RichText::new(msg).font(theme::regular(12.5)).color(c.dim));
                    }
                    for e in &errors {
                        let line = error_line(e, &key);
                        let first = e.lines().find(|l| !l.trim().is_empty()).unwrap_or(e);
                        // The message wraps, so a long one is read whole; its
                        // copy button keeps the right edge.
                        let w = ui.available_width();
                        let mut job = egui::text::LayoutJob::default();
                        job.wrap.max_width = (w - 24.0 - 34.0).max(80.0);
                        job.append(first, 0.0, egui::TextFormat::simple(mono.clone(), c.text));
                        let at = format!("{}  {}", title, line.map(|l| trf!("[Ln {l}]")).unwrap_or_default());
                        job.append(&at, 10.0, egui::TextFormat::simple(theme::regular(11.5), c.dim));
                        let g = ui.painter().layout_job(job);
                        let row = vec2(w, (g.size().y + 6.0).max(24.0));
                        let (rr, resp) = ui.allocate_exact_size(row, Sense::click());
                        let hover = motion::hover_if(&resp, ui.rect_contains_pointer(rr));
                        ui.painter()
                            .rect_filled(rr, CornerRadius::same(4), motion::with_alpha(t.hover_wash(), hover));
                        let p = ui.painter();
                        p.text(
                            pos2(rr.left() + 10.0, rr.top() + 12.0),
                            Align2::CENTER_CENTER,
                            ph::X_CIRCLE,
                            theme::regular(13.0),
                            t.neg,
                        );
                        p.galley(pos2(rr.left() + 24.0, rr.center().y - g.size().y / 2.0), g, c.text);
                        let copy = Rect::from_center_size(pos2(rr.right() - 14.0, rr.top() + 12.0), vec2(22.0, 22.0));
                        let id = Id::new(("copy-problem", &key));
                        crate::widgets::copy_button_tip(ui, t, e, copy, id, 14.0, Some(tr("Copy")));
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            jump = line;
                        }
                        // The rest of a long error (a Python traceback).
                        let more: Vec<&str> = e.lines().skip_while(|l| *l != first).skip(1).collect();
                        if !more.is_empty() {
                            ui.add(
                                egui::Label::new(egui::RichText::new(more.join("\n")).font(mono.clone()).color(c.dim))
                                    .extend(),
                            );
                        }
                        // A library the script imports that isn't here.
                        if let Some(path) = opentern_pine::libs::missing_library(e) {
                            ui.horizontal(|ui| {
                                ui.add_space(24.0);
                                let b = crate::widgets::button(
                                    ui,
                                    crate::widgets::Kind::Secondary,
                                    true,
                                    Some(ph::FILE_PLUS),
                                    tr("Add this library"),
                                );
                                if b.clicked() {
                                    add_lib = Some(path);
                                }
                            });
                        }
                    }
                } else if !log.is_empty() {
                    ui.add(egui::Label::new(egui::RichText::new(&log).font(mono).color(c.text)).extend());
                }
            });
        if let (Some(n), Some(d)) = (jump, self.editor.docs.get_mut(self.editor.active)) {
            d.jump = Some(n.saturating_sub(1));
        }
        if let Some(path) = add_lib {
            self.add_library(&path);
        }
    }

    /// "Add this library": an empty file where `import path` finds it
    /// (`libraries/<Author>/<Name>-<version>.pine`), open for its code to
    /// be pasted in (an existing one just opens).
    pub(crate) fn add_library(&mut self, path: &str) {
        let Some(file) = opentern_pine::libs::versioned_file(path) else {
            return;
        };
        let full = self.scripts_dir().join(&file);
        if !full.exists() {
            if let Some(dir) = full.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = std::fs::write(&full, "") {
                self.editor.status = msg!("Couldn't save: {e}");
                return;
            }
        }
        let mut dir = String::new();
        for part in parent_dir(&file).split('/') {
            dir = join_path(&dir, part);
            self.editor.open_dirs.insert(dir.clone());
        }
        self.open_in_editor(&file);
    }

    fn status_bar(&mut self, ui: &mut Ui, t: &Theme, r: Rect) {
        let c = code_colors(t);
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::ZERO, c.side);
        p.hline(r.x_range(), r.top() + 0.5, Stroke::new(1.0, c.line));
        let y = r.center().y;
        let font = theme::regular(11.5);
        let mut x = r.left() + 12.0;
        let mut put = |text: &str, col: Color32| {
            let g = p.text(pos2(x, y), Align2::LEFT_CENTER, text, font.clone(), col);
            x = g.right() + 14.0;
        };
        let key = self.editor.doc().map(|d| d.key.clone()).unwrap_or_default();
        let errs = self.script_error(&key).is_some() as usize;
        // Notes and data have no errors and never go on the chart.
        let script = self.editor.doc().is_none_or(|d| d.lang.is_script());
        if script {
            put(
                &format!("{}  {errs}", ph::X_CIRCLE),
                if errs > 0 { t.neg } else { c.dim },
            );
        }
        if script && self.editor.doc().is_some_and(|d| !d.readonly) {
            match self.runs_here(&key) {
                true => put(&trf!("{}  On the chart", ph::CHART_LINE_UP), t.pos),
                false => put(&trf!("{}  Not on the chart", ph::CHART_LINE_UP), c.dim),
            }
        }
        let now = ui.input(|i| i.time);
        let both = CHORDS
            .iter()
            .all(|(e, _)| self.keys.editor(*e).is_some_and(|c| c.then.is_some()));
        if both && self.editor.chord.as_ref().is_some_and(|(_, at)| now - at < CHORD_WAIT) {
            let ctrl = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
            put(&trf!("{ctrl} K: {ctrl} C comments, {ctrl} U uncomments"), c.text2);
        } else if !self.editor.status.is_empty() {
            put(&trm(&self.editor.status), c.text2);
        }
        let Some(d) = self.editor.doc().filter(|d| d.lang != Lang::Image) else {
            return;
        };
        if self.table_doc().is_some() {
            let (font, room) = (font.clone(), (x, r.right() - 12.0));
            return self.table_status(ui, t, r, font, room);
        }
        let (line, col) = d.caret;
        let right = trf!(
            "Ln {line}, Col {col}      Spaces: {}      {encoding}      {}",
            indent_unit(d.lang).len(),
            lang_name(d.lang),
            encoding = d.encoding.name()
        );
        // Short of room, only where the caret is; then nothing.
        let room = r.right() - 12.0 - x;
        let caret = right.split("      ").next().unwrap_or("").to_string();
        let wide = |s: &str| p.layout_no_wrap(s.to_string(), font.clone(), c.dim).size().x;
        let caret_w = wide(&caret);
        if let Some(text) = [right.clone(), caret.clone()].into_iter().find(|s| wide(s) <= room) {
            let left = r.right() - 12.0 - wide(&text);
            // The caret's part is a button, the rest only text.
            let rest = text[caret.len()..].trim_start().to_string();
            p.text(pos2(r.right() - 12.0, y), Align2::RIGHT_CENTER, rest, font, c.dim);
            let at = Rect::from_min_max(pos2(left, r.top() + 1.0), pos2(left + caret_w, r.bottom()));
            self.caret_button(ui, t, &caret, at);
        }
    }

    /// The status bar's right end for a table: where the selection is, the
    /// rows shown of all, what the selected numbers add up to, the file's
    /// encoding. Short of room, fewer of them, the place last.
    fn table_status(&mut self, ui: &mut Ui, t: &Theme, r: Rect, font: FontId, (from, to): (f32, f32)) {
        let c = code_colors(t);
        let a = self.editor.active;
        let ctx = ui.ctx().clone();
        let d = &mut self.editor.docs[a];
        let sums = d.table_stats(&ctx).map(|s| {
            let (sum, average, count) = (
                s.sum_text(),
                s.average_text(),
                crate::format::grouped(s.count as f64, 0),
            );
            [
                trf!("Sum {n}", n = sum),
                trf!("Average {n}", n = average),
                trf!("Count {n}", n = count),
            ]
        });
        let place = d.table_place();
        let shown = d.rows_shown().map(|(n, of)| {
            let g = |n: usize| crate::format::grouped(n as f64, 0);
            trf!("{n} of {total} rows", n = g(n), total = g(of))
        });
        let kind = [d.encoding.name().to_string(), lang_name(d.lang).to_string()];
        // The first of these that fits.
        let shown: Vec<String> = shown.into_iter().collect();
        let sums: Vec<String> = sums.into_iter().flatten().collect();
        let first = sums.first().cloned().into_iter().collect::<Vec<_>>();
        let tries = [
            [&shown[..], &sums, &kind].concat(),
            [&shown[..], &sums].concat(),
            [&shown[..], &first].concat(),
            shown.clone(),
            Vec::new(),
        ];
        let p = ui.painter().clone();
        let wide = |s: &str| p.layout_no_wrap(s.to_string(), font.clone(), c.dim).size().x;
        const GAP: f32 = 18.0;
        let place_w = wide(&place);
        let total = |parts: &[String]| place_w + parts.iter().map(|s| GAP + wide(s)).sum::<f32>();
        let Some(parts) = tries.iter().find(|x| total(x) <= to - from) else {
            return;
        };
        let mut x = to;
        for s in parts.iter().rev() {
            let g = p.text(pos2(x, r.center().y), Align2::RIGHT_CENTER, s, font.clone(), c.dim);
            x = g.left() - GAP;
        }
        let at = Rect::from_min_max(pos2(x - place_w, r.top() + 1.0), pos2(x, r.bottom()));
        self.caret_button(ui, t, &place, at);
    }

    /// Tab / Shift+Tab indent, Enter keeps (and opens) indentation, Ctrl+/
    /// comments lines.
    /// Ctrl+Space opens completions; while they're open ↑ ↓ pick, Enter
    /// or Tab take one (Esc is handled before the focus check).
    fn completion_keys(&mut self, ui: &Ui, id: Id, key: &str, lang: Lang) {
        let cursor = || {
            egui::TextEdit::load_state(ui.ctx(), id)
                .and_then(|s| s.cursor.char_range())
                .map(|r| r.primary.index.0)
        };
        if self.keys.pressed(ui, Ed::Suggest)
            && let Some(ci) = cursor()
            && let Some(doc) = self.editor.docs.get(self.editor.active)
        {
            self.editor.complete = crate::complete::suggest(&doc.text, ci, lang, true).map(|p| (key.to_string(), p));
        }
        let Some((_, p)) = &mut self.editor.complete else {
            return;
        };
        let n = p.items.len();
        let (up, down, take) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::NONE, Key::Tab),
            )
        });
        if up {
            p.sel = (p.sel + n - 1) % n;
        }
        if down {
            p.sel = (p.sel + 1) % n;
        }
        if take {
            let k = p.sel;
            self.take_completion(ui.ctx(), id, k);
        }
    }

    /// Puts completion `k` in place of the word being typed: a function
    /// with its bracket (the cursor inside, or after `()` when it takes
    /// nothing).
    fn take_completion(&mut self, ctx: &egui::Context, id: Id, k: usize) {
        let Some((_, p)) = self.editor.complete.take() else {
            return;
        };
        let Some(item) = p.items.get(k) else { return };
        let Some(doc) = self.editor.docs.get_mut(self.editor.active) else {
            return;
        };
        let n = doc.text.chars().count();
        let (start, end) = (p.start.min(n), p.at.min(n));
        let next = doc.text.chars().nth(end);
        let mut ins = item.label.clone();
        let mut back = 0;
        if item.kind == crate::complete::Kind::Function && next != Some('(') {
            ins.push_str("()");
            back = usize::from(item.detail != "()");
        }
        let (bs, be) = (byte_at(&doc.text, start), byte_at(&doc.text, end));
        doc.text.replace_range(bs..be, &ins);
        let c = start + ins.chars().count() - back;
        let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(c))));
        state.store(ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
    }

    /// The completions under the cursor: the name (what's typed in the
    /// text colour, the rest quieter), a function's parameters after it.
    fn completion_list(&mut self, ui: &Ui, t: &Theme, id: Id, caret: Rect) {
        const ROWS: usize = 8;
        let Some((_, p)) = &self.editor.complete else { return };
        let typed = p.at.saturating_sub(p.start);
        let font = FontId::monospace(CODE_SIZE - 0.5);
        let row_h = 24.0;
        let n = p.items.len();
        let first = p.sel.saturating_sub(ROWS - 1).min(n.saturating_sub(ROWS));
        let shown: Vec<(usize, &crate::complete::Item)> = p.items.iter().enumerate().skip(first).take(ROWS).collect();
        let c = code_colors(t);
        let mut picked = None;
        // As wide as its longest row (the icon, the name, the parameters).
        let char_w = ui.fonts_mut(|f| f.glyph_width(&font, 'm'));
        let longest = shown
            .iter()
            .map(|(_, it)| it.label.chars().count() + it.detail.chars().count())
            .max()
            .unwrap_or(8);
        let w = (longest as f32 * char_w + 44.0).clamp(200.0, 460.0);
        // The names line up with the word being typed.
        egui::Area::new(id.with("complete"))
            .order(egui::Order::Foreground)
            .fixed_pos(caret.left_bottom() + vec2(-30.0, 4.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).inner_margin(4.0).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (k, it) in shown {
                        let (r, resp) = ui.allocate_exact_size(vec2(w, row_h), Sense::click());
                        let pnt = ui.painter();
                        if k == p.sel {
                            pnt.rect_filled(r, CornerRadius::same(5), t.accent_soft());
                        } else if resp.hovered() {
                            pnt.rect_filled(r, CornerRadius::same(5), t.hover_wash());
                        }
                        let glyph = match it.kind {
                            crate::complete::Kind::Function => ph::FUNCTION,
                            crate::complete::Kind::Keyword => ph::TEXT_AA,
                            crate::complete::Kind::Name => ph::TAG_SIMPLE,
                            crate::complete::Kind::Value => ph::CUBE,
                        };
                        pnt.text(
                            r.left_center() + vec2(12.0, 0.0),
                            Align2::CENTER_CENTER,
                            glyph,
                            theme::regular(12.0),
                            t.text3,
                        );
                        // What's typed in full colour, the rest quieter.
                        let mut job = egui::text::LayoutJob::default();
                        let split = it.label.char_indices().nth(typed).map_or(it.label.len(), |(b, _)| b);
                        let fmt = |col: Color32| egui::TextFormat {
                            font_id: font.clone(),
                            color: col,
                            ..Default::default()
                        };
                        job.append(&it.label[..split], 0.0, fmt(t.text));
                        job.append(&it.label[split..], 0.0, fmt(t.text2));
                        if !it.detail.is_empty() {
                            job.append(&it.detail, 0.0, fmt(c.dim));
                        }
                        let room = r.width() - 34.0;
                        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
                        let gal = ui.fonts_mut(|f| f.layout_job(job));
                        let y = r.center().y - gal.size().y / 2.0;
                        ui.painter().galley(pos2(r.left() + 26.0, y), gal, t.text);
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            picked = Some(k);
                        }
                    }
                });
            });
        if let Some(k) = picked {
            self.take_completion(ui.ctx(), id, k);
        }
    }

    fn edit_keys(&mut self, ui: &Ui, id: Id, untab: bool, tab: bool, enter: bool) {
        let a = self.editor.active;
        let doc = &mut self.editor.docs[a];
        let lang = doc.lang;
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let n = doc.text.chars().count();
        let (s, e) = state
            .cursor
            .char_range()
            .map(|r| {
                let (x, y) = (r.primary.index.0.min(n), r.secondary.index.0.min(n));
                (x.min(y), x.max(y))
            })
            .unwrap_or((n, n));
        let unit = indent_unit(lang);
        let multi = doc.text.chars().skip(s).take(e - s).any(|c| c == '\n');
        self.editor.rise |= enter;
        let new = if enter {
            let chars: Vec<char> = doc.text.chars().collect();
            let ls = line_start(&chars, s);
            let line: String = chars[ls..s].iter().collect();
            let ins = format!("\n{}", next_indent(&line, lang));
            let (bs, be) = (byte_at(&doc.text, s), byte_at(&doc.text, e));
            doc.text.replace_range(bs..be, &ins);
            let c = s + ins.chars().count();
            (c, c)
        } else if tab && !multi {
            let (bs, be) = (byte_at(&doc.text, s), byte_at(&doc.text, e));
            doc.text.replace_range(bs..be, unit);
            let c = s + unit.len();
            (c, c)
        } else if tab || untab {
            edit_lines(&mut doc.text, s, e, |ls| {
                ls.iter()
                    .map(|l| {
                        if tab {
                            if l.is_empty() {
                                l.to_string()
                            } else {
                                format!("{unit}{l}")
                            }
                        } else if let Some(r) = l.strip_prefix(unit) {
                            r.to_string()
                        } else if let Some(r) = l.strip_prefix('\t') {
                            r.to_string()
                        } else {
                            l.trim_start_matches(' ').to_string()
                        }
                    })
                    .collect()
            })
        } else {
            return;
        };
        let range = if new.0 == new.1 {
            CCursorRange::one(CCursor::new(new.0))
        } else {
            CCursorRange::two(CCursor::new(new.0), CCursor::new(new.1))
        };
        state.cursor.set_char_range(Some(range));
        state.store(ui.ctx(), id);
    }

    /// Page Up and Page Down move the cursor and the view by a page, less a
    /// line; with Shift they select. The text field has neither.
    fn page_keys(&mut self, ui: &Ui, id: Id, row_h: f32) {
        let pressed = ui.input_mut(|i| {
            [(Key::PageUp, true), (Key::PageDown, false)]
                .into_iter()
                .find_map(|(key, up)| {
                    let select = i.consume_key(Modifiers::SHIFT, key);
                    (select || i.consume_key(Modifiers::NONE, key)).then_some((up, select))
                })
        });
        let (Some((up, select)), Some(doc)) = (pressed, self.editor.doc()) else {
            return;
        };
        let (offset, height) = self.editor.scrolled;
        let page = ((height / row_h) as usize).saturating_sub(1).max(1);
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let range = state
            .cursor
            .char_range()
            .unwrap_or_else(|| CCursorRange::one(CCursor::new(0)));
        let at = range.primary.index.0;
        let lines: Vec<usize> = doc.text.split('\n').map(|l| l.chars().count()).collect();
        let (mut line, mut col) = (0, at);
        while line + 1 < lines.len() && col > lines[line] {
            col -= lines[line] + 1;
            line += 1;
        }
        let col = self.editor.paged.filter(|p| p.0 == at).map_or(col, |p| p.1);
        let to = if up {
            line.saturating_sub(page)
        } else {
            (line + page).min(lines.len() - 1)
        };
        let ci = lines[..to].iter().map(|n| n + 1).sum::<usize>() + col.min(lines[to]);
        state.cursor.set_char_range(Some(if select {
            CCursorRange {
                primary: CCursor::new(ci),
                ..range
            }
        } else {
            CCursorRange::one(CCursor::new(ci))
        }));
        state.store(ui.ctx(), id);
        self.editor.paged = Some((ci, col));
        // Not on into the room past the end.
        let by = page.min(to.abs_diff(line)) as f32 * row_h;
        self.editor.minimap_to = Some((if up { offset - by } else { offset + by }).max(0.0));
        // In case it was scrolled out of sight.
        if let Some(d) = self.editor.docs.get_mut(self.editor.active) {
            d.find.reveal = Some((ci, ci));
        }
    }

    /// Comments or uncomments the lines selected. They stay selected; a
    /// cursor alone stays where it was in its line.
    /// Ctrl+K starts a chord and the next key finishes it: Ctrl+C comments
    /// the lines, Ctrl+U uncomments them (`CHORDS`). Esc lets it go, as
    /// does another key with Ctrl (not a chord: it does nothing), or one
    /// without (it types). The text field's own Ctrl+K (delete to the
    /// line's end) never runs, and Ctrl+C here doesn't copy.
    fn chord_keys(&mut self, ui: &Ui, id: Id, file: &str) {
        let now = ui.input(|i| i.time);
        // A Ctrl+K left waiting must never take a later Ctrl+C from copying:
        // it lasts a few seconds, and a click ends it.
        let clicked = ui.input(|i| i.pointer.any_pressed());
        let waiting = self
            .editor
            .chord
            .as_ref()
            .is_some_and(|(f, at)| f == file && now - at < CHORD_WAIT && !clicked);
        if !waiting {
            self.editor.chord = None;
        }
        // Ctrl+K (again: still waiting). Its second key can come in the same
        // frame (typed fast).
        if CHORDS.iter().any(|(e, _)| self.keys.pressed_first(ui, *e)) {
            self.editor.chord = Some((file.to_string(), now));
            self.editor.status.clear();
        }
        if self.editor.chord.is_none() {
            return;
        }
        // The status bar's hint goes when the wait does.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(CHORD_WAIT + 0.05));
        // The next key pressed. Ctrl+C, X and V come as copy, cut and paste.
        let next = ui.input(|i| {
            i.events.iter().enumerate().find_map(|(at, e)| match e {
                egui::Event::Copy => Some((at, Key::C, true)),
                egui::Event::Cut => Some((at, Key::X, true)),
                egui::Event::Paste(_) => Some((at, Key::V, true)),
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => Some((at, *key, modifiers.command && !modifiers.alt)),
                _ => None,
            })
        });
        let Some((at, key, command)) = next else { return };
        self.editor.chord = None;
        if !command && key != Key::Escape {
            return;
        }
        // Taken: with its text, if it typed any.
        ui.input_mut(|i| {
            i.events.remove(at);
            if matches!(i.events.get(at), Some(egui::Event::Text(_))) {
                i.events.remove(at);
            }
        });
        if key == Key::Escape {
            return;
        }
        let second = |e: Ed| self.keys.editor(e).and_then(|c| c.then);
        match CHORDS.iter().find(|(e, _)| second(*e) == Some(key)) {
            Some(&(_, how)) => self.comment_lines(ui, id, how),
            None => {
                let name = key.name();
                let ctrl = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
                self.editor.status = msg!("{ctrl} K {ctrl} {name} isn't a shortcut.");
            }
        }
    }

    fn comment_lines(&mut self, ui: &Ui, id: Id, how: Comment) {
        let doc = &mut self.editor.docs[self.editor.active];
        let pre = comment_prefix(doc.lang);
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let n = doc.text.chars().count();
        let (s, e) = state
            .cursor
            .char_range()
            .map(|r| {
                let (x, y) = (r.primary.index.0.min(n), r.secondary.index.0.min(n));
                (x.min(y), x.max(y))
            })
            .unwrap_or((n, n));
        let (a, b) = edit_lines(&mut doc.text, s, e, |ls| toggle_comment(ls, pre, how));
        let range = if s == e {
            let now = doc.text.chars().count();
            CCursorRange::one(CCursor::new((s + now).saturating_sub(n).clamp(a, b)))
        } else {
            CCursorRange::two(CCursor::new(a), CCursor::new(b))
        };
        state.cursor.set_char_range(Some(range));
        state.store(ui.ctx(), id);
    }
}

const TAB_H: f32 = 36.0;
const CRUMB_H: f32 = 26.0;
const STATUS_H: f32 = 24.0;
const PANEL_H: f32 = 118.0;
const MINIMAP_W: f32 = 84.0;
pub(crate) const CODE_SIZE: f32 = 13.5;

/// A folder line in the explorer: caret, NAME, count. Clicking folds it.
/// The explorer's row height, and its section headings'.
const ROW: f32 = 28.0;
const HEAD: f32 = 30.0;

/// A row's highlight: inset from the panel's edges and rounded, like the
/// watchlist's.
fn pill(r: Rect) -> Rect {
    Rect::from_min_max(
        pos2(r.left() + 6.0, r.top() + 1.0),
        pos2(r.right() - 6.0, r.bottom() - 1.0),
    )
}

/// A chevron that turns from right (closed) to down (open) as `open`
/// eases from 0 to 1.
fn chevron(p: &egui::Painter, c: egui::Pos2, open: f32, color: Color32) {
    let a = open * std::f32::consts::FRAC_PI_2;
    let rot = |x: f32, y: f32| c + vec2(x * a.cos() - y * a.sin(), x * a.sin() + y * a.cos());
    p.line(
        vec![rot(-1.8, -3.6), rot(1.8, 0.0), rot(-1.8, 3.6)],
        Stroke::new(1.4, color),
    );
}

/// A closed outline through `corners` (point, radius), each corner
/// rounded with a short curve.
fn rounded(corners: &[(egui::Pos2, f32)]) -> Vec<egui::Pos2> {
    let n = corners.len();
    let mut out = Vec::new();
    for i in 0..n {
        let (a, (p, r), b) = (corners[(i + n - 1) % n].0, corners[i], corners[(i + 1) % n].0);
        let cut = |q: egui::Pos2| {
            let v = q - p;
            p + v.normalized() * r.min(v.length() / 2.0)
        };
        let (from, to) = (cut(a), cut(b));
        for k in 0..=4 {
            let s = k as f32 / 4.0;
            // A quadratic curve with the corner as its control point.
            let q = from.to_vec2() * (1.0 - s) * (1.0 - s) + p.to_vec2() * 2.0 * s * (1.0 - s) + to.to_vec2() * s * s;
            out.push(q.to_pos2());
        }
    }
    out
}

/// A section heading (Scripts, Built-in indicators, Outline): chevron,
/// title, how many it holds.
fn folder_row(ui: &mut Ui, t: &Theme, title: &str, open: bool, count: usize) -> egui::Response {
    let c = code_colors(t);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD), Sense::click());
    let hover = motion::hover_if(&resp, ui.rect_contains_pointer(r));
    let turn = motion::toggle(ui.ctx(), resp.id.with("open"), open, motion::MICRO);
    let p = ui.painter();
    p.rect_filled(
        pill(r),
        CornerRadius::same(6),
        motion::with_alpha(t.hover_wash(), hover),
    );
    chevron(p, pos2(r.left() + 18.0, r.center().y), turn, c.dim);
    p.text(
        pos2(r.left() + 30.0, r.center().y),
        Align2::LEFT_CENTER,
        crate::format::elide_to(p, title, &theme::semibold(12.5), r.width() - 30.0 - 46.0),
        theme::semibold(12.5),
        motion::lerp_color(c.text2, c.text, hover),
    );
    p.text(
        pos2(r.right() - 16.0, r.center().y),
        Align2::RIGHT_CENTER,
        count.to_string(),
        theme::regular(11.0),
        c.dim,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A folder in the explorer's tree: chevron, folder icon, name, how many
/// scripts are in it. `picked`: the explorer's one lit row.
fn dir_row(ui: &mut Ui, t: &Theme, name: &str, open: bool, depth: usize, count: usize, picked: bool) -> egui::Response {
    let c = code_colors(t);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click_and_drag());
    let dragging = egui::DragAndDrop::has_any_payload(ui.ctx());
    let hover = motion::hover_if(&resp, ui.rect_contains_pointer(r) && !dragging);
    let turn = motion::toggle(ui.ctx(), resp.id.with("open"), open, motion::MICRO);
    let p = ui.painter();
    let wash = if picked { 1.0 } else { hover };
    p.rect_filled(pill(r), CornerRadius::same(6), motion::with_alpha(t.hover_wash(), wash));
    let y = r.center().y;
    let x0 = r.left() + 14.0 + depth as f32 * 14.0;
    chevron(p, pos2(x0 - 9.0, y), turn, c.dim);
    let icon = if open { ph::FOLDER_OPEN } else { ph::FOLDER_SIMPLE };
    let col = Color32::from_rgb(0xE0, 0xA8, 0x4E);
    p.text(
        pos2(x0 + 6.0, y),
        Align2::CENTER_CENTER,
        icon,
        theme::regular(14.0),
        col,
    );
    let font = theme::regular(13.0);
    let shown = crate::format::elide_to(p, name, &font, r.right() - 38.0 - (x0 + 20.0));
    p.text(
        pos2(x0 + 20.0, y),
        Align2::LEFT_CENTER,
        shown,
        font,
        motion::lerp_color(c.text2, c.text, hover),
    );
    if count > 0 {
        p.text(
            pos2(r.right() - 16.0, y),
            Align2::RIGHT_CENTER,
            count.to_string(),
            theme::regular(11.0),
            c.dim,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A row that takes dragged rows: where they'd land as the pointer moves
/// over it (`hint`), and where they did on release (`dropped`).
#[allow(clippy::too_many_arguments)]
fn row_drop(
    ui: &Ui,
    resp: &egui::Response,
    path: &str,
    is_dir: bool,
    open: bool,
    depth: usize,
    hint: &mut Option<(Place, Rect, usize)>,
    dropped: &mut Option<(Vec<String>, Place)>,
) {
    let Some(y) = ui.ctx().pointer_latest_pos().map(|p| p.y) else {
        return;
    };
    // The Scripts row at the top: always into the scripts folder.
    let place = |y: f32| {
        if path.is_empty() {
            Place::Into(String::new())
        } else {
            arrange::place_at(path, is_dir, open, resp.rect, y)
        }
    };
    if let Some(l) = resp.dnd_hover_payload::<Lifted>() {
        let p = place(y);
        if arrange::fits(&l.0, &p) {
            *hint = Some((p, resp.rect, depth));
        }
    }
    if let Some(l) = resp.dnd_release_payload::<Lifted>() {
        let p = place(y);
        if arrange::fits(&l.0, &p) {
            *dropped = Some((l.0.clone(), p));
        }
    }
}

/// What's being dragged (explorer rows, a tab), as a small chip by the
/// pointer at `at`.
fn drag_chip(ui: &Ui, t: &Theme, at: egui::Pos2, icon: &str, col: Color32, name: String) {
    let c = code_colors(t);
    let p = ui
        .ctx()
        .layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("explorer-drag")));
    let g = p.layout_no_wrap(name, theme::regular(13.0), c.text);
    let r = Rect::from_min_size(at + vec2(14.0, 6.0), vec2(g.size().x + 40.0, ROW));
    p.rect(
        r.expand(1.0),
        CornerRadius::same(7),
        t.popup(),
        Stroke::new(1.0, t.border),
        egui::StrokeKind::Inside,
    );
    p.text(
        pos2(r.left() + 16.0, r.center().y),
        Align2::CENTER_CENTER,
        icon,
        theme::regular(14.0),
        col,
    );
    p.galley(pos2(r.left() + 30.0, r.center().y - g.size().y / 2.0), g, c.text);
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
}

/// Where dragged rows would land: a folder lit up, or an accent line in
/// the gap before or after a row, from its icon to the right edge.
fn drop_hint(ui: &Ui, t: &Theme, place: &Place, r: Rect, depth: usize) {
    let p = ui.painter();
    match place {
        Place::Into(_) => {
            let r = pill(r);
            p.rect_filled(r, CornerRadius::same(6), t.accent_soft());
            p.rect_stroke(
                r,
                CornerRadius::same(6),
                Stroke::new(1.0, t.accent.gamma_multiply(0.7)),
                egui::StrokeKind::Inside,
            );
        }
        Place::Before(_) | Place::After(_) => {
            let y = if matches!(place, Place::Before(_)) {
                r.top()
            } else {
                r.bottom()
            };
            let x0 = r.left() + 14.0 + depth as f32 * 14.0 - 2.0;
            let x1 = pill(r).right();
            p.hline(x0..=x1, y, Stroke::new(2.0, t.accent));
        }
    }
    #[cfg(test)]
    ui.ctx()
        .data_mut(|d| d.insert_temp(Id::new("explorer-drop-hint"), place.clone()));
}

/// "Move to": the scripts folder and every folder `path` can go into.
fn move_menu(ui: &mut Ui, t: &Theme, path: &str, dirs: &[String], action: &mut Option<(u8, String)>) {
    use crate::widgets as w;
    let from = parent_dir(path);
    let targets: Vec<&str> = std::iter::once("")
        .chain(dirs.iter().map(String::as_str))
        .filter(|d| *d != from && *d != path && !d.starts_with(&format!("{path}/")))
        .collect();
    if targets.is_empty() {
        return;
    }
    let picked = w::submenu(ui, t, Some(ph::FOLDER_SIMPLE), tr("Move to"), 220.0, |ui| {
        let mut pick = None;
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            for d in &targets {
                let (icon, label) = if d.is_empty() {
                    (ph::FOLDER_OPEN, tr("Files"))
                } else {
                    (ph::FOLDER_SIMPLE, *d)
                };
                if w::menu_item(ui, t, Some(icon), label, "", false).clicked() {
                    pick = Some(d.to_string());
                }
            }
        });
        pick
    });
    if let Some(Some(dir)) = picked {
        *action = Some((13, format!("{path}\0{dir}")));
        ui.close();
    }
}

/// A folder's right-click menu ("" is the scripts folder itself).
fn folder_menu(ui: &mut Ui, t: &Theme, dir: &str, dirs: &[String], action: &mut Option<(u8, String)>) {
    use crate::widgets as w;
    ui.set_width(220.0);
    ui.spacing_mut().item_spacing.y = 1.0;
    w::menu_heading(ui, t, tr("NEW SCRIPT HERE"));
    if let Some((lang, kind)) = new_script_rows(ui, t) {
        *action = Some((14, format!("{dir}\0{}\0{}", lang.ext(), kind.code())));
    }
    w::menu_rule(ui, t);
    if w::menu_item(ui, t, Some(ph::FOLDER_PLUS), tr("New folder"), "", false).clicked() {
        *action = Some((10, dir.to_string()));
        ui.close();
    }
    if w::menu_item(ui, t, Some(ph::FOLDER_OPEN), tr("Open in your file manager"), "", false).clicked() {
        *action = Some((12, dir.to_string()));
        ui.close();
    }
    if !dir.is_empty() {
        if w::menu_item(ui, t, Some(ph::PENCIL_SIMPLE), tr("Rename"), "", false).clicked() {
            *action = Some((4, dir.to_string()));
            ui.close();
        }
        move_menu(ui, t, dir, dirs, action);
        w::menu_rule(ui, t);
        if w::menu_danger(ui, t, Some(ph::TRASH), tr("Delete folder (if empty)")).clicked() {
            *action = Some((11, dir.to_string()));
            ui.close();
        }
    }
}

/// One file in the explorer: its language's icon and name, a green dot
/// when it's on the chart, an amber one when it isn't saved.
#[allow(clippy::too_many_arguments)]
fn file_row(
    ui: &mut Ui,
    t: &Theme,
    lang: Lang,
    name: &str,
    selected: bool,
    on_chart: bool,
    dirty: bool,
    depth: usize,
    lifted: bool,
) -> egui::Response {
    let c = code_colors(t);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click_and_drag());
    let dragging = egui::DragAndDrop::has_any_payload(ui.ctx());
    let hover = motion::hover_if(&resp, ui.rect_contains_pointer(r) && !dragging);
    let p = ui.painter();
    let bg = pill(r);
    p.rect_filled(bg, CornerRadius::same(6), motion::with_alpha(t.hover_wash(), hover));
    if selected {
        p.rect_filled(bg, CornerRadius::same(6), t.accent_soft());
    }
    // The row being dragged, as the watchlist marks it.
    if lifted {
        p.rect_stroke(
            bg,
            CornerRadius::same(6),
            Stroke::new(1.0, t.accent.gamma_multiply(0.6)),
            egui::StrokeKind::Inside,
        );
    }
    let y = r.center().y;
    let x0 = r.left() + 14.0 + depth as f32 * 14.0;
    let (icon, col) = file_icon(lang);
    p.text(
        pos2(x0 + 6.0, y),
        Align2::CENTER_CENTER,
        icon,
        theme::regular(14.0),
        col,
    );
    let font = theme::regular(13.0);
    let right_pad = match (on_chart, dirty) {
        (true, true) => 42.0,
        (false, false) => 12.0,
        _ => 30.0,
    };
    let shown = crate::format::elide_to(p, name, &font, r.right() - right_pad - (x0 + 20.0));
    p.text(
        pos2(x0 + 20.0, y),
        Align2::LEFT_CENTER,
        shown,
        font,
        if selected {
            c.text
        } else {
            motion::lerp_color(c.text2, c.text, hover)
        },
    );
    // Green: on the chart. Amber: edited and not saved. Both can show.
    if dirty {
        p.circle_filled(pos2(r.right() - 18.0, y), 3.5, t.warn);
    }
    if on_chart {
        let x = if dirty { 30.0 } else { 18.0 };
        p.circle_filled(pos2(r.right() - x, y), 3.5, t.pos);
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    match (on_chart, dirty) {
        (true, true) => resp.tip(crate::tip::titled(tr("On the chart"), tr("Not saved"))),
        (true, false) => resp.tip(tr("On the chart")),
        (false, true) => resp.tip(tr("Not saved")),
        (false, false) => resp,
    }
}

/// What the outline lists.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Outline {
    Function,
    Input,
    Type,
    Variable,
}

/// The things a script defines at its top level, with their (0-based)
/// lines: functions, types, inputs. A light scan, no parser.
pub fn outline(text: &str, lang: Lang) -> Vec<(usize, String, Outline)> {
    if lang == Lang::Csv {
        return Vec::new();
    }
    let ident = |s: &str| -> String { s.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect() };
    let mut out = Vec::new();
    for (i, raw) in text.split('\n').enumerate() {
        let top = !raw.starts_with([' ', '\t']);
        let l = raw.trim();
        let after = |p: &str| l.strip_prefix(p).map(|r| ident(r.trim_start()));
        let item = match lang {
            // Markdown: its headings.
            Lang::Markdown if l.starts_with('#') => {
                let h = l.trim_start_matches('#').trim();
                (!h.is_empty()).then(|| (h.to_string(), Outline::Type))
            }
            Lang::Pine if top => {
                if let Some(n) = after("type ")
                    .or_else(|| after("export type "))
                    .or_else(|| after("enum "))
                {
                    Some((n, Outline::Type))
                } else if let Some(n) = after("method ").or_else(|| after("export method ")) {
                    Some((n, Outline::Function))
                } else {
                    let l2 = l.strip_prefix("export ").unwrap_or(l);
                    let n = ident(l2);
                    let rest = l2[n.len()..].trim_start();
                    if !n.is_empty() && rest.starts_with('(') && l2.contains("=>") {
                        Some((n, Outline::Function))
                    } else {
                        let l3 = l2.strip_prefix("var ").unwrap_or(l2);
                        let n = ident(l3);
                        let rest = l3[n.len()..].trim_start();
                        (rest.starts_with('=') && !rest.starts_with("==") && rest.contains("input"))
                            .then_some((n, Outline::Input))
                    }
                }
            }
            Lang::Python => {
                if let Some(n) = after("def ") {
                    Some((n, Outline::Function))
                } else if let Some(n) = after("class ") {
                    Some((n, Outline::Type))
                } else if top && l.contains("= input.") {
                    Some((ident(l), Outline::Input))
                } else {
                    None
                }
            }
            Lang::Luau => {
                if let Some(n) = after("local function ").or_else(|| after("function ")) {
                    Some((n, Outline::Function))
                } else if top && l.contains("input.") {
                    after("local ").map(|n| (n, Outline::Input))
                } else {
                    None
                }
            }
            Lang::Js | Lang::Ts => {
                if let Some(n) = after("function ").or_else(|| after("export function ")) {
                    Some((n, Outline::Function))
                } else if top && l.contains("input.") {
                    after("const ").or_else(|| after("let ")).map(|n| (n, Outline::Input))
                } else if top && (l.starts_with("const ") || l.starts_with("let ")) {
                    after("const ")
                        .or_else(|| after("let "))
                        .map(|n| (n, Outline::Variable))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((n, k)) = item
            && !n.is_empty()
        {
            out.push((i, n, k));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A save replaces the file whole, keeps what it was (a link, who may
    /// run it) and leaves nothing beside it.
    #[test]
    fn a_save_replaces_the_whole_file() {
        let dir = std::env::temp_dir().join(format!("opentern-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.py");
        write_whole(&file, "one").unwrap();
        write_whole(&file, "two\n").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o750)).unwrap();
            let link = dir.join("b.py");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            write_whole(&link, "three").unwrap();
            assert!(link.symlink_metadata().unwrap().is_symlink());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "three");
            assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o750);
            std::fs::remove_file(link).unwrap();
        }
        let left = std::fs::read_dir(&dir).unwrap().count();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(left, 1);
    }

    #[test]
    fn comments_lines_indented_with_any_whitespace() {
        let on = toggle_comment(&[" a", "\u{3000}b", "\u{00A0}\u{00A0}c", ""], "//", Comment::Toggle);
        assert_eq!(on, [" // a", "\u{3000}// b", "\u{00A0}// \u{00A0}c", ""]);
        let refs: Vec<&str> = on.iter().map(String::as_str).collect();
        assert_eq!(
            toggle_comment(&refs, "//", Comment::Toggle),
            [" a", "\u{3000}b", "\u{00A0}\u{00A0}c", ""]
        );
    }

    #[test]
    fn comments_go_on_and_come_off_as_asked() {
        let ls = ["a", "  // b", "", "  c"];
        let add = toggle_comment(&ls, "//", Comment::Add);
        // At the lines' shared indentation (none here).
        assert_eq!(add, ["// a", "//   // b", "", "//   c"]);
        let off = toggle_comment(&ls, "//", Comment::Remove);
        assert_eq!(off, ["a", "  b", "", "  c"]);
        // Toggling: not every line is a comment, so all become one.
        assert_eq!(toggle_comment(&ls, "//", Comment::Toggle), add);
        assert_eq!(toggle_comment(&["# x"], "#", Comment::Remove), ["x"]);
    }

    /// More files open than fit: the open one's tab is in sight, and both
    /// the wheel and two fingers sideways move the row.
    #[test]
    fn the_tab_row_scrolls() {
        let mut d = crate::drive::Driver::new("tab-row");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        for k in 0..12 {
            let f = format!("a_long_script_name_{k:02}.pine");
            std::fs::write(root.join(&f), PINE_TEMPLATE).unwrap();
            d.app.open_in_editor(&f);
        }
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        d.app.layout.panel_h = 420.0;
        for _ in 0..60 {
            d.frame(vec![]);
        }
        // The tabs are the topmost (the breadcrumb and explorer are below).
        let tab = |d: &mut crate::drive::Driver, k: usize| {
            let r = d.text_rects(&format!("a_long_script_name_{k:02}.pine"));
            r.into_iter().min_by(|a, b| a.top().total_cmp(&b.top()))
        };
        let last = tab(&mut d, 11).expect("the open file's tab");
        let wheel = |d: &mut crate::drive::Driver, by: egui::Vec2| {
            d.move_to(last.center());
            d.frame(vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: by,
                phase: egui::TouchPhase::Move,
                modifiers: Modifiers::NONE,
            }]);
            for _ in 0..30 {
                d.frame(vec![]);
            }
        };
        for by in [vec2(0.0, 150.0), vec2(150.0, 0.0)] {
            let before = tab(&mut d, 11).expect("in sight").left();
            wheel(&mut d, by / 2.0);
            let after = tab(&mut d, 11).expect("in sight").left();
            assert!(after > before + 20.0, "{by:?}: {before} to {after}");
        }
        // Another file opened: its tab comes into sight.
        d.app.open_in_editor("a_long_script_name_00.pine");
        for _ in 0..60 {
            d.frame(vec![]);
        }
        let first = tab(&mut d, 0).expect("the first tab");
        assert!(
            first.top() < last.bottom() && first.bottom() > last.top(),
            "{first:?} {last:?}"
        );
    }

    /// Dragging a tab moves it along the row; the open file stays open.
    #[test]
    fn dragging_a_tab_reorders_it() {
        let mut d = crate::drive::Driver::new("tab-reorder");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        for f in ["one.pine", "two.pine", "three.pine"] {
            std::fs::write(root.join(f), PINE_TEMPLATE).unwrap();
            d.app.open_in_editor(f);
        }
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        d.app.layout.panel_h = 420.0;
        for _ in 0..60 {
            d.frame(vec![]);
        }
        let tab = |d: &mut crate::drive::Driver, f: &str| {
            let r = d.text_rects(f);
            r.into_iter().min_by(|a, b| a.top().total_cmp(&b.top())).expect("a tab")
        };
        let keys =
            |d: &crate::drive::Driver| -> Vec<String> { d.app.editor.docs.iter().map(|d| d.key.clone()).collect() };
        // The first, past the middle of the last.
        let (one, three) = (
            tab(&mut d, "one.pine").center(),
            tab(&mut d, "three.pine").right_center(),
        );
        d.drag(one, three + vec2(6.0, 0.0));
        assert_eq!(keys(&d), ["two.pine", "three.pine", "one.pine"]);
        assert_eq!(d.app.editor.docs[d.app.editor.active].key, "three.pine", "still open");
        // The open one, to the front.
        let (three, two) = (
            tab(&mut d, "three.pine").center(),
            tab(&mut d, "two.pine").left_center(),
        );
        d.drag(three, two);
        assert_eq!(keys(&d), ["three.pine", "two.pine", "one.pine"]);
        assert_eq!(d.app.editor.active, 0);
        // Let go where it was: nothing moves. A click still opens a file.
        let two = tab(&mut d, "two.pine").center();
        d.drag(two, two + vec2(8.0, 30.0));
        assert_eq!(keys(&d), ["three.pine", "two.pine", "one.pine"]);
        assert_eq!(d.app.editor.active, 0, "a drag isn't a click");
        d.click(two);
        assert_eq!(d.app.editor.active, 1);
        assert_eq!(d.app.panics, 0);
    }

    /// Ctrl+H in the explorer shows its hidden files, and is still Replace
    /// in the code; what's shown is remembered.
    #[test]
    fn ctrl_h_shows_hidden_files_in_the_explorer() {
        use egui::{Key, Modifiers};
        let mut d = crate::drive::Driver::new("explorer-hidden");
        let root = d.app.scripts_dir();
        for dir in [".notes/deep", ".git"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for f in [
            "plain.md",
            ".env",
            ".notes/in.md",
            ".notes/deep/far.md",
            ".git/config.txt",
        ] {
            std::fs::write(root.join(f), "x").unwrap();
        }
        d.app.open_in_editor("plain.md");
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        d.app.layout.panel_h = 420.0;
        for _ in 0..60 {
            d.frame(vec![]);
        }
        let mods = if cfg!(target_os = "macos") {
            Modifiers::CTRL
        } else {
            Modifiers::COMMAND
        };
        let row = d
            .text_rects("plain.md")
            .into_iter()
            .min_by(|a, b| a.left().total_cmp(&b.left()))
            .expect("its row")
            .center();
        assert!(d.text_rect(".env").is_none());
        d.click(row);
        d.key(Key::H, mods);
        d.frame(vec![]);
        assert!(
            d.text_rect(".env").is_some() && d.text_rect(".notes").is_some(),
            "shown"
        );
        assert!(d.app.editor.find().unwrap().bar.is_none(), "Replace stays closed");
        // A hidden folder is read once it's open, and Git's never shows.
        let (files, dirs) = d.app.explorer_shows();
        assert!(!files.iter().any(|f| f.starts_with(".notes/")), "{files:?}");
        assert!(!dirs.iter().any(|f| f.starts_with(".git")), "{dirs:?}");
        d.app.editor.open_dirs.insert(".notes".into());
        let (files, dirs) = d.app.explorer_shows();
        assert!(files.contains(&".notes/in.md".to_string()), "{files:?}");
        assert!(!files.contains(&".notes/deep/far.md".to_string()), "{files:?}");
        assert!(dirs.contains(&".notes/deep".to_string()), "{dirs:?}");
        // Only the explorer: scripts lists and links don't take them in.
        assert!(!d.app.explorer_files().iter().any(|f| f.starts_with('.')));
        // Remembered, and hidden again with the same keys.
        d.app.editor.hidden = None;
        d.frame(vec![]);
        assert_eq!(d.app.editor.hidden, Some(true));
        d.key(Key::H, mods);
        d.frame(vec![]);
        assert!(d.text_rect(".env").is_none(), "hidden again");
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn the_explorer_works_from_the_keyboard() {
        use egui::{Event, Key, Modifiers};
        let mut d = crate::drive::Driver::new("explorer-keys");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(root.join("ideas")).unwrap();
        std::fs::write(root.join("alpha.pine"), PINE_TEMPLATE).unwrap();
        std::fs::write(root.join("beta.pine"), PINE_TEMPLATE).unwrap();
        d.app.open_in_editor("alpha.pine");
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        d.app.layout.panel_h = 420.0;
        // Let the panel slide in and the file list settle.
        for _ in 0..60 {
            d.frame(vec![]);
        }
        // Click alpha's row: the explorer takes the keyboard.
        // The explorer's row: the leftmost "alpha.pine" (tabs and the
        // breadcrumb show it too).
        let at = d
            .text_rects("alpha.pine")
            .into_iter()
            .min_by(|a, b| a.left().total_cmp(&b.left()))
            .expect("alpha's row")
            .center();
        d.click(at);
        d.frame(vec![]);
        assert!(crate::listnav::has(&d.ctx, Id::new("explorer-keys")));
        assert_eq!(d.app.editor.cursor.as_deref(), Some("alpha.pine"));
        let right_before = d.app.chart.view.right;
        d.key(Key::ArrowDown, Modifiers::NONE);
        assert_eq!(d.app.editor.cursor.as_deref(), Some("beta.pine"));
        d.key(Key::ArrowUp, Modifiers::NONE);
        d.key(Key::ArrowUp, Modifiers::NONE);
        assert_eq!(d.app.editor.cursor.as_deref(), Some("ideas"), "folders come first");
        // Arrows stayed in the explorer, not the chart.
        d.key(Key::ArrowLeft, Modifiers::NONE);
        assert_eq!(d.app.chart.view.right, right_before);
        // A letter jumps to the next name starting with it.
        d.frame(vec![Event::Text("b".into())]);
        assert_eq!(d.app.editor.cursor.as_deref(), Some("beta.pine"));
        // Copy beta, paste into ideas.
        d.frame(vec![Event::Copy]);
        d.key(Key::Home, Modifiers::NONE);
        d.frame(vec![Event::Paste("beta.pine".into())]);
        d.frame(vec![]);
        assert!(root.join("ideas/beta.pine").exists(), "paste copied into the folder");
        assert!(root.join("beta.pine").exists());
        // Cut alpha and paste it at the top of ideas.
        d.app.editor.cursor = Some("alpha.pine".into());
        d.frame(vec![Event::Cut]);
        d.app.editor.cursor = Some("ideas".into());
        d.frame(vec![Event::Paste("alpha.pine".into())]);
        d.frame(vec![]);
        assert!(root.join("ideas/alpha.pine").exists() && !root.join("alpha.pine").exists());
        // F2 renames; Esc cancels.
        d.app.editor.cursor = Some("beta.pine".into());
        d.key(Key::F2, Modifiers::NONE);
        assert!(d.app.editor.renaming.is_some());
        d.key(Key::Escape, Modifiers::NONE);
        d.frame(vec![]);
        assert!(d.app.editor.renaming.is_none());
        // Delete asks, then deletes.
        d.app.editor.cursor = Some("beta.pine".into());
        d.key(Key::Delete, Modifiers::NONE);
        assert!(root.join("beta.pine").exists(), "the first Delete only asks");
        d.key(Key::Delete, Modifiers::NONE);
        assert!(!root.join("beta.pine").exists());
        // On the chart, Delete asks in a dialog; Cancel keeps it.
        std::fs::write(root.join("gamma.pine"), PINE_TEMPLATE).unwrap();
        d.frame(vec![]);
        d.app.add_script("gamma.pine");
        d.wait(|a| a.scripts.iter().any(|r| r.file == "gamma.pine" && r.uid.is_some()));
        let studies = d.app.chart.studies.len();
        d.app.editor.cursor = Some("gamma.pine".into());
        let open_dialog = |d: &mut crate::drive::Driver| {
            d.key(Key::Delete, Modifiers::NONE);
            assert!(
                d.app.editor.confirm_delete.as_deref() == Some("gamma.pine"),
                "the first Delete opens the dialog"
            );
        };
        open_dialog(&mut d);
        let cancel = d.text_rect("Cancel").expect("Cancel").center();
        d.click(cancel);
        d.frame(vec![]);
        assert!(d.app.editor.confirm_delete.is_none() && root.join("gamma.pine").exists());
        assert_eq!(d.app.chart.studies.len(), studies, "still on the chart");
        // Esc keeps it too.
        d.app.editor.cursor = Some("gamma.pine".into());
        open_dialog(&mut d);
        d.frame(vec![]);
        d.key(Key::Escape, Modifiers::NONE);
        d.frame(vec![]);
        assert!(d.app.editor.confirm_delete.is_none() && root.join("gamma.pine").exists());
        // Delete takes it off the chart, then deletes the file.
        d.app.editor.cursor = Some("gamma.pine".into());
        open_dialog(&mut d);
        let del = d
            .text_rects("Delete")
            .into_iter()
            .max_by(|a, b| a.left().total_cmp(&b.left()))
            .expect("the dialog's Delete")
            .center();
        d.click(del);
        d.frame(vec![]);
        assert!(d.app.editor.confirm_delete.is_none());
        assert!(!root.join("gamma.pine").exists());
        assert_eq!(d.app.chart.studies.len(), studies - 1, "off the chart");
        assert!(!d.app.scripts.iter().any(|r| r.file == "gamma.pine"));
        // Off the chart, the menu's Delete deletes at once.
        std::fs::write(root.join("delta.pine"), PINE_TEMPLATE).unwrap();
        for _ in 0..3 {
            d.frame(vec![]);
        }
        let row = d
            .text_rects("delta.pine")
            .into_iter()
            .min_by(|a, b| a.left().total_cmp(&b.left()))
            .expect("delta's row")
            .center();
        d.right_click(row);
        d.frame(vec![]);
        let del = d.text_rect("Delete").expect("the menu's Delete").center();
        d.click(del);
        d.frame(vec![]);
        assert!(d.app.editor.confirm_delete.is_none());
        assert!(!root.join("delta.pine").exists(), "no second click");
    }

    #[test]
    fn folders_in_the_scripts_folder() {
        let mut d = crate::drive::Driver::new("script-folders");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(root.join("ideas/momentum")).unwrap();
        std::fs::create_dir_all(root.join("empty")).unwrap();
        std::fs::write(root.join("ideas/momentum/rsi.pine"), PINE_TEMPLATE).unwrap();
        std::fs::write(root.join("top.pine"), PINE_TEMPLATE).unwrap();
        assert_eq!(d.app.script_files(), ["ideas/momentum/rsi.pine", "top.pine"]);
        assert_eq!(d.app.explorer_shows().1, ["empty", "ideas", "ideas/momentum"]);
        // The tree: folders first, open ones show what's in them.
        let mut open = std::collections::HashSet::new();
        assert_eq!(
            tree(
                &d.app.script_files(),
                &d.app.explorer_shows().1,
                &open,
                &Default::default(),
                ""
            )
            .len(),
            3
        );
        open.insert("ideas".to_string());
        open.insert("ideas/momentum".to_string());
        assert_eq!(
            tree(
                &d.app.script_files(),
                &d.app.explorer_shows().1,
                &open,
                &Default::default(),
                ""
            )
            .len(),
            5
        );

        // A script in a subfolder opens and runs on the chart.
        d.app.open_in_editor("ideas/momentum/rsi.pine");
        assert_eq!(d.app.editor.doc().unwrap().title, "rsi.pine");
        d.app.add_script("ideas/momentum/rsi.pine");
        d.wait(|a| {
            a.chart
                .studies
                .iter()
                .any(|s| s.meta().id == "pine:ideas/momentum/rsi.pine")
        });

        // On the chart too, it moves; its tab and its study follow, in place.
        let uid = d.app.scripts[0].uid;
        d.app.move_script("ideas/momentum/rsi.pine", "");
        assert!(root.join("rsi.pine").exists());
        assert_eq!(d.app.editor.doc().unwrap().key, "rsi.pine");
        assert_eq!(d.app.scripts[0].file, "rsi.pine");
        assert_eq!(d.app.scripts[0].uid, uid);
        assert!(d.app.chart.studies.iter().any(|s| s.meta().id == "pine:rsi.pine"));

        // Renamed, it keeps its language and stays on the chart.
        d.app.rename_path("rsi.pine", "Momentum");
        assert!(root.join("Momentum.pine").exists());
        assert_eq!(d.app.scripts[0].uid, uid);
        assert!(d.app.chart.studies.iter().any(|s| s.meta().id == "pine:Momentum.pine"));
        assert!(d.app.chart.saved_studies().iter().all(|s| s.id != "pine:rsi.pine"));

        // Only the case of its name: the file itself isn't in the way
        // (Windows and macOS find it under both).
        d.app.rename_path("Momentum.pine", "momentum.pine");
        let names = |dir: &std::path::Path| -> Vec<String> {
            let all = std::fs::read_dir(dir).unwrap().flatten();
            all.map(|e| e.file_name().to_string_lossy().into_owned()).collect()
        };
        assert!(
            names(&root).contains(&"momentum.pine".to_string()),
            "{}",
            d.app.editor.status
        );
        assert_eq!(d.app.scripts[0].file, "momentum.pine");
        d.app.rename_path("momentum.pine", "Momentum.pine");
        d.app.rename_path("ideas", "Ideas");
        assert!(names(&root).contains(&"Ideas".to_string()), "{}", d.app.editor.status);
        d.app.rename_path("Ideas", "ideas");
        // Two files whose names differ in case, where the disk allows it:
        // neither goes over the other.
        std::fs::write(root.join("Case.txt"), "one").unwrap();
        std::fs::write(root.join("case.txt"), "two").unwrap();
        if names(&root)
            .iter()
            .filter(|n| n.eq_ignore_ascii_case("case.txt"))
            .count()
            == 2
        {
            d.app.rename_path("case.txt", "Case.txt");
            assert_eq!(std::fs::read_to_string(root.join("Case.txt")).unwrap(), "one");
        }
        let _ = std::fs::remove_file(root.join("Case.txt"));
        let _ = std::fs::remove_file(root.join("case.txt"));

        // Folders rename; only empty ones delete.
        d.app.rename_path("ideas", "research");
        assert!(root.join("research/momentum").is_dir());
        d.app.move_script("top.pine", "research");
        d.app.delete_folder("research");
        assert!(root.join("research/top.pine").exists(), "a folder with scripts stays");
        d.app.delete_folder("empty");
        assert!(!root.join("empty").exists());
    }

    /// Scripts and folders move by dragging (onto a folder, or onto a
    /// script in one) and by "Move to"; a folder never goes into itself.
    #[test]
    fn scripts_and_folders_move() {
        let mut d = crate::drive::Driver::new("editor-move");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(root.join("alpha/inner")).unwrap();
        std::fs::create_dir_all(root.join("beta")).unwrap();
        std::fs::write(root.join("alpha/inner/x.pine"), PINE_TEMPLATE).unwrap();
        std::fs::write(root.join("beta/y.pine"), PINE_TEMPLATE).unwrap();
        std::fs::write(root.join("top.pine"), PINE_TEMPLATE).unwrap();
        // A folder with an open script in it moves; the tab follows.
        d.app.open_in_editor("alpha/inner/x.pine");
        d.app.move_script("alpha", "beta");
        assert!(root.join("beta/alpha/inner/x.pine").exists());
        assert_eq!(d.app.editor.doc().unwrap().key, "beta/alpha/inner/x.pine");
        // Never into itself or a folder of its own.
        d.app.move_script("beta", "beta/alpha");
        d.app.move_script("beta", "beta");
        assert!(root.join("beta/y.pine").exists());
        assert!(root.join("beta/alpha/inner/x.pine").exists());
        // In the explorer: top.pine dragged onto y.pine lands in beta.
        d.app.editor.open_dirs.insert("beta".into());
        d.app.editor.scripts_open = true;
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        d.app.layout.panel_h = 420.0;
        let settle = |d: &mut crate::drive::Driver| {
            for _ in 0..30 {
                d.frame(vec![]);
            }
        };
        settle(&mut d);
        let from = d.text_rect("top.pine").expect("top.pine's row").center();
        let to = d.text_rect("y.pine").expect("y.pine's row").center();
        d.drag(from, to);
        settle(&mut d);
        assert!(root.join("beta/top.pine").exists(), "{}", d.app.editor.status);
        // The folder alpha dragged onto the Scripts row goes to the top.
        // The explorer's row, not the breadcrumb over the code.
        let row = |d: &mut crate::drive::Driver, name: &str| {
            let rects = d.text_rects(name);
            rects
                .into_iter()
                .min_by(|a, b| a.left().total_cmp(&b.left()))
                .expect(name)
                .center()
        };
        let from = row(&mut d, "alpha");
        let to = row(&mut d, "Files");
        d.drag(from, to);
        settle(&mut d);
        assert!(root.join("alpha/inner/x.pine").exists(), "{}", d.app.editor.status);
        assert_eq!(d.app.editor.doc().unwrap().key, "alpha/inner/x.pine");
    }

    /// A file in another encoding opens as it reads and is saved the way it
    /// came; one that isn't text doesn't open, so it can't be emptied.
    #[test]
    fn files_that_arent_utf8_are_never_lost() {
        let settle = |d: &mut crate::drive::Driver| (0..20).for_each(|_| d.frame(vec![]));
        let mut d = crate::drive::Driver::new("editor-encodings");
        d.app.onboarding = None;
        d.app.modal = None;
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let excel = dir.join("excel.csv");
        std::fs::write(&excel, b"name;city\r\nJos\xE9;K\xF6ln\r\n").unwrap();
        d.app.open_in_editor("excel.csv");
        settle(&mut d);
        assert!(
            d.text_rect("José").is_some() && d.text_rect("Köln").is_some(),
            "in two columns"
        );
        let doc = d.app.editor.active;
        d.app.editor.docs[doc].text.push_str("Zoë;Rome\r\n");
        assert!(d.app.save_script());
        assert_eq!(
            std::fs::read(&excel).unwrap(),
            b"name;city\r\nJos\xE9;K\xF6ln\r\nZo\xEB;Rome\r\n"
        );
        settle(&mut d);
        assert!(d.text_rect("Windows-1252").is_some() && d.text_rect("CSV").is_some());
        // Something it can't hold turns it into UTF-8.
        d.app.editor.docs[doc].text.push_str("₹;Pune\r\n");
        assert!(d.app.save_script());
        assert!(std::fs::read(&excel).unwrap().ends_with("₹;Pune\r\n".as_bytes()));
        assert_eq!(d.app.editor.docs[doc].encoding, encoding::Encoding::Utf8Mark);
        // Changed elsewhere, it's read again, in the encoding it has now.
        std::fs::write(&excel, "name;city\r\n李;北京\r\n").unwrap();
        d.app.editor.docs[doc].mtime = None;
        settle(&mut d);
        assert!(d.app.editor.docs[doc].text.contains("北京"));
        assert_eq!(d.app.editor.docs[doc].encoding, encoding::Encoding::Utf8);
        // Not text.
        let data = b"PK\x03\x04\0\0\xFF\0".to_vec();
        std::fs::write(dir.join("zip.csv"), &data).unwrap();
        d.app.open_in_editor("zip.csv");
        assert!(d.app.doc_index("zip.csv").is_none());
        assert_eq!(d.app.editor.status, "Couldn't open zip.csv: it isn't text.");
        assert_eq!(std::fs::read(dir.join("zip.csv")).unwrap(), data);
        assert_eq!(d.app.panics, 0);
    }

    /// The explorer lists text, Markdown and CSV files and shows the last
    /// two rendered; rows rearrange by dragging (kept in the workspace),
    /// Ctrl and Shift pick several that then move together, a file dropped
    /// on the code opens, a long list scrolls while a row is held at its
    /// edge, and a closed Outline stays closed.
    #[test]
    fn the_explorer_arranges_picks_and_opens() {
        let mut d = crate::drive::Driver::new("editor-arrange");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(root.join("dir")).unwrap();
        std::fs::write(root.join("dir/x.pine"), PINE_TEMPLATE).unwrap();
        for f in ["a.pine", "b.pine"] {
            std::fs::write(root.join(f), PINE_TEMPLATE).unwrap();
        }
        std::fs::write(root.join("c.md"), "# Plan heading\n\nSome **notes**.\n").unwrap();
        std::fs::write(
            root.join("data.csv"),
            "symbol,close\nBTCUSDT,97000\n\"ETH, USDT\",3500\n",
        )
        .unwrap();
        std::fs::write(root.join("notes.txt"), "plain words").unwrap();
        d.app.editor.scripts_open = true;
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        d.app.layout.panel_h = 460.0;
        let settle = |d: &mut crate::drive::Driver| {
            for _ in 0..20 {
                d.frame(vec![]);
            }
        };
        settle(&mut d);
        // The explorer's row (left-most), not a tab or breadcrumb.
        let row = |d: &mut crate::drive::Driver, name: &str| -> Rect {
            d.text_rects(name)
                .into_iter()
                .min_by(|a, b| a.left().total_cmp(&b.left()))
                .unwrap_or_else(|| panic!("{name}'s row"))
        };
        for f in ["c.md", "data.csv", "notes.txt"] {
            row(&mut d, f);
        }
        // Markdown shows live, CSV as a table; text as text.
        let p = row(&mut d, "c.md").center();
        d.click(p);
        settle(&mut d);
        assert!(
            d.app
                .editor
                .doc()
                .is_some_and(|x| x.lang == Lang::Markdown && !x.preview)
        );
        assert!(d.text_rect("Plan heading").is_some(), "the heading, rendered");
        let p = row(&mut d, "data.csv").center();
        d.click(p);
        settle(&mut d);
        assert!(d.app.editor.doc().is_some_and(|x| x.lang == Lang::Csv && x.preview));
        assert!(d.text_rect("ETH, USDT").is_some(), "a quoted cell");
        // Rearranged: c.md dragged onto a.pine's top half goes before it.
        let a = row(&mut d, "a.pine");
        let c = row(&mut d, "c.md");
        d.drag(c.center(), pos2(a.center().x, a.top() + 2.0));
        settle(&mut d);
        assert!(row(&mut d, "c.md").top() < row(&mut d, "a.pine").top());
        let saved = d.app.store.value("editor_order").unwrap_or_default();
        assert!(saved.contains("c.md"), "{saved}");
        // Shift picks a run, Ctrl takes one out; the picked move together.
        let p = row(&mut d, "a.pine").center();
        d.click(p);
        d.mods = Modifiers::SHIFT;
        let p = row(&mut d, "data.csv").center();
        d.click(p);
        d.mods = Modifiers::NONE;
        assert_eq!(d.app.editor.picked, ["a.pine", "b.pine", "data.csv"]);
        d.mods = Modifiers::COMMAND;
        let p = row(&mut d, "b.pine").center();
        d.click(p);
        d.mods = Modifiers::NONE;
        assert_eq!(d.app.editor.picked, ["a.pine", "data.csv"]);
        let (a, b) = (row(&mut d, "a.pine").center(), row(&mut d, "dir").center());
        d.drag(a, b);
        settle(&mut d);
        assert!(
            root.join("dir/a.pine").exists() && root.join("dir/data.csv").exists(),
            "{}",
            d.app.editor.status
        );
        assert!(root.join("b.pine").exists());
        // A file dropped on the code opens there.
        let code = d.text_rect("Explorer").map(|r| r.right()).unwrap_or(300.0) + 300.0;
        let n = row(&mut d, "notes.txt");
        d.drag(n.center(), pos2(code, n.center().y));
        settle(&mut d);
        assert_eq!(d.app.editor.doc().map(|x| x.key.as_str()), Some("notes.txt"));
        // A closed Outline stays closed, also when the workspace is read
        // again.
        let p = row(&mut d, "Outline").center();
        d.click(p);
        settle(&mut d);
        assert!(!d.app.editor.outline_open);
        d.app.editor.outline_read = false;
        settle(&mut d);
        assert!(!d.app.editor.outline_open);
        // An untitled script renamed to .md becomes a Markdown file.
        d.app.new_script(Lang::Pine, NewKind::Indicator);
        let from = d.app.editor.doc().unwrap().key.clone();
        d.app.editor.renaming = None;
        d.app.rename_path(&from, "todo.md");
        let doc = d.app.editor.doc().unwrap();
        assert_eq!(
            (doc.key.as_str(), doc.lang, doc.kind),
            ("todo.md", Lang::Markdown, None)
        );
    }

    /// Held near the bottom of a long list, a dragged row scrolls it on.
    #[test]
    fn a_held_row_scrolls_the_explorer() {
        let mut d = crate::drive::Driver::new("editor-autoscroll");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        for k in 0..60 {
            std::fs::write(root.join(format!("f{k:02}.pine")), "").unwrap();
        }
        d.app.editor.scripts_open = true;
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        d.app.layout.panel_h = 360.0;
        for _ in 0..20 {
            d.frame(vec![]);
        }
        let first = d.text_rect("f01.pine").expect("f01's row");
        let outline = d.text_rect("Outline").expect("the outline's head");
        d.move_to(first.center());
        d.frame(vec![crate::drive::Driver::button(first.center(), true)]);
        let low = pos2(first.center().x, outline.top() - 6.0);
        for k in 1..=40 {
            let p = first.center() + (low - first.center()) * (k as f32 / 40.0).min(1.0);
            d.frame(vec![egui::Event::PointerMoved(p)]);
        }
        // Held there a while.
        for _ in 0..30 {
            d.frame(vec![egui::Event::PointerMoved(low)]);
        }
        // Another row: the chip by the pointer carries the held one's name.
        let moved = d.text_rect("f03.pine").map(|r| r.top());
        d.frame(vec![crate::drive::Driver::button(low, false)]);
        let was = first.top() + 2.0 * ROW;
        assert!(moved.is_none_or(|y| y < was - 40.0), "{moved:?} vs {was}");
    }

    /// A new script starts empty, its watermark saying what it was made as,
    /// in the language picked.
    #[test]
    fn new_scripts_start_empty() {
        let mut d = crate::drive::Driver::new("editor-new-empty");
        for (lang, kind) in [
            (Lang::Pine, NewKind::Indicator),
            (Lang::Luau, NewKind::Strategy),
            (Lang::Pine, NewKind::Library),
        ] {
            d.app.new_script(lang, kind);
            let doc = d.app.editor.doc().expect("it opens");
            assert!(doc.key.ends_with(lang.ext()), "{}", doc.key);
            assert_eq!((doc.text.as_str(), doc.kind), ("", Some(kind)));
            let on_disk = std::fs::read_to_string(d.app.scripts_dir().join(&doc.key)).unwrap();
            assert_eq!(on_disk, "");
        }
    }

    /// "Add this library" makes the file the import looks for and opens it;
    /// once its code is pasted in, the script finds it.
    #[test]
    fn adding_a_missing_library() {
        let mut d = crate::drive::Driver::new("editor-add-library");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        let script = "//@version=6\nindicator(\"T\")\nimport jd/Kernels/2 as k\nplot(k.half(close))";
        let compile = |root: &std::path::Path| {
            let env = opentern_pine::Env {
                libraries: crate::pine_host::libraries_in(root),
                ..Default::default()
            };
            opentern_pine::compile(script, "t.pine", env).map(|_| ())
        };
        let err = compile(&root).unwrap_err().to_string();
        let path = opentern_pine::libs::missing_library(&err).expect("it names the library");
        d.app.add_library(&path);
        let file = "libraries/jd/Kernels-2.pine";
        assert_eq!(std::fs::read_to_string(root.join(file)).unwrap(), "");
        assert_eq!(d.app.editor.doc().map(|x| x.key.as_str()), Some(file));
        assert!(compile(&root).is_err(), "an empty file isn't the library yet");
        std::fs::write(
            root.join(file),
            "//@version=6\nlibrary(\"Kernels\")\nexport half(float x) => x / 2",
        )
        .unwrap();
        compile(&root).unwrap();
    }

    #[test]
    fn highlighting_keeps_every_character() {
        let t = crate::theme::Theme::by_name("Tern Dark");
        for (src, lang) in [
            (PYTHON_TEMPLATE, Lang::Python),
            (PINE_TEMPLATE, Lang::Pine),
            (LUAU_TEMPLATE, Lang::Luau),
            (JS_TEMPLATE, Lang::Js),
            (TS_TEMPLATE, Lang::Ts),
        ] {
            let job = highlight(src, lang, &t, FontId::monospace(13.0));
            assert_eq!(job.text, src);
            assert!(job.sections.len() > 10);
        }
    }

    /// Issue #111: dragging a selection past the bottom of the code keeps
    /// scrolling, and the selection with it, while the button is held.
    #[test]
    fn selecting_past_the_edge_scrolls() {
        let mut d = crate::drive::Driver::new("editor-drag-autoscroll");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        let code: String = (0..300).map(|i| format!("v{i} = {i}\n")).collect();
        std::fs::write(root.join("long.pine"), code).unwrap();
        d.app.open_in_editor("long.pine");
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        d.app.layout.panel_h = 420.0;
        for _ in 0..60 {
            d.frame(vec![]);
        }
        // Press in line 12's text, then hold the button below the code.
        // The gutter's "12": the editor is the lowest thing on screen.
        let num = d
            .text_rects("12")
            .into_iter()
            .max_by(|a, b| a.top().total_cmp(&b.top()))
            .expect("line 12 shows");
        let from = egui::pos2(num.right() + 60.0, num.center().y);
        let below = egui::pos2(from.x, d.screen.y - 2.0);
        d.move_to(from);
        d.frame(vec![crate::drive::Driver::button(from, true)]);
        d.frame(vec![egui::Event::PointerMoved(below)]);
        for _ in 0..180 {
            d.frame(vec![]);
        }
        let id = egui::Id::new(("code", "long.pine"));
        let state = egui::TextEdit::load_state(&d.ctx, id).expect("the code has a cursor");
        let range = state.cursor.char_range().expect("a selection");
        let text = &d.app.editor.docs[0].text;
        let line = |i: usize| text.chars().take(i).filter(|c| *c == '\n').count();
        let (a, b) = (line(range.secondary.index.0), line(range.primary.index.0));
        assert_eq!(a, 11, "it starts where pressed");
        assert!(b > 80, "the selection followed the scroll: to line {}", b + 1);
        d.frame(vec![crate::drive::Driver::button(below, false)]);
    }

    /// Issue #132: an error in Problems has a copy button that copies all of
    /// it, and a long one wraps short of the button.
    #[test]
    fn a_problem_can_be_copied() {
        let mut d = crate::drive::Driver::new("copy-problem");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        let src = "//@version=6\nindicator(\"T\")\nimport someone/Missing/1 as PCtime\nplot(close)\n";
        std::fs::write(root.join("a.pine"), src).unwrap();
        d.app.open_in_editor("a.pine");
        d.app.run_script();
        let err = d.app.script_error("a.pine").unwrap().trim().to_string();
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        d.app.layout.panel_h = 420.0;
        for _ in 0..60 {
            d.frame(vec![]);
        }
        let text = d
            .all_texts()
            .into_iter()
            .find(|(s, _)| s.starts_with(&err) && s.contains("a.pine"))
            .expect("the error in Problems")
            .1;
        let copy = d
            .text_rects(ph::COPY)
            .into_iter()
            .find(|c| c.left() >= text.right() && (text.top() - 6.0..text.bottom() + 6.0).contains(&c.center().y))
            .expect("a copy button beside the error");
        d.click(copy.center());
        d.frame(vec![]);
        assert_eq!(d.copied.as_deref(), Some(err.as_str()));
    }

    /// Issue #129: Run with an edit that can't be written says so, and the
    /// chart isn't updated; once it can be, Run goes through.
    #[test]
    fn run_stops_when_the_script_cant_be_saved() {
        let mut d = crate::drive::Driver::new("run-unsaved");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        let file = root.join("sub/a.pine");
        std::fs::write(&file, PINE_TEMPLATE).unwrap();
        d.app.open_in_editor("sub/a.pine");
        // Its folder is gone: writing fails, on every system.
        let away = root.join("away");
        for on_chart in [false, true] {
            let edit = format!("{PINE_TEMPLATE}\n// {on_chart}\n");
            let a = d.app.editor.active;
            d.app.editor.docs[a].text = edit.clone().into();
            std::fs::rename(root.join("sub"), &away).unwrap();
            d.app.run_script();
            assert!(
                d.app.editor.status.starts_with("Couldn't save"),
                "{}",
                d.app.editor.status
            );
            assert!(d.app.editor.docs[a].dirty() && d.app.editor.docs[a].text == edit);
            assert_eq!(d.app.scripts.len(), on_chart as usize, "nothing added");
            std::fs::rename(&away, root.join("sub")).unwrap();
            d.app.run_script();
            assert!(!d.app.editor.docs[a].dirty());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), edit);
            assert_eq!(d.app.scripts.len(), 1);
        }
    }

    /// The Editor open on these files, the last one up.
    pub(super) fn editor_with(name: &str, files: &[(&str, &str)]) -> crate::drive::Driver {
        let mut d = crate::drive::Driver::new(name);
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        for (f, text) in files {
            std::fs::write(root.join(f), text).unwrap();
            d.app.open_in_editor(f);
        }
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        d.app.layout.panel_h = 400.0;
        frames(&mut d, 60);
        d
    }

    pub(super) fn frames(d: &mut crate::drive::Driver, n: usize) {
        for _ in 0..n {
            d.frame(vec![]);
        }
    }

    pub(super) fn typed(d: &mut crate::drive::Driver, text: &str) {
        for c in text.chars() {
            d.frame(vec![egui::Event::Text(c.to_string())]);
        }
        d.frame(vec![]);
    }

    /// A field of the Find in front.
    pub(super) fn field(d: &crate::drive::Driver, f: find::Field) -> Id {
        d.app.editor.find().expect("a file").id(f)
    }

    pub(super) fn press(d: &mut crate::drive::Driver, label: &str) {
        let r = d.text_rect(label).unwrap_or_else(|| panic!("{label}"));
        d.click(r.center());
        frames(d, 2);
    }

    /// Ctrl W closes the Editor's files while the last click was there, and
    /// the workspace after one anywhere else.
    #[test]
    fn ctrl_w_goes_where_the_last_click_was() {
        let mut d = editor_with(
            "editor-ctrl-w",
            &[("a.txt", "one\n"), ("b.txt", "one\n"), ("c.txt", "one\n")],
        );
        let root = d.app.scripts_dir();
        for _ in 0..2 {
            d.app.new_workspace();
        }
        d.app.modal = None;
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        d.app.layout.panel_h = 300.0;
        frames(&mut d, 60);
        let spaces = d.app.ws.list.len();
        assert!(spaces > 2);
        let w = |d: &mut crate::drive::Driver| {
            d.key(Key::W, Modifiers::COMMAND);
            d.frame(vec![]);
            (d.app.editor.docs.len(), d.app.ws.list.len())
        };
        let open = d.app.editor.docs.len();
        assert!(open >= 3, "{open}");
        let panel = d.app.panel_rect.unwrap();
        // One with changes asks; Esc keeps it, and Enter saves it.
        d.click(panel.center());
        typed(&mut d, "x");
        assert_eq!(w(&mut d), (open, spaces));
        assert!(d.app.editor.closing.is_some());
        d.key(Key::Escape, Modifiers::NONE);
        assert!(d.app.editor.closing.is_none() && d.app.editor.doc().unwrap().dirty());
        let file = d.app.editor.doc().unwrap().key.clone();
        w(&mut d);
        d.key(Key::Enter, Modifiers::NONE);
        assert_eq!(d.app.editor.docs.len(), open - 1);
        assert!(std::fs::read_to_string(root.join(&file)).unwrap().contains('x'));
        // "Don't save" drops what was typed.
        typed(&mut d, "lost");
        let file = d.app.editor.doc().unwrap().key.clone();
        w(&mut d);
        press(&mut d, "Don't save");
        assert_eq!(d.app.editor.docs.len(), open - 2);
        assert!(!std::fs::read_to_string(root.join(&file)).unwrap().contains("lost"));
        // On through the rest, with nothing focused too, and never on to
        // the workspaces.
        d.ctx.memory_mut(|m| m.stop_text_input());
        for k in 3..=open + 1 {
            assert_eq!(w(&mut d), (open.saturating_sub(k), spaces));
        }
        // After a click on the chart, or on the panel's own tabs, it's the
        // workspace's, and the text lets go of the cursor.
        for at in [
            pos2(panel.center().x, panel.top() - 120.0),
            pos2(panel.center().x, panel.top() - 12.0),
        ] {
            let was = d.app.ws.list.len();
            d.app.open_in_editor("a.txt");
            d.app.layout.tab = Some(crate::shell::Tab::Editor);
            frames(&mut d, 30);
            d.click(panel.center());
            assert!(d.app.editor.home);
            d.click(at);
            assert!(!d.app.editor.home);
            assert_eq!(w(&mut d).1, was - 1);
        }
        assert!(root.join("a.txt").exists());
    }

    /// Ctrl T asks which kind of file, or makes the one set; on the chart
    /// it's a new workspace.
    #[test]
    fn ctrl_t_makes_a_file() {
        let mut d = editor_with("editor-ctrl-t", &[("a.txt", "one\n")]);
        let spaces = d.app.ws.list.len();
        let at = d.app.panel_rect.unwrap().center();
        d.click(at);
        d.key(Key::T, Modifiers::COMMAND);
        assert_eq!(d.app.editor.new_pick, Some(0));
        d.key(Key::ArrowDown, Modifiers::NONE);
        d.key(Key::ArrowDown, Modifiers::NONE);
        d.key(Key::Enter, Modifiers::NONE);
        assert_eq!(d.app.editor.doc().unwrap().key, "Untitled.csv");
        // The kind picked last is lit next time; Esc makes nothing.
        d.key(Key::T, Modifiers::COMMAND);
        assert_eq!(d.app.editor.new_pick, Some(2));
        d.key(Key::Escape, Modifiers::NONE);
        assert_eq!((d.app.editor.new_pick, d.app.editor.docs.len()), (None, 2));
        // A kind set: made at once, ready to type in.
        d.app.store.set_value(ask::NEW_FILE, ".md").unwrap();
        d.app.read_editor_settings();
        d.key(Key::T, Modifiers::COMMAND);
        frames(&mut d, 2);
        typed(&mut d, "hi");
        let doc = d.app.editor.doc().unwrap();
        assert_eq!((doc.key.as_str(), doc.text.as_str()), ("Untitled.md", "hi"));
        assert_eq!(d.app.ws.list.len(), spaces);
    }

    #[test]
    fn undo_redo_and_save_have_buttons_and_keys() {
        use crate::icons::ph;
        let mut d = editor_with("editor-undo", &[("a.md", "# A\n")]);
        let at = d.app.panel_rect.unwrap().center();
        d.click(at);
        let text = |d: &crate::drive::Driver| d.app.editor.doc().unwrap().text.clone();
        typed(&mut d, "one two");
        assert_eq!(text(&d), "# A\none two");
        d.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(text(&d), "# A\none ");
        d.key(Key::Y, Modifiers::COMMAND);
        assert_eq!(text(&d), "# A\none two");
        d.key(Key::Z, Modifiers::COMMAND);
        d.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
        assert_eq!(text(&d), "# A\none two");
        // By the buttons, the same (the top bar's are further up).
        let low = |d: &mut crate::drive::Driver, icon: &str| {
            let top = d.app.panel_rect.unwrap().top();
            let r = d.text_rects(icon).into_iter().find(|r| r.top() > top).unwrap();
            d.click(r.center());
        };
        low(&mut d, ph::ARROW_U_UP_LEFT);
        assert_eq!(text(&d), "# A\none ");
        low(&mut d, ph::ARROW_U_UP_RIGHT);
        assert_eq!(text(&d), "# A\none two");
        assert!(d.app.editor.doc().unwrap().dirty());
        low(&mut d, ph::FLOPPY_DISK);
        assert!(!d.app.editor.doc().unwrap().dirty());
    }

    #[test]
    fn files_save_themselves_when_asked_to() {
        let mut d = editor_with("editor-autosave", &[("a.txt", "one\n")]);
        let file = d.app.scripts_dir().join("a.txt");
        let on_disk = || std::fs::read_to_string(&file).unwrap();
        let at = d.app.panel_rect.unwrap().center();
        d.click(at);
        typed(&mut d, "x");
        frames(&mut d, 90);
        assert_eq!(on_disk(), "one\n", "off, it waits for Save");
        d.app.editor.autosave = true;
        frames(&mut d, 2);
        assert_eq!(on_disk(), "one\nx");
        typed(&mut d, "y");
        assert_eq!(on_disk(), "one\nx", "not at every letter");
        frames(&mut d, 90);
        assert_eq!(on_disk(), "one\nxy");
        // Changed elsewhere meanwhile: it isn't written over.
        typed(&mut d, "z");
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&file, "theirs").unwrap();
        frames(&mut d, 90);
        assert_eq!(on_disk(), "theirs");
        // Nor by Save, until it's asked again.
        d.app.editor.autosave = false;
        assert!(!d.app.save_script());
        assert!(
            d.app.editor.status.contains("changed outside"),
            "{}",
            d.app.editor.status
        );
        assert_eq!(on_disk(), "theirs");
        assert!(d.app.save_script());
        assert_eq!(on_disk(), "one\nxyz");
    }

    /// Closing Opentern with unsaved files: it stays, and asks.
    #[test]
    fn leaving_asks_about_unsaved_files() {
        let mut d = editor_with("editor-leaving", &[("a.txt", "one\n")]);
        let file = d.app.scripts_dir().join("a.txt");
        let close = |d: &mut crate::drive::Driver| {
            let mut raw = egui::RawInput {
                screen_rect: Some(d.ctx.content_rect()),
                time: Some(d.ctx.input(|i| i.time)),
                ..Default::default()
            };
            let root = raw.viewports.entry(egui::ViewportId::ROOT).or_default();
            root.events.push(egui::ViewportEvent::Close);
            let app = &mut d.app;
            let mut out = d.ctx.run_ui(raw, |ui| {
                app.run_logic(ui.ctx());
                app.frame(ui);
            });
            out.textures_delta.clear();
            let sent = &out.viewport_output[&egui::ViewportId::ROOT].commands;
            !sent.contains(&egui::ViewportCommand::CancelClose)
        };
        assert!(close(&mut d), "nothing unsaved: it closes");
        let at = d.app.panel_rect.unwrap().center();
        d.click(at);
        typed(&mut d, "x");
        assert!(!close(&mut d));
        frames(&mut d, 3);
        // Cancel: still here, and it asks again.
        press(&mut d, "Cancel");
        assert!(!d.app.asks_to_leave());
        assert!(!close(&mut d));
        frames(&mut d, 3);
        d.key(Key::Enter, Modifiers::NONE);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\nx");
        assert!(close(&mut d));
    }

    /// Several unsaved: one answer saves them all.
    #[test]
    fn leaving_saves_every_unsaved_file() {
        let mut d = editor_with(
            "editor-leaving-all",
            &[("a.txt", "one\n"), ("b.txt", "two\n"), ("c.txt", "3\n")],
        );
        for doc in &mut d.app.editor.docs[..2] {
            doc.text.push('x');
        }
        d.app.editor.closing = Some(ask::Closing::App);
        frames(&mut d, 3);
        assert!(d.text_rect("Save changes to 2 files?").is_some());
        press(&mut d, "Save all");
        let read = |f: &str| std::fs::read_to_string(d.app.scripts_dir().join(f)).unwrap();
        assert_eq!((read("a.txt"), read("b.txt")), ("one\nx".into(), "two\nx".into()));
        assert!(d.app.editor.leaving && d.app.editor.docs.iter().all(|d| !d.dirty()));
    }

    /// A script that doesn't compile isn't added: no row on the chart, the
    /// Editor is on the line with the error, and it goes on once fixed.
    #[test]
    fn a_broken_script_opens_instead_of_being_added() {
        let bad = "//@version=6\nindicator(\"Bad\")\nx = nope(1)\nplot(x)\n";
        let mut d = editor_with("editor-broken", &[("bad.pine", bad), ("lib.pine", "library(\"L\")\n")]);
        d.app.close_doc(1);
        d.app.close_doc(0);
        d.app.layout.tab = None;
        let had = d.app.chart.studies.len();
        let entry = |f: &str| crate::dialogs::Entry::Script {
            file: f.into(),
            name: f.into(),
            strategy: false,
            bundled: None,
        };
        assert!(
            crate::dialogs::add_entry(&mut d.app, entry("bad.pine")),
            "the dialog closes"
        );
        assert!(d.app.scripts.is_empty() && d.app.chart.studies.len() == had);
        assert_eq!(d.app.layout.tab, Some(crate::shell::Tab::Editor));
        assert_eq!(d.app.editor.doc().unwrap().jump, Some(2));
        frames(&mut d, 3);
        assert_eq!(d.app.editor.doc().unwrap().caret.0, 3);
        assert!(d.app.script_error("bad.pine").unwrap().contains("nope"));
        // Run says so again, and adds nothing.
        d.app.run_script();
        assert!(d.app.scripts.is_empty() && d.app.chart.studies.len() == had);
        assert!(d.app.editor.status.contains("wasn't added"), "{}", d.app.editor.status);
        // Fixed: the error goes with the save, and Run adds it.
        d.app.editor.docs[0].text = bad.replace("nope(1)", "close").into();
        assert!(d.app.save_script());
        assert_eq!(d.app.script_error("bad.pine"), None);
        d.app.run_script();
        assert_eq!((d.app.scripts.len(), d.app.chart.studies.len()), (1, had + 1));
        // Broken after that, it keeps its last good version.
        d.app.editor.docs[0].text = bad.into();
        d.app.run_script();
        assert_eq!((d.app.scripts.len(), d.app.chart.studies.len()), (1, had + 1));
        assert!(d.app.script_error("bad.pine").is_some());
        // A library isn't added either.
        assert!(crate::dialogs::add_entry(&mut d.app, entry("lib.pine")));
        assert_eq!(d.app.scripts.len(), 1);
    }

    /// Ctrl Shift T opens closed files again, the last one first; pins go to
    /// the top and follow a rename.
    #[test]
    fn closed_files_reopen_and_files_pin() {
        let mut d = editor_with("editor-reopen", &[("a.txt", "1\n"), ("b.txt", "2\n"), ("c.txt", "3\n")]);
        let at = d.app.panel_rect.unwrap().center();
        d.click(at);
        let spaces = d.app.ws.list.len();
        d.key(Key::W, Modifiers::COMMAND);
        d.key(Key::W, Modifiers::COMMAND);
        assert_eq!(d.app.editor.docs.len(), 1);
        // One renamed and one deleted meanwhile.
        d.app.rename_path("b.txt", "z.txt");
        let again = Modifiers::COMMAND | Modifiers::SHIFT;
        d.key(Key::T, again);
        assert_eq!(d.app.editor.doc().unwrap().key, "z.txt");
        assert!(d.app.editor.new_pick.is_none());
        d.key(Key::W, Modifiers::COMMAND);
        std::fs::remove_file(d.app.scripts_dir().join("z.txt")).unwrap();
        d.key(Key::T, again);
        assert_eq!(d.app.editor.doc().unwrap().key, "c.txt");
        d.key(Key::T, again);
        assert_eq!((d.app.editor.docs.len(), d.app.ws.list.len()), (2, spaces));

        assert!(d.text_rect("Pinned").is_none());
        let menu = d
            .text_rects("c.txt")
            .into_iter()
            .min_by_key(|r| r.left() as i32)
            .unwrap();
        d.right_click(menu.center());
        frames(&mut d, 3);
        press(&mut d, "Pin");
        assert_eq!(*d.app.pins(), ["c.txt"]);
        frames(&mut d, 3);
        let (top, files) = (d.text_rect("Pinned").unwrap(), d.text_rect("Files").unwrap());
        let row = d
            .text_rects("c.txt")
            .into_iter()
            .min_by_key(|r| r.left() as i32)
            .unwrap();
        assert!(top.bottom() < row.top() && row.bottom() < files.top());
        // Still in its folder too, below.
        let mut rows = d.text_rects("c.txt");
        rows.retain(|r| (r.left() - row.left()).abs() < 1.0);
        assert!(rows.iter().any(|r| r.top() > files.bottom()), "{rows:?}");
        // Renamed from either, one field opens, where it was asked for.
        for own in [false, true] {
            let at = rows
                .iter()
                .find(|r| (r.top() > files.bottom()) == own)
                .unwrap()
                .center();
            d.right_click(at);
            frames(&mut d, 3);
            assert!(d.text_rect("Unpin").is_some());
            press(&mut d, "Rename");
            frames(&mut d, 3);
            assert_eq!(d.app.editor.rename_pin, !own);
            assert!(d.app.editor.renaming.is_some());
            d.key(Key::Escape, Modifiers::NONE);
            frames(&mut d, 3);
        }
        d.app.rename_path("c.txt", "notes.txt");
        // Kept in the workspace.
        d.app.editor.pins = None;
        assert_eq!(*d.app.pins(), ["notes.txt"]);
        d.app.delete_script("notes.txt");
        assert!(d.app.pins().is_empty());
    }

    /// A pair of brackets has one colour, the next pair in has another, and
    /// one that closes nothing is red; text in quotes doesn't count.
    #[test]
    fn brackets_are_coloured_in_pairs() {
        let t = Theme::by_name("Tern Dark");
        let c = code_colors(&t);
        let job = highlight("f(a[1], \")\") }", Lang::Pine, &t, FontId::monospace(12.0));
        let of = |ch: &str| {
            let s = job
                .sections
                .iter()
                .filter(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0] == ch);
            s.map(|s| s.format.color).collect::<Vec<_>>()
        };
        assert_eq!((of("("), of(")")), (vec![c.brackets[0]], vec![c.brackets[0]]));
        assert_eq!((of("["), of("]")), (vec![c.brackets[1]], vec![c.brackets[1]]));
        assert_eq!(of("}"), [c.stray]);
    }

    /// The agent's notes and data type themselves in, whatever tool wrote
    /// them, and end as they are on disk.
    #[test]
    fn the_agent_types_every_kind_of_file() {
        use serde_json::json;
        let mut d = editor_with("editor-agent-types", &[("a.txt", "one\n")]);
        d.app.agent_anim = true;
        d.app.claude.set_chat(0, crate::claude::Agent::Codex, "gpt-6.1-terra");
        let root = d.app.scripts_dir();
        let big: String = (0..4000).map(|i| format!("{i},{}\n", i * 2)).collect();
        for (k, (tool, input, file, text)) in [
            (
                "Write",
                json!({"file_path": root.join("n.md")}),
                "n.md",
                "# Plan\n\n- **one**\n| a | b |\n|-|-|\n| 1 | 2 |\n",
            ),
            ("Bash", json!({"command": "…"}), "d.csv", "a,b\n1,2\n"),
            (
                "mcp__opentern__export",
                json!({"file": "big.csv"}),
                "big.csv",
                big.as_str(),
            ),
            (
                "Bash",
                json!({"command": "…"}),
                "a.txt",
                "one\nand then a longer second line of it\n",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let id = format!("t{k}");
            d.app.typing_call(0, &id, tool, &input);
            std::thread::sleep(std::time::Duration::from_millis(20));
            std::fs::write(root.join(file), text).unwrap();
            d.app.typing_answer(0, &id, false);
            let now = d.app.typing.now.as_ref().map(|t| t.file.clone());
            assert_eq!(now.as_deref(), Some(file), "{tool}");
            assert_eq!(d.app.editor.doc().unwrap().key, file);
            frames(&mut d, 4);
            assert!(
                d.all_texts().iter().any(|(t, _)| t == "Terra"),
                "{file}: its model's name"
            );
            frames(&mut d, 300);
            assert!(d.app.typing.now.is_none(), "{file}");
            let doc = d.app.editor.doc().unwrap();
            assert!(doc.text == text && !doc.dirty(), "{file}");
        }
        // Two at once play one after the other; the user's own save in
        // between isn't the agent's.
        d.app.typing_call(0, "two", "Bash", &json!({}));
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(root.join("p.md"), "p").unwrap();
        std::fs::write(root.join("q.md"), "q").unwrap();
        d.app.open_in_editor("a.txt");
        d.app.editor.docs[0].text.push('!');
        d.app.editor.active = 0;
        d.app.save_script();
        d.app.typing_answer(0, "two", false);
        assert!(d.app.typing.now.is_some());
        frames(&mut d, 200);
        let keys: Vec<&str> = d.app.editor.docs.iter().map(|x| x.key.as_str()).collect();
        assert!(keys.contains(&"p.md") && keys.contains(&"q.md"), "{keys:?}");
        assert!(d.app.typing.now.is_none());
    }

    /// Typing a name opens completions under the cursor; Enter takes one
    /// (a function with its bracket), Esc closes them, and they stay shut
    /// in a comment.
    #[test]
    fn completions_open_as_you_type() {
        use egui::{Event, Key, Modifiers};
        let mut d = crate::drive::Driver::new("editor-complete");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("c.pine"), "//@version=6\nindicator(\"c\")\nfastLen = 9\n").unwrap();
        d.app.open_in_editor("c.pine");
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        d.app.layout.panel_h = 420.0;
        for _ in 0..60 {
            d.frame(vec![]);
        }
        // Into the code, at its end.
        let id = egui::Id::new(("code", "c.pine"));
        let end = d.app.editor.docs[0].text.chars().count();
        let mut state = egui::TextEdit::load_state(&d.ctx, id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(end))));
        state.store(&d.ctx, id);
        d.ctx.memory_mut(|m| m.request_focus(id));
        d.frame(vec![]);
        assert!(d.ctx.memory(|m| m.has_focus(id)), "the code has the keyboard");
        for ch in ["p", "l", "o", "t", "(", "t", "a", ".", "s", "m"] {
            d.frame(vec![Event::Text(ch.into())]);
        }
        let (_, p) = d.app.editor.complete.clone().expect("completions are open");
        assert_eq!(p.items[0].label, "ta.sma");
        assert!(
            d.all_texts().iter().any(|(t, _)| t.starts_with("ta.sma(source")),
            "they show, with the parameters"
        );
        d.key(Key::Enter, Modifiers::NONE);
        assert!(d.app.editor.complete.is_none());
        let text = d.app.editor.docs[0].text.clone();
        assert!(text.ends_with("plot(ta.sma()"), "{text:?}");
        // The cursor sits inside the bracket: typing goes there.
        d.frame(vec![Event::Text("c".into())]);
        d.frame(vec![Event::Text("l".into())]);
        let text = d.app.editor.docs[0].text.clone();
        assert!(text.ends_with("plot(ta.sma(cl)"), "{text:?}");
        // The file's own names come first; Esc closes the list.
        assert!(d.app.editor.complete.is_some());
        d.key(Key::Escape, Modifiers::NONE);
        assert!(d.app.editor.complete.is_none());
        d.key(Key::Enter, Modifiers::NONE);
        for ch in ["f", "a"] {
            d.frame(vec![Event::Text(ch.into())]);
        }
        assert!(d.ctx.memory(|m| m.has_focus(id)), "Esc closed the list, not the editor");
        let (_, p) = d.app.editor.complete.clone().expect("open again");
        assert_eq!(p.items[0].label, "fastLen");
        // Nothing in a comment.
        d.key(Key::Escape, Modifiers::NONE);
        d.key(Key::Enter, Modifiers::NONE);
        for ch in ["/", "/", " ", "t", "a"] {
            d.frame(vec![Event::Text(ch.into())]);
        }
        assert!(d.app.editor.complete.is_none());
    }
}
