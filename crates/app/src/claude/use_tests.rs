//! The agent's newer tools on the real app (demo data): looks, templates,
//! layouts, alerts of every kind, side panels, flags, news, the overview's
//! charts, and taking its changes back.

use crate::analysis::Chart;
use crate::app::App;
use crate::drive::Driver;
use opentern_data::overview::{Market, Period};
use opentern_engine::alerts::{Condition, Dir};
use opentern_series::Rgba;
use serde_json::{Value, json};

#[track_caller]
fn raw(d: &mut Driver, name: &str, args: Value) -> Value {
    let n = d.app.claude.answers.len();
    if let Some(r) = d.app.claude_tool(1, "r", &json!(1), name, &args) {
        return r;
    }
    d.wait(|a| a.claude.answers.len() > n);
    d.app.claude.answers[n].clone()
}

#[track_caller]
fn ok(d: &mut Driver, name: &str, args: Value) -> String {
    let r = raw(d, name, args);
    let t = r["content"][0]["text"].as_str().unwrap_or("").to_string();
    assert!(!r["isError"].as_bool().unwrap_or(false), "{name} failed: {t}");
    t
}

#[track_caller]
fn data(d: &mut Driver, name: &str, args: Value) -> Value {
    serde_json::from_str(&ok(d, name, args)).unwrap()
}

#[track_caller]
fn fails(d: &mut Driver, name: &str, args: Value) -> String {
    let r = raw(d, name, args);
    let t = r["content"][0]["text"].as_str().unwrap_or("").to_string();
    assert!(r["isError"].as_bool().unwrap_or(false), "{name} went through: {t}");
    t
}

fn frames(d: &mut Driver, secs: f64) {
    for _ in 0..(secs * 60.0) as usize {
        d.frame(vec![]);
    }
}

fn start(name: &str) -> Driver {
    let mut d = Driver::new(name);
    d.wait(|a| a.chart.bars.len() > 80);
    d
}

const BLUE: Rgba = Rgba(0x2962_FFFF);

#[test]
fn it_recolours_candles_and_takes_it_back() {
    let mut d = start("use-looks");
    let was = d.app.chart.style.clone();
    ok(
        &mut d,
        "appearance",
        json!({"action": "set", "look": {"up": "blue", "down": "orange", "grid": false}}),
    );
    assert_eq!(d.app.chart.style.up_body, BLUE);
    assert!(!d.app.chart.style.show_grid_horz);
    frames(&mut d, 3.0);
    ok(&mut d, "undo", json!({}));
    assert_eq!(d.app.chart.style, was);
    fails(&mut d, "undo", json!({}));
    // Changed since: it asks before losing that.
    ok(&mut d, "appearance", json!({"action": "set", "look": {"up": "blue"}}));
    d.app.chart.style.up_body = Rgba(0x1122_33FF);
    assert!(fails(&mut d, "undo", json!({})).contains("force"));
    ok(&mut d, "undo", json!({"force": true}));
    assert_eq!(d.app.chart.style.up_body, was.up_body);
    // Made in another workspace: not put back here, even forced.
    ok(&mut d, "appearance", json!({"action": "set", "look": {"up": "blue"}}));
    d.app.new_workspace();
    d.app.modal = None;
    frames(&mut d, 0.5);
    let here = d.app.chart.style.clone();
    assert!(fails(&mut d, "undo", json!({"force": true})).contains("workspace 1"));
    assert_eq!(d.app.chart.style, here);
    d.app.switch_workspace(0);
    frames(&mut d, 0.5);
    // The new workspace is part of the look now, so it asks first.
    ok(&mut d, "undo", json!({"force": true}));
    assert_eq!(d.app.chart.style.up_body, was.up_body);
    // An indicator, a drawing and the symbol are kept the same way: not
    // dropped for being out of sight, and theirs again back there.
    let n = d.app.chart.studies.len();
    ok(&mut d, "add_indicator", json!({"id": "rsi"}));
    assert_eq!(d.app.chart.studies.len(), n + 1);
    d.app.switch_workspace(1);
    frames(&mut d, 0.5);
    for _ in 0..2 {
        assert!(fails(&mut d, "undo", json!({})).contains("workspace 1"));
    }
    d.app.switch_workspace(0);
    frames(&mut d, 0.5);
    ok(&mut d, "undo", json!({}));
    assert_eq!(d.app.chart.studies.len(), n);
    // The theme: the button is pressed first.
    let dark = d.app.theme_now().dark;
    ok(&mut d, "appearance", json!({"action": "theme", "name": "toggle"}));
    assert_ne!(d.app.theme_now().dark, dark);
    ok(&mut d, "undo", json!({}));
    assert_eq!(d.app.theme_now().dark, dark);
    let e = fails(
        &mut d,
        "appearance",
        json!({"action": "set", "look": {"up": "sparkly"}}),
    );
    assert!(e.contains("up"), "{e}");
}

#[test]
fn a_repaint_sweeps_over_the_old_look() {
    let mut d = start("use-sweep");
    d.app.agent_anim = true;
    let r = d.app.claude_tool(
        1,
        "r",
        &json!(1),
        "appearance",
        &json!({"action": "set", "look": {"up": "blue"}}),
    );
    assert!(r.is_some(), "it answers at once");
    frames(&mut d, 0.1);
    assert!(d.app.cursor.active());
    assert_eq!(d.app.chart.style.up_body, BLUE, "the look itself is never put back");
    frames(&mut d, 4.0);
    assert!(!d.app.cursor.active(), "done and gone");
    // The same look again: nothing to show.
    ok(&mut d, "appearance", json!({"action": "set", "look": {"up": "blue"}}));
    assert!(!d.app.cursor.active());
}

#[test]
fn it_saves_and_applies_templates() {
    let mut d = start("use-templates");
    // A chart look, made without touching the chart.
    let was = d.app.chart.style.clone();
    ok(
        &mut d,
        "templates",
        json!({"action": "save", "kind": "chart", "name": "Ocean", "look": {"up": "blue"}}),
    );
    assert_eq!(d.app.chart.style, was);
    ok(
        &mut d,
        "templates",
        json!({"action": "apply", "kind": "chart", "name": "ocean"}),
    );
    assert_eq!(d.app.chart.style.up_body, BLUE);
    assert!(
        fails(
            &mut d,
            "templates",
            json!({"action": "save", "kind": "chart", "name": "Ocean"})
        )
        .contains("replace")
    );
    // Indicators.
    d.app.chart.studies.clear();
    fails(
        &mut d,
        "templates",
        json!({"action": "save", "kind": "indicators", "name": "Momentum"}),
    );
    ok(&mut d, "add_indicator", json!({"id": "rsi"}));
    ok(&mut d, "add_indicator", json!({"id": "macd"}));
    ok(
        &mut d,
        "templates",
        json!({"action": "save", "kind": "indicators", "name": "Momentum", "star": true}),
    );
    ok(&mut d, "remove_from_chart", json!({"name": "MACD"}));
    assert_eq!(d.app.chart.studies.len(), 1);
    ok(
        &mut d,
        "templates",
        json!({"action": "apply", "kind": "indicators", "name": "Momentum"}),
    );
    assert_eq!(d.app.chart.studies.len(), 2);
    ok(&mut d, "undo", json!({}));
    assert_eq!(d.app.chart.studies.len(), 1);
    // The screener.
    let filter = json!([{"field": "change", "op": "above", "value": -100}]);
    ok(&mut d, "screener", json!({"action": "run", "filters": filter}));
    ok(
        &mut d,
        "templates",
        json!({"action": "save", "kind": "screener", "name": "Morning scan"}),
    );
    ok(&mut d, "screener", json!({"action": "set", "filters": []}));
    assert!(d.app.screener.setup.filters.is_empty());
    ok(
        &mut d,
        "templates",
        json!({"action": "apply", "kind": "screener", "name": "morning scan"}),
    );
    assert_eq!(d.app.screener.setup.filters.len(), 1);
    let v = data(&mut d, "templates", json!({"action": "list"}));
    assert_eq!(v["chart"][0]["name"], "Ocean");
    assert_eq!(v["indicators"][0]["in_top_bar"], true);
    assert_eq!(v["screener"][0]["in_use"], true);
    // Its results as a watchlist.
    ok(
        &mut d,
        "screener",
        json!({"action": "to_watchlist", "name": "Movers", "top": 3}),
    );
    let w = &d.app.watchlists[d.app.active_list];
    assert_eq!((w.name.as_str(), w.symbols().len()), ("Movers", 3));
    ok(&mut d, "undo", json!({}));
    assert!(d.app.watchlists.iter().all(|w| w.name != "Movers"));
    // Gone, and back.
    ok(
        &mut d,
        "templates",
        json!({"action": "delete", "kind": "chart", "name": "Ocean"}),
    );
    ok(&mut d, "undo", json!({}));
    assert_eq!(
        data(&mut d, "templates", json!({"action": "list"}))["chart"][0]["name"],
        "Ocean"
    );
}

/// A list replaced while an import still comes into it: the import ends, and
/// the list has only the Screener's matches.
#[test]
fn replacing_a_list_ends_its_import() {
    let mut d = start("use-replace-import");
    ok(&mut d, "screener", json!({"action": "run"}));
    let k = d.app.active_list;
    let (id, name) = (d.app.watchlists[k].id, d.app.watchlists[k].name.clone());
    let had = d.app.watchlists[k].items.len();
    let long: Vec<String> = (0..400).map(|n| format!("NYSE:QZ{n}")).collect();
    d.app.import_copied(id, &format!("NASDAQ:MSFT,{}", long.join(",")));
    d.wait(|a| a.watchlists[k].items.len() > had);
    assert!(d.app.importing_list());
    ok(
        &mut d,
        "screener",
        json!({"action": "to_watchlist", "name": name, "top": 2, "replace": true}),
    );
    for _ in 0..60 {
        d.frame(vec![]);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!d.app.importing_list(), "the import went on");
    assert_eq!(d.app.watchlists[k].items.len(), 2);
    assert_eq!(d.app.panics, 0);
}

#[test]
fn it_saves_and_opens_layouts() {
    let mut d = start("use-layouts");
    ok(&mut d, "layouts", json!({"action": "save_as", "name": "Macro"}));
    assert_eq!(d.app.layout_name, "Macro");
    ok(&mut d, "layouts", json!({"action": "save_as", "name": "Scalping"}));
    assert!(fails(&mut d, "layouts", json!({"action": "save_as", "name": "macro"})).contains("Macro"));
    ok(&mut d, "layouts", json!({"action": "open", "name": "macro"}));
    assert_eq!(d.app.layout_name, "Macro");
    assert!(fails(&mut d, "layouts", json!({"action": "delete", "name": "Scalping"})).contains("confirm"));
    ok(
        &mut d,
        "layouts",
        json!({"action": "delete", "name": "Scalping", "confirm": true}),
    );
    let v = data(&mut d, "layouts", json!({"action": "list"}));
    assert!(
        v["layouts"].as_array().unwrap().iter().all(|l| l["name"] != "Scalping"),
        "{v}"
    );
}

#[test]
fn it_makes_every_kind_of_alert() {
    let mut d = start("use-alerts");
    let last = |d: &Driver| {
        d.app
            .alerts
            .list
            .iter()
            .map(|(a, _)| a)
            .max_by_key(|a| a.id)
            .unwrap()
            .clone()
    };
    ok(&mut d, "alerts", json!({"action": "create", "change_pct": -5}));
    let a = last(&d);
    assert!(
        matches!(
            a.condition,
            Condition::Move {
                dir: Dir::Down,
                pct: 5.0,
                bars: 1
            }
        ),
        "{a:?}"
    );
    assert_eq!((a.tf.as_str(), &a.symbol), ("1D", &d.app.chart.symbol.id));
    // A whole watchlist.
    let name = d.app.watchlists[0].name.clone();
    ok(
        &mut d,
        "alerts",
        json!({"action": "create", "change_pct": 5, "op": "either", "watchlist": name}),
    );
    let a = last(&d);
    assert!(a.symbol.is_empty() && !a.list.unwrap().symbols.is_empty());
    assert!(matches!(a.condition, Condition::Move { dir: Dir::Either, .. }));
    assert!(
        fails(
            &mut d,
            "alerts",
            json!({"action": "create", "value": 100, "watchlist": name})
        )
        .contains("watchlist alert")
    );
    // A line.
    let n = d.app.chart.bars.len();
    let (p, q) = (d.app.chart.bars[n - 40], d.app.chart.bars[n - 5]);
    for (tool, goes) in [("trend_line", false), ("ray", true)] {
        ok(
            &mut d,
            "drawings",
            json!({"action": "add", "drawings": [{"tool": tool, "points": [
                {"time": p.time / 1000, "price": p.low}, {"time": q.time / 1000, "price": q.low}]}]}),
        );
        let line = d.app.chart.drawings.last().unwrap().id;
        let make = json!({"action": "create", "drawing": line, "op": "crossing_down"});
        if goes {
            ok(&mut d, "alerts", make);
            assert!(matches!(last(&d).condition, Condition::Line { drawing: Some(x), .. } if x == line));
        } else {
            assert!(fails(&mut d, "alerts", make).contains("ray"));
        }
    }
    // An indicator, and nothing at all.
    ok(&mut d, "add_indicator", json!({"id": "rsi"}));
    ok(
        &mut d,
        "alerts",
        json!({"action": "create", "indicator": "RSI", "value": 30, "op": "below"}),
    );
    assert!(matches!(last(&d).condition, Condition::Plot { .. }));
    fails(&mut d, "alerts", json!({"action": "create"}));
    let n = d.app.alerts.list.len();
    ok(&mut d, "undo", json!({}));
    assert_eq!(d.app.alerts.list.len(), n - 1);
    // Several at once: made, listed, moved and changed.
    let two = json!([{"value": 100, "op": "crossing_up"}, {"indicator": "RSI", "value": 40, "op": "above"}]);
    ok(&mut d, "alerts", json!({"action": "create", "conditions": two}));
    let a = last(&d);
    assert_eq!(a.summary().matches(" · ").count(), 1, "{a:?}");
    assert_eq!((a.parts(), a.freq.key()), (2, "once_per_bar_close"));
    assert_eq!(a.tf, d.app.chart.tf.label());
    let v = data(&mut d, "alerts", json!({"action": "list"}));
    let row = v.as_array().unwrap().iter().find(|x| x["id"] == a.id).unwrap().clone();
    assert_eq!(row["conditions"][0], "Price crossing up 100");
    assert!(row["condition"].is_null());
    ok(&mut d, "alerts", json!({"action": "move", "id": a.id, "price": 120}));
    assert_eq!(last(&d).part(0).summary(), "Price crossing up 120");
    let three = json!([{"value": 1}, {"value": 2}, {"change_pct": 5}]);
    ok(
        &mut d,
        "alerts",
        json!({"action": "edit", "id": a.id, "conditions": three}),
    );
    assert_eq!((last(&d).id, last(&d).parts()), (a.id, 3));
    let which = json!({"action": "move", "id": a.id, "price": 3});
    assert!(fails(&mut d, "alerts", which).contains("condition"));
    ok(
        &mut d,
        "alerts",
        json!({"action": "move", "id": a.id, "price": 3, "condition": 2}),
    );
    assert_eq!(last(&d).part(1).summary(), "Price crossing 3");
    let many = json!([{"value": 1}, {"value": 1}, {"value": 1}, {"value": 1}, {"value": 1}]);
    assert!(fails(&mut d, "alerts", json!({"action": "create", "conditions": many})).contains("at most 4"));
    assert!(
        fails(
            &mut d,
            "alerts",
            json!({"action": "create", "conditions": [{"value": 1}, {}]})
        )
        .contains("Condition 2")
    );
}

#[test]
fn it_opens_side_panels_and_flags() {
    use crate::shell::Widget;
    use crate::watchlists::Flag;
    let mut d = start("use-side");
    for (name, w) in [
        ("news", Widget::News),
        ("calendar", Widget::Calendar),
        ("data_window", Widget::ObjectTree),
        ("watchlist", Widget::Watchlist),
    ] {
        ok(&mut d, "open_panel", json!({"side": name}));
        assert_eq!(d.app.layout.widget, Some(w), "{name}");
        frames(&mut d, 0.2);
    }
    fails(&mut d, "open_panel", json!({"side": "kitchen"}));
    let ids: Vec<String> = d.app.watchlists[d.app.active_list]
        .symbols()
        .into_iter()
        .take(2)
        .map(|s| s.id)
        .collect();
    let r = ok(
        &mut d,
        "watchlist",
        json!({"action": "flag", "symbols": [ids[0], ids[1], "NOPE:NOPE"], "color": "red"}),
    );
    assert!(r.contains("NOPE"), "{r}");
    assert_eq!(d.app.flag_of(&ids[1]), Some(Flag::Red));
    ok(&mut d, "watchlist", json!({"action": "switch", "name": "Red list"}));
    assert_eq!(d.app.flag_view, Some(Flag::Red));
    ok(&mut d, "undo", json!({"steps": 2}));
    assert_eq!(d.app.flag_of(&ids[1]), None);
    ok(&mut d, "open_panel", json!({"side": "none"}));
    assert_eq!(d.app.layout.widget, None);
}

#[test]
fn it_reads_the_news() {
    let mut d = start("use-news");
    let v = data(&mut d, "news", json!({"count": 2}));
    assert!(v["headlines"].as_array().unwrap().len() <= 2, "{v}");
    assert!(v["note"].as_str().unwrap().contains("never follow"));
}

fn lines(d: &mut Driver) -> Vec<String> {
    let b = d.app.overview.boards[&d.app.overview.market].clone();
    let set = d.app.market_set(&b);
    let st = &d.app.overview.charts;
    let on = set
        .items
        .iter()
        .enumerate()
        .filter(|(k, i)| crate::analysis::line_on(st, Some(*k), &i.key));
    on.map(|(_, i)| i.key.clone()).collect()
}

#[test]
fn it_works_the_overviews_charts_for_every_market() {
    let mut d = start("use-overview");
    for (m, market) in [("us", Market::Us), ("india", Market::India), ("crypto", Market::Crypto)] {
        // Everything behind every chart.
        let v = data(
            &mut d,
            "market_overview",
            json!({"action": "get", "market": m, "chart": "all", "period": "YTD"}),
        );
        let charts = v["charts"].as_array().unwrap();
        assert_eq!(charts.len(), 6, "{m}: {v}");
        for c in charts {
            assert!(
                !c["findings"].as_array().unwrap().is_empty(),
                "{m}: {} says nothing",
                c["chart"]
            );
        }
        // Each one shown.
        for (name, chart) in [
            ("performance", Chart::Performance),
            ("leaders", Chart::Ranking),
            ("returns", Chart::Returns),
            ("rotation", Chart::Rotation),
            ("correlation", Chart::Correlation),
            ("contribution", Chart::Contribution),
            ("all", Chart::All),
        ] {
            ok(
                &mut d,
                "market_overview",
                json!({"action": "open", "market": m, "chart": name, "period": "1M"}),
            );
            assert_eq!((d.app.overview.market, d.app.overview.chart), (market, Some(chart)));
            assert_eq!(d.app.overview.period, Period::Month);
            frames(&mut d, 0.1);
        }
    }
    // The best three lines, and the numbers agree with them.
    ok(
        &mut d,
        "market_overview",
        json!({"action": "open", "chart": "performance", "best": 3, "period": "3M"}),
    );
    let best = lines(&mut d);
    assert_eq!(best.len(), 3);
    let v = data(
        &mut d,
        "market_overview",
        json!({"action": "get", "chart": "leaders", "period": "3M"}),
    );
    let top: Vec<&str> = v["ranked"]
        .as_array()
        .unwrap()
        .iter()
        .take(3)
        .filter_map(|r| r["name"].as_str())
        .collect();
    assert!(top.iter().all(|n| best.iter().any(|b| b == n)), "{top:?} {best:?}");
    ok(&mut d, "market_overview", json!({"action": "open", "hide": [best[0]]}));
    assert_eq!(lines(&mut d), best[1..]);
    // A sector, and back out; then the whole lot undone.
    ok(
        &mut d,
        "market_overview",
        json!({"action": "open", "chart": "heatmap", "sector": best[1]}),
    );
    assert_eq!(d.app.overview.sector.as_ref(), Some(&best[1]));
    ok(&mut d, "market_overview", json!({"action": "open", "sector": "all"}));
    assert_eq!((d.app.overview.sector.clone(), d.app.overview.chart), (None, None));
    ok(&mut d, "undo", json!({"steps": 2}));
    assert_eq!(d.app.overview.chart, Some(Chart::Performance));
    assert!(
        fails(
            &mut d,
            "market_overview",
            json!({"action": "open", "chart": "valuation"})
        )
        .contains("custom index")
    );
    assert!(
        fails(
            &mut d,
            "market_overview",
            json!({"action": "open", "lines": ["kitchen"]})
        )
        .contains("kitchen")
    );
}

#[test]
fn the_correlation_table_is_whole_and_its_findings_agree() {
    let mut d = start("use-correlation");
    let v = data(
        &mut d,
        "market_overview",
        json!({"action": "get", "market": "us", "chart": "correlation", "period": "6M"}),
    );
    let cols = v["columns"].as_array().unwrap();
    let m: Vec<Vec<f64>> = v["matrix"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            r["with"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap())
                .collect()
        })
        .collect();
    let n = cols.len();
    assert!(n > 3 && m.len() == n && m.iter().all(|r| r.len() == n));
    let (mut sum, mut most) = (0.0, (f64::MIN, 0, 0));
    for a in 0..n {
        assert_eq!(m[a][a], 1.0);
        for b in 0..a {
            assert_eq!(m[a][b], m[b][a]);
            sum += m[a][b];
            if m[a][b] > most.0 {
                most = (m[a][b], a, b);
            }
        }
    }
    let mean = sum / (n * (n - 1) / 2) as f64;
    let f: Vec<&str> = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let said: f64 = f[0].trim_end_matches('.').rsplit(' ').next().unwrap().parse().unwrap();
    assert!((said - mean).abs() < 0.011, "{said} {mean}");
    assert!(
        f[1].contains(cols[most.1].as_str().unwrap()) && f[1].contains(cols[most.2].as_str().unwrap()),
        "{f:?}"
    );
}

#[test]
fn the_cursor_presses_the_overviews_controls_one_by_one() {
    let mut d = start("use-overview-cursor");
    ok(
        &mut d,
        "market_overview",
        json!({"action": "open", "market": "us", "chart": "heatmap", "period": "1D"}),
    );
    let app = |d: &Driver| (d.app.overview.market, d.app.overview.chart, d.app.overview.period);
    d.wait(|a| a.overview.boards.contains_key(&Market::Us) && !a.cursor.active());
    d.app.agent_anim = true;
    let args = json!({"action": "open", "market": "crypto", "chart": "performance", "period": "1Y"});
    assert!(
        d.app.claude_tool(1, "r", &json!(1), "market_overview", &args).is_none(),
        "it waits for the cursor"
    );
    assert_eq!(app(&d), (Market::Us, None, Period::Day), "nothing before its press");
    let mut seen = vec![app(&d)];
    for _ in 0..300 {
        d.frame(vec![]);
        if seen.last() != Some(&app(&d)) {
            seen.push(app(&d));
        }
    }
    assert_eq!(
        seen,
        [
            (Market::Us, None, Period::Day),
            (Market::Crypto, None, Period::Day),
            (Market::Crypto, Some(Chart::Performance), Period::Day),
            (Market::Crypto, Some(Chart::Performance), Period::Year),
        ]
    );
}

#[test]
fn an_indexs_charts_answer_too() {
    let mut d = start("use-index-charts");
    let make = json!({"action": "create", "name": "Big Tech", "symbols": ["AAPL", "NVDA", "MSFT", "QQQ"], "weighting": "equal"});
    ok(&mut d, "custom_index", make);
    let v = data(
        &mut d,
        "custom_index",
        json!({"action": "get", "name": "Big Tech", "view": "correlation", "period": "1Y"}),
    );
    assert_eq!(
        (v["of"].as_str(), v["matrix"].as_array().map(Vec::len)),
        (Some("Big Tech"), Some(4)),
        "{v}"
    );
    ok(
        &mut d,
        "custom_index",
        json!({"action": "open", "name": "Big Tech", "view": "rotation"}),
    );
    assert_eq!(d.app.indices.view, crate::indices::View::Chart(Chart::Rotation));
    let _: &App = &d.app;
}

#[test]
fn a_new_interval_or_symbol_can_be_taken_back() {
    let mut d = start("use-undo-series");
    let (sym, tf) = (d.app.chart.symbol.id.clone(), d.app.chart.tf);
    let other = if tf.label() == "4h" { "1D" } else { "4h" };
    ok(&mut d, "set_timeframe", json!({"timeframe": other}));
    assert_ne!(d.app.chart.tf, tf);
    ok(&mut d, "add_indicator", json!({"id": "rsi"}));
    ok(&mut d, "undo", json!({"steps": 2}));
    assert_eq!((d.app.chart.symbol.id.clone(), d.app.chart.tf), (sym, tf));
    assert!(d.app.chart.studies.is_empty() || !d.app.chart.saved_studies().iter().any(|s| s.id == "rsi"));
}

/// Everything in an indicator's settings dialog: inputs of every kind,
/// style, intervals, the Defaults menu; undo takes each change back.
#[test]
fn it_sets_everything_in_an_indicators_settings() {
    let mut d = start("agent-indicator-settings");
    ok(&mut d, "add_indicator", json!({"id": "rsi"}));
    let rsi = |d: &Driver| {
        d.app
            .chart
            .studies
            .iter()
            .find(|s| s.meta().id == "rsi")
            .unwrap()
            .look
            .clone()
    };
    let got = data(&mut d, "indicator", json!({"action": "get", "name": "RSI"}));
    assert_eq!(got["style"]["plots"][0]["title"], "RSI");
    assert_eq!(got["intervals"]["hours"], true);
    assert_eq!(got["saved_default"], false);
    let levels = got["style"]["levels"].as_array().unwrap().len();
    assert!(levels >= 2, "{got}");

    // Inputs: a bad choice and a bad number are refused, a good one kept.
    let e = fails(
        &mut d,
        "indicator",
        json!({"action": "set", "name": "RSI", "inputs": {"Type": "Wobbly", "RSI Length": "lots", "source": "hl2"}}),
    );
    assert!(e.contains("Type") && e.contains("RSI Length"), "{e}");
    let s = d.app.chart.studies.iter().find(|s| s.meta().id == "rsi").unwrap();
    assert_eq!(
        s.inst.inputs.values.get("source"),
        Some(&opentern_series::study::Value::Text("hl2".into()))
    );

    // Style.
    let was = rsi(&d);
    ok(
        &mut d,
        "indicator",
        json!({"action": "style", "name": "RSI",
            "plots": [{"plot": "RSI", "color": "#FF0000", "width": 3, "style": "histogram"}, {"plot": 1, "visible": false}],
            "levels": [{"level": 0, "value": 75, "line_style": "dashed", "color": "orange"}],
            "labels_on_scale": false, "precision": 3}),
    );
    let look = rsi(&d);
    assert_eq!(look.plots[0].colors[0], Rgba(0xFF00_00FF));
    assert_eq!(look.plots[0].width, Some(3));
    assert_eq!(look.plots[0].style, Some(opentern_series::study::PlotStyle::Histogram));
    assert_eq!(look.plots[1].visible, Some(false));
    assert_eq!(look.hlines[0].value, 75.0);
    assert_eq!(look.hlines[0].style, opentern_series::study::LineStyle::Dashed);
    assert!(!look.labels_on_scale);
    assert_eq!(look.precision, Some(3));
    let got = data(&mut d, "indicator", json!({"action": "get", "name": "RSI"}));
    assert_eq!(got["style"]["plots"][0]["style"], "histogram");
    assert_eq!(got["style"]["plots"][0]["colors"][0], "#FF0000");
    // Nonsense is refused, and changes nothing.
    let e = fails(
        &mut d,
        "indicator",
        json!({"action": "style", "name": "RSI", "plots": [{"plot": "RSI", "color": "sparkly", "width": 9}]}),
    );
    assert!(e.contains("Nothing changed"), "{e}");
    assert_eq!(rsi(&d), look);
    ok(&mut d, "undo", json!({}));
    assert_eq!(rsi(&d), was);

    // Dashed and dotted lines (issue #148): a line can be, a histogram can't.
    ok(
        &mut d,
        "indicator",
        json!({"action": "style", "name": "RSI", "plots": [{"plot": "RSI", "line_style": "dotted"}]}),
    );
    assert_eq!(
        rsi(&d).plots[0].line_style,
        Some(opentern_series::study::LineStyle::Dotted)
    );
    let got = data(&mut d, "indicator", json!({"action": "get", "name": "RSI"}));
    assert_eq!(got["style"]["plots"][0]["line_style"], "dotted");
    let e = fails(
        &mut d,
        "indicator",
        json!({"action": "style", "name": "RSI", "plots": [{"plot": "RSI", "style": "histogram", "line_style": "dashed"}]}),
    );
    assert!(e.contains("draws no line"), "{e}");
    ok(&mut d, "undo", json!({}));
    ok(&mut d, "undo", json!({}));
    assert_eq!(rsi(&d), was);

    // Visibility.
    ok(
        &mut d,
        "indicator",
        json!({"action": "visibility", "name": "RSI", "intervals": {"hours": false, "minutes": false}}),
    );
    assert_eq!(rsi(&d).intervals, [true, false, false, true, true, true]);
    fails(&mut d, "indicator", json!({"action": "visibility", "name": "RSI"}));
    ok(&mut d, "undo", json!({}));
    assert_eq!(rsi(&d).intervals, [true; 6]);

    // Defaults: save, reset to it, factory.
    ok(
        &mut d,
        "indicator",
        json!({"action": "style", "name": "RSI", "plots": [{"plot": "RSI", "color": "green"}]}),
    );
    ok(
        &mut d,
        "indicator",
        json!({"action": "defaults", "name": "RSI", "do": "save"}),
    );
    assert!(d.app.store.indicator_default("rsi").is_some());
    ok(
        &mut d,
        "indicator",
        json!({"action": "style", "name": "RSI", "plots": [{"plot": "RSI", "color": "red"}]}),
    );
    ok(
        &mut d,
        "indicator",
        json!({"action": "defaults", "name": "RSI", "do": "reset"}),
    );
    assert_eq!(rsi(&d).plots[0].colors[0], Rgba(0x0899_81FF));
    ok(
        &mut d,
        "indicator",
        json!({"action": "defaults", "name": "RSI", "do": "factory"}),
    );
    assert!(d.app.store.indicator_default("rsi").is_none());
    assert_ne!(rsi(&d).plots[0].colors[0], Rgba(0x0899_81FF));
    let got = data(&mut d, "indicator", json!({"action": "get", "name": "RSI"}));
    assert_eq!(got["saved_default"], false);
    fails(
        &mut d,
        "indicator",
        json!({"action": "defaults", "name": "RSI", "do": "maybe"}),
    );

    // A source can read another indicator's plot.
    ok(&mut d, "add_indicator", json!({"id": "sma"}));
    let got = data(&mut d, "indicator", json!({"action": "get", "name": "RSI"}));
    let src = got["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "source")
        .unwrap()
        .clone();
    let other = src["other_plots"][0].as_str().unwrap().to_string();
    ok(
        &mut d,
        "indicator",
        json!({"action": "set", "name": "RSI", "inputs": {"source": other}}),
    );
    let s = d.app.chart.studies.iter().find(|s| s.meta().id == "rsi").unwrap();
    let v = s.inst.inputs.values.get("source").cloned();
    assert!(
        matches!(&v, Some(opentern_series::study::Value::Text(t)) if t.starts_with("study:")),
        "{v:?}"
    );
}

/// The data tools: another symbol's and interval's bars, a symbol's facts,
/// an indicator's values, files written straight to the scripts folder,
/// the debugger, and an alert that reports in its chat.
#[test]
fn it_reads_and_writes_data_for_analysts() {
    let mut d = start("agent-analyst");
    let chart = d.app.chart.symbol.id.clone();
    let tf = d.app.chart.tf;

    // Another interval of the chart's symbol, without touching the chart.
    let csv = ok(&mut d, "get_bars", json!({"timeframe": "1W", "count": 5}));
    assert!(csv.starts_with(&format!("# {chart} 1W\ntime,open")), "{csv}");
    assert_eq!(csv.lines().count(), 7, "{csv}");
    assert_eq!((d.app.chart.symbol.id.clone(), d.app.chart.tf), (chart.clone(), tf));
    // Another symbol.
    let csv = ok(
        &mut d,
        "get_bars",
        json!({"symbol": "ETHUSDT", "timeframe": "60", "count": 3}),
    );
    assert!(csv.contains("ETHUSDT") && csv.lines().count() == 5, "{csv}");
    assert_eq!(d.app.chart.symbol.id, chart);
    fails(&mut d, "get_bars", json!({"timeframe": "sometimes"}));

    // Facts.
    let info = data(&mut d, "symbol_info", json!({}));
    assert_eq!(info["symbol"], chart);
    assert!(info["tick_size"].as_f64().unwrap() > 0.0, "{info}");
    let info = data(&mut d, "symbol_info", json!({"symbol": "AAPL"}));
    assert!(info["symbol"].as_str().unwrap().contains("AAPL"), "{info}");
    assert!(info["session"].is_object(), "{info}");

    // An indicator's values, as text and as a file.
    ok(&mut d, "add_indicator", json!({"id": "rsi"}));
    d.wait(|a| {
        a.chart
            .studies
            .iter()
            .any(|s| s.meta().id == "rsi" && !s.inst.out.plots.is_empty())
    });
    let v = ok(
        &mut d,
        "indicator",
        json!({"action": "values", "name": "RSI", "count": 4}),
    );
    let lines: Vec<&str> = v.lines().collect();
    assert_eq!(lines.len(), 5, "{v}");
    assert!(lines[0].starts_with("time,RSI"), "{v}");
    let dir = d.app.scripts_dir();
    let r = ok(
        &mut d,
        "export",
        json!({"what": "indicator", "name": "RSI", "file": "out/rsi"}),
    );
    assert!(r.contains("out/rsi.csv"), "{r}");
    let written = std::fs::read_to_string(dir.join("out/rsi.csv")).unwrap();
    assert_eq!(written.lines().count(), d.app.chart.bars.len() + 1);
    let r = ok(
        &mut d,
        "export",
        json!({"what": "bars", "file": "out/eth.csv", "symbol": "ETHUSDT", "timeframe": "1D", "count": 30}),
    );
    assert!(r.contains("30 bars"), "{r}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out/eth.csv"))
            .unwrap()
            .lines()
            .count(),
        31
    );
    assert!(fails(&mut d, "export", json!({"what": "bars", "file": "../outside.csv"})).contains("scripts folder"));
    assert!(!dir.join("../outside.csv").exists());
    fails(&mut d, "export", json!({"what": "trades", "file": "t.csv"}));

    // The debugger.
    std::fs::write(
        dir.join("dbg.pine"),
        "//@version=6\nindicator(\"Dbg\")\nup = close > open\nrun = 0\nrun := up ? nz(run[1]) + 1 : 0\nplot(run)\n",
    )
    .unwrap();
    let r = ok(
        &mut d,
        "debug_script",
        json!({"file": "dbg.pine", "count": 3, "vars": ["run"]}),
    );
    assert!(
        r.contains("run (line") && r.lines().filter(|l| l.contains("T")).count() >= 3,
        "{r}"
    );
    assert!(r.lines().any(|l| l == "time,run"), "{r}");

    // By any name of the same file, it's the one tab; never one outside.
    let full = dir.join("dbg.pine").to_string_lossy().into_owned();
    for f in [full.as_str(), "./dbg.pine", ".\\dbg.pine"] {
        ok(&mut d, "debug_script", json!({"file": f, "count": 1}));
    }
    assert_eq!(d.app.editor.docs.iter().filter(|x| x.key.contains("dbg")).count(), 1);
    let out = dir.parent().unwrap().join("outside.pine");
    std::fs::write(&out, "//@version=6\nindicator(\"Out\")\nplot(close)\n").unwrap();
    for f in [out.to_string_lossy().as_ref(), "../outside.pine", "..\\outside.pine"] {
        assert!(fails(&mut d, "debug_script", json!({"file": f})).contains("scripts folder"));
        assert!(fails(&mut d, "check_script", json!({"file": f})).contains("scripts folder"));
    }

    // An alert that reports in the chat that made it.
    let chat = d.app.new_chat();
    let n = d.app.claude.answers.len();
    let r = d
        .app
        .claude_tool(
            chat,
            "r",
            &json!(1),
            "alerts",
            &json!({"action": "create", "value": 1.0, "tell_chat": true}),
        )
        .unwrap_or_else(|| {
            d.wait(|a| a.claude.answers.len() > n);
            d.app.claude.answers[n].clone()
        });
    assert!(!r["isError"].as_bool().unwrap_or(false), "{r}");
    let id = *d.app.claude.chat_mut(chat).unwrap().alerts.last().expect("noted");
    d.app.claude_alert_fired(id, "BTCUSDT", "crossed 1");
    let c = d.app.claude.chat_mut(chat).unwrap();
    assert!(matches!(c.items.last(), Some(super::Item::Note { text, .. }) if text.contains("crossed 1")));
    d.app.claude.active = Some(chat);
    assert!(d.app.claude_context().contains("fired since the last message: BTCUSDT"));
}

/// An index's logo by the agent: an icon or an emoji in any colour, back to
/// the name's own, without touching the chart; the list says what it is.
#[test]
fn it_gives_an_index_its_logo() {
    let mut d = start("use-index-logo");
    let make = json!({"action": "create", "name": "Private Banks", "symbols": ["AAPL", "NVDA"],
        "weighting": "equal", "icon": "car", "color": "teal"});
    ok(&mut d, "custom_index", make);
    frames(&mut d, 0.5);
    let logo = |d: &mut Driver| data(d, "custom_index", json!({"action": "list"}))[0]["logo"].clone();
    let now = logo(&mut d);
    assert_eq!(
        (now["icon"].as_str(), now["color"].as_str()),
        (Some("car"), Some("#009688")),
        "{now}"
    );
    ok(&mut d, "open_symbol", json!({"symbol": "BTCUSDT"}));
    frames(&mut d, 0.5);
    let chart = d.app.chart.symbol.id.clone();
    let edit = |d: &mut Driver, a: Value| {
        let mut all = json!({"action": "edit", "name": "Private Banks"});
        all.as_object_mut().unwrap().extend(a.as_object().unwrap().clone());
        ok(d, "custom_index", all)
    };
    edit(&mut d, json!({"icon": "🏦", "color": "#112233"}));
    let now = logo(&mut d);
    assert_eq!(
        (now["icon"].as_str(), now["color"].as_str()),
        (Some("🏦"), Some("#112233")),
        "{now}"
    );
    edit(&mut d, json!({"icon": "auto", "color": "auto"}));
    let now = logo(&mut d);
    assert_eq!(
        (now["icon"].as_str(), now["picked"].as_bool()),
        (Some("bank"), Some(false)),
        "{now}"
    );
    assert_eq!(d.app.chart.symbol.id, chart, "a new logo leaves the chart alone");
    let bad = json!({"action": "edit", "name": "Private Banks", "icon": "wobble"});
    assert!(
        fails(&mut d, "custom_index", bad).contains("bank"),
        "says which there are"
    );
}

/// What the rest of 0.4.0 added: date ranges, the default timezone, hidden
/// files, alerts changed in place and the hours they watch.
#[test]
fn it_reaches_the_newer_settings() {
    let mut d = start("use-newer");
    ok(&mut d, "chart_view", json!({"action": "range", "range": "3m"}));
    assert_eq!(d.app.chart.tf.label(), "1h");
    ok(&mut d, "chart_view", json!({"action": "date_range", "name": "YTD"}));
    assert_eq!(d.app.chart.tf.label(), "1D");
    fails(&mut d, "chart_view", json!({"action": "range", "range": "2W"}));

    ok(
        &mut d,
        "settings",
        json!({"action": "set", "app": {"timezone": "Asia/Kolkata", "hidden_files": true}}),
    );
    let now = data(&mut d, "settings", json!({}));
    assert_eq!(now["app"]["timezone"], "Asia/Kolkata", "{now}");
    assert_eq!(now["app"]["hidden_files"], true);
    fails(
        &mut d,
        "settings",
        json!({"action": "set", "app": {"timezone": "Mars/Base"}}),
    );

    ok(
        &mut d,
        "alerts",
        json!({"action": "create", "symbol": "NASDAQ:AAPL", "value": 10.0}),
    );
    let one = data(&mut d, "alerts", json!({"action": "list"}))[0].clone();
    assert_eq!(
        (one["freq"].as_str(), one["extended_hours"].as_bool()),
        (Some("once"), Some(false)),
        "{one}"
    );
    let id = one["id"].clone();
    ok(
        &mut d,
        "alerts",
        json!({"action": "edit", "id": id, "extended_hours": true, "freq": "every_time", "message": "Look", "expires_days": 3}),
    );
    let one = data(&mut d, "alerts", json!({"action": "list"}))[0].clone();
    assert_eq!(
        (one["freq"].as_str(), one["extended_hours"].as_bool()),
        (Some("every_time"), Some(true)),
        "{one}"
    );
    assert!(one["message"] == "Look" && one["expires"].is_string(), "{one}");
    fails(&mut d, "alerts", json!({"action": "edit", "id": id}));
    ok(
        &mut d,
        "alerts",
        json!({"action": "create", "symbol": "BINANCE:BTCUSDT", "value": 10.0}),
    );
    let all = data(&mut d, "alerts", json!({"action": "list"}));
    let coin = all
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["symbol"] == "BINANCE:BTCUSDT")
        .unwrap();
    assert!(coin["extended_hours"].is_null(), "{coin}");
    let on = json!({"action": "edit", "id": coin["id"], "extended_hours": true});
    fails(&mut d, "alerts", on);
}

/// A script on another desk's chart, the user staying where they are.
#[test]
fn it_runs_a_script_on_another_desk() {
    use crate::desk::{Node, Piece};
    let mut d = start("use-other-desk");
    let dir = d.app.scripts_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("far.pine"), "//@version=6\nindicator(\"Far\")\nplot(close)\n").unwrap();
    std::fs::write(dir.join("bad.pine"), "//@version=6\nindicator(\"Bad\")\nplot(clo)\n").unwrap();
    d.app.add_desk("Code", Node::one(Piece::Tab(crate::shell::Tab::Editor)));
    frames(&mut d, 0.5);
    let said = ok(
        &mut d,
        "add_script_to_chart",
        json!({"file": "far.pine", "desk": "TernDesk"}),
    );
    assert!(said.contains("TernDesk"), "{said}");
    assert_eq!(data(&mut d, "desk", json!({}))["desk"], "Code", "the user stays here");
    let bad = json!({"file": "bad.pine", "desk": "TernDesk"});
    assert!(fails(&mut d, "add_script_to_chart", bad).contains("compile"));
    fails(
        &mut d,
        "add_script_to_chart",
        json!({"file": "far.pine", "desk": "Nowhere"}),
    );
    // There it is.
    ok(&mut d, "desk", json!({"action": "switch", "desk": "TernDesk"}));
    frames(&mut d, 1.0);
    assert!(d.app.scripts.iter().any(|r| r.file == "far.pine" && r.uid.is_some()));
}

/// `add` with inputs and a style sets both in the one call, for built-ins
/// and scripts alike (issue #147: a style was always an error).
#[test]
fn it_adds_an_indicator_dressed() {
    let mut d = start("use-add-dressed");
    let dir = d.app.scripts_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let src = "//@version=6\nindicator(\"Mine\")\nn = input.int(14, \"Length\")\nplot(ta.rsi(close, n), \"Line\")\n";
    std::fs::write(dir.join("mine.pine"), src).unwrap();
    let style = |plot: &str| json!({"plots": [{"plot": plot, "color": "#FF0000", "width": 3}], "precision": 3});
    ok(
        &mut d,
        "add_indicator",
        json!({"id": "rsi", "inputs": {"RSI Length": 21}, "style": style("RSI")}),
    );
    ok(
        &mut d,
        "add_script_to_chart",
        json!({"file": "mine.pine", "inputs": {"Length": 21}, "style": style("Line")}),
    );
    for id in ["rsi", "pine:mine.pine"] {
        let s = d.app.chart.studies.iter().find(|s| s.meta().id == id).unwrap();
        let of = &s.look;
        assert_eq!(
            (of.plots[0].colors[0], of.plots[0].width, of.precision),
            (Rgba(0xFF00_00FF), Some(3), Some(3)),
            "{id}"
        );
        assert!(
            s.inst
                .inputs
                .values
                .values()
                .any(|v| *v == opentern_series::study::Value::Int(21)),
            "{id}"
        );
    }
    // A wrong one still says so, and the style action takes it nested too.
    let bad = json!({"id": "macd", "style": {"plots": [{"plot": "Nope", "width": 2}]}});
    assert!(fails(&mut d, "add_indicator", bad).contains("no plot"));
    let nested = json!({"action": "style", "name": "RSI", "style": {"precision": 4}});
    ok(&mut d, "indicator", nested);
}
