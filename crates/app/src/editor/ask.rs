//! What the Editor asks over itself: "Delete …?", what to do with unsaved
//! changes (closing a file, or Opentern), and which kind of file Ctrl T
//! makes. And saving files by themselves (Settings → Editor).

use super::{NewKind, base_name, code_colors, file_icon, lang_name};
use crate::app::App;
use crate::i18n::{msg, tr, trf};
use crate::scripting::Lang;
use crate::theme::{self, Theme};
use crate::widgets::{self as w, Kind};
use egui::{Align2, Color32, CornerRadius, Id, Key, Modifiers, Rect, Sense, Ui, pos2, vec2};

/// Settings → Editor: save files by themselves, and what Ctrl T makes (a
/// file ending; nothing asks).
pub(crate) const AUTOSAVE: &str = "editor_autosave";
pub(crate) const NEW_FILE: &str = "editor_new_file";

/// A file saves itself once nothing was typed for this long (seconds).
const QUIET: f64 = 1.0;

/// What a new file can be, as asked: notes first.
pub(crate) const NEW: [Lang; 8] = [
    Lang::Markdown,
    Lang::Text,
    Lang::Csv,
    Lang::Pine,
    Lang::Python,
    Lang::Luau,
    Lang::Js,
    Lang::Ts,
];

/// What's closing with unsaved changes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Closing {
    /// A file (its key).
    File(String),
    /// Opentern.
    App,
}

/// What an answer does.
#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Cancel,
    /// A button, counted from the right.
    Button(usize),
}

/// A question over `over` (the editor, or the window), the rest dimmed. Its
/// buttons go from the right, then Cancel. Esc or a click beside it cancels;
/// `enter`: Enter presses the first.
#[allow(clippy::too_many_arguments)]
fn ask(
    ctx: &egui::Context,
    t: &Theme,
    id: Id,
    over: Rect,
    title: &str,
    text: &str,
    buttons: &[(Kind, &str)],
    enter: bool,
) -> Option<Answer> {
    let mut answer = None;
    if dimmed(ctx, t, id, over) {
        answer = Some(Answer::Cancel);
    }
    // The dialog's padding is 22 a side; keep 16 clear of the edges.
    let width = (over.width() - 44.0 - 32.0).clamp(200.0, 400.0);
    let closed = card(ctx, t, id, over, title, width, |ui| {
        if text.is_empty() {
            ui.add_space(4.0);
        } else {
            ui.label(egui::RichText::new(text).color(t.text2));
            ui.add_space(16.0);
        }
        // A fixed-size row: a bare right-to-left layout takes the whole
        // height.
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), 32.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                for (i, (kind, label)) in buttons.iter().enumerate() {
                    if w::button(ui, *kind, true, None, label).clicked() {
                        answer = Some(Answer::Button(i));
                    }
                }
                if w::secondary(ui, tr("Cancel")).clicked() {
                    answer = Some(Answer::Cancel);
                }
            },
        );
    });
    let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    if closed || key(Key::Escape) {
        answer = Some(Answer::Cancel);
    } else if enter && key(Key::Enter) {
        answer = Some(Answer::Button(0));
    }
    answer
}

/// Dims `over`, which takes no clicks meanwhile. Whether it was clicked.
fn dimmed(ctx: &egui::Context, t: &Theme, id: Id, over: Rect) -> bool {
    egui::Area::new(id.with("dim"))
        .order(egui::Order::Middle)
        .fixed_pos(over.min)
        .show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(over.size(), Sense::click());
            let a = if t.dark { 150 } else { 70 };
            ui.painter()
                .rect_filled(r, CornerRadius::ZERO, Color32::from_black_alpha(a));
            resp
        })
        .inner
        .clicked()
}

/// A dialog in the middle of `over`. Whether its × was pressed.
fn card(
    ctx: &egui::Context,
    t: &Theme,
    id: Id,
    over: Rect,
    title: &str,
    width: f32,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let mut close = false;
    egui::Area::new(id)
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_CENTER)
        .fixed_pos(over.center())
        .constrain_to(over)
        .show(ctx, |ui| {
            crate::dialogs::dialog_frame(t).show(ui, |ui| {
                let slots = crate::dialogs::sheen_slots(ui);
                close = crate::dialogs::frame(ui, t, title, width, body);
                crate::dialogs::finish_sheen(ui, t, &slots);
            });
        });
    close
}

impl super::Editor {
    /// What the Editor's stills open (`OPENTERN_STILL`), over the file open.
    pub(crate) fn still(&mut self, what: &str) {
        if what == "new-file" {
            self.new_pick = Some(0);
        } else if what == "picture-edges" {
            self.live.edges = true;
        } else if let Some(d) = self.docs.get_mut(self.active) {
            d.text.push_str("\nNot saved yet.\n");
            self.closing = Some(match what {
                "unsaved:app" => Closing::App,
                _ => Closing::File(d.key.clone()),
            });
        }
    }
}

impl App {
    /// Something is being asked over the editor, which takes no input then.
    pub(super) fn editor_asks(&self) -> bool {
        let e = &self.editor;
        e.confirm_delete.is_some() || !e.confirm_many.is_empty() || e.closing.is_some() || e.new_pick.is_some()
    }

    /// The questions over the editor.
    pub(super) fn editor_questions(&mut self, ui: &mut Ui, t: &Theme, over: Rect) {
        self.delete_prompt(ui, t, over);
        self.new_file_prompt(ui, t, over);
        if let Some(c @ Closing::File(_)) = self.editor.closing.clone() {
            self.unsaved_prompt(ui.ctx(), t, over, c);
        }
    }

    /// "Delete …?" over the editor (and only the editor): a script on a
    /// chart is about to be deleted. Its Delete takes it off every chart
    /// first.
    fn delete_prompt(&mut self, ui: &mut Ui, t: &Theme, over: Rect) {
        let many = self.editor.confirm_many.clone();
        let file = match (&self.editor.confirm_delete, many.len()) {
            (_, 2..) => String::new(),
            (Some(f), _) => f.clone(),
            (None, _) => return,
        };
        let name = base_name(&file);
        // Several: only a line when one is on a chart.
        let (title, text) = if many.len() < 2 {
            let text = tr("It's on the chart. Deleting it takes it off the chart too.");
            (trf!("Delete {name}?"), text)
        } else if many.iter().any(|f| self.script_on_a_chart(f)) {
            let text = tr("Some are on the chart. Deleting them takes them off the chart too.");
            (trf!("Delete {} items?", many.len()), text)
        } else {
            (trf!("Delete {} items?", many.len()), "")
        };
        let id = Id::new("delete-script-prompt");
        let buttons = [(Kind::Danger, tr("Delete"))];
        let Some(answer) = ask(ui.ctx(), t, id, over, &title, text, &buttons, false) else {
            return;
        };
        self.editor.confirm_delete = None;
        self.editor.confirm_many.clear();
        if answer == Answer::Cancel {
            return;
        }
        if many.len() > 1 {
            self.delete_rows(&many);
        } else {
            self.delete_script_everywhere(&file);
        }
    }

    /// Files with changes that aren't on disk, by their place in the tabs.
    pub(super) fn unsaved_files(&self) -> Vec<usize> {
        let docs = self.editor.docs.iter().enumerate();
        docs.filter(|(_, d)| d.dirty() && d.lang != Lang::Image && self.typing_view(&d.key).is_none())
            .map(|(i, _)| i)
            .collect()
    }

    /// Closes a file; with unsaved changes it asks first (or saves them,
    /// when files save themselves).
    pub(super) fn close_or_ask(&mut self, i: usize) {
        let ctx = self.egui_ctx.clone();
        let Some(d) = self.editor.docs.get_mut(i) else { return };
        // What's being typed in a cell counts.
        d.commit_cell(&ctx);
        d.poll_table(&ctx, true);
        let key = d.key.clone();
        if !self.unsaved_files().contains(&i) || (self.editor.autosave && self.autosave_file(i)) {
            self.close_doc(i);
        } else {
            self.editor.active = i;
            self.editor.closing = Some(Closing::File(key));
        }
    }

    /// "Save changes to …?": Save, Don't save or Cancel.
    fn unsaved_prompt(&mut self, ctx: &egui::Context, t: &Theme, over: Rect, what: Closing) {
        let files: Vec<String> = match &what {
            Closing::File(f) => vec![f.clone()],
            Closing::App => {
                let keys = self.unsaved_files().into_iter();
                keys.map(|i| self.editor.docs[i].key.clone()).collect()
            }
        };
        let (title, text) = if let [f] = &files[..] {
            let name = base_name(f);
            let text = tr("Your changes will be lost if you don't save them.").to_string();
            (trf!("Save changes to {name}?"), text)
        } else {
            let mut names: Vec<&str> = files.iter().take(6).map(|f| base_name(f)).collect();
            if files.len() > names.len() {
                names.push("…");
            }
            (trf!("Save changes to {} files?", files.len()), names.join(", "))
        };
        let save = if files.len() > 1 { tr("Save all") } else { tr("Save") };
        let buttons = [(Kind::Primary, save), (Kind::Danger, tr("Don't save"))];
        let id = Id::new("unsaved-prompt");
        let Some(answer) = ask(ctx, t, id, over, &title, &text, &buttons, true) else {
            return;
        };
        self.editor.closing = None;
        if answer == Answer::Cancel {
            self.updater.stay();
            return self.back_from_asking();
        }
        for f in &files {
            let Some(i) = self.doc_index(f) else { continue };
            if answer == Answer::Button(0) && !self.save_doc(i) {
                // It stays open, with why in the status bar; on the way out
                // that could be out of sight.
                if what == Closing::App {
                    self.updater.stay();
                    let why = self.editor.status.clone();
                    self.notify(crate::icons::ph::WARNING, base_name(f), &why, None);
                }
                return;
            }
        }
        match what {
            Closing::File(f) => {
                if let Some(i) = self.doc_index(&f) {
                    self.close_doc(i);
                    self.focus_code(ctx);
                }
            }
            Closing::App => {
                self.editor.leaving = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// The open file is ready to type in.
    pub(super) fn focus_code(&self, ctx: &egui::Context) {
        if let Some(d) = self.editor.doc() {
            ctx.memory_mut(|m| m.request_focus(Id::new(("code", &d.key))));
        }
    }

    /// Opentern is asked to close (its ×, the system, an update): with
    /// unsaved files it stays, and asks.
    pub(crate) fn hold_for_unsaved(&mut self, ctx: &egui::Context) {
        if self.editor.leaving || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        self.gather_for_leaving();
        for d in &mut self.editor.docs {
            d.commit_cell(ctx);
            d.poll_table(ctx, true);
        }
        if self.editor.autosave {
            for i in self.unsaved_files() {
                self.autosave_file(i);
            }
        }
        if self.unsaved_files().is_empty() {
            return self.back_from_asking();
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        self.editor.closing = Some(Closing::App);
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
    }

    /// Every window's and workspace's unsaved files, to this Editor: they're
    /// asked about together.
    pub(crate) fn gather_for_leaving(&mut self) {
        self.back_from_asking();
        let mut had = Vec::new();
        self.each_desk(|a| {
            had.push(a.work_now());
            if a.desks.who.is_some() {
                a.show_files(&[], None);
            }
        });
        self.editor.had = had;
        self.editor.gather_unsaved();
    }

    /// The files gathered to be asked about go back to the windows and the
    /// workspaces they're from.
    pub(crate) fn back_from_asking(&mut self) {
        let had = std::mem::take(&mut self.editor.had);
        if had.is_empty() {
            return;
        }
        let mut had = had.into_iter();
        self.each_desk(|a| {
            if let Some(w) = had.next() {
                a.show_files(&w.files, w.file.as_deref());
            }
        });
    }

    /// The question on the way out, over the whole window.
    pub(crate) fn leaving_prompt(&mut self, ctx: &egui::Context, t: &Theme) {
        if self.editor.closing == Some(Closing::App) {
            if self.unsaved_files().is_empty() {
                self.editor.closing = None;
                return self.back_from_asking();
            }
            self.unsaved_prompt(ctx, t, ctx.content_rect(), Closing::App);
        }
    }

    pub(crate) fn asks_to_leave(&self) -> bool {
        self.editor.closing == Some(Closing::App)
    }

    /// Saves a file by itself, unless it changed on disk meanwhile (then
    /// it's for the user to say).
    pub(super) fn autosave_file(&mut self, i: usize) -> bool {
        let d = &self.editor.docs[i];
        let path = self.scripts_dir().join(&d.key);
        let on_disk = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if on_disk.is_none() || on_disk != d.mtime {
            return false;
        }
        let was = self.editor.status.clone();
        // (A cell being typed in stays open.)
        let saved = self.write_doc(i, opentern_core::versions::By::Auto);
        if saved {
            self.editor.status = was;
        }
        saved
    }

    /// Settings → Editor → Autosave.
    pub(crate) fn autosave_files(&mut self, ctx: &egui::Context) {
        if !self.editor.autosave || self.editor.closing.is_some() {
            return;
        }
        let now = ctx.input(|i| i.time);
        for i in self.unsaved_files() {
            if self.editor.docs[i].same_text() {
                continue;
            }
            let left = self.editor.docs[i].changed + QUIET - now;
            if left > 0.0 {
                ctx.request_repaint_after_secs(left as f32 + 0.02);
            } else if !self.autosave_file(i) {
                // Tried again in a while.
                self.editor.docs[i].changed = now + 10.0;
            }
        }
    }

    /// Ctrl T: a new file of the kind picked in Settings, or asks which.
    pub(super) fn new_file(&mut self, ctx: &egui::Context) {
        match self.editor.new_type {
            Some(lang) => self.make_file(ctx, lang),
            None => {
                let last = NEW.iter().position(|l| Some(*l) == self.editor.new_last);
                self.editor.new_pick = Some(last.unwrap_or(0));
                ctx.memory_mut(|m| m.stop_text_input());
            }
        }
    }

    fn make_file(&mut self, ctx: &egui::Context, lang: Lang) {
        self.editor.new_last = Some(lang);
        self.new_script(lang, NewKind::Indicator);
        // Straight to writing; its name is F2 in the explorer.
        self.editor.renaming = None;
        self.focus_code(ctx);
    }

    /// Which kind of file: arrows and Enter, or a click.
    fn new_file_prompt(&mut self, ui: &mut Ui, t: &Theme, over: Rect) {
        let Some(mut at) = self.editor.new_pick else { return };
        let ctx = ui.ctx().clone();
        let id = Id::new("new-file-prompt");
        let mut picked = None;
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::ArrowDown) {
            at = (at + 1) % NEW.len();
        }
        if key(Key::ArrowUp) {
            at = (at + NEW.len() - 1) % NEW.len();
        }
        if key(Key::Enter) {
            picked = Some(NEW[at]);
        }
        let mut close = key(Key::Escape);
        close |= dimmed(&ctx, t, id, over);
        let moving = ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
        let c = code_colors(t);
        // As many rows as a low panel has room for.
        let rows = ((over.height() - 134.0) / 32.0).clamp(3.0, NEW.len() as f32);
        close |= card(&ctx, t, id, over, tr("New file"), 260.0, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical()
                .max_height(rows.floor() * 32.0)
                .show(ui, |ui| {
                    for (i, lang) in NEW.iter().enumerate() {
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
                        if resp.hovered() && moving {
                            at = i;
                        }
                        let p = ui.painter();
                        if at == i {
                            p.rect_filled(r, CornerRadius::same(7), t.hover_wash());
                            if self.editor.new_pick != Some(at) {
                                resp.scroll_to_me(None);
                            }
                        }
                        let (icon, col) = file_icon(*lang);
                        let y = r.center().y;
                        let put = |x: f32, a: Align2, s: &str, size: f32, c: Color32| {
                            p.text(pos2(x, y), a, s, theme::regular(size), c);
                        };
                        put(r.left() + 18.0, Align2::CENTER_CENTER, icon, 15.0, col);
                        put(r.left() + 36.0, Align2::LEFT_CENTER, lang_name(*lang), 13.0, t.text);
                        put(r.right() - 10.0, Align2::RIGHT_CENTER, lang.ext(), 12.0, c.dim);
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            picked = Some(*lang);
                        }
                    }
                });
        });
        self.editor.new_pick = (!close && picked.is_none()).then_some(at);
        if let Some(lang) = picked {
            self.make_file(&ctx, lang);
        } else if close {
            self.focus_code(&ctx);
        }
    }

    /// Settings → Editor: saving by itself, and what Ctrl T makes.
    pub(crate) fn editor_file_settings(&mut self, ui: &mut Ui, t: &Theme) {
        let mut on = self.editor.autosave;
        w::checkbox(ui, &mut on, tr("Autosave"));
        if on != self.editor.autosave {
            match self.store.set_value(AUTOSAVE, if on { "on" } else { "off" }) {
                Ok(()) => self.editor.autosave = on,
                Err(e) => self.couldnt_save(e),
            }
        }
        ui.add_space(12.0);
        ui.label(
            egui::RichText::new(tr("New file"))
                .font(theme::medium(13.0))
                .color(t.text),
        );
        ui.add_space(6.0);
        let name = |l: Option<Lang>| l.map_or(tr("Ask which type"), lang_name).to_string();
        let was = self.editor.new_type;
        let mut pick = was;
        w::combo("settings-new-file")
            .width(220.0)
            .selected_text(name(was))
            .show_ui(ui, |ui| {
                for l in std::iter::once(None).chain(NEW.map(Some)) {
                    w::option_value(ui, &mut pick, l, name(l));
                }
            });
        if pick != was {
            match self.store.set_value(NEW_FILE, pick.map_or("", Lang::ext)) {
                Ok(()) => self.editor.new_type = pick,
                Err(e) => self.couldnt_save(e),
            }
        }
    }

    /// Reads those settings (at launch).
    pub(crate) fn read_editor_settings(&mut self) {
        self.editor.autosave = self.store.value(AUTOSAVE).as_deref() == Some("on");
        let ext = self.store.value(NEW_FILE).unwrap_or_default();
        self.editor.new_type = NEW.into_iter().find(|l| l.ext() == ext);
    }

    /// Takes the open file's last change back, or puts it in again.
    pub(super) fn undo_code(&mut self, ctx: &egui::Context, redo: bool) {
        let a = self.editor.active;
        let Some(d) = self.editor.docs.get_mut(a) else { return };
        if d.readonly || d.lang == Lang::Image {
            return;
        }
        let id = Id::new(("code", &d.key));
        if self.table_doc().is_some() {
            self.editor.docs[a].undo_table(ctx, redo);
            return ctx.memory_mut(|m| m.request_focus(id));
        }
        let d = &mut self.editor.docs[a];
        let Some(sel) = d.history.step(&mut d.text, redo) else {
            return;
        };
        d.changed = ctx.input(|i| i.time);
        self.editor.complete = None;
        self.select_code(ctx, id, sel);
        if !self.editor.docs[a].preview {
            ctx.memory_mut(|m| m.request_focus(id));
        }
    }

    /// Notes the open file's changes for undo (each frame, before its keys).
    pub(super) fn note_changes(&mut self, ctx: &egui::Context) {
        let a = self.editor.active;
        let Some(d) = self.editor.docs.get(a) else { return };
        // What the agent types is one step, once it's done.
        if d.readonly || d.lang == Lang::Image || self.typing_view(&d.key).is_some() {
            return;
        }
        let sel = self.code_selection(ctx, Id::new(("code", &d.key)));
        let now = ctx.input(|i| i.time);
        let d = &mut self.editor.docs[a];
        if d.history.note(&d.text, sel, now) {
            d.changed = now;
        }
    }

    /// A picture was deleted: the notes that show it no longer do. `lost`:
    /// what each held (`picture_in_notes`).
    pub(super) fn drop_from_notes(&mut self, lost: Vec<(String, Vec<String>)>) {
        for (note, marks) in lost {
            let path = self.scripts_dir().join(&note);
            if let Some(i) = self.doc_index(&note) {
                let d = &mut self.editor.docs[i];
                let clean = !d.dirty();
                d.text = super::live::without(&d.text, &marks).into();
                if clean {
                    self.save_doc(i);
                }
            } else if let Ok(text) = std::fs::read_to_string(&path) {
                let new = super::live::without(&text, &marks);
                if new != text {
                    match super::write_whole(&path, &new) {
                        Ok(()) => self.past_sync(&note),
                        Err(e) => self.editor.status = msg!("Couldn't save: {e}"),
                    }
                }
            }
        }
    }
}
