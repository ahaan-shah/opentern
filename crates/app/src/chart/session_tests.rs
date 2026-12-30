//! The extended hours' name in the chart's top line, and their colours
//! (issue #175).

use super::extended_color;
use super::style::{ChartStyle, ThemeColors, c32};
use crate::drive::Driver;
use crate::i18n::{Lang, tr};
use crate::theme::{THEMES, Theme};
use egui::{Color32, Rect, vec2};
use opentern_core::calendar::Extended;
use opentern_core::{Symbol, Timeframe};
use opentern_series::Rgba;

const HOURS: [Extended; 3] = [Extended::Pre, Extended::Post, Extended::Night];

fn on(name: &str, id: &str) -> Driver {
    let mut d = Driver::new(name);
    open(&mut d, id);
    d
}

fn open(d: &mut Driver, id: &str) {
    d.app.open_symbol(Symbol::bare(id));
    d.wait(|a| a.chart.symbol.id == id && !a.chart.bars.is_empty());
}

/// The top line's texts, with where they are: what's painted in the chart
/// above and beside the legend's rows.
fn top_line(d: &mut Driver) -> Vec<(String, Rect)> {
    let main = d.app.chart_ui.main_rect;
    let area = Rect::from_min_size(main.min, vec2(main.width(), 130.0));
    d.labelled_rects()
        .into_iter()
        .filter(|(text, r, clip)| !text.is_empty() && area.contains(r.min) && clip.right() <= main.right() + 0.5)
        .map(|(text, r, _)| (text, r))
        .collect()
}

fn names(d: &mut Driver) -> Vec<Rect> {
    HOURS
        .into_iter()
        .flat_map(|e| {
            let name = tr(e.label());
            top_line(d).into_iter().filter(move |(s, _)| s == name).map(|(_, r)| r)
        })
        .collect()
}

/// Each session's name, on every interval's way of showing them: extended
/// hours off and on, daily, and the scale in percent. Not with its setting
/// off, in a replay, or on a market without extended hours.
#[test]
fn the_top_line_names_the_extended_hours() {
    let mut d = on("session-name", "NASDAQ:AAPL");
    for e in HOURS {
        d.app.chart.still_session = Some(e);
        for (ext, tf, percent) in [
            (false, "1h", false),
            (true, "1h", false),
            (false, "1D", false),
            (false, "1h", true),
        ] {
            d.app.set_interval(Timeframe::parse(tf).unwrap());
            d.app.set_ext(ext);
            d.wait(|a| !a.chart.bars.is_empty());
            d.app.chart.percent = percent;
            d.frame(vec![]);
            d.frame(vec![]);
            let icon = super::extended_icon(e);
            let line = top_line(&mut d);
            let at = |s: &str| line.iter().find(|(x, _)| x == s).map(|x| x.1);
            let (icon, name) = (at(icon).expect("the icon"), at(tr(e.label())).expect("the name"));
            assert!(
                name.left() >= icon.right() && name.left() < icon.right() + 8.0,
                "beside it"
            );
            assert!((name.center().y - icon.center().y).abs() < 3.0, "on its line");
        }
        d.app.chart.percent = false;
        // The setting off: the icon stays.
        d.app.chart.style.show_session = false;
        assert!(names(&mut d).is_empty());
        let icon = super::extended_icon(e);
        assert!(top_line(&mut d).iter().any(|(s, _)| s == icon));
        d.app.chart.style.show_session = true;
    }
    let n = d.app.chart.bars.len();
    d.app.chart.replay_from(n - 20);
    d.frame(vec![]);
    assert!(d.app.chart.replaying());
    assert!(names(&mut d).is_empty(), "in a replay");
    d.app.chart.toggle_replay();
    d.frame(vec![]);
    assert!(!names(&mut d).is_empty(), "and after it");
    for id in ["BINANCE:BTCUSDT", "NSE:RELIANCE"] {
        open(&mut d, id);
        d.app.chart.still_session = Some(Extended::Night);
        assert!(names(&mut d).is_empty(), "{id}");
    }
    assert_eq!(d.app.panics, 0);
}

/// In every language and at every width: with the name on, everything else
/// in the top line is there, on the same row and clear of the name; the
/// name is the first thing to go.
#[test]
fn the_name_takes_only_room_that_nothing_needs() {
    let mut d = on("session-tight", "NASDAQ:AAPL");
    d.app.layout.widget = None;
    let ctx = d.ctx.clone();
    let (mut shown, mut gone) = (0, 0);
    for (k, lang) in Lang::ALL.into_iter().enumerate() {
        d.app.set_language(lang, &ctx);
        d.app.chart.still_session = Some(HOURS[k % 3]);
        d.app.chart.style.show_volume = k % 2 == 1;
        // (Down and up: once gone, it waits for a little more room.)
        for w in (0..30).map(|w| if k % 4 < 2 { 29 - w } else { w }) {
            let w = 440.0 + 36.0 * w as f32 + 3.0 * k as f32;
            d.screen.x = w;
            for _ in 0..8 {
                d.frame(vec![]);
            }
            let mut line = |on: bool| {
                d.app.chart.style.show_session = on;
                d.frame(vec![]);
                d.frame(vec![]);
                top_line(&mut d)
            };
            let (without, with) = (line(false), line(true));
            let name = tr(HOURS[k % 3].label());
            let own = with.iter().find(|(s, _)| s == name).map(|x| x.1);
            let rest: Vec<_> = with.iter().filter(|(s, _)| s != name).collect();
            // (The live bar moves: labels by their place, not their figures.)
            assert_eq!(rest.len(), without.len(), "{lang:?} {w}: nothing goes");
            for (a, b) in rest.iter().zip(&without) {
                assert!(
                    (a.1.top() - b.1.top()).abs() < 0.5,
                    "{lang:?} {w}: {a:?} moved from {b:?}"
                );
            }
            match own {
                None => gone += 1,
                Some(n) => {
                    shown += 1;
                    let main = d.app.chart_ui.main_rect;
                    assert!(n.right() <= main.right() - 5.0, "{lang:?} {w}: cut off");
                    for (s, r) in &rest {
                        let same_row = (r.center().y - n.center().y).abs() < 9.0;
                        assert!(!same_row || !r.shrink(0.5).intersects(n), "{lang:?} {w}: over {s}");
                    }
                }
            }
        }
    }
    assert!(shown > 100 && gone > 15, "{shown} with it, {gone} without");
    d.app.set_language(Lang::English, &ctx);
    assert_eq!(d.app.panics, 0);
}

/// Nobody who changes nothing sees a difference: the stripes' tints and the
/// colours are those from before, in every theme.
#[test]
fn the_usual_colours_are_as_they_were() {
    let s = ChartStyle::default();
    let was = [
        [0x14, 0x0C, 0x00, 0x14],
        [0x03, 0x08, 0x14, 0x14],
        [0x0C, 0x08, 0x14, 0x14],
    ];
    for (e, [r, g, b, a]) in HOURS.into_iter().zip(was) {
        assert_eq!(s.session_stripe(e), Color32::from_rgba_premultiplied(r, g, b, a));
        for t in THEMES {
            assert_eq!(s.session_color(t, e), extended_color(t, e));
        }
    }
    // A layout or template from before opens with them, and with the name.
    let mut old = serde_json::to_value(&s).unwrap();
    for k in [
        "show_session",
        "pre_market_color",
        "after_hours_color",
        "overnight_color",
    ] {
        assert!(old.as_object_mut().unwrap().remove(k).is_some(), "{k}");
    }
    assert_eq!(serde_json::from_value::<ChartStyle>(old).unwrap(), s);
}

/// A picked colour is the icon's, the name's, the label's, the line's and
/// the stripes', which stay as faint; it's saved, and each theme keeps its
/// own like the canvas's.
#[test]
fn a_picked_colour_is_the_sessions_everywhere() {
    let pick = Rgba::hex(0x26C6DA);
    let (dark, light) = (Theme::by_look("Tern Dark"), Theme::by_look("Tern Light"));
    let mut s = ChartStyle::default();
    s.follow_theme(&dark);
    s.pre_market_color = Some(pick);
    s.after_hours_color = Some(pick);
    s.overnight_color = Some(pick);
    for e in HOURS {
        assert_eq!(s.session_color(&dark, e), c32(pick));
        assert_eq!(s.session_stripe(e).a(), 0x14, "as faint");
        assert_eq!(
            s.session_stripe(e),
            Color32::from_rgba_unmultiplied(0x26, 0xC6, 0xDA, 0x14)
        );
    }
    let back: ChartStyle = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert_eq!(back, s);
    s.follow_theme(&light);
    assert_eq!(s.colors(), ThemeColors::of(&light), "the light theme's own");
    s.follow_theme(&dark);
    assert_eq!(s.overnight_color, Some(pick), "and back");

    // On the chart: the name and the price's label, a stripe behind a bar.
    let mut d = on("session-colours", "NASDAQ:AAPL");
    d.app.chart.still_session = Some(Extended::Night);
    d.app.chart.style.overnight_color = Some(pick);
    d.app.set_ext(true);
    d.wait(|a| !a.chart.bars.is_empty());
    d.frame(vec![]);
    let fills: Vec<Color32> = d
        .shapes()
        .iter()
        .filter_map(|x| match x {
            egui::Shape::Rect(r) => Some(r.fill),
            _ => None,
        })
        .collect();
    assert!(fills.contains(&c32(pick)), "the label");
    assert!(fills.contains(&d.app.chart.style.session_stripe(Extended::Night)));
    let usual = ChartStyle::default().session_stripe(Extended::Night);
    assert!(!fills.contains(&usual), "no stripe in the old colour");
    assert_eq!(d.app.panics, 0);
}

/// The checkbox and the pickers are in Chart settings, and what they set is
/// there after a restart.
#[test]
fn chart_settings_has_the_name_and_the_colours() {
    use crate::dialogs::{ChartSettings, Modal};
    let mut d = on("session-settings", "NASDAQ:AAPL");
    d.screen = vec2(1000.0, 640.0);
    d.app.modal = Some(Modal::ChartSettings(ChartSettings::new(&d.app).on_tab("status")));
    d.frame(vec![]);
    d.frame(vec![]);
    let at = d.text_rect(tr("Session name")).expect("the checkbox").center();
    d.click(at);
    assert!(!d.app.chart.style.show_session, "at once");
    let ok = d.text_rect(tr("Ok")).unwrap().center();
    d.click(ok);
    let mut s = d.app.chart.style.clone();
    s.overnight_color = Some(Rgba::hex(0x26C6DA));
    d.app.set_chart_style(s);
    d.frame(vec![]);
    let dir = d.dir.clone();
    d.app.on_exit_for_tests();
    std::mem::forget(d);
    let mut d = Driver::open(dir);
    d.frame(vec![]);
    assert!(!d.app.chart.style.show_session);
    assert_eq!(d.app.chart.style.overnight_color, Some(Rgba::hex(0x26C6DA)));
    // Back to the usual one: its row's "Theme".
    d.screen = vec2(1000.0, 900.0);
    d.app.modal = Some(Modal::ChartSettings(ChartSettings::new(&d.app).on_tab("canvas")));
    for _ in 0..20 {
        d.frame(vec![]);
    }
    let mut row = None;
    for _ in 0..20 {
        let all = d.labelled_rects();
        let find = |s: &str| {
            all.iter()
                .filter(|x| x.0 == s && x.2.contains_rect(x.1))
                .map(|x| x.1)
                .next_back()
        };
        if let (Some(label), Some(theme)) = (find(tr("Overnight")), find(tr("Theme"))) {
            row = Some((label, theme));
            break;
        }
        d.scroll(egui::pos2(600.0, 450.0), -20.0);
    }
    let (label, theme) = row.expect("the row, with its way back");
    assert!((label.center().y - theme.center().y).abs() < 8.0);
    d.click(theme.center());
    assert_eq!(d.app.chart.style.overnight_color, None);
    assert_eq!(d.app.panics, 0);
}
