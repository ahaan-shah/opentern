//! Economic releases for the Calendar: rate decisions, inflation, jobs and
//! growth, from the official published schedules (no network: listed here
//! like the exchange holidays, and updated as the next year's come out).
//!
//! Read on 4 Dec 2026 from:
//! - Fed (FOMC): federalreserve.gov/monetarypolicy/fomccalendars.htm. The
//!   statement is at 14:00 New York (the Fed's practice; the page gives
//!   only dates). No December 2027 meeting is listed yet.
//! - BLS (CPI, the jobs report): bls.gov/schedule/2026/12_sched.htm and
//!   bls.gov/schedule/2027/home.htm, 08:30 New York.
//! - BEA (GDP, PCE): bea.gov/news/schedule and /next-year, 08:30 New York.
//! - RBI (rate decision): rbi.org.in/Scripts/Annualpolicy.aspx, the
//!   2026-27 meetings (to February 2027); 10:00 India (the RBI's practice).
//! - ECB: ecb.europa.eu/press/calendars/mgcgc, decisions at 14:15
//!   Frankfurt (the ECB's practice).
//! - Bank of England: bankofengland.co.uk/monetary-policy/upcoming-mpc-dates,
//!   12:00 London (the Bank's practice).
//! - Bank of Japan: boj.or.jp/en/mopo/mpmsche_minu, the meeting's last day;
//!   no set time, so none is shown.
//!
//! Not listed (their calendars only load in a browser): India's CPI and
//! GDP (MOSPI), the euro area's flash inflation (Eurostat), UK CPI (ONS).

use crate::calendar::{Market, Venue};
use jiff::civil::{Date, Time, date};
use jiff::tz::TimeZone;

/// Whose economy a release is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Region {
    Us,
    India,
    Uk,
    Euro,
    Japan,
}

impl Region {
    /// The flag it shows (flag-icons' code).
    pub fn flag(self) -> &'static str {
        match self {
            Region::Us => "us",
            Region::India => "in",
            Region::Uk => "gb",
            Region::Euro => "eu",
            Region::Japan => "jp",
        }
    }

    /// Where its release times are kept.
    pub fn tz(self) -> TimeZone {
        let name = match self {
            Region::Us => "America/New_York",
            Region::India => "Asia/Kolkata",
            Region::Uk => "Europe/London",
            Region::Euro => "Europe/Berlin",
            Region::Japan => "Asia/Tokyo",
        };
        TimeZone::get(name).unwrap_or(TimeZone::UTC)
    }

    /// The economy that moves a market most: the US for US stocks, the
    /// euro area for Frankfurt and Paris. None where nothing is listed.
    pub fn of(m: Market) -> Option<Region> {
        Some(match m {
            Market::Us => Region::Us,
            Market::India => Region::India,
            Market::Exchange(Venue::London) => Region::Uk,
            Market::Exchange(Venue::Frankfurt | Venue::Paris) => Region::Euro,
            Market::Exchange(Venue::Tokyo) => Region::Japan,
            _ => return None,
        })
    }
}

/// One release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub region: Region,
    /// What it is ("CPI"), in English (the app translates it).
    pub name: &'static str,
    /// How much it usually moves markets: 1 (some) to 3 (a lot).
    pub impact: u8,
    /// The local day it comes out.
    pub day: Date,
    /// When, in ms UTC; None when the time isn't set (the Bank of Japan).
    pub at: Option<i64>,
}

/// (region, name, impact, date, local time as (h, m); (99, 0) = no time)
type Row = (Region, &'static str, u8, (i16, i8, i8), (i8, i8));

const FED: &str = "Fed rate decision";
const CPI: &str = "CPI";
const JOBS: &str = "Jobs report";
const GDP: &str = "GDP";
const PCE: &str = "PCE inflation";
const RBI: &str = "RBI rate decision";
const ECB: &str = "ECB rate decision";
const BOE: &str = "BoE rate decision";
const BOJ: &str = "BoJ rate decision";

/// Every release this file knows, by date.
const ROWS: &[Row] = &[
    // Fed (FOMC): the meeting's last day, 14:00 New York.
    (Region::Us, FED, 3, (2026, 12, 9), (14, 0)),
    (Region::Us, FED, 3, (2027, 1, 27), (14, 0)),
    (Region::Us, FED, 3, (2027, 3, 17), (14, 0)),
    (Region::Us, FED, 3, (2027, 4, 28), (14, 0)),
    (Region::Us, FED, 3, (2027, 6, 9), (14, 0)),
    (Region::Us, FED, 3, (2027, 7, 28), (14, 0)),
    (Region::Us, FED, 3, (2027, 9, 15), (14, 0)),
    (Region::Us, FED, 3, (2027, 10, 27), (14, 0)),
    (Region::Us, FED, 3, (2027, 11, 17), (14, 0)),
    // BLS CPI, 08:30.
    (Region::Us, CPI, 3, (2026, 12, 10), (8, 30)),
    (Region::Us, CPI, 3, (2027, 1, 13), (8, 30)),
    (Region::Us, CPI, 3, (2027, 2, 11), (8, 30)),
    (Region::Us, CPI, 3, (2027, 3, 10), (8, 30)),
    (Region::Us, CPI, 3, (2027, 4, 13), (8, 30)),
    (Region::Us, CPI, 3, (2027, 5, 12), (8, 30)),
    (Region::Us, CPI, 3, (2027, 6, 10), (8, 30)),
    (Region::Us, CPI, 3, (2027, 7, 14), (8, 30)),
    (Region::Us, CPI, 3, (2027, 8, 11), (8, 30)),
    (Region::Us, CPI, 3, (2027, 9, 14), (8, 30)),
    (Region::Us, CPI, 3, (2027, 10, 14), (8, 30)),
    (Region::Us, CPI, 3, (2027, 11, 10), (8, 30)),
    (Region::Us, CPI, 3, (2027, 12, 10), (8, 30)),
    // BLS Employment Situation, 08:30.
    (Region::Us, JOBS, 3, (2026, 12, 4), (8, 30)),
    (Region::Us, JOBS, 3, (2027, 1, 8), (8, 30)),
    (Region::Us, JOBS, 3, (2027, 2, 5), (8, 30)),
    (Region::Us, JOBS, 3, (2027, 3, 5), (8, 30)),
    (Region::Us, JOBS, 3, (2027, 4, 2), (8, 30)),
    (Region::Us, JOBS, 3, (2027, 5, 7), (8, 30)),
    (Region::Us, JOBS, 3, (2027, 6, 4), (8, 30)),
    (Region::Us, JOBS, 3, (2027, 7, 2), (8, 30)),
    (Region::Us, JOBS, 3, (2027, 8, 6), (8, 30)),
    (Region::Us, JOBS, 3, (2027, 9, 3), (8, 30)),
    (Region::Us, JOBS, 3, (2027, 10, 8), (8, 30)),
    (Region::Us, JOBS, 3, (2027, 11, 5), (8, 30)),
    (Region::Us, JOBS, 3, (2027, 12, 3), (8, 30)),
    // BEA GDP, 08:30: the advance estimate moves markets most.
    (Region::Us, GDP, 2, (2026, 12, 23), (8, 30)),
    (Region::Us, GDP, 3, (2027, 1, 28), (8, 30)),
    (Region::Us, GDP, 2, (2027, 2, 25), (8, 30)),
    (Region::Us, GDP, 2, (2027, 3, 31), (8, 30)),
    (Region::Us, GDP, 3, (2027, 4, 29), (8, 30)),
    (Region::Us, GDP, 2, (2027, 5, 27), (8, 30)),
    (Region::Us, GDP, 2, (2027, 6, 25), (8, 30)),
    (Region::Us, GDP, 3, (2027, 7, 29), (8, 30)),
    (Region::Us, GDP, 2, (2027, 8, 25), (8, 30)),
    (Region::Us, GDP, 2, (2027, 9, 30), (8, 30)),
    (Region::Us, GDP, 3, (2027, 10, 28), (8, 30)),
    (Region::Us, GDP, 2, (2027, 11, 24), (8, 30)),
    (Region::Us, GDP, 2, (2027, 12, 22), (8, 30)),
    // BEA Personal Income and Outlays (PCE), 08:30.
    (Region::Us, PCE, 2, (2026, 12, 23), (8, 30)),
    (Region::Us, PCE, 2, (2027, 1, 28), (8, 30)),
    (Region::Us, PCE, 2, (2027, 2, 25), (8, 30)),
    (Region::Us, PCE, 2, (2027, 3, 31), (8, 30)),
    (Region::Us, PCE, 2, (2027, 4, 29), (8, 30)),
    (Region::Us, PCE, 2, (2027, 5, 27), (8, 30)),
    (Region::Us, PCE, 2, (2027, 6, 25), (8, 30)),
    (Region::Us, PCE, 2, (2027, 7, 29), (8, 30)),
    (Region::Us, PCE, 2, (2027, 8, 25), (8, 30)),
    (Region::Us, PCE, 2, (2027, 9, 30), (8, 30)),
    (Region::Us, PCE, 2, (2027, 10, 28), (8, 30)),
    (Region::Us, PCE, 2, (2027, 11, 24), (8, 30)),
    (Region::Us, PCE, 2, (2027, 12, 22), (8, 30)),
    // RBI MPC (2026-27 schedule), 10:00 India.
    (Region::India, RBI, 3, (2026, 12, 4), (10, 0)),
    (Region::India, RBI, 3, (2027, 2, 5), (10, 0)),
    // ECB, 14:15 Frankfurt.
    (Region::Euro, ECB, 3, (2026, 12, 17), (14, 15)),
    (Region::Euro, ECB, 3, (2027, 2, 4), (14, 15)),
    (Region::Euro, ECB, 3, (2027, 3, 18), (14, 15)),
    (Region::Euro, ECB, 3, (2027, 4, 29), (14, 15)),
    (Region::Euro, ECB, 3, (2027, 6, 10), (14, 15)),
    (Region::Euro, ECB, 3, (2027, 7, 22), (14, 15)),
    (Region::Euro, ECB, 3, (2027, 9, 9), (14, 15)),
    (Region::Euro, ECB, 3, (2027, 10, 28), (14, 15)),
    (Region::Euro, ECB, 3, (2027, 12, 16), (14, 15)),
    // Bank of England MPC, 12:00 London.
    (Region::Uk, BOE, 3, (2026, 12, 17), (12, 0)),
    (Region::Uk, BOE, 3, (2027, 2, 4), (12, 0)),
    (Region::Uk, BOE, 3, (2027, 3, 18), (12, 0)),
    (Region::Uk, BOE, 3, (2027, 4, 29), (12, 0)),
    (Region::Uk, BOE, 3, (2027, 6, 17), (12, 0)),
    (Region::Uk, BOE, 3, (2027, 7, 29), (12, 0)),
    (Region::Uk, BOE, 3, (2027, 9, 16), (12, 0)),
    (Region::Uk, BOE, 3, (2027, 11, 4), (12, 0)),
    (Region::Uk, BOE, 3, (2027, 12, 16), (12, 0)),
    // Bank of Japan MPM: the last day, no set time.
    (Region::Japan, BOJ, 3, (2026, 12, 18), (99, 0)),
    (Region::Japan, BOJ, 3, (2027, 1, 22), (99, 0)),
    (Region::Japan, BOJ, 3, (2027, 3, 18), (99, 0)),
    (Region::Japan, BOJ, 3, (2027, 4, 28), (99, 0)),
    (Region::Japan, BOJ, 3, (2027, 6, 11), (99, 0)),
    (Region::Japan, BOJ, 3, (2027, 7, 22), (99, 0)),
    (Region::Japan, BOJ, 3, (2027, 9, 22), (99, 0)),
    (Region::Japan, BOJ, 3, (2027, 10, 29), (99, 0)),
    (Region::Japan, BOJ, 3, (2027, 12, 17), (99, 0)),
];

/// The releases of `regions` on local days `from` to `to` (inclusive, in
/// each region's own calendar), by time; untimed ones at the day's noon.
pub fn releases(regions: &[Region], from: Date, to: Date) -> Vec<Release> {
    let mut out: Vec<Release> = ROWS
        .iter()
        .filter(|r| regions.contains(&r.0))
        .filter_map(|&(region, name, impact, (y, m, d), (h, mi))| {
            let day = date(y, m, d);
            if day < from || day > to {
                return None;
            }
            let at = (h < 24)
                .then(|| day.to_datetime(Time::constant(h, mi, 0, 0)).to_zoned(region.tz()).ok())
                .flatten()
                .map(|z| z.timestamp().as_millisecond());
            Some(Release {
                region,
                name,
                impact,
                day,
                at,
            })
        })
        .collect();
    let noon = |r: &Release| {
        r.at.or_else(|| {
            r.day
                .to_datetime(Time::constant(12, 0, 0, 0))
                .to_zoned(r.region.tz())
                .ok()
                .map(|z| z.timestamp().as_millisecond())
        })
        .unwrap_or(0)
    };
    out.sort_by_key(|r| (noon(r), r.region.flag(), r.name));
    out
}

/// The last day this file has releases for (the Calendar says nothing
/// past it rather than imply a quiet stretch).
pub fn known_until() -> Date {
    ROWS.iter()
        .map(|r| date(r.3.0, r.3.1, r.3.2))
        .max()
        .unwrap_or(date(2026, 1, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_in_order_per_series_and_valid() {
        for w in ROWS.windows(2) {
            if w[0].0 == w[1].0 && w[0].1 == w[1].1 {
                assert!(w[0].3 < w[1].3, "{:?} before {:?}", w[0], w[1]);
            }
        }
        for r in ROWS {
            assert!(Date::new(r.3.0, r.3.1, r.3.2).is_ok(), "{r:?}");
            assert!(r.4.0 == 99 || (r.4.0 < 24 && r.4.1 < 60), "{r:?}");
            assert!((1..=3).contains(&r.2));
        }
    }

    #[test]
    fn times_are_kept_in_the_release_s_own_zone() {
        // CPI at 08:30 New York on 10 Dec 2026 (EST, UTC-5) is 13:30 UTC.
        let r = releases(&[Region::Us], date(2026, 12, 10), date(2026, 12, 10));
        let cpi = r.iter().find(|r| r.name == CPI).unwrap();
        let utc = jiff::Timestamp::from_millisecond(cpi.at.unwrap()).unwrap();
        assert_eq!(utc.to_string(), "2026-12-10T13:30:00Z");
        // And 08:30 in June (EDT, UTC-4) is 12:30 UTC.
        let r = releases(&[Region::Us], date(2027, 6, 10), date(2027, 6, 10));
        let utc = jiff::Timestamp::from_millisecond(r[0].at.unwrap()).unwrap();
        assert_eq!(utc.to_string(), "2027-06-10T12:30:00Z");
    }

    #[test]
    fn only_the_regions_asked_for_and_untimed_at_noon() {
        let r = releases(&[Region::Japan], date(2026, 12, 1), date(2026, 12, 31));
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].name, r[0].at), (BOJ, None));
        assert!(releases(&[], date(2026, 12, 1), date(2027, 12, 31)).is_empty());
        assert!(known_until() >= date(2027, 12, 1));
    }
}
