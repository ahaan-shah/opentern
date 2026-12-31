//! A file's past versions (`editor/past.rs`): a list of them by time, the
//! chosen one's text with what differs from now lit, and Restore.

use super::{Done, footer_rule, frame};
use crate::app::App;
use crate::editor::past::{Lines, View};
use crate::editor::{code_colors, highlight};
use crate::i18n::{date, tr, trc, trf, trm};
use crate::icons::ph;
use crate::motion;
use crate::scripting::Lang;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets as w;
use crossbeam_channel::{Receiver, TryRecvError};
use egui::text::LayoutJob;
use egui::{Align2, CornerRadius, FontId, Key, Modifiers, Rect, Sense, Stroke, Ui, pos2, vec2};
use opentern_core::versions::Version;

/// The list's column, and its rows; the text's rows and size.
const SIDE: f32 = 190.0;
const ROW: f32 = 30.0;
const LINE: f32 = 18.0;
const SIZE: f32 = 12.0;
/// A longer text has no colours, and a longer line shows its start.
const COLOURED: usize = 300_000;
const LONG: usize = 2_000;

pub struct PastVersions {
    file: String,
    lang: Lang,
    list: Vec<Version>,
    chosen: Option<i64>,
    /// The number the list was read at (`Past::rev`).
    rev: Option<u64>,
    listing: Option<Receiver<Vec<Version>>>,
    view: Option<View>,
    viewing: Option<(i64, Receiver<Option<View>>)>,
    /// The text's lines, coloured, and for which look.
    rows: Option<(bool, Vec<LayoutJob>)>,
    /// The first difference is to scroll into sight.
    jump: bool,
    /// The chosen row moved by the keys: it scrolls into sight.
    keyed: bool,
    error: Option<String>,
}

/// "Today 14:32", "Yesterday 09:10", "3 Dec 18:05" (with the year, another
/// year's).
fn when(ms: i64, now: &jiff::Zoned) -> String {
    let Ok(ts) = jiff::Timestamp::from_millisecond(ms) else {
        return "—".into();
    };
    let z = ts.to_zoned(now.time_zone().clone());
    let time = z.strftime("%H:%M");
    if z.date() == now.date() {
        trf!("Today {time}")
    } else if now.yesterday().is_ok_and(|y| y.date() == z.date()) {
        trf!("Yesterday {time}")
    } else if z.year() == now.year() {
        date(&z, "%-d %b %H:%M")
    } else {
        format!("{} {time}", date(&z, "%-d %b %Y"))
    }
}

impl PastVersions {
    pub(crate) fn new(file: &str) -> PastVersions {
        PastVersions {
            file: file.into(),
            lang: Lang::of_file(file).unwrap_or(Lang::Text),
            list: Vec::new(),
            chosen: None,
            rev: None,
            listing: None,
            view: None,
            viewing: None,
            rows: None,
            jump: false,
            keyed: false,
            error: None,
        }
    }

    /// Asks for what's missing and takes in what came. False once there's
    /// nothing to show.
    fn poll(&mut self, app: &App) -> bool {
        let Some(past) = &app.past else { return false };
        let rev = past.rev();
        if self.rev != Some(rev) && self.listing.is_none() {
            self.rev = Some(rev);
            self.listing = Some(past.list(&self.file));
        }
        if let Some(rx) = &self.listing {
            match rx.try_recv() {
                Ok(list) => {
                    self.listing = None;
                    if list.is_empty() {
                        return false;
                    }
                    self.chosen = self
                        .chosen
                        .filter(|c| list.iter().any(|v| v.id == *c))
                        .or(Some(list[0].id));
                    self.list = list;
                    // (The file may be another now, too.)
                    self.viewing = None;
                    self.ask(app);
                }
                Err(TryRecvError::Disconnected) => return false,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some((id, rx)) = &self.viewing {
            match rx.try_recv() {
                Ok(v) => {
                    let id = *id;
                    self.viewing = None;
                    // The same one read again stays where it's scrolled to.
                    self.jump |= self.view.as_ref().is_none_or(|v| v.id != id);
                    self.rows = None;
                    self.view = v;
                }
                Err(TryRecvError::Disconnected) => self.viewing = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        true
    }

    /// Reads the chosen version.
    fn ask(&mut self, app: &App) {
        if let (Some(past), Some(id)) = (&app.past, self.chosen) {
            self.viewing = Some((id, past.view(&self.file, id, app.held_now(&self.file))));
        }
    }

    fn choose(&mut self, app: &App, id: i64) {
        if self.chosen != Some(id) {
            self.chosen = Some(id);
            self.error = None;
            self.ask(app);
        }
    }

    #[cfg(test)]
    pub(crate) fn ready(&self) -> bool {
        self.shown().is_some() && self.viewing.is_none()
    }

    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.list.len()
    }

    /// The chosen version's text, once it's here.
    #[cfg(test)]
    pub(crate) fn shown(&self) -> Option<String> {
        let v = self.view.as_ref().filter(|v| Some(v.id) == self.chosen)?;
        v.text.as_ref().map(|l| l.text.clone())
    }

    pub(crate) fn show(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) -> Done {
        if !self.poll(app) {
            return Done::Close;
        }
        let window = ui.ctx().content_rect().size();
        let height = (window.y - 230.0).clamp(220.0, 480.0);
        let text = self.lang != Lang::Image;
        let width = match text {
            true => (window.x - 104.0).clamp(480.0, 920.0),
            false => 320.0,
        };
        let step = ui.input_mut(|i| {
            let mut key = |k| i.consume_key(Modifiers::NONE, k);
            i32::from(key(Key::ArrowDown)) - i32::from(key(Key::ArrowUp))
        });
        if step != 0
            && let Some(at) = self.list.iter().position(|v| Some(v.id) == self.chosen)
        {
            let to = (at as i32 + step).clamp(0, self.list.len() as i32 - 1);
            self.keyed = true;
            self.choose(app, self.list[to as usize].id);
        }
        let mut done = Done::Keep;
        let name = self.file.rsplit('/').next().unwrap_or(&self.file).to_string();
        let title = trf!("Past versions of {name}");
        // (A long name ends in "…", clear of the ×.)
        let title = elide(ui, &title, width - 50.0);
        if frame(ui, t, &title, width, |ui| {
            let (all, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            let side = match text {
                true => Rect::from_min_size(all.min, vec2(SIDE, height)),
                false => all,
            };
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(side));
            self.versions(&mut child, app, t);
            if text {
                let pane = Rect::from_min_max(pos2(side.right() + 14.0, all.top()), all.max);
                ui.painter().rect_filled(pane, CornerRadius::same(12), t.bg);
                let inner = pane.shrink2(vec2(0.0, 8.0));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
                child.set_clip_rect(inner.intersect(ui.clip_rect()));
                self.text(&mut child, t);
            }
            footer_rule(ui, t);
            ui.allocate_ui_with_layout(
                vec2(width, 32.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    let view = self.view.as_ref().filter(|v| Some(v.id) == self.chosen);
                    let on = view.is_some_and(|v| !v.same) && self.viewing.is_none();
                    if w::button(ui, w::Kind::Primary, on, None, trc("version", "Restore")).clicked()
                        && let Some(v) = view
                    {
                        match app.restore_version(&self.file, v.bytes.clone()) {
                            Ok(()) => done = Done::Close,
                            Err(e) => self.error = Some(e),
                        }
                    }
                    if w::secondary(ui, tr("Cancel")).clicked() {
                        done = Done::Close;
                    }
                    if let Some(e) = &self.error {
                        let e = egui::RichText::new(trm(e)).font(theme::regular(12.5)).color(t.warn);
                        ui.add(egui::Label::new(e).truncate());
                    }
                },
            );
        }) {
            done = Done::Close;
        }
        done
    }

    fn versions(&mut self, ui: &mut Ui, app: &App, t: &Theme) {
        let now = jiff::Zoned::now();
        let mut pick = None;
        egui::ScrollArea::vertical()
            .id_salt("past-versions")
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for v in &self.list {
                    let on = Some(v.id) == self.chosen;
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                    let hov = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::MICRO);
                    let bg = match on {
                        true => t.accent_soft(),
                        false => motion::with_alpha(t.hover_wash(), hov),
                    };
                    let p = ui.painter();
                    p.rect_filled(r, CornerRadius::same(7), bg);
                    p.text(
                        pos2(r.left() + 12.0, r.center().y),
                        Align2::LEFT_CENTER,
                        when(v.at, &now),
                        theme::medium(13.0),
                        if on { t.accent } else { t.text },
                    );
                    if v.agent {
                        let at = Rect::from_center_size(pos2(r.right() - 18.0, r.center().y), vec2(22.0, 22.0));
                        p.text(
                            at.center(),
                            Align2::CENTER_CENTER,
                            ph::ROBOT,
                            theme::regular(15.0),
                            if on { t.accent } else { t.text3 },
                        );
                        ui.interact(at, resp.id.with("agent"), Sense::hover())
                            .tip(tr("Replaced by the agent"));
                    }
                    if on && std::mem::take(&mut self.keyed) {
                        ui.scroll_to_rect(r, None);
                    }
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        pick = Some(v.id);
                    }
                }
            });
        if let Some(id) = pick {
            self.choose(app, id);
        }
    }

    fn text(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(v) = self.view.as_ref().filter(|v| Some(v.id) == self.chosen) else {
            if self.viewing.is_some() || self.listing.is_some() {
                let at = Rect::from_center_size(ui.max_rect().center(), vec2(32.0, 32.0));
                w::paint_spinner(ui, at, t.text3);
            }
            return;
        };
        let Some(lines) = &v.text else { return };
        if self.rows.as_ref().is_none_or(|(dark, _)| *dark != t.dark) {
            let lang = if lines.text.len() > COLOURED {
                Lang::Text
            } else {
                self.lang
            };
            let rows = match lines.text.len() > COLOURED {
                true => Vec::new(),
                false => cut(&highlight(&lines.text, lang, t, FontId::monospace(SIZE)), &lines.at),
            };
            self.rows = Some((t.dark, rows));
        }
        let rows = self.rows.as_ref().map_or(&[][..], |r| &r.1);
        let c = code_colors(t);
        let char_w = ui.fonts_mut(|f| f.glyph_width(&FontId::monospace(SIZE), '0'));
        let gutter = lines.at.len().to_string().len() as f32 * char_w + 28.0;
        let wide = gutter + lines.widest.min(LONG) as f32 * char_w + 24.0;
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut area = egui::ScrollArea::both().id_salt("past-text").auto_shrink([false; 2]);
        if std::mem::take(&mut self.jump) {
            let y = first(lines).map_or(0.0, |l| (l as f32 - 4.0).max(0.0) * LINE);
            area = area.vertical_scroll_offset(y).horizontal_scroll_offset(0.0);
        }
        let lit = t.pos.gamma_multiply(0.16);
        area.show_rows(ui, LINE, lines.at.len(), |ui, seen| {
            let full = wide.max(ui.available_width());
            for l in seen {
                let (r, _) = ui.allocate_exact_size(vec2(full, LINE), Sense::hover());
                let p = ui.painter();
                if lines.marks.lit[l] {
                    p.rect_filled(r, CornerRadius::ZERO, lit);
                }
                p.text(
                    pos2(r.left() + gutter - 14.0, r.center().y),
                    Align2::RIGHT_CENTER,
                    (l + 1).to_string(),
                    FontId::monospace(11.0),
                    c.dim,
                );
                let job = match rows.get(l) {
                    Some(j) => j.clone(),
                    None => {
                        let s = &lines.text[lines.at[l].clone()];
                        let end = s.char_indices().nth(LONG).map_or(s.len(), |(i, _)| i);
                        LayoutJob::simple_singleline(s[..end].into(), FontId::monospace(SIZE), c.text)
                    }
                };
                let g = ui.fonts_mut(|f| f.layout_job(job));
                let at = pos2(r.left() + gutter, r.center().y - g.size().y / 2.0);
                ui.painter().galley(at, g, c.text);
                // Lines the file has now and this doesn't.
                let last = l + 1 == lines.at.len();
                for (gap, y) in [(l, r.top()), (l + 1, r.bottom())] {
                    if lines.marks.gap[gap] && (gap == l || last) {
                        let y = y.clamp(r.top() + 1.0, r.bottom() - 1.0);
                        ui.painter()
                            .hline(r.x_range(), y, Stroke::new(2.0, t.neg.gamma_multiply(0.7)));
                    }
                }
            }
        });
    }
}

/// The first line that differs.
fn first(lines: &Lines) -> Option<usize> {
    let lit = lines.marks.lit.iter().position(|x| *x);
    let gap = lines.marks.gap.iter().position(|x| *x);
    lit.into_iter().chain(gap).min()
}

/// Cuts a coloured text into its lines (`at`: each one's place in it).
fn cut(job: &LayoutJob, at: &[std::ops::Range<usize>]) -> Vec<LayoutJob> {
    let mut out = Vec::with_capacity(at.len());
    let mut k = 0;
    for r in at {
        let mut line = LayoutJob::default();
        let text = &job.text[r.clone()];
        let end = r.start + text.char_indices().nth(LONG).map_or(text.len(), |(i, _)| i);
        while k > 0 && job.sections.get(k).is_none_or(|s| s.byte_range.start.0 > r.start) {
            k -= 1;
        }
        while let Some(s) = job.sections.get(k) {
            let (from, to) = (s.byte_range.start.0.max(r.start), s.byte_range.end.0.min(end));
            if from < to {
                line.append(&job.text[from..to], 0.0, s.format.clone());
            }
            if s.byte_range.end.0 >= end {
                break;
            }
            k += 1;
        }
        out.push(line);
    }
    out
}

fn elide(ui: &Ui, text: &str, width: f32) -> String {
    let wide = |s: &str| {
        let g = ui
            .painter()
            .layout_no_wrap(s.to_string(), theme::semibold(17.0), egui::Color32::WHITE);
        g.size().x
    };
    if wide(text) <= width {
        return text.into();
    }
    let mut s = text.to_string();
    while s.pop().is_some() && wide(&format!("{s}…")) > width {}
    format!("{s}…")
}

impl App {
    pub(crate) fn open_past(&mut self, file: &str) {
        self.modal = Some(super::Modal::Versions(Box::new(PastVersions::new(file))));
        self.egui_ctx.request_repaint();
    }

    /// The menus' "Past versions", dimmed for a file without any.
    pub(crate) fn past_item(&self, ui: &mut Ui, t: &Theme, file: &str) -> bool {
        let on = self.has_past(file);
        let icon = Some(ph::CLOCK_COUNTER_CLOCKWISE);
        let r = w::menu_row(ui, t, icon, tr("Past versions"), "", false, on);
        if on && r.clicked() {
            ui.close();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_read_as_words() {
        let now: jiff::Zoned = "2026-12-31T15:00:00+01:00[Europe/Berlin]".parse().unwrap();
        let at = |s: &str| when(s.parse::<jiff::Timestamp>().unwrap().as_millisecond(), &now);
        assert_eq!(at("2026-12-31T13:32:10Z"), "Today 14:32");
        assert_eq!(at("2026-12-30T22:59:00Z"), "Yesterday 23:59");
        assert_eq!(at("2026-12-03T17:05:00Z"), "3 Dec 18:05");
        assert_eq!(at("2025-12-31T13:32:00Z"), "31 Dec 2025 14:32");
    }

    #[test]
    fn a_coloured_text_is_cut_into_its_lines() {
        let text = "a = \"é\r\n\n// `x\nb(1)";
        let t = Theme::by_name("Tern Dark");
        let job = highlight(text, Lang::Pine, &t, FontId::monospace(SIZE));
        let mut at = Vec::new();
        let mut from = 0;
        for l in text.split('\n') {
            at.push(from..from + l.trim_end_matches('\r').len());
            from += l.len() + 1;
        }
        let got: Vec<String> = cut(&job, &at).into_iter().map(|j| j.text).collect();
        assert_eq!(got, ["a = \"é", "", "// `x", "b(1)"]);
    }
}
