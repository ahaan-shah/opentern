//! Charts in their own windows, to put on another monitor. Each is a full
//! chart: its slot sits after the grid's (`multi.rs`), so data, scripts,
//! alerts and saving treat it like any other. A click in its window makes
//! it the active chart (the main window's bars and panels then act on it);
//! menus and dialogs show in the window they were opened from. Closing the
//! window closes its chart. They're saved with the layout and come back
//! where they were.
//!
//! egui draws them during the main window's frame: while the main window
//! is minimized (which Windows and macOS report; Linux doesn't), they wait.

use crate::app::App;
use crate::multi::{ChartWindow, Slot};
use egui::{Rect, ViewportBuilder, ViewportId};

/// The app's icon, for the windows' title bars and task bar (made by
/// scripts/make-icons.py). The development copy's is blue, to tell it from
/// the real one.
pub(crate) fn window_icon() -> std::sync::Arc<egui::IconData> {
    static ICON: std::sync::OnceLock<std::sync::Arc<egui::IconData>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let mut icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-512.png")).unwrap_or_default();
        if opentern_core::dev_copy() {
            dev_blue(&mut icon.rgba);
        }
        std::sync::Arc::new(icon)
    })
    .clone()
}

/// The icon's greens as blues: its green and blue channels swapped
/// (#07834A → #074A83), as `scripts/dev-install.sh` does to the launcher's.
fn dev_blue(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(1, 2);
    }
}

impl App {
    /// Opens a copy of the active chart (symbol, interval, indicators,
    /// look) in a new window.
    pub(crate) fn open_chart_window(&mut self) {
        let chart = crate::chart::Chart::from_state(0, self.chart.state());
        self.slots.push(Some(Slot::new(chart)));
        self.multi.windows.push(ChartWindow {
            key: crate::chart::new_session_id(),
            rect: None,
        });
        let i = self.slots.len() - 1;
        self.with_slot(i, |a| {
            a.reload_drawings();
            a.open_chart_data();
        });
        self.multi.changed += 1;
    }

    /// Closes window `k` and its chart. If it was the active chart, the
    /// grid's first one takes over.
    pub(crate) fn close_chart_window(&mut self, k: usize) {
        let i = self.grid_count() + k;
        if i >= self.slots.len() {
            return;
        }
        if self.active == i {
            self.activate(0);
        }
        self.with_slot(i, |a| {
            a.save_drawings_now();
            a.close_chart_data();
        });
        self.slots.remove(i);
        self.multi.windows.remove(k);
        if self.active > i {
            self.active -= 1;
        }
        self.multi.overlay_in = ViewportId::ROOT;
        self.multi.last_view = None;
        self.multi.changed += 1;
    }

    /// Whether a menu or dialog is open (it shows in one window only).
    pub(crate) fn overlay_open(&self) -> bool {
        self.modal.is_some()
            || self.study_menu.is_some()
            || self.compare_menu.is_some()
            || self.price_menu.is_some()
            || self.alert_menu.is_some()
            || self.chart_menu.is_some()
            || self.scale_menu.is_some()
    }

    /// Whether menus and dialogs belong to viewport `vp` this frame.
    pub(crate) fn overlays_here(&self, vp: ViewportId) -> bool {
        self.multi.overlay_in == vp
    }

    /// Every chart window, each in its own OS window (in tests, embedded).
    pub(crate) fn chart_windows(&mut self, ctx: &egui::Context) {
        let mut close = None;
        for k in 0..self.multi.windows.len() {
            let i = self.grid_count() + k;
            let w = self.multi.windows[k].clone();
            let vp = ViewportId::from_hash_of(("chart-window", w.key));
            let title = self
                .with_slot(i, |a| format!("{} · {}", a.chart.symbol.ticker(), a.chart.tf.label()))
                .unwrap_or_default();
            let mut builder = ViewportBuilder::default()
                .with_title(title)
                .with_app_id(opentern_core::app_name())
                .with_min_inner_size([480.0, 320.0]);
            builder = match w.rect {
                Some([x, y, wd, ht]) => builder.with_position([x, y]).with_inner_size([wd, ht]),
                None => builder.with_inner_size([960.0, 620.0]),
            };
            builder = builder.with_icon(window_icon());
            let closed = ctx.show_viewport_immediate(vp, builder, |ui, _class| self.chart_window(ui, i, k, vp));
            if closed {
                close = Some(k);
            }
        }
        if let Some(k) = close {
            self.close_chart_window(k);
        }
    }

    /// One chart window's frame. Returns whether it was asked to close.
    fn chart_window(&mut self, ui: &mut egui::Ui, i: usize, k: usize, vp: ViewportId) -> bool {
        let ctx = ui.ctx().clone();
        let t = self.t();
        let full = ui.max_rect();
        ui.painter().rect_filled(full, egui::CornerRadius::ZERO, t.bg);
        // A press here makes its chart the active one.
        let pressed = ui.input(|inp| inp.pointer.any_pressed());
        if pressed && i != self.active && !self.overlay_open() {
            self.activate(i);
        }
        let had = self.overlay_open();
        // Typing goes to its chart (symbol search, `/`, shortcuts).
        if i == self.active {
            self.shortcuts(&ctx);
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(full.shrink(1.0)));
        child.set_clip_rect(full);
        self.with_slot(i, |a| a.chart_area_in(&mut child, &t));
        if !had && self.overlay_open() {
            self.multi.overlay_in = vp;
        }
        if i == self.active {
            // The drawing bar over this window's chart (not placed around
            // the main window's favourites bar).
            let (grid, fav) = (self.grid_rect, self.favbar.at.bar);
            self.grid_rect = full;
            self.favbar.at.bar = Rect::NOTHING;
            self.favbar.charts_pass = ctx.cumulative_pass_nr();
            self.drawing_bar(&ctx);
            self.grid_rect = grid;
            self.favbar.at.bar = fav;
        }
        if self.overlays_here(vp) {
            self.overlays(&ctx);
        }
        // Where it is, saved with the layout.
        let rect = ui.input(|inp| inp.viewport().outer_rect).map(|r| {
            let inner = ui.input(|inp| inp.viewport().inner_rect).unwrap_or(r);
            [r.left(), r.top(), inner.width(), inner.height()]
        });
        if let Some(r) = rect
            && self.multi.windows[k]
                .rect
                .is_none_or(|was| was.iter().zip(r).any(|(a, b)| (a - b).abs() >= 1.0))
        {
            self.multi.windows[k].rect = Some(r);
            self.multi.changed += 1;
        }
        ui.input(|inp| inp.viewport().close_requested())
    }
}

#[cfg(test)]
mod tests {
    use crate::drive::Driver;

    /// A chart opened in its own window gets its own data, stays out of the
    /// grid, is saved with the layout and comes back from it, can be the
    /// active chart, survives a change of grid, and closes with its window.
    #[test]
    fn a_chart_window_lives_beside_the_grid() {
        let mut d = Driver::new("chart-window");
        d.frame(vec![]);
        let symbol = d.app.chart.symbol.id.clone();
        d.app.open_chart_window();
        assert_eq!(d.app.multi.windows.len(), 1);
        assert_eq!(d.app.grid_count(), 1);
        assert_eq!(d.app.chart_count(), 2);
        d.wait(|a| a.slots[1].as_ref().is_some_and(|s| !s.chart.bars.is_empty()));
        assert_eq!(
            d.app.slots[1].as_ref().unwrap().chart.symbol.id,
            symbol,
            "a copy of the chart"
        );
        for _ in 0..3 {
            d.frame(vec![]);
        }
        // Saved with the layout, apart from the grid's charts.
        let l = d.app.layout_state();
        assert_eq!(l.charts.len(), 1);
        assert_eq!(l.windows.len(), 1);
        // The window's chart can be the active one; the grid's own chart
        // is still the one in the grid.
        d.app.activate(1);
        assert!(d.app.active_in_window());
        d.frame(vec![]);
        let l = d.app.layout_state();
        assert_eq!(l.active, 0, "saved active in the grid");
        // A bigger grid keeps the window after its charts.
        d.app.set_grid(crate::multi::Grid::TwoCols);
        assert_eq!(d.app.grid_count(), 2);
        assert_eq!(d.app.chart_count(), 3);
        assert!(!d.app.active_in_window());
        d.frame(vec![]);
        // Back from the saved layout: the window too.
        let saved = d.app.layout_state();
        d.app.install_layout(saved);
        assert_eq!(d.app.multi.windows.len(), 1);
        assert_eq!(d.app.grid_count(), 2);
        d.wait(|a| a.slots[2].as_ref().is_some_and(|s| !s.chart.bars.is_empty()));
        // Closing it closes its chart.
        d.app.activate(2);
        d.app.close_chart_window(0);
        assert!(d.app.multi.windows.is_empty());
        assert_eq!(d.app.chart_count(), 2);
        assert!(d.app.active < 2);
        d.frame(vec![]);
    }

    /// Menus open in the window they were opened from.
    #[test]
    fn a_windows_menus_show_there() {
        let mut d = Driver::new("chart-window-menu");
        d.frame(vec![]);
        d.app.open_chart_window();
        d.frame(vec![]);
        d.app.activate(1);
        // A right-click menu opened while the window draws.
        let id = d.app.chart.id;
        d.app.chart_menu = Some((id, egui::pos2(40.0, 40.0), None));
        d.app.multi.overlay_in = egui::ViewportId::ROOT;
        d.frame(vec![]);
        assert!(
            d.app.overlays_here(egui::ViewportId::ROOT),
            "opened from the main window, shown there"
        );
        assert!(d.text_rect(crate::i18n::tr("Open in new window")).is_some());
    }
}
