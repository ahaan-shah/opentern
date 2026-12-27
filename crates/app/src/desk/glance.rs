//! A chart over a desk that has none, so a script run from its Editor can
//! be seen: put away again, or added to the desk.

use super::tree::Side;
use super::{GAP, Piece};
use crate::app::App;
use crate::motion;
use crate::shell::{Tab, Widget};
use crate::theme::Theme;
use egui::{Id, Rect, pos2, vec2};

/// The least it's wide, and how much of the desk it has at first.
const LEAST: f32 = 320.0;
const SHARE: f32 = 0.55;

impl App {
    /// A script went on the chart: where the desk has none, it shows over it.
    pub(crate) fn glance_at_chart(&mut self) {
        if !self.desk_has_charts() {
            self.settings = None;
            self.desks.glance = true;
            self.egui_ctx.request_repaint();
        }
    }

    /// The agent put something on the chart (`r` says what): on a desk that
    /// has none it shows over it, as after Run in the Editor.
    pub(crate) fn chart_pops_out(&mut self, mut r: serde_json::Value) -> serde_json::Value {
        if self.desk_has_charts() || self.active_in_window() || self.desks.glance {
            return r;
        }
        self.glance_at_chart();
        if let Some(t) = r["content"][0]["text"].as_str() {
            r["content"][0]["text"] = serde_json::json!(format!(
                "{t} The chart is open over the desk \"{}\", which has none and stays as it was; desk fold Charts puts it away.",
                self.desks.now().title()
            ));
        }
        r
    }

    /// A click asked for something on the chart, so it comes into view: over
    /// a desk that has none, else out from under Settings, the overview, the
    /// tab in front of it, a fold or the panel that fills the window.
    pub(crate) fn show_chart(&mut self) {
        self.settings = None;
        self.layout.overview = false;
        self.egui_ctx.request_repaint();
        if self.active_in_window() {
            return;
        }
        if !self.desk_has_charts() {
            self.desks.glance = true;
            return;
        }
        if let Some(p) = self.desks.max
            && !self.arrangement().stack_of(p).contains(&Piece::Charts)
        {
            self.leave_whole();
        }
        let Some(tree) = self.desk_tree() else { return };
        if !tree.in_front(Piece::Charts)
            && let Some(front) = tree.stack_front(Piece::Charts)
        {
            self.pick_piece(front, Piece::Charts);
            let k = self.desks.current;
            if let Some(tree) = self.desks.list[k].tree.as_mut() {
                tree.fold(Piece::Charts, false);
            }
        }
    }

    /// Something on the desk is about the chart's symbol, whatever happens
    /// to the chart: orders, the order book, a strategy's results.
    fn symbol_in_use(&self) -> bool {
        let covered = |p: Piece| {
            self.desk_tree().is_some() && (self.desks.max).is_some_and(|m| !self.arrangement().stack_of(m).contains(&p))
        };
        let tabs = [Tab::Paper, Tab::Report, Tab::Lab, Tab::Seasonality];
        (self.widget_shows(Widget::Dom) && !covered(Piece::Widget(Widget::Dom)))
            || (tabs.into_iter()).any(|x| self.tab_shows(x) && !covered(Piece::Tab(x)))
    }

    /// The symbol or interval was changed from a list or by typing. The
    /// chart comes into view, unless there's something else to see it on.
    pub(crate) fn show_picked(&mut self) {
        self.settings = None;
        if !self.symbol_in_use() {
            self.show_chart();
        }
    }

    /// Whether the desk's chart is over it.
    pub(crate) fn glancing(&self) -> bool {
        self.desks.glance && !self.desk_has_charts()
    }

    /// The side it comes from: away from the Editor.
    fn glance_side(&self, area: Rect) -> Side {
        let editor = Piece::Tab(Tab::Editor);
        let (tiles, _) = self.desks.view.lay_fit(area, &self.desk_fit(&self.egui_ctx));
        let at = tiles.iter().find(|x| x.what.stack().contains(&editor)).map(|x| x.rect);
        match at {
            Some(r) if r.left() > area.left() + area.width() * 0.3 => Side::Left,
            _ => Side::Right,
        }
    }

    /// The chart over the desk, above whatever slid up from below (`floor`).
    pub(super) fn chart_drawer(&mut self, ctx: &egui::Context, t: &Theme, area: Rect, floor: f32) {
        let open = self.glancing();
        let k = motion::glide(ctx, Id::new("desk-drawer-chart"), open);
        if k <= 0.001 || self.desk_has_charts() {
            return;
        }
        let side = self.glance_side(area);
        let most = area.width() * 0.9;
        let share = match self.layout.glance_w {
            w if w > 0.0 => w,
            _ => SHARE,
        };
        let wide = (area.width() * share).clamp(LEAST.min(most), most);
        let mut r = area.with_max_y(floor.max(area.top() + 200.0));
        let away = (1.0 - k) * 40.0;
        if side == Side::Left {
            r.max.x = r.left() + wide;
            r = r.shrink(GAP).translate(vec2(-away, 0.0));
        } else {
            r.min.x = r.right() - wide;
            r = r.shrink(GAP).translate(vec2(away, 0.0));
        }
        let pulled = self.desk_drawer(ctx, t, Piece::Charts, side, r, k);
        if pulled != 0.0 {
            let to = if side == Side::Left {
                wide + pulled
            } else {
                wide - pulled
            };
            self.layout.glance_w = to.clamp(LEAST.min(most), most) / area.width().max(1.0);
        }
    }
}

/// Where a drawer's inner edge is, which sizes it.
pub(super) fn inner_edge(r: Rect, from: Side) -> Rect {
    match from {
        Side::Left => Rect::from_min_max(pos2(r.right() - 6.0, r.top()), r.max),
        Side::Right => r.with_max_x(r.left() + 6.0),
        _ => r.with_max_y(r.top() + 6.0),
    }
}
