//! Scripts that were to go on the chart and don't work yet. They aren't
//! added: the Editor opens on the error instead, and Problems keeps it
//! until the script works.

use super::{base_name, error_line};
use crate::app::App;
use crate::i18n::msg;

impl App {
    /// Whether this chart runs the script.
    pub(super) fn runs_here(&self, file: &str) -> bool {
        self.scripts.iter().any(|r| r.file == file && r.uid.is_some())
    }

    /// What's wrong with a script: the one on the chart, or one that
    /// couldn't be added.
    pub(super) fn script_error(&self, file: &str) -> Option<String> {
        match self.scripts.iter().find(|r| r.file == file) {
            Some(r) => r.error.clone(),
            None => self.editor.broken.get(file).cloned(),
        }
    }

    /// Opens the Editor at the error of a script that wasn't added, with
    /// Problems open. False when there's none.
    pub(crate) fn show_broken(&mut self, file: &str) -> bool {
        let Some(e) = self.script_error(file).filter(|_| !self.runs_here(file)) else {
            return false;
        };
        self.open_in_editor(file);
        let ed = &mut self.editor;
        ed.started = true;
        ed.panel_open = true;
        ed.panel_tab = 0;
        if let (Some(line), Some(d)) = (error_line(&e, file), ed.docs.get_mut(ed.active)) {
            d.jump = Some(line.saturating_sub(1));
        }
        let name = base_name(file);
        ed.status = msg!("{name} wasn't added to the chart: it has an error.");
        self.layout.tab = Some(crate::shell::Tab::Editor);
        true
    }

    /// Checks those scripts again after a save (theirs, or of a library
    /// they import).
    pub(super) fn recheck_broken(&mut self) {
        let files: Vec<String> = self.editor.broken.keys().cloned().collect();
        let dir = self.scripts_dir();
        for f in files {
            let r = crate::pine_host::instance_for_file(
                &dir,
                &f,
                &self.chart.symbol,
                &Default::default(),
                &Default::default(),
            );
            match r {
                Ok(_) => self.editor.broken.remove(&f),
                Err(e) => self.editor.broken.insert(f, e),
            };
        }
    }
}
