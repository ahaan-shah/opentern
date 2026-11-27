//! Other symbols' and timeframes' bars for Pine `request.security`. A
//! script that asks for a series it doesn't have gets `na` and lists it
//! (`PineStudy::wanted`); this fetches it into the shared `Feeds`
//! (`opentern_pine::Env::feeds`, one store for every chart) and reruns the
//! scripts. Feeds in use are refreshed once a minute, so realtime values
//! keep moving. A first load replays the scripts over its history; a refresh
//! only steps them over the newest bars (see `App::update_pine`).

use crate::app::App;
use opentern_core::{Bar, Symbol, Timeframe};
use opentern_pine::PineStudy;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Fetch sequence numbers for feeds start here (the screener and the
/// Strategy Lab use lower ranges).
pub const SEQ_BASE: u64 = 1 << 42;
const REFRESH: Duration = Duration::from_secs(60);

pub struct FeedReq {
    pub symbol: String,
    pub tf: Timeframe,
    seq: u64,
    asked: Instant,
    /// When a script last asked for it (refreshes stop for unused feeds).
    used: Instant,
    pending: bool,
}

#[derive(Default)]
pub struct FeedState {
    pub reqs: HashMap<String, FeedReq>,
    next_seq: u64,
}

/// How many bars of `tf` cover the chart's history, with some warm-up.
fn bars_needed(chart: &[Bar], tf: Timeframe) -> usize {
    let span = match (chart.first(), chart.last()) {
        (Some(a), Some(b)) => (b.time - a.time).max(0),
        _ => 0,
    };
    let ms = tf.millis().unwrap_or(30 * 86_400_000).max(1);
    ((span / ms) as usize + 300).clamp(300, 20_000)
}

/// How the studies have to catch up with a feed response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CatchUp {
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
fn store_feed(feeds: &mut HashMap<String, Arc<Vec<Bar>>>, key: &str, bars: Vec<Bar>) -> CatchUp {
    let Some(old) = feeds.get(key) else {
        feeds.insert(key.to_string(), Arc::new(bars));
        return CatchUp::Replay;
    };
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

impl App {
    /// The symbol a script's string means: a full id, or a bare ticker
    /// resolved against the watchlists (as formulas are).
    fn feed_symbol(&self, text: &str) -> Symbol {
        let mut known: Vec<Symbol> = opentern_core::starter_watchlist();
        for w in &self.watchlists {
            known.extend(w.symbols());
        }
        known.push(self.chart.symbol.clone());
        let id = opentern_data::expr::resolve(text.trim(), &known);
        known.into_iter().find(|s| s.id == id).unwrap_or_else(|| {
            let mut s = Symbol::bare(&id);
            s.timezone = opentern_data::expr::guess_tz(&id);
            s
        })
    }

    /// Asks for what this chart's scripts want; refreshes feeds in use.
    pub(crate) fn request_feeds(&mut self) {
        let mut wanted: Vec<(String, Timeframe)> = Vec::new();
        for s in &self.chart.studies {
            if let Some(p) = s.inst.latest_state().and_then(|a| a.downcast_ref::<PineStudy>()) {
                wanted.extend(p.wanted().iter().cloned());
            }
        }
        // Feeds already loaded aren't "wanted" any more; keep them fresh
        // while a script on this chart uses them.
        let now = Instant::now();
        if self.scripts.iter().any(|r| r.pine.is_some()) {
            for r in self.feeds_state.reqs.values_mut() {
                r.used = now;
            }
        }
        let count_for = |tf| bars_needed(&self.chart.bars, tf);
        let mut sends = Vec::new();
        for (sym, tf) in wanted {
            let key = opentern_pine::feed_key(&sym, tf);
            if self.feeds_state.reqs.contains_key(&key) {
                continue;
            }
            let st = &mut self.feeds_state;
            st.next_seq += 1;
            let seq = SEQ_BASE + st.next_seq;
            st.reqs.insert(
                key,
                FeedReq {
                    symbol: sym.clone(),
                    tf,
                    seq,
                    asked: now,
                    used: now,
                    pending: true,
                },
            );
            sends.push((seq, sym, tf, count_for(tf)));
        }
        // Refresh feeds that are in use and a minute old.
        for r in self.feeds_state.reqs.values_mut() {
            if !r.pending && now - r.asked > REFRESH && now - r.used < REFRESH * 2 {
                r.asked = now;
                r.pending = true;
                sends.push((r.seq, r.symbol.clone(), r.tf, count_for(r.tf)));
            }
        }
        for (seq, sym, tf, count) in sends {
            let symbol = self.feed_symbol(&sym);
            self.hub.send(opentern_data::Request::Fetch { seq, symbol, tf, count });
        }
    }

    /// A feed arrived: store it and bring every chart's Pine scripts up to
    /// date. The first bars a feed brings (and any response that corrected
    /// its history) are replayed; a refresh only steps the studies over the
    /// newest bars.
    pub(crate) fn feed_fetched(&mut self, seq: u64, result: Result<Vec<Bar>, String>) {
        let Some((key, req)) = self.feeds_state.reqs.iter_mut().find(|(_, r)| r.seq == seq) else {
            return;
        };
        req.pending = false;
        let bars = match result {
            Ok(b) => b,
            Err(e) => {
                crate::diag::crumb(format!("couldn't load {key} for a script: {e}"));
                Vec::new()
            }
        };
        let key = key.clone();
        let catch_up = {
            let mut feeds = self.feeds.write().unwrap_or_else(|e| e.into_inner());
            store_feed(&mut feeds, &key, bars)
        };
        match catch_up {
            // The feed's history is new or was corrected: run it all.
            CatchUp::Replay => self.each_chart(|a| a.rerun_pine()),
            // Only the newest bars are new: step the forming bar again.
            CatchUp::Step => self.each_chart(|a| a.update_pine()),
            CatchUp::None => {}
        }
    }

    /// Recomputes the Pine studies on this chart (new feed data).
    fn rerun_pine(&mut self) {
        let uids: Vec<u64> = self
            .scripts
            .iter()
            .filter(|r| r.pine.is_some())
            .filter_map(|r| r.uid)
            .collect();
        for uid in uids {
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
