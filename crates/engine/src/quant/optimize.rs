//! The parameter optimizer. Every trial is a full backtest of the strategy
//! with one set of inputs; trials run in parallel on rayon's pool.
//!
//! - **Grid** tries every combination (up to [`MAX_GRID`]).
//! - **Random** tries a fixed number of distinct random combinations.
//! - **Bayesian** starts with random ones, then fits a Gaussian process to
//!   the scores so far and tries where expected improvement is highest, a
//!   batch at a time ([`BATCH`], spread out with the "believer" trick).

use super::gp::Gp;
use super::{ENDLESS, Objective, PValue, Param, Progress, Range, Rng, Runner, Summary};
use opentern_core::Bar;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Most combinations a grid search will try.
pub const MAX_GRID: usize = 50_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Method {
    Grid,
    Random { trials: usize },
    Bayesian { trials: usize },
}

impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Method::Grid => "Grid (every combination)",
            Method::Random { .. } => "Random",
            Method::Bayesian { .. } => "Bayesian",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    pub params: Vec<Param>,
    pub method: Method,
    pub objective: Objective,
    /// Runs with fewer closed trades aren't scored.
    pub min_trades: usize,
    pub seed: u64,
}

/// One backtest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trial {
    pub values: Vec<PValue>,
    pub summary: Summary,
    /// Higher is better; `NaN` when the run failed or had too few trades.
    pub score: f64,
    /// The script failed with these inputs.
    pub failed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    /// Best first; unscored trials last.
    pub trials: Vec<Trial>,
    pub cancelled: bool,
}

impl Outcome {
    pub fn best(&self) -> Option<&Trial> {
        self.trials.first().filter(|t| !t.score.is_nan())
    }
}

/// How many combinations the parameters make (saturating).
pub fn combinations(params: &[Param]) -> usize {
    params
        .iter()
        .fold(1usize, |n, p| n.saturating_mul(p.range.count().max(1)))
}

/// A combination's values.
fn pick(axes: &[&Range], pos: &[usize]) -> Vec<PValue> {
    axes.iter().zip(pos).map(|(a, &i)| a.value(i)).collect()
}

/// Positions in the unit cube (for the GP).
fn unit(axes: &[&Range], pos: &[usize]) -> Vec<f64> {
    axes.iter()
        .zip(pos)
        .map(|(a, &i)| match a.count() {
            n if n > 1 => i as f64 / (n - 1) as f64,
            _ => 0.5,
        })
        .collect()
}

fn random_pos(axes: &[&Range], rng: &mut Rng) -> Vec<usize> {
    axes.iter().map(|a| rng.below(a.count().max(1))).collect()
}

fn evaluate(setup: &Setup, bars: &[Bar], run: &impl Runner, values: Vec<PValue>) -> Trial {
    match run(&values, bars) {
        Some(b) => {
            let summary = Summary::of_run(&b, bars);
            let score = if summary.total_trades < setup.min_trades {
                f64::NAN
            } else {
                setup.objective.score(&summary)
            };
            Trial {
                values,
                summary,
                score,
                failed: false,
            }
        }
        None => Trial {
            values,
            summary: Summary::default(),
            score: f64::NAN,
            failed: true,
        },
    }
}

fn run_batch(
    setup: &Setup,
    bars: &[Bar],
    run: &impl Runner,
    batch: Vec<Vec<PValue>>,
    progress: &Progress,
) -> Vec<Trial> {
    batch
        .into_par_iter()
        .filter_map(|v| {
            if progress.cancelled() {
                return None;
            }
            let t = evaluate(setup, bars, run, v);
            progress.tick();
            Some(t)
        })
        .collect()
}

/// Runs the search. Errors are plain sentences for the UI.
pub fn optimize(setup: &Setup, bars: &[Bar], run: &impl Runner, progress: &Progress) -> Result<Outcome, String> {
    if let Some(n) = planned(setup) {
        progress.add_total(n);
    }
    search(setup, bars, run, progress)
}

/// How many runs a search will make, if it can run at all.
pub fn planned(setup: &Setup) -> Option<usize> {
    let combos = combinations(&setup.params);
    match setup.method {
        Method::Random { trials } | Method::Bayesian { trials } if trials < combos => Some(trials),
        _ if combos <= MAX_GRID => Some(combos),
        _ => None,
    }
}

/// [`optimize`] without adding to the progress total (the caller has).
pub(crate) fn search(setup: &Setup, bars: &[Bar], run: &impl Runner, progress: &Progress) -> Result<Outcome, String> {
    if setup.params.is_empty() {
        return Err("Pick at least one input to optimize.".into());
    }
    if bars.is_empty() {
        return Err("There are no bars to test on yet.".into());
    }
    let axes: Vec<&Range> = setup.params.iter().map(|p| &p.range).collect();
    if let Some(p) = setup.params.iter().find(|p| p.range.count() == 0) {
        return Err(format!("{} has no values to try.", p.title));
    }
    let combos = combinations(&setup.params);
    let method = match setup.method {
        Method::Random { trials } | Method::Bayesian { trials } if trials >= combos => Method::Grid,
        m => m,
    };
    let mut trials = match method {
        Method::Grid => {
            if combos > MAX_GRID {
                return Err(format!(
                    "That's {combos} combinations, more than the grid's {MAX_GRID}. Narrow the ranges or use Random or Bayesian."
                ));
            }
            let all: Vec<Vec<PValue>> = (0..combos)
                .map(|mut k| {
                    let pos: Vec<usize> = axes
                        .iter()
                        .map(|a| {
                            let i = k % a.count();
                            k /= a.count();
                            i
                        })
                        .collect();
                    pick(&axes, &pos)
                })
                .collect();
            run_batch(setup, bars, run, all, progress)
        }
        Method::Random { trials } => {
            let mut rng = Rng::new(setup.seed);
            let mut seen = HashSet::new();
            let mut batch = Vec::new();
            let mut attempts = 0;
            while batch.len() < trials && attempts < trials * 50 {
                attempts += 1;
                let pos = random_pos(&axes, &mut rng);
                if seen.insert(pos.clone()) {
                    batch.push(pick(&axes, &pos));
                }
            }
            run_batch(setup, bars, run, batch, progress)
        }
        Method::Bayesian { trials } => bayesian(setup, bars, run, &axes, trials, progress),
    };
    sort(&mut trials);
    Ok(Outcome {
        trials,
        cancelled: progress.cancelled(),
    })
}

/// Best first, unscored last; ties keep the order they ran in.
pub fn sort(trials: &mut [Trial]) {
    trials.sort_by(|a, b| match (a.score.is_nan(), b.score.is_nan()) {
        (false, false) => b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal),
        (false, true) => std::cmp::Ordering::Less,
        (true, false) => std::cmp::Ordering::Greater,
        _ => std::cmp::Ordering::Equal,
    });
}

/// Bayesian runs between two fits. The same on every computer, whatever its
/// cores: each fit learns from the runs before it, so another size would
/// search elsewhere and end with other results.
const BATCH: usize = 8;

/// Most runs a fit learns from: its work grows with their cube.
const LEARN: usize = 400;

/// Scores as the Gaussian process is fitted on them. An unscored run is a
/// bit worse than the worst. An endless score (no losing trade) is left out,
/// `NaN`: at a billion, one lucky run made all the others look the same, and
/// even at the top of their scale a few hide the slope around them. When
/// there are no others, it's the profit that ranks them.
fn fitted(scores: &[f64]) -> Vec<f64> {
    let plain = || scores.iter().cloned().filter(|s| *s < ENDLESS);
    let lo = plain().fold(f64::INFINITY, f64::min);
    let hi = plain().fold(f64::NEG_INFINITY, f64::max);
    if !lo.is_finite() {
        let least = scores.iter().cloned().fold(f64::INFINITY, f64::min);
        let none = if least.is_finite() { -1.0 } else { 0.0 };
        return scores
            .iter()
            .map(|s| if s.is_nan() { none } else { s - ENDLESS })
            .collect();
    }
    let by = if hi > lo { (hi - lo) * 0.25 } else { 1.0 };
    (scores.iter())
        .map(|s| match *s {
            s if s.is_nan() => lo - by,
            s if s >= ENDLESS => f64::NAN,
            s => s,
        })
        .collect()
}

/// Which runs a fit learns from: all, or past [`LEARN`] the best quarter of
/// that and the others evenly. (`NaN` ones are left out.)
fn learned(scores: &[f64]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..scores.len()).filter(|k| !scores[*k].is_nan()).collect();
    if order.len() <= LEARN {
        return order;
    }
    order.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
    let rest = order.split_off(LEARN / 4);
    let n = LEARN - order.len();
    order.extend((0..n).map(|k| rest[k * rest.len() / n]));
    order.sort_unstable();
    order
}

fn bayesian(
    setup: &Setup,
    bars: &[Bar],
    run: &impl Runner,
    axes: &[&Range],
    budget: usize,
    progress: &Progress,
) -> Vec<Trial> {
    let mut rng = Rng::new(setup.seed);
    let dims = axes.len();
    let mut seen: HashSet<Vec<usize>> = HashSet::new();
    let mut tried: Vec<(Vec<usize>, Trial)> = Vec::new();
    let fresh =
        |rng: &mut Rng, seen: &HashSet<Vec<usize>>| (0..200).map(|_| random_pos(axes, rng)).find(|p| !seen.contains(p));
    // Start with random points.
    let start = (2 * dims + 6).min(budget);
    let mut first = Vec::new();
    while first.len() < start {
        let Some(p) = fresh(&mut rng, &seen) else { break };
        seen.insert(p.clone());
        first.push(p);
    }
    let batch: Vec<Vec<PValue>> = first.iter().map(|p| pick(axes, p)).collect();
    tried.extend(first.into_iter().zip(run_batch(setup, bars, run, batch, progress)));
    while tried.len() < budget && !progress.cancelled() {
        let scores: Vec<f64> = tried.iter().map(|(_, t)| t.score).collect();
        let all = fitted(&scores);
        let on = learned(&all);
        let mut xs: Vec<Vec<f64>> = on.iter().map(|&k| unit(axes, &tried[k].0)).collect();
        let mut ys: Vec<f64> = on.iter().map(|&k| all[k]).collect();
        let mut best = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        // Candidates: random points, plus every neighbour of the best few.
        let mut cands: Vec<Vec<usize>> = (0..1500).map(|_| random_pos(axes, &mut rng)).collect();
        let mut order = on;
        order.sort_by(|a, b| all[*b].total_cmp(&all[*a]));
        for &k in order.iter().take(5) {
            let p = &tried[k].0;
            for d in 0..dims {
                for step in [-2i64, -1, 1, 2] {
                    let i = p[d] as i64 + step;
                    if i >= 0 && (i as usize) < axes[d].count() {
                        let mut q = p.clone();
                        q[d] = i as usize;
                        cands.push(q);
                    }
                }
            }
        }
        cands.retain(|c| !seen.contains(c));
        cands.sort();
        cands.dedup();
        if cands.is_empty() {
            // Search space exhausted near what's been found; try fresh points.
            match fresh(&mut rng, &seen) {
                Some(p) => cands.push(p),
                None => break,
            }
        }
        let take = BATCH.min(budget - tried.len());
        let mut picks: Vec<Vec<usize>> = Vec::new();
        for _ in 0..take {
            let Some(gp) = Gp::fit(&xs, &ys) else { break };
            let Some((k, _)) = cands
                .iter()
                .enumerate()
                .filter(|(_, c)| !picks.contains(c))
                .map(|(k, c)| (k, gp.expected_improvement(&unit(axes, c), best)))
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            else {
                break;
            };
            let c = cands[k].clone();
            // Believe the prediction for now, so the next pick goes elsewhere.
            let u = unit(axes, &c);
            let (mu, _) = gp.predict(&u);
            xs.push(u);
            ys.push(mu);
            best = best.max(mu);
            picks.push(c);
        }
        if picks.is_empty() {
            break;
        }
        for p in &picks {
            seen.insert(p.clone());
        }
        let batch: Vec<Vec<PValue>> = picks.iter().map(|p| pick(axes, p)).collect();
        tried.extend(picks.into_iter().zip(run_batch(setup, bars, run, batch, progress)));
    }
    tried.into_iter().map(|(_, t)| t).collect()
}

/// The best run for each pair of values of two parameters (the others
/// free): the optimizer's heatmap. A long range has a few values to a cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Heat {
    /// Each column's and row's first value.
    pub xs: Vec<PValue>,
    pub ys: Vec<PValue>,
    /// `cells[y][x]`: the best score; `NaN` where nothing was tried.
    pub cells: Vec<Vec<f64>>,
    /// Which of the trials that is.
    pub best: Vec<Vec<Option<usize>>>,
}

/// Most columns or rows of a heatmap.
const HEAT: usize = 200;

pub fn heatmap(setup: &Setup, trials: &[Trial], px: usize, py: usize) -> Option<Heat> {
    let (rx, ry) = (&setup.params.get(px)?.range, &setup.params.get(py)?.range);
    let every = |r: &Range| r.count().div_ceil(HEAT).max(1);
    let (ex, ey) = (every(rx), every(ry));
    let firsts = |r: &Range, e: usize| -> Vec<PValue> { (0..r.count().div_ceil(e)).map(|i| r.value(i * e)).collect() };
    let (xs, ys) = (firsts(rx, ex), firsts(ry, ey));
    let mut cells = vec![vec![f64::NAN; xs.len()]; ys.len()];
    let mut best = vec![vec![None; xs.len()]; ys.len()];
    for (k, t) in trials.iter().enumerate().filter(|(_, t)| !t.score.is_nan()) {
        let at = |r: &Range, p: usize, e: usize| t.values.get(p).and_then(|v| r.position(v)).map(|i| i / e);
        let (Some(x), Some(y)) = (at(rx, px, ex), at(ry, py, ey)) else {
            continue;
        };
        let c = &mut cells[y][x];
        if c.is_nan() || t.score > *c {
            *c = t.score;
            best[y][x] = Some(k);
        }
    }
    Some(Heat { xs, ys, cells, best })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{Broker, Order, OrderKind, Props};

    pub fn bars(n: usize) -> Vec<Bar> {
        // A wavy uptrend: MA crosses make and lose money.
        (0..n)
            .map(|i| {
                let x = i as f64;
                let c = 100.0 + x * 0.05 + (x / 7.0).sin() * 4.0 + (x / 23.0).cos() * 6.0;
                Bar {
                    time: i as i64 * 86_400_000,
                    open: c - 0.3,
                    high: c + 1.0,
                    low: c - 1.0,
                    close: c,
                    quote_volume: None,
                    volume: 1000.0,
                }
            })
            .collect()
    }

    fn sma(bars: &[Bar], i: usize, n: usize) -> Option<f64> {
        (i + 1 >= n).then(|| bars[i + 1 - n..=i].iter().map(|b| b.close).sum::<f64>() / n as f64)
    }

    /// A long-only moving-average cross, driven straight at the broker.
    pub fn ma_cross(values: &[PValue], bars: &[Bar]) -> Option<Broker> {
        let n = |k: usize| match values.get(k) {
            Some(PValue::Int(v)) if *v > 0 => Some(*v as usize),
            _ => None,
        };
        let (fast, slow) = (n(0)?, n(1)?);
        let mut b = Broker::new(Props {
            initial_capital: 10_000.0,
            ..Props::default()
        });
        for (i, bar) in bars.iter().enumerate() {
            b.open_bar(i, bar);
            if i > 0
                && let (Some(f0), Some(s0), Some(f1), Some(s1)) = (
                    sma(bars, i - 1, fast),
                    sma(bars, i - 1, slow),
                    sma(bars, i, fast),
                    sma(bars, i, slow),
                )
            {
                if f0 <= s0 && f1 > s1 {
                    b.submit(Order::market("L", OrderKind::Entry, true));
                } else if f0 >= s0 && f1 < s1 {
                    b.submit(Order::market("L", OrderKind::Close, true));
                }
            }
            b.close_bar(bar);
        }
        Some(b)
    }

    /// Flat bars at these closes, on these days since 1 January 1970.
    pub fn closes(at: &[(i64, f64)]) -> Vec<Bar> {
        at.iter()
            .map(|&(day, c)| Bar {
                time: day * 86_400_000,
                open: c,
                high: c,
                low: c,
                close: c,
                quote_volume: None,
                volume: 1000.0,
            })
            .collect()
    }

    /// 10,000 of capital and one contract, bought at bar `at`'s close and held.
    pub fn hold_from(at: usize, bars: &[Bar]) -> Broker {
        let mut b = Broker::new(Props {
            initial_capital: 10_000.0,
            process_orders_on_close: true,
            ..Props::default()
        });
        for (i, bar) in bars.iter().enumerate() {
            b.open_bar(i, bar);
            if i == at {
                b.submit(Order::market("L", OrderKind::Entry, true));
            }
            b.close_bar(bar);
        }
        let gain = bars[bars.len() - 1].close - bars[at].close;
        let equity = b.equity[b.equity.len() - 1];
        assert!((equity - 10_000.0 - gain).abs() < 1e-6, "bought and held: {equity}");
        b
    }

    fn setup(method: Method) -> Setup {
        Setup {
            params: vec![
                Param {
                    id: "fast".into(),
                    title: "Fast".into(),
                    range: Range::Int {
                        from: 2,
                        to: 20,
                        step: 1,
                    },
                },
                Param {
                    id: "slow".into(),
                    title: "Slow".into(),
                    range: Range::Int {
                        from: 10,
                        to: 60,
                        step: 2,
                    },
                },
            ],
            method,
            objective: Objective::NetProfit,
            min_trades: 1,
            seed: 42,
        }
    }

    #[test]
    fn grid_tries_everything_and_sorts() {
        let bars = bars(600);
        let s = setup(Method::Grid);
        let p = Progress::default();
        let out = optimize(&s, &bars, &ma_cross, &p).expect("runs");
        assert_eq!(out.trials.len(), 19 * 26);
        assert_eq!(p.done.load(std::sync::atomic::Ordering::Relaxed), 19 * 26);
        let scores: Vec<f64> = out.trials.iter().map(|t| t.score).filter(|s| !s.is_nan()).collect();
        assert!(scores.windows(2).all(|w| w[0] >= w[1]));
        // Deterministic: the same best every time.
        let again = optimize(&s, &bars, &ma_cross, &Progress::default()).expect("runs");
        assert_eq!(out.best().map(|t| &t.values), again.best().map(|t| &t.values));
        let heat = heatmap(&s, &out.trials, 0, 1).expect("heat");
        assert_eq!(heat.xs.len(), 19);
        assert_eq!(heat.ys.len(), 26);
        let top = heat
            .cells
            .iter()
            .flatten()
            .cloned()
            .filter(|v| !v.is_nan())
            .fold(f64::NEG_INFINITY, f64::max);
        assert_eq!(top, out.best().expect("best").score);
    }

    #[test]
    fn a_lost_first_month_doesnt_rank_first_by_sharpe() {
        // Down 30% in January, then +1%, +2%, +1%: bought on 1 January
        // (bar 0) or at January's end (bar 1).
        let bars = closes(&[
            (0, 10_000.0),
            (30, 7_000.0),
            (58, 7_070.0),
            (89, 7_211.4),
            (119, 7_283.514),
        ]);
        let mut s = setup(Method::Grid);
        s.params = vec![Param {
            id: "buy".into(),
            title: "Buy at bar".into(),
            range: Range::Int {
                from: 0,
                to: 1,
                step: 1,
            },
        }];
        s.objective = Objective::Sharpe;
        s.min_trades = 0;
        let run = |v: &[PValue], bars: &[Bar]| match v {
            [PValue::Int(at)] => Some(hold_from(*at as usize, bars)),
            _ => None,
        };
        let out = optimize(&s, &bars, &run, &Progress::default()).expect("runs");
        let ranked: Vec<(PValue, f64)> = out.trials.iter().map(|t| (t.values[0].clone(), t.score)).collect();
        assert_eq!(ranked[0].0, PValue::Int(1), "{ranked:?}");
        assert!((ranked[0].1 - 1.079512).abs() < 1e-6, "{ranked:?}");
        assert!((ranked[1].1 + 0.491140).abs() < 1e-6, "{ranked:?}");
    }

    /// The same runs in the same order on a computer with one core or many.
    #[test]
    fn bayesian_is_the_same_on_every_computer() {
        let bars = bars(300);
        let on = |cores: usize| {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(cores)
                .build()
                .expect("pool");
            let out = pool.install(|| {
                optimize(
                    &setup(Method::Bayesian { trials: 40 }),
                    &bars,
                    &ma_cross,
                    &Progress::default(),
                )
            });
            let trials = out.expect("runs").trials;
            trials
                .iter()
                .map(|t| format!("{:?} {}", t.values, t.score))
                .collect::<Vec<_>>()
        };
        let one = on(1);
        assert_eq!(one.len(), 40);
        assert_eq!(one, on(3));
        assert_eq!(one, on(12));
    }

    #[test]
    fn bayesian_gets_close_to_the_grid_best_in_fewer_runs() {
        let bars = bars(600);
        let grid = optimize(&setup(Method::Grid), &bars, &ma_cross, &Progress::default()).expect("grid");
        let best = grid.best().expect("best").score;
        let worst = grid
            .trials
            .iter()
            .map(|t| t.score)
            .filter(|s| !s.is_nan())
            .fold(f64::INFINITY, f64::min);
        let bo = optimize(
            &setup(Method::Bayesian { trials: 80 }),
            &bars,
            &ma_cross,
            &Progress::default(),
        )
        .expect("bo");
        assert_eq!(bo.trials.len(), 80);
        let got = bo.best().expect("best").score;
        // Within the top tenth of the range of outcomes, with 1/6 of the runs.
        assert!(
            got >= best - (best - worst) * 0.1,
            "bayes {got}, grid best {best}, worst {worst}"
        );
        let distinct: HashSet<String> = bo.trials.iter().map(|t| format!("{:?}", t.values)).collect();
        assert_eq!(distinct.len(), 80);
        let rnd = optimize(
            &setup(Method::Random { trials: 30 }),
            &bars,
            &ma_cross,
            &Progress::default(),
        )
        .expect("random");
        assert_eq!(rnd.trials.len(), 30);
    }

    /// A run whose trades make this profit factor (`None`: no losing trade).
    fn with_factor(pf: Option<f64>, luck: f64) -> Broker {
        let trade = |pnl: f64| crate::Trade { pnl, ..hold_and_sell() };
        let mut b = Broker::new(Props::default());
        b.trades = match pf {
            Some(pf) => vec![trade(100.0 * pf), trade(-100.0)],
            None => vec![trade(luck)],
        };
        b
    }

    fn hold_and_sell() -> crate::Trade {
        let b = ma_cross(&[PValue::Int(5), PValue::Int(20)], &bars(200)).expect("runs");
        b.trades[0].clone()
    }

    /// A few runs with no losing trade don't blind the search: it still
    /// finds the top of a smooth hill, far better than chance does.
    #[test]
    fn bayesian_isnt_blinded_by_lucky_runs() {
        let by = |id: &str| Param {
            id: id.into(),
            title: id.into(),
            range: Range::Int {
                from: 0,
                to: 59,
                step: 1,
            },
        };
        let mut found = [0.0; 2];
        for seed in 0..6 {
            let run = |v: &[PValue], _: &[Bar]| {
                let (PValue::Int(a), PValue::Int(b)) = (&v[0], &v[1]) else {
                    return None;
                };
                let far = ((*a as f64 - 44.0).powi(2) + (*b as f64 - 15.0).powi(2)) / 200.0;
                let luck = Rng::new(seed ^ (*a as u64 * 1009 + *b as u64 * 9176)).next_u64() % 1000;
                Some(with_factor(
                    (luck >= 50).then(|| 0.8 + 1.7 * (-far).exp()),
                    luck as f64 + 1.0,
                ))
            };
            for (f, method) in found
                .iter_mut()
                .zip([Method::Bayesian { trials: 80 }, Method::Random { trials: 80 }])
            {
                let s = Setup {
                    params: vec![by("a"), by("b")],
                    method,
                    objective: Objective::ProfitFactor,
                    min_trades: 1,
                    seed,
                };
                let out = optimize(&s, &bars(3), &run, &Progress::default()).expect("runs");
                let plain = out.trials.iter().map(|t| t.score).filter(|s| *s < ENDLESS);
                *f += plain.fold(0.0, f64::max) / 6.0;
            }
        }
        let [bayes, random] = found;
        println!("best profit factor of 2.5: Bayesian {bayes:.3}, random {random:.3}");
        assert!(bayes > 2.47 && bayes > random, "{bayes} {random}");
    }

    #[test]
    fn the_fit_sees_ordinary_scores() {
        let y = fitted(&[1.0, f64::NAN, 3.0, ENDLESS + 5.0]);
        assert_eq!(y[..3], [1.0, 0.5, 3.0]);
        assert!(y[3].is_nan() && learned(&y) == [0, 1, 2]);
        assert_eq!(fitted(&[f64::NAN]), [0.0]);
        assert_eq!(fitted(&[ENDLESS + 5.0, f64::NAN, ENDLESS + 7.0]), [5.0, -1.0, 7.0]);
        // A Sharpe ratio's scale is a small one.
        assert_eq!(fitted(&[0.0, 0.4, f64::NAN]), [0.0, 0.4, -0.1]);
        // Thousands of runs: what it learns from stays small, the best in it.
        let many: Vec<f64> = (0..5000).map(|i| ((i * 7919) % 5000) as f64).collect();
        let on = learned(&many);
        assert_eq!(on.len(), LEARN);
        assert!(on.windows(2).all(|w| w[0] < w[1]));
        let best = on.iter().filter(|k| many[**k] >= 4900.0).count();
        assert_eq!(best, LEARN / 4);
        assert_eq!(learned(&many[..LEARN]).len(), LEARN);
    }

    /// Ranges nobody could list: a random search picks from them, and the
    /// heatmap has a cell for a stretch of values.
    #[test]
    fn random_over_huge_ranges() {
        let mut s = setup(Method::Random { trials: 40 });
        for p in &mut s.params {
            p.range = Range::Int {
                from: 2,
                to: 1_000_000_000_000,
                step: 1,
            };
        }
        s.min_trades = 0;
        let out = optimize(&s, &bars(30), &ma_cross, &Progress::default()).expect("runs");
        assert_eq!(out.trials.len(), 40);
        let heat = heatmap(&s, &out.trials, 0, 1).expect("heat");
        assert!(heat.xs.len() <= HEAT && heat.cells.len() <= HEAT);
        let seen: HashSet<usize> = heat.best.iter().flatten().flatten().cloned().collect();
        assert!(seen.len() > 30, "{}", seen.len());
    }

    #[test]
    fn plain_errors() {
        let mut s = setup(Method::Grid);
        s.params[0].range = Range::Int {
            from: 1,
            to: 100_000,
            step: 1,
        };
        let e = optimize(&s, &bars(10), &ma_cross, &Progress::default()).unwrap_err();
        assert!(e.contains("more than the grid"), "{e}");
        s.params.clear();
        assert!(optimize(&s, &bars(10), &ma_cross, &Progress::default()).is_err());
    }

    #[test]
    fn too_few_trades_are_unscored() {
        let mut s = setup(Method::Grid);
        s.min_trades = 1_000;
        let out = optimize(&s, &bars(300), &ma_cross, &Progress::default()).expect("runs");
        assert!(out.best().is_none());
    }
}
