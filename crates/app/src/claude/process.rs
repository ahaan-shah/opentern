//! Talks to the Claude Code CLI the user has installed: one `claude -p`
//! process per chat, streaming JSON both ways (the same protocol Claude
//! Code's SDKs use). Permission prompts come back to us
//! (`--permission-prompt-tool stdio`), and the app's own tools are an
//! in-process MCP server the CLI reaches over the same pipe (`mcp_message`).

use super::effort::Model;
use crate::i18n::{nt, tr, trf};
use crossbeam_channel::{Receiver, Sender, unbounded};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

/// The MCP server name the app's tools live under (`mcp__opentern__…`).
pub const SERVER: &str = "opentern";

/// Names the app to Claude Code (see `command`).
const CLIENT_APP: &str = "CLAUDE_AGENT_SDK_CLIENT_APP";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    /// Ask first: the agent asks before anything that changes files or
    /// runs commands.
    Manual,
    /// Edits files without asking; asks before commands (Claude Code,
    /// Antigravity).
    AcceptEdits,
    /// The agent's auto mode: it decides what's safe and asks less (the
    /// default, as in a terminal set up that way). OpenCode's Build.
    #[default]
    Auto,
    /// Plans first and changes nothing until the plan is agreed (Claude
    /// Code, Antigravity, OpenCode).
    Plan,
}

impl Mode {
    pub fn cli(self) -> &'static str {
        match self {
            Mode::Manual => "manual",
            Mode::AcceptEdits => "acceptEdits",
            Mode::Auto => "auto",
            Mode::Plan => "plan",
        }
    }

    /// The modes `agent` has, in its own order; Ask first is in every one.
    pub fn offered(agent: super::agent::Agent) -> &'static [Mode] {
        use super::agent::Agent;
        match agent {
            Agent::Claude | Agent::Antigravity => &[Mode::Manual, Mode::AcceptEdits, Mode::Auto, Mode::Plan],
            Agent::Codex => &[Mode::Manual, Mode::Auto],
            Agent::OpenCode => &[Mode::Manual, Mode::Auto, Mode::Plan],
        }
    }

    /// This mode, or the closest one `agent` has (asking more, not less).
    pub fn fit(self, agent: super::agent::Agent) -> Mode {
        let has = Mode::offered(agent);
        if has.contains(&self) {
            return self;
        }
        Mode::Manual
    }
}

pub struct Launch {
    pub agent: super::agent::Agent,
    pub exe: PathBuf,
    /// The workspace's scripts folder: where Claude reads and edits.
    pub cwd: PathBuf,
    /// More folders it may work in (Claude Code's `--add-dir`): the scripts
    /// folder, when a resumed chat started somewhere else.
    pub add_dirs: Vec<PathBuf>,
    pub mode: Mode,
    /// A model id, or `None` for the CLI's default.
    pub model: Option<String>,
    /// The CLI's session (Claude Code) or thread (Codex) id, to continue a chat.
    pub resume: Option<String>,
    pub system: String,
    /// The account's config folder ("" = the CLI's default; `accounts.rs`).
    pub account: String,
    /// The effort picked, or `None` for the CLI's default (`effort.rs`).
    pub effort: Option<String>,
    /// Codex: the user's skills as last listed (name, file), so a `/skill`
    /// sent before this run's list is in works.
    pub skills: Vec<(String, String)>,
}

/// One window of the account's usage limits (`five_hour`, `seven_day`, …).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Window {
    pub name: String,
    /// 0–1, or a little over when the last message ran past the limit.
    pub used: f64,
    /// Unix seconds.
    pub resets: i64,
}

impl Window {
    /// How much is used at `now` (unix seconds), 1 at most. None once it
    /// has reset: what's used since comes with the next message.
    pub fn used_at(&self, now: i64) -> Option<f64> {
        let over = self.resets > 0 && self.resets <= now;
        (!over).then(|| self.used.clamp(0.0, 1.0))
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Usage {
    fn of(v: &Value) -> Usage {
        let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
        Usage {
            input: n("input_tokens"),
            output: n("output_tokens"),
            cache_read: n("cache_read_input_tokens"),
            cache_write: n("cache_creation_input_tokens"),
        }
    }

    pub fn add(&mut self, o: &Usage) {
        self.input += o.input;
        self.output += o.output;
        self.cache_read += o.cache_read;
        self.cache_write += o.cache_write;
    }

    /// Tokens the model read for one request: its context size.
    pub fn context(&self) -> u64 {
        self.input + self.cache_read + self.cache_write
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Init {
        session: String,
        model: String,
    },
    /// The session goes on with this model from now on.
    Model(String),
    /// The model writing this answer, when that's another than the
    /// session's (the CLI fell back to it).
    Answering(String),
    /// A new text block starts (the next `Text` begins a new paragraph run).
    TextStart,
    Text(String),
    Thinking,
    /// A tool call starts streaming (its JSON follows in `ToolDelta`s).
    ToolStart {
        index: u64,
        id: String,
        name: String,
    },
    ToolDelta {
        index: u64,
        json: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        id: String,
        text: String,
        error: bool,
    },
    /// One model request's usage (the latest is the context size).
    Request(Usage),
    /// How much context each model the chat used can hold, in tokens, by
    /// its id ("" for the one it's on).
    Room(Vec<(String, u64)>),
    /// What was said so far was summarized to make room.
    Compacted,
    Done {
        usage: Usage,
        cost: f64,
        error: bool,
        /// Why it failed, when it did.
        message: String,
    },
    Limits(Vec<Window>),
    /// The models the account can use (Codex, Antigravity).
    Models(Vec<Model>),
    /// The slash commands the agent lists (ACP's `available_commands_update`).
    Commands(Vec<super::slash::Slash>),
    /// What a model runs at when no effort is picked.
    Effort {
        model: String,
        level: String,
    },
    Permission {
        request: String,
        tool: String,
        input: Value,
        description: String,
        /// `permission_suggestions`, sent back to allow "always".
        suggestions: Value,
    },
    Mcp {
        request: String,
        message: Value,
    },
    /// Something Claude Code asks of its host that the panel can't do (a
    /// form an MCP server wants filled in): it's told so, or it would wait.
    Unknown(String),
    /// The CLI withdrew a permission prompt (the turn was interrupted).
    Cancel(String),
    Exited(String),
}

/// One running agent CLI: a chat's connection, whichever agent it is.
pub enum Client {
    Claude(ClaudeCode),
    Codex(super::codex::Codex),
    Acp(super::acp::Acp),
}

impl Client {
    pub fn start(l: &Launch, wake: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<Client> {
        Ok(match l.agent {
            super::agent::Agent::Claude => Client::Claude(ClaudeCode::start(l, wake)?),
            super::agent::Agent::Codex => Client::Codex(super::codex::Codex::start(l, wake)?),
            super::agent::Agent::Antigravity | super::agent::Agent::OpenCode => {
                Client::Acp(super::acp::Acp::start(l, wake)?)
            }
        })
    }

    pub fn events(&self) -> &Receiver<Event> {
        match self {
            Client::Claude(c) => &c.events,
            Client::Codex(c) => &c.events,
            Client::Acp(c) => &c.events,
        }
    }

    /// A user turn: a context block the agent sees first, the attached
    /// files, then the visible text.
    pub fn send(&self, context: &str, files: &[String], text: &str) {
        match self {
            Client::Claude(c) => c.send(context, super::attach::blocks(files), text),
            Client::Codex(c) => c.send(context, files, text),
            Client::Acp(c) => c.send(context, files, text),
        }
    }

    pub fn allow(&self, request: &str, input: &Value, always: Option<&Value>) {
        match self {
            Client::Claude(c) => c.allow(request, input, always),
            Client::Codex(c) => c.answer(request, true, always.is_some()),
            Client::Acp(c) => c.answer(request, true, always.is_some()),
        }
    }

    pub fn deny(&self, request: &str) {
        match self {
            Client::Claude(c) => c.deny(request),
            Client::Codex(c) => c.answer(request, false, false),
            Client::Acp(c) => c.answer(request, false, false),
        }
    }

    /// Says no to something the panel can't do (the others' clients answer
    /// that themselves).
    pub fn refuse(&self, request: &str) {
        if let Client::Claude(c) = self {
            c.refuse(request);
        }
    }

    /// The reply to one of the app's tool calls (a JSON-RPC MCP reply).
    pub fn mcp_reply(&self, request: &str, response: Value) {
        match self {
            Client::Claude(c) => c.mcp_reply(request, response),
            Client::Codex(c) => c.tool_reply(request, &response),
            Client::Acp(c) => c.tool_reply(request, response),
        }
    }

    pub fn interrupt(&mut self) {
        match self {
            Client::Claude(c) => c.interrupt(),
            Client::Codex(c) => c.interrupt(),
            Client::Acp(c) => c.interrupt(),
        }
    }

    /// Whether the CLI must start again to run in `mode` (OpenCode).
    pub fn restart_for(&self, mode: Mode) -> bool {
        match self {
            Client::Acp(c) => c.restart_for(mode),
            _ => false,
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        match self {
            Client::Claude(c) => c.set_mode(mode),
            Client::Codex(c) => c.set_mode(mode),
            Client::Acp(c) => c.set_mode(mode),
        }
    }

    /// Whether it took `model` without starting again (an ACP agent's open
    /// session switches; the others start again with the next message).
    pub fn set_model(&mut self, model: &str) -> bool {
        match self {
            Client::Acp(c) => c.set_model(model),
            Client::Claude(_) | Client::Codex(_) => false,
        }
    }

    /// Whether a new effort goes with the next message (Codex). Claude Code
    /// takes it at its start.
    pub fn set_effort(&mut self, level: &str) -> bool {
        match self {
            Client::Claude(_) => false,
            Client::Acp(c) => {
                c.set_effort(level);
                true
            }
            Client::Codex(c) => {
                c.set_effort(level);
                true
            }
        }
    }
}

/// How every agent's client reports a turn that was interrupted.
pub(super) const INTERRUPTED: &str = nt!("Interrupted");

/// The end of a message that was interrupted before the agent got it.
pub(super) fn interrupted() -> Event {
    Event::Done {
        usage: Usage::default(),
        cost: 0.0,
        error: true,
        message: INTERRUPTED.to_string(),
    }
}

/// One running `claude` process.
pub struct ClaudeCode {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    pub events: Receiver<Event>,
    seq: u64,
    /// The proxy relay, while Claude Code runs.
    _relay: super::proxy::Lease,
}

impl ClaudeCode {
    pub fn start(l: &Launch, wake: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<ClaudeCode> {
        let mcp = json!({"mcpServers": {SERVER: {"type": "sdk", "name": SERVER}}}).to_string();
        let mut cmd = command(&l.exe, &l.account);
        let relay = super::proxy::apply(&mut cmd);
        cmd.args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--permission-prompt-tool",
            "stdio",
            "--permission-mode",
            l.mode.cli(),
            "--mcp-config",
            &mcp,
            "--allowedTools",
            &format!("mcp__{SERVER}"),
            "--append-system-prompt",
            &l.system,
        ]);
        if let Some(m) = &l.model {
            cmd.args(["--model", m]);
        }
        if let Some(e) = &l.effort {
            cmd.args(["--effort", e]);
            // It would win over the one picked here.
            cmd.env_remove("CLAUDE_CODE_EFFORT_LEVEL");
        }
        if let Some(s) = &l.resume {
            cmd.args(["--resume", s]);
        }
        for d in &l.add_dirs {
            cmd.arg("--add-dir").arg(d);
        }
        if super::accounts::chrome(&l.account) {
            cmd.arg("--chrome");
        }
        // If the app dies without closing it (a crash, a kill), the kernel
        // ends Claude Code too, instead of leaving it waiting.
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
        let (tx, events) = unbounded();
        // stderr is only read for the exit message (kept short).
        let err_text = Arc::new(Mutex::new(String::new()));
        let et = err_text.clone();
        let _ = std::thread::Builder::new().name("claude-err".into()).spawn(move || {
            let mut s = String::new();
            let _ = stderr.read_to_string(&mut s);
            if let Ok(mut e) = et.lock() {
                *e = s;
            }
        });
        let _ = std::thread::Builder::new()
            .name("claude".into())
            .spawn(move || read(stdout, tx, wake, err_text));
        // What it runs at by itself (older versions don't answer this).
        if l.effort.is_none()
            && let Ok(mut s) = stdin.lock()
        {
            let _ = writeln!(s, "{}", get_settings());
            let _ = s.flush();
        }
        Ok(ClaudeCode {
            child,
            stdin,
            events,
            seq: 0,
            _relay: relay,
        })
    }

    fn write(&self, v: &Value) {
        if let Ok(mut s) = self.stdin.lock() {
            let _ = writeln!(s, "{v}");
            let _ = s.flush();
        }
    }

    fn control(&mut self, request: Value) {
        self.seq += 1;
        self.write(&json!({"type": "control_request", "request_id": format!("ot-{}", self.seq), "request": request}));
    }

    /// A user turn: a context block Claude sees first, attached files'
    /// blocks, then the visible text.
    pub fn send(&self, context: &str, files: Vec<Value>, text: &str) {
        let mut content = Vec::new();
        if !context.is_empty() {
            content.push(json!({"type": "text", "text": context}));
        }
        let alone = context.is_empty() && files.is_empty();
        content.extend(files);
        if !text.is_empty() {
            content.push(json!({"type": "text", "text": text}));
        }
        // A slash command alone goes as plain text, as the terminal sends it.
        let content = if alone && super::slash::parse(text).is_some() {
            json!(text)
        } else {
            json!(content)
        };
        self.write(&json!({"type": "user", "message": {"role": "user", "content": content}}));
    }

    pub fn allow(&self, request: &str, input: &Value, always: Option<&Value>) {
        let mut r = json!({"behavior": "allow", "updatedInput": input});
        if let Some(s) = always.filter(|s| s.as_array().is_some_and(|a| !a.is_empty())) {
            r["updatedPermissions"] = s.clone();
        }
        self.respond(request, r);
    }

    pub fn deny(&self, request: &str) {
        self.respond(
            request,
            json!({"behavior": "deny", "message": "The user declined this in Opentern."}),
        );
    }

    /// The panel can't do what `request` asks.
    pub fn refuse(&self, request: &str) {
        self.write(&json!({"type": "control_response", "response": {
            "subtype": "error", "request_id": request, "error": "Opentern doesn't support this."
        }}));
    }

    pub fn mcp_reply(&self, request: &str, response: Value) {
        self.respond(request, json!({"mcp_response": response}));
    }

    fn respond(&self, request: &str, response: Value) {
        self.write(&json!({"type": "control_response", "response": {
            "subtype": "success", "request_id": request, "response": response
        }}));
    }

    pub fn interrupt(&mut self) {
        self.control(json!({"subtype": "interrupt"}));
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.control(json!({"subtype": "set_permission_mode", "mode": mode.cli()}));
    }
}

impl Drop for ClaudeCode {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Claude Code as `account`, telling Anthropic which app runs it (the
/// variable its SDK documents for that; sent as `x-client-app`).
fn command(exe: &std::path::Path, account: &str) -> Command {
    let mut cmd = Command::new(exe);
    super::accounts::apply(&mut cmd, super::Agent::Claude, account);
    not_nested(&mut cmd);
    cmd.env(CLIENT_APP, concat!("opentern/", env!("CARGO_PKG_VERSION")));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// What a Claude Code session passes to the programs it starts. Only these:
/// other `CLAUDE_CODE_*` variables are the user's settings, some of them how
/// they sign in (`CLAUDE_CODE_OAUTH_TOKEN`, `CLAUDE_CODE_USE_BEDROCK`), and
/// Anthropic doesn't let apps take a sign-in method away.
const SESSION_VARS: [&str; 14] = [
    "CLAUDECODE",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_HOST_SESSION_ID",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_AGENT_SDK_VERSION",
    "CLAUDE_EFFORT",
    "CLAUDE_PID",
];

/// With the app started from inside Claude Code (a terminal, a test), the
/// CLI would otherwise act as part of that session.
pub fn not_nested(cmd: &mut Command) {
    for k in SESSION_VARS {
        cmd.env_remove(k);
    }
}

/// Claude Code's current models, asked of a short-lived `claude -p` (its
/// `initialize` answer lists them; no request goes to the model). Only the
/// families' latest (the entries named by alias: opus, sonnet, …), as
/// (exact id, name), in the CLI's order. Empty on any failure.
pub fn models(exe: PathBuf, cwd: PathBuf) -> Receiver<Vec<Model>> {
    let (tx, rx) = unbounded();
    let _ = std::thread::Builder::new().name("claude-models".into()).spawn(move || {
        let mut list: Vec<Model> = Vec::new();
        // A new workspace has no scripts folder until something is saved.
        let _ = std::fs::create_dir_all(&cwd);
        let mut cmd = command(&exe, &super::accounts::current(super::Agent::Claude));
        let _relay = super::proxy::apply(&mut cmd);
        cmd.args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
        ]);
        let child = cmd
            .current_dir(&cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child
            && let (Some(mut sin), Some(sout)) = (child.stdin.take(), child.stdout.take())
        {
            let _ = writeln!(
                sin,
                "{}",
                json!({"type": "control_request", "request_id": "models", "request": {"subtype": "initialize"}})
            );
            let _ = sin.flush();
            // Read on a thread of its own, so one that says nothing is given
            // up on (killing it ends the thread).
            let (lines_tx, lines) = unbounded();
            let _ = std::thread::Builder::new()
                .name("claude-models-read".into())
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
            let mut end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while let Ok(v) = lines.recv_deadline(end) {
                if v["type"] != "control_response" {
                    continue;
                }
                let id = &v["response"]["request_id"];
                if id == "models" {
                    list = latest_models(&v["response"]["response"]["models"]);
                    // Then the effort its default model runs at. Older
                    // versions may not answer.
                    let _ = writeln!(sin, "{}", get_settings());
                    let _ = sin.flush();
                    end = std::time::Instant::now() + std::time::Duration::from_secs(3);
                } else if id == EFFORT {
                    for e in parse(&v) {
                        if let Event::Effort { model, level } = e
                            && let Some(m) = list.iter_mut().find(|m| m.id == model)
                        {
                            m.levels.default = Some(level);
                        }
                    }
                    break;
                }
            }
            drop(sin);
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = tx.send(list);
    });
    rx
}

/// Claude Code's slash commands, asked of a short-lived `claude -p` (its
/// `initialize` answer lists the ones that work outside its terminal; no
/// request goes to the model). Nothing is sent on a failure.
pub fn commands(exe: PathBuf, cwd: PathBuf) -> Receiver<Vec<super::slash::Slash>> {
    let (tx, rx) = unbounded();
    let _ = std::thread::Builder::new()
        .name("claude-commands".into())
        .spawn(move || {
            let mut list = Vec::new();
            let _ = std::fs::create_dir_all(&cwd);
            let mut cmd = command(&exe, &super::accounts::current(super::Agent::Claude));
            let _relay = super::proxy::apply(&mut cmd);
            cmd.args([
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
            ]);
            let child = cmd
                .current_dir(&cwd)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();
            if let Ok(mut child) = child
                && let (Some(mut sin), Some(sout)) = (child.stdin.take(), child.stdout.take())
            {
                let _ = writeln!(
                    sin,
                    "{}",
                    json!({"type": "control_request", "request_id": "commands", "request": {"subtype": "initialize"}})
                );
                let _ = sin.flush();
                let (lines_tx, lines) = unbounded();
                let _ = std::thread::Builder::new()
                    .name("claude-commands-read".into())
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
                let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
                while let Ok(v) = lines.recv_deadline(end) {
                    if v["type"] == "control_response" && v["response"]["request_id"] == "commands" {
                        list = super::slash::of_claude(&v["response"]["response"]);
                        break;
                    }
                }
                drop(sin);
                let _ = child.kill();
                let _ = child.wait();
            }
            if !list.is_empty() {
                let _ = tx.send(list);
            }
        });
    rx
}

/// Asks a running Claude Code what it runs as; `parse` reads the answer.
fn get_settings() -> Value {
    json!({"type": "control_request", "request_id": EFFORT, "request": {"subtype": "get_settings"}})
}

const EFFORT: &str = "effort";

/// The alias entries of an `initialize` model list, by exact id.
fn latest_models(models: &Value) -> Vec<Model> {
    models
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let alias = m["value"].as_str()?;
            if alias == "default" || alias.contains('-') {
                return None;
            }
            let id = m["resolvedModel"].as_str().filter(|s| !s.is_empty())?;
            // Newer versions list "Opus" alone; the panel says which.
            let name = m["displayName"]
                .as_str()
                .filter(|n| n.contains(|c: char| c.is_ascii_digit()))
                .map(str::to_string)
                .unwrap_or_else(|| super::model_name(id));
            Some(Model {
                id: id.to_string(),
                name,
                levels: super::effort::of_claude(m),
            })
        })
        .collect()
}

fn read(out: impl Read, tx: Sender<Event>, wake: Arc<dyn Fn() + Send + Sync>, err_text: Arc<Mutex<String>>) {
    for line in BufReader::new(out).lines() {
        let Ok(line) = line else { break };
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let mut any = false;
        for e in parse(&v) {
            any |= tx.send(e).is_ok();
        }
        if any {
            wake();
        }
    }
    // Give stderr a moment to finish.
    std::thread::sleep(std::time::Duration::from_millis(100));
    let err = err_text.lock().map(|e| e.trim().to_string()).unwrap_or_default();
    let _ = tx.send(Event::Exited(last_lines(&err, 6)));
    wake();
}

fn last_lines(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// What one line of the CLI's output means to the panel. Subagents' traffic
/// (`parent_tool_use_id` set) is left out: the panel shows the main thread.
pub fn parse(v: &Value) -> Vec<Event> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
    let nested = v.get("parent_tool_use_id").is_some_and(|p| !p.is_null());
    let mut out = Vec::new();
    match s("type") {
        "system" if s("subtype") == "init" => out.push(Event::Init {
            session: s("session_id").to_string(),
            model: s("model").to_string(),
        }),
        "system" if s("subtype") == "compact_boundary" && !nested => out.push(Event::Compacted),
        "control_response" if v["response"]["request_id"] == EFFORT => {
            let a = &v["response"]["response"]["applied"];
            if let (Some(model), Some(level)) = (a["model"].as_str(), a["effort"].as_str()) {
                out.push(Event::Effort {
                    model: model.to_string(),
                    level: level.to_string(),
                });
            }
        }
        "stream_event" if !nested => {
            let e = &v["event"];
            match e["type"].as_str() {
                Some("message_start") => {
                    if let Some(m) = e["message"]["model"].as_str().filter(|m| !m.is_empty()) {
                        out.push(Event::Answering(m.to_string()));
                    }
                }
                Some("content_block_start") => match e["content_block"]["type"].as_str() {
                    Some("text") => out.push(Event::TextStart),
                    Some("thinking") => out.push(Event::Thinking),
                    Some("tool_use") => out.push(Event::ToolStart {
                        index: e["index"].as_u64().unwrap_or(0),
                        id: e["content_block"]["id"].as_str().unwrap_or("").to_string(),
                        name: e["content_block"]["name"].as_str().unwrap_or("").to_string(),
                    }),
                    _ => {}
                },
                Some("content_block_delta") if e["delta"]["type"] == "input_json_delta" => {
                    if let Some(j) = e["delta"]["partial_json"].as_str() {
                        out.push(Event::ToolDelta {
                            index: e["index"].as_u64().unwrap_or(0),
                            json: j.to_string(),
                        });
                    }
                }
                Some("content_block_delta") if e["delta"]["type"] == "text_delta" => {
                    if let Some(t) = e["delta"]["text"].as_str() {
                        out.push(Event::Text(t.to_string()));
                    }
                }
                _ => {}
            }
        }
        "assistant" if !nested => {
            let m = &v["message"];
            // A local command's answer (`/context`, `/usage`): not streamed,
            // and no model request behind it.
            let local = m["model"] == "<synthetic>";
            for b in m["content"].as_array().into_iter().flatten() {
                if local && b["type"] == "text" {
                    out.push(Event::TextStart);
                    out.push(Event::Text(b["text"].as_str().unwrap_or("").to_string()));
                } else if b["type"] == "tool_use" {
                    out.push(Event::ToolUse {
                        id: b["id"].as_str().unwrap_or("").to_string(),
                        name: b["name"].as_str().unwrap_or("").to_string(),
                        input: b["input"].clone(),
                    });
                }
            }
            if m.get("usage").is_some() && !local {
                out.push(Event::Request(Usage::of(&m["usage"])));
            }
        }
        "user" if !nested => {
            for b in v["message"]["content"].as_array().into_iter().flatten() {
                if b["type"] == "tool_result" {
                    out.push(Event::ToolResult {
                        id: b["tool_use_id"].as_str().unwrap_or("").to_string(),
                        text: text_of(&b["content"]),
                        error: b["is_error"].as_bool().unwrap_or(false),
                    });
                }
            }
        }
        "result" => {
            let error = v["is_error"].as_bool().unwrap_or(false);
            let message = if !error {
                String::new()
            } else if s("subtype") == "error_during_execution" {
                INTERRUPTED.to_string()
            } else {
                let r = s("result");
                if r.is_empty() {
                    s("subtype").replace('_', " ")
                } else {
                    r.to_string()
                }
            };
            let room: Vec<(String, u64)> = v["modelUsage"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, m)| Some((k.clone(), m["contextWindow"].as_u64().filter(|n| *n > 0)?)))
                .collect();
            if !room.is_empty() {
                out.push(Event::Room(room));
            }
            out.push(Event::Done {
                usage: Usage::of(&v["usage"]),
                cost: v["total_cost_usd"].as_f64().unwrap_or(0.0),
                error,
                message,
            });
        }
        "rate_limit_event" => {
            let info = &v["rate_limit_info"];
            let mut ws: Vec<Window> = info["unifiedWindows"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, w)| Window {
                    name: k.clone(),
                    used: w["utilization"].as_f64().unwrap_or(0.0),
                    resets: w["resetsAt"].as_i64().unwrap_or(0),
                })
                .collect();
            if ws.is_empty()
                && let Some(k) = info["rateLimitType"].as_str()
            {
                ws.push(Window {
                    name: k.to_string(),
                    used: info["utilization"].as_f64().unwrap_or(0.0),
                    resets: info["resetsAt"].as_i64().unwrap_or(0),
                });
            }
            ws.sort_by_key(|w| order(&w.name));
            out.push(Event::Limits(ws));
        }
        "control_request" => {
            let r = &v["request"];
            let id = s("request_id").to_string();
            match r["subtype"].as_str() {
                Some("can_use_tool") => out.push(Event::Permission {
                    request: id,
                    tool: r["tool_name"].as_str().unwrap_or("").to_string(),
                    input: r["input"].clone(),
                    description: r["description"].as_str().unwrap_or("").to_string(),
                    suggestions: r["permission_suggestions"].clone(),
                }),
                Some("mcp_message") if r["server_name"] == SERVER => out.push(Event::Mcp {
                    request: id,
                    message: r["message"].clone(),
                }),
                _ => out.push(Event::Unknown(id)),
            }
        }
        "control_cancel_request" => out.push(Event::Cancel(s("request_id").to_string())),
        _ => {}
    }
    out
}

/// Short windows first.
fn order(name: &str) -> u8 {
    match name {
        "five_hour" => 0,
        "seven_day" => 1,
        _ => 2,
    }
}

/// A plain name for a usage window (Codex's are `w<minutes>`).
/// A usage window's length, in minutes.
pub fn window_minutes(name: &str) -> Option<i64> {
    // "w10080@Gemini Models": a window of one of agy's model groups.
    let name = name.split_once('@').map_or(name, |(w, _)| w);
    match name {
        "five_hour" => Some(300),
        n if n.starts_with("seven_day") => Some(10080),
        n => n.strip_prefix('w')?.parse().ok().filter(|m| *m > 0),
    }
}

pub fn window_name(name: &str) -> String {
    if let Some((w, group)) = name.split_once('@') {
        return format!("{group} · {}", window_name(w));
    }
    if let Some(m) = name.strip_prefix('w').and_then(|m| m.parse::<i64>().ok()) {
        return match m {
            300 => tr("5-hour limit").into(),
            10080 => tr("Weekly limit").into(),
            43200 => tr("Monthly limit").into(),
            m if m % 1440 == 0 => trf!("{}-day limit", m / 1440),
            m if m % 60 == 0 => trf!("{}-hour limit", m / 60),
            m => trf!("{m}-minute limit"),
        };
    }
    match name {
        "five_hour" => tr("5-hour limit").into(),
        "seven_day" => tr("Weekly limit").into(),
        "seven_day_opus" => tr("Weekly (Opus)").into(),
        "seven_day_sonnet" => tr("Weekly (Sonnet)").into(),
        other => other.replace('_', " "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Vec<Event> {
        parse(&serde_json::from_str(s).unwrap())
    }

    /// A limit never reads over 100%, and a window that has reset says
    /// nothing of the one before.
    #[test]
    fn a_limit_ends_at_its_reset() {
        let w = |used, resets| Window {
            name: "five_hour".into(),
            used,
            resets,
        };
        assert_eq!(w(1.01, 2000).used_at(1000), Some(1.0));
        assert_eq!(w(0.4, 2000).used_at(1999), Some(0.4));
        assert_eq!(w(1.01, 2000).used_at(2000), None);
        // No reset given: the last word stands.
        assert_eq!(w(0.4, 0).used_at(2000), Some(0.4));
    }

    #[test]
    fn models_are_the_families_latest() {
        let v = json!([
            {"value": "default", "resolvedModel": "claude-opus-5-5", "displayName": "Default (recommended)"},
            {"value": "opus", "resolvedModel": "claude-opus-5-5", "displayName": "Opus",
             "supportsEffort": true, "supportedEffortLevels": ["low", "high"]},
            {"value": "fable", "resolvedModel": "claude-fable-5-2", "displayName": "Fable 5.2"},
            {"value": "haiku", "resolvedModel": "claude-haiku-5-5"},
            {"value": "claude-fable-5-1", "resolvedModel": "claude-fable-5-1", "displayName": "Fable 5.1"}
        ]);
        assert_eq!(
            latest_models(&v)
                .into_iter()
                .map(|m| (m.id, m.name))
                .collect::<Vec<_>>(),
            [
                ("claude-opus-5-5".to_string(), "Opus 5.5".to_string()),
                ("claude-fable-5-2".to_string(), "Fable 5.2".to_string()),
                ("claude-haiku-5-5".to_string(), "Haiku 5.5".to_string()),
            ]
        );
    }

    /// Anthropic hears which app it is, whichever account runs.
    #[test]
    fn names_the_app_for_every_account() {
        let env = |account: &str, name: &str| {
            command(std::path::Path::new("claude"), account)
                .get_envs()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.map(|v| v.to_string_lossy().to_string()))
        };
        let app = Some(Some(format!("opentern/{}", env!("CARGO_PKG_VERSION"))));
        assert_eq!(env("", CLIENT_APP), app);
        assert_eq!(env("", "CLAUDE_CONFIG_DIR"), Some(None));
        assert_eq!(env("/h/.claude-work", CLIENT_APP), app);
        assert_eq!(
            env("/h/.claude-work", "CLAUDE_CONFIG_DIR"),
            Some(Some("/h/.claude-work".into()))
        );
        // Not passed off as another entrypoint.
        assert!(!matches!(env("", "CLAUDE_CODE_ENTRYPOINT"), Some(Some(_))));
    }

    /// Only a picked effort is passed, and it wins over the environment's.
    #[cfg(unix)]
    #[test]
    fn a_picked_effort_is_passed() {
        let dir = std::env::temp_dir().join(format!("opentern-effort-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("claude");
        let log = dir.join("log");
        crate::claude::write_exe(
            &exe,
            format!(
                "#!/bin/sh\necho \"$*\" > '{0}.tmp'\nmv '{0}.tmp' '{0}'\ncat > /dev/null\n",
                log.display()
            ),
        );
        let run = |effort: Option<&str>, account: &str| {
            let _ = std::fs::remove_file(&log);
            let l = Launch {
                agent: super::super::Agent::Claude,
                exe: exe.clone(),
                cwd: dir.clone(),
                add_dirs: Vec::new(),
                mode: Mode::Auto,
                model: None,
                resume: None,
                system: "test".into(),
                account: account.to_string(),
                effort: effort.map(str::to_string),
                skills: Vec::new(),
            };
            let cc = ClaudeCode::start(&l, Arc::new(|| {})).unwrap();
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while !log.exists() && std::time::Instant::now() < end {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            drop(cc);
            std::fs::read_to_string(&log).unwrap()
        };
        // The account opens with Claude in Chrome, or doesn't.
        let account = dir.join("account");
        std::fs::create_dir_all(&account).unwrap();
        let at = account.to_string_lossy().to_string();
        assert!(run(Some("xhigh"), &at).contains("--effort xhigh"));
        let plain = run(None, &at);
        assert!(!plain.contains("--effort") && !plain.contains("--chrome"), "{plain}");
        let set = |on: bool| {
            let v = json!({"claudeInChromeDefaultEnabled": on});
            std::fs::write(account.join(".claude.json"), v.to_string()).unwrap();
        };
        set(false);
        assert!(!run(None, &at).contains("--chrome"));
        set(true);
        assert!(run(None, &at).contains("--chrome"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_the_default_effort() {
        let ev = p(
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"effort","response":{"applied":{"model":"claude-opus-5-5","effort":"medium"}}}}"#,
        );
        assert_eq!(
            ev,
            vec![Event::Effort {
                model: "claude-opus-5-5".into(),
                level: "medium".into()
            }]
        );
        // An older version that doesn't know the question.
        assert!(
            p(r#"{"type":"control_response","response":{"subtype":"error","request_id":"effort","error":"unknown"}}"#)
                .is_empty()
        );
    }

    /// A session the app was started from is left behind; the user's own
    /// settings, the ways to sign in among them, stay.
    #[cfg(unix)]
    #[test]
    fn keeps_the_users_sign_in_settings() {
        let keep = [
            "CLAUDE_CODE_OAUTH_TOKEN",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_VERTEX",
            "CLAUDE_CODE_USE_FOUNDRY",
            "CLAUDE_CODE_USE_ANTHROPIC_AWS",
            "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
            "CLAUDE_CODE_USE_MANTLE",
            "CLAUDE_CODE_API_KEY_HELPER_TTL_MS",
            "CLAUDE_CODE_EFFORT_LEVEL",
            "ANTHROPIC_API_KEY",
        ];
        let cmd = command(std::path::Path::new("claude"), "");
        let changed: Vec<_> = cmd.get_envs().map(|(k, _)| k.to_string_lossy().to_string()).collect();
        for k in keep {
            assert!(!changed.iter().any(|c| c == k), "{k} doesn't reach Claude Code");
        }
        for k in SESSION_VARS {
            assert!(cmd.get_envs().any(|(n, v)| n == k && v.is_none()), "{k} is passed on");
        }
    }

    /// What the installed Claude Code sends, to a stand-in for Anthropic's
    /// server: `x-client-app` names the app, for the default account folder
    /// and a second one. Uses no account: the home folder, the key and the
    /// server are made up.
    #[cfg(unix)]
    #[test]
    #[ignore = "needs Claude Code"]
    fn live_client_app() {
        let real = super::super::Agent::Claude.find().expect("claude");
        let dir = std::env::temp_dir().join(format!("opentern-client-app-{}", std::process::id()));
        let (home, second) = (dir.join("home"), dir.join("home").join(".claude-work"));
        std::fs::create_dir_all(&second).unwrap();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let (tx, rx) = unbounded::<String>();
        std::thread::spawn(move || {
            for s in server.incoming().flatten() {
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let mut r = BufReader::new(s);
                    let mut head = String::new();
                    while let Ok(n) = r.read_line(&mut head) {
                        if n == 0 || head.ends_with("\r\n\r\n") {
                            break;
                        }
                    }
                    let _ = tx.send(head);
                    let body = r#"{"type":"error","error":{"type":"invalid_request_error","message":"stand-in"}}"#;
                    let _ = write!(
                        r.get_mut(),
                        "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                });
            }
        });
        // The real CLI with nothing of the user's: no home, no login.
        let exe = dir.join("claude");
        crate::claude::write_exe(
            &exe,
            format!(
                "#!/bin/sh\nexec env HOME='{}' ANTHROPIC_BASE_URL=http://127.0.0.1:{port} ANTHROPIC_API_KEY=stand-in DISABLE_TELEMETRY=1 DISABLE_AUTOUPDATER=1 DISABLE_ERROR_REPORTING=1 CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 '{}' \"$@\"\n",
                home.display(),
                real.display()
            ),
        );
        for account in [String::new(), second.to_string_lossy().to_string()] {
            let mut child = command(&exe, &account)
                .args(["-p", "hi", "--model", "claude-haiku-5-5"])
                .current_dir(&dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let end = std::time::Instant::now() + std::time::Duration::from_secs(40);
            let head = loop {
                let h = rx.recv_deadline(end).expect("no model request came");
                if h.starts_with("POST /v1/messages") {
                    break h;
                }
            };
            let line = head
                .lines()
                .find(|l| l.to_lowercase().starts_with("x-client-app:"))
                .unwrap_or("(none)")
                .to_string();
            eprintln!("account {account:?}: {line}");
            for l in head.lines().filter(|l| l.to_lowercase().starts_with("user-agent:")) {
                eprintln!("  {l}");
            }
            assert_eq!(
                line.split_once(": ").map(|(_, v)| v.to_string()),
                Some(format!("opentern/{}", env!("CARGO_PKG_VERSION")))
            );
            let _ = child.kill();
            let _ = child.wait();
            while rx.try_recv().is_ok() {}
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_the_stream() {
        // A helper's model isn't the chat's.
        let start = |by: &str| {
            p(&format!(
                r#"{{"type":"stream_event","parent_tool_use_id":{by},"event":{{"type":"message_start","message":{{"model":"claude-opus-5-6"}}}}}}"#
            ))
        };
        assert_eq!(start("null"), vec![Event::Answering("claude-opus-5-6".into())]);
        assert_eq!(start("\"t9\""), vec![]);
        assert_eq!(
            p(r#"{"type":"system","subtype":"init","session_id":"s1","model":"m"}"#),
            vec![Event::Init {
                session: "s1".into(),
                model: "m".into()
            }]
        );
        assert_eq!(
            p(
                r#"{"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hi"}}}"#
            ),
            vec![Event::Text("Hi".into())]
        );
        // A subagent's text isn't the main thread's.
        assert!(
            p(
                r#"{"type":"stream_event","parent_tool_use_id":"t9","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"x"}}}"#
            )
            .is_empty()
        );
        let e = p(
            r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}],"usage":{"input_tokens":2,"cache_read_input_tokens":100,"output_tokens":5}}}"#,
        );
        assert_eq!(
            e[0],
            Event::ToolUse {
                id: "t1".into(),
                name: "Bash".into(),
                input: json!({"command": "ls"})
            }
        );
        assert_eq!(
            e[1],
            Event::Request(Usage {
                input: 2,
                output: 5,
                cache_read: 100,
                cache_write: 0
            })
        );
        assert_eq!(
            p(
                r#"{"type":"user","parent_tool_use_id":null,"message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"a.pine"}],"is_error":false}]}}"#
            ),
            vec![Event::ToolResult {
                id: "t1".into(),
                text: "a.pine".into(),
                error: false
            }]
        );
        let lim = p(
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","unifiedWindows":{"seven_day":{"utilization":0.32,"resetsAt":20},"five_hour":{"utilization":0.26,"resetsAt":10}}}}"#,
        );
        assert_eq!(
            lim,
            vec![Event::Limits(vec![
                Window {
                    name: "five_hour".into(),
                    used: 0.26,
                    resets: 10
                },
                Window {
                    name: "seven_day".into(),
                    used: 0.32,
                    resets: 20
                },
            ])]
        );
        match &p(
            r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Write","input":{"file_path":"a"},"description":"a","permission_suggestions":[{"type":"setMode","mode":"acceptEdits","destination":"session"}]}}"#,
        )[0]
        {
            Event::Permission {
                request,
                tool,
                suggestions,
                ..
            } => {
                assert_eq!((request.as_str(), tool.as_str()), ("r1", "Write"));
                assert!(suggestions.is_array());
            }
            e => panic!("{e:?}"),
        }
        assert!(matches!(
            &p(r#"{"type":"control_request","request_id":"r2","request":{"subtype":"mcp_message","server_name":"opentern","message":{"method":"tools/list","id":1}}}"#)[0],
            Event::Mcp { request, .. } if request == "r2"
        ));
        // Messages as Claude Code 2.1.357 sent them (23 Dec 2026).
        assert_eq!(
            p(
                r#"{"type":"system","subtype":"compact_boundary","session_id":"s","compact_metadata":{"trigger":"manual","pre_tokens":23537,"post_tokens":7477}}"#
            ),
            [Event::Compacted]
        );
        assert!(p(r#"{"type":"system","subtype":"status","status":"compacting"}"#).is_empty());
        assert_eq!(
            p(
                r#"{"type":"result","subtype":"success","is_error":false,"usage":{},"modelUsage":{"m":{"contextWindow":1000000},"old":{}}}"#
            )[0],
            Event::Room(vec![("m".into(), 1_000_000)])
        );
        // What the panel can't do is answered, or Claude Code would wait.
        assert_eq!(
            p(r#"{"type":"control_request","request_id":"r3","request":{"subtype":"elicitation"}}"#),
            [Event::Unknown("r3".into())]
        );
        match &p(
            r#"{"type":"result","subtype":"error_during_execution","is_error":true,"total_cost_usd":0.5,"usage":{"input_tokens":1,"output_tokens":2}}"#,
        )[0]
        {
            Event::Done {
                error, message, cost, ..
            } => {
                assert!(*error);
                assert_eq!(message, "Interrupted");
                assert_eq!(*cost, 0.5);
            }
            e => panic!("{e:?}"),
        }
    }
}
