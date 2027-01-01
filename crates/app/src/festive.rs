//! The What's new card in festive dress: a scene across its top with a
//! greeting in it, and the card as ever below. Each has one release and its
//! days; every other release, and any other day, has the normal card. They're
//! kept for another year (the maintainer, 24 Dec 2026): set that file's
//! `RELEASE` to the new release's version.
//!
//! A scene is an SVG, drawn once for the screen's scale with the greeting's
//! lettering on it (`scripts/festive-cards/` makes both). What moves is painted
//! over it, and only while the window is in front.

mod christmas;
mod newyear;

use crate::motion::with_alpha;
use crate::theme::Theme;
use egui::{Color32, CornerRadius, Mesh, Pos2, Rect, Ui, Vec2, pos2, vec2};
use resvg::{tiny_skia, usvg};

/// A scene's own size. It's as wide as the card.
pub const SIZE: Vec2 = vec2(504.0, 180.0);
/// The colour along the bottom of a drawing: it takes the card's, so the
/// scene ends in the card's edge.
const GROUND: &str = "#010203";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Festive {
    Christmas,
    NewYear,
}

impl Festive {
    const ALL: [Festive; 2] = [Festive::Christmas, Festive::NewYear];

    /// The one `release`'s card wears on `day`.
    fn on(release: &str, day: jiff::civil::Date) -> Option<Festive> {
        Festive::ALL.into_iter().find(|f| {
            release == f.release()
                && match f {
                    Festive::Christmas => christmas::on(day),
                    Festive::NewYear => newyear::on(day),
                }
        })
    }

    /// The one `release`'s card wears today.
    pub fn today(release: Option<&str>) -> Option<Festive> {
        Festive::on(release?, jiff::Zoned::now().date())
    }

    /// The release whose card it is.
    pub fn release(self) -> &'static str {
        match self {
            Festive::Christmas => christmas::RELEASE,
            Festive::NewYear => newyear::RELEASE,
        }
    }

    /// The scene's two colours in turn, for the icons of the card's points.
    pub fn colour(self, t: &Theme, k: usize) -> Color32 {
        match self {
            Festive::Christmas => christmas::colour(t, k),
            Festive::NewYear => newyear::colour(t, k),
        }
    }

    fn art(self) -> &'static Art {
        match self {
            Festive::Christmas => &christmas::ART,
            Festive::NewYear => &newyear::ART,
        }
    }
}

/// What a scene is made of.
struct Art {
    scene: &'static str,
    /// The greeting's outlines in each language: `en|width|height|path`.
    greeting: &'static str,
    letters: Lettering,
    /// The middle of the year under the greeting (the outlines' `year`).
    year: Option<Pos2>,
}

/// How the greeting is painted.
struct Lettering {
    mid: Pos2,
    /// Its colours from top to bottom.
    face: [&'static str; 4],
    /// The edges under the letters: how far down, colour and width. The
    /// first is a soft shadow.
    under: [(f32, &'static str, f32); 3],
}

/// The scene as drawn for one card, language, card colour and scale.
struct Drawn {
    of: (Festive, &'static str, Color32, f32),
    tex: egui::TextureHandle,
}

/// The scene on an open card.
#[derive(Default)]
pub struct Scene {
    drawn: Option<Drawn>,
    /// How long it has moved, in seconds: it stands still behind other windows.
    time: f32,
}

impl Scene {
    /// A scene that starts `time` seconds in (stills).
    pub fn at(time: f32) -> Scene {
        Scene { drawn: None, time }
    }
}

/// Where a scene's moving parts are painted.
struct Stage {
    p: egui::Painter,
    rect: Rect,
    /// How much wider than the drawing it is.
    k: f32,
    time: f32,
    /// The card's corner radius.
    corner: f32,
}

impl Stage {
    fn spot(&self, p: Pos2) -> Pos2 {
        pos2(self.rect.left() + p.x * self.k, self.rect.top() + p.y)
    }
}

fn draw(art: &Art, lang: &str, ground: Color32, scale: f32) -> Option<egui::ColorImage> {
    let c = format!("#{:02x}{:02x}{:02x}", ground.r(), ground.g(), ground.b());
    let scene = art.scene.trim_end().strip_suffix("</svg>")?.replace(GROUND, &c);
    let svg = scene + &greeting(art, lang)? + "</svg>";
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
pub fn banner(card: Festive, scene: &mut Scene, ui: &mut Ui, t: &Theme, margin: f32, radius: u8) {
    let at = ui.cursor().min - vec2(margin, margin);
    let rect = Rect::from_min_size(at, vec2(ui.available_width() + 2.0 * margin, SIZE.y));
    ui.allocate_space(vec2(1.0, SIZE.y - margin));

    let (ground, scale) = (t.popup(), ui.ctx().pixels_per_point());
    let of = (card, crate::i18n::current().code(), ground, scale);
    if scene.drawn.as_ref().is_none_or(|d| d.of != of) {
        scene.drawn = draw(card.art(), of.1, ground, scale).map(|img| Drawn {
            of,
            tex: ui.ctx().load_texture("festive", img, egui::TextureOptions::LINEAR),
        });
    }
    if let Some(d) = &scene.drawn {
        egui::Image::new(egui::load::SizedTexture::from_handle(&d.tex))
            .corner_radius(CornerRadius {
                nw: radius,
                ne: radius,
                sw: 0,
                se: 0,
            })
            .paint_at(ui, rect);
    }

    // It moves only while the window is in front.
    if ui.input(|i| i.focused) {
        scene.time += ui.input(|i| i.unstable_dt).min(0.1);
        crate::motion::while_working(ui.ctx());
    }
    let stage = Stage {
        p: ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())),
        rect,
        k: rect.width() / SIZE.x,
        time: scene.time,
        corner: f32::from(radius),
    };
    match card {
        Festive::Christmas => christmas::paint(&stage),
        Festive::NewYear => newyear::paint(&stage),
    }
}

/// The greeting in its lettering, as SVG over the scene.
fn greeting(art: &Art, lang: &str) -> Option<String> {
    let look = &art.letters;
    let face: String = ["0", ".38", ".62", "1"]
        .iter()
        .zip(look.face)
        .map(|(at, c)| format!(r#"<stop offset="{at}" stop-color="{c}"/>"#))
        .collect();
    let defs = format!(
        r#"<defs><linearGradient id="face" x1="0" y1="0" x2="0" y2="1">{face}</linearGradient><filter id="dim" x="-15%" y="-40%" width="130%" height="190%"><feGaussianBlur stdDeviation="3.4"/></filter></defs>"#
    );
    // The script is slim: a hairline of its colour fills it out. Block letters
    // are heavier, and look as large when they're lower.
    let block = matches!(lang, "hi" | "ja" | "zh-Hans");
    let (tall, thick) = if block { (42.0, 0.0) } else { (56.5, 1.0) };
    let mut svg = defs + &line(art, lang, look.mid, tall, thick).or_else(|| line(art, "en", look.mid, tall, thick))?;
    if let Some(mid) = art.year {
        svg += &line(art, "year", mid, 12.5, 0.3)?;
    }
    Some(svg)
}

/// One of the outlines in the lettering's layers, `tall` at most.
fn line(art: &Art, which: &str, mid: Pos2, tall: f32, thick: f32) -> Option<String> {
    let (w, h, d) = art.greeting.lines().find_map(|line| {
        let mut f = line.split('|');
        (f.next()? == which).then_some(())?;
        Some((
            f.next()?.parse::<f32>().ok()?,
            f.next()?.parse::<f32>().ok()?,
            f.next()?,
        ))
    })?;
    let k = (292.0 / w).min(tall / h);
    let at = mid - vec2(w, h) * k / 2.0;
    let layer = |down: f32, colour: &str, width: f32, more: &str| {
        let (down, width) = (down / k, width / k);
        format!(
            r#"<path d="{d}" transform="translate(0 {down})" fill="{colour}" stroke="{colour}" stroke-width="{width}"{more}/>"#
        )
    };
    let soft = [r#" opacity=".75" filter="url(#dim)""#, "", ""];
    let under: String = (art.letters.under.iter().zip(soft))
        .map(|(&(down, colour, width), more)| layer(down, colour, width, more))
        .collect();
    Some(format!(
        r#"<g transform="translate({} {}) scale({k})" stroke-linejoin="round" stroke-linecap="round">{under}{}</g>"#,
        at.x,
        at.y,
        layer(0.0, "url(#face)", thick, ""),
    ))
}

/// A little four-pointed twinkle.
pub fn sparkle(p: &egui::Painter, at: Pos2, r: f32, much: f32) {
    if much <= 0.0 {
        return;
    }
    let c = with_alpha(Color32::from_rgb(0xff, 0xfb, 0xe6), much);
    glow(
        p,
        at,
        r * 1.5,
        with_alpha(Color32::from_rgb(0xff, 0xd2, 0x5a), 0.6 * much),
    );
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
pub fn glow(p: &egui::Painter, at: Pos2, r: f32, c: Color32) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_has_its_own_release_and_days() {
        let on = |r, y, m, d| Festive::on(r, jiff::civil::date(y, m, d));
        let new_year = Some(Festive::NewYear);
        assert_eq!(on("0.4.2", 2026, 12, 31), None);
        assert_eq!(on("0.4.2", 2027, 1, 1), new_year);
        assert_eq!(on("0.4.2", 2027, 1, 14), new_year);
        assert_eq!(on("0.4.2", 2027, 1, 15), None);
        // The scene says 2027.
        assert_eq!(on("0.4.2", 2028, 1, 1), None);
        for other in ["0.4.0", "0.4.1", "0.4.3"] {
            assert_eq!(on(other, 2027, 1, 1), None, "{other}");
        }
        assert_eq!(on("0.4.0", 2026, 12, 25), Some(Festive::Christmas));
        assert_eq!(on("0.4.0", 2026, 12, 19), None);
        for other in ["0.4.1", "0.4.2"] {
            assert_eq!(on(other, 2026, 12, 25), None, "{other}");
        }
    }

    #[test]
    fn a_scene_takes_the_cards_colour_and_greets_in_every_language() {
        let c = Color32::from_rgb(200, 40, 90);
        for f in Festive::ALL {
            let art = f.art();
            assert!(art.scene.contains(GROUND), "{f:?}");
            let of = |l: &str| draw(art, l, c, 1.0).expect("the scene draws");
            let en = of("en");
            assert_eq!(en.size, [504, 180]);
            for x in [1, 250, 502] {
                assert_eq!(en[(x, 179)], c, "{f:?}");
            }
            assert_ne!(en[(250, 60)], c);
            // Each language has its own greeting; one without any gets English.
            for l in crate::i18n::Lang::ALL.iter().map(|l| l.code()).filter(|l| *l != "en") {
                assert!(
                    art.greeting.lines().any(|x| x.starts_with(&format!("{l}|"))),
                    "{f:?} {l}"
                );
                assert_ne!(of(l).pixels, en.pixels, "{f:?} {l}");
            }
            assert_eq!(of("xx").pixels, en.pixels);
            assert_eq!(art.year.is_some(), art.greeting.lines().any(|x| x.starts_with("year|")));
        }
    }
}
