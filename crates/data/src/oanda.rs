//! OANDA v20 for forex and CFDs: REST candles (mid prices) and the HTTP
//! pricing stream, built into bars (volume is the tick count, as OANDA's
//! own). Days are aligned to 00:00 UTC. Needs an API token and account id;
//! practice accounts use the fxpractice hosts.

use crate::builder::BarBuilder;
use crate::provider::{self, Error, Live, Provider, Result, num};
use opentern_core::{AssetKind, Bar, Symbol, Timeframe, Unit};
use std::io::BufRead;
use std::time::Duration;

pub struct Oanda {
    agent: provider::Shared,
    token: String,
    account: String,
    live: bool,
}

const COUNT: usize = 5000;

pub fn granularity(tf: Timeframe) -> Option<&'static str> {
    Some(match (tf.unit, tf.count) {
        (Unit::Second, 5) => "S5",
        (Unit::Second, 10) => "S10",
        (Unit::Second, 15) => "S15",
        (Unit::Second, 30) => "S30",
        (Unit::Minute, 1) => "M1",
        (Unit::Minute, 2) => "M2",
        (Unit::Minute, 4) => "M4",
        (Unit::Minute, 5) => "M5",
        (Unit::Minute, 10) => "M10",
        (Unit::Minute, 15) => "M15",
        (Unit::Minute, 30) => "M30",
        (Unit::Hour, 1) => "H1",
        (Unit::Hour, 2) => "H2",
        (Unit::Hour, 3) => "H3",
        (Unit::Hour, 4) => "H4",
        (Unit::Hour, 6) => "H6",
        (Unit::Hour, 8) => "H8",
        (Unit::Hour, 12) => "H12",
        (Unit::Day, 1) => "D",
        (Unit::Week, 1) => "W",
        (Unit::Month, 1) => "M",
        _ => return None,
    })
}

/// "OANDA:EURUSD" → "EUR_USD"; "OANDA:HK33HKD" → "HK33_HKD". OANDA's quote
/// currency is always the last three letters, whatever it is (HKD, CHF…).
/// Anything that isn't letters and digits goes as typed (OANDA says no).
pub fn instrument(sym: &Symbol) -> String {
    let t = sym.ticker();
    if t.len() > 3 && t.chars().all(|c| c.is_ascii_alphanumeric()) {
        let cut = t.len() - 3;
        format!("{}_{}", &t[..cut], &t[cut..])
    } else {
        t.to_string()
    }
}

/// OANDA's days run 17:00 to 17:00 New York, forex's trading day (its own
/// default), as on TradingView and MetaTrader: five a week, Monday to
/// Friday, where UTC days made a two-hour Sunday "day". Hour bars follow
/// (4h: 17:00, 21:00, 01:00 ...), as the resampler builds other pairs'
/// (`resample::Day::Forex`). Weeks and months are built from the days.
const ALIGNMENT: &str = "dailyAlignment=17&alignmentTimezone=America%2FNew_York";

/// A day opens at 17:00 New York the evening before: dated by its trading
/// day (`resample::forex_date`), at 00:00 UTC like every source's days.
fn date_days(tf: Timeframe, mut bars: Vec<Bar>) -> Vec<Bar> {
    if !tf.is_intraday() {
        for b in &mut bars {
            b.time = crate::resample::forex_date(b.time);
        }
    }
    bars
}

/// The clock a live stream's bars are built on: New York's, so the 17:00
/// grid holds across a clock change, with forex's trading days.
fn builder(tf: Timeframe, last: Option<Bar>) -> BarBuilder {
    let ny = jiff::tz::TimeZone::get("America/New_York").unwrap_or(jiff::tz::TimeZone::UTC);
    BarBuilder::new(tf, ny, last).forex_days()
}

pub(crate) fn parse_candles(v: &serde_json::Value) -> Result<Vec<Bar>> {
    if let Some(m) = v["errorMessage"].as_str() {
        return Err(Error::Bad(format!("OANDA: {m}")));
    }
    let empty = Vec::new();
    Ok(v["candles"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter_map(|c| {
            let m = &c["mid"];
            Some(Bar {
                time: provider::parse_time(c["time"].as_str()?)?,
                open: num(&m["o"])?,
                high: num(&m["h"])?,
                low: num(&m["l"])?,
                close: num(&m["c"])?,
                quote_volume: None,
                volume: c["volume"].as_f64().unwrap_or(0.0),
            })
        })
        .collect())
}

/// The account's instruments reply → symbols: "EUR_USD" → `OANDA:EURUSD`.
/// CURRENCY is forex, METAL a spot commodity; a CFD is a coin ("BTC_USD"),
/// a commodity ("BCO_USD", "WTICO_USD") or, like the indices, bonds and
/// yields, an index ("SPX500_USD", "USB10Y_USD").
pub(crate) fn parse_instruments(v: &serde_json::Value) -> Result<Vec<Symbol>> {
    if let Some(m) = v["errorMessage"].as_str() {
        return Err(Error::Bad(format!("OANDA: {m}")));
    }
    let empty = Vec::new();
    Ok(v["instruments"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter_map(|i| {
            let name = i["name"].as_str()?;
            let base = name.split('_').next().unwrap_or(name);
            let kind = match i["type"].as_str()? {
                "CURRENCY" => AssetKind::Forex,
                "METAL" => AssetKind::Commodity,
                "CFD" if crate::feeds::COINS.iter().any(|(b, _)| *b == base) || OANDA_COINS.contains(&base) => {
                    AssetKind::Crypto
                }
                "CFD" if COMMODITY_CFDS.contains(&base) => AssetKind::Commodity,
                // Indices, bonds and yields: no bond kind exists, so they
                // sit under Indices.
                "CFD" => AssetKind::Index,
                _ => return None,
            };
            let ticker: String = name.chars().filter(|c| *c != '_').collect();
            Some(Symbol {
                id: format!("OANDA:{ticker}"),
                description: i["displayName"].as_str().unwrap_or(name).replace('/', " / "),
                kind,
                currency: ticker.get(ticker.len().saturating_sub(3)..).unwrap_or("USD").into(),
                tick_size: if kind == AssetKind::Forex {
                    opentern_core::forex_tick(&ticker)
                } else {
                    10f64.powi(-i["displayPrecision"].as_i64().unwrap_or(2) as i32)
                },
                min_qty: 0.0,
                timezone: "UTC".into(),
            })
        })
        .collect())
}

/// OANDA's coins that `feeds::COINS` doesn't carry (it keeps 30).
const OANDA_COINS: [&str; 2] = ["EOS", "NEO"];

/// OANDA's commodity CFD bases ("BCO_USD" is Brent, "WTICO_USD" WTI).
const COMMODITY_CFDS: [&str; 8] = ["BCO", "WTICO", "NATGAS", "CORN", "SOYBN", "WHEAT", "SUGAR", "COPPER"];

/// A pricing-stream line → (time, mid price).
pub(crate) fn parse_price(v: &serde_json::Value) -> Option<(i64, f64)> {
    if v["type"] != "PRICE" {
        return None;
    }
    let bid = num(&v["bids"][0]["price"])?;
    let ask = num(&v["asks"][0]["price"])?;
    Some((provider::parse_time(v["time"].as_str()?)?, (bid + ask) / 2.0))
}

impl Oanda {
    pub fn new(token: &str, account: &str, live: bool) -> Oanda {
        Oanda {
            agent: provider::Shared,
            token: token.into(),
            account: account.into(),
            live,
        }
    }

    fn rest(&self) -> &'static str {
        if self.live {
            "https://api-fxtrade.oanda.com"
        } else {
            "https://api-fxpractice.oanda.com"
        }
    }

    /// One cheap request that needs the token and the account (`check`).
    pub fn check(&self) -> Result<()> {
        let url = format!("{}/v3/accounts/{}/summary", self.rest(), self.account);
        let auth = format!("Bearer {}", self.token);
        provider::get_json_with(&self.agent, &url, &[("Authorization", &auth)]).map(|_| ())
    }

    /// The account's tradable instruments (what symbol search lists).
    pub fn instruments(&self) -> Result<Vec<Symbol>> {
        let url = format!("{}/v3/accounts/{}/instruments", self.rest(), self.account);
        let auth = format!("Bearer {}", self.token);
        parse_instruments(&provider::get_json_with(
            &self.agent,
            &url,
            &[("Authorization", &auth)],
        )?)
    }

    fn candles(&self, sym: &Symbol, tf: Timeframe, query: &str) -> Result<Vec<Bar>> {
        let g = granularity(tf).ok_or_else(|| Error::Bad(format!("OANDA has no {} bars", tf.label())))?;
        let url = format!(
            "{}/v3/instruments/{}/candles?granularity={g}&price=M&{ALIGNMENT}{query}",
            self.rest(),
            instrument(sym)
        );
        let auth = format!("Bearer {}", self.token);
        Ok(date_days(
            tf,
            parse_candles(&provider::get_json_with(
                &self.agent,
                &url,
                &[("Authorization", &auth)],
            )?)?,
        ))
    }
}

impl Provider for Oanda {
    /// `FX:` pairs from OANDA keep their bars apart from Yahoo's.
    fn cache_id(&self, sym: &Symbol) -> String {
        if sym.exchange() == "OANDA" {
            sym.id.clone()
        } else {
            format!("{}#oanda", sym.id)
        }
    }

    fn whole_history(&self, _tf: Timeframe) -> bool {
        // `latest` asks for one page of at most `COUNT` candles.
        false
    }

    fn natives(&self) -> Vec<Timeframe> {
        [
            "5s", "15s", "30s", "1m", "5m", "15m", "30m", "1h", "2h", "4h", "6h", "8h", "12h", "1D",
        ]
        .iter()
        .filter_map(|s| Timeframe::parse(s))
        .collect()
    }

    fn latest(&self, sym: &Symbol, tf: Timeframe, n: usize) -> Result<Vec<Bar>> {
        self.candles(sym, tf, &format!("&count={}", n.clamp(1, COUNT)))
    }

    fn since(&self, sym: &Symbol, tf: Timeframe, start: i64) -> Result<Vec<Bar>> {
        let mut out: Vec<Bar> = Vec::new();
        // A day dated `start` opened at 17:00 New York the evening before.
        let mut from = if tf.is_intraday() { start } else { start - 7 * 3_600_000 };
        loop {
            let page = self.candles(sym, tf, &format!("&from={}&count={COUNT}", provider::rfc3339(from)))?;
            let n = page.len();
            for b in page {
                if b.time >= start && out.last().is_none_or(|l| b.time > l.time) {
                    out.push(b);
                }
            }
            match out.last() {
                Some(l) if n >= COUNT => from = l.time + 1,
                _ => return Ok(out),
            }
        }
    }

    fn before(&self, sym: &Symbol, tf: Timeframe, end: i64, n: usize) -> Result<Vec<Bar>> {
        provider::page_back(
            |e| {
                self.candles(
                    sym,
                    tf,
                    &format!("&to={}&count={}", provider::rfc3339(e + 1000), n.clamp(1, COUNT)),
                )
            },
            end,
            n,
        )
    }

    fn stream(&self, sym: &Symbol, tf: Timeframe, sink: &mut dyn FnMut(Live) -> bool) -> Result<()> {
        let last = self.latest(sym, tf, 1)?.pop();
        let mut builder = builder(tf, last);
        let host = if self.live {
            "https://stream-fxtrade.oanda.com"
        } else {
            "https://stream-fxpractice.oanda.com"
        };
        let url = format!(
            "{host}/v3/accounts/{}/pricing/stream?instruments={}",
            self.account,
            instrument(sym)
        );
        // A stream: no overall timeout, but give up if it goes quiet (OANDA
        // sends a heartbeat every 5 seconds).
        let agent: ureq::Agent = opentern_core::net::agent_builder()
            .timeout_global(None)
            .timeout_recv_body(Some(Duration::from_secs(30)))
            .build()
            .into();
        let auth = format!("Bearer {}", self.token);
        let resp = agent
            .get(&url)
            .header("Authorization", &auth)
            .call()
            .map_err(|e| match e {
                ureq::Error::StatusCode(401 | 403) => {
                    Error::Bad("OANDA refused the token. Check it in Settings → Data providers.".into())
                }
                _ => Error::Offline,
            })?;
        let reader = std::io::BufReader::new(resp.into_body().into_reader());
        for line in reader.lines() {
            let line = line.map_err(|_| Error::Offline)?;
            let item = serde_json::from_str::<serde_json::Value>(&line)
                .ok()
                .and_then(|v| parse_price(&v))
                .map(|(t, p)| Live::Bar(builder.trade(t, p, 1.0)))
                .unwrap_or(Live::Idle);
            if !sink(item) {
                return Ok(());
            }
        }
        Err(Error::Offline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Days run 17:00 to 17:00 New York, dated by their trading day, and
    /// hour bars follow; history and the live stream alike, across the
    /// clock change (8 Mar 2026).
    #[test]
    fn days_run_from_five_in_new_york() {
        let tf = |s: &str| Timeframe::parse(s).unwrap();
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let bar = |t| Bar {
            time: t,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            quote_volume: None,
            volume: 1.0,
        };
        assert!(ALIGNMENT.contains("dailyAlignment=17&alignmentTimezone=America%2FNew_York"));
        assert!(
            !Oanda::new("t", "a", false).natives().contains(&tf("1W")),
            "weeks are built from days"
        );
        // Thursday 17:00 EST opens Friday's day; Sunday 17:00 EDT Monday's.
        let days = date_days(
            tf("1D"),
            vec![bar(ms("2026-03-05T22:00:00Z")), bar(ms("2026-03-08T21:00:00Z"))],
        );
        assert_eq!(days[0].time, ms("2026-03-06T00:00:00Z"));
        assert_eq!(days[1].time, ms("2026-03-09T00:00:00Z"));
        let hours = date_days(tf("4h"), vec![bar(ms("2026-03-08T21:00:00Z"))]);
        assert_eq!(hours[0].time, ms("2026-03-08T21:00:00Z"), "hour bars keep their open");
        // Live: Friday 13:00 EST was the last 4h bar of the week.
        let b = builder(tf("4h"), Some(bar(ms("2026-03-06T18:00:00Z"))));
        assert_eq!(
            b.bucket(ms("2026-03-08T21:30:00Z")),
            ms("2026-03-08T21:00:00Z"),
            "Sunday 17:30 EDT"
        );
        assert_eq!(
            b.bucket(ms("2026-03-09T06:00:00Z")),
            ms("2026-03-09T05:00:00Z"),
            "Monday 02:00 EDT"
        );
        let d = builder(tf("1D"), None);
        assert_eq!(
            d.bucket(ms("2026-03-06T21:59:00Z")),
            ms("2026-03-06T00:00:00Z"),
            "Friday 16:59 EST"
        );
        assert_eq!(
            d.bucket(ms("2026-03-08T21:30:00Z")),
            ms("2026-03-09T00:00:00Z"),
            "Sunday 17:30 EDT"
        );
        assert_eq!(
            d.bucket(ms("2026-03-09T20:59:00Z")),
            ms("2026-03-09T00:00:00Z"),
            "Monday 16:59 EDT"
        );
        assert_eq!(
            d.bucket(ms("2026-03-09T21:00:00Z")),
            ms("2026-03-10T00:00:00Z"),
            "Monday 17:00 EDT"
        );
        let w = builder(tf("1W"), None);
        assert_eq!(
            w.bucket(ms("2026-03-08T21:30:00Z")),
            ms("2026-03-09T00:00:00Z"),
            "a week from Sunday's open"
        );
    }

    #[test]
    fn parses_candles_and_prices() {
        let v = serde_json::json!({"instrument":"EUR_USD","granularity":"H1","candles":[
            {"complete":true,"volume":120,"time":"2024-01-02T14:00:00.000000000Z","mid":{"o":"1.09400","h":"1.09500","l":"1.09300","c":"1.09450"}}]});
        let b = parse_candles(&v).unwrap();
        assert_eq!((b[0].time, b[0].close, b[0].volume), (1_704_204_000_000, 1.0945, 120.0));
        assert!(parse_candles(&serde_json::json!({"errorMessage":"Insufficient authorization"})).is_err());
        let p = serde_json::json!({"type":"PRICE","time":"2024-01-02T14:00:01.000000000Z","bids":[{"price":"1.09440"}],"asks":[{"price":"1.09460"}]});
        assert_eq!(parse_price(&p), Some((1_704_204_001_000, 1.0945)));
        assert_eq!(parse_price(&serde_json::json!({"type":"HEARTBEAT"})), None);
        assert_eq!(instrument(&Symbol::bare("OANDA:EURUSD")), "EUR_USD");
        assert_eq!(instrument(&Symbol::bare("OANDA:XAUUSD")), "XAU_USD");
        for (t, want) in [
            ("WTICOUSD", "WTICO_USD"),
            ("BCOUSD", "BCO_USD"),
            ("NATGASUSD", "NATGAS_USD"),
            // Quotes `split_pair` doesn't know: always the last three letters.
            ("HK33HKD", "HK33_HKD"),
            ("CH20CHF", "CH20_CHF"),
            ("AU200AUD", "AU200_AUD"),
            ("USB10YUSD", "USB10Y_USD"),
            // Typed oddities go as they are, never cut inside a letter.
            ("AÄBC", "AÄBC"),
            ("EUR_USD", "EUR_USD"),
        ] {
            assert_eq!(instrument(&Symbol::bare(&format!("OANDA:{t}"))), want);
        }
        // Every spot commodity we list maps to an OANDA name.
        for s in opentern_core::spot_commodities() {
            assert!(instrument(&s).ends_with("_USD"), "{}", s.id);
        }
    }

    #[test]
    fn parses_the_accounts_instruments() {
        let v = serde_json::json!({"instruments":[
            {"name":"EUR_USD","type":"CURRENCY","displayName":"EUR/USD","displayPrecision":5},
            {"name":"USD_JPY","type":"CURRENCY","displayName":"USD/JPY","displayPrecision":3},
            {"name":"XAU_USD","type":"METAL","displayName":"Gold","displayPrecision":3},
            {"name":"SPX500_USD","type":"CFD","displayName":"S&P 500","displayPrecision":1},
            {"name":"BTC_USD","type":"CFD","displayName":"Bitcoin","displayPrecision":1},
            {"name":"EOS_USD","type":"CFD","displayName":"EOS","displayPrecision":4},
            {"name":"BCO_USD","type":"CFD","displayName":"Brent Crude Oil","displayPrecision":3},
            {"name":"USB10Y_USD","type":"CFD","displayName":"US 10Y T-Bond","displayPrecision":3}]});
        let s = parse_instruments(&v).unwrap();
        let ids: Vec<&str> = s.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "OANDA:EURUSD",
                "OANDA:USDJPY",
                "OANDA:XAUUSD",
                "OANDA:SPX500USD",
                "OANDA:BTCUSD",
                "OANDA:EOSUSD",
                "OANDA:BCOUSD",
                "OANDA:USB10YUSD"
            ]
        );
        assert_eq!(
            (s[0].kind, &s[0].currency[..], s[0].tick_size, &s[0].description[..]),
            (AssetKind::Forex, "USD", 0.00001, "EUR / USD")
        );
        assert_eq!(s[1].tick_size, 0.001, "yen pairs");
        assert_eq!((s[2].kind, s[2].tick_size), (AssetKind::Commodity, 0.001));
        assert_eq!(s[3].kind, AssetKind::Index);
        assert_eq!((s[4].kind, s[4].tick_size), (AssetKind::Crypto, 0.1));
        assert_eq!(s[5].kind, AssetKind::Crypto, "a coin feeds::COINS lacks");
        assert_eq!(s[6].kind, AssetKind::Commodity);
        assert_eq!((s[7].kind, &s[7].currency[..]), (AssetKind::Index, "USD"));
        assert!(parse_instruments(&serde_json::json!({"errorMessage":"Insufficient authorization"})).is_err());
    }
}
