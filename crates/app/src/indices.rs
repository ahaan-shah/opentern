//! Custom indices: a named basket of symbols ("Nifty Auto"), weighted the
//! way NSE weights its indices, charted like any symbol and measured on one
//! board: the index's own numbers on top, then every member's, as a table
//! or a treemap; and every index side by side (Compare).
//!
//! The method follows NSE's, except caps:
//! - **Free-float market cap.** Each member counts its public float
//!   (Yahoo's `floatShares`, promoters' and locked-in holdings left out),
//!   or all its shares, or equally; picked per index.
//! - **Base 1000** on the first day every member has a price.
//! - **A divisor that keeps the level continuous.** Weights hold for a
//!   segment of time; a rebalance (1 April and 1 October, NSE's schedule,
//!   when the app sees the date pass; or any edit to the members, or
//!   "Rebalance now") starts a new segment whose weights are scaled so the
//!   index stands exactly where the old weights left it.
//! - **Corporate actions.** Prices are split-adjusted after the fact; each
//!   segment keeps the prices it was set at and rescales its units when a
//!   split shows up as a changed past price.
//!
//! The segments are formulas (`u1*NSE:MARUTI + u2*NSE:M&M …`) registered
//! with the hub under `CUSTOM:<TICKER>` (`opentern_data::expr::set_customs`),
//! so the chart, quotes, indicators and alerts work on it unchanged.
//!
//! Members' daily bars come by `Request::Fetch` (seqs from `SEQ_BASE`), their
//! fundamentals by `Request::Fundamentals` (Yahoo, `opentern_data::fundamentals`).

use crate::analysis::{self, Chart, ChartState, Item, Set};
use crate::app::App;
use crate::claude::cursor;
use crate::dialogs::{Done, Modal, frame};
use crate::i18n::{msg, nt, tr, trf, trm};
use crate::icons::ph;
use crate::marks::{self, Mark};
use crate::motion::lerp_color;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets as w;
use egui::{Align2, Color32, Id, Rect, Sense, Stroke, Ui, pos2, vec2};
use opentern_core::calendar::{self, Market};
use opentern_core::{AssetKind, Bar, Symbol, Timeframe};
use opentern_data::Request;
use opentern_data::fundamentals::Fundamentals;
use opentern_data::overview::Period;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Fetch seqs for members' bars: `SEQ_BASE + n`.
pub const SEQ_BASE: u64 = 1 << 46;
/// Daily bars per member: enough to warm up a 200-day average, to see the
/// prices each recent segment was set at, and for the whole history of
/// almost any stock (about 40 years).
const BARS: usize = 10_000;
/// Members' data that failed is asked for again after this (good data:
/// once a day; the live price keeps today's numbers moving meanwhile).
const RETRY: Duration = Duration::from_secs(15 * 60);
/// The same for prices the network or a busy service kept back: the index
/// waits for them.
const RETRY_SOON: Duration = Duration::from_secs(60);
const SETTINGS_KEY: &str = "custom_indices";

pub(crate) fn kind() -> crate::kept::Kind {
    crate::kept::Kind {
        key: SETTINGS_KEY.into(),
        list: None,
        opens: crate::kept::reads_as::<Vec<serde_json::Value>>,
        reads: crate::kept::entry_reads::<IndexDef>,
        same: |a, b| a["ticker"] == b["ticker"],
        named: None,
    }
}
/// The current way of building an index's segments (`IndexDef::chain`).
const CHAIN: u32 = 1;
/// A past price that moved more than this since a segment was set means
/// a split (or similar) was adjusted in.
const SPLIT_TOLERANCE: f64 = 0.02;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Weighting {
    /// Public float only, as NSE.
    #[default]
    FreeFloat,
    /// All shares outstanding.
    MarketCap,
    Equal,
}

impl Weighting {
    pub fn name(self) -> &'static str {
        match self {
            Weighting::FreeFloat => nt!("Free-float market cap"),
            Weighting::MarketCap => nt!("Full market cap"),
            Weighting::Equal => nt!("Equal weight"),
        }
    }
}

/// Weights in force from a time on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Segment {
    /// First bar time it applies to (`i64::MIN` for the first segment,
    /// which also covers history before the index was made).
    pub from: i64,
    /// Member ids, parallel to `units`.
    pub members: Vec<String>,
    pub units: Vec<f64>,
    /// The bar whose closes set the units, and those closes (the split
    /// check compares against them).
    pub anchor_time: i64,
    pub anchors: Vec<f64>,
    /// When it was worked out (ms): rebalance dates after this are due.
    pub made: i64,
}

impl Segment {
    fn formula(&self) -> String {
        self.members
            .iter()
            .zip(&self.units)
            .map(|(m, u)| format!("{u}*{m}"))
            .collect::<Vec<_>>()
            .join(" + ")
    }
}

/// One index, as saved (settings key `custom_indices`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct IndexDef {
    /// The ticker: the chart's symbol is `CUSTOM:<ticker>`.
    pub ticker: String,
    pub name: String,
    pub members: Vec<Symbol>,
    pub weighting: Weighting,
    pub base: f64,
    pub segments: Vec<Segment>,
    /// Members or weighting changed (or "Rebalance now"): a new segment is
    /// due as soon as the data is in.
    pub pending: bool,
    /// Cap weighting was asked for but some member had no share count.
    pub equal_fallback: bool,
    /// Members unticked on the board: kept in the list, left out of the
    /// index (ids).
    pub off: Vec<String>,
    /// Read from 0.2.7/0.2.8 saves only ("Index starts: With it", since
    /// removed): an index that had any is built again with every member
    /// joining the day after it lists.
    #[serde(skip_serializing)]
    start: Vec<String>,
    /// How the segments were built: older saves (0) had every member from
    /// the first common day and are built again.
    #[serde(default)]
    pub chain: u32,
    /// The weights count members' caps in one currency (more than one is
    /// among them).
    #[serde(default)]
    pub exchanged: bool,
    /// Its logo.
    #[serde(skip_serializing_if = "is_default")]
    pub mark: Mark,
}

fn is_default(m: &Mark) -> bool {
    *m == Mark::default()
}

impl Default for IndexDef {
    fn default() -> Self {
        IndexDef {
            ticker: String::new(),
            name: String::new(),
            members: Vec::new(),
            weighting: Weighting::FreeFloat,
            base: 1000.0,
            segments: Vec::new(),
            pending: false,
            equal_fallback: false,
            off: Vec::new(),
            start: Vec::new(),
            chain: CHAIN,
            exchanged: false,
            mark: Mark::default(),
        }
    }
}

impl IndexDef {
    pub fn id(&self) -> String {
        format!("{}{}", opentern_data::expr::CUSTOM, self.ticker)
    }

    /// It can be charted (it has weights, maybe not yet for new members).
    pub fn ready(&self) -> bool {
        !self.segments.is_empty()
    }

    /// Whether a member counts (ticked on the board).
    pub fn includes(&self, id: &str) -> bool {
        !self.off.iter().any(|x| x == id)
    }

    /// Weights from scratch, over the whole history (after a member is
    /// ticked or unticked).
    fn rebuild(&mut self) {
        self.segments.clear();
        self.pending = false;
        self.equal_fallback = false;
        self.chain = CHAIN;
    }

    /// What its numbers depend on in the definition itself (members,
    /// weights, ticks), hashed: a change means working them out afresh.
    fn fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for m in &self.members {
            m.id.hash(&mut h);
        }
        self.off.hash(&mut h);
        for sg in &self.segments {
            sg.from.hash(&mut h);
            sg.members.hash(&mut h);
            for u in &sg.units {
                u.to_bits().hash(&mut h);
            }
        }
        h.finish()
    }

    /// The hub's segments.
    fn hub_segments(&self) -> Vec<(i64, String)> {
        self.segments.iter().map(|s| (s.from, s.formula())).collect()
    }

    /// Every symbol whose prices the index needs: today's members, those
    /// of the segments before (a removed member still sets the level then),
    /// and the exchange rates that make their market caps comparable.
    fn needs(&self, data: &HashMap<String, MemberData>) -> Vec<Symbol> {
        let mut seen: HashSet<&str> = self.members.iter().map(|m| m.id.as_str()).collect();
        let mut out = self.members.clone();
        for id in self.segments.iter().rev().flat_map(|s| &s.members) {
            if seen.insert(id) {
                out.push(bare(id));
            }
        }
        let fund = |id: &str| data.get(id)?.fund.as_ref()?.as_ref().ok();
        let used = self.currencies(fund);
        if self.weighting != Weighting::Equal && used.iter().any(|c| *c != used[0]) {
            out.extend(used.iter().filter_map(|c| Some(bare(&usd_pair(c)?.0))));
        }
        out
    }

    /// The currency of each member that counts ("" unknown), the first
    /// one's being the index's.
    fn currencies<'a>(&'a self, fund: impl Fn(&str) -> Option<&'a Fundamentals>) -> Vec<&'a str> {
        let counted = self.members.iter().filter(|m| self.includes(&m.id));
        counted.map(|m| currency(m, fund(&m.id))).collect()
    }

    /// The index as a chart symbol (hours and currency of its first member).
    pub fn symbol(&self) -> Symbol {
        let first = self.members.first();
        Symbol {
            id: self.id(),
            description: self.name.clone(),
            kind: AssetKind::Index,
            currency: first.map(|s| s.currency.clone()).unwrap_or_default(),
            tick_size: 0.01,
            min_qty: 0.0,
            timezone: first.map(|s| s.timezone.clone()).unwrap_or_else(|| "UTC".into()),
        }
    }

    /// Saves from before members joined on listing (including 0.2.2's
    /// test builds, with one set of units) are built again.
    fn migrate(&mut self) {
        if self.chain < CHAIN || !self.start.is_empty() {
            self.start.clear();
            self.rebuild();
        }
    }
}

/// The measures on the board, in the order shown: how it's moved, what
/// it costs, how the business is doing, where the price sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Metric {
    Ret1M,
    Ret3M,
    Ret6M,
    Ret1Y,
    Pe,
    EvEbitda,
    RevGrowth,
    GrossMargin,
    EbitdaMargin,
    EbitMargin,
    PatMargin,
    Rsi,
    Sma50,
    Sma200,
}

impl Metric {
    pub const ALL: [Metric; 14] = [
        Metric::Ret1M,
        Metric::Ret3M,
        Metric::Ret6M,
        Metric::Ret1Y,
        Metric::Pe,
        Metric::EvEbitda,
        Metric::RevGrowth,
        Metric::GrossMargin,
        Metric::EbitdaMargin,
        Metric::EbitMargin,
        Metric::PatMargin,
        Metric::Rsi,
        Metric::Sma50,
        Metric::Sma200,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Metric::Ret1M => nt!("1M return"),
            Metric::Ret3M => nt!("3M return"),
            Metric::Ret6M => nt!("6M return"),
            Metric::Ret1Y => nt!("1Y return"),
            Metric::Pe => "P/E",
            Metric::EvEbitda => nt!("EV/EBITDA"),
            Metric::RevGrowth => nt!("Revenue growth"),
            Metric::GrossMargin => nt!("Gross margin"),
            Metric::EbitdaMargin => nt!("EBITDA margin"),
            Metric::EbitMargin => nt!("EBIT margin"),
            Metric::PatMargin => nt!("PAT margin"),
            Metric::Rsi => nt!("RSI (14)"),
            Metric::Sma50 => nt!("vs 50 SMA"),
            Metric::Sma200 => nt!("vs 200 SMA"),
        }
    }

    /// The column title where room is short.
    fn short(self) -> &'static str {
        match self {
            Metric::Ret1M => "1M",
            Metric::Ret3M => "3M",
            Metric::Ret6M => "6M",
            Metric::Ret1Y => "1Y",
            Metric::RevGrowth => nt!("Rev growth"),
            Metric::GrossMargin => nt!("Gross"),
            Metric::EbitdaMargin => nt!("EBITDA"),
            Metric::EbitMargin => nt!("EBIT"),
            Metric::PatMargin => nt!("PAT"),
            Metric::Rsi => nt!("RSI"),
            Metric::Sma50 => nt!("50 SMA"),
            Metric::Sma200 => nt!("200 SMA"),
            m => m.name(),
        }
    }

    /// A move or a distance: its sign is the news.
    fn signed(self) -> bool {
        use Metric::*;
        matches!(self, Ret1M | Ret3M | Ret6M | Ret1Y | RevGrowth | Sma50 | Sma200)
    }

    fn group(self) -> &'static str {
        match self {
            Metric::Ret1M | Metric::Ret3M | Metric::Ret6M | Metric::Ret1Y => nt!("Returns"),
            Metric::Pe | Metric::EvEbitda => nt!("Valuation"),
            Metric::RevGrowth | Metric::GrossMargin | Metric::EbitdaMargin | Metric::EbitMargin | Metric::PatMargin => {
                nt!("Growth and margins")
            }
            Metric::Rsi | Metric::Sma50 | Metric::Sma200 => nt!("Technicals"),
        }
    }

    fn tip(self) -> &'static str {
        match self {
            Metric::Ret1M => nt!("Change over the last month"),
            Metric::Ret3M => nt!("Change over the last three months"),
            Metric::Ret6M => nt!("Change over the last six months"),
            Metric::Ret1Y => nt!("Change over the last year"),
            Metric::Pe => nt!("Price over trailing earnings. For the index: total market cap over total earnings"),
            Metric::EvEbitda => nt!("Enterprise value over trailing EBITDA. For the index: total EV over total EBITDA"),
            Metric::RevGrowth => nt!("Revenue, year on year. For the index: the members' revenue together"),
            Metric::GrossMargin | Metric::EbitdaMargin | Metric::EbitMargin | Metric::PatMargin => {
                nt!("Trailing twelve months. For the index: weighted by revenue")
            }
            Metric::Rsi => nt!("Relative Strength Index, 14 days"),
            Metric::Sma50 => nt!("How far the price is above or below its 50-day average"),
            Metric::Sma200 => nt!("How far the price is above or below its 200-day average"),
        }
    }

    pub fn format(self, v: f64) -> String {
        if !v.is_finite() {
            return "—".into();
        }
        match self {
            Metric::Pe | Metric::EvEbitda | Metric::Rsi => format!("{v:.1}"),
            Metric::GrossMargin | Metric::EbitdaMargin | Metric::EbitMargin | Metric::PatMargin => {
                format!("{v:.1}%")
            }
            _ => crate::format::signed_pct(v),
        }
    }

    /// Where `v` sits among `all`, from -1 (worst) to 1 (best). Moves and
    /// distances go by their sign and size; ratios and margins by rank.
    fn score(self, v: f64, all: &[f64]) -> Option<f32> {
        if !v.is_finite() {
            return None;
        }
        match self {
            Metric::Ret1M
            | Metric::Ret3M
            | Metric::Ret6M
            | Metric::Ret1Y
            | Metric::Sma50
            | Metric::Sma200
            | Metric::RevGrowth => {
                let max = all.iter().filter(|x| x.is_finite()).fold(0.0f64, |m, x| m.max(x.abs()));
                Some(if max > 0.0 {
                    (v / max).clamp(-1.0, 1.0) as f32
                } else {
                    0.0
                })
            }
            Metric::Rsi => Some(((v - 50.0) / 25.0).clamp(-1.0, 1.0) as f32),
            _ => {
                let lower_better = matches!(self, Metric::Pe | Metric::EvEbitda);
                // A loss-maker's P/E is the worst, whatever its number.
                let key = |x: f64| {
                    if lower_better {
                        if x <= 0.0 { f64::NEG_INFINITY } else { -x }
                    } else {
                        x
                    }
                };
                let vals: Vec<f64> = all.iter().copied().filter(|x| x.is_finite()).map(key).collect();
                if vals.len() < 2 {
                    return Some(0.0);
                }
                let k = key(v);
                let below = vals.iter().filter(|x| **x < k).count() as f32;
                let equal = vals.iter().filter(|x| **x == k).count() as f32;
                let rank = (below + (equal - 1.0) / 2.0) / (vals.len() - 1) as f32;
                Some(rank * 2.0 - 1.0)
            }
        }
    }
}

/// A ticker from a name: "Nifty Auto" → "NIFTYAUTO".
fn ticker_for(name: &str, taken: &[String]) -> String {
    let base: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .take(20)
        .collect();
    let base = if base.is_empty() { "INDEX".to_string() } else { base };
    let mut t = base.clone();
    let mut n = 2;
    while taken.contains(&t) {
        t = format!("{base}{n}");
        n += 1;
    }
    t
}

fn bare(id: &str) -> Symbol {
    Symbol {
        timezone: opentern_data::expr::guess_tz(id),
        ..Symbol::bare(id)
    }
}

/// The currency a member's price and market cap are in.
fn currency<'a>(m: &'a Symbol, f: Option<&'a Fundamentals>) -> &'a str {
    f.map(|f| f.currency.as_str())
        .filter(|c| !c.is_empty())
        .unwrap_or(&m.currency)
}

/// A currency's pair with the dollar, and whether that's dollars for one
/// of it (else one dollar in it). `None` for the dollar itself.
fn usd_pair(c: &str) -> Option<(String, bool)> {
    Some(match major(c).0 {
        "" | "USD" | "USDT" | "USDC" => return None,
        c @ ("EUR" | "GBP" | "AUD" | "NZD") => (format!("FX:{c}USD"), true),
        c => (format!("FX:USD{c}"), false),
    })
}

/// Prices in pence and the like: the currency, and how much of it one is.
fn major(c: &str) -> (&str, f64) {
    match c {
        "GBp" | "GBX" => ("GBP", 0.01),
        "ZAc" => ("ZAR", 0.01),
        "ILA" => ("ILS", 0.01),
        c => (c, 1.0),
    }
}

/// What one of `from` is worth in `to`, by the pairs' latest prices. NaN
/// while one isn't in.
fn exchange(from: &str, to: &str, price: impl Fn(&str) -> Option<f64>) -> f64 {
    if from == to || from.is_empty() || to.is_empty() {
        return 1.0;
    }
    let dollars = |c: &str| {
        let rate = match usd_pair(c) {
            None => 1.0,
            Some((id, true)) => price(&id).unwrap_or(f64::NAN),
            Some((id, false)) => 1.0 / price(&id).unwrap_or(f64::NAN),
        };
        rate * major(c).1
    };
    dollars(from) / dollars(to)
}

/// What's been fetched for one member.
#[derive(Clone)]
struct MemberData {
    bars: Option<Result<Vec<Bar>, String>>,
    fund: Option<Result<Fundamentals, String>>,
    /// When the bars and the fundamentals were last asked for, and the
    /// local day then (both are asked for again once a day).
    bars_asked: Option<(Instant, jiff::civil::Date)>,
    fund_asked: Option<(Instant, jiff::civil::Date)>,
    /// When the latest bars and fundamentals answered (a rebalance waits
    /// for answers newer than its press).
    bars_at: Option<Instant>,
    fund_at: Option<Instant>,
    /// The price when the fundamentals answered: P/E and EV/EBITDA follow
    /// the live price from there.
    fund_price: f64,
    /// Bumped (from `Indices::tick`) when the history is replaced by a
    /// download: steps worked out from the old one are dropped.
    hist: u64,
    /// Bumped on any change: history, a live price, fundamentals.
    stamp: u64,
    market: Option<Market>,
    /// How late its live prices come (ms), known with its market.
    late: i64,
    /// The close its live price is measured against, and the day (bar)
    /// that price belongs to.
    prev: Option<(i64, f64)>,
    /// Since when that close hasn't been the one in its history: a split,
    /// or a day it lacks. The history is asked for again.
    odd: Option<Instant>,
}

impl MemberData {
    /// Its daily bars, once there are any.
    fn days(&self) -> Option<&[Bar]> {
        match &self.bars {
            Some(Ok(b)) if !b.is_empty() => Some(b),
            _ => None,
        }
    }

    /// The close its live price is measured against, while that price is
    /// its newest day's.
    fn live_prev(&self) -> Option<f64> {
        let day = self.days()?.last()?.time;
        self.prev.filter(|p| p.0 == day).map(|p| p.1)
    }

    /// Its day's change: against what the live price is, else the bar before.
    fn change(&self) -> f64 {
        let Some(b) = self.days() else { return f64::NAN };
        let before = || Some(b[b.len().checked_sub(2)?].close);
        match self.live_prev().or_else(before) {
            Some(p) if p != 0.0 => (b[b.len() - 1].close / p - 1.0) * 100.0,
            _ => f64::NAN,
        }
    }

    /// Its market; how late its prices come is looked up with it.
    fn market(&mut self, s: impl FnOnce() -> Symbol) -> Market {
        if let Some(m) = self.market {
            return m;
        }
        let s = s();
        self.late = opentern_data::hub::late(&s);
        *self.market.insert(Market::of(&s))
    }

    /// A live price, on the daily bar of the session it's from: that bar
    /// moves, or starts. Whether anything changed.
    fn quote(&mut self, market: Market, last: f64, prev: f64, now: i64) -> bool {
        // (A future's first prices of a new day are still the last one's.)
        let now = now - self.late;
        let Some(Ok(bars)) = &mut self.bars else { return false };
        let Some(newest) = bars.last().map(|b| b.time) else {
            return false;
        };
        if calendar::auction(market, now) {
            return false;
        }
        let day = calendar::bar_day(market, newest, now);
        let prev = Some(prev).filter(|p| p.is_finite() && *p > 0.0);
        let before = if day > newest { bars.len() } else { bars.len() - 1 };
        let ours = before.checked_sub(1).map(|k| bars[k].close);
        match (prev, ours) {
            (Some(p), Some(o)) if (p / o - 1.0).abs() > SPLIT_TOLERANCE => {
                let since = *self.odd.get_or_insert_with(Instant::now);
                // A price on another footing than its history waits for a
                // new one, or the index would jump by the split.
                if self.bars_at.is_none_or(|at| at < since) && since.elapsed() < Duration::from_secs(60) {
                    return false;
                }
            }
            _ => self.odd = None,
        }
        let moved = take_quote(bars, Some(day), last);
        let prev = prev.map(|p| (day, p));
        let rebased = prev.is_some() && prev != self.prev;
        if rebased {
            self.prev = prev;
        }
        moved || rebased
    }
}

impl Default for MemberData {
    fn default() -> Self {
        MemberData {
            bars: None,
            fund: None,
            bars_asked: None,
            fund_asked: None,
            bars_at: None,
            fund_at: None,
            fund_price: f64::NAN,
            hist: 0,
            stamp: 0,
            market: None,
            late: 0,
            prev: None,
            odd: None,
        }
    }
}

/// Whether something asked for at `asked` should be asked for again: once
/// a day when the last answer was good, else after a quarter of an hour.
fn due(asked: Option<(Instant, jiff::civil::Date)>, ok: bool, retry: Duration, today: jiff::civil::Date) -> bool {
    match asked {
        None => true,
        Some((at, day)) if ok => day != today || at.elapsed() >= Duration::from_secs(24 * 3600),
        Some((at, _)) => at.elapsed() >= retry,
    }
}

/// Whether an error says the symbol has no prices any more, rather than
/// that they couldn't be had just now.
fn gone(e: &str) -> bool {
    e.contains("(404)") || e.contains(opentern_data::provider::GONE)
}

/// Members whose prices are gone for good: the index does without them. One
/// that only failed to load isn't, or a dropped connection would change the
/// index's members and weights, and save that.
fn without_prices(data: &HashMap<String, MemberData>) -> BTreeSet<String> {
    data.iter()
        .filter(|(_, d)| match &d.bars {
            Some(Err(e)) => gone(e),
            Some(Ok(b)) => b.is_empty(),
            None => false,
        })
        .map(|(id, _)| id.clone())
        .collect()
}

/// One member's price measures, kept until its data changes.
#[derive(Default)]
struct MemberCalc {
    stamp: u64,
    hist: u64,
    steps: Option<Steps>,
    values: HashMap<Metric, f64>,
}

/// One index's numbers, kept until its definition or a member's data
/// changes: a live price only redoes today.
struct IndexCalc {
    /// `IndexDef::fingerprint`, and the members' newest `hist` and `stamp`.
    fp: u64,
    hist: u64,
    stamp: u64,
    series: Vec<Bar>,
    steps: Option<Steps>,
    board: Arc<Board>,
}

/// The close at or before `t`.
fn close_at(bars: &[Bar], t: i64) -> f64 {
    crate::screener::close_at(bars, t).unwrap_or(f64::NAN)
}

/// The segment in force at `t`.
fn seg_at(segs: &[Segment], t: i64) -> Option<&Segment> {
    let k = segs.partition_point(|s| s.from <= t);
    segs.get(k.saturating_sub(1))
}

/// The first time from `from` on that every one of `ids` has a bar.
fn first_common(ids: &[String], bars: &HashMap<String, &[Bar]>, from: i64) -> Option<i64> {
    let legs: Vec<&[Bar]> = ids.iter().map(|id| bars.get(id).copied()).collect::<Option<_>>()?;
    let mut t = from;
    loop {
        let next = |b: &&[Bar]| b.get(b.partition_point(|x| x.time < t)).map(|x| x.time);
        let far = legs.iter().map(next).try_fold(i64::MIN, |m, x| Some(m.max(x?)))?;
        if far == t || legs.is_empty() {
            return (!legs.is_empty()).then_some(t);
        }
        t = far;
    }
}

/// The last time before `before` that every one of `ids` has a bar.
fn last_common(ids: &[String], bars: &HashMap<String, &[Bar]>, before: i64) -> Option<i64> {
    let legs: Vec<&[Bar]> = ids.iter().map(|id| bars.get(id).copied()).collect::<Option<_>>()?;
    if legs.is_empty() {
        return None;
    }
    let mut end = before;
    loop {
        let last = |b: &&[Bar]| Some(b[b.partition_point(|x| x.time < end).checked_sub(1)?].time);
        let near = legs.iter().map(last).try_fold(i64::MAX, |m, x| Some(m.min(x?)))?;
        if legs.iter().all(|b| b.binary_search_by_key(&near, |x| x.time).is_ok()) {
            return Some(near);
        }
        // (Whoever lacks that day steps further back.)
        end = near + 1;
    }
}

/// Units so `Σ units × price` is `level` at `prices`: share counts for cap
/// weights, else 1 ÷ price (equal). Also says whether cap weights had to
/// fall back to equal (a member with no share count).
fn units_for(prices: &[f64], shares: &[f64], weighting: Weighting, level: f64) -> Option<(Vec<f64>, bool)> {
    if prices.iter().any(|p| !p.is_finite() || *p <= 0.0) {
        return None;
    }
    let caps = weighting != Weighting::Equal;
    let have = shares.iter().all(|s| s.is_finite() && *s > 0.0);
    let raw: Vec<f64> = if caps && have {
        shares.to_vec()
    } else {
        prices.iter().map(|p| 1.0 / p).collect()
    };
    let total: f64 = raw.iter().zip(prices).map(|(u, p)| u * p).sum();
    (total > 0.0).then(|| (raw.iter().map(|u| u * level / total).collect(), caps && !have))
}

/// The share count a weighting uses.
fn shares_for(w: Weighting, f: Option<&Fundamentals>) -> f64 {
    match (w, f) {
        (Weighting::Equal, _) | (_, None) => f64::NAN,
        (Weighting::MarketCap, Some(f)) => f.shares,
        // No float figure: all shares, rather than dropping to equal.
        (Weighting::FreeFloat, Some(f)) => {
            if f.float_shares.is_finite() {
                f.float_shares
            } else {
                f.shares
            }
        }
    }
}

/// The most recent NSE rebalance date (1 April, 1 October, UTC midnight)
/// after `after` and at or before `now`.
fn rebalance_due(after: i64, now: i64) -> Option<i64> {
    let year = |ms: i64| {
        jiff::Timestamp::from_millisecond(ms)
            .map(|t| t.to_zoned(jiff::tz::TimeZone::UTC).year())
            .unwrap_or(1970)
    };
    let mut best = None;
    for y in year(after.max(0))..=year(now) {
        for m in [4, 10] {
            let Ok(z) = jiff::civil::date(y, m, 1).to_zoned(jiff::tz::TimeZone::UTC) else {
                continue;
            };
            let d = z.timestamp().as_millisecond();
            if d > after && d <= now {
                best = Some(d);
            }
        }
    }
    best
}

/// Rescales a segment's units where a past price changed under it (a
/// split adjusted in after the fact). True if anything changed.
fn adjust_for_splits(seg: &mut Segment, bars: &HashMap<String, &[Bar]>) -> bool {
    let mut changed = false;
    if seg.anchors.len() != seg.members.len() {
        // Older saves: take today's view of the anchor prices.
        let now: Vec<f64> = seg
            .members
            .iter()
            .map(|id| bars.get(id).map_or(f64::NAN, |b| close_at(b, seg.anchor_time)))
            .collect();
        if now.iter().all(|p| p.is_finite()) {
            seg.anchors = now;
            changed = true;
        }
        return changed;
    }
    for (k, id) in seg.members.iter().enumerate() {
        let Some(b) = bars.get(id) else { continue };
        // Only when the bars reach back to the anchor.
        if b.first().is_none_or(|x| x.time > seg.anchor_time) {
            continue;
        }
        let now = close_at(b, seg.anchor_time);
        let then = seg.anchors[k];
        if now.is_finite() && now > 0.0 && then.is_finite() && (then / now - 1.0).abs() > SPLIT_TOLERANCE {
            seg.units[k] *= then / now;
            seg.anchors[k] = now;
            changed = true;
        }
    }
    changed
}

/// The index's daily bars from its members' bars, each day on the segment
/// in force. A member with no bar on a day another member traded counts at
/// its last close (as the hub's chart of it); a day comes in once every
/// member of its segment has a first price.
fn index_series(segs: &[Segment], bars: &HashMap<String, &[Bar]>) -> Vec<Bar> {
    // Not while a member it holds today is loading: it would end years ago.
    if !segs
        .last()
        .is_some_and(|s| s.members.iter().all(|m| bars.contains_key(m)))
    {
        return Vec::new();
    }
    index_series_from(segs, bars, Vec::new(), i64::MIN)
}

/// [`index_series`] with the days before `from` taken from `kept` (worked
/// out earlier from closes that haven't changed since): only the rest is
/// worked out. Each member's bars are walked once, front to back.
fn index_series_from(segs: &[Segment], bars: &HashMap<String, &[Bar]>, mut kept: Vec<Bar>, from: i64) -> Vec<Bar> {
    kept.truncate(kept.partition_point(|b| b.time < from));
    let mut times: Vec<i64> = Vec::new();
    for s in segs {
        for id in &s.members {
            if let Some(b) = bars.get(id) {
                let k = b.partition_point(|x| x.time < from);
                times.extend(b[k..].iter().map(|x| x.time));
            }
        }
    }
    // (Stable: it joins the members' runs, each already in order.)
    times.sort();
    times.dedup();
    let mut out = kept;
    let mut k = 0;
    while k < times.len() {
        let t0 = times[k];
        let si = segs.partition_point(|s| s.from <= t0);
        let Some(s) = si.checked_sub(1).and_then(|i| segs.get(i)) else {
            // Before the first segment: nothing to value.
            k += 1;
            continue;
        };
        // The days this segment covers.
        let until = segs.get(si).map_or(i64::MAX, |n| n.from);
        let end = k + times[k..].partition_point(|t| *t < until);
        let legs: Option<Vec<(&[Bar], f64)>> = s
            .members
            .iter()
            .zip(&s.units)
            .map(|(id, u)| bars.get(id).map(|b| (*b, *u)))
            .collect();
        let Some(legs) = legs else {
            k = end;
            continue;
        };
        // Each leg's next bar at or after the first day.
        let mut at: Vec<usize> = legs.iter().map(|(b, _)| b.partition_point(|x| x.time < t0)).collect();
        for &t in &times[k..end] {
            let (mut o, mut h, mut l, mut c) = (0.0, 0.0, 0.0, 0.0);
            let mut all = true;
            let mut traded = false;
            for ((b, u), i) in legs.iter().zip(at.iter_mut()) {
                while *i < b.len() && b[*i].time < t {
                    *i += 1;
                }
                if *i < b.len() && b[*i].time == t {
                    let x = &b[*i];
                    traded = true;
                    o += u * x.open;
                    h += u * x.high;
                    l += u * x.low;
                    c += u * x.close;
                } else if *i > 0 {
                    let p = b[*i - 1].close;
                    o += u * p;
                    h += u * p;
                    l += u * p;
                    c += u * p;
                } else {
                    all = false;
                }
            }
            if all && traded {
                out.push(Bar {
                    time: t,
                    open: o,
                    high: h.max(o).max(c),
                    low: l.min(o).min(c),
                    close: c,
                    quote_volume: None,
                    volume: 0.0,
                });
            }
        }
        k = end;
    }
    out
}

/// The index's level at the close of `t` on its segments.
fn level_at(segs: &[Segment], bars: &HashMap<String, &[Bar]>, t: i64) -> f64 {
    let Some(s) = seg_at(segs, t) else { return f64::NAN };
    s.members
        .iter()
        .zip(&s.units)
        .map(|(id, u)| u * bars.get(id).map_or(f64::NAN, |b| close_at(b, t)))
        .sum()
}

/// Where new weights take over from `segs`' last ones: they start on
/// `start` (the first day after `after` that every one of `next` has a
/// bar) and are set at `anchor`, the last day before `start` that the old
/// weights gave the index a value, so no day's move is dropped or counted
/// twice. Also the level there and `next`'s closes then. `None` until
/// there's such a day with a price for every one of `next`.
fn link(
    segs: &[Segment],
    bars: &HashMap<String, &[Bar]>,
    next: &[String],
    after: i64,
) -> Option<(i64, i64, f64, Vec<f64>)> {
    let old = &segs.last()?.members;
    let mut from = after.checked_add(1)?;
    loop {
        let start = first_common(next, bars, from)?;
        from = start + 1;
        let Some(anchor) = last_common(old, bars, start) else {
            continue;
        };
        let level = level_at(segs, bars, anchor);
        let prices: Vec<f64> = next.iter().map(|id| close_at(bars[id], anchor)).collect();
        if level.is_finite() && level > 0.0 && prices.iter().all(|p| p.is_finite() && *p > 0.0) {
            return Some((start, anchor, level, prices));
        }
    }
}

/// An index's segments from scratch, chain-linked as NSE adds a stock:
/// it starts on the oldest member's first day, and each other member
/// joins the day after its first close, weights worked out again so the
/// level carries on unbroken. Also says whether cap weights fell back to
/// equal. `None` until the numbers are there.
fn chain(
    def: &IndexDef,
    ids: &[String],
    bars: &HashMap<String, &[Bar]>,
    shares: &HashMap<String, f64>,
    now: i64,
) -> Option<(Vec<Segment>, bool)> {
    let first = |id: &String| bars.get(id).and_then(|b| b.first()).map(|b| b.time);
    let firsts: Vec<i64> = ids.iter().map(first).collect::<Option<_>>()?;
    let t0 = *firsts.iter().min()?;
    let mut members: Vec<String> = ids
        .iter()
        .zip(&firsts)
        .filter(|(_, t)| **t <= t0)
        .map(|(id, _)| id.clone())
        .collect();
    let share_of = |ms: &[String]| -> Vec<f64> { ms.iter().map(|id| shares[id]).collect() };
    let base_time = first_common(&members, bars, i64::MIN)?;
    let p0: Vec<f64> = members.iter().map(|id| close_at(bars[id], base_time)).collect();
    let (units, mut fb) = units_for(&p0, &share_of(&members), def.weighting, def.base)?;
    let mut segs = vec![Segment {
        from: i64::MIN,
        members: members.clone(),
        units,
        anchor_time: base_time,
        anchors: p0,
        made: now,
    }];
    // Later listings, oldest first; stocks that list on one day join together.
    let mut joins: Vec<i64> = firsts.iter().copied().filter(|t| *t > t0).collect();
    joins.sort_unstable();
    joins.dedup();
    for at in joins {
        let joining: Vec<String> = ids
            .iter()
            .zip(&firsts)
            .filter(|(_, t)| **t == at)
            .map(|(id, _)| id.clone())
            .collect();
        let next: Vec<String> = members.iter().chain(&joining).cloned().collect();
        // Their first close sets the weights; they count from the day after.
        let Some((start, anchor, level, prices)) = link(&segs, bars, &next, at) else {
            // Listed today: the next day's data adds it (a regroup).
            break;
        };
        let (units, f) = units_for(&prices, &share_of(&next), def.weighting, level)?;
        fb |= f;
        segs.push(Segment {
            from: start,
            members: next.clone(),
            units,
            anchor_time: anchor,
            anchors: prices,
            made: now,
        });
        members = next;
    }
    Some((segs, fb))
}

/// Works out an index's weights as far as its data allows: the first
/// segment (base 1000), a due rebalance or pending edit (a new segment,
/// level kept), and split rescaling. True if `def` changed.
/// `funds` holds every member whose fundamentals answered (`None`: an error).
fn settle(
    def: &mut IndexDef,
    bars: &HashMap<String, &[Bar]>,
    funds: &HashMap<String, Option<&Fundamentals>>,
    failed: &BTreeSet<String>,
    now: i64,
) -> bool {
    let mut changed = false;
    for s in &mut def.segments {
        changed |= adjust_for_splits(s, bars);
    }
    // A member whose prices can't be had (a renamed or delisted ticker) is
    // left out, rather than holding the whole index back.
    let ids: Vec<String> = def
        .members
        .iter()
        .map(|m| m.id.clone())
        .filter(|id| !failed.contains(id) && def.includes(id))
        .collect();
    if ids.is_empty() || ids.iter().any(|id| !bars.contains_key(id)) {
        return changed;
    }
    let due = def.segments.last().and_then(|s| rebalance_due(s.made, now));
    // Weights held in a member that's gone for good can't be valued any
    // more, and the whole index with them: it's worked out again without it.
    let lost = |id: &String| failed.contains(id) && !bars.contains_key(id);
    let lost = def.segments.last().is_some_and(|s| s.members.iter().any(lost));
    // Members in and out of the index changed (one came back, or failed).
    let regrouped = def.segments.last().is_some_and(|s| {
        let now: HashSet<&String> = ids.iter().collect();
        s.members.len() != ids.len() || !s.members.iter().all(|m| now.contains(m))
    });
    let fund = |id: &str| funds.get(id).copied().flatten();
    // Caps in different currencies count at their worth in the first one's.
    // An index weighted before that was so gets new weights, its level kept.
    let used = def.currencies(fund);
    let mixed = def.weighting != Weighting::Equal && used.iter().any(|c| *c != used[0]);
    let reweigh = mixed && !def.exchanged;
    if !(def.segments.is_empty() || lost || def.pending || regrouped || due.is_some() || reweigh) {
        return changed;
    }
    // Shares, once every member's fundamentals have answered (cap weights).
    if def.weighting != Weighting::Equal && ids.iter().any(|id| !funds.contains_key(id)) {
        return changed;
    }
    let mut shares: Vec<f64> = ids.iter().map(|id| shares_for(def.weighting, fund(id))).collect();
    if mixed {
        let pairs: Vec<String> = used.iter().filter_map(|c| Some(usd_pair(c)?.0)).collect();
        // (A rate that can't be had leaves its members without a cap.)
        if pairs.iter().any(|p| !bars.contains_key(p) && !failed.contains(p)) {
            return changed;
        }
        let price = |p: &str| Some(bars.get(p)?.last()?.close);
        let worth: HashMap<&str, f64> = def
            .members
            .iter()
            .map(|m| (m.id.as_str(), exchange(currency(m, fund(&m.id)), used[0], price)))
            .collect();
        for (n, id) in shares.iter_mut().zip(&ids) {
            *n *= worth[id.as_str()];
        }
    }
    if first_common(&ids, bars, i64::MIN).is_none() {
        return changed;
    }
    if lost {
        def.segments.clear();
        changed = true;
    }
    if def.segments.is_empty() {
        let share: HashMap<String, f64> = ids.iter().cloned().zip(shares.iter().copied()).collect();
        if let Some((segs, fb)) = chain(def, &ids, bars, &share, now) {
            def.segments = segs;
            def.equal_fallback = fb;
            def.pending = false;
            def.exchanged = mixed;
            changed = true;
        }
        return changed;
    }
    // The new weights start on `start`; they're set at the last close the
    // old weights valued, where their level is kept (`link`).
    let start = match due {
        Some(d) if !def.pending => first_common(&ids, bars, d),
        _ => last_common(&ids, bars, i64::MAX),
    };
    let Some(start) = start else { return changed };
    // Re-editing on the day a segment started replaces that segment.
    while def.segments.len() > 1 && def.segments.last().is_some_and(|s| s.from >= start) {
        def.segments.pop();
    }
    let Some((start, anchor, level, prices)) = link(&def.segments, bars, &ids, start - 1) else {
        return changed;
    };
    let Some((units, fb)) = units_for(&prices, &shares, def.weighting, level) else {
        return changed;
    };
    def.segments.push(Segment {
        from: start,
        members: ids,
        units,
        anchor_time: anchor,
        anchors: prices,
        made: now,
    });
    def.equal_fallback = fb;
    def.pending = false;
    def.exchanged = mixed;
    true
}

/// Yahoo's gaps cleaned up: it reports 0 for margins it doesn't have
/// (banks have no gross or EBITDA margin), and ratios on near-zero
/// earnings run to nonsense. Those become "no value".
fn clean(f: &Fundamentals) -> Fundamentals {
    let mut g = f.clone();
    let nan = f64::NAN;
    if g.gross_margin == 0.0 {
        g.gross_margin = nan;
    }
    if g.ebitda_margin == 0.0 {
        g.ebitda_margin = nan;
    }
    if g.ebit_margin == 0.0 && g.pat_margin == 0.0 {
        g.ebit_margin = nan;
    }
    if g.ebitda == 0.0 || g.ebitda_margin.is_nan() {
        g.ebitda = nan;
    }
    if g.revenue <= 0.0 {
        g.revenue = nan;
    }
    if !(g.ev_ebitda > 0.0 && g.ev_ebitda <= 200.0) {
        g.ev_ebitda = nan;
    }
    if g.pe.abs() > 1000.0 {
        g.pe = nan;
    }
    g
}

/// The index's fundamentals from its members': totals over totals, and
/// margins weighted by revenue.
/// Each company counts for the part of it the index holds (`h`: units ÷
/// shares outstanding), as NSE works out an index's P/E from free-float
/// caps and earnings; an equal-weight index holds a different slice of
/// each.
fn index_fundamentals(funds: &[(Fundamentals, f64)], out: &mut HashMap<Metric, f64>) {
    let sum = |f: &dyn Fn(&Fundamentals) -> (f64, f64)| {
        let (mut a, mut b, mut n) = (0.0, 0.0, 0);
        for (x, h) in funds {
            let (p, q) = f(x);
            if p.is_finite() && q.is_finite() && h.is_finite() && *h > 0.0 {
                a += p * h;
                b += q * h;
                n += 1;
            }
        }
        if n > 0 && b != 0.0 { a / b } else { f64::NAN }
    };
    // Earnings as the members' own P/E has them (so a one-stock index reads
    // its stock's P/E); net income for loss-makers, which have no P/E.
    let earnings = |f: &Fundamentals| {
        if f.pe.is_finite() && f.pe != 0.0 {
            f.market_cap / f.pe
        } else {
            f.net_income
        }
    };
    out.insert(Metric::Pe, sum(&|f| (f.market_cap, earnings(f))));
    out.insert(Metric::EvEbitda, sum(&|f| (f.enterprise_value, f.ebitda)));
    let g = sum(&|f| (f.revenue, f.revenue / (1.0 + f.revenue_growth)));
    out.insert(Metric::RevGrowth, (g - 1.0) * 100.0);
    for (m, get) in [
        (
            Metric::GrossMargin,
            (|f: &Fundamentals| f.gross_margin) as fn(&Fundamentals) -> f64,
        ),
        (Metric::EbitdaMargin, |f| f.ebitda_margin),
        (Metric::EbitMargin, |f| f.ebit_margin),
        (Metric::PatMargin, |f| f.pat_margin),
    ] {
        out.insert(m, sum(&|f| (get(f) * f.revenue, f.revenue)) * 100.0);
    }
}

fn member_fundamentals(f: &Fundamentals, out: &mut HashMap<Metric, f64>) {
    out.insert(Metric::Pe, f.pe);
    out.insert(Metric::EvEbitda, f.ev_ebitda);
    out.insert(Metric::RevGrowth, f.revenue_growth * 100.0);
    out.insert(Metric::GrossMargin, f.gross_margin * 100.0);
    out.insert(Metric::EbitdaMargin, f.ebitda_margin * 100.0);
    out.insert(Metric::EbitMargin, f.ebit_margin * 100.0);
    out.insert(Metric::PatMargin, f.pat_margin * 100.0);
}

/// One row of the board.
#[derive(Clone, Debug)]
pub struct BoardRow {
    pub symbol: Symbol,
    /// Ticked: counts in the index.
    pub included: bool,
    /// Its prices: first and last bar, and whether there may be older
    /// ones than were fetched.
    pub history: Option<(i64, i64, bool)>,
    pub weight: f64,
    pub price: f64,
    pub change: f64,
    pub market_cap: f64,
    pub values: HashMap<Metric, f64>,
    pub error: Option<String>,
}

/// Everything the board shows for one index, worked out when data changes.
#[derive(Clone, Debug, Default)]
pub struct Board {
    pub rows: Vec<BoardRow>,
    pub index: HashMap<Metric, f64>,
    pub value: f64,
    pub change: f64,
    /// The members' market caps together (sizes indices in Compare's map).
    pub total_cap: f64,
    /// Members still loading.
    pub waiting: usize,
    /// The index's own first and last day.
    pub history: Option<(i64, i64, bool)>,
}

/// A company's numbers at today's price: market cap, P/E and EV/EBITDA
/// move with it from the price when they were downloaded (`then`), as
/// the earnings, EBITDA and debt behind them don't. Left as downloaded
/// when either price is missing or the move is implausible.
fn at_price(f: &Fundamentals, then: f64, now: f64) -> Fundamentals {
    let mut g = f.clone();
    let k = now / then;
    if !(k.is_finite() && k > 0.5 && k < 2.0) {
        return g;
    }
    g.market_cap = f.market_cap * k;
    g.pe = f.pe * k;
    if f.enterprise_value.is_finite() && f.market_cap.is_finite() && f.enterprise_value != 0.0 {
        g.enterprise_value = f.enterprise_value + (g.market_cap - f.market_cap);
        g.ev_ebitda = f.ev_ebitda * g.enterprise_value / f.enterprise_value;
    }
    g
}

/// A company's figures in the index's currency, to add them up.
fn in_currency(mut f: Fundamentals, m: &Symbol, base: &str, price: impl Fn(&str) -> Option<f64>) -> Fundamentals {
    let k = exchange(currency(m, Some(&f)), base, price);
    if k != 1.0 {
        for v in [
            &mut f.market_cap,
            &mut f.enterprise_value,
            &mut f.ebitda,
            &mut f.revenue,
            &mut f.net_income,
        ] {
            *v *= k;
        }
    }
    f
}

/// Everything the board shows for `def`: members' rows from their kept
/// measures (`calc`), live prices and day changes as the watchlist shows
/// them, and the index's own numbers from `series`.
fn board_for(
    def: &IndexDef,
    data: &HashMap<String, MemberData>,
    calc: &HashMap<String, MemberCalc>,
    series: &[Bar],
    steps: &mut Option<Steps>,
) -> Board {
    let mut board = Board {
        value: f64::NAN,
        change: f64::NAN,
        ..Default::default()
    };
    let mut funds: Vec<(Fundamentals, f64)> = Vec::new();
    let current = def.segments.last();
    let mut caps = Vec::new();
    let fund = |id: &str| data.get(id)?.fund.as_ref()?.as_ref().ok();
    let base = def.currencies(fund).first().copied().unwrap_or_default();
    let rate = |pair: &str| Some(data.get(pair)?.days()?.last()?.close);
    for m in &def.members {
        let d = data.get(&m.id);
        let included = def.includes(&m.id);
        let mut row = BoardRow {
            symbol: m.clone(),
            included,
            history: None,
            weight: f64::NAN,
            price: f64::NAN,
            change: f64::NAN,
            market_cap: f64::NAN,
            values: HashMap::new(),
            error: None,
        };
        match d.and_then(|d| d.bars.as_ref()) {
            Some(Ok(b)) if !b.is_empty() => {
                let n = b.len();
                row.history = Some((b[0].time, b[n - 1].time, n >= BARS));
                row.price = b[n - 1].close;
                row.change = d.map_or(f64::NAN, MemberData::change);
                if let Some(c) = calc.get(&m.id) {
                    row.values = c.values.clone();
                }
                if let Some(s) = current
                    && let Some(k) = s.members.iter().position(|x| *x == m.id)
                {
                    caps.push((board.rows.len(), s.units[k] * row.price));
                }
            }
            Some(Ok(_)) => row.error = Some(nt!("No prices came back.").into()),
            Some(Err(e)) => {
                row.error = Some(if gone(e) {
                    nt!("No prices: the ticker may have been renamed or delisted. Left out of the index.").into()
                } else {
                    e.clone()
                })
            }
            None => board.waiting += 1,
        }
        match d.and_then(|d| d.fund.as_ref()) {
            Some(Ok(f)) => {
                // (The price Yahoo's figures go with; else ours back then.)
                let then = Some(f.price).filter(|p| *p > 0.0);
                let then = then.or(d.map(|d| d.fund_price)).unwrap_or(f64::NAN);
                let f = clean(&at_price(f, then, row.price));
                member_fundamentals(&f, &mut row.values);
                row.market_cap = f.market_cap;
                // The part of the company the index holds today.
                let held = current
                    .and_then(|s| s.members.iter().position(|x| *x == m.id).map(|k| s.units[k]))
                    .map_or(f64::NAN, |u| u / f.shares);
                if included && current.is_some_and(|s| s.members.contains(&m.id)) {
                    funds.push((in_currency(f, m, base, rate), held));
                }
            }
            Some(Err(e)) if row.error.is_none() => row.error = Some(msg!("Fundamentals: {e}")),
            None if d.and_then(|d| d.bars.as_ref()).is_some() => board.waiting += 1,
            _ => {}
        }
        board.rows.push(row);
    }
    // Today's weights: each member's units at today's price.
    let total: f64 = caps.iter().map(|(_, c)| c).sum();
    if total > 0.0 {
        for (k, c) in caps {
            board.rows[k].weight = c / total * 100.0;
        }
    }
    board.total_cap = funds.iter().map(|f| f.0.market_cap).filter(|c| c.is_finite()).sum();
    // A member with no share count: whole companies for all, rather than
    // leaving it out.
    if funds.iter().any(|(_, h)| !(h.is_finite() && *h > 0.0)) {
        for f in &mut funds {
            f.1 = 1.0;
        }
    }
    if def.ready() {
        if let (Some(a), Some(b)) = (series.first(), series.last()) {
            let capped = board
                .rows
                .iter()
                .any(|r| r.history.is_some_and(|h| h.2 && h.0 >= a.time));
            board.history = Some((a.time, b.time, capped));
        }
        if let Some(last) = series.last() {
            board.value = last.close;
            // Against its members' last closes, so its change is theirs
            // by weight. One with nothing on its newest day hasn't moved.
            let before = |id: &String| {
                let d = data.get(id)?;
                let b = d.days()?;
                let k = b.len() - 1;
                let bar = || match b[k].time < last.time {
                    true => Some(b[k].close),
                    false => Some(b[k.checked_sub(1)?].close),
                };
                d.live_prev().or_else(bar)
            };
            let n = series.len();
            let whole = current.and_then(|s| {
                let legs = s.members.iter().zip(&s.units);
                legs.map(|(id, u)| Some(u * before(id)?)).sum::<Option<f64>>()
            });
            let prev = whole.or_else(|| Some(series[n.checked_sub(2)?].close));
            if let Some(p) = prev.filter(|p| *p != 0.0) {
                board.change = (last.close / p - 1.0) * 100.0;
            }
        }
        price_measures(series, steps, &mut board.index);
    }
    index_fundamentals(&funds, &mut board.index);
    board
}

/// A live price on a member's daily bars: it moves today's bar (`today`,
/// dated like daily bars), or starts it when the bars end before today.
/// Whether anything changed.
fn take_quote(bars: &mut Vec<Bar>, today: Option<i64>, last: f64) -> bool {
    let (Some(today), Some(newest)) = (today, bars.last_mut()) else {
        return false;
    };
    if newest.time == today {
        if newest.close == last {
            return false;
        }
        newest.close = last;
        newest.high = newest.high.max(last);
        newest.low = newest.low.min(last);
    } else if newest.time < today {
        bars.push(Bar {
            time: today,
            open: last,
            high: last,
            low: last,
            close: last,
            quote_volume: None,
            volume: 0.0,
        });
    } else {
        return false;
    }
    true
}

/// Every member's bars that arrived.
fn bars_of(data: &HashMap<String, MemberData>) -> HashMap<String, &[Bar]> {
    data.iter()
        .filter_map(|(id, d)| match &d.bars {
            Some(Ok(b)) if !b.is_empty() => Some((id.clone(), b.as_slice())),
            _ => None,
        })
        .collect()
}

/// RSI and the averages stepped through a series' closed days (every bar
/// but the newest), kept so a new live price only adds today's step. Same
/// primitives as the RSI and SMA built-ins, so the numbers are theirs.
#[derive(Clone, Debug)]
struct Steps {
    /// Bars stepped through, and the time of the last of them.
    n: usize,
    last: i64,
    rsi: opentern_series::ta::Rsi,
    sma50: opentern_series::ta::Sma,
    sma200: opentern_series::ta::Sma,
}

impl Steps {
    fn new() -> Steps {
        use opentern_series::ta;
        Steps {
            n: 0,
            last: i64::MIN,
            rsi: ta::Rsi::new(14),
            sma50: ta::Sma::new(50),
            sma200: ta::Sma::new(200),
        }
    }

    /// Steps on through `bars`' closed days. Starts over when the days
    /// already stepped through aren't a prefix of these (new history).
    fn advance(&mut self, bars: &[Bar]) {
        let closed = bars.len().saturating_sub(1);
        let prefix = self.n == 0 || (self.n <= closed && bars[self.n - 1].time == self.last);
        if !prefix {
            *self = Steps::new();
        }
        // RSI sees every day; an average only needs its window (it sums
        // the last `len` values, whatever came before).
        for (i, b) in bars.iter().enumerate().take(closed).skip(self.n) {
            self.rsi.update(b.close);
            if i + 50 >= closed {
                self.sma50.update(b.close);
            }
            if i + 200 >= closed {
                self.sma200.update(b.close);
            }
        }
        self.n = closed;
        self.last = closed.checked_sub(1).map_or(i64::MIN, |k| bars[k].time);
    }
}

/// Price-based measures of one series, its saved steps brought up to date
/// (`steps`: forget them when past closes may have changed).
fn price_measures(bars: &[Bar], steps: &mut Option<Steps>, out: &mut HashMap<Metric, f64>) {
    let Some(last) = bars.last() else { return };
    // Calendar months back from the latest close, as the market overview.
    let then = jiff::Timestamp::from_millisecond(last.time)
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
        .to_zoned(jiff::tz::TimeZone::UTC);
    let first = bars[0].time;
    for (m, months) in [
        (Metric::Ret1M, 1),
        (Metric::Ret3M, 3),
        (Metric::Ret6M, 6),
        (Metric::Ret1Y, 12),
    ] {
        let Ok(cut) = then.checked_sub(jiff::Span::new().months(months)) else {
            continue;
        };
        let cut = cut.timestamp().as_millisecond();
        // History too short to reach back that far.
        if first > cut {
            continue;
        }
        let c = close_at(bars, cut);
        if c.is_finite() && c != 0.0 {
            out.insert(m, (last.close / c - 1.0) * 100.0);
        }
    }
    let st = steps.get_or_insert_with(Steps::new);
    st.advance(bars);
    let mut today = st.clone();
    out.insert(Metric::Rsi, today.rsi.update(last.close));
    for (m, sma) in [(Metric::Sma50, &mut today.sma50), (Metric::Sma200, &mut today.sma200)] {
        let v = sma.update(last.close);
        if v.is_finite() && v != 0.0 {
            out.insert(m, (last.close / v - 1.0) * 100.0);
        }
    }
}

/// A metric's text colour: a move by its direction, any other number plain
/// and bright, a missing one quiet.
fn ink(t: &Theme, m: Metric, v: f64) -> Color32 {
    let flat = m.format(v) == m.format(0.0);
    match v.is_finite() {
        false => t.text3,
        true if !m.signed() || flat => t.text,
        true if v > 0.0 => t.up(),
        true => t.down(),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum View {
    #[default]
    Table,
    Map,
    /// One of `analysis`'s charts.
    Chart(Chart),
}

impl View {
    /// As the chart picker shows it: nothing for the table.
    fn chart(self) -> Option<Chart> {
        match self {
            View::Table => None,
            View::Map => Some(Chart::Map),
            View::Chart(c) => Some(c),
        }
    }

    pub(crate) fn of(c: Option<Chart>) -> View {
        match c {
            None => View::Table,
            Some(Chart::Map) => View::Map,
            Some(c) => View::Chart(c),
        }
    }
}

/// What a click on the board opens.
#[derive(Clone, Debug)]
enum Click {
    Symbol(Symbol),
    Index(String),
    /// A member's tick box (its id).
    Toggle(String),
}

/// One row of a metrics table: a member, or an index (Compare).
struct TRow {
    label: String,
    /// A member's tick box: `Some(ticked)`; `None` for no box.
    included: Option<bool>,
    history: Option<(i64, i64, bool)>,
    symbol: Option<Symbol>,
    click: Option<Click>,
    weight: f64,
    price: f64,
    change: f64,
    values: HashMap<Metric, f64>,
    error: Option<String>,
}

impl TRow {
    fn get(&self, m: Metric) -> f64 {
        self.values.get(&m).copied().unwrap_or(f64::NAN)
    }

    fn of(r: &BoardRow) -> TRow {
        TRow {
            label: r.symbol.ticker().to_string(),
            included: Some(r.included),
            history: r.history,
            symbol: Some(r.symbol.clone()),
            click: Some(Click::Symbol(r.symbol.clone())),
            weight: r.weight,
            price: r.price,
            change: r.change,
            values: r.values.clone(),
            error: r.error.clone(),
        }
    }
}

pub struct Indices {
    pub defs: Vec<IndexDef>,
    /// The index on the board.
    pub open: Option<String>,
    /// Every index side by side instead of one.
    pub compare: bool,
    /// Every index's members on one heatmap, like the market overview.
    pub map: bool,
    /// The map's period, and the index zoomed into.
    pub period: Period,
    pub zoom: Option<String>,
    map_board: Option<(u64, MapBoard)>,
    data: HashMap<String, MemberData>,
    seq: u64,
    pub view: View,
    /// What the charts remember (Valuation's measure, lines turned off).
    pub charts: ChartState,
    /// The chart was opened from All: Esc goes back there.
    pub from_all: bool,
    /// The charts' data per index (or "compare"), on `version`.
    sets: HashMap<String, (u64, Arc<Set>)>,
    /// What colours the treemap.
    pub metric: Metric,
    /// The table's order: a metric (or `None` = weight / name), descending?
    sort: (Option<Metric>, bool),
    /// Bumped on any change (the map of every index is rebuilt on it).
    version: u64,
    /// Hands out `MemberData::hist`/`stamp` values.
    tick: u64,
    /// `version` when every index was last brought up to date.
    refreshed: Option<u64>,
    members: HashMap<String, MemberCalc>,
    calcs: HashMap<String, IndexCalc>,
    /// Put this index on the chart once its weights are worked out.
    pub(crate) chart_when_ready: Option<String>,
    /// "Rebalance now" pressed: which index, and when.
    rebalancing: Option<(String, Instant)>,
    /// The list's search, while it's open (filters the cards by name).
    pub search: Option<String>,
    /// Members' data came in since weights were last worked out.
    unsettled: bool,
    /// When what's missing was last looked for, and whether something
    /// changed since that may leave more to ask for.
    looked: Option<Instant>,
    stirred: bool,
}

/// What the tab shows: which index, and which of its views.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shown {
    open: Option<String>,
    compare: bool,
    map: bool,
    period: String,
    zoom: Option<String>,
    view: View,
    metric: Metric,
    from_all: bool,
}

impl Default for Shown {
    fn default() -> Self {
        Shown {
            open: None,
            compare: false,
            map: false,
            period: Period::Day.label().to_string(),
            zoom: None,
            view: View::default(),
            metric: Metric::Ret1M,
            from_all: false,
        }
    }
}

impl Indices {
    pub(crate) fn shown(&self) -> Shown {
        Shown {
            open: self.open.clone(),
            compare: self.compare,
            map: self.map,
            period: self.period.label().to_string(),
            zoom: self.zoom.clone(),
            view: self.view,
            metric: self.metric,
            from_all: self.from_all,
        }
    }

    pub(crate) fn show(&mut self, s: &Shown) {
        if s.open.as_deref().is_some_and(|t| self.by_ticker(t).is_some()) {
            self.open = s.open.clone();
        }
        (self.compare, self.map, self.zoom) = (s.compare, s.map, s.zoom.clone());
        self.period = Period::from_label(&s.period).unwrap_or(self.period);
        (self.view, self.metric, self.from_all) = (s.view, s.metric, s.from_all);
    }

    pub fn load(store: &opentern_core::Store) -> Indices {
        let mut defs: Vec<IndexDef> = store
            .value(SETTINGS_KEY)
            .and_then(|j| crate::saving::read_each(&j))
            .unwrap_or_default();
        for d in &mut defs {
            d.migrate();
        }
        let ix = Indices {
            open: defs.first().map(|d| d.ticker.clone()),
            compare: false,
            map: false,
            period: Period::Day,
            zoom: None,
            map_board: None,
            defs,
            data: HashMap::new(),
            seq: 0,
            view: View::Table,
            charts: ChartState::default(),
            from_all: false,
            sets: HashMap::new(),
            metric: Metric::Ret1M,
            sort: (None, true),
            version: 0,
            tick: 0,
            refreshed: None,
            members: HashMap::new(),
            calcs: HashMap::new(),
            chart_when_ready: None,
            rebalancing: None,
            search: None,
            unsettled: false,
            looked: None,
            stirred: false,
        };
        ix.register();
        ix
    }

    /// Tells the hub every index's segments.
    fn register(&self) {
        opentern_data::expr::set_customs(
            self.defs
                .iter()
                .filter(|d| d.ready())
                .map(|d| (d.id(), d.hub_segments())),
        );
    }

    /// Every index's logo, by symbol id.
    pub(crate) fn looks(&self) -> HashMap<String, marks::Look> {
        self.defs.iter().map(|d| (d.id(), d.mark.look(&d.name))).collect()
    }

    pub fn by_ticker(&self, t: &str) -> Option<&IndexDef> {
        self.defs.iter().find(|d| d.ticker == t)
    }

    /// Members' bars are being fetched again (`missed_a_close`).
    pub(crate) fn catching_up(&self, def: &IndexDef) -> bool {
        def.members.iter().filter_map(|m| self.data.get(&m.id)).any(|d| {
            d.bars_asked
                .is_some_and(|(t, _)| t.elapsed() < Duration::from_secs(60) && d.bars_at.is_some_and(|a| a < t))
        })
    }

    /// An index's board, brought up to date first (see [`Indices::refresh`]).
    pub(crate) fn board(&mut self, ticker: &str) -> Option<Arc<Board>> {
        self.refresh(Some(ticker));
        self.calcs.get(ticker).map(|c| c.board.clone())
    }

    /// Marks a member's data changed; `history` when its bars were
    /// replaced (its kept steps no longer apply).
    fn touch(&mut self, id: &str, history: bool) {
        self.tick += 1;
        self.version += 1;
        let d = self.data.entry(id.to_string()).or_default();
        d.stamp = self.tick;
        if history {
            d.hist = self.tick;
        }
    }

    /// Brings the numbers of one index (or all) up to date, doing only
    /// what changed: a member's measures when its data changed (RSI and
    /// the averages step on from its closed days), an index's history
    /// from scratch when its definition or a member's history changed,
    /// else only from its newest day on. Indices with work to do are
    /// worked out side by side on every core.
    fn refresh(&mut self, only: Option<&str>) {
        use rayon::prelude::*;
        // Nothing changed since every index was last brought up to date.
        if self.refreshed == Some(self.version) {
            return;
        }
        if only.is_none() {
            self.refreshed = Some(self.version);
        }
        let defs: Vec<&IndexDef> = self
            .defs
            .iter()
            .filter(|d| only.is_none_or(|t| d.ticker == t))
            .collect();
        // Members whose data moved since their measures were worked out.
        let mut ids: Vec<&String> = Vec::new();
        for d in &defs {
            for m in &d.members {
                ids.push(&m.id);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        let mut stale: Vec<(String, MemberCalc)> = ids
            .into_iter()
            .filter_map(|id| {
                let d = self.data.get(id)?;
                let fresh = self.members.get(id).is_some_and(|c| c.stamp == d.stamp);
                (!fresh && matches!(&d.bars, Some(Ok(b)) if !b.is_empty()))
                    .then(|| (id.clone(), self.members.remove(id).unwrap_or_default()))
            })
            .collect();
        let data = &self.data;
        stale.par_iter_mut().for_each(|(id, c)| {
            let d = &data[id.as_str()];
            if c.hist != d.hist {
                c.steps = None;
            }
            c.values.clear();
            if let Some(Ok(b)) = &d.bars {
                price_measures(b, &mut c.steps, &mut c.values);
            }
            (c.stamp, c.hist) = (d.stamp, d.hist);
        });
        self.members.extend(stale);
        // Indices whose definition or members changed.
        let newest = |d: &IndexDef| {
            let last = d.segments.last().map(|s| s.members.as_slice()).unwrap_or_default();
            d.members.iter().map(|m| &m.id).chain(last).fold((0, 0), |(h, s), id| {
                self.data.get(id).map_or((h, s), |x| (h.max(x.hist), s.max(x.stamp)))
            })
        };
        let work: Vec<(&IndexDef, u64, u64, u64)> = defs
            .iter()
            .filter_map(|d| {
                let fp = d.fingerprint();
                let (h, st) = newest(d);
                let fresh = self
                    .calcs
                    .get(&d.ticker)
                    .is_some_and(|c| c.fp == fp && c.hist == h && c.stamp == st);
                (!fresh).then_some((*d, fp, h, st))
            })
            .collect();
        if work.is_empty() {
            return;
        }
        let mut prev: Vec<Option<IndexCalc>> = work.iter().map(|w| self.calcs.remove(&w.0.ticker)).collect();
        let bars = bars_of(&self.data);
        let calc = &self.members;
        let done: Vec<(String, IndexCalc)> = work
            .par_iter()
            .zip(prev.par_iter_mut())
            .map(|(&(def, fp, h, st), old)| {
                let (series, mut steps) = match old.take() {
                    // Only live prices moved: closed days stand.
                    Some(o) if o.fp == fp && o.hist == h => {
                        let from = o.series.last().map_or(i64::MIN, |b| b.time);
                        (index_series_from(&def.segments, &bars, o.series, from), o.steps)
                    }
                    _ => (
                        if def.ready() {
                            index_series(&def.segments, &bars)
                        } else {
                            Vec::new()
                        },
                        None,
                    ),
                };
                let board = board_for(def, data, calc, &series, &mut steps);
                (
                    def.ticker.clone(),
                    IndexCalc {
                        fp,
                        hist: h,
                        stamp: st,
                        series,
                        steps,
                        board: Arc::new(board),
                    },
                )
            })
            .collect();
        self.calcs.extend(done);
    }
}

/// Every index's members as one market-overview board: an index per
/// sector, each sized by its members' market caps together (equal when
/// one is missing), its members by their weight in it.
#[derive(Clone)]
pub(crate) struct MapBoard {
    pub board: opentern_data::overview::Board,
    /// Each member's weight in its index, in percent.
    pub weights: Vec<f64>,
    /// Each index's own change per period, by its name on the map.
    pub changes: HashMap<String, [f64; opentern_data::overview::PERIODS]>,
    waiting: bool,
}

impl Indices {
    /// The members' market caps together, in dollars when the indices are
    /// in different currencies.
    fn whole_cap(&self, def: &IndexDef) -> f64 {
        let fund = |id: &str| self.data.get(id)?.fund.as_ref()?.as_ref().ok();
        let base = |d| IndexDef::currencies(d, fund).first().copied().unwrap_or_default();
        let cap = self.calcs.get(&def.ticker).map_or(f64::NAN, |c| c.board.total_cap);
        if self.defs.iter().all(|d| base(d) == base(def)) {
            return cap;
        }
        cap * exchange(base(def), "USD", |p| Some(self.data.get(p)?.days()?.last()?.close))
    }

    pub(crate) fn map_board(&mut self) -> MapBoard {
        if let Some((v, b)) = &self.map_board
            && *v == self.version
        {
            return b.clone();
        }
        use opentern_data::overview::{self as ov, Member, Sizing};
        self.refresh(None);
        let now_s = jiff::Timestamp::now().as_second();
        // Changes per period need about a year back (1Y, YTD), not the
        // whole history; the day's change is the watchlist's when there's
        // a quote.
        let changes_of = |bars: &[Bar], day: Option<f64>| {
            let from = bars
                .partition_point(|b| b.time < (now_s - 400 * 86_400) * 1000)
                .saturating_sub(1);
            let tail = &bars[from..];
            let times: Vec<i64> = tail.iter().map(|b| b.time.div_euclid(1000)).collect();
            let closes: Vec<f64> = tail.iter().map(|b| b.close).collect();
            let last = tail.last().map_or(f64::NAN, |b| b.close);
            ov::changes(&times, &closes, last, day, now_s)
        };
        let mut out = MapBoard {
            board: ov::Board {
                market: ov::Market::Us,
                members: Vec::new(),
                sizing: Sizing::MarketCap,
                source: String::new(),
                currency: "USD".into(),
                at: now_s * 1000,
            },
            weights: Vec::new(),
            changes: HashMap::new(),
            waiting: false,
        };
        let mut groups = Vec::new();
        let mut names: Vec<String> = Vec::new();
        for def in &self.defs {
            let Some(c) = self.calcs.get(&def.ticker) else { continue };
            out.waiting |= c.board.waiting > 0 || def.pending;
            // Two indices of one name stay apart.
            let mut name = def.name.clone();
            if names.contains(&name) {
                name = format!("{name} ({})", def.ticker);
            }
            names.push(name.clone());
            if def.ready() && !c.series.is_empty() {
                let day = Some(c.board.change).filter(|c| c.is_finite());
                out.changes.insert(name.clone(), changes_of(&c.series, day));
            }
            groups.push((name, c.board.clone(), self.whole_cap(def)));
        }
        let all_caps = groups.iter().all(|g| g.2 > 0.0);
        let mut india = 0;
        for (name, b, cap) in &groups {
            let size = if all_caps { *cap } else { 1.0 };
            for r in &b.rows {
                if !(r.included && r.weight.is_finite() && r.weight > 0.0) {
                    continue;
                }
                let Some(d) = self.data.get(&r.symbol.id) else { continue };
                let Some(bars) = d.days() else { continue };
                if r.symbol.id.starts_with("NSE:") || r.symbol.id.starts_with("BSE:") {
                    india += 1;
                }
                let from = bars.len().saturating_sub(66);
                let day = d.live_prev().map(|_| r.change).filter(|c| c.is_finite());
                out.board.members.push(Member {
                    symbol: r.symbol.clone(),
                    name: r.symbol.description.clone(),
                    sector: name.clone(),
                    industry: String::new(),
                    cap: size * r.weight / 100.0,
                    price: r.price,
                    change: changes_of(bars, day),
                    closes: bars[from..].iter().map(|b| b.close as f32).collect(),
                    history: Default::default(),
                    key: String::new(),
                    ext: None,
                });
                out.weights.push(r.weight);
            }
        }
        let n = out.board.members.len();
        (out.board.market, out.board.currency) = if india * 2 > n {
            (ov::Market::India, "INR".into())
        } else {
            (ov::Market::Us, "USD".into())
        };
        self.map_board = Some((self.version, out.clone()));
        out
    }
}

/// Daily closes over about the last 13 months (one a day, at its bar's
/// time in Unix seconds), for the charts.
fn chart_history(bars: &[Bar], now: i64) -> Vec<(i64, f64)> {
    let from = bars.partition_point(|b| b.time.div_euclid(1000) < now - 400 * 86_400);
    let mut out: Vec<(i64, f64)> = Vec::with_capacity(bars.len() - from);
    for b in &bars[from..] {
        let t = b.time.div_euclid(1000);
        if !(b.close.is_finite() && b.close > 0.0) {
            continue;
        }
        match out.last_mut() {
            Some(l) if l.0.div_euclid(86_400) == t.div_euclid(86_400) => l.1 = b.close,
            _ => out.push((t, b.close)),
        }
    }
    out
}

impl Indices {
    /// One index's members (and the index itself) for the charts.
    pub(crate) fn index_set(&mut self, ticker: &str) -> Option<Arc<Set>> {
        if let Some((v, s)) = self.sets.get(ticker)
            && *v == self.version
        {
            return Some(s.clone());
        }
        let def = self.by_ticker(ticker)?.clone();
        let c = self.calcs.get(ticker)?;
        let today = analysis::now();
        let mut items = Vec::new();
        for r in &c.board.rows {
            if !(r.included && r.weight.is_finite() && r.weight > 0.0) {
                continue;
            }
            let Some(d) = self.data.get(&r.symbol.id) else { continue };
            let Some(bars) = d.days() else { continue };
            let history = chart_history(bars, today);
            let mut change = analysis::changes_of(&history, history.last().map_or(today, |l| l.0));
            // The day's change as the board shows it, with a live quote.
            if d.live_prev().is_some() && r.change.is_finite() {
                change[Period::Day.index()] = r.change;
            }
            items.push(Item {
                key: r.symbol.id.clone(),
                name: r.symbol.ticker().to_string(),
                size: r.weight,
                size_text: format!("{:.1}%", r.weight),
                change,
                history,
                values: r.values.clone(),
                start: None,
                lines: None,
            });
        }
        items.sort_by(|a, b| b.size.total_cmp(&a.size));
        let history = chart_history(&c.series, today);
        let mut change = analysis::changes_of(&history, history.last().map_or(today, |l| l.0));
        if c.board.change.is_finite() {
            change[Period::Day.index()] = c.board.change;
        }
        let bench = Item {
            key: def.ticker.clone(),
            name: def.name.clone(),
            size: f64::NAN,
            size_text: String::new(),
            change,
            history,
            values: c.board.index.clone(),
            start: None,
            lines: None,
        };
        let set = Arc::new(Set {
            id: format!("index:{ticker}"),
            items,
            bench: (bench.history.len() > 1).then_some(bench),
            parts: true,
            size_label: nt!("Weight"),
            from_last: true,
        });
        self.sets.insert(ticker.to_string(), (self.version, set.clone()));
        Some(set)
    }

    /// Every index, for Compare's charts.
    pub(crate) fn compare_set(&mut self) -> Arc<Set> {
        const KEY: &str = "\u{0}compare";
        if let Some((v, s)) = self.sets.get(KEY)
            && *v == self.version
        {
            return s.clone();
        }
        let today = analysis::now();
        let mut items = Vec::new();
        for d in &self.defs {
            let Some(c) = self.calcs.get(&d.ticker) else { continue };
            if !d.ready() || c.series.len() < 2 {
                continue;
            }
            let history = chart_history(&c.series, today);
            let mut change = analysis::changes_of(&history, history.last().map_or(today, |l| l.0));
            if c.board.change.is_finite() {
                change[Period::Day.index()] = c.board.change;
            }
            let cap = self.whole_cap(d);
            items.push(Item {
                key: d.ticker.clone(),
                name: d.name.clone(),
                size: cap,
                size_text: if cap.is_finite() && cap > 0.0 {
                    crate::format::compact(cap)
                } else {
                    String::new()
                },
                change,
                history,
                values: c.board.index.clone(),
                start: None,
                lines: None,
            });
        }
        items.sort_by(|a, b| match (a.size.is_finite(), b.size.is_finite()) {
            (true, true) => b.size.total_cmp(&a.size),
            (x, y) => y.cmp(&x),
        });
        let set = Arc::new(Set {
            id: "compare".into(),
            items,
            bench: None,
            parts: false,
            size_label: nt!("Market cap"),
            from_last: true,
        });
        self.sets.insert(KEY.to_string(), (self.version, set.clone()));
        set
    }
}

struct IndexRow {
    symbol: Symbol,
    ticker: String,
    name: String,
    members: usize,
    ready: bool,
}

impl App {
    pub(crate) fn index_board(&mut self, ticker: &str) -> Option<Arc<Board>> {
        self.indices.board(ticker)
    }

    pub(crate) fn indices_map_board(&mut self) -> MapBoard {
        self.indices.map_board()
    }
}

impl App {
    fn index_def(&self) -> Option<&IndexDef> {
        let t = self.indices.open.as_ref()?;
        self.indices.by_ticker(t)
    }

    pub(crate) fn write_indices(&mut self) {
        let result = serde_json::to_string(&self.indices.defs)
            .map_err(|e| e.to_string())
            .and_then(|j| self.store.set_value(SETTINGS_KEY, &j).map_err(|e| e.to_string()));
        self.saving(crate::saving::Unsaved::Indices, result);
    }

    pub(crate) fn save_indices(&mut self) {
        self.write_indices();
        self.logos.marks = self.indices.looks();
        self.indices.register();
        self.indices.version += 1;
    }

    /// Every pass of the logic: weights are worked out for the data that
    /// came in (once, however much did), and what's missing is asked for.
    /// Every index while the tab shows somewhere, else only those followed:
    /// their members' new days and splits, not their fundamentals.
    pub(crate) fn tend_indices(&mut self) {
        if self.indices.defs.is_empty() {
            return;
        }
        if std::mem::take(&mut self.indices.unsettled) {
            self.indices_settle();
        }
        let looked = self
            .indices
            .looked
            .is_some_and(|t| t.elapsed() < Duration::from_secs(1));
        if looked && !self.indices.stirred {
            return;
        }
        let mut shown = false;
        self.each_desk(|a| shown |= a.tab_shows(crate::shell::Tab::Indices));
        let used = |d: &IndexDef| shown || !d.ready() || self.follow.has(&d.id());
        let used: Vec<bool> = self.indices.defs.iter().map(used).collect();
        self.indices_ask(shown, &|k| used[k]);
    }

    /// Asks for whatever any index's members are missing.
    pub(crate) fn indices_want(&mut self) {
        self.indices_ask(true, &|_| true);
    }

    /// Asks for what the members of the indices `used` says (by place) are
    /// missing; `whole` for their fundamentals too.
    fn indices_ask(&mut self, whole: bool, used: &dyn Fn(usize) -> bool) {
        // A few requests out at a time, the index on screen first: asking
        // for every member of every index at once queued them in no useful
        // order and made Yahoo slow down.
        const BARS_OUT: usize = 8;
        const FUND_OUT: usize = 3;
        let ix = &mut self.indices;
        (ix.looked, ix.stirred) = (Some(Instant::now()), false);
        let open = (!ix.compare && !ix.map).then_some(ix.open.as_ref()).flatten();
        let now = jiff::Timestamp::now().as_millisecond();
        let mut need: Vec<(Symbol, bool)> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        let mut add = |s: Symbol, fund: bool| match at.get(&s.id) {
            Some(k) => need[*k].1 |= fund,
            None => {
                at.insert(s.id.clone(), need.len());
                need.push((s, fund));
            }
        };
        let used = ix.defs.iter().enumerate().filter(|(k, _)| used(*k)).map(|(_, d)| d);
        let (first, rest): (Vec<&IndexDef>, Vec<&IndexDef>) = used.partition(|d| Some(&d.ticker) == open);
        for d in first.iter().chain(&rest) {
            let due = d.segments.last().is_none_or(|s| rebalance_due(s.made, now).is_some());
            for s in d.needs(&ix.data) {
                let member = d.members.iter().any(|m| m.id == s.id);
                add(s, member && (whole || due || d.pending));
            }
        }
        // Rates that make indices in different currencies comparable.
        let fund = |id: &str| ix.data.get(id)?.fund.as_ref()?.as_ref().ok();
        let bases: Vec<&str> = first
            .iter()
            .chain(&rest)
            .filter_map(|d| Some(*d.currencies(fund).first()?))
            .collect();
        if whole && bases.iter().any(|b| *b != bases[0]) {
            for (pair, _) in bases.iter().filter_map(|b| usd_pair(b)) {
                add(bare(&pair), false);
            }
        }
        let today = jiff::Zoned::now().date();
        // Out: asked lately and not answered since.
        let waiting = |asked: Option<(Instant, jiff::civil::Date)>, at: Option<Instant>| {
            asked.is_some_and(|(t, _)| t.elapsed() < Duration::from_secs(60) && at.is_none_or(|a| a < t))
        };
        let (mut bars_out, mut fund_out) = (0, 0);
        for d in ix.data.values() {
            bars_out += usize::from(waiting(d.bars_asked, d.bars_at));
            fund_out += usize::from(waiting(d.fund_asked, d.fund_at));
        }
        for (m, fund) in need {
            if bars_out >= BARS_OUT && fund_out >= FUND_OUT {
                break;
            }
            let d = self.indices.data.entry(m.id.clone()).or_default();
            let market = d.market(|| m.clone());
            let bars = bars_out < BARS_OUT && {
                let retry = match &d.bars {
                    Some(Err(e)) if !gone(e) => RETRY_SOON,
                    _ => RETRY,
                };
                // Nobody followed it while a trading day ended (its tab was
                // shut, or the computer asleep): that day's close is missing.
                let live = d.bars_at.max(self.quote_at.get(&m.id).copied());
                let missed = d.bars_asked.is_some_and(|(t, _)| t.elapsed() >= RETRY_SOON)
                    && live.is_some_and(|at| crate::follow::missed_a_close(market, at));
                let odd = d.odd.is_some_and(|o| d.bars_asked.is_none_or(|(t, _)| t < o));
                odd || missed || due(d.bars_asked, matches!(d.bars, Some(Ok(_))), retry, today)
            };
            let fund = fund && fund_out < FUND_OUT && due(d.fund_asked, matches!(d.fund, Some(Ok(_))), RETRY, today);
            if !(bars || fund) {
                continue;
            }
            self.indices.seq += 1;
            if bars {
                bars_out += 1;
                d.bars_asked = Some((Instant::now(), today));
                self.hub.send(Request::Fetch {
                    seq: SEQ_BASE + self.indices.seq,
                    symbol: m.clone(),
                    tf: Timeframe::parse("1D").expect("valid"),
                    count: BARS,
                    like: Default::default(),
                });
            }
            if fund {
                fund_out += 1;
                d.fund_asked = Some((Instant::now(), today));
                self.hub.send(Request::Fundamentals {
                    seq: self.indices.seq,
                    symbol: m,
                });
            }
        }
    }

    pub(crate) fn indices_fetched(&mut self, id: &str, result: Result<Vec<Bar>, String>) {
        let d = self.indices.data.entry(id.to_string()).or_default();
        // Keep what we had if a refresh fails.
        let replaced = result.is_ok() || !matches!(d.bars, Some(Ok(_)));
        if replaced {
            d.bars = Some(result);
        }
        d.bars_at = Some(Instant::now());
        if replaced {
            self.indices.touch(id, true);
        }
        // The bars may be minutes old: the live quote goes on top.
        if let Some((last, prev)) = self.quote(id) {
            self.indices_quote(id, last, prev);
        }
        (self.indices.unsettled, self.indices.stirred) = (true, true);
    }

    /// A member's live price and the close before it: its newest daily bar
    /// follows (`MemberData::quote`), and with it prices, 1D, weights and
    /// the index's own numbers.
    pub(crate) fn indices_quote(&mut self, id: &str, last: f64, prev: f64) {
        if self.demo || !(last.is_finite() && last > 0.0) {
            return;
        }
        // (Most quotes are for other symbols.)
        let Some(d) = self.indices.data.get_mut(id) else { return };
        let market = d.market(|| Symbol::bare(id));
        let was = d.odd;
        let changed = d.quote(market, last, prev, jiff::Timestamp::now().as_millisecond());
        self.indices.stirred |= d.odd.is_some() && was.is_none();
        if changed {
            self.indices.touch(id, false);
        }
    }

    pub(crate) fn indices_fundamentals(&mut self, id: &str, result: Result<Fundamentals, String>) {
        let live = self.quote(id).map(|q| q.0);
        let d = self.indices.data.entry(id.to_string()).or_default();
        if result.is_ok() || !matches!(d.fund, Some(Ok(_))) {
            d.fund = Some(result);
            // The price these figures were taken at (P/E and EV/EBITDA
            // follow the live one from here).
            d.fund_price = live
                .or_else(|| match &d.bars {
                    Some(Ok(b)) => b.last().map(|b| b.close),
                    _ => None,
                })
                .unwrap_or(f64::NAN);
        }
        d.fund_at = Some(Instant::now());
        self.indices.touch(id, false);
        (self.indices.unsettled, self.indices.stirred) = (true, true);
    }

    /// Works out weights wherever the data allows (`settle`), and charts
    /// see the new ones.
    fn indices_settle(&mut self) {
        let now = jiff::Timestamp::now().as_millisecond();
        let ix = &mut self.indices;
        let bars = bars_of(&ix.data);
        let funds: HashMap<String, Option<&Fundamentals>> = ix
            .data
            .iter()
            .filter_map(|(id, d)| d.fund.as_ref().map(|f| (id.clone(), f.as_ref().ok())))
            .collect();
        let failed = without_prices(&ix.data);
        let mut settled = Vec::new();
        for def in &mut ix.defs {
            if settle(def, &bars, &funds, &failed, now) {
                settled.push(def.clone());
            }
        }
        if !settled.is_empty() {
            self.save_indices();
            self.indices.stirred = true;
            let symbols: Vec<Symbol> = settled.iter().map(IndexDef::symbol).collect();
            self.reweighed(&symbols);
        }
        if let Some(t) = self.indices.chart_when_ready.take()
            && let Some(def) = self.indices.by_ticker(&t).cloned()
        {
            if !def.ready() {
                self.indices.chart_when_ready = Some(t);
            } else if def.id() != self.chart.symbol.id {
                self.open_symbol_by_hand(def.symbol());
            }
        }
    }

    /// Whatever shows these indices, in any window, starts over on their
    /// new weights: charts, comparisons and alerts.
    fn reweighed(&mut self, symbols: &[Symbol]) {
        self.each_desk(|a| {
            for i in 0..a.chart_count() {
                a.with_slot(i, |a| {
                    let on = symbols.iter().find(|s| s.id == a.chart.symbol.id);
                    if let Some(s) = on.filter(|_| !a.chart.asleep) {
                        a.open_symbol(s.clone());
                        return;
                    }
                    for k in 0..a.chart.compares.len() {
                        if symbols.iter().any(|s| s.id == a.chart.compares[k].symbol.id) {
                            a.open_compare(k);
                        }
                    }
                });
            }
        });
        let hub = self.hub.sender();
        self.alerts.watcher.start_over(symbols, &|r| {
            let _ = hub.send(r);
        });
    }

    /// An index's value and day change: its board's once its members are
    /// in, so every place shows the same number, else its own quote.
    pub(crate) fn index_now(&mut self, ticker: &str) -> Option<(f64, f64)> {
        let b = self.index_board(ticker)?;
        if b.value.is_finite() && b.value > 0.0 {
            return Some((b.value, b.change));
        }
        if !self.demo
            && let Some((l, p)) = self.quote(&format!("CUSTOM:{ticker}"))
            && p != 0.0
        {
            return Some((l, (l / p - 1.0) * 100.0));
        }
        None
    }

    // ------------------------------------------------------------- tab

    pub(crate) fn indices_tab(&mut self, ui: &mut Ui, t: &Theme) {
        // Every index at once (the list shows each one's value), so the
        // ones with work to do share the cores.
        self.indices.refresh(None);
        // Waiting to chart an index whose weights are already known.
        if let Some(def) = self
            .indices
            .chart_when_ready
            .as_ref()
            .and_then(|t| self.indices.by_ticker(t))
            .filter(|d| d.ready())
            .cloned()
        {
            self.indices.chart_when_ready = None;
            self.open_symbol_by_hand(def.symbol());
        }
        let rect = ui.available_rect_before_wrap();
        let list_w = 210.0_f32.min(rect.width() * 0.3);
        let list = Rect::from_min_size(rect.min, vec2(list_w, rect.height()));
        let main = Rect::from_min_max(pos2(list.right() + 16.0, rect.top()), rect.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| self.indices_list(ui, t));
        ui.painter().vline(
            list.right() + 8.0,
            list.y_range(),
            Stroke::new(1.0, t.border.gamma_multiply(0.6)),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(main), |ui| {
            ui.set_clip_rect(main.intersect(ui.clip_rect()));
            if self.indices.map && !self.indices.defs.is_empty() {
                self.indices_map(ui, t);
            } else if self.indices.compare && self.indices.defs.len() >= 2 {
                self.indices_compare(ui, t);
            } else if self.index_def().is_some() {
                self.index_dashboard(ui, t);
            } else {
                ui.add_space(20.0);
                w::empty_state(ui, t, ph::CHART_PIE_SLICE, tr("No indices yet"));
                ui.vertical_centered(|ui| {
                    if w::button(ui, w::Kind::Primary, true, Some(ph::PLUS), tr("New index")).clicked() {
                        self.modal = Some(Modal::Index(Box::new(IndexEditor::new(None))));
                    }
                });
            }
        });
        ui.allocate_rect(rect, Sense::hover());
        // A chart opened from All: Esc goes back to All.
        let deep = matches!(self.indices.view, View::Chart(c) if c != Chart::All);
        if self.indices.from_all
            && deep
            && !self.indices.map
            && self.modal.is_none()
            && self.indices.search.is_none()
            && ui.ctx().memory(|m| m.focused().is_none())
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.indices.view = View::Chart(Chart::All);
            self.indices.from_all = false;
        }
    }

    /// A card per index (name, value, day change), and Compare on top
    /// once there are two.
    /// What the list and Compare show of each index (its definition holds
    /// every member and past weight: too much to copy each frame).
    fn index_rows(&self) -> Vec<IndexRow> {
        let row = |d: &IndexDef| IndexRow {
            symbol: d.symbol(),
            ticker: d.ticker.clone(),
            name: d.name.clone(),
            members: d.members.len(),
            ready: d.ready(),
        };
        self.indices.defs.iter().map(row).collect()
    }

    fn indices_list(&mut self, ui: &mut Ui, t: &Theme) {
        let wide = ui.max_rect().width();
        ui.horizontal(|ui| {
            ui.set_height(28.0);
            // The title gives way to the buttons in a narrow pane.
            let buttons = if self.indices.defs.is_empty() { 30.0 } else { 62.0 };
            if wide >= buttons + 64.0 {
                ui.label(egui::RichText::new(tr("Indices")).font(theme::semibold(13.5)));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::tool_button(ui, t, ph::PLUS, "", false, 26.0).clicked() {
                    self.modal = Some(Modal::Index(Box::new(IndexEditor::new(None))));
                }
                // A toggle: off again goes back to the page it covered
                // (Compare or an index), as the market overview does.
                if !self.indices.defs.is_empty()
                    && crate::overview::map_button(ui, t, self.indices.map, 26.0, tr("Map of every index")).clicked()
                {
                    self.indices.map = !self.indices.map;
                }
            });
        });
        ui.add_space(6.0);
        let defs = self.index_rows();
        let mut pick = None;
        let mut compare = false;
        // ↑ ↓ walk the indices, Enter opens one.
        let claim = crate::listnav::Claim::default();
        let (mut keys, nav) =
            crate::listnav::List::<String>::begin(ui, Id::new("indices-keys"), ui.available_rect_before_wrap(), claim);
        if let Some(tk) = nav.enter.as_ref()
            && let Some(d) = defs.iter().find(|d| &d.ticker == tk)
            && (self.indices.compare || self.indices.map || self.indices.open.as_deref() != Some(tk))
        {
            pick = Some(d.ticker.clone());
        }
        egui::ScrollArea::vertical()
            .id_salt("indices-list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                if defs.len() >= 2 && self.indices.search.is_some() {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
                    let mut f = ui.new_child(egui::UiBuilder::new().max_rect(r));
                    let text = self.indices.search.get_or_insert_default();
                    let resp = w::search_field(&mut f, t, text, tr("Search"), r.width());
                    let id = Id::new("indices-search");
                    // Focus once, when it opens.
                    if !f.data(|d| d.get_temp::<bool>(id).unwrap_or(false)) {
                        resp.request_focus();
                        f.data_mut(|d| d.insert_temp(id, true));
                    }
                    let esc = resp.lost_focus() && f.input(|i| i.key_pressed(egui::Key::Escape));
                    if esc || (!resp.has_focus() && text.is_empty() && f.input(|i| i.pointer.any_pressed())) {
                        self.indices.search = None;
                        f.data_mut(|d| d.remove_temp::<bool>(id));
                    }
                } else if defs.len() >= 2 {
                    let on = self.indices.compare && !self.indices.map;
                    let row = ui.available_width();
                    let (r, resp) = ui.allocate_exact_size(vec2(row - 46.0, 40.0), Sense::click());
                    let find = Rect::from_min_size(pos2(r.right() + 6.0, r.top()), vec2(40.0, 40.0));
                    let fr = ui.interact(find, Id::new("indices-find"), Sense::click());
                    card(ui, t, find, false, crate::motion::hover(&fr));
                    ui.painter().text(
                        find.center(),
                        Align2::CENTER_CENTER,
                        ph::MAGNIFYING_GLASS,
                        theme::regular(15.0),
                        t.text2,
                    );
                    if fr.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.indices.search = Some(String::new());
                    }
                    card(ui, t, r, on, crate::motion::hover(&resp));
                    let p = ui.painter();
                    p.text(
                        r.left_center() + vec2(12.0, 0.0),
                        Align2::LEFT_CENTER,
                        ph::SQUARES_FOUR,
                        theme::regular(15.0),
                        if on { t.accent } else { t.text2 },
                    );
                    p.text(
                        r.left_center() + vec2(34.0, 0.0),
                        Align2::LEFT_CENTER,
                        tr("Compare"),
                        theme::medium(13.0),
                        t.text,
                    );
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        compare = true;
                    }
                }
                let q = self.indices.search.as_deref().unwrap_or("").trim().to_lowercase();
                for d in &defs {
                    if !q.is_empty() && !d.name.to_lowercase().contains(&q) && !d.ticker.to_lowercase().contains(&q) {
                        continue;
                    }
                    let on =
                        !self.indices.compare && !self.indices.map && self.indices.open.as_deref() == Some(&d.ticker);
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
                    let spot = cursor::Spot::index(&d.ticker);
                    cursor::mark(ui, spot, r);
                    let before = ui.opacity();
                    ui.set_opacity(before * cursor::shown(ui, spot));
                    let keyed = keys.marked(ui, d.ticker.clone(), r, on);
                    let lit = crate::motion::hover(&resp).max(if keyed { 1.0 } else { 0.0 });
                    card(ui, t, r, on, lit);
                    let now = self.index_now(&d.ticker);
                    let p = ui.painter();
                    // Its logo, unless the pane is too narrow for both.
                    let lead = if r.width() >= 130.0 { 44.0 } else { 12.0 };
                    if lead > 12.0 {
                        let c = r.left_center() + vec2(24.0, 0.0);
                        self.logos.paint(p, t, &d.symbol, c, 13.0);
                    }
                    let name = crate::format::elide_to(p, &d.name, &theme::semibold(13.0), r.width() - lead - 12.0);
                    p.text(
                        r.left_top() + vec2(lead, 10.0),
                        Align2::LEFT_TOP,
                        name,
                        theme::semibold(13.0),
                        t.text,
                    );
                    let y = r.bottom() - 16.0;
                    match now {
                        Some((v, ch)) => {
                            let g = p.layout_no_wrap(crate::format::price(v, 2), theme::medium(12.5), t.text2);
                            let x = r.left() + lead;
                            let gw = g.size().x;
                            let pw = pill_w(p, ch);
                            // The change alone when both don't fit.
                            if x + gw + 8.0 + pw <= r.right() - 8.0 {
                                p.galley(pos2(x, y - g.size().y / 2.0), g, t.text2);
                                change_pill(p, t, pos2(x + gw + 8.0, y), ch);
                            } else if x + pw <= r.right() - 6.0 {
                                change_pill(p, t, pos2(x, y), ch);
                            }
                        }
                        None => {
                            p.text(
                                pos2(r.left() + lead, y),
                                Align2::LEFT_CENTER,
                                trf!("{} symbols", d.members),
                                theme::regular(12.0),
                                t.text3,
                            );
                        }
                    }
                    ui.set_opacity(before);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        pick = Some(d.ticker.clone());
                    }
                }
                keys.end(ui);
            });
        if compare {
            self.indices.compare = true;
            self.indices.map = false;
        }
        if let Some(ticker) = pick {
            self.indices.compare = false;
            self.indices.map = false;
            let ready = self
                .indices
                .by_ticker(&ticker)
                .filter(|d| d.ready())
                .map(IndexDef::symbol);
            match ready {
                Some(s) => self.open_symbol_by_hand(s),
                None => self.indices.chart_when_ready = Some(ticker.clone()),
            }
            self.indices.open = Some(ticker);
        }
    }

    /// An index's members for the charts, once its board is worked out.
    pub(crate) fn index_chart_set(&mut self, ticker: &str) -> Option<Arc<Set>> {
        self.index_board(ticker)?;
        self.indices.index_set(ticker)
    }

    fn index_dashboard(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(def) = self.index_def().cloned() else { return };
        let Some(board) = self.index_board(&def.ticker) else {
            return;
        };
        let now = self.index_now(&def.ticker);
        let set = self.indices.index_set(&def.ticker);
        // Every chart, even while members' numbers load (one without
        // them yet says so).
        let offered = Chart::ALL;
        let view_before = self.indices.view;
        let mut rebalance = false;
        let spinning = self.rebalance_running(&def);
        // ---- header: name, value, change; view, rebalance and edit. Fixed
        // rects, so a header wider than the pane can't push the board
        // sideways; a narrow pane puts the view switch on a second row.
        let whole = ui.max_rect();
        let two_rows = whole.width() < 560.0;
        let corner = self.desks.corner;
        let row = |k: f32| {
            let wide = whole.width() - if k == 0.0 { corner } else { 0.0 };
            Rect::from_min_size(whole.min + vec2(0.0, k * 38.0), vec2(wide, 32.0))
        };
        let head_h = if two_rows { 70.0 } else { 32.0 };
        ui.allocate_rect(whole, Sense::hover());
        let mut hc = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(row(0.0))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        hc.set_clip_rect(row(0.0).expand2(vec2(0.0, 3.0)).intersect(ui.clip_rect()));
        hc.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if w::tool_button(ui, t, ph::PENCIL_SIMPLE, "", false, 28.0).clicked() {
                self.modal = Some(Modal::Index(Box::new(IndexEditor::new(Some(&def)))));
            }
            let tip = if spinning {
                tr("Rebalancing…")
            } else {
                tr("Rebalance now: fetch today's share counts and set the weights from them, keeping the level")
            };
            if w::spin_button(ui, t, ph::ARROWS_CLOCKWISE, tip, spinning).clicked() && !spinning {
                rebalance = true;
            }
            if !two_rows {
                view_switch(
                    ui,
                    t,
                    "index-view",
                    &mut self.indices.view,
                    &mut self.indices.metric,
                    &offered,
                );
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                ui.spacing_mut().item_spacing.x = 10.0;
                let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                self.logos.paint(ui.painter(), t, &def.symbol(), r.center(), 13.0);
                let name = ui.add(
                    egui::Label::new(egui::RichText::new(&def.name).font(theme::semibold(16.0)))
                        .truncate()
                        .sense(Sense::click()),
                );
                if name
                    .tip(tr("Open on the chart"))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    && def.ready()
                {
                    self.open_on_chart(def.symbol());
                }
                match now {
                    Some((v, ch)) => {
                        ui.label(egui::RichText::new(crate::format::price(v, 2)).font(theme::medium(15.0)));
                        let (r, _) = ui.allocate_exact_size(vec2(pill_w(ui.painter(), ch), 22.0), Sense::hover());
                        change_pill(ui.painter(), t, r.left_center(), ch);
                    }
                    None if board.waiting > 0 || def.pending => {
                        w::spinner(ui, 13.0, t.text3);
                    }
                    None => {}
                }
                if let Some((a, b, capped)) = board.history {
                    let text = egui::RichText::new(span_label(a, b, capped)).font(theme::regular(13.0));
                    ui.label(text.color(t.text2)).tip(trf!("Prices since {}", day_label(a)));
                }
                let (icon, color) = if def.equal_fallback {
                    (ph::WARNING_CIRCLE, t.warn)
                } else {
                    (ph::INFO, t.text3)
                };
                ui.label(egui::RichText::new(icon).color(color)).tip(method_tip(&def));
                // Members the source no longer has, flagged for replacing.
                let gone: Vec<&str> = def
                    .members
                    .iter()
                    .filter(|m| opentern_data::hub::is_gone(&m.id))
                    .map(|m| m.ticker())
                    .collect();
                if !gone.is_empty() {
                    let what = if gone.len() == 1 { "symbol" } else { "symbols" };
                    ui.label(egui::RichText::new(ph::WARNING_CIRCLE).color(t.warn))
                        .tip(trf!(
                            "Yahoo no longer has {} ({what} renamed or delisted?). They count at their last price. \
                         Replace them with Edit.",
                            gone.join(", ")
                        ));
                }
            });
        });
        if two_rows {
            let mut rc = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(row(1.0))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            rc.set_clip_rect(row(1.0).expand2(vec2(0.0, 3.0)).intersect(ui.clip_rect()));
            rc.spacing_mut().item_spacing.x = 6.0;
            view_switch(
                &mut rc,
                t,
                "index-view",
                &mut self.indices.view,
                &mut self.indices.metric,
                &offered,
            );
        }
        if self.indices.view != view_before {
            self.indices.from_all = false;
        }
        if rebalance {
            self.rebalance_index(&def.ticker);
        }
        let body_rect = Rect::from_min_max(pos2(whole.left(), whole.top() + head_h + 8.0), whole.max);
        let mut body = ui.new_child(egui::UiBuilder::new().max_rect(body_rect));
        body.set_clip_rect(body_rect.intersect(ui.clip_rect()));
        let ui = &mut body;
        if let View::Chart(chart) = self.indices.view {
            let Some(set) = set else { return };
            if let Some(key) = self.chart_body(ui, t, &set, chart) {
                let sym = board.rows.iter().find(|r| r.symbol.id == key).map(|r| r.symbol.clone());
                self.index_click(sym.map(Click::Symbol));
            }
            return;
        }
        if !kpi_strip(ui, t, &board.index) {
            ui.add_space(10.0);
        }
        let rows: Vec<TRow> = board.rows.iter().map(TRow::of).collect();
        let click = match self.indices.view {
            View::Table => metric_table(ui, t, &self.logos, "index", &rows, &mut self.indices.sort, true),
            View::Map => treemap(
                ui,
                t,
                &self.logos,
                &rows
                    .iter()
                    .filter(|r| r.weight.is_finite() && r.weight > 0.0)
                    .map(|r| (r, r.weight))
                    .collect::<Vec<_>>(),
                self.indices.metric,
                board.waiting > 0,
            ),
            View::Chart(_) => None,
        };
        self.index_click(click);
    }

    /// Every index's members on one heatmap, as the market overview: an
    /// index's name zooms into it, a tile opens the chart.
    fn indices_map(&mut self, ui: &mut Ui, t: &Theme) {
        let mb = self.indices_map_board();
        let names: BTreeSet<&String> = mb.board.members.iter().map(|m| &m.sector).collect();
        if self.indices.zoom.as_ref().is_some_and(|z| !names.contains(z)) {
            self.indices.zoom = None;
        }
        // Fixed rects: a header wider than the pane must not widen the map
        // past the panel's edge.
        let whole = ui.max_rect();
        let head = Rect::from_min_size(whole.min, vec2(whole.width() - self.desks.corner, 32.0));
        let mut hc = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(head)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        hc.set_clip_rect(head.expand2(vec2(0.0, 3.0)).intersect(ui.clip_rect()));
        hc.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            analysis::periods(ui, t, &mut self.indices.period, None);
            if let Some(z) = self.indices.zoom.clone() {
                w::vdivider(ui, t);
                let label = format!("{z}  {}", ph::X);
                if w::bar_button(ui, t, None, &label, tr("Every index (Esc)"), false).clicked() {
                    self.indices.zoom = None;
                }
            }
            let room = ui.available_width();
            if room > 20.0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if room > 170.0 {
                        crate::overview::legend(ui, t, self.indices.period, None);
                    }
                    if mb.waiting {
                        w::spinner(ui, 13.0, t.text3);
                    }
                });
            }
        });
        let area = Rect::from_min_max(pos2(whole.left(), head.bottom() + 8.0), whole.max);
        ui.allocate_rect(whole, Sense::hover());
        if area.width() < 40.0 || area.height() < 40.0 {
            return;
        }
        if mb.board.members.is_empty() {
            if mb.waiting {
                ui.put(area, |ui: &mut Ui| w::spinner(ui, 32.0, t.text));
            }
            return;
        }
        let spec = crate::overview::MapSpec {
            id: "indices-map",
            period: self.indices.period,
            only: self.indices.zoom.as_deref(),
            still_hover: None,
            sector_change: Some(&mb.changes),
            weights: Some(&mb.weights),
            drawn: None,
        };
        let click = self.heat_map_scrolled(ui, t, &mb.board, area, &spec, "indices");
        match click {
            Some(crate::overview::Click::Tile(sym)) => self.open_on_chart(sym),
            Some(crate::overview::Click::Sector(s)) => self.indices.zoom = Some(s),
            None => {}
        }
        if self.modal.is_none() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.indices.zoom = None;
        }
    }

    /// Every index side by side: the same metrics, a row (or tile) each.
    fn indices_compare(&mut self, ui: &mut Ui, t: &Theme) {
        let defs = self.index_rows();
        let mut rows = Vec::new();
        let mut caps = Vec::new();
        let mut waiting = false;
        for d in &defs {
            let Some(b) = self.index_board(&d.ticker) else {
                continue;
            };
            let now = self.index_now(&d.ticker);
            waiting |= b.waiting > 0;
            caps.push(b.total_cap);
            rows.push(TRow {
                included: None,
                history: None,
                label: d.name.clone(),
                symbol: Some(d.symbol.clone()),
                click: d.ready.then(|| Click::Index(d.ticker.clone())),
                weight: f64::NAN,
                price: now.map_or(f64::NAN, |n| n.0),
                change: now.map_or(f64::NAN, |n| n.1),
                values: b.index.clone(),
                error: None,
            });
        }
        // Fixed rects, as the board's: the title gives way in a narrow pane.
        let whole = ui.max_rect();
        let head = Rect::from_min_size(whole.min, vec2(whole.width() - self.desks.corner, 32.0));
        ui.allocate_rect(whole, Sense::hover());
        let mut hc = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(head)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        hc.set_clip_rect(head.expand2(vec2(0.0, 3.0)).intersect(ui.clip_rect()));
        hc.spacing_mut().item_spacing.x = 6.0;
        let set = self.indices.compare_set();
        // Indices aren't parts of a whole: no Contribution.
        // The index page's choice; Contribution shows the table here,
        // and is kept for when an index opens again.
        let offered: Vec<Chart> = Chart::ALL.into_iter().filter(|c| *c != Chart::Contribution).collect();
        let mut view = self.compare_view();
        let before = view;
        view_switch(
            &mut hc,
            t,
            "compare-view",
            &mut view,
            &mut self.indices.metric,
            &offered,
        );
        if view != before {
            self.indices.view = view;
            self.indices.from_all = false;
        }
        if hc.available_width() > 150.0 {
            hc.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(
                    egui::Label::new(egui::RichText::new(tr("Compare indices")).font(theme::semibold(16.0))).truncate(),
                );
            });
        }
        let body_rect = Rect::from_min_max(pos2(whole.left(), head.bottom() + 10.0), whole.max);
        let mut body = ui.new_child(egui::UiBuilder::new().max_rect(body_rect));
        body.set_clip_rect(body_rect.intersect(ui.clip_rect()));
        let ui = &mut body;
        if let View::Chart(chart) = self.compare_view() {
            let key = self.chart_body(ui, t, &set, chart);
            self.index_click(key.map(Click::Index));
            return;
        }
        let click = match self.compare_view() {
            View::Table => metric_table(ui, t, &self.logos, "compare", &rows, &mut self.indices.sort, false),
            View::Map => {
                // Tiles by the members' market cap together; equal when a
                // cap is missing.
                let all = caps.iter().all(|c| *c > 0.0);
                let items: Vec<(&TRow, f64)> = rows
                    .iter()
                    .zip(&caps)
                    .map(|(r, c)| (r, if all { *c } else { 1.0 }))
                    .collect();
                treemap(ui, t, &self.logos, &items, self.indices.metric, waiting)
            }
            View::Chart(_) => None,
        };
        self.index_click(click);
    }

    /// What Compare shows: the index page's view, but the table for
    /// Contribution (indices don't add up to a total).
    pub(crate) fn compare_view(&self) -> View {
        match self.indices.view {
            View::Chart(Chart::Contribution) => View::Table,
            v => v,
        }
    }

    /// A chart under the header: the period buttons, then the chart. A
    /// click on an item gives its key.
    fn chart_body(&mut self, ui: &mut Ui, t: &Theme, set: &Set, chart: Chart) -> Option<String> {
        let whole = ui.max_rect();
        let bar = Rect::from_min_size(whole.min, vec2(whole.width(), 30.0));
        let mut bc = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        bc.set_clip_rect(bar.intersect(ui.clip_rect()));
        bc.spacing_mut().item_spacing.x = 4.0;
        analysis::periods(&mut bc, t, &mut self.indices.period, Some(chart));
        let area = Rect::from_min_max(pos2(whole.left(), bar.bottom() + 10.0), whole.max);
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(area));
        c.set_clip_rect(area.intersect(ui.clip_rect()));
        match analysis::show(&mut c, t, set, chart, self.indices.period, &mut self.indices.charts)? {
            analysis::Out::Open(key) => Some(key),
            analysis::Out::Chart(c) => {
                self.indices.view = View::Chart(c);
                self.indices.from_all = true;
                None
            }
        }
    }

    /// Whether a "Rebalance now" on `def` is still under way: until every
    /// member's prices and share counts have answered since the press and
    /// the new weights are set (at least a beat, so the turn shows; at most
    /// half a minute).
    pub(crate) fn rebalance_running(&mut self, def: &IndexDef) -> bool {
        let Some((ticker, at)) = &self.indices.rebalancing else {
            return false;
        };
        if *ticker != def.ticker {
            return false;
        }
        let at = *at;
        let fresh = |x: Option<Instant>| x.is_some_and(|x| x >= at);
        let answered = def.members.iter().all(|m| {
            self.indices
                .data
                .get(&m.id)
                .is_some_and(|d| fresh(d.bars_at) && fresh(d.fund_at))
        });
        let busy = (!answered || def.pending || at.elapsed() < Duration::from_millis(700))
            && at.elapsed() < Duration::from_secs(30);
        if !busy {
            self.indices.rebalancing = None;
        }
        busy
    }

    /// "Rebalance now": fresh share counts, then a new segment.
    pub(crate) fn rebalance_index(&mut self, ticker: &str) -> bool {
        let Some(d) = self.indices.defs.iter_mut().find(|d| d.ticker == ticker) else {
            return false;
        };
        self.indices.rebalancing = Some((ticker.to_string(), Instant::now()));
        d.pending = true;
        for m in &d.members {
            if let Some(x) = self.indices.data.get_mut(&m.id) {
                x.bars_asked = None;
                x.fund_asked = None;
            }
        }
        self.indices_want();
        true
    }

    fn index_click(&mut self, click: Option<Click>) {
        match click {
            Some(Click::Symbol(s)) => self.open_on_chart(s),
            Some(Click::Index(ticker)) => {
                if let Some(d) = self.indices.by_ticker(&ticker).cloned() {
                    self.indices.compare = false;
                    self.indices.open = Some(ticker);
                    self.open_symbol_by_hand(d.symbol());
                }
            }
            Some(Click::Toggle(id)) => {
                if let Some(t) = self.indices.open.clone() {
                    self.toggle_member(&t, &id);
                }
            }
            None => {}
        }
    }

    /// Ticks or unticks a member, and builds the index again over its
    /// whole history from the ticked members: leaving out a young stock
    /// lets the index reach back as far as the others do. False when it
    /// would leave nothing ticked.
    pub(crate) fn toggle_member(&mut self, ticker: &str, id: &str) -> bool {
        let Some(d) = self.indices.defs.iter_mut().find(|d| d.ticker == ticker) else {
            return false;
        };
        if !d.members.iter().any(|m| m.id == id) {
            return false;
        }
        if d.includes(id) {
            if d.members.iter().filter(|m| d.includes(&m.id)).count() <= 1 {
                return false;
            }
            d.off.push(id.to_string());
        } else {
            d.off.retain(|x| x != id);
        }
        d.rebuild();
        self.save_indices();
        self.indices_want();
        self.indices_settle();
        true
    }
}

/// The weighting choices, explained (the editor's info icon).
fn weighting_help(ui: &mut Ui, t: &Theme) {
    ui.set_max_width(270.0);
    ui.spacing_mut().item_spacing.y = 2.0;
    let items = [
        (
            tr("Free float"),
            tr("Counts only the shares the public can trade, as NSE does."),
        ),
        (tr("Full market cap"), tr("Counts all of a company's shares.")),
        (tr("Equal"), tr("Every stock starts with the same weight.")),
    ];
    for (k, (name, what)) in items.iter().enumerate() {
        if k > 0 {
            ui.add_space(8.0);
        }
        ui.label(egui::RichText::new(*name).font(theme::semibold(12.5)).color(t.text));
        ui.label(egui::RichText::new(*what).font(theme::regular(12.0)).color(t.text2));
    }
}

/// When it's rebalanced next.
fn next_rebalance() -> Option<i64> {
    let now = jiff::Timestamp::now().as_millisecond();
    let ahead = (1..=8).map(|k| now + k * 46 * 86_400_000);
    ahead.into_iter().find_map(|t| rebalance_due(now, t))
}

/// How the index is built, for the info icon.
fn method_tip(def: &IndexDef) -> String {
    use crate::tip::row;
    let date = |ms: i64| {
        let at = jiff::Timestamp::from_millisecond(ms).unwrap_or_default();
        crate::i18n::date(&at.to_zoned(jiff::tz::TimeZone::UTC), "%-d %b %Y")
    };
    let mut rows = vec![
        row(tr("Weighting"), tr(def.weighting.name())),
        row(tr("Base"), &def.base.to_string()),
    ];
    if let Some(last) = def.segments.last() {
        if last.from != i64::MIN {
            rows.push(row(tr("Last rebalanced"), &date(last.from)));
        }
        if let Some(next) = next_rebalance() {
            rows.push(row(tr("Next rebalance"), &date(next)));
            rows.push(tr("Rebalanced every 1 April and 1 October").to_string());
        }
    }
    if def.equal_fallback {
        rows.push(tr("Weighted equally for now: a member has no share count.").to_string());
    }
    rows.join("\n")
}

/// The same for the agent, in a few sentences.
pub(crate) fn method_note(def: &IndexDef) -> String {
    let date = |ms: i64| {
        jiff::Timestamp::from_millisecond(ms)
            .map(|t| t.to_zoned(jiff::tz::TimeZone::UTC).strftime("%-d %b %Y").to_string())
            .unwrap_or_default()
    };
    let mut s = msg!("{}, base {}.", def.weighting.name(), def.base);
    if def.equal_fallback {
        s.push('\n');
        s.push_str(nt!("Weighted equally for now: a member has no share count."));
    }
    if let Some(last) = def.segments.last() {
        if last.from != i64::MIN {
            s.push('\n');
            s.push_str(&msg!("Last rebalanced {}.", date(last.from)));
        }
        if let Some(next) = next_rebalance() {
            s.push('\n');
            s.push_str(&msg!("Next rebalance {} (1 April and 1 October).", date(next)));
        }
    }
    s
}

/// A list card's background: quiet, an accent edge when it's the open one.
fn card(ui: &Ui, t: &Theme, r: Rect, on: bool, hover: f32) {
    let p = ui.painter();
    let fill = if on {
        lerp_color(t.card, t.accent, 0.08)
    } else {
        lerp_color(t.card, t.text, 0.04 * hover)
    };
    let edge = if on {
        t.accent.gamma_multiply(0.7)
    } else {
        t.border.gamma_multiply(0.7)
    };
    p.rect(r, 10, fill, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
}

fn pill_w(p: &egui::Painter, ch: f64) -> f32 {
    p.layout_no_wrap(crate::format::signed_pct(ch), theme::semibold(11.5), Color32::WHITE)
        .size()
        .x
        + 14.0
}

/// A day change as a small tinted pill, its left edge at `at`.
fn change_pill(p: &egui::Painter, t: &Theme, at: egui::Pos2, ch: f64) {
    if !ch.is_finite() {
        return;
    }
    let text = crate::format::signed_pct(ch);
    let c = match ch >= 0.0 {
        _ if text == crate::format::signed_pct(0.0) => t.text2,
        true => t.up(),
        false => t.down(),
    };
    let g = p.layout_no_wrap(text, theme::semibold(11.5), c);
    let r = Rect::from_min_size(pos2(at.x, at.y - 10.0), vec2(g.size().x + 14.0, 20.0));
    p.rect_filled(r, 6, lerp_color(t.card, c, 0.16));
    p.galley(r.center() - g.size() / 2.0, g, c);
}

/// Table | Map, and the metric the map colours by.
fn view_switch(ui: &mut Ui, t: &Theme, id: &str, view: &mut View, metric: &mut Metric, offered: &[Chart]) {
    // Laid out either way round: the table, the chart picker, then the
    // map's colouring while the map shows.
    let rtl = ui.layout().prefer_right_to_left();
    let table = |ui: &mut Ui, view: &mut View| {
        if w::bar_button(ui, t, Some(ph::TABLE), tr("Table"), "", *view == View::Table).clicked() {
            *view = View::Table;
        }
    };
    let pick = |ui: &mut Ui, view: &mut View| {
        let mut c = view.chart();
        if analysis::picker(ui, t, id, &mut c, offered, 200.0) {
            *view = View::of(c);
        }
    };
    let colour = |ui: &mut Ui, view: &View, metric: &mut Metric| {
        if *view == View::Map {
            // Narrower in a narrow pane.
            let room = ui.available_width() - 4.0;
            w::combo("index-map-metric")
                .selected_text(tr(metric.name()))
                .width(room.clamp(96.0, 150.0))
                .show_ui(ui, |ui| {
                    for m in Metric::ALL {
                        w::option_value(ui, metric, m, tr(m.name()));
                    }
                });
        }
    };
    if rtl {
        colour(ui, view, metric);
        pick(ui, view);
        table(ui, view);
    } else {
        table(ui, view);
        pick(ui, view);
        colour(ui, view, metric);
    }
}

/// The index's metrics as tiles: one row when they fit with their names
/// whole, else two.
/// (Says whether it's the low panel's single row.)
fn kpi_strip(ui: &mut Ui, t: &Theme, values: &HashMap<Metric, f64>) -> bool {
    let gap = 8.0;
    let label_font = theme::regular(11.5);
    let widest = w::widest(ui, label_font.clone(), Metric::ALL.iter().map(|m| tr(m.name())));
    let avail = ui.available_width();
    let fits = |n: f32| (avail - gap * (n - 1.0)) / n >= widest + 26.0;
    let per_row = [14.0, 7.0, 5.0].into_iter().find(|n| fits(*n)).unwrap_or(3.0);
    let tile_w = ((avail - gap * (per_row - 1.0)) / per_row).floor();
    let mut nth = 0;
    const TILE: f32 = 58.0;
    const TABLE: f32 = 230.0;
    let rows = Metric::ALL.len().div_ceil(per_row as usize);
    let fit = ((ui.available_height() - TABLE) / (TILE + gap)).max(0.0) as usize;
    // In a low panel the members come first: the tiles share one row that
    // scrolls sideways.
    let (per_row, tile_w, low) = if fit >= rows {
        (per_row as usize, tile_w, false)
    } else {
        (Metric::ALL.len(), tile_w.min(widest + 40.0), true)
    };
    let mut strip = |ui: &mut Ui, row: &[Metric]| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for m in row {
                let v = values.get(m).copied().unwrap_or(f64::NAN);
                let (r, resp) = ui.allocate_exact_size(vec2(tile_w, TILE), Sense::hover());
                let mut p = ui.painter().clone();
                p.multiply_opacity(cursor::part(ui, cursor::Scene::Index, nth));
                nth += 1;
                let p = &p;
                p.rect(
                    r,
                    10,
                    t.card,
                    Stroke::new(1.0, t.border.gamma_multiply(0.6)),
                    egui::StrokeKind::Inside,
                );
                let label = crate::format::elide_to(p, tr(m.name()), &label_font, r.width() - 22.0);
                p.text(
                    r.left_top() + vec2(11.0, 10.0),
                    Align2::LEFT_TOP,
                    label,
                    label_font.clone(),
                    t.text2,
                );
                p.text(
                    r.left_bottom() + vec2(11.0, -10.0),
                    Align2::LEFT_BOTTOM,
                    m.format(v),
                    theme::semibold(15.0),
                    ink(t, *m, v),
                );
                resp.tip(tr(m.tip()));
            }
        });
    };
    if low {
        // No room kept for the scrollbar: it was a gap over the table.
        let kept = std::mem::take(&mut ui.spacing_mut().scroll.floating_allocated_width);
        egui::ScrollArea::horizontal()
            .id_salt("index-numbers")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().scroll.floating_allocated_width = kept;
                strip(ui, &Metric::ALL);
            });
        ui.spacing_mut().scroll.floating_allocated_width = kept;
        return true;
    }
    for row in Metric::ALL.chunks(per_row) {
        strip(ui, row);
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
    false
}

/// The metrics table: a lead column (logo and ticker, or an index's
/// name), weight (members only), price and day change, then each metric
/// under its group.
#[allow(clippy::too_many_arguments)]
fn metric_table(
    ui: &mut Ui,
    t: &Theme,
    logos: &crate::logos::Logos,
    salt: &str,
    rows: &[TRow],
    sort: &mut (Option<Metric>, bool),
    weights: bool,
) -> Option<Click> {
    let mut click = None;
    let head_font = theme::medium(12.0);
    let cell_font = theme::regular(12.5);
    let measure = |s: &str| {
        ui.painter()
            .layout_no_wrap(s.to_string(), head_font.clone(), t.text)
            .size()
            .x
    };
    // Members get a tick box before the logo.
    let boxes = rows.iter().any(|r| r.included.is_some());
    let lead_w = if boxes { 196.0 } else { 200.0 };
    let mut fixed: Vec<(&str, f32)> = Vec::new();
    if weights {
        fixed.push((nt!("Weight"), 116.0));
    }
    if boxes {
        fixed.push((nt!("History"), 86.0));
    }
    fixed.push((if weights { nt!("Price") } else { nt!("Value") }, 96.0));
    fixed.push(("1D", 98.0));
    let mut widths: Vec<f32> = Metric::ALL
        .iter()
        .map(|m| (measure(tr(m.short())) + 34.0).max(78.0))
        .collect();
    let used: f32 = lead_w + fixed.iter().map(|f| f.1).sum::<f32>() + widths.iter().sum::<f32>();
    let spare = (ui.available_width() - used).max(0.0) / widths.len() as f32;
    for w in &mut widths {
        *w += spare.min(40.0);
    }
    let x0 = lead_w + fixed.iter().map(|f| f.1).sum::<f32>();
    let xs: Vec<f32> = widths
        .iter()
        .scan(x0, |x, w| {
            let at = *x;
            *x += w;
            Some(at)
        })
        .collect();
    let total = x0 + widths.iter().sum::<f32>();
    let (head_h, row_h) = (26.0, 36.0);
    let hair = Stroke::new(1.0, crate::motion::with_alpha(t.border, 0.7));
    let weight_w = {
        let all = rows.iter().filter(|r| r.weight.is_finite());
        let all: Vec<String> = all.map(|r| format!("{:.1}%", r.weight)).collect();
        w::widest(ui, cell_font.clone(), all.iter().map(String::as_str))
    };
    let max_weight = rows
        .iter()
        .map(|r| r.weight)
        .filter(|w| w.is_finite())
        .fold(0.0, f64::max);
    let mut order: Vec<&TRow> = rows.iter().collect();
    order.sort_by(|a, b| {
        let (x, y) = match sort.0 {
            Some(m) => (a.get(m), b.get(m)),
            None if weights => (a.weight, b.weight),
            None => return a.label.cmp(&b.label).reverse(),
        };
        match (x.is_finite(), y.is_finite()) {
            (true, true) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            _ => std::cmp::Ordering::Equal,
        }
    });
    if sort.1 {
        order.reverse();
    }
    egui::ScrollArea::horizontal().id_salt((salt, "h")).show(ui, |ui| {
        ui.set_min_width(total);
        // Group headers: a soft band over exactly their columns.
        let (band, _) = ui.allocate_exact_size(vec2(total, 24.0), Sense::hover());
        let p = ui.painter();
        let mut k = 0;
        while k < Metric::ALL.len() {
            let g = Metric::ALL[k].group();
            let n = Metric::ALL[k..].iter().take_while(|m| m.group() == g).count();
            let w: f32 = widths[k..k + n].iter().sum();
            let r = Rect::from_min_size(band.min + vec2(xs[k] + 3.0, 0.0), vec2(w - 6.0, 22.0));
            p.rect_filled(r, 6, lerp_color(t.bg, t.text, 0.05));
            let label = crate::format::elide_to(p, tr(g), &theme::medium(11.5), r.width() - 12.0);
            p.text(r.center(), Align2::CENTER_CENTER, label, theme::medium(11.5), t.text2);
            k += n;
        }
        // Column titles; click to sort.
        let (head, _) = ui.allocate_exact_size(vec2(total, head_h), Sense::hover());
        let mut sorted = None;
        let mut title = |ui: &mut Ui, r: Rect, text: &str, key: Option<Metric>, tip: &str, left: bool| {
            // (By weight: its own title says so, not the symbols'.)
            let on = sort.0 == key && !(left && weights);
            let c = if on { t.accent } else { t.text3 };
            let arrow = match on {
                false => "",
                true if sort.1 => " ↓",
                true => " ↑",
            };
            let room = r.width() - if on { 30.0 } else { 16.0 };
            let shown = crate::format::elide_to(ui.painter(), text, &head_font, room) + arrow;
            let (pos, align) = if left {
                (r.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER)
            } else {
                (r.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER)
            };
            ui.painter().text(pos, align, shown, head_font.clone(), c);
            if ui
                .interact(r, ui.id().with((salt, "head", text)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .tip(tip)
                .clicked()
            {
                sorted = Some(key);
            }
        };
        let lead_title = if weights { tr("Symbol") } else { tr("Index") };
        let lead_tip = if weights {
            tr("Sort by weight")
        } else {
            tr("Sort by name")
        };
        title(
            ui,
            Rect::from_min_size(head.min, vec2(lead_w, head_h)),
            lead_title,
            None,
            lead_tip,
            true,
        );
        let mut x = lead_w;
        for (name, wd) in &fixed {
            let r = Rect::from_min_size(head.min + vec2(x, 0.0), vec2(*wd, head_h));
            let tip = match *name {
                "Weight" => tr("Today's weight in the index"),
                "History" => tr("How far back its prices go"),
                "1D" => tr("Change since the last close"),
                _ => "",
            };
            if *name == "Weight" {
                title(ui, r, tr(name), None, tip, false);
            } else {
                ui.painter().text(
                    r.right_center() - vec2(10.0, 0.0),
                    Align2::RIGHT_CENTER,
                    tr(name),
                    head_font.clone(),
                    t.text3,
                );
                if !tip.is_empty() {
                    ui.interact(r, ui.id().with((salt, "fixed", *name)), Sense::hover())
                        .tip(tip);
                }
            }
            x += wd;
        }
        for (k, m) in Metric::ALL.iter().enumerate() {
            let r = Rect::from_min_size(head.min + vec2(xs[k], 0.0), vec2(widths[k], head_h));
            title(
                ui,
                r,
                tr(m.short()),
                Some(*m),
                &crate::tip::titled(tr(m.name()), tr(m.tip())),
                false,
            );
        }
        if let Some(key) = sorted {
            *sort = (key, if sort.0 == key { !sort.1 } else { true });
        }
        // ↑ ↓ walk the rows that open something, Enter opens one.
        let claim = crate::listnav::Claim::default();
        let (mut keys, nav) =
            crate::listnav::List::<String>::begin(ui, Id::new((salt, "keys")), ui.available_rect_before_wrap(), claim);
        if let Some(label) = nav.enter.as_ref()
            && let Some(row) = order.iter().find(|r| &r.label == label)
        {
            click = row.click.clone();
        }
        let mut draw = |ui: &mut Ui, keys: &mut crate::listnav::List<String>, nth: usize, row: &TRow| {
            let before = ui.opacity();
            ui.set_opacity(before * cursor::part(ui, cursor::Scene::Index, nth));
            let sense = if row.click.is_some() {
                Sense::click()
            } else {
                Sense::hover()
            };
            let (r, resp) = ui.allocate_exact_size(vec2(total, row_h), sense);
            if matches!(row.click, Some(Click::Symbol(_) | Click::Index(_))) {
                keys.row(ui, t, row.label.clone(), r, false);
            }
            // Not `hovered()`: the tick box takes the hover.
            let hover = crate::motion::hover_if(&resp, ui.rect_contains_pointer(r));
            ui.painter().hline(r.x_range(), r.top(), hair);
            ui.painter().rect_filled(
                r.shrink2(vec2(0.0, 1.0)),
                6,
                crate::motion::with_alpha(t.hover_wash(), hover),
            );
            if let Some(on) = row.included {
                let b = Rect::from_center_size(pos2(r.left() + 19.0, r.center().y), vec2(17.0, 24.0));
                let mut v = on;
                let tip = if on {
                    tr("Leave out of the index")
                } else {
                    tr("Count in the index")
                };
                // (On its own: `put` moved the next row up to the box's end.)
                let mut c = ui.new_child(egui::UiBuilder::new().max_rect(b));
                if w::checkbox(&mut c, &mut v, "").tip(tip).clicked()
                    && let Some(s) = &row.symbol
                {
                    click = Some(Click::Toggle(s.id.clone()));
                }
            }
            // A member left out reads quieter.
            let mut painter = ui.painter().clone();
            if row.included == Some(false) {
                painter.multiply_opacity(0.45);
            }
            let p = &painter;
            // Lead: logo and ticker, or the name.
            let lead = if row.included.is_some() { 30.0 } else { 0.0 };
            let mut tx = r.left() + 10.0 + lead;
            if let Some(s) = &row.symbol {
                logos.paint(p, t, s, pos2(r.left() + 19.0 + lead, r.center().y), 11.0);
                tx = r.left() + 38.0 + lead;
            }
            let lead_font = theme::medium(13.0);
            // A member the source no longer has: flagged by its name.
            let gone = row.symbol.as_ref().is_some_and(|s| opentern_data::hub::is_gone(&s.id));
            let room = r.left() + lead_w - tx - 8.0 - if gone { 20.0 } else { 0.0 };
            let label = crate::format::elide_to(p, &row.label, &lead_font, room);
            let lr = p.text(pos2(tx, r.center().y), Align2::LEFT_CENTER, label, lead_font, t.text);
            if gone {
                p.text(
                    lr.right_center() + vec2(6.0, 0.0),
                    Align2::LEFT_CENTER,
                    ph::WARNING_CIRCLE,
                    theme::regular(13.0),
                    t.warn,
                );
            }
            let mut x = lead_w;
            for (name, wd) in &fixed {
                let cell = Rect::from_min_size(r.min + vec2(x, 0.0), vec2(*wd, row_h));
                let right = cell.right_center() - vec2(10.0, 0.0);
                match *name {
                    "Weight" if row.weight.is_finite() => {
                        p.text(
                            right,
                            Align2::RIGHT_CENTER,
                            format!("{:.1}%", row.weight),
                            cell_font.clone(),
                            t.text,
                        );
                        // Its bar, all of them starting on one line.
                        let end = right.x - weight_w - 10.0;
                        let w = (end - (cell.left() + 6.0)).min(40.0);
                        if w >= 12.0 {
                            let track = Rect::from_min_size(pos2(end - w, cell.center().y - 2.0), vec2(w, 4.0));
                            p.rect_filled(track, 2, t.hover_wash());
                            if max_weight > 0.0 {
                                let fill = Rect::from_min_size(
                                    track.min,
                                    vec2(track.width() * (row.weight / max_weight) as f32, 4.0),
                                );
                                p.rect_filled(fill, 2, t.accent.gamma_multiply(0.7));
                            }
                        }
                    }
                    "Price" | "Value" if row.price.is_finite() && row.price > 0.0 => {
                        let d = row.symbol.as_ref().map_or(2, |s| s.precision_at(row.price).max(2));
                        p.text(
                            right,
                            Align2::RIGHT_CENTER,
                            crate::format::price(row.price, d),
                            theme::semibold(13.0),
                            t.text,
                        );
                    }
                    "History" => {
                        if let Some((a, b, capped)) = row.history {
                            p.text(
                                right,
                                Align2::RIGHT_CENTER,
                                span_label(a, b, capped),
                                cell_font.clone(),
                                t.text2,
                            );
                            ui.interact(cell, ui.id().with((salt, "hist", &row.label)), Sense::hover())
                                .tip(trf!("Prices since {}", day_label(a)));
                        }
                    }
                    "1D" if row.change.is_finite() => {
                        w::change_pill(p, t, right + vec2(4.0, 0.0), row.change);
                    }
                    _ => {}
                }
                x += wd;
            }
            if row.error.is_some() && row.values.is_empty() {
                p.text(
                    r.left_center() + vec2(x0 + 10.0, 0.0),
                    Align2::LEFT_CENTER,
                    trm(row.error.as_deref().unwrap_or_default()),
                    theme::regular(12.0),
                    t.text3,
                );
            } else {
                for (k, m) in Metric::ALL.iter().enumerate() {
                    let v = row.get(*m);
                    let cell = Rect::from_min_size(r.min + vec2(xs[k], 0.0), vec2(widths[k], row_h));
                    p.text(
                        cell.right_center() - vec2(10.0, 0.0),
                        Align2::RIGHT_CENTER,
                        m.format(v),
                        cell_font.clone(),
                        ink(t, *m, v),
                    );
                }
            }
            let tip = match (&row.error, &row.symbol) {
                (Some(e), _) => Some(trm(e).into_owned()),
                (None, Some(s)) if opentern_data::hub::is_gone(&s.id) => Some(trf!(
                    "{}: Yahoo no longer has this symbol; it may have been renamed or delisted. \
                             It counts at its last price. Replace it with Edit.",
                    s.id
                )),
                (None, Some(s)) if !weights => (s.id.len() > 24).then(|| row.label.clone()),
                (None, Some(s)) => Some(s.id.clone()),
                _ => None,
            };
            let resp = match tip {
                Some(tip) => resp.tip(tip),
                None => resp,
            };
            ui.set_opacity(before);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                click = row.click.clone();
            }
        };
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .id_salt((salt, "v"))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (k, row) in order.into_iter().enumerate() {
                    draw(ui, &mut keys, k, row);
                }
                keys.end(ui);
            });
    });
    click
}

/// How long a stretch of prices runs: "8 mo", "7.5 yrs", "12 yrs";
/// "40+ yrs" when older prices weren't fetched.
fn span_label(first: i64, last: i64, capped: bool) -> String {
    let days = (last - first) as f64 / 86_400_000.0;
    let plus = if capped { "+" } else { "" };
    if days < 365.0 {
        return trf!("{}{plus} mo", (days / 30.44).round().max(1.0));
    }
    let y = days / 365.25;
    let n = if y < 10.0 {
        let r = (y * 10.0).round() / 10.0;
        if r.fract() == 0.0 {
            format!("{r:.0}")
        } else {
            format!("{r:.1}")
        }
    } else {
        format!("{:.0}", y.round())
    };
    if n == "1" {
        trf!("{n}{plus} yr")
    } else {
        trf!("{n}{plus} yrs")
    }
}

/// "3 Jan 2006".
pub(crate) fn day_label(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .map(|t| t.to_zoned(jiff::tz::TimeZone::UTC).strftime("%-d %b %Y").to_string())
        .unwrap_or_default()
}

/// Squarified treemap: rectangles for `areas` (largest first) in `r`.
pub fn squarify(areas: &[f64], r: Rect) -> Vec<Rect> {
    let total: f64 = areas.iter().sum();
    if total <= 0.0 || r.area() <= 0.0 {
        return vec![Rect::NOTHING; areas.len()];
    }
    let scale = r.area() as f64 / total;
    let a: Vec<f64> = areas.iter().map(|x| x * scale).collect();
    let worst = |row: &[f64], side: f64| {
        let s: f64 = row.iter().sum();
        let (lo, hi) = row
            .iter()
            .fold((f64::INFINITY, 0.0f64), |(l, h), x| (l.min(*x), h.max(*x)));
        (side * side * hi / (s * s)).max(s * s / (side * side * lo))
    };
    let mut out = Vec::with_capacity(a.len());
    let mut free = r;
    let mut i = 0;
    while i < a.len() {
        let side = free.width().min(free.height()) as f64;
        let mut j = i + 1;
        while j < a.len() && worst(&a[i..=j], side) <= worst(&a[i..j], side) {
            j += 1;
        }
        let s: f64 = a[i..j].iter().sum();
        if free.width() >= free.height() {
            let wd = (s / free.height() as f64) as f32;
            let mut y = free.top();
            for x in &a[i..j] {
                let h = (*x / wd as f64) as f32;
                out.push(Rect::from_min_size(pos2(free.left(), y), vec2(wd, h)));
                y += h;
            }
            free.min.x += wd;
        } else {
            let ht = (s / free.width() as f64) as f32;
            let mut x = free.left();
            for v in &a[i..j] {
                let wd = (*v / ht as f64) as f32;
                out.push(Rect::from_min_size(pos2(x, free.top()), vec2(wd, ht)));
                x += wd;
            }
            free.min.y += ht;
        }
        i = j;
    }
    out
}

// ------------------------------------------------------------ editor

/// "New index" / "Edit index": a name, members (search, or a whole
/// watchlist) and the weighting.
pub struct IndexEditor {
    /// The index being edited (its ticker), or a new one.
    editing: Option<String>,
    name: String,
    mark: Mark,
    members: Vec<Symbol>,
    weighting: Weighting,
    query: String,
    sent: String,
    seq: u64,
    pub results: Vec<Symbol>,
    selected: usize,
    confirm_delete: bool,
    /// The name field took focus on opening (only then: asking every frame
    /// pulled the cursor back from the search field).
    focused: bool,
}

impl IndexEditor {
    pub fn new(def: Option<&IndexDef>) -> IndexEditor {
        IndexEditor {
            editing: def.map(|d| d.ticker.clone()),
            name: def.map(|d| d.name.clone()).unwrap_or_default(),
            mark: def.map(|d| d.mark.clone()).unwrap_or_default(),
            members: def.map(|d| d.members.clone()).unwrap_or_default(),
            weighting: def.map(|d| d.weighting).unwrap_or_default(),
            query: String::new(),
            sent: String::new(),
            seq: 0,
            results: Vec::new(),
            selected: 0,
            confirm_delete: false,
            focused: false,
        }
    }

    fn add(&mut self, s: Symbol) {
        if !self.members.iter().any(|m| m.id == s.id) {
            self.members.push(s);
        }
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) -> Done {
        let mut done = Done::Keep;
        let title = if self.editing.is_some() {
            tr("Edit index")
        } else {
            tr("New index")
        };
        if frame(ui, t, title, 520.0, |ui| {
            let label = |ui: &mut Ui, s: &str| {
                ui.label(egui::RichText::new(s).font(theme::medium(12.0)).color(t.text2));
            };
            label(ui, tr("Name"));
            let name = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let icon = marks::button(ui, t, &mut self.mark, &self.name, 34.0);
                    app.still_open(ui, &icon, "index-icon");
                    ui.add(
                        w::field(&mut self.name)
                            .hint_text(tr("e.g. Nifty Auto"))
                            .desired_width(f32::INFINITY),
                    )
                })
                .inner;
            if !self.focused {
                self.focused = true;
                if self.editing.is_none() {
                    name.request_focus();
                }
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                label(ui, tr("Symbols"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    w::combo("index-from-watchlist")
                        .selected_text(trf!("{}  Add a watchlist", ph::LIST_BULLETS))
                        .width(170.0)
                        .show_ui(ui, |ui| {
                            for wl in app.watchlists.clone() {
                                if w::option(ui, false, &wl.name).clicked() {
                                    for s in wl.symbols() {
                                        self.add(s);
                                    }
                                }
                            }
                        });
                });
            });
            // Search: type, arrows pick, Enter adds.
            let (up, down, enter) = ui.input_mut(|i| {
                (
                    i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
                )
            });
            let search = ui.add(
                w::field(&mut self.query)
                    .hint_text(trf!("{}  Search symbols to add", ph::MAGNIFYING_GLASS))
                    .desired_width(f32::INFINITY),
            );
            let q = self.query.trim().to_string();
            if q != self.sent {
                self.sent = q.clone();
                self.selected = 0;
                if q.is_empty() {
                    self.results.clear();
                } else {
                    self.seq += 1;
                    app.search(app.search_seq + 1, &q, &Default::default());
                }
            }
            let shown: Vec<Symbol> = self.results.iter().take(6).cloned().collect();
            if down {
                self.selected = (self.selected + 1).min(shown.len().saturating_sub(1));
            }
            if up {
                self.selected = self.selected.saturating_sub(1);
            }
            if enter
                && search.has_focus()
                && let Some(s) = shown.get(self.selected)
            {
                self.add(s.clone());
                self.query.clear();
                search.request_focus();
            }
            if !q.is_empty() {
                ui.add_space(4.0);
                for (k, s) in shown.iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
                    let p = ui.painter();
                    let added = self.members.iter().any(|m| m.id == s.id);
                    let hover = crate::motion::hover(&resp);
                    let lit = if k == self.selected { 1.0 } else { hover };
                    p.rect_filled(r, 6, crate::motion::with_alpha(t.hover_wash(), lit));
                    app.logos.paint(p, t, s, r.left_center() + vec2(18.0, 0.0), 9.0);
                    p.text(
                        r.left_center() + vec2(34.0, 0.0),
                        Align2::LEFT_CENTER,
                        s.ticker(),
                        theme::medium(12.5),
                        t.text,
                    );
                    let desc = crate::format::elide_to(p, &s.description, &theme::regular(12.0), r.width() - 230.0);
                    p.text(
                        r.left_center() + vec2(110.0, 0.0),
                        Align2::LEFT_CENTER,
                        desc,
                        theme::regular(12.0),
                        t.text2,
                    );
                    p.text(
                        r.right_center() - vec2(10.0, 0.0),
                        Align2::RIGHT_CENTER,
                        if added { ph::CHECK } else { ph::PLUS },
                        theme::regular(13.0),
                        if added { t.accent } else { t.text3 },
                    );
                    p.text(
                        r.right_center() - vec2(34.0, 0.0),
                        Align2::RIGHT_CENTER,
                        s.exchange(),
                        theme::regular(11.5),
                        t.text3,
                    );
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.add(s.clone());
                    }
                }
            }
            ui.add_space(8.0);
            // Members as chips.
            if self.members.is_empty() {
                ui.label(egui::RichText::new(tr("No symbols yet")).color(t.text3).size(12.5));
            } else {
                let mut remove = None;
                // Rows laid out by hand from the chips' widths (the
                // wrapping layout grew the dialog sideways instead).
                let wrap_w = ui.available_width();
                let font = theme::medium(12.0);
                let widths: Vec<f32> = self
                    .members
                    .iter()
                    .map(|m| {
                        ui.painter()
                            .layout_no_wrap(m.ticker().to_string(), font.clone(), t.text)
                            .size()
                            .x
                            + 58.0
                    })
                    .collect();
                let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
                let mut x = 0.0;
                for (k, wd) in widths.iter().enumerate() {
                    if x + wd > wrap_w && !rows.last().is_some_and(|r| r.is_empty()) {
                        rows.push(Vec::new());
                        x = 0.0;
                    }
                    rows.last_mut().expect("a row").push(k);
                    x += wd + 6.0;
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .id_salt("index-members")
                    .max_height(120.0)
                    .show(ui, |ui| {
                        for row in rows {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                for k in row {
                                    let m = &self.members[k];
                                    let (r, resp) = ui.allocate_exact_size(vec2(widths[k], 26.0), Sense::hover());
                                    ui.painter().rect_filled(r, 6, t.hover);
                                    app.logos
                                        .paint(ui.painter(), t, m, r.left_center() + vec2(15.0, 0.0), 8.0);
                                    ui.painter().text(
                                        r.left_center() + vec2(29.0, 0.0),
                                        Align2::LEFT_CENTER,
                                        m.ticker(),
                                        font.clone(),
                                        t.text,
                                    );
                                    resp.tip(&m.id);
                                    let x =
                                        Rect::from_center_size(r.right_center() - vec2(13.0, 0.0), vec2(20.0, 20.0));
                                    let xr = ui
                                        .interact(x, ui.id().with(("index-chip-x", k)), Sense::click())
                                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    let over = crate::motion::hover(&xr);
                                    ui.painter()
                                        .rect_filled(x, 4, crate::motion::with_alpha(t.hover_wash(), over));
                                    ui.painter().text(
                                        x.center(),
                                        Align2::CENTER_CENTER,
                                        ph::X,
                                        theme::regular(12.0),
                                        lerp_color(t.text3, t.text, over),
                                    );
                                    if xr.clicked() {
                                        remove = Some(k);
                                    }
                                }
                            });
                            ui.add_space(2.0);
                        }
                    });
                if let Some(k) = remove {
                    self.members.remove(k);
                }
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                label(ui, tr("Weighting"));
                ui.label(egui::RichText::new(ph::INFO).color(t.text3))
                    .tip_ui(|ui| weighting_help(ui, t));
            });
            w::segmented(
                ui,
                t,
                &mut self.weighting,
                &[
                    (Weighting::FreeFloat, tr("Free float")),
                    (Weighting::MarketCap, tr("Full market cap")),
                    (Weighting::Equal, tr("Equal")),
                ],
            );
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                if let Some(ticker) = self.editing.clone() {
                    let label = if self.confirm_delete {
                        tr("Delete for good")
                    } else {
                        tr("Delete")
                    };
                    if w::button(ui, w::Kind::Danger, true, Some(ph::TRASH), label).clicked() {
                        if self.confirm_delete {
                            app.delete_index(&ticker);
                            done = Done::Close;
                        } else {
                            self.confirm_delete = true;
                        }
                    }
                }
                ui.add_space((ui.available_width() - 154.0).max(0.0));
                if w::secondary(ui, tr("Cancel")).clicked() {
                    done = Done::Close;
                }
                let ok = !self.name.trim().is_empty() && !self.members.is_empty();
                let verb = if self.editing.is_some() {
                    tr("Save")
                } else {
                    tr("Create")
                };
                if w::button(ui, w::Kind::Primary, ok, None, verb).clicked() && ok {
                    app.save_index(self);
                    done = Done::Close;
                }
            });
        }) {
            done = Done::Close;
        }
        done
    }
}

/// Tiles sized by `items`' weights, coloured by how `metric` stands among
/// them.
fn treemap(
    ui: &mut Ui,
    t: &Theme,
    logos: &crate::logos::Logos,
    items: &[(&TRow, f64)],
    metric: Metric,
    waiting: bool,
) -> Option<Click> {
    let area = ui.available_rect_before_wrap();
    let resp = ui.allocate_rect(area, Sense::click());
    let mut items: Vec<&(&TRow, f64)> = items.iter().filter(|(_, w)| w.is_finite() && *w > 0.0).collect();
    items.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    if items.is_empty() {
        if waiting {
            ui.put(area, |ui: &mut Ui| w::spinner(ui, 32.0, t.text));
        }
        return None;
    }
    let all: Vec<f64> = items.iter().map(|(r, _)| r.get(metric)).collect();
    let total: f64 = items.iter().map(|(_, w)| w).sum();
    let rects = squarify(&items.iter().map(|(_, w)| *w).collect::<Vec<_>>(), area);
    let p = ui.painter_at(area);
    let hover = resp.hover_pos();
    let mut click = None;
    let whole = p;
    for (nth, ((row, wgt), r)) in items.iter().zip(rects).enumerate() {
        let mut p = whole.clone();
        p.multiply_opacity(cursor::part(ui, cursor::Scene::Index, nth));
        let r = r.shrink(2.0);
        let v = row.get(metric);
        let fill = match metric.score(v, &all) {
            Some(s) => {
                let c = if s >= 0.0 { t.up() } else { t.down() };
                lerp_color(t.card, c, 0.12 + 0.4 * s.abs())
            }
            None => t.card,
        };
        p.rect_filled(r, 8, fill);
        let hot = hover.is_some_and(|h| r.contains(h));
        if hot {
            p.rect_stroke(r, 8, Stroke::new(1.5, t.text2), egui::StrokeKind::Inside);
        }
        if r.width() > 50.0 && r.height() > 34.0 {
            let big = (r.width().min(r.height() * 2.2) / 7.0).clamp(11.0, 19.0);
            let font = theme::semibold(big);
            let name = crate::format::elide_to(&p, &row.label, &font, r.width() - 14.0);
            let name = p.layout_no_wrap(name, font, t.text);
            let value = p.layout_no_wrap(metric.format(v), theme::regular((big * 0.78).max(10.5)), t.text2);
            let (mut name_c, mut value_c) = (r.center() - vec2(0.0, big * 0.55), r.center() + vec2(0.0, big * 0.65));
            // The logo in the corner, clear of the text: the text moves
            // down out of its way when there's room, else the logo goes.
            let logo = Rect::from_center_size(r.left_top() + vec2(16.0, 16.0), vec2(16.0, 16.0)).expand(3.0);
            let text = Rect::from_center_size(name_c, name.size()).union(Rect::from_center_size(value_c, value.size()));
            let mut show_logo = row.symbol.is_some() && r.height() > 46.0 && r.width() > 70.0;
            if show_logo && logo.intersects(text) {
                let down = logo.bottom() - text.top();
                if text.bottom() + down <= r.bottom() - 4.0 {
                    name_c.y += down;
                    value_c.y += down;
                } else {
                    show_logo = false;
                }
            }
            p.galley(name_c - name.size() / 2.0, name, t.text);
            p.galley(value_c - value.size() / 2.0, value, t.text2);
            if let Some(s) = row.symbol.as_ref().filter(|_| show_logo) {
                logos.paint(&p, t, s, r.left_top() + vec2(16.0, 16.0), 8.0);
            }
        }
        if hot {
            let share = crate::tip::row(tr("Share of the map"), &format!("{:.1}%", wgt / total * 100.0));
            let value = crate::tip::row(tr(metric.name()), &metric.format(v));
            let own = matches!(row.click, Some(Click::Symbol(_)));
            let name = row.symbol.as_ref().filter(|_| own).map_or(&row.label, |s| &s.id);
            let tip = crate::tip::titled(name, &format!("{value}\n{share}"));
            if resp.clone().tip(tip).clicked() {
                click = row.click.clone();
            }
        }
    }
    click
}

impl App {
    fn save_index(&mut self, e: &IndexEditor) {
        let ticker = self.upsert_index(e.editing.as_deref(), &e.name, e.members.clone(), e.weighting);
        self.mark_index(&ticker, e.mark.clone());
    }

    /// Gives an index its logo.
    pub(crate) fn mark_index(&mut self, ticker: &str, mark: Mark) {
        if let Some(d) = self.indices.defs.iter_mut().find(|d| d.ticker == ticker)
            && d.mark != mark
        {
            d.mark = mark;
            self.save_indices();
        }
    }

    /// Makes an index, or changes the one with ticker `editing`; opens it
    /// on the board and charts it once its weights are in. Its ticker.
    pub(crate) fn upsert_index(
        &mut self,
        editing: Option<&str>,
        name: &str,
        members: Vec<Symbol>,
        weighting: Weighting,
    ) -> String {
        let taken: Vec<String> = self
            .indices
            .defs
            .iter()
            .filter(|d| Some(d.ticker.as_str()) != editing)
            .map(|d| d.ticker.clone())
            .collect();
        let pos = editing.and_then(|t| self.indices.defs.iter().position(|d| d.ticker == t));
        let mut def = pos.map(|k| self.indices.defs[k].clone()).unwrap_or_default();
        let same = def.members == members && def.weighting == weighting;
        def.name = name.trim().to_string();
        if pos.is_none() {
            def.ticker = ticker_for(&def.name, &taken);
        }
        if !same {
            def.off.retain(|id| members.iter().any(|m| m.id == *id));
            def.members = members;
            def.weighting = weighting;
            // A new segment from today keeps the level (the divisor).
            def.pending = def.ready();
        }
        let ticker = def.ticker.clone();
        match pos {
            Some(k) => self.indices.defs[k] = def,
            None => self.indices.defs.push(def),
        }
        self.indices.compare = false;
        self.indices.open = Some(ticker.clone());
        self.indices.chart_when_ready = Some(ticker);
        self.save_indices();
        self.layout.tab = Some(crate::shell::Tab::Indices);
        self.indices_want();
        self.indices_settle();
        self.indices.open.clone().unwrap_or_default()
    }

    pub(crate) fn delete_index(&mut self, ticker: &str) {
        self.indices.defs.retain(|d| d.ticker != ticker);
        if self.indices.open.as_deref() == Some(ticker) {
            self.indices.open = self.indices.defs.first().map(|d| d.ticker.clone());
        }
        self.save_indices();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;

    fn bars(prices: &[f64]) -> Vec<Bar> {
        prices
            .iter()
            .enumerate()
            .map(|(i, p)| Bar {
                time: i as i64 * DAY,
                open: *p,
                high: *p,
                low: *p,
                close: *p,
                quote_volume: None,
                volume: 0.0,
            })
            .collect()
    }

    fn fund(shares: f64, float: f64) -> Fundamentals {
        Fundamentals {
            shares,
            float_shares: float,
            ..Default::default()
        }
    }

    fn def(ids: &[&str], w: Weighting) -> IndexDef {
        IndexDef {
            ticker: "T".into(),
            name: "T".into(),
            members: ids.iter().map(|id| Symbol::bare(id)).collect(),
            weighting: w,
            ..Default::default()
        }
    }

    #[test]
    fn a_live_price_moves_todays_bar_or_starts_it() {
        let mut b = bars(&[100.0, 110.0]);
        // Before the session: nothing.
        assert!(!take_quote(&mut b, None, 111.0));
        // Today's bar is the newest: its close follows.
        assert!(take_quote(&mut b, Some(DAY), 115.0));
        assert_eq!((b.len(), b[1].close, b[1].high), (2, 115.0, 115.0));
        assert!(!take_quote(&mut b, Some(DAY), 115.0));
        // The download ended yesterday: today's bar starts.
        assert!(take_quote(&mut b, Some(2 * DAY), 120.0));
        assert_eq!((b.len(), b[2].time, b[2].close), (3, 2 * DAY, 120.0));
        // A newer bar than the quote's day is left alone.
        assert!(!take_quote(&mut b, Some(DAY), 1.0));
        // The board follows: price and 1D from the moved bar.
        let d = def(&["A"], Weighting::Equal);
        let data: HashMap<String, MemberData> = [(
            "A".to_string(),
            MemberData {
                bars: Some(Ok(b)),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect();
        let row = &board_for(&d, &data, &HashMap::new(), &[], &mut None).rows[0];
        assert_eq!(row.price, 120.0);
        assert!((row.change - (120.0 / 115.0 - 1.0) * 100.0).abs() < 1e-9);
    }

    #[test]
    fn free_float_index_starts_at_its_base_and_keeps_its_level() {
        let (a, b, c) = (
            bars(&[100.0, 110.0, 121.0, 121.0]),
            bars(&[50.0, 50.0, 25.0, 25.0]),
            bars(&[10.0, 10.0, 10.0, 20.0]),
        );
        let map: HashMap<String, &[Bar]> = [("A", &a), ("B", &b), ("C", &c)]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.as_slice()))
            .collect();
        // A floats 10 of 40 shares (float cap 1000), B 20 of 20 (1000).
        let (fa, fb, fc) = (fund(40.0, 10.0), fund(20.0, 20.0), fund(100.0, 50.0));
        let funds: HashMap<String, Option<&Fundamentals>> = [("A", &fa), ("B", &fb), ("C", &fc)]
            .into_iter()
            .map(|(k, v)| (k.to_string(), Some(v)))
            .collect();
        let mut d = def(&["A", "B"], Weighting::FreeFloat);
        assert!(settle(&mut d, &map, &funds, &BTreeSet::new(), 0));
        let s = index_series(&d.segments, &map);
        assert!((s[0].close - 1000.0).abs() < 1e-9);
        // Day 2: A +21% on half the weight, B -50% on the other half.
        assert!((s[2].close - (1210.0 + 500.0) / 2.0).abs() < 1e-9);
        // Adding C on the last day: the level at the close before is kept.
        let before = s[2].close;
        d.members.push(Symbol::bare("C"));
        d.pending = true;
        assert!(settle(&mut d, &map, &funds, &BTreeSet::new(), 1));
        assert_eq!(d.segments.len(), 2);
        assert_eq!(d.segments[1].from, 3 * DAY);
        assert!((level_at(&d.segments, &map, 2 * DAY) - before).abs() < 1e-9);
        // C doubles on day 3; A and B are flat, so the index moves by C's weight.
        let s = index_series(&d.segments, &map);
        let wc = 50.0 * 10.0 / (10.0 * 121.0 + 20.0 * 25.0 + 50.0 * 10.0);
        assert!((s[3].close / s[2].close - (1.0 + wc)).abs() < 1e-9);
    }

    #[test]
    fn a_young_member_joins_after_it_lists() {
        let old = bars(&[100.0, 110.0, 120.0, 130.0]);
        let young: Vec<Bar> = bars(&[0.0, 0.0, 50.0, 55.0]).split_off(2);
        let map: HashMap<String, &[Bar]> = [
            ("OLD".to_string(), old.as_slice()),
            ("NEW".to_string(), young.as_slice()),
        ]
        .into_iter()
        .collect();
        let funds = HashMap::new();
        let none = BTreeSet::new();
        let closes = |d: &IndexDef| {
            index_series(&d.segments, &map)
                .iter()
                .map(|b| b.close)
                .collect::<Vec<_>>()
        };
        // The old member alone until the young
        // one's first close (day 2), then both, equal again, level kept.
        let mut d = def(&["OLD", "NEW"], Weighting::Equal);
        assert!(settle(&mut d, &map, &funds, &none, 0));
        assert_eq!(d.segments.len(), 2);
        assert_eq!(d.segments[1].from, 3 * DAY);
        let c = closes(&d);
        assert_eq!(c.len(), 4);
        // Day 3: 600 in each at day 2's close; old +8.33%, young +10%.
        let want = [1000.0, 1100.0, 1200.0, 600.0 * 130.0 / 120.0 + 600.0 * 55.0 / 50.0];
        for (a, b) in c.iter().zip(want) {
            assert!((a - b).abs() < 1e-9, "{c:?}");
        }
        assert!(!settle(&mut d, &map, &funds, &none, 0));
        // A save from 0.2.8 that had it hold the start is built again
        // the same way.
        let mut j = serde_json::to_value(&d).unwrap();
        assert!(j.get("start").is_none());
        j["start"] = serde_json::json!(["NEW"]);
        let mut old: IndexDef = serde_json::from_value(j).unwrap();
        old.migrate();
        assert!(!old.ready());
        assert!(settle(&mut old, &map, &funds, &none, 0));
        assert_eq!(closes(&old), c);
        // Left out: the old member's whole history alone.
        d.off = vec!["NEW".into()];
        d.rebuild();
        assert!(settle(&mut d, &map, &funds, &none, 0));
        assert_eq!(d.segments[0].members, ["OLD"]);
        assert_eq!(closes(&d), vec![1000.0, 1100.0, 1200.0, 1300.0]);
    }

    #[test]
    fn a_day_only_the_old_members_traded_is_kept() {
        // NEW lists on day 2 and doesn't trade on day 3; OLD rises on day 3.
        let old = bars(&[100.0, 110.0, 120.0, 130.0, 130.0, 130.0]);
        let mut young = bars(&[0.0, 0.0, 50.0, 0.0, 50.0, 50.0]);
        young.retain(|b| b.time == 2 * DAY || b.time >= 4 * DAY);
        let map: HashMap<String, &[Bar]> = [
            ("OLD".to_string(), old.as_slice()),
            ("NEW".to_string(), young.as_slice()),
        ]
        .into_iter()
        .collect();
        let mut d = def(&["OLD", "NEW"], Weighting::Equal);
        assert!(settle(&mut d, &map, &HashMap::new(), &BTreeSet::new(), 0));
        assert_eq!((d.segments[1].from, d.segments[1].anchor_time), (4 * DAY, 3 * DAY));
        let c: Vec<f64> = index_series(&d.segments, &map).iter().map(|b| b.close).collect();
        // Day 3's rise stays; nothing moved after it.
        assert_eq!(c.len(), 6);
        for (a, b) in c.iter().zip([1000.0, 1100.0, 1200.0, 1300.0, 1300.0, 1300.0]) {
            assert!((a - b).abs() < 1e-9, "{c:?}");
        }
    }

    #[test]
    fn the_index_p_e_counts_what_it_holds() {
        let f = |cap: f64, earn: f64| Fundamentals {
            market_cap: cap,
            pe: cap / earn,
            ..Default::default()
        };
        // Equal weight holds ten times the share of the small company.
        let mut out = HashMap::new();
        index_fundamentals(&[(f(1000.0, 100.0), 1.0), (f(100.0, 1.0), 10.0)], &mut out);
        assert!((out[&Metric::Pe] - 2000.0 / 110.0).abs() < 1e-9);
        // One stock: its own P/E.
        index_fundamentals(&[(f(1000.0, 40.0), 0.3)], &mut out);
        assert!((out[&Metric::Pe] - 25.0).abs() < 1e-9);
    }

    #[test]
    fn older_saves_are_built_again_and_spans_read_plainly() {
        let mut d: IndexDef =
            serde_json::from_str(r#"{"ticker":"T","segments":[{"from":0,"members":["A"],"units":[1.0]}]}"#).unwrap();
        d.migrate();
        assert!(d.segments.is_empty() && d.chain == CHAIN);
        let y = (365.25 * 86_400_000.0) as i64;
        assert_eq!(span_label(0, y * 15 / 2, false), "7.5 yrs");
        assert_eq!(span_label(0, y, false), "1 yr");
        assert_eq!(span_label(0, y * 12, true), "12+ yrs");
        assert_eq!(span_label(0, 240 * 86_400_000, false), "8 mo");
    }

    #[test]
    fn a_member_without_prices_is_left_out() {
        let a = bars(&[100.0, 110.0]);
        let map: HashMap<String, &[Bar]> = [("A".to_string(), a.as_slice())].into_iter().collect();
        let fa = fund(10.0, 10.0);
        let funds: HashMap<String, Option<&Fundamentals>> = [("A".to_string(), Some(&fa))].into_iter().collect();
        let failed: BTreeSet<String> = ["GONE".to_string()].into_iter().collect();
        let mut d = def(&["A", "GONE"], Weighting::FreeFloat);
        assert!(settle(&mut d, &map, &funds, &failed, 0));
        assert_eq!(d.segments[0].members, ["A"]);
        let s = index_series(&d.segments, &map);
        assert!((s[1].close - 1100.0).abs() < 1e-9);
    }

    /// Prices that only failed to load (no connection, a busy service)
    /// change nothing: the index waits, with its members and weights.
    #[test]
    fn a_member_that_failed_to_load_stays_in() {
        let a = bars(&[100.0, 110.0, 120.0]);
        let b = bars(&[50.0, 50.0, 100.0]);
        let with = |r: Result<Vec<Bar>, String>| MemberData {
            bars: Some(r),
            ..Default::default()
        };
        let funds = HashMap::new();
        let mut d = def(&["A", "B"], Weighting::Equal);
        let both: HashMap<String, MemberData> = [("A".into(), with(Ok(a.clone()))), ("B".into(), with(Ok(b)))].into();
        assert!(settle(&mut d, &bars_of(&both), &funds, &without_prices(&both), 0));
        let before = serde_json::to_string(&d.segments).unwrap();
        for e in ["Couldn't reach Yahoo. Check the connection.", "Yahoo is busy (429)."] {
            let one: HashMap<String, MemberData> =
                [("A".into(), with(Ok(a.clone()))), ("B".into(), with(Err(e.into())))].into();
            assert!(!settle(&mut d, &bars_of(&one), &funds, &without_prices(&one), 0));
            assert_eq!(serde_json::to_string(&d.segments).unwrap(), before);
            // Nor does a new index start without it.
            let mut new = def(&["A", "B"], Weighting::Equal);
            assert!(!settle(&mut new, &bars_of(&one), &funds, &without_prices(&one), 0));
            assert!(!new.ready());
        }
        let e = format!(
            "{}. It may have been renamed or delisted.",
            opentern_data::provider::GONE
        );
        let one: HashMap<String, MemberData> = [("A".into(), with(Ok(a))), ("B".into(), with(Err(e)))].into();
        assert!(settle(&mut d, &bars_of(&one), &funds, &without_prices(&one), 0));
        assert_eq!(d.segments.last().unwrap().members, ["A"]);
    }

    #[test]
    fn a_split_adjusted_in_later_rescales_units() {
        let a = bars(&[100.0, 100.0]);
        let map: HashMap<String, &[Bar]> = [("A".to_string(), a.as_slice())].into_iter().collect();
        let mut seg = Segment {
            from: i64::MIN,
            members: vec!["A".into()],
            units: vec![5.0],
            anchor_time: 0,
            // Set when the price was 200, before a 2:1 split.
            anchors: vec![200.0],
            made: 0,
        };
        assert!(adjust_for_splits(&mut seg, &map));
        assert_eq!(seg.units[0], 10.0);
        assert_eq!(seg.anchors[0], 100.0);
        assert!(!adjust_for_splits(&mut seg, &map));
    }

    #[test]
    fn rebalances_on_nse_dates() {
        let ms = |y, m, d| {
            jiff::civil::date(y, m, d)
                .to_zoned(jiff::tz::TimeZone::UTC)
                .unwrap()
                .timestamp()
                .as_millisecond()
        };
        assert_eq!(rebalance_due(ms(2026, 4, 2), ms(2026, 9, 30)), None);
        assert_eq!(rebalance_due(ms(2026, 4, 2), ms(2026, 10, 29)), Some(ms(2026, 10, 1)));
        assert_eq!(rebalance_due(ms(2025, 1, 1), ms(2026, 5, 1)), Some(ms(2026, 4, 1)));
    }

    #[test]
    fn missing_numbers_are_not_zero() {
        let f = Fundamentals {
            gross_margin: 0.0,
            ebitda_margin: 0.0,
            ev_ebitda: 1028.5,
            ebit_margin: 0.3,
            pat_margin: 0.2,
            ..Default::default()
        };
        let g = clean(&f);
        assert!(g.gross_margin.is_nan() && g.ebitda_margin.is_nan() && g.ev_ebitda.is_nan());
        assert_eq!(g.ebit_margin, 0.3);
    }

    #[test]
    fn formula_charts_through_the_hub() {
        let seg = Segment {
            members: vec!["NSE:M&M".into(), "NSE:B".into()],
            units: vec![0.5, 0.000001],
            ..Default::default()
        };
        let (e, legs) = opentern_data::expr::parse(&seg.formula()).unwrap();
        assert_eq!(legs, ["NSE:M&M", "NSE:B"]);
        assert!((e.eval(&[10.0, 1_000_000.0]) - 6.0).abs() < 1e-9);
        assert_eq!(ticker_for("Nifty Auto", &["NIFTYAUTO".into()]), "NIFTYAUTO2");
    }

    #[test]
    fn scores_rank_lower_ratios_better() {
        let pe = [10.0, 20.0, 30.0, -5.0];
        assert_eq!(Metric::Pe.score(10.0, &pe), Some(1.0));
        assert_eq!(Metric::Pe.score(-5.0, &pe), Some(-1.0));
        assert_eq!(Metric::GrossMargin.score(30.0, &[10.0, 30.0]), Some(1.0));
        assert!(Metric::Ret1M.score(-2.0, &[4.0, -2.0]).unwrap() < 0.0);
    }

    #[test]
    fn treemap_fills_its_rect() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 200.0));
        let tiles = squarify(&[50.0, 25.0, 15.0, 10.0], r);
        let area: f32 = tiles.iter().map(|t| t.area()).sum();
        assert!((area - r.area()).abs() < 1.0);
        assert!(tiles.iter().all(|t| r.expand(0.01).contains_rect(*t)));
    }
}

#[cfg(test)]
mod incremental {
    use super::*;

    const DAY: i64 = 86_400_000;

    /// A made-up random walk of `n` daily bars.
    fn walk(n: usize, seed: &mut u64) -> Vec<Bar> {
        let mut p = 100.0;
        (0..n)
            .map(|i| {
                *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                p *= 1.0 + ((*seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5) * 0.04;
                Bar {
                    time: i as i64 * DAY,
                    open: p,
                    high: p * 1.01,
                    low: p * 0.99,
                    close: p,
                    quote_volume: None,
                    volume: 1e5,
                }
            })
            .collect()
    }

    /// Many indices of many members, settled; the members' data as the app
    /// keeps it.
    fn universe(n_idx: usize, per: usize, n_bars: usize) -> (Vec<IndexDef>, HashMap<String, MemberData>) {
        let mut seed = 7u64;
        let mut data: HashMap<String, MemberData> = HashMap::new();
        for k in 0..n_idx * per {
            // Some members list later, so indices have several segments.
            let mut b = walk(n_bars, &mut seed);
            if k % 4 == 1 {
                b.drain(..n_bars / 3);
            }
            let f = Fundamentals {
                shares: 1e8,
                float_shares: 5e7,
                market_cap: 1e10,
                pe: 20.0,
                ..Default::default()
            };
            data.insert(
                format!("NSE:S{k}"),
                MemberData {
                    bars: Some(Ok(b)),
                    fund: Some(Ok(f)),
                    fund_price: 100.0,
                    hist: 1,
                    stamp: 1,
                    ..Default::default()
                },
            );
        }
        let bars = bars_of(&data);
        let funds: HashMap<String, Option<&Fundamentals>> = data
            .iter()
            .map(|(k, d)| (k.clone(), d.fund.as_ref().and_then(|f| f.as_ref().ok())))
            .collect();
        let defs = (0..n_idx)
            .map(|i| {
                let mut d = IndexDef {
                    ticker: format!("T{i}"),
                    name: format!("T{i}"),
                    members: (0..per)
                        .map(|j| Symbol::bare(&format!("NSE:S{}", i * per + j)))
                        .collect(),
                    weighting: Weighting::FreeFloat,
                    ..Default::default()
                };
                assert!(settle(&mut d, &bars, &funds, &BTreeSet::new(), 0));
                d
            })
            .collect();
        (defs, data)
    }

    fn indices(defs: Vec<IndexDef>, data: HashMap<String, MemberData>) -> Indices {
        Indices {
            defs,
            open: None,
            compare: true,
            map: false,
            period: Period::Day,
            zoom: None,
            map_board: None,
            data,
            seq: 0,
            view: View::Table,
            charts: ChartState::default(),
            from_all: false,
            sets: HashMap::new(),
            metric: Metric::Ret1M,
            sort: (None, true),
            version: 0,
            tick: 1,
            refreshed: None,
            members: HashMap::new(),
            calcs: HashMap::new(),
            chart_when_ready: None,
            rebalancing: None,
            search: None,
            unsettled: false,
            looked: None,
            stirred: false,
        }
    }

    /// Every number on every board, by index and row.
    fn numbers(ix: &Indices) -> Vec<(String, Vec<f64>)> {
        let mut out: Vec<(String, Vec<f64>)> = ix
            .calcs
            .iter()
            .map(|(t, c)| {
                let b = &c.board;
                let mut v = vec![b.value, b.change, b.total_cap];
                v.extend(Metric::ALL.iter().map(|m| b.index.get(m).copied().unwrap_or(f64::NAN)));
                for r in &b.rows {
                    v.extend([r.price, r.change, r.weight, r.market_cap]);
                    v.extend(Metric::ALL.iter().map(|m| r.values.get(m).copied().unwrap_or(f64::NAN)));
                }
                (t.clone(), v)
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    fn same(a: &[(String, Vec<f64>)], b: &[(String, Vec<f64>)]) {
        assert_eq!(a.len(), b.len());
        for ((ta, va), (tb, vb)) in a.iter().zip(b) {
            assert_eq!(ta, tb);
            for (x, y) in va.iter().zip(vb) {
                assert!(
                    (x.is_nan() && y.is_nan()) || x == y || ((x - y) / y).abs() < 1e-12,
                    "{ta}: {x} vs {y}"
                );
            }
        }
    }

    /// Live prices step the kept numbers on; the result is the same as
    /// working everything out from scratch, day after day.
    #[test]
    fn live_prices_give_what_a_full_rebuild_gives() {
        let (defs, data) = universe(4, 5, 600);
        let mut live = indices(defs.clone(), data.clone());
        live.refresh(None);
        let mut seed = 99u64;
        for step in 0..12 {
            // Every member moves; every third step a new day starts.
            let ids: Vec<String> = live.data.keys().cloned().collect();
            for id in &ids {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let k = 1.0 + ((seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5) * 0.02;
                let Some(Ok(b)) = &mut live.data.get_mut(id).unwrap().bars else {
                    unreachable!()
                };
                let last = b.last().unwrap().close * k;
                let today = b.last().unwrap().time + if step % 3 == 2 { DAY } else { 0 };
                let prev = if step % 3 == 2 {
                    b.last().unwrap().close
                } else {
                    b[b.len() - 2].close
                };
                assert!(take_quote(b, Some(today), last));
                live.data.get_mut(id).unwrap().prev = Some((today, prev));
                live.touch(id, false);
            }
            live.refresh(None);
            // From scratch: same data, nothing kept.
            let mut fresh = indices(live.defs.clone(), live.data.clone());
            fresh.refresh(None);
            same(&numbers(&live), &numbers(&fresh));
        }
        // A new history download starts that member's steps over.
        let id = "NSE:S0".to_string();
        if let Some(Ok(b)) = &mut live.data.get_mut(&id).unwrap().bars {
            for x in b.iter_mut().take(10) {
                x.close *= 2.0;
            }
        }
        live.touch(&id, true);
        live.refresh(None);
        let mut fresh = indices(live.defs.clone(), live.data.clone());
        fresh.refresh(None);
        same(&numbers(&live), &numbers(&fresh));
    }

    /// RSI and the averages from kept steps equal the built-in indicators
    /// run over the whole history.
    #[test]
    fn kept_steps_match_the_built_ins() {
        let mut seed = 3u64;
        let mut bars = walk(1500, &mut seed);
        let mut steps = None;
        let tf = Timeframe::parse("1D").unwrap();
        for k in 0..5 {
            if k > 0 {
                let t = bars.last().unwrap().time + DAY;
                let c = bars.last().unwrap().close * 1.01;
                bars.push(Bar {
                    time: t,
                    open: c,
                    high: c,
                    low: c,
                    close: c,
                    quote_volume: None,
                    volume: 0.0,
                });
            }
            let mut out = HashMap::new();
            price_measures(&bars, &mut steps, &mut out);
            let sess = opentern_series::study::sessions(&bars, tf, &jiff::tz::TimeZone::UTC);
            let rsi = crate::screener::builtin_last("rsi", None, &bars, &sess, tf);
            assert!((out[&Metric::Rsi] - rsi).abs() < 1e-9, "{} vs {rsi}", out[&Metric::Rsi]);
            for (m, len) in [(Metric::Sma50, 50), (Metric::Sma200, 200)] {
                let sma = crate::screener::builtin_last("sma", Some(len), &bars, &sess, tf);
                let want = (bars.last().unwrap().close / sma - 1.0) * 100.0;
                assert!((out[&m] - want).abs() < 1e-9, "{m:?}: {} vs {want}", out[&m]);
            }
        }
    }

    /// The incremental history equals the one worked out in full.
    #[test]
    fn index_history_from_a_day_on_equals_the_whole() {
        let (defs, data) = universe(3, 6, 800);
        let bars = bars_of(&data);
        for d in &defs {
            let whole = index_series(&d.segments, &bars);
            assert!(!whole.is_empty());
            let from = whole[whole.len() - 40].time;
            assert_eq!(index_series_from(&d.segments, &bars, whole.clone(), from), whole);
        }
    }

    fn bar(day: i64, close: f64) -> Bar {
        Bar {
            time: day * DAY,
            open: close,
            high: close,
            low: close,
            close,
            quote_volume: None,
            volume: 1.0,
        }
    }

    fn member(bars: Vec<Bar>, fund: Option<Fundamentals>) -> MemberData {
        MemberData {
            bars: Some(Ok(bars)),
            fund: fund.map(Ok),
            bars_at: Some(Instant::now()),
            hist: 1,
            stamp: 1,
            ..Default::default()
        }
    }

    fn company(shares: f64, price: f64, currency: &str) -> Fundamentals {
        Fundamentals {
            shares,
            float_shares: shares,
            market_cap: shares * price,
            pe: 10.0,
            price,
            currency: currency.into(),
            ..Default::default()
        }
    }

    fn settled(d: &mut IndexDef, data: &HashMap<String, MemberData>) -> bool {
        let bars = bars_of(data);
        let funds = data
            .iter()
            .filter_map(|(k, d)| Some((k.clone(), d.fund.as_ref()?.as_ref().ok())));
        settle(d, &bars, &funds.collect(), &without_prices(data), 0)
    }

    fn index_of(ids: &[&str], weighting: Weighting) -> IndexDef {
        IndexDef {
            ticker: "X".into(),
            name: "X".into(),
            members: ids.iter().map(|id| Symbol::bare(id)).collect(),
            weighting,
            ..Default::default()
        }
    }

    #[test]
    fn the_first_and_last_day_they_share() {
        let bars = |days: &[i64]| days.iter().map(|d| bar(*d, 1.0)).collect::<Vec<_>>();
        let legs = [
            bars(&[1, 2, 4, 5, 7, 9]),
            bars(&[2, 3, 5, 6, 7, 8]),
            bars(&[0, 2, 5, 7, 10]),
        ];
        let ids: Vec<String> = (0..3).map(|k| k.to_string()).collect();
        let all: HashMap<String, &[Bar]> = ids.iter().cloned().zip(legs.iter().map(Vec::as_slice)).collect();
        for (from, want) in [
            (i64::MIN, Some(2)),
            (3 * DAY, Some(5)),
            (5 * DAY, Some(5)),
            (8 * DAY, None),
        ] {
            assert_eq!(first_common(&ids, &all, from), want.map(|d| d * DAY));
        }
        for (before, want) in [
            (i64::MAX, Some(7)),
            (7 * DAY, Some(5)),
            (5 * DAY, Some(2)),
            (2 * DAY, None),
        ] {
            assert_eq!(last_common(&ids, &all, before), want.map(|d| d * DAY));
        }
        assert_eq!(first_common(&["gone".into()], &all, 0), None);
        assert_eq!(last_common(&[], &all, 9 * DAY), None);
    }

    /// The index moves by its members' moves, each by its weight, and no
    /// index is shown from an older day while one of them still loads.
    #[test]
    fn the_index_moves_as_its_members_do() {
        let mut d = index_of(&["NSE:A", "NSE:B"], Weighting::MarketCap);
        let mut data: HashMap<String, MemberData> = [
            (
                "NSE:A".into(),
                member(
                    vec![bar(0, 50.0), bar(1, 100.0), bar(2, 110.0)],
                    Some(company(3.0, 110.0, "INR")),
                ),
            ),
            // Lists a day later, so the index has two segments.
            (
                "NSE:B".into(),
                member(vec![bar(1, 200.0), bar(2, 190.0)], Some(company(1.0, 190.0, "INR"))),
            ),
        ]
        .into();
        assert!(settled(&mut d, &data));
        assert_eq!(d.segments.len(), 2);
        // The exchange counts A from 104, not from its last bar.
        data.get_mut("NSE:A").unwrap().prev = Some((2 * DAY, 104.0));
        let board = |data: &HashMap<String, MemberData>| {
            let mut ix = indices(vec![d.clone()], data.clone());
            (ix.board("X").unwrap(), ix)
        };
        let (b, mut ix) = board(&data);
        let before: f64 = 3.0 * 104.0 + 200.0;
        assert!(
            (b.change - ((330.0 + 190.0) / before - 1.0) * 100.0).abs() < 1e-9,
            "{}",
            b.change
        );
        assert!((b.rows[0].change - (110.0 / 104.0 - 1.0) * 100.0).abs() < 1e-9);
        // The map says the same.
        let day = Period::Day.index();
        assert!((ix.map_board().changes["X"][day] - b.change).abs() < 1e-9);
        // B's prices aren't in yet: no number, not the one of day 0.
        let mut half = data.clone();
        half.get_mut("NSE:B").unwrap().bars = None;
        let (b, _) = board(&half);
        assert!(b.value.is_nan() && b.change.is_nan() && b.waiting > 0);
    }

    /// Members in different currencies weigh what their caps are worth.
    #[test]
    fn caps_in_two_currencies_are_weighed_in_one() {
        let mut d = index_of(&["NASDAQ:A", "NSE:B"], Weighting::MarketCap);
        let mut data: HashMap<String, MemberData> = [
            (
                "NASDAQ:A".into(),
                member(vec![bar(1, 10.0), bar(2, 10.0)], Some(company(100.0, 10.0, "USD"))),
            ),
            (
                "NSE:B".into(),
                member(vec![bar(1, 80.0), bar(2, 80.0)], Some(company(1000.0, 80.0, "INR"))),
            ),
        ]
        .into();
        // It waits for the rate, which it asks for.
        assert!(d.needs(&data).iter().any(|s| s.id == "FX:USDINR"));
        assert!(!settled(&mut d, &data));
        data.insert("FX:USDINR".into(), member(vec![bar(2, 80.0)], None));
        assert!(settled(&mut d, &data) && d.exchanged && !d.equal_fallback);
        let mut ix = indices(vec![d.clone()], data.clone());
        let b = ix.board("X").unwrap();
        // 1,000 dollars each.
        assert!((b.rows[0].weight - 50.0).abs() < 1e-9 && (b.rows[1].weight - 50.0).abs() < 1e-9);
        assert!((b.total_cap - 2000.0).abs() < 1e-9);
        // One weighted before (as if rupees were dollars) is set right.
        d.exchanged = false;
        assert!(settled(&mut d, &data) && d.exchanged);
        assert!(!settled(&mut d, &data), "once");
        // Pence are pounds.
        let rate = |p: &str| (p == "FX:GBPUSD").then_some(1.25);
        assert!((exchange("GBp", "USD", rate) - 0.0125).abs() < 1e-12);
        assert_eq!(exchange("USD", "USD", rate), 1.0);
    }

    /// A live price goes on the day it's from; one on another footing than
    /// the history (a split) waits for a new history.
    #[test]
    fn a_live_price_goes_on_its_own_day() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        // Wednesday 2 December 2026; NSE trades from 03:45 to 10:00 UTC.
        let (tue, wed) = (ms("2026-12-01T00:00:00Z"), ms("2026-12-02T00:00:00Z"));
        let days = |last: i64| vec![bar(last / DAY - 1, 90.0), bar(last / DAY, 100.0)];
        let mut d = member(days(tue), None);
        let m = Market::India;
        // Before the open the price is Tuesday's close; the auction's isn't.
        assert!(d.quote(m, 101.0, 90.0, ms("2026-12-02T02:00:00Z")));
        assert_eq!((d.days().unwrap().len(), d.change()), (2, (101.0 / 90.0 - 1.0) * 100.0));
        assert!(!d.quote(m, 140.0, 101.0, ms("2026-12-02T03:40:00Z")));
        // In the session it starts the day.
        assert!(d.quote(m, 102.0, 101.0, ms("2026-12-02T04:00:00Z")));
        assert_eq!(d.days().unwrap().last().unwrap().time, wed);
        // The close it's measured from may change alone.
        assert!(d.quote(m, 102.0, 100.5, ms("2026-12-02T04:01:00Z")));
        assert!((d.change() - (102.0 / 100.5 - 1.0) * 100.0).abs() < 1e-9);
        // Split 2:1 overnight: held till the history is asked for again.
        let next = ms("2026-12-03T04:00:00Z");
        assert!(!d.quote(m, 52.0, 51.0, next) && d.odd.is_some());
        assert_eq!(d.days().unwrap().last().unwrap().close, 102.0);
        d.bars = Some(Ok(vec![bar(tue / DAY, 50.5), bar(wed / DAY, 51.0)]));
        d.bars_at = Some(Instant::now());
        assert!(d.quote(m, 52.0, 51.0, next) && d.odd.is_none());
        assert!((d.change() - (52.0 / 51.0 - 1.0) * 100.0).abs() < 1e-9);
        // Gold and currencies move too.
        let mut g = member(days(wed), None);
        assert!(g.quote(Market::Forex, 101.0, 90.0, ms("2026-12-02T15:00:00Z")));
        assert_eq!(g.days().unwrap().len(), 2);
        assert!(g.quote(Market::Forex, 101.0, 101.0, ms("2026-12-03T15:00:00Z")));
        assert_eq!(g.days().unwrap().len(), 3);
    }

    /// A future's prices are 10 minutes old: the new day, from 18:00 New York,
    /// starts with its own first price, not with the last day's.
    #[test]
    fn a_late_price_goes_on_the_day_it_traded() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let wed = ms("2026-12-02T00:00:00Z") / DAY;
        let es = Market::of(&Symbol::bare("CME_MINI:ES1!"));
        let mut d = member(vec![bar(wed - 1, 100.0), bar(wed, 100.2)], None);
        d.late = 600_000;
        // Wednesday's last trades, in after its close at 17:00 (22:00 UTC).
        assert!(d.quote(es, 100.3, 100.0, ms("2026-12-02T22:05:00Z")));
        assert!(!d.quote(es, 100.3, 100.0, ms("2026-12-02T23:09:00Z")));
        assert_eq!(d.days().unwrap().len(), 2);
        assert!(d.quote(es, 100.4, 100.3, ms("2026-12-02T23:10:00Z")));
        let days = d.days().unwrap();
        assert_eq!((days.len(), days[1].close, days[2].open), (3, 100.3, 100.4));
        assert_eq!(days[2].time, (wed + 1) * DAY);
    }

    /// How long Compare's numbers take, as the maintainer's 63 indices of
    /// 575 stocks: `cargo test --release -p opentern --bin opentern
    /// indices_timing -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn indices_timing() {
        let (defs, data) = universe(63, 9, 6000);
        // One member's history comes in: every index looks whether its
        // weights are due.
        let (bars, mut all) = (bars_of(&data), defs.clone());
        let funds: HashMap<String, Option<&Fundamentals>> = data
            .iter()
            .map(|(k, d)| (k.clone(), d.fund.as_ref().and_then(|f| f.as_ref().ok())))
            .collect();
        let now = all[0].segments.last().unwrap().made;
        let t = Instant::now();
        for d in &mut all {
            assert!(!settle(d, &bars, &funds, &BTreeSet::new(), now));
        }
        println!("weights looked at for every index: {:?}", t.elapsed());
        for threads in [1, 4, 0] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
            let mut ix = indices(defs.clone(), data.clone());
            let t = Instant::now();
            pool.install(|| ix.refresh(None));
            let first = t.elapsed();
            // A 30-second batch: every member gets a live price.
            let ids: Vec<String> = ix.data.keys().cloned().collect();
            let t = Instant::now();
            for id in &ids {
                let Some(Ok(b)) = &mut ix.data.get_mut(id).unwrap().bars else {
                    unreachable!()
                };
                let last = b.last().unwrap().close * 1.001;
                let today = b.last().unwrap().time;
                take_quote(b, Some(today), last);
                ix.touch(id, false);
            }
            pool.install(|| ix.refresh(None));
            let batch = t.elapsed();
            // One member's price.
            let t = Instant::now();
            ix.touch("NSE:S0", false);
            pool.install(|| ix.refresh(None));
            let one = t.elapsed();
            // Nothing changed (every frame while the table shows).
            let t = Instant::now();
            ix.refresh(None);
            let idle = t.elapsed();
            println!(
                "threads {}: first load {first:?}, 30 s batch (all 575 move) {batch:?}, one price {one:?}, nothing new {idle:?}",
                if threads == 0 {
                    "all".to_string()
                } else {
                    threads.to_string()
                }
            );
        }
    }
}
