//! The agent at work on the chart: its cursor (a dot of light in its colour,
//! `claude/dot.rs`) glides to each drawing it
//! adds and drags it out point by point, as a person would. The drawings
//! are already in the chart (the tool answered at once); this only plays
//! them back, so the agent never waits on it. A drawing still waiting its
//! turn isn't painted; one being drawn is painted with its points so far.
//!
//! Settings → General → "Agent animations" turns it off
//! (`App::agent_anim`): drawings then appear at once, as before.

use super::Chart;
use super::draw::{Anchor, Drawing, Geo};
use crate::claude::tag::Tag;
use crate::motion;
use crate::theme::{self, Theme};
use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Stroke, vec2};
use std::collections::VecDeque;

/// The cursor's move to a drawing's first point.
const TRAVEL: f64 = 0.42;
/// A short hop (the next point is close by).
const HOP: f64 = 0.18;
/// Dragging from one point to the next, at most.
const DRAG: f64 = 0.5;
/// All of a drawing's drags together, at most (a brush has many points).
const DRAGS: f64 = 1.6;
/// A one-point drawing (a horizontal line, a note): the click.
const STAMP: f64 = 0.22;
/// Between drawings.
const GAP: f64 = 0.12;
/// Scrolling the chart to where the next drawing goes.
const PAN: f64 = 0.45;
/// How long a finished drawing stays lit.
const FRESH: f64 = 0.45;
/// The cursor stays this long after the last drawing, then fades.
const LINGER: f64 = 1.4;
const FADE: f64 = 0.4;
/// A study the agent added draws in from the left over this long.
const SWEEP: f64 = 0.9;

/// One chart's agent cursor and the drawings it has yet to draw.
#[derive(Default)]
pub struct Show {
    /// Whose dot it is: the name beside it, and its colours.
    pub tag: Tag,
    /// Drawings waiting their turn (ids), and who draws them.
    queue: VecDeque<(u64, Tag)>,
    cur: Option<Cur>,
    /// Drawings just finished: (id, when), lit for a moment.
    fresh: Vec<(u64, f64)>,
    /// Where the cursor rests (after its last move), on the chart.
    at: Option<Anchor>,
    /// When it came on screen, and when it last finished (to fade).
    shown: f64,
    idle: Option<f64>,
    /// Where it was on screen lately, for the trail.
    trail: VecDeque<(f64, Pos2)>,
    /// Studies the agent added: (uid, when they had values to show, when
    /// they were added). They draw in from the left.
    sweeps: Vec<(u64, Option<f64>, Option<f64>)>,
    /// The studies there were when the agent added one, and since when:
    /// any new one in the next few seconds is its (a script's comes once
    /// it compiles).
    expect: Option<(Vec<u64>, Option<f64>)>,
    /// The agent's cursor is at work elsewhere (`claude/cursor.rs`).
    held: bool,
    /// The view's right edge scrolling there: from, to, since when.
    slide: Option<(f64, f64, Option<f64>)>,
    /// Its bars' width going from one to the other along with it (the
    /// agent zoomed).
    zoom: Option<(f32, f32)>,
    /// Where a glide cut short ends: the view goes straight there.
    land: Option<(f64, Option<f32>)>,
}

struct Cur {
    id: u64,
    start: f64,
    /// The view's right edge before and after scrolling to the drawing.
    pan: Option<(f64, f64)>,
    /// Where the cursor set off from (None: it starts at the first point).
    from: Option<Anchor>,
    travel: f64,
    seg: f64,
}

/// How a drawing is to be painted this frame.
pub enum Stage {
    /// As it is.
    Done,
    /// Just finished (painted as usual).
    Fresh,
    /// Not drawn yet.
    Hidden,
    /// Being drawn: these points (the rest collapsed onto the cursor).
    Partial(Vec<Anchor>),
}

impl Cur {
    fn pan_time(&self) -> f64 {
        if self.pan.is_some() { PAN } else { 0.0 }
    }

    fn total(&self, n: usize) -> f64 {
        let drags = if n > 1 { self.seg * (n - 1) as f64 } else { STAMP };
        self.pan_time() + self.travel + drags + GAP
    }
}

fn lerp_anchor(a: Anchor, b: Anchor, u: f64) -> Anchor {
    Anchor {
        t: a.t + ((b.t - a.t) as f64 * u).round() as i64,
        p: a.p + (b.p - a.p) * u,
    }
}

fn ease(u: f64) -> f64 {
    motion::ease_in_out(u.clamp(0.0, 1.0) as f32) as f64
}

impl Show {
    /// Queues drawings the agent `tag` just added.
    pub fn add(&mut self, tag: &Tag, ids: impl IntoIterator<Item = u64>) {
        self.queue.extend(ids.into_iter().map(|id| (id, tag.clone())));
        self.idle = None;
    }

    /// Waits while the agent's cursor works the panels; one resting here
    /// has moved there.
    pub fn hold(&mut self, held: bool) {
        self.held = held;
        if held && self.cur.is_none() {
            self.idle = None;
            self.at = None;
        }
    }

    /// Where the cursor was last seen.
    pub fn on_screen(&self) -> Option<Pos2> {
        self.trail.back().map(|(_, p)| *p)
    }

    /// Something to play or a cursor still on screen.
    pub fn active(&self) -> bool {
        self.cur.is_some()
            || !self.queue.is_empty()
            || self.idle.is_some()
            || !self.fresh.is_empty()
            || !self.sweeps.is_empty()
            || self.expect.is_some()
            || self.slide.is_some()
    }

    /// It's in the middle of a drawing.
    pub fn drawing(&self, now: f64) -> bool {
        self.cur.as_ref().is_some_and(|c| now - c.start < PAN + TRAVEL + DRAGS)
    }

    /// Whether a drawing has yet to be drawn (nobody has seen it).
    pub fn waits(&self, id: u64) -> bool {
        self.queue.iter().any(|(q, _)| *q == id)
    }

    /// Scrolls the chart from one right edge to another.
    pub fn slide(&mut self, from: f64, to: f64) {
        self.slide = Some((from, to, None));
    }

    /// The view moves from one place and zoom to another (the agent went
    /// to a date, panned or zoomed): (right edge, bar width).
    pub fn glide(&mut self, from: (f64, f32), to: (f64, f32)) {
        self.slide = Some((from.0, to.0, None));
        self.zoom = (from.1 != to.1).then_some((from.1, to.1));
    }

    /// The chart is scrolling there.
    pub fn sliding(&self) -> bool {
        self.slide.is_some()
    }

    /// The agent is adding a study: the ones already there (`uids`) stay
    /// as they are, a new one draws in.
    pub fn expect_studies(&mut self, uids: Vec<u64>) {
        self.expect = Some((uids, None));
    }

    /// How much of a study shows (0–1) while it draws in.
    pub fn sweep(&self, uid: u64, now: f64) -> Option<f32> {
        let (_, start, _) = self.sweeps.iter().find(|(u, _, _)| *u == uid)?;
        Some(match start {
            Some(t) => motion::ease_out(((now - t) / SWEEP).clamp(0.0, 1.0) as f32),
            None => 0.0,
        })
    }

    /// Plays everything at once (the user started drawing, or the
    /// animations were turned off).
    pub fn finish(&mut self) {
        let land = self.slide.map(|(_, to, _)| (to, self.zoom.map(|z| z.1)));
        *self = Show::default();
        self.land = land;
    }

    pub fn stage(&self, d: &Drawing, now: f64) -> Stage {
        if self.queue.iter().any(|(q, _)| *q == d.id) {
            return Stage::Hidden;
        }
        if let Some(c) = self.cur.as_ref().filter(|c| c.id == d.id) {
            let n = d.pts.len();
            let e = now - c.start - c.pan_time() - c.travel;
            if e < 0.0 || n == 0 {
                return Stage::Hidden;
            }
            if n == 1 {
                return if e < STAMP { Stage::Hidden } else { Stage::Fresh };
            }
            let k = (e / c.seg).floor() as usize + 1;
            if k >= n {
                return Stage::Fresh;
            }
            let u = ease((e - (k - 1) as f64 * c.seg) / c.seg);
            let tip = lerp_anchor(d.pts[k - 1], d.pts[k], u);
            let mut pts = d.pts.clone();
            for p in pts.iter_mut().skip(k) {
                *p = tip;
            }
            return Stage::Partial(pts);
        }
        if self.fresh.iter().any(|(id, at)| *id == d.id && now - at < FRESH) {
            return Stage::Fresh;
        }
        Stage::Done
    }

    /// The cursor's place on screen and how opaque it is, if it shows.
    fn cursor(&self, chart: &Chart, g: &Geo, now: f64) -> Option<(Pos2, f32)> {
        let fade_in = (((now - self.shown) / 0.25).clamp(0.0, 1.0)) as f32;
        let fade_out = match self.idle {
            Some(t) => 1.0 - ((now - t - LINGER) / FADE).clamp(0.0, 1.0) as f32,
            None => 1.0,
        };
        let alpha = motion::ease_out(fade_in) * fade_out;
        if alpha <= 0.0 {
            return None;
        }
        let Some(c) = &self.cur else {
            return self.at.map(|a| (g.pos(a), alpha));
        };
        let d = chart.drawings.iter().find(|d| d.id == c.id)?;
        let first = *d.pts.first()?;
        let e = now - c.start - c.pan_time();
        if e < c.travel {
            let to = g.pos(first);
            let from = match c.from {
                Some(a) => g.pos(a),
                None => to + vec2(-70.0, 46.0),
            };
            return Some((from.lerp(to, ease(e.max(0.0) / c.travel) as f32), alpha));
        }
        let n = d.pts.len();
        let e = e - c.travel;
        if n == 1 {
            return Some((g.pos(first), alpha));
        }
        let k = ((e / c.seg).floor() as usize + 1).min(n - 1);
        let u = ease((e - (k - 1) as f64 * c.seg) / c.seg);
        Some((g.pos(lerp_anchor(d.pts[k - 1], d.pts[k], u)), alpha))
    }

    /// Moves the playback on: starts the next drawing, scrolls the chart to
    /// it, retires a finished one. Asks for frames while anything plays.
    pub fn tick(chart: &mut Chart, ctx: &egui::Context, plot_w: f32) {
        let now = ctx.input(|i| i.time);
        let s = &mut chart.agent;
        s.fresh.retain(|(_, at)| now - at < FRESH);
        if let Some(t) = s.idle
            && now - t > LINGER + FADE
        {
            s.idle = None;
            s.at = None;
            s.trail.clear();
        }
        // Studies start drawing in once they've values (a script compiles
        // and runs first); one that never gets any is let go.
        let studies = &chart.studies;
        if let Some((known, since)) = &mut chart.agent.expect {
            let since = *since.get_or_insert(now);
            let new: Vec<u64> = studies.iter().map(|s| s.uid).filter(|u| !known.contains(u)).collect();
            for u in new {
                known.push(u);
                chart.agent.sweeps.push((u, None, None));
            }
            if now - since > 8.0 {
                chart.agent.expect = None;
            }
        }
        for (uid, start, added) in &mut chart.agent.sweeps {
            let added = *added.get_or_insert(now);
            if start.is_none() {
                let ready = studies.iter().find(|s| s.uid == *uid).is_some_and(|s| {
                    s.inst
                        .out
                        .plots
                        .iter()
                        .any(|p| p.iter().rev().take(500).any(|v| v.is_finite()))
                        || s.inst.drawings.is_some()
                });
                if ready || now - added > 8.0 {
                    *start = Some(now);
                }
            }
        }
        chart
            .agent
            .sweeps
            .retain(|(uid, start, _)| studies.iter().any(|s| s.uid == *uid) && start.is_none_or(|t| now - t < SWEEP));
        if let Some((right, w)) = chart.agent.land.take() {
            chart.view.right = right;
            if let Some(w) = w {
                chart.view.bar_w = w;
            }
        }
        if !chart.agent.active() {
            return;
        }
        if let Some((from, to, since)) = &mut chart.agent.slide {
            let u = (now - *since.get_or_insert(now)) / PAN;
            chart.view.right = *from + (*to - *from) * ease(u);
            // Zoom eases on a log scale, so it doesn't lurch at either end.
            if let Some((w0, w1)) = chart.agent.zoom {
                let k = ease(u) as f32;
                chart.view.bar_w = (w0.ln() + (w1.ln() - w0.ln()) * k).exp();
            }
            if u >= 1.0 {
                chart.agent.slide = None;
                chart.agent.zoom = None;
            }
        }
        // The current drawing done (or gone: undone, deleted)?
        if let Some(c) = &chart.agent.cur {
            let n = chart.drawings.iter().find(|d| d.id == c.id).map(|d| d.pts.len());
            match n {
                Some(n) if now - c.start < c.total(n) => {}
                _ => {
                    let id = c.id;
                    let last = chart
                        .drawings
                        .iter()
                        .find(|d| d.id == id)
                        .and_then(|d| d.pts.last().copied());
                    let s = &mut chart.agent;
                    if n.is_some() {
                        s.fresh.push((id, now));
                    }
                    s.at = last.or(s.at);
                    s.cur = None;
                }
            }
        }
        if chart.agent.cur.is_none() && !chart.agent.held {
            // The next one that's still there.
            while let Some((id, tag)) = chart.agent.queue.pop_front() {
                let Some(d) = chart.drawings.iter().find(|d| d.id == id) else {
                    continue;
                };
                if d.pts.is_empty() || !d.shows_on(chart.tf) {
                    continue;
                }
                let pan = pan_for(chart, &d.pts, plot_w);
                let n = d.pts.len();
                let s = &mut chart.agent;
                s.tag = tag;
                if s.at.is_none() && s.idle.is_none() {
                    s.shown = now;
                }
                let travel = match s.at {
                    Some(a) if (a.p - d.pts[0].p).abs() < f64::EPSILON && a.t == d.pts[0].t => 0.0,
                    Some(_) => TRAVEL,
                    None => TRAVEL * 0.8,
                };
                s.cur = Some(Cur {
                    id,
                    start: now,
                    pan,
                    from: s.at,
                    travel: if pan.is_none() && travel > 0.0 {
                        travel.max(HOP)
                    } else {
                        travel
                    },
                    seg: if n > 1 { DRAG.min(DRAGS / (n - 1) as f64) } else { 0.0 },
                });
                s.idle = None;
                break;
            }
            if chart.agent.cur.is_none() && chart.agent.idle.is_none() && chart.agent.at.is_some() {
                chart.agent.idle = Some(now);
            }
        }
        // Scrolling to it.
        if let Some(c) = &chart.agent.cur
            && let Some((from, to)) = c.pan
        {
            let u = ease((now - c.start) / PAN);
            chart.view.right = from + (to - from) * u;
        }
        if chart.agent.active() {
            ctx.request_repaint();
        }
    }

    /// Paints the cursor and its trail (over the drawings and the legend).
    pub fn paint(&mut self, p: &Painter, chart: &Chart, g: &Geo, t: &Theme, now: f64) {
        let Some((at, alpha)) = self.cursor(chart, g, now) else {
            self.trail.clear();
            return;
        };
        if self.trail.back().is_none_or(|(_, q)| *q != at) {
            self.trail.push_back((now, at));
        }
        while self.trail.front().is_some_and(|(w, _)| now - w > 0.3) {
            self.trail.pop_front();
        }
        let p = p.with_clip_rect(g.rect.expand(2.0));
        let dot = crate::claude::dot::Dot {
            tag: &self.tag,
            at,
            trail: &self.trail,
            alpha,
            // It lets go of what it just drew.
            pressed: self.fresh.last().and_then(|(id, when)| {
                let d = chart.drawings.iter().find(|d| d.id == *id)?;
                Some((*when, g.pos(*d.pts.last()?)))
            }),
            now,
            rest: at,
            place: None,
            bounds: g.rect,
        };
        crate::claude::dot::paint(&p, t, dot);
    }
}

/// Where to scroll so a drawing's points are in view, if they aren't.
fn pan_for(chart: &Chart, pts: &[Anchor], plot_w: f32) -> Option<(f64, f64)> {
    if plot_w < 50.0 || chart.bars.is_empty() {
        return None;
    }
    let span = (plot_w / chart.view.bar_w) as f64;
    let right = chart.view.right;
    let left = right - span;
    let ix: Vec<f64> = pts.iter().filter_map(|a| chart.crosshair_index(a.t)).collect();
    let (lo, hi) = ix.iter().fold((f64::MAX, f64::MIN), |(l, h), &i| (l.min(i), h.max(i)));
    if lo == f64::MAX {
        return None;
    }
    let margin = (span * 0.08).max(2.0);
    if lo >= left + margin * 0.5 && hi <= right - margin * 0.5 {
        return None;
    }
    let to = if hi - lo + 2.0 * margin > span {
        // Wider than the view: its end in view.
        hi + margin
    } else if lo < left + margin * 0.5 {
        lo - margin + span
    } else {
        hi + margin
    };
    Some((right, to))
}

/// Around the name in its pill.
const PILL_ROOM: egui::Vec2 = vec2(16.0, 6.0);

/// How big the pill with `name` is.
pub(crate) fn pill_size(p: &Painter, name: &str) -> egui::Vec2 {
    let text = p.layout_no_wrap(name.to_string(), theme::medium(11.5), Color32::WHITE);
    text.size() + PILL_ROOM
}

/// A pill with the model's name, its top left at `at` (the agent's dot and
/// the Editor's caret have it), in the agent's colour with a soft glow.
pub(crate) fn pill_at(p: &Painter, t: &Theme, at: Pos2, tag: &Tag, alpha: f32) {
    let fill = tag.agent.accent(t);
    let ink = tag.agent.on_accent(t);
    let gal = p.layout_no_wrap(tag.name.clone(), theme::medium(11.5), ink);
    let size = gal.size() + PILL_ROOM;
    let r = Rect::from_min_size(at, size);
    let round = CornerRadius::same((size.y / 2.0) as u8);
    // Codex's and OpenCode's is the text's colour, which would glare.
    let glow = if fill == t.text { 0.22 } else { 0.55 };
    let glow = egui::Shadow {
        offset: [0, 0],
        blur: 18,
        spread: 1,
        color: motion::with_alpha(fill, glow * alpha),
    };
    p.add(glow.as_shape(r, round));
    p.rect_filled(r, round, motion::with_alpha(fill, alpha));
    p.rect_stroke(
        r,
        round,
        Stroke::new(1.0, motion::with_alpha(Color32::WHITE, 0.35 * alpha)),
        egui::StrokeKind::Inside,
    );
    let at = r.center() - gal.size() / 2.0;
    p.galley_with_override_text_color(at, gal, motion::with_alpha(ink, alpha));
}
