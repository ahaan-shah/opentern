//! 0.4.2's card over New Year 2027: a city of candlesticks over calm water at
//! night, from 1 to 14 January (people update over two weeks).
//!
//! The scene is `assets/whatsnew/newyear.svg` (`scripts/festive-cards/`). Over it,
//! while the card is open: fireworks go up, open slowly and fade, and the water
//! takes a little of their light. Nothing flashes: each takes a second to light
//! up and seconds to go.

use super::{Art, Lettering, Stage, glow, sparkle};
use crate::motion::{ease_out, with_alpha};
use crate::theme::Theme;
use egui::{Color32, Mesh, Pos2, Stroke, pos2, vec2};
use std::f32::consts::TAU;

/// The release whose card it is.
pub const RELEASE: &str = "0.4.2";

pub const ART: Art = Art {
    scene: include_str!("../../assets/whatsnew/newyear.svg"),
    greeting: include_str!("../../assets/whatsnew/newyear-greeting.txt"),
    letters: Lettering {
        mid: pos2(252.0, 61.0),
        face: ["#fffdf0", "#ffefbe", "#ffd777", "#f2a950"],
        under: [(3.0, "#070924", 5.0), (1.5, "#120f3c", 3.6), (0.0, "#2c2160", 3.0)],
    },
    year: Some(pos2(252.0, 102.0)),
};

const GOLD: Color32 = Color32::from_rgb(0xff, 0xcf, 0x6b);
const ROSE: Color32 = Color32::from_rgb(0xff, 0x8f, 0x9e);
const AQUA: Color32 = Color32::from_rgb(0x7f, 0xe3, 0xea);
const PALE: Color32 = Color32::from_rgb(0xff, 0xf3, 0xd8);

/// The fireworks, beside and above the greeting: where, how wide, the colours
/// they take in turn, and how far into its round each starts.
const BURSTS: [(Pos2, f32, [Color32; 2], f32); 4] = [
    (pos2(60.0, 45.0), 38.0, [GOLD, AQUA], 6.6),
    (pos2(441.0, 43.0), 39.0, [ROSE, GOLD], 3.4),
    (pos2(122.0, 18.0), 13.5, [AQUA, ROSE], 10.2),
    (pos2(378.0, 19.0), 14.0, [GOLD, AQUA], 5.2),
];
/// One firework's round, in seconds, and how much of it is the way up.
const ROUND: f32 = 12.5;
const RISE: f32 = 1.3;
/// Each one's rings: how far out, and how many sparks.
const RINGS: [(f32, usize); 3] = [(1.0, 32), (0.74, 25), (0.46, 16)];
/// Where the city stands on the water.
const SHORE: f32 = 143.0;

pub fn on(day: jiff::civil::Date) -> bool {
    day.year() == 2027 && day.month() == 1 && day.day() <= 14
}

/// The evening's gold and violet in turn, for the icons of the card's points.
pub fn colour(t: &Theme, k: usize) -> Color32 {
    match (k % 2, t.dark) {
        (0, true) => Color32::from_rgb(0xf4, 0xbd, 0x5c),
        (0, false) => Color32::from_rgb(0xa8, 0x64, 0x00),
        (_, true) => Color32::from_rgb(0xa9, 0x9b, 0xff),
        (_, false) => Color32::from_rgb(0x5b, 0x46, 0xb8),
    }
}

/// How bright a firework is, `age` seconds after it opened.
fn light(age: f32) -> f32 {
    let going = ((age - 4.4) / 4.6).clamp(0.0, 1.0);
    (age / 0.9).clamp(0.0, 1.0) * (1.0 - going).powf(1.5)
}

/// What moves over the scene.
pub fn paint(s: &Stage) {
    for (n, (at, wide, colours, start)) in BURSTS.into_iter().enumerate() {
        let time = s.time + start;
        let c = colours[(time / ROUND) as usize % 2];
        let age = time.rem_euclid(ROUND) - RISE;
        if age < 0.0 {
            rise(s, at, c, 1.0 + age / RISE);
        } else {
            burst(s, n, at, wide, c, age);
        }
    }
    for (n, (x, y, r)) in [(160.0, 46.0, 5.0), (318.0, 37.0, 5.5)].into_iter().enumerate() {
        sparkle(&s.p, s.spot(pos2(x, y)), r, (s.time * 0.9 + n as f32 * 2.1).sin());
    }
}

/// A spark on its way up from the city, `much` of the way.
fn rise(s: &Stage, to: Pos2, c: Color32, much: f32) {
    let y = egui::lerp(SHORE - 18.0..=to.y, ease_out(much));
    let (head, tail) = (s.spot(pos2(to.x, y)), 3.0 + 13.0 * (1.0 - much));
    let c = with_alpha(c, 0.75 * (1.0 - much).sqrt() * (much * 6.0).min(1.0));
    let mut m = Mesh::default();
    streak(&mut m, head + vec2(0.0, tail), head, 1.5, c);
    s.p.add(m);
}

/// One that has opened: rings of sparks that fly out, slow down, sink a
/// little and fade, and its light in the sky and on the water.
fn burst(s: &Stage, n: usize, at: Pos2, wide: f32, c: Color32, age: f32) {
    let lit = light(age);
    if lit <= 0.0 {
        return;
    }
    let mid = s.spot(at);
    glow(&s.p, mid, wide * 1.2, with_alpha(c, 0.4 * lit));
    // On the water a low, wide patch.
    let shore = s.spot(pos2(at.x, SHORE + 12.0));
    let patch =
        s.p.with_clip_rect(s.p.clip_rect().intersect(egui::Rect::everything_below(shore.y - 11.5)));
    for k in -2..=2 {
        let off = vec2(k as f32 * wide * 0.22, 0.0);
        glow(&patch, shore + off, 10.0, with_alpha(c, 0.13 * lit));
    }
    let open = ease_out(age / 3.0);
    let (thin, dot) = if wide > 30.0 { (1.5, 0.95) } else { (1.1, 0.65) };
    // The same sparks every time: a well-spread number for each.
    let spread = |n: usize, by: f32| (n as f32 * by).fract();
    let mut m = Mesh::default();
    let mut heads = Vec::with_capacity(RINGS.iter().map(|r| r.1).sum());
    for (ring, (reach, count)) in RINGS.into_iter().enumerate() {
        for j in 0..count {
            let nudge = 0.5 * (spread(j + 7 * ring + 13 * n, 0.618_034) - 0.5);
            let a = (j as f32 + 0.5 * ring as f32 + nudge) / count as f32 * TAU;
            let far = wide * reach * (0.88 + 0.12 * spread(j + 3 * ring, 0.754_877_7)) * open;
            let fall = wide * 0.012 * age * age;
            let way = vec2(a.cos(), a.sin());
            let head = mid + way * far + vec2(0.0, fall);
            let tail = mid + way * far * (0.3 + 0.4 * (age / 6.0).min(1.0)) + vec2(0.0, 0.5 * fall);
            streak(
                &mut m,
                tail,
                head,
                thin,
                with_alpha(if ring == 0 { c } else { PALE }, 0.9 * lit),
            );
            heads.push(head);
        }
    }
    s.p.add(m);
    for head in heads {
        s.p.circle(head, dot, with_alpha(PALE, 0.9 * lit), Stroke::NONE);
    }
}

/// A line from nothing at its tail to `c` at its head, soft at its sides.
fn streak(m: &mut Mesh, tail: Pos2, head: Pos2, half: f32, c: Color32) {
    let side = (head - tail).normalized().rot90() * half;
    let first = m.vertices.len() as u32;
    m.colored_vertex(tail, Color32::TRANSPARENT);
    m.colored_vertex(head - side, Color32::TRANSPARENT);
    m.colored_vertex(head, c);
    m.colored_vertex(head + side, Color32::TRANSPARENT);
    m.add_triangle(first, first + 1, first + 2);
    m.add_triangle(first, first + 2, first + 3);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// For people a flash can hurt: each lights up once a round, gently.
    #[test]
    fn nothing_flashes() {
        let round: Vec<f32> = (0..=112).map(|k| light(k as f32 * 0.1)).collect();
        assert!(round.windows(2).all(|w| (w[1] - w[0]).abs() < 0.12));
        let top = round.iter().position(|l| *l >= 1.0).expect("it lights up");
        assert!(round[..=top].is_sorted());
        assert!(round[top..].iter().rev().is_sorted());
        // And it's dark again before its next one.
        assert_eq!(light(ROUND - RISE), 0.0);
    }

    #[test]
    fn the_card_opens_with_fireworks_up() {
        let lit = BURSTS.iter().filter(|b| light(b.3 - RISE) > 0.5).count();
        assert!(lit >= 3, "{lit}");
    }
}
