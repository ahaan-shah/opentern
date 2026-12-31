//! Replays at one moment (issue #184): several charts in step, nothing from
//! the future on any of them, and another interval in the middle of one.

use super::*;
use crate::drive::Driver;
use crate::multi::Grid;
use opentern_data::resample::{Day, resample_on};

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;

fn tf(s: &str) -> Timeframe {
    Timeframe::parse(s).unwrap()
}

fn ms(s: &str) -> i64 {
    s.parse::<jiff::Timestamp>().unwrap().as_millisecond()
}

/// One-minute bars at `times`, each its own.
fn minutes(times: impl Iterator<Item = i64>) -> Vec<Bar> {
    times
        .enumerate()
        .map(|(i, time)| {
            let c = 100.0 + (i as f64 * 0.017).sin() * 9.0 + (i as f64 * 0.31).sin();
            Bar {
                time,
                open: c - 0.2,
                high: c + 0.4 + (i % 7) as f64 * 0.1,
                low: c - 0.5 - (i % 5) as f64 * 0.1,
                close: c,
                quote_volume: None,
                volume: 1.0 + (i % 3) as f64,
            }
        })
        .collect()
}

/// A coin's minutes from 1 March 2026, `days` of them.
fn coin(days: i64) -> Vec<Bar> {
    let t0 = ms("2026-03-01T00:00:00Z");
    minutes((0..days * 1440).map(move |i| t0 + i * MIN))
}

/// A US stock's minutes, 9:30 to 16:00 New York, 2 to 6 March 2026.
fn stock() -> Vec<Bar> {
    let open = ms("2026-03-02T14:30:00Z");
    minutes((0..5).flat_map(move |d| (0..390).map(move |i| open + d * 24 * HOUR + i * MIN)))
}

fn longer(one: &[Bar], of: &str) -> Vec<Bar> {
    resample_on(one, tf(of), &TimeZone::UTC, Day::Midnight)
}

fn stock_longer(one: &[Bar], of: &str) -> Vec<Bar> {
    let ny = TimeZone::get("America/New_York").unwrap();
    resample_on(one, tf(of), &ny, Day::FirstBar)
}

/// Chart `i` on these bars, out of the demo's reach.
fn give(d: &mut Driver, i: usize, id: &str, interval: &str, bars: Vec<Bar>) {
    d.app.with_slot(i, |a| {
        let c = &mut a.chart;
        c.reset_series(Symbol::bare(id), tf(interval));
        c.background = false;
        came(c, 900 + i as u64, bars, true);
    });
}

fn came(c: &mut Chart, chart: u64, bars: Vec<Bar>, complete: bool) {
    (c.id, c.status) = (chart, Status::Live);
    c.apply(Event::Bars { chart, bars, complete });
}

fn two(name: &str, a: (&str, &str, Vec<Bar>), b: (&str, &str, Vec<Bar>)) -> Driver {
    let mut d = Driver::new(name);
    d.app.set_grid(Grid::TwoCols);
    d.app.multi.sync.time = false;
    d.frame(vec![]);
    d.app.activate(0);
    give(&mut d, 0, a.0, a.1, a.2);
    give(&mut d, 1, b.0, b.1, b.2);
    d.frame(vec![]);
    d
}

fn look<R>(d: &mut Driver, i: usize, f: impl FnOnce(&mut Chart) -> R) -> R {
    d.app.with_slot(i, |a| f(&mut a.chart)).unwrap()
}

/// What had traded from `from` to `to`, as one bar.
fn sum(one: &[Bar], from: i64, to: i64) -> Bar {
    one.iter()
        .filter(|b| b.time >= from && b.time < to)
        .copied()
        .reduce(|a, b| opentern_data::resample::merge(&a, &b))
        .unwrap()
}

fn alike(a: &Bar, b: &Bar) {
    assert_eq!((a.time, a.open, a.close), (b.time, b.open, b.close));
    assert_eq!((a.high, a.low), (b.high, b.low));
    assert!((a.volume - b.volume).abs() < 1e-6);
}

/// 5m beside 1h: the hour grows with each step and is only finished with
/// its last five minutes, forwards and back.
#[test]
fn a_longer_chart_grows_with_the_shorter() {
    let one = coin(4);
    let (id, hours) = ("BINANCE:BTCUSDT", longer(&one, "1h"));
    let mut d = two(
        "replay-grows",
        (id, "5m", longer(&one, "5m")),
        (id, "1h", hours.clone()),
    );
    look(&mut d, 1, |c| {
        let rsi = opentern_series::builtins::by_id("rsi").unwrap();
        c.add_study(rsi, &rsi.default_inputs(), StudyLook::defaults(rsi), None);
    });
    d.app.chart.replay_from(400);
    let t0 = one[0].time;
    let check = |d: &mut Driver, now: i64| {
        d.frame(vec![]);
        assert_eq!(d.app.chart.replay_now(), Some(now));
        look(d, 1, |c| {
            assert_eq!(c.replay_now(), Some(now));
            let last = *c.bars.last().unwrap();
            let whole = ((now - t0) / HOUR) as usize;
            let part = (now - t0) % HOUR;
            assert_eq!(c.bars.len(), whole + usize::from(part > 0));
            alike(&last, &sum(&one, last.time, now));
            assert_eq!(c.last_forming(), part > 0);
            assert_eq!(c.bars[..whole], hours[..whole]);
            // Stepped studies hold what a whole run gives.
            let got = c.studies[0].inst.out.plots[0].clone();
            c.rebuild();
            let want = &c.studies[0].inst.out.plots[0];
            for (i, (a, b)) in got.iter().zip(want).enumerate() {
                assert!((a.is_nan() && b.is_nan()) || (a - b).abs() < 1e-9, "bar {i}");
            }
        });
    };
    let now = t0 + 401 * 5 * MIN;
    check(&mut d, now);
    for k in 1..=30 {
        assert!(d.app.chart.replay_step());
        check(&mut d, now + k * 5 * MIN);
    }
    for k in (10..30).rev() {
        assert!(d.app.chart.replay_back());
        check(&mut d, now + k * 5 * MIN);
    }
    // Close acts on both.
    d.app.chart.exit_replay();
    d.frame(vec![]);
    assert_eq!(look(&mut d, 1, |c| (c.replay.is_none(), c.bars.len())), (true, 96));
}

/// 1h beside 5m: twelve candles a step. Playing, its speed and choosing a
/// bar go along; the controls are only on the chart that's worked with.
#[test]
fn a_shorter_chart_moves_as_many_candles() {
    let one = coin(4);
    let id = "BINANCE:BTCUSDT";
    let mut d = two(
        "replay-twelve",
        (id, "1h", longer(&one, "1h")),
        (id, "5m", longer(&one, "5m")),
    );
    d.app.chart.toggle_replay();
    d.frame(vec![]);
    assert!(look(&mut d, 1, |c| c.replay.as_ref().is_some_and(|r| r.selecting)));
    assert_eq!(look(&mut d, 1, |c| c.replay_ui.hidden), true);
    d.app.chart.replay_from(39);
    d.frame(vec![]);
    assert_eq!(look(&mut d, 1, |c| (c.bars.len(), c.replay_half())), (480, None));
    d.app.chart.replay_step();
    d.frame(vec![]);
    assert_eq!(look(&mut d, 1, |c| c.bars.len()), 492);
    // The other one leads once it's stepped: an hour half done here.
    d.app.activate(1);
    d.app.chart.replay_step();
    d.frame(vec![]);
    assert_eq!(d.app.chart.bars.len(), 493);
    let h = look(&mut d, 0, |c| c.replay_half()).unwrap();
    alike(&h, &sum(&one, h.time, h.time + 5 * MIN));
    assert_eq!(
        (d.app.chart.replay_ui.hidden, look(&mut d, 0, |c| c.replay_ui.hidden)),
        (false, true)
    );
    // Playing moves them together too.
    d.app.chart.replay.as_mut().unwrap().speed = 5;
    d.app.chart.replay_play();
    d.wait(|a| a.chart.bars.len() > 500);
    d.app.chart.replay_play();
    d.frame(vec![]);
    assert!(!look(&mut d, 0, |c| c.replay.as_ref().unwrap().playing));
    assert_eq!(look(&mut d, 0, |c| c.replay_now()), d.app.chart.replay_now());
}

/// Off, each chart is on its own, as it was; on again, they come to the
/// one the button was pressed on.
#[test]
fn on_its_own_with_the_button_off() {
    let one = coin(4);
    let id = "BINANCE:BTCUSDT";
    let mut d = two(
        "replay-solo",
        (id, "5m", longer(&one, "5m")),
        (id, "1h", longer(&one, "1h")),
    );
    d.app.chart.replay_from(100);
    d.frame(vec![]);
    assert!(look(&mut d, 1, |c| c.replaying()), "together by default");
    d.app.chart.replay_ui.pressed = true;
    d.frame(vec![]);
    assert!(!d.app.replay_sync);
    assert_eq!(d.app.store.value("replay_sync").as_deref(), Some("off"));
    let was = look(&mut d, 1, |c| c.replay_now());
    d.app.chart.replay_step();
    d.frame(vec![]);
    assert_eq!(look(&mut d, 1, |c| c.replay_now()), was);
    assert_eq!(look(&mut d, 1, |c| c.replay_ui.hidden), false);
    d.app.chart.exit_replay();
    d.frame(vec![]);
    assert!(look(&mut d, 1, |c| c.replaying()) && !d.app.chart.replaying());
    d.app.chart.toggle_replay();
    d.frame(vec![]);
    d.app.chart.replay_from(200);
    d.app.chart.replay_ui.pressed = true;
    d.frame(vec![]);
    let now = d.app.chart.replay_now();
    assert!(now.is_some());
    assert_eq!(look(&mut d, 1, |c| c.replay_now()), now);
}

/// Another symbol on one chart ends its replay; the others carry on.
#[test]
fn another_symbol_ends_it_there() {
    let one = coin(4);
    let id = "BINANCE:BTCUSDT";
    let mut d = two(
        "replay-symbol",
        (id, "5m", longer(&one, "5m")),
        (id, "1h", longer(&one, "1h")),
    );
    d.app.chart.replay_from(100);
    d.frame(vec![]);
    give(&mut d, 0, "BINANCE:ETHUSDT", "5m", longer(&one, "5m"));
    d.frame(vec![]);
    d.frame(vec![]);
    assert!(d.app.chart.replay.is_none());
    assert_eq!(d.app.chart.bars.len(), 4 * 288);
    assert_eq!(
        look(&mut d, 1, |c| (c.replaying(), c.replay_ui.hidden)),
        (true, false),
        "its controls are there now"
    );
    look(&mut d, 1, |c| c.replay_step());
    d.frame(vec![]);
    assert!(d.app.chart.replay.is_none(), "it stays out");
    // The Replay button brings it back in.
    d.app.chart.toggle_replay();
    d.frame(vec![]);
    let now = look(&mut d, 1, |c| c.replay_now());
    assert!(now.is_some());
    assert_eq!(d.app.chart.replay_now(), now);
}

/// A US stock beside a coin: its day is under way from 9:30 to 16:00 New
/// York, and a night goes by in one step.
#[test]
fn a_stock_beside_a_coin() {
    let (one, share) = (coin(7), stock());
    let mut d = two(
        "replay-stock",
        ("BINANCE:BTCUSDT", "1h", longer(&one, "1h")),
        ("NASDAQ:AAPL", "5m", stock_longer(&share, "5m")),
    );
    let at = |t: &str| ms(&format!("2026-03-{t}:00Z"));
    // Tuesday 15:00 UTC: half an hour into New York's session.
    let i = d.app.chart.bars.iter().position(|b| b.time == at("03T14:00")).unwrap();
    d.app.chart.replay_from(i);
    d.frame(vec![]);
    assert_eq!(look(&mut d, 1, |c| c.bars.len()), 78 + 6);
    // Its last five minutes, then the next day's first.
    d.app.activate(1);
    while d.app.chart.bars.len() < 156 {
        d.app.chart.replay_step();
    }
    d.frame(vec![]);
    assert_eq!(d.app.chart.replay_now(), Some(at("03T21:00")));
    d.app.chart.replay_step();
    d.frame(vec![]);
    assert_eq!(d.app.chart.replay_now(), Some(at("04T14:35")));
    let last = look(&mut d, 0, |c| c.bars.last().copied()).unwrap();
    // (No shorter bars of the coin: its hour is left out, not shown early.)
    assert_eq!(last.time, at("04T13:00"));
    // The stock's own day, from its 5m.
    let now = at("04T14:35");
    let days = longer(&share, "1D");
    let mut c = Chart::new(7, Symbol::bare("NASDAQ:AAPL"), tf("1D"));
    came(&mut c, 7, days.clone(), true);
    c.replay_from(0);
    let five = stock_longer(&share, "5m");
    let source = replay_parts::Source {
        symbol: "NASDAQ:AAPL",
        tf: tf("5m"),
        ext: false,
        bars: &five,
        to: i64::MAX,
    };
    let (half, _) = c.replay_half_at(now, &[source]);
    let want = sum(&share, at("04T14:30"), now);
    alike(
        &half.unwrap(),
        &Bar {
            time: days[2].time,
            ..want
        },
    );
    // Before the bell there's no day yet.
    assert_eq!(c.replay_half_at(at("04T12:00"), &[source]), (None, None));
    assert_eq!(c.replay_half_at(at("04T21:00"), &[source]), (None, None));
}

/// Another interval keeps the moment and the speed; its candle is built from
/// shorter bars, fetched when no chart has them.
#[test]
fn another_interval_keeps_the_moment() {
    let one = coin(4);
    let mut c = Chart::new(1, Symbol::bare("BINANCE:BTCUSDT"), tf("5m"));
    came(&mut c, 1, longer(&one, "5m"), true);
    c.replay_from(400);
    c.replay.as_mut().unwrap().speed = 4;
    c.replay_play();
    let now = c.replay_now().unwrap();
    c.reset_series(c.symbol.clone(), tf("1h"));
    assert!(c.replaying() && c.bars.is_empty());
    came(&mut c, 1, longer(&one, "1h"), true);
    let r = c.replay.as_ref().unwrap();
    assert_eq!((r.now, r.speed, r.playing), (Some(now), 4, true));
    assert_eq!(c.bars.len(), 33, "the hour under way isn't there finished");
    let (half, want) = c.replay_half_at(now, &c.replay_sources());
    let want = want.unwrap();
    assert_eq!((half, want.tf, want.from), (None, tf("5m"), one[33 * 60].time));
    let parts = &mut c.replay.as_mut().unwrap().parts;
    parts.ask(1, want);
    parts.came(Ok(longer(&one, "5m")
        .into_iter()
        .filter(|b| b.time > want.from - HOUR && b.time < want.to)
        .collect()));
    let (half, want) = c.replay_half_at(now, &c.replay_sources());
    assert_eq!(want, None);
    alike(&half.unwrap(), &sum(&one, one[33 * 60].time, now));
    c.replay_move(now, half);
    assert_eq!(c.bars.len(), 34);
    // A step finishes that hour.
    assert!(c.replay_step());
    assert_eq!(c.bars[33], longer(&one, "1h")[33]);
    // Down to minutes: all there.
    let now = c.replay_now().unwrap();
    c.reset_series(c.symbol.clone(), tf("1m"));
    came(&mut c, 1, one.clone(), true);
    assert_eq!(c.bars.last().unwrap().time, now - MIN);
    // Another symbol is another story.
    c.reset_series(Symbol::bare("BINANCE:ETHUSDT"), tf("1m"));
    assert!(c.replay.is_none());
}

/// Shorter bars that start inside the candle, or don't come, leave it out;
/// the next interval is asked for.
#[test]
fn missing_shorter_bars_leave_the_candle_out() {
    let one = coin(4);
    let mut c = Chart::new(1, Symbol::bare("BINANCE:BTCUSDT"), tf("5m"));
    came(&mut c, 1, longer(&one, "5m"), true);
    c.replay_from(400);
    let now = c.replay_now().unwrap();
    c.reset_series(c.symbol.clone(), tf("1h"));
    came(&mut c, 1, longer(&one, "1h"), true);
    let mut asked = Vec::new();
    for k in 0..20 {
        let (half, want) = c.replay_half_at(now, &c.replay_sources());
        assert_eq!(half, None);
        let Some(want) = want else { break };
        asked.push(want.tf.label());
        let parts = &mut c.replay.as_mut().unwrap().parts;
        parts.ask(k, want);
        parts.came(match k {
            0 => Ok(longer(&one, "5m").into_iter().filter(|b| b.time > want.from).collect()),
            _ => Err("away".into()),
        });
    }
    assert_eq!(asked[..2], ["5m", "1m"]);
    asked.sort();
    asked.dedup();
    assert_eq!(asked.len(), 8, "each once: {asked:?}");
}

/// History that doesn't go back to the moment: older bars are loaded, and
/// it's said when there are none.
#[test]
fn a_moment_before_the_history() {
    let one = coin(4);
    let mut c = Chart::new(1, Symbol::bare("BINANCE:BTCUSDT"), tf("1h"));
    came(&mut c, 1, longer(&one, "1h"), true);
    c.replay_from(10);
    let now = c.replay_now().unwrap();
    c.reset_series(c.symbol.clone(), tf("5m"));
    let five = longer(&one, "5m");
    came(&mut c, 1, five[500..].to_vec(), false);
    assert!(c.bars.is_empty());
    assert_eq!(c.going_step(), goto::Step::More);
    came(&mut c, 1, five.clone(), true);
    assert_eq!(c.bars.len(), 132);
    assert_eq!(c.replay_now(), Some(now));

    // Nothing older: it starts with the oldest bar, and says so.
    let mut d = Driver::new("replay-short");
    give(&mut d, 0, "BINANCE:BTCUSDT", "1h", longer(&one, "1h"));
    d.app.chart.replay_from(10);
    d.frame(vec![]);
    let c = &mut d.app.chart;
    c.reset_series(c.symbol.clone(), tf("5m"));
    came(c, 900, five[500..].to_vec(), false);
    c.complete = true;
    c.replay_ui.sync = None;
    let step = c.going_step();
    assert!(matches!(step, goto::Step::Short(_)), "{step:?}");
    d.frame(vec![]);
    assert_eq!(d.app.chart.bars.len(), 1);
    assert!(d.app.chart.replaying());
}

/// A compared symbol shows no further than the moment.
#[test]
fn compares_stop_at_the_moment() {
    let one = coin(4);
    let mut c = Chart::new(1, Symbol::bare("BINANCE:BTCUSDT"), tf("1h"));
    came(&mut c, 1, longer(&one, "1h"), true);
    let k = c.add_compare(Symbol::bare("BINANCE:ETHUSDT"), CompareMode::Percent);
    c.compares[k].session = 5;
    c.replay_from(10);
    c.apply_compare(Event::Bars {
        chart: 5,
        bars: longer(&one, "1h"),
        complete: true,
    });
    assert_eq!(c.compares[k].shown().len(), 11);
    c.replay_step();
    assert_eq!(c.compares[k].shown().len(), 12);
    c.exit_replay();
    assert_eq!(c.compares[k].shown().len(), 96);
}

/// The whole way in the app: another interval opens, its bars load, and
/// the shorter ones for its candle are fetched.
#[test]
fn another_interval_fetches_what_it_needs() {
    let mut d = Driver::new("replay-fetches");
    d.app.set_interval(tf("5m"));
    d.wait(|a| a.chart.bars.len() > 300);
    let n = d.app.chart.bars.len();
    // Not on the hour.
    let i = (n - 60..n)
        .find(|&i| d.app.chart.bars[i].time % HOUR == 20 * MIN)
        .unwrap();
    let now = d.app.chart.bars[i].time + 5 * MIN;
    d.app.chart.replay_from(i);
    d.app.set_interval(tf("1h"));
    d.wait(|a| a.chart.replay_half().is_some());
    let c = &d.app.chart;
    assert_eq!((c.replay_now(), c.tf), (Some(now), tf("1h")));
    let last = c.bars.last().unwrap();
    assert_eq!(last.time, now - 25 * MIN);
    assert!(c.bars[c.bars.len() - 2].time < last.time);
}

/// Four charts of 20,000 bars with studies, a step at a time.
/// `cargo test -p opentern -- --ignored four_charts_step --nocapture`
#[test]
#[ignore]
fn four_charts_step_quickly() {
    let one = coin(70);
    let id = "BINANCE:BTCUSDT";
    let mut d = Driver::new("replay-four");
    d.app.set_grid(Grid::Four);
    d.frame(vec![]);
    d.app.activate(0);
    for (i, t) in ["5m", "15m", "1h", "4h"].into_iter().enumerate() {
        give(&mut d, i, id, t, longer(&one, t));
        look(&mut d, i, |c| {
            for s in ["rsi", "ema"] {
                let s = opentern_series::builtins::by_id(s).unwrap();
                c.add_study(s, &s.default_inputs(), StudyLook::defaults(s), None);
            }
        });
    }
    d.app.chart.replay_from(15_000);
    d.frame(vec![]);
    let time = |d: &mut Driver, step: bool| {
        let t = std::time::Instant::now();
        for _ in 0..200 {
            if step {
                d.app.chart.replay_step();
            }
            d.frame(vec![]);
        }
        t.elapsed() / 200
    };
    println!(
        "a frame {:?}, with a step {:?}",
        time(&mut d, false),
        time(&mut d, true)
    );
}

/// On real data: a coin and a stock, each on two intervals, in step, and
/// another interval in the middle of it.
#[test]
#[ignore = "real services"]
fn real_charts_stay_in_step() {
    let mut d = Driver::live("replay-live");
    d.app.set_grid(Grid::Four);
    d.frame(vec![]);
    let charts = [
        ("BINANCE:BTCUSDT", "5m"),
        ("BINANCE:BTCUSDT", "4h"),
        ("NASDAQ:AAPL", "15m"),
        ("NASDAQ:AAPL", "1D"),
    ];
    for (i, (id, interval)) in charts.into_iter().enumerate() {
        d.app.with_slot(i, |a| {
            let mut s = Symbol::bare(id);
            if id.starts_with("NASDAQ") {
                s.timezone = "America/New_York".into();
            }
            a.open_symbol(s);
            a.set_interval(tf(interval));
        });
    }
    let all = |d: &mut Driver, ready: fn(&Chart) -> bool| {
        let t = std::time::Instant::now();
        while !(0..4).all(|i| look(d, i, |c| ready(c))) {
            assert!(t.elapsed().as_secs() < 60, "waited for a chart");
            d.frame(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    all(&mut d, |c| c.raw.len() > 200);
    d.app.activate(0);
    // Within a session, some days back.
    let at = look(&mut d, 2, |c| {
        let n = c.raw.len();
        (n - 200..n)
            .rev()
            .map(|i| c.raw[i].time)
            .find(|t| t.rem_euclid(24 * HOUR) == 16 * HOUR && *t < c.raw[n - 60].time)
            .unwrap()
    });
    look(&mut d, 0, |c| c.replay_to(at));
    let last = |d: &mut Driver, i: usize| look(d, i, |c| (c.replay_half(), c.raw.last().copied()));
    all(&mut d, Chart::replaying);
    let see = |d: &mut Driver, what: &str| {
        for _ in 0..400 {
            d.frame(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        for i in 0..4 {
            let now = look(d, i, |c| c.replay_now()).unwrap();
            let (half, raw) = last(d, i);
            let name = look(d, i, |c| format!("{} {}", c.symbol.id, c.tf.label()));
            println!(
                "{what}: {name} at {}, half {half:?}, last {raw:?}",
                jiff::Timestamp::from_millisecond(now).unwrap()
            );
        }
        let now: Vec<_> = (0..4).map(|i| look(d, i, |c| c.replay_now())).collect();
        assert!(now.iter().all(|n| *n == now[0] && n.is_some()), "{now:?}");
        let close = |d: &mut Driver, i| last(d, i).1.unwrap().close;
        assert_eq!(close(d, 0), close(d, 1), "{what}: the coin");
        assert!((close(d, 2) / close(d, 3) - 1.0).abs() < 1e-3, "{what}: the stock");
    };
    see(&mut d, "started");
    for _ in 0..7 {
        look(&mut d, 0, |c| c.replay_step());
        d.frame(vec![]);
    }
    see(&mut d, "7 steps on");
    // Another interval keeps the moment.
    let was = look(&mut d, 0, |c| c.replay_now());
    d.app.set_interval(tf("1h"));
    d.wait(|a| a.chart.replaying() && !a.chart.raw.is_empty());
    see(&mut d, "on 1h");
    assert_eq!(look(&mut d, 0, |c| c.replay_now()), was);
    assert_eq!(d.app.panics, 0);
}
