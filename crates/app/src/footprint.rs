//! Keeps footprints coming for the charts drawn with them and the scripts
//! that read them (`request.footprint`): a worker
//! (`opentern_data::footprint`) per chart and row size, asked only for the
//! bars from the left of the screen on, and gone with the chart or script.

use crate::app::{App, stream_frame};
use crate::chart::style::SeriesKind;
use crate::i18n::nt;
use opentern_core::bartime::bar_closes;
use opentern_core::calendar::Market;
use opentern_core::{Bar, Symbol, Timeframe};
use opentern_data::footprint::{self, Ask, Footprints, Shot, State};
use opentern_pine::{NoPrints, PineStudy, PrintKey};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const MIN: i64 = 60_000;
const DAY: i64 = 86_400_000;
/// While older bars come in, a script runs over them at most this often.
const RERUN: Duration = Duration::from_millis(800);

/// What a worker is for: a chart (by its key), its own bars or a script's.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Use {
    Chart,
    Script(PrintKey),
}

struct Work {
    feed: Footprints,
    /// What the chart or the scripts last got.
    given: Option<Arc<Shot>>,
    at: Instant,
    used: Instant,
}

#[derive(Default)]
pub struct Prints {
    works: HashMap<(u64, Use), Work>,
    /// Scripts' answers (`opentern_pine::Env::prints`), for every chart.
    pub store: opentern_pine::Prints,
}

/// Whether footprints are made for this interval.
fn covers(tf: Timeframe) -> bool {
    tf.millis().is_some_and(|ms| (MIN..=DAY).contains(&ms))
}

impl App {
    /// The bars from index `left` on, each with its end.
    fn bars_from(&self, left: usize, to: usize) -> Vec<(Bar, i64)> {
        let c = &self.chart;
        let market = Market::of(&c.symbol);
        let bars = c.bars.get(left..to.min(c.bars.len())).unwrap_or(&[]);
        let half = c.replay_half().map(|b| b.time);
        bars.iter()
            .filter(|b| Some(b.time) != half)
            .map(|b| (*b, bar_closes(c.tf, b.time, &c.sym_tz, market, c.shows_ext())))
            .collect()
    }

    /// Asks for this chart's footprints and its scripts', and hands over
    /// what came in. Called with the scripts, every pass.
    pub(crate) fn poll_footprints(&mut self) {
        let me = self.chart.key;
        let mut wanted: Vec<(Use, Symbol, Ask)> = Vec::new();
        let n = self.chart.bars.len();
        let left = (self.chart.view.right - self.visible_bars())
            .floor()
            .clamp(0.0, n as f64) as usize;
        self.chart.print_note = None;
        if self.chart.style.kind == SeriesKind::Footprint && n > 0 {
            if !footprint::supported(&self.chart.symbol) {
                self.chart.print_note = Some(nt!("No footprints for this symbol").into());
            } else if !covers(self.chart.tf) {
                self.chart.print_note = Some(nt!("Footprints need an interval from 1 minute to 1 day").into());
            } else if self.chart.print_ticks > 0 && self.chart.view.bar_w >= crate::chart::footprint::MIN_W {
                let right = self.chart.view.right.ceil().max(0.0) as usize + 1;
                wanted.push((
                    Use::Chart,
                    self.chart.symbol.clone(),
                    Ask {
                        bars: self.bars_from(left, right),
                        ticks: self.chart.print_ticks,
                    },
                ));
            }
        }
        if self.chart.prints.is_some() && !wanted.iter().any(|w| w.0 == Use::Chart) {
            self.chart.prints = None;
        }
        let asks: Vec<(PrintKey, Vec<(Bar, i64)>)> = self
            .chart
            .studies
            .iter()
            .filter_map(|s| s.inst.latest_state()?.downcast_ref::<PineStudy>())
            .flat_map(|p| p.prints().iter().map(|w| (w.key.clone(), w.bars.clone())))
            .collect();
        let from = self.chart.bars.get(left).map_or(i64::MAX, |b| b.time);
        for (key, seen) in asks {
            let own = key.symbol == self.chart.symbol.id;
            let sym = if own {
                self.chart.symbol.clone()
            } else {
                self.feed_symbol(&key.symbol)
            };
            let why = if !footprint::supported(&sym) {
                Some(NoPrints::Unsupported)
            } else if !covers(key.tf) {
                Some(NoPrints::Interval)
            } else {
                None
            };
            if why.is_some() {
                self.give_prints(&key, None, why);
                continue;
            }
            // A script that stopped at its first bar saw no others: the
            // chart's own are known anyway.
            let bars = if own && key.tf == self.chart.tf && !self.chart.style.kind.time_free() {
                self.bars_from(left, n)
            } else {
                seen.into_iter().filter(|(_, end)| *end > from).collect()
            };
            let ticks = key.ticks;
            match wanted.iter_mut().find(|w| w.0 == Use::Script(key.clone())) {
                Some(w) if w.2.bars.len() >= bars.len() => {}
                Some(w) => w.2.bars = bars,
                None => wanted.push((Use::Script(key), sym, Ask { bars, ticks })),
            }
        }
        let now = Instant::now();
        self.prints.works.retain(|(chart, what), w| {
            (*chart != me || wanted.iter().any(|x| x.0 == *what && x.1.id == w.feed.symbol))
                && now - w.used < Duration::from_secs(60)
        });
        for (what, sym, ask) in wanted {
            let id = (me, what.clone());
            let w = self.prints.works.entry(id.clone()).or_insert_with(|| {
                let ctx = self.egui_ctx.clone();
                let wake = Arc::new(move || stream_frame(&ctx));
                Work {
                    feed: Footprints::start(&sym, self.store.dir().join("cache"), self.demo, wake),
                    given: None,
                    at: now,
                    used: now,
                }
            });
            w.used = now;
            w.feed.ask(ask);
            let shot = w.feed.shot();
            if shot.version == 0 || w.given.as_ref().is_some_and(|g| g.version == shot.version) {
                if what == Use::Chart {
                    self.chart.print_note = note(&shot.state);
                }
                continue;
            }
            match what {
                Use::Chart => {
                    w.given = Some(shot.clone());
                    self.chart.print_note = note(&shot.state);
                    self.chart.prints = Some(shot);
                }
                Use::Script(key) => {
                    let first = w.given.is_none();
                    if shot.state == State::Loading && !first && now - w.at < RERUN {
                        self.egui_ctx.request_repaint_after(RERUN);
                        continue;
                    }
                    let had = w.given.replace(shot.clone());
                    w.at = now;
                    let last = shot.bars.keys().max().copied();
                    let same = |had: &Shot| {
                        (had.state == State::Loading) == (shot.state == State::Loading)
                            && shot
                                .bars
                                .iter()
                                .all(|(t, f)| Some(*t) == last || had.bars.get(t).is_some_and(|h| h == f))
                    };
                    let step = had.is_some_and(|h| same(&h));
                    let why = (shot.state == State::Loading).then_some(NoPrints::Loading);
                    self.give_prints(&key, Some(&shot), why);
                    if step {
                        self.chart.update_studies();
                    } else {
                        let uids = self.print_readers(&key);
                        self.rerun_pine(&uids);
                    }
                }
            }
        }
    }

    /// Puts what came in where the scripts read it; when nothing will come,
    /// the scripts that asked run again to say so.
    fn give_prints(&mut self, key: &PrintKey, shot: Option<&Shot>, none: Option<NoPrints>) {
        {
            let mut store = self.prints.store.write().unwrap_or_else(|e| e.into_inner());
            let set = store.entry(key.clone()).or_default();
            if let Some(s) = shot {
                let mut bars = (*set.bars).clone();
                bars.extend(s.bars.iter().map(|(t, f)| (*t, f.clone())));
                set.bars = Arc::new(bars);
                set.tick = s.size / f64::from(s.ticks.max(1));
            } else if set.none == none {
                return;
            }
            set.none = none;
        }
        if shot.is_none() {
            let uids = self.print_readers(key);
            self.rerun_pine(&uids);
        }
    }

    fn print_readers(&self, key: &PrintKey) -> Vec<u64> {
        let reads = |p: &PineStudy| p.prints().iter().any(|w| w.key == *key);
        self.chart
            .studies
            .iter()
            .filter(|s| {
                s.inst
                    .latest_state()
                    .and_then(|st| st.downcast_ref::<PineStudy>())
                    .is_some_and(reads)
            })
            .map(|s| s.uid)
            .collect()
    }
}

fn note(s: &State) -> Option<String> {
    match s {
        State::Loading => Some(nt!("Loading…").into()),
        State::Ready => None,
        State::Unsupported => Some(nt!("No footprints for this symbol").into()),
        State::Failed(e) => Some(e.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Driver;

    /// Picking Footprint zooms in and shows what was bought and sold;
    /// another type puts the zoom back.
    #[test]
    fn footprint_bars_show() {
        let mut d = Driver::new("footprint-bars");
        d.app.set_bars_style(SeriesKind::Footprint);
        assert!(d.app.chart.view.bar_w > 80.0);
        d.wait(|a| {
            a.chart
                .prints
                .as_ref()
                .is_some_and(|s| s.state == State::Ready && !s.bars.is_empty())
        });
        let shot = d.app.chart.prints.clone().unwrap();
        let b = d.app.chart.bars[d.app.chart.bars.len() - 3];
        let f = &shot.bars[&b.time];
        assert!((f.buy() + f.sell() - b.volume).abs() < b.volume * 1e-6);
        assert!((2..200).contains(&f.rows.len()), "{} rows", f.rows.len());
        d.app.set_bars_style(SeriesKind::Candles);
        d.frame(Vec::new());
        d.frame(Vec::new());
        assert!(d.app.chart.view.bar_w <= 80.0 && d.app.chart.prints.is_none());
        assert!(d.app.prints.works.is_empty());
        assert_eq!(d.app.panics, 0);
    }

    /// A script reads them too, on the chart's bars and on longer ones.
    #[test]
    fn scripts_read_footprints() {
        let mut d = Driver::new("footprint-script");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("fp.pine"),
            "//@version=6\nindicator(\"FP\")\nfootprint f = request.footprint(100)\n\
             plot(na(f) ? na : f.total_volume(), \"V\")\nplot(na(f) ? na : f.poc().up_price(), \"P\")\n",
        )
        .unwrap();
        d.app.add_script("fp.pine");
        let id = "pine:fp.pine";
        d.wait(|a| {
            a.chart.studies.iter().find(|s| s.meta().id == id).is_some_and(|s| {
                let v = &s.inst.out.plots[0];
                v.len() > 3 && v[v.len() - 2].is_finite()
            })
        });
        let s = d.app.chart.studies.iter().find(|s| s.meta().id == id).unwrap();
        let b = d.app.chart.bars[d.app.chart.bars.len() - 2];
        let n = s.inst.out.plots[0].len();
        assert!((s.inst.out.plots[0][n - 2] - b.volume).abs() < b.volume * 1e-6);
        let poc = s.inst.out.plots[1][n - 2];
        assert!(poc > b.low && poc < b.high + 100.0 * d.app.chart.symbol.tick_size);
        assert_eq!(d.app.panics, 0);
    }
}
