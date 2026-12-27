//! Input controls shared by study settings and the Pine confirmation dialog.

use super::{Done, SymbolSearch, color::color_button, section, study::link_choices};
use crate::app::App;
use crate::chart::Chart;
use crate::i18n::{of_study, tr};
use crate::tip::Tip;
use crate::{icons::ph, theme, theme::Theme, widgets as w};
use egui::{Id, Ui};
use jiff::civil::{Date, Time};
use opentern_core::Timeframe;
use opentern_series::study::{InputDisplay, InputKind, InputSpec, Inputs, Meta, Source, Value};

/// The label column, as `form_row`'s.
const LABEL_W: f32 = 170.0;

pub(crate) type InputPicker = Option<(&'static str, Box<SymbolSearch>)>;

pub(crate) fn show_input_picker(
    ui: &mut Ui,
    app: &mut App,
    t: &Theme,
    picking: &mut InputPicker,
    inputs: &mut Inputs,
) -> bool {
    let Some((id, search)) = picking else { return false };
    let back = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let done = search.show(ui, app, t);
    if let Some(sym) = search.picked.take() {
        inputs.set(id, Value::Text(sym.id));
        *picking = None;
        return true;
    }
    if back || matches!(done, Done::Close) {
        *picking = None;
    }
    false
}

struct InputSection<'a> {
    group: Option<&'static str>,
    rows: Vec<InputRow<'a>>,
}

struct InputRow<'a> {
    inline: Option<&'static str>,
    fields: Vec<&'a InputSpec>,
}

impl InputRow<'_> {
    fn tooltip(&self) -> Option<&'static str> {
        self.fields.iter().rev().find_map(|spec| spec.presentation.tooltip)
    }
}

fn input_sections(specs: &[InputSpec], confirm: bool) -> Vec<InputSection<'_>> {
    let mut sections: Vec<InputSection<'_>> = Vec::new();
    for spec in specs.iter().filter(|s| !confirm || s.presentation.confirm) {
        let group = spec.group;
        let index = if spec.presentation.display == InputDisplay::Legacy {
            // Existing hosts use headings for consecutive runs of inputs.
            sections.len().checked_sub(1).filter(|&i| sections[i].group == group)
        } else {
            sections.iter().position(|section| section.group == group)
        };
        let index = index.unwrap_or_else(|| {
            sections.push(InputSection {
                group,
                rows: Vec::new(),
            });
            sections.len() - 1
        });
        let rows = &mut sections[index].rows;
        let inline = spec.presentation.inline;
        if inline.is_some()
            && let Some(row) = rows.iter_mut().find(|r| r.inline == inline)
        {
            row.fields.push(spec);
        } else {
            rows.push(InputRow {
                inline,
                fields: vec![spec],
            });
        }
    }
    sections
}

pub(crate) fn input_form(
    ui: &mut Ui,
    t: &Theme,
    meta: &Meta,
    chart: &Chart,
    uid: Option<u64>,
    inputs: &mut Inputs,
    picking: &mut InputPicker,
) -> bool {
    let links = link_choices(chart, uid.unwrap_or(0));
    let mut changed = false;
    for group in input_sections(&meta.inputs, uid.is_none()) {
        if let Some(group) = group.group {
            section(ui, t, of_study(meta, group));
        }
        for row in group.rows {
            let tooltip = |ui: &mut Ui| {
                if let Some(tooltip) = row.tooltip() {
                    ui.label(egui::RichText::new(ph::INFO).font(theme::regular(14.0)).color(t.text3))
                        .tip(crate::tip::plain(tooltip));
                }
            };
            let first = row.fields[0];
            let first_active = first.is_active(inputs);
            let rest: Vec<(&InputSpec, bool)> = row.fields[1..].iter().map(|s| (*s, s.is_active(inputs))).collect();
            // One input's control; an inactive one is greyed and ignores edits.
            let mut control = |ui: &mut Ui, spec: &InputSpec| {
                let active = spec.is_active(inputs);
                let mut value = inputs.values.get(spec.id).unwrap_or(&spec.default).clone();
                ui.add_enabled_ui(active, |ui| {
                    let ctx = ControlContext {
                        t,
                        meta,
                        chart,
                        links: &links,
                    };
                    if input_control(ui, &ctx, spec, &mut value, picking) && active {
                        inputs.set(spec.id, value.clone());
                        changed = true;
                    }
                });
            };
            // The first input's title in the label column, as every row; an
            // inline row's other inputs follow with their titles beside them.
            let label = |ui: &mut Ui, spec: &InputSpec, active: bool| {
                if !spec.title.is_empty() {
                    let c = if active { t.text2 } else { t.text3 };
                    ui.label(
                        egui::RichText::new(of_study(meta, spec.title))
                            .font(theme::regular(13.0))
                            .color(c),
                    );
                }
            };
            ui.horizontal(|ui| {
                let galley = ui.painter().layout(
                    of_study(meta, first.title).to_string(),
                    theme::regular(13.0),
                    t.text2,
                    LABEL_W - 12.0,
                );
                let h = (galley.size().y + 8.0).max(34.0);
                let (r, _) = ui.allocate_exact_size(egui::vec2(LABEL_W, h), egui::Sense::hover());
                let c = if first_active { t.text2 } else { t.text3 };
                ui.painter()
                    .galley(egui::pos2(r.left(), r.center().y - galley.size().y / 2.0), galley, c);
                control(ui, first);
                for (spec, active) in rest {
                    ui.add_space(6.0);
                    label(ui, spec, active);
                    control(ui, spec);
                }
                tooltip(ui);
            });
        }
    }
    changed
}

struct ControlContext<'a> {
    t: &'a Theme,
    meta: &'a Meta,
    chart: &'a Chart,
    links: &'a [(String, String)],
}

fn input_control(
    ui: &mut Ui,
    ctx: &ControlContext<'_>,
    spec: &InputSpec,
    value: &mut Value,
    picking: &mut InputPicker,
) -> bool {
    let id = ui.id().with(("input", spec.id));
    if !ui.is_enabled() {
        // The numeric widget also handles arrow keys directly when it has focus.
        ui.memory_mut(|m| m.surrender_focus(id));
    }
    match (&spec.kind, value) {
        (InputKind::Int { min, max, step }, Value::Int(v)) => {
            let mut x = *v as f64;
            let changed = w::number(ui, id, &mut x, *step as f64, *min as f64, *max as f64, 0);
            if changed {
                *v = x as i64;
            }
            changed
        }
        (InputKind::Float { min, max, step } | InputKind::Price { min, max, step }, Value::Float(v)) => {
            let precision = if matches!(spec.kind, InputKind::Price { .. }) {
                ctx.chart.symbol.precision().max(1)
            } else {
                1
            };
            let places = w::decimals_of(*step).max(w::decimals_of(*v)).max(precision);
            w::number(ui, id, v, *step, *min, *max, places)
        }
        (InputKind::Bool, Value::Bool(v)) => w::checkbox(ui, v, "").changed(),
        (InputKind::Source, Value::Text(v)) => {
            let shown = match ctx.links.iter().find(|(key, _)| key == v) {
                Some((_, name)) => name.as_str(),
                None if opentern_series::study::parse_link(v).is_some() => "—",
                None => tr(v),
            };
            let mut changed = false;
            w::combo(spec.id).selected_text(shown).show_ui(ui, |ui| {
                for s in Source::ALL {
                    changed |= w::option_value(ui, v, s.name().to_string(), tr(s.name())).changed();
                }
                for (key, name) in ctx.links {
                    changed |= w::option_value(ui, v, key.clone(), name.as_str()).changed();
                }
            });
            changed
        }
        (InputKind::Text, Value::Text(v)) => ui.add(w::field(v).desired_width(180.0)).changed(),
        (InputKind::TextArea, Value::Text(v)) => {
            ui.add(w::area(v).id(id).desired_width(240.0).desired_rows(4)).changed()
        }
        (InputKind::Timeframe { options: None, version }, Value::Text(v)) => {
            timeframe_input(ui, id, v, ctx.chart.tf, *version)
        }
        (InputKind::Session { options: None }, Value::Text(v)) => session_input(ui, id, v),
        (InputKind::Time, Value::Text(v)) => time_input(ui, ctx.t, id, v, &ctx.chart.tz, &ctx.chart.sym_tz),
        (InputKind::Symbol, Value::Text(v)) => {
            let shown = if v.is_empty() { "—" } else { v.as_str() };
            if w::button(ui, w::Kind::Secondary, true, Some(ph::MAGNIFYING_GLASS), shown).clicked() {
                *picking = Some((spec.id, Box::new(SymbolSearch::for_input())));
            }
            false
        }
        (InputKind::Color, Value::Text(v)) => {
            let mut c = crate::scripting::parse_color(v);
            let changed = color_button(ui, ctx.t, &mut c);
            if changed {
                *v = format!("#{:08X}", c.0);
            }
            changed
        }
        (
            InputKind::Choice(opts)
            | InputKind::NumericChoice { options: opts, .. }
            | InputKind::Timeframe {
                options: Some(opts), ..
            }
            | InputKind::Session { options: Some(opts) },
            Value::Text(v),
        ) => {
            let mut changed = false;
            w::combo(spec.id)
                .width(180.0)
                .selected_text(of_study(ctx.meta, v))
                .show_ui(ui, |ui| {
                    for o in opts.iter() {
                        changed |= w::option_value(ui, v, o.to_string(), of_study(ctx.meta, o)).changed();
                    }
                });
            changed
        }
        _ => false,
    }
}

fn timeframe_input(ui: &mut Ui, id: Id, value: &mut String, chart_tf: Timeframe, version: u8) -> bool {
    let shown = if value.is_empty() { tr("Chart") } else { value.as_str() };
    let mut changed = false;
    w::combo(id).width(140.0).selected_text(shown).show_ui(ui, |ui| {
        changed |= w::option_value(ui, value, String::new(), tr("Chart")).changed();
        if let Some(current) = opentern_pine::parse_timeframe(value)
            && !Timeframe::STANDARD.contains(&current)
            && current != chart_tf
        {
            let label = current.label();
            changed |= w::option_value(ui, value, value.clone(), label).changed();
        }
        for tf in Timeframe::STANDARD
            .iter()
            .chain((!Timeframe::STANDARD.contains(&chart_tf)).then_some(&chart_tf))
        {
            let key = opentern_pine::timeframe_string(*tf, version);
            // Keep the spelling used by existing inputs ("D" and "1D").
            let key = if opentern_pine::parse_timeframe(value) == Some(*tf) {
                value.clone()
            } else {
                key
            };
            changed |= w::option_value(ui, value, key, tf.label()).changed();
        }
    });
    changed
}

/// Allow partial typing without storing invalid session or timestamp values.
fn draft_field(ui: &mut Ui, id: Id, value: &str, width: f32, hint: &str) -> (String, bool) {
    let draft_id = id.with("draft");
    let mut text = ui
        .memory(|m| m.has_focus(id))
        .then(|| ui.data(|d| d.get_temp::<String>(draft_id)))
        .flatten()
        .unwrap_or_else(|| value.to_string());
    let response = ui.add(w::field(&mut text).id(id).desired_width(width).hint_text(hint));
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(draft_id, text.clone()));
    } else {
        ui.data_mut(|d| d.remove::<String>(draft_id));
    }
    (text, response.changed())
}

fn session_input(ui: &mut Ui, id: Id, value: &mut String) -> bool {
    let (range, suffix) = value.split_at(value.find([',', ':']).unwrap_or(value.len()));
    let (start, end) = range
        .split_once('-')
        .and_then(|(a, b)| Some((Time::strptime("%H%M", a).ok()?, Time::strptime("%H%M", b).ok()?)))
        .unwrap_or((Time::MIN, Time::MIN));
    let (new_start, new_end) = ui
        .horizontal(|ui| {
            let a = session_end(ui, id.with("start"), start);
            ui.label("–");
            let b = session_end(ui, id.with("end"), end);
            (a, b)
        })
        .inner;
    if new_start.is_none() && new_end.is_none() {
        return false;
    }
    let text = format!(
        "{}-{}{suffix}",
        new_start.unwrap_or(start).strftime("%H%M"),
        new_end.unwrap_or(end).strftime("%H%M"),
    );
    if text == *value {
        return false;
    }
    *value = text;
    true
}

fn session_end(ui: &mut Ui, id: Id, current: Time) -> Option<Time> {
    let shown = current.strftime("%H:%M").to_string();
    let (text, edited) = draft_field(ui, id, &shown, 72.0, "HH:MM");
    if edited {
        Time::strptime("%H:%M", text.trim()).ok()
    } else {
        None
    }
}

/// A time input: its date (typed, or picked from a month) and its time,
/// shown in `tz`; legacy text values are read in the symbol's `sym_tz`.
pub(crate) fn time_input(
    ui: &mut Ui,
    t: &Theme,
    id: Id,
    value: &mut String,
    tz: &jiff::tz::TimeZone,
    sym_tz: &jiff::tz::TimeZone,
) -> bool {
    let date = opentern_pine::parse_input_time(value, sym_tz)
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map(|ts| ts.to_zoned(tz.clone()));
    let day = date.as_ref().map(|z| z.date().to_string()).unwrap_or_default();
    // Seconds only when it has some.
    let clock = date
        .as_ref()
        .map(|z| {
            let pat = if z.time().second() == 0 { "%H:%M" } else { "%H:%M:%S" };
            z.time().strftime(pat).to_string()
        })
        .unwrap_or_default();
    let current = date.as_ref().map(|z| z.date());
    let ((day, day_changed), (clock, clock_changed)) = ui
        .horizontal(|ui| {
            let day = draft_field(ui, id.with("date"), &day, 118.0, "YYYY-MM-DD");
            // A month to pick the day from, beside the typed date.
            let picked = w::date_picker(ui, t, id.with("calendar"), current, tz);
            let time = draft_field(ui, id.with("time"), &clock, 80.0, "HH:MM");
            let day = match picked {
                Some(d) => (d.to_string(), true),
                None => day,
            };
            (day, time)
        })
        .inner;
    // A day picked with no time yet starts at midnight.
    let clock = if clock.trim().is_empty() && day_changed {
        "00:00".to_string()
    } else {
        clock
    };
    if (day_changed || clock_changed)
        && let Ok(date) = Date::strptime("%Y-%m-%d", day.trim())
        && let Ok(time) = clock.trim().parse::<Time>()
        && let Ok(zoned) = date.to_datetime(time).to_zoned(tz.clone())
    {
        let ms = zoned.timestamp().as_millisecond().to_string();
        if ms != *value {
            *value = ms;
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::{Modal, StudySettings};
    use crate::drive::Driver;
    use egui::{Event, Key, Modifiers, Rect};

    fn write(d: &Driver, body: &str) {
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("phase1.pine"), format!("//@version=6\n{body}\n")).unwrap();
    }

    fn study(d: &Driver) -> &crate::chart::StudyView {
        d.app
            .chart
            .studies
            .iter()
            .find(|s| s.meta().id == "pine:phase1.pine")
            .unwrap()
    }

    fn rect(d: &mut Driver, text: &str) -> Rect {
        d.text_rect(text).unwrap_or_else(|| panic!("missing {text:?}"))
    }

    fn click(d: &mut Driver, text: &str) {
        let target = rect(d, text).center();
        d.click(target);
    }

    fn replace_text(d: &mut Driver, old: &str, new: &str) {
        click(d, old);
        d.key(Key::A, Modifiers::COMMAND);
        d.frame(vec![Event::Text(new.into())]);
    }

    #[test]
    fn pine_input_rows_keep_group_order_and_use_the_last_written_tooltip() {
        let script = opentern_pine::compile(
            r#"//@version=6
indicator("Layout")
a = input.int(1, "First", inline = "x", group = "One", tooltip = "Earlier")
other = input.int(2, "Other", inline = "x", group = "Two")
b = input.int(3, "Second", inline = "x", group = "One", tooltip = "Later\nDetail")
c = input.int(4, "Third", inline = "x", group = "One")
d = input.int(5, "Own row", group = "One")
e = input.int(6, "Case sensitive", inline = "X", group = "One")
plot(a)
"#,
            "layout.pine",
            Default::default(),
        )
        .unwrap();
        let sections = input_sections(&script.meta().inputs, false);
        assert_eq!(
            sections.iter().map(|s| s.group).collect::<Vec<_>>(),
            [Some("One"), Some("Two")]
        );
        let rows = &sections[0].rows;
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows[0].fields.iter().map(|s| s.title).collect::<Vec<_>>(),
            ["First", "Second", "Third"]
        );
        assert_eq!(rows[0].tooltip(), Some("Later\nDetail"));
        assert_eq!(sections[1].rows[0].fields[0].title, "Other");
    }

    #[test]
    fn pine_inputs_render_inline_tooltip_and_active_transitions() {
        let mut d = Driver::new("pine-input-settings");
        write(
            &d,
            r#"
indicator("Settings check", overlay = true)
gate = input.bool(false, "Activate threshold", group = "Parameters")
x = input.int(217, "Threshold field", inline = "limits", group = "Parameters", tooltip = "Earlier tip", active = gate)
y = input.int(319, "Upper field", inline = "limits", group = "Parameters", tooltip = "Last tip\nNext line")
plot(x + y)
"#,
        );
        assert!(!d.app.add_script("phase1.pine"));
        let uid = study(&d).uid;
        d.app.modal = StudySettings::new(&d.app, uid).map(Modal::Study);
        d.frame(vec![]);
        let a = rect(&mut d, "Threshold field");
        let b = rect(&mut d, "Upper field");
        let tooltip = rect(&mut d, ph::INFO);
        assert!((a.center().y - b.center().y).abs() <= 2.0);
        assert!(a.right() < b.left() && b.right() < tooltip.left());
        d.move_to(tooltip.center());
        for _ in 0..50 {
            d.frame(vec![]);
        }
        assert!(d.texts().iter().any(|text| text == "Last tip\nNext line"));

        let gate = rect(&mut d, "Activate threshold").left_center() + egui::vec2(182.0, 0.0);
        click(&mut d, "217");
        d.key(Key::ArrowUp, Modifiers::NONE);
        assert_eq!(study(&d).inst.inputs.int("threshold_field"), 217);
        d.click(gate);
        assert!(study(&d).inst.inputs.bool("activate_threshold"));
        click(&mut d, "217");
        d.key(Key::ArrowUp, Modifiers::NONE);
        assert_eq!(study(&d).inst.inputs.int("threshold_field"), 218);
        d.click(gate);
        assert!(!study(&d).inst.inputs.bool("activate_threshold"));
        click(&mut d, "218");
        d.key(Key::ArrowUp, Modifiers::NONE);
        assert_eq!(study(&d).inst.inputs.int("threshold_field"), 218);
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn pine_settings_toggle_portfolio_display_alias() {
        use opentern_series::study::Display;

        let mut d = Driver::new("pine-portfolio-display");
        write(
            &d,
            r#"
indicator("Portfolio display", overlay = true)
showPortfolio = input.bool(false, "Mostra Portafoglio")
var portfolioDisplay = showPortfolio ? display.all : display.none
p1 = plot(close, display = portfolioDisplay)
p2 = plot(open, display = portfolioDisplay)
fill(p1, p2, display = portfolioDisplay)
"#,
        );
        assert!(!d.app.add_script("phase1.pine"));
        let uid = study(&d).uid;
        d.app.modal = StudySettings::new(&d.app, uid).map(Modal::Study);
        d.frame(vec![]);
        let toggle = rect(&mut d, "Mostra Portafoglio").left_center() + egui::vec2(182.0, 0.0);

        for (index, enabled) in [false, true, false].into_iter().enumerate() {
            if index != 0 {
                d.click(toggle);
            }
            let s = study(&d);
            assert_eq!(s.inst.inputs.bool("mostra_portafoglio"), enabled);
            let expected = if enabled { Display::ALL } else { Display::NONE };
            for plot in 0..2 {
                assert_eq!(s.look.plots[plot].display(s.inst.plot_spec(plot)), expected);
            }
            assert_eq!(s.inst.fill_visible(0), enabled);
        }
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn pine_source_links_keep_plot_indexes_and_skip_color_only_plots() {
        let mut d = Driver::new("pine-source-link-plots");
        write(
            &d,
            r#"
indicator("Source plots")
bgcolor(color.blue, title = "Background color")
plot(close, title = "Close line")
barcolor(color.red, title = "Bar color")
plot(open, title = "Open line")
"#,
        );
        assert!(!d.app.add_script("phase1.pine"));
        let uid = study(&d).uid;
        let links: Vec<_> = link_choices(&d.app.chart, 0)
            .into_iter()
            .filter(|(key, _)| opentern_series::study::parse_link(key).is_some_and(|(owner, _)| owner == uid))
            .collect();
        assert_eq!(
            links,
            [
                (
                    opentern_series::study::link_key(uid, 1),
                    "Source plots · Close line".to_owned()
                ),
                (
                    opentern_series::study::link_key(uid, 3),
                    "Source plots · Open line".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn pine_display_reaches_status_line_and_data_window_independently() {
        let mut d = Driver::new("pine-input-display");
        write(
            &d,
            r#"
indicator("Display example", overlay = true)
a = input.int(121, "Status", display = display.status_line)
b = input.int(242, "Window", display = display.data_window)
c = input.int(363, "Settings only", display = display.none)
plot(a + b + c)
"#,
        );
        d.app.layout.widget = Some(crate::shell::Widget::ObjectTree);
        d.app.side.obj_tab = crate::side::ObjTab::Data;
        d.app.chart.style.show_study_inputs = true;
        d.app.add_script("phase1.pine");
        d.frame(vec![]);
        d.move_to(d.at(0.5, 0.5));
        assert!(d.text_rect("Display example 121").is_some());
        assert!(d.text_rect("Display example 242").is_some());
        assert!(d.text_rect("Display example 363").is_none());
        let uid = study(&d).uid;
        d.app.modal = StudySettings::new(&d.app, uid).map(Modal::Study);
        d.frame(vec![]);
        assert!(d.text_rect("Settings only").is_some());
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn pine_confirms_multiple_inputs_before_adding_to_the_chart() {
        let mut d = Driver::new("pine-confirm-inputs");
        let source = r#"
indicator("Confirm example", overlay = true)
base = input.int(227, "First required", confirm = true)
extra = input.float(5.5, "Second required", confirm = true)
o = input.int(13, "Only in settings")
anchor = input.price(4.5, "Adjustable price")
at = input.time(1700000000000, "Adjustable time", confirm = false)
entry = input.price(8.5, "Required price", confirm = true)
start = input.time(1700000060000, "Required time", confirm = true)
plot(base + extra + o)
"#;
        write(&d, source);
        assert!(d.app.add_script("phase1.pine"));
        d.frame(vec![]);
        assert!(d.app.chart.studies.iter().all(|s| s.meta().id != "pine:phase1.pine"));
        assert!(d.app.scripts.iter().all(|r| r.file != "phase1.pine"));
        assert!(d.app.modal.is_none());
        d.click(d.at(0.65, 0.4));
        d.click(d.at(0.70, 0.55));
        assert!(d.text_rect("First required").is_some());
        assert!(d.text_rect("Second required").is_some());
        assert!(d.text_rect("Adjustable price").is_none());
        assert!(d.text_rect("Adjustable time").is_none());
        assert!(d.text_rect("Required price").is_some());
        assert!(d.text_rect("Required time").is_some());
        assert!(d.text_rect("Only in settings").is_none());
        click(&mut d, tr("Cancel"));
        assert!(d.app.modal.is_none());
        assert!(d.app.chart.studies.iter().all(|s| s.meta().id != "pine:phase1.pine"));
        assert!(d.app.add_script("phase1.pine"));
        d.frame(vec![]);
        d.click(d.at(0.65, 0.4));
        d.click(d.at(0.70, 0.55));
        click(&mut d, "227");
        d.key(Key::ArrowUp, Modifiers::NONE);
        click(&mut d, "5.5");
        d.key(Key::ArrowUp, Modifiers::NONE);
        click(&mut d, tr("Ok"));
        assert_eq!(study(&d).inst.inputs.int("first_required"), 228);
        assert_eq!(study(&d).inst.inputs.float("second_required"), 6.5);
        assert_eq!(study(&d).inst.inputs.int("only_in_settings"), 13);
        let uid = study(&d).uid;
        d.app.modal = StudySettings::new(&d.app, uid).map(Modal::Study);
        d.frame(vec![]);
        assert!(d.text_rect("Adjustable price").is_some());
        assert!(d.text_rect("Adjustable time").is_some());
        let saved = d
            .app
            .chart
            .state()
            .studies
            .into_iter()
            .find(|s| s.id == "pine:phase1.pine")
            .unwrap();
        let mut restored = Driver::new("pine-confirm-restore");
        write(&restored, source);
        restored.app.chart.pending_scripts.push(saved);
        restored.app.sync_scripts();
        assert!(restored.app.modal.is_none());
        assert_eq!(study(&restored).inst.inputs.float("second_required"), 6.5);
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn pine_settings_edit_specialized_values_without_markers() {
        let mut d = Driver::new("pine-specialized-inputs");
        write(
            &d,
            r#"
indicator("Specialized settings")
notes = input.text_area("before", "Notes field")
tf = input.timeframe("", "Interval field")
hours = input.session("0930-1600:23456", "Session field")
at = input.time(1700000000000, "Timestamp field")
price = input.price(2.375, "Price field")
plot(at)
"#,
        );
        let zone = jiff::tz::TimeZone::UTC;
        d.app.chart.tz = zone.clone();
        assert!(!d.app.add_script("phase1.pine"));
        let uid = study(&d).uid;
        d.app.modal = StudySettings::new(&d.app, uid).map(Modal::Study);
        d.frame(vec![]);
        replace_text(&mut d, "before", "hello\nworld");
        assert_eq!(study(&d).inst.inputs.text("notes_field"), "hello\nworld");
        click(&mut d, tr("Chart"));
        click(&mut d, "5m");
        assert_eq!(study(&d).inst.inputs.text("interval_field"), "5");
        replace_text(&mut d, "09:30", "08:15");
        assert_eq!(study(&d).inst.inputs.text("session_field"), "0815-1600:23456");
        replace_text(&mut d, "2023-11-14", "2023-11-15");
        let ms = opentern_pine::parse_input_time(study(&d).inst.inputs.text("timestamp_field"), &zone);
        assert_eq!(ms, Some(1_700_086_400_000));
        // The calendar beside the date picks a day and keeps the time.
        click(&mut d, ph::CALENDAR_BLANK);
        assert!(d.text_rect("November 2023").is_some(), "the date's month");
        click(&mut d, "17");
        let ms = opentern_pine::parse_input_time(study(&d).inst.inputs.text("timestamp_field"), &zone);
        assert_eq!(ms, Some(1_700_259_200_000));
        assert!(d.text_rect("November 2023").is_none(), "closed after picking");
        click(&mut d, "2.375");
        d.key(Key::ArrowUp, Modifiers::NONE);
        assert_eq!(study(&d).inst.inputs.float("price_field"), 2.475);
        assert_eq!(d.app.panics, 0);
    }
}
