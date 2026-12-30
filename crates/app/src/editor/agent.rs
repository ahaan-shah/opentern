//! The Editor's tabs for the agent: what's open, opening, switching and
//! closing. One with unsaved changes stays open until the user has said
//! what becomes of them.

use super::ask::Closing;
use super::base_name;
use crate::app::App;
use crate::claude::control::{list, norm, st};
use crate::claude::tools::{error, pretty, text};
use crate::desk::Piece;
use crate::scripting::Lang;
use crate::shell::Tab;
use serde_json::{Value, json};

const EDITOR: Piece = Piece::Tab(Tab::Editor);

impl App {
    /// Opens a file of the scripts folder's explorer in the Editor's front
    /// tab. Its name there, or why it isn't open.
    pub(crate) fn opened_in_editor(&mut self, file: &str) -> Result<String, String> {
        let key = match self.doc_index(file) {
            Some(_) => file.to_string(),
            None => self
                .script_at(file)
                .ok_or_else(|| format!("There's no {file} in the scripts folder."))?,
        };
        if Lang::of_file(&key).is_none() {
            return Err(format!("The Editor doesn't open files like {key}."));
        }
        self.open_in_editor(&key);
        match self.editor.doc() {
            Some(d) if d.key == key => Ok(key),
            _ => Err(match self.editor.status.is_empty() {
                true => format!("{key} couldn't be opened."),
                false => self.editor.status.clone(),
            }),
        }
    }

    pub(crate) fn tool_open_in_editor(&mut self, a: &Value) -> Value {
        let file = self.script_arg(a);
        let file = match self.opened_in_editor(&file) {
            Ok(f) => f,
            Err(e) => return error(e),
        };
        if let Err(e) = self.reveal(EDITOR) {
            return error(format!(
                "{file} has a tab in the Editor, but the user can't see it. {e}"
            ));
        }
        text(match self.on_desk(EDITOR) {
            true => format!("{file} is open in the Editor."),
            false => format!(
                "{file} is open in the Editor, over the desk, which doesn't have it (desk fold Editor puts it away)."
            ),
        })
    }

    pub(crate) fn tool_editor(&mut self, chat: u64, a: &Value) -> Value {
        match norm(st(a, "action")).as_str() {
            "" | "list" | "get" | "tabs" => pretty(&self.tabs_json()),
            "open" => self.tool_open_in_editor(a),
            "switch" | "activate" | "show" => match self.tab_named(st(a, "file")) {
                Ok(i) => {
                    self.editor.active = i;
                    self.agent_opens(chat, EDITOR);
                    text(format!("{} is the Editor's front tab.", self.editor.docs[i].title))
                }
                Err(e) => error(e),
            },
            "close" => self.close_tabs(a),
            o => error(format!("No action \"{o}\": list, open, switch or close.")),
        }
    }

    fn tabs_json(&self) -> Value {
        let unsaved = self.unsaved_files();
        let tabs = self.editor.docs.iter().enumerate().map(|(i, d)| {
            let mut o = json!({"file": d.key});
            if d.title != base_name(&d.key) {
                o["title"] = json!(d.title);
            }
            for (k, on) in [
                ("in_front", i == self.editor.active),
                ("unsaved", unsaved.contains(&i)),
                ("read_only", d.readonly),
            ] {
                if on {
                    o[k] = json!(true);
                }
            }
            o
        });
        let mut o = json!({"tabs": tabs.collect::<Vec<_>>()});
        if let Some(why) = self.covered(EDITOR) {
            o["the_user_cant_see_the_editor"] = json!(why);
        }
        o
    }

    /// The open tab a call names, by its file's path, name or title.
    fn tab_named(&self, name: &str) -> Result<usize, String> {
        let docs = &self.editor.docs;
        let open = || docs.iter().map(|d| d.key.as_str()).collect::<Vec<_>>().join(", ");
        if name.is_empty() {
            return Err(format!("Say which file. Open: {}.", open()));
        }
        let key = self.script_arg(&json!({"file": name}));
        if let Some(i) = self.doc_index(&key).or_else(|| self.doc_index(name)) {
            return Ok(i);
        }
        let is = |s: &str| s.eq_ignore_ascii_case(name);
        let like: Vec<usize> = (0..docs.len())
            .filter(|&i| is(base_name(&docs[i].key)) || is(&docs[i].title))
            .collect();
        match like[..] {
            [i] => Ok(i),
            [] if docs.is_empty() => Err(format!("{name} isn't open: the Editor has no tabs.")),
            [] => Err(format!("{name} isn't open. Open: {}.", open())),
            _ => Err(format!(
                "Several open files are called {name}: give the path. Open: {}.",
                open()
            )),
        }
    }

    fn close_tabs(&mut self, a: &Value) -> Value {
        let mut names = list(a, "files");
        if !st(a, "file").is_empty() {
            names.push(st(a, "file").to_string());
        }
        let front = self.editor.doc().map(|d| d.key.clone());
        let word = match &names[..] {
            [one] => norm(one),
            _ => String::new(),
        };
        let keys: Vec<String> = match word.as_str() {
            "all" | "others" => {
                let docs = self.editor.docs.iter().map(|d| d.key.clone());
                docs.filter(|k| word == "all" || Some(k) != front.as_ref()).collect()
            }
            _ if names.is_empty() => return error("Say which: file, files, or files: \"all\" or \"others\"."),
            _ => {
                let mut keys = Vec::new();
                for n in &names {
                    match self.tab_named(n) {
                        Ok(i) => keys.push(self.editor.docs[i].key.clone()),
                        // Nothing closes on a wrong name.
                        Err(e) => return error(format!("Nothing was closed: {e}")),
                    }
                }
                keys
            }
        };
        let say = norm(st(a, "unsaved"));
        if !matches!(say.as_str(), "" | "keep" | "save" | "discard") {
            return error("unsaved is save or discard, as the user said (none: those tabs stay open).");
        }
        let (mut closed, mut kept, mut failed) = (Vec::new(), Vec::new(), Vec::new());
        for key in keys {
            let Some(i) = self.doc_index(&key) else { continue };
            if self.typing_view(&key).is_some() {
                failed.push(format!("{key} (it's being written)"));
                continue;
            }
            let ctx = self.egui_ctx.clone();
            self.editor.docs[i].commit_cell(&ctx);
            self.editor.docs[i].poll_table(&ctx, true);
            if self.unsaved_files().contains(&i) {
                let gone = match say.as_str() {
                    "discard" => true,
                    "save" => self.save_doc(i),
                    _ => self.editor.autosave && self.autosave_file(i),
                };
                if !gone {
                    match say.as_str() {
                        "save" => failed.push(format!("{key} ({})", self.editor.status)),
                        _ => kept.push(key),
                    }
                    continue;
                }
            }
            // (The user was being asked about it.)
            if self.editor.closing == Some(Closing::File(key.clone())) {
                self.editor.closing = None;
            }
            self.close_doc(i);
            closed.push(key);
        }
        if let Some(i) = front.and_then(|k| self.doc_index(&k)) {
            self.editor.active = i;
        }
        self.egui_ctx.request_repaint();
        let mut said = Vec::new();
        if !closed.is_empty() {
            said.push(format!(
                "Closed {} (the files stay in the scripts folder).",
                closed.join(", ")
            ));
        }
        if !kept.is_empty() {
            said.push(format!(
                "Still open, with unsaved changes: {}. Ask the user whether to save or discard them, then close with unsaved: save or discard.",
                kept.join(", ")
            ));
        }
        if !failed.is_empty() {
            said.push(format!("Still open: {}.", failed.join(", ")));
        }
        match (closed.is_empty(), said.is_empty()) {
            (_, true) => text("There was nothing to close."),
            (true, _) => error(said.join(" ")),
            _ => text(said.join(" ")),
        }
    }
}
