//! Candles that can't be true. A source now and then sends one with a part
//! missing, written as 0: Yahoo's day of a future after midnight New York
//! had an open, high and low of 0 and a good close (issue #186). Everything
//! a source sends goes through here once ([`Checked`], put around every
//! provider in `hub::provider_for`), so the charts, the cache, scripts,
//! alerts, backtests, paper orders and the Screener never see one.
//!
//! What's wrong is only what can't be:
//! - a price that isn't a number;
//! - a price of 0 or less where nothing trades there ([`Prices::Above`]);
//! - elsewhere (rates, yields, oil in April 2020) a 0 that the candle's
//!   other prices rule out ([`Prices::Any`]). Below zero is left alone.
//!
//! A candle without a close isn't one. Without an open, high or low it's
//! drawn from the prices it does have: flat at the close when that's all.
//! A source that can look the day up does so before (`Yahoo::fill_days`).

use crate::provider::{Live, Provider, Result};
use opentern_core::{Bar, Symbol, Timeframe};
use std::sync::Arc;

/// Which prices a symbol can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Prices {
    /// Only above zero: shares, funds, coins, currencies.
    Above,
    /// Zero and below too: futures, rates, yields, and whatever isn't
    /// known from its id (a symbol often comes as its id alone).
    Any,
    /// Worked out or counted, not traded: formulas, indices of our own,
    /// open interest. Any number is right.
    Made,
}

/// From here up, a market doesn't touch exactly 0 and come back within a
/// candle whose other prices are all close together.
const FAR: f64 = 2.0;

/// Which of a candle's prices are missing: open, high, low, close.
type Missing = [bool; 4];

impl Prices {
    /// By a symbol's id, or its name in the cache (`NASDAQ:AAPL#ext`).
    pub fn of(id: &str) -> Prices {
        let id = id.split('#').next().unwrap_or(id);
        if crate::expr::is_custom(id) || crate::expr::is_expr(id) || opentern_core::oi_perp(id).is_some() {
            return Prices::Made;
        }
        let ex = id.split_once(':').map_or("", |(ex, _)| ex);
        match ex {
            "NASDAQ" | "NYSE" | "AMEX" | "NSE" | "BSE" | "FX" | opentern_core::b3::EXCHANGE => Prices::Above,
            _ if opentern_core::CRYPTO_EXCHANGES.contains(&ex) => Prices::Above,
            _ => Prices::Any,
        }
    }

    /// Whether `p` can be a price, `near` being another one of the symbol's.
    pub fn can_be(self, p: f64, near: Option<f64>) -> bool {
        p.is_finite()
            && match self {
                Prices::Above => p > 0.0,
                Prices::Any => p != 0.0 || near.is_none_or(|n| n.abs() < FAR),
                Prices::Made => true,
            }
    }

    /// The parts of `b` that can't be. `near`: a close beside it.
    pub fn missing(self, b: &Bar, near: Option<f64>) -> Missing {
        let all = [b.open, b.high, b.low, b.close];
        let mut out = all.map(|p| !p.is_finite() || (self == Prices::Above && p <= 0.0));
        if self != Prices::Any || all.iter().all(|p| *p != 0.0) {
            return out;
        }
        let rest = || all.into_iter().filter(|p| p.is_finite() && *p != 0.0);
        let (lo, hi) = rest().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p), b.max(p)));
        let zeros = if lo > hi {
            // Nothing but zeros: a rate can be at 0, an index at 7,000 not.
            !self.can_be(0.0, near)
        } else {
            // A high of 0 over a close of 7,377 contradicts itself; a low of
            // 0 under prices that are all near 7,377 only can't be true.
            let body = [b.open, b.close];
            let outside = body.iter().any(|p| *p > b.high || *p < b.low);
            let nearest = lo.abs().min(hi.abs());
            outside || (lo * hi > 0.0 && nearest >= FAR && hi - lo <= nearest * 0.5)
        };
        if zeros {
            for (m, p) in out.iter_mut().zip(all) {
                *m |= p == 0.0;
            }
        }
        out
    }

    /// `b` as it can be: itself nearly always, with what's missing taken
    /// from `before` when that's the same candle seen earlier, else from
    /// the prices it has. High and low take the open and close in. None
    /// without a close.
    pub fn mend(self, b: Bar, before: Option<&Bar>, near: Option<f64>) -> Option<Bar> {
        let miss = self.missing(&b, near);
        if miss[3] {
            return None;
        }
        let same = before.filter(|p| p.time == b.time && miss.contains(&true));
        let mut out = b;
        if miss[0] {
            out.open = same.map_or(b.close, |p| p.open);
        }
        let (mut high, mut low) = (out.open.max(b.close), out.open.min(b.close));
        for (p, gone) in [(b.high, miss[1]), (b.low, miss[2])] {
            if !gone {
                (high, low) = (high.max(p), low.min(p));
            }
        }
        if let Some(p) = same {
            (high, low) = (high.max(p.high), low.min(p.low));
        }
        (out.high, out.low) = (high, low);
        if !(b.volume.is_finite() && b.volume >= 0.0) {
            out.volume = 0.0;
        }
        if let Some(p) = same {
            out.volume = out.volume.max(p.volume);
        }
        out.quote_volume = b.quote_volume.filter(|v| v.is_finite() && *v >= 0.0);
        Some(out)
    }

    /// [`Prices::mend`] over a stretch of history, in place.
    pub fn mend_all(self, bars: &mut Vec<Bar>) {
        let mut near = first_close(bars);
        bars.retain_mut(|b| match self.mend(*b, None, near) {
            Some(m) => {
                *b = m;
                near = Some(m.close);
                true
            }
            None => false,
        });
    }
}

/// The first close that says where the prices are.
pub(crate) fn first_close(bars: &[Bar]) -> Option<f64> {
    bars.iter().map(|b| b.close).find(|c| c.is_finite() && *c != 0.0)
}

/// A source whose candles are looked over before anyone gets them.
pub(crate) struct Checked(pub Arc<dyn Provider>);

impl Checked {
    fn mended(&self, sym: &Symbol, bars: Result<Vec<Bar>>) -> Result<Vec<Bar>> {
        let mut bars = bars?;
        Prices::of(&sym.id).mend_all(&mut bars);
        Ok(bars)
    }
}

impl Provider for Checked {
    fn cache_id(&self, sym: &Symbol) -> String {
        self.0.cache_id(sym)
    }

    fn natives(&self) -> Vec<Timeframe> {
        self.0.natives()
    }

    fn latest(&self, sym: &Symbol, tf: Timeframe, n: usize) -> Result<Vec<Bar>> {
        self.mended(sym, self.0.latest(sym, tf, n))
    }

    fn since(&self, sym: &Symbol, tf: Timeframe, start: i64) -> Result<Vec<Bar>> {
        self.mended(sym, self.0.since(sym, tf, start))
    }

    fn before(&self, sym: &Symbol, tf: Timeframe, end: i64, n: usize) -> Result<Vec<Bar>> {
        self.mended(sym, self.0.before(sym, tf, end, n))
    }

    fn stream(&self, sym: &Symbol, tf: Timeframe, sink: &mut dyn FnMut(Live) -> bool) -> Result<()> {
        let prices = Prices::of(&sym.id);
        let mut last: Option<Bar> = None;
        self.0.stream(sym, tf, &mut |item| {
            let Live::Bar(b) = item else { return sink(item) };
            match prices.mend(b, last.as_ref(), last.map(|b| b.close)) {
                Some(b) => {
                    last = Some(b);
                    sink(Live::Bar(b))
                }
                None => sink(Live::Idle),
            }
        })
    }

    fn recorded(&self) -> bool {
        self.0.recorded()
    }

    fn whole_history(&self, tf: Timeframe) -> bool {
        self.0.whole_history(tf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ES: &str = "CME_MINI:ES1!";

    fn bar(o: f64, h: f64, l: f64, c: f64) -> Bar {
        Bar {
            time: 1,
            open: o,
            high: h,
            low: l,
            close: c,
            volume: 0.0,
            quote_volume: None,
        }
    }

    fn mended(id: &str, b: Bar) -> Option<[f64; 4]> {
        let m = Prices::of(id).mend(b, None, Some(7391.5))?;
        Some([m.open, m.high, m.low, m.close])
    }

    #[test]
    fn a_missing_part_never_reaches_zero() {
        let flat = Some([7377.5; 4]);
        for id in [
            ES,
            "NASDAQ:AAPL",
            "YAHOO:X",
            "IBKR:X",
            "OANDA:X",
            "BINANCE:BTCUSDT",
            "NSE:X",
        ] {
            // Issue #186, as Yahoo sent it.
            assert_eq!(mended(id, bar(0.0, 0.0, 0.0, 7377.5)), flat, "{id}");
            // One part each.
            let (o, h, l, c) = (7387.0, 7393.0, 7374.0, 7377.0);
            assert_eq!(mended(id, bar(0.0, h, l, c)), Some([c, h, l, c]), "{id}");
            assert_eq!(mended(id, bar(o, 0.0, l, c)), Some([o, o, l, c]), "{id}");
            assert_eq!(mended(id, bar(o, h, 0.0, c)), Some([o, h, c, c]), "{id}");
            assert_eq!(mended(id, bar(0.0, h, 0.0, c)), Some([c, h, c, c]), "{id}");
            // No close, no candle.
            assert_eq!(mended(id, bar(o, h, l, 0.0)), None, "{id}");
            assert_eq!(mended(id, bar(0.0, 0.0, 0.0, 0.0)), None, "{id}");
            assert_eq!(mended(id, bar(o, h, l, f64::NAN)), None, "{id}");
            assert_eq!(
                mended(id, bar(f64::NAN, f64::INFINITY, l, c)),
                Some([c, c, l, c]),
                "{id}"
            );
        }
        // Small prices too.
        let yen = bar(0.0, 0.0, 0.0, 0.0068);
        assert_eq!(mended("CME:6J1!", yen), Some([0.0068; 4]));
    }

    #[test]
    fn high_and_low_take_in_the_open_and_close() {
        // GC, 11 Nov 2011: it settled under the day's trades.
        assert_eq!(
            mended("COMEX:GC1!", bar(1779.0, 1779.0, 1779.0, 1777.8)),
            Some([1779.0, 1779.0, 1777.8, 1777.8])
        );
        // The high under the low.
        assert_eq!(
            mended("NASDAQ:AAPL", bar(10.0, 9.0, 11.0, 10.5)),
            Some([10.0, 11.0, 9.0, 10.5])
        );
        let odd = Bar {
            volume: f64::NAN,
            quote_volume: Some(-1.0),
            ..bar(10.0, 11.0, 9.0, 10.5)
        };
        let m = Prices::Above.mend(odd, None, None).unwrap();
        assert_eq!((m.volume, m.quote_volume), (0.0, None));
    }

    /// What's really at or under zero stays, to the last digit.
    #[test]
    fn real_zeros_and_negative_prices_stay() {
        let same = |id: &str, near: f64, b: Bar| {
            let mut all = vec![
                Bar {
                    time: 0,
                    ..bar(near, near, near, near)
                },
                b,
            ];
            let was = all.clone();
            Prices::of(id).mend_all(&mut all);
            assert_eq!(all, was, "{id}");
        };
        // Oil on 20 and 21 April 2020, and a candle that ends or starts at 0.
        same("NYMEX:CL1!", 18.27, bar(17.73, 17.85, -40.32, -37.63));
        same("NYMEX:CL1!", -37.63, bar(-14.0, 13.86, -16.74, 10.01));
        same("NYMEX:CL1!", 1.2, bar(1.2, 1.3, 0.0, 0.05));
        same("NYMEX:CL1!", 0.05, bar(0.0, 0.05, -2.0, -1.5));
        same("NYMEX:CL1!", -1.5, bar(-1.5, 0.0, -2.0, -0.5));
        // Yields and rates at or under 0.
        same("TVC:US03MY", 0.003, bar(0.003, 0.005, 0.0, 0.003));
        same("TVC:US03MY", 0.003, bar(0.0, 0.0, 0.0, 0.0));
        same("TVC:US03MY", 0.0, bar(-0.05, -0.02, -0.1, -0.09));
        same(opentern_core::FED_FUNDS, 0.04, bar(0.0, 0.0, 0.0, 0.0));
        // Formulas and open interest are any number.
        same("NASDAQ:AAPL - NASDAQ:MSFT", 40.0, bar(0.0, 45.0, 0.0, 44.0));
        same("BINANCE:BTCUSDT.P_OI", 90.0, bar(0.0, 0.0, 0.0, 0.0));
    }

    /// Live, the candle keeps the open, high and low it had.
    #[test]
    fn a_live_candle_keeps_what_was_seen_of_it() {
        struct Sends(Vec<Bar>);
        impl Provider for Sends {
            fn natives(&self) -> Vec<Timeframe> {
                Vec::new()
            }
            fn latest(&self, _: &Symbol, _: Timeframe, _: usize) -> Result<Vec<Bar>> {
                Ok(self.0.clone())
            }
            fn since(&self, _: &Symbol, _: Timeframe, _: i64) -> Result<Vec<Bar>> {
                Ok(self.0.clone())
            }
            fn before(&self, _: &Symbol, _: Timeframe, _: i64, _: usize) -> Result<Vec<Bar>> {
                Ok(self.0.clone())
            }
            fn stream(&self, _: &Symbol, _: Timeframe, sink: &mut dyn FnMut(Live) -> bool) -> Result<()> {
                let _ = self.0.iter().all(|b| sink(Live::Bar(*b)));
                Ok(())
            }
        }
        let at = |time, b| Bar { time, ..b };
        let p = Checked(Arc::new(Sends(vec![
            at(1, bar(10.0, 12.0, 9.0, 11.0)),
            at(1, bar(0.0, 0.0, 0.0, 13.0)),
            at(1, bar(0.0, 0.0, 0.0, 0.0)),
            at(2, bar(0.0, 0.0, 0.0, 14.0)),
        ])));
        let (sym, tf) = (Symbol::bare("OANDA:EUR_USD"), Timeframe::parse("1m").unwrap());
        let mut got = Vec::new();
        p.stream(&sym, tf, &mut |item| {
            if let Live::Bar(b) = item {
                got.push((b.time, [b.open, b.high, b.low, b.close]));
            }
            true
        })
        .unwrap();
        assert_eq!(
            got,
            [
                (1, [10.0, 12.0, 9.0, 11.0]),
                (1, [10.0, 13.0, 9.0, 13.0]),
                (2, [14.0; 4])
            ]
        );
        for bars in [p.latest(&sym, tf, 9), p.since(&sym, tf, 0), p.before(&sym, tf, 9, 9)] {
            assert!(bars.unwrap().iter().all(|b| b.low > 0.0));
        }
    }
}
