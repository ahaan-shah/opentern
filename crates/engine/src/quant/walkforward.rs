//! Walk-forward analysis: optimize on an in-sample window, trade the best
//! inputs on the out-of-sample window that follows, step forward by the
//! out-of-sample length and repeat. The out-of-sample pieces, stitched
//! together, are what the strategy would have earned had it been
//! re-optimized on that schedule.
//!
//! Each out-of-sample run starts at the in-sample window's first bar, so
//! indicators are warmed up; only what happens on out-of-sample bars
//! counts. A position still open from the in-sample part carries over (it
//! would have been open in real life too): its P&L on out-of-sample bars
//! counts, and the trade counts there when it closes.
//!
//! Both parts are counted alike, or Efficiency compares two things: from
//! equity, so open trades count in both; after a warm-up, as far as there
//! are bars before the window; and in percent of the account when orders are
//! sized by it, as the out-of-sample run trades what its in-sample part made
//! (`fair.rs` measures all three).

use super::optimize::{self, Setup};
use super::{PValue, Progress, Runner, Summary};
use crate::{QtyType, Trade};
use opentern_core::Bar;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WalkSetup {
    pub optimize: Setup,
    /// Bars in each in-sample window.
    pub in_sample: usize,
    /// Bars in each out-of-sample window (also the step).
    pub out_sample: usize,
    /// In-sample windows all start at the first bar (growing) instead of
    /// rolling forward.
    pub anchored: bool,
}

/// One in-sample / out-of-sample pair.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// Bar index ranges, end exclusive.
    pub in_from: usize,
    pub in_to: usize,
    pub out_to: usize,
    pub in_time: (i64, i64),
    pub out_time: (i64, i64),
    /// The best inputs in-sample (`None`: nothing scored).
    pub values: Option<Vec<PValue>>,
    pub in_sample: Summary,
    pub in_score: f64,
    /// Change in equity over each part, so a trade still open at its end
    /// counts in both: in-sample from the initial capital, out-of-sample on
    /// the stitched curve.
    #[serde(default)]
    pub in_net: f64,
    pub out_net: f64,
    /// The same in percent: of the equity the part began with when orders
    /// are sized by it, of the initial capital otherwise. The two compare.
    #[serde(default)]
    pub in_pct: f64,
    #[serde(default)]
    pub out_pct: f64,
    pub out_trades: usize,
    pub out_winners: usize,
    pub out_max_drawdown: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WalkResult {
    pub windows: Vec<Window>,
    /// Equity on each out-of-sample bar, stitched: (time, equity).
    pub equity: Vec<(i64, f64)>,
    pub initial_capital: f64,
    pub out_net: f64,
    pub out_trades: usize,
    pub out_percent_profitable: f64,
    pub out_max_drawdown: f64,
    /// Out-of-sample profit per bar ÷ in-sample profit per bar, percent:
    /// compound growth per bar with orders sized by equity.
    pub efficiency: f64,
    /// Windows with a profitable out-of-sample run, percent. A last one cut
    /// to under half of the others' length isn't counted.
    pub profitable_windows: f64,
    pub cancelled: bool,
    /// Orders are sized by equity: the windows compare in percent.
    #[serde(default)]
    pub sized: bool,
}

/// The windows' bar ranges: (in_from, in_to, out_to).
pub fn windows(n: usize, w: &WalkSetup) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    if w.in_sample == 0 || w.out_sample == 0 {
        return out;
    }
    let mut start = 0usize;
    while start.saturating_add(w.in_sample) < n {
        let in_from = if w.anchored { 0 } else { start };
        let in_to = start + w.in_sample;
        let out_to = in_to.saturating_add(w.out_sample).min(n);
        out.push((in_from, in_to, out_to));
        start = start.saturating_add(w.out_sample);
    }
    out
}

/// A part's gain as it adds up over bars: percent of a capital that stays
/// the same, or for orders sized by equity, which compound, the logarithm of
/// the growth. An account as good as lost counts as 99% lost (the logarithm
/// has no end there).
fn gain(pct: f64, sized: bool) -> f64 {
    if sized { (1.0 + pct / 100.0).max(0.01).ln() } else { pct }
}

fn max_dd(curve: &[f64]) -> f64 {
    let mut peak = f64::NEG_INFINITY;
    let mut dd = 0.0f64;
    for &v in curve {
        peak = peak.max(v);
        dd = dd.max(peak - v);
    }
    dd
}

pub fn walk_forward(w: &WalkSetup, bars: &[Bar], run: &impl Runner, progress: &Progress) -> Result<WalkResult, String> {
    let run = |v: &[PValue], b: &[Bar], _: Option<i64>| run(v, b);
    walk_forward_in(w, bars, 0..bars.len(), 0, &run, progress)
}

/// [`walk_forward`] over the bars in `range` only. Each run is given up to
/// `lead` bars from before its window, as many as there are, to warm up on,
/// and the time it may trade from (`None` when it has none).
pub fn walk_forward_in(
    w: &WalkSetup,
    all: &[Bar],
    range: std::ops::Range<usize>,
    lead: usize,
    run: &(impl Fn(&[PValue], &[Bar], Option<i64>) -> Option<crate::Broker> + Sync),
    progress: &Progress,
) -> Result<WalkResult, String> {
    let bars = &all[range.clone()];
    let wins = windows(bars.len(), w);
    if wins.is_empty() {
        return Err(format!(
            "Not enough bars: each step needs {} in-sample bars and some after them, and there are {}.",
            w.in_sample,
            bars.len()
        ));
    }
    if w.optimize.params.is_empty() {
        return Err("Pick at least one input to optimize.".into());
    }
    let per = optimize::planned(&w.optimize).ok_or_else(|| {
        format!(
            "That's {} combinations per window, more than the grid's {}. Narrow the ranges or use Random or Bayesian.",
            optimize::combinations(&w.optimize.params),
            optimize::MAX_GRID
        )
    })?;
    progress.add_total(per * wins.len());
    let mut res = WalkResult::default();
    let mut eq = f64::NAN;
    let (mut in_gain, mut out_gain, mut in_bars, mut out_bars) = (0.0, 0.0, 0usize, 0usize);
    let mut out_trades: Vec<Trade> = Vec::new();
    for (in_from, in_to, out_to) in wins {
        if progress.cancelled() {
            res.cancelled = true;
            break;
        }
        // Where the window is in `all`, and its warm-up before it.
        let at = range.start + in_from;
        let warm = lead.min(at);
        let from = (warm > 0).then(|| all[at].time);
        let run = |v: &[PValue], b: &[Bar]| run(v, b, from);
        let outcome = optimize::search(&w.optimize, &all[at - warm..range.start + in_to], &run, progress)?;
        // Stopped halfway: the best of some of the runs isn't this window's.
        if outcome.cancelled && outcome.trials.len() < per {
            res.cancelled = true;
            break;
        }
        let mut win = Window {
            in_from,
            in_to,
            out_to,
            in_time: (bars[in_from].time, bars[in_to - 1].time),
            out_time: (bars[in_to].time, bars[out_to - 1].time),
            values: None,
            in_sample: Summary::default(),
            in_score: f64::NAN,
            in_net: 0.0,
            out_net: 0.0,
            in_pct: 0.0,
            out_pct: 0.0,
            out_trades: 0,
            out_winners: 0,
            out_max_drawdown: 0.0,
        };
        let best = outcome.best().cloned();
        let off = warm + in_to - in_from;
        // A script that stopped early (a runtime error) may have no equity
        // on the out-of-sample bars: then it's as if nothing scored.
        let ran = best
            .as_ref()
            .and_then(|t| run(&t.values, &all[at - warm..range.start + out_to]).map(|b| (t.clone(), b)))
            .filter(|(_, b)| b.equity.len() >= off);
        if let Some((t, b)) = ran {
            if res.initial_capital == 0.0 {
                res.initial_capital = b.props.initial_capital;
                eq = res.initial_capital;
            }
            let sized = b.props.qty_type == QtyType::PercentOfEquity;
            res.sized = sized;
            let capital = b.props.initial_capital;
            let curve = &b.equity[..b.equity.len().min(warm + out_to - in_from)];
            // The equity this part began with, then each bar's.
            let mut seg = vec![eq];
            // (An account lost in-sample trades nothing after.)
            let lost = sized && curve[off - 1] <= 0.0;
            for k in off..curve.len() {
                let (was, now) = (curve[k - 1], curve[k]);
                if !sized {
                    eq += now - was;
                } else if !lost {
                    // Orders grow with the account, and this run's is as big
                    // as its in-sample part left it: the curve takes the
                    // change in percent. A lost account stays lost.
                    eq *= if was > 0.0 { (now / was).max(0.0) } else { 0.0 };
                }
                seg.push(eq);
                res.equity.push((all[at - warm + k].time, eq));
            }
            let trades: Vec<&Trade> = b.trades.iter().filter(|x| x.exit_bar >= off).collect();
            win.in_net = curve[off - 1] - capital;
            win.out_net = eq - seg[0];
            win.in_pct = win.in_net / capital * 100.0;
            win.out_pct = if !sized {
                win.out_net / capital * 100.0
            } else if lost {
                0.0
            } else {
                ((curve[curve.len() - 1] / curve[off - 1]).max(0.0) - 1.0) * 100.0
            };
            win.out_trades = trades.len();
            win.out_winners = trades.iter().filter(|x| x.pnl > 0.0).count();
            win.out_max_drawdown = max_dd(&seg);
            out_trades.extend(trades.into_iter().cloned());
            in_gain += gain(win.in_pct, sized);
            out_gain += gain(win.out_pct, sized);
            in_bars += in_to - in_from;
            out_bars += out_to - in_to;
            win.in_sample = t.summary;
            win.in_score = t.score;
            win.values = Some(t.values);
        } else {
            // Nothing scored in-sample (or the run stopped before the
            // out-of-sample bars): stay flat out-of-sample.
            for b in &bars[in_to..out_to] {
                if !eq.is_nan() {
                    res.equity.push((b.time, eq));
                }
            }
        }
        res.windows.push(win);
    }
    res.out_net = res.windows.iter().map(|w| w.out_net).sum();
    res.out_trades = out_trades.len();
    res.out_percent_profitable = if out_trades.is_empty() {
        0.0
    } else {
        out_trades.iter().filter(|t| t.pnl > 0.0).count() as f64 / out_trades.len() as f64 * 100.0
    };
    let curve: Vec<f64> = std::iter::once(res.initial_capital)
        .chain(res.equity.iter().map(|e| e.1))
        .collect();
    res.out_max_drawdown = max_dd(&curve);
    res.efficiency = if in_gain > 0.0 && in_bars > 0 && out_bars > 0 {
        (out_gain / out_bars as f64) / (in_gain / in_bars as f64) * 100.0
    } else {
        f64::NAN
    };
    let traded: Vec<&Window> = res.windows.iter().filter(|w| w.values.is_some()).collect();
    let whole: Vec<&Window> = (traded.iter().cloned())
        .filter(|x| (x.out_to - x.in_to) * 2 >= w.out_sample)
        .collect();
    let traded = if whole.is_empty() { traded } else { whole };
    res.profitable_windows = if traded.is_empty() {
        0.0
    } else {
        traded.iter().filter(|w| w.out_pct > 0.0).count() as f64 / traded.len() as f64 * 100.0
    };
    res.cancelled |= progress.cancelled();
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quant::optimize::Method;
    use crate::quant::optimize::tests::{bars, closes, ma_cross};
    use crate::quant::{Objective, Param, Range};
    use crate::{Broker, Order, OrderKind, Props};

    fn setup(anchored: bool) -> WalkSetup {
        WalkSetup {
            optimize: Setup {
                params: vec![
                    Param {
                        id: "fast".into(),
                        title: "Fast".into(),
                        range: Range::Int {
                            from: 3,
                            to: 12,
                            step: 3,
                        },
                    },
                    Param {
                        id: "slow".into(),
                        title: "Slow".into(),
                        range: Range::Int {
                            from: 20,
                            to: 40,
                            step: 10,
                        },
                    },
                ],
                method: Method::Grid,
                objective: Objective::NetProfit,
                min_trades: 1,
                seed: 1,
            },
            in_sample: 300,
            out_sample: 100,
            anchored,
        }
    }

    #[test]
    fn windows_roll_or_anchor() {
        let w = setup(false);
        assert_eq!(
            windows(650, &w),
            vec![(0, 300, 400), (100, 400, 500), (200, 500, 600), (300, 600, 650)]
        );
        let a = setup(true);
        assert_eq!(windows(650, &a)[2], (0, 500, 600));
        assert!(windows(300, &w).is_empty());
    }

    #[test]
    fn stitched_equity_matches_window_profits() {
        let bars = bars(800);
        let p = Progress::default();
        let r = walk_forward(&setup(false), &bars, &ma_cross, &p).expect("runs");
        assert_eq!(r.windows.len(), 5);
        assert_eq!(p.done.load(std::sync::atomic::Ordering::Relaxed), 5 * 12);
        assert_eq!(r.equity.len(), 500);
        let last = r.equity.last().expect("equity").1;
        assert!((last - r.initial_capital - r.out_net).abs() < 1e-6);
        // Each window's own out-of-sample run reproduces its piece.
        let w = &r.windows[1];
        let b = ma_cross(w.values.as_ref().expect("values"), &bars[w.in_from..w.out_to]).expect("run");
        let off = w.in_to - w.in_from;
        assert!((b.equity[b.equity.len() - 1] - b.equity[off - 1] - w.out_net).abs() < 1e-9);
        assert!(r.equity.windows(2).all(|x| x[0].0 < x[1].0));
    }

    /// Windows of 5 + 5 bars at these closes. The strategy buys on bar 1, sells
    /// on bar 2 and, if it `holds`, buys on bar 3 and never sells.
    fn five_and_five(prices: [f64; 10], holds: bool) -> (WalkSetup, WalkResult) {
        let at: Vec<(i64, f64)> = (0..).zip(prices).collect();
        let run = |_: &[PValue], bars: &[Bar]| {
            let mut b = Broker::new(Props::default());
            for (i, bar) in bars.iter().enumerate() {
                b.open_bar(i, bar);
                match i {
                    0 => b.submit(Order::market("L", OrderKind::Entry, true)),
                    1 => b.submit(Order::market("L", OrderKind::Close, true)),
                    2 if holds => b.submit(Order::market("L", OrderKind::Entry, true)),
                    _ => {}
                }
                b.close_bar(bar);
            }
            Some(b)
        };
        let mut w = setup(false);
        (w.in_sample, w.out_sample) = (5, 5);
        let r = walk_forward(&w, &closes(&at), &run, &Progress::default());
        (w, r.expect("runs"))
    }

    #[test]
    fn efficiency_counts_open_trades_on_both_sides() {
        // In-sample +1 closed and +9 open, out-of-sample +5: half as much.
        let (w, r) = five_and_five(
            [100.0, 100.0, 101.0, 100.0, 109.0, 110.0, 111.0, 112.0, 113.0, 114.0],
            true,
        );
        let win = &r.windows[0];
        assert_eq!((r.windows.len(), win.in_sample.net_profit), (1, 1.0));
        assert_eq!((win.in_net, win.out_net, r.efficiency), (10.0, 5.0, 50.0));
        // The export shows what the efficiency is made of.
        let csv = crate::quant::export::walk_forward_csv(&w.optimize, &r);
        assert!(csv.lines().nth(1).expect("a window").contains(",10,1,5,"), "{csv}");

        // A closed loss under a larger open gain is still a profit...
        let (_, r) = five_and_five(
            [100.0, 100.0, 99.0, 100.0, 111.0, 112.0, 113.0, 114.0, 115.0, 116.0],
            true,
        );
        assert_eq!((r.windows[0].in_sample.net_profit, r.efficiency), (-1.0, 50.0));
        // ...and a closed gain under a larger open loss isn't one.
        let (_, r) = five_and_five([100.0, 100.0, 101.0, 100.0, 95.0, 96.0, 97.0, 98.0, 99.0, 100.0], true);
        assert_eq!((r.windows[0].in_sample.net_profit, r.windows[0].in_net), (1.0, -4.0));
        assert!(r.efficiency.is_nan());
    }

    #[test]
    fn a_window_that_ends_flat_has_its_closed_profit() {
        let (_, r) = five_and_five(
            [100.0, 100.0, 101.0, 100.0, 109.0, 110.0, 111.0, 112.0, 113.0, 114.0],
            false,
        );
        let win = &r.windows[0];
        assert_eq!((win.in_net, win.in_sample.net_profit, win.out_net), (1.0, 1.0, 0.0));
        assert_eq!(r.efficiency, 0.0);
    }

    #[test]
    fn a_run_that_stops_early_stays_flat() {
        // As a script with a runtime error on bar 250 would (issue #59):
        // equity ends before the out-of-sample bars start at 300.
        let run = |v: &[PValue], b: &[Bar]| ma_cross(v, &b[..b.len().min(250)]);
        let r = walk_forward(&setup(false), &bars(800), &run, &Progress::default()).expect("runs");
        assert_eq!(r.windows.len(), 5);
        assert!(r.windows.iter().all(|w| w.values.is_none() && w.out_net == 0.0));
    }

    #[test]
    fn too_few_bars_is_a_plain_error() {
        let e = walk_forward(&setup(false), &bars(200), &ma_cross, &Progress::default()).unwrap_err();
        assert!(e.starts_with("Not enough bars"), "{e}");
    }

    #[test]
    fn huge_windows_dont_overflow() {
        let mut w = setup(false);
        w.out_sample = usize::MAX;
        assert_eq!(windows(650, &w), [(0, 300, 650)]);
        w.in_sample = usize::MAX;
        assert!(windows(650, &w).is_empty());
    }

    /// Stopped in its second window: only the first, whole, is there.
    #[test]
    fn a_stopped_run_keeps_whole_windows() {
        use std::sync::atomic::Ordering::Relaxed;
        let p = Progress::default();
        let run = |v: &[PValue], b: &[Bar]| {
            p.cancel.fetch_or(p.done.load(Relaxed) >= 17, Relaxed);
            ma_cross(v, b)
        };
        let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().expect("pool");
        let r = pool
            .install(|| walk_forward(&setup(false), &bars(800), &run, &p))
            .expect("runs");
        assert!(r.cancelled && p.done.load(Relaxed) > 12);
        assert_eq!(r.windows.len(), 1);
        assert_eq!(r.equity.len(), 100);
    }

    #[test]
    fn a_windows_first_bar_counts_in_its_drawdown() {
        // Bought at 100 and held; the first out-of-sample bar loses 30.
        let (_, r) = five_and_five([100.0, 100.0, 101.0, 100.0, 110.0, 80.0, 85.0, 90.0, 95.0, 99.0], true);
        assert_eq!((r.windows[0].out_max_drawdown, r.out_max_drawdown), (30.0, 30.0));
    }

    #[test]
    fn a_short_last_window_isnt_half_of_them() {
        // Ten bars of profit, then a window of one losing bar.
        let run = |_: &[PValue], b: &[Bar]| Some(crate::quant::optimize::tests::hold_from(0, b));
        let mut w = setup(false);
        (w.in_sample, w.out_sample, w.optimize.min_trades) = (10, 10, 0);
        let mut at: Vec<(i64, f64)> = (0..21).map(|i| (i, 100.0 + i as f64)).collect();
        at[20].1 = 90.0;
        let r = walk_forward(&w, &closes(&at), &run, &Progress::default()).expect("runs");
        assert_eq!(r.windows.len(), 2);
        assert!(r.windows[1].out_net < 0.0);
        assert_eq!(r.profitable_windows, 100.0);
        // The only one there is counts.
        at.truncate(12);
        let r = walk_forward(&w, &closes(&at), &run, &Progress::default()).expect("runs");
        assert_eq!((r.windows.len(), r.profitable_windows), (1, 100.0));
    }

    /// Everything in one contract's worth of the account, held throughout.
    fn all_in(capital: f64, percent: f64, bars: &[Bar]) -> Broker {
        let mut b = Broker::new(Props {
            initial_capital: capital,
            qty_type: QtyType::PercentOfEquity,
            qty_value: percent,
            margin_long: 0.0,
            process_orders_on_close: true,
            ..Props::default()
        });
        for (i, x) in bars.iter().enumerate() {
            b.open_bar(i, x);
            if i == 0 {
                b.submit(Order::market("L", OrderKind::Entry, true));
            }
            b.close_bar(x);
        }
        b
    }

    /// With all of the account in it, +1% a bar is +1% a bar in both parts,
    /// whatever the account has grown to, and the curve is one account's.
    #[test]
    fn an_account_that_grew_is_compared_by_returns() {
        let at: Vec<(i64, f64)> = (0..301).map(|i| (i, 100.0 * 1.01f64.powi(i as i32))).collect();
        let run = |_: &[PValue], b: &[Bar]| Some(all_in(1000.0, 100.0, b));
        let mut w = setup(false);
        (w.in_sample, w.out_sample, w.optimize.min_trades) = (101, 50, 0);
        let r = walk_forward(&w, &closes(&at), &run, &Progress::default()).expect("runs");
        // (Bought at the first bar's close: 100 of its 101 bars count.)
        assert!((r.efficiency - 101.0).abs() < 1e-6, "{}", r.efficiency);
        assert!(r.sized);
        let (first, last) = (&r.windows[0], r.windows.last().expect("one"));
        assert!((first.out_pct - (1.01f64.powi(50) - 1.0) * 100.0).abs() < 1e-9);
        assert!((first.out_pct - last.out_pct).abs() < 1e-9 && last.out_net > first.out_net);
        let end = 1000.0 * 1.01f64.powi(200);
        assert!((r.equity.last().expect("curve").1 - end).abs() < 1e-6);
        assert!((r.out_net - (end - 1000.0)).abs() < 1e-6);
        // The sheet's percentages make the same curve.
        let grown: f64 = r.windows.iter().map(|w| 1.0 + w.out_pct / 100.0).product();
        assert!((grown * 1000.0 - end).abs() < 1e-6);
    }

    /// Three times the account in it, and the price halves: nothing is left,
    /// and that's the end of the curve, not a number that breaks.
    #[test]
    fn a_lost_account_stays_lost() {
        let mut at: Vec<(i64, f64)> = (0..40).map(|i| (i, 100.0 + i as f64)).collect();
        at[25..].iter_mut().for_each(|x| x.1 /= 2.0);
        let run = |_: &[PValue], b: &[Bar]| Some(all_in(1000.0, 300.0, b));
        let mut w = setup(false);
        (w.in_sample, w.out_sample, w.optimize.min_trades) = (20, 10, 0);
        let r = walk_forward(&w, &closes(&at), &run, &Progress::default()).expect("runs");
        assert_eq!(
            (r.windows[0].out_pct, r.out_net, r.out_max_drawdown > 1000.0),
            (-100.0, -1000.0, true)
        );
        assert!(r.equity.iter().all(|e| e.1 >= 0.0) && r.equity.last().expect("curve").1 == 0.0);
        // Lost in-sample: nothing to trade after, and nothing lost there.
        assert_eq!(r.windows[1].out_pct, 0.0);
        assert!(r.efficiency.is_nan() || r.efficiency < 0.0, "{}", r.efficiency);
    }

    /// What was saved before these numbers were there still loads.
    #[test]
    fn older_results_load() {
        let r = walk_forward(&setup(false), &bars(800), &ma_cross, &Progress::default()).expect("runs");
        let mut j = serde_json::to_value(&r).expect("json");
        j.as_object_mut().expect("result").remove("sized");
        for w in j["windows"].as_array_mut().expect("windows") {
            let w = w.as_object_mut().expect("window");
            for k in ["in_net", "in_pct", "out_pct"] {
                assert!(w.remove(k).is_some());
            }
            w["in_sample"]["profit_factor"] = 1.0.into();
        }
        let old: WalkResult = serde_json::from_value(j).expect("loads");
        assert_eq!((old.out_net, old.windows[0].in_net), (r.out_net, 0.0));
    }
}
