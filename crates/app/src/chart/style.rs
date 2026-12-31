//! What the chart looks like: series type and colours, canvas, scales and
//! status line (TradingView's Chart settings), and per-indicator style
//! overrides (an indicator's Style tab). All serialisable, so they can be
//! saved in layouts, chart templates and indicator defaults.

use crate::i18n::nt;
use crate::theme::Theme;
use egui::Color32;
use opentern_core::calendar::Extended;
use opentern_series::Rgba;
use opentern_series::study::{Display, Inputs, LineStyle, Meta, PlotSpec, PlotStyle};
use serde::{Deserialize, Serialize};

pub fn c32(c: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), c.a())
}

/// The colour without its transparency: text and tags in the bars' colours,
/// which must read however see-through the bars are.
pub fn solid(c: Rgba) -> Color32 {
    Color32::from_rgb(c.r(), c.g(), c.b())
}

pub fn rgba(c: Color32) -> Rgba {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    Rgba(u32::from_be_bytes([r, g, b, a]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeriesKind {
    Candles,
    HollowCandles,
    Bars,
    HeikinAshi,
    Line,
    LineMarkers,
    StepLine,
    Area,
    Baseline,
    Columns,
    HighLow,
    Renko,
    LineBreak,
    Kagi,
    PointFigure,
    Footprint,
}

/// How a chart type changes the bars (see `transform.rs`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transform {
    None,
    HeikinAshi,
    /// Rebuilt from all bars on every change (bricks, lines, columns).
    Renko(f64),
    LineBreak(usize),
    Kagi(f64),
    PointFigure(f64, usize),
}

impl SeriesKind {
    pub const ALL: [SeriesKind; 16] = [
        SeriesKind::Bars,
        SeriesKind::Candles,
        SeriesKind::HollowCandles,
        SeriesKind::Columns,
        SeriesKind::Line,
        SeriesKind::LineMarkers,
        SeriesKind::StepLine,
        SeriesKind::Area,
        SeriesKind::Baseline,
        SeriesKind::HighLow,
        SeriesKind::HeikinAshi,
        SeriesKind::Renko,
        SeriesKind::LineBreak,
        SeriesKind::Kagi,
        SeriesKind::PointFigure,
        SeriesKind::Footprint,
    ];

    /// The key a favourite is saved under (stable across versions).
    pub fn key(self) -> &'static str {
        match self {
            SeriesKind::Candles => "candles",
            SeriesKind::HollowCandles => "hollow_candles",
            SeriesKind::Bars => "bars",
            SeriesKind::HeikinAshi => "heikin_ashi",
            SeriesKind::Line => "line",
            SeriesKind::LineMarkers => "line_markers",
            SeriesKind::StepLine => "step_line",
            SeriesKind::Area => "area",
            SeriesKind::Baseline => "baseline",
            SeriesKind::Columns => "columns",
            SeriesKind::HighLow => "high_low",
            SeriesKind::Renko => "renko",
            SeriesKind::LineBreak => "line_break",
            SeriesKind::Kagi => "kagi",
            SeriesKind::PointFigure => "point_figure",
            SeriesKind::Footprint => "footprint",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            SeriesKind::Candles => nt!("Candles"),
            SeriesKind::HollowCandles => nt!("Hollow candles"),
            SeriesKind::Bars => nt!("Bars"),
            SeriesKind::HeikinAshi => nt!("Heikin Ashi"),
            SeriesKind::Line => nt!("Line"),
            SeriesKind::LineMarkers => nt!("Line with markers"),
            SeriesKind::StepLine => nt!("Step line"),
            SeriesKind::Area => nt!("Area"),
            SeriesKind::Baseline => nt!("Baseline"),
            SeriesKind::Columns => nt!("Columns"),
            SeriesKind::HighLow => nt!("High-low"),
            SeriesKind::Renko => nt!("Renko"),
            SeriesKind::LineBreak => nt!("Line break"),
            SeriesKind::Kagi => nt!("Kagi"),
            SeriesKind::PointFigure => nt!("Point & figure"),
            SeriesKind::Footprint => nt!("Footprint"),
        }
    }

    /// Drawn from closes only (autoscale fits closes).
    pub fn is_line(self) -> bool {
        matches!(
            self,
            SeriesKind::Line
                | SeriesKind::LineMarkers
                | SeriesKind::StepLine
                | SeriesKind::Area
                | SeriesKind::Baseline
                | SeriesKind::Columns
        )
    }

    /// What a script is told the chart is.
    pub fn for_scripts(self) -> opentern_series::study::ChartKind {
        use opentern_series::study::ChartKind;
        match self {
            SeriesKind::HeikinAshi => ChartKind::HeikinAshi,
            SeriesKind::Renko => ChartKind::Renko,
            SeriesKind::LineBreak => ChartKind::LineBreak,
            SeriesKind::Kagi => ChartKind::Kagi,
            SeriesKind::PointFigure => ChartKind::PointFigure,
            _ => ChartKind::Standard,
        }
    }

    /// The bars aren't the symbol's time bars (no countdown, no paging by
    /// time).
    pub fn time_free(self) -> bool {
        matches!(
            self,
            SeriesKind::Renko | SeriesKind::LineBreak | SeriesKind::Kagi | SeriesKind::PointFigure
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeZoneChoice {
    /// The exchange's own timezone (TradingView's default).
    Exchange,
    Utc,
    Local,
    /// A city's zone by IANA name (`Asia/Kolkata`).
    Zone(String),
}

/// Chart settings. Colours that are `None` follow the app theme, so a
/// chart nobody has customised looks right in light and dark.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChartStyle {
    pub kind: SeriesKind,
    // Symbol
    pub up_body: Rgba,
    pub down_body: Rgba,
    pub up_border: Rgba,
    pub down_border: Rgba,
    pub up_wick: Rgba,
    pub down_wick: Rgba,
    pub show_body: bool,
    pub show_borders: bool,
    pub show_wick: bool,
    pub color_on_prev_close: bool,
    pub line_color: Rgba,
    pub line_width: u8,
    pub area_top: Rgba,
    pub area_bottom: Rgba,
    /// Baseline: the level, as a percent of the pane height from the
    /// bottom, and the colours above and below it.
    pub baseline_level: u8,
    pub baseline_up: Rgba,
    pub baseline_down: Rgba,
    /// Renko, Kagi and Point & figure: a fixed box size, or ATR when `None`.
    pub box_size: Option<f64>,
    pub atr_length: u16,
    pub pnf_reversal: u8,
    pub line_break: u8,
    /// Footprint: ticks to a row (`None`: whatever fits), and how many
    /// percent of the other side makes an imbalance.
    pub row_ticks: Option<u32>,
    pub imbalance: u32,
    pub precision: Option<u8>,
    pub timezone: TimeZoneChoice,
    // Status line
    pub show_title: bool,
    /// The extended hours' name (Overnight) beside their icon.
    pub show_session: bool,
    pub show_ohlc: bool,
    pub show_bar_change: bool,
    pub show_volume: bool,
    pub show_study_titles: bool,
    pub show_study_inputs: bool,
    pub show_study_values: bool,
    // Scales and lines
    pub last_price_line: bool,
    pub last_price_label: bool,
    pub countdown: bool,
    /// US stocks' pre-market and after-hours price on the scale.
    pub ext_price_label: bool,
    pub ext_price_line: bool,
    pub study_labels: bool,
    pub high_low_labels: bool,
    /// Auto-scaling fits the main price scale to the candles only
    /// (TradingView's "Scale price chart only"): indicators still draw,
    /// and parts of them far from the price sit off screen.
    pub price_only: bool,
    /// Active price alerts as a tag (alarm clock and price) on the price scale
    /// (click one to edit its alert, drag it to move it). On by default.
    pub alert_tags: bool,
    /// Active price alerts on the chart as lines (drag one to move it;
    /// right-click for its look, shared by all of them).
    pub alert_lines: bool,
    pub alert_color: Rgba,
    pub alert_width: u8,
    pub alert_style: LineStyle,
    /// The marks above the time axis: dividends, splits, earnings and
    /// rollovers.
    pub event_marks: bool,
    // Canvas
    pub top_margin: u32,
    pub bottom_margin: u32,
    /// Empty bar slots after the newest bar.
    pub right_margin: u32,
    pub background: Option<Rgba>,
    /// A vertical gradient: `background` at the top to `background2` at
    /// the bottom, as TradingView's "Gradient" background.
    pub gradient: bool,
    pub background2: Option<Rgba>,
    pub grid_vert: Option<Rgba>,
    pub grid_horz: Option<Rgba>,
    pub show_grid_vert: bool,
    pub show_grid_horz: bool,
    pub crosshair: Option<Rgba>,
    pub crosshair_style: LineStyle,
    pub scale_text: Option<Rgba>,
    /// US stocks' extended hours: the stripes behind the bars, and (`_label_`)
    /// the price's label and line, the icon and the name. None: the usual
    /// amber, blue and purple. The stripes' keep the names from when one
    /// colour did both, so a colour saved then is theirs (issue #187).
    pub pre_market_color: Option<Rgba>,
    pub after_hours_color: Option<Rgba>,
    pub overnight_color: Option<Rgba>,
    pub pre_market_label_color: Option<Rgba>,
    pub after_hours_label_color: Option<Rgba>,
    pub overnight_label_color: Option<Rgba>,
    pub scale_font: u8,
    pub watermark: bool,
    /// The app theme the colours above were set for; none until the chart
    /// is first shown (then they're the current theme's).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colors_theme: Option<String>,
    /// The colours set for other themes, by theme name: each theme keeps
    /// its own (`follow_theme`).
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub by_theme: std::collections::BTreeMap<String, ThemeColors>,
}

/// The chart colours that belong to an app theme: the bars' and the
/// canvas's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeColors {
    pub up_body: Rgba,
    pub down_body: Rgba,
    pub up_border: Rgba,
    pub down_border: Rgba,
    pub up_wick: Rgba,
    pub down_wick: Rgba,
    pub line_color: Rgba,
    pub area_top: Rgba,
    pub area_bottom: Rgba,
    pub baseline_up: Rgba,
    pub baseline_down: Rgba,
    pub background: Option<Rgba>,
    pub gradient: bool,
    pub background2: Option<Rgba>,
    pub grid_vert: Option<Rgba>,
    pub grid_horz: Option<Rgba>,
    pub crosshair: Option<Rgba>,
    pub scale_text: Option<Rgba>,
    pub pre_market_color: Option<Rgba>,
    pub after_hours_color: Option<Rgba>,
    pub overnight_color: Option<Rgba>,
    pub pre_market_label_color: Option<Rgba>,
    pub after_hours_label_color: Option<Rgba>,
    pub overnight_label_color: Option<Rgba>,
}

impl Default for ThemeColors {
    fn default() -> Self {
        ChartStyle::default().colors()
    }
}

impl ThemeColors {
    /// A theme's own look: bars in its up and down colours (flipped with
    /// red up), the canvas following it.
    pub fn of(t: &Theme) -> ThemeColors {
        let (up, down) = (rgba(t.up()), rgba(t.down()));
        ThemeColors {
            up_body: up,
            down_body: down,
            up_border: up,
            down_border: down,
            up_wick: up,
            down_wick: down,
            baseline_up: up,
            baseline_down: down,
            background: None,
            gradient: false,
            background2: None,
            grid_vert: None,
            grid_horz: None,
            crosshair: None,
            scale_text: None,
            pre_market_color: None,
            after_hours_color: None,
            overnight_color: None,
            pre_market_label_color: None,
            after_hours_label_color: None,
            overnight_label_color: None,
            ..ChartStyle::default().colors()
        }
    }
}

impl Default for ChartStyle {
    fn default() -> Self {
        let up = Rgba::hex(0x089981);
        let down = Rgba::hex(0xF23645);
        ChartStyle {
            kind: SeriesKind::Candles,
            up_body: up,
            down_body: down,
            up_border: up,
            down_border: down,
            up_wick: up,
            down_wick: down,
            show_body: true,
            show_borders: true,
            show_wick: true,
            color_on_prev_close: false,
            line_color: Rgba::hex(0x2962FF),
            line_width: 2,
            area_top: Rgba::hex(0x2962FF).transp(72),
            area_bottom: Rgba::hex(0x2962FF).transp(100),
            baseline_level: 50,
            baseline_up: Rgba::hex(0x089981),
            baseline_down: Rgba::hex(0xF23645),
            box_size: None,
            atr_length: 14,
            pnf_reversal: 3,
            line_break: 3,
            row_ticks: None,
            imbalance: 300,
            precision: None,
            timezone: TimeZoneChoice::Exchange,
            show_title: true,
            show_session: true,
            show_ohlc: true,
            show_bar_change: true,
            show_volume: false,
            show_study_titles: true,
            show_study_inputs: true,
            show_study_values: true,
            last_price_line: true,
            last_price_label: true,
            countdown: true,
            ext_price_label: true,
            ext_price_line: true,
            study_labels: true,
            high_low_labels: false,
            price_only: false,
            alert_tags: true,
            alert_lines: false,
            alert_color: Rgba::hex(0xFF9800),
            alert_width: 1,
            alert_style: LineStyle::Dashed,
            event_marks: true,
            background: None,
            gradient: false,
            background2: None,
            grid_vert: None,
            grid_horz: None,
            show_grid_vert: true,
            show_grid_horz: true,
            crosshair: None,
            crosshair_style: LineStyle::Dashed,
            scale_text: None,
            pre_market_color: None,
            after_hours_color: None,
            overnight_color: None,
            pre_market_label_color: None,
            after_hours_label_color: None,
            overnight_label_color: None,
            scale_font: 12,
            watermark: true,
            top_margin: 10,
            bottom_margin: 8,
            right_margin: 10,
            colors_theme: None,
            by_theme: Default::default(),
        }
    }
}

/// A gradient's bottom colour until one is picked: a deeper shade of the
/// theme's background with a touch of its accent.
pub fn default_bottom(t: &Theme) -> Color32 {
    let deep = if t.dark { Color32::BLACK } else { Color32::WHITE };
    let base = crate::motion::lerp_color(t.bg, deep, if t.dark { 0.35 } else { 0.4 });
    crate::motion::lerp_color(base, t.accent, if t.dark { 0.30 } else { 0.18 })
}

/// The colours actually used this frame, with theme fallbacks resolved.
pub struct Palette {
    pub bg: Color32,
    /// The gradient's bottom colour, when the background is a gradient.
    pub bg2: Option<Color32>,
    pub grid_v: Color32,
    pub grid_h: Color32,
    pub crosshair: Color32,
    pub scale_text: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub border: Color32,
    pub label_bg: Color32,
}

impl ChartStyle {
    /// The colours that belong to the app theme.
    pub fn colors(&self) -> ThemeColors {
        ThemeColors {
            up_body: self.up_body,
            down_body: self.down_body,
            up_border: self.up_border,
            down_border: self.down_border,
            up_wick: self.up_wick,
            down_wick: self.down_wick,
            line_color: self.line_color,
            area_top: self.area_top,
            area_bottom: self.area_bottom,
            baseline_up: self.baseline_up,
            baseline_down: self.baseline_down,
            background: self.background,
            gradient: self.gradient,
            background2: self.background2,
            grid_vert: self.grid_vert,
            grid_horz: self.grid_horz,
            crosshair: self.crosshair,
            scale_text: self.scale_text,
            pre_market_color: self.pre_market_color,
            after_hours_color: self.after_hours_color,
            overnight_color: self.overnight_color,
            pre_market_label_color: self.pre_market_label_color,
            after_hours_label_color: self.after_hours_label_color,
            overnight_label_color: self.overnight_label_color,
        }
    }

    pub fn set_colors(&mut self, c: ThemeColors) {
        self.up_body = c.up_body;
        self.down_body = c.down_body;
        self.up_border = c.up_border;
        self.down_border = c.down_border;
        self.up_wick = c.up_wick;
        self.down_wick = c.down_wick;
        self.line_color = c.line_color;
        self.area_top = c.area_top;
        self.area_bottom = c.area_bottom;
        self.baseline_up = c.baseline_up;
        self.baseline_down = c.baseline_down;
        self.background = c.background;
        self.gradient = c.gradient;
        self.background2 = c.background2;
        self.grid_vert = c.grid_vert;
        self.grid_horz = c.grid_horz;
        self.crosshair = c.crosshair;
        self.scale_text = c.scale_text;
        self.pre_market_color = c.pre_market_color;
        self.after_hours_color = c.after_hours_color;
        self.overnight_color = c.overnight_color;
        self.pre_market_label_color = c.pre_market_label_color;
        self.after_hours_label_color = c.after_hours_label_color;
        self.overnight_label_color = c.overnight_label_color;
    }

    /// The colour of these extended hours' price label and line, icon and
    /// name on this chart.
    pub fn session_color(&self, t: &Theme, e: Extended) -> Color32 {
        let pick = match e {
            Extended::Pre => self.pre_market_label_color,
            Extended::Post => self.after_hours_label_color,
            Extended::Night => self.overnight_label_color,
        };
        pick.map_or_else(|| super::extended_color(t, e), c32)
    }

    /// The colour behind their bars, as picked: `session_stripe` before it's
    /// made faint.
    pub fn session_background(&self, e: Extended) -> Rgba {
        let (pick, usual) = match e {
            Extended::Pre => (self.pre_market_color, 0xFF9900),
            Extended::Post => (self.after_hours_color, 0x2666FF),
            Extended::Night => (self.overnight_color, 0x9966FF),
        };
        pick.unwrap_or(Rgba::hex(usual))
    }

    /// Their stripes behind the bars, always faint.
    pub fn session_stripe(&self, e: Extended) -> Color32 {
        const FAINT: u32 = 0x14;
        let c = self.session_background(e);
        let faint = (FAINT * u32::from(c.a()) + 127) / 255;
        Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), faint as u8)
    }

    /// Makes the colours the app theme `t`'s (and its way of up/down
    /// colours, `Theme::look`): the ones set for it before, else its own
    /// look. Those set for the look it leaves are kept for when it comes
    /// back. Colours never set for any theme (the defaults, or a chart from
    /// before themes kept their own) take the theme's look. Returns whether
    /// anything changed.
    pub fn follow_theme(&mut self, t: &Theme) -> bool {
        let key = t.look();
        // The theme itself, not one part way through a change of theme.
        let t = Theme::by_look(&key);
        match self.colors_theme.clone() {
            Some(n) if n == key => false,
            None => {
                if self.colors() == ChartStyle::default().colors() {
                    self.set_colors(ThemeColors::of(&t));
                }
                self.by_theme.remove(&key);
                self.colors_theme = Some(key);
                true
            }
            Some(old) => {
                let now = self.colors();
                if now == ThemeColors::of(&Theme::by_look(&old)) {
                    self.by_theme.remove(&old);
                } else {
                    self.by_theme.insert(old, now);
                }
                let next = self.by_theme.remove(&key).unwrap_or_else(|| ThemeColors::of(&t));
                self.set_colors(next);
                self.colors_theme = Some(key);
                true
            }
        }
    }

    /// How this chart type changes the bars; box sizes from `raw` (ATR by
    /// default, as TradingView).
    pub fn transform(&self, raw: &[opentern_core::Bar]) -> Transform {
        let boxed = || {
            self.box_size
                .filter(|v| *v > 0.0)
                .unwrap_or_else(|| super::transform::atr(raw, self.atr_length as usize))
        };
        match self.kind {
            SeriesKind::HeikinAshi => Transform::HeikinAshi,
            SeriesKind::Renko => Transform::Renko(boxed()),
            SeriesKind::LineBreak => Transform::LineBreak(self.line_break.max(1) as usize),
            SeriesKind::Kagi => Transform::Kagi(boxed()),
            SeriesKind::PointFigure => Transform::PointFigure(boxed(), self.pnf_reversal.max(1) as usize),
            _ => Transform::None,
        }
    }

    /// What decides the transform (a change means rebuilding the bars).
    pub fn transform_key(&self) -> String {
        match self.kind {
            SeriesKind::HeikinAshi => "ha".into(),
            SeriesKind::Renko | SeriesKind::Kagi => {
                format!("{:?}{:?}{}", self.kind, self.box_size, self.atr_length)
            }
            SeriesKind::PointFigure => {
                format!("pnf{:?}{}{}", self.box_size, self.atr_length, self.pnf_reversal)
            }
            SeriesKind::LineBreak => format!("lb{}", self.line_break),
            _ => String::new(),
        }
    }

    pub fn palette(&self, t: &Theme) -> Palette {
        let grid = crate::motion::lerp_color(t.bg, t.border, if t.dark { 0.55 } else { 0.6 });
        Palette {
            bg: self.background.map(c32).unwrap_or(t.bg),
            bg2: self
                .gradient
                .then(|| self.background2.map(c32).unwrap_or_else(|| default_bottom(t))),
            grid_v: self.grid_vert.map(c32).unwrap_or(grid),
            grid_h: self.grid_horz.map(c32).unwrap_or(grid),
            crosshair: self.crosshair.map(c32).unwrap_or(t.text3),
            scale_text: self.scale_text.map(c32).unwrap_or(t.text2),
            text: t.text,
            text2: t.text2,
            border: t.border,
            label_bg: if t.dark {
                Color32::from_rgb(0x36, 0x3A, 0x45)
            } else {
                Color32::from_rgb(0x13, 0x17, 0x22)
            },
        }
    }
}

/// One plot's look. `None` follows the script (its declared value, or
/// the one its inputs give); `Some` is the user's own choice.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlotLook {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    pub colors: Vec<Rgba>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<PlotStyle>,
    /// Solid, dashed or dotted (issue #148).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_style: Option<LineStyle>,
}

impl PlotLook {
    /// `spec` is the plot as its inputs resolve it. A plot the script
    /// marks `editable=false` keeps the script's look.
    pub fn style(&self, spec: &PlotSpec) -> PlotStyle {
        self.style.filter(|_| spec.editable()).unwrap_or(spec.style)
    }

    pub fn width(&self, spec: &PlotSpec) -> u8 {
        self.width.filter(|_| spec.editable()).unwrap_or(spec.width)
    }

    /// Whether its style draws a line, which can be dashed or dotted (a
    /// script's area draws one along its edge).
    pub fn draws_line(&self, spec: &PlotSpec) -> bool {
        let style = self.style(spec);
        matches!(
            style,
            PlotStyle::Line
                | PlotStyle::LineBr
                | PlotStyle::StepLine
                | PlotStyle::StepLineDiamond
                | PlotStyle::StepLineBr
        ) || (style == PlotStyle::Area && spec.options.is_some())
    }

    /// The line's dashes: the user's, else the script's `linestyle`.
    pub fn line_style(&self, spec: &PlotSpec) -> LineStyle {
        self.line_style
            .filter(|_| spec.editable())
            .unwrap_or_else(|| spec.options.as_ref().map_or(LineStyle::Solid, |o| o.linestyle))
    }

    /// Where the plot shows. Ticking a plot on in the Style tab shows it
    /// everywhere, unticking hides it everywhere.
    pub fn display(&self, spec: &PlotSpec) -> Display {
        match self.visible.filter(|_| spec.editable()) {
            Some(true) => Display::ALL,
            Some(false) => Display::NONE,
            None => spec.display(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HLineLook {
    pub visible: bool,
    pub value: f64,
    pub color: Rgba,
    pub style: LineStyle,
    pub width: u8,
}

/// One fill's look; `visible: None` follows the script.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FillLook {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    pub colors: Vec<Rgba>,
}

impl FillLook {
    /// `resolved`: whether the script shows it with the current inputs.
    pub fn visible(&self, resolved: bool) -> bool {
        self.visible.unwrap_or(resolved)
    }
}

/// One indicator's Style tab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyLook {
    pub plots: Vec<PlotLook>,
    pub hlines: Vec<HLineLook>,
    pub fills: Vec<FillLook>,
    #[serde(default = "yes")]
    pub labels_on_scale: bool,
    #[serde(default)]
    pub precision: Option<u8>,
    /// Shown on seconds, minutes, hours, days, weeks, months intervals
    /// (the Visibility tab).
    #[serde(default = "all_units")]
    pub intervals: [bool; 6],
    /// Volume's bars in the chart's up and down colours: what they were last
    /// set to, so a change made in the Style tab stops them following.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar_colors: Option<Vec<Rgba>>,
    /// 1 since plot and fill settings became optional (Dec 2026). A look
    /// saved before holds every value, so `fitted` keeps only the ones
    /// that differ from the script's.
    #[serde(default)]
    pub version: u8,
}

const LOOK_VERSION: u8 = 1;

fn yes() -> bool {
    true
}

fn all_units() -> [bool; 6] {
    [true; 6]
}

pub const UNIT_NAMES: [&str; 6] = [
    nt!("Seconds"),
    nt!("Minutes"),
    nt!("Hours"),
    nt!("Days"),
    nt!("Weeks"),
    nt!("Months"),
];

pub fn unit_index(u: opentern_core::Unit) -> usize {
    use opentern_core::Unit::*;
    match u {
        Second => 0,
        Minute => 1,
        Hour => 2,
        Day => 3,
        Week => 4,
        Month => 5,
    }
}

impl StudyLook {
    pub fn defaults(meta: &Meta) -> StudyLook {
        StudyLook {
            plots: meta
                .plots
                .iter()
                .map(|p| PlotLook {
                    visible: None,
                    colors: p.colors.iter().map(|c| c.1).collect(),
                    width: None,
                    style: None,
                    line_style: None,
                })
                .collect(),
            hlines: meta
                .hlines
                .iter()
                .map(|h| HLineLook {
                    visible: h.visible,
                    value: h.value,
                    color: h.color,
                    style: h.style,
                    width: h.width,
                })
                .collect(),
            fills: meta
                .fills
                .iter()
                .map(|f| FillLook {
                    visible: None,
                    colors: f.colors.iter().map(|c| c.1).collect(),
                })
                .collect(),
            labels_on_scale: true,
            precision: None,
            intervals: all_units(),
            bar_colors: None,
            version: LOOK_VERSION,
        }
    }

    /// Fits a saved look to the study's current shape (a plot added in a
    /// newer version keeps its default; extra saved entries are dropped).
    pub fn fitted(&self, meta: &Meta, inputs: &Inputs) -> StudyLook {
        let mut d = StudyLook::defaults(meta);
        for ((a, b), spec) in d.plots.iter_mut().zip(&self.plots).zip(&meta.plots) {
            let resolved = spec.resolved(inputs);
            if !resolved.as_ref().unwrap_or(spec).editable() || a.colors.len() != b.colors.len() {
                continue;
            }
            a.colors.clone_from(&b.colors);
            // Layouts saved before these were optional hold the declared
            // value; only a different one is the user's choice. Pine's
            // "with breaks" styles used to be saved as their plain ones.
            let older_plain = |style| {
                matches!(
                    (spec.style, style),
                    (PlotStyle::AreaBr, PlotStyle::Area)
                        | (PlotStyle::StepLineBr | PlotStyle::StepLineDiamond, PlotStyle::StepLine)
                )
            };
            a.visible = b.visible;
            a.width = b.width;
            a.style = b.style;
            a.line_style = b.line_style;
            if self.version < LOOK_VERSION {
                a.visible = a.visible.filter(|v| *v != spec.display().contains(Display::PANE));
                a.width = a.width.filter(|w| *w != spec.width);
                a.style = a.style.filter(|s| *s != spec.style && !older_plain(*s));
            }
        }
        for ((a, b), spec) in d.hlines.iter_mut().zip(&self.hlines).zip(&meta.hlines) {
            if spec.editable {
                *a = b.clone();
            }
        }
        for ((a, b), spec) in d.fills.iter_mut().zip(&self.fills).zip(&meta.fills) {
            if a.colors.len() == b.colors.len() {
                a.colors.clone_from(&b.colors);
                a.visible = b.visible.filter(|v| self.version == LOOK_VERSION || *v != spec.visible);
            }
        }
        d.labels_on_scale = self.labels_on_scale;
        d.precision = self.precision;
        d.intervals = self.intervals;
        d.bar_colors = self.bar_colors.clone();
        d
    }

    /// Volume's bars take the chart's up and down colours (half see-through,
    /// as its own defaults are), until other colours are picked for them.
    /// Returns whether it changed.
    pub fn follow_bars(&mut self, meta: &Meta, up: Rgba, down: Rgba) -> bool {
        let Some(plot) = self.plots.first_mut().filter(|_| meta.id == "volume") else {
            return false;
        };
        let want = vec![up.transp(50), down.transp(50)];
        let own: Vec<Rgba> = meta.plots[0].colors.iter().map(|c| c.1).collect();
        let following = match &self.bar_colors {
            Some(last) => plot.colors == *last,
            // Never changed from its defaults (a chart from before).
            None => plot.colors == own,
        };
        if !following {
            let changed = self.bar_colors.is_some();
            self.bar_colors = None;
            return changed;
        }
        if plot.colors == want && self.bar_colors.as_ref() == Some(&want) {
            return false;
        }
        plot.colors = want.clone();
        self.bar_colors = Some(want);
        true
    }
}

/// Small drawn icons for the chart types (the icon font has a generic bar
/// chart for most of them). `r` is the icon's square; strokes follow
/// `color`.
pub fn paint_kind_icon(p: &egui::Painter, r: egui::Rect, kind: SeriesKind, color: Color32) {
    use egui::{CornerRadius, Stroke, StrokeKind, pos2};
    let s = Stroke::new(1.4, color);
    let thin = Stroke::new(1.2, color);
    // Coordinates on a 16-unit grid inside `r`.
    let u = r.width() / 16.0;
    let at = |x: f32, y: f32| pos2(r.left() + x * u, r.top() + y * u);
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| egui::Rect::from_min_max(at(x0, y0), at(x1, y1));
    let line = |pts: &[(f32, f32)], st: Stroke| {
        p.add(egui::Shape::line(pts.iter().map(|(x, y)| at(*x, *y)).collect(), st));
    };
    let candle = |x: f32, top: f32, bot: f32, b0: f32, b1: f32, filled: bool| {
        p.line_segment([at(x, top), at(x, bot)], thin);
        let body = rect(x - 2.0, b0, x + 2.0, b1);
        if filled {
            p.rect_filled(body, CornerRadius::same(1), color);
        } else {
            p.rect(
                body,
                CornerRadius::same(1),
                Color32::TRANSPARENT,
                thin,
                StrokeKind::Inside,
            );
        }
    };
    match kind {
        SeriesKind::Bars => {
            for (x, t, b, o, c) in [(5.0, 3.0, 12.0, 10.0, 5.0), (11.0, 5.0, 14.0, 7.0, 12.0)] {
                p.line_segment([at(x, t), at(x, b)], s);
                p.line_segment([at(x - 2.5, o), at(x, o)], s);
                p.line_segment([at(x, c), at(x + 2.5, c)], s);
            }
        }
        SeriesKind::Candles => {
            candle(5.0, 2.0, 13.0, 4.0, 10.0, true);
            candle(11.0, 4.0, 15.0, 6.0, 12.0, true);
        }
        SeriesKind::HollowCandles => {
            candle(5.0, 2.0, 13.0, 4.0, 10.0, false);
            candle(11.0, 4.0, 15.0, 6.0, 12.0, true);
        }
        SeriesKind::HeikinAshi => {
            // Three rising candles with no lower wicks: HA's smooth trend.
            candle(3.0, 8.0, 15.0, 9.5, 15.0, true);
            candle(8.0, 4.5, 11.5, 6.0, 11.5, true);
            candle(13.0, 1.0, 8.0, 2.5, 8.0, true);
        }
        SeriesKind::Columns => {
            for (x, h) in [(3.0, 8.0), (7.0, 4.0), (11.0, 10.0)] {
                p.rect_filled(rect(x, 14.0 - h, x + 2.6, 14.0), CornerRadius::same(1), color);
            }
            p.line_segment([at(1.0, 14.5), at(15.0, 14.5)], thin);
        }
        SeriesKind::HighLow => {
            for (x, t, b) in [(3.5, 6.0, 13.0), (8.0, 2.0, 10.0), (12.5, 5.0, 12.0)] {
                p.rect_filled(rect(x - 1.2, t, x + 1.2, b), CornerRadius::same(1), color);
            }
        }
        SeriesKind::Line => line(&[(1.5, 12.0), (5.5, 7.0), (9.0, 10.0), (14.5, 3.5)], s),
        SeriesKind::LineMarkers => {
            let pts = [(2.0, 12.0), (6.0, 7.0), (10.0, 10.0), (14.0, 4.0)];
            line(&pts, thin);
            for (x, y) in pts {
                p.circle_filled(at(x, y), 1.6 * u, color);
            }
        }
        SeriesKind::StepLine => line(
            &[
                (1.0, 12.0),
                (5.0, 12.0),
                (5.0, 7.0),
                (10.0, 7.0),
                (10.0, 4.0),
                (15.0, 4.0),
            ],
            s,
        ),
        SeriesKind::Area => {
            let pts = [(1.5, 11.0), (5.5, 6.0), (9.0, 9.0), (14.5, 3.5)];
            let mut poly: Vec<egui::Pos2> = pts.iter().map(|(x, y)| at(*x, *y)).collect();
            poly.push(at(14.5, 14.5));
            poly.push(at(1.5, 14.5));
            // Fill as a fan of triangles from the bottom left (the outline
            // isn't convex).
            let fill = color.gamma_multiply(0.35);
            let mut mesh = egui::Mesh::default();
            for q in &poly {
                mesh.colored_vertex(*q, fill);
            }
            let n = poly.len() as u32;
            for k in 1..n - 1 {
                mesh.add_triangle(n - 1, k - 1, k);
            }
            p.add(mesh);
            line(&pts, s);
        }
        SeriesKind::Baseline => {
            let y = 8.0;
            let mut x = 1.0;
            while x < 15.0 {
                p.line_segment([at(x, y), at((x + 1.5).min(15.0), y)], thin);
                x += 3.0;
            }
            line(&[(1.5, 12.0), (5.5, 9.5), (9.0, 5.0), (14.5, 3.0)], s);
        }
        SeriesKind::Renko => {
            for (k, (x, y)) in [(1.0, 10.0), (5.5, 5.5), (10.0, 1.0)].into_iter().enumerate() {
                let b = rect(x, y, x + 5.0, y + 5.0);
                if k == 1 {
                    p.rect(b, CornerRadius::same(1), Color32::TRANSPARENT, thin, StrokeKind::Inside);
                } else {
                    p.rect_filled(b, CornerRadius::same(1), color);
                }
            }
        }
        SeriesKind::LineBreak => {
            for (x, t, b) in [(1.0, 7.0, 15.0), (5.75, 3.5, 10.0), (10.5, 1.0, 6.5)] {
                p.rect(
                    rect(x, t, x + 4.5, b),
                    CornerRadius::same(1),
                    Color32::TRANSPARENT,
                    thin,
                    StrokeKind::Inside,
                );
            }
        }
        SeriesKind::Kagi => {
            line(&[(2.0, 13.0), (2.0, 5.0), (7.0, 5.0), (7.0, 10.0)], thin);
            line(
                &[(7.0, 10.0), (11.0, 10.0), (11.0, 2.5), (14.5, 2.5)],
                Stroke::new(2.4, color),
            );
        }
        SeriesKind::Footprint => {
            // Rows either side of a bar, as long as what traded there.
            p.line_segment([at(8.0, 1.5), at(8.0, 14.5)], thin);
            for (y, l, r) in [(2.5, 2.5, 4.5), (6.5, 5.5, 6.0), (10.5, 4.0, 2.5)] {
                p.rect_filled(rect(6.6 - l, y, 6.6, y + 2.8), CornerRadius::ZERO, color);
                p.rect_filled(rect(9.4, y, 9.4 + r, y + 2.8), CornerRadius::ZERO, color);
            }
        }
        SeriesKind::PointFigure => {
            let x = |cx: f32, cy: f32| {
                p.line_segment([at(cx - 1.6, cy - 1.6), at(cx + 1.6, cy + 1.6)], thin);
                p.line_segment([at(cx - 1.6, cy + 1.6), at(cx + 1.6, cy - 1.6)], thin);
            };
            x(4.0, 11.5);
            x(4.0, 7.5);
            x(4.0, 3.5);
            for cy in [5.5, 9.5, 13.0] {
                p.circle_stroke(at(11.0, cy), 1.7 * u, thin);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each theme keeps its own colours; one never set takes the theme's.
    #[test]
    fn colours_are_kept_per_theme() {
        let mut s = ChartStyle::default();
        assert!(s.follow_theme(&Theme::by_name("Tern Dark")));
        let dark = Theme::by_name("Tern Dark");
        assert_eq!(s.up_body, rgba(dark.pos), "the theme's up colour");
        assert!(!s.follow_theme(&Theme::by_name("Tern Dark")), "nothing to do");

        // Set for the dark theme, then off to a light one and back.
        s.up_body = Rgba::hex(0xFFFFFF);
        s.background = Some(Rgba::hex(0x101820));
        s.follow_theme(&Theme::by_name("Tern Light"));
        let light = Theme::by_name("Tern Light");
        assert_eq!(s.up_body, rgba(light.pos));
        assert_eq!(s.background, None, "the canvas follows the light theme");
        s.down_body = Rgba::hex(0x333333);
        s.follow_theme(&Theme::by_name("Tern Dark"));
        assert_eq!(s.up_body, Rgba::hex(0xFFFFFF), "the dark look comes back");
        assert_eq!(s.background, Some(Rgba::hex(0x101820)));
        s.follow_theme(&Theme::by_name("Tern Light"));
        assert_eq!(s.down_body, Rgba::hex(0x333333), "and the light one");

        // A chart from before: its colours are the current theme's.
        let mut old: ChartStyle = serde_json::from_str(r#"{"up_body":4294967295}"#).unwrap();
        old.follow_theme(&Theme::by_name("Midnight"));
        assert_eq!(old.up_body, Rgba(4294967295));
        let back: ChartStyle = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }

    /// Red up flips a chart's bars like a change of theme: its own look
    /// flips, and colours set for either way come back with it.
    #[test]
    fn red_up_flips_the_bars_and_keeps_custom_colours() {
        let green = Theme::by_name("Tern Dark");
        let red = Theme { red_up: true, ..green };
        assert!(Theme::by_look(&red.look()).red_up);
        assert!(!Theme::by_look(&green.look()).red_up);

        let mut s = ChartStyle::default();
        s.follow_theme(&green);
        assert_eq!((s.up_body, s.down_body), (rgba(green.pos), rgba(green.neg)));
        assert!(s.follow_theme(&red), "flipping is a change");
        assert_eq!((s.up_body, s.down_body), (rgba(green.neg), rgba(green.pos)));
        assert_eq!((s.up_wick, s.baseline_up), (rgba(green.neg), rgba(green.neg)));

        // Custom colours set with red up stay with red up.
        s.up_body = Rgba::hex(0xFFD700);
        s.follow_theme(&green);
        assert_eq!(s.up_body, rgba(green.pos), "green up's own look");
        s.follow_theme(&red);
        assert_eq!(s.up_body, Rgba::hex(0xFFD700), "red up's custom colour is back");

        // A chart saved before the setting (keyed by the theme's name) is
        // green up, and flips the same way.
        let mut old = ChartStyle::default();
        old.follow_theme(&green);
        assert_eq!(old.colors_theme.as_deref(), Some("Tern Dark"));
        old.follow_theme(&red);
        assert_eq!(old.up_body, rgba(green.neg));
    }

    /// Volume follows the bars' colours until it's given its own.
    #[test]
    fn volume_follows_the_bars() {
        let meta = opentern_series::builtins::by_id("volume").unwrap();
        let mut look = StudyLook::defaults(meta);
        let (up, down) = (Rgba::hex(0x22AB94), Rgba::hex(0xF7525F));
        assert!(look.follow_bars(meta, up, down));
        assert_eq!(look.plots[0].colors, vec![up.transp(50), down.transp(50)]);
        assert!(!look.follow_bars(meta, up, down), "nothing to do");
        let white = Rgba::hex(0xFFFFFF);
        assert!(look.follow_bars(meta, white, down), "the bars changed");
        assert_eq!(look.plots[0].colors[0], white.transp(50));
        // Picked in the Style tab: kept from then on.
        look.plots[0].colors[0] = Rgba::hex(0x123456);
        look.follow_bars(meta, up, down);
        assert_eq!(look.plots[0].colors[0], Rgba::hex(0x123456));
        assert!(!look.follow_bars(meta, white, white));
        assert_eq!(look.plots[0].colors[0], Rgba::hex(0x123456));
    }
}
