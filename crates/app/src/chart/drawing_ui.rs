//! Placing, selecting and moving drawings on the chart.

use super::Chart;
use super::draw::{self, Anchor, DrawStyle, Drawing, Geo, Part, Tool};
use super::paint::{XMap, YMap};
use crate::claude::cursor::{self, Spot};
use egui::{Pos2, Rect, Response, Ui};

/// Where one would take hold of a drawing: a point of it in view, the middle
/// of a side, or the nearest place in view.
fn grab(d: &Drawing, g: &Geo) -> Option<Pos2> {
    let pts: Vec<Pos2> = d.pts.iter().map(|a| g.pos(*a)).collect();
    let mids = pts.windows(2).map(|w| w[0].lerp(w[1], 0.5));
    let inside = g.rect.shrink(4.0);
    mids.chain(pts.iter().copied())
        .find(|p| inside.contains(*p))
        .or_else(|| pts.first().map(|p| inside.clamp(*p)))
}

/// The drawing toolbar's state, as the chart needs it this frame.
pub struct Tools<'a> {
    pub tool: Tool,
    /// The magnet, with its held key taken into account.
    pub magnet: bool,
    /// The straight-lines key is held (`keys::Hold::Straight`).
    pub straight: bool,
    pub lock_all: bool,
    pub hide_all: bool,
    /// The style a new drawing of this tool starts with.
    pub style: &'a dyn Fn(Tool) -> DrawStyle,
    /// The intervals a new drawing shows on, from the one it's made on.
    pub shows: draw::Shows,
    /// Symbol logos for the legend.
    pub logos: Option<&'a crate::logos::Logos>,
}

#[derive(Default)]
pub struct DrawUi {
    pub selected: Option<u64>,
    /// More drawings picked with Ctrl (Cmd on a Mac) or a box, besides
    /// `selected`: they move and are deleted together.
    pub also: Vec<u64>,
    /// Ctrl+drag on an empty spot: the box being drawn (from, to).
    boxing: Option<(Pos2, Pos2)>,
    /// The drag moves every selected drawing.
    group_drag: bool,
    /// The drag moves a callout's bubble (`draw::is_bubble`).
    bubble_drag: bool,
    /// A text was just placed: the bar's box takes the keyboard for it.
    pub(crate) write: Option<u64>,
    /// A handle changed this drawing's look (a text's size or width).
    pub(crate) restyled: Option<u64>,
    pub hovered: Option<u64>,
    placing: Option<Drawing>,
    clicks: usize,
    drag: Option<(u64, Part, Anchor)>,
    /// Where the drag began, for moving a drawing straight.
    drag_start: Option<Anchor>,
    /// For screenshots: a drawing shown as if moved by its body, with no
    /// drag under way; the next press anywhere on the chart lets it go.
    held: Option<u64>,
    zoom_from: Option<Pos2>,
    /// The quick measure on screen (the Measure tool, or Shift+drag).
    measure: Option<Measure>,
    /// The tool finished its job (the Zoom tool then puts itself down).
    pub finished: bool,
    /// A one-point tool's shortcut was pressed: place it at the pointer
    /// now, as TradingView does (Alt+V draws a vertical line there).
    pub place_now: bool,
    /// A right-click put the tool away: back to the cross.
    pub leave: bool,
    /// A right-click cancelled what was in hand; the whole click is spent
    /// on that (no menu, no pan) until the button is up again. Whether the
    /// left button was down too, as in the middle of a freehand line.
    spent: Option<bool>,
    /// What another chart had in hand was dropped as this one was pressed.
    pub(crate) dropped_elsewhere: bool,
}

/// A quick measure between two points; `done` once the second is set.
#[derive(Clone, Copy, Debug)]
pub struct Measure {
    pub a: Anchor,
    pub b: Anchor,
    pub done: bool,
}

impl DrawUi {
    /// Shows a drawing as if it were being moved by its body (for
    /// screenshots, `OPENTERN_STILL=position:drag`), until the next press.
    /// Only the look: no drag is under way, so the chart works as usual.
    pub fn hold_for_still(&mut self, id: u64) {
        self.held = Some(id);
    }

    /// The drawing being moved whole (dragged by its body, not one of its
    /// points), while the button is down.
    pub fn dragging_body(&self) -> Option<u64> {
        self.drag
            .and_then(|(id, part, _)| (part == Part::Body).then_some(id))
            .or(self.held)
    }

    /// One of a drawing's points is being dragged.
    pub fn dragging_point(&self) -> bool {
        !self.bubble_drag && self.drag.is_some_and(|(_, part, _)| part != Part::Body)
    }

    /// A drawing is being placed or dragged, or a measure is under way.
    pub fn busy(&self) -> bool {
        self.placing.is_some() || self.drag.is_some() || self.boxing.is_some() || self.measure.is_some_and(|m| !m.done)
    }

    pub fn measure(&self) -> Option<Measure> {
        self.measure
    }

    pub fn cancel_measure(&mut self) {
        self.measure = None;
    }

    /// Shows a finished measure (for screenshots).
    pub fn set_measure(&mut self, a: Anchor, b: Anchor) {
        self.measure = Some(Measure { a, b, done: true });
    }

    /// Drops what the pointer holds. The bars went from under it (another
    /// symbol or interval), and the next ones may have other drawings.
    pub(super) fn let_go(&mut self) {
        self.drag = None;
        self.drag_start = None;
        self.group_drag = false;
        self.bubble_drag = false;
        self.zoom_from = None;
        self.boxing = None;
    }

    /// Escape: stop measuring, stop placing, then deselect.
    pub fn cancel(&mut self) {
        if self.measure.take().is_some() {
            return;
        }
        if self.placing.take().is_none() {
            self.select(None);
        }
        self.zoom_from = None;
        self.boxing = None;
    }

    /// Something is started and not finished: a drawing, a measure, a
    /// zoom or a selection box.
    pub(crate) fn in_hand(&self) -> bool {
        self.placing.is_some()
            || self.zoom_from.is_some()
            || self.boxing.is_some()
            || self.measure.is_some_and(|m| !m.done)
    }

    /// A right-click (`on` this chart) cancels what is in hand, at the
    /// press, and puts the tool away as Esc does (issue #166). Whether the
    /// click is spent on that: the chart's menus stay shut for all of it.
    pub(crate) fn right_click_cancels(&mut self, ui: &Ui, on: bool) -> bool {
        use egui::PointerButton::{Primary, Secondary};
        let elsewhere = std::mem::take(&mut self.dropped_elsewhere);
        let (pressed, right, left) = ui.input(|i| {
            let held = |b| i.pointer.button_down(b) || i.pointer.button_released(b);
            (i.pointer.button_pressed(Secondary), held(Secondary), held(Primary))
        });
        if on && pressed && (elsewhere || self.in_hand()) {
            self.placing = None;
            self.clicks = 0;
            self.zoom_from = None;
            self.boxing = None;
            self.measure = self.measure.filter(|m| m.done);
            self.leave = true;
            self.spent = Some(left);
        } else if let Some(with_left) = self.spent
            && !right
            && !(with_left && left)
        {
            self.spent = None;
        }
        self.spent.is_some()
    }

    /// Selects just this drawing (or nothing).
    pub fn select(&mut self, id: Option<u64>) {
        self.selected = id;
        self.also.clear();
    }

    /// Every selected drawing.
    pub fn all_selected(&self) -> Vec<u64> {
        self.selected.into_iter().chain(self.also.iter().copied()).collect()
    }

    pub fn is_selected(&self, id: u64) -> bool {
        self.selected == Some(id) || self.also.contains(&id)
    }

    /// Selects `id` and, with it, `others` (a group's other drawings).
    pub fn select_with(&mut self, id: u64, others: impl IntoIterator<Item = u64>) {
        self.select(Some(id));
        self.also.extend(others.into_iter().filter(|&x| x != id));
    }

    /// Ctrl+click: adds the drawing to the selection, or takes it out.
    pub fn toggle(&mut self, id: u64) {
        if self.selected == Some(id) {
            self.selected = self.also.pop();
        } else if let Some(k) = self.also.iter().position(|&x| x == id) {
            self.also.remove(k);
        } else {
            if let Some(prev) = self.selected {
                self.also.push(prev);
            }
            self.selected = Some(id);
        }
    }

    /// Adds drawings to the selection (the box).
    fn add(&mut self, ids: impl IntoIterator<Item = u64>) {
        for id in ids {
            if !self.is_selected(id) {
                if let Some(prev) = self.selected {
                    self.also.push(prev);
                }
                self.selected = Some(id);
            }
        }
    }
}

pub(crate) fn geo<'a>(chart: &'a Chart, x: XMap, y: YMap, rect: Rect) -> Geo<'a> {
    Geo {
        tm: draw::TimeMap {
            bars: &chart.bars,
            step: chart.tf.millis().unwrap_or(30 * 86_400_000),
            x,
        },
        y,
        rect,
        decimals: chart.precision(),
        chart: Some(chart),
    }
}

/// The drawing under `p`, the part of it and whether it's locked
/// (`draw::under`): what lights up is what a click or a drag takes.
fn under(chart: &Chart, du: &DrawUi, tools: &Tools, g: &Geo, p: Pos2) -> Option<(u64, draw::Hit, bool)> {
    // With no bars every time is at the same spot: nothing is drawn.
    if tools.hide_all || chart.bars.is_empty() {
        return None;
    }
    draw::under(&chart.drawings, chart.tf, g, p, |id| du.is_selected(id)).map(|(d, h)| (d.id, h, d.locked))
}

/// The drawing a right-click at `p` is about: the one a click would take
/// (with the cross, or the eraser), and whether `p` is only inside its
/// shape, where the chart behind it is as likely meant.
pub fn right_clicked(chart: &Chart, du: &DrawUi, tools: &Tools, g: &Geo, p: Pos2) -> Option<(u64, bool)> {
    if !matches!(tools.tool, Tool::Cross | Tool::Eraser) {
        return None;
    }
    under(chart, du, tools, g, p).map(|(id, h, _)| (id, h.grip == draw::Grip::Inside))
}

/// Whether `p` is on a handle of a selected drawing: they're on show, so
/// they come before an alert's line too.
pub fn on_own_handle(chart: &Chart, du: &DrawUi, tools: &Tools, g: &Geo, p: Pos2) -> bool {
    !tools.lock_all
        && under(chart, du, tools, g, p)
            .is_some_and(|(id, h, locked)| h.grip == draw::Grip::Handle && !locked && du.is_selected(id))
}

/// Handles pointer input for drawings. Returns true when it used the drag
/// (so the chart doesn't pan).
#[allow(clippy::too_many_arguments)]
pub fn handle(
    ui: &Ui,
    chart: &mut Chart,
    du: &mut DrawUi,
    tools: &Tools,
    resp: &Response,
    x: XMap,
    y: YMap,
    rect: Rect,
) -> bool {
    du.finished = false;
    if du.spent.is_some() {
        return true;
    }
    if resp.is_pointer_button_down_on() {
        du.held = None;
    }
    let pointer = ui.ctx().pointer_hover_pos().filter(|p| rect.contains(*p));
    let press = resp.interact_pointer_pos();
    // A drag is recognised a few pixels after the button went down; aim it
    // where the button went down (a thin line may be out of reach by then).
    let origin = ui.input(|i| i.pointer.press_origin()).or(press);
    let anchor_at = |chart: &Chart, p: Pos2| {
        let g = geo(chart, x, y, rect);
        let mut a = g.anchor(p);
        if tools.magnet {
            let bar = g.tm.bar(p.x).map(|i| &chart.bars[i]);
            a.p = draw::magnet(bar, a.p, &y, p.y);
        }
        a
    };
    let span = (y.hi - y.lo).abs();

    // ---- the quick measure: the Measure tool, or Shift with the cross.
    // Click, then click (or drag). The Measure tool stays while "Stay in
    // drawing mode" is on (the next click or drag starts a new measure);
    // else it hands back to the cross (`finished`), the measure staying
    // until the next click clears it. Shift is always one go.
    let tool_measure = tools.tool == Tool::Measure;
    let shift = ui.input(|i| i.modifiers.shift);
    let active = du.measure.is_some_and(|m| !m.done);
    // Shift-dragging a drawing moves it straight (when Shift is that key),
    // as on TradingView; anywhere else it measures.
    let on_drawing = |p: Pos2| {
        let g = geo(chart, x, y, rect);
        !tools.lock_all && under(chart, du, tools, &g, p).is_some_and(|(_, _, locked)| !locked)
    };
    let moving =
        du.drag.is_some() || (tools.straight && !active && resp.drag_started() && origin.is_some_and(on_drawing));
    if !moving && (tool_measure || (tools.tool == Tool::Cross && (shift || active))) {
        if let (Some(m), Some(p)) = (du.measure.as_mut(), pointer)
            && !m.done
        {
            m.b = anchor_at(chart, p);
        }
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(p) = origin
        {
            let a = anchor_at(chart, p);
            du.measure = Some(Measure { a, b: a, done: false });
        }
        if resp.drag_stopped_by(egui::PointerButton::Primary)
            && let Some(m) = du.measure.as_mut()
        {
            m.done = true;
            du.finished = tool_measure;
        }
        if resp.clicked()
            && let Some(p) = press
        {
            let at = anchor_at(chart, p);
            match du.measure.as_mut() {
                Some(m) if !m.done => {
                    m.b = at;
                    m.done = true;
                    du.finished = tool_measure;
                }
                Some(_) if !tool_measure => du.measure = None,
                _ => {
                    du.measure = Some(Measure {
                        a: at,
                        b: at,
                        done: false,
                    })
                }
            }
        }
        return true;
    }
    // A finished measure goes on the next press.
    if du.measure.is_some() && (resp.clicked() || resp.drag_started()) {
        du.measure = None;
    }

    // ---- zoom: drag a range
    if tools.tool == Tool::Zoom {
        if resp.drag_started_by(egui::PointerButton::Primary) {
            du.zoom_from = origin;
        }
        if resp.drag_stopped_by(egui::PointerButton::Primary)
            && let (Some(a), Some(b)) = (du.zoom_from.take(), resp.interact_pointer_pos())
        {
            let (i0, i1) = (x.index(a.x.min(b.x)), x.index(a.x.max(b.x)));
            if i1 - i0 >= 2.0 {
                chart.view.bar_w = (rect.width() / (i1 - i0) as f32).clamp(0.4, 80.0);
                chart.view.right = i1;
            }
            du.finished = true;
        }
        return resp.dragged() || resp.drag_stopped();
    }

    // ---- placing a new drawing
    // (With the left button: a right-click cancels, `right_click_cancels`.)
    if tools.tool.is_drawing() {
        let started = resp.drag_started_by(egui::PointerButton::Primary);
        let stopped = resp.drag_stopped_by(egui::PointerButton::Primary);
        if tools.tool.is_brush() {
            if started && let Some(p) = origin {
                let a = anchor_at(chart, p);
                let mut d = draw::start(
                    chart.next_drawing_id(),
                    tools.tool,
                    a,
                    (tools.style)(tools.tool),
                    &geo(chart, x, y, rect).tm,
                    span,
                );
                d.pts.truncate(1);
                du.placing = Some(d);
            }
            if resp.dragged_by(egui::PointerButton::Primary)
                && let (Some(p), Some(d)) = (press, du.placing.as_mut())
            {
                let a = geo(chart, x, y, rect).anchor(p);
                let last = d.pts.last().copied();
                if last.is_none_or(|l| l.t != a.t || (l.p - a.p).abs() > span * 0.002) {
                    d.pts.push(a);
                }
            }
            if stopped {
                finish(chart, du, tools);
            }
            return true;
        }
        // A one-point tool's shortcut: placed where the pointer is.
        if std::mem::take(&mut du.place_now)
            && tools.tool.points() == 1
            && du.placing.is_none()
            && let Some(p) = pointer
        {
            let d = draw::start(
                chart.next_drawing_id(),
                tools.tool,
                anchor_at(chart, p),
                (tools.style)(tools.tool),
                &geo(chart, x, y, rect).tm,
                span,
            );
            du.placing = Some(d);
            finish(chart, du, tools);
            // Not picked: its bar shows once it's clicked. (A text is, to
            // be typed.)
            if du.write.is_none() {
                du.select(None);
            }
            return true;
        }
        // Follow the pointer with the point being placed.
        if let (Some(p), Some(d)) = (pointer, du.placing.as_mut()) {
            let a = anchor_at_raw(chart, x, y, rect, p, tools.magnet);
            let a = aim(
                d,
                d.pts.len().saturating_sub(1),
                a,
                tools.straight,
                &geo(chart, x, y, rect),
            );
            if let Some(last) = d.pts.last_mut() {
                *last = a;
            }
        }
        // A click (or the start/end of a drag) places a point.
        let place = resp.clicked() || started || (stopped && du.placing.is_some());
        let at = if started { origin } else { press.or(pointer) };
        if place && let Some(p) = at {
            let a = anchor_at(chart, p);
            match du.placing.as_mut() {
                None => {
                    let d = draw::start(
                        chart.next_drawing_id(),
                        tools.tool,
                        a,
                        (tools.style)(tools.tool),
                        &geo(chart, x, y, rect).tm,
                        span,
                    );
                    du.clicks = 1;
                    if tools.tool.points() == 1 {
                        du.placing = Some(d);
                        finish(chart, du, tools);
                    } else {
                        du.placing = Some(d);
                    }
                }
                Some(d) => {
                    let a = aim(
                        d,
                        d.pts.len().saturating_sub(1),
                        a,
                        tools.straight,
                        &geo(chart, x, y, rect),
                    );
                    // A drag that ends where it started is just a click.
                    let same = d.pts.len() >= 2 && d.pts[d.pts.len() - 2] == a;
                    if !(stopped && same) {
                        if let Some(last) = d.pts.last_mut() {
                            *last = a;
                        }
                        du.clicks += 1;
                        if du.clicks >= tools.tool.points() {
                            finish(chart, du, tools);
                        } else {
                            d.pts.push(a);
                        }
                    }
                }
            }
        }
        if tools.tool == Tool::Path && resp.double_clicked() && du.placing.is_some() {
            if let Some(d) = du.placing.as_mut() {
                // The double-click placed two extra points.
                d.pts.truncate(d.pts.len().saturating_sub(2).max(2));
            }
            finish(chart, du, tools);
        }
        return true;
    }

    // ---- the cross: hover, select, move
    let g = geo(chart, x, y, rect);
    // One being dragged stays the one lit, whatever it's taken over.
    let hover = match du.drag {
        Some((id, part, _)) => Some((id, part, false)),
        // (Not through a bar or the legend, which would take the click.)
        None => pointer
            .filter(|_| resp.hovered())
            .and_then(|p| under(chart, du, tools, &g, p))
            .map(|(id, h, locked)| (id, h.part, locked)),
    };
    du.hovered = hover.map(|h| h.0);
    if let Some((id, part, locked)) = hover {
        let held = chart.drawings.iter().find(|d| d.id == id);
        let on_side = held.is_some_and(|d| d.style.angle == 0.0 && draw::is_wrap_handle(d.tool, part));
        let part = if held.is_some_and(|d| draw::is_bubble(d.tool, part)) {
            Part::Body
        } else {
            part
        };
        let icon = match (part, locked || tools.lock_all) {
            (_, true) => egui::CursorIcon::Default,
            (Part::Point(_), _) if on_side => egui::CursorIcon::ResizeHorizontal,
            (Part::Point(_), _) => egui::CursorIcon::Grab,
            (Part::Body, _) => egui::CursorIcon::Move,
        };
        ui.ctx().set_cursor_icon(icon);
    }
    if tools.tool == Tool::Eraser {
        if resp.clicked()
            && let Some((id, _, _)) = press.and_then(|p| under(chart, du, tools, &g, p))
        {
            chart.push_undo();
            chart.drawings.retain(|d| d.id != id);
            chart.drawings_changed += 1;
        }
        return resp.dragged();
    }
    // Ctrl (Cmd on a Mac) adds to the selection: a click on a drawing, or
    // a box dragged from an empty spot.
    let ctrl = ui.input(|i| i.modifiers.command);
    // A grouped drawing is picked with its group, as on TradingView.
    let with_group = |du: &mut DrawUi, chart: &Chart, id: u64| {
        du.select_with(id, super::groups::with_groups(&chart.drawings, &[id]));
    };
    if resp.clicked() {
        let at = press.and_then(|p| under(chart, du, tools, &g, p));
        match at.map(|h| h.0) {
            Some(id) if ctrl => du.toggle(id),
            Some(id) if !ctrl => with_group(du, chart, id),
            None if !ctrl => du.select(None),
            _ => {}
        }
    }
    if ctrl
        && resp.drag_started()
        && let Some(p) = origin
        && under(chart, du, tools, &g, p).is_none()
    {
        du.boxing = Some((p, p));
    }
    if let Some((from, _)) = du.boxing {
        if let Some(p) = press {
            du.boxing = Some((from, p));
        }
        if resp.drag_stopped() {
            let area = Rect::from_two_pos(from, du.boxing.map_or(from, |b| b.1));
            let inside: Vec<u64> = chart
                .drawings
                .iter()
                .filter(|d| !d.hidden && !tools.hide_all && d.shows_on(chart.tf))
                .filter(|d| {
                    d.pts.iter().any(|a| area.contains(g.pos(*a)))
                        || draw::handle_points(d, &g).into_iter().any(|q| area.contains(q))
                })
                .map(|d| d.id)
                .collect();
            du.add(inside);
            du.boxing = None;
        }
        return true;
    }
    if resp.drag_started()
        && let Some(p) = origin
        && let Some((id, draw::Hit { part, .. }, locked)) = under(chart, du, tools, &g, p)
        && !locked
        && !tools.lock_all
    {
        let from = g.anchor(p);
        chart.push_undo();
        // Dragging one of several selected drawings by its body moves them all.
        if !du.is_selected(id) {
            with_group(du, chart, id);
        }
        let bubble = chart
            .drawings
            .iter()
            .any(|d| d.id == id && draw::is_bubble(d.tool, part));
        // With others it goes whole, as they do.
        let part = if bubble && !du.also.is_empty() {
            Part::Body
        } else {
            part
        };
        du.bubble_drag = bubble && part != Part::Body;
        du.group_drag = part == Part::Body && !du.also.is_empty();
        if !du.group_drag && !du.also.is_empty() {
            du.select(Some(id));
        }
        du.drag = Some((id, part, from));
        du.drag_start = Some(from);
    }
    if let Some((id, part, from)) = du.drag {
        if resp.dragged()
            && let Some(p) = press
        {
            // Whole drawings (and bubbles) move freely; points snap with the
            // magnet.
            let freely = part == Part::Body || du.bubble_drag;
            let mut to = anchor_at_raw(chart, x, y, rect, p, tools.magnet && !freely);
            if tools.straight {
                let g = geo(chart, x, y, rect);
                match part {
                    // Straight across or straight up and down from where it began.
                    _ if freely => {
                        if let Some(s) = du.drag_start {
                            let d = p - g.pos(s);
                            if d.x.abs() >= d.y.abs() {
                                to.p = s.p;
                            } else {
                                to.t = s.t;
                            }
                        }
                    }
                    Part::Point(k) => {
                        if let Some(d) = chart.drawings.iter().find(|d| d.id == id) {
                            to = aim(d, k, to, true, &g);
                        }
                    }
                    Part::Body => {}
                }
            }
            let movers = if du.group_drag { du.all_selected() } else { vec![id] };
            let mut list = std::mem::take(&mut chart.drawings);
            {
                let g = geo(chart, x, y, rect);
                let snaps = draw::line_angles(&list, &g);
                for d in list.iter_mut().filter(|d| movers.contains(&d.id) && !d.locked) {
                    match part {
                        // Text is sized, turned and wrapped by its handles.
                        Part::Point(k) if draw::is_text_handle(d.tool, k) => draw::drag_text(d, k, p, &g, &snaps),
                        _ => draw::drag(d, part, from, to, &g.tm),
                    }
                }
            }
            chart.drawings = list;
            chart.drawings_changed += 1;
            du.drag = Some((id, part, to));
        }
        if resp.drag_stopped() {
            // A text's size or width; its turn is its place, not its look.
            let sized = |d: &Drawing| match part {
                Part::Point(k) => draw::is_text_handle(d.tool, k) && !(d.tool == Tool::Text && k == 2),
                Part::Body => false,
            };
            du.restyled = chart.drawings.iter().any(|d| d.id == id && sized(d)).then_some(id);
            du.drag = None;
            du.drag_start = None;
            du.group_drag = false;
            du.bubble_drag = false;
        }
        return true;
    }
    false
}

/// Point `k` of `d` at `a`, locked to a step of 45° from its neighbour
/// along the line when `straight` (and the tool draws lines).
fn aim(d: &Drawing, k: usize, a: Anchor, straight: bool, g: &Geo) -> Anchor {
    match d.tool.straight_from(k).and_then(|j| d.pts.get(j)) {
        Some(&from) if straight && k < d.pts.len() => straighten(g, from, a),
        _ => a,
    }
}

/// `a` moved onto the nearest line from `from` at a step of 45° on screen:
/// flat (the same price), upright (the same time) or diagonal.
fn straighten(g: &Geo, from: Anchor, a: Anchor) -> Anchor {
    let (o, p) = (g.pos(from), g.pos(a));
    let d = p - o;
    if d.length() < 1.0 {
        return a;
    }
    let step = std::f32::consts::FRAC_PI_4;
    let k = (d.y.atan2(d.x) / step).round();
    match (k as i32).rem_euclid(4) {
        0 => Anchor { t: a.t, p: from.p },
        2 => Anchor { t: from.t, p: a.p },
        _ => {
            let u = egui::vec2((k * step).cos(), (k * step).sin());
            g.anchor(o + u * d.dot(u))
        }
    }
}

/// The crosshair's height on the main pane: on the open, high, low or
/// close the magnet would pick while a drawing tool is picked or a point
/// is dragged, so it shows where the point lands (as on TradingView);
/// right at the pointer otherwise.
pub fn cross_y(chart: &Chart, du: &DrawUi, tools: &Tools, x: XMap, y: YMap, rect: Rect, p: Pos2) -> f32 {
    if tools.magnet && (tools.tool.is_drawing() || du.dragging_point()) {
        y.y(anchor_at_raw(chart, x, y, rect, p, true).p)
    } else {
        p.y
    }
}

fn anchor_at_raw(chart: &Chart, x: XMap, y: YMap, rect: Rect, p: Pos2, magnet: bool) -> Anchor {
    let g = geo(chart, x, y, rect);
    let mut a = g.anchor(p);
    if magnet {
        let bar = g.tm.bar(p.x).map(|i| &chart.bars[i]);
        a.p = draw::magnet(bar, a.p, &y, p.y);
    }
    a
}

fn finish(chart: &mut Chart, du: &mut DrawUi, tools: &Tools) {
    if let Some(mut d) = du.placing.take() {
        d.visible_on = tools.shows.on(chart.tf);
        chart.push_undo();
        du.select(Some(d.id));
        // A text is typed straight away.
        du.write = matches!(d.tool, Tool::Text | Tool::Callout).then_some(d.id);
        chart.drawings.push(d);
        chart.drawings_changed += 1;
        du.finished = true;
    }
    du.clicks = 0;
}

/// Paints the drawings (and the one being placed) on the main pane, once
/// its bars are in: until then there's no telling where a time is, and all
/// of them landed in one column (issue #188).
#[allow(clippy::too_many_arguments)]
pub fn paint(
    painter: &egui::Painter,
    chart: &Chart,
    du: &DrawUi,
    tools: &Tools,
    x: XMap,
    y: YMap,
    rect: Rect,
    bg: egui::Color32,
) {
    if chart.bars.is_empty() {
        return;
    }
    let g = geo(chart, x, y, rect);
    let p = painter.with_clip_rect(rect);
    if !tools.hide_all {
        let now = painter.ctx().input(|i| i.time);
        let playing = chart.agent.active();
        for d in chart.drawings.iter().filter(|d| d.shows_on(chart.tf)) {
            let sel = du.is_selected(d.id) || du.hovered == Some(d.id);
            // The agent taking it away.
            if cursor::at_work(p.ctx())
                && let Some(at) = grab(d, &g)
            {
                cursor::mark_at(&p, Spot::Drawing(chart.id, d.id), at);
            }
            let left = cursor::shown_in(p.ctx(), Spot::Drawing(chart.id, d.id));
            let faded;
            let p = if left < 1.0 {
                let mut q = p.clone();
                q.multiply_opacity(left);
                faded = q;
                &faded
            } else {
                &p
            };
            if !playing {
                draw::paint(p, d, &g, sel, bg);
                continue;
            }
            // The agent drawing it (`agent.rs`).
            match chart.agent.stage(d, now) {
                super::agent::Stage::Done => draw::paint(p, d, &g, sel, bg),
                super::agent::Stage::Fresh => draw::paint(p, d, &g, sel, bg),
                super::agent::Stage::Hidden => {}
                super::agent::Stage::Partial(pts) => {
                    let mut d = d.clone();
                    d.pts = pts;
                    d.text.clear();
                    draw::paint(p, &d, &g, false, bg);
                }
            }
        }
    }
    if let Some(d) = &du.placing {
        draw::paint(&p, d, &g, true, bg);
    }
    if let Some((a, b)) = du.boxing {
        let r = Rect::from_two_pos(a, b);
        let blue = egui::Color32::from_rgb(41, 98, 255);
        p.rect_filled(r, egui::CornerRadius::ZERO, blue.gamma_multiply(0.12));
        p.rect_stroke(
            r,
            egui::CornerRadius::ZERO,
            egui::Stroke::new(1.0, blue.gamma_multiply(0.7)),
            egui::StrokeKind::Inside,
        );
    }
    if let (Some(a), Some(b)) = (du.zoom_from, painter.ctx().pointer_hover_pos()) {
        let r = Rect::from_two_pos(egui::pos2(a.x, rect.top()), egui::pos2(b.x, rect.bottom()));
        p.rect_filled(
            r,
            egui::CornerRadius::ZERO,
            egui::Color32::from_rgba_unmultiplied(41, 98, 255, 30),
        );
    }
}

/// Paints the quick measure, if any (after the legend, so it's on top).
pub fn paint_measure(painter: &egui::Painter, chart: &Chart, du: &DrawUi, x: XMap, y: YMap, rect: Rect) {
    if let Some(m) = du.measure
        && !chart.bars.is_empty()
    {
        let g = geo(chart, x, y, rect);
        let p = painter.with_clip_rect(rect);
        draw::paint_measure(&p, &chart.symbol, &chart.bars, &g, m.a, m.b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::draw::TimeMap;
    use egui::pos2;
    use opentern_core::Bar;

    /// Straight lines: flat, upright, or 45° on screen, whichever is nearest.
    #[test]
    fn straighten_picks_the_nearest_step_of_45_degrees() {
        let h = 3_600_000;
        let bars: Vec<Bar> = (0..10)
            .map(|i| Bar {
                time: i * h,
                open: 1.0,
                high: 2.0,
                low: 0.5,
                close: 1.5,
                quote_volume: None,
                volume: 1.0,
            })
            .collect();
        // A bar every 10 points across, a point of price per point up.
        let g = Geo {
            tm: TimeMap {
                bars: &bars,
                step: h,
                x: XMap {
                    right: 100.0,
                    right_index: 10.0,
                    bar_w: 10.0,
                },
            },
            y: YMap {
                top: 0.0,
                bottom: 100.0,
                lo: 0.0,
                hi: 100.0,
                log: false,
                invert: false,
            },
            rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0)),
            decimals: 2,
            chart: None,
        };
        let from = Anchor { t: 2 * h, p: 50.0 };
        let near = |x: f32, y: f32| straighten(&g, from, g.anchor(pos2(x, y)));
        assert_eq!(near(70.0, 46.0), Anchor { t: 7 * h, p: 50.0 }, "flat");
        assert_eq!(near(23.0, 10.0).t, 2 * h, "upright");
        // Up and to the right at 45°: as many points up as across.
        let a = near(52.0, 18.0);
        assert_eq!(a.t, 5 * h);
        assert!((a.p - 81.0).abs() < 1.0, "{a:?}");
        let b = near(-8.0, 79.0);
        assert_eq!(b.t, -h, "down and to the left, past the first bar");
        assert!((b.p - 20.0).abs() < 2.0, "{b:?}");
    }

    /// Issue #89, as on TradingView: with the magnet on, the crosshair
    /// jumps to the bar's open, high, low or close while a drawing tool is
    /// picked (where the point will land), and stays on the pointer with
    /// the plain cross.
    #[test]
    fn the_crosshair_follows_the_magnet_only_with_a_drawing_tool() {
        let h = 3_600_000;
        let sym = opentern_core::starter_watchlist().remove(0);
        let mut chart = Chart::new(1, sym, opentern_core::Timeframe::parse("1h").unwrap());
        chart.bars = (0..10)
            .map(|i| Bar {
                time: i * h,
                open: 40.0,
                high: 60.0,
                low: 30.0,
                close: 50.0,
                quote_volume: None,
                volume: 1.0,
            })
            .collect();
        let x = XMap {
            right: 100.0,
            right_index: 10.0,
            bar_w: 10.0,
        };
        let y = YMap {
            top: 0.0,
            bottom: 100.0,
            lo: 0.0,
            hi: 100.0,
            log: false,
            invert: false,
        };
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
        let style = |_| DrawStyle::default();
        let tools = |tool, magnet| Tools {
            tool,
            magnet,
            straight: false,
            lock_all: false,
            hide_all: false,
            style: &style,
            shows: draw::Shows::All,
            logos: None,
        };
        let du = DrawUi::default();
        // The pointer at 48, near the close (50).
        let p = pos2(50.0, 48.0);
        let at = |tool, magnet| cross_y(&chart, &du, &tools(tool, magnet), x, y, rect, p);
        assert_eq!(at(Tool::TrendLine, true), y.y(50.0), "snapped to the close");
        assert_eq!(at(Tool::TrendLine, false), 48.0, "magnet off");
        assert_eq!(at(Tool::Cross, true), 48.0, "plain cross");
    }
}
