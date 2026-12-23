//! A chart over a desk that has none, so a script run from its Editor can
//! be seen: put away again, added to the desk, or taken to a new workspace,
//! which has the chart beside the desk's panels for as long as it's open
//! (its own arrangement: the desk stays as it is).

use super::tree::{Node, Side};
use super::{GAP, Piece};
use crate::app::App;
use crate::i18n::tr;
use crate::icons::ph;
use crate::motion;
use crate::shell::{Tab, small_button};
use crate::theme::{self, Theme};
use crate::widgets as w;
use crate::workspaces::{UNTITLED, Ws};
use egui::{Id, Rect, Ui, pos2, vec2};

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

    /// The chart over the desk goes to a workspace of its own, beside the
    /// desk's panels. The desk stays without one.
    pub(super) fn chart_to_workspace(&mut self) {
        let own = Node::with_usual(self.desk_tree().cloned(), Piece::Charts);
        self.desks.glance = false;
        let mut layout = self.layout_state();
        // New charts, not the same ones twice.
        layout.all_charts_mut().for_each(|c| c.key = 0);
        let mut work = self.work_now();
        if let Some(p) = &mut work.panels {
            p.own = own;
            p.max = None;
        }
        self.add_workspace_with(Ws {
            name: None,
            saved: Some(layout),
            layout_id: UNTITLED,
            layout_name: tr("Untitled").to_string(),
            clean: None,
            work: Some(work),
        });
    }

    /// The shown workspace's own arrangement, if it has one.
    pub(crate) fn own_tree(&self) -> Option<Node> {
        let d = self.desks.now();
        d.base.as_ref().and(d.tree.clone())
    }

    /// The desk arranged the shown workspace's own way, or its usual one.
    pub(crate) fn wear_tree(&mut self, own: Option<Node>) {
        let k = self.desks.current;
        let Some(d) = self.desks.list.get_mut(k) else { return };
        if let Some(b) = d.base.take() {
            d.tree = Some(b);
        }
        // (From a file, an import's perhaps: it can hold anything.)
        if let Some(own) = own.and_then(Node::sound)
            && d.tree.is_some()
        {
            d.base = d.tree.replace(own);
        }
    }
}

/// "Open in new workspace", only its icon where that has no room.
pub(super) fn apart_button(ui: &mut Ui, t: &Theme) -> bool {
    let label = tr("Open in new workspace");
    let text = format!("{}  {label}", ph::BROWSERS);
    let wide = ui.painter().layout_no_wrap(text.clone(), theme::medium(12.5), t.text);
    if wide.size().x + 16.0 <= ui.available_width() {
        small_button(ui, t, &text, false).clicked()
    } else {
        w::tool_button(ui, t, ph::BROWSERS, label, false, 26.0).clicked()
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
