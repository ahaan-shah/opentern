//! An indicator's settings, as on TradingView: Inputs, Style and
//! Visibility tabs, a Defaults menu, and changes previewed live on the
//! chart (Cancel puts things back).

use super::color::color_button;
use super::study_inputs::{InputPicker, input_form, show_input_picker};
use super::{Done, form_row, frame, section};
use crate::app::App;
use crate::chart::StudyLook;
use crate::chart::style::UNIT_NAMES;
use crate::i18n::{nt, of_study, tr, trf};
use crate::icons::ph;
use crate::motion;
use crate::presets::{self, Preset};
use crate::theme::Theme;
use crate::tip::Tip;
use egui::{Align, Layout, Ui};
use opentern_series::study::{InputKind, InputSurface, Inputs, LineStyle, PlotStyle, Source, Value};

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Inputs,
    Style,
    Visibility,
}

pub struct StudySettings {
    uid: u64,
    tab: Tab,
    orig: (Inputs, StudyLook),
    inputs: Inputs,
    look: StudyLook,
    /// The symbol search open over the dialog, for this input.
    pub(crate) picking: InputPicker,
    /// Save as preset: its name so far, asked for in place of the settings.
    pub(crate) naming: Option<String>,
    /// Import: the file picker's answer, read already.
    importing: Option<crossbeam_channel::Receiver<Option<presets::Read>>>,
    /// The strategy's own settings from before a preset changed them.
    props: Option<(String, serde_json::Value)>,
}

/// The other indicators' plots study `me`'s `Source` inputs can read
/// ("indicator on indicator"): (link key, name). Never a study that
/// already reads `me`, directly or through others (that would be a loop).
pub(crate) fn link_choices(chart: &crate::chart::Chart, me: u64) -> Vec<(String, String)> {
    let readers = chart.readers_of(me);
    chart
        .studies
        .iter()
        .filter(|s| s.uid != me && !readers.contains(&s.uid))
        .flat_map(|s| {
            let meta = s.meta();
            let name = chart.study_title_at(s, InputSurface::Other);
            meta.plots
                .iter()
                .enumerate()
                .filter(|(_, p)| !p.style.colors_only())
                .map(move |(i, p)| {
                    (
                        opentern_series::study::link_key(s.uid, i),
                        format!("{name} · {}", of_study(meta, p.title)),
                    )
                })
        })
        .collect()
}

impl StudySettings {
    /// Opens on the Style tab (for screenshots).
    pub(crate) fn show_style(&mut self) {
        self.tab = Tab::Style;
    }
}

pub fn line_style_name(s: LineStyle) -> &'static str {
    match s {
        LineStyle::Solid => nt!("Solid"),
        LineStyle::Dashed => nt!("Dashed"),
        LineStyle::Dotted => nt!("Dotted"),
    }
}

/// A freshly compiled study waiting for confirmation before it joins the chart.
pub struct ConfirmInputs {
    pending: Option<(crate::scripting::ScriptRun, opentern_pine::Script)>,
    inputs: Inputs,
    pub(crate) picking: InputPicker,
}

impl ConfirmInputs {
    pub(crate) fn new(run: crate::scripting::ScriptRun, script: opentern_pine::Script) -> Self {
        let inputs = script.meta().default_inputs();
        let mut confirmed = script.meta().inputs.iter().filter(|spec| spec.presentation.confirm);
        // Keep the symbol search shortcut for scripts that ask for just one symbol.
        let picking = match (confirmed.next(), confirmed.next()) {
            (Some(spec), None) if matches!(spec.kind, InputKind::Symbol) && spec.is_active(&inputs) => {
                Some((spec.id, Box::new(super::SymbolSearch::for_input())))
            }
            _ => None,
        };
        Self {
            pending: Some((run, script)),
            inputs,
            picking,
        }
    }

    pub(crate) fn place(&mut self, draft: Inputs) {
        self.inputs.values.extend(draft.values);
    }

    pub(crate) fn show(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) -> Done {
        let Some((_, script)) = &self.pending else {
            return Done::Close;
        };
        if self.picking.is_some() {
            show_input_picker(ui, app, t, &mut self.picking, &mut self.inputs);
            return Done::Keep;
        }
        let mut accept = false;
        let mut cancel = false;
        let closed = frame(ui, t, tr("Confirm inputs"), 480.0, |ui| {
            let meta = script.meta();
            ui.label(of_study(meta, meta.name));
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                ui.set_width(480.0 - 12.0);
                input_form(ui, t, meta, &app.chart, None, &mut self.inputs, &mut self.picking);
            });
            ui.separator();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                accept = crate::widgets::primary(ui, tr("Ok")).clicked();
                cancel = crate::widgets::secondary(ui, tr("Cancel")).clicked();
            });
        });
        if accept && let Some((run, script)) = self.pending.take() {
            app.attach_confirmed_pine(run, script, std::mem::take(&mut self.inputs));
        }
        if accept || cancel || closed {
            Done::Close
        } else {
            Done::Keep
        }
    }
}

impl StudySettings {
    pub fn new(app: &App, uid: u64) -> Option<StudySettings> {
        let s = app.chart.studies.iter().find(|s| s.uid == uid)?;
        Some(StudySettings {
            uid,
            tab: if s.meta().inputs.is_empty() {
                Tab::Style
            } else {
                Tab::Inputs
            },
            orig: (s.inst.inputs.clone(), s.look.clone()),
            inputs: s.inst.inputs.clone(),
            look: s.look.clone(),
            picking: None,
            naming: None,
            importing: None,
            props: None,
        })
    }

    pub fn cancel(&self, app: &mut App) {
        app.chart.set_inputs(self.uid, &self.orig.0);
        if let Some(s) = app.chart.study_mut(self.uid) {
            s.look = self.orig.1.clone();
        }
        if let Some((file, was)) = &self.props
            && app.strategy_overrides(file) != *was
        {
            app.set_strategy_overrides(file, was.clone());
        }
    }

    /// Puts a preset's inputs (and a strategy's properties) on the study,
    /// as if set by hand; the look stays.
    pub(crate) fn apply_preset(&mut self, app: &mut App, p: &Preset) {
        if self.props.is_none() {
            let file = app.preset_strategy(self.uid).map(|s| s.file);
            self.props = file.map(|f| (f.clone(), app.strategy_overrides(&f)));
        }
        app.apply_preset(self.uid, p);
        if let Some(s) = app.chart.studies.iter().find(|s| s.uid == self.uid) {
            self.inputs = s.inst.inputs.clone();
        }
    }

    /// The study's settings as a preset called `name`.
    fn preset(&self, app: &App, meta: &opentern_series::Meta, name: &str) -> Preset {
        Preset::of(meta, &self.inputs, app.preset_strategy(self.uid).as_ref(), name)
    }

    /// A picked file: applied and added to the list, or one sentence why not.
    pub(crate) fn import_preset(&mut self, app: &mut App, meta: &'static opentern_series::Meta, read: presets::Read) {
        let strategy = app.preset_strategy(self.uid).is_some();
        match read.and_then(|(stem, bytes)| Preset::read(&bytes, &stem, meta, strategy)) {
            Ok(mut p) => {
                self.apply_preset(app, &p);
                p.name = app.free_preset_name(meta, &p);
                app.save_preset(meta, &p);
            }
            Err(e) => app.notify(ph::WARNING, nt!("Couldn't import"), &e, None),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) -> Done {
        let Some(meta) = app.chart.studies.iter().find(|s| s.uid == self.uid).map(|s| s.meta()) else {
            return Done::Close;
        };
        // A symbol input's search, in place of the settings until it's done
        // (Esc or its X goes back to them).
        if self.picking.is_some() {
            if show_input_picker(ui, app, t, &mut self.picking, &mut self.inputs) {
                app.chart.set_inputs(self.uid, &self.inputs);
                if let Some(s) = app.chart.studies.iter().find(|s| s.uid == self.uid) {
                    self.inputs = s.inst.inputs.clone();
                }
            }
            return Done::Keep;
        }
        let answer = self.importing.as_ref().map(|rx| rx.try_recv());
        if answer
            .as_ref()
            .is_some_and(|a| *a != Err(crossbeam_channel::TryRecvError::Empty))
        {
            self.importing = None;
        }
        if let Some(Ok(Some(read))) = answer {
            self.import_preset(app, meta, read);
        }
        if let Some(mut name) = self.naming.take() {
            let taken = app.has_preset(meta, &presets::clean(&name));
            let replaces = taken.then(|| trf!("{}  Saving replaces the preset with this name.", ph::INFO));
            match super::name_form(ui, t, tr("Save as preset"), &mut name, replaces, |_| {}, |_| {}) {
                super::Named::Asking => self.naming = Some(name),
                super::Named::Cancel => {}
                super::Named::Save => app.save_preset(meta, &self.preset(app, meta, &name)),
            }
            return Done::Keep;
        }
        let mut done = Done::Keep;
        let mut inputs_changed = false;
        let mut look_changed = false;
        let closed = frame(ui, t, of_study(meta, meta.name), 480.0, |ui| {
            let mut tabs = vec![
                (Tab::Inputs, tr("Inputs")),
                (Tab::Style, tr("Style")),
                (Tab::Visibility, tr("Visibility")),
            ];
            if meta.inputs.is_empty() {
                tabs.remove(0);
            }
            crate::widgets::segmented(ui, t, &mut self.tab, &tabs);
            ui.add_space(4.0);
            ui.separator();
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                ui.set_width(480.0 - 12.0);
                match self.tab {
                    Tab::Inputs => {
                        inputs_changed = input_form(
                            ui,
                            t,
                            meta,
                            &app.chart,
                            Some(self.uid),
                            &mut self.inputs,
                            &mut self.picking,
                        );
                    }
                    Tab::Style => look_changed = self.style_tab(ui, t, meta),
                    Tab::Visibility => {
                        section(ui, t, tr("Show on intervals"));
                        for (i, name) in UNIT_NAMES.iter().enumerate() {
                            look_changed |=
                                crate::widgets::checkbox(ui, &mut self.look.intervals[i], tr(name)).changed();
                        }
                    }
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                let resp = crate::widgets::button(
                    ui,
                    crate::widgets::Kind::Secondary,
                    true,
                    None,
                    &trf!("Defaults  {}", ph::CARET_DOWN),
                );
                app.still_open(ui, &resp, "study-defaults");
                // The room the list of presets has, above or below the button.
                let screen = ui.ctx().content_rect();
                let room = (resp.rect.top() - screen.top()).max(screen.bottom() - resp.rect.bottom());
                egui::Popup::menu(&resp)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        ui.set_width(230.0);
                        ui.spacing_mut().item_spacing.y = 1.0;
                        self.preset_rows(ui, app, t, meta, room);
                        if self.default_rows(ui, app, t, meta) {
                            inputs_changed = true;
                            look_changed = true;
                        }
                    });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if crate::widgets::primary(ui, tr("Ok")).clicked() {
                        done = Done::Close;
                    }
                    if crate::widgets::secondary(ui, tr("Cancel")).clicked() {
                        self.cancel(app);
                        done = Done::Close;
                    }
                });
            });
        });
        if inputs_changed {
            app.chart.set_inputs(self.uid, &self.inputs);
            // The study normalises its inputs; keep the dialog in step.
            if let Some(s) = app.chart.studies.iter().find(|s| s.uid == self.uid) {
                self.inputs = s.inst.inputs.clone();
            }
        }
        if look_changed && let Some(s) = app.chart.study_mut(self.uid) {
            s.look = self.look.clone();
            app.chart.touch();
        }
        if closed {
            self.cancel(app);
            done = Done::Close;
        }
        done
    }

    /// The Defaults menu's presets: the saved ones (a click applies it, the
    /// × deletes it), Save as preset, Import and Export.
    fn preset_rows(&mut self, ui: &mut Ui, app: &mut App, t: &Theme, meta: &'static opentern_series::Meta, room: f32) {
        use crate::widgets as w;
        if !Preset::possible(meta, app.preset_strategy(self.uid).is_some()) {
            return;
        }
        let names = app.presets(meta);
        if !names.is_empty() {
            // (What the rest of the menu takes; always a few rows.)
            let tall = (room - 250.0).clamp(4.5 * 33.0, 8.5 * 33.0);
            let list = egui::ScrollArea::vertical().id_salt("presets").max_height(tall);
            list.auto_shrink([false, true]).show(ui, |ui| {
                for name in names {
                    let resp = w::menu_item_trailing(ui, t, Some(" "), &name, "", false, 28.0);
                    let at = egui::Rect::from_center_size(
                        resp.rect.right_center() - egui::vec2(16.0, 0.0),
                        egui::vec2(24.0, 24.0),
                    );
                    let x = ui.interact(at, resp.id.with("del"), egui::Sense::click());
                    let near = motion::hover_if(&resp, resp.hovered() || x.hovered());
                    if near > 0.0 {
                        let c = motion::lerp_color(t.text3, t.neg, motion::hover(&x));
                        w::paint_icon(ui.painter(), at.center(), ph::X, 13.0, motion::with_alpha(c, near));
                    }
                    if x.tip(tr("Delete")).clicked() {
                        app.delete_preset(meta, &name);
                    } else if resp.clicked() {
                        if let Some(p) = app.saved_preset(meta, &name) {
                            self.apply_preset(app, &p);
                        }
                        ui.close();
                    }
                }
            });
            w::menu_rule(ui, t);
        }
        if w::menu_item(ui, t, Some(ph::BOOKMARK_SIMPLE), tr("Save as preset"), "", false).clicked() {
            self.naming = Some(String::new());
            ui.close();
        }
        if w::menu_item(ui, t, Some(ph::FILE_ARROW_UP), tr("Import"), "", false).clicked() {
            if self.importing.is_none() {
                self.importing = presets::pick_file(ui.ctx());
            }
            ui.close();
        }
        if w::menu_item(ui, t, Some(ph::FILE_ARROW_DOWN), tr("Export"), "", false).clicked() {
            app.export_preset(meta, self.preset(app, meta, ""));
            ui.close();
        }
        w::menu_rule(ui, t);
    }

    /// Reset settings, Save as default and Restore factory defaults. True
    /// when the inputs and look changed.
    fn default_rows(&mut self, ui: &mut Ui, app: &mut App, t: &Theme, meta: &'static opentern_series::Meta) -> bool {
        let mut changed = false;
        let saved = app.store.indicator_default(meta.id).is_some();
        if crate::widgets::menu_item(
            ui,
            t,
            Some(ph::ARROW_COUNTER_CLOCKWISE),
            tr("Reset settings"),
            "",
            false,
        )
        .clicked()
        {
            (self.inputs, self.look) = app.study_defaults(meta);
            changed = true;
            ui.close();
        }
        if crate::widgets::menu_item(ui, t, Some(ph::FLOPPY_DISK), tr("Save as default"), "", false).clicked() {
            app.save_study_default(meta, &self.inputs, &self.look);
            ui.close();
        }
        if crate::widgets::menu_row(
            ui,
            t,
            Some(ph::FACTORY),
            tr("Restore factory defaults"),
            "",
            false,
            saved,
        )
        .clicked()
        {
            app.clear_study_default(meta);
            self.inputs = meta.default_inputs();
            self.look = StudyLook::defaults(meta);
            changed = true;
            ui.close();
        }
        changed
    }

    fn style_tab(&mut self, ui: &mut Ui, t: &Theme, meta: &opentern_series::Meta) -> bool {
        let mut changed = false;
        let any_line = meta.plots.iter().enumerate().any(|(i, d)| {
            let r = d.resolved(&self.inputs);
            let spec = r.as_ref().unwrap_or(d);
            spec.editable() && self.look.plots.get(i).is_some_and(|l| l.draws_line(spec))
        });
        for (i, declared) in meta.plots.iter().enumerate() {
            let resolved = declared.resolved(&self.inputs);
            let spec = resolved.as_ref().unwrap_or(declared);
            if spec.style == PlotStyle::Hidden {
                continue;
            }
            if !spec.editable() {
                continue;
            }
            let fixed_style = matches!(spec.style, PlotStyle::Shape | PlotStyle::Candle | PlotStyle::OhlcBar)
                || spec.style.colors_only();
            let look = &mut self.look.plots[i];
            let mut toggle = None;
            ui.horizontal(|ui| {
                let mut visible = look.display(spec) != opentern_series::study::Display::NONE;
                if crate::widgets::checkbox(ui, &mut visible, of_study(meta, spec.title)).changed() {
                    look.visible = Some(visible);
                    toggle = Some(visible);
                    changed = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !fixed_style {
                        let mut style = look.style(spec);
                        let mut width = look.width(spec);
                        crate::widgets::combo(("plot-style", i))
                            .width(110.0)
                            .selected_text(tr(style.name()))
                            .show_ui(ui, |ui| {
                                for s in PlotStyle::ALL {
                                    if crate::widgets::option_value(ui, &mut style, s, tr(s.name())).changed() {
                                        look.style = Some(style);
                                        changed = true;
                                    }
                                }
                            });
                        crate::widgets::combo(("plot-width", i))
                            .width(50.0)
                            .selected_text(trf!("{}px", width))
                            .show_ui(ui, |ui| {
                                for w in 1..=4u8 {
                                    if crate::widgets::option_value(ui, &mut width, w, trf!("{w}px")).changed() {
                                        look.width = Some(width);
                                        changed = true;
                                    }
                                }
                            });
                        // Solid, dashed or dotted, for the styles that draw a
                        // line (issue #148); where another plot has one, the
                        // space is kept so the colours line up (not on a row
                        // of several colours, which would reach its name).
                        if look.draws_line(spec) {
                            let mut dash = look.line_style(spec);
                            crate::widgets::combo(("plot-line", i))
                                .width(80.0)
                                .selected_text(tr(line_style_name(dash)))
                                .show_ui(ui, |ui| {
                                    for s in [LineStyle::Solid, LineStyle::Dashed, LineStyle::Dotted] {
                                        if crate::widgets::option_value(ui, &mut dash, s, tr(line_style_name(s)))
                                            .changed()
                                        {
                                            look.line_style = Some(dash);
                                            changed = true;
                                        }
                                    }
                                });
                        } else if any_line && look.colors.len() == 1 {
                            ui.add_space(80.0 + ui.spacing().item_spacing.x);
                        }
                    }
                    for c in look.colors.iter_mut().rev() {
                        changed |= color_button(ui, t, c);
                    }
                });
            });
            // A candle's high, low and close parts follow it.
            if let Some(visible) = toggle
                && matches!(spec.style, PlotStyle::Candle | PlotStyle::OhlcBar)
            {
                for child in self.look.plots.iter_mut().skip(i + 1).take(3) {
                    child.visible = Some(visible);
                }
            }
        }
        if meta.hlines.iter().any(|h| h.editable) {
            section(ui, t, tr("Levels"));
        }
        for (i, spec) in meta.hlines.iter().enumerate() {
            if !spec.editable {
                continue;
            }
            let h = &mut self.look.hlines[i];
            ui.horizontal(|ui| {
                changed |= crate::widgets::checkbox(ui, &mut h.visible, of_study(meta, spec.title)).changed();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    crate::widgets::combo(("hline-style", i))
                        .width(80.0)
                        .selected_text(tr(line_style_name(h.style)))
                        .show_ui(ui, |ui| {
                            for s in [LineStyle::Solid, LineStyle::Dashed, LineStyle::Dotted] {
                                changed |=
                                    crate::widgets::option_value(ui, &mut h.style, s, tr(line_style_name(s))).changed();
                            }
                        });
                    let id = egui::Id::new(("hline-value", i));
                    changed |= crate::widgets::amount(ui, id, &mut h.value, 1.0, -1e15, 1e15, 4, "");
                    changed |= color_button(ui, t, &mut h.color);
                });
            });
        }
        if meta.fills.iter().any(|f| f.editable) {
            section(ui, t, tr("Fills"));
        }
        for (i, spec) in meta.fills.iter().enumerate() {
            if !spec.editable {
                continue;
            }
            let f = &mut self.look.fills[i];
            ui.horizontal(|ui| {
                let mut visible = f.visible(spec.visible_with(&self.inputs));
                if crate::widgets::checkbox(ui, &mut visible, of_study(meta, spec.title)).changed() {
                    f.visible = Some(visible);
                    changed = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // A gradient's colours come from the script each bar.
                    for c in f.colors.iter_mut().rev().filter(|_| spec.gradient.is_none()) {
                        changed |= color_button(ui, t, c);
                    }
                });
            });
        }
        section(ui, t, tr("Outputs"));
        changed |= crate::widgets::checkbox(ui, &mut self.look.labels_on_scale, tr("Labels on price scale")).changed();
        form_row(ui, t, tr("Precision"), |ui| {
            let label = self
                .look
                .precision
                .map(|p| p.to_string())
                .unwrap_or(tr("Default").into());
            crate::widgets::combo("precision")
                .selected_text(label)
                .show_ui(ui, |ui| {
                    changed |=
                        crate::widgets::option_value(ui, &mut self.look.precision, None, tr("Default")).changed();
                    for p in 0..=8u8 {
                        changed |= crate::widgets::option_value(ui, &mut self.look.precision, Some(p), p.to_string())
                            .changed();
                    }
                });
        });
        changed
    }
}

/// A study's inputs as form rows (the Inputs tab; the screener's script
/// settings too). `links`: other plots a source can read. `search`: a
/// symbol input opens the symbol search (its id comes back); else it's a
/// text field. Returns whether anything changed.
pub(crate) fn input_rows(
    ui: &mut Ui,
    t: &Theme,
    meta: &opentern_series::Meta,
    inputs: &mut Inputs,
    links: &[(String, String)],
    search: bool,
    tz: &jiff::tz::TimeZone,
) -> (bool, Option<&'static str>) {
    let mut changed = false;
    let mut pick: Option<&'static str> = None;
    let mut group: Option<&str> = None;
    for spec in &meta.inputs {
        if spec.group != group {
            group = spec.group;
            if let Some(g) = group {
                section(ui, t, of_study(meta, g));
            }
        }
        let mut value = inputs.values.get(spec.id).cloned().unwrap_or(spec.default.clone());
        form_row(ui, t, of_study(meta, spec.title), |ui| match (&spec.kind, &mut value) {
            (InputKind::Int { min, max, step }, Value::Int(v)) => {
                let mut x = *v as f64;
                let id = ui.id().with(("input", spec.id));
                if crate::widgets::number(ui, id, &mut x, *step as f64, *min as f64, *max as f64, 0) {
                    *v = x as i64;
                    changed = true;
                }
            }
            (InputKind::Float { min, max, step } | InputKind::Price { min, max, step }, Value::Float(v)) => {
                let places = crate::widgets::decimals_of(*step)
                    .max(crate::widgets::decimals_of(*v))
                    .max(1);
                let id = ui.id().with(("input", spec.id));
                changed |= crate::widgets::number(ui, id, v, *step, *min, *max, places);
            }
            (InputKind::Bool, Value::Bool(v)) => {
                changed |= crate::widgets::checkbox(ui, v, "").changed();
            }
            (InputKind::Source, Value::Text(v)) => {
                // A linked source shows the indicator and plot it reads.
                let shown = match links.iter().find(|(key, _)| key == v) {
                    Some((_, name)) => name.clone(),
                    None if opentern_series::study::parse_link(v).is_some() => "—".to_string(),
                    None => tr(v).to_string(),
                };
                crate::widgets::combo(spec.id).selected_text(shown).show_ui(ui, |ui| {
                    for s in Source::ALL {
                        changed |= crate::widgets::option_value(ui, v, s.name().to_string(), tr(s.name())).changed();
                    }
                    for (key, name) in links {
                        changed |= crate::widgets::option_value(ui, v, key.clone(), name.as_str()).changed();
                    }
                });
            }
            (
                InputKind::Text
                | InputKind::TextArea
                | InputKind::Timeframe { options: None, .. }
                | InputKind::Session { options: None },
                Value::Text(v),
            ) => {
                changed |= ui.add(crate::widgets::field(v).desired_width(180.0)).changed();
            }
            (InputKind::Time, Value::Text(v)) => {
                let id = ui.id().with(("input", spec.id));
                changed |= super::study_inputs::time_input(ui, t, id, v, tz, tz);
            }
            (InputKind::Symbol, Value::Text(v)) if !search => {
                changed |= ui.add(crate::widgets::field(v).desired_width(180.0)).changed();
            }
            (InputKind::Symbol, Value::Text(v)) => {
                let shown = if v.is_empty() { "—" } else { v.as_str() };
                let r = crate::widgets::button(
                    ui,
                    crate::widgets::Kind::Secondary,
                    true,
                    Some(ph::MAGNIFYING_GLASS),
                    shown,
                );
                if r.clicked() {
                    pick = Some(spec.id);
                }
            }
            (InputKind::Color, Value::Text(v)) => {
                let mut c = crate::scripting::parse_color(v);
                if color_button(ui, t, &mut c) {
                    *v = format!("#{:08X}", c.0);
                    changed = true;
                }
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
                crate::widgets::combo(spec.id)
                    .width(180.0)
                    .selected_text(of_study(meta, v))
                    .show_ui(ui, |ui| {
                        for o in opts.iter() {
                            changed |= crate::widgets::option_value(ui, v, o.to_string(), of_study(meta, o)).changed();
                        }
                    });
            }
            _ => {}
        });
        inputs.set(spec.id, value);
    }
    (changed, pick)
}
