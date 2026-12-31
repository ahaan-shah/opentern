//! While Live is on (`ScreenSetup::live`, the switch beside Run), the
//! Screener keeps itself up to date as long as it's on screen: Run is only
//! for a change to what it reads (the list, the interval, an indicator).
//! With Live off it asks for nothing but what Run does.
//!
//! Two sources, so the numbers stay right without asking for much:
//! - **Live prices** (`follow.rs`, the watchlist's own streams and batches)
//!   move each row's newest bar, and every column is worked out again from
//!   the bars, scripts included. A bar that ends while it's followed is
//!   closed there and the next one begun.
//! - **The bars themselves**, asked for again one row at a time, the ones
//!   most in need first: volume, highs and lows, and anything the live
//!   price can't tell. Only as fast as `opentern_data::hub::spare` gives
//!   turns, which every window shares and which stands back for charts and
//!   for a service that's limiting requests; and not for a shut market.
//!
//! A list whose members change (a watchlist, a custom index, a hotlist)
//! changes the rows with it.

use super::{BARS, Field, Row, ScreenScript, ScreenSetup, Screener, ScriptCol, measure};
use crate::app::App;
use crate::shell::Tab;
use crate::universe::Universe;
use opentern_core::calendar::{self, Market, State};
use opentern_core::{Bar, Symbol, Timeframe, Unit, bartime};
use opentern_data::{Request, hub};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often live prices are taken at most, and the share of the time that
/// may go into working the rows out again (one part in `REST`).
const LIVE: Duration = Duration::from_secs(2);
const REST: u32 = 10;
/// How old a row's bars get before they're asked for again.
const FRESH: i64 = 60_000;
/// How long before a row is asked for again when the answer didn't settle
/// it (a bar that isn't out yet, a failure).
const AGAIN: i64 = 30_000;
/// The same for a symbol that's gone.
const GONE: i64 = 15 * 60_000;
/// An answer that never came is given up on.
const LOST: i64 = 60_000;
/// Refreshes out at a time: the four threads that fetch are everyone's.
const OUT: usize = 2;
/// A closing price is final about this long after the close.
const SETTLES: i64 = 60_000;
/// A bar was followed to its end when a price was seen this close to it.
const TO_THE_END: i64 = 90_000;
/// A live price measured against another previous close than the bars'
/// (by more than this) is on another footing: a split.
const SPLIT: f64 = 0.02;
/// More new symbols than this at once are a run of their own.
const MANY: usize = 20;

pub(super) fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// What keeps a screen live besides its rows.
#[derive(Default)]
pub(super) struct Live {
    /// The next look at live prices.
    next: Option<Instant>,
    /// Rows are being worked out again, since when. The work holds the other
    /// end, so it's over once this is the only one left.
    busy: Option<(Arc<()>, Instant)>,
    /// The next refresh may be asked for.
    ask: Option<Instant>,
    /// Bars that scripts read came in: every row is worked out again.
    pub(super) feeds: bool,
    /// It ran by itself (once for each screen that's shown).
    pub(super) tried: bool,
    /// The hotlist it runs on isn't in yet: it runs once it is.
    pub(super) listing: bool,
    /// A market of its rows trades now.
    pub(super) open: bool,
}

/// The columns that matter to a run: an empty box at the end reads nothing.
fn columns(s: &ScreenSetup) -> &[ScriptCol] {
    let n = s.scripts.iter().rposition(|c| c.script != ScreenScript::None);
    &s.scripts[..n.map_or(0, |k| k + 1)]
}

impl Screener {
    /// Whether what's set up isn't what the rows were worked out for.
    /// (Filters, hidden columns and the order apply at once.)
    pub(crate) fn needs_run(&self) -> bool {
        let same = |r: &ScreenSetup| {
            r.universe == self.setup.universe && r.tf == self.setup.tf && columns(r) == columns(&self.setup)
        };
        !self.ran.as_ref().is_some_and(same)
    }

    /// Still loading: symbols, or the list of them.
    pub(crate) fn busy(&self) -> bool {
        self.pending > 0 || self.live.listing
    }

    /// Keeps the rows' order as it is now, or lets it follow the numbers.
    pub(super) fn hold(&mut self, on: bool) {
        if !on {
            self.held = None;
        } else if self.held.is_none() {
            let ids = self.shown().iter().map(|r| r.symbol.id.clone()).collect();
            self.held = Some(ids);
        }
    }

    /// How old the oldest bars of a trading market are, in minutes.
    pub(super) fn oldest_minutes(&self) -> i64 {
        let now = now_ms();
        let on = |r: &&Row| r.bars.is_some() && r.trades(now);
        let ages = self.rows.iter().filter(on).map(|r| now - r.fetched_at);
        ages.max().unwrap_or(0).max(0) / 60_000 + 1
    }

    /// Results that follow the market.
    pub(super) fn is_live(&self) -> bool {
        self.setup.live
            && !self.busy()
            && !self.needs_run()
            && self.live.open
            && self.rows.iter().any(|r| r.done && r.error.is_none())
    }
}

/// The bar that `now` is in, when it's the very next one after the bar
/// stamped `last`. Otherwise bars are missing in between.
fn next_bar(tf: Timeframe, market: Market, tz: &jiff::tz::TimeZone, last: i64, now: i64) -> Option<i64> {
    let sessions = matches!(market, Market::Us | Market::India | Market::Exchange(_));
    // No other session ended since that bar did.
    let end = bartime::bar_closes(tf, last, tz, market, false);
    let none_between = || calendar::last_close_in(market, end, now).is_none();
    if let Some(ms) = tf.millis().filter(|_| tf.is_intraday()) {
        let start = last + ms;
        if !sessions {
            // (After a daily break the next one starts late.)
            return (start == end && start <= now && now < start + ms).then_some(start);
        }
        let (open, close) = bartime::session_on(market, bartime::local_day_in(market, now))?;
        return if last >= open {
            (start <= now && now < start + ms && start < close).then_some(start)
        } else {
            (open <= now && now < open + ms && none_between()).then_some(open)
        };
    }
    if tf.unit != Unit::Day || tf.count != 1 {
        return None;
    }
    let day = calendar::bar_day(market, last, now);
    let next = match sessions {
        true => none_between(),
        false => day - last == bartime::DAY,
    };
    (day > last && next).then_some(day)
}

impl Row {
    /// Whether its prices come now. Late ones start and stop that much after
    /// the market does.
    fn trades(&self, now: i64) -> bool {
        calendar::state(self.market, now - self.late) == State::Open
    }

    fn tz(&self) -> jiff::tz::TimeZone {
        jiff::tz::TimeZone::get(&self.symbol.timezone).unwrap_or(jiff::tz::TimeZone::UTC)
    }

    /// A live price from `at`, while its market trades: the newest bar
    /// moves, or the next one begins. Whether the bars changed. What it
    /// can't tell (bars missing in between, a split) makes the row due.
    /// It's on the bar it came in, less how late it is (`on`), not on the
    /// one the clock is in by now; and only another price begins a bar: a
    /// feed that stands still, or is gone, makes none up.
    pub(super) fn take_price(&mut self, tf: Timeframe, last: f64, prev: f64, at: i64, now: i64) -> bool {
        // (The bars came after that price.)
        if !(last.is_finite() && last > 0.0) || at <= self.fetched_at {
            return false;
        }
        let on = at - self.late;
        // How far its bars' prices go.
        let known = self.fetched_at - self.late;
        let tz = self.tz();
        let Some([before @ .., newest]) = self.bars.as_ref().map(|b| b.as_slice()) else {
            return false;
        };
        let newest = *newest;
        // A session's bars are of its own prices, not of the hours before.
        let sessions = matches!(self.market, Market::Us | Market::India | Market::Exchange(_));
        let day = bartime::local_day_in(self.market, on);
        if sessions && bartime::session_on(self.market, day).is_some_and(|(open, _)| on < open) {
            return false;
        }
        let end = crate::strategy::bar_end(&self.symbol, tf, newest.time, false);
        let daily = tf.unit == Unit::Day && tf.count == 1;
        if daily && self.market != Market::Crypto && prev.is_finite() && prev > 0.0 {
            let ours = if on < end { before.last() } else { Some(&newest) };
            if ours.is_some_and(|b| (prev / b.close - 1.0).abs() > SPLIT) {
                if self.odd_at == 0 {
                    self.odd_at = now;
                    self.due = true;
                }
                if self.fetched_at < self.odd_at {
                    return false;
                }
            } else {
                self.odd_at = 0;
            }
        }
        let Some(bars) = self.bars.as_mut() else { return false };
        if on < end {
            self.seen_at = on;
            if newest.close == last {
                return false;
            }
            if let Some(b) = Arc::make_mut(bars).last_mut() {
                b.close = last;
                b.high = b.high.max(last);
                b.low = b.low.min(last);
            }
        } else if last as f32 == newest.close as f32 {
            // Yahoo's bars are f32s: 79.72 is 79.72000122 there.
            // (A session's very first price may still be the last one's
            // close too. The bars come round soon enough.)
            return false;
        } else {
            let start = next_bar(tf, self.market, &tz, newest.time, on);
            // The bar before has its final close: a session's comes with
            // the closing auction, so its bars have to be from after it.
            let inside = start == Some(newest.time + tf.millis().unwrap_or(i64::MAX / 2)) && tf.is_intraday();
            let done = if inside || self.market == Market::Crypto {
                self.seen_at.max(known) >= end - TO_THE_END
            } else {
                known >= end + SETTLES
            };
            // Its volume, and what traded before this price, are due.
            self.due = true;
            let Some(start) = start.filter(|_| done) else {
                return false;
            };
            let bars = Arc::make_mut(bars);
            bars.push(Bar {
                time: start,
                open: last,
                high: last,
                low: last,
                close: last,
                volume: 0.0,
                quote_volume: None,
            });
            if bars.len() > BARS {
                bars.remove(0);
            }
            self.begun = true;
            self.seen_at = on;
        }
        self.stamp += 1;
        true
    }

    /// Its bars came again. Whether they changed anything. An answer older
    /// than what's here (the service couldn't be reached, and the cache
    /// answered) is left; one without the bar just begun keeps that bar.
    pub(super) fn take_bars(&mut self, mut new: Vec<Bar>, open: bool, now: i64) -> bool {
        let Some(got) = new.last().copied() else { return false };
        if let Some(old) = self.bars.as_ref()
            && let Some(ours) = old.last()
        {
            if got.time < ours.time {
                let before = old.len() >= 2 && old[old.len() - 2].time == got.time;
                if !(self.begun && before) {
                    return false;
                }
                new.push(*ours);
                if new.len() > BARS {
                    new.remove(0);
                }
                (self.fetched_at, self.due) = (now - 2_000, true);
                self.bars = Some(Arc::new(new));
                self.stamp += 1;
                return true;
            }
            // (Twice over, it's the service that corrected itself.)
            if got.time == ours.time && got.volume < ours.volume && open && self.refused < 2 {
                self.refused += 1;
                return false;
            }
        }
        // A live price that crossed it on the way is the newer one.
        self.fetched_at = now - 2_000;
        (self.due, self.begun, self.refused) = (false, false, 0);
        let same = self.bars.as_ref().is_some_and(|b| **b == new);
        if !same {
            self.bars = Some(Arc::new(new));
            self.stamp += 1;
        }
        !same
    }

    /// How much it needs its bars again (0: not now).
    fn need(&self, open: bool, now: i64) -> i64 {
        let tried = now - self.asked_at;
        if self.out && tried < LOST {
            return 0;
        }
        let age = (now - self.fetched_at).clamp(1, 1 << 40);
        if let Some(e) = &self.error {
            let gone = e.contains("(404)") || e.contains(opentern_data::provider::GONE);
            return if tried >= if gone { GONE } else { 2 * AGAIN } {
                age
            } else {
                0
            };
        }
        match () {
            _ if !self.done && self.bars.is_none() => {
                if self.asked_at == 0 || tried >= AGAIN {
                    (1 << 50) + age
                } else {
                    0
                }
            }
            _ if tried < AGAIN => 0,
            _ if self.due && open => (1 << 45) + age,
            _ if open => {
                if age >= FRESH {
                    age
                } else {
                    0
                }
            }
            // Its market shut since: once more, for the final numbers.
            _ => {
                let (known, now) = (self.fetched_at - self.late, now - self.late);
                let shut = match self.market {
                    Market::Us | Market::India | Market::Exchange(_) => {
                        calendar::last_close_in(self.market, known - SETTLES, now - SETTLES).is_some()
                    }
                    m => calendar::closed_between(m, known, now),
                };
                if shut { age } else { 0 }
            }
        }
    }
}

/// Bars a run's scripts read, as asked for.
pub(super) struct Asked {
    pub seq: u64,
    /// The answer came, bars or not.
    pub done: bool,
    pub symbol: Symbol,
    pub tf: Timeframe,
    pub count: usize,
    pub like: opentern_data::hub::Like,
    /// When it was last asked for, and whether that's still out.
    pub at: i64,
    pub out: bool,
}

impl App {
    /// Keeps the rows live. Every logic pass, for each window.
    pub(super) fn screener_live(&mut self) {
        if !self.screener.setup.live && !self.screener.live.listing {
            return;
        }
        if !self.tab_shows(Tab::Screener) && !self.screener.live.listing {
            return;
        }
        if let Universe::Hotlist(l) = &self.screener.setup.universe {
            let wait = self.ask_hotlist(l.0);
            self.egui_ctx
                .request_repaint_after(wait.max(Duration::from_millis(100)));
        }
        if self.screener.live.listing {
            self.screener_listed();
            return;
        }
        // The first look: it runs by itself.
        let sc = &mut self.screener;
        if sc.ran.is_none() && sc.rows.is_empty() && sc.pending == 0 && !sc.live.tried {
            sc.live.tried = true;
            self.run_screener();
            return;
        }
        if self.screener.pending > 0 || self.screener.needs_run() {
            return;
        }
        let Some(tf) = Timeframe::parse(&self.screener.setup.tf) else {
            return;
        };
        let soon = |at: Option<Instant>| at.map_or(Duration::ZERO, |t| t.saturating_duration_since(Instant::now()));
        let wait = soon(self.screener.live.next);
        if wait.is_zero() {
            self.screener_members();
            self.screener_prices(tf);
        } else {
            self.egui_ctx.request_repaint_after(wait);
        }
        if soon(self.screener.live.ask).is_zero() {
            let wait = self.screener_refresh(tf);
            self.screener.live.ask = Some(Instant::now() + wait);
        }
        self.egui_ctx.request_repaint_after(soon(self.screener.live.ask));
    }

    /// The hotlist it waits for: run once it's in, or say what's wrong
    /// (it's asked for again by itself).
    fn screener_listed(&mut self) {
        let Universe::Hotlist(l) = &self.screener.setup.universe else {
            self.screener.live.listing = false;
            return;
        };
        match self.lists.hot(l.0) {
            None => {}
            Some(Ok(rows)) if rows.is_empty() => {}
            Some(Ok(_)) => {
                self.screener.live.listing = false;
                self.run_screener();
            }
            Some(Err(e)) => self.screener.status = e.clone(),
        }
    }

    /// The rows follow their list.
    fn screener_members(&mut self) {
        let u = self.screener.setup.universe.clone();
        // A list that's gone, empty or didn't come this time changes nothing.
        let want = self.universe_symbols(&u);
        if want.is_empty() {
            return;
        }
        let ids: HashSet<&str> = want.iter().map(|s| s.id.as_str()).collect();
        let sc = &mut self.screener;
        sc.rows.retain(|r| r.whole || ids.contains(r.symbol.id.as_str()));
        let here: HashSet<String> = sc.rows.iter().map(|r| r.symbol.id.clone()).collect();
        let new: Vec<Symbol> = want.iter().filter(|s| !here.contains(&s.id)).cloned().collect();
        if new.is_empty() {
            return;
        }
        if new.len() > MANY && !matches!(u, Universe::Hotlist(_)) {
            return self.run_screener();
        }
        sc.rows.extend(new.into_iter().map(|s| Row::new(s, false)));
        sc.live.ask = None;
    }

    /// Live prices onto the bars, and what moved is worked out again.
    fn screener_prices(&mut self, tf: Timeframe) {
        let now = now_ms();
        let live = &mut self.screener.live;
        live.next = Some(Instant::now() + LIVE);
        if live.busy.is_some() {
            return;
        }
        let mut rows = std::mem::take(&mut self.screener.rows);
        let mut open: HashMap<(Market, i64), bool> = HashMap::new();
        for r in &mut rows {
            let trades = *open.entry((r.market, r.late)).or_insert_with(|| r.trades(now));
            if !trades || r.bars.is_none() {
                continue;
            }
            if let Some((last, prev)) = self.quote(&r.symbol.id)
                && let Some(at) = self.quote_at.get(&r.symbol.id)
            {
                r.take_price(tf, last, prev, now - at.elapsed().as_millis() as i64, now);
            }
        }
        let sc = &mut self.screener;
        sc.rows = rows;
        sc.live.open = open.values().any(|o| *o);
        let all = std::mem::take(&mut sc.live.feeds);
        let due: Vec<(Symbol, Arc<Vec<Bar>>, u64)> = sc
            .rows
            .iter()
            .filter(|r| r.done || r.bars.is_some())
            .filter(|r| all || r.stamp != r.worked)
            .filter_map(|r| Some((r.symbol.clone(), r.bars.clone()?, r.stamp)))
            .collect();
        if due.is_empty() {
            return;
        }
        let working = Arc::new(());
        sc.live.busy = Some((working.clone(), Instant::now()));
        let work: Vec<_> = due
            .into_iter()
            .map(|(s, bars, stamp)| {
                let jobs = self.screen_jobs(&s);
                (s, bars, stamp, jobs)
            })
            .collect();
        let (tx, run, ctx) = (self.screener.tx.clone(), self.screener.run, self.egui_ctx.clone());
        rayon::spawn(move || {
            use rayon::prelude::*;
            work.into_par_iter().for_each(|(symbol, bars, stamp, jobs)| {
                let r = std::panic::catch_unwind(|| measure(&bars, tf, &symbol, &jobs))
                    .unwrap_or_else(|_| Err(crate::i18n::nt!("The script crashed.").into()));
                let _ = tx.send(super::Computed::new(run, symbol, bars, stamp, r));
            });
            drop(working);
            ctx.request_repaint();
        });
    }

    /// Once the rows worked out for live prices are all back: time to
    /// breathe. (Other rows' results say nothing about it, issue #169.)
    pub(super) fn screener_worked(&mut self) {
        let live = &mut self.screener.live;
        if let Some((work, since)) = &live.busy
            && Arc::strong_count(work) == 1
        {
            live.next = Some(*since + LIVE.max(since.elapsed() * REST));
            live.busy = None;
        }
    }

    /// Asks for the bars most in need, as far as there's a turn for it.
    /// How long until the next look.
    fn screener_refresh(&mut self, tf: Timeframe) -> Duration {
        let now = now_ms();
        let sc = &mut self.screener;
        for r in &mut sc.rows {
            r.out &= now - r.asked_at < LOST;
        }
        for a in sc.extra.asked.values_mut() {
            a.out &= now - a.at < LOST;
        }
        let mut out = sc.rows.iter().filter(|r| r.out).count() + sc.extra.asked.values().filter(|a| a.out).count();
        let mut open: HashMap<(Market, i64), bool> = HashMap::new();
        let mut trades = |m: Market, late: i64| {
            let open = open.entry((m, late));
            *open.or_insert_with(|| calendar::state(m, now - late) == State::Open)
        };
        // (need, row or script's bars)
        let mut needs: Vec<(i64, Result<usize, String>)> = Vec::new();
        for (k, r) in sc.rows.iter().enumerate() {
            needs.push((r.need(trades(r.market, r.late), now), Ok(k)));
        }
        for (key, a) in &sc.extra.asked {
            let age = now - a.at;
            if a.done && !a.out && age >= FRESH && trades(Market::of(&a.symbol), hub::late(&a.symbol)) {
                needs.push((age, Err(key.clone())));
            }
        }
        needs.retain(|n| n.0 > 0);
        needs.sort_by_key(|n| std::cmp::Reverse(n.0));
        // Services without a turn left, by exchange.
        let mut full: HashMap<String, Duration> = HashMap::new();
        for (_, what) in needs {
            if out >= OUT {
                break;
            }
            let sc = &mut self.screener;
            let symbol = match &what {
                Ok(k) => sc.rows[*k].symbol.clone(),
                Err(key) => sc.extra.asked[key].symbol.clone(),
            };
            let ex = symbol.exchange().to_string();
            if full.contains_key(&ex) {
                continue;
            }
            if let Err(wait) = opentern_data::hub::spare(&symbol) {
                full.insert(ex, wait);
                continue;
            }
            out += 1;
            let request = match what {
                Ok(k) => {
                    let r = &mut sc.rows[k];
                    (r.asked_at, r.out) = (now, true);
                    Request::Fetch {
                        // (Answers go by the symbol; this only says which run.)
                        seq: sc.seq_base + (k as u64).min(super::EXTRA - 1),
                        symbol,
                        tf,
                        count: BARS,
                        like: Default::default(),
                    }
                }
                Err(key) => {
                    let Some(a) = sc.extra.asked.get_mut(&key) else {
                        continue;
                    };
                    (a.at, a.out) = (now, true);
                    Request::Fetch {
                        seq: a.seq,
                        symbol,
                        tf: a.tf,
                        count: a.count,
                        like: a.like.clone(),
                    }
                }
            };
            self.hub.send(request);
        }
        let wait = full.values().min().copied().unwrap_or(LIVE);
        wait.clamp(Duration::from_millis(250), Duration::from_secs(30))
    }

    /// A row's bars came again.
    pub(super) fn screener_refreshed(&mut self, id: &str, result: Result<Vec<Bar>, String>) {
        let now = now_ms();
        let sc = &mut self.screener;
        let Some(r) = sc.rows.iter_mut().find(|r| r.symbol.id == id) else {
            return;
        };
        r.out = false;
        match result {
            Ok(bars) if !bars.is_empty() => {
                let open = r.trades(now);
                if r.take_bars(bars, open, now) || r.error.is_some() || !r.done {
                    // Straight away, with whatever else moved since.
                    sc.live.next = sc.live.next.map(|t| t.min(Instant::now() + Duration::from_millis(200)));
                }
            }
            // What it has stays: one that failed says so only if it never
            // had anything.
            Ok(_) if r.bars.is_none() => {
                (r.bars, r.stamp) = (Some(Default::default()), r.stamp + 1);
            }
            Ok(_) => {}
            Err(e) if r.bars.is_none() => {
                (r.error, r.done) = (Some(e), true);
            }
            Err(_) => {}
        }
        sc.live.ask = None;
    }
}

/// Volume isn't known yet for a bar begun from a live price: nothing is
/// shown for it (and no filter passes on it) instead of a zero.
pub(super) fn without_volume(values: &mut HashMap<Field, f64>, series: &mut HashMap<Field, Vec<f64>>) {
    for f in [Field::Volume, Field::RelVolume] {
        values.remove(&f);
        if let Some(v) = series.get_mut(&f).and_then(|s| s.last_mut()) {
            *v = f64::NAN;
        }
    }
}

#[cfg(test)]
mod tests;
