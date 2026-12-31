//! Opentern's Pine Script®-compatible engine.
//!
//! Source goes through [`lexer`] (logical lines), [`parser`] (syntax tree),
//! then [`compile`] resolves every name to a slot, folds constants, reads
//! the declarations (`indicator`, `input.*`, `plot`, …) into a study
//! [`Meta`], and gives each `ta.*` call and each user-function call site
//! its own state, as Pine does. [`run`] executes the result bar by bar on
//! the shared series runtime; its state is a plain `Clone` value, so the
//! forming bar is computed on a copy and thrown away (Pine's rollback).
//!
//! Pine Script® and TradingView® are trademarks of TradingView, Inc. This is
//! an independent implementation written from the public reference manual.

mod args;
mod ast;
mod compile;
// Arrays, maps, matrices and drawings land with Phase 10.
#[allow(dead_code)]
mod heap;
mod lexer;
pub mod libs;
mod natives;
mod parser;
mod run;
mod slice;
mod value;

use opentern_series::study::{Factory, Inputs, Meta};
use std::sync::Arc;

pub use compile::{DrawOrder, Kind, Layer};
pub use opentern_series::drawings::{Drawings, Label, Line, Linefill, PineBox, Polyline, Table, TableCell, XLoc};
pub use run::{Alert, PineStudy};
pub use value::V;

/// What the Script Editor offers as you type Pine.
pub struct Completion {
    pub name: String,
    /// A function's parameters; `None` for a variable or a constant.
    pub params: Option<&'static [&'static str]>,
}

/// Every built-in name for completions: functions with their parameters,
/// the bar's values, built-in variables and the common constants.
pub fn completions() -> Vec<Completion> {
    let mut out: Vec<Completion> = natives::signatures()
        .into_iter()
        .map(|(name, params, var)| Completion {
            name: name.to_string(),
            params: (!var).then_some(params),
        })
        .collect();
    let values = [
        "open",
        "high",
        "low",
        "close",
        "volume",
        "hl2",
        "hlc3",
        "ohlc4",
        "hlcc4",
        "time",
        "time_close",
        "bar_index",
        "last_bar_index",
        "na",
    ];
    let constants = [
        "math.pi",
        "math.e",
        "math.phi",
        "math.rphi",
        "strategy.long",
        "strategy.short",
        "strategy.fixed",
        "strategy.cash",
        "strategy.percent_of_equity",
        "plot.style_line",
        "plot.style_linebr",
        "plot.style_stepline",
        "plot.style_histogram",
        "plot.style_columns",
        "plot.style_area",
        "plot.style_areabr",
        "plot.style_circles",
        "plot.style_cross",
        "shape.triangleup",
        "shape.triangledown",
        "shape.arrowup",
        "shape.arrowdown",
        "shape.circle",
        "shape.cross",
        "shape.xcross",
        "shape.square",
        "shape.diamond",
        "shape.flag",
        "shape.labelup",
        "shape.labeldown",
        "location.abovebar",
        "location.belowbar",
        "location.top",
        "location.bottom",
        "location.absolute",
        "size.tiny",
        "size.small",
        "size.normal",
        "size.large",
        "size.huge",
        "size.auto",
        "line.style_solid",
        "line.style_dashed",
        "line.style_dotted",
        "line.style_arrow_left",
        "line.style_arrow_right",
        "line.style_arrow_both",
        "hline.style_solid",
        "hline.style_dashed",
        "hline.style_dotted",
        "extend.none",
        "extend.left",
        "extend.right",
        "extend.both",
        "xloc.bar_index",
        "xloc.bar_time",
        "yloc.price",
        "yloc.abovebar",
        "yloc.belowbar",
        "label.style_label_up",
        "label.style_label_down",
        "label.style_label_left",
        "label.style_label_right",
        "label.style_label_center",
        "label.style_none",
        "label.style_circle",
        "label.style_square",
        "label.style_triangleup",
        "label.style_triangledown",
        "label.style_arrowup",
        "label.style_arrowdown",
        "position.top_left",
        "position.top_center",
        "position.top_right",
        "position.middle_left",
        "position.middle_center",
        "position.middle_right",
        "position.bottom_left",
        "position.bottom_center",
        "position.bottom_right",
        "text.align_left",
        "text.align_center",
        "text.align_right",
        "display.all",
        "display.none",
        "display.data_window",
        "display.pane",
        "display.status_line",
        "format.price",
        "format.percent",
        "format.volume",
        "format.inherit",
        "alert.freq_once_per_bar",
        "alert.freq_once_per_bar_close",
        "alert.freq_all",
        "barmerge.gaps_on",
        "barmerge.gaps_off",
        "barmerge.lookahead_on",
        "barmerge.lookahead_off",
        "dayofweek.sunday",
        "dayofweek.monday",
        "dayofweek.tuesday",
        "dayofweek.wednesday",
        "dayofweek.thursday",
        "dayofweek.friday",
        "dayofweek.saturday",
        "order.ascending",
        "order.descending",
        "currency.USD",
        "currency.EUR",
        "currency.INR",
    ];
    out.extend(values.iter().chain(constants.iter()).map(|n| Completion {
        name: n.to_string(),
        params: None,
    }));
    out.extend(value::COLORS.iter().map(|(n, _)| Completion {
        name: format!("color.{n}"),
        params: None,
    }));
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    out
}

/// A place in the source, both 1-based; a column of 0 isn't known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct At {
    pub line: usize,
    pub col: usize,
}

/// A compile or runtime error, with the 1-based source line and column
/// (in characters; 0 when only the line is known).
#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    pub line: usize,
    pub col: usize,
    pub message: String,
}

impl Error {
    pub fn at(line: usize, message: impl Into<String>) -> Error {
        Error {
            line,
            col: 0,
            message: message.into(),
        }
    }

    pub(crate) fn on(at: At, message: impl Into<String>) -> Error {
        Error {
            line: at.line,
            col: at.col,
            message: message.into(),
        }
    }

    /// Its line and column in `src`, for a list other programs read: with
    /// only the line known, where that line's text starts.
    pub fn place(&self, src: &str) -> (usize, usize) {
        place(src, self.line, self.col)
    }
}

fn place(src: &str, line: usize, col: usize) -> (usize, usize) {
    let line = line.max(1);
    if col > 0 {
        return (line, col);
    }
    let text = src.trim_start_matches('\u{feff}').lines().nth(line - 1).unwrap_or("");
    let lead = text.chars().take_while(|c| c.is_whitespace()).count();
    (line, if text.trim().is_empty() { 1 } else { lead + 1 })
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line > 0 {
            write!(f, "Line {}: {}", self.line, self.message)
        } else {
            f.write_str(&self.message)
        }
    }
}

/// What a script knows about the chart it runs on (`syminfo.*`).
#[derive(Clone, Debug)]
pub struct Env {
    /// `EXCHANGE:TICKER`.
    pub tickerid: String,
    pub description: String,
    pub mintick: f64,
    pub currency: String,
    /// "crypto", "stock", "fund", "index", "forex", "futures".
    pub kind: String,
    /// `syminfo.mincontract`, the lot step; 0 = by `kind` (see
    /// `opentern_engine::min_qty_for`).
    pub min_qty: f64,
    /// The exchange's timezone (IANA name).
    pub timezone: String,
    /// The user's libraries `import` can use, as (key, source): the key is
    /// the import path (`Author/Name/3`) for a file at
    /// `libraries/Author/Name-3.pine` in the scripts folder
    /// ([`libs::versioned_path`]), else its `library()` title.
    pub libraries: Vec<(String, String)>,
    /// Bars of other symbols and timeframes for `request.security`, filled
    /// by the app on demand (see [`PineStudy::wanted`]).
    pub feeds: Feeds,
    /// Footprints for `request.footprint`, filled by the app on demand (see
    /// [`PineStudy::prints`]).
    pub prints: Prints,
}

/// Which footprints a script asked for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PrintKey {
    /// The symbol as the script wrote it.
    pub symbol: String,
    pub tf: opentern_core::Timeframe,
    /// Ticks to a row.
    pub ticks: u32,
}

/// Why there are no footprints at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoPrints {
    Loading,
    /// Too short or too long an interval.
    Interval,
    /// The symbol's exchange doesn't say who started its trades.
    Unsupported,
}

impl NoPrints {
    /// What a script that reads one anyway stops with.
    pub fn says(self) -> &'static str {
        match self {
            NoPrints::Loading => "The footprint data is still loading.",
            NoPrints::Interval => "Footprints need an interval from 1 minute to 1 day.",
            NoPrints::Unsupported => "Footprint data isn't available for this symbol.",
        }
    }
}

/// The footprints there are for one [`PrintKey`], by bar time.
#[derive(Clone, Debug, Default)]
pub struct PrintSet {
    pub bars: Arc<std::collections::HashMap<i64, Arc<opentern_core::footprint::Footprint>>>,
    pub none: Option<NoPrints>,
    /// The price step the rows were counted in (0: the script's mintick).
    pub tick: f64,
}

/// A footprint a script asked for, and on which bars (with their ends;
/// the newest few thousand).
#[derive(Clone, Debug)]
pub struct PrintWant {
    pub key: PrintKey,
    pub bars: Vec<(opentern_core::Bar, i64)>,
}

/// Shared as [`Feeds`] are.
pub type Prints = Arc<std::sync::RwLock<std::collections::HashMap<PrintKey, PrintSet>>>;

/// Other series by [`feed_key`]: shared between the app (which fills it)
/// and every script compiled with it.
pub type Feeds = Arc<std::sync::RwLock<std::collections::HashMap<String, Arc<Vec<opentern_core::Bar>>>>>;

/// A series a script reads or could use: a symbol as the script wrote it, a
/// timeframe, and how its bars are made.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Want {
    pub symbol: String,
    pub tf: opentern_core::Timeframe,
    pub cut: Cut,
}

/// How a feed's bars differ from the symbol's plain ones: like the bars of
/// the chart they continue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Cut {
    /// Adjusted for the chart's dividends (`About::adjusted`).
    pub adjusted: Option<u64>,
    /// With pre- and after-hours bars.
    pub extended: bool,
}

impl Want {
    pub fn plain(symbol: &str, tf: opentern_core::Timeframe) -> Want {
        Want {
            symbol: symbol.into(),
            tf,
            cut: Cut::default(),
        }
    }

    /// Where it is in [`Feeds`]. A symbol's plain bars, its adjusted ones
    /// and those with extended hours are apart.
    pub fn key(&self) -> String {
        let mut k = feed_key(&self.symbol, self.tf);
        if let Some(id) = self.cut.adjusted {
            k.push_str(&format!("|adj:{id:x}"));
        }
        if self.cut.extended {
            k.push_str("|ext");
        }
        k
    }
}

/// The key of a plain feed: the symbol as the script wrote it, and the timeframe.
pub fn feed_key(symbol: &str, tf: opentern_core::Timeframe) -> String {
    format!("{symbol}|{}", tf.label())
}

/// A timeframe as Pine writes it ("60", "D", "1W", "15S").
pub fn parse_timeframe(s: &str) -> Option<opentern_core::Timeframe> {
    natives::parse_tf(s)
}

/// The Pine string for a timeframe choice.
pub fn timeframe_string(tf: opentern_core::Timeframe, version: u8) -> String {
    natives::tf_string(tf, version)
}

/// Reads a saved input.time timestamp, including legacy exchange-local text.
pub fn parse_input_time(text: &str, exchange_zone: &jiff::tz::TimeZone) -> Option<i64> {
    text.trim()
        .parse::<i64>()
        .ok()
        .or_else(|| natives::parse_date(text, exchange_zone))
}

impl Default for Env {
    fn default() -> Self {
        Env {
            tickerid: "DEMO:DEMO".into(),
            description: String::new(),
            mintick: 0.01,
            currency: "USD".into(),
            kind: "crypto".into(),
            min_qty: 0.0,
            timezone: "UTC".into(),
            libraries: Vec::new(),
            feeds: Feeds::default(),
            prints: Prints::default(),
        }
    }
}

impl Env {
    /// The minimum quantity strategies round to.
    pub fn mincontract(&self) -> f64 {
        if self.min_qty > 0.0 {
            self.min_qty
        } else {
            opentern_engine::min_qty_for(&self.kind)
        }
    }

    pub fn ticker(&self) -> &str {
        self.tickerid.rsplit(':').next().unwrap_or(&self.tickerid)
    }

    pub fn prefix(&self) -> &str {
        self.tickerid.split_once(':').map(|(a, _)| a).unwrap_or("")
    }
}

/// A compiled script, ready to run on any series.
#[derive(Clone)]
pub struct Script {
    prog: Arc<compile::Program>,
    meta: &'static Meta,
}

impl Script {
    /// The study declaration: inputs, plots, levels and fills.
    pub fn meta(&self) -> &'static Meta {
        self.meta
    }

    pub fn kind(&self) -> Kind {
        self.prog.kind
    }

    pub fn title(&self) -> &str {
        &self.prog.title
    }

    /// What there is to tell about how it runs (an import that got another
    /// version), with the script's line. It's in the study's log too.
    pub fn notes(&self) -> &[Error] {
        &self.prog.notes
    }

    /// `strategy(...)` arguments, as JSON for `opentern_engine::Props`.
    pub fn strategy_props(&self) -> Option<&serde_json::Value> {
        (self.prog.kind == Kind::Strategy).then_some(&self.prog.props)
    }

    /// The same script with some `strategy(...)` properties replaced (the
    /// Strategy Tester's Properties): `overrides` is a JSON object with
    /// the same keys as the declaration (`initial_capital`,
    /// `default_qty_type`, `commission_value`, …).
    pub fn with_props(&self, overrides: &serde_json::Value) -> Script {
        let Some(over) = overrides.as_object().filter(|o| !o.is_empty()) else {
            return self.clone();
        };
        let mut prog = (*self.prog).clone();
        if let serde_json::Value::Object(m) = &mut prog.props {
            for (k, v) in over {
                m.insert(k.clone(), v.clone());
            }
        } else {
            prog.props = overrides.clone();
        }
        Script {
            prog: Arc::new(prog),
            meta: self.meta,
        }
    }

    /// Builds a fresh study for given inputs.
    pub fn factory(&self) -> Factory {
        let prog = self.prog.clone();
        Arc::new(move |inputs: &Inputs| Box::new(PineStudy::new(prog.clone(), inputs)) as _)
    }

    /// A study with the default inputs (tests, screeners).
    pub fn study(&self, inputs: &Inputs) -> PineStudy {
        PineStudy::new(self.prog.clone(), inputs)
    }

    /// The `alertcondition` titles, in order.
    pub fn alert_conditions(&self) -> Vec<String> {
        self.prog.alertconditions.iter().map(|a| a.title.clone()).collect()
    }
}

/// Compiles Pine source. `file` names the study (`pine:<file>`).
pub fn compile(src: &str, file: &str, env: Env) -> Result<Script, Error> {
    // Deeply nested scripts need more stack than some callers have.
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .name("pine-compile".into())
            .stack_size(32 << 20)
            .spawn_scoped(s, || compile_here(src, file, env))
            .map_err(|e| Error::at(0, format!("Couldn't compile the script: {e}")))?
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}

fn compile_here(src: &str, file: &str, env: Env) -> Result<Script, Error> {
    let src = src.trim_start_matches('\u{feff}');
    let lines = lexer::lines(src)?;
    let version = version_of(src);
    let ast = parser::Parser::new(lines).program()?;
    if version >= 5 {
        compile::twice(&ast)?;
    }
    let _repeats = args::Repeats::allow(version < 6);
    let prog = compile::compile(&ast, version, env, file)?;
    let meta = compile::meta(&prog, file);
    Ok(Script {
        prog: Arc::new(prog),
        meta,
    })
}

/// The title of a library script (`library("Title")`), if it is one.
pub fn library_title(src: &str) -> Option<String> {
    let lines = lexer::lines(src.trim_start_matches('\u{feff}')).ok()?;
    let ast = parser::Parser::new(lines).program().ok()?;
    ast.iter().find_map(|s| match s {
        ast::Stmt::Expr(ast::Expr::Call { callee, args }, _) if callee == "library" => {
            let a = args
                .iter()
                .find(|a| a.name.as_deref() == Some("title"))
                .or(args.first())?;
            match &a.value {
                ast::Expr::Str(s) => Some(s.to_string()),
                _ => None,
            }
        }
        _ => None,
    })
}

/// `//@version=N`, 5 when missing (and for anything older, which is
/// close enough for most v4 scripts that compile at all).
fn version_of(src: &str) -> u8 {
    for l in src
        .lines()
        .filter(|l| l.trim_start_matches(['\u{feff}', ' ', '\t']).starts_with("//"))
    {
        let t = l.trim().trim_start_matches(['\u{feff}', '/']).trim();
        // `//@version = 4` counts too.
        let after = t.strip_prefix("@version").map(str::trim_start);
        if let Some(v) = after.and_then(|v| v.strip_prefix('=')) {
            let digits: String = v.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
            return digits.parse().unwrap_or(5);
        }
    }
    5
}

#[cfg(test)]
mod hunt;
#[cfg(test)]
mod tests;
