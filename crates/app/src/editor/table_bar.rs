//! The tools of a table, in a bar under the tabs, and its right-click menus.
//! With less room the labels go first, then all but Filter and Find fold into
//! one menu.

use super::grid::Over;
use super::table::Tool;
use super::{Doc, code_colors};
use crate::app::App;
use crate::i18n::{tr, trc};
use crate::icons::ph;
use crate::keys::{Action, Ed};
use crate::motion;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets as w;
use egui::{CornerRadius, CursorIcon, Id, Rect, Sense, Stroke, Ui, pos2, vec2};

pub(super) const BAR_H: f32 = 40.0;
/// Open or folded, for every table.
const FOLDED: &str = "editor_table_bar";
const BTN: f32 = 30.0;
/// The caret of a button with a menu.
const CARET: f32 = 13.0;

/// How much a bar shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Room {
    /// Every tool with its label.
    Labels,
    Icons,
    /// One menu, beside Filter and Find.
    One,
}

const ROWS: [Tool; 3] = [Tool::RowsAbove, Tool::RowsBelow, Tool::DeleteRows];
const COLUMNS: [Tool; 3] = [Tool::ColumnsLeft, Tool::ColumnsRight, Tool::DeleteColumns];
const SORT: [Tool; 2] = [Tool::SortUp, Tool::SortDown];

fn icon(tool: Tool) -> &'static str {
    match tool {
        Tool::RowsAbove => ph::ROWS_PLUS_TOP,
        Tool::RowsBelow => ph::ROWS_PLUS_BOTTOM,
        Tool::ColumnsLeft => ph::COLUMNS_PLUS_LEFT,
        Tool::ColumnsRight => ph::COLUMNS_PLUS_RIGHT,
        Tool::DeleteRows | Tool::DeleteColumns => ph::TRASH,
        // (Phosphor names them by their lines; the arrow is what one sees.)
        Tool::SortUp => ph::SORT_DESCENDING,
        Tool::SortDown => ph::SORT_ASCENDING,
        Tool::ClearFilters => ph::FUNNEL_X,
        Tool::Header => ph::TABLE,
        Tool::Cut => ph::SCISSORS,
        Tool::Copy => ph::COPY,
        Tool::Paste => ph::CLIPBOARD,
        Tool::Clear => ph::BROOM,
    }
}

/// What it does, for tooltips and menus.
fn name(tool: Tool) -> &'static str {
    match tool {
        Tool::RowsAbove => tr("Insert row above"),
        Tool::RowsBelow => tr("Insert row below"),
        Tool::DeleteRows => tr("Delete row"),
        Tool::ColumnsLeft => tr("Insert column left"),
        Tool::ColumnsRight => tr("Insert column right"),
        Tool::DeleteColumns => tr("Delete column"),
        Tool::SortUp => tr("Sort up"),
        Tool::SortDown => tr("Sort down"),
        Tool::ClearFilters => tr("Clear filters"),
        Tool::Header => tr("Header row"),
        Tool::Cut => tr("Cut"),
        Tool::Copy => tr("Copy"),
        Tool::Paste => tr("Paste"),
        Tool::Clear => tr("Clear cells"),
    }
}

/// Its tooltip: more than its name where that could be plainer.
fn tip_of(tool: Tool) -> &'static str {
    match tool {
        Tool::SortUp => tr("Smallest first, A to Z"),
        Tool::SortDown => tr("Largest first, Z to A"),
        _ => name(tool),
    }
}

/// The key that does it too.
fn key(tool: Tool) -> String {
    let ctrl = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
    match tool {
        Tool::Cut => format!("{ctrl} X"),
        Tool::Copy => format!("{ctrl} C"),
        Tool::Paste => format!("{ctrl} V"),
        Tool::Clear => "Delete".into(),
        _ => String::new(),
    }
}

/// A bar button that keeps its tooltip while there's nothing for it to do.
fn button(ui: &mut Ui, t: &Theme, glyph: &str, text: &str, tip: &str, free: bool, on: bool) -> egui::Response {
    let galley = ui.fonts_mut(|f| f.layout_job(job(t, glyph, text)));
    let wide = (galley.size().x + 12.0).max(BTN);
    let (r, resp) = ui.allocate_exact_size(vec2(wide, BTN), Sense::click());
    let hover = motion::toggle(ui.ctx(), resp.id, resp.hovered() && free, motion::MICRO);
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), hover));
    let ink = if on {
        t.accent
    } else {
        motion::lerp_color(t.text2, t.text, hover.max(0.35))
    };
    let ink = if free { ink } else { ink.gamma_multiply(0.35) };
    p.galley_with_override_text_color(r.center() - galley.size() / 2.0, galley, ink);
    let resp = match free {
        true => resp.on_hover_cursor(CursorIcon::PointingHand),
        false => resp,
    };
    if tip.is_empty() { resp } else { resp.tip(tip) }
}

/// How wide a button with a menu is.
fn drop_width(ui: &Ui, t: &Theme, glyph: &str, text: &str) -> f32 {
    ui.fonts_mut(|f| f.layout_job(job(t, glyph, text))).size().x + 12.0 + CARET
}

/// A bar button that opens a menu. True: Esc closed it.
fn drop(
    ui: &mut Ui,
    t: &Theme,
    glyph: &str,
    (text, tip): (&str, &str),
    free: bool,
    menu: impl FnOnce(&mut Ui),
) -> bool {
    let galley = ui.fonts_mut(|f| f.layout_job(job(t, glyph, text)));
    let wide = drop_width(ui, t, glyph, text);
    let (r, resp) = ui.allocate_exact_size(vec2(wide, BTN), Sense::click());
    // It stays washed while its menu is open.
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let hover = motion::toggle(ui.ctx(), resp.id, (resp.hovered() || open) && free, motion::MICRO);
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), hover));
    let ink = motion::lerp_color(t.text2, t.text, hover.max(0.35));
    let ink = if free { ink } else { ink.gamma_multiply(0.35) };
    let at = pos2(r.left() + 6.0, r.center().y - galley.size().y / 2.0);
    p.galley_with_override_text_color(at, galley, ink);
    w::caret(p, pos2(r.right() - 10.0, r.center().y), 1.0, 11.0, ink);
    let resp = if tip.is_empty() || open { resp } else { resp.tip(tip) };
    if !free {
        return false;
    }
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let shown = egui::Popup::menu(&resp).show(|ui| {
        ui.set_width(220.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        menu(ui);
    });
    shown.is_some() && ui.input(|i| i.key_pressed(egui::Key::Escape))
}

fn job(t: &Theme, glyph: &str, text: &str) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let format = |font| egui::TextFormat {
        font_id: font,
        color: t.text,
        valign: egui::Align::Center,
        ..Default::default()
    };
    job.append(glyph, 0.0, format(theme::regular(16.0)));
    if !text.is_empty() {
        job.append(text, 5.0, format(theme::medium(12.5)));
    }
    job
}

/// A right click's menu: what fits where it was.
pub(super) fn menu(ui: &mut Ui, t: &Theme, over: Over, can: &dyn Fn(Tool) -> bool, used: &mut Option<Tool>) {
    ui.set_width(220.0);
    ui.spacing_mut().item_spacing.y = 1.0;
    let groups: &[&[Tool]] = match over {
        Over::Cells => &[
            &[Tool::Cut, Tool::Copy, Tool::Paste, Tool::Clear],
            &[Tool::RowsAbove, Tool::RowsBelow, Tool::ColumnsLeft, Tool::ColumnsRight],
            &[Tool::DeleteRows, Tool::DeleteColumns],
        ],
        Over::Rows => &[
            &[Tool::Cut, Tool::Copy, Tool::Paste, Tool::Clear],
            &[Tool::RowsAbove, Tool::RowsBelow],
            &[Tool::DeleteRows],
        ],
        Over::Headings => &[
            &SORT,
            &[Tool::Cut, Tool::Copy, Tool::Paste, Tool::Clear],
            &[Tool::ColumnsLeft, Tool::ColumnsRight],
            &[Tool::DeleteColumns],
        ],
    };
    for (i, group) in groups.iter().enumerate() {
        if i > 0 {
            w::menu_rule(ui, t);
        }
        for tool in *group {
            item(ui, t, *tool, can(*tool), used);
        }
    }
}

fn item(ui: &mut Ui, t: &Theme, tool: Tool, free: bool, used: &mut Option<Tool>) {
    let hit = match tool {
        Tool::DeleteRows | Tool::DeleteColumns if free => w::menu_danger(ui, t, Some(icon(tool)), name(tool)),
        _ => w::menu_row(ui, t, Some(icon(tool)), name(tool), &key(tool), false, free),
    };
    if hit.clicked() && free {
        *used = Some(tool);
        ui.close();
    }
}

impl App {
    /// Whether the bar is open.
    pub(super) fn table_bar_open(&mut self) -> bool {
        let store = &self.store;
        *self
            .editor
            .table_bar
            .get_or_insert_with(|| store.value(FOLDED).as_deref() != Some("folded"))
    }

    pub(crate) fn fold_table_bar(&mut self) {
        let open = !self.table_bar_open();
        self.editor.table_bar = Some(open);
        if let Err(e) = self.store.set_value(FOLDED, if open { "" } else { "folded" }) {
            self.editor.status = crate::i18n::msg!("Couldn't save: {e}");
        }
        self.egui_ctx.request_repaint();
    }

    /// The caret that opens and folds the bar.
    pub(super) fn table_bar_caret(&mut self, ui: &mut Ui, t: &Theme) {
        let open = self.table_bar_open();
        let k = motion::glide(ui.ctx(), Id::new("table-bar-caret"), open);
        let (r, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
        let hover = motion::hover(&resp);
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), hover));
        let ink = motion::lerp_color(t.text2, t.text, hover);
        w::caret(p, r.center(), k, 14.0, ink);
        let tip = if open {
            tr("Hide the tools")
        } else {
            tr("Show the tools")
        };
        if resp.tip(tip).on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.fold_table_bar();
            self.editor.refocus = self.table_doc().is_some();
        }
    }

    /// The tools, in `r` (shorter while it opens or folds: they come from
    /// under the tabs).
    pub(super) fn table_bar(&mut self, ui: &mut Ui, t: &Theme, r: Rect, open: f32) {
        let c = code_colors(t);
        let a = self.editor.active;
        let id = Id::new(("code", &self.editor.docs[a].key));
        let whole = Rect::from_min_max(pos2(r.left(), r.bottom() - BAR_H), r.max);
        ui.painter().rect_filled(r, CornerRadius::ZERO, c.bg);
        let mut bar = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("table-bar")
                .max_rect(whole.shrink2(vec2(8.0, 0.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        bar.set_clip_rect(r.intersect(ui.clip_rect()));
        bar.multiply_opacity(open);
        if open < 0.5 {
            bar.disable();
        }
        bar.spacing_mut().item_spacing.x = 2.0;
        let table = self.table_doc().is_some();
        let d = &self.editor.docs[a];
        let filtered = d.table.rules.values().any(|r| !r.idle());
        let header = d.table.header();

        // The switch at the right end, then the tools in what's left.
        let views = [(true, tr("Table")), (false, tr("Text"))];
        let mut view = d.preview;
        let big = d.too_big_for_text();
        let wide = whole.width() - 16.0;
        let switch = w::widest(&bar, theme::medium(12.5), views.map(|v| v.1)) * 2.0 + 54.0;
        let (row, column) = (tr("Row"), trc("of a table", "Column"));
        let (find, filter) = (tr("Find"), tr("Filter"));
        let measure = |ui: &Ui, glyph: &str, s: &str| {
            let g = ui.fonts_mut(|f| f.layout_job(job(t, glyph, s)));
            (g.size().x + 12.0).max(BTN) + 2.0
        };
        let needs = |ui: &Ui, words: bool| -> f32 {
            let say = |s: &'static str| if words { s } else { "" };
            let drops = [(ph::ROWS, row), (ph::COLUMNS, column)];
            let drops: f32 = drops.iter().map(|x| drop_width(ui, t, x.0, say(x.1)) + 2.0).sum();
            let rest = [
                (icon(Tool::SortUp), name(Tool::SortUp)),
                (icon(Tool::SortDown), name(Tool::SortDown)),
                (ph::FUNNEL, filter),
                (icon(Tool::Header), name(Tool::Header)),
                (ph::MAGNIFYING_GLASS, find),
            ];
            let rest: f32 = rest.iter().map(|x| measure(ui, x.0, say(x.1))).sum();
            // (Room for "Clear filters" always: the others don't change then.)
            drops + rest + BTN + 2.0 + 3.0 * 11.0
        };
        let left = wide - switch - 8.0;
        let room = match () {
            _ if needs(&bar, true) <= left => Room::Labels,
            _ if needs(&bar, false) <= left => Room::Icons,
            _ => Room::One,
        };
        // (In the narrowest bar the switch makes do with what's left.)
        let switch = match room {
            Room::One => switch.min(wide - drop_width(&bar, t, ph::TABLE, "") - 2.0 * (BTN + 2.0) - 10.0),
            _ => switch,
        };
        let words = room == Room::Labels;
        // What a button says, and its tooltip when that's not the same.
        let says = |s: &'static str| if words { (s, "") } else { ("", s) };
        let mut used = None;
        let mut filters = false;
        let can = |x: Tool| table && d.can(x);
        let ui = &mut bar;
        let tools = |ui: &mut Ui, tools: &[Tool], words: bool, used: &mut Option<Tool>| {
            for x in tools {
                let free = can(*x);
                let said = if words { name(*x) } else { "" };
                if button(ui, t, icon(*x), said, tip_of(*x), free, false).clicked() && free {
                    *used = Some(*x);
                }
            }
        };
        let items = |ui: &mut Ui, groups: &[&[Tool]], used: &mut Option<Tool>| {
            for (i, group) in groups.iter().enumerate() {
                if i > 0 {
                    w::menu_rule(ui, t);
                }
                for x in *group {
                    item(ui, t, *x, can(*x), used);
                }
            }
        };
        let mut left_menu = false;
        match room {
            Room::One => {
                let mut groups: Vec<&[Tool]> = vec![&ROWS, &COLUMNS, &SORT, &[Tool::Header]];
                if filtered {
                    groups.push(&[Tool::ClearFilters]);
                }
                left_menu |= drop(ui, t, ph::TABLE, ("", tr("Table tools")), table, |ui| {
                    items(ui, &groups, &mut used);
                });
            }
            _ => {
                left_menu |= drop(ui, t, ph::ROWS, says(row), table, |ui| {
                    items(ui, &[&ROWS[..2], &ROWS[2..]], &mut used);
                });
                left_menu |= drop(ui, t, ph::COLUMNS, says(column), table, |ui| {
                    items(ui, &[&COLUMNS[..2], &COLUMNS[2..]], &mut used);
                });
                w::vdivider(ui, t);
                tools(ui, &SORT, words, &mut used);
                w::vdivider(ui, t);
            }
        }
        let free = table && d.can_filter();
        let (said, tip) = says(filter);
        filters |= button(ui, t, ph::FUNNEL, said, tip, free, filtered).clicked() && free;
        if room != Room::One {
            if filtered {
                tools(ui, &[Tool::ClearFilters], false, &mut used);
            }
            let free = can(Tool::Header);
            let (said, tip) = says(name(Tool::Header));
            if button(ui, t, icon(Tool::Header), said, tip, free, free && header).clicked() && free {
                used = Some(Tool::Header);
            }
            w::vdivider(ui, t);
        }
        let find_tip = self.keys.tip(find, Action::Editor(Ed::Find));
        let finds = button(ui, t, ph::MAGNIFYING_GLASS, says(find).0, &find_tip, true, false).clicked();
        {
            let at = Rect::from_min_max(
                pos2(whole.right() - 8.0 - switch, whole.top()),
                pos2(whole.right() - 8.0, whole.bottom()),
            );
            let mut end = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("table-switch")
                    .max_rect(at)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            if big && view {
                end.disable();
            }
            let resp = end
                .scope(|ui| w::segmented_within(ui, t, &mut view, &views, switch))
                .response;
            if big && view {
                ui.interact(resp.rect, id.with("too-big"), Sense::hover())
                    .tip(tr("Too big to show as text"));
            }
        }
        // It's folding under the tabs, or done.
        let p = ui.painter().with_clip_rect(r);
        p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, c.line));

        let ctx = ui.ctx().clone();
        let d = &mut self.editor.docs[a];
        if view != d.preview {
            d.commit_cell(&ctx);
            d.preview = view;
            d.table.card = None;
            self.editor.refocus = true;
        }
        if let Some(tool) = used {
            self.editor.docs[a].use_tool(&ctx, tool);
            self.editor.refocus = true;
        }
        // Esc in a menu: the cells have the keys again.
        self.editor.refocus |= left_menu;
        if filters {
            self.filter_here(&ctx);
        }
        if finds {
            self.open_find(&ctx, id, false);
        }
    }

    /// The filter of the column that's selected.
    pub(super) fn filter_here(&mut self, ctx: &egui::Context) {
        if let Some(d) = self.table_doc_mut() {
            let column = d.table.grid.sel.at.1;
            d.table.grid.reveal = true;
            let at = d.table.grid.heading(column);
            d.open_filter(ctx, column, at);
        }
    }
}

impl Doc {
    fn can_filter(&self) -> bool {
        self.can(Tool::SortUp) || self.table.filtered()
    }
}
