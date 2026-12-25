//! What the Screener and the Strategy Lab's portfolio run on: one of the
//! user's watchlists or custom indices.

use crate::app::App;
use crate::i18n::tr;
use crate::icons::ph;
use crate::side::HotList;
use crate::widgets as w;
use egui::{Align, Layout, Ui, vec2};
use opentern_core::Symbol;
use opentern_data::feeds::{HotKind, HotMarket};
use serde::{Deserialize, Serialize};

/// A list to run on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "Saved")]
pub enum Universe {
    /// None picked yet: the first there is.
    #[default]
    First,
    Watchlist(i64),
    /// A custom index, by its ticker.
    Index(String),
    /// A hotlist, whose symbols change as the market does (the Screener's
    /// only: a backtest over today's gainers would flatter itself).
    Hotlist(Hot),
}

/// A hotlist, saved by name.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Hot(pub HotList);

/// The hotlists there are (no volume list for India), with their saved
/// names.
const HOT: [(&str, HotList); 8] = [
    ("crypto-gainers", (HotMarket::Crypto, HotKind::Gainers)),
    ("crypto-losers", (HotMarket::Crypto, HotKind::Losers)),
    ("crypto-volume", (HotMarket::Crypto, HotKind::Volume)),
    ("us-gainers", (HotMarket::UsStocks, HotKind::Gainers)),
    ("us-losers", (HotMarket::UsStocks, HotKind::Losers)),
    ("us-volume", (HotMarket::UsStocks, HotKind::Volume)),
    ("india-gainers", (HotMarket::India, HotKind::Gainers)),
    ("india-losers", (HotMarket::India, HotKind::Losers)),
];

impl From<String> for Hot {
    fn from(s: String) -> Hot {
        Hot(HOT.iter().find(|h| h.0 == s).unwrap_or(&HOT[2]).1)
    }
}

impl From<Hot> for String {
    fn from(h: Hot) -> String {
        HOT.iter().find(|x| x.1 == h.0).map_or("", |x| x.0).to_string()
    }
}

impl Hot {
    /// Its name on screen, in the app's language.
    fn name(self) -> String {
        let market = match self.0.0 {
            HotMarket::Crypto => tr("Crypto"),
            HotMarket::UsStocks => "NYSE · NASDAQ",
            HotMarket::India => "NSE · BSE",
        };
        let kind = match self.0.1 {
            HotKind::Gainers => tr("Gainers"),
            HotKind::Losers => tr("Losers"),
            HotKind::Volume => tr("Volume leaders"),
        };
        format!("{market} · {kind}")
    }

    /// Its name to the agent.
    fn key(self) -> String {
        String::from(self).replace('-', " ")
    }
}

/// As saved. Before 0.4.0 it could also be one of three built-in lists.
#[derive(Deserialize)]
enum Saved {
    First,
    Watchlist(i64),
    Index(String),
    Hotlist(Hot),
    Preset(String),
}

impl From<Saved> for Universe {
    fn from(s: Saved) -> Universe {
        match s {
            Saved::Watchlist(id) => Universe::Watchlist(id),
            Saved::Index(ticker) => Universe::Index(ticker),
            Saved::Hotlist(h) => Universe::Hotlist(h),
            Saved::First => Universe::First,
            Saved::Preset(_gone) => Universe::First,
        }
    }
}

type Named = (Universe, String);

impl App {
    /// The watchlists, then the custom indices, that have symbols.
    fn universes(&self) -> (Vec<Named>, Vec<Named>) {
        let full = |(u, _): &Named| !self.universe_symbols(u).is_empty();
        let lists = self.watchlists.iter();
        let lists = lists.map(|l| (Universe::Watchlist(l.id), l.name.clone()));
        let indices = self.indices.defs.iter();
        let indices = indices.map(|d| (Universe::Index(d.ticker.clone()), d.name.clone()));
        (lists.filter(full).collect(), indices.filter(full).collect())
    }

    /// The one `u` stands for: the first there is when none was picked, or
    /// the one that was is gone or empty. None when there are none.
    pub(crate) fn universe(&self, u: &Universe) -> Option<Named> {
        if let Universe::Hotlist(h) = u {
            return Some((u.clone(), h.name()));
        }
        let (lists, indices) = self.universes();
        let mut all = lists.into_iter().chain(indices);
        let first = all.next()?;
        if first.0 == *u {
            return Some(first);
        }
        all.find(|(k, _)| k == u).or(Some(first))
    }

    /// An index's are the members that count (ticked on its board).
    pub(crate) fn universe_symbols(&self, u: &Universe) -> Vec<Symbol> {
        match u {
            Universe::First => Vec::new(),
            Universe::Watchlist(id) => {
                let list = self.watchlists.iter().find(|l| l.id == *id);
                list.map(|l| l.symbols()).unwrap_or_default()
            }
            Universe::Index(ticker) => {
                let def = self.indices.defs.iter().find(|d| d.ticker == *ticker);
                let on = def.map(|d| d.members.iter().filter(|m| d.includes(&m.id)).cloned());
                on.map(|m| m.collect()).unwrap_or_default()
            }
            // As last fetched.
            Universe::Hotlist(h) => match self.lists.hot(h.0) {
                Some(Ok(rows)) => rows.iter().map(|r| r.symbol.clone()).collect(),
                _ => Vec::new(),
            },
        }
    }

    /// The agent's pick, by name (or an index's ticker).
    pub(crate) fn universe_named(&self, name: &str) -> Result<Universe, String> {
        use crate::claude::control::norm;
        let want = norm(name);
        let list = self.watchlists.iter().find(|l| norm(&l.name) == want);
        let index = || {
            let is = |d: &&crate::indices::IndexDef| [&d.name, &d.ticker, &d.id()].iter().any(|n| norm(n) == want);
            self.indices.defs.iter().find(is)
        };
        let found = list.map(|l| Universe::Watchlist(l.id));
        let found = found.or_else(|| index().map(|d| Universe::Index(d.ticker.clone())));
        match found {
            Some(u) if self.universe_symbols(&u).is_empty() => Err(format!("\"{name}\" has no symbols.")),
            Some(u) => Ok(u),
            None => Err(format!(
                "No watchlist or custom index called \"{name}\". {}",
                self.universes_there()
            )),
        }
    }

    /// The same for the Screener, which runs on hotlists too.
    pub(crate) fn screen_universe_named(&self, name: &str) -> Result<Universe, String> {
        use crate::claude::control::norm;
        let hot = HOT.iter().map(|h| Hot(h.1)).find(|h| norm(&h.key()) == norm(name));
        self.universe_named(name).or_else(|e| match hot {
            Some(h) => Ok(Universe::Hotlist(h)),
            None => Err(format!("{e} {}", hotlists_there())),
        })
    }

    /// What the agent can pick from, in words.
    pub(crate) fn universes_there(&self) -> String {
        let names = |all: Vec<Named>| match all.is_empty() {
            true => "none".to_string(),
            false => all.into_iter().map(|(_, n)| n).collect::<Vec<_>>().join(", "),
        };
        let (lists, indices) = self.universes();
        format!(
            "Watchlists: {}. Custom indices: {}. Any other set of symbols needs a watchlist first (watchlist create).",
            names(lists),
            names(indices)
        )
    }

    /// The dropdown: Watchlists and Indices each open into the user's own,
    /// or with only one kind its lists show straight away. `label` is shown
    /// for the one picked (the agent's cursor holds the last one back),
    /// `empty` when there are none; without it hotlists are offered, so there
    /// always are. What was picked.
    pub(crate) fn universe_picker(
        &mut self,
        ui: &mut Ui,
        id: &str,
        width: f32,
        now: &Universe,
        label: Option<String>,
        empty: Option<&str>,
    ) -> Option<Universe> {
        let t = self.t();
        let picked = self.universe(now);
        let on = picked.as_ref().map(|p| p.0.clone());
        let label = match label.or(picked.map(|p| p.1)) {
            Some(l) => egui::RichText::new(l),
            None => egui::RichText::new(tr("None")).color(t.text3),
        };
        let still = self.still_menu.as_deref() == Some(id);
        // egui's combo cuts its text to the room it's given, not to its width.
        let size = vec2(width, ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
            let combo = w::combo(id).selected_text(label).width(width).truncate();
            let r = combo.show_ui(ui, |ui| {
                let (lists, indices) = self.universes();
                let hot = HOT.iter().filter(|_| empty.is_none()).map(|h| Hot(h.1));
                let hot: Vec<Named> = hot.map(|h| (Universe::Hotlist(h), h.name())).collect();
                let on = on.as_ref();
                let all = [
                    (ph::LIST_BULLETS, tr("Watchlists"), &lists),
                    (ph::CHART_PIE_SLICE, tr("Indices"), &indices),
                    (ph::FIRE, tr("Hotlists"), &hot),
                ];
                let groups: Vec<_> = all.into_iter().filter(|g| !g.2.is_empty()).collect();
                match groups.len() {
                    0 => {
                        ui.set_width(220.0);
                        ui.add_space(4.0);
                        let text = egui::RichText::new(empty.unwrap_or_default()).color(t.text3);
                        ui.add(egui::Label::new(text).wrap().selectable(false));
                        ui.add_space(4.0);
                        None
                    }
                    1 => rows(ui, groups[0].2, on),
                    _ => {
                        let wide = groups.iter().map(|g| w::menu_row_width(ui, true, g.1, "", 24.0));
                        ui.set_min_width(wide.fold(150.0, f32::max));
                        let mut to = None;
                        for (k, (icon, name, all)) in groups.into_iter().enumerate() {
                            if still && k == 0 && !ui.is_sizing_pass() {
                                use egui::containers::menu::{MenuState, SubMenu};
                                self.still_menu = None;
                                let list = SubMenu::id_from_widget_id(ui.next_auto_id());
                                MenuState::mark_shown(ui.ctx(), list);
                                MenuState::from_ui(ui, |s, _| s.open_item = Some(list));
                            }
                            let wide = all.iter().map(|(_, n)| w::menu_row_width(ui, false, n, "", 34.0));
                            let wide = wide.fold(170.0, f32::max).min(320.0);
                            let pick = w::submenu(ui, &t, Some(icon), name, wide, |ui| {
                                let area = egui::ScrollArea::vertical().max_height(320.0);
                                area.show(ui, |ui| rows(ui, all, on)).inner
                            });
                            to = to.or(pick.flatten());
                        }
                        if to.is_some() {
                            ui.close();
                        }
                        to
                    }
                }
            });
            if still && self.still_menu.is_some() {
                egui::Popup::open_id(ui.ctx(), r.response.id.with("popup"));
            }
            r.inner.flatten()
        })
        .inner
    }
}

/// The hotlists by the names the agent gives them.
pub(crate) fn hotlists_there() -> String {
    let names: Vec<String> = HOT.iter().map(|h| Hot(h.1).key()).collect();
    format!("Hotlists (they change with the market): {}.", names.join(", "))
}

fn rows(ui: &mut Ui, all: &[Named], on: Option<&Universe>) -> Option<Universe> {
    let mut to = None;
    for (u, name) in all {
        if w::option(ui, on == Some(u), name.as_str()).clicked() {
            to = Some(u.clone());
        }
    }
    to
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Driver;
    use crate::shell::Tab;
    use crate::watchlists::Watchlist;

    fn settle(d: &mut Driver) {
        (0..12).for_each(|_| d.frame(vec![]));
    }

    fn screener(name: &str) -> Driver {
        let mut d = Driver::new(name);
        d.app.layout.tab = Some(Tab::Screener);
        d.app.layout.widget = None;
        settle(&mut d);
        d
    }

    /// Opens the Screener's dropdown (its button's text starts there).
    fn open(d: &mut Driver, label: &str) {
        let at = d.text_rects(label);
        let at = at.iter().max_by(|a, b| a.top().total_cmp(&b.top()));
        d.click(at.unwrap_or_else(|| panic!("no {label}")).center());
        settle(d);
    }

    fn click(d: &mut Driver, text: &str) {
        let at = d.text_rect(text).unwrap_or_else(|| panic!("no {text}")).center();
        d.click(at);
        settle(d);
    }

    fn few(d: &Driver, id: i64, name: &str, n: usize) -> Watchlist {
        let items = d.app.watchlists[0].symbols().into_iter().take(n);
        Watchlist {
            id,
            name: name.into(),
            items: items.map(crate::watchlists::Item::Symbol).collect(),
        }
    }

    /// Watchlists and hotlists open into their own; indices too once there
    /// are some.
    #[test]
    fn each_kind_of_list_opens_into_its_own() {
        let mut d = screener("universe-nests");
        let first = d.app.watchlists[0].name.clone();
        let few = few(&d, 77, "Fewer", 2);
        let members = few.symbols();
        d.app.watchlists.push(few);
        settle(&mut d);
        assert_eq!(d.app.universe_name(), first);
        let row = |d: &mut Driver, name: &str| {
            let all = d.text_rects(name);
            all.iter()
                .map(|r| r.center())
                .max_by(|a, b| a.y.total_cmp(&b.y))
                .unwrap()
        };
        open(&mut d, &first);
        let at = row(&mut d, "Hotlists");
        d.move_to(at);
        settle(&mut d);
        assert!(d.text_rect("Crypto · Volume leaders").is_some());
        let at = row(&mut d, "Watchlists");
        d.move_to(at);
        settle(&mut d);
        click(&mut d, "Fewer");
        assert_eq!(d.app.screener.setup.universe, Universe::Watchlist(77));
        assert!(d.text_rects("Fewer").len() == 1, "picked, and the menu is away");

        d.app
            .upsert_index(None, "Pair index", members.clone(), Default::default());
        d.app.layout.tab = Some(Tab::Screener);
        settle(&mut d);
        open(&mut d, "Fewer");
        assert!(d.text_rect("Pair index").is_none(), "behind its row");
        let at = row(&mut d, "Indices");
        d.move_to(at);
        settle(&mut d);
        click(&mut d, "Pair index");
        assert_eq!(d.app.universe_name(), "Pair index");
        assert!(d.text_rect("Watchlists").is_none(), "the menu is away");
        // A member that doesn't count isn't screened either.
        let ticker = d.app.indices.defs[0].ticker.clone();
        let u = Universe::Index(ticker);
        assert_eq!(d.app.universe_symbols(&u).len(), 2);
        d.app.indices.defs[0].off = vec![members[0].id.clone()];
        assert_eq!(d.app.universe_symbols(&u), members[1..]);

        assert_eq!(d.app.panics, 0);
    }

    /// A screened index is the first row, apart from its members: always
    /// there, and not one of the matches.
    #[test]
    fn a_screened_index_tops_its_members() {
        use crate::screener::{Field, Filter, Op};
        let mut d = screener("universe-whole");
        let members = few(&d, 77, "Fewer", 3).symbols();
        d.app.upsert_index(None, "Trio", members.clone(), Default::default());
        let id = d.app.indices.defs[0].id();
        d.wait(|a| a.indices.defs[0].ready());
        d.app.layout.tab = Some(Tab::Screener);
        let ticker = d.app.indices.defs[0].ticker.clone();
        d.app.screener.setup.universe = Universe::Index(ticker);
        // A filter no symbol meets.
        d.app.screener.setup.filters = vec![Filter::new(Field::Rsi, Op::Above, 200.0)];
        // (The formulas are the whole process's: another test's app may set
        // its own just then.)
        for _ in 0..20 {
            d.app.save_indices();
            d.app.run_screener();
            d.wait(|a| a.screener.pending == 0);
            if d.app.screener.whole().is_some_and(|r| r.error.is_none()) {
                break;
            }
        }
        assert_eq!(d.app.screener.rows.len(), 4);
        let whole = d.app.screener.whole().unwrap();
        assert_eq!((&whole.symbol.id, &whole.error), (&id, &None));
        assert!(whole.get(Field::Rsi).is_finite(), "measured like any other");
        assert!(d.app.screener.matches().is_empty());
        // Worst first or best first, its card is above them, their heading
        // in between.
        d.app.screener.setup.filters.clear();
        assert_eq!(d.app.screener.matches().len(), 3);
        settle(&mut d);
        let lowest = |d: &mut Driver, s: &str| d.text_rects(s).iter().map(|r| r.top()).fold(0.0, f32::max);
        let top = lowest(&mut d, "Trio");
        let heading = lowest(&mut d, "Members");
        let mut tops: Vec<f32> = members.iter().map(|m| lowest(&mut d, m.ticker())).collect();
        tops.sort_by(f32::total_cmp);
        assert!(top < heading && heading < tops[0], "{top} {heading} {tops:?}");
        assert!((tops[1] - tops[0] - 36.0).abs() < 1.0, "{tops:?}");
        // The agent's: apart from the members too.
        let v = d.app.screener_results(50);
        let v: serde_json::Value = serde_json::from_str(v["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            (v["symbols"].as_u64(), v["index"]["symbol"].as_str()),
            (Some(3), Some(id.as_str()))
        );
        assert_eq!(v["rows"].as_array().unwrap().len(), 3);
        assert_eq!(d.app.panics, 0);
    }

    /// No list of the user's own: Run waits, and hotlists are still there.
    #[test]
    fn without_lists_there_are_hotlists() {
        let mut d = screener("universe-none");
        d.app.watchlists[0].items.clear();
        settle(&mut d);
        assert_eq!(d.app.universe(&Universe::First), None);
        open(&mut d, "None");
        assert!(d.text_rect("Crypto · Volume leaders").is_some());
        let run = d.app.screener.run;
        d.app.run_screener();
        assert_eq!(d.app.screener.run, run);
        click(&mut d, "Crypto · Volume leaders");
        assert!(matches!(d.app.screener.setup.universe, Universe::Hotlist(_)));
        assert_eq!(d.app.panics, 0);
    }

    /// Saves that name a built-in list, or a watchlist that's gone, fall
    /// to the first there is.
    #[test]
    fn lists_that_are_gone_give_way() {
        let mut d = screener("universe-gone");
        let first = d.app.watchlists[0].name.clone();
        let old: Universe = serde_json::from_str(r#"{"Preset":"US large caps"}"#).unwrap();
        assert_eq!(old, Universe::First);
        for u in [old, Universe::Watchlist(9999), Universe::Index("GONE".into())] {
            assert_eq!(d.app.universe(&u).unwrap().1, first);
            let again: Universe = serde_json::from_str(&serde_json::to_string(&u).unwrap()).unwrap();
            assert_eq!(again, u);
        }
        // The agent's names: a list, an index by ticker, and what isn't there.
        d.app.watchlists.push(few(&d, 77, "Fewer", 2));
        d.app.watchlists.push(few(&d, 78, "Bare", 0));
        assert_eq!(d.app.universe_named("fewer"), Ok(Universe::Watchlist(77)));
        assert!(d.app.universe_named("Bare").unwrap_err().contains("no symbols"));
        assert!(d.app.universe_named("US large caps").unwrap_err().contains("Fewer"));
    }
}
