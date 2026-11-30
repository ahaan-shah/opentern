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
    }
}

fn pine(state: Option<&dyn Any>) -> &PineStudy {
    let study = state.unwrap().downcast_ref::<PineStudy>().unwrap();
    assert!(study.error().is_none(), "{:?}", study.error());
    study
}

#[test]
fn realtime_pending_limit_survives_to_the_confirmed_bar() {
    let source = r#"//@version=6
strategy("PCE Pending Across Updates", overlay=true, calc_on_every_tick=true, calc_on_order_fills=true, process_orders_on_close=false)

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
"#;
    let script = compile(source, "pending_across_updates.pine", Env::default()).unwrap();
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
