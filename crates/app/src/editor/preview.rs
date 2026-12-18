//! Markdown and CSV files in the Script Editor, shown rendered: Markdown
//! as the agent panel draws replies, CSV as a table. The Edit button (or
//! the explorer's double click on the file's tab) goes back to the text.

use egui::{Align2, Color32, CornerRadius, FontId, Rect, ScrollArea, Sense, Stroke, Ui, pos2, vec2};

use crate::app::App;
use crate::scripting::Lang;
use crate::theme::{self, Theme};

/// The kinds that have a rendered view.
pub(crate) fn renders(lang: Lang) -> bool {
    matches!(lang, Lang::Markdown | Lang::Csv)
}

/// Splits CSV text into rows of cells: quoted cells may hold commas,
/// quotes ("") and line breaks; `\r\n` and `\n` both end a row. A blank
/// last line isn't a row.
pub(crate) fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    quoted = false;
                }
            } else {
                cell.push(c);
            }
            continue;
        }
        match c {
            '"' if cell.is_empty() => quoted = true,
            ',' => row.push(std::mem::take(&mut cell)),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            _ => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

/// A parsed table and its column widths, kept while the text is the same.
#[derive(Clone)]
struct Table {
    hash: u64,
    rows: std::sync::Arc<Vec<Vec<String>>>,
    widths: Vec<f32>,
}

const ROW_H: f32 = 26.0;
const PAD: f32 = 10.0;

impl App {
    /// The open Markdown or CSV file, rendered in `rect`.
    pub(super) fn preview_view(&mut self, ui: &mut Ui, t: &Theme, rect: Rect) {
        let Some(d) = self.editor.doc() else { return };
        let (key, lang, text) = (d.key.clone(), d.lang, d.text.clone());
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        match lang {
            Lang::Csv => csv_table(&mut child, t, &key, &text),
            _ => {
                let scripts = self.explorer_files();
                let mut open = None;
                ScrollArea::vertical()
                    .id_salt(("md-preview", &key))
                    .auto_shrink([false; 2])
                    .show(&mut child, |ui| {
                        // A readable measure, centred in a wide editor.
                        let w = ui.available_width();
                        let body = w.min(760.0) - 2.0 * 24.0;
                        let side = ((w - body) / 2.0).max(24.0);
                        ui.add_space(18.0);
                        ui.horizontal(|ui| {
                            ui.add_space(side);
                            ui.vertical(|ui| {
                                ui.set_width(body.max(80.0));
                                let k = egui::Id::new(&key).value();
                                crate::claude::markdown(ui, t, &text, (k, 0), &scripts, &mut open);
                            });
                        });
                        ui.add_space(24.0);
                    });
                if let Some(f) = open {
                    self.open_in_editor(&f);
                }
            }
        }
    }
}

/// A CSV file as a grid: a header row that stays put, columns as wide as
/// their content (within limits; longer cells are cut with "…", their
/// whole text in a tooltip), only the rows in view drawn.
fn csv_table(ui: &mut Ui, t: &Theme, key: &str, text: &str) {
    let id = egui::Id::new(("csv-table", key));
    let hash = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut h);
        h.finish()
    };
    let font = theme::regular(12.5);
    let head_font = theme::semibold(12.5);
    let cached = ui.data(|m| m.get_temp::<Table>(id)).filter(|c| c.hash == hash);
    let table = match cached {
        Some(c) => c,
        None => {
            let rows = parse_csv(text);
            let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
            let mut widths = vec![48.0f32; cols];
            // The first rows set the widths: enough to judge, cheap to measure.
            for (ri, r) in rows.iter().take(300).enumerate() {
                let f = if ri == 0 { head_font.clone() } else { font.clone() };
                for (c, cell) in r.iter().enumerate() {
                    let w = ui.fonts_mut(|fo| fo.layout_no_wrap(cell.clone(), f.clone(), Color32::WHITE).size().x);
                    widths[c] = widths[c].max((w + 2.0 * PAD + 2.0).min(320.0));
                }
            }
            let tb = Table {
                hash,
                rows: std::sync::Arc::new(rows),
                widths,
            };
            ui.data_mut(|m| m.insert_temp(id, tb.clone()));
            tb
        }
    };
    if table.rows.is_empty() {
        return;
    }
    let total_w: f32 = table.widths.iter().sum::<f32>() + 16.0;
    let c = super::code_colors(t);
    let (header, body) = table.rows.split_first().expect("a row");
    ScrollArea::both()
        .id_salt(("csv", key))
        .auto_shrink([false; 2])
        .show_viewport(ui, |ui, view| {
            let h = ROW_H * (body.len() + 1) as f32 + 8.0;
            let (full, _) = ui.allocate_exact_size(vec2(total_w.max(view.width()), h), Sense::hover());
            let origin = full.min;
            let p = ui.painter();
            let first = ((view.top() / ROW_H).floor() as usize).saturating_sub(1);
            let last = ((view.bottom() / ROW_H).ceil() as usize + 1).min(body.len());
            let x_of = |c: usize| table.widths[..c].iter().sum::<f32>() + 8.0;
            let cell = |p: &egui::Painter, ui: &Ui, r: Rect, s: &str, f: &FontId, col: Color32| {
                let g = crate::format::elide_to(p, s, f, r.width() - 2.0 * PAD);
                let shown = p.text(
                    pos2(r.left() + PAD, r.center().y),
                    Align2::LEFT_CENTER,
                    &g,
                    f.clone(),
                    col,
                );
                if g != s && ui.rect_contains_pointer(shown) {
                    egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), egui::Id::new("csv-tip"), r).show(
                        |ui| {
                            ui.label(s);
                        },
                    );
                }
            };
            for (i, row) in body.iter().enumerate().take(last).skip(first) {
                let y = origin.y + ROW_H * (i + 1) as f32;
                let row_r = Rect::from_min_size(pos2(origin.x, y), vec2(full.width(), ROW_H));
                if i % 2 == 1 {
                    p.rect_filled(row_r, CornerRadius::ZERO, t.hover_wash().gamma_multiply(0.5));
                }
                for (ci, s) in row.iter().enumerate().take(table.widths.len()) {
                    let r = Rect::from_min_size(pos2(origin.x + x_of(ci), y), vec2(table.widths[ci], ROW_H));
                    cell(p, ui, r, s, &font, c.text);
                }
            }
            // The header last, pinned to the top of the view.
            let y = origin.y + view.top();
            let head_r = Rect::from_min_size(pos2(origin.x, y), vec2(full.width(), ROW_H));
            p.rect_filled(head_r, CornerRadius::ZERO, c.bg);
            p.hline(head_r.x_range(), head_r.bottom() - 0.5, Stroke::new(1.0, c.line));
            for (ci, s) in header.iter().enumerate().take(table.widths.len()) {
                let r = Rect::from_min_size(pos2(origin.x + x_of(ci), y), vec2(table.widths[ci], ROW_H));
                cell(p, ui, r, s, &head_font, c.text);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::parse_csv;

    #[test]
    fn csv_cells_and_quotes() {
        let rows = parse_csv("a,b,c\r\n1,\"x, y\",\"say \"\"hi\"\"\"\n2,\"two\nlines\",\n");
        assert_eq!(
            rows,
            vec![
                vec!["a", "b", "c"],
                vec!["1", "x, y", "say \"hi\""],
                vec!["2", "two\nlines", ""],
            ]
        );
        // No newline at the end, and an empty file.
        assert_eq!(parse_csv("a,b"), vec![vec!["a", "b"]]);
        assert!(parse_csv("").is_empty());
    }
}
