//! Lists and headlines for the side widgets: hotlists (top gainers,
//! losers, volume leaders) and news for a symbol. Both are best effort
//! from public endpoints (Binance's 24-hour tickers, Yahoo's predefined
//! screeners, spark quotes for the NIFTY 50, and search; headlines from
//! Yahoo, Google News search and a few public RSS feeds); in demo mode
//! they're made up.

use crate::provider::{self, Error, Result};
use opentern_core::{AssetKind, Symbol};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotMarket {
    Crypto,
    UsStocks,
    /// Indian stocks: the NIFTY 50's movers (no volume list: Yahoo's batch
    /// quotes don't carry it).
    India,
}

fn india_symbol(t: &str) -> Symbol {
    Symbol {
        id: format!("NSE:{t}"),
        description: String::new(),
        kind: AssetKind::Stock,
        currency: "INR".into(),
        tick_size: 0.05,
        min_qty: 0.0,
        timezone: "Asia/Kolkata".into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotKind {
    Gainers,
    Losers,
    Volume,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HotRow {
    pub symbol: Symbol,
    pub last: f64,
    pub change_pct: f64,
    /// In the quote currency (crypto) or shares (stocks).
    pub volume: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewsItem {
    pub title: String,
    pub publisher: String,
    pub link: String,
    /// Unix ms.
    pub time: i64,
}

fn crypto_symbol(t: &str) -> Symbol {
    Symbol {
        id: format!("BINANCE:{t}"),
        description: String::new(),
        kind: AssetKind::Crypto,
        currency: "USDT".into(),
        tick_size: 0.01,
        min_qty: 0.0,
        timezone: "UTC".into(),
    }
}

fn us_symbol(exchange: &str, t: &str, name: &str) -> Symbol {
    let ex = match exchange {
        "NMS" | "NGM" | "NCM" | "NAS" => "NASDAQ",
        "NYQ" | "NYS" => "NYSE",
        _ => "AMEX",
    };
    Symbol {
        id: format!("{ex}:{t}"),
        description: name.into(),
        kind: AssetKind::Stock,
        currency: "USD".into(),
        tick_size: 0.01,
        min_qty: 0.0,
        timezone: "America/New_York".into(),
    }
}

fn sort_rows(rows: &mut Vec<HotRow>, kind: HotKind, n: usize) {
    // Equal ones keep their places from one refresh to the next.
    let by_id = |a: &HotRow, b: &HotRow| a.symbol.id.cmp(&b.symbol.id);
    match kind {
        HotKind::Gainers => rows.sort_by(|a, b| b.change_pct.total_cmp(&a.change_pct).then_with(|| by_id(a, b))),
        HotKind::Losers => rows.sort_by(|a, b| a.change_pct.total_cmp(&b.change_pct).then_with(|| by_id(a, b))),
        HotKind::Volume => rows.sort_by(|a, b| {
            (b.volume * b.last)
                .total_cmp(&(a.volume * a.last))
                .then_with(|| by_id(a, b))
        }),
    }
    rows.truncate(n);
}

/// One pair's last 24 hours on one exchange, from its all-pairs tickers.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tick {
    /// As the exchange's symbol list has it ("BYBIT:SOLUSDT").
    pub id: String,
    pub last: f64,
    /// Over the last 24 hours.
    pub change_pct: f64,
    /// Traded in the last 24 hours, in the quote currency.
    pub turnover: f64,
}

/// The least a coin must trade in 24 hours (in dollars) to be a mover:
/// tiny pairs swing the most and would fill the lists.
const MIN_TURNOVER: f64 = 1_000_000.0;

/// How long the crypto hotlist waits for the exchanges. One that's slower
/// (blocked on this network) is left out this time.
const EXCHANGES_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Coins that aren't worth listing as movers: stablecoins, wrapped and
/// staked coins (`overview::excluded`) and leveraged tokens.
fn movable(coin: &str, price: f64) -> bool {
    // Stablecoins under names `excluded` doesn't know: Bitfinex's UST is
    // USDT; others are tied to a currency.
    const PEGGED: [&str; 16] = [
        "UST", "U", "AUDD", "XSGD", "EURQ", "EURR", "EURCV", "EURI", "BRZ", "ZCHF", "XCHF", "GYEN", "TRYB", "BIDR",
        "IDRT", "MXNT",
    ];
    !coin.is_empty()
        && !PEGGED.contains(&coin)
        && !crate::overview::excluded(coin, "", price)
        && !["3L", "3S", "5L", "5S", "BULL", "BEAR"]
            .iter()
            .any(|x| coin.len() > x.len() && coin.ends_with(x))
}

/// Binance's `/api/v3/ticker/24hr`.
pub(crate) fn binance_ticks(v: &serde_json::Value) -> Vec<Tick> {
    let num = provider::num;
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            Some(Tick {
                id: format!("BINANCE:{}", t["symbol"].as_str()?),
                last: num(&t["lastPrice"])?,
                change_pct: num(&t["priceChangePercent"])?,
                turnover: num(&t["quoteVolume"])?,
            })
        })
        .collect()
}

/// Bybit's `/v5/market/tickers?category=spot`.
pub(crate) fn bybit_ticks(v: &serde_json::Value) -> Vec<Tick> {
    let num = provider::num;
    v["result"]["list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            Some(Tick {
                id: format!("BYBIT:{}", t["symbol"].as_str()?),
                last: num(&t["lastPrice"])?,
                change_pct: num(&t["price24hPcnt"])? * 100.0,
                turnover: num(&t["turnover24h"])?,
            })
        })
        .collect()
}

/// OKX's `/api/v5/market/tickers?instType=SPOT` (`volCcy24h` is in the
/// quote currency for spot pairs).
pub(crate) fn okx_ticks(v: &serde_json::Value) -> Vec<Tick> {
    let num = provider::num;
    v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let (base, quote) = t["instId"].as_str()?.split_once('-')?;
            let (last, open) = (num(&t["last"])?, num(&t["open24h"]).filter(|o| *o > 0.0)?);
            Some(Tick {
                id: format!("OKX:{base}{quote}"),
                last,
                change_pct: (last / open - 1.0) * 100.0,
                turnover: num(&t["volCcy24h"])?,
            })
        })
        .collect()
}

/// Coinbase's public `/api/v3/brokerage/market/products` (Advanced Trade;
/// the Exchange API has no all-pairs ticker).
pub(crate) fn coinbase_ticks(v: &serde_json::Value) -> Vec<Tick> {
    let num = provider::num;
    v["products"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["product_type"] == "SPOT" && p["is_disabled"] != true && p["trading_disabled"] != true)
        .filter_map(|p| {
            let (base, quote) = (p["base_currency_id"].as_str()?, p["quote_currency_id"].as_str()?);
            Some(Tick {
                id: format!("COINBASE:{base}{quote}"),
                last: num(&p["price"])?,
                change_pct: num(&p["price_percentage_change_24h"])?,
                turnover: num(&p["approximate_quote_24h_volume"])?,
            })
        })
        .collect()
}

/// Bitfinex's `/v2/tickers?symbols=ALL`: `[SYMBOL, BID, BID_SIZE, ASK,
/// ASK_SIZE, DAILY_CHANGE, DAILY_CHANGE_RELATIVE, LAST_PRICE, VOLUME, …]`,
/// the volume in the base coin.
pub(crate) fn bitfinex_ticks(v: &serde_json::Value) -> Vec<Tick> {
    let num = provider::num;
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let pair = t.get(0)?.as_str()?.strip_prefix('t')?;
            let (ticker, _, _) = crate::bitfinex::ticker_of(pair)?;
            let last = num(t.get(7)?)?;
            Some(Tick {
                id: format!("BITFINEX:{ticker}"),
                last,
                change_pct: num(t.get(6)?)? * 100.0,
                turnover: num(t.get(8)?)? * last,
            })
        })
        .collect()
}

/// The crypto movers from every exchange's tickers: only pairs in their
/// exchange's list of pairs trading now (a delisted pair keeps its last
/// day's numbers in some tickers: CREAMUSDT stayed Binance's top gainer a
/// year and a half after it stopped), against dollars or their stablecoins,
/// trading at least [`MIN_TURNOVER`]. Each coin once, from the exchange
/// where it trades the most, with that exchange's own price and change.
pub(crate) fn crypto_movers(ticks: &[Tick], known: &[Symbol], kind: HotKind) -> Vec<HotRow> {
    let listed: std::collections::HashMap<&str, &Symbol> = known
        .iter()
        .filter(|s| s.kind == AssetKind::Crypto)
        .map(|s| (s.id.as_str(), s))
        .collect();
    let mut best: std::collections::HashMap<String, (f64, HotRow)> = std::collections::HashMap::new();
    for t in ticks {
        let Some(sym) = listed.get(t.id.as_str()) else {
            continue;
        };
        let Some((base, quote)) = sym.description.split_once(" / ") else {
            continue;
        };
        let coin = crate::overview::coin_ticker(base);
        if !matches!(quote.trim(), "USD" | "USDT" | "USDC")
            || !(t.last > 0.0 && t.last.is_finite() && t.change_pct.is_finite())
            || t.turnover.is_nan()
            || t.turnover < MIN_TURNOVER
            || !movable(&coin, t.last)
        {
            continue;
        }
        // (The exchanges answer in any order: equals go by name.)
        if best
            .get(&coin)
            .is_some_and(|(had, r)| *had > t.turnover || (*had == t.turnover && r.symbol.id <= sym.id))
        {
            continue;
        }
        let row = HotRow {
            symbol: (*sym).clone(),
            last: t.last,
            change_pct: t.change_pct,
            volume: t.turnover / t.last,
        };
        best.insert(coin, (t.turnover, row));
    }
    let mut rows: Vec<HotRow> = best.into_values().map(|(_, r)| r).collect();
    sort_rows(&mut rows, kind, 30);
    rows
}

/// Every exchange's tickers whose list of trading pairs is in `known`
/// (without it, nothing tells a live pair from a dead one), fetched side by
/// side; those that don't answer within [`EXCHANGES_WAIT`] are left out.
fn crypto_hotlist(dir: &std::path::Path, kind: HotKind) -> Result<Vec<HotRow>> {
    let mut known = crate::cache::Cache::open(dir)
        .ok()
        .and_then(|c| c.symbols().ok())
        .unwrap_or_default();
    // A new workspace's lists aren't in yet: Binance's trading pairs now.
    if !known.iter().any(|s| s.id.starts_with("BINANCE:"))
        && let Ok(list) = crate::binance::Binance::default().symbols()
    {
        known.extend(list);
    }
    type Fetch = fn(&ureq::Agent) -> Result<Vec<Tick>>;
    let sources: [(&str, Fetch); 5] = [
        ("BINANCE", |a| {
            Ok(binance_ticks(&crate::binance::get(a, "/api/v3/ticker/24hr")?))
        }),
        ("BYBIT", |a| {
            Ok(bybit_ticks(&provider::get_json(
                a,
                "https://api.bybit.com/v5/market/tickers?category=spot",
            )?))
        }),
        ("OKX", |_| {
            Ok(okx_ticks(
                &crate::okx::Okx::default().get("/api/v5/market/tickers?instType=SPOT")?,
            ))
        }),
        ("COINBASE", |a| {
            let url = "https://api.coinbase.com/api/v3/brokerage/market/products?product_type=SPOT";
            Ok(coinbase_ticks(&provider::get_json(a, url)?))
        }),
        ("BITFINEX", |a| {
            Ok(bitfinex_ticks(&provider::get_json(
                a,
                "https://api-pub.bitfinex.com/v2/tickers?symbols=ALL",
            )?))
        }),
    ];
    let (tx, rx) = std::sync::mpsc::channel();
    let mut asked = 0;
    for (ex, fetch) in sources {
        let prefix = format!("{ex}:");
        if !known
            .iter()
            .any(|s| s.kind == AssetKind::Crypto && s.id.starts_with(&prefix))
        {
            continue;
        }
        asked += 1;
        let tx = tx.clone();
        let _ = std::thread::Builder::new()
            .name("data-hotlist-ex".into())
            .spawn(move || {
                let _ = tx.send(fetch(&provider::agent()));
            });
    }
    drop(tx);
    let until = std::time::Instant::now() + EXCHANGES_WAIT;
    let (mut ticks, mut failed) = (Vec::new(), None);
    for _ in 0..asked {
        let left = until.saturating_duration_since(std::time::Instant::now());
        match rx.recv_timeout(left) {
            Ok(Ok(t)) => ticks.extend(t),
            Ok(Err(e)) => failed = failed.or(Some(e)),
            Err(_) => break,
        }
    }
    if ticks.is_empty() {
        return Err(failed.unwrap_or(Error::Offline));
    }
    Ok(crypto_movers(&ticks, &known, kind))
}

/// Parses Yahoo's predefined screener reply.
pub(crate) fn parse_yahoo_screener(v: &serde_json::Value) -> Vec<HotRow> {
    v["finance"]["result"][0]["quotes"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .filter_map(|q| {
            let t = q["symbol"].as_str()?;
            let name = q["shortName"].as_str().or(q["longName"].as_str()).unwrap_or(t);
            Some(HotRow {
                symbol: us_symbol(q["exchange"].as_str().unwrap_or(""), t, name),
                last: q["regularMarketPrice"].as_f64()?,
                change_pct: q["regularMarketChangePercent"].as_f64().unwrap_or(0.0),
                volume: q["regularMarketVolume"].as_f64().unwrap_or(0.0),
            })
        })
        .collect()
}

/// `dir`: the workspace, whose exchange lists say which pairs trade.
pub fn hotlist(market: HotMarket, kind: HotKind, demo: bool, dir: &std::path::Path) -> Result<Vec<HotRow>> {
    if demo {
        return Ok(demo_hotlist(market, kind));
    }
    let agent = provider::agent();
    match market {
        HotMarket::Crypto => crypto_hotlist(dir, kind),
        HotMarket::UsStocks => {
            let id = match kind {
                HotKind::Gainers => "day_gainers",
                HotKind::Losers => "day_losers",
                HotKind::Volume => "most_actives",
            };
            let url =
                format!("https://query1.finance.yahoo.com/v1/finance/screener/predefined/saved?scrIds={id}&count=30");
            let rows = parse_yahoo_screener(&provider::get_json(&agent, &url)?);
            if rows.is_empty() {
                return Err(Error::Bad(
                    "Yahoo didn't send a list this time. Try again later.".into(),
                ));
            }
            Ok(rows)
        }
        HotMarket::India => {
            // The shared spark batch: the same fetch (and the same numbers)
            // as the watchlist's quotes and the market overview.
            let nifty50 = crate::overview::nifty50(dir);
            let tickers: Vec<String> = nifty50.iter().map(|t| format!("{t}.NS")).collect();
            let sparks = crate::overview::sparks(&tickers, "5d");
            let mut rows: Vec<HotRow> = nifty50
                .iter()
                .zip(&tickers)
                .filter_map(|(t, k)| {
                    let (last, prev) = sparks.get(k)?.quote(true)?;
                    Some(HotRow {
                        symbol: india_symbol(t),
                        last,
                        change_pct: (last / prev - 1.0) * 100.0,
                        volume: 0.0,
                    })
                })
                .collect();
            if rows.is_empty() {
                return Err(Error::Bad(
                    "Yahoo didn't send prices this time. Try again later.".into(),
                ));
            }
            sort_rows(&mut rows, kind, 30);
            Ok(rows)
        }
    }
}

fn demo_hotlist(market: HotMarket, kind: HotKind) -> Vec<HotRow> {
    let names: &[&str] = match market {
        HotMarket::Crypto => &[
            "BTCUSDT", "ETHUSDT", "SOLUSDT", "XRPUSDT", "DOGEUSDT", "ADAUSDT", "LINKUSDT", "AVAXUSDT", "DOTUSDT",
            "LTCUSDT",
        ],
        HotMarket::UsStocks => &[
            "AAPL", "MSFT", "NVDA", "AMZN", "GOOGL", "META", "TSLA", "AMD", "NFLX", "JPM",
        ],
        HotMarket::India => &[
            "RELIANCE",
            "TCS",
            "HDFCBANK",
            "ICICIBANK",
            "INFY",
            "BHARTIARTL",
            "ITC",
            "SBIN",
            "LT",
            "HINDUNILVR",
        ],
    };
    let mut rows: Vec<HotRow> = names
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let k = (i as f64 * 1.7).sin();
            HotRow {
                symbol: match market {
                    HotMarket::Crypto => crypto_symbol(t),
                    HotMarket::UsStocks => us_symbol("NMS", t, t),
                    HotMarket::India => india_symbol(t),
                },
                last: 50.0 + i as f64 * 37.3,
                change_pct: k * 6.0,
                volume: 1e6 * (1.0 + i as f64),
            }
        })
        .collect();
    sort_rows(&mut rows, kind, 30);
    rows
}

/// The query Yahoo's search understands for a symbol's news (not a
/// coin's: those come from crypto outlets).
fn news_query(sym: &Symbol) -> String {
    let t = crate::yahoo::ticker(&sym.id);
    // Yahoo writes share classes with a dash: BRK-B.
    if matches!(sym.exchange(), "NASDAQ" | "NYSE" | "AMEX" | "ARCA" | "BATS" | "US") {
        t.replace('.', "-")
    } else {
        t
    }
}

/// A coin's ticker for its news: the market's coin, else its ticker.
fn news_coin(sym: &Symbol) -> String {
    crate::asset::coin(sym).unwrap_or_else(|| sym.ticker().trim_end_matches(".P").to_string())
}

pub(crate) fn parse_news(v: &serde_json::Value) -> Vec<NewsItem> {
    v["news"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .filter_map(|n| {
            Some(NewsItem {
                title: n["title"].as_str()?.to_string(),
                publisher: n["publisher"].as_str().unwrap_or("").to_string(),
                link: n["link"].as_str()?.to_string(),
                time: n["providerPublishTime"]
                    .as_i64()
                    .and_then(provider::secs_ms)
                    .unwrap_or(0),
            })
        })
        .collect()
}

/// Headlines from an RSS 2.0 feed (title, link, pubDate per item).
pub(crate) fn parse_rss(xml: &str, publisher: &str) -> Vec<NewsItem> {
    let tag = |item: &str, name: &str| -> Option<String> {
        let open = format!("<{name}>");
        let close = format!("</{name}>");
        let a = item.find(&open)? + open.len();
        let b = a + item[a..].find(&close)?;
        let raw = item[a..b].trim();
        let raw = raw
            .strip_prefix("<![CDATA[")
            .and_then(|x| x.strip_suffix("]]>"))
            .unwrap_or(raw);
        Some(
            raw.replace("&amp;", "&")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&#039;", "'")
                .trim()
                .to_string(),
        )
    };
    xml.split("<item>")
        .skip(1)
        .filter_map(|item| {
            let mut title = tag(item, "title")?;
            let link = tag(item, "link")?;
            // Google News names each item's outlet in <source url="…">,
            // and repeats it at the end of the title.
            let source = item
                .find("<source")
                .and_then(|a| Some((a, item[a..].find('>')? + a + 1)))
                .and_then(|(_, b)| Some(item[b..b + item[b..].find("</source>")?].trim().to_string()))
                .filter(|s| !s.is_empty());
            if let Some(s) = &source
                && let Some(t) = title.strip_suffix(&format!(" - {s}"))
            {
                title = t.to_string();
            }
            let time = tag(item, "pubDate")
                .and_then(|d| jiff::fmt::rfc2822::parse(&d).ok())
                .map(|z| z.timestamp().as_millisecond())
                .unwrap_or(0);
            Some(NewsItem {
                title,
                publisher: source.unwrap_or_else(|| publisher.into()),
                link,
                time,
            })
        })
        .collect()
}

fn get_text(url: &str) -> Result<String> {
    let mut resp = provider::agent().get(url).call().map_err(|_| Error::Offline)?;
    resp.body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_to_string()
        .map_err(|_| Error::Offline)
}

/// Coins' names, for news searches, spotting them in headlines and
/// symbol search ("bitcoin").
pub(crate) const COINS: [(&str, &str); 30] = [
    ("BTC", "Bitcoin"),
    ("ETH", "Ethereum"),
    ("SOL", "Solana"),
    ("XRP", "XRP"),
    ("BNB", "BNB"),
    ("DOGE", "Dogecoin"),
    ("ADA", "Cardano"),
    ("TRX", "Tron"),
    ("AVAX", "Avalanche"),
    ("LINK", "Chainlink"),
    ("DOT", "Polkadot"),
    ("TON", "Toncoin"),
    ("SHIB", "Shiba Inu"),
    ("LTC", "Litecoin"),
    ("BCH", "Bitcoin Cash"),
    ("XLM", "Stellar"),
    ("SUI", "Sui"),
    ("NEAR", "Near Protocol"),
    ("APT", "Aptos"),
    ("UNI", "Uniswap"),
    ("PEPE", "Pepe"),
    ("ATOM", "Cosmos"),
    ("ARB", "Arbitrum"),
    ("OP", "Optimism"),
    ("FIL", "Filecoin"),
    ("HBAR", "Hedera"),
    ("ICP", "Internet Computer"),
    ("AAVE", "Aave"),
    ("ZEC", "Zcash"),
    ("HYPE", "Hyperliquid"),
];

/// The name people write in headlines: "Reliance Industries" for
/// "Reliance Industries Limited", "Bitcoin" for BTCUSDT.
fn news_name(sym: &Symbol) -> String {
    if sym.kind == AssetKind::Crypto {
        let base = news_coin(sym);
        return COINS
            .iter()
            .find(|c| c.0 == base)
            .map(|c| c.1.to_string())
            .unwrap_or(base);
    }
    // A currency pair by its pair ("EUR/USD"), not its first currency.
    if sym.kind == AssetKind::Forex {
        let t: String = sym.ticker().chars().filter(|c| c.is_ascii_alphabetic()).collect();
        if t.len() == 6 {
            return format!("{}/{}", &t[..3], &t[3..]);
        }
    }
    let mut name = sym.description.split(" / ").next().unwrap_or("").trim().to_string();
    if name.is_empty() || name == sym.ticker() {
        return sym.ticker().to_string();
    }
    for end in [
        " Limited",
        " Ltd.",
        " Ltd",
        ", Inc.",
        " Inc.",
        " Inc",
        " Corporation",
        " Corp.",
        " Corp",
        " Co.",
        " plc",
        " PLC",
        " Index",
    ] {
        if let Some(n) = name.strip_suffix(end) {
            name = n.trim_end_matches(',').to_string();
            break;
        }
    }
    name
}

fn indian(sym: &Symbol) -> bool {
    matches!(sym.exchange(), "NSE" | "BSE")
}

/// Google News search, last week.
fn google_news(query: &str, india: bool) -> Result<Vec<NewsItem>> {
    let (hl, gl) = if india { ("en-IN", "IN") } else { ("en-US", "US") };
    let q: String = format!("{query} when:7d")
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => (b as char).to_string(),
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    let url = format!("https://news.google.com/rss/search?q={q}&hl={hl}&gl={gl}&ceid={gl}:en");
    Ok(parse_rss(&get_text(&url)?, "Google News"))
}

/// Does the headline name the symbol? Whole words only, so "SOL" doesn't
/// match "solution".
fn mentions(title: &str, terms: &[String]) -> bool {
    let words: Vec<String> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    terms.iter().any(|t| {
        let tw: Vec<&str> = t.split(' ').collect();
        words.windows(tw.len()).any(|w| w.iter().zip(&tw).all(|(a, b)| a == b))
    })
}

/// Same story from two sources: compare titles by letters and digits only.
fn title_key(t: &str) -> String {
    t.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .take(60)
        .collect()
}

type Fetch = Box<dyn FnOnce() -> Result<Vec<NewsItem>> + Send>;

/// Headlines for a symbol from several sources at once, newest first. A
/// source that fails is skipped; only when every one fails is it an error.
pub fn news(sym: &Symbol, demo: bool) -> Result<Vec<NewsItem>> {
    if demo {
        let now = provider::now_ms();
        return Ok((0..6)
            .map(|i| NewsItem {
                title: format!("Sample headline {} about {}", i + 1, sym.ticker()),
                publisher: "Demo".into(),
                link: "https://example.com".into(),
                time: now - i * 3_600_000,
            })
            .collect());
    }
    // A perpetual or token that follows a share, a commodity, an index or
    // a currency (Hyperliquid's XYZ_TSLA, Binance's XAUUSDT.P): that
    // one's news.
    match crate::asset::underlying(sym) {
        Some(crate::asset::Underlying::UsShare(t)) => {
            let share = Symbol {
                kind: AssetKind::Stock,
                ..Symbol::bare(&format!("US:{t}"))
            };
            return news(&share, demo);
        }
        Some(crate::asset::Underlying::Listed(s)) => return news(&s, demo),
        Some(crate::asset::Underlying::Unlisted { ticker, name }) => {
            let q = format!("\"{}\"", name.unwrap_or(&ticker));
            return Ok(merge(google_news(&q, false)?, provider::now_ms()));
        }
        None => {}
    }
    let name = news_name(sym);
    let mut terms = vec![name.to_lowercase()];
    let ticker = match sym.kind {
        AssetKind::Crypto => news_coin(sym).to_lowercase(),
        _ => sym.ticker().to_lowercase(),
    };
    if ticker.len() >= 3 && !terms.contains(&ticker) {
        terms.push(ticker);
    }
    let india = indian(sym);
    // General feeds keep only headlines naming the symbol; an Indian
    // index's news is the market's news, so it keeps them all.
    let feed = |url: &'static str, publisher: &'static str, all: bool| -> Fetch {
        let terms = terms.clone();
        Box::new(move || {
            let items = parse_rss(&get_text(url)?, publisher);
            Ok(items
                .into_iter()
                .filter(|n| all || mentions(&n.title, &terms))
                .collect())
        })
    };
    let mut sources: Vec<Fetch> = Vec::new();
    match sym.kind {
        AssetKind::Crypto => {
            let q = format!("\"{name}\" crypto");
            sources.push(Box::new(move || google_news(&q, false)));
            sources.push(feed(
                "https://www.coindesk.com/arc/outboundfeeds/rss/",
                "CoinDesk",
                false,
            ));
            sources.push(feed("https://cointelegraph.com/rss", "Cointelegraph", false));
            sources.push(feed("https://decrypt.co/feed", "Decrypt", false));
            sources.push(feed("https://www.theblock.co/rss.xml", "The Block", false));
        }
        _ => {
            let q = match sym.kind {
                AssetKind::Stock if india => format!("\"{name}\" share"),
                AssetKind::Stock | AssetKind::Fund => format!("\"{name}\" stock"),
                AssetKind::Commodity => format!("{name} price"),
                _ => name.clone(),
            };
            sources.push(Box::new(move || google_news(&q, india)));
            let yq = news_query(sym);
            sources.push(Box::new(move || {
                let url = format!(
                    "https://query2.finance.yahoo.com/v1/finance/search?q={}&quotesCount=0&newsCount=15",
                    yq.replace('^', "%5E").replace('=', "%3D")
                );
                Ok(parse_news(&provider::get_json(&provider::agent(), &url)?))
            }));
            if india {
                let all = sym.kind == AssetKind::Index;
                sources.push(feed(
                    "https://economictimes.indiatimes.com/markets/rssfeeds/1977021501.cms",
                    "The Economic Times",
                    all,
                ));
                sources.push(feed("https://www.livemint.com/rss/markets", "Mint", all));
            }
        }
    }
    let results: Vec<Result<Vec<NewsItem>>> = std::thread::scope(|s| {
        let handles: Vec<_> = sources.into_iter().map(|f| s.spawn(f)).collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or(Err(Error::Offline)))
            .collect()
    });
    let mut first_err = None;
    let mut items = Vec::new();
    for r in results {
        match r {
            Ok(v) => items.extend(v),
            Err(e) => {
                first_err.get_or_insert(e);
            }
        }
    }
    if items.is_empty()
        && let Some(e) = first_err
    {
        return Err(e);
    }
    Ok(merge(items, provider::now_ms()))
}

/// Newest first, a story once, nothing older than two weeks, at most 50.
fn merge(mut items: Vec<NewsItem>, now: i64) -> Vec<NewsItem> {
    items.retain(|n| n.time == 0 || now - n.time < 14 * 86_400_000);
    items.sort_by_key(|n| std::cmp::Reverse(n.time));
    let mut seen = std::collections::HashSet::new();
    items.retain(|n| seen.insert(title_key(&n.title)));
    items.truncate(50);
    items
}

#[cfg(test)]
mod tests {

    use super::*;

    fn pair(id: &str, base: &str, quote: &str) -> Symbol {
        Symbol {
            id: id.into(),
            description: format!("{base} / {quote}"),
            kind: AssetKind::Crypto,
            currency: quote.into(),
            tick_size: 0.01,
            min_qty: 0.0,
            timezone: "UTC".into(),
        }
    }

    /// Coins that moved the same keep their places, whatever order the
    /// exchanges answer in.
    #[test]
    fn equal_movers_keep_their_places() {
        let coins = ["ADA", "BNB", "DOT", "LTC", "SOL", "XRP"];
        let mut known = Vec::new();
        let mut ticks = Vec::new();
        for c in coins {
            for e in ["BINANCE", "BYBIT"] {
                let id = format!("{e}:{c}USDT");
                known.push(pair(&id, c, "USDT"));
                ticks.push(Tick {
                    id,
                    last: 10.0,
                    change_pct: 5.0,
                    turnover: 2e6,
                });
            }
        }
        let want: Vec<String> = coins.iter().map(|c| format!("BINANCE:{c}USDT")).collect();
        for kind in [HotKind::Gainers, HotKind::Losers, HotKind::Volume] {
            for _ in 0..5 {
                ticks.reverse();
                ticks.rotate_left(5);
                let got: Vec<String> = crypto_movers(&ticks, &known, kind)
                    .into_iter()
                    .map(|r| r.symbol.id)
                    .collect();
                assert_eq!(got, want);
            }
        }
    }

    /// Only pairs their exchange still trades (a dead one keeps its last
    /// day in Binance's tickers), no stablecoins or tiny pairs, each coin
    /// once from where it trades the most.
    #[test]
    fn crypto_movers_come_from_every_exchange_once_each() {
        let binance: serde_json::Value = serde_json::from_str(
            r#"[
            {"symbol":"BTCUSDT","lastPrice":"60000","priceChangePercent":"2.5","quoteVolume":"900000000"},
            {"symbol":"USDCUSDT","lastPrice":"1","priceChangePercent":"0.01","quoteVolume":"999999999"},
            {"symbol":"CREAMUSDT","lastPrice":"3","priceChangePercent":"65","quoteVolume":"5000000"},
            {"symbol":"ETHBTC","lastPrice":"0.05","priceChangePercent":"9","quoteVolume":"10"},
            {"symbol":"SOLUSDT","lastPrice":"150","priceChangePercent":"-4","quoteVolume":"300000000"},
            {"symbol":"TINYUSDT","lastPrice":"0.1","priceChangePercent":"80","quoteVolume":"20000"}
        ]"#,
        )
        .unwrap();
        let bybit: serde_json::Value = serde_json::from_str(
            r#"{"result":{"list":[
            {"symbol":"SOLUSDT","lastPrice":"150.2","price24hPcnt":"-0.03","turnover24h":"100000000"},
            {"symbol":"NEWUSDT","lastPrice":"2","price24hPcnt":"0.4","turnover24h":"8000000"},
            {"symbol":"BTC3LUSDT","lastPrice":"2","price24hPcnt":"0.9","turnover24h":"8000000"}
        ]}}"#,
        )
        .unwrap();
        let coinbase: serde_json::Value = serde_json::from_str(
            r#"{"products":[
            {"product_type":"SPOT","base_currency_id":"BTC","quote_currency_id":"USD","price":"60010","price_percentage_change_24h":"2.4","approximate_quote_24h_volume":"2000000000"}
        ]}"#,
        )
        .unwrap();
        let bitfinex: serde_json::Value = serde_json::from_str(r#"[["tSOLUST",1,1,1,1,1,0.1,150,10]]"#).unwrap();
        let known = vec![
            pair("BINANCE:BTCUSDT", "BTC", "USDT"),
            pair("BINANCE:USDCUSDT", "USDC", "USDT"),
            pair("BINANCE:ETHBTC", "ETH", "BTC"),
            pair("BINANCE:SOLUSDT", "SOL", "USDT"),
            pair("BINANCE:TINYUSDT", "TINY", "USDT"),
            pair("BYBIT:SOLUSDT", "SOL", "USDT"),
            pair("BYBIT:NEWUSDT", "NEW", "USDT"),
            pair("BYBIT:BTC3LUSDT", "BTC3L", "USDT"),
            pair("COINBASE:BTCUSD", "BTC", "USD"),
            pair("BITFINEX:SOLUSDT", "SOL", "USDT"),
        ];
        let mut ticks = binance_ticks(&binance);
        ticks.extend(bybit_ticks(&bybit));
        ticks.extend(coinbase_ticks(&coinbase));
        ticks.extend(bitfinex_ticks(&bitfinex));
        let g = crypto_movers(&ticks, &known, HotKind::Gainers);
        let ids: Vec<&str> = g.iter().map(|r| r.symbol.id.as_str()).collect();
        // CREAM isn't in Binance's list of trading pairs; TINY trades too little.
        assert_eq!(ids, ["BYBIT:NEWUSDT", "COINBASE:BTCUSD", "BINANCE:SOLUSDT"]);
        // Coinbase's own price and change, where BTC trades the most.
        assert_eq!((g[1].last, g[1].change_pct), (60010.0, 2.4));
        let l = crypto_movers(&ticks, &known, HotKind::Losers);
        assert_eq!(l[0].symbol.id, "BINANCE:SOLUSDT");
        assert!((bybit_ticks(&bybit)[0].change_pct + 3.0).abs() < 1e-9);
        let v = crypto_movers(&ticks, &known, HotKind::Volume);
        assert_eq!(v[0].symbol.id, "COINBASE:BTCUSD");
        let okx: serde_json::Value = serde_json::from_str(
            r#"{"data":[{"instId":"BTC-USDT","last":"110","open24h":"100","volCcy24h":"5000000"}]}"#,
        )
        .unwrap();
        let o = &okx_ticks(&okx)[0];
        assert_eq!(o.id, "OKX:BTCUSDT");
        assert!((o.change_pct - 10.0).abs() < 1e-9);
    }

    #[test]
    fn news_and_screener_replies_parse() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"news":[{"title":"A","publisher":"P","link":"https://x","providerPublishTime":1700000000}]}"#,
        )
        .unwrap();
        let n = parse_news(&v);
        assert_eq!(n[0].time, 1_700_000_000_000);
        let v: serde_json::Value = serde_json::from_str(
            r#"{"finance":{"result":[{"quotes":[{"symbol":"AAPL","exchange":"NMS","shortName":"Apple","regularMarketPrice":200.5,"regularMarketChangePercent":1.2,"regularMarketVolume":5000}]}]}}"#,
        )
        .unwrap();
        let r = parse_yahoo_screener(&v);
        assert_eq!(r[0].symbol.id, "NASDAQ:AAPL");
        let btc = Symbol::bare("BINANCE:BTCUSDT");
        assert_eq!(news_coin(&btc), "BTC");
        let rss = "<rss><channel><item><title><![CDATA[Bitcoin &amp; friends]]></title><link>https://a/b</link>\
                   <pubDate>Sat, 10 Oct 2026 06:45:51 +0000</pubDate></item></channel></rss>";
        let n = parse_rss(rss, "X");
        assert_eq!(n[0].title, "Bitcoin & friends");
        assert!(n[0].time > 1_790_000_000_000);
        // Google News: the outlet comes from <source>, and leaves the title.
        let rss = "<rss><item><title>Infosys falls 4% - Reuters</title><link>https://g/1</link>\
                   <pubDate>Mon, 26 Oct 2026 03:50:00 GMT</pubDate><source url=\"https://r\">Reuters</source></item></rss>";
        let n = parse_rss(rss, "Google News");
        assert_eq!(
            (n[0].title.as_str(), n[0].publisher.as_str()),
            ("Infosys falls 4%", "Reuters")
        );
    }

    #[test]
    fn news_names_matching_and_merging() {
        let s = |id: &str, desc: &str, kind| Symbol {
            description: desc.into(),
            kind,
            ..Symbol::bare(id)
        };
        assert_eq!(
            news_name(&s("BINANCE:SOLUSDT", "SOL / USDT", AssetKind::Crypto)),
            "Solana"
        );
        assert_eq!(
            news_name(&s("NSE:INFY", "Infosys Limited", AssetKind::Stock)),
            "Infosys"
        );
        assert_eq!(news_name(&s("NASDAQ:AAPL", "Apple Inc.", AssetKind::Stock)), "Apple");
        assert_eq!(
            news_name(&s("NSE:NIFTY", "Nifty 50 Index", AssetKind::Index)),
            "Nifty 50"
        );
        assert_eq!(news_name(&s("NSE:TCS", "", AssetKind::Stock)), "TCS");
        // Any quote a pair has (issue raised in pull request #120), and
        // coins counted in thousands.
        assert_eq!(news_name(&s("BINANCE:BTCFDUSD", "", AssetKind::Crypto)), "Bitcoin");
        assert_eq!(news_name(&s("BINANCE:ETHTRY", "", AssetKind::Crypto)), "Ethereum");
        assert_eq!(news_name(&s("KRAKEN:SOLGBP", "SOL / GBP", AssetKind::Crypto)), "Solana");
        assert_eq!(news_name(&s("BINANCE:1000PEPEUSDT.P", "", AssetKind::Crypto)), "Pepe");
        assert_eq!(
            news_name(&s("FX:EURUSD", "Euro / U.S. Dollar", AssetKind::Forex)),
            "EUR/USD"
        );
        assert_eq!(news_query(&Symbol::bare("US:BRK.B")), "BRK-B");
        let terms = vec!["solana".to_string(), "sol".to_string()];
        assert!(mentions("Mirae issues tokenized notes on Solana", &terms));
        assert!(!mentions("A solution for stablecoins", &terms));
        assert!(mentions(
            "Reliance Industries Q2 beats",
            &["reliance industries".into()]
        ));
        let item = |title: &str, time| NewsItem {
            title: title.into(),
            publisher: String::new(),
            link: String::new(),
            time,
        };
        let now = 100 * 86_400_000;
        let m = merge(
            vec![
                item("Old", 1),
                item("Infosys falls 4%", now - 5),
                item("Infosys falls 4%.", now - 2),
                item("New", now - 1),
            ],
            now,
        );
        let titles: Vec<&str> = m.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(titles, ["New", "Infosys falls 4%."]);
    }
}
