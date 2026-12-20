//! The symbol lists search keeps, one per source: the exchanges' public
//! lists and the lists keyed sources give for their account (OANDA). Each
//! is fetched on its own thread and stamped on its own, daily; sooner when
//! a search found a new coin; and, for a keyed source, again as soon as its
//! key is set or changed (and once per run, so a key changed while the app
//! was shut gets its own list). A list that fails waits half an hour
//! before it's asked again. Adding a source is one entry in `SOURCES`.

use crate::cache::Cache;
use crate::creds::Credentials;
use crate::provider::Result;
use crossbeam_channel::Sender;
use opentern_core::Symbol;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often the lists are fetched again.
pub(crate) const DAY: i64 = 86_400_000;
/// How soon after a search found a new coin the coin lists are fetched again.
pub(crate) const SOON: i64 = 1_800_000;
/// How long a list that failed waits before it's asked again.
const RETRY: Duration = Duration::from_secs(1_800);

/// Each list's fetch time is kept under this prefix and its source name.
/// Bump the version when a list's contents change (a new field, renamed
/// symbols), so every list is fetched again at once.
const AT: &str = "symbol_list_at_v8:";

pub(crate) struct Source {
    /// Its rows in the symbol cache.
    pub name: &'static str,
    /// A list of coins: fetched again soon when a search found a new coin.
    pub coins: bool,
    /// The key the list belongs to (in memory only, never stored), or
    /// None when there's no key: a keyed source isn't fetched without one.
    /// Public lists give `Some("")`.
    pub key: fn(&Credentials) -> Option<String>,
    pub fetch: fn(&Credentials) -> Result<Vec<Symbol>>,
}

fn public(_: &Credentials) -> Option<String> {
    Some(String::new())
}

/// The ending of a list of pairs an exchange stopped trading.
pub(crate) const DELISTED: &str = "_delisted";

pub(crate) const SOURCES: &[Source] = &[
    Source {
        name: "binance",
        coins: true,
        key: public,
        fetch: |_| crate::binance::Binance::default().symbols(),
    },
    Source {
        name: "bybit",
        coins: true,
        key: public,
        fetch: |_| crate::bybit::Bybit::default().symbols(),
    },
    Source {
        name: "okx",
        coins: true,
        key: public,
        fetch: |_| crate::okx::Okx::default().symbols(),
    },
    Source {
        name: "coinbase",
        coins: true,
        key: public,
        fetch: |_| crate::coinbase::Coinbase::default().symbols(),
    },
    Source {
        name: "kraken",
        coins: true,
        key: public,
        fetch: |_| crate::kraken::Kraken::default().symbols(),
    },
    Source {
        name: "bitfinex",
        coins: true,
        key: public,
        fetch: |_| crate::bitfinex::Bitfinex::default().symbols(),
    },
    Source {
        name: "gemini",
        coins: true,
        key: public,
        fetch: |_| crate::gemini::Gemini::default().symbols(),
    },
    Source {
        name: "binance_perp",
        coins: true,
        key: public,
        fetch: |_| crate::binance::Binance::perp().perps(),
    },
    Source {
        name: "bybit_perp",
        coins: true,
        key: public,
        fetch: |_| crate::bybit::Bybit::perp().perps(),
    },
    Source {
        name: "okx_perp",
        coins: true,
        key: public,
        fetch: |_| crate::okx::Okx::default().perps(),
    },
    Source {
        name: "hyperliquid_perp",
        coins: true,
        key: public,
        fetch: |_| crate::hyperliquid::Hyperliquid::default().perps(),
    },
    // Pairs the exchange stopped trading: found by search, marked delisted
    // (`hub::is_delisted`). Their names end in `DELISTED`, so
    // `Cache::symbols` leaves them out.
    Source {
        name: "binance_delisted",
        coins: false,
        key: public,
        fetch: |_| crate::binance::Binance::default().delisted(),
    },
    Source {
        name: "binance_perp_delisted",
        coins: false,
        key: public,
        fetch: |_| crate::binance::Binance::perp().delisted_perps(),
    },
    // OANDA has no public list: the account's own instruments.
    Source {
        name: "oanda",
        coins: false,
        key: |c| c.oanda.as_ref().map(|(t, a, live)| format!("{t}\n{a}\n{live}")),
        fetch: |c| match &c.oanda {
            Some((t, a, live)) => crate::oanda::Oanda::new(t, a, *live).instruments(),
            None => Ok(Vec::new()),
        },
    },
];

/// The refresher search runs: what it fetched with which key, and what's
/// running or failed lately.
pub(crate) struct Lists {
    dir: PathBuf,
    demo: bool,
    fresh: Sender<()>,
    creds: fn() -> Credentials,
    /// The key each keyed list was last asked for with, this run.
    asked: HashMap<&'static str, String>,
    /// When each list was last asked for; cleared when it arrives, so a
    /// list still running or that failed isn't asked again for a while.
    tried: Arc<Mutex<HashMap<&'static str, Instant>>>,
}

impl Lists {
    /// `fresh` hears when a list has been saved; `creds` reads the keys.
    pub(crate) fn new(dir: PathBuf, demo: bool, fresh: Sender<()>, creds: fn() -> Credentials) -> Lists {
        Lists {
            dir,
            demo,
            fresh,
            creds,
            asked: HashMap::new(),
            tried: Default::default(),
        }
    }

    /// Fetches the lists older than `within` (only the coin lists with
    /// `coins_only`), and every keyed list whose key is new this run.
    /// Cheap when nothing is due: call it before each search.
    pub(crate) fn refresh(&mut self, cache: &Option<Cache>, within: Option<i64>, coins_only: bool) {
        let Some(cache) = cache else { return };
        if self.demo {
            return;
        }
        let creds = (self.creds)();
        let now = crate::provider::now_ms();
        for s in SOURCES {
            let Some(key) = (s.key)(&creds) else {
                self.asked.remove(s.name);
                continue;
            };
            let keyed = !key.is_empty();
            let new_key = keyed && self.asked.get(s.name) != Some(&key);
            let stale = within.is_some_and(|w| {
                (!coins_only || s.coins)
                    && cache
                        .meta(&format!("{AT}{}", s.name))
                        .ok()
                        .flatten()
                        .and_then(|t| t.parse::<i64>().ok())
                        .is_none_or(|t| now - t > w)
            });
            let waiting = self
                .tried
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(s.name)
                .is_some_and(|t| t.elapsed() < RETRY);
            if !new_key && (!stale || waiting) {
                continue;
            }
            if keyed {
                self.asked.insert(s.name, key.clone());
            }
            self.fetch(s, creds.clone(), key);
        }
    }

    fn fetch(&self, s: &'static Source, creds: Credentials, key: String) {
        self.tried
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(s.name, Instant::now());
        let (dir, fresh, tried, now_creds) = (self.dir.clone(), self.fresh.clone(), self.tried.clone(), self.creds);
        let _ = std::thread::Builder::new()
            .name(format!("list-{}", s.name))
            .spawn(move || {
                let Ok(list) = (s.fetch)(&creds) else { return };
                // The key changed while this ran: the new key's own fetch
                // writes its list, so don't put back the old one.
                if (s.key)(&now_creds()).as_ref() != Some(&key) {
                    return;
                }
                if let Ok(c) = Cache::open(&dir)
                    && c.save_symbols(s.name, &list).is_ok()
                {
                    let _ = c.set_meta(&format!("{AT}{}", s.name), &crate::provider::now_ms().to_string());
                    tried.lock().unwrap_or_else(|e| e.into_inner()).remove(s.name);
                    let _ = fresh.try_send(());
                }
            });
    }
}
