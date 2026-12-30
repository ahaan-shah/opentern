//! Keyboard shortcuts that can be changed (Settings → Keyboard shortcuts):
//! the actions, their default chords (TradingView's, plus Opentern's own)
//! and the user's changes. The changes are kept in the workspace
//! (`shortcuts` in settings, `{"<action>": "Alt T" | ""}`), read once at
//! launch; frames only look them up.
//!
//! Keys that belong to typing or to a place stay as they are and aren't
//! actions here: typing to search, a number for the interval, "/", the
//! arrows, Delete, Esc, Shift-drag to measure and the agent panel's keys.
//!
//! An action can have a mouse button as well (`Click`: middle, back or
//! forward, modifiers or not), kept beside its keys as `mouse:<action>`. It
//! works on the chart, as a middle-click closes tabs elsewhere.
//!
//! The Editor's (`Ed`) are changed here too, but they're a world of their
//! own: they work in the Editor only, so they share keys with the app's
//! without a clash (Ctrl W closes a file there, a workspace elsewhere), and
//! `Keymap::action` never gives them. The Editor takes them (`Keymap::pressed`).

use crate::chart::draw::{Shows, Tool};
use crate::i18n::nt;
use egui::{Key, Modifiers, PointerButton};
use opentern_core::Store;
use std::collections::HashMap;

/// Where the changes are kept.
const STORE_KEY: &str = "shortcuts";

/// Something a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Alert,
    ResetView,
    /// The calendar beside the date ranges.
    GoToDate,
    /// The bar replay's, only while one runs (else the arrows pan).
    ReplayPlay,
    ReplayBack,
    ReplayForward,
    Snapshot,
    Watch,
    Overview,
    FullScreen,
    Undo,
    Redo,
    HideDrawings,
    LogScale,
    PercentScale,
    AutoScale,
    InvertScale,
    /// Workspaces (the row above the top bar), as a browser's tabs.
    NextWorkspace,
    PrevWorkspace,
    NewWorkspace,
    /// The desks (`desk/`): the next and previous one, and this one into a
    /// window of its own.
    NextDesk,
    PrevDesk,
    DeskWindow,
    CloseWorkspace,
    ReopenWorkspace,
    /// Workspace 1 to 9.
    Workspace(u8),
    /// The next or previous saved layout (the top bar's layout menu).
    NextLayout,
    PrevLayout,
    /// A multi-chart layout: the chart left, right, above or below the
    /// active one, and the active one alone (and back).
    ChartLeft,
    ChartRight,
    ChartUp,
    ChartDown,
    MaximizeChart,
    /// The magnet on or off (no keys by default, as on TradingView).
    Magnet,
    /// The intervals the selected drawings show on, as in the eye's panel
    /// (no keys by default).
    Show(Shows),
    /// A second one of the selected drawings, beside them.
    Duplicate,
    /// Picks a drawing tool.
    Tool(Tool),
    /// A key held while drawing (`Keymap::hold`); listed on the sheet,
    /// never a chord.
    Hold(Hold),
    /// One of the Editor's.
    Editor(Ed),
}

/// What the Editor's shortcuts do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ed {
    Run,
    Save,
    Close,
    Files,
    Hidden,
    Find,
    Replace,
    Next,
    Previous,
    Line,
    Comment,
    AddComment,
    Uncomment,
    Suggest,
    Bold,
    Italic,
    New,
    Reopen,
    Undo,
    Redo,
}

impl Ed {
    pub const ALL: [Ed; 20] = [
        Ed::Run,
        Ed::New,
        Ed::Save,
        Ed::Close,
        Ed::Reopen,
        Ed::Undo,
        Ed::Redo,
        Ed::Files,
        Ed::Hidden,
        Ed::Find,
        Ed::Replace,
        Ed::Next,
        Ed::Previous,
        Ed::Line,
        Ed::Comment,
        Ed::AddComment,
        Ed::Uncomment,
        Ed::Suggest,
        Ed::Bold,
        Ed::Italic,
    ];

    fn name(self) -> &'static str {
        match self {
            Ed::Run => nt!("Run the script"),
            Ed::Save => nt!("Save"),
            Ed::Close => nt!("Close the file"),
            Ed::New => nt!("New file"),
            Ed::Reopen => nt!("Reopen the closed file"),
            Ed::Undo => nt!("Undo"),
            Ed::Redo => nt!("Redo"),
            Ed::Files => nt!("Show or hide the files"),
            Ed::Hidden => nt!("Show or hide hidden files"),
            Ed::Find => nt!("Find"),
            Ed::Replace => nt!("Replace"),
            Ed::Next => nt!("Next match"),
            Ed::Previous => nt!("Previous match"),
            Ed::Line => nt!("Go to line"),
            Ed::Comment => nt!("Comment or uncomment"),
            Ed::AddComment => nt!("Comment lines"),
            Ed::Uncomment => nt!("Uncomment lines"),
            Ed::Suggest => nt!("Suggestions"),
            Ed::Bold => nt!("Bold in a note"),
            Ed::Italic => nt!("Italic in a note"),
        }
    }

    fn default_chord(self) -> &'static str {
        let mac = cfg!(target_os = "macos");
        match self {
            Ed::Run => "Ctrl Enter",
            Ed::Save => "Ctrl S",
            Ed::Close => "Ctrl W",
            Ed::New => "Ctrl T",
            Ed::Reopen => "Ctrl Shift T",
            Ed::Undo => "Ctrl Z",
            Ed::Redo => "Ctrl Y",
            Ed::Files | Ed::Bold => "Ctrl B",
            Ed::Find => "Ctrl F",
            // Cmd H hides the window on macOS, Cmd G is Find next and Cmd
            // Space is Spotlight.
            Ed::Replace if mac => "Ctrl Alt F",
            Ed::Replace => "Ctrl H",
            // Only while the explorer has the keyboard.
            Ed::Hidden => "Control H",
            Ed::Next => "F3",
            Ed::Previous => "Shift F3",
            Ed::Line => "Control G",
            Ed::Comment => "Ctrl Slash",
            Ed::AddComment => "Ctrl K Ctrl C",
            Ed::Uncomment => "Ctrl K Ctrl U",
            Ed::Suggest => "Control Space",
            Ed::Italic => "Ctrl I",
        }
    }

    /// Whether the two can't share keys: in a note Ctrl B is bold and
    /// elsewhere it's the files, and code has its own keys and notes theirs.
    /// Hidden files are the explorer's, while it has the keyboard; Replace
    /// is the code's.
    fn meets(self, other: Ed) -> bool {
        let note = |e| matches!(e, Ed::Bold | Ed::Italic);
        let code = |e| matches!(e, Ed::Comment | Ed::AddComment | Ed::Uncomment | Ed::Suggest);
        let apart = |a, b| (note(a) && (code(b) || b == Ed::Files)) || (a == Ed::Hidden && b == Ed::Replace);
        self != other && !apart(self, other) && !apart(other, self)
    }
}

/// A key held while drawing or moving a drawing, as on TradingView.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hold {
    /// Turns the magnet on (or off) while held.
    Magnet,
    /// Locks a line to steps of 45°, and a whole drawing being moved to
    /// straight across or straight up and down.
    Straight,
}

impl Hold {
    pub const ALL: [Hold; 2] = [Hold::Magnet, Hold::Straight];

    fn id(self) -> &'static str {
        match self {
            Hold::Magnet => "hold:magnet",
            Hold::Straight => "hold:straight",
        }
    }

    fn default_key(self) -> Option<Mod> {
        Some(match self {
            Hold::Magnet => Mod::Ctrl,
            Hold::Straight => Mod::Shift,
        })
    }
}

/// A modifier key held on its own. `Ctrl` is Cmd on macOS.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mod {
    Ctrl,
    Alt,
    Shift,
}

impl Mod {
    fn text(self) -> &'static str {
        match self {
            Mod::Ctrl => "Ctrl",
            Mod::Alt => "Alt",
            Mod::Shift => "Shift",
        }
    }

    fn parse(s: &str) -> Option<Mod> {
        [Mod::Ctrl, Mod::Alt, Mod::Shift].into_iter().find(|m| m.text() == s)
    }

    /// The one modifier held, if exactly one is.
    pub fn only(m: Modifiers) -> Option<Mod> {
        match (m.command, m.alt, m.shift) {
            (true, false, false) => Some(Mod::Ctrl),
            (false, true, false) => Some(Mod::Alt),
            (false, false, true) => Some(Mod::Shift),
            _ => None,
        }
    }

    pub fn held(self, m: Modifiers) -> bool {
        match self {
            Mod::Ctrl => m.command,
            Mod::Alt => m.alt,
            Mod::Shift => m.shift,
        }
    }
}

impl Action {
    /// The general ones, in the sheet's order.
    pub const GENERAL: [Action; 10] = [
        Action::Alert,
        Action::ResetView,
        Action::GoToDate,
        Action::Snapshot,
        Action::Watch,
        Action::Overview,
        Action::FullScreen,
        Action::Undo,
        Action::Redo,
        Action::HideDrawings,
    ];
    pub const REPLAY: [Action; 3] = [Action::ReplayPlay, Action::ReplayBack, Action::ReplayForward];
    pub const SCALE: [Action; 4] = [
        Action::LogScale,
        Action::PercentScale,
        Action::AutoScale,
        Action::InvertScale,
    ];
    pub const WORKSPACES: [Action; 19] = [
        Action::NextWorkspace,
        Action::PrevWorkspace,
        Action::NewWorkspace,
        Action::CloseWorkspace,
        Action::ReopenWorkspace,
        Action::Workspace(1),
        Action::Workspace(2),
        Action::Workspace(3),
        Action::Workspace(4),
        Action::Workspace(5),
        Action::Workspace(6),
        Action::Workspace(7),
        Action::Workspace(8),
        Action::Workspace(9),
        Action::NextLayout,
        Action::PrevLayout,
        Action::NextDesk,
        Action::PrevDesk,
        Action::DeskWindow,
    ];
    pub const CHARTS: [Action; 5] = [
        Action::ChartLeft,
        Action::ChartRight,
        Action::ChartUp,
        Action::ChartDown,
        Action::MaximizeChart,
    ];

    /// Every action: the general ones, the price scale's and the drawing
    /// tools (all but the cursor, which is Esc). Not the Editor's.
    pub fn all() -> impl Iterator<Item = Action> {
        Action::GENERAL
            .into_iter()
            .chain(Action::REPLAY)
            .chain(Action::SCALE)
            .chain(Action::WORKSPACES)
            .chain(Action::CHARTS)
            .chain([Action::Magnet])
            .chain([Action::Duplicate])
            .chain(Shows::ALL.map(Action::Show))
            .chain(Tool::ALL.into_iter().filter(|t| *t != Tool::Cross).map(Action::Tool))
    }

    /// What it's called on the sheet (an English key; `tr` it).
    pub fn name(self) -> &'static str {
        match self {
            Action::Alert => nt!("Create an alert"),
            Action::ResetView => nt!("Reset the chart view"),
            Action::GoToDate => nt!("Go to date"),
            Action::ReplayPlay => nt!("Play or pause"),
            Action::ReplayBack => nt!("Back one bar"),
            Action::ReplayForward => nt!("Forward one bar"),
            Action::Snapshot => nt!("Save a snapshot"),
            Action::Watch => nt!("Add to watchlist"),
            Action::Overview => nt!("Overview"),
            Action::FullScreen => nt!("Full screen"),
            Action::Undo => nt!("Undo"),
            Action::Redo => nt!("Redo"),
            Action::HideDrawings => nt!("Hide all drawings"),
            Action::LogScale => nt!("Log"),
            Action::PercentScale => nt!("Percent"),
            Action::AutoScale => nt!("Auto"),
            Action::InvertScale => nt!("Invert"),
            Action::NextWorkspace => nt!("Next workspace"),
            Action::PrevWorkspace => nt!("Previous workspace"),
            Action::NewWorkspace => nt!("New workspace"),
            Action::CloseWorkspace => nt!("Close workspace"),
            Action::ReopenWorkspace => nt!("Reopen closed workspace"),
            Action::Workspace(n) => match n {
                1 => nt!("Workspace 1"),
                2 => nt!("Workspace 2"),
                3 => nt!("Workspace 3"),
                4 => nt!("Workspace 4"),
                5 => nt!("Workspace 5"),
                6 => nt!("Workspace 6"),
                7 => nt!("Workspace 7"),
                8 => nt!("Workspace 8"),
                _ => nt!("Workspace 9"),
            },
            Action::NextDesk => nt!("Next desk"),
            Action::PrevDesk => nt!("Previous desk"),
            Action::DeskWindow => nt!("Desk in a new window"),
            Action::NextLayout => nt!("Next layout"),
            Action::PrevLayout => nt!("Previous layout"),
            Action::ChartLeft => nt!("Chart to the left"),
            Action::ChartRight => nt!("Chart to the right"),
            Action::ChartUp => nt!("Chart above"),
            Action::ChartDown => nt!("Chart below"),
            Action::MaximizeChart => nt!("Maximize chart, or show all"),
            Action::Magnet => nt!("Magnet mode"),
            Action::Show(s) => s.name(),
            Action::Duplicate => nt!("Duplicate the selected drawing"),
            Action::Tool(t) => t.name(),
            Action::Hold(Hold::Magnet) => nt!("Hold for magnet"),
            Action::Hold(Hold::Straight) => nt!("Hold for straight lines"),
            Action::Editor(e) => e.name(),
        }
    }

    /// Its name in the store.
    fn id(self) -> String {
        match self {
            Action::Tool(t) => format!("tool:{}", t.key()),
            Action::Hold(h) => h.id().to_string(),
            Action::Editor(e) => format!("editor:{e:?}"),
            other => format!("{other:?}"),
        }
    }

    fn from_id(id: &str) -> Option<Action> {
        if let Some(k) = id.strip_prefix("tool:") {
            return Tool::from_key(k).map(Action::Tool);
        }
        Action::all().chain(Ed::ALL.map(Action::Editor)).find(|a| a.id() == id)
    }

    fn default_chord(self) -> Option<Chord> {
        let s = match self {
            Action::Alert => "Alt A",
            Action::ResetView => "Alt R",
            Action::GoToDate => "Alt G",
            Action::ReplayPlay => "Shift ArrowDown",
            Action::ReplayBack => "Shift ArrowLeft",
            Action::ReplayForward => "Shift ArrowRight",
            Action::Snapshot => "Alt S",
            Action::Watch => "Alt W",
            Action::Overview => "Alt M",
            Action::FullScreen => "Shift F",
            Action::Undo => "Ctrl Z",
            Action::Redo => "Ctrl Y",
            Action::HideDrawings => "Ctrl Alt H",
            Action::LogScale => "Alt L",
            Action::PercentScale => "Alt P",
            Action::AutoScale => "Alt U",
            Action::InvertScale => "Alt I",
            Action::NextWorkspace => "Ctrl Tab",
            Action::PrevWorkspace => "Ctrl Shift Tab",
            Action::NewWorkspace => "Ctrl T",
            Action::CloseWorkspace => "Ctrl W",
            Action::ReopenWorkspace => "Ctrl Shift T",
            Action::Workspace(n) => return Chord::parse(&format!("Alt {n}")),
            Action::NextDesk => "Ctrl Alt PageDown",
            Action::PrevDesk => "Ctrl Alt PageUp",
            Action::DeskWindow => "Ctrl Alt N",
            Action::NextLayout => "Alt PageDown",
            Action::PrevLayout => "Alt PageUp",
            Action::ChartLeft => "Alt ArrowLeft",
            Action::ChartRight => "Alt ArrowRight",
            Action::ChartUp => "Alt ArrowUp",
            Action::ChartDown => "Alt ArrowDown",
            Action::MaximizeChart => "Alt Enter",
            Action::Tool(t) => t.shortcut(),
            Action::Editor(e) => e.default_chord(),
            Action::Duplicate => "Ctrl D",
            Action::Magnet | Action::Show(_) | Action::Hold(_) => return None,
        };
        Chord::parse(s)
    }
}

/// A key with modifiers. `command` is Ctrl, or Cmd on macOS; `ctrl` is
/// macOS's own Control key (false elsewhere).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub key: Key,
    pub command: bool,
    pub alt: bool,
    pub shift: bool,
    pub ctrl: bool,
    /// A second key, with Ctrl (Cmd) too: Ctrl K, then Ctrl C.
    pub then: Option<Key>,
}

impl Chord {
    pub fn new(key: Key, m: Modifiers) -> Chord {
        Chord {
            key,
            then: None,
            ctrl: cfg!(target_os = "macos") && m.ctrl,
            command: m.command,
            alt: m.alt,
            shift: m.shift,
        }
    }

    /// From "Ctrl Alt Shift K" (the stored and default form; "Cmd" is
    /// Ctrl too, and "Control" is macOS's, Ctrl elsewhere), or two in a row,
    /// "Ctrl K Ctrl C".
    pub fn parse(s: &str) -> Option<Chord> {
        let mut c = Chord {
            key: Key::A,
            command: false,
            alt: false,
            shift: false,
            ctrl: false,
            then: None,
        };
        let mut key = None;
        for word in s.split_whitespace() {
            match word {
                "Control" if cfg!(target_os = "macos") => c.ctrl = true,
                "Ctrl" | "Cmd" | "Control" => c.command = true,
                "Alt" => c.alt = true,
                "Shift" => c.shift = true,
                k if key.is_some() => c.then = Some(Key::from_name(k)?),
                k => key = Some(Key::from_name(k)?),
            }
        }
        c.key = key?;
        Some(c)
    }

    /// The stored form: "Ctrl Alt Shift K".
    fn text(self) -> String {
        self.words("Ctrl", Key::name)
    }

    /// As shown: "Ctrl Alt K" ("Cmd" on macOS), keys by their symbol
    /// where they have one.
    pub fn label(self) -> String {
        let cmd = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
        self.words(cmd, Key::symbol_or_name)
    }

    fn words(self, cmd: &str, key: impl Fn(Key) -> &'static str) -> String {
        let mut out = self.held_words(cmd);
        out.push(key(self.key));
        if let Some(k) = self.then {
            out.extend([cmd, key(k)]);
        }
        out.join(" ")
    }

    /// The modifiers, in the order they're written.
    fn held_words(self, cmd: &str) -> Vec<&str> {
        [
            (self.ctrl, "Control"),
            (self.command, cmd),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
        ]
        .into_iter()
        .filter_map(|(on, word)| on.then_some(word))
        .collect()
    }

    /// Whether pressing `key` is this (its first part). A sign can need
    /// Shift on some keyboards (Ctrl / on a German one), so that counts too.
    pub(crate) fn is(self, key: Key, m: Modifiers) -> bool {
        let sign = key.symbol_or_name().bytes().all(|b| b.is_ascii_punctuation());
        let mut now = Chord::new(key, m);
        now.shift &= self.shift || !sign;
        now == Chord { then: None, ..self }
    }

    /// Takes every press of this from the frame's keys, with what it typed
    /// (Alt and a letter types that letter). Whether there was one.
    pub(crate) fn take(self, i: &mut egui::InputState) -> bool {
        let mut found = false;
        let mut typed = false;
        i.events.retain(|e| match e {
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } if self.is(*key, *modifiers) => {
                (found, typed) = (true, !modifiers.command);
                false
            }
            egui::Event::Text(_) if typed => {
                typed = false;
                false
            }
            _ => {
                typed = false;
                true
            }
        });
        found
    }

    /// Whether it can be given to an action: it needs Ctrl (Cmd) or Alt,
    /// as plain keys and Shift+letter are typing (F1 to F12 are fine
    /// alone). Esc, Delete and Backspace keep their job; Enter, Tab and
    /// the arrows only with Ctrl or Alt (alone they type, step and move).
    pub fn usable(self) -> bool {
        use Key::*;
        let fixed = matches!(self.key, Escape | Delete | Backspace);
        let function = matches!(self.key, F1 | F2 | F3 | F4 | F5 | F6 | F7 | F8 | F9 | F10 | F11 | F12);
        !fixed && (self.command || self.ctrl || self.alt || function)
    }
}

/// A mouse button with modifiers, given to an action. Left and right keep
/// their jobs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Click {
    button: PointerButton,
    /// Only its modifiers count (the key is always the same).
    held: Chord,
}

impl Click {
    const BUTTONS: [(PointerButton, &'static str); 3] = [
        (PointerButton::Middle, nt!("Middle-click")),
        (PointerButton::Extra1, nt!("Back-click")),
        (PointerButton::Extra2, nt!("Forward-click")),
    ];

    /// `None` for the left and right buttons.
    pub fn new(button: PointerButton, m: Modifiers) -> Option<Click> {
        Click::BUTTONS.iter().any(|(b, _)| *b == button).then(|| Click {
            button,
            held: Chord::new(Key::A, m),
        })
    }

    /// The one clicked this frame (pressed and let go without a drag).
    pub fn made(i: &egui::InputState) -> Option<Click> {
        let (b, _) = Click::BUTTONS.iter().find(|(b, _)| i.pointer.button_clicked(*b))?;
        Click::new(*b, i.modifiers)
    }

    fn parse(s: &str) -> Option<Click> {
        let (held, name) = s.rsplit_once(' ').unwrap_or(("", s));
        let (button, _) = Click::BUTTONS.into_iter().find(|(_, n)| *n == name)?;
        let held = Chord::parse(&format!("{held} A"))?;
        Some(Click { button, held })
    }

    fn words(self, cmd: &str) -> String {
        let mut out = self.held.held_words(cmd);
        out.extend(Click::BUTTONS.iter().find(|(b, _)| *b == self.button).map(|(_, n)| *n));
        out.join(" ")
    }

    /// As shown, a word for each keycap (each still to translate).
    pub fn label(self) -> String {
        self.words(if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" })
    }
}

/// The shortcuts in use: the defaults with the user's changes.
#[derive(Clone, Debug, Default)]
pub struct Keymap {
    /// Changed ones (`None` = taken off).
    changed: HashMap<Action, Option<Chord>>,
    /// Changed hold keys (`None` = taken off).
    holds: HashMap<Hold, Option<Mod>>,
    /// Mouse buttons, beside the keys (there are none by default).
    clicks: HashMap<Action, Click>,
}

impl Keymap {
    pub fn load(store: &Store) -> Keymap {
        let mut changed = HashMap::new();
        let mut holds = HashMap::new();
        let mut clicks = HashMap::new();
        if let Some(j) = store.value(STORE_KEY)
            && let Ok(map) = serde_json::from_str::<HashMap<String, String>>(&j)
        {
            for (id, chord) in map {
                if let Some(id) = id.strip_prefix("mouse:") {
                    if let (Some(a), Some(c)) = (Action::from_id(id), Click::parse(&chord)) {
                        clicks.insert(a, c);
                    }
                } else if let Some(h) = Hold::ALL.into_iter().find(|h| h.id() == id) {
                    holds.insert(h, Mod::parse(&chord));
                } else if let Some(a) = Action::from_id(&id) {
                    changed.insert(a, Chord::parse(&chord));
                }
            }
        }
        Keymap { changed, holds, clicks }
    }

    pub fn save(&self, store: &mut Store) {
        let map: HashMap<String, String> = self
            .changed
            .iter()
            .map(|(a, c)| (a.id(), c.map(Chord::text).unwrap_or_default()))
            .chain(
                self.holds
                    .iter()
                    .map(|(h, m)| (h.id().to_string(), m.map(|m| m.text().to_string()).unwrap_or_default())),
            )
            .chain(
                self.clicks
                    .iter()
                    .map(|(a, c)| (format!("mouse:{}", a.id()), c.words("Ctrl"))),
            )
            .collect();
        if let Ok(j) = serde_json::to_string(&map)
            && let Err(e) = store.set_value(STORE_KEY, &j)
        {
            crate::diag::crumb(format!("couldn't save shortcuts: {e}"));
        }
    }

    /// The chord an action has now, if any.
    pub fn chord(&self, a: Action) -> Option<Chord> {
        match self.changed.get(&a) {
            Some(c) => *c,
            None => a.default_chord(),
        }
    }

    /// Its chord as shown ("" when it has none).
    pub fn label(&self, a: Action) -> String {
        if let Action::Hold(h) = a {
            return self.hold(h).map(|m| m.text().to_string()).unwrap_or_default();
        }
        self.chord(a).map(Chord::label).unwrap_or_default()
    }

    /// The key held for `h`, if any.
    pub fn hold(&self, h: Hold) -> Option<Mod> {
        match self.holds.get(&h) {
            Some(m) => *m,
            None => h.default_key(),
        }
    }

    /// Whether `h`'s key is held now.
    pub fn held(&self, h: Hold, m: Modifiers) -> bool {
        self.hold(h).is_some_and(|k| k.held(m))
    }

    /// Gives `h` a key (or none).
    pub fn set_hold(&mut self, h: Hold, m: Option<Mod>) {
        if m == h.default_key() {
            self.holds.remove(&h);
        } else {
            self.holds.insert(h, m);
        }
    }

    /// `text` with the action's shortcut after it, for a tooltip.
    pub fn tip(&self, text: &str, a: Action) -> String {
        crate::tip::keys(text, &self.label(a))
    }

    /// The action a chord does. When two share it, one the user set wins
    /// over a default (they just gave it those keys).
    pub fn action(&self, c: Chord) -> Option<Action> {
        let mut sharing = Action::all().filter(|a| self.chord(*a) == Some(c));
        let first = sharing.next()?;
        Some(
            std::iter::once(first)
                .chain(sharing)
                .find(|a| !self.is_default(*a))
                .unwrap_or(first),
        )
    }

    /// The mouse button an action has, if any.
    pub fn click(&self, a: Action) -> Option<Click> {
        self.clicks.get(&a).copied()
    }

    /// Gives `a` a mouse button (or none); its keys stay.
    pub fn set_click(&mut self, a: Action, c: Option<Click>) {
        match c {
            Some(c) => self.clicks.insert(a, c),
            None => self.clicks.remove(&a),
        };
    }

    /// The action a mouse button does; the replay's only while one runs.
    pub fn click_action(&self, c: Click, replaying: bool) -> Option<Action> {
        Action::all().find(|a| self.click(*a) == Some(c) && (replaying || !Action::REPLAY.contains(a)))
    }

    /// The other actions with the same mouse button as `a`.
    pub fn click_clashes(&self, a: Action) -> Vec<Action> {
        let Some(c) = self.click(a) else { return Vec::new() };
        Action::all().filter(|b| *b != a && self.click(*b) == Some(c)).collect()
    }

    /// The other actions with the same keys as `a`.
    pub fn clashes(&self, a: Action) -> Vec<Action> {
        if let Action::Hold(h) = a {
            return match self.hold(h) {
                Some(m) => Hold::ALL
                    .into_iter()
                    .filter(|o| *o != h && self.hold(*o) == Some(m))
                    .map(Action::Hold)
                    .collect(),
                None => Vec::new(),
            };
        }
        if let Action::Editor(e) = a {
            // One that starts another (Ctrl K) is in its way as well.
            let first = |c: Chord| Chord { then: None, ..c };
            let same = |a: Chord, b: Chord| a == b || (first(a) == first(b) && (a.then.is_none() || b.then.is_none()));
            let Some(c) = self.chord(a) else { return Vec::new() };
            return Ed::ALL
                .into_iter()
                .filter(|o| o.meets(e))
                .map(Action::Editor)
                .filter(|o| self.chord(*o).is_some_and(|o| same(o, c)))
                .collect();
        }
        match self.chord(a) {
            Some(c) => Action::all().filter(|b| *b != a && self.chord(*b) == Some(c)).collect(),
            None => Vec::new(),
        }
    }

    /// The keys the Editor acts on for `e`: none when the user gave its
    /// default ones to something else there.
    pub fn editor(&self, e: Ed) -> Option<Chord> {
        let a = Action::Editor(e);
        let lost = self.is_default(a) && self.clashes(a).iter().any(|o| !self.is_default(*o));
        self.chord(a).filter(|_| !lost)
    }

    /// Whether `e`'s keys were pressed this frame; they're taken, so nothing
    /// else sees them. Two in a row are the Editor's to follow
    /// (`chord_keys`).
    pub fn pressed(&self, ui: &egui::Ui, e: Ed) -> bool {
        let c = self.editor(e).filter(|c| c.then.is_none());
        c.is_some_and(|c| ui.input_mut(|i| c.take(i)))
    }

    /// The Editor's other keys for Redo, as in most editors, unless they
    /// were given to something there.
    pub fn second_redo(&self) -> Option<Chord> {
        let c = Chord::parse("Ctrl Shift Z");
        c.filter(|_| Ed::ALL.iter().all(|e| self.editor(*e) != c))
    }

    /// Whether the first of two keys in a row was pressed; taken.
    pub fn pressed_first(&self, ui: &egui::Ui, e: Ed) -> bool {
        let c = self.editor(e).filter(|c| c.then.is_some());
        c.is_some_and(|c| ui.input_mut(|i| c.take(i)))
    }

    pub fn is_default(&self, a: Action) -> bool {
        if let Action::Hold(h) = a {
            return !self.holds.contains_key(&h);
        }
        self.chord(a) == a.default_chord()
    }

    /// Gives `a` the chord (or none). Another action with the same keys
    /// keeps them: the sheet marks both (`clashes`).
    pub fn set(&mut self, a: Action, c: Option<Chord>) {
        if c == a.default_chord() {
            self.changed.remove(&a);
        } else {
            self.changed.insert(a, c);
        }
    }

    /// Back to its default.
    pub fn reset(&mut self, a: Action) {
        if let Action::Hold(h) = a {
            self.holds.remove(&h);
            return;
        }
        self.set(a, a.default_chord());
        self.set_click(a, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_all_different_and_usable_or_known() {
        let km = Keymap::default();
        let mut seen = HashMap::new();
        for a in Action::all() {
            // The newer drawing tools have no default key (see
            // `Tool::shortcut`), nor the magnet (TradingView has none) and
            // the intervals a drawing shows on.
            let none = matches!(a, Action::Magnet | Action::Show(_));
            if none || matches!(a, Action::Tool(t) if t.shortcut().is_empty()) {
                assert_eq!(km.chord(a), None, "{a:?}");
                continue;
            }
            let c = km.chord(a).unwrap_or_else(|| panic!("{a:?} has no default"));
            // (The replay's are only its own while one runs.)
            let known = a == Action::FullScreen || Action::REPLAY.contains(&a);
            assert!(c.usable() || known, "{a:?}: {c:?}");
            if let Some(b) = seen.insert(c, a) {
                panic!("{a:?} and {b:?} share {}", c.label());
            }
        }
        assert_eq!(
            km.action(Chord::parse("Alt T").unwrap()),
            Some(Action::Tool(Tool::TrendLine))
        );
        assert_eq!(
            km.action(Chord::parse("Alt Shift R").unwrap()),
            Some(Action::Tool(Tool::Rectangle))
        );
        assert_eq!(km.action(Chord::parse("Alt R").unwrap()), Some(Action::ResetView));
    }

    #[test]
    fn chords_read_and_write() {
        for s in [
            "Ctrl K Ctrl C",
            "Alt T",
            "Ctrl Alt H",
            "Ctrl Shift Z",
            "Shift F",
            "Alt Shift F",
            "F5",
        ] {
            assert_eq!(Chord::parse(s).unwrap().text(), s);
        }
        assert_eq!(Chord::parse("Cmd Z"), Chord::parse("Ctrl Z"));
        assert!(Chord::parse("Alt Nope").is_none());
        assert!(Chord::parse("Alt").is_none());
        assert!(!Chord::parse("Shift F").unwrap().usable(), "Shift+letter is typing");
        assert!(!Chord::parse("Alt Escape").unwrap().usable());
        assert!(Chord::parse("F5").unwrap().usable());
    }

    #[test]
    fn shared_keys_clash_and_the_changed_one_wins() {
        let mut km = Keymap::default();
        let alt_t = Chord::parse("Alt T").unwrap();
        km.set(Action::Snapshot, Some(alt_t));
        // Both keep Alt T, both are marked, and the one just set wins.
        assert_eq!(km.chord(Action::Tool(Tool::TrendLine)), Some(alt_t));
        assert_eq!(km.clashes(Action::Snapshot), [Action::Tool(Tool::TrendLine)]);
        assert_eq!(km.clashes(Action::Tool(Tool::TrendLine)), [Action::Snapshot]);
        assert_eq!(km.action(alt_t), Some(Action::Snapshot));
        assert!(km.clashes(Action::Undo).is_empty());
        // Reset: no clash, Alt T picks the trend line again.
        km.reset(Action::Snapshot);
        assert!(km.clashes(Action::Snapshot).is_empty());
        assert_eq!(km.action(alt_t), Some(Action::Tool(Tool::TrendLine)));
        assert!(km.changed.is_empty(), "all back to the defaults");
    }

    #[test]
    fn the_editors_keys_are_their_own() {
        let mut km = Keymap::default();
        for e in Ed::ALL {
            let a = Action::Editor(e);
            assert!(km.chord(a).is_some_and(Chord::usable), "{e:?}");
            assert!(km.clashes(a).is_empty(), "{e:?}");
            assert_eq!(Action::from_id(&a.id()), Some(a));
        }
        // Ctrl W closes a workspace outside it, whatever the Editor does.
        let w = Chord::parse("Ctrl W").unwrap();
        assert_eq!(km.action(w), Some(Action::CloseWorkspace));
        assert!(km.clashes(Action::CloseWorkspace).is_empty());
        // Given Save's keys, Close has them; Save has none until it's changed.
        km.set(Action::Editor(Ed::Close), Chord::parse("Ctrl S"));
        assert_eq!(km.clashes(Action::Editor(Ed::Save)), [Action::Editor(Ed::Close)]);
        assert_eq!(km.editor(Ed::Save), None);
        assert_eq!(km.editor(Ed::Close), Chord::parse("Ctrl S"));
        // Ctrl K alone is in the way of Ctrl K Ctrl C.
        km.set(Action::Editor(Ed::Find), Chord::parse("Ctrl K"));
        assert_eq!(km.clashes(Action::Editor(Ed::Find)).len(), 2);
        assert_eq!(km.editor(Ed::AddComment), None);
        // A sign that needs Shift on this keyboard.
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        assert!(Chord::parse("Ctrl Slash").unwrap().is(Key::Slash, shift));
        assert!(!Chord::parse("Ctrl F").unwrap().is(Key::F, shift));
    }

    #[test]
    fn changes_are_kept_in_the_workspace() {
        let dir = std::env::temp_dir().join(format!("opentern-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = Store::open(&dir).unwrap();
        let mut km = Keymap::default();
        km.set(Action::Snapshot, Chord::parse("Ctrl Alt S"));
        km.set(Action::Undo, None);
        km.save(&mut store);
        let again = Keymap::load(&Store::open(&dir).unwrap());
        assert_eq!(
            again.label(Action::Snapshot),
            Chord::parse("Ctrl Alt S").unwrap().label()
        );
        assert_eq!(again.chord(Action::Undo), None);
        assert_eq!(again.label(Action::Redo), Chord::parse("Ctrl Y").unwrap().label());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The sheet and the app, driven like a person would.
#[cfg(test)]
mod in_the_app {
    use super::*;
    use crate::drive::Driver;
    use crate::i18n::tr;
    use crate::settings::Cat;
    use egui::Event;

    fn press(d: &mut Driver, key: Key, modifiers: Modifiers) {
        let ev = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        d.frame(vec![ev(true)]);
        d.frame(vec![ev(false)]);
    }

    fn alt() -> Modifiers {
        Modifiers {
            alt: true,
            ..Modifiers::NONE
        }
    }

    /// Ctrl Alt, or Cmd Option on macOS, as egui reports them (a Mac's
    /// Control is a key of its own there).
    fn ctrl_alt() -> Modifiers {
        let mac = cfg!(target_os = "macos");
        Modifiers {
            alt: true,
            ctrl: !mac,
            mac_cmd: mac,
            command: true,
            ..Modifiers::NONE
        }
    }

    /// Where `glyph` is painted on `name`'s row of the sheet.
    fn on_row(d: &mut Driver, name: &str, glyph: &str) -> Option<egui::Pos2> {
        // (Undo and Redo are the Editor's too, further down.)
        let rows = d.text_rects(tr(name));
        let row = *rows.first().unwrap_or_else(|| panic!("{name}'s row"));
        d.labelled_rects()
            .into_iter()
            .find(|(s, r, _)| s == glyph && r.center().x > row.right() && (r.center().y - row.center().y).abs() < 6.0)
            .map(|(_, r, _)| r.center())
    }

    /// Clicks `name`'s pencil.
    fn edit(d: &mut Driver, name: &str) {
        let pencil = on_row(d, name, crate::icons::ph::PENCIL_SIMPLE).expect("a pencil");
        d.click(pencil);
    }

    /// On the sheet, clicks `name`'s pencil and presses `key`.
    fn record(d: &mut Driver, name: &str, key: Key, modifiers: Modifiers) {
        edit(d, name);
        assert!(d.app.settings.as_ref().unwrap().recording.is_some(), "waiting for keys");
        let texts = [tr("Keys or a mouse button"), tr("Press keys")];
        assert!(d.texts().iter().any(|s| texts.contains(&s.as_str())));
        press(d, key, modifiers);
        assert!(d.app.settings.as_ref().unwrap().recording.is_none(), "done");
    }

    fn mouse(d: &mut Driver, p: egui::Pos2, button: PointerButton, modifiers: Modifiers) {
        d.move_to(p);
        for pressed in [true, false] {
            // (A frame's modifiers are the driver's.)
            d.mods = modifiers;
            d.frame(vec![Event::PointerButton {
                pos: p,
                button,
                pressed,
                modifiers,
            }]);
        }
        d.mods = Modifiers::NONE;
        d.frame(vec![]);
    }

    /// Issue #164: a mouse button beside an action's keys.
    #[test]
    fn a_mouse_button_works_on_the_chart_beside_the_keys() {
        let mut d = Driver::new("keys-mouse");
        let measure = Action::Tool(Tool::Measure);
        let chart = d.at(0.5, 0.5);
        d.app.open_settings(Cat::Shortcuts);
        d.frame(vec![]);
        let keys = d.app.keys.chord(Action::Snapshot);
        edit(&mut d, "Save a snapshot");
        mouse(&mut d, chart, PointerButton::Extra1, Modifiers::ALT);
        assert!(d.app.settings.as_ref().unwrap().recording.is_none(), "taken");
        assert_eq!(d.app.keys.chord(Action::Snapshot), keys, "its keys stay");
        let back = Click::new(PointerButton::Extra1, Modifiers::ALT);
        assert_eq!(d.app.keys.click(Action::Snapshot), back);
        assert_eq!(Keymap::load(&d.app.store).click(Action::Snapshot), back, "and kept");
        assert!(on_row(&mut d, "Save a snapshot", tr("Back-click")).is_some());
        // Reset takes it off.
        let reset = on_row(&mut d, "Save a snapshot", crate::icons::ph::ARROW_COUNTER_CLOCKWISE).expect("a reset");
        d.click(reset);
        assert_eq!(d.app.keys.click(Action::Snapshot), None);

        let middle = Click::new(PointerButton::Middle, Modifiers::NONE);
        d.app.keys.set_click(measure, middle);
        // Settings has the chart's place: nothing happens there.
        mouse(&mut d, chart, PointerButton::Middle, Modifiers::NONE);
        d.app.settings = None;
        d.frame(vec![]);
        assert_eq!(d.app.layout.tool, Tool::Cross);
        mouse(&mut d, chart, PointerButton::Middle, Modifiers::SHIFT);
        assert_eq!(d.app.layout.tool, Tool::Cross, "not with Shift");
        mouse(&mut d, chart, PointerButton::Middle, Modifiers::NONE);
        assert_eq!(d.app.layout.tool, Tool::Measure);
        // Off the chart it's free for what's there.
        d.app.pick_tool(Tool::Cross);
        mouse(&mut d, egui::pos2(4.0, 4.0), PointerButton::Middle, Modifiers::NONE);
        assert_eq!(d.app.layout.tool, Tool::Cross);
        // Two on one button are both marked; left and right can't be given.
        d.app.keys.set_click(Action::Alert, middle);
        assert_eq!(d.app.keys.click_clashes(measure), [Action::Alert]);
        assert_eq!(Click::new(PointerButton::Primary, Modifiers::NONE), None);
        assert_eq!(Click::new(PointerButton::Secondary, Modifiers::NONE), None);
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn a_shortcut_changed_on_the_sheet_works_and_is_kept() {
        let mut d = Driver::new("keys-change");
        d.app.open_settings(Cat::Shortcuts);
        d.frame(vec![]);
        // Save a snapshot: Ctrl Alt S instead of Alt S.
        record(&mut d, "Save a snapshot", Key::S, ctrl_alt());
        assert_eq!(d.app.keys.chord(Action::Snapshot), Chord::parse("Ctrl Alt S"));
        // Esc while waiting keeps what it had, and Settings stays open.
        edit(&mut d, "Create an alert");
        press(&mut d, Key::Escape, Modifiers::NONE);
        assert!(d.app.settings.is_some(), "Esc only stopped the waiting");
        assert_eq!(d.app.keys.label(Action::Alert), Chord::parse("Alt A").unwrap().label());
        // Back on the chart: the new keys take the snapshot, the old don't.
        d.app.settings = None;
        d.frame(vec![]);
        press(&mut d, Key::S, alt());
        assert!(d.app.snap.is_none(), "Alt S does nothing now");
        press(&mut d, Key::S, ctrl_alt());
        assert!(d.app.snap.is_some(), "Ctrl Alt S takes it");
        // Kept in the workspace.
        let again = Keymap::load(&Store::open(&d.dir).unwrap());
        assert_eq!(again.chord(Action::Snapshot), Chord::parse("Ctrl Alt S"));
    }

    #[test]
    fn shared_keys_are_marked_and_reset_brings_the_default_back() {
        let mut d = Driver::new("keys-share");
        d.app.open_settings(Cat::Shortcuts);
        d.frame(vec![]);
        assert!(on_row(&mut d, "Save a snapshot", "!").is_none());
        assert!(on_row(&mut d, "Save a snapshot", crate::icons::ph::ARROW_COUNTER_CLOCKWISE).is_none());
        // Alt T is the trend line's too: both keep it, both get a "!".
        record(&mut d, "Save a snapshot", Key::T, alt());
        assert_eq!(d.app.keys.chord(Action::Tool(Tool::TrendLine)), Chord::parse("Alt T"));
        assert!(on_row(&mut d, "Save a snapshot", "!").is_some());
        assert!(on_row(&mut d, Tool::TrendLine.name(), "!").is_some());
        // Delete takes a row's keys off.
        record(&mut d, "Undo", Key::Delete, Modifiers::NONE);
        assert_eq!(d.app.keys.chord(Action::Undo), None);
        // On the chart, Alt T saves a snapshot (the one just set wins).
        d.app.settings = None;
        d.frame(vec![]);
        press(&mut d, Key::T, alt());
        assert!(d.app.snap.is_some());
        assert_eq!(d.app.layout.tool, Tool::Cross);
        // The reset beside a changed row brings its default back.
        d.app.snap = None;
        d.app.open_settings(Cat::Shortcuts);
        d.frame(vec![]);
        let reset = on_row(&mut d, "Save a snapshot", crate::icons::ph::ARROW_COUNTER_CLOCKWISE).expect("a reset");
        d.click(reset);
        assert!(d.app.keys.is_default(Action::Snapshot));
        assert!(on_row(&mut d, Tool::TrendLine.name(), "!").is_none(), "no clash left");
        d.app.settings = None;
        d.frame(vec![]);
        press(&mut d, Key::T, alt());
        assert_eq!(d.app.layout.tool, Tool::TrendLine);
    }

    /// The Editor's are changed on the same sheet, and work there at once.
    #[test]
    fn the_editors_shortcuts_change_too() {
        let mut d = Driver::new("keys-editor");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.pine"), "plot(close)").unwrap();
        d.app.open_settings(Cat::Shortcuts);
        d.app.settings.as_mut().unwrap().to_editor_keys = true;
        for _ in 0..30 {
            d.frame(vec![]);
        }
        record(&mut d, "Save", Key::D, alt());
        record(&mut d, "Comment lines", Key::M, Modifiers::COMMAND);
        d.app.settings = None;
        d.app.open_in_editor("a.pine");
        d.app.layout.tab = Some(crate::shell::Tab::Editor);
        for _ in 0..30 {
            d.frame(vec![]);
        }
        let id = egui::Id::new(("code", "a.pine"));
        let ctx = d.ctx.clone();
        ctx.memory_mut(|m| m.request_focus(id));
        d.frame(vec![]);
        press(&mut d, Key::M, Modifiers::COMMAND);
        let text = |d: &Driver| d.app.editor.docs[0].text.clone();
        assert!(text(&d).starts_with("//"), "{}", text(&d));
        let saved = || std::fs::read_to_string(root.join("a.pine")).unwrap();
        press(&mut d, Key::S, Modifiers::COMMAND);
        assert_eq!(saved(), "plot(close)", "Ctrl S is nobody's now");
        // Alt D also types a d, which is the shortcut's.
        d.frame(vec![
            Event::Key {
                key: Key::D,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: alt(),
            },
            Event::Text("d".into()),
        ]);
        assert_eq!(saved(), text(&d));
        assert!(!saved().contains('d'));
    }

    #[test]
    fn plain_keys_are_not_taken() {
        let mut d = Driver::new("keys-plain");
        d.app.open_settings(Cat::Shortcuts);
        d.frame(vec![]);
        edit(&mut d, "Save a snapshot");
        // A plain letter is typing: still waiting.
        press(&mut d, Key::K, Modifiers::NONE);
        assert!(d.app.settings.as_ref().unwrap().recording.is_some());
        assert_eq!(
            d.app.keys.label(Action::Snapshot),
            Chord::parse("Alt S").unwrap().label()
        );
    }

    #[test]
    fn the_drawing_bar_stays_off_settings() {
        let mut d = Driver::new("drawbar-settings");
        d.pick(Tool::HorizontalLine);
        d.click(d.at(0.4, 0.5));
        d.key(Key::Escape, Modifiers::NONE);
        d.click(d.at(0.6, 0.5));
        assert!(d.app.chart_ui.draw.selected.is_some(), "selected");
        assert!(d.texts().iter().any(|s| s == tr("Horizontal line")), "its bar shows");
        d.app.open_settings(Cat::General);
        d.frame(vec![]);
        assert!(
            !d.texts().iter().any(|s| s == tr("Horizontal line")),
            "not over Settings"
        );
    }

    /// Long names in a tool list don't run under their shortcut.
    #[test]
    fn tool_lists_fit_their_longest_row() {
        let mut d = Driver::new("flyout-fit");
        let fib = d
            .labelled_rects()
            .into_iter()
            .find(|(s, r, _)| s == Tool::FibRetracement.icon() && r.center().x < 80.0)
            .map(|(_, r, _)| r.center())
            .expect("the Fib group's button");
        let ev = |pressed| Event::PointerButton {
            pos: fib,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        d.move_to(fib);
        d.frame(vec![ev(true)]);
        d.frame(vec![ev(false)]);
        d.frame(vec![]);
        let texts = d.labelled_rects();
        let find = |s: &str| texts.iter().find(|(x, ..)| x == s).map(|(_, r, _)| *r);
        let name = find(tr(Tool::FibExtension.name())).expect("the long name, whole");
        let keys = find(&Chord::parse("Alt Shift F").unwrap().label()).expect("its shortcut");
        assert!(name.right() + 8.0 < keys.left(), "{name:?} runs into {keys:?}");
    }

    /// Ctrl and Shift by default; changed, taken off and reset like the
    /// others, kept with them, and two on one key are marked.
    #[test]
    fn hold_keys_change_save_and_clash() {
        let mut km = Keymap::default();
        assert_eq!(km.hold(Hold::Magnet), Some(Mod::Ctrl));
        assert_eq!(km.hold(Hold::Straight), Some(Mod::Shift));
        let m = Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        assert!(km.held(Hold::Magnet, m) && !km.held(Hold::Straight, m));
        km.set_hold(Hold::Straight, Some(Mod::Ctrl));
        assert_eq!(
            km.clashes(Action::Hold(Hold::Magnet)),
            vec![Action::Hold(Hold::Straight)]
        );
        km.set_hold(Hold::Magnet, None);
        assert!(!km.held(Hold::Magnet, m));
        assert_eq!(km.label(Action::Hold(Hold::Straight)), "Ctrl");
        let dir = std::env::temp_dir().join(format!("opentern-holds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = Store::open(&dir).unwrap();
        km.save(&mut store);
        let back = Keymap::load(&Store::open(&dir).unwrap());
        assert_eq!(back.hold(Hold::Magnet), None);
        assert_eq!(back.hold(Hold::Straight), Some(Mod::Ctrl));
        km.reset(Action::Hold(Hold::Magnet));
        assert!(km.is_default(Action::Hold(Hold::Magnet)));
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
