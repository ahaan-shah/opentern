//! Bar replay on several charts: with "Replay all charts together" on, a
//! layout's charts are at one moment. One of them leads (the active one
//! once it's worked with); the others take over its moment, speed and
//! whether it plays. Off, each is on its own.

use super::Chart;
use super::replay::Replay;
use super::replay_parts::Want;
use crate::app::App;
use opentern_core::{Bar, Timeframe};
use std::time::Instant;

/// Fetches of shorter bars are numbered from here.
const SEQ_BASE: u64 = 1 << 49;
/// `Store::value`: "off", or nothing.
const SYNC: &str = "replay_sync";

/// What the leading chart is doing.
enum Lead {
    Over,
    Choosing {
        speed: usize,
    },
    At {
        now: i64,
        grain: Timeframe,
        speed: usize,
        playing: bool,
        selecting: bool,
        last_step: Option<Instant>,
    },
}

impl Lead {
    fn of(c: &Chart) -> Lead {
        match &c.replay {
            None => Lead::Over,
            Some(r) => match r.now {
                None => Lead::Choosing { speed: r.speed },
                Some(now) => Lead::At {
                    now,
                    grain: r.grain,
                    speed: r.speed,
                    playing: r.playing,
                    selecting: r.selecting,
                    last_step: r.last_step,
                },
            },
        }
    }
}

/// Another chart does as the leading one.
fn follow(c: &mut Chart, lead: &Lead) {
    let started = c.replaying();
    match *lead {
        Lead::Over => c.exit_replay(),
        // (One under way stays put until a bar is picked.)
        Lead::Choosing { .. } if started => {}
        Lead::Choosing { speed } => {
            let r = c.replay.get_or_insert_with(|| Replay::selecting(c.tf));
            r.speed = speed;
        }
        Lead::At {
            now,
            grain,
            speed,
            playing,
            selecting,
            last_step,
        } => {
            c.replay_join(now, grain);
            if let Some(r) = &mut c.replay {
                (r.grain, r.speed, r.playing) = (grain, speed, playing);
                (r.selecting, r.last_step) = (selecting, last_step);
            }
        }
    }
}

/// A step, when it plays, someone sees it and one is due.
fn play(c: &mut Chart, seen: bool) {
    // (Another interval's bars are on their way.)
    let loads = c.going.as_ref().is_some_and(|g| g.keeps());
    let waits = c.history().is_empty() || (loads && c.bars.is_empty());
    let Some(r) = c.replay.as_mut().filter(|r| seen && !waits && r.due()) else {
        return;
    };
    r.last_step = Some(Instant::now());
    c.replay_step();
}

impl App {
    pub(crate) fn read_replay_sync(&mut self) {
        self.replay_sync = self.store.value(SYNC).as_deref() != Some("off");
    }

    fn set_replay_sync(&mut self, on: bool) {
        self.replay_sync = on;
        let _ = self.store.set_value(SYNC, if on { "on" } else { "off" });
    }

    /// This desk's charts, in the layout's order.
    fn replay_charts(&mut self) -> Vec<&mut Chart> {
        let active = self.active;
        if self.slots.is_empty() {
            return vec![&mut self.chart];
        }
        let mut one = Some(&mut self.chart);
        self.slots
            .iter_mut()
            .enumerate()
            .filter_map(|(i, s)| match s {
                _ if i == active => one.take(),
                Some(s) => Some(&mut s.chart),
                None => None,
            })
            .collect()
    }

    /// Keeps each desk's replays going, and its charts at one moment.
    pub(crate) fn tend_replays(&mut self) {
        self.each_desk(App::tend_replay);
    }

    fn tend_replay(&mut self) {
        let active = self.active;
        let mut charts = self.replay_charts();
        let pressed = charts.iter_mut().fold(false, |p, c| {
            let it = std::mem::take(&mut c.replay_ui.pressed);
            // (It's the one the others come to.)
            c.replay_ui.led |= it;
            c.replay_ui.left &= !it;
            p | it
        });
        let idle = charts.iter().all(|c| c.replay.is_none() && !c.replay_ui.led);
        if idle && !pressed {
            for c in charts {
                (c.replay_ui.left, c.replay_ui.drawn) = (false, false);
            }
            return;
        }
        if pressed {
            self.set_replay_sync(!self.replay_sync);
        }
        let on = self.replay_sync;
        let mut charts = self.replay_charts();
        let several = charts.len() > 1;
        let active = active.min(charts.len() - 1);
        let sync = on && several;
        let led = |c: &Chart| c.replay_ui.led;
        let lead = match charts.get(active) {
            Some(c) if led(c) => active,
            _ => (charts.iter().position(|c| led(c)))
                .or_else(|| charts[active].replay.is_some().then_some(active))
                .or_else(|| charts.iter().position(|c| c.replay.is_some() && c.replay_ui.drawn))
                .or_else(|| charts.iter().position(|c| c.replay.is_some()))
                .unwrap_or(active),
        };
        let seen: Vec<bool> = charts
            .iter_mut()
            .map(|c| std::mem::take(&mut c.replay_ui.drawn))
            .collect();
        if sync {
            let acted = led(charts[lead]);
            let mut at = Lead::of(charts[lead]);
            let others = |charts: &[&mut Chart], k: usize| {
                let on = |(i, c): (usize, &&mut Chart)| i != k && c.replaying();
                charts.iter().enumerate().any(on)
            };
            if acted && matches!(at, Lead::Choosing { .. }) && others(&charts, lead) {
                // The Replay button on a chart that isn't in the others'
                // replay: it joins them.
                charts[lead].replay = None;
                charts[lead].replay_ui.left = false;
                if let Some(k) = charts.iter().position(|c| c.replaying()) {
                    at = Lead::of(charts[k]);
                    follow(charts[lead], &at);
                }
            }
            if acted && matches!(at, Lead::At { .. } | Lead::Over) {
                charts[lead].replay_ui.left = false;
            }
            play(charts[lead], seen.contains(&true));
            at = Lead::of(charts[lead]);
            for (i, c) in charts.iter_mut().enumerate() {
                let blank = c.symbol.id.is_empty();
                if i != lead && !blank && !c.replay_ui.left {
                    follow(c, &at);
                }
            }
        } else {
            for (c, seen) in charts.iter_mut().zip(&seen) {
                play(c, *seen);
            }
        }
        // Where each goes, with the candle under way built from what there
        // is, before any of them moves (so each moves once).
        let now = sync.then(|| charts[lead].replay_now()).flatten();
        let mut goes: Vec<(usize, i64, Option<Bar>, Option<Want>)> = Vec::new();
        {
            let sources: Vec<_> = charts.iter().flat_map(|c| c.replay_sources()).collect();
            for (i, c) in charts.iter().enumerate() {
                let Some(r) = c.replay.as_ref().filter(|r| r.now.is_some()) else {
                    continue;
                };
                let to = now.or(r.now).unwrap_or_default();
                if r.now != Some(to) || r.parts.due(to) {
                    let (half, want) = c.replay_half_at(to, &sources);
                    goes.push((i, to, half, want));
                }
            }
        }
        let mut asks = Vec::new();
        for (i, now, half, want) in goes {
            let c = &mut charts[i];
            c.replay_move(now, half);
            c.replay_reach();
            let ext = c.can_ext() && c.ext;
            if let Some(r) = &mut c.replay {
                r.parts.worked_out(now);
            }
            if let Some(w) = want {
                asks.push((i, c.symbol.clone(), ext, w));
            }
        }
        for (i, c) in charts.iter_mut().enumerate() {
            let ui = &mut c.replay_ui;
            ui.led = false;
            ui.hidden = sync && i != lead;
            ui.sync = several.then_some(on);
        }
        for (i, symbol, ext, w) in asks {
            self.replay_seq += 1;
            let seq = SEQ_BASE + self.replay_seq;
            if let Some(r) = self.replay_charts().into_iter().nth(i).and_then(|c| c.replay.as_mut()) {
                r.parts.ask(seq, w);
            }
            self.hub.send(opentern_data::Request::Stretch {
                seq,
                symbol,
                tf: w.tf,
                from: w.from,
                to: w.to,
                ext,
            });
        }
    }

    /// Shorter bars came for a replay's candle under way. False when they
    /// weren't for one.
    pub(crate) fn replay_fetched(&mut self, seq: u64, result: &Result<Vec<Bar>, String>) -> bool {
        if !(SEQ_BASE..SEQ_BASE << 1).contains(&seq) {
            return false;
        }
        for c in crate::desk::charts_mut(&mut self.chart, &mut self.slots, &mut self.desks) {
            if let Some(r) = c.replay.as_mut().filter(|r| r.parts.waits_for(seq)) {
                r.parts.came(result.clone());
            }
        }
        true
    }
}
