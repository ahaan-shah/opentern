//! Bar replay, as on TradingView: pick a bar, the chart cuts back to it,
//! then steps forward one bar at a time (by hand or playing at a speed).
//! Studies and strategies see only the bars replayed so far, so a
//! strategy's trades appear as the replay reaches them.
//!
//! A replay is at a moment (`Replay::now`): the end of the candle last
//! stepped to. Bars over by then show whole; the one under way shows as far
//! as it had come, built from shorter ones (`replay_parts.rs`), and never
//! early. `replay_sync.rs` keeps a layout's charts at the same moment.

use super::Chart;
use super::replay_parts::Parts;
use crate::claude::cursor::{self, Spot};
use crate::i18n::{tr, trf};
use crate::icons::ph;
use crate::motion;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use egui::{Align2, CornerRadius, Id, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use opentern_core::{Bar, Timeframe};
use std::time::{Duration, Instant};

/// Bars per second for each speed choice.
pub const SPEEDS: [(f32, &str); 6] = [
    (0.1, "10s"),
    (0.33, "3s"),
    (1.0, "1s"),
    (3.0, "0.3s"),
    (10.0, "0.1s"),
    (30.0, "0.03s"),
];

/// A speed by its name ("1s", "1s per bar").
pub fn speed_named(s: &str) -> Option<usize> {
    let s = s.trim().trim_end_matches(" per bar");
    SPEEDS.iter().position(|(_, l)| *l == s)
}

/// The bars loaded before the moment when a chart comes to it, for its
/// indicators and something to look at.
const BEFORE: i64 = 100;

pub struct Replay {
    /// Choosing the bar to start from (the cursor shows where it cuts).
    pub selecting: bool,
    /// Every real bar, including the ones not replayed yet. Empty while
    /// another interval's load.
    pub full: Vec<Bar>,
    /// How many of `full` are on the chart, whole.
    pub cut: usize,
    pub playing: bool,
    /// Index into `SPEEDS`.
    pub speed: usize,
    /// What's known (ms): nothing from later shows. None until a bar is
    /// picked.
    pub now: Option<i64>,
    /// The bar under way at that moment, as far as it had come.
    pub half: Option<Bar>,
    /// The interval it's stepped by.
    pub(super) grain: Timeframe,
    pub(super) last_step: Option<Instant>,
    /// Shorter bars, to build `half` from.
    pub(super) parts: Parts,
    /// The bars on the chart aren't the ones `full` has now.
    stale: bool,
    /// It was said that the history doesn't reach the moment.
    pub(super) told: bool,
}

/// What a chart's replay controls show, and what was asked there
/// (`replay_sync.rs`).
#[derive(Default)]
pub struct ReplayUi {
    /// Not on this chart: another one has them.
    pub hidden: bool,
    /// Whether the layout's charts replay together; none with a single one.
    pub sync: Option<bool>,
    /// The button was pressed.
    pub pressed: bool,
    /// The user (or the agent) did something with this chart's replay: the
    /// others follow it.
    pub led: bool,
    /// Its symbol changed: it's out of the others' replay.
    pub left: bool,
    /// It was drawn since the last look: a replay nobody sees doesn't play.
    pub drawn: bool,
}

impl Replay {
    pub(super) fn selecting(grain: Timeframe) -> Replay {
        Replay {
            selecting: true,
            full: Vec::new(),
            cut: 0,
            playing: false,
            speed: 2,
            now: None,
            half: None,
            grain,
            last_step: None,
            parts: Parts::default(),
            stale: false,
            told: false,
        }
    }

    pub fn left(&self) -> usize {
        self.full.len().saturating_sub(self.cut)
    }

    pub(super) fn every(&self) -> Duration {
        Duration::from_secs_f32(1.0 / SPEEDS[self.speed.min(SPEEDS.len() - 1)].0)
    }

    /// Whether the next step is due while it plays.
    pub(super) fn due(&self) -> bool {
        self.playing && self.last_step.is_none_or(|t| t.elapsed() >= self.every())
    }
}

impl Chart {
    /// A bar was picked, and it isn't back to live yet.
    pub fn replaying(&self) -> bool {
        self.replay_now().is_some()
    }

    /// The moment its replay is at (ms).
    pub fn replay_now(&self) -> Option<i64> {
        self.replay.as_ref().and_then(|r| r.now)
    }

    /// The candle under way at a replay's moment, when it's on the chart.
    pub fn replay_half(&self) -> Option<Bar> {
        self.replay.as_ref().and_then(|r| r.half)
    }

    /// Every bar it has, the ones a replay hides too.
    pub(super) fn history(&self) -> &[Bar] {
        match self.replay.as_ref().filter(|r| r.now.is_some()) {
            Some(r) => &r.full,
            None => &self.raw,
        }
    }

    /// When bar `i` of `bars` was over: no later than the next one starts.
    pub(super) fn over_at(&self, bars: &[Bar], i: usize) -> i64 {
        let end = crate::strategy::bar_end(&self.symbol, self.tf, bars[i].time, self.shows_ext());
        match bars.get(i + 1).filter(|_| self.tf.is_intraday()) {
            Some(next) => end.min(next.time),
            None => end,
        }
    }

    /// How many of `bars` were over at `now`.
    fn over_by(&self, bars: &[Bar], now: i64) -> usize {
        // (Bars from after it can't be, so few ends are worked out.)
        let mut k = bars.partition_point(|b| b.time < now);
        while k > 0 && self.over_at(bars, k - 1) > now {
            k -= 1;
        }
        k
    }

    /// The Replay button: start choosing a bar (or stop choosing).
    pub fn toggle_replay(&mut self) {
        match &self.replay {
            None => self.replay = Some(Replay::selecting(self.tf)),
            Some(_) => self.exit_replay(),
        }
        self.replay_ui.led = true;
    }

    /// Picking another bar to start from, or no longer.
    pub fn replay_select(&mut self) {
        if let Some(r) = &mut self.replay {
            r.selecting = !r.selecting;
            r.playing = false;
            self.replay_ui.led = true;
        }
    }

    /// Starts the replay at shown bar `i`: it and everything before it stay.
    pub fn replay_from(&mut self, i: usize) {
        let Some(at) = self.bars.get(i).map(|b| b.time) else {
            return;
        };
        let was = self.replay.take();
        let speed = was.as_ref().map_or(2, |r| r.speed);
        let (full, parts) = match was {
            Some(r) if r.now.is_some() => (r.full, r.parts),
            _ => (self.raw.clone(), Parts::default()),
        };
        if full.is_empty() {
            return;
        }
        let cut = full.partition_point(|b| b.time <= at).max(1);
        self.raw = full[..cut].to_vec();
        self.replay = Some(Replay {
            now: Some(self.over_at(&full, cut - 1)),
            selecting: false,
            full,
            cut,
            speed,
            parts,
            ..Replay::selecting(self.tf)
        });
        self.replay_ui.led = true;
        self.cut_compares();
        self.rebuild();
        self.view.right = self.latest_right();
        self.data_version += 1;
    }

    /// Starts the replay at the bar a date falls on (there's always one left
    /// to step to).
    pub(super) fn replay_at(&mut self, t: i64) {
        if let Some(r) = self.replay.as_ref().filter(|r| r.now.is_some() && !r.full.is_empty()) {
            self.raw = r.full.clone();
            self.rebuild();
        }
        let i = self.bar_from(t).min(self.bars.len().saturating_sub(2));
        self.replay_from(i);
    }

    /// Goes to a replay's moment, whatever this chart was doing: another
    /// chart is there, or this one was on another interval.
    pub(super) fn replay_join(&mut self, now: i64, grain: Timeframe) {
        let r = self.replay.get_or_insert_with(|| Replay::selecting(grain));
        r.selecting = false;
        if r.now.is_none() {
            r.full = std::mem::take(&mut self.raw);
            (r.now, r.cut, r.half, r.stale) = (Some(now), 0, None, true);
        }
    }

    /// Puts the chart at a moment, with `half` of the candle under way.
    /// Forwards it's ticks, not the whole history again.
    pub(super) fn replay_move(&mut self, now: i64, half: Option<Bar>) {
        let Some(r) = self.replay.as_ref().filter(|r| r.now.is_some()) else {
            return;
        };
        let cut = self.over_by(&r.full, now);
        let (was, had, stale, moved) = (r.cut, r.half, r.stale, r.now != Some(now));
        let same = cut == was && half == had && !stale;
        let ahead = !stale && !self.raw.is_empty() && (cut > was || (cut == was && (half.is_some() || had.is_none())));
        let fresh: Vec<Bar> = if ahead {
            r.full[was..cut].iter().copied().chain(half).collect()
        } else {
            Vec::new()
        };
        let ahead = ahead && !self.crosses_dividend(&fresh);
        if !ahead && !same {
            self.raw = r.full[..cut].iter().copied().chain(half).collect();
        }
        if let Some(r) = &mut self.replay {
            (r.now, r.cut, r.half, r.stale) = (Some(now), cut, half, false);
        }
        if moved || stale {
            self.cut_compares();
        }
        if same {
            return;
        }
        self.data_version += 1;
        if ahead {
            for b in fresh {
                self.tick_bars(b);
            }
            self.settle();
            return;
        }
        let (right, last, empty) = (self.view.right, self.last_index(), self.bars.is_empty());
        self.rebuild();
        if empty || self.bars.is_empty() {
            self.view.right = self.latest_right();
        } else if !stale {
            // The view goes along, as it does forwards.
            self.view.right = right + self.last_index() - last;
        }
    }

    /// Whether a dividend the prices are adjusted for lies between the
    /// chart's last bar and `fresh`: all before it are scaled then.
    fn crosses_dividend(&self, fresh: &[Bar]) -> bool {
        let (Some(c), Some(a), Some(b)) = (self.adjusts(), self.raw.last(), fresh.last()) else {
            return false;
        };
        let market = opentern_core::calendar::Market::of(&self.symbol);
        let day = |t: i64| match self.tf.is_intraday() {
            true => super::trading_day(market, &self.sym_tz, t),
            false => t,
        };
        let (a, b) = (day(a.time), day(b.time));
        c.dividends.iter().any(|(ex, _)| a < *ex && *ex <= b)
    }

    /// Compared symbols show what was known at the moment too.
    pub(super) fn cut_compares(&mut self) {
        let (now, tf, ext) = (self.replay_now(), self.tf, self.shows_ext());
        for c in &mut self.compares {
            c.known = now.map(|now| {
                let mut k = c.bars.partition_point(|b| b.time < now);
                while k > 0 && crate::strategy::bar_end(&c.symbol, tf, c.bars[k - 1].time, ext) > now {
                    k -= 1;
                }
                k
            });
        }
    }

    /// Loads older history when it doesn't reach the moment.
    pub(super) fn replay_reach(&mut self) {
        let Some(r) = self.replay.as_ref().filter(|r| !r.told) else {
            return;
        };
        let (Some(now), Some(first)) = (r.now, r.full.first()) else {
            return;
        };
        let from = now - BEFORE * self.tf.millis().unwrap_or(30 * 86_400_000);
        if first.time > from && !self.complete && self.going.is_none() {
            self.going = Some(super::goto::Going::kept(from));
        }
    }

    /// One bar back, paused. False at the first one.
    pub fn replay_back(&mut self) -> bool {
        let Some(r) = self.replay.as_mut().filter(|r| r.now.is_some()) else {
            return false;
        };
        (r.playing, r.selecting) = (false, false);
        self.replay_ui.led = true;
        // (A candle under way goes first.)
        let last = r.cut + usize::from(r.half.is_some());
        if last < 2 || r.full.is_empty() {
            return false;
        }
        r.grain = self.tf;
        let Some(r) = &self.replay else { return false };
        let now = self.over_at(&r.full, last - 2);
        self.replay_move(now, None);
        true
    }

    /// Plays or pauses the replay.
    pub fn replay_play(&mut self) {
        if let Some(r) = self.replay.as_mut().filter(|r| r.now.is_some()) {
            r.playing = !r.playing && (r.cut < r.full.len() || r.full.is_empty());
            r.selecting = false;
            self.replay_ui.led = true;
        }
    }

    /// The next speed.
    fn replay_faster(&mut self) {
        if let Some(r) = &mut self.replay {
            r.speed = (r.speed + 1) % SPEEDS.len();
            self.replay_ui.led = true;
        }
    }

    /// One bar forward. False when there are none left.
    pub fn replay_step(&mut self) -> bool {
        let Some(r) = self.replay.as_mut() else { return false };
        if r.now.is_none() || r.full.is_empty() {
            return false;
        }
        r.selecting = false;
        self.replay_ui.led = true;
        if r.cut >= r.full.len() {
            r.playing = false;
            return false;
        }
        r.grain = self.tf;
        let Some(r) = &self.replay else { return false };
        let now = self.over_at(&r.full, r.cut);
        self.replay_move(now, None);
        true
    }

    /// Back to live: every bar again.
    pub fn exit_replay(&mut self) {
        let Some(r) = self.replay.take() else { return };
        self.replay_ui.led = true;
        if self.going.as_ref().is_some_and(|g| g.keeps()) {
            self.going = None;
        }
        if r.now.is_some() {
            self.raw = r.full;
            self.cut_compares();
            self.rebuild();
            self.view.right = self.latest_right();
        }
    }

    /// Another symbol or interval opens: the same symbol's replay stays at
    /// its moment while the bars load, another's ends it.
    pub(super) fn replay_reset(&mut self, same: bool, intervals: bool) {
        if !same {
            self.replay_ui.left = self.replay.is_some() && self.replay_ui.sync == Some(true);
            self.replay = None;
            return;
        }
        let Some(r) = self.replay.as_mut().filter(|r| r.now.is_some()) else {
            return;
        };
        r.full.clear();
        (r.cut, r.half, r.stale, r.told) = (0, None, true, false);
        // (Extended hours turned on or off: other shorter bars.)
        if !intervals {
            r.parts = Parts::default();
        }
    }

    /// New data while replaying goes to the hidden bars; the chart keeps
    /// showing the replay. Returns true when it took the event.
    pub(super) fn replay_absorb(&mut self, e: &opentern_data::Event) -> bool {
        let Some(r) = self.replay.as_mut().filter(|r| r.now.is_some()) else {
            return false;
        };
        match e {
            opentern_data::Event::Bars { bars, complete, .. } => {
                r.full = bars.clone();
                r.parts.changed();
                self.complete = *complete;
                self.asked_more = false;
                let Some(r) = &self.replay else { return true };
                let now = r.now.unwrap_or(i64::MIN);
                let cut = self.over_by(&r.full, now);
                let next = r.full.get(cut).map(|b| b.time);
                let half = r.half.filter(|h| Some(h.time) == next);
                let shown = self.raw.len() - usize::from(r.half.is_some()).min(self.raw.len());
                let stale = r.stale || self.raw[..shown] != r.full[..cut];
                if let Some(r) = &mut self.replay {
                    r.stale = stale;
                    if !stale {
                        r.cut = cut;
                    }
                }
                self.replay_move(now, half);
                self.replay_reach();
                true
            }
            opentern_data::Event::Tick { bar, .. } => {
                match r.full.last_mut() {
                    Some(last) if last.time == bar.time => *last = *bar,
                    Some(last) if last.time > bar.time => {}
                    // (Its history is still on its way.)
                    None => {}
                    _ => r.full.push(*bar),
                }
                true
            }
            _ => false,
        }
    }

    /// It's on screen: it plays, and the next frame comes when a step is
    /// due.
    pub(super) fn replay_drawn(&mut self, ctx: &egui::Context) {
        self.replay_ui.drawn = true;
        if self.replay_ui.led || self.replay_ui.pressed {
            // (The others follow before the next frame.)
            ctx.request_repaint();
        }
        if let Some(r) = self.replay.as_ref().filter(|r| r.playing) {
            let wait = r
                .last_step
                .map_or(Duration::ZERO, |t| r.every().saturating_sub(t.elapsed()));
            ctx.request_repaint_after(wait);
        }
    }
}

fn bar_id() -> Id {
    Id::new("replay-bar-rect")
}

/// Where a replay's controls are on screen, when one was drawn this frame
/// or the last: their spot is fixed, so other floating bars move instead.
pub fn bar_rect(ctx: &egui::Context) -> Option<Rect> {
    let now = ctx.cumulative_frame_nr();
    ctx.data(|d| d.get_temp::<(Rect, u64)>(bar_id()))
        .filter(|(_, f)| *f + 1 >= now)
        .map(|(r, _)| r)
}

/// The replay's floating controls at the bottom of the main pane, in the
/// favourite drawings toolbar's look: the same height, corners, shadow,
/// square icon buttons (names in their tooltips) and dividers.
pub fn controls(ui: &mut Ui, chart: &mut Chart, t: &Theme, pane: Rect) {
    const BTN: f32 = 32.0;
    const GAP: f32 = 2.0;
    const PAD: f32 = 5.0;
    const RULE: f32 = 9.0;
    if chart.replay_ui.hidden {
        return;
    }
    let Some(r) = chart.replay.as_ref() else { return };
    let selecting = r.selecting;
    let playing = r.playing;
    let speed = r.speed;
    let started = r.now.is_some();
    let sync = chart.replay_ui.sync;
    let left = r.left();
    let speed_label = SPEEDS[speed.min(SPEEDS.len() - 1)].1;
    let measure = |text: &str, font: egui::FontId| ui.painter().layout_no_wrap(text.to_string(), font, t.text).size().x;
    let speed_text = format!("{}  {speed_label}", ph::GAUGE);
    let speed_w = measure(&speed_text, theme::medium(12.5)) + 16.0;
    let hint = tr("Click a bar to start from it");
    let left_text = trf!("{left} left");
    let picking = selecting && !started;
    let first = if sync.is_some() { 3.0 } else { 2.0 };
    let w = if picking {
        PAD + (BTN + GAP) * first - GAP + RULE + measure(hint, theme::regular(12.5)) + 12.0 + BTN + PAD
    } else {
        PAD + (BTN + GAP) * first - GAP
            + RULE
            + (BTN + GAP) * 3.0
            + speed_w
            + RULE
            + BTN
            + 8.0
            + measure(&left_text, theme::regular(12.0))
            + 8.0
            + BTN
            + PAD
    };
    let h = BTN + PAD * 2.0;
    let bar = Rect::from_center_size(pos2(pane.center().x, pane.bottom() - h / 2.0 - 12.0), vec2(w, h));
    // The favourite drawings toolbar steps out of its way (`favbar.rs`).
    let frame = ui.ctx().cumulative_frame_nr();
    ui.ctx().data_mut(|d| d.insert_temp(bar_id(), (bar, frame)));
    let radius = CornerRadius::same(12);
    let p = ui.painter();
    p.add(ui.visuals().popup_shadow.as_shape(bar, radius));
    p.rect(
        bar,
        radius,
        t.popup(),
        Stroke::new(1.0, t.edge()),
        egui::StrokeKind::Inside,
    );
    let key = chart_key(bar.min);
    let mut x = bar.left() + PAD;
    let top = bar.top() + PAD;
    let rule = |ui: &Ui, x: &mut f32| {
        let cx = *x + RULE / 2.0 - GAP / 2.0;
        ui.painter()
            .vline(cx, bar.y_range().shrink(PAD + 6.0), Stroke::new(1.0, t.border));
        *x += RULE - GAP;
    };
    let press = |ui: &mut Ui, x: &mut f32, glyph: &str, tip: &str, on: bool, id: &str| {
        let r = Rect::from_min_size(pos2(*x, top), vec2(BTN, BTN));
        *x = r.right() + GAP;
        let resp = ui.interact(r, Id::new(("replay", key, id)), Sense::click());
        if let Some(b) = ["play", "step", "close"].into_iter().find(|b| *b == id) {
            cursor::mark(ui, Spot::Replay(b), r);
        }
        crate::widgets::tool_button_look(ui, t, resp, glyph, tip, on)
    };
    let icon = |ui: &mut Ui, x: &mut f32, glyph: &str, tip: &str, on: bool, id: &str| {
        press(ui, x, glyph, tip, on, id).clicked()
    };
    if icon(ui, &mut x, ph::SCISSORS, tr("Select bar"), selecting, "select") {
        chart.replay_select();
    }
    let date = press(ui, &mut x, ph::CALENDAR_BLANK, tr("Start from a date"), false, "date");
    super::goto::picker(&date, chart, t, true);
    if chart.replay.is_none() {
        // It loads the history first.
        return;
    }
    if let Some(on) = sync
        && icon(ui, &mut x, ph::LINK, tr("Replay all charts together"), on, "sync")
    {
        chart.replay_ui.pressed = true;
    }
    rule(ui, &mut x);
    if picking {
        ui.painter().text(
            pos2(x + 6.0, bar.center().y),
            Align2::LEFT_CENTER,
            hint,
            theme::regular(12.5),
            t.text2,
        );
        let mut xr = bar.right() - PAD - BTN;
        if icon(ui, &mut xr, ph::X, tr("Close"), false, "close") {
            chart.exit_replay();
        }
        return;
    }
    if icon(ui, &mut x, ph::SKIP_BACK, tr("Back one bar"), false, "back") {
        chart.replay_back();
    }
    let (glyph, tip) = if playing {
        (ph::PAUSE, tr("Pause"))
    } else {
        (ph::PLAY, tr("Play"))
    };
    if icon(ui, &mut x, glyph, tip, playing, "play") {
        chart.replay_play();
    }
    if icon(ui, &mut x, ph::SKIP_FORWARD, tr("Forward one bar"), false, "step") {
        chart.replay_step();
    }
    // The speed: its value in words, so a button with text.
    let sr = Rect::from_min_size(pos2(x, top), vec2(speed_w, BTN));
    x = sr.right() + GAP;
    let resp = ui.interact(sr, Id::new(("replay", key, "speed")), Sense::click());
    cursor::mark(ui, Spot::Replay("speed"), sr);
    let hov = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::MICRO);
    let pt = ui.painter();
    pt.rect_filled(sr, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), hov));
    pt.text(
        sr.center(),
        Align2::CENTER_CENTER,
        &speed_text,
        theme::medium(12.5),
        motion::lerp_color(t.text2, t.text, hov),
    );
    if resp
        .tip(tr("Speed: time per bar (click to change)"))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        chart.replay_faster();
    }
    rule(ui, &mut x);
    if icon(ui, &mut x, ph::FAST_FORWARD, tr("Jump to real time"), false, "live") {
        chart.exit_replay();
        return;
    }
    ui.painter().text(
        pos2(x + 6.0, bar.center().y),
        Align2::LEFT_CENTER,
        left_text,
        theme::regular(12.0),
        t.text3,
    );
    let mut xr = bar.right() - PAD - BTN;
    if icon(ui, &mut xr, ph::X, tr("Close"), false, "close") {
        chart.exit_replay();
    }
}

fn chart_key(p: Pos2) -> (i32, i32) {
    (p.x as i32, p.y as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentern_core::Timeframe;
    use opentern_data::Event;

    fn bars(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let c = 100.0 + (i as f64 * 0.3).sin() * 5.0;
                Bar {
                    time: i as i64 * 3_600_000,
                    open: c - 0.5,
                    high: c + 1.0,
                    low: c - 1.0,
                    close: c,
                    quote_volume: None,
                    volume: 10.0,
                }
            })
            .collect()
    }

    #[test]
    fn replay_cuts_steps_and_ends_where_live_is() {
        let sym = opentern_core::starter_watchlist().remove(0);
        let mut c = Chart::new(1, sym, Timeframe::parse("1h").unwrap());
        let rsi = opentern_series::builtins::by_id("rsi").unwrap();
        c.add_study(rsi, &rsi.default_inputs(), super::super::StudyLook::defaults(rsi), None);
        c.apply(Event::Bars {
            chart: 1,
            bars: bars(200),
            complete: true,
        });
        let full_rsi = c.studies[0].inst.out.plots[0].clone();
        c.toggle_replay();
        c.replay_from(99);
        assert_eq!(c.bars.len(), 100);
        // A live tick goes to the hidden bars, not the chart.
        c.apply(Event::Tick {
            chart: 1,
            bar: bars(201)[200],
        });
        assert_eq!(c.bars.len(), 100);
        for _ in 0..50 {
            assert!(c.replay_step());
        }
        assert_eq!(c.bars.len(), 150);
        // Values after stepping equal the full run's (studies stepped bar by bar).
        let v = &c.studies[0].inst.out.plots[0];
        for i in 0..149 {
            let (a, b) = (v[i], full_rsi[i]);
            assert!((a.is_nan() && b.is_nan()) || (a - b).abs() < 1e-9, "bar {i}");
        }
        c.exit_replay();
        assert_eq!(c.bars.len(), 201);
        assert!(c.replay.is_none());
    }
}
