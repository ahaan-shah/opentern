//! Chart snapshots (TradingView's camera button): the charts' area of the
//! window as a PNG, saved under `<workspace>/snapshots/` or copied.

use crate::app::App;
use crate::i18n::nt;
use crate::icons::ph;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Snap {
    Save,
    Copy,
    /// For the agent's `snapshot` tool: kept as a base64 PNG.
    Agent,
}

/// What came of a picture the agent asked for.
#[derive(Clone, Debug)]
pub enum Taken {
    /// For it to look at: a PNG in base64.
    Png(String),
    Saved(std::path::PathBuf),
    Copied,
    Failed(String),
}

/// The agent's picture of the charts, and only the charts: read back right
/// after they're drawn, before anything over them is. Behind a tab, a fold
/// or a page they're drawn beneath the desk for it (`charts_beneath`).
#[derive(Clone)]
pub(crate) struct Shot {
    /// Where they were drawn, and for how many frames in the same place.
    rect: egui::Rect,
    still: u32,
    ppp: f32,
    asked: bool,
    since: std::time::Instant,
    read: Read,
}

impl Default for Shot {
    fn default() -> Shot {
        Shot {
            rect: egui::Rect::NOTHING,
            still: 0,
            ppp: 1.0,
            asked: false,
            since: std::time::Instant::now(),
            read: Read::default(),
        }
    }
}

/// How long a picture waits for a chart's bars.
const FOR_BARS: std::time::Duration = std::time::Duration::from_secs(3);

/// The picture of a window that isn't the main one, once it's drawn.
#[derive(Clone, Default)]
pub(crate) struct Read(std::sync::Arc<std::sync::Mutex<Option<egui::ColorImage>>>);

impl Read {
    fn take(&self) -> Option<egui::ColorImage> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// eframe only takes the main window's screenshot: the others' pixels
    /// are read back at the end of a frame, after everything is drawn.
    fn ask(&self, ctx: &egui::Context) {
        let last = egui::LayerId::new(egui::Order::Debug, egui::Id::new("snapshot-read"));
        self.ask_on(&ctx.layer_painter(last));
    }

    /// The window's pixels with what `painter` has drawn so far.
    fn ask_on(&self, painter: &egui::Painter) {
        let ctx = painter.ctx();
        if crate::app::headless() {
            // (Nothing is drawn there: the right size, all of one colour.)
            let size = ctx.content_rect().size() * ctx.pixels_per_point();
            let size = [size.x.round() as usize, size.y.round() as usize];
            let blank = egui::ColorImage::filled(size, egui::Color32::BLACK);
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(blank);
            return;
        }
        use eframe::glow::HasContext as _;
        let to = self.0.clone();
        let read = eframe::egui_glow::CallbackFn::new(move |info, painter| {
            let [w, h] = info.screen_size_px;
            let mut px = vec![0u8; w as usize * h as usize * 4];
            // SAFETY: the buffer has room for every pixel of the window,
            // four bytes each, and the context is this window's.
            unsafe {
                painter.gl().read_pixels(
                    0,
                    0,
                    w as i32,
                    h as i32,
                    eframe::glow::RGBA,
                    eframe::glow::UNSIGNED_BYTE,
                    eframe::glow::PixelPackData::Slice(Some(&mut px)),
                );
            }
            // GL's rows start at the bottom.
            let rows = px.chunks_exact(w.max(1) as usize * 4).rev();
            let pixels = rows.flat_map(|r| r.as_chunks::<4>().0);
            let pixels = pixels.map(|&[r, g, b, _]| egui::Color32::from_rgb(r, g, b)).collect();
            let image = egui::ColorImage::new([w as usize, h as usize], pixels);
            *to.lock().unwrap_or_else(|e| e.into_inner()) = Some(image);
        });
        // (Never clipped away: it reads the whole window.)
        let all = painter.with_clip_rect(ctx.content_rect());
        all.add(egui::PaintCallback {
            rect: ctx.content_rect(),
            callback: std::sync::Arc::new(read),
        });
        ctx.request_repaint();
    }
}

impl App {
    /// Asks the window for a screenshot; the chart area is cut from it
    /// when it arrives (next frame or so).
    pub fn take_snapshot(&mut self, kind: Snap) {
        self.snap = Some(kind);
        self.shot = None;
        self.snap_desk = false;
        if self.desks.who.is_some() {
            self.snap_read = Read::default();
            self.egui_ctx.request_repaint();
            return;
        }
        self.egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        self.egui_ctx.request_repaint();
    }

    /// A picture of the charts alone, whatever is over them (`Shot`).
    pub(crate) fn snapshot_charts(&mut self, kind: Snap) {
        self.snap = Some(kind);
        self.shot = Some(Shot::default());
        self.egui_ctx.request_repaint();
    }

    /// A picture of the whole desk as it's seen, for the agent.
    pub(crate) fn snapshot_desk(&mut self, kind: Snap) {
        self.take_snapshot(kind);
        self.snap_desk = true;
        if crate::app::headless() {
            self.snap_read = Read::default();
        }
    }

    /// The charts were just drawn in `rect`: their picture is due.
    pub(crate) fn charts_were_drawn(&mut self, painter: &egui::Painter, rect: egui::Rect) {
        let ctx = painter.ctx().clone();
        let faded = self.desks.faded_in(&ctx) >= 1.0 || self.desks.beneath;
        let bars = !self.chart.bars.is_empty() || self.chart.symbol.ticker().is_empty();
        let main = self.desks.who.is_none() && ctx.viewport_id() == egui::ViewportId::ROOT;
        let Some(s) = self.shot.as_mut().filter(|s| !s.asked) else {
            return;
        };
        ctx.request_repaint();
        s.still = if s.rect == rect { s.still + 1 } else { 0 };
        (s.rect, s.ppp) = (rect, ctx.pixels_per_point());
        // Not while a drawer slides or the desk fades in.
        if s.still < 3 || !faded || !(bars || s.since.elapsed() > FOR_BARS) {
            return;
        }
        s.asked = true;
        if self.theme.gl || crate::app::headless() {
            s.read.ask_on(painter);
        } else if main {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
    }

    /// Draws the charts beneath the desk while a picture of them is due and
    /// something has their place. The desk is drawn over them as ever:
    /// nothing on it moves. (Without OpenGL there's no reading what's
    /// beneath, so they show over it for the moment that takes.)
    pub(crate) fn charts_beneath(&mut self, ui: &mut egui::Ui, t: &crate::theme::Theme) {
        let pass = ui.ctx().cumulative_pass_nr();
        if self.shot.is_none()
            || self.active_in_window()
            || self.favbar.charts_pass + 1 >= pass
            || self.covered(crate::desk::Piece::Charts).is_none()
        {
            return;
        }
        let area = self.desks.area;
        let (grid, drawn) = (self.grid_rect, self.favbar.charts_pass);
        // As big as they last were, so their view stays as it was too.
        let there = area.expand(1.0).contains_rect(grid) && grid.width() > 240.0 && grid.height() > 160.0;
        let rect = if there { grid } else { area };
        self.desks.beneath = true;
        let draw = |app: &mut App, ui: &mut egui::Ui| {
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt("charts-beneath").max_rect(rect));
            child.set_clip_rect(rect);
            child.painter().rect_filled(rect, egui::CornerRadius::ZERO, t.bg);
            child.visuals_mut().disabled_alpha = 1.0;
            child.disable();
            app.chart_grid(&mut child, t);
        };
        if self.theme.gl || crate::app::headless() {
            draw(self, ui);
        } else {
            egui::Area::new(egui::Id::new("charts-over"))
                .order(egui::Order::Debug)
                .fixed_pos(rect.min)
                .interactable(false)
                .show(ui.ctx(), |ui| draw(self, ui));
        }
        self.desks.beneath = false;
        (self.grid_rect, self.favbar.charts_pass) = (grid, drawn);
    }

    /// What the agent hears of the picture it asked for.
    fn picture_taken(&mut self, what: Taken) {
        if self
            .claude
            .waiting
            .iter()
            .any(|w| matches!(w.wait, crate::claude::control::Wait::Snapshot { .. }))
        {
            self.claude.picture = Some(what);
            self.egui_ctx.request_repaint();
        }
    }

    pub(crate) fn poll_snapshot(&mut self, ctx: &egui::Context) {
        let Some(kind) = self.snap else { return };
        let screenshot = || {
            ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            })
        };
        let image = if let Some(s) = &self.shot {
            match s.asked {
                true => s.read.take().map(std::sync::Arc::new).or_else(screenshot),
                false => None,
            }
        } else if self.desks.who.is_some() || (self.snap_desk && crate::app::headless()) {
            let read = self.snap_read.take().map(std::sync::Arc::new);
            if read.is_none() && self.desks.faded_in(ctx) >= 1.0 {
                self.snap_read.ask(ctx);
            }
            read
        } else {
            screenshot()
        };
        let Some(image) = image else { return };
        self.snap = None;
        // With no chart to be seen, the picture is of the desk (as is the
        // agent's when it's not of the charts).
        let (charts, r, ppp) = match self.shot.take() {
            Some(s) => (true, s.rect, s.ppp),
            None => {
                let charts = !self.snap_desk && (self.charts_drawn(ctx) || self.overview_open());
                let r = if charts { self.grid_rect } else { self.desks.area };
                (charts, r, ctx.pixels_per_point())
            }
        };
        let [w, h] = image.size;
        let x0 = ((r.left() * ppp).round().max(0.0) as usize).min(w);
        let y0 = ((r.top() * ppp).round().max(0.0) as usize).min(h);
        let x1 = ((r.right() * ppp).round() as usize).clamp(x0, w);
        let y1 = ((r.bottom() * ppp).round() as usize).clamp(y0, h);
        let (cw, ch) = (x1 - x0, y1 - y0);
        if cw == 0 || ch == 0 {
            return self.picture_taken(Taken::Failed("there was nothing to picture".into()));
        }
        let mut pixels = Vec::with_capacity(cw * ch);
        for y in y0..y1 {
            pixels.extend_from_slice(&image.pixels[y * w + x0..y * w + x1]);
        }
        let crop = egui::ColorImage::new([cw, ch], pixels);
        match kind {
            Snap::Agent => {
                // One image pixel per point keeps the picture (and its
                // tokens) small; it's still sharp enough to read.
                let img = downscale(&crop, ppp.round().max(1.0) as usize);
                self.picture_taken(match png_bytes(&img) {
                    Ok(b) => Taken::Png(base64_of(&b)),
                    Err(e) => Taken::Failed(e),
                });
            }
            Snap::Copy => {
                ctx.copy_image(crop);
                self.picture_taken(Taken::Copied);
                self.notify(ph::CAMERA, nt!("Snapshot copied"), nt!("Paste it anywhere."), None);
            }
            Snap::Save => match self.save_png(&crop, charts) {
                Ok(path) => {
                    self.picture_taken(Taken::Saved(path.clone()));
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    self.notify(ph::CAMERA, nt!("Snapshot saved"), &name, Some(path));
                }
                Err(e) => {
                    self.picture_taken(Taken::Failed(e.clone()));
                    self.notify(ph::CAMERA, nt!("Couldn't save the snapshot"), &e, None);
                }
            },
        }
    }

    pub(crate) fn save_png(&self, img: &egui::ColorImage, charts: bool) -> Result<std::path::PathBuf, String> {
        let what = if charts {
            format!("{}_{}", self.chart.symbol.ticker(), self.chart.tf.label())
        } else {
            self.desks.list[self.desks.current].title()
        };
        write_png(&self.snapshots_dir(), &what, img)
    }
}

/// Saves a picture in `dir`, named after what it's of and the time.
fn write_png(dir: &std::path::Path, what: &str, img: &egui::ColorImage) -> Result<std::path::PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let now = jiff::Zoned::now();
    let name = format!(
        "{}_{}.png",
        what.replace(['/', '\\', ':', ' ', '*', '?', '"', '<', '>', '|'], "-"),
        now.strftime("%Y-%m-%d_%H-%M-%S")
    );
    let path = dir.join(name);
    std::fs::write(&path, png_bytes(img)?).map_err(|e| e.to_string())?;
    Ok(path)
}

fn base64_of(b: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(b)
}

/// Every `k`th pixel, averaged over its k×k block.
fn downscale(img: &egui::ColorImage, k: usize) -> egui::ColorImage {
    if k <= 1 {
        return img.clone();
    }
    let [w, h] = img.size;
    let (nw, nh) = (w / k, h / k);
    let mut out = Vec::with_capacity(nw * nh);
    for y in 0..nh {
        for x in 0..nw {
            let mut sum = [0u32; 4];
            for dy in 0..k {
                for dx in 0..k {
                    let c = img.pixels[(y * k + dy) * w + x * k + dx].to_array();
                    for i in 0..4 {
                        sum[i] += c[i] as u32;
                    }
                }
            }
            let n = (k * k) as u32;
            out.push(egui::Color32::from_rgba_premultiplied(
                (sum[0] / n) as u8,
                (sum[1] / n) as u8,
                (sum[2] / n) as u8,
                (sum[3] / n) as u8,
            ));
        }
    }
    egui::ColorImage::new([nw, nh], out)
}

/// An image as PNG bytes.
fn png_bytes(img: &egui::ColorImage) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    let [w, h] = img.size;
    {
        let mut enc = png::Encoder::new(&mut buf, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        let data: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
        writer.write_image_data(&data).map_err(|e| e.to_string())?;
    }
    Ok(buf)
}
