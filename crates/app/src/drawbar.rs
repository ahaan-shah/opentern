//! The floating toolbar over the chart for the selected drawing: colours,
//! width, line style, text, lock, default style and delete. It looks like
//! the favourite drawings toolbar (`favbar.rs`) and keeps out of its way.

use crate::app::App;
use crate::chart::draw::{
    Along, Coord, DrawStyle, Drawing, FIB_LEVELS, FibLevel, Fork, Side, TextAt, Tool, Visibility,
};
use crate::chart::groups::Order;
use crate::dialogs::color::{color_button, color_button_tip};
use crate::dialogs::{Modal, TemplateKind};
use crate::i18n::{tr, trc, trf};
use crate::icons::ph;
use crate::theme;
use crate::tip::Tip;
use crate::widgets as w;
use egui::{CornerRadius, Margin, Pos2, Rect, Stroke, pos2, vec2};
use opentern_core::Timeframe;
use opentern_series::Rgba;
use opentern_series::study::LineStyle;

impl App {
    pub(crate) fn drawing_bar(&mut self, ctx: &egui::Context) {
        // With nothing selected the bar isn't drawn, so its panels can't
        // close themselves: forget them here, or selecting the same drawing
        // again would bring its panel back open.
        let Some(id) = self.chart_ui.draw.selected else {
            close_panels(ctx);
            return;
        };
        let Some(d) = self.chart.drawings.iter().find(|d| d.id == id).cloned() else {
            self.chart_ui.draw.select(None);
            close_panels(ctx);
            return;
        };
        // Off on this interval: let go of it, unless it was just turned off
        // in its Visibility panel (open on this interval; it may come back on).
        let vis_for = ctx.data(|m| m.get_temp::<u64>(egui::Id::new("drawing-visibility-open")));
        let vis_on = ctx.data(|m| m.get_temp::<Timeframe>(egui::Id::new(VIS_TF)));
        if !d.shows_on(self.chart.tf) && (vis_for != Some(id) || vis_on != Some(self.chart.tf)) {
            self.chart_ui.draw.select(None);
            close_panels(ctx);
            return;
        }
        if !self.charts_on_screen(ctx) {
            return;
        }
        if !self.chart_ui.draw.also.is_empty() {
            self.several_bar(ctx);
            return;
        }
        let t = self.t();
        let anchor = self.drawing_bar_anchor(ctx);
        let mut edit = d.clone();
        let mut delete = false;
        let mut save_default = false;
        // The levels panel (Fibs, time zones, pitchforks), open for this
        // drawing only. A panel, not a popup: egui keeps one popup open,
        // and each level's colour is one.
        let fib = d.tool.has_levels();
        // A position's sizing panel takes the same place (one or the other).
        let position = matches!(d.tool, Tool::LongPosition | Tool::ShortPosition);
        let levels_key = egui::Id::new("fib-levels-open");
        let mut levels_open = (fib || position) && ctx.data(|m| m.get_temp::<u64>(levels_key)) == Some(id);
        let mut levels_x = anchor.x;
        // The Text panel (lines and boxes), the same way.
        let text_key = egui::Id::new("drawing-text-open");
        let carries = d.tool.carries_text();
        let mut text_open = carries && ctx.data(|m| m.get_temp::<u64>(text_key)) == Some(id);
        let mut text_x = anchor.x;
        // The Coordinates panel: each point's price and time typed in.
        let coords_key = egui::Id::new("drawing-coords-open");
        let coords = d.tool.coords(d.pts.len());
        let has_coords = !coords.is_empty() && d.tool != Tool::HorizontalLine;
        let mut coords_open = has_coords && ctx.data(|m| m.get_temp::<u64>(coords_key)) == Some(id);
        let mut coords_x = anchor.x;
        // How tall the text's box in the bar was last drawn.
        let text_tall = egui::Id::new("drawing-text-tall").with(id);
        // The Visibility panel: which intervals it shows on.
        let vis_key = egui::Id::new("drawing-visibility-open");
        let mut vis_open = ctx.data(|m| m.get_temp::<u64>(vis_key)) == Some(id);
        let mut vis_x = anchor.x;
        let tf = self.chart.tf;
        let tick = if self.chart.symbol.tick_size > 0.0 {
            self.chart.symbol.tick_size
        } else {
            0.01
        };
        let decimals = self.chart.precision();
        let templates: Vec<String> = self
            .store
            .templates(&TemplateKind::Drawing(d.tool).key())
            .iter()
            .map(|t| t.name.clone())
            .collect();
        let mut template = None;
        let mut order = None;
        let write = self.chart_ui.draw.write == Some(id);
        let mut wrote = self.chart_ui.draw.write.is_some() && !write;
        // (Drawings count from 1 on every symbol.)
        let whose = egui::Id::new((self.chart.id, &self.chart.symbol.id));
        let bar = egui::Area::new(egui::Id::new("drawing-bar"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_TOP)
            .fixed_pos(anchor)
            .show(ctx, |ui| {
                // The floating bars' surface (`favbar.rs`): the popups'
                // fill, edge and shadow, the same height.
                egui::Frame::new()
                    .fill(t.popup())
                    .stroke(Stroke::new(1.0, t.edge()))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(6, 5))
                    .shadow(ui.visuals().popup_shadow)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            // As tall as the text's box was, so what's left
                            // of it is centred on the row too.
                            let tall = ui.data(|m| m.get_temp::<f32>(text_tall)).unwrap_or(BTN);
                            ui.set_min_height(tall);
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(tr(d.tool.name()))
                                    .font(theme::medium(12.5))
                                    .color(t.text2),
                            );
                            w::vdivider(ui, &t);
                            let mut color = edit.style.color;
                            if color_button(ui, &t, &mut color) {
                                edit.set_color(color);
                            }
                            let fills = d.tool.two_colors();
                            if fills {
                                color_button(ui, &t, &mut edit.style.fill);
                            }
                            if d.tool == Tool::Callout {
                                let mut ink = edit.style.text_color.unwrap_or(Rgba::hex(0xFFFFFF));
                                if color_button_tip(ui, &t, &mut ink, tr("Text colour")) {
                                    edit.style.text_color = Some(ink);
                                }
                            }
                            // Toggles and buttons as in the drawing toolbar.
                            let toggle = |ui: &mut egui::Ui, on: &mut bool, glyph: &str, tip: &str| {
                                if w::tool_button(ui, &t, glyph, tip, *on, BTN).clicked() {
                                    *on = !*on;
                                }
                            };
                            if d.tool.is_text() {
                                // Text has no line: its size and weight instead.
                                text_size(ui, &mut edit.style.font);
                                toggle(ui, &mut edit.style.bold, ph::TEXT_B, tr("Bold"));
                                toggle(ui, &mut edit.style.italic, ph::TEXT_ITALIC, tr("Italic"));
                            } else {
                                width_and_line(ui, &t, &mut edit.style, BTN);
                            }
                            if matches!(d.tool, Tool::Text | Tool::ArrowUp | Tool::ArrowDown | Tool::Callout) {
                                let field = text_box(ui, ("bar", whose, id), &mut edit.text, 180.0);
                                // Just placed: typed straight away. Asked for
                                // until it has it (the bar's first frame only
                                // measures it).
                                if write && !field.has_focus() {
                                    field.request_focus();
                                    ui.ctx().request_repaint();
                                } else if write {
                                    wrote = true;
                                }
                                let h = field.rect.height();
                                let h = h.clamp(BTN, TEXT_BOX_MOST);
                                if h != tall {
                                    ui.data_mut(|m| m.insert_temp(text_tall, h));
                                    ui.ctx().request_repaint();
                                }
                            }
                            if matches!(d.tool, Tool::Text | Tool::Callout) {
                                let mut wraps = edit.style.wrap.is_some();
                                toggle(ui, &mut wraps, ph::ARROW_U_DOWN_LEFT, tr("Wrap text"));
                                if !wraps {
                                    edit.style.wrap = None;
                                } else if edit.style.wrap.is_none() {
                                    edit.style.wrap_at(crate::chart::draw::text_width(&edit));
                                }
                            }
                            if carries {
                                let r = w::tool_button(
                                    ui,
                                    &t,
                                    ph::TEXT_T,
                                    tr("Text"),
                                    text_open || !edit.text.is_empty(),
                                    BTN,
                                );
                                if r.clicked() {
                                    text_open = !text_open;
                                    levels_open = false;
                                    coords_open = false;
                                    vis_open = false;
                                }
                                text_x = r.rect.left();
                            }
                            if matches!(d.tool, Tool::TrendLine | Tool::Arrow) {
                                toggle(ui, &mut edit.style.extend_left, ph::ARROW_LINE_LEFT, tr("Extend left"));
                                toggle(
                                    ui,
                                    &mut edit.style.extend_right,
                                    ph::ARROW_LINE_RIGHT,
                                    tr("Extend right"),
                                );
                            }
                            if d.tool.has_stats() {
                                toggle(ui, &mut edit.style.stats, ph::INFO, tr("Stats"));
                            }
                            if d.tool == Tool::Pitchfork {
                                let mut fork = edit.style.fork;
                                w::combo("pitchfork-style")
                                    .width(132.0)
                                    .selected_text(tr(fork.name()))
                                    .show_ui(ui, |ui| {
                                        for f in Fork::ALL {
                                            w::option_value(ui, &mut fork, f, tr(f.name()));
                                        }
                                    });
                                edit.style.fork = fork;
                            }
                            if d.tool == Tool::RegressionTrend {
                                ui.scope(|ui| {
                                    ui.set_width(64.0);
                                    let mut dev = edit.style.deviation();
                                    w::number(ui, egui::Id::new("regression-dev"), &mut dev, 0.5, 0.0, 10.0, 1);
                                    if dev != edit.style.deviation() {
                                        edit.style.deviation = (dev != 2.0).then_some(dev);
                                    }
                                })
                                .response
                                .tip(tr("Standard deviations"));
                                toggle(
                                    ui,
                                    &mut edit.style.extend_right,
                                    ph::ARROW_LINE_RIGHT,
                                    tr("Extend right"),
                                );
                                toggle(ui, &mut edit.style.labels, ph::TAG, tr("Pearson's R"));
                            }
                            if fib {
                                if matches!(d.tool, Tool::FibRetracement | Tool::FibExtension) {
                                    toggle(
                                        ui,
                                        &mut edit.style.extend_right,
                                        ph::ARROW_LINE_RIGHT,
                                        tr("Extend lines right"),
                                    );
                                }
                                let r = w::tool_button(ui, &t, ph::LIST_NUMBERS, tr("Levels"), levels_open, BTN);
                                if r.clicked() {
                                    levels_open = !levels_open;
                                    text_open = false;
                                    coords_open = false;
                                    vis_open = false;
                                }
                                levels_x = r.rect.left();
                            }
                            if position {
                                let r = w::tool_button(
                                    ui,
                                    &t,
                                    ph::CALCULATOR,
                                    tr("Prices and position size"),
                                    levels_open,
                                    BTN,
                                );
                                if r.clicked() {
                                    levels_open = !levels_open;
                                    text_open = false;
                                    coords_open = false;
                                    vis_open = false;
                                }
                                levels_x = r.rect.left();
                            }
                            if matches!(
                                d.tool,
                                Tool::HorizontalLine | Tool::HorizontalRay | Tool::FibRetracement | Tool::FibExtension
                            ) {
                                toggle(ui, &mut edit.style.labels, ph::TAG, tr("Price labels"));
                            }
                            if d.tool == Tool::FibTimeZone {
                                toggle(ui, &mut edit.style.labels, ph::TAG, tr("Labels"));
                            }
                            // A horizontal line's or ray's price, typed in.
                            if matches!(d.tool, Tool::HorizontalLine | Tool::HorizontalRay)
                                && let Some(a) = edit.pts.first_mut()
                            {
                                ui.add_enabled_ui(!edit.locked, |ui| {
                                    price_field(ui, egui::Id::new("drawing-price"), &mut a.p, tick, decimals);
                                })
                                .response
                                .tip(tr("Price"));
                            }
                            if has_coords {
                                let r = w::tool_button(ui, &t, ph::CROSSHAIR, tr("Coordinates"), coords_open, BTN);
                                if r.clicked() {
                                    coords_open = !coords_open;
                                    levels_open = false;
                                    text_open = false;
                                    vis_open = false;
                                }
                                coords_x = r.rect.left();
                            }
                            let r = w::tool_button(
                                ui,
                                &t,
                                ph::EYE,
                                tr("Visual order and visibility on intervals"),
                                vis_open || edit.visible_on.is_some(),
                                BTN,
                            );
                            if r.clicked() {
                                vis_open = !vis_open;
                                ui.data_mut(|m| m.insert_temp(egui::Id::new(VIS_TF), tf));
                                levels_open = false;
                                text_open = false;
                                coords_open = false;
                            }
                            vis_x = r.rect.left();
                            w::vdivider(ui, &t);
                            let lock = if edit.locked {
                                ph::LOCK_SIMPLE
                            } else {
                                ph::LOCK_SIMPLE_OPEN
                            };
                            toggle(ui, &mut edit.locked, lock, "");
                            let r = w::tool_button(ui, &t, ph::PALETTE, tr("Template"), false, BTN);
                            self.still_open(ui, &r, "drawing-template");
                            if r.clicked() {
                                // The menu would sit over the panels.
                                levels_open = false;
                                text_open = false;
                                coords_open = false;
                                vis_open = false;
                            }
                            egui::Popup::menu(&r)
                                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                                .show(|ui| {
                                    templates_menu(ui, &t, &templates, &mut template);
                                    if template.is_some() {
                                        ui.close();
                                    }
                                });
                            if w::tool_button(
                                ui,
                                &t,
                                ph::STAR,
                                tr("Use this style for new drawings of this kind"),
                                false,
                                BTN,
                            )
                            .clicked()
                            {
                                save_default = true;
                            }
                            if w::tool_button(ui, &t, ph::TRASH, tr("Remove (Delete)"), false, BTN).clicked() {
                                delete = true;
                            }
                        });
                    });
            });
        if levels_open {
            ctx.data_mut(|m| m.insert_temp(levels_key, id));
            let at = Pos2::new(levels_x, bar.response.rect.bottom() + 6.0);
            if position {
                position_panel(ctx, &t, at, &mut edit, tick, decimals);
            } else {
                fib_levels_panel(ctx, &t, at, d.tool, &mut edit.style);
            }
        } else {
            ctx.data_mut(|m| m.remove_temp::<u64>(levels_key));
        }
        if text_open {
            ctx.data_mut(|m| m.insert_temp(text_key, id));
            let at = Pos2::new(text_x, bar.response.rect.bottom() + 6.0);
            text_panel(ctx, &t, at, d.tool, whose, &mut edit);
        } else {
            ctx.data_mut(|m| {
                m.remove_temp::<u64>(text_key);
                m.remove_temp::<u64>(egui::Id::new(TEXT_ASKED));
            });
        }
        if coords_open {
            ctx.data_mut(|m| m.insert_temp(coords_key, id));
            let at = Pos2::new(coords_x, bar.response.rect.bottom() + 6.0);
            let chart = &self.chart;
            let step = chart.tf.millis().unwrap_or(30 * 86_400_000);
            let place = Place {
                tick,
                decimals,
                tz: &chart.tz,
                sym_tz: &chart.sym_tz,
                bar_open: &|ms| crate::chart::draw::bar_open(&chart.bars, step, ms),
            };
            coords_panel(ctx, &t, at, &coords, &mut edit, &place);
        } else {
            ctx.data_mut(|m| m.remove_temp::<u64>(coords_key));
        }
        if vis_open {
            ctx.data_mut(|m| m.insert_temp(vis_key, id));
            let at = Pos2::new(vis_x, bar.response.rect.bottom() + 6.0);
            visibility_panel(ctx, &t, at, tf, &mut edit, &mut order);
        } else {
            ctx.data_mut(|m| m.remove_temp::<u64>(vis_key));
        }
        if wrote {
            self.chart_ui.draw.write = None;
        }
        if delete {
            self.delete_selected_drawing();
            return;
        }
        if let Some(o) = order {
            self.order_selected(o);
        }
        if save_default {
            self.save_drawing_default(d.tool, &edit.style);
        }
        match template {
            Some(Pick::Save) => {
                // Saved from this drawing as it now stands.
                if edit != d {
                    self.edit_drawing(id, |x| *x = edit.clone());
                }
                self.modal = Some(Modal::SaveTemplate {
                    kind: TemplateKind::Drawing(d.tool),
                    name: String::new(),
                    keep_text: false,
                    look: None,
                });
                return;
            }
            Some(Pick::Apply(name)) => {
                if let Some(tpl) = self.drawing_template(d.tool, &name) {
                    tpl.apply(&mut edit);
                }
            }
            Some(Pick::Delete(name)) => self.delete_template(TemplateKind::Drawing(d.tool), &name),
            Some(Pick::Reset) => {
                edit.style = DrawStyle::for_tool(d.tool);
                self.reset_drawing_default(d.tool);
            }
            None => {}
        }
        // The next one of this kind starts this way.
        if edit.style != d.style {
            self.remember_drawing_style(d.tool, &edit.style);
        }
        if edit != d {
            self.edit_drawing(id, |x| *x = edit);
        }
    }
}

impl App {
    /// The bar while several drawings are selected: how many (or their
    /// group's name), one colour for all, group or ungroup, the eye panel
    /// (order and intervals, for all), lock and delete.
    fn several_bar(&mut self, ctx: &egui::Context) {
        let t = self.t();
        let ids = self.chart_ui.draw.all_selected();
        let picked: Vec<_> = self.chart.drawings.iter().filter(|d| ids.contains(&d.id)).collect();
        let Some(first) = picked.first() else { return };
        let first = (*first).clone();
        let mut color = first.style.color;
        let mut locked = picked.iter().all(|d| d.locked);
        let n = picked.len();
        let (was_color, was_locked) = (color, locked);
        let mut delete = false;
        let group = crate::chart::groups::whole_group(&self.chart.drawings, &ids);
        let mut regroup = false;
        // The eye panel, open while this selection stays (kept by its first drawing).
        let vis_key = egui::Id::new("drawing-visibility-open");
        let key_id = self.chart_ui.draw.selected.unwrap_or(first.id);
        let mut vis_open = ctx.data(|m| m.get_temp::<u64>(vis_key)) == Some(key_id);
        let mut vis_x = 0.0;
        let tf = self.chart.tf;
        let bar = egui::Area::new(egui::Id::new("drawing-bar"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_TOP)
            .fixed_pos(self.drawing_bar_anchor(ctx))
            .show(ctx, |ui| {
                bar_frame(ui, &t, |ui| {
                    let label = match &group {
                        Some(g) => g.name.clone(),
                        None => trf!("{n} drawings"),
                    };
                    ui.label(egui::RichText::new(label).font(theme::medium(12.5)).color(t.text2));
                    w::vdivider(ui, &t);
                    color_button(ui, &t, &mut color);
                    w::vdivider(ui, &t);
                    let (icon, tip) = if group.is_some() {
                        (ph::FOLDER_SIMPLE_MINUS, tr("Ungroup"))
                    } else {
                        (ph::FOLDER_SIMPLE_PLUS, tr("Group"))
                    };
                    if w::tool_button(ui, &t, icon, tip, false, BTN).clicked() {
                        regroup = true;
                    }
                    let shown_some = picked.iter().any(|d| d.visible_on.is_some());
                    let r = w::tool_button(
                        ui,
                        &t,
                        ph::EYE,
                        tr("Visual order and visibility on intervals"),
                        vis_open || shown_some,
                        BTN,
                    );
                    if r.clicked() {
                        vis_open = !vis_open;
                        ui.data_mut(|m| m.insert_temp(egui::Id::new(VIS_TF), tf));
                    }
                    vis_x = r.rect.left();
                    let lock = if locked { ph::LOCK_SIMPLE } else { ph::LOCK_SIMPLE_OPEN };
                    if w::tool_button(ui, &t, lock, tr("Lock"), locked, BTN).clicked() {
                        locked = !locked;
                    }
                    if w::tool_button(ui, &t, ph::TRASH, tr("Remove (Delete)"), false, BTN).clicked() {
                        delete = true;
                    }
                });
            });
        let mut order = None;
        if vis_open {
            ctx.data_mut(|m| m.insert_temp(vis_key, key_id));
            let at = Pos2::new(vis_x, bar.response.rect.bottom() + 6.0);
            // The first drawing's intervals stand for all; a change goes to each.
            let mut edit = first.clone();
            visibility_panel(ctx, &t, at, tf, &mut edit, &mut order);
            if edit.visible_on != first.visible_on {
                self.chart.push_undo();
                for d in self.chart.drawings.iter_mut().filter(|d| ids.contains(&d.id)) {
                    d.visible_on = edit.visible_on.clone();
                }
                self.chart.drawings_changed += 1;
            }
        } else {
            ctx.data_mut(|m| m.remove_temp::<u64>(vis_key));
        }
        if let Some(o) = order {
            self.order_selected(o);
        }
        if regroup {
            match &group {
                Some(g) => self.ungroup(g.id),
                None => self.group_selected(),
            }
        }
        if delete {
            self.delete_selected_drawing();
            return;
        }
        if color != was_color || locked != was_locked {
            self.chart.push_undo();
            for d in self.chart.drawings.iter_mut().filter(|d| ids.contains(&d.id)) {
                if color != was_color {
                    // The fill keeps its own see-through amount.
                    let alpha = d.style.fill.a() as u32;
                    d.set_color(color);
                    d.style.fill = Rgba((color.0 & 0xFFFF_FF00) | alpha);
                }
                d.locked = locked;
            }
            self.chart.drawings_changed += 1;
        }
    }
}

/// The interval the Visibility panel was opened on.
const VIS_TF: &str = "drawing-visibility-tf";

/// The drawing bar's panels (levels or a position's prices and size, text,
/// coordinates), each remembered by the drawing it's open for.
const PANELS: [&str; 4] = [
    "fib-levels-open",
    "drawing-text-open",
    "drawing-coords-open",
    "drawing-visibility-open",
];

/// The drawing whose open Text panel has had the keyboard.
const TEXT_ASKED: &str = "drawing-text-asked";

/// Closes every drawing panel.
fn close_panels(ctx: &egui::Context) {
    ctx.data_mut(|m| {
        for key in PANELS.into_iter().chain([TEXT_ASKED]) {
            m.remove_temp::<u64>(egui::Id::new(key));
        }
    });
}

/// The floating bars' surface (`favbar.rs`): the popups' fill, edge and
/// shadow, the same height.
fn bar_frame(ui: &mut egui::Ui, t: &theme::Theme, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(t.popup())
        .stroke(Stroke::new(1.0, t.edge()))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(6, 5))
        .shadow(ui.visuals().popup_shadow)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.set_min_height(BTN);
                ui.add_space(6.0);
                add(ui);
            });
        });
}

/// A line's width and style: two buttons that show them and step to the
/// next on a click (the one before on a right-click).
pub(crate) fn width_and_line(ui: &mut egui::Ui, t: &theme::Theme, style: &mut DrawStyle, h: f32) {
    let size = vec2(h + 6.0, h);
    let width = style.width.clamp(1, 4);
    // The line at its width and the number beside it, so the two buttons
    // don't look alike while the line is solid.
    let r = cycle_button(
        ui,
        t,
        vec2(h + 22.0, h),
        &trf!("Line width: {}px", width),
        |p, rect, color| {
            let y = rect.center().y;
            let x = rect.left() + 9.0;
            p.line_segment([pos2(x, y), pos2(x + 14.0, y)], Stroke::new(width as f32, color));
            p.text(
                pos2(x + 19.0, y),
                egui::Align2::LEFT_CENTER,
                trf!("{}px", width),
                theme::medium(12.0),
                color,
            );
        },
    );
    if r.clicked() {
        style.width = width % 4 + 1;
    } else if r.secondary_clicked() {
        style.width = (width + 2) % 4 + 1;
    }
    let name = |s: LineStyle| match s {
        LineStyle::Solid => tr("Solid"),
        LineStyle::Dashed => tr("Dashed"),
        LineStyle::Dotted => tr("Dotted"),
    };
    let r = cycle_button(
        ui,
        t,
        size,
        &trf!("Line style: {}", name(style.line)),
        |p, rect, color| {
            let y = rect.center().y;
            let (a, b) = (pos2(rect.center().x - 9.0, y), pos2(rect.center().x + 9.0, y));
            let s = Stroke::new(2.0, color);
            match style.line {
                LineStyle::Solid => {
                    p.line_segment([a, b], s);
                }
                LineStyle::Dashed => p.extend(egui::Shape::dashed_line(&[a, b], s, 4.0, 3.0)),
                LineStyle::Dotted => p.extend(egui::Shape::dotted_line(&[a, b], color, 4.0, 1.2)),
            }
        },
    );
    const ORDER: [LineStyle; 3] = [LineStyle::Solid, LineStyle::Dashed, LineStyle::Dotted];
    let at = ORDER.iter().position(|s| *s == style.line).unwrap_or(0);
    if r.clicked() {
        style.line = ORDER[(at + 1) % 3];
    } else if r.secondary_clicked() {
        style.line = ORDER[(at + 2) % 3];
    }
}

/// A button that draws what it shows (`tool_button`'s look, a picture for
/// the glyph).
fn cycle_button(
    ui: &mut egui::Ui,
    t: &theme::Theme,
    size: egui::Vec2,
    tip: &str,
    paint: impl FnOnce(&egui::Painter, Rect, egui::Color32),
) -> egui::Response {
    use crate::motion;
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let hover = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::MICRO);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), hover));
        paint(p, rect, motion::lerp_color(t.text2, t.text, hover));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(tip)
}

/// The text's size, as TradingView offers them.
const TEXT_SIZES: [u8; 11] = [10, 11, 12, 14, 16, 20, 24, 28, 32, 40, 56];

pub(crate) fn text_size(ui: &mut egui::Ui, font: &mut u8) {
    w::combo("draw-text-size")
        .width(54.0)
        .selected_text(font.to_string())
        .show_ui(ui, |ui| {
            // Sized by the handle in between: the list still shows it.
            let mut sizes = TEXT_SIZES.to_vec();
            if !sizes.contains(font) {
                sizes.push(*font);
                sizes.sort();
            }
            for s in sizes {
                w::option_value(ui, font, s, s.to_string());
            }
        });
}

/// The tallest a drawing's text box gets before it scrolls.
const TEXT_BOX_MOST: f32 = 122.0;

/// The box a drawing's text is typed in: Shift+Enter starts a new line
/// (Enter is done), and it grows with its lines, up to six. `of`: where it is,
/// the chart and symbol, and the drawing's id. The field's own id comes from
/// that alone: one counted from what's around it changed as it started to
/// scroll, and the keyboard went with it (issue #183).
fn text_box(ui: &mut egui::Ui, of: (&str, egui::Id, u64), text: &mut String, width: f32) -> egui::Response {
    use egui::{Key, KeyboardShortcut, Modifiers};
    let id = egui::Id::new(("drawing-text-field", of));
    // Undo is for what's typed while it has the keyboard, and starts afresh
    // each time: a new drawing can have the id of one that was deleted, and
    // undo brought that one's text back.
    if !ui.memory(|m| m.has_focus(id))
        && let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id)
    {
        state.clear_undoer();
        state.store(ui.ctx(), id);
    }
    // (Long lines wrap in the box too: about 24 letters in the narrow one.)
    let fits = (width / 7.5).max(1.0) as usize;
    let rows: usize = text.split('\n').map(|l| l.chars().count() / fits + 1).sum();
    let new_line = KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter);
    let mut add = |ui: &mut egui::Ui| {
        ui.add(
            w::area(text)
                .id(id)
                .hint_text(tr("Text"))
                .desired_rows(1)
                .desired_width(width)
                .return_key(new_line),
        )
    };
    let field = if rows > 5 {
        egui::ScrollArea::vertical()
            .id_salt("drawing-text-box")
            .max_height(TEXT_BOX_MOST)
            .max_width(width + 24.0)
            .auto_shrink([true, true])
            .show(ui, add)
            .inner
    } else {
        add(ui)
    };
    let done = |e: &egui::Event| match e {
        egui::Event::Key {
            key: Key::Enter,
            pressed: true,
            modifiers,
            ..
        } => !modifiers.shift,
        _ => false,
    };
    if field.has_focus() && ui.input(|i| i.events.iter().any(done)) {
        field.surrender_focus();
    }
    field.tip(crate::tip::keys(tr("New line"), "Shift Enter"))
}

/// The Text panel under the bar for lines and boxes: the text, its colour, size
/// and weight, italics and where it sits.
fn text_panel(
    ctx: &egui::Context,
    t: &theme::Theme,
    at: Pos2,
    tool: Tool,
    whose: egui::Id,
    d: &mut crate::chart::draw::Drawing,
) {
    egui::Area::new(egui::Id::new("drawing-text"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(t.popup())
                .stroke(Stroke::new(1.0, t.edge()))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(10))
                .shadow(ui.visuals().popup_shadow)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 8.0);
                    let field = text_box(ui, ("panel", whose, d.id), &mut d.text, 236.0);
                    // An empty one is typed in straight away. Once: asked for
                    // on every frame, Escape and Enter couldn't leave it.
                    let asked = egui::Id::new(TEXT_ASKED);
                    if ui.data(|m| m.get_temp::<u64>(asked)) != Some(d.id) {
                        if field.has_focus() || !d.text.is_empty() {
                            ui.data_mut(|m| m.insert_temp(asked, d.id));
                        } else if ui.memory(|m| m.focused().is_none()) {
                            field.request_focus();
                        }
                    }
                    let style = &mut d.style;
                    let mut place = style.text_at(tool);
                    ui.horizontal(|ui| {
                        let mut color = style.text_color();
                        if color_button_tip(ui, t, &mut color, tr("Text colour")) {
                            style.text_color = Some(color);
                        }
                        text_size(ui, &mut style.font);
                        if w::tool_button(ui, t, ph::TEXT_B, tr("Bold"), style.bold, 28.0).clicked() {
                            style.bold = !style.bold;
                        }
                        if w::tool_button(ui, t, ph::TEXT_ITALIC, tr("Italic"), style.italic, 28.0).clicked() {
                            style.italic = !style.italic;
                        }
                        w::vdivider(ui, t);
                        for (along, glyph, tip) in [
                            (Along::Start, ph::TEXT_ALIGN_LEFT, tr("Left")),
                            (Along::Middle, ph::TEXT_ALIGN_CENTER, trc("text", "Middle")),
                            (Along::End, ph::TEXT_ALIGN_RIGHT, tr("Right")),
                        ] {
                            if w::tool_button(ui, t, glyph, tip, place.along == along, 28.0).clicked() {
                                place.along = along;
                            }
                        }
                        w::vdivider(ui, t);
                        let inside = if tool == Tool::Rectangle {
                            tr("Inside")
                        } else {
                            tr("On the line")
                        };
                        for (side, glyph, tip) in [
                            (Side::Above, ph::ALIGN_TOP, tr("Above")),
                            (Side::On, ph::ALIGN_CENTER_VERTICAL, inside),
                            (Side::Below, ph::ALIGN_BOTTOM, tr("Below")),
                        ] {
                            if w::tool_button(ui, t, glyph, tip, place.side == side, 28.0).clicked() {
                                place.side = side;
                            }
                        }
                    });
                    if place != style.text_at(tool) {
                        style.text_at = (place != TextAt::usual(tool)).then_some(place);
                    }
                });
        });
}

/// The Visibility panel: the visual order (to the front or back, or a
/// step), then which intervals it shows on: only the chart's, the chart's
/// and shorter ones, the chart's and longer ones, or all. Every interval on
/// is kept as none.
fn visibility_panel(
    ctx: &egui::Context,
    t: &theme::Theme,
    at: Pos2,
    tf: Timeframe,
    d: &mut Drawing,
    order: &mut Option<Order>,
) {
    let v = d.visible_on.clone().unwrap_or_default();
    #[derive(Clone, Copy, PartialEq)]
    enum Shows {
        Only,
        Below,
        Above,
        All,
        Other,
    }
    let mut shows = if v == Visibility::default() {
        Shows::All
    } else if v == Visibility::only(tf) {
        Shows::Only
    } else if v == Visibility::and_below(tf) {
        Shows::Below
    } else if v == Visibility::and_above(tf) {
        Shows::Above
    } else {
        Shows::Other
    };
    let was = shows;
    egui::Area::new(egui::Id::new("drawing-visibility"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .constrain(true)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(t.popup())
                .stroke(Stroke::new(1.0, t.edge()))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(10))
                .shadow(ui.visuals().popup_shadow)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    ui.horizontal(|ui| {
                        for o in [Order::Front, Order::Forward, Order::Backward, Order::Back] {
                            let icon = match o {
                                Order::Front => ph::ARROW_LINE_UP,
                                Order::Forward => ph::ARROW_UP,
                                Order::Backward => ph::ARROW_DOWN,
                                Order::Back => ph::ARROW_LINE_DOWN,
                            };
                            if w::tool_button(ui, t, icon, tr(o.name()), false, BTN).clicked() {
                                *order = Some(o);
                            }
                        }
                    });
                    // A rule as wide as the choices below, drawn once they're laid out.
                    let (rule, _) = ui.allocate_exact_size(vec2(1.0, 9.0), egui::Sense::hover());
                    let here = tf.label();
                    let only = trf!("Only {here}");
                    let below = trf!("{here} and below");
                    let above = trf!("{here} and above");
                    w::segmented(
                        ui,
                        t,
                        &mut shows,
                        &[
                            (Shows::Only, only.as_str()),
                            (Shows::Below, below.as_str()),
                            (Shows::Above, above.as_str()),
                            (Shows::All, tr("All")),
                        ],
                    );
                    let width = ui.min_rect().width();
                    ui.painter().hline(
                        egui::Rangef::new(rule.left(), rule.left() + width).shrink(6.0),
                        rule.center().y,
                        Stroke::new(1.0, t.border),
                    );
                });
        });
    if shows != was {
        let v = match shows {
            Shows::Only => Visibility::only(tf),
            Shows::Below => Visibility::and_below(tf),
            Shows::Above => Visibility::and_above(tf),
            _ => Visibility::default(),
        };
        d.visible_on = v.or_all();
    }
}

/// A long or short position's panel: its prices typed in (entry, take
/// profit, stop loss; `tick` steps them with ↑/↓, shown to `decimals`
/// places), then its sizing: account size, risk (a share of the account or
/// an amount) and the lot size the quantity rounds down to.
fn position_panel(ctx: &egui::Context, t: &theme::Theme, at: Pos2, d: &mut Drawing, tick: f64, decimals: usize) {
    use crate::chart::draw::Sizing;
    let style = &mut d.style;
    let mut s = style.sizing.unwrap_or_default();
    // Entry, target and stop: the position's three points.
    let mut prices = [0.0; 3];
    for (p, a) in prices.iter_mut().zip(&d.pts) {
        *p = a.p;
    }
    let has_prices = d.pts.len() >= 3;
    let mut divider = None;
    egui::Area::new(egui::Id::new("drawing-sizing"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .constrain(true)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(t.popup())
                .stroke(Stroke::new(1.0, t.edge()))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(12))
                .shadow(ui.visuals().popup_shadow)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    let row = |ui: &mut egui::Ui, name: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(96.0, 28.0), egui::Sense::hover());
                            ui.painter().text(
                                r.left_center(),
                                egui::Align2::LEFT_CENTER,
                                name,
                                theme::regular(13.0),
                                t.text2,
                            );
                            add(ui);
                        });
                    };
                    if has_prices {
                        let fields = [
                            (0, tr("Entry"), "position-entry", tr("Copy entry")),
                            (1, tr("Take profit"), "position-target", tr("Copy take profit")),
                            (2, tr("Stop loss"), "position-stop", tr("Copy stop loss")),
                        ];
                        for (k, name, key, tip) in fields {
                            row(ui, name, &mut |ui| {
                                ui.scope(|ui| {
                                    ui.set_width(150.0);
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    w::number(ui, egui::Id::new(key), &mut prices[k], tick, 0.0, 1e12, decimals);
                                    // Right after the field: copies the price as
                                    // shown, a check while it's copied.
                                    let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::hover());
                                    let text = format!("{:.*}", decimals, prices[k]);
                                    w::copy_button_tip(
                                        ui,
                                        t,
                                        &text,
                                        r,
                                        egui::Id::new(key).with("copied"),
                                        14.0,
                                        Some(tip),
                                    );
                                });
                            });
                        }
                        // The divider spans the panel, drawn once its width is known.
                        let (r, _) = ui.allocate_exact_size(vec2(1.0, 1.0), egui::Sense::hover());
                        divider = Some(r.center().y);
                    }
                    row(ui, tr("Account size"), &mut |ui| {
                        ui.scope(|ui| {
                            ui.set_width(150.0);
                            w::number(
                                ui,
                                egui::Id::new("sizing-account"),
                                &mut s.account,
                                1000.0,
                                0.0,
                                1e12,
                                2,
                            );
                        });
                    });
                    row(ui, tr("Risk"), &mut |ui| {
                        ui.scope(|ui| {
                            ui.set_width(90.0);
                            let (step, dec) = if s.risk_pct { (0.5, 2) } else { (10.0, 2) };
                            w::number(ui, egui::Id::new("sizing-risk"), &mut s.risk, step, 0.0, 1e12, dec);
                        });
                        w::segmented(ui, t, &mut s.risk_pct, &[(true, "%"), (false, tr("Amount"))]);
                    });
                    row(ui, tr("Lot size"), &mut |ui| {
                        ui.scope(|ui| {
                            ui.set_width(150.0);
                            w::number(ui, egui::Id::new("sizing-lot"), &mut s.lot, 1.0, 0.0, 1e9, 4);
                        })
                        .response
                        .tip(tr("The quantity rounds down to it; 0 for any."));
                    });
                    let tool = d.tool;
                    row(ui, tr("Background"), &mut |ui| background_slider(ui, t, tool, style));
                    w::checkbox(ui, &mut style.stats, tr("Always show stats"));
                    if let Some(y) = divider {
                        ui.painter()
                            .hline(ui.min_rect().x_range(), y, Stroke::new(1.0, t.edge()));
                    }
                });
        });
    if s.risk_pct {
        s.risk = s.risk.min(100.0);
    }
    let now = (s != Sizing::default()).then_some(s);
    if now != style.sizing {
        style.sizing = now;
    }
    if has_prices {
        for (a, p) in d.pts.iter_mut().zip(prices) {
            if p > 0.0 && p.is_finite() {
                a.p = p;
            }
        }
    }
}

/// A price typed in: steps of a tick with ↑/↓, shown to the chart's
/// decimals. Prices may be negative (spreads, symbol maths).
fn price_field(ui: &mut egui::Ui, id: egui::Id, p: &mut f64, tick: f64, decimals: usize) {
    let mut v = *p;
    w::number(ui, id, &mut v, tick, -1e15, 1e15, decimals);
    if v.is_finite() {
        *p = v;
    }
}

/// What the Coordinates panel needs from the chart: how prices step and
/// show, the time zones times show in, and the bar a typed time is in.
struct Place<'a> {
    tick: f64,
    decimals: usize,
    tz: &'a jiff::tz::TimeZone,
    sym_tz: &'a jiff::tz::TimeZone,
    bar_open: &'a dyn Fn(i64) -> i64,
}

/// The Coordinates panel under the bar: each point's price and its date
/// and time (in the chart's time zone; a typed time moves to the open of
/// the bar it's in), as the tool has them.
fn coords_panel(ctx: &egui::Context, t: &theme::Theme, at: Pos2, coords: &[Coord], d: &mut Drawing, place: &Place) {
    let prices = coords.iter().any(|c| *c != Coord::Time);
    let times = coords.iter().any(|c| *c != Coord::Price);
    let numbered = coords.len() > 1;
    let locked = d.locked;
    egui::Area::new(egui::Id::new("drawing-coords"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .constrain(true)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(t.popup())
                .stroke(Stroke::new(1.0, t.edge()))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(12))
                .shadow(ui.visuals().popup_shadow)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    ui.add_enabled_ui(!locked, |ui| {
                        const NUM: f32 = 20.0;
                        // As wide as the widest price's field (`w::number` sizes its own),
                        // so the dates line up.
                        let shown: Vec<String> = d.pts.iter().map(|a| format!("{:.*}", place.decimals, a.p)).collect();
                        let price_w =
                            (w::widest(ui, egui::FontId::proportional(14.0), shown.iter().map(|s| s.as_str())) + 34.0)
                                .clamp(56.0, 160.0)
                                .max(w::widest(ui, theme::medium(12.0), [tr("Price")]));
                        let head = |ui: &mut egui::Ui, w: f32, text: &str| {
                            let (r, _) = ui.allocate_exact_size(vec2(w, 16.0), egui::Sense::hover());
                            ui.painter().text(
                                r.left_center(),
                                egui::Align2::LEFT_CENTER,
                                text,
                                theme::medium(12.0),
                                t.text2,
                            );
                        };
                        ui.horizontal(|ui| {
                            if numbered {
                                head(ui, NUM, "");
                            }
                            if prices {
                                head(ui, price_w, tr("Price"));
                            }
                            if times {
                                head(ui, 120.0, tr("Date and time"));
                            }
                        });
                        for (k, (c, a)) in coords.iter().zip(d.pts.iter_mut()).enumerate() {
                            ui.push_id(k, |ui| {
                                ui.horizontal(|ui| {
                                    if numbered {
                                        let (r, _) = ui.allocate_exact_size(vec2(NUM, 28.0), egui::Sense::hover());
                                        ui.painter().text(
                                            r.left_center(),
                                            egui::Align2::LEFT_CENTER,
                                            (k + 1).to_string(),
                                            theme::regular(13.0),
                                            t.text3,
                                        );
                                    }
                                    if prices {
                                        ui.scope(|ui| {
                                            ui.set_width(price_w);
                                            if *c != Coord::Time {
                                                price_field(
                                                    ui,
                                                    ui.id().with("price"),
                                                    &mut a.p,
                                                    place.tick,
                                                    place.decimals,
                                                );
                                            }
                                        });
                                    }
                                    if times && *c != Coord::Price {
                                        let mut ms = a.t.to_string();
                                        let id = ui.id().with("time");
                                        if crate::dialogs::time_input(ui, t, id, &mut ms, place.tz, place.sym_tz)
                                            && let Ok(v) = ms.parse::<i64>()
                                        {
                                            a.t = (place.bar_open)(v);
                                        }
                                    }
                                });
                            });
                        }
                    });
                });
        });
}

/// Its buttons' side, as on the favourite drawings toolbar.
const BTN: f32 = 32.0;

/// What was picked in the Template menu.
enum Pick {
    Save,
    Apply(String),
    Delete(String),
    Reset,
}

/// The drawing's Template menu: save its style under a name, apply or
/// delete a saved one, or go back to the standard style.
fn templates_menu(ui: &mut egui::Ui, t: &theme::Theme, names: &[String], pick: &mut Option<Pick>) {
    ui.set_width(240.0);
    ui.spacing_mut().item_spacing.y = 1.0;
    if w::menu_item(ui, t, Some(ph::FLOPPY_DISK), tr("Save template as"), "", false).clicked() {
        *pick = Some(Pick::Save);
    }
    if w::menu_item(
        ui,
        t,
        Some(ph::ARROW_COUNTER_CLOCKWISE),
        tr("Reset to default"),
        "",
        false,
    )
    .tip(tr("This drawing and new ones go back to the standard style"))
    .clicked()
    {
        *pick = Some(Pick::Reset);
    }
    if !names.is_empty() {
        w::menu_rule(ui, t);
    }
    for n in names {
        let resp = w::menu_item_trailing(ui, t, None, n, "", false, 28.0);
        let bin = Rect::from_center_size(resp.rect.right_center() - vec2(16.0, 0.0), vec2(24.0, 24.0));
        let b = ui.interact(bin, resp.id.with("del"), egui::Sense::click());
        let near = crate::motion::hover_if(&resp, resp.hovered() || b.hovered());
        if near > 0.0 {
            ui.painter().text(
                bin.center(),
                egui::Align2::CENTER_CENTER,
                ph::TRASH,
                theme::regular(14.0),
                crate::motion::with_alpha(
                    crate::motion::lerp_color(t.text3, t.neg, crate::motion::hover(&b)),
                    near,
                ),
            );
        }
        if b.tip(tr("Delete")).clicked() {
            *pick = Some(Pick::Delete(n.clone()));
        } else if resp.clicked() {
            *pick = Some(Pick::Apply(n.clone()));
        }
    }
}

/// A drawing's background (issue #109): its opacity, 0 for none. A
/// pitchfork's old switch follows it (off at 0).
fn background_slider(ui: &mut egui::Ui, t: &theme::Theme, tool: Tool, style: &mut DrawStyle) {
    let usual = crate::chart::draw::usual_shade(tool);
    let mut pct = if tool == Tool::Pitchfork && !style.background {
        0
    } else {
        style.shade.unwrap_or(usual) as i32
    };
    if w::slider(ui, t, &mut pct, 0..=100, "%").changed() {
        let pct = pct.clamp(0, 100) as u8;
        style.shade = (pct != usual).then_some(pct);
        if tool == Tool::Pitchfork {
            style.background = pct > 0;
        }
    }
}

/// The levels under the bar: each one on or off, its value and colour,
/// remove it; add a level by its value; back to the standard ones. A
/// pitchfork's has its background switch too.
fn fib_levels_panel(ctx: &egui::Context, t: &theme::Theme, at: Pos2, tool: Tool, style: &mut DrawStyle) {
    let mut levels = style.fib_levels(tool);
    let standard = style.standard_levels(tool);
    // Time zones count bars: whole numbers.
    let (step, decimals) = if tool == Tool::FibTimeZone { (1.0, 0) } else { (0.01, 3) };
    let before = levels.clone();
    let new_key = egui::Id::new("fib-level-new");
    let mut typed: String = ctx.data(|m| m.get_temp(new_key)).unwrap_or_default();
    egui::Area::new(egui::Id::new("fib-levels"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(t.popup())
                .stroke(Stroke::new(1.0, t.edge()))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(10))
                .shadow(ui.visuals().popup_shadow)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                    let mut remove = None;
                    // As tall as the window allows below the bar, so the
                    // standard set shows whole on most screens.
                    let room = (ctx.content_rect().bottom() - at.y - 110.0).max(140.0);
                    egui::ScrollArea::vertical()
                        .max_height(room)
                        .auto_shrink([true, true])
                        .show(ui, |ui| {
                            for (i, l) in levels.iter_mut().enumerate() {
                                ui.push_id(i, |ui| {
                                    ui.horizontal(|ui| {
                                        w::checkbox(ui, &mut l.on, "");
                                        w::number(
                                            ui,
                                            ui.id().with("value"),
                                            &mut l.value,
                                            step,
                                            -100.0,
                                            1000.0,
                                            decimals,
                                        );
                                        color_button(ui, t, &mut l.color);
                                        if w::tool_button(ui, t, ph::X, tr("Remove"), false, 26.0).clicked() {
                                            remove = Some(i);
                                        }
                                    });
                                });
                            }
                        });
                    if let Some(i) = remove {
                        levels.remove(i);
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let field = ui.add(w::field(&mut typed).hint_text(tr("Add level")).desired_width(110.0));
                        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let add = w::tool_button(ui, t, ph::PLUS, tr("Add level"), false, 26.0).clicked();
                        if (enter || add)
                            && let Some(value) = parse_level(&typed)
                        {
                            let color = if matches!(tool, Tool::Pitchfork | Tool::FibTimeZone) {
                                style.color
                            } else {
                                Rgba::hex(FIB_LEVELS[levels.len() % FIB_LEVELS.len()].1)
                            };
                            levels.push(FibLevel { value, color, on: true });
                            levels.sort_by(|a, b| a.value.total_cmp(&b.value));
                            typed.clear();
                        }
                    });
                    if matches!(tool, Tool::Pitchfork | Tool::FibRetracement | Tool::FibExtension) {
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(tr("Background")).color(t.text2));
                            ui.add_space(4.0);
                            background_slider(ui, t, tool, style);
                        });
                    }
                    ui.add_space(2.0);
                    if w::text_link(ui, t, tr("Reset levels")).clicked() {
                        levels = standard.clone();
                    }
                });
        });
    ctx.data_mut(|m| m.insert_temp(new_key, typed));
    if levels != before {
        // The standard set is stored as none, so it follows the defaults.
        style.levels = (levels != standard || DrawStyle::keeps_levels(tool)).then_some(levels);
    }
}

/// A typed level: "1.272", or "1,272" where a comma is the decimal mark.
fn parse_level(s: &str) -> Option<f64> {
    s.trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite())
}

impl App {
    /// Where the bar goes (its top centre): over the top of the chart,
    /// unless the favourite drawings toolbar is there; then below, above
    /// or beside that, whichever fits first.
    fn drawing_bar_anchor(&self, ctx: &egui::Context) -> Pos2 {
        let usual = self.chart_ui.main_rect.center_top() + vec2(0.0, 44.0);
        let fav = self.favbar.at.bar;
        if !fav.is_positive() {
            return usual;
        }
        // Its size as last drawn (a guess before then).
        let size = ctx
            .memory(|m| m.area_rect(egui::Id::new("drawing-bar")))
            .map_or(vec2(420.0, 42.0), |r| r.size());
        let rect = |top_centre: Pos2| Rect::from_min_size(top_centre - vec2(size.x / 2.0, 0.0), size);
        const GAP: f32 = 8.0;
        let clear = fav.expand(GAP / 2.0);
        let room = self.grid_rect;
        let x = usual.x;
        [
            usual,
            Pos2::new(x, fav.bottom() + GAP),
            Pos2::new(x, fav.top() - GAP - size.y),
            Pos2::new(fav.right() + GAP + size.x / 2.0, usual.y),
            Pos2::new(fav.left() - GAP - size.x / 2.0, usual.y),
        ]
        .into_iter()
        .find(|&p| {
            let r = rect(p);
            room.contains_rect(r) && !r.intersects(clear)
        })
        .unwrap_or(usual)
    }
}

#[cfg(test)]
mod tests {
    use crate::chart::draw::{DrawStyle, Tool};
    use crate::dialogs::TemplateKind;
    use crate::drive::Driver;
    use crate::i18n::tr;
    use crate::icons::ph;
    use egui::{Event, Key, Modifiers, Pos2};

    /// The width and style buttons step through their values, and back
    /// on a right-click.
    #[test]
    fn width_and_style_buttons_cycle() {
        use opentern_series::study::LineStyle;
        let mut d = Driver::new("drawing-cycle");
        d.pick(Tool::TrendLine);
        d.click(d.at(0.3, 0.6));
        d.click(d.at(0.6, 0.4));
        d.key(Key::Escape, Modifiers::NONE);
        let id = d.app.chart.drawings.last().expect("drawn").id;
        d.app.chart_ui.draw.selected = Some(id);
        d.frame(vec![]);
        let width = d.text_rect("2px").expect("the width button");
        d.click(width.center());
        assert_eq!(style(&d, id).width, 3);
        let at = d.text_rect("3px").expect("shows 3px").center();
        d.click(at);
        let at = d.text_rect("4px").expect("shows 4px").center();
        d.click(at);
        assert_eq!(style(&d, id).width, 1, "wraps round");
        let at = d.text_rect("1px").expect("shows 1px").center();
        d.right_click(at);
        assert_eq!(style(&d, id).width, 4, "back");
        // The style button sits just after it.
        let width = d.text_rect("4px").expect("shows 4px");
        let line = Pos2::new(width.right() + 4.0 + 19.0, width.center().y);
        d.click(line);
        assert_eq!(style(&d, id).line, LineStyle::Dashed);
        d.click(line);
        assert_eq!(style(&d, id).line, LineStyle::Dotted);
        d.click(line);
        assert_eq!(style(&d, id).line, LineStyle::Solid);
        d.right_click(line);
        assert_eq!(style(&d, id).line, LineStyle::Dotted);
    }

    fn open_templates(d: &mut Driver) {
        let at = d
            .labelled_rects()
            .into_iter()
            .find(|(s, _, _)| s == ph::PALETTE)
            .map(|(_, r, _)| r.center())
            .expect("the Template button");
        d.click(at);
    }

    fn style(d: &Driver, id: u64) -> DrawStyle {
        d.app.chart.drawings.iter().find(|x| x.id == id).unwrap().style.clone()
    }

    /// Two styles saved for one Fib, applied back by name, kept across a
    /// restart; Reset to default brings back the standard style, also for
    /// new drawings.
    #[test]
    fn drawing_templates_save_apply_and_reset() {
        let mut d = Driver::new("drawing-templates");
        d.pick(Tool::FibRetracement);
        d.click(d.at(0.3, 0.3));
        d.click(d.at(0.6, 0.7));
        d.key(Key::Escape, Modifiers::NONE);
        let id = d.app.chart.drawings.last().expect("drawn").id;
        d.app.chart_ui.draw.selected = Some(id);
        let mut swing = style(&d, id);
        swing.width = 3;
        swing.levels = Some(
            crate::chart::draw::FibLevel::standard(Tool::FibRetracement)
                .into_iter()
                .filter(|l| [0.382, 0.5, 0.618].contains(&l.value))
                .collect(),
        );
        let s = swing.clone();
        d.app.edit_drawing(id, |x| x.style = s);
        d.frame(vec![]);

        open_templates(&mut d);
        let save = d.text_rect(tr("Save template as")).expect("Save template as").center();
        d.click(save);
        assert!(d.app.modal.is_some(), "asks for a name");
        d.frame(vec![]);
        d.frame(vec![Event::Text("Swing".into())]);
        d.key(Key::Enter, Modifiers::NONE);
        assert!(d.app.modal.is_none(), "saved");
        assert_eq!(
            d.app.drawing_template(Tool::FibRetracement, "Swing").map(|t| t.style),
            Some(swing.clone())
        );
        // Not offered to the extension.
        assert!(d.app.drawing_template(Tool::FibExtension, "Swing").is_none());

        // Something else, then the template by name.
        d.app.edit_drawing(id, |x| x.style.width = 1);
        d.app.chart_ui.draw.selected = Some(id);
        d.frame(vec![]);
        open_templates(&mut d);
        let item = d.text_rect("Swing").expect("listed").center();
        d.click(item);
        assert_eq!(style(&d, id), swing);

        // The star, then Reset to default: this one and new ones are standard.
        d.app.save_drawing_default(Tool::FibRetracement, &swing);
        open_templates(&mut d);
        let reset = d.text_rect(tr("Reset to default")).expect("Reset to default").center();
        d.click(reset);
        assert_eq!(style(&d, id), DrawStyle::for_tool(Tool::FibRetracement));
        assert!(!d.app.draw_styles.contains_key(&Tool::FibRetracement));
        assert!(d.app.store.templates("drawing").is_empty());

        // Named templates outlive a restart.
        let dir = d.dir.clone();
        d.app.on_exit_for_tests();
        std::mem::forget(d);
        let d = Driver::open(dir);
        assert_eq!(
            d.app.drawing_template(Tool::FibRetracement, "Swing").map(|t| t.style),
            Some(swing)
        );
        assert!(!d.app.draw_styles.contains_key(&Tool::FibRetracement));
    }

    /// Shift+Enter starts a new line in a callout's text, Enter is done with
    /// it, and Wrap text keeps it to a width (issue #160).
    #[test]
    fn a_callouts_text_takes_new_lines_and_wraps() {
        let mut d = Driver::new("drawing-text-lines");
        d.pick(Tool::Callout);
        d.click(d.at(0.3, 0.3));
        d.click(d.at(0.5, 0.6));
        d.frame(vec![]);
        let get = |d: &Driver| d.app.chart.drawings.last().unwrap().clone();
        let id = get(&d).id;
        d.app.chart_ui.draw.select(Some(id));
        d.frame(vec![]);
        d.frame(vec![]);
        // The bar's box (the bubble on the chart says "Text" too).
        let field = d
            .text_rects(tr("Text"))
            .into_iter()
            .min_by(|a, b| a.top().total_cmp(&b.top()))
            .expect("the text's box");
        d.click(field.center());
        d.frame(vec![Event::Text("First".into())]);
        d.key(Key::Enter, Modifiers::SHIFT);
        d.frame(vec![Event::Text("second".into())]);
        d.frame(vec![]);
        assert_eq!(get(&d).text, "First\nsecond");
        d.key(Key::Enter, Modifiers::NONE);
        d.frame(vec![]);
        assert_eq!(get(&d).text, "First\nsecond", "Enter adds nothing");
        assert!(d.ctx.memory(|m| m.focused().is_none()), "and lets go of the box");
        let wrap = d.text_rect(ph::ARROW_U_DOWN_LEFT).expect("Wrap text").center();
        d.click(wrap);
        d.frame(vec![]);
        assert!(get(&d).style.wrap.is_some());
        d.click(wrap);
        d.frame(vec![]);
        assert_eq!(get(&d).style.wrap, None);
        assert_eq!(d.app.panics, 0);
    }

    /// A template keeps the text typed on a drawing when "Keep text" is
    /// ticked (off by default), for every tool; one without text (or from
    /// before text was kept) leaves the drawing's own.
    #[test]
    fn drawing_templates_keep_the_text() {
        use crate::chart::draw::DrawingTemplate;
        let mut d = Driver::new("drawing-template-text");
        d.pick(Tool::TrendLine);
        d.click(d.at(0.3, 0.3));
        d.click(d.at(0.6, 0.7));
        d.key(Key::Escape, Modifiers::NONE);
        let id = d.app.chart.drawings.last().expect("drawn").id;
        let text = |d: &Driver| d.app.chart.drawings.iter().find(|x| x.id == id).unwrap().text.clone();
        d.app.chart_ui.draw.selected = Some(id);
        // Saved before it has any text, then with some, through the menu.
        d.app
            .save_template(TemplateKind::Drawing(Tool::TrendLine), "Plain", true, None);
        d.app.edit_drawing(id, |x| {
            x.text = "Support".into();
            x.style.width = 4;
        });
        let save_as = |d: &mut Driver, name: &str, keep: bool| {
            d.frame(vec![]);
            open_templates(d);
            let save = d.text_rect(tr("Save template as")).expect("Save template as").center();
            d.click(save);
            d.frame(vec![]);
            d.frame(vec![Event::Text(name.into())]);
            if keep {
                let r = d.text_rect(tr("Keep text")).expect("Keep text offered").center();
                d.click(r);
            }
            let ok = d.text_rect(tr("Save")).expect("Save").center();
            d.click(ok);
            assert!(d.app.modal.is_none(), "saved");
        };
        // Left as it is, the box keeps only the look.
        save_as(&mut d, "Look", false);
        let look = d.app.drawing_template(Tool::TrendLine, "Look").unwrap();
        assert_eq!((look.style.width, look.text.as_str()), (4, ""));
        save_as(&mut d, "Named", true);
        // Not offered for a drawing without text.
        d.app.edit_drawing(id, |x| x.text.clear());
        d.frame(vec![]);
        open_templates(&mut d);
        let save = d.text_rect(tr("Save template as")).expect("Save template as").center();
        d.click(save);
        d.frame(vec![]);
        assert!(d.text_rect(tr("Keep text")).is_none());
        d.key(Key::Escape, Modifiers::NONE);
        d.frame(vec![]);

        // Applied by a click: the look and the text come back.
        d.app.edit_drawing(id, |x| {
            x.text = "Other".into();
            x.style.width = 1;
        });
        d.app.chart_ui.draw.selected = Some(id);
        d.frame(vec![]);
        open_templates(&mut d);
        let item = d.text_rect("Named").expect("listed").center();
        d.click(item);
        assert_eq!(text(&d), "Support");
        assert_eq!(style(&d, id).width, 4);
        // The one without text changes the look only.
        let plain = d.app.drawing_template(Tool::TrendLine, "Plain").unwrap();
        d.app.edit_drawing(id, |x| plain.apply(x));
        assert_eq!(text(&d), "Support", "its own text stays");
        assert_eq!(style(&d, id).width, DrawStyle::for_tool(Tool::TrendLine).width);

        // Every tool's look and text make the round trip, and a template
        // saved as a bare style (before text was kept) still reads.
        let mut any = d.app.chart.drawings.last().unwrap().clone();
        for tool in Tool::ALL {
            any.tool = tool;
            any.style = DrawStyle::for_tool(tool);
            any.text = "Note".into();
            let t = DrawingTemplate::of(&any, true);
            let json = serde_json::to_string(&t).unwrap();
            assert_eq!(serde_json::from_str::<DrawingTemplate>(&json).unwrap(), t, "{tool:?}");
            let old = serde_json::to_string(&any.style).unwrap();
            let old: DrawingTemplate = serde_json::from_str(&old).unwrap();
            assert_eq!((old.style, old.text.as_str()), (any.style.clone(), ""), "{tool:?}");
        }
    }

    /// Each newer tool is placed with its clicks (the highlighter by a
    /// drag), and its bar shows when it's selected.
    #[test]
    fn newer_tools_place_with_their_clicks() {
        let mut d = Driver::new("drawing-newer");
        for tool in [
            Tool::RegressionTrend,
            Tool::FlatTopBottom,
            Tool::FibTimeZone,
            Tool::Abcd,
            Tool::HeadShoulders,
            Tool::ElliottImpulse,
            Tool::ElliottCorrection,
            Tool::ElliottTriangle,
            Tool::Xabcd,
            Tool::Callout,
            Tool::PriceLabel,
        ] {
            let before = d.app.chart.drawings.len();
            d.pick(tool);
            let n = tool.points();
            for k in 0..n {
                let fx = 0.15 + 0.7 * k as f32 / n.max(2) as f32;
                let fy = if k % 2 == 0 { 0.65 } else { 0.35 };
                d.click(d.at(fx, fy));
            }
            d.key(Key::Escape, Modifiers::NONE);
            assert_eq!(d.app.chart.drawings.len(), before + 1, "{tool:?} placed");
            let last = d.app.chart.drawings.last().unwrap().clone();
            assert_eq!((last.tool, last.pts.len()), (tool, n), "{tool:?}");
            d.app.chart_ui.draw.selected = Some(last.id);
            d.frame(vec![]);
            assert!(d.text_rect(tr(tool.name())).is_some(), "{tool:?}'s bar");
            d.key(Key::Escape, Modifiers::NONE);
        }
        d.pick(Tool::Highlighter);
        d.drag(d.at(0.2, 0.5), d.at(0.6, 0.4));
        let hl = d.app.chart.drawings.last().unwrap();
        assert_eq!(hl.tool, Tool::Highlighter);
        assert!(hl.pts.len() >= 3, "{}", hl.pts.len());
    }

    /// Moving a Long position by its body shows its entry across the chart
    /// and on the price scale; letting go takes both away. Dragging one of
    /// its points doesn't (the crosshair marks that point already).
    #[test]
    fn dragging_a_position_shows_its_entry_on_the_scale() {
        let mut d = Driver::new("position-drag-entry");
        d.pick(Tool::LongPosition);
        d.click(d.at(0.4, 0.5));
        d.key(Key::Escape, Modifiers::NONE);
        let id = d.app.chart.drawings.last().expect("placed").id;
        let decimals = d.app.chart.precision();
        let entry = |d: &Driver| d.app.chart.drawings.iter().find(|x| x.id == id).unwrap().pts[0].p;
        let shown = |d: &mut Driver, p: f64| {
            let text = crate::format::price(p, decimals);
            d.texts().contains(&text)
        };
        let before = entry(&d);
        // The pointer away, so the crosshair's own scale tag isn't the entry.
        d.move_to(d.at(0.95, 0.05));
        assert!(!shown(&mut d, before), "no entry tag before the drag");
        // Press on the body (inside its target zone), move, and look mid-drag.
        let from = d.at(0.4, 0.5) + egui::vec2(12.0, -6.0);
        d.move_to(from);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        d.frame(vec![button(from, true)]);
        let mut at = from;
        for _ in 0..8 {
            at += egui::vec2(0.0, 6.0);
            d.frame(vec![Event::PointerMoved(at)]);
        }
        assert_eq!(d.app.chart_ui.draw.dragging_body(), Some(id), "dragging it");
        let now = entry(&d);
        assert!(now < before, "dragged down: {now} vs {before}");
        assert!(shown(&mut d, now), "its entry on the scale while dragged");
        // Let go: the tag goes.
        d.frame(vec![button(at, false)]);
        d.frame(vec![]);
        assert_eq!(d.app.chart_ui.draw.dragging_body(), None);
        let after = entry(&d);
        assert!(!shown(&mut d, after), "gone once let go");
    }

    /// The `position:drag` still only looks moved: its entry is on the
    /// scale, yet the chart pans as usual, and the first press lets it go.
    #[test]
    fn a_held_position_for_a_still_is_only_a_look() {
        let mut d = Driver::new("position-still-hold");
        d.pick(Tool::LongPosition);
        d.click(d.at(0.4, 0.5));
        d.key(Key::Escape, Modifiers::NONE);
        let id = d.app.chart.drawings.last().expect("placed").id;
        let entry = crate::format::price(
            d.app.chart.drawings.iter().find(|x| x.id == id).unwrap().pts[0].p,
            d.app.chart.precision(),
        );
        d.move_to(d.at(0.95, 0.05));
        d.app.chart_ui.draw.hold_for_still(id);
        d.frame(vec![]);
        assert!(d.texts().contains(&entry), "its entry on the scale");
        assert!(!d.app.chart_ui.draw.busy(), "no drag under way");
        // A drag on an empty spot pans the chart and lets the still go.
        let right = d.app.chart.view.right;
        d.drag(d.at(0.3, 0.92), d.at(0.1, 0.92));
        assert!(d.app.chart.view.right > right, "the chart panned");
        assert_eq!(d.app.chart_ui.draw.dragging_body(), None);
        d.move_to(d.at(0.95, 0.05));
        assert!(!d.texts().contains(&entry), "its entry gone from the scale");
    }

    /// Dragging a position's entry point moves it without the body drag's
    /// entry line: the crosshair already marks the point being dragged.
    #[test]
    fn dragging_a_positions_point_is_not_a_body_drag() {
        let mut d = Driver::new("position-drag-point");
        d.pick(Tool::LongPosition);
        let at = d.at(0.4, 0.5);
        d.click(at);
        d.key(Key::Escape, Modifiers::NONE);
        let id = d.app.chart.drawings.last().expect("placed").id;
        let entry = |d: &Driver| d.app.chart.drawings.iter().find(|x| x.id == id).unwrap().pts[0].p;
        let before = entry(&d);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        // Press on the entry's handle (where the click put it) and pull down.
        d.move_to(at);
        d.frame(vec![button(at, true)]);
        let mut p = at;
        for _ in 0..8 {
            p += egui::vec2(0.0, 6.0);
            d.frame(vec![Event::PointerMoved(p)]);
        }
        assert!(entry(&d) < before, "the entry moved: {} vs {before}", entry(&d));
        assert_eq!(d.app.chart_ui.draw.dragging_body(), None, "a point, not the body");
        d.frame(vec![button(p, false)]);
    }

    /// A panel left open closes with the selection: selecting the drawing
    /// again shows its bar with every panel shut.
    #[test]
    fn drawing_panels_close_when_the_drawing_is_deselected() {
        let mut d = Driver::new("drawing-panels-close");
        d.pick(Tool::LongPosition);
        d.click(d.at(0.5, 0.5));
        d.key(Key::Escape, Modifiers::NONE);
        let id = d.app.chart.drawings.last().expect("placed").id;
        let open = |d: &Driver, key: &str| d.ctx.data(|m| m.get_temp::<u64>(egui::Id::new(key))) == Some(id);
        d.app.chart_ui.draw.select(Some(id));
        d.frame(vec![]);
        for key in ["fib-levels-open", "drawing-text-open", "drawing-coords-open"] {
            d.ctx.data_mut(|m| m.insert_temp(egui::Id::new(key), id));
        }
        d.frame(vec![]);
        assert!(d.text_rect(tr("Take profit")).is_some(), "the prices panel is open");
        // Deselected, then selected again.
        d.app.chart_ui.draw.select(None);
        d.frame(vec![]);
        d.app.chart_ui.draw.select(Some(id));
        d.frame(vec![]);
        for key in ["fib-levels-open", "drawing-text-open", "drawing-coords-open"] {
            assert!(!open(&d, key), "{key} closed");
        }
        assert!(d.text_rect(tr("Take profit")).is_none(), "the prices panel stays shut");
        assert!(d.text_rect(tr(Tool::LongPosition.name())).is_some(), "the bar shows");
    }

    /// The Visibility panel's quick pick keeps a drawing to the chart's
    /// interval; on another one it isn't drawn, can't be picked, and the
    /// bar lets go of it.
    #[test]
    fn a_drawing_shows_only_on_the_intervals_picked() {
        use opentern_core::Timeframe;
        let mut d = Driver::new("drawing-visibility");
        d.pick(Tool::Rectangle);
        d.click(d.at(0.35, 0.35));
        d.click(d.at(0.65, 0.65));
        d.key(Key::Escape, Modifiers::NONE);
        let id = d.app.chart.drawings.last().expect("placed").id;
        let tf = d.app.chart.tf;
        d.app.chart_ui.draw.select(Some(id));
        d.frame(vec![]);
        d.ctx
            .data_mut(|m| m.insert_temp(egui::Id::new("drawing-visibility-open"), id));
        d.ctx
            .data_mut(|m| m.insert_temp(egui::Id::new("drawing-visibility-tf"), tf));
        d.frame(vec![]);
        assert!(d.text_rect(tr("All")).is_some(), "the panel is open");
        let only = d
            .text_rect(&format!("Only {}", tf.label()))
            .expect("Only this interval");
        d.click(only.center());
        d.frame(vec![]);
        let v = d.app.chart.drawings.last().unwrap().visible_on.clone();
        assert_eq!(v, Some(crate::chart::draw::Visibility::only(tf)));
        assert_eq!(
            d.app.chart_ui.draw.selected,
            Some(id),
            "still there on its own interval"
        );
        // Twice the interval: not drawn, not picked, let go of.
        let other = Timeframe::new(tf.count * 2, tf.unit);
        d.app.set_interval(other);
        d.wait(|a| a.chart.tf == other && !a.chart.bars.is_empty());
        d.frame(vec![]);
        assert_eq!(d.app.chart_ui.draw.selected, None);
        // A box over the whole pane picks it while it shows everywhere,
        // and not while it's kept to its interval.
        let boxed = |d: &mut Driver| {
            d.key(Key::Escape, Modifiers::NONE);
            d.mods = Modifiers::COMMAND;
            d.drag(d.at(0.05, 0.2), d.at(0.99, 0.99));
            d.mods = Modifiers::NONE;
            d.app.chart_ui.draw.all_selected()
        };
        let set = |d: &mut Driver, v| d.app.edit_drawing(id, |x| x.visible_on = v);
        set(&mut d, None);
        assert_eq!(boxed(&mut d), [id], "on screen here");
        set(&mut d, v);
        assert!(boxed(&mut d).is_empty(), "not picked on another interval");
        d.app.set_interval(tf);
        d.wait(|a| a.chart.tf == tf && !a.chart.bars.is_empty());
        d.frame(vec![]);
        assert_eq!(boxed(&mut d), [id], "back on its interval");
        assert_eq!(d.app.panics, 0);
    }

    /// The Elliott correction and triangle: a start without a label, then
    /// their waves, lettered like the impulse's degree (1-5, then A-B-C).
    #[test]
    fn elliott_corrections_and_triangles_are_lettered() {
        let clicks = [(0.2, 0.3), (0.3, 0.6), (0.4, 0.4), (0.5, 0.55), (0.6, 0.45), (0.7, 0.5)];
        for (tool, names) in [
            (Tool::ElliottCorrection, &["A", "B", "C"][..]),
            (Tool::ElliottTriangle, &["A", "B", "C", "D", "E"][..]),
        ] {
            // A workspace each: Windows can't remove the last one while
            // its database is still open, so it would carry its drawing.
            let mut d = Driver::new(&format!("drawing-{tool:?}"));
            d.pick(tool);
            let used = &clicks[..=names.len()];
            for &(x, y) in used {
                d.click(d.at(x, y));
            }
            d.key(Key::Escape, Modifiers::NONE);
            assert_eq!(d.app.chart.drawings.len(), 1, "{tool:?}: its clicks place it");
            // Only the letters where the pattern is: the rest of the screen
            // has its own ("C" in the legend, "A" on the scale), and those
            // come and go between frames.
            let mut area = egui::Rect::NOTHING;
            for &(x, y) in used {
                area.extend_with(d.at(x, y));
            }
            let area = area.expand(40.0);
            let t = d.all_texts();
            for s in names {
                let n = t.iter().filter(|(x, r)| x == s && area.contains(r.center())).count();
                assert_eq!(n, 1, "{tool:?}: {s}");
            }
        }
    }

    /// XABCD: five clicks; its points lettered and each leg's ratio shown
    /// (AB/XA, BC/AB, CD/BC and AD/XA).
    #[test]
    fn an_xabcd_pattern_shows_its_ratios() {
        let mut d = Driver::new("drawing-xabcd");
        d.pick(Tool::Xabcd);
        for (x, y) in [(0.2, 0.7), (0.35, 0.3), (0.5, 0.5), (0.65, 0.4), (0.8, 0.6)] {
            d.click(d.at(x, y));
        }
        d.key(Key::Escape, Modifiers::NONE);
        assert_eq!(d.app.chart.drawings.len(), 1, "five clicks place it");
        let q = &d.app.chart.drawings[0].pts;
        let r = |a: usize, b: usize, c: usize| format!("{:.3}", ((q[c].p - q[b].p) / (q[b].p - q[a].p)).abs());
        let want = [r(0, 1, 2), r(1, 2, 3), r(2, 3, 4), r(0, 1, 4)];
        let t = d.texts();
        for s in ["X", "A", "B", "C", "D"].iter().map(|s| s.to_string()).chain(want) {
            assert!(t.contains(&s), "{s} in {t:?}");
        }
    }

    /// A pitchfork's bar picks its style; its Levels panel turns levels on
    /// and sets its bands' opacity.
    #[test]
    fn pitchfork_style_and_levels_from_its_bar() {
        use crate::chart::draw::Fork;
        let mut d = Driver::new("drawing-fork");
        d.pick(Tool::Pitchfork);
        d.click(d.at(0.2, 0.6));
        d.click(d.at(0.4, 0.3));
        d.click(d.at(0.5, 0.6));
        d.key(Key::Escape, Modifiers::NONE);
        let id = d.app.chart.drawings.last().unwrap().id;
        d.app.chart_ui.draw.selected = Some(id);
        d.frame(vec![]);
        let combo = d.text_rect(tr("Original")).expect("the style menu").center();
        d.click(combo);
        let schiff = d
            .labelled_rects()
            .into_iter()
            .filter(|(s, _, _)| s == tr("Schiff"))
            .map(|(_, r, _)| r.center())
            .next_back()
            .expect("Schiff listed");
        d.click(schiff);
        assert_eq!(style(&d, id).fork, Fork::Schiff);
        let levels = d
            .labelled_rects()
            .into_iter()
            .find(|(s, _, _)| s == ph::LIST_NUMBERS)
            .map(|(_, r, _)| r.center())
            .expect("the Levels button");
        d.click(levels);
        // Shaded from the start, as TradingView's; 0% turns it off.
        assert!(style(&d, id).background);
        let pct = d.text_rect("18%").expect("the opacity");
        let w = d.ctx.global_style().spacing.slider_width;
        let handle = egui::pos2(pct.left() - 6.0 - w + 0.18 * w + 4.0, pct.center().y);
        d.drag(handle, handle - egui::vec2(w, 0.0));
        assert!(!style(&d, id).background);
    }

    /// Issue #109: a Fib's Levels panel sets its background's opacity;
    /// 0 paints no bands.
    #[test]
    fn a_fibs_background_turns_off() {
        let mut d = Driver::new("drawing-fib-background");
        d.pick(Tool::FibRetracement);
        d.click(d.at(0.3, 0.3));
        d.click(d.at(0.6, 0.7));
        d.key(Key::Escape, Modifiers::NONE);
        let id = d.app.chart.drawings.last().unwrap().id;
        d.app.chart_ui.draw.selected = Some(id);
        d.frame(vec![]);
        let levels = d
            .labelled_rects()
            .into_iter()
            .find(|(s, _, _)| s == ph::LIST_NUMBERS)
            .map(|(_, r, _)| r.center())
            .expect("the Levels button");
        d.click(levels);
        assert_eq!(style(&d, id).shade, None, "shaded from the start");
        assert!(d.text_rect(tr("Background")).is_some());
        // The slider sits left of its value: dragged past its left end.
        let pct = d.text_rect("12%").expect("the opacity");
        let w = d.ctx.global_style().spacing.slider_width;
        let handle = egui::pos2(pct.left() - 6.0 - w + 0.12 * w + 4.0, pct.center().y);
        d.drag(handle, handle - egui::vec2(w, 0.0));
        assert_eq!(style(&d, id).shade, Some(0));
        assert_eq!(style(&d, id).shade(Tool::FibRetracement), 0.0);
        assert_eq!(d.app.panics, 0);
    }

    /// Issue #25: a horizontal line's price typed into its bar; a trend
    /// line's points typed into its Coordinates panel, times moving to
    /// their bar's open.
    #[test]
    fn prices_and_times_typed_in() {
        let mut d = Driver::new("drawing-coords");
        d.pick(Tool::HorizontalLine);
        d.click(d.at(0.5, 0.5));
        d.key(Key::Escape, Modifiers::NONE);
        let id = d.app.chart.drawings.last().expect("drawn").id;
        d.app.chart_ui.draw.selected = Some(id);
        d.frame(vec![]);
        let dec = d.app.chart.precision();
        let p = d.app.chart.drawings.last().unwrap().pts[0].p;
        let field = d
            .text_rect(&format!("{p:.dec$}"))
            .expect("the price in the bar")
            .center();
        assert!(
            !d.labelled_rects().iter().any(|(s, _, _)| s == ph::CROSSHAIR),
            "a horizontal line has only its price"
        );
        let typed = (p * 1.1 * 100.0).round() / 100.0;
        type_into(&mut d, field, &format!("{typed}"));
        assert_eq!(d.app.chart.drawings.last().unwrap().pts[0].p, typed);
        d.key(Key::Escape, Modifiers::NONE);
        d.key(Key::Escape, Modifiers::NONE);

        d.pick(Tool::TrendLine);
        d.click(d.at(0.3, 0.6));
        d.click(d.at(0.6, 0.4));
        d.key(Key::Escape, Modifiers::NONE);
        let line = d.app.chart.drawings.last().unwrap().clone();
        assert_eq!(line.tool, Tool::TrendLine);
        d.app.chart_ui.draw.selected = Some(line.id);
        d.frame(vec![]);
        let button = d
            .labelled_rects()
            .into_iter()
            .find(|(s, _, _)| s == ph::CROSSHAIR)
            .map(|(_, r, _)| r.center())
            .expect("the Coordinates button");
        d.click(button);
        assert!(d.text_rect(tr("Date and time")).is_some(), "the panel opened");
        // The second point: a new price, then a bar's date and time.
        let p1 = line.pts[1].p;
        let field = d.text_rects(&format!("{p1:.dec$}")).last().expect("its price").center();
        let typed = (p1 * 0.9 * 100.0).round() / 100.0;
        type_into(&mut d, field, &format!("{typed}"));
        let tz = d.app.chart.tz.clone();
        let shown = |ms: i64| jiff::Timestamp::from_millisecond(ms).unwrap().to_zoned(tz.clone());
        let was = shown(line.pts[1].t);
        let bars = &d.app.chart.bars;
        let target = bars[bars.len() / 3].time;
        let to = shown(target);
        let day = d.text_rects(&was.date().to_string()).last().expect("its date").center();
        type_into(&mut d, day, &to.date().to_string());
        let clock = d
            .text_rects(&was.time().strftime("%H:%M").to_string())
            .last()
            .map(|r| r.center());
        if let Some(clock) = clock {
            type_into(&mut d, clock, &to.time().strftime("%H:%M").to_string());
        }
        d.key(Key::Tab, Modifiers::NONE);
        let now = d.app.chart.drawings.iter().find(|x| x.id == line.id).unwrap().clone();
        assert_eq!(now.pts[1].p, typed);
        assert_eq!(now.pts[1].t, target, "{} → {}", was, to);
        assert_eq!(now.pts[0], line.pts[0], "the first point stays");
    }

    /// Clicks into a field, selects what's there and types over it.
    fn type_into(d: &mut Driver, at: Pos2, text: &str) {
        d.click(at);
        d.key(Key::A, Modifiers::COMMAND);
        d.frame(vec![Event::Text(text.into())]);
        d.frame(vec![]);
    }
}
