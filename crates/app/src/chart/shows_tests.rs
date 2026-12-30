//! The eye panel's four choices from the keyboard and as the default for
//! new drawings (issue #180).

use super::draw::{Shows, Tool, Visibility};
use crate::drive::Driver;
use crate::i18n::tr;
use crate::keys::{Action, Chord};
use crate::settings::Cat;
use egui::{Key, Modifiers};
use opentern_core::Timeframe;

fn shown(d: &Driver) -> Vec<Option<Visibility>> {
    d.app.chart.drawings.iter().map(|x| x.visible_on.clone()).collect()
}

fn line(d: &mut Driver, y: f32) -> u64 {
    d.pick(Tool::HorizontalLine);
    d.click(d.at(0.4, y));
    d.app.pick_tool(Tool::Cross);
    d.frame(vec![]);
    d.app.chart.drawings.last().unwrap().id
}

const KEYS: [Key; 4] = [Key::F5, Key::F6, Key::F7, Key::F8];

#[test]
fn shortcuts_set_the_intervals_of_the_selected_drawings() {
    let mut d = Driver::new("shows-keys");
    for (s, k) in Shows::ALL.into_iter().zip(["F5", "F6", "F7", "F8"]) {
        assert_eq!(d.app.keys.chord(Action::Show(s)), None, "no keys by default");
        d.app.keys.set(Action::Show(s), Chord::parse(k));
    }
    // On the sheet, and kept.
    d.app.keys.save(&mut d.app.store);
    let again = crate::keys::Keymap::load(&d.app.store);
    assert_eq!(
        again.action(Chord::parse("F6").unwrap()),
        Some(Action::Show(Shows::Below))
    );
    d.app.open_settings(Cat::Shortcuts);
    d.screen.y = 5000.0;
    d.frame(vec![]);
    d.frame(vec![]);
    for s in Shows::ALL {
        assert!(d.text_rect(tr(s.name())).is_some(), "{} on the sheet", s.name());
    }
    d.app.settings = None;
    d.screen.y = 900.0;
    d.frame(vec![]);

    let tf = d.app.chart.tf;
    let ids = [line(&mut d, 0.3), line(&mut d, 0.5), line(&mut d, 0.7)];
    // Nothing selected: nothing happens, to undo or otherwise.
    d.app.chart_ui.draw.select(None);
    let changed = d.app.chart.drawings_changed;
    for k in KEYS {
        d.key(k, Modifiers::NONE);
    }
    assert_eq!(shown(&d), [None, None, None]);
    assert_eq!(d.app.chart.drawings_changed, changed);

    // One, then each choice in turn, each one undo.
    d.app.chart_ui.draw.select(Some(ids[0]));
    let of = |v: Option<Visibility>| vec![v, None, None];
    let (only, below, above) = (
        Some(Visibility::only(tf)),
        Some(Visibility::and_below(tf)),
        Some(Visibility::and_above(tf)),
    );
    let wants = [only.clone(), below.clone(), above.clone(), None];
    for (k, want) in KEYS.into_iter().zip(&wants) {
        d.key(k, Modifiers::NONE);
        assert_eq!(shown(&d), of(want.clone()), "{k:?}");
        assert_eq!(d.app.chart_ui.draw.selected, Some(ids[0]), "still picked");
    }
    // Pressed again it changes nothing, so it's no step of its own.
    d.key(Key::F8, Modifiers::NONE);
    for want in [&above, &below, &only, &None] {
        d.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(shown(&d), of(want.clone()), "undone");
    }
    // A style changed right after is undone alone.
    d.app.chart_ui.draw.select(Some(ids[0]));
    d.app.edit_drawing(ids[0], |x| x.style.width = 3);
    d.key(Key::F5, Modifiers::NONE);
    d.app.edit_drawing(ids[0], |x| x.style.width = 4);
    d.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(d.app.chart.drawings[0].style.width, 3);
    assert_eq!(shown(&d), of(only.clone()));
    d.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(shown(&d), of(None));

    // Several at once: one undo for all.
    d.app.chart_ui.draw.select_with(ids[0], [ids[2]]);
    d.key(Key::F6, Modifiers::NONE);
    assert_eq!(shown(&d), [below.clone(), None, below]);
    d.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(shown(&d), [None, None, None]);
    assert_eq!(d.app.panics, 0);
}

/// Settings → Drawings: every choice, for tools of every way of placing, on
/// the interval at hand, after a restart too, and in an export.
#[test]
fn new_drawings_start_with_the_default_visibility() {
    use opentern_core::transfer::{self, Item, Mode};
    let mut d = Driver::new("shows-default");
    line(&mut d, 0.3);
    assert_eq!(shown(&d), [None], "all to start with");
    for s in Shows::ALL {
        d.app.open_settings(Cat::Drawings);
        d.frame(vec![]);
        let at = d.text_rect(tr(s.name())).expect("the choice").center();
        d.click(at);
        assert_eq!(d.app.draw_shows, s);
        d.app.settings = None;
        d.frame(vec![]);
        // Kept, on another interval than the last.
        let dir = d.dir.clone();
        d.app.on_exit_for_tests();
        std::mem::forget(d);
        d = Driver::open(dir);
        assert_eq!(d.app.draw_shows, s, "after a restart");
        let tf = Timeframe::parse(if s == Shows::Below { "15m" } else { "4h" }).unwrap();
        d.app.set_interval(tf);
        d.wait(|a| a.chart.tf == tf && !a.chart.bars.is_empty());
        d.app.chart.drawings.clear();
        line(&mut d, 0.3);
        d.pick(Tool::Rectangle);
        d.click(d.at(0.3, 0.4));
        d.click(d.at(0.5, 0.6));
        d.pick(Tool::Brush);
        d.drag(d.at(0.6, 0.4), d.at(0.7, 0.6));
        d.app.pick_tool(Tool::Cross);
        d.frame(vec![]);
        let want = match s {
            Shows::Only => Some(Visibility::only(tf)),
            Shows::Below => Some(Visibility::and_below(tf)),
            Shows::Above => Some(Visibility::and_above(tf)),
            Shows::All => None,
        };
        assert_eq!(shown(&d), [want.clone(), want.clone(), want], "{s:?}");
        assert_eq!(Shows::of(&shown(&d)[0], tf), Some(s), "the eye's panel says so");
        d.app.save_drawings_now();
    }
    assert!(d.app.store.templates("drawing").is_empty(), "All is nothing to keep");

    // Exported with the drawings' default looks, and imported.
    d.app.set_draw_shows(Shows::Below);
    let file = d.dir.join("x.opentern");
    transfer::export(&d.dir, &[Item::Templates], &file).unwrap();
    let mut to = Driver::new("shows-default-to");
    to.app.on_exit_for_tests();
    let dir = to.dir.clone();
    std::mem::forget(to);
    transfer::stage(&dir, &file, &[Item::Templates], Mode::Merge).unwrap();
    transfer::apply_pending(&dir);
    let to = Driver::open(dir);
    assert_eq!(to.app.draw_shows, Shows::Below);
    assert_eq!(d.app.panics + to.app.panics, 0);
}
