//! Whether walk-forward's Efficiency is fair: on made-up markets that behave
//! the same throughout, with nothing tuned, it should be about 100%.

use super::optimize::{Method, Setup};
use super::walkforward::{WalkSetup, Window, walk_forward_in};
use super::{Objective, PValue, Param, Progress, Range, Rng};
use crate::{Broker, Commission, Order, OrderKind, Props, QtyType};
use opentern_core::Bar;
use rayon::prelude::*;

const DAY: i64 = 86_400_000;
const CAP: f64 = 10_000.0;

/// What is tested, and on what.
#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    /// The mean's lengths tried, by 10.
    mean: (i64, i64),
    sizing: (QtyType, f64),
    /// The market's drift, in points a bar (in thousandths with `geo`).
    drift: f64,
    geo: bool,
    /// Buys only where the close crosses the mean, not wherever it's above.
    cross: bool,
    short: bool,
    /// Percent of each order.
    fee: f64,
    parts: (usize, usize),
    anchored: bool,
    /// Fewest closed trades in-sample.
    few: usize,
}

const PLAIN: Case = Case {
    name: "",
    mean: (50, 50),
    sizing: (QtyType::Fixed, 1.0),
    drift: 1.0,
    geo: false,
    cross: false,
    short: false,
    fee: 0.0,
    parts: (500, 100),
    anchored: false,
    few: 1,
};

/// A random walk with a drift per bar.
fn market(seed: u64, n: usize, geo: bool, drift: impl Fn(usize) -> f64) -> Vec<Bar> {
    let mut r = Rng::new(seed * 7919 + 1);
    let mut c: f64 = 1000.0;
    (0..n)
        .map(|i| {
            let o = c;
            let z = (-2.0 * (1.0 - r.f64()).ln()).sqrt() * (std::f64::consts::TAU * r.f64()).cos();
            if geo {
                c *= 1.0 + drift(i) / 1000.0 + 0.006 * z;
            } else {
                c += drift(i) + 6.0 * z;
            }
            Bar {
                time: i as i64 * DAY,
                open: o,
                high: o.max(c),
                low: o.min(c),
                close: c,
                quote_volume: None,
                volume: 1.0,
            }
        })
        .collect()
}

/// In while the close is on its side of its mean, out when it isn't.
fn trend(case: &Case, v: &[PValue], bars: &[Bar], from: Option<i64>) -> Option<Broker> {
    let PValue::Int(n) = v[0] else { return None };
    let n = n as usize;
    let mut b = Broker::new(Props {
        initial_capital: CAP,
        qty_type: case.sizing.0,
        qty_value: case.sizing.1,
        commission: Commission::Percent,
        commission_value: case.fee,
        ..Props::default()
    });
    b.span = from.map(|t| (t, i64::MAX));
    let (mut sum, mut was) = (0.0, None);
    for (i, bar) in bars.iter().enumerate() {
        b.open_bar(i, bar);
        sum += bar.close;
        if i >= n {
            sum -= bars[i - n].close;
        }
        if i + 1 >= n {
            let m = sum / n as f64;
            let on = if case.short { bar.close < m } else { bar.close > m };
            let held = b.position_size() != 0.0;
            if !held && on && (!case.cross || was == Some(false)) {
                b.submit(Order::market("E", OrderKind::Entry, !case.short));
            } else if held && !on {
                b.submit(Order::market("E", OrderKind::Close, !case.short));
            }
            was = Some(on);
        }
        b.close_bar(bar);
    }
    Some(b)
}

fn setup(case: &Case) -> WalkSetup {
    WalkSetup {
        optimize: Setup {
            params: vec![Param {
                id: "n".into(),
                title: "n".into(),
                range: Range::Int {
                    from: case.mean.0,
                    to: case.mean.1,
                    step: 10,
                },
            }],
            method: Method::Grid,
            objective: Objective::NetProfit,
            min_trades: case.few,
            seed: 1,
        },
        in_sample: case.parts.0,
        out_sample: case.parts.1,
        anchored: case.anchored,
    }
}

/// Gains and the bars they took, in-sample and out.
#[derive(Clone, Copy, Default)]
struct Sum([f64; 4]);

impl Sum {
    fn add(&mut self, o: [f64; 4]) {
        self.0.iter_mut().zip(o).for_each(|(a, b)| *a += b);
    }
    fn pct(&self) -> f64 {
        let [i, ib, o, ob] = self.0;
        (o / ob) / (i / ib) * 100.0
    }
}

/// The ways of counting it: before, PR #177's, then with warm-up and by
/// returns: as it is, without the in-sample candles a warm-up is missing
/// for, and without such windows.
fn ways(case: &Case, seed: u64, range: std::ops::Range<usize>, bars: &[Bar]) -> ([Sum; 5], [f64; 3]) {
    let w = setup(case);
    let run = |v: &[PValue], b: &[Bar], from: Option<i64>| trend(case, v, b, from);
    let mut sums = [Sum::default(); 5];
    let sized = case.sizing.0 == QtyType::PercentOfEquity;
    let walk = |lead: usize| {
        walk_forward_in(&w, bars, range.clone(), lead, &run, &Progress::default())
            .unwrap_or_else(|e| panic!("{seed}: {e}"))
    };
    let again = |win: &Window, lead: usize| {
        let at = range.start + win.in_from;
        let warm = lead.min(at);
        let b = trend(
            case,
            win.values.as_ref()?,
            &bars[at - warm..range.start + win.out_to],
            (warm > 0).then(|| bars[at].time),
        )?;
        Some((b, warm, win.in_to - win.in_from, win.out_to - win.in_to))
    };
    for win in &walk(0).windows {
        let Some((b, _, i, o)) = again(win, 0) else { continue };
        let (eq, end) = (b.equity[i - 1], b.equity[i + o - 1]);
        let (ib, ob) = (i as f64, o as f64);
        sums[0].add([win.in_sample.net_profit, ib, end - eq, ob]);
        sums[1].add([eq - CAP, ib, end - eq, ob]);
    }
    let r = walk(500);
    for win in &r.windows {
        let Some((b, warm, i, o)) = again(win, 500) else {
            continue;
        };
        let g = |from: usize, to: usize| {
            let at = |k: usize| if k == 0 { CAP } else { b.equity[k - 1] };
            if sized {
                (at(to) / at(from)).max(0.01).ln()
            } else {
                at(to) - at(from)
            }
        };
        let (off, end) = (warm + i, warm + i + o);
        // (Its own run was warmed up as this one is.)
        assert!((win.in_net - (b.equity[off - 1] - CAP)).abs() < 1e-6);
        let out = g(off, end);
        sums[2].add([g(warm, off), i as f64, out, o as f64]);
        let cold = (500 - warm).min(i / 2);
        sums[3].add([g(warm + cold, off), (i - cold) as f64, out, o as f64]);
        // (Trading on the warm-up too, so a position may be carried in.)
        let at = range.start + win.in_from;
        let held = win
            .values
            .as_ref()
            .and_then(|v| trend(case, v, &bars[at - warm..at + i], None));
        if let Some(h) = held {
            let (a, z) = (
                h.equity.get(warm.wrapping_sub(1)).copied().unwrap_or(CAP),
                h.equity[off - 1],
            );
            sums[4].add([
                if sized { (z / a).max(0.01).ln() } else { z - a },
                i as f64,
                out,
                o as f64,
            ]);
        }
    }
    let one = |s: &Sum| if s.0[0] > 0.0 { s.pct() } else { f64::NAN };
    let each = [one(&sums[0]), one(&sums[1]), r.efficiency];
    (sums, each)
}

fn measure(case: &Case, seeds: u64, bars: impl Fn(u64) -> (std::ops::Range<usize>, Vec<Bar>) + Sync) -> [f64; 5] {
    let all: Vec<([Sum; 5], [f64; 3])> = (0..seeds)
        .into_par_iter()
        .map(|s| {
            let (range, bars) = bars(s);
            ways(case, s, range, &bars)
        })
        .collect();
    let mut sums = [Sum::default(); 5];
    for (s, _) in &all {
        sums.iter_mut().zip(s).for_each(|(a, b)| a.add(b.0));
    }
    let over: Vec<String> = (0..3)
        .map(|k| {
            let mut e: Vec<f64> = all.iter().map(|a| a.1[k]).filter(|e| !e.is_nan()).collect();
            e.sort_by(f64::total_cmp);
            let n = e.iter().filter(|e| **e > 50.0).count() as f64 / seeds as f64 * 100.0;
            format!("{:.0}%, {n:.0}%", super::quantile(&e, 0.5))
        })
        .collect();
    let p = sums.map(|s| s.pct());
    let p: [f64; 5] = p;
    println!(
        "| {} | {} | {} |",
        case.name,
        p.map(|p| format!("{p:.0}%")).join(" | "),
        over.join(" | ")
    );
    p
}

fn steady(case: &Case, n: usize) -> impl Fn(u64) -> (std::ops::Range<usize>, Vec<Bar>) + Sync {
    let c = *case;
    move |s| (0..n, market(s, n, c.geo, |_| c.drift))
}

/// The same, short enough to run every time: what the benchmark below says
/// in minutes, on fewer markets.
#[test]
fn efficiency_is_fair() {
    let pct = (QtyType::PercentOfEquity, 100.0);
    let of = |c: Case| measure(&c, 12, steady(&c, 1700));
    let [before, pr, now, ..] = of(Case {
        name: "fixed size",
        ..PLAIN
    });
    assert!(
        before > 130.0 && pr > 106.0 && (now - 100.0).abs() < 6.0,
        "{before} {pr} {now}"
    );
    let [before, pr, now, ..] = of(Case {
        name: "100% of equity",
        sizing: pct,
        geo: true,
        ..PLAIN
    });
    assert!(
        before > 150.0 && pr > 120.0 && (now - 100.0).abs() < 6.0,
        "{before} {pr} {now}"
    );
    // An edge that's gone out-of-sample shows, and so does noise.
    let gone = Case {
        name: "edge gone",
        ..PLAIN
    };
    let now = measure(&gone, 150, |s| {
        (500..1100, market(s, 1100, false, |i| if i < 1000 { 1.0 } else { 0.0 }))
    })[2];
    assert!(now.abs() < 25.0, "{now}");
    let noise = Case {
        name: "pure noise, tuned",
        mean: (10, 100),
        drift: 0.0,
        ..PLAIN
    };
    let now = of(noise)[2];
    assert!(now < 40.0, "{now}");
}

#[test]
#[ignore = "minutes long: prints the table in docs/metrics.md"]
fn efficiency_table() {
    let pct = (QtyType::PercentOfEquity, 100.0);
    println!(
        "| | before | PR | after | after, less the cold in-sample | after, position carried in | median, runs over 50%: before | PR | after |"
    );
    for c in [
        Case {
            name: "mean 20, fixed size",
            mean: (20, 20),
            ..PLAIN
        },
        Case {
            name: "mean 50, fixed size",
            ..PLAIN
        },
        Case {
            name: "mean 100, fixed size",
            mean: (100, 100),
            ..PLAIN
        },
        Case {
            name: "mean 50, cash",
            sizing: (QtyType::Cash, 1000.0),
            geo: true,
            ..PLAIN
        },
        Case {
            name: "mean 50, 100% of equity",
            sizing: pct,
            geo: true,
            ..PLAIN
        },
        Case {
            name: "mean 50, 20% of equity",
            sizing: (pct.0, 20.0),
            geo: true,
            ..PLAIN
        },
        Case {
            name: "mean 50, 100% of equity, losing",
            sizing: pct,
            geo: true,
            drift: -0.5,
            ..PLAIN
        },
        Case {
            name: "mean 50, 100% of equity, 0.05% commission",
            sizing: pct,
            geo: true,
            fee: 0.05,
            ..PLAIN
        },
        Case {
            name: "mean 50, fixed, 0.05% commission",
            fee: 0.05,
            ..PLAIN
        },
        Case {
            name: "mean 50, short, fixed",
            short: true,
            drift: -0.35,
            ..PLAIN
        },
        Case {
            name: "mean 50, short, 100% of equity",
            short: true,
            sizing: pct,
            geo: true,
            drift: -1.0,
            ..PLAIN
        },
        Case {
            name: "crosses mean 50, fixed",
            cross: true,
            ..PLAIN
        },
        Case {
            name: "crosses mean 100, fixed",
            cross: true,
            mean: (100, 100),
            ..PLAIN
        },
        Case {
            name: "anchored, mean 50, fixed",
            anchored: true,
            ..PLAIN
        },
        Case {
            name: "anchored, mean 100, fixed",
            anchored: true,
            mean: (100, 100),
            ..PLAIN
        },
        Case {
            name: "anchored, mean 50, 100% of equity",
            anchored: true,
            sizing: pct,
            geo: true,
            ..PLAIN
        },
        Case {
            name: "in 200 / out 50, mean 50, fixed",
            parts: (200, 50),
            ..PLAIN
        },
        Case {
            name: "in 200 / out 50, mean 100, fixed",
            parts: (200, 50),
            mean: (100, 100),
            ..PLAIN
        },
        Case {
            name: "in 100 / out 50, mean 50, fixed",
            parts: (100, 50),
            ..PLAIN
        },
        Case {
            name: "tuned 10..100, drift",
            mean: (10, 100),
            ..PLAIN
        },
        Case {
            name: "tuned 10..100, 100% of equity, drift",
            mean: (10, 100),
            sizing: pct,
            geo: true,
            ..PLAIN
        },
        Case {
            name: "tuned 10..100, pure noise",
            mean: (10, 100),
            drift: 0.0,
            ..PLAIN
        },
        Case {
            name: "tuned 10..100, pure noise, 100% of equity",
            mean: (10, 100),
            drift: 0.0,
            sizing: pct,
            geo: true,
            ..PLAIN
        },
    ] {
        measure(&c, 300, steady(&c, 2500));
    }
    for (name, cross, n, (i, o)) in [
        ("any trades, mean 100", false, 100, (500, 100)),
        ("any trades, mean 100, in 200 / out 50", false, 100, (200, 50)),
        ("any trades, crosses mean 50", true, 50, (500, 100)),
        ("any trades, crosses mean 100", true, 100, (500, 100)),
    ] {
        let c = Case {
            name,
            cross,
            mean: (n, n),
            parts: (i, o),
            few: 0,
            ..PLAIN
        };
        measure(&c, 300, steady(&c, 2500));
    }
    // The edge is there until the one window's out-of-sample part.
    for (name, after) in [("edge gone out-of-sample", 0.0), ("edge halved out-of-sample", 0.5)] {
        for sizing in [(QtyType::Fixed, 1.0), pct] {
            let geo = sizing == pct;
            let c = Case {
                name,
                sizing,
                geo,
                ..PLAIN
            };
            measure(&c, 3000, |s| {
                let d = move |i: usize| if i < 1000 { 1.0 } else { after };
                (500..1100, market(s, 1100, geo, d))
            });
        }
    }
}
