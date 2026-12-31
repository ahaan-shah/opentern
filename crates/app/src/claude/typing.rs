//! The agent writing in the Editor: when it writes or edits a file there (a
//! script, a note, data), the file opens and the text types itself in at the
//! agent's caret (its model's name in a pill beside it), the replaced lines lit red
//! for a moment first. Several files written at once play one after another.
//!
//! Claude Code streams its tool calls (`--include-partial-messages`), so its
//! code types in as the model writes it: `ToolStart`/`ToolDelta` carry the
//! call's JSON so far, read by [`fields`]. The other agents say what they
//! changed once it's done; then the change plays from the file as it was
//! (read when the call started) to the file as it is. So do files a command
//! of its wrote, and the app's own `export`: the folder is looked over when
//! the call starts and once it's answered.
//!
//! The file on disk is the agent's: this only shows it. While it plays the
//! file can't be edited here; at the end the editor holds exactly what's on
//! disk. Settings → General → "Agent animations" turns it off.

use super::tag::Tag;
use crate::app::App;
use crate::editor::encoding;
use crate::scripting::Lang;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::SystemTime;

fn text_of(path: &std::path::Path) -> Option<String> {
    encoding::read(path).ok().map(|x| x.0)
}

/// How long the replaced text stays lit before it goes.
const LIT: f64 = 0.4;
/// Typing speed, characters a second, at the least.
const MIN_RATE: f64 = 90.0;
/// What's known but not shown yet is caught up within about this long.
const CATCH_UP: f64 = 0.9;
/// The most of one change that's typed, in bytes; the rest is there at the
/// end. And the longest file one is played in (each frame lays it out).
const MOST: usize = 3_000;
const LONGEST: usize = 300_000;
/// Files looked over for a command's changes: how many, how big each is
/// whose text is kept.
const FILES: usize = 400;
const KEPT: u64 = 64_000;
/// How many files wait to be played.
const WAITING: usize = 4;

/// One file being typed.
pub struct Typing {
    /// The editor's key for it (its path in the scripts folder).
    pub file: String,
    /// The tool call writing it.
    tool: String,
    pub agent: Tag,
    /// The text before and after the part being written.
    prefix: String,
    suffix: String,
    /// The part being replaced (lit, then gone).
    old: String,
    /// The new part, as much as is known.
    new: String,
    /// All of `new` is known.
    complete: bool,
    /// The call's answer came: `Some(true)` it went through.
    result: Option<bool>,
    /// Characters of `new` shown.
    shown: f64,
    started: f64,
    last: f64,
}

/// What the editor needs to draw it.
pub struct View {
    /// Where the agent's caret is (a char index in the doc's text).
    pub caret: usize,
    /// The text it has typed so far (char range), lit faintly.
    pub typed: (usize, usize),
    /// The text about to go (char range), lit red.
    pub doomed: Option<(usize, usize)>,
    pub agent: Tag,
}

impl Typing {
    fn lit(&self, now: f64) -> bool {
        !self.old.is_empty() && now - self.started < LIT
    }

    fn text(&self, now: f64) -> String {
        if self.lit(now) {
            return format!("{}{}{}", self.prefix, self.old, self.suffix);
        }
        let k = self.shown as usize;
        let end = self.new.char_indices().nth(k).map(|(i, _)| i).unwrap_or(self.new.len());
        format!("{}{}{}", self.prefix, &self.new[..end], self.suffix)
    }

    pub fn view(&self, now: f64) -> View {
        let p = self.prefix.chars().count();
        if self.lit(now) {
            let n = self.old.chars().count();
            return View {
                caret: p,
                typed: (p, p),
                doomed: Some((p, p + n)),
                agent: self.agent.clone(),
            };
        }
        let k = self.shown as usize;
        View {
            caret: p + k,
            typed: (p, p + k),
            doomed: None,
            agent: self.agent.clone(),
        }
    }

    /// Everything known is on screen.
    fn caught_up(&self) -> bool {
        self.shown as usize >= self.new.chars().count()
    }
}

/// The typing under way and what it needs to start the next.
#[derive(Default)]
pub struct State {
    pub now: Option<Typing>,
    /// What plays next.
    next: VecDeque<Typing>,
    /// Streamed tool calls: (chat, block index) → (call id, tool, JSON so far).
    streams: HashMap<(u64, u64), (String, String, String)>,
    /// Calls that may write files: call id → the file it named, and the
    /// folder before.
    before: HashMap<String, (Option<String>, HashMap<String, Seen>)>,
    /// The files as last looked at, so only changed ones are read again.
    seen: HashMap<String, Seen>,
    /// Files whose last change is the user's, or was played already.
    known: HashMap<String, Option<SystemTime>>,
}

/// A file when it was looked at: when it was written, and its text unless
/// it's long.
#[derive(Clone)]
struct Seen {
    at: Option<SystemTime>,
    text: Option<Arc<str>>,
}

impl State {
    /// The user saved `file` (written at `at`): it isn't the agent's work.
    pub fn mine(&mut self, file: &str, at: Option<SystemTime>) {
        self.known.insert(file.to_string(), at);
    }
}

/// A tool call's top-level string fields from its JSON so far: (key, value,
/// whole). The last value may be cut short; a cut escape is left off.
pub fn fields(json: &str) -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    let mut it = json.chars().peekable();
    // To the object's opening brace.
    for c in it.by_ref() {
        if c == '{' {
            break;
        }
    }
    let skip_ws = |it: &mut std::iter::Peekable<std::str::Chars>| {
        while it.peek().is_some_and(|c| c.is_whitespace() || *c == ',') {
            it.next();
        }
    };
    // A string after its opening quote: (text, closed).
    let string = |it: &mut std::iter::Peekable<std::str::Chars>| -> (String, bool) {
        let mut s = String::new();
        while let Some(c) = it.next() {
            match c {
                '"' => return (s, true),
                '\\' => {
                    let Some(e) = it.next() else { return (s, false) };
                    match e {
                        'n' => s.push('\n'),
                        't' => s.push('\t'),
                        'r' => s.push('\r'),
                        'b' => s.push('\u{8}'),
                        'f' => s.push('\u{c}'),
                        'u' => {
                            let hex: String = it.by_ref().take(4).collect();
                            if hex.len() < 4 {
                                return (s, false);
                            }
                            let Ok(u) = u32::from_str_radix(&hex, 16) else {
                                return (s, false);
                            };
                            // A surrogate pair: the low half follows.
                            if (0xD800..0xDC00).contains(&u) {
                                let rest: String = it.by_ref().take(6).collect();
                                let lo = rest.strip_prefix("\\u").and_then(|h| u32::from_str_radix(h, 16).ok());
                                match lo {
                                    Some(lo) if (0xDC00..0xE000).contains(&lo) => {
                                        let c = 0x10000 + ((u - 0xD800) << 10) + (lo - 0xDC00);
                                        s.extend(char::from_u32(c));
                                    }
                                    _ => return (s, false),
                                }
                            } else {
                                s.extend(char::from_u32(u));
                            }
                        }
                        other => s.push(other),
                    }
                }
                c => s.push(c),
            }
        }
        (s, false)
    };
    loop {
        skip_ws(&mut it);
        match it.next() {
            Some('"') => {}
            _ => break,
        }
        let (key, closed) = string(&mut it);
        if !closed {
            break;
        }
        skip_ws(&mut it);
        if it.next() != Some(':') {
            break;
        }
        skip_ws(&mut it);
        match it.peek() {
            Some('"') => {
                it.next();
                let (v, whole) = string(&mut it);
                out.push((key, v, whole));
                if !whole {
                    break;
                }
            }
            Some(_) => {
                // Not a string (true, a number, an object): skip it.
                let mut depth = 0;
                while let Some(&c) = it.peek() {
                    if depth == 0 && (c == ',' || c == '}') {
                        break;
                    }
                    match c {
                        '{' | '[' => depth += 1,
                        '}' | ']' => depth -= 1,
                        _ => {}
                    }
                    it.next();
                }
            }
            None => break,
        }
    }
    out
}

fn get<'a>(f: &'a [(String, String, bool)], key: &str) -> Option<(&'a str, bool)> {
    f.iter().find(|(k, _, _)| k == key).map(|(_, v, w)| (v.as_str(), *w))
}

/// The tools that write files.
fn writes(tool: &str) -> bool {
    matches!(tool, "Write" | "Edit" | "MultiEdit")
}

/// The tools that may write files without saying which: commands, and the
/// app's that write data.
fn may_write(tool: &str) -> bool {
    writes(tool)
        || matches!(
            tool,
            "Bash" | "PowerShell" | "mcp__opentern__export" | "mcp__opentern__debug_script"
        )
}

/// At most `MOST` of `text`, up to a line's end.
fn cut(text: &str) -> &str {
    if text.len() <= MOST {
        return text;
    }
    let end = (0..=MOST).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
    let end = text[..end].rfind('\n').map_or(end, |i| i + 1);
    &text[..end]
}

/// The part that changed from `old` to `new`, from a line's start: where it
/// starts, and how much at the end is the same.
fn changed(old: &str, new: &str) -> (usize, usize) {
    let pre = old
        .char_indices()
        .zip(new.chars())
        .find(|((_, a), b)| a != b)
        .map(|((i, _), _)| i)
        .unwrap_or(old.len().min(new.len()));
    let pre = old[..pre].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let max_suf = (old.len() - pre).min(new.len() - pre);
    let mut suf = 0;
    let (ob, nb) = (old.as_bytes(), new.as_bytes());
    while suf < max_suf && ob[ob.len() - 1 - suf] == nb[nb.len() - 1 - suf] {
        suf += 1;
    }
    // On a char boundary in both.
    while suf > 0 && (!old.is_char_boundary(old.len() - suf) || !new.is_char_boundary(new.len() - suf)) {
        suf -= 1;
    }
    (pre, suf)
}

impl App {
    /// A file of the Editor's (text it can show), by the path an agent gave.
    fn script_key(&self, path: &str) -> Option<String> {
        let key = super::tools::in_scripts(&self.scripts_dir(), path)?;
        Lang::of_file(&key).filter(|l| *l != Lang::Image).map(|_| key)
    }

    /// The files folder as it is now.
    fn look_over(&mut self) -> HashMap<String, Seen> {
        let dir = self.scripts_dir();
        let mut out = HashMap::new();
        for f in self.explorer_files().into_iter().take(FILES) {
            if Lang::of_file(&f).is_none_or(|l| l == Lang::Image) {
                continue;
            }
            let Ok(meta) = std::fs::metadata(dir.join(&f)) else {
                continue;
            };
            let at = meta.modified().ok();
            let seen = match self.typing.seen.get(&f) {
                Some(s) if s.at == at => s.clone(),
                _ => Seen {
                    at,
                    text: (meta.len() <= KEPT)
                        .then(|| text_of(&dir.join(&f)))
                        .flatten()
                        .map(Arc::from),
                },
            };
            out.insert(f, seen);
        }
        self.typing.seen = out.clone();
        out
    }

    /// Starts the next one waiting, if it can be shown.
    fn typing_next(&mut self) {
        let now = self.egui_ctx.input(|i| i.time);
        while let Some(mut t) = self.typing.next.pop_front() {
            if !self.typing_open(&t.file) {
                continue;
            }
            (t.started, t.last) = (now, now);
            if let Some(d) = self.editor.docs.iter_mut().find(|d| d.key == t.file) {
                d.text = t.text(now).into();
            }
            self.typing.now = Some(t);
            self.egui_ctx.request_repaint();
            return;
        }
    }

    /// Plays `file` going from `old` to `new` (what's on disk), after what's
    /// playing now.
    fn typing_play(&mut self, chat: u64, id: &str, file: String, old: &str, new: &str) {
        if new == old || self.typing.next.len() >= WAITING {
            return;
        }
        // Only the part that changed is typed, and not all of a long one.
        let (pre, suf) = changed(old, new);
        let (gone, part) = (cut(&old[pre..old.len() - suf]), cut(&new[pre..new.len() - suf]));
        if pre + suf > LONGEST {
            return;
        }
        self.typing.next.push_back(Typing {
            file,
            tool: id.to_string(),
            agent: self.claude.tag(chat),
            prefix: old[..pre].to_string(),
            suffix: old[old.len() - suf..].to_string(),
            old: gone.to_string(),
            new: part.to_string(),
            complete: true,
            result: Some(true),
            shown: 0.0,
            started: 0.0,
            last: 0.0,
        });
    }

    /// Opens `file` in the editor, its tab up front. False when
    /// it can't be shown (unsaved changes there).
    fn typing_open(&mut self, file: &str) -> bool {
        // Not over a desk without the Editor: the file is just written.
        // Nor in the place of what they look at.
        let editor = crate::desk::Piece::Tab(crate::shell::Tab::Editor);
        if !self.on_desk(editor) || self.in_the_way(editor) {
            return false;
        }
        self.open_in_editor(file);
        let Some(d) = self.editor.docs.get(self.editor.active).filter(|d| d.key == file) else {
            return false;
        };
        if d.dirty() || d.readonly {
            return false;
        }
        self.layout.tab = Some(crate::shell::Tab::Editor);
        self.last_tab = crate::shell::Tab::Editor;
        true
    }

    /// A streamed tool call began (Claude Code).
    pub(crate) fn typing_start(&mut self, chat: u64, index: u64, id: String, tool: String) {
        if self.agent_anim && writes(&tool) {
            self.typing.streams.insert((chat, index), (id, tool, String::new()));
        }
    }

    /// More of a streamed tool call's JSON.
    pub(crate) fn typing_delta(&mut self, chat: u64, index: u64, more: &str) {
        let Some((id, tool, buf)) = self.typing.streams.get_mut(&(chat, index)) else {
            return;
        };
        buf.push_str(more);
        let (id, tool, f) = (id.clone(), tool.clone(), fields(buf));
        self.typing_feed(chat, &id, &tool, &f, false);
    }

    /// What the call so far says, onto the editor.
    fn typing_feed(&mut self, chat: u64, id: &str, tool: &str, f: &[(String, String, bool)], whole: bool) {
        let now = self.egui_ctx.input(|i| i.time);
        if let Some(t) = self.typing.now.as_mut().filter(|t| t.tool == id) {
            let part = if tool == "Write" { "content" } else { "new_string" };
            if let Some((v, w)) = get(f, part) {
                t.new = v.to_string();
                t.complete = w || whole;
            }
            self.egui_ctx.request_repaint();
            return;
        }
        let Some((path, true)) = get(f, "file_path") else {
            return;
        };
        let Some(file) = self.script_key(path) else { return };
        let (prefix, old, suffix, new, complete) = match tool {
            "Write" => {
                let Some((v, w)) = get(f, "content") else { return };
                (String::new(), String::new(), String::new(), v.to_string(), w)
            }
            "Edit" => {
                // Where it goes is known once old_string is whole.
                let (Some((old, true)), Some((v, w))) = (get(f, "old_string"), get(f, "new_string")) else {
                    return;
                };
                let text = text_of(&self.scripts_dir().join(&file)).unwrap_or_default();
                let Some(at) = text.find(old).filter(|_| !old.is_empty()) else {
                    return;
                };
                (
                    text[..at].to_string(),
                    old.to_string(),
                    text[at + old.len()..].to_string(),
                    v.to_string(),
                    w,
                )
            }
            _ => return,
        };
        self.typing_finish();
        self.typing.next.clear();
        if !self.typing_open(&file) {
            return;
        }
        let agent = self.claude.tag(chat);
        self.typing.now = Some(Typing {
            file,
            tool: id.to_string(),
            agent,
            prefix,
            suffix,
            old,
            new,
            complete: complete || whole,
            result: None,
            shown: 0.0,
            started: now,
            last: now,
        });
        self.egui_ctx.request_repaint();
    }

    /// A whole tool call (every agent): the files are looked over first, to
    /// play what changes from; a streamed one learns its last part.
    pub(crate) fn typing_call(&mut self, chat: u64, id: &str, tool: &str, input: &serde_json::Value) {
        if !may_write(tool) {
            return;
        }
        // What it replaces is kept, shown or not (`editor/past.rs`).
        let named = input["file_path"].as_str().filter(|_| writes(tool));
        let named = named.and_then(|p| super::tools::in_scripts(&self.scripts_dir(), p));
        self.past_call(id, named);
        if !self.agent_anim {
            return;
        }
        self.typing.streams.retain(|_, (i, _, _)| i != id);
        if self.typing.now.as_ref().is_some_and(|t| t.tool == id) {
            let f: Vec<(String, String, bool)> = input
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string(), true)))
                .collect();
            self.typing_feed(chat, id, tool, &f, true);
            return;
        }
        let file = input["file_path"].as_str().and_then(|p| self.script_key(p));
        if writes(tool) && input["file_path"].is_string() && file.is_none() {
            return;
        }
        let was = self.look_over();
        self.typing.before.insert(id.to_string(), (file, was));
    }

    /// A tool call's answer: the file is written (or it isn't, `error`).
    pub(crate) fn typing_answer(&mut self, chat: u64, id: &str, error: bool) {
        self.past_answer(id, !error);
        if let Some(t) = self.typing.now.as_mut().filter(|t| t.tool == id) {
            t.result = Some(!error);
            t.complete = true;
            if error {
                self.typing_finish();
            }
            return;
        }
        let Some((named, was)) = self.typing.before.remove(id) else {
            return;
        };
        // (A command that failed may have written files all the same.)
        if !self.agent_anim || (error && named.is_some()) {
            return;
        }
        let now = self.look_over();
        let dir = self.scripts_dir();
        let mut files: Vec<(Option<SystemTime>, String)> = now
            .iter()
            .filter(|(f, s)| was.get(*f).is_none_or(|w| w.at != s.at))
            .filter(|(f, s)| self.typing.known.get(*f).is_none_or(|k| *k != s.at))
            .map(|(f, s)| (s.at, f.clone()))
            .collect();
        // In the order they were written.
        files.sort();
        for (at, f) in files {
            self.typing.known.insert(f.clone(), at);
            let old = match was.get(&f) {
                None => Arc::from(""),
                // Too long to have been kept: it only reloads.
                Some(w) => match &w.text {
                    Some(t) => t.clone(),
                    None => continue,
                },
            };
            if let Some(new) = text_of(&dir.join(&f)) {
                self.typing_play(chat, id, f, &old, &new);
            }
        }
        if self.typing.now.is_none() {
            self.typing_next();
        }
    }

    /// Moves the typing on (each frame the editor shows).
    pub(crate) fn typing_tick(&mut self) {
        let now = self.egui_ctx.input(|i| i.time);
        let Some(t) = self.typing.now.as_mut() else { return };
        let dt = (now - t.last).clamp(0.0, 0.1);
        t.last = now;
        if !t.lit(now) {
            let left = t.new.chars().count() as f64 - t.shown;
            if left > 0.0 {
                let rate = MIN_RATE.max(left / CATCH_UP);
                t.shown = (t.shown + rate * dt).min(t.new.chars().count() as f64);
            }
        }
        let text = t.text(now);
        let (file, done) = (t.file.clone(), t.complete && t.result.is_some() && t.caught_up());
        match self.editor.docs.iter_mut().find(|d| d.key == file) {
            Some(d) => d.text = text.into(),
            None => {
                self.typing.now = None;
                return;
            }
        }
        if done {
            self.typing_finish();
            self.typing_next();
        } else {
            self.egui_ctx.request_repaint();
        }
    }

    /// Its workspace's files are put away: they go as they are on disk, not
    /// half typed.
    pub(crate) fn typing_over(&mut self) {
        if self.desks.who.is_none() {
            self.typing.next.clear();
            self.typing_finish();
        }
    }

    /// Ends the typing under way: the editor shows the file as it is on
    /// disk (as it was, when the agent's write didn't go through).
    pub(crate) fn typing_finish(&mut self) {
        let Some(t) = self.typing.now.take() else { return };
        let path = self.scripts_dir().join(&t.file);
        let Some(d) = self.editor.docs.iter_mut().find(|d| d.key == t.file) else {
            return;
        };
        if t.result == Some(true)
            && let Ok(text) = encoding::read(&path)
        {
            let at = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            d.reload(text, at);
            self.typing.known.insert(t.file.clone(), at);
            for i in 0..self.scripts.len() {
                if self.scripts[i].file == t.file && self.scripts[i].lang.in_process() {
                    self.compile_pine(i);
                }
            }
        } else {
            d.revert();
        }
    }

    /// The agent is about to add a study: it draws in (`chart/agent.rs`).
    pub(crate) fn agent_adds_study(&mut self) {
        if self.agent_anim {
            let uids = self.chart.studies.iter().map(|s| s.uid).collect();
            self.chart.agent.expect_studies(uids);
            self.egui_ctx.request_repaint();
        }
    }

    /// Where the agent is typing in `file`, if it is.
    pub(crate) fn typing_view(&self, file: &str) -> Option<View> {
        let now = self.egui_ctx.input(|i| i.time);
        self.typing.now.as_ref().filter(|t| t.file == file).map(|t| t.view(now))
    }
}

/// The `agent-type` still's script, then its edit.
const DEMO: &str = "//@version=6\nindicator(\"Agent demo\", overlay = true)\n\nlength = input.int(20, \"Length\")\nmult = input.float(2.0, \"Multiplier\")\n\nbasis = ta.sma(close, length)\ndev = mult * ta.stdev(close, length)\nupper = basis + dev\nlower = basis - dev\n\nplot(basis, \"Basis\", color.orange)\nplot(upper, \"Upper\", color.teal)\nplot(lower, \"Lower\", color.teal)\n";

impl App {
    /// Plays the `agent-type` still: a made-up call streams in a little each
    /// frame, then the file is written and answered, as Claude Code does.
    pub(crate) fn still_type_step(&mut self, step: usize, sent: usize) {
        let dir = self.scripts_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("agent-demo.pine");
        let q = |s: &str| serde_json::to_string(s).unwrap_or_default();
        let p = q(&path.to_string_lossy());
        // Keys in the order the model writes them.
        let calls = [
            ("Write", format!(r#"{{"file_path": {p}, "content": {}}}"#, q(DEMO))),
            (
                "Edit",
                format!(
                    r#"{{"file_path": {p}, "old_string": {}, "new_string": {}}}"#,
                    q("basis = ta.sma(close, length)"),
                    q("// An EMA follows price more closely.\nbasis = ta.ema(close, length)")
                ),
            ),
        ];
        let Some((tool, json)) = calls.get(step) else {
            self.still_type = None;
            return;
        };
        if self.typing.now.is_some() && sent == 0 {
            self.egui_ctx.request_repaint();
            return;
        }
        let id = format!("demo{step}");
        if sent == 0 {
            self.typing_start(0, step as u64, id.clone(), tool.to_string());
        }
        let to = (sent + 6).min(json.len());
        let to = (to..=json.len())
            .find(|k| json.is_char_boundary(*k))
            .unwrap_or(json.len());
        if to > sent {
            self.typing_delta(0, step as u64, &json[sent..to]);
        }
        if to < json.len() {
            self.still_type = Some((step, to));
            self.egui_ctx.request_repaint();
            return;
        }
        let input: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
        self.typing_call(0, &id, tool, &input);
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let new = match *tool {
            "Write" => input["content"].as_str().unwrap_or("").to_string(),
            _ => text.replacen(
                input["old_string"].as_str().unwrap_or(""),
                input["new_string"].as_str().unwrap_or(""),
                1,
            ),
        };
        let _ = std::fs::write(&path, new);
        self.typing_answer(0, &id, false);
        self.still_type = Some((step + 1, 0));
        self.egui_ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::fields;

    /// Half a surrogate pair, or a wrong one, ends what's read there.
    #[test]
    fn a_broken_surrogate_pair_is_left_off() {
        let v = |j: &str| fields(j).first().map(|f| (f.1.clone(), f.2));
        assert_eq!(v(r#"{"a": "x\ud83d\ude00"}"#), Some(("x\u{1F600}".into(), true)));
        assert_eq!(v(r#"{"a": "x\ud83d\u0041y"}"#), Some(("x".into(), false)));
        assert_eq!(v(r#"{"a": "x\ud83d"#), Some(("x".into(), false)));
    }

    #[test]
    fn reads_a_call_cut_anywhere() {
        let full = r#"{"file_path": "/s/a.pine", "old_string": "x = 1", "new_string": "line\n\"q\" \u00e9 \ud83d\ude00", "replace_all": false}"#;
        let f = fields(full);
        assert_eq!(f[0], ("file_path".into(), "/s/a.pine".into(), true));
        assert_eq!(f[2].1, "line\n\"q\" é 😀");
        // Every cut gives a prefix of the whole value, never garbage.
        for k in 0..full.len() {
            if !full.is_char_boundary(k) {
                continue;
            }
            for (key, v, _) in fields(&full[..k]) {
                let whole = f.iter().find(|(kk, _, _)| *kk == key).unwrap();
                assert!(whole.1.starts_with(&v), "{k}: {v:?}");
            }
        }
        assert!(fields(r#"{"content": "abc"#)[0] == ("content".into(), "abc".into(), false));
        assert!(fields(r#"{"content": "ab\"#)[0].1 == "ab");
    }
}
