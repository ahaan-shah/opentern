//! Slash commands, as each agent lists them: Claude Code's `initialize`
//! answer, Antigravity's and OpenCode's `available_commands_update` (ACP),
//! and for Codex the app-server's own (compact, review) and the user's
//! skills (`skills/list`). Typing `/` in the message box lists them; a
//! command is sent as the message, on its own (no context block, so the
//! agent sees it as typed).

use serde_json::Value;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Slash {
    pub name: String,
    pub about: String,
    /// What follows the name ("<optional instructions>"), if it takes any.
    pub hint: String,
    /// A Codex skill's file (sent with it).
    pub path: String,
}

/// Claude Code's commands the panel leaves out: its own menus do them
/// (model, effort, fast), a new chat does (clear), or they change only
/// the terminal's screen (color, focus, rename, heapdump).
const LEFT_OUT: &[&str] = &[
    "model",
    "effort",
    "fast",
    "clear",
    "color",
    "focus",
    "rename",
    "heapdump",
    "exit",
    "quit",
    "login",
    "logout",
    "resume",
    "workflow-launch-exec",
];

impl Slash {
    /// The row shown while the agent is still listing its commands.
    pub fn loading() -> Slash {
        Slash {
            name: String::new(),
            about: String::new(),
            hint: String::new(),
            path: String::new(),
        }
    }

    pub fn is_loading(&self) -> bool {
        self.name.is_empty()
    }

    /// Whether it must have something after its name (a `<required>`
    /// hint); optional ones (`[…]`, "optional") run as they are.
    pub fn needs_more(&self) -> bool {
        let h = self.hint.trim();
        !h.is_empty() && !h.starts_with('[') && !h.to_lowercase().contains("optional")
    }
}

fn kept(name: &str, about: &str) -> bool {
    !name.is_empty()
        && !name.starts_with("__")
        && !LEFT_OUT.contains(&name)
        && !about.starts_with("(removed)")
        && !about.starts_with("Renamed to")
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").trim().to_string()
}

/// Claude Code's `initialize` answer: `commands: [{name, description,
/// argumentHint}]`, which are the ones that work outside its terminal.
pub fn of_claude(init: &Value) -> Vec<Slash> {
    init["commands"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| Slash {
            name: text(&c["name"]).trim_start_matches('/').to_string(),
            about: text(&c["description"]),
            hint: text(&c["argumentHint"]),
            path: String::new(),
        })
        .filter(|s| kept(&s.name, &s.about))
        .collect()
}

/// An ACP `available_commands_update`'s `availableCommands`.
pub fn of_acp(list: &Value) -> Vec<Slash> {
    list.as_array()
        .into_iter()
        .flatten()
        .map(|c| Slash {
            name: text(&c["name"]).trim_start_matches('/').to_string(),
            about: text(&c["description"]),
            hint: text(&c["input"]["hint"]),
            path: String::new(),
        })
        .filter(|s| kept(&s.name, &s.about))
        .collect()
}

/// Codex's own, which the app server does as requests.
pub fn codex_own() -> Vec<Slash> {
    vec![
        Slash {
            name: "compact".into(),
            about: "Summarize the conversation to free up context".into(),
            hint: String::new(),
            path: String::new(),
        },
        Slash {
            name: "review".into(),
            about: "Review uncommitted changes, or a branch or commit".into(),
            hint: "[branch | commit]".into(),
            path: String::new(),
        },
    ]
}

/// The skills in a `skills/list` answer that are on.
pub fn of_codex_skills(r: &Value) -> Vec<Slash> {
    let mut out: Vec<Slash> = Vec::new();
    for e in r["data"].as_array().into_iter().flatten() {
        for s in e["skills"].as_array().into_iter().flatten() {
            if s["enabled"] == false {
                continue;
            }
            let name = text(&s["name"]);
            if name.is_empty() || out.iter().any(|o| o.name == name) {
                continue;
            }
            let short = text(&s["interface"]["shortDescription"]);
            let about = if short.is_empty() {
                text(&s["description"])
            } else {
                short
            };
            out.push(Slash {
                name,
                about,
                hint: String::new(),
                path: text(&s["path"]),
            });
        }
    }
    out
}

/// What's typed after `/` while it's still the command's name: the box
/// holds one line starting with `/` and no space yet.
pub fn typed(input: &str) -> Option<&str> {
    let rest = input.strip_prefix('/')?;
    (!rest.contains(char::is_whitespace) && !rest.starts_with('/')).then_some(rest)
}

/// The commands for `typed`, as the CLIs order them: names starting with
/// it, then names with it inside, then the ones whose description has it.
pub fn matching<'a>(list: &'a [Slash], typed: &str) -> Vec<&'a Slash> {
    let q = typed.to_lowercase();
    let mut out: Vec<&Slash> = list.iter().filter(|s| s.name.to_lowercase().starts_with(&q)).collect();
    for s in list {
        if !out.contains(&s) && s.name.to_lowercase().contains(&q) {
            out.push(s);
        }
    }
    if q.len() > 2 {
        for s in list {
            if !out.contains(&s) && s.about.to_lowercase().contains(&q) {
                out.push(s);
            }
        }
    }
    out
}

/// A message that's a command: (name, what follows). One that starts with
/// a file's path (`/tmp/a.csv …`) isn't.
pub fn parse(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim_start().strip_prefix('/')?;
    let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    (!name.is_empty() && !name.contains('/')).then_some((name, args.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn s(name: &str, about: &str) -> Slash {
        Slash {
            name: name.into(),
            about: about.into(),
            hint: String::new(),
            path: String::new(),
        }
    }

    #[test]
    fn lists_leave_out_what_the_panel_does() {
        let init = json!({"commands": [
            {"name": "compact", "description": "Free up context", "argumentHint": "<instructions>"},
            {"name": "model", "description": "Set the model"},
            {"name": "__remote", "description": "x"},
            {"name": "agents", "description": "(removed) Ask Claude"},
            {"name": "strat-dev", "description": "A skill"}]});
        let names: Vec<String> = of_claude(&init).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["compact", "strat-dev"]);
        let acp = json!([{"name": "goal", "description": "Run until done", "input": {"hint": "objective"}}]);
        assert_eq!(of_acp(&acp)[0].hint, "objective");
        let skills = json!({"data": [{"skills": [
            {"name": "pdf", "description": "PDFs", "enabled": true, "path": "/s/pdf/SKILL.md"},
            {"name": "off", "description": "x", "enabled": false, "path": "/s/off"}]}]});
        let sk = of_codex_skills(&skills);
        assert_eq!((sk.len(), sk[0].path.as_str()), (1, "/s/pdf/SKILL.md"));
    }

    #[test]
    fn typing_narrows_the_list() {
        let list = [
            s("compact", "Free up context"),
            s("context", "Show usage"),
            s("pdf", "Make a compact PDF"),
        ];
        let names = |q: &str| matching(&list, q).iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(""), ["compact", "context", "pdf"]);
        assert_eq!(names("co"), ["compact", "context"]);
        assert_eq!(names("compact"), ["compact", "pdf"]);
        assert_eq!(names("ntex"), ["context", "compact"], "by name, then by what it does");
        assert_eq!(typed("/com"), Some("com"));
        assert_eq!(typed("/compact now"), None);
        assert_eq!(typed("hi /x"), None);
        assert_eq!(typed("//"), None);
        assert_eq!(parse("/review main"), Some(("review", "main")));
        assert_eq!(parse("/compact"), Some(("compact", "")));
        assert_eq!(parse("// a comment"), None);
        assert_eq!(parse("plain"), None);
        assert_eq!(parse("/tmp/a.csv what's this?"), None);
        let hint = |h: &str| Slash {
            hint: h.into(),
            ..s("x", "")
        };
        assert!(!hint("").needs_more() && !hint("[name]").needs_more());
        assert!(!hint("<optional custom summarization instructions>").needs_more());
        assert!(hint("<instruction>").needs_more() && hint("key=value").needs_more());
    }
}
