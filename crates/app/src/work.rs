//! What a workspace has open besides its charts: the Editor's files and the
//! agent's chat. Each workspace keeps its own, so one can be a script and
//! another a chat, with or without charts on the desk. The files themselves
//! are open once (`Editor::docs`); those only other workspaces show wait in
//! `Editor::aside`, unsaved changes and all.

use crate::app::App;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Work {
    /// The Editor's tabs, by their keys, and the one shown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The chat (0: none, a new one's box). None before the chats were
    /// first read: whichever is open then stays.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat: Option<u64>,
}

impl Work {
    /// Nothing open yet.
    pub(crate) fn clean() -> Work {
        Work {
            chat: Some(0),
            ..Default::default()
        }
    }

    pub(crate) fn is_clean(&self) -> bool {
        self.files.is_empty() && self.chat.unwrap_or(0) == 0
    }
}

impl App {
    /// The shown workspace's.
    pub(crate) fn work_now(&self) -> Work {
        let (files, file) = self.editor.open_files();
        Work {
            files,
            file,
            chat: self.claude.chat_shown(),
        }
    }

    /// Opens what a workspace had open. Files that are gone are left out.
    pub(crate) fn show_work(&mut self, w: &Work) {
        if self.work_now() == *w {
            return;
        }
        self.show_files(&w.files, w.file.as_deref());
        if let Some(id) = w.chat {
            self.claude.show_chat(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::drive::Driver;

    /// Each workspace has its own files open; one with unsaved changes
    /// keeps them while another is shown, and they're there after a restart.
    #[test]
    fn each_workspace_keeps_its_own_files() {
        let mut d = Driver::new("ws-files");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        for f in ["one.pine", "two.pine", "three.pine"] {
            std::fs::write(root.join(f), "//@version=6\n").unwrap();
        }
        let open = |d: &Driver| d.app.work_now().files;
        d.app.open_in_editor("one.pine");
        d.app.open_in_editor("two.pine");
        // Beside charts it starts with what was open.
        d.app.new_workspace();
        assert!(d.app.modal.is_none(), "nothing is asked");
        assert_eq!(open(&d), ["one.pine", "two.pine"]);
        d.app.open_in_editor("three.pine");
        let a = d.app.editor.active;
        d.app.editor.docs[a].text.push_str("plot(close)\n");
        d.app.switch_workspace(0);
        d.frame(vec![]);
        assert_eq!(open(&d), ["one.pine", "two.pine"]);
        assert_eq!(d.app.work_now().file.as_deref(), Some("two.pine"));
        d.app.switch_workspace(1);
        d.frame(vec![]);
        let doc = d.app.editor.doc().unwrap();
        assert!(doc.key == "three.pine" && doc.dirty(), "as it was left");
        assert!(d.app.save_script());

        d.app.switch_workspace(0);
        d.app.on_exit_for_tests();
        let dir = d.dir.clone();
        std::mem::forget(d);
        let mut d = Driver::open(dir);
        assert_eq!(open(&d), ["one.pine", "two.pine"]);
        d.app.switch_workspace(1);
        assert_eq!(open(&d), ["one.pine", "two.pine", "three.pine"]);
        std::fs::remove_file(root.join("one.pine")).unwrap();
        d.app.switch_workspace(0);
        assert_eq!(open(&d), ["two.pine"], "the one that's gone is left out");
        assert_eq!(d.app.panics, 0);
    }

    /// Unsaved changes in a workspace that isn't shown are asked about on
    /// the way out too.
    #[test]
    fn unsaved_files_elsewhere_are_not_lost() {
        let mut d = Driver::new("ws-files-unsaved");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("one.pine"), "//@version=6\n").unwrap();
        d.app.new_workspace();
        d.app.open_in_editor("one.pine");
        d.app.editor.docs[0].text.push('x');
        d.app.switch_workspace(0);
        assert!(d.app.editor.docs.is_empty());
        assert_eq!(d.app.editor.unsaved_aside(), 1);
        d.app.editor.gather_unsaved();
        assert!(d.app.editor.docs[0].dirty());
    }
}
