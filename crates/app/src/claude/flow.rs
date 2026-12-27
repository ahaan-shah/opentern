//! The agent's tools for two of the right-hand panels: the Calendar
//! (market holidays and the chart symbol's dividends, splits and earnings)
//! and Order flow (the live order book, its changes and trades).

use super::control::{Wait, Waiting};
use super::tools::{error, pretty, text};
use crate::app::App;
use crate::dom::view;
use crate::dom::{DomTab, WINDOWS};
use opentern_core::calendar::{Market, Special, Venue, upcoming};
use opentern_data::book::{Side, Snapshot, Status, Unsupported};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// How long a read waits for the book to come in.
pub(super) const FLOW_WAIT: Duration = Duration::from_secs(15);

const VENUES: [Venue; 13] = [
    Venue::London,
    Venue::Frankfurt,
    Venue::Paris,
    Venue::Zurich,
    Venue::Tokyo,
    Venue::HongKong,
    Venue::Shanghai,
    Venue::Seoul,
    Venue::Taipei,
    Venue::Singapore,
    Venue::Sydney,
    Venue::Toronto,
    Venue::SaoPaulo,
];

/// An amount as a plain number, rounded to what it can mean.
fn r(x: f64) -> f64 {
    (x * 1e8).round() / 1e8
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

impl App {
    // ------------------------------------------------------------ calendar

    pub(crate) fn tool_calendar(&mut self, a: &Value) -> Value {
        let days = a.get("days").and_then(Value::as_i64).unwrap_or(120).clamp(1, 365);
        let today = jiff::Zoned::now().date();
        let here = match Market::of(&self.chart.symbol) {
            Market::Exchange(v) => Some(v),
            _ => None,
        };
        let asked: Vec<String> = a
            .get("markets")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(Value::as_str).map(norm).collect())
            .unwrap_or_default();
        // (name, exchanges, market), as the Calendar lists them.
        let mut markets: Vec<(String, String, Market)> = Vec::new();
        let us = ("US".to_string(), "NYSE, NASDAQ".to_string(), Market::Us);
        let india = ("India".to_string(), "NSE, BSE".to_string(), Market::India);
        let venue = |v: Venue| (v.name().1.to_string(), v.name().0.to_string(), Market::Exchange(v));
        if asked.is_empty() {
            markets.extend(here.map(venue));
            markets.push(us);
            markets.push(india);
        } else if asked.iter().any(|m| m == "all") {
            markets.push(us);
            markets.push(india);
            markets.extend(VENUES.map(venue));
        } else {
            for m in &asked {
                let found = match m.as_str() {
                    "us" | "usa" | "nyse" | "nasdaq" => Some(us.clone()),
                    "india" | "nse" | "bse" => Some(india.clone()),
                    _ => VENUES
                        .iter()
                        .find(|v| norm(v.name().1) == *m || norm(v.name().0) == *m)
                        .map(|v| venue(*v)),
                };
                match found {
                    Some(f) if !markets.iter().any(|x| x.2 == f.2) => markets.push(f),
                    Some(_) => {}
                    None => {
                        let cities: Vec<String> = VENUES.iter().map(|v| v.name().1.to_lowercase()).collect();
                        return error(format!(
                            "No market \"{m}\". Markets: us, india, all, or an exchange's city: {}.",
                            cities.join(", ")
                        ));
                    }
                }
            }
        }
        let fmt = |t: jiff::civil::Time| t.strftime("%H:%M").to_string();
        let holidays: Vec<Value> = markets
            .iter()
            .map(|(name, exchanges, m)| {
                let list: Vec<Value> = upcoming(*m, today, days)
                    .into_iter()
                    .map(|(d, what)| {
                        let day = json!({"date": d.to_string(), "weekday": d.strftime("%A").to_string()});
                        let mut e = day;
                        match what {
                            Special::Holiday(n) => {
                                e["closed"] = json!(n);
                            }
                            Special::EarlyClose(at) => {
                                e["early_close"] = json!(fmt(at));
                            }
                            Special::Session(n, open, close) => {
                                e["special_session"] = json!({"name": n, "open": fmt(open), "close": fmt(close)});
                            }
                        }
                        e
                    })
                    .collect();
                json!({"market": name, "exchanges": exchanges, "days": list})
            })
            .collect();
        let mut out = json!({
            "today": today.to_string(),
            "next_days": days,
            "note": "Times are the exchange's own. Weekends aren't listed.",
            "holidays": holidays,
        });
        out["symbol"] = json!(self.chart.symbol.id);
        match &self.chart.corporate {
            Some(c) => {
                let tz = self.chart.sym_tz.clone();
                let day = |ms: i64| {
                    jiff::Timestamp::from_millisecond(ms)
                        .map_or(String::new(), |t| t.to_zoned(tz.clone()).date().to_string())
                };
                let recent = |v: &[(i64, f64)]| -> Vec<(i64, f64)> {
                    let mut v = v.to_vec();
                    v.sort_by_key(|e| std::cmp::Reverse(e.0));
                    v.truncate(12);
                    v
                };
                out["dividends"] = json!(
                    recent(&c.dividends)
                        .into_iter()
                        .map(|(ts, amt)| json!({"ex_date": day(ts), "amount": r(amt)}))
                        .collect::<Vec<_>>()
                );
                out["splits"] = json!(
                    recent(&c.splits)
                        .into_iter()
                        .map(|(ts, k)| json!({"date": day(ts), "new_shares_per_old": r(k)}))
                        .collect::<Vec<_>>()
                );
                let now = jiff::Timestamp::now().as_millisecond();
                let symbol = &self.chart.symbol;
                let when = |e: &opentern_data::earnings::Earning| {
                    use opentern_data::earnings::When;
                    e.when(symbol).map(|w| match w {
                        When::Before => "before the open",
                        When::During => "during market hours",
                        When::After => "after the close",
                    })
                };
                let earnings: Vec<Value> = c
                    .earnings
                    .iter()
                    .rev()
                    .take(9)
                    .map(|e| match e.eps {
                        Some(eps) => json!({
                            "date": day(e.time), "when": when(e), "reported_eps": eps,
                            "estimate": e.estimate, "surprise_pct": e.surprise.map(|s| (s * 100.0).round() / 100.0),
                        }),
                        None => json!({
                            "date": day(e.time), "when": when(e), "upcoming": e.time >= now, "estimate": e.estimate,
                        }),
                    })
                    .collect();
                out["earnings"] = json!(earnings);
            }
            None => {
                out["corporate"] = json!(match self.chart.symbol.kind {
                    opentern_core::AssetKind::Crypto | opentern_core::AssetKind::Forex =>
                        "None for this market (no dividends, splits or earnings).",
                    _ => "Not loaded for this symbol yet (or it has none). Try again in a moment.",
                });
            }
        }
        pretty(&out)
    }

    // ---------------------------------------------------------- order flow

    pub(crate) fn tool_order_flow(&mut self, (chat, request, id): (u64, &str, &Value), a: &Value) -> Option<Value> {
        let action = a.get("action").and_then(Value::as_str).unwrap_or("book").to_lowercase();
        if action == "open" {
            let tab = match a.get("tab").and_then(Value::as_str).map(str::to_lowercase).as_deref() {
                None => None,
                Some("book") => Some(DomTab::Book),
                Some("delta") => Some(DomTab::Delta),
                Some("dom" | "ladder") => Some(DomTab::Dom),
                Some(t) => return Some(error(format!("No tab \"{t}\". Tabs: book, delta, dom."))),
            };
            self.dom_open(tab);
            let dom = crate::desk::Piece::Widget(crate::shell::Widget::Dom);
            return Some(match self.reveal(dom) {
                Ok(()) => text("The Order flow panel is open."),
                Err(e) => error(e),
            });
        }
        if !matches!(action.as_str(), "book" | "delta" | "traded" | "trades") {
            return Some(error("Actions: book, delta, traded, trades or open."));
        }
        let snap = self.dom_feed();
        if flow_ready(&snap) {
            return Some(self.order_flow_answer(a));
        }
        self.claude.waiting.push(Waiting {
            chat,
            request: request.to_string(),
            id: id.clone(),
            wait: Wait::OrderFlow { args: a.clone() },
            since: Instant::now(),
        });
        None
    }

    /// Whether a waiting read can be answered now (the book is in, or it
    /// never will be). Keeps the feed running meanwhile.
    pub(crate) fn order_flow_settled(&mut self) -> bool {
        flow_ready(&self.dom_feed())
    }

    /// The answer to an `order_flow` read, from the feed as it is now.
    pub(crate) fn order_flow_answer(&mut self, a: &Value) -> Value {
        let s = self.dom_feed();
        match &s.status {
            Status::Unsupported(Unsupported::Market) => {
                return error(format!(
                    "{} has no free order book. Crypto exchanges have one (Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid).",
                    self.chart.symbol.id
                ));
            }
            _ if s.bids.is_empty() && s.asks.is_empty() => {
                return error(format!(
                    "The order book for {} isn't in yet ({:?}). Try again in a moment.",
                    self.chart.symbol.id, s.status
                ));
            }
            _ => {}
        }
        let action = a.get("action").and_then(Value::as_str).unwrap_or("book").to_lowercase();
        let n = a.get("levels").and_then(Value::as_u64).unwrap_or(20).clamp(1, 100) as usize;
        let (g, choices) = self.dom_grid(&s, a.get("group").and_then(Value::as_f64));
        let now = jiff::Timestamp::now().as_millisecond();
        let mut out = json!({
            "symbol": self.chart.symbol.id,
            "status": if s.status == Status::Live && now - s.heard < 5000 { "live" } else { "stale" },
            "amounts_in": "the base asset (BTC for BTCUSDT)",
            "group": g.group(),
            "group_choices": choices,
            "best_bid": s.bids.first().map(|b| json!({"price": b.0, "amount": r(b.1)})),
            "best_ask": s.asks.first().map(|b| json!({"price": b.0, "amount": r(b.1)})),
            "last_trade": s.last.map(|t| json!({
                "price": t.price, "amount": r(t.qty),
                "aggressor": match t.side { Some(Side::Buy) => "buyer", Some(Side::Sell) => "seller", None => "unknown" },
                "time": super::control::iso(t.time),
            })),
        });
        if let (Some(b), Some(k)) = (s.bids.first(), s.asks.first()) {
            out["spread"] = json!(r(k.0 - b.0));
        }
        match action.as_str() {
            "book" => {
                let (bids, asks) = view::levels(&s, g, n);
                let rows = |l: Vec<view::Level>| -> Vec<Value> {
                    l.into_iter()
                        .map(|(p, q, c)| json!({"price": p, "amount": r(q), "total": r(c)}))
                        .collect()
                };
                out["note"] = json!("Waiting orders grouped by `group`, best first; total runs from the best price.");
                out["bids"] = json!(rows(bids));
                out["asks"] = json!(rows(asks));
            }
            "delta" | "traded" => {
                let window = match a.get("window").and_then(Value::as_str) {
                    Some(w) => match WINDOWS.iter().find(|x| x.1 == w) {
                        Some(x) => x.0,
                        None => return error("window: 5s, 30s, 1m or 5m."),
                    },
                    None => 30,
                };
                let Some(focus) = crate::dom::centre_row(&s, g) else {
                    return error("No price to centre on yet.");
                };
                let top = focus + n as i64 * g.k;
                let rows = view::ladder(&s, g, top, 2 * n + 1, window);
                let delta = action == "delta";
                let list: Vec<Value> = rows
                    .iter()
                    .filter_map(|x| {
                        let v = if delta {
                            json!({
                                "price": x.price,
                                "bids_change": r(x.bid_change), "asks_change": r(x.ask_change),
                                "bought": r(x.win_bought), "sold": r(x.win_sold),
                            })
                        } else {
                            json!({"price": x.price, "bought": r(x.bought), "sold": r(x.sold), "bids": r(x.bid), "asks": r(x.ask)})
                        };
                        let empty = if delta {
                            x.bid_change == 0.0 && x.ask_change == 0.0 && x.win_bought == 0.0 && x.win_sold == 0.0
                        } else {
                            x.bought == 0.0 && x.sold == 0.0
                        };
                        (!empty).then_some(v)
                    })
                    .collect();
                let sum = |f: &dyn Fn(&view::Row) -> f64| r(rows.iter().map(f).sum::<f64>());
                if delta {
                    let w = WINDOWS.iter().find(|x| x.0 == window).map_or("30s", |x| x.1);
                    out["note"] = json!(format!(
                        "The Delta tab: over the last {w}, per price, waiting bids and asks added (+) or pulled (−, incl. filled), and bought (buyers lifting asks) and sold (sellers hitting bids). Rows with nothing are left out."
                    ));
                    out["window"] = json!(w);
                    out["totals"] = json!({
                        "bids_change": sum(&|x| x.bid_change), "asks_change": sum(&|x| x.ask_change),
                        "bought": sum(&|x| x.win_bought), "sold": sum(&|x| x.win_sold),
                    });
                } else {
                    out["note"] = json!(
                        "The DOM tab's Sold and Bought: traded at each price since `since` (the panel's start or its last Reset traded), with what's waiting there now. Rows with no trades are left out."
                    );
                    out["since"] = json!(super::control::iso(s.since));
                    out["totals"] = json!({"bought": sum(&|x| x.bought), "sold": sum(&|x| x.sold)});
                }
                out["rows"] = json!(list);
            }
            _ => {
                // The tape, a second at a time (the feed keeps 300 s).
                let secs = a.get("seconds").and_then(Value::as_i64).unwrap_or(60).clamp(1, 300);
                let latest = s.slices.last().map_or(0, |x| x.sec);
                let mut list = Vec::new();
                let (mut tb, mut ts) = (0.0, 0.0);
                for sl in s
                    .slices
                    .iter()
                    .filter(|x| x.sec > latest - secs && !x.trades.is_empty())
                {
                    let (mut b, mut so, mut lo, mut hi) = (0.0, 0.0, f64::INFINITY, f64::NEG_INFINITY);
                    for ((bits, side), q) in &sl.trades {
                        let p = opentern_data::book::price_of(*bits);
                        lo = lo.min(p);
                        hi = hi.max(p);
                        match side {
                            Some(Side::Buy) => b += q,
                            Some(Side::Sell) => so += q,
                            None => {}
                        }
                    }
                    tb += b;
                    ts += so;
                    list.push(json!({
                        "time": super::control::iso(sl.sec * 1000), "bought": r(b), "sold": r(so), "low": lo, "high": hi,
                    }));
                }
                out["note"] = json!(format!(
                    "Trades over the last {secs} s, a second at a time (seconds without trades left out): bought = buyers lifting asks, sold = sellers hitting bids."
                ));
                out["totals"] = json!({"bought": r(tb), "sold": r(ts)});
                out["seconds"] = json!(list);
            }
        }
        pretty(&out)
    }
}

/// The book is in, or it won't be (no book for this market).
fn flow_ready(s: &Snapshot) -> bool {
    matches!(s.status, Status::Unsupported(_))
        || (s.status == Status::Live && !(s.bids.is_empty() && s.asks.is_empty()))
}
