use super::*;
use crate::drive::Driver;
use crate::screener::{Filter, Op};
use crate::watchlists::Item;

fn ms(s: &str) -> i64 {
    s.parse::<jiff::Timestamp>().unwrap().as_millisecond()
}

fn bar(time: i64, close: f64, volume: f64) -> Bar {
    Bar {
        time,
        open: close,
        high: close,
        low: close,
        close,
        volume,
        quote_volume: None,
    }
}

fn tf(s: &str) -> Timeframe {
    Timeframe::parse(s).unwrap()
}

/// A row whose bars came at `at`.
fn row(id: &str, bars: Vec<Bar>, at: i64) -> Row {
    let mut r = Row::new(Symbol::bare(id), false);
    assert!(r.take_bars(bars, true, at + 2_000));
    assert_eq!((r.fetched_at, r.stamp), (at, 1));
    r.done = true;
    r
}

fn newest(r: &Row) -> Bar {
    *r.bars.as_ref().unwrap().last().unwrap()
}

/// Two days of a US stock, its bars from 15:00 UTC on Thursday 17 Dec 2026
/// (the session runs from 14:30 to 21:00).
fn stock() -> Row {
    let days = [("2026-12-16T00:00:00Z", 100.0), ("2026-12-17T00:00:00Z", 101.0)];
    let bars = days.map(|(d, c)| bar(ms(d), c, 1e6)).to_vec();
    row("NASDAQ:AAPL", bars, ms("2026-12-17T15:00:00Z"))
}

#[test]
fn a_live_price_moves_the_bar_that_is_open() {
    let mut r = stock();
    let now = ms("2026-12-17T15:10:00Z");
    // One from before the bars came isn't news.
    assert!(!r.take_price(tf("1D"), 50.0, 100.0, r.fetched_at, now));
    assert!(r.take_price(tf("1D"), 104.0, 100.0, now, now));
    assert!(r.take_price(tf("1D"), 99.0, 100.0, now, now));
    assert!(!r.take_price(tf("1D"), 99.0, 100.0, now, now), "nothing new");
    assert!(!r.take_price(tf("1D"), f64::NAN, 100.0, now, now));
    assert!(!r.take_price(tf("1D"), 0.0, 100.0, now, now));
    let b = newest(&r);
    assert_eq!(
        (b.open, b.high, b.low, b.close, b.volume),
        (101.0, 104.0, 99.0, 99.0, 1e6)
    );
    assert_eq!((r.stamp, r.bars.as_ref().unwrap().len()), (3, 2));
}

#[test]
fn a_new_session_begins_a_bar_only_on_a_final_close() {
    let friday = ms("2026-12-18T14:31:00Z");
    // Bars from the middle of Thursday: its close isn't known.
    let mut r = stock();
    assert!(!r.take_price(tf("1D"), 105.0, 101.0, friday, friday));
    assert!(r.due && r.bars.as_ref().unwrap().len() == 2);

    // From after it closed.
    let mut r = stock();
    r.fetched_at = ms("2026-12-17T21:05:00Z");
    // A price from before the open isn't the session's.
    assert!(!r.take_price(tf("1D"), 105.0, 101.0, ms("2026-12-18T14:29:00Z"), friday));
    // Nor is yesterday's close, sent again.
    assert!(!r.take_price(tf("1D"), 101.0, 101.0, friday, friday));
    assert!(r.take_price(tf("1D"), 105.0, 101.0, friday, friday));
    let b = newest(&r);
    assert_eq!((b.time, b.open, b.volume), (ms("2026-12-18T00:00:00Z"), 105.0, 0.0));
    assert!(r.begun && r.due, "its volume is still to come");

    // Friday's bars again on Tuesday: Monday is missing.
    r.fetched_at = ms("2026-12-18T21:05:00Z");
    let tuesday = ms("2026-12-22T15:00:00Z");
    assert!(!r.take_price(tf("1D"), 106.0, 105.0, tuesday, tuesday));
    assert_eq!(newest(&r).time, ms("2026-12-18T00:00:00Z"));
    // On Monday, over the weekend, none is.
    let monday = ms("2026-12-21T15:00:00Z");
    assert!(r.take_price(tf("1D"), 106.0, 105.0, monday, monday));
    assert_eq!(newest(&r).time, ms("2026-12-21T00:00:00Z"));
}

#[test]
fn coins_go_from_bar_to_bar_while_followed() {
    let start = ms("2026-12-20T10:00:00Z");
    let hour = 3_600_000;
    let bars = vec![bar(start - hour, 10.0, 5.0), bar(start, 11.0, 5.0)];
    let mut r = row("BINANCE:BTCUSDT", bars.clone(), start + 60_000);
    // Followed to its last minute, the next begins by itself.
    let late = start + hour - 5_000;
    assert!(r.take_price(tf("1h"), 12.0, 10.0, late, late));
    let next = start + hour + 1_000;
    assert!(r.take_price(tf("1h"), 13.0, 10.0, next, next));
    let b = r.bars.clone().unwrap();
    assert_eq!(
        (b.len(), b[1].close, b[2].time, b[2].open),
        (3, 12.0, start + hour, 13.0)
    );

    // Not followed to the end: its bars are needed.
    let mut r = row("BINANCE:BTCUSDT", bars.clone(), start + 60_000);
    assert!(!r.take_price(tf("1h"), 13.0, 10.0, next, next));
    assert!(r.due);
    // Nor over a whole bar that was missed.
    let mut r = row("BINANCE:BTCUSDT", bars, start + 60_000);
    r.seen_at = start + hour;
    let later = start + 2 * hour + 1_000;
    assert!(!r.take_price(tf("1h"), 13.0, 10.0, later, later));
    assert!(r.due && r.bars.as_ref().unwrap().len() == 2);
}

/// A future's prices come 10 minutes late: each is on the candle it traded
/// in, which ends, and the next begins, that much after the clock's.
#[test]
fn a_late_price_stays_on_its_own_bar() {
    let ten = ms("2026-12-17T15:00:00Z");
    let hour = 3_600_000;
    let bars = |t: i64| vec![bar(t - hour, 10.0, 5.0), bar(t, 11.0, 5.0)];
    let late_row = |bars: Vec<Bar>, at: i64| {
        let mut r = row("CME_MINI:ES1!", bars, at);
        r.late = 600_000;
        r
    };
    let mut r = late_row(bars(ten), ten + 40 * 60_000);
    let min = |m: i64| ten + m * 60_000;
    assert!(r.take_price(tf("1h"), 12.0, 10.0, min(61), min(61)));
    assert_eq!((newest(&r).time, newest(&r).close), (ten, 12.0), "traded at 10:51");
    assert!(r.take_price(tf("1h"), 12.5, 10.0, min(69), min(69)));
    assert!(r.take_price(tf("1h"), 13.0, 10.0, min(70), min(70)));
    let b = r.bars.clone().unwrap();
    assert_eq!((b.len(), b[1].close, b[2].time, b[2].open), (3, 12.5, ten + hour, 13.0));

    // Bars from a minute after the end lack its last ten.
    let mut r = late_row(bars(ten), min(61));
    assert!(!r.take_price(tf("1h"), 13.0, 10.0, min(71), min(71)));
    assert!(r.due);

    // Shut at 17:00 New York (22:00 UTC): prices come for ten minutes more,
    // then its final bars are asked for, once. It's back at 18:10.
    let last = ms("2026-12-17T21:00:00Z");
    let min = |m: i64| last + m * 60_000;
    let mut r = late_row(bars(last), min(55));
    assert_eq!([65, 71, 125, 131].map(|m| r.trades(min(m))), [true, false, false, true]);
    assert!(r.need(false, min(71)) > 0);
    r.fetched_at = min(62);
    assert!(r.need(false, min(75)) > 0, "eight minutes short");
    r.fetched_at = min(71);
    assert_eq!(r.need(false, min(75)), 0);
}

/// Looked at again after the hour is over, a price is still from before.
#[test]
fn a_price_from_before_the_end_begins_no_bar() {
    let ten = ms("2026-12-17T15:00:00Z");
    let min = |m: i64| ten + m * 60_000;
    for (id, late) in [
        ("CME_MINI:ES1!", 10),
        ("BMFBOVESPA:PETR4", 15),
        ("OANDA:EURUSD", 0),
        ("BINANCE:BTCUSDT", 0),
    ] {
        let bars = vec![bar(min(-60), 10.0, 5.0), bar(ten, 11.0, 5.0)];
        let mut r = row(id, bars, min(50 + late));
        r.late = late * 60_000;
        let (at, seen) = (min(60 + late) - 1_000, min(60 + late) + 1_000);
        assert!(r.take_price(tf("1h"), 12.0, 10.0, at, seen), "{id}");
        let b = r.bars.clone().unwrap();
        assert_eq!((b.len(), b[1].time, b[1].close), (2, ten, 12.0), "{id}");
        // The next one is the new hour's.
        assert!(r.take_price(tf("1h"), 13.0, 10.0, seen, seen), "{id}");
        assert_eq!((newest(&r).time, newest(&r).open), (min(60), 13.0), "{id}");
    }
}

/// Yahoo's futures stood still for an hour on 31 Dec 2026, their last price
/// sent again and again: no flat candles, and its bars are taken once
/// they're back. Nor any while the connection is gone.
#[test]
fn a_feed_that_stands_still_makes_up_no_bars() {
    let five = ms("2026-12-31T06:00:00Z");
    let min = |m: i64| five + m * 60_000;
    for (id, late, polled) in [
        ("CME_MINI:ES1!", 10, true),
        ("NASDAQ:AAPL", 0, true),
        ("BINANCE:BTCUSDT", 0, false),
    ] {
        // (AAPL's session.)
        let from = if id.starts_with("NASDAQ") { 9 * 60 } else { 0 };
        let min = |m: i64| min(from + m);
        // (As Yahoo's bars have it, and its quotes.)
        let bars = vec![bar(min(-1), 79.5, 5.0), bar(min(0), f64::from(79.72_f32), 5.0)];
        let mut r = row(id, bars.clone(), min(late) + 10_000);
        r.late = late * 60_000;
        let last = min(late) + 40_000;
        for s in 1..1_800 {
            let now = last + s * 2_000;
            let at = if polled { now - now % 30_000 } else { last };
            assert!(
                !r.take_price(tf("1m"), 79.72, 79.5, at, now) || now < min(late + 1),
                "{id}"
            );
        }
        assert_eq!(r.bars.as_ref().unwrap().len(), 2, "{id}");
        // It moves again: the bars in between are missing.
        let back = min(late + 62);
        assert!(!r.take_price(tf("1m"), 80.0, 79.5, back, back), "{id}");
        assert!(r.due, "{id}");
        let mut whole = bars;
        whole.extend((1..=62).map(|m| bar(min(m), 80.0, 5.0)));
        assert!(r.take_bars(whole, true, back + 4_000), "{id}");
        assert_eq!((newest(&r).time, newest(&r).close), (min(62), 80.0), "{id}");
    }
}

#[test]
fn a_split_waits_for_new_bars() {
    let mut r = stock();
    let now = ms("2026-12-17T15:10:00Z");
    // Four for one: the price and its previous close are a quarter.
    assert!(!r.take_price(tf("1D"), 25.5, 25.0, now, now));
    assert!(r.due);
    assert_eq!(newest(&r).close, 101.0);
    let days = [("2026-12-16T00:00:00Z", 25.0), ("2026-12-17T00:00:00Z", 25.4)];
    assert!(r.take_bars(days.map(|(d, c)| bar(ms(d), c, 4e6)).to_vec(), true, now + 9_000));
    let now = now + 20_000;
    assert!(r.take_price(tf("1D"), 25.6, 25.0, now, now));
    assert_eq!((newest(&r).close, r.odd_at), (25.6, 0));
}

#[test]
fn an_older_answer_never_replaces_newer_bars() {
    let mut r = stock();
    let now = ms("2026-12-17T15:10:00Z");
    let was = r.bars.clone();
    // The cache's, while the service can't be reached.
    assert!(!r.take_bars(vec![bar(ms("2026-12-16T00:00:00Z"), 100.0, 1e6)], true, now));
    let day = ms("2026-12-17T00:00:00Z");
    assert!(!r.take_bars(vec![bar(day, 90.0, 5e5)], true, now));
    assert!(!r.take_bars(vec![bar(day, 90.0, 5e5)], true, now));
    assert_eq!((&r.bars, r.stamp, r.fetched_at), (&was, 1, now - 610_000 + 10_000));
    // A third time it's the service that corrected itself.
    assert!(r.take_bars(vec![bar(day, 90.0, 5e5)], true, now));

    // One without the bar just begun keeps that one.
    let mut r = stock();
    r.fetched_at = ms("2026-12-17T21:05:00Z");
    let friday = ms("2026-12-18T14:31:00Z");
    assert!(r.take_price(tf("1D"), 105.0, 101.0, friday, friday));
    let late = vec![bar(ms("2026-12-16T00:00:00Z"), 100.0, 1e6), bar(day, 101.5, 2e6)];
    assert!(r.take_bars(late, true, friday + 5_000));
    let b = r.bars.clone().unwrap();
    assert_eq!((b.len(), b[1].close, b[2].close), (3, 101.5, 105.0));
    assert!(r.begun && r.due);
}

/// What's asked for again, and when: nothing for a shut market but its
/// final numbers, once.
#[test]
fn rows_need_their_bars_only_when_they_can_have_changed() {
    let mut r = stock();
    let at = r.fetched_at;
    assert_eq!(r.need(true, at + 30_000), 0, "fresh");
    assert!(r.need(true, at + 61_000) > 0);
    r.due = true;
    assert!(r.need(true, at + 10_000) > r.need(true, at + 61_000) - 61_000);
    // Out, or just tried.
    r.out = true;
    r.asked_at = at;
    assert_eq!(r.need(true, at + 40_000), 0);
    assert!(r.need(true, at + LOST) > 0, "that answer isn't coming");
    r.out = false;
    assert_eq!(r.need(true, at + 10_000), 0);

    // The market closed since: once more, a minute after.
    let mut r = stock();
    let night = ms("2026-12-18T02:00:00Z");
    assert_eq!(r.need(false, ms("2026-12-17T21:00:30Z")), 0);
    assert!(r.need(false, night) > 0);
    r.fetched_at = ms("2026-12-17T21:01:30Z");
    assert_eq!(r.need(false, night), 0);
    assert_eq!(r.need(false, ms("2026-12-18T14:00:00Z")), 0);

    // One that's gone is tried rarely, one that failed soon.
    let mut r = Row::new(Symbol::bare("NASDAQ:GONE"), false);
    (r.done, r.asked_at) = (true, at);
    r.error = Some("Yahoo said no (404)".into());
    assert_eq!(r.need(true, at + 5 * 60_000), 0);
    assert!(r.need(true, at + GONE) > 0);
    r.error = Some("timed out".into());
    assert!(r.need(true, at + 2 * AGAIN) > 0);
}

/// Five hundred rows on one service, for an hour: the oldest go first,
/// none is left behind, and never more than the turns there are.
#[test]
fn a_long_list_is_refreshed_fairly() {
    let t0 = ms("2026-12-17T15:00:00Z");
    let mut rows: Vec<Row> = (0..500).map(|_| stock()).collect();
    let mut asked = vec![0; 500];
    for step in 0..1_200 {
        // A turn every three seconds.
        let now = t0 + step * 3_000;
        let best = (0..500)
            .map(|k| (rows[k].need(true, now), k))
            .max_by_key(|x| (x.0, 500 - x.1));
        let Some((need, k)) = best.filter(|b| b.0 > 0) else {
            continue;
        };
        assert!(need > 0);
        asked[k] += 1;
        (rows[k].fetched_at, rows[k].asked_at) = (now, now);
    }
    let (least, most) = (asked.iter().min().unwrap(), asked.iter().max().unwrap());
    assert!(*least >= 2 && most - least <= 1, "{least} to {most}");
}

// ------------------------------------------------------------ in the app

fn screener(name: &str) -> Driver {
    let mut d = Driver::new(name);
    d.app.layout.tab = Some(Tab::Screener);
    d.app.layout.widget = None;
    d.app.poll_screener();
    d.app.screener.setup.live = true;
    d
}

/// Off until it's clicked: nothing runs, is followed or asked for again.
/// On, it runs; off again, the rows stay and stand still.
#[test]
fn live_is_a_switch() {
    let mut d = Driver::new("screen-switch");
    d.app.layout.tab = Some(Tab::Screener);
    d.app.layout.widget = None;
    let still = |d: &mut Driver| {
        for r in &mut d.app.screener.rows {
            (r.fetched_at, r.asked_at, r.out) = (1, 1, false);
        }
        d.app.screener.live.ask = None;
        for _ in 0..30 {
            d.frame(vec![]);
        }
        !d.app.screener.rows.iter().any(|r| r.asked_at != 1)
    };
    assert!(still(&mut d));
    assert_eq!((d.app.screener.run, d.app.screener.rows.len()), (0, 0));
    let at = d.text_rect("Not live").expect("the switch").center();
    d.click(at);
    d.wait(|a| a.screener.run == 1 && !a.screener.busy());
    d.frame(vec![]);
    assert!(d.text_rect("Not live").is_none());
    assert!(!still(&mut d));
    let id = d.app.screener.rows.last().unwrap().symbol.id.clone();
    let follows = |d: &mut Driver| {
        d.app.follow.forget_left();
        d.app.tend_quotes();
        let mut told = false;
        d.app.each_watched(&mut |i, _| told |= i == id);
        told
    };
    // (Only the Screener shows that one.)
    d.app.chart.symbol = d.app.screener.rows[0].symbol.clone();
    assert!(follows(&mut d));
    let at = d.text_rect("Live").expect("the switch").center();
    d.click(at);
    assert!(!d.app.screener.setup.live && still(&mut d) && !follows(&mut d));
    assert!(d.text_rect("Not live").is_some() && !d.app.screener.rows.is_empty());
    // Run still works, once.
    d.app.run_screener();
    d.wait(|a| a.screener.run == 2 && !a.screener.busy());
    assert!(still(&mut d));
    // It's kept.
    let saved = d.app.store.value("screener").unwrap();
    assert!(saved.contains(r#""live":false"#), "{saved}");
}

/// Opened, it runs by itself, once; then the numbers move without Run.
#[test]
fn it_runs_and_keeps_going_by_itself() {
    let mut d = screener("screen-live");
    d.wait(|a| a.screener.run == 1 && !a.screener.busy());
    assert!(!d.app.screener.needs_run());
    let id = d.app.screener.rows.iter().find(|r| r.market == Market::Crypto);
    let id = id.expect("a coin in the starter list").symbol.id.clone();
    let last = |a: &App| {
        let r = a.screener.rows.iter().find(|r| r.symbol.id == id).unwrap();
        (r.get(Field::Last), r.worked)
    };
    let was = last(&d.app);
    // (Made-up quotes come once and stand still.)
    d.wait(|a| a.quote(&id).is_some());
    let (_, prev) = d.app.quote(&id).unwrap();
    d.app.on_quote(id.clone(), was.0 * 1.01, prev);
    d.wait(|a| (last(a).0 / (was.0 * 1.01) - 1.0).abs() < 1e-6 && last(a).1 > was.1);
    assert_eq!(d.app.screener.run, 1);
    assert!(d.app.screener.is_live());
    d.frame(vec![]);
    assert!(d.text_rect("Live").is_some());

    // A bar is asked for again when it's old, whatever the live price did.
    let k = d.app.screener.rows.iter().position(|r| r.symbol.id == id).unwrap();
    let old = now_ms() - 10 * FRESH;
    (d.app.screener.rows[k].fetched_at, d.app.screener.rows[k].asked_at) = (old, old);
    d.app.screener.live.ask = None;
    d.wait(|a| a.screener.rows[k].fetched_at > old);
    assert_eq!(d.app.panics, 0);
}

/// Away from the screen it asks for nothing; another interval waits for
/// Run and changes nothing meanwhile.
#[test]
fn hidden_or_changed_it_stands_still() {
    let mut d = screener("screen-still");
    d.wait(|a| a.screener.run == 1 && !a.screener.busy());
    let age = |d: &mut Driver| {
        for r in &mut d.app.screener.rows {
            (r.fetched_at, r.asked_at, r.out) = (1, 1, false);
        }
        d.app.screener.live.ask = None;
        for _ in 0..30 {
            d.frame(vec![]);
        }
    };
    let asked = |d: &Driver| d.app.screener.rows.iter().filter(|r| r.asked_at != 1).count();
    d.app.layout.tab = None;
    age(&mut d);
    assert_eq!(asked(&d), 0);
    d.app.layout.tab = Some(Tab::Screener);
    d.app.screener.setup.tf = "1h".into();
    age(&mut d);
    assert!(d.app.screener.needs_run());
    assert_eq!((asked(&d), d.app.screener.run), (0, 1));
    d.app.screener.setup.tf = "1D".into();
    assert!(!d.app.screener.needs_run());
    age(&mut d);
    assert!(asked(&d) > 0);
    // A filter, or an indicator box still empty, needs no run.
    d.app.screener.setup.filters = vec![Filter::new(Field::Rsi, Op::Above, 1.0)];
    d.app.screener.setup.scripts.push(ScriptCol::new(ScreenScript::None));
    assert!(!d.app.screener.needs_run());
    d.app.screener.setup.scripts[0] = ScriptCol::new(ScreenScript::Builtin("rsi".into(), 0));
    assert!(d.app.screener.needs_run());
}

/// A symbol put on the watchlist or taken off comes and goes by itself.
#[test]
fn the_rows_follow_their_list() {
    let mut d = screener("screen-members");
    d.wait(|a| a.screener.run == 1 && !a.screener.busy());
    let n = d.app.screener.rows.len();
    let gone = d.app.watchlists[0].symbols()[0].id.clone();
    let list = &mut d.app.watchlists[0].items;
    list.retain(|i| !matches!(i, Item::Symbol(s) if s.id == gone));
    list.push(Item::Symbol(Symbol::bare("BINANCE:LTCUSDT")));
    let new = |a: &App| {
        a.screener
            .rows
            .iter()
            .any(|r| r.symbol.id == "BINANCE:LTCUSDT" && r.done)
    };
    d.wait(new);
    let sc = &d.app.screener;
    assert_eq!((sc.rows.len(), sc.run), (n, 1));
    assert!(!sc.rows.iter().any(|r| r.symbol.id == gone));
}

/// A hotlist is waited for, then followed.
#[test]
fn a_hotlist_brings_its_own_symbols() {
    use crate::universe::Hot;
    use opentern_data::feeds::{HotKind, HotMarket};
    let list = (HotMarket::Crypto, HotKind::Volume);
    let mut d = screener("screen-hot");
    d.wait(|a| a.screener.run == 1 && !a.screener.busy());
    d.app.screener.setup.universe = Universe::Hotlist(Hot(list));
    d.app.run_screener();
    assert!(d.app.screener.busy() && d.app.screener.matches().is_empty());
    d.wait(|a| !a.screener.busy() && a.screener.rows.len() > 1);
    let mut rows = d.app.lists.hot(list).unwrap().clone().unwrap();
    let gone = rows.remove(0).symbol.id;
    d.app.lists.put_hot(list, rows);
    d.wait(|a| !a.screener.rows.iter().any(|r| r.symbol.id == gone));
    // Saved by name.
    let u = serde_json::to_string(&d.app.screener.setup.universe).unwrap();
    assert_eq!(u, r#"{"Hotlist":"crypto-volume"}"#);
    assert_eq!(
        serde_json::from_str::<Universe>(&u).unwrap(),
        d.app.screener.setup.universe
    );
    assert_eq!(
        d.app.screen_universe_named("Crypto volume"),
        Ok(Universe::Hotlist(Hot(list)))
    );
    assert!(d.app.universe_named("Crypto volume").is_err(), "not for a backtest");
}

/// Under a moving pointer the rows keep their places.
#[test]
fn the_order_holds_under_the_pointer() {
    let mut sc = Screener::default();
    for (id, change) in [("A", 1.0), ("B", 2.0)] {
        let mut r = Row::new(Symbol::bare(id), false);
        r.done = true;
        r.values.insert(Field::Change, change);
        sc.rows.push(r);
    }
    sc.sort = (Field::Change, true);
    let order = |sc: &Screener| sc.shown().iter().map(|r| r.symbol.id.clone()).collect::<Vec<_>>();
    assert_eq!(order(&sc), ["B", "A"]);
    sc.hold(true);
    sc.rows[0].values.insert(Field::Change, 3.0);
    sc.hold(true);
    assert_eq!(order(&sc), ["B", "A"]);
    sc.hold(false);
    assert_eq!(order(&sc), ["A", "B"]);
}

/// On the real services: a hotlist and the starter watchlist stay live for
/// some minutes (over the end of a 15-minute bar, started late in one), and
/// end where a fresh run does.
/// `cargo test -p opentern -- --ignored a_real_screen_stays_right --nocapture`
/// `SCREEN_LIST=NSE:TCS,NSE:INFY` runs it on those instead, while they trade.
#[test]
#[ignore = "real services, several minutes"]
fn a_real_screen_stays_right() {
    use crate::universe::Hot;
    use opentern_data::feeds::{HotKind, HotMarket};
    let hot = Universe::Hotlist(Hot((HotMarket::Crypto, HotKind::Volume)));
    let picked: Vec<Item> = std::env::var("SCREEN_LIST")
        .map(|l| l.split(',').map(|t| Item::Symbol(Symbol::bare(t.trim()))).collect())
        .unwrap_or_default();
    let set = |d: &mut Driver, u: &Universe| {
        if !picked.is_empty() && d.app.watchlists.iter().all(|l| l.id != 77) {
            d.app.watchlists.push(crate::watchlists::Watchlist {
                id: 77,
                name: "Picked".into(),
                items: picked.clone(),
            });
        }
        d.app.layout.tab = Some(Tab::Screener);
        d.app.layout.widget = None;
        d.app.screener.live.tried = true;
        d.app.screener.setup.universe = u.clone();
        d.app.screener.setup.tf = "15m".into();
        d.app.screener.setup.live = true;
        d.app.screener.setup.scripts = vec![ScriptCol::new(ScreenScript::Builtin("macd".into(), 0))];
        d.app.run_screener();
        d.wait(|a| !a.screener.busy());
    };
    let runs = match picked.is_empty() {
        true => vec![("hot", hot), ("list", Universe::First)],
        false => vec![("picked", Universe::Watchlist(77))],
    };
    for (n, u) in runs {
        let mut d = Driver::live(&format!("screen-real-{n}"));
        set(&mut d, &u);
        let rows = d.app.screener.rows.len();
        assert!(picked.is_empty() || rows == picked.len(), "{rows} rows");
        let start = Instant::now();
        let quarter = 15 * 60_000;
        // Past the next quarter by two minutes, and four at the least.
        let left = (quarter - now_ms() % quarter) as u64 + 120_000;
        let long = Duration::from_millis(left.max(240_000));
        let (mut asks, mut moves, mut worst) = (0, 0, (0, String::new()));
        let mut seen: HashMap<String, (i64, u64)> = HashMap::new();
        while start.elapsed() < long {
            d.frame(vec![]);
            for r in &d.app.screener.rows {
                let was = seen.entry(r.symbol.id.clone()).or_insert((r.asked_at, r.worked));
                asks += usize::from(was.0 != r.asked_at);
                moves += usize::from(was.1 != r.worked);
                *was = (r.asked_at, r.worked);
                if calendar::state(r.market, now_ms()) == State::Open && r.error.is_none() {
                    worst = worst.max((now_ms() - r.fetched_at, r.symbol.id.clone()));
                }
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let min = start.elapsed().as_secs_f64() / 60.0;
        println!(
            "{n}: {rows} rows, {min:.1} min: {:.1} refreshes a minute, {:.0} updates a minute, oldest bars {} s ({})",
            asks as f64 / min,
            moves as f64 / min,
            worst.0 / 1000,
            worst.1
        );
        let mut fresh = Driver::live(&format!("screen-real-{n}-again"));
        // Rows that are off every time: a price that moved between the two
        // looks agrees at the next one, a stuck one doesn't.
        let mut off: Option<HashSet<String>> = None;
        for _ in 0..4 {
            set(&mut fresh, &u);
            for _ in 0..100 {
                d.frame(vec![]);
                std::thread::sleep(Duration::from_millis(30));
            }
            let mut now_off = HashSet::new();
            for r in fresh.app.screener.rows.iter().filter(|r| r.error.is_none()) {
                let Some(ours) = d.app.screener.rows.iter().find(|x| x.symbol.id == r.symbol.id) else {
                    continue;
                };
                let far = |f: Field, by: f64| {
                    let (a, b) = (ours.get(f), r.get(f));
                    (a - b).abs() > by || a.is_finite() != b.is_finite()
                };
                let last = (ours.get(Field::Last) / r.get(Field::Last) - 1.0).abs() > 0.003;
                let same_bar = newest(ours).time == newest(r).time;
                if last || !same_bar || far(Field::Change, 0.3) || far(Field::Rsi, 4.0) || far(Field::PerfWeek, 0.5) {
                    let of = |r: &Row| [Field::Last, Field::Change, Field::Rsi, Field::Volume].map(|f| r.get(f));
                    println!(
                        "  {}: {:?} but {:?}, same bar: {same_bar}",
                        r.symbol.id,
                        of(ours),
                        of(r)
                    );
                    now_off.insert(r.symbol.id.clone());
                }
            }
            off = Some(match off {
                Some(was) => &was & &now_off,
                None => now_off,
            });
        }
        let off = off.unwrap_or_default().len();
        let failed = d.app.screener.rows.iter().filter(|r| r.error.is_some()).count();
        println!("  {off} off, {failed} failed: {}", d.app.screener.status);
        assert_eq!(off, 0);
    }
}

/// Issue #169: a batch of live rows is over when its own work is, however
/// many other results come in meanwhile and however long it takes.
#[test]
fn one_batch_of_live_rows_at_a_time() {
    let mut d = screener("screen-batches");
    d.wait(|a| a.screener.run == 1 && !a.screener.busy());
    d.wait(|a| a.screener.live.busy.is_none());
    let work = Arc::new(());
    let long_ago = Instant::now().checked_sub(Duration::from_secs(90)).unwrap();
    d.app.screener.live.busy = Some((work.clone(), long_ago));
    d.app.screener.live.next = None;
    d.app.screener.live.feeds = true;
    // The run's own rows, come in late.
    let rows: Vec<_> = d
        .app
        .screener
        .rows
        .iter()
        .map(|r| (r.symbol.clone(), r.bars.clone(), r.stamp))
        .collect();
    for (symbol, bars, stamp) in rows {
        let r = Err("late".to_string());
        let c = super::super::Computed::new(1, symbol, bars.unwrap_or_default(), stamp, r);
        d.app.screener.tx.send(c).unwrap();
    }
    for _ in 0..5 {
        d.frame(vec![]);
        d.app.screener.live.next = None;
    }
    let busy = |a: &App| {
        a.screener
            .live
            .busy
            .as_ref()
            .is_some_and(|(w, _)| Arc::ptr_eq(w, &work))
    };
    assert!(busy(&d.app), "still the first batch");
    assert!(d.app.screener.live.feeds, "nothing started over it");
    // It's done: a rest as long as it took asks for, then the next.
    d.app.screener.live.next = None;
    let w = Arc::downgrade(&work);
    drop(work);
    d.app.poll_screener();
    assert!(w.upgrade().is_none() && d.app.screener.live.busy.is_none());
    assert!(
        d.app
            .screener
            .live
            .next
            .is_some_and(|t| t > Instant::now() + Duration::from_secs(60))
    );
}
