//! 0.4.0's What's new card over Christmas 2026: a festive scene across its
//! top with the greeting in it, and the card as ever below. Only that
//! release's card has it, and only from 20 to 31 December; every other
//! release has the normal card. It's kept for another Christmas (the
//! maintainer, 24 Dec 2026): set `RELEASE` to that release's version.
//!
//! The scene is `assets/whatsnew/christmas.svg` (`scripts/festive-cards/`).
//! Over it, while the card is open: the bulbs shimmer, a little snow falls and
//! the reindeer blink.

use super::{Art, Lettering, SIZE, Stage, glow, sparkle};
use crate::motion::with_alpha;
use crate::theme::Theme;
use egui::{Color32, Pos2, Rect, Shape, Stroke, pos2, vec2};

/// The release whose card it is.
pub const RELEASE: &str = "0.4.0";

/// In gold, as large as fits between the reindeer and the tree.
pub const ART: Art = Art {
    scene: include_str!("../../assets/whatsnew/christmas.svg"),
    greeting: include_str!("../../assets/whatsnew/christmas-greeting.txt"),
    letters: Lettering {
        mid: pos2(262.0, 67.0),
        face: ["#fffdf0", "#ffeaa6", "#ffc94a", "#e8931c"],
        under: [(3.5, "#2a000a", 5.0), (1.7, "#4d0212", 4.2), (0.0, "#7a0a18", 3.6)],
    },
    year: None,
};

const RED: Color32 = Color32::from_rgb(0xff, 0x4a, 0x4a);
const GOLD: Color32 = Color32::from_rgb(0xff, 0xd2, 0x5a);
const GREEN: Color32 = Color32::from_rgb(0x4d, 0xf0, 0x8a);
const BLUE: Color32 = Color32::from_rgb(0x6a, 0xb8, 0xff);
const PINK: Color32 = Color32::from_rgb(0xff, 0x6a, 0xa6);
const WHITE: Color32 = Color32::from_rgb(0xff, 0xf4, 0xdc);

/// The bulbs on the garland, then those in the antlers.
const BULBS: [(f32, f32, Color32); 24] = [
    (22.0, 16.0, GOLD),
    (49.4, 21.4, GREEN),
    (76.8, 23.5, BLUE),
    (104.2, 22.2, PINK),
    (131.6, 17.6, RED),
    (159.0, 9.6, WHITE),
    (186.4, 13.9, GOLD),
    (213.8, 20.2, GREEN),
    (241.2, 23.2, BLUE),
    (268.6, 22.9, PINK),
    (296.0, 19.2, RED),
    (323.4, 12.1, WHITE),
    (350.8, 11.5, GOLD),
    (378.2, 18.8, GREEN),
    (405.6, 22.7, BLUE),
    (433.0, 23.3, PINK),
    (460.4, 20.5, RED),
    (487.8, 14.4, WHITE),
    (48.3, 82.0, GOLD),
    (57.8, 87.9, BLUE),
    (68.0, 87.4, PINK),
    (78.7, 88.4, GREEN),
    (89.2, 87.6, GOLD),
    (98.7, 80.6, RED),
];
const STAR: Pos2 = pos2(440.0, 41.0);
const RED_NOSE: Pos2 = pos2(76.8, 131.2);
/// The reindeer's eyes, and how large each one's are.
const EYES: [([Pos2; 2], f32); 2] = [
    ([pos2(64.8, 117.6), pos2(86.8, 116.1)], 1.06),
    ([pos2(152.0, 133.6), pos2(168.6, 135.6)], 0.8),
];

pub fn on(day: jiff::civil::Date) -> bool {
    day.month() == 12 && (20..=31).contains(&day.day())
}

/// Red and green in turn, for the icons of the card's points.
pub fn colour(t: &Theme, k: usize) -> Color32 {
    match (k % 2, t.dark) {
        (0, true) => Color32::from_rgb(0xff, 0x5c, 0x66),
        (0, false) => Color32::from_rgb(0xc4, 0x10, 0x2a),
        (_, true) => Color32::from_rgb(0x36, 0xc9, 0x76),
        (_, false) => Color32::from_rgb(0x0b, 0x7a, 0x3e),
    }
}

/// What moves over the scene.
pub fn paint(s: &Stage) {
    // (A second in, as it opens: nobody is blinking.)
    let (p, time) = (&s.p, s.time + 1.0);
    let shimmer = |n: usize, speed: f32| 0.5 + 0.5 * (time * speed + n as f32 * 2.1).sin();
    for (n, (x, y, c)) in BULBS.into_iter().enumerate() {
        glow(p, s.spot(pos2(x, y)), 11.0, with_alpha(c, 0.18 + 0.5 * shimmer(n, 1.7)));
    }
    glow(p, s.spot(STAR), 30.0, with_alpha(GOLD, 0.12 + 0.26 * shimmer(0, 1.1)));
    glow(p, s.spot(RED_NOSE), 17.0, with_alpha(RED, 0.08 + 0.3 * shimmer(1, 1.3)));
    for (n, (eyes, size)) in EYES.into_iter().enumerate() {
        // Every few seconds, one after the other.
        if (time + 1.9 * n as f32).rem_euclid(4.6 + n as f32) > 0.15 {
            continue;
        }
        for e in eyes.map(|e| s.spot(e)) {
            let lid = Color32::from_rgb(0xc6, 0x86, 0x4e);
            p.add(Shape::ellipse_filled(e, vec2(5.6, 7.0) * size, lid));
            let lash = [
                vec2(-4.6, 0.6),
                vec2(-2.4, 2.2),
                vec2(0.0, 2.7),
                vec2(2.4, 2.2),
                vec2(4.6, 0.6),
            ];
            let ink = Stroke::new(1.7 * size, Color32::from_rgb(0x5a, 0x30, 0x18));
            p.add(Shape::line(lash.map(|v| e + v * size).to_vec(), ink));
        }
    }
    snow(p, s.rect, s.k, time, s.corner);
    for (n, (x, y, r)) in [
        (123.0, 47.0, 6.5),
        (246.0, 40.0, 5.0),
        (399.0, 60.0, 5.5),
        (318.0, 92.0, 4.0),
    ]
    .into_iter()
    .enumerate()
    {
        sparkle(p, s.spot(pos2(x, y)), r, (time * 1.2 + n as f32 * 1.7).sin());
    }
}

/// A little snow, down to the drift at the bottom.
fn snow(p: &egui::Painter, r: Rect, k: f32, time: f32, corner: f32) {
    // The same flakes every time: a well-spread number for each.
    let spread = |n: usize, by: f32| (n as f32 * by).fract();
    for n in 0..44 {
        let near = spread(n, 0.754_877_7);
        let fall = 7.0 + 11.0 * near;
        let x = spread(n, 0.618_034) * SIZE.x + 6.0 * (time * (0.25 + 0.3 * near) + n as f32).sin();
        let y = (spread(n, 0.569_840_3) * SIZE.y + fall * time).rem_euclid(SIZE.y);
        let fade = ((162.0 - y) / 10.0).clamp(0.0, 1.0) * (y / 24.0).clamp(0.0, 1.0);
        let at = pos2(r.left() + x * k, r.top() + y);
        // The card's round corners stay clear.
        let side = (at.x - r.left()).min(r.right() - at.x);
        if fade > 0.0 && side + y > corner {
            let c = with_alpha(Color32::WHITE, fade * (0.35 + 0.45 * near));
            p.circle_filled(at, 0.8 + 1.1 * near, c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_over_christmas() {
        let d = |m, d| jiff::civil::date(2026, m, d);
        assert!(on(d(12, 20)) && on(d(12, 25)) && on(d(12, 31)));
        assert!(!on(d(12, 19)) && !on(d(1, 1)));
    }
}
