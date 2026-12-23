//! A chart over a desk that has none, so a script run from its Editor can
//! be seen: put away again, or added to the desk.

use super::tree::Side;
use super::{GAP, Piece};
use crate::app::App;
use crate::motion;
use crate::shell::Tab;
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
