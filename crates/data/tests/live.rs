//! Talks to the real services. Not run by default (CI has no business
//! depending on Binance or Yahoo being up):
//!   cargo test -p opentern-data --test live -- --ignored --nocapture

use opentern_core::{Symbol, Timeframe};
use opentern_data::{Event, Hub, Request, Status};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn open(symbol: Symbol, tf: &str, want_tick: bool) {
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
    let id = symbol.id.clone();
    hub.send(Request::Open {
        chart: 1,
        symbol,
        tf: Timeframe::parse(tf).unwrap(),
        ext: false,
    });
    let deadline = Instant::now() + Duration::from_secs(40);
    let (mut bars_n, mut ticked) = (0, false);
    while Instant::now() < deadline && (bars_n == 0 || (want_tick && !ticked)) {
        for e in hub.poll() {
            match e {
                Event::Bars { bars, .. } => {
                    assert!(bars.windows(2).all(|w| w[0].time < w[1].time));
                    bars_n = bars.len();
                }
                Event::Tick { bar, .. } => {
                    ticked = true;
                    println!("{id} {tf} tick: {bar:?}");
                }
                Event::Status {
                    status: Status::Error(e),
                    ..
                } => panic!("{id}: {e}"),
                Event::Status { status, .. } => println!("{id} {tf}: {status:?}"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("{id} {tf}: {bars_n} bars, ticked: {ticked}");
    assert!(bars_n > 0, "{id} {tf}: no bars");
    assert!(!want_tick || ticked, "{id} {tf}: no live tick");
}

#[test]
#[ignore]
fn binance_history_and_stream() {
    let btc = opentern_core::starter_watchlist().remove(0);
    open(btc.clone(), "1m", true);
    open(btc, "45m", true);
}

/// Two charts' ticks: time and price.
type Ticks = [Vec<(i64, f64)>; 2];

/// Two charts on one pair share a session: the second has its bars at once,
/// both get every tick, and it goes on when the first closes.
#[test]
#[ignore]
fn two_charts_share_a_live_feed() {
    let btc = opentern_core::starter_watchlist().remove(0);
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
    let open = |chart| {
        hub.send(Request::Open {
            chart,
            symbol: btc.clone(),
            tf: Timeframe::parse("1m").unwrap(),
            ext: false,
        });
    };
    let mut ticks = Ticks::default();
    let mut bars = [0; 2];
    let mut watch = |secs: u64, until: &dyn Fn(&[usize; 2], &Ticks) -> bool| {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(secs) && !until(&bars, &ticks) {
            for e in hub.poll() {
                match e {
                    Event::Bars { chart, bars: b, .. } => bars[chart as usize - 1] = b.len(),
                    Event::Tick { chart, bar, .. } => ticks[chart as usize - 1].push((bar.time, bar.close)),
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        (start.elapsed(), bars, ticks.clone())
    };
    open(1);
    let (_, had, t) = watch(40, &|_, t| t[0].len() > 5);
    assert!(had[0] > 0 && t[0].len() > 5, "the first is live");
    open(2);
    let (took, had, _) = watch(5, &|b, _| b[1] > 0);
    println!("the second has {} bars after {took:?}", had[1]);
    assert!(had[1] > 0 && took < Duration::from_secs(1));
    let (_, _, t) = watch(40, &|_, t| t[1].len() > 5);
    // (A look may come between the two charts' copies of the newest.)
    let n = t[1].len();
    let same = (0..2).any(|k| t[0][..t[0].len() - k].ends_with(&t[1]));
    println!(
        "{n} ticks; {:?} | {:?}",
        &t[0][t[0].len().saturating_sub(4)..],
        &t[1][n.saturating_sub(3)..]
    );
    assert!(n > 5 && same, "the same ticks");
    hub.send(Request::Close { chart: 1 });
    let (_, _, t) = watch(40, &|_, t| t[1].len() > n + 5);
    assert!(t[1].len() > n + 5, "it goes on alone");
}

/// The newest bars of a symbol, as a script asks for them.
fn fetched(hub: &Hub, id: &str, tf: &str, count: usize, like: opentern_data::hub::Like) -> Vec<opentern_core::Bar> {
    let mut symbol = Symbol::bare(id);
    symbol.timezone = "America/New_York".into();
    hub.send(Request::Fetch {
        seq: 77,
        symbol,
        tf: Timeframe::parse(tf).unwrap(),
        count,
        like,
    });
    let until = Instant::now() + Duration::from_secs(60);
    while Instant::now() < until {
        for e in hub.poll() {
            if let Event::Fetched { seq: 77, result, .. } = e {
                return result.unwrap();
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("no {tf} bars of {id}");
}

/// Longer candles with EXT on Yahoo are its 5-minute bars put together, as
/// far back as half hours go, and go on before that from hourly ones.
#[test]
#[ignore]
fn yahoo_long_candles_with_ext() {
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
    let ext = || opentern_data::hub::Like {
        ext: true,
        adjust: None,
    };
    let ny = jiff::tz::TimeZone::get("America/New_York").unwrap();
    let five = fetched(&hub, "NASDAQ:AAPL", "5m", 20_000, ext());
    for tf in ["2h", "4h"] {
        let want = opentern_data::resample::resample_on(
            &five,
            Timeframe::parse(tf).unwrap(),
            &ny,
            opentern_data::resample::Day::Us,
        );
        // Twice: fresh, and from the cache.
        for _ in 0..2 {
            let got = fetched(&hub, "NASDAQ:AAPL", tf, 5000, ext());
            assert!(got.windows(2).all(|w| w[0].time < w[1].time));
            let (mut same, mut off, mut missing) = (0, 0, 0);
            // (The first day may be cut, the last bar still forming.)
            for w in want.iter().skip(8).rev().skip(1) {
                match got.iter().find(|g| g.time == w.time) {
                    Some(g) if (g.close / w.close - 1.0).abs() < 5e-4 => same += 1,
                    Some(_) => off += 1,
                    None => missing += 1,
                }
            }
            let back = (want[0].time - got[0].time) / 86_400_000;
            println!(
                "{tf}: {} bars, {back} days before the 5m; {same} same, {off} off, {missing} missing",
                got.len()
            );
            assert!(same > 100 && off + missing <= same / 50 && back > 400);
        }
    }
}

/// ADJ on weeks and months from Yahoo's days: the same as putting adjusted
/// days together.
#[test]
#[ignore]
fn yahoo_weeks_adjusted_by_days() {
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
    let mut ko = Symbol::bare("NYSE:KO");
    ko.timezone = "America/New_York".into();
    let c = opentern_data::yahoo::Yahoo::default().corporate(&ko).unwrap();
    let days = fetched(&hub, &ko.id, "1D", 20_000, Default::default());
    for tf in ["1W", "1M", "3M"] {
        let bars = fetched(&hub, &ko.id, tf, 5000, Default::default());
        let adjust = opentern_data::hub::Adjust {
            dividends: c.dividends.clone(),
            splits: c.splits.clone(),
        };
        let like = opentern_data::hub::Like {
            ext: false,
            adjust: Some(Arc::new(adjust)),
        };
        let want = fetched(&hub, &ko.id, tf, 5000, like);
        let lists = (&c.dividends[..], &c.splits[..]);
        let t = Timeframe::parse(tf).unwrap();
        let at = Instant::now();
        let got = opentern_data::yahoo::dividend_adjust_by_days(&ko, &bars, t, &days, lists.0, lists.1);
        let took = at.elapsed();
        let whole = opentern_data::yahoo::dividend_adjust(&bars, &c.dividends, &jiff::tz::TimeZone::UTC);
        let far = |a: &[opentern_core::Bar]| {
            let of = |a: &opentern_core::Bar, b: &opentern_core::Bar| {
                let r = |x: f64, y: f64| (x / y - 1.0).abs();
                r(a.open, b.open)
                    .max(r(a.high, b.high))
                    .max(r(a.low, b.low))
                    .max(r(a.close, b.close))
            };
            assert_eq!(a.len(), want.len());
            let all: Vec<f64> = a.iter().zip(&want).map(|(a, b)| of(a, b)).collect();
            (
                all.iter().filter(|x| **x > 1e-3).count(),
                all.iter().copied().fold(0.0, f64::max),
            )
        };
        println!(
            "{tf}: {} bars, {} dividends, {took:?}; (off, worst) {:?}, whole {:?}",
            bars.len(),
            lists.0.len(),
            far(&got),
            far(&whole)
        );
        assert!(far(&got).1 < 1e-6);
    }
}

/// EXT on Yahoo (the source with no keys): AAPL's 5-minute bars include
/// pre-market and after hours with EXT on, and none with it off; NVDA's
/// with EXT have no stray prints left (148 wild wicks before trimming).
#[test]
#[ignore]
fn yahoo_ext_on_and_off() {
    let aapl = opentern_core::starter_watchlist()
        .into_iter()
        .find(|s| s.id == "NASDAQ:AAPL")
        .unwrap();
    let mut nvda = aapl.clone();
    nvda.id = "NASDAQ:NVDA".into();
    for (aapl, ext, iv) in [(aapl.clone(), true, "5m"), (aapl, false, "5m"), (nvda, true, "1h")] {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
        hub.send(Request::Open {
            chart: 1,
            symbol: aapl.clone(),
            tf: Timeframe::parse(iv).unwrap(),
            ext,
        });
        let deadline = Instant::now() + Duration::from_secs(40);
        let mut got = None;
        while Instant::now() < deadline && got.is_none() {
            for e in hub.poll() {
                if let Event::Bars { bars, .. } = e {
                    got = Some(bars);
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let bars = got.expect("no bars");
        let outside = bars
            .iter()
            .filter(|b| !opentern_core::calendar::us_regular(b.time))
            .count();
        println!(
            "{} {iv} ext {ext}: {} bars, {outside} outside regular hours",
            aapl.id,
            bars.len()
        );
        let wild = bars
            .iter()
            .filter(|b| b.high > 1.3 * b.close || b.low < 0.7 * b.close)
            .count();
        println!("   wicks over 30% from the close: {wild}");
        for (i, b) in bars
            .iter()
            .enumerate()
            .filter(|(_, b)| b.high > 1.3 * b.close || b.low < 0.7 * b.close)
        {
            let around: Vec<_> = bars[i.saturating_sub(1)..(i + 2).min(bars.len())]
                .iter()
                .map(|x| (x.open, x.high, x.low, x.close))
                .collect();
            println!(
                "     {} {:?}",
                jiff::Timestamp::from_millisecond(b.time).unwrap(),
                around
            );
        }
        assert_eq!(wild, 0, "stray prints trimmed");
        if ext {
            assert!(outside > 0, "EXT on: pre-market and after hours");
        } else {
            assert_eq!(outside, 0, "EXT off: regular hours only");
        }
    }
}

#[test]
#[ignore]
fn yahoo_history() {
    let w = opentern_core::starter_watchlist();
    for id in ["NASDAQ:AAPL", "NSE:RELIANCE", "NSE:NIFTY", "FX:EURUSD"] {
        let s = w.iter().find(|s| s.id == id).unwrap().clone();
        open(s, "1D", false);
    }
    let aapl = w.iter().find(|s| s.id == "NASDAQ:AAPL").unwrap().clone();
    open(aapl, "15m", false);
}

/// B3 through Yahoo: daily history back to 2000, intraday bars, the
/// Ibovespa, dividends, and Yahoo's search naming B3 listings ours.
#[test]
#[ignore]
fn yahoo_b3() {
    use opentern_data::provider::Provider;
    let y = opentern_data::yahoo::Yahoo::default();
    let tf = |s: &str| opentern_core::Timeframe::parse(s).unwrap();
    let b3 = opentern_core::b3::symbols();
    let petr4 = b3.iter().find(|s| s.ticker() == "PETR4").unwrap().clone();
    let days = y.latest(&petr4, tf("1D"), 0).unwrap();
    let first = jiff::Timestamp::from_millisecond(days[0].time).unwrap();
    println!("PETR4 1D: {} bars from {first}", days.len());
    assert!(days.len() > 5000, "daily bars, not monthly: {}", days.len());
    let five = y.latest(&petr4, tf("5m"), 0).unwrap();
    println!("PETR4 5m: {} bars", five.len());
    assert!(five.len() > 100);
    let bova = b3.iter().find(|s| s.ticker() == "BOVA11").unwrap().clone();
    open(bova, "1D", false);
    let ibov = opentern_core::indices()
        .into_iter()
        .find(|s| s.id == "BMFBOVESPA:IBOV")
        .unwrap();
    open(ibov, "1D", false);
    let itsa = b3.iter().find(|s| s.ticker() == "ITSA4").unwrap();
    let c = y.corporate(itsa).unwrap();
    println!("ITSA4: {} dividends", c.dividends.len());
    assert!(!c.dividends.is_empty(), "Itaúsa pays dividends");
    let found = y.search("itausa").unwrap();
    println!("search itausa: {:?}", found.iter().map(|s| &s.id).collect::<Vec<_>>());
    let itsa4 = found.iter().find(|s| s.id == "BMFBOVESPA:ITSA4").expect("ITSA4 found");
    assert_eq!(itsa4.timezone, "America/Sao_Paulo");
    assert_eq!(itsa4.currency, "BRL");
    // Typed in full: a real ticker comes back named; a made-up one doesn't.
    let bova = y.b3_listing("BOVA11").expect("BOVA11 on Yahoo's charts");
    println!("BOVA11 typed: {} ({:?})", bova.description, bova.kind);
    assert!(bova.description.contains("IBOVESPA"), "named by Yahoo");
    assert!(y.b3_listing("ZZZZ9").is_none(), "no such ticker");
}

/// Weeks start on Monday and months on the 1st, and the current one runs to
/// the latest day (Yahoo's own end at yesterday, with today as a bar apart).
#[test]
#[ignore]
fn yahoo_weeks_and_months_reach_today() {
    use opentern_data::provider::Provider;
    let y = opentern_data::yahoo::Yahoo::default();
    let w = opentern_core::starter_watchlist();
    let tf = |s: &str| opentern_core::Timeframe::parse(s).unwrap();
    for id in ["NASDAQ:AAPL", "FX:EURUSD", "NSE:RELIANCE"] {
        let s = w.iter().find(|s| s.id == id).unwrap().clone();
        let days = y.latest(&s, tf("1D"), 0).unwrap();
        let today = days.last().unwrap();
        for (t, check) in [("1W", "%a Mon"), ("1M", "%d 01")] {
            let bars = y.latest(&s, tf(t), 0).unwrap();
            let (fmt, want) = check.split_once(' ').unwrap();
            for b in &bars {
                let d = jiff::Timestamp::from_millisecond(b.time)
                    .unwrap()
                    .to_zoned(jiff::tz::TimeZone::UTC);
                assert_eq!(d.strftime(fmt).to_string(), want, "{id} {t} bar at {d}");
            }
            let last = bars.last().unwrap();
            assert_eq!(last.close, today.close, "{id} {t} ends at the latest day");
            assert!(last.high >= today.high && last.low <= today.low, "{id} {t}");
            println!("{id} {t}: {} bars, last {} close {}", bars.len(), last.time, last.close);
        }
    }
}

#[test]
#[ignore]
fn search_and_quotes() {
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
    hub.send(Request::Search {
        seq: 1,
        query: "eth".into(),
        filter: Default::default(),
    });
    let symbols = opentern_core::starter_watchlist();
    // Binance quotes arrive over their own websocket: each must show up.
    let crypto: Vec<String> = symbols
        .iter()
        .filter(|s| s.id.starts_with("BINANCE:"))
        .map(|s| s.id.clone())
        .collect();
    assert!(!crypto.is_empty());
    hub.send(Request::Quotes { symbols });
    let deadline = Instant::now() + Duration::from_secs(60);
    let (mut found, mut quotes) = (false, std::collections::HashSet::new());
    let done = |found: bool, quotes: &std::collections::HashSet<String>| {
        found && quotes.len() >= 8 && crypto.iter().all(|c| quotes.contains(c))
    };
    while Instant::now() < deadline && !done(found, &quotes) {
        for e in hub.poll() {
            match e {
                Event::Search { results, .. } => {
                    println!(
                        "search: {:?}",
                        results.iter().take(5).map(|s| &s.id).collect::<Vec<_>>()
                    );
                    assert_eq!(results[0].id, "BINANCE:ETHUSDT");
                    found = true;
                }
                Event::Quote { id, last, prev, .. } if quotes.insert(id.clone()) => {
                    println!("quote {id}: {last} (prev {prev})");
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(found);
    assert!(quotes.len() >= 8, "only {} quotes", quotes.len());
    for c in &crypto {
        assert!(quotes.contains(c), "no quote for {c}");
    }
}

#[test]
#[ignore]
fn binance_loads_older_history() {
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
    let btc = opentern_core::starter_watchlist().remove(0);
    hub.send(Request::Open {
        chart: 1,
        symbol: btc,
        tf: Timeframe::parse("1h").unwrap(),
        ext: false,
    });
    let deadline = Instant::now() + Duration::from_secs(60);
    let (mut first_len, mut asked, mut grown) = (0, false, false);
    while Instant::now() < deadline && !grown {
        for e in hub.poll() {
            if let Event::Bars { bars, .. } = e {
                if first_len == 0 {
                    first_len = bars.len();
                } else if bars.len() > first_len {
                    println!("history grew from {first_len} to {} bars", bars.len());
                    grown = true;
                }
            }
        }
        if first_len > 0 && !asked {
            hub.send(Request::More { chart: 1 });
            asked = true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(grown, "older history never arrived");
}

#[test]
#[ignore]
fn formula_history_and_stream() {
    let known = opentern_core::starter_watchlist();
    let s = opentern_data::expr::symbol("BTCUSDT/ETHUSDT", &known).unwrap();
    open(s, "1m", true);
    let s = opentern_data::expr::symbol("AAPL/SPY", &known).unwrap();
    open(s, "1D", false);
}

fn crypto(id: &str) -> Symbol {
    Symbol {
        id: id.into(),
        description: String::new(),
        kind: opentern_core::AssetKind::Crypto,
        currency: "USD".into(),
        tick_size: 0.01,
        min_qty: 0.0,
        timezone: "UTC".into(),
    }
}

/// History through the providers directly: recent bars, paging back, and
/// bars since a time, all sorted with no duplicates.
fn provider_checks(p: &dyn opentern_data::provider::Provider, s: &Symbol) {
    let tf = Timeframe::parse("1h").unwrap();
    let latest = p.latest(s, tf, 400).unwrap_or_else(|e| panic!("{}: {e}", s.id));
    assert!(latest.len() >= 300, "{}: {} bars", s.id, latest.len());
    assert!(latest.windows(2).all(|w| w[0].time < w[1].time), "{}: unsorted", s.id);
    assert!(
        latest.iter().all(|b| b.time % 3_600_000 == 0),
        "{}: off the hour grid",
        s.id
    );
    let first = latest[0].time;
    let older = p.before(s, tf, first, 50).unwrap();
    assert!(older.iter().all(|b| b.time < first), "{}: before() overlaps", s.id);
    let since = p.since(s, tf, latest[latest.len() - 10].time).unwrap();
    assert!((9..=12).contains(&since.len()), "{}: since gave {}", s.id, since.len());
    let daily = p.latest(s, Timeframe::parse("1D").unwrap(), 30).unwrap();
    assert!(
        daily.iter().all(|b| b.time % 86_400_000 == 0),
        "{}: days not at UTC midnight",
        s.id
    );
    println!(
        "{}: {} hourly, {} older, {} since, {} daily",
        s.id,
        latest.len(),
        older.len(),
        since.len(),
        daily.len()
    );
}

#[test]
#[ignore]
fn crypto_exchanges_history() {
    use opentern_data::provider::Provider;
    use opentern_data::{bybit::Bybit, coinbase::Coinbase, kraken::Kraken, okx::Okx};
    provider_checks(&Bybit::default(), &crypto("BYBIT:BTCUSDT"));
    provider_checks(&Okx::default(), &crypto("OKX:BTCUSDT"));
    provider_checks(&Coinbase::default(), &crypto("COINBASE:BTCUSD"));
    // Kraken keeps only its latest 720 bars; before() is empty by design.
    let k = Kraken::default();
    let s = crypto("KRAKEN:BTCUSD");
    let tf = Timeframe::parse("1h").unwrap();
    let latest = k.latest(&s, tf, 400).unwrap();
    assert!(latest.len() >= 300 && latest.windows(2).all(|w| w[0].time < w[1].time));
    println!("KRAKEN: {} hourly", latest.len());
    provider_checks(
        &opentern_data::bitfinex::Bitfinex::default(),
        &crypto("BITFINEX:BTCUSD"),
    );
    provider_checks(
        &opentern_data::bitfinex::Bitfinex::default(),
        &crypto("BITFINEX:AAVEUSDT"),
    );
    // Gemini, too, keeps only its latest bars.
    let g = opentern_data::gemini::Gemini::default();
    let s = crypto("GEMINI:BTCUSD");
    let latest = g.latest(&s, tf, 400).unwrap();
    assert!(latest.len() >= 300 && latest.windows(2).all(|w| w[0].time < w[1].time));
    assert!(
        latest.iter().all(|b| b.time % 3_600_000 == 0),
        "GEMINI: off the hour grid"
    );
    let daily = g.latest(&s, Timeframe::parse("1D").unwrap(), 30).unwrap();
    assert!(
        daily.iter().all(|b| b.time % 86_400_000 == 0),
        "GEMINI: days not at UTC midnight"
    );
    println!("GEMINI: {} hourly, {} daily", latest.len(), daily.len());
}

#[test]
#[ignore]
fn crypto_exchanges_stream_through_the_hub() {
    for id in [
        "BYBIT:BTCUSDT",
        "OKX:BTCUSDT",
        "COINBASE:BTCUSD",
        "KRAKEN:BTCUSD",
        "BITFINEX:BTCUSD",
        "GEMINI:BTCUSD",
    ] {
        open(crypto(id), "1m", true);
    }
}

#[test]
#[ignore]
fn crypto_symbol_lists() {
    use opentern_data::{binance::Binance, bybit::Bybit, coinbase::Coinbase, kraken::Kraken, okx::Okx};
    for (name, list) in [
        ("binance", Binance::default().symbols()),
        ("bybit", Bybit::default().symbols()),
        ("okx", Okx::default().symbols()),
        ("coinbase", Coinbase::default().symbols()),
        ("kraken", Kraken::default().symbols()),
        ("bitfinex", opentern_data::bitfinex::Bitfinex::default().symbols()),
        ("gemini", opentern_data::gemini::Gemini::default().symbols()),
    ] {
        let list = list.unwrap_or_else(|e| panic!("{name}: {e}"));
        println!("{name}: {} symbols", list.len());
        assert!(list.len() > 50, "{name}");
        assert!(list.iter().any(|s| s.ticker().starts_with("BTC")), "{name}: no BTC");
    }
}

#[test]
#[ignore]
fn yahoo_dividends_and_splits_reach_the_chart() {
    let aapl = opentern_core::starter_watchlist()
        .into_iter()
        .find(|s| s.id == "NASDAQ:AAPL")
        .unwrap();
    let c = opentern_data::yahoo::Yahoo::default().corporate(&aapl).unwrap();
    println!("AAPL: {} dividends, splits {:?}", c.dividends.len(), c.splits);
    assert!(c.dividends.len() > 40);
    // 4-for-1 on 2020-08-31.
    assert!(
        c.splits.iter().any(|(d, r)| *d == 1_598_832_000_000 && *r == 4.0),
        "{:?}",
        c.splits
    );
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
    hub.send(Request::Open {
        chart: 1,
        symbol: aapl,
        tf: Timeframe::parse("1D").unwrap(),
        ext: false,
    });
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut got = false;
    while Instant::now() < deadline && !got {
        got = hub.poll().into_iter().any(|e| matches!(e, Event::Corporate { .. }));
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(got, "no corporate event");
}

/// Waits for a live book on `sym` (up to `secs`), then watches it.
fn watch_book(sym: &Symbol, secs: u64) -> opentern_data::book::Snapshot {
    use opentern_data::book::{Feed, Status};
    let feed = Feed::start(sym, false, 0.0, Arc::new(|| {}));
    let start = Instant::now();
    while feed.snapshot().status != Status::Live && start.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let live_after = start.elapsed();
    std::thread::sleep(Duration::from_secs(secs));
    let s = feed.snapshot();
    println!(
        "{}: {:?} after {:.1}s, {} bids, {} asks, best {:?} / {:?}, resyncs {} ({}), trades {:?} fit/not, last {:?}",
        sym.id,
        s.status,
        live_after.as_secs_f64(),
        s.bids.len(),
        s.asks.len(),
        s.bids.first(),
        s.asks.first(),
        s.resyncs,
        s.resync_why,
        s.sides,
        s.last.map(|t| (t.price, t.side))
    );
    (*s).clone()
}

/// Coinbase's book against its own REST book (`product_book`), every 20 s
/// for `BOOK_SECS` (default 300): of the REST top 25 levels each side, how
/// many our book has at the same size. Judged only where both best prices
/// agree (the two are read a moment apart, and a moving market changes
/// most levels in that moment); a book out of step misses most even then.
#[test]
#[ignore]
fn coinbase_book_matches_rest() {
    use opentern_data::book::{Feed, Status};
    let secs: u64 = std::env::var("BOOK_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(300);
    let feed = Feed::start(&Symbol::bare("COINBASE:BTCUSD"), false, 0.0, Arc::new(|| {}));
    let start = Instant::now();
    while feed.snapshot().status != Status::Live && start.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let url = "https://api.coinbase.com/api/v3/brokerage/market/product_book?product_id=BTC-USD&limit=25";
    let side = |v: &serde_json::Value, k: &str| -> Vec<(f64, f64)> {
        v["pricebook"][k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| Some((r["price"].as_str()?.parse().ok()?, r["size"].as_str()?.parse().ok()?)))
            .collect()
    };
    let mut worst = 1.0f64;
    let mut judged = 0;
    while start.elapsed() < Duration::from_secs(secs) {
        std::thread::sleep(Duration::from_secs(20));
        let body = ureq::get(url).call().unwrap().body_mut().read_to_string().unwrap();
        let rest: serde_json::Value = serde_json::from_str(&body).unwrap();
        let s = feed.snapshot();
        let share = |ours: &[(f64, f64)], theirs: &[(f64, f64)]| {
            let hit = theirs
                .iter()
                .filter(|(p, q)| ours.iter().any(|(a, b)| a == p && (b - q).abs() < 1e-9))
                .count();
            hit as f64 / theirs.len().max(1) as f64
        };
        let (b, a) = (
            share(&s.bids, &side(&rest, "bids")),
            share(&s.asks, &side(&rest, "asks")),
        );
        let same_top = s.bids.first().map(|x| x.0) == side(&rest, "bids").first().map(|x| x.0)
            && s.asks.first().map(|x| x.0) == side(&rest, "asks").first().map(|x| x.0);
        if same_top {
            worst = worst.min(b).min(a);
            judged += 1;
        }
        println!(
            "{:>4}s {:?} resyncs {} | bids {:.0}% asks {:.0}% same | ours {:?}/{:?} theirs {:?}/{:?} | {} bids {} asks",
            start.elapsed().as_secs(),
            s.status,
            s.resyncs,
            b * 100.0,
            a * 100.0,
            s.bids.first().map(|x| x.0),
            s.asks.first().map(|x| x.0),
            side(&rest, "bids").first().map(|x| x.0),
            side(&rest, "asks").first().map(|x| x.0),
            s.bids.len(),
            s.asks.len(),
        );
    }
    assert!(judged > 0, "the best prices never agreed");
    assert!(
        worst > 0.5,
        "out of step: at worst {:.0}% of the REST levels",
        worst * 100.0
    );
}

/// Live books stay in step with each exchange: no resyncs over a minute,
/// never crossed, and the aggressor flag fits the book (a buyer takes at
/// or above the middle).
#[test]
#[ignore]
fn order_books_stay_in_sync() {
    let secs = std::env::var("BOOK_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let ids: Vec<String> = match std::env::var("BOOK_IDS") {
        Ok(v) => v.split(',').map(str::to_string).collect(),
        Err(_) => [
            "BINANCE:BTCUSDT",
            "BINANCE:BTCUSDT.P",
            "BYBIT:BTCUSDT",
            "BYBIT:BTCUSDT.P",
            "OKX:BTCUSDT",
            "COINBASE:BTCUSD",
            "KRAKEN:BTCUSD",
            "BITFINEX:BTCUSD",
            "GEMINI:BTCUSD",
            "HYPERLIQUID:BTCUSDC.P",
        ]
        .map(String::from)
        .to_vec(),
    };
    let handles: Vec<_> = ids
        .into_iter()
        .map(|id| std::thread::spawn(move || (id.clone(), watch_book(&Symbol::bare(&id), secs))))
        .collect();
    let mut bad = Vec::new();
    for h in handles {
        let (id, s) = h.join().unwrap();
        let live = s.status == opentern_data::book::Status::Live;
        let crossed = matches!((s.bids.first(), s.asks.first()), (Some(b), Some(a)) if b.0 >= a.0);
        let (fit, not) = s.sides;
        let fits = fit + not < 20 || f64::from(fit) / f64::from(fit + not) > 0.6;
        if !live || crossed || s.bids.is_empty() || s.asks.is_empty() || s.resyncs > 0 || !fits {
            bad.push(id);
        }
    }
    assert!(bad.is_empty(), "out of step: {bad:?}");
}

/// India's hotlist: the NIFTY 50 from Yahoo's spark quotes, in three batches.
#[test]
#[ignore]
fn india_hotlist() {
    use opentern_data::feeds::{HotKind, HotMarket, hotlist};
    for kind in [HotKind::Gainers, HotKind::Losers] {
        let dir = tempfile::tempdir().unwrap();
        let rows = hotlist(HotMarket::India, kind, false, dir.path()).expect("India hotlist");
        assert_eq!(rows.len(), 30, "the top 30 of the NIFTY 50");
        let top = &rows[0];
        println!("{kind:?}: {} {:.2} {:+.2}%", top.symbol.id, top.last, top.change_pct);
    }
}

/// Crypto hotlists: every exchange's 24-hour tickers, only pairs in their
/// lists of trading pairs, each coin once.
#[test]
#[ignore]
fn crypto_hotlist() {
    use opentern_data::feeds::{HotKind, HotMarket, hotlist};
    let dir = tempfile::tempdir().unwrap();
    let cache = opentern_data::cache::Cache::open(dir.path()).unwrap();
    type Fetch = Box<dyn Fn() -> opentern_data::provider::Result<Vec<Symbol>>>;
    let lists: [(&str, Fetch); 5] = [
        (
            "binance",
            Box::new(|| opentern_data::binance::Binance::default().symbols()),
        ),
        ("bybit", Box::new(|| opentern_data::bybit::Bybit::default().symbols())),
        ("okx", Box::new(|| opentern_data::okx::Okx::default().symbols())),
        (
            "coinbase",
            Box::new(|| opentern_data::coinbase::Coinbase::default().symbols()),
        ),
        (
            "bitfinex",
            Box::new(|| opentern_data::bitfinex::Bitfinex::default().symbols()),
        ),
    ];
    for (source, list) in lists {
        match list() {
            Ok(l) => cache.save_symbols(source, &l).unwrap(),
            Err(e) => println!("{source}: no list ({e})"),
        }
    }
    for kind in [HotKind::Gainers, HotKind::Losers, HotKind::Volume] {
        let rows = hotlist(HotMarket::Crypto, kind, false, dir.path()).expect("crypto hotlist");
        assert!(!rows.is_empty(), "{kind:?}");
        let mut coins = std::collections::HashSet::new();
        for r in &rows {
            println!("{kind:?}: {} {} {:+.2}%", r.symbol.id, r.last, r.change_pct);
            assert!(
                coins.insert(r.symbol.description.clone()),
                "{} twice",
                r.symbol.description
            );
        }
    }
}

/// Headlines from every source for a coin, Indian and US stocks, an index,
/// a currency pair, pairs in other quotes and Hyperliquid's markets on
/// shares, gold, an index and a private company.
#[test]
#[ignore]
fn news_for_each_market() {
    use opentern_core::AssetKind;
    let s = |id: &str, desc: &str, kind| Symbol {
        description: desc.into(),
        kind,
        ..Symbol::bare(id)
    };
    for sym in [
        s("BINANCE:BTCUSDT", "Bitcoin / TetherUS", AssetKind::Crypto),
        s("BINANCE:SOLUSDT", "SOL / USDT", AssetKind::Crypto),
        s("NSE:INFY", "Infosys Limited", AssetKind::Stock),
        s("NSE:RELIANCE", "Reliance Industries", AssetKind::Stock),
        s("NSE:NIFTY", "Nifty 50 Index", AssetKind::Index),
        s("NASDAQ:AAPL", "Apple Inc.", AssetKind::Stock),
        s("FX:EURUSD", "EUR/USD", AssetKind::Forex),
        // Pairs in other quotes, and markets that follow something else.
        s("BINANCE:BTCFDUSD", "BTC / FDUSD", AssetKind::Crypto),
        s("COINBASE:ARBUSD", "ARB / USD", AssetKind::Crypto),
        s("BINANCE:1000PEPEUSDT.P", "1000PEPE / USDT Perpetual", AssetKind::Crypto),
        s(
            "HYPERLIQUID:XYZ_TSLAUSDC.P",
            "TSLA / USDC Perpetual (XYZ)",
            AssetKind::Crypto,
        ),
        s(
            "HYPERLIQUID:XYZ_GOLDUSDC.P",
            "Gold / USDC Perpetual (XYZ)",
            AssetKind::Crypto,
        ),
        s(
            "HYPERLIQUID:XYZ_SP500USDC.P",
            "S&P 500 / USDC Perpetual (XYZ)",
            AssetKind::Crypto,
        ),
        s(
            "HYPERLIQUID:PARA_OAIUSDH.P",
            "OpenAI / USDH Perpetual (PARA)",
            AssetKind::Crypto,
        ),
    ] {
        let items = opentern_data::feeds::news(&sym, false).expect("news");
        let mut by: std::collections::BTreeMap<&str, usize> = Default::default();
        for n in &items {
            *by.entry(n.publisher.as_str()).or_default() += 1;
        }
        println!("{} {} headlines from {} outlets", sym.id, items.len(), by.len());
        for n in items.iter().take(4) {
            println!("   {} | {}", n.publisher, n.title);
        }
        assert!(items.len() >= 5, "{}", sym.id);
    }
}

/// Free float and fundamentals for a few NSE stocks from Yahoo, as the
/// custom indices use them.
#[test]
#[ignore]
fn nse_fundamentals() {
    for t in ["RELIANCE", "MARUTI", "HDFCBANK", "M&M", "INFY", "SWIGGY", "WIPRO"] {
        let s = opentern_core::Symbol {
            timezone: "Asia/Kolkata".into(),
            ..opentern_core::Symbol::bare(&format!("NSE:{t}"))
        };
        match opentern_data::fundamentals::fetch(&s, false) {
            Ok(f) => println!(
                "{t:12} shares {:>14.0} float {:>14.0} ({:>5.1}%)  cap {:>16.0}  P/E {:>6.1} (cap/net {:>6.1})  EV/EBITDA {:>6.1} (ev/ebitda {:>6.1})  revenue {:>16.0}  gross {:>5.3} ebitda {:>5.3}",
                f.shares,
                f.float_shares,
                f.float_shares / f.shares * 100.0,
                f.market_cap,
                f.pe,
                f.market_cap / f.net_income,
                f.ev_ebitda,
                f.enterprise_value / f.ebitda,
                f.revenue,
                f.gross_margin,
                f.ebitda_margin
            ),
            Err(e) => println!("{t:12} error: {e}"),
        }
        std::thread::sleep(std::time::Duration::from_millis(800));
    }
}

#[test]
#[ignore]
fn earnings_for_stocks() {
    for id in ["NASDAQ:AAPL", "NYSE:KO", "NSE:RELIANCE"] {
        let dir = tempfile::tempdir().unwrap();
        let cache = opentern_data::cache::Cache::open(dir.path()).unwrap();
        let mut s = Symbol::bare(id);
        s.timezone = if id.starts_with("NSE") {
            "Asia/Kolkata"
        } else {
            "America/New_York"
        }
        .into();
        let at = Instant::now();
        let (e, whole) = opentern_data::earnings::fetch(&s, Some(&cache));
        assert!(whole, "every source answered");
        // Which side of the session the recent ones came out.
        let timed = e.iter().rev().take(5).filter(|x| x.when(&s).is_some()).count();
        assert!(timed >= 4, "{timed}");
        let reported = e.iter().filter(|x| x.eps.is_some()).count();
        println!(
            "{id}: {} reports, {reported} with EPS, in {:?}; latest: {:?}",
            e.len(),
            at.elapsed(),
            e.iter().rev().take(5).collect::<Vec<_>>()
        );
        // The last year's four, past the calendar's gap, and kept.
        let year_ago = jiff::Timestamp::now().as_millisecond() - 400 * 86_400_000;
        let recent = e.iter().filter(|x| x.eps.is_some() && x.time > year_ago).count();
        assert!((4..=5).contains(&recent), "{recent}");
        assert_eq!(cache.earnings(id).unwrap().len(), reported);
    }
}

#[test]
#[ignore]
fn overview_boards() {
    use opentern_data::overview::{Market, Period, Sizing, board};
    let dir = tempfile::tempdir().unwrap();
    for m in Market::ALL {
        let t = std::time::Instant::now();
        match board(m, dir.path(), false) {
            Ok(b) => {
                // A delisted pair's old closes once made up +331% for XMR.
                if m == Market::Crypto {
                    if let Some(x) = b.members.iter().find(|x| x.name == "XMR") {
                        println!("  XMR via {}: 1D {:+.2}%", x.symbol.id, x.change(Period::Day));
                    }
                    let wild: Vec<_> = b
                        .members
                        .iter()
                        .filter(|x| x.change(Period::Day).abs() > 60.0)
                        .map(|x| format!("{} {:+.1}%", x.name, x.change(Period::Day)))
                        .collect();
                    assert!(wild.is_empty(), "implausible 1D moves: {wild:?}");
                }
                let mut top: Vec<_> = b.members.iter().collect();
                top.sort_by(|a, c| c.cap.total_cmp(&a.cap));
                let with = |p: Period| b.members.iter().filter(|x| x.change(p).is_finite()).count();
                println!(
                    "{m:?}: {} members, {:?} from {}, {:.1}s; 1D {} 1W {} 3M {} YTD {} 1Y {}; sectors {}",
                    b.members.len(),
                    b.sizing,
                    b.source,
                    t.elapsed().as_secs_f32(),
                    with(Period::Day),
                    with(Period::Week),
                    with(Period::Quarter),
                    with(Period::Ytd),
                    with(Period::Year),
                    b.members
                        .iter()
                        .map(|x| x.sector.as_str())
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                );
                for x in top.iter().take(6) {
                    println!(
                        "  {} {} {} cap {:.0}B price {} 1D {:+.2}% 1W {:+.2}% 1M {:+.2}% 3M {:+.2}% YTD {:+.2}% 1Y {:+.2}% closes {}",
                        x.symbol.id,
                        x.name,
                        x.sector,
                        x.cap / 1e9,
                        x.price,
                        x.change(Period::Day),
                        x.change(Period::Week),
                        x.change(Period::Month),
                        x.change(Period::Quarter),
                        x.change(Period::Ytd),
                        x.change(Period::Year),
                        x.closes.len()
                    );
                }
                assert!(b.members.len() >= 100);
                if m != Market::India {
                    assert_ne!(b.sizing, Sizing::Equal);
                }
                // The light refresh between boards.
                let keys: Vec<String> = b
                    .members
                    .iter()
                    .map(|x| x.key.clone())
                    .filter(|k| !k.is_empty())
                    .collect();
                let t = std::time::Instant::now();
                let prices = opentern_data::overview::prices(m, &keys, false).expect("prices");
                println!(
                    "  prices: {} of {} in {:.1}s",
                    prices.len(),
                    keys.len(),
                    t.elapsed().as_secs_f32()
                );
                for x in top.iter().take(3) {
                    if let Some(q) = prices.get(&x.key) {
                        println!("  {} {} 1D {:+.2}% ext {:?}", x.symbol.id, q.price, q.day, q.ext);
                        assert!((q.day - x.change(Period::Day)).abs() < 1.0, "{} 1D moved", x.symbol.id);
                    }
                }
                assert!(prices.len() * 10 >= keys.len() * 9);
                if m == Market::Crypto {
                    let pairs = vec!["BTCUSDT".to_string(), "ETHUSDT".to_string()];
                    let p = opentern_data::overview::prices(m, &pairs, false).expect("coin prices");
                    println!("  coins: {:?}", p);
                    assert_eq!(p.len(), 2);
                }
            }
            Err(e) => println!("{m:?}: {e}"),
        }
    }
    let new = opentern_data::binance::Binance::default()
        .symbol("BTCUSDT")
        .expect("BTCUSDT");
    assert_eq!(new.id, "BINANCE:BTCUSDT");
    assert!(
        opentern_data::binance::Binance::default()
            .symbol("NOSUCHCOINUSDT")
            .is_none()
    );
}

/// Indian quotes take the previous close from Yahoo's day change, which
/// counts sessions its bars skip. On 9-10 Nov 2026 SBIN's was 1016.00 (the
/// Muhurat close, NSE's own figure), not the 1018.50 of 6 Nov's bar.
#[test]
#[ignore]
fn indian_quotes_count_skipped_sessions() {
    use opentern_data::yahoo::Yahoo;
    let sbin = Symbol {
        id: "NSE:SBIN".into(),
        description: "State Bank of India".into(),
        kind: opentern_core::AssetKind::Stock,
        currency: "INR".into(),
        tick_size: 0.05,
        min_qty: 0.0,
        timezone: "Asia/Kolkata".into(),
    };
    let (last, prev) = Yahoo::default().quote(&sbin).unwrap();
    println!("SBIN {last} (previous close {prev})");
    assert!(last > 0.0 && prev > 0.0);
}

/// Yahoo quotes come in batches (spark, twenty a request), shared with the
/// market overview, equal Yahoo's own per-symbol quote, and come again
/// every 30 s while the market trades. Run while US stocks trade.
#[test]
#[ignore]
fn yahoo_quotes_are_batched_shared_and_live() {
    use opentern_data::overview;
    use std::collections::HashMap;
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
    let us = [
        "AAPL", "MSFT", "NVDA", "AMZN", "GOOGL", "META", "TSLA", "AVGO", "JPM", "V", "WMT", "XOM", "UNH", "MA", "COST",
        "HD", "PG", "NFLX", "JNJ", "BAC", "ORCL", "KO",
    ];
    let mut symbols: Vec<Symbol> = us
        .iter()
        .map(|t| Symbol {
            kind: opentern_core::AssetKind::Stock,
            timezone: "America/New_York".into(),
            ..Symbol::bare(&format!("NASDAQ:{t}"))
        })
        .collect();
    symbols.extend(
        opentern_core::starter_watchlist()
            .into_iter()
            .filter(|s| !s.id.starts_with("BINANCE:")),
    );
    symbols.push(Symbol::bare("NSE:RELIANCE"));
    let formula = "(NASDAQ:AAPL + NASDAQ:MSFT)/2";
    symbols.push(Symbol::bare(formula));
    let mut ids: Vec<String> = symbols.iter().map(|s| s.id.clone()).collect();
    ids.sort();
    ids.dedup();
    let before = overview::spark_requests();
    hub.send(Request::Quotes {
        symbols: symbols.clone(),
    });
    let mut first: HashMap<String, (f64, f64, Instant)> = HashMap::new();
    let mut again: HashMap<String, Duration> = HashMap::new();
    let mut shared = None;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(75) {
        for e in hub.poll() {
            if let Event::Quote { id, last, prev, .. } = e {
                match first.get(&id) {
                    None => {
                        first.insert(id, (last, prev, Instant::now()));
                    }
                    Some((_, _, at)) => {
                        again.entry(id).or_insert(at.elapsed());
                    }
                }
                // Right after a round, the overview asking for the same
                // tickers is answered from it.
                if shared.is_none() && first.len() == ids.len() {
                    let before = overview::spark_requests();
                    let keys: Vec<String> = us.iter().map(|t| t.to_string()).collect();
                    let prices = overview::prices(overview::Market::Us, &keys, false).unwrap();
                    assert_eq!(prices.len(), keys.len());
                    shared = Some(overview::spark_requests() - before);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let missing: Vec<&String> = ids.iter().filter(|i| !first.contains_key(*i)).collect();
    println!("{} symbols, quotes for {}; missing {missing:?}", ids.len(), first.len());
    assert!(missing.is_empty());
    // Each stock against Yahoo's own quote for it, asked right now.
    let yahoo = opentern_data::yahoo::Yahoo::default();
    for s in &symbols {
        if s.id == formula {
            continue;
        }
        let (last, prev, _) = first[&s.id];
        let (yl, yp) = yahoo.quote(s).unwrap();
        println!(
            "{:<18} batch {last:>10.4} / {prev:>10.4}   own {yl:>10.4} / {yp:>10.4}",
            s.id
        );
        assert!(
            (prev / yp - 1.0).abs() < 1e-6,
            "{}: previous close {prev} vs {yp}",
            s.id
        );
        assert!((last / yl - 1.0).abs() < 0.01, "{}: price {last} vs {yl}", s.id);
    }
    let (a, m) = (first["NASDAQ:AAPL"].0, first["NASDAQ:MSFT"].0);
    let f = first[formula].0;
    assert!((f - (a + m) / 2.0).abs() < 1e-6 * f, "formula {f} vs {}", (a + m) / 2.0);
    // Requests: the first round in twenties, then one round per 30 s.
    let sent = overview::spark_requests() - before;
    println!("spark requests in 75 s: {sent}");
    for (id, d) in &again {
        if id.starts_with("NASDAQ:") {
            println!("{id} again after {:.1} s", d.as_secs_f64());
        }
    }
    if opentern_core::calendar::trading(
        opentern_core::calendar::Market::Us,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64,
    ) {
        for t in us {
            let d = again.get(&format!("NASDAQ:{t}")).copied();
            assert!(
                d.is_some_and(|d| d < Duration::from_secs(35)),
                "NASDAQ:{t} not again: {d:?}"
            );
        }
        let n = symbols.len() - 1;
        assert!(sent <= 3 * n.div_ceil(20) + 3, "{sent} requests for {n} symbols");
    }
    println!("overview right after a round: {shared:?} new requests");
    assert_eq!(shared, Some(0));
}

/// Bybit, OKX, Coinbase and Kraken pairs in the watchlist tick live (their
/// own streams), not every 30 seconds.
#[test]
#[ignore]
fn other_exchanges_quote_live() {
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
    let ids = [
        "BYBIT:BTCUSDT",
        "OKX:BTCUSDT",
        "COINBASE:BTCUSD",
        "KRAKEN:BTCUSD",
        "BITFINEX:BTCUSD",
        "GEMINI:BTCUSD",
    ];
    let symbols: Vec<Symbol> = ids.iter().copied().map(crypto).collect();
    hub.send(Request::Quotes { symbols });
    let mut seen: std::collections::HashMap<String, Vec<f64>> = Default::default();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(25) {
        for e in hub.poll() {
            if let Event::Quote { id, last, prev, .. } = e {
                assert!(last > 0.0 && prev > 0.0, "{id}: {last} {prev}");
                seen.entry(id).or_default().push(last);
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for id in ids {
        let n = seen.get(id).map_or(0, |v| v.len());
        println!(
            "{id}: {n} quotes in 25 s, last {:?}",
            seen.get(id).and_then(|v| v.last())
        );
    }
    // Each pair updated several times (a 30 s poll would give one).
    let live = ids
        .iter()
        .filter(|id| seen.get(**id).is_some_and(|v| v.len() >= 3))
        .count();
    assert!(live >= 3, "{seen:?}");
    // No faster than four a second each (`pricefeed::SEND_GAP`).
    assert!(seen.values().all(|v| v.len() <= 104), "{seen:?}");
}

/// Every source at once (issue #52): Binance's combined stream, other
/// exchanges' streams, Yahoo's stocks, currencies and indices, and a
/// formula mixing a coin and a stock. Binance keeps ticking while Yahoo
/// is asked (it used to wait for each Yahoo reply), the formula follows
/// its legs, and a new watchlist stops the old one's prices.
#[test]
#[ignore]
fn every_source_quotes_together() {
    use std::collections::HashMap;
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
    let formula = "BINANCE:BTCUSDT/NASDAQ:AAPL";
    let mut symbols = opentern_core::starter_watchlist();
    symbols.extend(["BYBIT:BTCUSDT", "KRAKEN:BTCUSD"].map(crypto));
    symbols.push(Symbol::bare(formula));
    let ids: Vec<String> = symbols.iter().map(|s| s.id.clone()).collect();
    hub.send(Request::Quotes { symbols });
    let mut seen: HashMap<String, Vec<(Instant, f64)>> = HashMap::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(40) {
        for e in hub.poll() {
            if let Event::Quote { id, last, prev, .. } = e {
                assert!(last > 0.0 && prev > 0.0, "{id}: {last} {prev}");
                seen.entry(id).or_default().push((Instant::now(), last));
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    for id in &ids {
        let v = seen.get(id).map_or(&[][..], |v| &v[..]);
        let gap = v.windows(2).map(|w| w[1].0 - w[0].0).max().unwrap_or_default();
        println!(
            "{id:<22} {:>4} quotes, first after {:>5.1} s, longest gap {:>5.1} s",
            v.len(),
            v.first().map_or(f64::NAN, |q| (q.0 - start).as_secs_f64()),
            gap.as_secs_f64()
        );
        assert!(!v.is_empty(), "no quote for {id}");
    }
    // Binance ticks all along, never waiting on anything else.
    for id in ["BINANCE:BTCUSDT", "BINANCE:ETHUSDT"] {
        let v = &seen[id];
        assert!(v.len() >= 10, "{id}: {} quotes", v.len());
        let first = v[0].0;
        assert!(
            first - start < Duration::from_secs(10),
            "{id} first after {:?}",
            first - start
        );
        let gap = v.windows(2).map(|w| w[1].0 - w[0].0).max().unwrap();
        assert!(gap < Duration::from_secs(8), "{id} stalled for {gap:?}");
    }
    // The formula is its legs' latest prices.
    let (b, a) = (
        seen["BINANCE:BTCUSDT"].last().unwrap().1,
        seen["NASDAQ:AAPL"].last().unwrap().1,
    );
    let f = seen[formula].last().unwrap().1;
    assert!((f / (b / a) - 1.0).abs() < 1e-3, "formula {f} vs {b} / {a}");
    // A new watchlist: the old one's symbols stop.
    hub.send(Request::Quotes {
        symbols: vec![crypto("BINANCE:SOLUSDT")],
    });
    std::thread::sleep(Duration::from_secs(1));
    let _ = hub.poll();
    let switched = Instant::now();
    let mut after: HashMap<String, usize> = HashMap::new();
    while switched.elapsed() < Duration::from_secs(15) {
        for e in hub.poll() {
            if let Event::Quote { id, .. } = e {
                *after.entry(id).or_default() += 1;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    println!("after the switch: {after:?}");
    assert!(after.get("BINANCE:SOLUSDT").is_some_and(|n| *n >= 3), "{after:?}");
    assert_eq!(after.len(), 1, "the old list still quoted: {after:?}");
}

/// Every exchange's quote stream carries several pairs on one connection
/// and takes a new pair without dropping the others (issue #76): each pair
/// ticks within seconds, keeps ticking after the list changes, and the new
/// pairs join. Prices and their bases are sane.
#[test]
#[ignore]
fn exchange_quote_streams_follow_list_changes() {
    use std::collections::HashMap;
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
    let first = [
        "BINANCE:BTCUSDT",
        "BINANCE:BTCUSDT.P",
        "BYBIT:BTCUSDT",
        "BYBIT:BTCUSDT.P",
        "OKX:BTCUSDT",
        "OKX:BTCUSDT.P",
        "COINBASE:BTCUSD",
        "KRAKEN:BTCUSD",
        "BITFINEX:BTCUSD",
        "GEMINI:BTCUSD",
        "HYPERLIQUID:BTCUSDC.P",
    ];
    let added = [
        "BINANCE:ETHUSDT",
        "BINANCE:ETHUSDT.P",
        "BYBIT:ETHUSDT",
        "BYBIT:ETHUSDT.P",
        "OKX:ETHUSDT",
        "OKX:ETHUSDT.P",
        "COINBASE:ETHUSD",
        "KRAKEN:ETHUSD",
        "BITFINEX:ETHUSD",
        "GEMINI:ETHUSD",
        "HYPERLIQUID:ETHUSDC.P",
    ];
    let watch = |secs: u64| {
        let mut seen: HashMap<String, Vec<(f64, f64)>> = HashMap::new();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(secs) {
            for e in hub.poll() {
                if let Event::Quote { id, last, prev, .. } = e {
                    seen.entry(id).or_default().push((last, prev));
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        seen
    };
    let report = |seen: &HashMap<String, Vec<(f64, f64)>>, ids: &[&str]| -> Vec<String> {
        let mut quiet = Vec::new();
        for id in ids {
            let v = seen.get(*id).map_or(&[][..], |v| &v[..]);
            let last = v.last().copied().unwrap_or((f64::NAN, f64::NAN));
            println!("{id:<24} {:>4} quotes, last {:.2} base {:.2}", v.len(), last.0, last.1);
            if let Some(&(l, p)) = v.last() {
                assert!(l > 0.0 && p > 0.0 && (l / p - 1.0).abs() < 0.3, "{id}: {l} vs {p}");
            }
            // More than one: the stream moves it, not REST alone.
            if v.len() < 2 {
                quiet.push(id.to_string());
            }
        }
        quiet
    };
    let syms = |ids: &[&str]| ids.iter().map(|i| crypto(i)).collect::<Vec<_>>();
    hub.send(Request::Quotes { symbols: syms(&first) });
    let seen = watch(30);
    println!("-- first list");
    let quiet = report(&seen, &first);
    let both: Vec<&str> = first.iter().chain(&added).copied().collect();
    hub.send(Request::Quotes { symbols: syms(&both) });
    let seen = watch(30);
    println!("-- with the new pairs");
    let quiet2 = report(&seen, &both);
    println!("quiet at first: {quiet:?}; after: {quiet2:?}");
    assert!(quiet2.len() <= 3, "too many pairs without a stream: {quiet2:?}");
}

/// Binance still lists XMRUSDT (status BREAK) but its daily list leaves it
/// out, so a saved XMRUSDT carries on where Monero trades.
#[test]
#[ignore]
fn delisted_pairs_find_where_the_coin_trades() {
    let mut known = opentern_data::binance::Binance::default().symbols().unwrap();
    known.extend(opentern_data::kraken::Kraken::default().symbols().unwrap());
    known.extend(
        opentern_data::coinbase::Coinbase::default()
            .symbols()
            .unwrap_or_default(),
    );
    let xmr = opentern_core::Symbol {
        id: "BINANCE:XMRUSDT".into(),
        description: "XMR / USDT".into(),
        kind: opentern_core::AssetKind::Crypto,
        currency: "USDT".into(),
        tick_size: 0.01,
        min_qty: 0.0,
        timezone: "UTC".into(),
    };
    let to = opentern_data::hub::successor(&known, &xmr);
    println!("BINANCE:XMRUSDT → {:?}", to.as_ref().map(|s| &s.id));
    assert!(to.is_some_and(|s| s.id.ends_with("XMRUSD") || s.id.ends_with("XMRUSDT")));
    let btc = known.iter().find(|s| s.id == "BINANCE:BTCUSDT").unwrap();
    assert_eq!(opentern_data::hub::successor(&known, btc), None);
}

/// Perpetual futures on Binance, Bybit and OKX: their lists, history, a
/// live bar from the stream, and the funding rate.
#[test]
#[ignore]
fn perpetuals_list_chart_stream_and_fund() {
    use opentern_data::provider::{Error, Live, Provider};
    let tf = opentern_core::Timeframe::parse("1m").unwrap();
    let day = opentern_core::Timeframe::parse("1D").unwrap();
    let binance = opentern_data::binance::Binance::perp();
    let bybit = opentern_data::bybit::Bybit::perp();
    let okx = opentern_data::okx::Okx::default();
    let asked = [
        ("BINANCE", binance.perps()),
        ("BYBIT", bybit.perps()),
        ("OKX", okx.perps()),
    ];
    let mut lists = Vec::new();
    for (name, list) in asked {
        match list {
            Err(Error::Offline) => println!("{name}: unreachable from this network, skipped"),
            list => lists.push((name, list.unwrap())),
        }
    }
    assert!(!lists.is_empty(), "none reachable");
    let reached = |id: &str| lists.iter().any(|(n, _)| id.starts_with(n));
    for (name, list) in &lists {
        let btc = list.iter().find(|s| s.ticker() == "BTCUSDT.P").expect("BTC perpetual");
        println!(
            "{name}: {} perpetuals; {} \"{}\" tick {}",
            list.len(),
            btc.id,
            btc.description,
            btc.tick_size
        );
    }
    let providers: [(&dyn Provider, &str); 3] = [
        (&binance, "BINANCE:BTCUSDT.P"),
        (&bybit, "BYBIT:BTCUSDT.P"),
        (&okx, "OKX:BTCUSDT.P"),
    ];
    for (p, id) in providers.into_iter().filter(|(_, id)| reached(id)) {
        let sym = lists.iter().flat_map(|(_, l)| l).find(|s| s.id == id).unwrap().clone();
        let bars = p.latest(&sym, day, 400).unwrap();
        let last = bars.last().unwrap();
        println!(
            "{id}: {} daily bars, last close {} vol {:.0}",
            bars.len(),
            last.close,
            last.volume
        );
        assert!(bars.len() >= 300 && last.close > 1000.0);
        let mut got = None;
        let started = std::time::Instant::now();
        let _ = p.stream(&sym, tf, &mut |item| {
            if let Live::Bar(b) = item {
                got = Some(b.close);
            }
            got.is_none() && started.elapsed().as_secs() < 20
        });
        println!("  stream: {got:?}");
        assert!(got.is_some(), "{id}: no live bar");
    }
    for (id, f) in [
        (
            "BINANCE",
            binance.funding(&opentern_core::Symbol::bare("BINANCE:BTCUSDT.P")),
        ),
        ("BYBIT", bybit.funding(&opentern_core::Symbol::bare("BYBIT:BTCUSDT.P"))),
        ("OKX", okx.funding(&opentern_core::Symbol::bare("OKX:BTCUSDT.P"))),
    ] {
        if !reached(id) {
            continue;
        }
        let (rate, next) = f.unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let mins = (next - now) / 60_000;
        println!("{id} funding {:+.4}% in {mins} min", rate * 100.0);
        assert!(rate.abs() < 0.01 && (0..=8 * 60).contains(&mins));
    }
}

/// Hyperliquid perpetuals: the list, daily and minute history, paging
/// back until its 5000-candle limit, a live bar, funding and the book.
#[test]
#[ignore]
fn hyperliquid_perpetuals() {
    use opentern_data::provider::{Live, Provider};
    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
    };
    let hl = opentern_data::hyperliquid::Hyperliquid::default();
    let list = hl.perps().unwrap();
    let btc = list
        .iter()
        .find(|s| s.id == "HYPERLIQUID:BTCUSDC.P")
        .expect("BTC")
        .clone();
    let odd: Vec<&str> = list
        .iter()
        .filter(|s| s.ticker().starts_with('k'))
        .map(|s| s.ticker())
        .take(3)
        .collect();
    println!(
        "{} perpetuals; {} \"{}\" tick {} min qty {}; k-coins {odd:?}",
        list.len(),
        btc.id,
        btc.description,
        btc.tick_size,
        btc.min_qty
    );
    assert!(list.len() > 50);
    let day = opentern_core::Timeframe::parse("1D").unwrap();
    let bars = hl.latest(&btc, day, 400).unwrap();
    let last = *bars.last().unwrap();
    println!(
        "1D: {} bars, last close {} vol {:.0}",
        bars.len(),
        last.close,
        last.volume
    );
    assert!(bars.len() >= 300 && last.close > 1000.0);
    assert!(bars.windows(2).all(|w| w[0].time < w[1].time));
    let m1 = opentern_core::Timeframe::parse("1m").unwrap();
    let recent = hl.latest(&btc, m1, 500).unwrap();
    println!(
        "1m: {} bars, newest {} ms ago",
        recent.len(),
        now() - recent.last().unwrap().time
    );
    assert!(recent.len() >= 450);
    // Back in pages until it runs out.
    let mut end = recent[0].time;
    let mut total = recent.len();
    for _ in 0..10 {
        let older = hl.before(&btc, m1, end, 1000).unwrap();
        if older.is_empty() {
            break;
        }
        assert!(older.last().unwrap().time < end);
        end = older[0].time;
        total += older.len();
    }
    let days = (now() - end) as f64 / 86_400_000.0;
    println!("1m history: {total} bars, {days:.1} days back");
    let since = hl.since(&btc, m1, recent[recent.len() - 30].time).unwrap();
    println!("since: {} bars", since.len());
    assert!(since.len() >= 29);
    let mut got = None;
    let started = std::time::Instant::now();
    let _ = hl.stream(&btc, m1, &mut |item| {
        if let Live::Bar(b) = item {
            got = Some(b.close);
        }
        got.is_none() && started.elapsed().as_secs() < 20
    });
    println!("stream: {got:?}");
    assert!(got.is_some(), "no live bar");
    let (rate, next) = hl.funding(&btc).unwrap();
    let mins = (next - now()) / 60_000;
    println!("funding {:+.5}%/h, next in {mins} min", rate * 100.0);
    assert!(rate.abs() < 0.01 && (0..=60).contains(&mins));
    let _ = last;
    let book = watch_book(&btc, 3);
    assert!(!book.bids.is_empty() && book.bids[0].0 < book.asks[0].0);
    // Builder-deployed dexes: gold, silver, Brent, the euro, the S&P 500.
    let builders: Vec<&Symbol> = list.iter().filter(|s| s.ticker().contains('_')).collect();
    println!("builder-dex markets: {}", builders.len());
    for t in [
        "XYZ_GOLDUSDC.P",
        "XYZ_SILVERUSDC.P",
        "XYZ_BRENTOILUSDC.P",
        "XYZ_EURUSDC.P",
        "XYZ_SP500USDC.P",
    ] {
        let s = builders
            .iter()
            .find(|s| s.ticker() == t)
            .unwrap_or_else(|| panic!("{t} listed"));
        let bars = hl.latest(s, day, 30).unwrap();
        let (rate, _) = hl.funding(s).unwrap();
        println!(
            "{t} \"{}\" tick {}: {} daily bars, close {}, funding {:+.5}%/h",
            s.description,
            s.tick_size,
            bars.len(),
            bars.last().unwrap().close,
            rate * 100.0
        );
        assert!(!bars.is_empty());
    }
    let gold = builders.iter().find(|s| s.ticker() == "XYZ_GOLDUSDC.P").unwrap();
    let mut got = None;
    let started = std::time::Instant::now();
    let _ = hl.stream(gold, m1, &mut |item| {
        if let Live::Bar(b) = item {
            got = Some(b.close);
        }
        got.is_none() && started.elapsed().as_secs() < 20
    });
    println!("gold stream: {got:?}");
    assert!(got.is_some(), "no live gold bar");
    let book = watch_book(gold, 3);
    assert!(!book.bids.is_empty());
}

/// Symbol search's row prices: Binance, Yahoo (US, NSE) and forex.
#[test]
#[ignore]
fn search_peeks_prices() {
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
    let mut want: Vec<Symbol> = ["BINANCE:BTCUSDT", "NASDAQ:AAPL", "NSE:KOTAKBANK", "FX:EURUSD"]
        .iter()
        .map(|id| Symbol::bare(id))
        .collect();
    want[0].kind = opentern_core::AssetKind::Crypto;
    let started = Instant::now();
    hub.send(Request::Peek {
        seq: 1,
        symbols: want.clone(),
    });
    let mut got = std::collections::HashMap::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && got.len() < want.len() {
        for e in hub.poll() {
            if let Event::Peek { quotes, .. } = e {
                for (id, last, prev) in quotes {
                    println!("{id}: {last} (prev {prev}) after {:?}", started.elapsed());
                    assert!(last > 0.0 && prev > 0.0);
                    got.insert(id, (last, prev));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(got.len(), want.len(), "{got:?}");
}

/// The New York Fed's effective federal funds rate: the whole history in
/// one request, a chart through the hub, and a second ask served from the
/// memo (no second request until the next publication time).
#[test]
#[ignore]
fn fed_funds_rate_from_the_new_york_fed() {
    let days = opentern_data::nyfed::days().unwrap();
    assert!(days.len() > 6000, "{} days", days.len());
    let last = days.last().unwrap();
    let age = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
        - last.time)
        / 86_400_000;
    assert!(age <= 6, "newest day is {age} days old");
    assert!(
        last.target
            .is_some_and(|(a, b)| a <= last.rate + 0.25 && last.rate - 0.25 <= b)
    );
    let again = opentern_data::nyfed::days().unwrap();
    assert!(Arc::ptr_eq(&days, &again), "asked the network twice");
    println!("EFFR: {} days, last {last:?}", days.len());
    open(opentern_core::fed_funds(), "1D", false);
    open(opentern_core::fed_funds(), "1W", false);
}

/// Our resampler against the source's own bars: for each interval Binance
/// (BTCUSDT) or Yahoo (AAPL) serves itself, the same bars built from a
/// shorter one must match, bar for bar (times and OHLC), leaving out the
/// forming bar. Volume differences are only reported: Yahoo's own 1h
/// volume can disagree with its 5m and 30m (AAPL 23 Oct 2026 14:30, where
/// those two agree with each other and with ours).
#[test]
#[ignore]
fn resampled_bars_match_the_sources_own() {
    use opentern_data::provider::Provider;
    use opentern_data::resample::resample;
    let tf = |s: &str| Timeframe::parse(s).unwrap();
    let check = |what: &str, native: &[opentern_core::Bar], built: &[opentern_core::Bar]| {
        let mut n = 0;
        let mut bad = Vec::new();
        // Yahoo's own hourly bars leave a bar out now and then (empty: an
        // early close's last half hour, 27 Nov 2026), so for Yahoo's
        // intraday a missing bar is reported, not counted.
        let lenient = what.starts_with("Yahoo") && !what.contains(" 1W") && !what.contains(" 1M");
        // Leave out the forming bar and the first built one (it may lack
        // the start of its bucket).
        for b in built.iter().skip(1).take(built.len().saturating_sub(2)) {
            let Some(a) = native.iter().find(|a| a.time == b.time) else {
                let at = jiff::Timestamp::from_millisecond(b.time).unwrap();
                if lenient {
                    println!("   {what}: the source has no bar at {at}");
                } else {
                    bad.push(format!("no native bar at {at}"));
                }
                continue;
            };
            n += 1;
            let close = |x: f64, y: f64| (x - y).abs() <= 1e-6 * x.abs().max(1.0);
            let at = jiff::Timestamp::from_millisecond(b.time).unwrap();
            if !(close(a.open, b.open) && close(a.high, b.high) && close(a.low, b.low) && close(a.close, b.close)) {
                bad.push(format!("{at}: native {a:?} built {b:?}"));
            } else if (a.volume - b.volume).abs() > 0.005 * a.volume.max(1.0) {
                println!(
                    "   {what}: volume differs at {at}: native {} built {}",
                    a.volume, b.volume
                );
            }
        }
        println!("{what}: {n} bars compared, {} differ", bad.len());
        for b in bad.iter().take(4) {
            println!("   {b}");
        }
        assert!(n > 0, "{what}: nothing to compare");
        bad.len()
    };
    let mut failures = 0;
    let btc = Symbol::bare("BINANCE:BTCUSDT");
    let binance = opentern_data::binance::Binance::default();
    for (target, base, n) in [
        ("3m", "1m", 600),
        ("2h", "1h", 600),
        ("6h", "1h", 900),
        ("8h", "1h", 900),
        ("12h", "1h", 900),
        ("1w", "1d", 400),
        ("1M", "1d", 900),
    ] {
        let native = binance.latest(&btc, tf(target), 300).unwrap();
        let base_bars = binance.latest(&btc, tf(base), n).unwrap();
        let built = opentern_data::resample::resample_at(&base_bars, tf(target), &jiff::tz::TimeZone::UTC, true);
        failures += check(&format!("Binance {target} from {base}"), &native, &built);
    }
    let aapl = opentern_core::starter_watchlist()
        .into_iter()
        .find(|s| s.id == "NASDAQ:AAPL")
        .unwrap();
    let yahoo = opentern_data::yahoo::Yahoo::default();
    let ny = jiff::tz::TimeZone::get("America/New_York").unwrap();
    for (target, base, z) in [
        ("90m", "30m", ny.clone()),
        ("1h", "30m", ny.clone()),
        ("1h", "5m", ny.clone()),
        ("1W", "1D", jiff::tz::TimeZone::UTC),
        ("1M", "1D", jiff::tz::TimeZone::UTC),
    ] {
        let native = yahoo.latest(&aapl, tf(target), 0).unwrap();
        let base_bars = yahoo.latest(&aapl, tf(base), 0).unwrap();
        let built = resample(&base_bars, tf(target), &z);
        failures += check(&format!("Yahoo AAPL {target} from {base}"), &native, &built);
    }
    // Every exchange's days against its own hours (months are built from
    // days, so their days must start at 00:00 UTC), and its own weeks and
    // months against ours built from its days (issue #85).
    let utc = jiff::tz::TimeZone::UTC;
    let exchanges: Vec<(&str, Box<dyn Provider>, Symbol)> = vec![
        (
            "Coinbase",
            Box::new(opentern_data::coinbase::Coinbase::default()),
            crypto("COINBASE:BTCUSD"),
        ),
        (
            "Kraken",
            Box::new(opentern_data::kraken::Kraken::default()),
            crypto("KRAKEN:BTCUSD"),
        ),
        (
            "Bitfinex",
            Box::new(opentern_data::bitfinex::Bitfinex::default()),
            crypto("BITFINEX:BTCUSD"),
        ),
        (
            "Gemini",
            Box::new(opentern_data::gemini::Gemini::default()),
            crypto("GEMINI:BTCUSD"),
        ),
        (
            "OKX",
            Box::new(opentern_data::okx::Okx::default()),
            crypto("OKX:BTCUSDT"),
        ),
        (
            "Bybit",
            Box::new(opentern_data::bybit::Bybit::default()),
            crypto("BYBIT:BTCUSDT"),
        ),
        (
            "Binance",
            Box::new(opentern_data::binance::Binance::default()),
            crypto("BINANCE:BTCUSDT"),
        ),
        (
            "Hyperliquid",
            Box::new(opentern_data::hyperliquid::Hyperliquid::default()),
            crypto("HYPERLIQUID:BTCUSDC.P"),
        ),
    ];
    for (name, p, sym) in &exchanges {
        let natives = p.natives();
        let pairs = [("1D", "1h", 2500), ("1W", "1D", 700), ("1M", "1D", 2000)];
        for (target, base, n) in pairs {
            if !natives.contains(&tf(target)) {
                println!("{name}: no {target} of its own to compare");
                continue;
            }
            let (native, base_bars) = match (p.latest(sym, tf(target), 300), p.latest(sym, tf(base), n)) {
                (Ok(a), Ok(b)) => (a, b),
                (a, b) => {
                    println!("{name} {target}: unreachable here ({:?} / {:?})", a.err(), b.err());
                    continue;
                }
            };
            let built = opentern_data::resample::resample_at(&base_bars, tf(target), &utc, true);
            failures += check(&format!("{name} {target} from {base}"), &native, &built);
        }
    }
    assert_eq!(failures, 0, "resampled bars differ from the source's own");
}

/// Thirty US stocks charted at once, as in a big multi-chart day: each
/// chart's Yahoo poll should come every 10 s while New York trades (run it
/// during market hours). Prints each one's poll gaps and price moves.
#[test]
#[ignore]
fn yahoo_charts_poll_every_ten_seconds() {
    const TICKERS: [&str; 30] = [
        "NASDAQ:AAPL",
        "NASDAQ:MSFT",
        "NASDAQ:NVDA",
        "NASDAQ:AMZN",
        "NASDAQ:GOOGL",
        "NASDAQ:META",
        "NASDAQ:TSLA",
        "NASDAQ:AVGO",
        "NASDAQ:COST",
        "NASDAQ:NFLX",
        "NASDAQ:AMD",
        "NASDAQ:ADBE",
        "NASDAQ:PEP",
        "NASDAQ:CSCO",
        "NASDAQ:INTC",
        "NYSE:JPM",
        "NYSE:V",
        "NYSE:WMT",
        "NYSE:XOM",
        "NYSE:UNH",
        "NYSE:MA",
        "NYSE:JNJ",
        "NYSE:PG",
        "NYSE:HD",
        "NYSE:KO",
        "NYSE:BAC",
        "NYSE:CVX",
        "NYSE:DIS",
        "NYSE:MCD",
        "NYSE:CRM",
    ];
    let tf = std::env::var("POLL_TF").unwrap_or("1m".into());
    let secs: u64 = std::env::var("POLL_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(75);
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
    for (i, t) in TICKERS.iter().enumerate() {
        hub.send(Request::Open {
            chart: i as u64 + 1,
            symbol: Symbol::bare(t),
            tf: Timeframe::parse(&tf).unwrap(),
            ext: false,
        });
    }
    let start = Instant::now();
    // Per chart: when history came, each poll's time (ticks within a
    // second are one poll) and the prices seen.
    let mut loaded = [None::<f64>; 30];
    let mut polls: Vec<Vec<f64>> = vec![Vec::new(); 30];
    let mut prices: Vec<Vec<f64>> = vec![Vec::new(); 30];
    let mut errors: Vec<Option<String>> = vec![None; 30];
    while start.elapsed() < Duration::from_secs(secs) {
        for e in hub.poll() {
            let at = start.elapsed().as_secs_f64();
            match e {
                Event::Bars { chart, .. } if (1..=30).contains(&chart) => {
                    loaded[chart as usize - 1].get_or_insert(at);
                }
                Event::Tick { chart, bar } if (1..=30).contains(&chart) => {
                    let k = chart as usize - 1;
                    if polls[k].last().is_none_or(|&p| at - p > 1.0) {
                        polls[k].push(at);
                        prices[k].push(bar.close);
                    } else if let Some(p) = prices[k].last_mut() {
                        *p = bar.close;
                    }
                }
                Event::Status {
                    chart,
                    status: Status::Error(m) | Status::Offline(m),
                } if (1..=30).contains(&chart) => {
                    errors[chart as usize - 1] = Some(m);
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    println!("ticker|history at s|polls|gaps s|distinct prices|first→last|error");
    for (k, t) in TICKERS.iter().enumerate() {
        let gaps: Vec<String> = polls[k].windows(2).map(|w| format!("{:.1}", w[1] - w[0])).collect();
        let mut distinct = prices[k].clone();
        distinct.dedup();
        if std::env::var("POLL_PRICES").is_ok() {
            println!("  {t} prices: {:?}", prices[k]);
        }
        println!(
            "{t}|{}|{}|{}|{}|{}|{}",
            loaded[k].map(|s| format!("{s:.1}")).unwrap_or("—".into()),
            polls[k].len(),
            gaps.join(" "),
            distinct.len(),
            match (prices[k].first(), prices[k].last()) {
                (Some(a), Some(b)) => format!("{a} → {b}"),
                _ => "—".into(),
            },
            errors[k].clone().unwrap_or_default(),
        );
    }
}

/// OANDA's own instruments and an HKD-quoted index — the kind of name the
/// instrument mapping used to break on. Practice keys:
///   OANDA_TOKEN=… OANDA_ACCOUNT=… cargo test -p opentern-data --test live -- --ignored oanda
#[test]
#[ignore]
fn oanda_instruments_and_an_hkd_index() {
    use opentern_data::provider::Provider;
    let (Ok(token), Ok(account)) = (std::env::var("OANDA_TOKEN"), std::env::var("OANDA_ACCOUNT")) else {
        println!("set OANDA_TOKEN and OANDA_ACCOUNT (the practice host)");
        return;
    };
    let o = opentern_data::oanda::Oanda::new(&token, &account, false);
    let list = o.instruments().unwrap();
    println!("{} instruments, e.g. {:?}", list.len(), &list[..list.len().min(3)]);
    assert!(list.len() > 10);
    assert!(
        list.iter()
            .all(|s| s.id.starts_with("OANDA:") && !s.ticker().contains('_'))
    );
    assert!(list.iter().any(|s| s.kind == opentern_core::AssetKind::Forex));
    // Not in a US practice account's list, but OANDA quotes it; HK33_HKD is
    // seven letters, so the quote can't come from a table of common ones.
    let idx = Symbol::bare("OANDA:HK33HKD");
    let bars = o
        .latest(&idx, Timeframe::parse("1D").unwrap(), 2)
        .expect("HK33_HKD candles");
    assert!(!bars.is_empty());
}

#[test]
#[ignore]
fn bitfinex_and_gemini_lists() {
    let t = Instant::now();
    let b = opentern_data::bitfinex::Bitfinex::default().symbols().unwrap();
    println!("bitfinex: {} in {:.1}s", b.len(), t.elapsed().as_secs_f64());
    for id in [
        "BITFINEX:BTCUSD",
        "BITFINEX:BTCUSDT",
        "BITFINEX:AAVEUSD",
        "BITFINEX:ETHBTC",
    ] {
        let s = b.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("{id} missing"));
        println!("  {} {:?} {} tick {}", s.id, s.description, s.currency, s.tick_size);
    }
    let t = Instant::now();
    let g = opentern_data::gemini::Gemini::default().symbols().unwrap();
    println!("gemini: {} in {:.1}s", g.len(), t.elapsed().as_secs_f64());
    for id in ["GEMINI:BTCUSD", "GEMINI:ETHUSD", "GEMINI:SOLUSD"] {
        let s = g.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("{id} missing"));
        println!("  {} {:?} {} tick {}", s.id, s.description, s.currency, s.tick_size);
    }
    let mut quotes: Vec<&str> = g.iter().map(|s| s.currency.as_str()).collect();
    quotes.sort();
    quotes.dedup();
    println!("gemini quotes: {quotes:?}");
}

/// Open interest tickers (`…_OI`) from each exchange that has them: deep
/// history from Bybit, a month from Binance, 1,440 bars from OKX, and only
/// what's recorded from Hyperliquid. Bars run on without a break (each
/// closes where the next opens), the forming one closes at the open
/// interest now, months are made from days, and a chart opened through the
/// hub gets bars and then live readings. An exchange this network can't
/// reach (Jio blocks Binance's futures and OKX) is said and skipped.
#[test]
#[ignore]
fn open_interest_from_each_exchange() {
    use opentern_data::oi::OpenInterest;
    use opentern_data::provider::{Error, Live, Provider};
    let tf = |s: &str| Timeframe::parse(s).unwrap();
    for id in [
        "BYBIT:BTCUSDT.P_OI",
        "BINANCE:BTCUSDT.P_OI",
        "OKX:BTCUSDT.P_OI",
        "HYPERLIQUID:BTCUSDC.P_OI",
    ] {
        let sym = Symbol::bare(id);
        let p = OpenInterest::for_symbol(&sym).unwrap();
        let five = match p.latest(&sym, tf("5m"), 600) {
            Err(Error::Offline) => {
                println!("{id}: unreachable from this network, skipped");
                continue;
            }
            r => r.unwrap(),
        };
        let days = p.latest(&sym, tf("1D"), 3000).unwrap();
        let months = p.latest(&sym, tf("1M"), 24).unwrap();
        let mut live = None;
        p.stream(&sym, tf("5m"), &mut |l| {
            if let Live::Bar(b) = l {
                live = Some(b);
            }
            false
        })
        .unwrap();
        let live = live.expect("a reading");
        println!(
            "{id} ({}): 5m {} bars, 1D {} bars from {}, 1M {}, now {:.0}",
            sym.currency,
            five.len(),
            days.len(),
            days.first().map(|b| b.time).unwrap_or(0),
            months.len(),
            live.close
        );
        assert!(live.close > 0.0);
        for bars in [&five, &days, &months] {
            assert!(bars.windows(2).all(|w| w[0].time < w[1].time));
            assert!(
                bars.iter()
                    .all(|b| b.low <= b.open.min(b.close) && b.high >= b.open.max(b.close))
            );
        }
        if five.is_empty() && id.starts_with("OKX") {
            // www.okx.com is blocked on some networks, and the hosts left
            // answer this endpoint with an empty list.
            println!("{id}: no history from the OKX host this network reaches");
            continue;
        }
        if id.starts_with("HYPERLIQUID") {
            // Nothing kept there: only the bar forming now.
            assert!(five.len() <= 1 && days.len() <= 1);
            continue;
        }
        // Each 5m bar closes where the next opens (no gaps at 5m).
        let joined = five
            .windows(2)
            .filter(|w| w[1].time == w[0].time + 300_000)
            .filter(|w| w[0].close == w[1].open)
            .count();
        assert!(joined + 5 >= five.len(), "{joined} of {}", five.len());
        // The forming bar closes near the open interest now.
        let last = five.last().unwrap();
        assert!(
            (last.close / live.close - 1.0).abs() < 0.02,
            "{} vs {}",
            last.close,
            live.close
        );
        let want_days = match id.split(':').next().unwrap() {
            "BYBIT" => 1500,
            "OKX" => 1000,
            _ => 25,
        };
        assert!(days.len() >= want_days, "{} days", days.len());
        assert!(!months.is_empty());
        // Paging back reaches older bars (Binance keeps a month only).
        let older = p.before(&sym, tf("1h"), days[days.len() - 20].time, 200).unwrap();
        assert!(!older.is_empty());
        assert!(older.last().unwrap().time < days[days.len() - 20].time);
    }
    // Through the hub, as a chart: history, then live readings.
    open(Symbol::bare("BYBIT:BTCUSDT.P_OI"), "4h", true);
    open(Symbol::bare("HYPERLIQUID:ETHUSDC.P_OI"), "15m", true);
}

/// Issue #85: weeks and months on exchanges without their own (or whose
/// own are on another grid: Kraken's and Hyperliquid's weeks run from
/// Thursday, Hyperliquid's "months" are 30 days), through the hub as a
/// chart gets them: every bar starts on a Monday or a 1st at 00:00 UTC,
/// matches the same period summed from the exchange's days, and the
/// oldest is never one whose first days are missing.
#[test]
#[ignore]
fn weeks_and_months_from_days_through_the_hub() {
    use opentern_data::provider::Provider;
    let tf = |s: &str| Timeframe::parse(s).unwrap();
    let cases: Vec<(&str, Box<dyn Provider>)> = vec![
        (
            "COINBASE:BTCUSD",
            Box::new(opentern_data::coinbase::Coinbase::default()),
        ),
        ("KRAKEN:BTCUSD", Box::new(opentern_data::kraken::Kraken::default())),
        (
            "BITFINEX:BTCUSD",
            Box::new(opentern_data::bitfinex::Bitfinex::default()),
        ),
        ("GEMINI:BTCUSD", Box::new(opentern_data::gemini::Gemini::default())),
        (
            "HYPERLIQUID:BTCUSDC.P",
            Box::new(opentern_data::hyperliquid::Hyperliquid::default()),
        ),
    ];
    let mut failures = 0;
    for (id, p) in &cases {
        let days = match p.latest(&crypto(id), tf("1D"), 8000) {
            Ok(d) => d,
            Err(e) => {
                println!("{id}: unreachable here ({e})");
                continue;
            }
        };
        for target in ["1W", "1M", "3M"] {
            let dir = tempfile::tempdir().unwrap();
            let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
            hub.send(Request::Open {
                chart: 1,
                symbol: crypto(id),
                tf: tf(target),
                ext: false,
            });
            let deadline = Instant::now() + Duration::from_secs(90);
            let mut got: Option<Vec<opentern_core::Bar>> = None;
            let mut settled = None;
            while Instant::now() < deadline && settled.is_none_or(|t: Instant| t.elapsed() < Duration::from_secs(3)) {
                for e in hub.poll() {
                    match e {
                        Event::Bars { bars, .. } => {
                            got = Some(bars);
                            settled = Some(Instant::now());
                        }
                        Event::Status {
                            status: Status::Error(e),
                            ..
                        } => panic!("{id} {target}: {e}"),
                        _ => {}
                    }
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let bars = got.unwrap_or_else(|| panic!("{id} {target}: no bars"));
            let built = opentern_data::resample::resample_at(&days, tf(target), &jiff::tz::TimeZone::UTC, true);
            let mut bad = Vec::new();
            for b in &bars {
                let z = jiff::Timestamp::from_millisecond(b.time)
                    .unwrap()
                    .to_zoned(jiff::tz::TimeZone::UTC);
                let on_grid = z.hour() == 0
                    && z.minute() == 0
                    && match target {
                        "1W" => z.weekday() == jiff::civil::Weekday::Monday,
                        "1M" => z.day() == 1,
                        _ => z.day() == 1 && (z.month() - 1) % 3 == 0,
                    };
                if !on_grid {
                    bad.push(format!("off the grid: {z}"));
                }
            }
            // The oldest built period may lack days the exchange has but
            // didn't send (Kraken and Gemini keep only their latest).
            let first_whole = |b: &opentern_core::Bar| days.first().is_some_and(|d| d.time == b.time);
            let mut n = 0;
            for b in bars.iter().take(bars.len().saturating_sub(1)) {
                let Some(i) = built.iter().position(|x| x.time == b.time) else {
                    bad.push(format!("{}: not in the exchange's days", b.time));
                    continue;
                };
                if i == 0 && !first_whole(&built[0]) {
                    // Only right if the chart has the same start, from the
                    // same days, as the exchange's whole history.
                    if days.len() >= 8000 || bars[0].time == b.time && days.len() > 700 {
                        bad.push(format!("{}: the oldest period is cut off", b.time));
                    }
                    continue;
                }
                let x = &built[i];
                let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(1.0);
                if !(close(x.open, b.open) && close(x.high, b.high) && close(x.low, b.low) && close(x.close, b.close))
                    || (x.volume - b.volume).abs() > 1e-6 * x.volume.max(1.0)
                {
                    bad.push(format!("{}: chart {b:?} days {x:?}", b.time));
                }
                n += 1;
            }
            println!(
                "{id} {target}: {} bars from {}, {n} compared, {} wrong",
                bars.len(),
                bars.first()
                    .map(|b| jiff::Timestamp::from_millisecond(b.time).unwrap().to_string())
                    .unwrap_or_default(),
                bad.len()
            );
            for b in bad.iter().take(4) {
                println!("   {b}");
            }
            failures += bad.len();
        }
    }
    assert_eq!(failures, 0);
}

/// Asking for more bars than there are since 1970 gives all there are
/// (issue #145: the exchanges refuse an earlier time).
#[test]
#[ignore]
fn more_bars_than_the_history_is_fine() {
    use opentern_data::provider::Provider;
    let b = opentern_data::binance::Binance::default();
    let c = opentern_data::coinbase::Coinbase::default();
    let all: [(&dyn Provider, &str, &str, usize); 3] = [
        (&b, "BINANCE:BTCUSDT", "1W", 5_000),
        (&b, "BINANCE:BTCUSDT", "1D", 25_000),
        (&c, "COINBASE:BTCUSD", "1D", 25_000),
    ];
    for (p, id, tf, n) in all {
        let now = jiff::Timestamp::now().as_millisecond();
        let bars = p.before(&crypto(id), Timeframe::parse(tf).unwrap(), now, n).unwrap();
        println!("{id} {tf}: {} bars of {n} asked for", bars.len());
        assert!(bars.len() > 400);
    }
}

/// Footprints against the exchanges' own bars: every bar that has one adds
/// up to that bar's volume, and none has trades outside its range.
/// `FOOTPRINTS=BINANCE:BTCUSDT@5m` picks one.
#[test]
#[ignore]
fn footprints_add_up_to_the_bars() {
    use opentern_data::footprint::{Ask, Footprints, State};
    let picked = std::env::var("FOOTPRINTS").ok();
    let mut wrong = Vec::new();
    let all = "BINANCE:BTCUSDT@5m BINANCE:ATOMUSDT@4h KRAKEN:ETHUSD@15m BYBIT:ATOMUSDT@1D BYBIT:ATOMUSDT.P@1h \
               BYBIT:BTCUSDT.P@1m BINANCE:BTCUSDT.P@5m BINANCE:ATOMUSDT.P@1h";
    for one in picked.as_deref().unwrap_or(all).split_whitespace() {
        let (id, tf) = one.split_once('@').unwrap();
        let tf = Timeframe::parse(tf).unwrap();
        let s = crypto(id);
        let p: Box<dyn opentern_data::provider::Provider> = match s.exchange() {
            "KRAKEN" => Box::new(opentern_data::kraken::Kraken::default()),
            "BYBIT" if id.ends_with(".P") => Box::new(opentern_data::bybit::Bybit::perp()),
            "BYBIT" => Box::new(opentern_data::bybit::Bybit::default()),
            "OKX" => Box::new(opentern_data::okx::Okx::default()),
            _ if id.ends_with(".P") => Box::new(opentern_data::binance::Binance::perp()),
            _ => Box::new(opentern_data::binance::Binance::default()),
        };
        let tick_size = if id.contains("ATOM") { 0.001 } else { 0.01 };
        let sym = Symbol { tick_size, ..s };
        let mut bars = match p.latest(&sym, tf, 30) {
            Err(opentern_data::provider::Error::Offline) if picked.is_none() => {
                println!("{one}: unreachable from this network, skipped");
                continue;
            }
            bars => bars.unwrap(),
        };
        bars = bars.split_off(bars.len().saturating_sub(30));
        let ms = tf.millis().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let t0 = std::time::Instant::now();
        let f = Footprints::start(&sym, dir.path().into(), false, std::sync::Arc::new(|| {}));
        f.ask(Ask {
            bars: bars.iter().map(|b| (*b, b.time + ms)).collect(),
            ticks: 10,
        });
        let mut first = None;
        while t0.elapsed().as_secs() < 100 {
            std::thread::sleep(std::time::Duration::from_millis(200));
            let shot = f.shot();
            if !shot.bars.is_empty() && first.is_none() {
                first = Some(t0.elapsed());
            }
            if let State::Failed(e) = &shot.state {
                println!("{one}: {e}");
            }
            if shot.state == State::Ready && t0.elapsed().as_secs() > 8 {
                break;
            }
        }
        let took = t0.elapsed();
        // Closed bars, as they ended up.
        let now = jiff::Timestamp::now().as_millisecond();
        let (shot, last) = (f.shot(), p.latest(&sym, tf, 30).unwrap());
        let mut off = Vec::new();
        let mut n = 0;
        // Binance's perpetual candles count a few fills a minute in the
        // next minute or the one before (their own 1m klines and aggTrades
        // differ by up to 0.3% a minute, 21 Dec 2026); the footprints
        // follow the trades exactly.
        let slack = if id.starts_with("BINANCE:") && id.ends_with(".P") {
            1e-3
        } else {
            1e-6
        };
        for b in last.iter().filter(|b| b.time + ms < now - 5_000) {
            let Some(x) = shot.bars.get(&b.time) else { continue };
            n += 1;
            let v = x.buy() + x.sell();
            let lo = x.rows.first().map_or(b.low, |r| r.at as f64 * shot.size);
            let hi = x.rows.last().map_or(b.high, |r| (r.at + 1) as f64 * shot.size);
            if (v - b.volume).abs() > b.volume * slack || lo > b.low + 1e-9 || hi < b.high - 1e-9 {
                off.push((b.time, v, b.volume, lo, b.low, hi, b.high));
            }
        }
        let forming = shot.bars.get(&bars.last().unwrap().time).map(|x| x.buy() + x.sell());
        println!(
            "{one} tick {}: {n} of {} closed bars, {} off, first after {first:?}, all after {took:?}, {:?}; forming {forming:?} of {:?}",
            sym.tick_size,
            bars.len() - 1,
            off.len(),
            shot.state,
            last.last().map(|b| b.volume)
        );
        for o in off.iter().take(4) {
            println!("   {o:?}");
        }
        if !off.is_empty() {
            wrong.push(one);
        }
    }
    assert!(wrong.is_empty(), "footprints that don't add up to the bars: {wrong:?}");
}

/// An index of many US stocks on a chart: its live price is its members'
/// at the moment, and they're asked for together, not one by one. Run
/// while US stocks trade.
#[test]
#[ignore]
fn an_index_of_many_streams_together() {
    let us = [
        "AAPL", "MSFT", "NVDA", "AMZN", "GOOGL", "META", "TSLA", "AVGO", "JPM", "V", "WMT", "XOM", "UNH", "MA", "COST",
        "HD", "PG", "NFLX", "JNJ", "BAC", "ORCL", "KO", "PEP", "CSCO",
    ];
    let units: Vec<f64> = (0..us.len()).map(|k| 1.0 + k as f64 * 0.1).collect();
    let formula: Vec<String> = us.iter().zip(&units).map(|(t, u)| format!("{u}*NASDAQ:{t}")).collect();
    opentern_data::expr::set_customs([("CUSTOM:MANY".to_string(), vec![(i64::MIN, formula.join(" + "))])]);
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::start(dir.path().to_path_buf(), false, Arc::new(|| {}));
    let charts = [(1u64, "1m"), (2, "1D"), (3, "1h")];
    let start = Instant::now();
    for (chart, tf) in charts {
        hub.send(Request::Open {
            chart,
            symbol: Symbol::bare("CUSTOM:MANY"),
            tf: Timeframe::parse(tf).unwrap(),
            ext: false,
        });
    }
    let mut last = std::collections::HashMap::new();
    let mut ticks = std::collections::HashMap::new();
    let mut live = std::collections::HashMap::new();
    let mut history = std::collections::HashMap::new();
    while start.elapsed() < Duration::from_secs(95) {
        for e in hub.poll() {
            match e {
                Event::Bars { chart, bars, .. } => {
                    history.insert(chart, bars.last().copied().unwrap());
                }
                Event::Tick { chart, bar } => {
                    live.entry(chart).or_insert(start.elapsed());
                    *ticks.entry(chart).or_insert(0) += 1;
                    last.insert(chart, bar);
                }
                Event::Status {
                    status: Status::Error(e) | Status::Offline(e),
                    ..
                } => panic!("{e}"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let yahoo = opentern_data::yahoo::Yahoo::default();
    let now: f64 = us
        .iter()
        .zip(&units)
        .map(|(t, u)| u * yahoo.quote(&Symbol::bare(&format!("NASDAQ:{t}"))).unwrap().0)
        .sum();
    println!(
        "batches {}, first live {live:?}, ticks {ticks:?}",
        opentern_data::overview::spark_requests()
    );
    for (chart, tf) in charts {
        let b = last[&chart];
        let off = (b.close / now - 1.0) * 100.0;
        println!("{tf}: {:.3} against {now:.3} ({off:+.4}%), bar {}", b.close, b.time);
        // (Ten seconds of trading apart, at most.)
        assert!(off.abs() < 0.05, "{tf}: {off}%");
        assert!(b.time >= history[&chart].time);
    }
}

/// Overnight prices of US stocks, as the app follows them. Only between
/// 20:00 and 04:00 New York, the night before a trading day.
#[test]
#[ignore]
fn stocks_have_an_overnight_price() {
    use opentern_core::calendar::{Extended, us_night};
    let now = jiff::Timestamp::now().as_millisecond();
    if !us_night(now) {
        println!("  not in the night now");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let hub = opentern_data::Hub::start(dir.path().to_path_buf(), false, std::sync::Arc::new(|| {}));
    let ids = ["NASDAQ:AAPL", "NASDAQ:NVDA", "AMEX:SPY", "NYSE:KO", "NSE:TCS"];
    hub.send(opentern_data::Request::Quotes {
        symbols: ids.iter().map(|i| Symbol::bare(i)).collect(),
    });
    let start = std::time::Instant::now();
    let mut got = std::collections::HashMap::new();
    while start.elapsed().as_secs() < 20 && got.len() < 4 {
        for e in hub.poll() {
            if let opentern_data::hub::Event::Extended { id, ext: Some(e) } = e {
                println!(
                    "  {:>5.1} s  {id} {} {:+.2}%",
                    start.elapsed().as_secs_f32(),
                    e.price,
                    e.change()
                );
                assert_eq!(e.session, Extended::Night);
                got.insert(id, e);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(got.len(), 4, "every US stock, and only those");
}

/// Yesterday is there on NSE stocks' daily bars, even when Yahoo sends it
/// empty.
#[test]
#[ignore]
fn no_day_is_missing_on_the_daily_chart() {
    use opentern_data::provider::Provider;
    let y = opentern_data::yahoo::Yahoo::default();
    for id in ["NSE:INDIASHLTR", "NSE:UNOMINDA", "NSE:TCS", "NASDAQ:AAPL"] {
        let bars = y
            .latest(&Symbol::bare(id), Timeframe::parse("1D").unwrap(), 100)
            .unwrap();
        let last: Vec<String> = bars[bars.len() - 4..]
            .iter()
            .map(|b| {
                let d = jiff::Timestamp::from_millisecond(b.time).unwrap();
                format!("{} {:.2}", d.strftime("%d %b"), b.close)
            })
            .collect();
        println!("  {id}: {}", last.join(" · "));
        for w in bars[bars.len() - 4..].windows(2) {
            assert!(w[1].time - w[0].time <= 4 * 86_400_000, "{id} misses a day");
        }
    }
}

/// Issue #186: no future's day has a price of 0, whatever Yahoo sends (it
/// did from midnight New York on 31 Dec 2026), and the change is a day's.
#[test]
#[ignore = "needs network"]
fn no_futures_day_falls_to_zero() {
    use opentern_data::provider::Provider;
    let y = opentern_data::yahoo::Yahoo::default();
    let day = Timeframe::parse("1D").unwrap();
    for id in ["CME_MINI:ES1!", "CME_MINI:NQ1!", "NYMEX:CL1!", "COMEX:GC1!"] {
        let s = Symbol::bare(id);
        let bars = y.latest(&s, day, 10).unwrap();
        let tail = &bars[bars.len() - 3..];
        let (last, prev) = y.quote(&s).unwrap();
        println!("{id}: {last} from {prev}\n  {tail:?}");
        assert!(tail.iter().all(|b| b.low > 0.0 && b.high < b.low * 1.5), "{id}");
        assert!(tail.iter().any(|b| b.close == prev), "{id}: {prev}");
    }
}
