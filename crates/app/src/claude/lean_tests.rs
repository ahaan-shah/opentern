//! The agent's tools as it sees them now (Dec 2026): the short list and
//! `help`, a wrong call's how-to, settings, the newer chart_view actions,
//! the context sent with each message, and the cursor's presses for them.

use super::cursor::{Place, Spot, Step};
use crate::drive::Driver;
use serde_json::{Value, json};

fn start(name: &str) -> Driver {
    let mut d = Driver::new(name);
    d.wait(|a| a.chart.bars.len() > 80);
    d
}

/// A call as an agent makes it: an MCP `tools/call` to a public tool.
#[track_caller]
fn mcp(d: &mut Driver, chat: u64, name: &str, args: Value) -> Value {
    let n = d.app.claude.answers.len();
    let msg = json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": name, "arguments": args}});
    match d.app.claude_mcp(chat, "r", &msg) {
        Some(r) => r["result"].clone(),
        None => {
            d.wait(|a| a.claude.answers.len() > n);
            d.app.claude.answers[n].clone()
        }
    }
}

fn said(r: &Value) -> String {
    r["content"][0]["text"].as_str().unwrap_or("").to_string()
}

fn failed(r: &Value) -> bool {
    r["isError"].as_bool().unwrap_or(false)
}

#[test]
fn the_agent_gets_the_short_list_and_reads_help_when_it_needs_it() {
    let mut d = start("lean-tools");
    let chat = d.app.new_chat();
    let list = d
        .app
        .claude_mcp(chat, "r", &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .unwrap();
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    for n in ["indicator", "strategy", "settings", "help", "drawings"] {
        assert!(names.contains(&n), "{n} in {names:?}");
    }
    for n in ["add_indicator", "strategy_report", "scripting_guide", "list_scripts"] {
        assert!(!names.contains(&n), "{n} is folded into another");
    }
    // A merged tool reaches its handler.
    let n = d.app.chart.studies.len();
    let r = mcp(&mut d, chat, "indicator", json!({"action": "add", "name": "rsi"}));
    assert!(!failed(&r), "{r}");
    assert_eq!(d.app.chart.studies.len(), n + 1);
    // With its inputs, in the same call.
    let r = mcp(
        &mut d,
        chat,
        "indicator",
        json!({"action": "add", "name": "ema", "inputs": {"Length": 50}}),
    );
    assert!(!failed(&r), "{r}");
    assert!(d.app.chart.studies.last().unwrap().title(true).contains("50"), "{r}");
    // Found by the name add took, too.
    let r = mcp(
        &mut d,
        chat,
        "indicator",
        json!({"action": "set", "id": "EMA 50", "inputs": {"Length": 60}}),
    );
    assert!(!failed(&r) && said(&r).contains("60"), "{r}");
    let r = mcp(&mut d, chat, "indicator", json!({"action": "list", "query": "macd"}));
    assert!(said(&r).contains("MACD"), "{r}");
    // A wrong first try brings the how-to along, once.
    let wrong = json!({"action": "add", "drawings": [{"tool": "squiggle", "points": [{"price": 1}]}]});
    let r = mcp(&mut d, chat, "drawings", wrong.clone());
    assert!(
        failed(&r) && said(&r).contains("How to use drawings") && said(&r).contains("- points"),
        "{r}"
    );
    let r = mcp(&mut d, chat, "drawings", wrong);
    assert!(failed(&r) && !said(&r).contains("How to use"), "{r}");
    // Read first, it isn't sent again either.
    let r = mcp(&mut d, chat, "help", json!({"topic": "replay"}));
    assert!(said(&r).contains("start") && said(&r).contains("- speed"), "{r}");
    let r = mcp(&mut d, chat, "replay", json!({"action": "step"}));
    assert!(failed(&r) && !said(&r).contains("How to use"), "{r}");
    // Scripting is a topic; the old tool's name still answers older chats.
    assert!(said(&mcp(&mut d, chat, "help", json!({"topic": "scripting"}))).contains("Pine"));
    assert!(said(&mcp(&mut d, chat, "scripting_guide", json!({}))).contains("Pine"));
    // Answers are compact JSON.
    let r = mcp(&mut d, chat, "get_chart", json!({}));
    assert!(said(&r).starts_with("{\"") && !said(&r).contains("\n  "), "{r}");
}

#[test]
fn settings_change_the_chart_and_the_app() {
    let mut d = start("lean-settings");
    let chat = d.app.new_chat();
    let r = mcp(&mut d, chat, "settings", json!({"action": "get"}));
    let v: Value = serde_json::from_str(&said(&r)).unwrap();
    assert_eq!(v["chart"]["show_volume"][0], json!(d.app.chart.style.show_volume));
    assert!(v["app"]["alert_sound_takes"]["tone"].as_array().unwrap().len() > 3);

    let r = mcp(
        &mut d,
        chat,
        "settings",
        json!({"action": "set", "scope": "chart", "chart": {"show_volume": false, "countdown": false, "timezone": "utc", "top_margin": 20}}),
    );
    assert!(!failed(&r), "{r}");
    let s = &d.app.chart.style;
    assert!(!s.show_volume && !s.countdown && s.top_margin == 20);
    assert_eq!(s.timezone, crate::chart::style::TimeZoneChoice::Utc);

    let r = mcp(
        &mut d,
        chat,
        "settings",
        json!({"action": "set", "app": {"symbol_logos": false, "alert_sound": {"tone": "harp", "repeat": 2, "volume": 40}}}),
    );
    assert!(!failed(&r), "{r}");
    assert!(!d.app.logos.enabled);
    let spec = crate::sound::defaults(&d.app.store);
    assert_eq!(spec.tone, crate::sound::Tone::Harp);
    assert_eq!(spec.repeat, crate::sound::Repeat::Times(2));
    assert!((spec.volume - 0.4).abs() < 1e-6);

    // Colours and the user's own settings aren't here.
    let r = mcp(
        &mut d,
        chat,
        "settings",
        json!({"action": "set", "chart": {"up_body": "#ff0000"}}),
    );
    assert!(failed(&r) && said(&r).contains("appearance"), "{r}");
    let r = mcp(
        &mut d,
        chat,
        "settings",
        json!({"action": "set", "app": {"language": "fr"}}),
    );
    assert!(failed(&r) && said(&r).contains("user's to change"), "{r}");
    // Nothing changed by a refused call.
    assert!(!d.app.chart.style.show_volume);
}

#[test]
fn chart_view_keeps_charts_in_step_and_minds_the_drawings() {
    let mut d = start("lean-view");
    let chat = d.app.new_chat();
    let ok = |d: &mut Driver, a: Value| {
        let r = mcp(d, chat, "chart_view", a);
        assert!(!failed(&r), "{r}");
        said(&r)
    };
    ok(&mut d, json!({"action": "layout", "charts": 2}));
    let r = ok(&mut d, json!({"action": "sync", "symbol": true, "crosshair": false}));
    assert!(d.app.multi.sync.symbol && !d.app.multi.sync.crosshair, "{r}");
    ok(&mut d, json!({"action": "new_charts", "mode": "blank"}));
    assert_eq!(d.app.layout.new_chart, crate::multi::NewChart::Blank);
    ok(&mut d, json!({"action": "drawings_visible", "on": false}));
    assert!(d.app.layout.hide_drawings);
    ok(&mut d, json!({"action": "lock_drawings", "on": true}));
    assert!(d.app.layout.lock_drawings);
    let was = d.app.layout.magnet;
    ok(&mut d, json!({"action": "magnet"}));
    assert_ne!(d.app.layout.magnet, was);

    // Zooming glides there, and ends exactly where the call put it.
    let r = mcp(&mut d, chat, "chart_view", json!({"action": "zoom", "bars": 30}));
    assert!(!failed(&r), "{r}");
    let to = (d.app.chart.view.right, d.app.chart.view.bar_w);
    assert!(d.app.chart.agent.sliding());
    for _ in 0..60 {
        d.frame(vec![]);
    }
    assert!(!d.app.chart.agent.sliding());
    let now = &d.app.chart.view;
    assert_eq!(now.right, to.0);
    assert!((now.bar_w - to.1).abs() < 1e-4, "{} {}", now.bar_w, to.1);
}

#[test]
fn each_message_says_only_what_the_agent_cant_see() {
    let mut d = start("lean-context");
    let dir = d.app.scripts_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("AGENTS.md"), "Be brief.").unwrap();
    let chat = d.app.new_chat();
    d.app.claude.active = Some(chat);
    d.app.claude.chat_mut(chat).unwrap().folder = Some(dir.clone());
    let c = d.app.claude_context();
    assert!(
        c.contains("Active chart: ") && !c.contains("AGENTS") && !c.contains("folder"),
        "{c}"
    );
    // Started elsewhere (the folder moved): then it's said.
    d.app.claude.chat_mut(chat).unwrap().folder = Some(dir.join("old"));
    assert!(d.app.claude_context().contains("The scripts folder is now"));
    let s = d.app.claude_system(super::agent::Agent::Claude);
    assert!(s.contains("help {tool}") && s.len() < 1400, "{} chars", s.len());
}

#[test]
fn the_cursor_presses_what_the_newer_tools_change() {
    let mut d = start("lean-leads");
    let press = |s: Spot| vec![Step::press(s)];
    let leads = |d: &mut Driver, name: &str, a: Value| d.app.agent_leads(name, &a);
    let id = d.app.chart.id;
    // A setting: where it shows, and nowhere when it shows nowhere.
    let logos = !d.app.logos.enabled;
    assert_eq!(
        leads(
            &mut d,
            "settings",
            json!({"action": "set", "app": {"symbol_logos": logos}})
        ),
        press(Spot::Setting(id, Place::Legend))
    );
    for (tool, a) in [
        (
            "settings",
            json!({"action": "set", "app": {"alert_sound": {"volume": 50}}}),
        ),
        ("settings", json!({"action": "set", "chart": {"right_margin": 30}})),
        ("appearance", json!({"action": "font", "name": "Inter"})),
        ("chart_view", json!({"action": "sync", "symbol": true})),
    ] {
        assert!(leads(&mut d, tool, a.clone()).is_empty(), "{a}");
    }
    let on = d.app.chart.style.countdown;
    let countdown = |on: bool| json!({"action": "set", "chart": {"countdown": on}});
    assert_eq!(
        leads(&mut d, "settings", countdown(!on)),
        press(Spot::Setting(id, Place::Price))
    );
    assert!(leads(&mut d, "settings", countdown(on)).is_empty(), "already so");
    let line = leads(&mut d, "chart_view", json!({"action": "chart_type", "type": "line"}));
    assert_eq!(line, press(Spot::Bar("bars")));
    let kind = d.app.chart.style.kind.name().to_string();
    assert!(
        leads(&mut d, "chart_view", json!({"action": "chart_type", "type": kind})).is_empty(),
        "already that type"
    );
    assert_eq!(
        leads(&mut d, "chart_view", json!({"action": "layout", "charts": 2})),
        press(Spot::Bar("grid"))
    );
    let magnet = !d.app.layout.magnet;
    assert_eq!(
        leads(&mut d, "chart_view", json!({"action": "magnet", "on": magnet})),
        press(Spot::Bar("magnet"))
    );
    assert!(leads(&mut d, "chart_view", json!({"action": "magnet", "on": !magnet})).is_empty());
    assert_eq!(
        leads(&mut d, "snapshot", json!({"to": "file"})),
        press(Spot::Bar("snapshot"))
    );
    assert!(
        leads(&mut d, "snapshot", json!({})).is_empty(),
        "its own look needs a clear screen"
    );
    assert_eq!(
        leads(&mut d, "layouts", json!({"action": "save_as", "name": "x"})),
        press(Spot::Bar("layout"))
    );
    assert_eq!(
        leads(&mut d, "workspaces", json!({"action": "new"})),
        press(Spot::Bar("new_workspace"))
    );
    d.app.new_workspace();
    d.app.modal = None;
    assert_eq!(
        leads(&mut d, "workspaces", json!({"action": "switch", "number": 1})),
        press(Spot::Workspace(0))
    );
    assert!(
        leads(&mut d, "workspaces", json!({"action": "switch", "number": 2})).is_empty(),
        "it's shown"
    );
}

#[test]
fn a_setting_changes_as_the_cursor_presses_where_it_shows() {
    let mut d = start("lean-setting");
    d.app.agent_anim = true;
    d.app.chart.style.show_volume = true;
    d.app.chart.style.countdown = true;
    d.frame(vec![]);
    let vol = |d: &mut Driver| d.texts().iter().any(|t| t.starts_with("Vol ") && t != "Vol 20");
    assert!(vol(&mut d));
    let a = json!({"action": "set", "chart": {"show_volume": false, "countdown": false}});
    assert!(
        d.app.claude_tool(1, "r", &json!(1), "settings", &a).is_none(),
        "it waits"
    );
    d.frame(vec![]);
    assert!(vol(&mut d), "not before the press");
    // One place after the other, each changed as it's pressed.
    let mut steps = Vec::new();
    for _ in 0..180 {
        d.frame(vec![]);
        let s = (d.app.chart.style.show_volume, d.app.chart.style.countdown);
        if steps.last() != Some(&s) {
            steps.push(s);
        }
    }
    assert_eq!(steps, [(true, true), (true, false), (false, false)]);
    assert!(!vol(&mut d));
}

#[test]
fn an_indicator_fades_where_it_is_when_hidden() {
    let mut d = start("lean-hide");
    d.app.agent_anim = true;
    let id = d.app.chart.id;
    let vol = |d: &Driver| {
        let s = d.app.chart.studies.iter().find(|s| s.meta().id == "volume").unwrap();
        (s.uid, s.visible)
    };
    let uid = vol(&d).0;
    let a = |on: bool| json!({"action": if on { "show" } else { "hide" }, "name": "Volume"});
    assert_eq!(
        d.app.agent_leads("indicator", &a(false)),
        [Step::erase(Spot::Study(id, uid))]
    );
    assert!(d.app.agent_leads("indicator", &a(true)).is_empty(), "already shown");
    assert!(d.app.claude_tool(1, "r", &json!(1), "indicator", &a(false)).is_none());
    d.frame(vec![]);
    assert!(vol(&d).1, "not before the press");
    for _ in 0..120 {
        d.frame(vec![]);
    }
    assert!(!vol(&d).1);
    assert_eq!(
        d.app.agent_leads("indicator", &a(true)),
        [Step::press(Spot::Study(id, uid))]
    );
}

#[test]
fn chart_types_melt_into_each_other() {
    let mut d = start("lean-melt");
    d.app.agent_anim = true;
    let id = d.app.chart.id;
    let set = |d: &mut Driver, kind: &str| {
        let a = json!({"action": "chart_type", "type": kind});
        let _ = d.app.claude_tool(1, "r", &json!(1), "chart_view", &a);
        let was = d.app.chart.style.kind;
        for _ in 0..120 {
            d.frame(vec![]);
            if d.app.chart.style.kind != was {
                break;
            }
        }
        d.app.cursor.melting(id)
    };
    // Heikin Ashi has bars of its own, one for each; bricks don't.
    assert!(set(&mut d, "heikin_ashi"));
    let bars = d.app.chart.bars.clone();
    for _ in 0..60 {
        d.frame(vec![]);
    }
    assert!(!d.app.cursor.melting(id), "done");
    assert_eq!(d.app.chart.bars.len(), bars.len(), "its bars are its own again");
    assert!(set(&mut d, "line"));
    assert!(!set(&mut d, "renko"));
}

fn command(name: &str, hint: &str) -> super::slash::Slash {
    super::slash::Slash {
        name: name.into(),
        about: format!("What {name} does"),
        hint: hint.into(),
        path: String::new(),
    }
}

#[test]
fn slash_lists_the_agents_commands_as_you_type() {
    use super::Agent;
    let mut d = start("lean-slash");
    d.app.layout.widget = Some(crate::shell::Widget::Claude);
    d.app.claude_load();
    d.app.claude.added = Agent::ALL.to_vec();
    d.app.claude.agent = Some(Agent::Claude);
    // As if it's installed (GitHub's machines don't have it).
    d.app.claude.cli = Some(Some("claude".into()));
    // Another test's stand-in CLI (OPENTERN_CLAUDE is the whole process's)
    // would have the sign-in checked, the box gone meanwhile.
    d.app.claude.auth.insert(Agent::Claude, super::auth::Auth::In);
    // Listed already: nothing is asked of the CLI.
    d.app.claude.slash_asked.insert(Agent::Claude);
    d.app.claude.slash.insert(
        Agent::Claude,
        vec![
            command("compact", "<optional instructions>"),
            command("context", ""),
            command("review", "<pr>"),
        ],
    );
    let id = egui::Id::new("claude-input");
    for _ in 0..3 {
        d.ctx.memory_mut(|m| m.request_focus(id));
        d.frame(vec![]);
    }
    let set = |d: &mut Driver, s: &str| {
        d.app.claude.input = s.into();
        d.ctx.memory_mut(|m| m.request_focus(egui::Id::new("claude-input")));
        // Past its opening.
        for _ in 0..25 {
            d.frame(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
    };
    set(&mut d, "/");
    let texts = d.texts();
    assert!(
        ["/compact", "/context", "/review"]
            .iter()
            .all(|n| texts.iter().any(|t| t == n)),
        "{texts:?}"
    );
    // Above the box, as wide as it.
    let row = d.text_rect("/compact").unwrap();
    let boxed = d.app.claude.composer.unwrap();
    assert!(
        row.bottom() < boxed.top() && row.left() < boxed.left() + 30.0,
        "{row:?} {boxed:?}"
    );
    // Long lists scroll at 7 rows, the list's top edge 7 rows above the box.
    d.app
        .claude
        .slash
        .get_mut(&Agent::Claude)
        .unwrap()
        .extend((0..9).map(|k| command(&format!("cmd{k}"), "")));
    set(&mut d, "/");
    let row = d.text_rect("/compact").unwrap();
    assert!(boxed.top() - row.top() > 6.0 * 32.0, "{row:?} {boxed:?}");
    let texts = d.texts();
    assert!(!texts.iter().any(|t| t == "/cmd8"), "the rest scroll");
    assert!(!texts.iter().any(|t| t == "What compact does"), "names only");
    // Down goes on past the rows in view, the list following, and round
    // from the last to the first.
    let settle = |d: &mut Driver| {
        for _ in 0..40 {
            d.frame(vec![]);
        }
    };
    for _ in 0..11 {
        d.key(egui::Key::ArrowDown, egui::Modifiers::NONE);
    }
    settle(&mut d);
    let (focus, texts) = (d.ctx.memory(|m| m.focused()), d.texts());
    assert_eq!(d.app.claude.slash_pick, 11, "focus {focus:?}, {texts:?}");
    assert!(d.texts().iter().any(|t| t == "/cmd8"), "the last one is in view");
    d.key(egui::Key::ArrowDown, egui::Modifiers::NONE);
    settle(&mut d);
    assert_eq!(d.app.claude.slash_pick, 0);
    let texts = d.texts();
    assert!(
        texts.iter().any(|t| t == "/compact") && !texts.iter().any(|t| t == "/cmd8"),
        "back at the top: {texts:?}"
    );
    set(&mut d, "/con");
    let texts = d.texts();
    assert!(
        texts.iter().any(|t| t == "/context") && !texts.iter().any(|t| t == "/review"),
        "{texts:?}"
    );
    // Down, then Tab: the second one is filled in.
    set(&mut d, "/co");
    d.key(egui::Key::ArrowDown, egui::Modifiers::NONE);
    d.key(egui::Key::Tab, egui::Modifiers::NONE);
    d.frame(vec![]);
    assert_eq!(d.app.claude.input, "/context ");
    assert!(!d.texts().iter().any(|t| t == "/compact"), "closed once filled in");
    // Esc closes it until the text changes.
    set(&mut d, "/re");
    d.key(egui::Key::Escape, egui::Modifiers::NONE);
    d.frame(vec![]);
    assert!(!d.texts().iter().any(|t| t == "/review"));
    set(&mut d, "/rev");
    assert!(d.texts().iter().any(|t| t == "/review"));
    // Enter on one that needs more fills it in and waits.
    d.key(egui::Key::Enter, egui::Modifiers::NONE);
    d.frame(vec![]);
    assert_eq!(d.app.claude.input, "/review ");
    // Plain text: no list.
    set(&mut d, "hello /compact");
    assert!(!d.texts().iter().any(|t| t == "/compact"));
}

#[test]
fn each_agent_offers_its_own_modes() {
    use super::Agent;
    use super::process::Mode;
    assert_eq!(
        Mode::offered(Agent::Claude),
        [Mode::Manual, Mode::AcceptEdits, Mode::Auto, Mode::Plan]
    );
    assert_eq!(Mode::offered(Agent::Codex), [Mode::Manual, Mode::Auto]);
    assert_eq!(Mode::offered(Agent::OpenCode), [Mode::Manual, Mode::Auto, Mode::Plan]);
    // A mode an agent hasn't got asks first.
    assert_eq!(Mode::Plan.fit(Agent::Codex), Mode::Manual);
    assert_eq!(Mode::AcceptEdits.fit(Agent::OpenCode), Mode::Manual);
    let mut d = start("lean-modes");
    d.app.claude_load();
    d.app.claude.agent = Some(Agent::Claude);
    d.app.claude_set_mode(Mode::Plan);
    d.app.claude.agent = Some(Agent::Codex);
    assert_eq!(
        d.app.claude.mode_for(Agent::Codex),
        Mode::Auto,
        "each remembers its own"
    );
    assert_eq!(d.app.claude.mode_for(Agent::Claude), Mode::Plan);
    let chat = d.app.new_chat();
    assert_eq!(d.app.claude.chat_mut(chat).unwrap().mode, Mode::Auto);
}

/// The agent lists, saves, applies and deletes input presets, and its undo
/// takes each back, a strategy's properties too.
#[test]
fn input_presets_and_their_undo() {
    use opentern_series::study::Value as In;
    let mut d = start("lean-presets");
    let dir = d.app.scripts_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("cross.pine"),
        "//@version=5\nstrategy(\"Cross\", overlay = true)\nfast = input.int(5, \"Fast\")\n\
         if ta.crossover(close, ta.sma(close, fast))\n    strategy.entry(\"L\", strategy.long)\n",
    )
    .unwrap();
    d.app.add_script("cross.pine");
    let there = |a: &crate::app::App| a.chart.studies.iter().any(|s| s.meta().id == "pine:cross.pine");
    d.wait(there);
    let study = |d: &Driver| {
        let mut all = d.app.chart.studies.iter();
        let s = all.find(|s| s.meta().id == "pine:cross.pine").unwrap();
        (s.uid, s.meta(), s.inst.inputs.clone())
    };
    let set = |d: &mut Driver, v: i64| {
        let (uid, _, mut inputs) = study(d);
        inputs.set("fast", In::Int(v));
        d.app.chart.set_inputs(uid, &inputs);
    };
    let ask = |what: &str, preset: &str| json!({"action": "defaults", "name": "Cross", "do": what, "preset": preset});
    let chat = d.app.new_chat();
    set(&mut d, 8);
    let r = mcp(&mut d, chat, "indicator", ask("save_preset", "Mine"));
    assert!(!failed(&r), "{r}");
    let r = mcp(&mut d, chat, "indicator", ask("presets", ""));
    assert!(!failed(&r) && said(&r).contains("Mine"), "{r}");
    let own = json!({"slippage": 3});
    d.app.set_strategy_overrides("cross.pine", own.clone());
    set(&mut d, 12);
    let r = mcp(&mut d, chat, "indicator", ask("apply_preset", "Mine"));
    assert!(!failed(&r), "{r}");
    assert_eq!(study(&d).2.int("fast"), 8);
    assert_eq!(d.app.strategy_overrides("cross.pine"), json!({}));
    let r = mcp(&mut d, chat, "undo", json!({}));
    assert!(!failed(&r), "{r}");
    d.wait(there);
    assert_eq!(study(&d).2.int("fast"), 12);
    assert_eq!(d.app.strategy_overrides("cross.pine"), own);
    let m = study(&d).1;
    let r = mcp(&mut d, chat, "indicator", ask("delete_preset", "Mine"));
    assert!(!failed(&r) && d.app.presets(m).is_empty(), "{r}");
    let r = mcp(&mut d, chat, "undo", json!({}));
    assert!(!failed(&r) && d.app.presets(m) == ["Mine"], "{r}");
    for (what, name) in [
        ("apply_preset", "Other"),
        ("delete_preset", ""),
        ("some_preset", "Mine"),
    ] {
        assert!(failed(&mcp(&mut d, chat, "indicator", ask(what, name))), "{what}");
    }
}
