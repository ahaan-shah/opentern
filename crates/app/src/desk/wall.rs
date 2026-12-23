//! What a blank desk shows: Opentern's logo and name as a drawing on a
//! drafting board. A grid of dots, and the logo in its construction lines
//! over the name, all of it set on the grid: a pen draws the outlines as it
//! opens, then they're hatched from their feet up, along the dots, and the
//! board shows through. The dots wake near the pointer, and more so near a
//! held piece.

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

/// The logo as lines, from -1 to 1 across: its tile, the hollow candle (its
/// outside and its inside) and the solid one.
struct Mark {
    tile: Vec<Pos2>,
    hollow: Vec<Vec<Pos2>>,
    solid: Vec<Vec<Pos2>>,
}

fn mark() -> &'static Mark {
    static ONE: OnceLock<Mark> = OnceLock::new();
    ONE.get_or_init(|| {
        // The shapes of `packaging/linux/opentern.svg`.
        let at = |x: f32, y: f32| pos2((x - 512.0) / 412.0, (y - 512.0) / 412.0);
        let round = |out: &mut Vec<Pos2>, c: Pos2, r: f32, from: f32, by: f32| {
            for n in 0..=8 {
                let a = (from + by * n as f32 / 8.0).to_radians();
                out.push(at(c.x + r * a.cos(), c.y + r * a.sin()));
            }
        };
        // Its wicks and body, all one outline.
        let candle = |x: f32, [top, body, foot, end]: [f32; 4]| {
            const WICK: f32 = 22.0;
            const HALF: f32 = 84.0;
            const R: f32 = 48.0;
            let mut out = Vec::new();
            let c = HALF - R;
            round(&mut out, pos2(x, top + WICK), WICK, 180.0, 180.0);
            out.push(at(x + WICK, body));
            round(&mut out, pos2(x + c, body + R), R, -90.0, 90.0);
            round(&mut out, pos2(x + c, foot - R), R, 0.0, 90.0);
            out.push(at(x + WICK, foot));
            round(&mut out, pos2(x, end - WICK), WICK, 0.0, 180.0);
            out.push(at(x - WICK, foot));
            round(&mut out, pos2(x - c, foot - R), R, 90.0, 90.0);
            round(&mut out, pos2(x - c, body + R), R, 180.0, 90.0);
            out.push(at(x - WICK, body));
            out.push(out[0]);
            out
        };
        // (The other way round: a hole.)
        let hole = [
            (352.0, 422.0),
            (352.0, 618.0),
            (432.0, 618.0),
            (432.0, 422.0),
            (352.0, 422.0),
        ];
        let tile = |n: i32| {
            let a = n as f32 / 160.0 * std::f32::consts::TAU;
            let one = |v: f32| v.signum() * v.abs().powf(0.4);
            pos2(one(a.cos()), one(a.sin()))
        };
        Mark {
            tile: (0..=160).map(tile).collect(),
            hollow: vec![
                candle(392.0, [278.0, 378.0, 662.0, 746.0]),
                hole.map(|(x, y)| at(x, y)).to_vec(),
            ],
            solid: vec![candle(632.0, [214.0, 308.0, 712.0, 810.0])],
        }
    })
}

/// Slanted lines inside closed ones, on `from` and every `gap` across.
fn hatch(shape: &[Vec<Pos2>], from: Pos2, gap: f32) -> Vec<[Pos2; 2]> {
    // Where each slanted line meets an edge, and which way that goes.
    let mut met: Vec<(i32, f32, i32)> = Vec::new();
    let row = |p: Pos2| (p.x + p.y - from.x - from.y) / gap;
    for w in shape.iter().flat_map(|l| l.windows(2)) {
        let (a, b) = (row(w[0]), row(w[1]));
        for n in (a.min(b).floor() as i32 + 1)..=(a.max(b).floor() as i32) {
            let x = motion::lerp(w[0].x, w[1].x, (n as f32 - a) / (b - a));
            met.push((n, x, if b > a { 1 } else { -1 }));
        }
    }
    met.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut out = Vec::new();
    let mut inside = 0;
    for w in met.windows(2) {
        inside += w[0].2;
        if w[0].0 != w[1].0 {
            inside = 0;
        } else if inside != 0 {
            let on = |x: f32| pos2(x, from.x + from.y + w[0].0 as f32 * gap - x);
            out.push([on(w[0].1), on(w[1].1)]);
        }
    }
    out
}

/// How far a part of the drawing has come: it starts at `from` seconds and
/// takes `long`.
fn part(since: f32, from: f32, long: f32) -> f32 {
    motion::ease_in_out(((since - from) / long).clamp(0.0, 1.0))
}

/// All drawn by then.
const DRAWN: f32 = 1.7;

/// `made`: the board's place once it's open (`desk` moves on the way there);
/// `hand`: where the pointer is, and how much the dots mind it; `since`: seconds since it opened; `k`: how
/// much of the wall there is; `bare`: how much of the name.
#[allow(clippy::too_many_arguments)]
pub(super) fn wall(
    ui: &Ui,
    t: &Theme,
    desk: Rect,
    made: Rect,
    hand: Option<(Pos2, f32)>,
    since: f32,
    k: f32,
    bare: f32,
) {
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
    // Over the ready-made desks, where they have room, and as large as fits
    // in the board's own steps: a capital is `n` of them.
    let below = if made.height() < 420.0 { 0.0 } else { 122.0 };
    let l = letters();
    let tall = |n: f32| (2.0 * (n + 1.0) + n * (1.0 + l.foot / l.cap)) * STEP;
    let fits = |n: &i32| {
        let n = *n as f32;
        tall(n) + 10.0 <= made.height() - 2.0 * GAP - below && l.width * n * STEP / l.cap <= made.width() * 0.66
    };
    let n = (2..=4).rev().find(fits).unwrap_or(1) as f32;
    let c = r.center() - vec2(0.0, below / 2.0);
    // The logo's middle. The board hangs on it, so all of the drawing is on
    // its dots.
    let o = pos2(c.x, c.y - tall(n) / 2.0 + (n + 1.0) * STEP);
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
    board(&p, t, r, o, hand, k);
    if bare > 0.0 {
        name(ui, &p, t, o, n, since, bare);
    }
    p.rect_stroke(
        r,
        round,
        Stroke::new(1.0, motion::with_alpha(t.border, 0.8 * k)),
        StrokeKind::Inside,
    );
}

/// The board: dots, a fine line and a cross at every fifth from `c`.
fn board(p: &Painter, t: &Theme, r: Rect, c: Pos2, hand: Option<(Pos2, f32)>, k: f32) {
    let steps = |from: f32, to: f32| (from / STEP).ceil() as i32..=(to / STEP).floor() as i32;
    let (across, down) = (
        steps(r.left() - c.x, r.right() - c.x),
        steps(r.top() - c.y, r.bottom() - c.y),
    );
    let ink = motion::lerp_color(t.text3, t.accent, if t.dark { 0.35 } else { 0.2 });
    let fine = Stroke::new(1.0, motion::with_alpha(ink, 0.07 * k));
    for i in across.clone().filter(|i| i % MAJOR == 0) {
        p.vline(c.x + i as f32 * STEP, r.y_range(), fine);
    }
    for j in down.clone().filter(|j| j % MAJOR == 0) {
        p.hline(r.x_range(), c.y + j as f32 * STEP, fine);
    }
    for i in across {
        for j in down.clone() {
            let mut at = c + vec2(i as f32, j as f32) * STEP;
            let cross = i % MAJOR == 0 && j % MAJOR == 0;
            let mut a = if cross { 0.5 } else { 0.24 };
            let mut size = 0.9;
            let mut dot = ink;
            if let Some((h, much)) = hand {
                // Drawn a little to it.
                let d = h - at;
                let near = (1.0 - d.length() / 230.0).max(0.0).powi(2) * much;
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

/// The logo, its middle at `o`, over the name, a capital `n` rows high.
fn name(ui: &Ui, p: &Painter, t: &Theme, o: Pos2, n: f32, since: f32, k: f32) {
    let l = letters();
    let size = n * STEP / l.cap;
    // The outer ring rests on the line the capitals reach up to.
    let [inner, outer] = [n * STEP, (n + 1.0) * STEP];
    let cap = o.y + outer;
    let base = cap + n * STEP;
    let left = o.x - l.width * size / 2.0;
    let right = left + l.width * size;

    // What the letters stand on and reach up to, growing out from the
    // middle and out of sight before their ends, and where they end.
    let line = |a: f32| motion::with_alpha(t.accent, a * k);
    let grow = part(since, 0.0, 0.6);
    let reach = l.width * size * 0.82 * grow;
    for (y, a) in [(base, 0.6), (cap, 0.4)] {
        guide(p, pos2(o.x - reach, y), pos2(o.x + reach, y), line(a));
    }
    let up = n * STEP * grow;
    for x in [left, right] {
        let y = (cap + base) / 2.0;
        guide(p, pos2(x, y - up), pos2(x, y + up), line(0.32));
    }
    // The circles the logo is drawn from.
    let come = part(since, 0.1, 0.6);
    let far = outer * 1.8 * come;
    guide(p, o - vec2(far, 0.0), o + vec2(far, 0.0), line(0.4));
    let far = outer * 1.15 * come;
    guide(p, o - vec2(0.0, far), o + vec2(0.0, far), line(0.4));
    for (ring, a, from) in [(inner, 0.45, -0.25), (outer, 0.2, 0.25)] {
        let turn = std::f32::consts::TAU * come;
        let arc: Vec<Pos2> = (0..=96)
            .map(|n| {
                let a = from * std::f32::consts::TAU + turn * n as f32 / 96.0;
                o + vec2(a.cos(), a.sin()) * ring
            })
            .collect();
        p.add(egui::Shape::line(arc, Stroke::new(1.0, line(a))));
    }

    let name = Rect::from_min_max(pos2(left, cap), pos2(right, base + l.foot * size));

    // Everything on it: outlines by a pen, then hatched from the feet up.
    let fill = part(since, 0.7, 0.85);
    let pen = motion::lerp_color(t.text, t.accent, 0.28);
    let draw = |pts: &[Pos2], go: f32, line: Stroke| {
        if go >= 1.0 {
            p.add(egui::Shape::closed_line(pts[..pts.len() - 1].to_vec(), line));
        } else if go > 0.0 {
            p.add(egui::Shape::line(first_part(pts, go), line));
        }
    };
    let slant = Stroke::new(1.0, motion::with_alpha(pen, 0.7 * k));
    let shade = |shape: &[Vec<Pos2>], top: f32, foot: f32| {
        let level = motion::lerp(foot, top, fill);
        for [a, b] in hatch(shape, o, STEP / 4.0) {
            // (`a` is its lower end.)
            if a.y > level {
                let b = if b.y < level {
                    a.lerp(b, (a.y - level) / (a.y - b.y))
                } else {
                    b
                };
                p.line_segment([a, b], slant);
            }
        }
    };
    let ink_line = Stroke::new(1.5, motion::with_alpha(pen, 0.95 * k));

    let m = mark();
    let half = outer / 2.0;
    let place = |lines: &[Vec<Pos2>]| -> Vec<Vec<Pos2>> {
        let at = |q: &Pos2| o + q.to_vec2() * half;
        lines.iter().map(|l| l.iter().map(at).collect()).collect()
    };
    let tile = place(std::slice::from_ref(&m.tile));
    let go = part(since, 0.15, 0.6);
    p.add(egui::Shape::convex_polygon(
        tile[0][..tile[0].len() - 1].to_vec(),
        line(0.14 * fill),
        Stroke::NONE,
    ));
    draw(&tile[0], go, Stroke::new(1.5, line(0.9)));
    let (hollow, solid) = (place(&m.hollow), place(&m.solid));
    let whole = Rect::from_min_max(pos2(-1.0, -1.0), pos2(1.0, 1.0));
    let tex = ink(ui.ctx(), "desk-candles", whole, 180.0, || {
        m.hollow.iter().chain(&m.solid)
    });
    let area = Rect::from_center_size(o, Vec2::splat(2.0 * half));
    wash(p, &tex, area, fill, motion::with_alpha(pen, WASH * k));
    shade(&solid, o.y - half, o.y + half);
    for shape in hollow.iter().chain(&solid) {
        draw(shape, part(since, 0.3, 0.6), ink_line);
    }

    let place = |q: &Pos2| pos2(left + q.x * size, base + q.y * size);
    let word: Vec<Vec<Vec<Pos2>>> = l
        .each
        .iter()
        .map(|lines| lines.iter().map(|x| x.iter().map(place).collect()).collect())
        .collect();
    if fill > 0.0 {
        let own = Rect::from_min_max(pos2(0.0, -l.cap), pos2(l.width, l.foot)).expand(PAD);
        let tex = ink(ui.ctx(), "desk-letters", own, 260.0, || l.each.iter().flatten());
        wash(
            p,
            &tex,
            name.expand(PAD * size),
            fill,
            motion::with_alpha(pen, WASH * k),
        );
    }
    for (i, lines) in word.iter().enumerate() {
        if fill > 0.0 {
            shade(lines, cap, base + l.foot * size);
        }
        for shape in lines {
            draw(shape, part(since, 0.08 + i as f32 * 0.06, 0.65), ink_line);
        }
    }
}

/// How much of the pen's colour is in what it hatched, under the lines.
const WASH: f32 = 0.46;

/// A picture from [`ink`] in `color`, `fill` of it from its foot up, the top
/// edge soft while it rises.
fn wash(p: &Painter, tex: &egui::TextureHandle, area: Rect, fill: f32, color: Color32) {
    const SOFT: f32 = 0.3;
    if fill <= 0.0 {
        return;
    }
    let level = 1.0 - fill * (1.0 + SOFT);
    let mut m = egui::Mesh::with_texture(tex.id());
    for (n, v) in [level.max(0.0), (level + SOFT).clamp(0.0, 1.0), 1.0]
        .into_iter()
        .enumerate()
    {
        let color = motion::with_alpha(color, ((v - level) / SOFT).clamp(0.0, 1.0));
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

/// Closed lines filled in, white (coloured where it's drawn): what's in
/// `area` of them, at `scale` pixels to one of their units.
fn ink<'a, I: Iterator<Item = &'a Vec<Pos2>>>(
    ctx: &egui::Context,
    name: &'static str,
    area: Rect,
    scale: f32,
    lines: impl Fn() -> I,
) -> egui::TextureHandle {
    use resvg::tiny_skia as sk;
    let id = Id::new(name);
    if let Some(tex) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return tex;
    }
    let size = [area.width(), area.height()].map(|v| (v * scale).ceil().max(1.0) as usize);
    let mut img = egui::ColorImage::filled(size, Color32::TRANSPARENT);
    let mut b = sk::PathBuilder::new();
    for line in lines() {
        for (k, q) in line.iter().enumerate() {
            let q = (*q - area.min) * scale;
            if k == 0 {
                b.move_to(q.x, q.y)
            } else {
                b.line_to(q.x, q.y)
            }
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
    let tex = ctx.load_texture(name, img, egui::TextureOptions::LINEAR);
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

    #[test]
    fn hatching_stays_inside_and_out_of_holes() {
        let square = |a: f32, b: f32, hole: bool| {
            let mut l = vec![pos2(a, a), pos2(b, a), pos2(b, b), pos2(a, b), pos2(a, a)];
            if hole {
                l.reverse();
            }
            l
        };
        let all = hatch(&[square(0.0, 100.0, false), square(40.0, 60.0, true)], Pos2::ZERO, 6.0);
        assert!(all.len() > 30, "{}", all.len());
        for [a, b] in &all {
            for t in [0.01, 0.25, 0.5, 0.75, 0.99] {
                let q = a.lerp(*b, t);
                let within = |lo: f32, hi: f32| q.x > lo && q.x < hi && q.y > lo && q.y < hi;
                assert!(within(-0.01, 100.01) && !within(40.01, 59.99), "{q:?}");
            }
            assert!(a.y >= b.y);
        }
    }
}
