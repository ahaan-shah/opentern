//! Panels folding and opening: how even it looks and what it costs.

use super::tree::{LAST, Place};
use super::{Node, Piece, Side};
use crate::drive::Driver;
use crate::shell::{Tab, Widget};
use egui::vec2;

const WATCH: Piece = Piece::Widget(Widget::Watchlist);
const AGENT: Piece = Piece::Widget(Widget::Claude);
const EDITOR: Piece = Piece::Tab(Tab::Editor);
const SCREENER: Piece = Piece::Tab(Tab::Screener);

/// A long note (60 KB): every paragraph says which it is.
fn note() -> String {
    (0..120)
        .map(|k| {
            format!(
                "## Part {k}\n\nParagraph {k} goes on for **long enough** to wrap wherever it's shown, with `code` and a [link](x.md) in it, and then some more words so it takes several lines, wide or narrow.\n\n- Item {k} of a list that is long enough to wrap when the panel is narrow, and says a few things more after that\n- short\n\n| a | b |\n|-|-|\n| {k} | 2 |\n\n"
            )
        })
        .collect()
}

/// A desk with `a` (in front of `behind`, if any) and `b` beside it, a long
/// note open, a scripts folder with hundreds of files, and a long chat.
fn desk(name: &str, a: Piece, behind: Option<Piece>, b: Piece, side: Side) -> Driver {
    let mut d = Driver::new(name);
    d.screen = vec2(1440.0, 810.0);
    d.app.onboarding = None;
    d.app.modal = None;
    let root = d.app.scripts_dir();
    for k in 0..24 {
        let dir = root.join(format!("set{k}"));
        std::fs::create_dir_all(&dir).unwrap();
        for j in 0..20 {
            std::fs::write(dir.join(format!("s{j}.pine")), "plot(close)").unwrap();
        }
    }
    std::fs::write(root.join("n.md"), note()).unwrap();
    d.app.open_in_editor("n.md");

    d.app.long_chat(80);

    let mut n = Node::one(a);
    if let Some(p) = behind {
        n.put(p, &Place::Into(Vec::new(), LAST));
        n.bring(a);
    }
    n.put(b, &Place::Beside(Vec::new(), side));
    d.app.add_desk("Smooth", n);
    for _ in 0..90 {
        d.frame(vec![]);
    }
    d
}

const DT: f64 = 1.0 / 144.0;
/// Frames enough for a glide at that pace.
const FRAMES: usize = 60;

/// Each frame's `what` as `toggle` plays out.
fn play(d: &mut Driver, toggle: impl FnOnce(&mut Driver), n: usize, what: impl Fn(&Driver) -> f32) -> Vec<f32> {
    let mut out = vec![what(d)];
    toggle(d);
    for _ in 0..n {
        d.timed(DT, 2.0);
        out.push(what(d));
    }
    out
}

/// One way all along, in small steps, off and landing gently.
fn even(at: &[f32], what: &str) {
    let all = at[at.len() - 1] - at[0];
    assert!(all.abs() > 40.0, "{what}: it moved {all}");
    let steps: Vec<f32> = at.windows(2).map(|w| (w[1] - w[0]) / all).collect();
    assert!(steps.iter().all(|s| (-0.002..0.075).contains(s)), "{what}: {steps:?}");
    let moving: Vec<f32> = steps.iter().copied().filter(|s| s.abs() > 1e-4).collect();
    assert!(moving.len() > 28, "{what}: {} steps", moving.len());
    assert!(moving[0] < 0.03 && moving[moving.len() - 1] < 0.02, "{what}: {steps:?}");
}

fn note_area(d: &Driver) -> egui::Rect {
    d.app.editor.live.area.unwrap()
}

#[test]
fn panels_glide_evenly_both_ways_on_every_side() {
    for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
        let mut d = desk(&format!("glide-{side:?}"), EDITOR, None, WATCH, side);
        let size = move |d: &Driver| {
            if side.across() {
                note_area(d).width()
            } else {
                note_area(d).height()
            }
        };
        for (away, way) in [(true, "closing"), (false, "opening")] {
            let at = play(&mut d, |d| d.app.fold_panel(WATCH, away), FRAMES, size);
            even(&at, &format!("{side:?} {way}"));
        }
        // Turned round on its way, it goes back from where it is.
        let rest = size(&d);
        let out = play(&mut d, |d| d.app.fold_panel(WATCH, true), 14, size);
        let back = play(&mut d, |d| d.app.fold_panel(WATCH, false), FRAMES, size);
        let far = out[14] - rest;
        assert!(far > 40.0, "{side:?}: {out:?}");
        assert!((back[1] - out[14]).abs() < 0.05 * far, "{side:?}: {out:?} {back:?}");
        assert!(back.windows(2).all(|w| w[1] <= w[0] + 0.01), "{side:?}: {back:?}");
        assert!((back[FRAMES] - rest).abs() < 0.01, "{side:?}: {back:?}");
    }
}

#[test]
fn the_main_desks_docks_glide_as_evenly() {
    let mut d = Driver::new("glide-docks");
    d.screen = vec2(1440.0, 810.0);
    d.app.onboarding = None;
    d.app.modal = None;
    std::fs::create_dir_all(d.app.scripts_dir()).unwrap();
    std::fs::write(d.app.scripts_dir().join("n.md"), note()).unwrap();
    d.app.open_in_editor("n.md");
    d.app.layout.widget = Some(Widget::Watchlist);
    d.app.layout.tab = Some(Tab::Editor);
    for _ in 0..90 {
        d.frame(vec![]);
    }
    let wide = |d: &Driver| note_area(d).width();
    for away in [true, false] {
        let made = d.app.editor.live.seen().0;
        let at = play(&mut d, |d| d.app.fold_panel(WATCH, away), FRAMES, wide);
        even(&at, "the side dock");
        assert!(d.app.editor.live.seen().0 <= made + 1);
    }
}

/// The bottom panel's fold, at its own height and from the whole window: its
/// row goes straight down to where it stays.
#[test]
fn the_bottom_panel_folds_evenly_from_any_height() {
    let mut d = Driver::new("glide-bottom");
    d.screen = vec2(1440.0, 810.0);
    d.app.onboarding = None;
    d.app.modal = None;
    let row = |d: &Driver| d.app.desks.tabs.iter().find(|(p, _)| *p == SCREENER).unwrap().1.top();
    for whole in [false, true] {
        d.app.fold_panel(SCREENER, false);
        if whole {
            d.app.toggle_whole(SCREENER);
        }
        for _ in 0..90 {
            d.frame(vec![]);
        }
        let at = play(&mut d, |d| d.app.fold_panel(SCREENER, true), FRAMES, row);
        even(
            &at,
            if whole {
                "from the whole window"
            } else {
                "from its own height"
            },
        );
        let at = play(&mut d, |d| d.app.fold_panel(SCREENER, false), FRAMES, row);
        even(&at, "opening");
    }
}

#[test]
fn a_slow_frame_holds_a_glide_up_instead_of_skipping_it() {
    let mut d = desk("glide-hitch", EDITOR, None, WATCH, Side::Right);
    let wide = |d: &Driver| note_area(d).width();
    let from = wide(&d);
    d.app.fold_panel(WATCH, true);
    d.timed(DT, 2.0);
    d.timed(0.15, 2.0);
    let after = wide(&d) - from;
    for _ in 0..FRAMES {
        d.timed(DT, 2.0);
    }
    let all = wide(&d) - from;
    assert!(after > 0.0 && after < 0.15 * all, "{after} of {all}");
}

/// A note scrolled to its middle keeps its place, and is laid out once.
fn keeps_its_place(d: &mut Driver, fold: impl Fn(&mut Driver, bool)) {
    d.app.editor.minimap_to = Some(6000.0);
    for _ in 0..5 {
        d.timed(DT, 2.0);
    }
    let (made, y, words, _) = d.app.editor.live.seen();
    assert!((y - 6000.0).abs() < 1.0 && words.len() > 10, "{y} {words}");
    for turn in 0..3 {
        for away in [true, false] {
            let margin = |d: &Driver| d.app.editor.live.seen().3;
            let mut sides = Vec::new();
            fold(d, away);
            for k in 0..FRAMES {
                d.timed(DT, 2.0);
                sides.push(margin(d));
                // On the way only what's in sight is wrapped.
                if k < 30 && away {
                    assert!(
                        d.app.editor.live.seen().0 == made + usize::from(turn > 0),
                        "{turn}, frame {k}"
                    );
                }
                // (The line with those words can start elsewhere in them.)
                let (_, now_y, now, _) = d.app.editor.live.seen();
                // (The files set off a frame after the click.)
                if !away && k > 0 {
                    assert_eq!((now_y, &now), (y, &words), "opened again, {turn}");
                }
            }
            let steps = sides.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            assert!(steps < 12.0, "its margin leapt {steps}: {sides:?}");
        }
        // Once for each of its two widths, however often.
        assert!(
            d.app.editor.live.seen().0 <= made + 1,
            "laid out {made} times, then {}",
            d.app.editor.live.seen().0
        );
    }
}

#[test]
fn a_note_beside_a_folding_panel_keeps_its_place() {
    let mut d = desk("glide-place", EDITOR, None, AGENT, Side::Right);
    keeps_its_place(&mut d, |d, away| d.app.fold_panel(AGENT, away));
}

#[test]
fn a_note_beside_its_folding_files_keeps_its_place() {
    let mut d = desk("glide-files", EDITOR, None, AGENT, Side::Right);
    keeps_its_place(&mut d, |d, away| d.app.editor.show_files(!away));
    let wide = |d: &Driver| note_area(d).width();
    for show in [false, true] {
        let at = play(&mut d, |d| d.app.editor.show_files(show), FRAMES, wide);
        even(&at, "the files");
    }
}

/// The words at the top of the note while the panel beside it closes are
/// the ones that were there.
#[test]
fn the_words_at_the_top_of_a_note_stay_there() {
    let mut d = desk("glide-words", EDITOR, None, AGENT, Side::Right);
    d.app.editor.minimap_to = Some(6000.0);
    for _ in 0..5 {
        d.timed(DT, 2.0);
    }
    let at = |d: &mut Driver| {
        let (_, _, words, _) = d.app.editor.live.seen();
        note().find(&words).map(|b| b as isize)
    };
    let was = at(&mut d).unwrap();
    d.app.fold_panel(AGENT, true);
    for k in 0..FRAMES {
        d.timed(DT, 2.0);
        let now = at(&mut d).unwrap();
        assert!((now - was).abs() < 160, "frame {k}: {was} became {now}");
    }
}

#[test]
fn a_chat_beside_a_folding_panel_is_laid_out_once() {
    let mut d = desk("glide-chat", AGENT, None, WATCH, Side::Right);
    d.frame(vec![egui::Event::PointerMoved(egui::pos2(500.0, 400.0))]);
    for _ in 0..20 {
        d.frame(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, 200.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        }]);
    }
    for _ in 0..90 {
        d.timed(DT, 2.0);
    }
    let (_, top, y) = d.app.chat_seen();
    let top = top.expect("scrolled up").0;
    for away in [true, false, true, false] {
        d.app.fold_panel(WATCH, away);
        let mut each = Vec::new();
        for _ in 0..FRAMES {
            let was = d.app.chat_seen().0;
            d.timed(DT, 2.0);
            each.push(d.app.chat_seen().0 - was);
            let now = d.app.chat_seen().1.expect("still scrolled up").0;
            assert_eq!(now, top, "{away}: another message at the top");
        }
        // Only those near the view, but for the first frame.
        assert!(each[1..].iter().all(|n| *n < 40), "{each:?}");
    }
    assert!((d.app.chat_seen().2 - y).abs() < 1.0);
}

/// What each frame of a panel closing and opening costs.
/// `cargo test --profile fast -p opentern glide_frame_times -- --ignored --nocapture`
#[test]
#[ignore = "a timing"]
fn glide_frame_times() {
    let all = [
        ("note + chat", EDITOR, Some(Piece::Charts), AGENT, Side::Right),
        ("note over chat", EDITOR, None, AGENT, Side::Bottom),
        ("chart + chat", Piece::Charts, None, AGENT, Side::Right),
        ("chat + watchlist", AGENT, None, WATCH, Side::Right),
        ("screener + watchlist", SCREENER, None, WATCH, Side::Left),
        ("chart over editor", Piece::Charts, None, EDITOR, Side::Bottom),
    ];
    for (name, a, behind, b, side) in all {
        let mut d = desk(&format!("glide-ms-{}", name.replace(' ', "-")), a, behind, b, side);
        for _ in 0..60 {
            d.timed(1.0 / 144.0, 2.0);
        }
        let idle: f64 = (0..30)
            .map(|_| d.timed(1.0 / 144.0, 2.0).iter().sum::<f64>())
            .sum::<f64>()
            / 30.0;
        println!("{name}: idle {idle:.1} ms");
        for (way, away) in [
            ("close", true),
            ("open", false),
            ("close again", true),
            ("open again", false),
        ] {
            let t0 = std::time::Instant::now();
            d.app.fold_panel(b, away);
            let click = t0.elapsed().as_secs_f64() * 1e3;
            let ms: Vec<_> = (0..38).map(|_| d.timed(1.0 / 144.0, 2.0)).collect();
            let sum: Vec<f64> = ms.iter().map(|m| m[0] + m[1]).collect();
            let mut sorted = sum.clone();
            sorted.sort_by(f64::total_cmp);
            let mesh = ms.iter().map(|m| m[1]).sum::<f64>() / ms.len() as f64;
            println!(
                "  {way:<12} click {click:.1} | first {:.1} | median {:.1} | worst {:.1} | meshes {mesh:.1} | all {}",
                sum[0],
                sorted[sorted.len() / 2],
                sorted[sorted.len() - 1],
                sum.iter().map(|x| format!("{x:.0}")).collect::<Vec<_>>().join(" ")
            );
        }
    }
}
