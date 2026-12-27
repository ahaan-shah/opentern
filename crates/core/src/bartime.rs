//! When bars really open and close. Daily and longer bars are stamped at
//! 00:00 UTC of their local date; scripts see their session's open and
//! close, as on TradingView.

use crate::calendar::{self, Market};
use crate::{Timeframe, Unit};

pub const DAY: i64 = 86_400_000;

pub fn date_of(day: i64) -> jiff::civil::Date {
    jiff::civil::date(1970, 1, 1)
        .checked_add(jiff::Span::new().days(day.clamp(-700_000, 2_900_000)))
        .unwrap_or(jiff::civil::date(1970, 1, 1))
}

pub fn days_to(d: jiff::civil::Date) -> i64 {
    jiff::civil::date(1970, 1, 1)
        .until(d)
        .map_or(0, |s| s.get_days() as i64)
}

/// Local midnight of a day, as UTC ms.
pub fn midnight(day: i64, tz: &jiff::tz::TimeZone) -> i64 {
    date_of(day)
        .to_zoned(tz.clone())
        .map_or(day * DAY, |z| z.timestamp().as_millisecond())
}

/// The local date of a `tf` bar stamped `t`, as days since 1970.
pub fn day_of(tf: Timeframe, t: i64, tz: &jiff::tz::TimeZone) -> i64 {
    if !tf.is_intraday() {
        return t.div_euclid(DAY);
    }
    local_day(t, tz)
}

/// Forex's trading day ends at 17:00 New York: 7 hours before midnight.
const FOREX_SHIFT: i64 = 7 * 3_600_000;

fn new_york() -> jiff::tz::TimeZone {
    jiff::tz::TimeZone::get("America/New_York").unwrap_or(jiff::tz::TimeZone::UTC)
}

/// The forex trading day `t` is in (days since 1970): the one that opens
/// at 17:00 New York the evening before (Sunday 17:00 is Monday's).
pub fn forex_day(t: i64) -> i64 {
    local_day(t + FOREX_SHIFT, &new_york())
}

/// When forex trading day `day` opens: 17:00 New York the evening before.
/// New York changes its clocks at 02:00, never between 17:00 and midnight.
pub fn forex_day_open(day: i64) -> i64 {
    midnight(day, &new_york()) - FOREX_SHIFT
}

/// Whether a symbol's intraday bars are counted from 17:00 New York sharp
/// (currency pairs and OANDA's CFDs, which OANDA itself aligns there),
/// rather than from each day's first bar (futures reopen at 18:00, ICE's
/// later). The first bar can't be trusted for pairs: Yahoo has none on
/// Sunday evening, so Monday's came at midnight UTC and moved the whole
/// day's 4h bars two hours off (issue #119).
pub fn forex_grid(prefix: &str, kind: crate::AssetKind) -> bool {
    matches!(prefix, "FX" | "OANDA") || kind == crate::AssetKind::Forex
}

pub fn local_day(t: i64, tz: &jiff::tz::TimeZone) -> i64 {
    match jiff::Timestamp::from_millisecond(t) {
        Ok(ts) => days_to(ts.to_zoned(tz.clone()).date()),
        Err(_) => t.div_euclid(DAY),
    }
}

/// The first weekday of the several-day bar (2D, 5D) that weekday `day` is
/// in, and of the next one. Those of a market closed at weekends hold that
/// many weekdays, counted from 1970 (as `opentern_data::resample` builds
/// them).
pub fn weekdays_of(day: i64, count: i64) -> (i64, i64) {
    // 1970-01-01 was a Thursday: count from Monday 1969-12-29.
    let (week, dow) = ((day + 3).div_euclid(7), (day + 3).rem_euclid(7));
    let first = (week * 5 + dow.min(4)).div_euclid(count) * count;
    let at = |n: i64| n.div_euclid(5) * 7 + n.rem_euclid(5) - 3;
    (at(first), at(first + count))
}

/// The local days a daily-or-longer bar stamped `t` covers.
fn days_in(tf: Timeframe, t: i64, market: Market) -> (i64, i64) {
    let first = t.div_euclid(DAY);
    let n = tf.count.max(1) as i64;
    let last = match tf.unit {
        Unit::Week => first + 7 * n,
        Unit::Month => days_to(
            date_of(first)
                .checked_add(jiff::Span::new().months(n))
                .unwrap_or(date_of(first)),
        ),
        _ if n > 1 && market != Market::Crypto => weekdays_of(first, n).1,
        _ => first + n,
    };
    (first, last)
}

/// When a `tf` bar stamped `t` opens: forex's and most futures' days the
/// evening before.
pub fn bar_opens(tf: Timeframe, t: i64, tz: &jiff::tz::TimeZone, market: Market) -> i64 {
    if tf.is_intraday() || t.rem_euclid(DAY) != 0 {
        return t;
    }
    let (first, last) = days_in(tf, t, market);
    for d in first..last.min(first + 12) {
        if let Some((open, _)) = hours_on(market, d) {
            return open;
        }
    }
    midnight(first, tz)
}

/// When a `tf` bar stamped `t` closes: the moment nothing can change it any
/// more. That's the last its market trades inside it (a stock's "D" bar ends
/// at 16:00, not midnight; a week at Friday's close, or Thursday's when
/// Friday is a holiday), and no later than its trading day, where the next
/// bar starts. `ext`: the bars have US stocks' extended hours (daily and
/// longer ones never do).
pub fn bar_closes(tf: Timeframe, t: i64, tz: &jiff::tz::TimeZone, market: Market, ext: bool) -> i64 {
    let Some(ms) = tf.millis().filter(|_| tf.is_intraday()) else {
        let (first, last) = days_in(tf, t, market);
        let hours = (first.max(last - 400)..last).rev().find_map(|d| hours_on(market, d));
        return hours.map_or_else(|| midnight(last, tz), |(_, close)| close);
    };
    let end = t + ms;
    let day = match market {
        // No session to end them, but their days start at midnight.
        Market::Crypto | Market::Other => {
            return if ms < 60 * 60_000 {
                end
            } else {
                end.min(midnight(local_day(t, tz) + 1, tz))
            };
        }
        _ => local_day_in(market, t),
    };
    let Some((_, close)) = hours_on(market, day) else {
        return end;
    };
    let shut = match market {
        Market::Us if ext || t >= close => close + calendar::AFTER_HOURS,
        _ => close,
    };
    let end = if shut > t { end.min(shut) } else { end };
    // Ending in a break: at its start.
    breaks_on(market, day)
        .and_then(|(from, to)| (from > t && end > from && end <= to).then_some(from))
        .unwrap_or(end)
}

/// The local days a daily-or-longer bar stamped `t` covers.
fn old_days_in(tf: Timeframe, t: i64) -> (i64, i64) {
    let first = t.div_euclid(DAY);
    let n = tf.count.max(1) as i64;
    let last = match tf.unit {
        Unit::Week => first + 7 * n,
        Unit::Month => days_to(
            date_of(first)
                .checked_add(jiff::Span::new().months(n))
                .unwrap_or(date_of(first)),
        ),
        _ => first + n,
    };
    (first, last)
}

/// When a `tf` bar stamped `t` opens.
pub fn open_in(tf: Timeframe, t: i64, tz: &jiff::tz::TimeZone, market: Market) -> i64 {
    if tf.is_intraday() || t.rem_euclid(DAY) != 0 {
        return t;
    }
    let (first, last) = old_days_in(tf, t);
    for d in first..last.min(first + 12) {
        if let Some((open, _)) = session_on(market, d) {
            return open;
        }
    }
    midnight(first, tz)
}

/// When a `tf` bar stamped `t` closes: no later than the session it's in,
/// and for daily and longer bars, with their last session (a stock's "D"
/// bar ends at 16:00, not midnight).
pub fn close_in(tf: Timeframe, t: i64, tz: &jiff::tz::TimeZone, market: Market) -> i64 {
    if let Some(ms) = tf.millis().filter(|_| tf.is_intraday()) {
        let end = t + ms;
        return match session_on(market, local_day_in(market, t)) {
            Some((_, close)) if close > t && close < end => close,
            _ => end,
        };
    }
    let (first, last) = old_days_in(tf, t);
    let (start, end) = (midnight(first, tz), midnight(last, tz));
    remember(&CLOSES, (market, start, end), || {
        calendar::last_close_in(market, start, end)
    })
    .unwrap_or(end)
}

type Remembered<K, T> = std::cell::RefCell<std::collections::HashMap<K, T>>;
type Memo<K, T> = std::thread::LocalKey<Remembered<K, T>>;

thread_local! {
    static SESSIONS: Remembered<(Market, i64), Option<(i64, i64)>> = Default::default();
    static CLOSES: Remembered<(Market, i64, i64), Option<i64>> = Default::default();
    static HOURS: Remembered<(Market, i64), Option<(i64, i64)>> = Default::default();
    static BREAKS: Remembered<(Market, i64), Option<(i64, i64)>> = Default::default();
}

/// Calendar lookups build their year's holidays each time, and scripts ask
/// on every bar.
fn remember<K: std::hash::Hash + Eq, T: Copy>(memo: &'static Memo<K, T>, k: K, f: impl FnOnce() -> T) -> T {
    memo.with(|m| {
        if let Some(v) = m.borrow().get(&k) {
            return *v;
        }
        let v = f();
        let mut m = m.borrow_mut();
        if m.len() > 20_000 {
            m.clear();
        }
        m.insert(k, v);
        v
    })
}

/// A local day's session, if the market has set hours and trades.
pub fn session_on(market: Market, day: i64) -> Option<(i64, i64)> {
    if !matches!(market, Market::Us | Market::India | Market::Exchange(_)) {
        return None;
    }
    remember(&SESSIONS, (market, day), || {
        calendar::session_times(market, date_of(day))
    })
}

/// When trading day `day` opens and closes: any market's with set hours,
/// forex and futures included (the evening before to that afternoon).
pub fn hours_on(market: Market, day: i64) -> Option<(i64, i64)> {
    if matches!(market, Market::Crypto | Market::Other) {
        return None;
    }
    remember(&HOURS, (market, day), || {
        let w = calendar::windows_on(market, date_of(day));
        Some((w.first()?.0, w.last()?.1))
    })
}

/// The break in trading day `day`, if the market has one.
fn breaks_on(market: Market, day: i64) -> Option<(i64, i64)> {
    remember(&BREAKS, (market, day), || {
        match calendar::windows_on(market, date_of(day))[..] {
            [(_, from), (to, _), ..] => Some((from, to)),
            _ => None,
        }
    })
}

/// The local trading day `t` is in. US stocks' starts at 20:00 the evening
/// before, with their night.
pub fn local_day_in(market: Market, t: i64) -> i64 {
    let t = t + calendar::evening(market);
    match market {
        Market::Us | Market::India | Market::Exchange(_) => local_day(t, &market.tz()),
        Market::Forex | Market::Futures(_) => forex_day(t),
        _ => t.div_euclid(DAY),
    }
}

/// The trading day (days since 1970) `t` is in, `tz` the symbol's own
/// zone: forex's and futures' begin the evening before, as US stocks'
/// nights do.
pub fn trading_day(market: Market, t: i64, tz: &jiff::tz::TimeZone) -> i64 {
    match market.opens_evening() {
        true => forex_day(t),
        false => local_day(t + calendar::evening(market), tz),
    }
}

/// The market from an exchange prefix and a `syminfo.type`-style kind.
pub fn market_of(prefix: &str, kind: &str) -> Market {
    use crate::AssetKind;
    let kind = match kind {
        "crypto" => AssetKind::Crypto,
        "forex" => AssetKind::Forex,
        "fund" => AssetKind::Fund,
        "index" => AssetKind::Index,
        "futures" => AssetKind::Futures,
        _ => AssetKind::Stock,
    };
    Market::from_parts(prefix, kind)
}
