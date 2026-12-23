//! A theme switch fades from one look to the other: each window's last frame
//! in the old theme is kept as a picture on the graphics card, the new theme
//! is on at once beneath it, and the picture fades away. Mixing the two
//! themes' colours instead laid every text out again on every frame, and
//! what differs between dark and light jumped halfway.
//!
//! Without OpenGL (Direct3D on some Windows computers, and tests) there's no
//! picture, and `ThemeState` mixes the colours.

use eframe::glow::{self, HasContext as _};
use egui::{Color32, Id, LayerId, Order, Pos2, Rect, TextureId, ViewportId, pos2, vec2};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

/// One window's picture.
#[derive(Default)]
struct Shot {
    texture: Option<glow::Texture>,
    /// The texture's name in egui, from the frame after it was made.
    id: Option<TextureId>,
    /// The window's size when it was taken, in pixels (0: none).
    size: [u32; 2],
    /// Taken for the switch under way.
    fresh: bool,
}

/// The windows' pictures, kept until the next switch (empty in between).
#[derive(Clone, Default)]
pub(crate) struct Pictures(Arc<Mutex<HashMap<ViewportId, Shot>>>);

impl Pictures {
    fn shots(&self) -> std::sync::MutexGuard<'_, HashMap<ViewportId, Shot>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Names new textures, so egui can draw them. Whether pictures can be
    /// taken at all (OpenGL).
    pub(crate) fn register(&self, frame: &mut eframe::Frame) -> bool {
        if frame.gl().is_none() {
            return false;
        }
        for s in self.shots().values_mut() {
            if s.id.is_none()
                && let Some(t) = s.texture
            {
                s.id = Some(frame.register_native_glow_texture(t));
            }
        }
        true
    }

    /// Whether the main window has its picture.
    pub(crate) fn ready(&self) -> bool {
        self.shots()
            .get(&ViewportId::ROOT)
            .is_some_and(|s| s.id.is_some() && s.fresh)
    }

    /// A new switch: every picture is to be taken again. Those still fading
    /// (`fading`) show until then.
    pub(crate) fn ask(&self, fading: bool) {
        for s in self.shots().values_mut() {
            s.fresh = false;
            if !fading {
                s.size = [0; 2];
            }
        }
    }

    /// The window's picture over everything, `alpha` strong.
    pub(crate) fn draw(&self, ctx: &egui::Context, alpha: f32) {
        let (id, [w, h]) = match self.shots().get(&ctx.viewport_id()) {
            Some(Shot { id: Some(id), size, .. }) => (*id, *size),
            _ => return,
        };
        let ppp = ctx.pixels_per_point();
        let now = ctx.content_rect().size() * ppp;
        // Resized since: it no longer fits.
        if (now.x - w as f32).abs() > 1.0 || (now.y - h as f32).abs() > 1.0 {
            return;
        }
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32) / ppp);
        // OpenGL's rows start at the bottom.
        let uv = Rect::from_min_max(pos2(0.0, 1.0), pos2(1.0, 0.0));
        let tint = Color32::from_white_alpha((alpha.clamp(0.0, 1.0) * 255.0).round() as u8);
        ctx.layer_painter(layer()).image(id, rect, uv, tint);
    }

    /// Takes the window's picture once this frame is drawn; `keep` false
    /// empties it instead (a window's worth of graphics memory).
    pub(crate) fn take(&self, ctx: &egui::Context, keep: bool) {
        let vp = ctx.viewport_id();
        let to = self.clone();
        let copy = eframe::egui_glow::CallbackFn::new(move |info, painter| {
            let gl = painter.gl();
            let [w, h] = if keep { info.screen_size_px } else { [1, 1] };
            let mut shots = to.shots();
            let shot = shots.entry(vp).or_default();
            shot.size = [0; 2];
            shot.fresh = false;
            // SAFETY: this window's context is current while it paints, and
            // the texture is ours.
            unsafe {
                while gl.get_error() != glow::NO_ERROR {}
                let Some(tex) = shot.texture.or_else(|| gl.create_texture().ok()) else {
                    return;
                };
                shot.texture = Some(tex);
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                for (what, how) in [
                    (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
                    (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
                    (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                    (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                ] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, what, how as i32);
                }
                gl.copy_tex_image_2d(glow::TEXTURE_2D, 0, glow::RGB, 0, 0, w as i32, h as i32, 0);
                if keep && gl.get_error() == glow::NO_ERROR {
                    shot.size = [w, h];
                    shot.fresh = true;
                }
            }
        });
        ctx.layer_painter(layer()).add(egui::PaintCallback {
            rect: ctx.content_rect(),
            callback: Arc::new(copy),
        });
    }
}

/// Above everything else in the window.
fn layer() -> LayerId {
    LayerId::new(Order::Debug, Id::new("theme-fade"))
}
