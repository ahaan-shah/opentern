//! What desks share beyond their layout: panels that fold to a rail of
//! icons and the button for it, tiles gliding from one arrangement to the
//! next, and the main desk's two docks (every widget in one, every tab in
//! the other), which move, fold and resize as any desk's panels do.

use super::tree::{Docks, Fit, Path, STACK_H, Seam, Shown, Side, TAB, Tile};
use super::{Node, Piece, desk_card};
use crate::app::App;
use crate::claude::cursor::{self, Spot};
use crate::i18n::tr;
use crate::motion;
use crate::shell::{GAP, RAIL_W, SIDE_MIN, STRIP_H, Tab, Widget, panel_name};
use crate::theme::{self, Theme};
use crate::widgets as w;
use egui::{Align, Color32, CornerRadius, Id, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

/// How long tiles take to a new arrangement.
const GLIDE: f32 = motion::GLIDE;
/// The fold button, and the room a panel's own header leaves it.
const FOLD: f32 = 26.0;
pub(super) const CORNER: f32 = 28.0;
/// The least the bottom dock's contents get.
const TABS_MIN: f32 = 140.0;

/// A panel's icon that was clicked. The panel folds or opens at once, which
/// can take the icon from under the pointer, so a second click where it was
/// makes it a double-click too.
pub(super) struct Clicked {
    piece: Piece,
    at: Rect,
    /// A press from then on is a click of its own.
    until: f64,
    /// It had the whole desk.
    whole: bool,
}

/// A tile as it's drawn: on its way, or there.
pub(super) struct Drawn {
    pub what: Shown,
    pub rect: Rect,
    /// Where it's going, and where it came from (none: it's new).
    pub to: Rect,
    from: Option<Rect>,
    /// How far it has come: 1 once there.
    k: f32,
}

impl Drawn {
    pub fn still(what: Shown, rect: Rect) -> Drawn {
        Drawn {
            what,
            rect,
            to: rect,
            from: Some(rect),
            k: 1.0,
        }
    }

    /// Where the contents of `now` (part of this tile) are laid out: at
    /// their full size while the tile grows over them, so they're uncovered
    /// rather than squeezed.
    pub fn body(&self, now: Rect, part: impl Fn(Rect) -> Rect) -> Rect {
        if self.k >= 1.0 {
            return now;
        }
        Rect::from_min_size(now.min, part(self.to).size().max(now.size()))
    }

    /// How much of what's in it shows: it comes in as a folded panel opens.
    pub fn fade(&self) -> f32 {
        if self.opening() { (self.k * 1.6).min(1.0) } else { 1.0 }
    }

    /// It was folded, and is opening.
    fn opening(&self) -> bool {
        let slim = |r: Rect| r.width() < RAIL_W + 1.0 || r.height() < STACK_H + 1.0;
        self.k < 1.0 && self.from.is_none_or(slim)
    }
}

/// Where the tiles were, so they glide to where they are when the desk's
/// arrangement changes (not when a gap is dragged or the window resized).
#[derive(Default)]
pub(crate) struct Glide {
    last: HashMap<Piece, Rect>,
    from: HashMap<Piece, Rect>,
    at: f64,
    shape: u64,
}

impl Glide {
    /// Tiles come from here the next time (the builder's, letting go).
    pub fn start_from(&mut self, at: impl Iterator<Item = (Piece, Rect)>) {
        self.last = at.collect();
        self.shape = 1;
    }

    pub fn step(&mut self, ctx: &egui::Context, tiles: Vec<Tile>) -> Vec<Drawn> {
        let now = ctx.input(|i| i.time);
        let mut h = DefaultHasher::new();
        for t in &tiles {
            let folded = matches!(t.what, Shown::Folded(..));
            (&t.path, pieces(&t.what).first(), folded).hash(&mut h);
        }
        let shape = h.finish() | 2;
        if shape != self.shape {
            self.from = match self.shape {
                0 => HashMap::new(),
                _ => std::mem::take(&mut self.last),
            };
            self.at = if self.from.is_empty() { f64::NEG_INFINITY } else { now };
            self.shape = shape;
        }
        let k = ((now - self.at) as f32 / GLIDE).clamp(0.0, 1.0);
        if k < 1.0 {
            ctx.request_repaint();
        }
        let e = motion::ease_out(k);
        self.last.clear();
        let mut out = Vec::with_capacity(tiles.len());
        for t in tiles {
            let all = pieces(&t.what);
            let from = all.iter().find_map(|p| self.from.get(p)).copied();
            let rect = match from {
                Some(f) if k < 1.0 => f.lerp_towards(&t.rect, e),
                _ => t.rect,
            };
            self.last.extend(all.iter().map(|p| (*p, rect)));
            out.push(Drawn {
                what: t.what,
                rect,
                to: t.rect,
                from: from.or((k >= 1.0).then_some(t.rect)),
                k,
            });
        }
        out
    }
}

fn pieces(what: &Shown) -> Vec<Piece> {
    match what {
        Shown::Bar(p, _) => vec![*p],
        other => other.stack().to_vec(),
    }
}

/// The picture on a fold button: a window with one side of it a panel,
/// filled while that's open.
fn sidebar(p: &egui::Painter, c: Pos2, side: Side, open: bool, ink: Color32) {
    // On whole pixels, and the fill right up to the lines round it.
    let px = 1.0 / p.pixels_per_point();
    let snap = |v: f32| (v / px).round() * px;
    let size = vec2(snap(15.0), snap(12.0));
    let r = Rect::from_min_size(pos2(snap(c.x - size.x / 2.0), snap(c.y - size.y / 2.0)), size);
    let line = Stroke::new((1.3 / px).round().max(1.0) * px, ink);
    let (cut, part) = match side {
        Side::Left => (r.left() + snap(5.0), r.with_max_x(r.left() + snap(5.0))),
        Side::Right => (r.right() - snap(5.0), r.with_min_x(r.right() - snap(5.0))),
        Side::Top => (r.top() + snap(4.5), r.with_max_y(r.top() + snap(4.5))),
        Side::Bottom => (r.bottom() - snap(4.5), r.with_min_y(r.bottom() - snap(4.5))),
    };
    if open {
        // The window's own corners on its outer side, square along the cut.
        let round = |on: bool| if on { 3 } else { 0 };
        let corners = CornerRadius {
            nw: round(matches!(side, Side::Left | Side::Top)),
            ne: round(matches!(side, Side::Right | Side::Top)),
            sw: round(matches!(side, Side::Left | Side::Bottom)),
            se: round(matches!(side, Side::Right | Side::Bottom)),
        };
        p.rect_filled(part, corners, motion::with_alpha(ink, 0.4));
    }
    p.rect_stroke(r, CornerRadius::same(3), line, StrokeKind::Middle);
    if side.across() {
        p.vline(cut, r.y_range(), line);
    } else {
        p.hline(r.x_range(), cut, line);
    }
}

fn fold_button(ui: &Ui, t: &Theme, id: Id, c: Pos2, side: Side, open: bool) -> egui::Response {
    let r = Rect::from_center_size(c, vec2(FOLD, FOLD));
    let resp = ui.interact(r, id, Sense::click());
    let lit = motion::hover(&resp);
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), lit));
    sidebar(p, c, side, open, motion::lerp_color(t.text2, t.text, lit));
    let tip = if open { tr("Collapse panel") } else { tr("Open panel") };
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip)
}

/// Whether these pieces' names fit in `room` as tabs.
fn names_fit(ui: &Ui, all: &[Piece], room: f32) -> bool {
    let wide = |p: &Piece| {
        let text = tr(p.title()).to_string();
        ui.painter()
            .layout_no_wrap(text, theme::medium(12.5), Color32::WHITE)
            .size()
            .x
            + 18.0
    };
    all.iter().map(wide).sum::<f32>() <= room
}

impl App {
    // --------------------------------------------------- the arrangement

    /// The shown desk's arrangement as it is now. The main desk's is its own
    /// (moved docks and all), with what `layout` says is open.
    pub(crate) fn arrangement(&self) -> Node {
        let desk = self.desks.now();
        if let Some(n) = &desk.tree {
            return n.clone();
        }
        let mut n = desk.plan.clone().unwrap_or_else(Node::main);
        let last = Piece::Widget(self.desks.last_widget);
        let widget = self.layout.widget.map(Piece::Widget);
        let tab = self.layout.tab.map(Piece::Tab);
        for (p, open) in [
            (widget.unwrap_or(last), widget.is_some()),
            (tab.unwrap_or(Piece::Tab(self.last_tab)), tab.is_some()),
        ] {
            n.bring(p);
            n.fold(p, !open);
        }
        n
    }

    pub(super) fn desk_fit(&self, ctx: &egui::Context) -> Fit {
        let main = self.desk_tree().is_none();
        let away = if main {
            !self.layout.toolbar
        } else {
            self.desks.now().tools_away
        };
        let id = Id::new(("desk-tools", main));
        Fit {
            tools: motion::glide(ctx, id, !away),
            // (The main desk's button for it is in the bar below.)
            stub: if main { 0.0 } else { super::tree::FOLDED },
            snug: false,
            docks: main.then(|| self.docks(ctx.input(|i| i.time))),
        }
    }

    /// Whether the main desk's dock with `p` is beside the charts, with its
    /// icons in a rail (else above or below them, with its tabs on top).
    pub(crate) fn dock_upright(&self, p: Piece) -> bool {
        let plan = &self.desks.now().plan;
        let side = plan.as_ref().map_or_else(|| Node::main().side_of(p), |n| n.side_of(p));
        side.is_some_and(Side::across)
    }

    fn docks(&self, now: f64) -> Docks {
        let l = &self.layout;
        let whole = |upright: bool, wide: f32, tall: f32| match upright {
            true => [wide - GAP + RAIL_W, tall],
            false => [wide - GAP, tall + STRIP_H],
        };
        let widget_w = self.cursor.glided(Spot::SideEdge, l.widget_w, now);
        let panel = self.cursor.glided(Spot::PanelEdge, self.panel_shown(), now);
        let (up, wide) = (self.dock_upright(Piece::Tab(Tab::Editor)), l.panel_w);
        Docks {
            widgets: whole(
                self.dock_upright(Piece::Widget(Widget::Watchlist)),
                widget_w,
                l.widget_h,
            ),
            tabs: if up {
                whole(up, panel, l.panel_h)
            } else {
                whole(up, wide, panel)
            },
        }
    }

    /// Drags a gap of the main desk: the docks beside it take the size, the
    /// charts the rest. `to` none (a double-click) gives them their first
    /// size back.
    pub(super) fn slide_dock(&mut self, seam: &Seam, to: Option<f32>, free: bool) -> bool {
        let sides = self.arrangement().docks_at(seam);
        let (from, end) = seam.span;
        let (at, caught) = match to {
            Some(to) => seam.caught(to, free),
            None => (0.0, false),
        };
        let new = crate::shell::Arrangement::default();
        // Dragging one the cursor is still moving takes it from there.
        for (k, dock) in sides.iter().enumerate() {
            let size = if k == 0 {
                at - from - seam.pads[0]
            } else {
                end - at - seam.pads[1]
            };
            // With charts beside it, it can't take all of their room.
            let most = (end - from - if seam.across { 236.0 } else { crate::shell::CHART_MIN }).max(TABS_MIN);
            for p in dock {
                let upright = self.dock_upright(*p);
                let widgets = matches!(p, Piece::Widget(_));
                let extra = match (seam.across, upright) {
                    (true, true) => RAIL_W - GAP,
                    (true, false) => -GAP,
                    (false, true) => 0.0,
                    (false, false) => STRIP_H,
                };
                let (field, first, least) = match (widgets, seam.across) {
                    (true, true) => (&mut self.layout.widget_w, new.widget_w, SIDE_MIN),
                    (true, false) => (&mut self.layout.widget_h, new.widget_h, TABS_MIN),
                    (false, true) => (&mut self.layout.panel_w, new.panel_w, SIDE_MIN),
                    (false, false) => (&mut self.layout.panel_h, new.panel_h, TABS_MIN),
                };
                *field = match to {
                    Some(_) => (size - extra).clamp(least, (most - extra).max(least)),
                    None => first,
                };
            }
        }
        caught
    }

    // ------------------------------------------------------------ folding

    /// Which way the stack with `p` folds: to the side of its split away
    /// from what stays open. None for the desk's main thing.
    pub(super) fn fold_side(&self, p: Piece) -> Option<Side> {
        let tree = &self.desks.view;
        let main = tree.main_piece()?;
        if tree.stack_of(main).contains(&p) {
            return None;
        }
        let (path, main): (Path, Path) = (tree.path_of(p)?, tree.path_of(main)?);
        let (k, up) = path.split_last()?;
        let Node::Split { across, parts } = tree.at(up)? else {
            return None;
        };
        let first = if main.starts_with(up) {
            *k < main[up.len()]
        } else {
            // A column of its own: towards its nearer end.
            *k + 1 < parts.len()
        };
        Some(match (across, first) {
            (true, true) => Side::Left,
            (true, false) => Side::Right,
            (false, true) => Side::Top,
            (false, false) => Side::Bottom,
        })
    }

    /// Folds the stack with `p`, or opens it with `p` in front.
    pub(crate) fn fold_panel(&mut self, p: Piece, away: bool) {
        self.desks.clicked = None;
        let main = self.desk_tree().is_none();
        if let Some(whole) = self.desks.max {
            // The one with the whole desk folds: the rest are back. (Another
            // opens beside it on the main desk; `desk_follow` sees to that.)
            if self.arrangement().stack_of(whole).contains(&p) {
                if away {
                    self.leave_whole();
                }
            } else if !main {
                self.desks.max = None;
            }
        }
        if main {
            match p {
                Piece::Widget(x) => {
                    self.layout.widget = (!away).then_some(x);
                    if !away {
                        self.settings = None;
                    }
                }
                Piece::Tab(x) => self.layout.tab = (!away).then_some(x),
                _ => {}
            }
            return;
        }
        let k = self.desks.current;
        let Some(tree) = self.desks.list[k].tree.as_mut() else {
            return;
        };
        let stack = tree.stack_of(p);
        // Something stays open.
        let mut then = tree.clone();
        then.fold(p, away);
        if then.slim() {
            return;
        }
        if away {
            // What stays asked for would open it again (`desk_follow`).
            self.layout.tab = self.layout.tab.filter(|x| !stack.contains(&Piece::Tab(*x)));
            self.layout.widget = self.layout.widget.filter(|x| !stack.contains(&Piece::Widget(*x)));
        } else {
            tree.bring(p);
            self.editor.home = p == Piece::Tab(Tab::Editor);
        }
        tree.fold(p, away);
        self.ws.changed += 1;
        self.save_desks();
    }

    /// The button that folds the panel `p` is in, centred at `c`.
    pub(super) fn fold_corner(&mut self, ui: &Ui, t: &Theme, p: Piece, c: Pos2) {
        if let Some(side) = self.fold_side(p)
            && fold_button(ui, t, ui.id().with(("desk-fold", p)), c, side, true).clicked()
        {
            self.fold_panel(p, true);
        }
    }

    /// A folded panel: a slim card with its icons (their names too where
    /// there's room), each of which opens it.
    pub(super) fn folded(&mut self, ui: &mut Ui, t: &Theme, d: &Drawn, all: &[Piece], on: usize, upright: bool) {
        let rect = d.rect;
        ui.painter().rect_filled(rect, CornerRadius::ZERO, t.bg);
        // What was in it goes as it closes.
        if d.k < 1.0
            && let Some(from) = d.from.filter(|f| f.width() > RAIL_W && f.height() > STACK_H + 1.0)
        {
            let mut old = ui.new_child(egui::UiBuilder::new().id_salt("desk-folding").max_rect(rect));
            old.set_clip_rect(rect.intersect(ui.clip_rect()));
            old.multiply_opacity((1.0 - d.k * 1.8).max(0.0));
            old.disable();
            let mut body = Rect::from_min_size(rect.min, from.size());
            if all.len() > 1 {
                body.min.y += STACK_H;
            }
            self.desk_piece(&mut old, t, all[on], body);
        }
        let slim = if rect.contains_rect(d.to) { d.to } else { rect };
        let bar = ui.interact(slim, ui.id().with(("desk-rail", all[0])), Sense::click_and_drag());
        let mut open = bar.clicked().then(|| {
            let at = bar.interact_pointer_pos().unwrap_or(slim.center());
            (all[on], Rect::from_center_size(at, vec2(FOLD, FOLD)))
        });
        let mut grab = bar.drag_started().then(|| all.to_vec());
        let mut place = ui.new_child(egui::UiBuilder::new().id_salt(("desk-folded", all[0])).max_rect(slim));
        place.set_clip_rect(slim.intersect(ui.clip_rect()));
        place.multiply_opacity(((d.k - 0.3) / 0.7).clamp(0.0, 1.0));
        let side = self.fold_side(all[0]).unwrap_or(Side::Bottom);
        // With several in it their icons open it; one on its own keeps the
        // button that folded it.
        let button = all.len() == 1;
        let end = if upright {
            pos2(slim.center().x, slim.top() + 7.0 + FOLD / 2.0)
        } else {
            pos2(slim.right() - 7.0 - FOLD / 2.0, slim.center().y)
        };
        if button && fold_button(&place, t, ui.id().with(("desk-unfold", all[0])), end, side, false).clicked() {
            open = Some((all[on], Rect::from_center_size(end, vec2(FOLD, FOLD))));
        }
        let names = !upright && names_fit(&place, all, slim.width() - if button { 60.0 } else { 20.0 });
        let mut x = slim.left() + 5.0;
        let mut y = slim.top() + if button { 44.0 } else { 6.0 };
        if upright && button {
            let line = Stroke::new(1.0, t.border);
            place.painter().hline(slim.x_range().shrink(9.0), y - 5.0, line);
        }
        for p in all {
            let resp = if names {
                let r = Rect::from_min_max(pos2(x, slim.top()), slim.right_bottom());
                let mut one = place.new_child(
                    egui::UiBuilder::new()
                        .id_salt(("folded-name", *p))
                        .max_rect(r)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                let resp = panel_name(&mut one, t, tr(p.title()), false);
                x = resp.rect.right() + 2.0;
                resp
            } else {
                let c = if upright {
                    y += TAB + 2.0;
                    pos2(slim.center().x, y - TAB / 2.0 - 2.0)
                } else {
                    x += TAB + 2.0;
                    pos2(x - TAB / 2.0 - 2.0, slim.center().y)
                };
                let r = Rect::from_center_size(c, vec2(TAB, TAB));
                let resp = place.interact(r, place.id().with(("folded", *p)), Sense::click_and_drag());
                self.desk_tab_look(&place, t, *p, false, resp)
            };
            self.desks.tabs.push((*p, resp.rect));
            if resp.clicked() {
                open = Some((*p, resp.rect));
            }
            if resp.drag_started() {
                grab = Some(vec![*p]);
            }
            self.panel_menu(t, &resp, *p);
        }
        desk_card(ui, t, rect);
        if let Some((p, at)) = open {
            self.click_panel(ui.ctx(), p, at, false);
        } else if let Some(v) = grab {
            self.grab_panel(&v, slim);
        }
    }

    // ---------------------------------------------------- the main desk's

    /// A dock of the main desk: its icons in a rail along the window's side
    /// or its tabs along its top, always there, and what's open in it.
    pub(super) fn dock(&mut self, ui: &mut Ui, t: &Theme, d: &Drawn, all: &[Piece], on: usize, folded: Option<bool>) {
        let area = self.desks.area;
        let side = self.desks.view.side_of(all[0]).unwrap_or(Side::Bottom);
        let upright = folded.unwrap_or(side.across());
        // Cards keep off the window's edges; a rail is part of the frame.
        let off = |r: Rect| {
            Rect::from_min_max(
                pos2(r.left().max(area.left() + GAP), r.top()),
                pos2(r.right().min(area.right() - GAP), r.bottom()),
            )
        };
        let left = side == Side::Left;
        let rail = |r: Rect| match left {
            true => r.with_max_x(r.left() + RAIL_W),
            false => r.with_min_x(r.right() - RAIL_W),
        };
        let card = |r: Rect| match (upright, left) {
            (true, true) => off(r.with_min_x(r.left() + RAIL_W)),
            (true, false) => off(r.with_max_x(r.right() - RAIL_W)),
            _ => off(r),
        };
        let body = |r: Rect| {
            let c = card(r);
            if upright { c } else { c.with_min_y(c.top() + STRIP_H) }
        };
        let shown = card(d.rect);
        let open = folded.is_none();
        let covered = self.settings.is_some();
        if !upright || shown.width() > 2.0 {
            ui.painter().rect_filled(shown, CornerRadius::ZERO, t.bg);
        }
        if !upright {
            let strip = shown.with_max_y(shown.top() + STRIP_H);
            self.dock_strip(ui, t, all, open.then_some(all[on]), strip);
        }
        // What's in it, uncovered as it opens and going as it closes.
        let now = body(d.rect);
        let fade = match (open, d.k < 1.0) {
            (true, _) => d.fade(),
            (false, true) if !covered => (1.0 - d.k * 1.4).max(0.0),
            (false, _) => 0.0,
        };
        if fade > 0.0 && now.width() > 2.0 && now.height() > 2.0 {
            let whole = match (open, d.from) {
                (false, Some(from)) => Rect::from_min_size(now.min, body(from).size()),
                _ => d.body(now, body),
            };
            if !upright {
                let line = Stroke::new(1.0, motion::with_alpha(t.border, fade));
                ui.painter().hline(now.x_range(), now.top() - 0.5, line);
            }
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("dock-body", all[0])).max_rect(now));
            child.set_clip_rect(now.intersect(ui.clip_rect()));
            child.multiply_opacity(fade);
            if !open {
                child.disable();
            }
            self.desk_piece(&mut child, t, all[on], whole);
        }
        if !upright || shown.width() > 18.0 {
            desk_card(ui, t, shown);
        }
        if upright {
            self.dock_rail(ui, t, all, open.then_some(all[on]), rail(d.rect));
        }
    }

    /// A press on one of a dock's icons: opens it, or folds the one that's
    /// open; twice, it gets the whole desk.
    /// (Dragging it moves the dock.)
    fn dock_press(&mut self, ui: &Ui, resp: &egui::Response, all: &[Piece], p: Piece, active: bool) {
        if resp.drag_started() {
            return self.grab_panel(all, resp.rect);
        }
        if resp.clicked() {
            self.click_panel(ui.ctx(), p, resp.rect, active);
            if !active {
                // Opened to work in it.
                self.editor.home = p == Piece::Tab(Tab::Editor);
            }
        }
    }

    /// A click on the icon of `p`, at `at`: the panel folds (`away`) or
    /// opens at once, and a second click gives it the whole desk, whether it
    /// was open or folded (or puts it back, if it had that).
    pub(super) fn click_panel(&mut self, ctx: &egui::Context, p: Piece, at: Rect, away: bool) {
        let (now, twice) = (ctx.input(|i| i.time), self.desks.clicked.take());
        if let Some(c) = twice.filter(|c| c.piece == p && now < c.until) {
            return self.second_click(&c);
        }
        let whole = self
            .desks
            .max
            .is_some_and(|m| self.arrangement().stack_of(m).contains(&p));
        self.fold_panel(p, away);
        let until = now + ctx.options(|o| o.input_options.max_double_click_delay);
        self.desks.clicked = Some(Clicked {
            piece: p,
            at,
            until,
            whole,
        });
    }

    fn second_click(&mut self, c: &Clicked) {
        if !c.whole {
            self.leave_whole();
        }
        self.fold_panel(c.piece, false);
        if !c.whole {
            self.toggle_whole(c.piece);
        }
    }

    /// Where a clicked icon was, once it's gone from under the pointer: takes
    /// the second click, over whatever is there now.
    pub(super) fn catch_second_click(&mut self, ui: &Ui) {
        let Some(c) = &self.desks.clicked else { return };
        let id = Id::new("desk-second-click");
        let (now, at) = ui.input(|i| (i.time, i.pointer.latest_pos()));
        let held = ui
            .ctx()
            .read_response(id)
            .is_some_and(|r| r.is_pointer_button_down_on() || r.clicked());
        if now >= c.until && !held {
            self.desks.clicked = None;
            return;
        }
        let left = (c.until - now).max(0.0);
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
        // (Still under the pointer, it takes the click itself.)
        let there = |(p, r): &(Piece, Rect)| *p == c.piece && at.is_some_and(|at| r.contains(at));
        if !held && self.desks.tabs.iter().any(there) {
            return;
        }
        let resp = ui
            .interact(c.at, id, Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked()
            && let Some(c) = self.desks.clicked.take()
        {
            self.second_click(&c);
        }
    }

    /// One icon of a dock.
    fn dock_icon(&mut self, ui: &mut Ui, t: &Theme, all: &[Piece], p: Piece, active: bool, size: f32) {
        let tip = match p {
            // Its whole name, here.
            Piece::Widget(x) => tr(x.title()),
            _ => tr(p.title()),
        };
        let agent = p == Piece::Widget(Widget::Claude);
        let (_, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click_and_drag());
        let resp = if agent {
            crate::claude::mark::rail_look(ui, t, resp, tip, active)
        } else {
            w::tool_button_look(ui, t, resp, p.icon(), tip, active)
        };
        // An agent waiting for an answer or done meanwhile; something new.
        let dot = match p {
            _ if agent => self.claude.dot(t),
            Piece::Widget(Widget::Notifications) => (self.notes.unread > 0).then_some(t.accent),
            _ => None,
        };
        if let Some(c) = dot {
            ui.painter()
                .circle_filled(resp.rect.right_top() + vec2(-8.0, 8.0), 3.5, c);
        }
        self.dock_mark(ui, p, resp.rect);
        self.dock_press(ui, &resp, all, p, active);
    }

    fn dock_mark(&mut self, ui: &Ui, p: Piece, r: Rect) {
        match p {
            Piece::Tab(x) => cursor::mark(ui, Spot::PanelTab(x), r),
            Piece::Widget(x) => cursor::mark(ui, Spot::Rail(x), r),
            _ => {}
        }
        self.desks.tabs.push((p, r));
    }

    /// The whole dock moves by its rail or strip, wherever that's taken.
    fn dock_grip(&mut self, ui: &Ui, all: &[Piece], r: Rect) {
        let resp = ui.interact(r, ui.id().with(("dock-grip", all[0])), Sense::click_and_drag());
        if resp.drag_started() {
            self.grab_panel(all, r);
        }
        if resp.double_clicked()
            && let Some(p) = self.arrangement().stack_front(all[0])
        {
            self.fold_panel(p, false);
            self.toggle_whole(p);
        }
    }

    fn dock_rail(&mut self, ui: &mut Ui, t: &Theme, all: &[Piece], open: Option<Piece>, r: Rect) {
        self.dock_grip(ui, all, r);
        let widgets = matches!(all[0], Piece::Widget(_));
        // Settings covers the side panel: its button there leaves Settings
        // and shows it.
        let open = open.filter(|_| self.settings.is_none());
        let update = widgets && self.updater.prompt();
        let more = f32::from(update);
        let inner = r.shrink2(vec2(0.0, 1.0));
        let size = ((inner.height() - 6.0) / (all.len() as f32 + more) - 4.0).clamp(20.0, 34.0);
        let mut place = ui.new_child(egui::UiBuilder::new().id_salt(("dock-rail", all[0])).max_rect(inner));
        place.set_clip_rect(r.intersect(ui.clip_rect()));
        place.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for p in all {
                self.dock_icon(ui, t, all, *p, open == Some(*p), size);
            }
            ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                if update {
                    self.update_button(ui, t);
                }
            });
        });
    }

    fn dock_strip(&mut self, ui: &mut Ui, t: &Theme, all: &[Piece], open: Option<Piece>, r: Rect) {
        self.dock_grip(ui, all, r);
        let widgets = matches!(all[0], Piece::Widget(_));
        let place = egui::UiBuilder::new()
            .id_salt(("dock-strip", all[0]))
            .max_rect(r.shrink2(vec2(6.0, 0.0)))
            .layout(Layout::right_to_left(Align::Center));
        ui.scope_builder(place, |ui| {
            ui.set_clip_rect(r.intersect(ui.clip_rect()));
            ui.spacing_mut().item_spacing.x = 2.0;
            if widgets && self.updater.prompt() {
                self.update_button(ui, t);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let room = ui.available_width().max(60.0);
                // A narrow one's icons stand closer.
                let size = (room / all.len() as f32 - 2.0).clamp(22.0, TAB);
                let names = !self.shares_row(all[0]) && names_fit(ui, all, room);
                w::tab_scroll(ui, "panel-tabs", open, room, |ui, reveal| {
                    for p in all {
                        let active = open == Some(*p);
                        if names {
                            let resp = panel_name(ui, t, tr(p.title()), active);
                            self.dock_mark(ui, *p, resp.rect);
                            self.dock_press(ui, &resp, all, *p, active);
                        } else {
                            self.dock_icon(ui, t, all, *p, active, size);
                        }
                        if active && reveal {
                            ui.scroll_to_cursor(Some(Align::Center));
                        }
                    }
                });
            });
        });
    }

    /// The main desk's two docks lie side by side: icons alone name them.
    fn shares_row(&self, p: Piece) -> bool {
        let (tiles, _) = self.desks.view.lay_fit(self.desks.area, &self.desk_fit(&self.egui_ctx));
        let mut docks = tiles
            .iter()
            .filter(|x| x.what.stack().first().is_some_and(|f| *f != Piece::Charts));
        let (Some(a), Some(b)) = (docks.next(), docks.next()) else {
            return false;
        };
        let upright = |x: &Tile| self.dock_upright(x.what.stack()[0]);
        let mine = [a, b].iter().any(|x| x.what.stack().contains(&p));
        mine && !upright(a) && !upright(b) && a.rect.y_range().contains(b.rect.center().y)
    }

    /// The gaps beside the docks, where the agent's cursor drags them.
    pub(super) fn mark_edges(&self, ui: &Ui, seams: &[Seam]) {
        let tree = self.arrangement();
        for s in seams {
            for p in tree.docks_at(s).iter().flatten() {
                let (spot, size) = match (p, s.across) {
                    (Piece::Widget(_), _) => (Spot::SideEdge, vec2(8.0, 30.0)),
                    (_, true) => (Spot::PanelEdge, vec2(8.0, 30.0)),
                    (_, false) => (Spot::PanelEdge, vec2(30.0, 8.0)),
                };
                cursor::mark_free(ui, spot, Rect::from_center_size(s.rect.center(), size));
            }
        }
    }
}
