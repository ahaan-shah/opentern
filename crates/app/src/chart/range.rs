//! The dates a strategy on the chart trades in (the Strategy Report's dates
//! button). None picked: the candles the chart has, as they come. Any other
//! choice loads that history (`App::poll_ranges`, the way going to a date
//! does, but for the view, which stays), with some candles from before it to
//! warm up on, and the broker trades only inside
//! (`opentern_engine::Broker::span`). It's kept with the strategy on the
//! chart, in the layout.

use super::goto::{MOST, Step};
use super::{Chart, Status, StudyView};
use crate::i18n::{nt, tr};
use jiff::ToSpan;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::time::{Duration, Instant};

/// Candles loaded from before the first day, for the indicators to be ready
/// on it; more when the script's `max_bars_back` says so.
pub const WARM: usize = 500;
/// A source that failed is asked again after this, then after twice as long,
/// this many times: prices coming in don't mean its history does.
const RETRY: Duration = Duration::from_secs(60);
const RETRIES: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestRange {
    Months3,
    Year,
    Years5,
    /// Everything the source has, up to the most a chart loads.
    All,
    /// Both days included.
    Dates(Date, Date),
}

impl TestRange {
    /// The choices in the menu, but for the chart's candles and picked dates.
    pub const CHOICES: [TestRange; 4] = [TestRange::Months3, TestRange::Year, TestRange::Years5, TestRange::All];

    pub fn name(self) -> &'static str {
        match self {
            TestRange::Months3 => nt!("3 months"),
            TestRange::Year => nt!("1 year"),
            TestRange::Years5 => nt!("5 years"),
            TestRange::All => nt!("All"),
            TestRange::Dates(..) => nt!("Pick dates"),
        }
    }

    /// As it's saved, and as the agent says it.
    pub fn key(self) -> String {
        match self {
            TestRange::Months3 => "3m".into(),
            TestRange::Year => "1y".into(),
            TestRange::Years5 => "5y".into(),
            TestRange::All => "all".into(),
            TestRange::Dates(a, b) => format!("{a}..{b}"),
        }
    }

    pub fn parse(s: &str) -> Option<TestRange> {
        Some(match s.trim() {
            "3m" => TestRange::Months3,
            "1y" => TestRange::Year,
            "5y" => TestRange::Years5,
            "all" => TestRange::All,
            s => {
                let (a, b) = s.split_once("..")?;
                let (a, b): (Date, Date) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
                TestRange::Dates(a.min(b), a.max(b))
            }
        })
    }

    /// Its first and last day. `None` for a first one: as far back as it goes.
    fn days(self, today: Date) -> (Option<Date>, Date) {
        match self {
            TestRange::Months3 => (Some(today.saturating_sub(3.months())), today),
            TestRange::Year => (Some(today.saturating_sub(1.year())), today),
            TestRange::Years5 => (Some(today.saturating_sub(5.years())), today),
            TestRange::All => (None, today),
            TestRange::Dates(a, b) => (Some(a), b),
        }
    }

    /// The times it trades in (ms, the end left out). Those that end today
    /// have no end: only their start moves, once a day.
    pub fn span(self, today: Date, tz: &TimeZone) -> (i64, i64) {
        let at = |d: Date| d.to_zoned(tz.clone()).map(|z| z.timestamp().as_millisecond()).ok();
        let from = self.days(today).0.and_then(at).unwrap_or(i64::MIN);
        let to = match self {
            TestRange::Dates(_, b) => b.tomorrow().ok().and_then(at).unwrap_or(i64::MAX),
            _ => i64::MAX,
        };
        (from, to)
    }
}

impl Serialize for TestRange {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.key())
    }
}

/// A saved range; one this version doesn't know is the chart's candles, not
/// an unreadable layout.
pub(super) fn read<'de, D: Deserializer<'de>>(d: D) -> Result<Option<TestRange>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(v.as_str().and_then(TestRange::parse))
}

/// Where a chart is with loading its strategies' ranges.
#[derive(Default)]
pub(crate) struct Loading {
    /// The bars there were when an older page was last asked for.
    asked: Option<(usize, Instant)>,
    /// No more pages: the source failed, or the user stopped it.
    given_up: bool,
    /// The source failed: when to try again, and how often it has been.
    retry: Option<Instant>,
    retries: u32,
    /// Say it when there's less than asked for: the user just picked it.
    tell: bool,
    /// Why there's less, in a sentence (English or translated).
    pub short: Option<String>,
}

impl Chart {
    /// Today, in the zone this chart's dates are in.
    fn today(&self) -> Date {
        jiff::Zoned::now().with_time_zone(self.date_zone()).date()
    }

    /// Whether older history is still to come before strategy `s` can run.
    fn range_needs(&self, s: &StudyView) -> bool {
        let (Some(_), Some((from, _))) = (s.range, s.trade) else {
            return false;
        };
        let bars = self.history();
        if self.complete || self.testing.given_up || bars.len() >= MOST {
            return false;
        }
        let warm = lead(s);
        from == i64::MIN || bars.partition_point(|b| b.time < from) < warm
    }

    /// Brings every strategy's dates up to today, and holds those whose
    /// history isn't in. The ones to run again.
    pub(super) fn mind_ranges(&mut self) -> Vec<u64> {
        if self.studies.iter().all(|s| s.range.is_none() && s.trade.is_none()) {
            return Vec::new();
        }
        let (today, zone) = (self.today(), self.date_zone());
        let mut due = Vec::new();
        for i in 0..self.studies.len() {
            let trade = self.studies[i].range.map(|r| r.span(today, &zone));
            let new = std::mem::replace(&mut self.studies[i].trade, trade) != trade;
            let waits = self.range_needs(&self.studies[i]);
            let was = std::mem::replace(&mut self.studies[i].waits, waits);
            if new || was != waits {
                due.push(self.studies[i].uid);
            }
        }
        due
    }

    /// Picks strategy `uid`'s dates (`None`: the chart's candles).
    pub fn set_range(&mut self, uid: u64, range: Option<TestRange>) {
        let Some(s) = self.studies.iter_mut().find(|s| s.uid == uid) else {
            return;
        };
        s.range = range;
        self.testing = Loading {
            tell: range.is_some(),
            ..Default::default()
        };
        self.follow_ranges();
        self.touch();
    }

    /// The dates a strategy put back on the chart had (nothing to announce).
    pub(crate) fn restore_range(&mut self, uid: u64, range: Option<TestRange>) {
        if let Some(s) = self.studies.iter_mut().find(|s| s.uid == uid) {
            s.range = range;
            self.follow_ranges();
        }
    }

    /// [`Chart::mind_ranges`], running what changed.
    fn follow_ranges(&mut self) {
        let due = self.mind_ranges();
        if due.is_empty() {
            return;
        }
        for i in self.study_order() {
            let uid = self.studies[i].uid;
            if due.contains(&uid) {
                self.run_study(i, true);
                self.refresh_readers(uid);
            }
        }
        self.touch();
    }

    /// Another symbol or interval: its history has to be loaded too. (The
    /// button says it when there's less, not a notification each time.)
    pub(super) fn ranges_start_over(&mut self) {
        self.testing = Loading::default();
    }

    /// Whether a strategy waits for older history.
    pub fn loading_range(&self) -> bool {
        self.studies.iter().any(|s| s.waits)
    }

    /// The same, with pages of it asked for.
    pub(super) fn asks_for_range(&self) -> bool {
        self.testing.asked.is_some() && self.loading_range()
    }

    /// Enough of it: the strategies run on what's there.
    pub fn stop_loading_range(&mut self) {
        self.testing.given_up = true;
        self.testing.retry = None;
        self.follow_ranges();
    }

    /// One look at the history its strategies' ranges need.
    fn range_step(&mut self) -> Step {
        if !self.loading_range() {
            return Step::There;
        }
        let n = self.history().len();
        let failed = match &self.status {
            // (Yahoo's say so until their first poll, with the history in.)
            Status::Loading if n > 0 => None,
            Status::Loading => return Step::Wait,
            Status::Offline(e) | Status::Error(e) => Some(e.clone()),
            Status::Live => None,
        };
        // (Someone's going to a date: that loads it too.)
        if n == 0 || self.going.is_some() {
            return Step::Wait;
        }
        super::goto::page(&mut self.testing.asked, n, failed)
    }

    /// Why the history is shorter than the ranges ask for, once it's loaded.
    fn range_short(&self) -> Option<String> {
        let first = self.history().first()?.time;
        let from = |s: &StudyView| s.trade.filter(|_| s.range.is_some()).map(|t| t.0);
        let cut = self.history().len() >= MOST && !self.complete;
        let less = self.studies.iter().filter_map(from).any(|t| match t {
            i64::MIN => cut,
            t => {
                // (A day off at the start isn't missing history.)
                let day = |ms| jiff::Timestamp::from_millisecond(ms).map(|x| x.to_zoned(self.date_zone()).date());
                first > t && day(first).ok() != day(t).ok()
            }
        });
        less.then(|| if cut { super::goto::far() } else { super::goto::whole() })
    }

    /// The first and last day strategy `s` trades on, as its button has
    /// them: the ones it asks for, or the ones there are when that's less.
    pub fn range_days(&self, s: &StudyView) -> Option<(Date, Date)> {
        let zone = self.date_zone();
        let day = |ms: i64| {
            Some(
                jiff::Timestamp::from_millisecond(ms)
                    .ok()?
                    .to_zoned(zone.clone())
                    .date(),
            )
        };
        let (first, last) = (day(self.bars.first()?.time)?, day(self.bars.last()?.time)?);
        let Some(range) = s.range else {
            return Some((first, last));
        };
        let (from, to) = range.days(self.today());
        let from = match from {
            Some(from) if s.waits || last < from => from,
            Some(from) => from.max(first),
            None => first,
        };
        // (Up to today, over a weekend and holidays too.)
        let to = to.min(self.today());
        let stale = to.since(last).is_ok_and(|d| d.get_days() > 7);
        let to = if stale && last >= from || self.replaying() && last < to && last >= from {
            last
        } else {
            to
        };
        Some((from, to))
    }
}

impl StudyView {
    /// When its picked dates end (ms); `None` for those that don't.
    pub(crate) fn until(&self) -> Option<i64> {
        self.trade.map(|t| t.1).filter(|t| *t != i64::MAX)
    }
}

/// How many bars back strategy `s` says it looks.
fn warm_up(s: &StudyView) -> usize {
    let pine = s
        .inst
        .latest_state()
        .and_then(|a| a.downcast_ref::<opentern_pine::PineStudy>());
    pine.map_or(0, opentern_pine::PineStudy::max_bars_back)
}

/// The candles strategy `s` warms up on before its first day.
pub(crate) fn lead(s: &StudyView) -> usize {
    WARM.max(warm_up(s))
}

impl crate::app::App {
    /// Strategy `uid`'s dates, for the agent.
    pub(crate) fn range_json(&self, uid: u64) -> serde_json::Value {
        let c = &self.chart;
        let Some(s) = c.studies.iter().find(|s| s.uid == uid) else {
            return serde_json::Value::Null;
        };
        let days = c.range_days(s);
        serde_json::json!({
            "range": s.range.map_or("chart".to_string(), TestRange::key),
            "from": days.map(|d| d.0.to_string()),
            "to": days.map(|d| d.1.to_string()),
            "loading": s.range.is_some() && c.computing(uid),
            "shorter_because": c.testing.short.as_ref().filter(|_| s.range.is_some() && !s.waits),
        })
    }

    /// Keeps the strategies' ranges at today's dates, and loads the history
    /// they need a page at a time.
    pub(crate) fn poll_ranges(&mut self) {
        let (mut more, mut notes) = (Vec::new(), Vec::new());
        for c in crate::desk::charts_mut(&mut self.chart, &mut self.slots, &mut self.desks) {
            if c.asleep || c.studies.iter().all(|s| s.range.is_none() && s.trade.is_none()) {
                continue;
            }
            if c.testing.retry.is_some_and(|t| Instant::now() >= t) && c.status == Status::Live {
                c.testing.given_up = false;
                c.testing.retry = None;
                c.testing.asked = None;
            }
            c.follow_ranges();
            match c.range_step() {
                Step::There => {
                    if !c.testing.given_up && !c.history().is_empty() && c.status != Status::Loading {
                        c.testing.short = c.range_short();
                    }
                    if let Some(why) = c.testing.short.clone().filter(|_| std::mem::take(&mut c.testing.tell)) {
                        notes.push(why);
                    }
                    continue;
                }
                Step::More => more.push(c.id),
                Step::Stay(why) | Step::Short(why) => {
                    c.testing.given_up = true;
                    if c.status != Status::Live && c.testing.retries < RETRIES {
                        c.testing.retry = Some(Instant::now() + RETRY * 2u32.pow(c.testing.retries));
                        c.testing.retries += 1;
                    }
                    c.testing.short = Some(why.clone());
                    if std::mem::take(&mut c.testing.tell) {
                        notes.push(why);
                    }
                    c.follow_ranges();
                    continue;
                }
                Step::Wait => {}
            }
            self.egui_ctx.request_repaint_after(Duration::from_millis(500));
        }
        for chart in more {
            self.hub.send(opentern_data::Request::More { chart });
        }
        notes.dedup();
        for why in notes {
            let body = crate::i18n::trm(&why).to_string();
            self.notify(crate::icons::ph::CALENDAR_BLANK, tr("Strategy Report"), &body, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::{SavedStudy, StudyLook};
    use crate::strategy::closed_broker;
    use opentern_core::{Bar, Timeframe};
    use opentern_data::Event;
    use opentern_engine::{Broker, Report};
    use opentern_series::study::{About, Instance};

    const DAY: i64 = 86_400_000;

    fn day(s: &str) -> Date {
        s.parse().unwrap()
    }

    fn at(s: &str, tz: &TimeZone) -> i64 {
        day(s).to_zoned(tz.clone()).unwrap().timestamp().as_millisecond()
    }

    fn zone(s: &str) -> TimeZone {
        TimeZone::get(s).unwrap()
    }

    fn wave(from: i64, n: usize, each: i64) -> Vec<Bar> {
        let price = |t: i64| {
            let d = t as f64 / each as f64;
            100.0 + 12.0 * (d / 9.0).sin() + 7.0 * (d / 23.0).cos() + (d * 0.7).sin()
        };
        (0..n as i64)
            .map(|i| {
                let (o, c) = (price(from + (i - 1) * each), price(from + i * each));
                Bar {
                    time: from + i * each,
                    open: o,
                    high: o.max(c) + 0.8,
                    low: o.min(c) - 0.8,
                    close: c,
                    quote_volume: None,
                    volume: 10.0,
                }
            })
            .collect()
    }

    const CROSS: &str = "//@version=6\nstrategy(\"Cross\", overlay=true, initial_capital=10000, default_qty_type=strategy.percent_of_equity, default_qty_value=50)\n\
        f = ta.sma(close, 5)\ns = ta.sma(close, 20)\nok = GATE\n\
        if ok and ta.crossover(f, s)\n    strategy.entry(\"L\", strategy.long)\n\
        if ok and ta.crossunder(f, s)\n    strategy.entry(\"S\", strategy.short)\n\
        plot(strategy.equity)";

    fn cross(gate: &str) -> Instance {
        let env = crate::pine_host::env_of(&opentern_core::starter_watchlist()[0]);
        let s = opentern_pine::compile(&CROSS.replace("GATE", gate), "cross.pine", env).unwrap();
        Instance::with_factory(s.meta(), &s.meta().default_inputs(), s.factory())
    }

    fn luau(gate: &str) -> Instance {
        let src = format!(
            "strategy(\"Cross\", {{ overlay = true, initial_capital = 10000 }})\n\
             function on_bar(bar)\n  local f, s = ta.sma(bar.close, 5), ta.sma(bar.close, 20)\n\
             local up, down = ta.crossover(f, s), ta.crossunder(f, s)\n  local ok = {gate}\n\
             if ok and up then strategy.entry(\"L\", \"long\") end\n\
             if ok and down then strategy.entry(\"S\", \"short\") end\nend"
        );
        let host = crate::pine_host::inproc_lang(crate::scripting::Lang::Luau);
        let sym = crate::pine_host::syminfo_of(&opentern_core::starter_watchlist()[0]);
        let c = opentern_script::inproc::compile(host, &src, "cross.luau", sym).unwrap();
        Instance::with_factory(c.meta(), &c.meta().default_inputs(), c.factory())
    }

    fn ran(mut inst: Instance, bars: &[Bar], trade: Option<(i64, i64)>) -> Broker {
        inst.set_about(About {
            trade,
            ..Default::default()
        });
        inst.recompute(bars, &vec![true; bars.len()], Timeframe::parse("1D").unwrap());
        closed_broker(&inst, bars, false).unwrap()
    }

    fn trades(b: &Broker) -> Vec<(i64, f64, i64, f64, f64)> {
        (b.trades.iter())
            .map(|t| (t.entry_time, t.entry_price, t.exit_time, t.exit_price, t.pnl))
            .collect()
    }

    fn chart(tf: &str, bars: Vec<Bar>, complete: bool) -> Chart {
        let sym = opentern_core::starter_watchlist().remove(0);
        let mut c = Chart::new(1, sym, Timeframe::parse(tf).unwrap());
        c.tz = TimeZone::UTC;
        page(&mut c, bars, complete);
        c.status = Status::Live;
        c
    }

    fn page(c: &mut Chart, bars: Vec<Bar>, complete: bool) {
        c.apply(Event::Bars {
            chart: 1,
            bars,
            complete,
        });
    }

    fn add(c: &mut Chart) -> u64 {
        let inst = cross("true");
        let look = StudyLook::defaults(inst.meta);
        c.add_instance(inst, look, None, true)
    }

    fn broker(c: &Chart, uid: u64) -> Broker {
        let s = c.studies.iter().find(|s| s.uid == uid).unwrap();
        closed_broker(&s.inst, &c.bars, false).unwrap()
    }

    #[test]
    fn each_choices_dates() {
        let utc = TimeZone::UTC;
        let today = day("2026-12-31");
        for (r, from) in [
            (TestRange::Months3, "2026-09-30"),
            (TestRange::Year, "2025-12-31"),
            (TestRange::Years5, "2021-12-31"),
        ] {
            assert_eq!(r.span(today, &utc), (at(from, &utc), i64::MAX));
        }
        assert_eq!(TestRange::All.span(today, &utc), (i64::MIN, i64::MAX));
        // A leap day a year on, and a whole day of its zone, clocks changed
        // or not.
        assert_eq!(TestRange::Year.span(day("2028-02-29"), &utc).0, at("2027-02-28", &utc));
        let (ny, ist) = (zone("America/New_York"), zone("Asia/Kolkata"));
        let march = TestRange::Dates(day("2026-03-08"), day("2026-03-08"));
        let (a, b) = march.span(today, &ny);
        assert_eq!((a, b - a), (at("2026-03-08", &ny), 23 * 3_600_000));
        let (a, b) = march.span(today, &ist);
        assert_eq!((a, b - a), (at("2026-03-08", &utc) - 19_800_000, DAY));
        for r in TestRange::CHOICES.into_iter().chain([march]) {
            assert_eq!(TestRange::parse(&r.key()), Some(r));
        }
        assert_eq!(
            TestRange::parse("2026-02-01..2025-02-01"),
            Some(TestRange::Dates(day("2025-02-01"), day("2026-02-01")))
        );
        for bad in ["", "2y", "2026-01-01", "2026-13-01..2026-12-01"] {
            assert_eq!(TestRange::parse(bad), None, "{bad}");
        }
    }

    /// Daily candles are stamped at UTC midnight, whatever the chart's zone.
    #[test]
    fn days_are_in_the_charts_zone_on_intraday_only() {
        for (tf, zone) in [("1h", "Asia/Kolkata"), ("1D", "UTC"), ("1W", "UTC")] {
            let ms = if tf == "1h" { 3_600_000 } else { DAY };
            let mut c = chart(tf, wave(at("2025-01-01", &TimeZone::UTC), 900, ms), true);
            c.tz = TimeZone::get("Asia/Kolkata").unwrap();
            let uid = add(&mut c);
            c.set_range(uid, Some(TestRange::Dates(day("2025-01-10"), day("2025-01-20"))));
            let trade = c.studies[0].trade.unwrap();
            let tz = TimeZone::get(zone).unwrap();
            assert_eq!(trade, (at("2025-01-10", &tz), at("2025-01-21", &tz)), "{tf}");
            assert_eq!(
                c.range_days(&c.studies[0]),
                Some((day("2025-01-10"), day("2025-01-20")))
            );
        }
    }

    /// The same trades from a script that keeps to 2025 itself, on All, and
    /// from the one without dates, on 2025; and only the overlap with both.
    #[test]
    fn a_range_trades_as_the_scripts_own_dates_do() {
        let utc = TimeZone::UTC;
        let bars = wave(at("2023-06-01", &utc), 1200, DAY);
        let (from, to) = (at("2025-01-01", &utc), at("2026-01-01", &utc));
        let year = TestRange::Dates(day("2025-01-01"), day("2025-12-31"));
        let span = Some(year.span(day("2026-12-31"), &utc));
        assert_eq!(span, Some((from, to)));
        let all = Some(TestRange::All.span(day("2026-12-31"), &utc));
        type Make = fn(&str) -> Instance;
        for (make, gate) in [
            (cross as Make, format!("time >= {from} and time < {to}")),
            (luau as Make, format!("bar.time >= {from} and bar.time < {to}")),
        ] {
            let (own, ranged) = (ran(make(&gate), &bars, all), ran(make("true"), &bars, span));
            let (a, b) = (trades(&own), trades(&ranged));
            assert!(b.len() > 8, "{}", b.len());
            assert_eq!(a[..b.len()], b[..]);
            // (An order from its last day fills the day after.)
            assert!(a.len() - b.len() <= 1 && a[b.len()..].iter().all(|t| t.2 == to));
            // What's open on the last day stays open, at that day's close.
            let w = ranged.window(&bars);
            assert_eq!((bars[w.start].time, bars[w.end - 1].time), (from, to - DAY));
            assert_eq!(ranged.lots.len(), 1);
            let r = Report::new(&ranged, &bars);
            assert_eq!(r.open_pnl, ranged.open_profit(bars[w.end - 1].close));
            assert_eq!(ranged.equity[w.end - 1], *ranged.equity.last().unwrap());
            // Its own dates and the button's: the overlap.
            let half = TestRange::Dates(day("2025-07-01"), day("2026-06-30"));
            let both = ran(make(&gate), &bars, Some(half.span(day("2026-12-31"), &utc)));
            assert!(!both.trades.is_empty());
            let inside = at("2025-07-01", &utc)..to + DAY;
            assert!(both.fills.iter().all(|f| inside.contains(&f.time)));
            // With no dates it's the run there always was.
            assert_eq!(
                trades(&ran(make("true"), &bars, None)),
                trades(&ran(make("true"), &bars, all))
            );
        }
    }

    /// A Python strategy's orders are filled by the same broker.
    #[test]
    fn a_python_strategys_orders_keep_to_the_dates() {
        let utc = TimeZone::UTC;
        let bars = wave(at("2024-10-01", &utc), 500, DAY);
        let (from, to) = (at("2025-01-01", &utc), at("2026-01-01", &utc));
        let intents = |keep: &dyn Fn(i64) -> bool| -> Vec<serde_json::Value> {
            (0..bars.len())
                .filter(|i| i % 5 == 0 && keep(bars[*i].time))
                .map(|i| serde_json::json!({"bar": i, "type": "entry", "id": "E", "long": i % 10 == 0}))
                .collect()
        };
        let run = |i: &[serde_json::Value], span| crate::strategy::replay(Default::default(), i, &bars, false, span);
        let own = run(&intents(&|t| (from..to).contains(&t)), None);
        let ranged = run(&intents(&|_| true), Some((from, to)));
        let (a, b) = (trades(&own), trades(&ranged));
        assert!(b.len() > 60 && a.len() - b.len() <= 1);
        assert_eq!(a[..b.len()], b[..]);
    }

    /// Older pages load until the range and its warm-up are in, the view
    /// stays, and the strategy runs once they are.
    #[test]
    fn its_history_loads_first() {
        let utc = TimeZone::UTC;
        let (t0, from) = (at("2025-06-01", &utc), day("2025-02-01"));
        let all = wave(t0 - 900 * DAY, 1200, DAY);
        let mut c = chart("1D", all[900..].to_vec(), false);
        let uid = add(&mut c);
        let before = trades(&broker(&c, uid));
        c.view.right = 150.0;
        assert!(!c.loading_range() && c.range_step() == Step::There);
        c.set_range(uid, Some(TestRange::Dates(from, day("2025-12-31"))));
        assert!(c.computing(uid) && c.loading_range());
        assert_eq!(c.range_step(), Step::More);
        assert_eq!(c.range_step(), Step::Wait, "one page at a time");
        // The first day is in, but not the candles before it.
        page(&mut c, all[600..].to_vec(), false);
        assert!(c.loading_range());
        assert_eq!(c.range_step(), Step::More);
        page(&mut c, all[200..].to_vec(), false);
        assert_eq!(c.range_step(), Step::There);
        assert!(!c.computing(uid));
        assert_eq!(c.view.right, 150.0 + 700.0, "the view stays on its candles");
        let b = broker(&c, uid);
        let first = at("2025-02-01", &utc);
        assert!(b.trades.len() > 5 && b.fills.iter().all(|f| f.time >= first));
        assert_eq!(b.trades, ran(cross("true"), &c.bars, c.studies[0].trade).trades);
        // A new candle steps it: no whole run again.
        let new = wave(c.bars.last().unwrap().time + DAY, 1, DAY)[0];
        c.apply(Event::Tick { chart: 1, bar: new });
        c.follow_ranges();
        assert_eq!(broker(&c, uid).equity.len(), c.bars.len());
        // Back to the chart's candles: as a run that never had dates.
        c.set_range(uid, None);
        assert_eq!(broker(&c, uid), ran(cross("true"), &c.bars, None));
        assert!(!before.is_empty());
    }

    #[test]
    fn less_history_than_asked_for() {
        let utc = TimeZone::UTC;
        let t0 = at("2025-03-10", &utc);
        let mut c = chart("1D", wave(t0, 300, DAY), false);
        let uid = add(&mut c);
        c.set_range(uid, Some(TestRange::Years5));
        assert_eq!(c.range_step(), Step::More);
        page(&mut c, wave(t0 - 9 * DAY, 309, DAY), true);
        assert_eq!(c.range_step(), Step::There);
        assert_eq!(c.range_short(), Some(super::super::goto::whole()));
        // The button has the first day there is.
        assert_eq!(c.range_days(&c.studies[0]).unwrap().0, day("2025-03-01"));
        assert!(!broker(&c, uid).trades.is_empty());
        // All is all of it: nothing to say.
        c.set_range(uid, Some(TestRange::All));
        assert_eq!((c.range_step(), c.range_short()), (Step::There, None));
        // The days are there, only not the ones before them.
        c.set_range(uid, Some(TestRange::Dates(day("2025-03-01"), day("2025-05-01"))));
        assert_eq!((c.range_step(), c.range_short()), (Step::There, None));
    }

    /// The most a chart loads: it stops there, says so, and trades on that.
    #[test]
    fn the_limit() {
        let n = MOST as i64;
        let t0 = at("2026-06-01", &TimeZone::UTC) - n * 60_000;
        let flat = |i: i64| Bar {
            time: t0 + i * 60_000,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            quote_volume: None,
            volume: 1.0,
        };
        let mut c = chart("1m", (0..n).map(flat).collect(), false);
        // (Only what's worked out from the bars: no run over all of them.)
        let look = StudyLook::defaults(cross("true").meta);
        let empty = std::mem::take(&mut c.bars);
        let uid = c.add_instance(cross("true"), look, None, true);
        for r in [TestRange::Years5, TestRange::All] {
            c.studies[0].range = Some(r);
            c.mind_ranges();
            assert!(!c.loading_range());
            assert_eq!(c.range_short(), Some(super::super::goto::far()), "{r:?}");
        }
        c.bars = empty;
        let first = jiff::Timestamp::from_millisecond(t0)
            .unwrap()
            .to_zoned(TimeZone::UTC)
            .date();
        assert_eq!(
            c.range_days(c.studies.iter().find(|s| s.uid == uid).unwrap())
                .map(|d| d.0),
            Some(first)
        );
    }

    /// The source fails: what there is stays usable, and a new choice (or
    /// the source coming back) tries again.
    #[test]
    fn a_source_that_fails() {
        let t0 = at("2025-03-10", &TimeZone::UTC);
        let mut d = crate::drive::Driver::new("range-fails");
        d.app.chart = chart("1D", wave(t0, 300, DAY), false);
        let c = &mut d.app.chart;
        let uid = add(c);
        c.set_range(uid, Some(TestRange::Years5));
        assert_eq!(c.range_step(), Step::More);
        c.status = Status::Offline("No connection".into());
        d.app.poll_ranges();
        let c = &mut d.app.chart;
        assert!(!c.loading_range() && !broker(c, uid).trades.is_empty());
        assert_eq!(c.testing.short.as_deref(), Some("No connection"));
        // Back online: it goes on, but not on every price that comes in.
        for n in 1..=RETRIES {
            let c = &mut d.app.chart;
            c.status = Status::Live;
            let wait = c.testing.retry.unwrap().duration_since(Instant::now());
            assert!(wait > RETRY * 2u32.pow(n - 1) - Duration::from_secs(5), "{wait:?}");
            d.app.poll_ranges();
            assert!(!d.app.chart.loading_range());
            d.app.chart.testing.retry = Some(Instant::now());
            d.app.poll_ranges();
            assert!(d.app.chart.loading_range());
            d.app.chart.status = Status::Offline("No connection".into());
            d.app.poll_ranges();
            assert!(!d.app.chart.loading_range());
        }
        // Enough of it, until something is picked.
        assert!(d.app.chart.testing.retry.is_none());
        d.app.chart.status = Status::Live;
        d.app.chart.set_range(uid, Some(TestRange::Years5));
        assert!(d.app.chart.loading_range());
        // Stopped by hand, or another choice while it loads.
        d.app.chart.stop_loading_range();
        assert!(!d.app.chart.loading_range());
        d.app.chart.set_range(uid, Some(TestRange::Year));
        assert!(d.app.chart.loading_range());
        d.app.chart.set_range(uid, None);
        assert!(!d.app.chart.loading_range());
    }

    /// Two strategies on one chart, each with its own dates.
    #[test]
    fn each_strategy_has_its_own() {
        let t0 = at("2024-01-01", &TimeZone::UTC);
        let mut c = chart("1D", wave(t0, 900, DAY), true);
        let (a, b, plain) = (add(&mut c), add(&mut c), add(&mut c));
        c.set_range(a, Some(TestRange::Dates(day("2025-01-01"), day("2025-06-30"))));
        c.set_range(b, Some(TestRange::Dates(day("2025-07-01"), day("2025-12-31"))));
        let times = |c: &Chart, uid| -> (i64, i64) {
            let f: Vec<i64> = broker(c, uid).fills.iter().map(|f| f.time).collect();
            (f[0], f[f.len() - 1])
        };
        let mid = at("2025-07-01", &TimeZone::UTC);
        assert!(times(&c, a).1 < mid && times(&c, b).0 >= mid);
        assert_eq!(broker(&c, plain), ran(cross("true"), &c.bars, None));
        // Saved with each, and read back; not in one without.
        let saved = c.saved_studies();
        let json = serde_json::to_value(&saved).unwrap();
        assert_eq!(json[0]["range"], "2025-01-01..2025-06-30");
        assert!(json[2].get("range").is_none(), "an older layout's shape");
        assert_eq!(serde_json::from_value::<Vec<SavedStudy>>(json.clone()).unwrap(), saved);
        // One a newer version wrote doesn't take the strategy with it.
        let mut newer = json[0].clone();
        newer["range"] = serde_json::json!({"last": 30});
        assert_eq!(serde_json::from_value::<SavedStudy>(newer).unwrap().range, None);
    }

    /// In a replay nothing after its moment counts, and the dates stay.
    #[test]
    fn a_replay_ends_it_early() {
        let t0 = at("2024-01-01", &TimeZone::UTC);
        let mut c = chart("1D", wave(t0, 900, DAY), true);
        let uid = add(&mut c);
        c.set_range(uid, Some(TestRange::Dates(day("2025-01-01"), day("2025-12-31"))));
        let whole = trades(&broker(&c, uid));
        let now = at("2025-08-01", &TimeZone::UTC);
        c.replay_at(now);
        let part = trades(&broker(&c, uid));
        assert!(!part.is_empty() && part.len() < whole.len());
        assert_eq!(part[..], whole[..part.len()]);
        assert!(part.iter().all(|t| t.2 <= now));
        assert!(c.range_days(&c.studies[0]).unwrap().1 <= day("2025-08-01"));
    }
}
