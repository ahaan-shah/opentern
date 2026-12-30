//! Named chart layouts: the chart (symbol, interval, indicators, style,
//! panes) saved under a name, autosaved, and switchable from the top bar.

use crate::app::App;
use crate::desk::NotDeleted;
use crate::i18n::{msg, nt, tr, trf};
use crate::icons::ph;
use crate::multi::LayoutState;
use crate::saving::Unsaved;
use crate::theme::Theme;
use crate::tip::Tip;
use crate::workspaces::UNTITLED;
use egui::Ui;

/// Settings key: "off" while layouts aren't autosaved.
pub const AUTOSAVE: &str = "layout_autosave";

/// What to do once the Save changes prompt is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    /// Open this saved layout here.
    Open(i64),
    /// A new layout here.
    New,
}

impl App {
    /// Saves the current layout before leaving it, if it's autosaved. False
    /// when that failed: leaving would lose it.
    pub(crate) fn save_if_auto(&mut self) -> bool {
        !self.layout_autosave || self.save_layout_now()
    }

    pub(crate) fn set_layout_autosave(&mut self, on: bool) {
        self.layout_autosave = on;
        self.save_value(AUTOSAVE, if on { "on" } else { "off" });
        if on {
            self.save_layout_now();
            self.save_other_workspaces();
        }
    }

    /// The other workspaces' layouts, as they stand (a change made to
    /// them all, or Autosave turned back on). A layout several have open is
    /// written once: it's the same in all of them.
    pub(crate) fn save_other_workspaces(&mut self) -> bool {
        let mut result = Ok(());
        let mut done = vec![UNTITLED, self.layout_id];
        for (i, w) in self.ws.list.iter().enumerate() {
            if i == self.ws.current || done.contains(&w.layout_id) {
                continue;
            }
            done.push(w.layout_id);
            if let Some(state) = &w.saved
                && let Ok(j) = serde_json::to_string(state)
                && let Err(e) = self.store.save_layout(w.layout_id, &w.layout_name, &j)
            {
                result = Err(e.to_string());
            }
        }
        self.saving(Unsaved::OtherLayouts, result)
    }

    fn chart_json(&self) -> String {
        serde_json::to_string(&self.layout_state()).unwrap_or_default()
    }

    /// The shown workspace has the throwaway Untitled layout.
    pub(crate) fn untitled(&self) -> bool {
        self.layout_id == UNTITLED
    }

    /// Saves the current layout now (an Untitled one isn't a layout yet:
    /// see `save_as_layout`). False when it couldn't be: it stays unsaved,
    /// and autosave tries again.
    pub fn save_layout_now(&mut self) -> bool {
        if self.untitled() {
            return true;
        }
        let j = self.chart_json();
        let result = self.store.save_layout(self.layout_id, &self.layout_name, &j);
        if !self.saving(Unsaved::Layout, result.map_err(|e| e.to_string())) {
            self.save_due();
            return false;
        }
        self.saved_layout = (self.layout_id, self.layout_name.clone(), j);
        self.save_value("layout_id", &self.layout_id.to_string());
        self.mark_clean();
        self.share_layout(true);
        true
    }

    /// Remembers the layout as it is now as having nothing unsaved (just
    /// opened or saved).
    pub(crate) fn mark_clean(&mut self) {
        self.layout_clean = Some(comparable(&self.layout_state()));
    }

    /// With Autosave off: the layout on screen was changed. It must differ
    /// both from how it was when opened or last saved and from its saved
    /// copy (where a chart is scrolled to doesn't count), so what opening
    /// it does by itself (a workspace's charts taking workspace 1's look)
    /// never asks.
    pub(crate) fn layout_unsaved(&self) -> bool {
        // Untitled is thrown away without asking.
        if self.layout_autosave || self.untitled() {
            return false;
        }
        if self.layout_clean.as_ref() == Some(&comparable(&self.layout_state())) {
            return false;
        }
        let saved = self
            .store
            .layout_json(self.layout_id)
            .ok()
            .flatten()
            .and_then(|j| crate::workspaces::parse_layout(&j));
        let Some(mut saved) = saved else { return true };
        if saved.drawings.is_none() {
            saved.drawings = Some(self.legacy_drawings());
        }
        comparable(&saved) != comparable(&self.layout_state())
    }

    /// Opens saved layout `id` here, asking first about unsaved changes
    /// (none are lost while another workspace has the layout open).
    pub fn load_layout(&mut self, id: i64) {
        if id == self.layout_id {
            return;
        }
        if self.layout_unsaved() && !self.layout_elsewhere(self.layout_id) {
            self.modal = Some(crate::dialogs::Modal::SaveChanges(Then::Open(id)));
            return;
        }
        self.open_layout_here(id);
    }

    /// Says that a saved layout can't be opened. It stays in the list as it
    /// is: a newer Opentern may read it.
    pub(crate) fn unreadable_layout(&mut self, name: &str) {
        crate::diag::crumb("a saved layout can't be read");
        self.notify(
            ph::WARNING,
            nt!("Couldn't open this layout"),
            &msg!("{name} is damaged, or saved by a newer Opentern."),
            None,
        );
    }

    /// Opens saved layout `id` in the shown workspace, as it was saved or as
    /// another workspace has it now.
    pub(crate) fn open_layout_here(&mut self, id: i64) {
        let Some(info) = self.store.layouts().iter().find(|l| l.id == id).cloned() else {
            return;
        };
        let Some(state) = self
            .store
            .layout_json(id)
            .ok()
            .flatten()
            .and_then(|j| crate::workspaces::parse_layout(&j))
        else {
            self.unreadable_layout(&info.name);
            return;
        };
        if !self.save_if_auto() {
            return;
        }
        self.share_layout(false);
        let elsewhere = self.layout_open_elsewhere(id);
        // (What that one hasn't saved isn't saved here either.)
        let clean = elsewhere.is_some().then(|| comparable(&state));
        let state = elsewhere.unwrap_or(state);
        self.layout_id = id;
        self.layout_name = info.name;
        self.install_layout(state);
        match clean {
            Some(c) => self.layout_clean = Some(c),
            None => self.mark_clean(),
        }
        self.ws.changed += 1;
    }

    /// After the Save changes prompt: save first or not, then go on (not
    /// when the save failed: the changes would be lost).
    pub(crate) fn after_prompt(&mut self, save: bool, then: Then) {
        if !save {
            self.nothing_unsaved(Unsaved::Layout);
        } else if !self.save_layout_now() {
            return;
        }
        match then {
            Then::Open(id) => self.open_layout_here(id),
            Then::New => self.make_new_layout(),
        }
    }

    /// Opens the saved layout `by` places on from this one (in the layout
    /// menu's order, wrapping round).
    pub fn step_layout(&mut self, by: isize) {
        let ids: Vec<i64> = self.layouts_here().iter().map(|l| l.id).collect();
        let Some(k) = ids.iter().position(|id| *id == self.layout_id) else {
            return;
        };
        let n = ids.len() as isize;
        if n > 1 {
            self.load_layout(ids[(k as isize + by).rem_euclid(n) as usize]);
        }
    }

    /// Saves this workspace's charts as a new layout named `name` (or
    /// "Layout N"), which it then has open: how an Untitled one becomes a
    /// layout.
    pub(crate) fn save_as_layout(&mut self, name: Option<&str>) {
        let name = match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => n.to_string(),
            None => {
                // The next number (past any still used after a delete).
                let here = self.layouts_here();
                let mut names = (here.len() + 1..).map(|n| trf!("Layout {n}"));
                let free = names.find(|n| here.iter().all(|l| l.name != *n));
                free.unwrap_or_default()
            }
        };
        let state = self.layout_state();
        let Some((id, name)) = self.create_layout_with(name, &state) else {
            return;
        };
        self.layout_id = id;
        self.layout_name = name;
        self.save_value("layout_id", &id.to_string());
        self.mark_clean();
        self.ws.changed += 1;
    }

    /// The layout menu's Save layout: an Untitled one becomes a layout.
    pub(crate) fn save_from_menu(&mut self) {
        if self.untitled() {
            self.save_as_layout(None);
        } else {
            self.save_layout_now();
        }
    }

    /// A fresh layout here (asking first about unsaved changes).
    pub fn new_layout(&mut self) {
        if self.layout_unsaved() && !self.layout_elsewhere(self.layout_id) {
            self.modal = Some(crate::dialogs::Modal::SaveChanges(Then::New));
            return;
        }
        self.make_new_layout();
    }

    /// A fresh Untitled layout here, as a new workspace has: nothing is
    /// made until it's saved.
    pub(crate) fn make_new_layout(&mut self) {
        if !self.save_if_auto() {
            return;
        }
        self.share_layout(false);
        let state = self.blank_state();
        self.layout_id = UNTITLED;
        self.layout_name = tr("Untitled").to_string();
        self.install_layout(state);
        self.mark_clean();
        self.ws.changed += 1;
        self.modal = Some(crate::dialogs::Modal::Symbol(crate::dialogs::SymbolSearch::new("")));
    }

    /// A copy of this layout as it is now (drawings too), opened here;
    /// the original stays as it was last saved.
    pub fn copy_layout(&mut self) {
        if self.untitled() {
            self.save_as_layout(None);
            return;
        }
        if !self.save_if_auto() {
            return;
        }
        let name = trf!("{} copy", self.layout_name);
        let state = self.layout_state();
        if let Some((id, name)) = self.create_layout_with(name, &state) {
            self.layout_id = id;
            self.layout_name = name;
            self.mark_clean();
            self.ws.changed += 1;
        }
    }

    pub fn rename_layout(&mut self, name: &str) {
        if self.untitled() {
            self.save_as_layout(Some(name));
            return;
        }
        let was = std::mem::replace(&mut self.layout_name, name.to_string());
        if self.save_layout_now() {
            self.layout_renamed(self.layout_id, name);
        } else {
            self.layout_name = was;
        }
    }

    /// The layout menu in the top bar.
    pub(crate) fn layout_menu(&mut self, ui: &mut Ui, t: &Theme) {
        use crate::widgets as w;
        ui.set_width(270.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        w::menu_heading(ui, t, tr("THIS LAYOUT"));
        // What's typed, kept for the layout it was typed for (another
        // layout, or this one renamed, starts from its own name).
        let id = ui.id().with("rename");
        let mut name: String = ui
            .data(|d| d.get_temp::<(i64, String, String)>(id))
            .filter(|(lid, was, _)| *lid == self.layout_id && *was == self.layout_name)
            .map_or_else(|| self.layout_name.clone(), |(_, _, typed)| typed);
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let can = !name.trim().is_empty() && name.trim() != self.layout_name;
            let r = ui.add(w::field(&mut name).desired_width(ui.available_width() - 100.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            // An Untitled layout is saved under the name typed.
            let label = if self.untitled() { tr("Save") } else { tr("Rename") };
            if (w::button(ui, w::Kind::Secondary, can, None, label).clicked() || enter) && can {
                self.rename_layout(name.trim());
            }
        });
        ui.add_space(4.0);
        ui.data_mut(|d| d.insert_temp(id, (self.layout_id, self.layout_name.clone(), name)));
        if w::menu_item(ui, t, Some(ph::FLOPPY_DISK), tr("Save layout"), "", false).clicked() {
            self.save_from_menu();
            ui.close();
        }
        let mut auto = self.layout_autosave;
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            ui.set_min_height(34.0);
            w::checkbox(ui, &mut auto, tr("Autosave")).tip(tr("Off: changes are kept only when you save the layout"));
        });
        if auto != self.layout_autosave {
            self.set_layout_autosave(auto);
        }
        if w::menu_item(ui, t, Some(ph::COPY), tr("Make a copy"), "", false).clicked() {
            self.copy_layout();
            ui.close();
        }
        if w::menu_item(ui, t, Some(ph::FILE_PLUS), tr("New layout"), "", false).clicked() {
            self.new_layout();
            ui.close();
        }
        let others = self.layouts_here();
        let mut open = None;
        let mut delete = None;
        // (Only the one that's open: nothing to pick.)
        if others.iter().any(|l| l.id != self.layout_id) {
            w::menu_rule(ui, t);
            w::menu_heading(ui, t, tr("OPEN LAYOUT"));
            for l in others.iter() {
                let on = l.id == self.layout_id;
                let resp = w::menu_item(ui, t, Some(ph::LAYOUT), &l.name, "", on);
                // Open in a workspace: not deleted from here.
                if !on && self.workspaces_with(l.id).is_empty() {
                    // A delete button that shows on hover, at the row's end.
                    let bin = egui::Rect::from_center_size(
                        resp.rect.right_center() - egui::vec2(16.0, 0.0),
                        egui::vec2(24.0, 24.0),
                    );
                    let b = ui.interact(bin, resp.id.with("del"), egui::Sense::click());
                    let near = crate::motion::hover_if(&resp, resp.hovered() || b.hovered());
                    if near > 0.0 {
                        ui.painter().text(
                            bin.center(),
                            egui::Align2::CENTER_CENTER,
                            ph::TRASH,
                            crate::theme::regular(14.0),
                            crate::motion::with_alpha(
                                crate::motion::lerp_color(t.text3, t.neg, crate::motion::hover(&b)),
                                near,
                            ),
                        );
                    }
                    if b.clicked() {
                        delete = Some(l.id);
                    } else if resp.clicked() {
                        open = Some(l.id);
                    }
                } else if !on && resp.clicked() {
                    open = Some(l.id);
                }
            }
        }
        if let Some(id) = open {
            self.load_layout(id);
            ui.close();
        }
        if let Some(id) = delete
            && let Err(NotDeleted::OpenOn(desk)) = self.delete_layout(id)
        {
            let title = nt!("Couldn't delete this layout");
            self.notify(ph::WARNING, title, &msg!("It's open on the desk {desk}."), None);
        }
    }
}

/// A layout as compared for unsaved changes: without where its charts
/// are looking (scrolled to, and each pane's price range, which an
/// auto-scaled pane changes with every tick).
pub(crate) fn comparable(l: &LayoutState) -> serde_json::Value {
    let mut v = serde_json::to_value(l).unwrap_or_default();
    let strip = |c: &mut serde_json::Value| {
        if let Some(o) = c.as_object_mut() {
            o.remove("view");
            for p in o.get_mut("panes").and_then(|p| p.as_array_mut()).into_iter().flatten() {
                if let Some(scale) = p.get_mut("scale").and_then(|x| x.as_object_mut()) {
                    scale.remove("hi");
                    scale.remove("lo");
                }
            }
        }
    };
    if let Some(charts) = v.get_mut("charts").and_then(|c| c.as_array_mut()) {
        charts.iter_mut().for_each(strip);
    }
    if let Some(ws) = v.get_mut("windows").and_then(|c| c.as_array_mut()) {
        for w in ws {
            if let Some(c) = w.get_mut("chart") {
                strip(c);
            }
        }
    }
    v
}

#[cfg(test)]
mod step_tests {
    /// Next and previous layout go round the saved ones.
    #[test]
    fn layouts_step_round() {
        let mut d = crate::drive::Driver::new("layout-step");
        d.app.save_layout_now();
        let first = d.app.layout_id;
        d.app.new_layout();
        d.app.modal = None;
        d.app.save_from_menu();
        d.frame(vec![]);
        let second = d.app.layout_id;
        assert_ne!(first, second);
        d.app.step_layout(1);
        assert_eq!(d.app.layout_id, first, "wraps round");
        d.app.step_layout(-1);
        assert_eq!(d.app.layout_id, second);
    }
    /// The menu lists the saved layouts when there's one to go to: from an
    /// Untitled one, even the only one (issue #168).
    #[test]
    fn the_only_saved_layout_can_be_opened_again() {
        let mut d = crate::drive::Driver::new("layout-only-one");
        // (Wide enough for the toolbar to show the layout's name.)
        d.screen = egui::vec2(1900.0, 900.0);
        let main = d.app.layout_id;
        d.app.rename_layout("Main one");
        assert_eq!(d.app.layouts_here().len(), 1);
        let heading = crate::i18n::tr("OPEN LAYOUT");
        let open_menu = |d: &mut crate::drive::Driver, name: &str| {
            d.frame(vec![]);
            let bar = d.text_rects(&format!("{name}  {}", super::ph::CARET_DOWN));
            d.click(bar.first().expect("the layout button").center());
            d.frame(vec![]);
        };
        open_menu(&mut d, "Main one");
        assert!(d.text_rect("THIS LAYOUT").is_some(), "the menu");
        assert!(d.text_rect(heading).is_none(), "it's the one that's open");
        d.key(egui::Key::Escape, egui::Modifiers::NONE);
        d.frame(vec![]);

        d.app.new_layout();
        d.app.modal = None;
        assert!(d.app.untitled());
        open_menu(&mut d, "Untitled");
        assert!(d.text_rect(heading).is_some());
        let row = d.text_rect("Main one").expect("its row").center();
        d.click(row);
        d.frame(vec![]);
        assert_eq!(d.app.layout_id, main);
    }

    /// With Autosave off, a change is kept only by Save layout: leaving
    /// the layout drops it.
    #[test]
    fn autosave_off_keeps_changes_only_when_saved() {
        let mut d = crate::drive::Driver::new("layout-autosave");
        d.app.save_layout_now();
        let first = d.app.layout_id;
        let tf = d.app.chart.tf;
        d.app.set_layout_autosave(false);
        assert_eq!(d.app.store.value(super::AUTOSAVE).as_deref(), Some("off"));
        let other = opentern_core::Timeframe::parse(if tf.label() == "1D" { "4h" } else { "1D" }).unwrap();
        d.app.set_interval(other);
        for _ in 0..3 {
            d.frame(vec![]);
        }
        // Leaving asks first; "Don't save" drops the change.
        d.app.new_layout();
        assert!(matches!(
            d.app.modal,
            Some(crate::dialogs::Modal::SaveChanges(super::Then::New))
        ));
        d.app.modal = None;
        d.app.after_prompt(false, super::Then::New);
        assert!(!d.app.layout_unsaved(), "a new layout has nothing unsaved");
        d.app.load_layout(first);
        assert_eq!(d.app.chart.tf, tf, "not saved: the change is gone");
        d.app.set_interval(other);
        d.app.save_layout_now();
        d.app.new_layout();
        d.app.load_layout(first);
        assert_eq!(d.app.chart.tf, other, "saved by hand");
        d.app.set_layout_autosave(true);
        assert_eq!(d.app.store.value(super::AUTOSAVE).as_deref(), Some("on"));
    }

    fn line(d: &mut crate::drive::Driver, y: f32) {
        d.pick(crate::chart::draw::Tool::HorizontalLine);
        d.click(d.at(0.5, y));
        d.pick(crate::chart::draw::Tool::Cross);
    }

    /// Drawings belong to the layout: a copy has its own, a new layout
    /// starts with none, and opening a layout brings back its own.
    #[test]
    fn each_layout_keeps_its_own_drawings() {
        let mut d = crate::drive::Driver::new("layout-drawings");
        line(&mut d, 0.4);
        line(&mut d, 0.6);
        let main = d.app.layout_id;
        d.app.copy_layout();
        let copy = d.app.layout_id;
        assert_ne!(main, copy);
        assert_eq!(d.app.chart.drawings.len(), 2, "the copy has them too");
        d.app.chart.drawings.clear();
        d.app.chart.drawings_changed += 1;
        d.app.load_layout(main);
        assert_eq!(d.app.chart.drawings.len(), 2, "gone from the copy only");
        d.app.load_layout(copy);
        assert!(d.app.chart.drawings.is_empty());
        d.app.new_layout();
        assert!(d.app.chart.drawings.is_empty(), "a new layout starts with none");
        // And after a restart.
        let dir = d.dir.clone();
        d.app.load_layout(main);
        d.app.on_exit_for_tests();
        std::mem::forget(d);
        let again = crate::drive::Driver::open(dir);
        assert_eq!(again.app.layout_id, main);
        assert_eq!(again.app.chart.drawings.len(), 2);
    }

    /// A blank workspace has the throwaway Untitled layout: what's put on it
    /// stays with the workspace (also after a restart) without making a
    /// layout, until it's saved as one.
    #[test]
    fn blank_workspaces_are_untitled_until_saved() {
        let mut d = crate::drive::Driver::new("layout-untitled");
        let first = d.app.layout_id;
        line(&mut d, 0.5);
        let layouts = d.app.store.layouts().len();
        d.app.add_blank_workspace();
        assert!(d.app.untitled());
        assert!(d.app.chart.drawings.is_empty());
        let eth = opentern_core::starter_watchlist().remove(1);
        d.app.open_symbol(eth.clone());
        d.wait(|a| !a.chart.bars.is_empty());
        line(&mut d, 0.4);
        d.app.set_layout_autosave(false);
        assert!(!d.app.layout_unsaved(), "Untitled never asks");
        d.app.switch_workspace(0);
        assert_eq!((d.app.layout_id, d.app.chart.drawings.len()), (first, 1));
        d.app.switch_workspace(1);
        assert_eq!(d.app.chart.symbol.id, eth.id, "kept with the workspace");
        assert_eq!(d.app.chart.drawings.len(), 1);
        assert_eq!(d.app.store.layouts().len(), layouts, "no layout made");
        // After a restart too.
        let dir = d.dir.clone();
        d.app.on_exit_for_tests();
        std::mem::forget(d);
        let mut again = crate::drive::Driver::open(dir.clone());
        assert_eq!(again.app.ws.list.len(), 2);
        assert_eq!(again.app.ws.current, 1);
        assert!(again.app.untitled());
        assert_eq!(again.app.chart.symbol.id, eth.id);
        assert_eq!(again.app.chart.drawings.len(), 1);
        // Saved, it's a layout any workspace can open.
        again.app.rename_layout("Scratch");
        assert!(!again.app.untitled());
        assert_eq!(again.app.layout_name, "Scratch");
        let id = again.app.layout_id;
        assert_eq!(again.app.store.layouts().len(), layouts + 1);
        again.app.switch_workspace(0);
        again.app.close_workspace(1);
        assert_eq!(again.app.ws.list.len(), 1);
        again.app.load_layout(id);
        assert_eq!(again.app.chart.symbol.id, eth.id);
        assert_eq!(again.app.chart.drawings.len(), 1);
    }

    /// A layout saved with several workspaces becomes a layout each, and
    /// drawings from before layouts had their own show in all of them.
    #[test]
    fn old_layouts_split_into_one_per_workspace() {
        let dir = std::env::temp_dir().join(format!("opentern-drive-layout-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        {
            let d = crate::drive::Driver::open(dir.clone());
            let mut state = d.app.layout_state();
            state.drawings = None;
            let set = crate::workspaces::LayoutSet {
                version: 3,
                current: 1,
                workspaces: vec![
                    crate::workspaces::SavedWs {
                        name: Some("Swing".into()),
                        layout: state.clone(),
                    },
                    crate::workspaces::SavedWs {
                        name: None,
                        layout: state,
                    },
                ],
            };
            let sym = d.app.chart.symbol.id.clone();
            let mut store = opentern_core::Store::open(&dir).unwrap();
            store
                .save_layout(d.app.layout_id, "Main", &serde_json::to_string(&set).unwrap())
                .unwrap();
            let line =
                serde_json::json!([{"id": 1, "tool": "HorizontalLine", "pts": [{"t": 0, "p": 1.0}], "style": {}}]);
            store.save_drawings(&sym, Some(&line.to_string())).unwrap();
            let _ = store.set_value(crate::workspaces::ROWS_KEY, "");
            drop(store);
            std::mem::forget(d);
        }
        let again = crate::drive::Driver::open(dir);
        let names: Vec<String> = again.app.store.layouts().iter().map(|l| l.name.clone()).collect();
        assert!(
            names.contains(&"Main".to_string()) && names.contains(&"Swing".to_string()),
            "{names:?}"
        );
        assert_eq!(again.app.ws.list.len(), 2);
        assert_eq!(again.app.ws.current, 1, "the one shown");
        assert_eq!(again.app.layout_name, "Main", "keeps the layout's name");
        assert_eq!(again.app.chart.drawings.len(), 1, "the old drawings show");
    }

    /// A layout that can't be read says so and stays as it is, also when
    /// it's the one open at launch: what's done next isn't saved over it.
    #[test]
    fn an_unreadable_layout_says_so_and_is_kept() {
        let said = |a: &crate::app::App| {
            a.notes
                .list
                .iter()
                .filter(|n| n.title == "Couldn't open this layout")
                .count()
        };
        let dir;
        let (was, bad);
        {
            let mut d = crate::drive::Driver::new("layout-unreadable");
            dir = d.dir.clone();
            d.app.save_layout_now();
            was = d.app.layout_id;
            bad = d.app.store.create_layout("Odd", "{\"charts\": 7}").unwrap();
            d.app.load_layout(bad);
            assert_eq!((d.app.layout_id, said(&d.app)), (was, 1));
            assert!(d.app.notes.list.iter().any(|n| n.body.starts_with("Odd is damaged")));
            // The one open, too, by the next launch.
            d.app.on_exit_for_tests();
            let mut store = opentern_core::Store::open(&dir).unwrap();
            store.save_layout(was, "Main", "{\"charts\": 7}").unwrap();
            drop(store);
            std::mem::forget(d);
        }
        let mut again = crate::drive::Driver::open(dir);
        assert!(again.app.untitled());
        assert_eq!(said(&again.app), 1);
        let tf = if again.app.chart.tf.label() == "1D" { "4h" } else { "1D" };
        again.app.set_interval(opentern_core::Timeframe::parse(tf).unwrap());
        again.app.on_exit_for_tests();
        for id in [was, bad] {
            assert_eq!(
                again.app.store.layout_json(id).unwrap().as_deref(),
                Some("{\"charts\": 7}")
            );
        }
    }

    /// With several workspaces, every layout that can't be read is named,
    /// once each, also when none of them can (issue #147).
    #[test]
    fn every_unreadable_layout_in_the_row_is_named() {
        let said = |a: &crate::app::App| {
            let mut all: Vec<String> = a.notes.list.iter().map(|n| n.body.clone()).collect();
            all.retain(|b| b.contains("is damaged"));
            all.sort();
            all
        };
        for left in [0, 1] {
            let dir;
            {
                let mut d = crate::drive::Driver::new(&format!("layouts-unreadable-{left}"));
                dir = d.dir.clone();
                d.app.save_layout_now();
                let state = d.app.layout_state();
                let (b, _) = d.app.create_layout_with("B".into(), &state).unwrap();
                d.app.new_workspace();
                d.app.load_layout(b);
                d.app.on_exit_for_tests();
                let first = d.app.ws.list[0].layout_id;
                let mut store = opentern_core::Store::open(&dir).unwrap();
                store.save_layout(b, "B", "{\"charts\": 7}").unwrap();
                if left == 0 {
                    store.save_layout(first, "A", "{\"charts\": 7}").unwrap();
                }
                drop(store);
                std::mem::forget(d);
            }
            let again = crate::drive::Driver::open(dir);
            let want = if left == 0 { vec!["A is", "B is"] } else { vec!["B is"] };
            let got = said(&again.app);
            assert_eq!(got.len(), want.len(), "{got:?}");
            assert!(got.iter().zip(want).all(|(g, w)| g.starts_with(w)), "{got:?}");
        }
    }

    /// Opening a layout asks nothing later unless something was changed,
    /// even when a second workspace gives its charts workspace 1's look.
    #[test]
    fn only_real_changes_ask_to_save() {
        let mut d = crate::drive::Driver::new("layout-clean");
        let mut other = d.app.layout_state();
        other.charts[0].style.show_grid_horz = !d.app.chart.style.show_grid_horz;
        let (id, _) = d.app.create_layout_with("Other".into(), &other).unwrap();
        d.app.new_workspace();
        d.app.modal = None;
        d.app.set_layout_autosave(false);
        d.app.load_layout(id);
        assert_eq!(d.app.layout_id, id);
        assert!(d.app.modal.is_none());
        for _ in 0..10 {
            d.frame(vec![]);
        }
        assert!(!d.app.layout_unsaved(), "opened, nothing changed");
        // Back and forth between workspaces changes nothing either.
        d.app.switch_workspace(0);
        d.app.switch_workspace(1);
        assert!(!d.app.layout_unsaved());
        let tf = opentern_core::Timeframe::parse(if d.app.chart.tf.label() == "1D" { "4h" } else { "1D" }).unwrap();
        d.app.set_interval(tf);
        assert!(d.app.layout_unsaved(), "a real change");
        d.app.new_layout();
        assert!(matches!(d.app.modal, Some(crate::dialogs::Modal::SaveChanges(_))));
        d.app.modal = None;
        d.app.save_layout_now();
        assert!(!d.app.layout_unsaved(), "saved");
    }

    /// New layouts start in the app's look (Settings → Chart), EXT
    /// included; a template starred in an older version stands in until
    /// that page is changed.
    #[test]
    fn new_layouts_take_the_settings_look() {
        let mut d = crate::drive::Driver::new("layout-look");
        let mut tpl = d.app.chart.style.clone();
        tpl.show_grid_horz = false;
        d.app
            .store
            .save_template("chart", "Plain", &serde_json::to_string(&tpl).unwrap())
            .unwrap();
        d.app.store.set_default_template("chart", Some("Plain")).unwrap();
        d.app.new_layout();
        assert!(!d.app.chart.style.show_grid_horz, "the starred template");
        let mut look = d.app.chart.style.clone();
        look.show_grid_horz = true;
        look.show_grid_vert = false;
        d.app.set_app_chart_look(&look);
        d.app.set_app_chart_ext(true);
        d.app.new_layout();
        assert!(
            !d.app.chart.style.show_grid_vert && d.app.chart.style.show_grid_horz,
            "the look from Settings"
        );
        assert!(d.app.chart.ext);
    }
}
