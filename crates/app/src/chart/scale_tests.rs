//! Issue #170: auto that's off stays off, with one fit to the screen, and
//! each indicator pane has an auto and a log of its own.

use super::{Chart, ChartState, Pane, PaneScale};
use crate::drive::Driver;
use crate::i18n::tr;
use egui::{Pos2, pos2, vec2};

fn scale(d: &Driver) -> PaneScale {
    d.app.chart.panes[0].scale.clone()
}

/// The main scale zoomed with the wheel: auto goes off.
fn by_hand(d: &mut Driver) {
    d.scroll(d.at(1.0, 0.5) + vec2(12.0, 0.0), 12.0);
    for _ in 0..40 {
        d.frame(vec![]);
    }
    assert!(!scale(d).auto);
}

fn settle(d: &mut Driver) {
    d.wait(|a| !a.chart.bars.is_empty() && !a.chart.panes.iter().any(|p| p.scale.fit));
}

/// Fitted as auto would: the same range, but for a tick since.
fn assert_fitted(d: &mut Driver, when: &str) {
    let s = scale(d);
    assert!(!s.auto && !s.fit, "{when}: off, and done: {s:?}");
    d.app.chart.panes[0].scale.auto = true;
    d.frame(vec![]);
    let auto = scale(d);
    let off = ((auto.lo - s.lo).abs() + (auto.hi - s.hi).abs()) / (auto.hi - auto.lo);
    assert!(off < 0.1, "{when}: {s:?}, auto {auto:?}");
    // Back as it was.
    d.app.chart.panes[0].scale = s;
}

#[test]
fn another_symbol_is_fitted_once_and_auto_stays() {
    let mut d = Driver::new("symbol-fit");
    let first = d.app.chart.symbol.clone();
    let all = opentern_core::starter_watchlist();
    let other = all.iter().find(|s| s.id != first.id).unwrap().clone();
    by_hand(&mut d);
    d.app.pick_symbol(other.clone());
    // Its bars aren't in yet: the fit waits for them.
    assert!(d.app.chart.bars.is_empty());
    assert!(!scale(&d).auto && scale(&d).fit);
    settle(&mut d);
    assert_fitted(&mut d, "another symbol");
    // Once: it stays put as the price moves and the chart scrolls.
    let s = scale(&d);
    d.app.chart.view.right -= 60.0;
    for _ in 0..5 {
        d.frame(vec![]);
    }
    assert_eq!(scale(&d), s);
    // On auto it stays on auto.
    d.app.chart.toggle_auto(0);
    d.app.pick_symbol(first);
    d.wait(|a| !a.chart.bars.is_empty());
    assert!(scale(&d).auto && !scale(&d).fit);
    assert_eq!(d.app.panics, 0);
}

#[test]
fn log_and_percent_leave_auto_alone() {
    let mut d = Driver::new("log-fit");
    type Flip = (&'static str, fn(&mut crate::app::App));
    let flips: [Flip; 4] = [
        ("log on", |a| a.toggle_log_scale()),
        ("log off", |a| a.toggle_log_scale()),
        ("percent on", |a| a.toggle_percent_scale()),
        ("percent off", |a| a.toggle_percent_scale()),
    ];
    for (name, flip) in flips {
        assert!(scale(&d).auto);
        flip(&mut d.app);
        d.frame(vec![]);
        assert!(scale(&d).auto && !scale(&d).fit, "{name}: on stays on");
    }
    for (name, flip) in flips {
        by_hand(&mut d);
        flip(&mut d.app);
        settle(&mut d);
        assert_fitted(&mut d, name);
    }
    // The L under the scale does the same.
    by_hand(&mut d);
    let below = d.app.chart_ui.main_rect.bottom();
    let l = d.text_rects("L").into_iter().find(|r| r.top() > below);
    d.click(l.expect("the L under the scale").center());
    assert!(d.app.chart.log);
    settle(&mut d);
    assert_fitted(&mut d, "the L");
    assert_eq!(d.app.panics, 0);
}

/// Where a pane's price scale is, a little into the pane.
fn on_scale(d: &Driver, pane: usize) -> Pos2 {
    let main = d.app.chart_ui.main_rect;
    let total: f32 = d.app.chart.panes.iter().map(|p| p.weight).sum();
    let each = |k: usize| main.height() * d.app.chart.panes[k].weight / d.app.chart.panes[0].weight;
    assert!(total > 0.0);
    let above: f32 = (1..pane).map(each).sum();
    pos2(main.right() + 20.0, main.bottom() + above + each(pane) / 2.0)
}

/// A right-click on an indicator's price scale: its own auto and log, the
/// price chart's and the other pane's left alone.
#[test]
fn an_indicator_pane_has_its_own_auto_and_log() {
    let mut d = Driver::new("pane-scale");
    for id in ["rsi", "macd"] {
        d.app.add_study(opentern_series::builtins::by_id(id).unwrap());
    }
    settle(&mut d);
    assert_eq!(d.app.chart.panes.len(), 3);
    let id = d.app.chart.panes[2].id;
    let at = on_scale(&d, 2);
    d.right_click(at);
    d.frame(vec![]);
    assert_eq!(d.app.scale_menu.map(|m| m.1), Some(id), "the MACD's menu");
    for gone in [
        "Percent scale",
        "Invert scale",
        "Scale price chart only",
        "Scale settings",
    ] {
        assert!(d.text_rect(tr(gone)).is_none(), "{gone} is the price chart's");
    }
    let log = d.text_rect(tr("Log scale")).expect("Log scale").center();
    d.click(log);
    d.frame(vec![]);
    let logs = |d: &Driver| -> Vec<bool> { d.app.chart.panes.iter().map(|p| p.log).collect() };
    assert_eq!((logs(&d), d.app.chart.log), (vec![false, false, true], false));
    assert!(d.app.chart.panes[2].scale.auto, "still on auto");
    // The MACD goes below zero: all of it still shows.
    let s = d.app.chart.panes[2].scale.clone();
    assert!(
        s.lo < 0.0 && s.hi > 0.0 && s.lo.is_finite() && s.hi.is_finite(),
        "{s:?}"
    );
    let auto = d.text_rect(tr("Auto (fits data to screen)")).expect("Auto").center();
    d.click(auto);
    d.frame(vec![]);
    let autos: Vec<bool> = d.app.chart.panes.iter().map(|p| p.scale.auto).collect();
    assert_eq!(autos, [true, true, false]);
    // Log off again: one fit, auto still off.
    d.click(log);
    settle(&mut d);
    assert!(!d.app.chart.panes[2].log && !d.app.chart.panes[2].scale.auto);
    d.click(log);
    d.app.scale_menu = None;
    settle(&mut d);
    // Zoomed and dragged about zero, it stays a range.
    d.scroll(at, 30.0);
    d.scroll(at, -60.0);
    let s = d.app.chart.panes[2].scale.clone();
    assert!(s.lo < s.hi && s.lo.is_finite() && s.hi.is_finite(), "{s:?}");
    // Kept with the layout, over a restart.
    let dir = d.dir.clone();
    d.app.on_exit_for_tests();
    std::mem::forget(d);
    let d = Driver::open(dir);
    assert_eq!((logs(&d), d.app.chart.log), (vec![false, false, true], false));
    assert!(!d.app.chart.panes[2].scale.auto && d.app.chart.panes[0].scale.auto);
    assert_eq!(d.app.panics, 0);
}

/// Layouts from before read as they were, and nothing new is written for
/// one that uses nothing new.
#[test]
fn an_old_layouts_panes_are_as_they_were() {
    let old = r#"{"id":3,"weight":1.5,"scale":{"auto":false,"lo":10.0,"hi":90.0}}"#;
    let p: Pane = serde_json::from_str(old).unwrap();
    assert!(!p.log && !p.scale.auto && !p.scale.fit && !p.scale.kept);
    assert_eq!((p.scale.lo, p.scale.hi), (10.0, 90.0));
    assert_eq!(serde_json::to_string(&p).unwrap(), old);
    let list = opentern_core::starter_watchlist();
    let c = Chart::new(1, list[0].clone(), opentern_core::Timeframe::parse("1h").unwrap());
    let mut state = serde_json::to_value(c.state()).unwrap();
    state["panes"] = serde_json::json!([
        {"id": 0, "weight": 3.0, "scale": {"auto": false, "lo": 1.0, "hi": 2.0}},
        serde_json::from_str::<serde_json::Value>(old).unwrap(),
    ]);
    let read: ChartState = serde_json::from_value(state).unwrap();
    let c = Chart::back(read);
    let s = &c.panes[0].scale;
    assert_eq!((s.auto, s.fit, s.lo, s.hi), (false, false, 1.0, 2.0));
    assert!(!c.log && c.panes.iter().all(|p| !p.log));
}
