//! `request.footprint` and the `footprint` and `volume_row` types. The app
//! fills [`crate::Prints`] from the exchange's own trades; where there are
//! none the request is `na`, as on TradingView.

use super::{NatDef, arg, d, num};
use crate::heap::Obj;
use crate::run::{G, bar_closes};
use crate::value::V;
use opentern_core::footprint::{Footprint, Row, price_at};
use std::sync::Arc;

type R = Result<V, String>;

/// A bar's footprint as a script asked for it. Its rows share it.
#[derive(Clone, Debug)]
pub(crate) struct Print {
    /// Every row from the lowest to the highest.
    of: Footprint,
    tick: f64,
    ticks: i64,
    value_area: f64,
    imbalance: f64,
}

impl Print {
    fn price(&self, at: i64) -> f64 {
        price_at(self.tick, at * self.ticks)
    }
}

/// What's said when a script reads a footprint that isn't there.
pub(crate) fn none_here(g: &G, name: &str) -> String {
    match g.no_print {
        Some(crate::NoPrints::Loading) => "The footprint data is still loading.".into(),
        Some(crate::NoPrints::Interval) => "Footprints need an interval from 1 minute to 1 day.".into(),
        Some(crate::NoPrints::Unsupported) => "Footprint data isn't available for this symbol.".into(),
        None => format!("{name}() needs a footprint, and this bar has none: check it with na() first."),
    }
}

fn request(g: &mut G, a: &[V]) -> R {
    let ticks = match arg(a, 0).i() {
        Some(n) if n > 0 => n.min(u32::MAX as i64),
        _ => return Err("request.footprint() needs ticks_per_row, a whole number above 0.".into()),
    };
    let percent = |k: usize, or: f64| match num(a, k) {
        x if x.is_nan() => or,
        x => x,
    };
    let (value_area, imbalance) = (percent(1, 70.0), percent(2, 300.0));
    // The trades are the whole bar's: not known inside it, in a replay.
    if g.forming && g.now.is_some() {
        return Ok(V::Na);
    }
    let want = crate::PrintKey {
        symbol: g.env.tickerid.clone(),
        tf: g.tf,
        ticks: ticks as u32,
    };
    let bar = g.bar();
    let end = bar_closes(g.tf, bar.time, &g.tz, g.market, g.extended);
    let (found, why, tick) = {
        let store = g.env.prints.read().unwrap_or_else(|e| e.into_inner());
        match store.get(&want) {
            Some(p) => (p.bars.get(&bar.time).cloned(), p.none, p.tick),
            None => (None, Some(crate::NoPrints::Loading), 0.0),
        }
    };
    let k = match g.prints.iter().position(|w| w.key == want) {
        Some(k) => k,
        None => {
            g.prints.push(crate::PrintWant {
                key: want,
                bars: Vec::new(),
            });
            g.prints.len() - 1
        }
    };
    let bars = &mut g.prints[k].bars;
    match bars.last_mut() {
        Some(b) if b.0.time == bar.time => *b = (bar, end),
        _ => bars.push((bar, end)),
    }
    if bars.len() > 4_000 {
        bars.drain(..1_000);
    }
    g.no_print = why;
    let Some(f) = found else { return Ok(V::Na) };
    let p = Print {
        of: f.filled(),
        tick: if tick > 0.0 { tick } else { g.env.mintick },
        ticks,
        value_area,
        imbalance,
    };
    Ok(V::Ref(g.heap.alloc(Obj::Footprint(Arc::new(p)))))
}

fn print(g: &G, a: &[V], name: &str) -> Result<Arc<Print>, String> {
    match arg(a, 0) {
        V::Ref(r) => match g.heap.get(*r) {
            Some(Obj::Footprint(p)) => Ok(p.clone()),
            _ => Err(format!("{name}() needs a footprint.")),
        },
        _ => Err(none_here(g, name)),
    }
}

fn row(g: &G, a: &[V], name: &str) -> Result<(Arc<Print>, usize), String> {
    match arg(a, 0) {
        V::Ref(r) => match g.heap.get(*r) {
            Some(Obj::VolumeRow(p, i)) => Ok((p.clone(), *i)),
            _ => Err(format!("{name}() needs a volume_row.")),
        },
        _ => Err(none_here(g, name)),
    }
}

/// One of a footprint's rows, or na when it has none.
fn give(g: &mut G, p: Arc<Print>, i: Option<usize>) -> R {
    Ok(match i.filter(|i| *i < p.of.rows.len()) {
        Some(i) => V::Ref(g.heap.alloc(Obj::VolumeRow(p, i))),
        None => V::Na,
    })
}

fn of_row(g: &G, a: &[V], name: &str, f: impl Fn(&Row) -> f64) -> R {
    let (p, i) = row(g, a, name)?;
    Ok(V::Float(f(&p.of.rows[i])))
}

pub(crate) fn defs() -> Vec<NatDef> {
    vec![
        d(
            "request.footprint",
            &["ticks_per_row", "va_percent", "imbalance_percent"],
            |g, a, _| request(g, a),
        ),
        d("footprint.buy_volume", &["id"], |g, a, _| {
            Ok(V::Float(print(g, a, "footprint.buy_volume")?.of.buy()))
        }),
        d("footprint.sell_volume", &["id"], |g, a, _| {
            Ok(V::Float(print(g, a, "footprint.sell_volume")?.of.sell()))
        }),
        d("footprint.total_volume", &["id"], |g, a, _| {
            let p = print(g, a, "footprint.total_volume")?;
            Ok(V::Float(p.of.buy() + p.of.sell()))
        }),
        d("footprint.delta", &["id"], |g, a, _| {
            let p = print(g, a, "footprint.delta")?;
            Ok(V::Float(p.of.buy() - p.of.sell()))
        }),
        d("footprint.poc", &["id"], |g, a, _| {
            let p = print(g, a, "footprint.poc")?;
            let i = p.of.poc();
            give(g, p, i)
        }),
        d("footprint.vah", &["id"], |g, a, _| {
            let p = print(g, a, "footprint.vah")?;
            let i = p.of.value_area(p.value_area).map(|v| v.1);
            give(g, p, i)
        }),
        d("footprint.val", &["id"], |g, a, _| {
            let p = print(g, a, "footprint.val")?;
            let i = p.of.value_area(p.value_area).map(|v| v.0);
            give(g, p, i)
        }),
        d("footprint.get_row_by_price", &["id", "price"], |g, a, _| {
            let p = print(g, a, "footprint.get_row_by_price")?;
            let price = num(a, 1);
            if !price.is_finite() {
                return Ok(V::Na);
            }
            // A price between two ticks is in the row under it.
            let at = ((price / p.tick + 1e-6).floor() as i64).div_euclid(p.ticks);
            let i = p.of.rows.iter().position(|r| r.at == at);
            give(g, p, i)
        }),
        d("footprint.rows", &["id"], |g, a, _| {
            let p = print(g, a, "footprint.rows")?;
            let rows = (0..p.of.rows.len())
                .map(|i| V::Ref(g.heap.alloc(Obj::VolumeRow(p.clone(), i))))
                .collect();
            Ok(V::Ref(g.heap.alloc(Obj::Array(rows))))
        }),
        d("volume_row.up_price", &["id"], |g, a, _| {
            let (p, i) = row(g, a, "volume_row.up_price")?;
            Ok(V::Float(p.price(p.of.rows[i].at + 1)))
        }),
        d("volume_row.down_price", &["id"], |g, a, _| {
            let (p, i) = row(g, a, "volume_row.down_price")?;
            Ok(V::Float(p.price(p.of.rows[i].at)))
        }),
        d("volume_row.buy_volume", &["id"], |g, a, _| {
            of_row(g, a, "volume_row.buy_volume", |r| r.buy)
        }),
        d("volume_row.sell_volume", &["id"], |g, a, _| {
            of_row(g, a, "volume_row.sell_volume", |r| r.sell)
        }),
        d("volume_row.total_volume", &["id"], |g, a, _| {
            of_row(g, a, "volume_row.total_volume", Row::total)
        }),
        d("volume_row.delta", &["id"], |g, a, _| {
            of_row(g, a, "volume_row.delta", Row::delta)
        }),
        d("volume_row.has_buy_imbalance", &["id"], |g, a, _| {
            let (p, i) = row(g, a, "volume_row.has_buy_imbalance")?;
            Ok(V::Bool(p.of.buy_imbalance(i, p.imbalance)))
        }),
        d("volume_row.has_sell_imbalance", &["id"], |g, a, _| {
            let (p, i) = row(g, a, "volume_row.has_sell_imbalance")?;
            Ok(V::Bool(p.of.sell_imbalance(i, p.imbalance)))
        }),
    ]
}
