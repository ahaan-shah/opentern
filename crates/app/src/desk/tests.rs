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

/// After a restart.
fn again(d: &mut Driver) -> Driver {
    d.app.save_all_desks();
    let mut d = Driver::open(d.dir.clone());
    d.app.onboarding = None;
    d.app.modal = None;
    d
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
    // (The charts brought their toolbar and date ranges.)
    assert_eq!(built(&d).len(), 6, "{:?}", built(&d));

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
    assert_eq!(built(&d), [Piece::ChartBar, Piece::Charts, Piece::RangeBar]);
    d.key(Key::Z, Modifiers::COMMAND);
    settle(&mut d, 5);
    assert_eq!(built(&d).len(), 4, "undone");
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

/// Where the panel or bar with `p` is on the desk.
fn tile(d: &Driver, p: Piece) -> Rect {
    let fit = d.app.desk_fit(&d.ctx);
    let (tiles, _) = d.app.arrangement().lay_fit(d.app.desks.area, &fit);
    let all = |t: &super::tree::Tile| match &t.what {
        super::tree::Shown::Bar(x, _) | super::tree::Shown::Inside(x) => *x == p,
        w => w.stack().contains(&p),
    };
    tiles.iter().find(|t| all(t)).unwrap_or_else(|| panic!("no {p:?}")).rect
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

/// The drawing tools go to any side: by the handle at their end, or by the
/// tools themselves, which a click still picks.
#[test]
fn the_drawing_tools_move_by_hand() {
    let mut d = plain("desk-tools-move", &[Piece::Charts, WATCH]);
    d.app.open_missing(Piece::DrawBar);
    settle(&mut d, 40);
    let side = |d: &Driver| {
        let (bar, charts) = (tile(d, Piece::DrawBar), tile(d, Piece::Charts));
        (bar.height() > bar.width(), bar.center() - charts.center())
    };
    let (upright, at) = side(&d);
    assert!(upright && at.x < 0.0, "at the left first");
    let charts = tile(&d, Piece::Charts);
    let bar = tile(&d, Piece::DrawBar);

    // Its handle shows by the handle, not over the tools.
    let grip = pos2(bar.center().x, bar.top() + 3.0);
    for (at, shown) in [(grip, true), (pos2(grip.x, grip.y + 60.0), false), (grip, true)] {
        d.move_to(at);
        settle(&mut d, 30);
        let pill = |r: &Rect| r.height() == 3.0 && r.center().distance(grip) < 1.0;
        assert_eq!(d.fills().iter().any(pill), shown, "{at:?}");
    }

    // By the handle, to the charts' other side.
    d.drag(grip, pos2(charts.right() - 30.0, charts.center().y));
    settle(&mut d, 60);
    assert!(!d.app.desks.building, "kept by letting go");
    let (upright, at) = side(&d);
    assert!(upright && at.x > 0.0, "{at:?}");
    assert!(tile(&d, Piece::DrawBar).right() <= tile(&d, WATCH).left() + 1.0);

    // By a tool, to lie flat above the charts.
    let bar = tile(&d, Piece::DrawBar);
    let charts = tile(&d, Piece::Charts);
    d.drag(
        pos2(bar.center().x, bar.top() + 60.0),
        pos2(charts.center().x, charts.top() + 40.0),
    );
    settle(&mut d, 60);
    let (upright, at) = side(&d);
    assert!(!upright && at.y < 0.0, "{at:?}");
    assert_eq!(d.app.layout.tool, crate::chart::draw::Tool::Cross);

    // Where it was put, after a restart too; and a click is still a click.
    let mut d = again(&mut d);
    settle(&mut d, 30);
    assert!(!side(&d).0);
    let bar = tile(&d, Piece::DrawBar);
    d.click(pos2(bar.left() + 60.0, bar.center().y));
    settle(&mut d, 5);
    assert!(!d.app.desks.building && d.app.layout.tool != crate::chart::draw::Tool::Cross);
    assert_eq!(d.app.panics, 0);
}

/// The toolbar is the chart's: under the tile's tabs, gone with the chart
/// behind another tab, and its empty part moves the chart.
#[test]
fn the_toolbar_is_part_of_the_charts_tile() {
    let screen = Piece::Tab(Tab::Screener);
    let mut d = plain("desk-tile-bars", &[Piece::Charts, WATCH]);
    let at = d.app.desk_tree().unwrap().path_of(Piece::Charts).unwrap();
    d.app
        .put_on_desk(screen, Some(super::tree::Place::Into(at, super::tree::LAST)));
    settle(&mut d, 40);
    d.click(tab_at(&d, Piece::Charts));
    settle(&mut d, 40);
    let bar = tile(&d, Piece::ChartBar);
    let shown = |d: &mut Driver| d.text_rects("15m").into_iter().any(|r| bar.contains_rect(r));
    assert!(shown(&mut d), "the intervals are in {bar:?}");
    assert!(tab_at(&d, Piece::Charts).y < bar.top(), "the tabs are above it");
    assert!(d.app.grid_rect.top() >= bar.bottom() && d.app.grid_rect.bottom() <= tile(&d, Piece::RangeBar).top());

    d.click(tab_at(&d, screen));
    settle(&mut d, 40);
    let whole = tile(&d, screen);
    assert!(!shown(&mut d), "no chart, no toolbar");
    d.click(tab_at(&d, Piece::Charts));
    settle(&mut d, 40);
    assert_eq!(tile(&d, Piece::Charts), whole, "the tile stays as it was");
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

/// The chart follows its panel's edge whichever way it goes: closing the
/// panel beside it laid it out at its new width at once, and it jumped.
#[test]
fn the_chart_glides_as_a_panel_closes() {
    let mut d = plain("desk-chart-glide", &[Piece::Charts, WATCH]);
    d.app.onboarding = None;
    settle(&mut d, 60);
    let steps = |d: &mut Driver, away: bool| {
        d.app.fold_panel(WATCH, away);
        let mut wide = vec![d.app.grid_rect.width()];
        for _ in 0..40 {
            d.frame(vec![]);
            wide.push(d.app.grid_rect.width());
        }
        wide
    };
    let closing = steps(&mut d, true);
    let opening = steps(&mut d, false);
    let (from, to) = (closing[0], closing[40]);
    assert!(to > from + 100.0, "{from} to {to}");
    assert!(closing.is_sorted(), "{closing:?}");
    assert!(opening.is_sorted_by(|a, b| a >= b), "{opening:?}");
    for way in [&closing, &opening] {
        let leap = way.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(leap < (to - from) * 0.4, "a jump of {leap}: {way:?}");
    }
    assert_eq!(d.app.panics, 0);
}

/// The hidden drawing tools leave a button in the charts' corner, also after
/// a restart: pointed at it opens into them all, a click brings them back.
#[test]
fn the_drawing_tools_can_be_hidden() {
    for own in [true, false] {
        let mut d = match own {
            true => plain("desk-tools", &[Piece::Charts, Piece::DrawBar]),
            false => Driver::new("desk-tools-main"),
        };
        d.app.onboarding = None;
        d.app.modal = None;
        settle(&mut d, 30);
        let was = d.app.grid_rect.width();
        let bar = tile(&d, Piece::DrawBar);
        let hide = pos2(bar.center().x, bar.bottom() - super::FOLD_ROOM / 2.0);
        assert!(d.app.desks.pen.rect.is_none());
        d.click(hide);
        settle(&mut d, 30);
        assert!(d.app.tools_away(), "own desk: {own}");
        assert!(d.app.grid_rect.width() > was + 38.0, "the charts take the room");
        // (The main desk's is in the layout, which the window saves.)
        if own {
            d = Driver::open(d.dir.clone());
            settle(&mut d, 30);
        }
        assert!(d.app.tools_away(), "still, after a restart");
        let shut = d.app.desks.pen.rect.expect("the button");
        assert!(d.app.grid_rect.contains_rect(shut));
        assert_eq!(shut.size(), egui::Vec2::splat(super::pen::SHUT));

        // Passing over it doesn't open it; resting on it does.
        d.move_to(shut.center());
        d.frame(vec![]);
        d.move_to(d.at(0.5, 0.4));
        settle(&mut d, 30);
        assert!(!d.app.desks.pen.open);
        d.move_to(shut.center());
        // It opens in one steady movement, its corner in place.
        let mut tall = vec![shut.height()];
        for _ in 0..60 {
            d.frame(vec![]);
            let r = d.app.desks.pen.rect.unwrap();
            assert_eq!(r.left_bottom(), shut.left_bottom());
            tall.push(r.height());
        }
        assert!(tall.is_sorted(), "{tall:?}");
        let open = d.app.desks.pen.rect.unwrap();
        let moving = tall.windows(2).filter(|h| h[1] > h[0]).count();
        assert!(moving > 15, "{moving} frames: {tall:?}");
        assert!(d.app.desks.pen.open && open.height() > 300.0, "{open:?}");
        assert_eq!(open.left_bottom(), shut.left_bottom());
        assert!(d.app.grid_rect.contains_rect(open));
        // A tool picked in it, and it's gone when the pointer is.
        let second = pos2(open.center().x, open.top() + 4.0 + 38.0 + 18.0);
        d.click(second);
        assert!(d.app.layout.tool.is_drawing(), "{:?}", d.app.layout.tool);
        d.move_to(d.at(0.6, 0.4));
        settle(&mut d, 60);
        assert!(!d.app.desks.pen.open && d.app.tools_away());
        assert_eq!(d.app.desks.pen.rect, Some(shut));

        d.click(shut.center());
        settle(&mut d, 60);
        assert!(!d.app.tools_away() && d.app.desks.pen.rect.is_none());
        assert!((d.app.grid_rect.width() - was).abs() < 1.0);
        assert_eq!(d.app.panics, 0);
    }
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

/// Each workspace has its own panels: which is in front, and what they
/// show. Switching brings them back, and so does a restart.
#[test]
fn workspaces_keep_their_own_panels() {
    use opentern_data::overview::Market;
    let screener = Piece::Tab(Tab::Screener);
    let mut d = plain("desk-own", &[Piece::Overview]);
    let mut n = Node::one(Piece::Overview);
    n.put(screener, &super::tree::Place::Into(Vec::new(), super::tree::LAST));
    let k = d.app.desks.current;
    d.app.desks.list[k].tree = Some(n);
    settle(&mut d, 10);
    d.app.overview.market = Market::India;
    let at = tab_at(&d, Piece::Overview);
    d.click(at);
    settle(&mut d, 5);
    let front = |d: &Driver, p: Piece| d.app.desk_tree().is_some_and(|n| n.in_front(p));
    assert!(front(&d, Piece::Overview));

    // A second one, on the Screener and another market.
    d.app.new_workspace();
    settle(&mut d, 10);
    let at = tab_at(&d, screener);
    d.click(at);
    settle(&mut d, 5);
    d.app.overview.market = Market::Crypto;
    d.app.screener.setup.tf = "4h".into();
    d.app.side.cal_tab = crate::side::CalTab::Holidays;
    assert!(front(&d, screener));

    d.app.switch_workspace(0);
    settle(&mut d, 10);
    assert!(front(&d, Piece::Overview), "the first is as it was");
    assert_eq!(d.app.overview.market, Market::India);
    assert_ne!(d.app.screener.setup.tf, "4h");
    assert_eq!(d.app.side.cal_tab, crate::side::CalTab::Sessions);
    d.app.switch_workspace(1);
    settle(&mut d, 10);
    assert!(front(&d, screener));
    assert_eq!(
        (d.app.overview.market, d.app.screener.setup.tf.as_str()),
        (Market::Crypto, "4h")
    );

    // On the main desk too: the docks.
    d.app.switch_desk(0);
    settle(&mut d, 10);
    d.app.layout.tab = Some(Tab::Lab);
    settle(&mut d, 5);
    let btc = d.app.chart.symbol.clone();
    d.app.new_workspace();
    d.app.open_symbol(btc);
    d.app.layout.tab = None;
    d.app.layout.widget = Some(Widget::News);
    settle(&mut d, 5);
    let at = d.app.ws.current;
    d.app.switch_workspace(0);
    settle(&mut d, 5);
    assert_eq!(d.app.layout.tab, Some(Tab::Lab));
    d.app.switch_workspace(at);
    settle(&mut d, 5);
    assert_eq!((d.app.layout.tab, d.app.layout.widget), (None, Some(Widget::News)));

    let mut d = again(&mut d);
    settle(&mut d, 10);
    assert_eq!((d.app.layout.tab, d.app.layout.widget), (None, Some(Widget::News)));
    d.app.switch_workspace(0);
    assert_eq!(d.app.layout.tab, Some(Tab::Lab), "after a restart too");
    d.app.switch_desk(1);
    settle(&mut d, 10);
    assert_eq!(d.app.ws.current, 1);
    assert!(front(&d, screener));
    d.app.switch_workspace(0);
    settle(&mut d, 5);
    assert!(front(&d, Piece::Overview));
    assert_eq!(d.app.overview.market, Market::India);
    assert_eq!(d.app.panics, 0);
}

/// A panel beside the main one folds to its icons and opens again; the
/// others stay open, and the last one can't go.
#[test]
fn side_panels_fold_to_their_icons() {
    let mut d = plain("desk-fold", &[Piece::Charts, WATCH, EDITOR]);
    let wide = |d: &Driver| d.app.panel_rect.map_or(0.0, |r| r.width());
    let before = wide(&d);
    d.app.fold_panel(WATCH, true);
    settle(&mut d, 40);
    let n = d.app.desk_tree().unwrap().clone();
    assert!(n.is_folded(WATCH) && n.in_front(EDITOR));
    assert!(wide(&d) >= before, "the rest take its room");
    d.app.fold_panel(EDITOR, true);
    settle(&mut d, 40);
    assert!(d.app.desk_tree().unwrap().in_front(Piece::Charts));
    d.app.fold_panel(Piece::Charts, true);
    settle(&mut d, 5);
    assert!(
        !d.app.desk_tree().unwrap().is_folded(Piece::Charts),
        "something stays open"
    );
    // Asked for, it opens.
    d.app.layout.tab = Some(Tab::Editor);
    settle(&mut d, 40);
    assert!(d.app.desk_tree().unwrap().in_front(EDITOR));
    assert_eq!(d.app.panics, 0);
}

/// A click on the tab in front folds the panel, another opens it, and a
/// double-click still gives it the desk. The main panel's tabs don't fold it.
#[test]
fn a_click_on_the_front_tab_folds_the_panel() {
    let screener = Piece::Tab(Tab::Screener);
    let mut d = plain("desk-tab-fold", &[Piece::Charts, EDITOR, screener]);
    settle(&mut d, 30);
    let folded = |d: &Driver| d.app.desk_tree().unwrap().is_folded(EDITOR);
    let press = |d: &mut Driver, p: Piece| {
        let at = tab_at(d, p);
        d.click(at);
        settle(d, 60);
    };
    d.app.layout.tab = Some(Tab::Editor);
    settle(&mut d, 30);
    press(&mut d, screener);
    assert!(d.app.desk_tree().unwrap().in_front(screener) && !folded(&d), "shown");
    press(&mut d, screener);
    assert!(folded(&d));
    press(&mut d, EDITOR);
    assert!(!folded(&d) && d.app.desk_tree().unwrap().in_front(EDITOR));
    let at = tab_at(&d, EDITOR);
    d.click(at);
    d.click(at);
    settle(&mut d, 60);
    assert_eq!(d.app.desks.max, Some(EDITOR), "the whole desk");
    assert!(!folded(&d));
    // Alone on the desk, they've nothing to make room for.
    let mut d = plain("desk-tab-stays", &[EDITOR, screener]);
    press(&mut d, screener);
    press(&mut d, screener);
    assert!(!folded(&d));
    assert_eq!(d.app.panics, 0);
}

/// Where the tile with `p` is right now, one that fills the window too.
fn shown(d: &Driver, p: Piece) -> Rect {
    let fit = d.app.desk_fit(&d.ctx);
    let (tiles, _) = d.app.shown_tree(false).lay_fit(d.app.desks.area, &fit);
    let r = tiles.iter().find(|t| t.what.stack().contains(&p)).unwrap().rect;
    r.with_max_x(r.right().min(d.app.desks.area.right() - crate::shell::GAP))
}

/// The end of the row of tabs `p` is in, where its fold button is.
fn row_end(d: &Driver, p: Piece) -> Pos2 {
    pos2(shown(d, p).right() - 20.0, tab_at(d, p).y)
}

/// The bottom panel's row ends in the fold button: one click folds it, at
/// its own height or over the whole window, and one more where it's folded
/// opens it at its own height, on the tab it had. On the main desk and on
/// one's own, below the charts or above them.
#[test]
fn the_bottom_panels_button_folds_it_from_any_size() {
    let screener = Piece::Tab(Tab::Screener);
    let main = |name: &str, above: bool| {
        let mut d = Driver::new(name);
        d.app.onboarding = None;
        d.app.modal = None;
        d.app.layout.widget = Some(Widget::News);
        settle(&mut d, 40);
        if above {
            let mut n = d.app.arrangement();
            let load = n.carry(&n.stack_of(EDITOR));
            n = n.without_all(&n.stack_of(EDITOR)).unwrap();
            n.place(load, &super::tree::Place::Beside(Vec::new(), super::Side::Top));
            d.app.arrange_desk(0, n);
        }
        d.app.layout.tab = Some(Tab::Screener);
        settle(&mut d, 60);
        d
    };
    let mut own = plain("row-fold-own", &[Piece::Charts, WATCH, EDITOR, screener]);
    own.app.layout.tab = Some(Tab::Screener);
    settle(&mut own, 60);
    for (mut d, what) in [
        (main("row-fold", false), "below"),
        (main("row-fold-above", true), "above"),
        (own, "a desk of one's own"),
    ] {
        let state = |d: &Driver| (d.app.arrangement().is_folded(screener), d.app.desks.max);
        let press = |d: &mut Driver| {
            let at = row_end(d, screener);
            d.click(at);
            settle(d, 60);
        };
        let high = shown(&d, screener).height();
        assert_eq!(state(&d), (false, None), "{what}");
        press(&mut d);
        assert_eq!(state(&d), (true, None), "{what}: folded");
        press(&mut d);
        assert_eq!(state(&d), (false, None), "{what}: open again");
        assert!(d.app.arrangement().in_front(screener), "{what}: on its tab");
        // Over the whole window: straight to folded, the rest are back.
        let at = tab_at(&d, screener);
        d.click(at);
        d.click(at);
        settle(&mut d, 60);
        assert_eq!(
            state(&d),
            (false, Some(screener)),
            "{what}: a double-click fills the window"
        );
        assert!(shown(&d, screener).height() > high + 100.0, "{what}");
        press(&mut d);
        assert_eq!(state(&d), (true, None), "{what}: folded from the whole window");
        press(&mut d);
        assert_eq!(state(&d), (false, None), "{what}");
        assert!(
            (shown(&d, screener).height() - high).abs() < 1.0,
            "{what}: its own height"
        );
        // The tabs work as before.
        for want in [true, false] {
            let at = tab_at(&d, screener);
            d.click(at);
            settle(&mut d, 60);
            assert_eq!(state(&d), (want, None), "{what}: by its tab");
        }
        assert_eq!(d.app.panics, 0);
    }
}

/// Tabs beside the rest have no button: they fold to a rail of icons. Nor
/// has the desk's main panel, which can't fold.
#[test]
fn only_a_row_that_folds_has_the_button() {
    let news = Piece::Widget(Widget::News);
    let screener = Piece::Tab(Tab::Screener);
    for (name, all, p) in [
        ("row-none-side", vec![Piece::Charts, WATCH, news], WATCH),
        ("row-none-main", vec![EDITOR, screener], EDITOR),
    ] {
        let mut d = plain(name, &all);
        let front = d.app.arrangement().stack_front(p).unwrap();
        assert!(d.app.arrangement().stack_of(p).len() > 1, "{name}: tabs");
        let at = row_end(&d, front);
        d.click(at);
        settle(&mut d, 60);
        assert!(!d.app.arrangement().is_folded(p), "{name}");
        assert_eq!(d.app.panics, 0);
    }
}

/// The tabs keep clear of the button in the smallest window, open and
/// folded, with long names and with the side panel in the same row.
#[test]
fn the_tabs_keep_clear_of_the_fold_button() {
    let clear = |d: &Driver, all: &[Piece], what: &str| {
        let end = row_end(d, all[0]).x - 13.0;
        for (p, r) in d.app.desks.tabs.iter().filter(|(p, _)| all.contains(p)) {
            assert!(r.right() <= end, "{what}: {p:?} {r:?}, the button from {end}");
        }
    };
    let screener = Piece::Tab(Tab::Screener);
    for lang in ["en", "de", "ru"] {
        let mut d = Driver::new(&format!("row-clear-{lang}"));
        crate::i18n::set(crate::i18n::Lang::from_code(lang).unwrap());
        d.screen = vec2(1000.0, 640.0);
        d.app.onboarding = None;
        d.app.modal = None;
        d.app.layout.widget = Some(Widget::Watchlist);
        d.app.layout.tab = Some(Tab::Screener);
        settle(&mut d, 60);
        let tabs = d.app.arrangement().stack_of(screener);
        clear(&d, &tabs, lang);
        d.app.fold_panel(screener, true);
        settle(&mut d, 60);
        clear(&d, &tabs, lang);
        d.app.desk_still("below");
        settle(&mut d, 60);
        clear(&d, &tabs, lang);
        clear(&d, &d.app.arrangement().stack_of(WATCH), lang);
        // A narrow stack of all the tabs under the charts, folded.
        let mut n = super::Node::one(Piece::Charts);
        n.place(
            d.app.arrangement().carry(&tabs),
            &super::tree::Place::Beside(Vec::new(), super::Side::Bottom),
        );
        for p in [WATCH, AGENT, Piece::Widget(Widget::News)] {
            n.put(p, &super::tree::Place::Beside(Vec::new(), super::Side::Right));
        }
        d.app.add_desk("Narrow", n);
        settle(&mut d, 60);
        d.app.fold_panel(screener, true);
        settle(&mut d, 60);
        assert!(d.app.arrangement().is_folded(screener));
        clear(&d, &tabs, lang);
        assert_eq!(d.app.panics, 0);
    }
    crate::i18n::set(crate::i18n::Lang::from_code("en").unwrap());
}

/// The first click acts at once, and a second one where it was still gives
/// the panel the whole desk (or takes that back), wherever its icon went:
/// open or folded, on a custom desk or the main one, below or beside.
#[test]
fn a_double_click_fills_the_window_from_open_or_folded() {
    let screener = Piece::Tab(Tab::Screener);
    let news = Piece::Widget(Widget::News);
    let main = |name: &str| {
        let mut d = Driver::new(name);
        d.app.onboarding = None;
        d.app.modal = None;
        d.app.layout.tab = Some(Tab::Screener);
        d.app.layout.widget = Some(Widget::News);
        settle(&mut d, 40);
        d
    };
    let desk = |name: &str| {
        let mut d = plain(name, &[Piece::Charts, WATCH, news, EDITOR, screener]);
        d.app.layout.tab = Some(Tab::Screener);
        d.app.layout.widget = Some(Widget::News);
        settle(&mut d, 40);
        d
    };
    for (mut d, p) in [
        (desk("desk-twice-below"), screener),
        (desk("desk-twice-side"), news),
        (main("desk-twice-main-below"), screener),
        (main("desk-twice-main-side"), news),
    ] {
        let folded = |d: &Driver| d.app.arrangement().is_folded(p);
        let twice = |d: &mut Driver| {
            let at = tab_at(d, p);
            d.click(at);
            let after = (folded(d), d.app.desks.max);
            settle(d, 5);
            d.click(at);
            settle(d, 60);
            after
        };
        assert!(!folded(&d));
        assert_eq!(twice(&mut d), (true, None), "{p:?} folds on the first click");
        assert_eq!((d.app.desks.max, folded(&d)), (Some(p), false), "{p:?} from open");
        // Again: back in its place, open.
        twice(&mut d);
        assert_eq!((d.app.desks.max, folded(&d)), (None, false), "{p:?} back");
        // From folded.
        let at = tab_at(&d, p);
        d.click(at);
        settle(&mut d, 60);
        assert!(folded(&d));
        assert_eq!(twice(&mut d), (false, None), "{p:?} opens on the first click");
        assert_eq!((d.app.desks.max, folded(&d)), (Some(p), false), "{p:?} from folded");
        twice(&mut d);
        assert_eq!((d.app.desks.max, folded(&d)), (None, false), "{p:?} back again");
        // Two slow clicks are two clicks.
        let at = tab_at(&d, p);
        d.click(at);
        settle(&mut d, 30);
        assert!(folded(&d));
        let at = tab_at(&d, p);
        d.click(at);
        settle(&mut d, 60);
        assert_eq!((d.app.desks.max, folded(&d)), (None, false), "{p:?}, slowly");
        assert_eq!(d.app.panics, 0);
    }
}

/// A panel alone in its tile: twice on its folded card fills the window too.
#[test]
fn a_double_click_on_a_folded_card_fills_the_window() {
    let mut d = plain("desk-twice-card", &[Piece::Charts, WATCH, EDITOR]);
    for p in [WATCH, EDITOR] {
        d.app.fold_panel(p, true);
        settle(&mut d, 60);
        let card = tile(&d, p);
        // Clear of its icon and button.
        let at = card.min + card.size() * 0.6;
        d.click(at);
        d.click(at);
        settle(&mut d, 60);
        assert_eq!(d.app.desks.max, Some(p));
        d.key(Key::Escape, Modifiers::NONE);
        settle(&mut d, 60);
        assert_eq!(d.app.desks.max, None);
    }
    assert_eq!(d.app.panics, 0);
}

/// Tiles go straight to their places when a held one snaps and when it's let
/// go: nothing goes past its place and comes back, which shook the chart.
#[test]
fn a_tile_snaps_without_shaking_the_chart() {
    for (main, hold) in [(false, 60), (true, 60), (false, 4), (true, 4)] {
        let name = format!("desk-snap-{main}-{hold}");
        let mut d = if main {
            let mut d = Driver::new(&name);
            d.app.onboarding = None;
            d.app.modal = None;
            d.app.layout.widget = Some(Widget::Watchlist);
            d.app.layout.tab = Some(Tab::Screener);
            d
        } else {
            plain(&name, &[Piece::Charts, WATCH, EDITOR])
        };
        settle(&mut d, 60);
        let w = tile(&d, WATCH);
        let from = if main {
            tab_at(&d, WATCH)
        } else {
            pos2(w.center().x, w.top() + 5.0)
        };
        let charts = tile(&d, Piece::Charts);
        let to = pos2(charts.left() + 40.0, charts.center().y);
        d.move_to(from);
        d.frame(vec![Driver::button(from, true)]);
        for k in 1..=6 {
            d.frame(vec![Event::PointerMoved(from + (to - from) * (k as f32 / 6.0))]);
        }
        let mut seen: Vec<[f32; 4]> = Vec::new();
        for k in 0..hold + 90 {
            let up = if k == hold {
                vec![Driver::button(to, false)]
            } else {
                vec![]
            };
            d.frame(up);
            let r = d.app.chart_ui.main_rect;
            seen.push([r.left(), r.right(), r.top(), r.bottom()]);
        }
        assert!(!d.app.desks.building);
        assert!((seen[0][0] - seen.last().unwrap()[0]).abs() > 50.0, "it moved over");
        for side in 0..4 {
            let v: Vec<f32> = seen.iter().map(|s| s[side]).collect();
            let way = (v.last().unwrap() - v[0]).signum();
            // The furthest it ever was, and how far back it came from there.
            let mut most = f32::NEG_INFINITY;
            let back = v.iter().fold(0.0_f32, |b, x| {
                most = most.max(x * way);
                b.max(most - x * way)
            });
            assert!(back < 0.05, "{name}: side {side} came back {back}: {v:?}");
        }
        assert_eq!(d.app.panics, 0);
    }
}

/// One click on a desk's bin deletes it; a double-click doesn't take the
/// next one with it.
#[test]
fn one_click_deletes_a_desk() {
    let mut d = plain("desk-bin", &[Piece::Charts, WATCH]);
    for _ in 0..2 {
        let tree = d.app.desk_tree().cloned();
        let k = d.app.desks.list.len();
        d.app.add_desk(&format!("Desk {}", k + 1), tree.unwrap());
        settle(&mut d, 10);
    }
    let names = |d: &Driver| d.app.desks.list.iter().map(|x| x.title()).collect::<Vec<_>>();
    let had = names(&d);
    assert_eq!(had.len(), 4, "{had:?}");
    let find = |d: &mut Driver, name: &str| {
        let all = d.labelled_rects();
        all.iter()
            .find(|(s, ..)| s == name)
            .unwrap_or_else(|| panic!("no {name}"))
            .1
    };
    let at = find(&mut d, &had[3]).center();
    d.click(at);
    settle(&mut d, 20);
    let card = find(&mut d, &had[1]);
    d.move_to(card.center() - vec2(0.0, 50.0));
    settle(&mut d, 5);
    // The bin is in the top right corner of its map.
    let bin = pos2(card.left() + 172.0 - 4.0 - 18.0, card.center().y - 115.0 + 18.0);
    d.click(bin);
    d.click(bin);
    settle(&mut d, 20);
    let mut left = had.clone();
    left.remove(1);
    assert_eq!(names(&d), left);
    assert_eq!(d.app.panics, 0);
}

/// The main desk's docks are tiles: dragged to another side they stay
/// there after a restart, and a double-click gives one the whole desk.
#[test]
fn the_main_desks_docks_move() {
    let mut d = Driver::new("desk-docks");
    d.app.onboarding = None;
    d.app.modal = None;
    d.app.layout.tab = Some(Tab::Screener);
    settle(&mut d, 30);
    let screener = Piece::Tab(Tab::Screener);
    assert!(!d.app.dock_upright(screener));
    let from = tab_at(&d, screener);
    // To the left edge.
    d.drag(from, pos2(14.0, d.screen.y * 0.4));
    settle(&mut d, 60);
    assert!(d.app.dock_upright(screener), "{:?}", d.app.desks.list[0].plan);
    assert!(d.app.desk_tree().is_none(), "it's still the main desk");
    let mut d = again(&mut d);
    settle(&mut d, 30);
    assert!(d.app.dock_upright(screener));
    assert_eq!(d.app.layout.tab, Some(Tab::Screener));
    let at = tab_at(&d, screener);
    d.click(at);
    d.click(at);
    settle(&mut d, 3);
    assert_eq!(d.app.desks.max, Some(screener));
    d.key(Key::Escape, Modifiers::NONE);
    settle(&mut d, 3);
    assert_eq!(d.app.desks.max, None);
    assert_eq!(d.app.layout.tab, Some(Tab::Screener), "open, as before");
    assert_eq!(d.app.panics, 0);
}

/// The main desk's cards and its icons start level, with the toolbar and
/// the date ranges in the charts' card, wherever its docks are.
#[test]
fn the_charts_card_holds_its_bars_on_the_main_desk() {
    let mut d = Driver::new("desk-level");
    d.app.onboarding = None;
    d.app.modal = None;
    for screen in [vec2(1400.0, 900.0), vec2(1000.0, 640.0)] {
        d.screen = screen;
        for what in ["", "below", "side", "swap"] {
            d.app.desk_still(what);
            d.app.layout.widget = Some(Widget::Alerts);
            settle(&mut d, 60);
            let c = tile(&d, Piece::Charts);
            let [bar, days] = [Piece::ChartBar, Piece::RangeBar].map(|p| tile(&d, p));
            assert_eq!((bar.left_top(), bar.right()), (c.left_top(), c.right()), "{what}");
            assert_eq!(
                (days.right_bottom(), days.left()),
                (c.right_bottom(), c.left()),
                "{what}"
            );
            assert!(d.app.grid_rect.top() >= bar.bottom() && d.app.grid_rect.bottom() <= days.top());
            assert!(d.app.grid_rect.height() > 60.0, "{what}: {:?}", d.app.grid_rect);
            let top = d.app.desks.area.top() + super::TOP_GAP;
            for p in [Piece::Charts, WATCH, EDITOR] {
                let r = tile(&d, p);
                assert!(r.top() == top || r.top() > top + 60.0, "{what}: {p:?} at {}", r.top());
                // Every one of its icons is in it, open and folded.
                for away in [true, false] {
                    if p != Piece::Charts {
                        d.app.fold_panel(p, away);
                        settle(&mut d, 40);
                        let r = tile(&d, p).expand(0.5);
                        let mine = d.app.arrangement().stack_of(p);
                        for (x, at) in d.app.desks.tabs.iter().filter(|(x, _)| mine.contains(x)) {
                            assert!(r.contains_rect(*at), "{what}, {screen:?}: {x:?} {at:?} in {r:?}");
                        }
                    }
                }
            }
        }
    }
    assert_eq!(d.app.panics, 0);
}

/// Hiding the drawing tools closes the last of their gap as part of the
/// slide, and the chart ends up in line with the card below it.
#[test]
fn the_hidden_tools_leave_the_cards_in_line() {
    for own in [true, false] {
        let mut d = match own {
            true => plain("desk-inline", &[Piece::Charts, Piece::DrawBar, EDITOR]),
            false => Driver::new("desk-inline-main"),
        };
        d.app.onboarding = None;
        d.app.modal = None;
        d.app.layout.tab = Some(Tab::Editor);
        settle(&mut d, 60);
        let out = d.app.grid_rect.left();
        d.app.show_tools(false);
        let mut at = vec![out];
        for _ in 0..60 {
            d.frame(vec![]);
            at.push(d.app.grid_rect.left());
        }
        assert!(at.is_sorted_by(|a, b| a >= b), "{at:?}");
        let end = *at.last().unwrap();
        let last = at.iter().rposition(|x| *x != end).unwrap();
        assert!(at[last] - end < 3.0, "a jump at the end: {at:?}");
        let side = |p: Piece| tile(&d, p).left().max(d.app.desks.area.left() + crate::shell::GAP);
        assert_eq!(side(Piece::Charts), side(EDITOR), "own desk: {own}");
        d.app.show_tools(true);
        settle(&mut d, 60);
        assert_eq!(d.app.grid_rect.left(), out);
        assert_eq!(d.app.panics, 0);
    }
}

/// A click on a dock's tab opens it and one more folds it; the side panel
/// dragged below shares the bottom, whose tabs become icons for room.
#[test]
fn the_docks_share_the_room() {
    let mut d = Driver::new("desk-dock-room");
    d.app.onboarding = None;
    d.app.modal = None;
    settle(&mut d, 30);
    let (lab, screener) = (Piece::Tab(Tab::Lab), Piece::Tab(Tab::Screener));
    for p in [lab, screener] {
        let at = tab_at(&d, p);
        d.click(at);
        settle(&mut d, 30);
        assert!(!d.app.desks.building);
        assert_eq!(d.app.layout.tab.map(Piece::Tab), Some(p), "by its name");
    }
    let at = tab_at(&d, screener);
    d.click(at);
    settle(&mut d, 60);
    assert_eq!(d.app.layout.tab, None, "folded");
    let at = tab_at(&d, screener);
    d.click(at);
    settle(&mut d, 30);
    d.app.layout.widget = Some(Widget::Watchlist);
    settle(&mut d, 30);
    let name = |d: &mut Driver| {
        d.labelled_rects()
            .iter()
            .filter(|(s, ..)| s == Tab::Lab.title())
            .count()
    };
    assert_eq!(name(&mut d), 1);
    let wide = tile(&d, Piece::Charts).width();
    let from = tab_at(&d, WATCH);
    let at = tile(&d, screener);
    // At the window's bottom, over the right half of the panel there.
    d.drag(from, pos2(at.right() - 20.0, d.screen.y - 8.0));
    settle(&mut d, 80);
    assert!(!d.app.desks.building);
    let (a, b) = (tile(&d, screener), tile(&d, WATCH));
    assert!(
        (a.top() - b.top()).abs() < 2.0 && a.right() <= b.left() + 1.0,
        "{a:?} {b:?}"
    );
    assert!(
        tile(&d, Piece::Charts).width() > wide + 200.0,
        "the charts have the side"
    );
    assert_eq!(
        (d.app.layout.tab, d.app.layout.widget),
        (Some(Tab::Screener), Some(Widget::Watchlist))
    );
    assert_eq!(name(&mut d), 0, "icons now");
    assert_eq!(d.app.panics, 0);
}

/// The Panels menu lists what isn't on the desk, the chart's bars too.
#[test]
fn the_panels_menu_has_what_is_missing() {
    let d = plain("desk-missing", &[Piece::Charts, WATCH]);
    let all = super::missing(d.app.desk_tree().unwrap());
    assert!(!all.contains(&WATCH) && !all.contains(&Piece::Charts) && !all.contains(&Piece::ChartBar));
    assert!(all.contains(&Piece::DrawBar) && all.contains(&EDITOR));
    // The charts and their bars too, where there are none yet; a bar brings
    // the charts it's for.
    let screener = Piece::Tab(Tab::Screener);
    let mut d = plain("desk-missing-charts", &[screener]);
    let all = super::missing(d.app.desk_tree().unwrap());
    let every = Piece::ALL.iter().filter(|p| **p != screener);
    assert!(every.clone().all(|p| all.contains(p)), "{all:?}");
    d.app.open_missing(Piece::DrawBar);
    settle(&mut d, 40);
    let tree = d.app.desk_tree().unwrap();
    for p in [
        Piece::DrawBar,
        Piece::Charts,
        Piece::ChartBar,
        Piece::RangeBar,
        screener,
    ] {
        assert!(tree.has(p), "{p:?}");
    }
    assert!(tile(&d, Piece::Charts).width() > 300.0);
    assert_eq!(d.app.panics, 0);
}

/// What's painted over something else, or over the fold button, in the
/// panel with `p`.
fn collisions(d: &mut Driver, p: Piece) -> Vec<String> {
    let card = tile(d, p);
    let texts = d.inked();
    let ink: Vec<(String, Rect)> = texts
        .into_iter()
        .map(|(s, r, clip)| (s, r.intersect(clip)))
        .filter(|(s, r)| !s.is_empty() && card.contains_rect(*r) && r.width() > 1.0 && r.height() > 1.0)
        .collect();
    let short = |s: &str| s.chars().take(24).collect::<String>().escape_unicode_icons();
    let mut out = Vec::new();
    let both = |a: Rect, b: Rect| {
        let x = a.intersect(b);
        x.width() > 1.0 && x.height() > 1.5
    };
    for (i, (s, r)) in ink.iter().enumerate() {
        for (u, q) in &ink[i + 1..] {
            if both(*r, *q) {
                out.push(format!("{:?} over {:?} at {:?}", short(u), short(s), r.min - card.min));
            }
        }
        // (As big as its picture; it's drawn in lines, not as text.)
        let fold = Rect::from_center_size(card.right_top() + super::corner_at(p), vec2(16.0, 13.0));
        if both(*r, fold) {
            out.push(format!("the fold button over {:?}", short(s)));
        }
    }
    out
}

trait Icons {
    fn escape_unicode_icons(&self) -> String;
}

impl Icons for String {
    /// Icon-font characters as their codes, so a failure can be read.
    fn escape_unicode_icons(&self) -> String {
        let one = |c: char| match c as u32 {
            0xe000..=0xf8ff => format!("<{:x}>", c as u32),
            _ => c.to_string(),
        };
        self.chars().map(one).collect()
    }
}

/// Whatever the size of its tile, nothing in a panel is drawn over
/// something else or cut off at its edge.
#[test]
fn nothing_overlaps_in_small_tiles() {
    fits_small_tiles("en");
}

/// Nor with a CSV's table open in the Editor.
#[test]
fn nothing_overlaps_in_small_tiles_with_a_table() {
    for lang in ["en", "de", "ru"] {
        tiles_fit(lang, true);
    }
}

/// Nor in the languages with the longest words.
#[test]
fn nothing_overlaps_in_small_tiles_in_german() {
    fits_small_tiles("de");
}

#[test]
fn nothing_overlaps_in_small_tiles_in_russian() {
    fits_small_tiles("ru");
}

fn fits_small_tiles(lang: &str) {
    tiles_fit(lang, false);
}

/// (`csv`: only the Editor, with a table.)
/// Then once more with Find and Replace open, and as text.
fn tiles_fit(lang: &str, csv: bool) {
    let mut bad = Vec::new();
    let panels = Piece::ALL
        .iter()
        .filter(|p| !p.is_bar() && **p != Piece::Charts && (!csv || **p == EDITOR));
    let mut d = plain(&format!("desk-small-{lang}-{csv}"), &[Piece::Charts, WATCH]);
    if csv {
        d.app.editor.show_files(false);
        d.app.still_table("table");
    }
    crate::i18n::set(crate::i18n::Lang::from_code(lang).unwrap());
    for p in panels.chain((!csv).then_some(&Piece::Widget(Widget::Notifications))) {
        for (w, h, left) in [
            (236.0, 500.0, false),
            (236.0, 130.0, true),
            (300.0, 220.0, false),
            (420.0, 160.0, true),
        ] {
            d.screen = vec2(1200.0, h * 2.0 + 60.0);
            let one = (w / 1190.0, super::Node::one(*p));
            let rest = (1.0 - w / 1190.0, super::Node::one(Piece::Charts));
            let row = super::Node::split(true, if left { vec![one, rest] } else { vec![rest, one] });
            let other = if *p == WATCH { EDITOR } else { WATCH };
            let tree = super::Node::split(false, vec![(0.5, row), (0.5, super::Node::one(other))]);
            let k = d.app.desks.current;
            d.app.desks.list[k].tree = Some(tree);
            settle(&mut d, 40);
            // (The Screener's and Seasonality's tables scroll sideways.)
            let table = |s: &str| match p {
                Piece::Tab(Tab::Seasonality) => true,
                Piece::Tab(Tab::Screener) => !s.is_empty(),
                _ => false,
            };
            for finding in [false, true] {
                if finding && !csv {
                    break;
                }
                if finding {
                    d.app.still_table("table:replace");
                    settle(&mut d, 40);
                }
                if let (true, Ok(to)) = (csv, std::env::var("TABLE_PICTURES")) {
                    let name = format!("tile-{lang}-{w}x{h}{}.png", if finding { "-find" } else { "" });
                    d.picture(&std::path::Path::new(&to).join(name), 2.0);
                }
                let card = tile(&d, *p);
                // (So does a CSV's; its bar and status don't.)
                let cells = d.app.editor.table_area().filter(|_| csv);
                for (s, r, clip) in d.inked() {
                    let c = clip.intersect(card);
                    // (Boxes as wide as the window are the desk's own.)
                    let here = r.width() > 0.0
                        && r.width() < 600.0
                        && r.left() > card.left()
                        && c.intersects(r)
                        && c.y_range().contains(r.center().y);
                    let cell = cells.is_some_and(|b| b.intersects(r));
                    // (The files' tabs scroll sideways too.)
                    let tab = csv
                        && r.center().y < card.top() + 36.0
                        && (s == "holdings.csv" || s == crate::icons::ph::FILE_CSV);
                    if here && r.right() > c.right() + 1.5 && !table(&s) && !cell && !tab {
                        let s: String = s.chars().take(30).collect();
                        let by = r.right() - c.right();
                        bad.push(format!(
                            "{} {w}x{h}: {:?} is cut by {by:.0}",
                            p.title(),
                            s.escape_unicode_icons()
                        ));
                    }
                }
                for x in collisions(&mut d, *p) {
                    bad.push(format!("{} {w}x{h}: {x}", p.title()));
                }
            }
            if csv {
                d.app.editor.docs[0].preview = false;
                settle(&mut d, 10);
                d.app.editor.docs[0].preview = true;
                d.app.editor.docs[0].find.bar = None;
                settle(&mut d, 40);
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert_eq!(d.app.panics, 0);
}

/// A desk with more panels than its icon can show gets four even blocks.
#[test]
fn a_busy_desks_icon_is_plain() {
    let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(16.0, 12.0));
    let row = |v: Vec<Piece>| super::Node::split(true, v.into_iter().map(|p| (1.0, super::Node::one(p))).collect());
    let four = row(vec![Piece::Charts, WATCH, AGENT, EDITOR]);
    assert_eq!(super::glyph_blocks(&four, r, 2.0, 0.5), four.blocks(r, 2.0, 0.5));
    let below = row(vec![Piece::Tab(Tab::Screener), Piece::Tab(Tab::Lab), Piece::Overview]);
    let many = super::Node::split(false, vec![(0.8, four), (0.2, below)]);
    let blocks = super::glyph_blocks(&many, r, 2.0, 0.5);
    assert_eq!(blocks.len(), 4);
    assert!(blocks.iter().all(|(b, _)| b.size() == vec2(7.0, 5.0)), "{blocks:?}");
    let charts = |b: &(Rect, Piece)| b.1 == Piece::Charts;
    assert!(charts(&blocks[0]) && !blocks[1..].iter().any(charts));
}

/// One timezone for every chart: other workspaces and desks take it when
/// they're shown, and so does a chart that comes with another.
#[test]
fn every_chart_is_on_one_timezone() {
    use crate::chart::style::TimeZoneChoice as Z;
    let mut d = plain("desk-timezone", &[Piece::Charts, WATCH]);
    let zone = |d: &Driver| d.app.chart.style.timezone.clone();
    d.app.new_workspace();
    settle(&mut d, 10);
    d.app.switch_workspace(0);
    d.app.switch_desk(0);
    settle(&mut d, 10);
    let kolkata = Z::Zone("Asia/Kolkata".into());
    d.app.set_timezone(kolkata.clone());
    assert_eq!((zone(&d), d.app.timezone.clone()), (kolkata.clone(), kolkata.clone()));
    assert_eq!(d.app.chart.tz.iana_name(), Some("Asia/Kolkata"));
    // Settings → Chart shows the same one.
    assert_eq!(d.app.app_chart_look().unwrap().timezone, kolkata);
    d.app.new_workspace();
    settle(&mut d, 10);
    assert_eq!(zone(&d), kolkata);
    for k in [0, 1] {
        d.app.switch_desk(1);
        d.app.switch_workspace(k);
        settle(&mut d, 10);
        assert_eq!(zone(&d), kolkata);
        assert_eq!(d.app.chart.tz.iana_name(), Some("Asia/Kolkata"));
    }
    // Picked in Chart settings it's every chart's too; Cancel puts it back.
    let form = crate::dialogs::ChartSettings::new(&d.app);
    d.app.set_timezone(Z::Local);
    form.cancel(&mut d.app);
    assert_eq!((zone(&d), d.app.timezone.clone()), (kolkata.clone(), kolkata.clone()));
    // A look with another one (a template, an older layout).
    let mut s = d.app.chart.style.clone();
    s.timezone = Z::Utc;
    d.app.set_chart_style(s);
    settle(&mut d, 2);
    assert_eq!(zone(&d), kolkata);
    assert_eq!(d.app.panics, 0);
}

/// From a version where each chart had its own: the open chart's is kept,
/// unless a default was picked.
#[test]
fn the_open_charts_timezone_becomes_the_apps() {
    use crate::chart::style::TimeZoneChoice as Z;
    let mut d = plain("desk-timezone-before", &[Piece::Charts]);
    let mut open = |own: Z, had: Z| {
        d.app.store.set_value("one_timezone", "").unwrap();
        d.app.timezone = had;
        d.app.chart.style.timezone = own;
        d.app.one_timezone();
        (d.app.timezone.clone(), d.app.chart.style.timezone.clone())
    };
    let tokyo = || Z::Zone("Asia/Tokyo".into());
    assert_eq!(open(tokyo(), Z::Exchange), (tokyo(), tokyo()));
    assert_eq!(open(Z::Local, Z::Utc), (Z::Utc, Z::Utc));
}

/// Add indicator opens a box for it, sliding, with its list already open;
/// removed, it slides away again.
#[test]
fn an_added_indicator_opens_its_list() {
    let screener = Piece::Tab(Tab::Screener);
    let mut d = plain("desk-add-indicator", &[screener]);
    let at = |d: &mut Driver, what: &str| {
        let all = d.inked();
        let hit = all.iter().find(|(s, ..)| s.contains(what));
        hit.map(|(_, r, _)| r.center())
    };
    let button = at(&mut d, "Add indicator").unwrap();
    d.click(button);
    let mut tops = vec![button.y];
    for _ in 0..40 {
        d.frame(vec![]);
        tops.push(at(&mut d, "Add indicator").unwrap().y);
    }
    // It makes room bit by bit, never back.
    let steps: Vec<f32> = tops.windows(2).map(|w| w[1] - w[0]).collect();
    let all = tops.last().unwrap() - tops[0];
    assert!(all > 25.0, "{tops:?}");
    assert!(steps.iter().all(|s| (-0.6..all * 0.6).contains(s)), "{tops:?}");
    assert!(egui::Popup::is_any_open(&d.ctx), "the list of indicators");
    // Typing searches it.
    d.frame(vec![egui::Event::Text("relative str".into())]);
    settle(&mut d, 3);
    assert!(at(&mut d, "Relative Strength Index").is_some());
    d.app.screener.setup.scripts[0].script = crate::screener::ScreenScript::Builtin("rsi".into(), 0);
    egui::Popup::close_all(&d.ctx);
    settle(&mut d, 20);
    let x = at(&mut d, crate::icons::ph::X).unwrap();
    d.click(x);
    settle(&mut d, 40);
    assert!(d.app.screener.setup.scripts.is_empty());
    assert!((at(&mut d, "Add indicator").unwrap().y - button.y).abs() < 1.0);
    assert_eq!(d.app.panics, 0);
}

mod agent {
    //! The agent's `desk` tool.
    use super::*;
    use crate::saving::tests::{break_table, mend};
    use serde_json::{Value, json};

    #[track_caller]
    fn call(d: &mut Driver, name: &str, a: Value) -> (bool, String) {
        let n = d.app.claude.answers.len();
        let r = match d.app.claude_tool(1, "r", &json!(1), name, &a) {
            Some(r) => d.app.aside(1, r),
            None => {
                d.wait(|a| a.claude.answers.len() > n);
                d.app.claude.answers[n].clone()
            }
        };
        let t = r["content"][0]["text"].as_str().unwrap_or("").to_string();
        (!r["isError"].as_bool().unwrap_or(false), t)
    }

    #[track_caller]
    fn ok(d: &mut Driver, a: Value) -> String {
        let (went, t) = call(d, "desk", a.clone());
        assert!(went, "{a}: {t}");
        settle(d, 20);
        t
    }

    #[track_caller]
    fn fails(d: &mut Driver, a: Value) -> String {
        let (went, t) = call(d, "desk", a.clone());
        assert!(!went, "{a} went through: {t}");
        t
    }

    fn busy(d: &mut Driver, on: bool) {
        d.app.claude.at_work(on);
    }

    #[test]
    fn it_puts_panels_exactly_where_it_is_asked() {
        let mut d = plain("desk-agent-add", &[Piece::Charts]);
        ok(
            &mut d,
            json!({"action": "add", "panel": "watchlist", "where": "right", "size": 25}),
        );
        ok(
            &mut d,
            json!({"action": "add", "panel": "news", "where": "tab", "beside": "right"}),
        );
        ok(
            &mut d,
            json!({"action": "add", "panel": "editor", "where": "bottom", "beside": "charts"}),
        );
        ok(&mut d, json!({"action": "add", "panel": "drawing tools"}));
        let n = d.app.desk_tree().unwrap().clone();
        let news = Piece::Widget(Widget::News);
        assert_eq!(n.stack_of(news), [WATCH, news]);
        use super::super::tree::Side;
        assert_eq!(
            (n.side_of(news), n.side_of(EDITOR)),
            (Some(Side::Right), Some(Side::Bottom))
        );
        assert!(n.has(Piece::DrawBar));
        let got: Value = serde_json::from_str(&ok(&mut d, json!({"action": "get"}))).unwrap();
        let right = got["stacks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["at"] == "right")
            .unwrap();
        let wide = right["width_pct"].as_u64().unwrap();
        assert!((20..=30).contains(&wide), "{got}");

        // The whole right stack to the left, then News on its own below.
        ok(&mut d, json!({"action": "move", "panel": "right", "where": "left"}));
        assert_eq!(d.app.desk_tree().unwrap().side_of(WATCH), Some(Side::Left));
        assert_eq!(d.app.desk_tree().unwrap().stack_of(news), [WATCH, news]);
        ok(
            &mut d,
            json!({"action": "move", "panel": "news", "where": "bottom", "beside": "watchlist"}),
        );
        assert_eq!(d.app.desk_tree().unwrap().stack_of(news), [news]);
        ok(&mut d, json!({"action": "resize", "panel": "watchlist", "size": "40%"}));
        ok(&mut d, json!({"action": "fold", "panel": "editor"}));
        assert!(d.app.desk_tree().unwrap().is_folded(EDITOR));
        ok(&mut d, json!({"action": "unfold", "panel": "editor"}));
        ok(&mut d, json!({"action": "add", "panel": "drawing tools"}));
        ok(&mut d, json!({"action": "fold", "panel": "drawing tools"}));
        assert!(d.app.tools_away());
        let got = ok(&mut d, json!({"action": "get"}));
        assert!(got.contains("\"drawing_tools_hidden\":true"), "{got}");
        ok(&mut d, json!({"action": "unfold", "panel": "drawing tools"}));
        assert!(!d.app.tools_away());
        ok(&mut d, json!({"action": "maximize", "panel": "editor"}));
        assert_eq!(d.app.desks.max, Some(EDITOR));
        ok(&mut d, json!({"action": "restore"}));
        ok(&mut d, json!({"action": "remove", "panel": "news"}));
        assert!(!d.app.desk_tree().unwrap().has(news));
        // Taken back.
        let (went, t) = call(&mut d, "undo", json!({"action": "undo"}));
        assert!(went, "{t}");
        assert!(d.app.desk_tree().unwrap().has(news), "{t}");

        fails(&mut d, json!({"action": "add", "panel": "kitchen"}));
        fails(
            &mut d,
            json!({"action": "add", "panel": "date ranges", "where": "left"}),
        );
        fails(&mut d, json!({"action": "remove", "panel": "seasonality"}));
        fails(
            &mut d,
            json!({"action": "add", "panel": "lab", "where": "tab", "beside": "drawing tools"}),
        );
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn it_makes_switches_and_deletes_desks() {
        let mut d = plain("desk-agent-new", &[Piece::Charts]);
        busy(&mut d, true);
        ok(
            &mut d,
            json!({"action": "new", "name": "Quant", "panels": [
                "editor", {"panel": "lab", "where": "right", "size": 50}, {"panel": "report", "where": "tab", "beside": "lab"}
            ]}),
        );
        assert_eq!(d.app.desks.now().title(), "Quant");
        let n = d.app.desk_tree().unwrap();
        assert_eq!(
            n.stack_of(Piece::Tab(Tab::Lab)),
            [Piece::Tab(Tab::Lab), Piece::Tab(Tab::Report)]
        );
        assert!(d.app.widget_shows(Widget::Claude), "the chat is still in sight");
        assert!(d.app.claude_context().contains("Desk: Quant ("));
        assert!(d.app.claude_context().contains("Mine (Charts)"));
        ok(&mut d, json!({"action": "switch", "desk": "mine"}));
        assert_eq!(d.app.desks.now().title(), "Mine");
        let why = fails(&mut d, json!({"action": "delete", "desk": "quant"}));
        assert!(why.contains("Ask the user first"), "{why}");
        ok(&mut d, json!({"action": "delete", "desk": "quant", "confirm": true}));
        assert_eq!(d.app.desks.list.len(), 2);
        fails(&mut d, json!({"action": "delete", "desk": "terndesk", "confirm": true}));

        // The main desk: its docks move, nothing comes off.
        ok(&mut d, json!({"action": "switch", "desk": "TernDesk"}));
        fails(&mut d, json!({"action": "remove", "panel": "screener"}));
        ok(&mut d, json!({"action": "move", "panel": "screener", "where": "left"}));
        assert!(d.app.dock_upright(Piece::Tab(Tab::Screener)));
        assert_eq!(d.app.panics, 0);
    }

    /// A tool whose panel isn't on the desk: nothing opens over it, and the
    /// answer says so, once.
    #[test]
    fn it_works_in_the_background_on_a_desk_without_the_panel() {
        let mut d = plain("desk-agent-aside", &[Piece::Charts, AGENT]);
        d.wait(|a| a.chart.bars.len() > 80);
        let (went, t) = call(&mut d, "screener", json!({"action": "run"}));
        settle(&mut d, 10);
        assert!(
            went && t.contains("in the background: Screener isn't on the desk \"Mine\""),
            "{t}"
        );
        assert_eq!(d.app.layout.tab, None, "nothing opened over the desk");
        let (_, t) = call(&mut d, "screener", json!({"action": "run"}));
        assert!(!t.contains("in the background"), "said once: {t}");
        // On the desk, it comes to the front.
        ok(&mut d, json!({"action": "add", "panel": "screener", "where": "bottom"}));
        ok(&mut d, json!({"action": "fold", "panel": "screener"}));
        call(&mut d, "screener", json!({"action": "run"}));
        settle(&mut d, 10);
        assert!(d.app.desk_tree().unwrap().in_front(Piece::Tab(Tab::Screener)));
        assert_eq!(d.app.panics, 0);
    }

    /// Optimizing on a desk without the Strategy Lab: it runs out of sight,
    /// the results come back, and the answer names the desk that has one.
    #[test]
    fn it_optimizes_without_the_lab_on_screen() {
        let mut d = plain("desk-agent-lab", &[Piece::Charts, AGENT]);
        d.app.add_desk("Quant", Node::one(Piece::Tab(Tab::Lab)));
        let here = d.app.desks.list.iter().position(|x| x.title() == "Mine").unwrap();
        d.app.switch_desk(here);
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let script = "//@version=6\nstrategy(\"Cross\", overlay = true)\nfast = input.int(5, \"Fast\", minval = 1)\n\
                      f = ta.sma(close, fast)\ns = ta.sma(close, 20)\n\
                      if ta.crossover(f, s)\n    strategy.entry(\"L\", strategy.long)\n\
                      if ta.crossunder(f, s)\n    strategy.close(\"L\")\n";
        std::fs::write(dir.join("cross.pine"), script).unwrap();
        let (went, t) = call(&mut d, "add_script_to_chart", json!({"file": "cross.pine"}));
        assert!(went, "{t}");
        d.wait(|a| a.strategies.runs.iter().any(|r| !r.broker.trades.is_empty()));
        let tree = d.app.desk_tree().cloned();
        let (went, t) = call(
            &mut d,
            "strategy_lab",
            json!({"action": "run", "mode": "optimize", "params": [{"input": "Fast", "from": 3, "to": 9, "step": 2}]}),
        );
        assert!(went && t.contains("\"runs\":4"), "{t}");
        assert!(t.contains("in the background") && t.contains("Quant"), "{t}");
        settle(&mut d, 10);
        assert_eq!(
            (d.app.desks.current, d.app.layout.tab),
            (here, None),
            "the desk stays as it was"
        );
        assert_eq!(d.app.desk_tree().cloned(), tree);
        assert_eq!(d.app.panics, 0);
    }

    /// To a desk made for the job, with the chart, and home by itself once
    /// the agent is done; what changed on the chart is on it at home.
    #[test]
    fn a_visit_goes_there_and_comes_back() {
        let lab = Piece::Tab(Tab::Lab);
        let mut d = plain("desk-agent-visit", &[lab]);
        d.app.add_desk(
            "Focus",
            Node::with_usual(Some(Node::one(AGENT)), Piece::Charts).unwrap(),
        );
        d.wait(|a| a.chart.bars.len() > 80);
        busy(&mut d, true);
        let (key, charts) = (d.app.chart.key, d.app.chart.studies.len());
        let there = d.app.desks.list.iter().position(|x| x.title() == "Mine").unwrap();

        ok(&mut d, json!({"action": "visit", "desk": "Mine"}));
        assert_eq!(d.app.desks.current, there);
        assert!(d.app.visiting() && d.app.widget_shows(Widget::Claude));
        assert_eq!(d.app.ws.list.len(), 2, "in a workspace of its own");
        assert_ne!(d.app.chart.key, key);
        let (went, t) = call(&mut d, "add_indicator", json!({"id": "rsi"}));
        assert!(went, "{t}");
        settle(&mut d, 10);
        assert_eq!(d.app.desks.current, there, "it stays while the agent works");

        busy(&mut d, false);
        d.wait(|a| !a.visiting());
        settle(&mut d, 10);
        assert_eq!(d.app.desks.now().title(), "Focus");
        assert_eq!((d.app.chart.key, d.app.chart.studies.len()), (key, charts + 1));
        d.app.switch_desk(there);
        settle(&mut d, 5);
        assert_eq!(d.app.ws.list.len(), 1, "and its workspace there is gone");

        // From a chat in the background: the user's own is back after it,
        // unless they went on in the agent's.
        for reply in [false, true] {
            d.app.switch_desk(d.app.desks.list.len() - 1);
            let own = d.app.claude_add_chat("Mine");
            busy(&mut d, true);
            ok(&mut d, json!({"action": "visit", "desk": "Mine"}));
            assert_eq!(d.app.claude.chat_shown(), Some(1), "the agent's is in sight");
            if reply {
                let c = d.app.claude.chat_mut(1).unwrap();
                c.items.push(crate::claude::Item::User("Go on".into()));
            }
            busy(&mut d, false);
            d.wait(|a| !a.visiting());
            assert_eq!(d.app.claude.chat_shown(), Some(if reply { 1 } else { own }));
        }

        // Gone somewhere else meanwhile: nobody is taken back.
        d.app.switch_desk(d.app.desks.list.len() - 1);
        busy(&mut d, true);
        ok(&mut d, json!({"action": "visit", "desk": "Mine"}));
        d.app.switch_desk(0);
        busy(&mut d, false);
        settle(&mut d, 5);
        assert!(!d.app.visiting());
        assert_eq!(d.app.desks.current, 0);
        assert_eq!(d.app.panics, 0);
    }

    // ------------------------------------------- what the user can see

    /// Charts and the Editor share a tab stack, and the agent just wrote a
    /// script: the Editor is in front, and is the panel last asked for.
    fn charts_behind(name: &str) -> Driver {
        let mut d = plain(name, &[Piece::Charts, AGENT]);
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("glance.pine"), STRAT).unwrap();
        ok(
            &mut d,
            json!({"action": "add", "panel": "editor", "where": "tab", "beside": "charts"}),
        );
        let (went, t) = call(&mut d, "open_in_editor", json!({"file": "glance.pine"}));
        assert!(went, "{t}");
        settle(&mut d, 20);
        d.wait(|a| !a.chart.bars.is_empty());
        assert!(d.app.desk_tree().unwrap().in_front(EDITOR));
        d
    }

    /// Asking for Charts brings its tab forward, and it stays there.
    #[test]
    fn it_brings_the_charts_out_from_behind_the_editor() {
        let mut d = charts_behind("desk-agent-behind");
        ok(&mut d, json!({"action": "unfold", "panel": "charts"}));
        assert!(
            d.app.desk_tree().unwrap().in_front(Piece::Charts),
            "the charts are in front"
        );
        ok(&mut d, json!({"action": "unfold", "panel": "editor"}));
        assert!(d.app.desk_tree().unwrap().in_front(EDITOR));
        ok(&mut d, json!({"action": "maximize", "panel": "charts"}));
        assert_eq!(d.app.desks.max, Some(Piece::Charts));
        assert!(
            d.app.desk_tree().unwrap().in_front(Piece::Charts),
            "and with the whole desk"
        );
        assert_eq!(d.app.panics, 0);
    }

    // ----------------------------------------------- issue #169, 6 and 12

    /// "Layout 1" on two desks: deleting it on one leaves the other's alone.
    #[test]
    fn a_layout_of_the_same_name_on_another_desk_is_left_alone() {
        let mut d = plain("desk-agent-layouts", &[Piece::Charts]);
        let mine = d.app.desks.current;
        d.app.switch_desk(0);
        d.app.rename_layout("Layout 1");
        let here = d.app.layout_id;
        d.app.copy_layout();
        d.app.switch_desk(mine);
        d.app.save_as_layout(Some("Layout 1"));
        let there = d.app.layout_id;
        d.app.new_layout();
        d.app.modal = None;
        d.app.switch_desk(0);
        settle(&mut d, 3);
        let (went, t) = call(
            &mut d,
            "layouts",
            json!({"action": "delete", "name": "Layout 1", "confirm": true}),
        );
        let left = |d: &Driver, id: i64| d.app.store.layout_json(id).unwrap().is_some();
        assert!(left(&d, there), "the other desk's was deleted: {t}");
        assert!(went && !left(&d, here), "{t}");
        // Named, another desk's is neither deleted, renamed nor opened here.
        for a in [
            json!({"action": "delete", "name": "Layout 1", "confirm": true}),
            json!({"action": "rename", "name": "Layout 1", "new_name": "Mixed up"}),
            json!({"action": "open", "name": "Layout 1"}),
        ] {
            let (went, t) = call(&mut d, "layouts", a);
            assert!(!went && t.contains("Mine"), "{t}");
        }
        assert!(left(&d, there) && d.app.layout_id != there);
        assert_eq!(d.app.panics, 0);
    }

    /// A layout a workspace of another desk has open isn't deleted, also when
    /// that desk wasn't shown in this run.
    #[test]
    fn a_layout_open_on_another_desk_isnt_deleted() {
        let mut d = plain("desk-agent-layout-open", &[Piece::Charts]);
        d.app.switch_desk(0);
        d.app.rename_layout("Both");
        let both = d.app.layout_id;
        // (Opened on another desk by an agent, as it could until 0.4.1.)
        d.app.switch_desk(1);
        d.app.open_layout_here(both);
        d.app.save_rows(true);
        d.app.switch_desk(0);
        d.app.copy_layout();
        let mut d = again(&mut d);
        assert_eq!(d.app.desks.current, 0);
        let (went, t) = call(
            &mut d,
            "layouts",
            json!({"action": "delete", "name": "Both", "confirm": true}),
        );
        assert!(!went, "{t}");
        assert!(d.app.store.layout_json(both).unwrap().is_some());
        d.app.switch_desk(1);
        assert_eq!(d.app.layout_id, both, "its workspace still has it");
        assert_eq!(d.app.panics, 0);
    }

    /// A deleted layout's number goes to the next one made: a workspace that
    /// was closed on the old one doesn't come back onto the new one.
    #[test]
    fn a_closed_workspace_doesnt_save_over_a_newer_layout() {
        let mut d = Driver::new("desk-agent-layout-reused");
        d.app.save_layout_now();
        d.app
            .open_in_new_workspace(opentern_core::starter_watchlist().remove(1));
        d.app.save_as_layout(Some("Old"));
        let old = d.app.layout_id;
        d.app.close_workspace(1);
        let (went, t) = call(
            &mut d,
            "layouts",
            json!({"action": "delete", "name": "Old", "confirm": true}),
        );
        assert!(went, "{t}");
        d.app.save_as_layout(Some("New"));
        assert_eq!(d.app.layout_id, old, "the same number");
        let was = d.app.store.layout_json(old).unwrap();
        d.app.reopen_workspace();
        d.app.save_layout_now();
        assert_eq!(d.app.store.layout_json(old).unwrap(), was, "New is as it was saved");
        let names: Vec<_> = d.app.store.layouts().iter().map(|l| l.name.clone()).collect();
        assert!(names.contains(&"New".to_string()) && !names.contains(&"Old".to_string()));
        assert_eq!(d.app.panics, 0);
    }

    /// `delete` answers with what happened: a desk whose charts can't be
    /// saved stays, and one deleted from a window is gone by then.
    #[test]
    fn deleting_a_desk_says_what_became_of_it() {
        let mut d = plain("desk-agent-delete", &[Piece::Charts]);
        d.app.save_as_layout(Some("Kept"));
        d.app.set_interval(opentern_core::Timeframe::parse("4h").unwrap());
        break_table(&d, "layouts");
        let (went, t) = call(
            &mut d,
            "desk",
            json!({"action": "delete", "desk": "Mine", "confirm": true}),
        );
        assert_eq!(d.app.desks.list.len(), 2, "it can't be saved, so it stays");
        assert!(!went, "it's still there, but: {t}");
        mend(&d, "layouts");
        d.app.retry_saves(true);

        d.app.add_desk("Other", Node::one(Piece::Charts));
        let k = d.app.desks.current;
        d.app.open_desk_window(k);
        settle(&mut d, 3);
        let a = json!({"action": "delete", "desk": "Mine", "confirm": true});
        let r = d.app.with_window(0, |x| x.claude_tool(1, "r", &json!(1), "desk", &a));
        let said = r.is_some();
        let there = d.app.desks.list.iter().any(|x| x.title() == "Mine");
        assert!(!(said && there), "said it's gone before it was: {r:?}");
        d.wait(|a| !a.desks.list.iter().any(|x| x.title() == "Mine"));
        if !said {
            d.wait(|a| !a.claude.answers.is_empty());
        }
        assert_eq!(d.app.panics, 0);
    }

    // -------------------------------------------- pictures of the charts

    fn picture(d: &mut Driver, a: Value) -> (Value, String) {
        let n = d.app.claude.answers.len();
        assert!(d.app.claude_tool(1, "r", &json!(1), "snapshot", &a).is_none());
        d.wait(|a| a.claude.answers.len() > n);
        let r = d.app.claude.answers[n].clone();
        let t = r["content"].as_array().unwrap().last().unwrap()["text"]
            .as_str()
            .unwrap();
        (r.clone(), t.to_string())
    }

    /// A picture is of the charts whatever has their place, says when the
    /// user can't see them, and moves nothing on the desk.
    #[test]
    fn a_picture_is_of_the_charts_whatever_covers_them() {
        let mut d = charts_behind("desk-agent-picture");
        let ticker = d.app.chart.symbol.id.clone();
        let look = |d: &mut Driver, why: &str| {
            let was = (
                d.app.desk_tree().cloned(),
                d.app.desks.max,
                d.app.layout.tab,
                d.app.settings.is_some(),
            );
            let (grid, glance) = (d.app.grid_rect, d.app.desks.glance);
            let (r, t) = picture(d, json!({}));
            assert_eq!(r["content"][0]["type"], "image", "{t}");
            assert!(t.contains(&ticker) && t.contains("Mine"), "{t}");
            match why {
                "" => assert!(!t.contains("can't see"), "{t}"),
                _ => assert!(t.contains(why), "{why}: {t}"),
            }
            settle(d, 5);
            let now = (
                d.app.desk_tree().cloned(),
                d.app.desks.max,
                d.app.layout.tab,
                d.app.settings.is_some(),
            );
            assert!(was == now, "nothing moved ({why})");
            assert_eq!((grid, glance), (d.app.grid_rect, d.app.desks.glance));
            assert!(!d.app.desks.beneath && d.app.shot.is_none() && d.app.snap.is_none());
        };
        look(&mut d, "a tab behind Editor");
        let ctx = d.ctx.clone();
        assert!(!d.app.chart_in_sight(&ctx), "still behind it");
        ok(&mut d, json!({"action": "unfold", "panel": "charts"}));
        look(&mut d, "");
        ok(&mut d, json!({"action": "fold", "panel": "charts"}));
        settle(&mut d, 40);
        look(&mut d, "collapsed");
        ok(&mut d, json!({"action": "maximize", "panel": "agent"}));
        settle(&mut d, 40);
        look(&mut d, "has the whole desk");
        ok(&mut d, json!({"action": "restore"}));
        d.app.open_settings(crate::settings::Cat::General);
        settle(&mut d, 5);
        look(&mut d, "Settings is open over it");
        d.app.settings = None;
        d.app.set_overview(true);
        settle(&mut d, 5);
        look(&mut d, "the market overview is open over it");
        d.app.set_overview(false);
        ok(&mut d, json!({"action": "remove", "panel": "charts"}));
        settle(&mut d, 40);
        look(&mut d, "isn't on the desk");

        // The desk itself is as the user sees it; a file is one once it's there.
        let (_, t) = picture(&mut d, json!({"of": "desk"}));
        assert!(t.contains("the desk \"Mine\" as the user sees it"), "{t}");
        let (_, t) = picture(&mut d, json!({"to": "file"}));
        let file = t.split("It's ").nth(1).unwrap_or_default().trim_end_matches('.');
        assert!(std::path::Path::new(file).is_file(), "{t}");
        assert_eq!(d.app.panics, 0);
    }

    /// A chart in a window of its own is the one in the picture.
    #[test]
    fn a_picture_of_a_chart_in_its_own_window() {
        let mut d = Driver::new("desk-agent-picture-window");
        d.wait(|a| !a.chart.bars.is_empty());
        d.app.open_chart_window();
        d.app.activate(1);
        settle(&mut d, 5);
        assert!(d.app.active_in_window());
        let (r, t) = picture(&mut d, json!({}));
        assert_eq!(r["content"][0]["type"], "image", "{t}");
        assert_eq!(d.app.panics, 0);
    }

    // --------------------------------------------------- the chart pops out

    /// On a desk without charts, a script gets one over it: the agent works
    /// on it as on any other and puts it away; the desk stays as it was.
    #[test]
    fn it_pops_a_chart_out_over_a_desk_without_one() {
        let mut d = with_script("desk-agent-pop", &[EDITOR]);
        d.app.claude.at_work(true);
        let tree = d.app.desk_tree().cloned();
        let ctx = d.ctx.clone();
        let (went, t) = call(&mut d, "add_script_to_chart", json!({"file": "glance.pine"}));
        assert!(went && t.contains("open over the desk \"Mine\""), "{t}");
        settle(&mut d, 60);
        assert!(d.app.glancing() && d.app.chart_in_sight(&ctx));
        d.wait(|a| !a.chart.bars.is_empty());
        let (went, t) = call(&mut d, "add_indicator", json!({"id": "rsi"}));
        assert!(went && !t.contains("open over"), "said once: {t}");
        let (_, t) = picture(&mut d, json!({}));
        assert!(!t.contains("can't see"), "{t}");
        assert!(d.app.desk_context().contains("A chart is open over it"));
        let t = ok(&mut d, json!({"action": "fold", "panel": "charts"}));
        assert!(t.contains("away"), "{t}");
        settle(&mut d, 60);
        assert!(!d.app.glancing() && !d.app.chart_in_sight(&ctx));
        fails(&mut d, json!({"action": "fold", "panel": "charts"}));
        // Asked for by itself.
        ok(&mut d, json!({"action": "unfold", "panel": "charts"}));
        settle(&mut d, 60);
        assert!(d.app.glancing() && d.app.chart_in_sight(&ctx));
        assert_eq!(d.app.desk_tree().cloned(), tree, "the desk stays as it was");
        // Another panel the desk doesn't have goes the same way.
        ok(&mut d, json!({"action": "unfold", "panel": "watchlist"}));
        assert_eq!(d.app.layout.widget, Some(Widget::Watchlist));
        ok(&mut d, json!({"action": "fold", "panel": "watchlist"}));
        assert_eq!(d.app.layout.widget, None);
        assert_eq!(d.app.desk_tree().cloned(), tree);
        assert_eq!(d.app.panics, 0);
    }

    // --------------------------------------------------- the Editor's tabs

    #[test]
    fn it_works_the_editors_tabs() {
        let mut d = with_script("desk-agent-tabs", &[EDITOR, AGENT]);
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for f in ["a.csv", "b.csv", "sub/c.csv", "note.md"] {
            std::fs::write(dir.join(f), "x,y\n1,2\n").unwrap();
        }
        let editor = |d: &mut Driver, a: Value| call(d, "editor", a);
        for f in ["a.csv", "b.csv", "sub/c.csv", "note.md"] {
            let (went, t) = editor(&mut d, json!({"action": "open", "file": f}));
            assert!(went, "{t}");
        }
        assert!(!editor(&mut d, json!({"action": "open", "file": "gone.csv"})).0);
        let tabs = |d: &Driver| d.app.editor.docs.iter().map(|x| x.key.clone()).collect::<Vec<_>>();
        assert_eq!(tabs(&d), ["glance.pine", "a.csv", "b.csv", "sub/c.csv", "note.md"]);
        d.app.editor.docs[4].text.push_str("mine\n");
        let (_, t) = editor(&mut d, json!({"action": "list"}));
        let v: Value = serde_json::from_str(&t).unwrap();
        assert_eq!(
            v["tabs"][4],
            json!({"file": "note.md", "in_front": true, "unsaved": true})
        );

        let (went, t) = editor(&mut d, json!({"action": "switch", "file": "c.csv"}));
        assert!(went, "by its name: {t}");
        assert_eq!(d.app.editor.doc().unwrap().key, "sub/c.csv");
        // A wrong name among them: nothing closes.
        let (went, t) = editor(&mut d, json!({"action": "close", "files": ["a.csv", "nope.csv"]}));
        assert!(!went && t.contains("Nothing was closed"), "{t}");
        let (went, t) = editor(
            &mut d,
            json!({"action": "close", "files": ["a.csv", "b.csv", "note.md"]}),
        );
        assert!(
            went && t.contains("Closed a.csv, b.csv") && t.contains("unsaved changes: note.md"),
            "{t}"
        );
        assert_eq!(tabs(&d), ["glance.pine", "sub/c.csv", "note.md"]);
        assert_eq!(
            d.app.editor.doc().unwrap().key,
            "sub/c.csv",
            "the front one stays in front"
        );
        assert!(dir.join("a.csv").is_file(), "the file stays");
        let (went, t) = editor(&mut d, json!({"action": "close", "file": "note.md"}));
        assert!(!went && t.contains("Ask the user"), "{t}");
        let (went, t) = editor(&mut d, json!({"action": "close", "file": "note.md", "unsaved": "save"}));
        assert!(went, "{t}");
        assert!(
            std::fs::read_to_string(dir.join("note.md"))
                .unwrap()
                .ends_with("mine\n")
        );
        d.app.editor.docs[0].text.push_str("// no\n");
        let (went, t) = editor(&mut d, json!({"action": "close", "files": "all", "unsaved": "discard"}));
        assert!(went && tabs(&d).is_empty(), "{t}");
        assert_eq!(std::fs::read_to_string(dir.join("glance.pine")).unwrap(), STRAT);
        assert_eq!(d.app.panics, 0);
    }

    // ------------------------------------------------ nothing in the way

    /// Its own work doesn't take what the user looks at away from them: not
    /// the charts whose stack it shares, nor a panel over the whole desk.
    #[test]
    fn its_work_doesnt_cover_the_charts() {
        let screener = Piece::Tab(Tab::Screener);
        let mut d = charts_behind("desk-agent-way");
        ok(
            &mut d,
            json!({"action": "add", "panel": "screener", "where": "tab", "beside": "charts"}),
        );
        ok(&mut d, json!({"action": "unfold", "panel": "charts"}));
        let (went, t) = call(&mut d, "screener", json!({"action": "run"}));
        settle(&mut d, 10);
        assert!(
            went && t.contains("in the background") && t.contains("a tab behind Charts"),
            "{t}"
        );
        assert!(d.app.desk_tree().unwrap().in_front(Piece::Charts));
        d.app.toggle_whole(AGENT);
        settle(&mut d, 5);
        call(&mut d, "screener", json!({"action": "run"}));
        settle(&mut d, 10);
        assert_eq!(d.app.desks.max, Some(AGENT));
        // Asked to show it, it does.
        let (went, t) = call(&mut d, "open_panel", json!({"tab": "screener"}));
        assert!(went && t.contains("in front"), "{t}");
        settle(&mut d, 10);
        assert!(d.app.desks.max.is_none() && d.app.desk_tree().unwrap().in_front(screener));
        assert_eq!(d.app.panics, 0);
    }

    /// `open_panel` on a desk of the user's own says what it did there.
    #[test]
    fn panels_open_on_a_desk_of_ones_own() {
        let mut d = plain("desk-agent-open", &[Piece::Charts, WATCH, EDITOR]);
        let open = |d: &mut Driver, a: Value| {
            let r = call(d, "open_panel", a);
            settle(d, 10);
            r.1
        };
        let tree = d.app.desk_tree().cloned();
        let t = open(&mut d, json!({"tab": "screener"}));
        assert!(t.contains("over the desk"), "{t}");
        assert_eq!(d.app.layout.tab, Some(Tab::Screener));
        let t = open(&mut d, json!({"tab": "none"}));
        assert!(t.contains("Screener is away") && d.app.layout.tab.is_none(), "{t}");
        assert_eq!(d.app.desk_tree().cloned(), tree);
        let t = open(&mut d, json!({"tab": "none"}));
        assert!(t.contains("its own panels stay"), "{t}");
        ok(&mut d, json!({"action": "fold", "panel": "watchlist"}));
        let t = open(&mut d, json!({"side": "watchlist"}));
        assert!(
            t.contains("in front") && !d.app.desk_tree().unwrap().is_folded(WATCH),
            "{t}"
        );
        open(&mut d, json!({"tab": "editor", "size": "max"}));
        assert_eq!(d.app.desks.max, Some(EDITOR));
        assert_eq!(d.app.panics, 0);
    }

    // ----------------------------------------------- other desks, windows

    /// The user goes to another desk while the agent works: what it would
    /// have done to the chart isn't done to the one they went to.
    #[test]
    fn it_stops_when_the_user_goes_to_another_desk() {
        let mut d = plain("desk-agent-gone", &[Piece::Charts]);
        d.app.claude.at_work(true);
        d.wait(|a| !a.chart.bars.is_empty());
        d.app.chat_goes_here(1);
        let (went, t) = call(&mut d, "add_indicator", json!({"id": "rsi"}));
        assert!(went, "{t}");
        // Its own changes aren't the user going anywhere.
        let (went, t) = call(&mut d, "set_timeframe", json!({"timeframe": "4h"}));
        assert!(went, "{t}");
        settle(&mut d, 5);
        d.app.switch_desk(0);
        d.wait(|a| !a.chart.bars.is_empty());
        let had = d.app.chart.studies.len();
        let (went, t) = call(&mut d, "add_indicator", json!({"id": "ema"}));
        assert!(!went && t.contains("the user went from") && t.contains("Mine"), "{t}");
        assert_eq!(d.app.chart.studies.len(), had);
        // Called again, it's meant.
        let (went, t) = call(&mut d, "add_indicator", json!({"id": "ema"}));
        assert!(went, "{t}");
        // A read goes ahead, and says where it is.
        d.app.switch_desk(1);
        let (went, t) = call(&mut d, "get_chart", json!({}));
        assert!(went && t.contains("The user went somewhere else"), "{t}");
        assert_eq!(d.app.panics, 0);
    }

    /// The tools stay in the window the message came from, and `desk` reaches
    /// a desk in another one.
    #[test]
    fn its_tools_keep_to_their_window() {
        let mut d = plain("desk-agent-windows", &[Piece::Charts, WATCH]);
        d.app.claude.at_work(true);
        d.app.switch_desk(0);
        d.app.open_desk_window(1);
        settle(&mut d, 5);
        let who = d.app.with_window(0, |a| a.desks.who);
        // Written to in the window; the user clicks in the main one.
        d.app.in_window(who, |a| a.chat_goes_here(1));
        assert_eq!(d.app.chat_window(1), who);
        // From the main one, the other desk's panels.
        ok(&mut d, json!({"action": "fold", "panel": "watchlist", "desk": "Mine"}));
        assert!(d.app.desks.list[1].tree.as_ref().unwrap().is_folded(WATCH));
        ok(
            &mut d,
            json!({"action": "unfold", "panel": "watchlist", "desk": "Mine"}),
        );
        assert!(!d.app.desks.list[1].tree.as_ref().unwrap().is_folded(WATCH));
        // One that isn't on screen can't show anything.
        d.app.add_desk("Third", Node::one(Piece::Charts));
        d.app.switch_desk(0);
        let t = fails(&mut d, json!({"action": "unfold", "panel": "charts", "desk": "Third"}));
        assert!(t.contains("isn't on screen"), "{t}");
        // Gone to the desk in the window, the chat's tools are there too.
        d.app.chat_goes_here(1);
        ok(&mut d, json!({"action": "switch", "desk": "Mine"}));
        assert_eq!(d.app.chat_window(1), who);
        // The window closed: back to the one there is.
        assert!(d.app.close_window(0));
        assert_eq!(d.app.chat_window(1), None);
        assert_eq!(d.app.panics, 0);
    }

    /// The user clicks another window, or goes to another workspace, while the
    /// agent types into a file: it's never left half typed.
    #[test]
    fn a_file_isnt_left_half_typed() {
        for (k, window) in [true, false].into_iter().enumerate() {
            let mut d = plain(&format!("desk-agent-typing-{k}"), &[Piece::Charts]);
            d.app.switch_desk(0);
            if window {
                d.app.open_desk_window(1);
            } else {
                // Another workspace, with a file of its own open.
                let sym = opentern_core::starter_watchlist().remove(1);
                d.app.open_in_new_workspace(sym);
                std::fs::create_dir_all(d.app.scripts_dir()).unwrap();
                std::fs::write(d.app.scripts_dir().join("m.md"), "m").unwrap();
                d.app.open_in_editor("m.md");
                d.app.switch_workspace(0);
            }
            settle(&mut d, 5);
            d.app.agent_anim = true;
            let path = d.app.scripts_dir().join("n.md");
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            d.app.typing_call(0, "t", "Write", &json!({"file_path": path}));
            let whole = "a longer line of text\n".repeat(200);
            std::fs::write(&path, &whole).unwrap();
            d.app.typing_answer(0, "t", false);
            settle(&mut d, 4);
            assert!(d.app.typing.now.is_some());
            assert!(d.app.editor.doc().unwrap().dirty(), "under way");
            if window {
                let who = d.app.with_window(0, |a| a.desks.who);
                d.app.desks.front = who;
                settle(&mut d, 400);
            } else {
                d.app.switch_workspace(1);
                settle(&mut d, 5);
                assert_eq!(d.app.editor.unsaved_aside(), 0);
                d.app.switch_workspace(0);
                settle(&mut d, 5);
            }
            assert!(d.app.typing.now.is_none(), "window: {window}");
            let doc = d.app.editor.docs.iter().find(|x| x.key == "n.md").expect("its tab");
            assert!(doc.text == whole && !doc.dirty(), "window: {window}");
            assert_eq!(d.app.panics, 0);
        }
    }

    #[test]
    fn a_desks_name_is_its_own() {
        let mut d = plain("desk-agent-names", &[Piece::Charts]);
        ok(&mut d, json!({"action": "duplicate", "name": "Copy"}));
        fails(&mut d, json!({"action": "duplicate", "desk": "Mine", "name": "copy"}));
        fails(&mut d, json!({"action": "rename", "desk": "Copy", "name": "Mine"}));
        ok(&mut d, json!({"action": "rename", "desk": "Copy", "name": "Second"}));
        ok(&mut d, json!({"action": "window", "desk": "Mine"}));
        assert_eq!(d.app.desks.list.len(), 3);
        assert_eq!(d.app.panics, 0);
    }
}

const STRAT: &str = "//@version=6\nstrategy(\"Glance\", overlay = true)\nif bar_index % 20 == 0\n    strategy.entry(\"L\", strategy.long)\nif bar_index % 20 == 10\n    strategy.close(\"L\")\nplot(close)\n";

/// A desk with these and `glance.pine` open in the Editor.
fn with_script(name: &str, all: &[Piece]) -> Driver {
    let mut d = plain(name, all);
    let dir = d.app.scripts_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("glance.pine"), STRAT).unwrap();
    d.app.open_in_editor("glance.pine");
    settle(&mut d, 20);
    d
}

fn press(d: &mut Driver, icon: &str, text: &str) {
    let all = d.text_rects(&format!("{icon}  {text}"));
    let at = all.first().unwrap_or_else(|| panic!("no {text}")).center();
    d.click(at);
    settle(d, 60);
}

/// Run on a desk without charts: the chart comes up over it with the
/// script on it, goes away again, and can be put on the desk.
#[test]
fn a_script_run_without_charts_shows_the_chart_over_the_desk() {
    use crate::icons::ph;
    let mut d = with_script("desk-glance", &[EDITOR]);
    assert!(!d.app.glancing());
    d.app.run_script();
    settle(&mut d, 60);
    d.wait(|a| a.scripts.iter().any(|r| r.uid.is_some()) && !a.chart.bars.is_empty());
    assert!(d.app.glancing() && !d.app.desk_has_charts());
    assert!(d.app.grid_rect.width() > 300.0 && d.app.grid_rect.right() > d.screen.x - 20.0);
    // The Editor stays in sight beside it.
    assert!(d.app.grid_rect.left() > 200.0);
    // Put away, the next run brings it back.
    d.key(Key::Escape, Modifiers::NONE);
    settle(&mut d, 60);
    assert!(!d.app.glancing());
    d.app.run_script();
    settle(&mut d, 60);
    assert!(d.app.glancing());
    press(&mut d, ph::PLUS, "Add to desk");
    assert!(d.app.desk_has_charts() && !d.app.glancing());
    assert_eq!(d.app.scripts.len(), 1, "the same chart, the script on it");
    // A script that doesn't work has nothing to show.
    let mut d = with_script("desk-glance-broken", &[EDITOR]);
    std::fs::write(
        d.app.scripts_dir().join("bad.pine"),
        "//@version=6\nindicator(\"x\")\nplot(\n",
    )
    .unwrap();
    d.app.open_in_editor("bad.pine");
    settle(&mut d, 5);
    d.app.run_script();
    settle(&mut d, 20);
    assert!(!d.app.glancing());
    assert_eq!(d.app.panics, 0);
}

/// Its strip has room for its buttons in every language, however narrow.
#[test]
fn the_chart_over_a_desk_fits_its_buttons() {
    use crate::i18n::Lang;
    for lang in ["en", "de", "fr", "ru", "hi"] {
        let mut d = plain(&format!("desk-glance-{lang}"), &[EDITOR]);
        crate::i18n::set(Lang::from_code(lang).unwrap());
        d.screen = vec2(1000.0, 640.0);
        for share in [0.01, 0.35, 0.55, 0.9] {
            d.app.layout.glance_w = share;
            d.app.glance_at_chart();
            settle(&mut d, 60);
            let r = d.app.grid_rect;
            assert!(r.width() >= 300.0 && r.right() < 1000.0 && r.bottom() < 640.0, "{r:?}");
            let strip = egui::Rect::from_x_y_ranges(r.x_range(), r.top() - super::DRAWER_H..=r.top() - 1.0);
            let on = |x: &egui::Rect| x.width() > 0.0 && x.width() < 600.0 && strip.contains(x.center());
            let mut all: Vec<_> = (d.inked().into_iter())
                // (What the desk's own tiles draw is behind it.)
                .filter(|(_, x, clip)| on(x) && clip.width() > 900.0)
                .collect();
            all.retain(|(s, _, _)| !s.is_empty());
            all.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
            assert_eq!(all.len(), 2, "{lang} {share}: {all:?}");
            for two in all.windows(2) {
                assert!(two[0].1.right() + 4.0 < two[1].1.left(), "{lang} {share}: {two:?}");
            }
        }
        crate::i18n::set(Lang::from_code("en").unwrap());
        assert_eq!(d.app.panics, 0);
    }
}

/// Where the heatmap has a tile that isn't the chart's symbol.
fn other_tile(d: &mut Driver) -> (String, Pos2) {
    d.wait(|a| !a.overview.drawn.borrow().tiles.is_empty());
    settle(d, 5);
    let tiles = d.app.overview.drawn.borrow().tiles.clone();
    let on = d.app.chart.symbol.id.clone();
    let (id, r) = tiles.into_iter().find(|(id, _)| *id != on).unwrap();
    (id, r.center())
}

/// A click that opens a symbol's chart shows it over a desk without one,
/// also when it's the symbol the chart had already.
#[test]
fn a_click_shows_the_chart_over_a_desk_without_one() {
    let mut d = plain("desk-click", &[Piece::Overview, WATCH]);
    let (id, at) = other_tile(&mut d);
    for _ in 0..2 {
        d.click(at);
        settle(&mut d, 60);
        assert!(d.app.glancing() && d.app.chart.symbol.id == id);
        d.wait(|a| !a.chart.bars.is_empty());
        assert!(d.app.grid_rect.width() > 300.0);
        d.key(Key::Escape, Modifiers::NONE);
        settle(&mut d, 60);
        assert!(!d.app.glancing());
    }
    // A watchlist's row too, twice over.
    let row = d.app.watchlists[d.app.active_list].items.iter().find_map(|i| match i {
        crate::watchlists::Item::Symbol(s) => Some(s.clone()),
        _ => None,
    });
    let s = row.unwrap();
    for _ in 0..2 {
        let list = tile(&d, WATCH);
        let all = d.text_rects(s.ticker());
        let r = all.into_iter().find(|r| list.contains(r.center())).expect("its row");
        d.click(r.center());
        settle(&mut d, 60);
        assert!(d.app.glancing() && d.app.chart.symbol.id == s.id);
        d.key(Key::Escape, Modifiers::NONE);
        settle(&mut d, 60);
    }
    // So does an alert's, an indicator and a trade.
    d.app.open_alert_chart(0, &s.id);
    assert!(d.app.glancing());
    d.app.desks.glance = false;
    let m = &opentern_series::builtins::all()[0];
    crate::dialogs::add_entry(&mut d.app, crate::dialogs::Entry::Builtin(m));
    assert!(d.app.glancing());
    assert_eq!(d.app.panics, 0);
}

/// With the order flow there, picking from a list changes what it's on and
/// nothing covers it; Open chart still opens the chart.
#[test]
fn a_symbol_picked_for_the_order_flow_covers_nothing() {
    let dom = Piece::Widget(Widget::Dom);
    let mut d = plain("desk-pick-dom", &[WATCH]);
    let both = vec![(0.5, Node::one(dom)), (0.5, Node::one(WATCH))];
    d.app.add_desk("Orders", Node::split(true, both));
    settle(&mut d, 30);
    let all = opentern_core::starter_watchlist();
    let other: Vec<_> = all.into_iter().filter(|s| s.id != d.app.chart.symbol.id).collect();
    d.app.pick_symbol(other[0].clone());
    settle(&mut d, 5);
    assert!(!d.app.glancing() && d.app.chart.symbol.id == other[0].id);
    d.app.open_on_chart(other[1].clone());
    settle(&mut d, 5);
    assert!(d.app.glancing() && d.app.chart.symbol.id == other[1].id);
    assert_eq!(d.app.panics, 0);
}

/// A chart behind another tab, folded, under a panel that fills the window
/// or under Settings comes out.
#[test]
fn a_click_brings_the_chart_out_from_behind() {
    let screener = Piece::Tab(Tab::Screener);
    let mut d = plain("desk-behind", &[Piece::Charts, WATCH]);
    let k = d.app.desks.current;
    let tree = d.app.desks.list[k].tree.as_mut().unwrap();
    let at = tree.path_of(Piece::Charts).unwrap();
    let into = super::tree::Place::Into(at, super::tree::LAST);
    tree.place(Node::one(Piece::Overview), &into);
    tree.bring(Piece::Overview);
    settle(&mut d, 30);
    let front = |d: &Driver| d.app.desk_tree().unwrap().in_front(Piece::Charts);
    assert!(!front(&d));
    let (id, at) = other_tile(&mut d);
    d.click(at);
    settle(&mut d, 30);
    assert!(front(&d) && d.app.chart.symbol.id == id, "in front of the overview");
    d.app.desks.list[k].tree.as_mut().unwrap().fold(Piece::Charts, true);
    d.app.show_chart();
    assert!(front(&d), "unfolded");
    d.app.toggle_whole(WATCH);
    settle(&mut d, 10);
    d.app.show_chart();
    settle(&mut d, 10);
    assert_eq!(d.app.desks.max, None);

    // The main desk: the Screener filling the window, then Settings.
    d.app.switch_desk(0);
    d.app.layout.tab = Some(Tab::Screener);
    settle(&mut d, 20);
    d.app.toggle_whole(screener);
    settle(&mut d, 20);
    assert_eq!(d.app.desks.max, Some(screener));
    d.app.open_on_chart(opentern_core::starter_watchlist().remove(1));
    settle(&mut d, 20);
    assert!(d.app.desks.max.is_none() && d.app.layout.tab == Some(Tab::Screener));
    d.app.open_settings(crate::settings::Cat::General);
    settle(&mut d, 5);
    let on = d.app.chart.symbol.id.clone();
    d.app.open_alert_chart(0, &on);
    settle(&mut d, 5);
    assert!(d.app.settings.is_none());
    assert_eq!(d.app.panics, 0);
}

/// Undo leaves a chart nobody can see alone.
#[test]
fn a_chart_out_of_sight_is_left_alone() {
    // (A watchlist would take Ctrl+Z for itself.)
    let mut d = plain("desk-unseen", &[Piece::Widget(Widget::Hotlists)]);
    d.app.chart.push_undo();
    let undone = |d: &Driver| d.app.chart.can_redo();
    let ctx = d.ctx.clone();
    assert!(!d.app.chart_in_sight(&ctx));
    d.key(Key::Z, Modifiers::COMMAND);
    settle(&mut d, 2);
    assert!(!undone(&d), "not out of sight");
    d.app.show_chart();
    settle(&mut d, 60);
    assert!(d.app.chart_in_sight(&ctx));
    d.key(Key::Z, Modifiers::COMMAND);
    settle(&mut d, 2);
    assert!(undone(&d));
    assert_eq!(d.app.panics, 0);
}

/// The chart toolbar and the date ranges are part of the charts' panel.
mod bars {
    use super::*;
    use crate::desk::tree::{LAST, Place, Side};

    const BARS: [Piece; 2] = [Piece::ChartBar, Piece::RangeBar];

    fn told(d: &mut Driver, p: Piece) -> bool {
        let what = match p {
            Piece::RangeBar => "Add a chart to have the date ranges",
            _ => "Add a chart to have the chart toolbar",
        };
        d.texts().iter().any(|t| t == what)
    }

    fn has(all: &[Piece]) -> [bool; 2] {
        BARS.map(|b| all.contains(&b))
    }

    #[test]
    fn a_desk_without_charts_takes_neither_and_says_why() {
        for (k, bar) in BARS.into_iter().enumerate() {
            // Making a desk: a click in the tray, and a drag from it.
            let mut d = blank(&format!("bars-tray-{k}"));
            pull(&mut d, WATCH, 0.5, 0.5);
            let at = chip(&mut d, bar);
            d.click(at);
            settle(&mut d, 3);
            assert_eq!(built(&d), [WATCH]);
            assert!(told(&mut d, bar), "{bar:?}: a click");
            let mut d = blank(&format!("bars-drag-{k}"));
            pull(&mut d, bar, 0.5, 0.1);
            assert!(built(&d).is_empty());
            assert!(told(&mut d, bar), "{bar:?}: a drag");
            // And nothing to undo.
            pull(&mut d, WATCH, 0.5, 0.5);
            d.key(Key::Z, Modifiers::COMMAND);
            settle(&mut d, 5);
            assert!(built(&d).is_empty());

            // On a desk in use, from the Panels menu.
            let mut d = plain(&format!("bars-menu-{k}"), &[WATCH]);
            let was = d.app.desk_tree().cloned();
            d.app.open_missing(bar);
            d.app.open_missing(bar);
            settle(&mut d, 3);
            assert_eq!(d.app.desk_tree().cloned(), was);
            let said = d.texts().iter().filter(|t| t.starts_with("Add a chart")).count();
            assert!(told(&mut d, bar) && said == 1, "{bar:?}: {said} cards");
        }
    }

    #[test]
    fn they_come_and_go_with_the_charts() {
        let mut d = blank("bars-with");
        pull(&mut d, WATCH, 0.5, 0.5);
        let at = chip(&mut d, Piece::Charts);
        d.click(at);
        settle(&mut d, 30);
        assert_eq!(has(&built(&d)), [true, true], "with the charts");
        // Without one of them, which stays off whatever else is done.
        let at = chip(&mut d, Piece::RangeBar);
        d.click(at);
        settle(&mut d, 30);
        assert_eq!(has(&built(&d)), [true, false]);
        pull(&mut d, EDITOR, 0.5, 0.95);
        assert_eq!(has(&built(&d)), [true, false], "a panel added");
        let whole = built(&d);
        // The charts moved: with what they had.
        let r = tile_in(&d, Piece::Charts);
        let floor = wall(&d);
        d.drag(r.center(), pos2(floor.right() - 4.0, floor.center().y));
        settle(&mut d, 40);
        assert_eq!(has(&built(&d)), [true, false], "moved");
        assert_eq!(built(&d).len(), whole.len());
        // Off the desk: the bar too, and one undo has both back.
        let before = built(&d);
        let at = chip(&mut d, Piece::Charts);
        d.click(at);
        settle(&mut d, 30);
        assert!(!built(&d).contains(&Piece::Charts) && has(&built(&d)) == [false, false]);
        d.key(Key::Z, Modifiers::COMMAND);
        settle(&mut d, 5);
        assert_eq!(built(&d), before);
        // The same by dragging them off.
        let r = tile_in(&d, Piece::Charts);
        d.drag(r.center(), pos2(d.screen.x / 2.0, d.screen.y - 6.0));
        settle(&mut d, 30);
        assert!(!built(&d).contains(&Piece::Charts) && has(&built(&d)) == [false, false]);
        d.key(Key::Z, Modifiers::COMMAND);
        settle(&mut d, 5);
        assert_eq!(built(&d), before);
        assert_eq!(d.app.panics, 0);
    }

    /// Where `p` is in the desk being made.
    fn tile_in(d: &Driver, p: Piece) -> Rect {
        let b = d.app.desks.build.as_ref().unwrap();
        b.shown_at(p).unwrap_or_else(|| panic!("no {p:?}"))
    }

    #[test]
    fn a_tab_or_a_folded_panel_is_still_on_the_desk() {
        let mut n = Node::one(EDITOR);
        n.put(Piece::Charts, &Place::Into(Vec::new(), LAST));
        n.bring(EDITOR);
        n.put(WATCH, &Place::Beside(Vec::new(), Side::Right));
        assert!(BARS.iter().all(|b| n.takes(*b)));
        n.fold(Piece::Charts, true);
        assert!(BARS.iter().all(|b| n.takes(*b)));
        let mut d = plain("bars-behind", &[WATCH]);
        d.app.add_desk("Behind", n);
        settle(&mut d, 5);
        d.app.open_missing(Piece::RangeBar);
        assert!(d.app.on_desk(Piece::RangeBar));
        // On a desk in use they go together too, and moving a panel brings
        // nothing back.
        d.app.take_off(Piece::RangeBar);
        assert!(!d.app.on_desk(Piece::RangeBar));
        d.app.put_on_desk(AGENT, None);
        assert!(!d.app.on_desk(Piece::RangeBar));
        d.app.put_on_desk(Piece::ChartBar, None);
        d.app.take_off(Piece::Charts);
        assert!(!d.app.on_desk(Piece::ChartBar) && d.app.on_desk(EDITOR));
    }

    #[test]
    fn a_saved_desk_with_only_the_bars_opens_without_them() {
        let mut d = plain("bars-old", &[WATCH]);
        // As a version before this one saved it.
        let k = d.app.desks.current;
        d.app.desks.list[k].tree = Some(Node::split(
            false,
            vec![
                (0.0, Node::Bar(Piece::ChartBar)),
                (0.5, Node::one(WATCH)),
                (0.5, Node::one(EDITOR)),
                (0.0, Node::Bar(Piece::RangeBar)),
            ],
        ));
        d.app.save_desks();
        let read = crate::desk::Desks::load(&d.app.store);
        assert_eq!(read.current, k);
        let n = read.list[k].tree.clone().unwrap();
        assert_eq!(n.pieces(), [WATCH, EDITOR]);
        // No strip where they were: the panels have all of it.
        let (tiles, _) = n.lay(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0)));
        let all = tiles.iter().fold(Rect::NOTHING, |r, t| r.union(t.rect));
        assert!(tiles.len() == 2 && all.height() > 785.0, "{all:?}");
    }

    #[test]
    fn the_agent_is_told_what_it_takes() {
        use serde_json::json;
        let mut d = plain("bars-agent", &[AGENT]);
        for (name, bar) in [("chart toolbar", BARS[0]), ("date ranges", BARS[1])] {
            let e = d.app.desk_add(&json!({"panel": name})).unwrap_err();
            assert!(e.contains(bar.title()) && e.contains("add Charts first"), "{e}");
            assert!(!d.app.on_desk(bar));
            let n = d.app.desks.list.len();
            let e = d.app.desk_new(0, &json!({"name": "X", "panels": ["news", name]}));
            assert!(e.unwrap_err().contains("add Charts first"));
            assert_eq!(d.app.desks.list.len(), n);
        }
        // In any order.
        let made = d
            .app
            .desk_new(0, &json!({"name": "Y", "panels": ["date ranges", "news", "charts"]}));
        assert!(made.is_ok(), "{made:?}");
        assert!([Piece::Charts, BARS[0], BARS[1]].iter().all(|p| d.app.on_desk(*p)));
        d.app.desk_remove(&json!({"panel": "charts"})).unwrap();
        assert!(BARS.iter().all(|b| !d.app.on_desk(*b)));
        d.app.desk_add(&json!({"panel": "charts"})).unwrap();
        assert!(BARS.iter().all(|b| d.app.on_desk(*b)));
    }
}
