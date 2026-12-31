//! `opentern --check-pine <file> [--bars <csv>]`: compiles a Pine script and
//! runs it over candles without a window, for other editors, agents and CI.
//! It reads those files (and the libraries beside the script) and nothing
//! else: no workspace, keychain, network or display. What it prints is
//! English, like `--help`.

use crate::scripting::Lang;
use jiff::tz::TimeZone;
use opentern_core::{Bar, Timeframe, Unit};
use opentern_pine::{Env, Kind, NoPrints, PrintSet, Want};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const USAGE: &str = "opentern --check-pine <file.pine> [--bars <candles.csv>]";
/// The largest script and CSV file read, and the most candles.
const SCRIPT_BYTES: u64 = 4 << 20;
const CSV_BYTES: u64 = 128 << 20;
const MOST_BARS: usize = 1_000_000;
/// The made-up candles: an hourly chart of a coin, always the same.
const MADE_UP: usize = 5000;
const MADE_UP_TO: i64 = 1_767_225_600_000; // 2026-01-01

/// What the command printed and its exit code: 0 fine, 1 the script has an
/// error, 2 it couldn't be checked.
#[derive(Debug, Default)]
struct Said {
    out: String,
    err: String,
    code: i32,
}

/// Runs the command if that's what `args` (without the program) ask for.
pub fn from_args(args: impl Iterator<Item = OsString>) -> Option<i32> {
    use std::io::Write;
    let args: Vec<OsString> = args.collect();
    if !args.iter().any(|a| a == "--check-pine") {
        return None;
    }
    // A panic is reported as an error of the run, in one line.
    std::panic::set_hook(Box::new(|_| {}));
    let said = if args.iter().any(|a| a == "-h" || a == "--help") {
        Said {
            out: crate::HELP.into(),
            ..Default::default()
        }
    } else {
        match files(args) {
            Ok((file, csv)) => check(&file, csv.as_deref()),
            Err(e) => cant(&e),
        }
    };
    // (A closed pipe is no error of the script's.)
    let _ = std::io::stderr().lock().write_all(said.err.as_bytes());
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(said.out.as_bytes()).and_then(|_| out.flush());
    Some(said.code)
}

/// The script and the candles the command names.
fn files(args: Vec<OsString>) -> Result<(PathBuf, Option<PathBuf>), String> {
    let (mut file, mut csv) = (None, None);
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        let slot = match a.to_str() {
            Some("--check-pine") => &mut file,
            Some("--bars") => &mut csv,
            _ => return Err(format!("{} doesn't go with --check-pine. Use: {USAGE}", a.display())),
        };
        match args.next().filter(|_| slot.is_none()) {
            Some(path) => *slot = Some(PathBuf::from(path)),
            None => return Err(format!("{} takes one file. Use: {USAGE}", a.display())),
        }
    }
    file.map(|f| (f, csv)).ok_or_else(|| format!("Use: {USAGE}"))
}

/// It couldn't be checked: why, in a sentence.
fn cant(why: &str) -> Said {
    Said {
        err: format!("opentern: {why}\n"),
        code: 2,
        ..Default::default()
    }
}

/// A whole text file of at most `most` bytes.
fn read(path: &Path, most: u64) -> Result<String, String> {
    use std::io::Read;
    let cant = |e: &dyn std::fmt::Display| format!("Couldn't read {}: {e}", path.display());
    let file = std::fs::File::open(path).map_err(|e| cant(&e))?;
    let mut bytes = Vec::new();
    file.take(most + 1).read_to_end(&mut bytes).map_err(|e| cant(&e))?;
    if bytes.len() as u64 > most {
        return Err(cant(&format!("it's over {} MB.", most >> 20)));
    }
    String::from_utf8(bytes).map_err(|_| cant(&"it isn't UTF-8 text."))
}

fn check(file: &Path, csv: Option<&Path>) -> Said {
    // Any other name is taken for Pine: editors check copies called anything.
    if let Some(l) = Lang::of_file(&file.to_string_lossy().to_ascii_lowercase())
        && !matches!(l, Lang::Pine | Lang::Text)
    {
        return cant(&format!(
            "{} isn't a Pine script: only those can be checked.",
            file.display()
        ));
    }
    let src = match read(file, SCRIPT_BYTES) {
        Ok(s) => s,
        Err(e) => return cant(&e),
    };
    let on = match csv {
        None => Candles::made_up(),
        Some(p) => match read(p, CSV_BYTES).and_then(|t| Candles::from_csv(&t, &p.display().to_string())) {
            Ok(c) => c,
            Err(e) => return cant(&e),
        },
    };
    // Deep scripts need the stack the app's own runs have.
    std::thread::scope(|s| {
        let run = || std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(file, &src, on)));
        std::thread::Builder::new()
            .stack_size(32 << 20)
            .spawn_scoped(s, run)
            .map_err(|e| cant(&format!("Couldn't start the check: {e}")))
            .map(|t| t.join().ok().and_then(Result::ok))
            .unwrap_or_else(Some)
    })
    .unwrap_or_else(|| Said {
        err: at(file, (1, 1), "Opentern hit an internal error running this script."),
        code: 1,
        ..Default::default()
    })
}

/// A line editors and CI jump to.
fn at(file: &Path, (line, col): (usize, usize), says: &str) -> String {
    format!("{}:{line}:{col}: {}\n", file.display(), one_line(says))
}

/// A script's own text (its title, what it stops with) kept on one line.
fn one_line(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    s.trim().to_string()
}

fn run(file: &Path, src: &str, on: Candles) -> Said {
    let mut said = Said::default();
    let name = file.file_name().map_or("script.pine".into(), |n| n.to_string_lossy());
    let mut env = on.env;
    let mut script = opentern_pine::compile(src, &name, env.clone());
    // The user's libraries, once something it imports isn't among ours.
    if src.contains("import") && script.as_ref().map_or(true, |s| !s.notes().is_empty()) {
        env.libraries = crate::pine_host::libraries_in(&library_root(file));
        if !env.libraries.is_empty() {
            script = opentern_pine::compile(src, &name, env.clone());
        }
    }
    let script = match script {
        Ok(s) => s,
        Err(e) => {
            said.err = at(file, e.place(src), &e.message);
            said.code = 1;
            return said;
        }
    };
    for n in script.notes() {
        said.err += &at(file, n.place(src), &format!("warning: {}", n.message));
    }

    let inputs = Default::default();
    let mut study = script.study(&inputs);
    study.run(&on.bars, on.tf);
    // What it asked for that these candles can give; that may ask for more.
    for _ in 0..4 {
        let mut more = false;
        if let Ok(mut feeds) = env.feeds.write() {
            for w in study.wanted() {
                if let Some(bars) = longer(w, &env, &on.bars, on.tf) {
                    more |= feeds.insert(w.key(), bars.into()).is_none();
                }
            }
        }
        if let Ok(mut prints) = env.prints.write() {
            for p in study.prints() {
                let none = PrintSet {
                    none: Some(NoPrints::Unsupported),
                    ..Default::default()
                };
                more |= prints.insert(p.key.clone(), none).is_none();
            }
        }
        if !more {
            break;
        }
        study = script.study(&inputs);
        study.run(&on.bars, on.tf);
    }

    let kind = match script.kind() {
        Kind::Indicator => "indicator",
        Kind::Strategy => "strategy",
        Kind::Library => "library",
    };
    let title = one_line(script.title());
    // Footprints are never here, and reading one that's na stops a script.
    let blocked = |m: &str| !study.prints().is_empty() && m.contains(NoPrints::Unsupported.says());
    match study.error() {
        Some(e) if blocked(&e.message) => {
            said.out = format!("{title} ({kind}) compiled, but it can't run without footprints\n");
        }
        Some(e) => {
            said.err += &at(file, e.place(src), &e.message);
            said.code = 1;
        }
        None => {
            said.out = format!("{title} ({kind}) ran on {}\n", count(on.bars.len(), "candle"));
            if let Some(b) = study.broker() {
                let all = opentern_engine::report::Report::new(b, &on.bars).all;
                let net = format!("{:.2}", all.net_profit);
                let net = if net == "-0.00" { "0.00" } else { &net };
                said.out += &format!("{}, net profit {net}\n", count(all.total_trades, "trade"));
            }
        }
    }
    let mut missing: Vec<String> = Vec::new();
    for w in study.wanted() {
        let what = if own(w, &env) {
            format!("{} candles", w.tf.label())
        } else {
            format!("{} {}", one_line(&w.symbol), w.tf.label())
        };
        if !missing.contains(&what) {
            missing.push(what);
        }
    }
    if !study.prints().is_empty() {
        missing.push("footprints".into());
    }
    if !missing.is_empty() {
        const SHOWN: usize = 8;
        let rest = missing.len().saturating_sub(SHOWN);
        missing.truncate(SHOWN);
        if rest > 0 {
            missing.push(format!("{rest} more"));
        }
        said.err += &format!(
            "opentern: Not checked, as there's no data for it here (the script got na): {}\n",
            missing.join(", ")
        );
    }
    said
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// The folder libraries are looked for in: the script's, or the one that
/// holds `libraries` for a script that is one of those.
fn library_root(file: &Path) -> PathBuf {
    let file = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
    let dir = file.parent().unwrap_or(Path::new("."));
    match dir.parent() {
        Some(p) if p.file_name().is_some_and(|n| n == opentern_pine::libs::USER_DIR) => p.parent().unwrap_or(p),
        _ => dir,
    }
    .to_path_buf()
}

fn own(w: &Want, env: &Env) -> bool {
    w.symbol == env.tickerid || w.symbol == env.ticker()
}

/// The candles' own symbol on a longer interval (or theirs), made of them.
fn longer(w: &Want, env: &Env, bars: &[Bar], tf: Timeframe) -> Option<Vec<Bar>> {
    if !own(w, env) || length(w.tf) < length(tf) {
        return None;
    }
    Some(if w.tf == tf {
        bars.to_vec()
    } else {
        opentern_data::resample::resample_at(bars, w.tf, &TimeZone::UTC, true)
    })
}

fn length(tf: Timeframe) -> i64 {
    tf.millis().unwrap_or(tf.count as i64 * 30 * DAY)
}

const DAY: i64 = 86_400_000;

/// What a script is run on.
struct Candles {
    bars: Vec<Bar>,
    tf: Timeframe,
    env: Env,
}

impl Candles {
    fn made_up() -> Candles {
        let sym = opentern_core::starter_watchlist().remove(0);
        let tf = Timeframe::new(1, Unit::Hour);
        Candles {
            bars: opentern_data::demo::history_to(&sym, tf, MADE_UP, MADE_UP_TO),
            tf,
            env: crate::pine_host::env_of(&sym),
        }
    }

    /// Candles as TradingView and Opentern write them: a heading with time,
    /// open, high, low, close and maybe volume, in any order. `name` is the
    /// file's, for what's wrong with it.
    fn from_csv(text: &str, name: &str) -> Result<Candles, String> {
        let bad = |line: usize, says: String| format!("{name}, line {line}: {says}");
        let text = text.trim_start_matches('\u{feff}');
        let mut rows = text
            .lines()
            .enumerate()
            .map(|(k, l)| (k + 1, l.trim()))
            // (Opentern's own notes in an export.)
            .filter(|(_, l)| !l.is_empty() && !l.starts_with('#'));
        let Some((at, head)) = rows.next() else {
            return Err(format!("{name} is empty."));
        };
        let sep = [',', ';', '\t'].into_iter().find(|c| head.contains(*c)).unwrap_or(',');
        let names: Vec<String> = cells(head, sep).iter().map(|c| c.to_lowercase()).collect();
        let col = |names_for: &[&str]| names_for.iter().find_map(|n| names.iter().position(|c| c == n));
        let mut cols = [0; 5];
        for (slot, called) in cols.iter_mut().zip([
            &["time", "date", "datetime", "timestamp"][..],
            &["open"],
            &["high"],
            &["low"],
            &["close"],
        ]) {
            *slot = col(called).ok_or_else(|| {
                let says = "the first row has to name the columns time, open, high, low and close";
                bad(at, format!("{says} ({} is missing).", called[0]))
            })?;
        }
        let volume = col(&["volume"]);

        let (mut lines, mut bars, mut local) = (Vec::new(), Vec::new(), Vec::new());
        let mut decimals = 2;
        for (line, row) in rows {
            if bars.len() == MOST_BARS {
                return Err(format!(
                    "{name} has over {MOST_BARS} candles: that's too many to check with."
                ));
            }
            let row = cells(row, sep);
            let cell = |k: usize| row.get(k).map_or("", |c| c.as_str());
            let (time, wall) = when(cell(cols[0]))
                .ok_or_else(|| bad(line, format!("\"{}\" isn't a time.", one_line(cell(cols[0])))))?;
            let mut p = [0.0; 4];
            for (k, p) in p.iter_mut().enumerate() {
                let (text, what) = (cell(cols[k + 1]), ["open", "high", "low", "close"][k]);
                *p = text
                    .parse()
                    .ok()
                    .filter(|x: &f64| x.is_finite())
                    .ok_or_else(|| bad(line, format!("the {what} \"{}\" isn't a number.", one_line(text))))?;
                if let Some((_, d)) = text.split_once('.') {
                    decimals = decimals.max(d.trim_end_matches('0').len());
                }
            }
            let [open, high, low, close] = p;
            if high < low.max(open).max(close) || low > open.min(close) {
                return Err(bad(line, "the open, high, low and close don't fit together.".into()));
            }
            // An empty volume is none.
            let volume = match volume.map(cell).unwrap_or("") {
                "" => 0.0,
                v => v
                    .parse::<f64>()
                    .map_err(|_| bad(line, format!("the volume \"{}\" isn't a number.", one_line(v))))?,
            };
            lines.push(line);
            local.push(wall);
            bars.push(Bar {
                time,
                open,
                high,
                low,
                close,
                volume: if volume.is_finite() { volume } else { 0.0 },
                quote_volume: None,
            });
        }
        if bars.len() < 2 {
            return Err(format!("{name} needs at least two candles."));
        }
        // Some exports have the newest first.
        if bars[0].time > bars[1].time {
            bars.reverse();
            lines.reverse();
            local.reverse();
        }
        if let Some(k) = bars.windows(2).position(|w| w[0].time >= w[1].time) {
            return Err(bad(
                lines[k + 1].max(lines[k]),
                "its time isn't in order after the candle before it.".into(),
            ));
        }
        let tf = interval(&bars).ok_or_else(|| format!("{name}: the candles are less than a second apart."))?;
        // Days and longer are stamped with their date alone, as the app's are.
        if !tf.is_intraday() {
            for (b, wall) in bars.iter_mut().zip(local) {
                b.time = wall.div_euclid(DAY) * DAY;
            }
        }
        Ok(Candles {
            bars,
            tf,
            env: Env {
                mintick: 10f64.powi(-(decimals.min(8) as i32)),
                ..Env::default()
            },
        })
    }
}

/// A row's cells, without the quotes around them.
fn cells(row: &str, sep: char) -> Vec<String> {
    let (mut out, mut quoted) = (vec![String::new()], false);
    for c in row.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c == sep && !quoted => out.push(String::new()),
            c => out.last_mut().expect("never empty").push(c),
        }
    }
    out.iter().map(|c| c.trim().to_string()).collect()
}

/// A time as Unix seconds, milliseconds or an ISO date: when it is, and the
/// clock that says which day a daily candle is (its trading day: one that
/// opens in the evening is the next day's, as currencies' and futures' are).
fn when(s: &str) -> Option<(i64, i64)> {
    const HOUR: i64 = 3_600_000;
    let ms = crate::claude::control::parse_time(&match s.parse::<f64>() {
        Ok(n) if n.is_finite() => serde_json::json!(n),
        _ => serde_json::json!(s),
    })?;
    // (What the calendar can hold.)
    jiff::Timestamp::from_millisecond(ms).ok()?;
    // With its own offset (09:30-05:00) the text has the exchange's clock.
    let wall = s.parse::<jiff::Timestamp>().ok().and_then(|_| {
        let clock: jiff::civil::DateTime = s.parse().ok()?;
        let clock = clock.to_zoned(TimeZone::UTC).ok()?;
        Some(clock.timestamp().as_millisecond())
    });
    let evening = match wall {
        Some(w) if w != ms => 17 * HOUR,
        // In UTC, New York's evening is from 21:00.
        _ => 21 * HOUR,
    };
    Some((ms, wall.unwrap_or(ms) + DAY - evening))
}

/// The interval of candles in order: the shortest step that's common, as
/// nights, weekends and gaps only make longer ones.
fn interval(bars: &[Bar]) -> Option<Timeframe> {
    let mut steps: Vec<i64> = bars.windows(2).map(|w| w[1].time - w[0].time).collect();
    steps.sort_unstable();
    let often = steps.len().div_ceil(10);
    let common = steps.chunk_by(|a, b| a == b).find(|c| c.len() >= often);
    let ms = common.map_or(steps[0], |c| c[0]);
    let of = |n: i64, unit| Some(Timeframe::new(u32::try_from(n).ok()?, unit));
    // Clocks change, so a day can have 23 hours; months have 28 to 31 days.
    let days = (ms + DAY / 2) / DAY;
    if ms >= DAY - 3_600_000 {
        return match days {
            28.. => of((days as f64 / 30.4375).round() as i64, Unit::Month),
            d if d % 7 == 0 => of(d / 7, Unit::Week),
            d => of(d, Unit::Day),
        };
    }
    match ms / 1000 {
        0 => None,
        s if s % 3600 == 0 => of(s / 3600, Unit::Hour),
        s if s % 60 == 0 => of(s / 60, Unit::Minute),
        s => of(s, Unit::Second),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for a test's files.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("opentern-check-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }

        fn write(&self, file: &str, text: &str) -> PathBuf {
            let p = self.0.join(file);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
            p
        }

        /// The script's result, its path left out of the errors.
        fn check(&self, src: &str) -> Said {
            let p = self.write("t.pine", src);
            let mut s = check(&p, None);
            s.err = s.err.replace(&p.display().to_string(), "t.pine");
            s
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const CROSS: &str = "//@version=6\nstrategy(\"Cross\")\nf = ta.sma(close, 9)\ns = ta.sma(close, 21)\nif ta.crossover(f, s)\n    strategy.entry(\"L\", strategy.long)\nif ta.crossunder(f, s)\n    strategy.close(\"L\")\n";

    #[test]
    fn good_scripts() {
        let d = Dir::new("good");
        let s = d.check("//@version=6\nindicator(\"RSI 14\")\nplot(ta.rsi(close, 14))\n");
        assert_eq!(
            (s.code, s.out.as_str(), s.err.as_str()),
            (0, "RSI 14 (indicator) ran on 5000 candles\n", "")
        );
        let s = d.check("//@version=6\nlibrary(\"Mine\")\nexport twice(float x) => x * 2\n");
        assert_eq!((s.code, s.out.as_str()), (0, "Mine (library) ran on 5000 candles\n"));
        let s = d.check(CROSS);
        let (first, second) = s.out.trim_end().split_once('\n').unwrap();
        assert_eq!((s.code, first), (0, "Cross (strategy) ran on 5000 candles"));
        let trades: usize = second.split(' ').next().unwrap().parse().unwrap();
        assert!(trades > 50 && second.contains(" trades, net profit "), "{second}");
        // The same every time.
        assert_eq!(d.check(CROSS).out, s.out);
    }

    #[test]
    fn mistakes_have_their_place() {
        let d = Dir::new("bad");
        let head = "//@version=6\nindicator(\"t\")\n";
        for (body, says) in [
            // Syntax.
            ("x = (1 + 2\nplot(x)", "3:5: Missing ')'."),
            ("plot(close, 1 2)", "3:15: Expected ',' or ')'."),
            (
                "if close > open\nplot(close)",
                "3:1: The 'if' has nothing under it: indent its lines by 4 spaces.",
            ),
            ("x = \"open", "3:1: This string isn't closed."),
            ("x = close &", "3:11: Pine uses 'and' instead of '&&'."),
            // Names and types, also inside a call, a block and a wrapped line.
            (
                "plot(ta.sma(clse, 9))",
                "3:13: Unknown name \"clse\". Did you mean close?",
            ),
            (
                "a = 1, b = ta.smaa(close, 9)",
                "3:12: Unknown function \"ta.smaa\". Did you mean ta.sma()?",
            ),
            (
                "if close > open\n    x := 1",
                "4:5: \"x\" isn't declared yet. Declare it with \"=\" first.",
            ),
            ("plot(close,\n     color = colour)", "4:14: Unknown name \"colour\"."),
            (
                "float x = \"a\"",
                "3:7: \"x\" is declared as float, but its value is text.",
            ),
            (
                "x = 1\nx = 2",
                "4:1: \"x\" is already declared. Use := to change its value.",
            ),
            // While running.
            (
                "a = array.new<float>(2)\nif bar_index > 9\n    a.set(5, 1.0)\nplot(close)",
                "5:5: ",
            ),
            (
                "f(x) =>\n    if bar_index == 3\n        runtime.error(\"Stop\\nhere\")\n    x\nplot(f(close))",
                "5:9: Stop here",
            ),
            ("while true\n    x = 1\nplot(close)", "4:5: "),
        ] {
            let s = d.check(&format!("{head}{body}\n"));
            assert_eq!(s.code, 1, "{body}");
            assert_eq!(s.out, "", "{body}");
            // (One error, on one line. Where the message is long, its place.)
            assert!(s.err.starts_with(&format!("t.pine:{says}")), "{body}\n{}", s.err);
            assert_eq!(s.err.lines().count(), 1, "{}", s.err);
        }
        // No declaration at all, and a script saved on Windows.
        assert!(
            d.check("plot(close)")
                .err
                .starts_with("t.pine:1:1: Start the script with")
        );
        let s = d.check("\u{feff}//@version=6\r\nindicator(\"t\")\r\nplot(nope)\r\n");
        assert!(s.err.starts_with("t.pine:3:6: Unknown name \"nope\"."), "{}", s.err);
    }

    #[test]
    fn libraries() {
        let d = Dir::new("libs");
        let uses =
            |import: &str| format!("//@version=6\nindicator(\"t\")\nimport {import} as m\nplot(m.twice(close))\n");
        let lib = "//@version=6\nlibrary(\"Mine\")\nexport twice(float x) => x * 2\n";
        // One of ours; another version of it says so.
        let ta = "//@version=6\nindicator(\"t\")\nimport TradingView/ta/14 as m\nplot(m.dema(close, 9))\n";
        assert_eq!((d.check(ta).code, d.check(ta).err.as_str()), (0, ""));
        let s = d.check(&ta.replace("/14", "/13"));
        assert_eq!(s.code, 0);
        assert!(
            s.err
                .starts_with("t.pine:3:1: warning: Opentern doesn't have TradingView/ta/13"),
            "{}",
            s.err
        );
        // Not there, then beside the script.
        let s = d.check(&uses("me/Mine/1"));
        assert!(
            s.code == 1 && s.err.starts_with("t.pine:3:1: There's no library me/Mine/1"),
            "{}",
            s.err
        );
        d.write("libraries/me/Mine-1.pine", lib);
        assert_eq!(d.check(&uses("me/Mine/1")).code, 0);
        // A library's own mistakes are at the import, or at the call.
        d.write("libraries/me/Mine-2.pine", &lib.replace("x * 2", "y * 2"));
        let s = d.check(&uses("me/Mine/2"));
        assert!(
            s.err
                .starts_with("t.pine:3:1: In the library \"Mine\" (line 3): Unknown name"),
            "{}",
            s.err
        );
        d.write(
            "libraries/me/Mine-3.pine",
            "//@version=6\nlibrary(\"Mine\")\nexport twice(float x) =>\n    if bar_index > 2\n        runtime.error(\"No\")\n    x\n",
        );
        let s = d.check(&uses("me/Mine/3"));
        assert_eq!(s.err, "t.pine:4:1: In the library \"m\" (line 5): No\n");
        // A library that imports the one beside it.
        let p = d.write(
            "libraries/me/Other-1.pine",
            &uses("me/Mine/1")
                .replace("indicator", "library")
                .replace("plot", "x = "),
        );
        assert_eq!(check(&p, None).code, 0);
    }

    #[test]
    fn other_symbols_and_intervals() {
        let d = Dir::new("feeds");
        let on = |sym: &str, tf: &str| {
            d.check(&format!(
                "//@version=6\nindicator(\"t\")\nx = request.security({sym}, \"{tf}\", close)\nif barstate.islast and na(x)\n    runtime.error(\"na\")\nplot(x)\n"
            ))
        };
        // Its own symbol's days and weeks are made of the candles.
        for (sym, tf) in [
            ("syminfo.tickerid", "D"),
            ("syminfo.tickerid", "W"),
            ("\"@all:\" + syminfo.tickerid", "240"),
        ] {
            let s = on(sym, tf);
            assert_eq!((s.code, s.err.as_str()), (0, ""), "{sym} {tf}");
        }
        let s = on("\"NASDAQ:AAPL\"", "D");
        assert_eq!(s.code, 1);
        let (error, note) = s.err.split_once('\n').unwrap();
        assert_eq!(error, "t.pine:5:5: na");
        assert!(
            note.starts_with("opentern: Not checked") && note.ends_with("NASDAQ:AAPL 1D\n"),
            "{note}"
        );
        assert!(on("syminfo.tickerid", "5").err.ends_with(": 5m candles\n"));
        let s = d.check("//@version=6\nindicator(\"t\")\nf = request.footprint(100)\nplot(f.buy_volume())\n");
        assert_eq!(s.code, 0, "{}", s.err);
        assert!(s.out.contains("can't run without footprints") && s.err.ends_with(": footprints\n"));
    }

    fn csv(text: &str) -> Result<Candles, String> {
        Candles::from_csv(text, "c.csv")
    }

    #[test]
    fn candles_from_csv() {
        let tf = |s: &str| Timeframe::parse(s).unwrap();
        // TradingView's, as Unix seconds with an indicator beside, and as ISO.
        let c =
            csv("time,open,high,low,close,Volume,RSI\n1704067200,1,2,0.5,1.5,10,NaN\n1704070800,1.5,2,1,1.25,,55\n")
                .unwrap();
        assert_eq!((c.tf, c.bars.len()), (tf("1h"), 2));
        assert_eq!(
            (c.bars[0].time, c.bars[0].volume, c.bars[1].volume),
            (1_704_067_200_000, 10.0, 0.0)
        );
        let c = csv(
            "time,open,high,low,close\n2024-01-02T09:30:00-05:00,1,2,0.5,1.5\n2024-01-02T09:45:00-05:00,1,2,0.5,1.5\n",
        )
        .unwrap();
        assert_eq!((c.tf, c.bars[0].time), (tf("15m"), 1_704_205_800_000));
        // Any order and case, milliseconds, quotes, semicolons, newest first.
        let c = csv("\u{feff}\"Close\";LOW;High;Open;Date\r\n1.23456;1;2;1;1704067260000\r\n1;1;2;1;1704067200000\r\n")
            .unwrap();
        assert_eq!(
            (c.tf, c.bars[1].close, c.bars[0].time),
            (tf("1m"), 1.23456, 1_704_067_200_000)
        );
        assert!((c.env.mintick - 0.00001).abs() < 1e-12);
        // Days, however they're stamped: by date, at New York's open, at the
        // evening before (currencies, futures) and at midnight elsewhere.
        let day = |a: &str, b: &str| {
            let c = csv(&format!("time,open,high,low,close\n{a},1,2,1,1\n{b},1,2,1,1\n")).unwrap();
            assert_eq!(c.tf, tf("1D"), "{a}");
            c.bars[0].time
        };
        let tuesday = 1_704_153_600_000;
        assert_eq!(day("2024-01-02", "2024-01-03"), tuesday);
        assert_eq!(day("1704205800", "1704292200"), tuesday);
        assert_eq!(day("2024-01-01T17:00:00-05:00", "2024-01-02T17:00:00-05:00"), tuesday);
        assert_eq!(day("1704146400", "1704232800"), tuesday);
        assert_eq!(day("2024-01-02T00:00:00+05:30", "2024-01-03T00:00:00+05:30"), tuesday);
        // Weeks and months; a night between a stock's hours.
        let of = |times: &[&str]| {
            let rows: String = times.iter().map(|t| format!("{t},1,2,1,1\n")).collect();
            csv(&format!("time,open,high,low,close\n{rows}")).unwrap().tf
        };
        assert_eq!(of(&["2024-01-01", "2024-01-08"]), tf("1W"));
        assert_eq!(of(&["2024-01-01", "2024-02-01", "2024-03-01"]), tf("1M"));
        assert_eq!(of(&["2024-02-01", "2024-03-01"]), tf("1M"));
        assert_eq!(of(&["2024-01-01", "2024-04-01"]), tf("3M"));
        assert_eq!(
            of(&["2024-01-02 14:30", "2024-01-02 18:30", "2024-01-03 14:30"]),
            tf("4h")
        );
        assert_eq!(of(&["2024-01-05", "2024-01-08", "2024-01-09", "2024-01-10"]), tf("1D"));
    }

    #[test]
    fn bad_csv_says_which_line() {
        let head = "time,open,high,low,close,volume\n2024-01-01,1,2,1,1,5\n";
        for (text, says) in [
            ("", "c.csv is empty."),
            (
                "time,open,high,low\n",
                "line 1: the first row has to name the columns time, open, high, low and close (close is missing).",
            ),
            ("1704067200,1,2,1,1\n", "line 1: the first row"),
            (&format!("{head}\nsoon,1,2,1,1,5\n"), "line 4: \"soon\" isn't a time."),
            (
                &format!("{head}2024-01-02,1,x,1,1,5\n"),
                "line 3: the high \"x\" isn't a number.",
            ),
            (
                &format!("{head}2024-01-02,1,2\n"),
                "line 3: the low \"\" isn't a number.",
            ),
            (
                &format!("{head}2024-01-02,1,2,1,NaN,5\n"),
                "line 3: the close \"NaN\" isn't a number.",
            ),
            (&format!("{head}2024-01-02,1,2,1,1,lots\n"), "line 3: the volume"),
            (
                &format!("{head}2024-01-02,3,2,1,1,5\n"),
                "line 3: the open, high, low and close don't fit",
            ),
            (
                &format!("{head}2024-01-02,1,2,1,1,5\n2024-01-02,1,2,1,1,5\n"),
                "line 4: its time isn't in order",
            ),
            (head, "c.csv needs at least two candles."),
        ] {
            let e = csv(text).err().unwrap_or_else(|| panic!("{text}"));
            assert!(e.starts_with("c.csv") && e.contains(says), "{text}\n{e}");
        }
    }

    /// What the agent's `export` writes reads back as it was.
    #[test]
    fn our_own_export_reads_back() {
        for tf in ["1h", "1D", "1W", "1M"] {
            let tf = Timeframe::parse(tf).unwrap();
            for sym in ["BINANCE:BTCUSDT", "OANDA:EURUSD"] {
                let bars = opentern_data::demo::history_to(&opentern_core::Symbol::bare(sym), tf, 200, MADE_UP_TO);
                let text = crate::claude::analyst::bars_csv(&bars) + "# history starts at 2020-01-01T00:00:00Z\n";
                let c = csv(&text).unwrap();
                assert_eq!((c.tf, &c.bars), (tf, &bars), "{sym}");
            }
        }
    }

    #[test]
    fn a_csv_is_what_it_runs_on() {
        let d = Dir::new("csv");
        let p = d.write("t.pine", CROSS);
        let rows: String = (0..300)
            .map(|i| {
                let c = 100.0 + 10.0 * (i as f64 / 9.0).sin();
                format!("{},{c},{c},{c},{c}\n", 1_704_067_200 + i * 300)
            })
            .collect();
        let c = d.write("c.csv", &format!("time,open,high,low,close\n{rows}"));
        let s = check(&p, Some(&c));
        assert!(
            s.code == 0 && s.out.starts_with("Cross (strategy) ran on 300 candles\n"),
            "{s:?}"
        );
        // The file's fault, not the script's.
        let c = d.write("bad.csv", "time,open\n");
        let s = check(&p, Some(&c));
        assert_eq!((s.code, s.out.as_str(), s.err.lines().count()), (2, "", 1));
        assert_eq!(check(&p, Some(&d.0.join("none.csv"))).code, 2);
    }

    #[test]
    fn the_command_itself() {
        let args = |a: &[&str]| files(a.iter().map(OsString::from).collect());
        assert_eq!(args(&["--check-pine", "a.pine"]).unwrap(), ("a.pine".into(), None));
        let both = ("a.pine".into(), Some("b.csv".into()));
        assert_eq!(args(&["--bars", "b.csv", "--check-pine", "a.pine"]).unwrap(), both);
        for bad in [
            &["--check-pine"][..],
            &["--check-pine", "a.pine", "--bars"],
            &["--check-pine", "a.pine", "b.pine"],
            &["--check-pine", "a.pine", "--check-pine", "b.pine"],
            &["--check-pine", "a.pine", "--demo"],
        ] {
            assert!(args(bad).is_err(), "{bad:?}");
        }
        assert!(from_args([OsString::from("--demo")].into_iter()).is_none());
        let d = Dir::new("command");
        let s = check(&d.write("a.py", "print(1)"), None);
        assert!(s.code == 2 && s.err.contains("isn't a Pine script"), "{s:?}");
        assert_eq!(check(&d.0.join("none.pine"), None).code, 2);
        std::fs::write(d.0.join("b.pine"), [0xff, 0xfe, 0]).unwrap();
        assert!(check(&d.0.join("b.pine"), None).err.contains("isn't UTF-8"));
    }

    #[test]
    fn the_conformance_corpus_passes() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pine/tests/corpus");
        let files: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).collect();
        let files: Vec<&PathBuf> = files
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e == "pine"))
            .collect();
        assert!(files.len() > 80);
        let bad: String = files
            .iter()
            .map(|p| check(p, None))
            .filter(|s| s.code != 0)
            .map(|s| s.err)
            .collect();
        assert!(bad.is_empty(), "{bad}");
    }
}
