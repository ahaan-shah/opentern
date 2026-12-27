//! Upstox (India, NSE and BSE): historical and intraday candles from the v3
//! API, and live prices by polling quotes (built into bars; volume from the
//! day's running total): one request for every chart, one for a whole
//! list (`quotes`), since Upstox counts requests, not symbols. Instruments are addressed by
//! Upstox keys (`NSE_EQ|INE002A01018`), looked up in Upstox's published
//! instrument list, downloaded once per run. Needs an access token (Upstox
//! tokens last a day).

use crate::builder::BarBuilder;
use crate::limits;
use crate::provider::{self, Error, Live, Provider, Result, num};
use crate::resample::to_utc_midnight;
use opentern_core::{Bar, Symbol, Timeframe, Unit};
use std::collections::HashMap;
use std::io::Read;
use std::ops::ControlFlow;
use std::sync::{Mutex, OnceLock, TryLockError};
use std::time::{Duration, Instant};

const API: &str = "https://api.upstox.com";
const MASTER: &str = "https://assets.upstox.com/market-quote/instruments/exchange";

pub struct Upstox {
    agent: provider::Shared,
    /// `API`, or a test's own server.
    api: String,
    token: String,
}

fn ist() -> jiff::tz::TimeZone {
    jiff::tz::TimeZone::get("Asia/Kolkata").unwrap_or(jiff::tz::TimeZone::UTC)
}

/// (unit, interval) in the v3 API.
pub fn unit(tf: Timeframe) -> Option<(&'static str, u32)> {
    Some(match (tf.unit, tf.count) {
        (Unit::Minute, n @ 1..=300) => ("minutes", n),
        (Unit::Hour, n @ 1..=5) => ("hours", n),
        (Unit::Day, 1) => ("days", 1),
        (Unit::Week, 1) => ("weeks", 1),
        (Unit::Month, 1) => ("months", 1),
        _ => return None,
    })
}

/// How many days one request may span for an interval (Upstox's limits).
fn window_days(tf: Timeframe) -> i64 {
    match (tf.unit, tf.count) {
        (Unit::Minute, n) if n <= 15 => 28,
        (Unit::Minute, _) | (Unit::Hour, _) => 88,
        (Unit::Day, _) => 3600,
        _ => 36500,
    }
}

/// Keys for the indices Opentern knows by name.
fn index_key(id: &str) -> Option<&'static str> {
    Some(match id {
        "NSE:NIFTY" => "NSE_INDEX|Nifty 50",
        "NSE:BANKNIFTY" => "NSE_INDEX|Nifty Bank",
        "BSE:SENSEX" => "BSE_INDEX|SENSEX",
        _ => return None,
    })
}

/// Trading symbol → instrument key, from Upstox's instrument list (an array
/// of objects with `segment`, `trading_symbol` and `instrument_key`).
pub(crate) fn parse_master(list: &serde_json::Value, out: &mut HashMap<String, String>) {
    for i in list.as_array().into_iter().flatten() {
        let (Some(seg), Some(sym), Some(key)) = (
            i["segment"].as_str(),
            i["trading_symbol"].as_str(),
            i["instrument_key"].as_str(),
        ) else {
            continue;
        };
        let ex = match seg {
            "NSE_EQ" => "NSE",
            "BSE_EQ" => "BSE",
            _ => continue,
        };
        out.insert(format!("{ex}:{sym}"), key.to_string());
    }
}

fn keys() -> &'static Mutex<HashMap<String, String>> {
    static KEYS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    KEYS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// A candles reply → bars, oldest first. Rows are [time, o, h, l, c, v, oi].
pub(crate) fn parse_candles(v: &serde_json::Value, daily: bool) -> Result<Vec<Bar>> {
    if v["status"] != "success" {
        let msg = v["errors"][0]["message"].as_str().unwrap_or("unexpected reply");
        return Err(Error::Bad(format!("Upstox: {msg}")));
    }
    let tz = ist();
    let empty = Vec::new();
    let mut bars: Vec<Bar> = v["data"]["candles"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter_map(|r| {
            let t = provider::parse_time(r.get(0)?.as_str()?)?;
            Some(Bar {
                time: if daily { to_utc_midnight(t, &tz) } else { t },
                open: num(r.get(1)?)?,
                high: num(r.get(2)?)?,
                low: num(r.get(3)?)?,
                close: num(r.get(4)?)?,
                quote_volume: None,
                volume: num(r.get(5)?).unwrap_or(0.0),
            })
        })
        .collect();
    bars.sort_by_key(|b| b.time);
    bars.dedup_by_key(|b| b.time);
    Ok(bars)
}

/// One instrument's quote.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Quote {
    pub last: f64,
    /// The day's volume, if it came.
    pub volume: Option<f64>,
    /// The close before, if the day's change came.
    pub prev: Option<f64>,
    /// When that price traded (ms), if it came.
    pub traded: Option<i64>,
    /// When it was asked for (ms).
    pub at: i64,
}

/// A quotes reply → each instrument key's quote. (The reply's own keys are
/// `NSE_EQ:RELIANCE`; the one asked with is in `instrument_token`.)
pub(crate) fn parse_quotes(v: &serde_json::Value, at: i64) -> HashMap<String, Quote> {
    let good = |v: &f64| v.is_finite() && *v > 0.0;
    let all = v["data"].as_object().into_iter().flat_map(|d| d.values());
    all.filter_map(|q| {
        let last = num(&q["last_price"]).filter(good)?;
        let quote = Quote {
            last,
            volume: num(&q["volume"]).filter(|v| v.is_finite() && *v >= 0.0),
            prev: num(&q["net_change"]).map(|c| last - c).filter(good),
            traded: num(&q["last_trade_time"]).and_then(|t| provider::sane_ms(t as i64)),
            at,
        };
        Some((q["instrument_token"].as_str()?.to_string(), quote))
    })
    .collect()
}

/// The most instruments one quote request may name.
const BATCH: usize = 500;
/// How often charts' prices are asked for (ms), all in one request; slower
/// once most of the half hour's requests are used, and while the market is
/// shut.
const POLL: i64 = 2_000;
const POLL_SAVING: i64 = 5_000;
const POLL_SHUT: i64 = 60_000;
/// A chart that hasn't looked for this long isn't polled for.
const CHART_GONE: i64 = 10_000;

/// Quotes shared by everything that shows Upstox prices.
#[derive(Default)]
struct Board {
    seen: HashMap<String, Quote>,
    /// Charts' instruments, and when each last looked.
    charts: HashMap<String, i64>,
    /// Instruments Upstox refused, which would fail everyone's request.
    refused: HashMap<String, Refusal>,
    /// It refused everything: nothing is asked for until the time (ms).
    down: Option<(Refusal, String)>,
}

/// How long something isn't asked for: a minute, then twice as long each
/// time in a row, up to an hour.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Refusal {
    until: i64,
    times: u32,
}

impl Refusal {
    const LONG: u32 = 6;

    fn again(self, now: i64) -> Refusal {
        Refusal {
            until: now + (60_000 << self.times).min(60 * 60_000),
            times: (self.times + 1).min(Refusal::LONG),
        }
    }
}

impl Board {
    /// What to ask for so that `keys` are at most `age` old: nothing when
    /// they are, else those that aren't, and the open charts' with them.
    fn missing(&self, keys: &[String], age: i64, now: i64) -> Vec<String> {
        let stale = |k: &String| !self.refused.contains_key(k) && self.seen.get(k).is_none_or(|q| now - q.at >= age);
        let mut want: Vec<String> = keys.iter().filter(|k| stale(k)).cloned().collect();
        if !want.is_empty() {
            let open = self.charts.iter().filter(|(_, at)| now - **at < CHART_GONE);
            for (k, _) in open {
                if !self.refused.contains_key(k) && !want.contains(k) {
                    want.push(k.clone());
                }
            }
        }
        want
    }

    /// One of `keys` refused long enough ago to try again: on its own, as
    /// it would fail the others' request.
    fn again(&self, keys: &[String], now: i64) -> Option<String> {
        let due = |k: &&String| self.refused.get(*k).is_some_and(|r| now >= r.until);
        keys.iter().find(due).cloned()
    }

    /// Err while it refuses everything.
    fn up(&self, now: i64) -> Result<()> {
        match &self.down {
            Some((r, m)) if now < r.until => Err(Error::Bad(m.clone())),
            _ => Ok(()),
        }
    }

    /// Takes in what came of asking for `n` instruments.
    fn take(&mut self, asked: Asked, n: usize, now: i64) -> Result<()> {
        if asked.err.is_none() {
            self.down = None;
        }
        for k in asked.got.keys() {
            self.refused.remove(k);
        }
        self.seen.extend(asked.got);
        for k in asked.refused {
            let was = self.refused.get(&k).copied().unwrap_or(Refusal {
                // (Alone, nothing says it's the instrument.)
                times: if n > 1 { Refusal::LONG } else { 0 },
                until: 0,
            });
            self.refused.insert(k, was.again(now));
        }
        let Some(e) = asked.err else { return Ok(()) };
        if asked.down
            && let Error::Bad(m) = &e
        {
            let was = self.down.take().map(|d| d.0).unwrap_or_default();
            self.down = Some((was.again(now), m.clone()));
        }
        Err(e)
    }
}

fn board() -> std::sync::MutexGuard<'static, Board> {
    static BOARD: OnceLock<Mutex<Board>> = OnceLock::new();
    let b = BOARD.get_or_init(Default::default);
    b.lock().unwrap_or_else(|e| e.into_inner())
}

/// How often a chart's price is asked for now (ms).
fn poll_every(now: i64) -> i64 {
    if !opentern_core::calendar::near_trading(opentern_core::calendar::Market::India, now) {
        POLL_SHUT
    } else if limits::UPSTOX.used(now) > 0.65 {
        POLL_SAVING
    } else {
        POLL
    }
}

/// Asks for some instruments' quotes.
type Ask<'a> = dyn FnMut(&[String]) -> Result<HashMap<String, Quote>> + 'a;

/// The most requests one look at the prices may take: enough to find a
/// refused instrument among `BATCH`. More are found the next time.
const TRIES: usize = 24;

/// What asking came to.
#[derive(Default)]
struct Asked {
    got: HashMap<String, Quote>,
    /// Refused on their own, though others were answered (or it was the
    /// only one asked for).
    refused: Vec<String>,
    /// Upstox refused everything there was to ask: nothing's wrong with the
    /// instruments.
    down: bool,
    err: Option<Error>,
}

/// Quotes for `keys` with `ask`, which takes many at once. One that's
/// refused fails the whole request (400): the halves are asked for then,
/// until it's found.
fn ask_all(keys: &[String], ask: &mut Ask) -> Asked {
    let mut out = Asked::default();
    let mut left: Vec<&[String]> = keys.chunks(BATCH).rev().collect();
    let mut answered = false;
    for _ in 0..TRIES {
        let Some(batch) = left.pop() else { break };
        match ask(batch) {
            Ok(q) => {
                answered = true;
                out.got.extend(q);
            }
            Err(e @ Error::Bad(_)) if e.to_string().contains("(400)") => {
                if let [one] = batch {
                    out.refused.push(one.clone());
                } else {
                    let (a, b) = batch.split_at(batch.len() / 2);
                    left.extend([b, a]);
                }
                out.err = Some(e);
            }
            Err(e) => {
                // (What was found on the way still holds.)
                if !answered {
                    out.refused.clear();
                }
                out.err = Some(e);
                return out;
            }
        }
    }
    if answered || (keys.len() == 1 && !out.refused.is_empty()) {
        out.err = None;
    } else if out.err.is_some() {
        out.refused.clear();
        out.down = true;
    }
    out
}

fn encode(key: &str) -> String {
    key.replace('|', "%7C").replace(' ', "%20")
}

fn date(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .map(|t| t.to_zoned(ist()).date().to_string())
        .unwrap_or_default()
}

impl Upstox {
    pub fn new(token: &str) -> Upstox {
        Upstox {
            agent: provider::Shared,
            api: API.into(),
            token: token.into(),
        }
    }

    fn get(&self, url: &str) -> Result<serde_json::Value> {
        let auth = format!("Bearer {}", self.token);
        provider::get_json_with(
            &self.agent,
            url,
            &[("Authorization", &auth), ("Accept", "application/json")],
        )
    }

    /// `get` for a request that waited for its turn itself.
    fn get_in_turn(&self, url: &str) -> Result<serde_json::Value> {
        let auth = format!("Bearer {}", self.token);
        let headers = [("Authorization", auth.as_str()), ("Accept", "application/json")];
        provider::get_json_with_in_turn(&self.agent, url, &headers)
    }

    /// One cheap request that needs the token (`check`).
    pub fn check(&self) -> Result<()> {
        self.get(&format!("{}/v2/user/profile", self.api)).map(|_| ())
    }

    /// The Upstox key for a symbol (downloading the instrument list once).
    fn key(&self, sym: &Symbol) -> Result<String> {
        if let Some(k) = index_key(&sym.id) {
            return Ok(k.into());
        }
        let mut map = keys().lock().unwrap_or_else(|e| e.into_inner());
        if map.is_empty() {
            for ex in ["NSE", "BSE"] {
                let mut resp = self
                    .agent
                    .get(&format!("{MASTER}/{ex}.json.gz"))
                    .call()
                    .map_err(|_| Error::Offline)?;
                let mut gz = Vec::new();
                resp.body_mut()
                    .with_config()
                    .limit(256 * 1024 * 1024)
                    .reader()
                    .read_to_end(&mut gz)
                    .map_err(|_| Error::Offline)?;
                let mut text = String::new();
                flate2::read::GzDecoder::new(&gz[..])
                    .read_to_string(&mut text)
                    .map_err(|_| Error::Bad("Upstox: couldn't read the instrument list.".into()))?;
                let v: serde_json::Value = serde_json::from_str(&text)
                    .map_err(|_| Error::Bad("Upstox: couldn't read the instrument list.".into()))?;
                parse_master(&v, &mut map);
            }
        }
        map.get(&sym.id)
            .cloned()
            .ok_or_else(|| Error::Bad(format!("Upstox doesn't list {}.", sym.id)))
    }

    /// Quotes at most `age` ms old for these instrument keys, in as few
    /// requests as there can be: whoever asks first asks for every open
    /// chart too, and the others read its answer.
    fn quotes(&self, keys: &[String], age: i64) -> Result<HashMap<String, Quote>> {
        static ASKING: Mutex<()> = Mutex::new(());
        let needed = || {
            let (b, now) = (board(), provider::now_ms());
            let (want, again) = (b.missing(keys, age, now), b.again(keys, now));
            (!want.is_empty() || again.is_some()).then_some((want, again))
        };
        // (Someone else's answer may come while this one waits. Whoever asks
        // holds up the others only once its request may go.)
        let svc = limits::service(&self.api);
        let turn = limits::wait_until(svc, || {
            if needed().is_none() {
                return ControlFlow::Break(());
            }
            let one = match ASKING.try_lock() {
                Ok(one) => one,
                Err(TryLockError::Poisoned(e)) => e.into_inner(),
                Err(TryLockError::WouldBlock) => return ControlFlow::Continue(None),
            };
            match needed() {
                Some(need) => ControlFlow::Continue(Some((board().up(provider::now_ms()), need, one))),
                None => ControlFlow::Break(()),
            }
        })?;
        if let Some((up, (want, again), _one)) = turn {
            up?;
            let mut first = true;
            let mut ask = |batch: &[String]| {
                if !std::mem::take(&mut first) {
                    limits::wait_briefly(svc, 1_000)?;
                }
                let at = provider::now_ms();
                let list: Vec<String> = batch.iter().map(|k| encode(k)).collect();
                let url = format!("{}/v2/market-quote/quotes?instrument_key={}", self.api, list.join(","));
                Ok(parse_quotes(&self.get_in_turn(&url)?, at))
            };
            if !want.is_empty() {
                let asked = ask_all(&want, &mut ask);
                board().take(asked, want.len(), provider::now_ms())?;
            }
            if let Some(k) = again {
                let asked = ask_all(&[k], &mut ask);
                board().take(asked, 1, provider::now_ms())?;
            }
        }
        let b = board();
        Ok(keys.iter().filter_map(|k| Some((k.clone(), *b.seen.get(k)?))).collect())
    }

    /// Last price, previous close and when it traded of these symbols, at most
    /// `age` ms old, by id. One Upstox has no quote for isn't in it.
    #[allow(clippy::type_complexity)]
    pub fn prices(&self, syms: &[&Symbol], age: i64) -> Result<HashMap<String, (f64, f64, Option<i64>)>> {
        let mut keys = Vec::new();
        for s in syms {
            match self.key(s) {
                Ok(k) => keys.push((s.id.clone(), k)),
                // The instrument list didn't come: none of them has a key.
                Err(Error::Offline) => return Err(Error::Offline),
                Err(_) => {}
            }
        }
        let ask: Vec<String> = keys.iter().map(|k| k.1.clone()).collect();
        let got = self.quotes(&ask, age)?;
        let price = |(id, k): (String, String)| {
            let q = got.get(&k)?;
            Some((id, (q.last, q.prev?, q.traded)))
        };
        Ok(keys.into_iter().filter_map(price).collect())
    }

    fn history(&self, key: &str, tf: Timeframe, from: i64, to: i64) -> Result<Vec<Bar>> {
        let (u, n) = unit(tf).ok_or_else(|| Error::Bad(format!("Upstox has no {} bars", tf.label())))?;
        let url = format!(
            "{}/v3/historical-candle/{}/{u}/{n}/{}/{}",
            self.api,
            encode(key),
            date(to),
            date(from)
        );
        parse_candles(&self.get(&url)?, !tf.is_intraday())
    }

    fn intraday(&self, key: &str, tf: Timeframe) -> Result<Vec<Bar>> {
        let (u, n) = unit(tf).ok_or_else(|| Error::Bad(format!("Upstox has no {} bars", tf.label())))?;
        if !matches!(u, "minutes" | "hours" | "days") {
            return Ok(Vec::new());
        }
        let url = format!("{}/v3/historical-candle/intraday/{}/{u}/{n}", self.api, encode(key));
        parse_candles(&self.get(&url)?, !tf.is_intraday())
    }

    /// Up to `n` bars older than `end`, a window at a time.
    fn back(&self, key: &str, tf: Timeframe, end: i64, n: usize) -> Result<Vec<Bar>> {
        let span = window_days(tf) * 86_400_000;
        let mut out: Vec<Bar> = Vec::new();
        let mut to = end - 1;
        let mut empty = 0;
        while out.len() < n && empty < 4 && to > 946_684_800_000 {
            let from = to - span;
            let page: Vec<Bar> = self
                .history(key, tf, from, to)?
                .into_iter()
                .filter(|b| b.time < end)
                .collect();
            if page.is_empty() {
                empty += 1;
            } else {
                empty = 0;
                let first = page[0].time;
                out.retain(|b| b.time < first || !page.iter().any(|p| p.time == b.time));
                out.splice(0..0, page);
            }
            to = from - 1;
        }
        out.sort_by_key(|b| b.time);
        out.dedup_by_key(|b| b.time);
        if out.len() > n {
            out.drain(..out.len() - n);
        }
        Ok(out)
    }
}

impl Provider for Upstox {
    /// Kept apart from Yahoo's bars for the same listing.
    fn cache_id(&self, sym: &Symbol) -> String {
        format!("{}#upstox", sym.id)
    }

    fn natives(&self) -> Vec<Timeframe> {
        ["1m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "1D", "1W", "1M"]
            .iter()
            .filter_map(|s| Timeframe::parse(s))
            .collect()
    }

    fn latest(&self, sym: &Symbol, tf: Timeframe, n: usize) -> Result<Vec<Bar>> {
        let key = self.key(sym)?;
        let mut today = self.intraday(&key, tf).unwrap_or_default();
        let start = today.first().map(|b| b.time).unwrap_or(provider::now_ms() + 1);
        let mut older = self.back(&key, tf, start, n.saturating_sub(today.len()).max(1))?;
        older.append(&mut today);
        Ok(older)
    }

    fn since(&self, sym: &Symbol, tf: Timeframe, start: i64) -> Result<Vec<Bar>> {
        let key = self.key(sym)?;
        let span = window_days(tf) * 86_400_000;
        let mut out = provider::page_forward(|a, b| self.history(&key, tf, a, b), start, provider::now_ms(), span)?;
        for b in self.intraday(&key, tf).unwrap_or_default() {
            if out.last().is_none_or(|l| b.time > l.time) {
                out.push(b);
            }
        }
        out.retain(|b| b.time >= start);
        Ok(out)
    }

    fn before(&self, sym: &Symbol, tf: Timeframe, end: i64, n: usize) -> Result<Vec<Bar>> {
        let key = self.key(sym)?;
        self.back(&key, tf, end, n)
    }

    fn stream(&self, sym: &Symbol, tf: Timeframe, sink: &mut dyn FnMut(Live) -> bool) -> Result<()> {
        let key = self.key(sym)?;
        let last = self.latest(sym, tf, 1)?.pop();
        let mut builder = BarBuilder::new(tf, ist(), last);
        let mut shown = 0;
        let mut prev_volume: Option<f64> = None;
        let mut next = Instant::now();
        // When its bars may be asked for in place of its price (ms).
        let mut bars_at = 0;
        loop {
            if Instant::now() >= next {
                next = Instant::now() + Duration::from_millis(500);
                let now = provider::now_ms();
                board().charts.insert(key.clone(), now);
                let quote = match self.quotes(std::slice::from_ref(&key), poll_every(now)) {
                    Ok(q) => q.get(&key).copied(),
                    // Refused (as below).
                    Err(_) if board().up(now).is_err() => None,
                    Err(e) => return Err(e),
                };
                let Some(Quote { last, volume, at, .. }) = quote else {
                    // No price for it now: its bars, once a minute. (Giving
                    // up would download the history again every few seconds,
                    // which uses up everyone's quota.)
                    if now >= bars_at {
                        bars_at = now + POLL_SHUT;
                        let mut newest = self.intraday(&key, tf)?;
                        newest.drain(..newest.len().saturating_sub(3));
                        builder = BarBuilder::new(tf, ist(), newest.last().copied().or(last));
                        prev_volume = None;
                        for b in newest {
                            if !sink(Live::Bar(b)) {
                                return Ok(());
                            }
                        }
                    }
                    next = Instant::now() + Duration::from_secs(2);
                    continue;
                };
                // (Nothing new since the last look.)
                if at == shown {
                    if !sink(Live::Idle) {
                        return Ok(());
                    }
                    continue;
                }
                shown = at;
                // A reply without the volume isn't a day of none: the next
                // one's change would be the whole day's.
                let dv = match (prev_volume, volume) {
                    (Some(p), Some(v)) => (v - p).max(0.0),
                    _ => 0.0,
                };
                prev_volume = volume.or(prev_volume);
                if !sink(Live::Bar(builder.trade(provider::now_ms(), last, dv))) {
                    return Ok(());
                }
            } else {
                std::thread::sleep(Duration::from_millis(100));
                if !sink(Live::Idle) {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_candles_master_and_quotes() {
        let v = serde_json::json!({"status":"success","data":{"candles":[
            ["2025-01-03T00:00:00+05:30", 1250.0, 1260.0, 1240.0, 1255.5, 1000, 0],
            ["2025-01-02T00:00:00+05:30", 1230.0, 1252.0, 1225.0, 1249.0, 900, 0]]}});
        let b = parse_candles(&v, true).unwrap();
        // Daily bars stamped at 00:00 UTC of their Indian date.
        assert_eq!(b[0].time, 1_735_776_000_000);
        assert_eq!((b[1].close, b[1].volume), (1255.5, 1000.0));
        let intraday = parse_candles(
            &serde_json::json!({"status":"success","data":{"candles":[["2025-01-02T09:15:00+05:30",1,2,0.5,1.5,10,0]]}}),
            false,
        )
        .unwrap();
        assert_eq!(intraday[0].time, 1_735_789_500_000);
        assert!(
            parse_candles(
                &serde_json::json!({"status":"error","errors":[{"message":"Invalid token"}]}),
                false
            )
            .is_err()
        );
        let mut m = HashMap::new();
        parse_master(
            &serde_json::json!([{"segment":"NSE_EQ","trading_symbol":"RELIANCE","instrument_key":"NSE_EQ|INE002A01018"},
                {"segment":"NSE_FO","trading_symbol":"X","instrument_key":"NSE_FO|1"}]),
            &mut m,
        );
        assert_eq!(m.get("NSE:RELIANCE").map(|s| s.as_str()), Some("NSE_EQ|INE002A01018"));
        assert_eq!(m.len(), 1);
        let q = serde_json::json!({"status":"success","data":{
                "NSE_EQ:RELIANCE":{"instrument_token":"NSE_EQ|INE002A01018","last_price":1255.5,"volume":123456,"net_change":-4.5,
                    "last_trade_time":"1735789500000"},
                "NSE_EQ:NHPC":{"instrument_token":"NSE_EQ|INE848E01016","last_price":52.05},
                "NSE_EQ:GONE":{"instrument_token":"NSE_EQ|X","last_price":0}}});
        let q = parse_quotes(&q, 7);
        let of = |last, volume, prev| Quote {
            last,
            volume,
            prev,
            traded: None,
            at: 7,
        };
        assert_eq!(q.len(), 2);
        let traded = Quote {
            traded: Some(1_735_789_500_000),
            ..of(1255.5, Some(123456.0), Some(1260.0))
        };
        assert_eq!(q["NSE_EQ|INE002A01018"], traded);
        assert_eq!(q["NSE_EQ|INE848E01016"], of(52.05, None, None));
        assert_eq!(encode("NSE_INDEX|Nifty 50"), "NSE_INDEX%7CNifty%2050");
    }

    /// Charts share one request, a list goes in one, and an instrument
    /// Upstox refuses is found and left out.
    #[test]
    fn quotes_are_asked_for_together() {
        let keys = |n: usize| (0..n).map(|k| format!("K{k}")).collect::<Vec<String>>();
        let quote = |at| Quote {
            last: 1.0,
            volume: None,
            prev: None,
            traded: None,
            at,
        };
        let mut b = Board::default();
        let t = 1_000_000;
        // Ten charts looking twice a second, for half an hour.
        let mut asked = 0;
        for step in 0..3_600 {
            let now = t + step * 500;
            for k in keys(10) {
                b.charts.insert(k.clone(), now);
                let want = b.missing(&[k], POLL, now);
                if !want.is_empty() {
                    asked += 1;
                    b.seen.extend(want.into_iter().map(|k| (k, quote(now))));
                }
            }
        }
        // (The first look knows of one chart, the next of two, …)
        assert!((900..=910).contains(&asked), "{asked}");
        // A list's instruments aren't polled at the charts' pace.
        let now = t + 3_600 * 500;
        assert_eq!(b.missing(&["L".into()], 30_000, now).len(), 11);
        b.seen.insert("L".into(), quote(now));
        assert_eq!(b.missing(&["K1".into()], POLL, now + POLL).len(), 10);

        let mut calls = 0;
        let mut ask = |batch: &[String]| {
            calls += 1;
            assert!(batch.len() <= BATCH);
            if batch.iter().any(|k| k == "K700") {
                return Err(Error::Bad("The data service answered with an error (400).".into()));
            }
            Ok(batch.iter().map(|k| (k.clone(), quote(1))).collect())
        };
        let got = ask_all(&keys(1_000), &mut ask);
        assert_eq!((got.got.len(), got.refused), (999, vec!["K700".to_string()]));
        assert!(got.err.is_none() && calls <= 22, "{calls}");
        // A refused token isn't looked for among the instruments.
        let mut calls = 0;
        let r = ask_all(&keys(1_000), &mut |_| {
            calls += 1;
            Err(Error::Bad(provider::KEY_REFUSED.into()))
        });
        assert!(r.err.is_some() && !r.down && calls == 1);
    }

    /// Issue #169: when Upstox refuses everything (400), no instrument is
    /// blamed, it takes a few requests rather than one or two for each, and
    /// it's asked again after a while.
    #[test]
    fn refusing_everything_blames_no_instrument() {
        let keys = |n: usize| (0..n).map(|k| format!("K{k}")).collect::<Vec<String>>();
        let refuse = || Err(Error::Bad("The data service answered with an error (400).".into()));
        let quote = |at| Quote {
            last: 1.0,
            volume: None,
            prev: None,
            traded: None,
            at,
        };
        let answer = |batch: &[String]| Ok(batch.iter().map(|k| (k.clone(), quote(1))).collect());
        const MIN: i64 = 60_000;
        let mut b = Board::default();
        let mut t = 1_000_000;
        // Two hours of it, with ten charts looking every two seconds.
        let mut calls = 0;
        let end = t + 120 * MIN;
        while t < end {
            if b.up(t).is_ok() {
                let asked = ask_all(&b.missing(&keys(10), POLL, t), &mut |_| {
                    calls += 1;
                    refuse()
                });
                assert!(b.take(asked, 10, t).is_err());
            }
            t += POLL;
        }
        assert!(b.refused.is_empty());
        assert!(calls <= 8 * 19, "{calls}");
        // Once it answers, everything is there.
        t = b.down.as_ref().unwrap().0.until;
        assert!(b.up(t).is_ok());
        let asked = ask_all(&b.missing(&keys(10), POLL, t), &mut |k| answer(k));
        b.take(asked, 10, t).unwrap();
        assert_eq!((b.seen.len(), b.down.is_none()), (10, true));

        // Several refused among many: a few requests each time, and found.
        let bad = ["K3", "K40", "K41", "K300", "K444"];
        let mut rounds = 0;
        while b.refused.len() < bad.len() {
            let mut calls = 0;
            let want = b.missing(&keys(500), 0, t);
            let asked = ask_all(&want, &mut |batch| {
                calls += 1;
                match batch.iter().any(|k| bad.contains(&k.as_str())) {
                    true => refuse(),
                    false => answer(batch),
                }
            });
            assert!(calls <= TRIES);
            b.take(asked, want.len(), t).unwrap();
            rounds += 1;
        }
        assert!(rounds <= 5, "{rounds}");
        assert!(bad.iter().all(|k| b.refused.contains_key(*k)));
        // Left alone for an hour, then asked for by itself.
        assert_eq!(b.again(&keys(500), t + 59 * MIN), None);
        assert_eq!(b.again(&keys(500), t + 60 * MIN).as_deref(), Some("K3"));
        assert!(!b.missing(&keys(500), 0, t + 60 * MIN).contains(&"K3".to_string()));
        let asked = ask_all(&["K3".into()], &mut |k| answer(k));
        b.take(asked, 1, t).unwrap();
        assert!(!b.refused.contains_key("K3") && b.seen.contains_key("K3"));
        // The only one asked for: a minute first, as nothing else tells.
        let asked = ask_all(&["ONE".into()], &mut |_| refuse());
        b.take(asked, 1, t).unwrap();
        assert_eq!(b.refused["ONE"].until, t + MIN);
    }

    /// Against a server that answers as Upstox does: a list of sixty (a
    /// watchlist, or an index's members) and four charts at once.
    #[test]
    fn a_list_and_charts_share_requests() {
        use std::io::{BufRead, BufReader, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let api = format!("http://{}", server.local_addr().unwrap());
        let asked: &'static Mutex<Vec<usize>> = Box::leak(Default::default());
        std::thread::spawn(move || {
            for c in server.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut lines = BufReader::new(c.try_clone().unwrap()).lines();
                    let mut c = c;
                    while let Some(Ok(first)) = lines.next() {
                        while lines.next().is_some_and(|l| l.is_ok_and(|l| !l.is_empty())) {}
                        let url = first.split(' ').nth(1).unwrap_or_default().replace("%7C", "|");
                        let keys = url.split_once("instrument_key=").unwrap().1.split(',');
                        let data: serde_json::Map<String, serde_json::Value> = keys
                            .map(|k| {
                                let v = serde_json::json!({"instrument_token": k, "last_price": 102.0,
                                    "net_change": 2.0, "volume": 10});
                                (k.replace('|', ":"), v)
                            })
                            .collect();
                        asked.lock().unwrap().push(data.len());
                        let body = serde_json::json!({"status": "success", "data": data}).to_string();
                        let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length";
                        let _ = write!(c, "{head}: {}\r\n\r\n{body}", body.len());
                    }
                });
            }
        });
        let syms: Vec<Symbol> = (0..60).map(|k| Symbol::bare(&format!("NSE:FAKE{k}"))).collect();
        for s in &syms {
            let key = format!("NSE_EQ|{}", s.ticker());
            keys().lock().unwrap().insert(s.id.clone(), key);
        }
        let up = Upstox {
            api,
            ..Upstox::new("token")
        };
        std::thread::scope(|sc| {
            for s in &syms[..4] {
                let up = &up;
                sc.spawn(move || {
                    let key = up.key(s).unwrap();
                    let t = Instant::now();
                    while t.elapsed() < Duration::from_millis(2_900) {
                        board().charts.insert(key.clone(), provider::now_ms());
                        let q = up.quotes(std::slice::from_ref(&key), 1_000).unwrap();
                        assert_eq!((q[&key].last, q[&key].prev), (102.0, Some(100.0)));
                        std::thread::sleep(Duration::from_millis(50));
                    }
                });
            }
            let got = up.prices(&syms.iter().collect::<Vec<_>>(), 15_000).unwrap();
            assert_eq!(got.len(), 60);
            assert!(got.values().all(|p| (p.0, p.1) == (102.0, 100.0)));
        });
        let asked = asked.lock().unwrap().clone();
        assert!(asked.iter().any(|n| *n >= 56), "the list in one: {asked:?}");
        // Three seconds of four charts, a second apart, and the list.
        assert!(asked.len() <= 8, "{asked:?}");
    }
}
