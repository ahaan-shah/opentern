//! The Screener tab: a list of symbols (a watchlist or a preset), each
//! fetched once and measured (last, change, performance, volume, RSI,
//! distance from moving averages, ATR), plus a column for each script
//! added (a built-in or a Pine script with its own inputs, run on every
//! symbol on a thread pool, in the AmiBroker "exploration" spirit).
//! Filters keep the rows that match; clicking a row opens it on the chart.

use crate::app::App;
use crate::claude::cursor;
use crate::dialogs::{Modal, TemplateKind};
use crate::i18n::{msg, nt, tr, trf, trm};
use crate::icons::ph;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::universe::Universe;
use egui::{Align, Layout, Sense, Ui, vec2};
use opentern_core::calendar::Market;
use opentern_core::{AssetKind, Bar, Symbol, Timeframe};
use opentern_data::Request;
use opentern_pine::Want;
use opentern_series::Instance;
use opentern_series::study::{Inputs, Value, sessions};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

mod live;

/// Bars fetched per symbol (enough for a 200 SMA with room to warm up).
const BARS: usize = 400;

/// The most indicator boxes (script columns) at once.
pub const MAX_SCRIPTS: usize = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "FieldRepr", into = "FieldRepr")]
pub enum Field {
    Last,
    Change,
    PerfWeek,
    PerfMonth,
    PerfHalf,
    PerfYear,
    Volume,
    RelVolume,
    Rsi,
    Sma50,
    Sma200,
    Atr,
    /// The script column at this index of `ScreenSetup::scripts`.
    Script(u8),
}

/// How a `Field` is saved. "Script" is a save from before several script
/// columns (Dec 2026): the first one.
#[derive(Clone, Copy, Serialize, Deserialize)]
enum FieldRepr {
    Last,
    Change,
    PerfWeek,
    PerfMonth,
    PerfHalf,
    PerfYear,
    Volume,
    RelVolume,
    Rsi,
    Sma50,
    Sma200,
    Atr,
    Script,
    ScriptCol(u8),
}

impl From<FieldRepr> for Field {
    fn from(r: FieldRepr) -> Field {
        match r {
            FieldRepr::Last => Field::Last,
            FieldRepr::Change => Field::Change,
            FieldRepr::PerfWeek => Field::PerfWeek,
            FieldRepr::PerfMonth => Field::PerfMonth,
            FieldRepr::PerfHalf => Field::PerfHalf,
            FieldRepr::PerfYear => Field::PerfYear,
            FieldRepr::Volume => Field::Volume,
            FieldRepr::RelVolume => Field::RelVolume,
            FieldRepr::Rsi => Field::Rsi,
            FieldRepr::Sma50 => Field::Sma50,
            FieldRepr::Sma200 => Field::Sma200,
            FieldRepr::Atr => Field::Atr,
            FieldRepr::Script => Field::Script(0),
            FieldRepr::ScriptCol(i) => Field::Script(i),
        }
    }
}

impl From<Field> for FieldRepr {
    fn from(f: Field) -> FieldRepr {
        match f {
            Field::Last => FieldRepr::Last,
            Field::Change => FieldRepr::Change,
            Field::PerfWeek => FieldRepr::PerfWeek,
            Field::PerfMonth => FieldRepr::PerfMonth,
            Field::PerfHalf => FieldRepr::PerfHalf,
            Field::PerfYear => FieldRepr::PerfYear,
            Field::Volume => FieldRepr::Volume,
            Field::RelVolume => FieldRepr::RelVolume,
            Field::Rsi => FieldRepr::Rsi,
            Field::Sma50 => FieldRepr::Sma50,
            Field::Sma200 => FieldRepr::Sma200,
            Field::Atr => FieldRepr::Atr,
            Field::Script(i) => FieldRepr::ScriptCol(i),
        }
    }
}

impl Field {
    /// The columns every run has (script columns come after them).
    pub const FIXED: [Field; 12] = [
        Field::Last,
        Field::Change,
        Field::PerfWeek,
        Field::PerfMonth,
        Field::PerfHalf,
        Field::PerfYear,
        Field::Volume,
        Field::RelVolume,
        Field::Rsi,
        Field::Sma50,
        Field::Sma200,
        Field::Atr,
    ];

    /// The fixed columns, then one per indicator box with a script in it.
    pub fn all(scripts: &[ScriptCol]) -> Vec<Field> {
        let cols = scripts
            .iter()
            .enumerate()
            .take(MAX_SCRIPTS)
            .filter(|(_, c)| c.script != ScreenScript::None)
            .map(|(i, _)| Field::Script(i as u8));
        Field::FIXED.into_iter().chain(cols).collect()
    }

    /// The agent's name for it: `rsi`, `perf_week`, `script` (the first
    /// script column), `script_2`, …
    pub fn key(self) -> String {
        match self {
            Field::Script(0) => "script".into(),
            Field::Script(i) => format!("script_{}", i + 1),
            f => {
                let d = format!("{f:?}");
                let mut out = String::new();
                for (k, c) in d.char_indices() {
                    if c.is_uppercase() && k > 0 {
                        out.push('_');
                    }
                    out.push(c.to_ascii_lowercase());
                }
                out
            }
        }
    }

    /// A fixed column's name (a script column's comes from its script:
    /// `App::screen_col_name`).
    pub fn name(self) -> &'static str {
        match self {
            Field::Last => nt!("Price"),
            Field::Change => nt!("Change %"),
            Field::PerfWeek => nt!("Perf 1W %"),
            Field::PerfMonth => nt!("Perf 1M %"),
            Field::PerfHalf => nt!("Perf 6M %"),
            Field::PerfYear => nt!("Perf 1Y %"),
            Field::Volume => nt!("Volume"),
            Field::RelVolume => nt!("Rel volume"),
            Field::Rsi => nt!("RSI (14)"),
            Field::Sma50 => nt!("vs SMA 50 %"),
            Field::Sma200 => nt!("vs SMA 200 %"),
            Field::Atr => nt!("ATR %"),
            Field::Script(_) => nt!("Script"),
        }
    }

    /// Its heading in the table: the cells say what's a %, and the full name
    /// is on hover.
    fn head(self) -> &'static str {
        match self {
            Field::PerfWeek => "1W",
            Field::PerfMonth => "1M",
            Field::PerfHalf => "6M",
            Field::PerfYear => "1Y",
            f => tr(f.name()).trim_end_matches('%').trim_end(),
        }
    }

    fn pct(self) -> bool {
        matches!(
            self,
            Field::Change
                | Field::PerfWeek
                | Field::PerfMonth
                | Field::PerfHalf
                | Field::PerfYear
                | Field::Sma50
                | Field::Sma200
                | Field::Atr
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    Above,
    Below,
    /// Above now and at or below one bar before, on one of the last
    /// `within` bars.
    CrossedAbove,
    CrossedBelow,
}

impl Op {
    pub const ALL: [Op; 4] = [Op::Above, Op::Below, Op::CrossedAbove, Op::CrossedBelow];

    pub fn name(self) -> &'static str {
        match self {
            Op::Above => nt!("above"),
            Op::Below => nt!("below"),
            Op::CrossedAbove => nt!("crossed above"),
            Op::CrossedBelow => nt!("crossed below"),
        }
    }

    /// The agent's name for it.
    pub fn key(self) -> &'static str {
        match self {
            Op::Above => "above",
            Op::Below => "below",
            Op::CrossedAbove => "crossed_above",
            Op::CrossedBelow => "crossed_below",
        }
    }

    pub fn crosses(self) -> bool {
        matches!(self, Op::CrossedAbove | Op::CrossedBelow)
    }
}

/// The most bars a cross may be looked for in.
pub const MAX_WITHIN: u32 = 20;

/// Values kept per column: enough for a cross `MAX_WITHIN` bars back,
/// one more when the forming bar is skipped.
const KEEP: usize = MAX_WITHIN as usize + 2;
/// How many bars a row's small chart shows.
const TREND: usize = 30;

fn one() -> u32 {
    1
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Filter {
    pub field: Field,
    pub op: Op,
    pub value: f64,
    /// Another column to compare with instead of `value` ("RSI crossed
    /// above its MA", "Price above SMA").
    #[serde(default)]
    pub against: Option<Field>,
    /// For a cross: on one of the last this many bars.
    #[serde(default = "one")]
    pub within: u32,
    /// Leave out the bar that's still forming (a cross at noon on a daily
    /// bar can undo itself by the close).
    #[serde(default)]
    pub closed: bool,
}

impl Filter {
    pub fn new(field: Field, op: Op, value: f64) -> Filter {
        Filter {
            field,
            op,
            value,
            against: None,
            within: 1,
            closed: false,
        }
    }
}

/// What a script column runs (`None` only in old saves).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum ScreenScript {
    #[default]
    None,
    /// A built-in by id, and which plot to read.
    Builtin(String, usize),
    /// A Pine file in the scripts folder, and which plot.
    Pine(String, usize),
}

/// An indicator box: its script and plot (`None`: empty, no column), and
/// its inputs (`None`: the script's defaults, or a built-in's saved
/// defaults).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScriptCol {
    pub script: ScreenScript,
    #[serde(default)]
    pub inputs: Option<Inputs>,
}

impl ScriptCol {
    pub fn new(script: ScreenScript) -> ScriptCol {
        ScriptCol { script, inputs: None }
    }

    pub fn plot(&self) -> usize {
        match &self.script {
            ScreenScript::Builtin(_, p) | ScreenScript::Pine(_, p) => *p,
            ScreenScript::None => 0,
        }
    }

    pub fn set_plot(&mut self, plot: usize) {
        if let ScreenScript::Builtin(_, p) | ScreenScript::Pine(_, p) = &mut self.script {
            *p = plot;
        }
    }
}

/// Saved between launches (settings key `screener`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenSetup {
    pub universe: Universe,
    pub tf: String,
    pub filters: Vec<Filter>,
    /// The indicator boxes, in order; each with a script is a column. The
    /// toolbar always shows at least one.
    pub scripts: Vec<ScriptCol>,
    /// Columns kept out of the table (Hidden, top right).
    pub hidden: Vec<Field>,
    /// Kept up to date while it shows (`live.rs`). Off until asked for:
    /// it uses the data services' limits.
    pub live: bool,
    /// The one script column of saves before Dec 2026 (moved into
    /// `scripts` on load).
    #[serde(skip_serializing)]
    script: ScreenScript,
}

/// A saved screen (template kind `screener`): what to measure and which
/// rows to keep, not where or how often.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenTemplate {
    pub scripts: Vec<ScriptCol>,
    pub filters: Vec<Filter>,
    pub hidden: Vec<Field>,
}

impl ScreenTemplate {
    /// Nothing set up: no indicator and no filter.
    pub fn is_empty(&self) -> bool {
        self.scripts.is_empty() && self.filters.is_empty()
    }
}

impl ScreenSetup {
    /// This setup as a template. Empty boxes at the end are left out (the
    /// toolbar always shows one).
    pub(crate) fn template(&self) -> ScreenTemplate {
        let full = self
            .scripts
            .iter()
            .rposition(|c| c.script != ScreenScript::None)
            .map_or(0, |i| i + 1);
        ScreenTemplate {
            scripts: self.scripts[..full].to_vec(),
            filters: self.filters.clone(),
            hidden: self.hidden.clone(),
        }
    }

    /// Takes a template's indicators, filters and hidden columns in place
    /// of its own; the list and the interval stay.
    pub(crate) fn with_template(mut self, tpl: ScreenTemplate) -> ScreenSetup {
        self.scripts = tpl.scripts;
        self.filters = tpl.filters;
        self.hidden = tpl.hidden;
        self.migrated()
    }

    /// An old save's single script becomes the first box; filters on
    /// columns that are gone go.
    pub(crate) fn migrated(mut self) -> ScreenSetup {
        let old = std::mem::take(&mut self.script);
        if self.scripts.is_empty() && old != ScreenScript::None {
            self.scripts.push(ScriptCol::new(old));
        }
        self.scripts.truncate(MAX_SCRIPTS);
        let cols = Field::all(&self.scripts);
        let fine = |f: &Field| !matches!(f, Field::Script(_)) || cols.contains(f);
        self.filters
            .retain(|f| fine(&f.field) && f.against.as_ref().is_none_or(fine));
        self
    }

    /// Takes away box `i`; filters on its column go, and ones on later
    /// columns follow them down.
    pub fn remove_script(&mut self, i: usize) {
        if i >= self.scripts.len() {
            return;
        }
        self.scripts.remove(i);
        let gone = Field::Script(i as u8);
        self.filters.retain(|f| f.field != gone && f.against != Some(gone));
        self.hidden.retain(|f| *f != gone);
        let down = |f: &mut Field| {
            if let Field::Script(k) = f
                && *k as usize > i
            {
                *k -= 1;
            }
        };
        for f in &mut self.filters {
            down(&mut f.field);
            if let Some(a) = &mut f.against {
                down(a);
            }
        }
        for f in &mut self.hidden {
            down(f);
        }
    }
}

impl Default for ScreenSetup {
    fn default() -> Self {
        ScreenSetup {
            universe: Universe::First,
            tf: "1D".into(),
            filters: Vec::new(),
            scripts: Vec::new(),
            hidden: Vec::new(),
            live: false,
            script: ScreenScript::None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Row {
    pub symbol: Symbol,
    /// The custom index whose members are screened: it has a card above
    /// them, and the filters leave it alone.
    pub whole: bool,
    pub values: HashMap<Field, f64>,
    /// Each column's last values, oldest first, all the same length and
    /// ending on the latest bar (NaN where there's none).
    pub series: HashMap<Field, Vec<f64>>,
    /// The last `TREND` closes, for the small chart.
    pub trend: Vec<f64>,
    /// The latest bar is still forming.
    pub forming: bool,
    pub error: Option<String>,
    pub done: bool,
    market: Market,
    /// How late its live prices come (ms).
    late: i64,
    /// Its bars, kept live (`live.rs`), and how often they've changed.
    bars: Option<Arc<Vec<Bar>>>,
    stamp: u64,
    /// The `stamp` its columns are worked out for.
    worked: u64,
    /// When its bars are from, when they were last asked for, and when a
    /// live price was last seen (ms).
    fetched_at: i64,
    asked_at: i64,
    seen_at: i64,
    /// A refresh of its bars is out.
    out: bool,
    /// Its bars are needed again soon.
    due: bool,
    /// Its newest bar was begun by a live price: the volume isn't known.
    begun: bool,
    /// Since when its live price has been on another footing (a split).
    odd_at: i64,
    /// Answers in a row that seemed older than what it has.
    refused: u8,
}

impl Row {
    fn new(symbol: Symbol, whole: bool) -> Row {
        Row {
            market: Market::of(&symbol),
            late: opentern_data::hub::late(&symbol),
            symbol,
            whole,
            values: HashMap::new(),
            series: HashMap::new(),
            trend: Vec::new(),
            forming: false,
            error: None,
            done: false,
            bars: None,
            stamp: 0,
            worked: 0,
            fetched_at: 0,
            asked_at: 0,
            seen_at: 0,
            out: false,
            due: false,
            begun: false,
            odd_at: 0,
            refused: 0,
        }
    }

    pub fn get(&self, f: Field) -> f64 {
        self.values.get(&f).copied().unwrap_or(f64::NAN)
    }

    pub(crate) fn passes(&self, filters: &[Filter]) -> bool {
        filters.iter().all(|f| self.meets(f))
    }

    /// One filter. Above and below look at the last bar (the last closed
    /// one with `closed`); a cross at any of the last `within` bars.
    pub(crate) fn meets(&self, f: &Filter) -> bool {
        let Some(s) = self.series.get(&f.field).filter(|s| !s.is_empty()) else {
            // Rows from before series were kept: the latest value only.
            let v = self.get(f.field);
            let o = f.against.map_or(f.value, |a| self.get(a));
            return v.is_finite()
                && o.is_finite()
                && match f.op {
                    Op::Above => v > o,
                    Op::Below => v < o,
                    _ => false,
                };
        };
        let other: Option<&Vec<f64>> = f.against.and_then(|a| self.series.get(&a));
        if f.against.is_some() && other.is_none() {
            return false;
        }
        let o = |j: usize| other.map_or(f.value, |x| x.get(j).copied().unwrap_or(f64::NAN));
        let skip = usize::from(f.closed && self.forming);
        let Some(end) = s.len().checked_sub(1 + skip) else {
            return false;
        };
        let ok = |j: usize| s[j].is_finite() && o(j).is_finite();
        match f.op {
            Op::Above => ok(end) && s[end] > o(end),
            Op::Below => ok(end) && s[end] < o(end),
            Op::CrossedAbove | Op::CrossedBelow => {
                let up = f.op == Op::CrossedAbove;
                let first = (end + 1).saturating_sub(f.within.clamp(1, MAX_WITHIN) as usize).max(1);
                (first..=end).any(|j| {
                    ok(j)
                        && ok(j - 1)
                        && if up {
                            s[j] > o(j) && s[j - 1] <= o(j - 1)
                        } else {
                            s[j] < o(j) && s[j - 1] >= o(j - 1)
                        }
                })
            }
        }
    }
}

/// A computed row coming back from the thread pool.
struct Computed {
    pub(crate) run: u64,
    symbol: Symbol,
    bars: Arc<Vec<Bar>>,
    /// The row's `stamp` those bars had.
    stamp: u64,
    measured: Measured,
    error: Option<String>,
}

impl Computed {
    fn new(run: u64, symbol: Symbol, bars: Arc<Vec<Bar>>, stamp: u64, r: Result<Measured, String>) -> Computed {
        let (measured, error) = match r {
            Ok(m) => (m, None),
            Err(e) => (Measured::default(), Some(e)),
        };
        Computed {
            run,
            symbol,
            bars,
            stamp,
            measured,
            error,
        }
    }
}

/// The bars a run's Pine columns read besides each symbol's own.
#[derive(Default)]
struct Extra {
    feeds: opentern_pine::Feeds,
    /// Every series asked for, by its key.
    asked: HashMap<String, live::Asked>,
    /// Symbols that wait for some.
    held: Vec<(Symbol, Vec<String>)>,
}

/// A run's fetches: up to this many symbols, then what their scripts read.
const EXTRA: u64 = 5_000;

/// One symbol's columns: their latest values and recent ones.
#[derive(Default)]
struct Measured {
    values: HashMap<Field, f64>,
    series: HashMap<Field, Vec<f64>>,
    trend: Vec<f64>,
    forming: bool,
    /// Series its Pine columns asked for and didn't have.
    missing: Vec<Want>,
}

pub struct Screener {
    pub setup: ScreenSetup,
    pub rows: Vec<Row>,
    /// What the rows were worked out for, and its Pine files as they were.
    ran: Option<ScreenSetup>,
    sources: HashMap<String, Option<String>>,
    live: live::Live,
    /// The rows' order while the pointer is on them: live numbers don't
    /// move a row away from under it.
    held: Option<Vec<String>>,
    /// Other workspaces' screens as they were left, results and all.
    shelf: Vec<Shelved>,
    /// The run whose answers are wanted (older ones are dropped).
    pub(crate) run: u64,
    seq_base: u64,
    extra: Extra,
    pub(crate) pending: usize,
    sort: (Field, bool),
    tx: crossbeam_channel::Sender<Computed>,
    rx: crossbeam_channel::Receiver<Computed>,
    pub status: String,
    pub(crate) loaded: bool,
    /// The script column whose settings are open.
    pub editing: Option<usize>,
    /// The box whose settings show, kept while the panel folds away.
    panel: Option<usize>,
    /// The rows opening and folding away in the setup.
    boxes: Rows,
    filters: Rows,
    /// The box whose list of indicators is to open.
    choose: Option<usize>,
    /// The search in the Add script list.
    add_query: String,
    /// Pine scripts' declarations by file, with the file's time when it
    /// was compiled (a column's name, plots and inputs).
    metas: HashMap<String, (Option<std::time::SystemTime>, &'static opentern_series::Meta)>,
}

/// A screen that was run, while another workspace shows its own.
struct Shelved {
    setup: ScreenSetup,
    ran: Option<ScreenSetup>,
    rows: Vec<Row>,
    sort: (Field, bool),
    status: String,
}

impl Screener {
    /// Another window's, the `n`th: its answers aren't mixed up with others'.
    pub(crate) fn apart(n: u64) -> Screener {
        Screener {
            run: n << 16,
            ..Default::default()
        }
    }

    /// Puts `setup` on screen with the results it had, if it was run before.
    fn show(&mut self, setup: &ScreenSetup) {
        if self.setup == *setup {
            return;
        }
        let was = std::mem::replace(&mut self.setup, setup.clone());
        let rows = std::mem::take(&mut self.rows);
        let status = std::mem::take(&mut self.status);
        let ran = self.ran.take();
        self.live = Default::default();
        self.held = None;
        self.sources.clear();
        // (One still running is run again when it's back.)
        if self.pending == 0 && !rows.is_empty() {
            self.shelf.retain(|s| s.setup != was);
            self.shelf.push(Shelved {
                setup: was,
                ran,
                rows,
                sort: self.sort,
                status,
            });
            if self.shelf.len() > 12 {
                self.shelf.remove(0);
            }
        }
        // Answers on their way are for the other one.
        self.run += 1;
        self.seq_base = (1 << 40) + self.run * 10_000;
        self.extra = Extra::default();
        self.pending = 0;
        self.sort = (Field::Change, true);
        (self.editing, self.panel, self.boxes, self.filters) = Default::default();
        if let Some(k) = self.shelf.iter().position(|s| s.setup == *setup) {
            let s = self.shelf.remove(k);
            (self.rows, self.sort, self.status, self.ran) = (s.rows, s.sort, s.status, s.ran);
        }
    }

    /// The table's rows, in its order: those that pass the filters, and
    /// those still loading or that couldn't load.
    fn shown(&self) -> Vec<&Row> {
        let filters = &self.setup.filters;
        let (sf, desc) = self.sort;
        let mut rows: Vec<&Row> = self
            .rows
            .iter()
            .filter(|r| !r.whole && (!r.done || r.error.is_some() || r.passes(filters)))
            .collect();
        rows.sort_by(|a, b| {
            let (x, y) = (a.get(sf), b.get(sf));
            let o = match (x.is_finite(), y.is_finite()) {
                (true, true) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
                (true, false) => std::cmp::Ordering::Greater,
                (false, true) => std::cmp::Ordering::Less,
                _ => std::cmp::Ordering::Equal,
            };
            if desc { o.reverse() } else { o }
        });
        if let Some(held) = &self.held {
            let place: HashMap<&str, usize> = held.iter().enumerate().map(|(k, id)| (id.as_str(), k)).collect();
            rows.sort_by_key(|r| place.get(r.symbol.id.as_str()).copied().unwrap_or(usize::MAX));
        }
        rows
    }

    /// The screened index's own row.
    pub(crate) fn whole(&self) -> Option<&Row> {
        self.rows.iter().find(|r| r.whole)
    }

    /// Every symbol in the table, matching or not.
    pub(crate) fn symbols(&self) -> Vec<Symbol> {
        self.rows.iter().map(|r| r.symbol.clone()).collect()
    }

    /// The symbols that pass the filters, in the table's order, once the
    /// run is done.
    pub(crate) fn matches(&self) -> Vec<Symbol> {
        if self.busy() {
            return Vec::new();
        }
        self.shown()
            .into_iter()
            .filter(|r| r.done && r.error.is_none())
            .map(|r| r.symbol.clone())
            .collect()
    }
}

/// What was picked in the Templates menu.
enum Pick {
    Apply(String),
    Delete(String),
}

impl Default for Screener {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Screener {
            setup: ScreenSetup::default(),
            rows: Vec::new(),
            ran: None,
            sources: HashMap::new(),
            live: Default::default(),
            held: None,
            shelf: Vec::new(),
            run: 0,
            seq_base: 1 << 40,
            extra: Extra::default(),
            pending: 0,
            sort: (Field::Change, true),
            tx,
            rx,
            status: String::new(),
            loaded: false,
            editing: None,
            panel: None,
            boxes: Rows::default(),
            filters: Rows::default(),
            choose: None,
            add_query: String::new(),
            metas: HashMap::new(),
        }
    }
}

/// A coin's price step, from its closes: the lists here know only the pairs'
/// names, and a coin at 0.2834 isn't "0.28". (Stocks' prices come with
/// rounding noise, and their step is known.)
fn finer_tick(s: &Symbol, closes: &[f64]) -> f64 {
    let places = |x: f64| {
        (0..=10).find(|&d| {
            let v = x * 10f64.powi(d);
            (v - v.round()).abs() < 1e-6
        })
    };
    match (s.kind, closes.iter().filter_map(|x| places(*x)).max()) {
        (AssetKind::Crypto, Some(d)) => s.tick_size.min(10f64.powi(-d)),
        _ => s.tick_size,
    }
}

#[cfg(test)]
fn sym(id: &str, kind: AssetKind) -> Symbol {
    let ex = id.split(':').next().unwrap_or("");
    Symbol {
        id: id.into(),
        description: String::new(),
        kind,
        currency: match ex {
            "NSE" | "BSE" => "INR",
            "BINANCE" => "USDT",
            _ => "USD",
        }
        .into(),
        tick_size: if ex == "NSE" { 0.05 } else { 0.01 },
        min_qty: 0.0,
        timezone: match ex {
            "NSE" | "BSE" => "Asia/Kolkata",
            "NASDAQ" | "NYSE" | "AMEX" => "America/New_York",
            _ => "UTC",
        }
        .into(),
    }
}

/// What one script column runs on each symbol's bars, prepared on the UI
/// thread.
#[derive(Clone)]
enum Job {
    /// A script that couldn't be read: the column stays empty.
    None,
    Builtin(&'static opentern_series::Meta, Inputs, usize),
    Pine(Box<PineJob>),
}

/// A Pine column's job: source, file, environment, plot, and inputs
/// (`None`: its defaults).
#[derive(Clone)]
struct PineJob {
    src: String,
    file: String,
    env: opentern_pine::Env,
    plot: usize,
    inputs: Option<Inputs>,
}

/// A study's plot over every bar.
fn plot_of(
    meta: &'static opentern_series::Meta,
    inputs: &Inputs,
    bars: &[Bar],
    sess: &[bool],
    tf: Timeframe,
    plot: usize,
) -> Vec<f64> {
    let mut inst = Instance::new(meta, inputs);
    inst.recompute(bars, sess, tf);
    inst.out.plots.get(plot).cloned().unwrap_or_default()
}

fn builtin_plot(id: &str, len: Option<i64>, bars: &[Bar], sess: &[bool], tf: Timeframe) -> Vec<f64> {
    let Some(m) = opentern_series::builtins::by_id(id) else {
        return Vec::new();
    };
    let mut ins = m.default_inputs();
    if let Some(l) = len {
        ins.set("length", Value::Int(l));
    }
    plot_of(m, &ins, bars, sess, tf, 0)
}

#[cfg(test)]
pub(crate) fn builtin_last(id: &str, len: Option<i64>, bars: &[Bar], sess: &[bool], tf: Timeframe) -> f64 {
    builtin_plot(id, len, bars, sess, tf)
        .last()
        .copied()
        .unwrap_or(f64::NAN)
}

/// The close at or before `t`.
pub(crate) fn close_at(bars: &[Bar], t: i64) -> Option<f64> {
    let i = bars.partition_point(|b| b.time <= t);
    (i > 0).then(|| bars[i - 1].close)
}

/// Every column for one symbol: its last `KEEP` values (the latest is the
/// table's).
fn measure(bars: &[Bar], tf: Timeframe, symbol: &Symbol, jobs: &[Job]) -> Result<Measured, String> {
    let n = bars.len();
    let last = bars.last().ok_or(nt!("No bars came back."))?;
    let tz = jiff::tz::TimeZone::get(&symbol.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
    let sess = sessions(bars, tf, &tz);
    let from = n.saturating_sub(KEEP);
    let mut series: HashMap<Field, Vec<f64>> = HashMap::new();
    // A column from a value for bar i.
    let mut put = |f: Field, at: &dyn Fn(usize) -> f64| {
        series.insert(f, (from..n).map(at).collect());
    };
    let pct = |a: f64, b: f64| {
        if b != 0.0 && b.is_finite() {
            (a / b - 1.0) * 100.0
        } else {
            f64::NAN
        }
    };
    put(Field::Last, &|i| bars[i].close);
    put(Field::Change, &|i| {
        if i == 0 {
            f64::NAN
        } else {
            pct(bars[i].close, bars[i - 1].close)
        }
    });
    let day = 86_400_000;
    for (f, days) in [
        (Field::PerfWeek, 7),
        (Field::PerfMonth, 30),
        (Field::PerfHalf, 182),
        (Field::PerfYear, 365),
    ] {
        put(f, &|i| {
            close_at(&bars[..=i], bars[i].time - days * day).map_or(f64::NAN, |c| pct(bars[i].close, c))
        });
    }
    put(Field::Volume, &|i| bars[i].volume);
    put(Field::RelVolume, &|i| {
        if i < 20 {
            return f64::NAN;
        }
        let avg = bars[i - 20..i].iter().map(|b| b.volume).sum::<f64>() / 20.0;
        if avg > 0.0 { bars[i].volume / avg } else { f64::NAN }
    });
    let rsi = builtin_plot("rsi", None, bars, &sess, tf);
    put(Field::Rsi, &|i| rsi.get(i).copied().unwrap_or(f64::NAN));
    for (f, len) in [(Field::Sma50, 50), (Field::Sma200, 200)] {
        let sma = builtin_plot("sma", Some(len), bars, &sess, tf);
        put(f, &|i| sma.get(i).map_or(f64::NAN, |s| pct(bars[i].close, *s)));
    }
    let atr = builtin_plot("atr", None, bars, &sess, tf);
    put(Field::Atr, &|i| {
        let a = atr.get(i).copied().unwrap_or(f64::NAN);
        if bars[i].close != 0.0 {
            a / bars[i].close * 100.0
        } else {
            f64::NAN
        }
    });
    // A stock's daily bar is done when its session closes, not at midnight.
    let now = jiff::Timestamp::now().as_millisecond();
    let forming = crate::strategy::forming_at(symbol, tf, last.time, false, now);
    let mut missing: Vec<Want> = Vec::new();
    for (k, job) in jobs.iter().enumerate().take(MAX_SCRIPTS) {
        let field = Field::Script(k as u8);
        let plot = match job {
            Job::None => continue,
            Job::Builtin(m, ins, plot) => plot_of(m, ins, bars, &sess, tf, *plot),
            Job::Pine(j) => {
                let PineJob {
                    src,
                    file,
                    env,
                    plot,
                    inputs,
                } = &**j;
                let script = opentern_pine::compile(src, file, env.clone()).map_err(|e| e.to_string())?;
                let meta = script.meta();
                let ins = match inputs {
                    Some(i) => i.normalized(meta),
                    None => meta.default_inputs(),
                };
                let mut inst = Instance::with_factory(meta, &ins, script.factory());
                let plot = if script.kind() != opentern_pine::Kind::Strategy {
                    inst.recompute_with_last(bars, &sess, tf, forming);
                    inst.out.plots.get(*plot).cloned().unwrap_or_default()
                } else {
                    // As its Strategy Report has it.
                    inst.recompute_with_last(bars, &sess, tf, forming);
                    let mut plot = inst.out.plots.get(*plot).cloned().unwrap_or_default();
                    // A strategy that hasn't run on the forming bar (it
                    // calculates at the close) reads as of the last closed one.
                    if let [.., before, last] = plot.as_mut_slice()
                        && forming
                        && last.is_nan()
                    {
                        *last = *before;
                    }
                    plot
                };
                if let Some(p) = inst
                    .latest_state()
                    .and_then(|s| s.downcast_ref::<opentern_pine::PineStudy>())
                {
                    missing.extend(p.wanted().iter().chain(p.older()).cloned());
                }
                plot
            }
        };
        put(field, &|i| plot.get(i).copied().unwrap_or(f64::NAN));
    }
    let values = series
        .iter()
        .filter_map(|(f, s)| s.last().filter(|v| v.is_finite()).map(|v| (*f, *v)))
        .collect();
    Ok(Measured {
        values,
        series,
        trend: bars[n.saturating_sub(TREND)..].iter().map(|b| b.close).collect(),
        forming,
        missing,
    })
}

/// Rows of the setup that open when added and fold away before they go:
/// which, since when.
#[derive(Clone, Copy, Default)]
struct Rows {
    coming: Option<(usize, f64)>,
    going: Option<(usize, f64)>,
}

impl Rows {
    fn add(&mut self, k: usize, now: f64) {
        self.coming = Some((k, now));
    }

    /// Starts folding row `k` away, unless another is.
    fn close(&mut self, k: usize, now: f64) {
        if self.going.is_none() {
            self.going = Some((k, now));
        }
    }

    fn coming(&self, k: usize) -> bool {
        self.coming.is_some_and(|(c, _)| c == k)
    }

    fn going(&self, k: usize) -> bool {
        self.going.is_some_and(|(g, _)| g == k)
    }

    /// How open row `k` is, with the tiles' glide.
    fn open(&self, k: usize, now: f64) -> f32 {
        let done = |at: f64| crate::motion::ease_glide((now - at) as f32 / crate::motion::GLIDE);
        match (self.going, self.coming) {
            (Some((g, at)), _) if g == k => 1.0 - done(at),
            // Never quite shut: it's measured as it's first drawn.
            (_, Some((c, at))) if c == k => done(at).max(0.001),
            _ => 1.0,
        }
    }

    /// Once drawn: the row that has folded away, to take out.
    fn settle(&mut self, ctx: &egui::Context, now: f64) -> Option<usize> {
        let over = |at: f64| (now - at) as f32 >= crate::motion::GLIDE;
        if self.coming.is_some_and(|(_, at)| over(at)) {
            self.coming = None;
        }
        let gone = self.going.filter(|(_, at)| over(*at)).map(|(k, _)| k);
        if let Some(k) = gone {
            self.going = None;
            // The rows under it move up one.
            if let Some((c, _)) = &mut self.coming
                && *c > k
            {
                *c -= 1;
            }
        }
        if self.coming.is_some() || self.going.is_some() {
            ctx.request_repaint();
        }
        gone
    }
}

/// Scrolls the setup along with a row opening at `top`.
fn keep_in_view(ui: &Ui, top: egui::Pos2) {
    let r = egui::Rect::from_min_max(top, egui::pos2(top.x + 1.0, ui.cursor().min.y.max(top.y)));
    ui.scroll_to_rect_animation(r, None, egui::style::ScrollAnimation::none());
}

/// A dropdown named by an icon and a label; the icon alone when `slim`.
fn icon_combo(id: &str, slim: bool, icon: &str, label: &str) -> crate::widgets::Combo {
    let c = crate::widgets::combo(id);
    if slim {
        c.selected_text(icon).width(ICON_W)
    } else {
        c.selected_text(format!("{icon}  {label}"))
    }
}

/// A dropdown that's only its icon.
const ICON_W: f32 = 46.0;
/// The dropdown of what's screened.
const UNIVERSE_W: f32 = 170.0;

impl App {
    /// What's screened, as its picker shows it.
    pub(crate) fn universe_name(&self) -> String {
        let now = self.universe(&self.screener.setup.universe);
        now.map(|(_, name)| name).unwrap_or_default()
    }

    /// Starts a run: every symbol's bars are fetched; each is measured on
    /// the thread pool when it arrives.
    pub fn run_screener(&mut self) {
        self.screener_load();
        // Pine columns' names and plots come from their declarations.
        for f in self.pine_columns() {
            self.pine_meta(&f);
        }
        let Some((universe, _)) = self.universe(&self.screener.setup.universe) else {
            return;
        };
        let Some(tf) = Timeframe::parse(&self.screener.setup.tf) else {
            return;
        };
        // An index comes with its own row, first (not before it has weights).
        let whole = match &universe {
            Universe::Index(ticker) => self.indices.defs.iter().find(|d| d.ticker == *ticker && d.ready()),
            _ => None,
        };
        let whole = whole.map(|d| d.symbol());
        let index = whole.as_ref().map(|s| s.id.clone());
        let mut symbols = self.universe_symbols(&universe);
        // A hotlist has to come in first (`live.rs`).
        let listing = symbols.is_empty() && matches!(universe, Universe::Hotlist(_));
        symbols.splice(0..0, whole);
        self.screener.setup.universe = universe;
        // The scripts as they are now: an edit shows with the next run.
        let files = self.pine_columns().into_iter();
        let sources = files.map(|f| (f.clone(), self.screen_source(&f))).collect();
        let sc = &mut self.screener;
        sc.sources = sources;
        sc.ran = Some(sc.setup.clone());
        sc.held = None;
        sc.live = Default::default();
        (sc.live.tried, sc.live.listing) = (true, listing);
        sc.run += 1;
        sc.seq_base = (1 << 40) + sc.run * 10_000;
        sc.extra = Extra::default();
        sc.pending = symbols.len();
        sc.rows = symbols
            .iter()
            .map(|s| Row::new(s.clone(), index.as_ref() == Some(&s.id)))
            .collect();
        sc.status = match listing {
            true => nt!("Loading…").into(),
            false => msg!("Loading {} symbols…", symbols.len()),
        };
        for (k, s) in symbols.into_iter().enumerate() {
            self.hub.send(Request::Fetch {
                seq: self.screener.seq_base + k as u64,
                symbol: s,
                tf,
                count: BARS,
                like: Default::default(),
            });
        }
        self.save_screener();
    }

    /// A workspace's screen.
    pub(crate) fn show_screen(&mut self, setup: &ScreenSetup) {
        self.screener_load();
        self.screener.show(setup);
    }

    pub(crate) fn save_screener(&mut self) {
        // Never write over a save that hasn't been read yet.
        self.screener_load();
        if let Ok(j) = serde_json::to_string(&self.screener.setup) {
            self.save_value("screener", &j);
        }
    }

    /// Bars for the screener arrived: measure them off the UI thread.
    pub(crate) fn screener_fetched(&mut self, seq: u64, id: &str, result: Result<Vec<Bar>, String>) {
        let sc = &mut self.screener;
        if seq < sc.seq_base || seq >= sc.seq_base + 10_000 {
            return;
        }
        if seq >= sc.seq_base + EXTRA {
            // What scripts read: the symbols that waited for it go on.
            let Some((key, a)) = sc.extra.asked.iter_mut().find(|(_, a)| a.seq == seq) else {
                return;
            };
            let again = std::mem::replace(&mut a.done, true);
            a.out = false;
            if let Ok(bars) = result {
                let mut feeds = sc.extra.feeds.write().unwrap_or_else(|e| e.into_inner());
                feeds.insert(key.clone(), Arc::new(bars));
                sc.live.feeds |= again;
            }
            let here = |k: &String| sc.extra.asked.get(k).is_none_or(|a| a.done);
            let ready: Vec<_> = sc
                .extra
                .held
                .extract_if(.., |(_, keys)| keys.iter().all(here))
                .collect();
            for (symbol, _) in ready {
                self.screen(symbol);
            }
            return;
        }
        let Some(row) = sc.rows.iter_mut().find(|r| r.symbol.id == id) else {
            return;
        };
        if row.done || row.out || sc.pending == 0 {
            return self.screener_refreshed(id, result);
        }
        match result {
            Ok(bars) => {
                let now = live::now_ms();
                row.asked_at = now;
                // (None at all is an error: `measure` says so.)
                if !row.take_bars(bars, true, now) {
                    row.bars = Some(Default::default());
                }
                let symbol = row.symbol.clone();
                self.screen(symbol);
            }
            Err(e) => {
                let (tx, symbol, run) = (sc.tx.clone(), row.symbol.clone(), sc.run);
                row.asked_at = live::now_ms();
                let _ = tx.send(Computed::new(run, symbol, Default::default(), row.stamp, Err(e)));
                self.egui_ctx.request_repaint();
            }
        }
    }

    /// Measures one symbol on the thread pool.
    fn screen(&self, symbol: Symbol) {
        let sc = &self.screener;
        let Some(row) = sc.rows.iter().find(|r| r.symbol.id == symbol.id) else {
            return;
        };
        let (bars, stamp) = (row.bars.clone().unwrap_or_default(), row.stamp);
        let tf = Timeframe::parse(&sc.setup.tf).unwrap_or(Timeframe::parse("1D").expect("valid"));
        let jobs = self.screen_jobs(&symbol);
        let (tx, run) = (sc.tx.clone(), sc.run);
        let ctx = self.egui_ctx.clone();
        rayon::spawn(move || {
            let r = std::panic::catch_unwind(|| measure(&bars, tf, &symbol, &jobs))
                .unwrap_or_else(|_| Err(nt!("The script crashed.").into()));
            let _ = tx.send(Computed::new(run, symbol, bars, stamp, r));
            ctx.request_repaint();
        });
    }

    /// A Pine column's file as it is on disk.
    fn screen_source(&self, file: &str) -> Option<String> {
        if !opentern_core::transfer::stays_inside(file) {
            return None;
        }
        std::fs::read_to_string(self.scripts_dir().join(file)).ok()
    }

    fn screen_jobs(&self, symbol: &Symbol) -> Vec<Job> {
        self.screener
            .setup
            .scripts
            .iter()
            .map(|col| match &col.script {
                ScreenScript::None => Job::None,
                ScreenScript::Builtin(id, plot) => match opentern_series::builtins::by_id(id) {
                    Some(m) => Job::Builtin(m, self.builtin_inputs(m, col), *plot),
                    None => Job::None,
                },
                ScreenScript::Pine(file, plot) => match self
                    .screener
                    .sources
                    .get(file)
                    .cloned()
                    .unwrap_or_else(|| self.screen_source(file))
                {
                    Some(src) => Job::Pine(Box::new(PineJob {
                        src,
                        file: file.clone(),
                        // Its requests read what this run fetches for
                        // them, not a chart's feeds.
                        env: opentern_pine::Env {
                            feeds: self.screener.extra.feeds.clone(),
                            ..self.pine_env_for(symbol)
                        },
                        plot: *plot,
                        inputs: col.inputs.clone(),
                    })),
                    None => Job::None,
                },
            })
            .collect()
    }

    /// A built-in column's inputs: its own, else the indicator's saved
    /// defaults.
    fn builtin_inputs(&self, m: &'static opentern_series::Meta, col: &ScriptCol) -> Inputs {
        match &col.inputs {
            Some(i) => i.normalized(m),
            None => self.study_defaults(m).0,
        }
    }

    /// The Pine files of the script columns.
    fn pine_columns(&self) -> Vec<String> {
        self.screener
            .setup
            .scripts
            .iter()
            .filter_map(|c| match &c.script {
                ScreenScript::Pine(f, _) => Some(f.clone()),
                _ => None,
            })
            .collect()
    }

    /// A Pine file's declaration, compiled again only when the file has
    /// changed (each compile keeps its declaration for good).
    pub(crate) fn pine_meta(&mut self, file: &str) -> Option<&'static opentern_series::Meta> {
        if !opentern_core::transfer::stays_inside(file) {
            return None;
        }
        let path = self.scripts_dir().join(file);
        let time = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if let Some((t, m)) = self.screener.metas.get(file)
            && *t == time
        {
            return Some(*m);
        }
        let src = std::fs::read_to_string(&path).ok()?;
        let env = self.pine_env_for(&self.chart.symbol);
        let meta = opentern_pine::compile(&src, file, env).ok()?.meta();
        self.screener.metas.insert(file.to_string(), (time, meta));
        Some(meta)
    }

    /// A script column's declaration, when it's known.
    fn col_meta(&self, col: &ScriptCol) -> Option<&'static opentern_series::Meta> {
        match &col.script {
            ScreenScript::Builtin(id, _) => opentern_series::builtins::by_id(id),
            ScreenScript::Pine(f, _) => self.screener.metas.get(f).map(|(_, m)| *m),
            ScreenScript::None => None,
        }
    }

    /// A column's inputs as they'll run.
    fn col_inputs(&self, col: &ScriptCol) -> Option<Inputs> {
        let m = self.col_meta(col)?;
        Some(match (&col.script, &col.inputs) {
            (ScreenScript::Builtin(..), _) => self.builtin_inputs(m, col),
            (_, Some(i)) => i.normalized(m),
            _ => m.default_inputs(),
        })
    }

    /// A script column's heading, as the chart's legend names a study:
    /// "RSI 14 close", "MACD 12 26 9 · Signal", "my_script 20".
    pub(crate) fn screen_col_name(&self, i: usize) -> String {
        let Some(col) = self.screener.setup.scripts.get(i) else {
            return tr("Script").to_string();
        };
        let meta = self.col_meta(col);
        let base = match (&col.script, meta) {
            (ScreenScript::Builtin(_, _), Some(m)) => tr(m.short).to_string(),
            (ScreenScript::Pine(f, _), _) => f.trim_end_matches(".pine").rsplit('/').next().unwrap_or(f).to_string(),
            (ScreenScript::Builtin(id, _), None) => id.clone(),
            (ScreenScript::None, _) => tr("Script").to_string(),
        };
        let mut name = base;
        if let (Some(m), Some(ins)) = (meta, self.col_inputs(col)) {
            // The numbers of its first group of inputs: "RSI 14" (not its
            // smoothing), "MACD 12 26 9".
            let first = m.inputs.first().and_then(|i| i.group);
            let nums: Vec<String> = m
                .inputs
                .iter()
                .filter(|i| i.group == first)
                .filter_map(|i| match ins.values.get(i.id)? {
                    Value::Int(v) => Some(v.to_string()),
                    Value::Float(v) => Some(format!("{v}")),
                    _ => None,
                })
                .collect();
            if !nums.is_empty() {
                name = format!("{name} {}", nums.join(" "));
            }
            // The plot, when it isn't the main one.
            if col.plot() > 0
                && let Some(p) = m.plots.get(col.plot())
                && p.title != m.short
            {
                name = format!("{name} · {}", crate::i18n::of_study(m, p.title));
            }
        }
        name
    }

    /// Results from the pool.
    /// Reads the saved setup once (before anything can save over it).
    fn screener_load(&mut self) {
        if !self.screener.loaded {
            self.screener.loaded = true;
            if let Some(s) = self
                .store
                .value("screener")
                .and_then(|j| serde_json::from_str::<ScreenSetup>(&j).ok())
            {
                self.screener.setup = s.migrated();
                // (A box nothing was picked in says nothing.)
                let scripts = &mut self.screener.setup.scripts;
                if scripts.iter().all(|c| c.script == ScreenScript::None) {
                    scripts.clear();
                }
            }
        }
    }

    /// Whether a symbol's scripts read bars that aren't in yet: they're
    /// asked for, and it's measured again with them. One that couldn't be
    /// loaded isn't asked for twice in a run.
    fn screen_waits(&mut self, c: &Computed) -> bool {
        let Some(tf) = Timeframe::parse(&self.screener.setup.tf) else {
            return false;
        };
        let mut keys = Vec::new();
        for want in &c.measured.missing {
            let key = want.key();
            let n = self.screener.extra.asked.len() as u64;
            match self.screener.extra.asked.get(&key) {
                Some(a) if a.done => continue,
                Some(_) => {}
                None if n >= 10_000 - EXTRA => continue,
                None => {
                    let a = live::Asked {
                        seq: self.screener.seq_base + EXTRA + n,
                        done: false,
                        symbol: self.feed_symbol(&want.symbol),
                        tf: want.tf,
                        count: crate::feeds::bars_needed(&c.bars, tf, want.tf),
                        like: crate::feeds::like_of(want.cut),
                        at: live::now_ms(),
                        out: true,
                    };
                    self.hub.send(Request::Fetch {
                        seq: a.seq,
                        symbol: a.symbol.clone(),
                        tf: a.tf,
                        count: a.count,
                        like: a.like.clone(),
                    });
                    self.screener.extra.asked.insert(key.clone(), a);
                }
            }
            keys.push(key);
        }
        let waits = !keys.is_empty();
        if waits {
            self.screener.extra.held.retain(|h| h.0.id != c.symbol.id);
            self.screener.extra.held.push((c.symbol.clone(), keys));
        }
        waits
    }

    pub(crate) fn poll_screener(&mut self) {
        self.screener_load();
        let mut got = false;
        // (Before reading: what it sent is all in by then.)
        self.screener_worked();
        while let Ok(c) = self.screener.rx.try_recv() {
            if c.run != self.screener.run {
                continue;
            }
            if self.screen_waits(&c) {
                continue;
            }
            let sc = &mut self.screener;
            let row = sc.rows.iter_mut().find(|r| r.symbol.id == c.symbol.id);
            // (Not one for older bars than it shows.)
            let Some(r) = row.filter(|r| !r.done || c.stamp >= r.worked) else {
                continue;
            };
            got = true;
            let mut m = c.measured;
            if r.begun {
                live::without_volume(&mut m.values, &mut m.series);
            }
            r.symbol.tick_size = finer_tick(&r.symbol, &m.trend);
            (r.values, r.series, r.trend, r.forming) = (m.values, m.series, m.trend, m.forming);
            (r.error, r.worked) = (c.error, c.stamp);
            if !std::mem::replace(&mut r.done, true) {
                sc.pending = sc.pending.saturating_sub(1);
            }
        }
        let sc = &mut self.screener;
        if got {
            let done = sc.rows.iter().filter(|r| r.done).count();
            let errors = sc.rows.iter().filter(|r| r.error.is_some()).count();
            sc.status = if sc.pending > 0 {
                msg!("{done} of {} done…", sc.rows.len())
            } else if errors > 0 {
                msg!("Done. {errors} couldn't load (hover them to see why).")
            } else {
                nt!("Done.").into()
            };
        }
        self.screener_live();
    }

    pub(crate) fn screener_tab(&mut self, ui: &mut Ui, t: &Theme) {
        // ---- toolbar: where, how often, the indicator boxes, Run (wraps
        // onto more rows as boxes are added or the panel narrows)
        // The setup scrolls on its own past half the panel, so the table
        // always has room however many indicators and filters there are.
        // The row of buttons under it stays put.
        let most = (ui.available_height() * 0.5 - 38.0).max(102.0);
        let setup = egui::ScrollArea::vertical()
            .id_salt("screen-setup")
            .max_height(most)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                self.screener_toolbar(ui, t);
                // The open box's settings unfold under the toolbar (and fold away).
                if let Some(e) = self.screener.editing {
                    self.screener.panel = Some(e);
                }
                if self.screener.panel.is_some() {
                    let open = self.screener.editing.is_some();
                    let fold = egui::Id::new("screen-settings-fold");
                    crate::widgets::unfold(ui, fold, open, |ui| {
                        ui.add_space(4.0);
                        self.screener_script_settings(ui, t);
                    });
                    if !open && crate::motion::glide(ui.ctx(), fold, false) <= 0.0 {
                        self.screener.panel = None;
                    }
                }
                // A line between the indicators and the filters.
                let setup = &self.screener.setup;
                let both = !setup.scripts.is_empty() && !setup.filters.is_empty();
                crate::widgets::unfold(ui, egui::Id::new("screen-rule"), both, |ui| {
                    crate::widgets::form_rule(ui, t);
                });
                // ---- filters
                let field_names: Vec<(Field, String)> = Field::all(&self.screener.setup.scripts)
                    .into_iter()
                    .map(|f| (f, self.field_name(f)))
                    .collect();
                // One filter a row, one under the other, so a row is never cut off
                // beside another (a row too wide for the panel wraps in itself).
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                    let mut remove = None;
                    let now = ui.input(|i| i.time);
                    let rows = self.screener.filters;
                    for (k, f) in self.screener.setup.filters.iter_mut().enumerate() {
                        let open = rows.open(k, now);
                        let top = ui.cursor().min;
                        crate::widgets::unfold_by(ui, egui::Id::new(("screen-filter", k)), open, |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                            if rows.going(k) {
                                ui.disable();
                            }
                            // One filter: its controls in a soft outlined group.
                            let spot = cursor::Spot::ScreenFilter(k);
                            let before = ui.opacity();
                            ui.set_opacity(before * cursor::shown(ui, spot));
                            let group = egui::Frame::new()
                                .stroke(egui::Stroke::new(1.0, t.border))
                                .corner_radius(10)
                                .inner_margin(egui::Margin::symmetric(4, 3))
                                .show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        let shown = field_names
                                            .iter()
                                            .find(|(x, _)| *x == f.field)
                                            .map_or(String::new(), |(_, n)| n.clone());
                                        crate::widgets::combo(("flt-field", k))
                                            .selected_text(shown)
                                            .width(110.0)
                                            .truncate()
                                            .show_ui(ui, |ui| {
                                                for (fld, name) in &field_names {
                                                    crate::widgets::option_value(ui, &mut f.field, *fld, name.as_str());
                                                }
                                            });
                                        crate::widgets::combo(("flt-op", k))
                                            .selected_text(tr(f.op.name()))
                                            .width(110.0)
                                            .show_ui(ui, |ui| {
                                                for op in Op::ALL {
                                                    crate::widgets::option_value(ui, &mut f.op, op, tr(op.name()));
                                                }
                                            });
                                        // What it's compared with: a number, or another column.
                                        let against = f.against.and_then(|a| field_names.iter().find(|(x, _)| *x == a));
                                        crate::widgets::combo(("flt-to", k))
                                            .selected_text(against.map_or(tr("Value").to_string(), |(_, n)| n.clone()))
                                            .width(96.0)
                                            .truncate()
                                            .show_ui(ui, |ui| {
                                                crate::widgets::option_value(ui, &mut f.against, None, tr("Value"));
                                                for (fld, name) in field_names.iter().filter(|(x, _)| *x != f.field) {
                                                    crate::widgets::option_value(
                                                        ui,
                                                        &mut f.against,
                                                        Some(*fld),
                                                        name.as_str(),
                                                    );
                                                }
                                            });
                                        if f.against.is_none() {
                                            let places = crate::widgets::decimals_of(f.value).clamp(1, 4);
                                            crate::widgets::number(
                                                ui,
                                                ui.id().with(("flt-value", k)),
                                                &mut f.value,
                                                0.1,
                                                f64::MIN,
                                                f64::MAX,
                                                places,
                                            );
                                        }
                                        if f.op.crosses() {
                                            let mut n = f.within as f64;
                                            if crate::widgets::number(
                                                ui,
                                                ui.id().with(("flt-within", k)),
                                                &mut n,
                                                1.0,
                                                1.0,
                                                MAX_WITHIN as f64,
                                                0,
                                            ) {
                                                f.within = n as u32;
                                            }
                                            ui.label(egui::RichText::new(tr("bars")).color(t.text3))
                                                .tip(tr("A cross on any of the last this many bars"));
                                        }
                                        crate::widgets::checkbox(ui, &mut f.closed, tr("Closed bars"))
                                            .tip(tr("Leave out the bar that's still forming"));
                                        if crate::widgets::button(
                                            ui,
                                            crate::widgets::Kind::Secondary,
                                            true,
                                            Some(ph::X),
                                            "",
                                        )
                                        .tip(tr("Remove"))
                                        .clicked()
                                        {
                                            remove = Some(k);
                                        }
                                    });
                                });
                            ui.set_opacity(before);
                            cursor::mark(ui, spot, group.response.rect);
                        });
                        if rows.coming(k) {
                            keep_in_view(ui, top);
                        }
                    }
                    if let Some(k) = remove {
                        self.screener.filters.close(k, now);
                    }
                    if let Some(k) = self.screener.filters.settle(ui.ctx(), now) {
                        self.screener.setup.filters.remove(k);
                    }
                });
            });
        self.screener_actions(ui, setup.inner_rect.right());
        let field_names: Vec<(Field, String)> = Field::all(&self.screener.setup.scripts)
            .into_iter()
            .map(|f| (f, self.field_name(f)))
            .collect();
        ui.add_space(6.0);
        // ---- table
        let hidden = self.screener.setup.hidden.clone();
        let cols: Vec<Field> = field_names
            .iter()
            .map(|(f, _)| *f)
            .filter(|f| !hidden.contains(f))
            .collect();
        let name_of = |f: &Field| {
            let found = field_names.iter().find(|(x, _)| x == f);
            found.map_or(String::new(), |(_, n)| n.clone())
        };
        // Headings fit, with the sort arrow, in any language (a script's
        // long name is cut short instead).
        let heads = crate::widgets::widest(
            ui,
            theme::medium(12.0),
            cols.iter().filter(|f| !matches!(f, Field::Script(_))).map(|f| f.head()),
        ) + 28.0;
        let least = heads.max(88.0);
        // The small chart, after the price and its change: a narrow panel
        // ends with it (the rest scrolls sideways), or has no room for it.
        let trend_at = cols
            .iter()
            .take_while(|f| matches!(f, Field::Last | Field::Change))
            .count();
        // The symbols give way first, down to a ticker and its logo.
        let sym_w = (ui.available_width() - least * trend_at as f32).clamp(108.0, 150.0);
        let room = ui.available_width() - sym_w - least * trend_at as f32;
        let mut trend_w = if room > 84.0 { room.min(128.0) } else { 0.0 };
        let wide = ui.available_width() - sym_w - trend_w;
        let col_w = (wide / cols.len().max(1) as f32).clamp(least, least.max(140.0));
        if trend_w > 0.0 {
            // It takes some of the room the numbers don't need.
            trend_w += (wide - col_w * cols.len() as f32).clamp(0.0, 100.0);
        }
        let table_w = sym_w + trend_w + col_w * cols.len() as f32;
        let row_h = 26.0;
        let mut open = None;
        if let Some(whole) = self.screener.whole() {
            let names: Vec<(Field, String)> = cols.iter().map(|f| (*f, name_of(f))).collect();
            if self.index_card(ui, t, whole, &names) {
                open = Some(whole.symbol.clone());
            }
        }
        // Where column k ends.
        let ends = |k: usize| sym_w + col_w * (k + 1) as f32 + if k >= trend_at { trend_w } else { 0.0 } - 6.0;
        egui::ScrollArea::horizontal().id_salt("screener-h").show(ui, |ui| {
            ui.set_min_width(table_w);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (r, _) = ui.allocate_exact_size(vec2(sym_w, row_h), Sense::hover());
                ui.painter().text(
                    r.left_center() + vec2(6.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    tr("Symbol"),
                    theme::medium(12.0),
                    t.text3,
                );
                for (k, f) in cols.iter().enumerate() {
                    if k == trend_at {
                        self.trend_head(ui, t, vec2(trend_w, row_h));
                    }
                    let (r, resp) = ui.allocate_exact_size(vec2(col_w, row_h), Sense::click());
                    let (sf, desc) = self.screener.sort;
                    let name = name_of(f);
                    let head = match f {
                        Field::Script(_) => name.clone(),
                        f => f.head().to_string(),
                    };
                    let label = if sf == *f {
                        format!("{head} {}", if desc { "↓" } else { "↑" })
                    } else {
                        head.clone()
                    };
                    let galley = ui.painter().layout(
                        label,
                        theme::medium(12.0),
                        if sf == *f { t.accent } else { t.text3 },
                        f32::INFINITY,
                    );
                    let galley = if galley.size().x > col_w - 12.0 {
                        let mut job = egui::text::LayoutJob::single_section(
                            galley.text().to_string(),
                            egui::TextFormat::simple(theme::medium(12.0), if sf == *f { t.accent } else { t.text3 }),
                        );
                        job.wrap = egui::text::TextWrapping::truncate_at_width(col_w - 12.0);
                        ui.painter().layout_job(job)
                    } else {
                        galley
                    };
                    ui.painter().galley(
                        egui::pos2(r.right() - 6.0 - galley.size().x, r.center().y - galley.size().y / 2.0),
                        galley,
                        t.text3,
                    );
                    let resp = if head != name || matches!(f, Field::Script(_)) {
                        resp.tip(name)
                    } else {
                        resp
                    };
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.screener.sort = (*f, if sf == *f { !desc } else { true });
                    }
                }
                if trend_at == cols.len() {
                    self.trend_head(ui, t, vec2(trend_w, row_h));
                }
            });
            // One hairline between rows, so nothing else is needed there.
            ui.spacing_mut().item_spacing.y = 0.0;
            let row_h = 36.0;
            // Rows stay where they are while the pointer moves over them.
            let over = ui.rect_contains_pointer(ui.available_rect_before_wrap())
                && ui.input(|i| i.pointer.time_since_last_movement() < 3.0);
            self.screener.hold(over);
            let rows = self.screener.shown();
            // ↑ ↓ walk the rows, Enter opens one.
            let claim = crate::listnav::Claim::default();
            let (mut keys, nav) = crate::listnav::List::<String>::begin(
                ui,
                egui::Id::new("screener-keys"),
                ui.available_rect_before_wrap(),
                claim,
            );
            if let Some(id) = nav.enter.as_ref()
                && let Some(r) = rows.iter().find(|r| &r.symbol.id == id)
            {
                open = Some(r.symbol.clone());
            }
            keys.order(rows.iter().map(|r| r.symbol.id.clone()).collect());
            let draw = |ui: &mut Ui, keys: &mut crate::listnav::List<String>, r: &Row, nth: usize| {
                let (rect, resp) = ui.allocate_exact_size(vec2(table_w, row_h), Sense::click());
                let alpha = cursor::part(ui, cursor::Scene::Screener, nth);
                let before = ui.opacity();
                ui.set_opacity(before * alpha);
                cursor::wash(ui, t, rect, cursor::part(ui, cursor::Scene::Screened, nth));
                keys.row(ui, t, r.symbol.id.clone(), rect, false);
                let p = ui.painter();
                p.hline(
                    rect.x_range(),
                    rect.top(),
                    egui::Stroke::new(1.0, crate::motion::with_alpha(t.border, 0.7)),
                );
                p.rect_filled(
                    rect.shrink2(vec2(0.0, 1.0)),
                    6,
                    crate::motion::with_alpha(t.hover_wash(), crate::motion::hover(&resp)),
                );
                let logo = rect.left_center() + vec2(17.0, 0.0);
                self.logos.paint(p, t, &r.symbol, logo, 11.0);
                let font = theme::medium(13.0);
                let name = crate::format::elide_to(p, r.symbol.ticker(), &font, sym_w - 42.0);
                p.text(logo + vec2(19.0, 0.0), egui::Align2::LEFT_CENTER, name, font, t.text);
                if let Some(e) = &r.error {
                    p.text(
                        rect.left_center() + vec2(sym_w, 0.0),
                        egui::Align2::LEFT_CENTER,
                        e.lines().next().unwrap_or(e),
                        theme::regular(12.0),
                        t.text3,
                    );
                } else if !r.done {
                    p.text(
                        rect.left_center() + vec2(sym_w, 0.0),
                        egui::Align2::LEFT_CENTER,
                        "…",
                        theme::regular(12.0),
                        t.text3,
                    );
                } else {
                    if trend_w > 0.0 {
                        let left = rect.left() + sym_w + col_w * trend_at as f32;
                        let at = egui::Rect::from_x_y_ranges(left..=left + trend_w, rect.y_range());
                        crate::widgets::trend(p, t, at.shrink2(vec2(20.0, 8.0)), &r.trend);
                    }
                    for (k, f) in cols.iter().enumerate() {
                        let v = r.get(*f);
                        let end = egui::pos2(rect.left() + ends(k), rect.center().y);
                        if *f == Field::Change && v.is_finite() {
                            crate::widgets::change_pill(p, t, end, v);
                            continue;
                        }
                        let text = if !v.is_finite() {
                            "—".to_string()
                        } else if f.pct() {
                            crate::format::signed_pct(v)
                        } else if *f == Field::Volume {
                            crate::format::compact_for(v, &r.symbol)
                        } else if *f == Field::Last {
                            crate::format::price(v, r.symbol.precision_at(v).max(2))
                        } else {
                            format!("{v:.2}")
                        };
                        // The price stands out; the rest stays quiet.
                        let (font, col) = if *f == Field::Last {
                            (theme::semibold(13.0), t.text)
                        } else if f.pct() && v.is_finite() && *f != Field::Atr {
                            let ink = if v >= 0.0 { t.up() } else { t.down() };
                            (theme::regular(12.5), crate::motion::lerp_color(t.text2, ink, 0.7))
                        } else {
                            (theme::regular(12.5), t.text2)
                        };
                        p.text(end, egui::Align2::RIGHT_CENTER, text, font, col);
                    }
                }
                ui.set_opacity(before);
                match &r.error {
                    Some(e) => resp.tip(trm(e)),
                    None => resp,
                }
            };
            let stride = row_h + ui.spacing().item_spacing.y;
            // Only the rows in view are drawn (a scan can list hundreds).
            egui::ScrollArea::vertical()
                .id_salt("screener-rows")
                .auto_shrink([false, false])
                .show_rows(ui, row_h, rows.len(), |ui, range| {
                    let start = range.start;
                    let mut first: Option<egui::Rect> = None;
                    for (k, r) in rows[range].iter().enumerate() {
                        let resp = draw(ui, &mut keys, r, start + k);
                        first.get_or_insert(resp.rect);
                        if resp.clicked() {
                            open = Some(r.symbol.clone());
                        }
                    }
                    if let Some(first) = first {
                        keys.scroll_rows(ui, start, first, stride);
                    }
                    keys.end(ui);
                });
        });
        if let Some(s) = open {
            self.open_on_chart(s);
        }
    }

    /// The screened index, apart from its members: its price, its day and
    /// how it got here on a card, then the heading its members' table goes
    /// under. True when it's clicked.
    fn index_card(&self, ui: &mut Ui, t: &Theme, r: &Row, cols: &[(Field, String)]) -> bool {
        // In a low panel it's one line, so the members keep the room.
        let low = ui.available_height() < 360.0;
        let size = vec2(ui.available_width(), if low { 48.0 } else { 100.0 });
        let (card, resp) = ui.allocate_exact_size(size, Sense::click());
        let before = ui.opacity();
        ui.set_opacity(before * cursor::part(ui, cursor::Scene::Screener, 0));
        let p = ui.painter().with_clip_rect(card.intersect(ui.clip_rect()));
        let edge = crate::motion::lerp_color(t.border, t.text3, crate::motion::hover(&resp) * 0.6);
        p.rect(card, 14, t.card, egui::Stroke::new(1.0, edge), egui::StrokeKind::Inside);
        let defs = &self.indices.defs;
        let named = defs.iter().find(|d| d.id() == r.symbol.id).map(|d| d.name.clone());
        let name = named.unwrap_or_else(|| r.symbol.ticker().to_string());
        let pad = if low { 12.0 } else { 18.0 };
        let left = card.left() + pad;
        // ---- who it is, its price and its change
        let side = if low { 26.0 } else { 30.0 };
        let top = if low { card.center().y } else { card.top() + 32.0 };
        self.logos
            .paint(&p, t, &r.symbol, egui::pos2(left + side / 2.0, top), side / 2.0);
        let tag = p.layout_no_wrap(tr("Index").to_string(), theme::medium(11.0), t.text2);
        let tag_w = tag.size().x + 14.0;
        let font = theme::semibold(if low { 14.0 } else { 16.0 });
        let at = left + side + 10.0;
        let room = (card.width() * if low { 0.3 } else { 0.42 }).clamp(120.0, 300.0) - side - tag_w - 18.0;
        let name = crate::format::elide_to(&p, &name, &font, room.max(60.0));
        let nr = p.text(egui::pos2(at, top), egui::Align2::LEFT_CENTER, name, font, t.text);
        let tr_ = egui::Rect::from_min_size(egui::pos2(nr.right() + 8.0, top - 9.0), vec2(tag_w, 18.0));
        p.rect_filled(tr_, 5, t.hover_wash());
        p.galley(tr_.center() - tag.size() / 2.0, tag, t.text2);
        let mut x = tr_.right();
        let mid = card.center().y;
        if let Some(e) = &r.error {
            let e = trm(e.lines().next().unwrap_or(e));
            let (at, align) = if low {
                (egui::pos2(x + 16.0, mid), egui::Align2::LEFT_CENTER)
            } else {
                (egui::pos2(left, card.bottom() - 32.0), egui::Align2::LEFT_CENTER)
            };
            p.text(at, align, e, theme::regular(12.5), t.text3);
        } else if !r.done {
            let c = egui::pos2(
                if low { x + 24.0 } else { left + 10.0 },
                if low { mid } else { card.bottom() - 32.0 },
            );
            let spot = egui::Rect::from_center_size(c, vec2(16.0, 16.0));
            crate::widgets::paint_spinner(ui, spot, t.text3);
        } else {
            let (v, ch) = (r.get(Field::Last), r.get(Field::Change));
            let at = if low {
                egui::pos2(x + 18.0, mid)
            } else {
                egui::pos2(left, card.bottom() - 32.0)
            };
            let text = match v.is_finite() {
                true => crate::format::price(v, r.symbol.precision_at(v).max(2)),
                false => "—".into(),
            };
            let font = theme::semibold(if low { 16.0 } else { 25.0 });
            let vr = p.text(at, egui::Align2::LEFT_CENTER, text, font, t.text);
            let mut end = vr.right();
            if ch.is_finite() {
                let at = egui::pos2(vr.right() + if low { 10.0 } else { 12.0 }, at.y);
                end = crate::widgets::change_pill_from(&p, t, at, ch).right();
            }
            x = x.max(end);
            // ---- the columns that say something about it, from the right,
            // as many as fit beside a chart worth having
            let mut stats: Vec<&(Field, String)> = cols
                .iter()
                .filter(|(f, _)| !matches!(f, Field::Last | Field::Change))
                .filter(|(f, _)| {
                    let v = r.get(*f);
                    v.is_finite() && !(matches!(f, Field::Volume | Field::RelVolume) && v == 0.0)
                })
                .collect();
            let (small, big) = (theme::medium(12.0), theme::semibold(if low { 13.0 } else { 15.0 }));
            let ink = |f: Field, v: f64| match f.pct() && f != Field::Atr {
                true if v >= 0.0 => t.up(),
                true => t.down(),
                false => t.text,
            };
            let shown = |f: Field, v: f64| match f {
                Field::Volume => crate::format::compact_for(v, &r.symbol),
                f if f.pct() => crate::format::signed_pct(v),
                _ => format!("{v:.2}"),
            };
            let head = |f: Field, name: &str| match f {
                Field::Script(_) => crate::format::elide_to(&p, name, &small, 84.0),
                f => f.head().to_string(),
            };
            let wide = |s: String, f: &egui::FontId| p.layout_no_wrap(s, f.clone(), t.text).size().x;
            let widest = stats.iter().map(|(f, n)| {
                let v = wide(shown(*f, r.get(*f)), &big);
                v.max(wide(head(*f, n), &small))
            });
            let least = widest.fold(0.0, f32::max) + 22.0;
            let free = card.right() - pad - x - 28.0;
            const CHART: f32 = 120.0;
            let fits = |room: f32| (room / least).max(0.0) as usize;
            // (Too narrow for both: the numbers win.)
            let beside = fits(free - CHART - 40.0);
            let chart = beside >= stats.len().min(3);
            stats.truncate(if chart { beside } else { fits(free) });
            let step = least.max(((free * 0.5) / stats.len().max(1) as f32).min(104.0));
            let from = card.right() - pad - step * stats.len() as f32 + 22.0;
            for (k, (f, name)) in stats.iter().enumerate() {
                let x = from + step * k as f32;
                let v = r.get(*f);
                let gap = if low { 9.0 } else { 12.0 };
                p.text(
                    egui::pos2(x, mid - gap),
                    egui::Align2::LEFT_CENTER,
                    head(*f, name),
                    small.clone(),
                    t.text2,
                );
                p.text(
                    egui::pos2(x, mid + gap),
                    egui::Align2::LEFT_CENTER,
                    shown(*f, v),
                    big.clone(),
                    ink(*f, v),
                );
            }
            if chart {
                // ---- its chart, up to a hairline
                let line = from - 26.0;
                let tall = if low { 9.0 } else { 18.0 };
                let mut at = egui::Rect::from_x_y_ranges(x + 32.0..=line - 26.0, card.y_range());
                at = at.shrink2(vec2(0.0, tall));
                if stats.is_empty() {
                    at.max.x = card.right() - pad - 4.0;
                } else {
                    let edge = egui::Stroke::new(1.0, t.border);
                    p.vline(line, card.shrink2(vec2(0.0, tall + 4.0)).y_range(), edge);
                }
                crate::widgets::trend(&p, t, at, &r.trend);
            }
        }
        ui.set_opacity(before);
        let clicked = resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .tip(tr("Open on the chart"))
            .clicked();
        self.members_head(ui, t, low);
        clicked
    }

    /// Over a screened index's members: how many there are (that match),
    /// and how many rose against how many fell.
    fn members_head(&self, ui: &mut Ui, t: &Theme, low: bool) {
        ui.add_space(if low { 4.0 } else { 12.0 });
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let members = || self.screener.rows.iter().filter(|r| !r.whole);
        let (all, shown) = (members().count(), self.screener.shown().len());
        let p = ui.painter();
        let at = r.left_center() + vec2(6.0, 0.0);
        let name = p.text(
            at,
            egui::Align2::LEFT_CENTER,
            tr("Members"),
            theme::semibold(14.0),
            t.text,
        );
        let n = match shown == all {
            true => all.to_string(),
            false => trf!("{shown} of {all}"),
        };
        let n = p.layout_no_wrap(n, theme::medium(11.5), t.text2);
        let chip = egui::Rect::from_min_size(
            egui::pos2(name.right() + 8.0, r.center().y - 9.0),
            vec2(n.size().x + 14.0, 18.0),
        );
        p.rect_filled(chip, 5, t.hover_wash());
        p.galley(chip.center() - n.size() / 2.0, n, t.text2);
        // Up against down, as a bar between the two counts.
        let changes = members().map(|r| r.get(Field::Change)).filter(|c| c.is_finite());
        let (mut up, mut down) = (0, 0);
        for c in changes {
            up += usize::from(c > 0.0);
            down += usize::from(c < 0.0);
        }
        const BAR: f32 = 96.0;
        if up + down == 0 || r.right() - chip.right() < BAR + 90.0 {
            return;
        }
        let font = theme::semibold(12.0);
        let right = r.right_center() - vec2(6.0, 0.0);
        let d = p.text(
            right,
            egui::Align2::RIGHT_CENTER,
            down.to_string(),
            font.clone(),
            t.down(),
        );
        let end = d.left() - 8.0;
        let bar = egui::Rect::from_center_size(egui::pos2(end - BAR / 2.0, r.center().y), vec2(BAR, 4.0));
        let (rise, fall) = split_bar(bar, up, down, ui.pixels_per_point());
        for (part, c) in [(rise, t.up()), (fall, t.down())] {
            if let Some(part) = part {
                p.rect_filled(part, 2, c);
            }
        }
        let u = p.text(
            egui::pos2(bar.left() - 8.0, r.center().y),
            egui::Align2::RIGHT_CENTER,
            up.to_string(),
            font,
            t.up(),
        );
        ui.interact(u.union(d), ui.id().with("breadth"), Sense::hover())
            .tip(trf!("{up} up, {down} down"));
    }

    fn trend_head(&self, ui: &mut Ui, t: &Theme, size: egui::Vec2) {
        if size.x > 0.0 {
            let (r, resp) = ui.allocate_exact_size(size, Sense::hover());
            let at = r.left_center() + vec2(20.0, 0.0);
            ui.painter()
                .text(at, egui::Align2::LEFT_CENTER, tr("Trend"), theme::medium(12.0), t.text3);
            resp.tip(trf!("The last {} bars", TREND));
        }
    }

    /// Between the setup and the table: Add indicator, Add filter, Save
    /// template, and (right, under Hidden at `right`) a new watchlist of the
    /// symbols that match. One row: with less room the last two are icons,
    /// with less still all four.
    fn screener_actions(&mut self, ui: &mut Ui, right: f32) {
        use crate::widgets::{Kind, button_in};
        let gap = 6.0;
        let labels = [
            tr("Add indicator"),
            tr("Add filter"),
            tr("Save template"),
            tr("Create new list"),
        ];
        let wide = labels.map(|l| (crate::widgets::widest(ui, theme::medium(13.0), [l]) + 52.0).max(72.0) + gap);
        let icon = 32.0 + gap;
        let room = ui.available_width();
        let few = wide.iter().sum::<f32>() > room;
        let slim = wide[0] + wide[1] + 2.0 * icon > room;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let now = ui.input(|i| i.time);
            let more = self.screener.setup.scripts.len() < MAX_SCRIPTS;
            if button_in(ui, slim, Kind::Secondary, more, ph::PLUS, labels[0]).clicked() {
                let k = self.screener.setup.scripts.len();
                self.screener.setup.scripts.push(ScriptCol::new(ScreenScript::None));
                self.screener.boxes.add(k, now);
                self.screener.choose = Some(k);
                self.save_screener();
            }
            if button_in(ui, slim, Kind::Secondary, true, ph::FUNNEL, labels[1]).clicked() {
                let k = self.screener.setup.filters.len();
                let new = Filter::new(Field::Change, Op::Above, 0.0);
                self.screener.setup.filters.push(new);
                self.screener.filters.add(k, now);
            }
            let some = !self.screener.setup.template().is_empty();
            if button_in(ui, few, Kind::Secondary, some, ph::FLOPPY_DISK, labels[2]).clicked() {
                self.modal = Some(Modal::SaveTemplate {
                    kind: TemplateKind::Screener,
                    name: String::new(),
                    keep_text: false,
                    look: None,
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space((ui.max_rect().right() - right).max(0.0));
                let found = self.screener.matches();
                if button_in(ui, few, Kind::Secondary, !found.is_empty(), ph::LIST_PLUS, labels[3]).clicked() {
                    self.new_watchlist_of(ui.ctx(), found);
                    self.layout.widget = Some(crate::shell::Widget::Watchlist);
                }
            });
        });
    }

    /// Templates (beside Hidden): the saved screens, the one in use lit;
    /// the bin shows on hover.
    fn screener_templates(&mut self, ui: &mut Ui, t: &Theme, slim: bool) -> Option<Pick> {
        let saved = self.store.templates(&TemplateKind::Screener.key()).to_vec();
        let now = self.screener.setup.template();
        let mut pick = None;
        let r = icon_combo("screen-templates", slim, ph::SQUARES_FOUR, tr("Templates"))
            .close_on_click_outside()
            .show_ui(ui, |ui| {
                ui.set_width(230.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                if saved.is_empty() {
                    ui.add_space(8.0);
                    ui.vertical_centered(|ui| ui.label(egui::RichText::new(tr("No templates yet")).color(t.text3)));
                    ui.add_space(8.0);
                }
                for tpl in &saved {
                    let on = serde_json::from_str::<ScreenTemplate>(&tpl.json).is_ok_and(|s| s == now);
                    let resp = crate::widgets::menu_item_trailing(ui, t, None, &tpl.name, "", on, 28.0);
                    let bin =
                        egui::Rect::from_center_size(resp.rect.right_center() - vec2(16.0, 0.0), vec2(24.0, 24.0));
                    let b = ui.interact(bin, resp.id.with("del"), Sense::click());
                    let near = crate::motion::hover_if(&resp, resp.hovered() || b.hovered());
                    if near > 0.0 {
                        ui.painter().text(
                            bin.center(),
                            egui::Align2::CENTER_CENTER,
                            ph::TRASH,
                            theme::regular(14.0),
                            crate::motion::with_alpha(
                                crate::motion::lerp_color(t.text3, t.neg, crate::motion::hover(&b)),
                                near,
                            ),
                        );
                    }
                    if b.tip(tr("Delete")).clicked() {
                        pick = Some(Pick::Delete(tpl.name.clone()));
                    } else if resp.clicked() {
                        pick = Some(Pick::Apply(tpl.name.clone()));
                        ui.close();
                    }
                }
            });
        self.still_open(ui, &r.response, "screener-templates");
        if slim {
            r.response.tip(tr("Templates"));
        }
        pick
    }

    /// Puts a saved screen in place of the indicators and filters, and
    /// runs it.
    pub(crate) fn apply_screen_template(&mut self, name: &str) {
        let Some(tpl) = self
            .store
            .templates(&TemplateKind::Screener.key())
            .iter()
            .find(|x| x.name == name)
            .and_then(|x| serde_json::from_str::<ScreenTemplate>(&x.json).ok())
        else {
            return;
        };
        let sc = &mut self.screener;
        sc.setup = std::mem::take(&mut sc.setup).with_template(tpl);
        (sc.editing, sc.panel, sc.boxes, sc.filters) = Default::default();
        if matches!(sc.sort.0, Field::Script(_)) {
            sc.sort = (Field::Change, true);
        }
        self.run_screener();
    }

    /// The toolbar: where, how often and Run, with Templates and Hidden on
    /// the right (under them in a narrow panel, as icons in a small tile),
    /// then each indicator box (whole, with its plot, settings and ×) on a
    /// row of its own. Widths are last frame's.
    fn screener_toolbar(&mut self, ui: &mut Ui, t: &Theme) {
        let gap = 6.0;
        let row_w = |name: &str| egui::Id::new(("screen-row", name));
        let width = |ui: &Ui, name: &str, first: f32| ui.data(|d| d.get_temp::<f32>(row_w(name))).unwrap_or(first);
        let keep = |ui: &Ui, name: &str, w: f32| ui.data_mut(|d| d.insert_temp(row_w(name), w));
        let corner = self.desks.corner;
        let room = ui.available_width() - corner;
        let named = format!("{}  {}", ph::PLAY, tr("Run"));
        let run_w = (crate::widgets::widest(ui, theme::medium(13.0), [named.as_str()]) + 28.0).max(72.0);
        let tf_w = width(ui, "tf", 64.0);
        // Too little for the first three: Run goes to the next row.
        let slim = UNIVERSE_W + tf_w + run_w + 2.0 * gap > room;
        let narrow = UNIVERSE_W + tf_w + run_w + width(ui, "right", 270.0) + 4.0 * gap > room;
        let mut pick = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let w = if slim {
                (room - tf_w - gap).max(70.0)
            } else {
                UNIVERSE_W
            };
            self.screen_piece(ui, cursor::Spot::ScreenUniverse, |a, ui| a.screener_universe(ui, w));
            let r = self.screen_piece(ui, cursor::Spot::ScreenInterval, |a, ui| a.screener_tf(ui));
            keep(ui, "tf", r.width());
            if !slim {
                self.screen_piece(ui, cursor::Spot::ScreenRun, |a, ui| a.screener_run(ui, false));
            }
            if narrow {
                if !slim {
                    self.screener_status(ui, t, ui.available_width() - corner);
                }
                return;
            }
            let left = ui.available_width() - width(ui, "right", 270.0) - corner - gap;
            self.screener_status(ui, t, left);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(corner);
                let rect = ui.scope(|ui| self.hidden_picker(ui, t, false)).response.rect;
                cursor::mark(ui, cursor::Spot::ScreenHidden, rect);
                ui.spacing_mut().item_spacing.x = gap;
                pick = self.screener_templates(ui, t, false);
                keep(ui, "right", ui.min_rect().width() - corner);
            });
        });
        if narrow {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                if slim {
                    // (Its name, if the two icons beside it leave the room.)
                    let tiny = run_w + 2.0 * (ICON_W + gap) > ui.available_width();
                    self.screen_piece(ui, cursor::Spot::ScreenRun, |a, ui| a.screener_run(ui, tiny));
                }
                pick = self.screener_templates(ui, t, slim);
                let rect = ui.scope(|ui| self.hidden_picker(ui, t, slim)).response.rect;
                cursor::mark(ui, cursor::Spot::ScreenHidden, rect);
                if !slim {
                    let side = ui.min_rect().width();
                    keep(ui, "right", side);
                } else {
                    self.screener_status(ui, t, ui.available_width());
                }
            });
        }
        // The indicator boxes, opening and folding away.
        let now = ui.input(|i| i.time);
        let mut remove = None;
        for k in 0..self.screener.setup.scripts.len() {
            let rows = self.screener.boxes;
            let top = ui.cursor().min;
            crate::widgets::unfold_by(ui, egui::Id::new(("screen-box", k)), rows.open(k, now), |ui| {
                if rows.going(k) {
                    ui.disable();
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(gap, gap);
                    self.screen_piece(ui, cursor::Spot::ScreenScript(k), |a, ui| {
                        if a.box_group(ui, t, k) {
                            remove = Some(k);
                        }
                    });
                });
            });
            if rows.coming(k) {
                keep_in_view(ui, top);
            }
        }
        if let Some(k) = remove {
            self.screener.boxes.close(k, now);
            if self.screener.editing == Some(k) {
                self.screener.editing = None;
            }
        }
        // After the boxes are drawn: a template changes how many there are.
        match pick {
            Some(Pick::Apply(name)) => return self.apply_screen_template(&name),
            Some(Pick::Delete(name)) => self.delete_template(TemplateKind::Screener, &name),
            None => {}
        }
        if let Some(k) = self.screener.boxes.settle(ui.ctx(), now) {
            self.remove_box(k);
        }
    }

    /// One piece of the toolbar, where the agent's cursor finds it.
    fn screen_piece(&mut self, ui: &mut Ui, spot: cursor::Spot, add: impl FnOnce(&mut App, &mut Ui)) -> egui::Rect {
        let rect = ui
            .scope(|ui| {
                ui.multiply_opacity(cursor::shown(ui, spot));
                add(self, ui);
            })
            .response
            .rect;
        cursor::mark(ui, spot, rect);
        rect
    }

    /// Hidden (top right): every column with a checkbox; tick one to keep
    /// it out of the table. Styled as the indicator boxes.
    fn hidden_picker(&mut self, ui: &mut Ui, t: &Theme, slim: bool) {
        let fields = Field::all(&self.screener.setup.scripts);
        let count = fields.iter().filter(|f| self.screener.setup.hidden.contains(f)).count();
        let names: Vec<(Field, String)> = fields.iter().map(|f| (*f, self.field_name(*f))).collect();
        let shown_id = egui::Id::new("screen-hidden-shown");
        let mut toggle = None;
        let r = icon_combo(
            "screen-hidden",
            slim,
            ph::EYE_SLASH,
            &format!("{}  {count}", tr("Hidden")),
        )
        .height(360.0)
        .close_on_click_outside()
        .show_ui(ui, |ui| {
            ui.set_width(250.0);
            let mut q: String = ui.data(|d| d.get_temp(shown_id.with("q"))).unwrap_or_default();
            let search = crate::widgets::search_field(ui, t, &mut q, tr("Search"), ui.available_width());
            if !ui.data(|d| d.get_temp::<bool>(shown_id).unwrap_or(false)) {
                search.request_focus();
                ui.data_mut(|d| d.insert_temp(shown_id, true));
            }
            ui.add_space(4.0);
            let ql = q.trim().to_lowercase();
            egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let mut any = false;
                for (f, name) in &names {
                    if !ql.is_empty() && !name.to_lowercase().contains(&ql) {
                        continue;
                    }
                    any = true;
                    // Ticked = hidden, with the app's own checkbox.
                    let mut hide = self.screener.setup.hidden.contains(f);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        if crate::widgets::checkbox(ui, &mut hide, name.as_str()).changed() {
                            toggle = Some(*f);
                        }
                    });
                }
                if !any {
                    ui.add_space(8.0);
                    ui.vertical_centered(|ui| ui.label(egui::RichText::new(tr("No matches")).color(t.text3)));
                    ui.add_space(8.0);
                }
            });
            ui.data_mut(|d| d.insert_temp(shown_id.with("q"), q));
        });
        if !egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&r.response)) {
            ui.data_mut(|d| {
                d.insert_temp(shown_id, false);
                d.insert_temp(shown_id.with("q"), String::new());
            });
        }
        if let Some(f) = toggle {
            let h = &mut self.screener.setup.hidden;
            if let Some(i) = h.iter().position(|x| *x == f) {
                h.remove(i);
            } else {
                h.push(f);
            }
            self.save_screener();
        }
    }

    fn screener_universe(&mut self, ui: &mut Ui, width: f32) {
        let was = cursor::was(ui, cursor::Spot::ScreenUniverse);
        let now = self.screener.setup.universe.clone();
        if let Some(u) = self.universe_picker(ui, "screen-universe", width, &now, was, None) {
            self.screener.setup.universe = u;
        }
    }

    fn screener_tf(&mut self, ui: &mut Ui) {
        let label = cursor::was(ui, cursor::Spot::ScreenInterval).unwrap_or_else(|| self.screener.setup.tf.clone());
        crate::widgets::combo("screen-tf")
            .selected_text(label)
            .width(60.0)
            .show_ui(ui, |ui| {
                for tf in ["15m", "1h", "4h", "1D", "1W"] {
                    let on = self.screener.setup.tf == tf;
                    if crate::widgets::option(ui, on, tf).clicked() {
                        self.screener.setup.tf = tf.into();
                    }
                }
            });
    }

    fn screener_run(&mut self, ui: &mut Ui, slim: bool) {
        let name = if slim { "" } else { tr("Run") };
        let any = self.universe(&self.screener.setup.universe).is_some();
        // It stands out while there's something new to run.
        let kind = match self.screener.needs_run() {
            true => crate::widgets::Kind::Primary,
            false => crate::widgets::Kind::Secondary,
        };
        if crate::widgets::button(ui, kind, any, Some(ph::PLAY), name)
            .tip(tr("Fetch and measure every symbol"))
            .clicked()
        {
            self.run_screener();
        }
    }

    /// How the run is going, in the `room` beside it.
    fn screener_status(&mut self, ui: &mut Ui, t: &Theme, room: f32) {
        if room < 16.0 {
            return;
        }
        let left = room - self.screener_switch(ui, t, room) - ui.spacing().item_spacing.x;
        // Not before the agent has pressed Run.
        let failed = self.screener.rows.iter().any(|r| r.error.is_some());
        let news = self.screener.busy() || failed;
        if !news || left < 40.0 || cursor::pending(ui, cursor::Spot::ScreenRun) {
            return;
        }
        let text = egui::RichText::new(trm(&self.screener.status)).color(t.text3);
        let size = vec2(left, ui.available_height());
        ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
            ui.add(egui::Label::new(text).truncate());
        });
    }

    /// Live or not, a click to change it; its width.
    fn screener_switch(&mut self, ui: &mut Ui, t: &Theme, room: f32) -> f32 {
        let on = self.screener.setup.live;
        let name = if on { tr("Live") } else { tr("Not live") };
        let font = egui::TextStyle::Body.resolve(ui.style());
        let text = ui
            .painter()
            .layout_no_wrap(name.to_string(), font, egui::Color32::PLACEHOLDER);
        let whole = 14.0 + text.size().x;
        // (No room for its name: the dot alone.)
        let named = whole <= room;
        let size = vec2(if named { whole } else { 16.0 }, 24.0);
        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, name));
        let hover = crate::motion::toggle(ui.ctx(), r.id, r.hovered(), crate::motion::MICRO);
        let lit = crate::motion::toggle(ui.ctx(), r.id.with("on"), on, crate::motion::MICRO);
        let dot = egui::pos2(rect.left() + 4.0, rect.center().y);
        let ink = t.text3.lerp_to_gamma(t.text2, lit.max(hover));
        ui.painter().circle_filled(dot, 3.0, t.text3.lerp_to_gamma(t.up(), lit));
        if named {
            let at = egui::pos2(rect.left() + 14.0, rect.center().y - text.size().y / 2.0);
            ui.painter().galley(at, text, ink);
        }
        let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
        let r = match self.screener.is_live() {
            true => {
                let min = self.screener.oldest_minutes();
                r.tip(trf!("Prices are live, volumes from the last {} min", min))
            }
            false => r.tip(tr("Keep prices and volumes up to date")),
        };
        if r.clicked() {
            self.screener_go_live(!on);
        }
        size.x
    }

    /// Starts or stops keeping the table up to date; what wasn't run yet
    /// is run.
    pub(crate) fn screener_go_live(&mut self, on: bool) {
        self.screener.setup.live = on;
        self.save_screener();
        if on && self.screener.needs_run() && !self.screener.busy() {
            self.run_screener();
        }
    }

    /// A column's name for the filters and the table.
    fn field_name(&self, f: Field) -> String {
        match f {
            Field::Script(i) => self.screen_col_name(i as usize),
            f => tr(f.name()).to_string(),
        }
    }

    /// One indicator box: its searchable list, its plot (for a script
    /// with several), its settings and (with more than one box) a ×.
    /// Returns whether × was pressed.
    fn box_group(&mut self, ui: &mut Ui, t: &Theme, k: usize) -> bool {
        let mut remove = false;
        self.script_box(ui, t, k);
        let col = self.screener.setup.scripts[k].clone();
        let meta = self.col_meta(&col);
        // Which plot to read, for a script with several.
        if let Some(m) = meta.filter(|m| m.plots.len() > 1) {
            let mut plot = col.plot();
            let r = crate::widgets::combo(("screen-plot", k))
                .selected_text(m.plots.get(plot).map_or(tr("Plot").to_string(), |p| {
                    crate::i18n::of_study(m, p.title).to_string()
                }))
                .width(110.0)
                .truncate()
                .show_ui(ui, |ui| {
                    let mut c = false;
                    for (i, p) in m.plots.iter().enumerate() {
                        c |=
                            crate::widgets::option_value(ui, &mut plot, i, crate::i18n::of_study(m, p.title)).changed();
                    }
                    c
                });
            if r.inner == Some(true) {
                self.screener.setup.scripts[k].set_plot(plot);
                self.save_screener();
            }
        }
        if meta.is_some_and(|m| !m.inputs.is_empty()) {
            let open = self.screener.editing == Some(k);
            let gear = crate::widgets::button(
                ui,
                if open {
                    crate::widgets::Kind::Primary
                } else {
                    crate::widgets::Kind::Secondary
                },
                true,
                Some(ph::SLIDERS_HORIZONTAL),
                "",
            )
            .tip(tr("Settings"));
            if gear.clicked() {
                self.screener.editing = if open { None } else { Some(k) };
            }
        }
        remove |= crate::widgets::button(ui, crate::widgets::Kind::Secondary, true, Some(ph::X), "")
            .tip(tr("Remove"))
            .clicked();
        remove
    }

    /// Takes away box `k`, its column's values and filters with it.
    fn remove_box(&mut self, k: usize) {
        // Its column goes and the others are as they were: no run needed.
        if !self.screener.needs_run()
            && let Some(ran) = &mut self.screener.ran
        {
            ran.remove_script(k);
        }
        self.screener.setup.remove_script(k);
        self.screener.editing = match self.screener.editing {
            Some(e) if e == k => None,
            Some(e) if e > k => Some(e - 1),
            e => e,
        };
        // Later columns move down one.
        let moved = |f: Field| match f {
            Field::Script(i) if i as usize == k => None,
            Field::Script(i) if i as usize > k => Some(Field::Script(i - 1)),
            f => Some(f),
        };
        for r in &mut self.screener.rows {
            r.values = r.values.drain().filter_map(|(f, v)| Some((moved(f)?, v))).collect();
            r.series = r.series.drain().filter_map(|(f, v)| Some((moved(f)?, v))).collect();
        }
        if matches!(self.screener.sort.0, Field::Script(_)) {
            self.screener.sort = (Field::Change, true);
        }
        self.save_screener();
    }

    /// One indicator box: No script, the Pine files and the built-ins,
    /// with a search at the top (typing goes there when it opens; Enter
    /// takes the first match).
    fn script_box(&mut self, ui: &mut Ui, t: &Theme, k: usize) {
        let mut pick = None;
        let shown_id = egui::Id::new(("screen-box-shown", k));
        let current = self.screener.setup.scripts[k].script.clone();
        let label = match &current {
            ScreenScript::None => tr("No script").to_string(),
            _ => self.screen_col_name(k),
        };
        let r = crate::widgets::combo(("screen-script", k))
            .selected_text(format!("{}  {label}", ph::FUNCTION))
            .width(180.0)
            .truncate()
            .height(360.0)
            .close_on_click_outside()
            .show_ui(ui, |ui| {
                // As the timezone list: a search on top, rows with a grey
                // note on the right, rules between the groups.
                ui.set_width(270.0);
                let q = &mut self.screener.add_query;
                let search = crate::widgets::search_field(ui, t, q, tr("Search"), ui.available_width());
                if !ui.data(|d| d.get_temp::<bool>(shown_id).unwrap_or(false)) {
                    search.request_focus();
                    ui.data_mut(|d| d.insert_temp(shown_id, true));
                }
                ui.add_space(4.0);
                let words: Vec<String> = q.to_lowercase().split_whitespace().map(String::from).collect();
                let hit = |texts: &[&str]| {
                    let all = texts.join(" ").to_lowercase();
                    words.iter().all(|w| all.contains(w.as_str()))
                };
                let pine: Vec<String> = self
                    .script_files()
                    .into_iter()
                    .filter(|f| f.ends_with(".pine") && hit(&[f]))
                    .collect();
                let builtins: Vec<&'static opentern_series::Meta> = opentern_series::builtins::all()
                    .iter()
                    .filter(|m| !m.plots.is_empty() && hit(&[tr(m.name), m.name, m.short, m.id]))
                    .collect();
                if search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    pick = pine
                        .first()
                        .map(|f| ScreenScript::Pine(f.clone(), 0))
                        .or_else(|| builtins.first().map(|m| ScreenScript::Builtin(m.id.into(), 0)));
                }
                egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let mut groups = 0;
                    if words.is_empty() {
                        if crate::widgets::menu_item(ui, t, None, tr("No script"), "", current == ScreenScript::None)
                            .clicked()
                        {
                            pick = Some(ScreenScript::None);
                        }
                        groups += 1;
                    }
                    if !pine.is_empty() {
                        if groups > 0 {
                            crate::widgets::menu_rule(ui, t);
                        }
                        groups += 1;
                    }
                    for f in &pine {
                        let on = matches!(&current, ScreenScript::Pine(x, _) if x == f);
                        let name = f.trim_end_matches(".pine");
                        if crate::widgets::menu_item(ui, t, None, name, "Pine", on).clicked() {
                            pick = Some(ScreenScript::Pine(f.clone(), 0));
                        }
                    }
                    if !builtins.is_empty() && groups > 0 {
                        crate::widgets::menu_rule(ui, t);
                    }
                    for m in &builtins {
                        let on = matches!(&current, ScreenScript::Builtin(x, _) if x == m.id);
                        let short = if tr(m.short) == tr(m.name) { "" } else { tr(m.short) };
                        if crate::widgets::menu_item(ui, t, None, tr(m.name), short, on).clicked() {
                            pick = Some(ScreenScript::Builtin(m.id.into(), 0));
                        }
                    }
                    if pine.is_empty() && builtins.is_empty() {
                        ui.add_space(8.0);
                        ui.vertical_centered(|ui| ui.label(egui::RichText::new(tr("No matches")).color(t.text3)));
                        ui.add_space(8.0);
                    }
                });
                if pick.is_some() {
                    ui.close();
                }
            });
        // A box just added opens its list.
        if self.screener.choose == Some(k) {
            self.screener.choose = None;
            egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&r.response));
        }
        let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&r.response));
        let was = ui.data(|d| d.get_temp::<bool>(shown_id).unwrap_or(false));
        if !open && was {
            ui.data_mut(|d| d.insert_temp(shown_id, false));
            self.screener.add_query.clear();
        }
        let Some(s) = pick else { return };
        self.screener.add_query.clear();
        // The same script again keeps its settings; another starts fresh.
        let same = match (&s, &current) {
            (ScreenScript::Pine(a, _), ScreenScript::Pine(b, _)) => a == b,
            (ScreenScript::Builtin(a, _), ScreenScript::Builtin(b, _)) => a == b,
            _ => false,
        };
        if same {
            return;
        }
        if let ScreenScript::Pine(f, _) = &s {
            let f = f.clone();
            self.pine_meta(&f);
        }
        let had = current != ScreenScript::None;
        self.screener.setup.scripts[k] = ScriptCol::new(s.clone());
        // Its old column's values and filters don't fit the new script.
        if had || s == ScreenScript::None {
            self.screener
                .setup
                .filters
                .retain(|f| f.field != Field::Script(k as u8) && f.against != Some(Field::Script(k as u8)));
            for r in &mut self.screener.rows {
                r.values.remove(&Field::Script(k as u8));
                r.series.remove(&Field::Script(k as u8));
            }
        }
        if s == ScreenScript::None && self.screener.editing == Some(k) {
            self.screener.editing = None;
        }
        self.save_screener();
    }

    /// The open indicator box's settings (its inputs). They apply on the
    /// next Run.
    fn screener_script_settings(&mut self, ui: &mut Ui, t: &Theme) {
        // Time inputs show in the chart's time zone.
        let tz = self.chart.tz.clone();
        let Some(k) = self.screener.panel.filter(|k| *k < self.screener.setup.scripts.len()) else {
            self.screener.editing = None;
            self.screener.panel = None;
            return;
        };
        if let ScreenScript::Pine(f, _) = &self.screener.setup.scripts[k].script {
            let f = f.clone();
            self.pine_meta(&f);
        }
        let col = self.screener.setup.scripts[k].clone();
        let meta = self.col_meta(&col);
        let mut inputs = self.col_inputs(&col);
        let mut changed = false;
        let mut reset = false;
        let mut close = false;
        egui::Frame::new()
            .fill(t.elevated)
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_max_width(460.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(self.screen_col_name(k)).font(theme::semibold(13.0)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if crate::widgets::button(ui, crate::widgets::Kind::Secondary, true, Some(ph::X), "")
                            .tip(tr("Close"))
                            .clicked()
                        {
                            close = true;
                        }
                        if col.inputs.is_some()
                            && crate::widgets::button(ui, crate::widgets::Kind::Secondary, true, None, tr("Reset"))
                                .tip(tr("Back to the indicator's defaults"))
                                .clicked()
                        {
                            reset = true;
                        }
                    });
                });
                let Some(m) = meta else {
                    ui.label(egui::RichText::new(tr("Couldn't read this script.")).color(t.text3));
                    return;
                };
                egui::ScrollArea::vertical()
                    .id_salt(("screen-settings", k))
                    .max_height(220.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if let Some(ins) = inputs.as_mut() {
                            changed |= crate::dialogs::study::input_rows(ui, t, m, ins, &[], false, &tz).0;
                        }
                    });
            });
        let col = &mut self.screener.setup.scripts[k];
        if changed && inputs.is_some() {
            col.inputs = inputs;
        }
        if reset {
            col.inputs = None;
        }
        if changed || reset {
            self.save_screener();
        }
        if close {
            self.screener.editing = None;
        }
    }
}

/// `bar` cut in two by `up` against `down`, a gap between them. Both are cut
/// from the same bar on whole pixels, so neither looks taller, and a side
/// with one of many is still as wide as it's high.
fn split_bar(bar: egui::Rect, up: usize, down: usize, ppp: f32) -> (Option<egui::Rect>, Option<egui::Rect>) {
    let px = |v: f32| (v * ppp).round() / ppp;
    let (h, gap) = (px(bar.height()).max(1.0 / ppp), px(2.0).max(1.0 / ppp));
    let top = px(bar.center().y - h / 2.0);
    let (left, right) = (px(bar.left()), px(bar.right()));
    let part = |a: f32, b: f32| Some(egui::Rect::from_min_max(egui::pos2(a, top), egui::pos2(b, top + h)));
    match (up, down) {
        (0, 0) => (None, None),
        (_, 0) => (part(left, right), None),
        (0, _) => (None, part(left, right)),
        _ => {
            let room = right - left - gap;
            let w = px(room * up as f32 / (up + down) as f32).clamp(h, room - h);
            (part(left, left + w), part(left + w + gap, right))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rising_and_falling_are_equally_tall() {
        for ppp in [1.0, 1.25, 1.5, 1.75, 2.0, 3.0] {
            for y in 0..40 {
                let bar = egui::Rect::from_min_size(egui::pos2(100.3, 50.0 + y as f32 * 0.13), vec2(96.0, 4.0));
                for (up, down) in [(7, 3), (5, 5), (1, 499), (499, 1)] {
                    let (a, b) = split_bar(bar, up, down, ppp);
                    let (a, b) = (a.unwrap(), b.unwrap());
                    assert_eq!((a.top(), a.bottom()), (b.top(), b.bottom()));
                    for v in [a.top(), a.bottom(), a.left(), a.right(), b.left(), b.right()] {
                        assert!((v * ppp - (v * ppp).round()).abs() < 1e-2, "{v} at {ppp}");
                    }
                    assert!(a.width() >= a.height() - 1e-3 && b.width() >= b.height() - 1e-3);
                    assert!(a.right() < b.left() && b.right() <= bar.right() + 1.0);
                }
                let (a, b) = split_bar(bar, 4, 0, ppp);
                assert!(b.is_none() && a.unwrap().width() > 95.0);
            }
        }
    }

    fn bars(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let c = 100.0 + i as f64 * 0.5;
                Bar {
                    time: i as i64 * 86_400_000,
                    open: c - 0.2,
                    high: c + 1.0,
                    low: c - 1.0,
                    close: c,
                    quote_volume: None,
                    volume: 1000.0 + i as f64,
                }
            })
            .collect()
    }

    #[test]
    fn measures_and_filters() {
        let tf = Timeframe::parse("1D").unwrap();
        let v = measure(&bars(300), tf, &sym("BINANCE:X", AssetKind::Crypto), &[])
            .unwrap()
            .values;
        assert!((v[&Field::Last] - 249.5).abs() < 1e-9);
        assert!(v[&Field::Change] > 0.0);
        assert!(v[&Field::Rsi] > 70.0, "a steady climb is overbought");
        assert!(v[&Field::Sma50] > 0.0 && v[&Field::Sma200] > v[&Field::Sma50]);
        let row = Row {
            values: v,
            done: true,
            ..Row::new(Symbol::bare("X"), false)
        };
        let f = Filter::new;
        assert!(row.passes(&[f(Field::Rsi, Op::Above, 50.0)]));
        assert!(!row.passes(&[f(Field::Rsi, Op::Above, 50.0), f(Field::Change, Op::Below, 0.0)]));
    }

    fn pine_job(src: &str, env: &opentern_pine::Env, inputs: Option<Inputs>) -> Job {
        Job::Pine(Box::new(PineJob {
            src: src.into(),
            file: "t.pine".into(),
            env: env.clone(),
            plot: 0,
            inputs,
        }))
    }

    #[test]
    fn pine_strategy_column_respects_the_last_bar_phase() {
        let tf = Timeframe::parse("1D").unwrap();
        let env = opentern_pine::Env::default();
        let jobs = [
            pine_job(
                "//@version=6\nstrategy(\"t\", calc_on_every_tick=false)\nplot(bar_index)\n",
                &env,
                None,
            ),
            pine_job(
                "//@version=6\nindicator(\"t\")\nplot(barstate.isconfirmed ? 1 : 0)\n",
                &env,
                None,
            ),
        ];
        let closed = bars(2);
        let shift = jiff::Timestamp::now().as_millisecond() - closed[1].time;
        let forming = closed
            .iter()
            .map(|bar| Bar {
                time: bar.time + shift,
                ..*bar
            })
            .collect::<Vec<_>>();
        for (bars, is_forming, strategy_value) in [(&forming, true, 0.0), (&closed, false, 1.0)] {
            let result = measure(bars, tf, &sym("BINANCE:X", AssetKind::Crypto), &jobs).unwrap();
            assert_eq!(result.forming, is_forming);
            // An indicator is told too (issue #171; it never was).
            assert_eq!(result.values[&Field::Script(1)], if is_forming { 0.0 } else { 1.0 });
            assert_eq!(result.values[&Field::Script(0)], strategy_value, "forming={is_forming}");
        }
    }

    #[test]
    fn pine_script_column() {
        let tf = Timeframe::parse("1D").unwrap();
        let env = opentern_pine::Env {
            tickerid: "X".into(),
            description: String::new(),
            mintick: 0.01,
            currency: "USD".into(),
            kind: "stock".into(),
            min_qty: 0.0,
            timezone: "UTC".into(),
            libraries: Vec::new(),
            feeds: Default::default(),
            prints: Default::default(),
        };
        let src = "//@version=5\nindicator(\"t\")\nplot(close - close[10])\n";
        let job = pine_job(src, &env, None);
        let v = measure(&bars(100), tf, &sym("BINANCE:X", AssetKind::Crypto), &[job])
            .unwrap()
            .values;
        assert!((v[&Field::Script(0)] - 5.0).abs() < 1e-9);
        // Its own inputs: a length of 4 instead of 10.
        let src = "//@version=5\nindicator(\"t\")\nn = input.int(10, \"n\")\nplot(close - close[n])\n";
        let mut ins = Inputs::default();
        ins.set("n", Value::Int(4));
        let jobs = [pine_job(src, &env, None), pine_job(src, &env, Some(ins))];
        let v = measure(&bars(100), tf, &sym("BINANCE:X", AssetKind::Crypto), &jobs)
            .unwrap()
            .values;
        assert!((v[&Field::Script(0)] - 5.0).abs() < 1e-9);
        assert!(
            (v[&Field::Script(1)] - 2.0).abs() < 1e-9,
            "{:?}",
            v.get(&Field::Script(1))
        );
    }

    /// Several built-in columns, each with its own inputs: RSI 14 and RSI 2.
    #[test]
    fn several_script_columns_with_their_own_inputs() {
        let tf = Timeframe::parse("1D").unwrap();
        let m = opentern_series::builtins::by_id("rsi").unwrap();
        let mut short = m.default_inputs();
        short.set("length", Value::Int(2));
        let mut b = bars(120);
        // A last bar that falls hard: a 2-bar RSI drops far more than a 14.
        let c = b[118].close;
        b[119].close = c - 30.0;
        b[119].low = c - 31.0;
        let jobs = [Job::Builtin(m, m.default_inputs(), 0), Job::Builtin(m, short, 0)];
        let v = measure(&b, tf, &sym("BINANCE:X", AssetKind::Crypto), &jobs)
            .unwrap()
            .values;
        let (r14, r2) = (v[&Field::Script(0)], v[&Field::Script(1)]);
        assert!((r14 - v[&Field::Rsi]).abs() < 1e-9, "the default is the fixed RSI (14)");
        assert!(r2 < r14, "{r2} vs {r14}");
    }

    /// Saves from before several columns load: their one script is the
    /// first column, and a filter on "Script" filters it.
    #[test]
    fn old_saves_become_the_first_column() {
        let old = r#"{"universe":{"Preset":"Crypto majors"},"tf":"1D","filters":[{"field":"Script","op":"Above","value":50.0},{"field":"Rsi","op":"Below","value":30.0}],"script":{"Builtin":["rsi",0]}}"#;
        let s = serde_json::from_str::<ScreenSetup>(old).unwrap().migrated();
        assert_eq!(s.scripts, [ScriptCol::new(ScreenScript::Builtin("rsi".into(), 0))]);
        assert_eq!(s.filters[0].field, Field::Script(0));
        assert_eq!(s.filters[1].field, Field::Rsi);
        // Saved again and read back: the same.
        let again: ScreenSetup = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(again.migrated().scripts, s.scripts);
        // No script: no columns, and the filter on it goes.
        let none = r#"{"filters":[{"field":"Script","op":"Above","value":1.0}],"script":"None"}"#;
        let s = serde_json::from_str::<ScreenSetup>(none).unwrap().migrated();
        assert!(s.scripts.is_empty() && s.filters.is_empty());
    }

    #[test]
    fn removing_a_column_moves_the_filters_on_later_ones() {
        let mut s = ScreenSetup::default();
        for id in ["rsi", "macd", "atr"] {
            s.scripts.push(ScriptCol::new(ScreenScript::Builtin(id.into(), 0)));
        }
        let f = |k| Filter::new(Field::Script(k), Op::Above, 0.0);
        s.filters = vec![f(0), f(1), f(2)];
        s.hidden = vec![Field::Rsi, Field::Script(1), Field::Script(2)];
        s.remove_script(1);
        assert_eq!(s.scripts.len(), 2);
        assert_eq!(s.hidden, [Field::Rsi, Field::Script(1)]);
        assert_eq!(
            s.filters.iter().map(|x| x.field).collect::<Vec<_>>(),
            [Field::Script(0), Field::Script(1)]
        );
    }

    fn row_of(series: &[(Field, &[f64])], forming: bool) -> Row {
        Row {
            values: series.iter().map(|(f, s)| (*f, *s.last().unwrap())).collect(),
            series: series.iter().map(|(f, s)| (*f, s.to_vec())).collect(),
            forming,
            done: true,
            ..Row::new(Symbol::bare("X"), false)
        }
    }

    /// "RSI crossed above 60": a fresh cross, not already above.
    #[test]
    fn crossing_a_value_is_a_fresh_cross() {
        let up = Filter::new(Field::Rsi, Op::CrossedAbove, 60.0);
        let fresh = row_of(&[(Field::Rsi, &[50.0, 55.0, 58.0, 63.0])], false);
        let already = row_of(&[(Field::Rsi, &[61.0, 64.0, 66.0, 70.0])], false);
        let touched = row_of(&[(Field::Rsi, &[55.0, 60.0, 62.0])], false);
        assert!(fresh.meets(&up));
        assert!(!already.meets(&up), "above all along isn't a cross");
        assert!(touched.meets(&up), "from exactly 60 up counts");
        assert!(already.meets(&Filter::new(Field::Rsi, Op::Above, 60.0)));
        // Crossed below, and 70 instead of 60.
        let down = Filter::new(Field::Rsi, Op::CrossedBelow, 70.0);
        assert!(row_of(&[(Field::Rsi, &[75.0, 72.0, 68.0])], false).meets(&down));
        assert!(!row_of(&[(Field::Rsi, &[75.0, 72.0, 71.0])], false).meets(&down));
    }

    #[test]
    fn a_cross_within_the_last_bars() {
        // Crossed three bars ago, still above.
        let r = row_of(&[(Field::Rsi, &[50.0, 58.0, 62.0, 64.0, 66.0])], false);
        let mut f = Filter::new(Field::Rsi, Op::CrossedAbove, 60.0);
        assert!(!r.meets(&f), "not on the last bar");
        f.within = 2;
        assert!(!r.meets(&f));
        f.within = 3;
        assert!(r.meets(&f));
    }

    /// With closed bars only, the forming bar is left out: a cross it
    /// makes doesn't count yet, one the last closed bar made does.
    #[test]
    fn closed_bars_leave_out_the_forming_one() {
        let mut f = Filter::new(Field::Rsi, Op::CrossedAbove, 60.0);
        f.closed = true;
        let forming_cross = row_of(&[(Field::Rsi, &[50.0, 55.0, 61.0])], true);
        assert!(!forming_cross.meets(&f));
        let closed_cross = row_of(&[(Field::Rsi, &[55.0, 61.0, 59.0])], true);
        assert!(closed_cross.meets(&f));
        // A bar that's done counts as closed.
        assert!(row_of(&[(Field::Rsi, &[50.0, 55.0, 61.0])], false).meets(&f));
    }

    /// Against another column: price crossing above its SMA-relative
    /// stand-in, RSI above a script column.
    #[test]
    fn against_another_column() {
        let r = row_of(
            &[
                (Field::Rsi, &[40.0, 48.0, 55.0]),
                (Field::Script(0), &[45.0, 50.0, 52.0]),
            ],
            false,
        );
        let mut f = Filter::new(Field::Rsi, Op::CrossedAbove, 0.0);
        f.against = Some(Field::Script(0));
        assert!(r.meets(&f));
        f.op = Op::Below;
        assert!(!r.meets(&f));
        // A column that isn't there doesn't match.
        f.op = Op::Above;
        f.against = Some(Field::Script(3));
        assert!(!r.meets(&f));
    }

    /// Whether the last bar is done goes by its market's hours.
    #[test]
    fn a_stocks_daily_bar_is_done_when_its_session_closes() {
        use crate::strategy::bar_end;
        let day = |d: &str| {
            let d: jiff::civil::Date = d.parse().unwrap();
            d.to_zoned(jiff::tz::TimeZone::UTC)
                .unwrap()
                .timestamp()
                .as_millisecond()
        };
        let (d, tcs) = (Timeframe::parse("1D").unwrap(), sym("NSE:TCS", AssetKind::Stock));
        // Friday 18 Dec 2026: 15:30 in India is 10:00 UTC.
        let friday = day("2026-12-18");
        assert_eq!(bar_end(&tcs, d, friday, false), friday + 10 * 3_600_000);
        // A month still under way isn't done.
        let this_month = jiff::Timestamp::now()
            .to_zoned(jiff::tz::TimeZone::UTC)
            .date()
            .first_of_month();
        let bar = Bar {
            time: this_month
                .to_zoned(jiff::tz::TimeZone::UTC)
                .unwrap()
                .timestamp()
                .as_millisecond(),
            ..bars(1)[0]
        };
        let m = Timeframe::parse("1M").unwrap();
        let coin = sym("BINANCE:X", AssetKind::Crypto);
        assert!(measure(&[bar], m, &coin, &[]).unwrap().forming);
    }

    /// The table's latest values are the series' ends, and the series line
    /// up bar for bar.
    #[test]
    fn series_end_on_the_latest_values() {
        let tf = Timeframe::parse("1D").unwrap();
        let m = measure(&bars(300), tf, &sym("BINANCE:X", AssetKind::Crypto), &[]).unwrap();
        for (f, s) in &m.series {
            assert_eq!(s.len(), KEEP, "{f:?}");
            if let Some(v) = m.values.get(f) {
                assert_eq!(s.last(), Some(v));
            }
        }
        assert!(!m.forming, "old bars are done");
    }

    #[test]
    fn field_keys_for_the_agent() {
        let b = |id: &str| ScriptCol::new(ScreenScript::Builtin(id.into(), 0));
        // An empty box in the middle has no column; the others keep their place.
        let boxes = [b("rsi"), ScriptCol::new(ScreenScript::None), b("macd")];
        let keys: Vec<String> = Field::all(&boxes).iter().map(|f| f.key()).collect();
        assert_eq!(
            keys,
            [
                "last",
                "change",
                "perf_week",
                "perf_month",
                "perf_half",
                "perf_year",
                "volume",
                "rel_volume",
                "rsi",
                "sma50",
                "sma200",
                "atr",
                "script",
                "script_3"
            ]
        );
    }

    #[test]
    fn a_template_keeps_indicators_filters_and_hidden() {
        let mut s = ScreenSetup {
            tf: "4h".into(),
            ..Default::default()
        };
        assert!(s.template().is_empty());
        s.scripts = vec![
            ScriptCol::new(ScreenScript::Builtin("sma".into(), 0)),
            ScriptCol::new(ScreenScript::None),
        ];
        s.filters = vec![Filter::new(Field::Script(0), Op::Below, 5.0)];
        s.hidden = vec![Field::Atr];
        let tpl = s.template();
        assert_eq!(tpl.scripts.len(), 1, "the empty box is left out");
        let back: ScreenTemplate = serde_json::from_str(&serde_json::to_string(&tpl).unwrap()).unwrap();
        let on = ScreenSetup::default().with_template(back);
        assert_eq!(on.template(), tpl);
        assert_eq!(on.tf, "1D", "the interval stays");
    }

    /// Save template, change the setup, then one click brings it back and
    /// runs it; Create new list keeps the matches in a list of their own.
    #[test]
    fn a_cheap_coin_keeps_its_decimals() {
        let coin = sym("BINANCE:TRXUSDT", AssetKind::Crypto);
        assert_eq!(finer_tick(&coin, &[0.2834, 0.28, 0.281]), 1e-4);
        assert_eq!(finer_tick(&coin, &[47_162.19, 47_000.0]), 0.01);
        assert_eq!(finer_tick(&coin, &[]), 0.01);
        let stock = sym("NASDAQ:AAPL", AssetKind::Stock);
        assert_eq!(finer_tick(&stock, &[341.820_007_3]), 0.01);
    }

    #[test]
    fn templates_and_a_list_of_the_matches() {
        use crate::drive::Driver;
        use egui::{Event, Key, Modifiers};
        let press = |d: &mut Driver, text: &str| {
            let at = d
                .all_texts()
                .into_iter()
                .find(|(s, _)| s.contains(text))
                .unwrap_or_else(|| panic!("no {text}"))
                .1
                .center();
            d.click(at);
            d.frame(vec![]);
        };
        let mut d = Driver::new("screener-templates");
        d.app.layout.tab = Some(crate::shell::Tab::Screener);
        d.app.last_tab = crate::shell::Tab::Screener;
        d.app.layout.widget = None;
        for _ in 0..60 {
            d.frame(vec![]);
        }
        d.app.screener.setup.scripts = vec![
            ScriptCol::new(ScreenScript::Builtin("rsi".into(), 0)),
            ScriptCol::new(ScreenScript::Builtin("sma".into(), 0)),
        ];
        d.app.screener.setup.filters = vec![Filter::new(Field::Last, Op::Above, 0.0)];
        let saved = d.app.screener.setup.template();
        d.frame(vec![]);
        press(&mut d, tr("Save template"));
        assert!(d.app.modal.is_some(), "asks for a name");
        d.frame(vec![Event::Text("Dips".into())]);
        d.key(Key::Enter, Modifiers::NONE);
        assert!(d.app.modal.is_none(), "saved");

        // Fewer boxes than the template, then back with one click.
        d.app.screener.setup.remove_script(1);
        d.app.screener.setup.filters.clear();
        d.frame(vec![]);
        press(&mut d, tr("Templates"));
        for _ in 0..30 {
            d.frame(vec![]);
        }
        press(&mut d, "Dips");
        assert_eq!(d.app.screener.setup.template(), saved);
        assert!(!d.app.screener.rows.is_empty(), "it runs");
        d.wait(|a| a.screener.pending == 0);

        let lists = d.app.watchlists.len();
        let want: Vec<String> = d.app.screener.matches().iter().map(|s| s.id.clone()).collect();
        assert!(!want.is_empty());
        press(&mut d, tr("Create new list"));
        assert_eq!(d.app.watchlists.len(), lists + 1);
        let got: Vec<String> = d.app.watchlist().iter().map(|s| s.id.clone()).collect();
        assert_eq!(got, want, "the matches, in the table's order");
        assert!(d.app.layout.widget == Some(crate::shell::Widget::Watchlist));
    }

    /// A Pine column's requests get their bars: another symbol's, and this
    /// one's longer ones from before the first it has.
    #[test]
    fn a_pine_columns_requests_are_loaded() {
        let mut d = crate::drive::Driver::new("screener-requests");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("both.pine"),
            "//@version=6\nindicator(\"Both\")\neth = request.security(\"BINANCE:ETHUSDT\", timeframe.period, close)\nw = request.security(syminfo.tickerid, \"1W\", ta.sma(close, 200))\nplot(eth)\nplot(w)\n",
        )
        .unwrap();
        d.frame(vec![]);
        d.app.screener.setup.tf = "1D".into();
        d.app.screener.setup.scripts = vec![
            ScriptCol::new(ScreenScript::Pine("both.pine".into(), 0)),
            ScriptCol::new(ScreenScript::Pine("both.pine".into(), 1)),
        ];
        d.app.run_screener();
        d.wait(|a| a.screener.pending == 0);
        let sc = &d.app.screener;
        assert!(sc.rows.len() > 2);
        let row = |id: &str| sc.rows.iter().find(|r| r.symbol.id == id).unwrap();
        let eth = row("BINANCE:ETHUSDT").bars.clone().unwrap();
        for r in &sc.rows {
            assert!(r.error.is_none(), "{:?}", r.error);
            // A day that's still going reads ETH's price so far; one that's over
            // (India's ends first) reads ETH's last day finished by then.
            let last = r.bars.as_ref().unwrap().last().unwrap().time;
            let end = crate::strategy::bar_end(&r.symbol, Timeframe::parse("1D").unwrap(), last, false);
            let want = eth.iter().rfind(|b| r.forming || b.time + 86_400_000 <= end).unwrap();
            assert_eq!(
                r.get(Field::Script(0)),
                want.close,
                "{}, forming: {}",
                r.symbol.id,
                r.forming
            );
            assert!(r.get(Field::Script(1)).is_finite(), "{}: 200 weeks", r.symbol.id);
        }
        assert!(sc.extra.held.is_empty());
        assert_eq!(d.app.panics, 0);
    }
}
