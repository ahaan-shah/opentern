//! What a workspace is looking at, apart from its layout. The layout is the
//! setup (grid, indicators, panes, looks, drawings) and may be open in any
//! number of workspaces; the symbols, intervals, compared symbols, the
//! scroll and zoom and the charts in their own windows are each
//! workspace's own (`Looking`, saved with its row).
//!
//! Only the shown workspace is live, so the others take its setup as it's
//! left or saved (`App::share_layout`), each keeping what it looks at.

use crate::app::App;
use crate::chart::{ChartState, CompareMode, Pane, PaneScale, SavedCompare, SavedView};
use crate::multi::{LayoutState, WindowState};
use crate::workspaces::{UNTITLED, Ws};
use opentern_core::{Symbol, Timeframe};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Looking {
    #[serde(default)]
    active: usize,
    /// By cell, those a smaller grid hides too.
    #[serde(default)]
    charts: Vec<Shown>,
    #[serde(default, deserialize_with = "crate::saving::each_that_reads")]
    windows: Vec<WindowState>,
}

/// One chart's part.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Shown {
    symbol: Symbol,
    tf: Timeframe,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::saving::each_that_reads"
    )]
    compares: Vec<SavedCompare>,
    /// Every pane's scale (a price range set by hand is this symbol's).
    #[serde(default)]
    panes: Vec<Pane>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view: Option<SavedView>,
    #[serde(skip)]
    key: u64,
}

/// The panes only a compared symbol is in: they come and go with it.
fn compare_panes(c: &ChartState) -> Vec<u64> {
    let at = c.compares.iter().filter(|x| x.mode == Some(CompareMode::Pane));
    at.map(|x| x.pane)
        .filter(|p| *p != 0 && !c.studies.iter().any(|s| s.pane == *p))
        .collect()
}

impl Shown {
    fn of(c: &ChartState) -> Shown {
        Shown {
            symbol: c.symbol.clone(),
            tf: c.tf,
            compares: c.compares.clone(),
            panes: c.panes.clone(),
            view: c.view,
            key: c.key,
        }
    }

    /// `c`'s setup, looking at this.
    fn put_on(self, c: &mut ChartState) {
        let theirs = compare_panes(c);
        c.panes.retain(|p| !theirs.contains(&p.id));
        for p in &mut c.panes {
            let was = self.panes.iter().find(|x| x.id == p.id);
            p.scale = was.map_or_else(PaneScale::default, |x| x.scale.clone());
        }
        c.symbol = self.symbol;
        c.tf = self.tf;
        c.view = self.view;
        c.key = self.key;
        c.compares = self.compares;
        // A compared symbol's own pane, under another id when an indicator
        // took that one since.
        let used = |c: &ChartState, id: u64| {
            c.panes.iter().any(|p| p.id == id) || c.studies.iter().any(|s| s.uid == id || s.pane == id)
        };
        let mut moved: Vec<(u64, u64)> = Vec::new();
        for i in 0..c.compares.len() {
            let id = c.compares[i].pane;
            if c.compares[i].mode != Some(CompareMode::Pane) || id == 0 {
                continue;
            }
            if let Some((_, to)) = moved.iter().find(|(from, _)| *from == id) {
                c.compares[i].pane = *to;
                continue;
            }
            let Some(pane) = self.panes.iter().find(|p| p.id == id) else {
                continue;
            };
            let to = if used(c, id) {
                let ids = c.panes.iter().map(|p| p.id);
                let studies = c.studies.iter().map(|s| s.uid.max(s.pane));
                ids.chain(studies).chain([id]).max().unwrap_or(0) + 1
            } else {
                id
            };
            c.panes.push(Pane { id: to, ..pane.clone() });
            c.compares[i].pane = to;
            moved.push((id, to));
        }
    }
}

impl Looking {
    pub(crate) fn of(l: &LayoutState) -> Looking {
        Looking {
            active: l.active,
            charts: l.charts.iter().map(Shown::of).collect(),
            windows: l.windows.clone(),
        }
    }

    /// `l`'s setup, looking at this. A chart `l` has and this didn't is on
    /// this one's symbol and interval where it was on its active one's.
    pub(crate) fn put_on(self, l: &mut LayoutState) {
        l.windows = self.windows;
        let Some(mine) = self.charts.get(self.active).or(self.charts.first()).cloned() else {
            return;
        };
        let theirs = l.charts.get(l.active).or(l.charts.first());
        let Some((symbol, tf)) = theirs.map(|c| (c.symbol.id.clone(), c.tf)) else {
            return;
        };
        let mut old = self.charts.into_iter();
        for c in &mut l.charts {
            match old.next() {
                Some(s) => s.put_on(c),
                None => {
                    let new = Shown {
                        symbol: if l.sync.symbol || c.symbol.id == symbol {
                            mine.symbol.clone()
                        } else {
                            c.symbol.clone()
                        },
                        tf: if l.sync.interval || c.tf == tf { mine.tf } else { c.tf },
                        compares: Vec::new(),
                        panes: Vec::new(),
                        view: None,
                        key: 0,
                    };
                    new.put_on(c);
                }
            }
        }
        l.active = self.active.min(l.grid.count().max(1) - 1);
    }
}

impl LayoutState {
    /// Takes over `from`'s setup (the same layout, in another workspace) and
    /// keeps what this one looks at.
    pub(crate) fn take_setup(&mut self, from: &LayoutState) {
        let mut new = from.clone();
        // Charts it had beyond theirs wait for a bigger grid (theirs went to
        // a window, say), all but the copies of its main one.
        let main = self.charts.get(self.active).map(|c| (c.symbol.id.clone(), c.tf));
        let more = self.charts.iter().skip(new.charts.len()).cloned();
        let more: Vec<ChartState> = more
            .filter(|c| main.as_ref().is_none_or(|(s, tf)| c.symbol.id != *s || c.tf != *tf))
            .collect();
        Looking::of(self).put_on(&mut new);
        new.charts.extend(more);
        // Kept in step from now on: they start in step.
        let shown = new.grid.count().min(new.charts.len());
        let main = new.charts[new.active.min(new.charts.len() - 1)].clone();
        for c in &mut new.charts[..shown] {
            if new.sync.symbol && !self.sync.symbol && c.symbol.id != main.symbol.id {
                c.symbol = main.symbol.clone();
                c.view = None;
            }
            if new.sync.interval && !self.sync.interval && c.tf != main.tf {
                c.tf = main.tf;
                c.view = None;
            }
        }
        *self = new;
    }

    /// The same charts for one more workspace: none of them the same chart,
    /// and the windows stay with the one that has them.
    pub(crate) fn for_another(mut self) -> LayoutState {
        self.windows.clear();
        self.charts.iter_mut().for_each(|c| c.key = 0);
        self
    }
}

impl App {
    /// Every workspace that isn't shown: this row's, the closed ones and
    /// the other desks'.
    fn away(&mut self) -> impl Iterator<Item = &mut Ws> {
        self.ws.all_mut().chain(self.desks.other_rows())
    }

    /// Whether another workspace of the row has layout `id` open.
    pub(crate) fn layout_elsewhere(&self, id: i64) -> bool {
        id != UNTITLED && (self.ws.list.iter().enumerate()).any(|(i, w)| i != self.ws.current && w.layout_id == id)
    }

    /// The layout on screen, changes and all, goes to every other workspace
    /// that has it open. `saved`: just saved, so none of them has anything
    /// unsaved. It's also the one last used from here on (`last_layout`).
    pub(crate) fn share_layout(&mut self, saved: bool) {
        let id = self.layout_id;
        if !self.untitled() {
            self.ws.last_layout = Some(id);
        }
        if self.untitled() || !self.away().any(|w| w.layout_id == id && w.saved.is_some()) {
            return;
        }
        let now = self.layout_state();
        let by_hand = !self.layout_autosave;
        for w in self.away().filter(|w| w.layout_id == id) {
            if let Some(l) = &mut w.saved {
                if saved {
                    w.clean = None;
                } else if by_hand && w.clean.is_none() {
                    w.clean = Some(crate::layouts::comparable(l));
                }
                l.take_setup(&now);
            }
        }
    }

    /// Layout `id` as a workspace that isn't shown has it, unsaved changes
    /// too.
    pub(crate) fn layout_open_elsewhere(&self, id: i64) -> Option<LayoutState> {
        let there = self.ws.list.iter().find(|w| w.layout_id == id && w.saved.is_some())?;
        there.saved.clone().map(LayoutState::for_another)
    }

    /// Every workspace that has layout `id` open knows its new name.
    pub(crate) fn layout_renamed(&mut self, id: i64, name: &str) {
        if self.layout_id == id {
            self.layout_name = name.to_string();
        }
        self.desks.shown_layout_renamed(id, name);
        for w in self.away().filter(|w| w.layout_id == id) {
            w.layout_name = name.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::chart::CompareMode;
    use crate::drive::Driver;
    use crate::multi::{Grid, LayoutState};
    use opentern_core::{Symbol, Timeframe};
    use opentern_series::builtins::by_id;

    fn sym(ticker: &str) -> Symbol {
        let all = opentern_core::starter_watchlist();
        all.into_iter().find(|s| s.ticker() == ticker).unwrap()
    }

    fn tf(s: &str) -> Timeframe {
        Timeframe::parse(s).unwrap()
    }

    fn studies(d: &Driver) -> Vec<&'static str> {
        d.app.chart.studies.iter().map(|s| s.meta().id).collect()
    }

    fn line(d: &mut Driver, price: f64) {
        let one = serde_json::json!({"id": price as u64 + 1, "tool": "HorizontalLine",
            "pts": [{"t": 0, "p": price}], "style": {}});
        d.app.chart.drawings.push(serde_json::from_value(one).unwrap());
        d.app.chart.drawings_changed += 1;
    }

    /// Two workspaces on the starter layout: the first on BTC 1h, the shown
    /// one on ETH 1D.
    fn two(name: &str) -> (Driver, i64) {
        let mut d = Driver::new(name);
        let id = d.app.layout_id;
        d.app.open_symbol(sym("BTCUSDT"));
        d.app.set_interval(tf("1h"));
        d.app.new_workspace();
        d.app.modal = None;
        d.app.load_layout(id);
        assert_eq!((d.app.ws.current, d.app.layout_id), (1, id), "opened right here");
        assert_eq!(d.app.chart.symbol.ticker(), "BTCUSDT", "on the symbol it was last on");
        d.app.open_symbol(sym("ETHUSDT"));
        d.app.set_interval(tf("1D"));
        d.frame(vec![]);
        (d, id)
    }

    fn restart(mut d: Driver) -> Driver {
        let dir = d.dir.clone();
        d.app.on_exit_for_tests();
        std::mem::forget(d);
        Driver::open(dir)
    }

    fn at(d: &Driver) -> (String, String) {
        (d.app.chart.symbol.ticker().to_string(), d.app.chart.tf.label())
    }

    fn is(d: &Driver, ticker: &str, tf: &str) {
        assert_eq!(at(d), (ticker.to_string(), tf.to_string()));
    }

    /// The same layout in two workspaces: an indicator, a drawing and a look
    /// put on in one are in the other, each on its own symbol, interval and
    /// zoom, also after a restart.
    #[test]
    fn one_layout_in_two_workspaces() {
        let (mut d, id) = two("shared-layout");
        d.wait(|a| !a.chart.bars.is_empty());
        d.app.chart.view.bar_w = 3.0;
        let had = studies(&d).len();
        d.app.add_study(by_id("rsi").unwrap());
        d.app.chart.invert = true;
        line(&mut d, 10.0);
        d.app.switch_workspace(0);
        is(&d, "BTCUSDT", "1h");
        assert_eq!(studies(&d).len(), had + 1, "the RSI");
        assert!(d.app.chart.invert);
        assert_eq!(d.app.chart.view.bar_w, 8.0, "its own zoom");
        assert!(d.app.chart.drawings.is_empty(), "that line is on ETH");
        // ETH here too: the line is there. And one drawn here is there.
        d.app.open_symbol(sym("ETHUSDT"));
        assert_eq!(d.app.chart.drawings.len(), 1);
        line(&mut d, 20.0);
        d.app.open_symbol(sym("BTCUSDT"));
        let rsi = d.app.chart.studies.len() - 1;
        let uid = d.app.chart.studies[rsi].uid;
        d.app.chart.remove_study(uid);
        d.app.switch_workspace(1);
        is(&d, "ETHUSDT", "1D");
        d.wait(|a| !a.chart.bars.is_empty());
        assert_eq!(d.app.chart.view.bar_w, 3.0);
        assert_eq!(studies(&d).len(), had, "gone in both");
        assert_eq!(d.app.chart.drawings.len(), 2);

        let mut d = restart(d);
        assert_eq!((d.app.ws.list.len(), d.app.ws.current, d.app.layout_id), (2, 1, id));
        is(&d, "ETHUSDT", "1D");
        assert_eq!(d.app.chart.drawings.len(), 2);
        d.app.switch_workspace(0);
        is(&d, "BTCUSDT", "1h");
        assert_eq!((d.app.layout_id, studies(&d).len()), (id, had));
        assert_eq!(d.app.panics, 0);
    }

    /// A copy is its own; a new name is everyone's; a layout open anywhere
    /// is known to be; a duplicated workspace is on the same one.
    #[test]
    fn copies_names_and_duplicates() {
        let (mut d, id) = two("shared-names");
        assert_eq!(d.app.workspaces_with(id), [1, 2]);
        d.app.rename_layout("Swing");
        d.app.switch_workspace(0);
        assert_eq!(d.app.layout_name, "Swing");
        d.app.copy_layout();
        assert_ne!(d.app.layout_id, id);
        assert_eq!(d.app.workspaces_with(id), [2]);
        let had = studies(&d).len();
        d.app.add_study(by_id("rsi").unwrap());
        d.app.switch_workspace(1);
        assert_eq!((d.app.layout_id, studies(&d).len()), (id, had), "not in the original");
        d.app.duplicate_workspace(1);
        assert_eq!((d.app.ws.current, d.app.layout_id), (2, id));
        is(&d, "ETHUSDT", "1D");
        d.app.add_study(by_id("macd").unwrap());
        d.app.open_symbol(sym("BTCUSDT"));
        d.app.switch_workspace(1);
        is(&d, "ETHUSDT", "1D");
        assert_eq!(studies(&d).len(), had + 1);
        // No chart is in two workspaces under one key.
        let mut keys: Vec<u64> = d.app.open_charts().iter().map(|c| c.key).collect();
        let n = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), n);
    }

    /// A closed workspace comes back with its layout as it is by then.
    #[test]
    fn a_reopened_workspace_has_the_layout_as_it_is_now() {
        let (mut d, id) = two("shared-reopen");
        d.app.close_workspace(0);
        let had = studies(&d).len();
        d.app.add_study(by_id("rsi").unwrap());
        // Left for another layout, then for none.
        d.app.new_layout();
        d.app.modal = None;
        d.app.reopen_workspace();
        assert_eq!(d.app.layout_id, id);
        is(&d, "BTCUSDT", "1h");
        assert_eq!(studies(&d).len(), had + 1);
        let json = d.app.store.layout_json(id).unwrap().unwrap();
        assert!(json.contains("\"rsi\""));
    }

    /// Autosave off: a change is in every workspace that has the layout, and
    /// leaving asks only in the last of them.
    #[test]
    fn unsaved_changes_are_shared_and_asked_about_once() {
        let (mut d, id) = two("shared-by-hand");
        d.app.save_layout_now();
        d.app.set_layout_autosave(false);
        let had = studies(&d).len();
        d.app.add_study(by_id("rsi").unwrap());
        d.app.new_layout();
        assert!(d.app.untitled(), "not asked: the other workspace has it");
        d.app.modal = None;
        d.app.switch_workspace(0);
        is(&d, "BTCUSDT", "1h");
        assert_eq!(studies(&d).len(), had + 1);
        assert!(d.app.layout_unsaved());
        // A third one takes it as it is here, not as it was saved.
        d.app.new_workspace();
        d.app.load_layout(id);
        assert_eq!(studies(&d).len(), had + 1);
        assert!(d.app.layout_unsaved());
        d.app.switch_workspace(0);
        d.app.close_workspace(2);
        d.app.new_layout();
        assert!(matches!(d.app.modal, Some(crate::dialogs::Modal::SaveChanges(_))));
        d.app.modal = None;
        d.app.duplicate_workspace(0);
        assert!(d.app.layout_unsaved(), "nor in a duplicate");
        d.app.save_layout_now();
        d.app.switch_workspace(0);
        assert!(!d.app.layout_unsaved(), "saved in one, saved in all");
    }

    /// The grid is the layout's: another workspace gets the new cell on its
    /// own symbol, and a chart it had more of isn't lost.
    #[test]
    fn a_grid_changed_elsewhere_keeps_each_ones_symbols() {
        let (mut d, _) = two("shared-grid");
        d.app.set_grid(Grid::TwoCols);
        d.frame(vec![]);
        d.app.switch_workspace(0);
        assert_eq!(d.app.chart_count(), 2);
        let shown = |d: &Driver| -> Vec<String> {
            let l = d.app.layout_state();
            let of = |c: &crate::chart::ChartState| format!("{} {}", c.symbol.ticker(), c.tf.label());
            l.charts.iter().take(l.grid.count()).map(of).collect()
        };
        assert_eq!(shown(&d), ["BTCUSDT 1h", "BTCUSDT 1h"]);
        d.app.activate(1);
        d.app.open_symbol(sym("AAPL"));
        d.app.activate(0);
        d.app.switch_workspace(1);
        assert_eq!(shown(&d), ["ETHUSDT 1D", "ETHUSDT 1D"]);
        d.app.set_grid(Grid::One);
        d.app.switch_workspace(0);
        assert_eq!(shown(&d), ["BTCUSDT 1h"]);
        d.app.set_grid(Grid::TwoCols);
        assert_eq!(shown(&d), ["BTCUSDT 1h", "AAPL 1h"], "back where it was");
        let mut d = restart(d);
        assert_eq!(shown(&d), ["BTCUSDT 1h", "AAPL 1h"]);
        d.app.switch_workspace(1);
        assert_eq!(shown(&d)[0], "ETHUSDT 1D");
    }

    /// A price range set by hand and a compared symbol, its pane too, stay
    /// with the workspace, whatever pane an indicator takes elsewhere.
    #[test]
    fn scales_and_compared_symbols_stay_apart() {
        let (mut d, _) = two("shared-panes");
        d.app.add_compare(sym("AAPL"), CompareMode::Pane);
        let own = d.app.chart.compares[0].pane;
        assert!(own != 0);
        d.app.chart.panes[0].scale.auto = false;
        d.app.chart.panes[0].scale.lo = 5.0;
        d.app.switch_workspace(0);
        assert!(d.app.chart.compares.is_empty());
        assert!(d.app.chart.panes[0].scale.auto);
        let panes = d.app.chart.panes.len();
        d.app.add_study(by_id("rsi").unwrap());
        d.app.add_study(by_id("macd").unwrap());
        d.app.switch_workspace(1);
        assert!(!d.app.chart.panes[0].scale.auto);
        assert_eq!(d.app.chart.panes[0].scale.lo, 5.0);
        let c = &d.app.chart;
        assert_eq!(c.panes.len(), panes + 3);
        let pane = c.compares[0].pane;
        assert!(c.panes.iter().any(|p| p.id == pane));
        assert!(c.studies.iter().all(|s| s.pane != pane), "a pane of its own");
        let mut ids: Vec<u64> = c.panes.iter().map(|p| p.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), c.panes.len());
    }

    /// A row saved before this (no `view`), and one that can't be read,
    /// open on what the layout was saved with.
    #[test]
    fn older_rows_open_as_they_were() {
        let (mut d, id) = two("shared-old-rows");
        d.app.switch_workspace(0);
        d.app.close_workspace(1);
        let dir = d.dir.clone();
        d.app.on_exit_for_tests();
        let key = crate::workspaces::ROWS_KEY;
        let saved = d.app.store.value(key).unwrap();
        std::mem::forget(d);
        let mut v: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert!(v["list"][0].get("view").is_some());
        for odd in [serde_json::Value::Null, serde_json::json!({"charts": 7})] {
            v["list"][0]["view"] = odd;
            let mut store = opentern_core::Store::open(&dir).unwrap();
            store.set_value(key, &v.to_string()).unwrap();
            drop(store);
            let d = Driver::open(dir.clone());
            assert_eq!(d.app.layout_id, id);
            is(&d, "BTCUSDT", "1h");
            std::mem::forget(d);
        }
    }

    /// Taking its own setup changes nothing.
    #[test]
    fn its_own_setup_changes_nothing() {
        let (mut d, _) = two("shared-same");
        d.app.add_study(by_id("rsi").unwrap());
        d.app.add_compare(sym("AAPL"), CompareMode::Pane);
        d.app.set_grid(Grid::TwoCols);
        let now: LayoutState = d.app.layout_state();
        let json = |l: &LayoutState| serde_json::to_value(l).unwrap();
        let mut again = now.clone();
        again.take_setup(&now);
        assert_eq!(json(&again), json(&now));
    }

    /// A chart in its own window is its workspace's; another desk's
    /// workspace on the layout has the change when it's shown.
    #[test]
    fn windows_and_other_desks() {
        let (mut d, id) = two("shared-windows");
        d.app.set_grid(Grid::TwoCols);
        d.app.open_chart_window();
        d.frame(vec![]);
        assert_eq!(d.app.layout_state().windows.len(), 1);
        d.app.switch_workspace(0);
        assert!(d.app.layout_state().windows.is_empty());
        d.app.new_workspace();
        d.app.load_layout(id);
        assert!(d.app.layout_state().windows.is_empty());
        d.app.switch_workspace(1);
        assert_eq!(d.app.layout_state().windows.len(), 1);
        let mut d = restart(d);
        assert_eq!(d.app.layout_state().windows.len(), 1);
        d.app.switch_workspace(0);
        assert!(d.app.layout_state().windows.is_empty());
        // (The agent can open another desk's layout.)
        let had = studies(&d).len();
        let tree = crate::desk::Node::main();
        d.app.add_desk("Second", tree);
        d.app.load_layout(id);
        d.app.add_study(by_id("rsi").unwrap());
        d.app.switch_desk(0);
        assert_eq!((d.app.layout_id, studies(&d).len()), (id, had + 1));
        is(&d, "BTCUSDT", "1h");
        assert_eq!(d.app.panics, 0);
    }

    /// Anything done in any order: each workspace is always on its own
    /// symbol and interval, and all of a layout's have the same setup.
    #[test]
    fn whatever_is_done_each_keeps_its_own() {
        let mut seed = 7u64;
        let mut roll = move |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let mut d = Driver::new("shared-random");
        let ids: Vec<i64> = {
            d.app.save_layout_now();
            let one = d.app.layout_state();
            let (b, _) = d.app.create_layout_with("B".into(), &one).unwrap();
            vec![d.app.layout_id, b]
        };
        let names = ["BTCUSDT", "ETHUSDT", "AAPL", "SPY"];
        let tfs = ["5m", "1h", "4h", "1D"];
        // What each workspace should be on, and each layout's indicators.
        let mut want = vec![at(&d)];
        let mut layout = vec![0usize];
        let mut has = [studies(&d).len(); 2];
        let mut lines = [std::collections::BTreeMap::new(), std::collections::BTreeMap::new()];
        for step in 0..400 {
            let w = d.app.ws.current;
            let l = layout[w];
            match roll(10) {
                0 if want.len() < 5 => {
                    let to = roll(2);
                    d.app.new_workspace();
                    d.app.load_layout(ids[to]);
                    d.app.modal = None;
                    want.push(at(&d));
                    layout.push(to);
                }
                1 if want.len() < 5 => {
                    d.app.duplicate_workspace(w);
                    want.insert(w + 1, want[w].clone());
                    layout.insert(w + 1, l);
                }
                2 if want.len() > 2 => {
                    d.app.close_workspace(w);
                    want.remove(w);
                    layout.remove(w);
                }
                3 => {
                    let to = roll(2);
                    d.app.load_layout(ids[to]);
                    if to != l {
                        want[w] = at(&d);
                        layout[w] = to;
                    }
                }
                4 => {
                    d.app.open_symbol(sym(names[roll(4)]));
                    d.app.set_interval(tf(tfs[roll(4)]));
                    want[w] = at(&d);
                }
                5 if has[l] < 6 => {
                    d.app.add_study(by_id(["rsi", "macd", "ema"][roll(3)]).unwrap());
                    has[l] += 1;
                }
                6 if has[l] > 0 => {
                    let uid = d.app.chart.studies[roll(has[l])].uid;
                    d.app.chart.remove_study(uid);
                    has[l] -= 1;
                }
                7 => {
                    line(&mut d, step as f64);
                    *lines[l].entry(want[w].0.clone()).or_insert(0) += 1;
                }
                8 => d.app.autosave(true),
                _ => d.app.switch_workspace(roll(want.len())),
            }
            if step % 90 == 89 {
                d = restart(d);
            }
            let w = d.app.ws.current;
            assert_eq!(at(&d), want[w], "step {step}");
            assert_eq!(d.app.layout_id, ids[layout[w]], "step {step}");
            assert_eq!(studies(&d).len(), has[layout[w]], "step {step}");
            let drawn = lines[layout[w]].get(&want[w].0).copied().unwrap_or(0);
            assert_eq!(d.app.chart.drawings.len(), drawn, "step {step}");
        }
        for w in 0..want.len() {
            d.app.switch_workspace(w);
            assert_eq!(at(&d), want[w]);
            assert_eq!(studies(&d).len(), has[layout[w]]);
        }
        assert_eq!(d.app.panics, 0);
    }
}
