//! The agent's finger on the screen: a small point of light in the agent's
//! own colour (Claude's coral, …), its name in a box beside it. It has no
//! outline, only its glow; it trails a tapering wisp as it moves, and on a
//! press gives a little and sends out one ripple. The name keeps clear of
//! what the dot points at (`beside`). The chart's drawing
//! (`chart/agent.rs`) and the rest of the app (`cursor.rs`) share it.

use super::agent::Agent;
use crate::chart::agent;
use crate::motion::{self, with_alpha};
use crate::theme::Theme;
use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{Align2, Color32, Id, Painter, Pos2, Rect, Shape, Stroke, Vec2, vec2};
use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};

/// The dot, and how far its glow reaches.
const CORE: f32 = 4.8;
const GLOW: f32 = 21.0;
/// How far below (or above) the dot its name is when it isn't beside it.
const DROP: f32 = 20.0;
/// The wisp behind it is this old at its end (s).
const WISP: f64 = 0.2;
/// The dot gives and comes back, and the ripple goes out.
const GIVE: f64 = 0.24;
const RIPPLE: f64 = 0.45;

/// Where it is and what it's doing.
pub struct Dot<'a> {
    /// The agent's name.
    pub name: &'a str,
    pub at: Pos2,
    /// Where it was lately, oldest first.
    pub trail: &'a VecDeque<(f64, Pos2)>,
    pub alpha: f32,
    /// When and where it last pressed something (the ripple stays there).
    pub pressed: Option<(f64, Pos2)>,
    pub now: f64,
    /// Where it's going to rest, what's there (its name keeps off it), and
    /// what the name stays inside.
    pub rest: Pos2,
    pub place: Option<Rect>,
    pub bounds: Rect,
}

fn called(name: &str) -> Option<Agent> {
    Agent::ALL.into_iter().find(|a| a.name() == name)
}

/// The colour of the agent called `name`.
pub fn ink(name: &str, t: &Theme) -> Color32 {
    called(name).map_or(t.accent, |a| a.accent(t))
}

/// Text on that colour.
pub fn on_ink(name: &str, t: &Theme) -> Color32 {
    called(name).map_or_else(|| crate::widgets::ink_on(t.accent), |a| a.on_accent(t))
}

pub fn paint(p: &Painter, t: &Theme, d: Dot) {
    if d.alpha <= 0.0 {
        return;
    }
    let ink = ink(d.name, t);
    let since = d.pressed.map(|(w, _)| (d.now - w).max(0.0));
    let give = since.map_or(0.0, |s| ((s / GIVE).min(1.0) as f32 * PI).sin());
    let mut mesh = Mesh::default();
    wisp(&mut mesh, &d, ink);
    // The glow breathes, slowly, and flares a little on a press.
    let breath = (d.now * 2.4).sin() as f32;
    let far = GLOW + 1.5 * breath + 4.0 * give;
    light(&mut mesh, d.at, far, |u| {
        with_alpha(ink, 0.5 * (1.0 - u).powf(2.4) * d.alpha)
    });
    p.add(Shape::mesh(mesh));

    if let Some(u) = since.map(|s| (s / RIPPLE) as f32).filter(|u| *u < 1.0) {
        let stroke = Stroke::new(1.6 - u, with_alpha(ink, 0.7 * (1.0 - u) * d.alpha));
        let from = d.pressed.map_or(d.at, |(_, at)| at);
        p.circle_stroke(from, CORE + 16.0 * motion::ease_out(u), stroke);
    }
    // Brightest at its middle, and no edge: it runs out into the glow.
    let size = CORE * (1.0 - 0.25 * give) + 1.2;
    let heart = motion::lerp_color(ink, Color32::WHITE, if t.dark { 0.3 } else { 0.12 });
    let mut mesh = Mesh::default();
    light(&mut mesh, d.at, size, |u| {
        let edge = 1.0 - motion::smooth((u - 0.68) / 0.32);
        with_alpha(motion::lerp_color(heart, ink, u / 0.68), edge * d.alpha)
    });
    p.add(Shape::mesh(mesh));
    name(p, t, &d);
}

/// Its name in the glowing box the Editor's caret has too
/// (`chart::agent::pill_at`). It swings over to another side rather than
/// jumps.
fn name(p: &Painter, t: &Theme, d: &Dot) {
    if d.name.is_empty() {
        return;
    }
    let size = agent::pill_size(p, d.name);
    let want = beside(d.rest, size, d.place, d.bounds);
    let id = Id::new("agent-dot-name");
    let off = match p.ctx().data(|m| m.get_temp::<(Vec2, f64)>(id)) {
        // Only just on screen: it's there already.
        Some((was, when)) if d.now - when < 0.3 => {
            let k = 1.0 - (-(d.now - when).max(0.0) as f32 * 13.0).exp();
            was + (want - was) * k
        }
        _ => want,
    };
    p.ctx().data_mut(|m| m.insert_temp(id, (off, d.now)));
    let r = Align2::LEFT_CENTER.anchor_size(d.at + round(off, size), size);
    agent::pill_at(p, t, r.min, d.name, d.alpha);
}

/// On its way to the other side the name goes round the dot, not over it.
fn round(off: Vec2, size: Vec2) -> Vec2 {
    let near = size.x / 2.0 + 8.0 - (off.x + size.x / 2.0).abs();
    let clear = DROP * motion::smooth(near / 8.0);
    let y = if off.y < 0.0 {
        off.y.min(-clear)
    } else {
        off.y.max(clear)
    };
    vec2(off.x, y)
}

/// Where the name goes, from the dot at `at` to its left middle: to its
/// right, else the first side that's off `place` and inside `bounds`.
fn beside(at: Pos2, size: Vec2, place: Option<Rect>, bounds: Rect) -> Vec2 {
    const SIDE: f32 = 12.0;
    let left = -SIDE - size.x;
    // Over all of a place at the bottom of the window.
    let over = place.map_or(-DROP, |r| r.top() - 4.0 - size.y / 2.0 - at.y);
    let mut sides = [
        vec2(SIDE, 0.0),
        vec2(SIDE - 3.0, DROP),
        vec2(left, 0.0),
        vec2(left + 3.0, DROP),
        vec2(SIDE - 3.0, over),
        vec2(left + 3.0, over),
    ];
    // With nothing there it's drawing: below the line it draws.
    if place.is_none() {
        sides.swap(0, 1);
    }
    let fits = |o: &Vec2| {
        let r = Align2::LEFT_CENTER.anchor_size(at + *o, size);
        bounds.shrink(2.0).contains_rect(r) && place.is_none_or(|x| !x.intersects(r))
    };
    sides.into_iter().find(fits).unwrap_or(sides[0])
}

/// A round light: `color` from its middle (0) to its rim (1), in rings
/// fine enough that the falloff is a curve.
fn light(mesh: &mut Mesh, at: Pos2, r: f32, color: impl Fn(f32) -> Color32) {
    const N: u32 = 40;
    const RINGS: u32 = 10;
    let first = mesh.vertices.len() as u32;
    mesh.colored_vertex(at, color(0.0));
    for ring in 1..=RINGS {
        let u = ring as f32 / RINGS as f32;
        let c = color(u);
        for k in 0..N {
            mesh.colored_vertex(at + r * u * Vec2::angled(TAU * k as f32 / N as f32), c);
        }
        let row = |ring: u32, k: u32| first + 1 + (ring - 1) * N + k % N;
        for k in 0..N {
            if ring == 1 {
                mesh.add_triangle(first, row(1, k), row(1, k + 1));
            } else {
                mesh.add_triangle(row(ring - 1, k), row(ring, k), row(ring, k + 1));
                mesh.add_triangle(row(ring - 1, k), row(ring - 1, k + 1), row(ring, k + 1));
            }
        }
    }
}

/// The light it leaves behind: as wide as the dot where it is now, to
/// nothing where it was a moment ago, soft at its sides.
fn wisp(mesh: &mut Mesh, d: &Dot, ink: Color32) {
    let mut pts: Vec<(Pos2, f32)> = vec![(d.at, 0.0)];
    for (when, q) in d.trail.iter().rev() {
        let age = ((d.now - when) / WISP) as f32;
        if age >= 1.0 {
            break;
        }
        if pts.last().is_some_and(|(p, _)| p.distance(*q) > 1.0) {
            pts.push((*q, age));
        }
    }
    if pts.len() < 2 {
        return;
    }
    let first = mesh.vertices.len() as u32;
    for (k, (q, age)) in pts.iter().enumerate() {
        let next = pts[(k + 1).min(pts.len() - 1)].0;
        let side = (next - pts[k.saturating_sub(1)].0).normalized().rot90();
        // Its last point fades out whatever its age.
        let left = if k + 1 == pts.len() { 0.0 } else { 1.0 - age };
        let w = (CORE + 1.0) * left;
        let c = with_alpha(ink, 0.55 * left * left * d.alpha);
        for (at, c) in [
            (*q - side * w, Color32::TRANSPARENT),
            (*q, c),
            (*q + side * w, Color32::TRANSPARENT),
        ] {
            mesh.vertices.push(Vertex {
                pos: at,
                uv: WHITE_UV,
                color: c,
            });
        }
        if k > 0 {
            let (a, b) = (first + 3 * (k as u32 - 1), first + 3 * k as u32);
            for s in 0..2 {
                mesh.add_triangle(a + s, a + s + 1, b + s);
                mesh.add_triangle(a + s + 1, b + s, b + s + 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    #[test]
    fn the_name_keeps_off_what_the_dot_points_at() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 640.0));
        let size = vec2(56.0, 20.0);
        let at = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), vec2(w, h));
        for (place, dot) in [
            // A legend row, a price tag, a button in the top bar, a tab at
            // the bottom of the window, one in the bottom right corner.
            (at(50.0, 60.0, 60.0, 18.0), pos2(43.0, 69.0)),
            (at(700.0, 90.0, 80.0, 36.0), pos2(693.0, 99.0)),
            (at(300.0, 6.0, 60.0, 28.0), pos2(330.0, 34.0)),
            (at(300.0, 612.0, 80.0, 24.0), pos2(340.0, 636.0)),
            (at(960.0, 612.0, 30.0, 24.0), pos2(975.0, 636.0)),
        ] {
            let r = Align2::LEFT_CENTER.anchor_size(dot + beside(dot, size, Some(place), screen), size);
            assert!(!r.intersects(place), "{place:?}: {r:?}");
            assert!(screen.contains_rect(r), "{place:?}: {r:?}");
        }
        // Swinging from one side to the other, it never covers the dot.
        for k in 0..=20 {
            let off = vec2(egui::lerp(-68.0..=12.0, k as f32 / 20.0), 0.0);
            let r = Align2::LEFT_CENTER.anchor_size(round(off, size).to_pos2(), size);
            assert!(!r.contains(Pos2::ZERO), "{off:?}");
        }
        // Beside it when there's nothing in the way, and off the line it draws.
        let free = beside(pos2(300.0, 300.0), size, None, screen);
        assert!(free.x > 0.0 && free.y > size.y / 2.0);
    }
}
