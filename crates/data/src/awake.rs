//! Notices that this process stood still: the computer slept, or something
//! stopped it. The clock went on, so a candle can look over while the last
//! price heard of it is from its middle.
//!
//! A thread leaves the time every second; when much more than that has gone
//! by, everything heard before is old. Each data session then downloads what
//! it missed at once (a dead connection takes the better part of a minute to
//! notice by itself), and the alerts wait for that ([`Fresh`]).

use std::sync::Mutex;
use std::time::Duration;

/// A stretch without a beat longer than this is a pause. Shorter ones do no
/// harm: a candle counts as closed a minute after its end at the earliest.
const PAUSE: i64 = 15_000;

struct Beats {
    last: Option<i64>,
    pauses: u64,
}

impl Beats {
    /// `now`, by the clock on the wall (others stop while it sleeps). One
    /// set back a long way counts too: downloading again does no harm.
    fn beat(&mut self, now: i64) -> u64 {
        if self.last.is_some_and(|l| (now - l).abs() > PAUSE) {
            self.pauses += 1;
        }
        self.last = Some(now);
        self.pauses
    }
}

static BEATS: Mutex<Beats> = Mutex::new(Beats { last: None, pauses: 0 });

#[cfg(test)]
thread_local! {
    /// A test's own pauses, on its thread alone.
    pub(crate) static MADE_UP: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How often the process has stood still, one it's just out of included.
pub fn pauses() -> u64 {
    let n = BEATS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .beat(crate::provider::now_ms());
    #[cfg(test)]
    let n = n + MADE_UP.with(|m| m.get());
    n
}

/// Starts the beat, once for the whole process.
pub(crate) fn start() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("awake".into()).spawn(|| {
            loop {
                pauses();
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    });
}

/// How far a chart's or an alert's bars can be relied on: the pauses there
/// had been when they were downloaded, or none when the connection has been
/// lost since (a stream that's back can have left a hole).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fresh(Option<u64>);

impl Default for Fresh {
    fn default() -> Fresh {
        Fresh(Some(pauses()))
    }
}

impl Fresh {
    /// Takes in what the session says (`Event::Loaded`, `Event::Status`).
    pub fn hear(&mut self, e: &crate::Event) {
        match e {
            crate::Event::Loaded { pauses, .. } => self.0 = *pauses,
            crate::Event::Status { status, .. } if *status != crate::Status::Live => self.0 = None,
            _ => {}
        }
    }

    /// The newest price isn't one from before a pause.
    pub fn price(self) -> bool {
        self.0.is_none_or(|n| n == pauses())
    }

    /// Nothing is missing from the bars either.
    pub fn bars(self) -> bool {
        self.0 == Some(pauses())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_silence_is_a_pause() {
        let mut b = Beats { last: None, pauses: 0 };
        assert_eq!(
            [0, 1000, 2000, 12_000].map(|t| b.beat(t)),
            [0; 4],
            "a busy moment isn't"
        );
        assert_eq!([90_000, 91_000].map(|t| b.beat(t)), [1, 1], "counted once");
        assert_eq!(b.beat(20_000), 2, "the clock set back");
    }

    #[test]
    fn bars_are_fresh_until_a_pause_or_a_lost_connection() {
        use crate::{Event, Status};
        let status = |status| Event::Status { chart: 1, status };
        let mut f = Fresh::default();
        assert!(f.price() && f.bars());
        MADE_UP.with(|m| m.set(1));
        assert!(!f.price() && !f.bars(), "all from before it");
        f.hear(&status(Status::Offline("x".into())));
        f.hear(&status(Status::Live));
        assert!(f.price() && !f.bars(), "back, with a hole in the bars");
        f.hear(&Event::Loaded {
            chart: 1,
            pauses: Some(pauses()),
        });
        assert!(f.price() && f.bars());
        MADE_UP.with(|m| m.set(0));
    }
}
