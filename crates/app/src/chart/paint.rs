//! Drawing helpers: coordinate maps and batched shapes. Everything that's
//! drawn once per bar goes into one `Mesh` per layer, so a screen full of
//! candles is a handful of draw calls, not thousands.

use egui::epaint::{Mesh, PathShape, PathStroke};
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2};
use opentern_series::study::LineStyle;

/// Maps a pane's values to y and back (linear or log; inverted puts the
/// low end at the top).
#[derive(Clone, Copy, Debug)]
pub struct YMap {
    pub top: f32,
    pub bottom: f32,
    pub lo: f64,
    pub hi: f64,
    pub log: bool,
    pub invert: bool,
}

/// How values spread along a scale showing `lo` to `hi`.
#[derive(Clone, Copy, Debug)]
pub(super) enum Curve {
    Linear,
    Log,
    /// A log scale that reaches zero or below it: the same both ways from
    /// zero, straight within about this much of it.
    Signed(f64),
}

impl Curve {
    pub(super) fn of(log: bool, lo: f64, hi: f64) -> Curve {
        if !log {
            Curve::Linear
        } else if lo > 0.0 {
            Curve::Log
        } else {
            Curve::Signed((lo.abs().max(hi.abs()) / 1000.0).max(1e-12))
        }
    }

    pub(super) fn t(self, v: f64) -> f64 {
        match self {
            Curve::Linear => v,
            Curve::Log => v.max(1e-12).ln(),
            Curve::Signed(c) => v.signum() * (v.abs() / c).ln_1p(),
        }
    }

    pub(super) fn inv(self, v: f64) -> f64 {
        match self {
            Curve::Linear => v,
            Curve::Log => v.exp(),
            Curve::Signed(c) => v.signum() * c * v.abs().exp_m1(),
        }
    }
}

impl YMap {
    fn t(&self, v: f64) -> f64 {
        Curve::of(self.log, self.lo, self.hi).t(v)
    }

    fn inv(&self, v: f64) -> f64 {
        Curve::of(self.log, self.lo, self.hi).inv(v)
    }

    pub fn y(&self, v: f64) -> f32 {
        // Keep far-off values drawable without overflowing.
        self.y64(v).clamp(-1e6, 1e6) as f32
    }

    /// [`Self::y`] in full, unclamped: for geometry that clips itself
    /// (clamping one end of a line bends it).
    pub fn y64(&self, v: f64) -> f64 {
        let (lo, hi) = (self.t(self.lo), self.t(self.hi));
        let span = (hi - lo).max(1e-300);
        let f = (self.t(v) - lo) / span;
        let f = if self.invert { 1.0 - f } else { f };
        self.bottom as f64 - f * (self.bottom - self.top) as f64
    }

    /// Which way rising prices go on screen: -1 (up), or 1 on an
    /// inverted scale. Marks over a bar's high go this way from it.
    pub fn up(&self) -> f32 {
        if self.invert { 1.0 } else { -1.0 }
    }

    /// The screen span from `a` to `b`, top first, whichever way the scale runs.
    pub fn span(&self, a: f64, b: f64) -> (f32, f32) {
        let (ya, yb) = (self.y(a), self.y(b));
        (ya.min(yb), ya.max(yb))
    }

    pub fn value(&self, y: f32) -> f64 {
        let (lo, hi) = (self.t(self.lo), self.t(self.hi));
        let f = (self.bottom - y) as f64 / (self.bottom - self.top).max(1.0) as f64;
        let f = if self.invert { 1.0 - f } else { f };
        self.inv(lo + f * (hi - lo))
    }
}

/// Maps bar indices to x and back.
#[derive(Clone, Copy, Debug)]
pub struct XMap {
    pub right: f32,
    pub right_index: f64,
    pub bar_w: f32,
}

impl XMap {
    pub fn x(&self, i: f64) -> f32 {
        self.right - ((self.right_index - i) * self.bar_w as f64) as f32
    }

    pub fn index(&self, x: f32) -> f64 {
        self.right_index - ((self.right - x) / self.bar_w) as f64
    }

    /// [`Self::x`] in `f64`: a fraction of a bar a millisecond wide still
    /// moves it.
    pub fn x64(&self, i: f64) -> f64 {
        self.right as f64 - (self.right_index - i) * self.bar_w as f64
    }
}

/// Snaps to the pixel grid so 1-pixel lines stay crisp.
pub fn snap(v: f32, ppp: f32) -> f32 {
    (v * ppp).round() / ppp
}

/// Where a bar's body, wick or column falls on the screen's pixels, so
/// every bar at a zoom is drawn alike at any display scale: whole pixels,
/// a gap of at least one pixel between bodies, the wick centred in its
/// body. Positions come back in points.
#[derive(Clone, Copy, Debug)]
pub struct BarPx {
    ppp: f32,
    bw: f32,
    /// The wick's (or an OHLC bar's stem's) width in pixels.
    pub wick: u32,
    /// The body's width in pixels; `None` when bars are too close for a
    /// gap and bodies fill their slots edge to edge.
    pub body: Option<u32>,
}

impl BarPx {
    /// `share` is the part of a slot a body takes (rounded in points, so
    /// whole-number scales draw as before); `centred` keeps a wick
    /// centred in its body, a pixel narrower if need be.
    pub fn new(bw: f32, ppp: f32, share: f32, centred: bool) -> Self {
        let wick = ppp.floor().max(1.0) as u32;
        let slot = (bw * ppp).floor() as i64;
        let body = (slot >= wick as i64 + 3).then(|| {
            let mut b = ((bw * share).round().max(1.0) * ppp).round() as i64;
            // At least a pixel between neighbours, whose centres are a
            // whole slot apart, rounded either way.
            b = b.min(slot - 1);
            if centred && (b - wick as i64) % 2 != 0 {
                b -= 1;
            }
            b.max(wick as i64) as u32
        });
        Self { ppp, bw, wick, body }
    }

    /// The left and right of a bar's body at `x`: its whole pixels, or,
    /// when bodies fill their slots, from one slot's edge to the next.
    pub fn span(&self, x: f32) -> (f32, f32) {
        match self.body {
            Some(n) => columns(x, n, self.ppp),
            None => {
                let l = ((x - self.bw / 2.0) * self.ppp).round();
                let r = ((x + self.bw / 2.0) * self.ppp).round().max(l + 1.0);
                (l / self.ppp, r / self.ppp)
            }
        }
    }

    /// The wick's left and right at `x`; one pixel when bodies fill
    /// their slots.
    pub fn line(&self, x: f32) -> (f32, f32) {
        columns(x, if self.body.is_some() { self.wick } else { 1 }, self.ppp)
    }

    /// From `a` down to `b` on whole pixel rows, at least one row.
    pub fn rows(&self, a: f32, b: f32) -> (f32, f32) {
        let t = (a.min(b) * self.ppp).round();
        let u = (a.max(b) * self.ppp).round().max(t + 1.0);
        (t / self.ppp, u / self.ppp)
    }

    /// `n` pixel rows centred on `y`, as an OHLC bar's open and close ticks.
    pub fn band(&self, y: f32, n: u32) -> (f32, f32) {
        columns(y, n, self.ppp)
    }

    /// One pixel, in points.
    pub fn px(&self, n: u32) -> f32 {
        n as f32 / self.ppp
    }
}

/// `n` whole pixels centred on the pixel edge nearest `x` (even `n`) or
/// the pixel after it (odd `n`), so widths of one parity share a centre.
pub fn columns(x: f32, n: u32, ppp: f32) -> (f32, f32) {
    let left = (x * ppp).round() - (n / 2) as f32;
    (left / ppp, (left + n as f32) / ppp)
}

pub fn rect_mesh(mesh: &mut Mesh, r: Rect, c: Color32) {
    if c.a() > 0 && r.is_positive() {
        mesh.add_colored_rect(r, c);
    }
}

/// A filled quad between two vertical spans (x0: a0..b0, x1: a1..b1),
/// split where the edges cross so it never folds over itself. Its sloped
/// edges are softened over a pixel, as egui softens its own shapes, so
/// a fill's outline doesn't stair-step where no line is drawn over it.
#[allow(clippy::too_many_arguments)]
pub fn band_quad(mesh: &mut Mesh, x0: f32, a0: f32, b0: f32, x1: f32, a1: f32, b1: f32, c: Color32, ppp: f32) {
    let d0 = a0 - b0;
    let d1 = a1 - b1;
    if d0 * d1 < 0.0 {
        let t = d0 / (d0 - d1);
        let xm = x0 + (x1 - x0) * t;
        let ym = a0 + (a1 - a0) * t;
        soft_band(mesh, [x0, xm], [a0.min(b0), ym], [a0.max(b0), ym], c, ppp);
        soft_band(mesh, [xm, x1], [ym, a1.min(b1)], [ym, a1.max(b1)], c, ppp);
    } else {
        soft_band(
            mesh,
            [x0, x1],
            [a0.min(b0), a1.min(b1)],
            [a0.max(b0), a1.max(b1)],
            c,
            ppp,
        );
    }
}

/// How far, up or down, a pixel's half reaches from an edge rising `dy`
/// over `dx`: half a pixel across the edge, measured vertically (held to
/// two pixels on the steepest edges).
pub fn feather(dx: f32, dy: f32, ppp: f32) -> f32 {
    let half = 0.5 / ppp;
    (half * (1.0 + (dy / dx).powi(2)).sqrt()).min(4.0 * half)
}

/// A quad from x[0] to x[1], between `top` and `bottom` (top ≤ bottom at
/// each end), its top and bottom edges faded out over a pixel centred on
/// them. A band thinner than its fades keeps its middle solid.
fn soft_band(mesh: &mut Mesh, x: [f32; 2], top: [f32; 2], bottom: [f32; 2], c: Color32, ppp: f32) {
    let dx = x[1] - x[0];
    if dx.abs() < 1e-4 {
        return;
    }
    let ft = feather(dx, top[1] - top[0], ppp);
    let fb = feather(dx, bottom[1] - bottom[0], ppp);
    let inner = |k: usize| {
        let room = (bottom[k] - top[k]) / 2.0;
        (top[k] + ft.min(room), bottom[k] - fb.min(room))
    };
    let (t0, b0) = inner(0);
    let (t1, b1) = inner(1);
    let none = Color32::TRANSPARENT;
    quad(mesh, [(x[0], t0, c), (x[1], t1, c), (x[1], b1, c), (x[0], b0, c)]);
    quad(
        mesh,
        [
            (x[0], top[0] - ft, none),
            (x[1], top[1] - ft, none),
            (x[1], t1, c),
            (x[0], t0, c),
        ],
    );
    quad(
        mesh,
        [
            (x[0], b0, c),
            (x[1], b1, c),
            (x[1], bottom[1] + fb, none),
            (x[0], bottom[0] + fb, none),
        ],
    );
}

/// Four corners in order, each with its colour.
pub fn quad(mesh: &mut Mesh, p: [(f32, f32, Color32); 4]) {
    let i = mesh.vertices.len() as u32;
    for (x, y, c) in p {
        mesh.colored_vertex(pos2(x, y), c);
    }
    mesh.add_triangle(i, i + 1, i + 2);
    mesh.add_triangle(i, i + 2, i + 3);
}

/// A vertical gradient quad strip under a line, from `top_c` at the line
/// to `bottom_c` at `base`.
pub fn area_under(mesh: &mut Mesh, pts: &[Pos2], base: f32, top_c: Color32, bottom_c: Color32, top: f32) {
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let i = mesh.vertices.len() as u32;
        // Colour by height so the gradient is continuous along the line.
        let col = |y: f32| {
            let f = ((y - top) / (base - top).max(1.0)).clamp(0.0, 1.0);
            crate::motion::lerp_color(top_c, bottom_c, f)
        };
        mesh.colored_vertex(a, col(a.y));
        mesh.colored_vertex(b, col(b.y));
        mesh.colored_vertex(pos2(b.x, base), bottom_c);
        mesh.colored_vertex(pos2(a.x, base), bottom_c);
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i, i + 2, i + 3);
    }
}

pub fn polyline(painter: &Painter, pts: Vec<Pos2>, stroke: Stroke) {
    if pts.len() >= 2 {
        painter.add(Shape::Path(PathShape::line(
            pts,
            PathStroke::new(stroke.width, stroke.color),
        )));
    } else if let Some(p) = pts.first() {
        painter.circle_filled(*p, stroke.width.max(1.0) * 0.8, stroke.color);
    }
}

/// A horizontal line in a TradingView line style.
pub fn styled_hline(painter: &Painter, x0: f32, x1: f32, y: f32, stroke: Stroke, style: LineStyle) {
    match style {
        LineStyle::Solid => {
            painter.hline(x0..=x1, y, stroke);
        }
        LineStyle::Dashed => {
            painter.extend(Shape::dashed_line(&[pos2(x0, y), pos2(x1, y)], stroke, 6.0, 4.0));
        }
        LineStyle::Dotted => {
            painter.extend(Shape::dotted_line(
                &[pos2(x0, y), pos2(x1, y)],
                stroke.color,
                4.0,
                stroke.width * 0.6,
            ));
        }
    }
}

pub fn styled_vline(painter: &Painter, x: f32, y0: f32, y1: f32, stroke: Stroke, style: LineStyle) {
    match style {
        LineStyle::Solid => {
            painter.vline(x, y0..=y1, stroke);
        }
        LineStyle::Dashed => {
            painter.extend(Shape::dashed_line(&[pos2(x, y0), pos2(x, y1)], stroke, 6.0, 4.0));
        }
        LineStyle::Dotted => {
            painter.extend(Shape::dotted_line(
                &[pos2(x, y0), pos2(x, y1)],
                stroke.color,
                4.0,
                stroke.width * 0.6,
            ));
        }
    }
}

/// How light a colour is to the eye, 0 to 1 (WCAG's relative luminance).
fn light(c: Color32) -> f32 {
    let y = egui::Rgba::from(c.to_opaque());
    0.2126 * y.r() + 0.7152 * y.g() + 0.0722 * y.b()
}

/// Text that reads on `bg`: white on dark colours, near-black on light, and
/// on the bright greens and cyans white is lost on (under 2.5 to 1).
pub fn text_on(bg: Color32) -> Color32 {
    let l = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
    if l > 160.0 || light(bg) > 1.05 / 2.5 - 0.05 {
        Color32::from_rgb(0x13, 0x17, 0x22)
    } else {
        Color32::WHITE
    }
}

/// A label tag on a scale: a filled rounded box with centred text.
pub fn scale_tag(painter: &Painter, rect: Rect, text: &str, bg: Color32, font: egui::FontId) {
    painter.rect_filled(rect, egui::CornerRadius::same(3), bg);
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, text, font, text_on(bg));
}

/// Moves labels apart so none overlap, keeping each as close to its value
/// as it can, within `top..bottom`. Each label is (top y, height, id); the
/// tops are adjusted in place.
pub fn spread(tags: &mut [(f32, f32, usize)], gap: f32, top: f32, bottom: f32) {
    tags.sort_by(|a, b| a.0.total_cmp(&b.0));
    for i in 1..tags.len() {
        let min = tags[i - 1].0 + tags[i - 1].1 + gap;
        if tags[i].0 < min {
            tags[i].0 = min;
        }
    }
    // If the bottom overflowed, push back up.
    if let Some(last) = tags.last_mut()
        && last.0 + last.1 > bottom
    {
        last.0 = bottom - last.1;
        for i in (0..tags.len() - 1).rev() {
            let max = tags[i + 1].0 - gap - tags[i].1;
            if tags[i].0 > max {
                tags[i].0 = max;
            }
        }
    }
    for t in tags.iter_mut() {
        t.0 = t.0.max(top);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_run_top_down_on_an_inverted_scale() {
        let mut m = YMap {
            top: 0.0,
            bottom: 100.0,
            lo: 10.0,
            hi: 20.0,
            log: false,
            invert: false,
        };
        assert_eq!((m.span(18.0, 12.0), m.up()), ((20.0, 80.0), -1.0));
        m.invert = true;
        assert_eq!((m.span(18.0, 12.0), m.up()), ((20.0, 80.0), 1.0));
        assert!(m.y(18.0) > m.y(12.0));
    }

    #[test]
    fn maps_round_trip() {
        let m = YMap {
            top: 0.0,
            bottom: 100.0,
            lo: 10.0,
            hi: 20.0,
            log: false,
            invert: false,
        };
        assert_eq!(m.y(10.0), 100.0);
        assert_eq!(m.y(20.0), 0.0);
        assert!((m.value(50.0) - 15.0).abs() < 1e-9);
        let l = YMap { log: true, ..m };
        // Inverted: the low end at the top, and back again.
        let i = YMap { invert: true, ..m };
        assert_eq!(i.y(10.0), 0.0);
        assert_eq!(i.y(20.0), 100.0);
        assert!((i.value(i.y(13.0)) - 13.0).abs() < 1e-4);
        let il = YMap { log: true, ..i };
        assert!((il.value(il.y(13.0)) - 13.0).abs() < 1e-4);
        // Screen positions are f32, so round trips are good to ~1e-5.
        assert!((l.value(l.y(13.0)) - 13.0).abs() < 1e-4);
        let x = XMap {
            right: 1000.0,
            right_index: 100.0,
            bar_w: 10.0,
        };
        assert_eq!(x.x(100.0), 1000.0);
        assert_eq!(x.x(90.0), 900.0);
        assert!((x.index(950.0) - 95.0).abs() < 1e-9);
    }

    #[test]
    fn labels_spread_apart() {
        // A tall label (with a countdown) followed by two short ones.
        let mut tags = vec![(50.0, 34.0, 0), (52.0, 18.0, 1), (51.0, 18.0, 2)];
        spread(&mut tags, 1.0, 0.0, 400.0);
        for w in tags.windows(2) {
            assert!(w[1].0 >= w[0].0 + w[0].1 + 1.0, "{tags:?}");
        }
        // Squeezed at the bottom, they stay inside.
        let mut tags = vec![(390.0, 18.0, 0), (395.0, 18.0, 1)];
        spread(&mut tags, 1.0, 0.0, 400.0);
        assert!(tags.iter().all(|t| t.0 + t.1 <= 400.0));
    }

    /// Issue #53: zoomed out at 125% or 150%, bodies touched, wicks were
    /// two pixels and sat off centre.
    #[test]
    fn candles_keep_whole_pixels_a_gap_and_a_centred_wick() {
        for ppp in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
            let mut bw = 0.4;
            while bw < 80.0 {
                let bars = BarPx::new(bw, ppp, 0.8, true);
                let px = |v: f32| v * ppp;
                assert_eq!(bars.wick, (ppp.floor() as u32).max(1));
                let mut prev: Option<f32> = None;
                for i in 0..40 {
                    let x = 13.37 + i as f32 * bw;
                    let (l, r) = bars.span(x);
                    let (wl, wr) = bars.line(x);
                    for v in [l, r, wl, wr] {
                        assert!(
                            (px(v) - px(v).round()).abs() < 1e-3,
                            "ppp {ppp} bw {bw}: {v} off the pixels"
                        );
                    }
                    assert!(r > l && wr > wl);
                    // Under a pixel a bar, several share one.
                    if let Some(prev) = prev.filter(|_| bw * ppp >= 1.0) {
                        // A gap between bodies when there's one; otherwise
                        // edge to edge, never overlapping.
                        let gap = px(l) - px(prev);
                        let want = if bars.body.is_some() { 1.0 } else { 0.0 };
                        assert!(gap > want - 1e-3, "ppp {ppp} bw {bw}: gap {gap}");
                    }
                    prev = Some(r);
                    if let Some(b) = bars.body {
                        assert!((px(r - l) - b as f32).abs() < 1e-3);
                        assert!(((l + r) - (wl + wr)).abs() < 1e-3, "ppp {ppp} bw {bw}: wick off centre");
                    }
                }
                bw *= 1.07;
            }
        }
    }

    /// At whole-number scales a candle keeps the size it always had.
    #[test]
    fn whole_scales_keep_their_candles() {
        for bw in [4.0, 4.6, 6.0, 8.0, 11.3, 14.0, 30.0] {
            let bars = BarPx::new(bw, 2.0, 0.8, true);
            assert_eq!(bars.body, Some(((bw * 0.8).round() * 2.0) as u32), "bw {bw}");
            assert_eq!(bars.wick, 2);
        }
    }

    #[test]
    fn fill_edges_fade_out_over_a_pixel() {
        let c = Color32::from_rgb(10, 200, 120);
        let mut mesh = Mesh::default();
        band_quad(&mut mesh, 0.0, 10.0, 30.0, 10.0, 20.0, 30.0, c, 1.0);
        let outer: Vec<_> = mesh
            .vertices
            .iter()
            .filter(|v| v.color == Color32::TRANSPARENT)
            .collect();
        let solid: Vec<_> = mesh.vertices.iter().filter(|v| v.color == c).collect();
        assert_eq!(outer.len(), 4);
        // The fade straddles each edge: half a pixel out, half in.
        let top = outer.iter().map(|v| v.pos.y).fold(f32::MAX, f32::min);
        assert!(top < 10.0 && top > 9.0, "{top}");
        let inner = solid.iter().map(|v| v.pos.y).fold(f32::MAX, f32::min);
        assert!(inner > 10.0 && inner < 11.0, "{inner}");
        // A level edge fades over exactly one pixel.
        let bottom = outer.iter().map(|v| v.pos.y).fold(f32::MIN, f32::max);
        assert!((bottom - 30.5).abs() < 1e-4, "{bottom}");
        // Crossing bands still meet without folding.
        let mut mesh = Mesh::default();
        band_quad(&mut mesh, 0.0, 10.0, 20.0, 10.0, 20.0, 10.0, c, 2.0);
        assert!(mesh.vertices.iter().all(|v| v.pos.x >= 0.0 && v.pos.x <= 10.0));
    }

    /// A log scale through zero (an indicator's pane): every value has its
    /// place, in order, and back; one above zero is as it always was.
    #[test]
    fn a_log_scale_takes_values_below_zero() {
        let m = YMap {
            top: 0.0,
            bottom: 200.0,
            lo: -50.0,
            hi: 100.0,
            log: true,
            invert: false,
        };
        let vals = [-50.0, -3.0, -0.01, 0.0, 0.01, 3.0, 100.0];
        assert!(vals.windows(2).all(|w| m.y(w[0]) > m.y(w[1])));
        for v in vals {
            assert!((m.value(m.y(v)) - v).abs() < 0.02 + v.abs() * 0.01, "{v}");
        }
        let plain = YMap { lo: 1.0, ..m };
        assert!((plain.y(10.0) - 100.0).abs() < 1e-3, "half way from 1 to 100");
    }

    /// A label's text reads on any colour, and on the extended hours' own
    /// it's white or dark as it was.
    #[test]
    fn a_labels_text_reads_on_any_colour() {
        let light = |c: Color32| {
            let y = egui::Rgba::from(c);
            0.2126 * y.r() + 0.7152 * y.g() + 0.0722 * y.b() + 0.05
        };
        for r in (0..=255).step_by(15) {
            for g in (0..=255).step_by(15) {
                for b in (0..=255).step_by(15) {
                    let bg = Color32::from_rgb(r as u8, g as u8, b as u8);
                    let (a, b) = (light(text_on(bg)), light(bg));
                    assert!((a / b).max(b / a) >= 2.49, "{bg:?}");
                }
            }
        }
        use opentern_core::calendar::Extended;
        for t in crate::theme::THEMES {
            for c in [Extended::Pre, Extended::Post, Extended::Night].map(|e| crate::chart::extended_color(t, e)) {
                let l = 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32;
                assert_eq!(text_on(c) == Color32::WHITE, l <= 160.0, "{}", t.name);
            }
        }
    }
}
