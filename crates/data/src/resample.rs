//! Building one interval from another: 7m from 1m, 45m from 15m, 2D from
//! 1D. Intraday buckets restart at the first bar of each local day (00:00
//! for crypto, the session open for stocks), as TradingView does. Biquote
//! forex has a separate New York 17:00 session resampler. Other daily and
//! longer bars are stamped at 00:00 UTC of their exchange-local date.

use jiff::civil::{Date, Time, Weekday};
use jiff::tz::TimeZone;
use opentern_core::{Bar, Timeframe, Unit};
use std::sync::OnceLock;

const DAY: i64 = 86_400_000;

/// Folds `b` into `a` (a is earlier).
pub fn merge(a: &Bar, b: &Bar) -> Bar {
    Bar {
        time: a.time,
        open: a.open,
        high: a.high.max(b.high),
        low: a.low.min(b.low),
        close: b.close,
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

/// Intervals whose Biquote forex buckets follow the 17:00 New York open.
pub fn is_forex_session_timeframe(tf: Timeframe) -> bool {
    match tf.unit {
        Unit::Hour => matches!(tf.count, 2 | 3 | 4 | 6 | 8 | 12),
        Unit::Day | Unit::Week => tf.count == 1,
        _ => false,
    }
}

fn new_york() -> Result<&'static TimeZone, String> {
    static NY: OnceLock<Result<TimeZone, String>> = OnceLock::new();
    NY.get_or_init(|| TimeZone::get("America/New_York").map_err(|e| e.to_string()))
        .as_ref()
        .map_err(Clone::clone)
}

fn session_open(date: Date, ny: &TimeZone) -> Result<i64, String> {
    date.to_datetime(Time::constant(17, 0, 0, 0))
        .to_zoned(ny.clone())
        .map(|z| z.timestamp().as_millisecond())
        .map_err(|e| format!("Could not resolve the New York forex session open: {e}"))
}

fn sunday_offset(date: Date) -> i64 {
    match date.weekday() {
        Weekday::Sunday => 0,
        Weekday::Monday => 1,
        Weekday::Tuesday => 2,
        Weekday::Wednesday => 3,
        Weekday::Thursday => 4,
        Weekday::Friday => 5,
        Weekday::Saturday => 6,
    }
}

/// The New York-session bucket containing `t`, or an error if its timestamp
/// cannot be represented or the IANA timezone is unavailable. Intraday
/// offsets are elapsed-time offsets from that date's 17:00 open, so a DST
/// transition changes the UTC boundary without creating gaps or duplicates.
pub fn forex_session_bucket_start(t: i64, tf: Timeframe) -> Result<i64, String> {
    if !is_forex_session_timeframe(tf) {
        return Err(format!("{} is not a New York-session timeframe.", tf.label()));
    }
    let ny = new_york()?;
    let ts = jiff::Timestamp::from_millisecond(t).map_err(|e| format!("Invalid bar timestamp: {e}"))?;
    let local = ts.to_zoned(ny.clone());
    let date = local.date();
    let before_open = local.hour() < 17;

    match tf.unit {
        Unit::Hour => {
            let session_date = if before_open {
                date_from_days(days_from_date(date) - 1)
            } else {
                date
            };
            let open = session_open(session_date, ny)?;
            let len = tf
                .millis()
                .ok_or_else(|| format!("Invalid timeframe: {}", tf.label()))?;
            Ok(open + (t - open).div_euclid(len) * len)
        }
        Unit::Day => {
            let session_date = if before_open {
                date_from_days(days_from_date(date) - 1)
            } else {
                date
            };
            session_open(session_date, ny)
        }
        Unit::Week => {
            let mut sunday = days_from_date(date) - sunday_offset(date);
            if sunday == days_from_date(date) && before_open {
                sunday -= 7;
            }
            let epoch_sunday = days_from_date(Date::constant(1970, 1, 4));
            let weeks = (sunday - epoch_sunday).div_euclid(7);
            let start = epoch_sunday + weeks.div_euclid(tf.count as i64) * tf.count as i64 * 7;
            session_open(date_from_days(start), ny)
        }
        _ => Err(format!("{} is not a New York-session timeframe.", tf.label())),
    }
}

/// Resamples Biquote forex H1-or-shorter bars onto the New York 17:00
/// session grid. Bucket timestamps are the actual UTC instants of their
/// session opens, shared by history and live updates.
pub fn resample_forex_session(base: &[Bar], tf: Timeframe) -> Result<Vec<Bar>, String> {
    if !is_forex_session_timeframe(tf) {
        return Err(format!("{} is not a New York-session timeframe.", tf.label()));
    }
    let mut out: Vec<Bar> = Vec::new();
    let mut last_id = None;
    for b in base {
        let id = forex_session_bucket_start(b.time, tf)?;
        match out.last_mut() {
            Some(last) if last_id == Some(id) => *last = merge(last, b),
            _ => out.push(Bar { time: id, ..*b }),
        }
        last_id = Some(id);
    }
    Ok(out)
}

/// Recomputes the final New York-session bar using the exact history bucket
/// function, so a live H1 update merges into the matching historical bar.
pub fn resample_forex_session_last(base: &[Bar], tf: Timeframe) -> Result<Option<Bar>, String> {
    let Some(last) = base.last() else {
        return Ok(None);
    };
    let id = forex_session_bucket_start(last.time, tf)?;
    let mut start = base.len() - 1;
    while start > 0 && forex_session_bucket_start(base[start - 1].time, tf)? == id {
        start -= 1;
    }
    Ok(resample_forex_session(&base[start..], tf)?.pop())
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
    let mut out: Vec<Bar> = Vec::new();
    let len = tf.millis();
    let mut day = i64::MIN;
    let mut anchor = 0;
    let mut last_id = None;
    for b in base {
        let (id, stamp) = if tf.is_intraday() {
            let d = local_day(b.time, tz);
            if d != day {
                day = d;
                anchor = if round_the_clock {
                    local_midnight(b.time, tz)
                } else {
                    b.time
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

/// Recomputes just the last target bar from the tail of `base`: enough to
/// follow a live stream without resampling everything on each tick.
pub fn resample_last(base: &[Bar], tf: Timeframe, tz: &TimeZone) -> Option<Bar> {
    resample_last_at(base, tf, tz, false)
}

/// `resample_last` with `resample_at`'s `round_the_clock`.
pub fn resample_last_at(base: &[Bar], tf: Timeframe, tz: &TimeZone, round_the_clock: bool) -> Option<Bar> {
    let last = base.last()?;
    // For intraday targets, the bucket depends on the first bar of the
    // local day; for longer ones a bucket never spans more than a few
    // hundred base bars.
    let start = if tf.is_intraday() {
        let d = local_day(last.time, tz);
        let mut i = base.len() - 1;
        while i > 0 && local_day(base[i - 1].time, tz) == d {
            i -= 1;
        }
        i
    } else {
        let id = |t: i64| weekday_bucket(t, tf, round_the_clock).unwrap_or_else(|| calendar_bucket(t, tf));
        let key = id(last.time);
        let mut i = base.len() - 1;
        while i > 0 && id(base[i - 1].time) == key {
            i -= 1;
        }
        i
    };
    resample_at(&base[start..], tf, tz, round_the_clock).pop()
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
        (Unit::Month, _) => false,
        (Unit::Week, Unit::Week) => tf.count.is_multiple_of(b.count),
        (Unit::Week | Unit::Day, Unit::Day) => {
            let days = if tf.unit == Unit::Week { tf.count * 7 } else { tf.count };
            days % b.count == 0
        }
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

/// Stamps a daily-or-longer bar at 00:00 UTC of its local date in `tz`.
pub fn to_utc_midnight(t: i64, tz: &TimeZone) -> i64 {
    local_day(t, tz).saturating_mul(DAY)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(time: i64, o: f64, h: f64, l: f64, c: f64, v: f64) -> Bar {
        Bar {
            time,
            open: o,
            high: h,
            low: l,
            close: c,
            volume: v,
        }
    }

    fn tf(s: &str) -> Timeframe {
        Timeframe::parse(s).unwrap()
    }

    fn ms(s: &str) -> i64 {
        s.parse::<jiff::Timestamp>().unwrap().as_millisecond()
    }

    #[test]
    fn forex_four_hour_buckets_follow_new_york_open_in_winter_and_summer() {
        assert_eq!(
            forex_session_bucket_start(ms("2026-01-16T05:59:00Z"), tf("4h")).unwrap(),
            ms("2026-01-16T02:00:00Z")
        );
        assert_eq!(
            forex_session_bucket_start(ms("2026-01-16T06:00:00Z"), tf("4h")).unwrap(),
            ms("2026-01-16T06:00:00Z")
        );
        assert_eq!(
            forex_session_bucket_start(ms("2026-07-16T04:59:00Z"), tf("4h")).unwrap(),
            ms("2026-07-16T01:00:00Z")
        );
        assert_eq!(
            forex_session_bucket_start(ms("2026-07-16T05:00:00Z"), tf("4h")).unwrap(),
            ms("2026-07-16T05:00:00Z")
        );
    }

    #[test]
    fn every_supported_forex_hour_interval_uses_its_session_open_offset() {
        let open = ms("2026-01-15T22:00:00Z");
        for label in ["2h", "3h", "4h", "6h", "8h", "12h"] {
            let tf = tf(label);
            let len = tf.millis().unwrap();
            assert_eq!(forex_session_bucket_start(open, tf).unwrap(), open, "{label}");
            assert_eq!(forex_session_bucket_start(open + len - 1, tf).unwrap(), open, "{label}");
            assert_eq!(
                forex_session_bucket_start(open + len, tf).unwrap(),
                open + len,
                "{label}"
            );
        }
    }

    #[test]
    fn forex_four_hour_buckets_handle_us_dst_transition_weekends() {
        // US spring-forward: 17:00 EST Saturday is 22:00Z. The next
        // 4-hour boundaries remain elapsed-time offsets through the jump.
        assert_eq!(
            forex_session_bucket_start(ms("2026-03-08T09:59:00Z"), tf("4h")).unwrap(),
            ms("2026-03-08T06:00:00Z")
        );
        assert_eq!(
            forex_session_bucket_start(ms("2026-03-08T10:00:00Z"), tf("4h")).unwrap(),
            ms("2026-03-08T10:00:00Z")
        );
        // US fall-back: the repeated 01:00 hour has two distinct UTC
        // instants; the second one is a real 4-hour bucket boundary.
        assert_eq!(
            forex_session_bucket_start(ms("2026-11-01T04:59:00Z"), tf("4h")).unwrap(),
            ms("2026-11-01T01:00:00Z")
        );
        assert_eq!(
            forex_session_bucket_start(ms("2026-11-01T05:00:00Z"), tf("4h")).unwrap(),
            ms("2026-11-01T05:00:00Z")
        );
    }

    #[test]
    fn forex_session_open_tracks_new_york_through_europe_dst_gaps() {
        let bucharest = TimeZone::get("Europe/Bucharest").unwrap();
        let cases = [
            ("2026-03-15T21:00:00Z", 23, 15),
            ("2026-03-29T21:00:00Z", 0, 30),
            ("2026-10-25T21:00:00Z", 23, 25),
            ("2026-11-01T22:00:00Z", 0, 2),
        ];
        for (utc, hour, day) in cases {
            let open = ms(utc);
            assert_eq!(forex_session_bucket_start(open, tf("1D")).unwrap(), open);
            let local = jiff::Timestamp::from_millisecond(open)
                .unwrap()
                .to_zoned(bucharest.clone());
            assert_eq!((local.hour(), local.day()), (hour, day), "{utc}");
        }
    }

    #[test]
    fn forex_daily_and_weekly_bars_start_at_the_seventeen_new_york_open() {
        assert_eq!(
            forex_session_bucket_start(ms("2026-01-15T21:59:00Z"), tf("1D")).unwrap(),
            ms("2026-01-14T22:00:00Z")
        );
        assert_eq!(
            forex_session_bucket_start(ms("2026-01-15T22:00:00Z"), tf("1D")).unwrap(),
            ms("2026-01-15T22:00:00Z")
        );
        assert_eq!(
            forex_session_bucket_start(ms("2026-01-20T15:00:00Z"), tf("1W")).unwrap(),
            ms("2026-01-18T22:00:00Z")
        );
        assert_eq!(
            forex_session_bucket_start(ms("2026-01-18T21:59:00Z"), tf("1W")).unwrap(),
            ms("2026-01-11T22:00:00Z")
        );
    }

    #[test]
    fn forex_live_tail_merges_with_the_matching_historical_bucket() {
        let base: Vec<Bar> = (0..5)
            .map(|i| {
                bar(
                    ms("2026-01-15T22:00:00Z") + i * 3_600_000,
                    i as f64,
                    i as f64 + 2.0,
                    i as f64,
                    i as f64 + 1.0,
                    1.0,
                )
            })
            .collect();
        let history = resample_forex_session(&base, tf("4h")).unwrap();
        assert_eq!(
            history.iter().map(|b| b.time).collect::<Vec<_>>(),
            vec![ms("2026-01-15T22:00:00Z"), ms("2026-01-16T02:00:00Z"),]
        );
        assert_eq!(
            resample_forex_session_last(&base, tf("4h")).unwrap(),
            history.last().copied()
        );

        let mut ticked = base.clone();
        let live = ticked.last_mut().unwrap();
        live.high = 12.0;
        live.close = 11.0;
        live.volume = 3.0;
        let history_after_tick = resample_forex_session(&ticked, tf("4h")).unwrap();
        assert_eq!(
            resample_forex_session_last(&ticked, tf("4h")).unwrap(),
            history_after_tick.last().copied()
        );
        assert_eq!(history_after_tick.last().unwrap().time, ms("2026-01-16T02:00:00Z"));
        assert_eq!(history_after_tick.last().unwrap().high, 12.0);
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
}
