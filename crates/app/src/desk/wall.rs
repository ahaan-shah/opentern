//! What a blank desk shows: Opentern's bird and name as a drawing on a
//! drafting board. A grid of dots, and the logo in its construction lines
//! over the name: a pen draws the letters as it opens, then they fill up
//! from their feet. The dots wake near a held piece.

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
    width: f32,
    cap: f32,
    foot: f32,
}

#[derive(Default)]
struct Pen {
    lines: Vec<Vec<Pos2>>,
    x: f32,
    /// The font's units in an em.
    em: f32,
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
        pos2(self.x + x / self.em, -y / self.em)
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
        self.curve(14, |t| {
            let (p, q) = (a.lerp(b, t), b.lerp(c, t));
            p.lerp(q, t)
        });
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let (a, b, c, d) = (self.at, self.map(ax, ay), self.map(bx, by), self.map(x, y));
        self.curve(18, |t| {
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
            width: 1.0,
            cap: 0.73,
            foot: 0.2,
        };
        let Ok(font) = skrifa::FontRef::new(FONT) else {
            return out;
        };
        // (In the font's own units: at a size of 1 its points are rounded to
        // 64ths of an em, and the curves come out lumpy.)
        let (own, plain) = (Size::unscaled(), LocationRef::default());
        let (map, shapes) = (font.charmap(), font.outline_glyphs());
        let wide = font.glyph_metrics(own, plain);
        let m = font.metrics(own, plain);
        let em = f32::from(m.units_per_em.max(1));
        out.cap = m.cap_height.map_or(out.cap, |c| c / em);
        let mut x = 0.0;
        for c in "Opentern".chars() {
            let Some(g) = map.map(c) else { continue };
            let mut pen = Pen {
                x,
                em,
                ..Pen::default()
            };
            if let Some(shape) = shapes.get(g) {
                let _ = shape.draw(DrawSettings::unhinted(own, plain), &mut pen);
            }
            // A touch closer than the font sets it, as large titles are.
            x += wide.advance_width(g).map_or(0.6, |w| w / em) - 0.012;
            out.each.push(pen.lines);
        }
        // From ink to ink.
        let all = || out.each.iter().flatten().flatten();
        let (left, right) = all().fold((f32::MAX, 0.0_f32), |(a, b), p| (a.min(p.x), b.max(p.x)));
        out.foot = all().fold(0.0_f32, |a, p| a.max(p.y));
        out.width = right - left;
        let shift = |p: &mut Pos2| p.x -= left;
        out.each.iter_mut().flatten().flatten().for_each(shift);
        out
    })
}

/// How far a part of the drawing has come: it starts at `from` seconds and
/// takes `long`.
fn part(since: f32, from: f32, long: f32) -> f32 {
    motion::ease_in_out(((since - from) / long).clamp(0.0, 1.0))
}

/// All drawn by then.
const DRAWN: f32 = 1.7;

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
    // A light theme's board is white paper: its grey ground looked murky
    // under the green.
    let paper = if t.dark {
        t.bg
    } else {
        motion::lerp_color(t.card, Color32::WHITE, 0.6)
    };
    p.rect_filled(r, round, motion::with_alpha(paper, k));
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
    if t.dark {
        light(far, t.accent, 1.0);
        light(far * 0.55, motion::lerp_color(t.accent, t.text, 0.45), 0.75);
    } else {
        light(far, t.accent, 0.55);
    }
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
    let ink = motion::lerp_color(t.text3, t.accent, if t.dark { 0.35 } else { 0.2 });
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

/// A line that fades out towards both ends.
fn guide(p: &Painter, a: Pos2, b: Pos2, ink: Color32) {
    let side = (b - a).normalized().rot90() * 0.5;
    let mut m = egui::Mesh::default();
    for (at, on) in [(0.0, 0.0), (0.3, 1.0), (0.7, 1.0), (1.0, 0.0)] {
        let q = a.lerp(b, at);
        let ink = motion::with_alpha(ink, on);
        m.colored_vertex(q - side, ink);
        m.colored_vertex(q + side, ink);
    }
    for n in 0..3 {
        let k = n * 2;
        m.add_triangle(k, k + 1, k + 2);
        m.add_triangle(k + 1, k + 2, k + 3);
    }
    p.add(egui::Shape::mesh(m));
}

/// The bird over the name.
fn name(ui: &Ui, p: &Painter, t: &Theme, c: Pos2, size: f32, since: f32, k: f32) {
    let l = letters();
    let mark = size * 0.98;
    let gap = size * 0.46;
    let tall = mark + gap + size * (l.cap + l.foot);
    let top = c.y - tall / 2.0;
    let base = top + mark + gap + size * l.cap;
    let left = c.x - l.width * size / 2.0;
    let right = left + l.width * size;

    // What the letters stand on and reach up to, growing out from the
    // middle and out of sight before their ends.
    let line = |a: f32| motion::with_alpha(t.accent, a * k);
    let grow = part(since, 0.0, 0.6);
    let reach = l.width * size * 0.82 * grow;
    for (y, a) in [(0.0, 0.6), (l.cap, 0.32)] {
        let y = base - y * size;
        guide(p, pos2(c.x - reach, y), pos2(c.x + reach, y), line(a));
    }

    // The letters: the pen's line, then solid from their feet up.
    let fill = part(since, 0.7, 0.85);
    let place = |q: &Pos2| pos2(left + q.x * size, base + q.y * size);
    let pen = motion::lerp_color(t.text, t.accent, 0.5);
    let pen = Stroke::new(1.25, motion::with_alpha(pen, 0.95 * (1.0 - fill) * k));
    if fill < 1.0 {
        for (i, lines) in l.each.iter().enumerate() {
            let go = part(since, 0.08 + i as f32 * 0.06, 0.65);
            for line in lines {
                let pts: Vec<Pos2> = line.iter().map(place).collect();
                if go >= 1.0 {
                    p.add(egui::Shape::closed_line(pts[..pts.len() - 1].to_vec(), pen));
                } else if go > 0.0 {
                    p.add(egui::Shape::line(first_part(&pts, go), pen));
                }
            }
        }
    }
    if fill > 0.0 {
        let tex = ink(ui.ctx());
        let area = Rect::from_min_max(pos2(left, base - l.cap * size), pos2(right, base + l.foot * size));
        let area = area.expand2(vec2(PAD * size, PAD * size));
        let shade = |v: f32| {
            let deep = motion::lerp_color(t.text, t.accent, if t.dark { 0.62 } else { 0.8 });
            motion::with_alpha(motion::lerp_color(t.text, deep, v), 0.9 * k)
        };
        // Its top edge is soft while it rises.
        const SOFT: f32 = 0.3;
        let level = 1.0 - fill * (1.0 + SOFT);
        let mut m = egui::Mesh::with_texture(tex.id());
        for (n, v) in [level.max(0.0), (level + SOFT).clamp(0.0, 1.0), 1.0]
            .into_iter()
            .enumerate()
        {
            let on = ((v - level) / SOFT).clamp(0.0, 1.0);
            let color = motion::with_alpha(shade(v), on);
            let y = motion::lerp(area.top(), area.bottom(), v);
            for (x, u) in [(area.left(), 0.0), (area.right(), 1.0)] {
                m.vertices.push(egui::epaint::Vertex {
                    pos: pos2(x, y),
                    uv: pos2(u, v),
                    color,
                });
            }
            if n > 0 {
                let k = n as u32 * 2;
                m.add_triangle(k - 2, k - 1, k);
                m.add_triangle(k - 1, k, k + 1);
            }
        }
        p.add(egui::Shape::mesh(m));
    }

    // The bird, in the circles it's drawn from.
    let o = pos2(c.x, top + mark / 2.0);
    let come = part(since, 0.1, 0.6);
    let far = mark * 1.55 * come;
    guide(p, o - vec2(far, 0.0), o + vec2(far, 0.0), line(0.4));
    let far = mark * 0.98 * come;
    guide(p, o - vec2(0.0, far), o + vec2(0.0, far), line(0.4));
    for (ring, a, from) in [(0.68, 0.45, -0.25), (0.86, 0.2, 0.25)] {
        let turn = std::f32::consts::TAU * come;
        let arc: Vec<Pos2> = (0..=96)
            .map(|n| {
                let a = from * std::f32::consts::TAU + turn * n as f32 / 96.0;
                o + vec2(a.cos(), a.sin()) * ring * mark
            })
            .collect();
        p.add(egui::Shape::line(arc, Stroke::new(1.0, line(a))));
    }
    let seen = part(since, 0.2, 0.5);
    let logo = crate::settings::app_logo(ui.ctx());
    p.image(
        logo.id(),
        Rect::from_center_size(o, Vec2::splat(mark * 0.92 * motion::lerp(0.9, 1.0, seen))),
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
        assert_eq!(l.each.len(), 8);
        assert!(l.each.iter().all(|x| !x.is_empty()));
        assert!(l.width > 3.5 && l.width < 6.0, "{}", l.width);
        assert!(l.cap > 0.6 && l.foot > 0.1);
    }
}
