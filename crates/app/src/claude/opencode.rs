//! OpenCode's models as its own API lists them (`opencode api model.list`,
//! through its background service): their names, who serves them, whether
//! they cost anything and the efforts each takes. Its ACP session lists
//! only ids and "Provider / Name" labels, and only once a chat has started,
//! so the menu would show "Default" until then.
//!
//! A model is local when its provider's address is this computer (Ollama,
//! LM Studio), paid when it has a price, and free when its price is 0
//! (OpenCode's free models). A free user is only offered free ones, so the
//! paid group doesn't show for them. A remote model with no price at all
//! (a provider of the user's own) counts as paid: it's never called free
//! without saying so.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// How old the list may get while OpenCode's panel or card shows…
pub const WHILE_SHOWN: Duration = Duration::from_secs(60 * 60);
/// …and when its model menu opens (asking takes half a second).
pub const ON_OPENING: Duration = Duration::from_secs(60);
/// An ask with no answer is tried again after this.
pub const AFTER_FAILING: Duration = Duration::from_secs(5 * 60);

/// Where a model runs and whether it costs anything; menus list them in
/// this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Tier {
    Local,
    Paid,
    Free,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OcModel {
    /// `provider/model`, as the ACP session names it.
    pub id: String,
    /// Its name, without a trailing "Free" (the menu groups free ones).
    pub name: String,
    /// Who serves it ("OpenCode", "Ollama").
    pub provider: String,
    pub tier: Tier,
    /// The efforts it takes, lowest first (its variants).
    pub levels: Vec<String>,
}

/// What OpenCode listed: its models, local first, then paid, then free,
/// and the one it runs when none is picked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    pub models: Vec<OcModel>,
    pub default: Option<String>,
}

/// Asks OpenCode for its models, off the UI thread. `None`: it didn't answer.
pub fn fetch(
    exe: PathBuf,
    cwd: PathBuf,
    wake: impl Fn() + Send + 'static,
) -> crossbeam_channel::Receiver<Option<Catalog>> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let _ = std::thread::Builder::new()
        .name("opencode-models".into())
        .spawn(move || {
            let _ = std::fs::create_dir_all(&cwd);
            let list = || api(&exe, &cwd, "model.list").filter(|m| m["data"].as_array().is_some_and(|a| !a.is_empty()));
            // (Now and then its service misses a call: once more, then.)
            let models = list().or_else(|| {
                std::thread::sleep(Duration::from_secs(2));
                list()
            });
            let providers = api(&exe, &cwd, "provider.list");
            let default = api(&exe, &cwd, "model.default");
            let found = models.map(|m| parse(&m, providers.as_ref(), default.as_ref()));
            let _ = tx.send(found.filter(|c| !c.models.is_empty()));
            wake();
        });
    rx
}

/// One call of OpenCode's API, given up on after 30 s.
fn api(exe: &Path, cwd: &Path, op: &str) -> Option<Value> {
    call(exe, cwd, &["api", op], Duration::from_secs(30))
}

/// What an OpenCode command that prints JSON says, waited for up to `most`.
pub(super) fn call(exe: &Path, cwd: &Path, args: &[&str], most: Duration) -> Option<Value> {
    let mut cmd = Command::new(exe);
    let _relay = super::proxy::apply(&mut cmd);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = crossbeam_channel::bounded(1);
    let _ = std::thread::Builder::new().name("opencode-api".into()).spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        let _ = tx.send(s);
    });
    let text = rx.recv_timeout(most);
    let _ = child.kill();
    let _ = child.wait();
    serde_json::from_str(&text.ok()?).ok()
}

/// The catalog from the three answers (each `{location, data}`).
pub fn parse(models: &Value, providers: Option<&Value>, default: Option<&Value>) -> Catalog {
    let provider_name = |id: &str| {
        providers
            .and_then(|p| p["data"].as_array())
            .into_iter()
            .flatten()
            .find(|p| p["id"] == id)
            .and_then(|p| p["name"].as_str())
            .map(str::to_string)
    };
    let mut out: Vec<OcModel> = models["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["enabled"].as_bool() != Some(false) && m["type"].as_str().is_none_or(|t| t == "chat"))
        .filter_map(|m| {
            let provider_id = m["providerID"].as_str()?;
            let model_id = m["id"].as_str()?;
            let tier = tier_of(m);
            let raw = m["name"].as_str().unwrap_or(model_id);
            let name = match tier {
                Tier::Free => without_free(raw),
                _ => raw.to_string(),
            };
            Some(OcModel {
                id: format!("{provider_id}/{model_id}"),
                name,
                provider: provider_name(provider_id).unwrap_or_else(|| provider_id.to_string()),
                tier,
                levels: m["variants"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v["id"].as_str())
                    .filter(|v| *v != "default")
                    .map(str::to_string)
                    .collect(),
            })
        })
        .collect();
    // Stable: OpenCode's own order within each group.
    out.sort_by_key(|m| m.tier);
    let default = default.and_then(|d| {
        let d = &d["data"];
        Some(format!("{}/{}", d["providerID"].as_str()?, d["id"].as_str()?))
    });
    Catalog { models: out, default }
}

fn tier_of(m: &Value) -> Tier {
    let base = m["settings"]["baseURL"].as_str().unwrap_or("");
    let authority = base
        .split("://")
        .nth(1)
        .unwrap_or(base)
        .split(['/', '?'])
        .next()
        .unwrap_or("");
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    };
    let local = matches!(host, "localhost" | "127.0.0.1" | "::1" | "0.0.0.0") || host.starts_with("127.");
    if local {
        return Tier::Local;
    }
    let price = |c: &Value| c["input"].as_f64().unwrap_or(0.0) + c["output"].as_f64().unwrap_or(0.0);
    let costs: Vec<&Value> = match &m["cost"] {
        Value::Array(a) => a.iter().collect(),
        Value::Object(_) => vec![&m["cost"]],
        _ => Vec::new(),
    };
    if !costs.is_empty() && costs.iter().all(|c| price(c) == 0.0) {
        Tier::Free
    } else {
        Tier::Paid
    }
}

/// "DeepSeek V4.1 Flash Free" → "DeepSeek V4.1 Flash".
fn without_free(name: &str) -> String {
    let t = name.trim();
    match t.rsplit_once(' ') {
        Some((head, last)) if last.eq_ignore_ascii_case("free") && !head.trim().is_empty() => head.trim().to_string(),
        _ => t.to_string(),
    }
}

/// A name from OpenCode's ACP list ("OpenCode / Big Pickle"): the model's
/// name and its provider.
pub fn split_label(label: &str) -> (String, Option<String>) {
    match label.split_once(" / ") {
        Some((p, n)) if !n.trim().is_empty() => (without_free(n), Some(p.trim().to_string())),
        _ => (label.to_string(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn models_are_grouped_local_paid_free() {
        let models = json!({"data": [
            {"id": "deepseek-v4.1-flash-free", "providerID": "opencode", "type": "chat",
             "name": "DeepSeek V4.1 Flash 1214 Free", "enabled": true,
             "settings": {"baseURL": "https://opencode.ai/inference/openai/v1"},
             "variants": [{"id": "low"}, {"id": "high"}, {"id": "max"}],
             "cost": [{"input": 0, "output": 0}]},
            {"id": "claude-sonnet", "providerID": "anthropic", "type": "chat", "name": "Claude Sonnet",
             "settings": {}, "cost": [{"input": 3, "output": 15}]},
            {"id": "qwen3:4b", "providerID": "ollama", "type": "chat", "name": "qwen3:4b",
             "settings": {"baseURL": "http://127.0.0.1:11434/v1"}},
            {"id": "mystery", "providerID": "mine", "type": "chat", "name": "Mystery",
             "settings": {"baseURL": "https://example.com/v1"}},
            {"id": "off", "providerID": "opencode", "type": "chat", "name": "Off", "enabled": false,
             "cost": [{"input": 0, "output": 0}]},
        ]});
        let providers = json!({"data": [{"id": "opencode", "name": "OpenCode"}, {"id": "ollama", "name": "Ollama"}]});
        let default = json!({"data": {"id": "deepseek-v4.1-flash-free", "providerID": "opencode"}});
        let c = parse(&models, Some(&providers), Some(&default));
        let got: Vec<(&str, &str, &str, Tier)> = c
            .models
            .iter()
            .map(|m| (m.id.as_str(), m.name.as_str(), m.provider.as_str(), m.tier))
            .collect();
        assert_eq!(
            got,
            [
                ("ollama/qwen3:4b", "qwen3:4b", "Ollama", Tier::Local),
                ("anthropic/claude-sonnet", "Claude Sonnet", "anthropic", Tier::Paid),
                ("mine/mystery", "Mystery", "mine", Tier::Paid),
                (
                    "opencode/deepseek-v4.1-flash-free",
                    "DeepSeek V4.1 Flash 1214",
                    "OpenCode",
                    Tier::Free
                ),
            ]
        );
        assert_eq!(c.models[3].levels, ["low", "high", "max"]);
        assert_eq!(c.default.as_deref(), Some("opencode/deepseek-v4.1-flash-free"));
    }

    #[test]
    fn acp_labels_split_into_name_and_provider() {
        assert_eq!(
            split_label("OpenCode / Big Pickle Free"),
            ("Big Pickle".to_string(), Some("OpenCode".to_string()))
        );
        assert_eq!(split_label("qwen3:4b"), ("qwen3:4b".to_string(), None));
    }

    /// The installed OpenCode's real list (run by hand).
    #[test]
    #[ignore]
    fn live_catalog() {
        let exe = super::super::Agent::OpenCode.find().expect("opencode installed");
        let rx = fetch(exe, std::env::temp_dir(), || {});
        let c = rx.recv().unwrap().expect("an answer");
        for m in &c.models {
            println!("{:?} {} · {} {:?}", m.tier, m.name, m.provider, m.levels);
        }
        println!("default {:?}", c.default);
    }
}
