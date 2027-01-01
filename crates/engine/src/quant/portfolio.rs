//! Portfolio backtests: one strategy on several symbols, each with its own
//! slice of the capital, combined into one equity curve on the union of
//! their bar times (a symbol's equity holds between its bars, and before
//! its first bar it's just its capital). Profit, return and CAGR are of
//! closed trades, as in each symbol's row and the Strategy Report; the
//! curve, drawdown, Sharpe and Sortino count open ones too.

use super::Summary;
use crate::Broker;
use crate::report::{excursions, monthly_returns_at, sharpe_sortino};
use opentern_core::Bar;
use serde::{Deserialize, Serialize};

/// One symbol's run.
pub struct Leg<'a> {
    pub symbol: String,
    pub bars: &'a [Bar],
    pub broker: &'a Broker,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LegRow {
    pub symbol: String,
    pub capital: f64,
    pub summary: Summary,
    /// Buy and hold on this symbol over its bars, percent.
    pub buy_hold_pct: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PortfolioResult {
    pub legs: Vec<LegRow>,
    pub equity: Vec<(i64, f64)>,
    pub initial_capital: f64,
    pub net_profit: f64,
    pub net_profit_pct: f64,
    pub total_trades: usize,
    pub percent_profitable: f64,
    pub profit_factor: f64,
    pub max_drawdown: f64,
    pub max_drawdown_pct: f64,
    pub sharpe: f64,
    pub sortino: f64,
    pub cagr: f64,
    /// Equal-weight buy and hold of every symbol, percent.
    pub buy_hold_pct: f64,
    /// Correlation of the legs' equity changes from day to day, `corr[i][j]`
    /// (bar to bar when there are under 20 days).
    pub correlation: Vec<Vec<f64>>,
}

fn pearson(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    if n < 3 {
        return f64::NAN;
    }
    let (ma, mb) = (
        a[..n].iter().sum::<f64>() / n as f64,
        b[..n].iter().sum::<f64>() / n as f64,
    );
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for i in 0..n {
        let (x, y) = (a[i] - ma, b[i] - mb);
        sab += x * y;
        saa += x * x;
        sbb += y * y;
    }
    if saa > 0.0 && sbb > 0.0 {
        sab / (saa * sbb).sqrt()
    } else {
        f64::NAN
    }
}

/// A day's number, from the evening before in New York, where forex and
/// futures begin theirs: one day's bars are stamped hours apart across
/// markets (Mumbai's open, New York's, UTC midnight), and compared by their
/// times none of them would ever meet.
fn day(t: i64) -> i64 {
    (t + 3 * 3_600_000).div_euclid(86_400_000)
}

/// How alike the legs' equity moves, over the days both have bars on.
fn correlation(legs: &[Leg], on: &[std::ops::Range<usize>]) -> Vec<Vec<f64>> {
    let ends = |by: fn(i64) -> i64| -> Vec<Vec<(i64, f64)>> {
        legs.iter()
            .zip(on)
            .map(|(l, w)| {
                let mut v: Vec<(i64, f64)> = Vec::new();
                for (b, e) in l.bars[w.clone()].iter().zip(&l.broker.equity[w.clone()]) {
                    match v.last_mut() {
                        Some(x) if x.0 == by(b.time) => x.1 = *e,
                        _ => v.push((by(b.time), *e)),
                    }
                }
                v
            })
            .collect()
    };
    let mut at = ends(day);
    if at.iter().map(Vec::len).max().unwrap_or(0) < 20 {
        at = ends(|t| t);
    }
    let pair = |a: &[(i64, f64)], b: &[(i64, f64)]| {
        let (mut x, mut y, mut j) = (Vec::new(), Vec::new(), 0);
        for (t, e) in a {
            while j < b.len() && b[j].0 < *t {
                j += 1;
            }
            if b.get(j).is_some_and(|o| o.0 == *t) {
                x.push(*e);
                y.push(b[j].1);
            }
        }
        let moves = |v: &[f64]| -> Vec<f64> { v.windows(2).map(|w| w[1] - w[0]).collect() };
        pearson(&moves(&x), &moves(&y))
    };
    let mut out = vec![vec![1.0; legs.len()]; legs.len()];
    for i in 0..legs.len() {
        for j in 0..i {
            out[i][j] = pair(&at[i], &at[j]);
            out[j][i] = out[i][j];
        }
    }
    out
}

pub fn combine(legs: &[Leg]) -> PortfolioResult {
    // Each on the dates it traded in.
    let on: Vec<std::ops::Range<usize>> = legs.iter().map(|l| l.broker.window(l.bars)).collect();
    let mut times: Vec<i64> = legs
        .iter()
        .zip(&on)
        .flat_map(|(l, w)| match l.broker.span {
            Some(_) => l.bars[w.clone()].iter(),
            None => l.bars.iter(),
        })
        .map(|b| b.time)
        .collect();
    times.sort_unstable();
    times.dedup();
    let cap: f64 = legs.iter().map(|l| l.broker.props.initial_capital).sum();
    // Each leg's equity on the union grid.
    let grids: Vec<Vec<f64>> = legs
        .iter()
        .zip(&on)
        .map(|(l, w)| {
            let n = w.end;
            let mut k = w.start;
            let mut cur = l.broker.props.initial_capital;
            times
                .iter()
                .map(|&t| {
                    while k < n && l.bars[k].time <= t {
                        cur = l.broker.equity[k];
                        k += 1;
                    }
                    cur
                })
                .collect()
        })
        .collect();
    let total: Vec<f64> = (0..times.len()).map(|i| grids.iter().map(|g| g[i]).sum()).collect();
    let rows: Vec<LegRow> = legs
        .iter()
        .zip(&on)
        .map(|(l, w)| {
            let n = l.bars.len().min(l.broker.equity.len());
            let bh = match (l.bars[w.clone()].first(), l.bars[w.clone()].last()) {
                (Some(a), Some(b)) if a.open > 0.0 => (b.close / a.open - 1.0) * 100.0,
                _ => 0.0,
            };
            LegRow {
                symbol: l.symbol.clone(),
                capital: l.broker.props.initial_capital,
                summary: Summary::of_run(l.broker, &l.bars[..n]),
                buy_hold_pct: bh,
            }
        })
        .collect();
    let pnls: Vec<f64> = legs
        .iter()
        .flat_map(|l| l.broker.trades.iter().map(|t| t.pnl))
        .collect();
    let gp: f64 = pnls.iter().filter(|p| **p > 0.0).sum();
    let gl: f64 = -pnls.iter().filter(|p| **p < 0.0).sum::<f64>();
    let net: f64 = pnls.iter().sum();
    let final_eq = cap + net;
    let (dd, _, _) = excursions(&total, true);
    let mut peak = f64::NEG_INFINITY;
    let mut dd_pct = 0.0f64;
    for &v in &total {
        peak = peak.max(v);
        if peak > 0.0 {
            dd_pct = dd_pct.max((peak - v) / peak * 100.0);
        }
    }
    let rets = monthly_returns_at(cap, times.iter().copied(), &total);
    // (One strategy on every symbol, so one risk-free rate.)
    let risk_free = legs.first().map_or(2.0, |l| l.broker.props.risk_free_rate);
    let (sharpe, sortino) = sharpe_sortino(&rets, risk_free);
    let days = match (times.first(), times.last()) {
        (Some(a), Some(b)) => (b - a) as f64 / 86_400_000.0,
        _ => 0.0,
    };
    let correlation = correlation(legs, &on);
    PortfolioResult {
        buy_hold_pct: if rows.is_empty() {
            0.0
        } else {
            rows.iter().map(|r| r.buy_hold_pct).sum::<f64>() / rows.len() as f64
        },
        legs: rows,
        equity: times.iter().copied().zip(total.iter().copied()).collect(),
        initial_capital: cap,
        net_profit: net,
        net_profit_pct: if cap > 0.0 { net / cap * 100.0 } else { 0.0 },
        total_trades: pnls.len(),
        percent_profitable: if pnls.is_empty() {
            0.0
        } else {
            pnls.iter().filter(|p| **p > 0.0).count() as f64 / pnls.len() as f64 * 100.0
        },
        profit_factor: if gl > 0.0 { gp / gl } else { f64::NAN },
        max_drawdown: dd,
        max_drawdown_pct: dd_pct,
        sharpe,
        sortino,
        cagr: if days > 0.0 && final_eq > 0.0 && cap > 0.0 {
            ((final_eq / cap).powf(365.0 / days) - 1.0) * 100.0
        } else {
            0.0
        },
        correlation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quant::PValue;
    use crate::quant::optimize::tests::{bars, closes, hold_from, ma_cross};

    #[test]
    fn legs_add_up() {
        let a = bars(400);
        // A second symbol on half the dates, shifted half a day.
        let b: Vec<Bar> = bars(300)
            .into_iter()
            .map(|mut x| {
                x.time += 43_200_000 + 100 * 86_400_000;
                x
            })
            .collect();
        let p = [PValue::Int(5), PValue::Int(20)];
        let ra = ma_cross(&p, &a).expect("a");
        let rb = ma_cross(&p, &b).expect("b");
        let r = combine(&[
            Leg {
                symbol: "A".into(),
                bars: &a,
                broker: &ra,
            },
            Leg {
                symbol: "B".into(),
                bars: &b,
                broker: &rb,
            },
        ]);
        assert_eq!(r.initial_capital, 20_000.0);
        assert_eq!(r.equity.len(), 700);
        let sum = (ra.equity.last().expect("a") - 10_000.0) + (rb.equity.last().expect("b") - 10_000.0);
        assert!((r.equity[699].1 - 20_000.0 - sum).abs() < 1e-6);
        // The rows add up to the total: closed trades on both.
        let rows: f64 = r.legs.iter().map(|l| l.summary.net_profit).sum();
        assert!((r.net_profit - rows).abs() < 1e-6 && (r.net_profit_pct - rows / 200.0).abs() < 1e-9);
        assert_eq!(r.total_trades, ra.trades.len() + rb.trades.len());
        assert_eq!(r.legs.len(), 2);
        assert_eq!(r.correlation[0][0], 1.0);
        assert!(r.correlation[0][1].abs() <= 1.0 || r.correlation[0][1].is_nan());
        assert!(r.equity.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn ratios_count_the_first_month() {
        // A loses 30% in January and gains 10% in March; B starts in
        // February with +10%, its capital idle before.
        let a = closes(&[(0, 10_000.0), (30, 7_000.0), (58, 7_000.0), (89, 7_700.0)]);
        let b = closes(&[(31, 10_000.0), (58, 11_000.0), (89, 11_000.0)]);
        let (ra, rb) = (hold_from(0, &a), hold_from(0, &b));
        let r = combine(&[
            Leg {
                symbol: "A".into(),
                bars: &a,
                broker: &ra,
            },
            Leg {
                symbol: "B".into(),
                bars: &b,
                broker: &rb,
            },
        ]);
        // 20,000, then month ends of 17,000, 18,000 and 18,700: -15%,
        // +5.882%, +3.889%.
        assert_eq!(r.equity[r.equity.len() - 1].1, 18_700.0);
        // (Nothing is closed.)
        assert_eq!((r.net_profit, r.cagr), (0.0, 0.0));
        assert!((r.sharpe + 0.202944).abs() < 1e-6, "{}", r.sharpe);
        assert!((r.sortino + 0.218077).abs() < 1e-6, "{}", r.sortino);
    }

    /// One market's daily bars stamped at Mumbai's open and at New York's,
    /// or a day of forex from the evening before, are one market.
    #[test]
    fn markets_open_at_different_hours_correlate() {
        let at = |ms: i64| -> Vec<Bar> {
            bars(300)
                .into_iter()
                .map(|mut b| {
                    b.time += ms;
                    b
                })
                .collect()
        };
        let days = [at(13_500_000), at(52_200_000), at(-7_200_000), at(0)];
        let runs: Vec<Broker> = days.iter().map(|b| hold_from(0, b)).collect();
        let legs: Vec<Leg> = days
            .iter()
            .zip(&runs)
            .map(|(bars, broker)| Leg {
                symbol: String::new(),
                bars,
                broker,
            })
            .collect();
        let r = combine(&legs);
        assert!(
            r.correlation.iter().flatten().all(|c| (c - 1.0).abs() < 1e-9),
            "{:?}",
            r.correlation
        );
        // Nothing before the capital is missed: the first bar has all of it.
        assert!(runs.iter().all(|b| b.equity[0] == 10_000.0));
    }
}
