//! Interactive Brokers through the Client Portal gateway (the small Java
//! service IBKR provides; run it and log in, then point Opentern at it).
//! History from `marketdata/history`, live prices by polling snapshots once
//! a second. Needs market-data subscriptions on the IBKR account. Symbols
//! are `IBKR:AAPL` for US stocks and `IBKR:VOD.LSE` for a listing on an
//! exchange elsewhere (`opentern_core::calendar::ibkr_venue`); a space in
//! IBKR's ticker is a dot (`IBKR:BRK.B` is "BRK B"). Search asks the
//! gateway (`search`). Regular hours only, unless made with `outside_rth`
//! (the chart's EXT: pre-market and after hours).
//!
//! The night (with EXT): IBKR's documentation doesn't say whether
//! `outsideRth` covers it. If those bars have none, the same history is
//! asked for on its `OVERNIGHT` venue, and live prices at night come from
//! `<conid>@OVERNIGHT`. Not yet run against a real gateway.

use crate::builder::BarBuilder;
use crate::limits;
use crate::provider::{self, Error, Live, Provider, Result, num};
use opentern_core::calendar::ibkr_venue;
use opentern_core::{AssetKind, Bar, Symbol, Timeframe, Unit};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub struct Ibkr {
    /// For a gateway on this machine; one elsewhere uses the shared agent,
    /// which follows the proxy.
    local: Option<ureq::Agent>,
    base: String,
    /// Pre-market and after-hours bars and prices too (EXT on).
    outside_rth: bool,
}

pub fn bar_size(tf: Timeframe) -> Option<String> {
    Some(match (tf.unit, tf.count) {
        (Unit::Minute, n @ (1 | 2 | 3 | 5 | 10 | 15 | 30)) => format!("{n}min"),
        (Unit::Hour, n @ (1 | 2 | 3 | 4 | 8)) => format!("{n}h"),
        (Unit::Day, 1) => "1d".into(),
        (Unit::Week, 1) => "1w".into(),
        (Unit::Month, 1) => "1m".into(),
        _ => return None,
    })
}

/// A history period covering about `n` bars (the gateway caps a request
/// at 1,000 points).
fn period(tf: Timeframe, n: usize) -> String {
    let n = n.clamp(1, 1000) as i64;
    let ms = tf.millis().unwrap_or(30 * 86_400_000);
    // Stocks trade ~6.5h a day, 5 days a week: stretch intraday spans.
    let span_days = if tf.is_intraday() {
        (n * ms / 86_400_000).max(1) * 4
    } else {
        (n * ms / 86_400_000).max(1) * 7 / 5
    };
    if span_days <= 30 {
        format!("{span_days}d")
    } else if span_days <= 365 {
        format!("{}m", span_days / 30 + 1)
    } else {
        format!("{}y", (span_days / 365 + 1).min(15))
    }
}

pub(crate) fn parse_history(v: &serde_json::Value, daily: bool, tz: &jiff::tz::TimeZone) -> Result<Vec<Bar>> {
    if let Some(e) = v["error"].as_str() {
        return Err(Error::Bad(format!("IBKR: {e}")));
    }
    // Volumes come divided by this (issue #15: 40 for AAPL, exactly the
    // ratio to TWS's).
    let factor = v["volumeFactor"]
        .as_f64()
        .filter(|f| f.is_finite() && *f > 0.0)
        .unwrap_or(1.0);
    let empty = Vec::new();
    let mut bars: Vec<Bar> = v["data"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter_map(|b| {
            let t = provider::sane_ms(b["t"].as_i64()?)?;
            Some(Bar {
                time: if daily {
                    crate::resample::to_utc_midnight(t, tz)
                } else {
                    t
                },
                open: b["o"].as_f64()?,
                high: b["h"].as_f64()?,
                low: b["l"].as_f64()?,
                close: b["c"].as_f64()?,
                quote_volume: None,
                volume: b["v"].as_f64().unwrap_or(0.0) * factor,
            })
        })
        .collect();
    bars.sort_by_key(|b| b.time);
    Ok(bars)
}

/// IBKR's codes for US stock exchanges (`IBKR:AAPL`, no suffix).
const US: [&str; 5] = ["NASDAQ", "NYSE", "ARCA", "AMEX", "BATS"];

fn conid_of(c: &serde_json::Value) -> Option<String> {
    match &c["conid"] {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// `IBKR:VOD.LSE` → ("VOD", Some("LSE")); `IBKR:BRK.B` → ("BRK B", None).
fn split(sym: &Symbol) -> (String, Option<&str>) {
    let t = sym.ticker();
    let (t, venue) = match t.rsplit_once('.') {
        Some((t, v)) if ibkr_venue(v).is_some() => (t, Some(v)),
        _ => (t, None),
    };
    (t.replace('.', " "), venue)
}

/// The stock's contract id in a secdef search reply: the listing on
/// `venue` when given, else the US one, else the first.
pub(crate) fn parse_conid(v: &serde_json::Value, venue: Option<&str>) -> Option<String> {
    let rows = v.as_array()?;
    let on = |c: &&serde_json::Value| match venue {
        Some(x) => c["description"].as_str() == Some(x),
        None => c["description"].as_str().is_some_and(|d| US.contains(&d)),
    };
    match rows.iter().find(on) {
        Some(c) => conid_of(c),
        None if venue.is_none() => rows.iter().find_map(conid_of),
        None => None,
    }
}

/// The listing of exactly `ticker` on one of `venues` (a US or Indian
/// stock picked to come from IBKR): never a similarly named or foreign
/// one.
fn exact_contract(v: &serde_json::Value, ticker: &str, venues: &[&str]) -> Option<String> {
    v.as_array()?
        .iter()
        .find(|row| {
            row["description"].as_str().is_some_and(|d| venues.contains(&d))
                && row["symbol"].as_str().is_some_and(|s| s.trim() == ticker)
        })
        .and_then(conid_of)
}

/// A secdef search reply → the stock listings on exchanges we know the
/// hours of, each with its contract id.
pub(crate) fn parse_search(v: &serde_json::Value) -> Vec<(Symbol, String)> {
    let empty = Vec::new();
    v.as_array()
        .unwrap_or(&empty)
        .iter()
        .filter_map(|c| {
            let ticker = c["symbol"].as_str()?.trim();
            let venue = c["description"].as_str()?;
            let stock = c["sections"]
                .as_array()
                .is_some_and(|s| s.iter().any(|x| x["secType"] == "STK"));
            if !stock || ticker.is_empty() || !ticker.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == ' ') {
                return None;
            }
            let name = ticker.replace(' ', ".");
            let (id, currency, tz) = if US.contains(&venue) {
                (format!("IBKR:{name}"), "USD", "America/New_York")
            } else {
                let (v, cur) = ibkr_venue(venue)?;
                (format!("IBKR:{name}.{venue}"), cur, v.days().tz)
            };
            Some((
                Symbol {
                    id,
                    description: c["companyName"].as_str().unwrap_or(ticker).to_string(),
                    kind: AssetKind::Stock,
                    currency: currency.into(),
                    tick_size: 0.01,
                    min_qty: 0.0,
                    timezone: tz.into(),
                },
                conid_of(c)?,
            ))
        })
        .collect()
}

/// A snapshot row → (last price, day volume). Field 31 is the last price
/// (sometimes prefixed with "C" for a prior close). The day's volume is
/// 7762 in full; 87 is rounded for show ("1.2M"), and the change between
/// two of those is no bar's volume (issue #15: live bars 100x too high), so
/// it's used only when it's a plain number. None: no volume known.
pub(crate) fn parse_snapshot(v: &serde_json::Value) -> Option<(f64, Option<f64>)> {
    let row = v.as_array()?.first()?;
    let last = row["31"].as_str()?.trim_start_matches(['C', 'H']);
    let price: f64 = last.parse().ok()?;
    let vol = [&row["7762"], &row["87_raw"], &row["87"]]
        .into_iter()
        .find_map(num)
        .filter(|v| v.is_finite() && *v >= 0.0);
    Some((price, vol))
}

fn conids() -> &'static Mutex<HashMap<String, String>> {
    static C: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Whether a URL's host is this machine: exactly `localhost`, `127.0.0.1`
/// or `[::1]` (not `localhost.example.com`, which `contains` would pass).
fn is_loopback(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // Credentials before an @ aren't the host.
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if let Some(v6) = host_port.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    matches!(host.to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "::1")
}

/// Contracts whose `OVERNIGHT` history gave nothing, and when: not asked
/// again for a while (it's a second request for every load, and the gateway
/// takes 50 a minute).
fn no_nights() -> &'static Mutex<HashMap<String, Instant>> {
    static N: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    N.get_or_init(Default::default)
}
const NO_NIGHTS_FOR: Duration = Duration::from_secs(30 * 60);

/// Whether a night fell between two times (ms).
fn a_night_between(from: i64, to: i64) -> bool {
    let hour = 3_600_000;
    to - from > 4 * 24 * hour
        || opentern_core::calendar::us_night(to)
        || (0..=(to - from).max(0) / hour).any(|h| opentern_core::calendar::us_night(from + h * hour))
}

/// Whether a live price at `now` belongs on the chart: while the listing's
/// own market is open, and with EXT in US pre-market and after hours. (The
/// gateway repeats the last price all evening: it isn't trading.)
fn live_hours(sym: &Symbol, outside_rth: bool, now: i64) -> bool {
    use opentern_core::calendar::{Market, State, state, trading};
    let m = Market::of(sym);
    state(m, now) == State::Open || (outside_rth && trading(m, now))
}

/// Turns to ask for history: IBKR answers five at once.
struct Turns(Mutex<usize>);

/// One of them, given back when dropped.
struct Turn<'a>(&'a Turns);

impl Turns {
    fn out(&self) -> std::sync::MutexGuard<'_, usize> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// None while they're all taken. One is kept for charts.
    fn take(&self, chart: bool) -> Option<Turn<'_>> {
        let mut n = self.out();
        let free = *n < if chart { 4 } else { 3 };
        free.then(|| {
            *n += 1;
            Turn(self)
        })
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        *self.0.out() -= 1;
    }
}

fn unreachable(e: Error) -> Error {
    match e {
        Error::Offline => Error::Bad(
            "Can't reach the IBKR gateway. Start the Client Portal gateway and log in, then try again.".into(),
        ),
        e => e,
    }
}

impl Ibkr {
    pub fn new(base: &str) -> Ibkr {
        let base = base.trim_end_matches('/').to_string();
        // The gateway on this machine is reached directly, and its
        // self-signed certificate trusted; one elsewhere is neither.
        let local = is_loopback(&base).then(|| {
            ureq::Agent::config_builder()
                .proxy(None)
                .timeout_global(Some(Duration::from_secs(20)))
                .tls_config(ureq::tls::TlsConfig::builder().disable_verification(true).build())
                .build()
                .into()
        });
        Ibkr {
            local,
            base,
            outside_rth: false,
        }
    }

    /// With pre-market and after-hours bars (the chart's EXT).
    pub fn outside_rth(self, on: bool) -> Ibkr {
        Ibkr {
            outside_rth: on,
            ..self
        }
    }

    fn agent(&self) -> &ureq::Agent {
        static SHARED: provider::Shared = provider::Shared;
        self.local.as_ref().unwrap_or(&SHARED)
    }

    fn get(&self, path: &str) -> Result<serde_json::Value> {
        provider::get_json(self.agent(), &format!("{}/v1/api{path}", self.base)).map_err(unreachable)
    }

    /// (A turn is only held once the request may go: the quota's next place
    /// can be a minute off, and a chart mustn't wait behind a list there.)
    fn get_history(&self, path: &str) -> Result<serde_json::Value> {
        static TURNS: Turns = Turns(Mutex::new(0));
        let chart = limits::cancel_flag().is_some();
        let _turn = limits::wait_for(&limits::GATEWAY_HISTORY, || TURNS.take(chart))?;
        provider::get_json_in_turn(self.agent(), &format!("{}/v1/api{path}", self.base)).map_err(unreachable)
    }

    fn conid(&self, sym: &Symbol) -> Result<String> {
        if let Some(c) = conids().lock().unwrap_or_else(|e| e.into_inner()).get(&sym.id) {
            return Ok(c.clone());
        }
        let (ticker, venue) = split(sym);
        let v = self.get(&format!(
            "/iserver/secdef/search?symbol={}&secType=STK",
            crate::yahoo::urlencode(&ticker)
        ))?;
        let contract = match sym.exchange() {
            "IBKR" => parse_conid(&v, venue),
            e @ ("NSE" | "BSE") => exact_contract(&v, &ticker, &[e]),
            _ => exact_contract(&v, &ticker, &US),
        };
        let c = contract.ok_or_else(|| Error::Bad(format!("IBKR doesn't know {}.", sym.ticker())))?;
        conids()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(sym.id.clone(), c.clone());
        Ok(c)
    }

    /// Whether the gateway answers and is logged in (`check`): Offline
    /// when it doesn't answer.
    pub fn logged_in(&self) -> Result<bool> {
        let v = provider::get_json(self.agent(), &format!("{}/v1/api/iserver/auth/status", self.base))?;
        Ok(v["authenticated"].as_bool() == Some(true))
    }

    /// The stocks IBKR lists for `q` (search's `IBKR:` prefix). Their
    /// contract ids are kept, so a chart opens the listing picked.
    pub fn search(&self, q: &str) -> Result<Vec<Symbol>> {
        let v = self.get(&format!(
            "/iserver/secdef/search?symbol={}&secType=STK",
            crate::yahoo::urlencode(q)
        ))?;
        let found = parse_search(&v);
        let mut ids = conids().lock().unwrap_or_else(|e| e.into_inner());
        Ok(found
            .into_iter()
            .map(|(s, conid)| {
                ids.insert(s.id.clone(), conid);
                s
            })
            .collect())
    }

    fn history(&self, sym: &Symbol, tf: Timeframe, n: usize, end: Option<i64>) -> Result<Vec<Bar>> {
        let size = bar_size(tf).ok_or_else(|| Error::Bad(format!("IBKR has no {} bars", tf.label())))?;
        let conid = self.conid(sym)?;
        let q = self.history_path(&conid, &size, tf, n, end);
        let tz = jiff::tz::TimeZone::get(&sym.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
        let bars = parse_history(&self.get_history(&q)?, !tf.is_intraday(), &tz)?;
        Ok(self.with_nights(sym, tf, &conid, &q, bars, end, &tz))
    }

    /// `bars` with their nights, from the overnight venue if they came
    /// without any (`q` is what they were asked with).
    #[allow(clippy::too_many_arguments)]
    fn with_nights(
        &self,
        sym: &Symbol,
        tf: Timeframe,
        conid: &str,
        q: &str,
        bars: Vec<Bar>,
        end: Option<i64>,
        tz: &jiff::tz::TimeZone,
    ) -> Vec<Bar> {
        use opentern_core::calendar::{has_extended_hours, us_night};
        let Some(from) = bars.first().map(|b| b.time) else {
            return bars;
        };
        let wanted = self.outside_rth
            && tf.is_intraday()
            && has_extended_hours(sym)
            && !bars.iter().any(|b| us_night(b.time))
            && a_night_between(from, end.unwrap_or_else(provider::now_ms));
        let given_up = || {
            let n = no_nights().lock().unwrap_or_else(|e| e.into_inner());
            n.get(conid).is_some_and(|at| at.elapsed() < NO_NIGHTS_FOR)
        };
        if !wanted || given_up() {
            return bars;
        }
        let nights: Vec<Bar> = self
            .get_history(&format!("{q}&exchange=OVERNIGHT"))
            .and_then(|v| parse_history(&v, false, tz))
            .unwrap_or_default()
            .into_iter()
            .filter(|b| b.time >= from && us_night(b.time))
            .collect();
        if nights.is_empty() {
            let mut n = no_nights().lock().unwrap_or_else(|e| e.into_inner());
            n.insert(conid.to_string(), Instant::now());
        }
        crate::alpaca::with_nights(bars, nights)
    }

    /// The gateway's history request for `n` bars of `size`, ending at `end`.
    fn history_path(&self, conid: &str, size: &str, tf: Timeframe, n: usize, end: Option<i64>) -> String {
        let mut q = format!(
            "/iserver/marketdata/history?conid={conid}&period={}&bar={size}&outsideRth={}",
            period(tf, n),
            self.outside_rth
        );
        if let Some(e) = end {
            let t = jiff::Timestamp::from_millisecond(e)
                .map(|t| t.strftime("%Y%m%d-%H:%M:%S").to_string())
                .unwrap_or_default();
            q += &format!("&startTime={t}");
        }
        q
    }
}

impl Provider for Ibkr {
    fn cache_id(&self, sym: &Symbol) -> String {
        if sym.exchange() == "IBKR" {
            sym.id.clone()
        } else {
            format!("{}#ibkr", sym.id)
        }
    }

    fn whole_history(&self, _tf: Timeframe) -> bool {
        // The gateway's history reaches back a limited period per bar size.
        false
    }

    fn natives(&self) -> Vec<Timeframe> {
        ["1m", "2m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "1D", "1W", "1M"]
            .iter()
            .filter_map(|s| Timeframe::parse(s))
            .collect()
    }

    fn latest(&self, sym: &Symbol, tf: Timeframe, n: usize) -> Result<Vec<Bar>> {
        let mut bars = self.history(sym, tf, n, None)?;
        if bars.len() > n {
            bars.drain(..bars.len() - n);
        }
        Ok(bars)
    }

    fn since(&self, sym: &Symbol, tf: Timeframe, start: i64) -> Result<Vec<Bar>> {
        let ms = tf.millis().unwrap_or(86_400_000);
        let n = ((provider::now_ms() - start) / ms + 2).clamp(1, 1000) as usize;
        let mut bars = self.history(sym, tf, n, None)?;
        bars.retain(|b| b.time >= start);
        Ok(bars)
    }

    fn before(&self, sym: &Symbol, tf: Timeframe, end: i64, n: usize) -> Result<Vec<Bar>> {
        let mut bars = self.history(sym, tf, n, Some(end - 1))?;
        bars.retain(|b| b.time < end);
        if bars.len() > n {
            bars.drain(..bars.len() - n);
        }
        Ok(bars)
    }

    fn stream(&self, sym: &Symbol, tf: Timeframe, sink: &mut dyn FnMut(Live) -> bool) -> Result<()> {
        let conid = self.conid(sym)?;
        let last = self.latest(sym, tf, 1)?.pop();
        let tz = jiff::tz::TimeZone::get(&sym.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
        let mut builder = BarBuilder::new(tf, tz, last);
        let path = format!("/iserver/marketdata/snapshot?conids={conid}&fields=31,87,7762");
        let night_path = format!("/iserver/marketdata/snapshot?conids={conid}@OVERNIGHT&fields=31,87,7762");
        let nights = self.outside_rth && opentern_core::calendar::has_extended_hours(sym);
        // The night's price as first seen: it may be from before the night,
        // so bars start once it moves.
        let mut night_first: Option<(f64, Option<f64>)> = None;
        let mut prev_volume: Option<f64> = None;
        let mut next = Instant::now();
        loop {
            if Instant::now() >= next {
                next = Instant::now() + Duration::from_secs(1);
                let now = provider::now_ms();
                if nights && opentern_core::calendar::us_night(now) {
                    next += Duration::from_secs(1);
                    // (A gateway that doesn't know the venue answers with an
                    // error: the chart just has no night.)
                    let Some(seen) = self.get(&night_path).ok().and_then(|v| parse_snapshot(&v)) else {
                        next += Duration::from_secs(28);
                        continue;
                    };
                    let first = *night_first.get_or_insert(seen);
                    if seen != first {
                        let dv = match (prev_volume, seen.1) {
                            (Some(p), Some(v)) => (v - p).max(0.0),
                            _ => 0.0,
                        };
                        if !sink(Live::Bar(builder.trade(now, seen.0, dv))) {
                            return Ok(());
                        }
                    }
                    prev_volume = seen.1.or(prev_volume);
                    continue;
                }
                if night_first.take().is_some() {
                    prev_volume = None;
                }
                // The first snapshots after subscribing can be empty.
                if let Some((price, volume)) = parse_snapshot(&self.get(&path)?) {
                    // A new day starts the count again.
                    let dv = match (prev_volume, volume) {
                        (Some(p), Some(v)) => (v - p).max(0.0),
                        _ => 0.0,
                    };
                    prev_volume = volume.or(prev_volume);
                    // The snapshot moves in pre-market and after hours too:
                    // with EXT off those prices aren't the chart's.
                    if !live_hours(sym, self.outside_rth, now) {
                        continue;
                    }
                    if !sink(Live::Bar(builder.trade(now, price, dv))) {
                        return Ok(());
                    }
                    continue;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
            if !sink(Live::Idle) {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Four at once, the last for a chart, each given back.
    #[test]
    fn history_takes_turns() {
        let t = Turns(Mutex::new(0));
        let lists: Vec<_> = (0..5).filter_map(|_| t.take(false)).collect();
        assert_eq!(lists.len(), 3);
        let chart = t.take(true);
        assert!(chart.is_some() && t.take(true).is_none());
        drop(lists);
        assert!(t.take(false).is_some());
    }

    /// A gateway on this machine is reached directly; one elsewhere through
    /// the agent every source shares, which follows a changed proxy.
    #[test]
    fn a_gateway_elsewhere_follows_the_proxy() {
        let here = Ibkr::new("https://localhost:5000");
        assert!(here.agent().config().proxy().is_none());
        assert!(here.local.is_some());
        let away = Ibkr::new("https://gateway.example.com:5000/").outside_rth(true);
        assert!(away.local.is_none());
        assert!(!away.agent().config().tls_config().disable_verification());
    }

    #[test]
    fn a_market_source_uses_the_exact_listing() {
        let v = serde_json::json!([
            {"symbol":"ABC","description":"LSE","conid":1},
            {"symbol":"ABCD","description":"NASDAQ","conid":2},
            {"symbol":"BRK B","description":"NYSE","conid":3}
        ]);
        assert_eq!(exact_contract(&v, "ABC", &US), None);
        assert_eq!(exact_contract(&v, "BRK B", &US).as_deref(), Some("3"));
        assert_eq!(exact_contract(&v, "ABC", &["NSE"]), None);
    }

    #[test]
    fn only_this_machine_skips_the_certificate_check() {
        for ok in [
            "https://localhost:5000",
            "https://127.0.0.1:5000/",
            "https://[::1]:5000",
            "https://LOCALHOST",
        ] {
            assert!(is_loopback(ok), "{ok}");
        }
        for bad in [
            "https://localhost.attacker.example:5000",
            "https://127.0.0.1.attacker.example",
            "https://localhost@attacker.example",
            "https://attacker.example/://localhost",
            "https://attacker.example?x=://127.0.0.1",
        ] {
            assert!(!is_loopback(bad), "{bad}");
        }
    }

    /// EXT asks the gateway for pre-market and after hours; without it,
    /// regular hours only.
    #[test]
    fn ext_asks_for_outside_regular_hours() {
        let tf = Timeframe::parse("5m").unwrap();
        let plain = Ibkr::new("https://localhost:5000");
        assert!(
            plain
                .history_path("265598", "5mins", tf, 100, None)
                .contains("&outsideRth=false")
        );
        let ext = Ibkr::new("https://localhost:5000").outside_rth(true);
        let q = ext.history_path("265598", "5mins", tf, 100, None);
        assert!(q.starts_with("/iserver/marketdata/history?conid=265598&"), "{q}");
        assert!(q.contains("&bar=5mins&outsideRth=true"), "{q}");
    }

    /// A listing abroad follows its own market's hours, and the last price
    /// repeated after hours is no trade.
    #[test]
    fn live_prices_count_only_while_the_listing_trades() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let (us, london) = (Symbol::bare("IBKR:AAPL"), Symbol::bare("IBKR:VOD.LSE"));
        let morning = ms("2026-12-23T10:00:00Z");
        assert!(live_hours(&london, false, morning));
        assert!(!live_hours(&us, false, morning) && live_hours(&us, true, morning));
        let evening = ms("2026-12-26T18:00:00Z");
        assert!(!live_hours(&us, true, evening) && !live_hours(&london, true, evening));
        assert!(
            !live_hours(&us, true, ms("2026-12-24T04:30:00Z")),
            "the night has its own"
        );
    }

    #[test]
    fn a_span_knows_its_nights() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        assert!(!a_night_between(ms("2026-12-23T14:00:00Z"), ms("2026-12-23T21:00:00Z")));
        assert!(a_night_between(ms("2026-12-23T14:00:00Z"), ms("2026-12-24T14:00:00Z")));
        assert!(!a_night_between(ms("2026-12-25T14:00:00Z"), ms("2026-12-26T14:00:00Z")));
    }

    #[test]
    fn parses_history_conids_and_snapshots() {
        let ny = jiff::tz::TimeZone::get("America/New_York").unwrap();
        let v = serde_json::json!({"symbol":"AAPL","data":[{"o":185.0,"c":186.0,"h":187.0,"l":184.0,"v":1000.0,"t":1704205800000i64}]});
        let b = parse_history(&v, false, &ny).unwrap();
        assert_eq!((b[0].time, b[0].close), (1_704_205_800_000, 186.0));
        assert!(parse_history(&serde_json::json!({"error":"Chart data unavailable"}), false, &ny).is_err());
        assert_eq!(
            parse_conid(&serde_json::json!([{"conid":265598,"companyName":"APPLE INC"}]), None).as_deref(),
            Some("265598")
        );
        assert_eq!(
            parse_conid(&serde_json::json!([{"conid":"8314"}]), None).as_deref(),
            Some("8314")
        );
        let s = serde_json::json!([{"31":"C185.50","87":"1.2M","87_raw":1200000.0,"conid":265598}]);
        assert_eq!(parse_snapshot(&s), Some((185.5, Some(1_200_000.0))));
        // The full count first; a rounded one never.
        let s = serde_json::json!([{"31":"185.50","87":"1.2M","7762":"1234567"}]);
        assert_eq!(parse_snapshot(&s), Some((185.5, Some(1_234_567.0))));
        let s = serde_json::json!([{"31":"185.50","87":"1.2M"}]);
        assert_eq!(parse_snapshot(&s), Some((185.5, None)));
        let s = serde_json::json!([{"31":"185.50","87":"9500"}]);
        assert_eq!(parse_snapshot(&s), Some((185.5, Some(9500.0))));
        // History's volumes are scaled by `volumeFactor`.
        let v = serde_json::json!({"volumeFactor":40,"data":[{"o":1.0,"c":1.0,"h":1.0,"l":1.0,"v":25.0,"t":1704205800000i64}]});
        assert_eq!(parse_history(&v, false, &ny).unwrap()[0].volume, 1000.0);
        let v = serde_json::json!({"volumeFactor":0,"data":[{"o":1.0,"c":1.0,"h":1.0,"l":1.0,"v":25.0,"t":1704205800000i64}]});
        assert_eq!(parse_history(&v, false, &ny).unwrap()[0].volume, 25.0);
        assert_eq!(period(Timeframe::parse("1D").unwrap(), 500), "2y");
        assert_eq!(bar_size(Timeframe::parse("1h").unwrap()).as_deref(), Some("1h"));
    }

    /// A search reply as the gateway documents it: the listings on known
    /// exchanges, each with its own id, currency, hours and contract.
    #[test]
    fn search_finds_each_listing() {
        let v = serde_json::json!([
            {"conid":"13280","companyName":"VODAFONE GROUP PLC-SP ADR","symbol":"VOD","description":"NASDAQ",
             "sections":[{"secType":"STK"},{"secType":"OPT"}]},
            {"conid":"81875","companyName":"VODAFONE GROUP PLC","symbol":"VOD","description":"LSE",
             "sections":[{"secType":"STK"}]},
            {"conid":"999","companyName":"Somewhere","symbol":"VOD","description":"NOWHERE",
             "sections":[{"secType":"STK"}]},
            {"conid":"72063691","companyName":"BERKSHIRE HATHAWAY INC-CL B","symbol":"BRK B","description":"NYSE",
             "sections":[{"secType":"STK"}]},
            {"conid":"5","companyName":"An index","symbol":"VODX","description":"LSE",
             "sections":[{"secType":"IND"}]}]);
        let found = parse_search(&v);
        let ids: Vec<(&str, &str, &str, &str)> = found
            .iter()
            .map(|(s, c)| (s.id.as_str(), s.currency.as_str(), s.timezone.as_str(), c.as_str()))
            .collect();
        assert_eq!(
            ids,
            [
                ("IBKR:VOD", "USD", "America/New_York", "13280"),
                ("IBKR:VOD.LSE", "GBP", "Europe/London", "81875"),
                ("IBKR:BRK.B", "USD", "America/New_York", "72063691"),
            ]
        );
        // Charting picks the same listing again from a fresh search.
        let lse = Symbol::bare("IBKR:VOD.LSE");
        let (t, venue) = split(&lse);
        assert_eq!((t.as_str(), venue), ("VOD", Some("LSE")));
        assert_eq!(parse_conid(&v, venue).as_deref(), Some("81875"));
        assert_eq!(parse_conid(&v, None).as_deref(), Some("13280"), "US first");
        assert_eq!(split(&Symbol::bare("IBKR:BRK.B")), ("BRK B".to_string(), None));
        assert_eq!(parse_conid(&v, Some("TSEJ")), None, "no listing there");
        assert_eq!(
            opentern_core::calendar::Market::of(&found[1].0),
            opentern_core::calendar::Market::Exchange(opentern_core::calendar::Venue::London)
        );
    }
}
