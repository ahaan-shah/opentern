//! Going to a date: the calendar beside the date ranges and in the replay
//! bar. Picking a day (or two, or the oldest bar there is) sets where the
//! chart goes (`Chart::going`); older history loads until it's there
//! (`App::poll_going`), then the chart moves (`Chart::land`) or the replay
//! starts.

use super::Chart;
use crate::i18n::{tr, trf};
use crate::icons::ph;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets as w;
use egui::{Align, Align2, CornerRadius, Id, Layout, Rect, Sense, Stroke, Ui, pos2, vec2};
use jiff::ToSpan;
use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use opentern_core::{Timeframe, Unit};
use std::time::{Duration, Instant};

/// The most bars loaded to get there: past this a longer interval is the
/// way (a year of minutes).
pub(super) const MOST: usize = 500_000;
/// An older page that takes longer than this isn't coming.
const PAGE: Duration = Duration::from_secs(45);

/// Where a chart is on its way to.
#[derive(Clone, Debug, PartialEq)]
pub struct Going {
    /// `i64::MIN`: the oldest bar there is.
    pub from: i64,
    /// The end of a range, included.
    pub to: Option<i64>,
    /// Start a replay there, at this speed.
    pub replay: Option<usize>,
    /// Only the history: a replay under way needs it (another interval, or
    /// a chart that joined it).
    keep: bool,
    /// The bars there were when an older page was last asked for.
    asked: Option<(usize, Instant)>,
}

impl Going {
    /// The history back to `from`, for a replay to go on.
    pub(super) fn kept(from: i64) -> Going {
        Going {
            from,
            to: None,
            replay: None,
            keep: true,
            asked: None,
        }
    }

    pub(super) fn keeps(&self) -> bool {
        self.keep
    }
}

/// Its history is all in, and it doesn't go back that far.
pub(super) fn whole() -> String {
    tr("That's as far back as its history goes on this interval.").into()
}

/// More than a chart loads.
pub(super) fn far() -> String {
    tr("That's a lot of bars. A longer interval goes back further.").into()
}

/// The next older page, with `n` bars in: asked for, waited for, or given up
/// on (`failed`: the source has said why).
pub(super) fn page(asked: &mut Option<(usize, Instant)>, n: usize, failed: Option<String>) -> Step {
    match *asked {
        Some((k, _)) if k == n && failed.is_some() => Step::Stay(failed.unwrap_or_default()),
        Some((k, at)) if k == n && at.elapsed() < PAGE => Step::Wait,
        Some((k, _)) if k == n => Step::Stay(tr("Older history didn't load. Try again.").into()),
        _ => {
            *asked = Some((n, Instant::now()));
            Step::More
        }
    }
}

/// What a step of going there came to.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// Nothing to do yet.
    Wait,
    /// Ask for older bars.
    More,
    There,
    /// As far as its history goes, with what to tell the user.
    Short(String),
    /// Not going: the chart stays as it is, with what to tell the user.
    Stay(String),
}

impl Chart {
    /// The zone dates on this chart are in: daily and longer bars are
    /// stamped at UTC midnight of their date.
    pub(super) fn date_zone(&self) -> TimeZone {
        match self.tf.is_intraday() {
            true => self.tz.clone(),
            false => TimeZone::UTC,
        }
    }

    pub fn go_to(&mut self, from: i64, to: Option<i64>) {
        self.fit_days = None;
        self.going = Some(Going {
            from,
            to,
            replay: None,
            keep: false,
            asked: None,
        });
    }

    /// The bar a date's time falls on: the first from then on, or the week
    /// or month it's in.
    pub(super) fn bar_from(&self, t: i64) -> usize {
        let long = !self.tf.is_intraday() && self.tf != Timeframe::new(1, Unit::Day);
        let i = match long {
            true => self.bars.partition_point(|b| b.time <= t).saturating_sub(1),
            false => self.bars.partition_point(|b| b.time < t),
        };
        i.min(self.bars.len().saturating_sub(1))
    }

    /// One look at whether it can go there now.
    pub fn going_step(&mut self) -> Step {
        let kept = self.going.as_ref().is_some_and(|g| g.keep);
        let failed = match &self.status {
            // (Yahoo's say so until their first poll, with the history in.)
            super::Status::Loading if kept && !self.history().is_empty() => None,
            super::Status::Loading => return Step::Wait,
            super::Status::Offline(e) | super::Status::Error(e) => Some(e.clone()),
            super::Status::Live => None,
        };
        let bars = match self.replay.as_ref().filter(|r| kept && r.now.is_some()) {
            Some(r) => &r.full,
            None => &self.raw,
        };
        let (Some(g), Some(first)) = (&mut self.going, bars.first()) else {
            return Step::Wait;
        };
        if first.time <= g.from {
            return Step::There;
        }
        let n = bars.len();
        if self.complete {
            return match g.from {
                i64::MIN => Step::There,
                _ => Step::Short(whole()),
            };
        }
        if n >= MOST {
            return Step::Short(far());
        }
        // Clearly too far: say so now, not after minutes of loading.
        if g.from != i64::MIN && g.asked.is_none() {
            let each = (bars[n - 1].time - first.time) / (n as i64 - 1).max(1);
            if each > 0 && n > 100 && (first.time - g.from) / each > MOST as i64 {
                return Step::Stay(far());
            }
        }
        page(&mut g.asked, n, failed)
    }

    /// Its history is in: a replay starts there, or the view moves on the
    /// next frame (`land`, which knows how wide it is).
    pub fn arrive(&mut self) {
        let Some(g) = self.going.take() else { return };
        if g.keep {
            return;
        }
        match g.replay {
            Some(speed) => {
                self.replay_at(g.from);
                if let Some(r) = &mut self.replay {
                    r.speed = speed;
                }
            }
            None => self.landing = Some((g.from, g.to)),
        }
    }

    /// Moves the view to where it was going, on a plot `width` wide: a date
    /// in the middle at the zoom there is, a range filling it.
    pub fn land(&mut self, width: f32) {
        let Some((from, to)) = self.landing.take() else { return };
        if self.bars.is_empty() {
            return;
        }
        let before = (self.view.right, self.view.bar_w);
        let i = self.bar_from(from);
        match to {
            Some(to) => {
                let j = self.bars.partition_point(|b| b.time <= to).saturating_sub(1).max(i);
                let span = (j - i + 1) as f32;
                self.view.bar_w = (width / (span + 4.0)).clamp(0.4, self.max_bar_w());
                // (A short one sits in the middle.)
                let shown = f64::from(width / self.view.bar_w);
                self.view.right = (i + j + 1) as f64 / 2.0 + shown / 2.0;
            }
            None => {
                let shown = f64::from(width / self.view.bar_w.max(0.01));
                self.view.right = (i as f64 + 0.5 + shown / 2.0).min(self.latest_right());
            }
        }
        for p in &mut self.panes {
            p.scale.auto = true;
        }
        self.agent.glide(before, (self.view.right, self.view.bar_w));
    }

    /// The history a replay needs doesn't go back that far, or didn't load:
    /// what to tell the user, unless the chart shows some of it anyway. A
    /// replay of its own starts at the oldest bar then; in the others' it
    /// waits, empty, for the moment to reach it.
    fn kept_short(&mut self, step: Step) -> Option<String> {
        self.going = None;
        let alone = self.replay_ui.sync != Some(true);
        let r = self.replay.as_mut()?;
        r.told = true;
        if r.cut > 0 || r.half.is_some() {
            return None;
        }
        match step {
            Step::Short(why) => {
                if alone {
                    self.replay_at(i64::MIN);
                }
                Some(why)
            }
            Step::Stay(why) => {
                if alone {
                    self.exit_replay();
                }
                Some(why)
            }
            _ => None,
        }
    }

    /// Replays from a time: at once when its bars are there, else once
    /// they're loaded.
    pub fn replay_to(&mut self, t: i64) {
        let speed = self.replay.as_ref().map_or(2, |r| r.speed);
        let here = match self.replay.as_ref().filter(|r| r.now.is_some()) {
            Some(r) => r.full.first().is_some_and(|b| b.time <= t),
            None => self.raw.first().is_some_and(|b| b.time <= t),
        };
        if here || (self.complete && !self.raw.is_empty()) {
            return self.replay_at(t);
        }
        if self.replaying() {
            self.exit_replay();
        }
        self.replay = None;
        self.replay_ui.led = true;
        self.going = Some(Going {
            from: t,
            to: None,
            replay: Some(speed),
            keep: false,
            asked: None,
        });
    }
}

impl crate::app::App {
    /// Takes every chart that's on its way to a date a step further.
    pub(crate) fn poll_going(&mut self) {
        let (mut more, mut notes, mut kept) = (Vec::new(), Vec::new(), Vec::new());
        for c in crate::desk::charts_mut(&mut self.chart, &mut self.slots, &mut self.desks) {
            if c.going.is_none() {
                continue;
            }
            let step = c.going_step();
            if c.going.as_ref().is_some_and(Going::keeps) && matches!(step, Step::Short(_) | Step::Stay(_)) {
                kept.extend(c.kept_short(step));
                continue;
            }
            match step {
                Step::Wait => self.egui_ctx.request_repaint_after(Duration::from_millis(500)),
                Step::More => more.push(c.id),
                Step::There => c.arrive(),
                Step::Short(why) => {
                    c.arrive();
                    notes.push(why);
                }
                Step::Stay(why) => {
                    c.going = None;
                    notes.push(why);
                }
            }
            self.egui_ctx.request_repaint_after(Duration::from_millis(500));
        }
        for chart in more {
            self.hub.send(opentern_data::Request::More { chart });
        }
        for why in notes {
            let body = crate::i18n::trm(&why).to_string();
            self.notify(ph::CALENDAR_BLANK, tr("Go to date"), &body, None);
        }
        // (Several charts may say the same.)
        kept.dedup();
        for why in kept {
            let body = crate::i18n::trm(&why).to_string();
            self.notify(ph::REWIND, tr("Bar replay"), &body, None);
        }
    }
}

/// What the calendar's popup holds while it's open.
#[derive(Clone, Default)]
struct Draft {
    range: bool,
    /// The date (or a range's start), its time, and a range's end.
    from: String,
    time: String,
    to: String,
    month: Option<Date>,
    /// The next click in a range is its end.
    ending: bool,
}

/// "2026-12-25", "2026-12" or "2026".
fn parse_date(s: &str) -> Option<Date> {
    let s = s.trim().replace(['/', '.'], "-");
    let parts: Vec<&str> = s.split('-').collect();
    let n = |k: usize| parts.get(k).map_or(Some(1), |p| p.trim().parse::<i8>().ok());
    let year = parts.first().filter(|y| y.len() == 4)?.parse::<i16>().ok()?;
    if parts.len() > 3 {
        return None;
    }
    Date::new(year, n(1)?, n(2)?).ok()
}

/// "9:30", "09:30" or nothing (midnight).
fn parse_clock(s: &str) -> Option<Time> {
    let s = s.trim();
    if s.is_empty() {
        return Some(Time::midnight());
    }
    let (h, m) = s.split_once(':').unwrap_or((s, "0"));
    Time::new(h.trim().parse().ok()?, m.trim().parse().ok()?, 0, 0).ok()
}

fn ms(d: Date, t: Time, tz: &TimeZone) -> Option<i64> {
    Some(d.to_datetime(t).to_zoned(tz.clone()).ok()?.timestamp().as_millisecond())
}

/// The calendar that opens from button `r`: a date or a range to go to,
/// or where a replay starts.
pub fn picker(r: &egui::Response, chart: &mut Chart, t: &Theme, replay: bool) {
    let popup = egui::Popup::default_response_id(r);
    let picks = if replay { Picks::Start } else { Picks::Any };
    let menu = egui::Popup::menu(r);
    if let Some((from, to)) = calendar(r, popup, menu, chart, t, picks) {
        match replay {
            true => chart.replay_to(from),
            false => chart.go_to(from, to),
        }
    }
}

/// The calendar for two dates, on button `r` while popup `id` is open, from
/// the ones there are (`now`): the days picked, both included.
pub fn dates_picker(
    r: &egui::Response,
    id: Id,
    chart: &Chart,
    t: &Theme,
    now: Option<(Date, Date)>,
) -> Option<(Date, Date)> {
    let draft = r.id.with("go-to");
    if let Some((a, b)) = now.filter(|_| egui::Popup::is_id_open(&r.ctx, id))
        && r.ctx.data(|d| d.get_temp::<Draft>(draft).is_none())
    {
        let start = Draft {
            range: true,
            from: a.to_string(),
            to: b.to_string(),
            ..Default::default()
        };
        r.ctx.data_mut(|d| d.insert_temp(draft, start));
    }
    let popup = egui::Popup::from_response(r)
        .id(id)
        .open_memory(None)
        .align(egui::RectAlign::BOTTOM_END);
    let (from, to) = calendar(r, id, popup, chart, t, Picks::Dates)?;
    let day = |ms| {
        Some(
            jiff::Timestamp::from_millisecond(ms)
                .ok()?
                .to_zoned(chart.date_zone())
                .date(),
        )
    };
    Some((day(from)?, day(to?)?))
}

/// What the calendar is for.
#[derive(Clone, Copy, PartialEq)]
enum Picks {
    /// A date or a range to go to, or the oldest bar.
    Any,
    /// Where a replay starts.
    Start,
    /// A range.
    Dates,
}

/// The calendar itself, in `menu` (whose popup is `popup`): the times picked.
fn calendar(
    r: &egui::Response,
    popup: Id,
    menu: egui::Popup<'_>,
    chart: &Chart,
    t: &Theme,
    picks: Picks,
) -> Option<(i64, Option<i64>)> {
    let id = r.id.with("go-to");
    let (replay, only) = (picks == Picks::Start, picks == Picks::Dates);
    let open = egui::Popup::is_id_open(&r.ctx, popup);
    if !open {
        r.ctx.data_mut(|d| d.remove_temp::<Draft>(id));
    }
    let mut picked_times = None;
    menu.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let zone = chart.date_zone();
            let today = jiff::Zoned::now().with_time_zone(zone.clone()).date();
            let mut d: Draft = ui.data(|x| x.get_temp(id)).unwrap_or_else(|| Draft {
                // (A still of the range tab.)
                range: only
                    || !replay
                        && std::env::var("OPENTERN_STILL").is_ok_and(|s| s.split(',').any(|p| p == "go-to:range")),
                ..Default::default()
            });
            let clock = chart.tf.is_intraday();
            const WIDE: f32 = 238.0;
            ui.set_width(WIDE);
            ui.spacing_mut().item_spacing.y = 6.0;
            if picks == Picks::Any {
                let options = [(false, tr("Date")), (true, tr("Range"))];
                ui.vertical_centered(|ui| {
                    if w::segmented_within(ui, t, &mut d.range, &options, WIDE) {
                        d.ending = false;
                    }
                });
            }
            // ---- typed
            let first = d.month.is_none();
            let mut enter = false;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                // (A popup is the fields' own colour: an edge shows them.)
                ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, t.border);
                let mut field = |ui: &mut Ui, s: &mut String, hint: &str, wide: f32| {
                    let hint = egui::RichText::new(hint).color(t.text3);
                    let f = ui.add(w::field(s).hint_text(hint).desired_width(wide));
                    enter |= f.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    f
                };
                let day = "2026-01-31";
                let one = match (d.range, clock) {
                    (true, _) => (WIDE - 6.0) / 2.0,
                    (false, true) => WIDE - 38.0 - 74.0,
                    (false, false) => WIDE - 38.0,
                };
                let f = field(ui, &mut d.from, day, one);
                if first {
                    f.request_focus();
                }
                if d.range {
                    field(ui, &mut d.to, day, one);
                } else {
                    if clock {
                        field(ui, &mut d.time, "00:00", 68.0);
                    }
                    enter |= w::tool_button(ui, t, ph::ARROW_RIGHT, tr("Go"), false, 32.0).clicked();
                }
            });
            // ---- the month
            let (from, to) = (parse_date(&d.from), parse_date(&d.to).filter(|_| d.range));
            let mut month = d.month.unwrap_or_else(|| from.unwrap_or(today).first_of_month());
            let picked = w::month_grid(ui, t, &mut month, (from, to), today, false);
            d.month = Some(month);
            let mut go = None;
            if let Some(day) = picked {
                match (d.range, d.ending, from) {
                    (false, ..) => (d.from, enter) = (day.to_string(), true),
                    (true, true, Some(from)) => {
                        // (Clicked in either order.)
                        (d.from, d.to) = (from.min(day).to_string(), from.max(day).to_string());
                        enter = true;
                    }
                    _ => (d.from, d.to, d.ending) = (day.to_string(), String::new(), true),
                }
            }
            if enter
                && let Some(a) = parse_date(&d.from)
                && let Some(clock) = parse_clock(if clock && !d.range { &d.time } else { "" })
            {
                let end = parse_date(&d.to).and_then(|b| ms(b.checked_add(1.day()).ok()?, Time::midnight(), &zone));
                go = match (d.range, end) {
                    (true, None) => None,
                    (true, Some(end)) => ms(a, clock, &zone).filter(|a| *a < end).map(|a| (a, Some(end - 1))),
                    _ => ms(a, clock, &zone).map(|a| (a, None)),
                };
            }
            if !d.range {
                w::menu_rule(ui, t);
                if w::menu_item(ui, t, Some(ph::ARROW_LINE_LEFT), tr("Oldest"), "", false).clicked() {
                    go = Some((i64::MIN, None));
                }
            }
            ui.data_mut(|x| x.insert_temp(id, d));
            if go.is_some() {
                picked_times = go;
                ui.close();
            }
        });
    picked_times
}

/// While older history loads for a date: how far it is, and a way out.
pub fn progress(ui: &mut Ui, chart: &mut Chart, t: &Theme, pane: Rect) {
    if chart.going.as_ref().is_none_or(|g| g.asked.is_none()) && (chart.going.is_some() || !chart.asks_for_range()) {
        return;
    }
    let text = match chart.history().first().map(|b| b.time) {
        Some(at) => {
            let z = jiff::Timestamp::from_millisecond(at).unwrap_or_default();
            let at = crate::i18n::date(&z.to_zoned(chart.date_zone()), "%b %Y");
            trf!("Loading history · {at}")
        }
        None => tr("Loading…").to_string(),
    };
    let galley = ui.painter().layout_no_wrap(text, theme::regular(12.5), t.text2);
    let size = vec2(galley.size().x + 12.0 + 32.0 + 12.0, 42.0);
    // (Over the replay's controls.)
    let above = if chart.replay.is_some() && !chart.replay_ui.hidden {
        50.0
    } else {
        0.0
    };
    let bar = Rect::from_center_size(pos2(pane.center().x, pane.bottom() - size.y / 2.0 - 12.0 - above), size);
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
    p.galley(
        Align2::LEFT_CENTER
            .anchor_size(bar.left_center() + vec2(12.0, 0.0), galley.size())
            .min,
        galley,
        t.text2,
    );
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("going")
            .max_rect(bar.shrink(5.0))
            .layout(Layout::right_to_left(Align::Center)),
    );
    // (The chart under it takes no click.)
    ui.interact(bar, Id::new(("going-bar", chart.id)), Sense::click());
    if w::tool_button(&mut inner, t, ph::X, tr("Stop"), false, 32.0).clicked() {
        if chart.going.is_none() {
            return chart.stop_loading_range();
        }
        let kept = chart.going.take().is_some_and(|g| g.keep);
        if kept && chart.bars.is_empty() && chart.replay_ui.sync != Some(true) {
            chart.exit_replay();
        }
    }
}

/// The calendar button beside the date ranges.
pub fn button(ui: &mut Ui, chart: &mut Chart, t: &Theme, open: bool) {
    let r = w::tool_button(ui, t, ph::CALENDAR_BLANK, "", false, 28.0);
    if open {
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&r));
    }
    picker(&r, chart, t, false);
    if !egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&r)) {
        r.tip(tr("Go to date"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentern_core::Bar;
    use opentern_data::Event;

    const DAY: i64 = 86_400_000;

    fn bars(from: i64, n: i64, each: i64) -> Vec<Bar> {
        let bar = |i| Bar {
            time: from + i * each,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.0,
            quote_volume: None,
            volume: 1.0,
        };
        (0..n).map(bar).collect()
    }

    fn chart(tf: &str, bars: Vec<Bar>, complete: bool) -> Chart {
        let sym = opentern_core::starter_watchlist().remove(0);
        let mut c = Chart::new(1, sym, Timeframe::parse(tf).unwrap());
        c.apply(Event::Bars {
            chart: 1,
            bars,
            complete,
        });
        c.status = super::super::Status::Live;
        c
    }

    #[test]
    fn typed_dates_and_times() {
        let d = |y, m, d| Some(Date::new(y, m, d).unwrap());
        assert_eq!(parse_date(" 2026-12-25 "), d(2026, 12, 25));
        assert_eq!(parse_date("2026/3/5"), d(2026, 3, 5));
        assert_eq!(
            (parse_date("2026-03"), parse_date("2019")),
            (d(2026, 3, 1), d(2019, 1, 1))
        );
        for bad in ["", "26-1-1", "2026-13-01", "2026-02-30", "soon", "2026-1-1-1"] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
        assert_eq!(parse_clock("9:30"), Time::new(9, 30, 0, 0).ok());
        assert_eq!((parse_clock(""), parse_clock("25:00")), (Some(Time::midnight()), None));
    }

    /// Older pages are asked for one at a time until the date is there.
    #[test]
    fn it_loads_until_the_date_is_there() {
        let t0 = 20_000 * DAY;
        let mut c = chart("1D", bars(t0, 200, DAY), false);
        c.go_to(t0 - 150 * DAY, None);
        assert_eq!(c.going_step(), Step::More);
        assert_eq!(c.going_step(), Step::Wait, "one page at a time");
        c.apply(Event::Bars {
            chart: 1,
            bars: bars(t0 - 100 * DAY, 300, DAY),
            complete: false,
        });
        assert_eq!(c.going_step(), Step::More);
        c.apply(Event::Bars {
            chart: 1,
            bars: bars(t0 - 200 * DAY, 400, DAY),
            complete: false,
        });
        assert_eq!(c.going_step(), Step::There);
        c.arrive();
        c.view.bar_w = 10.0;
        c.land(600.0);
        // Bar 50 in the middle of the 60 that fit.
        assert!((c.view.right - 80.5).abs() < 1e-6, "{}", c.view.right);
        assert!(c.going.is_none());

        // A range fills the chart; a date near the end stays with the newest.
        c.go_to(t0, Some(t0 + 95 * DAY + DAY - 1));
        c.arrive();
        c.land(600.0);
        assert!((600.0 / c.view.bar_w - 100.0).abs() < 0.1);
        assert!((c.view.right - 298.0).abs() < 0.1, "{}", c.view.right);
        c.go_to(t0 + 199 * DAY, None);
        c.arrive();
        c.land(600.0);
        assert_eq!(c.view.right, c.latest_right());
    }

    #[test]
    fn it_says_when_it_cant_get_there() {
        let t0 = 20_000 * DAY;
        let mut c = chart("1D", bars(t0, 200, DAY), true);
        c.go_to(t0 - DAY, None);
        assert!(matches!(c.going_step(), Step::Short(_)));
        c.go_to(i64::MIN, None);
        assert_eq!(c.going_step(), Step::There, "the oldest is what was asked for");
        // Ten years of minutes: said at once.
        let mut c = chart("1m", bars(t0, 200, 60_000), false);
        c.go_to(t0 - 3650 * DAY, None);
        assert!(matches!(c.going_step(), Step::Stay(_)));
        // The service is away.
        c.go_to(t0 - DAY, None);
        assert_eq!(c.going_step(), Step::More);
        c.status = super::super::Status::Offline("No connection".into());
        assert_eq!(c.going_step(), Step::Stay("No connection".into()));
        // Another symbol: it isn't going anywhere.
        let (s, tf) = (c.symbol.clone(), c.tf);
        c.reset_series(s, tf);
        assert!(c.going.is_none());
    }

    /// Issue #169: a date that can't be reached leaves the chart where it
    /// was, and starts no replay at the wrong bar.
    #[test]
    fn a_date_out_of_reach_leaves_the_chart_alone() {
        let mut d = crate::drive::Driver::new("goto-stay");
        let t0 = 20_000 * DAY;
        for replay in [false, true] {
            let mut c = chart("1m", bars(t0, 200, 60_000), false);
            c.id = d.app.chart.id;
            c.view.right = 90.0;
            d.app.chart = c;
            let c = &mut d.app.chart;
            match replay {
                true => c.replay_to(t0 - 3650 * DAY),
                false => c.go_to(t0 - 3650 * DAY, None),
            }
            let notes = d.app.notes.list.len();
            d.app.poll_going();
            let c = &d.app.chart;
            assert!(c.going.is_none() && c.landing.is_none() && c.replay.is_none());
            assert_eq!((c.view.right, c.bars.len()), (90.0, 200));
            assert_eq!(d.app.notes.list.len(), notes + 1);
        }
    }

    /// A weekly bar holds its date; a day without a bar gives the next.
    #[test]
    fn a_date_finds_its_bar() {
        let t0 = 20_000 * DAY;
        let c = chart("1W", bars(t0, 10, 7 * DAY), true);
        assert_eq!((c.bar_from(t0 + 9 * DAY), c.bar_from(t0 - DAY)), (1, 0));
        let c = chart("1D", bars(t0, 10, 2 * DAY), true);
        assert_eq!((c.bar_from(t0 + 3 * DAY), c.bar_from(t0 + 4 * DAY)), (2, 2));
        assert_eq!(c.bar_from(i64::MAX), 9);
    }

    #[test]
    fn a_replay_starts_at_a_date_and_goes_both_ways() {
        let t0 = 20_000 * DAY;
        let mut c = chart("1D", bars(t0, 200, DAY), false);
        c.toggle_replay();
        c.replay_to(t0 + 50 * DAY);
        assert!(c.replaying());
        assert_eq!(c.bars.len(), 51);
        c.replay.as_mut().unwrap().speed = 4;
        c.replay_step();
        c.replay.as_mut().unwrap().playing = true;
        assert!(c.replay_back() && c.replay_back());
        assert_eq!(c.bars.len(), 50);
        assert!(!c.replay.as_ref().unwrap().playing);
        // Later than the newest: the bar before it, so one is left.
        c.replay_to(t0 + 900 * DAY);
        assert_eq!(c.replay.as_ref().unwrap().left(), 1);
        // Further back than what's loaded: it loads, then starts over there.
        c.replay_to(i64::MIN);
        assert!(!c.replaying() && c.bars.len() == 200);
        assert_eq!(c.going_step(), Step::More);
        c.apply(Event::Bars {
            chart: 1,
            bars: bars(t0 - 50 * DAY, 250, DAY),
            complete: true,
        });
        assert_eq!(c.going_step(), Step::There);
        c.arrive();
        let r = c.replay.as_ref().unwrap();
        assert_eq!((c.bars.len(), r.speed, r.left()), (1, 4, 249));
        assert!(!c.replay_back(), "the first bar stays");
        c.exit_replay();
        assert_eq!(c.bars.len(), 250);
    }

    /// By hand: the shortcut opens the calendar, a day goes there, and the
    /// replay's keys are its own only while it runs.
    #[test]
    fn the_calendar_and_the_replay_keys_work() {
        use egui::{Key, Modifiers};
        let mut d = crate::drive::Driver::new("go-to-date");
        d.app.set_interval(Timeframe::parse("1D").unwrap());
        d.wait(|a| a.chart.bars.len() > 300 && a.chart.status == super::super::Status::Live);
        let settle = |d: &mut crate::drive::Driver| (0..40).for_each(|_| d.frame(vec![]));
        settle(&mut d);
        d.key(Key::G, Modifiers::ALT);
        settle(&mut d);
        assert!(d.text_rect("Oldest").is_some());
        // The year before, its 15th.
        let back = d.text_rect(ph::CARET_DOUBLE_LEFT).unwrap().center();
        d.click(back);
        settle(&mut d);
        let day = d
            .text_rects("15")
            .into_iter()
            .max_by(|a, b| a.height().total_cmp(&b.height()));
        let today = jiff::Zoned::now().with_time_zone(TimeZone::UTC).date();
        let want = today.checked_sub(1.year()).unwrap();
        let want = Date::new(want.year(), want.month(), 15).unwrap();
        d.click(day.unwrap().center());
        settle(&mut d);
        assert!(d.text_rect("Oldest").is_none(), "the calendar is away");
        let c = &d.app.chart;
        let shown = f64::from(d.app.chart_ui.main_rect.width() / c.view.bar_w);
        let mid = c.bars[(c.view.right - shown / 2.0) as usize].time;
        let want = ms(want, Time::midnight(), &TimeZone::UTC).unwrap();
        assert!((mid - want).abs() <= 3 * DAY, "{} days off", (mid - want) / DAY);

        // Without a replay the arrows pan; with one they step it.
        let right = d.app.chart.view.right;
        d.key(Key::ArrowLeft, Modifiers::SHIFT);
        assert_eq!(d.app.chart.view.right, right - 1.0);
        d.app.chart.replay_to(want);
        let n = d.app.chart.bars.len();
        d.key(Key::ArrowRight, Modifiers::SHIFT);
        assert_eq!(d.app.chart.bars.len(), n + 1);
        d.key(Key::ArrowLeft, Modifiers::SHIFT);
        d.key(Key::ArrowLeft, Modifiers::SHIFT);
        assert_eq!(d.app.chart.bars.len(), n - 1);
        d.key(Key::ArrowDown, Modifiers::SHIFT);
        assert!(d.app.chart.replay.as_ref().unwrap().playing);
        assert_eq!(d.app.panics, 0);
    }
}
