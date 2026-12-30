//! Find, Replace and Go to cell in a table's file: a slim row under the tools
//! that slides open and shut as they do. Replacing goes on in the same row,
//! or in a second one where there's no room for it.

use super::{Bar, Did, Field, parse_line, selection};
use crate::app::App;
use crate::editor::{Doc, code_colors, grid};
use crate::i18n::{tr, trf};
use crate::icons::ph;
use crate::keys::{Action, Ed};
use crate::motion;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets as w;
use egui::{Align2, CornerRadius, Id, Rect, Sense, Stroke, Ui, pos2, vec2};

/// As tall as the tools' bar, or less in a low tile.
const ROW: f32 = crate::editor::table_bar::BAR_H;
const LOW: f32 = 32.0;
const PAD: f32 = 8.0;
/// The widest a field gets.
const FIELD: f32 = 320.0;
const RULE: f32 = 13.0;

/// Where the row is this frame.
#[derive(Clone, Copy, Debug)]
pub(in crate::editor) struct Row {
    /// What shows of it.
    rect: Rect,
    /// How tall one line of it is.
    line: f32,
    /// How far it's open, and how far its Replace is.
    open: f32,
    unfold: f32,
    /// Replace is on a line of its own.
    two: bool,
}

/// The sizes of what's beside the fields.
struct Sizes {
    btn: f32,
    gap: f32,
    /// Options, the arrows and Replace's switch.
    beside: f32,
    /// "Replace" and "Replace all" in words.
    words: [f32; 2],
}

fn sizes(ui: &Ui, wide: f32, readonly: bool) -> Sizes {
    let (btn, gap) = if wide < 270.0 { (24.0, 0.0) } else { (28.0, 2.0) };
    let n = if readonly { 3.0 } else { 4.0 };
    let word = |s| w::widest(ui, theme::medium(12.5), [s]) + 18.0;
    Sizes {
        btn,
        gap,
        beside: n * (btn + gap) + 4.0,
        words: [word(tr("Replace")), word(tr("Replace all"))],
    }
}

impl App {
    /// Makes room for the row at the top of `area`: how tall it is now.
    pub(in crate::editor) fn find_row_room(&mut self, ui: &Ui, area: Rect) -> f32 {
        let ctx = ui.ctx();
        let readonly = self.find_readonly();
        let f = &self.editor.find;
        // (The same motion as the bar over code: one Find for every file.)
        let open = motion::glide(ctx, Id::new("editor-find-shown"), f.bar.is_some());
        let replacing = f.bar == Some(Bar::Find) && f.replacing && !readonly;
        let unfold = motion::glide(ctx, Id::new("editor-find-unfold"), replacing);
        let line = if area.height() < 2.0 * ROW + 50.0 { LOW } else { ROW };
        let s = sizes(ui, area.width(), readonly);
        let one = 2.0 * PAD + 200.0 + s.beside + RULE + 160.0 + 4.0 + s.words[0] + s.words[1] + 10.0 + s.btn;
        let two = area.width() < one;
        let lines = if two { 1.0 + unfold } else { 1.0 };
        let h = line * lines * open;
        self.editor.find.row = Some(Row {
            rect: Rect::from_min_size(area.min, vec2(area.width(), h)),
            line,
            open,
            unfold,
            two,
        });
        h
    }

    pub(super) fn find_row(&mut self, ui: &mut Ui, t: &Theme, row: Row, id: Id) {
        let ctx = ui.ctx().clone();
        if ctx.memory(|m| m.has_focus(id)) {
            self.editor.find.selected = Some((id, selection(&ctx, id)));
        }
        if let Some(bar) = self.editor.find.bar {
            self.editor.find.last = Some(bar);
        }
        let shut = self.editor.find.bar.is_none();
        let Some(bar) = self.editor.find.last.filter(|_| row.open > 0.0) else {
            self.editor.find.near = ctx.memory(|m| m.has_focus(id));
            return;
        };
        let readonly = self.find_readonly();
        let c = code_colors(t);
        let r = row.rect;
        // It comes from under the tools, as they do from under the tabs.
        let top = r.bottom() - row.line * if row.two { 1.0 + row.unfold } else { 1.0 };
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt("find-row"));
        ui.set_clip_rect(r.intersect(ui.clip_rect()));
        ui.painter().rect_filled(r, CornerRadius::ZERO, c.bg);
        ui.painter()
            .hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, c.line));
        ui.multiply_opacity(row.open);
        if shut {
            ui.disable();
        }
        let s = sizes(&ui, r.width(), readonly);
        let (left, right) = (r.left() + PAD, r.right() - PAD);
        let square = |x: f32, y: f32| Rect::from_min_size(pos2(x, y + (row.line - s.btn) / 2.0), vec2(s.btn, s.btn));
        let ends = right - s.btn;
        let mut did = Did::default();
        let close = |ui: &mut Ui| {
            let mut b = place(ui, square(ends, top), "close");
            w::tool_button(&mut b, t, ph::X, tr("Close"), false, s.btn).clicked()
        };

        if bar == Bar::Line {
            let table = self.table_doc().map(Doc::table_rows);
            let lines = table.unwrap_or_else(|| self.editor.doc().map_or(1, |d| d.text.split('\n').count()));
            let f = &mut self.editor.find;
            let (reads, hint) = match table {
                Some(_) => (grid::place(&f.line).is_some(), tr("Go to cell")),
                None => (parse_line(&f.line).is_some(), tr("Go to line")),
            };
            let bad = !f.line.trim().is_empty() && !reads;
            let wide = FIELD.min(ends - 6.0 - left);
            let at = Rect::from_min_size(pos2(left, top), vec2(wide, row.line));
            let range = format!("1–{lines}");
            input(
                &mut ui,
                t,
                at,
                &mut f.line,
                Field::Line,
                (ph::HASH, hint),
                (&range, bad),
                false,
            );
            did.close = close(&mut ui);
            self.find_did(&ctx, id, did);
            return self.find_focus(&ctx, id);
        }

        // The fields: as wide as there's room for, narrower beside Replace.
        let room = ends - 6.0 - left - s.beside;
        let alone = room.min(FIELD);
        let acts = s.words[0] + s.words[1] + 4.0;
        let spare = room - RULE - acts;
        let (wide, with) = if row.two {
            (alone, alone)
        } else {
            let half = (spare * 0.55).min(FIELD);
            (motion::lerp(alone, half, row.unfold), (spare - half).min(FIELD))
        };
        let current = self.find_current(&ctx, id);
        let total = self
            .table_doc()
            .map_or(self.editor.find.hits.len(), |d| d.cell_hits().len());
        let on = self.editor.find.replacing && !readonly;
        // (From its first frame: its field may have been given the keyboard.)
        let replacing = row.unfold > 0.0 || on;
        let tip = self.keys.tip(tr("Replace"), Action::Editor(Ed::Replace));
        let f = &mut self.editor.find;

        // The count in full, or "3/12" where the text needs the room.
        let mut count = f.count(current, total);
        let long = w::widest(&ui, theme::regular(12.0), [count.as_str()]);
        if !count.is_empty() && wide - long < 130.0 {
            count = match current {
                _ if f.bad => String::new(),
                Some(k) if total > 0 => format!("{}/{total}", k + 1),
                _ => total.to_string(),
            };
        }
        let at = Rect::from_min_size(pos2(left, top), vec2(wide, row.line));
        let bad = f.bad;
        let what = (ph::MAGNIFYING_GLASS, tr("Find"));
        did.changed |= input(&mut ui, t, at, &mut f.query.text, Field::Find, what, (&count, bad), on);

        let mut x = at.right() + 4.0;
        let lit = f.query.case || f.query.word || f.query.regex;
        let mut b = place(&mut ui, square(x, top), "options");
        let more = w::tool_button(&mut b, t, ph::SLIDERS_HORIZONTAL, tr("Search options"), lit, s.btn);
        did.changed |= f.options_menu(t, &more);
        x += s.btn + s.gap;
        for (glyph, tip, back) in [
            (ph::CARET_UP, trf!("Previous match ({})", "Shift Enter"), true),
            (ph::CARET_DOWN, trf!("Next match ({})", "Enter"), false),
        ] {
            let mut b = place(&mut ui, square(x, top), glyph);
            if total == 0 {
                b.disable();
            }
            if w::tool_button(&mut b, t, glyph, &tip, false, s.btn).clicked() {
                did.step = Some(back);
            }
            x += s.btn + s.gap;
        }
        if !readonly {
            let mut b = place(&mut ui, square(x, top), "replace");
            if w::tool_button(&mut b, t, ph::REPEAT, &tip, on, s.btn).clicked() {
                f.replacing = !on;
                f.focus = Some((if on { Field::Find } else { Field::Replace }, true));
            }
            x += s.btn + s.gap;
        }

        if replacing {
            let (mut x, y) = if row.two { (left, top + row.line) } else { (x, top) };
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt("find-row-with"));
            ui.multiply_opacity(row.unfold);
            if !on {
                ui.disable();
            }
            if !row.two {
                let y = top + row.line / 2.0;
                ui.painter()
                    .vline(x + RULE / 2.0, y - 11.0..=y + 11.0, Stroke::new(1.0, t.border));
                x += RULE;
            }
            // Under Find's field; narrower for the words beside it. Where
            // that's not enough they're icons, at the end of the row.
            let icons = row.two && right - left - 4.0 - acts < 110.0;
            let with = match row.two {
                true if icons => right - left - 6.0 - 2.0 * (s.btn + s.gap),
                true => with.min(right - left - 4.0 - acts),
                false => with,
            };
            let at = Rect::from_min_size(pos2(x, y), vec2(with, row.line));
            let what = (ph::REPEAT, tr("Replace with"));
            input(&mut ui, t, at, &mut f.with, Field::Replace, what, ("", false), on);
            x = at.right() + 4.0;
            for (k, (glyph, label, key, hit)) in [
                (ph::REPEAT_ONCE, tr("Replace"), "Enter", &mut did.one),
                (ph::REPEAT, tr("Replace all"), "", &mut did.all),
            ]
            .into_iter()
            .enumerate()
            {
                let size = if icons { s.btn } else { s.words[k] };
                let b = Rect::from_min_size(pos2(x, y + (row.line - s.btn) / 2.0), vec2(size, s.btn));
                let mut child = place(&mut ui, b, label);
                if total == 0 {
                    child.disable();
                }
                *hit = if icons {
                    w::tool_button(&mut child, t, glyph, &crate::tip::keys(label, key), false, s.btn).clicked()
                } else {
                    word(&mut child, t, b, label, key)
                };
                x += size + if icons { s.gap } else { 2.0 };
            }
        }
        did.close = close(&mut ui);
        self.find_did(&ctx, id, did);
        self.find_focus(&ctx, id);
    }
}

fn place(ui: &mut Ui, r: Rect, salt: &str) -> Ui {
    ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(("find-row", salt)))
}

/// A quiet button that's only its word.
fn word(ui: &mut Ui, t: &Theme, r: Rect, label: &str, key: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(r.size(), Sense::click());
    let hover = motion::hover(&resp);
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), hover));
    let ink = motion::lerp_color(t.text2, t.text, hover);
    p.text(r.center(), Align2::CENTER_CENTER, label, theme::medium(12.5), ink);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if key.is_empty() { resp } else { resp.tip(key) }.clicked()
}

/// A field in `r`, with its icon and hint, and a note at its right end (in
/// the warning's colour when it's `bad`). True when it was typed in.
#[allow(clippy::too_many_arguments)]
fn input(
    ui: &mut Ui,
    t: &Theme,
    r: Rect,
    text: &mut String,
    field: Field,
    (glyph, hint): (&str, &str),
    (note, bad): (&str, bool),
    tabs: bool,
) -> bool {
    let font = theme::regular(13.0);
    let small = theme::regular(12.0);
    let line = ui.fonts_mut(|f| f.row_height(&font));
    let tall = (r.height() - 8.0).min(30.0);
    let r = Rect::from_center_size(r.center(), vec2(r.width(), tall));
    // (No icon where it would take the text's room.)
    let icon = r.width() >= 150.0;
    let start = if icon { 30.0 } else { 8.0 };
    let end = if note.is_empty() {
        8.0
    } else {
        w::widest(ui, small.clone(), [note]) + 14.0
    };
    let hint = crate::format::elide_to(ui.painter(), hint, &font, r.width() - start - end - 4.0);
    let mut child = place(ui, r, "field");
    let resp = child.add(
        w::field(text)
            .id(field.id())
            .margin(egui::Margin {
                left: start as i8,
                right: end.min(120.0) as i8,
                top: ((tall - line) / 2.0).floor() as i8,
                bottom: ((tall - line) / 2.0).ceil() as i8,
            })
            .hint_text(egui::RichText::new(hint).color(t.text3))
            .font(font)
            .text_color(if bad { t.warn } else { t.text })
            .desired_width(r.width())
            // Tab goes to the other field (`find_keys`).
            .lock_focus(tabs),
    );
    let p = ui.painter();
    if icon {
        let ink = if resp.has_focus() { t.text2 } else { t.text3 };
        let at = pos2(r.left() + 16.0, r.center().y);
        p.text(at, Align2::CENTER_CENTER, glyph, theme::regular(15.0), ink);
    }
    let ink = if bad { t.warn } else { t.text3 };
    p.text(
        pos2(r.right() - 8.0, r.center().y),
        Align2::RIGHT_CENTER,
        note,
        small,
        ink,
    );
    resp.changed()
}
