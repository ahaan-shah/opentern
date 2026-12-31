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
        "pre_market_label_color",
        "after_hours_label_color",
        "overnight_label_color",
    ] {
        assert!(old.as_object_mut().unwrap().remove(k).is_some(), "{k}");
    }
    assert_eq!(serde_json::from_value::<ChartStyle>(old).unwrap(), s);
}

/// A look with a background and a label colour picked for each of the hours.
fn picked() -> (ChartStyle, [(Rgba, Rgba); 3]) {
    let picks = [
        (Rgba::hex(0x26C6DA), Rgba::hex(0xFFEB3B)),
        (Rgba::hex(0xE91E63), Rgba::hex(0x00897B)),
        (Rgba::hex(0x7CB342), Rgba::hex(0xFF7043)),
    ];
    let s = ChartStyle {
        pre_market_color: Some(picks[0].0),
        pre_market_label_color: Some(picks[0].1),
        after_hours_color: Some(picks[1].0),
        after_hours_label_color: Some(picks[1].1),
        overnight_color: Some(picks[2].0),
        overnight_label_color: Some(picks[2].1),
        ..Default::default()
    };
    (s, picks)
}

/// The background's colour is the stripes' alone, as faint as ever, and the
/// label's is everything else's; both are saved (layouts and templates hold
/// this JSON), and each theme keeps its own like the canvas's.
#[test]
fn the_two_colours_are_apart() {
    let (dark, light) = (Theme::by_look("Tern Dark"), Theme::by_look("Tern Light"));
    let (mut s, picks) = picked();
    s.follow_theme(&dark);
    for (e, (background, label)) in HOURS.into_iter().zip(picks) {
        assert_eq!(s.session_color(&dark, e), c32(label));
        let (r, g, b) = (background.r(), background.g(), background.b());
        assert_eq!(
            s.session_stripe(e),
            Color32::from_rgba_unmultiplied(r, g, b, 0x14),
            "as faint"
        );
    }
    let back: ChartStyle = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert_eq!(back, s);
    // A chart template too, saved as the Template menu does.
    let mut d = Driver::new("session-template");
    let kind = crate::dialogs::TemplateKind::Chart;
    d.app.save_template(kind, "Hours", false, Some(&s));
    let json = d.app.store.templates("chart")[0].json.clone();
    let saved: ChartStyle = serde_json::from_str(&json).unwrap();
    assert_eq!(saved.colors(), s.colors());
    // One alone leaves the other the theme's.
    let usual = ChartStyle::default();
    let one = ChartStyle {
        overnight_label_color: Some(picks[2].1),
        ..usual.clone()
    };
    assert_eq!(
        one.session_stripe(Extended::Night),
        usual.session_stripe(Extended::Night)
    );
    assert_eq!(one.session_color(&dark, Extended::Night), c32(picks[2].1));
    // Another theme has its own, and they come back, from a file too.
    s.follow_theme(&light);
    assert_eq!(s.colors(), ThemeColors::of(&light), "the light theme's own");
    let mut s: ChartStyle = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    s.follow_theme(&dark);
    assert_eq!(s, back, "and back");
}

/// A colour saved when one did both (never in a release) is the
/// background's, here and among the other themes' colours; the label is the
/// theme's again.
#[test]
fn one_colour_from_before_is_the_backgrounds() {
    let (dark, light) = (Theme::by_look("Tern Dark"), Theme::by_look("Tern Light"));
    let (mut s, picks) = picked();
    s.follow_theme(&dark);
    let kept = s.colors();
    s.by_theme.insert(light.look(), kept);
    let mut old = serde_json::to_value(&s).unwrap();
    let strip = |v: &mut serde_json::Value| {
        for k in [
            "pre_market_label_color",
            "after_hours_label_color",
            "overnight_label_color",
        ] {
            assert!(v.as_object_mut().unwrap().remove(k).is_some(), "{k}");
        }
    };
    strip(&mut old);
    strip(&mut old["by_theme"][light.look()]);
    let mut s: ChartStyle = serde_json::from_value(old).unwrap();
    for t in [&dark, &light] {
        s.follow_theme(t);
        for (e, (background, _)) in HOURS.into_iter().zip(picks) {
            assert_eq!(s.session_background(e), background);
            assert_eq!(s.session_color(t, e), extended_color(t, e));
        }
    }
}

/// On the chart: a stripe behind the bars in the one, the price's label and
/// line, the icon and the name in the other.
#[test]
fn the_chart_paints_the_label_and_the_background_apart() {
    let (style, picks) = picked();
    let mut d = on("session-colours", "NASDAQ:AAPL");
    for (e, (background, label)) in HOURS.into_iter().zip(picks) {
        d.app.chart.still_session = Some(e);
        let theme = d.app.t();
        let mut s = style.clone();
        s.follow_theme(&theme);
        d.app.set_chart_style(s);
        for ext in [false, true] {
            d.app.set_ext(ext);
            d.wait(|a| !a.chart.bars.is_empty());
            // The scale moves to make room for the price.
            for _ in 0..60 {
                d.frame(vec![]);
            }
            let (mut fills, mut dots, mut texts) = (Vec::new(), Vec::new(), Vec::new());
            for x in d.shapes() {
                match x {
                    egui::Shape::Rect(r) => fills.push(r.fill),
                    egui::Shape::Circle(c) => dots.push(c.fill),
                    egui::Shape::Text(t) => {
                        let ink = t.override_text_color.unwrap_or_else(|| {
                            let c = t
                                .galley
                                .job
                                .sections
                                .first()
                                .map_or(t.fallback_color, |s| s.format.color);
                            if c == Color32::PLACEHOLDER { t.fallback_color } else { c }
                        });
                        texts.push((t.galley.text().to_string(), ink));
                    }
                    _ => {}
                }
            }
            // Made opaque, a colour can come back a step off.
            let has = |all: &[Color32], c: Color32| {
                all.iter()
                    .any(|x| x.to_array().iter().zip(c.to_array()).all(|(a, b)| a.abs_diff(b) <= 1))
            };
            let what = format!("{e:?}, extended hours {ext}");
            let name = tr(e.label());
            let icon = crate::chart::extended_icon(e);
            for text in [name, icon] {
                assert!(texts.contains(&(text.to_string(), c32(label))), "{text}: {what}");
            }
            // Beside the bars only while theirs don't show.
            assert_eq!(
                has(&fills, c32(label)),
                d.app.chart.extended_beside().is_some(),
                "the label: {what}"
            );
            assert_eq!(
                has(&dots, c32(label)),
                d.app.chart.extended_beside().is_some(),
                "the line: {what}"
            );
            assert!(!fills.contains(&c32(background)), "{what}");
            let stripe = d.app.chart.style.session_stripe(e);
            assert_eq!(fills.contains(&stripe), ext, "the stripe: {what}");
            assert!(!fills.contains(&ChartStyle::default().session_stripe(e)), "{what}");
        }
    }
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
    s.overnight_label_color = Some(Rgba::hex(0xFF7043));
    d.app.set_chart_style(s);
    d.frame(vec![]);
    let dir = d.dir.clone();
    d.app.on_exit_for_tests();
    std::mem::forget(d);
    let mut d = Driver::open(dir);
    d.frame(vec![]);
    assert!(!d.app.chart.style.show_session);
    assert_eq!(d.app.chart.style.overnight_color, Some(Rgba::hex(0x26C6DA)));
    assert_eq!(d.app.chart.style.overnight_label_color, Some(Rgba::hex(0xFF7043)));
    // Back to the usual ones: the row's "Theme".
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
    // Which swatch is which, on hover; each sets its own.
    let tip = tr("Price label, line and name");
    for (x, name) in [(-51.0, tr("Background")), (-17.0, tip)] {
        let swatch = egui::pos2(theme.left() + x, label.center().y);
        d.move_to(label.center());
        for _ in 0..30 {
            d.frame(vec![]);
        }
        let before = d.text_rects(name).len();
        d.move_to(swatch);
        for _ in 0..90 {
            d.frame(vec![]);
        }
        assert_eq!(d.text_rects(name).len(), before + 1, "{name}");
        let was = d.app.chart.style.clone();
        d.click(swatch);
        for _ in 0..30 {
            d.frame(vec![]);
        }
        let head = d.text_rect(tr("Swatches")).expect("the picker");
        let grid = d
            .filled_rects()
            .into_iter()
            .map(|(r, _)| r)
            .filter(|r| (r.size() - vec2(20.0, 20.0)).length() < 0.5 && r.top() > head.bottom())
            .nth(15)
            .expect("its swatches");
        d.click(grid.center());
        let now = d.app.chart.style.clone();
        let changed = (
            now.overnight_color != was.overnight_color,
            now.overnight_label_color != was.overnight_label_color,
        );
        assert_eq!(
            changed,
            (name != tip, name == tip),
            "{name}: {swatch:?}, {head:?}, {grid:?}"
        );
        d.click(label.center());
        for _ in 0..30 {
            d.frame(vec![]);
        }
    }
    d.click(theme.center());
    assert_eq!(d.app.chart.style.overnight_color, None);
    assert_eq!(d.app.chart.style.overnight_label_color, None, "both, in one click");
    // It shows for the label's alone too.
    d.app.modal = None;
    let mut s = d.app.chart.style.clone();
    s.overnight_label_color = Some(Rgba::hex(0xFF7043));
    d.app.set_chart_style(s);
    d.app.modal = Some(Modal::ChartSettings(ChartSettings::new(&d.app).on_tab("canvas")));
    for _ in 0..20 {
        d.frame(vec![]);
    }
    for _ in 0..20 {
        d.scroll(egui::pos2(600.0, 450.0), -20.0);
    }
    let theme = d.text_rect(tr("Theme")).expect("the way back").center();
    d.click(theme);
    assert_eq!(d.app.chart.style.overnight_label_color, None);
    assert_eq!(d.app.panics, 0);
}
