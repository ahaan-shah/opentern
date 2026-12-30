//! What isn't shown as text: pictures here, CSV files as tables in
//! `table.rs`. (Markdown is shown as it's written: `live.rs`.)

use egui::{Rect, Ui};

use crate::app::App;
use crate::scripting::Lang;
use crate::theme::Theme;

/// The kinds that have a view of their own.
pub(crate) fn renders(lang: Lang) -> bool {
    matches!(lang, Lang::Csv | Lang::Image)
}

impl App {
    /// The open picture, in `rect`.
    pub(super) fn preview_view(&mut self, ui: &mut Ui, t: &Theme, rect: Rect) {
        let Some(d) = self.editor.doc() else { return };
        let path = self.scripts_dir().join(&d.key);
        self.editor.live.picture(ui, t, rect, &path);
    }
}
