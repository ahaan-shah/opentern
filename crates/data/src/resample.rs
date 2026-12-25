//! Building one interval from another: 7m from 1m, 45m from 15m, 2D from
//! 1D. Intraday buckets restart at the first bar of each local day (00:00
//! for crypto, the session open for stocks, 17:00 New York for forex), as
//! TradingView and MetaTrader do. Daily and
//! longer bars are stamped at 00:00 UTC of their exchange-local date, so
//! their calendar maths happens in UTC.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use opentern_core::{Bar, Timeframe, Unit};

const DAY: i64 = 86_400_000;

/// Folds `b` into `a` (a is earlier).
pub fn merge(a: &Bar, b: &Bar) -> Bar {
    Bar {
        time: a.time,
        open: a.open,
        high: a.high.max(b.high),
        low: a.low.min(b.low),
        close: b.close,
        quote_volume: a.quote_volume.zip(b.quote_volume).map(|(a, b)| a + b),
        volume: a.volume + b.volume,
    }
}

/// The local date of a timestamp in `tz`, as days since 1970-01-01.
fn local_day(t: i64, tz: &TimeZone) -> i64 {
    let Ok(ts) = jiff::Timestamp::from_millisecond(t) else {
        return t.div_euclid(DAY);
    };
    let d = ts.to_zoned(tz.clone()).date();
    days_from_date(d)
}

/// The start of `t`'s local day in `tz`, as ms.
fn local_midnight(t: i64, tz: &TimeZone) -> i64 {
    jiff::Timestamp::from_millisecond(t)
        .ok()
        .and_then(|ts| ts.to_zoned(tz.clone()).start_of_day().ok())
        .map_or(t - t.rem_euclid(DAY), |z| z.timestamp().as_millisecond())
}

fn days_from_date(d: Date) -> i64 {
    let epoch = Date::constant(1970, 1, 1);
    epoch.until(d).map(|s| s.get_days() as i64).unwrap_or(0)
}

fn date_from_days(days: i64) -> Date {
    Date::constant(1970, 1, 1)
        .checked_add(jiff::Span::new().days(days))
        .unwrap_or(Date::constant(1970, 1, 1))
}

/// Bucket start for a daily-or-longer target, given a bar stamped at UTC
/// midnight.
pub(crate) fn calendar_bucket(t: i64, tf: Timeframe) -> i64 {
    let day = t.div_euclid(DAY);
    let n = tf.count.max(1) as i64;
    match tf.unit {
        Unit::Day => day.div_euclid(n) * n * DAY,
        Unit::Week => {
            // 1970-01-01 was a Thursday; weeks start on Monday.
            let monday = day - (day + 3).rem_euclid(7);
            let week = (monday + 3).div_euclid(7);
            let start = week.div_euclid(n) * n;
            (start * 7 - 3) * DAY
        }
        Unit::Month => {
            let d = date_from_days(day);
            let m = d.year() as i64 * 12 + (d.month() as i64 - 1);
            let m = m.div_euclid(n) * n;
            let first = Date::constant((m / 12) as i16, (m % 12 + 1) as i8, 1);
            days_from_date(first) * DAY
        }
        _ => t,
    }
}

/// Resamples `base` (oldest first) into `tf`. `tz` is the exchange
/// timezone, used for the start of each intraday day: each day's first bar
/// (a stock's session open, 04:00 with pre-market).
pub fn resample(base: &[Bar], tf: Timeframe, tz: &TimeZone) -> Vec<Bar> {
    resample_at(base, tf, tz, false)
}

/// Where a market's intraday days begin, for `resample_on`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Day {
    /// At each local day's first bar: a stock's session open.
    FirstBar,
    /// At local midnight, whatever the first bar: crypto.
    Midnight,
    /// At 17:00 New York, where forex's trading day starts (Sunday 17:00
    /// for the week), whatever the symbol's zone and whatever bar comes
    /// first: a pair's 4h bars open at 17:00, 21:00, 01:00 ... as on
    /// TradingView and MetaTrader (Yahoo's own day is London's, so they
    /// opened at 00:00 London; and Yahoo has no bars on Sunday evening, so
    /// counting from the first bar put Monday's on 19:00, 23:00 ..., issue
    /// #119). `opentern_core::bartime::forex_grid` says which symbols.
    Forex,
    /// Forex's trading day (from 17:00 New York), counted from its first
    /// bar: a future's 4h bars open at its 18:00 reopen.
    Futures,
    /// US stocks: from 20:00 New York when there are bars of the night (the
    /// exchanges' own begin at 21:00, counted from 20:00 all the same, so
    /// every night has one grid), else each day's first bar.
    Us,
}

/// Forex's day ends at 17:00 New York: 7 hours before midnight.
const FOREX_SHIFT: i64 = 7 * 3_600_000;

impl Day {
    fn round_the_clock(self) -> bool {
        self == Day::Midnight
    }
}

/// The day a bar at `t` belongs to (days since 1970).
fn day_of(t: i64, tz: &TimeZone, day: Day, ny: &TimeZone) -> i64 {
    match day {
        Day::Forex | Day::Futures => local_day(t + FOREX_SHIFT, ny),
        Day::Us => local_day(
            t + opentern_core::calendar::evening(opentern_core::calendar::Market::Us),
            tz,
        ),
        _ => local_day(t, tz),
    }
}

/// The trading day of a forex bar opening at `t`, at 00:00 UTC (how days
/// are stamped): a day opening Sunday 17:00 New York is Monday's.
pub fn forex_date(t: i64) -> i64 {
    to_utc_midnight(t + FOREX_SHIFT, &new_york(Day::Forex))
}

fn new_york(day: Day) -> TimeZone {
    match day {
        Day::Forex | Day::Futures => TimeZone::get("America/New_York").unwrap_or(TimeZone::UTC),
        _ => TimeZone::UTC,
    }
}

/// `resample`, for a market that trades `round_the_clock` (crypto) or
/// not (stocks, forex, futures):
/// - Intraday days start at local midnight round the clock, whatever the
///   first bar (Binance's own 3m bars are on that grid; a fetch that began
///   mid-day put the first day's bars off it: 12:01, 12:04, ...), else at
///   each day's first bar.
/// - Several days (2D, 5D) are that many calendar days round the clock,
///   else that many weekdays, so each holds that many sessions (holidays
///   aside) and is stamped at its first one; counting calendar days made a
///   stock's 2D start on a Saturday with one session in it. Both count
///   from 1970, so a bar never moves as more history loads.
pub fn resample_at(base: &[Bar], tf: Timeframe, tz: &TimeZone, round_the_clock: bool) -> Vec<Bar> {
    resample_on(
        base,
        tf,
        tz,
        if round_the_clock { Day::Midnight } else { Day::FirstBar },
    )
}

/// `resample_at`, with intraday days that begin where `day` says.
pub fn resample_on(base: &[Bar], tf: Timeframe, tz: &TimeZone, day_starts: Day) -> Vec<Bar> {
    let round_the_clock = day_starts.round_the_clock();
    let ny = new_york(day_starts);
    let mut out: Vec<Bar> = Vec::new();
    let len = tf.millis();
    let mut day = i64::MIN;
    let mut anchor = 0;
    let mut last_id = None;
    for b in base {
        let (id, stamp) = if tf.is_intraday() {
            let d = day_of(b.time, tz, day_starts, &ny);
            if d != day {
                day = d;
                anchor = match day_starts {
                    Day::Midnight => local_midnight(b.time, tz),
                    Day::Forex => opentern_core::bartime::forex_day_open(d),
                    Day::Us => opentern_core::calendar::us_counted_from(b.time, false),
                    Day::FirstBar | Day::Futures => b.time,
                };
            }
            let len = len.unwrap_or(60_000);
            let key = anchor + (b.time - anchor).div_euclid(len) * len;
            (key, key)
        } else if let Some(id) = weekday_bucket(b.time, tf, round_the_clock) {
            (id, b.time)
        } else {
            let key = calendar_bucket(b.time, tf);
            (key, key)
        };
        match out.last_mut() {
            Some(last) if last_id == Some(id) => *last = merge(last, b),
            _ => out.push(Bar { time: stamp, ..*b }),
        }
        last_id = Some(id);
    }
    out
}

/// Several days of a market closed at weekends: the bucket of `t` (a bar
/// stamped at UTC midnight), counting weekdays since 1970. `None` for other
/// intervals and for markets open every day.
fn weekday_bucket(t: i64, tf: Timeframe, round_the_clock: bool) -> Option<i64> {
    if round_the_clock || tf.unit != Unit::Day || tf.count <= 1 {
        return None;
    }
    let day = t.div_euclid(DAY);
    // 1970-01-01 was a Thursday: count from Monday 1969-12-29.
    let (week, dow) = ((day + 3).div_euclid(7), (day + 3).rem_euclid(7));
    // A weekend bar (rare: a special session) goes with its Friday.
    let weekday = week * 5 + dow.min(4);
    Some(weekday.div_euclid(tf.count as i64))
}

/// Which bar of `tf` (2D, a week, a month) a day stamped `t` is in: a number
/// that only grows with time.
pub(crate) fn long_bucket(t: i64, tf: Timeframe, round_the_clock: bool) -> i64 {
    weekday_bucket(t, tf, round_the_clock).unwrap_or_else(|| calendar_bucket(t, tf))
}

/// Recomputes just the last target bar from the tail of `base`: enough to
/// follow a live stream without resampling everything on each tick.
pub fn resample_last(base: &[Bar], tf: Timeframe, tz: &TimeZone) -> Option<Bar> {
    resample_last_at(base, tf, tz, false)
}

/// `resample_last` with `resample_at`'s `round_the_clock`.
pub fn resample_last_at(base: &[Bar], tf: Timeframe, tz: &TimeZone, round_the_clock: bool) -> Option<Bar> {
    resample_last_on(
        base,
        tf,
        tz,
        if round_the_clock { Day::Midnight } else { Day::FirstBar },
    )
}

/// `resample_last` with `resample_on`'s `Day`.
pub fn resample_last_on(base: &[Bar], tf: Timeframe, tz: &TimeZone, day_starts: Day) -> Option<Bar> {
    let round_the_clock = day_starts.round_the_clock();
    let ny = new_york(day_starts);
    let last = base.last()?;
    // For intraday targets, the bucket depends on the first bar of the
    // local day; for longer ones a bucket never spans more than a few
    // hundred base bars.
    let start = if tf.is_intraday() {
        let d = day_of(last.time, tz, day_starts, &ny);
        let mut i = base.len() - 1;
        while i > 0 && day_of(base[i - 1].time, tz, day_starts, &ny) == d {
            i -= 1;
        }
        i
    } else {
        let id = |t: i64| long_bucket(t, tf, round_the_clock);
        let key = id(last.time);
        let mut i = base.len() - 1;
        while i > 0 && id(base[i - 1].time) == key {
            i -= 1;
        }
        i
    };
    resample_on(&base[start..], tf, tz, day_starts).pop()
}

/// The interval to fetch from a provider to build `tf`: `tf` itself if the
/// provider has it, else the longest native interval that divides it. For
/// whole hours, a whole-hour base first: Yahoo keeps 2 years of 1h bars but
/// 60 days of 90m ones, and 12h built from 90m stopped two months back.
pub fn choose_base(tf: Timeframe, natives: &[Timeframe]) -> Option<Timeframe> {
    if natives.contains(&tf) {
        return Some(tf);
    }
    let fits = |b: &Timeframe| match (tf.unit, b.unit) {
        (Unit::Month, Unit::Month) => tf.count.is_multiple_of(b.count),
        // Months from single days, for sources without their own (Coinbase,
        // Kraken, Bitfinex, Gemini, OANDA; issue #85). Never from weeks:
        // a week can straddle two months.
        (Unit::Month, Unit::Day) => b.count == 1,
        (Unit::Month, _) => false,
        (Unit::Week, Unit::Week) => tf.count.is_multiple_of(b.count),
        // Days and weeks from single days only (issue #100): a source's own
        // multi-day bars (Hyperliquid's and Binance's 3D) follow its own
        // grid, so 3D bars straddle Mondays and the weekday buckets of a
        // market closed at weekends.
        (Unit::Week | Unit::Day, Unit::Day) => b.count == 1,
        (Unit::Day, _) | (Unit::Week, _) => false,
        _ => match (tf.millis(), b.millis()) {
            (Some(t), Some(m)) => b.is_intraday() && t % m == 0,
            _ => false,
        },
    };
    const HOUR: i64 = 3_600_000;
    let whole_hours = |t: &Timeframe| t.is_intraday() && t.millis().is_some_and(|m| m % HOUR == 0);
    let hours = whole_hours(&tf);
    natives
        .iter()
        .filter(|b| fits(b))
        .max_by_key(|b| (hours && whole_hours(b), b.millis().unwrap_or(i64::MAX)))
        .copied()
}

/// How many `base` bars to fetch per bar of `tf` built from them: a month
/// takes up to 31 days (round the clock).
pub fn base_per_bar(tf: Timeframe, base: Timeframe) -> usize {
    match (tf.unit, base.unit, tf.millis(), base.millis()) {
        (_, _, Some(t), Some(b)) if b > 0 => (t / b).max(1) as usize,
        (Unit::Month, Unit::Month, ..) => (tf.count / base.count.max(1)).max(1) as usize,
        (Unit::Month, _, _, Some(b)) if b > 0 => (31 * DAY * tf.count.max(1) as i64 / b).max(1) as usize,
        _ => 31,
    }
}

/// The part of `base` (oldest first) whose bars of `tf` are whole: a
/// fetch that starts inside a week or month would build that period from
/// only its last days (a wrong open, high, low and volume), and one that
/// starts mid-session would put a stock's whole first day of 4h bars on
/// the wrong grid. Use it while older history exists; a listing's first
/// period is rightly short. Keeps `base` when it is all one period.
pub fn whole_periods<'a>(base: &'a [Bar], tf: Timeframe, tz: &TimeZone, day_starts: Day) -> &'a [Bar] {
    let Some(first) = base.first() else { return base };
    let ny = new_york(day_starts);
    let start = if tf.is_intraday() {
        if day_starts == Day::Midnight {
            // Buckets count from local midnight: whole if the first bar
            // opens one.
            let len = tf.millis().unwrap_or(60_000).max(1);
            let key = |t: i64| {
                let a = local_midnight(t, tz);
                a + (t - a).div_euclid(len) * len
            };
            if key(first.time) == first.time {
                return base;
            }
            let k = key(first.time);
            base.iter().position(|b| key(b.time) != k)
        } else {
            // Buckets count from each day's first bar: the first day's may
            // be off the grid, so whole ones start the next day.
            let d = day_of(first.time, tz, day_starts, &ny);
            base.iter().position(|b| day_of(b.time, tz, day_starts, &ny) != d)
        }
    } else {
        let round = day_starts.round_the_clock();
        let id = |t: i64| long_bucket(t, tf, round);
        // The session before the first bar (days are stamped at UTC
        // midnight; markets closed at weekends skip them): in the same
        // period, the first one is short.
        let mut before = first.time - DAY;
        if !round {
            while (before.div_euclid(DAY) + 3).rem_euclid(7) >= 5 {
                before -= DAY;
            }
        }
        if id(before) != id(first.time) {
            return base;
        }
        let k = id(first.time);
        base.iter().position(|b| id(b.time) != k)
    };
    start.map_or(base, |i| &base[i..])
}

/// Stamps a daily-or-longer bar at 00:00 UTC of its local date in `tz`.
pub fn to_utc_midnight(t: i64, tz: &TimeZone) -> i64 {
    local_day(t, tz).saturating_mul(DAY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turnover_requires_all_components_and_sums_exact_values() {
        let a = Bar {
            time: 0,
            open: 1.0,
            high: 3.0,
            low: 1.0,
            close: 2.0,
            volume: 10.0,
            quote_volume: Some(16.0),
        };
        let b = Bar {
            time: 60_000,
            quote_volume: Some(19.0),
            ..a
        };
        assert_eq!(merge(&a, &b).quote_volume, Some(35.0));
        assert_eq!(
            merge(
                &a,
                &Bar {
                    quote_volume: None,
                    ..b
                }
            )
            .quote_volume,
            None
        );
    }

    fn bar(time: i64, o: f64, h: f64, l: f64, c: f64, v: f64) -> Bar {
        Bar {
            time,
            open: o,
            high: h,
            low: l,
            close: c,
            quote_volume: None,
            volume: v,
        }
    }

    fn tf(s: &str) -> Timeframe {
        Timeframe::parse(s).unwrap()
    }

    #[test]
    fn minutes_into_seven_minute_bars_restarting_each_day() {
        // 1440 one-minute bars from midnight UTC, then the next day's first.
        let mut base: Vec<Bar> = (0..1441).map(|i| bar(i * 60_000, 1.0, 2.0, 0.5, 1.5, 1.0)).collect();
        base[3].high = 9.0;
        let out = resample(&base, tf("7m"), &TimeZone::UTC);
        assert_eq!(out[0].time, 0);
        assert_eq!(out[0].high, 9.0);
        assert_eq!(out[0].volume, 7.0);
        assert_eq!(out[1].time, 7 * 60_000);
        // 1440 / 7 = 205 full bars plus a 5-minute one, then the new day.
        assert_eq!(out[205].volume, 5.0);
        assert_eq!(out[206].time, DAY);
        assert_eq!(out.len(), 207);
    }

    #[test]
    fn stock_hours_start_at_the_session_open() {
        // 30-minute bars from 09:30 New York (14:30 UTC in winter).
        let tz = TimeZone::get("America/New_York").unwrap();
        let open = 1_704_810_600_000; // 2024-01-09 14:30 UTC
        let base: Vec<Bar> = (0..13)
            .map(|i| bar(open + i * 1_800_000, 1.0, 1.0, 1.0, 1.0, 1.0))
            .collect();
        let out = resample(&base, tf("1h"), &tz);
        assert_eq!(out[0].time, open);
        assert_eq!(out[1].time, open + 3_600_000);
        assert_eq!(out.len(), 7);
        assert_eq!(out[6].volume, 1.0);
    }

    #[test]
    fn stock_bars_across_a_clock_change() {
        // US clocks went forward Sunday 8 Mar 2026. Friday's session is
        // 14:30-21:00 UTC, Monday's 13:30-20:00: hourly bars start at each
        // day's open, and each day's bar gets its own New York date.
        let tz = TimeZone::get("America/New_York").unwrap();
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let session = |open: i64| (0..390).map(move |i| bar(open + i * 60_000, 1.0, 1.0, 1.0, 1.0, 1.0));
        let base: Vec<Bar> = session(ms("2026-03-06T14:30:00Z"))
            .chain(session(ms("2026-03-09T13:30:00Z")))
            .collect();
        let hours = resample(&base, tf("1h"), &tz);
        assert_eq!(hours.len(), 14);
        assert_eq!(hours[0].time, ms("2026-03-06T14:30:00Z"));
        assert_eq!(hours[6].time, ms("2026-03-06T20:30:00Z"));
        assert_eq!(hours[6].volume, 30.0);
        assert_eq!(hours[7].time, ms("2026-03-09T13:30:00Z"));
        assert_eq!(hours[13].time, ms("2026-03-09T19:30:00Z"));
        // Following the stream gives the same bars: Friday's 4th hour, Monday's 4th.
        for (i, n) in [(3, 240), (10, 390 + 240)] {
            assert_eq!(resample_last(&base[..n], tf("1h"), &tz), Some(hours[i]), "bar {i}");
        }
        // Days: one bar per session, stamped at UTC midnight of its date.
        let days: Vec<Bar> = base
            .iter()
            .map(|b| Bar {
                time: to_utc_midnight(b.time, &tz),
                ..*b
            })
            .collect();
        let days = resample(&days, tf("1D"), &TimeZone::UTC);
        assert_eq!(
            days.iter().map(|b| (b.time, b.volume)).collect::<Vec<_>>(),
            vec![(ms("2026-03-06T00:00:00Z"), 390.0), (ms("2026-03-09T00:00:00Z"), 390.0)]
        );
        // The last after-hours minute (19:59 New York) is still Friday's.
        assert_eq!(
            to_utc_midnight(ms("2026-03-07T00:59:00Z"), &tz),
            ms("2026-03-06T00:00:00Z")
        );
        assert_eq!(
            to_utc_midnight(ms("2026-11-03T00:59:00Z"), &tz),
            ms("2026-11-02T00:00:00Z")
        );
    }

    #[test]
    fn weeks_start_on_monday_and_months_on_the_first() {
        // 2024-01-01 was a Monday.
        let jan1 = days_from_date(Date::constant(2024, 1, 1)) * DAY;
        let days: Vec<Bar> = (0..40).map(|i| bar(jan1 + i * DAY, 1.0, 1.0, 1.0, 1.0, 1.0)).collect();
        let weeks = resample(&days, tf("1W"), &TimeZone::UTC);
        assert_eq!(weeks[0].time, jan1);
        assert_eq!(weeks[1].time, jan1 + 7 * DAY);
        assert_eq!(weeks[0].volume, 7.0);
        let months = resample(&days, tf("1M"), &TimeZone::UTC);
        assert_eq!(months.len(), 2);
        assert_eq!(months[0].volume, 31.0);
        assert_eq!(months[1].time, jan1 + 31 * DAY);
    }

    #[test]
    fn last_bar_matches_full_resample() {
        let base: Vec<Bar> = (0..3000)
            .map(|i| bar(i * 60_000, i as f64, i as f64 + 1.0, i as f64 - 1.0, i as f64, 1.0))
            .collect();
        for t in ["7m", "45m", "4h"] {
            let full = resample(&base, tf(t), &TimeZone::UTC);
            assert_eq!(resample_last(&base, tf(t), &TimeZone::UTC).as_ref(), full.last(), "{t}");
        }
    }

    /// Every odd interval, on a US stock (sessions, a weekend, Thanksgiving,
    /// the early close after it, the clock change) and on crypto (24/7):
    /// each minute lands in exactly one bar, OHLCV merge right, intraday
    /// bars start at the day's first bar (the session open) plus whole
    /// steps and never cross days, longer ones start on their calendar
    /// boundary, and following the stream gives the same last bar.
    #[test]
    fn odd_intervals_keep_every_bar_once_and_start_where_they_should() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        // US: 26 Oct to 4 Dec 2026, regular sessions from the calendar.
        let mut us = Vec::new();
        let mut t = ms("2026-10-26T00:00:00Z");
        let mut k = 0.0f64;
        while t < ms("2026-12-05T00:00:00Z") {
            if opentern_core::calendar::us_regular(t) {
                k += 1.0;
                let p = 100.0 + (k * 0.37).sin() * 5.0;
                us.push(bar(t, p, p + 0.5 + (k % 3.0), p - 0.5, p + 0.1, 1.0 + k % 7.0));
            }
            t += 60_000;
        }
        assert!(
            us.iter().any(|b| b.time == ms("2026-11-27T17:59:00Z")),
            "the early close's last minute"
        );
        assert!(!us.iter().any(|b| b.time == ms("2026-11-27T18:00:00Z")));
        assert!(
            !us.iter()
                .any(|b| b.time >= ms("2026-11-26T00:00:00Z") && b.time < ms("2026-11-27T00:00:00Z"))
        );
        // Crypto: 1 Oct to 30 Nov 2026, every minute.
        let crypto: Vec<Bar> = (0..(61 * 1440))
            .map(|i| {
                let p = 50.0 + ((i as f64) * 0.011).cos() * 3.0;
                bar(
                    ms("2026-10-01T00:00:00Z") + i * 60_000,
                    p,
                    p + 1.0,
                    p - 1.0,
                    p + 0.2,
                    2.0,
                )
            })
            .collect();
        let intraday = ["3m", "7m", "9m", "13m", "45m", "2h", "3h", "5h", "7h", "9h", "12h"];
        let longer = ["2D", "3D", "5D", "1W", "2W", "3W", "1M", "2M", "3M", "6M", "12M"];
        for (name, base, tz) in [("US", &us, &ny), ("crypto", &crypto, &TimeZone::UTC)] {
            let round = name == "crypto";
            let days: Vec<Bar> = resample_at(
                &base
                    .iter()
                    .map(|b| Bar {
                        time: to_utc_midnight(b.time, tz),
                        ..*b
                    })
                    .collect::<Vec<_>>(),
                tf("1D"),
                &TimeZone::UTC,
                round,
            );
            // Each local day's first bar (the session open, or 00:00).
            let mut first_of: std::collections::HashMap<i64, i64> = std::collections::HashMap::new();
            for b in base.iter() {
                first_of.entry(local_day(b.time, tz)).or_insert(b.time);
            }
            for t in intraday.iter().chain(&longer) {
                let target = tf(t);
                let (src, z) = if target.is_intraday() {
                    (base, tz)
                } else {
                    (&days, &TimeZone::UTC)
                };
                let out = resample_at(src, target, z, round);
                let what = format!("{name} {t}");
                assert!(out.windows(2).all(|w| w[0].time < w[1].time), "{what}: in order");
                // Each source bar in the last output bar starting at or before it.
                let mut groups: Vec<Vec<&Bar>> = vec![Vec::new(); out.len()];
                for b in src.iter() {
                    let i = out.partition_point(|o| o.time <= b.time);
                    assert!(i > 0, "{what}: a bar before the first");
                    groups[i - 1].push(b);
                }
                for (o, g) in out.iter().zip(&groups) {
                    assert!(!g.is_empty(), "{what}: an empty bar at {}", o.time);
                    assert_eq!(o.open, g[0].open, "{what}: open");
                    assert_eq!(o.close, g[g.len() - 1].close, "{what}: close");
                    assert_eq!(
                        o.high,
                        g.iter().map(|b| b.high).fold(f64::MIN, f64::max),
                        "{what}: high"
                    );
                    assert_eq!(o.low, g.iter().map(|b| b.low).fold(f64::MAX, f64::min), "{what}: low");
                    let v: f64 = g.iter().map(|b| b.volume).sum();
                    assert!((o.volume - v).abs() < 1e-6, "{what}: volume");
                    // Weeks, months and round-the-clock days are stamped at
                    // their calendar start (checked below); the rest at
                    // their first bar.
                    let calendar =
                        matches!(target.unit, Unit::Week | Unit::Month) || (round && target.unit == Unit::Day);
                    if !calendar {
                        assert_eq!(o.time, g[0].time, "{what}: stamped at its first bar");
                    }
                }
                if target.is_intraday() {
                    let len = target.millis().unwrap();
                    for (o, g) in out.iter().zip(&groups) {
                        let day = local_day(o.time, z);
                        assert!(g.iter().all(|b| local_day(b.time, z) == day), "{what}: crosses a day");
                        let first = first_of[&day];
                        assert_eq!((o.time - first) % len, 0, "{what}: off the day's grid");
                    }
                    // Longer than a US session: one bar a day.
                    if name == "US" && len > 390 * 60_000 {
                        let sessions = days.len();
                        assert_eq!(out.len(), sessions, "{what}: one bar per session");
                    }
                } else {
                    for o in &out {
                        let d = date_from_days(o.time.div_euclid(DAY));
                        let n = target.count as i64;
                        match target.unit {
                            Unit::Week => assert_eq!(d.weekday(), jiff::civil::Weekday::Monday, "{what}"),
                            Unit::Month => {
                                assert_eq!(d.day(), 1, "{what}: the 1st");
                                let m = d.year() as i64 * 12 + d.month() as i64 - 1;
                                assert_eq!(m % n, 0, "{what}: on its boundary ({d})");
                            }
                            _ if round => assert_eq!(o.time.div_euclid(DAY) % n, 0, "{what}: on its boundary"),
                            // Weekdays: never on a weekend.
                            _ => {
                                use jiff::civil::Weekday::{Saturday, Sunday};
                                assert!(!matches!(d.weekday(), Saturday | Sunday), "{what}: on {d}, a weekend");
                            }
                        }
                    }
                }
                // Several weekdays: at most n sessions a bar, and most hold
                // all n (holidays and the ends aside).
                if !round && target.unit == Unit::Day {
                    let n = target.count as usize;
                    assert!(
                        groups.iter().all(|g| g.len() <= n),
                        "{what}: more than {n} sessions in a bar"
                    );
                    let full = groups.iter().filter(|g| g.len() == n).count();
                    assert!(
                        full * 10 >= out.len() * 7,
                        "{what}: only {full} of {} bars full",
                        out.len()
                    );
                }
                // Following the stream: the last bar from the tail alone.
                for cut in [src.len() / 3, src.len() / 2, src.len()] {
                    let full = resample_at(&src[..cut], target, z, round);
                    assert_eq!(
                        resample_last_at(&src[..cut], target, z, round).as_ref(),
                        full.last(),
                        "{what}: stream at {cut}"
                    );
                }
            }
        }
    }

    /// Crypto days start at midnight even when the data starts mid-day:
    /// 3-minute bars from 12:01 land on Binance's grid (12:00, 12:03, ...),
    /// not on 12:01, 12:04; a stock keeps its first bar (the session open).
    #[test]
    fn round_the_clock_days_start_at_midnight() {
        let noon = 1_795_953_600_000; // 2026-11-29 12:00 UTC
        let base: Vec<Bar> = (1..200)
            .map(|i| bar(noon + i * 60_000, 1.0, 1.0, 1.0, 1.0, 1.0))
            .collect();
        let out = resample_at(&base, tf("3m"), &TimeZone::UTC, true);
        assert_eq!(out[0].time, noon);
        assert_eq!(out[0].volume, 2.0, "12:01 and 12:02");
        assert!(out.iter().all(|b| b.time % 180_000 == 0));
        assert_eq!(
            resample_last_at(&base, tf("3m"), &TimeZone::UTC, true).as_ref(),
            out.last()
        );
        let first_bar = resample(&base, tf("3m"), &TimeZone::UTC);
        assert_eq!(first_bar[0].time, noon + 60_000);
    }

    /// Forex's 4h bars open at 17:00, 21:00, 01:00, 05:00, 09:00 and 13:00
    /// New York all week, whatever zone the pair's bars come in (Yahoo's
    /// is London's, the starter list's UTC), across both clock changes and
    /// the weeks when New York and London are an hour off. Each holds four
    /// hours (none cut at midnight), and the week's first opens Sunday 17:00.
    /// A future (a break 17:00 to 18:00) opens its 4h bars at 18:00.
    #[test]
    fn forex_days_start_at_five_in_new_york() {
        use opentern_core::calendar::{Market, State, state};
        let ny = TimeZone::get("America/New_York").unwrap();
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let hour = 3_600_000;
        let local = |t: i64| jiff::Timestamp::from_millisecond(t).unwrap().to_zoned(ny.clone());
        // 1 Mar to 15 Nov 2026: the US changes clocks 8 Mar and 1 Nov, the
        // UK 29 Mar and 25 Oct.
        let span = |keep: &dyn Fn(i64) -> bool| -> Vec<Bar> {
            let mut out = Vec::new();
            let mut t = ms("2026-03-01T00:00:00Z");
            while t < ms("2026-11-15T00:00:00Z") {
                if keep(t) {
                    out.push(bar(t, 1.0, 1.0, 1.0, 1.0, 1.0));
                }
                t += hour;
            }
            out
        };
        let pair = span(&|t| state(Market::Forex, t) == State::Open);
        for zone in ["Europe/London", "UTC", "Asia/Tokyo"] {
            let tz = TimeZone::get(zone).unwrap();
            let out = resample_on(&pair, tf("4h"), &tz, Day::Forex);
            assert_eq!(out.iter().map(|b| b.volume).sum::<f64>(), pair.len() as f64);
            for b in &out {
                let z = local(b.time);
                assert!(
                    [17, 21, 1, 5, 9, 13].contains(&z.hour()) && z.minute() == 0,
                    "{zone}: a 4h bar at {z}"
                );
                assert_eq!(b.volume, 4.0, "{zone}: the 4h bar at {z}");
            }
            let sundays: Vec<_> = out
                .iter()
                .map(|b| local(b.time))
                .filter(|z| z.weekday() == jiff::civil::Weekday::Sunday)
                .collect();
            assert!(sundays.iter().all(|z| z.hour() == 17 || z.hour() == 21));
            assert!(sundays.len() >= 2 * 36, "every week starts Sunday 17:00");
            for cut in [500, 1234, 3000, pair.len()] {
                assert_eq!(
                    resample_last_on(&pair[..cut], tf("4h"), &tz, Day::Forex),
                    resample_on(&pair[..cut], tf("4h"), &tz, Day::Forex).pop(),
                );
            }
        }
        // Yahoo has no bars on Sunday evening: Monday's first is at midnight
        // UTC. The 4h bars stay on the grid all the same (issue #119).
        let yahoo: Vec<Bar> = pair
            .iter()
            .copied()
            .filter(|b| local(b.time).weekday() != jiff::civil::Weekday::Sunday)
            .collect();
        let london = TimeZone::get("Europe/London").unwrap();
        let out = resample_on(&yahoo, tf("4h"), &london, Day::Forex);
        for b in &out {
            let z = local(b.time);
            assert!([17, 21, 1, 5, 9, 13].contains(&z.hour()), "a 4h bar at {z}");
        }
        assert!(
            out.iter()
                .any(|b| local(b.time).weekday() == jiff::civil::Weekday::Monday)
        );
        for cut in [500, 1234, yahoo.len()] {
            assert_eq!(
                resample_last_on(&yahoo[..cut], tf("4h"), &london, Day::Forex),
                resample_on(&yahoo[..cut], tf("4h"), &london, Day::Forex).pop(),
            );
        }
        let future = span(&|t| state(Market::Forex, t) == State::Open && local(t).hour() != 17);
        let out = resample_on(&future, tf("4h"), &TimeZone::UTC, Day::Futures);
        assert!(
            out.iter()
                .all(|b| [18, 22, 2, 6, 10, 14].contains(&local(b.time).hour()))
        );
        // Before, a London day: the bars opened at 00:00, 04:00 ... London.
        let london = TimeZone::get("Europe/London").unwrap();
        let old = resample(&pair, tf("4h"), &london);
        assert!(
            old.iter()
                .any(|b| local(b.time).hour() == 19 || local(b.time).hour() == 20)
        );
    }

    #[test]
    fn picks_the_longest_dividing_native_interval() {
        let natives: Vec<Timeframe> = ["1m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "1D", "1W", "1M"]
            .into_iter()
            .map(tf)
            .collect();
        assert_eq!(choose_base(tf("45m"), &natives), Some(tf("15m")));
        assert_eq!(choose_base(tf("7m"), &natives), Some(tf("1m")));
        assert_eq!(choose_base(tf("3h"), &natives), Some(tf("1h")));
        assert_eq!(choose_base(tf("2D"), &natives), Some(tf("1D")));
        assert_eq!(choose_base(tf("2W"), &natives), Some(tf("1W")));
        assert_eq!(choose_base(tf("3M"), &natives), Some(tf("1M")));
        assert_eq!(choose_base(tf("4h"), &natives), Some(tf("4h")));
        // Yahoo's: whole hours come from 1h (2 years kept), not 90m (60 days).
        let yahoo: Vec<Timeframe> = ["1m", "2m", "5m", "15m", "30m", "90m", "1h", "1D", "1W", "1M"]
            .into_iter()
            .map(tf)
            .collect();
        for (t, base) in [
            ("12h", "1h"),
            ("3h", "1h"),
            ("6h", "1h"),
            ("9h", "1h"),
            ("4h", "1h"),
            ("90m", "90m"),
            ("180m", "1h"),
            ("270m", "90m"),
            ("45m", "15m"),
            ("9m", "1m"),
            ("10m", "5m"),
            ("3D", "1D"),
            ("3W", "1W"),
            ("6M", "1M"),
        ] {
            assert_eq!(choose_base(tf(t), &yahoo), Some(tf(base)), "{t}");
        }
    }

    /// Issue #85: sources without months of their own build them from
    /// days (never from weeks, which straddle months).
    #[test]
    fn months_come_from_days_when_a_source_has_none() {
        let coinbase: Vec<Timeframe> = ["1m", "5m", "15m", "1h", "6h", "1D"].into_iter().map(tf).collect();
        let kraken: Vec<Timeframe> = ["1m", "1h", "4h", "1D", "1W"].into_iter().map(tf).collect();
        for natives in [&coinbase, &kraken] {
            for t in ["1M", "2M", "3M", "6M", "12M"] {
                assert_eq!(choose_base(tf(t), natives), Some(tf("1D")), "{t}");
            }
        }
        assert_eq!(choose_base(tf("1W"), &coinbase), Some(tf("1D")));
        assert_eq!(choose_base(tf("1W"), &kraken), Some(tf("1W")));
        assert_eq!(choose_base(tf("1M"), &[tf("3D"), tf("1W")]), None);
        // Issue #100: Hyperliquid has 3D but no weeks of its own; 3D bars
        // straddle Mondays, so weeks and longer days come from single days.
        let hyperliquid: Vec<Timeframe> = ["1h", "4h", "1D", "3D"].into_iter().map(tf).collect();
        for t in ["1W", "2W", "3W", "6W", "2D", "6D", "9D"] {
            assert_eq!(choose_base(tf(t), &hyperliquid), Some(tf("1D")), "{t}");
        }
        assert_eq!(choose_base(tf("3D"), &hyperliquid), Some(tf("3D")));
        assert_eq!(choose_base(tf("6D"), &[tf("3D")]), None);
        assert_eq!(choose_base(tf("1M"), &[tf("1h")]), None);
        assert_eq!(base_per_bar(tf("1M"), tf("1D")), 31);
        assert_eq!(base_per_bar(tf("3M"), tf("1D")), 93);
        assert_eq!(base_per_bar(tf("6M"), tf("1M")), 6);
        assert_eq!(base_per_bar(tf("1W"), tf("1D")), 7);
        assert_eq!(base_per_bar(tf("4h"), tf("1h")), 4);
    }

    /// Months, quarters, halves and years built from three years of
    /// round-the-clock days (2024 a leap year) equal the same periods
    /// summed by hand from each day's calendar date: first open, highest
    /// high, lowest low, last close, total volume, exactly.
    #[test]
    fn months_from_days_are_exact() {
        let start = days_from_date(Date::constant(2023, 1, 1));
        let end = days_from_date(Date::constant(2026, 1, 1));
        // Deterministic, irregular prices.
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % 100_000) as f64 / 100.0
        };
        let days: Vec<Bar> = (start..end)
            .map(|d| {
                let (o, c, a, b) = (next() + 100.0, next() + 100.0, next(), next());
                bar(d * DAY, o, o.max(c) + a, o.min(c) - b, c, next() * 3.0)
            })
            .collect();
        assert_eq!(days.len(), 365 + 366 + 365);
        for (t, months) in [("1M", 1), ("2M", 2), ("3M", 3), ("6M", 6), ("12M", 12)] {
            let built = resample_on(&days, tf(t), &TimeZone::UTC, Day::Midnight);
            let mut want: Vec<Bar> = Vec::new();
            let mut key = None;
            for d in &days {
                let date = date_from_days(d.time / DAY);
                let m = (date.year() as i64 * 12 + date.month() as i64 - 1) / months;
                if key == Some(m) {
                    let w = want.last_mut().unwrap();
                    w.high = w.high.max(d.high);
                    w.low = w.low.min(d.low);
                    w.close = d.close;
                    w.volume += d.volume;
                } else {
                    let first = Date::constant((m * months / 12) as i16, (m * months % 12 + 1) as i8, 1);
                    want.push(Bar {
                        time: days_from_date(first) * DAY,
                        ..*d
                    });
                    key = Some(m);
                }
            }
            assert_eq!(built.len(), 36 / months as usize, "{t}");
            assert_eq!(built.len(), want.len(), "{t}");
            for (b, w) in built.iter().zip(&want) {
                assert_eq!(b.time, w.time, "{t}");
                assert_eq!(
                    (b.open, b.high, b.low, b.close),
                    (w.open, w.high, w.low, w.close),
                    "{t}"
                );
                assert!((b.volume - w.volume).abs() <= 1e-9 * w.volume, "{t}");
            }
            // February 2024 had 29 days.
            if t == "1M" {
                let feb = days_from_date(Date::constant(2024, 2, 1)) * DAY;
                let n = days.iter().filter(|d| calendar_bucket(d.time, tf("1M")) == feb).count();
                assert_eq!(n, 29);
            }
            // The forming period follows the stream the same way.
            for cut in [40, 400, 1000, days.len()] {
                assert_eq!(
                    resample_last_on(&days[..cut], tf(t), &TimeZone::UTC, Day::Midnight),
                    resample_on(&days[..cut], tf(t), &TimeZone::UTC, Day::Midnight).pop(),
                    "{t} at {cut}"
                );
            }
        }
    }

    /// Forex's days are dated by their trading day (Sunday 17:00 New York
    /// opens Monday's), so a month starts with the day that opens on the
    /// evening before the 1st, as OANDA's and TradingView's months do.
    #[test]
    fn forex_months_follow_the_trading_day() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        // Sunday 28 Feb 2027, 17:00 New York (22:00 UTC): Monday 1 March's day.
        let sunday = forex_date(ms("2027-02-28T22:00:00Z"));
        assert_eq!(sunday, days_from_date(Date::constant(2027, 3, 1)) * DAY);
        assert_eq!(
            calendar_bucket(sunday, tf("1M")),
            days_from_date(Date::constant(2027, 3, 1)) * DAY
        );
        // Thursday 25 Feb 17:00 New York opens Friday 26 Feb: February's.
        let friday = forex_date(ms("2027-02-25T22:00:00Z"));
        assert_eq!(
            calendar_bucket(friday, tf("1M")),
            days_from_date(Date::constant(2027, 2, 1)) * DAY
        );
        // In summer time too: Tuesday 31 Aug 2027, 17:00 New York (21:00
        // UTC) opens Wednesday 1 September.
        let sep = forex_date(ms("2027-08-31T21:00:00Z"));
        assert_eq!(
            calendar_bucket(sep, tf("1M")),
            days_from_date(Date::constant(2027, 9, 1)) * DAY
        );
    }

    /// A fetch that begins inside a period: that period is left out until
    /// older history arrives, never built from its last days alone.
    #[test]
    fn whole_periods_leave_out_a_cut_off_first_one() {
        let utc = TimeZone::UTC;
        let day = |y: i16, m: i8, d: i8| days_from_date(Date::constant(y, m, d)) * DAY;
        let days =
            |from: i64, n: i64| -> Vec<Bar> { (0..n).map(|i| bar(from + i * DAY, 1.0, 1.0, 1.0, 1.0, 1.0)).collect() };
        // Crypto from 17 Jan: January is cut off; from 1 Feb it's whole.
        let cut = days(day(2025, 1, 17), 60);
        let kept = whole_periods(&cut, tf("1M"), &utc, Day::Midnight);
        assert_eq!(kept[0].time, day(2025, 2, 1));
        let whole = days(day(2025, 2, 1), 60);
        assert_eq!(whole_periods(&whole, tf("1M"), &utc, Day::Midnight).len(), 60);
        // Weeks: from a Wednesday, the next Monday.
        let kept = whole_periods(&cut, tf("1W"), &utc, Day::Midnight);
        assert_eq!(kept[0].time, day(2025, 1, 20));
        // Quarters: from 17 Jan, April.
        let long = days(day(2025, 1, 17), 200);
        let kept = whole_periods(&long, tf("3M"), &utc, Day::Midnight);
        assert_eq!(kept[0].time, day(2025, 4, 1));
        // One period only (a new listing): kept as it is.
        assert_eq!(whole_periods(&cut[..10], tf("1M"), &utc, Day::Midnight).len(), 10);
        // A stock's month starting Monday 3 Feb 2025 (1 and 2 Feb were a
        // weekend) is whole; one starting Tuesday 4 Feb isn't.
        let weekdays = |from: i64, n: usize| -> Vec<Bar> {
            (0..)
                .map(|i| from + i * DAY)
                .filter(|t| (t / DAY + 3).rem_euclid(7) < 5)
                .take(n)
                .map(|t| bar(t, 1.0, 1.0, 1.0, 1.0, 1.0))
                .collect()
        };
        let stock = weekdays(day(2025, 2, 3), 60);
        assert_eq!(whole_periods(&stock, tf("1M"), &utc, Day::FirstBar).len(), 60);
        let stock = weekdays(day(2025, 2, 4), 60);
        assert_eq!(
            whole_periods(&stock, tf("1M"), &utc, Day::FirstBar)[0].time,
            day(2025, 3, 3)
        );
        // A stock's week from Monday is whole.
        assert_eq!(whole_periods(&stock[4..], tf("1W"), &utc, Day::FirstBar).len(), 56);
        // Crypto 4h from hours starting 02:00: from 04:00; from 00:00, all.
        let hour = 3_600_000;
        let hours =
            |from: i64| -> Vec<Bar> { (0..48).map(|i| bar(from + i * hour, 1.0, 1.0, 1.0, 1.0, 1.0)).collect() };
        let h = hours(day(2025, 1, 1) + 2 * hour);
        assert_eq!(
            whole_periods(&h, tf("4h"), &utc, Day::Midnight)[0].time,
            day(2025, 1, 1) + 4 * hour
        );
        assert_eq!(
            whole_periods(&hours(day(2025, 1, 1)), tf("4h"), &utc, Day::Midnight).len(),
            48
        );
        // A stock's hours from mid-session: its grid starts the next day.
        let ny = TimeZone::get("America/New_York").unwrap();
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let session =
            |d: &str| -> Vec<Bar> { (0..7).map(|i| bar(ms(d) + i * hour, 1.0, 1.0, 1.0, 1.0, 1.0)).collect() };
        let mut s = session("2025-01-06T16:30:00Z")[2..].to_vec();
        s.extend(session("2025-01-07T14:30:00Z"));
        let kept = whole_periods(&s, tf("2h"), &ny, Day::FirstBar);
        assert_eq!(kept[0].time, ms("2025-01-07T14:30:00Z"));
    }

    /// A US stock's night opens the next trading day's bars, counted from
    /// 20:00 New York even when the first trade came at 21:00; without
    /// nights every bar is where it was.
    #[test]
    fn a_us_night_is_the_next_days() {
        let ny = TimeZone::get("America/New_York").unwrap();
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let hours = |from: &str, n: i64| -> Vec<Bar> {
            (0..n)
                .map(|i| bar(ms(from) + i * 3_600_000, 1.0, 1.0, 1.0, 1.0, 1.0))
                .collect()
        };
        // Tue 8 Dec 2026, 04:00 to 20:00, then the night from 21:00 and Wed.
        let mut b = hours("2026-12-08T09:00:00Z", 16);
        let plain = b.clone();
        b.extend(hours("2026-12-09T02:00:00Z", 23));
        let two: Vec<i64> = resample_on(&b, tf("2h"), &ny, Day::Us).iter().map(|b| b.time).collect();
        assert_eq!(two[7], ms("2026-12-08T23:00:00Z"));
        assert_eq!(two[8], ms("2026-12-09T01:00:00Z"), "20:00, holding 21:00's");
        assert_eq!(two[9], ms("2026-12-09T03:00:00Z"));
        assert!(
            two.contains(&ms("2026-12-09T09:00:00Z")),
            "the pre-market still opens one"
        );
        assert_eq!(
            resample_last_on(&b, tf("2h"), &ny, Day::Us),
            resample_on(&b, tf("2h"), &ny, Day::Us).pop()
        );
        for t in ["2h", "3h", "4h", "45m"] {
            assert_eq!(
                resample_on(&plain, tf(t), &ny, Day::Us),
                resample_on(&plain, tf(t), &ny, Day::FirstBar)
            );
        }
    }
}
