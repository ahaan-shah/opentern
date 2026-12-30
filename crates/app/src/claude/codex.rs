//! Talks to the Codex CLI the user has installed: one `codex app-server`
//! per chat, JSON-RPC lines both ways (the protocol Codex's own IDE
//! extensions use; checked against codex-cli 0.163). The app's tools are
//! the thread's dynamic tools, answered on the UI thread like Claude's MCP
//! calls; approvals come back as requests. Everything is turned into the
//! same `Event`s the panel already shows for Claude Code.

use super::effort::Model;
use super::process::{Event, Launch, Mode, Usage, Window};
use crossbeam_channel::{Receiver, Sender, unbounded};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

fn policy(mode: Mode) -> &'static str {
    match mode {
        // Asks before anything it doesn't know is safe (a chat in a mode
        // Codex hasn't got asks too).
        Mode::Manual | Mode::AcceptEdits | Mode::Plan => "untrusted",
        // Works freely in the scripts folder; asks to go outside it.
        Mode::Auto => "on-request",
    }
}

/// What the reader and the UI thread share.
#[derive(Default)]
struct State {
    next: u64,
    /// Our requests waiting for a reply: id → what it was.
    asked: HashMap<u64, &'static str>,
    thread: Option<String>,
    turn: Option<String>,
    /// Stop was pressed before the turn had begun: it's stopped as it does.
    stop: bool,
    /// Turns sent before the thread was ready.
    queued: Vec<Value>,
    mode: Mode,
    /// The effort picked, sent with each turn.
    effort: Option<String>,
    /// Requests from Codex waiting for the user or the app: our key → its id.
    open: HashMap<String, Value>,
    /// Those of them that ask before an MCP server's tool (answered another
    /// way than commands and changes).
    tools: HashSet<String>,
    /// File changes by item, for their approval cards.
    changes: HashMap<String, Value>,
    /// Commands by item.
    commands: HashMap<String, String>,
    /// Agent messages that streamed (the rest arrive whole).
    streamed: HashSet<String>,
    total: Usage,
    base: Usage,
    error: Option<String>,
    launch: Option<(Value, Option<String>)>,
    /// Pages of the model list so far.
    pages: Vec<Value>,
    /// The user's skills: (name, its file), for `/name` messages.
    skills: Vec<(String, String)>,
}

pub struct Codex {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    st: Arc<Mutex<State>>,
    tx: Sender<Event>,
    pub events: Receiver<Event>,
    /// The proxy relay, while Codex runs.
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
    write(stdin, &json!({"id": st.next, "method": method, "params": params}));
}

impl Codex {
    pub fn start(l: &Launch, wake: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<Codex> {
        let mut cmd = Command::new(&l.exe);
        cmd.arg("app-server");
        super::accounts::apply(&mut cmd, l.agent, &l.account);
        let relay = super::proxy::apply(&mut cmd);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        // If the app dies without closing it, the kernel ends Codex too.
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
        let tools: Vec<Value> = super::surface::surface()
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| {
                json!({
                    "type": "function",
                    "name": t["name"],
                    "description": t["description"],
                    "inputSchema": t["inputSchema"],
                })
            })
            .collect();
        let cwd = l.cwd.to_string_lossy().into_owned();
        let mut start = json!({
            "cwd": cwd,
            "approvalPolicy": policy(l.mode),
            "sandbox": "workspace-write",
            "developerInstructions": l.system,
            "dynamicTools": tools,
        });
        if let Some(m) = &l.model {
            start["model"] = json!(m);
        }
        let st = Arc::new(Mutex::new(State {
            mode: l.mode,
            effort: l.effort.clone(),
            skills: l.skills.clone(),
            launch: Some((start, l.resume.clone())),
            ..Default::default()
        }));
        if let Ok(mut s) = st.lock() {
            request(
                &stdin,
                &mut s,
                "init",
                "initialize",
                json!({
                    "clientInfo": {"name": "opentern", "title": "Opentern", "version": env!("CARGO_PKG_VERSION")},
                    "capabilities": {"experimentalApi": true},
                }),
            );
        }
        let (tx, events) = unbounded();
        let err_text = Arc::new(Mutex::new(String::new()));
        let et = err_text.clone();
        let _ = std::thread::Builder::new().name("codex-err".into()).spawn(move || {
            let mut s = String::new();
            let _ = stderr.read_to_string(&mut s);
            if let Ok(mut e) = et.lock() {
                *e = s;
            }
        });
        let (sin, sst, own) = (stdin.clone(), st.clone(), tx.clone());
        let _ = std::thread::Builder::new()
            .name("codex".into())
            .spawn(move || read(stdout, sin, sst, tx, wake, err_text));
        Ok(Codex {
            child,
            stdin,
            st,
            tx: own,
            events,
            _relay: relay,
        })
    }

    pub fn send(&self, context: &str, files: &[String], text: &str) {
        let mut input = Vec::new();
        if !context.is_empty() {
            input.push(json!({"type": "text", "text": context}));
        }
        let attached = inputs(files);
        input.extend(attached.iter().cloned());
        if !text.is_empty() {
            input.push(json!({"type": "text", "text": text}));
        }
        let Ok(mut st) = self.st.lock() else { return };
        let item = command(text, &st.skills, &attached).unwrap_or_else(|| json!(input));
        match st.thread.clone() {
            Some(thread) => go(&self.stdin, &mut st, &thread, item),
            None => st.queued.push(item),
        }
    }

    /// Answers an approval (`always` = for the rest of this chat).
    pub fn answer(&self, key: &str, allow: bool, always: bool) {
        let Ok(mut st) = self.st.lock() else { return };
        let Some(id) = st.open.remove(key) else { return };
        if st.tools.remove(key) {
            let mut r = json!({"action": if allow { "accept" } else { "decline" }});
            if allow {
                r["content"] = json!({});
            }
            if allow && always {
                r["_meta"] = json!({"persist": "session"});
            }
            return write(&self.stdin, &json!({"id": id, "result": r}));
        }
        let decision = match (allow, always) {
            (true, true) => "acceptForSession",
            (true, false) => "accept",
            _ => "decline",
        };
        write(&self.stdin, &json!({"id": id, "result": {"decision": decision}}));
    }

    /// The app's answer to a tool call, given as an MCP reply.
    pub fn tool_reply(&self, key: &str, reply: &Value) {
        let Ok(mut st) = self.st.lock() else { return };
        let Some(id) = st.open.remove(key) else { return };
        let r = &reply["result"];
        let content = r["content"].as_array().cloned().unwrap_or_default();
        let text: Vec<&str> = content.iter().filter_map(|c| c["text"].as_str()).collect();
        let mut items = vec![json!({"type": "inputText", "text": text.join("\n")})];
        // Pictures (the snapshot tool) go as data URLs.
        for c in content.iter().filter(|c| c["type"] == "image") {
            let (mime, data) = (
                c["mimeType"].as_str().unwrap_or("image/png"),
                c["data"].as_str().unwrap_or(""),
            );
            items.push(json!({"type": "inputImage", "imageUrl": format!("data:{mime};base64,{data}")}));
        }
        let success = !r["isError"].as_bool().unwrap_or(false) && reply.get("error").is_none();
        write(
            &self.stdin,
            &json!({"id": id, "result": {
                "contentItems": items,
                "success": success,
            }}),
        );
    }

    pub fn interrupt(&mut self) {
        let Ok(mut st) = self.st.lock() else { return };
        // Still starting: the message was never sent, so Codex has nothing
        // to say about it.
        if !std::mem::take(&mut st.queued).is_empty() {
            let _ = self.tx.send(super::process::interrupted());
            return;
        }
        st.stop = true;
        stop(&self.stdin, &mut st);
    }

    /// Takes effect from the next message.
    pub fn set_mode(&mut self, mode: Mode) {
        if let Ok(mut st) = self.st.lock() {
            st.mode = mode;
        }
    }

    /// Takes effect from the next message.
    pub fn set_effort(&mut self, level: &str) {
        if let Ok(mut st) = self.st.lock() {
            st.effort = (!level.is_empty()).then(|| level.to_string());
        }
    }
}

/// Stops the turn under way, if Stop was pressed; before it has begun, that
/// waits for `turn/started`.
fn stop(stdin: &Mutex<ChildStdin>, st: &mut State) {
    if let (true, Some(thread), Some(turn)) = (st.stop, st.thread.clone(), st.turn.clone()) {
        st.stop = false;
        let p = json!({"threadId": thread, "turnId": turn});
        request(stdin, st, "interrupt", "turn/interrupt", p);
    }
}

/// Sends a queued or new message: a turn, or one of Codex's own requests
/// (`{"call", "params"}`, from `command`).
fn go(stdin: &Mutex<ChildStdin>, st: &mut State, thread: &str, item: Value) {
    st.stop = false;
    match item["call"].as_str() {
        Some(method) => {
            let mut p = item["params"].clone();
            p["threadId"] = json!(thread);
            request(stdin, st, "command", method, p);
        }
        None => {
            let p = turn(thread, item, st);
            request(stdin, st, "turn", "turn/start", p);
        }
    }
}

/// A `/command` message as Codex takes it: compact and review are its
/// own requests (without files: they take none), a skill goes as a skill
/// input with the files after it. None for plain text.
fn command(text: &str, skills: &[(String, String)], files: &[Value]) -> Option<Value> {
    let (name, args) = super::slash::parse(text)?;
    match name {
        "compact" | "review" if !files.is_empty() => None,
        "compact" => Some(json!({"call": "thread/compact/start", "params": {}})),
        "review" => {
            let target = if args.is_empty() {
                json!({"type": "uncommittedChanges"})
            } else if (7..=40).contains(&args.len()) && args.chars().all(|c| c.is_ascii_hexdigit()) {
                json!({"type": "commit", "sha": args})
            } else {
                json!({"type": "baseBranch", "branch": args})
            };
            Some(json!({"call": "review/start", "params": {"target": target}}))
        }
        _ => {
            let (n, path) = skills.iter().find(|(n, _)| n == name)?;
            let mut input = vec![json!({"type": "skill", "name": n, "path": path})];
            input.extend(files.iter().cloned());
            if !args.is_empty() {
                input.push(json!({"type": "text", "text": args}));
            }
            Some(json!(input))
        }
    }
}

/// The user's skills, asked of a short-lived app server (no request goes
/// to the model). Nothing is sent on a failure.
pub fn skills(exe: std::path::PathBuf, cwd: std::path::PathBuf) -> Receiver<Vec<super::slash::Slash>> {
    let (tx, rx) = unbounded();
    let _ = std::thread::Builder::new().name("codex-skills".into()).spawn(move || {
        let r = ask_once(&exe, &cwd, "skills/list", json!({}), std::time::Duration::from_secs(20));
        if let Some(r) = r {
            let _ = tx.send(super::slash::of_codex_skills(&r));
        }
    });
    rx
}

/// One request to a short-lived app server: its result.
fn ask_once(
    exe: &std::path::Path,
    cwd: &std::path::Path,
    method: &str,
    params: Value,
    limit: std::time::Duration,
) -> Option<Value> {
    let _ = std::fs::create_dir_all(cwd);
    let mut cmd = Command::new(exe);
    super::accounts::apply(
        &mut cmd,
        super::Agent::Codex,
        &super::accounts::current(super::Agent::Codex),
    );
    let _relay = super::proxy::apply(&mut cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .arg("app-server")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let (Some(mut sin), Some(sout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return None;
    };
    let (lines_tx, lines) = unbounded();
    let _ = std::thread::Builder::new()
        .name("codex-once-read".into())
        .spawn(move || {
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
    say(
        json!({"id": 1, "method": "initialize", "params": {"clientInfo": {"name": "opentern", "title": "Opentern", "version": env!("CARGO_PKG_VERSION")}}}),
    );
    let end = std::time::Instant::now() + limit;
    let mut out = None;
    while let Ok(v) = lines.recv_deadline(end) {
        if v.get("method").is_some() {
            continue;
        }
        match v["id"].as_u64() {
            Some(_) if v.get("error").is_some() => break,
            Some(1) => {
                say(json!({"method": "initialized"}));
                say(json!({"id": 2, "method": method, "params": params}));
            }
            Some(2) => {
                out = Some(v["result"].clone());
                break;
            }
            _ => {}
        }
    }
    drop(sin);
    let _ = child.kill();
    let _ = child.wait();
    out
}

/// A `turn/start`'s parameters.
fn turn(thread: &str, input: Value, st: &State) -> Value {
    let mut p = json!({"threadId": thread, "input": input, "approvalPolicy": policy(st.mode)});
    if let Some(e) = &st.effort {
        p["effort"] = json!(e);
    }
    p
}

/// The visible models of `model/list`'s pages, the server's default first
/// (the panel takes the first as the default when nothing else names one).
fn listed(pages: &[Value]) -> Vec<Model> {
    let mut v: Vec<&Value> = pages
        .iter()
        .filter_map(|p| p["data"].as_array())
        .flatten()
        .filter(|m| m["hidden"] != json!(true))
        .collect();
    v.sort_by_key(|m| m["isDefault"] != json!(true));
    v.into_iter()
        .filter_map(|m| {
            let id = m["id"].as_str().filter(|s| !s.is_empty())?;
            Some(Model {
                id: id.to_string(),
                name: m["displayName"].as_str().unwrap_or(id).to_string(),
                levels: super::effort::of_codex(m),
            })
        })
        .collect()
}

/// The parameters for the page after `page`, if there's one.
fn next_page(page: &Value) -> Option<Value> {
    let c = page["nextCursor"].as_str().filter(|c| !c.is_empty())?;
    Some(json!({"cursor": c}))
}

/// The most pages of models read.
const MAX_PAGES: usize = 20;

/// The account's models, asked of a short-lived `codex app-server` (the
/// model menu opened before any chat ran). Empty on any failure.
pub fn models(exe: std::path::PathBuf, cwd: std::path::PathBuf) -> Receiver<Vec<Model>> {
    let (tx, rx) = unbounded();
    let _ = std::thread::Builder::new().name("codex-models".into()).spawn(move || {
        let _ = tx.send(ask_models(&exe, &cwd, std::time::Duration::from_secs(20)));
    });
    rx
}

fn ask_models(exe: &std::path::Path, cwd: &std::path::Path, limit: std::time::Duration) -> Vec<Model> {
    // A new workspace has no scripts folder until something is saved.
    let _ = std::fs::create_dir_all(cwd);
    let mut cmd = Command::new(exe);
    super::accounts::apply(
        &mut cmd,
        super::Agent::Codex,
        &super::accounts::current(super::Agent::Codex),
    );
    let _relay = super::proxy::apply(&mut cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let child = cmd
        .arg("app-server")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return Vec::new() };
    let (Some(mut sin), Some(sout)) = (child.stdin.take(), child.stdout.take()) else {
        return Vec::new();
    };
    // Read on a thread of its own, so a Codex that says nothing is given up
    // on (killing it ends the thread).
    let (lines_tx, lines) = unbounded();
    let _ = std::thread::Builder::new()
        .name("codex-models-read".into())
        .spawn(move || {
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
    say(
        json!({"id": 1, "method": "initialize", "params": {"clientInfo": {"name": "opentern", "title": "Opentern", "version": env!("CARGO_PKG_VERSION")}}}),
    );
    let end = std::time::Instant::now() + limit;
    let mut pages: Vec<Value> = Vec::new();
    let mut whole = false;
    while let Ok(v) = lines.recv_deadline(end) {
        // Only replies: Codex's own requests have ids too.
        if v.get("method").is_some() {
            continue;
        }
        match v["id"].as_u64() {
            Some(_) if v.get("error").is_some() => break,
            Some(1) => {
                say(json!({"method": "initialized"}));
                say(json!({"id": 2, "method": "model/list", "params": {}}));
            }
            Some(id) if id == pages.len() as u64 + 2 => {
                pages.push(v["result"].clone());
                match next_page(&v["result"]) {
                    Some(params) if pages.len() < MAX_PAGES => {
                        say(json!({"id": pages.len() + 2, "method": "model/list", "params": params}));
                    }
                    _ => {
                        whole = true;
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    if whole { listed(&pages) } else { Vec::new() }
}

impl Drop for Codex {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Attached files as Codex inputs: images by path, small text files inline,
/// anything else named so Codex can read it.
fn inputs(files: &[String]) -> Vec<Value> {
    let mut out = Vec::new();
    for b in super::attach::blocks(files) {
        if b["type"] == "image" {
            continue;
        }
        out.push(b);
    }
    // `blocks` names each image in a text block first; Codex reads it from disk.
    for f in files {
        if super::attach::is_image(f) {
            out.push(json!({"type": "localImage", "path": f}));
        }
    }
    out
}

fn text_of(items: &Value) -> String {
    items
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `bash -lc 'ls -la'` (any shell, any path) → `ls -la`.
fn plain_command(c: &str) -> String {
    let mut parts = c.trim().splitn(3, ' ');
    let (Some(shell), Some(flag), Some(rest)) = (parts.next(), parts.next(), parts.next()) else {
        return c.to_string();
    };
    let name = shell.rsplit('/').next().unwrap_or(shell);
    if !name.ends_with("sh") || !matches!(flag, "-c" | "-lc") {
        return c.to_string();
    }
    let r = rest.trim();
    if r.len() >= 2 && r.starts_with('\'') && r.ends_with('\'') {
        return r[1..r.len() - 1].to_string();
    }
    if r.len() >= 2 && r.starts_with('"') && r.ends_with('"') {
        return r[1..r.len() - 1].replace("\\\"", "\"").replace("\\$", "$");
    }
    r.to_string()
}

/// A file change as `+ ` / `- ` lines for the approval card.
fn diff_of(changes: &Value) -> String {
    let mut out = Vec::new();
    for c in changes.as_array().into_iter().flatten() {
        let path = c["path"].as_str().unwrap_or("");
        let diff = c["diff"].as_str().unwrap_or("");
        if changes.as_array().is_some_and(|a| a.len() > 1) {
            out.push(format!("  {}", super::file_name(path)));
        }
        let add = c["kind"]["type"] == "add";
        for l in diff.lines() {
            if add {
                out.push(format!("+ {l}"));
            } else if l.starts_with("+++") || l.starts_with("---") || l.starts_with("@@") {
                continue;
            } else if let Some(x) = l.strip_prefix('+') {
                out.push(format!("+ {x}"));
            } else if let Some(x) = l.strip_prefix('-') {
                out.push(format!("- {x}"));
            } else {
                out.push(format!("  {}", l.strip_prefix(' ').unwrap_or(l)));
            }
        }
    }
    let n = out.len();
    out.truncate(40);
    if n > 40 {
        out.push(format!("  … {} more lines", n - 40));
    }
    out.join("\n")
}

/// A tool step for one of Codex's items (`None`: not shown as a step).
fn step(item: &Value, st: &mut State) -> Option<(String, Value)> {
    let id = item["id"].as_str().unwrap_or("").to_string();
    Some(match item["type"].as_str()? {
        "commandExecution" => {
            let c = plain_command(item["command"].as_str().unwrap_or(""));
            st.commands.insert(id, c.clone());
            ("Bash".into(), json!({"command": c}))
        }
        "fileChange" => {
            let ch = item["changes"].clone();
            st.changes.insert(id, ch.clone());
            let first = ch[0]["path"].as_str().unwrap_or("").to_string();
            let adds = ch
                .as_array()
                .is_some_and(|a| a.iter().all(|c| c["kind"]["type"] == "add"));
            (if adds { "Write" } else { "Edit" }.into(), json!({"file_path": first}))
        }
        "dynamicToolCall" => (
            format!("mcp__opentern__{}", item["tool"].as_str().unwrap_or("")),
            item["arguments"].clone(),
        ),
        "mcpToolCall" => (
            format!(
                "mcp__{}__{}",
                item["server"].as_str().unwrap_or(""),
                item["tool"].as_str().unwrap_or("")
            ),
            item["arguments"].clone(),
        ),
        "webSearch" => ("WebSearch".into(), json!({"query": item["query"]})),
        _ => return None,
    })
}

/// What a finished item returned, and whether it failed.
fn outcome(item: &Value) -> Option<(String, bool)> {
    let failed = matches!(item["status"].as_str(), Some("failed" | "declined"));
    Some(match item["type"].as_str()? {
        "commandExecution" => (
            item["aggregatedOutput"].as_str().unwrap_or("").to_string(),
            failed || item["exitCode"].as_i64().is_some_and(|c| c != 0),
        ),
        "fileChange" => (
            item["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["path"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            failed,
        ),
        "dynamicToolCall" => (
            text_of(&item["contentItems"]),
            failed || item["success"] == json!(false),
        ),
        "mcpToolCall" => match item.get("error").filter(|e| !e.is_null()) {
            Some(e) => (e.to_string(), true),
            None => (text_of(&item["result"]["content"]), failed),
        },
        "webSearch" => (String::new(), failed),
        _ => return None,
    })
}

fn usage_of(v: &Value) -> Usage {
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    Usage {
        input: n("inputTokens").saturating_sub(n("cachedInputTokens")),
        output: n("outputTokens"),
        cache_read: n("cachedInputTokens"),
        cache_write: 0,
    }
}

fn minus(a: &Usage, b: &Usage) -> Usage {
    Usage {
        input: a.input.saturating_sub(b.input),
        output: a.output.saturating_sub(b.output),
        cache_read: a.cache_read.saturating_sub(b.cache_read),
        cache_write: 0,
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
    std::thread::sleep(std::time::Duration::from_millis(100));
    let err = err_text.lock().map(|e| e.trim().to_string()).unwrap_or_default();
    let lines: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).collect();
    let _ = tx.send(Event::Exited(lines[lines.len().saturating_sub(6)..].join("\n")));
    wake();
}

/// One message from Codex: what it means to the panel, answering what the
/// protocol needs answered on the way.
fn handle(v: &Value, stdin: &Mutex<ChildStdin>, st: &mut State) -> Vec<Event> {
    let mut out = Vec::new();
    let method = v["method"].as_str().unwrap_or("");
    let p = &v["params"];
    // Replies to our requests.
    if method.is_empty() {
        let Some(id) = v["id"].as_u64() else { return out };
        let what = st.asked.remove(&id).unwrap_or("");
        let err = v
            .get("error")
            .map(|e| e["message"].as_str().unwrap_or("error").to_string());
        match (what, err) {
            ("init", None) => {
                write(stdin, &json!({"method": "initialized"}));
                request(stdin, st, "models", "model/list", json!({}));
                if let Some((start, resume)) = st.launch.clone() {
                    match resume {
                        Some(thread) => {
                            let mut p = start.clone();
                            if let Some(o) = p.as_object_mut() {
                                o.remove("dynamicTools");
                            }
                            p["threadId"] = json!(thread);
                            request(stdin, st, "resume", "thread/resume", p);
                        }
                        None => request(stdin, st, "start", "thread/start", start),
                    }
                }
            }
            ("start" | "resume", None) => {
                let thread = v["result"]["thread"]["id"].as_str().unwrap_or("").to_string();
                st.thread = Some(thread.clone());
                out.push(Event::Init {
                    session: thread.clone(),
                    model: v["result"]["model"].as_str().unwrap_or("").to_string(),
                });
                // What it runs at by itself.
                if st.effort.is_none()
                    && let (Some(model), Some(level)) =
                        (v["result"]["model"].as_str(), v["result"]["reasoningEffort"].as_str())
                {
                    out.push(Event::Effort {
                        model: model.to_string(),
                        level: level.to_string(),
                    });
                }
                for item in std::mem::take(&mut st.queued) {
                    go(stdin, st, &thread, item);
                }
                // The user's skills, for their `/` commands.
                request(stdin, st, "skills", "skills/list", json!({}));
            }
            ("skills", None) => {
                let list = super::slash::of_codex_skills(&v["result"]);
                st.skills = list.iter().map(|s| (s.name.clone(), s.path.clone())).collect();
                let mut all = super::slash::codex_own();
                all.extend(list);
                out.push(Event::Commands(all));
            }
            ("command", Some(e)) => out.push(Event::Done {
                usage: Usage::default(),
                cost: 0.0,
                error: true,
                message: if e.is_empty() {
                    "Codex couldn't do that.".to_string()
                } else {
                    e.to_string()
                },
            }),
            // An old thread that's gone: start a new one.
            ("resume", Some(_)) => {
                if let Some((start, _)) = st.launch.clone() {
                    request(stdin, st, "start", "thread/start", start);
                }
            }
            ("models", None) => {
                st.pages.push(v["result"].clone());
                match next_page(&v["result"]) {
                    Some(params) if st.pages.len() < MAX_PAGES => {
                        request(stdin, st, "models", "model/list", params);
                    }
                    _ => {
                        let list = listed(&std::mem::take(&mut st.pages));
                        if !list.is_empty() {
                            out.push(Event::Models(list));
                        }
                    }
                }
            }
            ("init" | "start" | "turn", Some(e)) => {
                st.queued.clear();
                out.push(Event::Done {
                    usage: Usage::default(),
                    cost: 0.0,
                    error: true,
                    message: format!("Codex couldn't start: {e}"),
                });
            }
            _ => {}
        }
        return out;
    }
    // Requests from Codex.
    if let Some(id) = v.get("id").filter(|i| !i.is_null()) {
        let key = format!("cx-{id}");
        match method {
            "item/tool/call" => {
                st.open.insert(key.clone(), id.clone());
                out.push(Event::Mcp {
                    request: key.clone(),
                    message: json!({
                        "jsonrpc": "2.0",
                        "id": key,
                        "method": "tools/call",
                        "params": {"name": p["tool"], "arguments": p["arguments"]},
                    }),
                });
            }
            "item/commandExecution/requestApproval" | "execCommandApproval" => {
                st.open.insert(key.clone(), id.clone());
                let item = p["itemId"].as_str().unwrap_or("");
                let command = p["command"]
                    .as_str()
                    .map(plain_command)
                    .or_else(|| st.commands.get(item).cloned())
                    .unwrap_or_default();
                let reason = p["reason"].as_str().unwrap_or("").to_string();
                out.push(Event::Permission {
                    request: key,
                    tool: "Bash".into(),
                    input: json!({"command": command, "description": reason}),
                    description: reason,
                    suggestions: json!(["session"]),
                });
            }
            "item/fileChange/requestApproval" | "applyPatchApproval" => {
                st.open.insert(key.clone(), id.clone());
                let ch = st
                    .changes
                    .get(p["itemId"].as_str().unwrap_or(""))
                    .cloned()
                    .unwrap_or(Value::Null);
                let adds = ch
                    .as_array()
                    .is_some_and(|a| a.iter().all(|c| c["kind"]["type"] == "add"));
                out.push(Event::Permission {
                    request: key,
                    tool: if adds { "Write" } else { "Edit" }.into(),
                    input: json!({"file_path": ch[0]["path"], "diff": diff_of(&ch)}),
                    description: p["reason"].as_str().unwrap_or("").to_string(),
                    suggestions: json!(["session"]),
                });
            }
            // Before a tool of one of the user's own MCP servers.
            "mcpServer/elicitation/request" if p["_meta"]["codex_approval_kind"] == "mcp_tool_call" => {
                st.open.insert(key.clone(), id.clone());
                st.tools.insert(key.clone());
                let m = &p["_meta"];
                let session = m["persist"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|x| x == "session"))
                    || m["persist"] == "session";
                out.push(Event::Permission {
                    request: key,
                    tool: format!(
                        "mcp__{}__{}",
                        p["serverName"].as_str().unwrap_or(""),
                        m["tool_name"].as_str().unwrap_or("")
                    ),
                    input: m["tool_params"].clone(),
                    description: String::new(),
                    suggestions: if session { json!(["session"]) } else { json!([]) },
                });
            }
            // A form or a page a server wants the user to see: not here.
            "mcpServer/elicitation/request" => {
                write(stdin, &json!({"id": id, "result": {"action": "decline"}}));
            }
            "currentTime/read" => {
                let now = jiff::Timestamp::now().as_second();
                write(stdin, &json!({"id": id, "result": {"currentTimeAt": now}}));
            }
            _ => write(
                stdin,
                &json!({"id": id, "error": {"code": -32601, "message": "Opentern doesn't support this."}}),
            ),
        }
        return out;
    }
    // Notifications.
    match method {
        "turn/started" => {
            st.turn = p["turn"]["id"].as_str().map(str::to_string);
            st.base = st.total.clone();
            st.error = None;
            stop(stdin, st);
        }
        // Codex went on with another model for this turn.
        "model/rerouted" if p["threadId"].as_str() == st.thread.as_deref() => {
            if let Some(m) = p["toModel"].as_str() {
                out.push(Event::Answering(m.to_string()));
            }
        }
        "item/started" => {
            let item = &p["item"];
            match item["type"].as_str() {
                Some("agentMessage") => out.push(Event::TextStart),
                Some("reasoning") => out.push(Event::Thinking),
                _ => {
                    if let Some((name, input)) = step(item, st) {
                        out.push(Event::ToolUse {
                            id: item["id"].as_str().unwrap_or("").to_string(),
                            name,
                            input,
                        });
                    }
                }
            }
        }
        "item/agentMessage/delta" => {
            st.streamed.insert(p["itemId"].as_str().unwrap_or("").to_string());
            out.push(Event::Text(p["delta"].as_str().unwrap_or("").to_string()));
        }
        "item/completed" => {
            let item = &p["item"];
            let id = item["id"].as_str().unwrap_or("").to_string();
            if item["type"] == "agentMessage" {
                if !st.streamed.remove(&id) {
                    out.push(Event::Text(item["text"].as_str().unwrap_or("").to_string()));
                }
            } else if item["type"] == "exitedReviewMode" {
                // A review's findings (`/review`).
                out.push(Event::TextStart);
                out.push(Event::Text(item["review"].as_str().unwrap_or("").to_string()));
            } else if item["type"] == "contextCompaction" {
                out.push(Event::Compacted);
            } else if let Some((text, error)) = outcome(item) {
                out.push(Event::ToolResult { id, text, error });
            }
        }
        "thread/tokenUsage/updated" => {
            let u = &p["tokenUsage"];
            st.total = usage_of(&u["total"]);
            let mut last = usage_of(&u["last"]);
            // After a compaction only the total is given.
            if last.context() == 0 {
                last.input = u["last"]["totalTokens"].as_u64().unwrap_or(0);
            }
            if let Some(n) = u["modelContextWindow"].as_u64().filter(|n| *n > 0) {
                out.push(Event::Room(vec![(String::new(), n)]));
            }
            out.push(Event::Request(last));
        }
        "account/rateLimits/updated" => {
            let r = &p["rateLimits"];
            let ws: Vec<Window> = ["primary", "secondary"]
                .iter()
                .filter_map(|k| r.get(*k).filter(|w| w.is_object()))
                .map(|w| Window {
                    name: format!("w{}", w["windowDurationMins"].as_i64().unwrap_or(0)),
                    used: w["usedPercent"].as_f64().unwrap_or(0.0) / 100.0,
                    resets: w["resetsAt"].as_i64().unwrap_or(0),
                })
                .collect();
            if !ws.is_empty() {
                out.push(Event::Limits(ws));
            }
        }
        "error" if p["willRetry"] != json!(true) => {
            st.error = p["error"]["message"].as_str().map(str::to_string);
        }
        "turn/completed" => {
            let turn = &p["turn"];
            st.turn = None;
            let (error, message) = match turn["status"].as_str() {
                Some("interrupted") => (true, super::process::INTERRUPTED.to_string()),
                Some("failed") => (
                    true,
                    turn["error"]["message"]
                        .as_str()
                        .map(str::to_string)
                        .or(st.error.take())
                        .unwrap_or_else(|| "Codex couldn't finish.".into()),
                ),
                _ => (false, String::new()),
            };
            out.push(Event::Done {
                usage: minus(&st.total, &st.base),
                cost: 0.0,
                error,
                message,
            });
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_commands_and_diffs() {
        assert_eq!(plain_command("/bin/bash -lc 'ls -la'"), "ls -la");
        assert_eq!(plain_command("rg foo"), "rg foo");
        assert_eq!(plain_command("/usr/bin/zsh -lc pwd"), "pwd");
        assert_eq!(
            plain_command(r#"/usr/bin/zsh -lc "echo \"hi\" > a.pine""#),
            r#"echo "hi" > a.pine"#
        );
        let ch = json!([{"path": "/s/a.pine", "kind": {"type": "update"}, "diff": "@@ -1 +1 @@\n-a\n+b\n c"}]);
        assert_eq!(diff_of(&ch), "- a\n+ b\n  c");
        let ch = json!([{"path": "/s/hi.txt", "kind": {"type": "add"}, "diff": "hi\n"}]);
        assert_eq!(diff_of(&ch), "+ hi");
    }

    #[test]
    fn slash_commands_become_codex_requests() {
        let skills = [("pdf".to_string(), "/s/pdf/SKILL.md".to_string())];
        let none = |t: &str| command(t, &skills, &[]);
        assert_eq!(none("/compact").unwrap()["call"], "thread/compact/start");
        let r = none("/review").unwrap();
        assert_eq!(
            (r["call"].as_str(), r["params"]["target"]["type"].as_str()),
            (Some("review/start"), Some("uncommittedChanges"))
        );
        assert_eq!(none("/review main").unwrap()["params"]["target"]["branch"], "main");
        assert_eq!(none("/review 9c5f780").unwrap()["params"]["target"]["sha"], "9c5f780");
        let r = none("/pdf make one").unwrap();
        assert_eq!(
            (r[0]["type"].as_str(), r[0]["path"].as_str(), r[1]["text"].as_str()),
            (Some("skill"), Some("/s/pdf/SKILL.md"), Some("make one"))
        );
        assert!(none("/nope").is_none() && none("hello").is_none());
        // Files go with a skill; compact and review take none.
        let file = [json!({"type": "localImage", "path": "/a.png"})];
        let r = command("/pdf make one", &skills, &file).unwrap();
        assert_eq!(
            (r[1]["path"].as_str(), r[2]["text"].as_str()),
            (Some("/a.png"), Some("make one"))
        );
        assert!(command("/review", &skills, &file).is_none());
    }

    #[test]
    fn a_picked_effort_goes_with_each_turn() {
        let mut st = State::default();
        assert!(turn("t", json!([]), &st).get("effort").is_none());
        st.effort = Some("high".into());
        assert_eq!(turn("t", json!([]), &st)["effort"], "high");
    }

    #[cfg(unix)]
    fn started(dir: &std::path::Path, body: &str) -> Codex {
        let l = Launch {
            exe: fake(dir, body),
            agent: super::super::Agent::Codex,
            cwd: dir.to_path_buf(),
            add_dirs: Vec::new(),
            mode: Mode::Auto,
            model: None,
            resume: None,
            system: String::new(),
            account: String::new(),
            effort: None,
            skills: Vec::new(),
        };
        Codex::start(&l, Arc::new(|| {})).unwrap()
    }

    #[cfg(unix)]
    fn end(c: &Codex) -> String {
        loop {
            let e = c
                .events
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("an end");
            if let Event::Done { message, .. } = e {
                return message;
            }
        }
    }

    /// Stop works from the moment a message is sent: before Codex is up
    /// (the message is never sent) and before the turn has begun.
    #[cfg(unix)]
    #[test]
    fn stop_works_before_the_turn_has_begun() {
        let dir = std::env::temp_dir().join(format!("opentern-codex-stop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Never answers.
        let mut c = started(&dir, "    pass\n");
        c.send("", &[], "hello");
        c.interrupt();
        assert_eq!(end(&c), "Interrupted");
        drop(c);
        // Begins the turn half a second after it's asked to.
        let mut c = started(
            &dir,
            r#"    if m == 'initialize': say({'id': i, 'result': {}})
    if m == 'thread/start': say({'id': i, 'result': {'thread': {'id': 't'}, 'model': 'm', 'reasoningEffort': 'low'}})
    if m == 'turn/start':
        time.sleep(0.5)
        say({'method': 'turn/started', 'params': {'turn': {'id': 'u'}}})
    if m == 'turn/interrupt' and p.get('turnId') == 'u': say({'method': 'turn/completed', 'params': {'turn': {'id': 'u', 'status': 'interrupted'}}})
"#,
        );
        c.send("", &[], "hello");
        while c.st.lock().unwrap().thread.is_none() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        c.interrupt();
        assert_eq!(end(&c), "Interrupted");
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Codex asks before the tools of the user's own MCP servers with a
    /// request of its own (as 0.179 sends it), and says how much the model
    /// holds and when it compacts.
    #[cfg(unix)]
    #[test]
    fn other_servers_tools_ask_and_compactions_show() {
        let dir = std::env::temp_dir().join(format!("opentern-codex-asks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let c = started(
            &dir,
            r#"    if m == 'initialize': say({'id': i, 'result': {}})
    if m == 'thread/start': say({'id': i, 'result': {'thread': {'id': 't'}, 'model': 'm', 'reasoningEffort': 'low'}})
    ask = lambda k, meta: say({'id': k, 'method': 'mcpServer/elicitation/request', 'params': {'serverName': 'tiny', 'mode': 'form', '_meta': meta, 'message': 'Allow?', 'requestedSchema': {'type': 'object', 'properties': {}}}})
    tool = {'codex_approval_kind': 'mcp_tool_call', 'persist': ['session', 'always'], 'tool_name': 'write_word', 'tool_params': {'word': 'tern'}}
    if m == 'turn/start':
        say({'method': 'turn/started', 'params': {'turn': {'id': 'u'}}})
        say({'method': 'model/rerouted', 'params': {'threadId': 'other', 'turnId': 'x', 'fromModel': 'm', 'toModel': 'not this', 'reason': 'highRiskCyberActivity'}})
        say({'method': 'model/rerouted', 'params': {'threadId': 't', 'turnId': 'u', 'fromModel': 'm', 'toModel': 'm2', 'reason': 'highRiskCyberActivity'}})
        ask(70, tool)
    if m is None and i in (70, 71, 72):
        say({'method': 'item/agentMessage/delta', 'params': {'itemId': 'a', 'delta': json.dumps(q['result'], sort_keys=True)}})
        if i == 70: ask(71, tool)
        if i == 71: ask(72, None)
        if i == 72:
            say({'method': 'thread/tokenUsage/updated', 'params': {'tokenUsage': {'total': {}, 'last': {'totalTokens': 15522, 'inputTokens': 0}, 'modelContextWindow': 258400}}})
            say({'method': 'item/completed', 'params': {'item': {'type': 'contextCompaction', 'id': 'c'}}})
            say({'method': 'turn/completed', 'params': {'turn': {'id': 'u', 'status': 'completed'}}})
"#,
        );
        c.send("", &[], "hello");
        let (mut asked, mut said, mut room, mut context, mut compacted) = (0, Vec::new(), 0, 0, 0);
        let mut answering = Vec::new();
        loop {
            match c.events.recv_timeout(std::time::Duration::from_secs(20)).unwrap() {
                Event::Permission {
                    request,
                    tool,
                    input,
                    suggestions,
                    ..
                } => {
                    assert_eq!(tool, "mcp__tiny__write_word");
                    assert_eq!(input, json!({"word": "tern"}));
                    assert_eq!(suggestions, json!(["session"]));
                    // Allowed for this chat, then declined.
                    c.answer(&request, asked == 0, asked == 0);
                    asked += 1;
                }
                Event::Text(t) => said.push(t),
                Event::Room(r) => room = r[0].1,
                Event::Request(u) => context = u.context(),
                Event::Compacted => compacted += 1,
                Event::Answering(m) => answering.push(m),
                Event::Done { error, .. } => {
                    assert!(!error);
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(
            said,
            [
                r#"{"_meta": {"persist": "session"}, "action": "accept", "content": {}}"#,
                r#"{"action": "decline"}"#,
                // A form isn't something the panel shows.
                r#"{"action": "decline"}"#,
            ]
        );
        assert_eq!((asked, room, context, compacted), (2, 258_400, 15_522, 1));
        assert_eq!(answering, ["m2"]);
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stand-in `codex` whose replies are `script`'s.
    #[cfg(unix)]
    fn fake(dir: &std::path::Path, body: &str) -> std::path::PathBuf {
        let exe = dir.join("codex");
        let src = format!(
            "#!/usr/bin/env python3\nimport json, sys, time\ndef say(x): print(json.dumps(x), flush=True)\nfor line in sys.stdin:\n    q = json.loads(line)\n    i, m, p = q.get('id'), q.get('method'), q.get('params') or {{}}\n{body}"
        );
        crate::claude::write_exe(&exe, src);
        exe
    }

    #[cfg(unix)]
    fn ask(body: &str, secs: u64) -> Vec<(String, String)> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("opentern-codex-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = fake(&dir, body);
        let list = ask_models(&exe, &dir, std::time::Duration::from_secs(secs));
        let _ = std::fs::remove_dir_all(&dir);
        list.into_iter().map(|m| (m.id, m.name)).collect()
    }

    /// The installed Codex's own list (no model request is made).
    #[test]
    #[ignore = "needs Codex, signed in"]
    fn live_models() {
        let exe = super::super::Agent::Codex.find().expect("codex");
        let list = ask_models(&exe, &std::env::temp_dir(), std::time::Duration::from_secs(20));
        eprintln!("{list:?}");
        assert!(!list.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn every_page_of_models_is_read() {
        let list = ask(
            "    if m == 'initialize':\n        say({'method': 'note', 'params': {}})\n        say({'id': 2, 'method': 'a/request', 'params': {}})\n        say({'id': i, 'result': {}})\n    elif m == 'model/list' and 'cursor' not in p:\n        say({'id': i, 'result': {'data': [{'id': 'old', 'displayName': 'Old'}, {'id': 'secret', 'hidden': True}], 'nextCursor': 'c2'}})\n    elif m == 'model/list':\n        say({'id': i, 'result': {'data': [{'id': 'new', 'displayName': 'New', 'isDefault': True}, {'id': 'plain'}], 'nextCursor': None}})\n",
            20,
        );
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(list, [s("new", "New"), s("old", "Old"), s("plain", "plain")]);
    }

    #[cfg(unix)]
    #[test]
    fn a_codex_that_fails_or_hangs_gives_no_models() {
        let t = std::time::Instant::now();
        assert!(ask("    pass\n", 1).is_empty());
        assert!(t.elapsed().as_secs() < 10);
        assert!(ask("    say({'id': i, 'error': {'message': 'signed out'}})\n", 20).is_empty());
        assert!(ask("    sys.exit(1)\n", 20).is_empty());
        // Half a list isn't one.
        assert!(
            ask(
                "    if m == 'initialize': say({'id': i, 'result': {}})\n    elif 'cursor' not in p and m == 'model/list': say({'id': i, 'result': {'data': [{'id': 'a'}], 'nextCursor': 'x'}})\n    elif m == 'model/list': say({'id': i, 'error': {'message': 'no'}})\n",
                20
            )
            .is_empty()
        );
    }
}
