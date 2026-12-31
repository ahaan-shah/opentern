//! The study model shared by every indicator, whatever language it's
//! written in: declared inputs, plots, levels and fills (what TradingView's
//! Inputs and Style tabs show), and a per-bar `step`.
//!
//! The runtime ([`Instance`]) follows Pine's execution model: each closed
//! bar is stepped once into the committed state; the forming bar is
//! stepped on a clone of it, recomputed on every tick and thrown away.

use crate::color::Rgba;
use opentern_core::calendar::Market;
use opentern_core::{Bar, Timeframe};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    Open,
    High,
    Low,
    Close,
    Hl2,
    Hlc3,
    Ohlc4,
    Hlcc4,
}

impl Source {
    pub const ALL: [Source; 8] = [
        Source::Open,
        Source::High,
        Source::Low,
        Source::Close,
        Source::Hl2,
        Source::Hlc3,
        Source::Ohlc4,
        Source::Hlcc4,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Source::Open => "open",
            Source::High => "high",
            Source::Low => "low",
            Source::Close => "close",
            Source::Hl2 => "hl2",
            Source::Hlc3 => "hlc3",
            Source::Ohlc4 => "ohlc4",
            Source::Hlcc4 => "hlcc4",
        }
    }

    pub fn by_name(s: &str) -> Source {
        Source::ALL.into_iter().find(|x| x.name() == s).unwrap_or(Source::Close)
    }

    pub fn of(self, b: &Bar) -> f64 {
        match self {
            Source::Open => b.open,
            Source::High => b.high,
            Source::Low => b.low,
            Source::Close => b.close,
            Source::Hl2 => (b.high + b.low) / 2.0,
            Source::Hlc3 => (b.high + b.low + b.close) / 3.0,
            Source::Ohlc4 => (b.open + b.high + b.low + b.close) / 4.0,
            Source::Hlcc4 => (b.high + b.low + b.close + b.close) / 4.0,
        }
    }
}

/// A study's `Source` input set to another indicator's plot on the same
/// chart ("indicator on indicator", as on TradingView): `study:<uid>:<plot>`.
pub fn link_key(uid: u64, plot: usize) -> String {
    format!("study:{uid}:{plot}")
}

/// The study uid and plot index a [`link_key`] names.
pub fn parse_link(text: &str) -> Option<(u64, usize)> {
    let (uid, plot) = text.strip_prefix("study:")?.split_once(':')?;
    Some((uid.parse().ok()?, plot.parse().ok()?))
}

/// The other indicators' plots a study reads, by the id of the `Source`
/// input set to each: one value per bar of the chart (`NaN` = none).
pub type Links = Vec<(String, std::sync::Arc<Vec<f64>>)>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    Text(String),
}

#[derive(Clone, Debug)]
pub enum InputKind {
    Int {
        min: i64,
        max: i64,
        /// What one arrow-key press adds (Pine's `step`; 1 when unset).
        step: i64,
    },
    Float {
        min: f64,
        max: f64,
        step: f64,
    },
    Bool,
    Source,
    Choice(&'static [&'static str]),
    /// Numeric choices with older, rounded keys that still identify one option.
    NumericChoice {
        options: &'static [&'static str],
        legacy: &'static [(&'static str, &'static str)],
    },
    /// Free text (script inputs).
    Text,
    TextArea,
    Timeframe {
        options: Option<&'static [&'static str]>,
        version: u8,
    },
    Session {
        options: Option<&'static [&'static str]>,
    },
    /// A timestamp in milliseconds, stored as text for existing layouts.
    Time,
    Price {
        min: f64,
        max: f64,
        step: f64,
    },
    /// A colour, stored as "#RRGGBBAA" text.
    Color,
    /// A symbol ("NASDAQ:GOOG"), picked with the symbol search.
    Symbol,
}

/// `x` kept within an input's limits. A script writes them, and can have
/// them the wrong way round (`minval = 10, maxval = 1`), where `clamp`
/// would panic: the lower limit wins.
pub fn within<T: PartialOrd>(x: T, min: T, max: T) -> T {
    let x = if x > max { max } else { x };
    if x < min { min } else { x }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputDisplay {
    #[default]
    Legacy,
    Mask(Display),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputSurface {
    StatusLine,
    DataWindow,
    Other,
}

type InputPredicate = dyn Fn(&Inputs) -> bool + Send + Sync + std::panic::RefUnwindSafe;

/// An enablement rule supplied by a script compiler. It only reads settings values.
#[derive(Clone)]
pub struct InputCondition(std::sync::Arc<InputPredicate>);

impl InputCondition {
    pub fn new(rule: impl Fn(&Inputs) -> bool + Send + Sync + std::panic::RefUnwindSafe + 'static) -> Self {
        Self(std::sync::Arc::new(rule))
    }
}

impl std::fmt::Debug for InputCondition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InputCondition")
    }
}

#[derive(Clone, Debug, Default)]
pub struct InputPresentation {
    pub tooltip: Option<&'static str>,
    pub inline: Option<&'static str>,
    pub display: InputDisplay,
    /// With no predicate the field is enabled.
    pub active: Option<InputCondition>,
    pub confirm: bool,
}

#[derive(Clone, Debug)]
pub struct InputSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub kind: InputKind,
    pub default: Value,
    /// A heading the input is grouped under in the Inputs tab.
    pub group: Option<&'static str>,
    pub presentation: InputPresentation,
}

impl InputSpec {
    pub fn is_active(&self, inputs: &Inputs) -> bool {
        self.presentation.active.as_ref().is_none_or(|rule| (rule.0)(inputs))
    }

    /// `v` as this input takes it: within its limits, one of its choices,
    /// of its kind; `None` when it can't be.
    pub fn accepts(&self, v: &Value) -> Option<Value> {
        match (&self.kind, v) {
            (InputKind::Int { min, max, .. }, Value::Int(x)) => Some(Value::Int(within(*x, *min, *max))),
            (InputKind::Int { min, max, .. }, Value::Float(x)) => Some(Value::Int(within(*x as i64, *min, *max))),
            (InputKind::Float { min, max, .. } | InputKind::Price { min, max, .. }, Value::Float(x)) => {
                Some(Value::Float(within(*x, *min, *max)))
            }
            (InputKind::Float { min, max, .. } | InputKind::Price { min, max, .. }, Value::Int(x)) => {
                Some(Value::Float(within(*x as f64, *min, *max)))
            }
            (InputKind::Bool, Value::Bool(_)) => Some(v.clone()),
            (InputKind::Source, Value::Text(s))
                if Source::ALL.iter().any(|x| x.name() == s) || parse_link(s).is_some() =>
            {
                Some(v.clone())
            }
            (InputKind::Choice(opts) | InputKind::NumericChoice { options: opts, .. }, Value::Text(s))
                if opts.contains(&s.as_str()) =>
            {
                Some(v.clone())
            }
            (InputKind::NumericChoice { legacy, .. }, Value::Text(s)) => legacy
                .iter()
                .find(|(old, _)| *old == s.as_str())
                .map(|(_, current)| Value::Text((*current).to_owned())),
            (InputKind::Timeframe { options, .. } | InputKind::Session { options }, Value::Text(s))
                if options.is_none_or(|opts| opts.contains(&s.as_str())) =>
            {
                Some(v.clone())
            }
            (InputKind::Text | InputKind::TextArea | InputKind::Time | InputKind::Symbol, Value::Text(_)) => {
                Some(v.clone())
            }
            (InputKind::Color, Value::Text(t)) if t.starts_with('#') => Some(v.clone()),
            _ => None,
        }
    }

    fn shows_on(&self, surface: InputSurface) -> bool {
        match (self.presentation.display, surface) {
            (InputDisplay::Legacy, _) | (_, InputSurface::Other) => {
                !matches!(self.kind, InputKind::Bool | InputKind::Color)
            }
            (InputDisplay::Mask(mask), InputSurface::StatusLine) => mask.contains(Display::STATUS_LINE),
            (InputDisplay::Mask(mask), InputSurface::DataWindow) => mask.contains(Display::DATA_WINDOW),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlotStyle {
    /// A line that bridges `na` gaps (Pine's `plot.style_line`).
    Line,
    /// A line that breaks at `na` (`plot.style_linebr`).
    LineBr,
    StepLine,
    StepLineDiamond,
    StepLineBr,
    Histogram,
    Columns,
    Area,
    AreaBr,
    Circles,
    Cross,
    /// A marker per bar (`plotshape` / `plotchar`); see [`ShapeSpec`].
    Shape,
    /// `plotcandle`: this plot holds the opens; the next three (`Hidden`)
    /// hold highs, lows and closes.
    Candle,
    /// `plotbar`: as `Candle`, drawn as OHLC bars.
    OhlcBar,
    /// A value that isn't drawn by itself (the parts of a candle plot).
    Hidden,
    /// Pine's `bgcolor`: a colour behind each bar, the value is unused.
    Background,
    /// Pine's `barcolor`: a colour for each of the chart's bars.
    BarColor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShapeKind {
    TriangleUp,
    TriangleDown,
    ArrowUp,
    ArrowDown,
    Circle,
    Cross,
    XCross,
    Diamond,
    Square,
    LabelUp,
    LabelDown,
    Flag,
    /// A character (`plotchar`), from `ShapeSpec::text`.
    Char,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Location {
    AboveBar,
    BelowBar,
    Top,
    Bottom,
    Absolute,
}

#[derive(Clone, Debug)]
pub struct ShapeSpec {
    pub kind: ShapeKind,
    pub location: Location,
    pub text: &'static str,
    /// Pixels.
    pub size: f32,
}

impl PlotStyle {
    pub const ALL: [PlotStyle; 11] = [
        PlotStyle::Line,
        PlotStyle::LineBr,
        PlotStyle::StepLine,
        PlotStyle::StepLineDiamond,
        PlotStyle::StepLineBr,
        PlotStyle::Histogram,
        PlotStyle::Columns,
        PlotStyle::Area,
        PlotStyle::AreaBr,
        PlotStyle::Circles,
        PlotStyle::Cross,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PlotStyle::Line => "Line",
            PlotStyle::LineBr => "Line with breaks",
            PlotStyle::StepLine => "Step line",
            PlotStyle::StepLineDiamond => "Step line with diamonds",
            PlotStyle::StepLineBr => "Step line with breaks",
            PlotStyle::Histogram => "Histogram",
            PlotStyle::Columns => "Columns",
            PlotStyle::Area => "Area",
            PlotStyle::AreaBr => "Area with breaks",
            PlotStyle::Circles => "Circles",
            PlotStyle::Cross => "Cross",
            PlotStyle::Shape => "Shapes",
            PlotStyle::Candle => "Candles",
            PlotStyle::OhlcBar => "Bars",
            PlotStyle::Hidden => "Hidden",
            PlotStyle::Background => "Background",
            PlotStyle::BarColor => "Bar color",
        }
    }

    /// Only a colour per bar, no value to show: no line, status line,
    /// Data window, price label or alert.
    pub fn colors_only(self) -> bool {
        matches!(self, PlotStyle::Background | PlotStyle::BarColor)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineStyle {
    Solid,
    Dashed,
    Dotted,
}

/// How far a plot is shifted, in bars (Ichimoku's spans, the Alligator).
#[derive(Clone, Copy, Debug)]
pub enum Offset {
    Fixed(i64),
    /// `sign * input + add`.
    Input {
        id: &'static str,
        sign: i64,
        add: i64,
    },
}

impl Offset {
    pub fn value(self, inputs: &Inputs) -> i64 {
        match self {
            Self::Fixed(n) => n,
            Self::Input { id, sign, add } => sign.saturating_mul(inputs.int(id)).saturating_add(add),
        }
    }
}

/// Destinations controlled by Pine's display argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Display(u8);

impl Display {
    pub const NONE: Self = Self(0);
    pub const PANE: Self = Self(1);
    pub const STATUS_LINE: Self = Self(2);
    pub const DATA_WINDOW: Self = Self(4);
    pub const PRICE_SCALE: Self = Self(8);
    pub const ALL: Self = Self(15);

    pub fn contains(self, target: Self) -> bool {
        self.0 & target.0 == target.0
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "display.none" => Self::NONE,
            "display.pane" => Self::PANE,
            "display.status_line" => Self::STATUS_LINE,
            "display.data_window" => Self::DATA_WINDOW,
            "display.price_scale" => Self::PRICE_SCALE,
            "display.all" => Self::ALL,
            _ => return None,
        })
    }

    pub fn union(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }

    pub fn without(self, rhs: Self) -> Self {
        Self(self.0 & !rhs.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ArrowSize {
    pub min: f32,
    pub max: f32,
    pub up: bool,
}

type ResolvePlot = dyn Fn(&Inputs, &mut PlotSpec) + Send + Sync + std::panic::RefUnwindSafe;

#[derive(Clone)]
pub struct PlotInput(std::sync::Arc<ResolvePlot>);

impl PlotInput {
    pub fn new(resolve: impl Fn(&Inputs, &mut PlotSpec) + Send + Sync + std::panic::RefUnwindSafe + 'static) -> Self {
        Self(std::sync::Arc::new(resolve))
    }
}

impl std::fmt::Debug for PlotInput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("PlotInput")
    }
}

#[derive(Clone, Debug)]
pub struct PlotOptions {
    pub display: Display,
    pub trackprice: bool,
    pub join: bool,
    pub editable: bool,
    pub show_last: Option<Offset>,
    pub format: Option<Format>,
    pub precision: Option<u8>,
    pub force_overlay: bool,
    pub linestyle: LineStyle,
    pub arrow: Option<ArrowSize>,
    pub character: Option<std::sync::Arc<str>>,
    pub auxiliary_colors: bool,
    pub inputs: Vec<PlotInput>,
}

#[derive(Clone, Debug)]
pub struct PlotSpec {
    pub title: &'static str,
    pub style: PlotStyle,
    /// The plot's colours: the first is the main one; studies pick one per
    /// bar by index (MACD's four histogram colours, for example).
    pub colors: Vec<(&'static str, Rgba)>,
    pub width: u8,
    pub offset: Offset,
    pub visible: bool,
    /// Columns and histograms grow from here.
    pub base: f64,
    /// For `PlotStyle::Shape`.
    pub shape: Option<ShapeSpec>,
    pub options: Option<PlotOptions>,
}

impl PlotSpec {
    pub fn resolved(&self, inputs: &Inputs) -> Option<Self> {
        let options = self.options.as_ref()?;
        if options.inputs.is_empty() {
            return None;
        }
        let mut spec = self.clone();
        for resolve in &options.inputs {
            resolve.0(inputs, &mut spec);
        }
        Some(spec)
    }

    /// Where the plot shows by default: Pine's `display`, or everywhere
    /// for a built-in plot unless it starts hidden.
    pub fn display(&self) -> Display {
        match &self.options {
            Some(options) => options.display,
            None if self.visible => Display::ALL,
            None => Display::NONE,
        }
    }

    pub fn editable(&self) -> bool {
        self.options.as_ref().is_none_or(|options| options.editable)
    }

    pub fn pane(&self, study_pane: u64) -> u64 {
        if self.options.as_ref().is_some_and(|options| options.force_overlay) {
            0
        } else {
            study_pane
        }
    }

    pub fn shows_source(&self, index: usize, len: usize, inputs: &Inputs) -> bool {
        let start = self
            .options
            .as_ref()
            .and_then(|options| options.show_last)
            .map_or(0, |count| len.saturating_sub(count.value(inputs).max(0) as usize));
        (start..len).contains(&index)
    }

    pub fn format(&self, study: Format) -> Format {
        let Some(options) = &self.options else { return study };
        // The plot's own format wins; without one it takes the script's,
        // and its own precision either way.
        let precision = options.precision;
        match options.format.unwrap_or(study) {
            Format::Volume => Format::Volume,
            Format::Percent(d) => Format::Percent(precision.unwrap_or(d)),
            Format::Fixed(d) => Format::Fixed(precision.unwrap_or(d)),
            Format::Price => precision.map_or(Format::Price, Format::Fixed),
        }
    }
}

#[derive(Clone, Debug)]
pub struct HLineSpec {
    pub title: &'static str,
    pub value: f64,
    pub color: Rgba,
    pub style: LineStyle,
    pub width: u8,
    pub visible: bool,
    /// Pine's `editable`: false keeps the script's look and leaves it out
    /// of the Style tab.
    pub editable: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum FillBetween {
    Plots(usize, usize),
    HLines(usize, usize),
}

type ResolveFillVisibility = dyn Fn(&Inputs) -> bool + Send + Sync + std::panic::RefUnwindSafe;

#[derive(Clone)]
pub struct FillVisibility(std::sync::Arc<ResolveFillVisibility>);

impl FillVisibility {
    pub fn new(resolve: impl Fn(&Inputs) -> bool + Send + Sync + std::panic::RefUnwindSafe + 'static) -> Self {
        Self(std::sync::Arc::new(resolve))
    }
}

impl std::fmt::Debug for FillVisibility {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("FillVisibility")
    }
}

#[derive(Clone, Debug)]
pub struct FillSpec {
    pub title: &'static str,
    pub between: FillBetween,
    pub colors: Vec<(&'static str, Rgba)>,
    pub visible: bool,
    pub visibility: Option<FillVisibility>,
    /// Pine's gradient fill: the hidden plots holding its top and bottom
    /// values, their colours the top and bottom colours each bar.
    pub gradient: Option<[usize; 2]>,
    /// Pine's `fillgaps`: bridge bars where a plot is `na`.
    pub fill_gaps: bool,
    /// Pine's `show_last`: only the last this many bars.
    pub show_last: Option<usize>,
    /// Pine's `editable`: false keeps it out of the Style tab.
    pub editable: bool,
}

impl FillSpec {
    pub fn visible_with(&self, inputs: &Inputs) -> bool {
        self.visibility
            .as_ref()
            .map_or(self.visible, |resolve| resolve.0(inputs))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    MovingAverages,
    Bands,
    Trend,
    Oscillators,
    Volatility,
    Volume,
}

impl Category {
    pub const ALL: [Category; 6] = [
        Category::MovingAverages,
        Category::Bands,
        Category::Trend,
        Category::Oscillators,
        Category::Volatility,
        Category::Volume,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Category::MovingAverages => "Moving averages",
            Category::Bands => "Bands and channels",
            Category::Trend => "Trend",
            Category::Oscillators => "Oscillators",
            Category::Volatility => "Volatility",
            Category::Volume => "Volume",
        }
    }
}

/// Where a study draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// On the price chart, on its price scale.
    Overlay,
    /// In its own pane below.
    Pane,
    /// On the price chart, with its own scale squeezed into the bottom
    /// fifth (TradingView's volume).
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// The symbol's price precision.
    Price,
    /// A fixed number of decimals.
    Fixed(u8),
    /// Values already expressed in percentage points.
    Percent(u8),
    /// 1.2K, 3.4M, as for volume.
    Volume,
}

pub struct Meta {
    pub id: &'static str,
    pub name: &'static str,
    pub short: &'static str,
    pub category: Category,
    pub placement: Placement,
    pub format: Format,
    pub inputs: Vec<InputSpec>,
    pub plots: Vec<PlotSpec>,
    pub hlines: Vec<HLineSpec>,
    pub fills: Vec<FillSpec>,
    pub build: fn(&Inputs) -> Box<dyn Study>,
}

impl Meta {
    pub fn default_inputs(&self) -> Inputs {
        Inputs {
            values: self
                .inputs
                .iter()
                .map(|i| (i.id.to_string(), i.default.clone()))
                .collect(),
        }
    }

    pub fn input(&self, id: &str) -> Option<&InputSpec> {
        self.inputs.iter().find(|i| i.id == id)
    }

    /// The bar shift of plot `i` for these inputs.
    pub fn offset(&self, i: usize, inputs: &Inputs) -> i64 {
        let plot = &self.plots[i];
        plot.resolved(inputs).as_ref().unwrap_or(plot).offset.value(inputs)
    }
}

/// Input values by id. Unknown or missing ids fall back to sensible values,
/// so an old saved template never breaks a study.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Inputs {
    pub values: BTreeMap<String, Value>,
}

impl Inputs {
    pub fn int(&self, id: &str) -> i64 {
        match self.values.get(id) {
            Some(Value::Int(v)) => *v,
            Some(Value::Float(v)) => *v as i64,
            _ => 0,
        }
    }

    pub fn len(&self, id: &str) -> usize {
        self.int(id).max(1) as usize
    }

    pub fn float(&self, id: &str) -> f64 {
        match self.values.get(id) {
            Some(Value::Float(v)) => *v,
            Some(Value::Int(v)) => *v as f64,
            _ => 0.0,
        }
    }

    pub fn bool(&self, id: &str) -> bool {
        matches!(self.values.get(id), Some(Value::Bool(true)))
    }

    pub fn text(&self, id: &str) -> &str {
        match self.values.get(id) {
            Some(Value::Text(s)) => s,
            _ => "",
        }
    }

    pub fn src(&self, id: &str) -> Source {
        Source::by_name(self.text(id))
    }

    pub fn set(&mut self, id: &str, v: Value) {
        self.values.insert(id.to_string(), v);
    }

    /// Keeps only ids the study declares, filling in defaults for missing
    /// ones and coercing values to the declared kind.
    pub fn normalized(&self, meta: &Meta) -> Inputs {
        let mut out = meta.default_inputs();
        for spec in &meta.inputs {
            // Pivot Points Standard had one colour for every level until
            // Dec 2026: a saved one still colours them all.
            let one =
                || (meta.id == "pivots_std" && matches!(spec.kind, InputKind::Color)).then(|| self.values.get("color"));
            let Some(v) = self.values.get(spec.id).or_else(|| one().flatten()) else {
                continue;
            };
            if let Some(v) = spec.accepts(v) {
                out.values.insert(spec.id.to_string(), v);
            }
        }
        out
    }

    /// The input values for a display surface, with a formatter for special text values.
    pub fn summary_with(
        &self,
        meta: &Meta,
        surface: InputSurface,
        show: impl Fn(&InputSpec, &str) -> Option<String>,
    ) -> String {
        meta.inputs
            .iter()
            .filter(|spec| spec.shows_on(surface))
            .filter_map(|spec| match self.values.get(spec.id)? {
                Value::Int(v) => Some(v.to_string()),
                Value::Float(v) => Some(trim_float(*v)),
                Value::Text(s) => Some(show(spec, s).unwrap_or_else(|| s.clone())),
                Value::Bool(v) => Some(v.to_string()),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The input values in the legend: "RSI 14 close".
    pub fn summary(&self, meta: &Meta) -> String {
        self.summary_with(meta, InputSurface::Other, |_, _| None)
    }
}

fn trim_float(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A symbol's daily bars (each at 00:00 UTC of its trading day), lent to a
/// study on a chart of any interval.
#[derive(Clone)]
pub struct Daily {
    pub bars: std::sync::Arc<Vec<Bar>>,
    /// The trading day a chart's bar at this time belongs to, at 00:00 UTC.
    pub day: std::sync::Arc<dyn Fn(i64) -> i64 + Send + Sync + std::panic::RefUnwindSafe>,
}

/// What the chart made of the symbol's bars (Pine's `chart.is_*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartKind {
    /// The bars as they traded, however they're drawn.
    #[default]
    Standard,
    HeikinAshi,
    Renko,
    LineBreak,
    Kagi,
    PointFigure,
}

/// What the chart knows of its symbol beyond the bars.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct About {
    /// The price step and its decimals.
    pub tick: Option<(f64, usize)>,
    /// While the market is closed: when it opens next, and that trading day
    /// at 00:00 UTC. Only for studies that ask ([`Study::reads_next`]).
    pub next: Option<(i64, i64)>,
    pub kind: ChartKind,
    /// The bars are adjusted for dividends (ADJ; for which ones, as a
    /// fingerprint of the list), have extended hours (EXT), or are a
    /// replay's: the symbol's own longer bars, fetched apart, have to be
    /// made the same way (`request.security`).
    pub adjusted: Option<u64>,
    pub extended: bool,
    pub replay: bool,
    /// The dates a strategy trades in (ms, the end left out); the bars
    /// before them are there to warm up on. `None`: every bar.
    pub trade: Option<(i64, i64)>,
    /// A replay's moment (ms): nothing from after it may be read, from other
    /// symbols and intervals either.
    pub now: Option<i64>,
}

/// What a study sees on each bar.
pub struct Ctx<'a> {
    pub bar: &'a Bar,
    pub index: usize,
    /// The first bar of a new trading day (for session-anchored studies).
    pub new_session: bool,
    pub tf: Timeframe,
    /// The last bar, still forming (stepped on a throwaway clone).
    pub forming: bool,
    /// Bars in the series (for `last_bar_index`).
    pub count: usize,
    /// The last bar's time.
    pub last_time: i64,
    /// Bars there were when the study started, the forming one included:
    /// from that one on they're realtime.
    pub loaded: usize,
    /// Other indicators' plots this study's `Source` inputs read.
    pub links: &'a [(String, std::sync::Arc<Vec<f64>>)],
    /// The bar as it traded, when the chart shows it changed (Heikin
    /// Ashi): a strategy with `fill_orders_on_standard_ohlc` fills on it.
    pub real: Option<&'a Bar>,
    /// The symbol's daily bars, for studies that ask ([`Study::wants_daily`]).
    /// `None`: whoever runs the study has none to lend; no bars in it: they're
    /// on their way.
    pub daily: Option<&'a Daily>,
    pub about: About,
    /// The bars start where the symbol's history does (the source has
    /// nothing older). If not, a longer interval built from them has a
    /// first period that may lack its start: a script leaves it out.
    pub whole_history: bool,
    /// The first and last bar in view on the chart, by time, for scripts
    /// that only look at those. `None`: all of them.
    pub visible: Option<(i64, i64)>,
}

/// Bar `i` of the real bars, when they line up with the chart's `n`.
fn real_at(real: &Option<std::sync::Arc<Vec<Bar>>>, i: usize, n: usize) -> Option<&Bar> {
    real.as_ref().filter(|r| r.len() == n).and_then(|r| r.get(i))
}

impl Ctx<'_> {
    /// The study's source on this bar: the bar field `s`, or, when its
    /// "source" input is another indicator's plot, that plot's value. (A
    /// built-in has one `Source` input, "source"; fixed fields such as
    /// `Source::Hl2.of(bar)` don't go through here.)
    pub fn src(&self, s: Source) -> f64 {
        match self.link("source", 0) {
            Some(v) => v,
            None => s.of(self.bar),
        }
    }

    /// Linked input `id`'s value `back` bars ago: `None` when the input isn't
    /// linked, `Some(NaN)` when the plot has nothing there.
    pub fn link(&self, id: &str, back: usize) -> Option<f64> {
        let (_, series) = self.links.iter().find(|(k, _)| k == id)?;
        Some(
            self.index
                .checked_sub(back)
                .and_then(|i| series.get(i))
                .copied()
                .unwrap_or(f64::NAN),
        )
    }
}

/// What a study writes for one bar: a value per plot (`NaN` = nothing) and
/// a colour index per plot and per fill.
pub struct Out {
    pub values: Vec<f64>,
    pub colors: Vec<u8>,
    pub fills: Vec<u8>,
    /// A colour computed by a script (0xRRGGBBAA; 0 = use the palette).
    pub raw: Vec<u32>,
    /// Text or wick colour, followed by candle border colour.
    pub auxiliary: Vec<[u32; 2]>,
    pub fill_raw: Vec<u32>,
    /// Background colour for this bar (`bgcolor`), 0 for none.
    pub bg: u32,
    /// Candle colour for this bar (`barcolor`), 0 for none.
    pub bar: u32,
    /// Background (or with `true`, bar) colours for earlier bars: how many
    /// bars back, and the colour.
    pub past: Vec<(bool, usize, u32)>,
}

impl Out {
    fn new(plots: usize, fills: usize) -> Out {
        Out {
            values: vec![f64::NAN; plots],
            colors: vec![0; plots],
            fills: vec![0; fills],
            raw: vec![0; plots],
            auxiliary: vec![[0; 2]; plots],
            fill_raw: vec![0; fills],
            bg: 0,
            bar: 0,
            past: Vec::new(),
        }
    }

    fn reset(&mut self) {
        self.values.fill(f64::NAN);
        self.colors.fill(0);
        self.fills.fill(0);
        self.raw.fill(0);
        self.auxiliary.fill([0; 2]);
        self.fill_raw.fill(0);
        self.bg = 0;
        self.bar = 0;
        self.past.clear();
    }
}

pub trait Study: StudyClone + Send {
    fn step(&mut self, c: &Ctx, o: &mut Out);

    /// For studies with more to say than plots (a strategy's trades).
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }

    /// Labels, lines, boxes and tables, as they stand after the last bar.
    fn drawings(&self) -> Option<crate::drawings::Drawings> {
        None
    }

    /// Takes over what survives from the last run of the bar about to be
    /// stepped (Pine's `varip`): the forming bar's study before this tick.
    fn carry(&mut self, _last: &dyn std::any::Any) {}

    /// Invoked by the instance before stepping the updated or just-confirmed bar.
    #[doc(hidden)]
    fn carry_bar(&mut self, last: &dyn std::any::Any, _bar: &Bar) {
        self.carry(last);
    }

    /// How many days before the chart's first bar it needs the symbol's
    /// daily bars from ([`Ctx::daily`]); `None` when it doesn't read them.
    fn wants_daily(&self) -> Option<usize> {
        None
    }

    /// Whether it draws something for the next session once the market has
    /// closed ([`About::next`]).
    fn reads_next(&self) -> bool {
        false
    }

    /// The price (and colour, when an input sets it) of each of the
    /// study's levels, for studies whose inputs move them. Empty = as in
    /// its [`Meta`].
    fn levels(&self) -> Vec<(f64, Option<u32>)> {
        Vec::new()
    }
}

pub trait StudyClone {
    fn clone_box(&self) -> Box<dyn Study>;
}

impl<T: Study + Clone + 'static> StudyClone for T {
    fn clone_box(&self) -> Box<dyn Study> {
        Box::new(self.clone())
    }
}

/// A study's results, one entry per bar.
#[derive(Clone, Debug, Default)]
pub struct Output {
    pub plots: Vec<Vec<f64>>,
    pub colors: Vec<Vec<u8>>,
    pub fills: Vec<Vec<u8>>,
    pub raw: Vec<Vec<u32>>,
    /// Empty channels belong to plots that have no auxiliary colours.
    pub auxiliary: Vec<Option<Vec<[u32; 2]>>>,
    pub fill_raw: Vec<Vec<u32>>,
    pub bg: Vec<u32>,
    pub bar: Vec<u32>,
}

impl Output {
    pub fn resize(&mut self, n: usize) {
        for r in &mut self.raw {
            r.resize(n, 0);
        }
        for r in self.auxiliary.iter_mut().flatten() {
            r.resize(n, [0; 2]);
        }
        for r in &mut self.fill_raw {
            r.resize(n, 0);
        }
        self.bg.resize(n, 0);
        self.bar.resize(n, 0);
        for p in &mut self.plots {
            p.resize(n, f64::NAN);
        }
        for c in &mut self.colors {
            c.resize(n, 0);
        }
        for f in &mut self.fills {
            f.resize(n, 0);
        }
    }

    /// Makes room for `k` bars in front (older history arrived).
    pub fn prepend(&mut self, k: usize) {
        fn front<T: Clone>(v: &mut Vec<T>, k: usize, x: T) {
            v.splice(0..0, std::iter::repeat_n(x, k));
        }
        for r in &mut self.raw {
            front(r, k, 0);
        }
        for r in &mut self.fill_raw {
            front(r, k, 0);
        }
        for r in self.auxiliary.iter_mut().flatten() {
            front(r, k, [0; 2]);
        }
        front(&mut self.bg, k, 0);
        front(&mut self.bar, k, 0);
        for p in &mut self.plots {
            front(p, k, f64::NAN);
        }
        for c in &mut self.colors {
            front(c, k, 0);
        }
        for f in &mut self.fills {
            front(f, k, 0);
        }
    }

    /// Colours of bars before `i`.
    pub fn write_past(&mut self, i: usize, past: &[(bool, usize, u32)]) {
        for (bar, back, c) in past {
            let v = if *bar { &mut self.bar } else { &mut self.bg };
            if let Some(slot) = i.checked_sub(*back).and_then(|k| v.get_mut(k)) {
                *slot = *c;
            }
        }
    }

    fn write(&mut self, i: usize, o: &Out) {
        // Pine has no infinities: a division by zero is na.
        for (p, v) in self.plots.iter_mut().zip(&o.values) {
            p[i] = if v.is_infinite() { f64::NAN } else { *v };
        }
        for (p, v) in self.colors.iter_mut().zip(&o.colors) {
            p[i] = *v;
        }
        for (p, v) in self.fills.iter_mut().zip(&o.fills) {
            p[i] = *v;
        }
        for (p, v) in self.raw.iter_mut().zip(&o.raw) {
            p[i] = *v;
        }
        for (p, v) in self.auxiliary.iter_mut().zip(&o.auxiliary) {
            if let Some(slot) = p.as_mut().and_then(|p| p.get_mut(i)) {
                *slot = *v;
            }
        }
        for (p, v) in self.fill_raw.iter_mut().zip(&o.fill_raw) {
            p[i] = *v;
        }
        self.bg[i] = o.bg;
        self.bar[i] = o.bar;
        self.write_past(i, &o.past);
    }
}

/// Builds a study for given inputs: for studies that aren't built-ins (a
/// compiled Pine script carries its program in the closure).
pub type Factory = std::sync::Arc<dyn Fn(&Inputs) -> Box<dyn Study> + Send + Sync>;

/// A study that computes nothing itself (its outputs are filled from
/// outside, e.g. by a Python process).
#[derive(Clone)]
pub struct NullStudy;

impl Study for NullStudy {
    fn step(&mut self, _: &Ctx, _: &mut Out) {}
}

/// A study running on a series.
pub struct Instance {
    pub meta: &'static Meta,
    resolved_plots: Vec<Option<PlotSpec>>,
    fill_visibility: Vec<bool>,
    pub inputs: Inputs,
    pub out: Output,
    /// What the study has drawn (after the latest bar), if anything.
    pub drawings: Option<std::sync::Arc<crate::drawings::Drawings>>,
    factory: Option<Factory>,
    /// Outputs come from outside; `update` only keeps their length.
    external: bool,
    committed: Box<dyn Study>,
    /// The state after the forming bar (thrown away on the next update).
    forming: Option<Box<dyn Study>>,
    /// The newest bar's confirmed result, kept separate in case its data is revised.
    last_closed: Option<(Bar, Box<dyn Study>)>,
    /// Bars stepped into `committed`.
    /// How many bars there were on the last update.
    seen: usize,
    /// How many there were when it started.
    loaded: usize,
    done: usize,
    scratch: Out,
    /// Other indicators' plots its `Source` inputs read (set by the chart
    /// before each run).
    links: Links,
    /// See [`Instance::set_real`].
    real: Option<std::sync::Arc<Vec<Bar>>>,
    /// See [`Ctx::daily`].
    daily: Option<Daily>,
    about: About,
    /// See [`Ctx::whole_history`].
    whole_history: bool,
    /// See [`Ctx::visible`].
    visible: Option<(i64, i64)>,
    /// The study it replaced, whose state (a strategy's trades) shows until
    /// this one has run (`show_meanwhile`).
    meanwhile: Option<Box<dyn Study>>,
}

impl Instance {
    pub fn new(meta: &'static Meta, inputs: &Inputs) -> Instance {
        Instance::make(meta, inputs, None, false)
    }

    /// A study built by `factory` instead of `meta.build`.
    pub fn with_factory(meta: &'static Meta, inputs: &Inputs, factory: Factory) -> Instance {
        Instance::make(meta, inputs, Some(factory), false)
    }

    /// A study whose outputs are written from outside with [`Instance::set_output`].
    pub fn external(meta: &'static Meta, inputs: &Inputs) -> Instance {
        Instance::make(meta, inputs, None, true)
    }

    fn make(meta: &'static Meta, inputs: &Inputs, factory: Option<Factory>, external: bool) -> Instance {
        let inputs = inputs.normalized(meta);
        let committed = match (&factory, external) {
            (_, true) => Box::new(NullStudy) as Box<dyn Study>,
            (Some(f), _) => f(&inputs),
            (None, _) => (meta.build)(&inputs),
        };
        Instance {
            factory,
            external,
            committed,
            forming: None,
            last_closed: None,
            out: Output {
                plots: vec![Vec::new(); meta.plots.len()],
                colors: vec![Vec::new(); meta.plots.len()],
                fills: vec![Vec::new(); meta.fills.len()],
                raw: vec![Vec::new(); meta.plots.len()],
                auxiliary: meta
                    .plots
                    .iter()
                    .map(|p| p.options.as_ref().is_some_and(|o| o.auxiliary_colors).then(Vec::new))
                    .collect(),
                fill_raw: vec![Vec::new(); meta.fills.len()],
                bg: Vec::new(),
                bar: Vec::new(),
            },
            done: 0,
            seen: 0,
            loaded: 0,
            drawings: None,
            scratch: Out::new(meta.plots.len(), meta.fills.len()),
            meta,
            resolved_plots: meta.plots.iter().map(|p| p.resolved(&inputs)).collect(),
            fill_visibility: meta.fills.iter().map(|f| f.visible_with(&inputs)).collect(),
            inputs,
            links: Vec::new(),
            real: None,
            daily: None,
            about: About::default(),
            whole_history: false,
            visible: None,
            meanwhile: None,
        }
    }

    pub fn plot_spec(&self, index: usize) -> &PlotSpec {
        self.resolved_plots[index].as_ref().unwrap_or(&self.meta.plots[index])
    }

    pub fn fill_visible(&self, index: usize) -> bool {
        self.fill_visibility[index]
    }

    pub fn plot_offset(&self, index: usize) -> i64 {
        self.plot_spec(index).offset.value(&self.inputs)
    }

    /// The `Source` inputs set to another indicator's plot: (input id,
    /// study uid, plot index).
    pub fn linked_inputs(&self) -> Vec<(&'static str, u64, usize)> {
        self.meta
            .inputs
            .iter()
            .filter(|i| matches!(i.kind, InputKind::Source))
            .filter_map(|i| {
                let (uid, plot) = parse_link(self.inputs.text(i.id))?;
                Some((i.id, uid, plot))
            })
            .collect()
    }

    /// The plots its linked inputs read, before a run.
    /// The bars as they traded, one per chart bar, while the chart shows
    /// them changed (Heikin Ashi); `None` otherwise. Lend them only for a
    /// run (set, run, set `None`): the chart updates them on every tick.
    pub fn set_real(&mut self, real: Option<std::sync::Arc<Vec<Bar>>>) {
        self.real = real;
    }

    /// Lends the symbol's daily bars ([`Ctx::daily`]); set before a run.
    pub fn set_daily(&mut self, daily: Option<Daily>) {
        self.daily = daily;
    }

    /// What the chart knows of its symbol ([`Ctx::about`]); set before a run.
    pub fn set_about(&mut self, about: About) {
        self.about = about;
    }

    /// See [`Study::reads_next`].
    pub fn reads_next(&self) -> bool {
        self.committed.reads_next()
    }

    /// See [`Study::wants_daily`].
    pub fn wants_daily(&self) -> Option<usize> {
        self.committed.wants_daily()
    }

    pub fn set_links(&mut self, links: Links) {
        self.links = links;
    }

    /// Whether the bars it runs on start at the symbol's first one
    /// ([`Ctx::whole_history`]); set before a run from the first bar.
    pub fn set_whole_history(&mut self, whole: bool) {
        self.whole_history = whole;
    }

    /// The bars in view ([`Ctx::visible`]); set before a run from the first
    /// bar.
    pub fn set_visible(&mut self, visible: Option<(i64, i64)>) {
        self.visible = visible;
    }

    /// Starts over on a new series (new history, changed inputs).
    /// The committed study state (for strategies' trades).
    pub fn state(&self) -> Option<&dyn std::any::Any> {
        match &self.meanwhile {
            Some(m) => m.as_any(),
            None => self.committed.as_any(),
        }
    }

    /// The state including the forming bar (a script's drawings and
    /// errors as they stand now).
    pub fn latest_state(&self) -> Option<&dyn std::any::Any> {
        self.meanwhile
            .as_ref()
            .or_else(|| self.last_closed.as_ref().map(|(_, state)| state))
            .or(self.forming.as_ref())
            .unwrap_or(&self.committed)
            .as_any()
    }

    pub fn last_is_closed(&self) -> bool {
        self.last_closed.is_some()
    }

    /// Shows what `old` showed (plots, drawings, its state) until this one
    /// has run: a script rerunning off the UI thread after new inputs or
    /// code doesn't blank meanwhile. Only when its outputs are the same.
    pub fn show_meanwhile(&mut self, old: Instance) {
        if old.out.plots.len() != self.out.plots.len() || old.out.fills.len() != self.out.fills.len() {
            return;
        }
        let n = self.out.bg.len().max(old.out.bg.len());
        self.out = old.out;
        self.out.resize(n);
        self.drawings = old.drawings;
        self.meanwhile = Some(
            old.meanwhile
                .or_else(|| old.last_closed.map(|(_, state)| state))
                .or(old.forming)
                .unwrap_or(old.committed),
        );
    }

    /// The same study (built-in, factory or external) with new inputs.
    pub fn with_inputs(&self, inputs: &Inputs) -> Instance {
        Instance::make(self.meta, inputs, self.factory.clone(), self.external)
    }

    /// See [`Study::levels`].
    pub fn levels(&self) -> Vec<(f64, Option<u32>)> {
        self.committed.levels()
    }

    pub fn is_external(&self) -> bool {
        self.external
    }

    pub fn factory(&self) -> Option<Factory> {
        self.factory.clone()
    }

    fn build(&self) -> Box<dyn Study> {
        match (&self.factory, self.external) {
            (_, true) => Box::new(NullStudy),
            (Some(f), _) => f(&self.inputs),
            (None, _) => (self.meta.build)(&self.inputs),
        }
    }

    /// Replaces the outputs (external studies). Shorter outputs are padded
    /// to `n` bars with `na`.
    pub fn set_output(&mut self, mut out: Output, n: usize) {
        out.plots.resize(self.meta.plots.len(), Vec::new());
        out.colors.resize(self.meta.plots.len(), Vec::new());
        out.fills.resize(self.meta.fills.len(), Vec::new());
        out.raw.resize(self.meta.plots.len(), Vec::new());
        out.fill_raw.resize(self.meta.fills.len(), Vec::new());
        self.out = out;
        self.out.resize(n);
    }

    pub fn recompute(&mut self, bars: &[Bar], sessions: &[bool], tf: Timeframe) {
        self.recompute_with_last(bars, sessions, tf, true);
    }

    /// Recomputes a series whose newest bar may already be confirmed.
    pub fn recompute_with_last(&mut self, bars: &[Bar], sessions: &[bool], tf: Timeframe, forming: bool) {
        self.recompute_until_with_last(bars, sessions, tf, forming, &std::sync::atomic::AtomicBool::new(false));
    }

    /// [`Instance::recompute`] that gives up when `stop` is set (checked
    /// every few bars), for a run off the UI thread whose result is no
    /// longer wanted. Returns whether it finished.
    pub fn recompute_until(
        &mut self,
        bars: &[Bar],
        sessions: &[bool],
        tf: Timeframe,
        stop: &std::sync::atomic::AtomicBool,
    ) -> bool {
        self.recompute_until_with_last(bars, sessions, tf, true, stop)
    }

    /// Cancellable recomputation with an explicit phase for the newest bar.
    pub fn recompute_until_with_last(
        &mut self,
        bars: &[Bar],
        sessions: &[bool],
        tf: Timeframe,
        forming: bool,
        stop: &std::sync::atomic::AtomicBool,
    ) -> bool {
        self.recompute_watched(bars, sessions, tf, forming, stop, &mut |_, _| true)
    }

    /// The same, showing `each` the study as every bar leaves it (a
    /// debugger); it stops once that says no.
    pub fn recompute_watched(
        &mut self,
        bars: &[Bar],
        sessions: &[bool],
        tf: Timeframe,
        forming: bool,
        stop: &std::sync::atomic::AtomicBool,
        each: &mut dyn FnMut(usize, &dyn Study) -> bool,
    ) -> bool {
        if self.external {
            self.out.resize(bars.len());
            return true;
        }
        self.committed = self.build();
        self.forming = None;
        self.last_closed = None;
        self.meanwhile = None;
        self.done = 0;
        self.seen = 0;
        self.loaded = bars.len() + usize::from(!forming && !bars.is_empty());
        for v in &mut self.out.plots {
            v.clear();
        }
        for v in &mut self.out.colors {
            v.clear();
        }
        for v in &mut self.out.fills {
            v.clear();
        }
        for v in &mut self.out.raw {
            v.clear();
        }
        for v in &mut self.out.fill_raw {
            v.clear();
        }
        self.out.bg.clear();
        self.out.bar.clear();
        self.update_until(bars, sessions, tf, forming, Some(stop), each)
    }

    /// Catches up after the forming bar changed or new bars arrived: every
    /// bar but the last is final and stepped once; the last is computed on
    /// a throwaway clone.
    pub fn update(&mut self, bars: &[Bar], sessions: &[bool], tf: Timeframe) {
        self.update_with_last(bars, sessions, tf, true);
    }

    /// Steps new bars and updates or confirms the newest one.
    pub fn update_with_last(&mut self, bars: &[Bar], sessions: &[bool], tf: Timeframe, forming: bool) {
        self.update_until(bars, sessions, tf, forming, None, &mut |_, _| true);
    }

    fn update_until(
        &mut self,
        bars: &[Bar],
        sessions: &[bool],
        tf: Timeframe,
        last_forming: bool,
        stop: Option<&std::sync::atomic::AtomicBool>,
        each: &mut dyn FnMut(usize, &dyn Study) -> bool,
    ) -> bool {
        let n = bars.len();
        self.out.resize(n);
        if n == 0 || self.external {
            return true;
        }
        if self.loaded == 0 {
            self.loaded = n + usize::from(!last_forming);
        }
        let session = |i: usize| sessions.get(i).copied().unwrap_or(false);
        while self.done < n - 1 {
            let i = self.done;
            if i.is_multiple_of(64) && stop.is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed)) {
                return false;
            }
            if i + 1 == self.seen
                && let Some((bar, state)) = self.last_closed.take()
                && bar == bars[i]
            {
                self.committed = state;
                self.done += 1;
                continue;
            }
            // The bar that was forming has closed or its final snapshot changed.
            if i + 1 == self.seen
                && let Some(last) = self.forming.as_ref().and_then(|f| f.as_any())
            {
                self.committed.carry_bar(last, &bars[i]);
            }
            self.scratch.reset();
            let c = Ctx {
                bar: &bars[i],
                index: i,
                new_session: session(i),
                tf,
                forming: false,
                count: n,
                last_time: bars[n - 1].time,
                loaded: self.loaded,
                links: &self.links,
                real: real_at(&self.real, i, n),
                daily: self.daily.as_ref(),
                about: self.about,
                whole_history: self.whole_history,
                visible: self.visible,
            };
            self.committed.step(&c, &mut self.scratch);
            self.out.write(i, &self.scratch);
            self.done += 1;
            if !each(i, &*self.committed) {
                return false;
            }
        }
        let mut last = self.committed.clone_box();
        if self.seen == n
            && let Some(previous) = self.forming.as_ref().and_then(|f| f.as_any())
        {
            last.carry_bar(previous, &bars[n - 1]);
        } else {
            self.forming = None;
        }
        self.seen = n;
        self.scratch.reset();
        let c = Ctx {
            bar: &bars[n - 1],
            index: n - 1,
            new_session: session(n - 1),
            tf,
            forming: last_forming,
            count: n,
            last_time: bars[n - 1].time,
            loaded: self.loaded,
            links: &self.links,
            real: real_at(&self.real, n - 1, n),
            daily: self.daily.as_ref(),
            about: self.about,
            whole_history: self.whole_history,
            visible: self.visible,
        };
        last.step(&c, &mut self.scratch);
        self.out.write(n - 1, &self.scratch);
        each(n - 1, &*last);
        self.drawings = last.drawings().filter(|d| !d.is_empty()).map(std::sync::Arc::new);
        if last_forming {
            self.last_closed = None;
            self.forming = Some(last);
        } else {
            self.last_closed = Some((bars[n - 1], last));
        }
        true
    }

    /// Whether a whole-history run can go off the UI thread: a script
    /// (built by a factory). Built-ins are fast enough to run in place.
    pub fn runs_elsewhere(&self) -> bool {
        self.factory.is_some() && !self.external
    }

    /// Keeps what's shown in line with the bars while a new run is on its
    /// way: `older` bars arrived in front of the ones it was run on (its
    /// plots and drawings move along), or, with `None`, the bars are
    /// different ones (nothing is shown until the run is back).
    pub fn realign(&mut self, older: Option<usize>, n: usize) {
        match older {
            Some(k) if k > 0 => {
                self.out.prepend(k);
                if let Some(d) = &self.drawings {
                    let mut d = (**d).clone();
                    d.shift_bars(k as i64);
                    self.drawings = Some(std::sync::Arc::new(d));
                }
            }
            Some(_) => {}
            None => {
                *self = self.with_inputs(&self.inputs.clone());
                self.out.resize(n);
            }
        }
    }
}

/// Marks the first bar of each day in `tz` (every bar, for daily and longer
/// intervals).
pub fn sessions(bars: &[Bar], tf: Timeframe, tz: &jiff::tz::TimeZone) -> Vec<bool> {
    sessions_from(bars, tf, tz, Market::Other)
}

/// `sessions`, with `market`'s trading days (`bartime::trading_day`): a US
/// stock's night is the next day's, and futures' and pairs' days begin the
/// evening before.
pub fn sessions_from(bars: &[Bar], tf: Timeframe, tz: &jiff::tz::TimeZone, market: Market) -> Vec<bool> {
    if !tf.is_intraday() {
        return vec![true; bars.len()];
    }
    let mut last = None;
    bars.iter()
        .map(|b| Some(opentern_core::bartime::trading_day(market, b.time, tz)))
        .map(|day| day != std::mem::replace(&mut last, day))
        .collect()
}

#[cfg(test)]
mod day_tests {
    use super::*;

    /// A US stock's night opens the next trading day: with its evening
    /// counted, the day turns over at 20:00 New York, not at midnight.
    #[test]
    fn a_night_belongs_to_the_next_day() {
        let tz = jiff::tz::TimeZone::get("America/New_York").unwrap();
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let bars: Vec<Bar> = [
            "2026-12-22T20:00:00Z",
            "2026-12-23T00:00:00Z",
            "2026-12-23T01:00:00Z",
            "2026-12-23T06:00:00Z",
            "2026-12-23T15:00:00Z",
        ]
        .iter()
        .map(|t| Bar {
            time: ms(t),
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            quote_volume: None,
            volume: 1.0,
        })
        .collect();
        let tf = Timeframe::parse("1h").unwrap();
        assert_eq!(
            sessions_from(&bars, tf, &tz, Market::Us),
            [true, false, true, false, false],
            "20:00 New York is 01:00 UTC"
        );
        assert_eq!(sessions(&bars, tf, &tz), [true, false, false, true, false]);
        // A future's from its 18:00 reopen (23:00 UTC), a pair's from 17:00
        // whatever its own zone.
        let es = Market::of(&opentern_core::Symbol::bare("CME_MINI:ES1!"));
        let hours: Vec<Bar> = [21, 22, 23, 24, 29]
            .map(|h| Bar {
                time: ms("2026-12-22T00:00:00Z") + h * 3_600_000,
                ..bars[0]
            })
            .to_vec();
        assert_eq!(sessions_from(&hours, tf, &tz, es), [true, true, false, false, false]);
        let utc = jiff::tz::TimeZone::UTC;
        assert_eq!(
            sessions_from(&hours, tf, &utc, Market::Forex),
            [true, true, false, false, false]
        );
    }
}
