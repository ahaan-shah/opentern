//! What the chart draws for the screen-dependent built-ins (Volume Profile
//! Visible Range and Session, Visible Average Price, Seasonality) and the
//! volume-profile drawing tools. The numbers come from
//! `opentern_series::profile`.

use super::paint::{XMap, YMap, polyline, rect_mesh};
use super::style::c32;
use super::{Chart, StudyView};
use crate::format;
use crate::i18n::{nt, tr};
use crate::theme;
use egui::epaint::Mesh;
use egui::{Align2, Color32, Painter, Rect, Stroke, pos2};
use opentern_core::calendar::Market;
use opentern_core::{Bar, Timeframe};
use opentern_series::Rgba;
use opentern_series::builtins::charted::{VP_DOWN, VP_POC, VP_UP, VP_VA_DOWN, VP_VA_UP};
use opentern_series::builtins::colour_of;
use opentern_series::profile::{Profile, SeasonYear, inside, volume_profile};
use std::sync::Arc;

/// Smaller bars than the chart's, for its volume profiles (`App::lend_inner`).
pub struct Inner {
    /// What they're for: another symbol's or interval's are no use.
    pub symbol: String,
    pub chart_tf: Timeframe,
    pub tf: Timeframe,
    pub bars: Arc<Vec<Bar>>,
    /// Their times on the chart's clock: their trading day's on a daily or
    /// longer chart.
    pub keys: Vec<i64>,
}

/// Bars a range's profile may take, as on TradingView.
const RANGE_BARS: f64 = 5_000.0;
/// The most bars of one size to load, back from now.
const MOST: f64 = 20_000.0;

/// A size of smaller bars the chart's profiles need, and how many, back from
/// the newest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Need {
    pub tf: Timeframe,
    pub count: usize,
}

/// About how many bars of `ms` one of the chart's holds while trading.
fn per_bar(market: Market, chart: Timeframe, ms: i64) -> f64 {
    let (hours, week, month) = match market {
        Market::Crypto => (24.0, 7.0, 30.5),
        Market::Forex | Market::Futures(_) | Market::Other => (24.0, 5.0, 22.0),
        Market::Us => (6.5, 5.0, 21.0),
        Market::India => (6.25, 5.0, 21.0),
        Market::Exchange(_) => (8.5, 5.0, 21.0),
    };
    let day = (hours * 3_600_000.0 / ms as f64).max(1.0);
    let count = chart.count as f64;
    match chart.unit {
        opentern_core::Unit::Day => day * count,
        opentern_core::Unit::Week => day * week * count,
        opentern_core::Unit::Month => day * month * count,
        _ => chart.millis().unwrap_or(ms) as f64 / ms as f64,
    }
}

/// The smaller bars to build a profile of the chart's bars `a..=b` (of `n`)
/// from: TradingView's rule for a range (the smallest size with under 5,000
/// in it) or for sessions (by the chart's interval).
fn need(market: Market, chart: Timeframe, (a, b, n): (usize, usize, usize), session: bool) -> Option<Need> {
    let chart_ms = chart.millis().unwrap_or(30 * 86_400_000);
    let mins = chart_ms / 60_000;
    let least = match mins {
        _ if !session => 1,
        0..=15 => 1,
        16..=30 => 5,
        31..=60 => 10,
        61..=120 => 15,
        121..=240 => 30,
        _ => 60,
    };
    [1i64, 5, 10, 15, 30, 60, 240, 1440].into_iter().find_map(|m| {
        // 10 minutes are in the sessions' list only.
        if m < least || m >= mins || (m == 10 && !session) {
            return None;
        }
        let each = per_bar(market, chart, m * 60_000);
        let fits = session || (b + 1 - a) as f64 * each < RANGE_BARS;
        let count = (n - a) as f64 * each;
        let label = if m == 1440 { "1D".to_string() } else { m.to_string() };
        (fits && count <= MOST).then(|| Need {
            tf: Timeframe::parse(&label).expect("a timeframe"),
            count: count as usize + 50,
        })
    })
}

/// The smaller bars' times on the chart's clock. On a daily or longer
/// chart, an intraday bar counts on its trading day; daily bars already
/// stand at their day's 00:00 UTC and stay there (read on New York's clock,
/// that's the evening before: a weekly profile counted Monday in the week
/// before, issue #147).
pub(crate) fn inner_keys(
    market: Market,
    tz: &jiff::tz::TimeZone,
    chart: Timeframe,
    tf: Timeframe,
    bars: &[Bar],
) -> Vec<i64> {
    bars.iter()
        .map(|b| match chart.is_intraday() || !tf.is_intraday() {
            true => b.time,
            false => super::trading_day(market, tz, b.time),
        })
        .collect()
}

impl Chart {
    /// Whether a bar stands for a stretch of time (not a brick or a column).
    fn bars_are_time(&self) -> bool {
        self.raw.len() == self.bars.len() && self.raw.first().map(|b| b.time) == self.bars.first().map(|b| b.time)
    }

    /// The smaller bars its volume profiles need, `first..=last` on screen.
    pub(crate) fn inner_needs(&self, first: usize, last: usize) -> Vec<Need> {
        let n = self.bars.len();
        let last = last.min(n.saturating_sub(1));
        if n == 0 || first > last || !self.bars_are_time() {
            return Vec::new();
        }
        let market = Market::of(&self.symbol);
        let mut out: Vec<Need> = Vec::new();
        let mut add = |range: (usize, usize), session: bool| {
            if let Some(x) = need(market, self.tf, (range.0, range.1, n), session) {
                match out.iter_mut().find(|o| o.tf == x.tf) {
                    Some(o) => o.count = o.count.max(x.count),
                    None => out.push(x),
                }
            }
        };
        for s in self.studies.iter().filter(|s| s.pane == 0 && s.shown(self.tf)) {
            match s.meta().id {
                "vpvr" => add((first, last), false),
                "vpsv" => add((self.session_start(first), last), true),
                _ => {}
            }
        }
        for d in &self.drawings {
            if let Some(r) = super::draw::profile_range(d, &self.bars, self.tf) {
                add(r, false);
            }
        }
        out
    }

    /// The first bar of the session bar `i` is in.
    fn session_start(&self, i: usize) -> usize {
        (0..=i)
            .rev()
            .find(|k| self.sessions.get(*k).copied().unwrap_or(true))
            .unwrap_or(0)
    }

    /// The bars to build a volume profile of `a..=b` from: the smallest
    /// there are that reach back to `a`, or else the ones that reach furthest.
    pub(crate) fn profile_bars(&self, a: usize, b: usize) -> Vec<Bar> {
        let own = || self.bars.get(a..=b).map(<[Bar]>::to_vec).unwrap_or_default();
        let Some(from) = self.bars.get(a).map(|b| b.time) else {
            return Vec::new();
        };
        if !self.bars_are_time() {
            return own();
        }
        let start = |i: &&Inner| i.keys.first().copied().unwrap_or(i64::MAX);
        let mine = || {
            self.inner
                .iter()
                .filter(|i| i.symbol == self.symbol.id && i.chart_tf == self.tf)
        };
        let inner = mine()
            .filter(|i| start(i) <= from)
            .min_by_key(|i| i.tf.millis())
            .or_else(|| mine().min_by_key(start));
        let step = self.tf.millis().unwrap_or(30 * 86_400_000);
        match inner {
            Some(i) => {
                // (In a replay, those over by its moment.)
                let ms = i.tf.millis().unwrap_or(0);
                let over = |now: i64| i.bars.partition_point(|b| b.time + ms <= now);
                let k = self.replay_now().map_or(i.bars.len(), over).min(i.keys.len());
                inside(&self.bars, a, b, step, &i.bars[..k], &i.keys[..k])
            }
            None => own(),
        }
    }
}

/// How a profile is drawn.
pub struct ProfileLook {
    pub up: Color32,
    pub down: Color32,
    pub va_up: Color32,
    pub va_down: Color32,
    pub poc: Color32,
    pub split: bool,
    pub show_poc: bool,
    pub va_lines: bool,
}

impl Default for ProfileLook {
    fn default() -> Self {
        ProfileLook {
            up: c32(VP_UP),
            down: c32(VP_DOWN),
            va_up: c32(VP_VA_UP),
            va_down: c32(VP_VA_DOWN),
            poc: c32(VP_POC),
            split: true,
            show_poc: true,
            va_lines: false,
        }
    }
}

impl ProfileLook {
    fn from_study(s: &StudyView) -> ProfileLook {
        let i = &s.inst.inputs;
        let c = |id: &str, d: Rgba| c32(Rgba(colour_of(i, id, d)));
        ProfileLook {
            up: c("up", VP_UP),
            down: c("down", VP_DOWN),
            va_up: c("va_up", VP_VA_UP),
            va_down: c("va_down", VP_VA_DOWN),
            poc: c("poc_color", VP_POC),
            split: i.text("volume") != "Total",
            show_poc: i.bool("poc"),
            va_lines: i.bool("va_lines"),
        }
    }
}

/// Paints a profile's rows from `edge` (growing right, or left when
/// `leftward`), the longest `width` px; the POC line runs `poc_span`.
#[allow(clippy::too_many_arguments)]
pub fn paint_profile(
    p: &Painter,
    prof: &Profile,
    look: &ProfileLook,
    y: &YMap,
    edge: f32,
    width: f32,
    leftward: bool,
    poc_span: (f32, f32),
) {
    let max = prof.max();
    if max.is_nan() || max <= 0.0 || width <= 0.0 {
        return;
    }
    let mut mesh = Mesh::default();
    for i in 0..prof.rows() {
        let (y0, y1) = y.span(prof.lo + (i + 1) as f64 * prof.step, prof.lo + i as f64 * prof.step);
        // A pixel between rows when they're tall enough to show it.
        let (top, bot) = if y1 - y0 > 3.0 { (y0 + 0.5, y1 - 0.5) } else { (y0, y1) };
        let in_va = i >= prof.val && i <= prof.vah;
        let (cu, cd) = if in_va {
            (look.va_up, look.va_down)
        } else {
            (look.up, look.down)
        };
        let total = prof.total(i);
        let len = (total / max) as f32 * width;
        let up_len = if look.split && total > 0.0 {
            (prof.up[i] / total) as f32 * len
        } else {
            len
        };
        let seg = |a: f32, b: f32| {
            if leftward {
                Rect::from_min_max(pos2(edge - b, top), pos2(edge - a, bot))
            } else {
                Rect::from_min_max(pos2(edge + a, top), pos2(edge + b, bot))
            }
        };
        rect_mesh(&mut mesh, seg(0.0, up_len), cu);
        if look.split && len > up_len {
            rect_mesh(&mut mesh, seg(up_len, len), cd);
        }
    }
    p.add(mesh);
    if look.show_poc {
        let yy = y.y(prof.mid(prof.poc));
        p.hline(poc_span.0..=poc_span.1, yy, Stroke::new(1.0, look.poc));
    }
    if look.va_lines {
        let s = Stroke::new(1.0, look.va_up.to_opaque());
        for yy in [
            y.y(prof.lo + (prof.vah + 1) as f64 * prof.step),
            y.y(prof.lo + prof.val as f64 * prof.step),
        ] {
            p.hline(poc_span.0..=poc_span.1, yy, s);
        }
    }
}

/// The main pane's chart-drawn built-ins.
#[allow(clippy::too_many_arguments)]
pub fn paint_overlays(p: &Painter, chart: &Chart, y: &YMap, x: &XMap, first: usize, last: usize, rect: Rect) {
    let n = chart.bars.len();
    if n == 0 || first >= n {
        return;
    }
    let last = last.min(n - 1);
    for s in chart.studies.iter().filter(|s| s.pane == 0 && s.shown(chart.tf)) {
        let ins = &s.inst.inputs;
        match s.meta().id {
            "vpvr" => {
                let Some(prof) = volume_profile(
                    &chart.profile_bars(first, last),
                    ins.len("rows"),
                    ins.float("va") / 100.0,
                    chart.symbol.tick_size,
                ) else {
                    continue;
                };
                let width = rect.width() * (ins.float("width") / 100.0) as f32;
                let left = ins.text("placement") == "Left";
                let edge = if left { rect.left() } else { rect.right() };
                paint_profile(
                    p,
                    &prof,
                    &ProfileLook::from_study(s),
                    y,
                    edge,
                    width,
                    !left,
                    (rect.left(), rect.right()),
                );
            }
            "vpsv" => {
                let look = ProfileLook::from_study(s);
                // Back to the start of the first visible session.
                let mut a = chart.session_start(first);
                while a <= last {
                    let mut b = a + 1;
                    while b < n && !chart.sessions.get(b).copied().unwrap_or(true) {
                        b += 1;
                    }
                    let Some(prof) = volume_profile(
                        &chart.profile_bars(a, b - 1),
                        ins.len("rows"),
                        ins.float("va") / 100.0,
                        chart.symbol.tick_size,
                    ) else {
                        a = b;
                        continue;
                    };
                    let half = x.bar_w / 2.0;
                    let (x0, x1) = (x.x(a as f64) - half, x.x((b - 1) as f64) + half);
                    let width = (x1 - x0) * (ins.float("width") / 100.0) as f32;
                    paint_profile(p, &prof, &look, y, x0, width, false, (x0, x1));
                    a = b;
                }
            }
            "vap" => {
                let bars = &chart.bars[first..=last];
                let avg = bars.iter().map(|b| b.close).sum::<f64>() / bars.len() as f64;
                let col = c32(Rgba(colour_of(ins, "color", Rgba::hex(0xFF9800))));
                let yy = y.y(avg);
                p.hline(
                    rect.x_range(),
                    yy,
                    Stroke::new(ins.int("width").clamp(1, 4) as f32, col),
                );
                p.text(
                    pos2(rect.right() - 6.0, yy - 3.0),
                    Align2::RIGHT_BOTTOM,
                    format!("VAP {}", format::price(avg, chart.precision())),
                    theme::medium(11.5),
                    col,
                );
            }
            _ => {}
        }
    }
}

/// Seasonality's colours, the newest year first (TradingView-like).
pub const SEASON_COLORS: [u32; 10] = [
    0x2962FF, 0xFF9800, 0x089981, 0xF23645, 0x9C27B0, 0x00BCD4, 0x795548, 0xE91E63, 0x607D8B, 0x4CAF50,
];

/// The years and their values, kept until the bars change.
#[derive(Default)]
pub struct SeasonCache {
    key: Option<(u64, usize, usize)>,
    pub years: Vec<SeasonYear>,
}

impl SeasonCache {
    pub fn get(&mut self, chart: &Chart, years: usize) -> &[SeasonYear] {
        let key = (chart.data_version, chart.bars.len(), years);
        if self.key != Some(key) {
            self.key = Some(key);
            // Daily-or-longer bars are dated in UTC (stamped at 00:00 UTC of
            // their local date), as the time scale reads them.
            let tz = if chart.tf.is_intraday() {
                chart.sym_tz.clone()
            } else {
                jiff::tz::TimeZone::UTC
            };
            self.years = opentern_series::profile::seasonality(&chart.bars, &tz, years);
        }
        &self.years
    }
}

/// Seasonality in its pane: a line per year across the pane (January at
/// the left, December at the right), with the months marked.
pub fn paint_seasonality(p: &Painter, years: &[SeasonYear], y: &YMap, rect: Rect, text: Color32) {
    let plot = rect.shrink2(egui::vec2(8.0, 0.0));
    let n = years.len();
    for (k, yr) in years.iter().enumerate() {
        let newest = k + 1 == n;
        let col = c32(Rgba::hex(SEASON_COLORS[(n - 1 - k) % SEASON_COLORS.len()]));
        let pts: Vec<_> = yr
            .points
            .iter()
            .map(|(f, v)| pos2(plot.left() + *f as f32 * plot.width(), y.y(*v)))
            .collect();
        if let Some(end) = pts.last().copied() {
            let inside = end.x + 36.0 < rect.right();
            p.text(
                end + egui::vec2(if inside { 4.0 } else { -4.0 }, if inside { 0.0 } else { -9.0 }),
                if inside {
                    Align2::LEFT_CENTER
                } else {
                    Align2::RIGHT_CENTER
                },
                yr.year.to_string(),
                theme::medium(11.0),
                col,
            );
        }
        polyline(p, pts, Stroke::new(if newest { 2.0 } else { 1.25 }, col));
    }
    const MONTHS: [&str; 12] = [
        nt!("Jan"),
        nt!("Feb"),
        nt!("Mar"),
        nt!("Apr"),
        nt!("May"),
        nt!("Jun"),
        nt!("Jul"),
        nt!("Aug"),
        nt!("Sep"),
        nt!("Oct"),
        nt!("Nov"),
        nt!("Dec"),
    ];
    for (m, name) in MONTHS.iter().enumerate() {
        let xx = plot.left() + plot.width() * (m as f32 + 0.5) / 12.0;
        p.text(
            pos2(xx, rect.bottom() - 4.0),
            Align2::CENTER_BOTTOM,
            tr(name),
            theme::regular(10.5),
            text,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Daily bars under a weekly or monthly US chart stay on their own day
    /// (they used to count on the day before, New York's evening: Monday
    /// fell into the week before); intraday ones count on their trading day.
    #[test]
    fn daily_bars_under_a_weekly_chart_keep_their_day() {
        let tf = |s: &str| Timeframe::parse(s).unwrap();
        let ny = jiff::tz::TimeZone::get("America/New_York").unwrap();
        // Monday 14 Dec 2026, 00:00 UTC.
        let monday = 1_797_206_400_000;
        let bar = |time| Bar {
            time,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
            quote_volume: None,
        };
        let keys = inner_keys(Market::Us, &ny, tf("1W"), tf("1D"), &[bar(monday)]);
        assert_eq!(keys, vec![monday]);
        // An hour bar at 15:30 New York that Monday: on Monday.
        let hour = monday + (20 * 60 + 30) * 60_000;
        let keys = inner_keys(Market::Us, &ny, tf("1W"), tf("60"), &[bar(hour)]);
        assert_eq!(keys, vec![monday]);
        // On an intraday chart, times stay as they are.
        assert_eq!(inner_keys(Market::Us, &ny, tf("60"), tf("5"), &[bar(hour)]), vec![hour]);
    }

    /// TradingView's sizes: under 5,000 bars in a range, by the interval
    /// for sessions, and never more than we load.
    #[test]
    fn profiles_pick_tradingviews_sizes() {
        let tf = |s: &str| Timeframe::parse(s).unwrap();
        let of = |m, c: &str, a, b, n, s| need(m, tf(c), (a, b, n), s).map(|x| x.tf.label());
        let label = |s: &str| Some(tf(s).label());
        // 200 days of a coin: 4,800 hours; of a US share, 2,600 half hours.
        assert_eq!(of(Market::Crypto, "1D", 800, 999, 1000, false), label("60"));
        assert_eq!(of(Market::Us, "1D", 800, 999, 1000, false), label("30"));
        assert_eq!(of(Market::Crypto, "60", 920, 999, 1000, false), label("1"));
        assert_eq!(of(Market::Crypto, "1", 0, 99, 100, false), None);
        for (chart, small) in [("5", "1"), ("30", "5"), ("60", "10"), ("120", "15"), ("240", "30")] {
            assert_eq!(of(Market::Crypto, chart, 950, 999, 1000, true), label(small), "{chart}");
        }
        // A short range long ago would mean loading everything since.
        assert_eq!(of(Market::Crypto, "60", 0, 20, 10_000, false), label("30"));
    }
}
