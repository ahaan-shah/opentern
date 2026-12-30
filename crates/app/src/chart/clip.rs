//! Copied drawings, and where they go when pasted (issue #182).
//!
//! On the symbol they came from they keep their dates and prices, moved a
//! little when the same drawing is already there. On another symbol they keep
//! them too when that's in view; otherwise they go in the middle of what's in
//! view with the shape they had on screen. The shape is measured in pixels,
//! prices counted toward the higher ones: a pattern looks the same on a stock
//! at 5 as on one at 5,000, on a log scale or another interval, and what
//! rises still rises on an inverted scale (so a long stays a long).

use super::draw::{Anchor, Coord, Drawing, Geo, Tool, Visibility, time_at};
use super::groups::Tag;
use crate::i18n::{tr, trf};
use opentern_core::Timeframe;
use std::collections::HashMap;

/// How far a second copy sits from the first, in pixels.
const STEP: f64 = 16.0;
/// A shape smaller than this on screen can't be made out.
const TINY: f64 = 8.0;

/// The drawings copied last.
pub struct Clip {
    /// The symbol they were on.
    pub symbol: String,
    items: Vec<Item>,
    /// What went on the system clipboard with them: their names, or what's
    /// written on them. Only ever compared with what comes back, never read
    /// as drawings.
    pub text: String,
}

struct Item {
    d: Drawing,
    /// Where its points were on screen: across, and up toward higher prices.
    at: Vec<(f64, f64)>,
}

/// A copied drawing's place in the shape, and how far it reaches.
#[derive(Clone, Copy)]
struct Reach {
    lo: f64,
    hi: f64,
}

impl Reach {
    fn of(v: impl Iterator<Item = f64>) -> Option<Reach> {
        v.fold(None, |r: Option<Reach>, v| {
            Some(r.map_or(Reach { lo: v, hi: v }, |r| Reach {
                lo: r.lo.min(v),
                hi: r.hi.max(v),
            }))
        })
    }

    fn len(self) -> f64 {
        self.hi - self.lo
    }

    fn mid(self) -> f64 {
        (self.lo + self.hi) / 2.0
    }

    /// At least half of it is between `lo` and `hi`.
    fn mostly_in(self, lo: f64, hi: f64) -> bool {
        let shown = self.hi.min(hi) - self.lo.max(lo);
        shown >= 0.0 && shown >= self.len() * 0.5
    }
}

/// Whether a drawing's times and its prices count: a horizontal line has
/// only a price, a vertical one only a time.
fn counts(d: &Drawing) -> (bool, bool) {
    let c = d.tool.coords(d.pts.len());
    let all = |what| !c.is_empty() && c.iter().all(|x| *x == what);
    (!all(Coord::Price), !all(Coord::Time))
}

/// Tools worked out from the bars under them: nothing to show past the
/// newest one.
fn needs_bars(tool: Tool) -> bool {
    matches!(
        tool,
        Tool::AnchoredVwap | Tool::AnchoredVolumeProfile | Tool::FixedRangeVolumeProfile | Tool::RegressionTrend
    )
}

fn x_of(g: &Geo, a: Anchor) -> f64 {
    g.tm.x.x64(g.tm.index(a.t))
}

fn up_of(g: &Geo, p: f64) -> f64 {
    g.y.y64(p) * f64::from(g.y.up())
}

fn time_of(g: &Geo, x: f64) -> i64 {
    time_at(&g.tm, g.tm.x.index(x as f32))
}

fn price_of(g: &Geo, up: f64) -> f64 {
    g.y.value((up * f64::from(g.y.up())) as f32)
}

impl Clip {
    /// The drawings `ids`, back to front as they are. None when there are none.
    pub fn of(list: &[Drawing], ids: &[u64], symbol: &str, g: &Geo) -> Option<Clip> {
        let items: Vec<Item> = list
            .iter()
            .filter(|d| ids.contains(&d.id))
            .map(|d| Item {
                at: d.pts.iter().map(|&a| (x_of(g, a), up_of(g, a.p))).collect(),
                d: d.clone(),
            })
            .collect();
        let named = |d: &Drawing| match d.text.trim() {
            "" => tr(d.tool.name()).to_string(),
            text => text.to_string(),
        };
        let text = items.iter().map(|i| named(&i.d)).collect::<Vec<_>>().join("\n");
        (!items.is_empty()).then(|| Clip {
            symbol: symbol.to_string(),
            items,
            text,
        })
    }

    /// Whether `text`, pasted, is what was copied with them: anything else
    /// was copied somewhere since.
    pub fn is(&self, text: &str) -> bool {
        self.text.trim_end() == text.trim_end()
    }

    /// The drawings to add to `list`, on the chart `g` shows. Their ids
    /// start at `id`.
    pub fn place(&self, list: &[Drawing], symbol: &str, tf: Timeframe, tick: f64, g: &Geo, id: u64) -> Vec<Drawing> {
        let mut out: Vec<Drawing> = self.items.iter().map(|i| i.d.clone()).collect();
        if self.symbol == symbol {
            // One that's there but not on this interval isn't in the way:
            // these then show here only, so no two ever lie on each other.
            let (here, away): (Vec<&Drawing>, Vec<&Drawing>) = list.iter().partition(|d| d.shows_on(tf));
            let taken = |out: &[Drawing], by: &[&Drawing]| out.iter().any(|d| by.iter().any(|e| same_place(d, e)));
            if taken(&out, &here) {
                out = beside(&out, &here, g, tick);
            } else {
                for d in out.iter_mut().filter(|d| !d.shows_on(tf)) {
                    if away.iter().any(|e| same_place(d, e)) {
                        d.visible_on = Visibility::only(tf).or_all();
                    }
                }
            }
        } else if !in_view(&out, g) {
            self.centre(&mut out, g, tick);
        }
        let mut groups: HashMap<u64, Tag> = HashMap::new();
        let mut next = super::groups::next_id(list);
        let mut sizes: HashMap<u64, usize> = HashMap::new();
        for g in self.items.iter().filter_map(|i| i.d.group.as_ref()) {
            *sizes.entry(g.id).or_default() += 1;
        }
        let called = |n: u64| trf!("Group {n}");
        for (k, d) in out.iter_mut().enumerate() {
            // One drawing out of a group is on its own.
            d.group = d.group.take().filter(|g| sizes[&g.id] > 1).map(|old| {
                let tag = groups.entry(old.id).or_insert_with(|| {
                    let id = next;
                    next += 1;
                    // "Group 2" is its number; a name of its own stays.
                    let name = if old.name == called(old.id) {
                        called(id)
                    } else {
                        old.name
                    };
                    Tag { id, name }
                });
                tag.clone()
            });
            d.id = id + k as u64;
            d.hidden = false;
            if let Some(v) = d.visible_on.as_mut().filter(|v| !v.shows(tf)) {
                v.add(tf);
                d.visible_on = d.visible_on.take().and_then(Visibility::or_all);
            }
        }
        out
    }

    /// Puts them in the middle of what's in view, their shape kept.
    fn centre(&self, out: &mut [Drawing], g: &Geo, tick: f64) {
        let r = g.rect;
        let (left, width) = (f64::from(r.left()), f64::from(r.width()));
        // Up is toward higher prices, whichever way the scale runs.
        let (a, b) = (up_of(g, g.y.lo), up_of(g, g.y.hi));
        // (The room under the lowest prices can reach below zero.)
        let positive = g.tm.bars.iter().all(|b| b.low > 0.0);
        let low = if positive && g.y.lo <= 0.0 {
            up_of(g, g.y.hi * 0.02)
        } else {
            a
        };
        let (down, height) = (low.min(b), (b - low).abs());
        let middle = |lo: f64, len: f64| Reach {
            lo: lo + len * 0.1,
            hi: lo + len * 0.9,
        };
        let (wide, tall) = (middle(left, width), middle(down, height));

        let xs = |i: &Item| Reach::of(i.at.iter().map(|p| p.0).filter(|_| counts(&i.d).0));
        let ups = |i: &Item| Reach::of(i.at.iter().map(|p| p.1).filter(|_| counts(&i.d).1));
        let all = |r: Vec<Reach>| Reach::of(r.into_iter().flat_map(|r| [r.lo, r.hi]));
        let none = Reach { lo: 0.0, hi: 0.0 };
        let x = all(self.items.iter().filter_map(xs).collect()).unwrap_or(none);
        let y = all(self.items.iter().filter_map(ups).collect()).unwrap_or(none);
        // As big as it was, or as fits; one too small to see grows.
        let fits = |len: f64, room: f64| if len > 0.0 { room / len } else { f64::INFINITY };
        let most = fits(x.len(), wide.len()).min(fits(y.len(), tall.len()));
        let size = x.len().max(y.len());
        let grow = if size > 0.0 && size < 5.0 * TINY {
            5.0 * TINY / size
        } else {
            1.0
        };
        let sy = grow.min(most).min(1e6);
        // Points on bars of their own stay on bars of their own.
        let bar = f64::from(g.tm.x.bar_w);
        let sx = self
            .items
            .iter()
            .filter(|i| !i.d.tool.is_brush())
            .filter_map(|i| {
                let mut t: Vec<i64> = i.d.pts.iter().map(|a| a.t).collect();
                t.sort_unstable();
                t.dedup();
                let w = xs(i)?.len();
                (t.len() > 1 && w > 0.0).then(|| (t.len() - 1) as f64 * bar * 1.01 / w)
            })
            .fold(sy, f64::max)
            .min(fits(x.len(), wide.len()))
            .min(1e6);
        // In the middle of the bars in view, not of the empty room after them.
        let n = g.tm.bars.len() as f64;
        let (first, last) = (g.tm.x.x64(0.0).max(left), g.tm.x.x64(n - 1.0).min(left + width));
        let mid = if last > first { (first + last) / 2.0 } else { wide.mid() };
        let half = x.len() * sx / 2.0;
        let mid = mid.max(wide.lo + half).min(wide.hi - half);
        for (d, i) in out.iter_mut().zip(&self.items) {
            let (times, prices) = counts(d);
            for (a, &(px, up)) in d.pts.iter_mut().zip(&i.at) {
                let px = if times { mid + (px - x.mid()) * sx } else { mid };
                let up = if prices {
                    tall.mid() + (up - y.mid()) * sy
                } else {
                    tall.mid()
                };
                a.t = time_of(g, px);
                a.p = price_of(g, up);
            }
            if needs_bars(d.tool) {
                let at: Vec<f64> = d.pts.iter().map(|a| g.tm.index(a.t)).collect();
                let over = at.iter().copied().fold(0.0, f64::max) - (n - 1.0);
                if over > 0.0 {
                    for (a, i) in d.pts.iter_mut().zip(at) {
                        a.t = time_at(&g.tm, (i - over).max(0.0));
                    }
                }
            }
            if matches!(d.tool, Tool::LongPosition | Tool::ShortPosition) {
                position(d, &i.d, price_of(g, tall.lo), price_of(g, tall.hi), tick);
            }
        }
    }
}

/// A position moved to other prices: its reward still as many times its
/// risk, both inside `lo` to `hi`, on the symbol's ticks and never at the
/// entry.
fn position(d: &mut Drawing, was: &Drawing, lo: f64, hi: f64, tick: f64) {
    let ([e, t, s], [we, wt, ws]) = (d.pts.as_slice(), was.pts.as_slice()) else {
        return;
    };
    let (reward, risk) = (wt.p - we.p, ws.p - we.p);
    if reward == 0.0 || risk == 0.0 || !tick.is_finite() {
        for a in &mut d.pts {
            a.p = on_tick(a.p, tick);
        }
        return;
    }
    let times = (reward / risk).abs();
    // The entry leaves room on both sides.
    let entry = e.p;
    let room = |way: f64| if way > 0.0 { hi - entry } else { entry - lo };
    let most = room(risk).min(room(reward) / times);
    let by = (s.p - entry).abs().max((t.p - entry).abs() / times).min(most);
    let entry = on_tick(entry, tick);
    let away = |by: f64, way: f64| entry + way.signum() * (by / tick.max(1e-300)).round().max(1.0) * tick;
    let (target, stop) = if tick > 0.0 {
        (away(by * times, reward), away(by, risk))
    } else {
        (entry + reward.signum() * by * times, entry + risk.signum() * by)
    };
    (d.pts[0].p, d.pts[1].p, d.pts[2].p) = (entry, target, stop);
}

fn on_tick(p: f64, tick: f64) -> f64 {
    if tick > 0.0 { (p / tick).round() * tick } else { p }
}

/// The same tool in the same place, by what counts of its points.
fn same_place(a: &Drawing, b: &Drawing) -> bool {
    let (times, prices) = counts(a);
    let near = |p: f64, q: f64| (p - q).abs() <= 1e-9 * p.abs().max(q.abs());
    a.tool == b.tool
        && a.pts.len() == b.pts.len()
        && a.pts
            .iter()
            .zip(&b.pts)
            .all(|(p, q)| (!times || p.t == q.t) && (!prices || near(p.p, q.p)))
}

/// Whether `a` lies on `b` as far as one can see.
fn on_top(a: &Drawing, b: &Drawing, g: &Geo) -> bool {
    let (times, prices) = counts(a);
    let near = |p: f64, q: f64| (p - q).abs() < 4.0;
    a.tool == b.tool
        && a.pts.len() == b.pts.len()
        && a.pts
            .iter()
            .zip(&b.pts)
            .all(|(p, q)| (!times || near(x_of(g, *p), x_of(g, *q))) && (!prices || near(up_of(g, p.p), up_of(g, q.p))))
}

/// The drawings a step (or a few) down and to the right, until none lies on
/// one that's there: up or to the left when that would take them out of
/// view, or past the newest bar for one that needs bars.
fn beside(from: &[Drawing], there: &[&Drawing], g: &Geo, tick: f64) -> Vec<Drawing> {
    let bars = (STEP / f64::from(g.tm.x.bar_w)).ceil().max(1.0);
    let of = |k: usize| {
        let pts = |d: &&Drawing| if k == 0 { counts(d).0 } else { counts(d).1 };
        Reach::of(from.iter().filter(pts).flat_map(|d| {
            d.pts
                .iter()
                .map(move |a| if k == 0 { x_of(g, *a) } else { g.y.y64(a.p) })
        }))
    };
    let r = g.rect;
    let last = g.tm.bars.len() as f64 - 1.0;
    let mut out = from.to_vec();
    for k in 1..=60 {
        let k = f64::from(k);
        let flips = |at: Option<Reach>, by: f64, lo: f32, hi: f32| {
            at.is_some_and(|a| a.hi <= f64::from(hi) && a.hi + by > f64::from(hi) && a.lo - by >= f64::from(lo))
        };
        let dx = bars * k * f64::from(g.tm.x.bar_w);
        let ends = from
            .iter()
            .filter(|d| needs_bars(d.tool))
            .flat_map(|d| &d.pts)
            .any(|a| g.tm.index(a.t) + bars * k > last);
        let back = ends || flips(of(0), dx, r.left(), r.right());
        let raise = flips(of(1), STEP * k, r.top(), r.bottom());
        let (di, dy) = (
            if back { -bars * k } else { bars * k },
            if raise { -STEP * k } else { STEP * k },
        );
        for (d, was) in out.iter_mut().zip(from) {
            let rounds = matches!(d.tool, Tool::LongPosition | Tool::ShortPosition);
            for (a, w) in d.pts.iter_mut().zip(&was.pts) {
                a.t = time_at(&g.tm, g.tm.index(w.t) + di);
                let p = g.y.value((g.y.y64(w.p) + dy) as f32);
                a.p = if rounds { on_tick(p, tick) } else { p };
            }
        }
        if !out.iter().any(|d| there.iter().any(|e| on_top(d, e, g))) {
            break;
        }
    }
    out
}

/// Whether they can be seen at their own dates and prices. One that has a
/// price must be: a vertical line's date being in view says nothing about
/// the trend line copied with it.
fn in_view(list: &[Drawing], g: &Geo) -> bool {
    let priced = list.iter().any(|d| counts(d).1);
    list.iter().any(|d| (!priced || counts(d).1) && seen(d, g))
}

fn seen(d: &Drawing, g: &Geo) -> bool {
    let (times, prices) = counts(d);
    let x = Reach::of(d.pts.iter().map(|a| x_of(g, *a)));
    let y = Reach::of(d.pts.iter().map(|a| g.y.y64(a.p)));
    let (Some(x), Some(y)) = (x, y) else { return false };
    let r = g.rect;
    // Squeezed into a bar or two (another interval), it's no use there.
    let size = f64::max(if times { x.len() } else { 0.0 }, if prices { y.len() } else { 0.0 });
    let tiny = d.pts.len() > 1 && size < TINY;
    let at = || d.pts.iter().map(|a| g.tm.index(a.t));
    let last = g.tm.bars.len() as f64 - 1.0;
    let bars = !needs_bars(d.tool)
        || at().fold(f64::MAX, f64::min) <= last - (d.pts.len() - 1) as f64 && at().fold(0.0, f64::max) >= 0.0;
    !tiny
        && bars
        && (!times || x.mostly_in(f64::from(r.left()), f64::from(r.right())))
        && (!prices || y.mostly_in(f64::from(r.top()), f64::from(r.bottom())))
}
