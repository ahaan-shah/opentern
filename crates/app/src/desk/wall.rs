//! What a blank desk shows: Opentern's bird and name as a drawing on a
//! drafting board. A grid of dots, the letters in outline over their
//! guides, and the logo in its construction lines, all drawn on as it
//! opens. The dots wake near a held piece.

use crate::motion;
use crate::shell::{CARD_R, GAP};
use crate::theme::Theme;
use egui::{Color32, CornerRadius, Id, Painter, Pos2, Rect, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use std::sync::OnceLock;

/// Between dots, and how many of them make a square of the board.
const STEP: f32 = 24.0;
const MAJOR: i32 = 5;

const FONT: &[u8] = include_bytes!("../../assets/fonts/InterDisplay-SemiBold.ttf");

/// The name's letters as closed lines, in ems: x from its left edge, y down
/// from the baseline.
struct Letters {
    /// Each letter's lines.
    each: Vec<Vec<Vec<Pos2>>>,
    /// Corners and the ends of curves, for the little nodes.
    nodes: Vec<Vec<Pos2>>,
    width: f32,
    x_height: f32,
    cap: f32,
    foot: f32,
}

#[derive(Default)]
struct Pen {
    lines: Vec<Vec<Pos2>>,
    x: f32,
    at: Pos2,
}

impl Pen {
    fn to(&mut self, p: Pos2) {
        self.at = p;
        if let Some(l) = self.lines.last_mut() {
            l.push(p);
        }
    }

    fn map(&self, x: f32, y: f32) -> Pos2 {
        pos2(self.x + x, -y)
    }

    fn curve(&mut self, n: usize, f: impl Fn(f32) -> Pos2) {
        for k in 1..=n {
            self.to(f(k as f32 / n as f32));
        }
    }
}

impl skrifa::outline::OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.lines.push(Vec::new());
        self.to(self.map(x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.to(self.map(x, y));
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (a, b, c) = (self.at, self.map(cx, cy), self.map(x, y));
        self.curve(5, |t| {
            let (p, q) = (a.lerp(b, t), b.lerp(c, t));
            p.lerp(q, t)
        });
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let (a, b, c, d) = (self.at, self.map(ax, ay), self.map(bx, by), self.map(x, y));
        self.curve(8, |t| {
            let (p, q, r) = (a.lerp(b, t), b.lerp(c, t), c.lerp(d, t));
            p.lerp(q, t).lerp(q.lerp(r, t), t)
        });
    }

    fn close(&mut self) {
        if let Some(l) = self.lines.last_mut()
            && let Some(first) = l.first().copied()
            && l.last().is_some_and(|p| p.distance(first) > 1e-4)
        {
            l.push(first);
        }
    }
}

fn letters() -> &'static Letters {
    static ALL: OnceLock<Letters> = OnceLock::new();
    ALL.get_or_init(|| {
        use skrifa::MetadataProvider;
        use skrifa::instance::{LocationRef, Size};
        use skrifa::outline::DrawSettings;
        let mut out = Letters {
            each: Vec::new(),
            nodes: Vec::new(),
            width: 1.0,
            x_height: 0.55,
            cap: 0.73,
            foot: 0.2,
        };
        let Ok(font) = skrifa::FontRef::new(FONT) else {
            return out;
        };
        let (one, plain) = (Size::new(1.0), LocationRef::default());
        let (map, shapes) = (font.charmap(), font.outline_glyphs());
        let wide = font.glyph_metrics(one, plain);
        let m = font.metrics(one, plain);
        out.x_height = m.x_height.unwrap_or(out.x_height);
        out.cap = m.cap_height.unwrap_or(out.cap);
        let mut x = 0.0;
        for c in "Opentern".chars() {
            let Some(g) = map.map(c) else { continue };
            let mut pen = Pen { x, ..Pen::default() };
            if let Some(shape) = shapes.get(g) {
                let _ = shape.draw(DrawSettings::unhinted(one, plain), &mut pen);
            }
            // A touch closer than the font sets it, as large titles are.
            x += wide.advance_width(g).unwrap_or(0.6) - 0.012;
            out.nodes.push(pen.lines.iter().flat_map(|l| nodes(l)).collect());
            out.each.push(pen.lines);
        }
        // From ink to ink.
        let all = || out.each.iter().flatten().flatten();
        let (left, right) = all().fold((f32::MAX, 0.0_f32), |(a, b), p| (a.min(p.x), b.max(p.x)));
        out.foot = all().fold(0.0_f32, |a, p| a.max(p.y));
        out.width = right - left;
        let shift = |p: &mut Pos2| p.x -= left;
        out.each.iter_mut().flatten().flatten().for_each(shift);
        out.nodes.iter_mut().flatten().for_each(shift);
        out
    })
}

/// A closed line's corners, and where its curves turn back (its furthest
/// points each way).
fn nodes(l: &[Pos2]) -> Vec<Pos2> {
    let n = l.len().saturating_sub(1);
    let mut out: Vec<Pos2> = Vec::new();
    for k in 0..n {
        let (a, b, c) = (l[(k + n - 1) % n], l[k], l[(k + 1) % n]);
        let (u, v) = ((b - a).normalized(), (c - b).normalized());
        let turn = u.dot(v).clamp(-1.0, 1.0).acos().to_degrees();
        if turn > 34.0 {
            out.push(b);
        }
    }
    if out.is_empty() {
        let by = |f: fn(&Pos2) -> f32| {
            let least = l.iter().min_by(|a, b| f(a).total_cmp(&f(b)));
            least.copied()
        };
        let ends = [by(|p| p.x), by(|p| -p.x), by(|p| p.y), by(|p| -p.y)];
        out.extend(ends.into_iter().flatten());
    }
    out
}

/// How far a part of the drawing has come: it starts at `from` seconds and
/// takes `long`.
fn part(since: f32, from: f32, long: f32) -> f32 {
    motion::ease_in_out(((since - from) / long).clamp(0.0, 1.0))
}

/// All drawn by then.
const DRAWN: f32 = 1.5;

/// `hand`: where a piece is held; `since`: seconds since it opened; `k`: how
/// much of the wall there is; `bare`: how much of the name.
pub(super) fn wall(ui: &Ui, t: &Theme, desk: Rect, hand: Option<Pos2>, since: f32, k: f32, bare: f32) {
    if k <= 0.0 {
        return;
    }
    if since < DRAWN {
        ui.ctx().request_repaint();
    }
    let r = desk.shrink(GAP);
    let p = ui.painter().with_clip_rect(r);
    let round = CornerRadius::same(CARD_R as u8);
    p.rect_filled(r, round, motion::with_alpha(t.bg, k));
    let c = r.center() - vec2(0.0, r.height() * 0.09);
    // Daylight on the board, from its middle.
    let light = |far: Vec2, ink: Color32, a: f32| {
        p.image(
            glow(ui.ctx()).id(),
            Rect::from_center_size(c, far * 2.0),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            motion::with_alpha(ink, a * k),
        );
    };
    let far = vec2(r.width() * 0.62, r.height() * 0.95);
    light(far, t.accent, if t.dark { 1.0 } else { 0.9 });
    light(
        far * 0.55,
        motion::lerp_color(t.accent, t.text, 0.45),
        if t.dark { 0.75 } else { 0.4 },
    );
    board(&p, t, r, hand, k);
    if bare > 0.0 {
        let size = (r.width() * 0.115).min(r.height() * 0.23).clamp(36.0, 150.0);
        name(ui, &p, t, c, size, since, bare);
    }
    p.rect_stroke(
        r,
        round,
        Stroke::new(1.0, motion::with_alpha(t.border, 0.8 * k)),
        StrokeKind::Inside,
    );
}

/// The board: dots, a fine line and a cross at every fifth.
fn board(p: &Painter, t: &Theme, r: Rect, hand: Option<Pos2>, k: f32) {
    let half = |len: f32| (len / 2.0 / STEP).floor() as i32;
    let (nx, ny) = (half(r.width()), half(r.height()));
    let c = r.center();
    let ink = motion::lerp_color(t.text3, t.accent, 0.35);
    let fine = Stroke::new(1.0, motion::with_alpha(ink, 0.07 * k));
    for i in (-nx..=nx).filter(|i| i % MAJOR == 0) {
        p.vline(c.x + i as f32 * STEP, r.y_range(), fine);
    }
    for j in (-ny..=ny).filter(|j| j % MAJOR == 0) {
        p.hline(r.x_range(), c.y + j as f32 * STEP, fine);
    }
    for i in -nx..=nx {
        for j in -ny..=ny {
            let mut at = c + vec2(i as f32, j as f32) * STEP;
            let cross = i % MAJOR == 0 && j % MAJOR == 0;
            let mut a = if cross { 0.5 } else { 0.24 };
            let mut size = 0.9;
            let mut dot = ink;
            if let Some(h) = hand {
                // Drawn a little to the piece in the hand.
                let d = h - at;
                let near = (1.0 - d.length() / 230.0).max(0.0).powi(2);
                at += d * near * 0.16;
                size += near * 0.9;
                a += 0.55 * near;
                dot = motion::lerp_color(ink, t.accent, near);
            }
            let dot = motion::with_alpha(dot, a.min(1.0) * k);
            if cross {
                let line = Stroke::new(1.0, dot);
                p.hline(at.x - 3.5..=at.x + 3.5, at.y, line);
                p.vline(at.x, at.y - 3.5..=at.y + 3.5, line);
            } else {
                p.circle_filled(at, size, dot);
            }
        }
    }
}

/// The bird over the name, both in their construction lines.
fn name(ui: &Ui, p: &Painter, t: &Theme, c: Pos2, size: f32, since: f32, k: f32) {
    let l = letters();
    let mark = size * 0.92;
    let gap = size * 0.42;
    let tall = mark + gap + size * (l.cap + l.foot);
    let top = c.y - tall / 2.0;
    let base = top + mark + gap + size * l.cap;
    let left = c.x - l.width * size / 2.0;
    let right = left + l.width * size;

    let guide = |a: f32| Stroke::new(1.0, motion::with_alpha(t.accent, a * k));
    // The name's guides grow out from the middle.
    let grow = part(since, 0.0, 0.55);
    let reach = (l.width * size / 2.0 + size * 0.62) * grow;
    for (y, a) in [(0.0, 0.5), (l.x_height, 0.3), (l.cap, 0.4), (-l.foot, 0.22)] {
        let y = base - y * size;
        let ends = [pos2(c.x - reach, y), pos2(c.x + reach, y)];
        if a > 0.35 {
            p.line_segment(ends, guide(a));
        } else {
            p.extend(egui::Shape::dashed_line(&ends, guide(a), 5.0, 4.0));
        }
        for e in ends {
            p.circle_stroke(e, 2.2, guide(a * 1.4));
        }
    }
    let up = size * (l.cap + 0.24) * grow;
    let down = size * (l.foot + 0.34) * grow;
    for x in [left, right] {
        p.extend(egui::Shape::dashed_line(
            &[pos2(x, base - up), pos2(x, base + down)],
            guide(0.3),
            5.0,
            4.0,
        ));
    }
    // How wide it is, under it.
    let y = base + size * (l.foot + 0.24);
    let half = (l.width * size / 2.0) * part(since, 0.35, 0.5);
    p.hline(c.x - half..=c.x + half, y, guide(0.55));
    for (x, way) in [(c.x - half, 1.0), (c.x + half, -1.0)] {
        for dy in [-3.0, 3.0] {
            p.line_segment([pos2(x, y), pos2(x + 6.0 * way, y + dy)], guide(0.55));
        }
    }

    // The letters: filled softly from above, then their lines.
    let fill = part(since, 0.75, 0.6);
    if fill > 0.0 {
        let tex = ink(ui.ctx());
        let area = Rect::from_min_max(pos2(left, base - l.cap * size), pos2(right, base + l.foot * size));
        let area = area.expand2(vec2(PAD * size, PAD * size));
        let mut m = egui::Mesh::with_texture(tex.id());
        let shade = |a: f32| motion::with_alpha(motion::lerp_color(t.text, t.accent, 0.25), a * fill * k);
        let (hi, lo) = (shade(if t.dark { 0.34 } else { 0.26 }), shade(0.07));
        for (at, uv, c) in [
            (area.left_top(), pos2(0.0, 0.0), hi),
            (area.right_top(), pos2(1.0, 0.0), hi),
            (area.right_bottom(), pos2(1.0, 1.0), lo),
            (area.left_bottom(), pos2(0.0, 1.0), lo),
        ] {
            m.vertices.push(egui::epaint::Vertex { pos: at, uv, color: c });
        }
        m.indices = vec![0, 1, 2, 0, 2, 3];
        p.add(egui::Shape::mesh(m));
    }
    let place = |q: &Pos2| pos2(left + q.x * size, base + q.y * size);
    let edge = Stroke::new(
        1.5,
        motion::with_alpha(motion::lerp_color(t.text, t.accent, 0.12), 0.92 * k),
    );
    for (i, lines) in l.each.iter().enumerate() {
        let go = part(since, 0.12 + i as f32 * 0.06, 0.7);
        for line in lines {
            let pts: Vec<Pos2> = line.iter().map(place).collect();
            if go >= 1.0 {
                p.add(egui::Shape::closed_line(pts[..pts.len() - 1].to_vec(), edge));
            } else if go > 0.0 {
                p.add(egui::Shape::line(first_part(&pts, go), edge));
            }
        }
        let pop = part(since, 0.7 + i as f32 * 0.05, 0.3);
        if pop > 0.0 {
            for n in &l.nodes[i] {
                let r = Rect::from_center_size(place(n), Vec2::splat(4.6 * pop));
                p.rect_filled(r, 0.0, motion::with_alpha(t.bg, k));
                p.rect_stroke(r, 0.0, guide(0.95 * pop), StrokeKind::Inside);
            }
        }
    }

    // The bird: its square, the circle in it and the lines through both.
    let o = pos2(c.x, top + mark / 2.0);
    let come = part(since, 0.1, 0.5);
    let far = mark * 0.86 * come;
    p.extend(egui::Shape::dashed_line(
        &[o - vec2(far, 0.0), o + vec2(far, 0.0)],
        guide(0.3),
        5.0,
        4.0,
    ));
    p.extend(egui::Shape::dashed_line(
        &[o - vec2(0.0, far.min(mark * 0.7)), o + vec2(0.0, far.min(mark * 0.66))],
        guide(0.3),
        5.0,
        4.0,
    ));
    let ring = mark * 0.64;
    let turn = std::f32::consts::TAU * come;
    let arc: Vec<Pos2> = (0..=64)
        .map(|n| {
            let a = -std::f32::consts::FRAC_PI_2 + turn * n as f32 / 64.0;
            o + vec2(a.cos(), a.sin()) * ring
        })
        .collect();
    p.add(egui::Shape::line(arc, guide(0.38)));
    let b = Rect::from_center_size(o, Vec2::splat(mark * 1.1));
    let arm = mark * 0.13 * come;
    for (q, way) in [
        (b.left_top(), vec2(1.0, 1.0)),
        (b.right_top(), vec2(-1.0, 1.0)),
        (b.right_bottom(), vec2(-1.0, -1.0)),
        (b.left_bottom(), vec2(1.0, -1.0)),
    ] {
        let line = guide(0.8);
        p.line_segment([q, q + vec2(arm * way.x, 0.0)], line);
        p.line_segment([q, q + vec2(0.0, arm * way.y)], line);
    }
    let seen = part(since, 0.2, 0.5);
    let logo = crate::settings::app_logo(ui.ctx());
    p.image(
        logo.id(),
        Rect::from_center_size(o, Vec2::splat(mark * 0.86 * motion::lerp(0.9, 1.0, seen))),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        motion::with_alpha(Color32::WHITE, seen * k),
    );
}

/// The start of a line, `share` of its length.
fn first_part(l: &[Pos2], share: f32) -> Vec<Pos2> {
    let long: f32 = l.windows(2).map(|w| w[0].distance(w[1])).sum();
    let mut left = long * share;
    let mut out = vec![l[0]];
    for w in l.windows(2) {
        let d = w[0].distance(w[1]);
        if d >= left {
            out.push(w[0].lerp(w[1], left / d.max(1e-6)));
            break;
        }
        out.push(w[1]);
        left -= d;
    }
    out
}

/// Room round the letters in their picture, in ems.
const PAD: f32 = 0.04;

/// The letters filled in, white (shaded where they're drawn).
fn ink(ctx: &egui::Context) -> egui::TextureHandle {
    use resvg::tiny_skia as sk;
    let id = Id::new("desk-letters");
    if let Some(tex) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return tex;
    }
    const EM: f32 = 260.0;
    let l = letters();
    let size = [
        ((l.width + 2.0 * PAD) * EM).ceil().max(1.0) as usize,
        ((l.cap + l.foot + 2.0 * PAD) * EM).ceil().max(1.0) as usize,
    ];
    let mut img = egui::ColorImage::filled(size, Color32::TRANSPARENT);
    let mut b = sk::PathBuilder::new();
    for line in l.each.iter().flatten() {
        let at = |p: &Pos2| ((p.x + PAD) * EM, (p.y + l.cap + PAD) * EM);
        for (k, q) in line.iter().enumerate() {
            let (x, y) = at(q);
            if k == 0 { b.move_to(x, y) } else { b.line_to(x, y) }
        }
        b.close();
    }
    if let (Some(path), Some(mut pm)) = (b.finish(), sk::Pixmap::new(size[0] as u32, size[1] as u32)) {
        let mut paint = sk::Paint::default();
        paint.set_color_rgba8(255, 255, 255, 255);
        paint.anti_alias = true;
        pm.fill_path(&path, &paint, sk::FillRule::Winding, sk::Transform::identity(), None);
        img = egui::ColorImage::from_rgba_premultiplied(size, pm.data());
    }
    let tex = ctx.load_texture("desk-letters", img, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}

/// A soft round light, white (tinted where it's drawn). Its steps are
/// scattered: a plain fade this faint shows as rings on a dark screen.
fn glow(ctx: &egui::Context) -> egui::TextureHandle {
    let id = Id::new("desk-glow");
    if let Some(tex) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return tex;
    }
    const N: usize = 512;
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut img = egui::ColorImage::filled([N, N], Color32::TRANSPARENT);
    for (i, px) in img.pixels.iter_mut().enumerate() {
        let half = N as f32 / 2.0;
        let d = vec2((i % N) as f32 - half, (i / N) as f32 - half).length() / half;
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let noise = (seed >> 40) as f32 / (1u64 << 24) as f32;
        let a = (1.0 - d).max(0.0);
        let a = a * a * (3.0 - 2.0 * a) * 0.12 * 255.0;
        *px = Color32::from_white_alpha((a + noise) as u8);
    }
    let tex = ctx.load_texture("desk-glow", img, egui::TextureOptions::NEAREST);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_has_its_eight_letters() {
        let l = letters();
        assert_eq!((l.each.len(), l.nodes.len()), (8, 8));
        assert!(l.each.iter().all(|x| !x.is_empty()) && l.nodes.iter().all(|x| !x.is_empty()));
        assert!(l.width > 3.5 && l.width < 6.0, "{}", l.width);
        assert!(l.cap > l.x_height && l.foot > 0.1);
    }
}
