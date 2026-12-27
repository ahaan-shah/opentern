//! Making a desk: a blank Opentern with its name on the wall, and every
//! piece of the app in a tray below. Pieces are dragged onto it; the others
//! make room while one is held, so what shows is always what letting go
//! gives. The pieces are the real ones, live, only not to be used yet.
//! Enter keeps the desk: the tray goes, everything settles to its place.

use super::dock::Drawn;
use super::tree::{Fit, Path, Place, Shown, Tile, place_at};
use super::wall::wall;
use super::{Drag, Node, Piece, drag_seams, mini_map};
use crate::app::App;
use crate::i18n::tr;
use crate::icons::ph;
use crate::motion;
use crate::shell::CARD_R;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets as w;
use egui::{Align, Align2, Color32, CornerRadius, Id, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use std::collections::HashMap;

/// The strip with the desk's name, Cancel and Save.
const HEAD_H: f32 = 52.0;
const CHIP_H: f32 = 34.0;
const CHIP_GAP: f32 = 7.0;
/// Between the tray's rows and the window's edge.
const TRAY_PAD: f32 = 14.0;
/// How long the desk takes to settle once it's kept.
const SETTLE: f32 = 0.4;
/// The card that follows the pointer.
const GHOST: egui::Vec2 = vec2(168.0, 46.0);

/// A rectangle on springs: it goes to where it should be with a little
/// give, from wherever it is.
#[derive(Clone, Copy)]
struct Spring {
    at: [f32; 4],
    speed: [f32; 4],
}

fn sides(r: Rect) -> [f32; 4] {
    [r.left(), r.top(), r.right(), r.bottom()]
}

impl Spring {
    fn new(r: Rect) -> Spring {
        Spring {
            at: sides(r),
            speed: [0.0; 4],
        }
    }

    fn rect(&self) -> Rect {
        let [l, t, r, b] = self.at;
        Rect::from_min_max(pos2(l, t), pos2(r.max(l), b.max(t)))
    }

    /// Moves towards `to`; true while it's still on its way.
    fn step(&mut self, to: Rect, dt: f32, stiff: f32) -> bool {
        let to = sides(to);
        // Straight there, never past it: a chart hangs on its right edge, and
        // a pixel too far and back shook every candle.
        let damp = 2.0 * stiff.sqrt();
        let mut moving = false;
        for k in 0..4 {
            // In small steps, so a slow frame can't throw it.
            for _ in 0..4 {
                let h = dt.min(0.05) / 4.0;
                let left = to[k] - self.at[k];
                self.speed[k] += (stiff * left - damp * self.speed[k]) * h;
                self.at[k] += self.speed[k] * h;
                // (Its place came nearer while it was fast.)
                if left != 0.0 && (to[k] - self.at[k]) * left <= 0.0 {
                    (self.at[k], self.speed[k]) = (to[k], 0.0);
                }
            }
            if (to[k] - self.at[k]).abs() < 0.3 && self.speed[k].abs() < 4.0 {
                self.at[k] = to[k];
                self.speed[k] = 0.0;
            } else {
                moving = true;
            }
        }
        moving
    }
}

/// The piece in the hand.
struct Held {
    /// The one it shows.
    piece: Piece,
    /// All that's moving: a whole stack, the charts with their bars.
    load: Node,
    /// The desk without it, and with it where it would go.
    base: Option<Node>,
    place: Option<Place>,
    /// It was on the desk already: dropped off it, it's taken away.
    was_on: bool,
    ghost: Spring,
}

pub(crate) struct Builder {
    name: String,
    /// The name it opened with (one typed since is kept).
    given: String,
    /// The desk being changed; none makes a new one.
    of: Option<usize>,
    tree: Option<Node>,
    undo: Vec<Option<Node>>,
    held: Option<Held>,
    /// A panel moved on the desk itself, as it's used: no tray, no name,
    /// and letting go keeps it.
    quick: bool,
    /// The main desk's docks are what moves.
    main: bool,
    /// Where each piece is drawn, on its way to its tile.
    shown: HashMap<Piece, Spring>,
    /// The lit place the held piece would take.
    slot: Option<Spring>,
    seam: Option<(Path, usize)>,
    opened: f64,
    /// When Enter kept it.
    kept: Option<f64>,
    /// The tray's height as last drawn.
    tray_h: f32,
    /// For screenshots: a piece held here, as shares of the desk.
    still: Option<(Piece, [f32; 2])>,
}

impl Builder {
    pub(super) fn hold_for_still(&mut self, p: Piece, at: [f32; 2]) {
        self.still = Some((p, at));
    }
}

#[cfg(test)]
impl Builder {
    pub(super) fn tree(&self) -> Option<&Node> {
        self.tree.as_ref()
    }

    /// Where the panel with `p` is.
    pub(super) fn shown_at(&self, p: Piece) -> Option<Rect> {
        self.shown.get(&p).map(Spring::rect)
    }
}

/// What a tile's rect is kept under: a stack goes by its first piece.
fn key(what: &Shown) -> Option<Piece> {
    match what {
        Shown::Empty => None,
        Shown::Bar(p, _) | Shown::Inside(p) => Some(*p),
        stack => stack.stack().first().copied(),
    }
}

impl Builder {
    /// Desk `k` was taken away: the ones after it moved up.
    pub(super) fn desk_gone(&mut self, k: usize) {
        self.of = self.of.filter(|x| *x != k).map(|x| x - usize::from(x > k));
    }
}

impl App {
    /// Opens the builder on `tree` (none: a blank desk), to change desk `of`
    /// or make a new one.
    pub(crate) fn open_builder(&mut self, tree: Option<Node>, of: Option<usize>) {
        // (Everything open: folded panels are for using a desk.)
        let tree = tree.map(|n| n.unfolded().gathered());
        self.leave_whole();
        self.settings = None;
        self.layout.overview = false;
        self.modal = None;
        self.chart_ui.draw.cancel();
        self.chart_ui.draw.select(None);
        self.editor.home = false;
        self.egui_ctx.memory_mut(|m| m.stop_text_input());
        let name = match of {
            Some(k) => self.desks.list[k].title(),
            None => self.next_desk_name(),
        };
        self.desks.building = true;
        self.desks.build = Some(Builder {
            given: name.clone(),
            name,
            of,
            tree,
            undo: Vec::new(),
            held: None,
            quick: false,
            main: false,
            shown: HashMap::new(),
            slot: None,
            seam: None,
            opened: self.egui_ctx.input(|i| i.time),
            kept: None,
            tray_h: 2.0 * (CHIP_H + CHIP_GAP) + TRAY_PAD,
            still: None,
        });
        self.egui_ctx.request_repaint();
    }

    /// Takes a panel (or a whole stack) of the shown desk in the hand, to
    /// move it without opening the builder: `from` is where it was taken.
    pub(super) fn grab_panel(&mut self, pieces: &[Piece], from: Rect) {
        let k = self.desks.current;
        if self.settings.is_some() || self.overview_open() {
            return;
        }
        self.leave_whole();
        self.desks.clicked = None;
        self.chart_ui.draw.cancel();
        let ctx = self.egui_ctx.clone();
        let tree = self.arrangement();
        let mut b = Builder {
            name: self.desks.list[k].title(),
            given: String::new(),
            of: Some(k),
            tree: Some(tree),
            undo: Vec::new(),
            held: None,
            quick: true,
            main: self.desk_tree().is_none(),
            shown: HashMap::new(),
            slot: None,
            seam: None,
            opened: ctx.input(|i| i.time),
            kept: None,
            tray_h: 0.0,
            still: None,
        };
        // The rest slide over from where they are.
        let area = self.desks.area;
        if let Some(n) = &b.tree {
            let tiles = n.lay_fit(area, &self.desk_fit(&ctx)).0;
            b.shown = tiles
                .iter()
                .filter_map(|x| Some((key(&x.what)?, Spring::new(x.rect))))
                .collect();
        }
        hold(&mut b, pieces, from, ctx.input(|i| i.pointer.latest_pos()));
        self.desks.building = true;
        self.desks.build = Some(b);
        ctx.request_repaint();
    }

    fn close_builder(&mut self) {
        self.desks.build = None;
        self.desks.building = false;
        self.desks.shown_at = self.egui_ctx.input(|i| i.time);
        self.egui_ctx.request_repaint();
    }

    /// Enter, once everything has settled: the desk is made or changed.
    fn keep_desk(&mut self, b: Builder) {
        let Some(tree) = b.tree.and_then(|n| n.tidy(false)) else {
            return self.close_builder();
        };
        self.close_builder();
        // From where everything is now to its place on the desk itself.
        let from: Vec<_> = b.shown.iter().map(|(p, s)| (*p, s.rect())).collect();
        match b.of {
            Some(k) if self.desks.list[k].tree.is_none() => {
                // The main desk's docks: what's open in them is the layout's.
                self.desks.list[k].plan = Some(tree.unfolded()).filter(|n| !n.same_places(&Node::main()));
                self.save_desks();
            }
            Some(k) if b.quick => {
                self.desks.list[k].tree = Some(tree);
                self.ws.changed += 1;
                self.save_desks();
            }
            Some(k) => {
                self.rename_desk(k, &b.name);
                self.desks.list[k].tree = Some(tree);
                self.save_desks();
            }
            None => {
                let name = match b.name.trim() {
                    "" => self.next_desk_name(),
                    n => n.to_string(),
                };
                self.add_desk(&name, tree);
            }
        }
        // It's on screen already: no fade.
        self.desks.shown_at = f64::NEG_INFINITY;
        self.desks.glide.start_from(from.into_iter());
    }

    /// The builder, over the whole window.
    pub(crate) fn desk_builder(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(mut b) = self.desks.build.take() else { return };
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let dt = ctx.input(|i| i.stable_dt);
        let full = ui.max_rect();
        ui.painter().rect_filled(full, CornerRadius::ZERO, t.sidebar);
        if b.quick {
            // The title row stays; nothing in it is for now.
            ui.scope(|ui| {
                ui.disable();
                self.workspace_panel(ui, t);
            });
        }

        // In: the tray comes up. Out: it goes, and the desk grows into the
        // place it will have.
        let into = motion::ease_out(((now - b.opened) as f32 / 0.34).clamp(0.0, 1.0));
        let out = b.kept.map_or(0.0, |at| {
            motion::ease_in_out(((now - at) as f32 / SETTLE).clamp(0.0, 1.0))
        });
        // (`out` places the desk; a quick one is in its place already.)
        let done = out >= 1.0;
        if into < 1.0 || b.kept.is_some() {
            ctx.request_repaint();
        }
        let chrome = into * (1.0 - out);

        let real = full.with_min_y(full.top() + crate::workspaces::BAR_H);
        let made = Rect::from_min_max(
            pos2(full.left() + 14.0, full.top() + HEAD_H),
            pos2(full.right() - 14.0, full.bottom() - b.tray_h - 12.0),
        );
        let mix = |x: f32, y: f32| motion::lerp(x, y, if b.quick { 1.0 } else { out });
        let desk = Rect::from_min_max(
            pos2(mix(made.left(), real.left()), mix(made.top(), real.top())),
            pos2(mix(made.right(), real.right()), mix(made.bottom(), real.bottom())),
        );

        if self.builder_keys(&ctx, &mut b, now) {
            return self.close_builder();
        }
        let mut pointer = ctx.input(|i| i.pointer.latest_pos());
        if let Some((p, [x, y])) = b.still {
            pointer = Some(desk.min + vec2(desk.width() * x, desk.height() * y));
            if b.held.is_none() {
                hold(&mut b, &[p], Rect::from_center_size(desk.center(), GHOST), pointer);
            }
        }
        if !b.quick {
            // The name and the ready-made desks, until something is on it.
            let bare =
                !b.tree.as_ref().is_some_and(Node::has_panel) && b.held.as_ref().is_none_or(|h| h.place.is_none());
            let bare = motion::toggle(&ctx, Id::new("desk-wall-name"), bare, motion::STANDARD) * chrome.max(0.0);
            // The dots mind a held piece, and a bare pointer a little (less
            // so towards the board's edge, where it leaves them).
            let held = motion::toggle(&ctx, Id::new("desk-wall-held"), b.held.is_some(), motion::STANDARD);
            let hand = pointer.map(|p| {
                let edge = (p - desk.min).min_elem().min((desk.max - p).min_elem());
                (p, motion::lerp(0.5 * (edge / 40.0).clamp(0.0, 1.0), 1.0, held))
            });
            wall(ui, t, desk, made, hand, (now - b.opened) as f32, chrome.max(0.0), bare);
            self.builder_starters(ui, t, &mut b, desk, bare);
        }

        // What letting go now would give.
        let fit = if b.quick { self.desk_fit(&ctx) } else { Fit::default() };
        self.desks.docked = fit.docks.is_some();
        if let Some(h) = b.held.as_mut() {
            h.place = pointer.and_then(|p| place_at(h.base.as_ref(), h.piece, p, desk, &fit));
        }
        let view = match &b.held {
            Some(h) => with_held(h, b.main),
            None => b.tree.clone(),
        };
        let (tiles, seams) = view.as_ref().map(|n| n.lay_fit(desk, &fit)).unwrap_or_default();
        self.desks.area = desk;
        self.desks.view = view.unwrap_or(Node::Empty);
        self.builder_tiles(ui, t, &mut b, &tiles, dt, out);
        if b.held.is_none() && b.kept.is_none() && !b.quick {
            self.builder_seams(ui, t, &mut b, &seams);
        }
        self.builder_slot(ui, t, &mut b, &tiles, dt);
        if b.kept.is_none() && !b.quick {
            self.builder_handles(ui, t, &mut b, &tiles, pointer);
        }

        let mut act = Act::None;
        if chrome > 0.0 && !b.quick {
            act = self.builder_head(ui, t, &mut b, full, chrome);
            self.builder_tray(ui, t, &mut b, full, chrome, pointer);
        }
        self.builder_ghost(&ctx, t, &mut b, desk, dt, pointer);
        match act {
            Act::None => {}
            Act::Cancel => return self.close_builder(),
            Act::Keep => keep(&mut b, now),
        }
        if b.quick && b.held.is_none() && b.kept.is_none() {
            keep(&mut b, now);
        }
        if b.kept.is_some() && done {
            return self.keep_desk(b);
        }
        // Nothing floats over a chart that's only being looked at.
        self.favbar.charts_pass = 0;
        self.desks.build = Some(b);
    }

    /// Enter, Esc and Ctrl+Z. True when Esc leaves it.
    fn builder_keys(&mut self, ctx: &egui::Context, b: &mut Builder, now: f64) -> bool {
        if b.kept.is_some() {
            return false;
        }
        let typing = ctx.egui_wants_keyboard_input();
        let (enter, esc) = ctx.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
        let undo = !typing && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z));
        if enter && b.held.is_none() {
            keep(b, now);
        }
        if esc && b.quick {
            return true;
        }
        if esc && b.held.take().is_some() {
            b.slot = None;
        } else if esc && !typing && !self.typing_last {
            return true;
        }
        if undo
            && b.held.is_none()
            && let Some(tree) = b.undo.pop()
        {
            b.tree = tree;
        }
        false
    }

    /// The pieces themselves, each on its way to its tile.
    fn builder_tiles(&mut self, ui: &mut Ui, t: &Theme, b: &mut Builder, tiles: &[Tile], dt: f32, out: f32) {
        self.desks.tabs.clear();
        let held = b.held.as_ref().map(|h| h.load.pieces()).unwrap_or_default();
        b.shown.retain(|p, _| tiles.iter().any(|x| key(&x.what) == Some(*p)));
        for tile in tiles {
            let Some(k) = key(&tile.what) else { continue };
            let all_held = match &tile.what {
                Shown::Bar(..) | Shown::Inside(_) => held.contains(&k),
                other => other.stack().iter().all(|p| held.contains(p)),
            };
            if all_held {
                // Its place is lit instead.
                continue;
            }
            // A piece just let go of comes from where its place was lit.
            let start = b.slot.filter(|_| held.is_empty()).map_or(tile.rect, |s| {
                if s.rect().center().distance(tile.rect.center()) < 80.0 {
                    s.rect()
                } else {
                    tile.rect
                }
            });
            let s = b.shown.entry(k).or_insert_with(|| Spring::new(start));
            if out > 0.0 && !b.quick {
                *s = Spring::new(tile.rect);
            } else if s.step(tile.rect, dt, 580.0) {
                ui.ctx().request_repaint();
            }
            let rect = s.rect();
            // (Drawn with the chart.)
            if matches!(tile.what, Shown::Inside(_)) {
                continue;
            }
            let place = egui::UiBuilder::new().id_salt(("desk-made", k)).max_rect(rect);
            let mut child = ui.new_child(place);
            child.set_clip_rect(rect.intersect(ui.clip_rect()));
            child.disable();
            // Nothing of the wall through it.
            if self.desks.docked {
            } else if !matches!(tile.what, Shown::Bar(..)) {
                ui.painter().rect_filled(rect, CornerRadius::same(CARD_R as u8), t.bg);
            } else {
                ui.painter().rect_filled(rect, CornerRadius::ZERO, t.sidebar);
            }
            // There, but not the point yet: the handles are.
            child.set_opacity(motion::lerp(if b.quick { 0.8 } else { 0.62 }, 1.0, out));
            self.desk_tile(&mut child, t, &Drawn::still(tile, rect));
        }
    }

    fn builder_seams(&mut self, ui: &mut Ui, t: &Theme, b: &mut Builder, seams: &[super::Seam]) {
        let Some(mut tree) = b.tree.take() else { return };
        let before = tree.clone();
        let started = b.seam.is_none();
        let state = drag_seams(ui, t, seams, &mut b.seam, |s, to, free| {
            tree.slide(s, to.unwrap_or((s.span.0 + s.span.1) / 2.0), free)
        });
        if started && b.seam.is_some() || (state == Drag::Done && started) {
            b.undo.push(Some(before));
        }
        if state == Drag::Moving {
            // The pieces keep up with the pointer while a seam moves.
            b.shown.clear();
        }
        b.tree = Some(tree);
    }

    /// The place the held piece would take, lit; it grows out of the card
    /// in the hand, so it reads as being pulled in.
    fn builder_slot(&mut self, ui: &mut Ui, t: &Theme, b: &mut Builder, tiles: &[Tile], dt: f32) {
        let Some(h) = &b.held else {
            b.slot = None;
            return;
        };
        let load = h.load.pieces();
        let mine = |x: &&Tile| match &x.what {
            Shown::Bar(p, _) | Shown::Inside(p) => load.contains(p) && x.rect.height() > 0.0,
            other => other.stack().iter().any(|p| load.contains(p)),
        };
        let all = tiles.iter().filter(mine).map(|x| x.rect);
        let Some(whole) = all.reduce(Rect::union).filter(|_| h.place.is_some()) else {
            b.slot = None;
            return;
        };
        let s = b.slot.get_or_insert_with(|| Spring::new(h.ghost.rect()));
        if s.step(whole, dt, 720.0) {
            ui.ctx().request_repaint();
        }
        let r = s.rect();
        let round = CornerRadius::same(CARD_R as u8);
        let p = ui.painter();
        p.rect_filled(r, round, motion::with_alpha(t.accent, if t.dark { 0.13 } else { 0.16 }));
        p.rect_stroke(
            r,
            round,
            Stroke::new(1.5, motion::with_alpha(t.accent, 0.9)),
            StrokeKind::Inside,
        );
        // Joining others as a tab: its own lit, over the light.
        for (q, tab) in &self.desks.tabs {
            if load.contains(q) && matches!(h.place, Some(Place::Into(..))) {
                p.rect_filled(*tab, CornerRadius::same(7), t.accent);
                w::paint_icon(p, tab.center(), q.icon(), 16.0, t.on_accent);
            }
        }
        // A glow just inside the edge.
        for k in 1..=5 {
            let a = 0.10 * (1.0 - k as f32 / 6.0);
            let inner = CornerRadius::same((CARD_R as u8).saturating_sub(k));
            let line = Stroke::new(1.0, motion::with_alpha(t.accent, a));
            p.rect_stroke(r.shrink(1.0 + k as f32), inner, line, StrokeKind::Inside);
        }
    }

    /// The handles on the desk: a chip for each piece, to drag it by or
    /// take it away, and the whole of a tile drags its front piece.
    fn builder_handles(&mut self, ui: &mut Ui, t: &Theme, b: &mut Builder, tiles: &[Tile], pointer: Option<Pos2>) {
        let mut take = None;
        let mut away = None;
        let mut front = None;
        for tile in tiles {
            let Some(k) = key(&tile.what) else { continue };
            let Some(rect) = b.shown.get(&k).map(Spring::rect) else {
                continue;
            };
            let (pieces, on) = match &tile.what {
                Shown::Bar(p, _) | Shown::Inside(p) => (vec![*p], 0),
                Shown::Stack(v, on) | Shown::Folded(v, on, _) => (v.clone(), *on),
                Shown::Empty => continue,
            };
            // The held piece is joining these: its place is lit instead.
            if b.held.as_ref().is_some_and(|h| pieces.contains(&h.piece)) {
                continue;
            }
            let strip = rect.with_max_y(rect.top() + super::tree::STACK_H);
            // (The toolbar and the date ranges go with the chart.)
            let inside = matches!(tile.what, Shown::Inside(_));
            let whole = ui
                .interact(rect.shrink(2.0), Id::new(("desk-tile", k)), Sense::click_and_drag())
                .on_hover_cursor(egui::CursorIcon::Grab);
            if whole.drag_started() && inside {
                take = Some((vec![Piece::Charts], rect));
            } else if whole.drag_started() {
                // By the strip with the tabs, all of them; else the one in
                // front.
                let by = ui.input(|i| i.pointer.press_origin());
                let all = pieces.len() > 1 && by.is_some_and(|p| strip.contains(p));
                take = Some((if all { pieces.clone() } else { vec![pieces[on]] }, rect));
            }
            // Side by side in the middle; as many rows as it takes.
            let sizes: Vec<f32> = pieces.iter().map(|p| chip_w(ui, *p) + 20.0).collect();
            let upright = matches!(tile.what, Shown::Bar(_, true));
            let room = (rect.width() - 16.0).max(40.0);
            for (p, spot) in pieces.iter().zip(rows(&sizes, room, rect.center(), CHIP_H, CHIP_GAP)) {
                let small = upright || rect.width() < sizes[0] + 8.0;
                let spot = if small {
                    Rect::from_center_size(rect.center(), vec2(36.0, CHIP_H + 22.0))
                } else {
                    spot
                };
                let resp = ui
                    .interact(spot, Id::new(("desk-handle", *p)), Sense::click_and_drag())
                    .on_hover_cursor(egui::CursorIcon::Grab);
                let cross = if small {
                    Rect::from_center_size(pos2(spot.center().x, spot.bottom() - 14.0), vec2(22.0, 22.0))
                } else {
                    Rect::from_center_size(pos2(spot.right() - 15.0, spot.center().y), vec2(22.0, 22.0))
                };
                let x = ui
                    .interact(cross, Id::new(("desk-away", *p)), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let lit = motion::toggle(
                    ui.ctx(),
                    resp.id.with("lit"),
                    resp.hovered() || x.hovered(),
                    motion::MICRO,
                );
                handle(ui, t, spot, *p, small, pieces[on] == *p && pieces.len() > 1, lit);
                let h = motion::hover(&x);
                ui.painter()
                    .rect_filled(cross, CornerRadius::same(6), motion::with_alpha(t.hover_wash(), h));
                let ink = motion::lerp_color(t.text3, t.text, h);
                w::paint_icon(ui.painter(), cross.center(), ph::X, 11.0, ink);
                if resp.drag_started() {
                    take = Some((vec![if inside { Piece::Charts } else { *p }], spot));
                }
                if resp.clicked() {
                    front = Some(*p);
                }
                if x.clicked() {
                    away = Some(*p);
                }
            }
        }
        // The tabs, where the hand goes first.
        for (p, r) in self.desks.tabs.clone() {
            let resp = ui
                .interact(r, Id::new(("desk-tab-handle", p)), Sense::click_and_drag())
                .on_hover_cursor(egui::CursorIcon::Grab)
                .tip(tr(p.title()));
            let lit = motion::hover(&resp);
            ui.painter()
                .rect_filled(r, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), lit));
            if resp.drag_started() {
                take = Some((vec![p], r));
            }
            if resp.clicked() {
                front = Some(p);
            }
        }
        if let Some(p) = front
            && let Some(n) = b.tree.as_mut()
        {
            n.bring(p);
        }
        if let Some(p) = away {
            b.undo.push(b.tree.clone());
            b.tree = b.tree.as_ref().and_then(|n| n.dropped(p));
        }
        if let Some((all, from)) = take {
            hold(b, &all, from, pointer);
        }
    }

    /// A few desks to start from, at the foot of a blank one: a click puts
    /// all of it there, to keep or change.
    fn builder_starters(&mut self, ui: &mut Ui, t: &Theme, b: &mut Builder, desk: Rect, k: f32) {
        const CARD: egui::Vec2 = vec2(122.0, 76.0);
        const LABEL: f32 = 24.0;
        const BETWEEN: f32 = 14.0;
        let all = super::starters();
        let wide = all.len() as f32 * (CARD.x + BETWEEN) - BETWEEN;
        if k <= 0.01 || desk.height() < 420.0 || desk.width() < wide + 60.0 {
            return;
        }
        let since = (ui.input(|i| i.time) - b.opened) as f32;
        let mut x = desk.center().x - wide / 2.0;
        let y = desk.bottom() - CARD.y - LABEL - 22.0;
        for (i, (name, tree)) in all.into_iter().enumerate() {
            // One after another, once the name is there.
            let come = motion::ease_out(((since - 0.55 - i as f32 * 0.05) / 0.35).clamp(0.0, 1.0));
            if come < 1.0 {
                ui.ctx().request_repaint();
            }
            let a = k * come;
            let r = Rect::from_min_size(pos2(x, y + (1.0 - come) * 10.0), CARD);
            x += CARD.x + BETWEEN;
            let hit = r.with_max_y(r.bottom() + LABEL);
            let mut place = ui.new_child(egui::UiBuilder::new().id_salt(("desk-starter", i)).max_rect(hit));
            place.multiply_opacity(a);
            let resp = place
                .interact(hit, Id::new(("desk-starter", i)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let lit = motion::hover(&resp);
            let r = r.translate(vec2(0.0, -2.0 * lit));
            let p = place.painter();
            let round = CornerRadius::same(9);
            if lit > 0.0 {
                let shade = egui::Shadow {
                    offset: [0, 6],
                    blur: 18,
                    spread: 0,
                    color: motion::with_alpha(t.shadow(), 0.8 * lit),
                };
                p.add(shade.as_shape(r, round));
            }
            mini_map(p, t, r, &tree, lit);
            let edge = motion::lerp_color(t.edge(), t.accent, lit);
            p.rect_stroke(r, round, Stroke::new(1.0, edge), StrokeKind::Inside);
            p.text(
                pos2(r.center().x, r.bottom() + 14.0),
                Align2::CENTER_CENTER,
                tr(name),
                theme::medium(12.0),
                motion::lerp_color(t.text2, t.text, lit),
            );
            if resp.clicked() && b.held.is_none() && b.kept.is_none() {
                b.undo.push(b.tree.take());
                b.tree = Some(tree);
                if b.name == b.given {
                    b.name = tr(name).to_string();
                }
            }
        }
    }

    /// The desk's name, Cancel and Save, in the title bar's place.
    fn builder_head(&mut self, ui: &mut Ui, t: &Theme, b: &mut Builder, full: Rect, k: f32) -> Act {
        let head = full
            .with_max_y(full.top() + HEAD_H)
            .translate(vec2(0.0, (k - 1.0) * 18.0));
        let own = self.own_titlebar && crate::titlebar::shown(ui.ctx());
        if own {
            crate::titlebar::drag_area(ui, head, self.titlebar_drag);
        }
        let mut act = Act::None;
        let mut solid = Rect::NOTHING;
        let can = b.tree.as_ref().is_some_and(Node::has_panel);
        let inner = head.shrink2(vec2(14.0, 0.0)).with_max_x(head.right() - 8.0);
        let mut bar = ui.new_child(egui::UiBuilder::new().id_salt("desk-head").max_rect(inner));
        bar.multiply_opacity(k);
        bar.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if own {
                crate::titlebar::buttons(ui, t);
                ui.add_space(10.0);
            }
            ui.spacing_mut().item_spacing.x = 8.0;
            if w::button(ui, w::Kind::Primary, can, None, tr("Save desk")).clicked() {
                act = Act::Keep;
            }
            if w::button(ui, w::Kind::Secondary, true, None, tr("Cancel")).clicked() {
                act = Act::Cancel;
            }
            solid = ui.min_rect();
        });
        // The name, in the middle, looking like a title until it's typed in.
        let font = theme::semibold(16.0);
        let wide = ui
            .painter()
            .layout_no_wrap(b.name.clone(), font.clone(), t.text)
            .size()
            .x;
        let field = Rect::from_center_size(head.center(), vec2((wide + 34.0).clamp(140.0, 360.0), 32.0));
        let id = Id::new("desk-name");
        let over = ui.rect_contains_pointer(field);
        let on = ui.memory(|m| m.has_focus(id));
        let lit = motion::toggle(ui.ctx(), id.with("lit"), over || on, motion::MICRO);
        let p = ui.painter();
        p.rect_filled(field, CornerRadius::same(8), motion::with_alpha(t.field(), lit * k));
        let edge = if on { t.accent } else { t.border };
        p.rect_stroke(
            field,
            CornerRadius::same(8),
            Stroke::new(1.0, motion::with_alpha(edge, lit * k)),
            StrokeKind::Inside,
        );
        // It can be typed in: a pencil by it, until it is.
        let hint = motion::with_alpha(t.text3, (1.0 - lit) * k);
        let by = head.center().x + (wide / 2.0).min(170.0) + 16.0;
        w::paint_icon(p, pos2(by, field.center().y), ph::PENCIL_SIMPLE, 13.0, hint);
        let mut name = ui.new_child(egui::UiBuilder::new().max_rect(field.shrink2(vec2(10.0, 5.0))));
        name.multiply_opacity(k);
        name.add(
            egui::TextEdit::singleline(&mut b.name)
                .id(id)
                .font(font)
                .frame(egui::Frame::NONE)
                .margin(vec2(0.0, 0.0))
                .char_limit(40)
                .horizontal_align(Align::Center)
                .desired_width(field.width() - 20.0),
        );
        // What a press must reach rather than move the window.
        if !ui.input(|i| i.pointer.any_down()) {
            let on = ui.ctx().pointer_hover_pos();
            self.titlebar_drag = !on.is_some_and(|p| solid.contains(p) || field.contains(p));
        }
        act
    }

    /// Every piece there is, along the bottom. The ones on the desk are lit;
    /// a click puts a piece where it usually goes, or takes it off.
    fn builder_tray(&mut self, ui: &mut Ui, t: &Theme, b: &mut Builder, full: Rect, k: f32, pointer: Option<Pos2>) {
        let all = Piece::ALL;
        let sizes: Vec<f32> = all.iter().map(|p| chip_w(ui, *p)).collect();
        let room = full.width() - 2.0 * TRAY_PAD - 20.0;
        let lines = rows(&sizes, room, Pos2::ZERO, CHIP_H, CHIP_GAP);
        let tall = lines.iter().map(|r| r.bottom()).fold(0.0_f32, f32::max) * 2.0;
        b.tray_h = tall + 2.0 * TRAY_PAD;
        let c = pos2(
            full.center().x,
            full.bottom() - TRAY_PAD - tall / 2.0 + (1.0 - k) * (b.tray_h + 10.0),
        );
        let mut take = None;
        let mut put = None;
        for (i, (p, r)) in all.iter().zip(lines).enumerate() {
            let r = r.translate(c.to_vec2());
            // They come up one after another, quickly.
            let late = (i as f32 * 0.012).min(0.2);
            let a = ((k - late) / (1.0 - late)).clamp(0.0, 1.0);
            let on = b.tree.as_ref().is_some_and(|n| n.has(*p));
            let mine = b.held.as_ref().is_some_and(|h| h.piece == *p);
            let resp = ui
                .interact(r, Id::new(("desk-chip", *p)), Sense::click_and_drag())
                .on_hover_cursor(egui::CursorIcon::Grab);
            let lit = motion::toggle(ui.ctx(), resp.id.with("lit"), resp.hovered() && !mine, motion::MICRO);
            chip(ui, t, r.translate(vec2(0.0, -2.0 * lit)), *p, on, mine, lit, a);
            if resp.drag_started() {
                take = Some((*p, r));
            }
            if resp.clicked() {
                put = Some((*p, on));
            }
        }
        if b.kept.is_some() {
            return;
        }
        // The charts' own bars need charts.
        let lone = |p: Piece| p.of_charts() && b.tree.as_ref().is_none_or(|n| !n.takes(p));
        if let Some(p) = put.map(|(p, _)| p).or(take.map(|(p, _)| p)).filter(|p| lone(*p)) {
            return self.bar_needs_charts(p);
        }
        if let Some((p, on)) = put {
            b.undo.push(b.tree.clone());
            if on {
                b.tree = b.tree.as_ref().and_then(|n| n.dropped(p));
            } else {
                b.tree = Node::with_usual(b.tree.take(), p).map(Node::gathered);
            }
        }
        if let Some((p, from)) = take {
            hold(b, &[p], from, pointer);
        }
    }

    /// The card in the hand, a little behind the pointer, and letting go.
    fn builder_ghost(
        &mut self,
        ctx: &egui::Context,
        t: &Theme,
        b: &mut Builder,
        desk: Rect,
        dt: f32,
        pointer: Option<Pos2>,
    ) {
        let Some(h) = b.held.as_mut() else { return };
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        let at = pointer.unwrap_or(desk.center());
        if h.ghost.step(Rect::from_center_size(at, GHOST), dt, 1250.0) {
            ctx.request_repaint();
        }
        let r = h.ghost.rect();
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("desk-ghost")));
        let round = CornerRadius::same(12);
        let shade = egui::Shadow {
            offset: [0, 14],
            blur: 36,
            spread: 0,
            color: t.shadow(),
        };
        p.add(shade.as_shape(r, round));
        p.rect_filled(r, round, t.popup());
        let edge = if h.place.is_some() { t.accent } else { t.border };
        p.rect_stroke(r, round, Stroke::new(1.0, edge), StrokeKind::Inside);
        w::paint_icon(&p, pos2(r.left() + 24.0, r.center().y), h.piece.icon(), 18.0, t.accent);
        p.text(
            pos2(r.left() + 42.0, r.center().y),
            Align2::LEFT_CENTER,
            super::shorten(tr(h.piece.title()), 17),
            theme::semibold(13.0),
            t.text,
        );
        // How many it is, for a whole stack.
        let n = h.load.pieces().iter().filter(|p| !p.is_bar()).count();
        if n > 1 {
            let c = pos2(r.right() - 4.0, r.top() + 4.0);
            p.circle_filled(c, 10.0, t.accent);
            p.text(
                c,
                Align2::CENTER_CENTER,
                n.to_string(),
                theme::semibold(11.0),
                t.on_accent,
            );
        }
        if b.still.is_none() && !ctx.input(|i| i.pointer.any_down()) {
            let h = b.held.take().expect("it's held");
            // (On the desk itself, letting go off it changes nothing.)
            if h.place.is_some() || (h.was_on && !b.quick) {
                b.undo.push(b.tree.clone());
                b.tree = with_held(&h, b.main);
            }
            ctx.request_repaint();
        }
    }
}

enum Act {
    None,
    Cancel,
    Keep,
}

fn keep(b: &mut Builder, now: f64) {
    if b.kept.is_none() && b.tree.as_ref().is_some_and(Node::has_panel) {
        b.held = None;
        // Room left empty is closed before it settles.
        b.tree = b.tree.take().and_then(|n| n.tidy(false));
        b.kept = Some(now);
    }
}

/// The desk as it is with the held piece where it would go.
fn with_held(h: &Held, main: bool) -> Option<Node> {
    match &h.place {
        Some(place) => {
            let mut n = h.base.clone().unwrap_or(Node::Empty);
            n.place(h.load.clone(), place);
            n.tidy(true).map(|n| if main { n } else { n.gathered() })
        }
        // (The charts gone, their bars go too.)
        None if h.load.has(Piece::Charts) && !main => h.base.as_ref().and_then(|n| n.dropped(Piece::Charts)),
        None => h.base.clone(),
    }
}

fn hold(b: &mut Builder, all: &[Piece], from: Rect, pointer: Option<Pos2>) {
    let at = pointer.unwrap_or(from.center());
    let from = Rect::from_center_size(at, from.size().min(GHOST));
    let was_on = b.tree.as_ref().is_some_and(|n| n.has(all[0]));
    let load = match &b.tree {
        Some(n) if was_on => n.carry(all),
        n => Node::fresh(all[0], n.as_ref()),
    };
    // A stack goes by the tab in front.
    let front = load.pieces().into_iter().find(|p| all.contains(p) && load.in_front(*p));
    b.held = Some(Held {
        piece: front.unwrap_or(all[0]),
        base: b.tree.as_ref().and_then(|n| n.without_all(&load.pieces())),
        load,
        place: None,
        was_on,
        ghost: Spring::new(from),
    });
    b.slot = None;
}

/// Places things this wide in centred rows no wider than `room`, round `c`.
fn rows(sizes: &[f32], room: f32, c: Pos2, h: f32, gap: f32) -> Vec<Rect> {
    let mut lines: Vec<(usize, f32)> = Vec::new();
    for s in sizes {
        match lines.last_mut() {
            Some((n, w)) if *w + gap + s <= room => {
                *n += 1;
                *w += gap + s;
            }
            _ => lines.push((1, *s)),
        }
    }
    let tall = lines.len() as f32 * (h + gap) - gap;
    let mut out = Vec::with_capacity(sizes.len());
    let mut y = c.y - tall / 2.0;
    let mut left = sizes.iter();
    for (n, wide) in lines {
        let mut x = c.x - wide / 2.0;
        for s in left.by_ref().take(n) {
            out.push(Rect::from_min_size(pos2(x, y), vec2(*s, h)));
            x += s + gap;
        }
        y += h + gap;
    }
    out
}

fn chip_w(ui: &Ui, p: Piece) -> f32 {
    let text = ui
        .painter()
        .layout_no_wrap(tr(p.title()).to_string(), theme::medium(12.5), Color32::WHITE);
    (text.size().x + 47.0).ceil()
}

/// A piece in the tray.
#[allow(clippy::too_many_arguments)]
fn chip(ui: &Ui, t: &Theme, r: Rect, p: Piece, on: bool, held: bool, lit: f32, a: f32) {
    let q = ui.painter();
    let round = CornerRadius::same(9);
    let fade = |c: Color32| motion::with_alpha(c, a * if held { 0.35 } else { 1.0 });
    if lit > 0.0 {
        let shade = egui::Shadow {
            offset: [0, 5],
            blur: 16,
            spread: 0,
            color: motion::with_alpha(t.shadow(), 0.7 * lit * a),
        };
        q.add(shade.as_shape(r, round));
    }
    let base = if on { t.tint(t.accent, 0.14) } else { t.card };
    q.rect_filled(r, round, fade(motion::lerp_color(base, t.elevated, lit * 0.7)));
    let edge = if on {
        motion::with_alpha(t.accent, 0.55)
    } else {
        t.edge()
    };
    q.rect_stroke(r, round, Stroke::new(1.0, fade(edge)), StrokeKind::Inside);
    let ink = if on {
        t.accent
    } else {
        motion::lerp_color(t.text2, t.text, lit)
    };
    w::paint_icon(q, pos2(r.left() + 20.0, r.center().y), p.icon(), 16.0, fade(ink));
    q.text(
        pos2(r.left() + 35.0, r.center().y),
        Align2::LEFT_CENTER,
        tr(p.title()),
        theme::medium(12.5),
        fade(ink),
    );
}

/// A piece's handle on the desk.
fn handle(ui: &Ui, t: &Theme, r: Rect, p: Piece, small: bool, front: bool, lit: f32) {
    let q = ui.painter();
    let round = CornerRadius::same(10);
    let shade = egui::Shadow {
        offset: [0, 4],
        blur: 18,
        spread: 0,
        color: motion::with_alpha(t.shadow(), 0.8),
    };
    q.add(shade.as_shape(r, round));
    q.rect_filled(r, round, motion::lerp_color(t.popup(), t.elevated, lit));
    let edge = if front {
        motion::with_alpha(t.accent, 0.7)
    } else {
        t.edge()
    };
    q.rect_stroke(r, round, Stroke::new(1.0, edge), StrokeKind::Inside);
    if small {
        w::paint_icon(q, pos2(r.center().x, r.top() + 18.0), p.icon(), 16.0, t.text);
        return;
    }
    w::paint_icon(q, pos2(r.left() + 20.0, r.center().y), p.icon(), 16.0, t.accent);
    q.text(
        pos2(r.left() + 35.0, r.center().y),
        Align2::LEFT_CENTER,
        tr(p.title()),
        theme::medium(12.5),
        t.text,
    );
}
