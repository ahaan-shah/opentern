//! Desks and their workspaces this version can't read (`crate::kept`).

use super::{Desk, Desks, KEY, MAIN, Node, Saved, tree::Piece};
use crate::app::App;
use crate::kept::{Kind, entry_reads, reads_as};
use crate::workspaces::{Row, Rows, UNTITLED};
use opentern_core::Store;
use serde::Deserialize;
use serde_json::Value;

pub(crate) fn kind() -> Kind {
    Kind {
        key: KEY.into(),
        list: Some("list"),
        opens: reads_as::<Saved>,
        // (Nothing left of its tree: `Desks::load` drops it.)
        reads: |v| Desk::deserialize(v).is_ok_and(|d| d.id == MAIN || d.tree.and_then(Node::sound).is_some()),
        same: |a, b| a["id"] == b["id"],
        named: None,
    }
}

/// Every desk's row of workspaces.
pub(crate) fn rows_kinds(store: &Store) -> Vec<Kind> {
    let saved = store.value(KEY).and_then(|j| serde_json::from_str::<Saved>(&j).ok());
    let mut ids: Vec<u64> = saved.unwrap_or_default().list.iter().map(|d| d.id).collect();
    if !ids.contains(&MAIN) {
        ids.push(MAIN);
    }
    ids.into_iter()
        .map(|id| Kind {
            key: Desks::key_of(id),
            list: Some("list"),
            opens: reads_as::<Rows>,
            reads: entry_reads::<Row>,
            same: |a, b| a["layout"] == b["layout"] && (a["layout"] != UNTITLED || a == b),
            named: None,
        })
        .collect()
}

impl App {
    /// An id for a new desk: not one's that is kept aside, nor one whose
    /// workspaces are still saved.
    pub(super) fn free_desk_id(&self) -> u64 {
        let kept = self.store.kept_aside(KEY);
        let kept = kept.iter().filter_map(|(_, raw)| {
            let v: Value = serde_json::from_str(raw).ok()?;
            v["list"].as_array()?.iter().filter_map(|d| d["id"].as_u64()).max()
        });
        let here = self.desks.list.iter().map(|d| d.id);
        let mut id = here.chain(kept).max().unwrap_or(MAIN) + 1;
        while self.store.value(&Desks::key_of(id)).is_some_and(|v| !v.is_empty()) {
            id += 1;
        }
        id
    }

    #[cfg(test)]
    pub(crate) fn desks_for_tests(&self, all: &[Piece]) -> Node {
        let tree = all.iter().fold(None, |n, p| Node::with_usual(n, *p));
        tree.expect("a piece")
    }
}
