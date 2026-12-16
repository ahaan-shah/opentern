//! The agent writing code in the Script Editor: when it writes or edits a
//! script, the file opens in the editor and the code types itself in at the
//! agent's caret (its name in a pill beside it), the replaced lines lit red
//! for a moment first.
//!
//! Claude Code streams its tool calls (`--include-partial-messages`), so its
//! code types in as the model writes it: `ToolStart`/`ToolDelta` carry the
//! call's JSON so far, read by [`fields`]. The other agents say what they
//! changed once it's done; then the change plays from the file as it was
//! (read when the call started) to the file as it is.
//!
//! The file on disk is the agent's: this only shows it. While it plays the
//! file can't be edited here; at the end the editor holds exactly what's on
//! disk. Settings → Drawings → "Agent drawing animations" turns it off.

use crate::app::App;
use std::collections::HashMap;

/// How long the replaced text stays lit before it goes.
const LIT: f64 = 0.4;
/// Typing speed, characters a second, at the least.
const MIN_RATE: f64 = 90.0;
/// What's known but not shown yet is caught up within about this long.
const CATCH_UP: f64 = 0.9;

/// One file being typed.
pub struct Typing {
    /// The editor's key for it (its path in the scripts folder).
    pub file: String,
    /// The tool call writing it.
    tool: String,
    pub agent: &'static str,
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
    pub agent: &'static str,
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
                agent: self.agent,
            };
        }
        let k = self.shown as usize;
        View {
            caret: p + k,
            typed: (p, p + k),
            doomed: None,
            agent: self.agent,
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
    /// Streamed tool calls: (chat, block index) → (call id, tool, JSON so far).
    streams: HashMap<(u64, u64), (String, String, String)>,
    /// Calls that write a script: call id → (file, its text before).
    before: HashMap<String, (String, String)>,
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
                                    Some(lo) if rest.len() == 6 => {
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

impl App {
    /// A script in the scripts folder, by the path an agent gave.
    fn script_key(&self, path: &str) -> Option<String> {
        let dir = self.scripts_dir();
        let p = std::path::Path::new(path);
        let rel = if p.is_absolute() { p.strip_prefix(&dir).ok()? } else { p };
        let key = rel.to_string_lossy().replace('\\', "/");
        crate::scripting::Lang::of(&key).map(|_| key)
    }

    /// Opens `file` in the editor, the Script Editor tab up front. False when
    /// it can't be shown (unsaved changes there).
    fn typing_open(&mut self, file: &str) -> bool {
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
                let text = std::fs::read_to_string(self.scripts_dir().join(&file)).unwrap_or_default();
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
        if !self.typing_open(&file) {
            return;
        }
        let agent = self.claude.chat_agent(chat).name();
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

    /// A whole tool call (every agent): a script about to be written is read
    /// first, to play the change from; a streamed one learns its last part.
    pub(crate) fn typing_call(&mut self, chat: u64, id: &str, tool: &str, input: &serde_json::Value) {
        if !self.agent_anim || !writes(tool) {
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
        let Some(path) = input["file_path"].as_str() else {
            return;
        };
        let Some(file) = self.script_key(path) else { return };
        let text = std::fs::read_to_string(self.scripts_dir().join(&file)).unwrap_or_default();
        self.typing.before.insert(id.to_string(), (file, text));
    }

    /// A tool call's answer: the file is written (or it isn't, `error`).
    pub(crate) fn typing_answer(&mut self, chat: u64, id: &str, error: bool) {
        if let Some(t) = self.typing.now.as_mut().filter(|t| t.tool == id) {
            t.result = Some(!error);
            t.complete = true;
            if error {
                self.typing_finish();
            }
            return;
        }
        let Some((file, old)) = self.typing.before.remove(id) else {
            return;
        };
        if error || !self.agent_anim {
            return;
        }
        let Ok(new) = std::fs::read_to_string(self.scripts_dir().join(&file)) else {
            return;
        };
        if new == old {
            return;
        }
        // Only the part that changed is typed.
        let pre = old
            .char_indices()
            .zip(new.chars())
            .find(|((_, a), b)| a != b)
            .map(|((i, _), _)| i)
            .unwrap_or(old.len().min(new.len()));
        // Back to a line start, so a line types in whole.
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
        self.typing_finish();
        if !self.typing_open(&file) {
            return;
        }
        let now = self.egui_ctx.input(|i| i.time);
        let agent = self.claude.chat_agent(chat).name();
        self.typing.now = Some(Typing {
            file,
            tool: id.to_string(),
            agent,
            prefix: old[..pre].to_string(),
            suffix: old[old.len() - suf..].to_string(),
            old: old[pre..old.len() - suf].to_string(),
            new: new[pre..new.len() - suf].to_string(),
            complete: true,
            result: Some(true),
            shown: 0.0,
            started: now,
            last: now,
        });
        self.egui_ctx.request_repaint();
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
            Some(d) => d.text = text,
            None => {
                self.typing.now = None;
                return;
            }
        }
        if done {
            self.typing_finish();
        } else {
            self.egui_ctx.request_repaint();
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
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            d.reload(text, std::fs::metadata(&path).and_then(|m| m.modified()).ok());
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
