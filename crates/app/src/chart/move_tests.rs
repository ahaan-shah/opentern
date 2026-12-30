//! Moves made by hand stay, whatever bars come in after them (issue #181).

use super::{Chart, style::SeriesKind};
use crate::drive::Driver;
use egui::{Key, Modifiers};
use opentern_core::{Bar, Timeframe};
use opentern_data::{Event, Status};

/// How far the right edge is past the newest bar.
fn ahead(c: &Chart) -> f64 {
    c.view.right - c.last_index()
}

/// The source's bars again, `more` newer ones after them.
fn bars_again(c: &mut Chart, more: usize) {
    let mut bars = c.raw.clone();
    let last = *bars.last().unwrap();
    let step = c.tf.millis().unwrap();
    bars.extend((1..=more as i64).map(|k| Bar {
        time: last.time + k * step,
        ..last
    }));
    c.apply(Event::Bars {
        chart: c.id,
        bars,
        complete: true,
    });
}

fn settle(d: &mut Driver) {
    for _ in 0..30 {
        d.frame(vec![]);
    }
}

/// Switches to `tf`, its bars in.
fn go(d: &mut Driver, tf: &str) {
    let tf = Timeframe::parse(tf).unwrap();
    d.app.set_interval(tf);
    d.wait(|a| a.chart.tf == tf && a.chart.bars.len() > 100 && a.chart.status == Status::Live);
    let c = &d.app.chart;
    assert_eq!(c.view.right, c.latest_right(), "opens at the newest bar");
}

/// After a switch the cached bars show first and the source's follow: a first
/// move into the space on the right was taken back by those.
#[test]
fn the_first_move_after_a_switch_stays() {
    let mut d = Driver::new("first-move");
    type Move = (&'static str, fn(&mut Driver));
    let moves: [Move; 5] = [
        ("dragged left", |d| d.drag(d.at(0.7, 0.4), d.at(0.4, 0.4))),
        ("dragged right", |d| d.drag(d.at(0.4, 0.4), d.at(0.7, 0.4))),
        ("wheel", |d| d.scroll(d.at(0.5, 0.4), 10.0)),
        ("right key", |d| d.key(Key::ArrowRight, Modifiers::NONE)),
        ("left key", |d| d.key(Key::ArrowLeft, Modifiers::NONE)),
    ];
    for (k, (name, by_hand)) in moves.into_iter().enumerate() {
        go(&mut d, ["1h", "4h"][k % 2]);
        let usual = d.app.chart.view.right;
        by_hand(&mut d);
        settle(&mut d);
        let (edge, w) = (ahead(&d.app.chart), d.app.chart.view.bar_w);
        assert_ne!(d.app.chart.view.right, usual, "{name} moved it");
        bars_again(&mut d.app.chart, 0);
        d.frame(vec![]);
        assert_eq!((ahead(&d.app.chart), d.app.chart.view.bar_w), (edge, w), "{name}");
        if d.app.chart.following() {
            // It follows from there.
            bars_again(&mut d.app.chart, 3);
            d.frame(vec![]);
            assert!((ahead(&d.app.chart) - edge).abs() < 1e-6, "{name}, new bars");
        }
    }
    assert_eq!(d.app.panics, 0);
}

/// The issue's own intervals. Their whole history is in view, so the chart
/// asks for more as soon as it's there, and the answer comes mid-drag.
#[test]
fn the_first_move_stays_on_months_and_years() {
    use std::time::{Duration, Instant};
    let mut d = Driver::new("first-move-years");
    let w = d.at(1.0, 0.0).x - d.at(0.0, 0.0).x;
    for (tf, count) in [("1M", 250.0), ("3M", 84.0), ("12M", 21.0)] {
        let interval = Timeframe::parse(tf).unwrap();
        for to in [0.55, 0.85] {
            go(&mut d, "4h");
            d.app.chart.view.bar_w = (w * 0.6 / count).min(20.0);
            d.app.set_interval(interval);
            let until = Instant::now() + Duration::from_secs(60);
            while d.app.chart.tf != interval || d.app.chart.bars.is_empty() {
                assert!(Instant::now() < until, "{tf}: its candles");
                std::thread::sleep(Duration::from_millis(5));
                d.frame(vec![]);
            }
            assert!(d.app.chart.asked_more, "{tf}: the chart asked for more");
            // The source's answer to that, on its way until the drag is on.
            let id = d.app.chart.id;
            let mut answer = Vec::new();
            let bars = |e: &Event| matches!(e, Event::Bars { chart, .. } if *chart == id);
            while !answer.iter().any(bars) {
                assert!(Instant::now() < until, "{tf}: the answer");
                std::thread::sleep(Duration::from_millis(5));
                answer.extend(d.app.hub.poll());
            }
            let opened = ahead(&d.app.chart);
            let (from, to) = (d.at(0.7, 0.4), d.at(to, 0.4));
            let halfway = from + (to - from) * 0.5;
            d.move_to(from);
            d.frame(vec![Driver::button(from, true)]);
            for k in 1..=4 {
                let p = from + (halfway - from) * (k as f32 / 4.0);
                d.frame(vec![egui::Event::PointerMoved(p)]);
            }
            let moved = ahead(&d.app.chart);
            assert!((moved - opened).abs() > 1.0, "{tf} moved: {opened} {moved}");
            for e in answer.into_iter().filter(bars) {
                d.app.chart.apply(e);
            }
            d.frame(vec![]);
            let now = ahead(&d.app.chart);
            assert!((now - moved).abs() < 1e-6, "{tf}, more came: {opened} {moved} {now}");
            d.frame(vec![egui::Event::PointerMoved(to)]);
            d.frame(vec![Driver::button(to, false)]);
            let end = ahead(&d.app.chart);
            assert!(
                (end - opened).abs() > (moved - opened).abs() + 1.0,
                "{tf} goes on: {moved} {end}"
            );
            settle(&mut d);
            assert!((ahead(&d.app.chart) - end).abs() < 1e-6, "{tf} stays");
        }
    }
    assert_eq!(d.app.panics, 0);
}

/// The same for older bars, another chart type and dividends, and a workspace
/// comes back to where it was.
#[test]
fn the_space_on_the_right_stays() {
    let mut d = Driver::new("space-stays");
    d.wait(|a| a.chart.bars.len() > 100 && a.chart.status == Status::Live);
    d.drag(d.at(0.7, 0.4), d.at(0.4, 0.4));
    let c = &mut d.app.chart;
    let edge = ahead(c);
    assert!(edge > c.latest_right() - c.last_index() + 5.0, "{edge}");
    let same = |c: &Chart, what: &str| assert!((ahead(c) - edge).abs() < 1e-3, "{what}: {} {edge}", ahead(c));
    let mut older = c.raw.clone();
    let (first, step) = (older[0], c.tf.millis().unwrap());
    older.splice(
        0..0,
        (1..=40).rev().map(|k| Bar {
            time: first.time - k * step,
            ..first
        }),
    );
    c.apply(Event::Bars {
        chart: c.id,
        bars: older,
        complete: true,
    });
    same(c, "older bars");
    for kind in [SeriesKind::HeikinAshi, SeriesKind::Renko, SeriesKind::Candles] {
        c.style.kind = kind;
        c.style_changed();
        same(c, "another type");
    }
    c.set_adj(true);
    same(c, "ADJ");
    c.set_adj(false);
    let view = c.saved_view().expect("a view");
    let bars = c.raw.clone();
    c.bars.clear();
    c.raw.clear();
    c.pending_view = Some(view);
    c.apply(Event::Bars {
        chart: c.id,
        bars,
        complete: true,
    });
    same(c, "back in the workspace");
    // At the usual margin nothing more is saved.
    c.view.right = c.latest_right();
    assert_eq!(c.saved_view().map(|v| (v.right_time, v.ahead)), Some((None, None)));
}

/// Scrolled back, another chart type shows the same days; it kept the count
/// of bars, which are other days in bricks.
#[test]
fn another_chart_type_shows_the_same_days() {
    let mut d = Driver::new("type-same-days");
    d.wait(|a| a.chart.bars.len() > 300 && a.chart.status == Status::Live);
    let c = &mut d.app.chart;
    c.view.right = c.last_index() - 150.0;
    let edge = |c: &Chart| c.bars[c.view.right as usize].time;
    let (was, right) = (edge(c), c.view.right);
    for kind in [SeriesKind::Renko, SeriesKind::LineBreak, SeriesKind::HeikinAshi] {
        c.style.kind = kind;
        c.style_changed();
        // The first brick or line from then on.
        let first = c.bars.iter().map(|b| b.time).find(|t| *t >= was).unwrap();
        assert_eq!(edge(c), first, "{kind:?}");
        c.style.kind = SeriesKind::Candles;
        c.style_changed();
        c.view.right = right;
    }
}

/// Months come back scrolled where they were: they came back at the newest.
#[test]
fn a_monthly_chart_keeps_its_place() {
    let mut d = Driver::new("months-place");
    d.app.set_interval(Timeframe::parse("1M").unwrap());
    d.wait(|a| a.chart.tf.label() == "1M" && a.chart.bars.len() > 40 && a.chart.status == Status::Live);
    let c = &mut d.app.chart;
    c.view.right = c.last_index() - 20.5;
    let right = c.view.right;
    let view = c.saved_view().expect("a view");
    let bars = c.raw.clone();
    c.bars.clear();
    c.raw.clear();
    c.pending_view = Some(view);
    c.apply(Event::Bars {
        chart: c.id,
        bars,
        complete: true,
    });
    assert!((c.view.right - right).abs() < 1e-3, "{} {right}", c.view.right);
}

/// A date range is fitted on every frame while its bars load: a move made
/// meanwhile ends that, on the chart and on its price scale.
#[test]
fn a_move_while_a_range_loads_stays() {
    let mut d = Driver::new("range-move");
    d.wait(|a| a.chart.bars.len() > 100 && a.chart.status == Status::Live);
    let loading = |d: &mut Driver| {
        d.app.chart.status = Status::Loading;
        d.app.chart.fit_days = Some(-1);
        d.frame(vec![]);
        assert_eq!(d.app.chart.fit_days, Some(-1), "fitted until its bars are in");
    };
    loading(&mut d);
    d.drag(d.at(0.4, 0.4), d.at(0.7, 0.4));
    let right = d.app.chart.view.right;
    assert!(right < d.app.chart.latest_right() - 5.0, "moved back");
    settle(&mut d);
    assert_eq!((d.app.chart.view.right, d.app.chart.fit_days), (right, None));
    loading(&mut d);
    d.key(Key::ArrowLeft, Modifiers::NONE);
    settle(&mut d);
    assert_eq!(d.app.chart.view.right, d.app.chart.latest_right() - 1.0, "a key");
    loading(&mut d);
    let scale = d.at(1.0, 0.5) + egui::vec2(12.0, 0.0);
    d.drag(scale, scale + egui::vec2(0.0, 60.0));
    settle(&mut d);
    assert!(!d.app.chart.panes[0].scale.auto, "the price scale");
    assert_eq!(d.app.panics, 0);
}
