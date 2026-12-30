//! Copying drawings, where they land, and their right-click menu (issue #182).

use super::draw::{Anchor, Coord, DrawStyle, Drawing, Geo, Shows, Tool, Visibility};
use crate::dialogs::Modal;
use crate::drive::Driver;
use crate::i18n::tr;
use crate::shell::Widget;
use egui::{Event, Key, Modifiers, Pos2};
use opentern_core::Timeframe;
use opentern_engine::alerts::Condition;

const ETH: &str = "BINANCE:ETHUSDT";

fn geo(d: &Driver) -> Geo<'_> {
    let (c, r) = (&d.app.chart, d.app.chart_ui.main_rect);
    let x = super::paint::XMap {
        right: r.right(),
        right_index: c.view.right,
        bar_w: c.view.bar_w,
    };
    let y = d.app.chart_ui.main_y.as_ref().unwrap().2;
    super::drawing_ui::geo(c, x, y, r)
}

fn put(d: &mut Driver, tool: Tool, pts: &[(f32, f32)]) -> u64 {
    let id = d.app.chart.next_drawing_id();
    let pts: Vec<Anchor> = pts.iter().map(|&(x, y)| geo(d).anchor(d.at(x, y))).collect();
    d.app.chart.drawings.push(Drawing {
        id,
        tool,
        pts,
        style: DrawStyle::for_tool(tool),
        text: String::new(),
        locked: false,
        hidden: false,
        visible_on: None,
        group: None,
    });
    d.app.chart.drawings_changed += 1;
    id
}

fn get(d: &Driver, id: u64) -> &Drawing {
    d.app.chart.drawings.iter().find(|x| x.id == id).unwrap()
}

fn set(d: &mut Driver, id: u64, f: impl FnOnce(&mut Drawing)) {
    f(d.app.chart.drawings.iter_mut().find(|x| x.id == id).unwrap());
}

fn select(d: &mut Driver, ids: &[u64]) {
    d.app.chart_ui.draw.select_with(ids[0], ids.to_vec());
}

fn copy(d: &mut Driver) {
    d.frame(vec![Event::Copy]);
}

/// Ctrl+V as egui-winit sends it: the clipboard's text, then the V let go.
fn paste_text(d: &mut Driver, text: &str) {
    d.frame(vec![Event::Paste(text.into())]);
    v_up(d);
}

fn v_up(d: &mut Driver) {
    d.frame(vec![Event::Key {
        key: Key::V,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    }]);
}

/// Pastes what was copied, and says what's new.
fn paste(d: &mut Driver) -> Vec<Drawing> {
    let was: Vec<u64> = d.app.chart.drawings.iter().map(|x| x.id).collect();
    let text = d.copied.clone().expect("something was copied");
    paste_text(d, &text);
    let new = d.app.chart.drawings.iter().filter(|x| !was.contains(&x.id));
    new.cloned().collect()
}

fn open(d: &mut Driver, symbol: &str) {
    let s = opentern_core::starter_watchlist().into_iter().find(|s| s.id == symbol);
    d.app.open_symbol(s.unwrap());
    d.wait(|a| a.can_place());
    for _ in 0..40 {
        d.frame(vec![]);
    }
}

fn interval(d: &mut Driver, tf: &str) {
    d.app.set_interval(Timeframe::parse(tf).unwrap());
    d.wait(|a| a.can_place());
    for _ in 0..40 {
        d.frame(vec![]);
    }
}

/// Where its points are on screen.
fn on_screen(d: &Driver, x: &Drawing) -> Vec<Pos2> {
    x.pts.iter().map(|a| geo(d).pos(*a)).collect()
}

/// Clicks the open menu's row called `name`.
fn row(d: &mut Driver, name: &str) {
    let r = d.text_rect(name).unwrap_or_else(|| panic!("no {name} in the menu"));
    d.click(r.center());
    d.frame(vec![]);
}

#[test]
fn copies_paste_exactly_on_their_symbol_and_beside_themselves() {
    let mut d = Driver::new("clip-same");
    let a = put(&mut d, Tool::TrendLine, &[(0.3, 0.6), (0.5, 0.4)]);
    let b = put(&mut d, Tool::Rectangle, &[(0.4, 0.3), (0.6, 0.5)]);
    set(&mut d, a, |x| {
        x.text = "Neckline".into();
        x.style.width = 4;
        x.style.extend_right = true;
        x.locked = true;
    });
    // Nothing selected, nothing copied, and the clipboard is left alone.
    copy(&mut d);
    assert_eq!(d.copied, None);
    // Picked back to front or not, their order stays.
    select(&mut d, &[b, a]);
    copy(&mut d);
    assert_eq!(d.copied.as_deref(), Some("Neckline\nRectangle"));

    let new = paste(&mut d);
    let tools: Vec<Tool> = new.iter().map(|x| x.tool).collect();
    assert_eq!(tools, [Tool::TrendLine, Tool::Rectangle]);
    let mut picked = d.app.chart_ui.draw.all_selected();
    picked.sort_unstable();
    assert_eq!(picked, [new[0].id, new[1].id], "the new ones are selected");
    for (n, old) in new.iter().zip([a, b]) {
        let old = get(&d, old).clone();
        assert_eq!((&n.style, &n.text, n.locked), (&old.style, &old.text, old.locked));
        for (p, q) in on_screen(&d, n).into_iter().zip(on_screen(&d, &old)) {
            let by = p - q;
            assert!(by.x > 5.0 && by.x < 40.0 && (by.y - 16.0).abs() < 1.0, "{by:?}");
        }
    }
    // A third one is beside both.
    let third = paste(&mut d);
    let (p, q) = (on_screen(&d, &third[1])[0], on_screen(&d, &new[1])[0]);
    assert!(p.distance(q) > 10.0, "{p:?} {q:?}");
    // Each was one undo.
    d.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(d.app.chart.drawings.len(), 4);
    d.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(d.app.chart.drawings.len(), 2);

    // Cut, and pasted back: right where they were.
    let was = d.app.chart.drawings.clone();
    select(&mut d, &[a, b]);
    d.frame(vec![Event::Cut]);
    assert!(d.app.chart.drawings.is_empty());
    d.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(d.app.chart.drawings, was, "one undo brings a cut back");
    d.key(Key::Y, Modifiers::COMMAND);
    let back = paste(&mut d);
    assert_eq!(back[0].pts, was[0].pts);
    assert_eq!(back[1].pts, was[1].pts);
    assert_eq!(d.app.panics, 0);
}

#[test]
fn duplicate_has_a_key_and_leaves_the_clipboard() {
    let mut d = Driver::new("clip-duplicate");
    let line = put(&mut d, Tool::HorizontalLine, &[(0.5, 0.4)]);
    let price = put(&mut d, Tool::VerticalLine, &[(0.5, 0.4)]);
    select(&mut d, &[line]);
    copy(&mut d);
    select(&mut d, &[price]);
    d.key(Key::D, Modifiers::COMMAND);
    assert_eq!(d.app.chart.drawings.len(), 3);
    let last = d.app.chart.drawings.last().unwrap().clone();
    assert_eq!(last.tool, Tool::VerticalLine);
    assert_ne!(last.pts[0].t, get(&d, price).pts[0].t);
    assert_eq!(d.app.chart_ui.draw.all_selected(), [last.id]);
    // The line's still what's pasted.
    assert_eq!(paste(&mut d)[0].tool, Tool::HorizontalLine);
    // With nothing selected it does nothing.
    d.app.chart_ui.draw.select(None);
    d.key(Key::D, Modifiers::COMMAND);
    assert_eq!(d.app.chart.drawings.len(), 4);
    // Near the bottom right corner it goes the other way, still in view.
    d.app.chart.drawings.clear();
    let corner = put(&mut d, Tool::ArrowUp, &[(0.5, 0.5)]);
    let r = d.app.chart_ui.main_rect;
    let at = geo(&d).anchor(r.right_bottom() - egui::vec2(6.0, 6.0));
    set(&mut d, corner, |x| x.pts = vec![at]);
    select(&mut d, &[corner]);
    d.key(Key::D, Modifiers::COMMAND);
    let p = on_screen(&d, d.app.chart.drawings.last().unwrap())[0];
    assert!(r.contains(p), "{p:?} in {r:?}");
}

/// Dates and prices that are in view on the other symbol stay.
#[test]
fn another_symbol_keeps_what_would_be_in_view() {
    let mut d = Driver::new("clip-other");
    let line = put(&mut d, Tool::TrendLine, &[(0.4, 0.6), (0.6, 0.4)]);
    let was = get(&d, line).pts.clone();
    let y = geo(&d).y;
    select(&mut d, &[line]);
    copy(&mut d);
    open(&mut d, ETH);
    // Out of view: the middle, as it looked.
    let new = paste(&mut d);
    assert_ne!(new[0].pts, was);
    let q = on_screen(&d, &new[0]);
    let r = d.app.chart_ui.main_rect;
    assert!(q.iter().all(|p| r.contains(*p)), "{q:?}");
    let mid = q[0].lerp(q[1], 0.5);
    assert!((mid - r.center()).abs().max_elem() < 90.0, "{mid:?} in {r:?}");
    let size = q[1] - q[0];
    assert!((size.x - r.width() * 0.2).abs() < 12.0 && (size.y + r.height() * 0.2).abs() < 3.0);
    // The same prices in view there: exactly as it was.
    let scale = &mut d.app.chart.panes[0].scale;
    (scale.auto, scale.lo, scale.hi) = (false, y.lo, y.hi);
    d.frame(vec![]);
    d.frame(vec![]);
    assert_eq!(paste(&mut d)[0].pts, was);
    assert_eq!(d.app.panics, 0);
}

/// Every drawing tool, from Bitcoin to symbols at other prices, scales and
/// intervals: in view, whole, and nothing broken.
#[test]
fn every_tool_lands_in_view_on_another_symbol() {
    let mut d = Driver::new("clip-sweep");
    let mut ids = Vec::new();
    for tool in Tool::ALL.into_iter().filter(|t| t.is_drawing()) {
        let n = match tool {
            Tool::Path | Tool::Brush | Tool::Highlighter => 6,
            Tool::LongPosition | Tool::ShortPosition => 3,
            t => t.points(),
        };
        let mut pts: Vec<(f32, f32)> = (0..n)
            .map(|k| {
                let k = k as f32;
                (0.3 + 0.05 * k, if (k as usize).is_multiple_of(2) { 0.55 } else { 0.4 })
            })
            .collect();
        match tool {
            Tool::LongPosition => pts = vec![(0.3, 0.5), (0.5, 0.2), (0.5, 0.6)],
            Tool::ShortPosition => pts = vec![(0.3, 0.5), (0.5, 0.8), (0.5, 0.4)],
            _ => {}
        }
        ids.push(put(&mut d, tool, &pts));
    }
    // Past the newest bar as well.
    let step = d.app.chart.tf.millis().unwrap();
    let newest = d.app.chart.bars.last().unwrap().time;
    let future = put(&mut d, Tool::Rectangle, &[(0.5, 0.3), (0.6, 0.5)]);
    set(&mut d, future, |x| x.pts[1].t = newest + 5 * step);
    ids.push(future);
    let from: Vec<Drawing> = ids.iter().map(|&i| get(&d, i).clone()).collect();

    type Setup = fn(&mut Driver);
    let setups: [(&str, &str, Setup); 7] = [
        ("eth", ETH, |_| {}),
        ("shares", "NASDAQ:AAPL", |_| {}),
        ("eth log", ETH, |d| d.app.toggle_log_scale()),
        ("eth log upside down", ETH, |d| {
            d.app.toggle_log_scale();
            d.app.toggle_invert_scale();
        }),
        ("eth percent", ETH, |d| d.app.toggle_percent_scale()),
        ("eth weekly", ETH, |d| interval(d, "1W")),
        ("eth 5m zoomed in", ETH, |d| {
            interval(d, "5m");
            d.app.chart.view.bar_w = 60.0;
        }),
    ];
    // Each copied on its own.
    let clips: Vec<_> = from
        .iter()
        .map(|x| {
            select(&mut d, &[x.id]);
            copy(&mut d);
            d.app.clip.take().unwrap_or_else(|| panic!("{:?} not copied", x.tool))
        })
        .collect();
    let mut clips = clips.into_iter().map(Some).collect::<Vec<_>>();
    let usual = d.app.chart.tf;
    for (name, symbol, setup) in setups {
        open(&mut d, symbol);
        setup(&mut d);
        for _ in 0..40 {
            d.frame(vec![]);
        }
        for (clip, was) in clips.iter_mut().zip(&from) {
            d.app.chart.drawings.clear();
            d.app.clip = clip.take();
            d.app.paste_drawings();
            *clip = d.app.clip.take();
            let new = d.app.chart.drawings.last().unwrap().clone();
            let what = format!("{:?} on {name}", new.tool);
            assert_eq!(new.pts.len(), was.pts.len(), "{what}");
            let r = d.app.chart_ui.main_rect.expand(1.0);
            for (a, p) in new.pts.iter().zip(on_screen(&d, &new)) {
                assert!(a.p.is_finite() && a.p > 0.0 && a.t > 0, "{what}: {a:?}");
                // By what counts: a vertical line has no price of its own.
                let c = new.tool.coords(new.pts.len());
                let only = |x| !c.is_empty() && c.iter().all(|y| *y == x);
                assert!(
                    only(Coord::Price) || r.x_range().contains(p.x),
                    "{what}: {p:?} in {r:?}"
                );
                assert!(only(Coord::Time) || r.y_range().contains(p.y), "{what}: {p:?} in {r:?}");
            }
            // Points that were apart still are.
            let times = |x: &Drawing| {
                x.pts
                    .iter()
                    .map(|a| a.t)
                    .collect::<std::collections::HashSet<_>>()
                    .len()
            };
            assert_eq!(times(&new) > 1, times(was) > 1, "{what}");
            // It rises where it rose, whichever way the scale runs.
            let up = |x: &Drawing| x.pts.len() > 1 && x.pts[1].p > x.pts[0].p;
            if !new.tool.is_brush() && was.pts[1..].iter().any(|a| a.p != was.pts[0].p) {
                assert!(
                    up(&new) == up(was) || new.tool.coords(9).contains(&Coord::Time),
                    "{what}"
                );
            }
            if matches!(new.tool, Tool::LongPosition | Tool::ShortPosition) {
                let ratio = |x: &Drawing| (x.pts[1].p - x.pts[0].p) / (x.pts[2].p - x.pts[0].p);
                let (a, b) = (ratio(was), ratio(&new));
                let tick = d.app.chart.symbol.tick_size;
                let risk = (new.pts[2].p - new.pts[0].p).abs() / tick;
                assert!((a - b).abs() <= a.abs() * 2.0 / risk + 0.01, "{what}: {a} {b}");
                for p in &new.pts {
                    let t = p.p / tick;
                    assert!((t - t.round()).abs() < 1e-4, "{what}: {} off the tick", p.p);
                }
                assert_eq!(up(&new), new.tool == Tool::LongPosition, "{what}");
            }
            d.frame(vec![]);
        }
        // Back to how it was for the next one.
        d.app.chart.drawings.clear();
        d.app.chart.drawings_changed += 1;
        (d.app.chart.log, d.app.chart.percent, d.app.chart.invert) = (false, false, false);
        d.app.chart.view.bar_w = 8.0;
        d.app.set_interval(usual);
    }
    assert_eq!(d.app.panics, 0);
}

#[test]
fn pasted_drawings_show_on_the_interval_they_are_pasted_on() {
    let mut d = Driver::new("clip-shows");
    let here = d.app.chart.tf;
    let line = put(&mut d, Tool::TrendLine, &[(0.4, 0.6), (0.6, 0.4)]);
    set(&mut d, line, |x| x.visible_on = Visibility::only(here).or_all());
    select(&mut d, &[line]);
    copy(&mut d);
    let other = if here == Timeframe::parse("1h").unwrap() {
        "4h"
    } else {
        "1h"
    };
    let there = Timeframe::parse(other).unwrap();
    interval(&mut d, other);
    // The same symbol, the original there but not shown on this interval:
    // the exact place, and on this interval only, so they never overlap.
    let new = paste(&mut d);
    assert_eq!(new[0].pts, get(&d, line).pts);
    assert_eq!(new[0].visible_on, Some(Visibility::only(there)));
    // Another symbol: where it was shown, and here too.
    open(&mut d, ETH);
    let new = paste(&mut d);
    assert!(new[0].shows_on(there) && new[0].shows_on(here));
    assert!(
        !new[0].shows_on(Timeframe::parse("1W").unwrap()),
        "no further than needed"
    );
    // One that shows here keeps its setting; one off everywhere is shown.
    let v = Visibility::and_above(there).or_all();
    let id = new[0].id;
    set(&mut d, id, |x| (x.visible_on, x.hidden) = (v.clone(), true));
    d.app.layout.hide_drawings = true;
    select(&mut d, &[id]);
    d.key(Key::D, Modifiers::COMMAND);
    let last = d.app.chart.drawings.last().unwrap();
    assert_eq!((&last.visible_on, last.hidden), (&v, false));
    assert!(!d.app.layout.hide_drawings);
}

#[test]
fn a_pasted_group_is_a_new_group() {
    let mut d = Driver::new("clip-groups");
    let ids: Vec<u64> = (0..4)
        .map(|k| put(&mut d, Tool::HorizontalLine, &[(0.5, 0.2 + 0.1 * k as f32)]))
        .collect();
    select(&mut d, &ids[..2]);
    d.app.group_selected();
    // The group and a drawing of its own.
    select(&mut d, &ids[..3]);
    copy(&mut d);
    let new = paste(&mut d);
    let tag = |x: &Drawing| x.group.as_ref().map(|g| (g.id, g.name.clone()));
    assert_eq!(tag(get(&d, ids[0])), Some((1, "Group 1".into())));
    assert_eq!(tag(&new[0]), Some((2, "Group 2".into())));
    assert_eq!(tag(&new[1]), tag(&new[0]));
    assert_eq!(tag(&new[2]), None);
    // One drawing out of a group comes on its own; a name stays.
    d.app.chart_ui.draw.select(Some(ids[1]));
    copy(&mut d);
    assert_eq!(tag(&paste(&mut d)[0]), None);
    for id in [ids[0], ids[1]] {
        set(&mut d, id, |x| x.group.as_mut().unwrap().name = "Supply".into());
    }
    select(&mut d, &ids[..2]);
    d.key(Key::D, Modifiers::COMMAND);
    let last = d.app.chart.drawings.last().unwrap();
    assert_eq!(tag(last), Some((3, "Supply".into())));
}

/// Ctrl+C, X and V belong to whoever has the keyboard, and text copied
/// somewhere after the drawings isn't the chart's.
#[test]
fn the_keys_are_the_charts_only_when_nothing_else_wants_them() {
    let mut d = Driver::new("clip-keys");
    let line = put(&mut d, Tool::HorizontalLine, &[(0.5, 0.4)]);
    select(&mut d, &[line]);
    copy(&mut d);
    let count = |d: &Driver| d.app.chart.drawings.len();
    // Text from elsewhere.
    paste_text(&mut d, "https://example.com");
    assert_eq!(count(&d), 1);
    // No text on the clipboard: only the V's release comes.
    d.mods = Modifiers::COMMAND;
    v_up(&mut d);
    d.mods = Modifiers::NONE;
    assert_eq!(count(&d), 2, "drawings paste with no text there");
    // Held down, the key repeats; it pastes once.
    let text = d.copied.clone().unwrap();
    for _ in 0..5 {
        d.frame(vec![Event::Paste(text.clone())]);
    }
    v_up(&mut d);
    assert_eq!(count(&d), 3);
    // A plain V, typed: no paste.
    for _ in 0..60 {
        d.frame(vec![]);
    }
    d.key(Key::V, Modifiers::NONE);
    assert_eq!(count(&d), 3);

    // In a text field all of them are the field's.
    d.app.chart_ui.draw.select(Some(line));
    d.app.modal = Some(Modal::Symbol(crate::dialogs::SymbolSearch::new("")));
    d.frame(vec![]);
    d.frame(vec![]);
    d.copied = None;
    d.frame(vec![Event::Cut]);
    assert_eq!((count(&d), d.copied.clone()), (3, None));
    paste_text(&mut d, &text);
    d.mods = Modifiers::COMMAND;
    v_up(&mut d);
    d.mods = Modifiers::NONE;
    assert_eq!(count(&d), 3);
    d.app.modal = None;
    d.frame(vec![]);
    // The agent's prompt box, and its chat after a click in it.
    d.app.layout.widget = Some(Widget::Claude);
    d.frame(vec![]);
    d.app.claude.typing_home = true;
    d.frame(vec![Event::Cut]);
    paste_text(&mut d, &text);
    assert_eq!(count(&d), 3, "after a click in the agent's panel");
    d.app.claude.typing_home = false;
    // Back on the chart they work.
    d.app.chart_ui.draw.select(Some(line));
    d.frame(vec![Event::Cut]);
    assert_eq!(count(&d), 2);
    assert_eq!(d.app.panics, 0);
}

#[test]
fn a_right_click_opens_the_menu_of_what_a_click_takes() {
    let mut d = Driver::new("clip-menu");
    let a = put(&mut d, Tool::HorizontalLine, &[(0.5, 0.2)]);
    let b = put(&mut d, Tool::HorizontalLine, &[(0.5, 0.3)]);
    let c = put(&mut d, Tool::HorizontalLine, &[(0.5, 0.4)]);
    d.frame(vec![]);
    // An empty spot has the chart's, with no Paste before a copy.
    d.right_click(d.at(0.3, 0.7));
    assert!(d.app.chart_menu.is_some() && d.app.drawing_menu.is_none());
    assert!(d.text_rect(tr("Paste")).is_none());
    d.key(Key::Escape, Modifiers::NONE);

    let on = |d: &Driver, id: u64| {
        let y = geo(d).pos(get(d, id).pts[0]).y;
        Pos2::new(d.at(0.3, 0.5).x, y)
    };
    d.right_click(on(&d, a));
    assert!(d.app.drawing_menu.is_some() && d.app.chart_menu.is_none());
    assert_eq!(d.app.chart_ui.draw.all_selected(), [a]);
    // On one line: no groups, an alert, nothing about the chart.
    let there = |d: &mut Driver, names: &[&str]| {
        for n in names {
            assert!(d.text_rect(n).is_some(), "{n}");
        }
    };
    let names = ["Cut", "Copy", "Paste", "Duplicate", "Visibility", "Visual order"];
    there(&mut d, &names);
    there(&mut d, &["Lock", "Add alert", "Delete"]);
    for n in ["Group", "Ungroup", "Chart menu"] {
        assert!(d.text_rect(n).is_none(), "{n}");
    }
    // Paste is there, dimmed: nothing's copied.
    row(&mut d, "Paste");
    assert_eq!(d.app.chart.drawings.len(), 3);
    assert!(d.app.drawing_menu.is_some());
    // Esc puts the menu away, and only that.
    d.key(Key::Escape, Modifiers::NONE);
    assert!(d.app.drawing_menu.is_none());
    assert_eq!(d.app.chart_ui.draw.selected, Some(a));

    // Several: a right-click on one of them keeps them all.
    select(&mut d, &[a, b]);
    d.right_click(on(&d, b));
    assert_eq!(d.app.chart_ui.draw.all_selected().len(), 2);
    assert!(d.text_rect("Add alert").is_none());
    row(&mut d, "Group");
    assert!(get(&d, a).group.is_some() && get(&d, a).group == get(&d, b).group);
    d.app.chart_ui.draw.select(None);
    // On one outside it, just that one; on one of a group, the group.
    d.right_click(on(&d, c));
    assert_eq!(d.app.chart_ui.draw.all_selected(), [c]);
    d.key(Key::Escape, Modifiers::NONE);
    d.right_click(on(&d, a));
    assert_eq!(d.app.chart_ui.draw.all_selected().len(), 2);
    row(&mut d, "Lock");
    assert!(get(&d, a).locked && get(&d, b).locked && !get(&d, c).locked);
    // Locked ones have a menu all the same.
    d.right_click(on(&d, a));
    row(&mut d, "Unlock");
    assert!(!get(&d, a).locked);
    // What its nested menus do.
    d.right_click(on(&d, a));
    let r = d.text_rect("Visibility").unwrap();
    d.move_to(r.center());
    d.frame(vec![]);
    d.frame(vec![]);
    let tf = d.app.chart.tf;
    let only = format!("Only {}", tf.label());
    row(&mut d, &only);
    assert_eq!(get(&d, b).visible_on, Shows::Only.on(tf));
    assert!(d.app.drawing_menu.is_none());
    d.right_click(on(&d, a));
    let r = d.text_rect("Visual order").unwrap();
    d.move_to(r.center());
    d.frame(vec![]);
    d.frame(vec![]);
    row(&mut d, "Bring to front");
    assert_eq!(d.app.chart.drawings.last().unwrap().id, b);
    // Copy, then Paste in the chart's own menu.
    d.right_click(on(&d, c));
    row(&mut d, "Copy");
    d.right_click(d.at(0.3, 0.8));
    row(&mut d, "Paste");
    assert_eq!(d.app.chart.drawings.len(), 4);
    d.right_click(on(&d, c));
    row(&mut d, "Delete");
    assert!(d.app.chart.drawings.iter().all(|x| x.id != c));
    // An alert on the line that was clicked.
    let last = d.app.chart.drawings.last().unwrap().id;
    d.right_click(on(&d, last));
    row(&mut d, "Add alert");
    let Some(Modal::Alert(form)) = &d.app.modal else {
        panic!("no alert dialog")
    };
    assert!(matches!(form.picked(), Condition::Line { drawing: Some(x), .. } if *x == last));
    assert_eq!(d.app.panics, 0);
}

/// A filled box over the whole chart: a right-click takes it, as a click
/// does, and the chart's own menu, with the price there, is a row away.
#[test]
fn the_charts_menu_is_in_reach_inside_a_box() {
    let mut d = Driver::new("clip-inside");
    let boxed = put(&mut d, Tool::Rectangle, &[(0.02, 0.02), (0.98, 0.98)]);
    let p = d.at(0.4, 0.6);
    d.right_click(p);
    assert_eq!(d.app.chart_ui.draw.selected, Some(boxed));
    row(&mut d, "Chart menu");
    assert!(d.app.drawing_menu.is_none());
    let (_, _, price) = d.app.chart_menu.expect("the chart's menu");
    let want = geo(&d).anchor(p).p;
    assert!((price.unwrap() - want).abs() < want * 1e-3);
    d.key(Key::Escape, Modifiers::NONE);
    // While drawing, a click takes no drawing: the chart's menu.
    d.pick(Tool::TrendLine);
    d.right_click(p);
    assert!(d.app.chart_menu.is_some() && d.app.drawing_menu.is_none());
}

#[test]
fn the_object_trees_rows_have_the_same_menu() {
    let mut d = Driver::new("clip-tree");
    let a = put(&mut d, Tool::TrendLine, &[(0.3, 0.6), (0.5, 0.4)]);
    let b = put(&mut d, Tool::Ellipse, &[(0.4, 0.3), (0.6, 0.5)]);
    d.app.layout.widget = Some(Widget::ObjectTree);
    d.wait(|_| true);
    for _ in 0..30 {
        d.frame(vec![]);
    }
    let r = d.text_rect("Trend line").expect("its row");
    d.right_click(r.center());
    assert!(d.app.drawing_menu.is_some());
    assert_eq!(d.app.chart_ui.draw.all_selected(), [a]);
    row(&mut d, "Duplicate");
    assert_eq!(d.app.chart.drawings.len(), 3);
    assert_eq!(d.app.chart.drawings.last().unwrap().tool, Tool::TrendLine);
    select(&mut d, &[a, b]);
    let r = d.text_rect("Ellipse").expect("its row");
    d.right_click(r.center());
    row(&mut d, "Delete");
    assert_eq!(d.app.chart.drawings.len(), 1);
    assert_eq!(d.app.panics, 0);
}

/// The "+" menu's line is the only one selected: Delete right after used to
/// take the drawings picked before it too.
#[test]
fn a_line_from_the_plus_menu_is_selected_alone() {
    let mut d = Driver::new("clip-plus");
    // The chart has the keys, not the watchlist.
    d.click(d.at(0.5, 0.8));
    let ids = [
        put(&mut d, Tool::HorizontalLine, &[(0.5, 0.3)]),
        put(&mut d, Tool::HorizontalLine, &[(0.5, 0.4)]),
    ];
    select(&mut d, &ids);
    let price = geo(&d).anchor(d.at(0.5, 0.6)).p;
    d.app.add_horizontal_line(price);
    d.key(Key::Delete, Modifiers::NONE);
    let left: Vec<u64> = d.app.chart.drawings.iter().map(|x| x.id).collect();
    assert_eq!(left, ids);
}
