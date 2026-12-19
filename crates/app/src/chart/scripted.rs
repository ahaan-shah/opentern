//! Paints what scripts draw with Pine's drawing objects (labels, lines,
//! boxes, tables, line fills and polylines), on the study's pane, above its
//! plots, styled the way TradingView draws them. Lines, boxes, fills and
//! polylines are placed in `f64` and cut to the pane (`geom`), so a line
//! a millisecond long still has a direction and one reaching far off the
//! pane costs nothing.

use super::draw::TimeMap;
use super::geom::{self, Bounds, P, Reach};
use super::paint::{XMap, YMap};
use super::style::c32;
use crate::theme;
use egui::text::LayoutJob;
use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Galley, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2,
    vec2,
};
use opentern_core::Bar;
use opentern_series::Rgba;
use opentern_series::drawings::{Drawings, Label, Line, PineBox, Polyline, Table, TableCell, XLoc};
use std::sync::Arc;

fn col(c: u32) -> Color32 {
    c32(Rgba(c))
}

/// Text sizes in points, as TradingView's `size.*`.
fn text_size(s: &str) -> f32 {
    match s {
        "tiny" => 8.0,
        "small" => 10.0,
        "large" => 16.0,
        "huge" => 24.0,
        "normal" | "auto" | "" => 12.0,
        n => n.parse::<f32>().map(|v| v.clamp(4.0, 64.0)).unwrap_or(12.0),
    }
}

fn align(s: &str) -> Align {
    match s {
        "left" | "top" => Align::Min,
        "right" | "bottom" => Align::Max,
        _ => Align::Center,
    }
}

/// Text laid out with its lines aligned among themselves (`textalign`),
/// wrapped only when `wrap` is finite: Pine's labels and tables don't wrap.
fn layout(p: &Painter, text: &str, font: FontId, color: Color32, wrap: f32, halign: Align) -> Arc<Galley> {
    let mut job = LayoutJob::simple(text.to_owned(), font, color, wrap);
    job.halign = halign;
    p.layout_job(job)
}

/// Draws a galley with its bounds' top left at `at` (a centred or
/// right-aligned galley reaches left of its origin).
fn put(p: &Painter, at: Pos2, g: Arc<Galley>) {
    let off = g.rect.min.to_vec2();
    p.galley(at - off, g, Color32::WHITE);
}

/// Which of a study's drawings a pane gets: `force_overlay` ones go on the
/// price chart, the rest on the study's own pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    All,
    Own,
    Overlay,
}

impl Which {
    pub fn takes(self, overlay: bool) -> bool {
        match self {
            Which::All => true,
            Which::Own => !overlay,
            Which::Overlay => overlay,
        }
    }
}

struct Map<'a> {
    tm: TimeMap<'a>,
    y: &'a YMap,
    rect: Rect,
    /// The pane with a margin: what's stroked or filled is cut to it.
    near: Bounds,
}

impl Map<'_> {
    fn x(&self, x: i64, loc: XLoc) -> f32 {
        self.fx(x, loc).clamp(-1e7, 1e7) as f32
    }

    /// x in `f64`, from the bar index (fractional between bars, by time).
    fn fx(&self, x: i64, loc: XLoc) -> f64 {
        let i = match loc {
            XLoc::BarIndex => x as f64,
            XLoc::BarTime => self.tm.index(x),
        };
        self.tm.x.x64(i)
    }

    fn p(&self, x: i64, y: f64, loc: XLoc) -> P {
        P::new(self.fx(x, loc), self.y.y64(y))
    }

    fn bar(&self, x: i64, loc: XLoc) -> Option<&Bar> {
        let i = match loc {
            XLoc::BarIndex => x,
            XLoc::BarTime => self.tm.index(x).round() as i64,
        };
        usize::try_from(i).ok().and_then(|i| self.tm.bars.get(i))
    }
}

/// Paints a study's drawings (those `which` picks) and shows the tooltip
/// of a label or table cell under the pointer.
#[allow(clippy::too_many_arguments)]
pub fn paint(p: &Painter, d: &Drawings, bars: &[Bar], x: &XMap, y: &YMap, rect: Rect, which: Which) {
    let step = match bars {
        [.., a, b] => (b.time - a.time).max(1),
        _ => 60_000,
    };
    let m = Map {
        tm: TimeMap {
            bars,
            step,
            x: XMap { ..*x },
        },
        y,
        rect,
        near: Bounds::of(rect, 10.0),
    };
    // Only where the pointer is over this pane, not a dialog or menu.
    let hover = p
        .ctx()
        .pointer_hover_pos()
        .filter(|h| rect.contains(*h) && p.ctx().layer_id_at(*h).is_none_or(|l| l == p.layer_id()));
    let mut tip: Option<Arc<str>> = None;
    for f in d.linefills.iter().filter(|f| which.takes(f.a.overlay)) {
        paint_linefill(p, &m, &f.a, &f.b, col(f.color));
    }
    for b in d.boxes.iter().filter(|b| which.takes(b.overlay)) {
        paint_box(p, &m, b);
    }
    for pl in d.polylines.iter().filter(|pl| which.takes(pl.overlay)) {
        paint_polyline(p, &m, pl);
    }
    for l in d.lines.iter().filter(|l| which.takes(l.overlay)) {
        paint_line(p, &m, l);
    }
    for l in d.labels.iter().filter(|l| which.takes(l.overlay)) {
        if let Some(r) = paint_label(p, &m, l)
            && !l.tooltip.is_empty()
            && hover.is_some_and(|h| r.expand(2.0).contains(h))
        {
            tip = Some(l.tooltip.clone());
        }
    }
    for t in d.tables.iter().filter(|t| which.takes(t.overlay)) {
        if let Some(t) = paint_table(p, rect, t, hover, which == Which::Own) {
            tip = Some(t);
        }
    }
    if let Some(text) = tip {
        egui::Tooltip::always_open(
            p.ctx().clone(),
            p.layer_id(),
            egui::Id::new("script-drawing-tip"),
            egui::PopupAnchor::Pointer,
        )
        .show(|ui| {
            ui.label(text.as_ref());
        });
    }
}

/// A fill between two lines, carried along with their extensions as on
/// TradingView. Each line is taken left to right so the fill doesn't
/// twist when one was drawn the other way; lines that cross fill both
/// sides of the crossing.
fn paint_linefill(p: &Painter, m: &Map, a: &Line, b: &Line, c: Color32) {
    let far = Bounds::of(m.rect, 1e9);
    let ends = |l: &Line| {
        let (s, e) = geom::reach_to(
            m.p(l.x1, l.y1, l.xloc),
            m.p(l.x2, l.y2, l.xloc),
            Reach::of(&l.extend),
            &far,
        );
        if s.x <= e.x { (s, e) } else { (e, s) }
    };
    let ((a1, a2), (b1, b2)) = (ends(a), ends(b));
    geom::fill(p, &[a1, a2, b2, b1], c, &m.near);
}

fn style_of(s: &str) -> &str {
    match s {
        "dashed" | "dotted" => s,
        _ => "solid",
    }
}

fn arrow_head(p: &Painter, tip: Pos2, dir: Vec2, s: Stroke) {
    let d = dir.normalized();
    if !(d.x.is_finite() && d.y.is_finite()) || d == Vec2::ZERO {
        return;
    }
    let len = 6.0 + s.width * 2.0;
    let n = vec2(-d.y, d.x);
    let base = tip - d * len;
    p.add(Shape::convex_polygon(
        vec![tip, base + n * len * 0.5, base - n * len * 0.5],
        s.color,
        Stroke::NONE,
    ));
}

fn paint_line(p: &Painter, m: &Map, l: &Line) {
    let (a, b) = (m.p(l.x1, l.y1, l.xloc), m.p(l.x2, l.y2, l.xloc));
    let reach = Reach::of(&l.extend);
    let Some((t0, t1)) = geom::clip_t(a, b, reach, &m.near) else {
        return;
    };
    let s = Stroke::new(l.width as f32, col(l.color));
    let at = |t: f64| P::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
    // Dashes are measured from the first point, wherever the pane cuts in.
    let start = t0 * (b.x - a.x).hypot(b.y - a.y);
    geom::stroke_from(p, &[at(t0), at(t1)], start, s, style_of(&l.style), &m.near);
    // The direction in f64: the points may be a hair apart on screen.
    let dir = vec2((b.x - a.x) as f32, (b.y - a.y) as f32);
    let shown = |q: P| q.x >= m.near.l && q.x <= m.near.r && q.y >= m.near.t && q.y <= m.near.b;
    if matches!(&*l.style, "arrow_right" | "arrow_both") && shown(b) {
        arrow_head(p, b.pos(), dir, s);
    }
    if matches!(&*l.style, "arrow_left" | "arrow_both") && shown(a) {
        arrow_head(p, a.pos(), -dir, s);
    }
}

fn paint_box(p: &Painter, m: &Map, b: &PineBox) {
    let (mut l, mut r) = (m.fx(b.left, b.xloc), m.fx(b.right, b.xloc));
    let (t, btm) = (m.y.y64(b.top), m.y.y64(b.bottom));
    if !(t.is_finite() && btm.is_finite() && l.is_finite() && r.is_finite()) {
        return;
    }
    if l > r {
        std::mem::swap(&mut l, &mut r);
    }
    let n = &m.near;
    if matches!(&*b.extend, "left" | "both") {
        l = n.l;
    }
    if matches!(&*b.extend, "right" | "both") {
        r = n.r;
    }
    let (t, btm) = (t.min(btm), t.max(btm));
    // The box as far as it's on the pane: filled exactly, its borders cut.
    let cut = |v: f64, lo: f64, hi: f64| v.clamp(lo, hi) as f32;
    let shown = Rect::from_min_max(
        pos2(cut(l, n.l, n.r), cut(t, n.t, n.b)),
        pos2(cut(r, n.l, n.r), cut(btm, n.t, n.b)),
    );
    p.rect_filled(shown, CornerRadius::ZERO, col(b.bgcolor));
    if b.border_width > 0.0 && b.border_color & 0xFF != 0 {
        let s = Stroke::new(b.border_width as f32, col(b.border_color));
        let c = [P::new(l, t), P::new(r, t), P::new(r, btm), P::new(l, btm), P::new(l, t)];
        geom::stroke_from(p, &c, 0.0, s, style_of(&b.border_style), n);
    }
    if !b.text.is_empty() {
        // Placed in the whole box (to the pane's edge where it extends),
        // shown where it's on the pane.
        let far = |v: f64| v.clamp(-1e7, 1e7) as f32;
        let rr = Rect::from_min_max(pos2(far(l), far(t)), pos2(far(r), far(btm)));
        let size = match &*b.text_size {
            // Auto fits the text to the box.
            "auto" | "" => (rr.height() * 0.3).clamp(8.0, 14.0),
            s => text_size(s),
        };
        let font = if b.bold {
            theme::semibold(size)
        } else {
            theme::regular(size)
        };
        let wrap = if b.wrap {
            (rr.width() - 8.0).max(10.0)
        } else {
            f32::INFINITY
        };
        let g = layout(p, &b.text, font, col(b.text_color), wrap, align(&b.text_halign));
        let (ax, ay) = (align(&b.text_halign).to_factor(), align(&b.text_valign).to_factor());
        let inner = rr.shrink(4.0);
        let at = pos2(
            inner.left() + (inner.width() - g.size().x) * ax,
            inner.top() + (inner.height() - g.size().y) * ay,
        );
        put(&p.with_clip_rect(shown.intersect(p.clip_rect())), at, g);
    }
}

fn paint_polyline(p: &Painter, m: &Map, pl: &Polyline) {
    let mut pts: Vec<P> = pl
        .points
        .iter()
        .map(|&(x, y)| m.p(x, y, pl.xloc))
        .filter(|q| q.x.is_finite() && q.y.is_finite())
        .collect();
    if pts.len() < 2 {
        return;
    }
    if pl.curved {
        pts = catmull_rom(&pts, pl.closed);
    }
    if pl.closed {
        geom::fill(p, &pts, col(pl.fill_color), &m.near);
        pts.push(pts[0]);
    }
    geom::stroke_from(
        p,
        &pts,
        0.0,
        Stroke::new(pl.line_width as f32, col(pl.line_color)),
        style_of(&pl.line_style),
        &m.near,
    );
}

/// A smooth curve through the points.
fn catmull_rom(pts: &[P], closed: bool) -> Vec<P> {
    let n = pts.len();
    let get = |i: isize| -> P {
        if closed {
            pts[i.rem_euclid(n as isize) as usize]
        } else {
            pts[i.clamp(0, n as isize - 1) as usize]
        }
    };
    let segs = if closed { n } else { n - 1 };
    let mut out = Vec::with_capacity(segs * 12 + 1);
    for i in 0..segs as isize {
        let (p0, p1, p2, p3) = (get(i - 1), get(i), get(i + 1), get(i + 2));
        for k in 0..12 {
            let t = k as f64 / 12.0;
            let (t2, t3) = (t * t, t * t * t);
            let f = |a: f64, b: f64, c: f64, d: f64| {
                0.5 * (2.0 * b
                    + (-a + c) * t
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
                    + (-a + 3.0 * b - 3.0 * c + d) * t3)
            };
            out.push(P::new(f(p0.x, p1.x, p2.x, p3.x), f(p0.y, p1.y, p2.y, p3.y)));
        }
    }
    if !closed {
        out.push(pts[n - 1]);
    }
    out
}

/// How far a label reaches from its point on screen, up and down, in
/// pixels, as `paint_label` draws it (text measured roughly). Autoscale
/// uses it so a label near a pane's edge isn't cut off.
pub(super) fn label_reach(l: &Label, invert: bool) -> (f32, f32) {
    let style = &*l.style;
    let size = text_size(&l.size);
    let shape = matches!(
        style,
        "xcross"
            | "cross"
            | "triangleup"
            | "triangledown"
            | "flag"
            | "circle"
            | "arrowup"
            | "arrowdown"
            | "square"
            | "diamond"
    );
    let marker = size * 0.9;
    let text = if l.text.is_empty() {
        0.0
    } else {
        l.text.lines().count().max(1) as f32 * size * 1.3
    };
    let at_bar = matches!(l.yloc.as_ref(), "abovebar" | "belowbar");
    let (up, down) = if shape {
        let below = (l.yloc.as_ref() == "belowbar" || matches!(style, "triangleup" | "arrowup")) != (at_bar && invert);
        let t = if text > 0.0 { 3.0 + text } else { 0.0 };
        (
            marker / 2.0 + if below { 0.0 } else { t },
            marker / 2.0 + if below { t } else { 0.0 },
        )
    } else if style == "none" || style == "text_outline" {
        (text / 2.0, text / 2.0)
    } else {
        let body = if text > 0.0 { text + size * 0.6 } else { size };
        let tip = 6.0;
        match style {
            "label_up" => (0.0, body + tip),
            "label_left" | "label_right" | "label_center" => (body / 2.0, body / 2.0),
            "label_upper_left" | "label_upper_right" => (0.0, body),
            "label_lower_left" | "label_lower_right" => (body, 0.0),
            _ => (body + tip, 0.0),
        }
    };
    // Above or below a bar, the point sits a little away from it.
    let off = 6.0 + if shape { marker / 2.0 } else { 0.0 };
    let off = match (l.yloc.as_ref(), invert) {
        ("abovebar", false) | ("belowbar", true) => off,
        ("abovebar", true) | ("belowbar", false) => -off,
        _ => 0.0,
    };
    (up + off, down - off)
}

/// Paints a label; returns where it is (for its tooltip).
fn paint_label(p: &Painter, m: &Map, l: &Label) -> Option<Rect> {
    let x = m.x(l.x, l.xloc);
    let style = &*l.style;
    let size = text_size(&l.size);
    // Shape styles: a marker with the text beside it.
    let shape = matches!(
        style,
        "xcross"
            | "cross"
            | "triangleup"
            | "triangledown"
            | "flag"
            | "circle"
            | "arrowup"
            | "arrowdown"
            | "square"
            | "diamond"
    );
    let marker = size * 0.9;
    let y = match &*l.yloc {
        "abovebar" => m
            .bar(l.x, l.xloc)
            .map(|b| m.y.y(b.high) + m.y.up() * (6.0 + if shape { marker / 2.0 } else { 0.0 })),
        "belowbar" => m
            .bar(l.x, l.xloc)
            .map(|b| m.y.y(b.low) - m.y.up() * (6.0 + if shape { marker / 2.0 } else { 0.0 })),
        _ => Some(m.y.y(l.y)),
    };
    let y = y.filter(|y| y.is_finite())?;
    let at = pos2(x, y);
    let (bg, fg) = (col(l.color), col(l.textcolor));
    let font = if l.bold {
        theme::semibold(size)
    } else {
        theme::medium(size)
    };
    let halign = align(&l.textalign);
    if shape || style == "none" || style == "text_outline" {
        let mut hit = Rect::from_center_size(at, vec2(marker, marker));
        if shape {
            paint_marker(p, style, at, marker, bg);
        }
        if !l.text.is_empty() {
            // Text sits away from the bar for markers above or below it
            // (the other way round on an inverted scale).
            let at_bar = matches!(l.yloc.as_ref(), "abovebar" | "belowbar");
            let below =
                (l.yloc.as_ref() == "belowbar" || matches!(style, "triangleup" | "arrowup")) != (at_bar && m.y.invert);
            let g = layout(p, &l.text, font, fg, f32::INFINITY, halign);
            let off = if shape { marker / 2.0 + 3.0 } else { 0.0 };
            let pos = if !shape {
                at - g.size() / 2.0
            } else if below {
                pos2(x - g.size().x / 2.0, y + off)
            } else {
                pos2(x - g.size().x / 2.0, y - off - g.size().y)
            };
            hit = hit.union(Rect::from_min_size(pos, g.size()));
            put(p, pos, g);
        }
        return Some(hit);
    }
    // A bubble with a pointer toward the point.
    let g = layout(p, &l.text, font, fg, f32::INFINITY, halign);
    let pad = vec2(size * 0.5, size * 0.3);
    let body = if l.text.is_empty() {
        vec2(size, size)
    } else {
        g.size() + pad * 2.0
    };
    let tip = 6.0_f32;
    let (anchor, dir) = match style {
        "label_up" => (Align2::CENTER_TOP, vec2(0.0, 1.0)),
        "label_left" => (Align2::LEFT_CENTER, vec2(1.0, 0.0)),
        "label_right" => (Align2::RIGHT_CENTER, vec2(-1.0, 0.0)),
        "label_center" => (Align2::CENTER_CENTER, vec2(0.0, 0.0)),
        "label_upper_left" => (Align2::LEFT_TOP, vec2(0.0, 0.0)),
        "label_upper_right" => (Align2::RIGHT_TOP, vec2(0.0, 0.0)),
        "label_lower_left" => (Align2::LEFT_BOTTOM, vec2(0.0, 0.0)),
        "label_lower_right" => (Align2::RIGHT_BOTTOM, vec2(0.0, 0.0)),
        _ => (Align2::CENTER_BOTTOM, vec2(0.0, -1.0)),
    };
    let r = anchor.anchor_size(at + dir * tip, body);
    p.rect_filled(r, CornerRadius::same(3), bg);
    if dir != vec2(0.0, 0.0) {
        let n = vec2(-dir.y, dir.x) * 5.0;
        let base = at + dir * (tip + 1.0);
        p.add(Shape::convex_polygon(vec![at, base + n, base - n], bg, Stroke::NONE));
    }
    let ax = match &*l.textalign {
        "left" => r.left() + pad.x,
        "right" => r.right() - pad.x - g.size().x,
        _ => r.center().x - g.size().x / 2.0,
    };
    put(p, pos2(ax, r.center().y - g.size().y / 2.0), g);
    Some(r)
}

fn paint_marker(p: &Painter, style: &str, at: Pos2, s: f32, c: Color32) {
    let h = s / 2.0;
    let poly = |pts: Vec<Pos2>| {
        p.add(Shape::convex_polygon(pts, c, Stroke::NONE));
    };
    match style {
        "triangleup" => poly(vec![at + vec2(0.0, -h), at + vec2(h, h), at + vec2(-h, h)]),
        "triangledown" => poly(vec![at + vec2(0.0, h), at + vec2(-h, -h), at + vec2(h, -h)]),
        "arrowup" => {
            poly(vec![at + vec2(0.0, -h), at + vec2(h, 0.0), at + vec2(-h, 0.0)]);
            p.rect_filled(
                Rect::from_center_size(at + vec2(0.0, h * 0.5), vec2(h * 0.7, h)),
                0.0,
                c,
            );
        }
        "arrowdown" => {
            poly(vec![at + vec2(0.0, h), at + vec2(-h, 0.0), at + vec2(h, 0.0)]);
            p.rect_filled(
                Rect::from_center_size(at - vec2(0.0, h * 0.5), vec2(h * 0.7, h)),
                0.0,
                c,
            );
        }
        "circle" => {
            p.circle_filled(at, h, c);
        }
        "square" => {
            p.rect_filled(Rect::from_center_size(at, vec2(s, s)), 0.0, c);
        }
        "diamond" => poly(vec![
            at + vec2(0.0, -h),
            at + vec2(h, 0.0),
            at + vec2(0.0, h),
            at + vec2(-h, 0.0),
        ]),
        "flag" => {
            p.line_segment([at + vec2(-h, h), at + vec2(-h, -h)], Stroke::new(1.5, c));
            poly(vec![at + vec2(-h, -h), at + vec2(h, -h * 0.5), at + vec2(-h, 0.0)]);
        }
        "cross" => {
            let st = Stroke::new(2.0, c);
            p.line_segment([at - vec2(h, 0.0), at + vec2(h, 0.0)], st);
            p.line_segment([at - vec2(0.0, h), at + vec2(0.0, h)], st);
        }
        _ => {
            let st = Stroke::new(2.0, c);
            p.line_segment([at - vec2(h, h), at + vec2(h, h)], st);
            p.line_segment([at + vec2(-h, h), at + vec2(h, -h)], st);
        }
    }
}

/// What the legend's first row takes at the top of a pane.
const LEGEND_ROOM: f32 = 32.0;

/// Paints a table in its corner of the pane; returns the tooltip of the
/// cell under `hover`, if it has one. In a pane of its own (`below`), one
/// sized to fill the pane stays below the legend.
#[allow(clippy::needless_range_loop)]
fn paint_table(p: &Painter, pane: Rect, t: &Table, hover: Option<Pos2>, below: bool) -> Option<Arc<str>> {
    let (cols, rows) = (t.columns, t.rows);
    if cols == 0 || rows == 0 || t.cells.len() < cols * rows {
        return None;
    }
    // Merges, kept inside the table; the cells a merge covers (other than
    // its top left) aren't drawn.
    let merged: Vec<(usize, usize, usize, usize)> = t
        .merged
        .iter()
        .filter(|m| m.0 < cols && m.1 < rows)
        .map(|&(c0, r0, c1, r1)| (c0, r0, c1.min(cols - 1).max(c0), r1.min(rows - 1).max(r0)))
        .collect();
    let merge_at = |c: usize, r: usize| merged.iter().find(|m| (m.0, m.1) == (c, r)).copied();
    let skip = |c: usize, r: usize| {
        merged
            .iter()
            .any(|&(c0, r0, c1, r1)| (c0..=c1).contains(&c) && (r0..=r1).contains(&r) && (c, r) != (c0, r0))
    };
    let pad = vec2(6.0, 3.0);
    // Cells don't wrap: lines break only where the text does.
    let text = |c: &TableCell, shrink: f32| {
        (!c.text.is_empty()).then(|| {
            let size = text_size(&c.text_size) * shrink;
            let font = if c.bold {
                theme::semibold(size)
            } else {
                theme::regular(size)
            };
            layout(
                p,
                &c.text,
                font,
                col(c.text_color),
                f32::INFINITY,
                align(&c.text_halign),
            )
        })
    };
    let mut galleys: Vec<_> = t.cells.iter().map(|c| text(c, 1.0)).collect();
    // A cell's size: fixed ones are % of the pane.
    let size_of = |k: usize| {
        let cell = &t.cells[k];
        let text = galleys[k].as_ref().map(|g| g.size() + pad * 2.0).unwrap_or(Vec2::ZERO);
        vec2(
            if cell.width > 0.0 {
                pane.width() * cell.width as f32 / 100.0
            } else {
                text.x
            },
            if cell.height > 0.0 {
                pane.height() * cell.height as f32 / 100.0
            } else {
                text.y
            },
        )
    };
    let mut w = vec![0.0_f32; cols];
    let mut h = vec![0.0_f32; rows];
    for r in 0..rows {
        for c in 0..cols {
            if skip(c, r) {
                continue;
            }
            let s = size_of(r * cols + c);
            // A merged cell spreads over its columns and rows (below).
            match merge_at(c, r) {
                Some((_, _, c1, r1)) => {
                    if c1 == c {
                        w[c] = w[c].max(s.x);
                    }
                    if r1 == r {
                        h[r] = h[r].max(s.y);
                    }
                }
                None => {
                    w[c] = w[c].max(s.x);
                    h[r] = h[r].max(s.y);
                }
            }
        }
    }
    // What a merged cell needs beyond its columns' and rows' own sizes is
    // shared among them.
    for &(c0, r0, c1, r1) in &merged {
        let s = size_of(r0 * cols + c0);
        let (have_w, have_h) = (w[c0..=c1].iter().sum::<f32>(), h[r0..=r1].iter().sum::<f32>());
        if s.x > have_w {
            let more = (s.x - have_w) / (c1 - c0 + 1) as f32;
            w[c0..=c1].iter_mut().for_each(|v| *v += more);
        }
        if s.y > have_h {
            let more = (s.y - have_h) / (r1 - r0 + 1) as f32;
            h[r0..=r1].iter_mut().for_each(|v| *v += more);
        }
    }
    let (tw, mut th) = (w.iter().sum::<f32>(), h.iter().sum::<f32>());
    let room = pane.height() - LEGEND_ROOM - 10.0;
    let sized = || t.cells.iter().any(|c| c.height > 0.0);
    if below && th > room && room > 0.0 && t.position.starts_with("bottom") && sized() {
        h.iter_mut().for_each(|v| *v *= room / th);
        th = room;
    }
    // Rows too thin for their text get smaller text.
    if below {
        for k in 0..cols * rows {
            let Some(have) = galleys[k].as_ref().map(|g| g.size().y) else {
                continue;
            };
            if h[k / cols] < have && merge_at(k % cols, k / cols).is_none() {
                galleys[k] = text(&t.cells[k], (h[k / cols] / have).max(0.5));
            }
        }
    }
    if tw <= 0.0 || th <= 0.0 {
        return None;
    }
    let margin = 10.0;
    let (vert, horz) = t.position.split_once('_').unwrap_or(("top", "right"));
    let x0 = match horz {
        "left" => pane.left() + margin,
        "center" => pane.center().x - tw / 2.0,
        _ => pane.right() - margin - tw,
    };
    let y0 = match vert {
        "top" => pane.top() + margin,
        "middle" => pane.center().y - th / 2.0,
        _ => pane.bottom() - margin - th,
    };
    let frame = Rect::from_min_size(pos2(x0, y0), vec2(tw, th));
    p.rect_filled(frame, CornerRadius::ZERO, col(t.bgcolor));
    let xs: Vec<f32> = std::iter::once(x0)
        .chain(w.iter().scan(x0, |a, v| {
            *a += v;
            Some(*a)
        }))
        .collect();
    let ys: Vec<f32> = std::iter::once(y0)
        .chain(h.iter().scan(y0, |a, v| {
            *a += v;
            Some(*a)
        }))
        .collect();
    let border = (t.border_width > 0.0 && t.border_color & 0xFF != 0)
        .then(|| Stroke::new(t.border_width as f32, col(t.border_color)));
    let mut tip = None;
    for r in 0..rows {
        for c in 0..cols {
            if skip(c, r) {
                continue;
            }
            let k = r * cols + c;
            let (c1, r1) = merge_at(c, r).map(|m| (m.2, m.3)).unwrap_or((c, r));
            let cr = Rect::from_min_max(pos2(xs[c], ys[r]), pos2(xs[c1 + 1], ys[r1 + 1]));
            let cell = &t.cells[k];
            p.rect_filled(cr, CornerRadius::ZERO, col(cell.bgcolor));
            if let Some(b) = border {
                p.rect_stroke(cr, CornerRadius::ZERO, b, StrokeKind::Inside);
            }
            if let Some(g) = galleys[k].clone() {
                let inner = cr.shrink2(pad);
                let at = pos2(
                    inner.left() + (inner.width() - g.size().x) * align(&cell.text_halign).to_factor(),
                    inner.top() + (inner.height() - g.size().y) * align(&cell.text_valign).to_factor(),
                );
                put(&p.with_clip_rect(cr.intersect(p.clip_rect())), at, g);
            }
            if !cell.tooltip.is_empty() && hover.is_some_and(|h| cr.contains(h)) {
                tip = Some(cell.tooltip.clone());
            }
        }
    }
    if t.frame_width > 0.0 && t.frame_color & 0xFF != 0 {
        p.rect_stroke(
            frame,
            CornerRadius::ZERO,
            Stroke::new(t.frame_width as f32, col(t.frame_color)),
            StrokeKind::Inside,
        );
    }
    tip
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_sizes() {
        assert_eq!(text_size("huge"), 24.0);
        assert_eq!(text_size("14"), 14.0);
    }

    fn shapes(d: &Drawings, bars: &[Bar]) -> Vec<Shape> {
        let ctx = egui::Context::default();
        theme::install_fonts(&ctx, theme::FONTS[0].name);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 200.0));
            let x = XMap {
                right: 300.0,
                right_index: (bars.len() - 1) as f64,
                bar_w: 8.0,
            };
            let y = YMap {
                top: 0.0,
                bottom: 200.0,
                lo: 0.0,
                hi: 200.0,
                log: false,
                invert: false,
            };
            paint(ui.painter(), d, bars, &x, &y, rect, Which::All);
        });
        out.textures_delta.clear();
        out.shapes.into_iter().map(|c| c.shape).collect()
    }

    fn daily(n: usize) -> Vec<Bar> {
        (0..n as i64)
            .map(|i| Bar {
                time: 1_700_006_400_000 + i * 86_400_000,
                open: 100.0,
                high: 110.0,
                low: 90.0,
                close: 100.0,
                quote_volume: None,
                volume: 1.0,
            })
            .collect()
    }

    fn line(x1: i64, y1: f64, x2: i64, y2: f64, xloc: XLoc, extend: &str, style: &str) -> Line {
        Line {
            x1,
            y1,
            x2,
            y2,
            xloc,
            extend: extend.into(),
            color: 0xFF00_00FF,
            style: style.into(),
            width: 1.0,
            overlay: false,
        }
    }

    /// Every end point of the line segments painted.
    fn ends(shapes: &[Shape]) -> Vec<Pos2> {
        shapes
            .iter()
            .flat_map(|s| match s {
                Shape::LineSegment { points, .. } => points.to_vec(),
                Shape::Path(p) => p.points.clone(),
                _ => Vec::new(),
            })
            .collect()
    }

    /// Issue #124: `line.new(time, low, time + 1, low, xloc.bar_time,
    /// extend.right, …)` on daily bars is a level ray to the right, not a
    /// vertical line.
    #[test]
    fn a_ray_one_millisecond_long_is_level() {
        let bars = daily(30);
        let t = bars[29].time;
        let d = Drawings {
            lines: vec![line(t, 90.0, t + 1, 90.0, XLoc::BarTime, "right", "dashed")],
            ..Default::default()
        };
        let pts = ends(&shapes(&d, &bars));
        assert!(!pts.is_empty());
        let y = pts[0].y;
        assert!(pts.iter().all(|p| (p.y - y).abs() < 1e-3), "{pts:?}");
        assert!(pts.iter().any(|p| p.x >= 400.0) && pts.iter().all(|p| p.x >= 299.0));
        // The same by bar index, and drawn right to left: the ray goes on
        // through the second point (leftward), as Pine's docs say.
        let d = Drawings {
            lines: vec![line(29, 90.0, 28, 90.0, XLoc::BarIndex, "right", "solid")],
            ..Default::default()
        };
        let pts = ends(&shapes(&d, &bars));
        assert!(pts.iter().any(|p| p.x <= 0.0) && pts.iter().all(|p| p.x <= 300.0 + 1e-3));
    }

    /// A steep dashed line reaching far off the pane is dashed only on it.
    #[test]
    fn far_reaching_dashes_stay_on_the_pane() {
        let bars = daily(30);
        let t = bars[29].time;
        let d = Drawings {
            lines: vec![line(t, 90.0, t + 1, 1e9, XLoc::BarTime, "both", "dashed")],
            ..Default::default()
        };
        let s = shapes(&d, &bars);
        assert!(!s.is_empty() && s.len() < 100, "{} shapes", s.len());
    }

    #[test]
    fn curves_pass_through_their_points() {
        let pts = [P::new(0.0, 0.0), P::new(10.0, 10.0), P::new(20.0, 0.0)];
        let c = catmull_rom(&pts, false);
        assert_eq!(c[0], pts[0]);
        assert_eq!(c[12], pts[1]);
        assert_eq!(*c.last().unwrap(), pts[2]);
    }
}
