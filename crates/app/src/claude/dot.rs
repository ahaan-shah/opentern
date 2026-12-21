//! The agent's finger on the screen: a small bead of light in the agent's
//! own colour (Claude's coral, …), which is what says whose it is, so
//! nothing is written beside it to cover what it points at. It glows
//! softly, trails a tapering wisp of light as it moves, and on a press
//! gives a little and sends out one ripple. The chart's drawing
//! (`chart/agent.rs`) and the rest of the app (`cursor.rs`) share it.

use super::agent::Agent;
use crate::motion::{self, with_alpha};
use crate::theme::Theme;
use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{Color32, Painter, Pos2, Shape, Stroke, Vec2, vec2};
use std::collections::VecDeque;
use std::f32::consts::TAU;

/// The bead, the gap around it that keeps it apart from candles and text,
/// and its glow.
const CORE: f32 = 4.5;
const GAP: f32 = 6.5;
const GLOW: f32 = 17.0;
/// The wisp behind it is this old at its end (s).
const WISP: f64 = 0.2;
/// The bead gives and comes back, and the ripple goes out.
const GIVE: f64 = 0.24;
const RIPPLE: f64 = 0.45;

/// Where it is and what it's doing.
pub struct Dot<'a> {
    /// The agent's name, for its colour.
    pub name: &'a str,
    pub at: Pos2,
    /// Where it was lately, oldest first.
    pub trail: &'a VecDeque<(f64, Pos2)>,
    pub alpha: f32,
    /// When and where it last pressed something (the ripple stays there).
    pub pressed: Option<(f64, Pos2)>,
    pub now: f64,
}

/// The colour of the agent called `name`.
pub fn ink(name: &str, t: &Theme) -> Color32 {
    Agent::ALL
        .into_iter()
        .find(|a| a.name() == name)
        .map_or(t.accent, |a| a.accent(t))
}

pub fn paint(p: &Painter, t: &Theme, d: Dot) {
    if d.alpha <= 0.0 {
        return;
    }
    let ink = ink(d.name, t);
    let mut mesh = Mesh::default();
    wisp(&mut mesh, &d, ink);
    // The glow breathes, slowly.
    let breath = (d.now * 2.6).sin() as f32;
    let glow = with_alpha(ink, 0.34 * d.alpha);
    disc(&mut mesh, d.at, GLOW + 1.2 * breath, glow, Color32::TRANSPARENT);
    p.add(Shape::mesh(mesh));

    let since = d.pressed.map(|(w, _)| (d.now - w).max(0.0));
    if let Some(u) = since.map(|s| (s / RIPPLE) as f32).filter(|u| *u < 1.0) {
        let stroke = Stroke::new(1.8 - u, with_alpha(ink, 0.9 * (1.0 - u) * d.alpha));
        let from = d.pressed.map_or(d.at, |(_, at)| at);
        p.circle_stroke(from, GAP + 15.0 * motion::ease_out(u), stroke);
    }
    let give = since.map_or(0.0, |s| {
        let u = (s / GIVE).min(1.0) as f32;
        (u * std::f32::consts::PI).sin()
    });
    let size = 1.0 - 0.28 * give;
    p.circle_filled(d.at, GAP * size, with_alpha(t.bg, 0.85 * d.alpha));
    p.circle_filled(d.at, CORE * size, with_alpha(ink, d.alpha));
    // Lit from within.
    let mut mesh = Mesh::default();
    let light = with_alpha(motion::lerp_color(ink, Color32::WHITE, 0.55), d.alpha);
    let edge = with_alpha(ink, 0.0);
    disc(
        &mut mesh,
        d.at + vec2(-0.8, -1.0) * size,
        (CORE - 1.2) * size,
        light,
        edge,
    );
    p.add(Shape::mesh(mesh));
}

/// A disc from `mid` at its middle to `edge` at its rim.
fn disc(mesh: &mut Mesh, at: Pos2, r: f32, mid: Color32, edge: Color32) {
    const N: u32 = 36;
    let first = mesh.vertices.len() as u32;
    mesh.colored_vertex(at, mid);
    for k in 0..N {
        mesh.colored_vertex(at + r * Vec2::angled(TAU * k as f32 / N as f32), edge);
        mesh.add_triangle(first, first + 1 + k, first + 1 + (k + 1) % N);
    }
}

/// The light it leaves behind: as wide as the bead where it is now, to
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
        let c = with_alpha(ink, 0.6 * left * left * d.alpha);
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
