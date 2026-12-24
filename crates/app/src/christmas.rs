//! 0.4.0's What's new card over Christmas 2026: a festive scene across its
//! top with the greeting in it, and the card as ever below. Only that
//! release's card has it, and only from 20 to 31 December; every other
//! release has the normal card. It's kept for another Christmas (the
//! maintainer, 24 Dec 2026): set `RELEASE` to that release's version.
//!
//! The scene is `assets/whatsnew/christmas.svg`, drawn once for the screen's
//! scale with the greeting's gold lettering on it (`scripts/christmas-card/`
//! makes both). Over it, while the card is open: the bulbs shimmer, a little
//! snow falls and the reindeer blink.

use crate::motion::with_alpha;
use crate::theme::Theme;
use egui::{Color32, CornerRadius, Mesh, Pos2, Rect, Shape, Stroke, Ui, Vec2, pos2, vec2};
use resvg::{tiny_skia, usvg};

const SCENE: &str = include_str!("../assets/whatsnew/christmas.svg");
/// The greeting's outlines in each language: `en|width|height|path`.
const GREETING: &str = include_str!("../assets/whatsnew/christmas-greeting.txt");
/// The scene's own size. It's as wide as the card.
pub const SIZE: Vec2 = vec2(504.0, 180.0);
/// The colour under the snow in the drawing: it takes the card's, so the
/// snow lies on the card's edge.
const GROUND: &str = "#010203";
/// The release whose card it is.
const RELEASE: &str = "0.4.0";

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

/// Whether `release`'s card has the scene on `day`.
fn on(release: &str, day: jiff::civil::Date) -> bool {
    release == RELEASE && day.month() == 12 && (20..=31).contains(&day.day())
}

pub fn wanted(release: Option<&str>) -> bool {
    release.is_some_and(|r| on(r, jiff::Zoned::now().date()))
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

/// The scene drawn for one language, card colour and scale.
pub struct Scene {
    lang: &'static str,
    ground: Color32,
    scale: f32,
    tex: egui::TextureHandle,
}

fn draw(lang: &str, ground: Color32, scale: f32) -> Option<egui::ColorImage> {
    let c = format!("#{:02x}{:02x}{:02x}", ground.r(), ground.g(), ground.b());
    let scene = SCENE.trim_end().strip_suffix("</svg>")?.replace(GROUND, &c);
    let svg = scene + &greeting(lang)? + "</svg>";
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).ok()?;
    let (w, h) = ((SIZE.x * scale).round() as u32, (SIZE.y * scale).round() as u32);
    let mut pm = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pm.as_mut());
    Some(egui::ColorImage::from_rgba_premultiplied(
        [w as usize, h as usize],
        pm.data(),
    ))
}

/// The scene and the greeting, across the top of a dialog whose margin is
/// `margin` and whose corners are `radius`.
pub fn banner(scene: &mut Option<Scene>, ui: &mut Ui, t: &Theme, margin: f32, radius: u8) {
    let at = ui.cursor().min - vec2(margin, margin);
    let r = Rect::from_min_size(at, vec2(ui.available_width() + 2.0 * margin, SIZE.y));
    let k = r.width() / SIZE.x;
    let spot = |p: Pos2| pos2(r.left() + p.x * k, r.top() + p.y);
    ui.allocate_space(vec2(1.0, SIZE.y - margin));

    let (ground, scale) = (t.popup(), ui.ctx().pixels_per_point());
    let lang = crate::i18n::current().code();
    if scene
        .as_ref()
        .is_none_or(|s| (s.lang, s.ground, s.scale) != (lang, ground, scale))
    {
        *scene = draw(lang, ground, scale).map(|img| Scene {
            lang,
            ground,
            scale,
            tex: ui.ctx().load_texture("christmas", img, egui::TextureOptions::LINEAR),
        });
    }
    if let Some(s) = scene {
        egui::Image::new(egui::load::SizedTexture::from_handle(&s.tex))
            .corner_radius(CornerRadius {
                nw: radius,
                ne: radius,
                sw: 0,
                se: 0,
            })
            .paint_at(ui, r);
    }

    // It moves only while the window is in front.
    let time = ui.input(|i| i.time) as f32;
    if ui.input(|i| i.focused) {
        ui.ctx().request_repaint_after(crate::app::STREAM_FRAME);
    }
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));

    let shimmer = |n: usize, speed: f32| 0.5 + 0.5 * (time * speed + n as f32 * 2.1).sin();
    for (n, (x, y, c)) in BULBS.into_iter().enumerate() {
        glow(&p, spot(pos2(x, y)), 11.0, with_alpha(c, 0.18 + 0.5 * shimmer(n, 1.7)));
    }
    glow(&p, spot(STAR), 30.0, with_alpha(GOLD, 0.12 + 0.26 * shimmer(0, 1.1)));
    glow(&p, spot(RED_NOSE), 17.0, with_alpha(RED, 0.08 + 0.3 * shimmer(1, 1.3)));
    for (n, (eyes, size)) in EYES.into_iter().enumerate() {
        // Every few seconds, one after the other.
        if (time + 1.9 * n as f32).rem_euclid(4.6 + n as f32) > 0.15 {
            continue;
        }
        for e in eyes.map(spot) {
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
    snow(&p, r, k, time, f32::from(radius));
    for (n, (x, y, r)) in [
        (123.0, 47.0, 6.5),
        (246.0, 40.0, 5.0),
        (399.0, 60.0, 5.5),
        (318.0, 92.0, 4.0),
    ]
    .into_iter()
    .enumerate()
    {
        sparkle(&p, spot(pos2(x, y)), r, (time * 1.2 + n as f32 * 1.7).sin());
    }
}

/// The greeting in gold lettering, as SVG over the scene: as large as fits
/// between the reindeer and the tree.
fn greeting(lang: &str) -> Option<String> {
    const MID: Pos2 = pos2(262.0, 67.0);
    const GOLD: &str = r##"<defs><linearGradient id="gold" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fffdf0"/><stop offset=".38" stop-color="#ffeaa6"/><stop offset=".62" stop-color="#ffc94a"/><stop offset="1" stop-color="#e8931c"/></linearGradient><filter id="dim" x="-15%" y="-40%" width="130%" height="190%"><feGaussianBlur stdDeviation="3.4"/></filter></defs>"##;
    let find = |l: &str| {
        GREETING.lines().find_map(|line| {
            let mut f = line.split('|');
            (f.next()? == l).then_some(())?;
            Some((
                f.next()?.parse::<f32>().ok()?,
                f.next()?.parse::<f32>().ok()?,
                f.next()?,
            ))
        })
    };
    let (w, h, d) = find(lang).or_else(|| find("en"))?;
    // The script is slim: a hairline of gold fills it out. Block letters are
    // heavier, and look as large when they're lower.
    let block = matches!(lang, "hi" | "ja" | "zh-Hans");
    let (tall, thick) = if block { (42.0, 0.0) } else { (56.5, 1.0) };
    let k = (292.0 / w).min(tall / h);
    let at = MID - vec2(w, h) * k / 2.0;
    let layer = |down: f32, colour: &str, width: f32, more: &str| {
        let (down, width) = (down / k, width / k);
        format!(
            r#"<path d="{d}" transform="translate(0 {down})" fill="{colour}" stroke="{colour}" stroke-width="{width}"{more}/>"#
        )
    };
    Some(format!(
        r#"{GOLD}<g transform="translate({} {}) scale({k})" stroke-linejoin="round" stroke-linecap="round">{}{}{}{}</g>"#,
        at.x,
        at.y,
        layer(3.5, "#2a000a", 5.0, r#" opacity=".75" filter="url(#dim)""#),
        layer(1.7, "#4d0212", 4.2, ""),
        layer(0.0, "#7a0a18", 3.6, ""),
        layer(0.0, "url(#gold)", thick, ""),
    ))
}

/// A little four-pointed twinkle.
fn sparkle(p: &egui::Painter, at: Pos2, r: f32, much: f32) {
    if much <= 0.0 {
        return;
    }
    let c = with_alpha(Color32::from_rgb(0xff, 0xfb, 0xe6), much);
    glow(p, at, r * 1.5, with_alpha(GOLD, 0.6 * much));
    let mut m = Mesh::default();
    m.colored_vertex(at, c);
    for n in 0..8 {
        let a = n as f32 * std::f32::consts::FRAC_PI_4;
        let reach = if n % 2 == 0 { r * (0.5 + 0.5 * much) } else { r * 0.17 };
        m.colored_vertex(at + reach * vec2(a.cos(), a.sin()), c);
    }
    for n in 0..8 {
        m.add_triangle(0, 1 + n, 1 + (n + 1) % 8);
    }
    p.add(m);
}

/// A soft round glow: `c` in the middle, nothing at the edge.
fn glow(p: &egui::Painter, at: Pos2, r: f32, c: Color32) {
    const N: u32 = 28;
    let mut m = Mesh::default();
    m.colored_vertex(at, c);
    // A ring half way out, dimmer than half, so it falls off softly.
    for (reach, much) in [(0.5, 0.34), (1.0, 0.0)] {
        for n in 0..N {
            let a = n as f32 / N as f32 * std::f32::consts::TAU;
            m.colored_vertex(at + r * reach * vec2(a.cos(), a.sin()), c.gamma_multiply(much));
        }
    }
    for n in 0..N {
        let next = (n + 1) % N;
        m.add_triangle(0, 1 + n, 1 + next);
        m.add_triangle(1 + n, 1 + N + n, 1 + next);
        m.add_triangle(1 + next, 1 + N + n, 1 + N + next);
    }
    p.add(m);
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
    fn only_this_release_has_it_and_only_over_christmas() {
        let d = |m, d| jiff::civil::date(2026, m, d);
        assert!(on("0.4.0", d(12, 20)) && on("0.4.0", d(12, 25)) && on("0.4.0", d(12, 31)));
        assert!(!on("0.4.0", d(12, 19)) && !on("0.4.0", d(1, 1)));
        assert!(!on("0.4.1", d(12, 25)));
    }

    #[test]
    fn the_scene_takes_the_cards_colour() {
        assert!(SCENE.contains(GROUND));
        let c = Color32::from_rgb(200, 40, 90);
        let of = |l: &str| draw(l, c, 1.0).expect("the scene draws");
        let en = of("en");
        assert_eq!(en.size, [504, 180]);
        assert_eq!(en[(250, 178)], c);
        assert_ne!(en[(250, 60)], c);
        // Each language has its own greeting; one without any gets English.
        for l in crate::i18n::Lang::ALL.iter().map(|l| l.code()).filter(|l| *l != "en") {
            assert!(GREETING.lines().any(|x| x.starts_with(&format!("{l}|"))), "{l}");
            assert_ne!(of(l).pixels, en.pixels, "{l}");
        }
        assert_eq!(of("xx").pixels, en.pixels);
    }
}
