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
/// scripts/make-icons.py). The development copy's is blue
/// (`theme::dev_blue`).
pub(crate) fn window_icon() -> std::sync::Arc<egui::IconData> {
    static ICON: std::sync::OnceLock<std::sync::Arc<egui::IconData>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let mut icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-512.png")).unwrap_or_default();
        crate::theme::dev_blue(&mut icon.rgba);
        std::sync::Arc::new(icon)
    })
    .clone()
}

impl App {
    /// Opens a chart in a new window: as the layout's "New charts" says
    /// (the active one whole, unless it's set to a blank one).
    pub(crate) fn open_chart_window(&mut self) {
        let chart = self.new_chart();
        self.slots.push(Some(Slot::new(chart)));
        self.multi.windows.push(ChartWindow {
            key: crate::chart::new_session_id(),
            rect: None,
            maximized: false,
            opened: (None, false),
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
            || self.interval_menu.is_some()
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
            let builder = builder(&w, title);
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
        if i == self.active {
            self.charts_were_drawn(ui.painter(), full);
        }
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
        self.theme.finish(&ctx);
        // Where it is, saved with the layout.
        let w = &mut self.multi.windows[k];
        let (rect, maximized) = ui.input(|inp| kept(inp.viewport(), (w.rect, w.maximized)));
        if (rect, maximized) != (w.rect, w.maximized) {
            w.rect = rect;
            w.maximized = maximized;
            self.multi.changed += 1;
        }
        ui.input(|inp| inp.viewport().close_requested())
    }
}

/// A chart window's builder: only where it opened, never where it is now
/// (see `ChartWindow::opened`).
pub(crate) fn builder(w: &ChartWindow, title: String) -> ViewportBuilder {
    let builder = ViewportBuilder::default()
        .with_title(title)
        .with_app_id(opentern_core::app_name())
        .with_min_inner_size([480.0, 320.0])
        .with_icon(window_icon());
    let (rect, maximized) = w.opened;
    let builder = match rect {
        Some([x, y, wd, ht]) => builder.with_position([x, y]).with_inner_size([wd, ht]),
        None => builder.with_inner_size([960.0, 620.0]),
    };
    builder.with_maximized(maximized)
}

/// What to save of a window: its normal place (outer position, inner size)
/// and whether it's maximized. While it's maximized, minimized or
/// fullscreen the place it had before is kept, so it opens back at its
/// normal size; minimized or fullscreen, so is whether it was maximized.
pub(crate) fn kept(info: &egui::ViewportInfo, was: (Option<[f32; 4]>, bool)) -> (Option<[f32; 4]>, bool) {
    let aside = info.minimized.unwrap_or(false) || info.fullscreen.unwrap_or(false);
    let maximized = if aside { was.1 } else { info.maximized.unwrap_or(false) };
    let now = info.outer_rect.filter(|_| !aside && !maximized).map(|r| {
        let inner = info.inner_rect.unwrap_or(r);
        [r.left(), r.top(), inner.width(), inner.height()]
    });
    // Changes under a point are noise.
    let rect = match (now, was.0) {
        (Some(n), Some(w)) if n.iter().zip(w).all(|(a, b)| (a - b).abs() < 1.0) => Some(w),
        (Some(n), _) => Some(n),
        (None, w) => w,
    };
    (rect, maximized)
}

#[cfg(test)]
mod tests {
    use super::{builder, kept};
    use crate::drive::Driver;
    use crate::multi::ChartWindow;
    use egui::{Rect, ViewportInfo, pos2, vec2};

    fn info(at: [f32; 4], maximized: bool, minimized: bool, fullscreen: bool) -> ViewportInfo {
        let r = Rect::from_min_size(pos2(at[0], at[1]), vec2(at[2], at[3]));
        ViewportInfo {
            outer_rect: Some(r),
            inner_rect: Some(r),
            maximized: Some(maximized),
            minimized: Some(minimized),
            fullscreen: Some(fullscreen),
            ..Default::default()
        }
    }

    /// Issue #74: a maximized window keeps its normal place to come back
    /// to, and so does one minimized or fullscreen from maximized.
    #[test]
    fn a_maximized_window_keeps_its_normal_place() {
        let normal = Some([100.0, 80.0, 960.0, 620.0]);
        let screen = [-8.0, -8.0, 1936.0, 1048.0];
        assert_eq!(kept(&info(screen, true, false, false), (normal, false)), (normal, true));
        assert_eq!(kept(&info(screen, false, true, false), (normal, true)), (normal, true));
        assert_eq!(kept(&info(screen, false, false, true), (normal, true)), (normal, true));
        // Restored: where it is now.
        let moved = [300.0, 200.0, 800.0, 500.0];
        assert_eq!(
            kept(&info(moved, false, false, false), (normal, true)),
            (Some(moved), false)
        );
        // Less than a point off isn't a change.
        let nudged = [100.4, 80.0, 960.0, 620.3];
        assert_eq!(
            kept(&info(nudged, false, false, false), (normal, false)),
            (normal, false)
        );
    }

    /// The window is built from where it opened only: where it is now
    /// must never reach egui, or a maximized window is moved to its own
    /// maximized place and can't be restored (issue #74).
    #[test]
    fn a_chart_windows_builder_ignores_where_it_is() {
        let mut w = ChartWindow {
            key: 1,
            rect: Some([100.0, 80.0, 960.0, 620.0]),
            maximized: false,
            opened: (Some([100.0, 80.0, 960.0, 620.0]), false),
        };
        let first = builder(&w, "BTCUSDT · 1h".into());
        w.rect = Some([-8.0, -8.0, 1936.0, 1048.0]);
        w.maximized = true;
        assert_eq!(builder(&w, "BTCUSDT · 1h".into()), first);
        // Saved maximized, it opens maximized.
        w.opened = (w.opened.0, true);
        assert_eq!(builder(&w, "BTCUSDT · 1h".into()).maximized, Some(true));
    }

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

    /// Issue #100: with one chart in the grid, a window's chart still
    /// follows it in time, and leads it when scrolled on its own (a wheel
    /// over a window that hasn't the focus).
    #[test]
    fn a_window_syncs_time_with_a_single_chart_grid() {
        let mut d = Driver::new("chart-window-time-sync");
        d.app.multi.sync.time = true;
        d.wait(|a| !a.chart.bars.is_empty());
        d.app.open_chart_window();
        d.wait(|a| a.slots[1].as_ref().is_some_and(|s| !s.chart.bars.is_empty()));
        d.app.each_chart(|a| {
            a.close_chart_data();
            a.chart.id = crate::chart::new_session_id();
        });
        let bars = d.app.chart.bars.clone();
        d.app.with_slot(1, |a| a.chart.bars = bars.clone());
        d.frame(vec![]);
        let right = |d: &mut Driver, i| d.app.with_slot(i, |a| a.chart.view.right).unwrap();
        d.app.with_slot(0, |a| a.chart.view.right = 300.0);
        d.frame(vec![]);
        assert!((right(&mut d, 1) - 300.0).abs() < 1e-6, "the window follows the grid");
        d.frame(vec![]);
        d.app.with_slot(1, |a| a.chart.view.right = 250.0);
        d.frame(vec![]);
        assert!((right(&mut d, 0) - 250.0).abs() < 1e-6, "the grid follows the window");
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

    /// The interval in a chart's legend opens the intervals menu: in a
    /// grid it changes the chart clicked, in a window the window's chart.
    #[test]
    fn the_legends_interval_changes_its_chart() {
        use opentern_core::Timeframe;
        let mut d = Driver::new("legend-interval");
        d.frame(vec![]);
        d.app.set_grid(crate::multi::Grid::TwoCols);
        d.wait(|a| a.slots[1].as_ref().is_some_and(|s| !s.chart.bars.is_empty()));
        for _ in 0..3 {
            d.frame(vec![]);
        }
        let first = d.app.chart.tf;
        // Chart `i`'s legend interval, then the `tf` row.
        let pick = |d: &mut Driver, i: usize, tf: &str| {
            let tf = Timeframe::parse(tf).unwrap();
            let chart = d.app.with_slot(i, |a| a.chart.id).unwrap();
            let at = d
                .ctx
                .read_response(egui::Id::new(("legend-tf", chart)))
                .expect("the legend's interval")
                .rect;
            d.click(at.center());
            assert!(d.app.interval_menu.is_some(), "the menu opens");
            let row = d
                .text_rect(&crate::shell::interval_name_for_tests(tf))
                .expect("the interval's row");
            d.click(row.center());
            assert!(d.app.interval_menu.is_none(), "a pick closes it");
            assert_eq!(d.app.active, i, "the chart clicked is the active one");
            assert_eq!(d.app.chart.tf, tf);
        };
        // The grid's second chart, not the active one.
        pick(&mut d, 1, "4h");
        assert_eq!(
            d.app.slots[0].as_ref().unwrap().chart.tf,
            first,
            "the other chart keeps its own"
        );
        // A chart in its own window.
        d.app.open_chart_window();
        d.wait(|a| a.slots[2].as_ref().is_some_and(|s| !s.chart.bars.is_empty()));
        for _ in 0..3 {
            d.frame(vec![]);
        }
        pick(&mut d, 2, "1D");
        assert_eq!(
            d.app.slots[1].as_ref().unwrap().chart.tf,
            Timeframe::parse("4h").unwrap()
        );
    }

    /// A second click on the legend's interval closes its menu (the press
    /// used to close it and the click open it again).
    #[test]
    fn the_legends_interval_toggles_its_menu() {
        let mut d = Driver::new("legend-interval-toggle");
        d.wait(|a| !a.chart.bars.is_empty());
        for _ in 0..3 {
            d.frame(vec![]);
        }
        let at = d
            .ctx
            .read_response(egui::Id::new(("legend-tf", d.app.chart.id)))
            .expect("the legend's interval")
            .rect;
        d.click(at.center());
        assert!(d.app.interval_menu.is_some(), "the menu opens");
        d.click(at.center());
        assert!(d.app.interval_menu.is_none(), "a second click closes it");
        d.click(at.center());
        assert!(d.app.interval_menu.is_some(), "and a third opens it again");
        assert_eq!(d.app.panics, 0);
    }
}
