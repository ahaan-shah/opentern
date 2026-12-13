//! Chart settings, with TradingView's tabs (Symbol, Status line, Scales and
//! lines, Canvas) and a Template menu to save, apply and set defaults.
//! Changes preview live; Cancel puts them back.

use super::color::color_button;
use super::study::line_style_name;
use super::{Done, TemplateKind, form_row, frame, section};
use crate::app::App;
use crate::chart::ChartStyle;
use crate::chart::style::{SeriesKind, ThemeColors, rgba};
use crate::i18n::{tr, trf};
use crate::icons::ph;
use crate::motion;
use crate::theme::{self, Theme};
use egui::{Align, Align2, CornerRadius, Layout, Rect, Sense, Ui, pos2, vec2};
use opentern_series::Rgba;
use opentern_series::study::LineStyle;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Symbol,
    Status,
    Scales,
    Canvas,
}

pub struct ChartSettings {
    tab: Tab,
    orig: ChartStyle,
    // Scroll position before the first right-margin preview, for Cancel.
    orig_right: Option<(Option<i64>, f64)>,
    style: ChartStyle,
    /// Apply to every chart in the layout (all workspaces), remembered.
    all: bool,
    /// Extended trading hours (the chart's EXT), and what it was.
    ext: bool,
    orig_ext: bool,
    /// Which way up/down colours went when it opened (a Cancel puts it back).
    orig_red_up: bool,
}

/// Where "Apply to all charts" is remembered.
const ALL_KEY: &str = "chart_settings_all";

impl ChartSettings {
    pub fn new(app: &App) -> ChartSettings {
        ChartSettings {
            tab: Tab::Symbol,
            orig: app.chart.style.clone(),
            orig_right: None,
            style: app.chart.style.clone(),
            all: app.store.value(ALL_KEY).is_some_and(|v| v == "1"),
            ext: app.chart.ext,
            orig_ext: app.chart.ext,
            orig_red_up: app.store.settings().red_up,
        }
    }
    /// Open on the Scales tab (the price scale's menu → Scale settings).
    pub fn scales(app: &App) -> ChartSettings {
        ChartSettings {
            tab: Tab::Scales,
            ..ChartSettings::new(app)
        }
    }

    pub fn cancel(&self, app: &mut App) {
        // Up/down colours are the app's, not this chart's: Cancel puts them
        // back too, before the look they belong to comes back.
        if app.store.settings().red_up != self.orig_red_up {
            let mut settings = app.store.settings().clone();
            settings.red_up = self.orig_red_up;
            let _ = app.store.set_settings(settings);
        }
        app.set_chart_style(self.orig.clone());
        app.set_ext(self.orig_ext);
        if let Some((time, offset)) = self.orig_right {
            app.chart.view.right = match (time, app.chart.tf.millis()) {
                (Some(t), Some(step)) => crate::multi::index_at(&app.chart.bars, step, t),
                _ => app.chart.last_index() + offset,
            };
        }
    }

    /// EXT to this chart, or to all of them with "Apply to all charts".
    fn apply_ext(&self, app: &mut App) {
        if self.all {
            app.ext_everywhere(self.ext);
        } else {
            app.set_ext(self.ext);
        }
    }

    /// The "Apply to all charts" switch, beside the Template button.
    fn all_toggle(&mut self, ui: &mut Ui, app: &mut App) {
        ui.add_space(8.0);
        let r = crate::widgets::checkbox(ui, &mut self.all, tr("Apply to all charts"))
            .on_hover_text(tr("Every chart in this layout, in all its workspaces"));
        if r.changed() {
            let _ = app.store.set_value(ALL_KEY, if self.all { "1" } else { "0" });
        }
    }

    /// The Template button and its menu (save, defaults, saved ones).
    /// Returns true when it changed the style.
    fn template_menu(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) -> bool {
        let mut changed = false;
        let resp = crate::widgets::button(
            ui,
            crate::widgets::Kind::Secondary,
            true,
            None,
            &trf!("Template  {}", ph::CARET_DOWN),
        );
        app.still_open(ui, &resp, "chart-template");
        egui::Popup::menu(&resp).show(|ui| {
            use crate::widgets as w;
            ui.set_width(250.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            if w::menu_item(ui, t, Some(ph::FLOPPY_DISK), tr("Save as"), "", false).clicked() {
                app.set_chart_style(self.style.clone());
                app.modal = Some(super::Modal::SaveTemplate {
                    kind: TemplateKind::Chart,
                    name: String::new(),
                    keep_text: false,
                });
                ui.close();
            }
            if w::menu_item(
                ui,
                t,
                Some(ph::ARROW_COUNTER_CLOCKWISE),
                tr("Apply defaults"),
                "",
                false,
            )
            .clicked()
            {
                self.style = ChartStyle::default();
                self.style.follow_theme(t);
                changed = true;
                ui.close();
            }
            let templates = app.store.templates("chart").to_vec();
            if !templates.is_empty() {
                w::menu_rule(ui, t);
            }
            // Like the indicator templates: the whole row applies it, the
            // star (filled for the default) sits where an icon would, and
            // the bin shows on hover at the end.
            for tpl in templates {
                let resp = w::menu_item_trailing(ui, t, Some(" "), &tpl.name, "", false, 28.0);
                let star_r = Rect::from_center_size(resp.rect.left_center() + vec2(18.0, 0.0), vec2(24.0, 24.0));
                let star = ui.interact(star_r, resp.id.with("star"), Sense::click());
                let c = if tpl.is_default {
                    t.warn
                } else {
                    motion::lerp_color(t.text3, t.text, motion::hover(&star))
                };
                if tpl.is_default {
                    w::filled_star(ui.painter(), star_r.center(), 6.5, c);
                } else {
                    ui.painter().text(
                        star_r.center(),
                        Align2::CENTER_CENTER,
                        ph::STAR,
                        theme::regular(14.0),
                        c,
                    );
                }
                let bin = Rect::from_center_size(resp.rect.right_center() - vec2(16.0, 0.0), vec2(24.0, 24.0));
                let b = ui.interact(bin, resp.id.with("del"), Sense::click());
                let near = motion::hover_if(&resp, resp.hovered() || b.hovered() || star.hovered());
                if near > 0.0 {
                    ui.painter().text(
                        bin.center(),
                        Align2::CENTER_CENTER,
                        ph::TRASH,
                        theme::regular(14.0),
                        motion::with_alpha(motion::lerp_color(t.text3, t.neg, motion::hover(&b)), near),
                    );
                }
                let tip = if tpl.is_default {
                    tr("Stop using as default")
                } else {
                    tr("Use for new charts")
                };
                if star.on_hover_text(tip).clicked() {
                    app.set_default_template(TemplateKind::Chart, (!tpl.is_default).then_some(tpl.name.as_str()));
                } else if b.on_hover_text(tr("Delete")).clicked() {
                    app.delete_template(TemplateKind::Chart, &tpl.name);
                } else if resp.clicked()
                    && let Ok(mut s) = serde_json::from_str::<ChartStyle>(&tpl.json)
                {
                    s.follow_theme(t);
                    self.style = s;
                    changed = true;
                    ui.close();
                }
            }
        });
        changed
    }

    /// The Settings page's version: tabs as a segmented control, changes
    /// applied as they're made.
    pub fn page(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) {
        if app.chart.style != self.style && !ui.ctx().egui_is_using_pointer() {
            // Changed elsewhere (a template, the right-click menu): follow it.
            self.style = app.chart.style.clone();
        }
        // EXT changed by its button below the chart: follow it.
        self.ext = app.chart.ext;
        // Short names when the page is narrow, so all four fit.
        let narrow = ui.available_width() < 560.0;
        crate::widgets::segmented(
            ui,
            t,
            &mut self.tab,
            &[
                (Tab::Symbol, tr("Symbol")),
                (Tab::Status, if narrow { tr("Status") } else { tr("Status line") }),
                (Tab::Scales, if narrow { tr("Scales") } else { tr("Scales and lines") }),
                (Tab::Canvas, tr("Canvas")),
            ],
        );
        ui.add_space(10.0);
        let exchange = app.chart.sym_tz.clone();
        let mut changed = match self.tab {
            Tab::Symbol => symbol_tab(ui, t, &mut self.style, &exchange, Some(app)),
            Tab::Status => status_tab(ui, &mut self.style),
            Tab::Scales => scales_tab(ui, t, &mut self.style),
            Tab::Canvas => canvas_tab(
                ui,
                t,
                &mut self.style,
                app.chart.view.max_right_margin(app.plot_width()),
            ),
        };
        if self.tab == Tab::Symbol && session_rows(ui, t, &mut self.ext) {
            self.apply_ext(app);
        }
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if self.template_menu(ui, app, t) {
                changed = true;
            }
            self.all_toggle(ui, app);
        });
        if changed {
            if self.all {
                app.style_everywhere(&self.style);
            } else {
                app.set_chart_style(self.style.clone());
            }
            // What's set here is also the look new workspaces start with.
            if let Ok(json) = serde_json::to_string(&self.style) {
                app.set_new_chart_look(Some(&json));
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) -> Done {
        let mut done = Done::Keep;
        let mut changed = false;
        let exchange = app.chart.sym_tz.clone();
        let closed = frame(ui, t, tr("Chart settings"), 640.0, |ui| {
            let height = 440.0;
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(vec2(160.0, height), Layout::top_down(Align::Min), |ui| {
                    ui.set_min_size(vec2(160.0, height));
                    for (tab, icon, label) in [
                        (Tab::Symbol, ph::CHART_BAR, tr("Symbol")),
                        (Tab::Status, ph::LIST_DASHES, tr("Status line")),
                        (Tab::Scales, ph::RULER, tr("Scales and lines")),
                        (Tab::Canvas, ph::PAINT_BRUSH, tr("Canvas")),
                    ] {
                        let on = self.tab == tab;
                        let (rect, resp) = ui.allocate_exact_size(vec2(160.0, 32.0), Sense::click());
                        let hov = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::MICRO);
                        let bg = if on {
                            t.accent_soft()
                        } else {
                            motion::with_alpha(t.hover_wash(), hov)
                        };
                        ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
                        ui.painter().text(
                            pos2(rect.left() + 10.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            format!("{icon}  {label}"),
                            theme::medium(13.0),
                            if on { t.accent } else { t.text },
                        );
                        if resp.clicked() {
                            self.tab = tab;
                        }
                    }
                });
                // A painted divider: `ui.separator()` in a row takes all
                // the height it's offered, which in a modal is unbounded.
                let (line, _) = ui.allocate_exact_size(vec2(17.0, height), Sense::hover());
                ui.painter()
                    .vline(line.center().x, line.y_range(), egui::Stroke::new(1.0, t.border));
                let w = ui.available_width();
                ui.allocate_ui_with_layout(vec2(w, height), Layout::top_down(Align::Min), |ui| {
                    egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                        ui.set_width(w - 12.0);
                        changed = match self.tab {
                            Tab::Symbol => symbol_tab(ui, t, &mut self.style, &exchange, Some(app)),
                            Tab::Status => status_tab(ui, &mut self.style),
                            Tab::Scales => scales_tab(ui, t, &mut self.style),
                            Tab::Canvas => canvas_tab(
                                ui,
                                t,
                                &mut self.style,
                                app.chart.view.max_right_margin(app.plot_width()),
                            ),
                        };
                        // This chart follows at once; all of them on Ok.
                        if self.tab == Tab::Symbol && session_rows(ui, t, &mut self.ext) {
                            app.set_ext(self.ext);
                        }
                    });
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                if self.template_menu(ui, app, t) {
                    changed = true;
                }
                self.all_toggle(ui, app);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if crate::widgets::primary(ui, tr("Ok")).clicked() {
                        if self.all {
                            app.style_everywhere(&self.style);
                            if self.ext != self.orig_ext {
                                app.ext_everywhere(self.ext);
                            }
                        } else {
                            app.set_chart_style(self.style.clone());
                        }
                        done = Done::Close;
                    }
                    if crate::widgets::secondary(ui, tr("Cancel")).clicked() {
                        self.cancel(app);
                        done = Done::Close;
                    }
                });
            });
        });
        if changed && matches!(done, Done::Keep) && !closed {
            if self.style.right_margin != app.chart.style.right_margin && self.orig_right.is_none() {
                self.orig_right = app
                    .chart
                    .saved_view()
                    .map(|view| (view.right_time, app.chart.view.right - app.chart.last_index()));
            }
            app.set_chart_style(self.style.clone());
        }
        if closed {
            self.cancel(app);
            done = Done::Close;
        }
        done
    }
}

/// A colour that follows the theme until set; shows the theme colour.
fn theme_color(ui: &mut Ui, t: &Theme, c: &mut Option<Rgba>, fallback: egui::Color32) -> bool {
    let mut v = c.unwrap_or(rgba(fallback));
    let mut changed = color_button(ui, t, &mut v);
    if changed {
        *c = Some(v);
    }
    if c.is_some()
        && crate::widgets::text_link(ui, t, tr("Theme"))
            .on_hover_text(tr("Follow the app theme"))
            .clicked()
    {
        *c = None;
        changed = true;
    }
    changed
}

/// Up/down colours: the two ways round, side by
/// side, under "Color bars based on previous close". Picking one rewrites
/// the bars' pairs on the spot — bodies, borders, wicks, the baseline — so
/// the colour buttons below and the chart switch with it. The pairs are
/// swapped as they are, so colours already chosen keep their turn.
fn direction_settings(ui: &mut Ui, t: &Theme, s: &mut ChartStyle, app: &mut App) -> bool {
    let was = app.store.settings().red_up;
    let mut red_up = was;
    section(ui, t, tr("Up/down colours"));
    ui.horizontal(|ui| {
        let swatches = ui.available_width() >= 380.0;
        for (value, label) in [(false, tr("Green up, red down")), (true, tr("Red up, green down"))] {
            let (up, down) = if value { (t.neg, t.pos) } else { (t.pos, t.neg) };
            crate::widgets::radio(ui, &mut red_up, value, label);
            if swatches {
                ui.add_space(4.0);
                // Left one rising, right one falling, in that choice's colours.
                let (r, swatch) = ui.allocate_exact_size(vec2(26.0, 24.0), Sense::click());
                if swatch.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    red_up = value;
                }
                let p = ui.painter();
                mini_candle(p, pos2(r.left() + 7.0, r.center().y), true, up);
                mini_candle(p, pos2(r.left() + 18.0, r.center().y), false, down);
            }
            ui.add_space(14.0);
        }
    });
    if red_up != was {
        let mut settings = app.store.settings().clone();
        settings.red_up = red_up;
        if let Err(e) = app.store.set_settings(settings) {
            crate::diag::crumb(format!("couldn't save up/down colours: {e}"));
        }
    }
    // The bars take that way's colours outright: red up means the rising pair
    // is red, whether the pairs before were hand-chosen or a chart was left
    // the other way round.
    let now = app.t();
    let want = ThemeColors::of(&now);
    let have = (
        s.up_body,
        s.down_body,
        s.up_border,
        s.down_border,
        s.up_wick,
        s.down_wick,
    );
    let target = (
        want.up_body,
        want.down_body,
        want.up_border,
        want.down_border,
        want.up_wick,
        want.down_wick,
    );
    if have == target {
        return red_up != was;
    }
    (s.up_body, s.down_body) = (want.up_body, want.down_body);
    (s.up_border, s.down_border) = (want.up_border, want.down_border);
    (s.up_wick, s.down_wick) = (want.up_wick, want.down_wick);
    (s.baseline_up, s.baseline_down) = (want.baseline_up, want.baseline_down);
    // This look is the chart's own now: no set kept for another theme may
    // put a different pair back the next time the theme changes.
    let look = now.look();
    s.by_theme.clear();
    s.colors_theme = Some(look.clone());
    s.by_theme.insert(look, s.colors());
    true
}

/// A small candle centred on `c`: its body high for a rising one, low for
/// a falling one, so a pair reads as up then down.
fn mini_candle(p: &egui::Painter, c: egui::Pos2, rising: bool, color: egui::Color32) {
    let x = c.x.round() + 0.5;
    let (top, bottom) = if rising {
        (c.y - 5.0, c.y + 2.0)
    } else {
        (c.y - 2.0, c.y + 5.0)
    };
    p.line_segment(
        [pos2(x, top - 3.0), pos2(x, bottom + 3.0)],
        egui::Stroke::new(1.0, color),
    );
    p.rect_filled(
        Rect::from_min_max(pos2(x - 3.5, top), pos2(x + 3.5, bottom)),
        1.0,
        color,
    );
}

fn up_down(ui: &mut Ui, t: &Theme, label: &str, up: &mut Rgba, down: &mut Rgba, show: Option<&mut bool>) -> bool {
    let mut changed = false;
    form_row(ui, t, label, |ui| {
        if let Some(s) = show {
            changed |= crate::widgets::checkbox(ui, s, "").changed();
        }
        changed |= color_button(ui, t, up);
        changed |= color_button(ui, t, down);
    });
    changed
}

/// The trading session: regular hours, or with pre-market and after hours
/// (US stocks and funds, intraday; the EXT button below the chart).
fn session_rows(ui: &mut Ui, t: &Theme, ext: &mut bool) -> bool {
    ui.add_space(10.0);
    section(ui, t, tr("Session"));
    let mut changed = false;
    form_row(ui, t, tr("Extended trading hours"), |ui| {
        changed = crate::widgets::checkbox(ui, ext, "")
            .on_hover_text(tr("Pre-market and after hours for US stocks, on intraday charts"))
            .changed();
    });
    changed
}

fn symbol_tab(
    ui: &mut Ui,
    t: &Theme,
    s: &mut ChartStyle,
    exchange: &jiff::tz::TimeZone,
    app: Option<&mut App>,
) -> bool {
    let mut changed = false;
    section(ui, t, tr("Chart type"));
    form_row(ui, t, tr("Type"), |ui| {
        crate::widgets::combo("series-kind")
            .width(160.0)
            .selected_text(tr(s.kind.name()))
            .show_ui(ui, |ui| {
                for k in SeriesKind::ALL {
                    changed |= crate::widgets::option_value(ui, &mut s.kind, k, tr(k.name())).changed();
                }
            });
    });
    match s.kind {
        SeriesKind::Baseline => {
            form_row(ui, t, tr("Colours"), |ui| {
                changed |= color_button(ui, t, &mut s.baseline_up);
                changed |= color_button(ui, t, &mut s.baseline_down);
            });
            form_row(ui, t, tr("Base level"), |ui| {
                let mut level = s.baseline_level as i32;
                if crate::widgets::slider(ui, t, &mut level, 0..=100, "%").changed() {
                    s.baseline_level = level as _;
                    changed = true;
                }
            });
        }
        SeriesKind::HighLow => {
            form_row(ui, t, tr("Bars"), |ui| {
                changed |= color_button(ui, t, &mut s.line_color);
            });
        }
        SeriesKind::Line | SeriesKind::LineMarkers | SeriesKind::StepLine | SeriesKind::Area => {
            form_row(ui, t, tr("Line"), |ui| {
                changed |= color_button(ui, t, &mut s.line_color);
                crate::widgets::combo("line-width")
                    .width(60.0)
                    .selected_text(trf!("{}px", s.line_width))
                    .show_ui(ui, |ui| {
                        for w in 1..=4u8 {
                            changed |= crate::widgets::option_value(ui, &mut s.line_width, w, trf!("{w}px")).changed();
                        }
                    });
            });
            if s.kind == SeriesKind::Area {
                form_row(ui, t, tr("Fill"), |ui| {
                    changed |= color_button(ui, t, &mut s.area_top);
                    changed |= color_button(ui, t, &mut s.area_bottom);
                });
            }
        }
        _ => {
            changed |=
                crate::widgets::checkbox(ui, &mut s.color_on_prev_close, tr("Color bars based on previous close"))
                    .changed();
            if let Some(app) = app {
                changed |= direction_settings(ui, t, s, app);
            }
            changed |= up_down(
                ui,
                t,
                tr("Body"),
                &mut s.up_body,
                &mut s.down_body,
                Some(&mut s.show_body),
            );
            changed |= up_down(
                ui,
                t,
                tr("Borders"),
                &mut s.up_border,
                &mut s.down_border,
                Some(&mut s.show_borders),
            );
            changed |= up_down(
                ui,
                t,
                tr("Wick"),
                &mut s.up_wick,
                &mut s.down_wick,
                Some(&mut s.show_wick),
            );
        }
    }
    if matches!(s.kind, SeriesKind::Renko | SeriesKind::Kagi | SeriesKind::PointFigure) {
        section(
            ui,
            t,
            if s.kind == SeriesKind::Kagi {
                tr("Reversal amount")
            } else {
                tr("Box size")
            },
        );
        form_row(ui, t, tr("Method"), |ui| {
            let mut atr = s.box_size.is_none();
            crate::widgets::combo("box-method")
                .selected_text(if atr { tr("ATR") } else { tr("Traditional") })
                .show_ui(ui, |ui| {
                    changed |= crate::widgets::option_value(ui, &mut atr, true, tr("ATR")).changed();
                    changed |= crate::widgets::option_value(ui, &mut atr, false, tr("Traditional")).changed();
                });
            if atr && s.box_size.is_some() {
                s.box_size = None;
            } else if !atr && s.box_size.is_none() {
                s.box_size = Some(1.0);
            }
        });
        match s.box_size.as_mut() {
            None => form_row(ui, t, tr("ATR length"), |ui| {
                changed |= ui.add(egui::DragValue::new(&mut s.atr_length).range(1..=500)).changed();
            }),
            Some(v) => form_row(ui, t, tr("Size"), |ui| {
                changed |= ui
                    .add(egui::DragValue::new(v).range(1e-8..=1e9).speed(0.1).max_decimals(8))
                    .changed();
            }),
        }
        if s.kind == SeriesKind::PointFigure {
            form_row(ui, t, tr("Reversal"), |ui| {
                changed |= ui
                    .add(egui::DragValue::new(&mut s.pnf_reversal).range(1..=20))
                    .changed();
            });
        }
    }
    if s.kind == SeriesKind::LineBreak {
        section(ui, t, tr("Line break"));
        form_row(ui, t, tr("Number of lines"), |ui| {
            changed |= ui.add(egui::DragValue::new(&mut s.line_break).range(1..=10)).changed();
        });
    }
    section(ui, t, tr("Data modification"));
    form_row(ui, t, tr("Precision"), |ui| {
        let label = s.precision.map(|p| p.to_string()).unwrap_or(tr("Default").into());
        crate::widgets::combo("chart-precision")
            .selected_text(label)
            .show_ui(ui, |ui| {
                changed |= crate::widgets::option_value(ui, &mut s.precision, None, tr("Default")).changed();
                for p in 0..=8u8 {
                    changed |= crate::widgets::option_value(ui, &mut s.precision, Some(p), p.to_string()).changed();
                }
            });
    });
    form_row(ui, t, tr("Timezone"), |ui| {
        let resp = crate::widgets::button(
            ui,
            crate::widgets::Kind::Secondary,
            true,
            None,
            &format!("{}  {}", crate::timezones::choice_name(&s.timezone), ph::CARET_DOWN),
        );
        egui::Popup::menu(&resp)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(250.0);
                changed |= crate::timezones::picker(ui, t, egui::Id::new("chart-tz-search"), &mut s.timezone, exchange);
            });
    });
    changed
}

fn status_tab(ui: &mut Ui, s: &mut ChartStyle) -> bool {
    let mut changed = false;
    for (v, label) in [
        (&mut s.show_title, tr("Title")),
        (&mut s.show_ohlc, tr("Open, high, low and close values")),
        (&mut s.show_bar_change, tr("Bar change values")),
        (&mut s.show_volume, tr("Volume")),
        (&mut s.show_study_titles, tr("Indicator titles")),
        (&mut s.show_study_inputs, tr("Indicator inputs")),
        (&mut s.show_study_values, tr("Indicator values")),
    ] {
        changed |= crate::widgets::checkbox(ui, v, label).changed();
    }
    changed
}

fn scales_tab(ui: &mut Ui, t: &Theme, s: &mut ChartStyle) -> bool {
    let mut changed = false;
    section(ui, t, tr("Price scale"));
    for (v, label) in [
        (&mut s.price_only, tr("Scale price chart only")),
        (&mut s.last_price_label, tr("Symbol last price label")),
        (&mut s.last_price_line, tr("Symbol last price line")),
        (&mut s.countdown, tr("Countdown to bar close")),
        (&mut s.ext_price_label, tr("Pre/post market price label")),
        (&mut s.ext_price_line, tr("Pre/post market price line")),
        (&mut s.study_labels, tr("Indicator value labels")),
        (&mut s.alert_tags, tr("Alerts on the price scale")),
        (&mut s.alert_lines, tr("Alert lines")),
    ] {
        changed |= crate::widgets::checkbox(ui, v, label).changed();
    }
    section(ui, t, tr("Text"));
    form_row(ui, t, tr("Scales text"), |ui| {
        changed |= theme_color(ui, t, &mut s.scale_text, t.text2);
        crate::widgets::combo("scale-font")
            .width(60.0)
            .selected_text(s.scale_font.to_string())
            .show_ui(ui, |ui| {
                for f in [10u8, 11, 12, 13, 14, 16] {
                    changed |= crate::widgets::option_value(ui, &mut s.scale_font, f, f.to_string()).changed();
                }
            });
    });
    changed
}

fn canvas_tab(ui: &mut Ui, t: &Theme, s: &mut ChartStyle, max_right: u32) -> bool {
    let mut changed = false;
    let pal = s.palette(t);
    section(ui, t, tr("Chart basic styles"));
    form_row(ui, t, tr("Background"), |ui| {
        changed |= crate::widgets::segmented(ui, t, &mut s.gradient, &[(false, tr("Solid")), (true, tr("Gradient"))]);
        ui.add_space(6.0);
        changed |= theme_color(ui, t, &mut s.background, pal.bg);
        if s.gradient {
            ui.label(egui::RichText::new(crate::icons::ph::ARROW_RIGHT).color(t.text3));
            let bottom = crate::chart::style::default_bottom(t);
            changed |= theme_color(ui, t, &mut s.background2, pal.bg2.unwrap_or(bottom));
        }
    });
    form_row(ui, t, tr("Vert grid lines"), |ui| {
        changed |= crate::widgets::checkbox(ui, &mut s.show_grid_vert, "").changed();
        changed |= theme_color(ui, t, &mut s.grid_vert, pal.grid_v);
    });
    form_row(ui, t, tr("Horz grid lines"), |ui| {
        changed |= crate::widgets::checkbox(ui, &mut s.show_grid_horz, "").changed();
        changed |= theme_color(ui, t, &mut s.grid_horz, pal.grid_h);
    });
    form_row(ui, t, tr("Crosshair"), |ui| {
        changed |= theme_color(ui, t, &mut s.crosshair, pal.crosshair);
        crate::widgets::combo("crosshair-style")
            .width(80.0)
            .selected_text(tr(line_style_name(s.crosshair_style)))
            .show_ui(ui, |ui| {
                for st in [LineStyle::Solid, LineStyle::Dashed, LineStyle::Dotted] {
                    changed |=
                        crate::widgets::option_value(ui, &mut s.crosshair_style, st, tr(line_style_name(st))).changed();
                }
            });
    });
    changed |= crate::widgets::checkbox(ui, &mut s.watermark, tr("Symbol watermark")).changed();
    section(ui, t, tr("Margins"));
    for (id, label, margin, max, unit) in [
        ("margin-top", tr("Top"), &mut s.top_margin, 25, "%"),
        ("margin-bottom", tr("Bottom"), &mut s.bottom_margin, 25, "%"),
        ("margin-right", tr("Right"), &mut s.right_margin, max_right, tr("bars")),
    ] {
        form_row(ui, t, label, |ui| {
            let mut value = f64::from(*margin);
            if crate::widgets::number(ui, ui.make_persistent_id(id), &mut value, 1.0, 0.0, f64::from(max), 0) {
                *margin = value as u32;
                changed = true;
            }
            ui.label(egui::RichText::new(unit).font(theme::regular(13.0)).color(t.text3));
        });
    }
    changed
}

#[cfg(test)]
mod tests {
    use crate::chart::ChartStyle;
    use crate::chart::style::SeriesKind;
    use crate::drive::Driver;
    use crate::i18n::{tr, trf};
    use crate::icons::ph;
    use egui::{Event, Key, Modifiers, pos2, vec2};

    /// Finds a settings row by its text, scrolling if need be, and clicks it.
    fn pick_option(d: &mut Driver, label: &str) {
        let mut found = None;
        for _ in 0..40 {
            found = d
                .labelled_rects()
                .into_iter()
                .find(|(text, r, clip)| text == label && clip.contains_rect(*r));
            if found.is_some() {
                break;
            }
            d.scroll(pos2(600.0, 450.0), -15.0);
        }
        let (_, r, _) = found.unwrap_or_else(|| panic!("no {label}"));
        d.click(r.center());
        d.frame(vec![]);
    }

    /// A chart coloured by hand: the switch writes that way's colours outright,
    /// so red up can never leave green bodies behind.
    #[test]
    fn the_direction_switch_writes_that_ways_colours() {
        let mut d = Driver::new("updown-custom");
        d.screen = vec2(1000.0, 640.0);
        for _ in 0..20 {
            d.frame(vec![]);
        }
        let hex = opentern_series::Rgba::hex;
        let custom = [
            hex(0xFFD700),
            hex(0x2962FF),
            hex(0x00E5FF),
            hex(0xFF00FF),
            hex(0xFFFFFF),
            hex(0x111111),
        ];
        {
            let s = &mut d.app.chart.style;
            s.up_body = custom[0];
            s.down_body = custom[1];
            s.up_border = custom[2];
            s.down_border = custom[3];
            s.up_wick = custom[4];
            s.down_wick = custom[5];
        }
        d.app.open_settings(crate::settings::Cat::Chart);
        pick_option(&mut d, "Red up, green down");
        let t = d.app.t();
        let (up, down) = (crate::chart::style::rgba(t.neg), crate::chart::style::rgba(t.pos));
        let style = |d: &Driver| {
            let s = &d.app.chart.style;
            [
                s.up_body,
                s.down_body,
                s.up_border,
                s.down_border,
                s.up_wick,
                s.down_wick,
            ]
        };
        assert_eq!(
            style(&d),
            [up, down, up, down, up, down],
            "rising bars red, falling green, borders and wicks with them"
        );
        // And the chart keeps them once it's drawn again.
        d.app.settings = None;
        for _ in 0..5 {
            d.frame(vec![]);
        }
        assert_eq!(style(&d), [up, down, up, down, up, down]);
    }

    /// A chart left the other way round (red up chosen, green bars — what an
    /// older build could leave behind): one click puts the bars right, even
    /// on the choice that already shows as picked.
    #[test]
    fn a_chart_left_the_other_way_round_is_put_right_by_a_click() {
        let mut d = Driver::new("updown-stale");
        d.screen = vec2(1000.0, 640.0);
        for _ in 0..20 {
            d.frame(vec![]);
        }
        let hex = opentern_series::Rgba::hex;
        {
            let mut settings = d.app.store.settings().clone();
            settings.red_up = true;
            d.app.store.set_settings(settings).unwrap();
            let s = &mut d.app.chart.style;
            s.up_body = hex(0x089981);
            s.down_body = hex(0xF23645);
            s.up_border = s.up_body;
            s.down_border = s.down_body;
            s.up_wick = s.up_body;
            s.down_wick = s.down_body;
        }
        d.app.open_settings(crate::settings::Cat::Chart);
        pick_option(&mut d, "Red up, green down");
        let t = d.app.t();
        let (up, down) = (crate::chart::style::rgba(t.neg), crate::chart::style::rgba(t.pos));
        let style = |d: &Driver| {
            let s = &d.app.chart.style;
            (s.up_body, s.down_body)
        };
        assert_eq!(style(&d), (up, down));
        d.app.settings = None;
        for _ in 0..5 {
            d.frame(vec![]);
        }
        assert_eq!(style(&d), (up, down));
    }

    /// Up/down colours in Chart settings' Symbol tab, right under "Color
    /// bars based on previous close": picking red up switches this chart's
    /// bodies, borders and wicks at once, and Cancel puts both back.
    #[test]
    fn up_down_colours_sit_under_the_previous_close_row() {
        let mut d = Driver::new("chart-settings-updown");
        d.screen = vec2(1000.0, 640.0);
        for _ in 0..20 {
            d.frame(vec![]);
        }
        let bodies = |d: &Driver| {
            let s = &d.app.chart.style;
            [
                s.up_body,
                s.down_body,
                s.up_border,
                s.down_border,
                s.up_wick,
                s.down_wick,
            ]
        };
        let green = bodies(&d);
        d.app.modal = Some(super::super::Modal::ChartSettings(super::ChartSettings::new(&d.app)));
        d.frame(vec![]);
        let labels = d.labelled_rects();
        let row = |name| {
            labels
                .iter()
                .find(|(text, r, clip)| text == name && clip.contains_rect(*r))
                .map(|(_, r, _)| *r)
                .unwrap_or_else(|| panic!("missing {name}"))
        };
        let previous = row("Color bars based on previous close");
        let direction = row("Up/down colours");
        let body = row("Body");
        assert!(previous.bottom() <= direction.top() && direction.bottom() <= body.top());

        let red = row("Red up, green down");
        d.click(red.center());
        d.frame(vec![]);
        assert!(d.app.store.settings().red_up);
        assert_eq!(
            bodies(&d),
            [green[1], green[0], green[3], green[2], green[5], green[4]],
            "the dialog's own swatches switch"
        );
        // Cancel puts the chart and the app's colours back.
        d.key(Key::Escape, Modifiers::NONE);
        d.frame(vec![]);
        assert!(d.app.modal.is_none());
        assert!(!d.app.store.settings().red_up);
        d.frame(vec![]);
        assert_eq!(bodies(&d), green);
    }

    #[test]
    fn canvas_margins_preview_cancel_and_reopen() {
        let mut d = Driver::new("canvas-margins");
        d.screen = vec2(1000.0, 640.0);
        d.frame(vec![]);
        let edit = |d: &mut Driver, label, value: &str| {
            let row = d.text_rect(tr(label)).unwrap().left_center();
            d.click(row + vec2(195.0, 0.0));
            d.key(Key::A, Modifiers::COMMAND);
            d.frame(vec![Event::Text(value.into())]);
        };
        let open = |d: &mut Driver| {
            let mut settings = super::ChartSettings::new(&d.app);
            settings.tab = super::Tab::Canvas;
            d.app.modal = Some(super::super::Modal::ChartSettings(settings));
            d.frame(vec![]);
            d.frame(vec![]);
            assert!(d.text_rect(tr("Margins")).is_some());
        };
        let original = d.app.chart.last_index() - 20.0;
        d.app.chart.view.right = original;
        open(&mut d);
        edit(&mut d, "Right", "0");
        assert_eq!(d.app.chart.style.right_margin, 0);
        assert_eq!(d.app.chart.view.right, d.app.chart.last_index() + 0.5);
        d.key(Key::Escape, Modifiers::NONE);
        assert_eq!(d.app.chart.style.right_margin, 10);
        assert_eq!(d.app.chart.view.right, original);

        d.app.set_theme(&d.ctx, "Tern Light");
        open(&mut d);
        edit(&mut d, "Top", "27");
        edit(&mut d, "Bottom", "3");
        edit(&mut d, "Right", "12");
        let ok = d.text_rect(tr("Ok")).unwrap().center();
        d.click(ok);
        d.app.save_layout_now();

        let reopened = Driver::open(d.dir.clone());
        let chart = &reopened.app.chart;
        assert_eq!((chart.style.top_margin, chart.style.bottom_margin), (25, 3));
        assert_eq!(chart.style.right_margin, 12);
        assert_eq!(chart.view.right, chart.last_index() + 12.5);
    }

    /// A saved chart template applies from anywhere on its row, not just
    /// its name; the star makes it the default, the bin deletes it.
    #[test]
    fn chart_template_rows_click_anywhere() {
        let mut d = Driver::new("chart-templates");
        let wide = ChartStyle {
            kind: SeriesKind::ALL
                .into_iter()
                .find(|k| *k != d.app.chart.style.kind)
                .unwrap(),
            ..ChartStyle::default()
        };
        let kind = wide.kind;
        d.app
            .store
            .save_template("chart", "Wide", &serde_json::to_string(&wide).unwrap())
            .unwrap();
        d.app.modal = Some(super::super::Modal::ChartSettings(super::ChartSettings::new(&d.app)));
        d.frame(vec![]);
        let open = |d: &mut Driver| {
            let at = d
                .text_rect(&trf!("Template  {}", ph::CARET_DOWN))
                .expect("Template button")
                .center();
            d.click(at);
            d.text_rect("Wide").expect("the saved template")
        };
        // The star, left of the name.
        let name = open(&mut d);
        d.click(name.left_center() - vec2(18.0, 0.0));
        assert!(d.app.store.templates("chart")[0].is_default);
        assert_ne!(d.app.chart.style.kind, kind, "the star doesn't apply it");
        // Blank space at the row's middle applies it.
        let name = d.text_rect("Wide").unwrap_or_else(|| open(&mut d));
        d.click(name.right_center() + vec2(80.0, 0.0));
        assert_eq!(d.app.chart.style.kind, kind);
        // The bin at the row's end.
        let name = open(&mut d);
        let bin = name.left_center() + vec2(-36.0 + 250.0 - 16.0, 0.0);
        d.move_to(bin);
        d.click(bin);
        assert!(d.app.store.templates("chart").is_empty());
    }
}
