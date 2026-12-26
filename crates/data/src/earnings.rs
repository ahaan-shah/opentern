//! Earnings dates, with reported and expected EPS, for the chart's "E"
//! markers. Best effort from two unofficial sources of Yahoo's, merged by
//! date: its earnings calendar (history, though it stops updating at times)
//! and its summary (the last four reports and the next date). Reports seen
//! once are kept in the cache.

use crate::cache::Cache;
use crate::fundamentals::{SUMMARY, new_session, session, text};
use crate::provider::{Error, Result};
use crate::resample::to_utc_midnight;
use opentern_core::{AssetKind, Symbol, calendar};

/// One earnings report, dated like daily bars (00:00 UTC of the
/// exchange-local date).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Earning {
    pub time: i64,
    /// The moment it came out (or is expected), when the source knows it.
    pub at: Option<i64>,
    /// Reported EPS (`None` for an upcoming report).
    pub eps: Option<f64>,
    /// The consensus estimate.
    pub estimate: Option<f64>,
    /// Surprise, in percent of the estimate.
    pub surprise: Option<f64>,
}

/// When in the trading day a report comes out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Before,
    During,
    After,
}

impl Earning {
    /// Before, during or after its day's session (`None`: not known).
    pub fn when(&self, sym: &Symbol) -> Option<When> {
        let day = jiff::Timestamp::from_millisecond(self.time).ok()?;
        let day = day.to_zoned(jiff::tz::TimeZone::UTC).date();
        let (open, close) = calendar::session_times(calendar::Market::of(sym), day)?;
        Some(match self.at? {
            t if t < open => When::Before,
            t if t < close => When::During,
            _ => When::After,
        })
    }
}

const VISUALIZATION: &str = "https://query1.finance.yahoo.com/v1/finance/visualization";

/// Whether a symbol has earnings (stocks on the markets we know).
pub fn applies(sym: &Symbol) -> bool {
    sym.kind == AssetKind::Stock && matches!(sym.exchange(), "NASDAQ" | "NYSE" | "AMEX" | "NSE" | "BSE" | "YAHOO")
}

/// Every earnings date found for `sym`, oldest first, with those in the
/// `cache` from before, and whether every source answered (if not, it's
/// worth asking again).
pub fn fetch(sym: &Symbol, cache: Option<&Cache>) -> (Vec<Earning>, bool) {
    let kept = cache.and_then(|c| c.earnings(&sym.id).ok()).unwrap_or_default();
    let (fresh, whole) = fetch_fresh(sym);
    let all = with_kept(fresh, kept.clone());
    let reported: Vec<Earning> = all.iter().filter(|e| e.eps.is_some()).cloned().collect();
    if let Some(c) = cache.filter(|_| reported != kept) {
        let _ = c.save_earnings(&sym.id, &reported);
    }
    (all, whole)
}

fn fetch_fresh(sym: &Symbol) -> (Vec<Earning>, bool) {
    let tz = jiff::tz::TimeZone::get(&sym.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
    let agent = crate::provider::agent();
    let ticker = crate::yahoo::ticker(&sym.id);
    let mut all = Vec::new();
    let mut whole = true;
    for part in [history(&agent, &ticker, &tz), summary(&agent, &ticker, &tz)] {
        match part {
            Ok(v) => all.extend(v),
            Err(_) => whole = false,
        }
    }
    (merge(all), whole)
}

/// Same report from two sources (dates a few days apart at most): one
/// entry, with whichever numbers are known.
pub(crate) fn merge(mut all: Vec<Earning>) -> Vec<Earning> {
    all.sort_by_key(|e| e.time);
    let mut out: Vec<Earning> = Vec::new();
    for e in all {
        match out.last_mut() {
            Some(prev) if e.time - prev.time <= 5 * 86_400_000 => {
                // A reported figure fixes the date.
                if prev.eps.is_none() && e.eps.is_some() {
                    prev.time = e.time;
                    prev.at = e.at;
                } else if prev.time == e.time {
                    prev.at = prev.at.or(e.at);
                }
                prev.eps = prev.eps.or(e.eps);
                prev.estimate = prev.estimate.or(e.estimate);
                prev.surprise = prev.surprise.or(e.surprise);
            }
            _ => out.push(e),
        }
    }
    for e in &mut out {
        if e.surprise.is_none()
            && let (Some(a), Some(est)) = (e.eps, e.estimate)
            && est != 0.0
        {
            e.surprise = Some((a - est) / est.abs() * 100.0);
        }
    }
    out
}

/// A Yahoo request with the session cookie and crumb (a new session once
/// if the held one went stale).
fn with_crumb(agent: &ureq::Agent, call: impl Fn(&str, &str) -> Result<(u16, String)>) -> Result<serde_json::Value> {
    for attempt in 0..2 {
        let held = session().lock().ok().and_then(|s| s.clone());
        let (cookie, crumb) = match held {
            Some(s) if attempt == 0 => s,
            _ => {
                let s = new_session(agent)?;
                if let Ok(mut g) = session().lock() {
                    *g = Some(s.clone());
                }
                s
            }
        };
        let (status, body) = call(&cookie, &crumb)?;
        match status {
            401 | 403 if attempt == 0 => continue,
            429 => return Err(Error::Bad("Yahoo is limiting requests; try again in a minute.".into())),
            401 | 403 | 500.. => return Err(Error::Bad(format!("Yahoo answered with an error ({status})."))),
            _ => {}
        }
        return serde_json::from_str(&body)
            .map_err(|_| Error::Bad(format!("Yahoo answered with an error ({status}).")));
    }
    Err(Error::Bad("Yahoo didn't start a session.".into()))
}

/// A report's day, and its moment. Midnight means only the day is known
/// (Yahoo's reports of 20 years ago).
fn moment(secs: i64, tz: &jiff::tz::TimeZone) -> (i64, Option<i64>) {
    let t = crate::provider::secs_ms(secs).unwrap_or(0);
    let midnight = jiff::Timestamp::from_millisecond(t)
        .is_ok_and(|x| x.to_zoned(tz.clone()).time() == jiff::civil::Time::midnight());
    (to_utc_midnight(t, tz), (!midnight).then_some(t))
}

/// Yahoo's earnings calendar for the ticker (newest 100 reports).
fn history(agent: &ureq::Agent, ticker: &str, tz: &jiff::tz::TimeZone) -> Result<Vec<Earning>> {
    let body = serde_json::json!({
        "sortType": "DESC",
        "entityIdType": "earnings",
        "sortField": "startdatetime",
        "includeFields": ["ticker", "startdatetime", "epsestimate", "epsactual", "epssurprisepct", "eventtype"],
        "query": {"operator": "eq", "operands": ["ticker", ticker]},
        "offset": 0,
        "size": 100
    })
    .to_string();
    let v = with_crumb(agent, |cookie, crumb| {
        let url = format!(
            "{VISUALIZATION}?crumb={}&lang=en-US&region=US",
            crate::yahoo::urlencode(crumb)
        );
        let mut resp = agent
            .post(&url)
            .header("Cookie", cookie)
            .header("Content-Type", "application/json")
            .config()
            .http_status_as_error(false)
            .build()
            .send(&body)
            .map_err(|_| Error::Offline)?;
        let status = resp.status().as_u16();
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        Ok((status, text))
    })?;
    Ok(parse_history(&v, tz))
}

pub(crate) fn parse_history(v: &serde_json::Value, tz: &jiff::tz::TimeZone) -> Vec<Earning> {
    let empty = Vec::new();
    let rows = v["finance"]["result"][0]["documents"][0]["rows"]
        .as_array()
        .unwrap_or(&empty);
    rows.iter()
        .filter_map(|r| {
            // Event type 2 is an earnings report (others: meetings, calls).
            let kind = r[5].as_str().unwrap_or("2");
            if kind != "2" {
                return None;
            }
            let t: jiff::Timestamp = r[1].as_str()?.parse().ok()?;
            let (time, at) = moment(t.as_second(), tz);
            Some(Earning {
                time,
                at,
                estimate: r[2].as_f64(),
                eps: r[3].as_f64(),
                surprise: r[4].as_f64(),
            })
        })
        .collect()
}

/// The last four reports, and the next one's date and expected EPS.
fn summary(agent: &ureq::Agent, ticker: &str, tz: &jiff::tz::TimeZone) -> Result<Vec<Earning>> {
    let v = with_crumb(agent, |cookie, crumb| {
        let url = format!(
            "{SUMMARY}/{}?modules=calendarEvents,earnings&crumb={}",
            crate::yahoo::urlencode(ticker),
            crate::yahoo::urlencode(crumb)
        );
        let (status, body, _) = text(agent, &url, Some(cookie))?;
        Ok((status, body))
    })?;
    let mut all = parse_recent(&v, tz);
    all.extend(parse_next(&v, tz, crate::provider::now_ms()));
    Ok(all)
}

pub(crate) fn parse_next(v: &serde_json::Value, tz: &jiff::tz::TimeZone, now: i64) -> Vec<Earning> {
    let e = &v["quoteSummary"]["result"][0]["calendarEvents"]["earnings"];
    let Some(t) = e["earningsDate"][0]["raw"].as_i64() else {
        return Vec::new();
    };
    let (time, at) = moment(t, tz);
    // Yahoo keeps last quarter's date until the new one is set.
    if time + 86_400_000 < now {
        return Vec::new();
    }
    vec![Earning {
        time,
        at,
        estimate: e["earningsAverage"]["raw"].as_f64(),
        ..Earning::default()
    }]
}

/// The last four reports, from the summary's `earnings`.
pub(crate) fn parse_recent(v: &serde_json::Value, tz: &jiff::tz::TimeZone) -> Vec<Earning> {
    let empty = Vec::new();
    v["quoteSummary"]["result"][0]["earnings"]["earningsChart"]["quarterly"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter_map(|q| {
            let pct = &q["surprisePct"];
            let (time, at) = moment(q["reportedDate"]["raw"].as_i64()?, tz);
            Some(Earning {
                time,
                at,
                eps: Some(q["actual"]["raw"].as_f64()?),
                estimate: q["estimate"]["raw"].as_f64(),
                surprise: pct.as_f64().or_else(|| pct.as_str()?.trim().parse().ok()),
            })
        })
        .collect()
}

/// `fresh` with the reports kept from before. Yahoo only has the last four
/// past its calendar's end, so older ones would go missing. A kept one
/// close to a fresh one is the same report, dated anew.
fn with_kept(fresh: Vec<Earning>, kept: Vec<Earning>) -> Vec<Earning> {
    let near = |k: &Earning| {
        fresh
            .iter()
            .any(|f| f.eps.is_some() && (f.time - k.time).abs() <= 40 * 86_400_000)
    };
    let more: Vec<Earning> = kept.into_iter().filter(|k| !near(k)).collect();
    merge(fresh.into_iter().chain(more).collect())
}

/// Quarterly reports for demo mode: steady, plausible, and one coming up.
pub fn made_up(sym: &Symbol, now: i64) -> Vec<Earning> {
    let day = 86_400_000;
    let mut seed: u64 = sym
        .id
        .bytes()
        .fold(1469598103934665603, |h, b| (h ^ b as u64).wrapping_mul(1099511628211));
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % 10_000) as f64 / 10_000.0
    };
    let first = now - now.rem_euclid(day) + 23 * day;
    let mut eps = 1.0 + rnd() * 2.0;
    let mut out: Vec<Earning> = (0..24)
        .map(|k| {
            let time = first - k * 91 * day;
            // A few minutes after the close.
            let at = jiff::Timestamp::from_millisecond(time)
                .ok()
                .map(|t| t.to_zoned(jiff::tz::TimeZone::UTC).date())
                .and_then(|d| calendar::session_times(calendar::Market::of(sym), d))
                .map(|(_, close)| close + 5 * 60_000);
            let estimate = (eps * 100.0).round() / 100.0;
            let actual = ((eps * (0.94 + rnd() * 0.14)) * 100.0).round() / 100.0;
            eps *= 0.97 + rnd() * 0.03;
            if k == 0 {
                Earning {
                    time,
                    at,
                    estimate: Some(estimate),
                    ..Earning::default()
                }
            } else {
                Earning {
                    time,
                    at,
                    eps: Some(actual),
                    estimate: Some(estimate),
                    surprise: None,
                }
            }
        })
        .collect();
    out.reverse();
    merge(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ny() -> jiff::tz::TimeZone {
        jiff::tz::TimeZone::get("America/New_York").unwrap()
    }

    #[test]
    fn sources_parse_and_merge_by_date() {
        let hist = serde_json::json!({"finance": {"result": [{"documents": [{"rows": [
            ["AAPL", "2025-05-01T20:30:00.000Z", 1.63, 1.65, 1.41, "2"],
            ["AAPL", "2025-02-27T17:00:00.000Z", null, null, null, "11"],
            ["AAPL", "2025-01-30T21:31:00.000Z", 2.35, 2.4, 2.15, "2"]
        ]}]}]}});
        let h = parse_history(&hist, &ny());
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].eps, Some(1.65));
        // After the close in New York is still that day there.
        let may1 = jiff::civil::date(2025, 5, 1).to_zoned(jiff::tz::TimeZone::UTC).unwrap();
        assert_eq!(h[0].time, may1.timestamp().as_millisecond());

        // Yahoo's moment says which side of the session it came out.
        let aapl = Symbol {
            id: "NASDAQ:AAPL".into(),
            ..opentern_core::starter_watchlist()[0].clone()
        };
        assert_eq!(h[0].when(&aapl), Some(When::After));
        let early = Earning {
            at: h[0].at.map(|t| t - 9 * 3_600_000),
            ..h[0].clone()
        };
        assert_eq!(early.when(&aapl), Some(When::Before));
        // Midnight in New York: only the day is known.
        assert_eq!(moment(995_428_800, &ny()).1, None);

        // (The last one has no date yet.)
        let recent = serde_json::json!({"quoteSummary": {"result": [{"earnings": {"earningsChart": {"quarterly": [
            {"actual": {"raw": 1.65}, "estimate": {"raw": 1.62}, "surprisePct": "1.85",
             "reportedDate": {"raw": 1746131400}},
            {"actual": {"raw": 2.02}, "estimate": {"raw": 1.89243}, "surprisePct": "6.74",
             "reportedDate": {"raw": 1785443428}},
            {"actual": {"raw": 2.1}, "estimate": {"raw": 1.98}, "surprisePct": "5.8"}
        ]}}}]}});
        let n = parse_recent(&recent, &ny());
        assert_eq!(n.len(), 2);
        assert_eq!(n[0].time, h[0].time);
        assert_eq!((n[1].eps, n[1].surprise), (Some(2.02), Some(6.74)));
        assert!(parse_recent(&hist, &ny()).is_empty());

        let next = serde_json::json!({"quoteSummary": {"result": [{"calendarEvents": {"earnings": {
            "earningsDate": [{"raw": 1793653200}], "earningsAverage": {"raw": 1.98}
        }}}]}});
        let up = parse_next(&next, &ny(), 0);
        assert_eq!(up.len(), 1);
        assert_eq!(up[0].eps, None);
        assert!(parse_next(&next, &ny(), i64::MAX / 2).is_empty());

        let all = merge(h.into_iter().chain(n).chain(up).collect());
        assert_eq!(all.len(), 4, "{all:?}");
        assert!(all.windows(2).all(|w| w[0].time < w[1].time));
        assert_eq!(all[1].estimate, Some(1.63));
        assert_eq!(all.last().unwrap().estimate, Some(1.98));
    }

    /// Reports seen before stay once Yahoo no longer lists them, one dated
    /// anew isn't there twice, and what's fresh wins.
    #[test]
    fn reports_are_kept() {
        const DAY: i64 = 86_400_000;
        let at = |day: i64, eps: f64| Earning {
            time: day * DAY,
            at: Some(day * DAY + 73_000_000),
            eps: Some(eps),
            estimate: Some(1.0),
            surprise: Some((eps - 1.0) * 100.0),
        };
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path()).unwrap();
        assert!(cache.earnings("NASDAQ:AAPL").unwrap().is_empty());
        let old = vec![at(100, 1.0), at(191, 1.1), at(282, 1.2)];
        cache.save_earnings("NASDAQ:AAPL", &old).unwrap();
        cache.save_earnings("NYSE:KO", &old[..1]).unwrap();
        let next = Earning {
            time: 464 * DAY,
            estimate: Some(1.4),
            ..Earning::default()
        };
        let fresh = vec![at(192, 1.1), at(290, 1.25), at(373, 1.3), next.clone()];
        let all = with_kept(fresh, cache.earnings("NASDAQ:AAPL").unwrap());
        assert_eq!(all, [at(100, 1.0), at(192, 1.1), at(290, 1.25), at(373, 1.3), next]);
        cache.save_earnings("NASDAQ:AAPL", &all[..4]).unwrap();
        // Emptying the cache's prices leaves them.
        crate::cache::clear(dir.path()).unwrap();
        assert_eq!(cache.earnings("NASDAQ:AAPL").unwrap(), all[..4]);
        assert_eq!(cache.earnings("NYSE:KO").unwrap(), old[..1]);
    }

    #[test]
    fn demo_reports_are_quarterly_with_one_ahead() {
        let s = opentern_core::starter_watchlist()
            .into_iter()
            .find(|s| s.id == "NASDAQ:AAPL")
            .unwrap();
        let now = 1_790_000_000_000;
        let e = made_up(&s, now);
        assert_eq!(e.len(), 24);
        assert_eq!(e.iter().filter(|x| x.time > now).count(), 1);
        assert!(e.last().unwrap().eps.is_none());
        assert!(e[0].surprise.is_some());
    }
}
