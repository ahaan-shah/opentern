//! The explorer's own order and its moves: rows dragged before, after or
//! into others (one, or the rows picked with Ctrl and Shift), each
//! folder's order kept in the workspace, and several rows deleted at once.

use std::collections::HashMap;

use super::{Place, base_name, join_path, parent_dir};
use crate::app::App;
use crate::i18n::msg;

/// The workspace key the explorer's order is kept under (JSON: folder →
/// names in order; "" is the scripts folder itself).
const ORDER_KEY: &str = "editor_order";
/// And its pinned files (JSON: paths in order).
const PINS_KEY: &str = "editor_pins";

/// A row's name in its folder's order. The attachments folder (`last`) is
/// kept as "name/", and only once it was moved itself: until then it stays
/// at the bottom, whatever else is arranged.
fn order_name(p: &str, last: &str) -> String {
    let slash = if p == last { "/" } else { "" };
    format!("{}{slash}", base_name(p))
}

/// What's in folder `at`, in the order the explorer shows it: `(is a
/// folder, path)`. The folder `last` (the attachments) is at the bottom
/// until it's moved.
pub(super) fn children<'a>(
    at: &str,
    files: &'a [String],
    dirs: &'a [String],
    order: &HashMap<String, Vec<String>>,
    last: &str,
) -> Vec<(bool, &'a String)> {
    let mut kids: Vec<(bool, &String)> = dirs
        .iter()
        .filter(|d| parent_dir(d) == at)
        .map(|d| (true, d))
        .chain(files.iter().filter(|f| parent_dir(f) == at).map(|f| (false, f)))
        .collect();
    let o = order.get(at).map(Vec::as_slice).unwrap_or_default();
    let pos = |p: &str| o.iter().position(|n| *n == order_name(p, last)).unwrap_or(usize::MAX);
    // Stable: the rest keep folders first, alphabetical.
    kids.sort_by_key(|(dir, p)| (pos(p), *dir && p.as_str() == last, !*dir));
    kids
}

/// Where a pointer at height `y` over a row lands: the top or bottom
/// quarter of a folder's row (half of a file's) is before or after it,
/// the middle of a folder is into it. An open folder's lower part is into
/// it too (its rows show under it).
pub(super) fn place_at(path: &str, is_dir: bool, open: bool, row: egui::Rect, y: f32) -> Place {
    let k = ((y - row.top()) / row.height()).clamp(0.0, 1.0);
    match is_dir {
        true if k < 0.25 => Place::Before(path.to_string()),
        true if k > 0.75 && !open => Place::After(path.to_string()),
        true => Place::Into(path.to_string()),
        false if k < 0.5 => Place::Before(path.to_string()),
        false => Place::After(path.to_string()),
    }
}

/// Whether `paths` can go to `place`: never a folder into itself or one of
/// its own folders, and not a single row onto its own place.
pub(super) fn fits(paths: &[String], place: &Place) -> bool {
    let dir = match place {
        Place::Into(d) => d.as_str(),
        Place::Before(p) | Place::After(p) => parent_dir(p),
    };
    let anchor = match place {
        Place::Into(_) => None,
        Place::Before(p) | Place::After(p) => Some(p.as_str()),
    };
    !paths.is_empty()
        && paths.iter().all(|p| p != dir && !dir.starts_with(&format!("{p}/")))
        && !(paths.len() == 1 && anchor == Some(paths[0].as_str()))
        && !(paths.len() == 1 && matches!(place, Place::Into(_)) && parent_dir(&paths[0]) == dir)
}

impl App {
    /// Each folder's order, read from the workspace the first time.
    pub(super) fn explorer_order(&mut self) -> &HashMap<String, Vec<String>> {
        if self.editor.order.is_none() {
            let saved = self
                .store
                .value(ORDER_KEY)
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            self.editor.order = Some(saved);
        }
        self.editor.order.as_ref().expect("loaded")
    }

    /// The attachments folder's path in the files folder ("" when it's
    /// somewhere else).
    pub(super) fn attachments_row(&self) -> String {
        let dir = self.attachments_dir();
        let rel = dir.strip_prefix(self.scripts_dir()).unwrap_or(std::path::Path::new(""));
        rel.to_string_lossy().replace('\\', "/")
    }

    /// The files pinned to the top, read from the workspace the first time.
    pub(super) fn pins(&mut self) -> &mut Vec<String> {
        if self.editor.pins.is_none() {
            let saved = self.store.value(PINS_KEY);
            self.editor.pins = Some(saved.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default());
        }
        self.editor.pins.as_mut().expect("loaded")
    }

    fn save_pins(&mut self) {
        let json = serde_json::to_string(self.pins()).unwrap_or_default();
        if let Err(e) = self.store.set_value(PINS_KEY, &json) {
            self.editor.status = msg!("Couldn't save: {e}");
        }
    }

    /// Pins files, or unpins them when they all are.
    pub(super) fn toggle_pins(&mut self, files: Vec<String>) {
        let pins = self.pins();
        if files.iter().all(|f| pins.contains(f)) {
            pins.retain(|p| !files.contains(p));
        } else {
            for f in files {
                if !pins.contains(&f) {
                    pins.push(f);
                }
            }
        }
        self.save_pins();
    }

    pub(super) fn unpin(&mut self, file: &str) {
        if self.pins().iter().any(|p| p == file) {
            self.toggle_pins(vec![file.to_string()]);
        }
    }

    /// Pins follow a file or folder that moved.
    pub(super) fn pins_follow(&mut self, from: &str, to: &str) {
        let mut changed = false;
        for p in self.pins() {
            if let Some(rest) = p.strip_prefix(from).filter(|r| r.is_empty() || r.starts_with('/')) {
                *p = format!("{to}{rest}");
                changed = true;
            }
        }
        if changed {
            self.save_pins();
        }
    }

    fn save_order(&mut self) {
        let Some(o) = &self.editor.order else { return };
        // Folders with nothing rearranged in them drop out.
        let o: HashMap<&String, &Vec<String>> = o.iter().filter(|(_, v)| !v.is_empty()).collect();
        let json = serde_json::to_string(&o).unwrap_or_default();
        if let Err(e) = self.store.set_value(ORDER_KEY, &json) {
            self.editor.status = msg!("Couldn't save: {e}");
        }
    }

    /// The order follows a file or folder that moved from `from` to `to`
    /// (renamed, or into another folder).
    pub(super) fn order_follow(&mut self, from: &str, to: &str) {
        self.explorer_order();
        let Some(o) = self.editor.order.as_mut() else { return };
        let (a, b) = (parent_dir(from).to_string(), parent_dir(to).to_string());
        let (old, new) = (base_name(from).to_string(), base_name(to).to_string());
        let mut changed = false;
        if let Some(list) = o.get_mut(&a)
            && let Some(i) = list.iter().position(|n| *n == old)
        {
            if a == b {
                list[i] = new;
            } else {
                list.remove(i);
            }
            changed = true;
        }
        // A folder's own order, and its folders', go with it.
        let keys: Vec<String> = o
            .keys()
            .filter(|k| *k == from || k.starts_with(&format!("{from}/")))
            .cloned()
            .collect();
        for k in keys {
            if let Some(v) = o.remove(&k) {
                o.insert(format!("{to}{}", &k[from.len()..]), v);
                changed = true;
            }
        }
        if changed {
            self.save_order();
        }
    }

    /// Moves `paths` (files and folders) to `place`: into a folder, or
    /// before or after a row, which rearranges that row's folder. Rows in
    /// a folder that's moving too go with it.
    pub(super) fn place_rows(&mut self, paths: Vec<String>, place: Place) {
        if !fits(&paths, &place) {
            return;
        }
        let dir = match &place {
            Place::Into(d) => d.clone(),
            Place::Before(p) | Place::After(p) => parent_dir(p).to_string(),
        };
        let all = paths.clone();
        let paths: Vec<String> = paths
            .into_iter()
            .filter(|p| !all.iter().any(|q| q != p && p.starts_with(&format!("{q}/"))))
            .collect();
        let root = self.scripts_dir();
        let last = self.attachments_row();
        let mut names = Vec::new();
        for p in &paths {
            if parent_dir(p) != dir {
                let dest = join_path(&dir, base_name(p));
                self.move_script(p, &dir);
                // It stayed (a name taken there, say): the status says why.
                if root.join(p).exists() || !root.join(&dest).exists() {
                    continue;
                }
            }
            names.push(order_name(&join_path(&dir, base_name(p)), &last));
        }
        if names.is_empty() {
            return;
        }
        let shown: Vec<String> = {
            let files = self.explorer_files();
            let dirs = self.script_dirs();
            let order = self.explorer_order().clone();
            let own = order_name(&last, &last);
            let own = names.contains(&own) || order.get(&dir).is_some_and(|o| o.contains(&own));
            children(&dir, &files, &dirs, &order, &last)
                .into_iter()
                .filter(|(_, p)| own || **p != last)
                .map(|(_, p)| order_name(p, &last))
                .collect()
        };
        let (anchor, after) = match &place {
            Place::Into(_) => (None, false),
            Place::Before(a) => (Some(order_name(a, &last)), false),
            Place::After(a) => (Some(order_name(a, &last)), true),
        };
        let order = self.editor.order.get_or_insert_with(Default::default);
        match anchor {
            // Into a folder: at its end when it has an order of its own.
            None => {
                if let Some(list) = order.get_mut(&dir) {
                    list.retain(|n| !names.contains(n));
                    list.extend(names);
                }
            }
            Some(anchor) => {
                let mut list = shown;
                let at = list
                    .iter()
                    .position(|n| *n == anchor)
                    .map_or(list.len(), |i| i + after as usize);
                // The moved rows above the place no longer count.
                let above = list[..at].iter().filter(|n| names.contains(n)).count();
                list.retain(|n| !names.contains(n));
                let at = (at - above).min(list.len());
                for (k, n) in names.into_iter().enumerate() {
                    list.insert(at + k, n);
                }
                order.insert(dir.clone(), list);
            }
        }
        self.save_order();
    }

    /// Deletes several picked rows at once (the dialog has asked): files
    /// first (off every chart), then folders that are empty by then,
    /// deepest first.
    pub(super) fn delete_rows(&mut self, paths: &[String]) {
        let root = self.scripts_dir();
        let (mut dirs, files): (Vec<&String>, Vec<&String>) = paths.iter().partition(|p| root.join(p).is_dir());
        for f in files {
            if self.script_on_a_chart(f) {
                self.delete_script_everywhere(f);
            } else {
                self.delete_script(f);
            }
        }
        dirs.sort_by_key(|d| std::cmp::Reverse(d.matches('/').count()));
        for d in dirs {
            self.delete_folder(d);
        }
        self.editor.picked.clear();
        if paths.iter().all(|p| !root.join(p).exists()) {
            self.editor.status = msg!("Deleted {} items.", paths.len());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn places_and_what_fits() {
        let row = egui::Rect::from_min_size(egui::pos2(0.0, 100.0), egui::vec2(200.0, 28.0));
        assert_eq!(
            place_at("a.pine", false, false, row, 101.0),
            Place::Before("a.pine".into())
        );
        assert_eq!(
            place_at("a.pine", false, false, row, 126.0),
            Place::After("a.pine".into())
        );
        assert_eq!(place_at("d", true, false, row, 114.0), Place::Into("d".into()));
        assert_eq!(place_at("d", true, false, row, 127.0), Place::After("d".into()));
        // An open folder's rows are under it: its lower part is into it.
        assert_eq!(place_at("d", true, true, row, 127.0), Place::Into("d".into()));
        // Not into itself or its own folder, not onto its own place.
        assert!(!fits(&s(&["d"]), &Place::Into("d/e".into())));
        assert!(!fits(&s(&["d"]), &Place::Into("d".into())));
        assert!(!fits(&s(&["a.pine"]), &Place::Before("a.pine".into())));
        assert!(!fits(&s(&["d/a.pine"]), &Place::Into("d".into())));
        assert!(fits(&s(&["a.pine"]), &Place::After("b.pine".into())));
        assert!(fits(&s(&["a.pine", "b.pine"]), &Place::Before("a.pine".into())));
    }

    #[test]
    fn a_folders_order_puts_its_names_first() {
        let files = s(&["a.pine", "b.pine", "c.md", "d/x.pine"]);
        let dirs = s(&["d", "pics"]);
        let names = |o: &HashMap<String, Vec<String>>| -> Vec<String> {
            children("", &files, &dirs, o, "pics")
                .into_iter()
                .map(|(_, p)| p.clone())
                .collect()
        };
        assert_eq!(names(&HashMap::new()), s(&["d", "a.pine", "b.pine", "c.md", "pics"]));
        let o = HashMap::from([("".to_string(), s(&["c.md", "a.pine", "d"]))]);
        // Names not in the order come after, as before.
        assert_eq!(names(&o), s(&["c.md", "a.pine", "d", "b.pine", "pics"]));
        // The attachments are last until they're moved.
        let o = HashMap::from([("".to_string(), s(&["pics/", "a.pine"]))]);
        assert_eq!(names(&o), s(&["pics", "a.pine", "d", "b.pine", "c.md"]));
    }
}
