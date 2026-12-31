//! Drives the real app headlessly: frames run in an egui context fed with
//! synthetic pointer and key events, against made-up (demo) data. Used to
//! test interaction (drawings, dialogs) the way a person would use it, and
//! for a random-input soak test.

use crate::app::App;
use crate::chart::draw::Tool;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};
use std::time::{Duration, Instant};

pub struct Driver {
    pub ctx: egui::Context,
    pub app: App,
    time: f64,
    pointer: Pos2,
    pub dir: std::path::PathBuf,
    /// The window's size (1400 × 900 unless a test sets another).
    pub screen: egui::Vec2,
    /// Keys held down for the next frames (Ctrl to add to a selection).
    pub mods: Modifiers,
    sent_mods: Modifiers,
    /// The mouse cursor the last `frame` asked for.
    pub cursor: egui::CursorIcon,
    /// The last text the app copied to the clipboard.
    pub copied: Option<String>,
    /// What the app told its window to do (move, maximize, close ...).
    pub window_cmds: Vec<egui::ViewportCommand>,
    /// How long the last `frame` would let pass before the next one.
    pub next_frame: Duration,
}

impl Driver {
    pub fn new(name: &str) -> Driver {
        let dir = std::env::temp_dir().join(format!("opentern-drive-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Driver::open(dir)
    }

    pub fn open(dir: std::path::PathBuf) -> Driver {
        Driver::open_as(dir, true)
    }

    /// Real data from the real services (ignored tests only).
    pub fn live(name: &str) -> Driver {
        let dir = std::env::temp_dir().join(format!("opentern-drive-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Driver::open_as(dir, false)
    }

    fn open_as(dir: std::path::PathBuf, demo: bool) -> Driver {
        // SAFETY: tests in this binary share these values and never remove them.
        unsafe {
            std::env::set_var("OPENTERN_HEADLESS", "1");
        }
        let store = opentern_core::Store::open(&dir).expect("open store");
        let ctx = egui::Context::default();
        let app = App::with_context(&ctx, Default::default(), store, demo);
        let mut d = Driver {
            ctx,
            app,
            time: 0.0,
            pointer: pos2(10.0, 10.0),
            dir,
            screen: vec2(1400.0, 900.0),
            mods: Modifiers::NONE,
            sent_mods: Modifiers::NONE,
            cursor: egui::CursorIcon::Default,
            copied: None,
            window_cmds: Vec::new(),
            next_frame: Duration::ZERO,
        };
        d.wait(|a| !a.chart.bars.is_empty());
        d
    }

    pub fn frame(&mut self, events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            // Held keys come as an event (egui keeps them from it), sent
            // when `mods` changes, so a test's own event still counts.
            events: (self.mods != self.sent_mods)
                .then_some(Event::ModifiersChanged(self.mods))
                .into_iter()
                .chain(events)
                .collect(),
            ..Default::default()
        };
        self.sent_mods = self.mods;
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.run_logic(ui.ctx());
            app.frame(ui)
        });
        out.textures_delta.clear();
        self.cursor = out.platform_output.cursor_icon;
        for c in out.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = c {
                self.copied = Some(text);
            }
        }
        if let Some(v) = out.viewport_output.remove(&egui::ViewportId::ROOT) {
            self.window_cmds.extend(v.commands);
            self.next_frame = v.repaint_delay;
        }
    }

    /// Runs a frame `dt` seconds after the last at `ppp` pixels a point, and
    /// says how long it took: the app's part, and turning its shapes into
    /// triangles (ms).
    pub fn timed(&mut self, dt: f64, ppp: f32) -> [f64; 2] {
        self.time += dt;
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            ..Default::default()
        };
        if let Some(v) = raw.viewports.get_mut(&egui::ViewportId::ROOT) {
            v.native_pixels_per_point = Some(ppp);
        }
        let app = &mut self.app;
        let start = Instant::now();
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.run_logic(ui.ctx());
            app.frame(ui)
        });
        let drawn = start.elapsed();
        out.textures_delta.clear();
        let start = Instant::now();
        std::hint::black_box(self.ctx.tessellate(out.shapes, out.pixels_per_point));
        [drawn, start.elapsed()].map(|d| d.as_secs_f64() * 1e3)
    }

    /// A picture of the window, `ppp` pixels a point, for looking at a
    /// screen without opening one. (Pictures in it, as logos, are left out.)
    pub fn picture(&mut self, path: &std::path::Path, ppp: f32) {
        let raw = |d: &mut Driver| {
            d.time += 1.0 / 60.0;
            let mut raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, d.screen)),
                time: Some(d.time),
                ..Default::default()
            };
            if let Some(v) = raw.viewports.get_mut(&egui::ViewportId::ROOT) {
                v.native_pixels_per_point = Some(ppp);
            }
            let app = &mut d.app;
            let mut out = d.ctx.run_ui(raw, |ui| {
                app.run_logic(ui.ctx());
                app.frame(ui)
            });
            out.textures_delta.clear();
            out
        };
        // (The first one is told the size, the second is laid out for it.)
        raw(self);
        raw(self);
        let out = raw(self);
        let meshes = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let font = self.ctx.fonts(|f| f.image());
        let [fw, fh] = font.size;
        let (w, h) = ((self.screen.x * ppp) as usize, (self.screen.y * ppp) as usize);
        let mut to = vec![[0.0f32; 4]; w * h];
        let texel = |x: f32, y: f32| -> [f32; 4] {
            let (x, y) = ((x * fw as f32 - 0.5).max(0.0), (y * fh as f32 - 0.5).max(0.0));
            let (x0, y0) = (x as usize, y as usize);
            let (fx, fy) = (x.fract(), y.fract());
            let at = |x: usize, y: usize| font.pixels[y.min(fh - 1) * fw + x.min(fw - 1)].to_array();
            let (a, b, c, d) = (at(x0, y0), at(x0 + 1, y0), at(x0, y0 + 1), at(x0 + 1, y0 + 1));
            std::array::from_fn(|i| {
                let mix = |p: u8, q: u8, t: f32| f32::from(p) * (1.0 - t) + f32::from(q) * t;
                (mix(a[i], b[i], fx) * (1.0 - fy) + mix(c[i], d[i], fx) * fy) / 255.0
            })
        };
        for m in &meshes {
            let egui::epaint::Primitive::Mesh(mesh) = &m.primitive else {
                continue;
            };
            if mesh.texture_id != egui::TextureId::default() {
                continue;
            }
            let clip = m.clip_rect * ppp;
            for tri in mesh.indices.as_chunks::<3>().0 {
                let v = tri.map(|i| mesh.vertices[i as usize]);
                let p = v.map(|v| v.pos * ppp);
                let area = (p[1] - p[0]).rot90().dot(p[2] - p[0]);
                if area == 0.0 {
                    continue;
                }
                let (lo, hi) = (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]));
                let xs =
                    lo.x.max(clip.left()).max(0.0) as usize..(hi.x.min(clip.right()).ceil().max(0.0) as usize).min(w);
                let ys =
                    lo.y.max(clip.top()).max(0.0) as usize..(hi.y.min(clip.bottom()).ceil().max(0.0) as usize).min(h);
                for y in ys {
                    for x in xs.clone() {
                        let q = pos2(x as f32 + 0.5, y as f32 + 0.5);
                        if !clip.contains(q) {
                            continue;
                        }
                        let k0 = (p[2] - p[1]).rot90().dot(q - p[1]) / area;
                        let k1 = (p[0] - p[2]).rot90().dot(q - p[2]) / area;
                        let k = [k0, k1, 1.0 - k0 - k1];
                        // (An edge two triangles share is drawn once.)
                        if k.iter().any(|k| *k < 0.0) || k.contains(&0.0) && k0 == 0.0 {
                            continue;
                        }
                        let uv: [f32; 2] = std::array::from_fn(|i| {
                            (0..3).map(|j| k[j] * if i == 0 { v[j].uv.x } else { v[j].uv.y }).sum()
                        });
                        let tex = texel(uv[0], uv[1]);
                        let ink: [f32; 4] = std::array::from_fn(|i| {
                            let c: f32 = (0..3).map(|j| k[j] * f32::from(v[j].color.to_array()[i])).sum();
                            c / 255.0 * tex[i]
                        });
                        let px = &mut to[y * w + x];
                        for i in 0..4 {
                            px[i] = ink[i] + px[i] * (1.0 - ink[3]);
                        }
                    }
                }
            }
        }
        let bytes: Vec<u8> = to
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 1.0].map(|x| (x * 255.0).round().clamp(0.0, 255.0) as u8))
            .collect();
        image::save_buffer(path, &bytes, w as u32, h as u32, image::ColorType::Rgba8).expect("write the picture");
    }

    /// Runs a frame and returns every piece of text it painted.
    pub fn texts(&mut self) -> Vec<String> {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        self.time += 1.0 / 60.0;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.run_logic(ui.ctx());
            app.frame(ui)
        });
        out.textures_delta.clear();
        let mut texts = Vec::new();
        for c in &out.shapes {
            walk(&c.shape, &mut texts);
        }
        texts
    }

    /// Runs a frame and returns every shape it painted.
    pub fn shapes(&mut self) -> Vec<egui::Shape> {
        fn walk(shape: egui::Shape, out: &mut Vec<egui::Shape>) {
            match shape {
                egui::Shape::Vec(v) => v.into_iter().for_each(|s| walk(s, out)),
                s => out.push(s),
            }
        }
        self.time += 1.0 / 60.0;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.run_logic(ui.ctx());
            app.frame(ui)
        });
        out.textures_delta.clear();
        let mut shapes = Vec::new();
        for c in out.shapes {
            walk(c.shape, &mut shapes);
        }
        shapes
    }

    /// Every text painted with ink in it: what it says, the ink's own box and
    /// the clip rect it was painted in. Outlined boxes (buttons, fields) too,
    /// saying nothing.
    pub fn inked(&mut self) -> Vec<(String, Rect, Rect)> {
        fn walk(shape: &egui::Shape, clip: Rect, out: &mut Vec<(String, Rect, Rect)>) {
            match shape {
                egui::Shape::Text(t) => {
                    let ink = t.galley.mesh_bounds.translate(t.pos.to_vec2());
                    let faint = t.opacity_factor < 0.3;
                    if ink.is_positive() && !faint && !t.galley.text().trim().is_empty() {
                        out.push((t.galley.text().to_string(), ink, clip));
                    }
                }
                egui::Shape::Rect(r) if r.stroke.width > 0.0 && r.stroke.color.a() > 20 => {
                    out.push((String::new(), r.rect, clip));
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        self.time += 1.0 / 60.0;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            ..Default::default()
        };
        let app = &mut self.app;
        let mut full = self.ctx.run_ui(raw, |ui| {
            app.run_logic(ui.ctx());
            app.frame(ui)
        });
        full.textures_delta.clear();
        for c in &full.shapes {
            walk(&c.shape, c.clip_rect, &mut out);
        }
        out
    }

    /// Runs a frame and returns every text painted, with where and the
    /// clip rect it was painted in (which tells layers and panels apart).
    pub fn labelled_rects(&mut self) -> Vec<(String, Rect, Rect)> {
        fn walk(shape: &egui::Shape, clip: Rect, out: &mut Vec<(String, Rect, Rect)>) {
            match shape {
                egui::Shape::Text(t) => out.push((
                    t.galley.text().to_string(),
                    t.galley.rect.translate(t.pos.to_vec2()),
                    clip,
                )),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
                _ => {}
            }
        }
        self.time += 1.0 / 60.0;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.run_logic(ui.ctx());
            app.frame(ui)
        });
        out.textures_delta.clear();
        let mut all = Vec::new();
        for c in &out.shapes {
            walk(&c.shape, c.clip_rect, &mut all);
        }
        all
    }

    /// Runs a frame and returns every filled rectangle, including colour
    /// swatches, with where it was painted.
    pub fn filled_rects(&mut self) -> Vec<(Rect, egui::Color32)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(Rect, egui::Color32)>) {
            match shape {
                egui::Shape::Rect(r) if r.fill != egui::Color32::TRANSPARENT => out.push((r.rect, r.fill)),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        self.time += 1.0 / 60.0;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.run_logic(ui.ctx());
            app.frame(ui)
        });
        out.textures_delta.clear();
        let mut rects = Vec::new();
        for c in &out.shapes {
            walk(&c.shape, &mut rects);
        }
        rects
    }

    /// Runs a frame and returns where text that is exactly `text` was
    /// painted (the last such, so the topmost layer's).
    pub fn text_rect(&mut self, text: &str) -> Option<Rect> {
        fn walk(shape: &egui::Shape, text: &str, out: &mut Option<Rect>) {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    *out = Some(t.galley.rect.translate(t.pos.to_vec2()))
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, text, out)),
                _ => {}
            }
        }
        self.time += 1.0 / 60.0;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.run_logic(ui.ctx());
            app.frame(ui)
        });
        out.textures_delta.clear();
        let mut found = None;
        for c in &out.shapes {
            walk(&c.shape, text, &mut found);
        }
        found
    }

    /// Runs a frame and returns every rect where text that is exactly
    /// `text` was painted, in paint order.
    pub fn text_rects(&mut self, text: &str) -> Vec<Rect> {
        fn walk(shape: &egui::Shape, text: &str, out: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == text => out.push(t.galley.rect.translate(t.pos.to_vec2())),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, text, out)),
                _ => {}
            }
        }
        self.time += 1.0 / 60.0;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.run_logic(ui.ctx());
            app.frame(ui)
        });
        out.textures_delta.clear();
        let mut found = Vec::new();
        for c in &out.shapes {
            walk(&c.shape, text, &mut found);
        }
        found
    }

    /// Runs a frame and returns every filled rect painted in it.
    pub fn fills(&mut self) -> Vec<Rect> {
        fn walk(shape: &egui::Shape, out: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Rect(r) if r.fill.a() > 0 => out.push(r.rect),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        self.time += 1.0 / 60.0;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.run_logic(ui.ctx());
            app.frame(ui)
        });
        out.textures_delta.clear();
        let mut found = Vec::new();
        out.shapes.iter().for_each(|c| walk(&c.shape, &mut found));
        found
    }

    /// Runs a frame and returns every painted text with where it went.
    pub fn all_texts(&mut self) -> Vec<(String, Rect)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
            match shape {
                egui::Shape::Text(t) => {
                    out.push((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2())))
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        self.time += 1.0 / 60.0;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.run_logic(ui.ctx());
            app.frame(ui)
        });
        out.textures_delta.clear();
        let mut found = Vec::new();
        for c in &out.shapes {
            walk(&c.shape, &mut found);
        }
        found
    }

    /// Runs frames until `f` holds (data arrives on other threads). A time
    /// limit, not a frame count: shared CI runners are several times slower
    /// than a desktop, and a macOS one ran past 30 s on the Strategy Lab's
    /// runs (Dec 2026; 2 s here). Waiting longer costs nothing when it
    /// passes, only a slower report when something is really stuck.
    pub fn wait(&mut self, f: impl Fn(&App) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        while std::time::Instant::now() < deadline {
            self.frame(vec![]);
            if f(&self.app) {
                // A couple more so layout settles.
                self.frame(vec![]);
                self.frame(vec![]);
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting");
    }

    pub fn move_to(&mut self, p: Pos2) {
        self.pointer = p;
        self.frame(vec![Event::PointerMoved(p)]);
    }

    pub(crate) fn button(p: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    pub fn right_click(&mut self, p: Pos2) {
        self.move_to(p);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos: p,
                button: PointerButton::Secondary,
                pressed,
                modifiers: self.mods,
            }]);
        }
        self.frame(vec![]);
    }

    pub fn click(&mut self, p: Pos2) {
        self.move_to(p);
        self.frame(vec![Self::button(p, true)]);
        self.frame(vec![Self::button(p, false)]);
        self.frame(vec![]);
    }

    pub fn drag(&mut self, from: Pos2, to: Pos2) {
        self.move_to(from);
        self.frame(vec![Self::button(from, true)]);
        for k in 1..=8 {
            let p = from + (to - from) * (k as f32 / 8.0);
            self.frame(vec![Event::PointerMoved(p)]);
        }
        self.frame(vec![Self::button(to, false)]);
        self.frame(vec![]);
    }

    pub fn key(&mut self, key: Key, modifiers: Modifiers) {
        let ev = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        self.frame(vec![ev(true)]);
        self.frame(vec![ev(false)]);
    }

    pub fn scroll(&mut self, at: Pos2, dy: f32) {
        self.move_to(at);
        for _ in 0..10 {
            self.frame(vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, dy),
                modifiers: Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            }]);
        }
    }

    /// A point in the main chart pane, as fractions of its size.
    pub fn at(&self, fx: f32, fy: f32) -> Pos2 {
        let r = self.app.chart_ui.main_rect;
        pos2(r.left() + r.width() * fx, r.top() + r.height() * fy)
    }

    pub fn pick(&mut self, tool: Tool) {
        self.app.pick_tool(tool);
        self.frame(vec![]);
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #149: see-through candles left the prices in their colours
    /// see-through too.
    #[test]
    fn prices_read_with_see_through_candles() {
        let mut d = Driver::new("solid-prices");
        d.wait(|a| a.chart.bars.len() > 80);
        // (Once the desk has faded in.)
        for _ in 0..30 {
            d.frame(vec![]);
        }
        let c = opentern_series::Rgba::hex(0x2962FF);
        let s = &mut d.app.chart.style;
        (s.up_body, s.down_body) = (c.transp(90), c.transp(90));
        (s.last_price_label, s.show_ohlc) = (true, true);
        let solid = egui::Color32::from_rgb(0x29, 0x62, 0xFF);
        let last = d.app.chart.bars.last().unwrap().close;
        let price = crate::format::price(last, d.app.chart.precision());
        let shapes = d.shapes();
        let inks: Vec<_> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == price => {
                    t.galley.job.sections.first().map(|s| s.format.color)
                }
                _ => None,
            })
            .collect();
        assert!(inks.contains(&solid), "the legend's close: {inks:?}");
        let tag = shapes
            .iter()
            .any(|s| matches!(s, egui::Shape::Rect(r) if r.fill == solid && r.rect.height() < 40.0));
        assert!(tag, "the last price's tag");
        assert_eq!(d.app.chart.style.up_body, c.transp(90), "the candles stay as set");
    }

    #[test]
    fn hotlists_say_what_period_the_change_covers() {
        use opentern_data::feeds::HotMarket;
        let mut d = Driver::new("hotlists");
        d.app.layout.widget = Some(crate::shell::Widget::Hotlists);
        for (market, label) in [(HotMarket::Crypto, "Chg% 24h"), (HotMarket::UsStocks, "Chg% today")] {
            d.app.side.market = market;
            d.frame(vec![]);
            d.wait(|a| matches!(a.lists.hot((a.side.market, a.side.kind)), Some(Ok(_))));
            let texts = d.texts();
            assert!(texts.iter().any(|t| t == label), "{market:?}: no {label:?} header");
            assert!(texts.iter().any(|t| t == "Last"), "{market:?}: no Last header");
        }
    }

    /// Issue #130: history that came back empty isn't still loading; the
    /// next price fills the chart.
    #[test]
    fn an_empty_history_says_no_bars_yet() {
        use opentern_data::{Event as Hub, hub::Status};
        let mut d = Driver::new("no-bars-yet");
        let bar = *d.app.chart.bars.last().unwrap();
        // A session of its own, so no demo price reaches it.
        d.app.chart.id = crate::chart::new_session_id();
        let chart = d.app.chart.id;
        let says = |d: &mut Driver, text: &str| {
            d.frame(vec![]);
            d.texts().iter().any(|t| t == text)
        };
        d.app.chart.apply(Hub::Bars {
            chart,
            bars: Vec::new(),
            complete: false,
        });
        d.app.chart.apply(Hub::Status {
            chart,
            status: Status::Loading,
        });
        assert!(says(&mut d, "Loading…"));
        d.app.chart.apply(Hub::Status {
            chart,
            status: Status::Live,
        });
        assert!(says(&mut d, "No bars yet") && !says(&mut d, "Loading…"));
        d.app.chart.apply(Hub::Tick { chart, bar });
        assert!(!says(&mut d, "No bars yet"));
        assert_eq!(d.app.chart.bars.len(), 1);
    }

    #[test]
    fn place_move_undo_delete_a_trend_line() {
        let mut d = Driver::new("trend");
        assert!(d.app.chart_ui.main_rect.width() > 100.0, "chart laid out");
        d.pick(Tool::TrendLine);
        d.click(d.at(0.3, 0.5));
        d.click(d.at(0.6, 0.3));
        assert_eq!(d.app.chart.drawings.len(), 1, "placed");
        assert_eq!(d.app.layout.tool, Tool::TrendLine, "the tool stays for the next one");
        // A second, then Esc puts the tool down.
        d.click(d.at(0.3, 0.7));
        d.click(d.at(0.6, 0.8));
        assert_eq!(d.app.chart.drawings.len(), 2, "a second without picking it again");
        d.key(Key::Escape, Modifiers::NONE);
        assert_eq!(d.app.layout.tool, Tool::Cross, "Esc: back to the cross");
        d.app.chart.drawings.truncate(1);
        let before = d.app.chart.drawings[0].clone();
        assert_ne!(before.pts[0], before.pts[1]);
        // Drag its middle: both points move.
        let mid = d.at(0.45, 0.4);
        d.drag(mid, mid + vec2(60.0, 40.0));
        let moved = d.app.chart.drawings[0].clone();
        assert_ne!(moved.pts[0], before.pts[0], "moved");
        assert!(moved.pts[0].p < before.pts[0].p, "dragged down means lower price");
        d.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(d.app.chart.drawings[0], before, "undo");
        d.key(Key::Y, Modifiers::COMMAND);
        assert_eq!(d.app.chart.drawings[0], moved, "redo");
        // Select and delete.
        d.click(d.at(0.45, 0.4) + vec2(60.0, 40.0));
        assert!(d.app.chart_ui.draw.selected.is_some(), "selected");
        d.key(Key::Delete, Modifiers::NONE);
        assert!(d.app.chart.drawings.is_empty(), "deleted");
        assert_eq!(d.app.panics, 0);
    }

    /// Issue #80, as on TradingView: Shift locks a line flat or upright
    /// while drawing, and moves a drawing straight; Ctrl flips the magnet
    /// for the moment.
    #[test]
    fn shift_draws_straight_and_ctrl_flips_the_magnet() {
        let mut d = Driver::new("straight");
        d.pick(Tool::TrendLine);
        d.mods = Modifiers::SHIFT;
        d.click(d.at(0.3, 0.5));
        d.click(d.at(0.6, 0.53));
        let flat = d.app.chart.drawings[0].clone();
        assert_eq!(flat.pts[0].p, flat.pts[1].p, "flat");
        assert_ne!(flat.pts[0].t, flat.pts[1].t);
        d.click(d.at(0.4, 0.8));
        d.click(d.at(0.405, 0.3));
        let up = d.app.chart.drawings[1].clone();
        assert_eq!(up.pts[0].t, up.pts[1].t, "upright");
        assert_ne!(up.pts[0].p, up.pts[1].p);
        d.mods = Modifiers::NONE;
        d.key(Key::Escape, Modifiers::NONE);
        d.app.chart.drawings.truncate(1);

        // Shift-drag the flat line: it moves straight across, no measure.
        let mid = d.at(0.45, 0.5);
        d.mods = Modifiers::SHIFT;
        d.drag(mid, mid + vec2(80.0, 12.0));
        d.mods = Modifiers::NONE;
        let moved = d.app.chart.drawings[0].clone();
        assert!(d.app.chart_ui.draw.measure().is_none(), "moved, not measured");
        assert_ne!(moved.pts[0].t, flat.pts[0].t, "moved in time");
        assert_eq!(moved.pts[0].p, flat.pts[0].p, "not in price");
        // A Shift-drag on an empty spot still measures.
        d.mods = Modifiers::SHIFT;
        d.drag(d.at(0.2, 0.15), d.at(0.3, 0.2));
        d.mods = Modifiers::NONE;
        assert!(d.app.chart_ui.draw.measure().is_some(), "measured");
        d.key(Key::Escape, Modifiers::NONE);

        // Horizontal lines down the chart: how many land on a bar's
        // open, high, low or close.
        let snapped = |d: &mut Driver, mods: Modifiers, magnet: bool| {
            d.app.chart.drawings.clear();
            d.app.layout.magnet = magnet;
            d.pick(Tool::HorizontalLine);
            d.mods = mods;
            for k in 0..40 {
                d.click(d.at(0.5, 0.05 + k as f32 * 0.0225));
            }
            d.mods = Modifiers::NONE;
            d.key(Key::Escape, Modifiers::NONE);
            let bars = &d.app.chart.bars;
            d.app
                .chart
                .drawings
                .iter()
                .filter(|l| {
                    bars.iter()
                        .find(|b| b.time == l.pts[0].t)
                        .is_some_and(|b| [b.open, b.high, b.low, b.close].contains(&l.pts[0].p))
                })
                .count()
        };
        assert_eq!(snapped(&mut d, Modifiers::NONE, false), 0, "no magnet");
        assert!(snapped(&mut d, Modifiers::COMMAND, false) > 0, "Ctrl turns it on");
        assert!(snapped(&mut d, Modifiers::NONE, true) > 0, "magnet on");
        assert_eq!(snapped(&mut d, Modifiers::COMMAND, true), 0, "Ctrl turns it off");

        // Other keys, set in Settings: Alt for straight lines.
        d.app
            .keys
            .set_hold(crate::keys::Hold::Straight, Some(crate::keys::Mod::Alt));
        d.app.chart.drawings.clear();
        d.pick(Tool::TrendLine);
        d.mods = Modifiers::SHIFT;
        d.click(d.at(0.3, 0.5));
        d.click(d.at(0.6, 0.53));
        d.mods = Modifiers::ALT;
        d.click(d.at(0.3, 0.5));
        d.click(d.at(0.6, 0.53));
        d.mods = Modifiers::NONE;
        let l = &d.app.chart.drawings;
        assert_ne!(l[0].pts[0].p, l[0].pts[1].p, "Shift does nothing now");
        assert_eq!(l[1].pts[0].p, l[1].pts[1].p, "Alt does");
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn the_plus_by_the_price_scale_adds_a_line_or_an_alert() {
        let mut d = Driver::new("price-plus");
        let main = d.app.chart_ui.main_rect;
        assert!(main.width() > 100.0, "chart laid out");
        // The "+" sits against the price scale at the pointer's height.
        let plus = pos2(main.right() - 12.0, main.center().y);
        let view = d.app.chart.view.right;
        d.click(plus);
        let Some(m) = d.app.price_menu.clone() else {
            panic!("the menu opens")
        };
        assert!(m.price > 0.0);
        assert!(d.app.chart.drawings.is_empty(), "the click doesn't reach the plot");
        // Its price stays marked on the chart while the menu is up.
        d.frame(vec![]);
        assert_eq!(d.app.chart_ui.pinned_price, Some(m.price));
        assert_eq!(d.app.chart.view.right, view, "nor pans it");
        // Draw a horizontal line at that price.
        let item = d
            .text_rect(&format!("Draw horizontal line at {}", m.text))
            .expect("line item");
        d.click(item.center());
        assert!(d.app.price_menu.is_none(), "closed");
        assert_eq!(d.app.chart.drawings.len(), 1);
        let line = &d.app.chart.drawings[0];
        assert_eq!(line.tool, Tool::HorizontalLine);
        assert_eq!(line.pts[0].p, m.price);
        assert_eq!(d.app.chart_ui.draw.selected, Some(line.id), "selected, as if drawn");
        d.key(Key::Escape, Modifiers::NONE);
        // Esc closes the menu without doing anything.
        d.click(plus);
        assert!(d.app.price_menu.is_some());
        d.key(Key::Escape, Modifiers::NONE);
        assert!(d.app.price_menu.is_none());
        assert!(d.app.modal.is_none());
        d.frame(vec![]);
        assert_eq!(d.app.chart_ui.pinned_price, None, "gone with the menu");
        // An alert at the price: the dialog opens with it filled in.
        d.click(plus);
        let m = d.app.price_menu.clone().expect("menu again");
        let ticker = d.app.chart.symbol.ticker().to_string();
        let item = d
            .text_rect(&format!("Add alert on {ticker} at {}", m.text))
            .expect("alert item");
        d.click(item.center());
        match &d.app.modal {
            Some(crate::dialogs::Modal::Alert(f)) => assert_eq!(f.rows[0].value, m.price),
            _ => panic!("the alert dialog opens"),
        }
        assert_eq!(d.app.panics, 0);
    }

    /// Ctrl+click and a Ctrl+drag box pick several drawings; they move
    /// together and go together (one undo brings them back).
    #[test]
    fn several_drawings_select_move_and_delete_together() {
        use crate::i18n::trf;
        let mut d = Driver::new("multi-select");
        d.pick(Tool::HorizontalLine);
        for y in [0.3, 0.5, 0.7] {
            d.click(d.at(0.3, y));
        }
        d.key(Key::Escape, Modifiers::NONE);
        d.pick(Tool::Cross);
        let ids: Vec<u64> = d.app.chart.drawings.iter().map(|x| x.id).collect();
        assert_eq!(ids.len(), 3);
        let price = |d: &Driver, id: u64| d.app.chart.drawings.iter().find(|x| x.id == id).unwrap().pts[0].p;

        d.click(d.at(0.2, 0.3));
        assert_eq!(d.app.chart_ui.draw.all_selected(), vec![ids[0]]);
        d.mods = Modifiers::COMMAND;
        d.click(d.at(0.2, 0.5));
        d.mods = Modifiers::NONE;
        let mut sel = d.app.chart_ui.draw.all_selected();
        sel.sort();
        assert_eq!(sel, vec![ids[0], ids[1]], "Ctrl adds");
        assert!(d.text_rect(&trf!("{} drawings", 2)).is_some(), "the bar counts them");

        // Dragging one moves both; the third stays.
        let before: Vec<f64> = ids.iter().map(|&i| price(&d, i)).collect();
        d.drag(d.at(0.2, 0.5), d.at(0.2, 0.6));
        let after: Vec<f64> = ids.iter().map(|&i| price(&d, i)).collect();
        assert!(after[0] < before[0] && after[1] < before[1], "both moved down");
        assert!(
            ((before[0] - after[0]) - (before[1] - after[1])).abs() < 1e-6,
            "by the same amount"
        );
        assert_eq!(after[2], before[2], "the other one stays");

        // Delete takes both; Ctrl+Z brings them back.
        d.key(Key::Delete, Modifiers::NONE);
        assert_eq!(d.app.chart.drawings.len(), 1);
        d.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(d.app.chart.drawings.len(), 3);

        // A Ctrl+drag box from an empty spot picks everything it touches
        // (a horizontal line's handle is mid-chart).
        d.key(Key::Escape, Modifiers::NONE);
        d.mods = Modifiers::COMMAND;
        d.drag(d.at(0.4, 0.2), d.at(0.6, 0.9));
        d.mods = Modifiers::NONE;
        assert_eq!(d.app.chart_ui.draw.all_selected().len(), 3, "boxed");
        d.key(Key::Escape, Modifiers::NONE);
        assert!(d.app.chart_ui.draw.all_selected().is_empty());
        assert_eq!(d.app.panics, 0);
    }

    /// Alert lines are off until switched on; then a price alert shows as
    /// a line that drags to a new price and right-clicks to its menu.
    #[test]
    fn an_alerts_tag_on_the_scale_edits_and_moves_it() {
        use opentern_engine::alerts::{Alert, Condition, Op};
        let mut d = Driver::new("alert-tags");
        let main = d.app.chart_ui.main_rect;
        let s = d.app.chart.panes[0].scale.clone();
        let at = s.lo + (s.hi - s.lo) * 0.5;
        d.app.save_alert(Alert {
            symbol: d.app.chart.symbol.id.clone(),
            name: "Half way".into(),
            condition: Condition::Price {
                op: Op::Crossing,
                value: at,
            },
            active: true,
            ..Alert::default()
        });
        let id = d.app.alerts.list.last().unwrap().0.id;
        for _ in 0..3 {
            d.frame(vec![]);
        }
        // Its tag (alarm clock and price) on the scale; no line across the chart.
        assert!(!d.app.chart.style.alert_lines);
        let alarm = crate::icons::ph::ALARM;
        assert!(
            d.texts().iter().any(|t| t.starts_with(alarm)),
            "the alert's tag is painted"
        );
        let (tid, tag) = *d.app.chart_ui.alert_tags.first().expect("its tag on the scale");
        assert_eq!(tid, (id, 0));
        // The scale widened for the icon, so the chart is measured again.
        let now = d.app.chart_ui.main_rect;
        assert!(now.right() < main.right(), "the scale made room for the icon");
        assert!(
            tag.left() >= now.right() - 1.0,
            "on the price scale, right of the chart: tag {tag:?} chart {now:?}"
        );
        // A click opens the alert to edit.
        d.click(tag.center());
        match &d.app.modal {
            Some(crate::dialogs::Modal::Alert(f)) => assert_eq!(f.rows[0].value, at, "this alert, its price"),
            _ => panic!("the alert dialog opens"),
        }
        d.app.modal = None;
        d.frame(vec![]);
        // Dragging the tag down moves the alert to a lower price.
        let (_, tag) = d.app.chart_ui.alert_tags[0];
        d.drag(tag.center(), tag.center() + vec2(0.0, 60.0));
        let moved = match &d.app.alerts.list.iter().find(|(a, _)| a.id == id).unwrap().0.condition {
            Condition::Price { value, .. } => *value,
            _ => unreachable!(),
        };
        assert!(moved < at, "dragged down to a lower price: {moved} vs {at}");
        assert!(d.app.modal.is_none(), "a drag isn't a click");
        let price_of = |d: &Driver| match &d.app.alerts.list.iter().find(|(a, _)| a.id == id).unwrap().0.condition {
            Condition::Price { value, .. } => *value,
            _ => unreachable!(),
        };
        // Moved by accident: Ctrl+Z puts it back, Ctrl+Y moves it again.
        d.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(price_of(&d), at, "undo puts the alert back");
        d.key(Key::Y, Modifiers::COMMAND);
        assert_eq!(price_of(&d), moved, "redo moves it again");
        // Undo goes back in order, drawings and alerts alike: a line drawn
        // after the move comes off first, then the alert goes back.
        d.app.add_horizontal_line(at);
        assert_eq!(d.app.chart.drawings.len(), 1);
        d.key(Key::Escape, Modifiers::NONE);
        d.key(Key::Z, Modifiers::COMMAND);
        assert!(d.app.chart.drawings.is_empty(), "the line first");
        assert_eq!(price_of(&d), moved, "the alert not yet");
        d.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(price_of(&d), at, "then the alert");
        // Both off: nothing on the chart.
        d.app.chart.style.alert_tags = false;
        d.frame(vec![]);
        assert!(d.app.chart.alerts.is_empty());
        assert_eq!(d.app.panics, 0);
    }

    /// Right-click on the price scale opens its menu; "Scale price chart
    /// only" fits the candles and leaves a far-off indicator off screen.
    #[test]
    fn scale_price_chart_only_fits_the_candles() {
        let mut d = Driver::new("price-only");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("far.pine"),
            "//@version=6\nindicator(\"Far\", overlay = true)\nplot(close * 1.5, \"Far line\")\n",
        )
        .unwrap();
        d.app.add_script("far.pine");
        for _ in 0..5 {
            d.frame(vec![]);
        }
        // The far line sits at 1.5× the price; the candles in view stay
        // well within a third of the last close.
        let close = d.app.chart.bars.last().unwrap().close;
        let hi = d.app.chart.panes[0].scale.hi;
        assert!(hi > close * 1.45, "the far line stretches the scale: {hi} vs {close}");
        // The menu, from a right-click on the scale.
        let main = d.app.chart_ui.main_rect;
        d.right_click(egui::pos2(main.right() + 20.0, main.center().y));
        d.frame(vec![]);
        assert!(d.app.scale_menu.is_some(), "the menu opens");
        let item = d.text_rect(crate::i18n::tr("Scale price chart only")).expect("its row");
        d.click(item.center());
        d.frame(vec![]);
        assert!(d.app.chart.style.price_only, "ticked");
        assert!(d.app.scale_menu.is_some(), "toggles keep the menu open");
        let hi = d.app.chart.panes[0].scale.hi;
        assert!(hi < close * 1.3, "fits the candles: {hi} vs {close}");
        assert!(
            d.app.chart.studies.iter().any(|s| s.meta().id == "pine:far.pine"),
            "the indicator stays"
        );
        // Escape closes it.
        d.key(Key::Escape, Modifiers::NONE);
        assert!(d.app.scale_menu.is_none());
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn alert_lines_show_move_and_open_their_menu() {
        use crate::i18n::tr;
        use opentern_engine::alerts::{Alert, Condition, Op};
        let mut d = Driver::new("alert-lines");
        let main = d.app.chart_ui.main_rect;
        let g_price = |d: &Driver, y: f32| {
            let r = d.app.chart_ui.main_rect;
            let s = &d.app.chart.panes[0].scale;
            s.hi - (y - r.top()) as f64 / r.height() as f64 * (s.hi - s.lo)
        };
        let at = g_price(&d, main.center().y);
        d.app.save_alert(Alert {
            symbol: d.app.chart.symbol.id.clone(),
            condition: Condition::Price {
                op: Op::Crossing,
                value: at,
            },
            active: true,
            ..Alert::default()
        });
        d.frame(vec![]);
        // On the scale as a tag by default; the lines are off.
        assert_eq!(d.app.chart.alerts.len(), 1, "the tag on the scale");
        assert!(!d.app.chart.style.alert_lines, "lines off by default");
        d.app.chart.style.alert_lines = true;
        d.frame(vec![]);
        assert_eq!(d.app.chart.alerts.len(), 1);
        let id = d.app.chart.alerts[0].id;
        let y = d.app.chart_ui.main_rect.top()
            + ((d.app.chart.panes[0].scale.hi - at) / (d.app.chart.panes[0].scale.hi - d.app.chart.panes[0].scale.lo))
                as f32
                * d.app.chart_ui.main_rect.height();
        let x = main.left() + main.width() * 0.3;
        d.drag(pos2(x, y), pos2(x, y + 60.0));
        let moved = match &d
            .app
            .alerts
            .list
            .iter()
            .find(|(a, _)| a.id == id.0)
            .unwrap()
            .0
            .condition
        {
            Condition::Price { value, .. } => *value,
            _ => unreachable!(),
        };
        assert!(moved < at, "dragged down to a lower price: {moved} vs {at}");
        d.frame(vec![]);
        assert_eq!(d.app.chart.alerts[0].price, moved, "the line follows");
        assert!(d.app.chart.drawings.is_empty(), "no drawing from the drag");

        // Its price tag on the scale opens the menu too.
        let (tid, tag) = d.app.chart_ui.alert_tags[0];
        assert_eq!(tid, id);
        d.right_click(tag.center());
        assert!(d.app.alert_menu.is_some(), "the tag's menu");
        d.app.alert_menu = None;
        d.frame(vec![]);

        let y2 = y + 60.0;
        d.right_click(pos2(x, y2));
        assert!(d.app.alert_menu.is_some(), "its menu");
        assert!(d.app.modal.is_none(), "not Chart settings");
        let del = d.text_rect(tr("Delete alert")).expect("Delete alert").center();
        d.click(del);
        assert!(d.app.alerts.list.is_empty(), "deleted");
        d.frame(vec![]);
        assert!(d.app.chart.alerts.is_empty());
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn a_position_takes_typed_prices() {
        let mut d = Driver::new("position-prices");
        d.pick(Tool::LongPosition);
        d.click(d.at(0.5, 0.5));
        let long = d.app.chart.drawings.last().cloned().expect("placed");
        assert_eq!(long.tool, Tool::LongPosition);
        d.frame(vec![]);
        let key = egui::Id::new("fib-levels-open");
        let open = d.ctx.data(|m| m.get_temp::<u64>(key));
        assert_ne!(open, Some(long.id), "placing it opens nothing");
        // The calculator on its bar opens the panel.
        d.ctx.data_mut(|m| m.insert_temp(key, long.id));
        d.frame(vec![]);
        // Type a take profit: the box right of its name.
        let name = d.text_rect("Take profit").expect("the panel shows its prices");
        let decimals = d.app.chart.precision();
        let target = ((long.pts[0].p * 1.1) * 100.0).round() / 100.0;
        d.click(pos2(name.left() + 96.0 + 8.0 + 40.0, name.center().y));
        d.key(Key::A, Modifiers::COMMAND);
        d.frame(vec![Event::Text(format!("{target:.decimals$}"))]);
        d.key(Key::Enter, Modifiers::NONE);
        d.frame(vec![]);
        let now = d.app.chart.drawings.iter().find(|x| x.id == long.id).unwrap();
        assert!(
            (now.pts[1].p - target).abs() < 1e-6,
            "take profit typed: {} vs {target}",
            now.pts[1].p
        );
        assert_eq!(now.pts[0].p, long.pts[0].p, "the entry stays");
        assert_eq!(now.pts[2].p, long.pts[2].p, "the stop stays");
        // One undo puts it back.
        d.key(Key::Escape, Modifiers::NONE);
        d.key(Key::Z, Modifiers::COMMAND);
        let back = d.app.chart.drawings.iter().find(|x| x.id == long.id).unwrap();
        assert_eq!(back.pts[1].p, long.pts[1].p, "undo");
        assert_eq!(d.app.panics, 0);
    }

    /// The copy button right of each price in a position's panel names
    /// what it copies in its tooltip, copies that price as the field
    /// shows it, and changes nothing.
    #[test]
    fn a_positions_prices_copy() {
        let mut d = Driver::new("position-copy");
        d.pick(Tool::LongPosition);
        d.click(d.at(0.5, 0.5));
        let long = d.app.chart.drawings.last().cloned().expect("placed");
        d.ctx
            .data_mut(|m| m.insert_temp(egui::Id::new("fib-levels-open"), long.id));
        d.frame(vec![]);
        let decimals = d.app.chart.precision();
        let rows = [
            (0, "Entry", "Copy entry"),
            (1, "Take profit", "Copy take profit"),
            (2, "Stop loss", "Copy stop loss"),
        ];
        for (k, name, tip) in rows {
            let r = d.text_rect(name).expect("the panel shows its prices");
            // The copy button on the price's row.
            let copy = d
                .text_rects(crate::icons::ph::COPY)
                .into_iter()
                .find(|c| (c.center().y - r.center().y).abs() < 6.0 && c.left() > r.right())
                .expect("a copy button on the row");
            // Held still on it, its tooltip shows.
            d.move_to(copy.center());
            for _ in 0..60 {
                d.frame(vec![]);
            }
            assert!(d.text_rect(tip).is_some(), "the tooltip {tip}");
            d.click(copy.center());
            d.frame(vec![]);
            let want = format!("{:.decimals$}", long.pts[k].p);
            assert_eq!(d.copied.as_deref(), Some(want.as_str()), "{name}");
        }
        let now = d.app.chart.drawings.iter().find(|x| x.id == long.id).unwrap();
        assert_eq!(now.pts, long.pts, "copying changes nothing");
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn a_positions_size_box_shows_when_selected_or_pointed_at() {
        let mut d = Driver::new("position-box");
        d.pick(Tool::LongPosition);
        d.click(d.at(0.4, 0.5));
        let long = d.app.chart.drawings.last().cloned().expect("placed");
        assert_eq!(long.tool, Tool::LongPosition);
        let boxed = |d: &mut Driver| d.texts().iter().any(|t| t.contains("Risk/reward ratio"));
        let labelled = |d: &mut Driver| d.texts().iter().any(|t| t.starts_with("Target:"));
        // Just placed, it's selected: the box shows.
        assert_eq!(d.app.chart_ui.draw.selected, Some(long.id));
        assert!(boxed(&mut d), "selected");
        // Nothing selected and the pointer elsewhere: only the target and stop labels.
        d.key(Key::Escape, Modifiers::NONE);
        d.app.chart_ui.draw.selected = None;
        d.move_to(d.at(0.95, 0.05));
        d.frame(vec![]);
        assert!(!boxed(&mut d), "hidden when neither selected nor pointed at");
        assert!(labelled(&mut d), "the target and stop labels stay");
        // Pointing at the position (inside its target zone, just right of
        // where it was placed) brings it back.
        d.move_to(d.at(0.4, 0.5) + vec2(12.0, -6.0));
        d.frame(vec![]);
        assert_eq!(d.app.chart_ui.draw.hovered, Some(long.id), "the pointer is on it");
        assert!(boxed(&mut d), "shown while pointed at");
        // "Always show stats", ticked in the position's panel, keeps it with
        // the pointer away and nothing selected.
        d.app.chart_ui.draw.selected = Some(long.id);
        d.frame(vec![]);
        d.ctx
            .data_mut(|m| m.insert_temp(egui::Id::new("fib-levels-open"), long.id));
        d.frame(vec![]);
        let check = d.text_rect("Always show stats").expect("the panel has the checkbox");
        d.click(check.center());
        d.frame(vec![]);
        let now = d
            .app
            .chart
            .drawings
            .iter()
            .find(|x| x.id == long.id)
            .expect("still there");
        assert!(now.style.stats, "ticked");
        d.key(Key::Escape, Modifiers::NONE);
        d.app.chart_ui.draw.selected = None;
        d.move_to(d.at(0.95, 0.05));
        d.frame(vec![]);
        assert_eq!(d.app.chart_ui.draw.hovered, None);
        assert!(boxed(&mut d), "always shown");
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn starred_bars_styles_sit_in_the_top_bar() {
        use crate::chart::style::SeriesKind;
        let mut d = Driver::new("bars-style-favs");
        assert!(d.app.bars_styles().is_empty(), "none starred to start with");
        // Shown in the order they were starred.
        d.app.toggle_bars_style_favorite(SeriesKind::Line);
        d.app.toggle_bars_style_favorite(SeriesKind::Candles);
        d.app.toggle_bars_style_favorite(SeriesKind::Bars);
        let starred = vec![SeriesKind::Line, SeriesKind::Candles, SeriesKind::Bars];
        assert_eq!(d.app.bars_styles(), starred);
        // The buttons stay put whichever one is current (the current one
        // used to jump to the end, beside the menu).
        let on_bar = |d: &mut Driver| -> Vec<String> {
            for _ in 0..3 {
                d.frame(vec![]);
            }
            let keys: Vec<String> = d
                .ctx
                .data(|m| m.get_temp(egui::Id::new("top-bar-shown")))
                .unwrap_or_default();
            keys.into_iter().filter(|k| k.starts_with("bs:")).collect()
        };
        let order: Vec<String> = starred.iter().map(|k| format!("bs:{}", k.key())).collect();
        for k in [
            SeriesKind::Candles,
            SeriesKind::Bars,
            SeriesKind::Line,
            SeriesKind::Area,
        ] {
            // A starred style's button switches the chart to it.
            d.app.set_bars_style(k);
            assert_eq!(on_bar(&mut d), order, "with {k:?} current");
            assert_eq!(d.app.chart.style.kind, k);
        }
        // Unstarring takes it off the bar.
        d.app.toggle_bars_style_favorite(SeriesKind::Line);
        d.app.toggle_bars_style_favorite(SeriesKind::Bars);
        assert_eq!(d.app.bars_styles(), vec![SeriesKind::Candles]);
        d.frame(vec![]);
        assert_eq!(d.app.panics, 0);
        // The stars are kept with the workspace.
        let dir = d.dir.clone();
        d.app.on_exit_for_tests();
        std::mem::forget(d);
        let again = Driver::open(dir);
        assert_eq!(again.app.bars_styles(), vec![SeriesKind::Candles]);
    }

    #[test]
    fn the_bars_style_menu_stars_a_style_into_the_top_bar() {
        use crate::chart::style::SeriesKind;
        let mut d = Driver::new("bars-style-menu");
        d.app.still_menu = Some("type".into());
        for _ in 0..3 {
            d.frame(vec![]);
        }
        // Every row shows its star, not only the one pointed at, so it's
        // plain that a style can be starred.
        let star = crate::icons::ph::STAR;
        let stars = d.texts().iter().filter(|t| t.as_str() == star).count();
        // (The drawing toolbar's favourites button is a star too.)
        assert!(stars >= SeriesKind::ALL.len(), "a star on each row: {stars}");
        // Clicking Line's star pins it to the top bar and keeps the menu open.
        let line = d.text_rect(crate::i18n::tr("Line")).expect("the menu is open");
        let row_y = line.center().y;
        let stars_at: Vec<egui::Rect> = d
            .all_texts()
            .into_iter()
            .filter(|(t, _)| t.as_str() == star)
            .map(|(_, r)| r)
            .collect();
        let on_line = stars_at
            .iter()
            .find(|r| (r.center().y - row_y).abs() < 8.0)
            .copied()
            .expect("Line's star");
        d.click(on_line.center());
        assert_eq!(d.app.bars_styles(), vec![SeriesKind::Line], "starred into the top bar");
        assert!(d.text_rect(crate::i18n::tr("Candles")).is_some(), "the menu stays open");
        assert_eq!(
            d.app.chart.style.kind,
            SeriesKind::Candles,
            "starring doesn't switch the style"
        );
        assert_eq!(d.app.panics, 0);
    }

    /// With auto off, another interval keeps the price scale as it was set
    /// (issue #158).
    #[test]
    fn an_interval_keeps_the_scale_set_by_hand() {
        use opentern_core::Timeframe;
        let mut d = Driver::new("scale-kept");
        let scale = |d: &Driver| d.app.chart.panes[0].scale.clone();
        d.scroll(d.at(1.0, 0.5) + vec2(12.0, 0.0), 12.0);
        // (The wheel's zoom glides to its end.)
        for _ in 0..40 {
            d.frame(vec![]);
        }
        let was = scale(&d);
        assert!(!was.auto);
        let go = |d: &mut Driver, tf: Timeframe| {
            d.app.set_interval(tf);
            d.wait(|a| a.chart.tf == tf && a.chart.bars.len() > 100);
            d.frame(vec![]);
            d.frame(vec![]);
        };
        let tf = d.app.chart.tf;
        go(&mut d, Timeframe::new(tf.count * 3, tf.unit));
        let now = scale(&d);
        assert!(!now.auto && !now.kept, "still off, and settled");
        assert!(((now.hi - now.lo) - (was.hi - was.lo)).abs() < 1e-6, "{was:?} {now:?}");
        // The chart isn't left on empty space.
        let seen = d.app.chart.bars.iter().rev().take(60);
        assert!(seen.clone().any(|b| b.high > now.lo && b.low < now.hi), "{now:?}");
        // On auto it stays on auto.
        d.app.chart.panes[0].scale.auto = true;
        go(&mut d, tf);
        assert!(scale(&d).auto);
        d.app.chart.panes[0].scale.auto = false;
        let other = opentern_core::starter_watchlist()
            .into_iter()
            .find(|s| s.id != d.app.chart.symbol.id)
            .unwrap();
        d.app.open_symbol(other);
        assert!(!scale(&d).auto, "another symbol leaves it off too (issue #170)");
        assert_eq!(d.app.panics, 0);
    }

    /// An interval typed into the menu keeps a row there: its star pins it
    /// to the top bar, its × takes it out again (issue #157).
    #[test]
    fn a_typed_interval_keeps_a_row_and_a_star() {
        use opentern_core::Timeframe;
        let tf = |s: &str| Timeframe::parse(s).unwrap();
        let mut d = Driver::new("interval-own");
        let open = |d: &mut Driver| {
            d.app.still_menu = Some("interval".into());
            // (A new row takes the list a moment to grow by.)
            for _ in 0..10 {
                d.frame(vec![]);
            }
        };
        let typed = |d: &mut Driver, s: &str| {
            let field = d.text_rect("Custom: 7m, 3h, 2D").expect("the field");
            d.click(field.center());
            d.frame(vec![Event::Text(s.into())]);
            d.frame(vec![]);
            field
        };
        open(&mut d);
        // The star in the field pins it without leaving the menu.
        let field = typed(&mut d, "24h");
        let right = field.left() - 12.0 + 196.0;
        d.click(egui::pos2(right - 16.0, field.center().y));
        d.frame(vec![]);
        assert!(d.app.intervals().contains(&tf("24h")), "{:?}", d.app.intervals());
        assert_ne!(d.app.chart.tf, tf("24h"), "the chart stays");
        assert!(d.text_rect("24 hours").is_some(), "its row");
        // Enter goes there, and keeps a row too.
        typed(&mut d, "3M");
        d.key(Key::Enter, Modifiers::NONE);
        d.frame(vec![]);
        assert_eq!(d.app.chart.tf, tf("3M"));
        let own = |d: &Driver| -> Vec<String> {
            let all = d.app.menu_intervals();
            all.iter().filter(|x| x.1).map(|x| x.0.label()).collect()
        };
        assert_eq!(own(&d), ["24h", "3M"]);
        assert!(!d.app.intervals().contains(&tf("3M")), "not starred by itself");
        // Minutes that make whole hours are the hours' row.
        open(&mut d);
        typed(&mut d, "240");
        d.key(Key::Enter, Modifiers::NONE);
        d.frame(vec![]);
        assert_eq!(d.app.chart.tf, tf("4h"));
        assert_eq!(own(&d), ["24h", "3M"]);
        // Typed straight over the chart, it gets its row in order too.
        d.move_to(d.at(0.5, 0.5));
        for c in ["6", "h"] {
            d.frame(vec![Event::Text(c.into())]);
            d.frame(vec![]);
        }
        d.key(Key::Enter, Modifiers::NONE);
        d.frame(vec![]);
        assert_eq!(d.app.chart.tf, tf("6h"));
        assert_eq!(own(&d), ["6h", "24h", "3M"]);
        d.app.remove_interval(tf("6h"));
        // The × beside the star, only on their own rows.
        open(&mut d);
        let row = d.text_rect("24 hours").expect("its row");
        d.click(egui::pos2(row.left() - 10.0 + 196.0 - 40.0, row.center().y));
        d.frame(vec![]);
        assert_eq!(own(&d), ["3M"]);
        assert!(!d.app.intervals().contains(&tf("24h")), "off the bar too");
        assert!(d.text_rect("24 hours").is_none());
        assert_eq!(d.app.panics, 0);
    }

    /// The interval menu stays open while stars are clicked; with every
    /// interval unstarred, the bar shows the current one beside the menu
    /// button, as the bars styles do.
    #[test]
    fn the_interval_menu_stays_open_while_starring() {
        let mut d = Driver::new("interval-stars");
        d.app.still_menu = Some("interval".into());
        for _ in 0..3 {
            d.frame(vec![]);
        }
        let star = crate::icons::ph::STAR;
        let starred = d.app.intervals();
        assert_eq!(starred.len(), 6, "the defaults");
        // Every row shows a star, not only the one pointed at.
        let stars = d.texts().iter().filter(|t| t.as_str() == star).count();
        assert!(
            stars >= opentern_core::Timeframe::STANDARD.len() - starred.len(),
            "a star on each row: {stars}"
        );
        for tf in starred {
            let name = crate::shell::interval_name_for_tests(tf);
            let row = d.text_rect(&name).unwrap_or_else(|| panic!("the menu is open: {name}"));
            // Starred rows draw a filled star (not a glyph): it sits at the
            // row's right end, 16 px in from the menu's edge.
            let right = row.left() - 10.0 + 196.0;
            d.click(egui::pos2(right - 16.0, row.center().y));
            d.frame(vec![]);
        }
        assert!(d.app.intervals().is_empty(), "all unstarred: {:?}", d.app.intervals());
        assert!(
            d.text_rect(&crate::shell::interval_name_for_tests(
                opentern_core::Timeframe::parse("1h").unwrap()
            ))
            .is_some(),
            "the menu stayed open"
        );
        d.key(Key::Escape, Modifiers::NONE);
        d.frame(vec![]);
        let shown: Vec<String> = d
            .ctx
            .data(|m| m.get_temp(egui::Id::new("top-bar-shown")))
            .unwrap_or_default();
        assert!(
            shown.contains(&"iv-now".to_string()),
            "the current interval beside the menu: {shown:?}"
        );
        assert!(
            !shown.iter().any(|k| k.starts_with("iv:")),
            "no starred ones: {shown:?}"
        );
        assert_eq!(d.app.panics, 0);
    }

    /// A narrow window drops starred buttons first, then the tools from the
    /// right, down to the ticker and the interval.
    #[test]
    fn the_top_bar_drops_starred_buttons_first() {
        use crate::chart::style::SeriesKind;
        let mut d = Driver::new("top-bar-fit");
        for k in [SeriesKind::Line, SeriesKind::Area, SeriesKind::HeikinAshi] {
            d.app.toggle_bars_style_favorite(k);
        }
        let shown = |d: &mut Driver, w: f32| -> Vec<String> {
            d.screen = vec2(w, 700.0);
            for _ in 0..4 {
                d.frame(vec![]);
            }
            d.ctx
                .data(|m| m.get_temp(egui::Id::new("top-bar-shown")))
                .unwrap_or_default()
        };
        let wide = shown(&mut d, 2400.0);
        assert!(
            wide.iter().any(|k| k == "redo") && wide.iter().filter(|k| k.starts_with("bs:")).count() == 3,
            "{wide:?}"
        );
        let tools = [
            "compare",
            "bars",
            "indicators",
            "templates",
            "alert",
            "replay",
            "undo",
            "redo",
        ];
        for w in [1500.0, 1200.0, 1000.0, 800.0, 600.0, 400.0] {
            let s = shown(&mut d, w);
            let has = |k: &str| s.iter().any(|x| x == k);
            // A tool only goes once every starred extra has.
            if tools.iter().any(|t| !has(t)) {
                assert!(
                    !s.iter()
                        .any(|k| k.starts_with("bs:") && *k != format!("bs:{}", d.app.chart.style.kind.key())),
                    "styles before tools at {w}: {s:?}"
                );
                assert!(
                    !s.iter()
                        .any(|k| k.starts_with("iv:") && *k != format!("iv:{}", d.app.chart.tf.label())),
                    "intervals before tools at {w}: {s:?}"
                );
            }
            // Tools go from the right.
            for pair in tools.windows(2) {
                assert!(
                    has(pair[0]) || !has(pair[1]),
                    "{} before {} at {w}: {s:?}",
                    pair[1],
                    pair[0]
                );
            }
            assert!(has("ticker") && has("iv-menu"), "the ticker and interval stay at {w}");
        }
        let tiny = shown(&mut d, 120.0);
        assert!(
            !tiny.iter().any(|k| tools.contains(&k.as_str())),
            "only the ticker and interval: {tiny:?}"
        );
        // A starred current style stays as long as the menu, and goes with it.
        let now = d.app.chart.style.kind;
        d.app.toggle_bars_style_favorite(now);
        let key = format!("bs:{}", now.key());
        for w in [2400.0, 1000.0, 800.0, 600.0, 400.0] {
            let s = shown(&mut d, w);
            let has = |k: &str| s.iter().any(|x| x == k);
            assert_eq!(has(&key), has("bars"), "at {w}: {s:?}");
        }
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn one_click_tools_and_drawings_persist_per_symbol() {
        let mut d = Driver::new("persist");
        for tool in [Tool::HorizontalLine, Tool::LongPosition, Tool::Text, Tool::VerticalLine] {
            d.pick(tool);
            d.click(d.at(0.5, 0.5));
        }
        assert_eq!(d.app.chart.drawings.len(), 4);
        let long = d
            .app
            .chart
            .drawings
            .iter()
            .find(|x| x.tool == Tool::LongPosition)
            .unwrap();
        assert_eq!(long.pts.len(), 3);
        let symbol = d.app.chart.symbol.id.clone();
        // Another symbol has none; coming back brings them back.
        let eth = opentern_core::starter_watchlist().remove(1);
        d.app.open_symbol(eth);
        d.wait(|a| !a.chart.bars.is_empty());
        assert!(d.app.chart.drawings.is_empty());
        let btc = opentern_core::starter_watchlist()
            .into_iter()
            .find(|s| s.id == symbol)
            .unwrap();
        d.app.open_symbol(btc);
        d.wait(|a| !a.chart.bars.is_empty());
        assert_eq!(d.app.chart.drawings.len(), 4);
        // And they survive a restart.
        let dir = d.dir.clone();
        d.app.on_exit_for_tests();
        std::mem::forget(d);
        let mut again = Driver::open(dir);
        again.wait(|a| !a.chart.drawings.is_empty());
        assert_eq!(again.app.chart.drawings.len(), 4);
    }

    #[test]
    fn multi_chart_layouts_sync_and_survive_a_restart() {
        use crate::multi::Grid;
        let mut d = Driver::new("multi");
        d.app.set_grid(Grid::Four);
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        assert_eq!(d.app.chart_count(), 4);
        // Every cell paints: the main rects of all four charts are laid out.
        d.frame(vec![]);
        let rects: Vec<Rect> = (0..4)
            .map(|i| d.app.with_slot(i, |a| a.chart_ui.main_rect).unwrap())
            .collect();
        assert!(rects.iter().all(|r| r.width() > 100.0), "{rects:?}");
        // Pressing in the bottom-right chart makes it active.
        let r = rects[3];
        d.click(r.center());
        assert_eq!(d.app.active, 3);
        // Symbol not synced: only the active chart changes.
        let eth = opentern_core::starter_watchlist().remove(1);
        d.app.open_symbol_synced(eth.clone());
        d.wait(|a| !a.chart.bars.is_empty());
        let syms: Vec<String> = (0..4)
            .map(|i| d.app.with_slot(i, |a| a.chart.symbol.id.clone()).unwrap())
            .collect();
        assert_eq!(syms.iter().filter(|s| **s == eth.id).count(), 1);
        // Synced: all of them.
        d.app.multi.sync.symbol = true;
        d.app.open_symbol_synced(eth.clone());
        d.frame(vec![]);
        for i in 0..4 {
            assert_eq!(d.app.with_slot(i, |a| a.chart.symbol.id.clone()).unwrap(), eth.id);
        }
        // A drawing on one chart shows on the others with the same symbol.
        d.wait(|a| !a.chart.bars.is_empty());
        d.pick(Tool::HorizontalLine);
        d.click(d.at(0.5, 0.5));
        d.app.save_drawings_now();
        assert_eq!(d.app.with_slot(0, |a| a.chart.drawings.len()).unwrap(), 1);
        // Restart: grid, active chart and symbols come back.
        let dir = d.dir.clone();
        d.app.on_exit_for_tests();
        std::mem::forget(d);
        let again = Driver::open(dir);
        assert_eq!(again.app.multi.grid, Grid::Four);
        assert_eq!(again.app.active, 3);
        assert!(again.app.multi.sync.symbol);
        assert_eq!(again.app.chart.symbol.id, eth.id);
        assert_eq!(again.app.panics, 0);
    }

    /// A chart a smaller grid hid comes back as it was left after its layout
    /// is loaded again (a restart, a workspace switched away and back), with
    /// NEW CHARTS on Copy: worked-on charts are never replaced by copies.
    #[test]
    fn hidden_charts_come_back_after_a_reload() {
        use crate::multi::Grid;
        let mut d = Driver::new("hidden-reload");
        d.app.set_grid(Grid::Four);
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        let ema = opentern_series::builtins::by_id("ema").unwrap();
        let eth = opentern_core::starter_watchlist().remove(1);
        let btc = opentern_core::starter_watchlist().remove(2);
        d.app.with_slot(3, |a| {
            a.open_symbol(eth.clone());
            a.add_study(ema);
        });
        d.app.with_slot(2, |a| a.open_symbol(btc.clone()));
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        d.app.set_grid(Grid::TwoCols);
        let saved = d.app.layout_state();
        d.app.install_layout(saved);
        d.app.set_grid(Grid::Four);
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        assert_eq!(d.app.layout.new_chart, crate::multi::NewChart::CopyActive);
        let (sym, kept) = d
            .app
            .with_slot(3, |a| {
                (
                    a.chart.symbol.id.clone(),
                    a.chart.studies.iter().any(|s| s.meta().id == "ema"),
                )
            })
            .unwrap();
        let two = d.app.with_slot(2, |a| a.chart.symbol.id.clone()).unwrap();
        assert_eq!(two, btc.id);
        assert_eq!(sym, eth.id);
        assert!(kept);
    }

    /// A smaller grid hides its extra charts; a bigger one shows them again
    /// as they were left, instead of copying the active chart over them.
    #[test]
    fn a_smaller_grid_hides_charts_without_losing_them() {
        use crate::multi::Grid;
        let mut d = Driver::new("grid-hide");
        d.app.set_grid(Grid::Four);
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        let ema = opentern_series::builtins::by_id("ema").unwrap();
        let eth = opentern_core::starter_watchlist().remove(1);
        let btc = opentern_core::starter_watchlist().remove(2);
        d.app.with_slot(1, |a| {
            a.open_symbol(eth.clone());
            a.add_study(ema);
        });
        d.app.with_slot(2, |a| a.open_symbol(btc.clone()));
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        // Down to two charts, then back to four.
        d.app.set_grid(Grid::TwoCols);
        assert_eq!(d.app.chart_count(), 2);
        d.app.set_grid(Grid::Four);
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        let (sym, ema_kept) = d
            .app
            .with_slot(1, |a| {
                let ema = a.chart.studies.iter().any(|s| s.meta().id == "ema");
                (a.chart.symbol.id.clone(), ema)
            })
            .unwrap();
        assert_eq!(sym, eth.id, "chart 1 comes back as it was left");
        assert!(ema_kept, "and keeps its indicator");
        assert_eq!(
            d.app.with_slot(2, |a| a.chart.symbol.id.clone()).unwrap(),
            btc.id,
            "chart 2 too"
        );
    }

    /// Sync reaches the charts on screen, not the ones a smaller grid hides.
    #[test]
    fn sync_skips_the_charts_a_smaller_grid_hides() {
        use crate::multi::Grid;
        let mut d = Driver::new("grid-sync-hidden");
        d.app.set_grid(Grid::Four);
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        let other = opentern_core::starter_watchlist().remove(1);
        d.app.with_slot(2, |a| a.open_symbol(other.clone()));
        d.wait(|a| a.slots[2].as_ref().is_some_and(|s| !s.chart.bars.is_empty()));
        // Charts 2 and 3 are hidden; a synced symbol change must not touch
        // what the hidden one keeps.
        d.app.set_grid(Grid::TwoCols);
        d.app.multi.sync.symbol = true;
        let third = opentern_core::starter_watchlist().remove(2);
        d.app.open_symbol_synced(third.clone());
        let hidden = d
            .app
            .multi
            .dormant
            .get(2)
            .and_then(|d| d.as_ref())
            .map(|s| s.symbol.id.clone());
        assert_eq!(
            hidden.as_deref(),
            Some(other.id.as_str()),
            "the hidden chart isn't synced"
        );
        // Shown again, it still has its own market.
        d.app.set_grid(Grid::Four);
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        assert_eq!(d.app.with_slot(2, |a| a.chart.symbol.id.clone()).unwrap(), other.id);
    }

    #[test]
    fn one_price_per_symbol_across_map_and_hotlist() {
        use opentern_data::feeds::HotRow;
        use opentern_data::overview::{Market, Period};
        let mut d = Driver::new("map-hotlist-price");
        let button = d.app.overview.drawn.borrow().button.expect("the top-bar button");
        d.click(button.center());
        d.wait(|a| a.overview.boards.contains_key(&Market::Us));
        // Demo boards aren't refreshed between rebuilds, so they have no keys.
        for m in &mut d.app.overview.boards.get_mut(&Market::Us).unwrap().members {
            m.key = opentern_data::yahoo::ticker(&m.symbol.id);
        }
        let board = &d.app.overview.boards[&Market::Us];
        // A stock only on the map, and one the quote feed covers.
        let only = board
            .members
            .iter()
            .find(|m| !m.key.is_empty() && !d.app.follow.has(&m.symbol.id))
            .unwrap()
            .clone();
        let fed = board
            .members
            .iter()
            .find(|m| m.key != only.key && !m.key.is_empty())
            .unwrap()
            .clone();
        d.app.follow.add(&fed.symbol.id);
        d.app.quote_at.insert(fed.symbol.id.clone(), std::time::Instant::now());
        d.app
            .quotes
            .insert(fed.symbol.id.clone(), (fed.price * 1.05, fed.price));
        let row = |m: &opentern_data::overview::Member, last: f64| HotRow {
            symbol: m.symbol.clone(),
            last,
            change_pct: 2.0,
            volume: 0.0,
        };
        // The hotlist fetched a newer price for the map-only stock, and an
        // older one for the fed stock.
        let list = (d.app.side.market, d.app.side.kind);
        let rows = vec![row(&only, only.price * 1.1), row(&fed, fed.price)];
        d.app.lists.put_hot(list, rows);
        d.app.share_hotlist(list);
        let tile = |d: &Driver, id: &str| {
            d.app.overview.boards[&Market::Us]
                .members
                .iter()
                .find(|m| m.symbol.id == id)
                .unwrap()
                .clone()
        };
        let t = tile(&d, &only.symbol.id);
        assert!((t.price - only.price * 1.1).abs() < 1e-9);
        assert!((t.change(Period::Day) - 2.0).abs() < 1e-9);
        assert_eq!(d.app.quotes[&only.symbol.id].0, only.price * 1.1);
        // The feed's price wins for the fed stock, on the row and the tile.
        let Some(Ok(rows)) = d.app.lists.hot(list) else {
            panic!()
        };
        assert_eq!(rows[1].last, fed.price * 1.05);
        d.app.share_board(Market::Us);
        assert_eq!(tile(&d, &fed.symbol.id).price, fed.price * 1.05);
        assert_eq!(d.app.panics, 0);
    }

    /// An indicator's ⋯ menu → Move to → New pane below: a press in the
    /// nested menu isn't taken for a click outside the menu.
    #[test]
    fn move_to_puts_an_indicator_in_a_new_pane() {
        let mut d = Driver::new("move-to-pane");
        d.frame(vec![]);
        let vol = match d.app.chart.studies.iter().find(|s| s.meta().id == "volume") {
            Some(s) => s.uid,
            None => {
                d.app.add_study(opentern_series::builtins::by_id("volume").unwrap());
                d.app.chart.studies.last().unwrap().uid
            }
        };
        let at = d.at(0.2, 0.2);
        d.app.chart_actions(vec![crate::chart::ui::Action::StudyMenu(vol, at)]);
        d.frame(vec![]);
        let row = d.text_rect("Move to").expect("Move to in the menu");
        d.move_to(row.center());
        d.frame(vec![]);
        d.frame(vec![]);
        let item = d.text_rect("New pane below").expect("the nested menu");
        // Across to it, as a hand moves.
        for k in 1..=10 {
            let p = row.center() + (item.center() - row.center()) * (k as f32 / 10.0);
            d.move_to(p);
        }
        d.frame(vec![Driver::button(item.center(), true)]);
        d.frame(vec![Driver::button(item.center(), false)]);
        d.frame(vec![]);
        let pane = d.app.chart.studies.iter().find(|s| s.uid == vol).unwrap().pane;
        assert_ne!(pane, 0, "volume has a pane of its own");
        assert_eq!(d.app.chart.panes[1].id, pane, "right under the price chart");
        assert!(d.app.study_menu.is_none(), "the menu closed");
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn calendar_lists_fold_and_stay_folded() {
        let mut d = Driver::new("calendar-fold");
        d.app.layout.widget = Some(crate::shell::Widget::Calendar);
        d.app.side.cal_tab = crate::side::CalTab::Holidays;
        d.frame(vec![]);
        let pills = |d: &mut Driver| d.all_texts().iter().filter(|(t, _)| t == "Closed").count();
        let before = pills(&mut d);
        assert!(before > 0, "holidays are listed");
        let head = d.text_rect("USA").expect("the US section");
        d.click(head.center());
        // (It glides shut.)
        for _ in 0..20 {
            d.frame(vec![]);
        }
        assert!(pills(&mut d) < before, "the US list folded");
        // Folded after a restart too.
        let dir = d.dir.clone();
        d.app.on_exit_for_tests();
        std::mem::forget(d);
        let mut d = Driver::open(dir);
        d.app.layout.widget = Some(crate::shell::Widget::Calendar);
        d.app.side.cal_tab = crate::side::CalTab::Holidays;
        d.frame(vec![]);
        assert!(pills(&mut d) < before, "still folded after a restart");
        let head = d.text_rect("USA").unwrap();
        d.click(head.center());
        for _ in 0..20 {
            d.frame(vec![]);
        }
        assert_eq!(pills(&mut d), before, "open again");
    }

    #[test]
    fn the_overview_header_fits_the_smallest_window() {
        // The heatmap, and the chart with the longest name.
        for chart in [None, Some(crate::analysis::Chart::Ranking)] {
            let mut d = Driver::new(&format!("overview-narrow-{}", chart.is_some()));
            d.screen = vec2(1000.0, 640.0);
            d.app.layout.overview = true;
            d.app.overview.chart = chart;
            // (Its panels glide into place first.)
            for _ in 0..30 {
                d.frame(vec![]);
            }
            let all = d.all_texts();
            let at = |name: &str| all.iter().filter(|(t, _)| t == name).map(|x| x.1).collect::<Vec<_>>();
            let picker = if chart.is_some() {
                "Leaders and laggards"
            } else {
                "Charts"
            };
            let heads: Vec<Rect> = ["NYSE · NASDAQ", picker]
                .iter()
                .map(|n| *at(n).first().unwrap_or_else(|| panic!("{n} not drawn: {all:?}")))
                .collect();
            // The period on the same row: a dropdown with so little room
            // (all of them were only seen while the side panel came in).
            let row = heads[0].center().y;
            let periods: Vec<Rect> = all
                .iter()
                .filter(|(t, r)| {
                    let label = t.split_whitespace().next().unwrap_or_default();
                    (r.center().y - row).abs() < 6.0
                        && opentern_data::overview::Period::ALL.iter().any(|p| p.label() == label)
                })
                .map(|x| x.1)
                .collect();
            assert!(!periods.is_empty(), "the period shares the market's row");
            let mut row_items: Vec<Rect> = heads.iter().chain(&periods).copied().collect();
            row_items.sort_by(|a, b| a.left().total_cmp(&b.left()));
            for w in row_items.windows(2) {
                assert!(w[0].right() <= w[1].left(), "overlap: {w:?}");
            }
            assert!(row_items.last().unwrap().right() < 1000.0);
        }
    }

    #[test]
    fn market_overview_opens_zooms_and_opens_a_chart() {
        use opentern_data::overview::{Market, Period};
        let mut d = Driver::new("overview");
        let button = d.app.overview.drawn.borrow().button.expect("the top-bar button");
        d.click(button.center());
        assert!(d.app.layout.overview);
        d.wait(|a| a.overview.boards.contains_key(&Market::Us));
        d.frame(vec![]);
        let tiles = d.app.overview.drawn.borrow().tiles.clone();
        assert!(tiles.len() > 400, "{} tiles", tiles.len());
        // The biggest tile is the biggest company, and no chart is drawn.
        let (big, r) = tiles
            .iter()
            .max_by(|a, b| a.1.area().total_cmp(&b.1.area()))
            .cloned()
            .unwrap();
        assert_eq!(big, "NASDAQ:NVDA");
        // Hovering shows the card.
        d.move_to(r.center());
        let texts = d.texts();
        assert!(texts.iter().any(|t| t == "Market cap"), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Change 1D"));
        // A sector's title zooms into it; Esc comes back out.
        let (name, bar) = d.app.overview.drawn.borrow().sectors[1].clone();
        d.click(bar.left_center() + vec2(8.0, 0.0));
        assert_eq!(d.app.overview.sector.as_deref(), Some(name.as_str()));
        d.frame(vec![]);
        let zoomed = d.app.overview.drawn.borrow().tiles.len();
        let board = &d.app.overview.boards[&Market::Us];
        let want = board.members.iter().filter(|m| m.sector == name).count();
        // Every tile drawn is the sector's (the very smallest may be
        // under a pixel and skipped).
        let ids: Vec<String> = d
            .app
            .overview
            .drawn
            .borrow()
            .tiles
            .iter()
            .map(|t| t.0.clone())
            .collect();
        assert!(
            ids.iter()
                .all(|id| board.members.iter().any(|m| m.symbol.id == *id && m.sector == name))
        );
        assert!(zoomed * 10 >= want * 9, "{zoomed} of {want}");
        d.key(Key::Escape, Modifiers::NONE);
        assert!(d.app.overview.sector.is_none());
        assert!(d.app.layout.overview);
        // The period is remembered.
        d.app.overview.period = Period::Month;
        d.app.save_overview();
        let again = crate::overview::Overview::load(&d.app.store);
        assert_eq!((again.market, again.period), (Market::Us, Period::Month));
        // A click on a tile opens its chart and leaves the overview.
        d.frame(vec![]);
        let (id, r) = d.app.overview.drawn.borrow().tiles[0].clone();
        d.click(r.center());
        assert!(!d.app.layout.overview);
        assert_eq!(d.app.chart.symbol.id, id);
        d.wait(|a| !a.chart.bars.is_empty());
        // Esc closes it too; the other markets load.
        d.app.set_overview(true);
        d.app.overview.market = Market::Crypto;
        d.app.overview_fetch(Market::Crypto);
        d.wait(|a| a.overview.boards.contains_key(&Market::Crypto));
        d.frame(vec![]);
        // Every market: each sector is named and holds its tiles (small
        // ones in the strip below the map).
        for market in Market::ALL {
            d.app.overview.market = market;
            d.app.overview_fetch(market);
            d.wait(|a| a.overview.boards.contains_key(&market));
            d.frame(vec![]);
            d.frame(vec![]);
            let groups = crate::overview::sectors(&d.app.overview.boards[&market], None).len();
            let drawn = d.app.overview.drawn.borrow();
            let names: Vec<&str> = drawn.sectors.iter().map(|s| s.0.as_str()).collect();
            assert_eq!(drawn.sectors.len(), groups, "{market:?} {names:?}");
            let board = &d.app.overview.boards[&market];
            for (id, r) in &drawn.tiles {
                let m = board.members.iter().find(|m| &m.symbol.id == id).unwrap();
                let (_, title) = drawn.sectors.iter().find(|s| s.0 == m.sector).unwrap();
                assert!(r.top() >= title.bottom() - 0.5, "{id} pokes above {}", m.sector);
                assert!(
                    r.left() >= title.left() - 0.5 && r.right() <= title.right() + 0.5,
                    "{id}"
                );
            }
        }
        d.frame(vec![]);
        d.key(Key::Escape, Modifiers::NONE);
        assert!(!d.app.layout.overview);
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn bar_replay_from_a_clicked_bar() {
        let mut d = Driver::new("replay");
        let n = d.app.chart.bars.len();
        d.app.chart.toggle_replay();
        d.frame(vec![]);
        d.click(d.at(0.5, 0.5));
        let cut = d.app.chart.bars.len();
        assert!(cut < n && cut > 10, "cut at {cut} of {n}");
        assert!(d.app.chart.replay.as_ref().is_some_and(|r| !r.selecting));
        assert!(d.app.chart.replay_step());
        assert_eq!(d.app.chart.bars.len(), cut + 1);
        d.app.chart.exit_replay();
        assert!(d.app.chart.bars.len() >= n);
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn alt_w_adds_the_chart_symbol_to_the_top_section() {
        use crate::watchlists::Item;
        let mut d = Driver::new("alt-w");
        let mut starter = opentern_core::starter_watchlist();
        let (eth, sol) = (starter.remove(1), starter.remove(1));
        let section = |name: &str| Item::Section {
            section: name.into(),
            collapsed: false,
        };
        let ids = |d: &Driver| -> Vec<String> {
            d.app.watchlists[d.app.active_list]
                .items
                .iter()
                .map(|i| match i {
                    Item::Symbol(s) => s.id.clone(),
                    Item::Section { section, .. } => section.clone(),
                })
                .collect()
        };
        let chart = d.app.chart.symbol.id.clone();
        let alt = egui::Modifiers::ALT;
        // A header first: the end of that header's section.
        d.app.watchlists[d.app.active_list].items = vec![
            section("Top"),
            Item::Symbol(eth.clone()),
            section("Rest"),
            Item::Symbol(sol.clone()),
        ];
        d.key(egui::Key::W, alt);
        assert_eq!(ids(&d), ["Top", &eth.id, &chart, "Rest", &sol.id]);
        // Already there: nothing changes.
        d.key(egui::Key::W, alt);
        assert_eq!(ids(&d).len(), 5);
        // Symbols before the first header are the top section.
        d.app.watchlists[d.app.active_list].items =
            vec![Item::Symbol(eth.clone()), section("Rest"), Item::Symbol(sol.clone())];
        d.key(egui::Key::W, alt);
        assert_eq!(ids(&d), [&eth.id, &chart, "Rest", &sol.id]);
    }

    #[test]
    fn compared_symbols_load_and_are_saved() {
        let mut d = Driver::new("compare");
        let eth = opentern_core::starter_watchlist().remove(1);
        d.app.add_compare(eth.clone(), crate::chart::CompareMode::Percent);
        d.wait(|a| a.chart.compares.first().is_some_and(|c| !c.bars.is_empty()));
        assert!(d.app.chart.percent, "comparing switches to percent");
        let dir = d.dir.clone();
        d.app.on_exit_for_tests();
        std::mem::forget(d);
        let mut again = Driver::open(dir);
        again.wait(|a| a.chart.compares.first().is_some_and(|c| !c.bars.is_empty()));
        assert_eq!(again.app.chart.compares[0].symbol.id, eth.id);
        again.app.remove_compare(0);
        assert!(!again.app.chart.percent);
    }

    #[test]
    fn scrolling_in_a_dialog_leaves_the_chart_alone() {
        let mut d = Driver::new("modal-scroll");
        let before = (d.app.chart.view.bar_w, d.app.chart.view.right);
        d.app.modal = Some(crate::dialogs::Modal::Indicators(crate::dialogs::Indicators::new(
            false,
        )));
        d.frame(vec![]);
        d.scroll(d.at(0.5, 0.5), -40.0);
        assert_eq!((d.app.chart.view.bar_w, d.app.chart.view.right), before);
        // Without the dialog, the same scroll zooms.
        d.app.modal = None;
        d.scroll(d.at(0.5, 0.5), -40.0);
        assert_ne!(d.app.chart.view.bar_w, before.0);
    }

    #[test]
    fn the_wheel_over_an_alert_tag_zooms_the_price_scale() {
        use opentern_engine::alerts::{Alert, Condition, Op};
        let mut d = Driver::new("alert-tag-wheel");
        let s = &d.app.chart.panes[0].scale;
        let at = (s.hi + s.lo) / 2.0;
        d.app.save_alert(Alert {
            symbol: d.app.chart.symbol.id.clone(),
            condition: Condition::Price {
                op: Op::Crossing,
                value: at,
            },
            active: true,
            ..Alert::default()
        });
        d.app.chart.style.alert_lines = true;
        d.frame(vec![]);
        d.frame(vec![]);
        let tag = d.app.chart_ui.alert_tags.first().expect("an alert tag on the scale").1;
        let range = |d: &Driver| d.app.chart.panes[0].scale.hi - d.app.chart.panes[0].scale.lo;
        let before = range(&d);
        d.scroll(tag.center(), 12.0);
        assert!(range(&d) < before, "the wheel over an alert's price tag did nothing");
    }

    #[test]
    fn dragging_the_chart_keeps_autoscale_on() {
        let mut d = Driver::new("drag-autoscale");
        assert!(d.app.chart.panes[0].scale.auto);
        let right = d.app.chart.view.right;
        d.drag(d.at(0.5, 0.4), d.at(0.3, 0.6));
        assert!(d.app.chart.view.right > right);
        assert!(d.app.chart.panes[0].scale.auto);

        // With autoscale off, the same drag moves the price too.
        d.app.chart.panes[0].scale.auto = false;
        let lo = d.app.chart.panes[0].scale.lo;
        d.drag(d.at(0.5, 0.4), d.at(0.5, 0.6));
        assert!(d.app.chart.panes[0].scale.lo > lo);
        assert!(!d.app.chart.panes[0].scale.auto);
    }

    #[test]
    fn scale_gestures_zoom_the_hovered_axis_in_the_expected_direction() {
        let mut d = Driver::new("scale-gestures");
        let price = d.at(1.0, 0.5) + vec2(12.0, 0.0);
        let time = pos2(d.at(0.4, 0.5).x, d.app.grid_rect.bottom() - 12.0);
        let price_range = |d: &Driver| {
            let scale = &d.app.chart.panes[0].scale;
            scale.hi - scale.lo
        };
        let range = price_range(&d);
        let bar_w = d.app.chart.view.bar_w;
        d.scroll(price, 12.0);
        assert!(price_range(&d) < range);
        assert!(!d.app.chart.panes[0].scale.auto);
        assert_eq!(d.app.chart.view.bar_w, bar_w);

        let range = price_range(&d);
        d.scroll(time, 12.0);
        // Smooth scrolling hands out the wheel over a few more frames.
        for _ in 0..60 {
            d.frame(vec![]);
        }
        let zoomed = d.app.chart.view.bar_w;
        assert!(zoomed > bar_w);
        assert_eq!(price_range(&d), range);

        // As on TradingView, the bars' width follows the pointer's distance
        // from the right edge: the date grabbed stays under the pointer.
        let right = d.app.chart_ui.main_rect.right();
        d.drag(time, time + vec2(72.0, 0.0));
        let squeezed = d.app.chart.view.bar_w;
        assert!(squeezed < zoomed);
        let want = zoomed * (right - time.x - 72.0) / (right - time.x);
        assert!((squeezed - want).abs() < 0.05, "{squeezed} vs {want}");
        assert_eq!(price_range(&d), range);
        // And back the other way.
        d.drag(time, time - vec2(72.0, 0.0));
        assert!(d.app.chart.view.bar_w > squeezed);
    }

    #[test]
    fn zoom_tool_fits_the_dragged_range() {
        let mut d = Driver::new("zoom");
        let w0 = d.app.chart.view.bar_w;
        d.pick(Tool::Zoom);
        d.drag(d.at(0.4, 0.5), d.at(0.6, 0.5));
        assert!(d.app.chart.view.bar_w > w0 * 3.0, "{} vs {w0}", d.app.chart.view.bar_w);
        assert_eq!(d.app.layout.tool, Tool::Cross, "zooming is one go, as on TradingView");
    }

    /// A Python script reads another indicator's line: `bars[src]` is the
    /// line when its Source is linked, and a change to the line reruns it.
    #[test]
    fn python_reads_another_indicators_line() {
        if opentern_script::python::interpreter().is_none() {
            eprintln!("no Python; skipping");
            return;
        }
        let mut d = Driver::new("python-link");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("reader.py"),
            "from opentern import *\nindicator('Reader')\nsrc = input.source('close', 'Src')\n\
             def compute(bars):\n    plot([v * 2 for v in bars[src]], 'Double')\n",
        )
        .unwrap();
        let ema_meta = opentern_series::builtins::by_id("ema").unwrap();
        d.app.add_study(ema_meta);
        let ema = d.app.chart.studies.iter().find(|s| s.meta().id == "ema").unwrap().uid;
        d.app.add_script("reader.py");
        d.wait(|a| {
            a.chart
                .studies
                .iter()
                .any(|s| s.meta().id == "py:reader.py" && !s.inst.out.plots.is_empty())
        });
        let py = d
            .app
            .chart
            .studies
            .iter()
            .find(|s| s.meta().id == "py:reader.py")
            .unwrap()
            .uid;
        let mut inputs = d
            .app
            .chart
            .studies
            .iter()
            .find(|s| s.uid == py)
            .unwrap()
            .inst
            .inputs
            .clone();
        inputs.set(
            "src",
            opentern_series::study::Value::Text(opentern_series::study::link_key(ema, 0)),
        );
        d.app.chart.set_inputs(py, &inputs);
        let matches = |a: &crate::app::App| {
            let get = |u: u64| {
                a.chart
                    .studies
                    .iter()
                    .find(|s| s.uid == u)
                    .map(|s| s.inst.out.plots[0].clone())
            };
            let (Some(e), Some(p)) = (get(ema), get(py)) else {
                return false;
            };
            e.len() == p.len()
                && e.iter().filter(|v| v.is_finite()).count() > 50
                && e.iter()
                    .zip(&p)
                    .all(|(x, y)| (x.is_nan() && y.is_nan()) || (x * 2.0 - y).abs() < 1e-9)
        };
        d.wait(matches);
        // The EMA's settings change: the script follows.
        let mut ei = d
            .app
            .chart
            .studies
            .iter()
            .find(|s| s.uid == ema)
            .unwrap()
            .inst
            .inputs
            .clone();
        ei.set("length", opentern_series::study::Value::Int(30));
        d.app.chart.set_inputs(ema, &ei);
        d.wait(matches);
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn python_script_plots_on_the_chart_and_matches_the_builtin() {
        if opentern_script::python::interpreter().is_none() {
            eprintln!("no Python; skipping");
            return;
        }
        let mut d = Driver::new("python");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("rsi.py"),
            "from opentern import *\nindicator('Py RSI')\nn = input.int(14, 'Length')\n\
             def compute(bars):\n    plot(ta.rsi(bars.close, n), 'RSI', color='#7E57C2')\n    hline(70)\n",
        )
        .unwrap();
        d.app.add_script("rsi.py");
        d.wait(|a| {
            a.chart
                .studies
                .iter()
                .any(|s| s.meta().id == "py:rsi.py" && s.inst.out.plots[0].iter().any(|v| v.is_finite()))
        });
        // The SDK's RSI is written separately from the Rust one; they agree.
        let rsi = opentern_series::builtins::by_id("rsi").unwrap();
        let mut native = opentern_series::Instance::new(rsi, &rsi.default_inputs());
        let sess = opentern_series::study::sessions(&d.app.chart.bars, d.app.chart.tf, &jiff::tz::TimeZone::UTC);
        native.recompute(&d.app.chart.bars, &sess, d.app.chart.tf);
        let py = d.app.chart.studies.iter().find(|s| s.meta().id == "py:rsi.py").unwrap();
        // Compare the bars the script saw (it may lag a live tick).
        let n = py.inst.out.plots[0].iter().rposition(|v| v.is_finite()).unwrap();
        for i in 0..n {
            let (a, b) = (py.inst.out.plots[0][i], native.out.plots[0][i]);
            assert!(
                (a.is_nan() && b.is_nan()) || (a - b).abs() < 1e-9,
                "bar {i}: {a} vs {b}"
            );
        }
        assert_eq!(py.meta().placement, opentern_series::study::Placement::Pane);
        assert_eq!(py.meta().hlines.len(), 1);
        // Saved in the layout and restored with it.
        let state = d.app.chart.state();
        assert!(state.studies.iter().any(|s| s.id == "py:rsi.py"));
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn pine_script_plots_reloads_and_reports_errors() {
        let mut d = Driver::new("pine");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let src = "//@version=5\nindicator(\"Pine RSI\")\nlen = input.int(14, \"Length\")\nplot(ta.rsi(close, len), \"RSI\")\nhline(70)\n";
        std::fs::write(dir.join("rsi.pine"), src).unwrap();
        d.app.add_script("rsi.pine");
        let id = "pine:rsi.pine";
        d.wait(|a| a.chart.studies.iter().any(|s| s.meta().id == id));
        let rsi = opentern_series::builtins::by_id("rsi").unwrap();
        let mut native = opentern_series::Instance::new(rsi, &rsi.default_inputs());
        let sess = opentern_series::study::sessions(&d.app.chart.bars, d.app.chart.tf, &d.app.chart.sym_tz);
        native.recompute(&d.app.chart.bars, &sess, d.app.chart.tf);
        let pine = d.app.chart.studies.iter().find(|s| s.meta().id == id).unwrap();
        assert_eq!(pine.meta().placement, opentern_series::study::Placement::Pane);
        let n = d.app.chart.bars.len();
        for i in 0..n {
            let (a, b) = (pine.inst.out.plots[0][i], native.out.plots[0][i]);
            assert!(
                (a.is_nan() && b.is_nan()) || (a - b).abs() < 1e-9,
                "bar {i}: {a} vs {b}"
            );
        }
        // Edited in another editor: the chart picks it up.
        std::fs::write(dir.join("rsi.pine"), src.replace("input.int(14", "input.int(7")).unwrap();
        d.wait(|a| {
            a.chart
                .studies
                .iter()
                .find(|s| s.meta().id == id)
                .is_some_and(|s| s.inst.inputs.values.get("length") == Some(&opentern_series::study::Value::Int(14)))
                && a.scripts.iter().any(|r| {
                    r.pine
                        .as_ref()
                        .is_some_and(|p| matches!(p.meta().inputs[0].default, opentern_series::study::Value::Int(7)))
                })
        });
        // A syntax error keeps the last good version and says where.
        std::fs::write(
            dir.join("rsi.pine"),
            "//@version=5\nindicator(\"Pine RSI\")\nplot(ta.rsi(close, 14)\n",
        )
        .unwrap();
        d.wait(|a| a.chart.study_errors.values().any(|e| e.starts_with("Line 3")));
        assert!(d.app.chart.studies.iter().any(|s| s.meta().id == id));
        // Saved with the layout.
        assert!(d.app.chart.state().studies.iter().any(|s| s.id == id));
        assert_eq!(d.app.panics, 0);
    }

    /// A script with so many inputs that its legend title is wider than
    /// the chart (side panel open): the title is cut short and its buttons
    /// still work.
    #[test]
    fn a_long_legend_title_keeps_its_buttons() {
        let mut d = Driver::new("long-legend");
        d.app.layout.widget = Some(crate::shell::Widget::Watchlist);
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let mut src = String::from("//@version=6\nindicator(\"A strategy with a rather long name\", overlay = true)\n");
        for k in 0..40 {
            src.push_str(&format!("i{k} = input.float({}.5, \"Input {k}\")\n", 100 + k));
        }
        src.push_str("plot(close + i0 * 0)\n");
        std::fs::write(dir.join("long.pine"), src).unwrap();
        d.app.add_script("long.pine");
        d.wait(|a| a.chart.studies.iter().any(|s| s.meta().id.contains("long.pine")));
        let uid = d
            .app
            .chart
            .studies
            .iter()
            .find(|s| s.meta().id.contains("long.pine"))
            .unwrap()
            .uid;
        for _ in 0..10 {
            d.frame(vec![]);
        }
        let cid = d.app.chart.id;
        let title = d
            .ctx
            .read_response(egui::Id::new(("legend-title", cid, uid)))
            .expect("legend title")
            .rect;
        d.move_to(title.left_center() + egui::vec2(20.0, 0.0));
        d.frame(vec![]);
        d.frame(vec![]);
        let remove = d
            .ctx
            .read_response(egui::Id::new(("legend", cid, uid, "remove")))
            .expect("a remove button")
            .rect;
        let plot = d.app.chart_ui.main_rect;
        assert!(remove.right() <= plot.right(), "{remove:?} outside {plot:?}");
        // The pointer can travel along the row to the button.
        d.click(remove.center());
        d.wait(|a| !a.chart.studies.iter().any(|s| s.uid == uid));
    }

    #[test]
    fn luau_javascript_and_typescript_scripts_on_the_chart() {
        let mut d = Driver::new("langs");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let files = [
            (
                "rsi.luau",
                "indicator(\"Luau RSI\")\nlocal len = input.int(\"Length\", 14)\nfunction on_bar(bar)\n  plot(ta.rsi(bar.close, len), \"RSI\")\nend\n",
            ),
            (
                "rsi.js",
                "indicator(\"JS RSI\");\nconst len = input.int(\"Length\", 14);\nfunction onBar(bar) {\n  plot(ta.rsi(bar.close, len), \"RSI\");\n}\n",
            ),
            (
                "rsi.ts",
                "indicator(\"TS RSI\");\nconst len: number = input.int(\"Length\", 14);\nfunction onBar(bar: { close: number }) {\n  plot(ta.rsi(bar.close, len), \"RSI\");\n}\n",
            ),
        ];
        for (f, src) in files {
            std::fs::write(dir.join(f), src).unwrap();
            d.app.add_script(f);
        }
        let ids = ["luau:rsi.luau", "js:rsi.js", "ts:rsi.ts"];
        d.wait(|a| ids.iter().all(|id| a.chart.studies.iter().any(|s| s.meta().id == *id)));
        let rsi = opentern_series::builtins::by_id("rsi").unwrap();
        let mut native = opentern_series::Instance::new(rsi, &rsi.default_inputs());
        let sess = opentern_series::study::sessions(&d.app.chart.bars, d.app.chart.tf, &d.app.chart.sym_tz);
        native.recompute(&d.app.chart.bars, &sess, d.app.chart.tf);
        for id in ids {
            let s = d.app.chart.studies.iter().find(|s| s.meta().id == id).unwrap();
            for i in 0..d.app.chart.bars.len() {
                let (a, b) = (s.inst.out.plots[0][i], native.out.plots[0][i]);
                assert!(
                    (a.is_nan() && b.is_nan()) || (a - b).abs() < 1e-9,
                    "{id} bar {i}: {a} vs {b}"
                );
            }
        }
        // A runtime error shows in the legend with its line; fixing it recovers.
        std::fs::write(
            dir.join("rsi.luau"),
            "indicator(\"Luau RSI\")\nfunction on_bar(bar)\n  plot(ta.sma(bar.close, 0), \"RSI\")\nend\n",
        )
        .unwrap();
        d.wait(|a| {
            a.chart
                .study_errors
                .values()
                .any(|e| e.starts_with("Line 3") && e.contains("length"))
        });
        std::fs::write(dir.join("rsi.luau"), files[0].1).unwrap();
        d.wait(|a| !a.chart.study_errors.values().any(|e| e.contains("length")));
        assert!(d.app.chart.state().studies.iter().any(|s| s.id == "ts:rsi.ts"));
        // A Luau strategy gets a report, and the lab can optimize it.
        std::fs::write(
            dir.join("cross.luau"),
            "strategy(\"Luau cross\", { initial_capital = 1000000 })\nlocal fast = input.int(\"Fast\", 5)\nlocal slow = input.int(\"Slow\", 20)\n\
             function on_bar(bar)\n  local f = ta.sma(bar.close, fast)\n  local s = ta.sma(bar.close, slow)\n\
               local up = ta.crossover(f, s)\n  local dn = ta.crossunder(f, s)\n\
               if up then strategy.entry(\"L\", \"long\") end\n  if dn then strategy.close(\"L\") end\nend\n",
        )
        .unwrap();
        d.app.add_script("cross.luau");
        d.wait(|a| {
            a.strategies
                .runs
                .iter()
                .any(|r| r.name == "Luau cross" && !r.broker.trades.is_empty())
        });
        let uid = d
            .app
            .strategies
            .runs
            .iter()
            .find(|r| r.name == "Luau cross")
            .unwrap()
            .uid;
        d.app.strategies.selected = Some(uid);
        d.app.layout.tab = Some(crate::shell::Tab::Lab);
        d.app.lab_autorun("optimize");
        d.wait(|a| !a.lab.status.is_empty() && a.lab.status.contains("runs in"));
        d.app.lab.setup.mode = crate::lab::Mode::Portfolio;
        d.app.lab_run();
        d.wait(|a| a.lab.status.contains("symbols in"));
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn pine_fetches_other_symbols_and_lower_timeframes() {
        let mut d = Driver::new("feeds");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("other.pine"),
            "//@version=5\nindicator(\"Other\")\nplot(request.security(\"ETHUSDT\", timeframe.period, close), \"ETH\")\n\
             plot(array.size(request.security_lower_tf(syminfo.tickerid, \"30\", close)), \"Halves\")\n",
        )
        .unwrap();
        d.app.add_script("other.pine");
        let id = "pine:other.pine";
        // At first na; once the feeds arrive the script reruns with values.
        d.wait(|a| {
            a.chart.studies.iter().find(|s| s.meta().id == id).is_some_and(|s| {
                let n = s.inst.out.plots[0].len();
                n > 10 && !s.inst.out.plots[0][n - 2].is_nan() && s.inst.out.plots[1][n - 2] == 2.0
            })
        });
        assert!(d.app.feeds.read().unwrap().keys().any(|k| k.starts_with("ETHUSDT|")));
        let s = d.app.chart.studies.iter().find(|s| s.meta().id == id).unwrap();
        let eth = s.inst.out.plots[0].iter().rev().nth(1).copied().unwrap();
        let btc = d.app.chart.bars.iter().rev().nth(1).unwrap().close;
        assert!(eth != btc, "a different series: {eth} vs {btc}");
        assert_eq!(d.app.panics, 0);
    }

    /// A strategy with `use_bar_magnifier` asks for the chart symbol's
    /// lower timeframe (10 minutes on the hourly chart); once it's in, the
    /// strategy runs again, its fills along those bars (issue #51).
    #[test]
    fn the_bar_magnifier_fetches_the_lower_timeframe() {
        let mut d = Driver::new("magnifier");
        assert_eq!(d.app.chart.tf.label(), "1h");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("mag.pine"),
            "//@version=6\nstrategy(\"Mag\", use_bar_magnifier = true)\nf = ta.sma(close, 5)\ns = ta.sma(close, 20)\n\
             if ta.crossover(f, s)\n    strategy.entry(\"L\", strategy.long)\nstrategy.exit(\"X\", \"L\", profit = 50, loss = 50)\nplot(f)\n",
        )
        .unwrap();
        d.app.add_script("mag.pine");
        let key = opentern_pine::feed_key(&d.app.chart.symbol.id, opentern_core::Timeframe::parse("10").unwrap());
        d.wait(|a| a.feeds.read().unwrap().contains_key(&key));
        // Run again with the feed in: nothing more wanted, trades made.
        d.wait(|a| {
            a.chart.studies.iter().any(|s| {
                s.inst
                    .latest_state()
                    .and_then(|st| st.downcast_ref::<opentern_pine::PineStudy>())
                    .is_some_and(|p| {
                        p.wanted().is_empty()
                            && p.read_feeds().iter().any(|w| w.tf.label() == "10m")
                            && p.broker().is_some_and(|b| !b.trades.is_empty())
                    })
            })
        });
        assert_eq!(d.app.panics, 0);
    }

    /// The bundled script keeps its immediate symbol search and applies
    /// the chosen symbol on confirmation, before its first chart run.
    #[test]
    fn correlation_asks_for_its_symbol_with_the_real_search() {
        let mut d = Driver::new("correlation-pick");
        let b = &crate::sources::BUNDLED[0];
        let entry = crate::dialogs::Entry::Script {
            file: b.file.to_string(),
            name: b.name.to_string(),
            strategy: false,
            bundled: Some(b.category),
        };
        assert!(crate::dialogs::add_entry(&mut d.app, entry));
        let picking = |a: &crate::app::App| matches!(&a.modal, Some(crate::dialogs::Modal::ConfirmInputs(s)) if s.picking.is_some());
        assert!(picking(&d.app), "the search opens at once");
        d.frame(vec![]);
        for ch in "ETH".chars() {
            d.frame(vec![Event::Text(ch.to_string())]);
        }
        d.wait(|a| match &a.modal {
            Some(crate::dialogs::Modal::ConfirmInputs(s)) => s
                .picking
                .as_ref()
                .is_some_and(|(_, s)| s.query == "ETH" && s.got == s.seq),
            _ => false,
        });
        d.key(Key::Enter, Modifiers::NONE);
        d.wait(|a| matches!(&a.modal, Some(crate::dialogs::Modal::ConfirmInputs(s)) if s.picking.is_none()));
        let cc = format!("pine:{}", b.file);
        assert!(d.app.chart.studies.iter().all(|s| s.meta().id != cc));
        let symbol_button = format!("{}  BINANCE:ETHUSDT", crate::icons::ph::MAGNIFYING_GLASS);
        let selected = d.text_rect(&symbol_button).unwrap();
        d.click(selected.center());
        assert!(picking(&d.app));
        d.key(Key::Escape, Modifiers::NONE);
        d.frame(vec![]);
        assert!(matches!(&d.app.modal, Some(crate::dialogs::Modal::ConfirmInputs(s)) if s.picking.is_none()));
        let ok = d.text_rect(crate::i18n::tr("Ok")).unwrap();
        d.click(ok.center());
        let s = d.app.chart.studies.iter().find(|s| s.meta().id == cc).unwrap();
        assert_eq!(
            s.inst.inputs.text("symbol"),
            "BINANCE:ETHUSDT",
            "Esc keeps the prior selection"
        );
        assert_eq!(d.app.panics, 0);
    }

    /// The bundled Correlation Coefficient runs like a script (no file on
    /// disk), fetches the other symbol, and agrees with a Pearson
    /// correlation worked out here from the same two series.
    #[test]
    fn correlation_coefficient_is_built_in_and_right() {
        let mut d = Driver::new("correlation");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        // The other symbol's closes as the script sees them, to check against.
        std::fs::write(
            dir.join("goog.pine"),
            "//@version=6\nindicator(\"Goog\")\nplot(request.security(\"NASDAQ:GOOG\", timeframe.period, close))\n",
        )
        .unwrap();
        let file = crate::sources::BUNDLED[0].file;
        assert!(!dir.join(file).exists(), "nothing on disk");
        assert!(d.app.add_script(file));
        d.frame(vec![]);
        d.key(Key::Escape, Modifiers::NONE);
        let ok = d.text_rect(crate::i18n::tr("Ok")).unwrap();
        d.click(ok.center());
        d.app.add_script("goog.pine");
        let cc = format!("pine:{file}");
        let ready = |a: &crate::app::App, id: &str| {
            a.chart.studies.iter().find(|s| s.meta().id == id).is_some_and(|s| {
                let p = &s.inst.out.plots[0];
                p.len() > 30 && !p[p.len() - 2].is_nan()
            })
        };
        d.wait(|a| ready(a, &cc) && ready(a, "pine:goog.pine"));
        let get = |id: &str| {
            d.app
                .chart
                .studies
                .iter()
                .find(|s| s.meta().id == id)
                .unwrap()
                .inst
                .out
                .plots[0]
                .clone()
        };
        let (r, other) = (get(&cc), get("pine:goog.pine"));
        let closes: Vec<f64> = d.app.chart.bars.iter().map(|b| b.close).collect();
        let s = d.app.chart.studies.iter().find(|s| s.meta().id == cc).unwrap();
        assert_eq!(s.meta().name, "Correlation Coefficient");
        assert_eq!(s.meta().hlines.len(), 3);
        let n = r.len();
        let mut checked = 0;
        for i in (n - 40)..(n - 1) {
            let (x, y) = (&closes[i + 1 - 20..=i], &other[i + 1 - 20..=i]);
            if y.iter().any(|v| v.is_nan()) {
                continue;
            }
            let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
            let (mx, my) = (mean(x), mean(y));
            let cov: f64 = x.iter().zip(y).map(|(a, b)| (a - mx) * (b - my)).sum();
            let vx: f64 = x.iter().map(|a| (a - mx).powi(2)).sum();
            let vy: f64 = y.iter().map(|b| (b - my).powi(2)).sum();
            let want = cov / (vx * vy).sqrt();
            assert!((r[i] - want).abs() < 1e-9, "bar {i}: {} vs {want}", r[i]);
            assert!((-1.0..=1.0).contains(&r[i]));
            checked += 1;
        }
        assert!(checked > 20, "{checked}");
        assert_eq!(d.app.panics, 0);
    }

    /// A script that reads the visible bars follows the chart as it's
    /// scrolled, here with PineCoders' VisibleChart.
    #[test]
    fn visible_chart_scripts_follow_the_view() {
        let mut d = Driver::new("visible-chart");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("vis.pine"),
            "//@version=6\nindicator(\"Vis\")\nimport PineCoders/VisibleChart/5 as vc\nplot(vc.high())\nplot(vc.low())\n",
        )
        .unwrap();
        d.wait(|a| a.chart.bars.len() > 200);
        d.app.add_script("vis.pine");
        let drawn = |a: &crate::app::App| {
            let s = a.chart.studies.iter().find(|s| s.meta().id == "pine:vis.pine")?;
            Some((*s.inst.out.plots[0].last()?, *s.inst.out.plots[1].last()?))
        };
        // The highest high and lowest low of the bars in view.
        let width = d.at(1.0, 0.5).x - d.at(0.0, 0.5).x;
        let in_view = |a: &crate::app::App| {
            let w = width / a.chart.view.bar_w;
            let last = (a.chart.view.right.round() as usize).min(a.chart.bars.len() - 1);
            let first = (a.chart.view.right - w as f64).ceil().max(0.0) as usize;
            let bars = &a.chart.bars[first..=last];
            (
                bars.iter().map(|b| b.high).fold(f64::MIN, f64::max),
                bars.iter().map(|b| b.low).fold(f64::MAX, f64::min),
            )
        };
        let right = |a: &crate::app::App| {
            let (want, got) = (in_view(a), drawn(a));
            got.is_some_and(|g| (g.0 - want.0).abs() < want.0 * 0.002 && (g.1 - want.1).abs() < want.1 * 0.002)
        };
        d.wait(right);
        let before = drawn(&d.app);
        for _ in 0..3 {
            let (from, to) = (d.at(0.2, 0.5), d.at(0.8, 0.5));
            d.drag(from, to);
        }
        d.wait(|a| drawn(a) != before && right(a));
        assert_eq!(d.app.panics, 0);
    }

    /// How long Cumulative Volume Delta takes on real data, the first time.
    #[test]
    #[ignore = "real services"]
    fn volume_delta_loads_soon() {
        let mut d = Driver::live("cvd-live");
        let m15 = opentern_core::Timeframe::parse("15").unwrap();
        d.app.set_interval(m15);
        d.wait(|a| a.chart.tf == m15 && a.chart.bars.len() > 500);
        let t0 = std::time::Instant::now();
        let b = crate::sources::BUNDLED
            .iter()
            .find(|b| b.name == "Cumulative Volume Delta");
        d.app.add_script(b.unwrap().file);
        let have = |a: &App| {
            let s = a.chart.studies.last().filter(|s| s.meta().id.contains("pine:"));
            s.and_then(|s| s.inst.out.plots.first())
                .map_or(0, |p| p.iter().filter(|v| v.is_finite()).count())
        };
        d.wait(|a| have(a) > 100);
        eprintln!("the newest bars: {:?} ({} of them)", t0.elapsed(), have(&d.app));
        let whole = d.app.chart.bars.len() * 9 / 10;
        d.wait(|a| have(a) > whole);
        eprintln!("the whole chart: {:?}", t0.elapsed());
    }

    /// The built-ins made with TradingView's libraries run from the app:
    /// Cumulative Volume Delta asks for the minutes inside the chart's hours.
    #[test]
    fn volume_delta_and_ratings_are_built_in() {
        let mut d = Driver::new("cvd");
        d.wait(|a| a.chart.bars.len() > 100);
        for name in ["Cumulative Volume Delta", "Technical Ratings"] {
            let b = crate::sources::BUNDLED.iter().find(|b| b.name == name).unwrap();
            d.app.add_script(b.file);
            let id = format!("pine:{}", b.file);
            d.wait(|a| {
                let s = a.chart.studies.iter().find(|s| s.meta().id == id);
                s.is_some_and(|s| {
                    let p = &s.inst.out.plots[0];
                    p.len() > 30 && p[p.len() - 30..].iter().all(|v| v.is_finite())
                })
            });
            let run = d.app.scripts.last().unwrap();
            assert!(
                run.compile_error.is_none() && run.error.is_none(),
                "{name}: {:?}",
                run.error
            );
            let s = d.app.chart.studies.iter().find(|s| s.meta().id == id).unwrap();
            let plots = &s.inst.out.plots;
            let n = plots[0].len();
            if name == "Technical Ratings" {
                assert!(plots[0][n - 30..].iter().all(|v| (-1.0..=1.0).contains(v)));
                continue;
            }
            // Its values are in the candle's colour, with one tag on the scale.
            assert_eq!(
                [0, 1, 2, 3].map(|p| s.plot_tint(p)),
                [(0, false), (0, false), (0, false), (0, true)]
            );
            for i in n - 30..n - 1 {
                let (o, h, l, c) = (plots[0][i], plots[1][i], plots[2][i], plots[3][i]);
                assert!(l <= o.min(c) && o.max(c) <= h, "bar {i}");
                // It carries on from the last bar, or starts the day at 0.
                assert!(o == 0.0 || (o - plots[3][i - 1]).abs() < 1e-6, "bar {i}");
            }
        }
        assert_eq!(d.app.panics, 0);
    }

    /// Bollinger Bars: the whole bar in blue, its body over it.
    #[test]
    fn bollinger_bars_are_built_in() {
        let mut d = Driver::new("bollinger-bars");
        d.wait(|a| a.chart.bars.len() > 100);
        let b = crate::sources::BUNDLED
            .iter()
            .find(|b| b.name == "Bollinger Bars")
            .unwrap();
        d.app.add_script(b.file);
        let id = format!("pine:{}", b.file);
        d.wait(|a| a.chart.studies.iter().any(|s| s.meta().id == id));
        d.wait(|a| {
            let s = a.chart.studies.iter().find(|s| s.meta().id == id).unwrap();
            s.inst.out.plots[0].len() == a.chart.bars.len() && s.inst.out.plots[0][50].is_finite()
        });
        let run = d.app.scripts.last().unwrap();
        assert!(run.compile_error.is_none() && run.error.is_none(), "{:?}", run.error);
        let s = d.app.chart.studies.iter().find(|s| s.meta().id == id).unwrap();
        assert_eq!(s.meta().placement, opentern_series::study::Placement::Overlay);
        let (p, bar) = (&s.inst.out.plots, d.app.chart.bars[50]);
        let at = |k: usize| p[k][50];
        assert_eq!([at(0), at(3)], [bar.high, bar.low], "the whole bar");
        assert_eq!([at(4), at(7)], [bar.open, bar.close], "its body");
        assert_eq!(d.app.panics, 0);
    }

    /// Pivot Points Standard reads the symbol's daily bars on an hourly
    /// chart, as far back as its period needs, and again when that grows.
    #[test]
    fn pivots_read_daily_bars() {
        use opentern_series::study::Value;
        let mut d = Driver::new("pivots-daily");
        let h1 = opentern_core::Timeframe::parse("60").unwrap();
        d.app.set_interval(h1);
        d.wait(|a| a.chart.tf == h1 && a.chart.bars.len() > 100);
        let m = opentern_series::builtins::by_id("pivots_std").unwrap();
        d.app.add_study(m);
        let uid = d.app.chart.studies.last().unwrap().uid;
        let key = format!("{}|1D", d.app.chart.symbol.id);
        let lines = |a: &App| {
            let s = a.chart.studies.iter().find(|s| s.uid == uid).unwrap();
            s.inst.drawings.as_ref().map_or(Vec::new(), |d| d.lines.clone())
        };
        let set = |d: &mut Driver, tf: &str| {
            let s = d.app.chart.studies.iter().find(|s| s.uid == uid).unwrap();
            let mut ins = s.inst.inputs.clone();
            ins.set("tf", Value::Text(tf.into()));
            d.app.chart.set_inputs(uid, &ins);
        };
        set(&mut d, "Daily");
        d.wait(|a| !lines(a).is_empty());
        // The newest day's P is the day before's high, low and close.
        let daily = d.app.feeds.read().unwrap()[&key].clone();
        let all = lines(&d.app);
        let p = &all[all.len() - 11];
        let k = daily.partition_point(|b| b.time <= p.x1) - 1;
        let b = daily[k - 1];
        assert!((p.y1 - (b.high + b.low + b.close) / 3.0).abs() < 1e-9 * p.y1);
        let had = daily.len();
        set(&mut d, "Biyearly");
        d.wait(|a| a.feeds.read().unwrap()[&key].len() > had && !lines(a).is_empty());
        assert_eq!(d.app.panics, 0);
    }

    /// A volume profile is built from smaller bars than the chart's.
    #[test]
    fn volume_profiles_read_smaller_bars() {
        let mut d = Driver::new("profile-bars");
        d.wait(|a| a.chart.bars.len() > 100);
        let m = opentern_series::builtins::all()
            .iter()
            .find(|m| m.id == "vpvr")
            .unwrap();
        d.app.add_study(m);
        d.wait(|a| !a.chart.inner.is_empty());
        let n = d.app.chart.bars.len();
        let part = d.app.chart.profile_bars(n - 30, n - 2);
        assert!(part.len() > 29 * 3, "{}", part.len());
        // Another interval's are no use, and they go with the indicator.
        d.app.chart.studies.clear();
        d.wait(|a| a.chart.inner.is_empty());
        assert_eq!(d.app.panics, 0);
    }

    /// The Seasonality table: a row per year, and under each month the
    /// average of its changes.
    #[test]
    fn seasonality_is_a_table() {
        let mut d = Driver::new("seasonality-table");
        d.wait(|a| a.chart.bars.len() > 100);
        let b = crate::sources::BUNDLED
            .iter()
            .find(|b| b.name == "Seasonality")
            .unwrap();
        d.app.add_script(b.file);
        let id = format!("pine:{}", b.file);
        let rows = |a: &App| -> Vec<Vec<String>> {
            let s = a.chart.studies.iter().find(|s| s.meta().id == id);
            let Some(t) = s
                .and_then(|s| s.inst.drawings.as_ref())
                .and_then(|d| d.tables.first().cloned())
            else {
                return Vec::new();
            };
            t.cells
                .chunks(t.columns)
                .map(|r| r.iter().map(|c| c.text.to_string()).collect())
                .collect()
        };
        d.wait(|a| rows(a).len() > 5);
        let t = rows(&d.app);
        let of = |s: &str| s.trim_end_matches('%').parse::<f64>().ok();
        let blank = t.iter().position(|r| r[0].is_empty()).unwrap();
        assert_eq!(
            t[blank + 1..].iter().map(|r| r[0].as_str()).collect::<Vec<_>>(),
            ["Average", "StDev", "Positive"]
        );
        // The demo's months are 30 days long, so now and then two start in one
        // of the calendar's (real ones never do): those, and the month before, are left out.
        let feeds = d.app.feeds.read().unwrap();
        let key = opentern_pine::feed_key(&d.app.chart.symbol.id, opentern_core::Timeframe::parse("1M").unwrap());
        let mut starts = std::collections::HashMap::new();
        for b in feeds[&key].iter() {
            let at = jiff::Timestamp::from_millisecond(b.time).unwrap();
            let at = at.to_zoned(jiff::tz::TimeZone::UTC);
            if at.year() >= 2015 {
                *starts.entry((at.year(), at.month())).or_insert(0) += 1;
            }
        }
        let mut checked = 0;
        for m in 1..=12 {
            if starts
                .iter()
                .any(|((_, k), n)| *n > 1 && [m, m % 12 + 1].contains(&(*k as usize)))
            {
                continue;
            }
            let v: Vec<f64> = t[1..blank].iter().filter_map(|r| of(&r[m])).collect();
            let mean = v.iter().sum::<f64>() / v.len() as f64;
            assert!((mean - of(&t[blank + 1][m]).unwrap()).abs() < 0.011, "month {m}: {t:?}");
            checked += 1;
        }
        assert!(checked >= 4, "{checked}: {starts:?}");
        drop(feeds);
        assert_eq!(d.app.panics, 0);
    }

    /// Up/Down Volume splits each bar's volume by the smaller bars inside
    /// it: up above zero, down below, the notch at their sum.
    #[test]
    fn up_down_volume_is_built_in() {
        let mut d = Driver::new("up-down-volume");
        d.wait(|a| a.chart.bars.len() > 100);
        // The same sums worked out apart, from the minutes themselves.
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("apart.pine"),
            "//@version=6\nindicator(\"Apart\")\n\
             ltf = timeframe.isintraday ? \"1\" : timeframe.isdaily ? \"5\" : \"60\"\n\
             dir() =>\n    var int s = 1\n    s := close > open ? 1 : close < open ? -1 : close > close[1] ? 1 : close < close[1] ? -1 : s\n    s\n\
             [s, v] = request.security_lower_tf(syminfo.tickerid, ltf, [dir(), volume])\n\
             float u = 0\nfloat n = 0\n\
             if s.size() > 0\n    for i = 0 to s.size() - 1\n        if s.get(i) > 0\n            u += v.get(i)\n        else\n            n -= v.get(i)\n\
             plot(s.size() > 0 ? u : na)\nplot(s.size() > 0 ? n : na)\n",
        )
        .unwrap();
        let b = crate::sources::BUNDLED
            .iter()
            .find(|b| b.name == "Up/Down Volume")
            .unwrap();
        d.app.add_script(b.file);
        d.app.add_script("apart.pine");
        let id = format!("pine:{}", b.file);
        let plots = |a: &App, id: &str| {
            let s = a.chart.studies.iter().find(|s| s.meta().id == id);
            s.map(|s| s.inst.out.plots.clone()).unwrap_or_default()
        };
        let ready = |a: &App, id: &str| {
            plots(a, id)
                .first()
                .is_some_and(|p| p.len() > 30 && p[p.len() - 30..].iter().all(|v| v.is_finite()))
        };
        d.wait(|a| ready(a, &id) && ready(a, "pine:apart.pine"));
        let run = d.app.scripts.iter().find(|r| r.file == b.file).unwrap();
        assert!(run.compile_error.is_none() && run.error.is_none(), "{:?}", run.error);
        let (ours, apart) = (plots(&d.app, &id), plots(&d.app, "pine:apart.pine"));
        let n = ours[0].len();
        // Not the live bar: its minutes may have moved on between the two.
        for i in n - 30..n - 1 {
            let (up, down, delta) = (ours[0][i], ours[1][i], ours[2][i]);
            assert!(up >= 0.0 && down <= 0.0 && up - down > 0.0, "bar {i}");
            assert!((up + down - delta).abs() <= 1e-9 * (up - down), "bar {i}");
            let near = |a: f64, b: f64| (a - b).abs() <= 1e-9 * (up - down);
            assert!(near(up, apart[0][i]) && near(down, apart[1][i]), "bar {i}");
        }
        assert_eq!(d.app.panics, 0);
    }

    /// The bundled Open Interest reads the chart's perpetual's `…_OI`
    /// ticker (a spot pair's: the same exchange's perpetual) and draws it as
    /// candles, the same values a script reading the ticker gets.
    #[test]
    fn open_interest_is_built_in() {
        let mut d = Driver::new("open-interest");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("oi.pine"),
            "//@version=6\nindicator(\"OI close\")\nplot(request.security(\"Bybit:BTCUSDT.P_OI\", timeframe.period, close))\n",
        )
        .unwrap();
        d.app.open_symbol(opentern_core::Symbol::bare("BYBIT:BTCUSDT"));
        d.wait(|a| a.chart.symbol.id == "BYBIT:BTCUSDT" && a.chart.bars.len() > 100);
        let b = crate::sources::BUNDLED
            .iter()
            .find(|b| b.name == "Open Interest")
            .unwrap();
        // No inputs to confirm: it goes straight on the chart.
        assert!(!d.app.add_script(b.file));
        assert!(d.app.scripts.last().is_some_and(|r| r.compile_error.is_none()));
        d.app.add_script("oi.pine");
        let id = format!("pine:{}", b.file);
        let plots = |a: &crate::app::App, id: &str| {
            a.chart
                .studies
                .iter()
                .find(|s| s.meta().id == id)
                .map(|s| s.inst.out.plots.clone())
                .unwrap_or_default()
        };
        let ready = |a: &crate::app::App, id: &str| {
            plots(a, id)
                .last()
                .is_some_and(|p| p.len() > 30 && p[p.len() - 30..].iter().all(|v| v.is_finite()))
        };
        d.wait(|a| ready(a, &id) && ready(a, "pine:oi.pine"));
        assert!(
            d.app
                .feeds_state
                .reqs
                .values()
                .all(|r| r.symbol.ends_with("BTCUSDT.P_OI")),
            "{:?}",
            d.app
                .feeds_state
                .reqs
                .values()
                .map(|r| r.symbol.clone())
                .collect::<Vec<_>>()
        );
        let s = d.app.chart.studies.iter().find(|s| s.meta().id == id).unwrap();
        assert_eq!(s.meta().name, "Open Interest");
        assert_eq!(s.meta().placement, opentern_series::study::Placement::Pane);
        // Its candles close where the script's plot does ("Bybit:" read as
        // "BYBIT:", TradingView's way).
        let (oi, other) = (plots(&d.app, &id), plots(&d.app, "pine:oi.pine"));
        let (close, mine) = (oi.last().unwrap(), &other[0]);
        let n = close.len();
        for i in n - 30..n {
            assert_eq!(close[i], mine[i], "bar {i}");
        }
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn execution_marks_style_controls_are_available_from_strategy_properties() {
        let mut d = Driver::new("execution-marks-style");
        d.screen = vec2(1000.0, 640.0);
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("marks.pine"),
            "//@version=6\nstrategy(\"Marks\", overlay=true)\nif bar_index == 0\n    strategy.entry(\"E\", strategy.long)\n",
        )
        .unwrap();
        d.app.add_script("marks.pine");
        d.wait(|a| a.strategies.runs.iter().any(|r| r.name == "Marks"));
        let uid = d.app.strategies.runs.iter().find(|r| r.name == "Marks").unwrap().uid;
        d.app.open_strategy_props(uid);
        // Let the scroll area measure the form and the centred modal settle.
        for _ in 0..16 {
            d.frame(vec![]);
        }
        let texts = d.texts();
        for name in [
            "Trades on chart",
            "Signal labels",
            "Quantity",
            "Trade links",
            "Position average price",
            "Bar magnifier",
            "Fill on real prices",
            "Margin calls",
            "Maintenance",
        ] {
            assert!(texts.iter().any(|t| t == name), "missing {name}: {texts:?}");
        }
        // At the bottom of the form: scroll to it, then its switch, right
        // of the label column.
        let at = d
            .text_rect("Capital and size")
            .unwrap_or(Rect::from_center_size(pos2(500.0, 320.0), egui::Vec2::ZERO));
        for _ in 0..6 {
            d.scroll(pos2(500.0, at.center().y + 40.0), -400.0);
        }
        for _ in 0..8 {
            d.frame(vec![]);
        }
        for name in ["Signal labels", "Trade links"] {
            let label = d.text_rect(name).unwrap();
            d.click(pos2(label.left() + 178.0, label.center().y));
        }
        let ok = d.text_rect("Ok").unwrap().center();
        d.click(ok);
        assert!(
            d.app.modal.is_none(),
            "Ok should close Strategy settings; click at {ok:?}"
        );
        let style = d.app.strategy_mark_style("marks.pine");
        assert!(
            style.trades && !style.signal_labels && style.quantity && !style.links && style.average,
            "{style:?}"
        );
        d.wait(|a| {
            a.chart
                .marks
                .as_ref()
                .is_some_and(|m| !m.style.signal_labels && !m.style.links)
        });
    }

    #[test]
    fn strategy_report_and_trade_marks() {
        let mut d = Driver::new("strategy");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("cross.pine"),
            "//@version=5\nstrategy(\"Cross\", overlay = true)\nf = ta.sma(close, 5)\ns = ta.sma(close, 20)\n\
             if ta.crossover(f, s)\n    strategy.entry(\"L\", strategy.long)\nif ta.crossunder(f, s)\n    strategy.close(\"L\")\n",
        )
        .unwrap();
        d.app.add_script("cross.pine");
        d.wait(|a| {
            a.strategies
                .runs
                .iter()
                .any(|r| r.name == "Cross" && !r.broker.trades.is_empty())
        });
        let run = &d.app.strategies.runs[0];
        assert_eq!(run.report.all.total_trades, run.broker.trades.len());
        let marks = d.app.chart.marks.clone().expect("trade marks");
        assert!(marks.fills.len() >= 2 * run.broker.trades.len());
        // The report tab draws without trouble on every sub-tab.
        d.app.layout.tab = Some(crate::shell::Tab::Report);
        for tab in [
            crate::strategy::ReportTab::Overview,
            crate::strategy::ReportTab::Performance,
            crate::strategy::ReportTab::Trades,
            crate::strategy::ReportTab::Ratios,
            crate::strategy::ReportTab::List,
            crate::strategy::ReportTab::Properties,
        ] {
            d.app.strategies.tab = tab;
            for _ in 0..3 {
                d.frame(vec![]);
            }
        }
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn paper_orders_fill_and_survive_a_restart() {
        use opentern_engine::paper::{Kind, Ticket};
        let mut d = Driver::new("paper");
        // Two demo bitcoins cost more than the $100k a cash account holds.
        d.app.paper.account.leverage = 4.0;
        let sym = d.app.chart.symbol.id.clone();
        let last = d.app.last_price(&sym).expect("a price");
        let ticket = Ticket {
            currency: String::new(),
            symbol: sym.clone(),
            buy: true,
            qty: 2.0,
            kind: Kind::Market,
            take_profit: Some(last * 1.5),
            stop_loss: Some(last * 0.5),
        };
        d.app.paper.account.place(ticket, Some(last), 0).unwrap();
        d.app.layout.tab = Some(crate::shell::Tab::Paper);
        for _ in 0..5 {
            d.frame(vec![]);
        }
        assert_eq!(d.app.paper.account.position(&sym).unwrap().qty, 2.0);
        assert_eq!(d.app.paper.account.orders.len(), 2, "take-profit and stop-loss");
        assert!(d.app.chart.paper.len() >= 3, "position and both brackets on the chart");
        // Saved when something happens in the tab; force one save, reopen.
        d.app.paper.account.cancel(d.app.paper.account.orders[0].id);
        let json = serde_json::to_string(&d.app.paper.account).unwrap();
        d.app.store.set_value("paper_account", &json).unwrap();
        let path = d.dir.clone();
        std::mem::forget(d);
        let d = Driver::open(path);
        assert_eq!(d.app.paper.account.position(&sym).unwrap().qty, 2.0);
        assert_eq!(d.app.paper.account.orders.len(), 1);
    }

    #[test]
    fn chart_trading_and_several_paper_accounts() {
        use opentern_engine::paper::{Kind, Ticket};
        let mut d = Driver::new("chart-trading");
        let sym = d.app.chart.symbol.id.clone();
        let last = d.app.last_price(&sym).expect("a price");
        let limit = last * 0.995;
        let id = d
            .app
            .paper
            .account
            .place(
                Ticket {
                    currency: String::new(),
                    symbol: sym.clone(),
                    buy: true,
                    qty: 1.0,
                    kind: Kind::Limit(limit),
                    take_profit: None,
                    stop_loss: None,
                },
                Some(last),
                0,
            )
            .unwrap();
        for _ in 0..3 {
            d.frame(vec![]);
        }
        // Drag the order's tag up the chart: the order moves with it.
        let main = d.app.chart_ui.main_rect;
        let sc = &d.app.chart.panes[0].scale;
        let y_of = |v: f64| main.top() + ((sc.hi - v) / (sc.hi - sc.lo)) as f32 * main.height();
        let from = egui::pos2(main.left() + 20.0, y_of(limit));
        let to = egui::pos2(from.x, from.y - 40.0);
        d.drag(from, to);
        for _ in 0..3 {
            d.frame(vec![]);
        }
        let moved = match d.app.paper.account.orders.iter().find(|o| o.id == id).unwrap().kind {
            Kind::Limit(p) => p,
            _ => unreachable!(),
        };
        assert!(moved > limit, "moved from {limit} to {moved}");
        assert!(d.app.paper.status.starts_with("Order moved"), "{}", d.app.paper.status);
        // The × cancels it.
        d.app.chart_actions(vec![crate::chart::ui::Action::PaperCancel(id)]);
        assert!(d.app.paper.account.orders.is_empty());
        // A second account keeps its own orders; both are saved.
        d.app
            .paper
            .account
            .place(
                Ticket {
                    currency: String::new(),
                    symbol: sym.clone(),
                    buy: true,
                    qty: 1.0,
                    kind: Kind::Limit(last * 0.9),
                    take_profit: None,
                    stop_loss: None,
                },
                Some(last),
                0,
            )
            .unwrap();
        d.app.new_account_for_test();
        assert_eq!(d.app.paper.account.name, "Paper account 2");
        assert!(d.app.paper.account.orders.is_empty());
        assert_eq!(d.app.paper.others[0].orders.len(), 1);
        d.app.switch_account_for_test(0);
        assert_eq!(d.app.paper.account.orders.len(), 1);
        let path = d.dir.clone();
        std::mem::forget(d);
        let d = Driver::open(path);
        assert_eq!(d.app.paper.account.orders.len(), 1);
        assert_eq!(d.app.paper.others.len(), 1);
        assert_eq!(d.app.paper.others[0].name, "Paper account 2");
    }

    #[test]
    fn price_alerts_fire_once_and_are_logged() {
        use opentern_engine::alerts::{Alert, Condition, Freq, Op};
        let mut d = Driver::new("alerts");
        let sym = d.app.chart.symbol.id.clone();
        let last = d.app.last_price(&sym).unwrap();
        d.app.save_alert(Alert {
            name: "Above".into(),
            symbol: sym.clone(),
            condition: Condition::Price {
                op: Op::GreaterThan,
                value: last * 0.5,
            },
            freq: Freq::Once,
            ..Alert::default()
        });
        // Never fires: the price is far below.
        d.app.save_alert(Alert {
            name: "Far".into(),
            symbol: sym.clone(),
            condition: Condition::Price {
                op: Op::LessThan,
                value: last * 0.1,
            },
            freq: Freq::OncePerBar,
            ..Alert::default()
        });
        for _ in 0..3 {
            d.frame(vec![]);
        }
        assert_eq!(d.app.alerts.log.len(), 1);
        assert_eq!(d.app.alerts.log[0].name, "Above");
        assert!(!d.app.alerts.list[0].0.active, "only once: off after firing");
        assert!(d.app.alerts.list[1].0.active);
        assert_eq!(d.app.notes.list.len(), 1, "a notification");
        assert_eq!(d.app.notes.list[0].title, "Above");
        assert_eq!(d.app.store.alert_log(10).len(), 1);
        // Alt+A opens the dialog (real keyboards also send the letter as
        // text, which must not start a symbol search).
        let ev = |pressed| Event::Key {
            key: Key::A,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::ALT,
        };
        d.frame(vec![
            Event::ModifiersChanged(Modifiers::ALT),
            ev(true),
            Event::Text("a".into()),
        ]);
        d.frame(vec![ev(false), Event::ModifiersChanged(Modifiers::NONE)]);
        assert!(matches!(d.app.modal, Some(crate::dialogs::Modal::Alert(_))));
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn script_alerts_fire_for_new_bars_only() {
        use opentern_engine::alerts::{Alert, Condition, Freq};
        let mut d = Driver::new("script-alerts");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("ping.pine"),
            "//@version=5\nindicator(\"Ping\")\nalert(\"bar \" + str.tostring(bar_index))\nplot(close)\n",
        )
        .unwrap();
        d.app.add_script("ping.pine");
        d.wait(|a| a.chart.studies.iter().any(|s| s.meta().id == "pine:ping.pine"));
        let uid = d
            .app
            .chart
            .studies
            .iter()
            .find(|s| s.meta().id == "pine:ping.pine")
            .unwrap()
            .uid;
        d.app.save_alert(Alert {
            symbol: d.app.chart.symbol.id.clone(),
            // On the chart's interval, as the alert dialog makes it.
            tf: d.app.chart.tf.label(),
            condition: Condition::Script {
                uid,
                study: "Ping".into(),
                title: None,
            },
            freq: Freq::OncePerBar,
            ..Alert::default()
        });
        for _ in 0..3 {
            d.frame(vec![]);
        }
        let before = d.app.alerts.log.len();
        assert_eq!(before, 0, "history doesn't fire");
        // A new bar arrives.
        let mut b = *d.app.chart.bars.last().unwrap();
        b.time += d.app.chart.tf.millis().unwrap();
        let id = d.app.chart.id;
        d.app.chart.apply(opentern_data::Event::Tick { chart: id, bar: b });
        for _ in 0..3 {
            d.frame(vec![]);
        }
        assert!(
            d.app.alerts.log.iter().any(|f| f.message.starts_with("bar ")),
            "{:?}",
            d.app.alerts.log
        );
        assert_eq!(d.app.panics, 0);
    }

    /// Random clicks, drags, keys and scrolls for a while: the app must
    /// never panic (the crash shield counts any that happen).
    #[test]
    fn monkey() {
        let mut d = Driver::new("monkey");
        // With the popups' motion, as in the app.
        crate::popups::enable(&d.ctx);
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let frames: usize = std::env::var("MONKEY_FRAMES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(600);
        let tools = [
            Tool::TrendLine,
            Tool::Rectangle,
            Tool::FibRetracement,
            Tool::ParallelChannel,
            Tool::Brush,
            Tool::Cross,
        ];
        for _ in 0..frames {
            let p = pos2((rnd() % 1400) as f32, (rnd() % 900) as f32);
            match rnd() % 10 {
                0..=2 => d.click(p),
                3 => d.drag(p, p + vec2((rnd() % 200) as f32 - 100.0, (rnd() % 200) as f32 - 100.0)),
                4 => d.scroll(p, (rnd() % 80) as f32 - 40.0),
                5 => d.pick(tools[(rnd() % tools.len() as u64) as usize]),
                6 => {
                    let keys = [
                        Key::Escape,
                        Key::Delete,
                        Key::ArrowLeft,
                        Key::ArrowRight,
                        Key::Z,
                        Key::Enter,
                    ];
                    d.key(keys[(rnd() % keys.len() as u64) as usize], Modifiers::NONE);
                }
                7 => d.frame(vec![Event::Text("b".into())]),
                _ => d.move_to(p),
            }
        }
        assert_eq!(d.app.panics, 0, "the app panicked during random input");
    }
}

#[cfg(test)]
mod formula_tests {
    use super::*;

    /// Keys that land in one frame (a slow one) all reach the dialog the
    /// first opens, and none acts on the chart behind it (issue #79).
    #[test]
    fn keys_in_one_frame_go_to_the_dialog_they_open() {
        let mut d = Driver::new("same-frame-keys");
        let key = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let right = d.app.chart.view.right;
        d.frame(vec![
            key(Key::A),
            Event::Text("a".into()),
            key(Key::A),
            Event::Text("a".into()),
            key(Key::ArrowLeft),
            key(Key::P),
            Event::Text("p".into()),
            key(Key::L),
            Event::Text("l".into()),
        ]);
        assert!(
            matches!(&d.app.modal, Some(crate::dialogs::Modal::Symbol(s)) if s.query == "AAPL"),
            "every letter typed"
        );
        assert_eq!(d.app.chart.view.right, right, "the arrow key stays with the dialog");
        d.key(Key::Escape, Modifiers::NONE);
        d.frame(vec![Event::Text("1".into()), Event::Text("5".into())]);
        assert!(matches!(&d.app.modal, Some(crate::dialogs::Modal::Interval(s)) if s == "15"));
        assert_eq!(d.app.panics, 0);
    }

    /// Shift F's own "F" isn't typing (PR #97), but letters typed after it,
    /// or after a shortcut that types nothing (F2), still are.
    #[test]
    fn a_shift_shortcut_keeps_its_letter() {
        use crate::keys::{Action, Chord};
        let mut d = Driver::new("shift-shortcut-letter");
        let key = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        d.frame(vec![key(Key::F, Modifiers::SHIFT), Event::Text("F".into())]);
        d.frame(vec![]);
        assert!(d.app.modal.is_none(), "Shift F opened a dialog");

        d.frame(vec![
            key(Key::F, Modifiers::SHIFT),
            Event::Text("F".into()),
            key(Key::A, Modifiers::NONE),
            Event::Text("a".into()),
        ]);
        assert!(matches!(&d.app.modal, Some(crate::dialogs::Modal::Symbol(s)) if s.query == "A"));
        d.key(Key::Escape, Modifiers::NONE);

        d.app
            .keys
            .set(Action::ResetView, Some(Chord::new(Key::F2, Modifiers::NONE)));
        d.frame(vec![
            key(Key::F2, Modifiers::NONE),
            key(Key::B, Modifiers::NONE),
            Event::Text("b".into()),
        ]);
        assert!(matches!(&d.app.modal, Some(crate::dialogs::Modal::Symbol(s)) if s.query == "B"));
        assert_eq!(d.app.panics, 0);
    }

    /// Typing a formula and pressing Enter at once opens the formula, not a
    /// symbol left over from before the search answered.
    #[test]
    fn typing_a_formula_and_enter_opens_it() {
        let mut d = Driver::new("formula");
        for ch in "btcusdt/ethusdt".chars() {
            d.frame(vec![Event::Text(ch.to_string())]);
        }
        d.key(Key::Enter, Modifiers::NONE);
        d.wait(|a| a.chart.symbol.id == "BINANCE:BTCUSDT/BINANCE:ETHUSDT" && !a.chart.bars.is_empty());
    }

    /// Mid-formula, Enter finishes the last term from the matches; Enter
    /// again opens the formula.
    #[test]
    fn formula_terms_complete_from_the_list() {
        let mut d = Driver::new("formula-complete");
        for ch in "btcusdt/eth".chars() {
            d.frame(vec![Event::Text(ch.to_string())]);
        }
        d.key(Key::Enter, Modifiers::NONE);
        d.wait(|a| matches!(&a.modal, Some(crate::dialogs::Modal::Symbol(s)) if s.query == "BTCUSDT/BINANCE:ETHUSDT"));
        d.key(Key::Enter, Modifiers::NONE);
        d.wait(|a| a.chart.symbol.id == "BINANCE:BTCUSDT/BINANCE:ETHUSDT" && !a.chart.bars.is_empty());
    }

    /// Enter pressed before the last term's matches are back waits for
    /// them, instead of opening the formula as typed (a slow network or a
    /// fast typist).
    #[test]
    fn an_early_enter_waits_for_the_terms_matches() {
        use crate::dialogs::Modal;
        let mut d = Driver::new("formula-early-enter");
        for ch in "btcusdt/eth".chars() {
            d.frame(vec![Event::Text(ch.to_string())]);
        }
        d.wait(|a| matches!(&a.modal, Some(Modal::Symbol(s)) if s.got == s.seq && !s.results.is_empty()));
        // Mark the list as an older query's (still on screen), as if this
        // query's matches hadn't arrived yet.
        let Some(Modal::Symbol(s)) = &mut d.app.modal else {
            unreachable!()
        };
        s.got = s.seq - 1;
        s.quick = s.seq - 1;
        d.key(Key::Enter, Modifiers::NONE);
        for _ in 0..5 {
            d.frame(vec![]);
        }
        let Some(Modal::Symbol(s)) = &mut d.app.modal else {
            panic!("Enter opened something before the matches came back");
        };
        assert_eq!(s.query, "BTCUSDT/ETH", "Enter took an older query's results");
        // They arrive: the waiting Enter completes the term with the first.
        s.got = s.seq;
        d.wait(|a| matches!(&a.modal, Some(Modal::Symbol(s)) if s.query == "BTCUSDT/BINANCE:ETHUSDT"));
    }

    /// Enter never waits long for the network's matches: once this query's
    /// quick results show and none has the ticker typed, it takes the
    /// highlighted row after `ENTER_WAIT`
    /// (a slow or blocked service held it until a click, Nov 2026).
    #[test]
    fn enter_opens_the_highlighted_row_when_the_network_is_slow() {
        use crate::dialogs::Modal;
        let mut d = Driver::new("search-slow-enter");
        for ch in "eth".chars() {
            d.frame(vec![Event::Text(ch.to_string())]);
        }
        d.wait(|a| matches!(&a.modal, Some(Modal::Symbol(s)) if s.got == s.seq && !s.results.is_empty()));
        // The network part of this query hasn't answered yet.
        let Some(Modal::Symbol(s)) = &mut d.app.modal else {
            unreachable!()
        };
        s.got = s.seq - 1;
        let first = top_row(&d.app, "ETH").id;
        d.key(Key::Enter, Modifiers::NONE);
        for _ in 0..10 {
            d.frame(vec![]);
        }
        assert!(
            matches!(&d.app.modal, Some(Modal::Symbol(_))),
            "Enter didn't wait at all"
        );
        for _ in 0..180 {
            d.frame(vec![]);
        }
        assert!(d.app.modal.is_none(), "Enter still waiting after three seconds");
        assert_eq!(d.app.chart.symbol.id, first);
    }

    /// The ticker typed opens on Enter at once, while the network is still
    /// out, and never a near match it might suggest (the maintainer, Dec
    /// 2026: "ANT" waited a second, then opened ANTHEM).
    #[test]
    fn enter_opens_the_ticker_typed_at_once() {
        use crate::dialogs::Modal;
        let mut d = Driver::new("search-exact-enter");
        for ch in "ethusdt".chars() {
            d.frame(vec![Event::Text(ch.to_string())]);
        }
        d.wait(|a| matches!(&a.modal, Some(Modal::Symbol(s)) if s.quick == s.seq && !s.results.is_empty()));
        let Some(Modal::Symbol(s)) = &mut d.app.modal else {
            unreachable!()
        };
        // The network part hasn't answered, and a near match leads the list.
        s.got = s.seq - 1;
        let near = opentern_core::Symbol {
            description: "Ethusdt Holdings".into(),
            ..opentern_core::Symbol::bare("NYSE:ETHUSDTX")
        };
        s.results.insert(0, near);
        d.key(Key::Enter, Modifiers::NONE);
        d.frame(vec![]);
        assert!(d.app.modal.is_none(), "Enter waited");
        assert_eq!(d.app.chart.symbol.ticker(), "ETHUSDT");
    }

    /// The search's highlighted row for `query` (upper case): its results
    /// with an exact ticker first, then the watchlist's matches (as the
    /// dialog lifts them).
    fn top_row(app: &crate::app::App, query: &str) -> opentern_core::Symbol {
        let Some(crate::dialogs::Modal::Symbol(s)) = &app.modal else {
            unreachable!()
        };
        let rank = |x: &opentern_core::Symbol| {
            let t = x.ticker().to_uppercase();
            if t == query {
                0
            } else if app.watching(&x.id) && (t.starts_with(query) || x.description.to_uppercase().starts_with(query)) {
                1
            } else {
                2
            }
        };
        s.results.iter().min_by_key(|x| rank(x)).cloned().expect("results")
    }

    /// Search rows carry a price, Shift+Enter stars the highlighted row
    /// into the watchlist (and out again) without closing, and Tab steps
    /// through the kinds.
    #[test]
    fn search_rows_have_prices_stars_and_tabs() {
        use crate::dialogs::Modal;
        let mut d = Driver::new("search-extras");
        for ch in "sol".chars() {
            d.frame(vec![Event::Text(ch.to_string())]);
        }
        d.wait(|a| matches!(&a.modal, Some(Modal::Symbol(s)) if s.got == s.seq && !s.results.is_empty()));
        let first = top_row(&d.app, "SOL");
        d.wait(|a| {
            a.quotes.contains_key(&first.id)
                || matches!(&a.modal, Some(Modal::Symbol(s)) if s.peek.contains_key(&first.id))
        });
        // (The starter list may already have it.)
        let was = d.app.watching(&first.id);
        d.key(Key::Enter, Modifiers::SHIFT);
        d.frame(vec![]);
        assert_eq!(d.app.watching(&first.id), !was, "Shift+Enter didn't star it");
        assert!(
            matches!(&d.app.modal, Some(Modal::Symbol(_))),
            "starring closed the search"
        );
        d.key(Key::Enter, Modifiers::SHIFT);
        d.frame(vec![]);
        assert_eq!(d.app.watching(&first.id), was, "Shift+Enter again didn't undo it");
        d.key(Key::Tab, Modifiers::NONE);
        d.frame(vec![]);
        let filter = |d: &Driver| match &d.app.modal {
            Some(Modal::Symbol(s)) => s.filter.kind,
            _ => panic!("search closed"),
        };
        assert_eq!(filter(&d), Some(opentern_core::AssetKind::Crypto));
        d.key(Key::Tab, Modifiers::SHIFT);
        d.key(Key::Tab, Modifiers::SHIFT);
        d.frame(vec![]);
        assert_eq!(filter(&d), Some(opentern_core::AssetKind::Commodity));
    }

    /// A search row's columns (ticker, name, price, change, kind) never
    /// overlap, long names included.
    #[test]
    fn search_row_columns_never_overlap() {
        use crate::dialogs::Modal;
        let mut d = Driver::new("search-columns");
        for ch in "e".chars() {
            d.frame(vec![Event::Text(ch.to_string())]);
        }
        d.wait(|a| matches!(&a.modal, Some(Modal::Symbol(s)) if s.got == s.seq && s.results.len() > 3 && s.results.iter().take(5).all(|r| a.quotes.contains_key(&r.id) || s.peek.contains_key(&r.id))));
        for _ in 0..20 {
            d.frame(vec![]);
        }
        let texts = d.labelled_rects();
        // The result list's texts: those clipped like a row's kind tag.
        let list = texts
            .iter()
            .find(|(t, ..)| t.contains("  ·  "))
            .expect("no result rows")
            .2;
        let rows: Vec<&(String, Rect, Rect)> = texts
            .iter()
            .filter(|(t, r, c)| *c == list && !t.trim().is_empty() && r.height() < 30.0)
            .collect();
        let pct = rows.iter().filter(|(t, ..)| t.ends_with('%')).count();
        assert!(pct >= 3, "no day changes painted: {rows:?}");
        // Texts on one row (same centre line) mustn't overlap.
        for (i, a) in rows.iter().enumerate() {
            for b in &rows[i + 1..] {
                let same_line = (a.1.center().y - b.1.center().y).abs() < 2.0;
                if same_line && a.1.shrink2(vec2(0.5, 0.0)).intersects(b.1.shrink2(vec2(0.5, 0.0))) {
                    panic!("{:?} overlaps {:?}", a, b);
                }
            }
        }
    }

    /// Search's filter narrows what comes back (the worker filters before
    /// it cuts the list short), is kept for the next search, and drops an
    /// exchange that doesn't go with a new kind.
    #[test]
    fn the_search_filter_narrows_and_is_kept() {
        use crate::dialogs::{Modal, SymbolSearch};
        use opentern_core::{AssetKind, SearchFilter};
        let mut d = Driver::new("search-filter");
        d.app.modal = Some(Modal::Symbol(SymbolSearch::new("A")));
        d.frame(vec![]);
        let nasdaq = SearchFilter {
            kind: Some(AssetKind::Stock),
            exchanges: vec!["NASDAQ".into()],
            perp: None,
        };
        if let Some(Modal::Symbol(s)) = &mut d.app.modal {
            s.filter = nasdaq.clone();
        }
        d.frame(vec![]);
        d.wait(|a| matches!(&a.modal, Some(Modal::Symbol(s)) if s.got == s.seq && !s.results.is_empty()));
        let Some(Modal::Symbol(s)) = &d.app.modal else {
            unreachable!()
        };
        assert!(
            s.results.iter().all(|r| nasdaq.admits(r)),
            "{:?}",
            s.results.iter().map(|r| &r.id).collect::<Vec<_>>()
        );
        assert_eq!(d.app.search_filter(), nasdaq, "the filter wasn't kept");
        // The next search starts with it.
        d.app.modal = Some(Modal::Symbol(SymbolSearch::new("")));
        d.frame(vec![]);
        let filter = |d: &Driver| match &d.app.modal {
            Some(Modal::Symbol(s)) => s.filter.clone(),
            _ => panic!("search closed"),
        };
        assert_eq!(filter(&d), nasdaq);
        // Tab to Funds keeps NASDAQ; back past Stocks to Crypto drops it.
        d.key(Key::Tab, Modifiers::NONE);
        d.frame(vec![]);
        assert_eq!(filter(&d).kind, Some(AssetKind::Fund));
        assert_eq!(filter(&d).exchanges, ["NASDAQ"]);
        d.key(Key::Tab, Modifiers::SHIFT);
        d.frame(vec![]);
        d.key(Key::Tab, Modifiers::SHIFT);
        d.frame(vec![]);
        assert_eq!(filter(&d).kind, Some(AssetKind::Crypto));
        assert!(filter(&d).exchanges.is_empty(), "NASDAQ lists no coins");
        assert_eq!(d.app.search_filter(), filter(&d));
    }

    /// Picked exchanges show as tags under the tabs; a tag's × shows the
    /// pointing hand and takes off that exchange alone.
    #[test]
    fn a_tags_x_takes_off_its_exchange() {
        use crate::dialogs::{Modal, SymbolSearch};
        let mut d = Driver::new("search-tags");
        d.app.set_search_filter(&opentern_core::SearchFilter {
            exchanges: vec!["BINANCE".into(), "BYBIT".into()],
            ..Default::default()
        });
        d.app.modal = Some(Modal::Symbol(SymbolSearch::new("")));
        for _ in 0..5 {
            d.frame(vec![]);
        }
        let texts = d.labelled_rects();
        let tag = texts
            .iter()
            .find(|(t, ..)| t == "Binance")
            .unwrap_or_else(|| panic!("no Binance tag: {texts:?}"))
            .1;
        // The × sits 30 px right of the name (10 px pad, 40 px of room).
        let x = pos2(tag.right() + 16.0, tag.center().y);
        d.move_to(x);
        d.frame(vec![]);
        assert_eq!(d.cursor, egui::CursorIcon::PointingHand, "no hand over the ×");
        d.click(x);
        assert_eq!(d.app.search_filter().exchanges, ["BYBIT"]);
    }

    /// The first term completes too: with the cursor back in it, Enter
    /// replaces it with the match and keeps the rest.
    #[test]
    fn the_first_formula_term_completes_too() {
        let mut d = Driver::new("formula-first");
        for ch in "eth/btcusdt".chars() {
            d.frame(vec![Event::Text(ch.to_string())]);
        }
        d.key(Key::Home, Modifiers::NONE);
        for _ in 0..20 {
            d.frame(vec![]);
            std::thread::sleep(Duration::from_millis(10));
        }
        d.key(Key::Enter, Modifiers::NONE);
        d.wait(|a| matches!(&a.modal, Some(crate::dialogs::Modal::Symbol(s)) if s.query == "BINANCE:ETHUSDT/BTCUSDT"));
    }

    #[test]
    fn compare_modes_move_between_scale_and_pane() {
        use crate::chart::CompareMode as M;
        let mut d = Driver::new("compare-modes");
        let eth = opentern_core::starter_watchlist().remove(1);
        d.app.add_compare(eth, M::Scale);
        d.wait(|a| a.chart.compares.first().is_some_and(|c| !c.bars.is_empty()));
        assert!(!d.app.chart.percent, "own scale leaves the main scale alone");
        let panes = d.app.chart.panes.len();
        d.app.chart.set_compare_mode(0, M::Pane);
        assert_eq!(d.app.chart.panes.len(), panes + 1);
        d.frame(vec![]);
        d.app.chart.set_compare_mode(0, M::Percent);
        assert_eq!(d.app.chart.panes.len(), panes);
        assert!(d.app.chart.percent);
        d.app.remove_compare(0);
        assert!(!d.app.chart.percent);
    }

    #[test]
    fn shift_drag_measures_and_a_click_clears() {
        let mut d = Driver::new("measure");
        let (a, b) = (d.at(0.3, 0.6), d.at(0.6, 0.3));
        d.frame(vec![Event::ModifiersChanged(Modifiers::SHIFT)]);
        d.drag(a, b);
        d.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        let m = d.app.chart_ui.draw.measure().expect("a measure");
        assert!(m.done && m.b.p > m.a.p);
        assert!(d.app.chart.drawings.is_empty(), "a measure isn't a drawing");
        d.click(d.at(0.5, 0.5));
        assert!(d.app.chart_ui.draw.measure().is_none());
    }

    /// With "Stay in drawing mode" on, Measure stays in hand (issue #163):
    /// the next click or drag starts afresh, a right-click puts it away.
    #[test]
    fn measure_stays_in_drawing_mode_until_a_right_click() {
        let mut d = Driver::new("measure-stays");
        d.pick(Tool::Measure);
        d.drag(d.at(0.3, 0.6), d.at(0.6, 0.3));
        assert_eq!(d.app.layout.tool, Tool::Measure);
        let first = d.app.chart_ui.draw.measure().expect("a measure");
        assert!(first.done);
        // One click starts the next, a second one ends it.
        d.click(d.at(0.4, 0.4));
        let next = d.app.chart_ui.draw.measure().expect("a new measure");
        assert!(!next.done && next.a.t != first.a.t);
        d.click(d.at(0.7, 0.6));
        assert!(d.app.chart_ui.draw.measure().is_some_and(|m| m.done));
        // So does a drag.
        d.drag(d.at(0.2, 0.3), d.at(0.5, 0.5));
        let last = d.app.chart_ui.draw.measure().expect("another");
        assert!(last.done && last.a.t < next.a.t);
        d.right_click(d.at(0.5, 0.5));
        d.frame(vec![]);
        assert_eq!(d.app.layout.tool, Tool::Cross);
        assert!(d.app.chart_ui.draw.measure().is_none());
        assert!(d.app.chart_menu.is_none(), "no menu on the way out");
        d.right_click(d.at(0.5, 0.5));
        assert!(d.app.chart_menu.is_some(), "the cross has its menu");
    }

    /// With it off, Measure is one go (issue #63): a measure by drag or by two
    /// clicks hands back to the cross and stays until the next click. Neither
    /// it nor Zoom takes the cross's place on the toolbar, and a tool from a
    /// group's list (Date and price range) lights that group's button.
    #[test]
    fn measure_is_one_go_and_keeps_the_cross_in_place() {
        let mut d = Driver::new("measure-tool");
        d.app.back_to_cursor = true;
        for two_clicks in [false, true] {
            d.app.pick_tool(Tool::Measure);
            let (a, b) = (d.at(0.3, 0.6), d.at(0.6, 0.3));
            if two_clicks {
                d.click(a);
                d.click(b);
            } else {
                d.drag(a, b);
            }
            assert_eq!(d.app.layout.tool, Tool::Cross, "back to the cross");
            let m = d.app.chart_ui.draw.measure().expect("the measure stays");
            assert!(m.done && m.b.p > m.a.p);
            d.click(d.at(0.5, 0.5));
            assert!(d.app.chart_ui.draw.measure().is_none(), "the next click clears it");
            assert_eq!(d.app.layout.tool, Tool::Cross);
        }
        d.app.pick_tool(Tool::Zoom);
        assert_eq!(d.app.layout.tool, Tool::Zoom);
        use crate::chart::draw::Group;
        assert!(
            d.app.layout.group_tools.iter().all(|(g, t)| g.tools().contains(t)),
            "{:?}",
            d.app.layout.group_tools
        );
        // A layout saved with the old mix-up shows the cross again.
        d.app.layout.group_tools = vec![(Group::Cursors, Tool::Measure)];
        assert_eq!(d.app.group_tool(Group::Cursors), Tool::Cross);
        d.app.pick_tool(Tool::DatePriceRange);
        assert_eq!(Tool::DatePriceRange.group(), Some(Group::Forecast));
        assert_eq!(Tool::Measure.group(), None);
    }

    #[test]
    fn dragging_the_bottom_panel_up_leaves_the_chart_room() {
        let mut d = Driver::new("panel-drag");
        d.app.layout.tab = Some(crate::shell::Tab::Screener);
        for _ in 0..40 {
            d.frame(vec![]);
        }
        let top = 900.0 - crate::shell::GAP - crate::shell::STRIP_H - d.app.layout.panel_h;
        d.drag(pos2(700.0, top), pos2(700.0, 2.0));
        for _ in 0..5 {
            d.frame(vec![]);
        }
        let r = d.app.chart_ui.main_rect;
        assert!(r.height() > 100.0, "chart squeezed to {r:?}");
        assert!(d.app.layout.panel_h > 400.0, "the drag did nothing");
    }

    #[test]
    fn a_python_file_anywhere_in_scripts_brings_the_notice_once() {
        use crate::dialogs::Modal;
        let mut d = Driver::new("python-notice");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(dir.join("ideas/deep")).unwrap();
        std::fs::write(dir.join("rsi.pine"), "//@version=6\nindicator(\"x\")\nplot(close)\n").unwrap();
        // Headless runs skip it; start it as a real launch would, with the
        // per-machine flag in the test's folder.
        let flag = d.dir.join("config/python-notice-shown");
        d.app.python_notice = Some(crate::pywatch::PyWatch::start(dir.clone(), flag.clone(), &d.ctx));
        d.frame(vec![]);
        assert!(d.app.modal.is_none());
        // A nested folder counts; the watcher says so without a rescan.
        std::fs::write(dir.join("ideas/deep/mine.py"), "").unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while d.app.modal.is_none() && std::time::Instant::now() < deadline {
            d.frame(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(matches!(d.app.modal, Some(Modal::PythonNotice)));
        assert!(flag.exists());
        assert!(d.app.python_notice.is_none());
        let ok = d.text_rect("Got it").expect("Got it button");
        d.click(ok.center());
        assert!(d.app.modal.is_none());
        // A .py already there at start counts at once.
        let again = crate::pywatch::PyWatch::start(dir, flag.clone(), &d.ctx);
        assert!(again.found());
        // A folder moved in whole: the event names the folder, not the file.
        let fresh = d.dir.join("other-scripts");
        let w = crate::pywatch::PyWatch::start(fresh.clone(), flag, &d.ctx);
        assert!(!w.found());
        let outside = d.dir.join("outside/pack");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("x.py"), "").unwrap();
        std::fs::rename(&outside, fresh.join("pack")).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !w.found() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(w.found());
    }

    /// Settings → Chart → Up/down colours, at the smallest window, in a
    /// dark and a light theme: red up flips the app's direction colours and
    /// every candle colour at once, leaves status colours alone, and is saved.
    #[test]
    fn red_up_flips_the_app_and_the_chart() {
        for (name, theme) in [("red-up-dark", "Tern Dark"), ("red-up-light", "Tern Light")] {
            let mut d = Driver::new(name);
            d.screen = vec2(1000.0, 640.0);
            d.app.set_theme(&d.ctx, theme);
            for _ in 0..30 {
                d.frame(vec![]);
            }
            let base = d.app.t();
            assert_eq!((base.up(), base.down()), (base.pos, base.neg));
            let style = |d: &Driver| {
                let s = &d.app.chart.style;
                [
                    s.up_body,
                    s.down_body,
                    s.up_border,
                    s.down_border,
                    s.up_wick,
                    s.down_wick,
                ]
            };
            let green = style(&d);
            let rgba = crate::chart::style::rgba;
            let (up, down) = (rgba(base.pos), rgba(base.neg));
            assert_eq!(green, [up, down, up, down, up, down]);

            d.app.open_settings(crate::settings::Cat::General);
            assert!(!d.texts().iter().any(|text| text == "Up/down colours"));
            d.app.open_settings(crate::settings::Cat::Chart);
            // The panels beside it slide away first.
            for _ in 0..60 {
                d.frame(vec![]);
            }
            let mut option = None;
            for _ in 0..30 {
                option = d
                    .labelled_rects()
                    .into_iter()
                    .find(|(text, r, clip)| text == "Red up, green down" && clip.contains_rect(*r));
                if option.is_some() {
                    break;
                }
                d.scroll(pos2(600.0, 450.0), -15.0);
            }
            let (_, r, _) = option.expect("the option fits the smallest window");
            let labels = d.labelled_rects();
            let (_, green_up, _) = labels
                .iter()
                .find(|(text, r, clip)| text == "Green up, red down" && clip.contains_rect(*r))
                .expect("both options fit");
            assert!(
                r.top() >= green_up.bottom() && (r.left() - green_up.left()).abs() < 1.0,
                "the options sit one under the other"
            );
            let row = |name| {
                labels
                    .iter()
                    .find(|(text, _, _)| text == name)
                    .map(|(_, r, _)| *r)
                    .unwrap_or_else(|| panic!("missing {name}"))
            };
            let previous = row("Color bars based on previous close");
            let direction = row("Up/down colours");
            let body = row("Body");
            assert!(previous.bottom() <= direction.top() && direction.bottom() <= body.top());
            d.click(r.center());
            d.frame(vec![]);
            assert!(d.app.store.settings().red_up);
            let now = d.app.t();
            assert_eq!((now.up(), now.down()), (base.neg, base.pos));
            assert_eq!((now.pos, now.neg, now.warn), (base.pos, base.neg, base.warn));
            assert_eq!(crate::strategy::tone(&now, 1.0), base.neg);
            let flipped = [green[1], green[0], green[3], green[2], green[5], green[4]];
            let look = d.app.app_chart_look().unwrap_or_default();
            assert_eq!(
                [
                    look.up_body,
                    look.down_body,
                    look.up_border,
                    look.down_border,
                    look.up_wick,
                    look.down_wick,
                ],
                flipped,
                "the page's candle colours flip at once"
            );
            let labels = d.labelled_rects();
            let painted = d.filled_rects();
            for (label, up, down) in [("Body", 0, 1), ("Borders", 2, 3), ("Wick", 4, 5)] {
                let y = labels
                    .iter()
                    .find(|(text, _, _)| text == label)
                    .map(|(_, r, _)| r.center().y)
                    .unwrap();
                let mut colours: Vec<_> = painted
                    .iter()
                    .filter(|(r, _)| r.size() == vec2(22.0, 22.0) && (r.center().y - y).abs() < 1.0)
                    .map(|(_, c)| *c)
                    .collect();
                colours.sort_by_key(|c| c.to_srgba_unmultiplied());
                assert_eq!(colours.len(), 2, "{label} colour buttons");
                let expected = [
                    crate::chart::style::c32(flipped[up]),
                    crate::chart::style::c32(flipped[down]),
                ];
                assert!(
                    colours.contains(&expected[0]) && colours.contains(&expected[1]),
                    "{label} paints the new colours"
                );
            }

            // The chart keeps them once it's drawn again.
            d.app.settings = None;
            for _ in 0..5 {
                d.frame(vec![]);
            }
            assert_eq!(style(&d), flipped);

            let reopened = opentern_core::Store::open(&d.dir).unwrap();
            assert!(reopened.settings().red_up);
            assert_eq!(reopened.settings().theme, theme);
        }
    }

    #[test]
    fn settings_shows_over_a_maximized_bottom_panel() {
        let mut d = Driver::new("settings-over-max");
        d.app.layout.tab = Some(crate::shell::Tab::Screener);
        d.app.size_panel(crate::claude::control::PanelSize::Max);
        d.frame(vec![]);
        assert!(d.texts().iter().any(|t| t == "Screener"));
        d.app.open_settings(crate::settings::Cat::General);
        d.frame(vec![]);
        let texts = d.texts();
        // The page's own controls show, and the panel's tabs don't.
        assert!(texts.iter().any(|t| t == "Folders"), "{texts:?}");
        assert!(!texts.iter().any(|t| t == "Screener"), "{texts:?}");
        d.app.settings = None;
        d.frame(vec![]);
        assert!(d.app.panel_whole());
        assert!(d.texts().iter().any(|t| t == "Screener"));
    }

    #[test]
    fn paper_accounts_are_made_and_set_up_in_their_dialog() {
        use crate::dialogs::Modal;
        let mut d = Driver::new("paper-settings");
        d.app.layout.tab = Some(crate::shell::Tab::Paper);
        d.app.open_paper_account(true);
        if let Some(Modal::PaperAccount(f)) = &mut d.app.modal {
            assert_eq!(f.name, "Paper account 2");
            f.capital = 25_000.0;
            f.commission = 0.1;
        } else {
            panic!("no dialog");
        }
        d.frame(vec![]);
        let create = d.text_rect("Create").expect("Create button");
        d.click(create.center());
        assert!(d.app.modal.is_none());
        let a = &d.app.paper.account;
        assert_eq!(a.name, "Paper account 2");
        assert_eq!((a.initial, a.balance, a.commission_pct), (25_000.0, 25_000.0, 0.1));
        assert_eq!(d.app.paper.others.len(), 1);

        // Editing the one in use: a profit made stays when the capital moves.
        d.app.paper.account.balance += 500.0;
        d.app.open_paper_account(false);
        if let Some(Modal::PaperAccount(f)) = &mut d.app.modal {
            assert!(!f.new);
            f.name = "Swing".into();
            f.capital = 40_000.0;
        }
        d.frame(vec![]);
        let save = d.text_rect("Save").expect("Save button");
        d.click(save.center());
        let a = &d.app.paper.account;
        assert_eq!((a.name.as_str(), a.initial, a.balance), ("Swing", 40_000.0, 40_500.0));

        // A name another account has is refused.
        let other = d.app.paper.others[0].name.clone();
        d.app.open_paper_account(true);
        if let Some(Modal::PaperAccount(f)) = &mut d.app.modal {
            f.name = other;
        }
        assert!(
            d.texts()
                .iter()
                .any(|t| t == "There's already an account with this name.")
        );
        let create = d.text_rect("Create").unwrap();
        d.click(create.center());
        assert_eq!(d.app.paper.others.len(), 1);
    }

    #[test]
    fn a_delisted_pair_moves_to_where_it_still_trades() {
        let mut d = Driver::new("delisted");
        let pair = |id: &str, desc: &str| opentern_core::Symbol {
            id: id.into(),
            description: desc.into(),
            kind: opentern_core::AssetKind::Crypto,
            currency: "USD".into(),
            tick_size: 0.01,
            min_qty: 0.0,
            timezone: "UTC".into(),
        };
        let (from, to) = (
            pair("BINANCE:XMRUSDT", "XMR / USDT"),
            pair("KRAKEN:XMRUSD", "XMR / USD"),
        );
        let k = d.app.active_list;
        d.app.watchlists[k]
            .items
            .push(crate::watchlists::Item::Symbol(from.clone()));
        d.app.chart.symbol = from.clone();
        let alert = opentern_engine::alerts::Alert {
            symbol: from.id.clone(),
            sym: Some(from.clone()),
            ..Default::default()
        };
        let _ = d.app.alerts.save(&mut d.app.store, alert);
        let notes = d.app.notes.list.len();
        d.app.pair_replaced(from.clone(), to.clone());
        // Twice (the chart and the quotes both find it): one notification.
        d.app.pair_replaced(from.clone(), to.clone());
        let ids: Vec<String> = d.app.watchlist().iter().map(|s| s.id.clone()).collect();
        assert!(ids.contains(&to.id) && !ids.contains(&from.id), "{ids:?}");
        assert_eq!(d.app.chart.symbol.id, to.id);
        assert!(d.app.alerts.list.iter().all(|(a, _)| a.symbol != from.id));
        assert!(d.app.alerts.list.iter().any(|(a, _)| a.symbol == to.id));
        assert_eq!(d.app.notes.list.len(), notes + 1);
        assert_eq!(d.app.notes.list[0].title, "Binance no longer trades XMR / USDT");
        assert_eq!(d.app.notes.list[0].body, "Showing Kraken's XMR / USD instead.");
    }

    #[test]
    fn watchlist_changes_line_up_under_their_heading() {
        let mut d = Driver::new("watch-columns");
        // Long enough to scroll (the rows then sit narrower than the header).
        let more: Vec<_> = opentern_core::commodities()
            .into_iter()
            .map(crate::watchlists::Item::Symbol)
            .collect();
        let k = d.app.active_list;
        d.app.watchlists[k].items.extend(more);
        d.wait(|a| a.quotes.len() >= 3);
        d.frame(vec![]);
        let all = d.all_texts();
        let head = |name: &str| all.iter().find(|(t, _)| t == name).map(|x| x.1).expect(name);
        let (chg, last) = (head("Chg%"), head("Last"));
        // Rows: a price, then its change, on one line.
        let mut rows = 0;
        for (t, r) in &all {
            if !(t.ends_with('%') && (t.starts_with('+') || t.starts_with('-'))) || r.left() < last.left() - 60.0 {
                continue;
            }
            assert!(
                (r.right() - chg.right()).abs() < 1.0,
                "{t} ends at {} not {}",
                r.right(),
                chg.right()
            );
            let price = all
                .iter()
                .filter(|(_, p)| (p.center().y - r.center().y).abs() < 2.0 && p.right() < r.left())
                .map(|x| x.1)
                .max_by(|a, b| a.right().total_cmp(&b.right()))
                .expect("a price beside it");
            assert!((price.right() - last.right()).abs() < 1.0);
            assert!(
                r.left() - price.right() >= 12.0,
                "{t}: gap {}",
                r.left() - price.right()
            );
            rows += 1;
        }
        assert!(rows >= 3, "{rows}");
    }

    #[test]
    fn symbol_search_shows_recent_picks_in_each_tab() {
        use crate::dialogs::{Modal, SymbolSearch};
        let mut d = Driver::new("search-recents");
        let starter = opentern_core::starter_watchlist();
        let find = |id: &str| starter.iter().find(|s| s.id.ends_with(id)).unwrap().clone();
        // Nothing picked yet: the starter list.
        d.app.modal = Some(Modal::Symbol(SymbolSearch::new("")));
        d.frame(vec![]);
        let texts = d.texts();
        assert!(
            texts[texts.iter().position(|t| t == "Symbol search").unwrap()..]
                .iter()
                .any(|t| t == "SPY")
        );
        d.app.modal = None;
        d.app.remember_symbol(&find("RELIANCE"));
        d.app.remember_symbol(&find("ETHUSDT"));
        d.app.remember_symbol(&find("RELIANCE"));
        d.app.modal = Some(Modal::Symbol(SymbolSearch::new("")));
        d.frame(vec![]);
        let texts = d.texts();
        // Only the recent picks, newest first (the dialog paints last, over
        // the watchlist that lists them too).
        let rel = d.text_rect("RELIANCE").expect("RELIANCE");
        let eth = d.text_rect("ETHUSDT").expect("ETHUSDT");
        assert!(rel.top() < eth.top());
        let dialog = &texts[texts.iter().position(|t| t == "Symbol search").unwrap()..];
        assert!(!dialog.iter().any(|t| t == "SPY"), "{dialog:?}");
        // The Crypto tab: its recent pick only.
        let tab = d.text_rect("Crypto").unwrap();
        d.click(tab.center());
        // In the dialog: ETHUSDT listed, RELIANCE only in the watchlist
        // behind (to the right of the dialog's rows).
        let eth = d.text_rect("ETHUSDT").unwrap();
        let rels = d.text_rects("RELIANCE");
        assert!(
            rels.iter().all(|r| (r.left() - eth.left()).abs() > 50.0),
            "{rels:?} vs {eth:?}"
        );
        // Kept across restarts.
        let path = d.dir.clone();
        std::mem::forget(d);
        let mut d = Driver::open(path);
        assert_eq!(d.app.recent_symbols()[0].ticker(), "RELIANCE");
    }

    #[test]
    fn searching_watchlists_switches_by_name() {
        use crate::watchlists::Watchlist;
        let mut d = Driver::new("watch-search");
        for (k, name) in ["Swing", "Semis", "Scalps", "Dividends"].into_iter().enumerate() {
            d.app.watchlists.push(Watchlist {
                id: 100 + k as i64,
                name: name.into(),
                items: Vec::new(),
            });
        }
        d.frame(vec![]);
        // The title: the topmost "Watchlist" (the strip of lists has it too).
        let title = d
            .text_rects("Watchlist")
            .into_iter()
            .min_by(|a, b| a.top().total_cmp(&b.top()))
            .expect("watchlist title");
        let glass = d
            .text_rects(crate::icons::ph::MAGNIFYING_GLASS)
            .into_iter()
            .find(|r| (r.center().y - title.center().y).abs() < 6.0 && r.left() > title.right())
            .expect("search button");
        d.click(glass.center());
        d.frame(vec![Event::Text("semi".into())]);
        d.frame(vec![]);
        let texts = d.texts();
        assert!(texts.iter().any(|t| t == "Semis"), "{texts:?}");
        assert!(!texts.iter().any(|t| t == "Swing" || t == "Scalps"), "{texts:?}");
        d.key(Key::Enter, Modifiers::NONE);
        assert_eq!(d.app.watchlists[d.app.active_list].name, "Semis");
        // Picking closes the search: the strip of lists is back.
        assert!(d.text_rect("Semis").is_some());
        assert!(d.texts().iter().any(|t| t == "Dividends"));
    }

    /// Issue #46: a quote older than the live chart's last price (another
    /// feed's, arriving late) neither moves the chart nor fires its alert,
    /// and the watchlist shows the chart's price.
    #[test]
    fn a_late_quote_leaves_the_chart_and_its_alerts_alone() {
        use opentern_engine::alerts::{Alert, Condition, Freq, Op};
        let mut d = Driver::new("late-quote");
        let id = d.app.chart.symbol.id.clone();
        d.wait(|a| a.quotes.contains_key(&a.chart.symbol.id));
        // Demo charts and quotes are separate made-up paths; as live here.
        d.app.demo = false;
        let p = d.app.chart.last_price().unwrap();
        d.app.save_alert(Alert {
            symbol: id.clone(),
            condition: Condition::Price {
                op: Op::Crossing,
                value: p * 0.999,
            },
            freq: Freq::Once,
            ..Alert::default()
        });
        d.frame(vec![]);
        d.app.on_quote(id.clone(), p * 0.998, p);
        for _ in 0..3 {
            d.frame(vec![]);
        }
        assert_eq!(d.app.chart.last_price(), Some(p));
        assert_eq!(d.app.quotes[&id].0, p);
        assert!(d.app.alerts.log.is_empty(), "{:?}", d.app.alerts.log);
        assert!(d.app.alerts.list[0].0.active);
    }

    /// A replay shows the past: price alerts and paper orders on its
    /// symbol keep to the live price (both took the replayed bars).
    #[test]
    fn a_replay_fires_no_alerts_and_fills_no_paper_orders() {
        use opentern_engine::alerts::{Alert, Condition, Freq, Op};
        let mut d = Driver::new("replay-alerts");
        let id = d.app.chart.symbol.id.clone();
        d.wait(|a| a.quotes.contains_key(&a.chart.symbol.id));
        let live = d.app.chart.last_price().unwrap();
        // The replay starts where the price was furthest from now.
        let n = d.app.chart.bars.len();
        let (cut, far) = (n / 4..n - 2)
            .map(|i| (i, d.app.chart.bars[i].close))
            .max_by(|a, b| (a.1 - live).abs().total_cmp(&(b.1 - live).abs()))
            .unwrap();
        assert!((far - live).abs() > 0.0);
        d.app.save_alert(Alert {
            symbol: id.clone(),
            condition: Condition::Price {
                op: Op::Crossing,
                value: (far + live) / 2.0,
            },
            freq: Freq::OncePerBar,
            ..Alert::default()
        });
        for _ in 0..3 {
            d.frame(vec![]);
        }
        let fired = d.app.alerts.log.len();
        d.app.chart.replay_from(cut);
        assert!(d.app.chart.replaying());
        assert_eq!(d.app.chart.bars.last().unwrap().close, far);
        for _ in 0..3 {
            d.frame(vec![]);
        }
        assert_eq!(d.app.alerts.log.len(), fired, "{:?}", d.app.alerts.log);
        assert_ne!(d.app.last_price(&id), Some(far));
    }

    /// Too narrow for the bottom tabs: the open one is scrolled into view,
    /// clear of the panel's own buttons.
    #[test]
    fn the_open_panel_tab_is_in_view_in_a_narrow_window() {
        use crate::shell::Tab;
        let mut d = Driver::new("narrow-tabs");
        d.screen = vec2(760.0, 640.0);
        d.app.layout.widget = Some(crate::shell::Widget::Watchlist);
        for tab in [Tab::Paper, Tab::Screener, Tab::ALL[4]] {
            d.app.layout.tab = Some(tab);
            for _ in 0..60 {
                d.frame(vec![]);
            }
            // (Short of room, the tabs are their icons.)
            let icon = crate::desk::Piece::Tab(tab).icon();
            let title = crate::i18n::tr(tab.title());
            let shown = d
                .labelled_rects()
                .into_iter()
                .any(|(s, r, clip)| (s == title || s == icon) && clip.contains_rect(r));
            assert!(shown, "{tab:?}");
        }
    }

    /// A dividend's details show when its mark is hovered, but not through
    /// a dialog lying over it.
    #[test]
    fn dividend_details_dont_show_through_a_dialog() {
        let mut d = Driver::new("dividend-tip");
        let at = d.app.chart.bars[d.app.chart.bars.len() - 60].time;
        d.app.chart.corporate = Some(opentern_data::yahoo::Corporate {
            dividends: vec![(at, 13.0)],
            splits: Vec::new(),
            earnings: Vec::new(),
        });
        for _ in 0..30 {
            d.frame(vec![]);
        }
        let mark = d.text_rect("D").expect("the dividend's mark").center();
        let tip = |d: &mut Driver| {
            d.move_to(mark);
            for _ in 0..30 {
                d.frame(vec![]);
            }
            d.texts().iter().any(|t| t.starts_with("Dividend 13"))
        };
        assert!(tip(&mut d));
        d.app.modal = Some(crate::dialogs::Modal::ChartSettings(
            crate::dialogs::ChartSettings::new(&d.app),
        ));
        assert!(!tip(&mut d), "through a dialog");
        d.app.modal = None;
        assert!(tip(&mut d), "and back after it closes");
    }

    /// However narrow the panel, the report's values stay inside it.
    #[test]
    fn the_report_fits_a_narrow_panel() {
        use crate::shell::Tab;
        let mut d = Driver::new("narrow-report");
        let dir = d.dir.join("scripts");
        std::fs::create_dir_all(&dir).unwrap();
        let long = STRATEGY.replace("EMA Cross", "A strategy with quite a long name");
        std::fs::write(dir.join("a.pine"), STRATEGY).unwrap();
        std::fs::write(dir.join("b.pine"), long).unwrap();
        d.app.add_script("a.pine");
        d.app.add_script("b.pine");
        d.app.layout.tab = Some(Tab::Report);
        d.app.layout.panel_h = 420.0;
        for lang in crate::i18n::Lang::ALL {
            let ctx = d.ctx.clone();
            d.app.set_language(lang, &ctx);
            for w in [700.0, 760.0, 1000.0, 1400.0] {
                d.screen = vec2(w, 900.0);
                for _ in 0..40 {
                    d.frame(vec![]);
                }
                let rects = d.labelled_rects();
                let profit = crate::i18n::tr("Total P&L");
                assert!(rects.iter().any(|(s, ..)| s == profit), "{lang:?} at {w}");
                for (s, r, clip) in &rects {
                    // The values on the cards ("2,289.73 USDT", "31.43%").
                    if s.ends_with(" USDT") || (s.ends_with('%') && s.len() > 4 && !s.starts_with(['+', '-'])) {
                        assert!(r.right() <= clip.right() + 1.0, "{lang:?} at {w}: {s}");
                    }
                }
            }
        }
        crate::i18n::set(crate::i18n::Lang::English);
    }

    /// In half a laptop screen, in every language: nothing a panel draws
    /// is cut off at its edge (tables that scroll sideways aside).
    #[test]
    fn every_panel_fits_half_a_screen() {
        use crate::shell::Tab;
        let mut d = Driver::new("half-screen");
        let dir = d.dir.join("scripts");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("s.pine"), STRATEGY).unwrap();
        d.app.add_script("s.pine");
        d.app.layout.panel_h = 420.0;
        let mut bad = Vec::new();
        for lang in crate::i18n::Lang::ALL {
            let ctx = d.ctx.clone();
            d.app.set_language(lang, &ctx);
            for w in [710.0, 1000.0] {
                d.screen = vec2(w, 900.0);
                for tab in Tab::ALL {
                    d.app.layout.tab = Some(tab);
                    for _ in 0..30 {
                        d.frame(vec![]);
                    }
                    let panel = 900.0 - d.app.layout.panel_h;
                    // The panel's own right edge: its tab strip's buttons.
                    let edge = d
                        .text_rects(crate::icons::ph::CARET_DOWN)
                        .into_iter()
                        .filter(|r| (r.center().y - panel).abs() < 40.0)
                        .map(|r| r.right())
                        .fold(0.0, f32::max);
                    for (s, r, clip) in d.labelled_rects() {
                        // Scrolled content is cut by its own, narrower clip.
                        let out = r.right() > clip.right() + 1.0 && r.left() < clip.right();
                        let scrolls =
                            clip.right() < edge - 8.0 || matches!(tab, Tab::Seasonality | Tab::Screener | Tab::Editor);
                        if r.top() > panel + 40.0 && out && !scrolls && s.trim().chars().count() > 1 {
                            bad.push(format!("{lang:?} {w} {tab:?}: {s}"));
                        }
                    }
                }
            }
        }
        crate::i18n::set(crate::i18n::Lang::English);
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// The right-click menu can hang over the next chart; its buttons
    /// still work there instead of switching to that chart.
    #[test]
    fn chart_menu_over_another_chart_works() {
        use crate::i18n::tr;
        use crate::multi::Grid;
        let mut d = Driver::new("multi-menu");
        d.app.set_grid(Grid::TwoCols);
        d.frame(vec![]);
        d.frame(vec![]);
        let full = d.app.grid_rect;
        let mid = full.left() + full.width() * 0.5;
        assert_eq!(d.app.active, 0);
        d.wait(|a| !a.chart.bars.is_empty());
        d.right_click(d.at(0.9, 0.5));
        d.frame(vec![]);
        assert!(d.app.chart_menu.is_some());
        // The row reaches past its text, over the right-hand chart.
        let text = d.text_rect(tr("Chart settings")).expect("Chart settings");
        let at = pos2(mid + 12.0, text.center().y);
        let menu = d.app.chart_menu.expect("open").1;
        assert!(menu.x < mid && menu.x + 200.0 > at.x, "the menu crosses the edge");
        d.click(at);
        assert_eq!(d.app.active, 0, "still the chart it was opened on");
        assert!(matches!(d.app.modal, Some(crate::dialogs::Modal::ChartSettings(_))));
    }

    /// The synced crosshair carries the price as well as the time, so the
    /// other charts draw its horizontal line too (it mirrored the time alone).
    #[test]
    fn the_synced_crosshair_carries_its_price() {
        use crate::multi::Grid;
        let mut d = Driver::new("crosshair-sync");
        d.app.set_grid(Grid::TwoCols);
        d.frame(vec![]);
        d.frame(vec![]);
        d.wait(|a| !a.chart.bars.is_empty());
        let full = d.app.grid_rect;
        d.move_to(pos2(full.left() + full.width() * 0.25, full.center().y));
        d.frame(vec![]);
        let (t, price) = d.app.multi.cross.expect("the pointer's crosshair");
        let price = price.expect("a price over the price pane");
        let mirrored = d.app.with_slot(1, |a| a.chart_ui.sync_cross).flatten();
        assert_eq!(
            mirrored,
            Some((t, Some(price))),
            "the next chart mirrors the line, price and all"
        );
        // Another symbol on it: the time still, its price line no (the
        // number would mean nothing on that chart).
        let other = opentern_core::starter_watchlist()
            .into_iter()
            .find(|s| s.id != d.app.chart.symbol.id)
            .unwrap();
        d.app.with_slot(1, |a| a.open_symbol(other));
        d.move_to(pos2(full.left() + full.width() * 0.25, full.center().y + 4.0));
        d.frame(vec![]);
        d.frame(vec![]);
        let mirrored = d.app.with_slot(1, |a| a.chart_ui.sync_cross).flatten();
        assert!(matches!(mirrored, Some((_, None))), "{mirrored:?}");
    }

    #[test]
    fn synced_crosshairs_select_the_bar_for_prices_and_indicators() {
        use crate::multi::Grid;
        let mut d = Driver::new("crosshair-sync-values");
        d.app.set_grid(Grid::TwoCols);
        d.app.multi.sync.time = true;
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        // Stop demo sessions so late history or ticks cannot change the fixture.
        d.app.each_chart(|a| {
            a.close_chart_data();
            a.chart.id = crate::chart::new_session_id();
            a.add_study(opentern_series::builtins::by_id("ema").unwrap());
        });
        d.frame(vec![]);
        let left = d.app.chart_ui.main_rect;
        for fraction in [0.35, 0.6] {
            d.move_to(pos2(left.left() + left.width() * fraction, left.center().y));
            d.frame(vec![]);
            let time = d.app.multi.cross.expect("local crosshair").0;
            let (index, close, ema, rect) = d
                .app
                .with_slot(1, |a| {
                    let i = a.chart.crosshair_index(time).unwrap() as usize;
                    assert!(i < a.chart.bars.len() - 1, "a historical bar, not the latest");
                    assert_eq!(a.chart_ui.hover_index, Some(i), "mirrored data window index");
                    let study = a.chart.studies.iter().find(|s| s.meta().id == "ema").unwrap();
                    let fmt = |v| crate::format::price(v, a.chart.precision());
                    (
                        i,
                        crate::format::price(a.chart.bars[i].close, a.chart.precision()),
                        fmt(study.inst.out.plots[0][i]),
                        a.chart_ui.main_rect,
                    )
                })
                .unwrap();
            let texts = d.all_texts();
            for value in [close, ema] {
                assert!(
                    texts
                        .iter()
                        .any(|(text, r)| text == &value && rect.contains(r.left_top())),
                    "bar {index}: follower paints {value}"
                );
            }
        }
        // Crossing to the other chart uses its local pointer, not stale sync.
        let right = d.app.with_slot(1, |a| a.chart_ui.main_rect).unwrap();
        d.move_to(right.center());
        d.frame(vec![]);
        let time = d.app.multi.cross.unwrap().0;
        assert_eq!(
            d.app.chart_ui.hover_index,
            d.app.chart.crosshair_index(time).map(|i| i as usize)
        );
        // With sync off, or the pointer outside the grid, read the latest bar again.
        d.app.multi.sync.crosshair = false;
        d.frame(vec![]);
        assert_eq!(d.app.chart_ui.hover_index, d.app.chart.bars.len().checked_sub(1));
        d.app.multi.sync.crosshair = true;
        d.move_to(pos2(10.0, 10.0));
        d.frame(vec![]);
        d.frame(vec![]);
        d.app
            .each_chart(|a| assert_eq!(a.chart_ui.hover_index, a.chart.bars.len().checked_sub(1)));
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn synced_crosshair_values_use_the_followers_interval() {
        use crate::multi::Grid;
        let mut d = Driver::new("crosshair-sync-values-interval");
        d.app.set_grid(Grid::TwoCols);
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        d.app.each_chart(|a| {
            a.close_chart_data();
            a.chart.id = crate::chart::new_session_id();
        });
        let bars = d.app.chart.bars.clone();
        let tf = d.app.chart.tf;
        let other = opentern_core::starter_watchlist()
            .into_iter()
            .find(|s| s.id != d.app.chart.symbol.id)
            .unwrap();
        d.app.with_slot(1, |a| {
            a.chart.tf = opentern_core::Timeframe {
                count: tf.count * 3,
                ..tf
            };
            a.chart.symbol = other;
            a.chart.bars = bars.into_iter().step_by(3).collect();
            a.chart.view.right = a.chart.bars.len() as f64;
        });
        d.frame(vec![]);
        let left = d.app.chart_ui.main_rect;
        d.move_to(left.center());
        d.frame(vec![]);
        let time = d.app.multi.cross.unwrap().0;
        let source = d.app.chart_ui.hover_index.unwrap();
        d.app.with_slot(1, |a| {
            let i = a.chart_ui.hover_index.unwrap();
            assert_eq!(i, source / 3, "containing candle, not the source index");
            assert!(a.chart.bars[i].time <= time);
            assert!(a.chart.bars[i + 1].time > time);
            assert!(
                matches!(a.chart_ui.sync_cross, Some((_, None))),
                "no foreign price line"
            );
        });
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn charts_resize_switch_and_maximize() {
        use crate::multi::Grid;
        let mut d = Driver::new("multi-resize");
        d.app.set_grid(Grid::TwoCols);
        d.frame(vec![]);
        d.frame(vec![]);
        let full = d.app.grid_rect;
        // Drag the edge between the two charts to the right.
        let edge = pos2((full.left() + full.width() * 0.5).round(), full.center().y);
        d.drag(edge, edge + vec2(120.0, 0.0));
        let cells = d.app.multi.cells.clone().expect("dragged sizes");
        assert!(cells[0][2] > 0.55, "the left chart grew: {cells:?}");
        assert_eq!(cells[0][2], cells[1][0], "still tiled");
        assert_eq!(d.app.active, 0, "dragging an edge isn't a click on a chart");
        assert_eq!(d.app.layout_state().cells, Some(cells), "saved with the layout");
        // Never smaller than a usable chart.
        d.frame(vec![]);
        let edge = pos2(
            full.left() + full.width() * d.app.multi.cells.as_ref().unwrap()[0][2],
            full.center().y,
        );
        d.drag(edge, pos2(full.right() + 50.0, full.center().y));
        let right = d.app.multi.cells.as_ref().unwrap()[1];
        assert!((right[2] - right[0]) * full.width() >= 259.0, "{right:?}");

        // Date range sync shows the same span on charts of different widths
        // (it assumed 800 px for the leader, and didn't redo it on a resize).
        // Both charts need their bars first (on a slow runner the second
        // one's came after the check). One whose bars come in after the
        // sync is on is synced once they do.
        d.wait(|a| a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        let bars = d.app.with_slot(1, |a| std::mem::take(&mut a.chart.bars)).unwrap();
        d.app.multi.sync.date_range = true;
        for _ in 0..4 {
            d.frame(vec![]);
        }
        d.app.with_slot(1, |a| a.chart.bars = bars);
        for _ in 0..4 {
            d.frame(vec![]);
        }
        let bars_shown = |d: &mut Driver, i: usize| {
            d.app
                .with_slot(i, |a| a.chart_ui.main_rect.width() / a.chart.view.bar_w)
                .unwrap()
        };
        let (a, b) = (bars_shown(&mut d, 0), bars_shown(&mut d, 1));
        assert!((a - b).abs() / a < 0.03, "same dates across: {a} vs {b} bars");
        d.app.multi.sync.date_range = false;

        d.key(Key::ArrowRight, Modifiers::ALT);
        assert_eq!(d.app.active, 1);
        d.key(Key::ArrowRight, Modifiers::ALT);
        assert_eq!(d.app.active, 0, "round the grid");
        d.key(Key::ArrowLeft, Modifiers::ALT);
        assert_eq!(d.app.active, 1);
        d.key(Key::Enter, Modifiers::ALT);
        assert_eq!(d.app.multi.maximized, Some(1));
        d.frame(vec![]);
        assert!(
            (d.app.chart_ui.main_rect.width() - full.width()).abs() < 120.0,
            "alone, it takes the whole area"
        );
        d.key(Key::ArrowLeft, Modifiers::ALT);
        assert_eq!(d.app.multi.maximized, Some(0), "the shown chart follows");
        d.key(Key::Enter, Modifiers::ALT);
        assert_eq!(d.app.multi.maximized, None);
        d.app.set_grid(Grid::Four);
        assert!(d.app.multi.cells.is_none(), "a new grid starts even");
        assert_eq!(d.app.panics, 0);
    }

    /// The green frame's chart is the one a new cell copies, not the first
    /// cell of the grid.
    #[test]
    fn a_new_cell_copies_the_chart_in_the_green_frame() {
        use crate::multi::Grid;
        let mut d = Driver::new("copy-green-frame");
        d.app.set_grid(Grid::TwoCols);
        d.frame(vec![]);
        // The second cell is the green frame, with a symbol, an indicator and
        // a look of its own.
        d.app.activate(1);
        let eth = opentern_core::starter_watchlist().remove(1);
        d.app.open_symbol(eth.clone());
        let ema = opentern_series::builtins::by_id("ema").unwrap();
        d.app.add_study(ema);
        let mut look = d.app.chart.style.clone();
        look.up_body = opentern_series::Rgba::hex(0x123456);
        d.app.chart.style = look.clone();
        let n = d.app.chart.studies.len();
        d.app.set_grid(Grid::ThreeCols);
        let (sym, studies, up) = d
            .app
            .with_slot(2, |a| {
                (a.chart.symbol.id.clone(), a.chart.studies.len(), a.chart.style.up_body)
            })
            .unwrap();
        assert_eq!(sym, eth.id, "the green frame's symbol");
        assert_eq!(studies, n, "its indicators");
        assert_eq!(up, look.up_body, "its look");
        assert_eq!(d.app.panics, 0);
    }

    /// A layout saved and restored from disk still copies the active chart
    /// into a new cell.
    #[test]
    fn a_restored_layout_still_copies_the_active_chart() {
        use crate::multi::Grid;
        let (dir, n, sym) = {
            // Kept, not dropped: dropping a driver removes its folder.
            let mut d = Driver::new("restore-copy");
            d.app.set_grid(Grid::TwoCols);
            d.frame(vec![]);
            d.app.activate(1);
            let eth = opentern_core::starter_watchlist().remove(1);
            d.app.open_symbol(eth.clone());
            let ema = opentern_series::builtins::by_id("ema").unwrap();
            d.app.add_study(ema);
            d.frame(vec![]);
            d.app.on_exit_for_tests();
            let out = (d.dir.clone(), d.app.chart.studies.len(), eth.id);
            std::mem::forget(d);
            out
        };
        let mut d = Driver::open(dir);
        d.frame(vec![]);
        assert_eq!(d.app.active, 1, "the green frame is back");
        assert_eq!(d.app.chart.symbol.id, sym, "with its symbol");
        d.app.set_grid(Grid::ThreeCols);
        let (s, studies) = d
            .app
            .with_slot(2, |a| (a.chart.symbol.id.clone(), a.chart.studies.len()))
            .unwrap();
        assert_eq!(s, sym, "the active chart's symbol came with it");
        assert_eq!(studies, n, "and its indicators");
        assert_eq!(d.app.panics, 0);
    }

    /// The grid menu's "Copy this chart", clicked as a person would.
    #[test]
    fn the_grid_menu_copies_the_active_chart() {
        use crate::i18n::tr;
        use crate::icons::ph;
        use crate::multi::{Grid, NewChart};
        let mut d = Driver::new("grid-menu-copy");
        let ema = opentern_series::builtins::by_id("ema").unwrap();
        d.app.add_study(ema);
        let n = d.app.chart.studies.len();
        // Blank, as someone who picked it before would have it.
        d.app.layout.new_chart = NewChart::Blank;
        let btn = d.text_rects(ph::LAYOUT);
        assert_eq!(btn.len(), 1, "{btn:?}");
        d.click(btn[0].center());
        // The selected grid (One) is the only cell with a fill; the others
        // sit 4 apart in the same row.
        let first = d
            .filled_rects()
            .into_iter()
            .map(|(r, _)| r)
            .find(|r| (r.width() - 42.0).abs() < 1.0 && (r.height() - 32.0).abs() < 1.0)
            .expect("the selected grid's cell");
        let two_cols = egui::pos2(first.left() + 46.0 + 21.0, first.center().y);
        // Expand first, then pick "Copy this chart" in the same menu, as
        // the menu lays it out (grid diagrams above NEW CHARTS).
        d.click(two_cols);
        assert_eq!(d.app.multi.grid, Grid::TwoCols);
        let copy = d.text_rect(tr("Copy this chart")).expect("the item");
        d.click(copy.center());
        assert_eq!(d.app.layout.new_chart, NewChart::CopyActive);
        let studies = d.app.with_slot(1, |a| a.chart.studies.len()).unwrap();
        assert_eq!(studies, n, "the active chart's indicators came with it");
        assert_eq!(d.app.panics, 0);
    }

    /// "New charts" in the layout menu: a cell that was never shown takes
    /// the active chart whole, or its symbol and interval with nothing on it.
    #[test]
    fn a_new_cell_starts_as_the_layout_says() {
        use crate::multi::{Grid, NewChart};
        let mut d = Driver::new("new-chart-mode");
        let eth = opentern_core::starter_watchlist().remove(1);
        d.app.open_symbol(eth.clone());
        let ema = opentern_series::builtins::by_id("ema").unwrap();
        d.app.add_study(ema);
        // A fresh app starts with one study (volume), so compare against
        // whatever the active chart has rather than a fixed count.
        let base = d.app.chart.studies.len();
        assert!(base >= 2, "volume and the EMA");
        // The workspace's look, as a chart's Settings would leave it.
        let mut look = d.app.chart.style.clone();
        look.up_body = opentern_series::Rgba::hex(0x123456);
        d.app.style_in_workspace(&look);
        // Blank: the symbol and interval, with nothing on it.
        d.app.layout.new_chart = NewChart::Blank;
        d.app.set_grid(Grid::TwoCols);
        let (sym, studies, up) = d
            .app
            .with_slot(1, |a| {
                (a.chart.symbol.id.clone(), a.chart.studies.len(), a.chart.style.up_body)
            })
            .unwrap();
        assert_eq!(sym, eth.id, "the same symbol");
        assert_eq!(studies, 0, "and nothing on it");
        assert_eq!(up, look.up_body, "in the workspace's look");
        // Copy this chart: the active one whole, indicator included.
        d.app.layout.new_chart = NewChart::CopyActive;
        d.app.set_grid(Grid::ThreeCols);
        let (sym, studies) = d
            .app
            .with_slot(2, |a| (a.chart.symbol.id.clone(), a.chart.studies.len()))
            .unwrap();
        assert_eq!(sym, eth.id);
        assert_eq!(studies, base, "the indicator came with it");
        assert_eq!(d.app.panics, 0);
    }

    /// The reported flow: pick Copy in the menu, then expand the grid. A
    /// cell that went dormant while shrinking must not come back blank.
    #[test]
    fn copy_new_charts_beats_a_dormant_blank_cell() {
        use crate::multi::{Grid, NewChart};
        let mut d = Driver::new("copy-vs-dormant");
        let ema = opentern_series::builtins::by_id("ema").unwrap();
        d.app.add_study(ema);
        let n = d.app.chart.studies.len();
        assert!(n >= 2, "volume and the EMA");

        // Pick Blank, so the extra cell is genuinely blank when hidden.
        d.app.layout.new_chart = NewChart::Blank;
        d.app.set_grid(Grid::Four);
        // Shrink: slot 3 goes dormant as a blank chart.
        d.app.set_grid(Grid::ThreeCols);

        // Now pick Copy and expand again, as the user does.
        d.app.layout.new_chart = NewChart::CopyActive;
        d.app.set_grid(Grid::Four);
        let studies = d.app.with_slot(3, |a| a.chart.studies.len()).unwrap();
        assert_eq!(studies, n, "the dormant blank must not win over Copy this chart");
        assert_eq!(d.app.panics, 0);
    }

    /// A saved layout keeps more cells than it shows (the reported one: three
    /// on screen, six in the file, the extra ones empty). Expanding it must
    /// build the new cells as NEW CHARTS says — the framed chart copied, not
    /// the empty cells the layout remembers — and Blank must give blanks.
    #[test]
    fn expanding_a_saved_layout_follows_new_charts() {
        use crate::multi::{Grid, NewChart};
        let mut d = Driver::new("saved-layout-expand");
        // A four-cell layout whose extra cell is empty, as saved before the
        // active chart had anything on it.
        d.app.layout.new_chart = NewChart::Blank;
        d.app.set_grid(Grid::Four);
        let mut saved = d.app.layout_state();
        // Shown as three cells; the fourth waits in the file, empty.
        saved.grid = Grid::ThreeCols;
        saved.active = 0;
        d.app.layout.new_chart = NewChart::CopyActive;
        d.app.install_layout(saved);
        assert_eq!(d.app.grid_count(), 3);
        assert_eq!(d.app.multi.dormant.len(), 4, "the saved fourth cell");
        // The framed chart gains an indicator.
        let ema = opentern_series::builtins::by_id("ema").unwrap();
        d.app.add_study(ema);
        let (n, sym) = (d.app.chart.studies.len(), d.app.chart.symbol.id.clone());
        assert!(n >= 2, "volume and the EMA");
        // Expand: the new cell copies the framed chart, not the saved blank.
        d.app.set_grid(Grid::Four);
        let (s, studies) = d
            .app
            .with_slot(3, |a| (a.chart.symbol.id.clone(), a.chart.studies.len()))
            .unwrap();
        assert_eq!(studies, n, "the framed chart's indicators");
        assert_eq!(s, sym, "and its symbol");
        // Blank: the next new cell is empty (the copy above, hidden as it
        // was made, isn't kept).
        d.app.set_grid(Grid::ThreeCols);
        d.app.layout.new_chart = NewChart::Blank;
        d.app.set_grid(Grid::Four);
        let blank = d.app.with_slot(3, |a| a.chart.studies.len()).unwrap();
        assert_eq!(blank, 0, "NEW CHARTS says blank");
        assert_eq!(d.app.panics, 0);
    }

    /// A hidden chart with an indicator the active chart lacks comes back
    /// after NEW CHARTS changes: only what a new chart would cover gives way.
    #[test]
    fn a_hidden_chart_with_work_survives_a_change_of_new_charts() {
        use crate::multi::{Grid, NewChart};
        let mut d = Driver::new("hidden-keeps-work");
        d.app.layout.new_chart = NewChart::CopyActive;
        d.app.set_grid(Grid::Four);
        let rsi = opentern_series::builtins::by_id("rsi").unwrap();
        d.app.with_slot(3, |a| a.add_study(rsi));
        d.app.set_grid(Grid::ThreeCols);
        d.app.layout.new_chart = NewChart::Blank;
        d.app.set_grid(Grid::Four);
        let rsi_kept = d
            .app
            .with_slot(3, |a| a.chart.studies.iter().any(|s| s.meta().id == "rsi"))
            .unwrap();
        assert!(rsi_kept, "the hidden chart came back as it was left");
        assert_eq!(d.app.panics, 0);
    }

    /// Picking "Copy this chart" changes only cells grown while the menu is
    /// open: one grown before, and left blank, stays blank.
    #[test]
    fn copy_later_leaves_cells_grown_before() {
        use crate::i18n::tr;
        use crate::icons::ph;
        use crate::multi::{Grid, NewChart};
        let mut d = Driver::new("copy-later");
        let ema = opentern_series::builtins::by_id("ema").unwrap();
        d.app.add_study(ema);
        d.app.layout.new_chart = NewChart::Blank;
        d.app.set_grid(Grid::TwoCols);
        d.frame(vec![]);
        d.frame(vec![]);
        let btn = d.text_rects(ph::LAYOUT);
        d.click(btn[0].center());
        let copy = d.text_rect(tr("Copy this chart")).expect("the item");
        d.click(copy.center());
        assert_eq!(d.app.layout.new_chart, NewChart::CopyActive);
        let studies = d.app.with_slot(1, |a| a.chart.studies.len()).unwrap();
        assert_eq!(studies, 0, "the blank cell from before is left alone");
        assert_eq!(d.app.panics, 0);
    }

    /// The green-framed chart in a 3-chart layout has indicators; after the
    /// user picks Copy in the layout menu and expands to four, the new cell
    /// copies that framed chart's symbol and indicators in full.
    #[test]
    fn copy_in_menu_then_expand_copies_the_framed_chart() {
        use crate::i18n::tr;
        use crate::icons::ph;
        use crate::multi::{Grid, NewChart};
        let mut d = Driver::new("copy-framed");
        d.app.set_grid(Grid::ThreeCols);
        d.app.activate(2); // chart 2 is green-framed
        let ema = opentern_series::builtins::by_id("ema").unwrap();
        d.app.add_study(ema);
        let n = d.app.chart.studies.len();
        let sym = d.app.chart.symbol.id.clone();
        assert!(n >= 2, "volume + EMA");

        let btn = d.text_rects(ph::LAYOUT);
        assert_eq!(btn.len(), 1, "{btn:?}");
        d.click(btn[0].center());
        let copy = d.text_rect(tr("Copy this chart")).expect("the Copy item");
        d.click(copy.center());
        assert_eq!(d.app.layout.new_chart, NewChart::CopyActive);

        // The grid diagram click calls set_grid, so take that path.
        d.app.set_grid(Grid::Four);
        let (studies, sym3) = d
            .app
            .with_slot(3, |a| (a.chart.studies.len(), a.chart.symbol.id.clone()))
            .unwrap();
        assert_eq!(studies, n, "the framed chart's indicators came to the new cell");
        assert_eq!(sym3, sym, "and its symbol");
        assert_eq!(d.app.panics, 0);
    }

    /// A cell hidden by a smaller grid under CopyActive can be stale (a copy
    /// made before the framed chart had indicators). The next expand copies
    /// the framed chart, which has all the stale one had, instead of bringing
    /// the stale one back. This is the reported "changed it but still blank"
    /// bug.
    #[test]
    fn clicking_copy_discards_a_stale_hidden_blank_cell() {
        use crate::i18n::tr;
        use crate::icons::ph;
        use crate::multi::{Grid, NewChart};
        let mut d = Driver::new("copy-stale-hidden");
        d.app.layout.new_chart = NewChart::CopyActive;
        d.app.set_grid(Grid::Four);
        d.app.set_grid(Grid::ThreeCols); // slot 3 goes dormant under CopyActive
        let ema = opentern_series::builtins::by_id("ema").unwrap();
        d.app.add_study(ema);
        let n = d.app.chart.studies.len();

        // Click Copy in the menu (already the choice) — a fresh instruction.
        let btn = d.text_rects(ph::LAYOUT);
        d.click(btn[0].center());
        let copy = d.text_rect(tr("Copy this chart")).expect("the Copy item");
        d.click(copy.center());

        d.app.set_grid(Grid::Four);
        let studies = d.app.with_slot(3, |a| a.chart.studies.len()).unwrap();
        assert_eq!(studies, n, "the stale blank must not beat the framed chart");
        assert_eq!(d.app.panics, 0);
    }

    /// Pointing at one chart of a layout shows a button at its top right that
    /// shows it alone; the same button brings the layout back.
    #[test]
    fn a_chart_maximizes_from_its_corner_button() {
        use crate::icons::ph;
        use crate::multi::Grid;
        let mut d = Driver::new("max-button");
        d.app.set_grid(Grid::TwoCols);
        // Bars first: their price scale moves the corner the button sits in.
        d.wait(|a| !a.chart.bars.is_empty() && a.slots.iter().flatten().all(|s| !s.chart.bars.is_empty()));
        d.frame(vec![]);
        d.frame(vec![]);
        let plot = d.app.with_slot(1, |a| a.chart_ui.main_rect).unwrap();
        d.move_to(pos2(plot.right() - 18.0, plot.top() + 18.0));
        let btn = d.text_rects(ph::ARROWS_OUT);
        assert_eq!(btn.len(), 1, "{btn:?}");
        d.click(btn[0].center());
        assert_eq!(d.app.multi.maximized, Some(1));
        let back = d.text_rects(ph::ARROWS_IN);
        assert_eq!(back.len(), 1, "{back:?}");
        d.click(back[0].center());
        assert_eq!(d.app.multi.maximized, None);
        // The favourite drawings bar has that corner too: the button steps
        // out from under it.
        d.app.layout.fav_toolbar = true;
        for _ in 0..2 {
            d.frame(vec![]);
        }
        let plot = d.app.with_slot(1, |a| a.chart_ui.main_rect).unwrap();
        d.move_to(pos2(plot.right() - 18.0, plot.top() + 18.0));
        let bar = d.app.favbar.at.bar;
        assert!(bar.is_positive(), "the favourite bar is shown");
        let btn = d.text_rects(ph::ARROWS_OUT);
        assert_eq!(btn.len(), 1, "{btn:?}");
        assert!(!btn[0].intersects(bar), "the button stepped aside: {btn:?} {bar:?}");
        // One chart has nothing to maximize.
        d.app.set_grid(Grid::One);
        d.frame(vec![]);
        d.frame(vec![]);
        assert!(d.text_rects(ph::ARROWS_OUT).is_empty());
        assert_eq!(d.app.panics, 0);
    }

    /// Holding the chart is a pan about to happen: the cursor becomes a
    /// grabbing hand, and goes once the button is let go.
    #[test]
    fn holding_the_chart_shows_a_grabbing_hand() {
        let mut d = Driver::new("pan-hand");
        d.frame(vec![]);
        let at = d.at(0.5, 0.5);
        d.move_to(at);
        d.frame(vec![]);
        d.frame(vec![Driver::button(at, true)]);
        assert_eq!(d.cursor, egui::CursorIcon::Grabbing);
        d.frame(vec![Driver::button(at, false)]);
        assert_ne!(d.cursor, egui::CursorIcon::Grabbing);
    }

    #[test]
    fn back_to_the_cursor_after_drawing_when_asked() {
        let mut d = Driver::new("after-drawing");
        d.pick(Tool::HorizontalLine);
        d.click(d.at(0.5, 0.4));
        assert_eq!(d.app.layout.tool, Tool::HorizontalLine, "the tool stays by default");
        d.app.back_to_cursor = true;
        d.click(d.at(0.5, 0.6));
        assert_eq!(d.app.chart.drawings.len(), 2);
        assert_eq!(d.app.layout.tool, Tool::Cross, "back to the cursor");
    }

    /// A one-point tool's shortcut draws at the pointer at once, as
    /// TradingView's Alt+V; then the tool stays or goes back to the
    /// cursor as the pencil says. Off the chart, it's only picked.
    #[test]
    fn a_shortcut_draws_at_the_pointer() {
        let mut d = Driver::new("shortcut-draws");
        d.move_to(d.at(0.5, 0.5));
        d.key(Key::V, Modifiers::ALT);
        d.frame(vec![]);
        assert_eq!(d.app.chart.drawings.len(), 1, "drawn at once");
        assert_eq!(d.app.chart.drawings[0].tool, Tool::VerticalLine);
        assert_eq!(d.app.layout.tool, Tool::VerticalLine, "the tool stays");
        assert!(d.app.chart_ui.draw.selected.is_none(), "not picked: no drawing bar");
        d.app.back_to_cursor = true;
        d.move_to(d.at(0.3, 0.4));
        d.key(Key::H, Modifiers::ALT);
        d.frame(vec![]);
        assert_eq!(d.app.chart.drawings.len(), 2);
        assert_eq!(d.app.chart.drawings[1].tool, Tool::HorizontalLine);
        assert_eq!(d.app.layout.tool, Tool::Cross, "back to the cursor");
        // A two-point tool is only picked; so is one with the pointer away.
        d.key(Key::T, Modifiers::ALT);
        d.frame(vec![]);
        assert_eq!(d.app.chart.drawings.len(), 2);
        assert_eq!(d.app.layout.tool, Tool::TrendLine);
        d.move_to(Pos2::new(3.0, 3.0));
        d.key(Key::V, Modifiers::ALT);
        d.frame(vec![]);
        d.move_to(d.at(0.5, 0.5));
        d.frame(vec![]);
        assert_eq!(d.app.chart.drawings.len(), 2, "nothing drawn later either");
        assert_eq!(d.app.layout.tool, Tool::VerticalLine);
        assert_eq!(d.app.panics, 0);
    }

    /// Groups: made from the selection, picked whole on the chart, shown
    /// as a folder in the Object tree, and a drawing dragged onto the
    /// folder joins it. The tree and the Data window are on a switch.
    #[test]
    fn drawings_group_and_the_tree_shows_them() {
        let mut d = Driver::new("drawing-groups");
        d.pick(Tool::HorizontalLine);
        for y in [0.3, 0.5, 0.7] {
            d.click(d.at(0.5, y));
        }
        d.pick(Tool::Cross);
        let ids: Vec<u64> = d.app.chart.drawings.iter().map(|x| x.id).collect();
        assert_eq!(ids.len(), 3);
        d.app.chart_ui.draw.select_with(ids[0], [ids[1]]);
        d.app.group_selected();
        let tag = d.app.chart.drawings[0].group.clone().expect("grouped");
        assert_eq!(tag.name, "Group 1");
        assert_eq!(d.app.chart.drawings[1].group, Some(tag.clone()));
        assert_eq!(d.app.chart.drawings[2].group, None);
        // A click on one picks the group.
        d.app.chart_ui.draw.select(None);
        d.click(d.at(0.4, 0.3));
        let mut picked = d.app.chart_ui.draw.all_selected();
        picked.sort_unstable();
        assert_eq!(picked, [ids[0], ids[1]]);
        // Undo takes the group away.
        d.app.undo_step();
        assert!(d.app.chart.drawings.iter().all(|x| x.group.is_none()));
        d.app.redo_step();
        assert!(d.app.chart.drawings[0].group.is_some());

        d.app.chart_ui.draw.select(None);
        d.app.layout.widget = Some(crate::shell::Widget::ObjectTree);
        d.frame(vec![]);
        d.frame(vec![]);
        // Only the tree's rows (right of the chart).
        let right = d.app.chart_ui.main_rect.right();
        let folder = d
            .text_rects("Group 1")
            .into_iter()
            .find(|r| r.left() > right)
            .expect("the group's row");
        // The ungrouped line: the row furthest left (a group's sit further in).
        let lone = d
            .text_rects(crate::i18n::tr(Tool::HorizontalLine.name()))
            .into_iter()
            .filter(|r| r.left() > right)
            .min_by(|a, b| a.left().total_cmp(&b.left()))
            .expect("a line's row");
        d.drag(lone.center(), folder.center());
        assert_eq!(
            d.app.chart.drawings.iter().filter(|x| x.group.is_some()).count(),
            3,
            "joined"
        );
        // The Data window is the switch's other side.
        assert!(d.text_rect("Move the pointer over the chart.").is_none());
        let data = d.text_rect("Data window").expect("the switch");
        d.click(data.center());
        assert_eq!(d.app.side.obj_tab, crate::side::ObjTab::Data);
        assert!(d.text_rect("Group 1").is_none(), "the tree is off");
        assert_eq!(d.app.panics, 0);
    }

    /// The toolbar's pencil is Settings → Drawings → After drawing: one
    /// switch, saved, either way round.
    #[test]
    fn the_pencil_is_the_after_drawing_setting() {
        let mut d = Driver::new("pencil");
        let pencil = |d: &mut Driver| {
            d.text_rects(egui_phosphor::regular::PENCIL_SIMPLE)
                .into_iter()
                .min_by(|a, b| a.left().total_cmp(&b.left()))
                .expect("the pencil on the toolbar")
                .center()
        };
        assert!(!d.app.back_to_cursor, "on by default: the tool stays");
        let p = pencil(&mut d);
        d.click(p);
        assert!(d.app.back_to_cursor, "off: back to the cursor");
        assert_eq!(
            d.app.store.value(crate::settings::AFTER_DRAWING).as_deref(),
            Some("cursor")
        );
        d.pick(Tool::HorizontalLine);
        d.click(d.at(0.5, 0.4));
        assert_eq!(d.app.layout.tool, Tool::Cross);
        // Settings changes it the other way; the pencil follows.
        d.app.set_after_drawing(false);
        d.click(p);
        assert!(d.app.back_to_cursor);
        d.click(p);
        assert!(!d.app.back_to_cursor);
        assert_eq!(
            d.app.store.value(crate::settings::AFTER_DRAWING).as_deref(),
            Some("keep")
        );
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn right_click_opens_the_chart_menu() {
        use crate::i18n::tr;
        let mut d = Driver::new("chart-menu");
        d.pick(Tool::HorizontalLine);
        d.click(d.at(0.4, 0.4));
        d.pick(Tool::Cross);
        assert_eq!(d.app.chart.drawings.len(), 1);
        let studies = d.app.chart.studies.len();
        assert!(studies > 0, "the demo chart has volume");

        d.right_click(d.at(0.5, 0.5));
        assert!(d.app.chart_menu.is_some(), "a menu, not Chart settings");
        assert!(d.app.modal.is_none());
        assert!(d.app.chart_menu.unwrap().2.is_some(), "with the price there");
        let at = d.text_rect(tr("Remove drawings")).expect("Remove drawings").center();
        d.click(at);
        assert!(d.app.chart.drawings.is_empty());
        assert!(d.app.chart_menu.is_none());
        d.app.chart.undo();
        assert_eq!(d.app.chart.drawings.len(), 1, "undo brings them back");

        // Indicators have no undo: the first click asks.
        d.right_click(d.at(0.5, 0.5));
        let at = d
            .text_rect(tr("Remove indicators"))
            .expect("Remove indicators")
            .center();
        d.click(at);
        assert_eq!(d.app.chart.studies.len(), studies, "not yet");
        assert!(d.app.chart_menu.is_some(), "still open, asking");
        let again = if studies == 1 {
            tr("Remove 1 indicator").to_string()
        } else {
            crate::i18n::trf!("Remove {} indicators", studies)
        };
        let at = d.text_rect(&again).expect("asks").center();
        d.click(at);
        assert!(d.app.chart.studies.is_empty());

        d.right_click(d.at(0.5, 0.5));
        let at = d.text_rect(tr("Chart settings")).expect("Chart settings").center();
        d.click(at);
        assert!(matches!(d.app.modal, Some(crate::dialogs::Modal::ChartSettings(_))));
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn rectangle_sides_and_corners_drag() {
        let mut d = Driver::new("rect-handles");
        d.pick(Tool::Rectangle);
        let (a, b) = (d.at(0.3, 0.3), d.at(0.6, 0.6));
        d.click(a);
        d.click(b);
        d.pick(Tool::Cross);
        let before = d.app.chart.drawings[0].pts.clone();
        // The right side's middle: only the right edge's time moves.
        let mid_right = pos2(b.x, (a.y + b.y) / 2.0);
        d.drag(mid_right, mid_right + vec2(60.0, 40.0));
        let after = &d.app.chart.drawings[0].pts;
        assert_eq!(after[0], before[0]);
        assert_eq!(after[1].p, before[1].p, "its price stays");
        assert!(after[1].t > before[1].t, "it moved right");
        // The top side's middle: only the top's price.
        let top = pos2((a.x + b.x) / 2.0 + 30.0, a.y);
        d.drag(top, top + vec2(0.0, -50.0));
        let now = &d.app.chart.drawings[0].pts;
        assert!(now[0].p > before[0].p, "the top went up");
        assert_eq!(now[0].t, before[0].t);
    }

    #[test]
    fn workspaces_switch_keep_their_own_charts_and_come_back() {
        use crate::i18n::tr;
        use crate::multi::Grid;
        let mut d = Driver::new("workspaces");
        let ctrl = Modifiers::COMMAND;
        let eth = opentern_core::starter_watchlist()
            .into_iter()
            .find(|s| s.ticker() == "ETHUSDT")
            .unwrap();
        let btc_id = d.app.chart.symbol.id.clone();
        assert_eq!(d.app.ws.list.len(), 1);

        // Zoomed and scrolled back: kept through switching.
        d.app.chart.view.bar_w = 3.0;
        d.app.chart.view.right -= 200.0;
        let right = d.app.chart.view.right;

        // Workspace 1's own changes stay there.
        d.app.chart.style.show_grid_vert = false;
        // Ctrl+T: a new one, shown, asking nothing, on the layout last used.
        // New layout makes it blank, on the throwaway Untitled layout: the
        // default chart settings, nothing on it, and no layout made.
        let layouts = d.app.store.layouts().len();
        let first = d.app.layout_id;
        d.key(Key::T, ctrl);
        assert_eq!((d.app.ws.list.len(), d.app.ws.current), (2, 1));
        assert!(d.app.modal.is_none());
        assert_eq!((d.app.layout_id, &d.app.chart.symbol.id), (first, &btc_id));
        d.app.new_layout();
        d.app.modal = None;
        assert!(d.app.chart.symbol.id.is_empty(), "blank until a symbol is picked");
        assert_eq!(d.app.ws_title(1), tr("New"));
        assert!(d.app.untitled());
        assert_eq!(d.app.store.layouts().len(), layouts, "no layout made");
        assert!(d.app.chart.style.show_grid_vert, "the default look");
        assert!(d.app.chart.studies.is_empty(), "no indicators");
        d.app.switch_workspace(1);
        d.app.modal = None;
        d.app.open_symbol(eth.clone());
        d.wait(|a| !a.chart.bars.is_empty());
        d.app.set_grid(Grid::TwoCols);
        d.frame(vec![]);
        assert_eq!(d.app.ws_title(1), "ETHUSDT", "named after its main chart");

        // Alt+1 goes back: BTC, one chart; Ctrl+Tab forward again: ETH, two.
        d.key(Key::Num1, Modifiers::ALT);
        assert_eq!(d.app.ws.current, 0);
        assert_eq!(d.app.chart.symbol.id, btc_id);
        assert_eq!(d.app.chart_count(), 1);
        d.wait(|a| !a.chart.bars.is_empty());
        assert_eq!(d.app.chart.view.bar_w, 3.0, "its zoom");
        assert!(
            (d.app.chart.view.right - right).abs() < 1.0,
            "and where it was scrolled"
        );
        d.key(Key::Tab, ctrl);
        assert_eq!(d.app.ws.current, 1);
        assert_eq!(d.app.chart.symbol.id, eth.id);
        assert_eq!(d.app.chart_count(), 2, "its own grid");
        d.key(Key::Tab, ctrl | Modifiers::SHIFT);
        assert_eq!(d.app.ws.current, 0, "Ctrl+Shift+Tab: back");

        // Rename, reorder, then close and bring back.
        d.app.rename_workspace(1, "  Swing  ");
        assert_eq!(d.app.ws_title(1), "Swing");
        d.app.move_workspace(1, 0);
        assert_eq!(d.app.ws_title(0), "Swing");
        assert_eq!(d.app.ws.current, 1, "the shown one moved along");
        d.key(Key::W, ctrl);
        assert_eq!(d.app.ws.list.len(), 1);
        assert_eq!(d.app.chart.symbol.id, eth.id, "its neighbour is shown");
        d.key(Key::W, ctrl);
        assert_eq!(d.app.ws.list.len(), 1, "never the last one");
        d.key(Key::T, ctrl | Modifiers::SHIFT);
        assert_eq!(d.app.ws.list.len(), 2, "Ctrl+Shift+T reopens it");
        assert_eq!(d.app.chart.symbol.id, btc_id);
        assert_eq!(d.app.ws_title(0), "Swing");

        // Everything comes back after a restart, on the one that was shown.
        let shown = d.app.ws.current;
        let dir = d.dir.clone();
        d.app.on_exit_for_tests();
        std::mem::forget(d);
        let mut again = Driver::open(dir);
        assert_eq!(again.app.ws.list.len(), 2);
        assert_eq!(again.app.ws.current, shown);
        assert_eq!(again.app.ws_title(0), "Swing");
        again.app.switch_workspace(0);
        assert_eq!(again.app.chart_count(), 2, "the grid came back");
        assert_eq!(again.app.chart.symbol.id, eth.id);
        assert_eq!(again.app.panics, 0);
    }

    #[test]
    fn workspace_pills_click_drag_rename_and_menu() {
        use crate::i18n::tr;
        let mut d = Driver::new("workspace-pills");
        d.app.new_workspace();
        d.app.new_workspace();
        d.app.modal = None;
        d.app.rename_workspace(1, "Two");
        d.app.rename_workspace(2, "Three");
        d.frame(vec![]);
        // A pill: the text in the row above the top bar.
        let pill = |d: &mut Driver, name: &str| {
            d.text_rects(name)
                .into_iter()
                .find(|r| r.top() < crate::workspaces::BAR_H)
                .unwrap_or_else(|| panic!("no pill {name}"))
        };
        let one = d.app.ws_title(0);
        let p = pill(&mut d, &one).center();
        d.click(p);
        assert_eq!(d.app.ws.current, 0, "a click shows it");

        // Drag "Two" past "Three".
        let from = pill(&mut d, "Two").center();
        let past = pill(&mut d, "Three").right_center() + vec2(10.0, 0.0);
        d.drag(from, past);
        assert_eq!(
            (d.app.ws_title(1), d.app.ws_title(2)),
            ("Three".to_string(), "Two".to_string())
        );

        // Rename (the menu, or a double-click): the field, type, Enter.
        let p = pill(&mut d, "Three").center();
        d.right_click(p);
        let at = d.text_rect(tr("Rename")).expect("Rename").center();
        d.click(at);
        assert_eq!(d.app.ws.list.len(), 3);
        d.frame(vec![]);
        d.frame(vec![Event::Key {
            key: Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }]);
        d.frame(vec![Event::Text("Swing".into())]);
        d.key(Key::Enter, Modifiers::NONE);
        assert_eq!(d.app.ws_title(1), "Swing");

        // Right-click: Close others.
        let p = pill(&mut d, "Swing").center();
        d.right_click(p);
        let at = d.text_rect(tr("Close others")).expect("menu").center();
        d.click(at);
        assert_eq!(d.app.ws.list.len(), 1);
        assert_eq!(d.app.ws_title(0), "Swing");
        assert_eq!(d.app.panics, 0);
    }

    /// Windows and Linux: the workspace row is our title bar (issue #63).
    /// Its buttons minimize, maximize and close; its empty part moves the
    /// window and a double-click there maximizes; a pill keeps its clicks.
    #[test]
    fn our_title_bar_moves_maximizes_and_closes_the_window() {
        use egui::ViewportCommand as V;
        let mut d = Driver::new("own-titlebar");
        // (Narrower than where the layout's name shows.)
        d.screen = vec2(1100.0, 700.0);
        d.app.modal = None;
        d.app.own_titlebar = true;
        d.app.rename_workspace(0, "First");
        d.frame(vec![]);
        let y = crate::workspaces::BAR_H / 2.0;
        // The window buttons stand 32 points apart, the last over the rail.
        let rail = d
            .text_rects(crate::shell::Widget::ALL[0].icon())
            .into_iter()
            .map(|r| r.center())
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap();
        assert!(rail.x > d.screen.x - 40.0);
        // Their glyphs are drawn shapes: each button is found by its column.
        let [min, max, close] = [64.0, 32.0, 0.0].map(|x| pos2(rail.x - x, y));
        for (at, want) in [(min, V::Minimized(true)), (max, V::Maximized(true)), (close, V::Close)] {
            d.window_cmds.clear();
            d.click(at);
            assert_eq!(d.window_cmds, vec![want]);
        }
        let pill = d
            .text_rects("First")
            .into_iter()
            .find(|r| r.top() < crate::workspaces::BAR_H)
            .unwrap();
        let empty = pos2(pill.right() + 200.0, y);
        d.move_to(empty);
        d.window_cmds.clear();
        d.drag(empty, empty + vec2(60.0, 40.0));
        assert!(d.window_cmds.contains(&V::StartDrag), "{:?}", d.window_cmds);
        // A second on, so egui doesn't count the earlier clicks with these.
        for _ in 0..60 {
            d.frame(vec![]);
        }
        d.window_cmds.clear();
        d.click(empty);
        d.click(empty);
        assert!(d.window_cmds.contains(&V::Maximized(true)), "{:?}", d.window_cmds);
        d.window_cmds.clear();
        d.drag(pill.center(), pill.center() + vec2(5.0, 30.0));
        assert!(!d.window_cmds.contains(&V::StartDrag), "a pill keeps its drags");
        // Off: Opentern's own stand there instead, and the row moves nothing.
        d.app.own_titlebar = false;
        d.frame(vec![]);
        d.window_cmds.clear();
        for at in [min, max, close] {
            d.click(at);
        }
        d.app.settings = None;
        let ours = |c: &V| matches!(c, V::Minimized(_) | V::Maximized(_) | V::Close | V::StartDrag);
        assert!(!d.window_cmds.iter().any(ours), "{:?}", d.window_cmds);
        d.window_cmds.clear();
        d.drag(empty, empty + vec2(60.0, 40.0));
        assert!(!d.window_cmds.contains(&V::StartDrag));
    }

    /// The workspace row is the titlebar on macOS: a press on a pill or
    /// button stays in the app, anywhere else moves the window, and the
    /// choice holds until release. Decided on every platform (tested here),
    /// used only on macOS.
    #[test]
    fn titlebar_moves_the_window_only_off_the_pills() {
        let mut d = Driver::new("titlebar-drag");
        d.app.modal = None;
        d.app.rename_workspace(0, "First");
        d.frame(vec![]);
        let pill = d
            .text_rects("First")
            .into_iter()
            .find(|r| r.top() < crate::workspaces::BAR_H)
            .unwrap();
        // Between the chart's buttons, which sit in the row too.
        let y = pill.center().y;
        let free: Vec<f32> = (0..(d.screen.x / 10.0) as usize)
            .map(|k| k as f32 * 10.0)
            .filter(|x| {
                d.move_to(pos2(*x, y));
                d.app.titlebar_drag
            })
            .collect();
        assert!(free.len() > 10, "there's room to take the window by: {free:?}");
        let empty = pos2(free[free.len() / 2], y);
        d.move_to(empty);
        assert!(d.app.titlebar_drag, "empty row moves the window");
        d.move_to(pill.center());
        assert!(!d.app.titlebar_drag, "a pill takes its own drags");
        let right = pos2(d.screen.x - 20.0, pill.center().y);
        d.move_to(right);
        assert!(
            !d.app.titlebar_drag,
            "the app's own buttons at the right end take theirs"
        );
        d.app.own_titlebar = true;
        d.move_to(right + vec2(1.0, 0.0));
        assert!(!d.app.titlebar_drag, "our window buttons take their own presses");
        d.app.own_titlebar = false;
        d.move_to(pos2(2.0, pill.center().y));
        assert!(d.app.titlebar_drag, "the margin moves the window");
        // A pill dragged across a gap still reorders.
        d.move_to(pill.center());
        d.frame(vec![Driver::button(pill.center(), true)]);
        d.frame(vec![Event::PointerMoved(empty)]);
        assert!(!d.app.titlebar_drag);
        d.frame(vec![Driver::button(empty, false)]);
        d.frame(vec![]);
        assert!(d.app.titlebar_drag);
        // A window drag over a pill still moves the window.
        d.frame(vec![Driver::button(empty, true)]);
        d.frame(vec![Event::PointerMoved(pill.center())]);
        assert!(d.app.titlebar_drag);
        d.frame(vec![Driver::button(pill.center(), false)]);
        d.frame(vec![]);
        assert!(!d.app.titlebar_drag);
        // With the row full of pills, the margin still moves the window.
        for _ in 0..40 {
            d.app.new_workspace();
        }
        // (Symbol search, over the row, takes the presses.)
        d.app.modal = Some(crate::dialogs::Modal::Symbol(crate::dialogs::SymbolSearch::new("")));
        d.frame(vec![]);
        d.move_to(pos2(2.0, pill.center().y));
        assert!(!d.app.titlebar_drag);
        d.app.modal = None;
        d.frame(vec![]);
        d.move_to(pos2(2.0, pill.center().y));
        assert!(d.app.titlebar_drag);
        assert_eq!(d.app.panics, 0);
    }

    /// Ten or more workspaces must stay smooth: only the shown one draws or
    /// streams. Opt-in, with an export to load (`OPENTERN_PERF_IMPORT=<file>`):
    /// its layouts, indices and scripts go into a scratch folder (never alerts,
    /// which could send webhooks, or paper accounts), then each of ten
    /// workspaces gets one of its custom indices.
    #[test]
    #[ignore]
    fn many_workspaces_stay_smooth() {
        use opentern_core::transfer::{Item, Mode, apply};
        use std::time::Instant;
        let Ok(file) = std::env::var("OPENTERN_PERF_IMPORT") else {
            eprintln!("set OPENTERN_PERF_IMPORT to an export file");
            return;
        };
        let dir = std::env::temp_dir().join(format!("opentern-drive-perf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let items: Vec<Item> = Item::ALL
            .into_iter()
            .filter(|i| !matches!(i, Item::Alerts | Item::Paper))
            .collect();
        apply(&dir, std::path::Path::new(&file), &items, Mode::Replace).expect("import");
        let mut d = Driver::open(dir);
        // A frame with the pointer moving over the chart (crosshair, legend).
        let per_frame = |d: &mut Driver| {
            let n = 120;
            let t = Instant::now();
            for k in 0..n {
                let p = d.at(0.3 + 0.4 * (k % 20) as f32 / 20.0, 0.5);
                d.frame(vec![Event::PointerMoved(p)]);
            }
            t.elapsed() / n
        };
        per_frame(&mut d);
        let one = per_frame(&mut d);
        let indices: Vec<_> = d
            .app
            .indices
            .defs
            .iter()
            .filter(|d| d.ready())
            .take(10)
            .map(|d| d.symbol())
            .collect();
        assert!(!indices.is_empty(), "the export has custom indices");
        let mut opened = Vec::new();
        for s in &indices {
            let t = Instant::now();
            d.app.new_workspace();
            d.app.modal = None;
            d.app.open_symbol(s.clone());
            d.wait(|a| !a.chart.bars.is_empty());
            opened.push(t.elapsed());
        }
        per_frame(&mut d);
        let many = per_frame(&mut d);
        // Hidden ones hold only their saved state: one live layout.
        let live = d.app.ws.list.iter().filter(|w| w.saved.is_none()).count();
        assert_eq!(live, 1);
        let mut switches = Vec::new();
        for i in 0..d.app.ws.list.len() {
            let t = Instant::now();
            d.app.switch_workspace(i);
            d.wait(|a| !a.chart.bars.is_empty() || a.chart.symbol.id.is_empty());
            switches.push(t.elapsed());
        }
        let slowest = switches.iter().max().unwrap();
        let avg = switches.iter().sum::<std::time::Duration>() / switches.len() as u32;
        eprintln!(
            "PERF workspaces {} | frame with 1: {one:?}, with {}: {many:?} | open each: {opened:?} | switch avg {avg:?}, slowest {slowest:?}",
            d.app.ws.list.len(),
            d.app.ws.list.len()
        );
        assert!(
            many.as_secs_f64() < one.as_secs_f64() * 1.5 + 0.002,
            "a frame costs the same with many workspaces: {one:?} vs {many:?}"
        );
        assert_eq!(d.app.panics, 0);
    }

    /// The button under the price pane's legend folds its indicator rows
    /// away and brings them back; the chart remembers which.
    #[test]
    fn the_legend_collapses_and_expands() {
        let mut d = Driver::new("legend-toggle");
        for id in ["sma", "ema", "bb"] {
            d.app.add_study(opentern_series::builtins::by_id(id).unwrap());
        }
        for _ in 0..3 {
            d.frame(vec![]);
        }
        let cid = d.app.chart.id;
        let uids: Vec<u64> = d.app.chart.studies.iter().map(|s| s.uid).collect();
        let shown = |d: &Driver| {
            uids.iter()
                .filter(|u| d.ctx.read_response(egui::Id::new(("legend-title", cid, **u))).is_some())
                .count()
        };
        assert_eq!(shown(&d), uids.len());
        let toggle = |d: &Driver| {
            d.ctx
                .read_response(egui::Id::new(("legend-toggle", cid)))
                .expect("the collapse button")
                .rect
        };
        // It sits under the last row.
        let last = d
            .ctx
            .read_response(egui::Id::new(("legend-title", cid, *uids.last().unwrap())))
            .unwrap()
            .rect;
        assert!(toggle(&d).top() >= last.bottom(), "{:?} over {last:?}", toggle(&d));

        d.click(toggle(&d).center());
        for _ in 0..20 {
            d.frame(vec![]);
        }
        assert!(d.app.chart.legend_collapsed);
        assert_eq!(shown(&d), 0, "rows still shown");
        // The button waits right under the symbol's row.
        let title = d.text_rect("BTCUSDT · 1h · BINANCE").unwrap();
        let under = toggle(&d).top() - title.bottom();
        assert!((0.0..12.0).contains(&under), "{under} below the symbol");
        assert!(d.app.chart.state().legend_collapsed, "not saved with the chart");
        // The indicators themselves stay on the chart.
        assert_eq!(d.app.chart.studies.len(), uids.len());

        d.click(toggle(&d).center());
        for _ in 0..20 {
            d.frame(vec![]);
        }
        assert!(!d.app.chart.legend_collapsed);
        assert_eq!(shown(&d), uids.len());
    }

    /// More indicators on the price pane than its legend has room for: the
    /// rows stop inside the pane and the last says how many more, opening
    /// the Object tree.
    #[test]
    fn a_full_legend_ends_in_n_more() {
        let mut d = Driver::new("legend-more");
        let overlays: Vec<_> = opentern_series::builtins::all()
            .iter()
            .filter(|m| m.placement == opentern_series::study::Placement::Overlay)
            .take(30)
            .collect();
        for m in &overlays {
            d.app.add_study(m);
        }
        for _ in 0..5 {
            d.frame(vec![]);
        }
        let cid = d.app.chart.id;
        let main = d.app.chart.panes[0].id;
        let mut rows = Vec::new();
        let mut more = None;
        for s in d.app.chart.studies.iter().filter(|s| s.pane == main) {
            if let Some(r) = d.ctx.read_response(egui::Id::new(("legend-title", cid, s.uid))) {
                rows.push(r.rect);
            }
            if let Some(r) = d.ctx.read_response(egui::Id::new(("legend-more", cid, s.uid))) {
                more = Some(r.rect);
            }
        }
        let more = more.expect("an \"N more\" row");
        let plot = d.app.chart_ui.main_rect;
        assert!(rows.len() > 3, "{} rows shown", rows.len());
        assert!(rows.len() < overlays.len(), "every row shown in a {plot:?} pane");
        for r in rows.iter().chain([&more]) {
            assert!(r.bottom() <= plot.bottom(), "{r:?} below the pane {plot:?}");
        }
        d.click(more.center());
        d.wait(|a| a.layout.widget == Some(crate::shell::Widget::ObjectTree));
        assert_eq!(d.app.panics, 0);
    }

    /// Every built-in on one chart at once: nothing panics, frames stay
    /// quick, every pane gets room, and each study's values are exactly
    /// what it gives on its own (no study disturbs another).
    #[test]
    fn every_builtin_on_one_chart_draws_and_computes_as_alone() {
        let mut d = Driver::new("every-builtin");
        let all = opentern_series::builtins::all();
        for m in all {
            d.app.add_study(m);
        }
        let started = std::time::Instant::now();
        for _ in 0..20 {
            d.frame(vec![]);
        }
        let per_frame = started.elapsed() / 20;
        assert_eq!(d.app.panics, 0);
        // A new chart starts with Volume on it.
        assert!(d.app.chart.studies.len() > all.len());
        // Generous: a debug build on a busy test machine.
        assert!(per_frame < Duration::from_millis(250), "{per_frame:?} a frame");

        let c = &d.app.chart;
        let n = c.bars.len();
        let sess = opentern_series::study::sessions(&c.bars, c.tf, &c.sym_tz);
        let mut wrong = Vec::new();
        for s in &c.studies {
            let mut alone = opentern_series::study::Instance::new(s.meta(), &s.inst.inputs);
            alone.recompute(&c.bars, &sess, c.tf);
            let got = &s.inst.out.plots;
            if got.len() != alone.out.plots.len() || got.iter().any(|p| p.len() != n) {
                wrong.push(format!("{}: {} plots", s.meta().id, got.len()));
                continue;
            }
            for (k, (a, b)) in got.iter().zip(&alone.out.plots).enumerate() {
                if let Some(i) = (0..n).find(|&i| !((a[i].is_nan() && b[i].is_nan()) || a[i] == b[i])) {
                    wrong.push(format!("{} plot {k} bar {i}: {} vs {}", s.meta().id, a[i], b[i]));
                    break;
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");

        // Each pane, however many, has some height.
        let panes = d.app.chart.panes.len();
        assert!(panes > 10, "{panes} panes");
        assert!(d.app.chart.panes.iter().all(|p| p.weight > 0.0));
    }

    /// The Alerts panel titles each alert by its message, its ticker leading
    /// the condition below; one without a message keeps the ticker as title.
    #[test]
    fn alerts_are_titled_by_their_message() {
        use opentern_engine::alerts::{Alert, Condition, Op};
        let mut d = Driver::new("alert-titles");
        d.app.layout.widget = Some(crate::shell::Widget::Alerts);
        for (message, value) in [("Breakout: check the volume\nsecond line", 80000.0), ("", 70000.0)] {
            d.app.save_alert(Alert {
                symbol: "BINANCE:BTCUSDT".into(),
                message: message.into(),
                condition: Condition::Price {
                    op: Op::Crossing,
                    value,
                },
                active: true,
                ..Alert::default()
            });
        }
        for _ in 0..10 {
            d.frame(vec![]);
        }
        let texts = d.texts();
        assert!(texts.iter().any(|s| s == "Breakout: check the volume"), "{texts:?}");
        assert!(!texts.iter().any(|s| s.contains("second line")), "only the first line");
        assert!(texts.iter().any(|s| s == "BTCUSDT price crossing 80000"), "{texts:?}");
        assert!(texts.iter().any(|s| s == "BTCUSDT"), "no message: the ticker");
        assert!(texts.iter().any(|s| s == "Price crossing 70000"), "{texts:?}");
    }

    /// The Alerts panel's history button shows what fired, and back.
    #[test]
    fn alert_history_is_in_the_alerts_panel() {
        use crate::icons::ph;
        let mut d = Driver::new("alert-history");
        d.app.layout.widget = Some(crate::shell::Widget::Alerts);
        for _ in 0..30 {
            d.frame(vec![]);
        }
        assert!(!d.texts().iter().any(|s| s == "Alerts log"), "no bottom tab");
        let button = d.text_rects(ph::CLOCK_COUNTER_CLOCKWISE)[0];
        d.click(button.center());
        assert!(d.app.alerts.history);
        assert!(d.texts().iter().any(|s| s == "Nothing has fired yet"));
        d.app.alerts.log.push(crate::alerts::Fired {
            alert_id: 1,
            name: "BTC breakout".into(),
            symbol: "BINANCE:BTCUSDT".into(),
            time: 1_764_000_000_000,
            message: "Check the volume".into(),
        });
        let texts = d.texts();
        assert!(texts.iter().any(|s| s == "BTC breakout"));
        assert!(texts.iter().any(|s| s == "Check the volume"));
        let button = d.text_rects(ph::CLOCK_COUNTER_CLOCKWISE)[0];
        d.click(button.center());
        assert!(!d.app.alerts.history);
    }

    const STRATEGY: &str = "//@version=6\nstrategy(\"EMA Cross\", overlay=true)\nf = ta.ema(close, input.int(9, \"Fast\"))\ns = ta.ema(close, input.int(21, \"Slow\"))\nif ta.crossover(f, s)\n    strategy.entry(\"Long\", strategy.long)\nif ta.crossunder(f, s)\n    strategy.entry(\"Short\", strategy.short)\n";
}

#[cfg(test)]
mod hidden {
    use super::Driver;
    use std::time::{Duration, Instant};

    /// While the window is minimized eframe draws nothing and runs only the
    /// logic pass: prices still reach the chart (and alerts see them), so
    /// nothing piles up for the window's return.
    #[test]
    fn prices_keep_coming_with_only_the_logic_pass() {
        let mut d = Driver::new("hidden-logic");
        for _ in 0..3 {
            d.frame(vec![]);
        }
        let ctx = d.ctx.clone();
        let before = d.app.chart.moved_ago();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            d.app.run_logic(&ctx);
            if d.app.chart.moved_ago() < before {
                break;
            }
            assert!(Instant::now() < deadline, "no price arrived without frames");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
