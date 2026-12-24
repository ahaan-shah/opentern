//! The drawing tools while they're hidden: a small button in the charts'
//! corner, with their icon (lit while one is in hand). Pointed at, it opens
//! into all of them, over the chart, and closes again when the pointer
//! leaves; a click brings the toolbar back to its place.

use super::dock::sidebar;
use super::{Piece, Side};
use crate::app::App;
use crate::chart::draw::Tool;
use crate::i18n::tr;
use crate::tip::Tip;
use crate::{motion, theme};
use egui::{Align2, CornerRadius, Id, Order, Rect, Sense, Stroke, lerp, pos2, vec2};

/// The button's size, as the panels' own that fold them.
pub(super) const SHUT: f32 = 26.0;
/// Opened, the card's width, and its foot's height with the button in it.
const CARD: f32 = 44.0;
/// From the charts' edge, and from the time scale.
const EDGE: f32 = 6.0;
/// How far off it still counts as on it, once open.
const NEAR: f32 = 10.0;
/// How long it takes to open and close. It goes the charts' whole height,
/// so with the tiles' `GLIDE` it only flashed by.
const OPEN: f32 = 0.42;
/// How long the pointer rests on it before it opens, and how long it may be
/// off it before it closes.
const REST: f64 = 0.12;
const LEAVE: f64 = 0.3;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Pen {
    pub open: bool,
    /// The pointer has been elsewhere since the tools went away (or hiding
    /// them would open them again).
    armed: bool,
    /// Since when it's on the closed one, or off the open one.
    since: Option<f64>,
    /// How tall all the tools are, as last drawn.
    tall: f32,
    /// Where it was drawn.
    pub rect: Option<Rect>,
}

impl Pen {
    /// Opened for a screenshot, with no pointer to keep it so.
    pub fn held() -> Pen {
        Pen {
            open: true,
            since: Some(1e6),
            ..Pen::default()
        }
    }
}

impl App {
    pub(crate) fn tools_away(&self) -> bool {
        match self.desk_tree() {
            None => !self.layout.toolbar,
            // They're for the charts: with none there, there's no corner to
            // keep them in.
            Some(tree) => {
                let has = tree.pieces();
                self.desks.now().tools_away && has.contains(&Piece::Charts) && has.contains(&Piece::DrawBar)
            }
        }
    }

    /// The side of the charts the drawing toolbar is on.
    pub(crate) fn tools_side(&self) -> Side {
        self.fold_side(Piece::DrawBar).unwrap_or(Side::Left)
    }

    /// How far out the drawing toolbar is, 0 to 1.
    pub(crate) fn tools_out(&self, ctx: &egui::Context) -> f32 {
        let main = self.desk_tree().is_none();
        motion::glide(ctx, Id::new(("desk-tools", main)), !self.tools_away())
    }

    pub(crate) fn show_tools(&mut self, show: bool) {
        self.desks.pen = Pen::default();
        if self.desk_tree().is_none() {
            self.layout.toolbar = show;
        } else {
            let k = self.desks.current;
            self.desks.list[k].tools_away = !show;
            self.save_desks();
        }
    }

    /// Drawn after the charts, like the favourites' bar.
    pub(crate) fn tools_pen(&mut self, ctx: &egui::Context) {
        let k = 1.0 - self.tools_out(ctx);
        if k <= 0.0 || !self.charts_on_screen(ctx) {
            self.desks.pen = Pen {
                tall: self.desks.pen.tall,
                ..Pen::default()
            };
            return;
        }
        let t = self.t();
        let id = Id::new("tools-pen");
        let mut pen = self.desks.pen;
        let open = motion::toggle(ctx, id.with("open"), pen.open, OPEN);
        let room = self.grid_rect;
        let corner = pos2(room.left() + EDGE, room.bottom() - crate::chart::ui::TIME_AXIS_H - EDGE);
        let most = corner.y - room.top() - EDGE;
        let all = if pen.tall > 0.0 { pen.tall + 6.0 } else { most };
        let tools_h = all.min(most - CARD).max(0.0);
        // It grows out of the button, whose corner stays where it is.
        let size = vec2(lerp(SHUT..=CARD, open), lerp(SHUT..=CARD + tools_h, open));
        let card = Rect::from_min_max(pos2(corner.x, corner.y - size.y), pos2(corner.x + size.x, corner.y));
        let pal = self.chart.style.palette(&t);
        let (mut clicked, mut over) = (false, false);
        let area = egui::Area::new(id)
            .order(Order::Foreground)
            .fixed_pos(card.min)
            .constrain(false)
            .interactable(self.tools_away())
            .show(ctx, |ui| {
                ui.multiply_opacity(k);
                ui.set_clip_rect(room);
                // (Nothing under it takes the pointer.)
                ui.allocate_rect(card, Sense::click_and_drag());
                let p = ui.painter().clone();
                let at = Rect::from_center_size(
                    pos2(card.center().x, corner.y - lerp(SHUT..=CARD, open) / 2.0),
                    vec2(SHUT, SHUT),
                );
                let resp = ui.interact(at.expand(5.0 * open), id.with("button"), Sense::click());
                over = resp.hovered();
                let lit = motion::toggle(ctx, id.with("lit"), over, motion::MICRO);
                let tool = self.layout.tool;
                let in_hand = tool.is_drawing() || matches!(tool, Tool::Measure | Tool::Zoom);
                let on = motion::toggle(ctx, id.with("on"), in_hand && !pen.open, motion::MICRO);

                // Closed it's as the chart's own small buttons, open a card.
                let round = CornerRadius::same(lerp(7.0..=12.0, open).round() as u8);
                let mut shadow = ui.visuals().popup_shadow;
                shadow.color = motion::with_alpha(shadow.color, open);
                p.add(shadow.as_shape(card, round));
                let quiet = motion::with_alpha(pal.bg, 0.72 + 0.22 * lit);
                let rim = motion::with_alpha(t.border, 0.35 + 0.65 * lit);
                let edge = Stroke::new(1.0, motion::lerp_color(rim, t.edge(), open));
                let fill = motion::lerp_color(quiet, t.popup(), open);
                p.rect(card, round, fill, edge, egui::StrokeKind::Inside);

                let line = corner.y - CARD;
                if open > 0.0 {
                    // The tools are where they'll be all along: the card
                    // uncovers them.
                    let place = Rect::from_min_max(pos2(corner.x, line - tools_h + 4.0), pos2(corner.x + CARD, line));
                    let mut tools = ui.new_child(egui::UiBuilder::new().id_salt("tools").max_rect(place));
                    let shown = Rect::from_min_max(card.min + vec2(1.0, 4.0), pos2(card.right() - 1.0, line));
                    tools.set_clip_rect(shown.intersect(ui.clip_rect()));
                    tools.multiply_opacity(open);
                    pen.tall = self.drawing_toolbar(&mut tools, &t, false).y;
                    let x = (card.left() + 8.0)..=(card.right() - 8.0);
                    p.with_clip_rect(card.intersect(ui.clip_rect())).hline(
                        x,
                        line,
                        Stroke::new(1.0, motion::with_alpha(t.border, open)),
                    );
                }

                let soft = CornerRadius::same(7);
                p.rect_filled(at, soft, motion::with_alpha(t.hover_wash(), lit));
                p.rect_filled(at, soft, motion::with_alpha(t.accent_soft(), on));
                let ink = motion::lerp_color(motion::lerp_color(t.text2, t.text, lit), t.accent, on);
                p.text(
                    at.center(),
                    Align2::CENTER_CENTER,
                    Piece::DrawBar.icon(),
                    theme::regular(SHUT * 0.6),
                    motion::with_alpha(ink, 1.0 - open),
                );
                sidebar(&p, at.center(), self.tools_side(), false, motion::with_alpha(ink, open));
                clicked = resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .tip(tr("Show the drawing toolbar"))
                    .clicked();
            });
        pen.rect = Some(card);

        let (now, at, down) = ctx.input(|i| (i.time, i.pointer.hover_pos(), i.pointer.any_down()));
        let near = at.is_some_and(|x| card.expand(NEAR).contains(x)) || egui::Popup::is_any_open(ctx);
        pen.armed |= k >= 1.0 && !over;
        // On it long enough, or off it long enough.
        let turning = if pen.open { !near } else { over && pen.armed && !down };
        if turning {
            let since = *pen.since.get_or_insert(now);
            let wait = if pen.open { LEAVE } else { REST };
            if now - since >= wait {
                pen.open = !pen.open;
                pen.since = None;
                // Over the favourites' bar, should it be there.
                ctx.move_to_top(area.response.layer_id);
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(since + wait - now));
            }
        } else {
            pen.since = None;
        }
        self.desks.pen = pen;
        if clicked {
            self.show_tools(true);
        }
    }
}
