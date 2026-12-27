//! Trading sessions (issue #69): the Calendar's Sessions view, a 24-hour
//! clock of the forex sessions with each session and followed market
//! below it (hours, a countdown, how far through it is), and the chips
//! beside the bottom bar's clock that open it.
//!
//! The forex sessions are `opentern_series::builtins::FX_SESSIONS` (their
//! colours shade the chart in the Forex Sessions built-in); the markets are
//! the ones the Calendar follows, with their holidays, early closes and
//! lunch breaks from `opentern_core::calendar`.

use crate::app::App;
use crate::i18n::{tr, trf};
use crate::motion::with_alpha;
use crate::side::CalMarket;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use egui::{Color32, Pos2, Sense, Stroke, Ui, pos2, vec2};
use jiff::Timestamp;
use jiff::civil::{Date, Time, Weekday};
use jiff::tz::TimeZone;
use opentern_core::bartime;
use opentern_core::calendar::{self, Market, State};
use opentern_series::builtins::{FX_SESSIONS, FxSession};
use std::f32::consts::{FRAC_PI_2, TAU};

/// Settings key: the chips beside the bottom bar's clock ("1" when on).
const BAR_KEY: &str = "session_chips";

/// Settings key: the forex sessions ticked in the Calendar's picker (all
/// three until picked).
const FX_KEY: &str = "calendar_fx";

/// The id of the built-in that shades the forex sessions on the chart.
const SHADING: &str = "fx_sessions";

/// A session or market, worked out for one minute.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    /// English, translated where drawn.
    pub name: &'static str,
    /// On a chip.
    pub short: &'static str,
    /// A market's exchanges ("NYSE · NASDAQ").
    pub note: &'static str,
    pub flag: &'static str,
    /// A forex session, not a market.
    pub fx: bool,
    /// Its ring on the clock, its flag's ring and its countdown.
    pub color: Color32,
    pub open: bool,
    /// The session under way, or the next one: its open and close (ms).
    pub hours: Option<(i64, i64)>,
    /// When it next changes (ms): its close while open, else when it opens
    /// (the end of a lunch break, too).
    pub next: Option<i64>,
    /// Closed today for this holiday.
    pub holiday: Option<&'static str>,
}

/// The rows, worked out once a minute and again when the markets
/// followed change.
#[derive(Default)]
pub(crate) struct Cache {
    at: Option<(i64, Vec<&'static str>)>,
    rows: Vec<Row>,
    /// The chips beside the clock (settings key `session_chips`; read on
    /// first use).
    pub(crate) bar: Option<bool>,
    /// The forex sessions picked (settings key `calendar_fx`; read on
    /// first use).
    fx: Option<Vec<String>>,
}

/// A market's colour on the clock: apart from the forex sessions' pink,
/// blue and orange, and from each other's where they trade at once.
fn market_color(key: &str) -> u32 {
    match key {
        "us" => 0x26A69A,
        "india" => 0x66BB6A,
        "london" => 0x5C6BC0,
        "frankfurt" => 0xFFCA28,
        "paris" => 0xAB47BC,
        "zurich" => 0xEF5350,
        "tokyo" => 0x26C6DA,
        "hongkong" => 0x8D6E63,
        "shanghai" => 0xD4E157,
        "seoul" => 0x7E57C2,
        "taipei" => 0xFF7043,
        "singapore" => 0x78909C,
        "sydney" => 0xBA68C8,
        "toronto" => 0xE57373,
        "saopaulo" => 0x9CCC65,
        _ => 0x90A4AE,
    }
}

fn rgb(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn ms_of(d: Date, t: Time, tz: &TimeZone) -> Option<i64> {
    d.to_datetime(t)
        .to_zoned(tz.clone())
        .ok()
        .map(|z| z.timestamp().as_millisecond())
}

/// A forex session under way at `now`, or the next one: Monday to Friday
/// in its own city's time.
pub(crate) fn fx_window(s: &FxSession, now: i64) -> Option<(i64, i64)> {
    let tz = TimeZone::get(s.tz).ok()?;
    let open = Time::new(s.open.0, s.open.1, 0, 0).ok()?;
    let close = Time::new(s.close.0, s.close.1, 0, 0).ok()?;
    let mut d = Timestamp::from_millisecond(now)
        .ok()?
        .to_zoned(tz.clone())
        .date()
        .yesterday()
        .ok()?;
    for _ in 0..10 {
        if !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) {
            let o = ms_of(d, open, &tz)?;
            let end_day = if close <= open { d.tomorrow().ok()? } else { d };
            let c = ms_of(end_day, close, &tz)?;
            if c > now {
                return Some((o, c));
            }
        }
        d = d.tomorrow().ok()?;
    }
    None
}

/// A market's session under way at `now`, or the next one, from its
/// calendar (holidays, early closes, lunch breaks): (open now, the
/// session's open and close, when it next changes).
pub(crate) fn market_window(m: Market, now: i64) -> Option<(bool, (i64, i64), i64)> {
    let tz = m.tz();
    let day = |ms: i64| {
        Timestamp::from_millisecond(ms)
            .ok()
            .map(|t| t.to_zoned(tz.clone()).date())
    };
    if m.opens_evening() {
        // The trading day under way or the next one, and its break if it
        // has one (the grains' morning).
        let window = |t: i64| {
            let w = calendar::windows_on(m, bartime::date_of(bartime::forex_day(t)));
            let end = w.iter().find(|(o, c)| (*o..*c).contains(&t))?.1;
            Some(((w.first()?.0, w.last()?.1), end))
        };
        return match calendar::state(m, now) {
            State::Open => window(now).map(|(hours, end)| (true, hours, end)),
            State::Closed(at) => window(at?).and_then(|(hours, _)| Some((false, hours, at?))),
        };
    }
    match calendar::state(m, now) {
        State::Open => {
            let (o, c) = calendar::session_times(m, day(now)?)?;
            Some((true, (o, c), c))
        }
        State::Closed(Some(at)) => {
            let (o, c) = calendar::session_times(m, day(at)?)?;
            Some((false, (o, c), at))
        }
        State::Closed(None) => None,
    }
}

/// Every row: the forex sessions picked, then the markets.
pub(crate) fn rows(fx: &[&'static FxSession], markets: &[&'static CalMarket], now: i64) -> Vec<Row> {
    let mut v = Vec::new();
    for s in fx {
        let w = fx_window(s, now);
        v.push(Row {
            name: s.name,
            short: if s.name == "New York" { "NY" } else { s.name },
            note: "",
            flag: s.flag,
            fx: true,
            color: rgb(s.color),
            open: w.is_some_and(|(o, _)| o <= now),
            hours: w,
            next: w.map(|(o, c)| if o <= now { c } else { o }),
            holiday: None,
        });
    }
    for m in markets {
        let w = market_window(m.market, now);
        let today = Timestamp::from_millisecond(now)
            .ok()
            .map(|t| t.to_zoned(m.market.tz()).date());
        let open = w.is_some_and(|w| w.0);
        v.push(Row {
            name: m.name,
            short: m.short,
            note: m.note,
            flag: m.flag,
            fx: false,
            color: rgb(market_color(m.key)),
            open,
            hours: w.map(|w| w.1),
            next: w.map(|w| w.2),
            holiday: if open {
                None
            } else {
                today.and_then(|d| calendar::holiday(m.market, d))
            },
        });
    }
    v
}

/// How long, in whole minutes rounded up, as the Calendar's countdowns
/// read: "37 min", "9 h 37 min", "2 d 4 h".
fn span(ms: i64) -> String {
    let m = (ms.max(0) + 59_999) / 60_000;
    let (d, h, mm) = (m / 1440, m % 1440 / 60, m % 60);
    if d > 0 {
        trf!("{d} d {h} h")
    } else if h > 0 {
        trf!("{h} h {mm} min")
    } else {
        trf!("{mm} min")
    }
}

/// A row's hours in the chart's time zone ("14:30–21:00"), the day first
/// when it isn't today ("Mon 14:30–21:00").
fn hours_label(hours: (i64, i64), tz: &TimeZone, now: i64) -> String {
    let z = |ms: i64| Timestamp::from_millisecond(ms).ok().map(|t| t.to_zoned(tz.clone()));
    let (Some(a), Some(b), Some(n)) = (z(hours.0), z(hours.1), z(now)) else {
        return String::new();
    };
    let range = format!("{}–{}", a.strftime("%H:%M"), b.strftime("%H:%M"));
    if a.date() == n.date() || (a.timestamp().as_millisecond() <= now) {
        range
    } else {
        format!("{} {range}", tr(&a.strftime("%a").to_string()))
    }
}

impl App {
    /// The rows for this minute.
    pub(crate) fn session_rows(&mut self) -> Vec<Row> {
        let now = Timestamp::now().as_millisecond();
        let picked = self.cal_picked();
        let fx = self.fx_picked();
        let keys: Vec<&'static str> = fx.iter().map(|s| s.key).chain(picked.iter().map(|m| m.key)).collect();
        let minute = now / 60_000;
        let c = &mut self.side.sessions;
        if c.at.as_ref() != Some(&(minute, keys.clone())) {
            c.rows = rows(&fx, &picked, now);
            c.at = Some((minute, keys));
        }
        c.rows.clone()
    }

    /// The forex sessions ticked in the Calendar's picker.
    pub(crate) fn fx_picked(&mut self) -> Vec<&'static FxSession> {
        let c = &mut self.side.sessions;
        if c.fx.is_none() {
            let saved: Option<Vec<String>> = self.store.value(FX_KEY).and_then(|s| serde_json::from_str(&s).ok());
            c.fx = Some(saved.unwrap_or_else(|| FX_SESSIONS.iter().map(|s| s.key.to_string()).collect()));
        }
        let keys = c.fx.as_deref().unwrap_or_default();
        FX_SESSIONS.iter().filter(|s| keys.iter().any(|k| k == s.key)).collect()
    }

    pub(crate) fn fx_toggle(&mut self, key: &str) {
        let _ = self.fx_picked();
        let list = self.side.sessions.fx.get_or_insert_with(Vec::new);
        match list.iter().position(|k| k == key) {
            Some(i) => {
                list.remove(i);
            }
            None => list.push(key.to_string()),
        }
        let json = serde_json::to_string(list).unwrap_or_default();
        self.save_value(FX_KEY, &json);
    }

    pub(crate) fn sessions_in_bar(&mut self) -> bool {
        if self.side.sessions.bar.is_none() {
            let on = self.store.value(BAR_KEY).is_some_and(|v| v == "1");
            self.side.sessions.bar = Some(on);
        }
        self.side.sessions.bar == Some(true)
    }

    fn set_sessions_in_bar(&mut self, on: bool) {
        self.side.sessions.bar = Some(on);
        self.save_value(BAR_KEY, if on { "1" } else { "0" });
    }

    /// The Calendar's Sessions view.
    pub(crate) fn calendar_sessions(&mut self, ui: &mut Ui, t: &Theme) {
        let rows = self.session_rows();
        let tz = self.chart.tz.clone();
        let now = Timestamp::now();
        let now_ms = now.as_millisecond();
        // Countdowns move on the minute.
        let secs = 60 - (now.to_zoned(tz.clone()).second() as u64).min(59);
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(secs));
        let fx: Vec<&Row> = rows.iter().filter(|r| r.fx).collect();
        let markets: Vec<&Row> = rows.iter().filter(|r| !r.fx).collect();
        dial(ui, t, &rows, &tz, now_ms);
        ui.add_space(12.0);
        let heading = |ui: &mut Ui, text: &str, first: bool| {
            ui.add_space(if first { 0.0 } else { 8.0 });
            ui.label(egui::RichText::new(text).font(theme::medium(12.0)).color(t.text3));
            ui.add_space(2.0);
        };
        let both = !fx.is_empty() && !markets.is_empty();
        if both {
            heading(ui, tr("Forex"), true);
        }
        for r in &fx {
            session_row(ui, t, &self.logos, r, &tz, now_ms);
        }
        // Two sessions at once: the busiest hours.
        let open: Vec<&str> = fx.iter().filter(|r| r.open).map(|r| tr(r.name)).collect();
        if let [a, b, ..] = open.as_slice() {
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(trf!("{a} and {b} overlap"))
                    .font(theme::regular(12.0))
                    .color(t.text2),
            )
            .tip(tr("Usually the busiest hours of the day"));
        }
        if both {
            heading(ui, tr("Markets"), false);
        }
        for r in &markets {
            session_row(ui, t, &self.logos, r, &tz, now_ms);
        }
        crate::widgets::form_rule(ui, t);
        ui.add_space(4.0);
        let mut bar = self.sessions_in_bar();
        if crate::widgets::checkbox(ui, &mut bar, tr("Show in the status bar")).changed() {
            self.set_sessions_in_bar(bar);
        }
        ui.add_space(4.0);
        let shaded: Vec<u64> = self
            .chart
            .studies
            .iter()
            .filter(|s| s.meta().id == SHADING)
            .map(|s| s.uid)
            .collect();
        let mut on = !shaded.is_empty();
        if crate::widgets::checkbox(ui, &mut on, tr("Shade forex sessions on the chart"))
            .tip(tr(
                "Colours each session's hours behind the candles, on intraday intervals",
            ))
            .changed()
        {
            if on {
                if let Some(m) = opentern_series::builtins::by_id(SHADING) {
                    self.add_study(m);
                }
            } else {
                for uid in shaded {
                    self.chart.remove_study(uid);
                }
            }
        }
    }

    /// The chips beside the bottom bar's clock, in its right-to-left row:
    /// the sessions open now (as many as fit, leaving `keep` for the rest
    /// of the bar), else the next to open. A click opens the Calendar's
    /// Sessions view.
    pub(crate) fn session_chips(&mut self, ui: &mut Ui, t: &Theme, keep: f32) {
        let rows = self.session_rows();
        let now = Timestamp::now().as_millisecond();
        let mut open: Vec<&Row> = Vec::new();
        for r in rows.iter().filter(|r| r.open) {
            // London's forex session and its exchange: one chip.
            if !open.iter().any(|o| o.short == r.short) {
                open.push(r);
            }
        }
        let chips: Vec<(&Row, String)> = if open.is_empty() {
            rows.iter()
                .filter(|r| r.next.is_some())
                .min_by_key(|r| r.next)
                .map(|r| (r, trf!("in {}", span(r.next.unwrap_or(now) - now))))
                .into_iter()
                .collect()
        } else {
            open.into_iter()
                .map(|r| (r, span(r.next.unwrap_or(now) - now)))
                .collect()
        };
        let tz = self.chart.tz.clone();
        let mut clicked = false;
        ui.add_space(4.0);
        // Right to left: the last one first.
        for (r, when) in chips.iter().rev() {
            // Looks like the clock and the scale buttons beside it: plain
            // text, with their wash under the pointer.
            let name = tr(r.short);
            let p = ui.painter();
            let (nf, wf) = (theme::medium(12.5), theme::regular(12.5));
            let nw = p.layout_no_wrap(name.to_string(), nf.clone(), t.text).size().x;
            let ww = p.layout_no_wrap(when.clone(), wf.clone(), t.text2).size().x;
            let w = 8.0 + 13.0 + 6.0 + nw + 6.0 + ww + 8.0;
            if ui.available_width() - w < keep {
                break;
            }
            let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
            let p = ui.painter();
            let hover = crate::motion::hover(&resp);
            p.rect_filled(rect.shrink2(vec2(2.0, 0.0)), 6, with_alpha(t.hover_wash(), hover));
            let fc = pos2(rect.left() + 8.0 + 6.5, rect.center().y);
            self.logos.paint_flag(p, t, r.flag, fc, 6.5);
            let x = fc.x + 6.5 + 6.0;
            p.text(
                pos2(x, rect.center().y),
                egui::Align2::LEFT_CENTER,
                name,
                nf,
                crate::motion::lerp_color(t.text2, t.text, hover),
            );
            p.text(
                pos2(x + nw + 6.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                when,
                wf,
                t.text3,
            );
            let tip = match r.hours {
                Some(h) => crate::tip::row(tr(r.name), &hours_label(h, &tz, now)),
                None => tr(r.name).to_string(),
            };
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(tip).clicked() {
                clicked = true;
            }
        }
        if clicked {
            self.layout.widget = Some(crate::shell::Widget::Calendar);
            self.side.cal_tab = crate::side::CalTab::Sessions;
        }
    }
}

/// The 24-hour clock: midnight at the top, a ring per session or market
/// picked (bright while it's open), and a hand at the time now, in the
/// chart's time zone.
/// The innermost ring's radius at most: the time in the middle needs this.
const INNER: f32 = 40.0;

fn dial(ui: &mut Ui, t: &Theme, rings: &[Row], tz: &TimeZone, now: i64) {
    // The hours sit outside the ticks, so the time in the middle has room.
    let size = (ui.available_width() - 40.0).min(156.0);
    let (outer, _) = ui.allocate_exact_size(vec2(ui.available_width(), size + 26.0), Sense::hover());
    let c = outer.center();
    let r = size / 2.0 - 2.0;
    let p = ui.painter();
    let angle = |minute: f32| minute / 1440.0 * TAU - FRAC_PI_2;
    let at = |a: f32, rad: f32| c + vec2(a.cos(), a.sin()) * rad;
    let minute_of = |ms: i64| -> f32 {
        Timestamp::from_millisecond(ms)
            .map(|x| {
                let z = x.to_zoned(tz.clone());
                z.hour() as f32 * 60.0 + z.minute() as f32 + z.second() as f32 / 60.0
            })
            .unwrap_or(0.0)
    };
    // Hour ticks; every sixth longer, with its hour beside it.
    for h in 0..24 {
        let a = angle(h as f32 * 60.0);
        let major = h % 6 == 0;
        let len = if major { 6.0 } else { 3.0 };
        p.line_segment(
            [at(a, r - len), at(a, r)],
            Stroke::new(1.0, if major { t.text2 } else { with_alpha(t.text3, 0.7) }),
        );
        if major {
            p.text(
                at(a, r + 11.0),
                egui::Align2::CENTER_CENTER,
                format!("{h:02}"),
                theme::regular(10.0),
                t.text3,
            );
        }
    }
    // A ring per session, closer together (and thinner) the more there
    // are, so the innermost stays clear of the time in the middle.
    let gap = match rings.len() {
        0 | 1 => 8.5,
        n => ((r - 11.0 - INNER) / (n - 1) as f32).min(8.5),
    };
    let width = (gap * 0.6).clamp(2.0, 5.0);
    for (k, s) in rings.iter().enumerate() {
        let rad = r - 11.0 - k as f32 * gap;
        p.circle_stroke(c, rad, Stroke::new(width, with_alpha(t.text3, 0.14)));
        let Some((o, cl)) = s.hours else {
            continue;
        };
        let col = s.color;
        let a0 = minute_of(o);
        let a1 = a0 + ((cl - o) as f32 / 60_000.0);
        let steps = ((a1 - a0) / 6.0).ceil().max(4.0) as usize;
        let pts: Vec<Pos2> = (0..=steps)
            .map(|i| at(angle(a0 + (a1 - a0) * i as f32 / steps as f32), rad))
            .collect();
        let tone = if s.open { col } else { with_alpha(col, 0.38) };
        p.add(egui::Shape::line(pts, Stroke::new(width, tone)));
    }
    // The hand, from inside the rings to the edge.
    let a = angle(minute_of(now));
    let inside = (r - 11.0 - rings.len().saturating_sub(1) as f32 * gap - 6.0).min(r - 34.0);
    p.line_segment([at(a, inside), at(a, r + 1.0)], Stroke::new(1.5, t.text));
    p.circle_filled(at(a, inside), 2.5, t.text);
    let z = Timestamp::from_millisecond(now).map(|x| x.to_zoned(tz.clone()));
    if let Ok(z) = z {
        p.text(
            c - vec2(0.0, 5.0),
            egui::Align2::CENTER_CENTER,
            z.strftime("%H:%M").to_string(),
            theme::semibold(20.0),
            t.text,
        );
        p.text(
            c + vec2(0.0, 13.0),
            egui::Align2::CENTER_CENTER,
            crate::timezones::offset_label(tz),
            theme::regular(10.5),
            t.text3,
        );
    }
}

/// One session or market: its flag (ringed in a forex session's colour),
/// name and hours, and on the right the time left (with how far through it
/// is) or until it opens.
fn session_row(ui: &mut Ui, t: &Theme, logos: &crate::logos::Logos, r: &Row, tz: &TimeZone, now: i64) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
    let p = ui.painter();
    let cy = rect.center().y;
    let fc = pos2(rect.left() + 9.0, cy);
    logos.paint_flag(p, t, r.flag, fc, 7.0);
    let col = r.color;
    p.circle_stroke(
        fc,
        9.5,
        Stroke::new(1.5, if r.open { col } else { with_alpha(col, 0.4) }),
    );
    let x = rect.left() + 28.0;
    let tone = if r.open { r.color } else { t.text3 };
    // Right: time left and a bar, or when it opens.
    let status = match (r.open, r.next) {
        (true, Some(n)) => trf!("{} left", span(n - now)),
        (false, Some(n)) => trf!("in {}", span(n - now)),
        _ => tr("Closed").to_string(),
    };
    let sf = if r.open {
        theme::semibold(11.5)
    } else {
        theme::regular(11.5)
    };
    let right = rect.right() - 4.0;
    let sw = p
        .text(
            pos2(right, rect.top() + 5.0),
            egui::Align2::RIGHT_TOP,
            &status,
            sf,
            tone,
        )
        .width();
    let mut text_right = right - sw - 10.0;
    if r.open
        && let Some((o, c)) = r.hours
    {
        let bw = 64.0f32.max(sw);
        let done = ((now - o) as f32 / (c - o).max(1) as f32).clamp(0.0, 1.0);
        let track = egui::Rect::from_min_size(pos2(right - bw, rect.bottom() - 10.0), vec2(bw, 3.0));
        p.rect_filled(track, 2, with_alpha(t.text3, 0.22));
        p.rect_filled(egui::Rect::from_min_size(track.min, vec2(bw * done, 3.0)), 2, tone);
        text_right = text_right.min(track.left() - 10.0);
    }
    let max_w = (text_right - x).max(20.0);
    let name = tr(r.name);
    let nf = theme::medium(13.0);
    let shown = crate::format::elide_to(p, name, &nf, max_w);
    p.text(pos2(x, rect.top() + 4.0), egui::Align2::LEFT_TOP, &shown, nf, t.text);
    let mut sub = r.hours.map(|h| hours_label(h, tz, now)).unwrap_or_default();
    if let Some(h) = r.holiday {
        sub = format!("{} · {sub}", tr(h));
    } else if !r.note.is_empty() {
        sub = format!("{sub} · {}", r.note);
    }
    let f = theme::regular(11.5);
    p.text(
        pos2(x, rect.bottom() - 5.0),
        egui::Align2::LEFT_BOTTOM,
        crate::format::elide_to(p, &sub, &f, max_w),
        f,
        t.text3,
    );
    if shown != name {
        resp.tip(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    fn ms(y: i16, m: i8, d: i8, h: i8, mi: i8, tz: &str) -> i64 {
        date(y, m, d)
            .at(h, mi, 0, 0)
            .to_zoned(TimeZone::get(tz).unwrap())
            .unwrap()
            .timestamp()
            .as_millisecond()
    }

    fn fx(name: &str) -> &'static FxSession {
        FX_SESSIONS.iter().find(|s| s.name == name).unwrap()
    }

    /// London's session is 08:00–17:00 London time: 08:00 UTC in winter,
    /// 07:00 UTC in summer.
    #[test]
    fn forex_sessions_follow_daylight_saving() {
        let winter = ms(2026, 12, 9, 10, 0, "UTC");
        assert_eq!(
            fx_window(fx("London"), winter),
            Some((ms(2026, 12, 9, 8, 0, "UTC"), ms(2026, 12, 9, 17, 0, "UTC")))
        );
        let summer = ms(2026, 7, 8, 10, 0, "UTC");
        assert_eq!(
            fx_window(fx("London"), summer),
            Some((ms(2026, 7, 8, 7, 0, "UTC"), ms(2026, 7, 8, 16, 0, "UTC")))
        );
        // New York's is 13:00–22:00 UTC in winter.
        assert_eq!(
            fx_window(fx("New York"), winter),
            Some((ms(2026, 12, 9, 13, 0, "UTC"), ms(2026, 12, 9, 22, 0, "UTC")))
        );
    }

    /// After Friday's close the next session is Monday's; Sydney opens
    /// first (Sunday evening in Europe).
    #[test]
    fn the_weekend_skips_to_monday() {
        let friday_night = ms(2026, 12, 11, 23, 0, "UTC");
        for s in &FX_SESSIONS {
            let (o, _) = fx_window(s, friday_night).unwrap();
            let z = Timestamp::from_millisecond(o)
                .unwrap()
                .to_zoned(TimeZone::get(s.tz).unwrap());
            assert_eq!(z.weekday(), Weekday::Monday, "{}", s.name);
        }
        assert_eq!(
            fx_window(fx("Tokyo"), friday_night).unwrap().0,
            ms(2026, 12, 14, 0, 0, "UTC")
        );
        // Sydney opens the week: 07:00 Monday there, Sunday 20:00 UTC in
        // its summer.
        let sydney = fx_window(fx("Sydney"), friday_night).unwrap().0;
        assert_eq!(sydney, ms(2026, 12, 13, 20, 0, "UTC"));
        assert!(
            FX_SESSIONS
                .iter()
                .all(|s| fx_window(s, friday_night).unwrap().0 >= sydney)
        );
    }

    /// Markets come from their calendar: open with time left, closed for a
    /// holiday until the next session, and a lunch break's end.
    #[test]
    fn markets_use_their_calendar() {
        // Wednesday 9 Dec 2026, 11:00 New York: open until 16:00.
        let now = ms(2026, 12, 9, 11, 0, "America/New_York");
        let (open, (o, c), next) = market_window(Market::Us, now).unwrap();
        assert!(open);
        assert_eq!(o, ms(2026, 12, 9, 9, 30, "America/New_York"));
        assert_eq!((c, next), (ms(2026, 12, 9, 16, 0, "America/New_York"), c));
        // Christmas Day is a Friday: closed until Monday the 28th.
        let xmas = ms(2026, 12, 25, 11, 0, "America/New_York");
        let (open, _, next) = market_window(Market::Us, xmas).unwrap();
        assert!(!open);
        assert_eq!(next, ms(2026, 12, 28, 9, 30, "America/New_York"));
        // Tokyo's lunch: back at 12:30.
        let lunch = ms(2026, 12, 9, 12, 0, "Asia/Tokyo");
        let (open, (o, _), next) = market_window(Market::Exchange(calendar::Venue::Tokyo), lunch).unwrap();
        assert!(!open);
        assert_eq!(o, ms(2026, 12, 9, 9, 0, "Asia/Tokyo"));
        assert_eq!(next, ms(2026, 12, 9, 12, 30, "Asia/Tokyo"));
        // Futures and pairs: a day from the evening before.
        let es = Market::of(&opentern_core::Symbol::bare("CME_MINI:ES1!"));
        let ny = |d: i8, h: i8| ms(2026, 12, d, h, 0, "America/New_York");
        assert_eq!(
            market_window(es, ny(9, 11)),
            Some((true, (ny(8, 18), ny(9, 17)), ny(9, 17)))
        );
        assert_eq!(
            market_window(es, ny(9, 17)),
            Some((false, (ny(9, 18), ny(10, 17)), ny(9, 18)))
        );
        assert_eq!(
            market_window(Market::Forex, ny(9, 11)),
            Some((true, (ny(8, 17), ny(9, 17)), ny(9, 17)))
        );
    }

    /// The Calendar's one picker ticks the forex sessions too: with them
    /// off, only the markets show (and ring the clock), and it's kept.
    #[test]
    fn forex_sessions_are_picked_with_the_markets() {
        let mut d = crate::drive::Driver::new("session-picks");
        d.app.layout.widget = Some(crate::shell::Widget::Calendar);
        d.frame(vec![]);
        d.frame(vec![]);
        let at = d
            .all_texts()
            .into_iter()
            .find(|(t, _)| t.starts_with("Forex · USA · India"))
            .expect("the picker names the forex sessions")
            .1
            .center();
        d.click(at);
        d.frame(vec![]);
        for name in ["Sydney", "Tokyo", "London", "New York"] {
            // The menu's, at the top (the rows sit below the clock).
            let r = d
                .text_rects(name)
                .into_iter()
                .min_by(|a, b| a.top().total_cmp(&b.top()))
                .unwrap();
            d.click(r.center());
            d.frame(vec![]);
        }
        let rows = d.app.session_rows();
        assert!(rows.iter().all(|r| !r.fx), "the forex sessions are gone");
        assert_eq!(rows.len(), 2, "US and India stay");
        assert_eq!(d.app.store.value(FX_KEY).as_deref(), Some("[]"));
        d.app.fx_toggle("fx-london");
        assert_eq!(d.app.fx_picked().iter().map(|s| s.name).collect::<Vec<_>>(), ["London"]);
    }

    #[test]
    fn spans_round_up_to_the_minute() {
        assert_eq!(span(37 * 60_000 - 5_000), "37 min");
        assert_eq!(span((9 * 60 + 37) * 60_000), "9 h 37 min");
        assert_eq!(span((2 * 1440 + 4 * 60) * 60_000), "2 d 4 h");
    }
}
