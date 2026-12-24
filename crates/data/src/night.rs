//! US stocks' overnight prices (20:00 to 04:00 New York), from Yahoo's batch
//! quotes with `overnightPrice=true` (Blue Ocean's trades, seconds old;
//! checked 24 Dec 2026). Two hundred stocks a request, each with the time it
//! last traded: spark's `fulldayPrice` has the same price but not the time,
//! so a stock nobody traded that night would show its after-hours price as
//! an overnight one.

use crate::provider;
use crate::yahoo::Ext;
use opentern_core::Symbol;
use opentern_core::calendar;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const PER_REQUEST: usize = 200;
/// Prices this fresh serve everyone who asks (the watchlist, the charts and
/// the market overview share one fetch).
const FRESH: Duration = Duration::from_secs(15);

/// A stock's night, as Yahoo's quote has it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Night {
    /// The latest overnight trade and when it was (ms); `None` while nobody
    /// traded.
    pub trade: Option<(f64, i64)>,
    /// The last regular close.
    pub base: f64,
}

impl Night {
    /// The overnight price at `now`, if it traded in the night `now` is in
    /// (hours ago is fine: it's still a quiet stock's price).
    pub(crate) fn ext(&self, now: i64) -> Option<Ext> {
        let from = calendar::us_night_start(now)?;
        let (price, _) = self.trade.filter(|t| t.1 >= from)?;
        Ext::night(now, price, self.base)
    }
}

pub(crate) fn parse(v: &serde_json::Value) -> HashMap<String, Night> {
    let rows = v["quoteResponse"]["result"].as_array();
    rows.into_iter()
        .flatten()
        .filter_map(|q| {
            let good = |k: &str| q[k].as_f64().filter(|p| p.is_finite() && *p > 0.0);
            let time = q["overnightMarketTime"].as_i64().and_then(provider::secs_ms);
            let night = Night {
                trade: good("overnightMarketPrice").zip(time),
                base: good("regularMarketPrice")?,
            };
            Some((q["symbol"].as_str()?.to_string(), night))
        })
        .collect()
}

type Cache = Mutex<HashMap<String, (Instant, Night)>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The night's prices of these Yahoo tickers; nothing outside it. A ticker
/// Yahoo doesn't know is left out, and so is every one it didn't answer for.
pub(crate) fn prices(tickers: &[String]) -> HashMap<String, Night> {
    if tickers.is_empty() || !calendar::us_night(provider::now_ms()) {
        return HashMap::new();
    }
    let mut out = HashMap::new();
    let mut wanted: Vec<String> = Vec::new();
    {
        let mut c = cache().lock().unwrap_or_else(|e| e.into_inner());
        c.retain(|_, (at, _)| at.elapsed() < FRESH);
        for t in tickers {
            match c.get(t) {
                Some((_, n)) => {
                    out.insert(t.clone(), *n);
                }
                None if !wanted.contains(t) => wanted.push(t.clone()),
                None => {}
            }
        }
    }
    let fields = "overnightMarketPrice,overnightMarketTime,regularMarketPrice&overnightPrice=true";
    for chunk in wanted.chunks(PER_REQUEST) {
        let Ok(v) = crate::fundamentals::quotes(chunk, fields) else {
            break;
        };
        let got = parse(&v);
        let now = Instant::now();
        let mut c = cache().lock().unwrap_or_else(|e| e.into_inner());
        c.extend(got.iter().map(|(t, n)| (t.clone(), (now, *n))));
        out.extend(got);
    }
    out
}

/// Yahoo's ticker for a US stock's extended-hours price, whoever its bars
/// come from (`IBKR:BRK.B` is BRK-B there).
pub(crate) fn ticker(s: &Symbol) -> Option<String> {
    if !calendar::has_extended_hours(s) {
        return None;
    }
    let t = match s.exchange() {
        "IBKR" => s.ticker().replace(['.', ' '], "-"),
        _ => crate::yahoo::ticker(&s.id),
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
    (!t.is_empty() && t.chars().all(plain)).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(s: &str) -> i64 {
        s.parse::<jiff::Timestamp>().unwrap().as_millisecond()
    }

    /// Yahoo's reply on 24 Dec 2026, cut to the fields asked for, with a
    /// stock nobody traded and one that last traded the night before.
    #[test]
    fn a_nights_price_is_from_that_night() {
        let v = serde_json::json!({"quoteResponse":{"result":[
            {"symbol":"AAPL","marketState":"OVERNIGHT","regularMarketPrice":342.43,
             "overnightMarketPrice":343.12,"overnightMarketTime":1798086020i64},
            {"symbol":"JPM-PC","marketState":"POSTPOST","regularMarketPrice":25.1},
            {"symbol":"OLD","regularMarketPrice":10.0,"overnightMarketPrice":11.0,
             "overnightMarketTime":1797998400i64},
            {"symbol":"NONE"}
        ],"error":null}});
        let got = parse(&v);
        assert_eq!(got.len(), 3);
        let now = ms("2026-12-24T04:23:30Z");
        let e = got["AAPL"].ext(now).expect("traded");
        assert_eq!(
            (e.session, e.price, e.base),
            (calendar::Extended::Night, 343.12, 342.43)
        );
        assert!((e.change() - 0.2015).abs() < 1e-3);
        assert!(got["JPM-PC"].ext(now).is_none());
        assert!(got["OLD"].ext(now).is_none(), "the night before's");
        // At 04:00 the pre-market begins: the night's price is over.
        assert!(got["AAPL"].ext(ms("2026-12-24T09:00:00Z")).is_none());
        assert!(!e.fresh(ms("2026-12-24T09:00:00Z")));
    }

    #[test]
    fn tickers_for_every_source() {
        let t = |id: &str| ticker(&Symbol::bare(id));
        assert_eq!(t("NASDAQ:AAPL").as_deref(), Some("AAPL"));
        assert_eq!(t("IBKR:BRK.B").as_deref(), Some("BRK-B"));
        assert_eq!(t("IBKR:VOD.LSE"), None);
        assert_eq!(t("NSE:TCS"), None);
        assert_eq!(t("BINANCE:BTCUSDT"), None);
    }
}
