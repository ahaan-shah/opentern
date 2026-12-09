use super::venues::*;
use super::*;

fn st() -> State {
    State::new()
}

#[test]
fn levels_note_their_changes_and_snapshots_start_again() {
    let mut s = st();
    s.replace(&[(100.0, 2.0)], &[(101.0, 1.0)]);
    s.set(true, 100.0, 3.5);
    s.set(true, 99.0, 1.0);
    s.set(false, 101.0, 0.0);
    assert_eq!(s.bids.len(), 2);
    assert!(s.asks.is_empty(), "0 removes a level");
    let snap = s.snapshot();
    let open = snap.slices.last().unwrap();
    assert_eq!(open.book[&(true, 100f64.to_bits())], 1.5);
    assert_eq!(open.book[&(true, 99f64.to_bits())], 1.0);
    assert_eq!(open.book[&(false, 101f64.to_bits())], -1.0);
    // A new snapshot isn't a change: what came before can't be compared.
    s.replace(&[(100.0, 9.0)], &[]);
    assert!(s.snapshot().slices.last().unwrap().book.is_empty());
    // Bad numbers are ignored.
    s.set(true, f64::NAN, 1.0);
    s.set(true, 98.0, -1.0);
    assert_eq!(s.bids.len(), 1);
}

#[test]
fn seconds_roll_and_old_ones_go() {
    let mut s = st();
    let t0 = s.open.sec * 1000;
    s.set(true, 10.0, 1.0);
    s.tick(t0 + 1000);
    s.set(true, 10.0, 3.0);
    let snap = s.snapshot();
    assert_eq!(snap.slices.len(), 2);
    assert_eq!(snap.slices[0].book[&(true, 10f64.to_bits())], 1.0);
    assert_eq!(snap.slices[1].book[&(true, 10f64.to_bits())], 2.0);
    s.tick(t0 + (KEEP_SECS + 3) * 1000);
    assert!(s.snapshot().slices.iter().all(|x| x.sec >= s.open.sec - KEEP_SECS));
}

#[test]
fn trades_add_up_by_aggressor_and_reset() {
    let mut s = st();
    let now = provider::now_ms();
    let t = |price, qty, side| Trade {
        time: now,
        price,
        qty,
        side,
    };
    s.trade(t(100.0, 0.5, Some(Side::Buy)));
    s.trade(t(100.0, 0.25, Some(Side::Buy)));
    s.trade(t(99.5, 0.004, Some(Side::Sell)));
    s.trade(t(99.5, 1.0, None));
    let snap = s.snapshot();
    assert_eq!(snap.traded[&100f64.to_bits()].bought, 0.75);
    assert_eq!(snap.traded[&99.5f64.to_bits()].sold, 0.004);
    assert_eq!(
        snap.traded[&99.5f64.to_bits()].bought,
        0.0,
        "unknown side isn't counted as either"
    );
    assert_eq!(snap.last.unwrap().price, 99.5);
    // A trade from before the feed started only sets the last price.
    s.trade(Trade {
        time: now - 60_000,
        ..t(98.0, 5.0, Some(Side::Sell))
    });
    assert!(!s.snapshot().traded.contains_key(&98f64.to_bits()));
    s.reset_traded();
    let snap = s.snapshot();
    assert!(snap.traded.is_empty());
    assert!(snap.slices.iter().all(|x| x.trades.is_empty()));
}

fn depth(first: u64, last: u64, prev: Option<u64>) -> Depth {
    Depth {
        first,
        last,
        prev,
        bids: vec![],
        asks: vec![],
    }
}

#[test]
fn binance_spot_update_ids() {
    let mut q = BinanceSeq {
        perp: false,
        id: 100,
        started: false,
    };
    assert_eq!(q.accept(&depth(90, 100, None)), Accept::Skip, "already in the snapshot");
    assert_eq!(q.accept(&depth(95, 105, None)), Accept::Apply, "straddles the snapshot");
    assert_eq!(q.accept(&depth(106, 110, None)), Accept::Apply);
    assert_eq!(q.accept(&depth(112, 115, None)), Accept::Gap, "111 is missing");
}

#[test]
fn binance_perp_update_ids() {
    let mut q = BinanceSeq {
        perp: true,
        id: 100,
        started: false,
    };
    assert_eq!(q.accept(&depth(80, 99, Some(79))), Accept::Skip);
    assert_eq!(
        q.accept(&depth(101, 104, Some(99))),
        Accept::Gap,
        "must straddle the snapshot"
    );
    let mut q = BinanceSeq {
        perp: true,
        id: 100,
        started: false,
    };
    assert_eq!(q.accept(&depth(98, 103, Some(97))), Accept::Apply);
    assert_eq!(q.accept(&depth(104, 108, Some(103))), Accept::Apply);
    assert_eq!(
        q.accept(&depth(110, 112, Some(109))),
        Accept::Gap,
        "pu must be the last u"
    );
}

#[test]
fn binance_trades_read_the_maker_flag() {
    let v = serde_json::json!({"e":"trade","T":1,"p":"10","q":"0.5","m":true});
    assert_eq!(
        binance_trade(&v).unwrap().side,
        Some(Side::Sell),
        "the buyer made, so a seller took"
    );
    let v = serde_json::json!({"e":"aggTrade","T":1,"p":"10","q":"0.5","m":false});
    assert_eq!(binance_trade(&v).unwrap().side, Some(Side::Buy));
}

#[test]
fn bybit_deltas_follow_on() {
    let mut s = st();
    let mut last = None;
    let delta = |u| serde_json::json!({"type":"delta","data":{"u":u,"b":[["10","1"]],"a":[]}});
    assert!(matches!(bybit_book(&delta(4), &mut last, &mut s).unwrap(), Flow::Ok));
    assert!(s.bids.is_empty(), "nothing before the snapshot");
    let snap = serde_json::json!({"type":"snapshot","data":{"u":5,"b":[["10","2"]],"a":[["11","1"]]}});
    bybit_book(&snap, &mut last, &mut s).unwrap();
    assert_eq!(s.status, Status::Live);
    assert!(matches!(bybit_book(&delta(6), &mut last, &mut s).unwrap(), Flow::Ok));
    assert_eq!(s.bids[&10f64.to_bits()], 1.0);
    assert!(matches!(
        bybit_book(&delta(8), &mut last, &mut s).unwrap(),
        Flow::Resync(_)
    ));
}

#[test]
fn okx_sequence_and_checksum() {
    let mut s = st();
    let mut o = Okx::new("BTC-USDT".into());
    let snap = |sum: i64| {
        serde_json::json!({"arg":{"channel":"books"},"action":"snapshot","data":[{
        "bids":[["100.5","2","0","1"],["100.1","0.004","0","1"]],"asks":[["101","1.25","0","1"]],
        "seqId":10,"prevSeqId":-1,"checksum":sum}]})
    };
    // The checksum string, as OKX builds it: bid, ask, bid, …
    let want = crc32fast::hash(b"100.5:2:101:1.25:100.1:0.004") as i32 as i64;
    assert!(matches!(o.on_book(&snap(want + 1), &mut s), Flow::Resync(_)));
    let mut o = Okx::new("BTC-USDT".into());
    assert!(matches!(o.on_book(&snap(want), &mut s), Flow::Ok));
    assert_eq!(s.status, Status::Live);
    let upd = |prev: i64, seq: i64| {
        serde_json::json!({"arg":{"channel":"books"},"action":"update","data":[{
        "bids":[["100.1","0","0","0"]],"asks":[],"seqId":seq,"prevSeqId":prev}]})
    };
    assert!(matches!(o.on_book(&upd(10, 11), &mut s), Flow::Ok));
    assert!(!s.bids.contains_key(&100.1f64.to_bits()));
    assert!(
        matches!(o.on_book(&upd(12, 13), &mut s), Flow::Resync(_)),
        "11 → 12 is missing"
    );
}

#[test]
fn okx_perpetuals_count_coins_not_contracts() {
    let mut s = st();
    // BTC-USDT-SWAP: 0.01 BTC a contract.
    let mut o = Okx::swap_sized("BTC-USDT-SWAP".into(), 0.01);
    let snap = |sum: i64| {
        serde_json::json!({"arg":{"channel":"books"},"action":"snapshot","data":[{
        "bids":[["100.5","250","0","1"]],"asks":[["101","40","0","1"]],
        "seqId":10,"prevSeqId":-1,"checksum":sum}]})
    };
    // The checksum is over what OKX sent: contracts.
    let want = crc32fast::hash(b"100.5:250:101:40") as i32 as i64;
    assert!(matches!(o.on_book(&snap(want), &mut s), Flow::Ok));
    assert_eq!(s.bids.get(&100.5f64.to_bits()), Some(&2.5));
    assert_eq!(s.asks.get(&101f64.to_bits()), Some(&0.4));
    let now = jiff::Timestamp::now().as_millisecond();
    let trade = serde_json::json!({"arg":{"channel":"trades"},"data":[
        {"px":"101","sz":"30","side":"buy","ts":now.to_string()}]});
    o.on_text(&trade.to_string(), &mut s).unwrap();
    assert_eq!(s.snapshot().traded[&101f64.to_bits()].bought, 0.3);
}

#[test]
fn coinbase_sequence_and_maker_side() {
    let mut s = st();
    let mut c = Coinbase::for_test("BTC-USD");
    let l2 = serde_json::json!({"channel":"l2_data","sequence_num":0,"events":[{"type":"snapshot","updates":[
        {"side":"bid","price_level":"100","new_quantity":"1"},{"side":"offer","price_level":"101","new_quantity":"2"}]}]});
    c.on_message(&l2, &mut s).unwrap();
    assert_eq!((s.bids.len(), s.asks.len(), s.status.clone()), (1, 1, Status::Live));
    let now = jiff::Timestamp::now().to_string();
    let trades = serde_json::json!({"channel":"market_trades","sequence_num":1,"events":[
        {"type":"snapshot","trades":[{"price":"100","size":"9","side":"BUY","time":now}]},
        {"type":"update","trades":[{"price":"101","size":"0.5","side":"SELL","time":now}]}]});
    c.on_message(&trades, &mut s).unwrap();
    let snap = s.snapshot();
    assert!(
        !snap.traded.contains_key(&100f64.to_bits()),
        "the opening list isn't counted"
    );
    assert_eq!(
        snap.traded[&101f64.to_bits()].bought,
        0.5,
        "a SELL maker means a buyer took"
    );
    let gap = serde_json::json!({"channel":"heartbeats","sequence_num":3});
    assert!(matches!(c.on_message(&gap, &mut s).unwrap(), Flow::Resync(_)));
}

#[test]
fn kraken_checksum_and_depth() {
    let mut s = st();
    s.replace(&[(45283.5, 0.1), (45283.4, 1.3)], &[(45285.2, 0.001), (45286.4, 1.5)]);
    // Asks low → high, then bids high → low; digits only, no leading zeros.
    let text = [
        "452852",
        "100000",
        "452864",
        "150000000",
        "452835",
        "10000000",
        "452834",
        "130000000",
    ]
    .concat();
    let want = crc32fast::hash(text.as_bytes());
    assert_eq!(kraken_checksum(&s, 1, 8), want);
    for k in 0..20 {
        s.set(true, 100.0 + k as f64, 1.0);
    }
    s.truncate(10);
    assert_eq!(s.bids.len(), 10);
    assert!(s.bids.contains_key(&45283.5f64.to_bits()), "the best levels stay");
}

#[test]
fn whole_books_only_note_real_changes() {
    let mut s = st();
    s.replace(&[(100.0, 1.0), (99.0, 1.0), (98.0, 1.0)], &[(101.0, 1.0)]);
    // 98 is now outside the levels sent: it moved out of view, not pulled.
    s.refresh(&[(100.0, 2.0), (99.0, 1.0)], &[(101.0, 1.0)]);
    let snap = s.snapshot();
    let open = snap.slices.last().unwrap();
    assert_eq!(open.book.get(&(true, 100f64.to_bits())), Some(&1.0));
    assert!(!open.book.contains_key(&(true, 98f64.to_bits())));
    // 99 vanishing inside the levels sent was pulled.
    s.refresh(&[(100.0, 2.0), (98.5, 1.0)], &[(101.0, 1.0)]);
    assert_eq!(s.snapshot().slices.last().unwrap().book[&(true, 99f64.to_bits())], -1.0);
}

#[test]
fn markets_without_a_book_say_so() {
    let sym = |id: &str| Symbol::bare(id);
    assert!(matches!(
        venues::for_symbol(&sym("NASDAQ:AAPL")),
        Err(Unsupported::Market)
    ));
    // OKX's perpetuals count contracts: turned into coins.
    assert!(venues::for_symbol(&sym("OKX:BTCUSDT.P")).is_ok());
    assert!(venues::for_symbol(&sym("BINANCE:BTCUSDT")).is_ok());
}

#[test]
fn the_demo_feed_runs_and_stops() {
    let woke = Arc::new(AtomicU64::new(0));
    let w = woke.clone();
    let feed = Feed::start(
        &Symbol::bare("BINANCE:BTCUSDT"),
        true,
        60_000.0,
        Arc::new(move || {
            w.fetch_add(1, Ordering::Relaxed);
        }),
    );
    let t = Instant::now();
    while feed.snapshot().status != Status::Live && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(600));
    let snap = feed.snapshot();
    assert_eq!(snap.status, Status::Live);
    assert!(!snap.bids.is_empty() && !snap.asks.is_empty());
    assert!(snap.bids[0].0 < snap.asks[0].0, "not crossed");
    assert!(woke.load(Ordering::Relaxed) > 0);
}

/// Prints the first messages from a websocket (to look at a feed):
/// PROBE=host:port/path [PROBE_SUB=json] cargo test probe -- --ignored --nocapture
#[test]
#[ignore]
fn probe() {
    let Ok(at) = std::env::var("PROBE") else { return };
    let (hp, path) = at.split_at(at.find('/').unwrap());
    let (host, port) = hp.split_once(':').unwrap();
    let (mut ws, _tcp) = provider::websocket(host, port.parse().unwrap(), path).unwrap();
    if let Ok(sub) = std::env::var("PROBE_SUB") {
        for s in sub.split("|||") {
            provider::send_text(&mut ws, s).unwrap();
        }
    }
    let n: usize = std::env::var("PROBE_N").ok().and_then(|s| s.parse().ok()).unwrap_or(6);
    let mut alive = provider::Alive::default();
    let t = Instant::now();
    let mut got = 0;
    while got < n && t.elapsed() < Duration::from_secs(15) {
        if let Some(m) = provider::read_text(&mut ws, &mut alive).unwrap() {
            match std::env::var("PROBE_OUT") {
                Ok(dir) => std::fs::write(format!("{dir}/{got}.json"), &m).unwrap(),
                Err(_) => println!("{}", &m[..m.len().min(1500)]),
            }
            got += 1;
        }
    }
}

/// The same trades on Coinbase's Exchange feed (`matches`, where `side` is
/// documented as the maker's) and on Advanced Trade (`market_trades`):
/// do the two `side`s agree, trade by trade?
#[test]
#[ignore]
fn coinbase_sides_compared() {
    use std::collections::HashMap;
    let read = |host: &str, sub: &str, key: &'static str| {
        let (mut ws, _t) = provider::websocket(host, 443, "/").unwrap();
        for s in sub.split("|||") {
            provider::send_text(&mut ws, s).unwrap();
        }
        let mut alive = provider::Alive::default();
        let mut out: HashMap<u64, String> = HashMap::new();
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(20) {
            let Some(m) = provider::read_text(&mut ws, &mut alive).unwrap() else {
                continue;
            };
            let v: serde_json::Value = serde_json::from_str(&m).unwrap();
            if key == "match" && v["type"] == "match" {
                out.insert(
                    v["trade_id"].as_u64().unwrap(),
                    v["side"].as_str().unwrap().to_uppercase(),
                );
            }
            for ev in v["events"].as_array().into_iter().flatten() {
                for tr in ev["trades"].as_array().into_iter().flatten() {
                    let id = tr["trade_id"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
                    out.insert(id, tr["side"].as_str().unwrap_or("").to_string());
                }
            }
        }
        out
    };
    let a = std::thread::spawn(move || {
        read(
            "ws-feed.exchange.coinbase.com",
            r#"{"type":"subscribe","product_ids":["BTC-USD"],"channels":["matches"]}"#,
            "match",
        )
    });
    let b = read(
        "advanced-trade-ws.coinbase.com",
        r#"{"type":"subscribe","product_ids":["BTC-USD"],"channel":"market_trades"}"#,
        "at",
    );
    let a = a.join().unwrap();
    let (mut same, mut diff) = (0, 0);
    for (id, s) in &b {
        if let Some(m) = a.get(id) {
            if m == s { same += 1 } else { diff += 1 }
        }
    }
    println!(
        "exchange {} trades, advanced {} trades; same side {same}, opposite {diff}",
        a.len(),
        b.len()
    );
}

#[test]
fn bitfinex_book_trades_and_checksum() {
    let mut s = st();
    let mut b = Bitfinex::new("tBTCUSD".into());
    let ok = |b: &mut Bitfinex, s: &mut State, v: serde_json::Value| b.on_value(&v, s).unwrap();
    ok(
        &mut b,
        &mut s,
        serde_json::json!({"event":"subscribed","channel":"book","chanId":5}),
    );
    ok(
        &mut b,
        &mut s,
        serde_json::json!({"event":"subscribed","channel":"trades","chanId":6}),
    );
    ok(
        &mut b,
        &mut s,
        serde_json::json!([
            5,
            [
                [100.5, 1, 2.0],
                [100.0, 2, 0.0000004],
                [101.0, 1, -1.5],
                [102.0, 1, -3.0]
            ]
        ]),
    );
    assert_eq!(s.status, Status::Live);
    assert_eq!(s.bids.get(&100.0f64.to_bits()), Some(&0.0000004));
    assert_eq!(s.asks.get(&101.0f64.to_bits()), Some(&1.5));
    // The snapshot isn't a change.
    assert!(s.snapshot().slices.last().unwrap().book.is_empty());
    // count 0 removes; the amount's sign says the side.
    ok(&mut b, &mut s, serde_json::json!([5, [102.0, 0, -1]]));
    ok(&mut b, &mut s, serde_json::json!([5, [100.5, 1, 2.5]]));
    assert!(!s.asks.contains_key(&102.0f64.to_bits()));
    // Interleaved, asks negative, tiny amounts as JavaScript writes them.
    let want = crc32fast::hash(b"100.5:2.5:101:-1.5:100:4e-7") as i32 as i64;
    assert!(matches!(
        ok(&mut b, &mut s, serde_json::json!([5, "cs", want])),
        Flow::Ok
    ));
    assert!(matches!(
        ok(&mut b, &mut s, serde_json::json!([5, "cs", want + 1])),
        Flow::Resync(_)
    ));
    // A taker buy (positive amount), then a sell.
    let now = jiff::Timestamp::now().as_millisecond();
    ok(&mut b, &mut s, serde_json::json!([6, "te", [1, now, 0.25, 101.0]]));
    ok(&mut b, &mut s, serde_json::json!([6, "te", [2, now, -0.5, 100.5]]));
    let snap = s.snapshot();
    assert_eq!(snap.traded[&101f64.to_bits()].bought, 0.25);
    assert_eq!(snap.traded[&100.5f64.to_bits()].sold, 0.5);
    // A restart notice starts again.
    assert!(matches!(
        ok(&mut b, &mut s, serde_json::json!({"event":"info","code":20051})),
        Flow::Resync(_)
    ));
    assert_eq!(js_number(50653.0), "50653");
    assert_eq!(js_number(-0.0099112), "-0.0099112");
    assert_eq!(js_number(1.2e-7), "1.2e-7");
}

#[test]
fn gemini_book_trades_and_crossing() {
    let mut s = st();
    let mut g = Gemini::for_test("BTCUSD");
    let now = jiff::Timestamp::now().as_millisecond();
    let first = serde_json::json!({"type":"l2_updates","symbol":"BTCUSD","changes":[
        ["buy","100.5","2"],["buy","100","1"],["sell","101","1.5"]],
        "trades":[{"type":"trade","symbol":"BTCUSD","price":"100.7","quantity":"0.1","side":"buy","timestamp": now - 60_000}]});
    g.on_value(&first, &mut s).unwrap();
    assert_eq!(s.status, Status::Live);
    assert_eq!((s.bids.len(), s.asks.len()), (2, 1));
    assert!(s.snapshot().slices.last().unwrap().book.is_empty());
    assert_eq!(s.snapshot().last.map(|t| t.price), Some(100.7));
    let upd = serde_json::json!({"type":"l2_updates","symbol":"BTCUSD","changes":[["buy","100","0.0"]]});
    g.on_value(&upd, &mut s).unwrap();
    assert!(!s.bids.contains_key(&100f64.to_bits()));
    let t = serde_json::json!({"type":"trade","symbol":"BTCUSD","price":"101","quantity":"0.3","side":"buy","timestamp": now});
    g.on_value(&t, &mut s).unwrap();
    assert_eq!(s.snapshot().traded[&101f64.to_bits()].bought, 0.3);
    let cross = serde_json::json!({"type":"l2_updates","symbol":"BTCUSD","changes":[["buy","101.5","1"]]});
    assert!(matches!(g.on_value(&cross, &mut s).unwrap(), Flow::Resync(_)));
}
