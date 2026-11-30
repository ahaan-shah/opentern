//! What the Order flow tabs show, worked out from a feed snapshot:
//! price grouping, the ladder's rows, and how numbers read.
//!
//! Grouping keeps the two sides apart: a bid belongs to the row at or
//! below it, an ask to the row at or above it, so the best bid and best ask
//! never share a row. Trades follow the side they took: a buyer lifted an
//! ask (rounded up), a seller hit a bid (rounded down).

use opentern_data::book::{Side, Snapshot, price_of};

/// A price grid: rows `k` ticks apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub tick: f64,
    pub k: i64,
}

impl Grid {
    pub fn new(tick: f64, group: f64) -> Grid {
        let tick = if tick > 0.0 && tick.is_finite() { tick } else { 0.01 };
        Grid {
            tick,
            k: ((group / tick).round() as i64).max(1),
        }
    }

    pub fn group(&self) -> f64 {
        self.k as f64 * self.tick
    }

    fn ticks(&self, p: f64) -> i64 {
        (p / self.tick).round() as i64
    }

    /// The row a bid at `p` belongs to (rounded down).
    pub fn bid_row(&self, p: f64) -> i64 {
        self.ticks(p).div_euclid(self.k) * self.k
    }

    /// The row an ask at `p` belongs to (rounded up).
    pub fn ask_row(&self, p: f64) -> i64 {
        -(-self.ticks(p)).div_euclid(self.k) * self.k
    }

    pub fn price(&self, row: i64) -> f64 {
        row as f64 * self.tick
    }
}

/// Grouping choices for a symbol: 1, 2, 5 × powers of ten of the tick,
/// from about a ten-millionth of the price (finer is noise) up to about
/// 1% of it, at most ten.
pub fn group_choices(tick: f64, price: f64) -> Vec<f64> {
    let tick = if tick > 0.0 { tick } else { 0.01 };
    let (low, top) = if price > 0.0 {
        (price * 1e-7, price * 0.01)
    } else {
        (0.0, tick * 1000.0)
    };
    let mut out = Vec::new();
    let mut p = 1.0;
    'outer: for _ in 0..24 {
        for m in [1.0, 2.0, 5.0] {
            // Rounded, so 0.001 × 20 reads 0.02 (not 0.020000000000000004).
            let g = (tick * m * p * 1e10).round() / 1e10;
            if g > top && !out.is_empty() {
                break 'outer;
            }
            if g >= low || g >= top {
                out.push(g);
            }
        }
        p *= 10.0;
    }
    out.truncate(10);
    if out.is_empty() {
        out.push(tick);
    }
    out
}

/// The grouping to start with: rows about 0.003% of the price apart.
pub fn default_group(tick: f64, price: f64) -> f64 {
    let c = group_choices(tick, price);
    c.iter()
        .copied()
        .find(|g| *g >= price * 3e-5)
        .unwrap_or_else(|| c.last().copied().unwrap_or(tick))
}

/// One ladder row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub row: i64,
    pub price: f64,
    pub bid: f64,
    pub ask: f64,
    /// Running totals from the best price out.
    pub bid_total: f64,
    pub ask_total: f64,
    /// Net change in the waiting amount over the window.
    pub bid_change: f64,
    pub ask_change: f64,
    /// Traded here since the snapshot's `since`.
    pub bought: f64,
    pub sold: f64,
    /// Traded here over the window.
    pub win_bought: f64,
    pub win_sold: f64,
}

/// `n` rows from `top` down.
pub fn ladder(s: &Snapshot, g: Grid, top: i64, n: usize, window: i64) -> Vec<Row> {
    let mut rows: Vec<Row> = (0..n as i64)
        .map(|i| {
            let row = top - i * g.k;
            Row {
                row,
                price: g.price(row),
                ..Row::default()
            }
        })
        .collect();
    if rows.is_empty() {
        return rows;
    }
    let bottom = top - (n as i64 - 1) * g.k;
    let at = |row: i64| -> Option<usize> { (row <= top && row >= bottom).then(|| ((top - row) / g.k) as usize) };
    let mut cum = 0.0;
    for (p, q) in &s.bids {
        let r = g.bid_row(*p);
        if r < bottom {
            break;
        }
        cum += q;
        if let Some(i) = at(r) {
            rows[i].bid += q;
            rows[i].bid_total = cum;
        }
    }
    let mut cum = 0.0;
    for (p, q) in &s.asks {
        let r = g.ask_row(*p);
        if r > top {
            break;
        }
        cum += q;
        if let Some(i) = at(r) {
            rows[i].ask += q;
            rows[i].ask_total = cum;
        }
    }
    let now = s.slices.last().map_or(0, |x| x.sec);
    let book_from = s.book_since.div_euclid(1000);
    for sl in s.slices.iter().filter(|x| x.sec > now - window) {
        if sl.sec >= book_from {
            for ((bid, bits), d) in &sl.book {
                let p = price_of(*bits);
                let r = if *bid { g.bid_row(p) } else { g.ask_row(p) };
                if let Some(i) = at(r) {
                    if *bid {
                        rows[i].bid_change += d;
                    } else {
                        rows[i].ask_change += d;
                    }
                }
            }
        }
        for ((bits, side), q) in &sl.trades {
            let p = price_of(*bits);
            match side {
                Some(Side::Buy) => {
                    if let Some(i) = at(g.ask_row(p)) {
                        rows[i].win_bought += q;
                    }
                }
                Some(Side::Sell) => {
                    if let Some(i) = at(g.bid_row(p)) {
                        rows[i].win_sold += q;
                    }
                }
                None => {}
            }
        }
    }
    for (bits, t) in s.traded.iter() {
        let p = price_of(*bits);
        if t.bought > 0.0
            && let Some(i) = at(g.ask_row(p))
        {
            rows[i].bought += t.bought;
        }
        if t.sold > 0.0
            && let Some(i) = at(g.bid_row(p))
        {
            rows[i].sold += t.sold;
        }
    }
    rows
}

/// The Book tab: the best `n` grouped levels each side, (price, amount,
/// running total), best first.
/// (price, amount, running total).
pub type Level = (f64, f64, f64);

pub fn levels(s: &Snapshot, g: Grid, n: usize) -> (Vec<Level>, Vec<Level>) {
    let group = |side: &[(f64, f64)], bid: bool| {
        let mut out: Vec<(i64, f64, f64)> = Vec::new();
        let mut cum = 0.0;
        for (p, q) in side {
            let r = if bid { g.bid_row(*p) } else { g.ask_row(*p) };
            cum += q;
            match out.last_mut() {
                Some(last) if last.0 == r => {
                    last.1 += q;
                    last.2 = cum;
                }
                _ => {
                    if out.len() == n {
                        break;
                    }
                    out.push((r, *q, cum));
                }
            }
        }
        out.into_iter().map(|(r, q, c)| (g.price(r), q, c)).collect::<Vec<_>>()
    };
    (group(&s.bids, true), group(&s.asks, false))
}

/// An amount as it reads: never "0" for something there, blank for
/// nothing. 0.004 → "0.004", 0.0004 → "<0.001", 1234.5 → "1235",
/// 152340 → "152K".
pub fn amount(v: f64) -> String {
    let a = v.abs();
    if a.is_nan() || a <= 0.0 || !a.is_finite() {
        return String::new();
    }
    if a < 0.001 {
        return "<0.001".into();
    }
    if a >= 100_000.0 {
        return crate::format::compact(a);
    }
    let d = if a >= 1000.0 {
        0
    } else if a >= 100.0 {
        1
    } else if a >= 1.0 {
        2
    } else {
        3
    };
    format!("{a:.d$}")
}

/// A change with its sign: "+1.05", "−0.30", "+<0.001"; blank for none.
pub fn signed(v: f64) -> String {
    let s = amount(v);
    if s.is_empty() {
        return s;
    }
    format!("{}{s}", if v > 0.0 { "+" } else { "−" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentern_data::book::{Slice, Status, Traded};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn snap(bids: &[(f64, f64)], asks: &[(f64, f64)]) -> Snapshot {
        Snapshot {
            status: Status::Live,
            bids: bids.to_vec(),
            asks: asks.to_vec(),
            last: None,
            slices: vec![Arc::new(Slice {
                sec: 1000,
                ..Slice::default()
            })],
            traded: Arc::default(),
            since: 0,
            book_since: 0,
            heard: 0,
            version: 1,
            resyncs: 0,
            resync_why: "",
            sides: (0, 0),
        }
    }

    #[test]
    fn bids_round_down_and_asks_up() {
        let g = Grid::new(0.01, 5.0);
        assert_eq!(g.k, 500);
        assert_eq!(g.price(g.bid_row(59_492.86)), 59_490.0);
        assert_eq!(g.price(g.ask_row(59_492.87)), 59_495.0);
        // On the line, both stay.
        assert_eq!(g.price(g.bid_row(59_490.0)), 59_490.0);
        assert_eq!(g.price(g.ask_row(59_495.0)), 59_495.0);
        // Below zero ticks still round the right way.
        let g1 = Grid::new(1.0, 10.0);
        assert_eq!(g1.bid_row(-3.0), -10);
        assert_eq!(g1.ask_row(-3.0), 0);
    }

    #[test]
    fn choices_follow_the_tick() {
        let c = group_choices(0.01, 60_000.0);
        assert_eq!(c[..4], [0.01, 0.02, 0.05, 0.1]);
        assert!(c.iter().all(|g| *g <= 600.0));
        assert!(c.len() <= 10);
        assert_eq!(default_group(0.01, 60_000.0), 2.0);
        assert_eq!(group_choices(1.0, 0.0)[0], 1.0);
        // A finer tick than the price needs starts where it matters.
        let c = group_choices(0.001, 68_201.0);
        assert_eq!(c[0], 0.01);
        assert!(c.contains(&2.0));
    }

    #[test]
    fn rows_add_up_grouped_levels_and_totals() {
        let s = snap(
            &[(59_492.86, 1.0), (59_491.0, 0.5), (59_489.99, 2.0), (59_480.0, 4.0)],
            &[(59_492.87, 0.25), (59_495.0, 0.75), (59_500.5, 3.0)],
        );
        let g = Grid::new(0.01, 5.0);
        let top = g.ask_row(59_505.0);
        let rows = ladder(&s, g, top, 6, 30);
        let by = |p: f64| rows.iter().find(|r| r.price == p).unwrap();
        assert_eq!(by(59_495.0).ask, 1.0, "59492.87 and 59495 round up to 59495");
        assert_eq!(by(59_495.0).ask_total, 1.0);
        assert_eq!(by(59_505.0).ask, 3.0);
        assert_eq!(by(59_505.0).ask_total, 4.0);
        assert_eq!(by(59_490.0).bid, 1.5, "59492.86 and 59491 round down to 59490");
        assert_eq!(by(59_485.0).bid, 2.0);
        assert_eq!(by(59_485.0).bid_total, 3.5);
        assert_eq!(by(59_490.0).ask, 0.0, "the sides never share a row here");
    }

    #[test]
    fn changes_count_over_the_window_and_after_a_resync() {
        let mut s = snap(&[(100.0, 1.0)], &[(101.0, 1.0)]);
        let slice = |sec: i64, d: f64| {
            let mut book = HashMap::new();
            book.insert((true, 100f64.to_bits()), d);
            Arc::new(Slice {
                sec,
                book,
                trades: HashMap::new(),
            })
        };
        s.slices = vec![slice(990, 5.0), slice(997, -1.0), slice(999, 0.5), slice(1000, 0.25)];
        let g = Grid::new(1.0, 1.0);
        let row = |s: &Snapshot, w| ladder(s, g, 101, 2, w)[1].bid_change;
        assert_eq!(row(&s, 5), -0.25, "the last 5 seconds: 997..1000");
        assert_eq!(row(&s, 30), 4.75);
        // A resync at second 998: changes before it can't be compared.
        s.book_since = 998_500;
        assert_eq!(row(&s, 30), 0.75);
    }

    #[test]
    fn trades_land_on_the_side_they_took() {
        let mut s = snap(&[(99.0, 1.0)], &[(101.0, 1.0)]);
        let mut traded = HashMap::new();
        traded.insert(
            100.4f64.to_bits(),
            Traded {
                bought: 0.5,
                sold: 0.004,
            },
        );
        s.traded = Arc::new(traded);
        let mut trades = HashMap::new();
        trades.insert((100.4f64.to_bits(), Some(Side::Buy)), 0.2);
        trades.insert((100.4f64.to_bits(), None), 9.0);
        s.slices = vec![Arc::new(Slice {
            sec: 1000,
            book: HashMap::new(),
            trades,
        })];
        let g = Grid::new(0.1, 1.0);
        let rows = ladder(&s, g, g.ask_row(102.0), 4, 30);
        let by = |p: f64| rows.iter().find(|r| (r.price - p).abs() < 1e-9).unwrap();
        assert_eq!(by(101.0).bought, 0.5, "bought rounds up");
        assert_eq!(by(100.0).sold, 0.004, "sold rounds down");
        assert_eq!(by(101.0).win_bought, 0.2);
        assert_eq!(
            rows.iter().map(|r| r.win_sold).sum::<f64>(),
            0.0,
            "no side, not counted"
        );
    }

    #[test]
    fn book_levels_group_and_stop_at_n() {
        let s = snap(
            &[(99.9, 1.0), (99.1, 1.0), (98.5, 2.0), (97.0, 1.0)],
            &[(100.1, 0.5), (100.9, 0.5), (101.2, 1.0)],
        );
        let (bids, asks) = levels(&s, Grid::new(0.1, 1.0), 2);
        assert_eq!(bids, vec![(99.0, 2.0, 2.0), (98.0, 2.0, 4.0)]);
        assert_eq!(asks, vec![(101.0, 1.0, 1.0), (102.0, 1.0, 2.0)]);
    }

    #[test]
    fn amounts_read_plainly() {
        assert_eq!(amount(0.0), "");
        assert_eq!(amount(0.004), "0.004");
        assert_eq!(amount(0.0004), "<0.001");
        assert_eq!(amount(1.0), "1.00");
        assert_eq!(amount(152.25), "152.2");
        assert_eq!(amount(1234.6), "1235");
        assert_eq!(amount(152_340.0), "152.34K");
        assert_eq!(signed(-0.3), "−0.300");
        assert_eq!(signed(0.0002), "+<0.001");
        assert_eq!(signed(0.0), "");
        assert_eq!(amount(f64::NAN), "");
    }
}
