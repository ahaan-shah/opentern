//! Emoji in colour, wherever text is drawn.
//!
//! egui can't draw colour fonts, so the text keeps its one-colour emoji (Noto
//! Emoji, `theme::install_fonts`), which give each its width, and just before
//! a frame is painted their shapes are swapped for Twemoji's pictures. It
//! works on the finished frame, so every label, text field, chart and script
//! table gets it, and the text, the cursor, selecting and copying don't change.
//!
//! Symbols that are text first (▶ ✔ ☀ ©) stay text unless U+FE0F follows
//! them, as in a browser. The pictures are packed by `scripts/emoji-pack.py`.

use egui::epaint::{ClippedShape, Mesh, TextShape, Vertex};
use egui::{Color32, ColorImage, Context, FullOutput, Pos2, Shape, TextureHandle, TextureOptions, Vec2, pos2, vec2};
use resvg::{tiny_skia, usvg};
use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, LazyLock};

static PACK: &[u8] = include_bytes!("../assets/emoji/twemoji.bin");

/// Pictures kept ready; past this they're dropped and drawn again as needed.
const KEEP: usize = 1024;
const AS_PICTURE: char = '\u{FE0F}';
const AS_TEXT: char = '\u{FE0E}';
const KEYCAP: char = '\u{20E3}';

struct Entry {
    /// The characters, without U+FE0F.
    seq: Vec<char>,
    /// A picture on its own, without U+FE0F after it.
    alone: bool,
    chunk: (usize, usize),
    svg: (usize, usize),
}

struct Index {
    entries: Vec<Entry>,
    /// Entries by first character, the longest first.
    by_first: HashMap<char, Vec<usize>>,
    chunks: &'static [u8],
}

fn inflate(z: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(z).read_to_end(&mut out).ok()?;
    Some(out)
}

static INDEX: LazyLock<Index> = LazyLock::new(|| {
    let (len, rest) = PACK.split_at(4);
    let len = u32::from_le_bytes([len[0], len[1], len[2], len[3]]) as usize;
    let (head, chunks) = rest.split_at(len);
    let head = String::from_utf8(inflate(head).unwrap_or_default()).unwrap_or_default();
    let entries: Vec<Entry> = head
        .lines()
        .filter_map(|l| {
            let mut f = l.split(' ');
            let seq = f
                .next()?
                .split('-')
                .map(|h| u32::from_str_radix(h, 16).ok().and_then(char::from_u32))
                .collect::<Option<_>>()?;
            let alone = f.next()? == "1";
            let mut n = || f.next()?.parse::<usize>().ok();
            Some(Entry {
                seq,
                alone,
                chunk: (n()?, n()?),
                svg: (n()?, n()?),
            })
        })
        .collect();
    let mut by_first: HashMap<char, Vec<usize>> = HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        by_first.entry(e.seq[0]).or_default().push(i);
    }
    for v in by_first.values_mut() {
        v.sort_by_key(|&i| std::cmp::Reverse(entries[i].seq.len()));
    }
    Index {
        entries,
        by_first,
        chunks,
    }
});

/// Whether `text` may hold an emoji: cheap, as it's asked of all text drawn.
fn maybe(text: &str) -> bool {
    !text.is_ascii()
        && text
            .chars()
            .any(|c| c == KEYCAP || (!c.is_ascii() && INDEX.by_first.contains_key(&c)))
}

/// Whether `text` is one emoji and nothing else.
pub fn is_one(text: &str) -> bool {
    let c: Vec<char> = text.chars().collect();
    !c.is_empty() && find(c.len(), |k| c[k], 0).is_some_and(|(_, n)| n == c.len())
}

/// The emoji that starts at `at`: its entry and how many characters it takes.
fn find(len: usize, chr: impl Fn(usize) -> char, at: usize) -> Option<(usize, usize)> {
    let list = INDEX.by_first.get(&chr(at))?;
    list.iter().find_map(|&i| {
        let e = &INDEX.entries[i];
        let mut k = at + 1;
        let mut marked = false;
        for &want in &e.seq[1..] {
            while k < len && chr(k) == AS_PICTURE {
                k += 1;
            }
            if k >= len || chr(k) != want {
                return None;
            }
            k += 1;
        }
        while k < len && chr(k) == AS_PICTURE {
            marked = true;
            k += 1;
        }
        let text = k < len && chr(k) == AS_TEXT;
        ((e.alone || marked) && !text).then_some((i, k - at))
    })
}

fn render(entry: usize, px: u32) -> Option<ColorImage> {
    let e = &INDEX.entries[entry];
    let chunk = inflate(INDEX.chunks.get(e.chunk.0..e.chunk.0 + e.chunk.1)?)?;
    let svg = chunk.get(e.svg.0..e.svg.0 + e.svg.1)?;
    let tree = usvg::Tree::from_data(svg, &usvg::Options::default()).ok()?;
    let mut pm = tiny_skia::Pixmap::new(px, px)?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let k = px as f32 / w.max(h);
    let at =
        tiny_skia::Transform::from_scale(k, k).post_translate((px as f32 - w * k) / 2.0, (px as f32 - h * k) / 2.0);
    resvg::render(&tree, at, &mut pm.as_mut());
    Some(ColorImage::from_rgba_premultiplied([px as usize; 2], pm.data()))
}

#[derive(Default)]
struct Emoji {
    /// By entry and size in pixels, so each is drawn sharp.
    ready: HashMap<(usize, u32), Option<TextureHandle>>,
}

pub fn install(ctx: &Context) {
    ctx.add_plugin(Emoji::default());
}

impl egui::Plugin for Emoji {
    fn debug_name(&self) -> &'static str {
        "emoji"
    }

    fn output_hook(&mut self, ctx: &Context, output: &mut FullOutput) {
        if self.ready.len() > KEEP {
            self.ready.clear();
        }
        let before = self.ready.len();
        let mut i = 0;
        while i < output.shapes.len() {
            let clip = output.shapes[i].clip_rect;
            let over = self.swap(ctx, &mut output.shapes[i].shape, clip);
            i += 1;
            if !over.is_empty() {
                let n = over.len();
                let over = over.into_iter().map(|shape| ClippedShape { clip_rect: clip, shape });
                output.shapes.splice(i..i, over);
                i += n;
            }
        }
        // The frame's textures were collected before this ran.
        if self.ready.len() != before {
            let new = ctx.tex_manager().write().take_delta();
            output.textures_delta.append(new);
        }
    }
}

impl Emoji {
    /// Takes the emoji out of `shape`'s text; the pictures to draw over it.
    fn swap(&mut self, ctx: &Context, shape: &mut Shape, clip: egui::Rect) -> Vec<Shape> {
        match shape {
            Shape::Text(t) if maybe(&t.galley.job.text) => self.text(ctx, t, clip),
            Shape::Vec(v) => {
                let mut i = 0;
                while i < v.len() {
                    let over = self.swap(ctx, &mut v[i], clip);
                    i += 1;
                    let n = over.len();
                    v.splice(i..i, over);
                    i += n;
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn text(&mut self, ctx: &Context, t: &mut TextShape, clip: egui::Rect) -> Vec<Shape> {
        let mut out = Vec::new();
        let ppp = ctx.pixels_per_point();
        let turn = egui::emath::Rot2::from_angle(t.angle);
        // One glyph per character, but an emoji drawn as several glyphs repeats
        // its first character in them, so the text is what's read; only a line
        // cut short with "…" no longer matches it.
        let text: Vec<char> = t.galley.job.text.chars().collect();
        // Shaping can make more glyphs than characters (Arabic does), so
        // each line starts from its place in the text, not from a count.
        let lines: Vec<usize> = std::iter::once(0)
            .chain(text.iter().enumerate().filter(|(_, c)| **c == '\n').map(|(i, _)| i + 1))
            .collect();
        let (mut next, mut line) = (0, 0);
        let last = t.galley.rows.len().saturating_sub(1);
        for r in 0..t.galley.rows.len() {
            let placed = &t.galley.rows[r];
            let start = next;
            if placed.ends_with_newline {
                line += 1;
                next = lines.get(line).copied().unwrap_or(text.len());
            } else {
                next += placed.row.glyphs.len();
            }
            let cut = t.galley.elided && r == last;
            // A long script: only the lines on screen.
            if t.angle == 0.0 {
                let y = t.pos.y + placed.pos.y;
                if y > clip.bottom() || y + placed.row.size.y < clip.top() {
                    continue;
                }
            }
            let row = placed.row.clone();
            let offset = placed.pos.to_vec2();
            let chr = |k: usize| match text.get(start + k) {
                Some(&c) if !cut => c,
                _ => row.glyphs[k].chr,
            };
            let mut at = 0;
            while at < row.glyphs.len() {
                // An emoji's first glyph is its first character: if the text
                // read here says otherwise, it's out of step, so leave it be.
                let Some((entry, n)) = find(row.glyphs.len(), chr, at).filter(|_| row.glyphs[at].chr == chr(at)) else {
                    at += 1;
                    continue;
                };
                let glyphs = &row.glyphs[at..at + n];
                at += n;
                // What the font drew for it: where the picture goes.
                let quads: Vec<usize> = glyphs
                    .iter()
                    .filter(|g| !g.uv_rect.is_nothing())
                    .map(|g| g.first_vertex as usize)
                    .filter(|&v| v + 4 <= row.visuals.mesh.vertices.len())
                    .collect();
                let Some(&first) = quads.first() else { continue };
                let mut ink = egui::Rect::NOTHING;
                for &q in &quads {
                    for v in &row.visuals.mesh.vertices[q..q + 4] {
                        ink.extend_with(v.pos);
                    }
                }
                let g = &glyphs[0];
                // A zoomed layer scales the mesh, not the glyphs. By height:
                // italics slant the quad.
                let v = &row.visuals.mesh.vertices;
                let drawn = (v[first + 3].pos.y - v[first].pos.y).abs();
                let zoom = if g.uv_rect.size.y > 0.0 {
                    drawn / g.uv_rect.size.y
                } else {
                    1.0
                };
                let advance: f32 = glyphs.iter().map(|g| g.advance_width).sum();
                // A keycap is as narrow as its digit; the rest fill their width.
                let side = if (at - n..at).any(|k| chr(k) == KEYCAP) {
                    ink.height() * 1.25
                } else {
                    advance * zoom * 0.94
                };
                let px = (side * ppp).round().clamp(1.0, 512.0);
                let mut color = row.visuals.mesh.vertices[first].color;
                if color == Color32::PLACEHOLDER {
                    color = t.fallback_color;
                }
                let color = t.override_text_color.unwrap_or(color);
                let tint = Color32::WHITE.gamma_multiply(color.a() as f32 / 255.0 * t.opacity_factor);
                let Some(tex) = self.picture(ctx, entry, px as u32) else {
                    continue;
                };

                let rows = &mut Arc::make_mut(&mut t.galley).rows;
                let mesh = &mut Arc::make_mut(&mut rows[r].row).visuals.mesh;
                for q in quads {
                    for v in &mut mesh.vertices[q..q + 4] {
                        v.pos = ink.center();
                    }
                }
                let half = Vec2::splat(px / ppp / 2.0);
                let mut min = ink.center() + offset - half;
                if t.angle == 0.0 {
                    let on = |v: f32| (v * ppp).round() / ppp;
                    min = pos2(on(t.pos.x + min.x) - t.pos.x, on(t.pos.y + min.y) - t.pos.y);
                }
                out.push(Shape::mesh(quad(tex, tint, |c| {
                    t.pos + turn * (min.to_vec2() + c * half * 2.0)
                })));
            }
        }
        out
    }

    fn picture(&mut self, ctx: &Context, entry: usize, px: u32) -> Option<egui::TextureId> {
        self.ready
            .entry((entry, px))
            .or_insert_with(|| Some(ctx.load_texture("emoji", render(entry, px)?, TextureOptions::LINEAR)))
            .as_ref()
            .map(|t| t.id())
    }
}

fn quad(tex: egui::TextureId, tint: Color32, at: impl Fn(Vec2) -> Pos2) -> Mesh {
    let mut m = Mesh::with_texture(tex);
    for c in [vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(1.0, 1.0)] {
        m.vertices.push(Vertex {
            pos: at(c),
            uv: c.to_pos2(),
            color: tint,
        });
    }
    m.indices = vec![0, 1, 2, 2, 1, 3];
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken(s: &str) -> Vec<String> {
        let c: Vec<char> = s.chars().collect();
        let (mut at, mut out) = (0, Vec::new());
        while at < c.len() {
            match find(c.len(), |k| c[k], at) {
                Some((_, n)) => {
                    out.push(c[at..at + n].iter().collect());
                    at += n;
                }
                None => at += 1,
            }
        }
        out
    }

    #[test]
    fn finds_whole_emoji_and_leaves_text_alone() {
        assert_eq!(taken("🟢 LONG 🔴 SHORT"), ["🟢", "🔴"]);
        assert_eq!(taken("👨‍👩‍👧👍🏽🇮🇳❤️1️⃣"), ["👨‍👩‍👧", "👍🏽", "🇮🇳", "❤️", "1️⃣"]);
        assert!(taken("▶ ✔ © ™ 123 #").is_empty());
        assert!(taken("⚡\u{FE0E}").is_empty());
        assert_eq!(taken("▶️"), ["▶️"]);
        assert!(!maybe("RSI 14 — été"));
    }

    #[test]
    fn every_picture_renders() {
        assert!(INDEX.entries.len() > 4000);
        for i in (0..INDEX.entries.len()).step_by(37) {
            let img = render(i, 24).unwrap_or_else(|| panic!("{:?}", INDEX.entries[i].seq));
            assert!(img.pixels.iter().any(|p| p.a() > 0), "{:?}", INDEX.entries[i].seq);
        }
    }

    #[test]
    fn text_gets_pictures_in_the_same_frame() {
        let ctx = Context::default();
        crate::theme::install_fonts(&ctx, "Inter");
        install(&ctx);
        let mut texts = [
            "🟢 long 🔴 short",
            "👨‍👩‍👧 🇮🇳 👍🏽 1️⃣ ❤️",
            "plain ✔ text",
            // More glyphs than characters, then lines after it.
            "الله\n🟡 x\nabc 🔵",
            "a\r\n🟣 b\r\nabc 🟠",
        ]
        .into_iter();
        for want in [2, 5, 0, 2, 2] {
            let text = texts.next().unwrap();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.label(text);
            });
            let pictures: Vec<egui::TextureId> = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    Shape::Mesh(m) => Some(m.texture_id),
                    _ => None,
                })
                .collect();
            assert_eq!(pictures.len(), want, "{text}");
            let sent = format!("{:?}", out.textures_delta.set.keys().copied().collect::<Vec<_>>());
            for p in pictures {
                assert!(sent.contains(&format!("{p:?}")), "{text}: its picture comes with it");
            }
            out.textures_delta.clear();
        }
    }

    /// Where a text's pictures go (their left edges), top to bottom.
    fn pictures_at(ctx: &Context, text: &str) -> Vec<f32> {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.label(text);
        });
        // Debug builds check the pictures sent were handled.
        out.textures_delta.clear();
        let mut at: Vec<(f32, f32)> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Mesh(m) => Some(m.calc_bounds()),
                _ => None,
            })
            .map(|r| (r.top(), r.left()))
            .collect();
        at.sort_by(|a, b| a.partial_cmp(b).unwrap());
        at.into_iter().map(|(_, x)| x).collect()
    }

    #[test]
    fn pictures_stay_on_their_emoji_after_shaped_or_crlf_lines() {
        let ctx = Context::default();
        crate::theme::install_fonts(&ctx, "Inter");
        install(&ctx);
        let alone = [pictures_at(&ctx, "🟢 x"), pictures_at(&ctx, "abc 🔴")].concat();
        assert_eq!(alone.len(), 2);
        for text in ["الله\n🟢 x\nabc 🔴", "a\r\n🟢 x\r\nabc 🔴", "a\n🟢 x\nabc 🔴"] {
            let got = pictures_at(&ctx, text);
            assert_eq!(got.len(), 2, "{text:?}");
            for (g, w) in got.iter().zip(&alone) {
                assert!((g - w).abs() < 0.5, "{text:?}: a picture at {g}, not {w}");
            }
        }
    }
}
