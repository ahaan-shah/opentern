//! The candle under way at a replay's moment, built from shorter ones as far
//! as it had come: another chart's of the same symbol, else fetched. Where
//! there are none it's left out, never shown finished.

use super::Chart;
use opentern_core::calendar::Market;
use opentern_core::{Bar, Timeframe, Unit, bartime};
use opentern_data::resample;
use std::time::{Duration, Instant};

const DAY: i64 = 86_400_000;
/// The intervals it's built from, longest first.
const FROM: [&str; 10] = ["1D", "1h", "30m", "15m", "5m", "1m", "30s", "15s", "5s", "1s"];
/// The most shorter bars one candle is built from.
const MOST: i64 = 12_000;
/// Bars loaded past the moment, for the steps to come, and how many are
/// left when the next ones are asked for.
const AHEAD: i64 = 1_000;
const LEFT: i64 = 300;
/// An answer that takes longer isn't coming; what failed is tried again
/// after as long.
const PATIENCE: Duration = Duration::from_secs(60);

/// A stretch of shorter bars that was fetched.
struct Part {
    tf: Timeframe,
    from: i64,
    to: i64,
    bars: Vec<Bar>,
}

#[derive(Default)]
pub struct Parts {
    have: Vec<Part>,
    /// On its way: its number, and what it is.
    asked: Option<(u64, Want, Instant)>,
    /// Intervals without bars for a candle from then (or an earlier one).
    /// Dated: the source couldn't be reached, not that it has none.
    none: Vec<(Timeframe, i64, Option<Instant>)>,
    /// The moment the half was last worked out for, and when.
    built: Option<(i64, Instant)>,
}

/// Shorter bars to fetch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Want {
    pub tf: Timeframe,
    pub from: i64,
    pub to: i64,
}

/// Some bars of a symbol, and the time they're known up to.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub symbol: &'a str,
    pub tf: Timeframe,
    pub ext: bool,
    pub bars: &'a [Bar],
    pub to: i64,
}

impl Parts {
    /// Other bars came: the half is worked out again.
    pub(super) fn changed(&mut self) {
        self.built = None;
    }

    /// Whether the half has to be worked out for `now` (now and then again
    /// at the same moment: another chart may have come in).
    pub(super) fn due(&self, now: i64) -> bool {
        self.built
            .is_none_or(|(t, at)| t != now || at.elapsed() > Duration::from_millis(500))
    }

    pub(super) fn worked_out(&mut self, now: i64) {
        self.built = Some((now, Instant::now()));
    }

    pub(super) fn waits_for(&self, seq: u64) -> bool {
        self.asked.is_some_and(|(s, ..)| s == seq)
    }

    pub(super) fn ask(&mut self, seq: u64, want: Want) {
        self.asked = Some((seq, want, Instant::now()));
    }

    pub(super) fn came(&mut self, result: Result<Vec<Bar>, String>) {
        let Some((_, w, _)) = self.asked.take() else { return };
        self.built = None;
        match result {
            // One that starts inside the candle would miss its open.
            Ok(bars) if bars.first().is_some_and(|b| b.time <= w.from) => {
                self.have.insert(
                    0,
                    Part {
                        tf: w.tf,
                        from: w.from,
                        to: w.to,
                        bars,
                    },
                );
                self.have.truncate(4);
            }
            Ok(_) => self.none.push((w.tf, w.from, None)),
            Err(_) => self.none.push((w.tf, w.from, Some(Instant::now()))),
        }
    }

    /// Gives up on an answer that takes too long.
    fn late(&self) -> bool {
        self.asked.is_none_or(|(.., at)| at.elapsed() > PATIENCE)
    }

    fn has_none(&self, tf: Timeframe, open: i64) -> bool {
        self.none.iter().any(|(t, from, at)| {
            *t == tf
                && match at {
                    None => open <= *from,
                    Some(at) => at.elapsed() < PATIENCE,
                }
        })
    }
}

/// Whether bars of `tf` can be added up from `part`'s.
fn fits(tf: Timeframe, part: Timeframe) -> bool {
    let ms = |t: Timeframe| t.millis().unwrap_or(30 * DAY);
    if part == tf || ms(part) >= ms(tf) {
        return false;
    }
    match (tf.is_intraday(), part.is_intraday()) {
        (true, true) => ms(tf) % ms(part) == 0,
        (true, false) => false,
        (false, true) => DAY % ms(part) == 0,
        (false, false) => resample::choose_base(tf, &[part]) == Some(part),
    }
}

impl Chart {
    /// When this symbol's `tf` bar stamped `t` opens.
    fn opens_at(&self, tf: Timeframe, t: i64) -> i64 {
        if !tf.is_intraday() && opentern_data::hub::london_days(&self.symbol) {
            let london = jiff::tz::TimeZone::get("Europe/London").unwrap_or(jiff::tz::TimeZone::UTC);
            return bartime::midnight(t.div_euclid(DAY), &london);
        }
        bartime::bar_opens(tf, t, &self.sym_tz, Market::of(&self.symbol))
    }

    /// This chart's bars and the shorter ones it fetched, to build another
    /// chart's candle (or its own) from.
    pub(super) fn replay_sources(&self) -> Vec<Source<'_>> {
        let ext = self.shows_ext();
        let mine = Source {
            symbol: &self.symbol.id,
            tf: self.tf,
            ext,
            bars: self.history(),
            to: i64::MAX,
        };
        let parts = self.replay.iter().flat_map(|r| &r.parts.have).map(|p| Source {
            symbol: &self.symbol.id,
            tf: p.tf,
            ext: self.can_ext() && self.ext,
            bars: &p.bars,
            to: p.to,
        });
        std::iter::once(mine).chain(parts).collect()
    }

    /// The candle under way at `now`, as far as it had come, and the shorter
    /// bars to fetch for it.
    pub(super) fn replay_half_at(&self, now: i64, sources: &[Source<'_>]) -> (Option<Bar>, Option<Want>) {
        let Some(r) = &self.replay else { return (None, None) };
        let cut = r.full.partition_point(|b| b.time < now);
        let cut = (cut.saturating_sub(4)..cut)
            .find(|&i| self.over_at(&r.full, i) > now)
            .unwrap_or(cut);
        let Some(bar) = r.full.get(cut) else {
            return (None, None);
        };
        let open = self.opens_at(self.tf, bar.time);
        if open >= now {
            return (None, None);
        }
        let ms = |t: Timeframe| t.millis().unwrap_or(30 * DAY);
        let whole = |t: Timeframe| t.is_intraday() && (now - open) % ms(t) == 0;
        let ext = self.shows_ext();
        // As far as each goes; the longest of those that go right up to now.
        let mut best: Option<(bool, i64, i64, Bar, &Source<'_>)> = None;
        let mut quiet = false;
        for s in sources {
            let same = s.symbol == self.symbol.id && (s.ext == ext || (!s.tf.is_intraday() && !ext));
            if !same || !fits(self.tf, s.tf) || s.to < now {
                continue;
            }
            let ends = |b: &Bar| crate::strategy::bar_end(&self.symbol, s.tf, b.time, ext);
            // (Days are stamped at midnight and open the evening before, or
            // in the morning.)
            let early = if s.tf.is_intraday() { open } else { open - DAY };
            let mut a = s.bars.partition_point(|b| b.time < early);
            while s.bars.get(a).is_some_and(|b| self.opens_at(s.tf, b.time) < open) {
                a += 1;
            }
            let straddles = a > 0 && ends(&s.bars[a - 1]) > open;
            let reaches = a > 0 || s.bars.first().is_some_and(|b| self.opens_at(s.tf, b.time) == open);
            if straddles || !reaches {
                continue;
            }
            let mut z = s.bars.partition_point(|b| b.time < now).max(a);
            while z > a && ends(&s.bars[z - 1]) > now {
                z -= 1;
            }
            let Some(sum) = s.bars[a..z].iter().copied().reduce(|x, y| resample::merge(&x, &y)) else {
                // Nothing traded yet, or nothing over yet.
                quiet |= whole(s.tf);
                continue;
            };
            let reach = ends(&s.bars[z - 1]);
            let it = (whole(s.tf) || reach >= now, reach, ms(s.tf));
            if best.as_ref().is_none_or(|b| it > (b.0, b.1, b.2)) {
                let bar = Bar { time: bar.time, ..sum };
                best = Some((it.0, it.1, it.2, bar, s));
            }
        }
        let half = best.as_ref().map(|b| b.3);
        if !r.parts.late() || (best.is_none() && quiet) {
            return (half, None);
        }
        let wall = jiff::Timestamp::now().as_millisecond();
        let want = |tf: Timeframe| Want {
            tf,
            from: open,
            to: (now + AHEAD * ms(tf)).min(wall.max(now)),
        };
        if let Some((true, .., s)) = &best {
            // The next ones, before these run out.
            let few = s.to != i64::MAX && s.to - now < LEFT * ms(s.tf) && s.to < wall - ms(s.tf);
            return (half, few.then(|| want(s.tf)).filter(|w| w.to > s.to));
        }
        let asks = |tf: Timeframe| {
            let had = r.parts.have.iter().any(|p| p.tf == tf && p.from <= open && now <= p.to);
            fits(self.tf, tf) && !had && !r.parts.has_none(tf, open) && ms(self.tf) / ms(tf) <= MOST
        };
        let all: Vec<Timeframe> = FROM.iter().filter_map(|s| Timeframe::parse(s)).collect();
        // One the coming steps end on too.
        let in_step = |tf: Timeframe| match r.grain.is_intraday() {
            true => whole(tf) && ms(r.grain) % ms(tf) == 0,
            false => whole(tf) || tf.unit == Unit::Day,
        };
        let next = all.iter().copied().find(|tf| in_step(*tf) && asks(*tf));
        // Else the shortest there is: it comes closest.
        let next = next.or_else(|| {
            all.iter()
                .rev()
                .copied()
                .find(|tf| asks(*tf))
                .filter(|_| best.is_none())
        });
        (half, next.map(want))
    }
}
