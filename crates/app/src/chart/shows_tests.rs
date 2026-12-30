//! The eye panel's four choices from the keyboard (issue #180).

use super::draw::{Shows, Tool, Visibility};
use crate::drive::Driver;
use crate::i18n::tr;
use crate::keys::{Action, Chord};
use crate::settings::Cat;
use egui::{Key, Modifiers};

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
