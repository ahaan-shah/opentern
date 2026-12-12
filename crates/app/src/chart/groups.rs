//! Groups of drawings and their stacking order.
//!
//! The list of drawings is their stacking order: the first is at the back,
//! the last in front (it's painted last and hit first). A group is a tag on
//! each of its drawings; its members always sit next to each other in the
//! list (`tidy`), so the Object tree shows a group as one block and moving
//! it in the order moves it whole. A group with no drawings left is gone.

use super::draw::Drawing;
use crate::i18n::nt;
use serde::{Deserialize, Serialize};

/// The group a drawing is in: an id, and its name as the user sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub id: u64,
    pub name: String,
}

/// A change in the stacking order (the eye panel's Visual order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Front,
    Back,
    Forward,
    Backward,
}

impl Order {
    pub fn name(self) -> &'static str {
        match self {
            Order::Front => nt!("Bring to front"),
            Order::Back => nt!("Send to back"),
            Order::Forward => nt!("Bring forward"),
            Order::Backward => nt!("Send backward"),
        }
    }
}

fn group_of(list: &[Drawing], id: u64) -> Option<u64> {
    list.iter().find(|d| d.id == id)?.group.as_ref().map(|g| g.id)
}

/// A group's drawings, back to front.
pub fn members(list: &[Drawing], group: u64) -> Vec<u64> {
    list.iter()
        .filter(|d| d.group.as_ref().is_some_and(|g| g.id == group))
        .map(|d| d.id)
        .collect()
}

/// The drawings `ids` stand for once groups are taken whole: a grouped
/// drawing brings the rest of its group along.
pub fn with_groups(list: &[Drawing], ids: &[u64]) -> Vec<u64> {
    let groups: Vec<u64> = ids.iter().filter_map(|&id| group_of(list, id)).collect();
    list.iter()
        .filter(|d| ids.contains(&d.id) || d.group.as_ref().is_some_and(|g| groups.contains(&g.id)))
        .map(|d| d.id)
        .collect()
}

/// The group exactly these drawings make up, if they do.
pub fn whole_group(list: &[Drawing], ids: &[u64]) -> Option<Tag> {
    let first = list.iter().find(|d| ids.contains(&d.id))?.group.clone()?;
    let mut m = members(list, first.id);
    let mut i = ids.to_vec();
    m.sort_unstable();
    i.sort_unstable();
    (m == i).then_some(first)
}

/// Puts each group's drawings next to each other, where its frontmost one
/// is, keeping their order among themselves.
pub fn tidy(list: &mut Vec<Drawing>) {
    let mut front_first: Vec<Drawing> = Vec::with_capacity(list.len());
    let mut rest: Vec<Option<Drawing>> = std::mem::take(list).into_iter().rev().map(Some).collect();
    for k in 0..rest.len() {
        let Some(d) = rest[k].take() else { continue };
        let group = d.group.as_ref().map(|g| g.id);
        front_first.push(d);
        if let Some(g) = group {
            for slot in rest[k + 1..].iter_mut() {
                if slot
                    .as_ref()
                    .is_some_and(|x| x.group.as_ref().is_some_and(|t| t.id == g))
                {
                    front_first.extend(slot.take());
                }
            }
        }
    }
    front_first.reverse();
    *list = front_first;
}

/// A new group's id (none of the drawings' groups has it).
pub fn next_id(list: &[Drawing]) -> u64 {
    list.iter()
        .filter_map(|d| d.group.as_ref().map(|g| g.id))
        .max()
        .unwrap_or(0)
        + 1
}

/// Makes these drawings one group named `name` (taking them out of any
/// group they were in) and returns it.
pub fn group(list: &mut Vec<Drawing>, ids: &[u64], name: String) -> Tag {
    let tag = Tag {
        id: next_id(list),
        name,
    };
    for d in list.iter_mut().filter(|d| ids.contains(&d.id)) {
        d.group = Some(tag.clone());
    }
    tidy(list);
    tag
}

/// The drawings of this group stay where they are, in no group.
pub fn ungroup(list: &mut [Drawing], group: u64) {
    for d in list.iter_mut() {
        if d.group.as_ref().is_some_and(|g| g.id == group) {
            d.group = None;
        }
    }
}

pub fn rename(list: &mut [Drawing], group: u64, name: &str) {
    for d in list.iter_mut() {
        if let Some(g) = d.group.as_mut().filter(|g| g.id == group) {
            g.name = name.to_string();
        }
    }
}

/// Moves the selected drawings in the stacking order. Picked within one
/// group (not all of it), they move among that group's drawings; otherwise
/// whole groups move with them, among everything else.
pub fn reorder(list: &mut Vec<Drawing>, ids: &[u64], order: Order) {
    tidy(list);
    let groups: Vec<Option<u64>> = ids.iter().map(|&id| group_of(list, id)).collect();
    let inside = match groups.first() {
        Some(&Some(g)) if groups.iter().all(|x| *x == Some(g)) && members(list, g).len() > ids.len() => Some(g),
        _ => None,
    };
    // The pieces that move: each drawing of the group, or each group and
    // ungrouped drawing.
    let (lo, hi) = match inside {
        Some(g) => {
            let at: Vec<usize> = (0..list.len())
                .filter(|&i| list[i].group.as_ref().is_some_and(|t| t.id == g))
                .collect();
            (at[0], at[at.len() - 1] + 1)
        }
        None => (0, list.len()),
    };
    let mut units: Vec<(Vec<Drawing>, bool)> = Vec::new();
    let tail = list.split_off(hi);
    let span = list.split_off(lo);
    for d in span {
        let picked = ids.contains(&d.id);
        let g = d.group.as_ref().map(|t| t.id);
        match units.last_mut() {
            Some((u, p)) if inside.is_none() && g.is_some() && u[0].group.as_ref().map(|t| t.id) == g => {
                *p |= picked;
                u.push(d);
            }
            _ => units.push((vec![d], picked)),
        }
    }
    match order {
        Order::Front => units.sort_by_key(|u| u.1),
        Order::Back => units.sort_by_key(|u| !u.1),
        Order::Forward => {
            for k in (0..units.len().saturating_sub(1)).rev() {
                if units[k].1 && !units[k + 1].1 {
                    units.swap(k, k + 1);
                }
            }
        }
        Order::Backward => {
            for k in 1..units.len() {
                if units[k].1 && !units[k - 1].1 {
                    units.swap(k, k - 1);
                }
            }
        }
    }
    list.extend(units.into_iter().flat_map(|u| u.0));
    list.extend(tail);
}

/// Moves drawings (`ids`, back to front as they are) to just in front of
/// `above`, or to the very back when it's `None`; the Object tree's drag
/// and drop. Their group tags are the caller's to set first.
pub fn place(list: &mut Vec<Drawing>, ids: &[u64], above: Option<u64>) {
    if above.is_some_and(|a| ids.contains(&a)) {
        return;
    }
    let moved: Vec<Drawing> = list.iter().filter(|d| ids.contains(&d.id)).cloned().collect();
    list.retain(|d| !ids.contains(&d.id));
    let at = above
        .and_then(|a| list.iter().position(|d| d.id == a))
        .map_or(0, |i| i + 1);
    list.splice(at..at, moved);
    tidy(list);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::draw::{DrawStyle, Tool};

    fn list(spec: &[(u64, Option<u64>)]) -> Vec<Drawing> {
        spec.iter()
            .map(|&(id, g)| Drawing {
                id,
                tool: Tool::VerticalLine,
                pts: vec![],
                style: DrawStyle::default(),
                text: String::new(),
                locked: false,
                hidden: false,
                visible_on: None,
                group: g.map(|id| Tag {
                    id,
                    name: format!("Group {id}"),
                }),
            })
            .collect()
    }

    fn ids(l: &[Drawing]) -> Vec<u64> {
        l.iter().map(|d| d.id).collect()
    }

    #[test]
    fn a_group_sits_together_where_its_front_drawing_is() {
        let mut l = list(&[(1, Some(9)), (2, None), (3, Some(9)), (4, None)]);
        tidy(&mut l);
        assert_eq!(ids(&l), [2, 1, 3, 4]);
        let mut l = list(&[(1, None), (2, None), (3, None), (4, None)]);
        let tag = group(&mut l, &[1, 3], "Group 1".into());
        assert_eq!(ids(&l), [2, 1, 3, 4]);
        assert_eq!(members(&l, tag.id), [1, 3]);
        assert_eq!(whole_group(&l, &[3, 1]), Some(tag.clone()));
        assert_eq!(whole_group(&l, &[1]), None);
        assert_eq!(with_groups(&l, &[1, 4]), [1, 3, 4]);
        ungroup(&mut l, tag.id);
        assert!(l.iter().all(|d| d.group.is_none()));
    }

    #[test]
    fn the_order_moves_groups_whole_and_drawings_within_their_group() {
        let base = || list(&[(1, None), (2, Some(9)), (3, Some(9)), (4, None), (5, None)]);
        let after = |pick: &[u64], o| {
            let mut l = base();
            reorder(&mut l, pick, o);
            ids(&l)
        };
        assert_eq!(after(&[1], Order::Front), [2, 3, 4, 5, 1]);
        assert_eq!(after(&[5], Order::Back), [5, 1, 2, 3, 4]);
        assert_eq!(after(&[1], Order::Forward), [2, 3, 1, 4, 5], "past the whole group");
        assert_eq!(after(&[4], Order::Backward), [1, 4, 2, 3, 5]);
        // A group's drawing takes its group along...
        assert_eq!(after(&[2, 3], Order::Front), [1, 4, 5, 2, 3]);
        assert_eq!(after(&[2, 4], Order::Back), [2, 3, 4, 1, 5]);
        // ...unless only some of it is picked: then it moves inside it.
        assert_eq!(after(&[2], Order::Front), [1, 3, 2, 4, 5]);
        assert_eq!(after(&[3], Order::Back), [1, 3, 2, 4, 5]);
        assert_eq!(
            after(&[3], Order::Forward),
            base().iter().map(|d| d.id).collect::<Vec<_>>()
        );
        // At the front already: nothing changes.
        assert_eq!(after(&[5], Order::Forward), [1, 2, 3, 4, 5]);
    }

    #[test]
    fn drag_and_drop_places_drawings_in_front_of_one() {
        let mut l = list(&[(1, None), (2, Some(9)), (3, Some(9)), (4, None)]);
        // Into the group, between its two drawings.
        l[3].group = l[1].group.clone();
        place(&mut l, &[4], Some(2));
        assert_eq!(ids(&l), [1, 2, 4, 3]);
        assert_eq!(members(&l, 9), [2, 4, 3]);
        // The whole group to the back.
        place(&mut l, &[2, 4, 3], None);
        assert_eq!(ids(&l), [2, 4, 3, 1]);
        // Out of the group, in front of everything.
        l[0].group = None;
        place(&mut l, &[2], Some(1));
        assert_eq!(ids(&l), [4, 3, 1, 2]);
        // Onto itself: nothing.
        place(&mut l, &[1], Some(1));
        assert_eq!(ids(&l), [4, 3, 1, 2]);
    }
}
