//! Fuzzing Pine scripts: scripts get shared and imported, so a mangled one
//! must give an error, never crash the app. Every corpus script, mutated
//! (`opentern_core::fuzzing`), compiled, and run on a few hundred bars
//! when it still compiles. A long run:
//!
//!     OPENTERN_FUZZ_ROUNDS=200000 cargo test -p opentern-pine --test fuzz --release

use opentern_core::fuzzing::text_target;
use opentern_core::{Bar, Timeframe, Unit};
use opentern_pine::{Env, compile};
use opentern_series::study::Inputs;

fn bars(n: usize) -> Vec<Bar> {
    let mut close = 100.0_f64;
    (0..n)
        .map(|i| {
            let open = close;
            close = open * (1.0 + ((i * 7919 % 101) as f64 - 50.0) / 5000.0);
            Bar {
                time: 1_600_000_000_000 + i as i64 * 3_600_000,
                open,
                high: open.max(close) * 1.002,
                low: open.min(close) * 0.998,
                close,
                quote_volume: None,
                volume: (i % 13) as f64 * 100.0,
            }
        })
        .collect()
}

#[test]
fn mangled_scripts_never_crash() {
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut files: Vec<_> = ["corpus", "scripts"]
        .iter()
        .flat_map(|d| std::fs::read_dir(tests.join(d)).unwrap().flatten())
        .map(|e| e.path())
        .collect();
    files.sort();
    let bars = bars(300);
    let tf = Timeframe::new(1, Unit::Hour);
    // The rounds are shared out over the corpus (each script gets at least 20).
    let per = (opentern_core::fuzzing::rounds() / files.len()).max(20);
    // SAFETY: only this test binary reads it.
    unsafe { std::env::set_var("OPENTERN_FUZZ_ROUNDS", per.to_string()) };
    for path in files {
        let src = std::fs::read_to_string(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        text_target(&name, &src, |s| {
            // An abort (out of memory) can't be caught: leave the input behind.
            if let Ok(trace) = std::env::var("OPENTERN_FUZZ_TRACE") {
                let _ = std::fs::write(&trace, format!("{name}\n{s}"));
            }
            if let Ok(script) = compile(s, "fuzz.pine", Env::default()) {
                let mut study = script.study(&Inputs::default());
                let _ = study.run(&bars, tf);
            }
        });
    }
}

/// Every built-in function with odd arguments (na, zero, negative, huge,
/// empty and holed arrays …), by the kind of thing its parameters take: an
/// error or a value, never a crash..
#[test]
fn odd_arguments_never_crash() {
    const INT: &[&str] = &[
        "na",
        "0",
        "-1",
        "1",
        "2",
        "3",
        "7",
        "5000",
        "1000000000000",
        "-9000000000000000000",
        "9000000000000000000",
        "bar_index",
        "bar_index - 5",
        "int(na)",
        "time",
    ];
    const FLOAT: &[&str] = &[
        "na",
        "0.0",
        "-1.5",
        "0.5",
        "1e308",
        "-1e308",
        "1e-320",
        "close",
        "close[1]",
        "close > open ? na : close",
        "volume",
        "close / 0.0",
        "high",
    ];
    const TEXT: &[&str] = &[
        "\"\"",
        "\"é\"",
        "\"{0}\"",
        "\"{0,number,#.##}{1}{\"",
        "\"a,b,,c\"",
        "\"0930-1600:23456\"",
        "\"2500-9999\"",
        "\"D\"",
        "\"240\"",
        "\"BINANCE:BTCUSDT\"",
        "\"(a+)+$\"",
        "\"[\"",
        "\"GMT+99\"",
        "\"America/New_York\"",
        "string(na)",
        "str.repeat(\"é\", 50)",
    ];
    const OTHER: &[&str] = &["true", "false", "color.red", "color(na)", "close > open"];
    const ARRAY: &[&str] = &[
        "array.new<float>(0)",
        "array.new<float>(3)",
        "array.from(1.0, na, 3.0)",
        "array.from(2.0, 2.0)",
        "array.from(1, 2, 3, 4, 5)",
        "array.new<int>(0)",
        "array.from(\"b\", \"\", \"a\")",
        "array.new<bool>(2, true)",
        "array.from(1e308, 1e308, -1e308)",
        "array.new<label>(1)",
        "array.new<float>(1).slice(0, 1)",
    ];
    const MATRIX: &[&str] = &[
        "matrix.new<float>(0, 0)",
        "matrix.new<float>(2, 3)",
        "matrix.new<float>(2, 2, 1.0)",
        "matrix.new<float>(1, 1, 0.0)",
        "matrix.new<int>(3, 3, 2)",
        "matrix.new<float>(3, 0)",
    ];
    const MAP: &[&str] = &["map.new<string, float>()", "map.new<int, string>()"];
    let drawn = |ns: &str| -> &'static [&'static str] {
        match ns {
            "label" => &["label.new(bar_index, close)", "label(na)", "label.new(na, na)"],
            "line" => &["line.new(bar_index, close, bar_index, close)", "line(na)"],
            "box" => &["box.new(bar_index, high, bar_index, low)", "box(na)"],
            "table" => &[
                "table.new(position.top_right, 0, 0)",
                "table.new(position.top_right, 2, 2)",
                "table(na)",
            ],
            "polyline" => &["polyline(na)"],
            "linefill" => &["linefill(na)"],
            "array" => ARRAY,
            "matrix" => MATRIX,
            "map" => MAP,
            _ => &[],
        }
    };
    let bars = bars(40);
    let tf = Timeframe::new(1, Unit::Hour);
    let functions: Vec<_> = opentern_pine::completions()
        .into_iter()
        .filter_map(|c| Some((c.name, c.params?)))
        .filter(|(_, p)| !p.is_empty())
        .collect();
    let rounds = std::env::var("OPENTERN_ODD_ROUNDS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(30usize);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let bad = std::sync::Mutex::new(Vec::new());
    let ran = std::sync::atomic::AtomicUsize::new(0);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    std::thread::scope(|sc| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()).min(8) {
            sc.spawn(|| {
                loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((name, params)) = functions.get(k) else { return };
                    let mut seed = 0x9E37_79B9_7F4A_7C15u64.wrapping_mul(k as u64 + 1);
                    let mut rnd = |n: usize| {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        (seed >> 11) as usize % n
                    };
                    let ns = name.split_once('.').map_or("", |(n, _)| n);
                    for round in 0..rounds {
                        let n = params.len().min(1 + rnd(params.len() + 3));
                        let args: Vec<&str> = params[..n]
                            .iter()
                            .enumerate()
                            .map(|(i, p)| {
                                let own = drawn(ns);
                                let pick: &[&str] = if i == 0 && !own.is_empty() && p.starts_with("id") {
                                    own
                                } else {
                                    match rnd(10) {
                                        0..=3 => INT,
                                        4..=6 => FLOAT,
                                        7 => TEXT,
                                        8 if !own.is_empty() => own,
                                        _ if p.contains("text") || p.contains("str") || p.contains("format") => TEXT,
                                        _ => OTHER,
                                    }
                                };
                                pick[rnd(pick.len())]
                            })
                            .collect();
                        let call = format!("{name}({})", args.join(", "));
                        // Alone, or with its answer used.
                        let body = if round % 2 == 0 {
                            format!("x = {call}\nplot(close)")
                        } else {
                            format!("{call}\nplot(close)")
                        };
                        let kind = if ns == "strategy" { "strategy" } else { "indicator" };
                        let src = format!("//@version=6\n{kind}(\"T\", overlay = true)\n{body}");
                        let ok = std::panic::catch_unwind(|| {
                            let Ok(script) = compile(&src, "odd.pine", Env::default()) else {
                                return;
                            };
                            ran.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let _ = script.study(&Inputs::default()).run(&bars, tf);
                        });
                        if ok.is_err() {
                            bad.lock().unwrap().push(call);
                            break;
                        }
                    }
                }
            });
        }
    });
    std::panic::set_hook(hook);
    let bad = bad.into_inner().unwrap();
    assert!(
        ran.into_inner() > functions.len(),
        "too few of the calls were good enough to run"
    );
    assert!(bad.is_empty(), "crashed:\n{}", bad.join("\n"));
}
