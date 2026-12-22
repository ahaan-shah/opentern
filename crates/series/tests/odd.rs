//! Every built-in on prices no market should have (zero, negative, huge,
//! NaN, flat, one bar, none) and with every input at its limits: numbers or
//! `na`, never a crash.

use opentern_core::{Bar, Timeframe};
use opentern_series::builtins;
use opentern_series::study::{InputKind, Inputs, Instance, Value, sessions};

fn series(kind: usize, n: usize, step: i64) -> Vec<Bar> {
    let mut s = 0x2545_F491_4F6C_DD1Du64 ^ (kind as u64 + 1);
    let mut rnd = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 11) as f64 / (1u64 << 53) as f64
    };
    (0..n)
        .map(|i| {
            let x = 100.0 + (i as f64 * 0.7).sin() * 5.0 + rnd();
            let (o, h, l, c, v) = match kind {
                0 => (x, x + 1.0, x - 1.0, x + 0.3, 1_000.0 * rnd()),
                1 => (0.0, 0.0, 0.0, 0.0, 0.0),
                2 => (5.0, 5.0, 5.0, 5.0, 0.0),
                3 => (-x, -x + 1.0, -x - 1.0, -x + 0.3, 10.0),
                4 => (x * 1e300, x * 1e305, x, x * 1e303, 1e308),
                5 if i % 3 == 1 => (f64::NAN, f64::NAN, f64::NAN, f64::NAN, f64::NAN),
                6 if i % 5 == 2 => (0.0, x, 0.0, f64::INFINITY, -5.0),
                // Upside down.
                7 => (x, x - 1.0, x + 1.0, x, 3.0),
                8 => (x * 1e-300, x * 1e-299, 0.0, x * 1e-300, 1e-300),
                _ => (x, x + 1.0, x - 1.0, x - 0.3, 100.0),
            };
            Bar {
                time: 1_700_000_000_000 / step * step + i as i64 * step,
                open: o,
                high: h,
                low: l,
                close: c,
                volume: v,
                quote_volume: None,
            }
        })
        .collect()
}

#[test]
fn every_builtin_survives_odd_prices_and_inputs() {
    let hour = Timeframe::parse("1h").unwrap();
    let month = Timeframe::parse("1M").unwrap();
    let all = builtins::all();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let bad = std::sync::Mutex::new(Vec::new());
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    std::thread::scope(|sc| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()).min(8) {
            sc.spawn(|| {
                loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(meta) = all.get(k) else { return };
                    let mut sets: Vec<(String, Inputs)> = vec![("defaults".into(), meta.default_inputs())];
                    let set = |at: usize, high: bool, into: &mut Inputs| {
                        let spec = &meta.inputs[at];
                        let v = match &spec.kind {
                            InputKind::Int { min, max, .. } => Value::Int(if high { *max } else { *min }),
                            InputKind::Float { min, max, .. } | InputKind::Price { min, max, .. } => {
                                Value::Float(if high { *max } else { *min })
                            }
                            InputKind::Bool => Value::Bool(high),
                            InputKind::Choice(o) => {
                                let pick = if high { o.last() } else { o.first() };
                                Value::Text(pick.map(|s| s.to_string()).unwrap_or_default())
                            }
                            _ => return,
                        };
                        into.values.insert(spec.id.to_string(), v);
                    };
                    for high in [false, true] {
                        let mut every = meta.default_inputs();
                        for at in 0..meta.inputs.len() {
                            let mut one = meta.default_inputs();
                            set(at, high, &mut one);
                            set(at, high, &mut every);
                            sets.push((
                                format!("{} {}", meta.inputs[at].id, if high { "max" } else { "min" }),
                                one,
                            ));
                        }
                        sets.push((format!("all {}", if high { "max" } else { "min" }), every));
                    }
                    for (what, inputs) in sets {
                        for kind in 0..9 {
                            for (n, tf) in [(0, hour), (1, hour), (2, month), (130, hour)] {
                                let ok = std::panic::catch_unwind(|| {
                                    let step = tf.millis().unwrap_or(30 * 86_400_000);
                                    let bars = series(kind, n, step);
                                    let ses = sessions(&bars, tf, &jiff::tz::TimeZone::UTC);
                                    let mut inst = Instance::new(meta, &inputs);
                                    inst.recompute(&bars, &ses, tf);
                                    if n > 0 {
                                        // The last bar moves.
                                        inst.update(&bars, &ses, tf);
                                    }
                                });
                                if ok.is_err() {
                                    bad.lock()
                                        .unwrap()
                                        .push(format!("{} ({what}) on prices {kind}, {n} bars", meta.id));
                                }
                            }
                        }
                    }
                }
            });
        }
    });
    std::panic::set_hook(hook);
    let mut bad = bad.into_inner().unwrap();
    bad.sort();
    assert!(bad.is_empty(), "{} crashed:\n{}", bad.len(), bad.join("\n"));
}
