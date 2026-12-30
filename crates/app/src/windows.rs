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
use crate::desk::Piece;
use crate::i18n::tr;
use crate::multi::{ChartWindow, Slot, WindowBars};
use crate::theme::Theme;
use egui::{Rect, Ui, ViewportBuilder, ViewportId, pos2, vec2};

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
    /// (the active one whole, unless it's set to a blank one), with the
    /// chart toolbar and date ranges its desk has.
    pub(crate) fn open_chart_window(&mut self) {
        let desk = self.arrangement();
        let bars = WindowBars {
            toolbar: desk.has(Piece::ChartBar),
            ranges: desk.has(Piece::RangeBar),
        };
        let chart = self.new_chart();
        self.slots.push(Some(Slot::new(chart)));
        self.multi.windows.push(ChartWindow {
            key: crate::chart::new_session_id(),
            rect: None,
            maximized: false,
            opened: (None, false),
            bars,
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

    /// The window the active chart is in, if it's in one of its own.
    pub(crate) fn active_window(&self) -> Option<usize> {
        let k = self.active.checked_sub(self.grid_count())?;
        (k < self.multi.windows.len()).then_some(k)
    }

    /// Takes a bar off window `k`, or puts it back.
    pub(crate) fn toggle_window_bar(&mut self, k: usize, p: Piece) {
        let bars = &mut self.multi.windows[k].bars;
        let bar = match p {
            Piece::RangeBar => &mut bars.ranges,
            _ => &mut bars.toolbar,
        };
        *bar = !*bar;
        self.multi.changed += 1;
    }

    /// One of window `k`'s bars, the desk's own code on its chart `i`. What
    /// isn't a button has the menu that takes it off.
    fn window_bar(&mut self, ui: &mut Ui, t: &Theme, i: usize, k: usize, p: Piece, rect: Rect) {
        let w = &self.multi.windows[k];
        let (key, bars) = (w.key, w.bars);
        let back = ui.interact(rect, egui::Id::new(("window-bar", key, p)), egui::Sense::click());
        egui::Popup::context_menu(&back).show(|ui| {
            ui.set_width(200.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            if let Some(p) = bar_rows(ui, t, bars) {
                self.toggle_window_bar(k, p);
                ui.close();
            }
        });
        let inner = rect.shrink2(vec2(8.0, 0.0));
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("window-bar", key, p)).max_rect(inner));
        child.set_clip_rect(rect.intersect(inner.expand(2.0)));
        self.multi.own_bar = Some(key);
        self.with_slot(i, |a| match p {
            Piece::RangeBar => a.range_bar(&mut child, t),
            _ => a.top_bar(&mut child, t),
        });
        self.multi.own_bar = None;
    }

    /// Whether a menu or dialog is open (it shows in one window only).
    pub(crate) fn overlay_open(&self) -> bool {
        self.modal.is_some()
            || self.study_menu.is_some()
            || self.compare_menu.is_some()
            || self.price_menu.is_some()
            || self.alert_menu.is_some()
            || self.chart_menu.is_some()
            || self.drawing_menu.is_some()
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
        // Its bars are over and under the chart, a line along each.
        let bars = self.multi.windows[k].bars;
        let mut area = full;
        let high = |p: Piece, on: bool| {
            if on {
                p.thickness(false, &Default::default())
            } else {
                0.0
            }
        };
        area.min.y += high(Piece::ChartBar, bars.toolbar);
        area.max.y -= high(Piece::RangeBar, bars.ranges);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(1.0)));
        child.set_clip_rect(area);
        self.with_slot(i, |a| a.chart_area_in(&mut child, &t));
        if i == self.active {
            self.charts_were_drawn(ui.painter(), area);
        }
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt("window-bars").max_rect(full));
        if had && !self.overlays_here(vp) {
            // (A dialog in another window is for the chart there.)
            child.visuals_mut().disabled_alpha = 1.0;
            child.disable();
        }
        let line = egui::Stroke::new(1.0, t.border);
        if bars.toolbar {
            let r = Rect::from_min_max(full.min, pos2(full.right(), area.top()));
            self.window_bar(&mut child, &t, i, k, Piece::ChartBar, r);
            ui.painter().hline(full.x_range(), area.top() - 0.5, line);
        }
        if bars.ranges {
            let r = Rect::from_min_max(pos2(full.left(), area.bottom()), full.max);
            self.window_bar(&mut child, &t, i, k, Piece::RangeBar, r);
            ui.painter().hline(full.x_range(), area.bottom() + 0.5, line);
        }
        if !had && self.overlay_open() {
            self.multi.overlay_in = vp;
        }
        if i == self.active {
            // The drawing bar over this window's chart (not placed around
            // the main window's favourites bar).
            let (grid, fav) = (self.grid_rect, self.favbar.at.bar);
            self.grid_rect = area;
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

/// A chart window's two bars in a menu, a tick by those it has. Returns the
/// one picked.
pub(crate) fn bar_rows(ui: &mut Ui, t: &Theme, bars: WindowBars) -> Option<Piece> {
    let mut picked = None;
    for (p, on) in [(Piece::ChartBar, bars.toolbar), (Piece::RangeBar, bars.ranges)] {
        if crate::widgets::menu_item(ui, t, Some(p.icon()), tr(p.title()), "", on).clicked() {
            picked = Some(p);
        }
    }
    picked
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
    use crate::desk::{Node, Piece};
    use crate::drive::Driver;
    use crate::multi::{ChartWindow, WindowBars};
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
            bars: Default::default(),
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

    /// A window with its chart's bars in, on screen.
    fn with_bars(name: &str) -> Driver {
        let mut d = Driver::new(name);
        d.frame(vec![]);
        d.app.open_chart_window();
        d.wait(|a| a.slots[1].as_ref().is_some_and(|s| !s.chart.bars.is_empty()));
        for _ in 0..5 {
            d.frame(vec![]);
        }
        d
    }

    /// Where window 0's bar `p` is, if it has it.
    fn bar_at(d: &Driver, p: Piece) -> Option<Rect> {
        let key = d.app.multi.windows[0].key;
        let r = d.ctx.read_response(egui::Id::new(("window-bar", key, p)))?;
        Some(r.rect)
    }

    /// Where `text` is on window 0's bar `p`.
    fn on_bar(d: &mut Driver, p: Piece, text: &str) -> egui::Pos2 {
        let bar = bar_at(d, p).expect("the bar");
        let all = d.text_rects(text);
        let at = all.iter().find(|r| bar.contains(r.center()));
        at.unwrap_or_else(|| panic!("{text} not on {bar:?}: {all:?}")).center()
    }

    /// A chart's window has the bars its desk has as it opens, over and
    /// under the chart; the desk keeps its own.
    #[test]
    fn a_window_takes_its_desks_bars() {
        let mut d = with_bars("window-bars-desk");
        assert_eq!(
            d.app.multi.windows[0].bars,
            WindowBars {
                toolbar: true,
                ranges: true
            }
        );
        let (over, under) = (
            bar_at(&d, Piece::ChartBar).unwrap(),
            bar_at(&d, Piece::RangeBar).unwrap(),
        );
        assert!(over.bottom() + 100.0 < under.top(), "{over:?} {under:?}");
        assert!(d.text_rects("YTD").len() == 2, "the desk's and the window's");
        d.app.close_chart_window(0);

        // A desk with only the date ranges, and one with neither.
        let mut n = Node::one(Piece::Charts);
        n = Node::with_usual(Some(n), Piece::RangeBar).unwrap();
        let had = n.has(Piece::ChartBar);
        d.app
            .add_desk("Ranges", n.dropped(Piece::ChartBar).filter(|_| had).unwrap_or(n));
        d.frame(vec![]);
        d.app.open_chart_window();
        assert_eq!(
            d.app.multi.windows[0].bars,
            WindowBars {
                toolbar: false,
                ranges: true
            }
        );
        d.app.add_desk("Neither", Node::one(Piece::Charts));
        d.frame(vec![]);
        d.app.open_chart_window();
        // (The desk it was made from had a window too, which it copies.)
        assert_eq!(d.app.multi.windows.last().unwrap().bars, WindowBars::default());
        assert_eq!(d.app.panics, 0);
    }

    /// Its bars are its chart's, whichever chart is active, and what they
    /// open shows in the window.
    #[test]
    fn a_windows_bars_change_only_its_chart() {
        let mut d = with_bars("window-bars-own");
        let tf = |d: &mut Driver, i| d.app.with_slot(i, |a| a.chart.tf.label()).unwrap();
        let desk = tf(&mut d, 0);
        assert_ne!(desk, "4h");
        assert_eq!(d.app.active, 0, "the desk's chart is the active one");
        let at = on_bar(&mut d, Piece::ChartBar, "4h");
        d.click(at);
        assert_eq!((tf(&mut d, 0), tf(&mut d, 1)), (desk.clone(), "4h".into()));
        // The desk's chart active again: the window's bar still shows its own.
        d.app.activate(0);
        d.frame(vec![]);
        let at = on_bar(&mut d, Piece::RangeBar, "5Y");
        d.click(at);
        assert_eq!(tf(&mut d, 0), desk);
        assert_ne!(tf(&mut d, 1), "4h", "five years need longer bars");
        assert_eq!(d.app.active, 1);

        // The calendar's shortcut opens it on the window's bar only.
        d.app.go_to_open = true;
        d.frame(vec![]);
        assert!(!d.app.go_to_open);

        // Its dialogs are the window's.
        d.app.activate(0);
        d.app.multi.overlay_in = egui::ViewportId::ROOT;
        d.key(egui::Key::Escape, egui::Modifiers::NONE);
        d.frame(vec![]);
        let at = on_bar(&mut d, Piece::ChartBar, crate::icons::ph::PLUS_CIRCLE);
        d.click(at);
        assert!(d.app.modal.is_some());
        assert_eq!(d.app.active, 1);
        assert!(!d.app.overlays_here(egui::ViewportId::ROOT));
        // Nothing of the desk's is on it.
        let bar = bar_at(&d, Piece::ChartBar).unwrap();
        for icon in [crate::icons::ph::FOLDER_SIMPLE, crate::icons::ph::LAYOUT] {
            assert!(d.text_rects(icon).iter().all(|r| !bar.contains(r.center())), "{icon:?}");
        }
        assert_eq!(d.app.panics, 0);
    }

    /// A bar comes off by its own menu and back by the chart's; which ones a
    /// window has is saved, and one saved before has none.
    #[test]
    fn a_window_keeps_the_bars_it_was_left_with() {
        let mut d = with_bars("window-bars-kept");
        let bar = bar_at(&d, Piece::RangeBar).unwrap();
        d.right_click(pos2(bar.right() - 200.0, bar.center().y));
        d.frame(vec![]);
        let row = d.text_rect("Date ranges").expect("the bar's menu");
        d.click(row.center());
        d.frame(vec![]);
        assert_eq!(
            d.app.multi.windows[0].bars,
            WindowBars {
                toolbar: true,
                ranges: false
            }
        );
        assert!(d.text_rects("YTD").len() == 1, "the desk's only");

        let saved = serde_json::to_string(&d.app.layout_state()).unwrap();
        d.app.install_layout(serde_json::from_str(&saved).unwrap());
        for _ in 0..3 {
            d.frame(vec![]);
        }
        assert_eq!(
            d.app.multi.windows[0].bars,
            WindowBars {
                toolbar: true,
                ranges: false
            }
        );
        assert!(d.text_rects("YTD").len() == 1);

        // Back by the chart's own menu.
        d.app.activate(1);
        d.app.chart_menu = Some((d.app.chart.id, pos2(40.0, 40.0), None));
        d.app.multi.overlay_in = egui::ViewportId::ROOT;
        d.frame(vec![]);
        let row = d.text_rect("Date ranges").expect("in the chart's menu");
        d.click(row.center());
        assert!(d.app.multi.windows[0].bars.ranges);
        // The desk's chart isn't in a window: no such rows.
        d.app.activate(0);
        d.app.chart_menu = Some((d.app.chart.id, pos2(40.0, 40.0), None));
        d.frame(vec![]);
        assert!(d.text_rect("Open in new window").is_some());
        assert!(d.text_rect("Date ranges").is_none());

        // Saved by an earlier Opentern.
        let mut old: serde_json::Value = serde_json::from_str(&saved).unwrap();
        old["windows"][0]
            .as_object_mut()
            .unwrap()
            .remove("bars")
            .expect("saved");
        d.app.install_layout(serde_json::from_value(old).unwrap());
        for _ in 0..3 {
            d.frame(vec![]);
        }
        assert_eq!(d.app.multi.windows[0].bars, WindowBars::default());
        assert!(bar_at(&d, Piece::ChartBar).is_none());
        assert_eq!(d.app.panics, 0);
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
