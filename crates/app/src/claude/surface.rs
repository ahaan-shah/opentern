//! What the agents see of the app's tools, kept small because it rides on
//! every request: each tool's name, one line, and its arguments' names and
//! types. How to use one in full (every action and argument) is `help`,
//! asked for when it's needed, the way a terminal agent reads `--help`.
//!
//! The full reference stays in `tools::specs()`, written once. A few public
//! tools stand for several of those (`indicator` for list, add and remove;
//! `strategy` for the report and its settings): [`route`] turns a call into
//! the handler's own name, so the cursor, undo and the panel's step rows
//! keep working on one set of names.

use super::control::{norm, st};
use serde_json::{Map, Value, json};

/// A tool as the agent sees it.
struct Public {
    name: &'static str,
    /// What it's for and its actions, on one line.
    short: &'static str,
    /// The reference tools (`tools::specs`) whose arguments and docs it
    /// carries.
    from: &'static [&'static str],
}

const PUBLIC: &[Public] = &[
    Public {
        name: "get_chart",
        short: "What the active chart shows now: symbol, interval, type, last bars, indicators and scripts with their latest values and errors, the Editor's open file.",
        from: &["get_chart"],
    },
    Public {
        name: "get_bars",
        short: "OHLCV bars as CSV, the chart's or any symbol's and interval's (the chart stays as it is): the latest count, or from/to.",
        from: &["get_bars"],
    },
    Public {
        name: "symbol_info",
        short: "A symbol's facts: exchange, kind, currency, tick size, its session now or next, data delay.",
        from: &["symbol_info"],
    },
    Public {
        name: "search_symbols",
        short: "Finds symbol ids (BINANCE:BTCUSDT, NASDAQ:AAPL, NSE:RELIANCE) by ticker or name.",
        from: &["search_symbols"],
    },
    Public {
        name: "open_symbol",
        short: "Shows a symbol on the active chart (an id or a ticker).",
        from: &["open_symbol"],
    },
    Public {
        name: "set_timeframe",
        short: "Changes the active chart's interval (1m, 15m, 1h, 4h, 1D, 1W, …).",
        from: &["set_timeframe"],
    },
    Public {
        name: "chart_view",
        short: "View and grid: chart_type, go_to, view, pan, zoom, price_range, reset, scale, layout {charts}, activate, maximize, reset_sizes, compare, remove_compare, indicator_template, alert_lines, sync {symbol?}, new_charts, drawings_visible, lock_drawings, magnet.",
        from: &["chart_view"],
    },
    Public {
        name: "snapshot",
        short: "A picture of the charts as the user sees them; or one saved for the user (to: file or clipboard).",
        from: &["snapshot"],
    },
    Public {
        name: "indicator",
        short: "Indicators and scripts on the chart. Actions: list (built-ins), add (inputs and style too), remove, get, values, set (inputs), style, visibility, defaults, show, hide (the volume bars: Volume).",
        from: &[
            "indicator",
            "list_indicators",
            "add_indicator",
            "add_script_to_chart",
            "remove_from_chart",
        ],
    },
    Public {
        name: "check_script",
        short: "Compiles a script as the chart would: its errors with line numbers, or what it declares. Run it after editing one.",
        from: &["check_script"],
    },
    Public {
        name: "debug_script",
        short: "A Pine script's variables bar by bar (the Editor's debugger), and where it failed.",
        from: &["debug_script"],
    },
    Public {
        name: "export",
        short: "Writes bars, an indicator's values, a strategy's trades or the screener to a CSV file in the scripts folder.",
        from: &["export"],
    },
    Public {
        name: "drawings",
        short: "Draws on the chart as the user would (lines, channels, fibs, positions, patterns, text, …). Actions: add {drawings: [{tool: horizontal_line, points: [{price}]}]} (points take time or bars_ago, and price), list, edit, remove, clear, defaults, templates, template.",
        from: &["drawings"],
    },
    Public {
        name: "replay",
        short: "Bar replay. Actions: start, step, play, pause, stop, status.",
        from: &["replay"],
    },
    Public {
        name: "alerts",
        short: "Alerts on a price, % move, drawing, indicator or script, for a symbol or a watchlist. Actions: list, create (e.g. {value: 60000, op: crossing}; or change_pct, drawing, indicator), delete, pause, resume, move, delete_all.",
        from: &["alerts"],
    },
    Public {
        name: "watchlist",
        short: "Watchlists. Actions: list, show, create, switch, rename, delete, add, remove, add_section, flag.",
        from: &["watchlist"],
    },
    Public {
        name: "screener",
        short: "The Screener. Actions: get, set, run, results, to_watchlist.",
        from: &["screener"],
    },
    Public {
        name: "strategy",
        short: "A strategy on the chart. Actions: report (TradingView's metrics and the latest trades; the default), settings (capital, sizing, commission, …).",
        from: &["strategy_report", "strategy_settings"],
    },
    Public {
        name: "strategy_lab",
        short: "Optimize, walk-forward, Monte Carlo and portfolio runs of the chart's strategy. Actions: get, set, run, results, apply, stop.",
        from: &["strategy_lab"],
    },
    Public {
        name: "paper_trading",
        short: "Simulated accounts and orders. Actions: account, order, cancel, modify, close, create_account, account_settings, switch_account, reset_account, delete_account.",
        from: &["paper_trading"],
    },
    Public {
        name: "workspaces",
        short: "Workspaces (the numbered pills, each its own charts). Actions: list, switch, new, close, reopen, rename, duplicate, move.",
        from: &["workspaces"],
    },
    Public {
        name: "layouts",
        short: "Saved layouts. Actions: list, save, save_as, open, new, copy, rename, delete, autosave.",
        from: &["layouts"],
    },
    Public {
        name: "templates",
        short: "Saved chart, indicator and screener templates. Actions: list, save, apply, delete, star.",
        from: &["templates"],
    },
    Public {
        name: "appearance",
        short: "The theme, the app's font and the charts' colours. Actions: get, set, reset, theme, font.",
        from: &["appearance"],
    },
    Public {
        name: "settings",
        short: "Chart settings (status line, scales, margins, precision, timezone, session, …) and app ones (symbol logos, large numbers, alert sound, alerts while closed). Actions: get, set (e.g. {chart: {countdown: false}}).",
        from: &["settings"],
    },
    Public {
        name: "desk",
        short: "Desks (panel layouts). Actions: get, add {panel, where: left|right|top|bottom|tab, beside?, size?}, move, remove, resize, fold, unfold, maximize, restore, switch, visit {desk} (for a job), back, new {name, panels}, rename, duplicate, delete.",
        from: &["desk"],
    },
    Public {
        name: "open_panel",
        short: "Shows or sizes a panel: a bottom tab (screener, editor, report, lab, paper, alerts, …; a file in the editor) or a side one (watchlist, news, calendar, order flow, …).",
        from: &["open_panel", "open_in_editor"],
    },
    Public {
        name: "news",
        short: "The latest headlines about a symbol.",
        from: &["news"],
    },
    Public {
        name: "calendar",
        short: "Market holidays and special sessions, and a symbol's dividends, splits and earnings.",
        from: &["calendar"],
    },
    Public {
        name: "seasonality",
        short: "A symbol's monthly returns, year by year.",
        from: &["seasonality"],
    },
    Public {
        name: "order_flow",
        short: "A crypto symbol's live order book, delta, traded volume and tape. Actions: book, delta, traded, trades, open.",
        from: &["order_flow"],
    },
    Public {
        name: "market_overview",
        short: "The S&P 500, NIFTY 500 or top coins by sector: heatmap and sector charts, with their numbers and findings. Actions: get, open, close.",
        from: &["market_overview"],
    },
    Public {
        name: "custom_index",
        short: "The user's custom indices (weighted baskets). Actions: list, get, compare, create, edit, exclude, include, rebalance, delete, open.",
        from: &["custom_index"],
    },
    Public {
        name: "undo",
        short: "Takes back what you changed with these tools in this chat. Actions: undo, list.",
        from: &["undo"],
    },
    Public {
        name: "help",
        short: "How to use one of these tools: every action and argument. Also the topic \"scripting\": the script API for Luau, JavaScript, TypeScript and Python, and Pine notes.",
        from: &["help"],
    },
];

/// The public tools, as sent with every request.
pub fn surface() -> Value {
    let specs = super::tools::specs();
    let by_name = |n: &str| specs.as_array().into_iter().flatten().find(|t| t["name"] == n);
    let tools: Vec<Value> = PUBLIC
        .iter()
        .map(|p| {
            let mut props = Map::new();
            let mut required: Vec<Value> = Vec::new();
            let merged = p.from.len() > 1 && p.name != "open_panel";
            if merged {
                props.insert("action".into(), json!({}));
            }
            for (k, f) in p.from.iter().enumerate() {
                let Some(t) = by_name(f) else { continue };
                if let Some(o) = t["inputSchema"]["properties"].as_object() {
                    for (name, schema) in o {
                        // Only the type, and not "string" (what anything
                        // untyped reads as): what it means is in help.
                        let lean = match schema.get("type") {
                            Some(ty) if ty != "string" => json!({"type": ty}),
                            _ => json!({}),
                        };
                        props.entry(name.clone()).or_insert(lean);
                    }
                }
                // A merged tool's own arguments are all optional: which
                // ones an action needs is in help.
                if k == 0 && !merged {
                    required = t["inputSchema"]["required"].as_array().cloned().unwrap_or_default();
                }
            }
            let mut schema = json!({"type": "object", "properties": props});
            if !required.is_empty() {
                schema["required"] = Value::Array(required);
            }
            json!({"name": p.name, "description": p.short, "inputSchema": schema})
        })
        .collect();
    Value::Array(tools)
}

/// Whether `name` is a tool the agents are offered.
pub fn is_public(name: &str) -> bool {
    PUBLIC.iter().any(|p| p.name == name)
}

/// A call to a public tool as the handler that does it: its name and
/// arguments. Older names (from chats before this) pass through.
pub fn route(name: &str, a: &Value) -> (String, Value) {
    let action = norm(st(a, "action"));
    let file = ["file", "path", "file_path"]
        .iter()
        .find_map(|k| a.get(*k).and_then(Value::as_str));
    let named = |n: &str| (n.to_string(), a.clone());
    match name {
        "indicator" => match action.as_str() {
            "list" | "search" | "builtins" => named("list_indicators"),
            "add" if file.is_some() || is_script(st(a, "name")) => {
                let mut a = a.clone();
                if file.is_none()
                    && let Some(o) = a.as_object_mut()
                {
                    let n = o.get("name").cloned().unwrap_or(Value::Null);
                    o.insert("file".into(), n);
                }
                ("add_script_to_chart".into(), a)
            }
            "add" => {
                let mut a = a.clone();
                if let Some(o) = a.as_object_mut()
                    && !o.contains_key("id")
                {
                    let n = o.get("name").cloned().unwrap_or(Value::Null);
                    o.insert("id".into(), n);
                }
                ("add_indicator".into(), a)
            }
            "remove" | "delete" => named("remove_from_chart"),
            _ => named("indicator"),
        },
        "strategy" => match action.as_str() {
            "settings" | "properties" | "set" | "reset" => named("strategy_settings"),
            _ => named("strategy_report"),
        },
        "open_panel" if file.is_some() && matches!(norm(st(a, "tab")).as_str(), "" | "editor") => {
            named("open_in_editor")
        }
        "scripting_guide" => ("help".into(), json!({"topic": "scripting"})),
        _ => named(name),
    }
}

/// A script's file name rather than a built-in's (`add` takes either).
fn is_script(s: &str) -> bool {
    let s = s.to_lowercase();
    [".pine", ".luau", ".lua", ".js", ".ts", ".py"]
        .iter()
        .any(|e| s.ends_with(e))
}

/// `help`'s answer: one tool's actions and arguments in full, a topic, or
/// the list of tools.
pub fn help(topic: &str) -> Result<String, String> {
    let t = norm(topic);
    if matches!(
        t.as_str(),
        "scripting" | "scripts" | "script" | "pine" | "luau" | "javascript" | "typescript" | "python"
    ) {
        return Ok(super::tools::GUIDE.to_string());
    }
    let Some(p) = PUBLIC.iter().find(|p| norm(p.name) == t) else {
        let all: Vec<String> = PUBLIC.iter().map(|p| format!("{}: {}", p.name, p.short)).collect();
        if t.is_empty() {
            return Ok(all.join("\n"));
        }
        return Err(format!(
            "There's no tool or topic \"{topic}\". The tools:\n{}",
            all.join("\n")
        ));
    };
    let specs = super::tools::specs();
    let mut out = String::new();
    if let Some(intro) = INTRO.iter().find(|(n, _)| *n == p.name).map(|(_, t)| *t) {
        out.push_str(intro);
        out.push_str("\n\n");
    }
    let mut seen: Vec<String> = Vec::new();
    for f in p.from {
        let Some(s) = specs.as_array().into_iter().flatten().find(|x| x["name"] == *f) else {
            continue;
        };
        if p.from.len() > 1 {
            out.push_str(&format!("[{}] ", part_name(p.name, f)));
        }
        out.push_str(s["description"].as_str().unwrap_or(""));
        out.push('\n');
        let required: Vec<&str> = s["inputSchema"]["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if let Some(o) = s["inputSchema"]["properties"].as_object() {
            for (name, schema) in o {
                if seen.contains(name) && schema.get("description").is_none() {
                    continue;
                }
                seen.push(name.clone());
                let ty = schema.get("type").and_then(Value::as_str).unwrap_or("any");
                let need = if required.contains(&name.as_str()) {
                    ", required"
                } else {
                    ""
                };
                match schema.get("description").and_then(Value::as_str) {
                    Some(d) => out.push_str(&format!("- {name} ({ty}{need}): {d}\n")),
                    None => out.push_str(&format!("- {name} ({ty}{need})\n")),
                }
            }
        }
        out.push('\n');
    }
    Ok(out.trim_end().to_string())
}

/// What a merged tool's action is called, for help's headings.
fn part_name(public: &str, from: &str) -> String {
    match (public, from) {
        ("indicator", "list_indicators") => "action list".into(),
        ("indicator", "add_indicator") => "action add, a built-in (name or id)".into(),
        ("indicator", "add_script_to_chart") => "action add, a script (file)".into(),
        ("indicator", "remove_from_chart") => "action remove".into(),
        ("strategy", "strategy_report") => "action report (the default)".into(),
        ("strategy", "strategy_settings") => "action settings".into(),
        ("open_panel", "open_in_editor") => "a file in the Editor: {tab: editor, file}".into(),
        _ => format!("action {}", from),
    }
}

/// A line before a merged tool's reference.
const INTRO: &[(&str, &str)] = &[
    (
        "indicator",
        "indicator {action, …}: list {query?} the built-ins; add {name} a built-in by name or id, or add {file} a script from the scripts folder; remove {name}; and the settings of one on the chart: get, values, set, style, visibility, defaults, show, hide {name, …}.",
    ),
    (
        "strategy",
        "strategy {action?, file?}: report (the default) or settings {set?, reset?}. file picks the strategy when there's more than one on the chart.",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The tools sent with every request stay small: under a third of what
    /// they were (39 KB, about 10k tokens, before Dec 2026).
    #[test]
    fn the_tools_sent_stay_small() {
        let s = serde_json::to_string(&surface()).unwrap();
        eprintln!("tools sent: {} bytes", s.len());
        assert!(s.len() < 12_500, "{} bytes", s.len());
    }

    /// Every public tool is answered, its parts are real tools, and every
    /// one of those is reachable.
    #[test]
    fn every_tool_is_offered_and_documented() {
        let specs = super::super::tools::specs();
        let names: Vec<&str> = specs
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        for p in PUBLIC {
            for f in p.from {
                assert!(names.contains(f), "{} draws on {f}, which isn't a tool", p.name);
            }
            assert!(help(p.name).is_ok(), "{}", p.name);
            assert!(p.short.len() < 300, "{}'s line is long", p.name);
        }
        let reached: Vec<&str> = PUBLIC.iter().flat_map(|p| p.from.iter().copied()).collect();
        for n in names {
            let gone = ["list_scripts", "scripting_guide"];
            assert!(reached.contains(&n) || gone.contains(&n), "{n} isn't offered");
        }
    }

    #[test]
    fn merged_tools_reach_their_handlers() {
        let r = |n: &str, a: Value| route(n, &a);
        assert_eq!(
            r("indicator", json!({"action": "add", "name": "RSI"})).0,
            "add_indicator"
        );
        assert_eq!(r("indicator", json!({"action": "add", "name": "RSI"})).1["id"], "RSI");
        assert_eq!(
            r("indicator", json!({"action": "add", "file": "x.pine"})).0,
            "add_script_to_chart"
        );
        assert_eq!(
            r("indicator", json!({"action": "add", "name": "x.pine"})).1["file"],
            "x.pine"
        );
        assert_eq!(
            r("indicator", json!({"action": "remove", "name": "RSI"})).0,
            "remove_from_chart"
        );
        assert_eq!(r("indicator", json!({"action": "list"})).0, "list_indicators");
        assert_eq!(r("indicator", json!({"action": "set", "name": "RSI"})).0, "indicator");
        assert_eq!(r("strategy", json!({})).0, "strategy_report");
        assert_eq!(r("strategy", json!({"action": "settings"})).0, "strategy_settings");
        assert_eq!(
            r("open_panel", json!({"tab": "editor", "file": "a.pine"})).0,
            "open_in_editor"
        );
        assert_eq!(r("open_panel", json!({"tab": "screener"})).0, "open_panel");
        assert_eq!(r("scripting_guide", json!({})).1["topic"], "scripting");
    }

    #[test]
    fn help_reads_like_a_manual() {
        let h = help("drawings").unwrap();
        assert!(h.contains("fib_retracement") && h.contains("- points"), "{h}");
        let h = help("indicator").unwrap();
        assert!(h.contains("[action list]") && h.contains("- inputs"), "{h}");
        assert!(help("scripting").unwrap().contains("Pine"));
        assert!(help("").unwrap().contains("drawings:"));
        assert!(help("nonsense").is_err());
    }
}
