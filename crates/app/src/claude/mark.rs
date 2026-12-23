//! The panel's marks. The agents' face (the rail button, the agent picker)
//! is drawn by hand. The Claude mark is rendered once from
//! `assets/claude.svg` into a white mask, then tinted and rotated for the
//! spinner. Antigravity's mark (`assets/antigravity.svg`) is drawn the same
//! way, in its own colours: only `color`'s alpha is used.
//!
//! The glyph is Simple Icons' "Claude" (CC0-1.0,
//! https://simpleicons.org). The Claude logo is a trademark of Anthropic; it's used
//! here only to name the integration with the user's own Claude Code.
//! Antigravity's is LobeHub's lobe-icons "antigravity-color" (MIT,
//! https://github.com/lobehub/lobe-icons); Antigravity and its logo are
//! trademarks of Google, used only to name the integration with the user's
//! own Antigravity CLI.

use crate::motion;
use crate::theme::Theme;
use egui::{Color32, CornerRadius, Rect, Response, Sense, TextureHandle, Ui, vec2};
use resvg::{tiny_skia, usvg};

/// Claude's brand colour.
pub const CLAUDE: Color32 = Color32::from_rgb(0xD9, 0x77, 0x57);

const SVG: &str = include_str!("../../assets/claude.svg");
const AGY_SVG: &str = include_str!("../../assets/antigravity.svg");
const PX: u32 = 128;
const WORDMARK_LIGHT: &str = include_str!("../../assets/opencode-wordmark-light.svg");
const WORDMARK_DARK: &str = include_str!("../../assets/opencode-wordmark-dark.svg");
/// OpenCode's wordmark: width over height (641 × 115).
pub const WORDMARK_ASPECT: f32 = 641.0 / 115.0;

/// OpenCode's wordmark (opencode.ai/brand, unaltered), for a dark or a
/// light background, rendered once at 128 pixels tall.
pub fn wordmark(ctx: &egui::Context, dark: bool) -> Option<TextureHandle> {
    let (name, svg) = if dark {
        ("opencode-wordmark-dark", WORDMARK_DARK)
    } else {
        ("opencode-wordmark-light", WORDMARK_LIGHT)
    };
    let id = egui::Id::new(name);
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return Some(t);
    }
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).ok()?;
    let h = PX;
    let w = (PX as f32 * WORDMARK_ASPECT).round() as u32;
    let mut pm = tiny_skia::Pixmap::new(w, h)?;
    let k = h as f32 / tree.size().height();
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    let img = egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], pm.data());
    let tex = ctx.load_texture(name, img, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    Some(tex)
}

/// A logo drawn from an SVG.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Claude,
    Antigravity,
}

fn texture_of(ctx: &egui::Context, mark: Mark) -> Option<TextureHandle> {
    let (name, svg) = match mark {
        Mark::Claude => ("claude-mark", SVG),
        Mark::Antigravity => ("agy-mark", AGY_SVG),
    };
    let id = egui::Id::new(name);
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return Some(t);
    }
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).ok()?;
    let mut pm = tiny_skia::Pixmap::new(PX, PX)?;
    let k = PX as f32 / tree.size().width().max(tree.size().height());
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    let img = egui::ColorImage::from_rgba_premultiplied([PX as usize, PX as usize], pm.data());
    let tex = ctx.load_texture(name, img, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    Some(tex)
}

/// Paints the mark in `rect`, tinted, turned by `angle` radians.
pub fn paint(ui: &Ui, rect: Rect, color: Color32, angle: f32) {
    paint_mark(ui, rect, Mark::Claude, color, angle);
}

/// Paints `mark` in `rect`, tinted, turned by `angle` radians.
pub fn paint_mark(ui: &Ui, rect: Rect, mark: Mark, color: Color32, angle: f32) {
    let Some(tex) = texture_of(ui.ctx(), mark) else { return };
    egui::Image::new(&tex)
        .tint(own(mark, color))
        .rotate(angle, vec2(0.5, 0.5))
        .paint_at(ui, rect);
}

/// Paints the mark upright on any painter.
pub fn paint_flat(p: &egui::Painter, rect: Rect, color: Color32) {
    paint_mark_flat(p, rect, Mark::Claude, color);
}

/// Paints `mark` upright on any painter.
pub fn paint_mark_flat(p: &egui::Painter, rect: Rect, mark: Mark, color: Color32) {
    let Some(tex) = texture_of(p.ctx(), mark) else { return };
    p.image(
        tex.id(),
        rect,
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        own(mark, color),
    );
}

/// The tint for `mark`: Claude's is a white mask tinted `color`;
/// Antigravity's keeps its own colours, faded with `color`.
fn own(mark: Mark, color: Color32) -> Color32 {
    match mark {
        Mark::Claude => color,
        Mark::Antigravity => Color32::from_white_alpha(color.a()),
    }
}

/// The agents' face: a disc in the theme's colours with two pill-shaped eyes
/// (the panel's own mark, whichever agent is picked). `blink` 0–1 closes
/// the eyes.
pub fn face(ui: &Ui, center: egui::Pos2, radius: f32, t: &Theme, alpha: f32, blink: f32) {
    let p = ui.painter();
    // The theme's own colours: its text tinted a touch toward its accent,
    // with eyes in its background.
    let disc = t.text.lerp_to_gamma(t.accent, 0.22);
    let eye = t.bg;
    p.circle_filled(center, radius, motion::with_alpha(disc, alpha));
    // Big, tall, rounded eyes; closing squashes them.
    let open = 1.0 - 0.88 * blink.clamp(0.0, 1.0);
    let (w, h) = (radius * 0.3, (radius * 0.66 * open).max(radius * 0.1));
    for dx in [-0.34, 0.34] {
        let c = center + vec2(radius * dx, -radius * 0.02);
        let eye_r = Rect::from_center_size(c, vec2(w, h));
        p.rect_filled(
            eye_r,
            CornerRadius::same((w / 2.0).round() as u8),
            motion::with_alpha(eye, alpha),
        );
    }
}

/// The rail button: like `widgets::tool_button`, with the face for a
/// glyph. It blinks as the pointer arrives and leaves.
pub fn rail_button(ui: &mut Ui, t: &Theme, tip: &str, active: bool, size: f32) -> Response {
    let (_, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    rail_look(ui, t, resp, tip, active)
}

/// Its look on a response the caller made (a desk's tab, dragged too).
pub fn rail_look(ui: &Ui, t: &Theme, resp: Response, tip: &str, active: bool) -> Response {
    let (rect, size) = (resp.rect, resp.rect.height());
    let hover = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::STANDARD);
    let on = motion::toggle(ui.ctx(), resp.id.with("on"), active, motion::MICRO);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let r = CornerRadius::same(7);
        p.rect_filled(rect, r, motion::with_alpha(t.hover_wash(), hover.max(on)));
        let blink = (hover * std::f32::consts::PI).sin();
        face(ui, rect.center(), size * 0.29, t, 0.82 + 0.18 * hover.max(on), blink);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip)
}
