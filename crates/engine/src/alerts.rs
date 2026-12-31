//! Alerts: what to watch, and when it fires. The app feeds each alert the
//! watched value and the level it's compared with (a price, a line's price
//! now, another plot) as prices arrive; [`Watch::feed`] decides, following
//! TradingView's trigger options. Script alerts (`alert()`,
//! `alertcondition`) are events from the script and don't go through here.

use opentern_core::Bar;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    Crossing,
    CrossingUp,
    CrossingDown,
    GreaterThan,
    LessThan,
}

impl Op {
    pub const ALL: [Op; 5] = [
        Op::Crossing,
        Op::CrossingUp,
        Op::CrossingDown,
        Op::GreaterThan,
        Op::LessThan,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Op::Crossing => "Crossing",
            Op::CrossingUp => "Crossing up",
            Op::CrossingDown => "Crossing down",
            Op::GreaterThan => "Greater than",
            Op::LessThan => "Less than",
        }
    }

    /// It happens at a moment, instead of holding for a while.
    pub fn event(self) -> bool {
        !matches!(self, Op::GreaterThan | Op::LessThan)
    }

    /// Whether the condition holds, given the previous and the current
    /// (value, level) pair. Crossings need a previous pair.
    pub fn test(self, prev: Option<(f64, f64)>, now: (f64, f64)) -> bool {
        let (v, l) = now;
        if v.is_nan() || l.is_nan() {
            return false;
        }
        match self {
            Op::GreaterThan => v > l,
            Op::LessThan => v < l,
            _ => {
                let Some((pv, pl)) = prev else { return false };
                if pv.is_nan() || pl.is_nan() {
                    return false;
                }
                let up = pv <= pl && v > l;
                let down = pv >= pl && v < l;
                match self {
                    Op::CrossingUp => up,
                    Op::CrossingDown => down,
                    _ => up || down,
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Freq {
    /// Fires once, then turns itself off.
    #[default]
    Once,
    OncePerBar,
    /// Checked only when a bar closes, on its closing values.
    OncePerBarClose,
    /// Every time it holds (at most once a second).
    EveryTime,
}

impl Freq {
    pub const ALL: [Freq; 4] = [Freq::Once, Freq::OncePerBar, Freq::OncePerBarClose, Freq::EveryTime];

    /// Its name in plain letters, for the agents' tools.
    pub fn key(self) -> &'static str {
        match self {
            Freq::Once => "once",
            Freq::OncePerBar => "once_per_bar",
            Freq::OncePerBarClose => "once_per_bar_close",
            Freq::EveryTime => "every_time",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Freq::Once => "Only once",
            Freq::OncePerBar => "Once per bar",
            Freq::OncePerBarClose => "Once per bar close",
            Freq::EveryTime => "Every time",
        }
    }
}

/// Which way a percentage move counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dir {
    Up,
    Down,
    Either,
}

impl Dir {
    pub const ALL: [Dir; 3] = [Dir::Up, Dir::Down, Dir::Either];

    pub fn name(self) -> &'static str {
        match self {
            Dir::Up => "Moving up",
            Dir::Down => "Moving down",
            Dir::Either => "Moving up or down",
        }
    }
}

/// What an alert compares.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Condition {
    /// The symbol's price against a fixed level.
    Price { op: Op, value: f64 },
    /// The price against a drawn line (its price at each moment, by time).
    Line {
        op: Op,
        t1: i64,
        p1: f64,
        t2: i64,
        p2: f64,
        /// Rays and extended lines go on past their ends.
        extend: bool,
        /// The drawing, to follow it if it moves.
        drawing: Option<u64>,
    },
    /// A study's plot against a level or the price.
    Plot {
        uid: u64,
        study: String,
        plot: usize,
        title: String,
        op: Op,
        /// `None` compares with the price.
        value: Option<f64>,
    },
    /// A script's `alertcondition` (by title) or any `alert()` call.
    Script {
        uid: u64,
        study: String,
        title: Option<String>,
    },
    /// The price moving by `pct` percent from the close `bars` bars of the
    /// alert's interval back (1 bar on 1D: since the last day's close).
    Move { dir: Dir, pct: f64, bars: u32 },
}

impl Condition {
    pub fn summary(&self) -> String {
        match self {
            Condition::Price { op, value } => format!("Price {} {}", op.name().to_lowercase(), trim(*value)),
            Condition::Line { op, .. } => format!("Price {} the line", op.name().to_lowercase()),
            Condition::Plot { title, op, value, .. } => match value {
                Some(v) => format!("{title} {} {}", op.name().to_lowercase(), trim(*v)),
                None => format!("{title} {} the price", op.name().to_lowercase()),
            },
            Condition::Script { study, title, .. } => match title {
                Some(t) => format!("{study}: {t}"),
                None => format!("{study}: any alert() call"),
            },
            Condition::Move { dir, pct, bars } => {
                let p = trim(*pct);
                match (dir, *bars) {
                    (Dir::Up, 1) => format!("Moving up {}% in 1 bar", p),
                    (Dir::Up, bars) => format!("Moving up {}% in {bars} bars", p),
                    (Dir::Down, 1) => format!("Moving down {}% in 1 bar", p),
                    (Dir::Down, bars) => format!("Moving down {}% in {bars} bars", p),
                    (Dir::Either, 1) => format!("Moving up or down {}% in 1 bar", p),
                    (Dir::Either, bars) => format!("Moving up or down {}% in {bars} bars", p),
                }
            }
        }
    }

    /// A study's plot or a script's alert: what it sees depends on its
    /// interval's bars (RSI on 5 minutes isn't RSI on 1 hour).
    pub fn on_study(&self) -> bool {
        matches!(self, Condition::Plot { .. } | Condition::Script { .. })
    }

    /// It goes by the price itself, against a level or a line.
    pub fn on_price(&self) -> bool {
        matches!(self, Condition::Price { .. } | Condition::Line { .. })
    }

    /// The comparison [`Watch::feed`] makes (none for script alerts).
    pub fn op(&self) -> Option<Op> {
        match self {
            Condition::Price { op, .. } | Condition::Line { op, .. } | Condition::Plot { op, .. } => Some(*op),
            Condition::Move { dir: Dir::Down, .. } => Some(Op::LessThan),
            Condition::Move { .. } => Some(Op::GreaterThan),
            Condition::Script { .. } => None,
        }
    }

    /// A move's (value, level) for [`Watch::feed`], from the closes now and
    /// `bars` bars back.
    pub fn move_values(&self, now: f64, then: f64) -> Option<(f64, f64)> {
        let Condition::Move { dir, pct, .. } = self else {
            return None;
        };
        if !(now.is_finite() && then.is_finite() && then != 0.0) {
            return None;
        }
        let change = (now / then - 1.0) * 100.0;
        Some(match dir {
            Dir::Up => (change, *pct),
            Dir::Down => (change, -pct),
            Dir::Either => (change.abs(), *pct),
        })
    }

    /// How many bars back a move looks (0 for other conditions).
    pub fn move_bars(&self) -> usize {
        match self {
            Condition::Move { bars, .. } => *bars as usize,
            _ => 0,
        }
    }

    /// A move's reference: the close `bars` bars before the last one.
    pub fn move_from(&self, closes: &[f64]) -> Option<(f64, f64)> {
        let Condition::Move { bars, .. } = self else {
            return None;
        };
        let n = closes.len();
        let k = *bars as usize;
        if k == 0 || n <= k {
            return None;
        }
        self.move_values(closes[n - 1], closes[n - 1 - k])
    }

    /// A line's price at time `t` (`None` outside a segment's ends).
    pub fn line_price(&self, t: i64) -> Option<f64> {
        let Condition::Line {
            t1, p1, t2, p2, extend, ..
        } = self
        else {
            return None;
        };
        if t1 == t2 {
            return Some(*p2);
        }
        let (a, b) = if t1 < t2 {
            ((t1, p1), (t2, p2))
        } else {
            ((t2, p2), (t1, p1))
        };
        if !extend && (t < *a.0 || t > *b.0) {
            return None;
        }
        let k = (t - a.0) as f64 / (b.0 - a.0) as f64;
        Some(a.1 + (b.1 - a.1) * k)
    }
}

fn trim(v: f64) -> String {
    let s = format!("{v:.8}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The most conditions one alert can have.
pub const MAX_CONDITIONS: usize = 4;

/// Another condition of an alert that rings when all of its are true.
#[derive(Clone, Debug, PartialEq)]
pub struct Also {
    pub condition: Condition,
    /// As [`Alert::study_spec`].
    pub study_spec: Option<StudySpec>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, remote = "Self")]
pub struct Alert {
    pub id: i64,
    pub name: String,
    /// Symbol id (`BINANCE:BTCUSDT`).
    pub symbol: String,
    /// The interval bars are counted on (once per bar, bar close).
    pub tf: String,
    pub condition: Condition,
    /// The conditions besides it: it rings when all are true.
    #[serde(skip)]
    pub more: Vec<Also>,
    pub freq: Freq,
    /// Off after this time (ms), if set.
    pub expires: Option<i64>,
    /// The message; `{{close}}`, `{{ticker}}`, … are filled in.
    pub message: String,
    pub active: bool,
    pub notify: bool,
    pub sound: bool,
    /// This alert's own tone (a key such as `chime`), else the one set in
    /// Settings → Notifications.
    pub tone: Option<String>,
    /// How many times its tone plays (0: until the person stops it), else
    /// as set in Settings → Notifications.
    pub repeat: Option<u32>,
    pub webhook: String,
    pub telegram: bool,
    pub email: bool,
    pub created: i64,
    pub fired: u32,
    pub last_fired: Option<i64>,
    /// The symbol's details, so it can be watched with no chart open.
    pub sym: Option<opentern_core::Symbol>,
    /// Plot and script alerts: the study to run when it isn't on a chart.
    pub study_spec: Option<StudySpec>,
    /// A watchlist alert: the condition is checked on every symbol in the
    /// list, each on its own (`symbol` is then empty).
    pub list: Option<ListTarget>,
    /// The last time each way of telling the person failed, if it hasn't
    /// worked since (issue #44): shown on the alert's row.
    pub failures: Vec<Failure>,
    /// US stocks: whether it watches pre-market, after hours and the night
    /// too. `None` (alerts from before there was a choice): as the chart
    /// showing it does.
    pub ext: Option<bool>,
}

/// A way of telling the person that didn't work.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Failure {
    /// "Notification", "Sound", "Webhook", "Telegram" or "Email".
    pub channel: String,
    /// Short and plain ("HTTP 502", "Connection refused"), never holding a
    /// URL, token or password.
    pub reason: String,
    /// When (ms).
    pub time: i64,
}

/// The watchlist an alert covers, with its symbols as they were last
/// seen (so the background process can watch them with no window).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ListTarget {
    pub name: String,
    pub symbols: Vec<opentern_core::Symbol>,
}

/// A study as an alert remembers it: a built-in's id (`rsi`) or a
/// script's (`pine:file.pine`), and its inputs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudySpec {
    pub id: String,
    pub inputs: serde_json::Value,
    /// A strategy whose picked dates end: from then on (ms) there's nothing
    /// new to trade, and its `alert()` calls stay quiet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

impl Default for Alert {
    fn default() -> Self {
        Alert {
            id: 0,
            name: String::new(),
            symbol: String::new(),
            tf: "1m".into(),
            condition: Condition::Price {
                op: Op::Crossing,
                value: 0.0,
            },
            more: Vec::new(),
            freq: Freq::Once,
            expires: None,
            message: String::new(),
            active: true,
            notify: true,
            sound: true,
            tone: None,
            repeat: None,
            webhook: String::new(),
            telegram: false,
            email: false,
            created: 0,
            fired: 0,
            last_fired: None,
            sym: None,
            study_spec: None,
            list: None,
            failures: Vec::new(),
            ext: None,
        }
    }
}

// One condition is saved as it always was. Several are saved as
// `"condition": {"All": [..]}` and `"study_specs": [..]`: an Opentern from
// before them can't read that and leaves the alert alone. It would have
// rung on the first condition alone.
impl Serialize for Alert {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.more.is_empty() {
            return Alert::serialize(self, s);
        }
        use serde::ser::Error;
        let mut v = Alert::serialize(self, serde_json::value::Serializer).map_err(S::Error::custom)?;
        let all: Vec<&Condition> = self.conditions().collect();
        let specs: Vec<Option<&StudySpec>> = (0..all.len()).map(|k| self.spec(k)).collect();
        v["condition"] = serde_json::json!({ "All": all });
        v["study_spec"] = serde_json::Value::Null;
        v["study_specs"] = serde_json::json!(specs);
        v.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Alert {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Alert, D::Error> {
        use serde::de::Error;
        let mut v = serde_json::Value::deserialize(d)?;
        let all = v.get_mut("condition").and_then(|c| c.get_mut("All"));
        let Some(all) = all.map(serde_json::Value::take) else {
            return Alert::deserialize(v).map_err(D::Error::custom);
        };
        let all: Vec<Condition> = serde_json::from_value(all).map_err(D::Error::custom)?;
        // One left out would make it ring when it shouldn't.
        if all.is_empty() || all.len() > MAX_CONDITIONS {
            return Err(D::Error::custom("an alert has 1 to 4 conditions"));
        }
        let specs = v.get_mut("study_specs").map(serde_json::Value::take);
        let specs: Vec<Option<StudySpec>> = match specs {
            Some(s) => serde_json::from_value(s).map_err(D::Error::custom)?,
            None => Vec::new(),
        };
        if let Some(o) = v.as_object_mut() {
            o.remove("condition");
        }
        let mut a = Alert::deserialize(v).map_err(D::Error::custom)?;
        a.set_conditions(all.into_iter().zip(specs.into_iter().chain(std::iter::repeat(None))));
        Ok(a)
    }
}

impl Alert {
    /// Every condition, the first one first.
    pub fn conditions(&self) -> impl Iterator<Item = &Condition> {
        std::iter::once(&self.condition).chain(self.more.iter().map(|m| &m.condition))
    }

    /// Condition `k`; the first when there's no such one.
    pub fn part(&self, k: usize) -> &Condition {
        match k.checked_sub(1).and_then(|k| self.more.get(k)) {
            Some(m) => &m.condition,
            None => &self.condition,
        }
    }

    pub fn part_mut(&mut self, k: usize) -> Option<&mut Condition> {
        match k.checked_sub(1) {
            None => Some(&mut self.condition),
            Some(k) => self.more.get_mut(k).map(|m| &mut m.condition),
        }
    }

    /// The study condition `k` runs when it isn't on a chart.
    pub fn spec(&self, k: usize) -> Option<&StudySpec> {
        match k.checked_sub(1) {
            None => self.study_spec.as_ref(),
            Some(k) => self.more.get(k)?.study_spec.as_ref(),
        }
    }

    pub fn set_spec(&mut self, k: usize, spec: Option<StudySpec>) {
        match k.checked_sub(1) {
            None => self.study_spec = spec,
            Some(k) => {
                if let Some(m) = self.more.get_mut(k) {
                    m.study_spec = spec;
                }
            }
        }
    }

    /// Watches these instead of what it does now (nothing changes for none).
    pub fn set_conditions(&mut self, all: impl IntoIterator<Item = (Condition, Option<StudySpec>)>) {
        let mut all = all.into_iter();
        if let Some(first) = all.next() {
            (self.condition, self.study_spec) = first;
            let also = |(condition, study_spec)| Also { condition, study_spec };
            self.more = all.map(also).collect();
        }
    }

    /// How many conditions it has.
    pub fn parts(&self) -> usize {
        1 + self.more.len()
    }

    /// It rings only when several are true at once.
    pub fn several(&self) -> bool {
        !self.more.is_empty()
    }

    /// It goes by the price itself and nothing else.
    pub fn on_price(&self) -> bool {
        self.conditions().all(Condition::on_price)
    }

    /// A study's plot or a script's alert is among what it watches.
    pub fn on_study(&self) -> bool {
        self.conditions().any(Condition::on_study)
    }

    /// Everything it watches, in English on one line.
    pub fn summary(&self) -> String {
        let all: Vec<String> = self.conditions().map(Condition::summary).collect();
        all.join(BETWEEN)
    }

    /// Whether it asks for `symbol`'s extended hours (US stocks have them).
    pub fn extended(&self, symbol: &opentern_core::Symbol) -> bool {
        self.ext == Some(true) && opentern_core::calendar::has_extended_hours(symbol)
    }

    pub fn expired(&self, now: i64) -> bool {
        self.expires.is_some_and(|e| now >= e)
    }

    /// The symbols it watches: its own, or every one in its watchlist.
    pub fn symbol_ids(&self) -> Vec<&str> {
        match &self.list {
            Some(l) => l.symbols.iter().map(|s| s.id.as_str()).collect(),
            None => vec![self.symbol.as_str()],
        }
    }
}

/// What stands between the conditions of an alert that has several.
pub const BETWEEN: &str = " · ";

/// A bar that's over, as a condition sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Closed {
    pub time: i64,
    /// What it closed at, as it traded.
    pub price: f64,
    /// The condition's (value, level) on it, and on the bar before.
    pub seen: (f64, f64),
    pub before: Option<(f64, f64)>,
}

impl Condition {
    /// Its (value, level) at every close of `bars` from `from` up to (not
    /// with) `until`, oldest first. `traded`: the bars as they traded, where
    /// those the study saw differ; `plot`: the study's values on `bars`;
    /// `end`: when the bar stamped so is over (a line is read there).
    pub fn closed(
        &self,
        (from, until): (i64, i64),
        bars: &[Bar],
        traded: &[Bar],
        plot: Option<&[f64]>,
        end: impl Fn(i64) -> i64,
    ) -> Vec<Closed> {
        let see = |i: usize| -> (f64, f64) {
            let close = bars[i].close;
            let missing = (f64::NAN, f64::NAN);
            match self {
                Condition::Price { value, .. } => (close, *value),
                Condition::Line { .. } => (close, self.line_price(end(bars[i].time)).unwrap_or(f64::NAN)),
                Condition::Plot { value, .. } => {
                    let v = plot.and_then(|p| p.get(i)).copied().unwrap_or(f64::NAN);
                    (v, value.unwrap_or(close))
                }
                Condition::Move { bars: back, .. } => (i.checked_sub(*back as usize).filter(|_| *back > 0))
                    .and_then(|k| self.move_values(close, bars[k].close))
                    .unwrap_or(missing),
                Condition::Script { .. } => missing,
            }
        };
        let mut out = Vec::new();
        let mut i = bars.partition_point(|b| b.time < from);
        // The last of the bars before (several bricks can share a time: the
        // last one is where that candle left them).
        let mut before = i.checked_sub(1).map(see);
        while i < bars.len() && bars[i].time < until {
            let time = bars[i].time;
            i += bars[i..].partition_point(|b| b.time <= time);
            let seen = see(i - 1);
            let k = traded.partition_point(|b| b.time <= time);
            let price = traded[..k].last().map_or(bars[i - 1].close, |b| b.close);
            out.push(Closed {
                time,
                price,
                seen,
                before,
            });
            before = Some(seen);
        }
        out
    }
}

/// An alert's memory between prices (not saved: it starts fresh).
#[derive(Clone, Debug, Default)]
pub struct Watch {
    prev: Option<(f64, f64)>,
    bucket: i64,
    last_in_bucket: Option<(f64, f64)>,
    prev_close: Option<(f64, f64)>,
    fired_bucket: Option<i64>,
    /// "Once per bar close": the first bar that hasn't been judged. The one
    /// that was forming at the first look (what closed before is history).
    from: Option<i64>,
    last_fire: Option<i64>,
    /// With several conditions: each one's own memory.
    parts: Vec<Memory>,
    /// Whether they were all true at the last look, and what it saw.
    met: bool,
    last: Option<Saw>,
}

/// A look at several conditions: the same one again brings nothing new.
type Saw = (Vec<(u64, u64)>, i64, bool);

/// What one of several conditions sees.
#[derive(Clone, Debug)]
pub struct Sight {
    pub seen: Seen,
    /// The bars that closed since [`Watch::from`], oldest first.
    pub closes: Vec<Closed>,
}

#[derive(Clone, Debug)]
pub enum Seen {
    /// (value, level) now.
    Values(f64, f64),
    /// Everything its script raised: the alert's bar it came on, and what
    /// tells it from the others.
    Raised(Vec<(i64, (i64, String))>),
}

/// One of several conditions, between looks.
#[derive(Clone, Debug, Default)]
struct Memory {
    prev: Option<(f64, f64)>,
    /// The bar `prev` was seen in.
    bar: i64,
    /// What it closed at last, for a bar that has none before it.
    closed: Option<(f64, f64)>,
    /// The bars it crossed in, or its script raised an alert in: true for
    /// the rest of that bar.
    hits: std::collections::BTreeSet<i64>,
    seen: std::collections::HashSet<(i64, String)>,
}

impl Memory {
    /// On to a price of bar `bar`; whether that crossed.
    fn step(&mut self, op: Op, to: (f64, f64), bar: i64) -> bool {
        let crossed = op.event() && op.test(self.prev, to);
        if crossed {
            self.hits.insert(bar);
        }
        (self.prev, self.bar) = (Some(to), bar);
        crossed
    }

    /// Through the closes since its last price to the one now, each cross on
    /// the way in its own bar; the bars it crossed in.
    fn go(&mut self, op: Op, closes: &[Closed], to: (f64, f64), bar: i64) -> Vec<i64> {
        let mut crossed = Vec::new();
        for (seen, bar) in closes.iter().map(|c| (c.seen, c.time)).chain([(to, bar)]) {
            if (self.prev.is_none() || bar >= self.bar) && self.step(op, seen, bar) {
                crossed.push(bar);
            }
        }
        crossed
    }
}

/// A look at which an alert with several conditions rings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rings {
    pub bar: i64,
    /// What that bar closed at; `None`: it rings on the price now.
    pub price: Option<f64>,
}

impl Watch {
    /// Feeds the current (value, level) at time `now`, in bar `bucket`
    /// (the open time of the alert's interval bar). `closed`: that bar is
    /// over (its market has shut on it, or nothing traded since). Returns
    /// whether the alert fires. Turning a fired `Once` alert off is the
    /// caller's job.
    pub fn feed(&mut self, a: &Alert, value: f64, level: f64, now: i64, bucket: i64, closed: bool) -> bool {
        if a.freq == Freq::OncePerBarClose {
            return self
                .feed_closes(a, &[], (value, level), now, (bucket, closed))
                .is_some();
        }
        if !a.active || a.expired(now) {
            return false;
        }
        let Some(op) = a.condition.op() else {
            return false;
        };
        let cur = (value, level);
        let hit = op.test(self.prev, cur);
        let fire = match a.freq {
            Freq::Once => hit,
            Freq::OncePerBar => hit && self.fired_bucket != Some(bucket),
            Freq::EveryTime => hit && self.last_fire.is_none_or(|t| now - t >= 1000),
            Freq::OncePerBarClose => false,
        };
        self.looked(cur, bucket);
        if fire {
            self.fired_bucket = Some(bucket);
            self.last_fire = Some(now);
        }
        fire
    }

    fn looked(&mut self, cur: (f64, f64), bucket: i64) {
        self.prev = Some(cur);
        self.bucket = bucket;
        self.last_in_bucket = Some(cur);
    }

    /// "Once per bar close": the first bar not judged yet (none before the
    /// first look).
    pub fn from(&self) -> Option<i64> {
        self.from
    }

    /// The process stood still: the last look is no longer what its bar
    /// closed on.
    pub fn paused(&mut self) {
        self.last_in_bucket = None;
    }

    /// "Once per bar close": as [`Watch::feed`], with the bars that closed
    /// since [`Watch::from`] (`closes`, oldest first). A bar that isn't among
    /// them (the night's prices, where the bars have none) closed on the last
    /// look at it. Returns the bar it fires for: the newest one that met it.
    pub fn feed_closes(
        &mut self,
        a: &Alert,
        closes: &[Closed],
        cur: (f64, f64),
        now: i64,
        (bucket, closed): (i64, bool),
    ) -> Option<Closed> {
        if !a.active || a.expired(now) {
            return None;
        }
        let op = a.condition.op()?;
        let next = bucket + i64::from(closed);
        let mut hit = None;
        // (One that was over at the first look is history.)
        if let Some(from) = self.from {
            let mut due: Vec<Closed> = closes.iter().filter(|c| c.time >= from).copied().collect();
            let mut looked = |time: i64, seen: (f64, f64)| {
                if time >= from && !due.iter().any(|c| c.time == time) {
                    due.push(Closed {
                        time,
                        price: seen.0,
                        seen,
                        before: None,
                    });
                }
            };
            if bucket != self.bucket
                && let Some(last) = self.last_in_bucket
            {
                looked(self.bucket, last);
            }
            if closed {
                looked(bucket, cur);
            }
            due.sort_by_key(|c| c.time);
            for mut c in due {
                c.before = c.before.or(self.prev_close);
                if op.test(c.before, c.seen) {
                    hit = Some(c);
                }
                self.prev_close = Some(c.seen);
            }
        }
        self.from = Some(self.from.map_or(next, |f| f.max(next)));
        self.looked(cur, bucket);
        if hit.is_some() {
            self.last_fire = Some(now);
        }
        hit
    }
}

impl Watch {
    /// A price between two of one batch, for condition `k` of several, which
    /// goes by the price: only what it crosses counts, the others haven't
    /// caught up with it.
    pub fn glimpse(&mut self, a: &Alert, k: usize, sight: &Sight, bucket: i64) {
        let (Seen::Values(v, l), Some(op)) = (&sight.seen, a.part(k).op()) else {
            return;
        };
        // (The first look starts them all together.)
        if a.active
            && a.freq != Freq::OncePerBarClose
            && self.from.is_some()
            && let Some(m) = self.parts.get_mut(k)
            && !m.go(op, &sight.closes, (*v, *l), bucket).is_empty()
        {
            self.last = None;
        }
    }

    /// Several conditions, all to be true at once: what each sees now, on the
    /// bar `bucket`, and at the bars that closed since [`Watch::from`]. A
    /// cross or a script's alert stays true until its bar closes; the rest
    /// counts as it stands. "Once per bar close" judges the closes, any other
    /// trigger the closes and the look itself; the newest that met it rings.
    pub fn feed_all(&mut self, a: &Alert, sights: &[Sight], now: i64, (bucket, closed): (i64, bool)) -> Option<Rings> {
        if !a.active || a.expired(now) || sights.len() != a.parts() {
            return None;
        }
        let saw = |s: &Sight| match &s.seen {
            Seen::Values(v, l) => (v.to_bits(), l.to_bits()),
            Seen::Raised(all) => (all.len() as u64, all.last().map_or(0, |r| r.0 as u64)),
        };
        let look: Saw = (sights.iter().map(saw).collect(), bucket, closed);
        if self.last.as_ref() == Some(&look) {
            return None;
        }
        self.last = Some(look);
        let by_close = a.freq == Freq::OncePerBarClose;
        self.parts.resize_with(sights.len(), Memory::default);
        let from = self.from;
        // The bars to judge: those that closed, and (prices the bars don't
        // have) the one of the last look, on that look.
        let mut due: Vec<(i64, f64)> = Vec::new();
        if let Some(from) = from {
            due.extend(sights[0].closes.iter().map(|c| (c.time, c.price)));
            let left = bucket != self.bucket && self.last_in_bucket.is_some();
            for (gone, time) in [(left, self.bucket), (closed, bucket)] {
                if gone && time >= from && !due.iter().any(|d| d.0 == time) {
                    due.push((time, f64::NAN));
                }
            }
            due.retain(|d| d.0 >= from);
            due.sort_by_key(|d| d.0);
        }
        // Each condition at each of those bars, and now.
        let mut met = vec![true; due.len()];
        let mut met_now = true;
        // The bars something happened in since the last look.
        let mut news: Vec<i64> = Vec::new();
        for (k, (s, m)) in sights.iter().zip(&mut self.parts).enumerate() {
            match (&s.seen, a.part(k).op()) {
                (Seen::Values(v, l), Some(op)) => {
                    let last = m.prev.filter(|_| m.bar == self.bucket);
                    if !by_close {
                        news.extend(m.go(op, &s.closes, (*v, *l), bucket));
                    }
                    for (i, (time, price)) in due.iter_mut().enumerate() {
                        let time = *time;
                        let c = s.closes.iter().find(|c| c.time == time);
                        let seen = c.map(|c| c.seen).or(match time == bucket {
                            true => Some((*v, *l)),
                            false => last,
                        });
                        if let Some(x) = seen.filter(|_| price.is_nan() && a.part(k).on_price()) {
                            *price = x.0;
                        }
                        let before = c.and_then(|c| c.before).or(m.closed);
                        met[i] &= seen.is_some_and(|x| match op.event() {
                            true if by_close => op.test(before, x),
                            true => m.hits.contains(&time),
                            false => op.test(None, x),
                        });
                        m.closed = seen.or(m.closed);
                    }
                    met_now &= match op.event() {
                        true => m.hits.contains(&bucket),
                        false => op.test(None, (*v, *l)),
                    };
                    if by_close {
                        (m.prev, m.bar) = (Some((*v, *l)), bucket);
                    }
                }
                (Seen::Raised(all), _) => {
                    for (at, key) in all {
                        // (What it said before the first look is history.)
                        if m.seen.insert(key.clone()) && from.is_some_and(|f| *at >= f) {
                            m.hits.insert(*at);
                            news.push(*at);
                        }
                    }
                    for (i, (time, _)) in due.iter().enumerate() {
                        met[i] &= m.hits.contains(time);
                    }
                    met_now &= m.hits.contains(&bucket);
                }
                _ => (met_now, met) = (false, vec![false; due.len()]),
            }
        }
        // A cross is news once; with none among them it rings as often as its
        // trigger lets it, like a single "Greater than".
        let events = (a.conditions()).any(|c| c.op().is_none_or(Op::event));
        let again = |met: bool, bar: i64| !events || !met || news.contains(&bar);
        let mut rings = None;
        for (i, &(bar, price)) in due.iter().enumerate() {
            let fresh = match a.freq {
                Freq::OncePerBar => self.fired_bucket != Some(bar),
                // (The look at it has rung already, unless it says more.)
                Freq::EveryTime => events && again(self.met, bar),
                _ => true,
            };
            if met[i] && fresh {
                let price = Some(price).filter(|p| p.is_finite());
                rings = Some(Rings { bar, price });
            }
        }
        let late = a.freq == Freq::EveryTime && self.last_fire.is_some_and(|t| now - t < 1000);
        if !by_close {
            let fresh = match a.freq {
                Freq::OncePerBar => self.fired_bucket != Some(bucket),
                Freq::EveryTime => again(self.met, bucket),
                _ => true,
            };
            if met_now && fresh {
                rings = Some(Rings {
                    bar: bucket,
                    price: None,
                });
            }
            self.met = met_now;
        }
        rings = rings.filter(|_| !late);
        let next = bucket + i64::from(closed);
        let next = self.from.map_or(next, |f| f.max(next));
        self.from = Some(next);
        for m in &mut self.parts {
            m.hits.retain(|t| *t >= next.min(bucket));
        }
        self.looked((0.0, 0.0), bucket);
        if let Some(r) = rings {
            self.fired_bucket = Some(r.bar);
            self.last_fire = Some(now);
        }
        rings
    }
}

/// Fills `{{…}}` placeholders in an alert message.
pub fn fill_message(msg: &str, ticker: &str, exchange: &str, interval: &str, close: f64, time: &str) -> String {
    msg.replace("{{ticker}}", ticker)
        .replace("{{exchange}}", exchange)
        .replace("{{interval}}", interval)
        .replace("{{close}}", &trim(close))
        .replace("{{time}}", time)
        .replace("{{timenow}}", time)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn price_alert(op: Op, freq: Freq, value: f64) -> Alert {
        Alert {
            condition: Condition::Price { op, value },
            freq,
            ..Alert::default()
        }
    }

    #[test]
    fn crossings_need_a_previous_value() {
        assert!(!Op::Crossing.test(None, (11.0, 10.0)));
        assert!(Op::CrossingUp.test(Some((9.0, 10.0)), (11.0, 10.0)));
        assert!(!Op::CrossingDown.test(Some((9.0, 10.0)), (11.0, 10.0)));
        assert!(Op::Crossing.test(Some((11.0, 10.0)), (9.0, 10.0)));
        // Touching the level and leaving on the same side isn't a cross.
        assert!(!Op::Crossing.test(Some((10.0, 10.0)), (10.0, 10.0)));
        assert!(Op::GreaterThan.test(None, (11.0, 10.0)));
        assert!(!Op::LessThan.test(None, (f64::NAN, 10.0)));
    }

    #[test]
    fn once_per_bar_fires_once_in_each_bar() {
        let a = price_alert(Op::GreaterThan, Freq::OncePerBar, 10.0);
        let mut w = Watch::default();
        let fires: Vec<bool> = [(11.0, 0, 0), (12.0, 1, 0), (13.0, 2, 60), (9.0, 3, 120), (14.0, 4, 120)]
            .iter()
            .map(|&(v, t, b)| w.feed(&a, v, 10.0, t, b, false))
            .collect();
        assert_eq!(fires, vec![true, false, true, false, true]);
    }

    #[test]
    fn bar_close_uses_the_closing_values() {
        let a = price_alert(Op::CrossingUp, Freq::OncePerBarClose, 10.0);
        let mut w = Watch::default();
        // Bar 0 closes at 9, bar 1 pokes above 10 but closes at 9.5, bar 2
        // closes at 11: only bar 2's close crosses.
        let ticks = [(9.0, 0), (10.5, 60), (9.5, 60), (10.2, 120), (11.0, 120), (11.0, 180)];
        let fires: Vec<bool> = ticks
            .iter()
            .enumerate()
            .map(|(i, &(v, b))| w.feed(&a, v, 10.0, i as i64, b, false))
            .collect();
        assert_eq!(fires, vec![false, false, false, false, false, true]);
    }

    /// Friday's close is news on Friday, not when Monday's bar comes, and
    /// only once (issue #171).
    #[test]
    fn a_bar_its_market_closed_on_fires_then() {
        let a = price_alert(Op::CrossingUp, Freq::OncePerBarClose, 10.0);
        let mut w = Watch::default();
        // (price, bar, over): Friday (60) closes at 11, and at 11.2 after
        // the auction; Monday (120) dips under and is back up at its close.
        let looks = [
            (9.0, 0, false, false),
            (11.0, 60, false, false),
            (11.0, 60, true, true),
            (11.2, 60, true, false),
            (9.5, 120, false, false),
            (12.0, 120, false, false),
            (12.0, 120, true, false),
            (9.0, 180, true, false),
            (11.0, 240, false, false),
            (11.0, 300, false, true),
        ];
        for (i, (v, bar, over, fires)) in looks.into_iter().enumerate() {
            assert_eq!(w.feed(&a, v, 10.0, i as i64, bar, over), fires, "look {i}");
        }
        // Over before the first look: history, whatever it says.
        let above = price_alert(Op::GreaterThan, Freq::OncePerBarClose, 10.0);
        let mut w = Watch::default();
        assert!(!w.feed(&above, 11.0, 10.0, 0, 60, true));
        assert!(!w.feed(&above, 11.0, 10.0, 1, 60, true));
        assert!(!w.feed(&above, 11.0, 10.0, 2, 120, false));
        assert!(w.feed(&above, 11.0, 10.0, 3, 120, true));
    }

    fn bars(closes: &[(i64, f64)]) -> Vec<Bar> {
        closes
            .iter()
            .map(|&(time, c)| Bar {
                time,
                open: c,
                high: c,
                low: c,
                close: c,
                quote_volume: None,
                volume: 1.0,
            })
            .collect()
    }

    /// The bars say what a candle closed at, not the last look, which can be
    /// from its middle; after a gap each is judged and the newest that met it
    /// rings, once.
    #[test]
    fn closes_come_from_the_bars() {
        let a = price_alert(Op::GreaterThan, Freq::OncePerBarClose, 10.0);
        let mut w = Watch::default();
        let look = |w: &mut Watch, b: &[Bar], closed: bool| {
            let last = b.last().unwrap();
            let until = last.time + i64::from(closed);
            let closes = w
                .from()
                .map_or(Vec::new(), |f| a.condition.closed((f, until), b, b, None, |t| t));
            let hit = w.feed_closes(&a, &closes, (last.close, 10.0), 0, (last.time, closed));
            hit.map(|c| (c.time, c.price))
        };
        assert_eq!(look(&mut w, &bars(&[(0, 12.0), (60, 12.0)]), false), None, "history");
        // Last heard at 12, it closed at 9.
        assert_eq!(look(&mut w, &bars(&[(0, 12.0), (60, 9.0), (120, 13.0)]), false), None);
        // Last heard at 13. The gap: 120 closed at 14, 180 at 11, 240 at 8.
        let after = bars(&[(60, 9.0), (120, 14.0), (180, 11.0), (240, 8.0), (300, 15.0)]);
        assert_eq!(look(&mut w, &after, false), Some((180, 11.0)));
        assert_eq!(look(&mut w, &after, false), None, "once");
        assert_eq!(look(&mut w, &after, true), Some((300, 15.0)));
        assert_eq!(look(&mut w, &after, true), None);
        // A last look from before a pause is no close.
        let mut w = Watch::default();
        assert!(!w.feed(&a, 12.0, 10.0, 0, 60, false));
        w.paused();
        assert!(!w.feed(&a, 9.0, 10.0, 0, 120, false));
    }

    /// What each kind reads off a bar that's over.
    #[test]
    fn every_kind_reads_its_bar() {
        let b = bars(&[(0, 10.0), (60, 11.0), (120, 12.0), (180, 13.0)]);
        let seen = |c: &Condition, plot: Option<&[f64]>| {
            let v = c.closed((60, 180), &b, &b, plot, |t| t + 60);
            assert_eq!(
                v.iter().map(|c| (c.time, c.price)).collect::<Vec<_>>(),
                [(60, 11.0), (120, 12.0)]
            );
            assert_eq!(v[1].before, Some(v[0].seen));
            (v[0].before, v[1].seen)
        };
        let op = Op::Crossing;
        let level = Condition::Price { op, value: 11.5 };
        assert_eq!(seen(&level, None), (Some((10.0, 11.5)), (12.0, 11.5)));
        // Its price where the bar ends.
        let line = Condition::Line {
            op,
            t1: 0,
            p1: 0.0,
            t2: 180,
            p2: 180.0,
            extend: false,
            drawing: None,
        };
        assert_eq!(seen(&line, None), (Some((10.0, 60.0)), (12.0, 180.0)));
        let plot = |value| Condition::Plot {
            uid: 1,
            study: "S".into(),
            plot: 0,
            title: "S".into(),
            op,
            value,
        };
        let values = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(seen(&plot(Some(2.5)), Some(&values)).1, (3.0, 2.5));
        assert_eq!(seen(&plot(None), Some(&values)).1, (3.0, 12.0));
        let (dir, pct) = (Dir::Up, 5.0);
        let up = Condition::Move { dir, pct, bars: 1 };
        let (before, (v, l)) = seen(&up, None);
        assert!(before.unwrap().0.is_nan(), "no bar before the first");
        assert!((v - (12.0 / 11.0 - 1.0) * 100.0).abs() < 1e-9 && l == 5.0);
        // Bricks that share a time count as one candle: the last of them.
        let bricks = bars(&[(0, 10.0), (60, 11.0), (60, 12.0), (120, 13.0)]);
        let v = plot(None).closed((60, 120), &bricks, &b, Some(&values), |t| t);
        assert_eq!(
            (v.len(), v[0].seen, v[0].before, v[0].price),
            (1, (3.0, 12.0), Some((1.0, 10.0)), 11.0)
        );
    }

    #[test]
    fn every_time_is_throttled_and_expiry_and_pause_stop_it() {
        let mut a = price_alert(Op::GreaterThan, Freq::EveryTime, 10.0);
        let mut w = Watch::default();
        assert!(w.feed(&a, 11.0, 10.0, 0, 0, false));
        assert!(!w.feed(&a, 11.0, 10.0, 500, 0, false));
        assert!(w.feed(&a, 11.0, 10.0, 1500, 0, false));
        a.expires = Some(2000);
        assert!(!w.feed(&a, 11.0, 10.0, 3000, 0, false));
        a.expires = None;
        a.active = false;
        assert!(!w.feed(&a, 11.0, 10.0, 5000, 0, false));
    }

    #[test]
    fn line_prices_and_messages() {
        let c = Condition::Line {
            op: Op::Crossing,
            t1: 0,
            p1: 10.0,
            t2: 100,
            p2: 20.0,
            extend: false,
            drawing: None,
        };
        assert_eq!(c.line_price(50), Some(15.0));
        assert_eq!(c.line_price(150), None);
        let ext = Condition::Line {
            op: Op::Crossing,
            t1: 0,
            p1: 10.0,
            t2: 100,
            p2: 20.0,
            extend: true,
            drawing: None,
        };
        assert_eq!(ext.line_price(200), Some(30.0));
        assert_eq!(
            fill_message("{{ticker}} at {{close}}", "BTCUSDT", "BINANCE", "1h", 64210.5, "t"),
            "BTCUSDT at 64210.5"
        );
        assert_eq!(
            Condition::Price {
                op: Op::CrossingUp,
                value: 100.0
            }
            .summary(),
            "Price crossing up 100"
        );
    }

    #[test]
    fn moves_compare_with_the_close_bars_back() {
        let up = Condition::Move {
            dir: Dir::Up,
            pct: 5.0,
            bars: 2,
        };
        // 100 two bars back, 106 now: up 6%.
        let (v, l) = up.move_from(&[90.0, 100.0, 103.0, 106.0]).unwrap();
        assert!((v - 6.0).abs() < 1e-9 && l == 5.0);
        assert!(up.op().unwrap().test(None, (v, l)));
        // Too little history, or no bars back: nothing to compare.
        assert_eq!(up.move_from(&[100.0, 106.0]), None);
        let down = Condition::Move {
            dir: Dir::Down,
            pct: 5.0,
            bars: 1,
        };
        let (v, l) = down.move_from(&[100.0, 94.0]).unwrap();
        assert!(down.op().unwrap().test(None, (v, l)), "down 6% is a 5% fall");
        let (v, l) = down.move_from(&[100.0, 106.0]).unwrap();
        assert!(!down.op().unwrap().test(None, (v, l)), "a rise isn't a fall");
        let either = Condition::Move {
            dir: Dir::Either,
            pct: 5.0,
            bars: 1,
        };
        for to in [94.0, 106.0] {
            let (v, l) = either.move_from(&[100.0, to]).unwrap();
            assert!(either.op().unwrap().test(None, (v, l)), "{to}");
        }
        assert_eq!(either.summary(), "Moving up or down 5% in 1 bar");
        // Fed through a Watch like any alert: once per bar.
        let a = Alert {
            condition: up.clone(),
            freq: Freq::OncePerBar,
            ..Alert::default()
        };
        let mut w = Watch::default();
        assert!(w.feed(&a, 6.0, 5.0, 0, 0, false));
        assert!(!w.feed(&a, 7.0, 5.0, 1, 0, false));
        assert!(w.feed(&a, 6.5, 5.0, 2, 60, false));
    }

    #[test]
    fn old_alerts_load_without_a_list() {
        let json = r#"{"id":3,"symbol":"BINANCE:BTCUSDT","condition":{"Price":{"op":"Crossing","value":1.0}}}"#;
        let a: Alert = serde_json::from_str(json).unwrap();
        assert_eq!(a.list, None);
        assert_eq!(a.symbol_ids(), ["BINANCE:BTCUSDT"]);
    }

    // ------------------------------------------------ several conditions

    fn price(op: Op, value: f64) -> Condition {
        Condition::Price { op, value }
    }

    fn all(freq: Freq, conditions: Vec<Condition>) -> Alert {
        let mut a = Alert {
            freq,
            ..Alert::default()
        };
        a.set_conditions(conditions.into_iter().map(|c| (c, None)));
        a
    }

    /// Looks at `bars` (the last one forming, unless `closed`), each condition
    /// on its own value there: its price, and `raised` for scripts.
    fn look(w: &mut Watch, a: &Alert, b: &[Bar], raised: &[i64], closed: bool, now: i64) -> Option<(i64, Option<f64>)> {
        let last = *b.last().unwrap();
        let until = last.time + i64::from(closed);
        let from = w.from();
        let sight = |c: &Condition| Sight {
            seen: match c {
                Condition::Script { .. } => Seen::Raised(raised.iter().map(|t| (*t, (*t, "x".to_string()))).collect()),
                _ => {
                    let l = c.closed((last.time, last.time + 1), b, b, None, |t| t)[0].seen;
                    Seen::Values(l.0, l.1)
                }
            },
            closes: from.map_or(Vec::new(), |f| c.closed((f, until), b, b, None, |t| t)),
        };
        let sights: Vec<Sight> = a.conditions().map(sight).collect();
        w.feed_all(a, &sights, now, (last.time, closed))
            .map(|r| (r.bar, r.price))
    }

    /// A cross stays true until its candle closes, waiting for the rest; the
    /// next candle needs one of its own.
    #[test]
    fn a_cross_waits_for_the_others_until_its_candle_closes() {
        let a = all(
            Freq::OncePerBar,
            vec![price(Op::CrossingUp, 100.0), price(Op::GreaterThan, 105.0)],
        );
        let mut w = Watch::default();
        let at = |w: &mut Watch, b: &[(i64, f64)], now| look(w, &a, &bars(b), &[], false, now);
        assert_eq!(at(&mut w, &[(0, 90.0), (60, 99.0)], 0), None);
        assert_eq!(at(&mut w, &[(0, 90.0), (60, 101.0)], 1), None, "crossed, not above 105");
        assert_eq!(at(&mut w, &[(0, 90.0), (60, 104.0)], 2), None);
        assert_eq!(at(&mut w, &[(0, 90.0), (60, 106.0)], 3), Some((60, None)), "it waited");
        assert_eq!(at(&mut w, &[(0, 90.0), (60, 107.0)], 4), None, "once per bar");
        assert_eq!(at(&mut w, &[(60, 107.0), (120, 108.0)], 5), None, "its candle is over");
        // Crossed in one candle, above 105 only in the next.
        assert_eq!(at(&mut w, &[(60, 107.0), (120, 99.0)], 6), None);
        assert_eq!(at(&mut w, &[(60, 107.0), (120, 102.0)], 7), None);
        assert_eq!(at(&mut w, &[(120, 102.0), (180, 106.0)], 8), None);
        // Its last price, only seen once the next candle is there.
        assert_eq!(at(&mut w, &[(120, 102.0), (180, 99.0)], 9), None);
        assert_eq!(
            at(&mut w, &[(180, 109.0), (240, 99.5)], 10),
            Some((180, Some(109.0))),
            "it closed on it"
        );
    }

    #[test]
    fn bar_close_judges_all_on_the_close() {
        let a = all(
            Freq::OncePerBarClose,
            vec![price(Op::CrossingUp, 100.0), price(Op::GreaterThan, 105.0)],
        );
        let mut w = Watch::default();
        let mut at = |b: &[(i64, f64)], closed| look(&mut w, &a, &bars(b), &[], closed, 0);
        assert_eq!(at(&[(0, 90.0), (60, 110.0)], false), None);
        assert_eq!(at(&[(0, 90.0), (60, 99.0)], false), None, "back under");
        assert_eq!(
            at(&[(0, 90.0), (60, 99.0), (120, 110.0)], false),
            None,
            "it closed at 99"
        );
        // Closed over both, from under 100 at the close before.
        assert_eq!(
            at(&[(60, 99.0), (120, 111.0), (180, 90.0)], false),
            Some((120, Some(111.0)))
        );
        // The market shuts on it; then only once.
        assert_eq!(at(&[(120, 111.0), (180, 99.0)], true), None);
        assert_eq!(at(&[(180, 99.0), (240, 120.0)], false), None);
        assert_eq!(at(&[(180, 99.0), (240, 120.0)], true), Some((240, Some(120.0))));
        assert_eq!(at(&[(180, 99.0), (240, 121.0)], true), None);
        // A gap: two candles met it (420, 540); the newest rings.
        let after = [
            (300, 90.0),
            (360, 90.0),
            (420, 106.0),
            (480, 90.0),
            (540, 107.0),
            (600, 90.0),
        ];
        assert_eq!(at(&after, false), Some((540, Some(107.0))));
        assert_eq!(at(&after, false), None);
        // Over at the first look: history.
        let mut w = Watch::default();
        assert_eq!(look(&mut w, &a, &bars(&[(0, 90.0), (60, 110.0)]), &[], true, 0), None);
    }

    /// Every kind with every other, on a candle where both are true, and not
    /// on one where either isn't.
    #[test]
    fn every_kind_goes_with_every_other() {
        let line = Condition::Line {
            op: Op::CrossingUp,
            t1: 0,
            p1: 100.0,
            t2: 1,
            p2: 100.0,
            extend: true,
            drawing: None,
        };
        let script = Condition::Script {
            uid: 1,
            study: "S".into(),
            title: None,
        };
        let up = Condition::Move {
            dir: Dir::Up,
            pct: 5.0,
            bars: 1,
        };
        let kinds = [price(Op::GreaterThan, 100.0), line, script, up];
        for (i, x) in kinds.iter().enumerate() {
            for (j, y) in kinds.iter().enumerate() {
                for freq in Freq::ALL {
                    let a = all(freq, vec![x.clone(), y.clone()]);
                    let mut w = Watch::default();
                    let mut n = 0;
                    let mut at = |b: &[(i64, f64)], raised: &[i64]| {
                        n += 5000;
                        look(&mut w, &a, &bars(b), raised, false, n)
                    };
                    // The script said something before: history.
                    assert_eq!(at(&[(0, 90.0), (60, 90.0)], &[60]), None, "{i} {j} {freq:?}");
                    let hit = at(&[(0, 90.0), (60, 90.0), (120, 101.0)], &[60, 120]);
                    let live = freq != Freq::OncePerBarClose;
                    assert_eq!(hit.is_some(), live, "{i} {j} {freq:?}");
                    let closed = at(&[(60, 90.0), (120, 101.0), (180, 90.0)], &[60, 120]);
                    assert_eq!(
                        closed.is_some(),
                        !live || freq == Freq::Once,
                        "{i} {j} {freq:?} {closed:?}"
                    );
                    // Only the script's: no.
                    if i != 2 || j != 2 {
                        assert_eq!(at(&[(120, 101.0), (180, 90.0)], &[60, 120, 180]), None);
                        assert_eq!(at(&[(180, 90.0), (240, 89.0)], &[60, 120, 180]), None);
                    }
                }
            }
        }
    }

    /// "Every time": as often as it holds without a cross, else once for
    /// each time it comes true or crosses again.
    #[test]
    fn every_time_rings_once_for_a_cross() {
        let times = |conditions: Vec<Condition>, prices: &[f64]| -> Vec<bool> {
            let a = all(Freq::EveryTime, conditions);
            let mut w = Watch::default();
            let at = |(i, p): (usize, &f64)| {
                look(&mut w, &a, &bars(&[(0, 90.0), (60, *p)]), &[], false, i as i64 * 1000).is_some()
            };
            prices.iter().enumerate().map(at).collect()
        };
        let above = vec![price(Op::GreaterThan, 100.0), price(Op::LessThan, 110.0)];
        assert_eq!(times(above, &[101.0, 102.0, 111.0, 103.0]), [true, true, false, true]);
        let cross = vec![price(Op::CrossingUp, 100.0), price(Op::LessThan, 110.0)];
        assert_eq!(
            times(cross, &[99.0, 101.0, 102.0, 111.0, 105.0, 99.0, 101.0]),
            [false, true, false, false, true, false, true]
        );
        // The same look again is no news.
        let same = vec![price(Op::GreaterThan, 100.0), price(Op::LessThan, 110.0)];
        assert_eq!(times(same, &[101.0, 101.0, 102.0]), [true, false, true]);
    }

    /// A price between two looks counts for its cross only.
    #[test]
    fn a_glimpse_keeps_a_cross() {
        let a = all(
            Freq::Once,
            vec![price(Op::CrossingUp, 100.0), price(Op::GreaterThan, 80.0)],
        );
        let see = |p: f64| Sight {
            seen: Seen::Values(p, 100.0),
            closes: Vec::new(),
        };
        let mut w = Watch::default();
        let b = |p| bars(&[(0, 90.0), (60, p)]);
        assert_eq!(look(&mut w, &a, &b(90.0), &[], false, 0), None);
        w.glimpse(&a, 0, &see(101.0), 60);
        w.glimpse(&a, 0, &see(90.0), 60);
        assert_eq!(look(&mut w, &a, &b(90.0), &[], false, 1), Some((60, None)));
    }

    /// Several conditions are saved so that an Opentern from before them
    /// can't take the alert for one on the first alone; one is as before.
    #[test]
    fn several_conditions_are_saved_apart() {
        let mut a = all(Freq::Once, vec![price(Op::Crossing, 5.0)]);
        a.study_spec = Some(StudySpec {
            id: "rsi".into(),
            inputs: serde_json::json!({"length": 7}),
            until: None,
        });
        let json = serde_json::to_value(&a).unwrap();
        assert_eq!(json["condition"]["Price"]["value"], 5.0);
        assert!(json.get("study_specs").is_none() && json.get("more").is_none());
        let back = |v: serde_json::Value| serde_json::from_str::<Alert>(&v.to_string());
        assert_eq!(back(json).unwrap(), a);
        let above = price(Op::GreaterThan, 4.0);
        a.more.push(Also {
            condition: above.clone(),
            study_spec: None,
        });
        a.more.push(Also {
            condition: above,
            study_spec: a.study_spec.clone(),
        });
        let json = serde_json::to_value(&a).unwrap();
        // What an older one reads there.
        assert!(serde_json::from_value::<Condition>(json["condition"].clone()).is_err());
        assert_eq!(back(json.clone()).unwrap(), a);
        assert_eq!(
            a.summary(),
            "Price crossing 5 · Price greater than 4 · Price greater than 4"
        );
        // One it can't read, or too many: not an alert on the others.
        let mut odd = json.clone();
        odd["condition"]["All"][1] = serde_json::json!({"Moon": 1});
        assert!(back(odd).is_err());
        let mut many = json;
        let one = many["condition"]["All"][0].clone();
        many["condition"]["All"] = serde_json::json!(vec![one; 5]);
        assert!(back(many).is_err());
    }
}
