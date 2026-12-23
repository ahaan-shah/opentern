//! Desks used the way a person would: pieces dragged from the tray, Enter,
//! switching, and coming back after a restart.

use super::{Node, Piece};
use crate::app::App;
use crate::drive::Driver;
use crate::shell::{Tab, Widget};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};

const WATCH: Piece = Piece::Widget(Widget::Watchlist);
const AGENT: Piece = Piece::Widget(Widget::Claude);
const EDITOR: Piece = Piece::Tab(Tab::Editor);

fn settle(d: &mut Driver, frames: usize) {
    for _ in 0..frames {
        d.frame(vec![]);
    }
}

/// The tray's chip for `p`: the lowest text of its name.
fn chip(d: &mut Driver, p: Piece) -> Pos2 {
    let mut all = d.text_rects(p.title());
    all.sort_by(|a, b| a.top().total_cmp(&b.top()));
    all.last().unwrap_or_else(|| panic!("no chip for {p:?}")).center()
}

/// The room the desk is made in.
fn wall(d: &Driver) -> Rect {
    Rect::from_min_max(pos2(20.0, 60.0), pos2(d.screen.x - 20.0, d.screen.y - 150.0))
}

fn pull(d: &mut Driver, p: Piece, x: f32, y: f32) {
    let from = chip(d, p);
    let r = wall(d);
    let to = r.min + vec2(r.width() * x, r.height() * y);
    d.drag(from, to);
    settle(d, 40);
}

fn built(d: &Driver) -> Vec<Piece> {
    d.app
        .desks
        .build
        .as_ref()
        .and_then(|b| b.tree())
        .map(|n| n.pieces())
        .unwrap_or_default()
}

fn blank(name: &str) -> Driver {
    let mut d = Driver::new(name);
    d.app.onboarding = None;
    d.app.modal = None;
    d.app.open_builder(None, None);
    settle(&mut d, 40);
    d
}

#[test]
fn a_desk_is_made_by_dragging_and_kept_with_enter() {
    let mut d = blank("desk-made");
    assert!(built(&d).is_empty(), "it starts blank");
    // Nothing on it yet: Enter does nothing.
    d.key(Key::Enter, Modifiers::NONE);
    settle(&mut d, 40);
    assert!(d.app.desks.building);

    pull(&mut d, Piece::Charts, 0.5, 0.5);
    pull(&mut d, WATCH, 0.95, 0.5);
    pull(&mut d, EDITOR, 0.4, 0.92);
    pull(&mut d, Piece::DrawBar, 0.03, 0.4);
    // (The charts brought their toolbar.)
    assert_eq!(built(&d).len(), 5, "{:?}", built(&d));

    let bars = d.app.chart.bars.len();
    d.key(Key::Enter, Modifiers::NONE);
    settle(&mut d, 60);
    assert!(!d.app.desks.building);
    assert_eq!((d.app.desks.list.len(), d.app.desks.current), (2, 1));
    assert!(d.app.widget_shows(Widget::Watchlist) && d.app.tab_shows(Tab::Editor));
    assert!(!d.app.tab_shows(Tab::Screener));
    assert!(d.app.chart.bars.len() >= bars, "the chart didn't reload");
    let texts = d.texts();
    assert!(texts.iter().any(|t| t == "Desk 2"), "its name is in the title row");

    // After a restart it's still there, and still the one shown.
    d.app.save_desks();
    d.app.save_rows(true);
    let d = Driver::open(d.dir.clone());
    assert_eq!(d.app.desks.current, 1);
    assert!(
        d.app
            .desk_tree()
            .is_some_and(|n| n.has(Piece::DrawBar) && n.in_front(EDITOR))
    );
}

#[test]
fn a_piece_can_be_moved_taken_off_and_brought_back() {
    let mut d = blank("desk-moved");
    pull(&mut d, AGENT, 0.5, 0.5);
    pull(&mut d, Piece::Charts, 0.95, 0.5);
    // By its handle on the desk, off the desk: gone.
    let r = d.text_rects(AGENT.title());
    let on = r.iter().min_by(|a, b| a.top().total_cmp(&b.top())).unwrap().center();
    let tray = pos2(d.screen.x / 2.0, d.screen.y - 6.0);
    d.drag(on, tray);
    settle(&mut d, 30);
    assert_eq!(built(&d), [Piece::ChartBar, Piece::Charts]);
    d.key(Key::Z, Modifiers::COMMAND);
    settle(&mut d, 5);
    assert_eq!(built(&d).len(), 3, "undone");
    // A click in the tray puts a piece in its usual place, and again off.
    let c = chip(&mut d, EDITOR);
    d.click(c);
    settle(&mut d, 30);
    assert!(built(&d).contains(&EDITOR));
    d.click(c);
    settle(&mut d, 30);
    assert!(!built(&d).contains(&EDITOR));
    // Esc with a piece in the hand only lets go of it.
    let c = chip(&mut d, WATCH);
    d.move_to(c);
    let press = |pressed, pos| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    d.frame(vec![press(true, c)]);
    for k in 1..12 {
        d.frame(vec![Event::PointerMoved(c - vec2(0.0, 25.0 * k as f32))]);
    }
    d.key(Key::Escape, Modifiers::NONE);
    d.frame(vec![press(false, c)]);
    settle(&mut d, 5);
    assert!(d.app.desks.building && !built(&d).contains(&WATCH));
    d.key(Key::Escape, Modifiers::NONE);
    settle(&mut d, 5);
    assert!(!d.app.desks.building);
    assert_eq!(d.app.desks.list.len(), 1, "nothing was made");
}

#[test]
fn each_desk_has_its_own_workspaces_and_layouts() {
    let mut d = blank("desk-rows");
    d.app.desks.build = None;
    d.app.desks.building = false;
    let main = (d.app.layout_id, d.app.chart.symbol.id.clone());
    let all = d.app.layouts_here().len();

    let mut tree = super::Node::one(Piece::Charts);
    tree.put(AGENT, &super::tree::usual_place(Some(&tree.clone()), AGENT));
    d.app.add_desk("Research", tree);
    settle(&mut d, 5);
    assert!(d.app.untitled(), "it starts with the charts there were, not saved");
    assert_eq!(d.app.chart.symbol.id, main.1);
    assert!(d.app.layouts_here().is_empty());

    let aapl = opentern_core::starter_watchlist()
        .into_iter()
        .find(|s| s.ticker() == "AAPL")
        .unwrap();
    d.app.open_symbol(aapl);
    d.app.save_as_layout(Some("Apple"));
    d.app
        .open_in_new_workspace(opentern_core::starter_watchlist().remove(1));
    settle(&mut d, 5);
    assert_eq!((d.app.ws.list.len(), d.app.layouts_here().len()), (2, 1));

    d.app.switch_desk(0);
    settle(&mut d, 5);
    assert_eq!((d.app.layout_id, d.app.chart.symbol.id.clone()), main);
    assert_eq!((d.app.ws.list.len(), d.app.layouts_here().len()), (1, all));

    // And after a restart, from the main desk.
    let mut d = Driver::open(d.dir.clone());
    assert_eq!(d.app.desks.current, 0);
    d.app.switch_desk(1);
    settle(&mut d, 5);
    assert_eq!((d.app.ws.list.len(), d.app.layouts_here().len()), (2, 1));
    d.app.switch_workspace(0);
    assert_eq!(
        (d.app.chart.symbol.ticker(), d.app.layout_name.as_str()),
        ("AAPL", "Apple")
    );

    // Deleted, its saved layout is the main desk's.
    d.app.delete_desk(1);
    settle(&mut d, 5);
    assert_eq!((d.app.desks.list.len(), d.app.desks.current), (1, 0));
    assert!(d.app.layouts_here().iter().any(|l| l.name == "Apple"));
    assert_eq!(d.app.chart.symbol.id, main.1);
}

#[test]
fn what_is_not_on_the_desk_opens_over_it() {
    let mut d = blank("desk-drawer");
    d.app.desks.build = None;
    d.app.desks.building = false;
    d.app.add_desk("Charts", super::Node::one(Piece::Charts));
    settle(&mut d, 30);
    assert!(!d.app.widget_shows(Widget::Watchlist), "only what was put on it");
    d.app.layout.tab = Some(Tab::Screener);
    settle(&mut d, 30);
    let add = d.text_rects(&format!("{}  Add to desk", crate::icons::ph::PLUS));
    assert_eq!(add.len(), 1, "the drawer is open");
    d.key(Key::Escape, Modifiers::NONE);
    settle(&mut d, 30);
    assert_eq!(d.app.layout.tab, None, "Esc puts it away");
    d.app.layout.tab = Some(Tab::Screener);
    settle(&mut d, 30);
    d.click(add[0].center());
    settle(&mut d, 30);
    assert!(
        d.app.desk_tree().unwrap().in_front(Piece::Tab(Tab::Screener)),
        "kept on the desk"
    );
}

/// Each piece on a desk of its own, at a small size too: nothing panics
/// and nothing is drawn outside the window.
#[test]
fn every_piece_draws_on_a_desk() {
    let mut d = blank("desk-every");
    d.app.desks.build = None;
    d.app.desks.building = false;
    for p in Piece::ALL {
        let mut tree = super::Node::one(Piece::Charts);
        if p != Piece::Charts {
            tree.put(p, &super::tree::usual_place(Some(&tree.clone()), p));
        }
        d.screen = vec2(1400.0, 900.0);
        d.app.add_desk("One", tree);
        settle(&mut d, 6);
        d.screen = vec2(700.0, 420.0);
        settle(&mut d, 4);
        let k = d.app.desks.current;
        d.app.delete_desk(k);
        settle(&mut d, 2);
    }
    assert_eq!(d.app.panics, 0);
}

fn plain(name: &str, all: &[Piece]) -> Driver {
    let mut d = blank(name);
    d.app.desks.build = None;
    d.app.desks.building = false;
    let mut n = None;
    for p in all {
        n = super::Node::with_usual(n, *p);
    }
    d.app.add_desk("Mine", n.unwrap());
    settle(&mut d, 30);
    d
}

fn tab_at(d: &Driver, p: Piece) -> Pos2 {
    let found = d.app.desks.tabs.iter().find(|(x, _)| *x == p);
    found.unwrap_or_else(|| panic!("no tab for {p:?}")).1.center()
}

/// On a desk in use: a tab dragged elsewhere moves its panel there, Esc
/// puts it back, a double-click gives it the whole desk.
#[test]
fn panels_move_by_their_tabs_on_the_desk_itself() {
    let news = Piece::Widget(Widget::News);
    let mut d = plain("desk-live", &[Piece::Charts, WATCH, news]);
    assert_eq!(d.app.desk_tree().unwrap().stack_of(news), [WATCH, news]);
    let from = tab_at(&d, news);
    let floor = pos2(300.0, d.screen.y - 60.0);
    d.drag(from, floor);
    settle(&mut d, 60);
    assert!(!d.app.desks.building, "kept by letting go");
    let n = d.app.desk_tree().unwrap();
    assert_eq!((n.stack_of(news), n.stack_of(WATCH)), (vec![news], vec![WATCH]));
    assert_eq!(d.app.desks.list.len(), 2, "the same desk");

    // Off the desk (the title row): nothing changes.
    let mut d = plain("desk-live-off", &[Piece::Charts, WATCH, news]);
    let was = d.app.desk_tree().cloned();
    let from = tab_at(&d, news);
    d.drag(from, pos2(600.0, 8.0));
    settle(&mut d, 60);
    assert!(!d.app.desks.building && d.app.desk_tree().cloned() == was);

    let at = tab_at(&d, WATCH);
    d.click(at);
    settle(&mut d, 3);
    assert!(d.app.widget_shows(Widget::Watchlist), "a click shows it");
    settle(&mut d, 60);
    d.click(at);
    d.click(at);
    settle(&mut d, 3);
    assert_eq!(d.app.desks.max, Some(WATCH), "a double-click: the whole desk");
    d.key(Key::Escape, Modifiers::NONE);
    settle(&mut d, 3);
    assert_eq!(d.app.desks.max, None);
    assert_eq!(d.app.panics, 0);
}

/// The main desk is TernDesk until it's named, and always there.
#[test]
fn the_main_desk_takes_a_name_and_stays() {
    let mut d = Driver::new("desk-main-name");
    assert_eq!(d.app.desks.list[0].title(), "TernDesk");
    d.app.rename_desk(0, "Home");
    d.app.delete_desk(0);
    assert_eq!(d.app.desks.list.len(), 1);
    let d = Driver::open(d.dir.clone());
    assert_eq!(d.app.desks.list[0].title(), "Home");
}

/// The drawing tools fold to a strip, and stay so after a restart.
#[test]
fn the_drawing_tools_can_be_hidden_on_a_desk() {
    let mut d = plain("desk-tools", &[Piece::Charts, Piece::DrawBar]);
    let hide = pos2(24.0, d.screen.y - super::FOLD_ROOM / 2.0);
    d.click(hide);
    settle(&mut d, 30);
    assert!(d.app.desks.list[1].tools_away);
    let mut d = Driver::open(d.dir.clone());
    settle(&mut d, 30);
    assert!(d.app.desks.list[1].tools_away);
    d.click(pos2(7.0, 300.0));
    settle(&mut d, 30);
    assert!(!d.app.desks.list[1].tools_away, "the strip brings them back");
}

/// A desk in a window of its own is live beside the main one, each with its
/// own charts and files; it's kept with its window, comes back with it, and
/// goes back among the others when that closes.
#[test]
fn a_desk_has_a_window_of_its_own() {
    let mut d = Driver::new("desk-window");
    let eth = opentern_core::starter_watchlist()
        .into_iter()
        .find(|s| s.ticker() == "ETHUSDT")
        .unwrap();
    let btc = d.app.chart.symbol.id.clone();
    // Only one desk: the main window keeps it.
    d.app.open_desk_window(0);
    assert!(d.app.desks.windows.is_empty());

    let tree = Node::one(Piece::Charts);
    d.app.add_desk("Other", tree);
    d.app.open_symbol(eth.clone());
    d.wait(|a| !a.chart.bars.is_empty());
    let live = d.app.chart.id;
    // The one on screen goes over as it is, and TernDesk is here again.
    d.app.open_desk_window(1);
    assert_eq!((d.app.desks.windows.len(), d.app.desks.current), (1, 0));
    assert_eq!(d.app.chart.symbol.id, btc);
    d.wait(|a| !a.chart.bars.is_empty());
    let mut seen = Vec::new();
    d.app.each_desk(|a| {
        let bars = !a.chart.bars.is_empty();
        seen.push((a.desks.current, a.chart.symbol.id.clone(), a.chart.id == live, bars));
    });
    assert_eq!(seen, [(0, btc.clone(), false, true), (1, eth.id.clone(), true, true)]);
    // It isn't shown twice.
    d.app.switch_desk(1);
    assert_eq!(d.app.desks.current, 0);

    // Files and workspaces are the window's own.
    let root = d.app.scripts_dir();
    std::fs::create_dir_all(&root).unwrap();
    for f in ["here.pine", "there.pine"] {
        std::fs::write(root.join(f), "//@version=6\n").unwrap();
    }
    d.app.open_in_editor("here.pine");
    d.app.with_window(0, |a| {
        a.open_in_editor("there.pine");
        a.new_workspace();
        a.switch_workspace(0);
    });
    for _ in 0..5 {
        d.frame(vec![]);
    }
    assert_eq!(d.app.work_now().files, ["here.pine"]);
    assert_eq!(d.app.ws.list.len(), 1);

    // Closed with the app and back with it.
    d.app.on_exit_for_tests();
    let dir = d.dir.clone();
    std::mem::forget(d);
    let mut d = Driver::open(dir);
    assert_eq!((d.app.desks.windows.len(), d.app.desks.current), (1, 0));
    assert_eq!(d.app.chart.symbol.id, btc);
    let there = d.app.with_window(0, |a| {
        (
            a.desks.current,
            a.chart.symbol.id.clone(),
            a.ws.list.len(),
            a.work_now().files,
        )
    });
    assert_eq!(there, (1, eth.id.clone(), 2, vec!["there.pine".to_string()]));

    // The window closed: its desk is as it was, for this one to show.
    d.app.close_window(0);
    assert!(d.app.desks.windows.is_empty());
    d.app.switch_desk(1);
    assert_eq!((d.app.desks.current, &d.app.chart.symbol.id), (1, &eth.id));
    assert_eq!(d.app.ws.list.len(), 2);
    assert_eq!(d.app.panics, 0);
}

/// Deleting desks that are in windows, from either side, leaves every
/// window with the desk it had.
#[test]
fn desks_in_windows_can_be_deleted() {
    let mut d = Driver::new("desk-window-delete");
    for name in ["One", "Two", "Three"] {
        d.app.add_desk(name, Node::one(Piece::Charts));
    }
    // TernDesk and Three in windows, One here.
    d.app.switch_desk(1);
    d.app.open_desk_window(0);
    d.app.open_desk_window(3);
    d.frame(vec![]);
    let names = |d: &mut Driver| {
        let mut all = Vec::new();
        d.app.each_desk(|a| all.push(a.desks.now().title()));
        all
    };
    assert_eq!(names(&mut d), ["One", "TernDesk", "Three"]);
    d.app.delete_desk(2);
    assert_eq!(names(&mut d), ["One", "TernDesk", "Three"]);
    // Its own, asked from the window.
    d.app.with_window(1, |a| a.delete_desk(a.desks.current));
    d.frame(vec![]);
    assert_eq!(names(&mut d), ["One", "TernDesk"]);
    // None left for the main window but the one in the other.
    d.app.delete_desk(1);
    d.frame(vec![]);
    assert_eq!(names(&mut d), ["TernDesk"]);
    assert_eq!(d.app.desks.list.len(), 1);
    assert_eq!(d.app.panics, 0);
}

/// Unsaved files in every window are asked about together on the way out,
/// and are back where they were when it's called off.
#[test]
fn leaving_asks_about_every_windows_files() {
    let mut d = Driver::new("desk-window-unsaved");
    let root = d.app.scripts_dir();
    std::fs::create_dir_all(&root).unwrap();
    for f in ["here.pine", "there.pine"] {
        std::fs::write(root.join(f), "//@version=6\n").unwrap();
    }
    d.app.add_desk("Other", Node::one(Piece::Tab(Tab::Editor)));
    d.app.open_desk_window(1);
    let type_in = |a: &mut App, f: &str| {
        a.open_in_editor(f);
        let k = a.editor.active;
        a.editor.docs[k].text.push('x');
    };
    type_in(&mut d.app, "here.pine");
    d.app.with_window(0, |a| type_in(a, "there.pine"));
    d.app.gather_for_leaving();
    let all = |d: &Driver| -> Vec<String> { d.app.work_now().files };
    assert_eq!(all(&d), ["here.pine", "there.pine"]);
    d.app.back_from_asking();
    assert_eq!(all(&d), ["here.pine"]);
    let there = d.app.with_window(0, |a| (a.work_now().files, a.editor.docs[0].dirty()));
    assert_eq!(there, (vec!["there.pine".to_string()], true));
}
