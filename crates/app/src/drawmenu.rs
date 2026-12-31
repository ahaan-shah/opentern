//! What's done to the selected drawings as one: cut, copy, paste and
//! duplicate (`chart/clip.rs` says where they land), and their right-click
//! menu, on the chart and in the Object tree (issue #182).

use crate::app::App;
use crate::chart::clip::Clip;
use crate::chart::draw::{Drawing, Geo, Shows};
use crate::chart::groups::{self, Order};
use crate::chart::paint::XMap;
use crate::i18n::{tr, trf};
use crate::icons::ph;
use crate::keys::Action;
use crate::widgets as w;
use egui::{Event, Key, Pos2, Ui};

const fn key(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") { mac } else { other }
}

/// The system's own keys: they come as events, so they can't be changed.
pub(crate) const CUT: &str = key("Cmd X", "Ctrl X");
pub(crate) const COPY: &str = key("Cmd C", "Ctrl C");
pub(crate) const PASTE: &str = key("Cmd V", "Ctrl V");

/// The drawings' menu, open.
#[derive(Clone, Copy)]
pub(crate) struct DrawingMenu {
    chart: u64,
    pos: Pos2,
    /// Opened inside a shape: the chart's own menu is offered too, with the
    /// price there (`App::chart_menu`).
    behind: Option<Option<f64>>,
}

/// Follows Ctrl+V. egui sends the clipboard's text and swallows the key's
/// press; with no text there (an image, nothing) it sends nothing at all,
/// and only the V's release tells (as in the agent panel).
#[derive(Default)]
pub(crate) struct PasteKeys {
    v_down: bool,
    /// When text was last pasted, until the V is let go.
    pasted: Option<f64>,
    /// This frame's text came from a V still held: once is enough.
    held: bool,
    /// When Ctrl (Cmd) was last down.
    command: Option<f64>,
}

impl PasteKeys {
    /// Every frame, whoever has the keyboard. Whether Ctrl+V was pressed
    /// with no text on the clipboard.
    pub(crate) fn follow(&mut self, ctx: &egui::Context) -> bool {
        ctx.input(|i| {
            self.held = false;
            if i.modifiers.command {
                self.command = Some(i.time);
            }
            let mut empty = false;
            for e in &i.events {
                match e {
                    Event::Paste(_) => {
                        // (Keys repeat after half a second or so.)
                        self.held = self.pasted.is_some_and(|t| i.time - t < 0.8);
                        self.pasted = Some(i.time);
                    }
                    Event::Key {
                        key: Key::V,
                        pressed,
                        modifiers,
                        ..
                    } => {
                        if *pressed {
                            self.v_down = true;
                        } else if !std::mem::take(&mut self.v_down) && self.pasted.take().is_none() {
                            empty |= modifiers.command || self.command.is_some_and(|t| i.time - t < 0.5);
                        }
                    }
                    _ => {}
                }
            }
            empty
        })
    }
}

impl App {
    /// The chart as it was last drawn, to place drawings by. None until its
    /// bars are in.
    fn drawn(&self) -> Option<Geo<'_>> {
        let c = &self.chart;
        let (symbol, tf, y) = self.chart_ui.main_y.as_ref()?;
        let rect = self.chart_ui.main_rect;
        if *symbol != c.symbol.id || *tf != c.tf || c.bars.is_empty() || !rect.is_positive() {
            return None;
        }
        let x = XMap {
            right: rect.right(),
            right_index: c.view.right,
            bar_w: c.view.bar_w,
        };
        Some(crate::chart::drawing_ui::geo(c, x, *y, rect))
    }

    fn selected_clip(&self) -> Option<Clip> {
        // (Not one being placed or dragged.)
        if self.chart_ui.draw.busy() {
            return None;
        }
        let ids = self.chart_ui.draw.all_selected();
        Clip::of(&self.chart.drawings, &ids, &self.chart.symbol.id, &self.drawn()?)
    }

    /// Copies the selected drawings, for any chart. Whether there were any.
    pub(crate) fn copy_drawings(&mut self, ctx: &egui::Context) -> bool {
        let Some(clip) = self.selected_clip() else { return false };
        // On the system's clipboard as text: what's copied anywhere after
        // this takes its place there, so Ctrl+V knows which came last.
        ctx.copy_text(clip.text.clone());
        self.clip = Some(clip);
        true
    }

    pub(crate) fn cut_drawings(&mut self, ctx: &egui::Context) {
        if self.copy_drawings(ctx) {
            self.delete_selected_drawing();
        }
    }

    /// Whether drawings can be placed on the chart: its bars are in.
    pub(crate) fn can_place(&self) -> bool {
        self.drawn().is_some()
    }

    pub(crate) fn can_paste(&self) -> bool {
        self.clip.is_some() && !self.chart_ui.draw.busy() && self.can_place()
    }

    pub(crate) fn paste_drawings(&mut self) {
        if self.can_paste()
            && let Some(clip) = self.clip.take()
        {
            self.add_copies(&clip);
            self.clip = Some(clip);
        }
    }

    /// A second one of the selected drawings, beside them. What was copied
    /// stays copied.
    pub(crate) fn duplicate_selected(&mut self) {
        if let Some(clip) = self.selected_clip() {
            self.add_copies(&clip);
        }
    }

    /// Puts copies in front of the chart's drawings and selects them: one undo.
    fn add_copies(&mut self, clip: &Clip) {
        let Some(g) = self.drawn() else { return };
        let c = &self.chart;
        // Not the number of a drawing that's gone but still has an alert:
        // the alert would take to following the new one.
        let own = self.alerts.list.iter().filter(|(a, _)| a.symbol == c.symbol.id);
        let watched = own.flat_map(|(a, _)| a.conditions()).filter_map(|x| match x {
            opentern_engine::alerts::Condition::Line { drawing, .. } => *drawing,
            _ => None,
        });
        let id = watched.map(|d| d + 1).fold(c.next_drawing_id(), u64::max);
        let new = clip.place(&c.drawings, &c.symbol.id, c.tf, c.symbol.tick_size, &g, id);
        let ids: Vec<u64> = new.iter().map(|d| d.id).collect();
        let Some(&front) = ids.last() else { return };
        self.chart.push_undo();
        self.last_style_edit = None;
        self.chart.drawings.extend(new);
        self.chart.drawings_changed += 1;
        self.chart_ui.draw.select_with(front, ids);
        // With every drawing hidden it would look like nothing happened.
        self.layout.hide_drawings = false;
    }

    /// Whether Ctrl+C, X and V are the chart's: it's in sight, and neither
    /// the Editor nor the agent's chat had the last click.
    fn clipboard_is_the_charts(&self, ctx: &egui::Context) -> bool {
        self.chart_in_sight(ctx)
            && !(self.editor.home && self.tab_shows(crate::shell::Tab::Editor))
            && !(self.claude.typing_home && self.widget_shows(crate::shell::Widget::Claude))
    }

    pub(crate) fn copy_key(&mut self, ctx: &egui::Context, cut: bool) {
        // Text marked in a label is what's copied then.
        let marked = ctx.plugin::<egui::text_selection::LabelSelectionState>();
        if marked.lock().has_selection() || !self.clipboard_is_the_charts(ctx) {
            return;
        }
        self.drawing_menu = None;
        if cut {
            self.cut_drawings(ctx);
        } else {
            self.copy_drawings(ctx);
        }
    }

    /// Ctrl+V: `text` is what the system's clipboard had, if it had any.
    /// Text copied since the drawings isn't for the chart.
    pub(crate) fn paste_key(&mut self, ctx: &egui::Context, text: Option<&str>) {
        let ours = |c: &Clip| text.is_none_or(|t| c.is(t) && !self.paste_keys.held);
        if self.clip.as_ref().is_some_and(ours) && self.clipboard_is_the_charts(ctx) {
            self.drawing_menu = None;
            self.paste_drawings();
        }
    }

    /// The menu on these drawings (with the rest of their group), or on
    /// everything selected when they're part of it.
    pub(crate) fn open_drawing_menu(&mut self, ids: &[u64], pos: Pos2, behind: Option<Option<f64>>) {
        let du = &mut self.chart_ui.draw;
        if !ids.iter().all(|id| du.is_selected(*id))
            && let Some(&first) = ids.first()
        {
            du.select_with(first, groups::with_groups(&self.chart.drawings, ids));
        }
        self.drawing_menu = Some(DrawingMenu {
            chart: self.chart.id,
            pos,
            behind,
        });
    }

    fn lock_selected(&mut self, on: bool) {
        let ids = self.chart_ui.draw.all_selected();
        self.chart.push_undo();
        self.last_style_edit = None;
        for d in self.chart.drawings.iter_mut().filter(|d| ids.contains(&d.id)) {
            d.locked = on;
        }
        self.chart.drawings_changed += 1;
    }

    /// The selected drawings' right-click menu.
    pub(crate) fn drawing_menu(&mut self, ctx: &egui::Context) {
        let Some(menu) = self.drawing_menu else { return };
        let ids = self.chart_ui.draw.all_selected();
        let list = &self.chart.drawings;
        let picked: Vec<&Drawing> = list.iter().filter(|d| ids.contains(&d.id)).collect();
        if menu.chart != self.chart.id || picked.is_empty() {
            self.drawing_menu = None;
            return;
        }
        enum Pick {
            Cut,
            Copy,
            Paste,
            Duplicate,
            Show(Shows),
            Order(Order),
            Lock(bool),
            Group,
            Ungroup(u64),
            Alert(u64),
            Delete,
            Chart,
        }
        let t = self.t();
        let tf = self.chart.tf;
        // (Nothing to go by until the bars are in.)
        let ready = self.can_place();
        let can_paste = self.can_paste();
        let duplicate = self.keys.label(Action::Duplicate);
        let here = tf.label();
        let shows: Vec<(Shows, String, String)> = Shows::ALL
            .into_iter()
            .map(|s| {
                let name = match s {
                    Shows::Only => trf!("Only {here}"),
                    Shows::Below => trf!("{here} and below"),
                    Shows::Above => trf!("{here} and above"),
                    Shows::All => tr(s.name()).to_string(),
                };
                (s, name, self.keys.label(Action::Show(s)))
            })
            .collect();
        // The choice they all have, if it's one.
        let shown = Shows::of(&picked[0].visible_on, tf)
            .filter(|s| picked.iter().all(|d| Shows::of(&d.visible_on, tf) == Some(*s)));
        // An order that changes nothing (at the front already) is dimmed.
        let orders: Vec<(Order, &str, bool)> = [
            (Order::Front, ph::ARROW_LINE_UP),
            (Order::Forward, ph::ARROW_UP),
            (Order::Backward, ph::ARROW_DOWN),
            (Order::Back, ph::ARROW_LINE_DOWN),
        ]
        .into_iter()
        .map(|(o, icon)| {
            let mut to = list.clone();
            groups::reorder(&mut to, &ids, o);
            (o, icon, to.iter().map(|d| d.id).ne(list.iter().map(|d| d.id)))
        })
        .collect();
        let locked = picked.iter().all(|d| d.locked);
        let group = groups::whole_group(list, &ids);
        let several = picked.len() > 1;
        let alert = (!several)
            .then(|| crate::alerts::line_condition(picked[0], opentern_engine::alerts::Op::Crossing))
            .flatten()
            .map(|_| picked[0].id);

        let mut pick = None;
        let mut nested: Vec<egui::Rect> = Vec::new();
        // A menu popup, as an indicator's (`App::study_menu`), for its
        // nested menus.
        let area = egui::Popup::new(
            egui::Id::new("drawing-menu"),
            ctx.clone(),
            menu.pos + egui::vec2(2.0, 2.0),
            egui::LayerId::background(),
        )
        .kind(egui::PopupKind::Menu)
        .open(true)
        .align(egui::RectAlign::BOTTOM_START)
        .gap(0.0)
        .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
        .frame(egui::Frame::NONE)
        .show(|ui| {
            card(ui, &t, |ui| {
                let wide = |ui: &Ui, rows: &[(&str, &str)], least: f32| {
                    rows.iter()
                        .map(|(label, hint)| w::menu_row_width(ui, true, label, hint, 0.0))
                        .fold(least, f32::max)
                };
                let rows = [
                    (tr("Cut"), CUT),
                    (tr("Copy"), COPY),
                    (tr("Paste"), PASTE),
                    (tr("Duplicate"), &duplicate),
                    (tr("Visibility"), "    "),
                    (tr("Visual order"), "    "),
                    (tr("Group"), ""),
                    (tr("Ungroup"), ""),
                    (tr("Lock"), ""),
                    (tr("Unlock"), ""),
                    (tr("Add alert"), ""),
                    (tr("Delete"), "Del"),
                    (tr("Chart menu"), ""),
                ];
                ui.set_width(wide(ui, &rows, 200.0));
                let mut row = |ui: &mut Ui, icon, label, hint: &str, on, p| {
                    if w::menu_row(ui, &t, Some(icon), label, hint, false, on).clicked() {
                        pick = Some(p);
                    }
                };
                row(ui, ph::SCISSORS, tr("Cut"), CUT, ready, Pick::Cut);
                row(ui, ph::COPY, tr("Copy"), COPY, ready, Pick::Copy);
                row(ui, ph::CLIPBOARD_TEXT, tr("Paste"), PASTE, can_paste, Pick::Paste);
                let name = tr("Duplicate");
                row(ui, ph::COPY_SIMPLE, name, &duplicate, ready, Pick::Duplicate);
                w::menu_rule(ui, &t);
                let rows: Vec<(&str, &str)> = shows.iter().map(|s| (s.1.as_str(), s.2.as_str())).collect();
                let width = wide(ui, &rows, 150.0);
                let show = w::submenu(ui, &t, Some(ph::EYE), tr("Visibility"), width, |ui| {
                    let mut to = None;
                    for (s, name, hint) in &shows {
                        if w::menu_item(ui, &t, None, name, hint, shown == Some(*s)).clicked() {
                            to = Some(Pick::Show(*s));
                        }
                    }
                    nested.push(ui.min_rect().expand(8.0));
                    to
                });
                let rows: Vec<(&str, &str)> = orders.iter().map(|o| (tr(o.0.name()), "")).collect();
                let width = wide(ui, &rows, 150.0);
                let order = w::submenu(ui, &t, Some(ph::STACK), tr("Visual order"), width, |ui| {
                    let mut to = None;
                    for (o, icon, moves) in &orders {
                        if w::menu_row(ui, &t, Some(icon), tr(o.name()), "", false, *moves).clicked() {
                            to = Some(Pick::Order(*o));
                        }
                    }
                    nested.push(ui.min_rect().expand(8.0));
                    to
                });
                let mut row = |ui: &mut Ui, icon, label, p| {
                    if w::menu_item(ui, &t, Some(icon), label, "", false).clicked() {
                        pick = Some(p);
                    }
                };
                if let Some(g) = &group {
                    row(ui, ph::FOLDER_SIMPLE_MINUS, tr("Ungroup"), Pick::Ungroup(g.id));
                } else if several {
                    row(ui, ph::FOLDER_SIMPLE_PLUS, tr("Group"), Pick::Group);
                }
                if locked {
                    row(ui, ph::LOCK_SIMPLE_OPEN, tr("Unlock"), Pick::Lock(false));
                } else {
                    row(ui, ph::LOCK_SIMPLE, tr("Lock"), Pick::Lock(true));
                }
                if let Some(id) = alert {
                    row(ui, ph::ALARM, tr("Add alert"), Pick::Alert(id));
                }
                w::menu_rule(ui, &t);
                if w::menu_danger_key(ui, &t, Some(ph::TRASH), tr("Delete"), "Del").clicked() {
                    pick = Some(Pick::Delete);
                }
                if menu.behind.is_some() {
                    w::menu_rule(ui, &t);
                    if w::menu_item(ui, &t, Some(ph::CHART_LINE), tr("Chart menu"), "", false).clicked() {
                        pick = Some(Pick::Chart);
                    }
                }
                pick = pick.take().or(show.flatten()).or(order.flatten());
            });
        });
        let Some(pick) = pick else {
            let at = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
            let on_menu = |p: Pos2| {
                area.as_ref().is_some_and(|a| a.response.rect.contains(p)) || nested.iter().any(|r| r.contains(p))
            };
            if at.is_some_and(|p| !on_menu(p)) || ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.drawing_menu = None;
            }
            return;
        };
        self.drawing_menu = None;
        match pick {
            Pick::Cut => self.cut_drawings(ctx),
            Pick::Copy => {
                self.copy_drawings(ctx);
            }
            Pick::Paste => self.paste_drawings(),
            Pick::Duplicate => self.duplicate_selected(),
            Pick::Show(s) => self.show_selected_on(s),
            Pick::Order(o) => self.order_selected(o),
            Pick::Lock(on) => self.lock_selected(on),
            Pick::Group => self.group_selected(),
            Pick::Ungroup(g) => self.ungroup(g),
            Pick::Alert(id) => self.open_alert_on(id),
            Pick::Delete => self.delete_selected_drawing(),
            Pick::Chart => self.chart_menu = Some((menu.chart, menu.pos, menu.behind.flatten())),
        }
    }

    /// Screenshots (`still_clip`): the menu on what's selected, the chart's
    /// menu once it's copied, or it pasted on another symbol.
    pub(crate) fn still_clip_step(&mut self) {
        let Some(spec) = self.still_clip.clone() else { return };
        let ctx = self.egui_ctx.clone();
        // Once the window has its size and the scale rests.
        if ctx.input(|i| i.time) < 2.0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        let at = self.chart_ui.main_rect.center() - egui::vec2(120.0, 150.0);
        let there = spec.strip_prefix("paste:");
        if there.is_some_and(|s| s == self.chart.symbol.id) && self.clip.is_some() {
            if self.can_paste() {
                self.still_clip = None;
                self.paste_drawings();
            }
            return;
        }
        let ids = self.chart_ui.draw.all_selected();
        // (The drawing's own menu has nothing to paste yet.)
        let copies = there.is_some() || spec == "chart";
        if ids.is_empty() || !self.can_place() || copies && !self.copy_drawings(&ctx) {
            return;
        }
        if let Some(symbol) = there {
            self.open_symbol(opentern_core::Symbol::bare(symbol));
            return;
        }
        self.still_clip = None;
        match spec.as_str() {
            "chart" => self.chart_menu = Some((self.chart.id, at, self.chart.last_price())),
            "inside" => {
                let d = self.chart.drawings.iter().find(|d| d.id == ids[0]);
                let mid = d
                    .zip(self.drawn())
                    .map(|(d, g)| g.pos(d.pts[0]).lerp(g.pos(d.pts[1]), 0.4));
                self.open_drawing_menu(&ids, mid.unwrap_or(at), Some(self.chart.last_price()));
            }
            _ => self.open_drawing_menu(&ids, at, None),
        }
    }
}

/// The chart menus' card: the dialogs' look, smaller.
fn card(ui: &mut Ui, t: &crate::theme::Theme, rows: impl FnOnce(&mut Ui)) {
    let border = crate::dialogs::border_stroke(t);
    egui::Frame::new()
        .fill(t.popup())
        .stroke(border)
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::same(6))
        .shadow(egui::Shadow {
            offset: [0, 10],
            blur: 28,
            spread: 0,
            color: t.shadow(),
        })
        .show(ui, |ui| {
            let slots = crate::dialogs::sheen_slots(ui);
            ui.spacing_mut().item_spacing.y = 1.0;
            rows(ui);
            let inside = ui.min_rect().expand(6.0);
            crate::dialogs::sheen(ui, t, &slots[..slots.len() - 1], inside, 11);
            ui.painter().set(
                slots[slots.len() - 1],
                egui::Shape::Rect(egui::epaint::RectShape::new(
                    inside.expand(border.width),
                    egui::CornerRadius::same(12),
                    egui::Color32::TRANSPARENT,
                    border,
                    egui::StrokeKind::Inside,
                )),
            );
        });
}
