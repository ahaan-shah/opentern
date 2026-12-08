//! Scales: nice price steps, and time labels chosen the way TradingView
//! does it, by giving each bar a weight (a new year outranks a new month,
//! which outranks a new day, then hours, then minutes) and placing the
//! heaviest labels first, keeping them apart.

use crate::i18n::{nt, tr};
use jiff::tz::TimeZone;
use opentern_core::{Bar, Timeframe};

/// A step of 1, 2, 2.5 or 5 × 10^k that splits `range` into about `n` parts.
pub fn nice_step(range: f64, n: f64) -> f64 {
    if !(range.is_finite() && range > 0.0) {
        return 1.0;
    }
    let raw = range / n.max(1.0);
    let mag = 10f64.powf(raw.log10().floor());
    let f = raw / mag;
    let nice = if f <= 1.0 {
        1.0
    } else if f <= 2.0 {
        2.0
    } else if f <= 2.5 {
        2.5
    } else if f <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice * mag
}

/// Tick values within `lo..=hi`, about one per `spacing` pixels.
pub fn price_ticks(lo: f64, hi: f64, height: f32, spacing: f32) -> (Vec<f64>, f64) {
    let n = (height / spacing).max(2.0) as f64;
    let step = nice_step(hi - lo, n);
    let mut v = (lo / step).ceil() * step;
    let mut out = Vec::new();
    // Bounded, so a degenerate range can never spin.
    while v <= hi && out.len() < 200 {
        out.push(v);
        v += step;
    }
    (out, step)
}

#[derive(Clone, Debug, PartialEq)]
pub struct TimeTick {
    pub index: usize,
    pub label: String,
    /// Heavier ticks (years, months) are drawn bolder.
    pub weight: u8,
}

#[derive(Clone, Copy)]
pub struct TimeAxisTimezone<'a> {
    pub timezone: &'a TimeZone,
    pub session_calendar: bool,
}

struct Fields {
    year: i16,
    month: i8,
    day: i8,
    hour: i8,
    minute: i8,
    second: i8,
}

fn fields(t: i64, tz: &TimeZone) -> Option<Fields> {
    let z = jiff::Timestamp::from_millisecond(t).ok()?.to_zoned(tz.clone());
    Some(Fields {
        year: z.year(),
        month: z.month(),
        day: z.day(),
        hour: z.hour(),
        minute: z.minute(),
        second: z.second(),
    })
}

const MONTHS: [&str; 12] = [
    nt!("Jan"),
    nt!("Feb"),
    nt!("Mar"),
    nt!("Apr"),
    nt!("May"),
    nt!("Jun"),
    nt!("Jul"),
    nt!("Aug"),
    nt!("Sep"),
    nt!("Oct"),
    nt!("Nov"),
    nt!("Dec"),
];

/// Weight and label of the boundary between `prev` and `cur`.
fn mark(prev: &Fields, cur: &Fields) -> (u8, String) {
    if cur.year != prev.year {
        return (70, cur.year.to_string());
    }
    if cur.month != prev.month {
        return (60, tr(MONTHS[(cur.month - 1) as usize]).to_string());
    }
    if cur.day != prev.day {
        return (50, cur.day.to_string());
    }
    let hm = format!("{:02}:{:02}", cur.hour, cur.minute);
    if cur.hour != prev.hour {
        let w = if cur.hour % 12 == 0 {
            34
        } else if cur.hour % 6 == 0 {
            33
        } else if cur.hour % 3 == 0 {
            32
        } else {
            30
        };
        return (w, hm);
    }
    if cur.minute != prev.minute {
        let w = if cur.minute % 30 == 0 {
            24
        } else if cur.minute % 15 == 0 {
            23
        } else if cur.minute % 5 == 0 {
            22
        } else {
            20
        };
        return (w, hm);
    }
    if cur.second != prev.second {
        return (10, format!("{hm}:{:02}", cur.second));
    }
    (0, String::new())
}

/// Labels for the bars `first..=last`, at least `spacing` pixels apart
/// (`bar_w` pixels per bar).
pub fn time_ticks(
    bars: &[Bar],
    first: usize,
    last: usize,
    bar_w: f32,
    spacing: f32,
    tf: Timeframe,
    display: TimeAxisTimezone<'_>,
) -> Vec<TimeTick> {
    if bars.is_empty() || first > last {
        return Vec::new();
    }
    let last = last.min(bars.len() - 1);
    // Non-session daily and longer bars are stamped at UTC midnight.
    let tz = if tf.is_intraday() || display.session_calendar {
        display.timezone.clone()
    } else {
        TimeZone::UTC
    };
    // Look at no more than ~2000 candidates: thin out very dense views.
    let stride = ((last - first + 1) / 2000).max(1);
    let mut cands: Vec<(u8, usize, String)> = Vec::new();
    let mut prev = fields(bars[first.saturating_sub(1)].time, &tz);
    let mut i = first;
    while i <= last {
        let cur = fields(bars[i].time, &tz);
        if let (Some(p), Some(c)) = (&prev, &cur) {
            let (w, label) = if i == 0 { (0, String::new()) } else { mark(p, c) };
            if w > 0 {
                cands.push((w, i, label));
            }
        }
        // With a stride, compare against the bar just before the next one
        // looked at, so boundaries aren't missed.
        let next = i + stride;
        prev = if stride > 1 && next <= last {
            fields(bars[next - 1].time, &tz)
        } else {
            cur
        };
        i = next;
    }
    cands.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let min_bars = (spacing / bar_w.max(0.01)).ceil() as usize;
    let mut taken: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for (w, idx, label) in cands {
        let pos = taken.binary_search(&idx).unwrap_or_else(|p| p);
        let left_ok = pos == 0 || idx - taken[pos - 1] >= min_bars;
        let right_ok = pos == taken.len() || taken[pos] - idx >= min_bars;
        if left_ok && right_ok {
            taken.insert(pos, idx);
            out.push(TimeTick {
                index: idx,
                label,
                weight: w,
            });
        }
    }
    out.sort_by_key(|t| t.index);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_steps() {
        assert_eq!(nice_step(100.0, 10.0), 10.0);
        assert_eq!(nice_step(1.0, 4.0), 0.25);
        assert_eq!(nice_step(0.003, 6.0), 0.0005);
        assert_eq!(nice_step(0.0, 4.0), 1.0);
        let (ticks, step) = price_ticks(101.3, 108.9, 400.0, 50.0);
        assert_eq!(step, 1.0);
        assert_eq!(ticks.first(), Some(&102.0));
        assert_eq!(ticks.last(), Some(&108.0));
        // A degenerate range can't blow up.
        assert!(price_ticks(1.0, 1e12, 400.0, 1.0).0.len() <= 200);
    }

    fn hourly(n: usize, start: i64) -> Vec<Bar> {
        (0..n)
            .map(|i| Bar {
                time: start + i as i64 * 3_600_000,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 1.0,
            })
            .collect()
    }

    #[test]
    fn days_and_months_win_over_hours() {
        // 2026-09-29 00:00 UTC, hourly, across the turn of the month.
        let bars = hourly(24 * 4, 1_790_640_000_000);
        let tf = Timeframe::parse("1h").unwrap();
        let utc = TimeAxisTimezone {
            timezone: &TimeZone::UTC,
            session_calendar: false,
        };
        let ticks = time_ticks(&bars, 0, bars.len() - 1, 6.0, 80.0, tf, utc);
        let labels: Vec<_> = ticks.iter().map(|t| t.label.as_str()).collect();
        assert!(labels.contains(&"Oct"), "{labels:?}");
        assert!(labels.contains(&"30"), "{labels:?}");
        // Labels never crowd: at 6 px per bar, 80 px is 14 bars.
        for w in ticks.windows(2) {
            assert!(w[1].index - w[0].index >= 14);
        }
        // Zoomed in, hours appear between days.
        let ticks = time_ticks(&bars, 0, 30, 30.0, 80.0, tf, utc);
        assert!(ticks.iter().any(|t| t.label.contains(':')));
    }

    #[test]
    fn session_calendar_ticks_use_the_chart_display_timezone() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let make_bar = |time| Bar {
            time,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        };
        let bars = [
            make_bar(ms("2026-01-15T22:00:00Z")),
            make_bar(ms("2026-01-16T22:00:00Z")),
        ];
        let local = TimeZone::get("Europe/Bucharest").unwrap();
        let ticks = time_ticks(
            &bars,
            0,
            1,
            100.0,
            10.0,
            Timeframe::parse("1D").unwrap(),
            TimeAxisTimezone {
                timezone: &local,
                session_calendar: true,
            },
        );
        assert!(ticks.iter().any(|tick| tick.label == "17"), "{ticks:?}");
    }

    /// Every label on the time axis is true of the bar it sits on, and sits
    /// where that changes: a year label is that bar's year (and the bar
    /// before is another year), a month its month, a day its date, a time
    /// its local time. Across intervals, zooms, a US stock's sessions (the
    /// clock change, Thanksgiving) and crypto, in the chart's time zone.
    #[test]
    fn every_time_label_is_true_of_its_bar() {
        use opentern_data::resample::{resample_at, to_utc_midnight};
        let ny = TimeZone::get("America/New_York").unwrap();
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let bar = |t: i64| Bar {
            time: t,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        };
        // US: regular sessions, 2 Feb 2026 to 1 Dec 2026 (the clock changes
        // 8 Mar and 1 Nov, Thanksgiving, the early close).
        let mut us = Vec::new();
        let mut t = ms("2026-02-02T00:00:00Z");
        while t < ms("2026-12-01T00:00:00Z") {
            if opentern_core::calendar::us_regular(t) {
                us.push(bar(t));
            }
            t += 60_000;
        }
        let crypto: Vec<Bar> = (0..(200 * 1440))
            .map(|i| bar(ms("2026-05-01T00:00:00Z") + i * 60_000))
            .collect();
        let months = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let mut checked = 0;
        for (name, minutes, tz, round) in [("US", &us, &ny, false), ("crypto", &crypto, &TimeZone::UTC, true)] {
            for iv in ["1m", "5m", "1h", "4h", "1D", "1W", "1M"] {
                let tf = Timeframe::parse(iv).unwrap();
                let bars: Vec<Bar> = if tf.is_intraday() {
                    resample_at(minutes, tf, tz, round)
                } else {
                    let days: Vec<Bar> = minutes
                        .iter()
                        .map(|b| Bar {
                            time: to_utc_midnight(b.time, tz),
                            ..*b
                        })
                        .collect();
                    resample_at(&days, tf, &TimeZone::UTC, round)
                };
                // Daily and longer bars are stamped at UTC midnight of their date.
                let zone = if tf.is_intraday() { tz.clone() } else { TimeZone::UTC };
                let at = |i: usize| {
                    jiff::Timestamp::from_millisecond(bars[i].time)
                        .unwrap()
                        .to_zoned(zone.clone())
                };
                for bar_w in [0.5f32, 2.0, 6.0, 20.0, 60.0] {
                    // The last 300 bars or so, as a chart would show them.
                    let first = bars.len().saturating_sub(300);
                    let ticks = time_ticks(
                        &bars,
                        first,
                        bars.len() - 1,
                        bar_w,
                        80.0,
                        tf,
                        TimeAxisTimezone {
                            timezone: tz,
                            session_calendar: false,
                        },
                    );
                    let what = format!("{name} {iv} at {bar_w}px");
                    let min_bars = (80.0 / bar_w).ceil() as usize;
                    for w in ticks.windows(2) {
                        assert!(w[0].index < w[1].index, "{what}: in order");
                        assert!(w[1].index - w[0].index >= min_bars, "{what}: crowded");
                    }
                    for tk in &ticks {
                        let (z, p) = (at(tk.index), at(tk.index - 1));
                        let ok = match tk.weight {
                            70 => tk.label == z.year().to_string() && z.year() != p.year(),
                            60 => {
                                tk.label == months[(z.month() - 1) as usize]
                                    && (z.month(), z.year()) != (p.month(), p.year())
                            }
                            50 => tk.label == z.day().to_string() && z.date() != p.date(),
                            20..=34 => tk.label == format!("{:02}:{:02}", z.hour(), z.minute()) && z.date() == p.date(),
                            _ => false,
                        };
                        assert!(
                            ok,
                            "{what}: \"{}\" (weight {}) on {} after {}",
                            tk.label, tk.weight, z, p
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 300, "{checked} labels checked");
    }
}
