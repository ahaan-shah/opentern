//! Which prices a paper order can fill on: only ones from its market's
//! regular hours. While it's shut, orders wait; after the open they go on
//! waiting until a price is known to be from after it (a quote can still be
//! yesterday's close, and free futures prices are ten minutes late). US
//! stocks' pre-market, after-hours and overnight prices never fill one.
//! Everything that places or fills an order asks here (`App::paper_price`).

use crate::app::App;
use crate::chart::Chart;
use opentern_core::calendar::{self, Market, State};
use opentern_core::{AssetKind, Symbol, bartime};
use opentern_data::{expr, hub};
use std::collections::HashMap;

/// The closing print is given this long to come in (as for alerts:
/// `strategy::settles_at`).
const PRINT: i64 = 60_000;
/// How long today's daily bar may take to show up after the open. Until
/// then a quote without one is from before.
const FIRST_BAR: i64 = 5 * 60_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum When {
    /// Orders fill; this trading began then (ms).
    Now(i64),
    /// It just closed, then (ms): the last prices still fill what was
    /// placed before.
    Closing(i64),
    /// No price since the open yet.
    Waits,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Price {
    /// What fills an order; the last one seen when it waits.
    pub price: Option<f64>,
    pub when: When,
}

impl Price {
    pub fn waits(&self) -> bool {
        !matches!(self.when, When::Now(_))
    }
}

/// An unbroken stretch of trading.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Session {
    since: i64,
    until: i64,
    /// It's over; only its last prices are still coming in.
    over: bool,
    /// Prices that come now can't be from before it.
    settled: bool,
    /// The day's first in a stock market, just begun: a source with no
    /// daily bar for today has nothing from it yet.
    fresh: bool,
}

/// When every one of these markets trades around `t`: a formula needs all
/// its legs.
fn trading(markets: &[Market], t: i64) -> Option<(i64, i64)> {
    markets.iter().try_fold((i64::MIN, i64::MAX), |(from, to), m| {
        let (a, b) = calendar::stretch(*m, t)?;
        Some((from.max(a), to.min(b)))
    })
}

impl Session {
    fn at(markets: &[Market], late: i64, now: i64) -> Option<Session> {
        let (over, (since, until)) = match trading(markets, now) {
            Some(x) => (false, x),
            None => (true, trading(markets, now - late - PRINT)?),
        };
        let first = match markets {
            [m @ (Market::Us | Market::India | Market::Exchange(_))] => {
                let day = bartime::date_of(bartime::local_day(since, &m.tz()));
                calendar::windows_on(*m, day).first().is_some_and(|w| w.0 == since)
            }
            _ => false,
        };
        let age = now.saturating_sub(since);
        Some(Session {
            since,
            until,
            over,
            settled: over || age >= late,
            fresh: first && !over && age < late + FIRST_BAR,
        })
    }
}

/// Whether a price is from a session.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Origin {
    It,
    /// From before it, or after it.
    Elsewhere,
    Unknown,
}

fn of_chart(c: &Chart, market: Market, s: &Session) -> Origin {
    let bars = c.live_bars();
    let Some(last) = bars.last() else {
        return Origin::Elsewhere;
    };
    let tz = jiff::tz::TimeZone::get(&c.symbol.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
    let opens = |t| bartime::bar_opens(c.tf, t, &tz, market);
    let end = crate::strategy::bar_end(&c.symbol, c.tf, last.time, c.ext);
    if s.over && (opens(last.time) >= s.until || (c.ext && end > s.until)) {
        return Origin::Elsewhere;
    }
    if opens(last.time) >= s.since {
        // (A source may start the first bar flat on yesterday's price.)
        let mut its = bars.iter().rev().take_while(|b| opens(b.time) >= s.since);
        return match its.any(|b| b.volume > 0.0 || b.high > b.low) {
            true => Origin::It,
            false => Origin::Unknown,
        };
    }
    if end <= s.since {
        Origin::Elsewhere
    } else {
        Origin::Unknown
    }
}

/// `traded`: when the quote's price traded at the earliest.
fn of_quote(traded: Option<i64>, s: &Session) -> Origin {
    match traded {
        Some(t) if t >= s.since => Origin::It,
        Some(_) if s.fresh => Origin::Elsewhere,
        _ => Origin::Unknown,
    }
}

/// The last price a source had before a session, to tell its first new one
/// by when nothing else does.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    price: f64,
    /// The session it's from before (its start).
    before: Option<i64>,
    /// The session it has moved in.
    moved: Option<i64>,
}

impl Seen {
    fn shut(price: f64, before: Option<i64>) -> Seen {
        Seen {
            price,
            before,
            moved: None,
        }
    }

    /// Whether `price` is another than the one before the session, or one
    /// has been.
    fn moves(&mut self, price: f64, s: &Session) -> bool {
        if self.moved == Some(s.since) {
            return true;
        }
        if !s.settled || self.before != Some(s.since) {
            *self = Seen::shut(price, Some(s.since));
            return false;
        }
        if price != self.price {
            self.moved = Some(s.since);
        }
        self.moved.is_some()
    }
}

/// By symbol, and whether it's a chart's price or the quote's.
pub(crate) type SeenPrices = HashMap<(String, bool), Seen>;

/// How late the free prices of `s` are (ms).
fn late(s: &Symbol) -> i64 {
    hub::delayed_minutes(s).unwrap_or(0) as i64 * 60_000
}

impl App {
    /// The symbols a price is made of: a formula's or an index's legs, or
    /// itself.
    fn paper_legs(&self, id: &str) -> Vec<Symbol> {
        let formula = expr::custom_formula(id).unwrap_or_else(|| id.to_string());
        match expr::parse(&formula) {
            Some((_, legs)) if expr::is_expr(&formula) && !legs.is_empty() => {
                legs.iter().map(|l| self.paper_symbol(l)).collect()
            }
            _ => vec![self.paper_symbol(id)],
        }
    }

    fn paper_symbol(&self, id: &str) -> Symbol {
        let mut s = Symbol::bare(id);
        // (Yahoo's own tickers don't say what they are.)
        if s.exchange() == "YAHOO" {
            let charts = crate::desk::charts(&self.chart, &self.slots, &self.desks);
            let listed = || self.watchlists.iter().flat_map(|w| w.symbols()).find(|x| x.id == id);
            let known = charts.map(|c| &c.symbol).find(|x| x.id == id).cloned();
            s = known.or_else(listed).unwrap_or(s);
        }
        if matches!(Market::of(&s), Market::Futures(_)) {
            s.kind = AssetKind::Futures;
        }
        s
    }

    /// A symbol's price for paper orders, and whether they fill on it now.
    pub(crate) fn paper_price(&mut self, id: &str) -> Price {
        let last = self.last_price(id);
        let legs = self.paper_legs(id);
        let markets: Vec<Market> = legs.iter().map(Market::of).collect();
        // Never shut.
        if markets.iter().all(|m| *m == Market::Crypto) {
            return Price {
                price: last,
                when: When::Now(i64::MIN),
            };
        }
        let now = self.paper.now();
        let late = legs.iter().map(late).max().unwrap_or(0);
        let session = Session::at(&markets, late, now);
        let quote = self.quote(id).map(|q| {
            let q = self.paper.quoted.get(id).copied().unwrap_or((q.0, None));
            (q.0, session.map_or(Origin::Unknown, |s| of_quote(q.1, &s)))
        });
        let mut chart = None;
        for c in crate::desk::charts(&self.chart, &self.slots, &self.desks) {
            if c.symbol.id != id || c.status != hub::Status::Live {
                continue;
            }
            let Some(p) = c.last_price() else { continue };
            let from = session.map_or(Origin::Unknown, |s| of_chart(c, markets[0], &s));
            if from == Origin::It || chart.is_none() {
                chart = Some((p, from));
            }
            if from == Origin::It {
                break;
            }
        }
        let sources = [(true, chart), (false, quote)];
        let Some(s) = session else {
            let next = match (markets.as_slice(), now) {
                ([m], now) => match calendar::state(*m, now) {
                    State::Closed(at) => at,
                    State::Open => None,
                },
                _ => None,
            };
            for (k, x) in sources {
                if let Some((p, _)) = x {
                    self.paper.seen.insert((id.to_string(), k), Seen::shut(p, next));
                }
            }
            return Price {
                price: last,
                when: When::Waits,
            };
        };
        let mut good = sources
            .iter()
            .find_map(|(_, x)| x.filter(|x| x.1 == Origin::It))
            .map(|x| x.0);
        for (k, x) in sources {
            let Some((p, Origin::Unknown)) = x else { continue };
            let seen = self.paper.seen.entry((id.to_string(), k));
            if seen.or_insert(Seen::shut(p, None)).moves(p, &s) {
                good = good.or(Some(p));
            }
        }
        match good {
            Some(p) => Price {
                price: Some(p),
                when: if s.over {
                    When::Closing(s.until)
                } else {
                    When::Now(s.since)
                },
            },
            None => Price {
                price: last,
                when: When::Waits,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentern_core::{Bar, Timeframe};

    fn ms(s: &str) -> i64 {
        format!("{s}[America/New_York]")
            .parse::<jiff::Zoned>()
            .unwrap()
            .timestamp()
            .as_millisecond()
    }

    /// Just after the open a chart's last bar can still be the day before's,
    /// or a flat one started on its price; with extended hours on, the one
    /// after the close isn't the session's.
    #[test]
    fn a_charts_price_goes_by_its_last_bar() {
        let mut d = crate::drive::Driver::new("paper-chart-bars");
        d.frame(vec![]);
        let c = &mut d.app.chart;
        c.symbol = Symbol {
            timezone: "America/New_York".into(),
            ..Symbol::bare("NASDAQ:AAPL")
        };
        let bar = |t: &str, high: f64, volume: f64| Bar {
            time: ms(t),
            open: 100.0,
            high,
            low: 100.0,
            close: 100.0,
            volume,
            quote_volume: None,
        };
        let mut look = |tf: &str, ext: bool, bars: Vec<Bar>, now: &str| {
            c.tf = Timeframe::parse(tf).unwrap();
            c.ext = ext;
            let id = c.id;
            c.apply_deferred(opentern_data::Event::Bars {
                chart: id,
                bars,
                complete: true,
            });
            let s = Session::at(&[Market::Us], 0, ms(now)).unwrap();
            of_chart(c, Market::Us, &s)
        };
        let friday = bar("2026-12-18T15:59", 101.0, 5.0);
        let (at, late) = ("2026-12-21T09:30:10", "2026-12-21T16:00:20");
        assert_eq!(look("1m", false, vec![friday], at), Origin::Elsewhere);
        let flat = bar("2026-12-21T09:30", 100.0, 0.0);
        assert_eq!(look("1m", false, vec![friday, flat], at), Origin::Unknown);
        let traded = bar("2026-12-21T09:30", 100.0, 9.0);
        assert_eq!(look("1m", false, vec![friday, traded], at), Origin::It);
        // Pre-market, still the newest.
        let pre = bar("2026-12-21T09:29", 103.0, 9.0);
        assert_eq!(look("1m", true, vec![friday, pre], at), Origin::Elsewhere);
        // The closing print, and after hours.
        let close = bar("2026-12-21T15:59", 101.0, 9.0);
        let post = bar("2026-12-21T16:00", 101.0, 9.0);
        assert_eq!(look("1m", true, vec![close], late), Origin::It);
        assert_eq!(look("1m", true, vec![close, post], late), Origin::Elsewhere);
        // Daily bars, dated at 00:00 UTC.
        let day = |d: i64| Bar {
            time: (ms("2026-12-21T00:00") / bartime::DAY + d) * bartime::DAY,
            ..traded
        };
        assert_eq!(look("1D", false, vec![day(-3)], at), Origin::Elsewhere);
        assert_eq!(look("1D", false, vec![day(-3), day(0)], at), Origin::It);
    }

    /// Prices ten minutes late: for that long after the open, a new one is
    /// from before it; after the close, one from before it still counts.
    #[test]
    fn late_prices_wait_out_their_delay() {
        const LATE: i64 = 10 * 60_000;
        let gold = [Market::of(&Symbol::bare("COMEX:GC1!"))];
        let at = |t: &str| Session::at(&gold, LATE, ms(t));
        let s = at("2026-12-20T18:05").unwrap();
        let mut seen = Seen::shut(10.0, Some(s.since));
        assert!(!seen.moves(11.0, &s), "a late one");
        let s = at("2026-12-20T18:11").unwrap();
        assert!(!seen.moves(11.0, &s));
        assert!(seen.moves(12.0, &s));
        let s = at("2026-12-21T17:09").unwrap();
        assert!(s.over && s.until == ms("2026-12-21T17:00"));
        assert_eq!(at("2026-12-21T17:12"), None);
        // One kept from an earlier weekend tells nothing about this one.
        let mut old = Seen::shut(10.0, Some(ms("2026-12-13T18:00")));
        let s = at("2026-12-20T18:30").unwrap();
        assert!(!old.moves(11.0, &s) && old.moves(12.0, &s));
    }
}
