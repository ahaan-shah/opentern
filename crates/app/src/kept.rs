//! Saved things this Opentern can't read (from a newer one, or damaged) are
//! copied aside at launch, before the next save writes over them, and put
//! back once a version that reads them opens the workspace (issue #169).
//!
//! What's read as a list keeps the entries that do read, so only the others
//! go aside. The copies are the store's (`Store::keep_aside`): one that
//! can't be written holds back saves of what it's a copy of.

use crate::saving::read_each;
use crate::watchlists::Item;
use opentern_core::Store;
use serde_json::Value;

/// What was put aside at this launch.
#[derive(Default)]
pub(crate) struct Aside {
    pub(crate) desks: bool,
    pub(crate) other: bool,
}

/// Something saved as a list, under its settings key.
pub(crate) struct Kind {
    pub(crate) key: String,
    /// The field its list is in; none when the value is the list.
    pub(crate) list: Option<&'static str>,
    /// The value as a whole reads (its list may be missing entries).
    pub(crate) opens: fn(&str) -> bool,
    pub(crate) reads: fn(&Value) -> bool,
    /// These are the same entry.
    pub(crate) same: fn(&Value, &Value) -> bool,
    /// The field with a name no two of them share: one that comes back
    /// beside another of its name gets a number.
    pub(crate) named: Option<&'static str>,
}

/// A setting's key, and whether its text can be read.
type Reads = (&'static str, fn(&str) -> bool);

/// The settings that are one thing, not a list of them.
const WHOLE: [Reads; 3] = [
    ("screener", reads_as::<crate::screener::ScreenSetup>),
    ("lab", reads_as::<crate::lab::LabSetup>),
    ("shortcuts", reads_as::<std::collections::HashMap<String, String>>),
];

pub(crate) fn reads_as<T: serde::de::DeserializeOwned>(json: &str) -> bool {
    serde_json::from_str::<T>(json).is_ok()
}

pub(crate) fn entry_reads<T: serde::de::DeserializeOwned>(v: &Value) -> bool {
    T::deserialize(v).is_ok()
}

/// Puts back what reads again, then puts aside what doesn't.
pub(crate) fn at_launch(store: &mut Store) -> Aside {
    let mut out = Aside::default();
    let desks = crate::desk::kind();
    let desks_key = desks.key.clone();
    let mut kinds = vec![
        desks,
        crate::paper::kind(),
        crate::watchlists::flags_kind(),
        crate::indices::kind(),
    ];
    kinds.iter().for_each(|k| k.put_back(store));
    // (After the desks: one that came back has its own.)
    let rows = crate::desk::rows_kinds(store);
    rows.iter().for_each(|k| k.put_back(store));
    kinds.extend(rows);
    for k in &kinds {
        if k.put_aside(store) {
            match k.key == desks_key {
                true => out.desks = true,
                false => out.other = true,
            }
        }
    }
    for (key, opens) in WHOLE {
        let raw = store.value(key).filter(|j| !j.is_empty());
        if let Some(raw) = raw.filter(|j| !opens(j)) {
            store.keep_aside(key, &raw);
            out.other = true;
        }
    }
    lists_back(store);
    out.other |= lists_aside(store);
    if out.desks || out.other {
        crate::diag::crumb("some of what's saved can't be read; kept aside");
    }
    out
}

impl Kind {
    fn entries<'a>(&self, v: &'a mut Value) -> Option<&'a mut Vec<Value>> {
        match self.list {
            Some(f) => v.get_mut(f)?.as_array_mut(),
            None => v.as_array_mut(),
        }
    }

    /// True when something went aside.
    fn put_aside(&self, store: &mut Store) -> bool {
        let Some(raw) = store.value(&self.key).filter(|j| !j.is_empty()) else {
            return false;
        };
        let copy = if (self.opens)(&raw) {
            let mut v: Value = serde_json::from_str(&raw).unwrap_or_default();
            let Some(list) = self.entries(&mut v) else {
                return false;
            };
            list.retain(|e| !(self.reads)(e));
            if list.is_empty() {
                return false;
            }
            v.to_string()
        } else {
            raw
        };
        store.keep_aside(&self.key, &copy);
        true
    }

    fn free_name(&self, list: &[Value], e: &mut Value) {
        let Some(f) = self.named else { return };
        let Some(name) = e[f].as_str().map(str::to_string) else {
            return;
        };
        let taken = |n: &str| list.iter().any(|x| x[f] == n);
        if taken(&name) {
            let free = (2..).map(|k| format!("{name} {k}")).find(|n| !taken(n));
            e[f] = free.unwrap_or(name).into();
        }
    }

    fn put_back(&self, store: &mut Store) {
        for (slot, raw) in store.kept_aside(&self.key) {
            let Ok(mut kept) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            let all_read = |l: &mut Vec<Value>| l.iter().all(self.reads);
            if !(self.opens)(&raw) || !self.entries(&mut kept).is_some_and(all_read) {
                continue;
            }
            let now = store.value(&self.key).filter(|j| !j.is_empty());
            let merged = match now {
                None => Some(raw),
                Some(j) if (self.opens)(&j) => {
                    let mut v: Value = serde_json::from_str(&j).unwrap_or_default();
                    let new = self.entries(&mut kept).map(std::mem::take).unwrap_or_default();
                    if let Some(l) = self.entries(&mut v) {
                        for mut e in new {
                            if !l.iter().any(|x| (self.same)(x, &e)) {
                                self.free_name(l, &mut e);
                                l.push(e);
                            }
                        }
                    }
                    Some(v.to_string())
                }
                Some(_) => None,
            };
            // The copy goes only once what was in it is saved.
            if merged.is_some_and(|m| store.set_value(&self.key, &m).is_ok()) {
                let _ = store.set_value(&slot, "");
            }
        }
    }
}

// ---------------------------------------------------------------- watchlists
//
// They have a table of their own: a copy is a list of `[id, name, json]`.

type Row = (i64, String, String);

fn lists_aside(store: &mut Store) -> bool {
    let odd = |json: &str| {
        let Ok(Value::Array(mut items)) = serde_json::from_str(json) else {
            return Some(json.to_string());
        };
        items.retain(|i| !entry_reads::<Item>(i));
        (!items.is_empty()).then(|| Value::Array(items).to_string())
    };
    let rows = store.watchlists().iter();
    let rows: Vec<Row> = rows
        .filter_map(|w| Some((w.id, w.name.clone(), odd(&w.json)?)))
        .collect();
    if rows.is_empty() {
        return false;
    }
    store.keep_aside(Store::WATCHLISTS, &serde_json::json!(rows).to_string());
    true
}

fn lists_back(store: &mut Store) {
    for (slot, raw) in store.kept_aside(Store::WATCHLISTS) {
        let Ok(kept) = serde_json::from_str::<Vec<Row>>(&raw) else {
            continue;
        };
        let whole = |json: &str| {
            let n = serde_json::from_str::<Vec<Value>>(json).ok()?.len();
            read_each::<Item>(json).filter(|l| l.len() == n)
        };
        let Some(kept) = kept
            .into_iter()
            .map(|(id, name, json)| Some((id, name, whole(&json)?)))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let rows = store.watchlists().iter();
        let mut rows: Vec<Row> = rows.map(|w| (w.id, w.name.clone(), w.json.clone())).collect();
        for (id, name, items) in kept {
            let json = |items: &[Item]| serde_json::to_string(items).unwrap_or_default();
            // (What its list is like now, when that can be told.)
            let here = rows.iter_mut().find(|r| r.0 == id && r.1 == name);
            if let Some(r) = here {
                let Some(mut now) = whole(&r.2) else {
                    return;
                };
                now.extend(items.into_iter().filter(|i| !now.contains(i)).collect::<Vec<_>>());
                r.2 = json(&now);
                continue;
            }
            let taken = rows.iter().any(|r| r.0 == id);
            let id = if taken {
                rows.iter().map(|r| r.0).max().unwrap_or(0) + 1
            } else {
                id
            };
            rows.push((id, name, json(&items)));
        }
        if store.save_watchlists(&rows).is_ok() {
            let _ = store.set_value(&slot, "");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::Piece;
    use crate::drive::Driver;
    use crate::shell::Widget;
    use serde_json::json;

    const KEY: &str = "desks";

    fn saved(store: &Store, key: &str) -> Value {
        serde_json::from_str(&store.value(key).unwrap_or_default()).unwrap_or_default()
    }

    fn sql(d: &Driver, sql: &str) {
        rusqlite::Connection::open(d.dir.join("opentern.db"))
            .and_then(|c| c.execute_batch(sql))
            .unwrap();
    }

    /// A workspace with a desk of the user's on it, closed.
    fn with_desk(name: &str) -> Driver {
        let mut d = Driver::new(name);
        let tree = d
            .app
            .desks_for_tests(&[Piece::Charts, Piece::Widget(Widget::Watchlist)]);
        d.app.add_desk("Mine", tree);
        d.app.save_all_desks();
        d.app.save_desks();
        d
    }

    fn reopen(d: &Driver) -> Driver {
        Driver::open(d.dir.clone())
    }

    fn titles(d: &Driver) -> Vec<String> {
        let v = saved(&d.app.store, KEY);
        let list = v["list"].as_array().cloned().unwrap_or_default();
        list.iter()
            .map(|x| x["name"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    /// Desks from a newer Opentern: opening, working and saving here twice
    /// loses none of them, and they're back where they can be read.
    #[test]
    fn desks_that_dont_open_come_back() {
        let mut d = with_desk("kept-desks");
        let good = d.app.store.value(KEY).unwrap();
        let rows = d.app.store.value("workspaces:1").unwrap();
        let mut newer = saved(&d.app.store, KEY);
        newer["current"] = json!({"desk": 1});
        d.app.store.set_value(KEY, &newer.to_string()).unwrap();
        let mut d = reopen(&d);
        assert!(d.app.desks.unreadable);
        assert_eq!(d.app.desks.list.len(), 1);
        // A desk made here never takes the id, and the workspaces, of one
        // that's aside.
        let tree = d.app.desks_for_tests(&[Piece::Charts]);
        d.app.add_desk("Here", tree);
        d.app.save_all_desks();
        d.app.save_desks();
        assert_eq!(d.app.store.value("workspaces:1").unwrap(), rows);
        // A second odd save goes beside the first copy, not over it.
        let mut odd = saved(&d.app.store, KEY);
        odd["current"] = json!("?");
        d.app.store.set_value(KEY, &odd.to_string()).unwrap();
        let mut d = reopen(&d);
        d.app.save_all_desks();
        d.app.save_desks();
        let kept = d.app.store.kept_aside(KEY);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].1, newer.to_string());
        // The version that reads the first one: its desk is back, once.
        d.app.store.set_value(&kept[0].0, &good).unwrap();
        // (Each run stays: a driver takes its folder with it.)
        let mut runs = vec![d];
        for _ in 0..2 {
            let mut d = reopen(&runs[runs.len() - 1]);
            d.app.save_all_desks();
            d.app.save_desks();
            assert_eq!(titles(&d), ["", "Mine"]);
            assert_eq!(d.app.store.kept_aside(KEY).len(), 1);
            assert_eq!(d.app.panics, 0);
            runs.push(d);
        }
    }

    /// One desk with a panel this version doesn't know: the rest open, it's
    /// kept and it's said.
    #[test]
    fn one_odd_desk_is_kept_aside() {
        let mut d = with_desk("kept-one-desk");
        let mut v = saved(&d.app.store, KEY);
        let mut odd = v["list"][1].clone();
        odd["id"] = json!(5);
        odd["name"] = json!("Newer");
        odd["tree"] = json!({"Hologram": 3});
        v["list"].as_array_mut().unwrap().push(odd.clone());
        d.app.store.set_value(KEY, &v.to_string()).unwrap();
        let mut d = reopen(&d);
        assert!(d.app.desks.unreadable);
        d.app.save_all_desks();
        d.app.save_desks();
        assert_eq!(titles(&d), ["", "Mine"]);
        let kept = d.app.store.kept_aside(KEY);
        assert_eq!(kept.len(), 1);
        let kept: Value = serde_json::from_str(&kept[0].1).unwrap();
        assert_eq!(kept["list"], json!([odd]));
    }

    /// While the copy can't be written, the desks aren't saved over.
    #[test]
    fn desks_wait_for_their_copy() {
        let mut d = with_desk("kept-waits");
        d.app.store.set_value(KEY, "{\"newer\":1}").unwrap();
        sql(
            &d,
            "CREATE TRIGGER broken BEFORE INSERT ON settings BEGIN SELECT RAISE(ABORT, 'write failed'); END;",
        );
        let mut d = reopen(&d);
        d.app.save_desks();
        assert_eq!(d.app.store.value(KEY).as_deref(), Some("{\"newer\":1}"));
        // Only the copy fails: the desks still wait.
        sql(
            &d,
            "DROP TRIGGER broken; CREATE TRIGGER broken BEFORE INSERT ON settings
             WHEN NEW.key LIKE '%unreadable%' BEGIN SELECT RAISE(ABORT, 'write failed'); END;",
        );
        d.app.save_desks();
        assert_eq!(d.app.store.value(KEY).as_deref(), Some("{\"newer\":1}"));
        sql(&d, "DROP TRIGGER broken;");
        d.app.retry_saves(true);
        assert_eq!(d.app.store.kept_aside(KEY)[0].1, "{\"newer\":1}");
        assert_eq!(titles(&d).len(), 1);
    }

    /// The only paper account doesn't read, so a new one of the same name is
    /// made and saved. The first comes back beside it, not dropped for it.
    #[test]
    fn a_paper_account_comes_back_beside_its_namesake() {
        let mut d = Driver::new("kept-namesake");
        d.app.save_paper();
        let mut v = saved(&d.app.store, "paper_accounts");
        let name = v["accounts"][0]["name"].as_str().unwrap().to_string();
        v["accounts"][0]["balance"] = json!(4321.0);
        let good = v.to_string();
        v["accounts"][0]["balance"] = json!("?");
        d.app.store.set_value("paper_accounts", &v.to_string()).unwrap();
        let mut d = reopen(&d);
        d.app.save_paper();
        assert_ne!(d.app.paper.account.balance, 4321.0);
        let slot = d.app.store.kept_aside("paper_accounts")[0].0.clone();
        d.app.store.set_value(&slot, &good).unwrap();
        let d = reopen(&d);
        assert_eq!(d.app.paper.account.name, name);
        let others: Vec<_> = d.app.paper.others.iter().map(|a| (a.name.clone(), a.balance)).collect();
        assert_eq!(others, [(format!("{name} 2"), 4321.0)]);
        assert!(d.app.store.kept_aside("paper_accounts").is_empty());
    }

    /// The same for paper accounts, flags, indices, workspaces and
    /// watchlists: what doesn't read is kept, and put back when it does.
    #[test]
    fn everything_saved_as_a_list_is_kept() {
        let mut d = Driver::new("kept-lists");
        d.app.save_paper();
        d.app.save_watchlists();
        let mut accounts = saved(&d.app.store, "paper_accounts");
        let mut second = accounts["accounts"][0].clone();
        second["name"] = json!("Second");
        let good = second.clone();
        second["balance"] = json!("?");
        accounts["accounts"].as_array_mut().unwrap().push(second);
        let s = &mut d.app.store;
        s.set_value("paper_accounts", &accounts.to_string()).unwrap();
        s.set_value("flags", "[{\"flag\":\"Plaid\"}]").unwrap();
        s.set_value("custom_indices", "{}").unwrap();
        s.set_value("workspaces", "{\"newer\":true}").unwrap();
        s.set_value("lab", "3").unwrap();
        let name = s.watchlists()[0].name.clone();
        let first = s.watchlists()[0].json.clone();
        let odd = json!([{"section": "Mine", "collapsed": false}, {"hologram": 1}]).to_string();
        s.save_watchlists(&[
            (1, name.clone(), first.clone()),
            (2, "Two".into(), odd),
            (3, "Three".into(), "{}".into()),
        ])
        .unwrap();

        let mut d = reopen(&d);
        assert!(
            d.app
                .notes
                .list
                .iter()
                .any(|n| n.title == "Some of your saved data couldn't be read")
        );
        d.app.save_paper();
        d.app.save_flags();
        d.app.save_indices();
        d.app.save_watchlists();
        let s = &mut d.app.store;
        let one = |s: &Store, k: &str| {
            let k = s.kept_aside(k);
            assert_eq!(k.len(), 1);
            k[0].clone()
        };
        assert_eq!(one(s, "flags").1, "[{\"flag\":\"Plaid\"}]");
        assert_eq!(one(s, "custom_indices").1, "{}");
        assert_eq!(one(s, "workspaces").1, "{\"newer\":true}");
        assert_eq!(one(s, "lab").1, "3");
        assert_eq!(s.watchlists().len(), 2);

        // Now they read.
        let (slot, raw) = one(s, "paper_accounts");
        let mut v: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["accounts"].as_array().unwrap().len(), 1);
        v["accounts"][0] = good;
        s.set_value(&slot, &v.to_string()).unwrap();
        let (slot, raw) = one(s, Store::WATCHLISTS);
        let btc = serde_json::to_string(&opentern_core::Symbol::bare("BINANCE:BTCUSDT")).unwrap();
        let raw = raw
            .replace("{\\\"hologram\\\":1}", &btc.replace('"', "\\\""))
            .replace("\"{}\"", "\"[]\"");
        s.set_value(&slot, &raw).unwrap();
        let mut d = reopen(&d);
        let names: Vec<_> = d.app.paper.others.iter().map(|a| a.name.clone()).collect();
        assert_eq!(names, ["Second"]);
        let lists: Vec<_> = d
            .app
            .watchlists
            .iter()
            .map(|l| (l.name.clone(), l.items.len()))
            .collect();
        assert_eq!(lists[1..], [("Two".to_string(), 2), ("Three".to_string(), 0)]);
        assert_eq!(serde_json::to_string(&d.app.watchlists[0].items).unwrap(), first);
        d.app.save_watchlists();
        assert!(d.app.store.kept_aside("paper_accounts").is_empty());
        assert!(d.app.store.kept_aside(Store::WATCHLISTS).is_empty());
        assert_eq!(d.app.panics, 0);
    }
}
