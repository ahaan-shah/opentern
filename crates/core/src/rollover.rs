//! When a continuous future moves on to its next contract, for the chart's
//! "R" markers. Only the stock index futures: they expire on the third
//! Friday of March, June, September and December, and Yahoo's front month
//! (our bars) is the next contract from the Monday after (checked against
//! the contracts themselves on 21 Dec 2026). The commodities each keep a
//! schedule of their own.

use jiff::civil::{Date, Weekday, date};
use jiff::tz::TimeZone;

/// One move to the next contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rollover {
    /// The new contract's first day, at 00:00 UTC (as daily bars are).
    pub time: i64,
    /// The contracts: "ESZ26" and "ESH27".
    pub from: String,
    pub to: String,
}

const QUARTERS: [(i8, char); 4] = [(3, 'H'), (6, 'M'), (9, 'U'), (12, 'Z')];

fn root(id: &str) -> Option<&'static str> {
    Some(match id {
        crate::ES_FUTURES => "ES",
        crate::NQ_FUTURES => "NQ",
        crate::YM_FUTURES => "YM",
        crate::RTY_FUTURES => "RTY",
        _ => return None,
    })
}

fn day(t: i64) -> Option<Date> {
    Some(
        jiff::Timestamp::from_millisecond(t)
            .ok()?
            .to_zoned(TimeZone::UTC)
            .date(),
    )
}

/// The rollovers of `id` from `start` to `end` (ms), oldest first; none for
/// a symbol whose schedule isn't known.
pub fn rollovers(id: &str, start: i64, end: i64) -> Vec<Rollover> {
    let (Some(root), Some(a), Some(b)) = (root(id), day(start), day(end)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for year in a.year()..=b.year() {
        for (k, (month, code)) in QUARTERS.into_iter().enumerate() {
            let monday = date(year, month, 1)
                .nth_weekday_of_month(3, Weekday::Friday)
                .and_then(|d| d.checked_add(jiff::Span::new().days(3)));
            let Some(time) = monday.ok().and_then(|d| d.to_zoned(TimeZone::UTC).ok()) else {
                continue;
            };
            let time = time.timestamp().as_millisecond();
            if time < start || time > end {
                continue;
            }
            let (_, next) = QUARTERS[(k + 1) % 4];
            let next_year = if k == 3 { year + 1 } else { year };
            out.push(Rollover {
                time,
                from: format!("{root}{code}{:02}", year.rem_euclid(100)),
                to: format!("{root}{next}{:02}", next_year.rem_euclid(100)),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_futures_roll_after_the_third_friday() {
        let at = |y, m, d| {
            let z = date(y, m, d).to_zoned(TimeZone::UTC).unwrap();
            z.timestamp().as_millisecond()
        };
        let r = rollovers(crate::ES_FUTURES, at(2026, 1, 1), at(2027, 4, 1));
        let days: Vec<i64> = r.iter().map(|r| r.time).collect();
        assert_eq!(
            days,
            [
                at(2026, 3, 23),
                at(2026, 6, 22),
                at(2026, 9, 21),
                at(2026, 12, 21),
                at(2027, 3, 22)
            ]
        );
        assert_eq!((r[3].from.as_str(), r[3].to.as_str()), ("ESZ26", "ESH27"));
        assert_eq!((r[4].from.as_str(), r[4].to.as_str()), ("ESH27", "ESM27"));
        assert!(rollovers("COMEX:GC1!", at(2026, 1, 1), at(2027, 4, 1)).is_empty());
    }
}
