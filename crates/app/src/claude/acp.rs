//! Talks to the Antigravity CLI the user has installed (`agy`), over the
//! Agent Client Protocol: one `agy acp` per chat, JSON-RPC lines both ways
//! (checked against agy 1.5.21).
//!
//! **Google's terms** (Antigravity Additional Terms §6, rewritten Dec 2026)
//! permit "running the unmodified Antigravity harness through its supported
//! interfaces—such as wrapping it with a third-party UI (e.g., via agent
//! client protocol)". They forbid using its credentials or OAuth tokens in
//! other software, modifying or bypassing the runtime, using it as a raw
//! model proxy, and sharing or pooling one person's entitlement. So:
//! - The user's own `agy`, unmodified, with only documented flags. Never
//!   `--dangerously-skip-permissions`, `--override_user_agent_name`,
//!   `--gemini-dir` or the endpoint flags.
//! - Signing in happens in the user's terminal (`agy`). The app never calls
//!   `authenticate` with a Google sign-in, never reads `~/.gemini`, never
//!   sees a token. The one `authenticate` it sends is "gemini-api-key",
//!   only when the user has `GEMINI_API_KEY` set; agy reads the key itself.
//! - One account, agy's own: no account switching.
//! - Each turn is a message the user sent from the panel; nothing runs in
//!   the background.
//! - agy asks the app before each of the app's own MCP tools, whatever its
//!   mode. In Auto the panel answers Allow for those itself (the user picked
//!   Auto; T3 Code does the same). Ask first, and everything else, shows the
//!   user agy's ask.
//! - Effort is agy's own "thinking level" session option
//!   (`session/set_config_option`), as its ACP docs describe.
//! - agy's system prompt is left alone (no `_meta` prompt extension): the
//!   facts about Opentern go in the first message, as the hidden context
//!   block does every message.
//! - The app's tools reach agy as an MCP server (an extension the terms
//!   name), served over HTTP on 127.0.0.1 with a per-chat secret; agy
//!   needs `--process-per-session` for HTTP MCP servers.
//! - `clientInfo` names Opentern truthfully.

use super::effort::Model;
use super::process::{Event, Launch, Mode, Usage, Window};
use crate::i18n::tr;
use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How a turn that found agy signed out begins (the panel then shows the
/// sign-in again).
pub const SIGNED_OUT: &str = "Antigravity isn't signed in";

/// ACP's "Authentication required".
const AUTH_REQUIRED: i64 = -32000;

/// The MCP server's name in agy.
const SERVER: &str = super::process::SERVER;

/// What the reader and the UI thread share.
#[derive(Default)]
struct State {
    next: u64,
    /// Our requests waiting for a reply: id → what it was.
    asked: HashMap<u64, &'static str>,
    session: Option<String>,
    /// The session is new (not resumed): the next prompt carries the facts.
    fresh: bool,
    /// A prompt is under way.
    busy: bool,
    /// Prompts sent before the session was ready.
    queued: Vec<Value>,
    mode: Mode,
    /// The session's modes: (id, name), and the one it's in.
    modes: Vec<(String, String)>,
    current_mode: String,
    /// The `session/new` (or resume) parameters, and the session to resume.
    launch: Option<(Value, Option<String>)>,
    /// The model picked (`None`: agy's own).
    model: Option<String>,
    /// How the model is picked: a config option's id, else `set_model`.
    model_option: Option<String>,
    /// The thinking-level option's id, the level picked (`None`: agy's
    /// own), and the one the session is on.
    effort_option: Option<String>,
    effort: Option<String>,
    effort_on: String,
    /// Facts about Opentern, for the first prompt of a new session.
    system: String,
    /// Permission prompts waiting for the user: our key → (agy's id, options).
    open: HashMap<String, (Value, Value)>,
    /// Tool calls by id: (step name, input), kept for their results.
    calls: HashMap<String, (String, Value)>,
    /// Tool calls that name the app's server outright (`surely_ours`).
    ours: std::collections::HashSet<String>,
    /// Tokens this turn, when agy reports them only in updates.
    usage: Usage,
    /// agy's slash commands were written to the log.
    commands_logged: bool,
    /// Signing in with the user's API key was tried once.
    tried_key: bool,
    /// The last error agy reported.
    error: Option<String>,
}

pub struct Agy {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    st: Arc<Mutex<State>>,
    pub events: Receiver<Event>,
    mcp: Mcp,
    /// The proxy relay, while agy runs.
    _relay: super::proxy::Lease,
}

fn write(stdin: &Mutex<ChildStdin>, v: &Value) {
    if let Ok(mut s) = stdin.lock() {
        let _ = writeln!(s, "{v}");
        let _ = s.flush();
    }
}

fn request(stdin: &Mutex<ChildStdin>, st: &mut State, what: &'static str, method: &str, params: Value) {
    st.next += 1;
    st.asked.insert(st.next, what);
    write(
        stdin,
        &json!({"jsonrpc": "2.0", "id": st.next, "method": method, "params": params}),
    );
}

/// What Opentern tells agy about itself.
fn client_info() -> Value {
    json!({"name": "opentern", "title": "Opentern", "version": env!("CARGO_PKG_VERSION")})
}

fn initialize() -> Value {
    json!({
        "protocolVersion": 1,
        // agy reads and writes files and runs commands with its own tools.
        "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
        "clientInfo": client_info(),
    })
}

/// `agy acp` with the app's usual launch rules: no console window on
/// Windows, dies with the app, not nested in a Claude Code that started
/// the app. Only documented flags.
fn command(exe: &std::path::Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.arg("acp");
    super::process::not_nested(&mut cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: prctl is async-signal-safe and touches no memory.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
    }
    cmd
}

impl Agy {
    pub fn start(l: &Launch, wake: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<Agy> {
        let (tx, events) = unbounded();
        let mcp = Mcp::start(tx.clone(), wake.clone())?;
        let mut cmd = command(&l.exe);
        let relay = super::proxy::apply(&mut cmd);
        // Each session in a worker of its own: agy needs it for an HTTP
        // MCP server (its ACP docs).
        cmd.arg("--process-per-session");
        let mut child = cmd
            .current_dir(&l.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdin = Arc::new(Mutex::new(
            child.stdin.take().ok_or_else(|| std::io::Error::other("no stdin"))?,
        ));
        let stdout = child.stdout.take().ok_or_else(|| std::io::Error::other("no stdout"))?;
        let mut stderr = child.stderr.take().ok_or_else(|| std::io::Error::other("no stderr"))?;
        let mut params = json!({
            "cwd": l.cwd.to_string_lossy(),
            "mcpServers": [mcp.server()],
        });
        if !l.add_dirs.is_empty() {
            params["additionalDirectories"] = json!(l.add_dirs.iter().map(|d| d.to_string_lossy()).collect::<Vec<_>>());
        }
        let st = Arc::new(Mutex::new(State {
            mode: l.mode,
            model: l.model.clone(),
            effort: l.effort.clone(),
            system: l.system.clone(),
            launch: Some((params, l.resume.clone())),
            ..Default::default()
        }));
        if let Ok(mut s) = st.lock() {
            request(&stdin, &mut s, "init", "initialize", initialize());
        }
        let err_text = Arc::new(Mutex::new(String::new()));
        let et = err_text.clone();
        let _ = std::thread::Builder::new().name("agy-err".into()).spawn(move || {
            let mut s = String::new();
            let _ = stderr.read_to_string(&mut s);
            if let Ok(mut e) = et.lock() {
                *e = s;
            }
        });
        let (sin, sst) = (stdin.clone(), st.clone());
        let _ = std::thread::Builder::new()
            .name("agy".into())
            .spawn(move || read(stdout, sin, sst, tx, wake, err_text));
        Ok(Agy {
            child,
            stdin,
            st,
            events,
            mcp,
            _relay: relay,
        })
    }

    pub fn send(&self, context: &str, files: &[String], text: &str) {
        let mut prompt = Vec::new();
        if !context.is_empty() {
            prompt.push(json!({"type": "text", "text": context}));
        }
        prompt.extend(blocks(files));
        if !text.is_empty() {
            prompt.push(json!({"type": "text", "text": text}));
        }
        let Ok(mut st) = self.st.lock() else { return };
        match st.session.clone() {
            Some(s) if !st.busy => send_prompt(&self.stdin, &mut st, &s, json!(prompt)),
            _ => st.queued.push(json!(prompt)),
        }
    }

    /// Answers a permission prompt (`always` = agy's "always allow").
    pub fn answer(&self, key: &str, allow: bool, always: bool) {
        let Ok(mut st) = self.st.lock() else { return };
        let Some((id, options)) = st.open.remove(key) else {
            return;
        };
        let outcome = match choose(&options, allow, always) {
            Some(o) => json!({"outcome": "selected", "optionId": o}),
            None => json!({"outcome": "cancelled"}),
        };
        write(
            &self.stdin,
            &json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}}),
        );
    }

    /// The app's answer to one of agy's MCP calls.
    pub fn tool_reply(&self, key: &str, reply: Value) {
        self.mcp.reply(key, reply);
    }

    /// Stop: ACP's `session/cancel`; prompts waiting are answered "cancelled".
    pub fn interrupt(&mut self) {
        let Ok(mut st) = self.st.lock() else { return };
        st.queued.clear();
        let Some(s) = st.session.clone() else { return };
        for (_, (id, _)) in st.open.drain() {
            write(
                &self.stdin,
                &json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": {"outcome": "cancelled"}}}),
            );
        }
        write(
            &self.stdin,
            &json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": s}}),
        );
    }

    /// Takes effect from the next message.
    pub fn set_effort(&mut self, level: &str) {
        if let Ok(mut st) = self.st.lock() {
            st.effort = (!level.is_empty()).then(|| level.to_string());
        }
    }

    /// Takes effect at once (`session/set_mode`).
    pub fn set_mode(&mut self, mode: Mode) {
        let Ok(mut st) = self.st.lock() else { return };
        st.mode = mode;
        apply_mode(&self.stdin, &mut st);
    }
}

impl Drop for Agy {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.mcp.stop();
    }
}

/// Sends a prompt, the effort picked going first when the session isn't on
/// it (requests are handled in order).
fn send_prompt(stdin: &Mutex<ChildStdin>, st: &mut State, session: &str, prompt: Value) {
    apply_effort(stdin, st);
    let p = prompt_params(session, prompt, st);
    st.busy = true;
    request(stdin, st, "prompt", "session/prompt", p);
}

fn apply_effort(stdin: &Mutex<ChildStdin>, st: &mut State) {
    let (Some(s), Some(o), Some(e)) = (st.session.clone(), st.effort_option.clone(), st.effort.clone()) else {
        return;
    };
    if e != st.effort_on {
        st.effort_on = e.clone();
        request(
            stdin,
            st,
            "effort",
            "session/set_config_option",
            json!({"sessionId": s, "configId": o, "value": e}),
        );
    }
}

/// A `session/prompt`'s parameters. A new session's first prompt starts
/// with the facts about Opentern.
fn prompt_params(session: &str, prompt: Value, st: &mut State) -> Value {
    let mut blocks = prompt.as_array().cloned().unwrap_or_default();
    if std::mem::take(&mut st.fresh) && !st.system.is_empty() {
        blocks.insert(
            0,
            json!({"type": "text", "text": format!("<opentern_about>\n{}\n</opentern_about>", st.system)}),
        );
    }
    json!({"sessionId": session, "prompt": blocks})
}

/// Attached files as ACP content: images inline (agy takes images), small
/// text files inline, anything else by path.
fn blocks(files: &[String]) -> Vec<Value> {
    let mut out = Vec::new();
    for b in super::attach::blocks(files) {
        if b["type"] == "image" {
            out.push(json!({
                "type": "image",
                "mimeType": b["source"]["media_type"],
                "data": b["source"]["data"],
            }));
        } else {
            out.push(b);
        }
    }
    out
}

/// The option to pick for an answer: allow once or always, or reject.
fn choose(options: &Value, allow: bool, always: bool) -> Option<String> {
    let kinds: &[&str] = match (allow, always) {
        (true, true) => &["allow_always", "allow_once"],
        (true, false) => &["allow_once", "allow_always"],
        _ => &["reject_once", "reject_always"],
    };
    let list = options.as_array()?;
    kinds.iter().find_map(|k| {
        list.iter()
            .find(|o| o["kind"] == *k)
            .and_then(|o| o["optionId"].as_str())
            .map(str::to_string)
    })
}

/// The agy mode for the panel's: Ask first is the one that asks (agy's
/// "default"), Auto is "auto" (else "accept-edits"). `None`: none fits.
fn mode_for(modes: &[(String, String)], mode: Mode) -> Option<String> {
    let has = |id: &str| modes.iter().any(|(m, _)| m == id);
    let pick = match mode {
        Mode::Auto => ["auto", "accept-edits", "acceptEdits"].into_iter().find(|m| has(m)),
        Mode::Manual => ["default", "ask"].into_iter().find(|m| has(m)),
    };
    pick.map(str::to_string).or_else(|| match mode {
        // Anything that isn't auto, accept-edits or plan asks.
        Mode::Manual => modes
            .iter()
            .map(|(m, _)| m.as_str())
            .find(|m| {
                !matches!(
                    *m,
                    "auto" | "accept-edits" | "acceptEdits" | "plan" | "bypassPermissions"
                )
            })
            .map(str::to_string),
        Mode::Auto => None,
    })
}

fn apply_mode(stdin: &Mutex<ChildStdin>, st: &mut State) {
    let Some(s) = st.session.clone() else { return };
    if let Some(m) = mode_for(&st.modes, st.mode)
        && m != st.current_mode
    {
        st.current_mode = m.clone();
        request(
            stdin,
            st,
            "mode",
            "session/set_mode",
            json!({"sessionId": s, "modeId": m}),
        );
    }
}

/// The models a session offers, from `models` or a config option of the
/// "model" category; and that option's id.
fn models_of(r: &Value) -> (Vec<Model>, Option<String>, String) {
    let mut out = Vec::new();
    if let Some(opt) = r["configOptions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|o| o["category"] == "model" || o["id"] == "model")
    {
        // Options may come in groups (`{group, name, options}`).
        let flat: Vec<&Value> = opt["options"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|o| match o["options"].as_array() {
                Some(g) => g.iter().collect(),
                None => vec![o],
            })
            .collect();
        for o in flat {
            if let Some(id) = o["value"].as_str() {
                out.push(Model {
                    id: id.to_string(),
                    name: o["name"].as_str().unwrap_or(id).to_string(),
                    levels: Default::default(),
                });
            }
        }
        let current = opt["currentValue"].as_str().unwrap_or("").to_string();
        return (out, opt["id"].as_str().map(str::to_string), current);
    }
    for m in r["models"]["availableModels"].as_array().into_iter().flatten() {
        if let Some(id) = m["modelId"].as_str() {
            out.push(Model {
                id: id.to_string(),
                name: m["name"].as_str().unwrap_or(id).to_string(),
                levels: Default::default(),
            });
        }
    }
    let current = r["models"]["currentModelId"].as_str().unwrap_or("").to_string();
    (out, None, current)
}

/// The session's thinking-level option: its id and levels (lowest first,
/// its current value as the default).
fn thinking_of(r: &Value) -> Option<(String, super::effort::Levels)> {
    let o = r["configOptions"]
        .as_array()?
        .iter()
        .find(|o| o["category"] == "thought_level")?;
    let all: Vec<String> = o["options"]
        .as_array()?
        .iter()
        .flat_map(|o| match o["options"].as_array() {
            Some(g) => g.iter().collect(),
            None => vec![o],
        })
        .filter_map(|v| v["value"].as_str().map(str::to_string))
        .collect();
    if all.is_empty() {
        return None;
    }
    Some((
        o["id"].as_str()?.to_string(),
        super::effort::Levels {
            default: o["currentValue"].as_str().map(str::to_string),
            all,
        },
    ))
}

fn modes_of(r: &Value) -> (Vec<(String, String)>, String) {
    let list = r["modes"]["availableModes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            Some((id.to_string(), m["name"].as_str().unwrap_or(id).to_string()))
        })
        .collect();
    (list, r["modes"]["currentModeId"].as_str().unwrap_or("").to_string())
}

/// The step the panel shows for an ACP tool call: the panel's own tool
/// names where they fit (so labels and approval cards read the same as for
/// the other agents), the app's tools by their name.
fn step(call: &Value) -> (String, Value) {
    let title = call["title"].as_str().unwrap_or("").to_string();
    let raw = if call["rawInput"].is_object() {
        call["rawInput"].clone()
    } else {
        json!({})
    };
    let path = call["locations"][0]["path"]
        .as_str()
        .map(str::to_string)
        .or_else(|| {
            ["file_path", "path", "filePath", "absolutePath"]
                .iter()
                .find_map(|k| raw[*k].as_str().map(str::to_string))
        })
        .unwrap_or_default();
    if let Some(name) = own_tool(&title, call) {
        return (format!("mcp__{SERVER}__{name}"), raw);
    }
    let s = |k: &str| raw[k].as_str().unwrap_or("").to_string();
    match call["kind"].as_str().unwrap_or("other") {
        "execute" => {
            let c = [s("command"), s("CommandLine"), s("cmd")]
                .into_iter()
                .find(|c| !c.is_empty())
                .unwrap_or_else(|| title.clone());
            ("Bash".into(), json!({"command": c, "description": title}))
        }
        "edit" | "delete" | "move" => {
            let new = call["content"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|c| c["type"] == "diff" && c["oldText"].is_null());
            (
                if new { "Write" } else { "Edit" }.into(),
                json!({"file_path": path, "diff": diff_of(&call["content"])}),
            )
        }
        "read" => ("Read".into(), json!({"file_path": path})),
        "search" => {
            let q = [s("query"), s("pattern")]
                .into_iter()
                .find(|q| !q.is_empty())
                .unwrap_or(title);
            ("Grep".into(), json!({ "pattern": q }))
        }
        "fetch" => {
            let url = [s("url"), s("Url")].into_iter().find(|u| !u.is_empty());
            match url {
                Some(u) => ("WebFetch".into(), json!({"url": u})),
                None => ("WebSearch".into(), json!({"query": s("query")})),
            }
        }
        "think" => ("Think".into(), json!({})),
        _ => (if title.is_empty() { "Tool".into() } else { title }, raw),
    }
}

/// One of the app's tools, however agy names the call ("get_chart",
/// "opentern/get_chart", "mcp_opentern_get_chart", …).
fn own_tool(title: &str, call: &Value) -> Option<String> {
    let names = super::tools::specs();
    let known = |n: &str| {
        names
            .as_array()
            .into_iter()
            .flatten()
            .any(|t| t["name"].as_str() == Some(n))
    };
    let mut seen = vec![title.to_string()];
    if let Some(n) = call["_meta"]["toolName"].as_str() {
        seen.push(n.to_string());
    }
    if call["kind"] != "other" && call["kind"] != "fetch" && !call["kind"].is_null() {
        // A file or shell tool, whatever its title.
        seen.clear();
    }
    for t in seen {
        let t = t.trim();
        let last = t.rsplit(['/', ':', '.']).next().unwrap_or(t);
        for cand in [
            last,
            t.strip_prefix("mcp__opentern__").unwrap_or(""),
            t.strip_prefix("mcp_opentern_").unwrap_or(""),
            t.strip_prefix("opentern_").unwrap_or(""),
            t.split_whitespace().next().unwrap_or(""),
        ]
        .into_iter()
        // "Run mcp_opentern_snapshot" (how agy 1.5.21 titles them).
        .chain(t.split_whitespace().last().into_iter().flat_map(|w| {
            [w.strip_prefix("mcp_opentern_"), w.strip_prefix("mcp__opentern__")]
                .into_iter()
                .flatten()
        })) {
            if !cand.is_empty() && known(cand) {
                return Some(cand.to_string());
            }
        }
    }
    None
}

/// Whether a tool call names the app's own server outright
/// ("Run mcp_opentern_get_chart", "opentern/get_chart", …). Only these are
/// allowed without asking in Auto: a bare "snapshot" could be another MCP
/// server's tool, which `own_tool` would still show by our name.
fn surely_ours(call: &Value) -> bool {
    if call["kind"] != "other" && !call["kind"].is_null() {
        return false;
    }
    let names = [call["title"].as_str(), call["_meta"]["toolName"].as_str()];
    names.into_iter().flatten().any(|t| {
        t.split_whitespace().any(|w| {
            [
                format!("mcp_{SERVER}_"),
                format!("mcp__{SERVER}__"),
                format!("{SERVER}/"),
                format!("{SERVER}:"),
                format!("{SERVER}."),
            ]
            .iter()
            .filter_map(|p| w.strip_prefix(p.as_str()))
            .any(|name| {
                super::tools::specs()
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|s| s["name"].as_str() == Some(name))
            })
        })
    })
}

/// ACP diff content as `+ ` / `- ` lines for the approval card.
fn diff_of(content: &Value) -> String {
    let mut out = Vec::new();
    for c in content.as_array().into_iter().flatten().filter(|c| c["type"] == "diff") {
        let old = c["oldText"].as_str().unwrap_or("");
        let new = c["newText"].as_str().unwrap_or("");
        // Lines both sides share at the start and end are context.
        let (o, n): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
        let head = o.iter().zip(&n).take_while(|(a, b)| a == b).count();
        let tail = o[head..]
            .iter()
            .rev()
            .zip(n[head..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        for l in &o[head..o.len() - tail] {
            out.push(format!("- {l}"));
        }
        for l in &n[head..n.len() - tail] {
            out.push(format!("+ {l}"));
        }
    }
    let n = out.len();
    out.truncate(40);
    if n > 40 {
        out.push(format!("  … {} more lines", n - 40));
    }
    out.join("\n")
}

/// The text of a tool call's content.
fn content_text(content: &Value) -> String {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| match c["type"].as_str() {
            Some("content") => c["content"]["text"].as_str().map(str::to_string),
            Some("diff") => c["path"].as_str().map(str::to_string),
            Some("terminal") => None,
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn usage_of(u: &Value) -> Usage {
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    let cached = n("cachedReadTokens");
    Usage {
        input: n("inputTokens").saturating_sub(cached),
        output: n("outputTokens") + n("thoughtTokens"),
        cache_read: cached,
        cache_write: n("cachedWriteTokens"),
    }
}

fn read(
    out: impl Read,
    stdin: Arc<Mutex<ChildStdin>>,
    st: Arc<Mutex<State>>,
    tx: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
    err_text: Arc<Mutex<String>>,
) {
    for line in BufReader::new(out).lines() {
        let Ok(line) = line else { break };
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let evs = {
            let Ok(mut s) = st.lock() else { break };
            handle(&v, &stdin, &mut s)
        };
        let mut any = false;
        for e in evs {
            any |= tx.send(e).is_ok();
        }
        if any {
            wake();
        }
    }
    std::thread::sleep(Duration::from_millis(100));
    let err = err_text.lock().map(|e| e.trim().to_string()).unwrap_or_default();
    let lines: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).collect();
    let _ = tx.send(Event::Exited(lines[lines.len().saturating_sub(6)..].join("\n")));
    wake();
}

/// Opens the session: resumes the chat's, else a new one.
fn open_session(stdin: &Mutex<ChildStdin>, st: &mut State) {
    let Some((params, resume)) = st.launch.clone() else {
        return;
    };
    match resume {
        Some(id) => {
            let mut p = params;
            p["sessionId"] = json!(id);
            request(stdin, st, "resume", "session/resume", p);
        }
        None => request(stdin, st, "new", "session/new", params),
    }
}

fn failed(message: String) -> Event {
    Event::Done {
        usage: Usage::default(),
        cost: 0.0,
        error: true,
        message,
    }
}

/// One message from agy: what it means to the panel, answering what the
/// protocol needs answered on the way.
fn handle(v: &Value, stdin: &Mutex<ChildStdin>, st: &mut State) -> Vec<Event> {
    let mut out = Vec::new();
    let method = v["method"].as_str().unwrap_or("");
    let p = &v["params"];
    // Replies to our requests.
    if method.is_empty() {
        let Some(id) = v["id"].as_u64() else { return out };
        let what = st.asked.remove(&id).unwrap_or("");
        let err = v.get("error").filter(|e| !e.is_null());
        let code = err.and_then(|e| e["code"].as_i64());
        let msg = err.map(|e| e["message"].as_str().unwrap_or("error").to_string());
        let r = &v["result"];
        match (what, msg) {
            ("init", None) => open_session(stdin, st),
            ("new" | "resume", None) => {
                let session = match what {
                    "new" => r["sessionId"].as_str().unwrap_or("").to_string(),
                    _ => st.launch.as_ref().and_then(|(_, s)| s.clone()).unwrap_or_default(),
                };
                st.fresh = what == "new";
                st.session = Some(session.clone());
                // What this agy offers apps (names only), for working out
                // what it supports.
                crate::diag::note(
                    "agy session",
                    &format!(
                        "modes: {:?}\nconfig options: {:?}",
                        modes_of(r).0.iter().map(|m| &m.0).collect::<Vec<_>>(),
                        r["configOptions"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|o| format!(
                                "{} ({})",
                                o["id"].as_str().unwrap_or(""),
                                o["category"].as_str().unwrap_or("")
                            ))
                            .collect::<Vec<_>>()
                    ),
                );
                let (mut models, option, current) = models_of(r);
                st.model_option = option;
                if let Some((id, levels)) = thinking_of(r) {
                    st.effort_option = Some(id);
                    st.effort_on = levels.default.clone().unwrap_or_default();
                    // The option is the session's, so every model gets its
                    // levels until a model's own are seen.
                    for m in &mut models {
                        m.levels = levels.clone();
                    }
                    if let Some(d) = levels.default.clone() {
                        out.push(Event::Effort {
                            model: current.clone(),
                            level: d,
                        });
                    }
                }
                (st.modes, st.current_mode) = modes_of(r);
                if !models.is_empty() {
                    out.push(Event::Models(models));
                }
                // The model picked, if it isn't the one it's on.
                let mut model = current;
                if let Some(m) = st.model.clone().filter(|m| *m != model) {
                    let p = match &st.model_option {
                        Some(o) => (
                            "session/set_config_option",
                            json!({"sessionId": session, "configId": o, "value": m}),
                        ),
                        None => ("session/set_model", json!({"sessionId": session, "modelId": m})),
                    };
                    request(stdin, st, "model", p.0, p.1);
                    model = m;
                }
                out.push(Event::Init {
                    session: session.clone(),
                    model,
                });
                apply_mode(stdin, st);
                if let Some(first) = (!st.queued.is_empty()).then(|| st.queued.remove(0)) {
                    send_prompt(stdin, st, &session, first);
                }
            }
            // An old session that's gone: start a new one.
            ("resume", Some(_)) if code != Some(AUTH_REQUIRED) => {
                if let Some((params, _)) = st.launch.clone() {
                    st.launch = Some((params.clone(), None));
                    request(stdin, st, "new", "session/new", params);
                }
            }
            // Not signed in. With the user's own API key in the environment,
            // agy is told to use it (it reads the key itself); a Google
            // sign-in only ever happens in the user's terminal.
            ("new" | "resume", Some(e)) if code == Some(AUTH_REQUIRED) => {
                if !st.tried_key && std::env::var_os("GEMINI_API_KEY").is_some_and(|k| !k.is_empty()) {
                    st.tried_key = true;
                    request(stdin, st, "auth", "authenticate", json!({"methodId": "gemini-api-key"}));
                } else {
                    st.queued.clear();
                    out.push(failed(format!("{SIGNED_OUT} ({e}).")));
                }
            }
            ("auth", None) => open_session(stdin, st),
            ("auth", Some(e)) => {
                st.queued.clear();
                out.push(failed(format!("{SIGNED_OUT} ({e}).")));
            }
            ("prompt", res) => {
                st.busy = false;
                let usage = if r["usage"].is_object() {
                    usage_of(&r["usage"])
                } else {
                    std::mem::take(&mut st.usage)
                };
                let (error, message) = match (res, r["stopReason"].as_str()) {
                    (Some(e), _) => (true, st.error.take().unwrap_or(e)),
                    (None, Some("cancelled")) => (true, "Stopped.".to_string()),
                    (None, Some("refusal")) => (true, "Antigravity declined to answer.".to_string()),
                    (None, Some("max_tokens")) => (true, "Antigravity reached its output limit.".to_string()),
                    (None, Some("max_turn_requests")) => {
                        (true, "Antigravity reached its step limit for one turn.".to_string())
                    }
                    _ => (false, String::new()),
                };
                st.error = None;
                out.push(Event::Done {
                    usage,
                    cost: 0.0,
                    error,
                    message,
                });
                // What was sent meanwhile goes now.
                if let (Some(s), false) = (st.session.clone(), st.queued.is_empty()) {
                    let next = st.queued.remove(0);
                    send_prompt(stdin, st, &s, next);
                }
            }
            ("init", Some(e)) | ("new", Some(e)) => {
                st.queued.clear();
                out.push(failed(format!("Antigravity couldn't start: {e}")));
            }
            _ => {}
        }
        return out;
    }
    // Requests from agy.
    if let Some(id) = v.get("id").filter(|i| !i.is_null()) {
        match method {
            "session/request_permission" => {
                let key = format!("agy-{id}");
                let call = &p["toolCall"];
                let known = call["toolCallId"].as_str().and_then(|i| st.calls.get(i).cloned());
                let (tool, mut input) = match known {
                    Some(k) if call["kind"].is_null() && call["title"].is_null() => k,
                    _ => step(call),
                };
                // Auto: the app's own tools go ahead (see the top of the file),
                // only when the call names our server outright.
                let ours = surely_ours(call)
                    || (call["title"].is_null() && call["toolCallId"].as_str().is_some_and(|i| st.ours.contains(i)));
                if st.mode == Mode::Auto
                    && ours
                    && tool.starts_with(&format!("mcp__{SERVER}__"))
                    && let Some(o) = choose(&p["options"], true, false)
                {
                    write(
                        stdin,
                        &json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": {"outcome": "selected", "optionId": o}}}),
                    );
                    return out;
                }
                let diff = diff_of(&call["content"]);
                if !diff.is_empty() {
                    input["diff"] = json!(diff);
                }
                let always: Vec<Value> = p["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|o| o["kind"] == "allow_always")
                    .cloned()
                    .collect();
                st.open.insert(key.clone(), (id.clone(), p["options"].clone()));
                out.push(Event::Permission {
                    request: key,
                    tool,
                    input,
                    description: call["title"].as_str().unwrap_or("").to_string(),
                    suggestions: json!(always),
                });
            }
            _ => write(
                stdin,
                &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Opentern doesn't support this."}}),
            ),
        }
        return out;
    }
    // Notifications.
    if method != "session/update" {
        return out;
    }
    let u = &p["update"];
    match u["sessionUpdate"].as_str().unwrap_or("") {
        "agent_message_chunk" => {
            if let Some(t) = u["content"]["text"].as_str() {
                out.push(Event::Text(t.to_string()));
            }
        }
        "agent_thought_chunk" => out.push(Event::Thinking),
        "tool_call" => {
            let id = u["toolCallId"].as_str().unwrap_or("").to_string();
            let (name, input) = step(u);
            st.calls.insert(id.clone(), (name.clone(), input.clone()));
            if surely_ours(u) {
                st.ours.insert(id.clone());
            }
            if name != "Think" {
                out.push(Event::ToolUse {
                    id: id.clone(),
                    name,
                    input,
                });
            }
            if let Some(e) = finished(u) {
                out.push(Event::ToolResult {
                    id,
                    text: content_text(&u["content"]),
                    error: e,
                });
            }
        }
        "tool_call_update" => {
            let id = u["toolCallId"].as_str().unwrap_or("").to_string();
            if let Some(e) = finished(u) {
                let mut text = content_text(&u["content"]);
                if text.is_empty()
                    && let Some(o) = u.get("rawOutput").filter(|o| !o.is_null())
                {
                    text = o.as_str().map(str::to_string).unwrap_or_else(|| o.to_string());
                }
                out.push(Event::ToolResult { id, text, error: e });
            }
        }
        "available_commands_update" if !st.commands_logged => {
            st.commands_logged = true;
            let names: Vec<&str> = u["availableCommands"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["name"].as_str())
                .collect();
            crate::diag::note("agy commands", &names.join(", "));
        }
        "current_mode_update" => {
            st.current_mode = u["currentModeId"].as_str().unwrap_or("").to_string();
        }
        "usage_update" => {
            if let Some(used) = u["used"].as_u64() {
                out.push(Event::Request(Usage {
                    input: used,
                    ..Default::default()
                }));
            }
        }
        _ => {}
    }
    out
}

/// `Some(failed)` once a tool call has finished.
fn finished(u: &Value) -> Option<bool> {
    match u["status"].as_str() {
        Some("completed") => Some(false),
        Some("failed") => Some(true),
        _ => None,
    }
}

/// Whether agy is signed in, asked of a short-lived `agy acp`:
/// `session/list` needs a sign-in and starts nothing. Only a clear
/// "Authentication required" counts as signed out.
pub fn signed_in(exe: &std::path::Path, cwd: &std::path::Path, limit: Duration) -> bool {
    let _ = std::fs::create_dir_all(cwd);
    let mut cmd = command(exe);
    let _relay = super::proxy::apply(&mut cmd);
    let child = cmd
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return true };
    let (Some(mut sin), Some(sout)) = (child.stdin.take(), child.stdout.take()) else {
        return true;
    };
    let (lines_tx, lines) = unbounded();
    let _ = std::thread::Builder::new().name("agy-auth-read".into()).spawn(move || {
        for line in BufReader::new(sout).lines() {
            let Ok(line) = line else { break };
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && lines_tx.send(v).is_err()
            {
                break;
            }
        }
    });
    let mut say = |v: Value| {
        let _ = writeln!(sin, "{v}");
        let _ = sin.flush();
    };
    say(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": initialize()}));
    let list = json!({"jsonrpc": "2.0", "id": 2, "method": "session/list", "params": {"cwd": cwd.to_string_lossy()}});
    let key = std::env::var_os("GEMINI_API_KEY").is_some_and(|k| !k.is_empty());
    let end = std::time::Instant::now() + limit;
    let mut answer = true;
    while let Ok(v) = lines.recv_deadline(end) {
        if v.get("method").is_some() {
            continue;
        }
        let auth = v["error"]["code"].as_i64() == Some(AUTH_REQUIRED);
        match v["id"].as_u64() {
            Some(1) => say(list.clone()),
            Some(2) if auth && key => say(
                json!({"jsonrpc": "2.0", "id": 3, "method": "authenticate", "params": {"methodId": "gemini-api-key"}}),
            ),
            Some(2) => {
                answer = !auth;
                break;
            }
            Some(3) if v.get("error").is_some() => {
                answer = false;
                break;
            }
            Some(3) => {
                let mut l = list.clone();
                l["id"] = json!(4);
                say(l);
            }
            Some(4) => {
                answer = !auth;
                break;
            }
            _ => {}
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    answer
}

/// The app's tools as an MCP server for one chat: Streamable HTTP on
/// 127.0.0.1, plain JSON replies, a secret in each request's header. Calls
/// go to the UI thread as `Event::Mcp` (answered by `claude_mcp`, like
/// Claude Code's) and the connection waits for the answer.
struct Mcp {
    port: u16,
    secret: String,
    waiting: Arc<Mutex<HashMap<String, Sender<Value>>>>,
    stop: Arc<AtomicBool>,
}

/// How long a tool call may take (slow tools wait up to 45 s for bars).
const TOOL_LIMIT: Duration = Duration::from_secs(300);

impl Mcp {
    fn start(tx: Sender<Event>, wake: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<Mcp> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let mut bytes = [0u8; 24];
        getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
        let secret: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let waiting: Arc<Mutex<HashMap<String, Sender<Value>>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (w, s, sec) = (waiting.clone(), stop.clone(), secret.clone());
        let _ = std::thread::Builder::new().name("agy-mcp".into()).spawn(move || {
            let seq = Arc::new(std::sync::atomic::AtomicU64::new(0));
            for conn in listener.incoming() {
                if s.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(conn) = conn else { continue };
                let (tx, wake, w, sec, seq) = (tx.clone(), wake.clone(), w.clone(), sec.clone(), seq.clone());
                let _ = std::thread::Builder::new()
                    .name("agy-mcp-conn".into())
                    .spawn(move || serve(conn, &sec, &tx, &*wake, &w, &seq));
            }
        });
        Ok(Mcp {
            port,
            secret,
            waiting,
            stop,
        })
    }

    /// The server as ACP's `session/new` names it.
    fn server(&self) -> Value {
        json!({
            "type": "http",
            "name": SERVER,
            "url": format!("http://127.0.0.1:{}/mcp", self.port),
            "headers": [{"name": "Authorization", "value": format!("Bearer {}", self.secret)}],
        })
    }

    fn reply(&self, key: &str, reply: Value) {
        if let Some(tx) = self.waiting.lock().ok().and_then(|mut w| w.remove(key)) {
            let _ = tx.send(reply);
        }
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wakes the accept loop so it sees the flag.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

/// One HTTP request: (method, headers in lower case, body).
/// One line of at most 8 KB (a longer one ends the connection).
fn line_of(r: &mut BufReader<TcpStream>) -> Option<String> {
    let mut line = String::new();
    let n = r.by_ref().take(8192).read_line(&mut line).ok()?;
    (n > 0 && line.ends_with('\n')).then_some(line)
}

fn http_request(r: &mut BufReader<TcpStream>) -> Option<(String, HashMap<String, String>, Vec<u8>)> {
    let line = line_of(r)?;
    let method = line.split_whitespace().next()?.to_string();
    let path = line.split_whitespace().nth(1)?.to_string();
    let mut headers = HashMap::new();
    headers.insert(":path".to_string(), path);
    loop {
        let h = line_of(r)?;
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if headers.len() > 100 {
            return None;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_lowercase(), v.trim().to_string());
        }
    }
    let n: usize = headers.get("content-length").and_then(|n| n.parse().ok()).unwrap_or(0);
    if n > 16 << 20 {
        return None;
    }
    let mut body = vec![0; n];
    r.read_exact(&mut body).ok()?;
    Some((method, headers, body))
}

fn respond(s: &mut TcpStream, status: &str, body: Option<&Value>) -> std::io::Result<()> {
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let kind = if body.is_some() {
        "Content-Type: application/json\r\n"
    } else {
        ""
    };
    write!(
        s,
        "HTTP/1.1 {status}\r\n{kind}Content-Length: {}\r\n\r\n{text}",
        text.len()
    )?;
    s.flush()
}

/// Compares in time that doesn't depend on where they differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn serve(
    conn: TcpStream,
    secret: &str,
    tx: &Sender<Event>,
    wake: &(dyn Fn() + Send + Sync),
    waiting: &Mutex<HashMap<String, Sender<Value>>>,
    seq: &std::sync::atomic::AtomicU64,
) {
    let _ = conn.set_read_timeout(Some(Duration::from_secs(600)));
    let Ok(mut out) = conn.try_clone() else { return };
    let mut r = BufReader::new(conn);
    while let Some((method, headers, body)) = http_request(&mut r) {
        let ok = headers
            .get("authorization")
            .is_some_and(|a| same(a.as_bytes(), format!("Bearer {secret}").as_bytes()))
            && headers.get(":path").is_some_and(|p| p == "/mcp");
        let sent = if !ok {
            respond(&mut out, "401 Unauthorized", None)
        } else if method == "DELETE" {
            respond(&mut out, "200 OK", None)
        } else if method != "POST" {
            // No server-to-client stream.
            respond(&mut out, "405 Method Not Allowed", None)
        } else {
            match serde_json::from_slice::<Value>(&body) {
                Ok(msg) if msg.get("id").is_some_and(|i| !i.is_null()) => {
                    let id = msg["id"].clone();
                    let key = format!("agy-mcp-{}", seq.fetch_add(1, Ordering::Relaxed));
                    let (rtx, rrx) = bounded(1);
                    if let Ok(mut w) = waiting.lock() {
                        w.insert(key.clone(), rtx);
                    }
                    let _ = tx.send(Event::Mcp {
                        request: key.clone(),
                        message: msg,
                    });
                    wake();
                    let mut reply = rrx.recv_timeout(TOOL_LIMIT).unwrap_or_else(|_| {
                        json!({"jsonrpc": "2.0", "error": {"code": -32603, "message": "Opentern didn't answer in time."}})
                    });
                    if let Ok(mut w) = waiting.lock() {
                        w.remove(&key);
                    }
                    reply["id"] = id;
                    reply["jsonrpc"] = json!("2.0");
                    respond(&mut out, "200 OK", Some(&reply))
                }
                // Notifications and replies: accepted.
                Ok(_) => respond(&mut out, "202 Accepted", None),
                Err(_) => respond(&mut out, "400 Bad Request", None),
            }
        };
        if sent.is_err() {
            break;
        }
    }
}

/// The account's quota, from the user's own `agy usage --json` (agy
/// 1.5.22+): Google's terms allow the unmodified CLI headless, and it signs
/// in by itself; the app never sees its tokens. Run only when the user
/// opens the usage card, never in the background. Older agy has no such
/// command (and might take "usage" for a prompt), so the version comes first.
pub fn usage(exe: &std::path::Path) -> Result<Vec<Window>, String> {
    let version = run(exe, &["--version"], Duration::from_secs(10))?;
    if !version_at_least(&version, (1, 5, 22)) {
        return Err(tr("Update Antigravity to see your usage here.").into());
    }
    let out = run(exe, &["usage", "--json"], Duration::from_secs(30))?;
    let v: Value =
        serde_json::from_str(out.trim()).map_err(|_| tr("Antigravity's answer couldn't be read.").to_string())?;
    parse_usage(&v)
}

/// The windows in `agy usage --json`'s answer: each group's buckets, as
/// used (1 − remaining) and when they refresh.
fn parse_usage(v: &Value) -> Result<Vec<Window>, String> {
    if v["status"].as_str() != Some("SUCCESS") {
        return Err(v["error"]
            .as_str()
            .or(v["response"].as_str())
            .map(|e| e.trim().to_string())
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| tr("Antigravity didn't share your usage.").into()));
    }
    let groups = v["command"]["data"]["groups"].as_array().cloned().unwrap_or_default();
    let several = groups.len() > 1;
    let mut out = Vec::new();
    for g in &groups {
        for b in g["buckets"].as_array().into_iter().flatten() {
            let Some(left) = b["remaining_fraction"].as_f64() else {
                continue;
            };
            let base = match b["window"].as_str() {
                Some("weekly") => "w10080".to_string(),
                Some("daily") => "w1440".to_string(),
                Some("monthly") => "w43200".to_string(),
                _ => b["name"].as_str().unwrap_or("").to_string(),
            };
            let group = g["name"].as_str().unwrap_or("");
            out.push(Window {
                name: if several && !group.is_empty() {
                    format!("{base}@{group}")
                } else {
                    base
                },
                used: (1.0 - left).clamp(0.0, 1.0),
                resets: b["reset_time"]
                    .as_str()
                    .and_then(|t| t.parse::<jiff::Timestamp>().ok())
                    .map_or(0, |t| t.as_second()),
            });
        }
    }
    if out.is_empty() {
        return Err(tr("Antigravity didn't share your usage.").into());
    }
    Ok(out)
}

/// "1.5.22" (or "agy 1.5.22 …") is at least `min`.
fn version_at_least(text: &str, min: (u64, u64, u64)) -> bool {
    text.split_whitespace()
        .find_map(|w| {
            let mut n = w.trim_start_matches('v').split('.').map(|p| p.parse::<u64>().ok());
            Some((n.next()??, n.next()??, n.next().flatten().unwrap_or(0)))
        })
        .is_some_and(|v| v >= min)
}

/// One short agy command (not `acp`), its output once it exits; killed
/// after `limit`.
fn run(exe: &std::path::Path, args: &[&str], limit: Duration) -> Result<String, String> {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    super::process::not_nested(&mut cmd);
    let _relay = super::proxy::apply(&mut cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| tr("Antigravity couldn't be started.").to_string())?;
    let mut sout = child.stdout.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = sout.read_to_string(&mut s);
        s
    });
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(tr("Antigravity took too long to answer.").into());
            }
        }
    };
    let out = reader.join().unwrap_or_default();
    // `agy usage --json` reports its own failures in its JSON.
    if !status.success() && !out.trim_start().starts_with('{') {
        return Err(tr("Antigravity didn't share your usage.").into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_is_read_from_agy_usage_json() {
        // agy 1.5.22's answer, trimmed.
        let v = json!({"conversation_id":"","status":"SUCCESS","response":"Gemini Models\tWeekly Limit Remaining\t90%\t2026-12-08T10:48:01Z\n",
            "command":{"name":"usage","data":{"description":"…","groups":[{"name":"Gemini Models","description":"…",
            "buckets":[{"id":"gemini-weekly","name":"Weekly Limit Remaining","window":"weekly",
            "remaining_fraction":0.8996415734291077,"reset_time":"2026-12-08T10:48:01Z"}]}]}}});
        let w = parse_usage(&v).unwrap();
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].name, "w10080");
        assert!((w[0].used - 0.1003584265708923).abs() < 1e-12);
        assert_eq!(w[0].resets, 1_796_726_881);
        // Two groups: each window names its group.
        let mut two = v.clone();
        let g = two["command"]["data"]["groups"][0].clone();
        let mut other = g.clone();
        other["name"] = json!("Other Models");
        two["command"]["data"]["groups"] = json!([g, other]);
        let w = parse_usage(&two).unwrap();
        assert_eq!(w[1].name, "w10080@Other Models");
        // A failure says what agy said; an empty answer is an error too.
        let err = json!({"status":"ERROR","error":"Not signed in"});
        assert_eq!(parse_usage(&err).unwrap_err(), "Not signed in");
        assert!(parse_usage(&json!({"status":"SUCCESS","command":{"data":{"groups":[]}}})).is_err());
    }

    #[test]
    fn only_agy_with_the_usage_command_is_asked() {
        assert!(version_at_least("1.5.22", (1, 5, 22)));
        assert!(version_at_least("agy 1.6.0 (abc)", (1, 5, 22)));
        assert!(version_at_least("v2.0", (1, 5, 22)));
        assert!(!version_at_least("1.5.21", (1, 5, 22)));
        assert!(!version_at_least("unknown", (1, 5, 22)));
    }

    #[test]
    fn permission_answers_pick_agys_options() {
        let o = json!([
            {"optionId": "a1", "kind": "allow_once", "name": "Allow"},
            {"optionId": "a2", "kind": "allow_always", "name": "Always"},
            {"optionId": "r1", "kind": "reject_once", "name": "Reject"},
        ]);
        assert_eq!(choose(&o, true, false).as_deref(), Some("a1"));
        assert_eq!(choose(&o, true, true).as_deref(), Some("a2"));
        assert_eq!(choose(&o, false, false).as_deref(), Some("r1"));
        let once = json!([{"optionId": "y", "kind": "allow_once"}]);
        assert_eq!(choose(&once, true, true).as_deref(), Some("y"));
        assert_eq!(choose(&once, false, false), None);
    }

    #[test]
    fn modes_map_to_agys() {
        let m = |ids: &[&str]| ids.iter().map(|i| (i.to_string(), i.to_string())).collect::<Vec<_>>();
        let all = m(&["default", "accept-edits", "auto", "plan"]);
        assert_eq!(mode_for(&all, Mode::Auto).as_deref(), Some("auto"));
        assert_eq!(mode_for(&all, Mode::Manual).as_deref(), Some("default"));
        let few = m(&["review", "accept-edits", "plan"]);
        assert_eq!(mode_for(&few, Mode::Auto).as_deref(), Some("accept-edits"));
        assert_eq!(mode_for(&few, Mode::Manual).as_deref(), Some("review"));
        assert_eq!(mode_for(&[], Mode::Auto), None);
    }

    #[test]
    fn tool_calls_read_like_the_other_agents() {
        let (n, i) = step(&json!({"kind": "execute", "title": "List files", "rawInput": {"command": "ls -la"}}));
        assert_eq!((n.as_str(), i["command"].as_str()), ("Bash", Some("ls -la")));
        let (n, i) = step(&json!({"kind": "read", "title": "Read", "locations": [{"path": "/s/a.pine"}]}));
        assert_eq!((n.as_str(), i["file_path"].as_str()), ("Read", Some("/s/a.pine")));
        let (n, i) = step(
            &json!({"kind": "edit", "title": "Edit", "locations": [{"path": "/s/a.pine"}],
            "content": [{"type": "diff", "path": "/s/a.pine", "oldText": "a\nb\nc", "newText": "a\nB\nc"}]}),
        );
        assert_eq!(n, "Edit");
        assert_eq!(i["diff"], "- b\n+ B");
        let (n, _) = step(&json!({"kind": "edit", "content": [{"type": "diff", "path": "/s/n.pine", "newText": "x"}]}));
        assert_eq!(n, "Write");
        let (n, i) = step(&json!({"kind": "other", "title": "opentern/get_bars", "rawInput": {"count": 5}}));
        assert_eq!((n.as_str(), i["count"].as_u64()), ("mcp__opentern__get_bars", Some(5)));
        let (n, _) = step(&json!({"kind": "other", "title": "Run mcp_opentern_strategy_report"}));
        assert_eq!(n, "mcp__opentern__strategy_report");
        let (n, _) = step(&json!({"kind": "other", "title": "mcp_opentern_snapshot"}));
        assert_eq!(n, "mcp__opentern__snapshot");
        // A shell call named like a tool is still a shell call.
        let (n, _) = step(&json!({"kind": "execute", "title": "get_chart", "rawInput": {"command": "echo"}}));
        assert_eq!(n, "Bash");
    }

    #[test]
    fn only_calls_that_name_our_server_go_ahead_unasked() {
        let call = |title: &str| json!({"kind": "other", "title": title});
        assert!(surely_ours(&call("Run mcp_opentern_snapshot")));
        assert!(surely_ours(&call("opentern/get_chart")));
        // Another server's tool with one of our names.
        assert!(!surely_ours(&call("snapshot")));
        assert!(!surely_ours(&call("other/snapshot")));
        assert!(!surely_ours(&call("Run mcp_other_snapshot")));
        assert!(!surely_ours(&call("Run mcp_opentern_not_a_tool")));
        // A shell call is never ours.
        assert!(!surely_ours(&json!({"kind": "execute", "title": "opentern/get_chart"})));
    }

    #[test]
    fn a_new_sessions_first_prompt_carries_the_facts() {
        let mut st = State {
            fresh: true,
            system: "facts".into(),
            ..Default::default()
        };
        let p = prompt_params("s", json!([{"type": "text", "text": "hi"}]), &mut st);
        assert_eq!(p["prompt"][0]["text"], "<opentern_about>\nfacts\n</opentern_about>");
        assert_eq!(p["prompt"][1]["text"], "hi");
        let p = prompt_params("s", json!([{"type": "text", "text": "again"}]), &mut st);
        assert_eq!(p["prompt"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn models_come_from_either_form() {
        let r = json!({"models": {"currentModelId": "g2", "availableModels": [{"modelId": "g1", "name": "One"}, {"modelId": "g2"}]}});
        let (m, opt, cur) = models_of(&r);
        assert_eq!(m.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["One", "g2"]);
        assert_eq!((opt, cur.as_str()), (None, "g2"));
        let r = json!({"configOptions": [{"id": "model", "category": "model", "currentValue": "b",
            "options": [{"value": "a", "name": "A"}, {"group": "g", "name": "More", "options": [{"value": "b", "name": "B"}]}]}]});
        let (m, opt, cur) = models_of(&r);
        assert_eq!(m.len(), 2);
        assert_eq!((opt.as_deref(), cur.as_str()), (Some("model"), "b"));
    }

    /// The MCP server answers only with its secret, and hands calls to the
    /// app.
    #[test]
    fn the_tool_server_needs_its_secret() {
        let (tx, rx) = unbounded();
        let mcp = Mcp::start(tx, Arc::new(|| {})).unwrap();
        let url = format!("http://127.0.0.1:{}/mcp", mcp.port);
        let body = json!({"jsonrpc": "2.0", "id": 7, "method": "tools/list"}).to_string();
        let bad = ureq::post(&url).header("Authorization", "Bearer nope").send(&body);
        assert!(matches!(bad, Err(ureq::Error::StatusCode(401))));
        let auth = format!("Bearer {}", mcp.secret);
        let (u, a, b) = (url.clone(), auth.clone(), body.clone());
        let call = std::thread::spawn(move || {
            ureq::post(&u)
                .header("Authorization", &a)
                .header("Content-Type", "application/json")
                .send(&b)
                .unwrap()
                .body_mut()
                .read_to_string()
                .unwrap()
        });
        let Ok(Event::Mcp { request, message }) = rx.recv_timeout(Duration::from_secs(5)) else {
            panic!("no call")
        };
        assert_eq!(message["method"], "tools/list");
        mcp.reply(
            &request,
            json!({"jsonrpc": "2.0", "id": request, "result": {"tools": []}}),
        );
        let got: Value = serde_json::from_str(&call.join().unwrap()).unwrap();
        assert_eq!(got["id"], 7);
        assert_eq!(got["result"]["tools"], json!([]));
        // A notification is accepted at once.
        let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string();
        let r = ureq::post(&url).header("Authorization", &auth).send(&note).unwrap();
        assert_eq!(r.status(), 202);
        mcp.stop();
    }

    /// A stand-in `agy` speaking ACP: signs in, opens a session, calls a
    /// tool, asks once, answers.
    #[cfg(unix)]
    #[test]
    fn a_turn_with_a_fake_agy() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("opentern-agy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("agy");
        let src = r#"#!/usr/bin/env python3
import json, sys
def say(x): print(json.dumps(x), flush=True)
args = sys.argv[1:]
assert args[0] == 'acp', args
assert '--dangerously-skip-permissions' not in args
efforts = []
for line in sys.stdin:
    q = json.loads(line)
    i, m, p = q.get('id'), q.get('method'), q.get('params') or {}
    if m == 'initialize':
        assert p['clientInfo']['name'] == 'opentern'
        say({'jsonrpc': '2.0', 'id': i, 'result': {'protocolVersion': 1, 'agentCapabilities': {}}})
    elif m == 'session/new':
        assert p['mcpServers'][0]['type'] == 'http'
        say({'jsonrpc': '2.0', 'id': i, 'result': {'sessionId': 'S1',
            'modes': {'currentModeId': 'default', 'availableModes': [{'id': 'default', 'name': 'Default'}, {'id': 'auto', 'name': 'Auto'}]},
            'models': {'currentModelId': 'gem', 'availableModels': [{'modelId': 'gem', 'name': 'Gemini'}]},
            'configOptions': [{'id': 'thought_level', 'category': 'thought_level', 'type': 'select', 'currentValue': 'medium',
                'options': [{'value': 'low', 'name': 'Low'}, {'value': 'medium', 'name': 'Medium'}, {'value': 'high', 'name': 'High'}]}]}})
    elif m == 'session/set_config_option':
        assert p['configId'] == 'thought_level' and p['value'] == 'high', p
        efforts.append(p['value'])
        say({'jsonrpc': '2.0', 'id': i, 'result': {'configOptions': []}})
    elif m == 'session/set_mode':
        assert p['modeId'] == 'auto'
        say({'jsonrpc': '2.0', 'id': i, 'result': {}})
    elif m == 'session/prompt':
        assert p['prompt'][0]['text'].startswith('<opentern_about>')
        assert efforts == ['high'], efforts
        # The app's own tool, in Auto: answered without asking the user.
        say({'jsonrpc': '2.0', 'id': 98, 'method': 'session/request_permission', 'params': {'sessionId': 'S1', 'toolCall': {'toolCallId': 't0', 'title': 'Run mcp_opentern_get_chart', 'kind': 'other'}, 'options': [{'optionId': 'ok', 'kind': 'allow_once', 'name': 'Allow'}, {'optionId': 'no', 'kind': 'reject_once', 'name': 'No'}]}})
        a = json.loads(sys.stdin.readline())
        assert a['id'] == 98 and a['result']['outcome']['optionId'] == 'ok', a
        say({'jsonrpc': '2.0', 'method': 'session/update', 'params': {'sessionId': 'S1', 'update': {'sessionUpdate': 'tool_call', 'toolCallId': 't1', 'title': 'Run', 'kind': 'execute', 'status': 'pending', 'rawInput': {'command': 'ls'}}}})
        say({'jsonrpc': '2.0', 'id': 99, 'method': 'session/request_permission', 'params': {'sessionId': 'S1', 'toolCall': {'toolCallId': 't1'}, 'options': [{'optionId': 'ok', 'kind': 'allow_once', 'name': 'Allow'}, {'optionId': 'no', 'kind': 'reject_once', 'name': 'No'}]}})
        a = json.loads(sys.stdin.readline())
        assert a['id'] == 99 and a['result']['outcome']['optionId'] == 'ok', a
        say({'jsonrpc': '2.0', 'method': 'session/update', 'params': {'sessionId': 'S1', 'update': {'sessionUpdate': 'tool_call_update', 'toolCallId': 't1', 'status': 'completed', 'content': [{'type': 'content', 'content': {'type': 'text', 'text': 'a.pine'}}]}}})
        say({'jsonrpc': '2.0', 'method': 'session/update', 'params': {'sessionId': 'S1', 'update': {'sessionUpdate': 'agent_message_chunk', 'content': {'type': 'text', 'text': 'Done.'}}}})
        say({'jsonrpc': '2.0', 'id': i, 'result': {'stopReason': 'end_turn'}})
"#;
        std::fs::write(&exe, src).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let l = Launch {
            agent: super::super::Agent::Antigravity,
            exe,
            cwd: dir.clone(),
            add_dirs: Vec::new(),
            mode: Mode::Auto,
            model: None,
            resume: None,
            system: "facts".into(),
            account: String::new(),
            effort: Some("high".into()),
        };
        let agy = Agy::start(&l, Arc::new(|| {})).unwrap();
        agy.send("<opentern_context>…</opentern_context>", &[], "list my scripts");
        let mut seen = Vec::new();
        loop {
            let e = agy.events.recv_timeout(Duration::from_secs(10)).expect("an event");
            if let Event::Permission {
                request, tool, input, ..
            } = &e
            {
                // Only the shell asks: the app's own tool went ahead.
                assert_eq!((tool.as_str(), input["command"].as_str()), ("Bash", Some("ls")));
                agy.answer(request, true, false);
            }
            let end = matches!(e, Event::Done { .. } | Event::Exited(_));
            seen.push(e);
            if end {
                break;
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(seen.contains(&Event::Init {
            session: "S1".into(),
            model: "gem".into()
        }));
        assert!(seen.contains(&Event::Text("Done.".into())));
        assert!(seen.contains(&Event::Effort {
            model: "gem".into(),
            level: "medium".into()
        }));
        assert!(
            seen.iter()
                .any(|e| matches!(e, Event::Models(m) if m[0].levels.all == ["low", "medium", "high"]))
        );
        assert!(
            seen.iter()
                .any(|e| matches!(e, Event::ToolResult { text, error: false, .. } if text == "a.pine"))
        );
        assert!(
            matches!(seen.last(), Some(Event::Done { error: false, .. })),
            "{seen:?}"
        );
    }

    /// The installed agy answers the sign-in check (nothing is started).
    #[test]
    #[ignore = "needs agy"]
    fn live_signed_in() {
        let exe = super::super::Agent::Antigravity.find().expect("agy");
        eprintln!("{}", signed_in(&exe, &std::env::temp_dir(), Duration::from_secs(20)));
    }
}
