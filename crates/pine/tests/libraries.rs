//! The libraries that ship with the app (`src/libs.rs`). The scripts in
//! `tests/libraries/` check their functions against built-ins and formulas
//! worked out beside them, and stop with an error when one is off.

use opentern_core::{Bar, Timeframe, Unit};
use opentern_pine::{Env, compile};
use opentern_series::study::{Inputs, Output};

const H1: Timeframe = Timeframe::new(1, Unit::Hour);

/// Bars from `start`, wandering about a price, every `tf`.
fn bars(n: usize, tf: Timeframe) -> Vec<Bar> {
    let (mut seed, mut price) = (88_172_645_463_325_252u64, 100.0_f64);
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % 100_000) as f64 / 100_000.0
    };
    let cents = |x: f64| (x * 100.0).round() / 100.0;
    (0..n)
        .map(|i| {
            let open = price;
            price = cents(open * (1.0 + (random() - 0.495) * 0.02));
            Bar {
                time: 1_672_531_200_000 + i as i64 * tf.millis().unwrap(),
                open,
                high: cents(open.max(price) * (1.0 + random() * 0.006)),
                low: cents(open.min(price) * (1.0 - random() * 0.006)),
                close: price,
                volume: (random() * 1e4).round() + 1.0,
                quote_volume: None,
            }
        })
        .collect()
}

fn run(name: &str, src: &str, bars: &[Bar], tf: Timeframe) -> Output {
    let script = compile(src, name, Env::default()).unwrap_or_else(|e| panic!("{name}: {e}"));
    let mut study = script.study(&Inputs::default());
    let out = study.run(bars, tf);
    assert!(study.error().is_none(), "{name} ({tf:?}): {:?}", study.error());
    out
}

fn scripts() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/libraries");
    let mut out: Vec<(String, String)> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| {
            let src = std::fs::read_to_string(e.path()).unwrap().replace('\r', "");
            (e.file_name().to_string_lossy().into_owned(), src)
        })
        .collect();
    out.sort();
    out
}

/// `ta.pine` for one version: without the lines for functions it lacks.
fn ta(template: &str, version: u32) -> String {
    let lib = opentern_pine::libs::bundled(&format!("TradingView/ta/{version}")).unwrap();
    template
        .lines()
        .filter(|line| {
            line.split("t.")
                .skip(1)
                .zip(line.match_indices("t."))
                .all(|(rest, (at, _))| {
                    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
                    let name: String = rest.chars().take_while(|c| ident(*c)).collect();
                    line[..at].chars().last().is_some_and(ident)
                        || !rest[name.len()..].starts_with('(')
                        || lib.source.contains(&format!("\nexport {name}("))
                })
        })
        .map(|l| {
            let mut l = l.replace("VERSION", &version.to_string());
            // Up to version 10 `aroon()` looks one bar less far back, and
            // version 5's `donchian()` gives the middle alone.
            if version <= 10 && l.contains("\"aroon\"") {
                l = l.replace("15)", "14)");
            }
            if version == 5 {
                l = l.replace("[dh, dl, dm] = ", "dm = ");
            }
            l + "\n"
        })
        .collect()
}

#[test]
fn the_functions_give_the_right_values() {
    let tfs = [H1, Timeframe::new(30, Unit::Minute), Timeframe::new(4, Unit::Hour)];
    let mut failed = Vec::new();
    for (name, src) in scripts() {
        let versions: Vec<(String, String)> = if name == "ta.pine" {
            [5, 7, 8, 9, 10, 12, 14]
                .map(|v| (format!("ta/{v}"), ta(&src, v)))
                .into()
        } else {
            vec![(name, src)]
        };
        for (name, src) in versions {
            for tf in tfs {
                let r = std::panic::catch_unwind(|| run(&name, &src, &bars(3000, tf), tf));
                if let Err(e) = r {
                    failed.push(e.downcast_ref::<String>().cloned().unwrap_or(name.clone()));
                    break;
                }
            }
        }
    }
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

/// Few bars, flat prices, no volume: nothing crashes or stops.
#[test]
fn odd_data_is_survived() {
    let flat: Vec<Bar> = bars(400, H1)
        .into_iter()
        .map(|b| Bar {
            open: 5.0,
            high: 5.0,
            low: 5.0,
            close: 5.0,
            volume: 0.0,
            ..b
        })
        .collect();
    for lib in opentern_pine::libs::BUNDLED {
        // The library as a script of its own: its demo code.
        let script = compile(lib.source, lib.path, Env::default());
        let script = script.unwrap_or_else(|e| panic!("{}: {e}", lib.path));
        for data in [&flat[..0], &flat[..1], &flat[..3], &flat[..]] {
            let mut study = script.study(&Inputs::default());
            study.run(data, H1);
            // Only what the demos say themselves about the data.
            if let Some(e) = study.error() {
                assert!(
                    ["No intrabar information", "No volume is provided", "needs strategy("]
                        .iter()
                        .any(|m| e.message.contains(m)),
                    "{}: {e}",
                    lib.path
                );
            }
        }
    }
}

/// Hour bars, and the minutes they're made of.
fn hours_and_minutes(hours: usize) -> (Vec<Bar>, Vec<Bar>) {
    let mut minutes = bars(hours * 60, Timeframe::new(1, Unit::Minute));
    // Some minutes that don't move, as quiet markets have.
    for b in minutes.iter_mut().step_by(7) {
        (b.open, b.high, b.low) = (b.close, b.close, b.close);
    }
    let hourly = minutes
        .chunks(60)
        .map(|m| Bar {
            time: m[0].time,
            open: m[0].open,
            high: m.iter().map(|b| b.high).fold(f64::MIN, f64::max),
            low: m.iter().map(|b| b.low).fold(f64::MAX, f64::min),
            close: m[59].close,
            volume: m.iter().map(|b| b.volume).sum(),
            quote_volume: None,
        })
        .collect();
    (hourly, minutes)
}

/// `requestVolumeDelta()` in every version that has it, and the built-in
/// made with it, against the same sums worked out here.
#[test]
fn volume_delta_is_right() {
    let (hourly, minutes) = hours_and_minutes(300);
    // Bought or sold: the minute's direction, else the last move's.
    let (mut buying, mut before) = (true, f64::NAN);
    let signed: Vec<f64> = minutes
        .iter()
        .map(|b| {
            buying = match b.close.total_cmp(&b.open) {
                std::cmp::Ordering::Greater => true,
                std::cmp::Ordering::Less => false,
                _ if b.close > before => true,
                _ if b.close < before => false,
                _ => buying,
            };
            before = b.close;
            if buying { b.volume } else { -b.volume }
        })
        .collect();
    let mut last = 0.0;
    let want: Vec<[f64; 4]> = signed
        .chunks(60)
        .enumerate()
        .map(|(hour, m)| {
            let open = if hour % 24 == 0 { 0.0 } else { last };
            let (mut sum, mut high, mut low) = (0.0f64, 0.0f64, 0.0f64);
            for v in m {
                sum += v;
                high = high.max(sum);
                low = low.min(sum);
            }
            last = open + sum;
            [open, open + high, open + low, last]
        })
        .collect();

    let builtin =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/assets/scripts/cumulative_volume_delta.pine");
    let builtin = std::fs::read_to_string(builtin).unwrap().replace('\r', "");
    let mut sources: Vec<(String, String)> = [9, 10, 12, 14]
        .iter()
        .map(|v| {
            let src = format!(
                "//@version=6\nindicator(\"t\")\nimport TradingView/ta/{v} as t\n[o, h, l, c] = t.requestVolumeDelta(\"1\", \"1D\")\nplotcandle(o, h, l, c)\n"
            );
            (format!("ta/{v}"), src)
        })
        .collect();
    sources.push(("the built-in".into(), builtin));
    for (name, src) in sources {
        let env = Env::default();
        for key in ["", "DEMO:DEMO"] {
            env.feeds.write().unwrap().insert(
                opentern_pine::feed_key(key, Timeframe::new(1, Unit::Minute)),
                std::sync::Arc::new(minutes.clone()),
            );
        }
        let script = compile(&src, "t.pine", env).unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut study = script.study(&Inputs::default());
        let out = study.run(&hourly, H1);
        assert!(study.error().is_none(), "{name}: {:?}", study.error());
        assert!(study.wanted().is_empty(), "{name}: {:?}", study.wanted());
        for (k, what) in ["open", "high", "low", "close"].iter().enumerate() {
            for (bar, w) in want.iter().enumerate().skip(1) {
                let have = out.plots[k][bar];
                assert!(
                    (have - w[k]).abs() < 1e-6,
                    "{name}, {what} on bar {bar}: {have}, not {}",
                    w[k]
                );
            }
        }
        // The built-in's line is the candles' close.
        if name == "the built-in" {
            let (close, line) = (&out.plots[3], &out.plots[4]);
            assert!(
                close
                    .iter()
                    .zip(line)
                    .all(|(a, b)| a == b || (a.is_nan() && b.is_nan()))
            );
        }
    }
}

/// The built-in CVD's Style: candles, or a line of the close (discussion
/// #144), one or the other on the chart.
#[test]
fn cvd_draws_candles_or_a_line() {
    use opentern_series::study::{Display, Instance, Value};
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/assets/scripts/cumulative_volume_delta.pine");
    let src = std::fs::read_to_string(path).unwrap().replace('\r', "");
    let script = compile(&src, "cvd.pine", Env::default()).unwrap();
    let meta = script.meta();
    let study = Instance::with_factory(meta, &meta.default_inputs(), script.factory());
    let shown = |s: &Instance| [0, 4].map(|i| s.plot_spec(i).display().contains(Display::PANE));
    assert_eq!(shown(&study), [true, false], "candles by default");
    let mut inputs = study.inputs.clone();
    inputs.set("style", Value::Text("Line".into()));
    assert_eq!(shown(&study.with_inputs(&inputs)), [false, true]);
    inputs.set("style", Value::Text("Candles".into()));
    assert_eq!(shown(&study.with_inputs(&inputs)), [true, false]);
}

/// Libraries keep to themselves: their own Pine version, names and imports.
#[test]
fn libraries_are_kept_apart() {
    let lib = |title: &str, src: &str| (title.to_string(), src.to_string());
    let env = Env {
        libraries: vec![
            lib(
                "Old",
                "//@version=5\nlibrary(\"Old\")\nint SIZE = 3\nexport size() => SIZE\nexport period() => timeframe.period\nhelper(float x) => x * 2\nexport twice(float x) => helper(x)\nexport type Point\n    float x = 1\nexport method move(Point this, float by) => this.x + by\nexport make() => Point.new(5)\nexport rounded() => math.round(number = 2.4, number = 9.9)\nexport moved() => make().move(by = 1, by = 9)\n",
            ),
            lib(
                "New",
                "//@version=6\nlibrary(\"New\")\nimport me/Old/1 as inner\nint SIZE = 7\nexport size() => SIZE * 10 + inner.size()\nexport period() => timeframe.period\nhelper(float x) => x * 3\nexport thrice(float x) => helper(x)\nexport type Point\n    float x = 2\nexport method move(Point this, float by) => this.x - by\nexport make() => Point.new(50)\n",
            ),
            lib(
                "Broken",
                "//@version=6\nlibrary(\"Broken\")\nfloat demo = close > open ? 1 : 2\ninside() => demo + 1\nexport bad() => inside()\nexport good() => 4\n",
            ),
            lib("Typo", "//@version=6\nlibrary(\"Typo\")\nexport f() => nowhere + 1\n"),
            lib(
                "Vars",
                "//@version=6\nlibrary(\"Vars\")\nvar cut = -25\nvar float mult = 1.5\nvar counter = 0\ncounter += 1\nexport scaled() => cut * mult\nexport count() => counter\n",
            ),
        ],
        ..Env::default()
    };
    let head = "//@version=6\nindicator(\"t\")\nimport me/Old/1 as old\nimport me/New/1 as new\n";
    let daily = Timeframe::new(1, Unit::Day);
    let first = |body: &str| -> Result<f64, String> {
        let script = compile(&format!("{head}{body}"), "t.pine", env.clone()).map_err(|e| e.to_string())?;
        let mut study = script.study(&Inputs::default());
        let out = study.run(&bars(5, daily), daily);
        match study.error() {
            Some(e) => Err(e.to_string()),
            None => Ok(out.plots[0][4]),
        }
    };
    let value = |body: &str| first(body).unwrap_or_else(|e| panic!("{body}: {e}"));
    // Constants and helpers of the same name.
    assert_eq!(value("plot(old.size())"), 3.0);
    assert_eq!(value("plot(new.size())"), 73.0);
    assert_eq!(value("plot(old.twice(5))"), 10.0);
    assert_eq!(value("plot(new.thrice(5))"), 15.0);
    // The script's own names don't reach into a library.
    assert_eq!(
        value("SIZE = 100\nhelper(float x) => x * 9\nplot(old.twice(5) + new.size())"),
        83.0
    );
    // Each runs by its own version: "D" was "1D" from v6 on.
    assert_eq!(
        value("plot(old.period() == \"D\" and new.period() == \"1D\" and timeframe.period == \"1D\" ? 1 : 0)"),
        1.0
    );
    // Types and methods of the same name.
    assert_eq!(value("plot(old.make().move(1))"), 6.0);
    assert_eq!(value("plot(new.make().move(1))"), 49.0);
    assert_eq!(
        value("p = old.Point.new()\nq = new.Point.new()\nplot(p.x * 10 + q.x)"),
        12.0
    );
    assert_eq!(value("plot(old.move(old.Point.new(4), 1))"), 5.0);
    // A v5 library keeps its repeated arguments (the first one counts),
    // in calls and in methods, while the v6 script still may not.
    assert_eq!(value("plot(old.rounded())"), 2.0);
    assert_eq!(value("plot(old.moved())"), 6.0);
    assert!(
        first("plot(math.round(number = 2.4, number = 9.9))")
            .unwrap_err()
            .contains("twice")
    );
    assert!(
        first("plot(old.make().move(by = 1, by = 9))")
            .unwrap_err()
            .contains("twice")
    );
    // A library's own imports aren't the script's.
    assert!(first("plot(inner.size())").is_err());
    // Demo code that can't be exported doesn't stop the rest.
    assert_eq!(value("import me/Broken/1 as b\nplot(b.good())"), 4.0);
    let e = first("import me/Broken/1 as b\nplot(b.bad())").unwrap_err();
    assert!(e.contains("a variable of the library itself"), "{e}");
    // A `var` never reassigned is as good as a constant (some
    // libraries read their settings so); one that changes still can't be used.
    assert_eq!(value("import me/Vars/1 as v\nplot(v.scaled())"), -37.5);
    let e = first("import me/Vars/1 as v\nplot(v.count())").unwrap_err();
    assert!(e.contains("a variable of the library itself"), "{e}");
    let e = first("import me/Typo/1 as b\nplot(1)").unwrap_err();
    assert!(e.contains("Unknown name \"nowhere\""), "{e}");
    // Two versions side by side, and one Opentern doesn't have.
    assert_eq!(
        value(
            "import TradingView/ta/5 as a\nimport TradingView/ta/14 as b\nplot(a.changePercent2 == 0 ? 0 : 1)"
                .replace(
                    "a.changePercent2 == 0 ? 0 : 1",
                    "a.rms(close, 2) == b.rms(close, 2) ? 1 : 0"
                )
                .as_str()
        ),
        1.0
    );
    let e = first("import TradingView/ZigZag/3 as z\nplot(1)").unwrap_err();
    assert!(
        e.contains("TradingView/ZigZag/3") && e.contains("TradingView/ZigZag/9"),
        "{e}"
    );
    let script = compile(
        "//@version=6\nindicator(\"t\")\nimport TradingView/ta/4 as a\nplot(a.rms(close, 2))",
        "t.pine",
        Env::default(),
    )
    .unwrap();
    let study = script.study(&Inputs::default());
    assert!(
        study.logs().iter().any(|l| l.contains("TradingView/ta/5")),
        "{:?}",
        study.logs()
    );
}

/// The bars in view, for scripts that only look at those.
#[test]
fn visible_bars() {
    use opentern_series::study::Instance;
    let src = "//@version=6\nindicator(\"t\")\nimport PineCoders/VisibleChart/5 as v\nplot(v.high())\nplot(v.bars())\nplot(v.open())\nplot(v.vVwap())\n";
    let script = compile(src, "t.pine", Env::default()).unwrap();
    let data = bars(200, H1);
    let run = |visible| {
        let mut inst = Instance::with_factory(script.meta(), &Inputs::default(), script.factory());
        inst.set_visible(visible);
        inst.recompute(&data, &[], H1);
        inst.out.plots.iter().map(|p| p[199]).collect::<Vec<f64>>()
    };
    let top = |b: &[Bar]| b.iter().map(|b| b.high).fold(f64::MIN, f64::max);
    let seen = run(Some((data[50].time, data[99].time)));
    assert_eq!(seen[..3], [top(&data[50..100]), 50.0, data[50].open]);
    let newest = run(Some((data[150].time, i64::MAX)));
    assert_eq!(newest[..2], [top(&data[150..]), 50.0]);
    assert!(newest[3].is_finite());
    let all = run(None);
    assert_eq!(all[..2], [top(&data), 200.0]);
}
