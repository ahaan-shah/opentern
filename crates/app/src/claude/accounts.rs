//! Which account an agent's CLI runs as. Claude Code keeps an account in a
//! config folder named by `CLAUDE_CONFIG_DIR` (unset: `~/.claude`, with its
//! settings in `~/.claude.json`), Codex in `CODEX_HOME` (unset: `~/.codex`).
//! People with a work and a personal account keep a second folder beside
//! the first (`~/.claude-work`, `~/.codex-personal`); the panel lists them
//! and passes the chosen one to every CLI it starts.
//!
//! Antigravity has one account, its own: the app never picks another (it
//! has no supported way to, and switching accounts isn't the app's job).
//!
//! An account is its folder as a string; "" is the CLI's own default (the
//! variable removed, never set to the default folder: Claude Code would
//! then look for `.claude.json` inside it).

use super::Agent;
use crate::i18n::{nt, tr};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::RwLock;

/// One account on this machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    /// The config folder, or "" for the default one.
    pub dir: String,
    /// The folder's name without the CLI's prefix ("work" for
    /// `.claude-work`), or "Default".
    pub label: String,
    /// The name the user gave it in Opentern, if any.
    pub alias: Option<String>,
}

impl Account {
    /// The name shown: the user's, else the folder's (translated when it's
    /// "Default").
    pub fn shown(&self) -> String {
        self.alias.clone().unwrap_or_else(|| tr(&self.label).to_string())
    }
}

/// Names the user gave accounts, by agent and folder. They live only in
/// Opentern (saved with the chats); the CLIs never see them.
fn aliases() -> &'static RwLock<HashMap<(Agent, String), String>> {
    static A: std::sync::OnceLock<RwLock<HashMap<(Agent, String), String>>> = std::sync::OnceLock::new();
    A.get_or_init(|| RwLock::new(HashMap::new()))
}

pub fn alias(agent: Agent, dir: &str) -> Option<String> {
    aliases().read().ok()?.get(&(agent, dir.to_string())).cloned()
}

/// Names `dir`'s account; an empty name gives it back its folder's.
pub fn rename(agent: Agent, dir: &str, name: &str) {
    if let Ok(mut m) = aliases().write() {
        let name = name.trim();
        if name.is_empty() {
            m.remove(&(agent, dir.to_string()));
        } else {
            m.insert((agent, dir.to_string()), name.chars().take(40).collect());
        }
    }
}

/// Every name given, for saving: (agent, folder, name).
pub fn aliases_saved() -> Vec<(Agent, String, String)> {
    let mut v: Vec<_> = aliases()
        .read()
        .map(|m| m.iter().map(|((a, d), n)| (*a, d.clone(), n.clone())).collect())
        .unwrap_or_default();
    v.sort_by(|x, y| (x.0.name(), &x.1).cmp(&(y.0.name(), &y.1)));
    v
}

pub fn set_aliases(list: Vec<(Agent, String, String)>) {
    if let Ok(mut m) = aliases().write() {
        *m = list.into_iter().map(|(a, d, n)| ((a, d), n)).collect();
    }
}

/// The variable that names the config folder.
pub fn var(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "CLAUDE_CONFIG_DIR",
        Agent::Codex => "CODEX_HOME",
        // None: agy's and OpenCode's own account only.
        Agent::Antigravity | Agent::OpenCode => "",
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn prefix(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => ".claude",
        Agent::Codex => ".codex",
        Agent::Antigravity => ".gemini",
        Agent::OpenCode => ".opencode",
    }
}

/// `dir` as an account: the default folder becomes "".
fn normalise(agent: Agent, dir: &str) -> String {
    let d = dir.trim().trim_end_matches(['/', '\\']);
    match home() {
        Some(h) if Path::new(d) == h.join(prefix(agent)) => String::new(),
        _ => d.to_string(),
    }
}

/// The account the app was launched with (its environment).
pub fn launched(agent: Agent) -> String {
    if var(agent).is_empty() {
        return String::new();
    }
    std::env::var(var(agent))
        .map(|d| normalise(agent, &d))
        .unwrap_or_default()
}

/// A folder holds a signed-in (or once signed-in) account.
fn is_account(agent: Agent, dir: &Path) -> bool {
    let marks: &[&str] = match agent {
        Agent::Claude => &[".credentials.json", ".claude.json", "settings.json"],
        Agent::Codex => &["auth.json", "config.toml"],
        Agent::Antigravity | Agent::OpenCode => return false,
    };
    dir.is_dir() && marks.iter().any(|m| dir.join(m).exists())
}

/// Every account found: the default, the launch one, and the
/// `~/.claude-*` / `~/.codex-*` folders beside the default.
pub fn list(agent: Agent) -> Vec<Account> {
    let mut out = vec![Account {
        dir: String::new(),
        label: nt!("Default").into(),
        alias: alias(agent, ""),
    }];
    let mut add = |dir: String| {
        if !dir.is_empty() && !out.iter().any(|a| a.dir == dir) {
            out.push(Account {
                label: label(agent, &dir),
                alias: alias(agent, &dir),
                dir,
            });
        }
    };
    if var(agent).is_empty() {
        return out;
    }
    add(launched(agent));
    #[cfg(test)]
    for d in TEST_ACCOUNTS.with(|t| t.borrow().clone()) {
        add(d);
    }
    if let Some(h) = home()
        && let Ok(rd) = std::fs::read_dir(&h)
    {
        let p = format!("{}-", prefix(agent));
        let mut found: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&p) && n.len() > p.len())
            })
            .filter(|path| is_account(agent, path))
            .collect();
        found.sort();
        for f in found {
            add(normalise(agent, &f.to_string_lossy()));
        }
    }
    out
}

/// The name shown for an account folder.
pub fn label(agent: Agent, dir: &str) -> String {
    if dir.is_empty() {
        return nt!("Default").into();
    }
    let name = Path::new(dir)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(dir)
        .to_string();
    let p = format!("{}-", prefix(agent));
    name.strip_prefix(&p)
        .map(str::to_string)
        .unwrap_or_else(|| name.trim_start_matches('.').to_string())
}

#[cfg(test)]
thread_local! {
    /// More account folders for this thread's tests (the computer's own
    /// differ from one to the next).
    pub static TEST_ACCOUNTS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn chosen() -> &'static RwLock<HashMap<Agent, String>> {
    static C: std::sync::OnceLock<RwLock<HashMap<Agent, String>>> = std::sync::OnceLock::new();
    C.get_or_init(|| RwLock::new(HashMap::new()))
}

/// The account new CLIs run as (the launch one until one is picked).
pub fn current(agent: Agent) -> String {
    chosen()
        .read()
        .ok()
        .and_then(|m| m.get(&agent).cloned())
        .unwrap_or_else(|| launched(agent))
}

pub fn set_current(agent: Agent, dir: &str) {
    if var(agent).is_empty() {
        return;
    }
    if let Ok(mut m) = chosen().write() {
        m.insert(agent, normalise(agent, dir));
    }
}

/// Points `cmd` at `dir`'s account.
pub fn apply(cmd: &mut Command, agent: Agent, dir: &str) {
    if var(agent).is_empty() {
        return;
    }
    if dir.is_empty() {
        cmd.env_remove(var(agent));
    } else {
        cmd.env(var(agent), dir);
    }
}

/// Whether Claude Code opens with Claude in Chrome in this account's
/// terminal ("Enabled by default" in its `/chrome`). `claude -p` leaves it
/// out unless asked, so the panel passes `--chrome` then.
pub fn chrome(dir: &str) -> bool {
    let file = match dir {
        "" => home().map(|h| h.join(".claude.json")),
        d => Some(Path::new(d).join(".claude.json")),
    };
    file.and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .is_some_and(|v| v["claudeInChromeDefaultEnabled"] == true)
}

/// The account's config folder on disk.
pub fn folder(agent: Agent, dir: &str) -> Option<PathBuf> {
    if dir.is_empty() {
        home().map(|h| h.join(prefix(agent)))
    } else {
        Some(PathBuf::from(dir))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_come_from_folder_names() {
        assert_eq!(label(Agent::Claude, ""), "Default");
        assert_eq!(label(Agent::Claude, "/h/.claude-work"), "work");
        assert_eq!(label(Agent::Codex, "/h/.codex-personal"), "personal");
        assert_eq!(label(Agent::Claude, "/h/other"), "other");
    }

    #[test]
    fn accounts_take_the_names_given() {
        let dir = "/x/.codex-names-test";
        assert_eq!(alias(Agent::Codex, dir), None);
        rename(Agent::Codex, dir, "  Work ");
        assert_eq!(alias(Agent::Codex, dir).as_deref(), Some("Work"));
        assert!(aliases_saved().contains(&(Agent::Codex, dir.to_string(), "Work".to_string())));
        let acc = Account {
            dir: dir.into(),
            label: label(Agent::Codex, dir),
            alias: alias(Agent::Codex, dir),
        };
        assert_eq!(acc.shown(), "Work");
        rename(Agent::Codex, dir, "");
        assert_eq!(alias(Agent::Codex, dir), None, "empty: the folder's name again");
        assert_eq!(label(Agent::Codex, dir), "names-test");
    }

    #[test]
    fn the_default_folder_means_no_variable() {
        if let Some(h) = home() {
            let d = h.join(".claude").to_string_lossy().to_string();
            assert_eq!(normalise(Agent::Claude, &d), "");
            assert_eq!(normalise(Agent::Claude, &format!("{d}/")), "");
        }
        let mut cmd = Command::new("true");
        apply(&mut cmd, Agent::Claude, "");
        assert!(cmd.get_envs().any(|(k, v)| k == "CLAUDE_CONFIG_DIR" && v.is_none()));
        apply(&mut cmd, Agent::Codex, "/x/.codex-b");
        assert!(
            cmd.get_envs()
                .any(|(k, v)| k == "CODEX_HOME" && v == Some(std::ffi::OsStr::new("/x/.codex-b")))
        );
    }
}
