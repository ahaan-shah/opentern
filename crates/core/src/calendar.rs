//! When markets trade: regular sessions, weekends, holidays and early
//! closes. US holidays follow the NYSE's published rules (so they're right
//! for any year); Indian holidays are lunar and announced each year, so
//! they're listed (update `NSE_HOLIDAYS` when the exchange publishes the
//! next year's). Sessions outside the usual days or hours (Diwali's
//! Muhurat trading, special Saturday sessions) are in `NSE_SPECIAL`: add
//! each as the exchange announces it: Yahoo's bars skip some, and the app
//! builds their bars from its quote while they run (`opentern_data::yahoo`).
//! Forex trades Sunday 17:00 to Friday 17:00 New York time; futures keep
//! their exchange's hours (`Pit`); crypto never closes. When a bar ends is
//! worked out from all this in one place: `bartime::bar_closes`.

use crate::{AssetKind, Symbol};
use jiff::civil::{Date, Time, Weekday, date};
use jiff::tz::TimeZone;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Market {
    Crypto,
    Forex,
    /// CME Group's and ICE's futures, by what they trade.
    Futures(Pit),
    /// NYSE, NASDAQ, AMEX: 09:30–16:00 New York.
    Us,
    /// NSE, BSE: 09:15–15:30 India.
    India,
    /// Another stock exchange's regular hours, weekdays (its holidays and
    /// lunch breaks aren't kept).
    Exchange(Venue),
    /// Anything else: assumed open on weekdays.
    #[default]
    Other,
}

/// Futures by their trading hours (New York time). A trading day opens the
/// evening before for most: Monday's on Sunday at 18:00. Checked in Dec 2026
/// on 60 days of Yahoo's 5-minute bars.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pit {
    /// Stock indices, rates and currencies: 18:00 to 17:00.
    Financial,
    /// Metals and energy: the same, with their own holiday hours.
    Commodity,
    /// Grains and oilseeds: 20:00 to 08:45, then 09:30 to 14:20.
    Grains,
    /// Cattle and hogs: 09:30 to 14:05.
    Livestock,
    /// ICE's softs, each with its own hours.
    Coffee,
    Sugar,
    Cocoa,
    Cotton,
    Juice,
}

impl Pit {
    /// The contract's, from its exchange and ticker (`CBOT`, `ZC1!`; `ZCH2027`
    /// too). CME's coins trade round the clock, weekends included (since
    /// 2026), so they're crypto.
    fn market(exchange: &str, ticker: &str) -> Option<Market> {
        let root = ticker
            .trim_end_matches('!')
            .trim_end_matches(|c: char| c.is_ascii_digit());
        // A dated contract's month letter.
        let dated = !ticker.ends_with('!') && root.len() < ticker.len() && root.len() > 2;
        let root = if dated { &root[..root.len() - 1] } else { root };
        Some(Market::Futures(match (exchange, root) {
            ("CME", "BTC" | "MBT" | "ETH" | "MET" | "SOL" | "MSL" | "XRP" | "MXP") => return Some(Market::Crypto),
            ("CME", "LE" | "HE" | "GF") => Pit::Livestock,
            ("CBOT", "ZC" | "ZW" | "ZS" | "ZM" | "ZL" | "ZO" | "ZR" | "KE") => Pit::Grains,
            ("ICEUS", "KC") => Pit::Coffee,
            ("ICEUS", "SB") => Pit::Sugar,
            ("ICEUS", "CC") => Pit::Cocoa,
            ("ICEUS", "CT") => Pit::Cotton,
            ("ICEUS", "OJ") => Pit::Juice,
            ("COMEX" | "NYMEX" | "ICEEUR", _) => Pit::Commodity,
            ("CBOT" | "CME" | "CME_MINI" | "CBOT_MINI" | "ICEUS", _) => Pit::Financial,
            _ => return None,
        }))
    }

    /// Trading day `d`'s windows: (opens the evening before, open, close).
    /// Holidays as CME publishes them (Dec 2026): shut on New Year's Day,
    /// Good Friday and Christmas; on New York's other holidays the electronic
    /// markets stop at midday and the farm products stay shut.
    fn windows(self, d: Date) -> Vec<(bool, Hm, Hm)> {
        if matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) {
            return Vec::new();
        }
        let electronic = matches!(self, Pit::Financial | Pit::Commodity);
        let holiday = holiday(Market::Us, d);
        if holiday.is_some_and(|n| !electronic || matches!(n, "New Year's Day" | "Good Friday" | "Christmas Day")) {
            return Vec::new();
        }
        let early = us_early_closes(d.year()).contains(&d);
        let friday = d.weekday() == Weekday::Friday;
        let until = |usual: Hm| match self {
            Pit::Financial if holiday.is_some() => (13, 0),
            Pit::Financial if early => (13, 15),
            Pit::Commodity if holiday.is_some() => {
                if friday {
                    (13, 0)
                } else {
                    (14, 30)
                }
            }
            Pit::Commodity if early => {
                if d.month() == 12 {
                    (13, 45)
                } else {
                    (14, 45)
                }
            }
            Pit::Grains | Pit::Livestock if early => (13, 5),
            _ => usual,
        };
        match self {
            Pit::Financial | Pit::Commodity => vec![(true, (18, 0), until((17, 0)))],
            Pit::Grains => vec![(true, (20, 0), (8, 45)), (false, (9, 30), until((14, 20)))],
            Pit::Livestock => vec![(false, (9, 30), until((14, 5)))],
            Pit::Coffee => vec![(false, (4, 15), (13, 30))],
            Pit::Sugar => vec![(false, (3, 30), (13, 0))],
            Pit::Cocoa => vec![(false, (4, 45), (13, 30))],
            Pit::Cotton => vec![(true, (21, 0), (14, 20))],
            Pit::Juice => vec![(false, (8, 0), (14, 0))],
        }
    }
}

/// Stock exchanges whose indices Opentern lists (`crate::INDICES`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Venue {
    Tokyo,
    London,
    Frankfurt,
    Paris,
    Zurich,
    HongKong,
    Shanghai,
    Seoul,
    Taipei,
    Singapore,
    Sydney,
    Toronto,
    SaoPaulo,
}

impl Venue {
    /// Its trading days (`venue_days.rs`, made by
    /// `scripts/exchange-holidays.py`).
    pub fn days(self) -> &'static VenueDays {
        use crate::venue_days as v;
        match self {
            Venue::Tokyo => &v::TOKYO,
            Venue::London => &v::LONDON,
            Venue::Frankfurt => &v::FRANKFURT,
            Venue::Paris => &v::PARIS,
            Venue::Zurich => &v::ZURICH,
            Venue::HongKong => &v::HONGKONG,
            Venue::Shanghai => &v::SHANGHAI,
            Venue::Seoul => &v::SEOUL,
            Venue::Taipei => &v::TAIPEI,
            Venue::Singapore => &v::SINGAPORE,
            Venue::Sydney => &v::SYDNEY,
            Venue::Toronto => &v::TORONTO,
            Venue::SaoPaulo => &v::SAOPAULO,
        }
    }

    /// The exchange's name and where it is.
    pub fn name(self) -> (&'static str, &'static str) {
        match self {
            Venue::Tokyo => ("Japan Exchange Group", "Tokyo"),
            Venue::London => ("London Stock Exchange", "London"),
            Venue::Frankfurt => ("Xetra", "Frankfurt"),
            Venue::Paris => ("Euronext Paris", "Paris"),
            Venue::Zurich => ("SIX Swiss Exchange", "Zurich"),
            Venue::HongKong => ("Hong Kong Exchanges", "Hong Kong"),
            Venue::Shanghai => ("Shanghai Stock Exchange", "Shanghai"),
            Venue::Seoul => ("Korea Exchange", "Seoul"),
            Venue::Taipei => ("Taiwan Stock Exchange", "Taipei"),
            Venue::Singapore => ("Singapore Exchange", "Singapore"),
            Venue::Sydney => ("ASX", "Sydney"),
            Venue::Toronto => ("Toronto Stock Exchange", "Toronto"),
            Venue::SaoPaulo => ("B3", "São Paulo"),
        }
    }

    /// The hours on local date `d` if it trades: (open, close, lunch).
    /// Unknown years (past `until`): weekdays at the regular hours.
    fn day(self, d: Date) -> Option<DayHours> {
        let v = self.days();
        let key = (d.year(), d.month(), d.day());
        if let Ok(i) = v.special.binary_search_by(|x| (x.0, x.1, x.2).cmp(&key)) {
            let x = v.special[i];
            return Some((x.3, x.4, x.5));
        }
        if matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) || self.holiday(d).is_some() {
            return None;
        }
        Some(self.regular(d))
    }

    /// The usual hours on local date `d`. B3 follows New York's clock: it
    /// closes at 17:00 while the US is on summer time, 18:00 otherwise.
    fn regular(self, d: Date) -> DayHours {
        let v = self.days();
        if self == Venue::SaoPaulo && us_summer(d) {
            return (v.open, (17, 0), v.lunch);
        }
        (v.open, v.close, v.lunch)
    }

    /// The holiday on `d`, if the exchange is shut for one ("" = unnamed).
    fn holiday(self, d: Date) -> Option<&'static str> {
        let key = (d.year(), d.month(), d.day());
        let h = self.days().holidays;
        h.binary_search_by(|x| (x.0, x.1, x.2).cmp(&key)).ok().map(|i| h[i].3)
    }
}

/// An exchange's trading days: regular hours (local), lunch break, the
/// holidays and the days with other hours, known until `until`.
pub struct VenueDays {
    pub tz: &'static str,
    pub open: Hm,
    pub close: Hm,
    pub lunch: Option<(Hm, Hm)>,
    pub until: (i16, i8, i8),
    /// (year, month, day, name), sorted.
    pub holidays: &'static [(i16, i8, i8, &'static str)],
    /// (year, month, day, open, close, lunch), sorted: half days, late
    /// opens, special sessions.
    pub special: &'static [SpecialDay],
}

/// A day's (open, close, lunch), local.
type DayHours = (Hm, Hm, Option<(Hm, Hm)>);
/// (year, month, day, open, close, lunch).
pub type SpecialDay = (i16, i8, i8, Hm, Hm, Option<(Hm, Hm)>);

/// IBKR's codes for the exchanges outside the US whose hours we know →
/// the venue and the currency its stocks trade in (`IBKR:VOD.LSE`).
/// US listings (NASDAQ, NYSE, ARCA, AMEX, BATS) need no code: `IBKR:AAPL`.
pub fn ibkr_venue(code: &str) -> Option<(Venue, &'static str)> {
    Some(match code {
        "LSE" => (Venue::London, "GBP"),
        "IBIS" | "FWB" => (Venue::Frankfurt, "EUR"),
        "SBF" => (Venue::Paris, "EUR"),
        "EBS" => (Venue::Zurich, "CHF"),
        "SEHK" => (Venue::HongKong, "HKD"),
        "TSEJ" => (Venue::Tokyo, "JPY"),
        "ASX" => (Venue::Sydney, "AUD"),
        "TSE" => (Venue::Toronto, "CAD"),
        "SGX" => (Venue::Singapore, "SGD"),
        "KSE" => (Venue::Seoul, "KRW"),
        "BOVESPA" => (Venue::SaoPaulo, "BRL"),
        _ => return None,
    })
}

impl Market {
    pub fn of(sym: &Symbol) -> Market {
        // IBKR:VOD.LSE trades where its listing does.
        if sym.exchange() == "IBKR"
            && let Some((_, venue)) = sym.ticker().rsplit_once('.')
            && let Some((v, _)) = ibkr_venue(venue)
        {
            return Market::Exchange(v);
        }
        Market::of_id(&sym.id)
            .or_else(|| Pit::market(sym.exchange(), sym.ticker()))
            .unwrap_or_else(|| Market::from_parts(sym.exchange(), sym.kind))
    }

    /// The listed indices (`crate::INDICES`) whose prefix doesn't say
    /// where they trade (`TVC:`).
    fn of_id(id: &str) -> Option<Market> {
        Some(match id {
            "TVC:RUT" | "TVC:US03MY" | "TVC:US05Y" | "TVC:US10Y" | "TVC:US30Y" | "TVC:MOVE" => Market::Us,
            // The dollar index is a futures price: nearly round the clock.
            "TVC:DXY" => Market::Forex,
            "TVC:NI225" => Market::Exchange(Venue::Tokyo),
            "TVC:UKX" => Market::Exchange(Venue::London),
            "TVC:CAC40" => Market::Exchange(Venue::Paris),
            "TVC:SX5E" => Market::Exchange(Venue::Frankfurt),
            "TVC:HSI" => Market::Exchange(Venue::HongKong),
            "TVC:KOSPI" => Market::Exchange(Venue::Seoul),
            "TVC:STI" => Market::Exchange(Venue::Singapore),
            _ => return None,
        })
    }

    /// From an exchange prefix ("NASDAQ") and the asset kind.
    pub fn from_parts(exchange: &str, kind: AssetKind) -> Market {
        if let Some(m) = Pit::market(exchange, "") {
            return m;
        }
        match exchange {
            "NASDAQ" | "NYSE" | "AMEX" | "SP" | "DJ" | "CBOE" => Market::Us,
            "XETR" => Market::Exchange(Venue::Frankfurt),
            "SIX" => Market::Exchange(Venue::Zurich),
            "SSE" => Market::Exchange(Venue::Shanghai),
            "TWSE" => Market::Exchange(Venue::Taipei),
            "ASX" => Market::Exchange(Venue::Sydney),
            "TSX" => Market::Exchange(Venue::Toronto),
            "BMFBOVESPA" => Market::Exchange(Venue::SaoPaulo),
            "NSE" | "BSE" => Market::India,
            // OANDA's CFDs, coins included, trade forex hours (Sunday to
            // Friday, New York).
            "FX" | "OANDA" => Market::Forex,
            "BINANCE" | "BYBIT" | "OKX" | "COINBASE" | "KRAKEN" | "BITFINEX" | "GEMINI" | "HYPERLIQUID" => {
                Market::Crypto
            }
            // IBKR:AAPL: a US stock, smart-routed (`opentern_data::ibkr`).
            "IBKR" if matches!(kind, AssetKind::Stock | AssetKind::Fund) => Market::Us,
            _ => match kind {
                AssetKind::Crypto => Market::Crypto,
                AssetKind::Forex => Market::Forex,
                _ => Market::Other,
            },
        }
    }

    /// Whether its trading day is counted from 17:00 New York the evening
    /// before (Sunday evening is Monday's).
    pub fn opens_evening(self) -> bool {
        matches!(self, Market::Forex | Market::Futures(_))
    }

    pub fn tz(self) -> TimeZone {
        let name = match self {
            Market::Us | Market::Forex | Market::Futures(_) => "America/New_York",
            Market::India => "Asia/Kolkata",
            Market::Exchange(v) => v.days().tz,
            Market::Crypto | Market::Other => "UTC",
        };
        TimeZone::get(name).unwrap_or(TimeZone::UTC)
    }

    /// Regular hours (local), if the market has fixed ones.
    fn hours(self) -> Option<(Time, Time)> {
        match self {
            Market::Us => Some((Time::constant(9, 30, 0, 0), Time::constant(16, 0, 0, 0))),
            Market::India => Some((Time::constant(9, 15, 0, 0), Time::constant(15, 30, 0, 0))),
            Market::Exchange(v) => Some((hm(v.days().open), hm(v.days().close))),
            _ => None,
        }
    }
}

/// Easter Sunday (Gregorian), by the anonymous computus.
fn easter(y: i16) -> Date {
    let y = y as i32;
    let (a, b, c) = (y % 19, y / 100, y % 100);
    let (d, e) = (b / 4, b % 4);
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let (i, k) = (c / 4, c % 4);
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = (h + l - 7 * m + 114) % 31 + 1;
    date(y as i16, month as i8, day as i8)
}

/// The `n`th `wd` of a month (n = -1 for the last).
fn nth(y: i16, m: i8, wd: Weekday, n: i32) -> Date {
    if n > 0 {
        let first = date(y, m, 1);
        let shift = (wd.to_monday_zero_offset() as i32 - first.weekday().to_monday_zero_offset() as i32).rem_euclid(7);
        date(y, m, (1 + shift + 7 * (n - 1)) as i8)
    } else {
        let last = date(y, m, 1).last_of_month();
        let back = (last.weekday().to_monday_zero_offset() as i32 - wd.to_monday_zero_offset() as i32).rem_euclid(7);
        date(y, m, (last.day() as i32 - back) as i8)
    }
}

/// A fixed-date holiday moved off a weekend: Saturday → Friday, Sunday →
/// Monday.
fn observed(d: Date) -> Date {
    match d.weekday() {
        Weekday::Saturday => d.yesterday().unwrap_or(d),
        Weekday::Sunday => d.tomorrow().unwrap_or(d),
        _ => d,
    }
}

/// NYSE holidays of a year, by rule.
pub fn us_holidays(y: i16) -> Vec<(Date, &'static str)> {
    let mut v = Vec::new();
    // New Year's Day: a Saturday holiday isn't moved back into the old year.
    let ny = date(y, 1, 1);
    match ny.weekday() {
        Weekday::Saturday => {}
        _ => v.push((observed(ny), "New Year's Day")),
    }
    v.push((nth(y, 1, Weekday::Monday, 3), "Martin Luther King Jr. Day"));
    v.push((nth(y, 2, Weekday::Monday, 3), "Washington's Birthday"));
    if let Ok(gf) = easter(y).checked_sub(jiff::Span::new().days(2)) {
        v.push((gf, "Good Friday"));
    }
    v.push((nth(y, 5, Weekday::Monday, -1), "Memorial Day"));
    if y >= 2022 {
        v.push((observed(date(y, 6, 19)), "Juneteenth"));
    }
    v.push((observed(date(y, 7, 4)), "Independence Day"));
    v.push((nth(y, 9, Weekday::Monday, 1), "Labor Day"));
    v.push((nth(y, 11, Weekday::Thursday, 4), "Thanksgiving Day"));
    v.push((observed(date(y, 12, 25)), "Christmas Day"));
    v
}

/// NYSE early closes (13:00 New York) of a year.
fn us_early_closes(y: i16) -> Vec<Date> {
    let mut v = Vec::new();
    let weekday = |d: Date| {
        matches!(
            d.weekday(),
            Weekday::Monday | Weekday::Tuesday | Weekday::Wednesday | Weekday::Thursday
        )
    };
    let jul3 = date(y, 7, 3);
    if weekday(jul3) {
        v.push(jul3);
    }
    if let Ok(friday) = nth(y, 11, Weekday::Thursday, 4).tomorrow() {
        v.push(friday);
    }
    let dec24 = date(y, 12, 24);
    if weekday(dec24) {
        v.push(dec24);
    }
    v
}

/// NSE/BSE trading holidays as announced (weekday ones; weekends are
/// closed anyway). To verify against the exchange's circular each year.
const NSE_HOLIDAYS: &[(i16, i8, i8, &str)] = &[
    (2025, 2, 26, "Mahashivratri"),
    (2025, 3, 14, "Holi"),
    (2025, 3, 31, "Id-Ul-Fitr"),
    (2025, 4, 10, "Shri Mahavir Jayanti"),
    (2025, 4, 14, "Dr. Baba Saheb Ambedkar Jayanti"),
    (2025, 4, 18, "Good Friday"),
    (2025, 5, 1, "Maharashtra Day"),
    (2025, 8, 15, "Independence Day"),
    (2025, 8, 27, "Ganesh Chaturthi"),
    (2025, 10, 2, "Mahatma Gandhi Jayanti / Dussehra"),
    (2025, 10, 21, "Diwali Laxmi Pujan"),
    (2025, 10, 22, "Diwali Balipratipada"),
    (2025, 11, 5, "Prakash Gurpurb Sri Guru Nanak Dev"),
    (2025, 12, 25, "Christmas"),
    // 2026, from NSE's December 2025 list (as reported by brokers; the
    // 15 January closure for the Maharashtra municipal elections came in a
    // later circular).
    (2026, 1, 15, "Municipal Corporation Elections (Maharashtra)"),
    (2026, 1, 26, "Republic Day"),
    (2026, 3, 3, "Holi"),
    (2026, 3, 26, "Shri Ram Navami"),
    (2026, 3, 31, "Shri Mahavir Jayanti"),
    (2026, 4, 3, "Good Friday"),
    (2026, 4, 14, "Dr. Baba Saheb Ambedkar Jayanti"),
    (2026, 5, 1, "Maharashtra Day"),
    (2026, 5, 28, "Bakri Id"),
    (2026, 6, 26, "Muharram"),
    (2026, 9, 14, "Ganesh Chaturthi"),
    (2026, 10, 2, "Mahatma Gandhi Jayanti"),
    (2026, 10, 20, "Dussehra"),
    (2026, 11, 10, "Diwali Balipratipada"),
    (2026, 11, 24, "Prakash Gurpurb Sri Guru Nanak Dev"),
    (2026, 12, 25, "Christmas"),
    // 2027, from NSE's circular of 22 December 2026 (NSE/CMTR/78111).
    // Diwali has Muhurat trading: its times come in a later one.
    (2027, 1, 26, "Republic Day"),
    (2027, 3, 10, "Id-Ul-Fitr"),
    (2027, 3, 22, "Holi"),
    (2027, 3, 26, "Good Friday"),
    (2027, 4, 14, "Dr. Baba Saheb Ambedkar Jayanti"),
    (2027, 4, 15, "Shri Ram Navami"),
    (2027, 4, 19, "Shri Mahavir Jayanti"),
    (2027, 5, 17, "Bakri Id"),
    (2027, 6, 16, "Muharram"),
    (2027, 10, 29, "Diwali Laxmi Pujan"),
];

/// Hours and minutes, local time.
pub type Hm = (i8, i8);

/// A session NSE and BSE hold outside their usual days or hours.
struct Extra {
    date: (i16, i8, i8),
    /// Trading windows (local open, close) of the normal market, after the
    /// pre-open; a closing auction may run a little later. Empty when the
    /// times aren't on record (old sessions: only the day's prices are
    /// used, and the regular hours stand in).
    windows: &'static [(Hm, Hm)],
    name: &'static str,
}

const MUHURAT: &str = "Muhurat trading";
const SATURDAY: &str = "Special session";

/// Diwali's Muhurat trading and special Saturday sessions (budget days,
/// disaster-recovery drills). Yahoo's daily bars lack many of them
/// (checked 10 Nov 2026: 2010–2016, 2020-02-01, 2023-11-12, the three 2024
/// drills, 2026-11-08). Every date was confirmed by hand in NSE's own
/// end-of-day file (10 Nov 2026); times from the exchanges' circulars and
/// their reporting. Add each new one when the exchange announces it.
const NSE_SPECIAL: &[Extra] = &[
    Extra {
        date: (2010, 11, 5),
        windows: &[],
        name: MUHURAT,
    },
    Extra {
        date: (2011, 10, 26),
        windows: &[],
        name: MUHURAT,
    },
    Extra {
        date: (2012, 11, 13),
        windows: &[],
        name: MUHURAT,
    },
    Extra {
        date: (2013, 11, 3),
        windows: &[],
        name: MUHURAT,
    },
    Extra {
        date: (2014, 10, 23),
        windows: &[],
        name: MUHURAT,
    },
    Extra {
        date: (2015, 2, 28),
        windows: &[((9, 15), (15, 30))],
        name: "Union Budget session",
    },
    Extra {
        date: (2015, 11, 11),
        windows: &[],
        name: MUHURAT,
    },
    Extra {
        date: (2016, 10, 30),
        windows: &[],
        name: MUHURAT,
    },
    Extra {
        date: (2017, 10, 19),
        windows: &[],
        name: MUHURAT,
    },
    Extra {
        date: (2018, 11, 7),
        windows: &[],
        name: MUHURAT,
    },
    Extra {
        date: (2019, 10, 27),
        windows: &[],
        name: MUHURAT,
    },
    Extra {
        date: (2020, 2, 1),
        windows: &[((9, 15), (15, 30))],
        name: "Union Budget session",
    },
    Extra {
        date: (2020, 11, 14),
        windows: &[],
        name: MUHURAT,
    },
    Extra {
        date: (2021, 11, 4),
        windows: &[],
        name: MUHURAT,
    },
    Extra {
        date: (2022, 10, 24),
        windows: &[((18, 15), (19, 15))],
        name: MUHURAT,
    },
    Extra {
        date: (2023, 11, 12),
        windows: &[((18, 15), (19, 15))],
        name: MUHURAT,
    },
    Extra {
        date: (2024, 1, 20),
        windows: &[((9, 15), (10, 0)), ((11, 30), (12, 30))],
        name: SATURDAY,
    },
    Extra {
        date: (2024, 3, 2),
        windows: &[((9, 15), (10, 0)), ((11, 30), (12, 30))],
        name: SATURDAY,
    },
    Extra {
        date: (2024, 5, 18),
        windows: &[((9, 15), (10, 0)), ((11, 45), (12, 40))],
        name: SATURDAY,
    },
    Extra {
        date: (2024, 11, 1),
        windows: &[((18, 0), (19, 0))],
        name: MUHURAT,
    },
    Extra {
        date: (2025, 2, 1),
        windows: &[((9, 15), (15, 30))],
        name: "Union Budget session",
    },
    Extra {
        date: (2025, 10, 21),
        windows: &[((13, 45), (14, 45))],
        name: MUHURAT,
    },
    Extra {
        date: (2026, 11, 8),
        windows: &[((14, 20), (15, 30))],
        name: MUHURAT,
    },
];

fn extra(m: Market, d: Date) -> Option<&'static Extra> {
    if m != Market::India {
        return None;
    }
    NSE_SPECIAL.iter().find(|e| date(e.date.0, e.date.1, e.date.2) == d)
}

/// Whether New York is on summer time at noon on `d`.
fn us_summer(d: Date) -> bool {
    let ny = TimeZone::get("America/New_York").unwrap_or(TimeZone::UTC);
    d.to_datetime(Time::constant(12, 0, 0, 0))
        .to_zoned(ny)
        .is_ok_and(|z| z.offset().seconds() == -4 * 3600)
}

fn hm((h, m): Hm) -> Time {
    Time::constant(h, m, 0, 0)
}

/// The special session on local date `d`: first open, last close (the
/// regular hours when its times aren't on record) and its name.
pub fn special(m: Market, d: Date) -> Option<(Time, Time, &'static str)> {
    let e = extra(m, d)?;
    let (open, close) = match (e.windows.first(), e.windows.last()) {
        (Some(first), Some(last)) => (hm(first.0), hm(last.1)),
        _ => m.hours()?,
    };
    Some((open, close, e.name))
}

/// Every special session: local date, first open and last close (UTC ms).
pub fn special_sessions(m: Market) -> Vec<(Date, i64, i64)> {
    if m != Market::India {
        return Vec::new();
    }
    NSE_SPECIAL
        .iter()
        .filter_map(|e| {
            let d = date(e.date.0, e.date.1, e.date.2);
            let (o, c) = session(m, d)?;
            Some((d, o, c))
        })
        .collect()
}

/// A special session's trading windows on `d` (UTC ms), when it has more
/// than one (a break between them).
fn windows(m: Market, d: Date) -> Vec<(i64, i64)> {
    if let Market::Exchange(v) = m {
        // A lunch break splits the day in two.
        let Some((open, close, Some((l0, l1)))) = v.day(d) else {
            return Vec::new();
        };
        return [(open, l0), (l1, close)]
            .iter()
            .filter_map(|(a, b)| Some((local_ms(m, d, hm(*a))?, local_ms(m, d, hm(*b))?)))
            .collect();
    }
    let Some(e) = extra(m, d) else { return Vec::new() };
    let tz = m.tz();
    let at = |t: Time| {
        d.to_datetime(t)
            .to_zoned(tz.clone())
            .ok()
            .map(|z| z.timestamp().as_millisecond())
    };
    e.windows
        .iter()
        .filter_map(|(o, c)| Some((at(hm(*o))?, at(hm(*c))?)))
        .collect()
}

/// Why the market is closed on a local date, if it's a holiday.
pub fn holiday(m: Market, d: Date) -> Option<&'static str> {
    match m {
        Market::Us => us_holidays(d.year()).into_iter().find(|(h, _)| *h == d).map(|(_, n)| n),
        Market::India => NSE_HOLIDAYS
            .iter()
            .find(|(y, mo, da, _)| date(*y, *mo, *da) == d)
            .map(|(_, _, _, n)| *n),
        Market::Exchange(v) => v.holiday(d).map(|n| if n.is_empty() { "Market holiday" } else { n }),
        _ => None,
    }
}

/// A day the market doesn't keep its usual hours.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Special {
    /// Closed all day for this holiday.
    Holiday(String),
    /// Closes early at this exchange-local time.
    EarlyClose(Time),
    /// A special session (Muhurat trading, a Saturday session): its name,
    /// open and close, local time.
    Session(String, Time, Time),
}

/// Holidays and early closes from `from` for `days` days, for the
/// Calendar widget.
pub fn upcoming(m: Market, from: Date, days: i64) -> Vec<(Date, Special)> {
    let mut out = Vec::new();
    let mut d = from;
    for _ in 0..days.max(0) {
        if let Market::Exchange(v) = m
            && let Some((open, close, _)) = v.day(d)
            && (open, close) != (v.regular(d).0, v.regular(d).1)
        {
            out.push(
                if matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) || open < v.regular(d).0 {
                    (d, Special::Session("Special hours".to_string(), hm(open), hm(close)))
                } else {
                    (d, Special::EarlyClose(hm(close)))
                },
            );
        } else if let Some((open, close, name)) = special(m, d) {
            out.push((d, Special::Session(name.to_string(), open, close)));
        } else if let Some(name) = holiday(m, d) {
            out.push((d, Special::Holiday(name.to_string())));
        } else if m == Market::Us && us_early_closes(d.year()).contains(&d) {
            out.push((d, Special::EarlyClose(Time::constant(13, 0, 0, 0))));
        }
        match d.tomorrow() {
            Ok(n) => d = n,
            Err(_) => break,
        }
    }
    out
}

/// The market's state at time `t` (ms).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Open,
    /// Closed, opening at this time (ms), if known.
    Closed(Option<i64>),
}

/// A local date and time at the market → UTC ms.
fn local_ms(m: Market, d: Date, t: Time) -> Option<i64> {
    d.to_datetime(t)
        .to_zoned(m.tz())
        .ok()
        .map(|z| z.timestamp().as_millisecond())
}

/// Today's (local date `d`) regular session as UTC ms, if it trades.
fn session(m: Market, d: Date) -> Option<(i64, i64)> {
    if let Market::Exchange(v) = m {
        let (open, close, _) = v.day(d)?;
        return Some((local_ms(m, d, hm(open))?, local_ms(m, d, hm(close))?));
    }
    let (mut open, mut close) = m.hours()?;
    if let Some((o, c, _)) = special(m, d) {
        (open, close) = (o, c);
    } else if matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) || holiday(m, d).is_some() {
        return None;
    }
    if m == Market::Us && us_early_closes(d.year()).contains(&d) {
        close = Time::constant(13, 0, 0, 0);
    }
    let tz = m.tz();
    let at = |t: Time| {
        d.to_datetime(t)
            .to_zoned(tz.clone())
            .ok()
            .map(|z| z.timestamp().as_millisecond())
    };
    Some((at(open)?, at(close)?))
}

/// A local date's regular session (open and close, UTC ms), if the market
/// trades then and has set hours.
pub fn session_times(m: Market, d: Date) -> Option<(i64, i64)> {
    session(m, d)
}

/// When the market trades on trading day `d` (UTC ms): one window, or more
/// with a break between them (a lunch, the grains' morning). Forex's and most
/// futures' begin the evening before. Empty on a day it's shut, and for
/// markets without set hours (crypto).
pub fn windows_on(m: Market, d: Date) -> Vec<(i64, i64)> {
    let windows = match m {
        Market::Futures(p) => p.windows(d),
        Market::Forex if !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) => {
            vec![(true, (17, 0), (17, 0))]
        }
        Market::Forex | Market::Crypto | Market::Other => Vec::new(),
        Market::Us | Market::India | Market::Exchange(_) => {
            let w = windows(m, d);
            return if w.len() > 1 {
                w
            } else {
                session(m, d).into_iter().collect()
            };
        }
    };
    let at = |(evening, open, close): (bool, Hm, Hm)| {
        let from = if evening { d.yesterday().ok()? } else { d };
        Some((local_ms(m, from, hm(open))?, local_ms(m, d, hm(close))?))
    };
    windows.into_iter().filter_map(at).collect()
}

/// When a daily-or-longer period really ends: the close of its last
/// trading session, for markets with fixed hours (a stock's "D" bar ends
/// at 16:00, not midnight). `start..end` is the calendar period; `None`
/// when the market has no fixed hours or nothing trades in the period.
pub fn last_close_in(m: Market, start: i64, end: i64) -> Option<i64> {
    m.hours()?;
    let tz = m.tz();
    let day = |t: i64| {
        jiff::Timestamp::from_millisecond(t)
            .ok()
            .map(|ts| ts.to_zoned(tz.clone()).date())
    };
    let (first, mut d) = (day(start)?, day(end - 1)?);
    for _ in 0..400 {
        if let Some((_, close)) = session(m, d)
            && close > start
            && close <= end
        {
            return Some(close);
        }
        if d <= first {
            return None;
        }
        d = d.yesterday().ok()?;
    }
    None
}

/// The unbroken trading `t` is in (UTC ms, its end not included), `None`
/// while the market is shut: a session, one side of a lunch break, forex's
/// whole week; crypto's never starts or ends.
pub fn stretch(m: Market, t: i64) -> Option<(i64, i64)> {
    const DAY: i64 = 86_400_000;
    match m {
        Market::Crypto => return Some((i64::MIN, i64::MAX)),
        Market::Other => {
            // 1970 began on a Thursday.
            let monday = (t.div_euclid(DAY) + 3).div_euclid(7) * 7 - 3;
            let (from, to) = (monday * DAY, (monday + 5) * DAY);
            return (t < to).then_some((from, to));
        }
        _ => {}
    }
    let d = jiff::Timestamp::from_millisecond(t).ok()?.to_zoned(m.tz()).date();
    // Only forex goes on from one day into the next. An evening is the next
    // day's.
    let (back, ahead) = if m == Market::Forex { (6, 6) } else { (0, 1) };
    let mut run: Option<(i64, i64)> = None;
    for k in -back..=ahead {
        let day = d.checked_add(jiff::Span::new().days(k)).ok()?;
        for (open, close) in windows_on(m, day) {
            run = match run {
                Some((from, to)) if open <= to => Some((from, to.max(close))),
                Some((from, to)) if t < to => return (t >= from).then_some((from, to)),
                _ => Some((open, close)),
            };
        }
    }
    run.filter(|(from, to)| (*from..*to).contains(&t))
}

pub fn state(m: Market, t: i64) -> State {
    let Ok(ts) = jiff::Timestamp::from_millisecond(t) else {
        return State::Open;
    };
    let tz = m.tz();
    let z = ts.to_zoned(tz.clone());
    match m {
        Market::Crypto => State::Open,
        Market::Other => {
            if matches!(z.weekday(), Weekday::Saturday | Weekday::Sunday) {
                State::Closed(None)
            } else {
                State::Open
            }
        }
        Market::Forex | Market::Futures(_) => {
            // Today's, or this evening's: the next trading day's.
            let mut d = z.date();
            for _ in 0..14 {
                for (open, close) in windows_on(m, d) {
                    if t < open {
                        return State::Closed(Some(open));
                    }
                    if t < close {
                        return State::Open;
                    }
                }
                d = d.tomorrow().unwrap_or(d);
            }
            State::Closed(None)
        }
        Market::Us | Market::India | Market::Exchange(_) => {
            let d = z.date();
            if let Some((o, c)) = session(m, d)
                && t >= o
                && t < c
            {
                // A break between a special session's windows.
                let w = windows(m, d);
                if w.len() > 1 && !w.iter().any(|(a, b)| t >= *a && t < *b) {
                    return State::Closed(w.iter().map(|(a, _)| *a).find(|a| *a > t));
                }
                return State::Open;
            }
            // The next session that hasn't ended.
            let mut day = d;
            for _ in 0..14 {
                if let Some((o, _)) = session(m, day)
                    && o > t
                {
                    return State::Closed(Some(o));
                }
                day = day.tomorrow().unwrap_or(day);
            }
            State::Closed(None)
        }
    }
}

/// US stocks' extended hours: pre-market, after-hours and overnight trading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extended {
    /// 04:00 New York until the open.
    Pre,
    /// The close until four hours after it (20:00, or 17:00 after an
    /// early close).
    Post,
    /// 20:00 New York until 04:00, the night before a trading day (Sunday
    /// to Thursday nights): Blue Ocean's hours, which the exchanges
    /// themselves joined on 6 Dec 2026 from 21:00.
    Night,
}

impl Extended {
    pub fn is_night(self) -> bool {
        self == Extended::Night
    }

    pub fn label(self) -> &'static str {
        match self {
            Extended::Pre => "Pre-market",
            Extended::Post => "After hours",
            Extended::Night => "Overnight",
        }
    }
}

/// US stocks and funds: they trade before the open and after the close.
pub fn has_extended_hours(s: &crate::Symbol) -> bool {
    Market::of(s) == Market::Us && matches!(s.kind, crate::AssetKind::Stock | crate::AssetKind::Fund)
}

/// Whether `t` is the moment the market's session ends that day.
pub fn closes_at(m: Market, t: i64) -> bool {
    let Ok(ts) = jiff::Timestamp::from_millisecond(t) else {
        return false;
    };
    session(m, ts.to_zoned(m.tz()).date()).is_some_and(|(_, close)| close == t)
}

/// Which of US stocks' extended hours are on at `t` (ms), if any. Pre-market
/// and after hours only on days with a regular session, the night only
/// before one.
pub fn us_extended(t: i64) -> Option<Extended> {
    us_hours(t)?.0
}

/// `us_extended`, and when that changes next (ms): a run of bars asks once
/// for each stretch, not for every bar.
pub fn us_hours(t: i64) -> Option<(Option<Extended>, i64)> {
    let ts = jiff::Timestamp::from_millisecond(t).ok()?;
    let z = ts.to_zoned(Market::Us.tz());
    let d = z.date();
    let at = |d: Date, hour: i8| local_ms(Market::Us, d, Time::constant(hour, 0, 0, 0));
    if z.hour() >= NIGHT_FROM {
        let next = d.tomorrow().ok()?;
        return Some((session(Market::Us, next).map(|_| Extended::Night), at(next, NIGHT_TO)?));
    }
    let Some((open, close)) = session(Market::Us, d) else {
        return Some((None, at(d, NIGHT_FROM)?));
    };
    Some(if z.hour() < NIGHT_TO {
        (Some(Extended::Night), at(d, NIGHT_TO)?)
    } else if t < open {
        (Some(Extended::Pre), open)
    } else if t < close {
        (None, close)
    } else if t < close + AFTER_HOURS {
        (Some(Extended::Post), close + AFTER_HOURS)
    } else {
        (None, at(d, NIGHT_FROM)?)
    })
}

/// US stocks' night, on New York's clock.
const NIGHT_FROM: i8 = 20;
const NIGHT_TO: i8 = 4;

/// Whether `t` (ms) is in US stocks' overnight trading.
pub fn us_night(t: i64) -> bool {
    us_extended(t) == Some(Extended::Night)
}

/// When the US night `t` is in began: 20:00 New York.
pub fn us_night_start(t: i64) -> Option<i64> {
    if !us_night(t) {
        return None;
    }
    let z = jiff::Timestamp::from_millisecond(t).ok()?.to_zoned(Market::Us.tz());
    let evening = match z.hour() < NIGHT_TO {
        true => z.date().yesterday().ok()?,
        false => z.date(),
    };
    let at = evening.to_datetime(Time::constant(NIGHT_FROM, 0, 0, 0));
    Some(at.to_zoned(Market::Us.tz()).ok()?.timestamp().as_millisecond())
}

/// Where a US day's longer intraday bars are counted from, `t` its first
/// bar's time: 20:00 with a night, 4:00 with a pre-market (a thin stock's
/// first trade may come at 4:05), else that bar. `cut`: the bars have
/// extended hours and start inside a day, so there may have been a
/// pre-market before them.
pub fn us_counted_from(t: i64, cut: bool) -> i64 {
    let four = || {
        let z = jiff::Timestamp::from_millisecond(t).ok()?.to_zoned(Market::Us.tz());
        local_ms(Market::Us, z.date(), Time::constant(NIGHT_TO, 0, 0, 0))
    };
    match us_extended(t) {
        Some(Extended::Night) => us_night_start(t),
        Some(Extended::Pre) => four(),
        Some(Extended::Post) if cut => four(),
        None if cut && us_open(t) => four(),
        _ => None,
    }
    .unwrap_or(t)
}

/// Whether `t` is in US stocks' regular session.
fn us_open(t: i64) -> bool {
    let day = jiff::Timestamp::from_millisecond(t).map(|ts| ts.to_zoned(Market::Us.tz()).date());
    let session = day.ok().and_then(|d| session(Market::Us, d));
    session.is_some_and(|(open, close)| (open..close).contains(&t))
}

/// How long before local midnight a market's trading day begins: US stocks'
/// at 20:00, when their night starts (nothing traded between then and
/// midnight before there was one, so older bars are where they were).
pub fn evening(m: Market) -> i64 {
    if m == Market::Us { 4 * 3_600_000 } else { 0 }
}

/// The daily bar a price at `t` (ms) belongs to, dated like daily bars
/// (00:00 UTC of the exchange-local date): today's once its session has
/// opened, `None` before that or on a day with none. Crypto: the UTC
/// day. Other markets: `None` (their daily bars' dates vary by source).
pub fn session_day(m: Market, t: i64) -> Option<i64> {
    let z = jiff::Timestamp::from_millisecond(t).ok()?.to_zoned(m.tz());
    let d = z.date();
    let started = match m {
        Market::Us | Market::India | Market::Exchange(_) => session(m, d).is_some_and(|(open, _)| t >= open),
        Market::Crypto => true,
        _ => false,
    };
    if !started {
        return None;
    }
    Some(d.to_zoned(jiff::tz::TimeZone::UTC).ok()?.timestamp().as_millisecond())
}

/// Whether a price at `t` is the opening auction's: the market opens
/// shortly, and no day's bar has it yet.
pub fn auction(m: Market, t: i64) -> bool {
    const BEFORE: i64 = 20 * 60_000;
    let open = |t| state(m, t) == State::Open;
    !open(t) && open(t + BEFORE)
}

/// The daily bar a price at `t` belongs to, for a symbol whose newest one
/// is `newest`: its last session's, before today's opens and on a day with
/// none too. Markets without a list of sessions go by the date, a weekend's
/// evening being Monday's.
pub fn bar_day(m: Market, newest: i64, t: i64) -> i64 {
    const DAY: i64 = 86_400_000;
    let today = t.div_euclid(DAY);
    let day = match m {
        Market::Crypto => Some(today * DAY),
        // (Back over the longest run of holidays.)
        Market::Us | Market::India | Market::Exchange(_) => (0..12).find_map(|back| session_started(m, t, back)),
        // An evening is the next day's.
        Market::Futures(_) => (-1..12).find_map(|back| session_started(m, t, back)),
        _ if state(m, t) != State::Open => None,
        // 1 January 1970 was a Thursday.
        _ => Some(
            match (today + 4).rem_euclid(7) {
                0 => today + 1,
                6 => today + 2,
                _ => today,
            } * DAY,
        ),
    };
    day.map_or(newest, |d| d.max(newest))
}

/// The session `back` days before `t`'s date, if there was one that had
/// opened by `t`, dated like daily bars.
fn session_started(m: Market, t: i64, back: i64) -> Option<i64> {
    let z = jiff::Timestamp::from_millisecond(t).ok()?.to_zoned(m.tz());
    let d = z.date().checked_sub(jiff::Span::new().days(back)).ok()?;
    let started = windows_on(m, d).first().is_some_and(|(open, _)| t >= *open);
    let day = d.to_zoned(jiff::tz::TimeZone::UTC).ok()?.timestamp().as_millisecond();
    started.then_some(day)
}

/// Four hours of US after-hours trading after each close.
pub(crate) const AFTER_HOURS: i64 = 4 * 3_600_000;

/// Whether `t` (ms) is in a US regular session (holidays and early closes
/// counted): what a chart shows with EXT off.
pub fn us_regular(t: i64) -> bool {
    state(Market::Us, t) == State::Open
}

/// Whether prices can move at `t` (ms): the market is open, or US stocks
/// are in pre-market or after hours. The night is asked about on its own
/// (`us_night`): only what shows overnight prices has any then.
pub fn trading(m: Market, t: i64) -> bool {
    let extended = || matches!(us_extended(t), Some(Extended::Pre | Extended::Post));
    state(m, t) == State::Open || (m == Market::Us && extended())
}

/// How long before the open and after the close prices are asked for as
/// often as while trading: a safe margin around the session.
pub const MARGIN: i64 = 5 * 60_000;

/// Whether `t` is in trading hours or within `MARGIN` of them.
/// (Futures: half an hour after it. Their free prices are ten minutes late,
/// and the settlement comes in then.)
pub fn near_trading(m: Market, t: i64) -> bool {
    let settling = || matches!(m, Market::Futures(_)) && (1..=6).any(|k| trading(m, t - k * MARGIN));
    settling() || trading(m, t) || trading(m, t + MARGIN) || trading(m, t - MARGIN)
}

/// Whether trading ended for a while somewhere in `(from, to]`: a price
/// fetched at `from` may have moved before the market shut, so it's worth
/// one more look. US sessions end with their after hours. Markets with no
/// set sessions: whether they were trading at `from`.
pub fn closed_between(m: Market, from: i64, to: i64) -> bool {
    match m {
        Market::Us => last_close_in(m, from - AFTER_HOURS, to - AFTER_HOURS).is_some(),
        Market::India | Market::Exchange(_) => last_close_in(m, from, to).is_some(),
        _ => trading(m, from) && !trading(m, to),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// IBKR:AAPL is a US stock (EXT, sessions, holidays); the regular
    /// session is 09:30 to 16:00 New York on trading days.
    #[test]
    fn ibkr_stocks_are_us_and_the_regular_session() {
        assert_eq!(Market::of(&crate::Symbol::bare("IBKR:AAPL")), Market::Us);
        assert!(has_extended_hours(&crate::Symbol::bare("IBKR:AAPL")));
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        // Monday 30 Nov 2026, New York is UTC-5.
        assert!(!us_regular(ms("2026-11-30T14:29:00Z")), "pre-market");
        assert!(us_regular(ms("2026-11-30T14:30:00Z")));
        assert!(us_regular(ms("2026-11-30T20:59:00Z")));
        assert!(!us_regular(ms("2026-11-30T21:00:00Z")), "after hours");
        assert!(!us_regular(ms("2026-11-26T15:00:00Z")), "Thanksgiving");
        assert!(!us_regular(ms("2026-11-28T15:00:00Z")), "Saturday");
    }

    #[test]
    fn world_exchanges_keep_their_hours() {
        let nikkei = crate::indices().into_iter().find(|s| s.id == "TVC:NI225").unwrap();
        let m = Market::of(&nikkei);
        assert_eq!(m, Market::Exchange(Venue::Tokyo));
        // Monday 23 Nov 2026 is Labour Thanksgiving Day: closed.
        assert!(matches!(state(m, ms("2026-11-23T01:00:00Z")), State::Closed(_)));
        // Tuesday 24 Nov, 10:00 Tokyo (01:00 UTC): open; 16:00 Tokyo: closed.
        assert_eq!(state(m, ms("2026-11-24T01:00:00Z")), State::Open);
        assert!(matches!(state(m, ms("2026-11-24T07:00:00Z")), State::Closed(Some(_))));
        // Saturday: closed, opening Monday 09:00 Tokyo.
        assert_eq!(
            state(m, ms("2026-11-28T03:00:00Z")),
            State::Closed(Some(ms("2026-11-30T00:00:00Z")))
        );
        // Lunch: 11:30–12:30 Tokyo is a break (12:00 Tokyo = 03:00 UTC),
        // reopening at 12:30.
        assert_eq!(
            state(m, ms("2026-11-24T03:00:00Z")),
            State::Closed(Some(ms("2026-11-24T03:30:00Z")))
        );
        // A holiday: Coming of Age Day, Monday 12 Jan 2026.
        assert_eq!(holiday(m, date(2026, 1, 12)), Some("Coming of Age Day"));
        assert_eq!(
            holiday(Market::Exchange(Venue::SaoPaulo), date(2026, 2, 16)),
            Some("Carnival")
        );
        // B3 closes at 18:00 in the US winter and 17:00 in its summer.
        let b3 = Market::Exchange(Venue::SaoPaulo);
        assert_eq!(state(b3, ms("2026-11-27T20:30:00Z")), State::Open, "17:30 in November");
        assert!(
            matches!(state(b3, ms("2026-10-27T20:30:00Z")), State::Closed(_)),
            "17:30 in October"
        );
        assert_eq!(state(b3, ms("2026-10-27T19:30:00Z")), State::Open, "16:30 in October");
        assert!(
            upcoming(b3, date(2026, 10, 1), 60)
                .iter()
                .all(|(_, s)| !matches!(s, Special::EarlyClose(_)))
        );
        assert!(matches!(state(m, ms("2026-01-12T01:00:00Z")), State::Closed(_)));
        // The "citizens' holiday" between two holidays: Tuesday 22 Sep 2026.
        assert!(holiday(m, date(2026, 9, 22)).is_some());
        // Seoul: Constitution Day 2026 (an addition to exchange_calendars).
        assert!(holiday(Market::Exchange(Venue::Seoul), date(2026, 7, 17)).is_some());
        // Hong Kong's half day on Christmas Eve: closes 12:00.
        let hk = Market::Exchange(Venue::HongKong);
        assert_eq!(
            upcoming(hk, date(2026, 12, 24), 1),
            vec![(date(2026, 12, 24), Special::EarlyClose(Time::constant(12, 0, 0, 0)))]
        );
        assert!(upcoming(hk, date(2026, 12, 25), 1)[0].1 == Special::Holiday("Christmas Day".into()));
        // Easter-based: Good Friday and Easter Monday in London, any year listed.
        let lon = Market::Exchange(Venue::London);
        assert!(holiday(lon, date(2030, 4, 19)).is_some() && holiday(lon, date(2030, 4, 22)).is_some());
        // Past the list: weekdays at regular hours.
        let sg = Market::Exchange(Venue::Singapore);
        assert_eq!(state(sg, ms("2029-01-03T02:00:00Z")), State::Open);
        let us10 = crate::indices().into_iter().find(|s| s.id == "TVC:US10Y").unwrap();
        assert_eq!(Market::of(&us10), Market::Us);
        assert_eq!(
            Market::from_parts("XETR", crate::AssetKind::Index),
            Market::Exchange(Venue::Frankfurt)
        );
    }

    #[test]
    fn us_extended_hours() {
        // Thursday 12 Nov 2026 (New York is UTC-5).
        assert_eq!(us_extended(ms("2026-11-12T08:59:00Z")), Some(Extended::Night));
        assert_eq!(us_extended(ms("2026-11-12T09:00:00Z")), Some(Extended::Pre));
        assert_eq!(us_extended(ms("2026-11-12T14:29:00Z")), Some(Extended::Pre));
        assert_eq!(us_extended(ms("2026-11-12T14:30:00Z")), None);
        assert_eq!(us_extended(ms("2026-11-12T21:00:00Z")), Some(Extended::Post));
        assert_eq!(us_extended(ms("2026-11-13T00:59:00Z")), Some(Extended::Post));
        assert_eq!(us_extended(ms("2026-11-13T01:00:00Z")), Some(Extended::Night));
        // Day after Thanksgiving: closes 13:00, after hours to 17:00.
        assert_eq!(us_extended(ms("2026-11-27T21:59:00Z")), Some(Extended::Post));
        assert_eq!(us_extended(ms("2026-11-27T22:00:00Z")), None);
        // Each stretch says when it ends (Christmas Eve closes at 13:00 too).
        let day = ms("2026-12-24T05:00:00Z");
        let mut t = day;
        let mut seen = Vec::new();
        while t < day + 24 * 3_600_000 {
            let (now, until) = us_hours(t).unwrap();
            assert!(until > t);
            assert_eq!(us_extended(until - 1), now, "one stretch");
            seen.push((now, (until - day) as f64 / 3_600_000.0));
            t = until;
        }
        assert_eq!(
            seen,
            [
                (Some(Extended::Night), 4.0),
                (Some(Extended::Pre), 9.5),
                (None, 13.0),
                (Some(Extended::Post), 17.0),
                (None, 20.0),
                (None, 28.0),
            ]
        );
        // Saturday and Thanksgiving itself.
        assert_eq!(us_extended(ms("2026-11-14T13:00:00Z")), None);
        assert_eq!(us_extended(ms("2026-11-26T13:00:00Z")), None);
    }

    #[test]
    fn us_days_are_counted_from_their_start() {
        // Thursday 12 Nov 2026 (New York is UTC-5).
        let four = ms("2026-11-12T09:00:00Z");
        for (at, from, cut) in [
            ("2026-11-12T03:15:00Z", ms("2026-11-12T01:00:00Z"), None),
            ("2026-11-12T09:00:00Z", four, None),
            ("2026-11-12T09:05:00Z", four, None),
            ("2026-11-12T14:30:00Z", ms("2026-11-12T14:30:00Z"), Some(four)),
            ("2026-11-12T19:35:00Z", ms("2026-11-12T19:35:00Z"), Some(four)),
            ("2026-11-12T22:00:00Z", ms("2026-11-12T22:00:00Z"), Some(four)),
            // A Saturday has no day to be inside.
            ("2026-11-14T15:00:00Z", ms("2026-11-14T15:00:00Z"), None),
        ] {
            assert_eq!(us_counted_from(ms(at), false), from, "{at}");
            assert_eq!(us_counted_from(ms(at), true), cut.unwrap_or(from), "{at}");
        }
    }

    /// The night is 20:00 to 04:00 New York, before a trading day only, and
    /// not counted as trading for what shows the regular session.
    #[test]
    fn us_nights() {
        let night = |s: &str| us_night(ms(s));
        // Friday's evening and Saturday's: no night. Sunday's: Monday's.
        assert!(!night("2026-11-14T02:00:00Z"));
        assert!(!night("2026-11-15T02:00:00Z"));
        assert!(!night("2026-11-16T00:59:00Z"));
        assert!(night("2026-11-16T01:00:00Z"));
        assert_eq!(
            us_night_start(ms("2026-11-16T07:00:00Z")),
            Some(ms("2026-11-16T01:00:00Z"))
        );
        // The night before Thanksgiving has none, Thanksgiving's has.
        assert!(!night("2026-11-26T03:00:00Z"));
        assert!(night("2026-11-27T03:00:00Z"));
        // After an early close: after hours to 17:00, a gap, no night (Friday).
        assert_eq!(us_extended(ms("2026-11-27T23:00:00Z")), None);
        // Christmas Eve closes early; the 25th is shut, so is its eve's night.
        assert!(night("2026-12-24T04:22:00Z"));
        assert!(!night("2026-12-25T04:00:00Z"));
        assert!(night("2026-12-28T02:00:00Z"));
        // Summer time: 20:00 is 00:00 UTC. The clocks change on a Sunday
        // before dawn, never in a night.
        assert!(!night("2026-07-06T23:59:00Z") && night("2026-07-07T00:00:00Z"));
        assert!(night("2026-07-07T07:59:00Z") && !night("2026-07-07T08:00:00Z"));
        assert!(!trading(Market::Us, ms("2026-11-16T07:00:00Z")));
    }

    fn ms(s: &str) -> i64 {
        s.parse::<jiff::Timestamp>().unwrap().as_millisecond()
    }

    #[test]
    fn periods_end_at_the_last_session_close() {
        let day = |d: &str| ms(&format!("{d}T04:00:00Z"));
        // A Monday: 16:00 New York (20:00 UTC in October).
        assert_eq!(
            last_close_in(Market::Us, day("2026-10-12"), day("2026-10-13")),
            Some(ms("2026-10-12T20:00:00Z"))
        );
        // The week of 12 Oct 2026 ends Friday's close.
        assert_eq!(
            last_close_in(Market::Us, day("2026-10-12"), day("2026-10-19")),
            Some(ms("2026-10-16T20:00:00Z"))
        );
        // Day after Thanksgiving closes at 13:00.
        assert_eq!(
            last_close_in(Market::Us, day("2026-11-27"), day("2026-11-28")),
            Some(ms("2026-11-27T18:00:00Z"))
        );
        // Weekends and crypto: nothing to say.
        assert_eq!(last_close_in(Market::Us, day("2026-10-17"), day("2026-10-18")), None);
        assert_eq!(
            last_close_in(Market::Crypto, day("2026-10-12"), day("2026-10-13")),
            None
        );
    }

    #[test]
    fn nyse_holidays_by_rule() {
        let names = |y| {
            us_holidays(y)
                .into_iter()
                .map(|(d, _)| d.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(2025),
            vec![
                "2025-01-01",
                "2025-01-20",
                "2025-02-17",
                "2025-04-18",
                "2025-05-26",
                "2025-06-19",
                "2025-07-04",
                "2025-09-01",
                "2025-11-27",
                "2025-12-25"
            ]
        );
        // 2026: July 4 is a Saturday, observed Friday the 3rd; Good Friday April 3.
        let h26 = names(2026);
        assert!(h26.contains(&"2026-07-03".to_string()) && h26.contains(&"2026-04-03".to_string()));
        // 2022: New Year's Day fell on a Saturday: no holiday moved into 2021.
        assert!(!names(2022).iter().any(|d| d.starts_with("2021")));
        assert_eq!(easter(2024), date(2024, 3, 31));
        assert_eq!(
            us_early_closes(2025),
            vec![date(2025, 7, 3), date(2025, 11, 28), date(2025, 12, 24)]
        );
    }

    #[test]
    fn special_sessions_open_and_close() {
        // Muhurat trading, Sunday 8 Nov 2026, 14:20–15:30 IST.
        assert_eq!(state(Market::India, ms("2026-11-08T09:00:00Z")), State::Open);
        assert_eq!(
            state(Market::India, ms("2026-11-08T08:00:00Z")),
            State::Closed(Some(ms("2026-11-08T08:50:00Z")))
        );
        assert!(matches!(
            state(Market::India, ms("2026-11-08T10:05:00Z")),
            State::Closed(_)
        ));
        // A drill Saturday's break between its two windows.
        assert_eq!(
            state(Market::India, ms("2024-01-20T05:00:00Z")),
            State::Closed(Some(ms("2024-01-20T06:00:00Z")))
        );
        assert_eq!(state(Market::India, ms("2024-01-20T06:30:00Z")), State::Open);
        // The daily bar of a Sunday session ends at its close.
        assert_eq!(
            last_close_in(Market::India, ms("2026-11-08T00:00:00Z"), ms("2026-11-09T00:00:00Z")),
            Some(ms("2026-11-08T10:00:00Z"))
        );
        let up = upcoming(Market::India, date(2026, 11, 1), 10);
        assert!(up.contains(&(
            date(2026, 11, 8),
            Special::Session(MUHURAT.into(), hm((14, 20)), hm((15, 30)))
        )));
        assert!(special(Market::Us, date(2026, 11, 8)).is_none());
    }

    #[test]
    fn indias_holidays_are_on_weekdays() {
        for &(y, m, d, name) in NSE_HOLIDAYS {
            let on = date(y, m, d).weekday();
            assert!(!matches!(on, Weekday::Saturday | Weekday::Sunday), "{name} {y}-{m}-{d}");
        }
        assert_eq!(holiday(Market::India, date(2027, 1, 26)), Some("Republic Day"));
        assert_eq!(holiday(Market::India, date(2027, 4, 15)), Some("Shri Ram Navami"));
        assert_eq!(holiday(Market::India, date(2027, 4, 16)), None);
    }

    /// New York time on a date as UTC ms.
    fn ny(d: Date, h: i8, m: i8) -> i64 {
        d.at(h, m, 0, 0)
            .to_zoned(Market::Us.tz())
            .unwrap()
            .timestamp()
            .as_millisecond()
    }

    #[test]
    fn every_us_session_opens_at_0930_and_closes_at_1600_new_york_time() {
        // Every weekday 2025-2027, across each clock change: the open and
        // close are New York times whatever the UTC offset.
        let early: Vec<Date> = (2025..=2027).flat_map(us_early_closes).collect();
        let mut d = date(2025, 1, 1);
        let mut sessions = 0;
        while d < date(2028, 1, 1) {
            let weekend = matches!(
                d.weekday(),
                jiff::civil::Weekday::Saturday | jiff::civil::Weekday::Sunday
            );
            if !weekend && holiday(Market::Us, d).is_none() {
                let (open, close) = (
                    ny(d, 9, 30),
                    if early.contains(&d) { ny(d, 13, 0) } else { ny(d, 16, 0) },
                );
                assert!(
                    matches!(state(Market::Us, open - 60_000), State::Closed(_)),
                    "{d} before the open"
                );
                assert_eq!(state(Market::Us, open), State::Open, "{d} at the open");
                assert_eq!(state(Market::Us, close - 60_000), State::Open, "{d} before the close");
                assert!(matches!(state(Market::Us, close), State::Closed(_)), "{d} at the close");
                assert!(closes_at(Market::Us, close), "{d} close");
                let midnight = ny(d, 0, 0);
                assert_eq!(
                    last_close_in(Market::Us, midnight, midnight + 86_400_000),
                    Some(close),
                    "{d}"
                );
                assert_eq!(us_extended(open - 60_000), Some(Extended::Pre), "{d} pre-market");
                assert_eq!(us_extended(close), Some(Extended::Post), "{d} after hours");
                sessions += 1;
            }
            d = d.tomorrow().unwrap();
        }
        // 252 or so a year.
        assert!((740..=770).contains(&sessions), "{sessions} sessions");
    }

    #[test]
    fn the_weeks_the_clocks_change() {
        // US clocks went forward Sunday 8 Mar 2026 and back Sunday 1 Nov 2026.
        // Friday before (EST): 14:30-21:00 UTC; Monday after (EDT): 13:30-20:00.
        assert_eq!(state(Market::Us, ms("2026-03-06T14:30:00Z")), State::Open);
        assert_eq!(
            state(Market::Us, ms("2026-03-06T21:00:00Z")),
            State::Closed(Some(ms("2026-03-09T13:30:00Z")))
        );
        assert_eq!(state(Market::Us, ms("2026-03-09T19:59:00Z")), State::Open);
        assert!(matches!(
            state(Market::Us, ms("2026-03-09T20:00:00Z")),
            State::Closed(_)
        ));
        // And back: Friday 30 Oct at EDT, Monday 2 Nov at EST.
        assert_eq!(
            state(Market::Us, ms("2026-10-30T20:00:00Z")),
            State::Closed(Some(ms("2026-11-02T14:30:00Z")))
        );
        assert!(matches!(
            state(Market::Us, ms("2026-11-02T14:00:00Z")),
            State::Closed(_)
        ));
        assert_eq!(us_extended(ms("2026-11-02T09:00:00Z")), Some(Extended::Pre));
        assert_eq!(us_extended(ms("2026-11-02T08:30:00Z")), Some(Extended::Night));
        // Forex opens Sunday 17:00 New York: 21:00 UTC on the 8 March change day.
        assert_eq!(
            state(Market::Forex, ms("2026-03-08T20:00:00Z")),
            State::Closed(Some(ms("2026-03-08T21:00:00Z")))
        );
        assert_eq!(
            state(Market::Forex, ms("2026-11-01T21:30:00Z")),
            State::Closed(Some(ms("2026-11-01T22:00:00Z")))
        );
        // India has no clock changes: 09:15-15:30 IST = 03:45-10:00 UTC all year.
        for d in ["2026-03-09", "2026-11-02", "2026-07-01"] {
            assert_eq!(state(Market::India, ms(&format!("{d}T03:45:00Z"))), State::Open, "{d}");
            assert!(matches!(
                state(Market::India, ms(&format!("{d}T10:00:00Z"))),
                State::Closed(_)
            ));
        }
    }

    #[test]
    fn states() {
        // Thursday 2025-07-03, 12:30 New York: open (early close at 13:00).
        assert_eq!(state(Market::Us, ms("2025-07-03T16:30:00Z")), State::Open);
        // 13:30: closed, opens Monday the 7th (the 4th is a holiday).
        assert_eq!(
            state(Market::Us, ms("2025-07-03T17:30:00Z")),
            State::Closed(Some(ms("2025-07-07T13:30:00Z")))
        );
        // India: 10:00 IST on a Monday is open; Holi (14 March 2025) isn't.
        assert_eq!(state(Market::India, ms("2025-03-10T04:30:00Z")), State::Open);
        assert!(matches!(
            state(Market::India, ms("2025-03-14T04:30:00Z")),
            State::Closed(_)
        ));
        // Forex: Saturday is closed, reopening Sunday 17:00 New York.
        assert_eq!(
            state(Market::Forex, ms("2025-07-05T12:00:00Z")),
            State::Closed(Some(ms("2025-07-06T21:00:00Z")))
        );
        assert_eq!(state(Market::Forex, ms("2025-07-07T12:00:00Z")), State::Open);
        assert_eq!(state(Market::Crypto, ms("2025-07-05T12:00:00Z")), State::Open);
    }

    /// Futures keep their exchange's hours, not forex's: the daily break,
    /// the grains' shorter day, the softs' mornings, holidays (issue #171).
    #[test]
    fn futures_keep_their_hours() {
        let of = |id: &str| Market::of(&crate::Symbol::bare(id));
        let shut = |id: &str, t: &str| match state(of(id), ms(t)) {
            State::Open => None,
            State::Closed(next) => Some(jiff::Timestamp::from_millisecond(next.unwrap()).unwrap().to_string()),
        };
        let closed = |id: &str, t: &str, opens: &str| assert_eq!(shut(id, t).as_deref(), Some(opens), "{id} {t}");
        let open = |id: &str, t: &str| assert_eq!(shut(id, t), None, "{id} {t}");
        let (es, gc, corn) = ("CME_MINI:ES1!", "COMEX:GC1!", "CBOT:ZC1!");
        // New York is UTC-5 in winter. The daily break, 17:00 to 18:00.
        open(es, "2026-12-22T21:59:00Z");
        closed(es, "2026-12-22T22:00:00Z", "2026-12-22T23:00:00Z");
        open(es, "2026-12-22T23:00:00Z");
        // Friday 17:00 to Sunday 18:00, in summer time too.
        closed(gc, "2026-12-18T22:00:00Z", "2026-12-20T23:00:00Z");
        closed(gc, "2026-07-10T21:00:00Z", "2026-07-12T22:00:00Z");
        // Christmas Eve is a Thursday: 13:15, metals 13:45, then Sunday.
        open(es, "2026-12-24T18:14:00Z");
        closed(es, "2026-12-24T18:15:00Z", "2026-12-27T23:00:00Z");
        open(gc, "2026-12-24T18:44:00Z");
        closed(gc, "2026-12-27T15:58:47Z", "2026-12-27T23:00:00Z");
        // Thanksgiving stops at 13:00, and is back that evening.
        closed(es, "2026-11-26T18:00:00Z", "2026-11-26T23:00:00Z");
        closed(gc, "2026-11-26T19:30:00Z", "2026-11-26T23:00:00Z");
        // New Year's Eve closes as usual and doesn't open again that week.
        closed(es, "2026-12-31T22:00:00Z", "2027-01-03T23:00:00Z");
        // Corn: 20:00 to 8:45, 9:30 to 14:20; Thanksgiving shut.
        closed(corn, "2026-12-22T14:00:00Z", "2026-12-22T14:30:00Z");
        closed(corn, "2026-12-22T19:20:00Z", "2026-12-23T01:00:00Z");
        closed(corn, "2026-11-26T16:00:00Z", "2026-11-27T01:00:00Z");
        closed("CME:LE1!", "2026-12-22T19:05:00Z", "2026-12-23T14:30:00Z");
        closed("ICEUS:KC1!", "2026-12-22T18:30:00Z", "2026-12-23T09:15:00Z");
        // Dated contracts, and CME's coins, which trade at weekends too.
        assert_eq!(of("CBOT:ZCH2027"), of(corn));
        assert_eq!(of("CBOT:ZN1!"), Market::Futures(Pit::Financial));
        assert_eq!(of("CME:BTC1!"), Market::Crypto);
        // A price of the evening is the next day's.
        let d = |s: &str| ms(&format!("{s}T00:00:00Z"));
        assert_eq!(bar_day(of(es), 0, ms("2026-12-21T23:30:00Z")), d("2026-12-22"));
        assert_eq!(bar_day(of(es), 0, ms("2026-12-26T12:00:00Z")), d("2026-12-24"));
        assert_eq!(bar_day(of(es), 0, ms("2026-12-27T23:30:00Z")), d("2026-12-28"));
        // Free prices are late: asked for a while after the close too.
        assert!(near_trading(of(corn), ms("2026-12-22T19:45:00Z")));
        assert!(!near_trading(of(corn), ms("2026-12-22T20:00:00Z")));
    }

    #[test]
    fn a_stretch_of_trading() {
        let grains = Market::Futures(Pit::Grains);
        let gold = Market::Futures(Pit::Commodity);
        let tokyo = Market::Exchange(Venue::Tokyo);
        for (m, t, want) in [
            (
                Market::Us,
                "2026-12-21T10:00[America/New_York]",
                Some((
                    "2026-12-21T09:30[America/New_York]",
                    "2026-12-21T16:00[America/New_York]",
                )),
            ),
            // Pre-market, a weekend, Christmas, and after an early close.
            (Market::Us, "2026-12-21T09:29[America/New_York]", None),
            (Market::Us, "2026-12-19T12:00[America/New_York]", None),
            (Market::Us, "2026-12-25T12:00[America/New_York]", None),
            (Market::Us, "2026-12-24T13:00[America/New_York]", None),
            (
                Market::India,
                "2026-12-21T09:15[Asia/Kolkata]",
                Some(("2026-12-21T09:15[Asia/Kolkata]", "2026-12-21T15:30[Asia/Kolkata]")),
            ),
            (Market::India, "2026-12-21T15:30[Asia/Kolkata]", None),
            // The daily break, and the evening after it.
            (gold, "2026-12-21T17:30[America/New_York]", None),
            (
                gold,
                "2026-12-21T18:30[America/New_York]",
                Some((
                    "2026-12-21T18:00[America/New_York]",
                    "2026-12-22T17:00[America/New_York]",
                )),
            ),
            (grains, "2026-12-22T09:00[America/New_York]", None),
            (
                grains,
                "2026-12-22T09:30[America/New_York]",
                Some((
                    "2026-12-22T09:30[America/New_York]",
                    "2026-12-22T14:20[America/New_York]",
                )),
            ),
            (tokyo, "2026-12-21T12:00[Asia/Tokyo]", None),
            // Forex runs from Sunday evening to Friday's.
            (
                Market::Forex,
                "2026-12-16T17:00[America/New_York]",
                Some((
                    "2026-12-13T17:00[America/New_York]",
                    "2026-12-18T17:00[America/New_York]",
                )),
            ),
            (Market::Forex, "2026-12-19T12:00[America/New_York]", None),
            (
                Market::Other,
                "2026-12-18T12:00[UTC]",
                Some(("2026-12-14T00:00[UTC]", "2026-12-19T00:00[UTC]")),
            ),
            (Market::Other, "2026-12-20T12:00[UTC]", None),
        ] {
            let at = |s: &str| s.parse::<jiff::Zoned>().unwrap().timestamp().as_millisecond();
            assert_eq!(stretch(m, at(t)), want.map(|(a, b)| (at(a), at(b))), "{m:?} {t}");
        }
        assert_eq!(stretch(Market::Crypto, 0), Some((i64::MIN, i64::MAX)));
        // It says what `state` does, whatever the hour of the year.
        let from = "2026-01-01T00:07[UTC]".parse::<jiff::Zoned>().unwrap().timestamp();
        for m in [
            Market::Us,
            Market::India,
            Market::Forex,
            Market::Other,
            gold,
            grains,
            tokyo,
        ] {
            for k in 0..(365 * 24 * 2) {
                let t = from.as_millisecond() + k * 30 * 60_000;
                assert_eq!(stretch(m, t).is_some(), state(m, t) == State::Open, "{m:?} {t}");
            }
        }
    }

    #[test]
    fn trading_and_closing() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        // Thu 19 Nov 2026: US regular 14:30–21:00 UTC, after hours to 01:00.
        assert!(trading(Market::Us, ms("2026-11-19T10:00:00Z")));
        assert!(trading(Market::Us, ms("2026-11-20T00:30:00Z")));
        assert!(!trading(Market::Us, ms("2026-11-20T02:00:00Z")));
        assert!(closed_between(
            Market::Us,
            ms("2026-11-20T00:59:00Z"),
            ms("2026-11-20T01:05:00Z")
        ));
        assert!(!closed_between(
            Market::Us,
            ms("2026-11-20T01:01:00Z"),
            ms("2026-11-20T09:00:00Z")
        ));
        // India: 03:45–10:00 UTC.
        assert!(closed_between(
            Market::India,
            ms("2026-11-19T09:59:40Z"),
            ms("2026-11-19T10:00:10Z")
        ));
        assert!(!closed_between(
            Market::India,
            ms("2026-11-19T10:00:10Z"),
            ms("2026-11-19T23:00:00Z")
        ));
        assert!(closed_between(
            Market::Forex,
            ms("2026-11-20T21:59:00Z"),
            ms("2026-11-20T22:01:00Z")
        ));
    }

    #[test]
    fn a_price_belongs_to_todays_bar_once_the_session_opens() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let day = ms("2026-11-19T00:00:00Z");
        assert_eq!(session_day(Market::Us, ms("2026-11-19T13:00:00Z")), None);
        assert_eq!(session_day(Market::Us, ms("2026-11-19T15:00:00Z")), Some(day));
        assert_eq!(session_day(Market::Us, ms("2026-11-20T00:30:00Z")), Some(day));
        assert_eq!(session_day(Market::India, ms("2026-11-19T03:00:00Z")), None);
        assert_eq!(session_day(Market::India, ms("2026-11-19T12:00:00Z")), Some(day));
        assert_eq!(session_day(Market::Us, ms("2026-11-21T15:00:00Z")), None);
        assert_eq!(
            session_day(Market::Crypto, ms("2026-11-21T15:00:00Z")),
            Some(ms("2026-11-21T00:00:00Z"))
        );
        // A price's own bar: the last session's while there's none.
        let (d, h) = (|s: &str| ms(&format!("{s}T00:00:00Z")), 3_600_000);
        let fri = d("2026-11-20");
        assert_eq!(bar_day(Market::Us, 0, ms("2026-11-20T14:00:00Z")), d("2026-11-19"));
        assert_eq!(bar_day(Market::Us, 0, ms("2026-11-20T15:00:00Z")), fri);
        assert_eq!(bar_day(Market::Us, 0, ms("2026-11-22T15:00:00Z")), fri);
        // Thanksgiving: still Wednesday's.
        assert_eq!(bar_day(Market::Us, 0, ms("2026-11-26T18:00:00Z")), d("2026-11-25"));
        // Never before the newest bar there is.
        assert_eq!(
            bar_day(Market::Us, fri + 24 * h, ms("2026-11-20T15:00:00Z")),
            fri + 24 * h
        );
        assert_eq!(bar_day(Market::Crypto, 0, ms("2026-11-21T15:00:00Z")), d("2026-11-21"));
        // Currencies: shut at the weekend, Sunday evening is Monday's.
        assert_eq!(bar_day(Market::Forex, fri, ms("2026-11-21T15:00:00Z")), fri);
        assert_eq!(bar_day(Market::Forex, fri, ms("2026-11-22T23:00:00Z")), d("2026-11-23"));
        assert_eq!(bar_day(Market::Forex, fri, ms("2026-11-24T15:00:00Z")), d("2026-11-24"));
    }
}
