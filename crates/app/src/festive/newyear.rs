//! 0.4.2's card over New Year 2027, from 1 to 14 January (people update over
//! two weeks): one chart. 2027 stands in candles, the price line goes over it
//! like a ridge, and an order book's heatmap hangs above as northern lights.
//!
//! While the card is open the lights drift, and the last candle ticks now and
//! then. All of it is in the theme's colours and on whole pixels: the candles
//! and the line are drawn once for a size and theme, the lights are a small
//! texture with a pixel for each cell.

use crate::motion::{lerp, lerp_color, smooth};
use crate::theme::Theme;
use egui::{Color32, ColorImage, CornerRadius, Rect, TextureHandle, TextureOptions, Ui, pos2, vec2};
use resvg::tiny_skia;
use std::f32::consts::PI;

/// The release whose card it is.
pub const RELEASE: &str = "0.4.2";
/// The scene's height; it's drawn for a card `super::WIDE` wide.
pub const TALL: f32 = 210.0;

/// From one candle to the next, and from one cell of the lights to the next.
const PITCH: f32 = 6.0;
const CELL: f32 = 3.0;
/// The first and last column of each numeral. The last one is in colour.
const DIGITS: [(usize, usize); 4] = [(4, 18), (23, 38), (44, 58), (65, 79)];
/// The price line's height over each candle's column, from the top.
#[rustfmt::skip]
const RIDGE: [f32; 84] = [
    116.5, 108.5, 103.2, 98.8, 92.6, 90.9, 86.1, 78.8, 78.2, 73.6, 74.5, 76.1, 78.2, 76.6,
    78.6, 82.6, 85.7, 89.7, 94.3, 99.1, 106.8, 107.6, 101.8, 96.5, 94.0, 86.0, 80.7, 80.1,
    81.6, 76.7, 75.7, 76.7, 72.5, 73.4, 79.2, 81.0, 89.3, 92.9, 100.5, 102.6, 110.4, 113.6,
    108.7, 103.9, 98.1, 91.7, 85.1, 81.7, 79.5, 76.8, 75.5, 78.7, 75.8, 76.7, 76.7, 79.1,
    83.5, 87.3, 90.5, 97.6, 101.9, 98.5, 89.2, 84.2, 81.4, 75.5, 71.6, 74.1, 74.4, 71.6,
    67.8, 73.9, 70.7, 72.5, 71.3, 72.6, 70.5, 69.9, 73.0, 73.8, 80.3, 87.2, 90.8, 99.0,
];
/// The candles: column, top and bottom of the body, the wicks over and under
/// it, and whether it's hollow.
#[rustfmt::skip]
const CANDLES: [(usize, f32, f32, f32, f32, bool); 121] = [
    (4, 106.5, 124.2, 4.9, 4.4, false), (4, 179.4, 196.3, 4.5, 4.6, true), (5, 100.4, 123.9, 2.2, 3.3, true),
    (5, 174.4, 195.1, 2.9, 4.2, false), (6, 93.6, 123.5, 2.4, 2.4, false), (6, 169.8, 195.8, 4.4, 2.2, false),
    (7, 91.0, 118.8, 4.3, 4.8, true), (7, 165.1, 196.3, 2.0, 3.9, false), (8, 88.4, 107.9, 3.9, 4.7, false),
    (8, 162.2, 196.2, 2.8, 2.5, false), (9, 87.8, 105.0, 4.2, 2.8, false), (9, 157.5, 196.3, 4.4, 2.8, false),
    (10, 86.0, 103.6, 2.5, 2.2, false), (10, 151.5, 174.5, 4.2, 4.6, true), (10, 179.6, 195.7, 3.1, 3.4, false),
    (11, 85.6, 103.0, 2.2, 2.7, false), (11, 149.3, 167.7, 4.0, 2.7, false), (11, 180.4, 194.1, 4.2, 4.9, false),
    (12, 87.4, 103.4, 3.2, 2.1, true), (12, 144.1, 165.7, 3.5, 2.1, true), (12, 178.1, 194.1, 4.3, 2.9, true),
    (13, 87.8, 106.2, 3.1, 4.7, false), (13, 137.5, 160.8, 4.2, 3.6, false), (13, 179.6, 195.2, 4.2, 2.9, true),
    (14, 90.2, 108.3, 2.4, 5.0, true), (14, 131.6, 155.6, 4.5, 3.3, true), (14, 179.1, 195.7, 2.5, 4.8, false),
    (15, 92.9, 151.2, 2.1, 2.2, false), (15, 178.6, 194.0, 4.4, 2.2, true), (16, 95.8, 146.9, 2.5, 3.0, true),
    (16, 178.1, 194.7, 2.5, 2.6, true), (17, 100.9, 139.1, 4.1, 3.5, false), (17, 178.5, 195.1, 4.9, 3.0, true),
    (18, 110.4, 130.5, 4.5, 4.5, false), (18, 179.1, 194.4, 4.3, 4.0, false), (23, 115.4, 169.4, 3.6, 2.3, false),
    (24, 103.5, 179.9, 2.5, 2.6, false), (25, 98.7, 187.1, 2.8, 2.8, true), (26, 93.0, 127.5, 3.8, 3.6, false),
    (26, 158.4, 188.8, 4.8, 2.0, false), (27, 89.7, 113.6, 3.4, 2.4, false), (27, 172.1, 191.9, 2.3, 2.7, false),
    (28, 89.2, 108.1, 2.1, 4.8, false), (28, 176.5, 196.0, 4.9, 3.2, false), (29, 87.0, 103.8, 5.0, 4.0, true),
    (29, 178.6, 195.9, 4.9, 2.5, false), (30, 87.3, 102.7, 2.9, 4.1, false), (30, 181.2, 197.8, 2.9, 4.8, true),
    (31, 86.2, 101.6, 2.5, 2.2, false), (31, 181.5, 198.1, 2.9, 4.6, true), (32, 86.3, 102.9, 4.1, 4.5, true),
    (32, 178.4, 197.4, 4.7, 3.2, true), (33, 87.7, 109.2, 4.6, 3.1, true), (33, 176.9, 195.6, 4.3, 3.0, false),
    (34, 89.9, 115.8, 5.0, 2.1, false), (34, 169.4, 193.6, 2.4, 3.0, false), (35, 95.9, 137.4, 4.6, 2.9, true),
    (35, 146.6, 189.8, 3.0, 3.9, true), (36, 100.4, 184.7, 3.5, 3.6, false), (37, 105.0, 179.2, 2.1, 3.6, false),
    (38, 117.9, 167.4, 3.4, 4.9, true), (44, 112.8, 123.9, 2.2, 4.1, false), (44, 178.8, 195.2, 4.1, 2.3, false),
    (45, 103.0, 125.6, 3.9, 4.7, true), (45, 174.8, 196.0, 2.9, 4.9, false), (46, 96.8, 125.2, 2.3, 2.7, false),
    (46, 171.1, 194.0, 2.3, 3.0, false), (47, 93.7, 124.4, 2.6, 2.5, false), (47, 166.6, 195.7, 2.2, 4.6, false),
    (48, 90.7, 111.7, 3.6, 2.6, false), (48, 161.4, 193.8, 3.4, 4.5, false), (49, 87.5, 105.7, 2.3, 2.6, false),
    (49, 159.5, 195.3, 2.7, 3.1, false), (50, 87.9, 104.8, 4.3, 2.3, false), (50, 153.6, 175.3, 3.5, 4.7, false),
    (50, 181.0, 193.6, 4.7, 4.6, false), (51, 87.5, 102.8, 3.4, 4.7, true), (51, 148.3, 169.7, 2.8, 4.1, true),
    (51, 178.3, 195.3, 4.7, 2.8, false), (52, 86.5, 103.5, 2.9, 4.9, false), (52, 145.9, 166.6, 2.1, 2.2, true),
    (52, 179.5, 194.9, 2.7, 2.4, false), (53, 87.4, 103.5, 3.1, 4.4, true), (53, 139.5, 162.7, 3.7, 4.0, true),
    (53, 178.2, 195.3, 4.2, 3.0, true), (54, 88.0, 107.9, 2.5, 3.6, false), (54, 136.3, 157.5, 3.1, 3.4, true),
    (54, 178.2, 193.8, 2.6, 3.4, true), (55, 91.4, 115.6, 4.6, 5.0, false), (55, 123.6, 154.0, 4.2, 3.2, true),
    (55, 180.7, 194.0, 4.0, 2.3, false), (56, 93.3, 149.1, 3.9, 2.9, false), (56, 179.0, 195.9, 2.1, 2.6, false),
    (57, 98.1, 142.9, 2.9, 4.3, false), (57, 180.0, 194.8, 2.7, 2.6, false), (58, 105.6, 134.4, 2.6, 3.2, true),
    (58, 178.2, 196.2, 2.6, 2.9, true), (65, 88.9, 104.1, 2.8, 4.2, false), (66, 88.7, 105.4, 3.6, 4.8, true),
    (67, 88.7, 104.6, 2.3, 2.2, false), (67, 185.1, 194.2, 2.7, 3.7, false), (68, 89.7, 104.8, 3.7, 4.9, true),
    (68, 174.9, 196.2, 4.6, 3.4, false), (69, 89.5, 104.3, 3.8, 3.1, true), (69, 165.1, 194.4, 3.9, 4.0, true),
    (70, 87.4, 103.8, 3.5, 2.8, false), (70, 156.3, 193.3, 2.8, 3.6, false), (71, 88.6, 105.9, 2.2, 3.7, false),
    (71, 146.2, 184.4, 3.5, 2.3, false), (72, 88.5, 104.0, 3.9, 4.2, true), (72, 136.7, 175.8, 4.9, 3.0, false),
    (73, 89.8, 103.6, 4.0, 3.4, false), (73, 127.2, 164.9, 3.1, 4.6, true), (74, 89.9, 105.9, 3.9, 3.3, false),
    (74, 119.2, 154.8, 4.4, 4.1, true), (75, 89.8, 104.9, 3.8, 2.4, true), (75, 109.2, 145.3, 3.3, 4.0, false),
    (76, 88.7, 136.4, 4.4, 2.1, false), (77, 89.1, 125.5, 5.0, 4.7, false), (78, 87.9, 117.4, 3.5, 4.7, false),
    (79, 89.8, 107.3, 2.9, 3.3, false),
];
pub fn on(day: jiff::civil::Date) -> bool {
    day.year() == 2027 && day.month() == 1 && day.day() <= 14
}

/// The lights' colour: the accent, or the theme's green where that's a grey.
fn light(t: &Theme) -> Color32 {
    let [r, g, b, _] = t.accent.to_array();
    match r.max(g).max(b) - r.min(g).min(b) {
        0..32 => t.pos,
        _ => t.accent,
    }
}

/// The lights' colour and a quiet grey in turn, for the icons of the card's points.
pub fn colour(t: &Theme, k: usize) -> Color32 {
    if k.is_multiple_of(2) { light(t) } else { t.text2 }
}

// ------------------------------------------------------------------- the lights

/// A number from 0 to 1 that's always the same for `a` and `b`.
fn hash(a: i32, b: i32) -> f32 {
    let h = (a.wrapping_mul(374_761_393) as u32).wrapping_add(b.wrapping_mul(668_265_263) as u32);
    let h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    (h ^ (h >> 16)) as f32 / u32::MAX as f32
}

/// Smooth noise from 0 to 1.
fn noise(x: f32, y: f32) -> f32 {
    let (i, j) = (x.floor(), y.floor());
    let (u, v) = (smooth(x - i), smooth(y - j));
    let (i, j) = (i as i32, j as i32);
    let row = |j| lerp(hash(i, j), hash(i + 1, j), u);
    lerp(row(j), row(j + 1), v)
}

/// The ray at `x`, `time` seconds in: how bright it is, and how far up it goes.
fn ray(x: f32, time: f32) -> (f32, f32) {
    // Three sizes of wave, each drifting at its own pace and slowly changing.
    let wave = |size: f32, from: f32, drift: f32, change: f32| {
        noise(
            (x + drift * time) * size + from,
            17.0 * (from / 40.0).floor() + change * time,
        )
    };
    let wide = wave(0.028, 40.55, 2.2, 0.035);
    let thin = wave(0.11, 80.7, 1.3, 0.05);
    let tall = wave(0.05, 120.6, 1.7, 0.04);
    let bright = 0.2 + 0.75 * wide.powf(1.6) + 0.55 * thin * thin * (0.4 + wide);
    (bright, 18.0 + 88.0 * tall.powf(1.3))
}

/// The colours from no light to full, over the card's own.
fn shades(t: &Theme) -> [Color32; 256] {
    let steps = match t.dark {
        true => [0.0, 0.09, 0.17, 0.27, 0.4, 0.56, 0.76, 1.0],
        false => [0.0, 0.1, 0.19, 0.3, 0.43, 0.58, 0.77, 1.0],
    };
    let (ground, light) = (t.popup(), light(t));
    std::array::from_fn(|n| {
        let at = n as f32 / 255.0 * 7.0;
        let k = (at as usize).min(6);
        lerp_color(ground, light, lerp(steps[k], steps[k + 1], at - k as f32))
    })
}

/// How far up the last candle's close is from where it stands.
fn tick(time: f32) -> f32 {
    let bump = |at: f32, wide: f32| {
        let d = ((time.rem_euclid(13.0) - at) / wide).abs().min(1.0);
        0.5 + 0.5 * (PI * d).cos()
    };
    5.0 * bump(4.4, 0.8) - 7.0 * bump(2.8, 0.8) - 5.0 * bump(8.6, 1.0)
}

// -------------------------------------------------------------------- the scene

/// The line's height at `x`.
fn height(line: &[(f32, f32)], x: f32) -> f32 {
    let i = line.partition_point(|p| p.0 <= x).clamp(1, line.len() - 1);
    let (a, b) = (line[i - 1], line[i]);
    lerp(a.1, b.1, ((x - a.0) / (b.0 - a.0).max(0.01)).clamp(0.0, 1.0))
}

/// Where everything goes at one size, in whole pixels of the screen.
struct Plan {
    /// Pixels a point.
    scale: f32,
    w: usize,
    h: usize,
    /// A cell of the lights with the gap after it, and that gap.
    cell: usize,
    gap: usize,
    /// How many cells of light each column has, down to the line.
    feet: Vec<usize>,
    /// From one candle to the next, its body, and its wick.
    pitch: usize,
    body: usize,
    wick: usize,
    /// Each numeral's left edge.
    starts: [usize; 4],
    /// The line's points.
    line: Vec<(f32, f32)>,
}

impl Plan {
    fn new(w: usize, scale: f32) -> Plan {
        let h = ((TALL * scale).round() as usize).max(1);
        // How much wider than the drawing it is.
        let k = w as f32 / (super::WIDE * scale);
        let px = |v: f32| ((v * scale).round() as usize).max(1);
        // Whole pixels from candle to candle, or some gaps would look wider.
        // What that leaves over goes between the numerals.
        let pitch = ((PITCH * scale * k.min(1.0) - 0.01).round() as usize).max(3);
        let starts = std::array::from_fn(|n| {
            let (first, last) = DIGITS[n];
            let room = (PITCH * scale * k - pitch as f32) * (last + 1 - first) as f32;
            (first as f32 * PITCH * scale * k + room * n as f32 / 3.0)
                .round()
                .max(0.0) as usize
        });
        let body = ((pitch as f32 * 0.68).round() as usize).max(1);
        // (Odd in an odd body, so it stands in the middle.)
        let wick = (px(0.9) + usize::from(px(0.9) % 2 != body % 2)).min(body);

        // The line goes along with the numerals.
        let mut knots = vec![(0.0, -0.5)];
        for (n, (first, last)) in DIGITS.into_iter().enumerate() {
            for c in [first, last] {
                let x = starts[n] + (c - first) * pitch;
                knots.push((x as f32 + pitch as f32 / 2.0, c as f32));
            }
        }
        knots.push((w as f32, RIDGE.len() as f32 - 0.5));
        let along = |col: f32| {
            let n = knots.iter().rposition(|k| k.1 <= col).unwrap_or(0).min(knots.len() - 2);
            let (a, b) = (knots[n], knots[n + 1]);
            lerp(a.0, b.0, (col - a.1) / (b.1 - a.1))
        };
        let last = RIDGE.len() - 1;
        let line: Vec<(f32, f32)> = std::iter::once((-0.5, 1.5 * RIDGE[0] - 0.5 * RIDGE[1]))
            .chain(RIDGE.into_iter().enumerate().map(|(c, y)| (c as f32, y)))
            .chain([(last as f32 + 0.5, 1.5 * RIDGE[last] - 0.5 * RIDGE[last - 1])])
            .map(|(c, y)| (along(c), y * scale))
            .collect();

        let cell = ((CELL * scale).round() as usize).max(2);
        let feet = (0..w.div_ceil(cell))
            .map(|n| {
                let y = height(&line, (n as f32 + 0.5) * cell as f32);
                ((y - 3.0 * scale) / cell as f32).ceil().max(0.0) as usize
            })
            .collect();
        Plan {
            scale,
            w,
            h,
            cell,
            gap: px(0.6),
            feet,
            pitch,
            body,
            wick,
            starts,
            line,
        }
    }

    /// The lights, a pixel for each cell.
    fn lights(&self, shades: &[Color32; 256], time: f32) -> ColorImage {
        let (wide, tall) = (self.feet.len(), self.feet.iter().copied().max().unwrap_or(0).max(1));
        let mut img = ColorImage::filled([wide, tall], shades[0]);
        // A cell's size in points.
        let cell = self.cell as f32 / self.scale;
        let spread = super::WIDE * self.scale / self.w as f32;
        for (n, &foot) in self.feet.iter().enumerate() {
            let (bright, long) = ray((n as f32 + 0.5) * cell * spread, time);
            let bright = bright + 0.14 * hash(n as i32, 5);
            // Brightest along the line, and out before the top.
            let (mut far, mut rim) = (1.0, 0.5 * (0.3 + bright));
            let (less, rim_less) = ((-cell / long).exp(), (-cell / 5.0).exp());
            for row in (0..foot).rev() {
                let grain = 0.88 + 0.24 * hash(n as i32, row as i32 + 900);
                let sky = smooth((row as f32 + 0.5) * cell / 52.0);
                let v = (bright * far * grain + rim) * 1.2 * sky;
                img.pixels[row * wide + n] = shades[(v * 8.3 / 7.0 * 255.0).min(255.0) as usize];
                far *= less;
                rim *= rim_less;
            }
        }
        img
    }

    /// What stands still: the gaps between the cells, the line and the candles.
    fn still(&self, t: &Theme) -> Option<ColorImage> {
        let mut pm = tiny_skia::Pixmap::new(self.w as u32, self.h as u32)?;
        let ground = t.popup().to_array();
        for (i, p) in pm.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % self.w, i / self.w);
            if x % self.cell + self.gap >= self.cell || y % self.cell + self.gap >= self.cell {
                *p = ground;
            }
        }
        let mut line = tiny_skia::PathBuilder::new();
        line.move_to(self.line[0].0, self.line[0].1);
        for (x, y) in &self.line[1..] {
            line.line_to(*x, *y);
        }
        let stroke = tiny_skia::Stroke {
            width: 1.2 * self.scale,
            line_join: tiny_skia::LineJoin::Round,
            ..Default::default()
        };
        let flat = tiny_skia::Transform::identity();
        pm.stroke_path(&line.finish()?, &paint(t.text), &stroke, flat, None);
        let last = CANDLES.len() - 1;
        for c in 0..last {
            self.candle(&mut pm, t, c);
        }
        Some(ColorImage::from_rgba_premultiplied([self.w, self.h], pm.data()))
    }

    /// One candle's place: its body and both wicks (x, y, width, height).
    fn places(&self, c: usize, up: f32) -> [[f32; 4]; 3] {
        let (col, top, bottom, over, under, _) = CANDLES[c];
        let n = DIGITS.iter().rposition(|d| d.0 <= col).unwrap_or(0);
        let x = self.starts[n] + (col - DIGITS[n].0) * self.pitch + (self.pitch - self.body) / 2;
        let px = |v: f32| (v * self.scale).round();
        let (top, bottom, high, low) = (px(top), px(bottom - up), px(top - over), px(bottom - up + under));
        let (x, body, wick) = (x as f32, self.body as f32, self.wick as f32);
        let mid = x + (body - wick) / 2.0;
        [
            [x, top, body, bottom - top],
            [mid, high, wick, top - high],
            [mid, bottom, wick, low - bottom],
        ]
    }

    /// A candle's colours, body and wick: the lower it stands, the less light
    /// reaches it.
    fn inks(&self, t: &Theme, c: usize) -> (Color32, Color32) {
        let (col, top, ..) = CANDLES[c];
        let low = ((top - 90.0) / 105.0).clamp(0.0, 1.0);
        let (ink, full, less) = match (col >= DIGITS[3].0, t.dark) {
            (true, true) => (light(t), 1.0, 0.2),
            (true, false) => (light(t), 1.0, 0.08),
            (false, true) => (t.text, 1.0, 0.3),
            (false, false) => (t.text, 0.97, 0.14),
        };
        let body = lerp_color(t.popup(), ink, full - less * low);
        // A wick that had to be wider than it should is as much paler.
        let thin = (0.9 * self.scale / self.wick as f32).min(1.0);
        (body, lerp_color(t.popup(), body, thin))
    }

    fn candle(&self, pm: &mut tiny_skia::Pixmap, t: &Theme, c: usize) {
        let [body, over, under] = self.places(c, 0.0);
        let (ink, wick) = self.inks(t, c);
        let mut fill = |[x, y, w, h]: [f32; 4], r: f32, ink: Color32| {
            let flat = tiny_skia::Transform::identity();
            if let Some(path) = rounded(x, y, w, h, r) {
                pm.fill_path(&path, &paint(ink), tiny_skia::FillRule::Winding, flat, None);
            }
        };
        fill(over, 0.0, wick);
        fill(under, 0.0, wick);
        fill(body, 0.9 * self.scale, ink);
        if CANDLES[c].5 {
            let [x, y, w, h] = body;
            let e = (0.9 * self.scale).round().max(1.0);
            fill([x + e, y + e, w - 2.0 * e, h - 2.0 * e], 0.0, t.popup());
        }
    }
}

fn paint(c: Color32) -> tiny_skia::Paint<'static> {
    let mut p = tiny_skia::Paint::default();
    p.set_color_rgba8(c.r(), c.g(), c.b(), 255);
    p
}

/// A rectangle with its corners cut round, or nothing when it has no size.
fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let rect = tiny_skia::Rect::from_xywh(x, y, w, h)?;
    let r = r.min(w / 2.0).min(h / 2.0);
    if w <= 0.0 || h <= 0.0 || r < 0.5 {
        return (w > 0.0 && h > 0.0).then(|| tiny_skia::PathBuilder::from_rect(rect));
    }
    let (a, b) = (x + w, y + h);
    let mut p = tiny_skia::PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(a - r, y);
    p.quad_to(a, y, a, y + r);
    p.line_to(a, b - r);
    p.quad_to(a, b, a - r, b);
    p.line_to(x + r, b);
    p.quad_to(x, b, x, b - r);
    p.line_to(x, y + r);
    p.quad_to(x, y, x + r, y);
    p.close();
    p.finish()
}

/// What it was drawn for: pixels across, scale, and the theme's colours.
type Of = (usize, f32, bool, [Color32; 4]);

/// The scene as drawn on an open card.
pub struct Drawn {
    of: Of,
    plan: Plan,
    shades: [Color32; 256],
    still: TextureHandle,
    lights: TextureHandle,
    /// The time the lights are at.
    at: f32,
}

/// The scene in `rect`, whose top corners are `radius`.
pub fn show(drawn: &mut Option<Drawn>, ui: &Ui, t: &Theme, rect: Rect, radius: u8, time: f32) {
    let ctx = ui.ctx();
    let scale = ctx.pixels_per_point();
    // On the screen's own pixels, wherever the dialog is.
    let snap = |v: f32| (v * scale).round() / scale;
    let (left, top) = (snap(rect.left()), snap(rect.top()));
    let w = ((snap(rect.right()) - left) * scale).round().max(1.0) as usize;
    let of = (w, scale, t.dark, [t.popup(), t.text, light(t), t.text2]);
    if drawn.as_ref().is_none_or(|d| d.of != of) {
        let (plan, shades) = (Plan::new(w, scale), shades(t));
        *drawn = plan.still(t).map(|still| Drawn {
            of,
            still: ctx.load_texture("newyear", still, TextureOptions::NEAREST),
            lights: ctx.load_texture("newyear-lights", plan.lights(&shades, time), TextureOptions::NEAREST),
            plan,
            shades,
            at: time,
        });
    }
    let Some(d) = drawn else { return };
    if d.at != time {
        d.lights.set(d.plan.lights(&d.shades, time), TextureOptions::NEAREST);
        d.at = time;
    }
    let corners = CornerRadius {
        nw: radius,
        ne: radius,
        sw: 0,
        se: 0,
    };
    let p = ui.painter();
    let part = |h: usize| Rect::from_min_size(pos2(left, top), vec2(w as f32, h as f32) / scale);
    let image =
        |tex: &TextureHandle| egui::Image::new(egui::load::SizedTexture::from_handle(tex)).corner_radius(corners);
    // The card's colour, without the dialog's glow under it.
    p.rect_filled(part(d.plan.h), corners, t.popup());
    let [across, down] = d.lights.size();
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(w as f32 / (across * d.plan.cell) as f32, 1.0));
    image(&d.lights).uv(uv).paint_at(ui, part(down * d.plan.cell));
    image(&d.still).paint_at(ui, part(d.plan.h));

    let last = CANDLES.len() - 1;
    let (ink, wick) = d.plan.inks(t, last);
    for (n, [x, y, w, h]) in d.plan.places(last, tick(time)).into_iter().enumerate() {
        let r = Rect::from_min_size(pos2(left + x / scale, top + y / scale), vec2(w, h) / scale);
        p.rect_filled(r, if n == 0 { 0.9 } else { 0.0 }, if n == 0 { ink } else { wick });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::THEMES;

    /// The lights go over smoothly from frame to frame, for people a flash can
    /// hurt and everyone else, however long the card stays open.
    #[test]
    fn the_lights_never_jump() {
        let plan = Plan::new(504, 1.0);
        for t in [THEMES[0], THEMES[1]] {
            let shades = shades(&t);
            for from in [0.0, 4321.0] {
                let mut was = plan.lights(&shades, from);
                let first = was.clone();
                for n in 1..=600 {
                    let now = plan.lights(&shades, from + n as f32 / 30.0);
                    let most = (was.pixels.iter().zip(&now.pixels))
                        .flat_map(|(a, b)| (0..3).map(|i| a[i].abs_diff(b[i])))
                        .max();
                    assert!(most <= Some(8), "{} {from} {n}: {most:?}", t.name);
                    was = now;
                }
                assert_ne!(first.pixels, was.pixels);
            }
        }
        // Nor does the candle, over its whole round.
        let steps = (0..=400).map(|n| tick(n as f32 / 30.0)).collect::<Vec<_>>();
        assert!(steps.windows(2).all(|w| (w[1] - w[0]).abs() < 0.6));
    }

    #[test]
    fn the_numerals_stand_clear_of_the_line_at_every_scale() {
        for scale in [1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
            let plan = Plan::new((super::super::WIDE * scale).round() as usize, scale);
            for c in 0..CANDLES.len() {
                let [[x, _, w, h], over, under] = plan.places(c, 0.0);
                assert!(h >= 1.0 && x + w < plan.w as f32, "{scale} {c}");
                assert!(under[1] + under[3] < plan.h as f32);
                for x in [over[0], over[0] + over[2]] {
                    assert!(height(&plan.line, x) + 0.6 * scale < over[1], "{scale} {c}");
                }
            }
            for (n, foot) in plan.feet.iter().enumerate() {
                let line = height(&plan.line, (n as f32 + 0.5) * plan.cell as f32);
                assert!((foot * plan.cell) as f32 <= line + 0.5, "{scale} {n}");
            }
        }
    }
}
