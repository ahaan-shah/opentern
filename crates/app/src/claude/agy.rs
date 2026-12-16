//! Antigravity's own parts: its sign-in check and `agy usage`. The chat
//! itself runs over ACP (`acp.rs`, checked against agy 1.5.21).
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

use super::acp::{AUTH_REQUIRED, command, initialize};
use super::process::Window;
use crate::i18n::tr;
use crossbeam_channel::unbounded;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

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

    /// The installed agy answers the sign-in check (nothing is started).
    #[test]
    #[ignore = "needs agy"]
    fn live_signed_in() {
        let exe = super::super::Agent::Antigravity.find().expect("agy");
        eprintln!("{}", signed_in(&exe, &std::env::temp_dir(), Duration::from_secs(20)));
    }
}
