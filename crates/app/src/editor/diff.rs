//! Which lines two texts don't share (Myers' shortest edit), for a past
//! version beside the file as it is now.

use std::collections::{HashMap, HashSet};

/// Past this many lines in and out, the texts have little in common: a line
/// is then only looked for anywhere in the other.
const MOST: usize = 2_000;

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Marks {
    /// A line of the version that isn't in the text now.
    pub lit: Vec<bool>,
    /// Before this line (or at the end) the text now has lines the version
    /// doesn't, with none of its own in their place.
    pub gap: Vec<bool>,
}

/// `version` against `now`, by their lines.
pub(crate) fn marks<'a>(version: &[&'a str], now: &[&'a str]) -> Marks {
    let pre = version.iter().zip(now).take_while(|(a, b)| a == b).count();
    let (a, b) = (&version[pre..], &now[pre..]);
    let suf = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[..a.len() - suf], &b[..b.len() - suf]);
    // Each line a number: they're compared often.
    let mut ids: HashMap<&'a str, u32> = HashMap::new();
    let mut number = |ls: &[&'a str]| -> Vec<u32> {
        ls.iter()
            .map(|l| {
                let next = ids.len() as u32;
                *ids.entry(l).or_insert(next)
            })
            .collect()
    };
    let (a, b) = (number(a), number(b));
    let (kept_a, kept_b) = common(&a, &b).unwrap_or_else(|| {
        let has = |x: &[u32]| x.iter().copied().collect::<HashSet<u32>>();
        let (in_a, in_b) = (has(&a), has(&b));
        (
            a.iter().map(|x| in_b.contains(x)).collect(),
            b.iter().map(|x| in_a.contains(x)).collect(),
        )
    });
    let mut out = Marks {
        lit: vec![false; version.len()],
        gap: vec![false; version.len() + 1],
    };
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        let (from_a, from_b) = (i, j);
        while i < a.len() && !kept_a[i] {
            out.lit[pre + i] = true;
            i += 1;
        }
        while j < b.len() && !kept_b[j] {
            j += 1;
        }
        if j > from_b && i == from_a {
            out.gap[pre + i] = true;
        }
        i += 1;
        j += 1;
    }
    out
}

/// Which lines of each are in the longest run of lines they share, in order.
/// `None` when that takes too long to find.
fn common(a: &[u32], b: &[u32]) -> Option<(Vec<bool>, Vec<bool>)> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let most = (n + m).min(MOST as isize);
    let off = most + 1;
    let at = |k: isize| (off + k) as usize;
    // How far along `a` the best path on each diagonal is, step by step.
    let mut v = vec![0isize; (2 * most + 3) as usize];
    let mut steps: Vec<Vec<isize>> = Vec::new();
    for d in 0..=most {
        for k in (-d..=d).step_by(2) {
            let down = k == -d || (k != d && v[at(k - 1)] < v[at(k + 1)]);
            let mut x = if down { v[at(k + 1)] } else { v[at(k - 1)] + 1 };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[at(k)] = x;
            if x >= n && y >= m {
                return Some(back(a.len(), b.len(), d, &steps));
            }
        }
        steps.push(v[at(-d)..=at(d)].to_vec());
    }
    None
}

/// The way back through [`common`]'s steps: the lines gone past together.
fn back(n: usize, m: usize, d: isize, steps: &[Vec<isize>]) -> (Vec<bool>, Vec<bool>) {
    let (mut in_a, mut in_b) = (vec![false; n], vec![false; m]);
    let (mut x, mut y) = (n as isize, m as isize);
    for d in (0..=d).rev() {
        let (px, py) = if d == 0 {
            (0, 0)
        } else {
            let was = &steps[(d - 1) as usize];
            let get = |k: isize| was[(k + d - 1) as usize];
            let k = x - y;
            let down = k == -d || (k != d && get(k - 1) < get(k + 1));
            let pk = if down { k + 1 } else { k - 1 };
            (get(pk), get(pk) - pk)
        };
        while x > px && y > py {
            x -= 1;
            y -= 1;
            in_a[x as usize] = true;
            in_b[y as usize] = true;
        }
        (x, y) = (px, py);
    }
    (in_a, in_b)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lit lines, and `-` where lines are missing.
    fn shown(version: &str, now: &str) -> String {
        let (a, b): (Vec<&str>, Vec<&str>) = (version.split(' ').collect(), now.split(' ').collect());
        let m = marks(&a, &b);
        let mut out = String::new();
        for i in 0..=a.len() {
            if m.gap[i] {
                out.push('-');
            }
            if i < a.len() && m.lit[i] {
                out.push_str(a[i]);
            }
        }
        out
    }

    #[test]
    fn only_what_differs_is_lit() {
        for (version, now, want) in [
            ("a b c", "a b c", ""),
            ("a b c", "a x c", "b"),
            ("a b c", "a c", "b"),
            ("a c", "a b c", "-"),
            ("a", "a b", "-"),
            ("b", "a b", "-"),
            ("a b c d e f", "a c d x f g", "be-"),
            ("a a b a", "a b a a", "a-"),
            ("x y z", "p q", "xyz"),
        ] {
            assert_eq!(shown(version, now), want, "{version} / {now}");
        }
    }

    /// What's left unlit reads the same in both, whatever the texts.
    #[test]
    fn the_rest_is_in_both() {
        let mut seed = 7u32;
        let mut roll = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % n
        };
        let words = ["a", "b", "c", "d"];
        for _ in 0..500 {
            let mut text = || {
                let n = roll(12);
                (0..n).map(|_| words[roll(4) as usize]).collect::<Vec<_>>()
            };
            let (a, b) = (text(), text());
            let (m, r) = (marks(&a, &b), marks(&b, &a));
            let rest = |x: &[&'static str], m: &Marks| -> Vec<&str> {
                x.iter().zip(&m.lit).filter(|(_, l)| !**l).map(|(s, _)| *s).collect()
            };
            assert_eq!(rest(&a, &m).len(), rest(&b, &r).len(), "{a:?} {b:?}");
            // A subsequence of the other.
            let mut it = b.iter();
            assert!(rest(&a, &m).iter().all(|s| it.any(|t| t == s)), "{a:?} {b:?}");
        }
    }

    #[test]
    fn long_texts_with_little_in_common_are_quick() {
        let a: Vec<String> = (0..60_000).map(|i| format!("a{i}")).collect();
        let b: Vec<String> = (0..60_000)
            .map(|i| if i % 9 == 0 { format!("a{i}") } else { format!("b{i}") })
            .collect();
        let (a, b): (Vec<&str>, Vec<&str>) = (
            a.iter().map(String::as_str).collect(),
            b.iter().map(String::as_str).collect(),
        );
        let m = marks(&a, &b);
        assert!(!m.lit[9] && m.lit[10]);
    }
}
