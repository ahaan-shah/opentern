//! Pairs an exchange stopped trading are found by search, marked delisted.
use opentern_core::Symbol;
use opentern_data::cache::Cache;
use opentern_data::hub::{self, Event, Hub, Request};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn search_finds_a_delisted_pair_and_marks_it() {
    let dir = tempfile::tempdir().unwrap();
    let pair = |id: &str| Symbol {
        description: "Pair".into(),
        kind: opentern_core::AssetKind::Crypto,
        currency: "USDT".into(),
        ..Symbol::bare(id)
    };
    {
        let c = Cache::open(dir.path()).unwrap();
        c.save_symbols("binance", &[pair("BINANCE:BTCUSDT")]).unwrap();
        c.save_symbols("binance_delisted", &[pair("BINANCE:CREAMUSDT")])
            .unwrap();
    }
    let hub = Hub::start(dir.path().to_path_buf(), true, Arc::new(|| {}));
    hub.send(Request::Search {
        seq: 1,
        query: "CREAMUSDT".into(),
        filter: Default::default(),
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        for e in hub.poll() {
            if let Event::Search { results, .. } = e
                && let Some(s) = results.iter().find(|s| s.id == "BINANCE:CREAMUSDT")
            {
                assert!(hub::is_delisted(&s.id));
                assert!(!hub::is_delisted("BINANCE:BTCUSDT"));
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("BINANCE:CREAMUSDT wasn't found");
}
