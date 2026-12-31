//! When a continuous future moves on to its next contract, for the chart's
//! "R" markers. Our bars are Yahoo's front month, which is the next contract
//! from the first business day after the old one's last trading day, so each
//! rule here is the exchange's own for that last day.
//!
//! Only futures whose dates were checked against Yahoo's bars (31 Dec 2026):
//! a wrong mark is worse than none. The rules' sources, what was checked and
//! why gold and the others are missing: `docs/notes/alerts.md` → Rollovers.

use jiff::civil::{Date, Weekday, date};
use jiff::tz::TimeZone;

use crate::calendar::{self, Market};

/// One move to the next contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rollover {
    /// The new contract's first day, at 00:00 UTC (as daily bars are).
    pub time: i64,
    /// The contracts: "ESZ26" and "ESH27".
    pub from: String,
    pub to: String,
}

/// The delivery months' letters, January first.
const CODES: [char; 12] = ['F', 'G', 'H', 'J', 'K', 'M', 'N', 'Q', 'U', 'V', 'X', 'Z'];

const EVERY_MONTH: &[i8] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
const QUARTERS: &[i8] = &[3, 6, 9, 12];

/// A contract's last trading day, from its delivery month.
#[derive(Clone, Copy)]
enum Last {
    /// The third Friday.
    ThirdFriday,
    /// The business day before the 15th.
    BeforeThe15th,
    /// The nth last business day of the delivery month (1 = the last).
    OfMonth(usize),
    /// The same, of the month before it.
    OfMonthBefore(usize),
    /// The third business day before the 25th of the month before; before
    /// the last business day ahead of it when the 25th isn't one.
    BeforeThe25th,
}

impl Last {
    fn day(self, year: i16, month: i8) -> Option<Date> {
        let before = || date(year, month, 1).yesterday().ok();
        match self {
            Last::ThirdFriday => date(year, month, 1).nth_weekday_of_month(3, Weekday::Friday).ok(),
            Last::BeforeThe15th => back(date(year, month, 14), 1),
            Last::OfMonth(n) => back(date(year, month, 1).last_of_month(), n),
            Last::OfMonthBefore(n) => back(before()?, n),
            Last::BeforeThe25th => {
                let d = before()?;
                // The 25th, or the business day ahead of it, is the first.
                back(date(d.year(), d.month(), 25), 4)
            }
        }
    }
}

/// CME's and ICE's farm, metal and energy futures keep New York's holidays.
fn business_day(d: Date) -> bool {
    !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) && calendar::holiday(Market::Us, d).is_none()
}

/// The nth business day counting back from `d`, which counts when it is one.
fn back(mut d: Date, n: usize) -> Option<Date> {
    let mut left = n;
    loop {
        if business_day(d) {
            left = left.saturating_sub(1);
            if left == 0 {
                return Some(d);
            }
        }
        d = d.yesterday().ok()?;
    }
}

/// The first business day after `d`.
fn next(d: Date) -> Option<Date> {
    let mut d = d.tomorrow().ok()?;
    while !business_day(d) {
        d = d.tomorrow().ok()?;
    }
    Some(d)
}

/// A future's contracts: its root, the delivery months and their last day.
fn contracts(id: &str) -> Option<(&'static str, &'static [i8], Last)> {
    Some(match id {
        crate::ES_FUTURES => ("ES", QUARTERS, Last::ThirdFriday),
        crate::NQ_FUTURES => ("NQ", QUARTERS, Last::ThirdFriday),
        crate::YM_FUTURES => ("YM", QUARTERS, Last::ThirdFriday),
        crate::RTY_FUTURES => ("RTY", QUARTERS, Last::ThirdFriday),
        "NYMEX:CL1!" => ("CL", EVERY_MONTH, Last::BeforeThe25th),
        "NYMEX:NG1!" => ("NG", EVERY_MONTH, Last::OfMonthBefore(3)),
        "CBOT:ZC1!" => ("ZC", &[3, 5, 7, 9, 12], Last::BeforeThe15th),
        "CBOT:ZW1!" => ("ZW", &[3, 5, 7, 9, 12], Last::BeforeThe15th),
        "ICEUS:KC1!" => ("KC", &[3, 5, 7, 9, 12], Last::OfMonth(9)),
        "ICEUS:SB1!" => ("SB", &[3, 5, 7, 10], Last::OfMonthBefore(1)),
        "ICEUS:CC1!" => ("CC", &[3, 5, 7, 9, 12], Last::OfMonth(12)),
        "ICEUS:CT1!" => ("CT", &[3, 5, 7, 10, 12], Last::OfMonth(17)),
        "CME:LE1!" => ("LE", &[2, 4, 6, 8, 10, 12], Last::OfMonth(1)),
        _ => return None,
    })
}

/// The next contract's first day.
fn first_day(last: Last, year: i16, month: i8) -> Option<i64> {
    let d = last.day(year, month)?;
    let d = match last {
        // The index futures trade on New York's holidays, if not for long.
        Last::ThirdFriday => d.checked_add(jiff::Span::new().days(3)).ok()?,
        _ => next(d)?,
    };
    Some(d.to_zoned(TimeZone::UTC).ok()?.timestamp().as_millisecond())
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
    let (Some((root, months, last)), Some(a), Some(b)) = (contracts(id), day(start), day(end)) else {
        return Vec::new();
    };
    let name = |year: i16, month: i8| format!("{root}{}{:02}", CODES[month as usize - 1], year.rem_euclid(100));
    let mut out = Vec::new();
    // December's live cattle moves on in January, and January's crude oil
    // in December.
    for year in a.year().saturating_sub(1)..=b.year().saturating_add(1) {
        for (k, &month) in months.iter().enumerate() {
            let Some(time) = first_day(last, year, month).filter(|t| (start..=end).contains(t)) else {
                continue;
            };
            let to = match months.get(k + 1) {
                Some(&m) => name(year, m),
                None => name(year + 1, months[0]),
            };
            out.push(Rollover {
                time,
                from: name(year, month),
                to,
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
    }

    fn moves(id: &str, from: Date, to: Date) -> Vec<(String, String)> {
        let at = |d: Date| d.to_zoned(TimeZone::UTC).unwrap().timestamp().as_millisecond();
        rollovers(id, at(from), at(to))
            .into_iter()
            .map(|r| (day(r.time).unwrap().to_string(), format!("{} {}", r.from, r.to)))
            .collect()
    }

    /// Days Yahoo's own bars moved to the next contract on.
    #[test]
    fn commodities_roll_after_their_last_trading_day() {
        let year = (date(2026, 1, 1), date(2026, 12, 31));
        let cases: [(&str, &[&str]); 9] = [
            // Christmas Day is the 25th: counted from the 24th.
            ("NYMEX:CL1!", &["2026-10-21", "2026-11-23", "2026-12-22"]),
            // Thanksgiving isn't a business day, the Friday after is.
            ("NYMEX:NG1!", &["2026-10-29", "2026-11-27", "2026-12-30"]),
            ("CBOT:ZC1!", &["2026-07-15", "2026-09-15", "2026-12-15"]),
            ("CBOT:ZW1!", &["2026-07-15", "2026-09-15", "2026-12-15"]),
            ("ICEUS:KC1!", &["2026-05-19", "2026-07-22", "2026-09-21", "2026-12-21"]),
            ("ICEUS:SB1!", &["2026-03-02", "2026-05-01", "2026-07-01", "2026-10-01"]),
            ("ICEUS:CC1!", &["2026-07-17", "2026-09-16", "2026-12-16"]),
            ("ICEUS:CT1!", &["2026-07-10", "2026-10-09", "2026-12-09"]),
            // The first of November is a Sunday.
            ("CME:LE1!", &["2026-07-01", "2026-09-01", "2026-11-02"]),
        ];
        for (id, want) in cases {
            let got: Vec<String> = moves(id, year.0, year.1).into_iter().map(|m| m.0).collect();
            assert!(
                got.ends_with(&want.iter().map(|d| d.to_string()).collect::<Vec<_>>()),
                "{id}: {got:?}"
            );
        }
    }

    #[test]
    fn a_rollover_names_both_contracts_over_the_new_year() {
        let one = |id, from, to| moves(id, from, to).into_iter().next().unwrap();
        let own = |a: &str, b: &str| (a.to_string(), b.to_string());
        // January's crude oil ends in December.
        assert_eq!(
            one("NYMEX:CL1!", date(2026, 12, 1), date(2026, 12, 31)),
            own("2026-12-22", "CLF27 CLG27")
        );
        assert_eq!(
            one("NYMEX:CL1!", date(2026, 11, 1), date(2026, 11, 30)),
            own("2026-11-23", "CLZ26 CLF27")
        );
        // December's cattle end on New Year's Eve.
        assert_eq!(
            one("CME:LE1!", date(2027, 1, 1), date(2027, 1, 31)),
            own("2027-01-04", "LEZ26 LEG27")
        );
        assert_eq!(
            one("ICEUS:SB1!", date(2026, 9, 1), date(2026, 12, 31)),
            own("2026-10-01", "SBV26 SBH27")
        );
    }

    /// Those whose dates couldn't be settled get no mark.
    #[test]
    fn a_future_without_a_checked_schedule_has_no_marks() {
        let marked: Vec<String> = crate::commodities()
            .into_iter()
            .map(|s| s.id)
            .filter(|id| !moves(id, date(2026, 1, 1), date(2027, 1, 1)).is_empty())
            .collect();
        assert_eq!(marked.len(), 9, "{marked:?}");
        for id in [
            "COMEX:GC1!",
            "NYMEX:RB1!",
            "CBOT:ZS1!",
            "ICEEUR:BRN1!",
            "BINANCE:BTCUSDT",
        ] {
            assert!(moves(id, date(2020, 1, 1), date(2027, 1, 1)).is_empty(), "{id}");
        }
    }
}
