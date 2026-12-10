use super::*;
use std::net::TcpListener;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use tungstenite::stream::MaybeTlsStream;

fn sym(id: &str) -> Symbol {
    Symbol::bare(id)
}

fn tick(key: &str, time: i64, close: f64, open: Option<f64>, trade: bool) -> Tick {
    Tick {
        key: key.into(),
        time,
        close,
        open,
        trade,
    }
}

const D: i64 = 20_000 * DAY;

#[test]
fn a_new_pair_is_asked_for_at_once_and_the_stream_wins_after() {
    let t0 = Instant::now();
    let mut b = Book::new(false);
    assert!(b.add(sym("BYBIT:BTCUSDT"), "BTCUSDT".into(), t0));
    assert!(!b.add(sym("BYBIT:BTCUSDT"), "BTCUSDT".into(), t0), "added once");
    // Asked for at once (its previous close), and only once while asking.
    assert_eq!(b.due(t0).len(), 1);
    assert!(b.due(t0 + Duration::from_secs(1)).is_empty());
    // The stream answers first: today's open stands in for the base.
    b.tick(
        tick("BTCUSDT", D, 101.0, Some(100.0), false),
        t0 + Duration::from_millis(10),
    );
    assert_eq!(
        b.flush(t0 + Duration::from_millis(10)),
        vec![("BYBIT:BTCUSDT".into(), 101.0, 100.0)]
    );
    // REST's answer brings the real previous close; the stream's price is
    // newer than it, so it stays.
    let snap = Snapshot {
        day: D,
        open: 100.0,
        close: 99.0,
        prev: 98.0,
    };
    b.snapshot("BYBIT:BTCUSDT", t0, 0, Some(snap), t0 + Duration::from_millis(20));
    assert_eq!(
        b.flush(t0 + Duration::from_secs(1)),
        vec![("BYBIT:BTCUSDT".into(), 101.0, 98.0)]
    );
    // At most one price every 250 ms; the newest goes out after.
    let t1 = t0 + Duration::from_secs(1);
    b.tick(tick("BTCUSDT", D, 102.0, Some(100.0), false), t1);
    b.tick(tick("BTCUSDT", D, 103.0, Some(100.0), false), t1);
    assert!(b.flush(t1 + Duration::from_millis(100)).is_empty());
    assert_eq!(b.flush(t1 + SEND_GAP), vec![("BYBIT:BTCUSDT".into(), 103.0, 98.0)]);
    // A new day: yesterday's last price is the base.
    b.tick(
        tick("BTCUSDT", D + DAY, 104.0, Some(103.5), false),
        t1 + Duration::from_secs(1),
    );
    assert_eq!(
        b.flush(t1 + Duration::from_secs(1)),
        vec![("BYBIT:BTCUSDT".into(), 104.0, 103.0)]
    );
    // An older day's bar changes nothing.
    b.tick(tick("BTCUSDT", D, 1.0, None, false), t1 + Duration::from_secs(2));
    assert!(b.flush(t1 + Duration::from_secs(3)).is_empty());
    // Unknown pairs and nonsense prices are ignored.
    b.tick(tick("ETHUSDT", D + DAY, 5.0, None, false), t1);
    b.tick(
        tick("BTCUSDT", D + DAY, f64::NAN, None, false),
        t1 + Duration::from_secs(4),
    );
    assert!(b.flush(t1 + Duration::from_secs(5)).is_empty());
}

#[test]
fn a_quiet_pair_is_asked_for_and_late_trades_are_skipped() {
    let t0 = Instant::now();
    let mut b = Book::new(false);
    b.add(sym("COINBASE:BTCUSD"), "BTC-USD".into(), t0);
    assert_eq!(b.due(t0).len(), 1);
    // REST answers, asked at 1,000 ms past midnight.
    let snap = Snapshot {
        day: D,
        open: 10.0,
        close: 12.0,
        prev: 9.0,
    };
    b.snapshot("COINBASE:BTCUSD", t0, D + 1_000, Some(snap), t0);
    assert_eq!(b.flush(t0), vec![("COINBASE:BTCUSD".into(), 12.0, 9.0)]);
    // A trade from before the request (a backlog) is in it already.
    b.tick(tick("BTC-USD", D + 500, 11.0, None, true), t0 + Duration::from_secs(1));
    assert!(b.flush(t0 + Duration::from_secs(1)).is_empty());
    b.tick(
        tick("BTC-USD", D + 2_000, 13.0, None, true),
        t0 + Duration::from_secs(1),
    );
    b.tick(
        tick("BTC-USD", D + 1_500, 12.5, None, true),
        t0 + Duration::from_secs(1),
    );
    assert_eq!(
        b.flush(t0 + Duration::from_secs(1)),
        vec![("COINBASE:BTCUSD".into(), 13.0, 9.0)]
    );
    // Nothing for two minutes (a quiet market, or a dropped subscription):
    // REST again, then not again for another two.
    assert!(b.due(t0 + Duration::from_secs(60)).is_empty());
    let quiet = t0 + Duration::from_secs(1) + STALE;
    assert_eq!(b.due(quiet).len(), 1);
    b.snapshot("COINBASE:BTCUSD", quiet, D + 9_000, None, quiet);
    assert!(b.due(quiet + Duration::from_secs(60)).is_empty());
    assert_eq!(b.due(quiet + STALE).len(), 1);
}

#[test]
fn binance_spot_waits_for_its_stream_first() {
    let t0 = Instant::now();
    let mut b = Book::new(true);
    b.add(sym("BINANCE:BTCUSDT"), "BTCUSDT".into(), t0);
    assert!(b.due(t0).is_empty(), "the stream gives the base");
    b.tick(
        tick("BTCUSDT", D, 101.0, Some(100.0), false),
        t0 + Duration::from_secs(1),
    );
    assert_eq!(
        b.flush(t0 + Duration::from_secs(1)),
        vec![("BINANCE:BTCUSDT".into(), 101.0, 100.0)]
    );
    assert!(b.due(t0 + GRACE).is_empty(), "nothing missing");
    // A pair the stream says nothing about is asked for after the grace.
    b.add(sym("BINANCE:XYZUSDT"), "XYZUSDT".into(), t0);
    assert_eq!(b.due(t0 + GRACE).len(), 1);
    assert_eq!(b.remove("BINANCE:XYZUSDT").as_deref(), Some("XYZUSDT"));
    assert_eq!(b.keys(), vec!["BTCUSDT".to_string()]);
}

/// An exchange on this computer: counts connections and keeps every
/// message sent to it; each connection ticks every pair subscribed on it.
struct Exchange {
    port: u16,
    connections: Arc<AtomicUsize>,
    received: Arc<Mutex<Vec<String>>>,
}

fn exchange() -> Exchange {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let connections = Arc::new(AtomicUsize::new(0));
    let received = Arc::new(Mutex::new(Vec::new()));
    let (c, r) = (connections.clone(), received.clone());
    std::thread::spawn(move || {
        for tcp in listener.incoming().flatten() {
            c.fetch_add(1, Ordering::Relaxed);
            let r = r.clone();
            std::thread::spawn(move || {
                tcp.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
                let Ok(mut ws) = tungstenite::accept(tcp) else { return };
                let mut subs: Vec<String> = Vec::new();
                let mut price = 100.0;
                loop {
                    match ws.read() {
                        Ok(tungstenite::Message::Text(t)) => {
                            let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                            let keys: Vec<String> = v["keys"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .map(|k| k.as_str().unwrap().to_string())
                                .collect();
                            if v["op"] == "sub" {
                                subs.extend(keys);
                            } else {
                                subs.retain(|s| !keys.contains(s));
                            }
                            r.lock().unwrap().push(t.to_string());
                        }
                        Ok(tungstenite::Message::Close(_)) => return,
                        Ok(_) => {}
                        Err(tungstenite::Error::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                        Err(tungstenite::Error::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut => {}
                        Err(_) => return,
                    }
                    price += 1.0;
                    for k in &subs {
                        let m = serde_json::json!({"k": k, "t": D, "c": price});
                        if ws.send(tungstenite::Message::Text(m.to_string().into())).is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    Exchange {
        port,
        connections,
        received,
    }
}

struct Fake {
    port: u16,
    capacity: usize,
}

impl Feed for Fake {
    fn name(&self) -> &'static str {
        "fake"
    }
    fn rest(&self) -> &'static str {
        "https://pricefeed.test/rest"
    }
    fn connect(&self) -> Result<(Socket, TcpStream)> {
        let tcp = TcpStream::connect(("127.0.0.1", self.port)).map_err(|_| provider::Error::Offline)?;
        let handle = tcp.try_clone().unwrap();
        let (ws, _) = tungstenite::client(format!("ws://127.0.0.1:{}/", self.port), MaybeTlsStream::Plain(tcp))
            .map_err(|_| provider::Error::Offline)?;
        handle.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        Ok((ws, handle))
    }
    fn key(&self, sym: &Symbol) -> String {
        sym.ticker().to_string()
    }
    fn subscribe(&self, keys: &[String]) -> Vec<String> {
        vec![serde_json::json!({"op": "sub", "keys": keys}).to_string()]
    }
    fn unsubscribe(&self, keys: &[String], _: &Chans) -> Vec<String> {
        vec![serde_json::json!({"op": "unsub", "keys": keys}).to_string()]
    }
    fn parse(&self, v: &serde_json::Value, _: &mut Chans) -> Vec<Tick> {
        vec![Tick {
            key: v["k"].as_str().unwrap_or_default().into(),
            time: v["t"].as_i64().unwrap_or_default(),
            close: v["c"].as_f64().unwrap_or_default(),
            open: Some(99.0),
            trade: false,
        }]
    }
    fn capacity(&self) -> usize {
        self.capacity
    }
}

/// Waits (20 s at most) until `done`, taking quotes as they come.
fn wait_for(rx: &Receiver<(String, f64, f64)>, seen: &mut Vec<String>, what: &str, done: impl Fn(&[String]) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done(seen) {
        assert!(Instant::now() < deadline, "{what}: {seen:?}");
        if let Ok((id, ..)) = rx.recv_timeout(Duration::from_millis(50)) {
            seen.push(id);
        }
    }
}

/// Issue #76: changing the list (switching coins) costs one message and
/// one request for the new pair; the connection and every other pair
/// carry on. A full connection opens another; an emptied one closes.
#[test]
fn switching_symbols_keeps_one_connection_and_asks_only_for_new_pairs() {
    let ex = exchange();
    let snaps: Arc<Mutex<Vec<String>>> = Arc::default();
    let s2 = snaps.clone();
    let snap: Snap = Arc::new(move |s: &Symbol| {
        s2.lock().unwrap().push(s.id.clone());
        Some(Snapshot {
            day: D,
            open: 99.0,
            close: 100.0,
            prev: 98.0,
        })
    });
    let (tx, rx) = unbounded();
    let mut streams = Streams::new(
        Arc::new(Fake {
            port: ex.port,
            capacity: 3,
        }),
        snap,
        tx,
    );
    let ids = |v: &[&str]| -> Vec<Symbol> { v.iter().map(|i| sym(i)).collect() };
    streams.set(&ids(&["X:A", "X:B"]));
    let mut seen = Vec::new();
    let has = |id: &'static str| move |v: &[String]| v.iter().any(|s| s == id);
    wait_for(&rx, &mut seen, "A and B", |v| has("X:A")(v) && has("X:B")(v));
    // Switching ten times between C and D, with A and B kept.
    for k in 0..10 {
        let other = if k % 2 == 0 { "X:C" } else { "X:D" };
        streams.set(&ids(&["X:A", "X:B", other]));
        seen.clear();
        wait_for(&rx, &mut seen, other, |v| v.iter().any(|s| s == other));
    }
    assert_eq!(ex.connections.load(Ordering::Relaxed), 1, "one connection throughout");
    assert_eq!(streams.connections(), 1);
    let asked = snaps.lock().unwrap().clone();
    assert_eq!(asked.iter().filter(|s| *s == "X:A").count(), 1, "{asked:?}");
    assert_eq!(asked.iter().filter(|s| *s == "X:B").count(), 1, "{asked:?}");
    assert_eq!(asked.len(), 12, "one request per pair added: {asked:?}");
    // Each switch: one unsubscribe and one subscribe for that pair alone.
    let got = ex.received.lock().unwrap().clone();
    assert_eq!(got.len(), 1 + 10 + 9, "{got:?}");
    assert!(got[0].contains("\"X:A\"") || got[0].contains("\"A\""), "{}", got[0]);
    for m in &got[1..] {
        assert!(!m.contains("\"A\"") && !m.contains("\"B\""), "A and B untouched: {m}");
    }
    // Past capacity: a second connection; emptied, it closes.
    streams.set(&ids(&["X:A", "X:B", "X:C", "X:E"]));
    seen.clear();
    wait_for(&rx, &mut seen, "E on its own connection", has("X:E"));
    assert_eq!(streams.connections(), 2);
    streams.set(&ids(&["X:A"]));
    assert_eq!(streams.connections(), 1);
    // Everything gone: no prices after.
    drop(streams);
    std::thread::sleep(Duration::from_millis(300));
    let _ = rx.try_iter().count();
    std::thread::sleep(Duration::from_millis(300));
    assert!(rx.try_iter().next().is_none(), "prices after the streams closed");
}

/// While the connection is down, REST keeps prices coming.
#[test]
fn rest_keeps_prices_while_the_exchange_is_unreachable() {
    // A port nothing listens on.
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let snap: Snap = Arc::new(|_: &Symbol| {
        Some(Snapshot {
            day: D,
            open: 99.0,
            close: 100.0,
            prev: 98.0,
        })
    });
    let (tx, rx) = unbounded();
    let mut streams = Streams::new(Arc::new(Fake { port, capacity: 10 }), snap, tx);
    streams.set(&[sym("X:A")]);
    let got = rx.recv_timeout(Duration::from_secs(10)).expect("a price over REST");
    assert_eq!(got, ("X:A".to_string(), 100.0, 98.0));
}

#[test]
fn exchange_messages_parse() {
    let mut chans = Chans::new();
    let b = Bybit { perp: false };
    let v = serde_json::json!({"topic": "kline.D.BTCUSDT", "data": [{"start": D, "open": "1", "close": "2"}]});
    assert_eq!(b.parse(&v, &mut chans), vec![tick("BTCUSDT", D, 2.0, Some(1.0), false)]);
    assert_eq!(
        b.subscribe(&(0..12).map(|i| i.to_string()).collect::<Vec<_>>()).len(),
        2
    );
    let v = serde_json::json!({"stream": "btcusdt@kline_1d", "data": {"e": "kline", "k": {"s": "BTCUSDT", "t": D, "o": "1", "c": "2"}}});
    assert_eq!(
        Binance { perp: false }.parse(&v, &mut chans),
        vec![tick("BTCUSDT", D, 2.0, Some(1.0), false)]
    );
    let v = serde_json::json!({"arg": {"channel": "candle1Dutc", "instId": "BTC-USDT"}, "data": [[D.to_string(), "1", "3", "0.5", "2", "9"]]});
    assert_eq!(
        Okx.parse(&v, &mut chans),
        vec![tick("BTC-USDT", D, 2.0, Some(1.0), false)]
    );
    let v = serde_json::json!({"channel": "ohlc", "data": [
        {"symbol": "BTC/USD", "interval_begin": "2024-10-23T00:00:00.000000000Z", "open": 1, "close": 2},
        {"symbol": "BTC/USD", "interval_begin": "2024-10-22T00:00:00.000000000Z", "open": 0.5, "close": 1}]});
    let k = Kraken.parse(&v, &mut chans);
    assert_eq!((k.len(), k[1].close), (2, 2.0), "oldest first");
    let v = serde_json::json!({"type": "match", "product_id": "BTC-USD", "time": "2024-10-23T10:00:00Z", "price": "5", "size": "1"});
    assert_eq!(Coinbase.parse(&v, &mut chans)[0].key, "BTC-USD");
    // Bitfinex names its channels when subscribed.
    let bf = Bitfinex;
    let v = serde_json::json!({"event": "subscribed", "channel": "trades", "chanId": 7, "symbol": "tBTCUSD"});
    assert!(bf.parse(&v, &mut chans).is_empty());
    let v = serde_json::json!([7, "te", [1, D, 0.5, 6]]);
    assert_eq!(bf.parse(&v, &mut chans), vec![tick("tBTCUSD", D, 6.0, None, true)]);
    let v = serde_json::json!([7, [[2, D + 5, 1, 8], [1, D, 1, 7]]]);
    assert_eq!(bf.parse(&v, &mut chans)[0].close, 8.0, "the newest of the first list");
    assert_eq!(
        bf.unsubscribe(&["tBTCUSD".into()], &chans),
        vec![r#"{"chanId":7,"event":"unsubscribe"}"#.to_string()]
    );
    let v = serde_json::json!({"type": "l2_updates", "symbol": "BTCUSD", "changes": [], "trades": [
        {"type": "trade", "symbol": "BTCUSD", "price": "9", "quantity": "1", "timestamp": D + 9},
        {"type": "trade", "symbol": "BTCUSD", "price": "8", "quantity": "1", "timestamp": D + 1}]});
    let g = Gemini.parse(&v, &mut chans);
    assert_eq!((g[0].close, g[1].close), (8.0, 9.0), "in time order");
    let v = serde_json::json!({"channel": "candle", "data": {"s": "BTC", "t": D, "o": "1", "c": "2"}});
    assert_eq!(
        Hyperliquid.parse(&v, &mut chans),
        vec![tick("BTC", D, 2.0, Some(1.0), false)]
    );
    // Every streaming exchange has a feed.
    for id in [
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
    ] {
        let name = feed_of(&sym(id)).unwrap();
        assert_eq!(feed(name).unwrap().name(), name);
    }
    assert!(feed_of(&sym("NASDAQ:AAPL")).is_none());
}
