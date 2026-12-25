//! "Run on", beside Run: the chart a script goes on, of all those open on
//! any desk. Run then keeps to it until another is picked, so a script can
//! be written on one desk and watched on another.

use crate::app::App;
use crate::desk::{ChartAt, Piece};
use crate::i18n::tr;
use crate::pine_host::instance_for_file;
use crate::scripting::Lang;
use crate::theme::Theme;
use crate::widgets as w;
use egui::Ui;

impl App {
    /// The chart picked for `file`, when it isn't the one Run would use
    /// anyway. One that's gone is forgotten.
    pub(super) fn run_target(&mut self, file: &str) -> Option<ChartAt> {
        let key = *self.editor.run_on.get(file)?;
        if key == self.chart.key {
            return None;
        }
        let found = self.open_charts().into_iter().find(|c| c.key == key);
        if found.is_none() {
            self.editor.run_on.remove(file);
        }
        found
    }

    /// Runs `file`, just saved, on that chart. One that doesn't work shows
    /// its error here, where it's being written.
    pub(crate) fn run_there(&mut self, file: &str, to: &ChartAt) {
        if Lang::of(file).is_some_and(Lang::in_process) {
            let r = instance_for_file(
                &self.scripts_dir(),
                file,
                &to.symbol,
                &Default::default(),
                &Default::default(),
            );
            if let Err(e) = r {
                self.editor.broken.insert(file.to_string(), e);
                self.show_broken(file);
                return;
            }
            self.editor.broken.remove(file);
        }
        self.run_on_chart(file, to);
    }

    /// The menu's row, with every open chart (none when there's only one).
    pub(super) fn run_on_menu(&mut self, ui: &mut Ui, t: &Theme, file: &str) {
        let charts = self.open_charts();
        if charts.len() < 2 {
            return;
        }
        let picked = self.editor.run_on.get(file).copied();
        let picked = picked.filter(|k| charts.iter().any(|c| c.key == *k));
        let wide = charts
            .iter()
            .map(|c| w::menu_row_width(ui, true, &c.name, &c.place, 24.0));
        let wide = wide.fold(200.0, f32::max).min(420.0);
        let most = (ui.ctx().content_rect().height() * 0.6).max(160.0);
        // For a screenshot: the list open beside the row.
        if self.still_menu.as_deref() == Some("run-on") && !ui.is_sizing_pass() {
            use egui::containers::menu::{MenuState, SubMenu};
            self.still_menu = None;
            let list = SubMenu::id_from_widget_id(ui.next_auto_id());
            MenuState::mark_shown(ui.ctx(), list);
            MenuState::from_ui(ui, |s, _| s.open_item = Some(list));
        }
        let to = w::submenu(ui, t, Some(crate::icons::ph::PLAY), tr("Run on"), wide, |ui| {
            let mut to = None;
            egui::ScrollArea::vertical().max_height(most).show(ui, |ui| {
                for c in &charts {
                    let on = picked.map_or(c.here, |k| k == c.key);
                    if w::menu_item(ui, t, Some(Piece::Charts.icon()), &c.name, &c.place, on).clicked() {
                        to = Some(c.clone());
                    }
                }
            });
            to
        });
        if let Some(c) = to.flatten() {
            if c.here {
                self.editor.run_on.remove(file);
            } else {
                self.editor.run_on.insert(file.to_string(), c.key);
            }
            self.run_script();
            ui.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::desk::{Node, Piece};
    use crate::drive::Driver;
    use crate::shell::Tab;

    fn settle(d: &mut Driver, n: usize) {
        for _ in 0..n {
            d.frame(vec![]);
        }
    }

    /// Edited on one desk, a script runs on another's chart: at once where
    /// that's on screen, else as it comes up. Run keeps to the one picked.
    #[test]
    fn a_script_runs_on_another_desks_chart() {
        let mut d = Driver::new("run-on");
        d.app.onboarding = None;
        d.app.modal = None;
        let main = d.app.chart.key;
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let src = "//@version=6\nindicator(\"There\", overlay = true)\nplot(close)\n";
        std::fs::write(dir.join("there.pine"), src).unwrap();
        d.app.add_desk("Code", Node::one(Piece::Tab(Tab::Editor)));
        d.app.open_in_editor("there.pine");
        settle(&mut d, 20);
        // This desk's own chart first, then the main desk's.
        let all = d.app.open_charts();
        let places: Vec<&str> = all.iter().map(|c| c.place.as_str()).collect();
        assert_eq!(places, ["Code", "TernDesk"]);
        assert!(all[0].here && !all[1].here);
        assert!(all[1].name.starts_with("BTCUSDT "), "{}", all[1].name);
        assert_eq!(all[1].key, main);

        // Picked in the menu beside Run.
        let dots = d.app.editor.more_at.center();
        d.click(dots);
        settle(&mut d, 20);
        let row = d.text_rect("Run on").expect("the row").center();
        d.move_to(row);
        settle(&mut d, 40);
        let place = d.text_rects("TernDesk");
        let at = place.iter().find(|r| r.top() > 60.0).expect("the main desk's chart");
        assert!(at.right() < d.screen.x && at.left() > 0.0);
        let names = d.text_rects(&all[1].name);
        let name = names.iter().find(|r| (r.center().y - at.center().y).abs() < 4.0);
        assert!(name.expect("its symbol").right() + 8.0 < at.left());
        d.move_to(at.center());
        settle(&mut d, 3);
        d.click(at.center());
        settle(&mut d, 20);
        assert_eq!(d.app.editor.run_on.get("there.pine"), Some(&main));
        assert!(!d.app.glancing() && d.app.scripts.is_empty(), "not here");
        assert!(d.app.editor.status.to_string().contains("in TernDesk"));
        d.app.switch_desk(0);
        d.wait(|a| a.scripts.iter().any(|r| r.file == "there.pine" && r.uid.is_some()));
        assert_eq!(d.app.chart.key, main);
        // On screen in a window of its own, it takes the next one right there.
        d.app.switch_desk(1);
        d.app.open_desk_window(0);
        settle(&mut d, 10);
        std::fs::write(dir.join("two.pine"), src).unwrap();
        d.app.open_in_editor("two.pine");
        d.app.editor.run_on.insert("two.pine".into(), main);
        d.app.run_script();
        settle(&mut d, 20);
        let mut there = 0;
        d.app.each_desk(|a| {
            let on = a.scripts.iter().filter(|r| r.file == "two.pine").count();
            assert!(on == 0 || a.chart.key == main);
            there += on;
        });
        assert_eq!(there, 1);
        // An error shows where it's written, and nothing is sent.
        std::fs::write(dir.join("bad.pine"), "//@version=6\nindicator(\"x\")\nplot(\n").unwrap();
        d.app.open_in_editor("bad.pine");
        d.app.editor.run_on.insert("bad.pine".into(), main);
        d.app.run_script();
        settle(&mut d, 10);
        assert!(d.app.script_error("bad.pine").is_some());
        d.app
            .each_desk(|a| assert!(a.scripts.iter().all(|r| r.file != "bad.pine")));
        // The chart is gone: Run is for here again.
        d.app.editor.run_on.insert("there.pine".into(), 1);
        d.app.open_in_editor("there.pine");
        d.app.run_script();
        settle(&mut d, 40);
        assert!(d.app.glancing() && d.app.runs_here("there.pine"));
        assert!(!d.app.editor.run_on.contains_key("there.pine"));
        assert_eq!(d.app.panics, 0);
    }
}
