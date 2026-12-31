//! Yahoo Finance's public chart API, for stocks, ETFs, indices and forex.
//! Unofficial and best effort: history is limited for short intervals
//! (1m: 7 days, up to 30m: 60 days, 1h: 2 years) and quotes may be delayed.
//! "Live" is a poll every 10 seconds while the symbol's market trades,
//! from 5 minutes before the open to 5 after the close, and every 5
//! minutes while it's shut.

use crate::provider::{self, Error, Live, Provider, Result};
use crate::resample::to_utc_midnight;
use crate::sane::Prices;
use opentern_core::calendar::{Extended, Market};
use opentern_core::{AssetKind, Bar, Symbol, Timeframe};
use std::time::Duration;

const CHART: &str = "https://query1.finance.yahoo.com/v8/finance/chart";
const SEARCH: &str = "https://query2.finance.yahoo.com/v1/finance/search";
/// Charts (every pane, compared symbols, alerts' feeds) while their market
/// trades. The watchlist's batch stays at 30 s (`hub::QUOTE_EVERY`).
pub(crate) const POLL: i64 = 10_000;
/// While the market is shut: a safety net (holidays the calendar doesn't
/// know, a late print).
const POLL_SHUT: i64 = 300_000;

/// A bar made from one price alone (Yahoo's live point, or a day it sent
/// without an open, high and low), polled again: it keeps what was seen of
/// it before, until Yahoo's own bar comes.
fn keep_forming(b: &mut Bar, before: Bar) {
    let one_price = b.open == b.high && b.high == b.low && b.low == b.close;
    if b.time == before.time && one_price && b.volume == 0.0 {
        b.open = before.open;
        b.high = b.high.max(before.high);
        b.low = b.low.min(before.low);
        b.volume = before.volume;
    }
}

/// Whether a chart last polled at `at` (ms) is due again at `now`: every
/// 10 s while its market trades (US stocks: with pre-market and after
/// hours) or is within 5 minutes of it, else every 5 minutes.
pub(crate) fn poll_due(m: opentern_core::calendar::Market, at: i64, now: i64) -> bool {
    use opentern_core::calendar::{closed_between, near_trading};
    let age = now - at;
    age >= POLL_SHUT || (age >= POLL && (near_trading(m, now) || closed_between(m, at, now)))
}

pub struct Yahoo {
    agent: provider::Shared,
    /// Pre- and after-hours bars too (US stocks).
    prepost: bool,
    /// Half-hour bars with hourly ones before them (`extended_long`).
    long: bool,
}

impl Default for Yahoo {
    fn default() -> Self {
        Yahoo {
            agent: provider::Shared,
            prepost: false,
            long: false,
        }
    }
}

impl Yahoo {
    /// Bars from pre-market (04:00) to after-hours (20:00) New York.
    pub fn extended() -> Yahoo {
        Yahoo {
            prepost: true,
            ..Yahoo::default()
        }
    }

    /// `extended`, for candles of 2 hours and more. Yahoo's hourly bars
    /// start again at 9:30, so the 8:00 candle of four hours would have
    /// 12:00 to 12:30 in it. Half hours fit, but go back 60 days: what's
    /// before is hourly. One series, cached under a name of its own.
    pub fn extended_long() -> Yahoo {
        Yahoo {
            long: true,
            ..Yahoo::extended()
        }
    }

    /// Hourly bars from `start` on that end by `end`, where half hours take
    /// over.
    fn hours_before(&self, sym: &Symbol, start: i64, end: i64) -> Result<Vec<Bar>> {
        let hour = Timeframe::new(1, opentern_core::Unit::Hour);
        let (hours, _) = self.chart(sym, hour, "730d")?;
        Ok(hours_until(&hours, start, end))
    }
}

/// How far back Yahoo's hourly bars go.
const HOURS_BACK: i64 = 730 * 86_400_000;

/// Half hours, after the hours before them when those came: without them
/// it's still 60 days of bars, and `before` asks for the hours again.
fn after_hours(hours: Result<Vec<Bar>>, halves: Vec<Bar>) -> Vec<Bar> {
    let mut all = hours.unwrap_or_default();
    all.extend(halves);
    all
}

/// The first three whole hours of `hours` as half hours. They take the
/// place of the last cached ones (`hub::overlap_start`), so a split since
/// then shows (`hub::history_changed`) and no volume counts twice: it's all
/// in the first half, and the second stays at the hour's close.
fn first_halved(hours: &[Bar]) -> Vec<Bar> {
    let mut left = 3;
    let mut out = Vec::with_capacity(hours.len() + 3);
    for (i, h) in hours.iter().enumerate() {
        let whole = hours.get(i + 1).is_none_or(|n| n.time - h.time >= 3_600_000);
        if left == 0 || !whole {
            out.push(*h);
            continue;
        }
        left -= 1;
        out.push(Bar {
            // (Where it was at the half hour isn't known: in between.)
            close: (h.open + h.close) / 2.0,
            ..*h
        });
        out.push(Bar {
            time: h.time + 1_800_000,
            open: h.close,
            high: h.close,
            low: h.close,
            volume: 0.0,
            quote_volume: h.quote_volume.map(|_| 0.0),
            ..*h
        });
    }
    out
}

/// The bars of `hours` from `start` on that end by `end` (the one before
/// the open is half as long: the next begins at 9:30).
fn hours_until(hours: &[Bar], start: i64, end: i64) -> Vec<Bar> {
    let ends = |i: usize| {
        let full = hours[i].time + 3_600_000;
        hours.get(i + 1).map_or(full, |n| full.min(n.time))
    };
    (0..hours.len())
        .filter(|&i| hours[i].time >= start && ends(i) <= end)
        .map(|i| hours[i])
        .collect()
}

/// Our symbol id → Yahoo's ticker.
pub fn ticker(id: &str) -> String {
    if let Some(t) = opentern_core::index_yahoo(id) {
        return t.into();
    }
    let (ex, t) = id.split_once(':').unwrap_or(("", id));
    match (ex, t) {
        ("NSE", t) => format!("{t}.NS"),
        ("BSE", t) => format!("{t}.BO"),
        ("BMFBOVESPA", t) => format!("{t}.SA"),
        ("FX", t) => format!("{t}=X"),
        // Commodities: TradingView's continuous contract → Yahoo's front month.
        ("COMEX" | "NYMEX" | "CBOT" | "CME" | "CME_MINI" | "CBOT_MINI" | "ICEUS" | "ICEEUR", t)
            if t.ends_with("1!") =>
        {
            match &t[..t.len() - 2] {
                "BRN" => "BZ=F".into(),
                root => format!("{root}=F"),
            }
        }
        (_, t) => t.into(),
    }
}

/// A Yahoo exchange code and ticker → our symbol id.
fn id_for(exchange: &str, symbol: &str) -> String {
    let base = |s: &str, suffix: &str| s.strip_suffix(suffix).unwrap_or(s).to_string();
    // Indices and rates we list (^N225 → TVC:NI225).
    if let Some(id) = opentern_core::index_from_yahoo(symbol) {
        return id.into();
    }
    match exchange {
        "NMS" | "NGM" | "NCM" | "NAS" => format!("NASDAQ:{symbol}"),
        "NYQ" | "NYS" => format!("NYSE:{symbol}"),
        "PCX" | "ASE" | "BTS" => format!("AMEX:{symbol}"),
        "NSI" => format!("NSE:{}", base(symbol, ".NS")),
        "BSE" => format!("BSE:{}", base(symbol, ".BO")),
        "SAO" if symbol.ends_with(".SA") => format!("BMFBOVESPA:{}", base(symbol, ".SA")),
        "CCY" => format!("FX:{}", base(symbol, "=X")),
        // A front-month future we list as a commodity (GC=F → COMEX:GC1!).
        _ if symbol.ends_with("=F")
            && let Some(c) = opentern_core::commodities()
                .into_iter()
                .chain(opentern_core::futures())
                .find(|c| ticker(&c.id) == symbol) =>
        {
            c.id
        }
        _ => format!("YAHOO:{symbol}"),
    }
}

fn kind(quote_type: &str) -> AssetKind {
    match quote_type {
        "ETF" | "MUTUALFUND" => AssetKind::Fund,
        "INDEX" => AssetKind::Index,
        "CURRENCY" => AssetKind::Forex,
        "CRYPTOCURRENCY" => AssetKind::Crypto,
        "FUTURE" => AssetKind::Futures,
        _ => AssetKind::Stock,
    }
}

/// Yahoo's interval name and how far back it serves that interval.
fn interval(tf: Timeframe) -> Option<(&'static str, &'static str)> {
    use opentern_core::Unit::*;
    Some(match (tf.unit, tf.count) {
        (Minute, 1) => ("1m", "7d"),
        (Minute, 2) => ("2m", "60d"),
        (Minute, 5) => ("5m", "60d"),
        (Minute, 15) => ("15m", "60d"),
        (Minute, 30) => ("30m", "60d"),
        (Minute, 90) => ("90m", "60d"),
        (Hour, 1) => ("60m", "730d"),
        (Day, 1) => ("1d", "max"),
        (Week, 1) => ("1wk", "max"),
        (Month, 1) => ("1mo", "max"),
        _ => return None,
    })
}

/// The market of a symbol whose trading day opens the evening before, by
/// which Yahoo's daily rows are dated (`row_day`). Not its currency pairs:
/// their days are London's.
fn evening_market(sym: &Symbol) -> Option<Market> {
    Some(Market::of(sym)).filter(|m| m.opens_evening() && !ticker(&sym.id).ends_with("=X"))
}

/// The day (00:00 UTC of its date) a price at `ms` belongs to: its date at
/// the exchange, and from the evening's open (`evening`) the next one's.
/// Yahoo stamps the running session with the latest price's time, so from
/// 18:00 to midnight a future's new day had the date of the one just over,
/// and Sunday evening's was a "Sunday" (issue #179).
fn row_day(ms: i64, tz: &jiff::tz::TimeZone, evening: Option<Market>) -> i64 {
    let day = to_utc_midnight(ms, tz);
    let Some(m) = evening else { return day };
    let next = opentern_core::bartime::date_of(day.div_euclid(DAY_MS) + 1);
    let opens = opentern_core::calendar::windows_on(m, next).first().map(|w| w.0);
    if opens.is_some_and(|open| ms >= open) {
        day + DAY_MS
    } else {
        day
    }
}

/// Parses a chart reply into bars (skipping gaps Yahoo fills with nulls)
/// and the symbol details in its `meta`.
pub(crate) fn parse_chart(v: &serde_json::Value, daily: bool) -> Result<(Vec<Bar>, serde_json::Value)> {
    parse_rows(v, daily, None)
}

/// [`parse_chart`], daily rows dated for a market that opens in the
/// `evening`. Those have no weekend days: a row still dated on one (stamped
/// at Sunday's midnight) is Monday's when it's the newest, else no day.
fn parse_rows(v: &serde_json::Value, daily: bool, evening: Option<Market>) -> Result<(Vec<Bar>, serde_json::Value)> {
    let r = &v["chart"]["result"][0];
    if r.is_null() {
        let msg = v["chart"]["error"]["description"]
            .as_str()
            .unwrap_or("No data for this symbol.");
        return Err(Error::Bad(format!("Yahoo: {msg}")));
    }
    let meta = r["meta"].clone();
    let tz = meta["exchangeTimezoneName"]
        .as_str()
        .and_then(|n| jiff::tz::TimeZone::get(n).ok())
        .unwrap_or(jiff::tz::TimeZone::UTC);
    let empty = Vec::new();
    let times = r["timestamp"].as_array().unwrap_or(&empty);
    let q = &r["indicators"]["quote"][0];
    let col = |k: &str, i: usize| q[k][i].as_f64();
    let mut bars = Vec::with_capacity(times.len());
    for (i, t) in times.iter().enumerate() {
        let Some(t) = t.as_i64() else { continue };
        let (Some(open), Some(high), Some(low), Some(close)) =
            (col("open", i), col("high", i), col("low", i), col("close", i))
        else {
            continue;
        };
        let Some(ms) = provider::secs_ms(t) else { continue };
        bars.push(Bar {
            time: if daily { row_day(ms, &tz, evening) } else { ms },
            open,
            high,
            low,
            close,
            quote_volume: None,
            volume: col("volume", i).unwrap_or(0.0),
        });
    }
    if daily && evening.is_some() {
        if let Some(last) = bars.last_mut()
            && weekday(last.time) == 0
        {
            last.time += DAY_MS;
        }
        bars.retain(|b| !matches!(weekday(b.time), 0 | 6));
    }
    // Yahoo can repeat the last bar (once as a bar, once as "now").
    bars.dedup_by_key(|b| b.time);
    Ok((bars, meta))
}

/// The recent days Yahoo lists without their numbers (UTC midnights). It
/// does that to a few symbols' last session, for a day or more (NSE's
/// INDIASHLTR and UNOMINDA, 23 Dec 2026), and today's change then reads
/// from two sessions back. The last row isn't one: that's today's.
fn empty_days(v: &serde_json::Value, tz: &jiff::tz::TimeZone, now: i64, evening: Option<Market>) -> Vec<i64> {
    let r = &v["chart"]["result"][0];
    let Some(times) = r["timestamp"].as_array() else {
        return Vec::new();
    };
    let closes = &r["indicators"]["quote"][0]["close"];
    let rows = times.iter().enumerate().take(times.len().saturating_sub(1));
    rows.rev()
        .take(7)
        .filter(|(i, _)| closes[*i].is_null())
        .filter_map(|(_, t)| provider::secs_ms(t.as_i64()?))
        .filter(|t| now - t < 10 * DAY_MS)
        .map(|t| row_day(t, tz, evening))
        // (The dollar index has an empty row for each Sunday.)
        .filter(|d| evening.is_none() || !matches!(weekday(*d), 0 | 6))
        .collect()
}

/// `day`'s bar, from the hours in it.
fn day_of(hours: &[Bar], day: i64, tz: &jiff::tz::TimeZone, evening: Option<Market>) -> Option<Bar> {
    let mut hours = hours.iter().filter(|b| row_day(b.time, tz, evening) == day);
    let first = *hours.next()?;
    let whole = hours.fold(first, |a, b| Bar {
        high: a.high.max(b.high),
        low: a.low.min(b.low),
        close: b.close,
        volume: a.volume + b.volume,
        ..a
    });
    Some(Bar { time: day, ..whole })
}

/// The recent days Yahoo sent without an open, high or low but with a good
/// close, today's included: written as 0 (issue #186, 31 Dec 2026: from
/// midnight New York, for over an hour, the rows of ES, NQ, CL and GC were
/// 0, 0, 0 and the latest price).
fn broken_days(bars: &[Bar], prices: Prices, now: i64) -> Vec<i64> {
    let from = bars.len().saturating_sub(7);
    let mut near = crate::sane::first_close(&bars[from..]);
    let mut out = Vec::new();
    for b in &bars[from..] {
        let [open, high, low, close] = prices.missing(b, near);
        if close {
            continue;
        }
        near = Some(b.close);
        if (open || high || low) && now - b.time < 10 * DAY_MS {
            out.push(b.time);
        }
    }
    out
}

/// A day's own row, with what it lacks from its `hours`.
fn rebuilt(row: Bar, prices: Prices, hours: &Bar) -> Bar {
    let [open, high, low, _] = prices.missing(&row, Some(hours.close));
    let or = |gone: bool, hour: f64, own: f64| if gone { hour } else { own };
    Bar {
        open: or(open, hours.open, row.open),
        high: or(high, hours.high, row.high).max(row.close),
        low: or(low, hours.low, row.low).min(row.close),
        volume: if row.volume > 0.0 { row.volume } else { hours.volume },
        ..row
    }
}

/// Days put together from hours, and when: (ticker, day) → its bar, or
/// None when there were no hours either (asked again after an hour).
type Filled = std::collections::HashMap<(String, i64), (Option<Bar>, std::time::Instant)>;

/// How long a day still trading goes by the hours last asked for.
const RUNNING: Duration = Duration::from_secs(300);

fn filled() -> &'static std::sync::Mutex<Filled> {
    static F: std::sync::OnceLock<std::sync::Mutex<Filled>> = std::sync::OnceLock::new();
    F.get_or_init(Default::default)
}

/// Yahoo's daily bars for currency pairs (`=X`) close at about their own
/// open since 2010 (issue #118: candles with no body; on EURUSD, 9 days in
/// 10 in 2023–2025), though the open, high and low are the London day's.
/// A pair trades round the clock, so a day closes where the next one opens;
/// the latest day closes at the latest price. High and low take the close
/// in. Weeks, months and every longer interval are built from these days,
/// and the day change in quotes reads them too. At the weekend Yahoo sends
/// the latest price as a day of its own (19 Dec 2026, a Saturday): there's
/// no such day, and once trading starts on Sunday evening it's Monday's.
fn fix_forex_days(bars: &mut Vec<Bar>, meta: &serde_json::Value) {
    for i in 1..bars.len() {
        let next_open = bars[i].open;
        set_close(&mut bars[i - 1], next_open);
    }
    let tz = meta["exchangeTimezoneName"]
        .as_str()
        .and_then(|n| jiff::tz::TimeZone::get(n).ok())
        .unwrap_or(jiff::tz::TimeZone::UTC);
    let price = meta["regularMarketPrice"].as_f64();
    let day = meta["regularMarketTime"]
        .as_i64()
        .and_then(provider::secs_ms)
        .map(|t| to_utc_midnight(t, &tz));
    if let (Some(last), Some(price), Some(day)) = (bars.last_mut(), price, day)
        && last.time == day
    {
        set_close(last, price);
    }
    if let Some(last) = bars.last_mut()
        && weekday(last.time) == 0
    {
        last.time += DAY_MS;
    }
    bars.retain(|b| !matches!(weekday(b.time), 0 | 6));
}

const DAY_MS: i64 = 86_400_000;

/// The weekday of a daily bar's date: 0 is Sunday, 6 Saturday.
fn weekday(day: i64) -> i64 {
    (day.div_euclid(DAY_MS) + 4).rem_euclid(7)
}

fn set_close(b: &mut Bar, close: f64) {
    if close.is_finite() && close > 0.0 {
        b.close = close;
        b.high = b.high.max(close);
        b.low = b.low.min(close);
    }
}

/// The closing print Yahoo's history keeps as a bar of its own on some
/// days (seen on early closes: 27 Nov 2026, AAPL, a 5-minute bar with no
/// volume at 13:00): it starts as the session ends, so it isn't the
/// session's. A US stock's goes with volume too: that's the closing
/// auction, which Yahoo sends for a few hours after an early close and then
/// empties itself (24 Dec 2026: 4.0M shares that evening, none the next
/// morning). Elsewhere one with volume stays. Regular-hours series only
/// (after hours begin there).
fn drop_close_prints(bars: &mut Vec<Bar>, m: opentern_core::calendar::Market) {
    use opentern_core::calendar::{Market, closes_at};
    bars.retain(|b| !((m == Market::Us || b.volume == 0.0) && closes_at(m, b.time)));
}

/// Outside regular hours, a wick more than this far beyond the bar's own
/// open and close and its neighbours' prices is a stray print.
const STRAY: f64 = 0.10;

/// Yahoo's pre-market and after-hours bars carry stray prints: NVDA's 1h
/// had 148 of 12,105 with wicks like a low of 19.03 on an open of 54.52 and
/// a close of 54.59 (10 Jan 2024, 17:00), or a high of 306 on 219.5, and a
/// few whose open or close was the stray (a close of 56.80 between bars at
/// 95.3 and 95.2, 21 May 2024). Outside regular hours, in order:
/// - an open or close that far from the bars either side, which agree with
///   each other, takes theirs (the previous close, the next open);
/// - a high or low that far beyond the bar's open and close and the
///   prices either side is trimmed to the body.
///
/// A real move (an earnings reaction) carries on in the next bar, so the
/// neighbours don't agree and nothing changes.
fn trim_bad_prints(bars: &mut [Bar]) {
    let far = |v: f64, from: f64| (v - from).abs() > from.abs() * STRAY;
    for i in 0..bars.len() {
        if opentern_core::calendar::us_regular(bars[i].time) {
            continue;
        }
        let prev = i.checked_sub(1).map(|j| bars[j].close);
        let next = bars.get(i + 1).map(|b| b.open);
        let b = &mut bars[i];
        if let (Some(p), Some(n)) = (prev, next)
            && !far(n, p)
        {
            if far(b.open, p) && far(b.open, n) {
                b.open = p;
            }
            if far(b.close, p) && far(b.close, n) {
                b.close = n;
            }
        }
        let near = [Some(b.open), Some(b.close), prev, next];
        let top = near.iter().flatten().fold(f64::MIN, |a, &x| a.max(x));
        let bottom = near.iter().flatten().fold(f64::MAX, |a, &x| a.min(x));
        if b.high > top * (1.0 + STRAY) || b.high < b.open.max(b.close) {
            b.high = b.open.max(b.close);
        }
        if b.low < bottom * (1.0 - STRAY) || b.low > b.open.min(b.close) {
            b.low = b.open.min(b.close);
        }
    }
}

/// Yahoo ends intraday replies with a point at the latest price's own time
/// (`regularMarketTime`, open = high = low = close, no volume), off the bar
/// grid. Left alone it became a flat bar of its own: before the open, the
/// previous day's closing print at 16:00 showed as an extra 15m bar, and in
/// a session Yahoo's bars skip it hid the trading from `OwnBar` (it looked
/// like Yahoo's own bar for the period). It moves the last bar when it falls
/// inside it, or (outside the session) right at its end: the closing print,
/// so the last bar ends at the official close like the quote and
/// TradingView's. Anywhere else it's dropped: in session Yahoo's own bar for
/// a new period comes with the next poll, and a session its bars skip is
/// `OwnBar`'s. In pre-market and after hours `regularMarketTime` is still
/// the last regular trade's, so there the point is the one off the grid
/// (issue #15: every poll left a flat bar of its own, and they were saved).
fn fold_now_point(bars: &mut Vec<Bar>, meta: &serde_json::Value, step: i64, prepost: bool) {
    let n = bars.len();
    if n < 2 {
        return;
    }
    let (p, prev) = (bars[n - 1], bars[n - 2]);
    let now = meta["regularMarketTime"].as_i64().and_then(provider::secs_ms);
    let flat = p.open == p.high && p.high == p.low && p.low == p.close && p.volume == 0.0;
    let period = &meta["currentTradingPeriod"];
    let edge = |k: &str, e: &str| period[k][e].as_i64().and_then(provider::secs_ms);
    // Where the bar holding `t` starts: on the last bar's grid, unless a
    // session began since (hourly bars start again at 9:30 and 16:00).
    let starts: Vec<i64> = ["pre", "regular", "post"]
        .into_iter()
        .filter_map(|k| edge(k, "start"))
        .filter(|&e| e > prev.time)
        .collect();
    let bucket = |t: i64| {
        let on = |from: i64| from + (t - from).div_euclid(step) * step;
        starts
            .iter()
            .filter(|&&e| e <= t)
            .map(|&e| on(e))
            .fold(on(prev.time), i64::max)
    };
    // The point: at the quote's time, or (in pre-market and after hours,
    // when that's still the last regular trade's) off the bars' grid.
    let point = now == Some(p.time) || p.time % 60_000 != 0 || bucket(p.time) != p.time;
    if !flat || !point || p.time <= prev.time {
        return;
    }
    let (from, to) = if prepost {
        (edge("pre", "start"), edge("post", "end"))
    } else {
        (edge("regular", "start"), edge("regular", "end"))
    };
    // (Should Yahoo's bars ever cover the night: a day runs from its start.)
    let night = opentern_core::calendar::us_night_start(p.time).filter(|_| prepost);
    let (from, to) = match night {
        Some(start) => (Some(start), Some(i64::MAX)),
        None => (from, to),
    };
    let in_session = matches!((from, to), (Some(a), Some(b)) if a <= p.time && p.time < b);
    let at = bucket(p.time);
    bars.pop();
    // In session, past the last bar: Yahoo leaves the forming bar empty
    // (1m: all minute long) and sends the live price only as this point.
    // It starts that bar, on the session's grid, until Yahoo's own comes.
    // Only within the same session; a session Yahoo's bars skip is left
    // to `OwnBar`.
    if in_session && at > prev.time && from.is_some_and(|f| prev.time >= f) {
        bars.push(Bar {
            time: at,
            open: p.close,
            high: p.close,
            low: p.close,
            close: p.close,
            quote_volume: None,
            volume: 0.0,
        });
        return;
    }
    if at == prev.time || (!in_session && p.time == prev.time + step) {
        let last = bars.last_mut().expect("two bars");
        last.close = p.close;
        last.high = last.high.max(p.close);
        last.low = last.low.min(p.close);
    }
}

/// Last price and previous close from a few daily bars. The previous close
/// is the last bar of a day before the one now trading (the day of
/// `regularMarketTime`): with `range=1d`, Yahoo's `chartPreviousClose` is
/// two sessions old (NIFTY showed -0.24% for -0.22%), and during a session
/// Yahoo's bars skip (Muhurat trading) the latest bar is the day before's.
///
/// Indian stocks take the previous close from Yahoo's own day change
/// (`fulldayChange`): it matched NSE's figures for all NIFTY 50 stocks (10
/// Nov 2026) and counts sessions Yahoo's bars skip, which the bars can't.
fn quote_from(bars: &[Bar], meta: &serde_json::Value, indian: bool, evening: Option<Market>) -> Result<(f64, f64)> {
    // (A price of exactly 0 is a missing one, but for a rate at 0.)
    let near = bars.last().map(|b| b.close);
    let last = meta["regularMarketPrice"]
        .as_f64()
        .filter(|p| Prices::Any.can_be(*p, near))
        .or(near);
    if indian
        && let Some(l) = last
        && let Some(change) = meta["fulldayChange"].as_f64()
        && l - change > 0.0
    {
        return Ok((l, l - change));
    }
    let tz = meta["exchangeTimezoneName"]
        .as_str()
        .and_then(|n| jiff::tz::TimeZone::get(n).ok())
        .unwrap_or(jiff::tz::TimeZone::UTC);
    let today = meta["regularMarketTime"]
        .as_i64()
        .and_then(provider::secs_ms)
        .map(|t| row_day(t, &tz, evening))
        // A currency pair's price on a Saturday is still Friday's.
        .map(|d| match meta["instrumentType"].as_str() {
            Some("CURRENCY") if weekday(d) == 6 => d - DAY_MS,
            _ => d,
        })
        .or(bars.last().map(|b| b.time));
    let prev = match today {
        Some(day) => bars.iter().rev().find(|b| b.time < day).map(|b| b.close),
        None => None,
    }
    .or_else(|| meta["chartPreviousClose"].as_f64())
    .or_else(|| meta["previousClose"].as_f64());
    match (last, prev) {
        (Some(l), Some(p)) => Ok((l, p)),
        _ => Err(Error::Bad("Yahoo: no quote".into())),
    }
}

/// A US stock's pre-market, after-hours or overnight price, shown beside the
/// regular one as TradingView does. It never moves the regular session's bars
/// or day change. From spark's `fulldayPrice`, which follows extended-hours
/// trades (it matched the 1-minute pre-market bars, 12 Nov 2026), and at
/// night from Yahoo's quotes (`night`), which say when it traded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ext {
    pub session: Extended,
    pub price: f64,
    /// The last regular close it's measured from.
    pub base: f64,
    /// When it was fetched (ms).
    pub at: i64,
}

impl Ext {
    pub fn change(&self) -> f64 {
        (self.price / self.base - 1.0) * 100.0
    }

    /// From a price and the last regular close, if it's pre-market or after
    /// hours at `now_ms`. Never overnight: `price` may be from before it.
    pub fn at(now_ms: i64, price: f64, base: f64) -> Option<Ext> {
        Ext::made_up(now_ms, price, base).filter(|e| e.session != Extended::Night)
    }

    /// From a price that traded in the night `now_ms` is in.
    pub(crate) fn night(now_ms: i64, price: f64, base: f64) -> Option<Ext> {
        Ext::made_up(now_ms, price, base).filter(|e| e.session == Extended::Night)
    }

    /// For whichever extended hours are on (demo data).
    pub(crate) fn made_up(now_ms: i64, price: f64, base: f64) -> Option<Ext> {
        let session = opentern_core::calendar::us_extended(now_ms)?;
        (price.is_finite() && price > 0.0 && base.is_finite() && base > 0.0).then_some(Ext {
            session,
            price,
            base,
            at: now_ms,
        })
    }

    /// Still worth showing at `now_ms`: the same extended session and
    /// fetched in the last 10 minutes (polls run every 30 s; a worker
    /// that stopped or kept failing would leave yesterday's price up).
    pub fn fresh(&self, now_ms: i64) -> bool {
        opentern_core::calendar::us_extended(now_ms) == Some(self.session) && now_ms - self.at < 10 * 60_000
    }
}

/// Dividends and splits, dated like daily bars (00:00 UTC of the
/// exchange-local date).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Corporate {
    /// (ex-date, amount per share).
    pub dividends: Vec<(i64, f64)>,
    /// (date, ratio new shares per old: 4 for a 4-for-1 split).
    pub splits: Vec<(i64, f64)>,
    /// Earnings reports, oldest first (the last may be upcoming).
    pub earnings: Vec<crate::earnings::Earning>,
}

pub(crate) fn parse_events(v: &serde_json::Value) -> Corporate {
    let r = &v["chart"]["result"][0];
    let tz = r["meta"]["exchangeTimezoneName"]
        .as_str()
        .and_then(|n| jiff::tz::TimeZone::get(n).ok())
        .unwrap_or(jiff::tz::TimeZone::UTC);
    let day = |e: &serde_json::Value| {
        e["date"]
            .as_i64()
            .and_then(provider::secs_ms)
            .map(|t| to_utc_midnight(t, &tz))
    };
    let mut c = Corporate::default();
    if let Some(m) = r["events"]["dividends"].as_object() {
        c.dividends = m
            .values()
            .filter_map(|e| Some((day(e)?, e["amount"].as_f64()?)))
            .collect();
    }
    if let Some(m) = r["events"]["splits"].as_object() {
        c.splits = m
            .values()
            .filter_map(|e| {
                let (n, d) = (e["numerator"].as_f64()?, e["denominator"].as_f64()?);
                (d > 0.0).then_some((day(e)?, n / d))
            })
            .collect();
    }
    c.dividends.sort_by_key(|x| x.0);
    c.splits.sort_by_key(|x| x.0);
    c
}

/// Dates `bars` as dividends and splits are (00:00 UTC of the local date).
/// Daily and longer ones have that stamp already: read as a moment, it's
/// still the evening before in New York.
fn dater<'a>(bars: &[Bar], tz: &'a jiff::tz::TimeZone) -> impl Fn(i64) -> i64 + use<'a> {
    let dated = bars.iter().all(|b| b.time.rem_euclid(86_400_000) == 0);
    move |t| if dated { t } else { to_utc_midnight(t, tz) }
}

/// Back-adjusts prices for dividends, as TradingView's ADJ: each bar
/// before an ex-date is scaled by (1 − dividend / previous close). Yahoo's
/// prices are already split-adjusted. `tz` dates intraday bars.
pub fn dividend_adjust(bars: &[Bar], dividends: &[(i64, f64)], tz: &jiff::tz::TimeZone) -> Vec<Bar> {
    let factor = dividend_factors(bars, dividends, tz);
    bars.iter().zip(factor).map(|(b, f)| scaled(b, f)).collect()
}

fn scaled(b: &Bar, f: f64) -> Bar {
    Bar {
        open: b.open * f,
        high: b.high * f,
        low: b.low * f,
        close: b.close * f,
        ..*b
    }
}

/// What each bar is multiplied by in `dividend_adjust`.
fn dividend_factors(bars: &[Bar], dividends: &[(i64, f64)], tz: &jiff::tz::TimeZone) -> Vec<f64> {
    let day = dater(bars, tz);
    let days: Vec<i64> = bars.iter().map(|b| day(b.time)).collect();
    let mut factor = vec![1.0f64; bars.len()];
    for &(ex, amount) in dividends {
        // The last bar before the ex-date carries the reference close.
        let Some(k) = days.iter().rposition(|d| *d < ex) else {
            continue;
        };
        if k + 1 >= bars.len() {
            continue;
        }
        let close = bars[k].close;
        if close <= 0.0 || amount <= 0.0 || amount >= close {
            continue;
        }
        let f = 1.0 - amount / close;
        for x in factor.iter_mut().take(k + 1) {
            *x *= f;
        }
    }
    factor
}

/// `dividend_adjust` for bars longer than a day (2D, weeks, months), with
/// the symbol's daily bars: a dividend inside one moves only the days
/// before it, where scaling the bar as a whole moves its close too. The
/// newest bar may be further along than `days`, as it is while it forms.
/// Bars from before `days`, or that don't go with them, are scaled whole.
pub fn dividend_adjust_by_days(
    sym: &Symbol,
    bars: &[Bar],
    tf: Timeframe,
    days: &[Bar],
    dividends: &[(i64, f64)],
    splits: &[(i64, f64)],
) -> Vec<Bar> {
    let utc = jiff::tz::TimeZone::UTC;
    let round = crate::hub::day_starts(sym) == crate::resample::Day::Midnight;
    let key = |t: i64| crate::resample::long_bucket(t, tf, round);
    let (Some(first), Some(last)) = (bars.first(), bars.last()) else {
        return Vec::new();
    };
    // Only the days of these bars (a replay ends before today), and a few
    // more in front to see a split by its gap.
    let from = days.partition_point(|d| key(d.time) < key(first.time));
    let to = days.partition_point(|d| key(d.time) <= key(last.time));
    let few = from.saturating_sub(30);
    let days = &days[few..to.max(few)];
    let split = split_adjust(days, splits, &utc);
    let days = &split.as_deref().unwrap_or(days)[(from - few).min(days.len())..];
    let Some(start) = days.first().map(|d| d.time) else {
        return dividend_adjust(bars, dividends, &utc);
    };
    let (old, new): (Vec<_>, Vec<_>) = dividends.iter().copied().partition(|(ex, _)| *ex <= start);
    // Those have no day before them: they move the bars before their own,
    // which may be stamped earlier (a Monday the market was shut).
    let own = |ex: i64| bars.get(bars.partition_point(|b| key(b.time) < key(ex)));
    let old: Vec<_> = old.iter().filter_map(|&(ex, a)| Some((own(ex)?.time, a))).collect();
    let bars = dividend_adjust(bars, &old, &utc);
    let factor = dividend_factors(days, &new, &utc);
    let mut at = 0;
    bars.iter()
        .map(|b| {
            let k = key(b.time);
            at += days[at..].partition_point(|d| key(d.time) < k);
            let n = days[at..].partition_point(|d| key(d.time) == k);
            let (inside, f) = (&days[at..at + n], &factor[at..at + n]);
            let (Some(open), Some(&end)) = (inside.first(), f.last()) else {
                // Between days there are: scaled as the next one is.
                return scaled(b, factor.get(at).copied().unwrap_or(1.0));
            };
            let cut = f.partition_point(|x| *x != end);
            if cut == 0 {
                return scaled(b, end);
            }
            if (open.open / b.open - 1.0).abs() > 0.02 {
                return scaled(b, f[0]);
            }
            let fold = |of: &mut dyn Iterator<Item = Bar>| of.reduce(|a, b| crate::resample::merge(&a, &b));
            let before = fold(&mut inside[..cut].iter().copied());
            let moved = fold(&mut inside[..cut].iter().zip(f).map(|(d, f)| scaled(d, *f)));
            let after = fold(&mut inside[cut..].iter().copied());
            let (Some(before), Some(moved), Some(after)) = (before, moved, after) else {
                return scaled(b, f[0]);
            };
            // What the bar saw past the days there are: its close, and an
            // extreme that no day before the dividend made.
            let high = after
                .high
                .max(b.close)
                .max(if b.high > before.high { b.high } else { f64::MIN });
            let low = after
                .low
                .min(b.close)
                .min(if b.low < before.low { b.low } else { f64::MAX });
            Bar {
                open: moved.open,
                high: moved.high.max(high * end),
                low: moved.low.min(low * end),
                close: b.close * end,
                ..*b
            }
        })
        .collect()
}

/// Adjusts for splits (and bonus issues, which Yahoo lists as splits) that
/// the prices don't reflect yet: a source that serves raw prices, or one
/// that hasn't caught up. Bars before it are divided by the factor and
/// their volume multiplied, so a 2-for-1 split doesn't read as a 50% fall;
/// prices already adjusted show no gap and are left alone. The factor is
/// the listed ratio when the price gap across the date matches it, else
/// the gap itself when it's large and a clean ratio (5, 5/2, 1/10): Yahoo
/// lists a split plus a bonus on one day as the split alone (Bajaj
/// Finance, June 2025: "2:1" for ×10 the shares), and its intraday bars
/// are adjusted by the listed part only. `tz` dates intraday bars.
pub fn split_adjust(bars: &[Bar], splits: &[(i64, f64)], tz: &jiff::tz::TimeZone) -> Option<Vec<Bar>> {
    let day = dater(bars, tz);
    let mut factor = vec![1.0f64; bars.len()];
    let mut any = false;
    for &(date, ratio) in splits {
        if !ratio.is_finite() || ratio <= 0.0 {
            continue;
        }
        let k = bars.partition_point(|b| day(b.time) < date);
        if k == 0 {
            continue;
        }
        let mut f = None;
        if k < bars.len() && day(bars[k].time) - date <= 7 * 86_400_000 {
            let (before, after) = (bars[k - 1].close, bars[k].open);
            if before > 0.0 && after > 0.0 {
                let gap = (before / after).ln();
                // Small ratios can't be told apart from an ordinary day's move.
                let listed = ratio.ln().abs() >= 1.2f64.ln() && (gap - ratio.ln()).abs() < 0.4 * ratio.ln().abs();
                f = if listed { Some(ratio) } else { clean_ratio(gap) };
            }
        }
        // No gap on the date: Yahoo may have adjusted only part of the way
        // back (TRENT's June 2026 3:2 bonus, adjusted from 1 Jan 2026 only).
        let mut at = k;
        if f.is_none()
            && let Some(j) = partial_adjustment(bars, k, date, ratio, &day)
        {
            (at, f) = (j, Some(ratio));
        }
        if let Some(f) = f {
            for x in factor.iter_mut().take(at) {
                *x /= f;
            }
            any = true;
        }
    }
    any.then(|| {
        bars.iter()
            .zip(factor)
            .map(|(b, f)| Bar {
                open: b.open * f,
                high: b.high * f,
                low: b.low * f,
                close: b.close * f,
                quote_volume: None,
                volume: if f > 0.0 { b.volume / f } else { b.volume },
                ..*b
            })
            .collect()
    })
}

/// Where Yahoo stopped adjusting for a split it adjusted only part of the
/// way back: the bar (before `k`, the split date's, and within a year of
/// it) that opens off its previous close by the listed ratio, within 3%.
/// The closest match wins. Ratios under 1.25 (or over 1/1.25) are left
/// alone: a day's move could fake them. So is a window where the prices
/// also jump back by the ratio: that's a bad day in Yahoo's history (M&M
/// and TCS at double the price on 28 Jul 2005), not an adjustment's edge.
fn partial_adjustment(bars: &[Bar], k: usize, date: i64, ratio: f64, day: &impl Fn(i64) -> i64) -> Option<usize> {
    let want = ratio.ln();
    if !want.is_finite() || want.abs() < 1.25f64.ln() {
        return None;
    }
    // Every gap from a week before the year to a week after the date: a
    // jump back may sit on the split date itself (L&T, 27–28 Sep 2006).
    let week = 7 * 86_400_000;
    let from = date - 366 * 86_400_000;
    let end = bars.partition_point(|b| day(b.time) <= date + week);
    let gaps: Vec<(usize, f64)> = (1..end)
        .rev()
        .take_while(|&j| day(bars[j].time) >= from - week)
        .filter(|&j| bars[j - 1].close > 0.0 && bars[j].open > 0.0)
        .map(|j| (j, (bars[j - 1].close / bars[j].open).ln()))
        .collect();
    let near = |g: f64, to: f64| (g - to).abs() < 1.03f64.ln();
    if gaps.iter().any(|&(_, g)| (g + want).abs() < 0.1 * want.abs()) {
        return None;
    }
    gaps.iter()
        .filter(|&&(j, g)| j < k && day(bars[j].time) >= from && near(g, want))
        .min_by(|a, b| (a.1 - want).abs().total_cmp(&(b.1 - want).abs()))
        .map(|&(j, _)| j)
}

/// A gap (log of before ÷ after) that is a split's or bonus's factor
/// within 3%: a whole number or a half (2, 2.5, 3, 5, 10, …; inverted for
/// a reverse split). Nothing under 2×, which a day's move could be.
fn clean_ratio(gap: f64) -> Option<f64> {
    if !gap.is_finite() || gap.abs() < 1.9f64.ln() {
        return None;
    }
    let g = gap.abs().exp();
    let r = (g * 2.0).round() / 2.0;
    (r >= 2.0 && (r.ln() - g.ln()).abs() < 0.03).then_some(if gap > 0.0 { r } else { 1.0 / r })
}

impl Yahoo {
    /// The symbol's whole dividend and split history.
    pub fn corporate(&self, sym: &Symbol) -> Result<Corporate> {
        let url = format!(
            "{CHART}/{}?interval=1d&period1=0&period2={}&events=div%7Csplit",
            urlencode(&ticker(&sym.id)),
            provider::now_ms() / 1000
        );
        Ok(parse_events(&provider::get_json(&self.agent, &url)?))
    }

    fn chart(&self, sym: &Symbol, tf: Timeframe, range: &str) -> Result<(Vec<Bar>, serde_json::Value)> {
        // Weeks and months are built from the daily bars. Yahoo's own end
        // the current week (month) at yesterday and send today as a bar of
        // its own (NVDA, 12 Nov 2026: a week of 9 Nov closing at 173.73 and
        // a "week" of 12 Nov), and Indian daily bars get a special session
        // Yahoo's bars leave out (from the quote, below).
        if !tf.is_intraday() && tf.unit != opentern_core::Unit::Day {
            let day = Timeframe::parse("1D").ok_or_else(|| Error::Bad("No daily interval".into()))?;
            let whole = range == "max";
            let (daily, meta) = self.chart(sym, day, if whole { "max" } else { "2y" })?;
            // Daily bars are dated at UTC midnight, which is how weeks and
            // months are bucketed.
            let mut out = crate::resample::resample(&daily, tf, &jiff::tz::TimeZone::UTC);
            // A window that starts mid-week or mid-month: its first bar is partial.
            if !whole && !out.is_empty() {
                out.remove(0);
            }
            return Ok((out, meta));
        }
        let (iv, _) = interval(tf).ok_or_else(|| Error::Bad(format!("Yahoo has no {} bars", tf.label())))?;
        // `range=max` quietly switches to 3-month bars, so ask for the whole
        // history by dates instead.
        let span = if range == "max" {
            format!("period1=0&period2={}", provider::now_ms() / 1000)
        } else {
            format!("range={range}")
        };
        let url = format!(
            "{CHART}/{}?interval={iv}&{span}&includePrePost={}&events=split",
            urlencode(&ticker(&sym.id)),
            self.prepost
        );
        let v = provider::get_json(&self.agent, &url)?;
        let (mut bars, meta) = parse_rows(&v, !tf.is_intraday(), evening_market(sym))?;
        if !tf.is_intraday() {
            self.fill_days(sym, &v, &meta, &mut bars);
            if ticker(&sym.id).ends_with("=X") {
                fix_forex_days(&mut bars, &meta);
            }
        }
        // Before anything goes by its prices (and again in `sane::Checked`,
        // which quotes and the hours above don't pass).
        Prices::of(&sym.id).mend_all(&mut bars);
        if let Some(step) = tf.millis().filter(|_| tf.is_intraday()) {
            fold_now_point(&mut bars, &meta, step, self.prepost);
            if self.prepost {
                trim_bad_prints(&mut bars);
            } else {
                drop_close_prints(&mut bars, opentern_core::calendar::Market::of(sym));
            }
        }
        // Splits Yahoo hasn't (fully) adjusted these bars for.
        let splits = parse_events(&v).splits;
        if !splits.is_empty() {
            let tz = meta["exchangeTimezoneName"]
                .as_str()
                .and_then(|n| jiff::tz::TimeZone::get(n).ok())
                .unwrap_or(jiff::tz::TimeZone::UTC);
            if let Some(adj) = split_adjust(&bars, &splits, &tz) {
                bars = adj;
            }
        }
        // A session the exchange held that Yahoo's bars skip (Muhurat trading).
        if !tf.is_intraday()
            && let Some(b) = skipped_day(sym, &meta, &bars)
        {
            bars.push(b);
        }
        // Never pass off bars of another length as the ones asked for.
        if let Some(g) = meta["dataGranularity"].as_str()
            && g != iv
            && !(g == "1h" && iv == "60m")
        {
            return Err(Error::Bad(format!("Yahoo sent {g} bars instead of {iv}.")));
        }
        Ok((bars, meta))
    }

    /// Puts together the recent days Yahoo sent empty (`empty_days`) or in
    /// part (`broken_days`) from their hours, which it does have. One
    /// request, kept: for the run once the day is over, for `RUNNING` while
    /// it isn't. Best effort: a day in part is then flat at its close
    /// (`sane`), an empty one is left out.
    fn fill_days(&self, sym: &Symbol, v: &serde_json::Value, meta: &serde_json::Value, bars: &mut Vec<Bar>) {
        let tz = meta["exchangeTimezoneName"]
            .as_str()
            .and_then(|n| jiff::tz::TimeZone::get(n).ok())
            .unwrap_or(jiff::tz::TimeZone::UTC);
        let evening = evening_market(sym);
        let (now, prices) = (provider::now_ms(), Prices::of(&sym.id));
        let tk = ticker(&sym.id);
        // (A pair's weekend rows are empty as they should be.)
        let mut days = match tk.ends_with("=X") {
            true => Vec::new(),
            false => empty_days(v, &tz, now, evening),
        };
        days.extend(broken_days(bars, prices, now));
        if days.is_empty() {
            return;
        }
        let running = row_day(now, &tz, evening);
        let known = |day: i64| {
            let f = filled().lock().unwrap_or_else(|e| e.into_inner());
            let (bar, at) = f.get(&(tk.clone(), day)).copied()?;
            let kept = match bar {
                _ if day >= running => at.elapsed() < RUNNING,
                Some(_) => true,
                None => at.elapsed() < Duration::from_secs(3600),
            };
            kept.then_some(bar)
        };
        if days.iter().any(|d| known(*d).is_none()) {
            let url = format!("{CHART}/{}?interval=60m&range=1mo&includePrePost=false", urlencode(&tk));
            let hours = provider::get_json(&self.agent, &url).and_then(|v| parse_chart(&v, false));
            let mut hours = hours.map(|h| h.0).unwrap_or_default();
            prices.mend_all(&mut hours);
            let mut f = filled().lock().unwrap_or_else(|e| e.into_inner());
            for d in &days {
                f.insert(
                    (tk.clone(), *d),
                    (day_of(&hours, *d, &tz, evening), std::time::Instant::now()),
                );
            }
        }
        for b in days.iter().filter_map(|d| known(*d).flatten()) {
            match bars.binary_search_by_key(&b.time, |x| x.time) {
                Err(i) => bars.insert(i, b),
                Ok(i) => {
                    bars[i] = rebuilt(bars[i], prices, &b);
                    // The prices since its hours were asked for count too.
                    let mut f = filled().lock().unwrap_or_else(|e| e.into_inner());
                    if let Some((Some(h), _)) = f.get_mut(&(tk.clone(), b.time)) {
                        h.high = h.high.max(bars[i].close);
                        h.low = h.low.min(bars[i].close);
                    }
                }
            }
        }
    }

    /// Bars from `start` and the reply's `meta` (the live quote).
    fn since_with_meta(&self, sym: &Symbol, tf: Timeframe, start: i64) -> Result<(Vec<Bar>, serde_json::Value)> {
        let age = provider::now_ms() - start;
        let range = match age / 86_400_000 {
            0..=4 if tf.is_intraday() => "5d",
            0..=25 => "1mo",
            _ => interval(tf).map(|(_, r)| r).unwrap_or("max"),
        };
        let (bars, meta) = self.chart(sym, tf, range)?;
        Ok((bars.into_iter().filter(|b| b.time >= start).collect(), meta))
    }

    /// Searches Yahoo for stocks, funds, indices and currencies.
    pub fn search(&self, query: &str) -> Result<Vec<Symbol>> {
        let url = format!("{SEARCH}?q={}&quotesCount=20&newsCount=0", urlencode(query));
        let v = provider::get_json(&self.agent, &url)?;
        let empty = Vec::new();
        Ok(v["quotes"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter_map(|q| {
                let symbol = q["symbol"].as_str()?;
                let exchange = q["exchange"].as_str().unwrap_or("");
                let qt = q["quoteType"].as_str().unwrap_or("EQUITY");
                if qt == "CRYPTOCURRENCY" || qt == "OPTION" {
                    return None;
                }
                let id = id_for(exchange, symbol);
                let ex = id.split(':').next().unwrap_or("");
                let tz = match ex {
                    "NSE" | "BSE" => "Asia/Kolkata",
                    "NASDAQ" | "NYSE" | "AMEX" => "America/New_York",
                    "BMFBOVESPA" => "America/Sao_Paulo",
                    _ => "UTC",
                };
                // B3's short names are padded columns ("PETROBRAS   PN      N2").
                let name = q["longname"].as_str().or(q["shortname"].as_str()).unwrap_or(symbol);
                Some(Symbol {
                    description: name.split_whitespace().collect::<Vec<_>>().join(" "),
                    kind: kind(qt),
                    currency: if ex == "BMFBOVESPA" {
                        "BRL".into()
                    } else {
                        String::new()
                    },
                    // Pairs quote to a tenth of a pip (Yahoo's search has no step).
                    tick_size: if kind(qt) == AssetKind::Forex {
                        opentern_core::forex_tick(symbol)
                    } else {
                        0.01
                    },
                    min_qty: 0.0,
                    timezone: tz.into(),
                    id,
                })
            })
            .collect())
    }

    /// A B3 ticker typed in full (`BMFBOVESPA:BOVA11`), if Yahoo charts
    /// it: its search misses some (ETFs) that its charts have.
    pub fn b3_listing(&self, ticker: &str) -> Option<Symbol> {
        let sym = opentern_core::b3::symbol(ticker, "", AssetKind::Stock);
        let day = Timeframe::parse("1D")?;
        let (_, meta) = self.chart(&sym, day, "5d").ok()?;
        let name = meta["longName"]
            .as_str()
            .or(meta["shortName"].as_str())
            .unwrap_or(ticker);
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        Some(opentern_core::b3::symbol(
            ticker,
            &name,
            kind(meta["instrumentType"].as_str().unwrap_or("")),
        ))
    }

    /// Last price and previous close.
    pub fn quote(&self, sym: &Symbol) -> Result<(f64, f64)> {
        self.quote_at(sym).map(|(last, prev, _)| (last, prev))
    }

    /// The same, and when that price traded (ms).
    pub(crate) fn quote_at(&self, sym: &Symbol) -> Result<(f64, f64, Option<i64>)> {
        let day = Timeframe::parse("1D").ok_or_else(|| Error::Bad("No daily interval".into()))?;
        let (mut bars, mut meta) = self.chart(sym, day, "5d")?;
        // Early in a future's day Yahoo answers five days with none at all,
        // and `chartPreviousClose` is then two sessions old (31 Dec 2026: ES
        // at -1.4% for -0.2%). A month has them.
        if bars.is_empty() && evening_market(sym).is_some() {
            (bars, meta) = self.chart(sym, day, "1mo")?;
        }
        let (last, prev) = quote_from(&bars, &meta, indian(sym), evening_market(sym))?;
        let traded = meta["regularMarketTime"].as_i64().and_then(provider::secs_ms);
        Ok((last, prev, traded))
    }
}

impl Provider for Yahoo {
    fn whole_history(&self, tf: Timeframe) -> bool {
        // Days, weeks and months go back to the listing; intraday bars only
        // a fixed range.
        !tf.is_intraday()
    }

    fn cache_id(&self, sym: &Symbol) -> String {
        if self.long {
            format!("{}#long", sym.id)
        } else {
            sym.id.clone()
        }
    }

    fn natives(&self) -> Vec<Timeframe> {
        if self.long {
            return vec![Timeframe::new(30, opentern_core::Unit::Minute)];
        }
        ["1m", "2m", "5m", "15m", "30m", "90m", "1h", "1D", "1W", "1M"]
            .iter()
            .filter_map(|s| Timeframe::parse(s))
            .collect()
    }

    /// Everything Yahoo has for the interval: it can't page further back,
    /// so there's no point holding any of it back.
    fn latest(&self, sym: &Symbol, tf: Timeframe, _n: usize) -> Result<Vec<Bar>> {
        let (_, range) = interval(tf).ok_or_else(|| Error::Bad(format!("Yahoo has no {} bars", tf.label())))?;
        let bars = self.chart(sym, tf, range)?.0;
        match bars.first() {
            Some(first) if self.long => {
                let hours = self.hours_before(sym, i64::MIN, first.time);
                Ok(after_hours(hours, bars))
            }
            _ => Ok(bars),
        }
    }

    fn since(&self, sym: &Symbol, tf: Timeframe, start: i64) -> Result<Vec<Bar>> {
        let bars = self.since_with_meta(sym, tf, start)?.0;
        match bars.first() {
            // Away for longer than half hours go back: hours in between,
            // from the last of the bars there are (`hub::overlap_start`).
            Some(first) if self.long && first.time - start > 7 * 86_400_000 => {
                let mut all = first_halved(&self.hours_before(sym, start, first.time)?);
                all.extend(bars);
                Ok(all)
            }
            _ => Ok(bars),
        }
    }

    /// Yahoo only serves its fixed range per interval, all at once. The
    /// hours before the half hours are asked for again when they're missing.
    fn before(&self, sym: &Symbol, _: Timeframe, end: i64, _: usize) -> Result<Vec<Bar>> {
        // (A few days to spare: its range ends a little short.)
        if !self.long || end < provider::now_ms() - HOURS_BACK + 5 * 86_400_000 {
            return Ok(Vec::new());
        }
        self.hours_before(sym, i64::MIN, end)
    }

    fn stream(&self, sym: &Symbol, tf: Timeframe, sink: &mut dyn FnMut(Live) -> bool) -> Result<()> {
        let market = opentern_core::calendar::Market::of(sym);
        let mut last_poll = provider::now_ms();
        let late = crate::hub::late(sym);
        let mut since = stream_from(late, tf, last_poll);
        let mut own = OwnBar::default();
        let mut forming: Option<Bar> = None;
        // Yahoo has no bars of the night (24 Dec 2026). Asked every 5
        // minutes with EXT on, and as often as by day once it sends one.
        let mut nights = false;
        loop {
            let now = provider::now_ms();
            let night = || self.prepost && opentern_core::calendar::us_night(now);
            if poll_due(market, last_poll, now) || (nights && now - last_poll >= POLL && night()) {
                last_poll = now;
                let (mut bars, meta) = self.since_with_meta(sym, tf, since)?;
                // A bar started from Yahoo's live point (`fold_now_point`)
                // keeps its open, high and low from the polls before.
                if let (Some(b), Some(f)) = (bars.last_mut(), forming) {
                    keep_forming(b, f);
                }
                forming = bars.last().copied();
                let newest = bars.last().copied();
                nights = newest.is_some_and(|b| opentern_core::calendar::us_night(b.time));
                // A day is asked for once more after it's over: Yahoo may have
                // had it only in part, and settles it after the close.
                let from = bars.len().saturating_sub(if tf.is_intraday() { 1 } else { 2 });
                since = bars.get(from).map_or(since, |b| b.time);
                for b in bars {
                    if !sink(Live::Bar(b)) {
                        return Ok(());
                    }
                }
                // Trading Yahoo's bars don't show (yet): build it from the quote.
                if let Some(b) = own.update(sym, tf, &meta, newest, provider::now_ms())
                    && !sink(Live::Bar(b))
                {
                    return Ok(());
                }
            }
            std::thread::sleep(Duration::from_millis(250));
            if !sink(Live::Idle) {
                return Ok(());
            }
        }
    }
}

/// From when a chart's polls ask for bars until one has come: two bars back,
/// counted from the time its prices, `late` (ms), are at. From now, a future's bars
/// (10 minutes late) were all older on 5 minutes and less: the price stood
/// still until a new bar opened, and on 1 minute some were never sent.
fn stream_from(late: i64, tf: Timeframe, now: i64) -> i64 {
    now - late - tf.millis().unwrap_or(86_400_000) * 2
}

/// NSE and BSE symbols.
fn indian(sym: &Symbol) -> bool {
    matches!(sym.exchange(), "NSE" | "BSE")
}

/// The day's bar from Yahoo's quote, when its bars skip a session that's
/// running or is the latest one (Muhurat trading): high, low, close and
/// volume are the quote's; the open is the previous official close (price
/// − Yahoo's day change), as Yahoo gives no open. Yahoo's history never
/// gets these days, so the bar lasts only as long as the cache keeps it
/// (the exchanges' own files would have the exact bar, but NSE's terms
/// forbid automated collection: §9, checked 10 Nov 2026).
pub(crate) fn skipped_day(sym: &Symbol, meta: &serde_json::Value, bars: &[Bar]) -> Option<Bar> {
    use opentern_core::calendar::{self, Market};
    if !indian(sym) {
        return None;
    }
    let price = meta["regularMarketPrice"]
        .as_f64()
        .filter(|p| p.is_finite() && *p > 0.0)?;
    let t = provider::secs_ms(meta["regularMarketTime"].as_i64()?)?;
    let tz = Market::India.tz();
    let local = jiff::Timestamp::from_millisecond(t).ok()?.to_zoned(tz.clone()).date();
    let skipped = calendar::special(Market::India, local).is_some()
        || matches!(
            local.weekday(),
            jiff::civil::Weekday::Saturday | jiff::civil::Weekday::Sunday
        )
        || calendar::holiday(Market::India, local).is_some();
    let day = to_utc_midnight(t, &tz);
    if !skipped || bars.last().is_some_and(|b| b.time >= day) {
        return None;
    }
    let prev = meta["fulldayChange"]
        .as_f64()
        .map(|c| price - c)
        .filter(|p| *p > 0.0)
        .unwrap_or(price);
    let high = meta["regularMarketDayHigh"]
        .as_f64()
        .unwrap_or(price)
        .max(price)
        .max(prev);
    let low = meta["regularMarketDayLow"]
        .as_f64()
        .unwrap_or(price)
        .min(price)
        .min(prev);
    Some(Bar {
        time: day,
        open: prev,
        high,
        low,
        close: price,
        quote_volume: None,
        volume: meta["regularMarketVolume"].as_f64().unwrap_or(0.0),
    })
}

/// An intraday bar built from Yahoo's live quote (`meta.regularMarketPrice`
/// and `regularMarketTime`) for trading its bars don't show. Its quotes count
/// Diwali's Muhurat session, but its bars leave it out (8 Nov 2026), so
/// without this a chart would sit still while the session runs. Only for
/// Indian symbols, only while the quote is fresh (≤ 10 minutes old) and
/// the exchange is in a session at the quote's time, or it's a day with
/// no regular session (a special session not yet listed in the
/// calendar). Once Yahoo's own bar has the period, that replaces this one.
#[derive(Default)]
pub(crate) struct OwnBar {
    bar: Option<Bar>,
    /// The day's volume when the bar started (intraday bars count the change).
    day_volume_at_start: f64,
}

impl OwnBar {
    pub(crate) fn update(
        &mut self,
        sym: &Symbol,
        tf: Timeframe,
        meta: &serde_json::Value,
        newest: Option<Bar>,
        now: i64,
    ) -> Option<Bar> {
        use opentern_core::calendar::{self, Market, State};
        if !indian(sym) {
            return None;
        }
        let price = meta["regularMarketPrice"]
            .as_f64()
            .filter(|p| p.is_finite() && *p > 0.0)?;
        let t = provider::secs_ms(meta["regularMarketTime"].as_i64()?)?;
        if now - t > 10 * 60_000 {
            self.bar = None;
            return None;
        }
        let tz = Market::India.tz();
        let local = jiff::Timestamp::from_millisecond(t).ok()?.to_zoned(tz.clone()).date();
        let unlisted = matches!(
            local.weekday(),
            jiff::civil::Weekday::Saturday | jiff::civil::Weekday::Sunday
        ) || calendar::holiday(Market::India, local).is_some();
        if calendar::state(Market::India, t) != State::Open && !unlisted {
            return None;
        }
        if !tf.is_intraday() {
            // Days come with `skipped_day`; weeks and months are built from days.
            return None;
        }
        let day_volume = meta["regularMarketVolume"].as_f64().unwrap_or(0.0);
        let bucket = crate::builder::BarBuilder::new(tf, tz.clone(), None).bucket(t);
        if newest.is_some_and(|n| n.time >= bucket) {
            // Yahoo has this period itself.
            self.bar = None;
            return None;
        }
        let bar = match self.bar {
            Some(b) if b.time == bucket => Bar {
                high: b.high.max(price),
                low: b.low.min(price),
                close: price,
                ..b
            },
            _ => {
                self.day_volume_at_start = day_volume;
                Bar {
                    time: bucket,
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    quote_volume: None,
                    volume: 0.0,
                }
            }
        };
        let bar = Bar {
            quote_volume: None,

            volume: (day_volume - self.day_volume_at_start).max(0.0),
            ..bar
        };
        self.bar = Some(bar);
        Some(bar)
    }
}

pub(crate) fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charts_poll_slowly_while_their_market_is_shut() {
        use opentern_core::calendar::Market;
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let due = poll_due;
        // Wed 2 Dec 2026. NSE trades 03:45–10:00 UTC.
        let open = ms("2026-12-02T05:00:00Z");
        assert!(!due(Market::India, open, open + POLL - 1));
        assert!(due(Market::India, open, open + POLL));
        // Shut: only every 5 minutes.
        let night = ms("2026-12-02T18:00:00Z");
        assert!(!due(Market::India, night, night + POLL));
        assert!(!due(Market::India, night, night + 60_000));
        assert!(due(Market::India, night, night + POLL_SHUT));
        // Fast from 5 minutes before the open (03:40) to 5 after the close (10:05).
        let early = ms("2026-12-02T03:40:30Z");
        assert!(due(Market::India, early - POLL, early));
        let too_early = ms("2026-12-02T03:30:00Z");
        assert!(!due(Market::India, too_early - POLL, too_early));
        let late = ms("2026-12-02T10:04:00Z");
        assert!(due(Market::India, late - POLL, late));
        // Then 5 minutes apart.
        let later = ms("2026-12-02T10:20:00Z");
        assert!(!due(Market::India, later - POLL, later));
        // US pre-market (from 04:00 New York, 09:00 UTC in December).
        let pre = ms("2026-12-02T09:30:00Z");
        assert!(due(Market::Us, pre, pre + POLL));
        // Saturday: US shut all day.
        let sat = ms("2026-12-05T16:00:00Z");
        assert!(!due(Market::Us, sat, sat + POLL));
    }

    /// Stray after-hours prints lose their wick; regular hours, and a real
    /// after-hours move (open and close moved with it), keep theirs.
    #[test]
    fn stray_prints_outside_regular_hours_are_trimmed() {
        let ms = |t: &str| t.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let bar = |t: &str, o: f64, h: f64, l: f64, c: f64| Bar {
            time: ms(t),
            open: o,
            high: h,
            low: l,
            close: c,
            quote_volume: None,
            volume: 0.0,
        };
        let mut b = vec![
            bar("2024-01-10T21:00:00Z", 54.5, 54.6, 54.4, 54.5),
            // As seen: 17:00 New York, a low of 19.03.
            bar("2024-01-10T22:00:00Z", 54.52, 62.72, 19.03, 54.59),
            bar("2024-01-10T23:00:00Z", 54.6, 54.7, 54.5, 54.6),
            // An earnings reaction: the price moved, open to close.
            bar("2024-01-11T00:00:00Z", 54.6, 61.0, 54.5, 60.8),
            // Regular hours keep whatever they have.
            bar("2024-01-11T15:00:00Z", 60.0, 80.0, 40.0, 60.5),
        ];
        trim_bad_prints(&mut b);
        assert_eq!((b[1].high, b[1].low), (54.59, 54.52), "stray both ways");
        // A stray close between agreeing neighbours (21 May 2024, as seen),
        // and the next bar's wick down to it.
        let mut c = vec![
            bar("2024-05-21T19:00:00Z", 95.08, 95.40, 95.01, 95.35),
            bar("2024-05-21T20:00:00Z", 95.386, 95.386, 56.798, 56.798),
            bar("2024-05-21T21:00:00Z", 95.249, 95.2525, 63.213, 95.2525),
            bar("2024-05-21T22:00:00Z", 95.2525, 95.35, 95.23, 95.28),
        ];
        trim_bad_prints(&mut c);
        assert_eq!((c[1].close, c[1].low), (95.249, 95.249));
        assert_eq!(c[2].low, 95.249);
        // A stray open (8 Oct 2024).
        let mut o = vec![
            bar("2024-10-08T21:00:00Z", 132.54, 132.83, 132.54, 132.825),
            bar("2024-10-08T22:00:00Z", 87.08, 132.71, 82.0, 132.71),
            bar("2024-10-08T23:00:00Z", 132.72, 133.04, 132.68, 133.0),
        ];
        trim_bad_prints(&mut o);
        assert_eq!((o[1].open, o[1].low), (132.825, 132.71));
        assert_eq!((b[3].high, b[3].low), (61.0, 54.5), "a real move stays");
        assert_eq!((b[4].high, b[4].low), (80.0, 40.0), "regular hours untouched");
    }

    /// The early close's closing print goes, its auction's volume or not;
    /// the session's own bars stay, and outside the US a bar with trades.
    #[test]
    fn close_prints_are_dropped() {
        let ms = |t: &str| t.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let bar = |t: &str, v: f64, o: f64| Bar {
            time: ms(t),
            open: o,
            high: 359.0,
            low: 358.5,
            close: 358.9,
            quote_volume: None,
            volume: v,
        };
        let flat = |t: &str| Bar {
            time: ms(t),
            open: 358.98,
            high: 358.98,
            low: 358.98,
            close: 358.98,
            quote_volume: None,
            volume: 0.0,
        };
        let us = opentern_core::calendar::Market::Us;
        // Friday 27 Nov 2026 closes at 13:00 New York (18:00 UTC).
        let mut b = vec![bar("2026-11-27T17:55:00Z", 900.0, 358.7), flat("2026-11-27T18:00:00Z")];
        drop_close_prints(&mut b, us);
        assert_eq!(b.len(), 1);
        let mut b = vec![
            bar("2026-11-27T17:55:00Z", 900.0, 358.7),
            bar("2026-11-27T18:00:00Z", 5.0, 358.7),
        ];
        drop_close_prints(&mut b, us);
        assert_eq!(b.len(), 1, "the closing auction isn't the session's");
        // NSE closes at 15:30 (10:00 UTC).
        let mut b = vec![bar("2026-11-27T10:00:00Z", 5.0, 358.7)];
        drop_close_prints(&mut b, opentern_core::calendar::Market::India);
        assert_eq!(b.len(), 1, "a bar with trades isn't a print there");
        let mut b = vec![flat("2026-11-27T17:00:00Z")];
        drop_close_prints(&mut b, us);
        assert_eq!(b.len(), 1, "flat in the session: a quiet bar");
        // As seen: not flat, but no volume, at the early close.
        let mut b = vec![bar("2026-11-27T18:00:00Z", 0.0, 358.77)];
        drop_close_prints(&mut b, us);
        assert!(b.is_empty());
    }

    #[test]
    fn a_forming_bar_keeps_its_open_high_and_low() {
        let bar = |t: i64, o: f64, h: f64, l: f64, c: f64, v: f64| Bar {
            time: t,
            open: o,
            high: h,
            low: l,
            close: c,
            quote_volume: None,
            volume: v,
        };
        let first = bar(60_000, 10.0, 10.0, 10.0, 10.0, 0.0);
        let mut next = bar(60_000, 9.5, 9.5, 9.5, 9.5, 0.0);
        keep_forming(&mut next, first);
        assert_eq!(next, bar(60_000, 10.0, 10.0, 9.5, 9.5, 0.0));
        // Yahoo's own bar replaces it whole.
        let mut real = bar(60_000, 9.9, 10.2, 9.4, 9.6, 500.0);
        keep_forming(&mut real, next);
        assert_eq!(real, bar(60_000, 9.9, 10.2, 9.4, 9.6, 500.0));
        // One it takes back to its price alone keeps what it had.
        let mut point = bar(60_000, 9.3, 9.3, 9.3, 9.3, 0.0);
        keep_forming(&mut point, real);
        assert_eq!(point, bar(60_000, 9.9, 10.2, 9.3, 9.3, 500.0));
        // Its own without volume (an index) replaces it too.
        let mut index = bar(60_000, 9.9, 10.0, 9.4, 9.6, 0.0);
        keep_forming(&mut index, next);
        assert_eq!(index, bar(60_000, 9.9, 10.0, 9.4, 9.6, 0.0));
        // A new minute starts fresh.
        let mut later = bar(120_000, 9.7, 9.7, 9.7, 9.7, 0.0);
        keep_forming(&mut later, next);
        assert_eq!(later.open, 9.7);
    }

    #[test]
    fn yahoos_now_point_joins_its_bar() {
        // NVDA, 11-12 Nov 2026 (seconds): 15m bars, session 14:30-21:00 UTC.
        let m15 = 900_000;
        let bar = |t: i64, c: f64, v: f64| Bar {
            time: t * 1000,
            open: c,
            high: c,
            low: c,
            close: c,
            quote_volume: None,
            volume: v,
        };
        let meta = |now: i64| {
            serde_json::json!({ "regularMarketTime": now, "currentTradingPeriod": {
                "regular": { "start": 1794493800, "end": 1794517200 } } })
        };
        let base = || vec![bar(1794411000, 174.0, 5.0), bar(1794411900, 173.85, 9.0)];
        // Before the open: yesterday's 16:00 closing print is the last
        // bar's close.
        let mut b = base();
        b.push(bar(1794412800, 173.73, 0.0));
        fold_now_point(&mut b, &meta(1794412800), m15, false);
        assert_eq!(b.len(), 2);
        assert_eq!((b[1].close, b[1].low, b[1].volume), (173.73, 173.73, 9.0));
        // Days later (a session Yahoo's bars skip): dropped, for `OwnBar`.
        let mut b = base();
        b.push(bar(1794412800 + 4 * 86400, 180.0, 0.0));
        fold_now_point(&mut b, &meta(1794412800 + 4 * 86400), m15, false);
        assert_eq!(b, base());
        // In session, inside the forming bar: it moves that bar.
        let mut b = vec![bar(1794498300, 165.0, 5.0), bar(1794499200, 166.69, 9.0)];
        b.push(bar(1794499786, 166.95, 0.0));
        fold_now_point(&mut b, &meta(1794499786), m15, false);
        assert_eq!(b.len(), 2);
        assert_eq!((b[1].close, b[1].high), (166.95, 166.95));
        // In session, past the last bar (Yahoo leaves the forming bar
        // empty): it starts that bar, on the grid.
        let mut b = vec![bar(1794498300, 165.0, 5.0), bar(1794499200, 166.69, 9.0)];
        b.push(bar(1794500200, 167.1, 0.0));
        fold_now_point(&mut b, &meta(1794500200), m15, false);
        assert_eq!(b.len(), 3);
        assert_eq!(
            (b[2].time, b[2].open, b[2].close, b[2].volume),
            (1794500100 * 1000, 167.1, 167.1, 0.0)
        );
        // Two empty bars back: still on the grid.
        let mut b = vec![bar(1794498300, 165.0, 5.0), bar(1794499200, 166.69, 9.0)];
        b.push(bar(1794501100, 167.2, 0.0));
        fold_now_point(&mut b, &meta(1794501100), m15, false);
        assert_eq!(b[2].time, 1794501000 * 1000);
        // The first point of a session, the last bar yesterday's: dropped
        // (the session's grid isn't known from it; `OwnBar` covers it).
        let mut b = base();
        b.push(bar(1794493900, 170.0, 0.0));
        fold_now_point(&mut b, &meta(1794493900), m15, false);
        assert_eq!(b, base());
        // A real bar (volume, on the grid) is left alone.
        let mut b = base();
        b.push(bar(1794412800, 173.7, 3.0));
        fold_now_point(&mut b, &meta(1794412800), m15, false);
        assert_eq!(b.len(), 3);
    }

    /// Issue #15: in pre-market (EXT on) `regularMarketTime` is yesterday's
    /// close, so the point was kept as a bar of its own at every poll.
    /// AMZN, 18 Dec 2026 (seconds), as Yahoo sent it.
    #[test]
    fn the_now_point_in_extended_hours_isnt_a_bar_of_its_own() {
        let bar = |t: i64, c: f64| Bar {
            time: t * 1000,
            open: c,
            high: c,
            low: c,
            close: c,
            quote_volume: None,
            volume: 0.0,
        };
        let meta = serde_json::json!({ "regularMarketTime": 1797541201i64, "currentTradingPeriod": {
            "pre": { "start": 1797584400i64, "end": 1797604200i64 },
            "regular": { "start": 1797604200i64, "end": 1797627600i64 },
            "post": { "start": 1797627600i64, "end": 1797642000i64 } } });
        let m15 = 900_000;
        // Pre-market bars have no volume on Yahoo; past the last: a new bar
        // on the grid.
        let mut b = vec![bar(1797592500, 260.0), bar(1797593400, 259.96)];
        b.push(bar(1797594383, 259.93));
        fold_now_point(&mut b, &meta, m15, true);
        assert_eq!(
            b.iter().map(|x| x.time / 1000).collect::<Vec<_>>(),
            [1797592500, 1797593400, 1797594300]
        );
        // Inside the last bar: it moves that bar.
        let mut b = vec![bar(1797592500, 260.0), bar(1797593400, 259.96)];
        b.push(bar(1797593700, 259.5));
        fold_now_point(&mut b, &meta, m15, true);
        assert_eq!((b.len(), b[1].low, b[1].close), (2, 259.5, 259.5));
        // A real bar that didn't move (on the grid) stays.
        let mut b = vec![bar(1797592500, 260.0), bar(1797593400, 259.96), bar(1797594300, 259.96)];
        fold_now_point(&mut b, &meta, m15, true);
        assert_eq!(b.len(), 3);
        // Hourly bars start again at the open (9:30): a point just after
        // it starts the 9:30 bar, not the 9:00 pre-market one.
        let h1 = 3_600_000;
        let mut b = vec![bar(1797598800, 259.0), bar(1797602400, 259.5)];
        b.push(bar(1797604813, 261.0));
        fold_now_point(&mut b, &meta, h1, true);
        assert_eq!((b.len(), b[2].time / 1000, b[1].close), (3, 1797604200, 259.5));
        // After hours begin at 16:00: the 16:00 bar (after one at 15:30)
        // is on the grid.
        let mut b = vec![bar(1797622200, 259.0), bar(1797625800, 259.5), bar(1797627600, 259.5)];
        fold_now_point(&mut b, &meta, h1, true);
        assert_eq!(b.len(), 3);
        // Overnight, once there are bars of it: the point starts the next.
        let mut b = vec![bar(1797559200, 259.0), bar(1797562800, 259.5)];
        b.push(bar(1797566413, 260.0));
        fold_now_point(&mut b, &meta, h1, true);
        assert_eq!((b.len(), b[2].time / 1000), (3, 1797566400));
        // Without any, after hours' last point stays out of the way.
        let mut b = vec![bar(1797548400, 259.0), bar(1797552000, 259.5)];
        b.push(bar(1797566413, 260.0));
        fold_now_point(&mut b, &meta, h1, true);
        assert_eq!((b.len(), b[1].close), (2, 259.5));
    }

    #[test]
    fn missing_splits_are_adjusted_and_adjusted_ones_left_alone() {
        let day = 86_400_000;
        let mk = |closes: &[f64]| -> Vec<Bar> {
            closes
                .iter()
                .enumerate()
                .map(|(i, c)| Bar {
                    time: i as i64 * day,
                    open: *c,
                    high: *c,
                    low: *c,
                    close: *c,
                    quote_volume: None,
                    volume: 100.0,
                })
                .collect()
        };
        let utc = jiff::tz::TimeZone::UTC;
        // Raw prices: 2-for-1 on day 2.
        let raw = mk(&[200.0, 202.0, 101.0, 100.0]);
        let adj = split_adjust(&raw, &[(2 * day, 2.0)], &utc).expect("adjusted");
        assert_eq!(
            adj.iter().map(|b| b.close).collect::<Vec<_>>(),
            vec![100.0, 101.0, 101.0, 100.0]
        );
        assert_eq!(adj[0].volume, 200.0);
        assert_eq!(adj[3].volume, 100.0);
        // Already adjusted: nothing to do.
        assert!(split_adjust(&adj, &[(2 * day, 2.0)], &utc).is_none());
        // Yahoo lists a split plus a bonus as the split alone: a clean gap
        // on the date is taken instead (Bajaj Finance's hourly bars).
        let both = split_adjust(&mk(&[4665.5, 931.5]), &[(day, 2.0)], &utc).expect("adjusted");
        assert!((both[0].close - 933.1).abs() < 1e-9);
        // An ordinary or untidy move on the date is left alone.
        assert!(split_adjust(&mk(&[100.0, 97.0]), &[(day, 2.0)], &utc).is_none());
        assert!(split_adjust(&mk(&[100.0, 70.0]), &[(day, 2.0)], &utc).is_none());
        // Reverse split 1-for-5.
        let rev = split_adjust(&mk(&[2.0, 2.1, 10.4]), &[(2 * day, 0.2)], &utc).expect("adjusted");
        assert!((rev[0].close - 10.0).abs() < 1e-9);
    }

    #[test]
    fn a_split_adjusted_only_part_of_the_way_back_is_finished() {
        // TRENT on Yahoo: a 3:2 bonus on 4 Jun 2026, prices divided by 1.5
        // from 1 Jan 2026 only, so 31 Dec 2025's 4279 drops to 2852.67.
        let day = 86_400_000;
        let mk = |bars: &[(f64, f64)]| -> Vec<Bar> {
            bars.iter()
                .enumerate()
                .map(|(i, &(open, close))| Bar {
                    time: i as i64 * day,
                    open,
                    high: open.max(close),
                    low: open.min(close),
                    close,
                    quote_volume: None,
                    volume: 100.0,
                })
                .collect()
        };
        let utc = jiff::tz::TimeZone::UTC;
        let yahoo = mk(&[
            (4225.0, 4279.0),
            (2852.667, 2864.933),
            (2866.667, 2939.733),
            (2950.0, 2960.0),
            (2961.0, 2970.0), // the bonus date: no gap, already adjusted
            (2972.0, 2980.0),
        ]);
        let adj = split_adjust(&yahoo, &[(4 * day, 1.5)], &utc).expect("adjusted");
        assert!((adj[0].close - 4279.0 / 1.5).abs() < 1e-9);
        assert_eq!(adj[0].volume, 150.0);
        assert_eq!(adj[1].close, 2864.933);
        // Done once, there's nothing left to do.
        assert!(split_adjust(&adj, &[(4 * day, 1.5)], &utc).is_none());
        // Correctly adjusted prices, or a fall that isn't the ratio, stay.
        let calm = mk(&[(100.0, 100.0), (99.0, 101.0), (101.0, 100.0), (100.0, 102.0)]);
        assert!(split_adjust(&calm, &[(3 * day, 1.5)], &utc).is_none());
        let crash = mk(&[(100.0, 100.0), (60.0, 61.0), (61.0, 62.0), (62.0, 62.0)]);
        assert!(split_adjust(&crash, &[(3 * day, 1.5)], &utc).is_none());
        // Small ratios are never looked for, and nor are gaps over a year old.
        let small = mk(&[(120.0, 120.0), (100.0, 100.0), (100.0, 100.0)]);
        assert!(split_adjust(&small, &[(2 * day, 1.2)], &utc).is_none());
        assert!(split_adjust(&yahoo, &[(400 * day, 1.5)], &utc).is_none());
    }

    #[test]
    fn correct_prices_are_never_changed_by_the_partial_fix() {
        let day = 86_400_000;
        let mk = |closes: &[f64]| -> Vec<Bar> {
            closes
                .iter()
                .enumerate()
                .map(|(i, c)| Bar {
                    time: i as i64 * day,
                    open: *c,
                    high: *c,
                    low: *c,
                    close: *c,
                    quote_volume: None,
                    volume: 100.0,
                })
                .collect()
        };
        let utc = jiff::tz::TimeZone::UTC;
        let closes = |b: &[Bar]| b.iter().map(|b| b.close).collect::<Vec<_>>();
        // Fully adjusted, with a real 3:2-sized crash after the bonus date:
        // only gaps before the date are ever looked at.
        let after = mk(&[100.0, 101.0, 102.0, 68.0, 68.0]);
        assert!(split_adjust(&after, &[(2 * day, 1.5)], &utc).is_none());
        // A real crash near the ratio but not on it (a demerger, ×1.65).
        let demerger = mk(&[165.0, 100.0, 100.0, 101.0]);
        assert!(split_adjust(&demerger, &[(3 * day, 1.5)], &utc).is_none());
        // Raw prices with the gap on the date: that gap is the split, and a
        // ratio-sized fall earlier stays a fall.
        let raw = mk(&[150.0, 100.0, 100.0, 66.6667, 66.0]);
        let adj = split_adjust(&raw, &[(3 * day, 1.5)], &utc).expect("adjusted");
        let want = [100.0, 100.0 / 1.5, 100.0 / 1.5];
        assert!(adj[..3].iter().zip(want).all(|(b, w)| (b.close - w).abs() < 1e-9));
        assert_eq!(closes(&adj[3..]), vec![66.6667, 66.0]);
        // Two splits, both already adjusted: nothing.
        let calm = mk(&[50.0, 51.0, 50.5, 52.0, 51.0, 51.5]);
        assert!(split_adjust(&calm, &[(day, 2.0), (4 * day, 1.5)], &utc).is_none());
        // A bad day at double the price inside the year before a 2:1
        // split (M&M and TCS on Yahoo, 28 Jul 2005): not an adjustment.
        let spike = mk(&[81.8, 81.8, 164.7, 81.8, 85.2, 85.8]);
        assert!(split_adjust(&spike, &[(5 * day, 2.0)], &utc).is_none());
        // And one at half the price (VEDL, 13 Oct 2004).
        let dip = mk(&[18.2, 18.2, 9.1, 18.2, 17.3, 17.6]);
        assert!(split_adjust(&dip, &[(5 * day, 2.0)], &utc).is_none());
        // A bad day just before the split date, the jump back on it (L&T,
        // 27 Sep 2006, a day before its 2:1 split's listed date).
        let eve = mk(&[295.4, 290.1, 291.0, 143.9, 299.3, 282.8]);
        assert!(split_adjust(&eve, &[(4 * day, 2.0)], &utc).is_none());
        // A reverse split adjusted correctly, with a rise of its ratio
        // over a year before: left alone.
        let mut old = mk(&[10.0, 50.0]);
        old.extend(mk(&[50.0; 3]).into_iter().map(|b| Bar {
            time: b.time + 500 * day,
            ..b
        }));
        assert!(split_adjust(&old, &[(501 * day, 0.2)], &utc).is_none());
    }

    #[test]
    fn dividends_splits_and_adjustment() {
        let v = serde_json::json!({"chart":{"result":[{"meta":{"exchangeTimezoneName":"America/New_York"},
            "events":{"dividends":{"1":{"amount":0.25,"date":1704292200}},
                      "splits":{"2":{"date":1598880600,"numerator":4,"denominator":1,"splitRatio":"4:1"}}}}]}});
        let c = parse_events(&v);
        // 2024-01-03 14:30 UTC → dated 2024-01-03 00:00 UTC.
        assert_eq!(c.dividends, vec![(1_704_240_000_000, 0.25)]);
        assert_eq!(c.splits[0].1, 4.0);
        let day = 86_400_000;
        let bars: Vec<Bar> = (0..4)
            .map(|i| Bar {
                time: 1_704_067_200_000 + i * day,
                open: 10.0,
                high: 10.0,
                low: 10.0,
                close: 10.0,
                quote_volume: None,
                volume: 1.0,
            })
            .collect();
        // Ex-date 2024-01-03 (index 2): bars 0 and 1 scale by 1 − 0.25/10.
        let adj = dividend_adjust(&bars, &c.dividends, &jiff::tz::TimeZone::UTC);
        assert_eq!((adj[0].close, adj[1].close, adj[2].close), (9.75, 9.75, 10.0));
        assert_eq!(adj[0].volume, 1.0);
        // A daily bar's stamp is its date, not a moment, west of Greenwich
        // too: the ex-date's own bar isn't scaled.
        let ny = jiff::tz::TimeZone::get("America/New_York").unwrap();
        assert_eq!(dividend_adjust(&bars, &c.dividends, &ny), adj);
        // An hourly one is a moment: 19:00 the evening before.
        let hours: Vec<Bar> = (0..60)
            .map(|i| Bar {
                time: 1_704_067_200_000 + i * 3_600_000,
                ..bars[0]
            })
            .collect();
        let adj = dividend_adjust(&hours, &c.dividends, &ny);
        assert_eq!((adj[48].close, adj[52].close, adj[53].close), (9.75, 9.75, 10.0));
    }

    /// Bars longer than a day, with dividends inside them: what
    /// `resample` makes of adjusted days, also while the newest forms.
    #[test]
    fn a_dividend_inside_a_week_moves_the_days_before_it() {
        use crate::resample::resample;
        let day = 86_400_000;
        let utc = jiff::tz::TimeZone::UTC;
        let sym = Symbol::bare("NYSE:KO");
        // Weekdays from Monday 5 January 1970; Monday the 12th is a holiday.
        let days: Vec<Bar> = (4..200i64)
            .filter(|d| (d + 3) % 7 < 5 && *d != 11)
            .map(|d| {
                let c = 100.0 + (d * 7 % 13) as f64;
                Bar {
                    time: d * day,
                    open: c - 1.0,
                    high: c + (d % 5) as f64,
                    low: c - 2.0 - (d % 3) as f64,
                    close: c,
                    quote_volume: None,
                    volume: d as f64,
                }
            })
            .collect();
        // On the first day after that holiday, a Wednesday, a Monday, two in
        // one month, and one in the newest week (Thursday 16 July).
        let divs: Vec<(i64, f64)> = [12, 48, 95, 127, 141, 196].map(|d| (d * day, 2.5)).to_vec();
        let close = |a: &[Bar], b: &[Bar]| {
            assert_eq!(a.len(), b.len());
            for (a, b) in a.iter().zip(b) {
                let near = |x: f64, y: f64| (x - y).abs() < 1e-9;
                assert!(
                    a.time == b.time
                        && near(a.open, b.open)
                        && near(a.high, b.high)
                        && near(a.low, b.low)
                        && near(a.close, b.close)
                        && a.volume == b.volume,
                    "{a:?} {b:?}"
                );
            }
        };
        for tf in ["2D", "1W", "2W", "1M", "3M"] {
            let tf = Timeframe::parse(tf).unwrap();
            let make = |d: &[Bar]| crate::resample::resample_on(d, tf, &utc, crate::hub::day_starts(&sym));
            let bars = make(&days);
            let want = make(&dividend_adjust(&days, &divs, &utc));
            let get = |bars: &[Bar], days: &[Bar]| dividend_adjust_by_days(&sym, bars, tf, days, &divs, &[]);
            close(&get(&bars, &days), &want);
            // The newest alone, as each tick brings it.
            close(&get(&bars[bars.len() - 1..], &days), &want[want.len() - 1..]);
            // A replay's end: nothing after it counts.
            let k = bars.len() / 2;
            let till = days.partition_point(|d| d.time < bars[k].time);
            let past = make(&dividend_adjust(&days[..till], &divs, &utc));
            close(&get(&bars[..k], &days), &past);
            // No days, or none that go with them: scaled whole, as ever.
            close(&get(&bars, &[]), &dividend_adjust(&bars, &divs, &utc));
        }
        // The week moved on since its days came: up to a new high, and down.
        let week = Timeframe::parse("1W").unwrap();
        let bars = resample(&days, week, &utc);
        let now = bars[bars.len() - 1];
        for price in [150.0, 50.0] {
            let b = Bar {
                close: price,
                high: now.high.max(price),
                low: now.low.min(price),
                ..now
            };
            let a = dividend_adjust_by_days(&sym, &[b], week, &days, &divs, &[])[0];
            assert_eq!(a.close, price);
            assert!(a.high == price || a.low == price, "{a:?}");
            assert!(a.open < now.open);
        }
    }

    /// With EXT, four hours hold their own half hours, and hourly bars only
    /// from before there are any, none twice.
    #[test]
    fn long_extended_bars_take_over_from_hours() {
        let min = 60_000;
        // Tuesday 2 June 2026, 4:00 in New York.
        let four = 1_780_387_200_000i64;
        let bar = |time, volume| Bar {
            time,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            quote_volume: None,
            volume,
        };
        // 4:00 to 9:00, then from 9:30, then from 16:00, as Yahoo has them.
        let day = |from: i64| -> Vec<Bar> {
            let at = (0..6)
                .map(|i| i * 60)
                .chain((0..7).map(|i| 330 + i * 60))
                .chain((12..16).map(|i| i * 60));
            at.map(|m| bar(from + m * min, 1.0)).collect()
        };
        let next = four + 24 * 60 * min;
        let hours: Vec<Bar> = day(four).into_iter().chain(day(next)).collect();
        assert_eq!(hours_until(&hours, i64::MIN, next), day(four));
        // The bar before the open is over at 9:30.
        assert_eq!(hours_until(&hours, four, four + 330 * min).len(), 6);
        assert_eq!(hours_until(&hours, four, four + 320 * min).len(), 5);
        let halves = (0..32).map(|i| bar(next + i * 30 * min, 0.5));
        let mut all = hours_until(&hours, i64::MIN, next);
        all.extend(halves);
        let ny = jiff::tz::TimeZone::get("America/New_York").unwrap();
        let made = crate::resample::resample_on(&all, Timeframe::parse("4h").unwrap(), &ny, crate::resample::Day::Us);
        let h = |b: &Bar| ((b.time - four) / 3_600_000, b.volume);
        let got: Vec<_> = made.iter().map(h).collect();
        assert_eq!(got[4..], [(24, 4.0), (28, 4.0), (32, 4.0), (36, 4.0)]);
        assert_eq!(got[..4].iter().map(|x| x.0).collect::<Vec<_>>(), [0, 4, 8, 12]);
    }

    /// Issue #169: away for months, the hours that fill the gap overlap the
    /// cached half hours, so a split since then is seen; put over them they
    /// neither leave a hole nor count a trade twice.
    #[test]
    fn hours_after_a_long_time_away_show_a_split() {
        const HALF: i64 = 1_800_000;
        let four = 1_780_387_200_000i64;
        let bar = |time, price: f64, volume| Bar {
            time,
            open: price,
            high: price,
            low: price,
            close: price,
            quote_volume: None,
            volume,
        };
        // 4:00 to 9:00 on the hour, the last of them half an hour, then 9:30.
        let hours = |price: f64| -> Vec<Bar> {
            let at = (0..6).map(|i| i * 2).chain((0..4).map(|i| 11 + i * 2));
            at.map(|h| bar(four + h * HALF, price, 2.0)).collect()
        };
        let cached: Vec<Bar> = (0..3).map(|i| bar(four + i * HALF, 100.0, 1.0)).collect();
        let same = first_halved(&hours(100.0));
        assert!(!crate::hub::history_changed(&cached, &same));
        assert!(
            crate::hub::history_changed(&cached, &first_halved(&hours(50.0))),
            "a 2:1 split"
        );
        let mut all: std::collections::BTreeMap<i64, Bar> = cached.iter().map(|b| (b.time, *b)).collect();
        all.extend(same.iter().map(|b| (b.time, *b)));
        assert_eq!(all.values().map(|b| b.volume).sum::<f64>(), 20.0);
        // (The half hour before the open isn't split.)
        let mut short = hours(100.0);
        short.drain(..4);
        let times: Vec<i64> = first_halved(&short).iter().map(|b| (b.time - four) / HALF).collect();
        assert_eq!(times, [8, 9, 10, 11, 12, 13, 14, 15, 17]);
        // The hours failing leaves the half hours.
        assert_eq!(after_hours(Err(Error::Offline), cached.clone()), cached);
        assert_eq!(after_hours(Ok(hours(1.0)), cached.clone()).len(), 13);
        // What's before their reach isn't asked for.
        let sym = opentern_core::Symbol::bare("NASDAQ:AAPL");
        let old = provider::now_ms() - HOURS_BACK;
        let half = Timeframe::new(30, opentern_core::Unit::Minute);
        assert!(Yahoo::extended_long().before(&sym, half, old, 10).unwrap().is_empty());
    }

    #[test]
    fn maps_ids_both_ways() {
        assert_eq!(ticker("NASDAQ:AAPL"), "AAPL");
        assert_eq!(ticker("NSE:RELIANCE"), "RELIANCE.NS");
        assert_eq!(ticker("NSE:NIFTY"), "^NSEI");
        assert_eq!(ticker("COMEX:GC1!"), "GC=F");
        assert_eq!(ticker("ICEEUR:BRN1!"), "BZ=F");
        assert_eq!(id_for("CMX", "GC=F"), "COMEX:GC1!");
        assert_eq!(ticker("CBOT:ZQ1!"), "ZQ=F");
        assert_eq!(id_for("CBT", "ZQ=F"), "CBOT:ZQ1!");
        // The E-minis (Yahoo tags them CME and CBT, as its search does).
        assert_eq!(ticker("CME_MINI:ES1!"), "ES=F");
        assert_eq!(ticker("CBOT_MINI:YM1!"), "YM=F");
        assert_eq!(id_for("CME", "NQ=F"), "CME_MINI:NQ1!");
        assert_eq!(id_for("CBT", "YM=F"), "CBOT_MINI:YM1!");
        assert_eq!(id_for("CME", "RTY=F"), "CME_MINI:RTY1!");
        assert_eq!(ticker("FX:EURUSD"), "EURUSD=X");
        assert_eq!(id_for("NSI", "RELIANCE.NS"), "NSE:RELIANCE");
        assert_eq!(id_for("NSI", "^NSEI"), "NSE:NIFTY");
        assert_eq!(id_for("NMS", "AAPL"), "NASDAQ:AAPL");
        assert_eq!(id_for("CCY", "EURUSD=X"), "FX:EURUSD");
        assert_eq!(id_for("FGI", "X"), "YAHOO:X");
        // B3: TICKER.SA, and the Ibovespa as ^BVSP.
        assert_eq!(ticker("BMFBOVESPA:PETR4"), "PETR4.SA");
        assert_eq!(ticker("BMFBOVESPA:IBOV"), "^BVSP");
        assert_eq!(id_for("SAO", "ITSA4.SA"), "BMFBOVESPA:ITSA4");
        assert_eq!(id_for("SAO", "^BVSP"), "BMFBOVESPA:IBOV");
        assert_eq!(ticker("YAHOO:^GSPC"), "^GSPC");
        assert_eq!(ticker("TVC:NI225"), "^N225");
        assert_eq!(ticker("TVC:US10Y"), "^TNX");
        assert_eq!(id_for("OSA", "^N225"), "TVC:NI225");
        assert_eq!(urlencode("^GSPC"), "%5EGSPC");
    }

    /// INDIASHLTR on 24 Dec 2026: Yahoo's daily bars had no numbers for the
    /// 23rd, so the day's change read -3.7% for -1.2%. Its hours had them.
    #[test]
    fn an_empty_day_is_put_together_from_its_hours() {
        use serde_json::json;
        let tz = jiff::tz::TimeZone::get("Asia/Kolkata").unwrap();
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let at = |d: u32| ms(&format!("2026-12-{d}T03:45:00Z"));
        let v = |last: serde_json::Value| {
            json!({"chart":{"result":[{
                "meta": {"exchangeTimezoneName": "Asia/Kolkata"},
                "timestamp": [at(22) / 1000, at(23) / 1000, at(24) / 1000],
                "indicators": {"quote": [{"close": [584.8, null, last]}]},
            }]}})
        };
        let now = ms("2026-12-24T05:00:00Z");
        let day = ms("2026-12-23T00:00:00Z");
        assert_eq!(empty_days(&v(json!(562.75)), &tz, now, None), [day]);
        assert_eq!(
            empty_days(&v(json!(null)), &tz, now, None),
            [day],
            "today isn't missing"
        );
        assert!(
            empty_days(&v(json!(1.0)), &tz, now + 20 * DAY_MS, None).is_empty(),
            "long ago"
        );
        let bar = |t: i64, o: f64, h: f64, l: f64, c: f64| Bar {
            time: t,
            open: o,
            high: h,
            low: l,
            close: c,
            quote_volume: None,
            volume: 10.0,
        };
        let hours = [
            bar(at(22), 592.65, 592.65, 582.05, 584.8),
            bar(at(23), 580.95, 588.0, 580.95, 587.15),
            bar(at(23) + 3_600_000, 587.15, 589.55, 569.2, 570.0),
            bar(at(24), 570.0, 575.45, 567.2, 567.5),
        ];
        let b = day_of(&hours, day, &tz, None).unwrap();
        assert_eq!(
            (b.time, b.open, b.high, b.low, b.close, b.volume),
            (day, 580.95, 589.55, 569.2, 570.0, 20.0)
        );
        assert!(day_of(&hours, day + 5 * DAY_MS, &tz, None).is_none());
    }

    /// Issue #186: ES as Yahoo sent it on 31 Dec 2026 from midnight New
    /// York: no open, high or low for the new day, and its hours had them.
    #[test]
    fn a_day_without_an_open_high_or_low_gets_its_hours() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let es = Symbol::bare("CME_MINI:ES1!");
        let (evening, prices) = (evening_market(&es), Prices::of(&es.id));
        let ny = jiff::tz::TimeZone::get("America/New_York").unwrap();
        let secs = |all: &[&str]| all.iter().map(|t| ms(t) / 1000).collect::<Vec<_>>();
        let reply = |times: Vec<i64>, rows: &[[f64; 5]]| {
            let col = |k: usize| rows.iter().map(|r| r[k]).collect::<Vec<_>>();
            serde_json::json!({"chart":{"result":[{
                "meta":{"exchangeTimezoneName":"America/New_York","regularMarketPrice":7377.5,
                        "regularMarketTime":ms("2026-12-31T05:04:29Z") / 1000},
                "timestamp":times,
                "indicators":{"quote":[{"open":col(0),"high":col(1),"low":col(2),"close":col(3),"volume":col(4)}]}}],
                "error":null}})
        };
        let days = reply(
            secs(&["2026-12-29T05:00:00Z", "2026-12-30T05:00:00Z", "2026-12-31T05:00:00Z"]),
            &[
                [7483.0, 7488.0, 7438.0, 7455.0, 878963.0],
                [7450.0, 7472.0, 7359.0, 7391.5, 878963.0],
                [0.0, 0.0, 0.0, 7377.5, 0.0],
            ],
        );
        let (bars, meta) = parse_rows(&days, true, evening).unwrap();
        let today = ms("2026-12-31T00:00:00Z");
        let now = ms("2026-12-31T06:00:00Z");
        assert_eq!(broken_days(&bars, prices, now), [today]);
        assert!(broken_days(&bars, prices, now + 20 * DAY_MS).is_empty(), "long ago");

        let hours = reply(
            secs(&[
                "2026-12-30T21:00:00Z",
                "2026-12-30T23:00:00Z",
                "2026-12-31T00:00:00Z",
                "2026-12-31T02:00:00Z",
                "2026-12-31T04:00:00Z",
                "2026-12-31T05:04:29Z",
            ]),
            &[
                [7386.0, 7390.5, 7383.25, 7386.0, 36591.0],
                [7387.75, 7391.0, 7381.25, 7385.25, 0.0],
                [7384.75, 7387.0, 7382.5, 7384.0, 2997.0],
                [7382.5, 7393.5, 7380.5, 7391.25, 6849.0],
                [7380.0, 7382.0, 7374.5, 7377.0, 7118.0],
                [7377.5, 7377.5, 7377.5, 7377.5, 0.0],
            ],
        );
        let hours = parse_chart(&hours, false).unwrap().0;
        let day = day_of(&hours, today, &ny, evening).unwrap();
        // From the evening's open (18:00 New York), not the afternoon before.
        let b = rebuilt(bars[2], prices, &day);
        assert_eq!(
            (b.time, b.open, b.high, b.low, b.close, b.volume),
            (today, 7387.75, 7393.5, 7374.5, 7377.5, 16964.0)
        );
        // The price has moved on since the hours came.
        let moved = Bar {
            close: 7370.0,
            ..bars[2]
        };
        let b = rebuilt(moved, prices, &day);
        assert_eq!((b.high, b.low, b.close), (7393.5, 7370.0, 7370.0));
        // The change is against the 30th either way.
        assert_eq!(quote_from(&bars, &meta, false, evening).unwrap(), (7377.5, 7391.5));
        // Yahoo's own, once it comes, is left as it is.
        let own = Bar {
            open: 7387.0,
            high: 7401.0,
            low: 7370.0,
            volume: 1000.0,
            ..bars[2]
        };
        assert!(broken_days(&[bars[1], own], prices, now).is_empty());
    }

    /// The same through `fill_days`, with the hours in already, and with none
    /// to be had: then it's flat at the close, not a made-up range.
    #[test]
    fn a_day_in_part_is_filled_or_flat() {
        let sym = Symbol::bare("YAHOO:TEST186");
        let today = provider::now_ms().div_euclid(DAY_MS) * DAY_MS;
        let bar = |time: i64, o: f64, h: f64, l: f64, c: f64| Bar {
            time,
            open: o,
            high: h,
            low: l,
            close: c,
            quote_volume: None,
            volume: 0.0,
        };
        let sent = [
            bar(today - DAY_MS, 100.0, 104.0, 99.0, 103.0),
            bar(today, 0.0, 0.0, 0.0, 102.0),
        ];
        let v = serde_json::json!({"chart":{"result":[{}]}});
        let meta = serde_json::json!({"exchangeTimezoneName":"UTC"});
        let fill = |hours: Option<Bar>, close: f64| {
            if let Some(h) = hours {
                let had = (Some(h), std::time::Instant::now());
                filled().lock().unwrap().insert(("TEST186".into(), today), had);
            }
            let mut bars = sent.to_vec();
            bars[1].close = close;
            Yahoo::default().fill_days(&sym, &v, &meta, &mut bars);
            Prices::of(&sym.id).mend_all(&mut bars);
            assert_eq!(bars[0], sent[0]);
            (bars[1].open, bars[1].high, bars[1].low, bars[1].close)
        };
        assert_eq!(
            fill(Some(bar(today, 103.5, 105.0, 101.0, 102.0)), 102.0),
            (103.5, 105.0, 101.0, 102.0)
        );
        // Between two looks at the hours, the prices polled count.
        assert_eq!(fill(None, 100.5), (103.5, 105.0, 100.5, 100.5));
        assert_eq!(fill(None, 102.0), (103.5, 105.0, 100.5, 102.0));
        filled()
            .lock()
            .unwrap()
            .insert(("TEST186".into(), today), (None, std::time::Instant::now()));
        assert_eq!(fill(None, 102.0), (102.0, 102.0, 102.0, 102.0));
    }

    #[test]
    fn parses_chart_skipping_nulls_and_dating_daily_bars() {
        // Two daily bars stamped 09:30 New York; the middle one is a gap.
        let v: serde_json::Value = serde_json::from_str(
            r#"{"chart":{"result":[{"meta":{"exchangeTimezoneName":"America/New_York","regularMarketPrice":3.0,"chartPreviousClose":2.0},
            "timestamp":[1704810600,1704897000,1704983400],
            "indicators":{"quote":[{"open":[1.0,null,2.0],"high":[1.5,null,2.5],"low":[0.5,null,1.5],"close":[1.2,null,2.2],"volume":[100,null,200]}]}}],"error":null}}"#,
        )
        .unwrap();
        let (bars, meta) = parse_chart(&v, true).unwrap();
        assert_eq!(bars.len(), 2);
        // 2024-01-09 00:00 UTC
        assert_eq!(bars[0].time, 1_704_758_400_000);
        assert_eq!(bars[1].close, 2.2);
        assert_eq!(meta["regularMarketPrice"].as_f64(), Some(3.0));
        // The previous close is the bar before the latest, not chartPreviousClose.
        assert_eq!(quote_from(&bars, &meta, false, None).unwrap(), (3.0, 1.2));
        // Trading on a day Yahoo has no bar for yet (a Muhurat session): the
        // latest bar is the previous close.
        let mut live = meta.clone();
        live["regularMarketTime"] = serde_json::json!(1_705_100_000); // 12 Jan, no bar yet
        assert_eq!(quote_from(&bars, &live, false, None).unwrap(), (3.0, 2.2));
        // Indian stocks: Yahoo's day change, which counts a skipped session.
        live["fulldayChange"] = serde_json::json!(0.5);
        assert_eq!(quote_from(&bars, &live, true, None).unwrap(), (3.0, 2.5));
        let none: serde_json::Value =
            serde_json::from_str(r#"{"chart":{"result":null,"error":{"description":"No data found"}}}"#).unwrap();
        assert!(parse_chart(&none, true).is_err());
    }

    /// Issue #179: from 18:00 New York Yahoo stamps a future's new day with
    /// the latest price's time. It's the next date's, Sunday's is Monday's,
    /// and the day before's close is what the change counts from.
    #[test]
    fn a_futures_evening_is_the_next_days() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let es = Symbol::bare("CME_MINI:ES1!");
        let evening = evening_market(&es);
        assert!(evening.is_some() && evening_market(&Symbol::bare("FX:EURUSD")).is_none());
        // Thursday 24, Monday 28 (00:00 New York), and the running row.
        let reply = |rows: &[(&str, f64)], now: &str| {
            let c: Vec<f64> = rows.iter().map(|r| r.1).collect();
            let v = serde_json::json!({"chart":{"result":[{
                "meta":{"exchangeTimezoneName":"America/New_York","regularMarketPrice":c.last(),
                        "regularMarketTime":ms(now) / 1000},
                "timestamp":rows.iter().map(|r| ms(r.0) / 1000).collect::<Vec<_>>(),
                "indicators":{"quote":[{"open":c,"high":c,"low":c,"close":c,"volume":c}]}}],"error":null}});
            let (bars, meta) = parse_rows(&v, true, evening).unwrap();
            let days: Vec<_> = bars
                .iter()
                .map(|b| opentern_core::bartime::date_of(b.time / DAY_MS).day())
                .collect();
            (days, quote_from(&bars, &meta, false, evening).unwrap())
        };
        let (thu, mon) = (("2026-12-24T05:00:00Z", 24.0), ("2026-12-28T05:00:00Z", 28.0));
        let at = "2026-12-29T00:46:00Z";
        assert_eq!(reply(&[thu, mon, (at, 29.0)], at), (vec![24, 28, 29], (29.0, 28.0)));
        let sunday = "2026-12-27T23:46:00Z";
        assert_eq!(reply(&[thu, (sunday, 28.0)], sunday), (vec![24, 28], (28.0, 24.0)));
        // By day, and in the break, today's is today's.
        let noon = "2026-12-28T17:00:00Z";
        assert_eq!(reply(&[thu, mon], noon), (vec![24, 28], (28.0, 24.0)));
        let shut = "2026-12-28T22:00:00Z";
        assert_eq!(reply(&[thu, mon, (shut, 28.0)], shut), (vec![24, 28], (28.0, 24.0)));
        // A "Sunday" between days is none, nor asked for by the hour.
        let row = ("2026-12-27T05:00:00Z", 27.0);
        assert_eq!(reply(&[thu, row, mon], noon).0, vec![24, 28]);
        let v = serde_json::json!({"chart":{"result":[{
            "timestamp":[ms(thu.0) / 1000, ms(row.0) / 1000, ms(mon.0) / 1000],
            "indicators":{"quote":[{"close":[1.0, null, 1.0]}]}}]}});
        let ny = jiff::tz::TimeZone::get("America/New_York").unwrap();
        assert!(empty_days(&v, &ny, ms(noon), evening).is_empty());
        assert_eq!(empty_days(&v, &ny, ms(noon), None).len(), 1);
    }

    /// Whenever a market that opens in the evening trades, a price is on the
    /// daily bar the calendar has it on, never on a weekend.
    #[test]
    fn evening_markets_date_their_days_as_the_calendar_does() {
        use opentern_core::calendar::{State, bar_day, state};
        let ny = jiff::tz::TimeZone::get("America/New_York").unwrap();
        let from = "2026-12-14T00:00:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond();
        for id in [
            "CME_MINI:ES1!",
            "COMEX:GC1!",
            "NYMEX:CL1!",
            "CBOT:ZC1!",
            "CME:LE1!",
            "ICEUS:KC1!",
            "ICEUS:SB1!",
            "ICEUS:CC1!",
            "ICEUS:CT1!",
            "ICEUS:OJ1!",
        ] {
            let m = evening_market(&Symbol::bare(id)).expect(id);
            for t in (0..28 * 48).map(|k| from + k * 1_800_000) {
                if state(m, t) == State::Open {
                    let day = row_day(t, &ny, Some(m));
                    assert_eq!(day, bar_day(m, 0, t), "{id} at {t}");
                    assert!(!matches!(weekday(day), 0 | 6), "{id} at {t}");
                }
            }
        }
    }

    /// A live chart's first poll has the newest bar in it, on every interval,
    /// also when its prices are late (issue #179: the price stood still).
    #[test]
    fn polls_reach_the_newest_bar() {
        let now = 1_798_505_805_000;
        for late in [0, 10 * 60_000, 15 * 60_000] {
            for tf in ["1m", "2m", "5m", "15m", "30m", "1h"] {
                let tf = Timeframe::parse(tf).unwrap();
                let ms = tf.millis().unwrap();
                let newest = (now - late) / ms * ms;
                let from = stream_from(late, tf, now);
                assert!(
                    (newest - ms..=newest).contains(&(from.div_euclid(ms) * ms + ms)),
                    "{late} {}",
                    tf.label()
                );
            }
        }
    }

    /// Yahoo's days for a pair close at about their open (issue #118): each
    /// closes where the next opens, the latest at the latest price, and the
    /// quote's previous close follows.
    #[test]
    fn a_pairs_days_close_where_the_next_opens() {
        // London days 10, 11 and 12 Dec 2025 (00:00 London = 00:00 UTC).
        let v: serde_json::Value = serde_json::from_str(
            r#"{"chart":{"result":[{"meta":{"exchangeTimezoneName":"Europe/London","regularMarketPrice":1.0750,"regularMarketTime":1765562400},
            "timestamp":[1765324800,1765411200,1765497600],
            "indicators":{"quote":[{"open":[1.0890,1.0767,1.0791],"high":[1.0891,1.0848,1.0799],"low":[1.0782,1.0765,1.0740],"close":[1.0892,1.0762,1.0790],"volume":[0,0,0]}]}}],"error":null}}"#,
        )
        .unwrap();
        let (mut bars, meta) = parse_chart(&v, true).unwrap();
        fix_forex_days(&mut bars, &meta);
        let ohlc: Vec<_> = bars.iter().map(|b| (b.open, b.high, b.low, b.close)).collect();
        assert_eq!(
            ohlc,
            vec![
                (1.0890, 1.0891, 1.0767, 1.0767),
                (1.0767, 1.0848, 1.0765, 1.0791),
                (1.0791, 1.0799, 1.0740, 1.0750),
            ]
        );
        assert_eq!(quote_from(&bars, &meta, false, None).unwrap(), (1.0750, 1.0791));
        // A latest price from another day leaves the last close alone.
        let (mut bars, mut meta) = parse_chart(&v, true).unwrap();
        meta["regularMarketTime"] = serde_json::json!(1_765_670_400); // 14 Dec 2025
        fix_forex_days(&mut bars, &meta);
        assert_eq!(bars[2].close, 1.0790);
    }

    /// Yahoo's weekend point isn't a day: Saturday's closes Friday, and
    /// Sunday evening's is Monday's.
    #[test]
    fn a_currency_pair_has_no_weekend_days() {
        let reply = |day: i64| {
            let t = 1_797_552_000 + day * 86_400; // day 0 is Friday, 18 Dec 2026
            let v = serde_json::json!({"chart":{"result":[{
                "meta":{"exchangeTimezoneName":"Europe/London","instrumentType":"CURRENCY",
                        "regularMarketPrice":1.0669,"regularMarketTime":t + 80_000},
                "timestamp":[1_797_465_600, 1_797_552_000, t + 80_000],
                "indicators":{"quote":[{"open":[1.0672,1.0733,1.0669],"high":[1.0722,1.0747,1.0669],
                    "low":[1.0668,1.0670,1.0669],"close":[1.0671,1.0730,1.0669],"volume":[0,0,0]}]}}],"error":null}});
            let (mut bars, meta) = parse_chart(&v, true).unwrap();
            fix_forex_days(&mut bars, &meta);
            (
                bars.iter().map(|b| b.time / DAY_MS - 20_805).collect::<Vec<_>>(),
                bars[1].close,
                quote_from(&bars, &meta, false, None).unwrap(),
            )
        };
        assert_eq!(reply(1), (vec![-1, 0], 1.0669, (1.0669, 1.0733)));
        assert_eq!(reply(2), (vec![-1, 0, 3], 1.0669, (1.0669, 1.0669)));
    }

    fn sbin() -> Symbol {
        Symbol {
            id: "NSE:SBIN".into(),
            description: "State Bank of India".into(),
            kind: AssetKind::Stock,
            currency: "INR".into(),
            tick_size: 0.05,
            min_qty: 0.0,
            timezone: "Asia/Kolkata".into(),
        }
    }

    /// 2026-11-08 (Sunday, Muhurat trading) at `hh:mm` IST, in seconds.
    fn muhurat(hh: i64, mm: i64) -> i64 {
        1_794_096_000 + (hh * 60 + mm) * 60 - 19_800
    }

    fn quote(t: i64, price: f64, volume: f64) -> serde_json::Value {
        serde_json::json!({
            "exchangeTimezoneName": "Asia/Kolkata",
            "regularMarketTime": t,
            "regularMarketPrice": price,
            "regularMarketDayHigh": 1025.0,
            "regularMarketDayLow": 1015.1,
            "regularMarketVolume": volume,
            "fulldayChange": price - 1018.5,
        })
    }

    const DAY: i64 = 86_400_000;

    #[test]
    fn a_session_yahoos_bars_skip_gets_a_bar_from_the_quote() {
        let sunday = 1_794_096_000_000;
        let friday = sunday - 2 * DAY;
        let bars = vec![Bar {
            time: friday,
            open: 996.0,
            high: 1020.0,
            low: 990.5,
            close: 1018.5,
            quote_volume: None,
            volume: 1.0,
        }];
        let meta = quote(muhurat(14, 50), 1016.0, 1_950_983.0);
        let b = skipped_day(&sbin(), &meta, &bars).expect("a bar for the Muhurat session");
        assert_eq!(b.time, sunday);
        assert_eq!(
            (b.open, b.high, b.low, b.close, b.volume),
            (1018.5, 1025.0, 1015.1, 1016.0, 1_950_983.0)
        );
        // Once the day has a bar (Yahoo's own, or cached), nothing is added.
        assert!(skipped_day(&sbin(), &meta, &[bars[0], b]).is_none());
        // A regular weekday is Yahoo's own business.
        let monday = quote(muhurat(14, 50) + 86_400, 1042.0, 1.0);
        assert!(skipped_day(&sbin(), &monday, &bars).is_none());
        // Not for US stocks.
        let aapl = Symbol {
            id: "NASDAQ:AAPL".into(),
            ..sbin()
        };
        assert!(skipped_day(&aapl, &meta, &bars).is_none());
    }

    #[test]
    fn intraday_bars_are_built_from_the_quote_while_yahoo_skips_a_session() {
        let tf = Timeframe::parse("5m").unwrap();
        let friday_last = Bar {
            time: (muhurat(15, 25) - 2 * 86_400) * 1000,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1018.5,
            quote_volume: None,
            volume: 1.0,
        };
        let mut own = OwnBar::default();
        let at = |hh, mm| muhurat(hh, mm) * 1000 + 5_000;
        let a = own
            .update(
                &sbin(),
                tf,
                &quote(muhurat(14, 21), 1023.2, 1000.0),
                Some(friday_last),
                at(14, 21),
            )
            .unwrap();
        assert_eq!(a.time, muhurat(14, 20) * 1000);
        assert_eq!((a.open, a.close, a.volume), (1023.2, 1023.2, 0.0));
        let b = own
            .update(
                &sbin(),
                tf,
                &quote(muhurat(14, 23), 1025.0, 1600.0),
                Some(friday_last),
                at(14, 23),
            )
            .unwrap();
        assert_eq!(
            (b.time, b.open, b.high, b.close, b.volume),
            (a.time, 1023.2, 1025.0, 1025.0, 600.0)
        );
        let c = own
            .update(
                &sbin(),
                tf,
                &quote(muhurat(14, 26), 1019.0, 2000.0),
                Some(friday_last),
                at(14, 26),
            )
            .unwrap();
        assert_eq!((c.time, c.open, c.volume), (muhurat(14, 25) * 1000, 1019.0, 0.0));
        // Yahoo's own bar for the period wins.
        let yahoo = Bar {
            time: c.time,
            ..friday_last
        };
        assert!(
            own.update(
                &sbin(),
                tf,
                &quote(muhurat(14, 27), 1019.5, 2100.0),
                Some(yahoo),
                at(14, 27)
            )
            .is_none()
        );
        // A stale quote (the session ended long ago) builds nothing.
        assert!(
            own.update(
                &sbin(),
                tf,
                &quote(muhurat(15, 30), 1016.0, 3000.0),
                Some(friday_last),
                at(17, 0)
            )
            .is_none()
        );
        // After a regular close, a late quote time isn't a new bar.
        let monday_late = muhurat(15, 45) + 86_400;
        assert!(
            own.update(
                &sbin(),
                tf,
                &quote(monday_late, 1042.0, 1.0),
                Some(friday_last),
                monday_late * 1000 + 5_000
            )
            .is_none()
        );
    }
}
