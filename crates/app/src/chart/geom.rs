//! Screen geometry in `f64` for what scripts draw: lines that run far off
//! the pane, rays, and fills of any shape. Working in `f32` pixels lost
//! two times a millisecond apart (issue #124: `line.new(time, y, time + 1,
//! y, xloc.bar_time, extend.right)` came out vertical), and dashing a line
//! that reached millions of pixels past the pane stalled the frame, so
//! everything is clipped to the pane before it's stroked or filled.

use egui::epaint::{Mesh, PathShape, PathStroke};
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct P {
    pub x: f64,
    pub y: f64,
}

impl P {
    pub fn new(x: f64, y: f64) -> Self {
        P { x, y }
    }

    pub fn pos(self) -> Pos2 {
        pos2(self.x as f32, self.y as f32)
    }

    fn lerp(self, b: P, t: f64) -> P {
        P::new(self.x + (b.x - self.x) * t, self.y + (b.y - self.y) * t)
    }

    fn finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// A rectangle in `f64`.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub l: f64,
    pub t: f64,
    pub r: f64,
    pub b: f64,
}

impl Bounds {
    /// The rect grown by `m` points on each side, so strokes that end at
    /// the edge don't show their caps.
    pub fn of(r: Rect, m: f32) -> Self {
        let r = r.expand(m);
        Bounds {
            l: r.left() as f64,
            t: r.top() as f64,
            r: r.right() as f64,
            b: r.bottom() as f64,
        }
    }
}

/// Where a line through a→b runs: the segment, a ray from a through b and
/// on (`extend.right`), from b back through a (`extend.left`), or both
/// ways. Pine's rays follow the points' order, not the screen's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Segment,
    Forward,
    Backward,
    Both,
}

impl Reach {
    pub fn of(extend: &str) -> Self {
        match extend {
            "right" => Reach::Forward,
            "left" => Reach::Backward,
            "both" => Reach::Both,
            _ => Reach::Segment,
        }
    }

    fn range(self) -> (f64, f64) {
        match self {
            Reach::Segment => (0.0, 1.0),
            Reach::Forward => (0.0, f64::INFINITY),
            Reach::Backward => (f64::NEG_INFINITY, 1.0),
            Reach::Both => (f64::NEG_INFINITY, f64::INFINITY),
        }
    }
}

/// The part of the line a + t·(b − a), t in `reach`'s range, inside `r`,
/// as its two ends' t (Liang–Barsky). None when it misses. A line whose
/// points coincide is a point: kept only for a plain segment.
pub fn clip_t(a: P, b: P, reach: Reach, r: &Bounds) -> Option<(f64, f64)> {
    if !a.finite() || !b.finite() {
        return None;
    }
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let (mut t0, mut t1) = reach.range();
    if dx == 0.0 && dy == 0.0 && reach != Reach::Segment {
        (t0, t1) = (0.0, 1.0);
    }
    for (p, q) in [(-dx, a.x - r.l), (dx, r.r - a.x), (-dy, a.y - r.t), (dy, r.b - a.y)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    (t0 <= t1 && t0.is_finite() && t1.is_finite()).then_some((t0, t1))
}

/// The part of the line in `r`, as its two ends.
#[cfg(test)]
fn clip(a: P, b: P, reach: Reach, r: &Bounds) -> Option<(P, P)> {
    clip_t(a, b, reach, r).map(|(t0, t1)| (a.lerp(b, t0), a.lerp(b, t1)))
}

/// The line through a→b carried to `far` as `reach` says: its ends on
/// `far`'s edges (or a and b themselves where it doesn't reach).
pub fn reach_to(a: P, b: P, reach: Reach, far: &Bounds) -> (P, P) {
    let Some((t0, t1)) = clip_t(a, b, Reach::Both, far) else {
        return (a, b);
    };
    let (s0, s1) = reach.range();
    let t0 = if s0.is_finite() { 0.0 } else { t0.min(0.0) };
    let t1 = if s1.is_finite() { 1.0 } else { t1.max(1.0) };
    (a.lerp(b, t0), a.lerp(b, t1))
}

/// Dash and gap lengths for a Pine line style, in points (the period the
/// pattern repeats on).
fn pattern(style: &str) -> Option<(f32, f32)> {
    match style {
        "dashed" => Some((7.0, 5.0)),
        "dotted" => Some((0.0, 4.0)),
        _ => None,
    }
}

/// Strokes a path (in `f64`) in a Pine line style, only the parts in `r`.
/// Dashes keep their places along the whole path (`start`: how far along
/// the pattern its first point is), so they don't crawl as the chart pans
/// and the path's start goes off the pane.
pub fn stroke_from(p: &Painter, pts: &[P], start: f64, s: Stroke, style: &str, r: &Bounds) {
    if pts.len() < 2 || s.color.a() == 0 || s.width <= 0.0 {
        return;
    }
    let pat = pattern(style);
    // Runs of the path inside `r`, each with how far along the path it
    // starts.
    let mut runs: Vec<(f64, Vec<Pos2>)> = Vec::new();
    let mut along = start;
    let mut open = false;
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = (b.x - a.x).hypot(b.y - a.y);
        match clip_t(a, b, Reach::Segment, r) {
            Some((t0, t1)) => {
                let (q0, q1) = (a.lerp(b, t0).pos(), a.lerp(b, t1).pos());
                if open && t0 == 0.0 {
                    runs.last_mut().expect("open run").1.push(q1);
                } else {
                    runs.push((along + t0 * len, vec![q0, q1]));
                }
                open = t1 == 1.0;
            }
            None => open = false,
        }
        if len.is_finite() {
            along += len;
        }
    }
    for (start, mut run) in runs {
        match pat {
            None => {
                p.add(PathShape::line(run, PathStroke::new(s.width, s.color)));
            }
            Some((dash, gap)) => {
                // Step back to where the pattern starts a period, a little
                // outside the pane.
                let period = (dash + gap) as f64;
                let back = (start.rem_euclid(period)) as f32;
                if back > 0.0 && run.len() >= 2 {
                    let d = (run[1] - run[0]).normalized();
                    if d.x.is_finite() && d.y.is_finite() {
                        run[0] -= d * back;
                    }
                }
                if dash == 0.0 {
                    p.extend(Shape::dotted_line(&run, s.color, gap, (s.width * 0.6).max(1.0)));
                } else {
                    p.extend(Shape::dashed_line(&run, s, dash, gap));
                }
            }
        }
    }
}

type Inside = fn(P, &Bounds) -> bool;
type Cut = fn(P, P, &Bounds) -> P;

/// Clips a polygon to `r` (Sutherland–Hodgman; fine for concave ones,
/// whose pieces may then touch along the edge).
pub fn clip_polygon(pts: &[P], r: &Bounds) -> Vec<P> {
    let mut out: Vec<P> = pts.iter().copied().filter(|q| q.finite()).collect();
    let edges: [(Inside, Cut); 4] = [
        (|q, r| q.x >= r.l, |a, b, r| a.lerp(b, (r.l - a.x) / (b.x - a.x))),
        (|q, r| q.x <= r.r, |a, b, r| a.lerp(b, (r.r - a.x) / (b.x - a.x))),
        (|q, r| q.y >= r.t, |a, b, r| a.lerp(b, (r.t - a.y) / (b.y - a.y))),
        (|q, r| q.y <= r.b, |a, b, r| a.lerp(b, (r.b - a.y) / (b.y - a.y))),
    ];
    for (inside, cut) in edges {
        if out.is_empty() {
            break;
        }
        let input = std::mem::take(&mut out);
        let mut prev = *input.last().expect("not empty");
        for &q in &input {
            match (inside(prev, r), inside(q, r)) {
                (true, true) => out.push(q),
                (true, false) => out.push(cut(prev, q, r)),
                (false, true) => {
                    out.push(cut(prev, q, r));
                    out.push(q);
                }
                (false, false) => {}
            }
            prev = q;
        }
    }
    out
}

fn convex(pts: &[P]) -> bool {
    let n = pts.len();
    let mut sign = 0.0_f64;
    for i in 0..n {
        let (a, b, c) = (pts[i], pts[(i + 1) % n], pts[(i + 2) % n]);
        let z = (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x);
        if z.abs() < 1e-9 {
            continue;
        }
        if sign == 0.0 {
            sign = z.signum();
        } else if z.signum() != sign {
            return false;
        }
    }
    true
}

/// Fills a polygon of any shape inside `r`, as a canvas does (nonzero
/// winding: a shape crossing itself is filled where it winds). Convex
/// ones keep egui's smoothed edges.
pub fn fill(p: &Painter, pts: &[P], color: Color32, r: &Bounds) {
    if color.a() == 0 || pts.len() < 3 {
        return;
    }
    let pts = clip_polygon(pts, r);
    if pts.len() < 3 {
        return;
    }
    if convex(&pts) {
        p.add(PathShape::convex_polygon(
            pts.iter().map(|q| q.pos()).collect(),
            color,
            Stroke::NONE,
        ));
        return;
    }
    p.add(trapezoids(&pts, color));
}

/// One side of a polygon, top to bottom; `wind` is +1 where the polygon
/// runs down it, -1 up.
struct Edge {
    top: P,
    bottom: P,
    wind: i32,
}

impl Edge {
    fn at(&self, y: f64) -> f64 {
        self.top.x + (self.bottom.x - self.top.x) * (y - self.top.y) / (self.bottom.y - self.top.y)
    }
}

/// A polygon cut into horizontal trapezoids between its corners' heights,
/// each span filled where the winding number isn't zero.
pub fn trapezoids(pts: &[P], color: Color32) -> Mesh {
    let n = pts.len();
    let mut edges: Vec<Edge> = (0..n)
        .filter_map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            if a.y == b.y {
                return None;
            }
            Some(if a.y < b.y {
                Edge {
                    top: a,
                    bottom: b,
                    wind: 1,
                }
            } else {
                Edge {
                    top: b,
                    bottom: a,
                    wind: -1,
                }
            })
        })
        .collect();
    edges.sort_by(|a, b| a.top.y.total_cmp(&b.top.y));
    let mut ys: Vec<f64> = pts.iter().map(|q| q.y).collect();
    ys.sort_by(f64::total_cmp);
    ys.dedup();
    let at = |e: &Edge, y: f64| e.at(y);
    let mut mesh = Mesh::default();
    let mut active: Vec<usize> = Vec::new();
    let mut next = 0;
    for w in ys.windows(2) {
        let (y0, y1) = (w[0], w[1]);
        active.retain(|&k| edges[k].bottom.y > y0);
        while next < edges.len() && edges[next].top.y <= y0 {
            if edges[next].bottom.y > y0 {
                active.push(next);
            }
            next += 1;
        }
        // Where edges cross inside the slab their order changes: cut it
        // there too (a shape crossing itself, lines of a fill that cross).
        let mut cuts = vec![y0, y1];
        if active.len() <= 64 {
            for (i, &p) in active.iter().enumerate() {
                for &q in &active[i + 1..] {
                    let (d0, d1) = (
                        at(&edges[p], y0) - at(&edges[q], y0),
                        at(&edges[p], y1) - at(&edges[q], y1),
                    );
                    if d0 * d1 < 0.0 {
                        cuts.push(y0 + (y1 - y0) * d0 / (d0 - d1));
                    }
                }
            }
            cuts.sort_by(f64::total_cmp);
            cuts.dedup();
        }
        for c in cuts.windows(2) {
            span(&mut mesh, &edges, &active, c[0], c[1], color);
        }
    }
    /// Fills one slab y0..y1, whose edges don't cross, where the winding
    /// number isn't zero.
    fn span(mesh: &mut Mesh, edges: &[Edge], active: &[usize], y0: f64, y1: f64, color: Color32) {
        let ym = (y0 + y1) / 2.0;
        let mut xs: Vec<(f64, usize)> = active.iter().map(|&k| (edges[k].at(ym), k)).collect();
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut wind = 0;
        let mut open: Option<usize> = None;
        for &(_, k) in &xs {
            let before = wind;
            wind += edges[k].wind;
            if before == 0 && wind != 0 {
                open = Some(k);
            } else if before != 0 && wind == 0 {
                let (l, r) = (&edges[open.take().expect("a span opened")], &edges[k]);
                let base = mesh.vertices.len() as u32;
                for q in [
                    pos2(l.at(y0) as f32, y0 as f32),
                    pos2(r.at(y0) as f32, y0 as f32),
                    pos2(r.at(y1) as f32, y1 as f32),
                    pos2(l.at(y1) as f32, y1 as f32),
                ] {
                    mesh.colored_vertex(q, color);
                }
                mesh.add_triangle(base, base + 1, base + 2);
                mesh.add_triangle(base, base + 2, base + 3);
            }
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b() -> Bounds {
        Bounds {
            l: 0.0,
            t: 0.0,
            r: 100.0,
            b: 100.0,
        }
    }

    #[test]
    fn a_ray_a_hair_long_still_points_its_way() {
        // Issue #124: two points 1e-7 of a point apart, level: a level ray.
        let (a, z) = (P::new(50.0, 40.0), P::new(50.0 + 1e-7, 40.0));
        let (s, e) = clip(a, z, Reach::Forward, &b()).unwrap();
        assert_eq!((s, e), (a, P::new(100.0, 40.0)));
        let (s, e) = clip(a, z, Reach::Backward, &b()).unwrap();
        assert_eq!((s.x, e.x), (0.0, a.x + 1e-7));
        let (s, e) = clip(a, z, Reach::Both, &b()).unwrap();
        assert_eq!((s.x, e.x), (0.0, 100.0));
    }

    #[test]
    fn rays_follow_the_points_order() {
        // From right to left: extend.right carries on leftward, as Pine's
        // "a ray from (x1, y1) through (x2, y2)".
        let (a, z) = (P::new(60.0, 50.0), P::new(40.0, 50.0));
        let (s, e) = clip(a, z, Reach::Forward, &b()).unwrap();
        assert_eq!((s.x, e.x), (60.0, 0.0));
        // Straight up and down.
        let (a, z) = (P::new(30.0, 60.0), P::new(30.0, 50.0));
        let (_, e) = clip(a, z, Reach::Forward, &b()).unwrap();
        assert_eq!(e, P::new(30.0, 0.0));
        let (s, _) = clip(a, z, Reach::Backward, &b()).unwrap();
        assert_eq!(s, P::new(30.0, 100.0));
    }

    #[test]
    fn far_lines_are_cut_to_the_pane() {
        // Nearly vertical and reaching a billion points: what's stroked
        // stays on the pane.
        let (a, z) = (P::new(50.0, 50.0), P::new(50.000001, -1e9));
        let (s, e) = clip(a, z, Reach::Both, &b()).unwrap();
        assert!(s.y <= 100.0 && e.y >= 0.0 && s.y >= 0.0 && e.y <= 100.0);
        assert!(clip(P::new(-5.0, -5.0), P::new(-1.0, 200.0), Reach::Segment, &b()).is_none());
        assert!(clip(P::new(f64::NAN, 0.0), P::new(1.0, 1.0), Reach::Both, &b()).is_none());
    }

    #[test]
    fn concave_shapes_fill_only_inside() {
        // A "U": the notch at the top middle stays empty.
        let u = [
            P::new(0.0, 0.0),
            P::new(10.0, 0.0),
            P::new(10.0, 20.0),
            P::new(20.0, 20.0),
            P::new(20.0, 0.0),
            P::new(30.0, 0.0),
            P::new(30.0, 30.0),
            P::new(0.0, 30.0),
        ];
        assert!(!convex(&u));
        let m = trapezoids(&u, Color32::WHITE);
        assert!(covers(&m, 5.0, 10.0) && covers(&m, 25.0, 10.0) && covers(&m, 15.0, 25.0));
        assert!(!covers(&m, 15.0, 10.0));
        // Crossing lines (a bow tie) fill both triangles, not the gaps.
        let bow = [
            P::new(0.0, 0.0),
            P::new(20.0, 20.0),
            P::new(20.0, 0.0),
            P::new(0.0, 20.0),
        ];
        let m = trapezoids(&bow, Color32::WHITE);
        assert!(covers(&m, 3.0, 10.0) && covers(&m, 17.0, 10.0));
        assert!(!covers(&m, 10.0, 3.0) && !covers(&m, 10.0, 17.0));
    }

    fn covers(m: &Mesh, x: f32, y: f32) -> bool {
        m.indices.chunks(3).any(|t| {
            let [a, b, c] = [0, 1, 2].map(|k| m.vertices[t[k] as usize].pos);
            let s = |p: Pos2, q: Pos2| (q.x - p.x) * (y - p.y) - (q.y - p.y) * (x - p.x);
            let (d1, d2, d3) = (s(a, b), s(b, c), s(c, a));
            !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
        })
    }

    #[test]
    fn polygons_are_cut_to_the_pane() {
        let tri = [P::new(50.0, 50.0), P::new(1e9, 50.0), P::new(50.0, -1e9)];
        let c = clip_polygon(&tri, &b());
        assert!(
            c.iter()
                .all(|q| q.x >= -1e-9 && q.x <= 100.0 + 1e-9 && q.y >= -1e-9 && q.y <= 100.0 + 1e-9)
        );
        assert!(c.len() >= 3);
    }
}
