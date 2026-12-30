//! Issue #167: typing a text straight away, its own colour, tools that
//! remember their look, callouts moved by their bubble, and what a take
//! profit or stop loss would bring.

use super::draw::{DrawStyle, Drawing, Tool};
use crate::drive::Driver;
use crate::i18n::tr;
use crate::icons::ph;
use egui::{Event, Key, Modifiers, vec2};
use opentern_series::Rgba;

fn last(d: &Driver) -> Drawing {
    d.app.chart.drawings.last().expect("a drawing").clone()
}

fn typed(d: &mut Driver, text: &str) {
    for c in text.chars() {
        d.frame(vec![Event::Text(c.into())]);
    }
    d.frame(vec![]);
}

/// Placed, by clicks or by its shortcut: what's typed next goes into it,
/// and no shortcut (or symbol search) takes any of it.
#[test]
fn a_new_text_is_typed_straight_away() {
    let mut d = Driver::new("type-at-once");
    for tool in [Tool::Text, Tool::Callout] {
        d.pick(tool);
        for k in 0..tool.points() {
            d.click(d.at(0.3 + 0.2 * k as f32, 0.4 + 0.1 * k as f32));
        }
        typed(&mut d, "buy /1h");
        assert_eq!((last(&d).tool, last(&d).text.as_str()), (tool, "buy /1h"));
        assert!(d.app.modal.is_none(), "nothing opened");
        d.key(Key::Enter, Modifiers::NONE);
        d.frame(vec![]);
        assert!(d.ctx.memory(|m| m.focused().is_none()), "Enter is done with it");
        d.key(Key::Escape, Modifiers::NONE);
        assert_eq!(d.app.layout.tool, Tool::Cross);
    }
    let n = d.app.chart.drawings.len();
    d.app.chart_ui.draw.select(None);
    d.move_to(d.at(0.6, 0.7));
    d.app.pick_tool(Tool::Text);
    d.app.chart_ui.draw.place_now = true;
    d.frame(vec![]);
    typed(&mut d, "here");
    assert_eq!((d.app.chart.drawings.len(), last(&d).text.as_str()), (n + 1, "here"));
    // One picked later doesn't take the keys by itself.
    d.key(Key::Enter, Modifiers::NONE);
    d.pick(Tool::Cross);
    d.app.chart_ui.draw.select(None);
    d.frame(vec![]);
    let id = last(&d).id;
    d.app.chart_ui.draw.select(Some(id));
    for _ in 0..3 {
        d.frame(vec![]);
    }
    assert!(!d.ctx.egui_wants_keyboard_input());
    assert_eq!(d.app.panics, 0);
}

fn read(json: serde_json::Value) -> Drawing {
    serde_json::from_value(json).unwrap()
}

/// A see-through outline leaves the text as it was; the text's hue follows
/// the outline until it has one of its own. Drawings saved before read and
/// save the same.
#[test]
fn a_shapes_text_keeps_its_colour() {
    let old = serde_json::json!({"id": 1, "tool": "Rectangle", "text": "Zone",
        "pts": [{"t": 0, "p": 1.0}, {"t": 1, "p": 2.0}], "style": {"color": 0x2962FFFFu32}});
    let mut r = read(old);
    let blue = r.style.color;
    assert_eq!((r.style.text_color, r.style.text_color()), (None, blue), "as before");
    let again = read(serde_json::to_value(&r).unwrap());
    assert_eq!(again, r);
    // Another colour: the text goes with it, as it did.
    let red = Rgba::hex(0xFF0000);
    r.set_color(red);
    assert_eq!((r.style.text_color, r.style.text_color()), (None, red));
    // The outline dragged to nothing, a step at a time.
    for t in [10, 60, 100] {
        r.set_color(red.transp(t));
    }
    assert_eq!(r.style.color.a(), 0);
    assert_eq!(r.style.text_color(), red, "the text is still there");
    r.set_color(blue);
    assert_eq!(r.style.text_color(), red, "its own from then on");
    // The Text tool's colour is its text's, see-through or not.
    let mut t = Drawing {
        tool: Tool::Text,
        style: DrawStyle::for_tool(Tool::Text),
        ..r
    };
    t.set_color(red.transp(50));
    assert_eq!((t.style.text_color, t.style.color), (None, red.transp(50)));
}

/// The next drawing of a tool starts as the last one was set up: its look,
/// not its text, lock or intervals. After a restart too, and Reset to
/// default still brings back the standard one.
#[test]
fn a_tool_remembers_how_it_was_set_up() {
    let mut d = Driver::new("tool-remembers");
    let rect = |d: &mut Driver, y: f32| {
        d.pick(Tool::Rectangle);
        d.click(d.at(0.2, y));
        d.click(d.at(0.4, y + 0.15));
        d.pick(Tool::Cross);
        let new = last(d);
        d.app.chart_ui.draw.select(Some(new.id));
        d.frame(vec![]);
        new
    };
    let one = rect(&mut d, 0.2);
    assert_eq!(one.style, DrawStyle::for_tool(Tool::Rectangle));
    // Its width, from the bar.
    let width = one.style.width;
    let label = crate::i18n::trf!("{}px", width);
    let at = d.text_rect(&label).expect("the width button").center();
    d.click(at);
    d.frame(vec![]);
    assert_eq!(last(&d).style.width, width + 1);
    d.app.edit_drawing(one.id, |x| {
        x.text = "Mine".into();
        x.locked = true;
        x.visible_on = Some(super::draw::Visibility::only(
            opentern_core::Timeframe::parse("1h").unwrap(),
        ));
    });
    let two = rect(&mut d, 0.5);
    assert_eq!(two.style.width, width + 1, "as the last one");
    assert_eq!((two.text.as_str(), two.locked, two.visible_on), ("", false, None));
    // A callout's wrap, by its button.
    let callout = |d: &mut Driver, x: f32| {
        d.pick(Tool::Callout);
        d.click(d.at(x, 0.3));
        d.click(d.at(x + 0.15, 0.7));
        d.key(Key::Enter, Modifiers::NONE);
        d.pick(Tool::Cross);
        let new = last(d);
        d.app.chart_ui.draw.select(Some(new.id));
        d.frame(vec![]);
        new
    };
    let c = callout(&mut d, 0.3);
    assert_eq!(c.style.wrap, None);
    let at = d.text_rect(ph::ARROW_U_DOWN_LEFT).expect("Wrap text").center();
    d.click(at);
    d.frame(vec![]);
    assert!(last(&d).style.wrap.is_some());
    assert!(callout(&mut d, 0.6).style.wrap.is_some(), "the next one wraps");
    // How far a text is turned isn't its look.
    let turned = DrawStyle {
        angle: 45.0,
        font: 28,
        ..DrawStyle::for_tool(Tool::Text)
    };
    d.app.remember_drawing_style(Tool::Text, &turned);
    let kept = &d.app.draw_styles[&Tool::Text];
    assert_eq!((kept.angle, kept.font), (0.0, 28));
    // Kept over a restart.
    let dir = d.dir.clone();
    d.app.on_exit_for_tests();
    std::mem::forget(d);
    let mut d = Driver::open(dir);
    assert_eq!(d.app.draw_styles[&Tool::Rectangle].width, width + 1);
    // Reset to default, from the bar's menu: the next one is standard.
    d.wait(|a| !a.chart.bars.is_empty());
    d.app.chart_ui.draw.select(Some(two.id));
    d.frame(vec![]);
    d.frame(vec![]);
    let at = d.text_rect(ph::PALETTE).expect("Template").center();
    d.click(at);
    let at = d.text_rect(tr("Reset to default")).expect("Reset to default").center();
    d.click(at);
    d.frame(vec![]);
    assert!(!d.app.draw_styles.contains_key(&Tool::Rectangle));
    assert_eq!(rect(&mut d, 0.8).style, DrawStyle::for_tool(Tool::Rectangle));
    assert_eq!(d.app.panics, 0);
}

/// Held anywhere on its bubble a callout moves the bubble alone, from
/// where it's held; its anchor moves alone, and its tail moves both.
#[test]
fn a_callout_moves_by_its_bubble() {
    let mut d = Driver::new("callout-bubble");
    d.pick(Tool::Callout);
    let (tip, mid) = (d.at(0.3, 0.7), d.at(0.6, 0.3));
    d.click(tip);
    d.click(mid);
    typed(&mut d, "Watch this level");
    d.key(Key::Enter, Modifiers::NONE);
    d.pick(Tool::Cross);
    let was = last(&d);
    let by = vec2(-80.0, 40.0);
    // Off its middle: a grab there used to jump, or move both.
    let grab = mid + vec2(30.0, 6.0);
    d.drag(grab, grab + by);
    let now = last(&d);
    assert_eq!(now.pts[0], was.pts[0], "the anchor stays");
    assert!(now.pts[1].t < was.pts[1].t && now.pts[1].p < was.pts[1].p);
    // By as much as the pointer went, a bar's width at most off.
    let per_px = {
        let s = &d.app.chart.panes[0].scale;
        (s.hi - s.lo) / f64::from(d.app.chart_ui.main_rect.height())
    };
    let fell = (was.pts[1].p - now.pts[1].p) / per_px;
    assert!((fell - 40.0).abs() < 3.0, "{fell}");
    // The anchor by itself.
    d.drag(tip, tip + vec2(0.0, -50.0));
    let then = last(&d);
    assert_eq!(then.pts[1], now.pts[1], "the bubble stays");
    assert!(then.pts[0].p > now.pts[0].p);
    // The tail, half way: both, by the same.
    let (a, b) = (tip + vec2(0.0, -50.0), mid + by);
    let half = a + (b - a) * 0.4;
    d.drag(half, half + vec2(0.0, 40.0));
    let both = last(&d);
    let moved = [0, 1].map(|k| then.pts[k].p - both.pts[k].p);
    assert!(
        moved[0] > 0.0 && (moved[0] - moved[1]).abs() < moved[0] * 1e-6,
        "{moved:?}"
    );
    // One undo each.
    d.app.undo_step();
    assert_eq!(last(&d).pts, then.pts);
    assert_eq!(d.app.panics, 0);
}

/// A take profit and a stop loss say what they'd bring: long and short,
/// part of the position, and where a line is being dragged.
#[test]
fn exits_show_what_they_would_bring() {
    use opentern_engine::paper::{Kind, Ticket};
    let mut d = Driver::new("exit-labels");
    d.frame(vec![]);
    let id = d.app.chart.symbol.id.clone();
    let place = |d: &mut Driver, buy: bool, qty: f64, tp: f64, sl: f64| {
        let t = Ticket {
            currency: d.app.currency_of(&id),
            symbol: id.clone(),
            buy,
            qty,
            kind: Kind::Market,
            take_profit: Some(tp),
            stop_loss: Some(sl),
        };
        d.app.paper.account.place(t, Some(100.0), 0).expect("placed");
        d.app.paper_lines();
    };
    let shown = |d: &Driver, take_profit: bool| {
        let l = d
            .app
            .chart
            .paper
            .iter()
            .find(|l| l.exit.is_some_and(|e| e.take_profit == take_profit));
        let l = l.expect("its line").clone();
        (l.text(l.price), l)
    };
    d.app.paper.account = Default::default();
    d.app.paper.account.slippage_pct = 0.0;
    place(&mut d, true, 2.0, 110.0, 95.0);
    let (tp, line) = shown(&d, true);
    assert!(tp.starts_with("TP ") && tp.ends_with("  +20.00"), "{tp}");
    assert!(line.text(120.0).ends_with("  +40.00"), "follows a drag");
    let sl = shown(&d, false).0;
    assert!(sl.starts_with("SL ") && sl.ends_with("  −10.00"), "{sl}");
    // Half of it sold since: they close what's left.
    d.app.paper.account.positions[0].qty = 1.0;
    d.app.paper_lines();
    assert!(shown(&d, true).0.ends_with("  +10.00"));
    // Part of it: only that part.
    d.app.paper.account.positions[0].qty = 5.0;
    d.app.paper_lines();
    assert!(shown(&d, true).0.ends_with("  +20.00"));
    // A short gains as the price falls.
    d.app.paper.account = Default::default();
    d.app.paper.account.slippage_pct = 0.0;
    place(&mut d, false, 3.0, 90.0, 104.0);
    assert!(shown(&d, true).0.ends_with("  +30.00"));
    assert!(shown(&d, false).0.ends_with("  −12.00"));
    // An ordinary order says nothing of the kind.
    d.app
        .chart
        .paper
        .iter()
        .filter(|l| l.exit.is_none())
        .for_each(|l| assert_eq!(l.text(1.0), l.label));
    assert_eq!(d.app.panics, 0);
}

fn focused(d: &Driver) -> bool {
    d.ctx.memory(|m| m.focused().is_some())
}

/// One line more and one less, over and over: a price comes in between.
fn lines_and_back(d: &mut Driver, name: &str) {
    typed(d, "A");
    for n in 2..=9 {
        d.key(Key::Enter, Modifiers::SHIFT);
        typed(d, "A");
        let mut bar = *d.app.chart.raw.last().unwrap();
        bar.close *= 1.001;
        let chart = d.app.chart.id;
        d.app.chart.apply(opentern_data::Event::Tick { chart, bar });
        d.frame(vec![]);
        assert_eq!(last(d).text, vec!["A"; n].join("\n"), "{name}, {n} lines");
        assert!(focused(d), "{name}, {n} lines");
    }
    for n in (2..=8).rev() {
        d.key(Key::Backspace, Modifiers::NONE);
        d.key(Key::Backspace, Modifiers::NONE);
        d.frame(vec![]);
        assert_eq!(last(d).text, vec!["A"; n].join("\n"), "{name}, back to {n}");
    }
}

/// Issue #183: a callout lost the keyboard at its sixth line, and going back
/// to the fifth, where its box starts to scroll. Every tool with text, in the
/// bar and in the Text panel.
#[test]
fn typing_keeps_the_keyboard_on_any_number_of_lines() {
    let mut d = Driver::new("lines-focus");
    d.wait(|a| a.chart.bars.len() > 100);
    let tools = [
        Tool::Callout,
        Tool::Text,
        Tool::ArrowUp,
        Tool::ArrowDown,
        Tool::TrendLine,
        Tool::Rectangle,
    ];
    for (k, tool) in tools.into_iter().enumerate() {
        let name = format!("{tool:?}");
        d.pick(tool);
        let y = 0.35 + 0.05 * k as f32;
        for p in 0..tool.points() {
            d.click(d.at(0.3 + 0.2 * p as f32, y + 0.1 * p as f32));
        }
        d.pick(Tool::Cross);
        let id = last(&d).id;
        assert_eq!(last(&d).tool, tool);
        d.app.chart_ui.draw.select(Some(id));
        d.frame(vec![]);
        d.frame(vec![]);
        if tool.carries_text() {
            let open = d.text_rect(ph::TEXT_T).expect("the Text button").center();
            d.click(open);
            d.frame(vec![]);
        } else if !focused(&d) {
            // (An arrow's box, or one let go of by picking the cursor.)
            let boxes = d.text_rects(tr("Text"));
            let top = boxes.into_iter().min_by(|a, b| a.top().total_cmp(&b.top()));
            d.click(top.expect("the text's box").center());
        }
        assert!(focused(&d), "{name} is typed in");
        lines_and_back(&mut d, &name);
        // Several lines pasted at once, and long ones that wrap.
        d.frame(vec![Event::Paste("\none\ntwo\nthree\nfour\nfive\nsix".into())]);
        d.frame(vec![]);
        typed(&mut d, "!");
        assert!(last(&d).text.ends_with("six!"), "{name}: {}", last(&d).text);
        d.key(Key::A, Modifiers::COMMAND);
        typed(&mut d, &"word ".repeat(40));
        assert_eq!(last(&d).text, "word ".repeat(40), "{name}, wrapped");
        d.key(Key::Enter, Modifiers::NONE);
        d.frame(vec![]);
        assert!(!focused(&d), "{name}: Enter is done with it");
        assert_eq!(d.app.chart.drawings.len(), k + 1, "nothing was deleted");
        assert!(d.app.modal.is_none());
        d.app.chart_ui.draw.select(None);
        d.frame(vec![]);
    }
    assert_eq!(d.app.panics, 0);
}

/// An empty Text panel took the keyboard back on every frame: Escape and
/// Enter couldn't leave it.
#[test]
fn an_empty_text_panel_can_be_left() {
    let mut d = Driver::new("text-panel-left");
    d.pick(Tool::TrendLine);
    d.click(d.at(0.3, 0.3));
    d.click(d.at(0.6, 0.6));
    d.pick(Tool::Cross);
    let id = last(&d).id;
    for key in [Key::Enter, Key::Escape] {
        d.app.chart_ui.draw.select(Some(id));
        d.frame(vec![]);
        d.frame(vec![]);
        let open = d.text_rect(ph::TEXT_T).expect("the Text button").center();
        d.click(open);
        d.frame(vec![]);
        assert!(focused(&d), "typed in straight away");
        d.key(key, Modifiers::NONE);
        d.frame(vec![]);
        d.frame(vec![]);
        assert!(!focused(&d), "{key:?} leaves it");
        // Closed, so the next one starts afresh.
        d.app.chart_ui.draw.select(None);
        d.frame(vec![]);
    }
    assert_eq!(d.app.panics, 0);
}

/// Undo while typing stays in that drawing's own text: it brought back the
/// text of the one typed in before.
#[test]
fn undo_while_typing_keeps_to_its_own_drawing() {
    let mut d = Driver::new("text-own-undo");
    // (The field keeps a step once the text has stood for a second.)
    let rest = |d: &mut Driver| {
        for _ in 0..120 {
            d.frame(vec![]);
        }
    };
    let place = |d: &mut Driver, x: f32| {
        d.pick(Tool::Text);
        d.click(d.at(x, 0.5));
    };
    place(&mut d, 0.3);
    typed(&mut d, "first");
    rest(&mut d);
    d.key(Key::Enter, Modifiers::NONE);
    place(&mut d, 0.6);
    for _ in 0..3 {
        d.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(last(&d).text, "", "another drawing's");
    }
    typed(&mut d, "second");
    rest(&mut d);
    d.key(Key::Enter, Modifiers::NONE);
    let id = last(&d).id;
    d.app.chart_ui.draw.select(Some(id));
    d.app.delete_selected_drawing();
    d.frame(vec![]);
    // The deleted one's id is the next one's.
    place(&mut d, 0.6);
    assert_eq!(last(&d).id, id);
    for _ in 0..3 {
        d.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(last(&d).text, "", "a deleted one's");
    }
    assert_eq!(d.app.chart.drawings[0].text, "first");
    assert_eq!(d.app.panics, 0);
}

/// The same between drawings that are already there: each symbol, and each
/// chart, counts its drawings from 1.
#[test]
fn undo_in_a_text_never_brings_another_symbols() {
    undo_between_drawings(false);
}

#[test]
fn undo_in_a_text_never_brings_another_charts() {
    undo_between_drawings(true);
}

fn undo_between_drawings(charts: bool) {
    use crate::multi::Grid;
    let rest = |d: &mut Driver| {
        for _ in 0..120 {
            d.frame(vec![]);
        }
    };
    // The text's box in the bar, on the row of the tool's name.
    let click_box = |d: &mut Driver, text: &str| {
        let name = d.text_rect(tr("Callout")).expect("the bar").center();
        let on_row = |r: &egui::Rect| (r.center().y - name.y).abs() < 14.0 && r.left() > name.x;
        let at = d.text_rects(text).into_iter().find(on_row).expect("the box").center();
        d.click(at);
        d.frame(vec![]);
        assert!(d.ctx.egui_wants_keyboard_input());
    };
    let place = |d: &mut Driver, text: &str| {
        d.pick(Tool::Callout);
        d.click(d.at(0.3, 0.8));
        d.click(d.at(0.5, 0.6));
        typed(d, text);
        d.key(Key::Enter, Modifiers::NONE);
        d.pick(Tool::Cross);
        d.frame(vec![]);
    };
    let sym = |t: &str| {
        let list = opentern_core::starter_watchlist();
        list.into_iter().find(|s| s.ticker() == t).unwrap()
    };
    let mut d = Driver::new(if charts {
        "text-undo-charts"
    } else {
        "text-undo-symbols"
    });
    if charts {
        d.app.set_grid(Grid::TwoCols);
        d.app.with_slot(1, |a| a.open_symbol(sym("ETHUSDT")));
    }
    let go = |d: &mut Driver, t: &str| {
        if charts {
            d.app.activate(usize::from(t == "ETHUSDT"));
        } else {
            d.app.pick_symbol(sym(t));
        }
        d.wait(|a| a.chart.symbol.ticker() == t && !a.chart.bars.is_empty());
    };
    for (t, text) in [("BTCUSDT", "bitcoin"), ("ETHUSDT", "ether")] {
        go(&mut d, t);
        place(&mut d, text);
        assert_eq!((last(&d).id, last(&d).text.as_str()), (1, text));
    }
    let select = |d: &mut Driver| {
        d.app.chart_ui.draw.select(Some(1));
        d.frame(vec![]);
        d.frame(vec![]);
    };
    // Typed in one that's there, long enough for undo to keep it.
    go(&mut d, "BTCUSDT");
    select(&mut d);
    click_box(&mut d, "bitcoin");
    d.key(Key::End, Modifiers::NONE);
    rest(&mut d);
    typed(&mut d, " up");
    rest(&mut d);
    assert_eq!(last(&d).text, "bitcoin up");
    go(&mut d, "ETHUSDT");
    select(&mut d);
    click_box(&mut d, "ether");
    for _ in 0..3 {
        d.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(last(&d).text, "ether", "two charts: {charts}");
    }
    // Its own typing still goes back.
    d.key(Key::End, Modifiers::NONE);
    rest(&mut d);
    typed(&mut d, " too");
    rest(&mut d);
    assert_eq!(last(&d).text, "ether too");
    d.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(last(&d).text, "ether");
    go(&mut d, "BTCUSDT");
    assert_eq!(last(&d).text, "bitcoin up");
    assert_eq!(d.app.panics, 0);
}
