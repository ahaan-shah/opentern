use std::any::Any;

use opentern_core::{Bar, Timeframe, Unit};
use opentern_pine::{Env, PineStudy, compile};
use opentern_series::study::{Inputs, Instance};

fn bar((time, open, high, low, close, volume): (i64, f64, f64, f64, f64, f64)) -> Bar {
    Bar {
        time,
        open,
        high,
        low,
        close,
        volume,
        quote_volume: None,
    }
}

fn pine(state: Option<&dyn Any>) -> &PineStudy {
    let study = state.unwrap().downcast_ref::<PineStudy>().unwrap();
    assert!(study.error().is_none(), "{:?}", study.error());
    study
}

#[test]
fn realtime_pending_limit_survives_to_the_confirmed_bar() {
    pending_limit_survives(true);
}

/// The same without `calc_on_order_fills`: the order mustn't be lost either.
#[test]
fn realtime_pending_limit_survives_without_recalculating_on_fills() {
    pending_limit_survives(false);
}

fn pending_limit_survives(fills: bool) {
    let source = r#"//@version=6
strategy("PCE Pending Across Updates", overlay=true, calc_on_every_tick=true, calc_on_order_fills=COOF, process_orders_on_close=false)

const int seed = timestamp("28 Nov 2026 20:00 +0000")
const int target = timestamp("29 Nov 2026 08:00 +0000")
const int nextBar = timestamp("29 Nov 2026 12:00 +0000")
const float tp = 69.14

if time == seed and barstate.isconfirmed
    strategy.entry("S", strategy.short, qty=1)

varip bool submitted = false
if time == target and barstate.isrealtime and not barstate.isconfirmed and strategy.opentrades == 1 and not submitted and low > tp
    strategy.exit("TP", "S", limit=tp)
    submitted := true
    log.info("PCE_SUBMIT time={0} close={1} low={2} limit={3}", time, close, low, tp)

if time >= target and time <= nextBar
    string exitId = strategy.closedtrades > 0 ? strategy.closedtrades.exit_id(0) : "-"
    log.info("PCE_STATE time={0} rt={1} confirmed={2} new={3} close={4} low={5} submitted={6} open={7} closed={8} exit={9}", time, barstate.isrealtime, barstate.isconfirmed, barstate.isnew, close, low, submitted, strategy.opentrades, strategy.closedtrades, exitId)
"#
    .replace("COOF", if fills { "true" } else { "false" });
    let script = compile(&source, "pending_across_updates.pine", Env::default()).unwrap();
    let mut instance = Instance::with_factory(script.meta(), &Inputs::default(), script.factory());
    let tf = Timeframe::new(4, Unit::Hour);

    // Closed spot bars from the frozen 4h prefix, ending at 04:00 UTC.
    let mut bars = [
        (1_795_896_000_000, 70.57, 70.74, 70.07, 70.53, 106874.2983),
        (1_795_910_400_000, 70.53, 70.74, 70.11, 70.35, 60598.5971),
        (1_795_924_800_000, 70.35, 71.21, 70.25, 70.74, 32042.7581),
    ]
    .map(bar)
    .to_vec();
    instance.recompute(&bars, &[], tf);

    // Native TradingView Replay snapshots, before any recomputation.
    // BYBIT:SOLUSDT, 4h chart, 30m Replay interval, 2026-11-29 UTC.
    let target = [
        (1_795_939_200_000, 70.74, 70.74, 70.74, 70.74, 13184.27245),
        (1_795_939_200_000, 70.74, 70.9, 69.32, 69.99, 52737.0898),
        (1_795_939_200_000, 70.74, 70.9, 69.32, 69.81, 69312.6286),
        (1_795_939_200_000, 70.74, 70.9, 69.32, 69.61, 75283.1619),
        (1_795_939_200_000, 70.74, 70.9, 69.12, 69.39, 91677.5288),
        (1_795_939_200_000, 70.74, 70.9, 69.12, 69.44, 95340.1926),
        (1_795_939_200_000, 70.74, 70.9, 69.12, 69.95, 106359.5683),
        (1_795_939_200_000, 70.74, 70.9, 69.12, 69.95, 109333.511275),
    ]
    .map(bar);
    bars.push(target[0]);
    instance.update(&bars, &[], tf);
    let submitted = pine(instance.latest_state()).broker().unwrap();
    assert_eq!(submitted.lots.len(), 1);
    assert!(
        submitted
            .pending
            .iter()
            .any(|order| order.id == "TP" && order.limit == Some(69.14))
    );

    for snapshot in &target[1..] {
        *bars.last_mut().unwrap() = *snapshot;
        instance.update(&bars, &[], tf);
    }

    // TradingView Pine Logs report this closing update immediately before
    // the first 12:00 update. The closed OHLCV is frozen in the 4h fixture.
    *bars.last_mut().unwrap() = bar((1_795_939_200_000, 70.74, 70.9, 69.12, 70.5, 118255.3402));
    bars.push(bar((1_795_953_600_000, 70.5, 70.5, 70.5, 70.5, 841.4858)));
    instance.update(&bars, &[], tf);

    let committed = pine(instance.state()).broker().unwrap();
    let exits: Vec<_> = committed
        .fills
        .iter()
        .filter(|fill| fill.exit)
        .map(|fill| (fill.id.as_str(), fill.bar, fill.price))
        .collect();
    assert_eq!(
        exits,
        [("TP", 3, 69.14)],
        "the limit was submitted once on the opening update"
    );
    assert_eq!(committed.trades.len(), 1);
    assert!(committed.lots.is_empty());

    let successor = pine(instance.latest_state()).broker().unwrap();
    assert_eq!(successor.trades.len(), 1);
    assert!(successor.lots.is_empty());
}

#[test]
fn realtime_fill_callback_order_survives_without_calculating_on_every_tick() {
    let source = r#"//@version=6
strategy("Realtime fill callback", calc_on_order_fills=true, calc_on_every_tick=false, process_orders_on_close=false, pyramiding=2)

if bar_index == 0 and barstate.isconfirmed
    strategy.entry("E", strategy.long, qty=1)

varip bool submitted = false
if bar_index == 1 and barstate.isrealtime and not barstate.isconfirmed and strategy.opentrades == 1 and not submitted
    strategy.entry("CB", strategy.long, qty=1, limit=99)
    submitted := true
    log.info("submitted CB")

plot(submitted ? 1 : 0)
"#;
    let script = compile(source, "realtime_fill_callback.pine", Env::default()).unwrap();
    let mut instance = Instance::with_factory(script.meta(), &Inputs::default(), script.factory());
    let tf = Timeframe::new(1, Unit::Hour);
    let hour = 3_600_000;
    let mut bars = vec![bar((0, 100.0, 100.0, 100.0, 100.0, 1.0))];
    instance.recompute(&bars, &[], tf);

    // E fills on the opening update. CB's limit is below every price so far.
    bars.push(bar((hour, 100.0, 100.0, 100.0, 100.0, 1.0)));
    instance.update(&bars, &[], tf);
    let opening = pine(instance.latest_state());
    let broker = opening.broker().unwrap();
    assert_eq!(broker.fills.len(), 1);
    assert_eq!(broker.fills[0].id, "E");
    assert_eq!(broker.pending.len(), 1);
    assert_eq!(broker.pending[0].id, "CB");
    assert_eq!(broker.pending[0].limit, Some(99.0));
    assert_eq!(
        opening
            .logs()
            .iter()
            .filter(|log| log.ends_with("submitted CB"))
            .count(),
        1
    );

    let assert_filled = |study: &PineStudy, phase: &str| {
        let broker = study.broker().unwrap();
        let fills: Vec<_> = broker
            .fills
            .iter()
            .map(|fill| (fill.id.as_str(), fill.bar, fill.price, fill.qty))
            .collect();
        assert_eq!(fills, [("E", 1, 100.0, 1.0), ("CB", 1, 99.0, 1.0)], "{phase}");
        let lots: Vec<_> = broker.lots.iter().map(|lot| (lot.id.as_str(), lot.qty)).collect();
        assert_eq!(lots, [("E", 1.0), ("CB", 1.0)], "{phase}");
        assert!(broker.pending.is_empty(), "{phase}");
        assert!(!study.logs().iter().any(|log| log.ends_with("submitted CB")), "{phase}");
    };

    // The next update of the same bar crosses the limit with the guard still set.
    bars[1] = bar((hour, 100.0, 100.0, 98.0, 98.0, 2.0));
    instance.update(&bars, &[], tf);
    assert_eq!(instance.out.plots[0][1], 1.0, "the varip guard survives the update");
    assert_filled(pine(instance.latest_state()), "second update of the same bar");

    bars[1] = bar((hour, 100.0, 101.0, 98.0, 100.0, 3.0));
    bars.push(bar((2 * hour, 100.0, 100.0, 100.0, 100.0, 1.0)));
    instance.update(&bars, &[], tf);
    assert_filled(pine(instance.state()), "confirmed bar");
}

/// An order waiting from a closed bar fills once on the live bar, at the
/// same price and bar as when that bar is later run as history.
#[test]
fn a_live_bar_fills_like_history() {
    for coof in [false, true] {
        let source = r#"//@version=6
strategy("Live like history", overlay=true, calc_on_order_fills=COOF)
if bar_index == 2
    strategy.entry("L", strategy.long, qty=1, limit=96)
if strategy.position_size > 0
    strategy.exit("X", "L", limit=104, stop=90)
"#
        .replace("COOF", if coof { "true" } else { "false" });
        let script = compile(&source, "live_like_history.pine", Env::default()).unwrap();
        let tf = Timeframe::new(1, Unit::Hour);
        let h = 3_600_000;
        let mut bars: Vec<Bar> = (0..3).map(|i| bar((i * h, 100.0, 100.5, 99.5, 100.0, 1.0))).collect();
        let mut live = Instance::with_factory(script.meta(), &Inputs::default(), script.factory());
        live.recompute(&bars, &[], tf);
        // The live bar: up to 101, down through the limit to 95, close 97.
        let updates = [
            (100.0, 100.0, 100.0, 100.0),
            (100.0, 101.0, 100.0, 100.5),
            (100.0, 101.0, 98.0, 98.5),
            (100.0, 101.0, 95.0, 96.0),
            (100.0, 101.0, 95.0, 97.0),
        ];
        bars.push(bar((3 * h, 100.0, 100.0, 100.0, 100.0, 1.0)));
        for (o, hi, lo, c) in updates {
            *bars.last_mut().unwrap() = bar((3 * h, o, hi, lo, c, 1.0));
            live.update(&bars, &[], tf);
        }
        bars.push(bar((4 * h, 97.0, 97.0, 97.0, 97.0, 1.0)));
        live.update(&bars, &[], tf);

        let mut history = Instance::with_factory(script.meta(), &Inputs::default(), script.factory());
        history.recompute(&bars, &[], tf);
        let fills = |i: &Instance| {
            pine(i.state())
                .broker()
                .unwrap()
                .fills
                .iter()
                .map(|f| (f.id.clone(), f.bar, f.price))
                .collect::<Vec<_>>()
        };
        assert_eq!(fills(&live), [("L".to_string(), 3, 96.0)], "calc_on_order_fills={coof}");
        assert_eq!(fills(&live), fills(&history), "calc_on_order_fills={coof}");
    }
}

/// A strategy that calculates only at the close doesn't run on a forming
/// bar: no plots there (not the last bar's again), no alerts, no orders.
/// Confirming the bar runs it once, and the next bar keeps that run.
#[test]
fn a_close_only_strategy_waits_for_the_close() {
    for fills in [false, true] {
        let source = format!(
            r#"//@version=6
strategy("Close only", calc_on_every_tick=false, calc_on_order_fills={fills})
varip int runs = 0
if barstate.isrealtime
    runs += 1
    alert("ran", alert.freq_all)
    strategy.entry("L", strategy.long, qty=1)
plot(close)
plotshape(bar_index == 1)
plot(runs)
"#
        );
        let script = compile(&source, "close_only.pine", Env::default()).unwrap();
        let mut instance = Instance::with_factory(script.meta(), &Inputs::default(), script.factory());
        let tf = Timeframe::new(1, Unit::Minute);
        let mut bars: Vec<Bar> = (0..3)
            .map(|i| bar((i * 60_000, 100.0, 101.0, 99.0, 100.0 + i as f64, 1.0)))
            .collect();
        instance.recompute(&bars, &[], tf);
        for tick in [102.5, 103.0] {
            bars[2].close = tick;
            instance.update(&bars, &[], tf);
            let study = pine(instance.latest_state());
            assert!(study.alerts().is_empty(), "fills={fills}");
            assert!(study.broker().unwrap().pending.is_empty(), "fills={fills}");
            let last: Vec<f64> = instance.out.plots.iter().map(|p| p[2]).collect();
            assert!(last.iter().all(|v| v.is_nan()), "fills={fills}: {last:?}");
            assert_eq!(instance.out.plots[1][1], 1.0, "the closed bar keeps its shape");
        }

        instance.update_with_last(&bars, &[], tf, false);
        let study = pine(instance.latest_state());
        assert_eq!(study.alerts().len(), 1, "fills={fills}");
        assert_eq!(study.broker().unwrap().pending.len(), 1, "fills={fills}");
        assert_eq!(instance.out.plots[0][2], 103.0);
        assert_eq!(instance.out.plots[2][2], 1.0, "fills={fills}: runs once at the close");

        bars.push(bar((180_000, 103.0, 103.0, 103.0, 103.0, 1.0)));
        instance.update(&bars, &[], tf);
        assert_eq!(
            instance.out.plots[2][2], 1.0,
            "fills={fills}: the closed bar doesn't run again"
        );
        let broker = pine(instance.latest_state()).broker().unwrap();
        assert_eq!(broker.fills.len(), 1, "fills={fills}: its order fills on the next bar");
    }
}
