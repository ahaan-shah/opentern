//! Issue #166: a right-click cancels what's being drawn, and a symbol the
//! user changed is a step of Ctrl+Z.

use super::draw::Tool;
use super::ui::Action;
use crate::app::App;
use crate::drive::Driver;
use crate::multi::Grid;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use opentern_core::Symbol;

fn sym(ticker: &str) -> Symbol {
    let all = opentern_core::starter_watchlist();
    all.into_iter().find(|s| s.ticker() == ticker).unwrap()
}

fn on(a: &App) -> &str {
    a.chart.symbol.ticker()
}

fn undo(d: &mut Driver) {
    d.key(Key::Z, Modifiers::COMMAND);
}

fn redo(d: &mut Driver) {
    d.key(Key::Y, Modifiers::COMMAND);
}

fn button(d: &mut Driver, at: Pos2, button: PointerButton, pressed: bool) {
    d.frame(vec![Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    }]);
}

fn no_menu(d: &Driver, when: &str) {
    let a = &d.app;
    assert!(a.chart_menu.is_none(), "{when}: the chart's menu");
    assert!(a.scale_menu.is_none(), "{when}: the scale's menu");
    assert!(a.study_menu.is_none() && a.alert_menu.is_none(), "{when}: another menu");
}

/// Start, right-click, start, right-click: cancelled each time, with no
/// menu at the press, the release or later. Then nothing is in hand, and a
/// right-click is the menu's again.
#[test]
fn a_right_click_cancels_the_drawing_every_time() {
    let mut d = Driver::new("right-cancel");
    for round in 0..4 {
        for (tool, clicks) in [
            (Tool::TrendLine, 1),
            (Tool::ParallelChannel, 2),
            (Tool::Path, 3),
            (Tool::Callout, 1),
        ] {
            d.pick(tool);
            for k in 0..clicks {
                d.click(d.at(0.2 + 0.1 * k as f32, 0.3 + 0.1 * k as f32));
            }
            let when = format!("{tool:?}, round {round}");
            assert!(d.app.chart_ui.draw.in_hand(), "{when}: started");
            // The pointer slips a little between the press and the release.
            let at = d.at(0.6, 0.5);
            d.move_to(at);
            button(&mut d, at, PointerButton::Secondary, true);
            assert!(!d.app.chart_ui.draw.in_hand(), "{when}: cancelled at the press");
            no_menu(&d, &when);
            d.move_to(at + vec2(1.0, 1.0));
            button(&mut d, at + vec2(1.0, 1.0), PointerButton::Secondary, false);
            no_menu(&d, &when);
            for _ in 0..3 {
                d.frame(vec![]);
                no_menu(&d, &when);
            }
            assert!(d.app.chart.drawings.is_empty(), "{when}");
            assert_eq!(d.app.layout.tool, Tool::Cross, "{when}: as Esc leaves it");
        }
    }
    // Over the price scale too.
    d.pick(Tool::TrendLine);
    d.click(d.at(0.3, 0.3));
    d.right_click(d.at(1.0, 0.5) + vec2(20.0, 0.0));
    no_menu(&d, "on the scale");
    assert!(!d.app.chart_ui.draw.in_hand());
    // Nothing in hand: the menu.
    d.right_click(d.at(0.5, 0.5));
    assert!(d.app.chart_menu.is_some(), "the cross has its menu");
    d.app.chart_menu = None;
    d.frame(vec![]);
    d.pick(Tool::TrendLine);
    d.right_click(d.at(0.5, 0.5));
    assert!(d.app.chart_menu.is_some(), "a tool picked, nothing started");
    assert_eq!(d.app.panics, 0);
}

/// A freehand line is dropped in the middle of its drag, the left button
/// still down; the rest of that drag doesn't pan the chart.
#[test]
fn a_right_click_drops_a_freehand_line() {
    let mut d = Driver::new("right-cancel-brush");
    for tool in [Tool::Brush, Tool::Highlighter] {
        d.pick(tool);
        let at = |d: &Driver, k: usize| d.at(0.3 + 0.03 * k as f32, 0.4);
        d.move_to(at(&d, 0));
        let p = at(&d, 0);
        button(&mut d, p, PointerButton::Primary, true);
        for k in 1..5 {
            d.move_to(at(&d, k));
        }
        assert!(d.app.chart_ui.draw.in_hand(), "{tool:?}");
        let p = at(&d, 4);
        button(&mut d, p, PointerButton::Secondary, true);
        button(&mut d, p, PointerButton::Secondary, false);
        let view = d.app.chart.view.right;
        for k in 5..9 {
            d.move_to(at(&d, k));
        }
        let p = at(&d, 8);
        button(&mut d, p, PointerButton::Primary, false);
        d.frame(vec![]);
        no_menu(&d, "after the brush");
        assert!(d.app.chart.drawings.is_empty(), "{tool:?} left nothing");
        assert_eq!(d.app.chart.view.right, view, "{tool:?}: no pan");
    }
    // The next click is an ordinary one again.
    d.pick(Tool::HorizontalLine);
    d.click(d.at(0.5, 0.5));
    assert_eq!(d.app.chart.drawings.len(), 1);
    assert_eq!(d.app.panics, 0);
}

/// Started on one chart, right-clicked on the one beside it.
#[test]
fn a_right_click_on_another_chart_cancels_too() {
    let mut d = Driver::new("right-cancel-grid");
    d.app.set_grid(Grid::TwoCols);
    d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
    let there = d.app.slots[1].as_ref().unwrap().ui.main_rect.center();
    d.pick(Tool::TrendLine);
    d.click(d.at(0.4, 0.4));
    assert!(d.app.chart_ui.draw.in_hand());
    d.right_click(there);
    d.frame(vec![]);
    no_menu(&d, "the other chart");
    assert_eq!(d.app.layout.tool, Tool::Cross);
    for i in 0..2 {
        assert!(!d.app.with_slot(i, |a| a.chart_ui.draw.in_hand()).unwrap());
    }
    d.right_click(there);
    assert!(d.app.chart_menu.is_some());
    assert_eq!(d.app.panics, 0);
}

/// Draw on A, change to B, draw on B: undone in that order, and redone.
/// A price alert moved on A keeps its place in it.
#[test]
fn undo_goes_back_over_a_symbol_change() {
    use opentern_engine::alerts::{Alert, Condition, Op};
    let mut d = Driver::new("undo-symbol");
    let (a, b) = (d.app.chart.symbol.clone(), sym("ETHUSDT"));
    assert_ne!(a.id, b.id);
    let line = |d: &mut Driver, y: f32| {
        d.pick(Tool::HorizontalLine);
        d.click(d.at(0.5, y));
        d.pick(Tool::Cross);
    };
    line(&mut d, 0.4);
    let mid = {
        let s = &d.app.chart.panes[0].scale;
        (s.lo + s.hi) / 2.0
    };
    d.app.save_alert(Alert {
        symbol: a.id.clone(),
        condition: Condition::Price {
            op: Op::Crossing,
            value: mid,
        },
        active: true,
        ..Alert::default()
    });
    let id = d.app.alerts.list.last().unwrap().0.id;
    d.app.chart_actions(vec![Action::MoveAlert((id, 0), mid * 1.01)]);
    let price = |d: &Driver| match &d.app.alerts.list.iter().find(|(x, _)| x.id == id).unwrap().0.condition {
        Condition::Price { value, .. } => *value,
        _ => unreachable!(),
    };
    assert_ne!(price(&d), mid);
    d.app.pick_symbol(b.clone());
    d.wait(|x| !x.chart.bars.is_empty());
    line(&mut d, 0.6);
    let state = |d: &Driver| (on(&d.app).to_string(), d.app.chart.drawings.len(), price(d) == mid);
    let at = |t: &str, n: usize, back: bool| (t.to_string(), n, back);
    assert_eq!(state(&d), at("ETHUSDT", 1, false));
    let steps = [
        at("ETHUSDT", 0, false),
        at(a.ticker(), 1, false),
        at(a.ticker(), 1, true),
        at(a.ticker(), 0, true),
    ];
    for s in &steps {
        undo(&mut d);
        assert_eq!(state(&d), *s, "undo");
        d.wait(|x| !x.chart.bars.is_empty());
    }
    assert!(!d.app.chart.can_undo());
    for s in steps.iter().rev().skip(1).chain([&at("ETHUSDT", 1, false)]) {
        redo(&mut d);
        assert_eq!(state(&d), *s, "redo");
    }
    assert!(!d.app.chart.can_redo());
    assert_eq!(d.app.panics, 0);
}

/// Several quick changes go back one at a time; picking the symbol that's
/// already there isn't one.
#[test]
fn quick_symbol_changes_undo_one_by_one() {
    let mut d = Driver::new("undo-symbols");
    let first = on(&d.app).to_string();
    for t in ["ETHUSDT", "AAPL", "AAPL", "SPY"] {
        d.app.open_symbol_by_hand(sym(t));
    }
    for t in ["AAPL", "ETHUSDT", first.as_str()] {
        undo(&mut d);
        assert_eq!(on(&d.app), t);
    }
    undo(&mut d);
    assert_eq!(on(&d.app), first, "nothing before that");
    redo(&mut d);
    assert_eq!(on(&d.app), "ETHUSDT");
    // A new change drops what was undone.
    d.app.open_symbol_by_hand(sym("SPY"));
    assert!(!d.app.chart.can_redo());
    assert_eq!(d.app.panics, 0);
}

/// Symbol sync: one undo takes back all one change moved, each chart to
/// its own symbol, and what was drawn on another chart since is still that
/// chart's step when the change is redone.
#[test]
fn one_undo_takes_back_a_synced_change() {
    let mut d = Driver::new("undo-synced");
    d.app.set_grid(Grid::TwoCols);
    let first = on(&d.app).to_string();
    d.app.with_slot(1, |a| a.open_symbol(sym("ETHUSDT")));
    d.app.multi.sync.symbol = true;
    d.app.pick_symbol(sym("AAPL"));
    d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()) && !a.chart.bars.is_empty());
    let both = |d: &mut Driver| {
        [0, 1].map(|i| {
            let on = d.app.with_slot(i, |a| (on(a).to_string(), a.chart.drawings.len()));
            on.unwrap()
        })
    };
    let at = |a: &str, n: usize, b: &str, m: usize| [(a.to_string(), n), (b.to_string(), m)];
    assert_eq!(both(&mut d), at("AAPL", 0, "AAPL", 0));
    d.app.with_slot(1, |a| {
        a.add_horizontal_line(200.0);
        a.save_drawings_now();
    });
    assert_eq!(both(&mut d), at("AAPL", 1, "AAPL", 1), "drawn on both");
    undo(&mut d);
    assert_eq!(both(&mut d), at(&first, 0, "ETHUSDT", 0), "each where it was");
    redo(&mut d);
    assert_eq!(both(&mut d), at("AAPL", 1, "AAPL", 1), "the line is still there");
    // On the chart it was drawn on, the line is the step before.
    d.app.activate(1);
    undo(&mut d);
    assert_eq!(both(&mut d)[1], ("AAPL".to_string(), 0));
    undo(&mut d);
    assert_eq!(both(&mut d), at(&first, 0, "ETHUSDT", 0));
    // One that has moved on by itself since stays where it is.
    d.app.pick_symbol(sym("AAPL"));
    d.app.multi.sync.symbol = false;
    d.app.pick_symbol(sym("SPY"));
    d.app.activate(0);
    undo(&mut d);
    assert_eq!(both(&mut d), at(&first, 0, "SPY", 0));
    assert_eq!(d.app.panics, 0);
}

/// Only the user's own changes are steps: not the agent's, a new
/// workspace's or a layout's.
#[test]
fn symbol_changes_nobody_made_are_no_steps() {
    let mut d = Driver::new("undo-not-mine");
    d.app.open_symbol_synced(sym("ETHUSDT"));
    assert!(!d.app.chart.can_undo(), "the agent");
    d.app.pick_symbol(sym("AAPL"));
    assert!(d.app.chart.can_undo());
    d.app.open_symbol_synced(sym("SPY"));
    assert!(!d.app.chart.can_undo(), "nor what was done before it did");
    d.app.pick_symbol(sym("AAPL"));
    d.app.open_in_new_workspace(sym("ETHUSDT"));
    assert_eq!(on(&d.app), "ETHUSDT");
    assert!(!d.app.chart.can_undo(), "a new workspace");
    d.app.switch_workspace(0);
    assert_eq!(on(&d.app), "AAPL");
    undo(&mut d);
    assert!(["AAPL", "SPY"].contains(&on(&d.app)), "never another workspace's");
    let state = d.app.layout_state();
    d.app.install_layout(state);
    assert!(!d.app.chart.can_undo(), "a layout put back");
    assert_eq!(d.app.panics, 0);
}

/// In a text field Ctrl+Z is the field's: a drawing's text, the agent's
/// box, the Editor.
#[test]
fn undo_in_a_text_field_leaves_the_symbol() {
    let mut d = Driver::new("undo-typing");
    d.app.pick_symbol(sym("ETHUSDT"));
    d.wait(|a| !a.chart.bars.is_empty());
    let typing = |d: &mut Driver, wher: &str| {
        for c in ["a", "b"] {
            d.frame(vec![Event::Text(c.into())]);
        }
        assert!(d.ctx.egui_wants_keyboard_input(), "{wher} has the keys");
        for _ in 0..4 {
            undo(d);
        }
        assert_eq!(on(&d.app), "ETHUSDT", "{wher}");
        assert!(d.app.chart.can_undo(), "{wher}: the chart's steps are untouched");
    };
    d.app.add_horizontal_line(1.0);
    d.app.chart_ui.draw.select(None);
    d.pick(Tool::Text);
    d.click(d.at(0.4, 0.4));
    d.frame(vec![]);
    if !d.ctx.egui_wants_keyboard_input() {
        let field = d
            .text_rects("Text")
            .into_iter()
            .min_by(|a, b| a.top().total_cmp(&b.top()));
        d.click(field.expect("the text's box").center());
    }
    typing(&mut d, "a drawing's text");
    assert_eq!(d.app.chart.drawings.len(), 2);
    d.pick(Tool::Cross);
    d.app.chart_ui.draw.select(None);
    d.app.layout.widget = Some(crate::shell::Widget::Claude);
    d.app.claude_load();
    d.app.claude.agent = Some(crate::claude::Agent::Claude);
    d.app.claude.added = vec![crate::claude::Agent::Claude];
    for _ in 0..20 {
        d.frame(vec![]);
    }
    // Only where Claude Code is installed (GitHub's machines don't have it).
    if d.app.claude.prompt_shown {
        println!("the agent's box is there");
        d.ctx.memory_mut(|m| m.request_focus(egui::Id::new("claude-input")));
        d.frame(vec![]);
        typing(&mut d, "the agent's box");
    }
    let dir = d.app.scripts_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plan.md"), "One line").unwrap();
    d.app.open_in_editor("plan.md");
    d.app.layout.tab = Some(crate::shell::Tab::Editor);
    d.app.layout.panel_h = 400.0;
    for _ in 0..60 {
        d.frame(vec![]);
    }
    let at = d.app.panel_rect.expect("the panel").center();
    d.click(at);
    d.frame(vec![]);
    typing(&mut d, "the Editor");
    assert_eq!(d.app.panics, 0);
}

/// A symbol clicked in the watchlist, which has the keys from then on:
/// Ctrl+Z goes back to the one before. A row deleted after that comes back
/// first.
#[test]
fn undo_right_after_a_click_in_the_watchlist() {
    let mut d = Driver::new("undo-watchlist");
    d.frame(vec![]);
    let first = on(&d.app).to_string();
    let list = d.app.watchlist();
    let other = list.iter().find(|s| s.ticker() != first).unwrap().clone();
    let row = d.text_rect(other.ticker()).expect("its row").center();
    d.click(row);
    assert_eq!(on(&d.app), other.ticker());
    undo(&mut d);
    assert_eq!(on(&d.app), first);
    redo(&mut d);
    assert_eq!(on(&d.app), other.ticker());
    d.click(row);
    d.key(Key::Delete, Modifiers::NONE);
    assert!(!d.app.watching(&other.id));
    undo(&mut d);
    assert_eq!(d.app.watchlist(), list, "the row first");
    assert_eq!(on(&d.app), other.ticker());
    undo(&mut d);
    assert_eq!(on(&d.app), first, "then the symbol");
    assert_eq!(d.app.watchlist(), list);
    assert_eq!(d.app.panics, 0);
}
