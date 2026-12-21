//! A benchmark of the agent panel on real agents (uses the accounts; run by
//! hand, never in CI): a fixed set of prompts, each in a new chat on demo
//! data in a throwaway workspace, then a check of the app's state.
//! Written so it builds on older trees too, to compare two versions.
//!
//! `OPENTERN_BENCH_AGENT=claude|codex|agy|opencode OPENTERN_BENCH_OUT=<file.jsonl>
//!  cargo test -p opentern --bin opentern bench_agent -- --ignored --nocapture`
//! `OPENTERN_BENCH_ONLY=2,5` runs some prompts only.

use super::{Agent, Item, Mode};
use crate::app::App;
use crate::drive::Driver;
use serde_json::json;
use std::io::Write;
use std::time::{Duration, Instant};

type Check = fn(&App) -> bool;

fn studies(a: &App, id: &str) -> usize {
    a.chart.studies.iter().filter(|s| s.meta().id == id).count()
}

fn listed(a: &App, t: &str) -> bool {
    a.watchlists.iter().any(|w| {
        w.items
            .iter()
            .any(|i| matches!(i, crate::watchlists::Item::Symbol(s) if s.id.ends_with(&format!(":{t}"))))
    })
}

pub const PROMPTS: &[(&str, &str, Check)] = &[
    (
        "read",
        "What's the RSI(14) on my chart right now? Is it overbought?",
        |_| true,
    ),
    ("symbol", "Switch the chart to ETHUSDT on the 4 hour interval.", |a| {
        a.chart.symbol.id.contains("ETHUSDT") && a.chart.tf == opentern_core::Timeframe::parse("4h").unwrap()
    }),
    ("emas", "Add a 50 and a 200 EMA to the chart.", |a| {
        studies(a, "ema") >= 2
    }),
    (
        "hline",
        "Draw a horizontal line at the highest high of the last 100 bars.",
        |a| {
            let hi = a
                .chart
                .bars
                .iter()
                .rev()
                .take(100)
                .map(|b| b.high)
                .fold(f64::MIN, f64::max);
            a.chart.drawings.iter().any(|d| {
                d.tool == crate::chart::draw::Tool::HorizontalLine
                    && d.pts.first().is_some_and(|p| (p.p - hi).abs() < hi * 0.002)
            })
        },
    ),
    ("alert", "Set an alert for when BTCUSDT crosses 60000.", |a| {
        !a.alerts.list.is_empty()
    }),
    (
        "strategy",
        "Write a Pine strategy that buys when the 20 EMA crosses above the 50 EMA and sells on the cross back down. Put it on the chart and tell me its net profit.",
        |a| a.strategies.current().is_some(),
    ),
    (
        "settings",
        "Hide the volume and the countdown to the bar close, and switch the chart to a line chart.",
        |a| {
            let s = &a.chart.style;
            !s.show_volume && !s.countdown && s.kind == crate::chart::style::SeriesKind::Line
        },
    ),
    ("watchlist", "Add AAPL, MSFT and NVDA to my watchlist.", |a| {
        ["AAPL", "MSFT", "NVDA"].iter().all(|t| listed(a, t))
    }),
    (
        "multi",
        "Show two charts side by side and keep their symbols in sync.",
        |a| a.chart_count() == 2 && a.multi.sync.symbol,
    ),
];

#[test]
#[ignore]
fn bench_agent() {
    let agent = match std::env::var("OPENTERN_BENCH_AGENT").as_deref() {
        Ok("codex") => Agent::Codex,
        Ok("agy") => Agent::Antigravity,
        Ok("opencode") => Agent::OpenCode,
        Ok("claude") => Agent::Claude,
        _ => panic!("set OPENTERN_BENCH_AGENT"),
    };
    let out = std::env::var("OPENTERN_BENCH_OUT").expect("set OPENTERN_BENCH_OUT");
    let only: Option<Vec<usize>> = std::env::var("OPENTERN_BENCH_ONLY")
        .ok()
        .map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect());
    let version = std::env::var("OPENTERN_BENCH_VERSION").unwrap_or_default();
    for (k, (name, prompt, check)) in PROMPTS.iter().enumerate() {
        if only.as_ref().is_some_and(|o| !o.contains(&k)) {
            continue;
        }
        let tag = format!("bench-{version}-{agent:?}-{name}-{}", std::process::id());
        let mut d = Driver::new(&tag);
        d.wait(|a| a.chart.bars.len() > 80);
        d.app.claude_load();
        d.app.claude.agent = Some(agent);
        d.app.claude.mode = Mode::Auto;
        d.app.claude.input = prompt.to_string();
        let start = Instant::now();
        d.app.claude_send();
        let mut first = None;
        let mut timed_out = false;
        loop {
            d.frame(vec![]);
            let Some(chat) = d.app.claude.chat().cloned() else {
                break;
            };
            if first.is_none() && chat.items.iter().any(|i| !matches!(i, Item::User(_))) {
                first = Some(start.elapsed().as_secs_f64());
            }
            if let Some(i) = chat.items.iter().position(super::is_waiting) {
                d.app.claude_answer(chat.id, i, true, false);
            }
            if !chat.busy && start.elapsed() > Duration::from_secs(2) {
                break;
            }
            if start.elapsed() > Duration::from_secs(420) {
                timed_out = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(16));
        }
        let secs = start.elapsed().as_secs_f64();
        // Let what's still settling (a script compiling, a lookup) land.
        for _ in 0..120 {
            d.frame(vec![]);
            std::thread::sleep(Duration::from_millis(16));
        }
        let passed = check(&d.app);
        let chat = d.app.claude.chat().cloned();
        let (mut tools, mut errors, mut ours, mut reply) = (Vec::new(), 0, 0, String::new());
        let mut why: Vec<String> = Vec::new();
        let (mut usage, mut cost, mut context, mut model) = (json!({}), 0.0, 0, String::new());
        if let Some(c) = &chat {
            for it in &c.items {
                match it {
                    Item::Tool {
                        tool, error, result, ..
                    } => {
                        tools.push(tool.clone());
                        errors += *error as usize;
                        if *error {
                            why.push(format!(
                                "{tool}: {}",
                                result.clone().unwrap_or_default().chars().take(300).collect::<String>()
                            ));
                        }
                        ours += tool.contains("opentern") as usize;
                    }
                    Item::Assistant(t) => reply = t.clone(),
                    _ => {}
                }
            }
            usage = serde_json::to_value(&c.usage).unwrap_or_default();
            cost = c.cost;
            context = c.context;
            model = c.model_name.clone();
        }
        let row = json!({
            "version": version, "agent": format!("{agent:?}"), "prompt": name, "passed": passed,
            "timed_out": timed_out, "secs": secs, "first_secs": first, "usage": usage, "cost": cost,
            "context": context, "model": model, "tool_calls": tools.len(), "opentern_calls": ours,
            "tool_errors": errors, "errors": why, "tools": tools, "reply": reply.chars().take(600).collect::<String>(),
        });
        eprintln!("BENCH {row}");
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&out)
            .unwrap();
        writeln!(f, "{row}").unwrap();
        // The agent's process goes with its chat.
        d.app.claude.clients.clear();
    }
}
