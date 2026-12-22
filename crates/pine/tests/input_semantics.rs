use opentern_core::{Bar, Timeframe, Unit};
use opentern_pine::{Env, compile};
use opentern_series::study::{Display, InputDisplay, InputKind, InputSurface, Inputs, Instance, Value};

fn script(body: &str) -> Result<opentern_pine::Script, opentern_pine::Error> {
    compile(
        &format!("//@version=6\nindicator(\"Inputs\")\n{body}\n"),
        "inputs.pine",
        Env::default(),
    )
}

#[test]
fn metadata_keeps_titles_ids_layout_display_and_confirmation() {
    let code = r#"
const string row = "range"
const string help = "One\nTwo"
const bool confirmLength = true
length = input.int(5, tooltip = help, inline = row, group = "Main", confirm = confirmLength)
factor = input.float(1.25, "", inline = row, group = "Main", display = display.status_line)
enabled = input.bool(true)
accent = input.color(color.red)
source = input.source(close, "Price source", "A source", "", "", display.data_window, true, true)
enabledInTitle = input.bool(false, "Enabled title", display = display.all)
threshold = input.int(17, "Hidden threshold", display = display.none)
visible = input.string("On", options = ["On", "Off"]) == "On"
both = input.int(4) + input.int(9)
plot(length)
"#;
    let script = script(code).unwrap();
    let meta = script.meta();
    let fields = &meta.inputs;
    let ids: Vec<_> = fields.iter().map(|s| s.id).collect();
    assert_eq!(
        ids,
        [
            "input_1",
            "input",
            "input_3",
            "input_4",
            "price_source",
            "enabled_title",
            "hidden_threshold",
            "input_8",
            "input_9",
            "input_10"
        ],
        "ids for existing saved inputs remain the same",
    );
    let titles: Vec<_> = fields.iter().map(|s| s.title).collect();
    assert_eq!(
        titles,
        [
            "length",
            "",
            "enabled",
            "accent",
            "Price source",
            "Enabled title",
            "Hidden threshold",
            "visible",
            "Input 9",
            "Input 10"
        ]
    );
    assert_eq!(fields[0].group, Some("Main"));
    assert_eq!(fields[0].presentation.inline, Some("range"));
    assert_eq!(fields[1].presentation.inline, Some("range"));
    assert_eq!(fields[0].presentation.tooltip, Some("One\nTwo"));
    assert_eq!(fields[0].presentation.display, InputDisplay::Mask(Display::ALL));
    assert_eq!(fields[2].presentation.display, InputDisplay::Mask(Display::NONE));
    assert_eq!(fields[3].presentation.display, InputDisplay::Mask(Display::NONE));
    assert!(fields[0].presentation.confirm && fields[4].presentation.confirm);
    assert!(!fields[1].presentation.confirm);
    assert!(matches!(fields[1].kind, InputKind::Float { step: 1.0, .. }));
    let inputs = meta.default_inputs();
    assert!(fields[1].is_active(&inputs));
    assert_eq!(
        inputs.summary_with(meta, InputSurface::StatusLine, |_, _| None),
        "5 1.25 false On 4 9"
    );
    assert_eq!(
        inputs.summary_with(meta, InputSurface::DataWindow, |_, _| None),
        "5 close false On 4 9"
    );
}

#[test]
fn input_display_preserves_composed_masks() {
    let script = script(
        r#"
disp = display.all - display.status_line
input.int(1, display = disp)
input.int(2, display = display.all - display.data_window)
input.int(3, display = display.status_line + display.data_window)
input.int(4, display = display.status_line - display.status_line)
input.int(5, display = display.all)
input.int(6, display = display.none)
input.int(7, display = display.status_line)
input.int(8, display = display.data_window)
input.int(9, display = display.all - (display.status_line + display.data_window))
const plot_display status = display.status_line
both = status + display.data_window
input.int(10, display = both - status)
plot(close, display = display.pane + display.price_scale)
"#,
    )
    .unwrap();
    let meta = script.meta();
    assert_eq!(meta.plots[0].display(), Display::PANE.union(Display::PRICE_SCALE));
    let masks: Vec<_> = meta.inputs.iter().map(|spec| spec.presentation.display).collect();
    let both = Display::STATUS_LINE.union(Display::DATA_WINDOW);
    assert_eq!(
        masks,
        [
            Display::ALL.without(Display::STATUS_LINE),
            Display::ALL.without(Display::DATA_WINDOW),
            both,
            Display::NONE,
            Display::ALL,
            Display::NONE,
            Display::STATUS_LINE,
            Display::DATA_WINDOW,
            Display::ALL.without(both),
            Display::DATA_WINDOW,
        ]
        .map(InputDisplay::Mask)
    );
    let inputs = meta.default_inputs();
    assert_eq!(
        inputs.summary_with(meta, InputSurface::StatusLine, |_, _| None),
        "2 3 5 7"
    );
    assert_eq!(
        inputs.summary_with(meta, InputSurface::DataWindow, |_, _| None),
        "1 3 5 8 10"
    );
    assert_eq!(inputs.summary(meta), "1 2 3 4 5 6 7 8 9 10");
}

#[test]
fn input_display_takes_any_constant_display_like_tradingview() {
    // Both compile on TradingView; an input only uses the status-line and Data Window parts.
    let script = script(
        r#"
a = input.int(1, "A", display = display.all - display.status_line)
b = input.int(2, "B", display = display.status_line + display.pane)
c = input.int(3, "C", display = display.pane + display.price_scale)
plot(close)
"#,
    )
    .unwrap();
    let meta = script.meta();
    let inputs = meta.default_inputs();
    assert_eq!(inputs.summary_with(meta, InputSurface::StatusLine, |_, _| None), "2");
    assert_eq!(inputs.summary_with(meta, InputSurface::DataWindow, |_, _| None), "1");
    for display in ["1", "true", "\"all\""] {
        let err = script_err(&format!("input.int(1, display = {display})\nplot(close)"));
        assert!(err.contains("Input display must be"), "{err}");
    }
}

fn script_err(body: &str) -> String {
    script(body).err().expect("expected a compile error").to_string()
}

#[test]
fn input_display_takes_imported_constants() {
    let library = r#"//@version=6
library("DisplayMasks")
export const plot_display visible = display.all - display.status_line
"#;
    let script = compile(
        "//@version=6\nindicator(\"Inputs\")\nimport author/DisplayMasks/1 as masks\ninput.int(1, display = masks.visible)\nplot(close)",
        "inputs.pine",
        Env {
            libraries: vec![("DisplayMasks".into(), library.into())],
            ..Env::default()
        },
    )
    .unwrap();
    assert_eq!(
        script.meta().inputs[0].presentation.display,
        InputDisplay::Mask(Display::ALL.without(Display::STATUS_LINE))
    );
}

#[test]
fn tuple_titles_are_inferred_when_each_input_has_one_binding() {
    let script =
        script("[first, _, third] = [input.int(1), input.int(2), input.int(3) + 1]\nplot(first + third)").unwrap();
    let titles: Vec<_> = script.meta().inputs.iter().map(|s| s.title).collect();
    assert_eq!(titles, ["first", "Input 2", "third"]);
}

#[test]
fn active_follows_immutable_input_expressions_and_preserves_value() {
    let script = script(
        r#"
const int cutoff = 2
gate = input.bool(false, "Gate")
mode = input.string("On", "Mode", options = ["On", "Off"])
n = input.int(3, "N", options = [1, 3])
alias = gate ? mode == "On" and n > cutoff : false
showField = not (not alias or mode != "On")
x = input.int(7, "Dependent", active = showField)
disabled = input.bool(true, "Inactive", active = false)
plot(x)
"#,
    )
    .unwrap();
    let meta = script.meta();
    let spec = &meta.inputs[3];
    let mut inputs = meta.default_inputs();
    inputs.set("dependent", Value::Int(29));
    for gate in [false, true, false] {
        inputs.set("gate", Value::Bool(gate));
        assert_eq!(spec.is_active(&inputs), gate);
        assert_eq!(inputs.normalized(meta).int("dependent"), 29);
    }
    inputs.set("gate", Value::Bool(true));
    inputs.set("n", Value::Text("1".into()));
    assert!(!spec.is_active(&inputs), "choice values participate as numbers");
    assert!(!meta.inputs[4].is_active(&inputs));
}

#[test]
fn active_accepts_immutable_var_input_aliases() {
    let script = script(
        r#"
var bool gate = input.bool(true, "Gate")
freeze = input.bool(false, "Freeze")
mode = input.string("On", "Mode", options = ["On", "Off"])
var bool eligible = gate ? mode == "On" : false
alias = eligible
direct = input.int(1, "Direct", active = gate)
combined = input.int(2, "Combined", active = gate and not freeze)
derived = input.int(3, "Derived", active = alias and not freeze)
plot(direct + combined + derived)
"#,
    )
    .unwrap();
    let meta = script.meta();
    let [_, _, _, direct, combined, derived] = meta.inputs.as_slice() else {
        panic!("expected six inputs");
    };
    let mut inputs = meta.default_inputs();
    inputs.set("combined", Value::Int(29));
    for (gate, freeze, mode, enabled) in [
        (false, false, "On", [false, false, false]),
        (true, false, "On", [true, true, true]),
        (true, true, "On", [true, false, false]),
        (true, false, "Off", [true, true, false]),
        (false, false, "On", [false, false, false]),
    ] {
        inputs.set("gate", Value::Bool(gate));
        inputs.set("freeze", Value::Bool(freeze));
        inputs.set("mode", Value::Text(mode.into()));
        assert_eq!([direct, combined, derived].map(|spec| spec.is_active(&inputs)), enabled);
        assert_eq!(inputs.normalized(meta).int("combined"), 29);
    }
}

#[test]
fn active_rejects_series_reassignments_and_non_bool_values() {
    for source in [
        "x = input.int(1, active = close > 0)",
        "x = input.int(1, active = true ? true : close > 0)",
        "alias = true ? true : close > 0\nx = input.int(1, active = alias)",
        "s = input.source(close)\nx = input.int(1, active = s > 0)",
        "alias = input.bool(true)\nx = input.int(1, active = alias)\nalias := false",
        "var bool alias = input.bool(true)\nx = input.int(1, active = alias)\nalias := false",
        "var bool alias = true ? true : close > 0\nx = input.int(1, active = alias)",
        "var simple bool alias = input.bool(true)\nx = input.int(1, active = alias)",
        "var series bool alias = input.bool(true)\nx = input.int(1, active = alias)",
        "series bool alias = true\nx = input.int(1, active = alias)",
        "simple bool alias = true\nx = input.int(1, active = alias)",
        "x = input.int(1, active = 1)",
        "x = input.int(1, active = not 1)",
        "x = input.int(1, active = true ? true : 0)",
        "x = input.int(1, active = close[1] > 0)",
    ] {
        let err = script(source).err().unwrap_or_else(|| panic!("accepted {source}"));
        assert!(err.message.contains("active"), "{source}: {err}");
    }
}

#[test]
fn input_constants_reject_series_in_folded_ternaries() {
    for (source, argument) in [
        ("x = input.int(1, confirm = true ? true : close > 0)", "confirm"),
        (
            "var bool flag = true ? true : close > 0\nalias = flag\nx = input.int(1, confirm = alias)",
            "confirm",
        ),
        ("x = input.int(true ? 1 : bar_index)", "default value"),
        ("x = input.int(1, options = [true ? 1 : bar_index])", "options"),
        (
            "x = input.int(1, tooltip = true ? \"help\" : str.tostring(close))",
            "tooltip",
        ),
    ] {
        let err = script(source).err().unwrap_or_else(|| panic!("accepted {source}"));
        assert!(err.message.contains(argument), "{source}: {err}");
    }

    let study = script("flag = true ? true : false\nx = input.int(1, confirm = flag)").unwrap();
    assert!(study.meta().inputs[0].presentation.confirm);
}

#[test]
fn options_require_the_default_and_keep_precise_numeric_choices() {
    for source in [
        "x = input.int(3, options = [1, 2])",
        "x = input.float(0.000000003, options = [0.000000001, 0.000000002])",
        "x = input.string(\"x\", options = [\"y\"])",
        "x = input.timeframe(\"D\", options = [\"W\"])",
        "x = input.session(\"0000-0000\", options = [\"0930-1600\"])",
        "x = input.int(1, options = [])",
        "enum Mode\n    a = \"First\"\n    b = \"Second\"\nx = input.enum(Mode.a, options = [Mode.b])",
        "enum Mode\n    a = \"Same\"\nenum Other\n    a = \"Same\"\nx = input.enum(Mode.a, options = [Other.a])",
    ] {
        let err = script(source).err().unwrap_or_else(|| panic!("accepted {source}"));
        assert!(err.message.contains("options"), "{source}: {err}");
    }
    let script = script(
        r#"
const float tiny = 0.000000003
x = input.float(tiny, options = [1, tiny])
y = input.int(9007199254740993, options = [9007199254740992, 9007199254740993])
plot(x)
"#,
    )
    .unwrap();
    for spec in &script.meta().inputs {
        let (InputKind::Choice(choices) | InputKind::NumericChoice { options: choices, .. }) = spec.kind else {
            panic!("expected choice")
        };
        assert_ne!(choices[0], choices[1]);
        assert_eq!(spec.default, Value::Text(choices[1].into()));
    }
}

#[test]
fn old_rounded_choice_keys_recover_the_selected_option_when_unique() {
    let script = script(
        "x = input.float(1.0, \"Exact\", options = [1.0, 0.123456789])\ny = input.float(1.0, \"Ambiguous\", options = [1.0, 0.000000001, 0.000000002])\nplot(x + y)",
    )
    .unwrap();
    let meta = script.meta();
    let mut saved = meta.default_inputs();
    saved.set("exact", Value::Text("0.12345679".into()));
    saved.set("ambiguous", Value::Text("0".into()));
    let values = saved.normalized(meta);
    assert_eq!(values.text("exact"), "0.123456789");
    assert_eq!(values.text("ambiguous"), "1");
}

#[test]
fn settings_types_preserve_runtime_values_and_saved_time_text() {
    let script = script(
        r#"
notes = input.text_area("first\nsecond", "Notes", "A note", "Panel", true, display.none, true)
interval = input.timeframe("", "Interval")
preset = input.timeframe("1D", "Preset", options = ["1D", "1W"])
hours = input.session("0930-1600:23456", "Hours")
slot = input.session("0930-1600", "Slot", options = ["0930-1600", "0000-0000"])
at = input.time(1700000000123, "At")
price = input.price(2.375, "Price")
var mask = at > 1700000000123 ? display.all : display.none
plot(at, display = mask)
plot(price)
plot(str.length(notes))
"#,
    )
    .unwrap();
    let meta = script.meta();
    assert!(matches!(meta.inputs[0].kind, InputKind::TextArea));
    assert!(meta.inputs[0].presentation.confirm);
    assert_eq!(meta.inputs[0].group, Some("Panel"));
    assert!(matches!(
        meta.inputs[1].kind,
        InputKind::Timeframe { options: None, .. }
    ));
    assert!(matches!(
        meta.inputs[2].kind,
        InputKind::Timeframe {
            options: Some(["1D", "1W"]),
            ..
        }
    ));
    assert!(matches!(meta.inputs[3].kind, InputKind::Session { options: None }));
    assert!(matches!(
        meta.inputs[4].kind,
        InputKind::Session {
            options: Some(["0930-1600", "0000-0000"])
        }
    ));
    assert!(matches!(meta.inputs[5].kind, InputKind::Time));
    assert!(matches!(meta.inputs[6].kind, InputKind::Price { .. }));
    let mut inputs = meta.default_inputs();
    assert_eq!(inputs.text("notes"), "first\nsecond");
    assert_eq!(inputs.text("interval"), "");
    assert_eq!(inputs.text("hours"), "0930-1600:23456");
    let tf = Timeframe::new(1, Unit::Minute);
    let b = Bar {
        time: 1_700_000_000_000,
        open: 1.0,
        high: 1.0,
        low: 1.0,
        close: 1.0,
        quote_volume: None,
        volume: 1.0,
    };
    let run = |inputs: &Inputs| script.study(inputs).run_with(&[b], &[true], tf).plots;
    let defaults = run(&inputs);
    assert_eq!(defaults[0], [1_700_000_000_123.0]);
    assert_eq!(defaults[1], [2.375]);
    assert_eq!(defaults[2], [12.0]);
    let study = Instance::with_factory(meta, &inputs, script.factory());
    assert_eq!(study.plot_spec(0).display(), Display::NONE);
    inputs.set("at", Value::Text("2024-01-31 09:30".into()));
    assert_eq!(run(&inputs.normalized(meta))[0], [1_706_693_400_000.0]);
    assert_eq!(study.with_inputs(&inputs).plot_spec(0).display(), Display::ALL);
    inputs.set("preset", Value::Text("1M".into()));
    assert_eq!(inputs.normalized(meta).text("preset"), "1D");
}

/// Limits the wrong way round are the script's mistake, not a crash when
/// the saved settings are read back.
#[test]
fn limits_the_wrong_way_round_never_crash() {
    let script = script("a = input.int(5, \"A\", minval = 10, maxval = 1)\nb = input.float(5.0, \"B\", minval = 3.0, maxval = -3.0)\nplot(a + b)")
        .unwrap();
    let meta = script.meta();
    let mut saved = Inputs::default();
    for spec in &meta.inputs {
        saved.set(spec.id, Value::Int(7));
    }
    let read = saved.normalized(meta);
    assert_eq!(read.values.get(meta.inputs[0].id), Some(&Value::Int(10)));
    assert_eq!(read.values.get(meta.inputs[1].id), Some(&Value::Float(3.0)));
}
