//! Other symbols' and timeframes' bars for Pine `request.security`. A
//! script that asks for a series it doesn't have gets `na` and lists it
//! (`PineStudy::wanted`); this fetches it into the shared `Feeds`
//! (`opentern_pine::Env::feeds`, one store for every chart) and reruns the
//! scripts. Feeds a script on a chart reads are refreshed once a minute, so
//! realtime values keep moving; the others stop. A first load replays the scripts over its history; a refresh
//! only steps them over the newest bars (see `App::update_pine`).

use crate::app::App;
use crate::chart::profile::{Inner, Need};
use opentern_core::calendar::Market;
use opentern_core::{Bar, Symbol, Timeframe, Unit};
use opentern_data::hub::Like;
use opentern_pine::{Cut, PineStudy, Want};
use opentern_series::study::Daily;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Fetch sequence numbers for feeds start here (the screener and the
/// Strategy Lab use lower ranges).
pub const SEQ_BASE: u64 = 1 << 42;
const DAILY: Timeframe = Timeframe {
    count: 1,
    unit: Unit::Day,
};
pub(crate) const REFRESH: Duration = Duration::from_secs(60);

pub struct FeedReq {
    pub symbol: String,
    pub tf: Timeframe,
    /// How its bars are made (as the chart's own, for some).
    like: Like,
    seq: u64,
    /// A first, short fetch of just what's on screen, while the whole
    /// history comes in.
    first: Option<u64>,
    asked: Instant,
    pending: bool,
    /// The most bars that came in so far.
    count: usize,
    /// The most bars asked for: `count` once they're in. A failed fetch
    /// leaves `count` as it was, so the history is asked for again
    /// (issue #147: it used to count as had, and older bars never came).
    want: usize,
    /// The last whole fetch failed: tried again after `REFRESH`.
    failed: bool,
    /// When its newest bars came (ms).
    at: i64,
    /// What it had was from before the chart's first bar: the scripts run
    /// from their first bar once it's back, whatever changed.
    again: bool,
}

#[derive(Default)]
pub struct FeedState {
    pub reqs: HashMap<String, FeedReq>,
    next_seq: u64,
}

/// Bars of a longer interval to have from before the chart's first bar: a
/// 200-week average is whole from the chart's first bar on, and a long EMA
/// has settled.
const BEFORE: usize = 2_000;
/// A feed this many bars short of what's needed is close enough.
pub(crate) const SHORT: usize = 100;

/// How many bars of `tf` cover the chart's history, with some warm-up: up
/// to 20,000, or for a timeframe below the chart's (`request.security_lower_tf`,
/// the bar magnifier) TradingView's 200,000.
pub(crate) fn bars_needed(chart: &[Bar], chart_tf: Timeframe, tf: Timeframe) -> usize {
    let span = match (chart.first(), chart.last()) {
        (Some(a), Some(b)) => (b.time - a.time).max(0),
        _ => 0,
    };
    let ms = tf.millis().unwrap_or(30 * 86_400_000).max(1);
    let lower = chart_tf.millis().is_none_or(|c| ms < c);
    let most = if lower { 200_000 } else { 20_000 };
    let warm = match chart_tf.millis() {
        Some(c) if ms > c => BEFORE,
        _ => 300,
    };
    ((span / ms) as usize + warm).clamp(300, most)
}

/// Fetches this long or longer show their newest part first.
const LONG: usize = 8_000;
/// Bars of it before what's on screen: more than a day of minutes, so a
/// volume delta that starts over each day is whole on the days shown.
const LEAD: usize = 2_000;

/// How many bars of `tf` a first look needs: from the chart's bar `left`
/// (the leftmost on screen) to now. `None` when the whole fetch is short, or
/// the look would be most of it.
fn first_look(chart: &[Bar], left: usize, tf: Timeframe, count: usize) -> Option<usize> {
    let (a, b) = (chart.get(left)?, chart.last()?);
    let n = ((b.time - a.time).max(0) / tf.millis()?.max(1)) as usize + LEAD;
    (count >= LONG && n * 2 <= count).then_some(n)
}

/// How the studies have to catch up with a feed response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CatchUp {
    /// The feed is new, or the response changed its history: a study has to
    /// run it from the first bar.
    Replay,
    /// The stored history stands; only its newest bars are new or revised,
    /// which stepping the forming bar takes in.
    Step,
    /// Nothing changed.
    None,
}

/// Stores a feed response and says how the scripts have to catch up.
///
/// A response is the newest `count` bars, so as time moves on its oldest
/// bars fall off the front while the stored feed's own history is kept: a
/// `request.security` context reads a feed by index, so replacing the
/// vector with the shifted window would make every bar after the drop look
/// like a different one. The stored feed therefore takes only the new and
/// revised bars at its end; a response that rewrote or reaches further back
/// than the stored history replaces it and is replayed.
pub(crate) fn store_feed(feeds: &mut HashMap<String, Arc<Vec<Bar>>>, key: &str, bars: Vec<Bar>) -> CatchUp {
    let Some(old) = feeds.get(key) else {
        feeds.insert(key.to_string(), Arc::new(bars));
        return CatchUp::Replay;
    };
    // An empty answer says nothing about the bars there are.
    if bars.is_empty() {
        return CatchUp::None;
    }
    match merge_feed(old, &bars) {
        None => {
            feeds.insert(key.to_string(), Arc::new(bars));
            CatchUp::Replay
        }
        Some(merged) if merged.as_slice() == old.as_slice() => CatchUp::None,
        Some(merged) => {
            feeds.insert(key.to_string(), Arc::new(merged));
            CatchUp::Step
        }
    }
}

/// The stored feed with a response's new and revised bars at its end, or
/// `None` when the response rewrote (or goes further back than) that history.
fn merge_feed(old: &[Bar], bars: &[Bar]) -> Option<Vec<Bar>> {
    let last = old.last()?;
    let first = bars.first()?;
    // The stored history has to overlap the response: one that has moved
    // past it (a long sleep) or starts before it can't be merged by time.
    if first.time > last.time {
        return None;
    }
    let start = old.binary_search_by_key(&first.time, |b| b.time).ok()?;
    let mut merged = old.to_vec();
    for (j, b) in bars.iter().enumerate() {
        match merged.get(start + j) {
            Some(had) => {
                if had.time != b.time {
                    return None;
                }
                // Only the forming (last) bar may still change; a correction
                // further back means the history the studies ran on is wrong.
                if had != b {
                    if start + j + 1 != old.len() {
                        return None;
                    }
                    merged[start + j] = *b;
                }
            }
            None => merged.push(*b),
        }
    }
    Some(merged)
}

/// The symbol a script's string means: a full id, or a bare ticker resolved
/// against the symbols that are known (as formulas are).
pub(crate) fn resolve(text: &str, more: impl IntoIterator<Item = Symbol>) -> Symbol {
    let mut known: Vec<Symbol> = opentern_core::starter_watchlist();
    known.extend(more);
    // Exchange prefixes are TradingView's in any case ("Binance:…").
    let text = match text.trim().split_once(':') {
        Some((ex, t)) if ex.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
            format!("{}:{t}", ex.to_ascii_uppercase())
        }
        _ => text.trim().to_string(),
    };
    let id = opentern_data::expr::resolve(&text, &known);
    known.into_iter().find(|s| s.id == id).unwrap_or_else(|| {
        let mut s = Symbol::bare(&id);
        s.timezone = opentern_data::expr::guess_tz(&id);
        s
    })
}

/// How to fetch what a script off the charts reads: it never runs on bars
/// adjusted for dividends.
pub(crate) fn like_of(cut: Cut) -> Like {
    Like {
        ext: cut.extended,
        adjust: None,
    }
}

/// The feeds a script asked for and doesn't have, and the longer bars of its
/// own symbol it starts with (there or not).
pub(crate) fn missing_feeds(inst: &opentern_series::study::Instance) -> impl Iterator<Item = String> {
    let p = inst.latest_state().and_then(|s| s.downcast_ref::<PineStudy>());
    p.into_iter()
        .flat_map(|p| p.wanted().iter().chain(p.older()))
        .map(Want::key)
}

impl App {
    /// [`resolve`], with the watchlists' symbols known.
    pub(crate) fn feed_symbol(&self, text: &str) -> Symbol {
        let listed = self.watchlists.iter().flat_map(|w| w.symbols());
        resolve(text, listed.chain([self.chart.symbol.clone()]))
    }

    /// Whether study `uid` still waits for bars its requests read (new ones
    /// of a feed it has don't count): what it says until they're in isn't
    /// what it will say.
    pub(crate) fn waits_for_feeds(&self, uid: u64) -> bool {
        self.chart.studies.iter().find(|s| s.uid == uid).is_some_and(|s| {
            missing_feeds(&s.inst).any(|key| {
                let r = self.feeds_state.reqs.get(&key);
                r.is_none_or(|r| r.pending && !r.failed && (r.count == 0 || r.again))
            })
        })
    }

    /// Asks for what this chart's scripts want; refreshes feeds in use.
    pub(crate) fn request_feeds(&mut self) {
        let mut wanted: Vec<Want> = Vec::new();
        let mut read: HashSet<String> = HashSet::new();
        // A strategy waits for all of it: trades on half its history would
        // be wrong ones.
        let mut whole: HashSet<String> = HashSet::new();
        // Longer bars of this symbol, from before the chart's first.
        let mut older: Vec<Want> = Vec::new();
        for s in &self.chart.studies {
            if let Some(p) = s.inst.latest_state().and_then(|a| a.downcast_ref::<PineStudy>()) {
                wanted.extend(p.wanted().iter().cloned());
                // What it reads may have been asked for by a shorter chart.
                wanted.extend(p.read_feeds().iter().cloned());
                older.extend(p.older().iter().cloned());
                if p.broker().is_some() {
                    whole.extend(p.wanted().iter().map(Want::key));
                }
                read.extend(p.wanted().iter().chain(p.read_feeds()).map(Want::key));
            }
        }
        if let Some((feeds, more)) = self.debug_feeds() {
            read.extend(feeds.iter().map(Want::key));
            wanted.extend(feeds.iter().cloned());
            older.extend(more.iter().cloned());
        }
        self.lend_daily();
        self.lend_next();
        let daily = self.daily_need();
        let now = Instant::now();
        let inner = self.inner_needs();
        self.lend_inner(&inner);
        let count_for = |tf| bars_needed(&self.chart.bars, self.chart.tf, tf);
        let left = (self.chart.view.right - self.visible_bars()).max(0.0) as usize;
        let first_bar = self.chart.bars.first().map(|b| b.time);
        let mut sends = Vec::new();
        for (k, want) in wanted.iter().chain(&older).cloned().enumerate() {
            let key = want.key();
            // (Asked for before the chart's dividends changed: it runs again
            // with the new ones, and asks for those.)
            let Some(like) = self.chart.like(want.cut) else {
                continue;
            };
            let Want { symbol: sym, tf, .. } = want;
            let count = count_for(tf);
            let st = &mut self.feeds_state;
            if let Some(r) = st.reqs.get_mut(&key) {
                // One fetched before the chart's first bar says nothing of
                // the bars between them.
                let stale = k >= wanted.len() && !r.failed && first_bar.is_some_and(|t| r.at < t);
                if r.pending || (r.failed && now - r.asked <= REFRESH) || !(stale || r.count + SHORT < count) {
                    continue;
                }
                r.again |= stale;
                r.asked = now;
                r.pending = true;
                r.want = count;
                sends.push((r.seq, r.symbol.clone(), r.tf, count, r.like.clone()));
                continue;
            }
            st.next_seq += 1;
            let seq = SEQ_BASE + st.next_seq;
            let look =
                first_look(&self.chart.bars, left, tf, count).filter(|_| !whole.contains(&key) && k < wanted.len());
            let first = look.map(|n| {
                st.next_seq += 1;
                let seq = SEQ_BASE + st.next_seq;
                sends.push((seq, sym.clone(), tf, n, like.clone()));
                seq
            });
            st.reqs.insert(
                key,
                FeedReq {
                    symbol: sym.clone(),
                    tf,
                    like: like.clone(),
                    seq,
                    first,
                    asked: now,
                    pending: true,
                    count: 0,
                    want: count,
                    failed: false,
                    at: 0,
                    again: false,
                },
            );
            sends.push((seq, sym, tf, count, like));
        }
        // The symbol's daily bars, for the built-ins that read them, as far
        // back as they need (more than a script asked for, perhaps).
        if let Some((key, count)) = daily {
            // For ADJ alone, they only move on until they reach the newest
            // dividend, and while the bar it's in is the newest.
            let ex = self.chart.newest_dividend();
            let newest = self.chart.bars.last().map(|b| b.time);
            if self.chart.studies.iter().any(|s| s.inst.wants_daily().is_some())
                || ex.is_some_and(|ex| {
                    let had = self.chart.daily.as_ref().and_then(|(_, d)| d.bars.last());
                    had.is_none_or(|b| b.time < ex) || newest.is_some_and(|t| t < ex)
                })
            {
                read.insert(key.clone());
            }
            let st = &mut self.feeds_state;
            match st.reqs.get_mut(&key) {
                Some(r) if r.pending || r.count >= count => {}
                Some(r) if r.failed && now - r.asked <= REFRESH => {}
                Some(r) => {
                    r.asked = now;
                    r.pending = true;
                    r.want = count;
                    sends.push((r.seq, r.symbol.clone(), r.tf, count, Like::default()));
                }
                None => {
                    st.next_seq += 1;
                    let seq = SEQ_BASE + st.next_seq;
                    let symbol = self.chart.symbol.id.clone();
                    sends.push((seq, symbol.clone(), DAILY, count, Like::default()));
                    st.reqs.insert(
                        key,
                        FeedReq {
                            symbol,
                            tf: DAILY,
                            like: Like::default(),
                            seq,
                            first: None,
                            asked: now,
                            pending: true,
                            count: 0,
                            want: count,
                            failed: false,
                            at: 0,
                            again: false,
                        },
                    );
                }
            }
        }
        // The smaller bars its volume profiles are built from.
        for (key, need) in &inner {
            let st = &mut self.feeds_state;
            // Some more than now, so moving back a little asks for nothing.
            let count = need.count + need.count / 2;
            match st.reqs.get_mut(key) {
                Some(r) if r.pending => {}
                Some(r) if r.count >= need.count => {
                    // Only what's new; the rest stands.
                    if now - r.asked > REFRESH {
                        r.asked = now;
                        r.pending = true;
                        let had = self.feeds.read().unwrap_or_else(|e| e.into_inner());
                        let since = had.get(key).and_then(|b| b.last()).map(|b| b.time);
                        let ms = r.tf.millis().unwrap_or(60_000).max(1);
                        let tail = since.map_or(r.count, |t| {
                            let ago = jiff::Timestamp::now().as_millisecond() - t;
                            (ago.max(0) / ms) as usize + 50
                        });
                        sends.push((r.seq, r.symbol.clone(), r.tf, tail.min(r.count), Like::default()));
                    }
                }
                Some(r) if r.failed && now - r.asked <= REFRESH => {}
                Some(r) => {
                    r.asked = now;
                    r.pending = true;
                    r.want = count;
                    sends.push((r.seq, r.symbol.clone(), r.tf, count, Like::default()));
                }
                None => {
                    st.next_seq += 1;
                    let seq = SEQ_BASE + st.next_seq;
                    let symbol = self.chart.symbol.id.clone();
                    sends.push((seq, symbol.clone(), need.tf, count, Like::default()));
                    st.reqs.insert(
                        key.clone(),
                        FeedReq {
                            symbol,
                            tf: need.tf,
                            like: Like::default(),
                            seq,
                            first: None,
                            asked: now,
                            pending: true,
                            count: 0,
                            want: count,
                            failed: false,
                            at: 0,
                            again: false,
                        },
                    );
                }
            }
        }
        // Refresh the minute-old feeds this chart's scripts read. Any other
        // is another chart's to refresh, or nobody's (issue #131).
        for (key, r) in &mut self.feeds_state.reqs {
            if !r.pending && now - r.asked > REFRESH && read.contains(key) {
                r.asked = now;
                r.pending = true;
                r.want = count_for(r.tf);
                sends.push((r.seq, r.symbol.clone(), r.tf, r.want, r.like.clone()));
            }
        }
        for (seq, sym, tf, count, like) in sends {
            let symbol = self.feed_symbol(&sym);
            self.hub.send(opentern_data::Request::Fetch {
                seq,
                symbol,
                tf,
                count,
                like,
            });
        }
    }

    /// The smaller bars the chart's volume profiles need, with their feeds'
    /// keys: their own, as a script's feed of the same interval may have to
    /// reach further back.
    fn inner_needs(&self) -> Vec<(String, Need)> {
        let right = self.chart.view.right;
        let left = (right - self.visible_bars()).max(0.0) as usize;
        self.chart
            .inner_needs(left, right.max(0.0).ceil() as usize)
            .into_iter()
            .map(|n| {
                let key = opentern_pine::feed_key(&self.chart.symbol.id, n.tf);
                (format!("{key}|profile"), n)
            })
            .collect()
    }

    /// Hands the chart the smaller bars that are in. The ones it had stay
    /// until those it needs now are.
    fn lend_inner(&mut self, needs: &[(String, Need)]) {
        let chart = &mut self.chart;
        let mine = |i: &Inner| i.symbol == chart.symbol.id && i.chart_tf == chart.tf;
        if needs.is_empty() {
            chart.inner.clear();
            return;
        }
        chart.inner.retain(mine);
        let feeds = self.feeds.read().unwrap_or_else(|e| e.into_inner());
        if needs.iter().all(|(k, _)| feeds.contains_key(k)) {
            chart.inner.retain(|i| needs.iter().any(|(_, n)| n.tf == i.tf));
        }
        for (key, need) in needs {
            let Some(bars) = feeds.get(key) else { continue };
            if chart.inner.iter().any(|i| Arc::ptr_eq(&i.bars, bars)) {
                continue;
            }
            let market = Market::of(&chart.symbol);
            let keys = crate::chart::profile::inner_keys(market, &chart.sym_tz, chart.tf, need.tf, bars);
            chart.inner.retain(|i| i.tf != need.tf);
            chart.inner.push(Inner {
                symbol: chart.symbol.id.clone(),
                chart_tf: chart.tf,
                tf: need.tf,
                bars: bars.clone(),
                keys,
            });
        }
    }

    /// The feed with this chart's symbol's daily bars, and how many of them
    /// its built-ins need, when any reads them (`Study::wants_daily`) or
    /// ADJ does (`Chart::adjusts_by_days`).
    fn daily_need(&self) -> Option<(String, usize)> {
        let adj = self.chart.adjusts_by_days().then_some(30);
        let studies = self.chart.studies.iter().filter_map(|s| s.inst.wants_daily());
        let before = studies.chain(adj).max()?;
        let first = self.chart.bars.first()?.time;
        let now = jiff::Timestamp::now().as_millisecond();
        let days = ((now - first).max(0) / 86_400_000) as usize;
        let key = opentern_pine::feed_key(&self.chart.symbol.id, DAILY);
        Some((key, (days + before).clamp(300, 20_000)))
    }

    /// Hands the chart its symbol's daily bars once they're in, and runs
    /// the studies that were waiting for them.
    fn lend_daily(&mut self) {
        let Some((key, _)) = self.daily_need() else { return };
        let Some(bars) = self.feeds.read().unwrap_or_else(|e| e.into_inner()).get(&key).cloned() else {
            return;
        };
        let symbol = &self.chart.symbol;
        let had = self.chart.daily.as_ref().filter(|(id, _)| *id == symbol.id);
        if had.is_some_and(|(_, d)| Arc::ptr_eq(&d.bars, &bars)) {
            return;
        }
        let waiting = had.is_none();
        let market = Market::of(symbol);
        let tz = self.chart.sym_tz.clone();
        let day = move |t: i64| crate::chart::trading_day(market, &tz, t);
        let id = symbol.id.clone();
        let old = had.map(|(_, d)| d.bars.clone());
        self.chart.daily = Some((
            id,
            Daily {
                bars,
                day: Arc::new(day),
            },
        ));
        if waiting {
            let uids: Vec<u64> = self
                .chart
                .studies
                .iter()
                .filter(|s| s.inst.wants_daily().is_some())
                .map(|s| s.uid)
                .collect();
            self.rerun_pine(&uids);
        }
        self.chart.days_came(old.as_ref().map(|b| &b[..]));
    }

    /// Steps the studies again when the market closes or opens, for those
    /// that draw the next session's levels.
    fn lend_next(&mut self) {
        if !self.chart.studies.iter().any(|s| s.inst.reads_next()) {
            return;
        }
        let next = self.chart.next_session();
        if next != self.chart.next_lent {
            self.chart.next_lent = next;
            self.chart.update_studies();
        }
    }

    /// A feed arrived: store it and bring every chart's Pine scripts up to
    /// date. The first bars a feed brings (and any response that corrected
    /// its history) are replayed; a refresh only steps the studies over the
    /// newest bars.
    pub(crate) fn feed_fetched(&mut self, seq: u64, result: Result<Vec<Bar>, String>) {
        let mine = |r: &FeedReq| r.seq == seq || r.first == Some(seq);
        let Some((key, req)) = self.feeds_state.reqs.iter_mut().find(|(_, r)| mine(r)) else {
            return;
        };
        if req.first == Some(seq) {
            req.first = None;
            // The whole history came first, or is still to come.
            if !req.pending || result.as_ref().map_or(true, Vec::is_empty) {
                return;
            }
        } else {
            req.pending = false;
            match &result {
                Ok(_) => {
                    req.at = jiff::Timestamp::now().as_millisecond();
                    req.count = req.count.max(req.want);
                    req.failed = false;
                }
                Err(_) => req.failed = true,
            }
        }
        let bars = match result {
            Ok(b) => b,
            // A refresh that failed (a network blip) keeps the bars the
            // scripts have; the next refresh tries again.
            Err(e) => {
                crate::diag::crumb(format!("couldn't load {key} for a script: {e}"));
                return;
            }
        };
        let again = !req.pending && std::mem::take(&mut req.again);
        let key = key.clone();
        let catch_up = {
            let mut feeds = self.feeds.write().unwrap_or_else(|e| e.into_inner());
            match store_feed(&mut feeds, &key, bars) {
                CatchUp::Step if again => CatchUp::Replay,
                c => c,
            }
        };
        // Only the scripts that read this feed need to move: a symbol picked
        // on one chart must not re-run the others' indicators.
        match catch_up {
            // The feed's history is new or was corrected: run those scripts
            // from the first bar (on a worker, so this is quick).
            CatchUp::Replay => {
                self.all_charts(|a| {
                    a.lend_daily();
                    let uids = a.feed_readers(&key);
                    a.rerun_pine(&uids);
                });
                self.debug_feed_came(&key);
            }
            // Only the newest bars are new: step the forming bar again.
            CatchUp::Step => self.all_charts(|a| {
                a.lend_daily();
                if !a.feed_readers(&key).is_empty() {
                    a.update_pine();
                }
            }),
            CatchUp::None => {}
        }
    }

    /// The scripts on this chart that read the feed `key` (or asked for it):
    /// a feed that changed only needs them redone.
    fn feed_readers(&self, key: &str) -> Vec<u64> {
        let reads = |p: &PineStudy| {
            p.wanted()
                .iter()
                .chain(p.read_feeds())
                .chain(p.older())
                .any(|w| w.key() == key)
        };
        let daily = opentern_pine::feed_key(&self.chart.symbol.id, DAILY) == key;
        self.chart
            .studies
            .iter()
            .filter(|s| {
                if daily && s.inst.wants_daily().is_some() {
                    return true;
                }
                s.inst
                    .latest_state()
                    .and_then(|st| st.downcast_ref::<PineStudy>())
                    .is_some_and(reads)
            })
            .map(|s| s.uid)
            .collect()
    }

    /// Recomputes Pine studies `uids` from the first bar (a feed they read
    /// first arrived, or its history changed). The studies that read their
    /// plots follow (`Chart::set_inputs`).
    pub(crate) fn rerun_pine(&mut self, uids: &[u64]) {
        for &uid in uids {
            if let Some(ins) = self
                .chart
                .studies
                .iter()
                .find(|s| s.uid == uid)
                .map(|s| s.inst.inputs.clone())
            {
                self.chart.set_inputs(uid, &ins);
            }
        }
    }

    /// Steps this chart's studies over the existing bars again (the call the
    /// tick path makes), so a `request.security` context takes in the feed
    /// bars that arrived since: only the forming bar runs again, not the
    /// whole history (`rerun_pine`).
    fn update_pine(&mut self) {
        self.chart.update_studies();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentern_series::study::sessions;

    fn bar(time: i64, close: f64) -> Bar {
        Bar {
            time,
            open: close,
            high: close,
            low: close,
            close,
            quote_volume: None,
            volume: 1.0,
        }
    }

    fn stored(feeds: &HashMap<String, Arc<Vec<Bar>>>, key: &str) -> Vec<Bar> {
        feeds.get(key).map(|b| b.as_ref().clone()).unwrap_or_default()
    }

    /// Issue #131: only feeds a script on the chart reads are asked for
    /// again; one left from a script that's gone stays idle.
    #[test]
    fn only_feeds_in_use_are_refreshed() {
        let mut d = crate::drive::Driver::new("feeds-in-use");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("reads.pine"),
            "//@version=6\nindicator(\"Reads\")\nplot(request.security(\"ETHUSDT\", timeframe.period, close))\n",
        )
        .unwrap();
        d.app.add_script("reads.pine");
        d.wait(|a| {
            a.feeds_state
                .reqs
                .iter()
                .any(|(k, r)| !r.pending && !a.feed_readers(k).is_empty())
        });
        let used = d.app.feeds_state.reqs.keys().next().unwrap().clone();
        let old = Instant::now() - REFRESH * 3;
        let left = opentern_pine::feed_key("SOLUSDT", d.app.chart.tf);
        d.app.feeds_state.reqs.insert(
            left.clone(),
            FeedReq {
                symbol: "SOLUSDT".into(),
                tf: d.app.chart.tf,
                like: Like::default(),
                seq: 1,
                first: None,
                asked: old,
                pending: false,
                count: 0,
                want: 0,
                failed: false,
                at: 0,
                again: false,
            },
        );
        d.app.feeds_state.reqs.get_mut(&used).unwrap().asked = old;
        d.app.request_feeds();
        assert!(d.app.feeds_state.reqs[&used].pending, "in use: refreshed");
        assert!(!d.app.feeds_state.reqs[&left].pending, "read by nobody: idle");
    }

    /// A long history (the minute bars under a volume delta) shows its
    /// newest part first; a short one comes at once.
    #[test]
    fn a_long_feed_shows_its_newest_part_first() {
        let m15: Vec<Bar> = (0..5_000).map(|i| bar(i * 900_000, 1.0)).collect();
        let tf = Timeframe::parse("1").unwrap();
        let count = bars_needed(&m15, Timeframe::parse("15").unwrap(), tf);
        assert!(count > 75_000);
        let look = first_look(&m15, 4_850, tf, count).unwrap();
        assert!((4_000..5_000).contains(&look), "{look}");
        assert_eq!(first_look(&m15, 0, tf, count), None, "all of it is on screen");
        assert_eq!(first_look(&m15, 4_990, tf, 1_000), None);

        let mut d = crate::drive::Driver::new("feeds-first-look");
        let key = two_scripts(&mut d);
        let all = d.app.feeds.read().unwrap()[&key].as_ref().clone();
        d.app.feeds.write().unwrap().remove(&key);
        let r = d.app.feeds_state.reqs.get_mut(&key).unwrap();
        (r.seq, r.first, r.pending) = (SEQ_BASE + 900, Some(SEQ_BASE + 901), true);
        let newest = all[all.len() - 5..].to_vec();
        d.app.feed_fetched(SEQ_BASE + 901, Ok(newest.clone()));
        assert_eq!(*d.app.feeds.read().unwrap()[&key], newest);
        assert!(d.app.feeds_state.reqs[&key].pending, "the rest is on its way");
        d.app.feed_fetched(SEQ_BASE + 900, Ok(all.clone()));
        assert_eq!(*d.app.feeds.read().unwrap()[&key], all);
        assert!(!d.app.feeds_state.reqs[&key].pending);
        // A first look that comes after the whole changes nothing.
        d.app.feeds_state.reqs.get_mut(&key).unwrap().first = Some(SEQ_BASE + 901);
        d.app.feed_fetched(SEQ_BASE + 901, Ok(newest));
        assert_eq!(*d.app.feeds.read().unwrap()[&key], all);
    }

    #[test]
    fn an_empty_refresh_keeps_the_bars() {
        let mut feeds = HashMap::new();
        let bars = vec![bar(0, 1.0), bar(60_000, 2.0)];
        assert_eq!(store_feed(&mut feeds, "ETHUSDT|5", Vec::new()), CatchUp::Replay);
        assert_eq!(store_feed(&mut feeds, "ETHUSDT|5", Vec::new()), CatchUp::None);
        assert_eq!(store_feed(&mut feeds, "ETHUSDT|5", bars.clone()), CatchUp::Replay);
        assert_eq!(store_feed(&mut feeds, "ETHUSDT|5", Vec::new()), CatchUp::None);
        assert_eq!(stored(&feeds, "ETHUSDT|5"), bars);
    }

    #[test]
    fn a_first_load_replays_and_an_unchanged_refresh_does_nothing() {
        let mut feeds = HashMap::new();
        let bars = vec![bar(0, 1.0), bar(60_000, 2.0)];
        assert_eq!(store_feed(&mut feeds, "ETHUSDT|5", bars.clone()), CatchUp::Replay);
        assert_eq!(store_feed(&mut feeds, "ETHUSDT|5", bars.clone()), CatchUp::None);
        assert_eq!(stored(&feeds, "ETHUSDT|5"), bars);
    }

    #[test]
    fn a_refresh_steps_over_the_new_bars_and_keeps_the_history() {
        let mut feeds = HashMap::new();
        let old = vec![bar(0, 1.0), bar(60_000, 2.0), bar(120_000, 3.0)];
        assert_eq!(store_feed(&mut feeds, "ETHUSDT|5", old.clone()), CatchUp::Replay);
        // A minute later the source sends the newest bars again: its window
        // has moved on by one, the forming bar closed and a new one started.
        let refresh = vec![bar(60_000, 2.0), bar(120_000, 3.5), bar(180_000, 4.0)];
        assert_eq!(store_feed(&mut feeds, "ETHUSDT|5", refresh), CatchUp::Step);
        // The oldest bar stays (the contexts read a feed by index); the
        // revised and the new bar are taken.
        assert_eq!(
            stored(&feeds, "ETHUSDT|5"),
            vec![bar(0, 1.0), bar(60_000, 2.0), bar(120_000, 3.5), bar(180_000, 4.0)]
        );
    }

    #[test]
    fn a_corrected_or_longer_history_replays() {
        let mut feeds = HashMap::new();
        let old = vec![bar(0, 1.0), bar(60_000, 2.0), bar(120_000, 3.0)];
        assert_eq!(store_feed(&mut feeds, "A|5", old), CatchUp::Replay);
        // A closed bar (not the one still forming) was corrected.
        let corrected = vec![bar(60_000, 2.5), bar(120_000, 3.0), bar(180_000, 4.0)];
        assert_eq!(store_feed(&mut feeds, "A|5", corrected.clone()), CatchUp::Replay);
        assert_eq!(stored(&feeds, "A|5"), corrected);
        // A history that reaches further back can't be merged by time.
        let longer = vec![bar(-60_000, 0.5), bar(0, 1.0), bar(60_000, 2.5)];
        assert_eq!(store_feed(&mut feeds, "A|5", longer.clone()), CatchUp::Replay);
        assert_eq!(stored(&feeds, "A|5"), longer);
        // Neither can one that no longer overlaps (the app slept).
        let past = vec![bar(600_000, 9.0)];
        assert_eq!(store_feed(&mut feeds, "A|5", past.clone()), CatchUp::Replay);
        assert_eq!(stored(&feeds, "A|5"), past);
    }

    /// A refresh of a loaded feed steps the chart's scripts over the forming
    /// bar instead of replaying them: rerun_pine goes through set_inputs,
    /// which bumps chart.changed, while the stepping path changes only the
    /// studies' outputs. The new feed bars must show up in them all the same.
    #[test]
    fn a_feed_refresh_steps_the_chart_scripts_instead_of_replaying_them() {
        use crate::drive::Driver;

        let mut d = Driver::new("feeds-refresh");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("sec.pine"),
            "//@version=5\nindicator(\"Sec\")\nplot(request.security(\"ETHUSDT\", \"5\", close), \"ETH\")\nplot(request.security(\"SOLUSDT\", \"15\", close), \"SOL\")\n",
        )
        .unwrap();
        d.app.add_script("sec.pine");
        let id = "pine:sec.pine";
        // The first load comes through the hub: the script replays on it.
        d.wait(|a| {
            a.chart.studies.iter().find(|s| s.meta().id == id).is_some_and(|s| {
                let n = s.inst.out.plots[0].len();
                n > 10 && !s.inst.out.plots[0][n - 2].is_nan()
            })
        });
        let key = d
            .app
            .feeds
            .read()
            .unwrap()
            .keys()
            .find(|k| k.starts_with("ETHUSDT|"))
            .cloned()
            .expect("the feed was loaded");
        let old = d.app.feeds.read().unwrap()[&key].as_ref().clone();
        assert!(old.len() > 10);
        let tf = d.app.feeds_state.reqs[&key].tf;
        let step = tf.millis().expect("a 5m feed");
        // What the source sends a minute later: the newest bars one bar on,
        // the bar that was forming closed and a new one started.
        let mut refresh: Vec<Bar> = old[1..].to_vec();
        let closed = refresh.last_mut().unwrap();
        closed.close += 2.0;
        closed.high = closed.high.max(closed.close);
        closed.low = closed.low.min(closed.close);
        let closed_close = closed.close;
        let closed_time = closed.time;
        refresh.push(bar(closed_time + step, closed_close));

        // Answer it the way the hub does.
        let symbol = d.app.feeds_state.reqs[&key].symbol.clone();
        let seq = SEQ_BASE + d.app.feeds_state.next_seq + 1;
        d.app.feeds_state.next_seq += 1;
        let now = Instant::now();
        d.app.feeds_state.reqs.insert(
            key.clone(),
            FeedReq {
                symbol,
                tf,
                like: Like::default(),
                seq,
                first: None,
                asked: now,
                pending: true,
                count: 0,
                want: 0,
                failed: false,
                at: 0,
                again: false,
            },
        );
        let before = d.app.chart.changed;
        d.app.feed_fetched(seq, Ok(refresh.clone()));
        assert_eq!(d.app.chart.changed, before, "a refresh replayed the scripts");

        // Their newest values are the ones a replay over the feed as it now
        // stands gives (the refreshed bar was stepped in) ...
        let (meta, inputs, got) = {
            let study = d.app.chart.studies.iter().find(|s| s.meta().id == id).unwrap();
            (study.meta(), study.inst.inputs.clone(), study.inst.out.plots[0].clone())
        };
        let script = d
            .app
            .scripts
            .iter()
            .find(|r| r.file == "sec.pine")
            .and_then(|r| r.pine.clone())
            .expect("a compiled script");
        let mut replay = opentern_series::study::Instance::with_factory(meta, &inputs, script.factory());
        let sess = sessions(&d.app.chart.bars, d.app.chart.tf, &d.app.chart.sym_tz);
        replay.recompute(&d.app.chart.bars, &sess, d.app.chart.tf);
        let want = &replay.out.plots[0];
        assert_eq!(got.len(), want.len());
        for i in 0..got.len() {
            let (a, b) = (got[i], want[i]);
            assert!(
                (a.is_nan() && b.is_nan()) || (a - b).abs() < 1e-9,
                "bar {i}: stepped {a} vs replayed {b}"
            );
        }
        assert!(
            (got.last().unwrap() - closed_close).abs() < 1e-9,
            "the refreshed bar wasn't stepped in"
        );

        // A feed the script asked for but nobody had seen: its bars are
        // history, so the script replays.
        let key = opentern_pine::feed_key("SOLUSDT", Timeframe::parse("15").unwrap());
        let seq = SEQ_BASE + d.app.feeds_state.next_seq + 1;
        d.app.feeds_state.next_seq += 1;
        d.app.feeds_state.reqs.insert(
            key.to_string(),
            FeedReq {
                symbol: "SOLUSDT".to_string(),
                tf,
                like: Like::default(),
                seq,
                first: None,
                asked: now,
                pending: true,
                count: 0,
                want: 0,
                failed: false,
                at: 0,
                again: false,
            },
        );
        let before = d.app.chart.changed;
        d.app.feed_fetched(seq, Ok(refresh));
        assert!(d.app.chart.changed > before, "a first load didn't replay the scripts");
        assert_eq!(d.app.panics, 0);
    }

    /// A feed no chart's scripts read must not re-run any chart: picking a
    /// symbol on one chart used to replay the other charts' indicators too.
    #[test]
    fn a_feed_no_chart_reads_reruns_nothing() {
        use crate::drive::Driver;
        let mut d = Driver::new("feeds-only-readers");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("sec.pine"),
            "//@version=5\nindicator(\"Sec\")\nplot(request.security(\"ETHUSDT\", \"5\", close), \"ETH\")\n",
        )
        .unwrap();
        d.app.add_script("sec.pine");
        let id = "pine:sec.pine";
        d.wait(|a| {
            a.chart.studies.iter().find(|s| s.meta().id == id).is_some_and(|s| {
                let n = s.inst.out.plots[0].len();
                n > 10 && !s.inst.out.plots[0][n - 2].is_nan()
            })
        });
        // A feed for a symbol no script on this chart asks for.
        let tf = Timeframe::parse("5").unwrap();
        let seq = SEQ_BASE + d.app.feeds_state.next_seq + 1;
        d.app.feeds_state.next_seq += 1;
        let now = Instant::now();
        d.app.feeds_state.reqs.insert(
            opentern_pine::feed_key("SOLUSDT", tf),
            FeedReq {
                symbol: "SOLUSDT".to_string(),
                tf,
                like: Like::default(),
                seq,
                first: None,
                asked: now,
                pending: true,
                count: 0,
                want: 0,
                failed: false,
                at: 0,
                again: false,
            },
        );
        let before = d.app.chart.changed;
        d.app.feed_fetched(seq, Ok(vec![bar(0, 1.0), bar(300_000, 2.0)]));
        assert_eq!(d.app.chart.changed, before, "a feed nobody reads re-ran a chart");
        assert_eq!(d.app.panics, 0);
    }

    /// Answers the loaded feed `key` with `result`, the way the hub does
    /// (a fresh request, then its reply).
    fn answer(d: &mut crate::drive::Driver, key: &str, result: Result<Vec<Bar>, String>) {
        let (symbol, tf) = {
            let r = &d.app.feeds_state.reqs[key];
            (r.symbol.clone(), r.tf)
        };
        d.app.feeds_state.next_seq += 1;
        let seq = SEQ_BASE + d.app.feeds_state.next_seq;
        let now = Instant::now();
        d.app.feeds_state.reqs.insert(
            key.to_string(),
            FeedReq {
                symbol,
                tf,
                like: Like::default(),
                seq,
                first: None,
                asked: now,
                pending: true,
                count: 0,
                want: 0,
                failed: false,
                at: 0,
                again: false,
            },
        );
        d.app.feed_fetched(seq, result);
    }

    /// No script's run is under way.
    fn idle(a: &crate::app::App) -> bool {
        a.chart.studies.iter().all(|s| !a.chart.computing(s.uid))
    }

    /// The plot `k` of the study made from `file`.
    fn plot_of(d: &crate::drive::Driver, file: &str, k: usize) -> Vec<f64> {
        plot_of_app(&d.app, file, k)
    }

    fn plot_of_app(a: &crate::app::App, file: &str, k: usize) -> Vec<f64> {
        let id = format!("pine:{file}");
        let s = a
            .chart
            .studies
            .iter()
            .find(|s| s.meta().id == id)
            .expect("the script is on");
        s.inst.out.plots[k].clone()
    }

    /// A chart with a script that reads ETHUSDT's 5-minute bars and one that
    /// reads no feed, both plotting when they last ran (`timenow`), once the
    /// feed is in. Returns the feed's key.
    fn two_scripts(d: &mut crate::drive::Driver) -> String {
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("reads.pine"),
            "//@version=5\nindicator(\"Reads\")\nplot(request.security(\"ETHUSDT\", \"5\", close))\nplot(timenow)\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("other.pine"),
            "//@version=5\nindicator(\"Other\")\nplot(timenow)\n",
        )
        .unwrap();
        d.app.add_script("reads.pine");
        d.app.add_script("other.pine");
        d.wait(|a| {
            let ready = |id: &str| {
                a.chart.studies.iter().any(|s| {
                    s.meta().id == id
                        && s.inst
                            .out
                            .plots
                            .first()
                            .is_some_and(|p| p.len() > 10 && !p[p.len() - 2].is_nan())
                })
            };
            ready("pine:reads.pine") && ready("pine:other.pine") && idle(a)
        });
        let feeds = d.app.feeds.read().unwrap();
        feeds
            .keys()
            .find(|k| k.starts_with("ETHUSDT|"))
            .cloned()
            .expect("the feed was loaded")
    }

    /// A request for the symbol's own weeks reaches back before the chart's
    /// first bar (issue #161: a 200-week average had nothing to show on an
    /// intraday chart), and one fetched before the chart began is fetched
    /// again.
    #[test]
    fn longer_bars_reach_back_before_the_chart() {
        let mut d = crate::drive::Driver::new("feeds-older");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("weeks.pine"),
            "//@version=6\nindicator(\"Weeks\", overlay = true)\nplot(request.security(syminfo.tickerid, \"1W\", ta.sma(close, 200), lookahead = barmerge.lookahead_on))\nplot(timenow)\n",
        )
        .unwrap();
        d.app.add_script("weeks.pine");
        let whole = |a: &crate::app::App| {
            let s = a.chart.studies.iter().find(|s| s.meta().id == "pine:weeks.pine");
            s.is_some_and(|s| {
                let p = &s.inst.out.plots[0];
                p.len() > 10 && p.len() == a.chart.bars.len() && p.iter().all(|v| v.is_finite())
            })
        };
        d.wait(|a| whole(a) && idle(a));
        let c = &d.app.chart;
        let weeks = (c.bars.last().unwrap().time - c.bars[0].time) / (7 * 86_400_000);
        assert!(weeks < 200, "the chart alone would do: {weeks} weeks");
        let key = opentern_pine::feed_key(&c.symbol.id, Timeframe::parse("1W").unwrap());
        let first = c.bars[0].time;
        let r = &d.app.feeds_state.reqs[&key];
        assert!(!r.pending && r.at > first && !r.again);
        // It isn't refreshed: the chart's own bars go on from there.
        d.app.feeds_state.reqs.get_mut(&key).unwrap().asked -= REFRESH * 2;
        d.app.request_feeds();
        assert!(!d.app.feeds_state.reqs[&key].pending);
        // Had it come before the chart's first bar, it would miss some.
        let ran = plot_of(&d, "weeks.pine", 1);
        d.app.feeds_state.reqs.get_mut(&key).unwrap().at = first - 1;
        d.app.request_feeds();
        let r = &d.app.feeds_state.reqs[&key];
        assert!(r.pending && r.again);
        // The same bars and one more: a refresh, but it runs again.
        let mut bars = d.app.feeds.read().unwrap()[&key].to_vec();
        bars.push(Bar {
            time: bars.last().unwrap().time + 7 * 86_400_000,
            ..*bars.last().unwrap()
        });
        let seq = d.app.feeds_state.reqs[&key].seq;
        d.app.feed_fetched(seq, Ok(bars));
        d.wait(|a| whole(a) && idle(a));
        assert_ne!(ran[0], plot_of(&d, "weeks.pine", 1)[0], "it ran from the first bar");
        assert_eq!(d.app.panics, 0);
    }

    /// With ADJ on, weeks from before the chart are built from days adjusted
    /// for the chart's own dividends, and follow them; on Renko a longer
    /// interval is the real candles.
    #[test]
    fn longer_bars_are_made_like_the_charts() {
        let mut d = crate::drive::Driver::new("feeds-like");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("weeks.pine"),
            "//@version=6\nindicator(\"Weeks\", overlay = true)\nplot(request.security(syminfo.tickerid, \"1W\", ta.sma(close, 200), lookahead = barmerge.lookahead_on))\n",
        )
        .unwrap();
        d.app.add_script("weeks.pine");
        let whole = |a: &crate::app::App| {
            let s = a.chart.studies.iter().find(|s| s.meta().id == "pine:weeks.pine");
            s.is_some_and(|s| {
                let p = &s.inst.out.plots[0];
                p.len() > 10 && p.len() == a.chart.bars.len() && p.iter().all(|v| v.is_finite())
            })
        };
        d.wait(|a| whole(a) && idle(a));
        let plain = plot_of(&d, "weeks.pine", 0)[0];
        let (first, price) = (d.app.chart.bars[0].time, d.app.chart.bars[0].close);
        let pays = |d: &mut crate::drive::Driver, each: f64| {
            let chart = d.app.chart.id;
            let corporate = opentern_data::yahoo::Corporate {
                dividends: vec![(first - 40 * 86_400_000, price * each)],
                ..Default::default()
            };
            d.app.chart.apply(opentern_data::Event::Corporate { chart, corporate });
        };
        let adjusted = |a: &crate::app::App| a.feeds.read().unwrap().keys().filter(|k| k.contains("|adj:")).count();
        // ADJ without dividends in yet: the bars are as they were.
        d.app.chart.set_adj(true);
        d.wait(|a| whole(a) && idle(a));
        assert_eq!(adjusted(&d.app), 0);
        // With one, the weeks are made of days (the demo's have a path of
        // their own, so a tiny dividend is what to compare with).
        pays(&mut d, 1e-9);
        d.wait(|a| adjusted(a) == 1 && whole(a) && idle(a));
        let days = plot_of(&d, "weeks.pine", 0)[0];
        // Those before a dividend are lower, and so is the average.
        pays(&mut d, 0.2);
        d.wait(|a| whole(a) && idle(a) && plot_of_app(a, "weeks.pine", 0)[0] < days * 0.95);
        let lower = plot_of(&d, "weeks.pine", 0)[0];
        // Another list of dividends: other weeks.
        pays(&mut d, 0.4);
        d.wait(|a| whole(a) && idle(a) && plot_of_app(a, "weeks.pine", 0)[0] < lower * 0.95);
        d.app.chart.set_adj(false);
        d.wait(|a| whole(a) && idle(a) && (plot_of_app(a, "weeks.pine", 0)[0] / plain - 1.0).abs() < 1e-6);

        let mut style = d.app.chart.style.clone();
        style.kind = crate::chart::style::SeriesKind::Renko;
        d.app.set_chart_style(style);
        d.wait(|a| whole(a) && idle(a));
        let c = &d.app.chart;
        let key = opentern_pine::feed_key(&c.symbol.id, Timeframe::parse("1W").unwrap());
        let feeds = d.app.feeds.read().unwrap();
        let weeks = &feeds[&key];
        // The week under way at the last brick (lookahead on).
        let n = weeks.partition_point(|b| b.time <= c.bars.last().unwrap().time);
        let sma = weeks[n - 200..n].iter().map(|b| b.close).sum::<f64>() / 200.0;
        let shown = *plot_of(&d, "weeks.pine", 0).last().unwrap();
        assert!((shown / sma - 1.0).abs() < 1e-3, "{shown}, {sma}");
        assert_eq!(d.app.panics, 0);
    }

    /// ADJ on a weekly chart asks for the symbol's days, and a dividend
    /// inside a week moves only the days before it, also as it ticks.
    #[test]
    fn adj_on_weeks_reads_the_days() {
        use opentern_data::Event;
        const DAY: i64 = 86_400_000;
        let mut d = crate::drive::Driver::new("adj-weeks");
        let week = Timeframe::parse("1W").unwrap();
        d.app.open_symbol(resolve("NASDAQ:AAPL", []));
        d.app.set_interval(week);
        d.wait(|a| a.chart.tf == week && a.chart.bars.len() > 60);
        let chart = d.app.chart.id;
        let pays = |ex: &[i64]| Event::Corporate {
            chart,
            corporate: opentern_data::yahoo::Corporate {
                dividends: ex.iter().map(|t| (*t, 5.0)).collect(),
                ..Default::default()
            },
        };
        let n = d.app.chart.bars.len();
        let (then, now) = (d.app.chart.bars[n - 20].time, d.app.chart.bars[n - 1].time);
        d.app.chart.apply(pays(&[then + 2 * DAY]));
        assert!(d.app.chart.daily.is_none(), "nothing asked for with ADJ off");
        d.app.chart.set_adj(true);
        d.wait(|a| a.chart.daily.is_some());
        // The demo's weeks have a path of their own: ones made of its days
        // (and the newest week with a day at least on each side).
        let bar = |time: i64, close: f64| Bar {
            time,
            open: close,
            high: close + 1.0,
            low: close - 1.0,
            close,
            quote_volume: None,
            volume: 1.0,
        };
        let days: Vec<Bar> = (0..n as i64 * 7 - 3)
            .filter(|i| i % 7 < 5)
            .map(|i| bar(now - (n as i64 - 1) * 7 * DAY + i * DAY, 100.0))
            .collect();
        let tz = jiff::tz::TimeZone::UTC;
        let weeks = opentern_data::resample::resample(&days, week, &tz);
        assert_eq!(weeks.len(), n);
        d.app.chart.daily.as_mut().unwrap().1.bars = Arc::new(days);
        let c = &mut d.app.chart;
        c.apply(Event::Bars {
            chart,
            bars: weeks.clone(),
            complete: true,
        });
        c.apply(pays(&[then + 2 * DAY, now + 2 * DAY]));
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} {b}");
        // Wednesday's: Monday and Tuesday a twentieth lower (twice, with the
        // newest), the close only by the newest.
        near(c.bars[n - 20].open, 100.0 * 0.95 * 0.95);
        near(c.bars[n - 20].close, 95.0);
        near(c.bars[n - 21].close, 100.0 * 0.95 * 0.95);
        near(c.bars[n - 1].open, 95.0);
        near(c.bars[n - 1].low, 99.0 * 0.95);
        near(c.bars[n - 1].close, 100.0);
        // A tick: the close is the price, what came before stays adjusted.
        let bar = Bar {
            close: 104.0,
            high: 104.0,
            ..weeks[n - 1]
        };
        c.apply(Event::Tick { chart, bar });
        near(c.bars[n - 1].open, 95.0);
        near(c.bars[n - 1].low, 99.0 * 0.95);
        near(c.bars[n - 1].high, 104.0);
        near(c.bars[n - 1].close, 104.0);
        assert_eq!(c.bars.len(), n);
        c.set_adj(false);
        near(c.bars[n - 1].open, 100.0);
        assert_eq!(d.app.panics, 0);
    }

    /// Yahoo's own bars: with EXT on, a 5-minute chart's hours go on from
    /// the fetched ones; with ADJ on, an hourly chart's weeks do (run by
    /// hand).
    #[test]
    #[ignore = "talks to Yahoo"]
    fn live_older_bars_line_up() {
        use opentern_data::{Event, Hub, Request, hub::Adjust};
        let dir = std::env::temp_dir().join(format!("opentern-live-older-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hub = Hub::start(dir, false, Arc::new(|| {}));
        for (id, chart_tf, tf, len, ext) in [
            ("NASDAQ:AAPL", "5m", "60", 200, true),
            ("NASDAQ:AAPL", "5m", "240", 60, true),
            ("NYSE:KO", "1h", "1W", 150, false),
        ] {
            let symbol = resolve(id, []);
            let chart_tf = Timeframe::parse(chart_tf).unwrap();
            let (mut bars, mut corporate) = (Vec::new(), None);
            hub.send(Request::Open {
                chart: 1,
                symbol: symbol.clone(),
                tf: chart_tf,
                ext,
            });
            let until = Instant::now() + std::time::Duration::from_secs(60);
            while (bars.is_empty() || corporate.is_none()) && Instant::now() < until {
                for e in hub.poll() {
                    match e {
                        Event::Bars { bars: b, .. } => bars = b,
                        Event::Corporate { corporate: c, .. } => corporate = Some(c),
                        _ => {}
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            hub.send(Request::Close { chart: 1 });
            let c = corporate.expect("dividends");
            let adjust = Adjust {
                dividends: c.dividends,
                splits: c.splits,
            };
            let tz = jiff::tz::TimeZone::get(&symbol.timezone).unwrap();
            if !ext {
                bars = opentern_data::yahoo::dividend_adjust(&bars, &adjust.dividends, &tz);
            }
            let env = crate::pine_host::env_of(&symbol);
            let src = format!(
                "//@version=6\nindicator(\"T\")\nplot(request.security(syminfo.tickerid, \"{tf}\", ta.sma(close, {len})))\nplot(request.security(syminfo.tickerid, \"{tf}\", close))"
            );
            let run = |env: &opentern_pine::Env| {
                let s = opentern_pine::compile(&src, "t", env.clone()).unwrap();
                let mut i = opentern_series::Instance::with_factory(s.meta(), &s.meta().default_inputs(), s.factory());
                i.set_about(opentern_series::study::About {
                    adjusted: (!ext).then(|| adjust.id()),
                    extended: ext,
                    ..Default::default()
                });
                let sess = opentern_series::study::sessions(&bars, chart_tf, &tz);
                i.recompute(&bars, &sess, chart_tf);
                i
            };
            let of = |i: &opentern_series::Instance| {
                i.latest_state()
                    .and_then(|s| s.downcast_ref::<PineStudy>())
                    .unwrap()
                    .older()
                    .to_vec()
            };
            let alone = run(&env);
            let want = of(&alone).remove(0);
            hub.send(Request::Fetch {
                seq: 9,
                symbol: symbol.clone(),
                tf: want.tf,
                count: bars_needed(&bars, chart_tf, want.tf),
                like: Like {
                    ext: want.cut.extended,
                    adjust: want.cut.adjusted.map(|_| Arc::new(adjust.clone())),
                },
            });
            let mut feed = None;
            while feed.is_none() && Instant::now() < until + std::time::Duration::from_secs(60) {
                feed = hub.poll().into_iter().find_map(|e| match e {
                    Event::Fetched { seq: 9, result, .. } => Some(result.unwrap()),
                    _ => None,
                });
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let feed = feed.expect("fetched");
            // The bars it has of the chart's stretch are the chart's (a thin
            // hour before the open now and then ends on another print).
            let first = bars[0].time;
            let (mut same, mut off) = (0, Vec::new());
            for w in feed.windows(2).filter(|w| w[0].time > first) {
                let inside: Vec<&Bar> = bars
                    .iter()
                    .filter(|b| (w[0].time..w[1].time).contains(&b.time))
                    .collect();
                match inside.last() {
                    Some(b) if (b.close / w[0].close - 1.0).abs() < 2e-3 => same += 1,
                    b => off.push((w[0].time, w[0].close, b.map(|b| b.close))),
                }
            }
            env.feeds.write().unwrap().insert(want.key(), Arc::new(feed.clone()));
            let with = run(&env);
            let blank = |i: &opentern_series::Instance| i.out.plots[0].iter().filter(|v| v.is_nan()).count();
            println!(
                "{id} {tf} on {}: {} chart bars, {} fetched, {same} same, {} off {:?}; blank {} -> {}",
                chart_tf.label(),
                bars.len(),
                feed.len(),
                off.len(),
                &off[..off.len().min(5)],
                blank(&alone),
                blank(&with)
            );
            assert!(blank(&with) == 0 && off.len() * 5 < same);
        }
    }

    #[test]
    fn a_failed_refresh_keeps_the_feed_and_the_values() {
        let mut d = crate::drive::Driver::new("feeds-failed-refresh");
        let key = two_scripts(&mut d);
        let feed = d.app.feeds.read().unwrap()[&key].clone();
        let (eth, changed) = (plot_of(&d, "reads.pine", 0), d.app.chart.changed);
        answer(&mut d, &key, Err("timed out".into()));
        d.frame(vec![]);
        assert_eq!(
            *d.app.feeds.read().unwrap()[&key],
            *feed,
            "the stored bars were dropped"
        );
        assert_eq!(d.app.chart.changed, changed, "a failed refresh re-ran the scripts");
        let now = plot_of(&d, "reads.pine", 0);
        assert!(now.iter().zip(&eth).all(|(a, b)| a == b || (a.is_nan() && b.is_nan())));
        assert_eq!(d.app.panics, 0);
    }

    /// A fetch for more history that fails doesn't count as had: the next
    /// ask (after a pause) is for the whole history again, not just the
    /// newest bars (issue #147).
    #[test]
    fn a_failed_fetch_for_more_history_is_asked_again() {
        let mut d = crate::drive::Driver::new("feeds-failed-more");
        d.frame(vec![]);
        let key = "ETHUSDT|60|profile".to_string();
        let seq = SEQ_BASE + 9_000;
        let req = |count, want| FeedReq {
            symbol: "BINANCE:ETHUSDT".into(),
            tf: Timeframe::parse("60").unwrap(),
            like: Like::default(),
            seq,
            first: None,
            asked: Instant::now(),
            pending: true,
            count,
            want,
            failed: false,
            at: 0,
            again: false,
        };
        d.app.feeds_state.reqs.insert(key.clone(), req(1_000, 3_000));
        d.app.feed_fetched(seq, Err("timed out".into()));
        let r = &d.app.feeds_state.reqs[&key];
        assert_eq!(
            (r.count, r.pending, r.failed),
            (1_000, false, true),
            "still 1,000 bars had"
        );
        d.app.feeds_state.reqs.insert(key.clone(), req(1_000, 3_000));
        d.app.feed_fetched(seq, Ok(Vec::new()));
        let r = &d.app.feeds_state.reqs[&key];
        assert_eq!((r.count, r.failed), (3_000, false));
    }

    /// A feed whose history changed re-runs only the scripts that read it,
    /// on a worker or inline.
    #[test]
    fn a_replayed_feed_reruns_only_the_scripts_that_read_it() {
        for background in [false, true] {
            crate::chart::jobs::IN_TESTS.with(|b| b.set(background));
            let mut d = crate::drive::Driver::new(&format!("feeds-readers-{background}"));
            let key = two_scripts(&mut d);
            let (reads, other) = (plot_of(&d, "reads.pine", 1)[0], plot_of(&d, "other.pine", 0)[0]);
            // Later than both runs, so a re-run shows in `timenow`.
            std::thread::sleep(std::time::Duration::from_millis(5));
            // The source corrected a closed bar: the history changed.
            let mut bars = d.app.feeds.read().unwrap()[&key].as_ref().clone();
            bars[3].close += 1.0;
            answer(&mut d, &key, Ok(bars));
            d.wait(idle);
            assert!(
                plot_of(&d, "reads.pine", 1)[0] > reads,
                "the script reading the feed wasn't re-run"
            );
            assert_eq!(
                plot_of(&d, "other.pine", 0)[0],
                other,
                "a script reading no feed was re-run"
            );
            assert_eq!(d.app.panics, 0);
        }
        crate::chart::jobs::IN_TESTS.with(|b| b.set(false));
    }
}
