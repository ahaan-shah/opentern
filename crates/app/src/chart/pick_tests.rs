//! What's under the pointer (issue #180): the finest hit wins, then the one
//! in front, and what lights up is what a click or a drag takes.

use super::draw::{self, Anchor, DrawStyle, Drawing, Geo, Grip, Tool};
use super::paint::{XMap, YMap};
use crate::drive::Driver;
use egui::{Event, Key, Modifiers, Pos2, Rect, vec2};

fn geo(d: &Driver) -> Geo<'_> {
    let (c, r) = (&d.app.chart, d.app.chart_ui.main_rect);
    let s = &c.panes[0].scale;
    let x = XMap {
        right: r.right(),
        right_index: c.view.right,
        bar_w: c.view.bar_w,
    };
    let y = YMap {
        top: r.top(),
        bottom: r.bottom(),
        lo: s.lo,
        hi: s.hi,
        log: false,
        invert: false,
    };
    super::drawing_ui::geo(c, x, y, r)
}

/// A chart that stays still, with nothing on it.
fn still(name: &str) -> Driver {
    let mut d = Driver::new(name);
    d.app.chart.panes[0].scale.auto = false;
    d.frame(vec![]);
    d
}

/// Puts a drawing in front of the others, its points given as fractions of
/// the pane.
fn put(d: &mut Driver, tool: Tool, pts: &[(f32, f32)]) -> u64 {
    let at: Vec<Pos2> = pts.iter().map(|&(x, y)| d.at(x, y)).collect();
    put_at(d, tool, &at)
}

fn put_at(d: &mut Driver, tool: Tool, pts: &[Pos2]) -> u64 {
    let id = d.app.chart.next_drawing_id();
    let pts: Vec<Anchor> = pts.iter().map(|&p| geo(d).anchor(p)).collect();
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
    id
}

fn get(d: &Driver, id: u64) -> &Drawing {
    d.app.chart.drawings.iter().find(|x| x.id == id).unwrap()
}

fn set(d: &mut Driver, id: u64, f: impl FnOnce(&mut Drawing)) {
    f(d.app.chart.drawings.iter_mut().find(|x| x.id == id).unwrap());
}

fn grip(d: &Driver, id: u64, p: Pos2) -> Option<Grip> {
    draw::hit(get(d, id), &geo(d), p).map(|h| h.grip)
}

fn lit(d: &mut Driver, p: Pos2) -> Option<u64> {
    d.move_to(p);
    d.frame(vec![]);
    d.app.chart_ui.draw.hovered
}

/// What a click with nothing selected takes, checked against what lit up.
fn clicked(d: &mut Driver, p: Pos2) -> Option<u64> {
    d.app.chart_ui.draw.select(None);
    let on = lit(d, p);
    d.click(p);
    let took = d.app.chart_ui.draw.selected;
    assert_eq!(on, took, "what lights up is what a click takes");
    took
}

/// The picture of issue #180: a filled rectangle drawn over a horizontal
/// line, and picked. The line is there to hover, click, drag and erase, and
/// the rectangle everywhere else.
#[test]
fn a_line_under_a_filled_rectangle_can_be_picked() {
    let mut d = still("pick-picture");
    let line = put(&mut d, Tool::HorizontalLine, &[(0.5, 0.5)]);
    let rect = put(&mut d, Tool::Rectangle, &[(0.2, 0.3), (0.8, 0.8)]);
    let (on_line, inside) = (d.at(0.35, 0.5), d.at(0.35, 0.62));
    assert_eq!(clicked(&mut d, on_line), Some(line));
    assert_eq!(clicked(&mut d, inside), Some(rect));
    // With the rectangle picked, as in the picture.
    assert_eq!(lit(&mut d, on_line), Some(line));
    d.click(on_line);
    assert_eq!(d.app.chart_ui.draw.selected, Some(line));

    // Ctrl+click adds the line to the rectangle.
    d.click(inside);
    d.mods = Modifiers::COMMAND;
    d.click(on_line);
    d.mods = Modifiers::NONE;
    let mut both = d.app.chart_ui.draw.all_selected();
    both.sort_unstable();
    assert_eq!(both, [line, rect]);

    // A drag from the line moves the line alone.
    d.app.chart_ui.draw.select(None);
    let was = (get(&d, line).pts.clone(), get(&d, rect).pts.clone());
    d.drag(on_line, on_line + vec2(0.0, 40.0));
    assert!(get(&d, line).pts[0].p < was.0[0].p, "the line went down");
    assert_eq!(get(&d, rect).pts, was.1, "the rectangle stayed");
    d.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(get(&d, line).pts, was.0);

    // The rectangle, picked, still moves by its inside. Taken over the line
    // on the way, it stays the one lit.
    d.click(inside);
    d.move_to(inside);
    d.frame(vec![Driver::button(inside, true)]);
    for k in 1..=6 {
        d.frame(vec![Event::PointerMoved(
            inside + (on_line - inside) * (k as f32 / 6.0),
        )]);
    }
    assert_eq!(d.app.chart_ui.draw.hovered, Some(rect), "mid-drag");
    d.frame(vec![Driver::button(on_line, false)]);
    d.frame(vec![]);
    assert_eq!(get(&d, line).pts, was.0, "the line stayed");
    assert!(get(&d, rect).pts[0].p > was.1[0].p, "the rectangle went up");
    d.key(Key::Z, Modifiers::COMMAND);

    // The eraser takes what lights up too.
    d.pick(Tool::Eraser);
    assert_eq!(lit(&mut d, on_line), Some(line));
    d.click(on_line);
    let left: Vec<u64> = d.app.chart.drawings.iter().map(|x| x.id).collect();
    assert_eq!(left, [rect]);
    assert_eq!(d.app.panics, 0);
}

/// Every tool with a fill, in front of a line through its inside: the line
/// is taken on the line, and the shape beside it.
#[test]
fn a_line_under_any_filled_tool_can_be_picked() {
    use Tool::*;
    let mut d = still("pick-sweep");
    let filled = |t: &Tool| t.two_colors() || matches!(t, FibRetracement | FibExtension | Pitchfork | Highlighter);
    let mut swept = 0;
    for tool in Tool::ALL.into_iter().filter(filled) {
        let pts: &[(f32, f32)] = match tool {
            Rectangle
            | Ellipse
            | PriceRange
            | DateRange
            | DatePriceRange
            | FibRetracement
            | RegressionTrend
            | FixedRangeVolumeProfile => &[(0.3, 0.3), (0.7, 0.8)],
            AnchoredVolumeProfile => &[(0.3, 0.5)],
            Triangle => &[(0.3, 0.8), (0.5, 0.3), (0.7, 0.8)],
            ParallelChannel => &[(0.3, 0.3), (0.7, 0.35), (0.3, 0.8)],
            FlatTopBottom => &[(0.3, 0.3), (0.7, 0.35), (0.3, 0.8)],
            FibExtension => &[(0.3, 0.7), (0.5, 0.4), (0.7, 0.8)],
            Pitchfork => &[(0.3, 0.55), (0.6, 0.3), (0.6, 0.8)],
            LongPosition => &[(0.3, 0.55), (0.7, 0.3), (0.7, 0.8)],
            ShortPosition => &[(0.3, 0.55), (0.7, 0.8), (0.7, 0.3)],
            Highlighter => &[(0.3, 0.55), (0.7, 0.55)],
            Abcd => &[(0.3, 0.8), (0.4, 0.3), (0.5, 0.7), (0.7, 0.3)],
            Xabcd => &[(0.3, 0.8), (0.4, 0.3), (0.5, 0.7), (0.6, 0.4), (0.7, 0.8)],
            HeadShoulders => &[
                (0.2, 0.8),
                (0.3, 0.5),
                (0.4, 0.75),
                (0.5, 0.3),
                (0.6, 0.75),
                (0.7, 0.5),
                (0.8, 0.8),
            ],
            t => panic!("{t:?} has a fill: say where its points go"),
        };
        d.app.chart.drawings.clear();
        d.app.chart_ui.draw.select(None);
        // The line first, out of the way: its tag can widen the scale.
        let line = put(&mut d, HorizontalLine, &[(0.5, 0.05)]);
        d.frame(vec![]);
        d.frame(vec![]);
        let shape = put(&mut d, tool, pts);
        // A volume profile's box settles once its finer bars have loaded.
        d.wait(|a| {
            let c = &a.chart;
            let needs = c.inner_needs(0, c.bars.len() - 1);
            needs.iter().all(|n| c.inner.iter().any(|i| i.tf == n.tf))
        });
        if matches!(tool, FixedRangeVolumeProfile | AnchoredVolumeProfile) {
            let (a, b) = draw::profile_range(get(&d, shape), &d.app.chart.bars, d.app.chart.tf).unwrap();
            let bars = d.app.chart.profile_bars(a, b);
            let scale = &mut d.app.chart.panes[0].scale;
            scale.lo = bars.iter().map(|b| b.low).fold(f64::MAX, f64::min);
            scale.hi = bars.iter().map(|b| b.high).fold(f64::MIN, f64::max);
            d.frame(vec![]);
            d.frame(vec![]);
        }
        if tool == Highlighter {
            set(&mut d, shape, |x| x.style.width = 4);
        }
        // A spot inside with more of the shape 9 below it, past the reach
        // of a line. (The patterns' fills aren't taken at all.)
        let pattern = matches!(tool, Abcd | Xabcd | HeadShoulders);
        let want = match tool {
            _ if pattern => None,
            Highlighter => Some(Grip::Stroke),
            _ => Some(Grip::Inside),
        };
        let below = vec2(0.0, 9.0);
        let spots = (0..240).flat_map(|j| (0..60).map(move |i| (0.32 + 0.006 * i as f32, 0.3 + 0.002 * j as f32)));
        let on_line = if pattern {
            // The middle of the first filled triangle.
            let q: Vec<Pos2> = pts[..3].iter().map(|&(x, y)| d.at(x, y)).collect();
            q[0] + (q[1] - q[0]) / 3.0 + (q[2] - q[0]) / 3.0
        } else {
            spots
                .map(|(x, y)| d.at(x, y))
                .find(|&p| grip(&d, shape, p) == want && grip(&d, shape, p + below).is_some())
                .unwrap_or_else(|| panic!("{tool:?}: no inside found"))
        };
        assert_eq!(grip(&d, shape, on_line), want, "{tool:?}");
        // The line goes under that spot, behind the shape.
        let spot = geo(&d).anchor(on_line);
        set(&mut d, line, |x| x.pts = vec![spot]);
        assert_eq!(clicked(&mut d, on_line), Some(line), "{tool:?}: the line under it");
        if !pattern {
            assert_eq!(
                clicked(&mut d, on_line + below),
                Some(shape),
                "{tool:?}: beside the line"
            );
        }
        swept += 1;
    }
    assert!(swept >= 19, "{swept} tools");
    assert_eq!(d.app.panics, 0);
}

/// Fills go by order as before, text and handles are fine hits, a picked
/// drawing's handles come first, and hidden and locked ones keep their ways.
#[test]
fn the_order_between_overlapping_drawings() {
    let mut d = still("pick-order");
    // A small box in front of a big one, then behind it.
    let big = put(&mut d, Tool::Rectangle, &[(0.2, 0.2), (0.8, 0.9)]);
    let small = put(&mut d, Tool::Rectangle, &[(0.4, 0.4), (0.6, 0.7)]);
    let mid = d.at(0.47, 0.5);
    assert_eq!(clicked(&mut d, mid), Some(small));
    d.app.chart.drawings.reverse();
    assert_eq!(clicked(&mut d, mid), Some(big), "by order, as before");
    // Its edge is there to take, though.
    let edge = d.at(0.47, 0.4);
    assert_eq!(clicked(&mut d, edge), Some(small), "its edge");

    // Text behind both.
    let text = put(&mut d, Tool::Text, &[(0.27, 0.8)]);
    d.app.chart.drawings.rotate_right(1);
    let on_text = d.at(0.27, 0.8) + vec2(12.0, -9.0);
    assert_eq!(clicked(&mut d, on_text), Some(text));
    // A callout's bubble hides a line behind it, so it's taken there.
    let bubble = d.at(0.7, 0.6);
    let line = put_at(&mut d, Tool::HorizontalLine, &[bubble]);
    let callout = put(&mut d, Tool::Callout, &[(0.65, 0.75), (0.7, 0.6)]);
    assert_eq!(clicked(&mut d, bubble), Some(callout));

    // The big box, picked: its corner comes before a line in front of it.
    let corner = geo(&d).pos(get(&d, big).pts[0]);
    let over = put_at(&mut d, Tool::HorizontalLine, &[corner]);
    assert_eq!(clicked(&mut d, corner), Some(over), "not picked: the one in front");
    d.app.chart_ui.draw.select(Some(big));
    assert_eq!(lit(&mut d, corner), Some(big));
    let was = get(&d, over).pts.clone();
    d.drag(corner, corner + vec2(30.0, 30.0));
    assert_ne!(geo(&d).pos(get(&d, big).pts[0]), corner, "the corner moved");
    assert_eq!(get(&d, over).pts, was);
    d.key(Key::Z, Modifiers::COMMAND);
    // Locked, its corner does nothing, so it's by order again.
    set(&mut d, big, |x| x.locked = true);
    d.app.chart_ui.draw.select(Some(big));
    assert_eq!(lit(&mut d, corner), Some(over));

    // A locked line under a box is picked (to unlock it), never moved.
    set(&mut d, line, |x| x.locked = true);
    set(&mut d, big, |x| x.locked = false);
    let on_line = pos_of(&d, line, 0.3);
    let was = (get(&d, line).pts.clone(), get(&d, big).pts.clone());
    assert_eq!(clicked(&mut d, on_line), Some(line));
    d.drag(on_line, on_line + vec2(0.0, 30.0));
    assert_eq!((get(&d, line).pts.clone(), get(&d, big).pts.clone()), was);
    // A hidden one isn't there, nor one kept to other intervals.
    set(&mut d, line, |x| x.hidden = true);
    assert_eq!(clicked(&mut d, on_line), Some(big));
    let other = opentern_core::Timeframe::parse("1M").unwrap();
    set(&mut d, line, |x| {
        x.hidden = false;
        x.visible_on = draw::Shows::Only.on(other);
    });
    assert_eq!(clicked(&mut d, on_line), Some(big));
    assert_eq!(d.app.panics, 0);
}

/// A spot on a horizontal line.
fn pos_of(d: &Driver, line: u64, x: f32) -> Pos2 {
    Pos2::new(d.at(x, 0.0).x, geo(d).pos(get(d, line).pts[0]).y)
}

/// A group under a box: its line picks the whole group.
#[test]
fn a_grouped_line_under_a_box_picks_its_group() {
    let mut d = still("pick-group");
    let a = put(&mut d, Tool::HorizontalLine, &[(0.5, 0.5)]);
    let b = put(&mut d, Tool::HorizontalLine, &[(0.5, 0.15)]);
    d.app.chart_ui.draw.select_with(a, [b]);
    d.app.group_selected();
    put(&mut d, Tool::Rectangle, &[(0.2, 0.3), (0.8, 0.8)]);
    let p = d.at(0.35, 0.5);
    assert_eq!(clicked(&mut d, p), Some(a));
    assert_eq!(d.app.chart_ui.draw.all_selected(), [a, b]);
}

fn alert_at(d: &mut Driver, p: Pos2) {
    use opentern_engine::alerts::{Alert, Condition, Op};
    let value = geo(d).anchor(p).p;
    d.app.save_alert(Alert {
        symbol: d.app.chart.symbol.id.clone(),
        condition: Condition::Price {
            op: Op::Crossing,
            value,
        },
        active: true,
        ..Alert::default()
    });
    d.app.chart.style.alert_lines = true;
    d.frame(vec![]);
    d.frame(vec![]);
    assert_eq!(d.app.chart.alerts.len(), 1);
}

/// An alert's line is taken before the drawings, but not before the handles
/// of the one that's picked.
#[test]
fn a_picked_drawings_handles_come_before_an_alerts_line() {
    let mut d = still("pick-alert-handle");
    let rect = put(&mut d, Tool::Rectangle, &[(0.3, 0.4), (0.6, 0.7)]);
    let corner = geo(&d).pos(get(&d, rect).pts[0]);
    alert_at(&mut d, corner);
    // (The alert's tag can widen the scale.)
    let corner = geo(&d).pos(get(&d, rect).pts[0]);
    let price = d.app.chart.alerts[0].price;
    d.app.chart_ui.draw.select(Some(rect));
    d.frame(vec![]);
    assert_eq!(lit(&mut d, corner), Some(rect));
    d.drag(corner, corner + vec2(-20.0, -30.0));
    assert!(get(&d, rect).pts[0].p > price, "the corner went up");
    assert_eq!(d.app.chart.alerts[0].price, price, "the alert stayed");
    // Not picked: the alert's.
    d.key(Key::Z, Modifiers::COMMAND);
    d.app.chart_ui.draw.select(None);
    d.drag(corner, corner + vec2(0.0, 30.0));
    assert!(d.app.chart.alerts[0].price < price, "the alert went down");
    assert_eq!(d.app.panics, 0);
}

/// A drawing is lit only while a click would take it: not once the pointer
/// is on an alert's line, on the drawing's bar or off the chart.
#[test]
fn a_drawing_stays_lit_only_while_it_would_be_taken() {
    let mut d = still("pick-lit");
    let rect = put(&mut d, Tool::Rectangle, &[(0.1, 0.02), (0.9, 0.8)]);
    let (inside, alert) = (d.at(0.35, 0.6), d.at(0.35, 0.5));
    alert_at(&mut d, alert);
    assert_eq!(lit(&mut d, inside), Some(rect));
    assert_eq!(lit(&mut d, alert), None, "the alert's line is what a drag takes");
    assert_eq!(lit(&mut d, inside), Some(rect));
    let scale = Pos2::new(d.app.chart_ui.main_rect.right() + 20.0, inside.y);
    assert_eq!(lit(&mut d, scale), None, "on the price scale");
    // The bar of a picked drawing, over the box.
    d.app.chart_ui.draw.select(Some(rect));
    d.frame(vec![]);
    let bar: Rect = d.text_rect(crate::i18n::tr(Tool::Rectangle.name())).expect("its bar");
    assert_eq!(grip(&d, rect, bar.center()), Some(Grip::Inside), "over the box");
    assert_eq!(lit(&mut d, bar.center()), None, "on the bar");
    assert_eq!(d.app.panics, 0);
}

/// An ellipse isn't in the corners round it, and a Fib's levels are there
/// as far as they're drawn.
#[test]
fn a_shape_is_taken_where_its_drawn() {
    let mut d = still("pick-drawn");
    let ellipse = put(&mut d, Tool::Ellipse, &[(0.3, 0.3), (0.7, 0.8)]);
    let (mid, corner) = (d.at(0.45, 0.5), d.at(0.33, 0.35));
    assert_eq!(clicked(&mut d, mid), Some(ellipse));
    assert_eq!(clicked(&mut d, corner), None);
    d.app.chart.drawings.clear();
    let fib = put(&mut d, Tool::FibRetracement, &[(0.3, 0.3), (0.5, 0.8)]);
    let far = Pos2::new(d.at(0.8, 0.0).x, d.at(0.0, 0.55).y);
    assert_eq!(clicked(&mut d, far), None);
    set(&mut d, fib, |x| x.style.extend_right = true);
    assert_eq!(clicked(&mut d, far), Some(fib), "its halfway level, extended");
    assert_eq!(d.app.panics, 0);
}

/// Shift+drag moves a drawing straight, or measures where there's none to
/// move: with every drawing locked it did neither.
#[test]
fn shift_drag_measures_over_drawings_that_cant_move() {
    let mut d = still("pick-shift");
    let rect = put(&mut d, Tool::Rectangle, &[(0.2, 0.3), (0.8, 0.8)]);
    let was = get(&d, rect).pts.clone();
    let (a, b) = (d.at(0.35, 0.5), d.at(0.5, 0.6));
    let measured = |d: &mut Driver| {
        d.app.chart_ui.draw.cancel_measure();
        d.mods = Modifiers::SHIFT;
        d.drag(a, b);
        d.mods = Modifiers::NONE;
        d.app.chart_ui.draw.measure().is_some()
    };
    d.app.layout.lock_drawings = true;
    assert!(measured(&mut d), "all locked");
    d.app.layout.lock_drawings = false;
    set(&mut d, rect, |x| x.locked = true);
    assert!(measured(&mut d), "this one locked");
    assert_eq!(get(&d, rect).pts, was);
    set(&mut d, rect, |x| x.locked = false);
    assert!(!measured(&mut d), "it moves");
    assert_ne!(get(&d, rect).pts, was);
}

/// Empties the chart as another interval does, until its bars come. Returns
/// the bars it had.
fn unload(d: &mut Driver) -> Vec<opentern_core::Bar> {
    let bars = d.app.chart.bars.clone();
    let symbol = d.app.chart.symbol.clone();
    d.app
        .chart
        .reset_series(symbol, opentern_core::Timeframe::parse("4h").unwrap());
    bars
}

/// Issue #188: with no bars yet every time is at one spot, so the drawings
/// were piled up in a column there, flat lines as coloured dots.
#[test]
fn drawings_wait_for_the_bars() {
    let mut d = still("pick-loading");
    let line = put(&mut d, Tool::TrendLine, &[(0.2, 0.5), (0.6, 0.5)]);
    put(&mut d, Tool::Callout, &[(0.4, 0.4), (0.5, 0.3)]);
    put(&mut d, Tool::Text, &[(0.3, 0.7)]);
    put(&mut d, Tool::Rectangle, &[(0.2, 0.2), (0.7, 0.8)]);
    put(&mut d, Tool::FibRetracement, &[(0.3, 0.3), (0.5, 0.8)]);
    let a = get(&d, line).pts[0];
    d.app.chart_ui.draw.set_measure(a, Anchor { p: a.p * 1.01, ..a });
    unload(&mut d);
    let with = d.shapes().len();
    assert!(d.app.chart.bars.is_empty());
    // Nor can one be picked where they were piled up.
    let g = geo(&d);
    let piled = g.pos(a);
    assert!(g.rect.contains(piled), "{piled:?}");
    assert_eq!(lit(&mut d, piled), None);
    d.right_click(piled);
    assert!(d.app.drawing_menu.is_none());
    d.key(Key::Escape, Modifiers::NONE);
    d.move_to(Pos2::ZERO);
    d.app.chart.drawings.clear();
    d.app.chart_ui.draw = Default::default();
    // (The menu and what was hovered fade out.)
    for _ in 0..60 {
        d.frame(vec![]);
    }
    assert!(d.app.chart.bars.is_empty());
    assert_eq!(with, d.shapes().len(), "nothing drawn of them");
    assert_eq!(d.app.panics, 0);
}

/// The bars going from under a drag end it: it doesn't go on once the next
/// ones are in, with the button long up.
#[test]
fn a_drag_ends_when_the_bars_go() {
    let mut d = still("pick-let-go");
    let line = put(&mut d, Tool::TrendLine, &[(0.2, 0.5), (0.6, 0.5)]);
    let (from, to) = (d.at(0.3, 0.5), d.at(0.35, 0.6));
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    d.move_to(from);
    d.frame(vec![button(from, true)]);
    d.move_to(to);
    d.move_to(to + vec2(2.0, 0.0));
    assert!(d.app.chart_ui.draw.busy(), "dragged");
    let was = get(&d, line).pts.clone();
    let bars = unload(&mut d);
    d.frame(vec![]);
    d.frame(vec![button(to, false)]);
    d.app.chart.bars = bars;
    d.frame(vec![]);
    assert!(!d.app.chart_ui.draw.busy());
    let (a, b) = (d.at(0.7, 0.8), d.at(0.8, 0.9));
    d.drag(a, b);
    assert_eq!(get(&d, line).pts, was);
    assert_eq!(d.app.panics, 0);
}
