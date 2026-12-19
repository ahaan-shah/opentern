//! A bar's volume footprint: what was bought and sold at each price inside
//! it, and what's read off it (point of control, value area, imbalances).
//! `opentern-data` fills them from the exchanges' trades.

/// One price row of a bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    /// Which row: it runs from `at * size` to `(at + 1) * size`.
    pub at: i64,
    pub buy: f64,
    pub sell: f64,
}

impl Row {
    pub fn total(&self) -> f64 {
        self.buy + self.sell
    }

    pub fn delta(&self) -> f64 {
        self.buy - self.sell
    }
}

/// One bar's rows that traded, lowest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Footprint {
    pub rows: Vec<Row>,
}

/// The most rows a bar is given with the empty ones filled in.
const MAX_ROWS: i64 = 20_000;

impl Footprint {
    pub fn buy(&self) -> f64 {
        self.rows.iter().fold(0.0, |a, r| a + r.buy)
    }

    pub fn sell(&self) -> f64 {
        self.rows.iter().fold(0.0, |a, r| a + r.sell)
    }

    /// Every row from the lowest to the highest, ones nothing traded in
    /// included.
    pub fn filled(&self) -> Footprint {
        let (Some(a), Some(z)) = (self.rows.first(), self.rows.last()) else {
            return Footprint::default();
        };
        if z.at - a.at >= MAX_ROWS {
            return self.clone();
        }
        let mut rows: Vec<Row> = (a.at..=z.at)
            .map(|at| Row {
                at,
                buy: 0.0,
                sell: 0.0,
            })
            .collect();
        for r in &self.rows {
            rows[(r.at - a.at) as usize] = *r;
        }
        Footprint { rows }
    }

    /// The row with the most volume (the point of control).
    pub fn poc(&self) -> Option<usize> {
        let mut best: Option<usize> = None;
        for (i, r) in self.rows.iter().enumerate() {
            if best.is_none_or(|b| r.total() > self.rows[b].total()) {
                best = Some(i);
            }
        }
        best
    }

    /// The value area's lowest and highest row: from the point of control
    /// out, the busier neighbour first, until it holds `percent` of the
    /// volume.
    pub fn value_area(&self, percent: f64) -> Option<(usize, usize)> {
        let poc = self.poc()?;
        let all: f64 = self.rows.iter().map(Row::total).sum();
        let want = all * (percent / 100.0).clamp(0.0, 1.0);
        let (mut lo, mut hi) = (poc, poc);
        let mut held = self.rows[poc].total();
        while held < want && (lo > 0 || hi + 1 < self.rows.len()) {
            let below = lo.checked_sub(1).map_or(-1.0, |i| self.rows[i].total());
            let above = self.rows.get(hi + 1).map_or(-1.0, Row::total);
            if above >= below {
                hi += 1;
                held += above;
            } else {
                lo -= 1;
                held += below;
            }
        }
        Some((lo, hi))
    }

    /// A buy imbalance: bought here beats sold a row below by `percent`
    /// (300: more than three times it).
    pub fn buy_imbalance(&self, i: usize, percent: f64) -> bool {
        let (Some(r), Some(b)) = (self.rows.get(i), i.checked_sub(1).and_then(|k| self.rows.get(k))) else {
            return false;
        };
        b.at + 1 == r.at && r.buy > b.sell * percent / 100.0
    }

    /// A sell imbalance: sold here beats bought a row above by `percent`.
    pub fn sell_imbalance(&self, i: usize, percent: f64) -> bool {
        let (Some(r), Some(a)) = (self.rows.get(i), self.rows.get(i + 1)) else {
            return false;
        };
        r.at + 1 == a.at && r.sell > a.buy * percent / 100.0
    }
}

/// A price by its place on a grid of `tick`s, without the last digits'
/// noise (3 × 0.1 is 0.3).
pub fn price_at(tick: f64, n: i64) -> f64 {
    let per = (1.0 / tick).round();
    if per >= 1.0 && (per * tick - 1.0).abs() < 1e-9 {
        n as f64 / per
    } else {
        n as f64 * tick
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(at: i64, buy: f64, sell: f64) -> Row {
        Row { at, buy, sell }
    }

    #[test]
    fn the_numbers_of_a_bar() {
        let f = Footprint {
            rows: vec![row(10, 1.0, 5.0), row(11, 16.0, 2.0), row(13, 4.0, 4.0)],
        };
        assert_eq!((f.buy(), f.sell()), (21.0, 11.0));
        assert_eq!(f.poc(), Some(1));
        let all = f.filled();
        assert_eq!(all.rows.iter().map(|r| r.at).collect::<Vec<_>>(), [10, 11, 12, 13]);
        // 16 bought against 5 sold a row below: over three times it.
        assert!(all.buy_imbalance(1, 300.0) && !all.buy_imbalance(1, 320.0));
        // Nothing traded a row below or above counts as zero.
        assert!(all.buy_imbalance(3, 300.0) && all.sell_imbalance(1, 300.0));
        assert!(!all.buy_imbalance(0, 300.0) && !all.sell_imbalance(3, 300.0));
        // 18 of 32 is over half; 70% takes the empty row above, then below.
        assert_eq!(all.value_area(50.0), Some((1, 1)));
        assert_eq!(all.value_area(70.0), Some((0, 1)));
        assert_eq!(all.value_area(100.0), Some((0, 3)));
        assert_eq!(Footprint::default().value_area(70.0), None);
    }

    #[test]
    fn prices_land_on_the_tick() {
        assert_eq!(price_at(0.1, 3), 0.3);
        assert_eq!(price_at(0.05, 1), 0.05);
        assert_eq!(price_at(25.0, 4), 100.0);
    }
}
