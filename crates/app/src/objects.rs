//! The Object tree (everything on the chart: indicators and drawings, with
//! show/hide, lock and remove) and the Data window (values under the
//! crosshair).

use crate::app::App;
use crate::chart::groups;
use crate::format;
use crate::i18n::{tr, trc};
use crate::icons::ph;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use egui::{CornerRadius, Sense, Ui, pos2, vec2};
use opentern_series::study::{Display, Format, InputSurface};

impl App {
    /// The Object tree widget: the tree or the Data window, on a switch
    /// as the Calendar's views, so a long tree never pushes the values away.
    pub(crate) fn objects_widget(&mut self, ui: &mut Ui, t: &Theme) {
        use crate::side::ObjTab;
        let options = [(ObjTab::Tree, tr("Object tree")), (ObjTab::Data, tr("Data window"))];
        crate::widgets::segmented_within(ui, t, &mut self.side.obj_tab, &options, ui.available_width());
        ui.add_space(8.0);
        egui::ScrollArea::vertical()
            .id_salt("objects")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0;
                match self.side.obj_tab {
                    ObjTab::Tree => self.object_tree(ui, t),
                    ObjTab::Data => self.data_window(ui, t),
                }
            });
    }

    /// Everything on the chart: indicators, then drawings front to back
    /// (the top one is in front), groups as folders. Drawings and groups
    /// are dragged to a new place in the order, into a group or out of it.
    fn object_tree(&mut self, ui: &mut Ui, t: &Theme) {
        // The chart's name, and the button that groups the selected drawings.
        let picked = self.chart_ui.draw.all_selected();
        let can_group = picked.len() >= 2 && groups::whole_group(&self.chart.drawings, &picked).is_none();
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
        let button = egui::Rect::from_center_size(pos2(head.right() - 14.0, head.center().y), vec2(28.0, 28.0));
        let group_clicked = ui
            .put(button, |ui: &mut Ui| {
                ui.add_enabled_ui(can_group, |ui| {
                    crate::widgets::tool_button(
                        ui,
                        t,
                        ph::FOLDER_SIMPLE_PLUS,
                        tr("Group selected drawings"),
                        false,
                        28.0,
                    )
                })
                .inner
            })
            .clicked();
        let name = format!("{} · {}", self.chart.symbol.ticker(), self.chart.tf.label());
        let font = theme::medium(13.0);
        let shown = format::elide_to(ui.painter(), &name, &font, button.left() - head.left() - 12.0);
        ui.painter().text(
            pos2(head.left() + 4.0, head.center().y),
            egui::Align2::LEFT_CENTER,
            shown,
            font,
            t.text2,
        );
        ui.add_space(4.0);
        if group_clicked {
            self.group_selected();
        }
        if self.chart.studies.is_empty() && self.chart.drawings.is_empty() {
            crate::widgets::empty_state(ui, t, ph::STACK, tr("Nothing on the chart yet"));
        }
        let mut remove_study = None;
        let mut settings = None;
        // Titles name a linked source's study, so they need the chart.
        let titles: Vec<String> = self
            .chart
            .studies
            .iter()
            .map(|s| self.chart.study_title_at(s, InputSurface::Other))
            .collect();
        for (k, s) in self.chart.studies.iter_mut().enumerate() {
            let eye = if s.visible { ph::EYE } else { ph::EYE_SLASH };
            let (pick, _) = object_row(
                ui,
                t,
                ("study", s.uid),
                Look {
                    icon: ph::FUNCTION,
                    name: &titles[k],
                    selected: false,
                    dim: !s.visible,
                    indent: 0.0,
                    caret: None,
                    drag: false,
                },
                [
                    (eye, tr("Show or hide"), !s.visible),
                    (ph::GEAR_SIX, tr("Settings"), false),
                    (ph::X, tr("Remove"), false),
                ],
            );
            match pick {
                Some(Pick::Button(0)) => s.visible = !s.visible,
                Some(Pick::Button(1)) => settings = Some(s.uid),
                Some(Pick::Button(_)) => remove_study = Some(s.uid),
                _ => {}
            }
        }
        if let Some(uid) = remove_study {
            self.chart.remove_study(uid);
        }
        if let Some(uid) = settings {
            self.chart_actions(vec![crate::chart::ui::Action::StudySettings(uid)]);
        }
        self.drawing_rows(ui, t);
    }

    /// The drawings' rows, front to back, and what's done on them.
    fn drawing_rows(&mut self, ui: &mut Ui, t: &Theme) {
        let tf = self.chart.tf;
        let ctrl = ui.input(|i| i.modifiers.command);
        let shift = ui.input(|i| i.modifiers.shift);
        let open_key = |g: u64| egui::Id::new(("object-group-open", g));
        let rename_key = egui::Id::new("object-group-rename");
        let mut renaming: Option<(u64, String, bool)> = ui.data(|m| m.get_temp(rename_key));
        let mut act: Vec<Act> = Vec::new();
        let mut rows: Vec<Row> = Vec::new();
        // The row being dragged, and whether it was let go this frame.
        let mut drag: Option<(Src, bool)> = None;
        // ↑ ↓ select the drawing (or the whole group) on the next row.
        // Rows are keyed (is a group's row, group or drawing id).
        let area = ui.available_rect_before_wrap().intersect(ui.clip_rect());
        let (mut keys, nav) = crate::listnav::List::<(bool, u64)>::begin(
            ui,
            egui::Id::new("object-tree-keys"),
            area,
            crate::listnav::Claim::default(),
        );
        if let Some((header, id)) = nav.moved {
            let ids = if header {
                groups::members(&self.chart.drawings, id)
            } else {
                vec![id]
            };
            act.push(Act::Select(ids, false));
        }
        let list = &self.chart.drawings;
        let mut k = list.len();
        while k > 0 {
            k -= 1;
            let d = &list[k];
            if let Some(tag) = &d.group {
                // A group: its folder row, then its drawings (front first).
                let block: Vec<&crate::chart::draw::Drawing> = list[..=k]
                    .iter()
                    .rev()
                    .take_while(|x| x.group.as_ref().is_some_and(|g| g.id == tag.id))
                    .collect();
                k -= block.len() - 1;
                let open = ui.data(|m| m.get_temp::<bool>(open_key(tag.id))).unwrap_or(true);
                let hidden = block.iter().all(|x| x.hidden);
                let locked = block.iter().all(|x| x.locked);
                let selected = block.iter().all(|x| self.chart_ui.draw.is_selected(x.id));
                let front = block[0].id;
                if let Some((g, text, focused)) = renaming.as_mut().filter(|r| r.0 == tag.id) {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
                    // The caret and folder stay where they were; the name is typed in place.
                    let p = ui.painter();
                    let turn = crate::motion::glide(ui.ctx(), open_key(tag.id), open);
                    crate::widgets::caret(p, pos2(r.left() + 10.0, r.center().y), turn, 12.0, t.text3);
                    p.text(
                        pos2(r.left() + 34.0, r.center().y),
                        egui::Align2::CENTER_CENTER,
                        ph::FOLDER_SIMPLE,
                        theme::regular(14.0),
                        t.text3,
                    );
                    let edit = ui.put(
                        egui::Rect::from_min_max(
                            pos2(r.left() + 44.0, r.top() + 3.0),
                            pos2(r.right() - 4.0, r.bottom() - 3.0),
                        ),
                        egui::TextEdit::singleline(text)
                            .font(theme::medium(13.0))
                            .margin(vec2(8.0, 6.0)),
                    );
                    if !*focused {
                        edit.request_focus();
                        *focused = true;
                    }
                    let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                    if edit.lost_focus() {
                        let name = text.trim().to_string();
                        if !esc && !name.is_empty() {
                            act.push(Act::Rename(*g, name));
                        }
                        act.push(Act::RenameDone);
                    }
                    rows.push(Row {
                        group: Some(tag.id),
                        header: true,
                        id: front,
                        rect: r,
                    });
                } else {
                    let eye = if hidden { ph::EYE_SLASH } else { ph::EYE };
                    let lock = if locked { ph::LOCK_SIMPLE } else { ph::LOCK_SIMPLE_OPEN };
                    let (pick, resp) = object_row(
                        ui,
                        t,
                        ("group", tag.id),
                        Look {
                            icon: ph::FOLDER_SIMPLE,
                            name: &tag.name,
                            selected,
                            dim: hidden,
                            indent: 0.0,
                            caret: Some(crate::motion::glide(ui.ctx(), open_key(tag.id), open)),
                            drag: true,
                        },
                        [
                            (eye, tr("Show or hide"), hidden),
                            (lock, tr("Lock"), locked),
                            (ph::X, tr("Remove"), false),
                        ],
                    );
                    let ids: Vec<u64> = block.iter().map(|x| x.id).collect();
                    match pick {
                        Some(Pick::Button(0)) => act.push(Act::Hide(ids, !hidden)),
                        Some(Pick::Button(1)) => act.push(Act::Lock(ids, !locked)),
                        Some(Pick::Button(_)) => act.push(Act::Remove(ids)),
                        Some(Pick::Caret) => {
                            ui.data_mut(|m| {
                                m.insert_temp(open_key(tag.id), !open);
                            });
                        }
                        Some(Pick::Double) => renaming = Some((tag.id, tag.name.clone(), false)),
                        Some(Pick::Row) => act.push(Act::Select(ids, ctrl)),
                        None => {
                            if let Some(p) = right_clicked(&resp) {
                                act.push(Act::Menu(ids, p));
                            }
                        }
                    }
                    if resp.dragged() || resp.drag_stopped() {
                        drag = Some((Src::Group(tag.id), resp.drag_stopped()));
                    }
                    rows.push(Row {
                        group: Some(tag.id),
                        header: true,
                        id: front,
                        rect: resp.rect,
                    });
                }
                if let Some(inside) = crate::widgets::drawer(ui, open_key(tag.id), open) {
                    for x in &block {
                        drawing_row(
                            ui,
                            t,
                            x,
                            tf,
                            18.0,
                            &self.chart_ui.draw,
                            (ctrl, shift),
                            &mut act,
                            &mut rows,
                            &mut drag,
                        );
                    }
                    inside.end(ui);
                }
                continue;
            }
            drawing_row(
                ui,
                t,
                d,
                tf,
                0.0,
                &self.chart_ui.draw,
                (ctrl, shift),
                &mut act,
                &mut rows,
                &mut drag,
            );
        }
        for r in &rows {
            let key = match (r.header, r.group) {
                (true, Some(g)) => (true, g),
                _ => (false, r.id),
            };
            let picked = if key.0 {
                groups::members(list, key.1)
                    .iter()
                    .all(|x| self.chart_ui.draw.is_selected(*x))
            } else {
                self.chart_ui.draw.is_selected(r.id)
            };
            keys.row(ui, t, key, r.rect, picked);
        }
        keys.end(ui);
        // Drag and drop: a line where it would go.
        if let Some((src, released)) = drag
            && let Some(p) = ui.ctx().pointer_latest_pos()
        {
            let open = |g: u64| ui.data(|m| m.get_temp::<bool>(open_key(g))).unwrap_or(true);
            if let Some(to) = drop_target(&rows, p.y, matches!(src, Src::Group(_)), open) {
                let left = ui.min_rect().left() + to.indent;
                ui.painter().hline(
                    egui::Rangef::new(left + 4.0, ui.min_rect().right() - 4.0),
                    to.y,
                    egui::Stroke::new(2.0, t.accent),
                );
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                if released {
                    act.push(Act::Drop(src, to.into, to.above));
                }
            }
        }
        // Renaming carries on next frame unless it's done.
        let done = act.iter().any(|a| matches!(a, Act::RenameDone));
        ui.data_mut(|m| match renaming.filter(|_| !done) {
            Some(r) => {
                m.insert_temp(rename_key, r);
            }
            None => {
                m.remove_temp::<(u64, String, bool)>(rename_key);
            }
        });
        for a in act {
            let a = match a {
                Act::Range(to) => {
                    let order: Vec<u64> = rows.iter().filter(|r| !r.header).map(|r| r.id).collect();
                    Act::Select(range(&order, self.chart_ui.draw.selected, to), false)
                }
                a => a,
            };
            self.tree_act(a);
        }
    }

    fn tree_act(&mut self, a: Act) {
        if let Act::Menu(ids, at) = a {
            self.open_drawing_menu(&ids, at, None);
            return;
        }
        let c = &mut self.chart;
        match a {
            Act::Hide(ids, on) => {
                for d in c.drawings.iter_mut().filter(|d| ids.contains(&d.id)) {
                    d.hidden = on;
                }
                c.drawings_changed += 1;
            }
            Act::Lock(ids, on) => {
                for d in c.drawings.iter_mut().filter(|d| ids.contains(&d.id)) {
                    d.locked = on;
                }
                c.drawings_changed += 1;
            }
            Act::Remove(ids) => {
                c.push_undo();
                c.drawings.retain(|d| !ids.contains(&d.id));
                c.drawings_changed += 1;
                let du = &mut self.chart_ui.draw;
                let keep: Vec<u64> = du.all_selected().into_iter().filter(|x| !ids.contains(x)).collect();
                du.select(None);
                for x in keep {
                    du.toggle(x);
                }
            }
            Act::Select(ids, add) => {
                let du = &mut self.chart_ui.draw;
                if add {
                    // Ctrl: in or out of the selection (a group all at once).
                    let all_in = ids.iter().all(|x| du.is_selected(*x));
                    for x in ids {
                        if du.is_selected(x) == all_in {
                            du.toggle(x);
                        }
                    }
                } else if let Some(&first) = ids.first() {
                    du.select_with(first, ids);
                }
            }
            Act::Rename(g, name) => {
                c.push_undo();
                groups::rename(&mut c.drawings, g, &name);
                c.drawings_changed += 1;
            }
            Act::RenameDone | Act::Range(_) | Act::Menu(..) => {}
            Act::Drop(src, into, above) => {
                let mut list = c.drawings.clone();
                let ids = match src {
                    Src::Drawing(id) => {
                        let tag = into.and_then(|g| list.iter().find_map(|d| d.group.clone().filter(|t| t.id == g)));
                        if let Some(d) = list.iter_mut().find(|d| d.id == id) {
                            d.group = tag;
                        }
                        vec![id]
                    }
                    Src::Group(g) => groups::members(&list, g),
                };
                groups::place(&mut list, &ids, above);
                if list != c.drawings {
                    c.push_undo();
                    c.drawings = list;
                    c.drawings_changed += 1;
                }
            }
        }
    }

    fn data_window(&self, ui: &mut Ui, t: &Theme) {
        let c = &self.chart;
        let Some(i) = self.chart_ui.hover_index.filter(|i| *i < c.bars.len()) else {
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(tr("Move the pointer over the chart.")).color(t.text3));
            });
            return;
        };
        let b = c.bars[i];
        let prec = c.precision();
        // The name at the left, the value at the right, in one quiet row.
        let row = |ui: &mut Ui, k: &str, v: String| {
            let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
            let p = ui.painter();
            let font = theme::regular(12.5);
            let value = p.text(
                r.right_center() - egui::vec2(4.0, 0.0),
                egui::Align2::RIGHT_CENTER,
                v,
                font.clone(),
                t.text,
            );
            let name = format::elide_to(p, k, &font, value.left() - r.left() - 12.0);
            let shortened = name != k;
            p.text(
                r.left_center() + egui::vec2(4.0, 0.0),
                egui::Align2::LEFT_CENTER,
                name,
                font,
                t.text2,
            );
            if shortened {
                resp.tip(k);
            }
        };
        row(ui, tr("Date"), format::crosshair_time(b.time, c.tf, &c.tz));
        row(ui, trc("price", "Open"), format::price(b.open, prec));
        row(ui, trc("price", "High"), format::price(b.high, prec));
        row(ui, trc("price", "Low"), format::price(b.low, prec));
        row(ui, trc("price", "Close"), format::price(b.close, prec));
        if i > 0 {
            let p = c.bars[i - 1].close;
            row(
                ui,
                tr("Change"),
                format!(
                    "{} ({})",
                    format::price(b.close - p, prec),
                    format::signed_pct((b.close / p - 1.0) * 100.0)
                ),
            );
        }
        row(ui, tr("Volume"), format::compact_for(b.volume, &c.symbol));
        for s in &c.studies {
            let shown = |pi: usize| {
                s.shown(c.tf) && !s.meta().plots[pi].style.colors_only() && s.plot_shown(pi, Display::DATA_WINDOW)
            };
            if !(0..s.meta().plots.len()).any(shown) {
                continue;
            }
            ui.add_space(8.0);
            let title = c.study_title_at(s, InputSurface::DataWindow);
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                ui.add(egui::Label::new(egui::RichText::new(&title).font(theme::medium(12.5))).truncate())
                    .tip(&title);
            });
            for (pi, spec) in s.meta().plots.iter().enumerate() {
                if !shown(pi) {
                    continue;
                }
                let v = s
                    .plot_source(pi, i, c.bars.len())
                    .and_then(|src| s.inst.out.plots[pi].get(src).copied())
                    .unwrap_or(f64::NAN);
                let text = match s.inst.plot_spec(pi).format(s.meta().format) {
                    Format::Price => format::price(v, prec),
                    Format::Fixed(d) => format::price(v, d as usize),
                    Format::Percent(d) => format::plot_percent(v, d as usize),
                    Format::Volume => format::compact_for(v, &c.symbol),
                };
                row(ui, crate::i18n::of_study(s.meta(), spec.title), text);
            }
        }
    }
}

/// What's done in the tree, once its rows are drawn.
enum Act {
    Hide(Vec<u64>, bool),
    Lock(Vec<u64>, bool),
    Remove(Vec<u64>),
    /// Rows picked; with Ctrl, added to the selection or taken out.
    Select(Vec<u64>, bool),
    /// Shift+click: every drawing from the one picked first to this one.
    Range(u64),
    Rename(u64, String),
    RenameDone,
    /// Right-clicked, at this place: their menu.
    Menu(Vec<u64>, egui::Pos2),
    /// Dropped into a group (or none), just in front of a drawing (or at
    /// the very back).
    Drop(Src, Option<u64>, Option<u64>),
}

/// Shift+click's pick: the rows from `anchor` (the one picked before,
/// listed first so it stays the anchor) to `to`, in the tree's order; just
/// `to` with no anchor in sight.
fn range(order: &[u64], anchor: Option<u64>, to: u64) -> Vec<u64> {
    let at = |id| order.iter().position(|&x| x == id);
    match (anchor.and_then(at), at(to)) {
        (Some(a), Some(b)) => {
            let (lo, hi) = (a.min(b), a.max(b));
            let mut ids = vec![order[a]];
            ids.extend(order[lo..=hi].iter().copied().filter(|&x| x != order[a]));
            ids
        }
        _ => vec![to],
    }
}

/// What's being dragged in the tree.
#[derive(Clone, Copy)]
enum Src {
    Drawing(u64),
    Group(u64),
}

/// A drawing's or a group's row, for drag and drop: its group, whether
/// it's the group's own row, and the drawing it stands for (a group's
/// front one).
struct Row {
    group: Option<u64>,
    header: bool,
    id: u64,
    rect: egui::Rect,
}

/// Where a dragged row would go: into a group (or none), in front of a
/// drawing (or at the very back), and where the line shows.
#[derive(Debug, PartialEq)]
struct Drop {
    into: Option<u64>,
    above: Option<u64>,
    y: f32,
    indent: f32,
}

/// Where a row let go at `y` lands. On a group's row, a drawing goes into
/// it, at its top; between a group's drawings, in it; anywhere else, in no
/// group. A group lands only between groups and drawings, never in one.
fn drop_target(rows: &[Row], y: f32, group: bool, open: impl Fn(u64) -> bool) -> Option<Drop> {
    let last = rows.last()?;
    if !group
        && let Some(h) = rows.iter().find(|r| {
            r.header && r.rect.top() + r.rect.height() * 0.25 < y && y < r.rect.bottom() - r.rect.height() * 0.25
        })
    {
        return Some(Drop {
            into: h.group,
            above: Some(h.id),
            y: h.rect.bottom(),
            indent: 18.0,
        });
    }
    let k = rows.iter().filter(|r| r.rect.center().y < y).count();
    let line = |k: usize| rows.get(k).map_or(last.rect.bottom() + 1.0, |r| r.rect.top() - 1.0);
    // The group whose drawings the gap is among.
    let inside = match (k.checked_sub(1).map(|i| &rows[i]), rows.get(k)) {
        (Some(prev), Some(next)) if !next.header && next.group.is_some() => {
            let g = next.group;
            ((prev.header && prev.group == g && open(g.unwrap_or(0))) || (!prev.header && prev.group == g))
                .then_some(g)
                .flatten()
        }
        _ => None,
    };
    match inside {
        Some(g) if !group => Some(Drop {
            into: Some(g),
            above: Some(rows[k].id),
            y: line(k),
            indent: 18.0,
        }),
        Some(g) => {
            // A group goes in front of the group it was dropped in.
            let h = rows.iter().position(|r| r.header && r.group == Some(g))?;
            Some(Drop {
                into: None,
                above: Some(rows[h].id),
                y: line(h),
                indent: 0.0,
            })
        }
        None => Some(Drop {
            into: None,
            above: rows.get(k).map(|r| r.id),
            y: line(k),
            indent: 0.0,
        }),
    }
}

/// One drawing's row in the tree.
#[allow(clippy::too_many_arguments)]
fn drawing_row(
    ui: &mut Ui,
    t: &Theme,
    d: &crate::chart::draw::Drawing,
    tf: opentern_core::Timeframe,
    indent: f32,
    du: &crate::chart::drawing_ui::DrawUi,
    (ctrl, shift): (bool, bool),
    act: &mut Vec<Act>,
    rows: &mut Vec<Row>,
    drag: &mut Option<(Src, bool)>,
) {
    let eye = if d.hidden { ph::EYE_SLASH } else { ph::EYE };
    let lock = if d.locked {
        ph::LOCK_SIMPLE
    } else {
        ph::LOCK_SIMPLE_OPEN
    };
    // Its text names it best, when it has some.
    let name = if d.text.is_empty() {
        tr(d.tool.name()).to_string()
    } else {
        format!("{} · {}", tr(d.tool.name()), d.text.replace('\n', " "))
    };
    let (pick, resp) = object_row(
        ui,
        t,
        ("drawing", d.id),
        Look {
            icon: d.tool.icon(),
            name: &name,
            selected: du.is_selected(d.id),
            // Dimmed too while off on this interval.
            dim: d.hidden || !d.shows_on(tf),
            indent,
            caret: None,
            drag: true,
        },
        [
            (eye, tr("Show or hide"), d.hidden),
            (lock, tr("Lock"), d.locked),
            (ph::X, tr("Remove"), false),
        ],
    );
    match pick {
        Some(Pick::Button(0)) => act.push(Act::Hide(vec![d.id], !d.hidden)),
        Some(Pick::Button(1)) => act.push(Act::Lock(vec![d.id], !d.locked)),
        Some(Pick::Button(_)) => act.push(Act::Remove(vec![d.id])),
        Some(Pick::Row | Pick::Double) if shift => act.push(Act::Range(d.id)),
        Some(Pick::Row | Pick::Double) => act.push(Act::Select(vec![d.id], ctrl)),
        Some(Pick::Caret) => {}
        None => {
            if let Some(p) = right_clicked(&resp) {
                act.push(Act::Menu(vec![d.id], p));
            }
        }
    }
    if resp.dragged() || resp.drag_stopped() {
        *drag = Some((Src::Drawing(d.id), resp.drag_stopped()));
    }
    rows.push(Row {
        group: d.group.as_ref().map(|g| g.id),
        header: false,
        id: d.id,
        rect: resp.rect,
    });
}

/// Where a row was right-clicked, if it was.
fn right_clicked(resp: &egui::Response) -> Option<egui::Pos2> {
    resp.secondary_clicked().then(|| resp.interact_pointer_pos())?
}

/// What was clicked on an object row.
enum Pick {
    Row,
    Double,
    Caret,
    Button(usize),
}

/// How an object row looks.
struct Look<'a> {
    icon: &'a str,
    name: &'a str,
    selected: bool,
    dim: bool,
    /// Room at the left (a group's drawings sit under its folder).
    indent: f32,
    /// A group's row: how open it is, by its caret.
    caret: Option<f32>,
    /// It can be dragged to a new place.
    drag: bool,
}

/// One object on the chart: a rounded row as the watchlist's, its icon and
/// name, and three icon buttons at the right. The buttons show on hover;
/// one that's on (hidden, locked) stays shown. A hidden object's row is dim.
fn object_row(
    ui: &mut Ui,
    t: &Theme,
    id: impl std::hash::Hash + std::fmt::Debug,
    look: Look,
    buttons: [(&str, &str, bool); 3],
) -> (Option<Pick>, egui::Response) {
    let Look {
        icon,
        name,
        selected,
        dim,
        indent,
        caret,
        drag,
    } = look;
    let sense = if drag { Sense::click_and_drag() } else { Sense::click() };
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), sense);
    let inside = ui.rect_contains_pointer(r);
    let hover = crate::motion::hover_if(&resp, inside);
    let p = ui.painter();
    if selected {
        p.rect_filled(r, CornerRadius::same(7), t.accent_soft());
    } else {
        p.rect_filled(
            r,
            CornerRadius::same(7),
            crate::motion::with_alpha(t.hover_wash(), hover),
        );
    }
    let fg = match (selected, dim) {
        (true, _) => t.accent,
        (_, true) => t.text3,
        _ => t.text,
    };
    let mut left = r.left() + indent;
    let mut on_caret = false;
    if let Some(turn) = caret {
        crate::widgets::caret(p, pos2(left + 10.0, r.center().y), turn, 12.0, t.text3);
        on_caret = resp.interact_pointer_pos().is_some_and(|q| q.x < left + 20.0);
        left += 18.0;
    }
    p.text(
        pos2(left + 16.0, r.center().y),
        egui::Align2::CENTER_CENTER,
        icon,
        theme::regular(14.0),
        if selected { t.accent } else { t.text3 },
    );
    let mut pick = None;
    let mut x = r.right() - 4.0;
    for (k, (glyph, tip, on)) in buttons.iter().enumerate().rev() {
        let br = egui::Rect::from_center_size(pos2(x - 13.0, r.center().y), vec2(26.0, 26.0));
        x -= 28.0;
        let shown = if *on { 1.0 } else { hover };
        if shown <= 0.0 {
            continue;
        }
        let b = ui.interact(br, ui.id().with((&id, k)), Sense::click());
        let col = crate::motion::with_alpha(
            crate::motion::lerp_color(t.text2, t.text, crate::motion::hover(&b)),
            shown,
        );
        ui.painter().text(
            br.center(),
            egui::Align2::CENTER_CENTER,
            *glyph,
            theme::regular(14.0),
            col,
        );
        if b.tip(*tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            pick = Some(Pick::Button(k));
        }
    }
    let room = if inside || buttons.iter().any(|b| b.2) {
        x
    } else {
        r.right() - 8.0
    };
    let font = theme::medium(13.0);
    let text_x = left + 34.0;
    let shown = format::elide_to(ui.painter(), name, &font, room - text_x - 6.0);
    let cut = shown != name;
    ui.painter()
        .text(pos2(text_x, r.center().y), egui::Align2::LEFT_CENTER, shown, font, fg);
    if pick.is_none() {
        if resp.double_clicked() && caret.is_some() && !on_caret {
            pick = Some(Pick::Double);
        } else if resp.clicked() {
            pick = Some(if on_caret { Pick::Caret } else { Pick::Row });
        }
    }
    let resp = if cut { resp.tip(name) } else { resp };
    (pick, resp)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows 34 high: a lone drawing (1), group 9's row (front drawing 3)
    /// with its drawings 3 and 2, then another lone drawing (4).
    fn rows() -> Vec<Row> {
        let r = |k: f32| egui::Rect::from_min_size(pos2(0.0, k * 36.0), vec2(200.0, 34.0));
        vec![
            Row {
                group: None,
                header: false,
                id: 1,
                rect: r(0.0),
            },
            Row {
                group: Some(9),
                header: true,
                id: 3,
                rect: r(1.0),
            },
            Row {
                group: Some(9),
                header: false,
                id: 3,
                rect: r(2.0),
            },
            Row {
                group: Some(9),
                header: false,
                id: 2,
                rect: r(3.0),
            },
            Row {
                group: None,
                header: false,
                id: 4,
                rect: r(4.0),
            },
        ]
    }

    #[test]
    fn shift_picks_every_row_between() {
        let order = [5, 4, 3, 2, 1];
        assert_eq!(range(&order, Some(4), 2), [4, 3, 2]);
        assert_eq!(range(&order, Some(2), 5), [2, 5, 4, 3]);
        assert_eq!(range(&order, None, 3), [3]);
        assert_eq!(range(&order, Some(9), 3), [3], "the anchor gone: just this one");
    }

    #[test]
    fn drops_land_in_groups_only_between_their_drawings() {
        let open = |_| true;
        let at = |y: f32, group: bool| drop_target(&rows(), y, group, open).map(|d| (d.into, d.above));
        // On the folder's middle: into it, at its top.
        assert_eq!(at(36.0 + 17.0, false), Some((Some(9), Some(3))));
        // Between its two drawings: into it, in front of 2.
        assert_eq!(at(3.0 * 36.0 - 1.0, false), Some((Some(9), Some(2))));
        // After its last drawing: out of it, in front of 4.
        assert_eq!(at(4.0 * 36.0 - 1.0, false), Some((None, Some(4))));
        // Above everything, and below everything (the very back).
        assert_eq!(at(1.0, false), Some((None, Some(1))));
        assert_eq!(at(500.0, false), Some((None, None)));
        // A group dropped among a group's drawings goes in front of that group.
        assert_eq!(at(3.0 * 36.0 - 1.0, true), Some((None, Some(3))));
        // A shut group: the gap after its row is out of it.
        let shut = |_| false;
        let r: Vec<Row> = rows().into_iter().filter(|r| r.header || r.group.is_none()).collect();
        assert_eq!(
            drop_target(&r, 2.0 * 36.0 + 2.0, false, shut).map(|d| (d.into, d.above)),
            Some((None, Some(4)))
        );
    }
}
