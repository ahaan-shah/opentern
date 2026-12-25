//! What stays live, decided in one place on every pass of the logic, so no
//! panel has to remember to ask:
//!
//! - **Prices** (`tend_quotes`, one `Request::Quotes` for the whole app):
//!   what's on screen in any window (the watchlist or flag list showing,
//!   the charts, the Indices tab, a live Screener's rows), plus what works off it (paper trades,
//!   alerts, what the agent asked for). A symbol that leaves the screen is
//!   followed for `LINGER` more, so going back and forth between desks asks
//!   for nothing again.
//! - **Charts of a desk that shows none** (`tend_charts`): asleep, with no
//!   data at all, until something on the desk reads them (`chart_used`).
//!
//! A price nothing follows any more is only good for a while: read prices
//! with `App::quote` wherever the symbol may not be on screen.

use crate::app::App;
use crate::dialogs::Modal;
use crate::shell::{Tab, Widget};
use crate::side::CalTab;
use opentern_core::Symbol;
use opentern_core::calendar::{self, Market};
use opentern_data::Request;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

/// How long a symbol is followed after it left the screen, and how old a
/// price nothing follows may be.
const LINGER: Duration = Duration::from_secs(60);
/// How long the agent's symbols are followed after it last read them.
const ASKED_FOR: Duration = Duration::from_secs(120);
/// How long the agent waits for a price or a chart before it goes on
/// without.
const WAIT: Duration = Duration::from_secs(8);
/// How long a chart nothing reads any more stays awake (its drawer closed
/// and opened again).
const REST: Duration = Duration::from_secs(10);

/// The prices followed (`Request::Quotes`).
#[derive(Default)]
pub(crate) struct Follow {
    /// What was wanted at the last look: every id's hash, added up.
    seen: Option<u64>,
    on: Vec<Symbol>,
    /// Off the screen, since when.
    leaving: Vec<(Symbol, Instant)>,
    /// What the agent asked for: since when, and when it last did.
    asked: HashMap<String, (Symbol, Instant, Instant)>,
    /// Every symbol in the request now, and since when.
    since: HashMap<String, Instant>,
}

impl Follow {
    pub(crate) fn has(&self, id: &str) -> bool {
        self.since.contains_key(id)
    }

    #[cfg(test)]
    pub(crate) fn add(&mut self, id: &str) {
        self.since.insert(id.to_string(), Instant::now());
    }

    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.since.len()
    }

    /// As if everything that left the screen did so long ago.
    #[cfg(test)]
    pub(crate) fn forget_left(&mut self) {
        let long_ago = Instant::now() - LINGER;
        self.leaving.iter_mut().for_each(|x| x.1 = long_ago);
    }
}

/// Told of each symbol to follow: its id, and the symbol when it's needed.
type Tell<'a> = dyn FnMut(&str, &dyn Fn() -> Symbol) + 'a;

fn hash(id: &str) -> u64 {
    let mut h = DefaultHasher::new();
    id.hash(&mut h);
    h.finish()
}

/// How long ago that was, as a time (ms UTC).
fn when(at: Instant, now_ms: i64) -> i64 {
    now_ms - at.elapsed().as_millis() as i64
}

/// Whether a price from `at` may differ from the market's now: it trades,
/// or did in between.
fn may_have_moved(m: Market, at: i64, now: i64) -> bool {
    now - at > 24 * 3_600_000 || calendar::near_trading(m, now) || calendar::closed_between(m, at, now)
}

/// Whether a trading day ended unseen since `at`: a live price now belongs
/// to a later day's bar, so the one before needs its close fetched.
pub(crate) fn missed_a_close(m: Market, at: Instant) -> bool {
    // (While followed, a shut market's price still comes every 5 minutes.)
    if at.elapsed() < Duration::from_secs(10 * 60) {
        return false;
    }
    let now = jiff::Timestamp::now().as_millisecond();
    a_close_between(m, when(at, now), now)
}

fn a_close_between(m: Market, at: i64, now: i64) -> bool {
    calendar::session_day(m, at) != calendar::session_day(m, now)
        && (m == Market::Crypto || calendar::closed_between(m, at, now))
}

impl App {
    // ---------------------------------------------------------- prices

    /// Keeps the prices followed to what needs them. Every logic pass: it
    /// costs a look through the ids unless something changed.
    pub(crate) fn tend_quotes(&mut self) {
        let was = self.follow.leaving.len();
        self.follow.leaving.retain(|x| x.1.elapsed() < LINGER);
        self.follow.asked.retain(|_, x| x.2.elapsed() < ASKED_FOR);
        let mut sum = 0u64;
        self.each_watched(&mut |id, _| sum = sum.wrapping_add(hash(id)));
        if self.follow.seen != Some(sum) || self.follow.leaving.len() != was {
            self.follow.seen = Some(sum);
            self.follow_these();
        }
        let left = self.follow.leaving.iter().map(|x| LINGER.saturating_sub(x.1.elapsed()));
        let asked = self.follow.asked.values();
        let asked = asked.map(|x| ASKED_FOR.saturating_sub(x.2.elapsed()));
        if let Some(next) = left.chain(asked).min() {
            self.egui_ctx.request_repaint_after(next);
        }
    }

    fn follow_these(&mut self) {
        let now = Instant::now();
        let mut on: Vec<Symbol> = Vec::new();
        let mut ids = std::collections::HashSet::new();
        self.each_watched(&mut |id, s| {
            if ids.insert(id.to_string()) {
                on.push(s());
            }
        });
        let f = &mut self.follow;
        let gone = std::mem::replace(&mut f.on, on).into_iter();
        f.leaving.extend(gone.map(|s| (s, now)));
        f.leaving.retain(|x| !ids.contains(&x.0.id));
        let symbols: Vec<Symbol> = f.on.iter().chain(f.leaving.iter().map(|x| &x.0)).cloned().collect();
        let same = symbols.len() == f.since.len() && symbols.iter().all(|s| f.has(&s.id));
        if same {
            return;
        }
        let was = std::mem::take(&mut f.since);
        f.since = symbols
            .iter()
            .map(|s| (s.id.clone(), was.get(&s.id).copied().unwrap_or(now)))
            .collect();
        self.hub.send(Request::Quotes { symbols });
    }

    pub(crate) fn each_watched(&mut self, tell: &mut Tell) {
        for id in self.paper.followed() {
            tell(id, &|| Symbol::bare(id));
        }
        // (An alert's own feed gives its price; this is for the day's
        // change in its message.)
        for s in self.alerts.watcher.symbols() {
            tell(&s.id, &|| s.clone());
        }
        for (s, ..) in self.follow.asked.values() {
            tell(&s.id, &|| s.clone());
        }
        self.each_desk(|a| a.desk_watches(tell));
    }

    /// The prices this desk shows.
    fn desk_watches(&self, tell: &mut Tell) {
        if self.widget_shows(Widget::Watchlist) {
            self.each_listed(&mut |s| tell(&s.id, &|| s.clone()));
        }
        if self.tab_shows(Tab::Indices) {
            for d in &self.indices.defs {
                if d.ready() {
                    tell(&d.id(), &|| d.symbol());
                }
                for m in &d.members {
                    tell(&m.id, &|| m.clone());
                }
            }
        }
        if self.tab_shows(Tab::Screener) && self.screener.setup.live {
            for r in &self.screener.rows {
                tell(&r.symbol.id, &|| r.symbol.clone());
            }
        }
        // A chart asleep still names the market these are about.
        let named = [Widget::Dom, Widget::Alerts].iter().any(|x| self.widget_shows(*x)) || self.tab_shows(Tab::Paper);
        let here = std::iter::once((&self.chart, named));
        let slots = self.slots.iter().flatten().map(|s| (&s.chart, false));
        for (c, named) in here.chain(slots) {
            if !c.symbol.id.is_empty() && (named || !c.asleep) {
                tell(&c.symbol.id, &|| c.symbol.clone());
            }
        }
    }

    /// A symbol's last price and previous close, while they're good:
    /// they came since it's been followed or in the last minute, or its
    /// market hasn't traded since.
    pub(crate) fn quote(&self, id: &str) -> Option<(f64, f64)> {
        let q = *self.quotes.get(id)?;
        let at = *self.quote_at.get(id)?;
        let heard = self.follow.since.get(id).is_some_and(|t| at >= *t);
        let still = || {
            let now = jiff::Timestamp::now().as_millisecond();
            !may_have_moved(Market::of(&Symbol::bare(id)), when(at, now), now)
        };
        (heard || at.elapsed() < LINGER || still()).then_some(q)
    }

    /// Prices nothing on screen may follow, for the agent: followed from
    /// here on for a couple of minutes. Whether they're all in, or won't
    /// come.
    pub(crate) fn want_quotes(&mut self, symbols: Vec<Symbol>) -> bool {
        let now = Instant::now();
        let mut ready = true;
        for s in symbols {
            let good = self.quote(&s.id).is_some();
            let id = s.id.clone();
            let asked = self.follow.asked.entry(id).or_insert((s, now, now));
            asked.2 = now;
            ready &= good || asked.1.elapsed() >= WAIT;
        }
        ready
    }

    // ---------------------------------------------------------- charts

    /// Wakes a chartless desk's chart when something there reads it, and
    /// puts it to sleep when nothing has for a while. Every logic pass.
    pub(crate) fn tend_charts(&mut self) {
        self.each_desk(|a| {
            let shows = a.desk_has_charts();
            let slots = a.slots.iter().flatten().map(|s| &s.chart);
            if shows && !std::iter::once(&a.chart).chain(slots).any(|c| c.asleep) {
                return;
            }
            let (active, used) = (a.active, shows || a.chart_used());
            for i in 0..a.chart_count() {
                let used = shows || (used && i == active);
                a.with_slot(i, |a| a.tend_chart(used));
            }
        });
    }

    fn tend_chart(&mut self, used: bool) {
        if self.chart.symbol.id.is_empty() {
            self.chart.asleep = false;
        } else if used {
            self.chart.unread = None;
            if self.chart.asleep {
                self.load_chart();
            }
        } else if !self.chart.asleep {
            let since = *self.chart.unread.get_or_insert_with(Instant::now);
            match REST.checked_sub(since.elapsed()).filter(|d| !d.is_zero()) {
                Some(left) => self.egui_ctx.request_repaint_after(left),
                None => self.rest_chart(),
            }
        }
    }

    /// Stops the chart's data until it's woken (`load_chart`).
    pub(crate) fn rest_chart(&mut self) {
        self.close_chart_data();
        // (Late answers for the old session find no chart.)
        self.chart.id = crate::chart::new_session_id();
        self.chart.compares.iter_mut().for_each(|c| c.session = 0);
        self.chart.status = opentern_data::hub::Status::Loading;
        self.chart.asleep = true;
        self.chart.unread = None;
    }

    /// Whether anything on this desk, which shows no chart, reads its
    /// chart's bars.
    fn chart_used(&self) -> bool {
        let scripts = !self.scripts.is_empty() || !self.chart.pending_scripts.is_empty();
        let calendar = matches!(self.side.cal_tab, CalTab::Upcoming | CalTab::Symbol);
        let front = self.desks.at_front();
        self.glancing()
            || self.chart.replaying()
            || self.tab_shows(Tab::Report)
            || self.tab_shows(Tab::Lab)
            || (self.tab_shows(Tab::Editor) && (scripts || self.debugging()))
            || self.widget_shows(Widget::ObjectTree)
            || self.widget_shows(Widget::Alerts)
            || (self.widget_shows(Widget::Calendar) && calendar)
            || self.desks.sent_to(self.chart.key)
            || (front && (self.claude.working() || matches!(self.modal, Some(Modal::Alert(_)))))
    }

    /// Whether the chart is as ready as it gets for the agent: awake with
    /// its bars, or with word that they can't be had.
    fn chart_ready(&self) -> bool {
        self.desk_has_charts()
            || self.chart.symbol.id.is_empty()
            || !(self.chart.asleep || self.chart.status == opentern_data::hub::Status::Loading)
    }

    /// Whether what a tool call is about to read is live. Until then it
    /// waits (`Wait::Live`), `WAIT` at most.
    pub(crate) fn live_for(&mut self, tool: &str, args: &serde_json::Value) -> bool {
        let reads = self.tool_quotes(tool, args);
        let quotes = self.want_quotes(reads);
        quotes && self.chart_ready()
    }

    pub(crate) fn waited_enough(age: Duration) -> bool {
        age > WAIT + Duration::from_secs(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::{Node, Piece};
    use crate::drive::Driver;
    use crate::watchlists::{Item, Watchlist};

    const WATCH: Piece = Piece::Widget(Widget::Watchlist);

    fn coin(ticker: &str) -> Symbol {
        let like = opentern_core::starter_watchlist().remove(0);
        Symbol {
            id: format!("BINANCE:{ticker}"),
            ..like
        }
    }

    fn some(d: &mut Driver, n: usize) {
        (0..n).for_each(|_| d.frame(vec![]));
    }

    fn follows(d: &Driver, all: &[Symbol]) -> usize {
        all.iter().filter(|s| d.app.follow.has(&s.id)).count()
    }

    /// Long enough after it was last read for a chart to sleep.
    fn unread_for_long(d: &mut Driver) {
        some(d, 2);
        let long_ago = Instant::now() - REST;
        if let Some(t) = d.app.chart.unread.as_mut() {
            *t = long_ago;
        }
        some(d, 2);
    }

    /// Each window's watchlist is followed, whichever asked last. The list
    /// was the last window's alone, and the other's prices froze.
    #[test]
    fn two_windows_follow_both_their_watchlists() {
        let mut d = Driver::new("follow-two-windows");
        let mine = d.app.watchlists[0].symbols();
        let far = vec![coin("DOGEUSDT"), coin("LTCUSDT")];
        d.app.watchlists.push(Watchlist {
            id: 77,
            name: "Far".into(),
            items: far.iter().cloned().map(Item::Symbol).collect(),
        });
        d.app.layout.widget = Some(Widget::Watchlist);
        d.app.add_desk("Watch", Node::one(WATCH));
        d.app.open_desk_window(1);
        some(&mut d, 3);
        assert_eq!((follows(&d, &mine), follows(&d, &far)), (mine.len(), 0));
        d.app.with_window(0, |a| a.active_list = 1);
        some(&mut d, 3);
        assert_eq!((follows(&d, &mine), follows(&d, &far)), (mine.len(), 2));
        // The main window opens another chart: both stay.
        d.app.open_symbol(coin("ETHUSDT"));
        some(&mut d, 3);
        d.app.follow.forget_left();
        some(&mut d, 3);
        assert_eq!((follows(&d, &mine), follows(&d, &far)), (mine.len(), 2));
        d.wait(|a| far.iter().all(|s| a.quote(&s.id).is_some()));
        assert_eq!(d.app.panics, 0);
    }

    /// A desk with nothing that shows a price follows none and loads no
    /// chart. What left the screen is kept a minute, and a panel that opens
    /// has its prices at once.
    #[test]
    fn a_desk_without_prices_asks_for_none() {
        let mut d = Driver::new("follow-nothing");
        let mine = d.app.watchlists[0].symbols();
        d.wait(|a| !a.chart.bars.is_empty());
        d.app.add_desk("Notes", Node::one(Piece::Tab(Tab::Editor)));
        some(&mut d, 2);
        assert!(follows(&d, &mine) > 0, "kept for a moment");
        assert!(!d.app.chart.asleep);
        unread_for_long(&mut d);
        assert!(d.app.chart.asleep);
        d.app.follow.forget_left();
        some(&mut d, 2);
        assert_eq!(d.app.follow.count(), 0);
        // Not even for a moment when it's come back to.
        d.app.switch_desk(0);
        d.wait(|a| !a.chart.bars.is_empty());
        d.app.switch_desk(1);
        some(&mut d, 2);
        assert!(d.app.chart.asleep && d.app.chart.bars.is_empty());

        d.app.layout.widget = Some(Widget::Watchlist);
        some(&mut d, 2);
        assert_eq!(follows(&d, &mine), mine.len());
        assert!(d.app.chart.asleep, "a watchlist needs no chart");
        assert_eq!(d.app.panics, 0);
    }

    /// A chart out of sight wakes for what reads its bars, and sleeps
    /// again some time after.
    #[test]
    fn a_hidden_chart_wakes_when_it_is_read() {
        let mut d = Driver::new("follow-wakes");
        d.app.add_desk("Notes", Node::one(Piece::Tab(Tab::Editor)));
        unread_for_long(&mut d);
        assert!(d.app.chart.asleep);
        // Another symbol there stays asleep, and is the one that wakes.
        let eth = coin("ETHUSDT");
        d.app.open_symbol(eth.clone());
        some(&mut d, 2);
        d.app.follow.forget_left();
        some(&mut d, 2);
        assert!(d.app.chart.asleep && d.app.chart.bars.is_empty());
        assert!(!d.app.follow.has(&eth.id));
        for shows in [
            (|a: &mut App, on: bool| a.layout.tab = on.then_some(Tab::Report)) as fn(&mut App, bool),
            |a, on| a.layout.widget = on.then_some(Widget::ObjectTree),
            |a, on| a.desks.glance = on,
        ] {
            shows(&mut d.app, true);
            d.wait(|a| a.chart.status == opentern_data::hub::Status::Live && !a.chart.bars.is_empty());
            assert!(!d.app.chart.asleep && d.app.chart.symbol.id == eth.id);
            assert!(d.app.follow.has(&eth.id));
            shows(&mut d.app, false);
            some(&mut d, 2);
            assert!(!d.app.chart.asleep, "not at once");
            unread_for_long(&mut d);
            assert!(d.app.chart.asleep);
            assert_eq!(d.app.chart_price(&eth.id), None, "its last price isn't the price");
        }
        // The Order flow panel names its market, and brings its own feed.
        d.app.layout.widget = Some(Widget::Dom);
        some(&mut d, 2);
        assert!(d.app.chart.asleep && d.app.follow.has(&eth.id));
        assert_eq!(d.app.panics, 0);
    }

    /// Custom indices' members are followed while the Indices tab shows.
    #[test]
    fn index_members_are_followed_with_their_tab() {
        let mut d = Driver::new("follow-indices");
        let members = vec![coin("DOGEUSDT"), coin("LTCUSDT")];
        let weighting = crate::indices::Weighting::default();
        d.app.upsert_index(None, "Two", members.clone(), weighting);
        some(&mut d, 2);
        assert_eq!(follows(&d, &members), 2);
        d.app.layout.tab = None;
        some(&mut d, 2);
        d.app.follow.forget_left();
        // (Its chart opens by itself once it's ready, and follows them.)
        d.app.open_symbol(coin("ETHUSDT"));
        some(&mut d, 2);
        d.app.follow.forget_left();
        some(&mut d, 2);
        assert_eq!(follows(&d, &members), 0);
    }

    /// A price nothing follows is good for a minute, or for as long as its
    /// market hasn't traded.
    #[test]
    fn an_old_price_is_no_price() {
        let mut d = Driver::new("follow-old");
        let ltc = coin("LTCUSDT").id;
        let old = Instant::now() - Duration::from_secs(300);
        d.app.quotes.insert(ltc.clone(), (80.0, 79.0));
        d.app.quote_at.insert(ltc.clone(), Instant::now());
        assert_eq!(d.app.quote(&ltc), Some((80.0, 79.0)));
        d.app.quote_at.insert(ltc.clone(), old);
        assert_eq!((d.app.quote(&ltc), d.app.last_price(&ltc)), (None, None));
        // Followed again it's still the old one, until the new one comes.
        d.app.follow.add(&ltc);
        assert_eq!(d.app.quote(&ltc), None);
        d.app.on_quote(ltc.clone(), 81.0, 79.0);
        assert_eq!(d.app.last_price(&ltc), Some(81.0));
        // The agent's: asked for, then there.
        let doge = coin("DOGEUSDT");
        assert!(!d.app.want_quotes(vec![doge.clone()]));
        d.wait(|a| a.quote(&doge.id).is_some());
        assert!(d.app.want_quotes(vec![doge]));
    }

    #[test]
    fn a_shut_market_keeps_its_price() {
        let at = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let us = |a, b| may_have_moved(Market::Us, at(a), at(b));
        // Wednesday 16 Dec 2026; New York is UTC-5, after hours end at 01:00Z.
        assert!(us("2026-12-16T16:00:00Z", "2026-12-16T16:05:00Z"), "it trades");
        assert!(us("2026-12-16T16:00:00Z", "2026-12-17T03:00:00Z"), "it closed since");
        assert!(!us("2026-12-17T02:00:00Z", "2026-12-17T03:00:00Z"), "shut all along");
        assert!(may_have_moved(
            Market::Crypto,
            at("2026-12-17T02:00:00Z"),
            at("2026-12-17T02:05:00Z")
        ));

        // Whether a member's daily bars lack a close.
        let us = |a, b| a_close_between(Market::Us, at(a), at(b));
        assert!(!us("2026-12-16T15:00:00Z", "2026-12-16T22:00:00Z"), "the same day's");
        assert!(us("2026-12-16T15:00:00Z", "2026-12-17T13:00:00Z"));
        assert!(us("2026-12-16T15:00:00Z", "2026-12-17T16:00:00Z"));
        assert!(!us("2026-12-17T13:00:00Z", "2026-12-17T16:00:00Z"), "only opened");
        let crypto = |a, b| a_close_between(Market::Crypto, at(a), at(b));
        assert!(crypto("2026-12-16T23:00:00Z", "2026-12-17T01:00:00Z"));
        assert!(!crypto("2026-12-16T01:00:00Z", "2026-12-16T23:00:00Z"));
    }

    /// Two windows on the same hotlist, or the same symbol's news, ask
    /// once; so does coming back to one.
    #[test]
    fn windows_share_hotlists_and_news() {
        for p in [Widget::Hotlists, Widget::News] {
            let mut d = Driver::new(&format!("follow-share-{p:?}"));
            d.app.layout.widget = Some(p);
            d.app.add_desk("Side", Node::one(Piece::Widget(p)));
            let sym = d.app.chart.symbol.id.clone();
            d.app.open_desk_window(1);
            some(&mut d, 20);
            let there = d.app.with_window(0, |a| a.chart.symbol.id.clone());
            assert_eq!(there, sym);
            assert_eq!(d.app.lists.asked(), 1, "{p:?}");
            d.app.layout.widget = None;
            some(&mut d, 5);
            d.app.layout.widget = Some(p);
            some(&mut d, 5);
            assert_eq!(d.app.lists.asked(), 1, "{p:?}");
            assert_eq!(d.app.panics, 0);
        }
    }
}
