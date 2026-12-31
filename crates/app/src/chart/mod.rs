//! A chart: one symbol and interval, its bars, the studies on it, its
//! panes and how it's scrolled and zoomed. Drawing and input live in
//! `paint.rs` and `ui.rs`; this file owns the data and its life cycle.

pub mod agent;
pub mod clip;
pub mod draw;
pub mod drawing_ui;
pub mod footprint;
pub mod goto;
pub mod groups;
pub(crate) mod input_markers;
pub mod jobs;
use crate::i18n::{msg, nt};
pub(crate) mod geom;
pub(crate) mod paint;
pub mod profile;
pub mod range;
pub mod replay;
mod replay_parts;
mod replay_sync;
pub mod scale;
mod scripted;
pub mod style;
pub mod transform;
pub mod ui;

use jiff::tz::TimeZone;
use opentern_core::{Bar, Symbol, Timeframe};
use opentern_data::{Event, Status};
use opentern_series::study::{Inputs, Instance, Meta, Placement};
use serde::{Deserialize, Serialize};
pub use style::{ChartStyle, StudyLook};

/// How long prices may go without moving, while the market is open, before
/// the chart (`Chart::stale_for`) and the watchlist say so.
pub const STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(5 * 60);
/// How far past the newest bar the chart scrolls: about two years of empty
/// canvas, to draw on (its dates on the time axis).
pub const FUTURE_DAYS: i64 = 730;

/// 00:00 UTC of a date, where daily bars are stamped.
pub fn utc_midnight(d: jiff::civil::Date) -> i64 {
    d.to_zoned(TimeZone::UTC)
        .map(|z| z.timestamp().as_millisecond())
        .unwrap_or(0)
}

/// The symbol's market is open now and was `STALE_AFTER` ago, so the
/// night's quiet doesn't count in the minute before the open's first trade.
pub fn steadily_open(symbol: &Symbol, now_ms: i64) -> bool {
    use opentern_core::calendar;
    let market = calendar::Market::of(symbol);
    let since = now_ms - STALE_AFTER.as_millis() as i64;
    // A rate published once a day is never "stale" between publications.
    if opentern_core::daily_only(&symbol.id) {
        return false;
    }
    market == calendar::Market::Crypto
        || (calendar::state(market, now_ms) == calendar::State::Open
            && calendar::state(market, since) == calendar::State::Open)
}

/// The FOMC's target range (from, to) on the last day before `end` (ms),
/// once the Fed funds rate has loaded this run.
pub fn fed_target(end: i64) -> Option<(f64, f64)> {
    let days = opentern_data::nyfed::targets();
    let i = days.partition_point(|d| d.time < end);
    days[..i].last()?.target
}

/// Pre-market amber, after-hours blue, overnight purple (as TradingView's).
/// A chart's own is `ChartStyle::session_color`.
pub fn extended_color(t: &crate::theme::Theme, e: opentern_core::calendar::Extended) -> egui::Color32 {
    use opentern_core::calendar::Extended;
    match e {
        Extended::Pre => t.warn,
        Extended::Post => egui::Color32::from_rgb(0x4C, 0x8D, 0xF6),
        Extended::Night => egui::Color32::from_rgb(0x9D, 0x74, 0xF0),
    }
}

/// Their sun, moon, and moon with stars.
pub fn extended_icon(e: opentern_core::calendar::Extended) -> &'static str {
    use opentern_core::calendar::Extended;
    match e {
        Extended::Pre => egui_phosphor::regular::SUN,
        Extended::Post => egui_phosphor::regular::MOON,
        Extended::Night => egui_phosphor::regular::MOON_STARS,
    }
}

/// Whether the bars leave out a price of these extended hours: daily and
/// longer ones have only the regular session, and overnight the newest may
/// have ended a while ago (the source has no bars of the night, or late
/// ones). `last`: the newest one's time.
pub(crate) fn leaves_out(e: &opentern_data::yahoo::Ext, last: Option<i64>, tf: Timeframe, now: i64) -> bool {
    const LATE: i64 = 5 * 60_000;
    let Some(step) = tf.millis().filter(|_| tf.is_intraday()) else {
        return true;
    };
    e.session.is_night() && last.is_none_or(|t| t + step + LATE < now)
}

/// A fresh id for a data session (charts and compared symbols), unique
/// for the life of the process, so late events from a closed one are
/// never mistaken for another's.
pub fn new_session_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(100);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// TradingView's colours for compared symbols, in order.
pub const COMPARE_COLORS: [u32; 8] = [
    0xFF9800, 0x9C27B0, 0x00BCD4, 0xE91E63, 0x4CAF50, 0x795548, 0x3F51B5, 0xFFEB3B,
];

/// Where a compared symbol goes, as in TradingView's compare dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompareMode {
    /// On the main scale, which switches to percent.
    #[default]
    Percent,
    /// Over the chart, with its own price scale beside the main one.
    Scale,
    /// In its own pane below, as candles with their own scale.
    Pane,
}

impl CompareMode {
    pub fn label(self) -> &'static str {
        match self {
            CompareMode::Percent => nt!("Same % scale"),
            CompareMode::Scale => nt!("New price scale"),
            CompareMode::Pane => nt!("New pane"),
        }
    }
}

/// Another symbol drawn on the chart: as a percent comparison (the price
/// scale switches to percent, as on TradingView's "Compare"), with its own
/// price scale, or in its own pane.
pub struct Compare {
    pub symbol: Symbol,
    pub session: u64,
    pub bars: Vec<Bar>,
    /// How many of them a replay has reached; none without one.
    pub known: Option<usize>,
    pub status: Status,
    pub color: opentern_series::Rgba,
    pub mode: CompareMode,
    /// The pane it lives in (`CompareMode::Pane`), else 0.
    pub pane: u64,
    /// Its own scale's range (`CompareMode::Scale`).
    pub scale: PaneScale,
    /// Its own scale is logarithmic / labelled in percent.
    pub log: bool,
    pub pct: bool,
    pub visible: bool,
}

impl Compare {
    /// Its bars, those a replay hasn't reached left out.
    pub fn shown(&self) -> &[Bar] {
        &self.bars[..self.known.unwrap_or(usize::MAX).min(self.bars.len())]
    }

    /// The close at or before `t` (an as-of join on time).
    pub fn close_at(&self, t: i64) -> Option<f64> {
        let bars = self.shown();
        let i = match bars.binary_search_by_key(&t, |b| b.time) {
            Ok(i) => i,
            Err(0) => return None,
            Err(i) => i - 1,
        };
        Some(bars[i].close)
    }

    /// The bar at or before `t`.
    pub fn bar_at(&self, t: i64) -> Option<&Bar> {
        let bars = self.shown();
        let i = match bars.binary_search_by_key(&t, |b| b.time) {
            Ok(i) => i,
            Err(0) => return None,
            Err(i) => i - 1,
        };
        bars.get(i)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedCompare {
    pub symbol: Symbol,
    pub color: opentern_series::Rgba,
    /// Before modes: true meant its own scale.
    #[serde(default)]
    pub overlay: bool,
    #[serde(default)]
    pub mode: Option<CompareMode>,
    #[serde(default)]
    pub pane: u64,
    #[serde(default)]
    pub log: bool,
    #[serde(default)]
    pub pct: bool,
    #[serde(default = "yes")]
    pub visible: bool,
}

pub struct StudyView {
    pub uid: u64,
    pub inst: Instance,
    pub look: StudyLook,
    pub visible: bool,
    pub pane: u64,
    /// A strategy's dates, picked in the Strategy Report (`range.rs`).
    pub range: Option<range::TestRange>,
    /// Those as times (`About::trade`), as it last ran.
    pub(crate) trade: Option<(i64, i64)>,
    /// It runs once the history they need is in.
    pub(crate) waits: bool,
}

impl StudyView {
    pub fn meta(&self) -> &'static Meta {
        self.inst.meta
    }

    /// Visible, and set to show on this kind of interval (the Visibility tab).
    pub fn shown(&self, tf: Timeframe) -> bool {
        self.visible && self.look.intervals[style::unit_index(tf.unit)]
    }

    pub fn plot_shown(&self, plot: usize, target: opentern_series::study::Display) -> bool {
        self.look.plots[plot]
            .display(self.inst.plot_spec(plot))
            .contains(target)
    }

    /// The plot whose colour a value is written in, and whether its value gets
    /// a tag on the scale: candles are four plots (open, high, low, close) in
    /// the first one's colours, with one tag, the close's.
    pub fn plot_tint(&self, plot: usize) -> (usize, bool) {
        use opentern_series::study::PlotStyle;
        let first = (plot.saturating_sub(3)..=plot)
            .rev()
            .find(|&p| matches!(self.inst.plot_spec(p).style, PlotStyle::Candle | PlotStyle::OhlcBar));
        match first {
            Some(p) if p == plot || self.inst.plot_spec(plot).style == PlotStyle::Hidden => (p, plot == p + 3),
            _ => (plot, true),
        }
    }

    pub fn plot_source(&self, plot: usize, screen: usize, len: usize) -> Option<usize> {
        let inputs = &self.inst.inputs;
        let src = (screen as i64).checked_sub(self.inst.plot_offset(plot))?;
        let src = usize::try_from(src).ok()?;
        self.inst.plot_spec(plot).shows_source(src, len, inputs).then_some(src)
    }

    /// "RSI 14 close 14": the legend title.
    pub fn title(&self, with_inputs: bool) -> String {
        if self.meta().id == "volume" && self.inst.inputs.bool("turnover") {
            return crate::i18n::tr("Turnover").to_string();
        }
        let s = self.inst.inputs.summary(self.meta());
        if with_inputs && !s.is_empty() {
            format!("{} {s}", self.meta().short)
        } else {
            self.meta().short.to_string()
        }
    }
}

/// Price-scale state of one pane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneScale {
    pub auto: bool,
    pub lo: f64,
    pub hi: f64,
    /// Kept through a change of interval, its new bars not seen yet
    /// (`settle`).
    #[serde(skip)]
    pub kept: bool,
    /// With auto off: fitted to the screen once more, as soon as what it
    /// shows is in (another symbol, log or percent turned on or off), and
    /// left there (issue #170).
    #[serde(skip)]
    pub fit: bool,
}

/// How many times taller or shorter than its range an indicator's values
/// may get with a new interval before its scale is fitted again.
const KEPT_SPAN: f64 = 8.0;

impl PaneScale {
    /// The scale set by hand, on the first bars of a new interval; `lo` and
    /// `hi` are what's on screen. The price chart keeps its range (moved,
    /// the same height, when the prices on screen are all outside it: a
    /// chart on old bars starts at the newest again). An indicator whose
    /// values are of another size now (a day's volume after a minute's)
    /// is fitted again (once: auto stays off).
    pub(crate) fn settle(&mut self, main: bool, log: bool, lo: f64, hi: f64) {
        if !self.kept || !lo.is_finite() || !hi.is_finite() {
            return;
        }
        self.kept = false;
        let away = hi < self.lo || lo > self.hi;
        if !main {
            let times = (hi - lo) / (self.hi - self.lo);
            self.fit = away || !(1.0 / KEPT_SPAN..=KEPT_SPAN).contains(&times);
        } else if away {
            if log && lo > 0.0 && self.lo > 0.0 {
                let half = (self.hi / self.lo).sqrt();
                let mid = (lo * hi).sqrt();
                (self.lo, self.hi) = (mid / half, mid * half);
            } else {
                let half = (self.hi - self.lo) / 2.0;
                let mid = (lo + hi) / 2.0;
                (self.lo, self.hi) = (mid - half, mid + half);
            }
        }
    }

    /// Fits it to the screen: at all times on auto, else this once.
    pub fn fit_once(&mut self) {
        self.kept = false;
        self.fit = !self.auto;
    }

    /// Whether it's fitted to what's on screen this frame.
    pub fn fitting(&self) -> bool {
        self.auto || self.fit
    }
}

impl Default for PaneScale {
    fn default() -> Self {
        PaneScale {
            auto: true,
            lo: 0.0,
            hi: 1.0,
            kept: false,
            fit: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pane {
    pub id: u64,
    pub weight: f32,
    #[serde(default)]
    pub scale: PaneScale,
    /// An indicator pane's own log scale (the price chart's is `Chart::log`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub log: bool,
}

/// Horizontal position and zoom.
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// Pixels per bar.
    pub bar_w: f32,
    /// The (fractional) bar index at the right edge of the plot.
    pub right: f64,
}

impl View {
    /// Keep two bars visible even at the largest right margin.
    pub fn max_right_margin(&self, width: f32) -> u32 {
        (width / self.bar_w - 2.0).floor() as u32
    }
}

impl Default for View {
    fn default() -> Self {
        View { bar_w: 8.0, right: 0.0 }
    }
}

/// How long the bars in view stay put before the scripts that look at them
/// run again.
pub const VIEW_RESTS: std::time::Duration = std::time::Duration::from_millis(200);

/// The bars in view: the first and last one's times (`i64::MAX` = newest).
#[derive(Default)]
struct InView {
    now: Option<(i64, i64)>,
    since: Option<std::time::Instant>,
    /// What the scripts last ran with.
    ran: Option<(i64, i64)>,
}

pub struct Chart {
    /// Its data session: a new one whenever its symbol or interval changes.
    pub id: u64,
    /// The chart itself, for as long as it's in its workspace (the agent's
    /// undo finds it by this).
    pub key: u64,
    pub symbol: Symbol,
    pub tf: Timeframe,
    pub bars: Vec<Bar>,
    sessions: Vec<bool>,
    pub status: Status,
    /// Whether the alerts can go by its bars (the computer slept, or the
    /// connection was lost: not until they've been downloaded again).
    pub fresh: opentern_data::awake::Fresh,
    /// When the newest bar last changed (or a new one began): the legend
    /// warns when a live chart's prices stop moving while its market is
    /// open (`stale_for`).
    moved: Option<std::time::Instant>,
    newest: Option<Bar>,
    pub complete: bool,
    pub studies: Vec<StudyView>,
    pub panes: Vec<Pane>,
    pub style: ChartStyle,
    pub view: View,
    /// A saved view to put back once the bars are in.
    pub pending_view: Option<SavedView>,
    /// Its look was set in this workspace (it no longer follows workspace 1).
    pub style_own: bool,
    /// The look it was given from workspace 1: a change from it makes it its own.
    pub style_given: Option<style::ChartStyle>,
    pub log: bool,
    pub percent: bool,
    /// The price scale is upside down (high at the bottom).
    pub invert: bool,
    /// The price pane's indicator rows are folded away in the legend.
    pub legend_collapsed: bool,
    next_uid: u64,
    asked_more: bool,
    /// Loading the history its strategies' dates need.
    pub(crate) testing: range::Loading,
    /// No data session: its desk shows no charts and nothing there reads
    /// it (`follow.rs`). It keeps the bars it had.
    pub asleep: bool,
    /// Since when nothing has read it, on such a desk.
    pub unread: Option<std::time::Instant>,
    /// A date range to fit once bars arrive (the range bar's 1D…All):
    /// days back, 0 for year to date, -1 for everything.
    pub fit_days: Option<i64>,
    /// On its way to a date, and where it lands with the next frame.
    pub going: Option<goto::Going>,
    pub landing: Option<(i64, Option<i64>)>,
    /// The drawings on this symbol (saved per symbol, not per layout).
    pub drawings: Vec<draw::Drawing>,
    /// Bumped when drawings change, so they get saved.
    pub drawings_changed: u64,
    /// The agent drawing on it (`agent.rs`), played back.
    pub agent: agent::Show,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Bumped on every change worth saving.
    pub changed: u64,
    /// Bumped whenever the bars change (scripts re-run on it).
    pub data_version: u64,
    /// Script studies from a saved layout, for the app to start (they need
    /// their script hosts before they can be added).
    pub pending_scripts: Vec<SavedStudy>,
    /// Those started but not in their place yet: Python still at it, or a
    /// script that doesn't work (a stand-in shows its error). Saved as they
    /// were (`App::note_starting`).
    pub starting: Vec<SavedStudy>,
    /// A script's latest error, by study, shown in its legend row.
    pub study_errors: std::collections::HashMap<u64, String>,
    /// Scripts' whole-history runs under way off the UI thread (`jobs.rs`).
    jobs: Vec<jobs::Job>,
    /// Whether such runs go off the UI thread (off in tests, which read
    /// results straight after a change).
    pub background: bool,
    /// Scripts that panicked on their thread, with what they said.
    pub crashed: std::collections::HashMap<u64, String>,
    /// Ticks arrived whose studies haven't been stepped yet (`settle`).
    studies_due: bool,
    /// Ticks arrived on a chart type built from all the bars (Renko, Kagi,
    /// Line break, Point & figure): `settle` builds them once per batch.
    rebuild_due: bool,
    /// The bars and sessions every background run of one `recompute_all`
    /// shares (one copy, not one per study).
    shared: Option<Shared>,
    /// The symbol's timezone (sessions) and the display timezone.
    pub sym_tz: TimeZone,
    pub tz: TimeZone,
    /// A strategy's fills and trades, drawn over the candles.
    pub marks: Option<std::sync::Arc<TradeMarks>>,
    /// The paper account's position and working orders on this symbol.
    pub paper: Vec<PaperLine>,
    /// Active price alerts on this symbol, when Alert lines are on.
    pub alerts: Vec<AlertLine>,
    /// What `alerts` was built from (`App::alert_lines`).
    pub alerts_sig: u64,
    /// Dividends and splits (stocks), and whether prices are adjusted for
    /// dividends (TradingView's ADJ). `raw` keeps the unadjusted bars.
    pub corporate: Option<opentern_data::yahoo::Corporate>,
    pub adj: bool,
    /// Pre- and after-hours bars (US stocks, intraday), as TradingView's EXT.
    pub ext: bool,
    /// The symbol's pre-market or after-hours price (US stocks and funds),
    /// shown beside the regular one; it never moves the bars.
    pub extended: Option<opentern_data::yahoo::Ext>,
    /// `OPENTERN_STILL=ext-hours:<pre|after|night>` and tests: these hours,
    /// whatever the time.
    pub still_session: Option<opentern_core::calendar::Extended>,
    /// A perpetual's funding rate (fraction per period) and next payment
    /// (ms), for the legend; asked once a minute (`App::poll_funding`).
    pub funding: Option<(String, f64, i64)>,
    pub funding_asked: Option<(String, std::time::Instant)>,
    raw: Vec<Bar>,
    /// On a Heikin Ashi chart, the bars as they traded (one per shown bar),
    /// lent to each study run (`Instance::set_real`): a strategy with
    /// `fill_orders_on_standard_ohlc` fills on them. None on other charts.
    real: Option<std::sync::Arc<Vec<Bar>>>,
    /// The symbol's daily bars (with its id), for the studies that read them
    /// on any interval (`App::lend_daily`).
    pub(crate) daily: Option<(String, opentern_series::study::Daily)>,
    /// Smaller bars for its volume profiles (`App::lend_inner`).
    pub(crate) inner: Vec<profile::Inner>,
    /// The next session the studies were last told of (`App::lend_next`).
    pub(crate) next_lent: Option<(i64, i64)>,
    in_view: InView,
    /// Footprint bars (`crate::footprint` fills them): ticks to a row for
    /// the scale as it is, what's there, and what to say meanwhile.
    pub print_ticks: u32,
    pub prints: Option<std::sync::Arc<opentern_data::footprint::Shot>>,
    pub print_note: Option<String>,
    /// The box size (Renko, Kagi, Point & figure) the bars were built with.
    pub brick: f64,
    /// The chart type's transform key the bars were built with.
    built_for: String,
    /// Other symbols compared or overlaid.
    pub compares: Vec<Compare>,
    /// Bar replay, while it's on (see `replay.rs`).
    pub replay: Option<replay::Replay>,
    pub replay_ui: replay::ReplayUi,
}

/// One step in a chart's undo history: its drawings as they were, a
/// price alert's price before it was moved on the chart, or the symbol
/// before the user changed it.
#[derive(Clone, Debug)]
enum Step {
    Drawings(Vec<draw::Drawing>),
    AlertPrice(AlertMove),
    Symbol(Box<Crossing>),
}

/// A symbol change the user made, as undo (or redo) goes back over it. The
/// steps under it are the other symbol's, those over it this one's.
#[derive(Clone, Debug)]
pub struct Crossing {
    /// Shared by the charts one change moved (symbol sync), so one undo
    /// takes them all back.
    change: u64,
    /// The symbol on the other side, with its drawings as they were left:
    /// steps on them only hold while they are still so.
    pub symbol: Symbol,
    left: Vec<draw::Drawing>,
    /// Steps on the other side that were there to take the other way.
    aside: Vec<Step>,
    at: std::time::Instant,
}

/// A chart's undo and redo steps, while its symbol changes.
#[derive(Default)]
pub struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
}

/// What an undo or redo step was. An alert's price is for the app to set
/// (alerts aren't the chart's), and so is a symbol; drawings are already
/// back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Undone {
    Drawings,
    AlertPrice(AlertMove),
    /// The symbol change with this id (`App::cross_symbols`), still in the
    /// history until each chart it moved has crossed it.
    Symbol(u64),
}

/// A price alert to put back on the chart: the alert and which of its
/// conditions, the price it goes to and the one it's at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlertMove {
    pub id: (i64, usize),
    pub price: f64,
    pub from: f64,
}

/// An active price alert drawn on the chart (one line for each price an
/// alert watches).
#[derive(Clone, Debug, PartialEq)]
pub struct AlertLine {
    /// The alert, and which of its conditions.
    pub id: (i64, usize),
    pub price: f64,
    /// Its name, or what it watches ("Price crossing 70000").
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct PaperLine {
    pub price: f64,
    pub label: String,
    pub buy: bool,
    /// The position (solid) rather than an order (dashed).
    pub position: bool,
    /// The working order this line is (drag it to move the order).
    pub order: Option<u64>,
    /// A take profit or stop loss: what it closes.
    pub exit: Option<Exit>,
}

/// What a take profit or stop loss closes of the position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exit {
    pub take_profit: bool,
    /// The position's average price.
    pub avg: f64,
    /// How much of it this closes (+ long, − short).
    pub qty: f64,
}

impl Exit {
    /// The profit or loss if it fills at `price`, in the symbol's money (as
    /// the position's own line has it).
    pub fn profit(&self, price: f64) -> f64 {
        (price - self.avg) * self.qty
    }
}

impl PaperLine {
    /// Its tag with the line at `price` (where it's being dragged to).
    pub fn text(&self, price: f64) -> String {
        match self.exit {
            Some(e) => format!("{}  {}", self.label, crate::paper::signed(e.profit(price))),
            None => self.label.clone(),
        }
    }
}

/// What a strategy shows on the chart, as on TradingView.
#[derive(Clone, Debug, Default)]
pub struct TradeMarks {
    pub fills: Vec<MarkFill>,
    pub style: TradeMarkStyle,
    /// Entry → exit of each closed trade: (entry bar, price, exit bar, price, won).
    pub links: Vec<(usize, f64, usize, f64, bool)>,
    /// The open position's average price and side (long = true).
    pub position: Option<(f64, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TradeMarkStyle {
    pub trades: bool,
    pub signal_labels: bool,
    pub quantity: bool,
    /// The dashed entry → exit line of each closed trade.
    pub links: bool,
    /// The dashed line at the open position's average price.
    pub average: bool,
}

impl Default for TradeMarkStyle {
    fn default() -> Self {
        Self {
            trades: true,
            signal_labels: true,
            quantity: true,
            links: true,
            average: true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct MarkFill {
    pub bar: usize,
    pub price: f64,
    pub qty: f64,
    pub id: String,
    pub comment: String,
    pub exit: bool,
}

impl MarkFill {
    pub fn signal(&self) -> &str {
        if self.comment.is_empty() {
            &self.id
        } else {
            &self.comment
        }
    }
}

/// Where an indicator can move from its pane (Move to, in its menu).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveTo {
    /// Into the pane above (the price chart from the first pane).
    Above,
    /// Into the pane below.
    Below,
    /// A new pane right above its own.
    NewAbove,
    /// A new pane right below its own.
    NewBelow,
}

/// What's saved of a chart: in the layout, and (studies only) in
/// indicator templates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedStudy {
    pub id: String,
    pub inputs: Inputs,
    pub look: StudyLook,
    #[serde(default = "yes")]
    pub visible: bool,
    pub pane: u64,
    /// The study's id on the chart: a `Source` input linked to another
    /// indicator names it by this, so it's kept across a restart (0 in
    /// layouts from before links).
    #[serde(default)]
    pub uid: u64,
    /// A pane indicator moved onto the price chart (Move to → Main chart).
    /// An overlay moved into a pane needs no flag: its `pane` says so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub main: bool,
    /// A strategy's dates (none: the chart's candles).
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "range::read")]
    pub range: Option<range::TestRange>,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChartState {
    pub version: u32,
    pub symbol: Symbol,
    pub tf: Timeframe,
    #[serde(default)]
    pub style: ChartStyle,
    /// One that can't be read (a newer Opentern's) is left out, not the
    /// whole layout.
    #[serde(default, deserialize_with = "crate::saving::each_that_reads")]
    pub studies: Vec<SavedStudy>,
    #[serde(default)]
    pub panes: Vec<Pane>,
    #[serde(default)]
    pub log: bool,
    #[serde(default)]
    pub adj: bool,
    #[serde(default)]
    pub ext: bool,
    #[serde(default, deserialize_with = "crate::saving::each_that_reads")]
    pub compares: Vec<SavedCompare>,
    #[serde(default)]
    pub percent: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// Where it was scrolled and zoomed, so it comes back as it was left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<SavedView>,
    /// Its look was changed here; otherwise it follows workspace 1's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_style: bool,
    /// The legend's indicator rows were collapsed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub legend_collapsed: bool,
    /// `Chart::key`, kept only while its workspace is in the background.
    #[serde(skip)]
    pub key: u64,
}

/// A chart's scroll and zoom as saved: the bar width and the time at the
/// right edge (none: following the newest bar). A time, not a bar index,
/// so new bars that came in meanwhile don't move it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedView {
    pub bar_w: f32,
    #[serde(default)]
    pub right_time: Option<i64>,
    /// Following it from somewhere else than the usual margin: how many bars
    /// past it the right edge is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ahead: Option<f64>,
}

impl ChartState {
    /// Whether this chart, made new, has everything `old` has: the same
    /// symbol and interval, no compared symbols or look of its own there,
    /// and each of its indicators. A hidden chart it covers can give way to
    /// it without anything being lost.
    pub fn covers(&self, old: &ChartState) -> bool {
        self.symbol.id == old.symbol.id
            && self.tf == old.tf
            && old.compares.is_empty()
            && (!old.own_style || old.style == self.style)
            && old
                .studies
                .iter()
                .all(|s| self.studies.iter().any(|n| n.id == s.id && n.inputs == s.inputs))
    }

    /// Whether this is the same chart as `other` in what was put on it:
    /// where it's scrolled, a pane's price scale (both move with the bars
    /// that come in) and a look the workspace hands round don't count. A
    /// cell that still matches the state it was made in hasn't been worked
    /// on: only its pane ids and weights are compared, so a dragged
    /// divider still shows as a change.
    pub fn same_chart(&self, other: &ChartState) -> bool {
        self.version == other.version
            && self.symbol == other.symbol
            && self.tf == other.tf
            && self.studies == other.studies
            && self.panes.len() == other.panes.len()
            && self
                .panes
                .iter()
                .zip(other.panes.iter())
                .all(|(a, b)| a.id == b.id && a.weight == b.weight && a.log == b.log)
            && self.log == other.log
            && self.adj == other.adj
            && self.ext == other.ext
            && self.compares == other.compares
            && self.percent == other.percent
            && self.invert == other.invert
            && self.legend_collapsed == other.legend_collapsed
    }
}

/// An indicator template: the studies and how the panes were split.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StudyTemplate {
    pub version: u32,
    pub studies: Vec<SavedStudy>,
    pub panes: Vec<Pane>,
}

/// What "Save as default" keeps for an indicator.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StudyDefault {
    pub inputs: Inputs,
    pub look: StudyLook,
}

/// Bars and their sessions, shared with background runs.
type Shared = (std::sync::Arc<Vec<Bar>>, std::sync::Arc<Vec<bool>>);

/// The trading day a bar at `t` belongs to, at 00:00 UTC (how daily bars are
/// stamped). Forex's starts at 17:00 New York, and it has none on a weekend:
/// a stray quote after Friday's close counts as Monday's. US stocks' starts
/// at 20:00, with their night.
pub(crate) fn trading_day(m: opentern_core::calendar::Market, tz: &TimeZone, t: i64) -> i64 {
    use opentern_core::bartime;
    let day = if m.opens_evening() {
        let d = bartime::forex_day(t);
        match bartime::date_of(d).weekday() {
            jiff::civil::Weekday::Saturday => d + 2,
            jiff::civil::Weekday::Sunday => d + 1,
            _ => d,
        }
    } else {
        bartime::local_day(t + opentern_core::calendar::evening(m), tz)
    };
    day * 86_400_000
}

impl Chart {
    pub fn new(id: u64, symbol: Symbol, tf: Timeframe) -> Chart {
        let sym_tz = TimeZone::get(&symbol.timezone).unwrap_or(TimeZone::UTC);
        let mut c = Chart {
            id,
            key: new_session_id(),
            tz: sym_tz.clone(),
            sym_tz,
            marks: None,
            paper: Vec::new(),
            alerts: Vec::new(),
            alerts_sig: 0,
            corporate: None,
            print_ticks: 0,
            prints: None,
            print_note: None,
            extended: None,
            still_session: None,
            funding: None,
            funding_asked: None,
            adj: false,
            ext: false,
            raw: Vec::new(),
            real: None,
            daily: None,
            inner: Vec::new(),
            next_lent: None,
            in_view: InView::default(),
            brick: 0.0,
            built_for: String::new(),
            compares: Vec::new(),
            replay: None,
            replay_ui: Default::default(),
            symbol,
            tf,
            bars: Vec::new(),
            sessions: Vec::new(),
            status: Status::Loading,
            fresh: Default::default(),
            moved: None,
            newest: None,
            complete: false,
            studies: Vec::new(),
            panes: vec![Pane {
                id: 0,
                weight: 3.0,
                scale: PaneScale::default(),
                log: false,
            }],
            style: ChartStyle::default(),
            view: View::default(),
            pending_view: None,
            style_own: false,
            style_given: None,
            log: false,
            percent: false,
            invert: false,
            legend_collapsed: false,
            next_uid: 1,
            asked_more: false,
            testing: Default::default(),
            asleep: false,
            unread: None,
            fit_days: None,
            going: None,
            landing: None,
            drawings: Vec::new(),
            drawings_changed: 0,
            agent: Default::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            changed: 0,
            data_version: 0,
            pending_scripts: Vec::new(),
            starting: Vec::new(),
            study_errors: Default::default(),
            jobs: Vec::new(),
            background: jobs::by_default(),
            crashed: Default::default(),
            studies_due: false,
            rebuild_due: false,
            shared: None,
        };
        c.apply_timezone();
        c
    }

    /// A chart of a workspace coming back to the front: the same chart, so
    /// it keeps its key.
    pub fn back(s: ChartState) -> Chart {
        let key = s.key;
        let mut c = Chart::from_state(0, s);
        if key != 0 {
            c.key = key;
        }
        c
    }

    pub fn from_state(id: u64, s: ChartState) -> Chart {
        let mut c = Chart::new(id, s.symbol, s.tf);
        c.style = s.style;
        c.log = s.log;
        c.adj = s.adj;
        c.ext = s.ext;
        c.percent = s.percent;
        c.invert = s.invert;
        c.legend_collapsed = s.legend_collapsed;
        c.compares = s
            .compares
            .into_iter()
            .map(|x| {
                let mode = x.mode.unwrap_or(if x.overlay {
                    CompareMode::Scale
                } else {
                    CompareMode::Percent
                });
                Compare {
                    symbol: x.symbol,
                    session: 0,
                    bars: Vec::new(),
                    known: None,
                    status: Status::Loading,
                    color: x.color,
                    mode,
                    pane: if mode == CompareMode::Pane { x.pane } else { 0 },
                    scale: PaneScale::default(),
                    log: x.log,
                    pct: x.pct,
                    visible: x.visible,
                }
            })
            .collect();
        if !s.panes.is_empty() && s.panes[0].id == 0 {
            c.panes = s.panes;
        }
        c.pending_view = s.view;
        c.style_own = s.own_style;
        for k in 0..c.compares.len() {
            let p = c.compares[k].pane;
            if c.compares[k].mode == CompareMode::Pane && (p == 0 || !c.panes.iter().any(|x| x.id == p)) {
                let id = c.panes.iter().map(|x| x.id).max().unwrap_or(0) + 1;
                c.panes.push(Pane {
                    id,
                    weight: 1.0,
                    scale: PaneScale::default(),
                    log: false,
                });
                c.compares[k].pane = id;
            }
        }
        // Fresh ids start above every saved one, so studies can take back
        // the ids their links name.
        c.next_uid = s
            .studies
            .iter()
            .map(|st| st.uid.max(st.pane))
            .chain(c.panes.iter().map(|p| p.id))
            .chain(c.compares.iter().map(|x| x.pane))
            .max()
            .unwrap_or(0)
            + 1;
        for st in s.studies {
            c.add_saved(&st);
        }
        // Drop panes nothing uses (a study that no longer exists); scripts
        // still to start keep theirs.
        let used: Vec<u64> = c
            .studies
            .iter()
            .map(|s| s.pane)
            .chain(c.pending_scripts.iter().map(|s| s.pane))
            .chain(c.compares.iter().map(|x| x.pane))
            .collect();
        c.panes.retain(|p| p.id == 0 || used.contains(&p.id));
        c.next_uid = c
            .studies
            .iter()
            .map(|s| s.uid)
            .chain(c.panes.iter().map(|p| p.id))
            .chain(c.compares.iter().map(|x| x.pane))
            .chain(c.pending_scripts.iter().map(|s| s.uid))
            .max()
            .unwrap_or(0)
            + 1;
        c.apply_timezone();
        c
    }

    pub fn state(&self) -> ChartState {
        ChartState {
            version: 1,
            symbol: self.symbol.clone(),
            tf: self.tf,
            style: self.style.clone(),
            studies: self.saved_studies(),
            panes: self.panes.clone(),
            log: self.log,
            adj: self.adj,
            ext: self.ext,
            percent: self.percent,
            invert: self.invert,
            legend_collapsed: self.legend_collapsed,
            key: self.key,
            compares: self
                .compares
                .iter()
                .map(|c| SavedCompare {
                    symbol: c.symbol.clone(),
                    color: c.color,
                    overlay: c.mode != CompareMode::Percent,
                    mode: Some(c.mode),
                    pane: c.pane,
                    log: c.log,
                    pct: c.pct,
                    visible: c.visible,
                })
                .collect(),
            view: self.saved_view(),
            own_style: self.has_own_style(),
        }
    }

    /// Whether its look is its own: set so, or changed from the one it was
    /// given.
    pub fn has_own_style(&self) -> bool {
        self.style_own || self.style_given.as_ref().is_some_and(|g| *g != self.style)
    }

    /// The view to save: none until the bars are in (then a pending one
    /// still stands), following when it shows the newest bar.
    pub(crate) fn saved_view(&self) -> Option<SavedView> {
        if self.bars.is_empty() {
            return self.pending_view;
        }
        let right_time = (!self.following()).then(|| self.time_at(self.view.right)).flatten();
        Some(SavedView {
            bar_w: self.view.bar_w,
            right_time,
            // (Rounded: it's the same as new bars come in.)
            ahead: (self.following() && (self.view.right - self.latest_right()).abs() > 1e-3)
                .then(|| ((self.view.right - self.last_index()) * 1000.0).round() / 1000.0),
        })
    }

    /// A bar's length in ms, a month's about (only what lies past the bars'
    /// ends is counted by it).
    fn step(&self) -> i64 {
        let months = 30 * 86_400_000 * i64::from(self.tf.count.max(1));
        self.tf.millis().unwrap_or(months)
    }

    /// The time at a fractional bar index (past the ends by the interval).
    fn time_at(&self, i: f64) -> Option<i64> {
        let n = self.bars.len();
        let step = self.step() as f64;
        let last = (n - 1) as f64;
        Some(if i <= 0.0 {
            self.bars[0].time + (i * step) as i64
        } else if i >= last {
            self.bars[n - 1].time + ((i - last) * step) as i64
        } else {
            let k = i.floor() as usize;
            let (a, b) = (self.bars[k].time, self.bars[k + 1].time);
            a + ((b - a) as f64 * (i - k as f64)) as i64
        })
    }

    pub fn owns_compare(&self, session: u64) -> bool {
        self.compares.iter().any(|c| c.session == session)
    }

    /// Data for a compared symbol.
    pub fn apply_compare(&mut self, e: Event) {
        let id = match &e {
            Event::Bars { chart, .. } | Event::Tick { chart, .. } | Event::Status { chart, .. } => *chart,
            _ => return,
        };
        let Some(c) = self.compares.iter_mut().find(|c| c.session == id) else {
            return;
        };
        if let Event::Bars { bars, .. } = &e
            && let Some(b) = bars.last()
        {
            c.symbol.retick(b.close);
        }
        if let Event::Tick { bar, .. } = &e {
            c.symbol.retick(bar.close);
        }
        match e {
            Event::Bars { bars, .. } => c.bars = bars,
            Event::Tick { bar, .. } => match c.bars.last_mut() {
                Some(last) if last.time == bar.time => *last = bar,
                Some(last) if last.time > bar.time => {}
                _ => c.bars.push(bar),
            },
            Event::Status { status, .. } => c.status = status,
            _ => {}
        }
        if self.replaying() {
            self.cut_compares();
        }
    }

    /// Adds a symbol to compare (the app opens its data). Comparing puts
    /// the price scale in percent, as TradingView does.
    pub fn add_compare(&mut self, symbol: Symbol, mode: CompareMode) -> usize {
        let used: Vec<_> = self.compares.iter().map(|c| c.color).collect();
        let color = COMPARE_COLORS
            .iter()
            .map(|c| opentern_series::Rgba::hex(*c))
            .find(|c| !used.contains(c))
            .unwrap_or(opentern_series::Rgba::hex(COMPARE_COLORS[self.compares.len() % 8]));
        self.compares.push(Compare {
            symbol,
            session: 0,
            bars: Vec::new(),
            known: self.replaying().then_some(0),
            status: Status::Loading,
            color,
            mode: CompareMode::Percent,
            pane: 0,
            scale: PaneScale::default(),
            log: false,
            pct: false,
            visible: true,
        });
        let i = self.compares.len() - 1;
        self.set_compare_mode(i, mode);
        self.touch();
        i
    }

    /// Moves a compared symbol to the main % scale, its own scale or its
    /// own pane.
    pub fn set_compare_mode(&mut self, i: usize, mode: CompareMode) {
        let Some(c) = self.compares.get(i) else { return };
        let (old, old_pane) = (c.mode, c.pane);
        if old_pane != 0 && mode != CompareMode::Pane {
            self.compares[i].pane = 0;
            self.drop_empty_pane(old_pane);
        }
        if mode == CompareMode::Pane && old_pane == 0 {
            let id = self.new_uid();
            self.panes.push(Pane {
                id,
                weight: 1.0,
                scale: PaneScale::default(),
                log: false,
            });
            self.compares[i].pane = id;
        }
        self.compares[i].mode = mode;
        self.compares[i].scale = PaneScale::default();
        if mode == CompareMode::Percent {
            self.percent = true;
            self.log = false;
        } else if old == CompareMode::Percent && !self.compares.iter().any(|c| c.mode == CompareMode::Percent) {
            self.percent = false;
        }
        self.touch();
    }

    /// Removes a compared symbol; returns its data session to close.
    pub fn remove_compare(&mut self, i: usize) -> Option<u64> {
        if i >= self.compares.len() {
            return None;
        }
        let c = self.compares.remove(i);
        self.drop_empty_pane(c.pane);
        if c.mode == CompareMode::Percent && !self.compares.iter().any(|c| c.mode == CompareMode::Percent) {
            self.percent = false;
        }
        self.touch();
        Some(c.session)
    }

    pub fn saved_studies(&self) -> Vec<SavedStudy> {
        let stands_for = |s: &StudyView, r: &SavedStudy| s.uid == r.uid && s.meta().id == r.id;
        let studies = self.studies.iter().map(|s| {
            // (A stand-in has no inputs or look of its own.)
            if let Some(r) = self.starting.iter().find(|r| stands_for(s, r)) {
                return SavedStudy {
                    visible: s.visible,
                    range: s.range,
                    ..r.clone()
                };
            }
            SavedStudy {
                id: s.meta().id.to_string(),
                inputs: s.inst.inputs.clone(),
                look: s.look.clone(),
                visible: s.visible,
                pane: s.pane,
                uid: s.uid,
                main: s.pane == 0 && s.meta().placement == Placement::Pane,
                range: s.range,
            }
        });
        // Scripts not on the chart yet (a layout saved straight after
        // loading) are kept too.
        let away = |r: &&SavedStudy| !self.studies.iter().any(|s| stands_for(s, r));
        studies
            .chain(self.starting.iter().filter(away).cloned())
            .chain(self.pending_scripts.iter().cloned())
            .collect()
    }

    pub fn apply_timezone(&mut self) {
        use style::TimeZoneChoice::*;
        self.tz = match &self.style.timezone {
            Exchange => self.sym_tz.clone(),
            Utc => TimeZone::UTC,
            Local => TimeZone::system(),
            // A zone this computer's database lacks falls back to UTC.
            Zone(z) => TimeZone::get(z).unwrap_or(TimeZone::UTC),
        };
    }

    pub fn touch(&mut self) {
        self.changed += 1;
    }

    /// Switches symbol and/or interval: the data starts over, the studies
    /// stay. Scales set by hand stay too when only the interval changes
    /// (issue #158); for another symbol they're fitted once, auto staying
    /// off (issue #170).
    pub fn reset_series(&mut self, symbol: Symbol, tf: Timeframe) {
        let same = self.symbol.id == symbol.id;
        self.replay_reset(same, self.tf != tf);
        self.sym_tz = TimeZone::get(&symbol.timezone).unwrap_or(TimeZone::UTC);
        self.symbol = symbol;
        self.tf = tf;
        self.bars.clear();
        self.raw.clear();
        // Another symbol or interval starts at the newest bar.
        self.pending_view = None;
        self.corporate = None;
        self.sessions.clear();
        self.status = Status::Loading;
        self.moved = None;
        self.newest = None;
        self.complete = false;
        self.asked_more = false;
        (self.going, self.landing) = (None, None);
        self.ranges_start_over();
        for c in &mut self.compares {
            c.bars.clear();
            c.status = Status::Loading;
        }
        self.view = View {
            bar_w: self.view.bar_w,
            right: self.latest_right(),
        };
        for p in &mut self.panes {
            if same {
                p.scale.kept = !p.scale.fitting();
            } else {
                p.scale.fit_once();
            }
        }
        self.apply_timezone();
        self.recompute_all();
        self.touch();
    }

    /// Whether nothing the scales are fitted to is still on its way: the
    /// bars, or an indicator being worked out.
    fn all_in(&self) -> bool {
        self.status != Status::Loading && self.jobs.is_empty() && !self.studies_due && !self.rebuild_due
    }

    /// Log scale on the price chart, on or off (percent goes off). Auto
    /// stays as it is; with it off the scale is fitted once.
    pub fn toggle_log(&mut self) {
        self.log = !self.log;
        self.percent = false;
        if let Some(p) = self.panes.first_mut() {
            p.scale.fit_once();
        }
        self.touch();
    }

    /// Percent scale, the same way (log goes off).
    pub fn toggle_percent(&mut self) {
        self.percent = !self.percent;
        self.log = false;
        if let Some(p) = self.panes.first_mut() {
            p.scale.fit_once();
        }
        self.touch();
    }

    /// Auto on one pane's scale.
    pub fn toggle_auto(&mut self, pane: u64) {
        if let Some(p) = self.panes.iter_mut().find(|p| p.id == pane) {
            p.scale.auto = !p.scale.auto;
            p.scale.fit = false;
            self.touch();
        }
    }

    /// Log on an indicator pane's own scale.
    pub fn toggle_pane_log(&mut self, pane: u64) {
        if let Some(p) = self.panes.iter_mut().find(|p| p.id == pane && p.id != 0) {
            p.log = !p.log;
            p.scale.fit_once();
            self.touch();
        }
    }

    fn new_uid(&mut self) -> u64 {
        self.next_uid += 1;
        self.next_uid - 1
    }

    /// Adds a study with given inputs and look. It goes in `pane` when that
    /// names an existing one (an indicator moved there), else where its
    /// placement puts it: pane studies in a new pane below the others.
    pub fn add_study(&mut self, meta: &'static Meta, inputs: &Inputs, look: StudyLook, pane: Option<u64>) -> u64 {
        self.add_study_as(meta, inputs, look, pane, 0)
    }

    /// [`Chart::add_study`], taking id `want` when it's free (a saved study
    /// whose id other studies' links name).
    pub fn add_study_as(
        &mut self,
        meta: &'static Meta,
        inputs: &Inputs,
        look: StudyLook,
        pane: Option<u64>,
        want: u64,
    ) -> u64 {
        let pane = match pane.filter(|p| *p != 0 && self.panes.iter().any(|x| x.id == *p)) {
            Some(p) => p,
            None if meta.placement == Placement::Pane => self.push_pane(),
            None => 0,
        };
        let uid = self.claim_uid(want);
        let inst = Instance::new(meta, inputs);
        self.studies.push(StudyView {
            uid,
            look: look.fitted(meta, &inst.inputs),
            inst,
            visible: true,
            pane,
            range: None,
            trade: None,
            waits: false,
        });
        self.added(uid);
        uid
    }

    /// Adds a study whose instance is already built (scripts), in `pane`
    /// (or a new pane for pane studies).
    #[cfg(test)]
    pub fn add_instance(&mut self, inst: Instance, look: StudyLook, pane: Option<u64>, visible: bool) -> u64 {
        self.add_instance_as(inst, look, pane, visible, 0)
    }

    /// [`Chart::add_instance`], taking id `want` when it's free (a saved
    /// script whose id other studies' links name).
    pub fn add_instance_as(
        &mut self,
        inst: Instance,
        look: StudyLook,
        pane: Option<u64>,
        visible: bool,
        want: u64,
    ) -> u64 {
        let meta = inst.meta;
        let pane = match pane.filter(|p| *p != 0) {
            Some(p) if self.panes.iter().any(|x| x.id == p) => p,
            Some(p) => {
                self.panes.push(Pane {
                    id: p,
                    weight: 1.0,
                    scale: PaneScale::default(),
                    log: false,
                });
                self.next_uid = self.next_uid.max(p + 1);
                p
            }
            None if meta.placement == Placement::Pane => self.push_pane(),
            None => 0,
        };
        let uid = self.claim_uid(want);
        self.studies.push(StudyView {
            uid,
            look: look.fitted(meta, &inst.inputs),
            inst,
            visible,
            pane,
            range: None,
            trade: None,
            waits: false,
        });
        self.added(uid);
        uid
    }

    /// Id `want` if it's free (and not 0), else a fresh one.
    fn claim_uid(&mut self, want: u64) -> u64 {
        let used = |c: &Chart, id: u64| {
            c.studies.iter().any(|s| s.uid == id)
                || c.panes.iter().any(|p| p.id == id)
                || c.compares.iter().any(|x| x.pane == id)
        };
        if want != 0 && !used(self, want) {
            self.next_uid = self.next_uid.max(want + 1);
            return want;
        }
        self.new_uid()
    }

    /// A study was just added: run it (reading what it's linked to), then
    /// the studies already linked to its id (a layout restoring them).
    fn added(&mut self, uid: u64) {
        if let Some(i) = self.studies.iter().position(|s| s.uid == uid) {
            self.run_study(i, true);
        }
        self.refresh_readers(uid);
        self.touch();
    }

    /// The other studies' plots study `i`'s linked `Source` inputs read
    /// (empty values while the one named isn't on the chart).
    fn links_for(&self, i: usize) -> opentern_series::study::Links {
        self.studies[i]
            .inst
            .linked_inputs()
            .into_iter()
            .map(|(id, uid, plot)| {
                let vals = self
                    .studies
                    .iter()
                    .find(|s| s.uid == uid && s.uid != self.studies[i].uid)
                    .and_then(|s| s.inst.out.plots.get(plot))
                    .cloned()
                    .unwrap_or_default();
                (id.to_string(), std::sync::Arc::new(vals))
            })
            .collect()
    }

    /// The other indicators' lines study `uid` reads, by the text of the
    /// input that names each (`study:<uid>:<plot>`): what a Python script's
    /// `bars[name]` gives.
    pub fn linked_lines(&self, uid: u64) -> Vec<(String, std::sync::Arc<Vec<f64>>)> {
        let Some(i) = self.studies.iter().position(|s| s.uid == uid) else {
            return Vec::new();
        };
        let inputs = &self.studies[i].inst.inputs;
        self.links_for(i)
            .into_iter()
            .map(|(id, v)| (inputs.text(&id).to_string(), v))
            .collect()
    }

    /// What study `uid`'s runs are lent besides the bars, for running it
    /// elsewhere on them: the lines it reads (by input) and, on a Heikin
    /// Ashi chart, the bars as they traded.
    pub(crate) fn lent_to(&self, uid: u64) -> (opentern_series::study::Links, Option<std::sync::Arc<Vec<Bar>>>) {
        let links = self
            .studies
            .iter()
            .position(|s| s.uid == uid)
            .map(|i| self.links_for(i))
            .unwrap_or_default();
        (links, self.real.clone())
    }

    /// Runs study `i` over the bars, from the first (`full`) or only the
    /// new and forming ones, with the plots it reads as they stand.
    fn run_study(&mut self, i: usize, full: bool) {
        let uid = self.studies[i].uid;
        if self.studies[i].waits {
            // It runs once, when the history its dates need is in.
            self.jobs.retain(|j| j.uid != uid);
            let n = self.bars.len();
            self.studies[i].inst.out.resize(n);
            return;
        }
        // (Built-ins do the same either way.)
        let last_forming = !self.studies[i].inst.runs_elsewhere() || self.last_forming();
        if full {
            self.crashed.remove(&uid);
            // A newer run replaces (and so cancels) one under way.
            self.jobs.retain(|j| j.uid != uid);
            if self.background && !self.bars.is_empty() && jobs::goes_elsewhere(&self.studies[i].inst, self.bars.len())
            {
                let inst = &self.studies[i].inst;
                let work = jobs::Work {
                    meta: inst.meta,
                    inputs: inst.inputs.clone(),
                    factory: inst.factory(),
                    links: self.links_for(i),
                    real: self.real.clone(),
                    daily: self.daily_for(i),
                    about: self.about_for(i),
                    bars: self
                        .shared
                        .as_ref()
                        .map_or_else(|| std::sync::Arc::new(self.bars.clone()), |s| s.0.clone()),
                    sessions: self
                        .shared
                        .as_ref()
                        .map_or_else(|| std::sync::Arc::new(self.sessions.clone()), |s| s.1.clone()),
                    tf: self.tf,
                    last_forming,
                    whole_history: self.complete,
                    visible: self.in_view.ran,
                };
                if let Some(job) = jobs::Job::start(uid, work) {
                    self.jobs.push(job);
                    // The last result stays up until the new one is back.
                    let n = self.bars.len();
                    self.studies[i].inst.out.resize(n);
                    return;
                }
            }
        } else if self.computing(uid) {
            // It's stepped once its run is back.
            let n = self.bars.len();
            self.studies[i].inst.out.resize(n);
            return;
        }
        let links = self.links_for(i);
        let daily = self.daily_for(i);
        let about = self.about_for(i);
        let (bars, sess, tf) = (&self.bars, &self.sessions, self.tf);
        let s = &mut self.studies[i];
        s.inst.set_links(links);
        s.inst.set_real(self.real.clone());
        s.inst.set_daily(daily);
        s.inst.set_about(about);
        s.inst.set_whole_history(self.complete);
        s.inst.set_visible(self.in_view.ran);
        if full {
            s.inst.recompute_with_last(bars, sess, tf, last_forming);
        } else {
            s.inst.update_with_last(bars, sess, tf, last_forming);
        }
        s.inst.set_real(None);
    }

    /// The daily bars study `i` reads, if it does: none in them while this
    /// symbol's are on their way.
    fn daily_for(&self, i: usize) -> Option<opentern_series::study::Daily> {
        self.studies[i].inst.wants_daily()?;
        let have = self.daily.as_ref().filter(|(id, _)| *id == self.symbol.id);
        Some(have.map_or_else(
            || opentern_series::study::Daily {
                bars: Default::default(),
                day: std::sync::Arc::new(|t| t),
            },
            |(_, d)| d.clone(),
        ))
    }

    /// What study `i` is told of the symbol.
    fn about_for(&self, i: usize) -> opentern_series::study::About {
        opentern_series::study::About {
            tick: Some((self.symbol.tick_size, self.symbol.precision())),
            next: self.studies[i].inst.reads_next().then(|| self.next_session()).flatten(),
            trade: self.studies[i].trade,
            ..self.about()
        }
    }

    /// The bars in view its scripts last ran with (`Ctx::visible`).
    pub(crate) fn view_ran(&self) -> Option<(i64, i64)> {
        self.in_view.ran
    }

    /// What a script is told of the chart's bars, wherever it runs on them.
    pub(crate) fn about(&self) -> opentern_series::study::About {
        opentern_series::study::About {
            kind: self.style.kind.for_scripts(),
            adjusted: self
                .adjusts()
                .map(|c| opentern_data::hub::Adjust::id_of(&c.dividends, &c.splits)),
            extended: self.shows_ext(),
            replay: self.replaying(),
            now: self.replay_now(),
            ..Default::default()
        }
    }

    /// While the market is closed: when the next session opens, and its
    /// trading day (00:00 UTC). `None` in a replay, and while extended hours
    /// on the chart still bring bars.
    pub(crate) fn next_session(&self) -> Option<(i64, i64)> {
        use opentern_core::calendar::{self, Market, State};
        let now = jiff::Timestamp::now().as_millisecond();
        let on = match calendar::us_extended(now) {
            // Not every source has bars of the night.
            Some(calendar::Extended::Night) => self.bars.last().is_some_and(|b| calendar::us_night(b.time)),
            e => e.is_some(),
        };
        if self.replaying() || (self.ext && on) {
            return None;
        }
        let m = Market::of(&self.symbol);
        match calendar::state(m, now) {
            State::Closed(Some(open)) => Some((open, trading_day(m, &self.sym_tz, open))),
            _ => None,
        }
    }

    /// The studies `uid` reads (its linked inputs' studies).
    fn reads(&self, i: usize) -> Vec<u64> {
        self.studies[i]
            .inst
            .linked_inputs()
            .into_iter()
            .map(|(_, u, _)| u)
            .collect()
    }

    /// Every study, ordered so each comes after the ones it reads. A loop
    /// (which the Source list never offers) is cut where it closes.
    fn study_order(&self) -> Vec<usize> {
        fn visit(c: &Chart, i: usize, state: &mut [u8], out: &mut Vec<usize>) {
            if state[i] != 0 {
                return;
            }
            state[i] = 1;
            for uid in c.reads(i) {
                if let Some(j) = c.studies.iter().position(|s| s.uid == uid) {
                    visit(c, j, state, out);
                }
            }
            state[i] = 2;
            out.push(i);
        }
        let mut state = vec![0u8; self.studies.len()];
        let mut out = Vec::with_capacity(self.studies.len());
        for i in 0..self.studies.len() {
            visit(self, i, &mut state, &mut out);
        }
        out
    }

    /// The studies that read `uid`, directly or through others.
    pub fn readers_of(&self, uid: u64) -> Vec<u64> {
        let mut found: Vec<u64> = Vec::new();
        let mut todo = vec![uid];
        while let Some(u) = todo.pop() {
            for (i, s) in self.studies.iter().enumerate() {
                if !found.contains(&s.uid) && s.uid != uid && self.reads(i).contains(&u) {
                    found.push(s.uid);
                    todo.push(s.uid);
                }
            }
        }
        found
    }

    /// Runs again, from the first bar, every study that reads `uid` (its
    /// values changed), in order.
    pub fn refresh_readers(&mut self, uid: u64) {
        let readers = self.readers_of(uid);
        if readers.is_empty() {
            return;
        }
        for i in self.study_order() {
            if readers.contains(&self.studies[i].uid) {
                self.run_study(i, true);
            }
        }
    }

    /// The legend's name for a study, a linked source named by the study
    /// and plot it reads ("RSI 14 EMA: EMA").
    pub fn study_title(&self, s: &StudyView, with_inputs: bool) -> String {
        if s.meta().id == "volume" && s.inst.inputs.bool("turnover") {
            // The exchange's own figures, or an estimate where it gives none.
            let exact = self.bars.last().is_some_and(|b| b.quote_volume.is_some());
            let name = if exact {
                crate::i18n::tr("Turnover")
            } else {
                crate::i18n::tr("Turnover (est.)")
            };
            return match self.symbol.currency.as_str() {
                "" => name.to_string(),
                cur => format!("{name} · {cur}"),
            };
        }
        if !with_inputs {
            return s.title(false);
        }
        self.study_title_at(s, opentern_series::study::InputSurface::StatusLine)
    }

    pub fn study_title_at(&self, s: &StudyView, surface: opentern_series::study::InputSurface) -> String {
        let summary = s.inst.inputs.summary_with(s.meta(), surface, |spec, text| {
            if matches!(spec.kind, opentern_series::study::InputKind::Time) {
                let ms = opentern_pine::parse_input_time(text, &self.sym_tz)?;
                let date = jiff::Timestamp::from_millisecond(ms).ok()?.to_zoned(self.tz.clone());
                // Seconds only when it has some, as in the Settings field.
                let pat = if date.second() == 0 {
                    "%Y-%m-%d %H:%M"
                } else {
                    "%Y-%m-%d %H:%M:%S"
                };
                return Some(date.strftime(pat).to_string());
            }
            let (uid, plot) = opentern_series::study::parse_link(text)?;
            Some(match self.studies.iter().find(|x| x.uid == uid) {
                Some(src) => format!(
                    "{}: {}",
                    src.meta().short,
                    src.meta().plots.get(plot).map_or("", |p| p.title)
                ),
                None => "—".into(),
            })
        });
        if summary.is_empty() {
            s.meta().short.to_string()
        } else {
            format!("{} {summary}", s.meta().short)
        }
    }

    /// Swaps a study's instance (a script whose outputs changed shape),
    /// keeping its place and as much of its look as still fits.
    pub fn replace_instance(&mut self, uid: u64, inst: Instance) {
        let Some(i) = self.studies.iter().position(|s| s.uid == uid) else {
            return;
        };
        let s = &mut self.studies[i];
        s.look = s.look.fitted(inst.meta, &inst.inputs);
        let old = std::mem::replace(&mut s.inst, inst);
        self.run_study(i, true);
        self.keep_shown(i, old);
        self.refresh_readers(uid);
    }

    /// While study `i` reruns off the UI thread, what it showed before
    /// stays up (see [`Instance::show_meanwhile`]).
    fn keep_shown(&mut self, i: usize, old: Instance) {
        if self.computing(self.studies[i].uid) {
            self.studies[i].inst.show_meanwhile(old);
        }
    }

    pub fn bars_arc(&self) -> std::sync::Arc<Vec<Bar>> {
        std::sync::Arc::new(self.bars.clone())
    }

    fn add_saved(&mut self, s: &SavedStudy) {
        if ["py:", "pine:", "luau:", "js:", "ts:"]
            .iter()
            .any(|p| s.id.starts_with(p))
        {
            self.pending_scripts.push(s.clone());
            return;
        }
        let Some(meta) = opentern_series::builtins::by_id(&s.id) else {
            return;
        };
        // Its pane, whatever its placement: an overlay moved into a pane
        // stays there.
        let pane = if s.pane != 0 {
            if !self.panes.iter().any(|p| p.id == s.pane) {
                self.panes.push(Pane {
                    id: s.pane,
                    weight: 1.0,
                    scale: PaneScale::default(),
                    log: false,
                });
            }
            Some(s.pane)
        } else {
            None
        };
        self.next_uid = self.next_uid.max(s.pane + 1);
        let uid = self.add_study_as(meta, &s.inputs, s.look.clone(), pane, s.uid);
        if let Some(v) = self.studies.iter_mut().find(|v| v.uid == uid) {
            v.visible = s.visible;
        }
        if s.main {
            self.set_pane(uid, 0);
        }
    }

    /// A new pane at the bottom; its id.
    fn push_pane(&mut self) -> u64 {
        let id = self.new_uid();
        self.panes.push(Pane {
            id,
            weight: 1.0,
            scale: PaneScale::default(),
            log: false,
        });
        id
    }

    /// Puts study `uid` in pane `pane` (0 is the price chart). The pane it
    /// leaves goes once nothing's left in it.
    pub fn set_pane(&mut self, uid: u64, pane: u64) {
        let Some(s) = self.studies.iter_mut().find(|s| s.uid == uid) else {
            return;
        };
        let old = std::mem::replace(&mut s.pane, pane);
        if old == pane {
            return;
        }
        self.drop_empty_pane(old);
        self.touch();
    }

    /// Takes pane `id` away once nothing's left in it: an indicator can
    /// share a compared symbol's pane, and either can go first.
    fn drop_empty_pane(&mut self, id: u64) {
        let waiting = self.pending_scripts.iter().chain(&self.starting);
        if id != 0
            && !self.studies.iter().any(|s| s.pane == id)
            && !self.compares.iter().any(|c| c.pane == id)
            && !waiting.into_iter().any(|s| s.pane == id)
        {
            self.panes.retain(|p| p.id != id);
        }
    }

    /// Where study `uid` can move (Move to, in its menu), top to bottom.
    pub fn moves(&self, uid: u64) -> Vec<MoveTo> {
        let Some(s) = self.studies.iter().find(|s| s.uid == uid) else {
            return Vec::new();
        };
        let Some(k) = self.panes.iter().position(|p| p.id == s.pane) else {
            return Vec::new();
        };
        // Alone in its pane, a new pane would only be that pane again.
        let alone = k > 0
            && self.studies.iter().filter(|o| o.pane == s.pane).count() == 1
            && !self.compares.iter().any(|c| c.pane == s.pane);
        let mut v = Vec::new();
        if k > 0 {
            v.push(MoveTo::Above);
        }
        if k + 1 < self.panes.len() {
            v.push(MoveTo::Below);
        }
        if !alone {
            if k > 0 {
                v.push(MoveTo::NewAbove);
            }
            v.push(MoveTo::NewBelow);
        }
        v
    }

    /// Moves study `uid` to another pane, or a new one beside its own.
    pub fn move_study(&mut self, uid: u64, to: MoveTo) {
        if !self.moves(uid).contains(&to) {
            return;
        }
        let Some(pane) = self.studies.iter().find(|s| s.uid == uid).map(|s| s.pane) else {
            return;
        };
        let Some(k) = self.panes.iter().position(|p| p.id == pane) else {
            return;
        };
        let target = match to {
            MoveTo::Above => self.panes[k - 1].id,
            MoveTo::Below => self.panes[k + 1].id,
            MoveTo::NewAbove | MoveTo::NewBelow => {
                let id = self.new_uid();
                let at = if to == MoveTo::NewAbove { k } else { k + 1 };
                self.panes.insert(
                    at,
                    Pane {
                        id,
                        weight: 1.0,
                        scale: PaneScale::default(),
                        log: false,
                    },
                );
                id
            }
        };
        self.set_pane(uid, target);
    }

    /// Replaces all studies with a template's, scripts that hadn't started
    /// or shown up yet included.
    pub fn apply_study_template(&mut self, t: &StudyTemplate) {
        self.studies.clear();
        self.pending_scripts.clear();
        self.starting.clear();
        self.jobs.clear();
        // The compared symbols' panes stay, below the template's, under ids
        // the template doesn't use (its links name its own).
        let ids = t.panes.iter().map(|p| p.id);
        let ids = ids.chain(t.studies.iter().map(|s| s.uid.max(s.pane)));
        self.next_uid = self.next_uid.max(ids.max().unwrap_or(0) + 1);
        let mut kept = Vec::new();
        for i in 0..self.compares.len() {
            let old = self.compares[i].pane;
            if let Some(p) = self.panes.iter().find(|p| old != 0 && p.id == old).cloned() {
                let id = self.new_uid();
                self.compares[i].pane = id;
                kept.push(Pane { id, ..p });
            }
        }
        self.panes.retain(|p| p.id == 0);
        for p in &t.panes {
            if p.id != 0 {
                self.panes.push(p.clone());
            } else if let Some(main) = self.panes.first_mut() {
                main.weight = p.weight;
            }
        }
        self.panes.extend(kept);
        for s in &t.studies {
            self.add_saved(s);
        }
        // (The template's scripts, still to start, keep theirs.)
        let used: Vec<u64> = self
            .studies
            .iter()
            .map(|s| s.pane)
            .chain(self.pending_scripts.iter().map(|s| s.pane))
            .chain(self.compares.iter().map(|c| c.pane))
            .collect();
        self.panes.retain(|p| p.id == 0 || used.contains(&p.id));
        self.touch();
    }

    pub fn remove_study(&mut self, uid: u64) {
        let Some(i) = self.studies.iter().position(|s| s.uid == uid) else {
            return;
        };
        let pane = self.studies.remove(i).pane;
        self.starting.retain(|s| s.uid != uid);
        self.jobs.retain(|j| j.uid != uid);
        self.crashed.remove(&uid);
        self.drop_empty_pane(pane);
        // Studies that read it go back to their own default source.
        let direct: Vec<(u64, Inputs)> = self
            .studies
            .iter()
            .filter_map(|s| {
                let linked = s.inst.linked_inputs();
                let ids: Vec<&str> = linked
                    .iter()
                    .filter(|(_, u, _)| *u == uid)
                    .map(|(id, ..)| *id)
                    .collect();
                if ids.is_empty() {
                    return None;
                }
                let mut inputs = s.inst.inputs.clone();
                for id in ids {
                    if let Some(spec) = s.meta().input(id) {
                        inputs.set(id, spec.default.clone());
                    }
                }
                Some((s.uid, inputs))
            })
            .collect();
        for (reader, inputs) in direct {
            self.set_inputs(reader, &inputs);
        }
        self.touch();
    }

    /// Takes a study off the chart to put it back in another place (a
    /// script that moved between the price pane and its own): unlike
    /// [`Chart::remove_study`], the studies linked to it keep their links,
    /// as it comes back with the same id.
    pub fn lift_study(&mut self, uid: u64) {
        if let Some(i) = self.studies.iter().position(|s| s.uid == uid) {
            let pane = self.studies.remove(i).pane;
            self.jobs.retain(|j| j.uid != uid);
            self.crashed.remove(&uid);
            self.drop_empty_pane(pane);
        }
    }

    pub fn study_mut(&mut self, uid: u64) -> Option<&mut StudyView> {
        self.studies.iter_mut().find(|s| s.uid == uid)
    }

    /// New inputs for a study: it recomputes from the first bar.
    pub fn set_inputs(&mut self, uid: u64, inputs: &Inputs) {
        if let Some(i) = self.studies.iter().position(|s| s.uid == uid) {
            // Keeps how the study is built (a script's factory, or outputs
            // that come from a Python process).
            let was = self.studies[i].inst.levels();
            let fresh = self.studies[i].inst.with_inputs(inputs);
            let old = std::mem::replace(&mut self.studies[i].inst, fresh);
            self.run_study(i, true);
            self.keep_shown(i, old);
            self.refresh_readers(uid);
            let s = &mut self.studies[i];
            // Levels follow the inputs they're made of, unless they've
            // been set by hand in the Style tab.
            for ((h, was), now) in s.look.hlines.iter_mut().zip(was).zip(s.inst.levels()) {
                if h.value == was.0 && now.0.is_finite() {
                    h.value = now.0;
                }
                if let (Some(a), Some(b)) = (was.1, now.1)
                    && h.color.0 == a
                {
                    h.color.0 = b;
                }
            }
        }
        self.touch();
    }

    /// Re-steps every study on the current bars, with the plots its linked
    /// inputs read as they stand (a feed's bars arrived, without new chart
    /// bars): the forming bar runs again, not the whole history.
    pub(crate) fn update_studies(&mut self) {
        for i in self.study_order() {
            self.run_study(i, false);
        }
    }

    fn recompute_all(&mut self) {
        self.mind_ranges();
        let n = self.bars.len();
        if self.background && self.studies.iter().any(|s| jobs::goes_elsewhere(&s.inst, n)) {
            self.shared = Some((
                std::sync::Arc::new(self.bars.clone()),
                std::sync::Arc::new(self.sessions.clone()),
            ));
        }
        for i in self.study_order() {
            self.run_study(i, true);
        }
        self.shared = None;
    }

    /// Whether study `uid`'s whole-history run is under way, or waits for
    /// the history its dates need.
    pub fn computing(&self, uid: u64) -> bool {
        self.jobs.iter().any(|j| j.uid == uid) || self.studies.iter().any(|s| s.uid == uid && s.waits)
    }

    /// How long study `uid`'s run has been under way, if it is.
    pub fn computing_for(&self, uid: u64) -> Option<std::time::Duration> {
        self.jobs.iter().find(|j| j.uid == uid).map(|j| j.started.elapsed())
    }

    /// Before the scripts rerun on new bars: see [`Instance::realign`].
    /// A strategy's trades count bars, so it starts over rather than move.
    fn realign_pending(&mut self, older: Option<usize>) {
        if !self.background || !jobs::available() {
            return;
        }
        let n = self.bars.len();
        for s in &mut self.studies {
            if jobs::goes_elsewhere(&s.inst, n) {
                let strategy = s.inst.state().and_then(crate::strategy::broker_of).is_some();
                // (One that waits isn't read meanwhile.)
                s.inst.realign(older.filter(|_| !strategy || s.waits), n);
            }
        }
    }

    /// Takes the scripts' runs that are back (every frame). Each is
    /// stepped over the ticks since it started, then the studies that read
    /// it run again. Returns whether any came back.
    pub fn poll_jobs(&mut self) -> bool {
        if self.jobs.is_empty() {
            return false;
        }
        let mut back = Vec::new();
        self.jobs.retain(|j| match j.poll() {
            Some(r) => {
                back.push((j.uid, r, j.bars.clone()));
                false
            }
            None => true,
        });
        if back.is_empty() {
            return false;
        }
        for (uid, result, ran_on) in back {
            let Some(i) = self.studies.iter().position(|s| s.uid == uid) else {
                continue;
            };
            match result {
                // The bars changed under it in a way no newer run caught:
                // a stale result is never shown.
                Ok(_) if !jobs::fits(&ran_on, &self.bars) => self.run_study(i, true),
                Ok(inst) => {
                    self.studies[i].inst = inst;
                    // Over the ticks since it started (none: its forming bar
                    // must not run twice, `varip` counts runs).
                    let inst = &self.studies[i].inst;
                    if *ran_on != self.bars || (inst.runs_elsewhere() && inst.last_is_closed() == self.last_forming()) {
                        self.run_study(i, false);
                    }
                    self.refresh_readers(uid);
                }
                Err(why) => {
                    let n = self.bars.len();
                    self.studies[i].inst.realign(None, n);
                    self.crashed.insert(uid, why);
                }
            }
        }
        self.touch();
        true
    }

    pub fn last_index(&self) -> f64 {
        self.bars.len() as f64 - 1.0
    }

    /// The plot edge is half a bar beyond the last occupied slot.
    pub fn latest_right(&self) -> f64 {
        // Footprints are wide: ten empty ones would be the whole chart.
        let margin = if self.style.kind == style::SeriesKind::Footprint {
            f64::from(self.style.right_margin).min(0.5)
        } else {
            f64::from(self.style.right_margin)
        };
        self.last_index() + 0.5 + margin
    }

    /// The widest a bar zooms to.
    pub fn max_bar_w(&self) -> f32 {
        if self.style.kind == style::SeriesKind::Footprint {
            footprint::MAX_W
        } else {
            80.0
        }
    }

    /// Footprints picked: zoomed in until they can be read. Another type
    /// after them: back to the usual zoom.
    pub fn zoom_for_kind(&mut self, was: style::SeriesKind) {
        let prints = |k| k == style::SeriesKind::Footprint;
        let w = match (prints(was), prints(self.style.kind)) {
            (false, true) if self.view.bar_w < footprint::OPEN_W => footprint::OPEN_W,
            (true, false) if self.view.bar_w > 30.0 => View::default().bar_w,
            _ => return,
        };
        // The newest bar shown stays at the edge.
        let edge = self.view.right.min(self.last_index());
        let newest = self.following();
        self.view.bar_w = w;
        self.view.right = if newest { self.latest_right() } else { edge + 0.5 };
    }

    /// Empty bar slots the chart scrolls to after the newest bar: about
    /// [`FUTURE_DAYS`] of them.
    pub fn future_slots(&self) -> f64 {
        match self.tf.millis() {
            Some(ms) => (FUTURE_DAYS * 86_400_000 / ms.max(1)) as f64,
            None => (FUTURE_DAYS * 12 / 365 / i64::from(self.tf.count.max(1))).max(1) as f64,
        }
    }

    /// The furthest the plot's right edge goes: two years on, or almost a
    /// screen of empty space on a chart `width` points wide, if that's more.
    pub fn max_right(&self, width: f32) -> f64 {
        let screen = f64::from(self.view.max_right_margin(width));
        self.last_index() + 0.5 + screen.max(self.future_slots())
    }

    /// Bar slot `i`'s open time, past the newest bar too: on by the
    /// interval (months by the calendar), as drawings there are placed.
    pub fn slot_time(&self, i: usize) -> Option<i64> {
        let n = self.bars.len();
        if i < n {
            return Some(self.bars[i].time);
        }
        let last = self.bars.last()?.time;
        let ahead = i64::try_from(i - (n - 1)).ok()?;
        match self.tf.millis() {
            Some(ms) => last.checked_add(ahead.checked_mul(ms)?),
            None => {
                let months = ahead.checked_mul(i64::from(self.tf.count.max(1)))?;
                let at = jiff::Timestamp::from_millisecond(last).ok()?.to_zoned(TimeZone::UTC);
                let at = at.checked_add(jiff::Span::new().try_months(months).ok()?).ok()?;
                Some(at.timestamp().as_millisecond())
            }
        }
    }

    /// Where an event of `day` (00:00 UTC of the exchange's date) belongs:
    /// the bar of its day, week or month, and within an intraday day the bar
    /// of the moment `at` (the day's last once it's past the close, its first
    /// when that isn't known). One still to come goes past the newest bar,
    /// where the time axis has its date. `None` before the first bar.
    pub fn event_index(&self, day: i64, at: Option<i64>) -> Option<f64> {
        use opentern_data::resample::{forex_date, to_utc_midnight};
        const DAY: i64 = 86_400_000;
        let intraday = self.tf.is_intraday();
        let evening = opentern_core::calendar::Market::of(&self.symbol).opens_evening();
        // Daily and longer bars are stamped at 00:00 UTC of their date.
        let date = |b: &Bar| match (intraday, evening) {
            (false, _) => b.time - b.time.rem_euclid(DAY),
            (true, true) => forex_date(b.time),
            (true, false) => to_utc_midnight(b.time, &self.sym_tz),
        };
        let n = self.bars.len();
        let next = self.bars.partition_point(|b| date(b) <= day);
        let i = next.checked_sub(1)?;
        if intraday {
            let first = self.bars.partition_point(|b| date(b) < day);
            if first < next {
                let k = at.map_or(first, |t| self.bars.partition_point(|b| b.time <= t).saturating_sub(1));
                return Some(k.clamp(first, i) as f64);
            }
            if next == n {
                // (A day with no moment: its start there.)
                let start = jiff::Timestamp::from_millisecond(day)
                    .ok()
                    .and_then(|t| t.to_zoned(TimeZone::UTC).date().to_zoned(self.sym_tz.clone()).ok())
                    .map(|z| z.timestamp().as_millisecond());
                return self.crosshair_index(at.or(start)?.max(self.bars[i].time));
            }
        } else {
            // Past the newest bar's own week or month: ahead of it.
            if next == n {
                return self.crosshair_index(day);
            }
            let end = match self.tf.millis() {
                Some(ms) => self.bars[i].time + ms,
                // Months follow each other without a gap.
                None => self.bars[next].time,
            };
            if day < end {
                return Some(i as f64);
            }
        }
        // Nothing traded that day (or bricks, which skip days): the next bar.
        use style::SeriesKind::{Kagi, LineBreak, PointFigure, Renko};
        let bricks = matches!(self.style.kind, Renko | LineBreak | Kagi | PointFigure);
        (bricks || date(&self.bars[next]) - day < 7 * DAY).then_some(next as f64)
    }

    /// The bar containing a foreign crosshair time, not the nearest bar.
    /// Months must use calendar slots, especially inside the latest 3M bar.
    pub fn crosshair_index(&self, time: i64) -> Option<f64> {
        let first = self.bars.first()?;
        let last = self.bars.last()?;
        if time >= first.time && time <= last.time {
            return Some(self.bars.partition_point(|b| b.time <= time).saturating_sub(1) as f64);
        }
        let (base, index) = if time < first.time {
            (first.time, 0.0)
        } else {
            (last.time, (self.bars.len() - 1) as f64)
        };
        let offset = match self.tf.millis() {
            Some(step) => (time - base).div_euclid(step.max(1)),
            None => {
                let at = jiff::Timestamp::from_millisecond(time).ok()?.to_zoned(TimeZone::UTC);
                let origin = jiff::Timestamp::from_millisecond(base).ok()?.to_zoned(TimeZone::UTC);
                let months = (i64::from(at.year()) - i64::from(origin.year())) * 12 + i64::from(at.month())
                    - i64::from(origin.month());
                months.div_euclid(i64::from(self.tf.count.max(1)))
            }
        };
        Some(index + offset as f64)
    }

    /// Whether the view shows the latest bar (and should keep following it).
    pub fn following(&self) -> bool {
        self.view.right >= self.last_index()
    }

    /// The newest price on the chart, unless it's replaying the past.
    /// How long ago the newest bar last changed (None before any data).
    pub fn moved_ago(&self) -> Option<std::time::Duration> {
        self.moved.map(|m| m.elapsed())
    }

    /// The last `n` closes as they traded (before Heikin Ashi, Renko and
    /// the like reshape the bars).
    pub fn raw_closes(&self, n: usize) -> Vec<f64> {
        let k = self.raw.len().saturating_sub(n);
        self.raw[k..].iter().map(|b| b.close).collect()
    }

    /// Whether the newest bar can still change: not once its market has
    /// closed on it, nor in a replay (but for a candle it has reached half
    /// of). (A brick goes by the traded bar it's
    /// made from.)
    pub(crate) fn last_forming(&self) -> bool {
        if self.replaying() {
            // One still being built is.
            return self.replay_half().is_some();
        }
        let now = jiff::Timestamp::now().as_millisecond();
        let t = self.raw_time().or(self.bars.last().map(|b| b.time));
        t.is_some_and(|t| crate::strategy::forming_at(&self.symbol, self.tf, t, self.shows_ext(), now))
    }

    /// The time of the last bar as it traded.
    pub fn raw_time(&self) -> Option<i64> {
        self.raw.last().map(|b| b.time)
    }

    pub fn last_price(&self) -> Option<f64> {
        (!self.replaying()).then(|| self.raw.last().map(|b| b.close)).flatten()
    }

    /// Its own bars, as they came from the source; none in a replay.
    pub(crate) fn live_bars(&self) -> &[Bar] {
        if self.replaying() { &[] } else { &self.raw }
    }

    /// How long a live chart's prices have gone without moving while its
    /// market is open, once that's long enough to mention (5 minutes).
    /// Quiet symbols can go that long without a trade, so it's said as a
    /// fact, not an error.
    pub fn stale_for(&self, now_ms: i64) -> Option<std::time::Duration> {
        let quiet = self.moved?.elapsed();
        (self.status == Status::Live
            && !self.replaying()
            && quiet >= STALE_AFTER
            && steadily_open(&self.symbol, now_ms))
        .then_some(quiet)
    }

    /// This symbol's funding rate and next payment, when it's a perpetual.
    pub fn funding_now(&self) -> Option<(f64, i64)> {
        self.funding
            .as_ref()
            .filter(|(id, ..)| *id == self.symbol.id)
            .map(|(_, r, t)| (*r, *t))
    }

    /// Prices Yahoo is known to lack, said under the legend: BSE listings
    /// whose daily history is a single bar (most of them, Nov 2026), and
    /// an Indian special session (Muhurat trading) its bars skip, for a
    /// month after it, when this chart has no bars from it.
    pub fn data_gap(&self, now_ms: i64) -> Option<String> {
        use opentern_core::calendar::{self, Market};
        // Not waiting for `Live`: Yahoo's charts say Loading until the
        // first poll, 30 s after the history is already showing.
        if self.raw.is_empty() {
            return None;
        }
        let exchange = self.symbol.exchange();
        if !matches!(exchange, "NSE" | "BSE") || self.symbol.kind != opentern_core::AssetKind::Stock {
            return None;
        }
        if exchange == "BSE" && !self.tf.is_intraday() && self.raw.len() <= 2 {
            return Some(msg!(
                "Yahoo has no daily history for this BSE listing. NSE:{} has it.",
                self.symbol.ticker()
            ));
        }
        if !(self.tf.is_intraday() || self.tf.unit == opentern_core::Unit::Day) {
            return None;
        }
        let first = self.raw.first()?.time;
        let (day, open, close) = calendar::special_sessions(Market::India)
            .into_iter()
            .rfind(|(_, open, _)| *open <= now_ms)
            .filter(|(_, open, _)| now_ms - open < 30 * 86_400_000 && *open >= first)?;
        let midnight = crate::chart::utc_midnight(day);
        let has = if self.tf.is_intraday() {
            self.raw.iter().any(|b| b.time >= open && b.time < close)
        } else {
            self.raw.iter().any(|b| b.time == midnight)
        };
        if has {
            return None;
        }
        let name = calendar::special(Market::India, day).map_or(nt!("A special session"), |s| s.2);
        Some(msg!(
            "Yahoo's prices skip {name} on {}: it isn't on this chart.",
            day.strftime("%-d %b %Y")
        ))
    }

    /// Applies a data event meant for this chart.
    #[cfg(test)]
    pub fn apply(&mut self, e: Event) {
        self.apply_deferred(e);
        self.settle();
    }

    /// [`Chart::apply`], leaving the studies' step for ticks to
    /// [`Chart::settle`]: a batch of ticks steps them once, on the newest.
    pub fn apply_deferred(&mut self, e: Event) {
        self.fresh.hear(&e);
        let newest = match &e {
            Event::Bars { bars, .. } => bars.last(),
            Event::Tick { bar, .. } => Some(bar),
            _ => None,
        };
        if let Some(b) = newest
            && self
                .newest
                .is_none_or(|n| b.time > n.time || (b.time == n.time && *b != n))
        {
            self.newest = Some(*b);
            self.moved = Some(std::time::Instant::now());
            // Hyperliquid's price step follows the price.
            self.symbol.retick(b.close);
        }
        if self.replay_absorb(&e) {
            return;
        }
        if matches!(e, Event::Bars { .. } | Event::Tick { .. }) {
            self.data_version += 1;
        }
        match e {
            Event::Bars { bars, complete, .. } => self.replace_bars(bars, complete),
            Event::Tick { bar, .. } => self.tick_bars(bar),
            Event::Status { status, .. } => self.status = status,
            Event::Lot { min_qty, .. } => {
                self.symbol.min_qty = min_qty;
                self.touch();
            }
            Event::Corporate { corporate, .. } => {
                self.corporate = Some(corporate);
                if self.adj {
                    self.rebuild();
                }
            }
            _ => {}
        }
    }

    /// The view on its place once other bars took `old`'s: as far from the
    /// newest one as it was while that's in view (someone may have just
    /// scrolled there: issue #181), else with the same bar at the right edge.
    /// (Counted in the bars shown: a Renko chart gets fewer or more bricks
    /// than bars.) The newest bars at the usual margin when there were none.
    fn keep_place(&mut self, old: &[Bar]) {
        let Some(newest) = old.len().checked_sub(1) else {
            self.view.right = self.latest_right();
            return;
        };
        if self.view.right >= newest as f64 {
            self.view.right += self.last_index() - newest as f64;
            return;
        }
        let edge = old[self.view.right.max(0.0) as usize].time;
        let at = |bars: &[Bar]| bars.partition_point(|b| b.time < edge) as f64;
        self.view.right += at(&self.bars) - at(old);
    }

    fn replace_bars(&mut self, bars: Vec<Bar>, complete: bool) {
        let was_empty = self.bars.is_empty();
        self.raw = bars;
        self.rebuild_due = false;
        let shown = self.display();
        let old = std::mem::replace(&mut self.bars, shown);
        self.complete = complete;
        self.asked_more = false;
        self.sessions = self.day_starts(&self.bars);
        // Scripts rerun off the UI thread: what they showed stays in line
        // with the bars until then.
        let older = old.first().and_then(|o| {
            let k = self.bars.iter().position(|b| b.time == o.time)?;
            jobs::fits(&old, &self.bars[k..]).then_some(k)
        });
        self.realign_pending(older);
        self.recompute_all();
        let saved = if was_empty { self.pending_view.take() } else { None };
        if let Some(v) = saved {
            // Back as it was left: its zoom, and the same time at the right
            // edge (or the newest bar, if it was following).
            self.view.bar_w = v.bar_w.clamp(0.4, self.max_bar_w());
            self.view.right = match (v.right_time, v.ahead) {
                (Some(t), _) => crate::multi::index_at(&self.bars, self.step(), t),
                (None, Some(ahead)) if ahead.is_finite() => self.last_index() + ahead.max(0.0),
                _ => self.latest_right(),
            };
        } else {
            self.keep_place(&old);
        }
    }

    fn tick(&mut self, bar: Bar) {
        self.tick_bars(bar);
        self.settle();
    }

    /// The bars drawn this frame, first to last. Returns whether a script
    /// that only looks at those has to run again once they stay put.
    pub fn saw_bars(&mut self, first: usize, last: usize) -> bool {
        let (Some(a), Some(b)) = (self.bars.get(first), self.bars.get(last)) else {
            return false;
        };
        // With the newest bar in view, the next one will be too.
        let right = if last + 1 == self.bars.len() { i64::MAX } else { b.time };
        let now = Some((a.time, right));
        if self.in_view.now != now {
            self.in_view.now = now;
            self.in_view.since = Some(std::time::Instant::now());
        }
        self.in_view.ran != now && !self.view_readers().is_empty()
    }

    /// The scripts that look at the bars in view (`chart.left_visible_bar_time`).
    fn view_readers(&self) -> Vec<u64> {
        self.studies
            .iter()
            .filter(|s| {
                s.inst
                    .latest_state()
                    .and_then(|a| a.downcast_ref::<opentern_pine::PineStudy>())
                    .is_some_and(|p| p.reads_view())
            })
            .map(|s| s.uid)
            .collect()
    }

    /// Runs those scripts again after a scroll or zoom.
    fn rerun_view_readers(&mut self) {
        if self.in_view.ran == self.in_view.now || self.in_view.since.is_none_or(|t| t.elapsed() < VIEW_RESTS) {
            return;
        }
        self.in_view.ran = self.in_view.now;
        let mut due = Vec::new();
        for uid in self.view_readers() {
            due.push(uid);
            due.extend(self.readers_of(uid));
        }
        for i in self.study_order() {
            if due.contains(&self.studies[i].uid) {
                self.run_study(i, true);
            }
        }
        if !due.is_empty() {
            self.touch();
        }
    }

    /// Steps the studies over the ticks that came since they last were.
    pub fn settle(&mut self) {
        if std::mem::take(&mut self.rebuild_due) {
            self.rebuild_with(true);
        }
        self.rerun_view_readers();
        if std::mem::take(&mut self.studies_due) {
            for i in self.study_order() {
                self.run_study(i, false);
            }
            return;
        }
        // A script waiting for its bar to close runs once it has,
        // even with no tick to bring it (the clock passed the bar's end).
        let waiting: Vec<u64> = self
            .studies
            .iter()
            .filter(|s| {
                s.inst.runs_elsewhere()
                    && !s.inst.last_is_closed()
                    && !self.computing(s.uid)
                    && !self.crashed.contains_key(&s.uid)
            })
            .map(|s| s.uid)
            .collect();
        if waiting.is_empty() || self.bars.is_empty() || self.last_forming() {
            return;
        }
        let mut due = Vec::new();
        for uid in waiting {
            due.push(uid);
            due.extend(self.readers_of(uid));
        }
        for i in self.study_order() {
            if due.contains(&self.studies[i].uid) {
                self.run_study(i, false);
            }
        }
        self.touch();
    }

    /// A tick into the bars; the studies are stepped by `settle`.
    fn tick_bars(&mut self, bar: Bar) {
        let following = self.following();
        match self.raw.last_mut() {
            Some(last) if last.time == bar.time => *last = bar,
            Some(last) if last.time > bar.time => return,
            _ => self.raw.push(bar),
        }
        // The newest bar is never scaled (no dividend comes after it), but
        // for the days of a longer one before a dividend inside it.
        let bar = if self.adjusts_by_days() {
            self.adjust(&[bar])[0]
        } else {
            bar
        };
        let bar = match self.style.transform(&[]) {
            style::Transform::None => bar,
            style::Transform::HeikinAshi => {
                // The traded bars follow too (only this chart holds them
                // between runs, so this copies nothing).
                if let Some(real) = &mut self.real {
                    let real = std::sync::Arc::make_mut(real);
                    match real.last_mut() {
                        Some(last) if last.time == bar.time => *last = bar,
                        _ => real.push(bar),
                    }
                }
                let n = self.bars.len();
                let prev = match self.bars.last() {
                    Some(l) if l.time == bar.time => n.checked_sub(2).map(|i| self.bars[i]),
                    l => l.copied(),
                };
                transform::ha_bar(prev.as_ref(), &bar)
            }
            // Bricks, lines and columns: built again from all the bars,
            // once for the whole batch (`settle`): a backlog of ticks used
            // to rebuild them once per tick.
            _ => {
                self.rebuild_due = true;
                return;
            }
        };
        match self.bars.last_mut() {
            Some(last) if last.time == bar.time => *last = bar,
            Some(last) if last.time > bar.time => return,
            _ => {
                self.bars.push(bar);
                let new_session = match self.bars.len() {
                    1 => true,
                    n => {
                        let day = |t: i64| {
                            jiff::Timestamp::from_millisecond(t)
                                .map(|x| x.to_zoned(self.sym_tz.clone()).date())
                                .ok()
                        };
                        !self.tf.is_intraday() || day(self.bars[n - 2].time) != day(bar.time)
                    }
                };
                self.sessions.push(new_session);
                if following {
                    self.view.right += 1.0;
                }
            }
        }
        self.studies_due = true;
    }

    /// The bars to show: raw (or adjusted for dividends), then changed by
    /// the chart type (Heikin Ashi, Renko, …).
    fn display(&mut self) -> Vec<Bar> {
        let base = self.adjusted();
        self.built_for = self.style.transform_key();
        let tr = self.style.transform(&base);
        self.brick = match tr {
            style::Transform::Renko(b) | style::Transform::Kagi(b) | style::Transform::PointFigure(b, _) => b,
            _ => 0.0,
        };
        self.real = matches!(tr, style::Transform::HeikinAshi).then(|| std::sync::Arc::new(base.clone()));
        match tr {
            style::Transform::None => base,
            style::Transform::HeikinAshi => transform::heikin_ashi(&base),
            style::Transform::Renko(b) => transform::renko(&base, b),
            style::Transform::LineBreak(n) => transform::line_break(&base, n),
            style::Transform::Kagi(b) => transform::kagi(&base, b),
            style::Transform::PointFigure(b, r) => transform::point_figure(&base, b, r),
        }
    }

    /// Builds the shown bars again from the raw ones (chart type or ADJ
    /// changed) and recomputes the studies.
    pub fn rebuild(&mut self) {
        self.rebuild_with(false);
    }

    /// [`Chart::rebuild`]; for a `tick` that left every closed bar as it
    /// was (a brick still forming), the studies only step over the new end.
    fn rebuild_with(&mut self, tick: bool) {
        self.rebuild_due = false;
        let shown = self.display();
        let old = std::mem::replace(&mut self.bars, shown);
        self.sessions = self.day_starts(&self.bars);
        if tick && !old.is_empty() && jobs::fits(&old, &self.bars) {
            self.studies_due = true;
        } else {
            self.realign_pending(None);
            self.recompute_all();
        }
        self.data_version += 1;
        self.keep_place(&old);
    }

    /// Rebuilds when the chart type's transform changed (after a style edit).
    pub fn style_changed(&mut self) {
        if self.style.transform_key() != self.built_for {
            self.rebuild();
        }
    }

    /// The dividends its bars are adjusted for, when ADJ is on and there
    /// are any.
    fn adjusts(&self) -> Option<&opentern_data::yahoo::Corporate> {
        self.corporate.as_ref().filter(|c| self.adj && !c.dividends.is_empty())
    }

    /// The bars to show: raw, or adjusted for dividends.
    fn adjusted(&self) -> Vec<Bar> {
        self.adjust(&self.raw)
    }

    /// Some of its bars, adjusted for dividends when they are. Bars longer
    /// than a day need the days for one inside them; scaled whole until
    /// those are in (`App::lend_daily`).
    fn adjust(&self, bars: &[Bar]) -> Vec<Bar> {
        use opentern_data::yahoo::{dividend_adjust, dividend_adjust_by_days};
        let Some(c) = self.adjusts() else { return bars.to_vec() };
        match self.daily.as_ref().filter(|(id, _)| *id == self.symbol.id) {
            Some((_, d)) if self.adjusts_by_days() => {
                // (In a replay, the days it has reached.)
                let known = self.replay_now().map_or(d.bars.len(), |now| {
                    let day = Timeframe::new(1, opentern_core::Unit::Day);
                    let over = |b: &Bar| crate::strategy::bar_end(&self.symbol, day, b.time, false) <= now;
                    d.bars.partition_point(over)
                });
                dividend_adjust_by_days(&self.symbol, bars, self.tf, &d.bars[..known], &c.dividends, &c.splits)
            }
            _ => dividend_adjust(bars, &c.dividends, &self.sym_tz),
        }
    }

    /// Whether ADJ needs the symbol's days: its bars are longer.
    pub(crate) fn adjusts_by_days(&self) -> bool {
        let day = self.tf.unit == opentern_core::Unit::Day && self.tf.count <= 1;
        !self.tf.is_intraday() && !day && self.adjusts().is_some()
    }

    /// The newest dividend its bars reach, when `adjusts_by_days`.
    pub(crate) fn newest_dividend(&self) -> Option<i64> {
        let c = self.adjusts().filter(|_| self.adjusts_by_days())?;
        c.dividends.last().map(|d| d.0)
    }

    /// The symbol's days came in, or moved on.
    pub(crate) fn days_came(&mut self, had: Option<&[Bar]>) {
        if !self.adjusts_by_days() {
            return;
        }
        let now = self.daily.as_ref().map_or(&[][..], |(_, d)| &d.bars[..]);
        let ends = |b: &[Bar]| (b.first().map(|b| b.time), b.last().map(|b| b.time));
        if had.is_none_or(|h| ends(h) != ends(now)) {
            self.rebuild();
            self.touch();
        } else if !self.replaying()
            && let Some(last) = self.raw.last().copied()
        {
            self.tick(last);
        }
    }

    /// How to fetch bars that go with this chart's, as a script on it asks.
    /// None when it asks for ones adjusted for other dividends than the
    /// chart has now.
    pub(crate) fn like(&self, cut: opentern_pine::Cut) -> Option<opentern_data::hub::Like> {
        let adjust = match cut.adjusted {
            None => None,
            Some(id) => {
                let c = self.adjusts()?;
                let a = opentern_data::hub::Adjust {
                    dividends: c.dividends.clone(),
                    splits: c.splits.clone(),
                };
                Some(std::sync::Arc::new(a)).filter(|a| a.id() == id)
            }
        };
        (adjust.is_some() == cut.adjusted.is_some()).then_some(opentern_data::hub::Like {
            ext: cut.extended,
            adjust,
        })
    }

    /// Which of `bars` open a trading day (US stocks: with their night).
    pub(crate) fn day_starts(&self, bars: &[Bar]) -> Vec<bool> {
        let market = opentern_core::calendar::Market::of(&self.symbol);
        opentern_series::study::sessions_from(bars, self.tf, &self.sym_tz, market)
    }

    /// Whether EXT applies here: a US stock or fund, intraday.
    pub fn can_ext(&self) -> bool {
        self.tf.is_intraday()
            && opentern_core::calendar::Market::of(&self.symbol) == opentern_core::calendar::Market::Us
    }

    /// Whether pre- and after-hours bars are shown (and shaded).
    pub fn shows_ext(&self) -> bool {
        self.ext && self.can_ext()
    }

    /// The extended-hours price while those hours are on (an old one from
    /// earlier hours is dropped).
    pub fn extended_now(&self) -> Option<opentern_data::yahoo::Ext> {
        if let Some(session) = self.still_session {
            let us = opentern_core::calendar::has_extended_hours(&self.symbol);
            let base = self.bars.last()?.close;
            return (us && !self.replaying()).then_some(opentern_data::yahoo::Ext {
                session,
                price: base * 1.004,
                base,
                at: jiff::Timestamp::now().as_millisecond(),
            });
        }
        let e = self.extended?;
        (e.fresh(jiff::Timestamp::now().as_millisecond()) && !self.replaying()).then_some(e)
    }

    /// The extended-hours price the bars don't show: with EXT off, and with
    /// it on overnight, where the source has no bars of the night (Yahoo) or
    /// has them late (Alpaca's free plan).
    pub fn extended_beside(&self) -> Option<opentern_data::yahoo::Ext> {
        let e = self.extended_now()?;
        let now = jiff::Timestamp::now().as_millisecond();
        let left_out = match self.still_session {
            Some(s) => s.is_night(),
            None => leaves_out(&e, self.raw_time(), self.tf, now),
        };
        let shown = self.shows_ext() && !left_out;
        (!shown).then_some(e)
    }

    /// Which extended hours are on for this stock now: at night even while
    /// nobody has traded it.
    pub fn extended_session(&self) -> Option<opentern_core::calendar::Extended> {
        use opentern_core::calendar;
        let now = jiff::Timestamp::now().as_millisecond();
        let night = || {
            (!self.replaying() && calendar::has_extended_hours(&self.symbol) && calendar::us_night(now))
                .then_some(calendar::Extended::Night)
        };
        match self.still_session {
            Some(_) => self.extended_now().map(|e| e.session),
            None => self.extended_now().map(|e| e.session).or_else(night),
        }
    }

    /// Turns dividend adjustment on or off.
    pub fn set_adj(&mut self, on: bool) {
        if self.adj == on {
            return;
        }
        self.adj = on;
        self.rebuild();
        self.touch();
    }

    /// True once per approach to the start of loaded history.
    pub fn wants_more(&mut self, first_visible: f64) -> bool {
        if self.complete || self.asked_more || self.bars.is_empty() || self.replaying() {
            return false;
        }
        if first_visible < 50.0 {
            self.asked_more = true;
            return true;
        }
        false
    }

    /// Decimals for prices on this chart.
    pub fn precision(&self) -> usize {
        self.style
            .precision
            .map(|p| p as usize)
            .unwrap_or_else(|| self.symbol.precision())
    }

    /// Someone moved the chart: a range it was still being fitted to while
    /// its bars load mustn't take it back.
    pub fn moved_by_hand(&mut self) {
        self.fit_days = None;
        self.landing = None;
    }

    /// Fits `fit_days` of history to `width` pixels, once there are bars.
    /// Applied on every frame while the bars are still loading (cached ones
    /// show first, the network's follow), so the view never shows the new
    /// bars at the old zoom and then jumps; settled when loading is `done`.
    pub fn fit_range(&mut self, width: f32, done: bool) {
        let (Some(days), Some(last)) = (self.fit_days, self.bars.last()) else {
            return;
        };
        let from = match days {
            -1 => i64::MIN,
            0 => {
                let z = jiff::Timestamp::now().to_zoned(TimeZone::UTC);
                jiff::civil::date(z.year(), 1, 1)
                    .to_zoned(TimeZone::UTC)
                    .map(|d| d.timestamp().as_millisecond())
                    .unwrap_or(i64::MIN)
            }
            d => last.time - d * 86_400_000,
        };
        let count = self.bars.iter().filter(|b| b.time >= from).count().max(10) as f32;
        self.view.bar_w = (width / (count + self.style.right_margin as f32)).clamp(0.4, 80.0);
        self.view.right = self.latest_right();
        for p in &mut self.panes {
            p.scale.auto = true;
        }
        if done {
            self.fit_days = None;
        }
    }

    pub fn next_drawing_id(&self) -> u64 {
        self.drawings.iter().map(|d| d.id).max().unwrap_or(0) + 1
    }

    /// Remembers the drawings as they are, before a change (for undo).
    pub fn push_undo(&mut self) {
        self.push_step(Step::Drawings(self.drawings.clone()));
    }

    /// Remembers a price alert's price before it's moved on the chart, so
    /// undo puts it back (`App::undo_step` does, the alerts being the app's).
    pub fn push_alert_undo(&mut self, back: AlertMove) {
        self.push_step(Step::AlertPrice(back));
    }

    fn push_step(&mut self, step: Step) {
        self.undo.push(step);
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// One step back. Drawings are put back here; an alert's price is
    /// handed to the app, which sets it and calls `kept_alert` with the
    /// price it replaced, for redo.
    pub fn undo(&mut self) -> Option<Undone> {
        if let Some(Step::Symbol(c)) = self.undo.last() {
            return Some(Undone::Symbol(c.change));
        }
        match self.undo.pop()? {
            Step::Drawings(prev) => {
                self.redo
                    .push(Step::Drawings(std::mem::replace(&mut self.drawings, prev)));
                self.drawings_changed += 1;
                Some(Undone::Drawings)
            }
            Step::AlertPrice(m) => Some(Undone::AlertPrice(m)),
            Step::Symbol(c) => Some(Undone::Symbol(c.change)),
        }
    }

    /// One step forward again, the same way as `undo`.
    pub fn redo(&mut self) -> Option<Undone> {
        if let Some(Step::Symbol(c)) = self.redo.last() {
            return Some(Undone::Symbol(c.change));
        }
        match self.redo.pop()? {
            Step::Drawings(next) => {
                self.undo
                    .push(Step::Drawings(std::mem::replace(&mut self.drawings, next)));
                self.drawings_changed += 1;
                Some(Undone::Drawings)
            }
            Step::AlertPrice(m) => Some(Undone::AlertPrice(m)),
            Step::Symbol(c) => Some(Undone::Symbol(c.change)),
        }
    }

    /// After the app undid (`to_redo`) or redid an alert move: the price it
    /// replaced, so the other direction can put it back.
    pub fn kept_alert(&mut self, to_redo: bool, back: AlertMove) {
        let step = Step::AlertPrice(back);
        if to_redo {
            self.redo.push(step);
        } else {
            self.undo.push(step);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Shows `list` instead (another chart on the symbol changed them, or
    /// the symbol did). Steps on the drawings that were here are gone;
    /// symbol changes and what lies beyond them stay.
    pub fn set_drawings(&mut self, list: Vec<draw::Drawing>) {
        if self.drawings != list {
            self.drawings = list;
            self.forget_drawing_steps();
        }
    }

    fn forget_drawing_steps(&mut self) {
        for steps in [&mut self.undo, &mut self.redo] {
            let here = steps
                .iter()
                .rposition(|s| matches!(s, Step::Symbol(_)))
                .map_or(0, |k| k + 1);
            let mut k = 0;
            steps.retain(|s| {
                k += 1;
                k <= here || !matches!(s, Step::Drawings(_))
            });
        }
    }

    /// Takes the undo and redo steps out while the symbol changes (they'd
    /// be about another symbol's drawings otherwise).
    pub fn take_history(&mut self) -> History {
        History {
            undo: std::mem::take(&mut self.undo),
            redo: std::mem::take(&mut self.redo),
        }
    }

    /// The user changed the symbol from `symbol`, whose drawings were
    /// `left`: its history comes back with that as its last step.
    pub fn changed_symbol(&mut self, history: History, change: u64, symbol: Symbol, left: Vec<draw::Drawing>) {
        self.undo = history.undo;
        self.push_step(Step::Symbol(Box::new(Crossing {
            change,
            symbol,
            left,
            aside: Vec::new(),
            at: std::time::Instant::now(),
        })));
    }

    /// When the last thing there is to undo is a symbol change: when it was
    /// made.
    pub fn symbol_changed_at(&self) -> Option<std::time::Instant> {
        match self.undo.last()? {
            Step::Symbol(c) => Some(c.at),
            _ => None,
        }
    }

    /// Going back over symbol change `change` (or forward again): its step
    /// and the history without it, for `crossed` once the other symbol is
    /// open. None when this chart isn't on the side to cross from: it
    /// didn't change then, or has changed since.
    pub fn cross(&mut self, back: bool, change: u64) -> Option<(Crossing, History)> {
        let steps = if back { &mut self.undo } else { &mut self.redo };
        let k = steps.iter().rposition(|s| matches!(s, Step::Symbol(_)))?;
        if !matches!(&steps[k], Step::Symbol(c) if c.change == change) {
            return None;
        }
        // Another chart was undone: what was done here since waits on this
        // side of the change, for when it comes back.
        let over = steps.split_off(k + 1);
        let Some(Step::Symbol(c)) = steps.pop() else {
            return None;
        };
        let mut c = *c;
        let here = Crossing {
            change,
            symbol: self.symbol.clone(),
            left: self.drawings.clone(),
            aside: over,
            at: c.at,
        };
        let mut h = self.take_history();
        let other = if back { &mut h.redo } else { &mut h.undo };
        other.push(Step::Symbol(Box::new(here)));
        other.append(&mut c.aside);
        Some((c, h))
    }

    /// The symbol `cross` went to is open, with its drawings.
    pub fn crossed(&mut self, c: Crossing, h: History) {
        (self.undo, self.redo) = (h.undo, h.redo);
        // Changed meanwhile (another chart, another workspace): the steps
        // on them would bring back something else.
        if self.drawings != c.left {
            self.forget_drawing_steps();
        }
    }

    /// Scrolls to the latest bar and puts every scale back on auto.
    pub fn reset_view(&mut self) {
        self.view.right = self.latest_right();
        self.view.bar_w = 8.0;
        for p in &mut self.panes {
            p.scale.auto = true;
        }
    }
}

#[cfg(test)]
mod clip_tests;
#[cfg(test)]
mod move_tests;
#[cfg(test)]
mod pick_tests;
#[cfg(test)]
mod replay_tests;
#[cfg(test)]
mod scale_tests;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod shows_tests;
#[cfg(test)]
mod text_tests;
#[cfg(test)]
mod undo_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use opentern_series::builtins::by_id;

    /// `barstate.isconfirmed` is true on the last candle once its market has
    /// closed on it, as on TradingView, and not while it can still change.
    #[test]
    fn the_last_candle_of_a_closed_market_is_confirmed() {
        let src = "//@version=6\nindicator(\"C\")\nplot(barstate.isconfirmed ? 1 : 0)\nplot(barstate.ishistory ? 1 : 0)\nplot(barstate.islast ? 1 : 0)";
        let script = opentern_pine::compile(src, "c.pine", Default::default()).unwrap();
        let now = jiff::Timestamp::now().as_millisecond();
        let hour = 3_600_000;
        let last = |id: &str, tf: &str, newest: i64| {
            let mut c = Chart::new(1, Symbol::bare(id), Timeframe::parse(tf).unwrap());
            let step = c.tf.millis().unwrap();
            let bars = (0..5).map(|i| Bar {
                time: newest - (4 - i) * step,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                quote_volume: None,
                volume: 1.0,
            });
            c.apply(Event::Bars {
                chart: 1,
                bars: bars.collect(),
                complete: true,
            });
            let inst = Instance::with_factory(script.meta(), &script.meta().default_inputs(), script.factory());
            let look = StudyLook::defaults(inst.meta);
            c.add_instance(inst, look, None, true);
            let plots = &c.studies[0].inst.out.plots;
            [0, 1, 2].map(|k| *plots[k].last().unwrap())
        };
        // A week long over, and an hour of a market that never closes.
        assert_eq!(last("CME_MINI:ES1!", "1W", 1_765_152_000_000), [1.0, 1.0, 1.0]);
        assert_eq!(
            last("BINANCE:BTCUSDT", "1h", now.div_euclid(hour) * hour),
            [0.0, 0.0, 1.0]
        );
    }

    /// Issue #165: an earnings, dividend or rollover mark sits on the bar
    /// of its day, week or month, and within a day on its moment's.
    #[test]
    fn events_sit_on_their_own_bar() {
        let stamp = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let day = |s: &str| stamp(&format!("{s}T00:00:00Z"));
        let chart = |id: &str, tf: &str, opens: &[&str]| {
            let list = opentern_core::starter_watchlist();
            let mut sym = list.iter().find(|s| s.id == "NASDAQ:AAPL").unwrap().clone();
            if id != sym.id {
                sym = opentern_core::futures().into_iter().find(|s| s.id == id).unwrap();
            }
            let mut c = Chart::new(1, sym, Timeframe::parse(tf).unwrap());
            let bar = |time| Bar {
                time,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 1.0,
                quote_volume: None,
            };
            c.bars = opens.iter().map(|s| bar(stamp(s))).collect();
            c
        };
        let aapl = "NASDAQ:AAPL";
        // Daily: its own day (a US bar used to count as the day before).
        let d = ["2026-11-03T00:00:00Z", "2026-11-04T00:00:00Z", "2026-11-06T00:00:00Z"];
        let c = chart(aapl, "1D", &d);
        assert_eq!(c.event_index(day("2026-11-04"), None), Some(1.0));
        // No bar that day: the next one. Before the history: nowhere.
        assert_eq!(c.event_index(day("2026-11-05"), None), Some(2.0));
        assert_eq!(c.event_index(day("2026-11-02"), None), None);
        assert_eq!(c.event_index(day("2026-11-09"), None), Some(5.0));
        // Weekly and monthly: the bar the day is in, the newest too.
        let c = chart(aapl, "1W", &["2026-10-26T00:00:00Z", "2026-11-02T00:00:00Z"]);
        assert_eq!(c.event_index(day("2026-10-28"), None), Some(0.0));
        assert_eq!(c.event_index(day("2026-11-04"), None), Some(1.0));
        assert_eq!(c.event_index(day("2026-11-09"), None), Some(2.0));
        let m = ["2026-10-01T00:00:00Z", "2026-11-01T00:00:00Z", "2026-12-01T00:00:00Z"];
        let c = chart(aapl, "1M", &m);
        assert_eq!(c.event_index(day("2026-10-05"), None), Some(0.0));
        assert_eq!(c.event_index(day("2026-12-30"), None), Some(2.0));
        // Ahead: February is two months on, not 60 (the report's picture).
        assert_eq!(c.event_index(day("2027-02-03"), None), Some(4.0));
        // Within the day, regular hours: before the open is the first bar,
        // after the close the last.
        let h = [
            "2026-11-03T20:30:00Z",
            "2026-11-04T14:30:00Z",
            "2026-11-04T15:30:00Z",
            "2026-11-04T20:30:00Z",
            "2026-11-05T14:30:00Z",
        ];
        let c = chart(aapl, "1h", &h);
        let nov4 = day("2026-11-04");
        for (at, i) in [("11:32", 1.0), ("15:40", 2.0), ("21:03", 3.0)] {
            let at = stamp(&format!("2026-11-04T{at}:00Z"));
            assert_eq!(c.event_index(nov4, Some(at)), Some(i));
        }
        assert_eq!(c.event_index(nov4, None), Some(1.0));
        // With extended hours, the bar it came out in.
        let c = chart(
            aapl,
            "1h",
            &["2026-11-04T20:00:00Z", "2026-11-04T21:00:00Z", "2026-11-04T22:00:00Z"],
        );
        assert_eq!(c.event_index(nov4, Some(stamp("2026-11-04T21:03:00Z"))), Some(1.0));
        // A future's Monday opens on Sunday evening.
        let e = ["2026-12-18T21:00:00Z", "2026-12-20T23:00:00Z", "2026-12-21T00:00:00Z"];
        let c = chart(opentern_core::ES_FUTURES, "1h", &e);
        assert_eq!(c.event_index(day("2026-12-21"), None), Some(1.0));
    }

    /// A scale set by hand, on a new interval's first bars: the price chart
    /// keeps its range, or moves it to the prices when they're all outside;
    /// an indicator of another size is fitted again (issue #158).
    #[test]
    fn a_kept_scale_settles_on_the_new_bars() {
        let kept = |lo: f64, hi: f64| PaneScale {
            auto: false,
            lo,
            hi,
            kept: true,
            fit: false,
        };
        let settled = |mut s: PaneScale, main: bool, log: bool, lo: f64, hi: f64| {
            s.settle(main, log, lo, hi);
            assert!(!s.kept);
            assert!(!s.auto, "off stays off");
            (s.fit, s.lo, s.hi)
        };
        assert_eq!(
            settled(kept(90.0, 110.0), true, false, 50.0, 100.0),
            (false, 90.0, 110.0)
        );
        assert_eq!(
            settled(kept(10.0, 30.0), true, false, 90.0, 110.0),
            (false, 90.0, 110.0)
        );
        let (fit, lo, hi) = settled(kept(1.0, 4.0), true, true, 100.0, 100.0);
        assert!(
            !fit && (lo - 50.0).abs() < 1e-9 && (hi - 200.0).abs() < 1e-9,
            "{lo} {hi}"
        );
        assert!(!settled(kept(20.0, 80.0), false, false, 35.0, 60.0).0, "an RSI's stays");
        assert!(
            settled(kept(0.0, 1_000.0), false, false, 0.0, 2e6).0,
            "volume's doesn't"
        );
        // Not before there's anything on screen.
        let mut s = kept(1.0, 2.0);
        s.settle(true, false, f64::INFINITY, f64::NEG_INFINITY);
        assert!(s.kept);
    }

    fn bars(n: usize, start: i64) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let x = (start + i as i64) as f64;
                let c = 100.0 + (x * 0.1).sin() * 5.0;
                Bar {
                    time: (start + i as i64) * 3_600_000,
                    open: c - 0.5,
                    high: c + 1.0,
                    low: c - 1.0,
                    close: c,
                    quote_volume: None,
                    volume: 10.0,
                }
            })
            .collect()
    }

    fn chart() -> Chart {
        let sym = opentern_core::starter_watchlist().remove(0);
        Chart::new(1, sym, Timeframe::parse("1h").unwrap())
    }

    /// An indicator moved into a compared symbol's pane: whichever goes
    /// first, the other stays on screen.
    #[test]
    fn an_indicator_and_a_compared_symbol_can_share_a_pane() {
        let shared = || {
            let mut c = chart();
            let eth = opentern_core::starter_watchlist().remove(1);
            let k = c.add_compare(eth, CompareMode::Pane);
            let m = by_id("rsi").unwrap();
            let rsi = c.add_study(m, &m.default_inputs(), StudyLook::defaults(m), None);
            c.move_study(rsi, MoveTo::Above);
            let pane = c.compares[k].pane;
            assert_eq!(c.studies[0].pane, pane, "in the compared symbol's pane");
            assert_eq!(c.panes.len(), 2);
            assert!(c.moves(rsi).contains(&MoveTo::NewBelow), "it can have its own again");
            (c, rsi, pane)
        };
        let has = |c: &Chart, id: u64| c.panes.iter().any(|p| p.id == id);
        let (mut c, rsi, pane) = shared();
        c.remove_study(rsi);
        assert!(has(&c, pane), "the compared symbol keeps its pane");
        c.remove_compare(0);
        assert!(!has(&c, pane));
        let (mut c, _, pane) = shared();
        c.remove_compare(0);
        assert!(has(&c, pane), "the indicator keeps its pane");
        let (mut c, _, pane) = shared();
        c.set_compare_mode(0, CompareMode::Percent);
        assert!(has(&c, pane));
        // A template replaces the indicators, not what's compared.
        let (mut c, ..) = shared();
        let t = {
            let mut o = chart();
            for id in ["rsi", "macd"] {
                let m = by_id(id).unwrap();
                o.add_study(m, &m.default_inputs(), StudyLook::defaults(m), None);
            }
            StudyTemplate {
                version: 1,
                studies: o.saved_studies(),
                panes: o.panes.clone(),
            }
        };
        c.apply_study_template(&t);
        assert_eq!(c.panes.len(), 4);
        let pane = c.compares[0].pane;
        assert_eq!(c.panes.iter().filter(|p| p.id == pane).count(), 1);
        assert!(c.studies.iter().all(|s| s.pane != pane && has(&c, s.pane)));
    }

    /// Older history coming in leaves the chart where it was, whatever its
    /// type: a Renko chart has another number of bricks than bars.
    #[test]
    fn older_history_leaves_the_view_where_it_was() {
        for kind in [style::SeriesKind::Candles, style::SeriesKind::Renko] {
            let mut c = chart();
            c.style.kind = kind;
            c.replace_bars(bars(1_000, 1_000), false);
            assert!(c.bars.len() > 60, "{kind:?}: {}", c.bars.len());
            c.view.right = 40.5;
            let edge = c.bars[40].time;
            c.replace_bars(bars(2_000, 0), false);
            let now = c.bars[c.view.right as usize].time;
            // (Bricks built from an earlier start land a few bars apart.)
            let near = if kind == style::SeriesKind::Renko { 12 } else { 0 };
            assert!((now - edge).abs() <= near * 3_600_000, "{kind:?}: {edge} → {now}");
        }
    }

    /// Move to: an RSI onto the price chart, volume and a moving average
    /// into panes of their own; empty panes go, and a restart keeps each
    /// where it was put.
    #[test]
    fn indicators_move_between_panes_and_stay_there() {
        let mut c = chart();
        let add = |c: &mut Chart, id: &str| {
            let m = opentern_series::builtins::by_id(id).unwrap();
            c.add_study(m, &m.default_inputs(), StudyLook::defaults(m), None)
        };
        let (rsi, vol, sma) = (add(&mut c, "rsi"), add(&mut c, "volume"), add(&mut c, "sma"));
        let pane = |c: &Chart, uid: u64| c.studies.iter().find(|s| s.uid == uid).unwrap().pane;
        let rsi_pane = pane(&c, rsi);
        assert_ne!(rsi_pane, 0);
        // Alone in its pane: only up (to the price chart).
        assert_eq!(c.moves(rsi), vec![MoveTo::Above]);
        assert_eq!(c.moves(vol), vec![MoveTo::Below, MoveTo::NewBelow]);
        c.move_study(rsi, MoveTo::Above);
        assert_eq!(pane(&c, rsi), 0);
        assert_eq!(c.panes.len(), 1, "the RSI's pane went");
        // Volume to a new pane, then the average joins it.
        c.move_study(vol, MoveTo::NewBelow);
        let vol_pane = pane(&c, vol);
        assert_ne!(vol_pane, 0);
        assert_eq!(c.panes.iter().map(|p| p.id).collect::<Vec<_>>(), vec![0, vol_pane]);
        c.move_study(sma, MoveTo::Below);
        assert_eq!(pane(&c, sma), vol_pane);
        // Two in a pane: either can take a new one above or below.
        assert_eq!(c.moves(sma), vec![MoveTo::Above, MoveTo::NewAbove, MoveTo::NewBelow]);
        c.move_study(sma, MoveTo::NewAbove);
        let sma_pane = pane(&c, sma);
        assert_eq!(
            c.panes.iter().map(|p| p.id).collect::<Vec<_>>(),
            vec![0, sma_pane, vol_pane]
        );
        let json = serde_json::to_string(&c.state()).unwrap();
        let r = Chart::from_state(2, serde_json::from_str(&json).unwrap());
        assert_eq!(pane(&r, rsi), 0, "the RSI stays on the price chart");
        assert_eq!(pane(&r, vol), vol_pane);
        assert_eq!(pane(&r, sma), sma_pane);
        assert_eq!(
            r.panes.iter().map(|p| p.id).collect::<Vec<_>>(),
            vec![0, sma_pane, vol_pane]
        );
        // Back where they started.
        let mut r = r;
        r.move_study(sma, MoveTo::Above);
        r.move_study(vol, MoveTo::Above);
        assert_eq!((pane(&r, sma), pane(&r, vol)), (0, 0));
        assert_eq!(r.panes.len(), 1);
    }

    /// A range button's fit holds from the first (cached) bars while the
    /// rest load, and stops once they're in: the view never shows the new
    /// bars at the old zoom and then jumps.
    #[test]
    fn a_range_fit_holds_while_bars_load() {
        let mut c = chart();
        c.view.bar_w = 40.0;
        c.fit_days = Some(10);
        c.status = Status::Loading;
        // Cached bars: 5 days of hourly bars.
        c.bars = bars(120, 0);
        c.fit_range(1000.0, false);
        let early = c.view.bar_w;
        assert!(early < 10.0, "fitted at once, not at the old zoom: {early}");
        assert!(c.fit_days.is_some(), "still pending while loading");
        // The network's bars: 20 days. The fit follows them.
        c.bars = bars(480, 0);
        c.fit_range(1000.0, false);
        assert!(c.view.bar_w < early, "{} vs {early}", c.view.bar_w);
        c.status = Status::Live;
        c.fit_range(1000.0, true);
        assert!(c.fit_days.is_none(), "done once loaded");
        // The user's own zoom afterwards stays.
        c.view.bar_w = 30.0;
        c.fit_range(1000.0, true);
        assert_eq!(c.view.bar_w, 30.0);
    }

    // ---- indicator on indicator (linked Source inputs)
    use opentern_series::study::Value;

    /// SMA worked out here, not with the app's code: na until a whole
    /// window of numbers.
    fn sma_ref(x: &[f64], n: usize) -> Vec<f64> {
        (0..x.len())
            .map(|i| {
                if i + 1 < n {
                    return f64::NAN;
                }
                let w = &x[i + 1 - n..=i];
                if w.iter().any(|v| !v.is_finite()) {
                    f64::NAN
                } else {
                    w.iter().sum::<f64>() / n as f64
                }
            })
            .collect()
    }

    /// Wilder's RSI worked out here, as Pine defines it: changes, then an
    /// RMA seeded with the SMA of the first `n` changes.
    fn rsi_ref(x: &[f64], n: usize) -> Vec<f64> {
        let ch: Vec<f64> = (0..x.len())
            .map(|i| if i == 0 { f64::NAN } else { x[i] - x[i - 1] })
            .collect();
        let rma = |v: Vec<f64>| -> Vec<f64> {
            let mut out = vec![f64::NAN; v.len()];
            let a = 1.0 / n as f64;
            for i in 0..v.len() {
                let prev = if i > 0 { out[i - 1] } else { f64::NAN };
                out[i] = if prev.is_finite() {
                    a * v[i] + (1.0 - a) * prev
                } else {
                    sma_ref(&v[..=i], n).last().copied().unwrap_or(f64::NAN)
                };
            }
            out
        };
        let up = rma(ch
            .iter()
            .map(|c| if c.is_finite() { c.max(0.0) } else { f64::NAN })
            .collect());
        let dn = rma(ch
            .iter()
            .map(|c| if c.is_finite() { (-c).max(0.0) } else { f64::NAN })
            .collect());
        up.iter()
            .zip(&dn)
            .map(|(u, d)| {
                if !u.is_finite() || !d.is_finite() {
                    f64::NAN
                } else if *d == 0.0 {
                    100.0
                } else if *u == 0.0 {
                    0.0
                } else {
                    100.0 - 100.0 / (1.0 + u / d)
                }
            })
            .collect()
    }

    fn close_enough(got: &[f64], want: &[f64], what: &str) -> usize {
        assert_eq!(got.len(), want.len(), "{what}: lengths");
        let mut n = 0;
        for i in 0..got.len() {
            let (a, b) = (got[i], want[i]);
            if b.is_finite() {
                assert!((a - b).abs() < 1e-9, "{what}, bar {i}: {a} vs {b}");
                n += 1;
            } else {
                assert!(!a.is_finite(), "{what}, bar {i}: {a} where na");
            }
        }
        n
    }

    fn loaded(n: usize) -> Chart {
        let mut c = chart();
        c.apply(Event::Bars {
            chart: 1,
            bars: bars(n, 0),
            complete: true,
        });
        c
    }

    fn builtin(c: &mut Chart, id: &str, set: &[(&str, Value)]) -> u64 {
        let meta = by_id(id).unwrap();
        let mut inputs = meta.default_inputs();
        for (k, v) in set {
            inputs.set(k, v.clone());
        }
        c.add_study(meta, &inputs, StudyLook::defaults(meta), None)
    }

    fn pine(c: &mut Chart, src: &str, set: &[(&str, Value)]) -> u64 {
        let script = opentern_pine::compile(src, "t.pine", opentern_pine::Env::default()).unwrap();
        let mut inputs = script.meta().default_inputs();
        for (k, v) in set {
            inputs.set(k, v.clone());
        }
        let inst = Instance::with_factory(script.meta(), &inputs, script.factory());
        c.add_instance(inst, StudyLook::defaults(script.meta()), None, true)
    }

    fn plot(c: &Chart, uid: u64, k: usize) -> Vec<f64> {
        c.studies.iter().find(|s| s.uid == uid).unwrap().inst.out.plots[k].clone()
    }

    fn link(uid: u64, plot: usize) -> Value {
        Value::Text(opentern_series::study::link_key(uid, plot))
    }

    /// The built-in RSI on the built-in EMA (TradingView's "RSI of an EMA"):
    /// the RSI's numbers are Wilder's RSI of the EMA's values.
    #[test]
    fn a_builtin_reads_another_builtins_plot() {
        let mut c = loaded(300);
        let ema = builtin(&mut c, "ema", &[("length", Value::Int(9))]);
        let rsi = builtin(&mut c, "rsi", &[("length", Value::Int(14)), ("source", link(ema, 0))]);
        let want = rsi_ref(&plot(&c, ema, 0), 14);
        assert!(close_enough(&plot(&c, rsi, 0), &want, "RSI of EMA") > 250);
        // Not just the RSI of the close.
        let closes: Vec<f64> = c.bars.iter().map(|b| b.close).collect();
        let plain = rsi_ref(&closes, 14);
        assert!((plot(&c, rsi, 0)[200] - plain[200]).abs() > 1e-6);
        // The legend names what it reads.
        let s = c.studies.iter().find(|s| s.uid == rsi).unwrap();
        assert!(c.study_title(s, true).contains("EMA: "), "{}", c.study_title(s, true));
    }

    /// A Pine script's input.source on a built-in's plot, history included
    /// (`s[2]`), and a built-in on a Pine script's plot.
    #[test]
    fn pine_and_builtins_read_each_other() {
        let mut c = loaded(200);
        let ema = builtin(&mut c, "ema", &[("length", Value::Int(10))]);
        let script = pine(
            &mut c,
            "//@version=6\nindicator(\"Reader\")\ns = input.source(close, \"Src\")\nplot(ta.sma(s, 5), \"Avg\")\nplot(s[2], \"Back\")\nplot(s * 2, \"Double\")",
            &[("src", link(ema, 0))],
        );
        let e = plot(&c, ema, 0);
        assert!(close_enough(&plot(&c, script, 0), &sma_ref(&e, 5), "ta.sma of the EMA") > 150);
        let back: Vec<f64> = (0..e.len()).map(|i| if i >= 2 { e[i - 2] } else { f64::NAN }).collect();
        assert!(close_enough(&plot(&c, script, 1), &back, "s[2]") > 150);
        // The other way: the built-in SMA over the script's "Double" plot.
        let sma = builtin(&mut c, "sma", &[("length", Value::Int(7)), ("source", link(script, 2))]);
        let double = plot(&c, script, 2);
        assert!(close_enough(&plot(&c, sma, 0), &sma_ref(&double, 7), "SMA of a script plot") > 150);
    }

    /// The use case from PR #7: a signal script in its own pane, read by
    /// another script that acts on it. Live ticks keep them in step.
    #[test]
    fn a_script_reads_another_scripts_signal_live() {
        let mut c = loaded(120);
        let signal = pine(
            &mut c,
            "//@version=6\nindicator(\"Signal\")\nplot(ta.crossover(close, ta.sma(close, 10)) ? 1 : 0, \"Buy\")",
            &[],
        );
        let reader = pine(
            &mut c,
            "//@version=6\nindicator(\"Labels\", overlay = true)\nsig = input.source(close, \"Signal\")\nplot(sig == 1 ? low : na, \"Mark\")\nplot(ta.cum(sig), \"Count\")",
            &[("signal", link(signal, 0))],
        );
        let check = |c: &Chart| {
            let sig = plot(c, signal, 0);
            let mark: Vec<f64> = (0..sig.len())
                .map(|i| if sig[i] == 1.0 { c.bars[i].low } else { f64::NAN })
                .collect();
            close_enough(&plot(c, reader, 0), &mark, "marks on buy bars");
            let mut total = 0.0;
            let count: Vec<f64> = sig
                .iter()
                .map(|v| {
                    total += v;
                    total
                })
                .collect();
            close_enough(&plot(c, reader, 1), &count, "running count");
            assert!(total > 0.0, "some buys in the sample");
        };
        check(&c);
        // A new bar and a tick on it: the reader follows the signal.
        let mut b = *c.bars.last().unwrap();
        b.time += 3_600_000;
        b.close += 30.0;
        b.high = b.close + 1.0;
        b.low = b.open.min(b.close) - 1.0;
        c.apply(Event::Tick { chart: 1, bar: b });
        b.close += 5.0;
        b.high = b.close + 1.0;
        c.apply(Event::Tick { chart: 1, bar: b });
        assert_eq!(plot(&c, reader, 0).len(), c.bars.len());
        check(&c);
    }

    /// Changing the source's inputs reruns its readers, through a chain.
    #[test]
    fn a_change_reaches_every_reader_down_the_chain() {
        let mut c = loaded(200);
        let ema = builtin(&mut c, "ema", &[("length", Value::Int(9))]);
        let rsi = builtin(&mut c, "rsi", &[("length", Value::Int(14)), ("source", link(ema, 0))]);
        let sma = builtin(&mut c, "sma", &[("length", Value::Int(5)), ("source", link(rsi, 0))]);
        let meta = by_id("ema").unwrap();
        let mut inputs = c.studies.iter().find(|s| s.uid == ema).unwrap().inst.inputs.clone();
        inputs.set("length", Value::Int(21));
        c.set_inputs(ema, &inputs);
        let _ = meta;
        let r = plot(&c, rsi, 0);
        close_enough(&r, &rsi_ref(&plot(&c, ema, 0), 14), "RSI after the EMA changed");
        close_enough(&plot(&c, sma, 0), &sma_ref(&r, 5), "SMA of that RSI");
        assert_eq!(c.readers_of(ema).len(), 2);
    }

    /// Links survive a save and load, whatever order the studies come back
    /// in; removing the source puts its readers back on their default.
    #[test]
    fn links_survive_a_restart_and_a_removed_source_lets_go() {
        let mut c = loaded(150);
        let ema = builtin(&mut c, "ema", &[("length", Value::Int(9))]);
        let rsi = builtin(&mut c, "rsi", &[("source", link(ema, 0))]);
        let before = plot(&c, rsi, 0);
        let mut state = c.state();
        // The reader saved first: it waits for its source's id.
        state.studies.reverse();
        let mut back = Chart::from_state(1, state);
        back.apply(Event::Bars {
            chart: 1,
            bars: bars(150, 0),
            complete: true,
        });
        let rsi2 = back.studies.iter().find(|s| s.meta().id == "rsi").unwrap().uid;
        let ema2 = back.studies.iter().find(|s| s.meta().id == "ema").unwrap().uid;
        assert_eq!((ema2, rsi2), (ema, rsi), "ids kept");
        close_enough(&plot(&back, rsi2, 0), &before, "the same RSI after a restart");

        back.remove_study(ema2);
        let s = back.studies.iter().find(|s| s.uid == rsi2).unwrap();
        assert_eq!(s.inst.inputs.text("source"), "close", "back on its default");
        let closes: Vec<f64> = back.bars.iter().map(|b| b.close).collect();
        close_enough(&plot(&back, rsi2, 0), &rsi_ref(&closes, 14), "RSI of the close again");
    }

    /// The Source list never offers a loop, and a loop forced in (a hand-made
    /// layout) doesn't hang: each side just reads nothing.
    #[test]
    fn no_loops_offered_and_a_forced_one_is_harmless() {
        let mut c = loaded(80);
        let a = builtin(&mut c, "ema", &[]);
        let b = builtin(&mut c, "rsi", &[("source", link(a, 0))]);
        let offered = crate::dialogs::link_choices(&c, a);
        assert!(
            !offered
                .iter()
                .any(|(k, _)| opentern_series::study::parse_link(k).unwrap().0 == b)
        );
        assert!(
            !offered
                .iter()
                .any(|(k, _)| opentern_series::study::parse_link(k).unwrap().0 == a)
        );
        assert!(
            crate::dialogs::link_choices(&c, b)
                .iter()
                .any(|(k, _)| opentern_series::study::parse_link(k).unwrap().0 == a)
        );
        let mut inputs = c.studies.iter().find(|s| s.uid == a).unwrap().inst.inputs.clone();
        inputs.set("source", link(b, 0));
        c.set_inputs(a, &inputs);
        c.apply(Event::Bars {
            chart: 1,
            bars: bars(81, 0),
            complete: true,
        });
        assert_eq!(plot(&c, a, 0).len(), 81);
    }

    /// Forex's day starts at 17:00 New York, and quotes after Friday's close
    /// are Monday's.
    #[test]
    fn trading_days() {
        use opentern_core::calendar::Market;
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let day = |m, tz: &str, t: &str| trading_day(m, &TimeZone::get(tz).unwrap(), ms(t));
        let monday = ms("2026-12-21T00:00:00Z");
        let friday = ms("2026-12-18T00:00:00Z");
        let fx = |t| day(Market::Forex, "America/New_York", t);
        assert_eq!(fx("2026-12-18T21:55:00Z"), friday);
        assert_eq!(fx("2026-12-18T22:15:00Z"), monday);
        assert_eq!(fx("2026-12-20T22:00:00Z"), monday);
        assert_eq!(day(Market::Us, "America/New_York", "2026-12-19T00:30:00Z"), friday);
        // Sunday's night is Monday's.
        assert_eq!(day(Market::Us, "America/New_York", "2026-12-21T01:00:00Z"), monday);
        assert_eq!(day(Market::India, "Asia/Kolkata", "2026-12-18T03:45:00Z"), friday);
    }

    // ---- more combinations, each checked against a separate run
    /// Every built-in with a Source input, reading an EMA, gives exactly what
    /// it gives when the EMA's values are the bars' close: the link only
    /// changes what "source" means, nothing else.
    #[test]
    fn every_builtin_with_a_source_reads_a_line_exactly() {
        let mut checked = Vec::new();
        let mut wrong = Vec::new();
        for meta in opentern_series::builtins::all() {
            let srcs: Vec<&str> = meta
                .inputs
                .iter()
                .filter(|i| matches!(i.kind, opentern_series::study::InputKind::Source))
                .map(|i| i.id)
                .collect();
            // These add an ATR of the real bars (high, low and close, as on
            // TradingView) to their source, so made-up closes change them:
            // their source-only line is checked instead.
            let atr = ["kc", "median", "volatility_stop"].contains(&meta.id);
            if srcs.is_empty() {
                continue;
            }
            for id in &srcs {
                let mut c = loaded(400);
                let ema = builtin(&mut c, "ema", &[("length", Value::Int(9))]);
                let x = builtin(&mut c, meta.id, &[(id, link(ema, 0))]);
                let e = plot(&c, ema, 0);
                // The same study on bars whose close is the EMA.
                let fake: Vec<Bar> = c.bars.iter().zip(&e).map(|(b, v)| Bar { close: *v, ..*b }).collect();
                let mut inputs = meta.default_inputs();
                inputs.set(id, Value::Text("close".into()));
                let mut alone = Instance::new(meta, &inputs);
                alone.recompute(&fake, &c.sessions, c.tf);
                let got = &c.studies.iter().find(|s| s.uid == x).unwrap().inst.out.plots;
                let mut ok = true;
                for (k, want) in alone.out.plots.iter().enumerate() {
                    // Keltner's and Median's middle lines are the source's alone.
                    let middle = match meta.id {
                        "kc" => Some(1),
                        "median" => Some(0),
                        _ => None,
                    };
                    if atr && middle != Some(k) {
                        continue;
                    }
                    for (i, (a, b)) in got[k].iter().zip(want).enumerate() {
                        let same = (a.is_nan() && b.is_nan()) || (a - b).abs() <= 1e-9 * b.abs().max(1.0);
                        if !same {
                            wrong.push(format!("{} {id} plot {k} bar {i}: {a} vs {b}", meta.id));
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    checked.push(format!("{}:{id}", meta.id));
                }
            }
        }
        eprintln!("checked {}: {}", checked.len(), checked.join(" "));
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        assert!(checked.len() > 20);
    }

    /// DEMA, as in testing: RSI(14) of DEMA(9) is Wilder's RSI of
    /// 2·EMA − EMA(EMA), worked out here.
    #[test]
    fn rsi_of_a_dema() {
        let mut c = loaded(300);
        let dema = builtin(&mut c, "dema", &[("length", Value::Int(9))]);
        let rsi = builtin(&mut c, "rsi", &[("length", Value::Int(14)), ("source", link(dema, 0))]);
        let closes: Vec<f64> = c.bars.iter().map(|b| b.close).collect();
        let ema = |x: &[f64], n: usize| -> Vec<f64> {
            // Pine's ta.ema: seeded with the SMA of the first n numbers.
            let a = 2.0 / (n as f64 + 1.0);
            let mut out = vec![f64::NAN; x.len()];
            let start = x.iter().position(|v| v.is_finite()).unwrap_or(x.len());
            for i in start..x.len() {
                let p = if i > 0 { out[i - 1] } else { f64::NAN };
                out[i] = if p.is_finite() {
                    a * x[i] + (1.0 - a) * p
                } else if i + 1 >= start + n {
                    x[i + 1 - n..=i].iter().sum::<f64>() / n as f64
                } else {
                    f64::NAN
                };
            }
            out
        };
        let e1 = ema(&closes, 9);
        let e2 = ema(&e1, 9);
        let d: Vec<f64> = e1.iter().zip(&e2).map(|(a, b)| 2.0 * a - b).collect();
        assert!(close_enough(&plot(&c, dema, 0), &d, "DEMA") > 250);
        assert!(close_enough(&plot(&c, rsi, 0), &rsi_ref(&d, 14), "RSI of DEMA") > 250);
    }

    /// A line other than the first (Bollinger's upper band), read by Pine.
    #[test]
    fn a_reader_takes_the_line_it_was_given() {
        let mut c = loaded(250);
        let bb = builtin(&mut c, "bb", &[]);
        let names: Vec<&str> = c
            .studies
            .iter()
            .find(|s| s.uid == bb)
            .unwrap()
            .meta()
            .plots
            .iter()
            .map(|p| p.title)
            .collect();
        let upper = names
            .iter()
            .position(|n| n.to_lowercase().contains("upper"))
            .expect("an upper band");
        let script = pine(
            &mut c,
            "//@version=6\nindicator(\"R\")\ns = input.source(close, \"Src\")\nplot(ta.rsi(s, 14), \"RSI\")\nplot(ta.stdev(s, 10), \"Dev\")",
            &[("src", link(bb, upper))],
        );
        let u = plot(&c, bb, upper);
        assert!(close_enough(&plot(&c, script, 0), &rsi_ref(&u, 14), "ta.rsi of the upper band") > 200);
        let dev: Vec<f64> = (0..u.len())
            .map(|i| {
                if i + 1 < 10 || u[i + 1 - 10..=i].iter().any(|v| !v.is_finite()) {
                    return f64::NAN;
                }
                let w = &u[i + 1 - 10..=i];
                let m = w.iter().sum::<f64>() / 10.0;
                (w.iter().map(|v| (v - m).powi(2)).sum::<f64>() / 10.0).sqrt()
            })
            .collect();
        assert!(close_enough(&plot(&c, script, 1), &dev, "ta.stdev of the upper band") > 200);
    }

    /// A hidden source still feeds its readers.
    #[test]
    fn a_hidden_source_still_feeds() {
        let mut c = loaded(200);
        let ema = builtin(&mut c, "ema", &[("length", Value::Int(9))]);
        let rsi = builtin(&mut c, "rsi", &[("source", link(ema, 0))]);
        c.study_mut(ema).unwrap().visible = false;
        let mut b = *c.bars.last().unwrap();
        b.time += 3_600_000;
        c.apply(Event::Tick { chart: 1, bar: b });
        let e = plot(&c, ema, 0);
        assert_eq!(e.len(), c.bars.len());
        close_enough(&plot(&c, rsi, 0), &rsi_ref(&e, 14), "RSI of a hidden EMA");
    }

    /// Luau and JavaScript scripts as sources: a built-in and a Pine script
    /// read their plots.
    #[test]
    fn luau_and_js_scripts_feed_others() {
        let langs: [(std::sync::Arc<dyn opentern_script::inproc::Lang>, &str, &str); 2] = [
            (
                std::sync::Arc::new(opentern_script::luau::Luau),
                "t.luau",
                "indicator(\"L\")\nfunction on_bar(bar)\n  plot((bar.high + bar.low) / 2 + bar.close * 0.01, \"Mid\")\nend\n",
            ),
            (
                std::sync::Arc::new(opentern_script::js::Js { ts: false }),
                "t.js",
                "indicator(\"J\");\nfunction on_bar(bar) {\n  plot((bar.high + bar.low) / 2 + bar.close * 0.01, \"Mid\");\n}\n",
            ),
        ];
        for (lang, file, src) in langs {
            let mut c = loaded(200);
            let sym = c.symbol.clone();
            let comp = opentern_script::inproc::compile(lang, src, file, crate::pine_host::syminfo_of(&sym))
                .unwrap_or_else(|e| panic!("{file}: {e}"));
            let inst = Instance::with_factory(comp.meta(), &comp.meta().default_inputs(), comp.factory());
            let s = c.add_instance(inst, StudyLook::defaults(comp.meta()), None, true);
            let want: Vec<f64> = c.bars.iter().map(|b| (b.high + b.low) / 2.0 + b.close * 0.01).collect();
            close_enough(&plot(&c, s, 0), &want, file);
            let sma = builtin(&mut c, "sma", &[("length", Value::Int(6)), ("source", link(s, 0))]);
            close_enough(&plot(&c, sma, 0), &sma_ref(&want, 6), "SMA of the script");
            let p = pine(
                &mut c,
                "//@version=6\nindicator(\"P\")\ns = input.source(close, \"Src\")\nplot(ta.rsi(s, 14))",
                &[("src", link(s, 0))],
            );
            close_enough(&plot(&c, p, 0), &rsi_ref(&want, 14), "Pine RSI of the script");
        }
    }

    /// Luau and JavaScript scripts read another indicator's line: their
    /// `input.source` returns a name, and `bar[name]` is the line's value.
    #[test]
    fn luau_and_js_scripts_read_a_line() {
        let langs: [(std::sync::Arc<dyn opentern_script::inproc::Lang>, &str, &str); 2] = [
            (
                std::sync::Arc::new(opentern_script::luau::Luau),
                "r.luau",
                "indicator(\"L\")\nlocal src = input.source(\"Src\", \"close\")\nfunction on_bar(bar)\n  plot(ta.sma(bar[src], 5), \"Avg\")\n  plot(bar[src], \"Raw\")\nend\n",
            ),
            (
                std::sync::Arc::new(opentern_script::js::Js { ts: false }),
                "r.js",
                "indicator(\"J\");\nconst src = input.source(\"Src\", \"close\");\nfunction on_bar(bar) {\n  plot(ta.sma(bar[src], 5), \"Avg\");\n  plot(bar[src], \"Raw\");\n}\n",
            ),
        ];
        for (lang, file, src) in langs {
            let mut c = loaded(200);
            let ema = builtin(&mut c, "ema", &[("length", Value::Int(9))]);
            let sym = c.symbol.clone();
            let comp = opentern_script::inproc::compile(lang, src, file, crate::pine_host::syminfo_of(&sym))
                .unwrap_or_else(|e| panic!("{file}: {e}"));
            let mut inputs = comp.meta().default_inputs();
            inputs.set("src", link(ema, 0));
            let inst = Instance::with_factory(comp.meta(), &inputs, comp.factory());
            let s = c.add_instance(inst, StudyLook::defaults(comp.meta()), None, true);
            let e = plot(&c, ema, 0);
            assert!(close_enough(&plot(&c, s, 1), &e, file) > 150, "{file}: the line itself");
            assert!(
                close_enough(&plot(&c, s, 0), &sma_ref(&e, 5), file) > 150,
                "{file}: ta.sma of it"
            );
            // A change to the EMA reaches the script.
            let mut ei = c.studies.iter().find(|x| x.uid == ema).unwrap().inst.inputs.clone();
            ei.set("length", Value::Int(20));
            c.set_inputs(ema, &ei);
            close_enough(&plot(&c, s, 1), &plot(&c, ema, 0), file);
            // And the Source list offers it.
            assert!(!crate::dialogs::link_choices(&c, s).is_empty(), "{file}: offered");
        }
    }

    /// A Pine strategy trading on another indicator's line: it enters and
    /// leaves on the bars the RSI it reads crosses 50, worked out here.
    #[test]
    fn a_strategy_trades_on_a_linked_line() {
        let mut c = loaded(400);
        let ema = builtin(&mut c, "ema", &[("length", Value::Int(5))]);
        let rsi = builtin(&mut c, "rsi", &[("length", Value::Int(10)), ("source", link(ema, 0))]);
        let st = pine(
            &mut c,
            "//@version=6\nstrategy(\"S\")\ns = input.source(close, \"Signal\")\nif ta.crossover(s, 50)\n    strategy.entry(\"L\", strategy.long)\nif ta.crossunder(s, 50)\n    strategy.close(\"L\")\nplot(s)",
            &[("signal", link(rsi, 0))],
        );
        let r = plot(&c, rsi, 0);
        let up: Vec<usize> = (1..r.len()).filter(|&i| r[i - 1] <= 50.0 && r[i] > 50.0).collect();
        let down: Vec<usize> = (1..r.len()).filter(|&i| r[i - 1] >= 50.0 && r[i] < 50.0).collect();
        let s = c.studies.iter().find(|s| s.uid == st).unwrap();
        let p = s
            .inst
            .state()
            .and_then(|a| a.downcast_ref::<opentern_pine::PineStudy>())
            .unwrap();
        assert!(p.error().is_none(), "{:?}", p.error());
        let trades = &p.broker().unwrap().trades;
        assert!(trades.len() >= 3, "{} trades", trades.len());
        for t in trades {
            // Market orders fill on the next bar's open.
            assert!(
                up.contains(&(t.entry_bar - 1)),
                "entry at {} not after a cross up",
                t.entry_bar
            );
            assert!(
                down.contains(&(t.exit_bar - 1)),
                "exit at {} not after a cross down",
                t.exit_bar
            );
            assert_eq!(t.entry_price, c.bars[t.entry_bar].open);
        }
    }

    /// Pine → built-in → Pine, three deep, and every step's numbers right.
    #[test]
    fn a_mixed_chain_three_deep() {
        let mut c = loaded(300);
        let a = pine(
            &mut c,
            "//@version=6\nindicator(\"A\")\nplot(close - open, \"Body\")",
            &[],
        );
        let b = builtin(&mut c, "sma", &[("length", Value::Int(4)), ("source", link(a, 0))]);
        let z = pine(
            &mut c,
            "//@version=6\nindicator(\"Z\")\ns = input.source(close, \"Src\")\nvar float hi = na\nhi := na(s) ? hi : math.max(nz(hi, s), s)\nplot(hi, \"Max so far\")",
            &[("src", link(b, 0))],
        );
        let body: Vec<f64> = c.bars.iter().map(|b| b.close - b.open).collect();
        let avg = sma_ref(&body, 4);
        close_enough(&plot(&c, b, 0), &avg, "SMA of the body");
        let mut hi = f64::NAN;
        let want: Vec<f64> = avg
            .iter()
            .map(|v| {
                if v.is_finite() {
                    hi = if hi.is_finite() { hi.max(*v) } else { *v };
                }
                hi
            })
            .collect();
        close_enough(&plot(&c, z, 0), &want, "running max of it");
    }

    #[test]
    fn a_live_chart_whose_prices_stop_moving_says_so() {
        let mut c = chart();
        assert!(c.symbol.id.starts_with("BINANCE:"), "crypto: always open");
        let now = jiff::Timestamp::now().as_millisecond();
        let b = bars(3, 0);
        c.apply(Event::Bars {
            chart: 1,
            bars: b.clone(),
            complete: false,
        });
        c.apply(Event::Status {
            chart: 1,
            status: Status::Live,
        });
        assert_eq!(c.stale_for(now), None, "just arrived");
        let long_ago = std::time::Instant::now() - STALE_AFTER - std::time::Duration::from_secs(60);
        c.moved = Some(long_ago);
        assert!(c.stale_for(now).is_some_and(|d| d >= STALE_AFTER));
        // The same bar again is no news.
        c.apply(Event::Tick { chart: 1, bar: b[2] });
        assert!(c.stale_for(now).is_some());
        // A changed price is.
        c.apply(Event::Tick {
            chart: 1,
            bar: Bar {
                close: b[2].close + 1.0,
                ..b[2]
            },
        });
        assert_eq!(c.stale_for(now), None);
        // Offline says so itself.
        c.moved = Some(long_ago);
        c.apply(Event::Status {
            chart: 1,
            status: Status::Offline("x".into()),
        });
        assert_eq!(c.stale_for(now), None);
    }

    #[test]
    fn known_gaps_in_yahoos_indian_prices_are_said() {
        use opentern_core::{AssetKind, Symbol};
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let day = |d: &str| ms(&format!("{d}T00:00:00Z"));
        let bar = |t: i64| Bar {
            time: t,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            quote_volume: None,
            volume: 1.0,
        };
        let open = |id: &str, tf: &str, bars: Vec<Bar>| {
            let sym = Symbol {
                kind: AssetKind::Stock,
                timezone: "Asia/Kolkata".into(),
                ..Symbol::bare(id)
            };
            let mut c = Chart::new(1, sym, Timeframe::parse(tf).unwrap());
            c.apply(Event::Bars {
                chart: 1,
                bars,
                complete: true,
            });
            c.apply(Event::Status {
                chart: 1,
                status: Status::Live,
            });
            c
        };
        let now = ms("2026-11-12T06:00:00Z");
        // BSE daily history that's one bar.
        let c = open("BSE:INFY", "1D", vec![bar(day("2026-11-12"))]);
        assert!(c.data_gap(now).unwrap().contains("NSE:INFY"));
        // Muhurat trading on Sunday 8 Nov 2026, missing between Friday and Monday.
        let days = vec![bar(day("2026-11-06")), bar(day("2026-11-09")), bar(day("2026-11-10"))];
        let c = open("NSE:INFY", "1D", days.clone());
        assert!(c.data_gap(now).unwrap().contains("8 Nov 2026"), "{:?}", c.data_gap(now));
        let mut with = days.clone();
        with.insert(1, bar(day("2026-11-08")));
        assert_eq!(open("NSE:INFY", "1D", with).data_gap(now), None, "built from the quote");
        // Over a month later, or a chart that starts after it: nothing to say.
        assert_eq!(c.data_gap(ms("2026-12-20T06:00:00Z")), None);
        assert_eq!(open("NSE:INFY", "1D", days[1..].to_vec()).data_gap(now), None);
        // Intraday: no bar within the session's window.
        let c = open(
            "NSE:INFY",
            "15m",
            vec![bar(ms("2026-11-06T09:00:00Z")), bar(ms("2026-11-09T04:00:00Z"))],
        );
        assert!(c.data_gap(now).is_some());
        let c = open(
            "NSE:INFY",
            "15m",
            vec![bar(ms("2026-11-06T09:00:00Z")), bar(ms("2026-11-08T09:00:00Z"))],
        );
        assert_eq!(c.data_gap(now), None);
        // US stocks and weekly charts: never.
        assert_eq!(open("NSE:INFY", "1W", days).data_gap(now), None);
    }

    #[test]
    fn a_closed_market_is_never_stale() {
        let sym = opentern_core::Symbol::bare("NASDAQ:AAPL");
        let mut c = Chart::new(1, sym.clone(), Timeframe::parse("1h").unwrap());
        c.apply(Event::Bars {
            chart: 1,
            bars: bars(3, 0),
            complete: false,
        });
        c.apply(Event::Status {
            chart: 1,
            status: Status::Live,
        });
        c.moved = Some(std::time::Instant::now() - STALE_AFTER * 3);
        // Saturday 14 Nov 2026, noon in New York; and Monday 16 Nov at 09:32,
        // two minutes after the open (the night's quiet doesn't count).
        let sat = "2026-11-14T17:00:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond();
        let open = "2026-11-16T14:32:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond();
        let later = "2026-11-16T15:30:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond();
        assert_eq!(c.stale_for(sat), None);
        assert_eq!(c.stale_for(open), None);
        assert!(c.stale_for(later).is_some());
        assert!(!steadily_open(&sym, sat));
    }

    fn add(c: &mut Chart, id: &str) -> u64 {
        let m = by_id(id).unwrap();
        c.add_study(m, &m.default_inputs(), StudyLook::defaults(m), None)
    }

    #[test]
    fn pane_studies_get_their_own_pane_and_it_goes_with_them() {
        let mut c = chart();
        add(&mut c, "sma");
        let rsi = add(&mut c, "rsi");
        add(&mut c, "macd");
        assert_eq!(c.panes.len(), 3);
        c.remove_study(rsi);
        assert_eq!(c.panes.len(), 2);
        assert!(
            c.studies
                .iter()
                .all(|s| s.pane == 0 || c.panes.iter().any(|p| p.id == s.pane))
        );
    }

    #[test]
    fn state_round_trips_through_json() {
        let mut c = chart();
        add(&mut c, "bb");
        let rsi = add(&mut c, "rsi");
        c.study_mut(rsi).unwrap().look.plots[0].width = Some(3);
        c.style.up_body = opentern_series::Rgba::hex(0x123456);
        let json = serde_json::to_string(&c.state()).unwrap();
        let back = Chart::from_state(2, serde_json::from_str(&json).unwrap());
        assert_eq!(back.studies.len(), 2);
        assert_eq!(back.panes.len(), 2);
        assert_eq!(back.style.up_body, c.style.up_body);
        let r = back.studies.iter().find(|s| s.meta().id == "rsi").unwrap();
        assert_eq!(r.look.plots[0].width, Some(3));
        // A layout naming a study that doesn't exist still loads.
        let json = json.replace("\"rsi\"", "\"no-such-study\"");
        let back = Chart::from_state(3, serde_json::from_str(&json).unwrap());
        assert_eq!(back.studies.len(), 1);
        assert_eq!(back.panes.len(), 1);
    }

    /// A look saved by 0.3.10 and earlier holds every value; only the ones
    /// that differ from the indicator's own count as the user's.
    #[test]
    fn older_looks_keep_only_real_changes() {
        let meta = by_id("rsi").unwrap();
        let mut look = serde_json::to_value(StudyLook::defaults(meta)).unwrap();
        look.as_object_mut().unwrap().remove("version");
        let plot = &mut look["plots"][0];
        plot["visible"] = true.into();
        plot["width"] = 3.into();
        plot["style"] = serde_json::to_value(meta.plots[0].style).unwrap();
        let old: StudyLook = serde_json::from_value(look).unwrap();
        let fitted = old.fitted(meta, &meta.default_inputs());
        assert_eq!(fitted.plots[0].visible, None);
        assert_eq!(fitted.plots[0].style, None);
        assert_eq!(fitted.plots[0].width, Some(3));
        assert_eq!(fitted.version, StudyLook::defaults(meta).version);
    }

    #[test]
    fn pine_layout_restores_overrides_using_saved_editability_input() {
        use opentern_series::study::{Display, PlotStyle};

        let source = r#"//@version=6
indicator("Editable look")
enabled = input.bool(false, "Enabled")
plot(close, editable=enabled, display=display.pane)
plot(open, editable=false)
"#;
        let script = opentern_pine::compile(source, "editable.pine", Default::default()).unwrap();
        let meta = script.meta();
        let mut c = chart();
        let inst = Instance::with_factory(meta, &meta.default_inputs(), script.factory());
        let uid = c.add_instance(inst, StudyLook::defaults(meta), None, true);
        let study = c.study_mut(uid).unwrap();
        assert!(!study.inst.plot_spec(0).editable());
        let mut inputs = study.inst.inputs.clone();
        inputs.set("enabled", Value::Bool(true));
        c.set_inputs(uid, &inputs);

        let study = c.study_mut(uid).unwrap();
        assert!(study.inst.plot_spec(0).editable());
        let look = &mut study.look.plots[0];
        look.style = Some(PlotStyle::LineBr);
        look.width = Some(4);
        look.visible = Some(true);
        look.colors[0] = opentern_series::Rgba::hex(0x123456);
        let saved_look = look.clone();
        // Stale data for a permanently locked plot must still be discarded.
        study.look.plots[1] = saved_look.clone();

        let json = serde_json::to_string(&c.state()).unwrap();
        let mut restored = Chart::from_state(2, serde_json::from_str(&json).unwrap());
        let saved = restored.pending_scripts.pop().unwrap();
        let inst = Instance::with_factory(meta, &saved.inputs, script.factory());
        restored.add_instance_as(inst, saved.look, Some(saved.pane), saved.visible, saved.uid);
        let study = restored.study_mut(uid).unwrap();
        let look = &study.look.plots[0];
        let resolved = study.inst.plot_spec(0);
        assert!(resolved.editable());
        assert_eq!(*look, saved_look);
        assert_eq!(look.style(resolved), PlotStyle::LineBr);
        assert_eq!(look.width(resolved), 4);
        assert_eq!(look.display(resolved), Display::ALL);
        assert_eq!(study.look.plots[1], StudyLook::defaults(meta).plots[1]);
    }

    #[test]
    fn live_ticks_match_a_full_recompute() {
        let all = bars(400, 0);
        let mut live = chart();
        add(&mut live, "rsi");
        add(&mut live, "macd");
        live.apply(Event::Bars {
            chart: 1,
            bars: all[..300].to_vec(),
            complete: true,
        });
        for b in &all[300..] {
            let mut forming = *b;
            forming.close = forming.open;
            live.apply(Event::Tick { chart: 1, bar: forming });
            live.apply(Event::Tick { chart: 1, bar: *b });
        }
        let mut full = chart();
        add(&mut full, "rsi");
        add(&mut full, "macd");
        full.apply(Event::Bars {
            chart: 1,
            bars: all.clone(),
            complete: true,
        });
        assert_eq!(live.bars, full.bars);
        for (a, b) in live.studies.iter().zip(&full.studies) {
            for (pa, pb) in a.inst.out.plots.iter().zip(&b.inst.out.plots) {
                for (x, y) in pa.iter().zip(pb) {
                    assert!((x.is_nan() && y.is_nan()) || (x - y).abs() < 1e-9);
                }
            }
        }
    }

    #[test]
    fn older_history_keeps_the_view_in_place() {
        let mut c = chart();
        c.apply(Event::Bars {
            chart: 1,
            bars: bars(100, 100),
            complete: false,
        });
        // Scroll back, away from the latest bar.
        c.view.right = 40.0;
        let shown_time = c.bars[40].time;
        c.apply(Event::Bars {
            chart: 1,
            bars: bars(200, 0),
            complete: true,
        });
        assert_eq!(c.bars[c.view.right as usize].time, shown_time);
        assert!(c.complete);
    }

    #[test]
    fn following_view_moves_with_new_bars() {
        let mut c = chart();
        c.apply(Event::Bars {
            chart: 1,
            bars: bars(50, 0),
            complete: true,
        });
        let r = c.view.right;
        c.apply(Event::Tick {
            chart: 1,
            bar: bars(1, 50)[0],
        });
        assert_eq!(c.view.right, r + 1.0);
    }

    #[test]
    fn indicator_template_replaces_studies() {
        let mut c = chart();
        add(&mut c, "volume");
        add(&mut c, "rsi");
        let tpl = StudyTemplate {
            version: 1,
            studies: c.saved_studies(),
            panes: c.panes.clone(),
        };
        let mut other = chart();
        add(&mut other, "macd");
        add(&mut other, "stoch");
        other.apply_study_template(&tpl);
        let ids: Vec<_> = other.studies.iter().map(|s| s.meta().id).collect();
        assert_eq!(ids, ["volume", "rsi"]);
        assert_eq!(other.panes.len(), 2);
    }

    /// A template also replaces scripts that haven't started or shown up
    /// yet, and the panes of its own ones are there for them (issue #147).
    #[test]
    fn a_template_replaces_scripts_still_to_start() {
        let script = |file: &str, pane: u64| SavedStudy {
            id: format!("pine:{file}"),
            inputs: Default::default(),
            look: StudyLook::defaults(by_id("rsi").unwrap()),
            visible: true,
            pane,
            uid: pane + 1,
            main: false,
            range: None,
        };
        let pane = |id: u64, weight: f32| Pane {
            id,
            weight,
            scale: PaneScale::default(),
            log: false,
        };
        let mut c = chart();
        add(&mut c, "macd");
        c.pending_scripts.push(script("old.pine", 40));
        c.starting.push(script("older.pine", 50));
        c.panes.extend([pane(40, 1.0), pane(50, 1.0)]);
        c.apply_study_template(&StudyTemplate {
            version: 1,
            studies: vec![script("new.pine", 7)],
            panes: vec![pane(0, 3.0), pane(7, 2.0)],
        });
        let saved: Vec<String> = c.saved_studies().into_iter().map(|s| s.id).collect();
        assert_eq!(saved, ["pine:new.pine"]);
        let panes: Vec<(u64, f32)> = c.panes.iter().map(|p| (p.id, p.weight)).collect();
        assert_eq!(panes, [(0, 3.0), (7, 2.0)]);
        // Nor does another study's pane going take the waiting one's.
        c.drop_empty_pane(7);
        assert_eq!(c.panes.len(), 2);
    }
}
