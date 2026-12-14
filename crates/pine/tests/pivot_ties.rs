//! `ta.pivothigh`/`ta.pivotlow` when values tie: TradingView gives the pivot
//! to the latest of the equal bars (checked on TradingView, Dec 2026, issue
//! #107). The Pine engine and the built-in "Pivot Points High Low" must agree.

use opentern_core::{Bar, Timeframe, Unit};
use opentern_pine::{Env, compile};
use opentern_series::builtins;
use opentern_series::study::{Inputs, Instance, Value};

fn bars(highs: &[f64], lows: &[f64]) -> Vec<Bar> {
    highs
        .iter()
        .zip(lows)
        .enumerate()
        .map(|(i, (&h, &l))| Bar {
            time: i as i64 * 60_000,
            open: l,
            high: h,
            low: l,
            close: h,
            volume: 1.0,
            quote_volume: None,
        })
        .collect()
}

/// Bars where a pivot shows (the confirmation bar), from the Pine engine and
/// from the built-in: (highs, lows) for each.
fn pivots(highs: &[f64], lows: &[f64], left: usize, right: usize) -> [(Vec<usize>, Vec<usize>); 2] {
    let bars = bars(highs, lows);
    let tf = Timeframe::new(1, Unit::Minute);
    let hits = |p: &[f64]| (0..p.len()).filter(|&i| !p[i].is_nan()).collect::<Vec<_>>();

    let source = format!(
        "//@version=6\nindicator(\"Ties\")\nplot(ta.pivothigh(high, {left}, {right}))\nplot(ta.pivotlow(low, {left}, {right}))\n"
    );
    let script = compile(&source, "ties.pine", Env::default()).unwrap();
    let mut pine = Instance::with_factory(script.meta(), &Inputs::default(), script.factory());
    pine.recompute(&bars, &[], tf);

    let meta = builtins::by_id("pivots_hl").unwrap();
    let mut inputs = meta.default_inputs();
    inputs.set("left", Value::Int(left as i64));
    inputs.set("right", Value::Int(right as i64));
    let mut built = Instance::new(meta, &inputs.normalized(meta));
    built.recompute(&bars, &[], tf);

    [
        (hits(&pine.out.plots[0]), hits(&pine.out.plots[1])),
        (hits(&built.out.plots[0]), hits(&built.out.plots[1])),
    ]
}

/// The rule written plainly: the value `right` bars back is a pivot high if no
/// bar after it is as high, and no bar before it (in the window) is higher.
fn expected(v: &[f64], left: usize, right: usize, high: bool) -> Vec<usize> {
    let better = |a: f64, b: f64| if high { a > b } else { a < b };
    (left + right..v.len())
        .filter(|&i| {
            let c = v[i - right];
            (i - right - left..i - right).all(|j| !better(v[j], c)) && (i - right + 1..=i).all(|j| better(c, v[j]))
        })
        .collect()
}

#[test]
fn equal_highs_and_lows_go_to_the_latest_bar() {
    // The case checked on TradingView: left = right = 1.
    let [pine, built] = pivots(&[1.0, 5.0, 5.0, 1.0], &[5.0, 1.0, 1.0, 5.0], 1, 1);
    assert_eq!(pine, (vec![3], vec![3]), "Pine engine");
    assert_eq!(built, pine, "built-in");

    // Three equal bars: still the last one.
    let [pine, built] = pivots(&[1.0, 5.0, 5.0, 5.0, 1.0], &[5.0, 1.0, 1.0, 1.0, 5.0], 1, 1);
    assert_eq!(pine, (vec![4], vec![4]));
    assert_eq!(built, pine);

    // A tie inside a wider window: the newer 5 wins, the older one doesn't.
    let h = [1.0, 5.0, 2.0, 5.0, 2.0, 1.0, 0.0];
    let l: Vec<f64> = h.iter().map(|x| 6.0 - x).collect();
    let [pine, built] = pivots(&h, &l, 2, 2);
    assert_eq!(pine, (vec![5], vec![5]));
    assert_eq!(built, pine);

    // A flat series never has a pivot.
    let flat = [3.0; 12];
    let [pine, built] = pivots(&flat, &flat, 2, 2);
    assert_eq!(pine, (vec![], vec![]));
    assert_eq!(built, pine);
}

#[test]
fn both_engines_follow_the_rule_on_tie_heavy_data() {
    // Values 0..4 only, so ties are everywhere.
    let mut seed = 0x2545_f491_u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((seed >> 33) % 5) as f64
    };
    let highs: Vec<f64> = (0..400).map(|_| next()).collect();
    let lows: Vec<f64> = (0..400).map(|_| next()).collect();
    for (left, right) in [(1, 1), (2, 2), (3, 1), (1, 3), (5, 5), (4, 0), (0, 4)] {
        let [pine, built] = pivots(&highs, &lows, left, right);
        let want = (expected(&highs, left, right, true), expected(&lows, left, right, false));
        assert_eq!(pine, want, "Pine engine, left {left}, right {right}");
        // The built-in's inputs start at 1 bar.
        if left > 0 && right > 0 {
            assert_eq!(built, want, "built-in, left {left}, right {right}");
        }
    }
}
