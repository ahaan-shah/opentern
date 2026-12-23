//! CSV files in the Editor, shown as a table. The Edit button goes to the
//! text. (Markdown is shown as it's written: `live.rs`.)

use super::csv::Csv;
use egui::{Align2, Color32, CornerRadius, FontId, Rect, ScrollArea, Sense, Stroke, Ui, pos2, vec2};

use std::sync::Arc;

use crate::app::App;
use crate::scripting::Lang;
use crate::theme::{self, Theme};

/// The kinds that have a rendered view.
pub(crate) fn renders(lang: Lang) -> bool {
    matches!(lang, Lang::Csv | Lang::Image)
}

/// The open table, kept while the file's text is the same.
struct Table {
    csv: Csv,
    /// Where each column starts, and where the last one ends.
    at: Vec<f32>,
}

const ROW_H: f32 = 26.0;
const PAD: f32 = 10.0;

impl App {
    /// The open CSV file as a table in `rect`, or the open picture.
    pub(super) fn preview_view(&mut self, ui: &mut Ui, t: &Theme, rect: Rect) {
        let Some(d) = self.editor.doc() else { return };
        if d.lang == Lang::Image {
            let path = self.scripts_dir().join(&d.key);
            return self.editor.live.picture(ui, t, rect, &path);
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        csv_table(&mut child, t, &d.key, &d.text);
    }
}

/// A CSV file as a grid: a header row that stays put, columns as wide as
/// their content (within limits; longer cells are cut with "…", their
/// whole text in a tooltip), only the rows in view drawn.
fn csv_table(ui: &mut Ui, t: &Theme, key: &str, text: &str) {
    let id = egui::Id::new(("csv-table", key));
    let font = theme::regular(12.5);
    let head_font = theme::semibold(12.5);
    let cached = ui.data(|m| m.get_temp::<Arc<Table>>(id)).filter(|c| c.csv.text == text);
    let table = cached.unwrap_or_else(|| {
        let csv = Csv::read(text.to_string());
        let mut widths = vec![48.0f32; csv.columns];
        // The first rows set the widths: enough to judge, cheap to measure.
        for i in 0..csv.len().min(300) {
            let f = if i == 0 { &head_font } else { &font };
            for (w, cell) in widths.iter_mut().zip(csv.cells(i)) {
                let one = line(&cell);
                let g = ui.fonts_mut(|fo| fo.layout_no_wrap(one, f.clone(), Color32::WHITE).size().x);
                *w = w.max((g + 2.0 * PAD + 2.0).min(320.0));
            }
        }
        let mut at = vec![8.0];
        for w in widths {
            at.push(at.last().expect("a start") + w);
        }
        let tb = Arc::new(Table { csv, at });
        ui.data_mut(|m| m.insert_temp(id, tb.clone()));
        tb
    });
    let (csv, at) = (&table.csv, &table.at);
    if csv.len() == 0 {
        return;
    }
    let total_w = at.last().expect("a start") + 8.0;
    let c = super::code_colors(t);
    let below = csv.len() - 1;
    ScrollArea::both()
        .id_salt(("csv", key))
        .auto_shrink([false; 2])
        .show_viewport(ui, |ui, view| {
            let h = ROW_H * (below + 1) as f32 + 8.0;
            let (full, _) = ui.allocate_exact_size(vec2(total_w.max(view.width()), h), Sense::hover());
            let p = ui.painter();
            let first = ((view.top() / ROW_H).floor() as usize).saturating_sub(1);
            let last = ((view.bottom() / ROW_H).ceil() as usize + 1).min(below);
            // From the first row in view, not the top of the table: far down
            // a long one, positions are too coarse to add up.
            let top = full.top() + view.top();
            let gone = (f64::from(view.top()) - first as f64 * f64::from(ROW_H)) as f32;
            // Only the columns in view.
            let from = at.partition_point(|x| *x < view.left()).saturating_sub(1);
            let to = at.partition_point(|x| *x < view.right());
            let row = |p: &egui::Painter, ui: &Ui, i: usize, y: f32, f: &FontId| {
                for (ci, s) in csv.cells(i).iter().enumerate().take(to).skip(from) {
                    let Some(&right) = at.get(ci + 1) else { break };
                    let r = Rect::from_min_max(pos2(full.left() + at[ci], y), pos2(full.left() + right, y + ROW_H));
                    let one = line(s);
                    let g = crate::format::elide_to(p, &one, f, r.width() - 2.0 * PAD);
                    let spot = pos2(r.left() + PAD, r.center().y);
                    let shown = p.text(spot, Align2::LEFT_CENTER, &g, f.clone(), c.text);
                    if g != **s && ui.rect_contains_pointer(shown) {
                        let tip = egui::Id::new("csv-tip");
                        egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), tip, r).show(|ui| ui.label(&**s));
                    }
                }
            };
            for i in first..last {
                let y = top - gone + ROW_H * (i - first + 1) as f32;
                if i % 2 == 1 {
                    let r = Rect::from_min_size(pos2(full.left(), y), vec2(full.width(), ROW_H));
                    p.rect_filled(r, CornerRadius::ZERO, t.hover_wash().gamma_multiply(0.5));
                }
                row(p, ui, i + 1, y, &font);
            }
            // The header last, pinned to the top of the view.
            let head = Rect::from_min_size(pos2(full.left(), top), vec2(full.width(), ROW_H));
            p.rect_filled(head, CornerRadius::ZERO, c.bg);
            p.hline(head.x_range(), head.bottom() - 0.5, Stroke::new(1.0, c.line));
            row(p, ui, 0, top, &head_font);
        });
}

/// A cell on one line (its tooltip has it as it is), and no longer than a
/// row could ever show.
fn line(s: &str) -> String {
    s.chars()
        .take(400)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}
