//! Ask first for OpenCode: its own permission rules, made to ask.
//!
//! OpenCode allows nearly everything by default and has no mode that asks,
//! so a chat in Ask first starts it with documented inline settings
//! (`OPENCODE_CONFIG_CONTENT`), which last as long as that process. Its last
//! matching rule wins, an agent's own rules coming after everyone's: a plain
//! "ask" from us would loosen what the user denied, and one they allowed on
//! an agent would get past it. So each agent's resolved rules, the user's
//! among them (`opencode debug agents`), are given again in their order, an
//! "allow" turned into "ask" for whatever acts: edits, commands, web pages
//! and other MCP servers' tools. Nothing is ever looser than the user has it.

use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

/// For when OpenCode doesn't list its agents (1.x, or it didn't answer):
/// the same for everyone. (Both versions read this form.)
const PLAIN: &str = r#"{"edit":"ask","bash":"ask","webfetch":"ask","*_*":"ask","opentern_*":"allow"}"#;

/// What asks, besides other servers' tools (`<server>_<tool>`).
const ACTS: [&str; 4] = ["edit", "shell", "webfetch", "browser"];

/// What only reads or steers, and stays as the user has it.
const CALM: [&str; 11] = [
    "read",
    "glob",
    "grep",
    "subagent",
    "skill",
    "question",
    "websearch",
    "execute",
    "external_directory",
    "opencode_list_mcp_resources",
    "opencode_read_mcp_resource",
];

/// The app's own tools (their changes show on screen and can be taken back).
const OURS: &str = "opentern_*";

/// Longer settings than this don't fit in Windows' environment.
const ROOM: usize = 24_000;

/// The settings a chat in Ask first starts with. Takes up to a second: not
/// on the UI thread.
pub fn ask_first(exe: &Path, cwd: &Path) -> String {
    let agents = super::opencode::call(exe, cwd, &["debug", "agents"], Duration::from_secs(10));
    settings(agents.as_ref())
}

fn settings(agents: Option<&Value>) -> String {
    let mut each = serde_json::Map::new();
    let list = agents.map(|a| a.get("data").unwrap_or(a));
    for a in list.and_then(Value::as_array).into_iter().flatten() {
        let (Some(id), Some(rules)) = (a["id"].as_str(), a["permissions"].as_array()) else {
            continue;
        };
        each.insert(id.to_string(), json!({ "permissions": asking(rules) }));
    }
    let plain = format!(r#"{{"permission":{PLAIN}}}"#);
    if each.is_empty() {
        return plain;
    }
    let all = format!(r#"{{"permission":{PLAIN},"agents":{}}}"#, Value::Object(each));
    if all.len() > ROOM { plain } else { all }
}

/// One agent's rules, asking wherever they'd let something act.
fn asking(rules: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for r in rules {
        let (Some(action), Some(what), Some(effect)) =
            (r["action"].as_str(), r["resource"].as_str(), r["effect"].as_str())
        else {
            continue;
        };
        let mut add = |action: &str, effect: &str| {
            out.push(json!({"action": action, "resource": what, "effect": effect}));
        };
        if effect != "allow" || CALM.contains(&action) || action.starts_with("opentern_") {
            add(action, effect);
            continue;
        }
        if action == "*" {
            add("*", "allow");
            for a in ACTS {
                add(a, "ask");
            }
            add("*_*", "ask");
        } else {
            add(action, "ask");
        }
        // What the pattern took in that doesn't act.
        if action.contains(['*', '?']) {
            for c in CALM.into_iter().filter(|c| fits(action, c)) {
                if action != "*" || c.contains('_') {
                    add(c, "allow");
                }
            }
            if fits(action, "opentern_get_chart") {
                add(OURS, "allow");
            }
        }
    }
    out
}

/// OpenCode's wildcards: `*` any characters, `?` exactly one.
fn fits(pattern: &str, name: &str) -> bool {
    let mut p = pattern.chars();
    match p.next() {
        None => name.is_empty(),
        Some('*') => {
            let rest = p.as_str();
            name.char_indices().any(|(i, _)| fits(rest, &name[i..])) || fits(rest, "")
        }
        Some(c) => {
            let mut n = name.chars();
            n.next().is_some_and(|x| c == '?' || c == x) && fits(p.as_str(), n.as_str())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(action: &str, resource: &str, effect: &str) -> Value {
        json!({"action": action, "resource": resource, "effect": effect})
    }

    /// What OpenCode would do: the last rule that matches.
    fn decides(rules: &[Value], action: &str, resource: &str) -> String {
        let hit = rules
            .iter()
            .rev()
            .find(|r| fits(r["action"].as_str().unwrap(), action) && fits(r["resource"].as_str().unwrap(), resource));
        hit.map_or("ask", |r| r["effect"].as_str().unwrap()).to_string()
    }

    #[test]
    fn ask_first_asks_and_is_never_looser_than_the_user() {
        let base = [
            rule("*", "*", "allow"),
            rule("read", "*.env", "ask"),
            rule("question", "*", "allow"),
        ];
        let with = |more: &[Value]| [&base[..], more].concat();
        // OpenCode's defaults: what acts asks, the rest goes on.
        let r = asking(&with(&[]));
        for a in ["edit", "shell", "webfetch", "browser", "github_delete_repo", "my-srv_x"] {
            assert_eq!(decides(&r, a, "x"), "ask", "{a}");
        }
        for a in [
            "grep",
            "execute",
            "question",
            "external_directory",
            "opentern_get_chart",
        ] {
            assert_eq!(decides(&r, a, "x"), "allow", "{a}");
        }
        assert_eq!(decides(&r, "read", "a.txt"), "allow");
        assert_eq!(decides(&r, "read", "a.env"), "ask");
        // The user's own: no stays no, yes becomes ask, in their order.
        let mine = with(&[
            rule("edit", "*", "deny"),
            rule("edit", "notes/*", "allow"),
            rule("shell", "*", "allow"),
            rule("shell", "git push *", "deny"),
            rule("github_*", "*", "allow"),
            rule("github_delete_repo", "*", "deny"),
            rule("external_directory", "*", "deny"),
        ]);
        let r = asking(&mine);
        for (a, what, want) in [
            ("edit", "src/a.rs", "deny"),
            ("edit", "notes/a.md", "ask"),
            ("shell", "ls", "ask"),
            ("shell", "git push origin", "deny"),
            ("github_search", "*", "ask"),
            ("github_delete_repo", "*", "deny"),
            ("external_directory", "/x/*", "deny"),
        ] {
            assert_eq!(decides(&r, a, what), want, "{a} {what}");
        }
        // Someone who denies everything but a few keeps that.
        let r = asking(&with(&[rule("*", "*", "deny"), rule("*_*", "*", "allow")]));
        assert_eq!(decides(&r, "edit", "x"), "deny");
        assert_eq!(decides(&r, "tiny_write", "*"), "ask");
        assert_eq!(decides(&r, "external_directory", "x"), "allow");
        assert_eq!(decides(&r, "opentern_get_chart", "*"), "allow");
        // Never looser, whatever the rule: every pair of rules, both orders.
        let effects = ["allow", "ask", "deny"];
        let names = [
            "*",
            "*_*",
            "e*",
            "edit",
            "tiny_*",
            "tiny_del",
            "read",
            "opentern_*",
            "t?ny_*",
        ];
        let strict = |e: &str| effects.iter().position(|x| *x == e).unwrap();
        for a in names {
            for b in names {
                for (ea, eb) in effects.iter().flat_map(|x| effects.iter().map(move |y| (x, y))) {
                    let user = with(&[rule(a, "*", ea), rule(b, "*", eb)]);
                    let ours = asking(&user);
                    for what in ACTS
                        .iter()
                        .chain(&CALM)
                        .chain(&["tiny_del", "tiny_x", "opentern_x", "todo"])
                    {
                        let (was, now) = (decides(&user, what, "x"), decides(&ours, what, "x"));
                        assert!(strict(&now) >= strict(&was), "{what}: {was} became {now} ({user:?})");
                    }
                }
            }
        }
    }

    #[test]
    fn the_settings_name_every_agent_and_stay_small() {
        let agents = json!([
            {"id": "build", "permissions": [rule("*", "*", "allow")]},
            {"id": "my agent", "permissions": [rule("edit", "*", "deny")]},
        ]);
        let v: Value = serde_json::from_str(&settings(Some(&agents))).unwrap();
        assert_eq!(v["permission"]["bash"], "ask");
        assert_eq!(
            v["agents"]["my agent"]["permissions"],
            json!([rule("edit", "*", "deny")])
        );
        assert!(v["agents"]["build"]["permissions"].as_array().unwrap().len() > 5);
        // No answer (or one too long for Windows): the plain ones.
        let plain: Value = serde_json::from_str(&settings(None)).unwrap();
        assert_eq!(plain["permission"]["*_*"], "ask");
        assert!(plain.get("agents").is_none());
        let many: Vec<Value> = (0..900)
            .map(|i| rule("shell", &format!("command {i} *"), "deny"))
            .collect();
        let long = json!([{"id": "build", "permissions": many}]);
        assert_eq!(settings(Some(&long)), settings(None));
    }

    /// The settings for the folder `OPENTERN_OC_DIR`, by the real OpenCode
    /// (no model is asked anything): `OPENCODE_CONFIG_CONTENT=<them>` with
    /// `opencode serve` shows how it merges them.
    #[test]
    #[ignore]
    fn live_settings() {
        let dir = std::path::PathBuf::from(std::env::var("OPENTERN_OC_DIR").expect("a folder"));
        let exe = super::super::Agent::OpenCode.find().expect("opencode installed");
        println!("SETTINGS {}", ask_first(&exe, &dir));
    }
}
