//! Saves that failed (a full disk, a locked or damaged database): the user is
//! told, what wasn't written stays in memory, and it's tried again every
//! couple of seconds until it's in (issue #128).

use crate::app::App;
use crate::i18n::nt;
use crate::icons::ph;
use std::time::{Duration, Instant};

const RETRY: Duration = Duration::from_secs(2);
const CARD: &str = "save-failed";

/// What's on screen but not in the database.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unsaved {
    /// The layout on screen (`autosave` tries it again, or the user does).
    Layout,
    /// The layouts of workspaces that aren't shown.
    OtherLayouts,
    /// The row of workspaces.
    Rows,
    Watchlists,
    Flags,
    Paper,
    Alerts,
    Indices,
    /// The devices paired for sending workspaces.
    Paired,
    /// Small settings by key (`save_value`).
    Values,
}

/// A saved list, without the entries that can't be read (written by a newer
/// Opentern, or damaged): one of them mustn't take the others with it the
/// next time the list is saved. `None` when it isn't a list at all.
pub(crate) fn read_each<T: serde::de::DeserializeOwned>(json: &str) -> Option<Vec<T>> {
    each_that_reads(&mut serde_json::Deserializer::from_str(json)).ok()
}

/// [`read_each`] for a list inside something saved (`deserialize_with`).
pub(crate) fn each_that_reads<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let list: Vec<serde_json::Value> = serde::Deserialize::deserialize(d)?;
    let n = list.len();
    let read: Vec<T> = list
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect();
    if read.len() < n {
        crate::diag::crumb(format!("left out {} saved entries that can't be read", n - read.len()));
    }
    Ok(read)
}

/// A saved part that can be left out when it doesn't read, instead of
/// losing what it's in (`deserialize_with`).
pub(crate) fn if_it_reads<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let v: serde_json::Value = serde::Deserialize::deserialize(d)?;
    Ok(serde_json::from_value(v).ok())
}

/// [`each_that_reads`] for a layout's drawings, by symbol.
pub(crate) fn drawings_that_read<'de, D, T>(
    d: D,
) -> Result<Option<std::collections::BTreeMap<String, Vec<T>>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let map: Option<std::collections::BTreeMap<String, serde_json::Value>> = serde::Deserialize::deserialize(d)?;
    Ok(map.map(|m| {
        m.into_iter()
            .map(|(k, v)| (k, each_that_reads(v).unwrap_or_default()))
            .collect()
    }))
}

#[derive(Default)]
pub(crate) struct Saving {
    unsaved: Vec<Unsaved>,
    /// The settings that failed, as they should be saved.
    values: std::collections::BTreeMap<String, String>,
    tried: Option<Instant>,
    /// A retry nobody asked for: it doesn't bring the card back.
    pub(crate) quiet: bool,
}

impl App {
    /// Notes how saving `what` went; true when it's in. The card stays until
    /// everything that failed is saved.
    pub(crate) fn saving(&mut self, what: Unsaved, result: Result<(), String>) -> bool {
        let Err(e) = result else {
            self.nothing_unsaved(what);
            return true;
        };
        crate::diag::crumb(format!("couldn't save ({what:?}): {e}"));
        let known = self.is_unsaved(what);
        self.later(what);
        self.saves.tried = Some(Instant::now());
        if !known || !self.saves.quiet {
            self.notify_alert(CARD, ph::WARNING, nt!("Couldn't save your changes"), &e);
        }
        false
    }

    /// Saves a small setting; one that fails is said and tried again.
    pub(crate) fn save_value(&mut self, key: &str, value: &str) {
        let result = self.store.set_value(key, value);
        match &result {
            Ok(()) => self.saves.values.remove(key),
            Err(_) => self.saves.values.insert(key.into(), value.into()),
        };
        if result.is_err() || self.saves.values.is_empty() {
            self.saving(Unsaved::Values, result.map_err(|e| e.to_string()));
        }
    }

    /// `what` still has to be saved (the user has been told).
    pub(crate) fn later(&mut self, what: Unsaved) {
        if !self.is_unsaved(what) {
            self.saves.unsaved.push(what);
        }
    }

    pub(crate) fn is_unsaved(&self, what: Unsaved) -> bool {
        self.saves.unsaved.contains(&what)
    }

    /// `what` is saved, or was given up.
    pub(crate) fn nothing_unsaved(&mut self, what: Unsaved) {
        if self.is_unsaved(what) {
            self.saves.unsaved.retain(|w| *w != what);
            if self.saves.unsaved.is_empty() {
                self.clear_alert(CARD);
            }
        }
    }

    /// Something asked for once (a template, a favourite) wasn't saved:
    /// nothing pretends it was, so it's only said.
    pub(crate) fn couldnt_save(&mut self, e: impl std::fmt::Display) {
        crate::diag::crumb(format!("couldn't save: {e}"));
        self.notify(ph::WARNING, nt!("Couldn't save your changes"), &e.to_string(), None);
    }

    /// Tries again what failed (`force`: now, the app is closing).
    pub(crate) fn retry_saves(&mut self, force: bool) {
        if self.saves.unsaved.is_empty() && self.alerts.unsaved.is_empty() {
            return;
        }
        if !force && self.saves.tried.is_some_and(|t| t.elapsed() < RETRY) {
            return;
        }
        self.saves.tried = Some(Instant::now());
        for what in self.saves.unsaved.clone() {
            match what {
                // `autosave` and the alerts below see to these.
                Unsaved::Layout | Unsaved::Alerts => {}
                Unsaved::OtherLayouts if !self.layout_autosave => self.nothing_unsaved(what),
                Unsaved::OtherLayouts => {
                    self.save_other_workspaces();
                }
                Unsaved::Rows => self.save_rows(true),
                Unsaved::Watchlists => {
                    self.write_watchlists();
                }
                Unsaved::Flags => self.save_flags(),
                Unsaved::Paper => self.save_paper_now(),
                Unsaved::Indices => self.write_indices(),
                Unsaved::Paired => self.nearby_save(),
                Unsaved::Values => {
                    for (key, value) in self.saves.values.clone() {
                        self.save_value(&key, &value);
                    }
                }
            }
        }
        if !self.alerts.unsaved.is_empty() || self.is_unsaved(Unsaved::Alerts) {
            let result = self.alerts.retry(&mut self.store);
            self.saving(Unsaved::Alerts, result);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::drive::Driver;
    use crate::layouts::Then;

    fn sql_on(d: &Driver, sql: &str) {
        rusqlite::Connection::open(d.dir.join("opentern.db"))
            .and_then(|c| c.execute_batch(sql))
            .unwrap();
    }

    /// Makes writes to `table` fail, from a second connection, until `mend`.
    pub(crate) fn break_table(d: &Driver, table: &str) {
        let sql = format!(
            "CREATE TRIGGER broken_{table} BEFORE INSERT ON {table} BEGIN SELECT RAISE(ABORT, 'write failed'); END;"
        );
        sql_on(d, &sql);
    }

    pub(crate) fn mend(d: &Driver, table: &str) {
        sql_on(d, &format!("DROP TRIGGER broken_{table};"));
    }

    fn card(d: &Driver) -> bool {
        d.app.notes.list.iter().any(|n| n.title == "Couldn't save your changes")
    }

    fn other_tf(d: &Driver) -> opentern_core::Timeframe {
        let label = if d.app.chart.tf.label() == "1D" { "4h" } else { "1D" };
        opentern_core::Timeframe::parse(label).unwrap()
    }

    /// One entry that can't be read (a newer Opentern's, or damaged) is
    /// left out; the rest of the list stays.
    #[test]
    fn one_unreadable_entry_doesnt_take_the_list_with_it() {
        use crate::watchlists::Item;
        let btc = opentern_core::Symbol::bare("BINANCE:BTCUSDT");
        let ok = serde_json::to_string(&btc).unwrap();
        let odd = ok.replace("\"kind\":\"Crypto\"", "\"kind\":\"Bond\"");
        assert_ne!(ok, odd);
        let items: Vec<Item> = read_each(&format!("[{ok},{odd},{{\"section\":\"A\"}}]")).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0], Item::Symbol(btc));
        assert!(read_each::<Item>("{}").is_none());
        // Paper accounts are read the same way.
        let mut d = Driver::new("save-one-odd-account");
        let good = serde_json::to_string(&d.app.paper.account).unwrap();
        let json = format!("{{\"accounts\":[{{\"balance\":\"?\"}},{good}],\"active\":1}}");
        d.app.store.set_value("paper_accounts", &json).unwrap();
        let paper = crate::paper::Paper::load(&d.app.store);
        assert_eq!(paper.account, d.app.paper.account);
        assert!(paper.others.is_empty());
    }

    /// The same in a layout: a drawing or an indicator that can't be read
    /// goes, the charts and everything else on them stay.
    #[test]
    fn a_layout_opens_without_what_it_cant_read() {
        let mut d = Driver::new("save-odd-layout");
        let volume = opentern_series::builtins::by_id("volume").unwrap();
        d.app.add_study(volume);
        d.app.save_layout_now();
        let json = d.app.store.layout_json(d.app.layout_id).unwrap().unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let studies = v["charts"][0]["studies"].as_array().unwrap().len();
        assert!(studies > 0);
        let line = serde_json::json!({"id": 1, "tool": "TrendLine", "pts": [], "style": {"color": 0, "width": 1}});
        let odd = serde_json::json!({"id": 2, "tool": "Hologram", "pts": [], "style": {}});
        v["drawings"] = serde_json::json!({"BINANCE:BTCUSDT": [line, odd], "NASDAQ:AAPL": 3});
        (v["charts"][0]["studies"].as_array_mut().unwrap()).push(serde_json::json!({"id": 7}));
        let l = crate::multi::LayoutState::parse(&v.to_string()).unwrap();
        assert_eq!(l.charts[0].studies.len(), studies);
        let drawn = l.drawings.unwrap();
        assert_eq!((drawn["BINANCE:BTCUSDT"].len(), drawn["NASDAQ:AAPL"].len()), (1, 0));
        // None and nothing at all still read.
        v["drawings"] = serde_json::Value::Null;
        assert!(
            crate::multi::LayoutState::parse(&v.to_string())
                .unwrap()
                .drawings
                .is_none()
        );
        v.as_object_mut().unwrap().remove("drawings");
        assert!(
            crate::multi::LayoutState::parse(&v.to_string())
                .unwrap()
                .drawings
                .is_none()
        );
    }

    /// Custom indices that couldn't be saved are tried again.
    #[test]
    fn indices_are_saved_once_they_can_be() {
        let mut d = Driver::new("save-fails-indices");
        break_table(&d, "settings");
        d.app.save_indices();
        assert!(d.app.is_unsaved(Unsaved::Indices) && card(&d));
        mend(&d, "settings");
        d.app.retry_saves(true);
        assert!(!d.app.is_unsaved(Unsaved::Indices));
    }

    /// Issue #128: Save that fails keeps the layout open and unsaved; once
    /// it works again, Save goes through.
    #[test]
    fn a_failed_layout_save_keeps_the_layout_open() {
        let mut d = Driver::new("save-fails-layout");
        d.app.save_layout_now();
        let id = d.app.layout_id;
        d.app.set_layout_autosave(false);
        let tf = other_tf(&d);
        d.app.set_interval(tf);
        assert!(d.app.layout_unsaved());
        let before = d.app.store.layout_json(id).unwrap();
        break_table(&d, "layouts");
        assert!(!d.app.save_layout_now());
        assert!(d.app.layout_unsaved() && card(&d));
        for then in [Then::New, Then::Open(id + 1)] {
            d.app.after_prompt(true, then);
            assert_eq!((d.app.layout_id, d.app.chart.tf), (id, tf), "still here");
            assert!(d.app.layout_unsaved());
        }
        assert_eq!(d.app.store.layout_json(id).unwrap(), before);
        mend(&d, "layouts");
        d.app.after_prompt(true, Then::New);
        assert_ne!(d.app.layout_id, id);
        assert!(!d.app.is_unsaved(Unsaved::Layout));
        d.app.modal = None;
        d.app.load_layout(id);
        assert_eq!(d.app.chart.tf, tf, "the retry saved it");
    }

    /// A small setting that couldn't be saved says so, and the newest value
    /// is written once it can be.
    #[test]
    fn a_failed_setting_says_so_and_is_tried_again() {
        let mut d = Driver::new("save-fails-setting");
        break_table(&d, "settings");
        d.app.screener.setup.tf = "4h".into();
        d.app.save_screener();
        assert!(d.app.is_unsaved(Unsaved::Values) && card(&d));
        d.app.save_value("lab", "old");
        d.app.save_value("lab", "new");
        d.app.on_exit_for_tests();
        let stored = |d: &Driver, k: &str| opentern_core::Store::open(&d.dir).unwrap().value(k);
        assert_eq!(stored(&d, "lab"), None);
        mend(&d, "settings");
        d.app.on_exit_for_tests();
        assert_eq!(stored(&d, "lab").as_deref(), Some("new"));
        assert!(stored(&d, "screener").unwrap().contains("4h"));
        assert_eq!(d.app.saves.unsaved, []);
    }

    /// With Autosave on, a change that couldn't be written is written later
    /// with no other change, and a layout isn't left until it's saved.
    #[test]
    fn autosave_tries_again() {
        let mut d = Driver::new("save-fails-auto");
        d.app.save_layout_now();
        let id = d.app.layout_id;
        let tf = other_tf(&d);
        break_table(&d, "layouts");
        d.app.set_interval(tf);
        d.app.on_exit_for_tests();
        assert!(d.app.is_unsaved(Unsaved::Layout) && card(&d));
        d.app.new_layout();
        assert_eq!(d.app.layout_id, id, "not left");
        d.app.rename_layout("Other");
        assert_ne!(d.app.layout_name, "Other", "not renamed");
        // Another workspace: its charts are kept, and saved later.
        d.app.add_blank_workspace();
        assert!(d.app.is_unsaved(Unsaved::OtherLayouts));
        d.app.close_workspace(0);
        assert_eq!(d.app.ws.list.len(), 2, "not closed before it's saved");
        // An Untitled one stays Untitled.
        d.app.save_from_menu();
        assert!(d.app.untitled());
        mend(&d, "layouts");
        d.app.on_exit_for_tests();
        assert!(!d.app.is_unsaved(Unsaved::OtherLayouts));
        let saved = crate::workspaces::parse_layout(&d.app.store.layout_json(id).unwrap().unwrap()).unwrap();
        assert_eq!(saved.charts[0].tf, tf);
    }

    #[test]
    fn a_failed_watchlist_save_says_so_and_is_tried_again() {
        let mut d = Driver::new("save-fails-lists");
        d.app.save_watchlists();
        break_table(&d, "watchlists");
        d.app.watchlists[0].name = "Renamed".into();
        d.app.save_watchlists();
        assert!(d.app.is_unsaved(Unsaved::Watchlists) && card(&d));
        let cards = d.app.notes.list.len();
        d.app.on_exit_for_tests();
        assert_eq!(d.app.notes.list.len(), cards, "a retry is quiet");
        let stored = |d: &Driver| opentern_core::Store::open(&d.dir).unwrap().watchlists()[0].name.clone();
        assert_ne!(stored(&d), "Renamed");
        mend(&d, "watchlists");
        d.app.on_exit_for_tests();
        assert_eq!(stored(&d), "Renamed");
        assert!(!d.app.is_unsaved(Unsaved::Watchlists));
    }

    #[test]
    fn alerts_that_cant_be_saved_are_kept_or_refused() {
        use opentern_engine::alerts::{Alert, Condition, Op};
        let mut d = Driver::new("save-fails-alerts");
        let a = Alert {
            symbol: "TEST:X".into(),
            tf: "1h".into(),
            condition: Condition::Price {
                op: Op::GreaterThan,
                value: 1.0,
            },
            ..Default::default()
        };
        d.app.save_alert(a.clone());
        break_table(&d, "alerts");
        d.app.save_alert(a);
        assert_eq!(d.app.alerts.list.len(), 1, "a new one isn't there");
        assert!(card(&d));
        let mut edited = d.app.alerts.list[0].0.clone();
        edited.active = false;
        d.app.save_alert(edited);
        assert!(!d.app.alerts.list[0].0.active, "an edit holds");
        mend(&d, "alerts");
        d.app.on_exit_for_tests();
        assert!(d.app.alerts.unsaved.is_empty() && !d.app.is_unsaved(Unsaved::Alerts));
        assert!(d.app.store.alerts()[0].1.contains("\"active\":false"));
    }
}
