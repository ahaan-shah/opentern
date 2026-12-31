//! Footprint bars: what was sold (left) and bought (right) at each price
//! inside the bar, with the point of control outlined, the value area
//! brighter, imbalances marked, and the bar's delta and total under it.
//! The numbers come from `opentern_data::footprint` (`crate::footprint`
//! asks for them); a bar without them is an ordinary candle.

use super::Chart;
use super::paint::{XMap, YMap, rect_mesh};
use super::style::{Palette, c32};
use crate::{format, theme};
use egui::epaint::Mesh;
use egui::{Align2, CornerRadius, Painter, Rect, Stroke, StrokeKind, pos2};

/// Bars narrower than this are drawn as candles.
pub const MIN_W: f32 = 40.0;
/// How wide a bar is when footprints are picked, and the widest it gets.
pub const OPEN_W: f32 = 110.0;
pub const MAX_W: f32 = 260.0;
/// How tall a row may get before it's split, and how short before several
/// are joined: far apart, so it doesn't flip back and forth.
const ROW: std::ops::Range<f32> = 12.0..40.0;
/// Half the thin candle's room in the middle.
const MID: f32 = 5.0;

/// The next of 1, 2, 5, 10, 20, 50… at or above `n`.
fn nice(n: f64) -> u32 {
    let mut k = 1u64;
    loop {
        for m in [1, 2, 5] {
            if (m * k) as f64 >= n {
                return (m * k).min(u32::MAX as u64) as u32;
            }
        }
        k *= 10;
        if k > 1_000_000_000 {
            return 1_000_000_000;
        }
    }
}

/// Settles how many ticks a row is for the scale as it is now.
pub fn plan(chart: &mut Chart, y: &YMap) {
    if let Some(n) = chart.style.row_ticks {
        chart.print_ticks = n.max(1);
        return;
    }
    let tick = opentern_data::footprint::tick_of(&chart.symbol);
    let mid = y.value((y.top + y.bottom) / 2.0);
    let per = (y.y64(mid) - y.y64(mid + tick)).abs() as f32;
    if !per.is_finite() || per <= 0.0 {
        return;
    }
    if chart.print_ticks == 0 || !ROW.contains(&(per * chart.print_ticks as f32)) {
        chart.print_ticks = nice((ROW.start * 1.2 / per) as f64);
    }
}

/// Draws bar `i`'s footprint; false when it has none to show.
#[allow(clippy::too_many_arguments)]
pub fn draw(p: &Painter, chart: &Chart, i: usize, y: &YMap, x: &XMap, rect: Rect, ppp: f32, pal: &Palette) -> bool {
    let bw = chart.view.bar_w;
    let Some(shot) = chart.prints.as_ref().filter(|_| bw >= MIN_W) else {
        return false;
    };
    let b = &chart.bars[i];
    // (The trades are the whole candle's: not of one a replay is inside.)
    if chart.replay_half().is_some_and(|h| h.time == b.time) {
        return false;
    }
    let Some(f) = shot.bars.get(&b.time).filter(|f| !f.rows.is_empty()) else {
        return false;
    };
    let edge = |at: i64| y.y(at as f64 * shot.size);
    let first = f.rows[0].at;
    let tall = (edge(first) - edge(first + 1)).abs();
    if tall < 2.0 {
        return false;
    }
    let st = &chart.style;
    let (up_c, down_c) = (c32(st.up_body), c32(st.down_body));
    let cx = x.x(i as f64);
    let half = bw / 2.0 - 2.0;
    let px = |v: f32| (v * ppp).round() / ppp;
    let most = f.rows.iter().fold(0.0f64, |m, r| m.max(r.buy).max(r.sell));
    let area = f.value_area(70.0);
    let poc = f.poc();
    let percent = f64::from(st.imbalance);
    let size = (tall - 2.0).min(11.0);
    // Room for four figures and a letter.
    let text = size >= 8.0 && half - MID >= size * 2.6;
    let mut cells = Mesh::default();
    let mut marks = Mesh::default();
    let mut words = Vec::new();
    let mut outline = None;
    for (k, r) in f.rows.iter().enumerate() {
        let (a, z) = (edge(r.at), edge(r.at + 1));
        let (top, bottom) = (px(a.min(z)), px(a.max(z)));
        if bottom < rect.top() || top > rect.bottom() {
            continue;
        }
        let inside = area.is_some_and(|(lo, hi)| (lo..=hi).contains(&k));
        let gap = if tall >= 6.0 { 1.0 / ppp } else { 0.0 };
        for (v, col, buys) in [(r.sell, down_c, false), (r.buy, up_c, true)] {
            let (l, rr) = if buys {
                (cx + MID, cx + half)
            } else {
                (cx - half, cx - MID)
            };
            let cell = Rect::from_min_max(pos2(px(l), top), pos2(px(rr), bottom - gap));
            let share = if most > 0.0 { (v / most) as f32 } else { 0.0 };
            // Solid, so a volume pane or a watermark behind it doesn't
            // change its shade.
            rect_mesh(
                &mut cells,
                cell,
                crate::motion::lerp_color(pal.bg, col, 0.07 + 0.5 * share),
            );
            let uneven = if buys {
                f.buy_imbalance(k, percent)
            } else {
                f.sell_imbalance(k, percent)
            };
            if uneven {
                let at = if buys { cell.right() - 2.0 } else { cell.left() };
                rect_mesh(
                    &mut marks,
                    Rect::from_min_max(pos2(at, top), pos2(at + 2.0, bottom - gap)),
                    col,
                );
            }
            if text {
                let ink = pal.text.gamma_multiply(if inside { 1.0 } else { 0.6 });
                let font = if uneven {
                    theme::semibold(size)
                } else {
                    theme::regular(size)
                };
                words.push((cell.center(), short(v), font, ink));
            }
        }
        if poc == Some(k) && tall >= 6.0 {
            let row = Rect::from_min_max(pos2(px(cx - half), top), pos2(px(cx + half), bottom - gap));
            outline = Some(row);
        }
    }
    p.add(cells);
    p.add(marks);
    if let Some(row) = outline {
        let line = Stroke::new(1.0, pal.text.gamma_multiply(0.75));
        p.rect_stroke(row, CornerRadius::ZERO, line, StrokeKind::Inside);
    }
    for (at, s, font, ink) in words {
        p.text(at, Align2::CENTER_CENTER, s, font, ink);
    }
    // The candle, thin, between the two sides.
    let col = if b.close >= b.open { up_c } else { down_c };
    let mut candle = Mesh::default();
    let line = 0.5f32.max(0.5 / ppp);
    rect_mesh(
        &mut candle,
        Rect::from_min_max(
            pos2(cx - line, y.y(b.high).min(y.y(b.low))),
            pos2(cx + line, y.y(b.high).max(y.y(b.low))),
        ),
        col,
    );
    let (o, c) = (y.y(b.open), y.y(b.close));
    let body = Rect::from_min_max(
        pos2(cx - MID + 2.0, o.min(c)),
        pos2(cx + MID - 2.0, o.max(c).max(o.min(c) + 1.0)),
    );
    rect_mesh(&mut candle, body, col);
    p.add(candle);
    if half * 2.0 >= 48.0 {
        let (buy, sell) = (f.buy(), f.sell());
        let d = buy - sell;
        let under = edge(first).max(edge(f.rows[f.rows.len() - 1].at + 1));
        let sign = if d > 0.0 { "+" } else { "" };
        p.text(
            pos2(cx, under + 4.0),
            Align2::CENTER_TOP,
            format!("{sign}{}", format::compact(d)),
            theme::medium(11.0),
            if d >= 0.0 { up_c } else { down_c },
        );
        p.text(
            pos2(cx, under + 18.0),
            Align2::CENTER_TOP,
            format::compact(buy + sell),
            theme::regular(11.0),
            pal.text2,
        );
    }
    true
}

/// A row's volume in a few figures: 0.012, 3.4, 182, 1.2K.
fn short(v: f64) -> String {
    match v.abs() {
        0.0 => "0".into(),
        a if a < 0.001 => "<.001".into(),
        a if a < 1.0 => format::trim(format!("{v:.3}")),
        a if a < 100.0 => format::trim(format!("{v:.1}")),
        a if a < 1000.0 => format!("{v:.0}"),
        a => {
            // Three figures.
            let unit = 10f64.powf(a.log10().floor() - 2.0);
            format::compact((v / unit).round() * unit)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_round_numbers_of_ticks() {
        for (n, want) in [
            (0.3, 1),
            (1.0, 1),
            (1.1, 2),
            (3.0, 5),
            (6.0, 10),
            (101.0, 200),
            (4e8, 500_000_000),
        ] {
            assert_eq!(nice(n), want, "{n}");
        }
    }

    #[test]
    fn volumes_are_short() {
        for (v, want) in [
            (0.0, "0"),
            (0.0004, "<.001"),
            (0.0125, "0.013"),
            (3.44, "3.4"),
            (182.4, "182"),
            (12_345.0, "12.3K"),
        ] {
            assert_eq!(short(v), want);
        }
    }
}
