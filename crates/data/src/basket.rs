//! Live bars for many of Yahoo's symbols at once, for an index's chart.
//! Each one polled on its own every 10 seconds came to 300 requests a
//! minute for fifty members, and everything else waited behind them. Here
//! their prices come together, twenty a request, on the bar each one is on;
//! and each one's own bars (exact highs, lows and closes) come in turn,
//! once a minute.

use crate::builder::BarBuilder;
use crate::provider::{self, Error, Provider, Result};
use crate::yahoo::{POLL, poll_due, ticker};
use opentern_core::calendar::{self, Market, State};
use opentern_core::{Bar, Symbol, Timeframe, Unit};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Fewer than this are as well asked one by one.
pub const MANY: usize = 3;
/// How often each one's own bars are asked for: intraday ones close often.
const OWN: Duration = Duration::from_secs(60);
const OWN_DAYS: Duration = Duration::from_secs(300);

/// Whether a symbol's prices come in batches (Yahoo rounds currencies
/// there).
pub fn batched(s: &Symbol) -> bool {
    crate::hub::yahoo_routed(s) && !ticker(&s.id).ends_with("=X")
}

pub struct Leg {
    /// Its place among the index's legs.
    pub at: usize,
    pub symbol: Symbol,
    pub provider: Arc<dyn Provider>,
    /// Its newest bar.
    pub bar: Option<Bar>,
}

/// The bar a price at `now` makes of a symbol's newest one: moved, or the
/// next one started. `None` when it changes nothing. Prices that come `late`
/// (ms) are on the bar they traded in.
fn with_price(
    m: Market,
    tz: &jiff::tz::TimeZone,
    tf: Timeframe,
    newest: Bar,
    price: f64,
    now: i64,
    late: i64,
) -> Option<Bar> {
    let at = now - late;
    if !(price.is_finite() && price > 0.0) || calendar::auction(m, at) {
        return None;
    }
    let time = match tf.unit {
        Unit::Day if tf.count == 1 => calendar::bar_day(m, newest.time, at),
        // (After the close an intraday bar keeps the last trade in it.)
        _ if tf.is_intraday() && calendar::state(m, at) != State::Open => return None,
        _ => BarBuilder::new(tf, tz.clone(), Some(newest))
            .bucket(at)
            .max(newest.time),
    };
    if time > newest.time {
        return Some(Bar {
            time,
            open: price,
            high: price,
            low: price,
            close: price,
            quote_volume: None,
            volume: 0.0,
        });
    }
    (newest.close != price).then(|| Bar {
        high: newest.high.max(price),
        low: newest.low.min(price),
        close: price,
        ..newest
    })
}

/// Follows `legs` until `tell` says stop, telling each one's new bars.
pub fn follow(
    mut legs: Vec<Leg>,
    tf: Timeframe,
    tell: &mut dyn FnMut(usize, Result<Bar>) -> bool,
    stop: &dyn Fn() -> bool,
) {
    struct Kept {
        market: Market,
        tz: jiff::tz::TimeZone,
        ticker: String,
        priced: i64,
        own: Instant,
    }
    let every = if tf.is_intraday() { OWN } else { OWN_DAYS };
    let step = every / legs.len().max(1) as u32;
    let start = Instant::now();
    let mut kept: Vec<Kept> = Vec::new();
    for (k, l) in legs.iter().enumerate() {
        kept.push(Kept {
            market: Market::of(&l.symbol),
            tz: jiff::tz::TimeZone::get(&l.symbol.timezone).unwrap_or(jiff::tz::TimeZone::UTC),
            ticker: ticker(&l.symbol.id),
            priced: 0,
            // One without a bar yet at once, the others in turn.
            own: if l.bar.is_none() {
                start
            } else {
                start + step * (k as u32 + 1)
            },
        });
    }
    // What's already there makes the first live bar.
    for l in &legs {
        if let Some(b) = l.bar
            && !tell(l.at, Ok(b))
        {
            return;
        }
    }
    while !stop() {
        let now = provider::now_ms();
        let due: Vec<usize> = (0..legs.len())
            .filter(|k| poll_due(kept[*k].market, kept[*k].priced, now))
            .collect();
        if !due.is_empty() {
            let tickers: Vec<String> = due.iter().map(|k| kept[*k].ticker.clone()).collect();
            // (Another list may have just asked for the same ones.)
            let age = Duration::from_millis(POLL as u64 / 2);
            // One at a time: charts on the same index use each other's.
            static ASKING: Mutex<()> = Mutex::new(());
            let asking = ASKING.lock().unwrap_or_else(|e| e.into_inner());
            let sparks = crate::overview::sparks_within(&tickers, "5d", age);
            drop(asking);
            for k in due {
                let (l, x) = (&mut legs[k], &mut kept[k]);
                x.priced = now;
                let Some(s) = sparks.get(&x.ticker) else {
                    if sparks.is_empty() && !tell(l.at, Err(Error::Offline)) {
                        return;
                    }
                    continue;
                };
                let indian = matches!(l.symbol.exchange(), "NSE" | "BSE");
                let Some((price, _)) = s.quote(indian) else { continue };
                let late = crate::hub::late(&l.symbol);
                let Some(b) = l.bar.and_then(|b| with_price(x.market, &x.tz, tf, b, price, now, late)) else {
                    continue;
                };
                l.bar = Some(b);
                if !tell(l.at, Ok(b)) {
                    return;
                }
            }
        }
        // One's own bars at a time.
        let turn = (0..legs.len())
            .filter(|k| kept[*k].own <= Instant::now())
            .min_by_key(|k| kept[*k].own);
        if let Some(k) = turn {
            let (l, x) = (&mut legs[k], &mut kept[k]);
            let shut = calendar::state(x.market, provider::now_ms()) != State::Open;
            x.own = Instant::now() + if shut { OWN_DAYS } else { every };
            // From the bar before the newest: it may have closed since.
            let from = l.bar.map_or(0, |b| b.time) - tf.millis().unwrap_or(86_400_000);
            match l.provider.since(&l.symbol, tf, from.max(0)) {
                Ok(bars) => {
                    for b in bars {
                        if l.bar.is_none_or(|n| b.time >= n.time) {
                            l.bar = Some(b);
                        }
                        if !tell(l.at, Ok(b)) {
                            return;
                        }
                    }
                }
                Err(e) => {
                    if !tell(l.at, Err(e)) {
                        return;
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_price_moves_the_bar_its_on_or_starts_the_next() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let bar = |time: i64| Bar {
            time,
            open: 10.0,
            high: 12.0,
            low: 9.0,
            close: 11.0,
            quote_volume: None,
            volume: 5.0,
        };
        let ny = jiff::tz::TimeZone::get("America/New_York").unwrap();
        let hour = Timeframe::parse("1h").unwrap();
        let day = Timeframe::parse("1D").unwrap();
        // Friday 18 December 2026: 09:30 to 16:00 is 14:30 to 21:00 UTC.
        let at = |tf, b, p, t: &str| with_price(Market::Us, &ny, tf, bar(ms(b)), p, ms(t), 0);
        let b = at(hour, "2026-12-18T15:30:00Z", 13.0, "2026-12-18T16:10:00Z").unwrap();
        assert_eq!(
            (b.time, b.open, b.high, b.close),
            (ms("2026-12-18T15:30:00Z"), 10.0, 13.0, 13.0)
        );
        // Stocks' hours start at half past.
        let b = at(hour, "2026-12-18T15:30:00Z", 13.0, "2026-12-18T16:31:00Z").unwrap();
        assert_eq!((b.time, b.open, b.volume), (ms("2026-12-18T16:30:00Z"), 13.0, 0.0));
        // Nothing new, or not a trade in that bar.
        assert!(at(hour, "2026-12-18T15:30:00Z", 11.0, "2026-12-18T16:10:00Z").is_none());
        assert!(at(hour, "2026-12-18T20:30:00Z", 13.0, "2026-12-18T21:10:00Z").is_none());
        // Days: the close after the bell, the next one from Monday's open.
        let fri = "2026-12-18T00:00:00Z";
        assert_eq!(at(day, fri, 13.0, "2026-12-18T21:10:00Z").unwrap().time, ms(fri));
        assert_eq!(at(day, fri, 13.0, "2026-12-20T15:00:00Z").unwrap().time, ms(fri));
        assert!(at(day, fri, 13.0, "2026-12-21T14:20:00Z").is_none(), "the auction's");
        let b = at(day, fri, 13.0, "2026-12-21T14:31:00Z").unwrap();
        assert_eq!(b.time, ms("2026-12-21T00:00:00Z"));
    }

    /// A future's price is 10 minutes old: it's on the candle it traded in,
    /// not on the one the clock is in.
    #[test]
    fn a_late_price_stays_on_its_own_bar() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let ny = jiff::tz::TimeZone::get("America/New_York").unwrap();
        let es = Market::of(&Symbol::bare("CME_MINI:ES1!"));
        let after = |tf: &str, newest: &str, now: &str| {
            let newest = Bar {
                time: ms(newest),
                open: 10.0,
                high: 12.0,
                low: 9.0,
                close: 11.0,
                quote_volume: None,
                volume: 5.0,
            };
            let tf = Timeframe::parse(tf).unwrap();
            with_price(es, &ny, tf, newest, 13.0, ms(now), 600_000).map(|b| b.time)
        };
        // Friday 18 December 2026, shut from 17:00 New York (22:00 UTC).
        let (nine, ten) = ("2026-12-18T14:00:00Z", "2026-12-18T15:00:00Z");
        assert_eq!(after("1h", nine, "2026-12-18T15:09:00Z"), Some(ms(nine)));
        assert_eq!(after("1h", nine, "2026-12-18T15:10:00Z"), Some(ms(ten)));
        // The last ones come after the close, and none later.
        let last = "2026-12-18T21:00:00Z";
        assert_eq!(after("1h", last, "2026-12-18T22:09:00Z"), Some(ms(last)));
        assert_eq!(after("1h", last, "2026-12-18T22:10:00Z"), None);
        // Monday's day starts on Sunday at 18:00, its first price at 18:10.
        let fri = "2026-12-18T00:00:00Z";
        assert_eq!(after("1D", fri, "2026-12-20T23:09:00Z"), None);
        let mon = ms("2026-12-21T00:00:00Z");
        assert_eq!(after("1D", fri, "2026-12-20T23:10:00Z"), Some(mon));
    }
}
