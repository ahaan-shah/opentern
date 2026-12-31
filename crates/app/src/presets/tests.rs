use super::*;
use crate::dialogs::{Modal, StudySettings};
use crate::drive::Driver;
use crate::icons::ph;
use egui::{Key, Modifiers};
use opentern_series::builtins::by_id;
use serde_json::json;

const CROSS: &str = "//@version=5\nstrategy(\"Cross\", overlay = true, initial_capital = 20000)\n\
    fast = input.int(5, \"Fast\", minval = 1, maxval = 50)\nslow = input.int(20, \"Slow\", minval = 1)\n\
    mode = input.string(\"Both\", \"Mode\", options = [\"Both\", \"Long\"])\n\
    c = input.color(color.red, \"Tint\")\n\
    if ta.crossover(ta.sma(close, fast), ta.sma(close, slow))\n    strategy.entry(\"L\", strategy.long)\n\
    plot(ta.sma(close, fast), color = c)\n";

fn script(d: &mut Driver, file: &str, src: &str) -> u64 {
    let path = d.app.scripts_dir().join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, src).unwrap();
    d.app.add_script(file);
    let id = format!("pine:{file}");
    d.wait(|a| a.chart.studies.iter().any(|s| s.meta().id == id));
    uid(d, &id)
}

fn uid(d: &Driver, id: &str) -> u64 {
    d.app.chart.studies.iter().find(|s| s.meta().id == id).unwrap().uid
}

fn meta(d: &Driver, uid: u64) -> &'static Meta {
    d.app.chart.studies.iter().find(|s| s.uid == uid).unwrap().meta()
}

fn input(d: &Driver, uid: u64, id: &str) -> In {
    let s = d.app.chart.studies.iter().find(|s| s.uid == uid).unwrap();
    s.inst.inputs.values[id].clone()
}

fn set(d: &mut Driver, uid: u64, id: &str, v: In) {
    let s = d.app.chart.studies.iter().find(|s| s.uid == uid).unwrap();
    let mut inputs = s.inst.inputs.clone();
    inputs.set(id, v);
    d.app.chart.set_inputs(uid, &inputs);
}

fn now(d: &Driver, uid: u64, name: &str) -> Preset {
    let s = d.app.chart.studies.iter().find(|s| s.uid == uid).unwrap();
    Preset::of(s.meta(), &s.inst.inputs, d.app.preset_strategy(uid).as_ref(), name)
}

fn save(d: &mut Driver, uid: u64, name: &str) {
    let p = now(d, uid, name);
    d.app.save_preset(meta(d, uid), &p);
}

fn rsi(name: &str) -> (Driver, u64) {
    let mut d = Driver::new(name);
    d.wait(|a| a.chart.bars.len() > 80);
    d.app.add_study(by_id("rsi").unwrap());
    let u = uid(&d, "rsi");
    (d, u)
}

fn open(d: &mut Driver, uid: u64) {
    d.app.modal = StudySettings::new(&d.app, uid).map(Modal::Study);
    settle(d);
}

fn settle(d: &mut Driver) {
    for _ in 0..4 {
        d.frame(vec![]);
    }
}

#[track_caller]
fn press(d: &mut Driver, text: &str) {
    let at = d
        .text_rect(text)
        .unwrap_or_else(|| panic!("no {text:?} on screen"))
        .center();
    d.click(at);
    settle(d);
}

fn menu(d: &mut Driver) {
    press(d, &format!("Defaults  {}", ph::CARET_DOWN));
}

/// The whole menu by clicks: save under a name, over it, apply, Cancel,
/// Ok, and delete with the menu still open.
#[test]
fn the_defaults_menu_keeps_presets() {
    let (mut d, u) = rsi("presets-menu");
    let m = meta(&d, u);
    let start = input(&d, u, "length");
    set(&mut d, u, "length", In::Int(7));
    open(&mut d, u);
    menu(&mut d);
    press(&mut d, "Save as preset");
    // Backing out of the name comes back to the settings.
    d.key(Key::Escape, Modifiers::NONE);
    settle(&mut d);
    assert!(matches!(d.app.modal, Some(Modal::Study(_))));
    assert_eq!(input(&d, u, "length"), In::Int(7), "nothing was lost");
    assert!(d.app.presets(m).is_empty());
    menu(&mut d);
    press(&mut d, "Save as preset");
    d.frame(vec![egui::Event::Text("Scalping".into())]);
    d.key(Key::Enter, Modifiers::NONE);
    settle(&mut d);
    assert_eq!(d.app.presets(m), ["Scalping"]);
    assert!(matches!(d.app.modal, Some(Modal::Study(_))), "back to the settings");
    press(&mut d, "Ok");
    assert!(d.app.modal.is_none());

    // The same name replaces it.
    set(&mut d, u, "length", In::Int(9));
    open(&mut d, u);
    menu(&mut d);
    press(&mut d, "Save as preset");
    d.frame(vec![egui::Event::Text("Scalping".into())]);
    settle(&mut d);
    let warned = d.texts().iter().any(|t| t.contains("Saving replaces the preset"));
    assert!(warned);
    press(&mut d, "Save");
    assert_eq!(d.app.presets(m), ["Scalping"]);
    press(&mut d, "Cancel");

    // Applied at once; Cancel puts back what was there, Ok keeps it.
    set(&mut d, u, "length", In::Int(21));
    for (end, length) in [("Cancel", 21), ("Ok", 9)] {
        open(&mut d, u);
        menu(&mut d);
        press(&mut d, "Scalping");
        assert_eq!(input(&d, u, "length"), In::Int(9));
        press(&mut d, end);
        assert_eq!(input(&d, u, "length"), In::Int(length), "{end}");
    }

    // The × deletes it and the menu stays.
    open(&mut d, u);
    menu(&mut d);
    let row = d.text_rect("Scalping").unwrap();
    d.move_to(row.center());
    settle(&mut d);
    let right = d.text_rects(ph::X).into_iter();
    let x = right
        .filter(|r| (r.center().y - row.center().y).abs() < 6.0)
        .max_by(|a, b| a.left().total_cmp(&b.left()));
    d.click(x.expect("a × on the row").center());
    settle(&mut d);
    assert!(d.app.presets(m).is_empty());
    assert!(d.text_rect("Save as preset").is_some(), "still open");
    assert_eq!(input(&d, u, "length"), In::Int(9), "deleting applies nothing");
    assert_ne!(start, In::Int(9));
    assert_eq!(d.app.panics, 0);
}

/// A long list scrolls: in the smallest window every other row of the menu
/// is still on screen.
#[test]
fn a_long_list_leaves_room_for_the_rest() {
    let (mut d, u) = rsi("presets-long");
    d.screen = egui::vec2(1000.0, 640.0);
    for n in 0..30 {
        save(&mut d, u, &format!("Setup {n:02}"));
    }
    open(&mut d, u);
    menu(&mut d);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, d.screen);
    for text in ["Setup 00", "Save as preset", "Restore factory defaults"] {
        let r = d.text_rect(text).unwrap_or_else(|| panic!("{text}"));
        assert!(screen.contains_rect(r), "{text} at {r:?}");
    }
    let first = d.text_rect("Setup 00").unwrap();
    d.scroll(first.center(), -2000.0);
    settle(&mut d);
    assert!(d.text_rect("Setup 29").is_some(), "the end can be reached");
}

/// The look isn't a preset's: colours, styles and levels stay.
#[test]
fn a_preset_leaves_the_look() {
    let (mut d, u) = rsi("presets-look");
    set(&mut d, u, "length", In::Int(7));
    save(&mut d, u, "Fast");
    set(&mut d, u, "length", In::Int(30));
    let s = d.app.chart.study_mut(u).unwrap();
    s.look.plots[0].colors[0] = opentern_series::Rgba(0x1234_56FF);
    s.look.precision = Some(5);
    s.look.intervals = [true, false, true, true, false, true];
    let was = s.look.clone();
    let p = d.app.saved_preset(meta(&d, u), "Fast").unwrap();
    d.app.apply_preset(u, &p);
    assert_eq!(input(&d, u, "length"), In::Int(7));
    let look = &d.app.chart.studies.iter().find(|s| s.uid == u).unwrap().look;
    assert!(*look == was);
}

/// A strategy's come with its properties, a colour input doesn't, and
/// Cancel puts the properties back too.
#[test]
fn a_strategys_preset_has_its_properties() {
    let mut d = Driver::new("presets-strategy");
    let u = script(&mut d, "cross.pine", CROSS);
    let m = meta(&d, u);
    set(&mut d, u, "fast", In::Int(8));
    d.app.set_strategy_overrides(
        "cross.pine",
        json!({"initial_capital": 5000.0, "commission_value": 0.1}),
    );
    save(&mut d, u, "Small");
    let p = d.app.saved_preset(m, "Small").unwrap();
    assert!(!p.inputs.contains_key("tint"), "{p:?}");

    let own = json!({"slippage": 3});
    d.app.set_strategy_overrides("cross.pine", own.clone());
    set(&mut d, u, "fast", In::Int(12));
    set(&mut d, u, "tint", In::Text("#00FF00FF".into()));
    open(&mut d, u);
    menu(&mut d);
    press(&mut d, "Small");
    let over = d.app.strategy_overrides("cross.pine");
    assert_eq!(over, json!({"initial_capital": 5000.0, "commission_value": 0.1}));
    assert_eq!(input(&d, u, "fast"), In::Int(8));
    assert_eq!(input(&d, u, "tint"), In::Text("#00FF00FF".into()));
    press(&mut d, "Cancel");
    assert_eq!(d.app.strategy_overrides("cross.pine"), own);
    assert_eq!(input(&d, u, "fast"), In::Int(12));

    // With the script's own properties, nothing is left overridden.
    d.app.set_strategy_overrides("cross.pine", json!({}));
    save(&mut d, u, "Plain");
    d.app.set_strategy_overrides("cross.pine", own);
    let p = d.app.saved_preset(m, "Plain").unwrap();
    d.app.apply_preset(u, &p);
    assert_eq!(d.app.strategy_overrides("cross.pine"), json!({}));
}

/// Values are held to what the input takes; the rest is skipped.
#[test]
fn odd_values_keep_to_the_inputs() {
    let m = by_id("rsi").unwrap();
    let kept = |inputs: Value| -> Preset { serde_json::from_value(json!({"inputs": inputs})).unwrap() };
    let got = |v: Value| {
        let mut inputs = m.default_inputs();
        kept(json!({"length": v})).fill(m, &mut inputs);
        inputs.int("length")
    };
    let InputKind::Int { min, max, .. } = m.input("length").unwrap().kind else {
        panic!("a number")
    };
    assert_eq!((got(json!(9)), got(json!(9.0))), (9, 9));
    assert_eq!(
        (got(json!(-5)), got(json!(1e300)), got(json!(u64::MAX))),
        (min, max, max)
    );
    let usual = m.default_inputs().int("length");
    for v in [json!("9"), json!(true), json!(null), json!([9]), json!({"Int": 9})] {
        assert_eq!(got(v), usual);
    }
    // A link to another indicator's plot names nothing here.
    let mut inputs = m.default_inputs();
    kept(json!({"length": 9, "source": "study:1:0"})).fill(m, &mut inputs);
    assert_eq!(inputs.values["source"], m.default_inputs().values["source"]);
    // A name is one short line.
    let name = clean(&format!("a\nb{}", "x".repeat(500)));
    assert!(name.starts_with("abx") && name.chars().count() == MAX_NAME);

    for (k, v, want) in [
        ("initial_capital", json!(-1), Some(json!(0.01))),
        ("pyramiding", json!(-4), Some(json!(0))),
        ("slippage", json!(1e99), Some(json!(10_000))),
        (
            "default_qty_type",
            json!("percent_of_equity"),
            Some(json!("percent_of_equity")),
        ),
        ("default_qty_type", json!("all"), None),
        ("use_bar_magnifier", json!("yes"), None),
        ("pine_version", json!(5), None),
    ] {
        assert_eq!(property(k, &v), want, "{k} {v}");
    }
}

/// One that can't be read (an imported workspace's, a later version's)
/// isn't listed, and stays saved.
#[test]
fn an_unreadable_preset_stays_out_of_the_list() {
    let (mut d, u) = rsi("presets-odd");
    let m = meta(&d, u);
    save(&mut d, u, "Good");
    for (name, json) in [("Text", "not json"), ("List", "{\"inputs\": [1]}"), ("None", "{}")] {
        d.app.store.save_template(&kind(m.id), name, json).unwrap();
    }
    assert_eq!(d.app.presets(m), ["Good"]);
    assert!(d.app.saved_preset(m, "Text").is_none());
    assert_eq!(d.app.store.templates(&kind(m.id)).len(), 4);
}

/// An edited script takes what it still has; what it gained stays as set.
#[test]
fn an_edited_script_still_takes_its_presets() {
    let mut d = Driver::new("presets-edited");
    let u = script(&mut d, "cross.pine", CROSS);
    set(&mut d, u, "fast", In::Int(40));
    set(&mut d, u, "mode", In::Text("Long".into()));
    set(&mut d, u, "slow", In::Int(90));
    save(&mut d, u, "Mine");
    let edited = CROSS
        .replace("maxval = 50", "maxval = 25")
        .replace("\"Long\"]", "\"Short\"]")
        .replace("\"Slow\", minval = 1)", "\"Slower\", minval = 1)");
    std::fs::write(d.app.scripts_dir().join("cross.pine"), edited).unwrap();
    let i = d.app.scripts.iter().position(|r| r.file == "cross.pine").unwrap();
    d.app.compile_pine(i);
    let u = uid(&d, "pine:cross.pine");
    set(&mut d, u, "fast", In::Int(3));
    set(&mut d, u, "slower", In::Int(33));
    let p = d.app.saved_preset(meta(&d, u), "Mine").unwrap();
    d.app.apply_preset(u, &p);
    assert_eq!(input(&d, u, "fast"), In::Int(25), "held to its new limit");
    assert_eq!(input(&d, u, "mode"), In::Text("Both".into()), "no longer a choice");
    assert_eq!(input(&d, u, "slower"), In::Int(33));
}

/// A script renamed, or in a folder that is, keeps its presets and its
/// saved default.
#[test]
fn a_moved_script_keeps_its_presets() {
    let mut d = Driver::new("presets-moved");
    let u = script(&mut d, "ideas/cross.pine", CROSS);
    save(&mut d, u, "Mine");
    d.app
        .store
        .set_indicator_default("pine:ideas/cross.pine", Some("{}"))
        .unwrap();
    d.app.store.set_indicator_default("rsi", Some("{}")).unwrap();
    d.app.follow_script_move("ideas", "old/ideas");
    d.app.follow_script_move("old/ideas/cross.pine", "x.pine");
    let names = |d: &Driver, id: &str| d.app.store.templates(&kind(id)).len();
    assert_eq!((names(&d, "pine:x.pine"), names(&d, "pine:ideas/cross.pine")), (1, 0));
    assert_eq!(d.app.store.studies_with_default(), ["pine:x.pine", "rsi"]);
}
