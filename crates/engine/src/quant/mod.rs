//! Quant tools on top of the broker: a parameter optimizer (grid, random,
//! Bayesian), walk-forward analysis, Monte Carlo trade resampling and
//! portfolio (multi-symbol) backtests.
//!
//! Nothing here knows how a strategy is written: callers hand in a
//! `run(params, bars) -> Broker` closure (a Pine, Luau or JS study run
//! headlessly), so every language gets the same tools. Runs are spread
//! over rayon's pool, and every function is deterministic for a given seed.

pub mod export;
#[cfg(test)]
mod fair;
mod gp;
pub mod montecarlo;
pub mod optimize;
pub mod portfolio;
pub mod walkforward;

use crate::{Broker, Report};
use opentern_core::Bar;
use serde::{Deserialize, Serialize};

/// One parameter's value in a trial.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PValue {
    Int(i64),
    Float(f64),
    Bool(bool),
    Text(String),
}

impl std::fmt::Display for PValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PValue::Int(v) => write!(f, "{v}"),
            PValue::Float(v) => {
                let s = format!("{v:.6}");
                f.write_str(s.trim_end_matches('0').trim_end_matches('.'))
            }
            PValue::Bool(v) => f.write_str(if *v { "on" } else { "off" }),
            PValue::Text(s) => f.write_str(s),
        }
    }
}

/// The values a parameter is tried at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Range {
    Int { from: i64, to: i64, step: i64 },
    Float { from: f64, to: f64, step: f64 },
    Bool,
    Choice(Vec<String>),
}

impl Range {
    /// Every value, in order (ranges run from `from` to `to` inclusive).
    pub fn values(&self) -> Vec<PValue> {
        (0..self.count()).map(|i| self.value(i)).collect()
    }

    /// How many values there are: no list is made of them, so a range may
    /// be as long as it likes.
    pub fn count(&self) -> usize {
        match self {
            Range::Int { from, to, step } => (from.abs_diff(*to) / (*step).max(1) as u64).saturating_add(1) as usize,
            Range::Float { .. } => {
                let (lo, hi, step) = self.floats();
                // (`as` stops at the most a usize holds.)
                (((hi - lo) / step + 1e-9).floor() as usize).saturating_add(1)
            }
            Range::Bool => 2,
            Range::Choice(c) => c.len(),
        }
    }

    /// The `i`th value (`i` below `count`).
    pub fn value(&self, i: usize) -> PValue {
        match self {
            Range::Int { from, to, step } => {
                PValue::Int((*from.min(to)).saturating_add_unsigned((i as u64).saturating_mul((*step).max(1) as u64)))
            }
            Range::Float { .. } => {
                let (lo, hi, step) = self.floats();
                PValue::Float(tidy(lo + i as f64 * step, lo.abs().max(hi.abs())).clamp(lo, hi))
            }
            Range::Bool => PValue::Bool(i > 0),
            Range::Choice(c) => PValue::Text(c[i].clone()),
        }
    }

    /// Where `v` is among the values.
    pub fn position(&self, v: &PValue) -> Option<usize> {
        let i = match (self, v) {
            (Range::Int { from, to, step }, PValue::Int(v)) if v >= from.min(to) => {
                (v.abs_diff(*from.min(to)) / (*step).max(1) as u64) as usize
            }
            (Range::Float { .. }, PValue::Float(v)) => {
                let (lo, _, step) = self.floats();
                ((v - lo) / step).round() as usize
            }
            (Range::Bool, PValue::Bool(v)) => *v as usize,
            (Range::Choice(c), PValue::Text(v)) => c.iter().position(|x| x == v)?,
            _ => return None,
        };
        (i < self.count() && self.value(i) == *v).then_some(i)
    }

    /// A range of numbers' lowest, highest and step.
    fn floats(&self) -> (f64, f64, f64) {
        let Range::Float { from, to, step } = self else {
            return (0.0, 0.0, 1.0);
        };
        let (lo, hi) = (from.min(*to), from.max(*to));
        (lo, hi, if *step > 0.0 { *step } else { (hi - lo).max(1e-12) })
    }
}

/// `v` to 12 digits of the `most` its range goes to, so 0.1 + 0.2 is 0.3 and
/// 0.12345 stays what it is.
fn tidy(v: f64, most: f64) -> f64 {
    let whole = if most > 0.0 { most.log10().ceil() as i32 } else { 0 };
    let k = 10f64.powi((12 - whole).clamp(0, 15));
    (v * k).round() / k
}

/// A parameter to vary: the input's id, its title and its range.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub id: String,
    pub title: String,
    pub range: Range,
}

/// What the optimizer maximises.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Objective {
    #[default]
    NetProfit,
    ProfitFactor,
    Sharpe,
    Sortino,
    PercentProfitable,
    /// The smallest maximum drawdown.
    MaxDrawdown,
    /// Net profit ÷ max drawdown.
    ReturnOverDrawdown,
    Cagr,
}

/// From here up a score is endless: nothing lost to divide by.
pub(crate) const ENDLESS: f64 = 1e9;

impl Objective {
    /// A score as it's shown: an endless one is no number of its own.
    pub fn shown(score: f64) -> f64 {
        if score < ENDLESS { score } else { f64::NAN }
    }

    pub const ALL: [Objective; 8] = [
        Objective::NetProfit,
        Objective::ProfitFactor,
        Objective::Sharpe,
        Objective::Sortino,
        Objective::PercentProfitable,
        Objective::MaxDrawdown,
        Objective::ReturnOverDrawdown,
        Objective::Cagr,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Objective::NetProfit => "Net profit",
            Objective::ProfitFactor => "Profit factor",
            Objective::Sharpe => "Sharpe ratio",
            Objective::Sortino => "Sortino ratio",
            Objective::PercentProfitable => "Percent profitable",
            Objective::MaxDrawdown => "Smallest max drawdown",
            Objective::ReturnOverDrawdown => "Net profit ÷ max drawdown",
            Objective::Cagr => "CAGR",
        }
    }

    /// Higher is better. `NaN` for runs that can't be scored.
    pub fn score(self, s: &Summary) -> f64 {
        let v = match self {
            Objective::NetProfit => s.net_profit,
            Objective::ProfitFactor => {
                // No losing trade: infinitely good, ranked by profit.
                if s.profit_factor.is_nan() && s.net_profit > 0.0 {
                    ENDLESS + s.net_profit
                } else {
                    s.profit_factor
                }
            }
            Objective::Sharpe => s.sharpe,
            Objective::Sortino => s.sortino,
            Objective::PercentProfitable => s.percent_profitable,
            // (Never in the market isn't the safest way to trade.)
            Objective::MaxDrawdown if s.total_trades == 0 && s.max_drawdown == 0.0 => f64::NAN,
            Objective::MaxDrawdown => -s.max_drawdown,
            Objective::ReturnOverDrawdown => {
                if s.max_drawdown > 0.0 {
                    s.net_profit / s.max_drawdown
                } else if s.net_profit > 0.0 {
                    ENDLESS + s.net_profit
                } else {
                    f64::NAN
                }
            }
            Objective::Cagr => s.cagr,
        };
        if v.is_finite() { v } else { f64::NAN }
    }
}

/// The headline numbers of one run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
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
    pub avg_trade: f64,
}

impl Summary {
    pub fn of(r: &Report) -> Summary {
        Summary {
            net_profit: r.all.net_profit,
            net_profit_pct: r.return_on_capital,
            total_trades: r.all.total_trades,
            percent_profitable: r.all.percent_profitable,
            profit_factor: r.all.profit_factor,
            max_drawdown: r.max_drawdown,
            max_drawdown_pct: r.max_drawdown_pct,
            sharpe: r.sharpe,
            sortino: r.sortino,
            cagr: r.cagr,
            avg_trade: r.all.avg_trade,
        }
    }

    pub fn of_run(b: &Broker, bars: &[Bar]) -> Summary {
        Summary::of(&Report::new(b, bars))
    }
}

/// Runs a strategy with given parameters on given bars. `None` when the
/// script failed (its error is reported elsewhere).
pub trait Runner: Fn(&[PValue], &[Bar]) -> Option<Broker> + Sync {}
impl<T: Fn(&[PValue], &[Bar]) -> Option<Broker> + Sync> Runner for T {}

/// How far a long job has got, and a way to stop it, shared with the UI.
#[derive(Debug, Default)]
pub struct Progress {
    pub done: std::sync::atomic::AtomicUsize,
    pub total: std::sync::atomic::AtomicUsize,
    pub cancel: std::sync::atomic::AtomicBool,
}

impl Progress {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn tick(&self) {
        self.done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn add_total(&self, n: usize) {
        self.total.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn fraction(&self) -> f32 {
        let t = self.total.load(std::sync::atomic::Ordering::Relaxed);
        if t == 0 {
            0.0
        } else {
            (self.done.load(std::sync::atomic::Ordering::Relaxed) as f32 / t as f32).min(1.0)
        }
    }
}

/// A small, fast, seedable generator (SplitMix64), so runs repeat exactly.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1).
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Uniform in 0..n (n > 0).
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next_u64() as u128 * n as u128) >> 64) as usize
    }

    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i + 1));
        }
    }
}

/// The `q`-quantile (0..=1) of sorted values, interpolated.
pub fn quantile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let pos = q.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let (i, frac) = (pos.floor() as usize, pos.fract());
    match sorted.get(i + 1) {
        Some(next) => sorted[i] + (next - sorted[i]) * frac,
        None => sorted[i],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_list_their_values() {
        let r = Range::Int {
            from: 5,
            to: 20,
            step: 5,
        };
        assert_eq!(
            r.values(),
            vec![PValue::Int(5), PValue::Int(10), PValue::Int(15), PValue::Int(20)]
        );
        assert_eq!(r.count(), 4);
        let f = Range::Float {
            from: 0.1,
            to: 0.5,
            step: 0.1,
        };
        let v = f.values();
        assert_eq!(v.len(), 5);
        assert_eq!(v[2], PValue::Float(0.3));
        assert_eq!(v[4].to_string(), "0.5");
        assert_eq!(
            Range::Int {
                from: 3,
                to: 3,
                step: 1
            }
            .count(),
            1
        );
    }

    #[test]
    fn ranges_try_what_was_asked() {
        let of = |from: f64, to: f64, step: f64| -> Vec<f64> {
            let r = Range::Float { from, to, step };
            let v = r.values();
            assert_eq!(v.len(), r.count());
            assert!(v.iter().enumerate().all(|(i, v)| r.position(v) == Some(i)));
            v.iter()
                .map(|v| match v {
                    PValue::Float(v) => *v,
                    v => panic!("{v:?}"),
                })
                .collect()
        };
        assert_eq!(of(0.125, 3.125, 1.0), [0.125, 1.125, 2.125, 3.125]);
        assert_eq!(of(0.12345, 0.42345, 0.1), [0.12345, 0.22345, 0.32345, 0.42345]);
        // (Was 1, 2 and 3: past the end.)
        assert_eq!(of(0.996, 2.996, 1.0), [0.996, 1.996, 2.996]);
        assert_eq!(of(0.1, 0.5, 0.1), [0.1, 0.2, 0.3, 0.4, 0.5]);
        assert_eq!(of(0.000_000_01, 0.000_000_03, 0.000_000_01), [1e-8, 2e-8, 3e-8]);
        assert_eq!(of(-0.3, 0.3, 0.3), [-0.3, 0.0, 0.3]);
        assert_eq!(of(2.0, 2.0, 0.0), [2.0]);
    }

    #[test]
    fn huge_ranges_are_only_counted() {
        let r = Range::Int {
            from: i64::MIN,
            to: i64::MAX,
            step: 1,
        };
        assert_eq!((r.count(), r.value(0)), (usize::MAX, PValue::Int(i64::MIN)));
        let r = Range::Int {
            from: i64::MAX - 5,
            to: i64::MAX,
            step: 3,
        };
        assert_eq!(r.values(), [PValue::Int(i64::MAX - 5), PValue::Int(i64::MAX - 2)]);
        let r = Range::Float {
            from: -1e15,
            to: 1e15,
            step: 1e-9,
        };
        assert_eq!(r.count(), usize::MAX);
    }

    #[test]
    fn a_run_that_never_trades_isnt_the_safest() {
        let never = Summary::default();
        assert!(Objective::MaxDrawdown.score(&never).is_nan());
        let held = Summary {
            max_drawdown: 5.0,
            ..never.clone()
        };
        assert_eq!(Objective::MaxDrawdown.score(&held), -5.0);
        assert_eq!(Objective::NetProfit.score(&never), 0.0);
    }

    #[test]
    fn rng_repeats_and_spreads() {
        let mut a = Rng::new(7);
        let mut b = Rng::new(7);
        let xs: Vec<u64> = (0..5).map(|_| a.next_u64()).collect();
        let ys: Vec<u64> = (0..5).map(|_| b.next_u64()).collect();
        assert_eq!(xs, ys);
        let mut r = Rng::new(1);
        let mut hits = [0usize; 4];
        for _ in 0..4000 {
            hits[r.below(4)] += 1;
        }
        assert!(hits.iter().all(|h| (800..1200).contains(h)), "{hits:?}");
    }

    #[test]
    fn quantiles_interpolate() {
        let v = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(quantile(&v, 0.5), 3.0);
        assert_eq!(quantile(&v, 0.0), 1.0);
        assert_eq!(quantile(&v, 1.0), 5.0);
        assert_eq!(quantile(&v, 0.25), 2.0);
    }
}
