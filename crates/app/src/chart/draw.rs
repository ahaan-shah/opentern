//! Drawings: the model, geometry, painting and hit-testing of TradingView's
//! drawing tools. Points are anchored by time and price, so a trend line
//! drawn on 1h stays put on 4h or 1D.

use super::paint::{XMap, YMap, styled_hline};
use super::style::c32;
use crate::format;
use crate::i18n::{nt, tr, trf};
use crate::icons::ph;
use crate::theme;
use egui::epaint::{PathShape, PathStroke};
use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};
use opentern_core::{Bar, Timeframe, Unit};
use opentern_series::Rgba;
use opentern_series::profile::volume_profile;
use opentern_series::study::LineStyle;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Tool {
    Cross,
    Eraser,
    /// Drag a range to zoom into it.
    Zoom,
    /// A quick measure (also Shift+drag): change, bars, time and volume
    /// between two points. Not saved; the next click clears it.
    Measure,
    TrendLine,
    Ray,
    ExtendedLine,
    Arrow,
    HorizontalLine,
    HorizontalRay,
    VerticalLine,
    CrossLine,
    ParallelChannel,
    FibRetracement,
    FibExtension,
    Pitchfork,
    Path,
    Triangle,
    LongPosition,
    ShortPosition,
    PriceRange,
    DateRange,
    DatePriceRange,
    Rectangle,
    Ellipse,
    Brush,
    Text,
    ArrowUp,
    ArrowDown,
    AnchoredVwap,
    FixedRangeVolumeProfile,
    AnchoredVolumeProfile,
    /// A linear regression of the closes between two times, with lines a
    /// number of standard deviations above and below.
    RegressionTrend,
    /// A trend line and a flat line over the same span (triangles, wedges).
    FlatTopBottom,
    /// Vertical lines at Fibonacci multiples of the bars between two points.
    FibTimeZone,
    /// A, B, C and D, with the ratios of the legs and where AB = CD.
    Abcd,
    /// Seven points, the neckline and its measured target.
    HeadShoulders,
    /// An Elliott impulse: the start and waves 1 to 5.
    ElliottImpulse,
    /// An Elliott correction: the start and waves A, B and C.
    ElliottCorrection,
    /// An Elliott triangle: the start and waves A to E.
    ElliottTriangle,
    /// A harmonic pattern: X, A, B, C and D, with the legs' ratios.
    Xabcd,
    /// A wide, see-through brush.
    Highlighter,
    /// Text in a bubble pointing at a spot.
    Callout,
    /// A bubble with the price at a spot.
    PriceLabel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Group {
    Cursors,
    Lines,
    Fib,
    Patterns,
    Forecast,
    Shapes,
    Text,
    Icons,
}

impl Group {
    pub const ALL: [Group; 8] = [
        Group::Cursors,
        Group::Lines,
        Group::Fib,
        Group::Patterns,
        Group::Forecast,
        Group::Shapes,
        Group::Text,
        Group::Icons,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Group::Cursors => nt!("Cursors"),
            Group::Lines => nt!("Trend line tools"),
            Group::Fib => nt!("Gann and Fibonacci tools"),
            Group::Patterns => nt!("Patterns"),
            Group::Forecast => nt!("Forecasting and measurement tools"),
            Group::Shapes => nt!("Geometric shapes"),
            Group::Text => nt!("Annotation tools"),
            Group::Icons => nt!("Icons"),
        }
    }

    pub fn tools(self) -> &'static [Tool] {
        use Tool::*;
        match self {
            Group::Cursors => &[Cross, Eraser],
            Group::Lines => &[
                TrendLine,
                Ray,
                ExtendedLine,
                Arrow,
                HorizontalLine,
                HorizontalRay,
                VerticalLine,
                CrossLine,
                ParallelChannel,
                RegressionTrend,
                FlatTopBottom,
            ],
            Group::Fib => &[FibRetracement, FibExtension, FibTimeZone, Pitchfork],
            Group::Patterns => &[
                Path,
                Triangle,
                Abcd,
                Xabcd,
                HeadShoulders,
                ElliottImpulse,
                ElliottCorrection,
                ElliottTriangle,
            ],
            Group::Forecast => &[
                LongPosition,
                ShortPosition,
                AnchoredVwap,
                FixedRangeVolumeProfile,
                AnchoredVolumeProfile,
                PriceRange,
                DateRange,
                DatePriceRange,
            ],
            Group::Shapes => &[Rectangle, Ellipse, Brush, Highlighter],
            Group::Text => &[Text, Callout, PriceLabel],
            Group::Icons => &[ArrowUp, ArrowDown],
        }
    }
}

impl Tool {
    /// The toolbar group the tool is in. Measure and Zoom have buttons of
    /// their own: no group (they used to count as Cursors', so picking one
    /// put it in the cross's place).
    pub fn group(self) -> Option<Group> {
        Group::ALL.into_iter().find(|g| g.tools().contains(&self))
    }

    /// Every tool, in the toolbar's order (the groups, then the bottom ones).
    pub const ALL: [Tool; 44] = {
        use Tool::*;
        [
            Cross,
            Eraser,
            TrendLine,
            Ray,
            ExtendedLine,
            Arrow,
            HorizontalLine,
            HorizontalRay,
            VerticalLine,
            CrossLine,
            ParallelChannel,
            RegressionTrend,
            FlatTopBottom,
            FibRetracement,
            FibExtension,
            FibTimeZone,
            Pitchfork,
            Path,
            Triangle,
            Abcd,
            Xabcd,
            HeadShoulders,
            ElliottImpulse,
            ElliottCorrection,
            ElliottTriangle,
            LongPosition,
            ShortPosition,
            AnchoredVwap,
            FixedRangeVolumeProfile,
            AnchoredVolumeProfile,
            PriceRange,
            DateRange,
            DatePriceRange,
            Rectangle,
            Ellipse,
            Brush,
            Highlighter,
            Text,
            Callout,
            PriceLabel,
            ArrowUp,
            ArrowDown,
            Measure,
            Zoom,
        ]
    };

    /// The tool's shortcut: TradingView's default where it has one (Alt T,
    /// H, V, C, F and Alt Shift R), else Alt Shift and a letter, clear of
    /// TradingView's other Alt keys (G, I, L, P, R, S, W, Z on their own).
    /// The default only: what a tool's key is now is in `keys::Keymap`.
    /// Tools TradingView gives no key, added once the Alt Shift letters ran
    /// out, have none ("": set one in Settings → Keyboard shortcuts).
    pub fn shortcut(self) -> &'static str {
        use Tool::*;
        match self {
            Cross => "Esc",
            TrendLine => "Alt T",
            HorizontalLine => "Alt H",
            VerticalLine => "Alt V",
            CrossLine => "Alt C",
            FibRetracement => "Alt F",
            Rectangle => "Alt Shift R",
            Eraser => "Alt Shift E",
            Zoom => "Alt Shift Z",
            Measure => "Alt Shift M",
            Ray => "Alt Shift Y",
            ExtendedLine => "Alt Shift X",
            Arrow => "Alt Shift W",
            HorizontalRay => "Alt Shift H",
            ParallelChannel => "Alt Shift C",
            FibExtension => "Alt Shift F",
            Pitchfork => "Alt Shift K",
            Path => "Alt Shift P",
            Triangle => "Alt Shift I",
            LongPosition => "Alt Shift L",
            ShortPosition => "Alt Shift S",
            PriceRange => "Alt Shift Q",
            DateRange => "Alt Shift D",
            DatePriceRange => "Alt Shift J",
            Ellipse => "Alt Shift O",
            Brush => "Alt Shift B",
            Text => "Alt Shift T",
            ArrowUp => "Alt Shift U",
            ArrowDown => "Alt Shift N",
            AnchoredVwap => "Alt Shift V",
            FixedRangeVolumeProfile => "Alt Shift G",
            AnchoredVolumeProfile => "Alt Shift A",
            RegressionTrend | FlatTopBottom | FibTimeZone | Abcd | HeadShoulders | ElliottImpulse
            | ElliottCorrection | ElliottTriangle | Xabcd | Highlighter | Callout | PriceLabel => "",
        }
    }

    pub fn name(self) -> &'static str {
        use Tool::*;
        match self {
            Cross => nt!("Cross"),
            Eraser => nt!("Eraser"),
            Zoom => nt!("Zoom in"),
            TrendLine => nt!("Trend line"),
            Ray => nt!("Ray"),
            ExtendedLine => nt!("Extended line"),
            Arrow => nt!("Arrow"),
            HorizontalLine => nt!("Horizontal line"),
            HorizontalRay => nt!("Horizontal ray"),
            VerticalLine => nt!("Vertical line"),
            CrossLine => nt!("Cross line"),
            ParallelChannel => nt!("Parallel channel"),
            FibRetracement => nt!("Fib retracement"),
            FibExtension => nt!("Trend-based fib extension"),
            Pitchfork => nt!("Pitchfork"),
            Path => nt!("Path"),
            Triangle => nt!("Triangle"),
            LongPosition => nt!("Long position"),
            ShortPosition => nt!("Short position"),
            Measure => nt!("Measure"),
            PriceRange => nt!("Price range"),
            DateRange => nt!("Date range"),
            DatePriceRange => nt!("Date and price range"),
            Rectangle => nt!("Rectangle"),
            Ellipse => nt!("Ellipse"),
            Brush => nt!("Brush"),
            Text => nt!("Text"),
            ArrowUp => nt!("Arrow mark up"),
            ArrowDown => nt!("Arrow mark down"),
            AnchoredVwap => nt!("Anchored VWAP"),
            FixedRangeVolumeProfile => nt!("Fixed range volume profile"),
            AnchoredVolumeProfile => nt!("Anchored volume profile"),
            RegressionTrend => nt!("Regression trend"),
            FlatTopBottom => nt!("Flat top/bottom"),
            FibTimeZone => nt!("Fib time zone"),
            Abcd => nt!("ABCD pattern"),
            HeadShoulders => nt!("Head and shoulders"),
            ElliottImpulse => nt!("Elliott impulse wave (1-2-3-4-5)"),
            ElliottCorrection => nt!("Elliott correction wave (A-B-C)"),
            ElliottTriangle => nt!("Elliott triangle wave (A-B-C-D-E)"),
            Xabcd => nt!("XABCD pattern"),
            Highlighter => nt!("Highlighter"),
            Callout => nt!("Callout"),
            PriceLabel => nt!("Price label"),
        }
    }

    pub fn icon(self) -> &'static str {
        use Tool::*;
        match self {
            Cross => ph::CROSSHAIR_SIMPLE,
            Eraser => ph::ERASER,
            Zoom => ph::MAGNIFYING_GLASS_PLUS,
            Measure => ph::RULER,
            TrendLine => ph::LINE_SEGMENT,
            Ray => ph::ARROW_UP_RIGHT,
            ExtendedLine => ph::ARROWS_HORIZONTAL,
            Arrow => ph::ARROW_UP_RIGHT,
            HorizontalLine => ph::MINUS,
            HorizontalRay => ph::ARROW_RIGHT,
            VerticalLine => ph::LINE_VERTICAL,
            CrossLine => ph::PLUS,
            ParallelChannel => ph::PARALLELOGRAM,
            FibRetracement => ph::ROWS,
            FibExtension => ph::LIST_DASHES,
            Pitchfork => ph::GIT_FORK,
            Path => ph::LINE_SEGMENTS,
            Triangle => ph::TRIANGLE,
            LongPosition => ph::TREND_UP,
            ShortPosition => ph::TREND_DOWN,
            PriceRange => ph::ARROWS_VERTICAL,
            DateRange => ph::ARROWS_HORIZONTAL,
            DatePriceRange => ph::RULER,
            Rectangle => ph::RECTANGLE,
            Ellipse => ph::CIRCLE,
            Brush => ph::PAINT_BRUSH,
            Text => ph::TEXT_T,
            ArrowUp => ph::ARROW_FAT_UP,
            ArrowDown => ph::ARROW_FAT_DOWN,
            AnchoredVwap => ph::ANCHOR_SIMPLE,
            FixedRangeVolumeProfile => ph::CHART_BAR_HORIZONTAL,
            AnchoredVolumeProfile => ph::ALIGN_LEFT,
            RegressionTrend => ph::CHART_SCATTER,
            FlatTopBottom => ph::ALIGN_TOP,
            FibTimeZone => ph::COLUMNS,
            Abcd => ph::WAVE_TRIANGLE,
            HeadShoulders => ph::MOUNTAINS,
            ElliottImpulse => ph::WAVE_SAWTOOTH,
            ElliottCorrection => ph::WAVE_SQUARE,
            ElliottTriangle => ph::TRIANGLE_DASHED,
            Xabcd => ph::BUTTERFLY,
            Highlighter => ph::HIGHLIGHTER,
            Callout => ph::CHAT_TEXT,
            PriceLabel => ph::TAG,
        }
    }

    /// Clicks needed to place it (0 = drawn by dragging, `usize::MAX` = until
    /// double-click).
    pub fn points(self) -> usize {
        use Tool::*;
        match self {
            Cross | Eraser | Zoom | Measure => 0,
            HorizontalLine
            | HorizontalRay
            | VerticalLine
            | CrossLine
            | Text
            | ArrowUp
            | ArrowDown
            | LongPosition
            | ShortPosition
            | AnchoredVwap
            | AnchoredVolumeProfile
            | PriceLabel => 1,
            ParallelChannel | FibExtension | Pitchfork | Triangle | FlatTopBottom => 3,
            Abcd | ElliottCorrection => 4,
            Xabcd => 5,
            ElliottImpulse | ElliottTriangle => 6,
            HeadShoulders => 7,
            Path => usize::MAX,
            Brush | Highlighter => 0,
            _ => 2,
        }
    }

    /// The point a line's point `k` is straightened against (held Shift
    /// locks it to steps of 45° from there): its neighbour along the
    /// line. Only tools whose points are joined by lines; a channel's and
    /// a flat top's third point sets a width, not a line.
    pub fn straight_from(self, k: usize) -> Option<usize> {
        use Tool::*;
        let joined = match self {
            TrendLine | Ray | ExtendedLine | Arrow | FibRetracement | FibExtension | Path | Triangle | Abcd | Xabcd
            | HeadShoulders | ElliottImpulse | ElliottCorrection | ElliottTriangle => true,
            ParallelChannel | FlatTopBottom => k < 2,
            _ => false,
        };
        joined.then_some(if k == 0 { 1 } else { k - 1 })
    }

    /// Tools with a second colour on their bar: a fill, or (positions,
    /// volume profiles) the colour of their other side.
    pub fn two_colors(self) -> bool {
        use Tool::*;
        matches!(
            self,
            Rectangle
                | Ellipse
                | Triangle
                | ParallelChannel
                | PriceRange
                | DateRange
                | DatePriceRange
                | LongPosition
                | ShortPosition
                | FixedRangeVolumeProfile
                | AnchoredVolumeProfile
                | RegressionTrend
                | FlatTopBottom
                | Abcd
                | Xabcd
                | HeadShoulders
        )
    }

    /// Drawn by dragging, point after point (the brushes).
    pub fn is_brush(self) -> bool {
        matches!(self, Tool::Brush | Tool::Highlighter)
    }

    /// Tools that are text, with a size and weight instead of a line.
    pub fn is_text(self) -> bool {
        matches!(self, Tool::Text | Tool::Callout | Tool::PriceLabel)
    }

    /// Tools with a list of levels (the Levels panel).
    pub fn has_levels(self) -> bool {
        matches!(
            self,
            Tool::FibRetracement | Tool::FibExtension | Tool::FibTimeZone | Tool::Pitchfork
        )
    }

    /// Lines that can show their stats (change, bars, time and angle).
    pub fn has_stats(self) -> bool {
        matches!(self, Tool::TrendLine | Tool::Ray | Tool::ExtendedLine | Tool::Arrow)
    }

    pub fn is_drawing(self) -> bool {
        !matches!(self, Tool::Cross | Tool::Eraser | Tool::Zoom | Tool::Measure)
    }

    pub fn key(self) -> String {
        format!("{self:?}")
    }

    /// The tool whose `key()` this is.
    pub fn from_key(key: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.key() == key)
    }
}

/// The favourite tools a new workspace starts with: a few of the most used.
pub const DEFAULT_FAVORITE_TOOLS: [Tool; 5] = [
    Tool::TrendLine,
    Tool::HorizontalLine,
    Tool::Rectangle,
    Tool::FibRetracement,
    Tool::Text,
];

/// A point on the chart.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    /// Bar open time (ms), possibly past the last bar.
    pub t: i64,
    pub p: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DrawStyle {
    pub color: Rgba,
    pub width: u8,
    pub line: LineStyle,
    pub fill: Rgba,
    pub extend_left: bool,
    pub extend_right: bool,
    pub font: u8,
    pub labels: bool,
    /// Fib retracement and extension levels; none means the standard
    /// ones (`FibLevel::standard`), so older drawings need no migration.
    /// An empty list is a Fib whose levels were all removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub levels: Option<Vec<FibLevel>>,
    /// Bold text (the Text tool, and the text on lines and boxes).
    pub bold: bool,
    /// Italic text, the same way.
    pub italic: bool,
    /// The colour of a line's or a box's text; none follows the line (a
    /// callout's is white then).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_color: Option<Rgba>,
    /// The Text tool's turn on screen, in degrees (clockwise).
    pub angle: f32,
    /// Where a line's or a box's text sits; none is the tool's usual place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_at: Option<TextAt>,
    /// Long and short positions: the account and risk that size them;
    /// none is `Sizing::default()`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sizing: Option<Sizing>,
    /// Lines: a label with the change, bars, time and angle (TradingView's
    /// Info line is a trend line with this on). Long and short positions:
    /// the size box shows even when the position isn't selected or
    /// pointed at (TradingView's "Always show stats").
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stats: bool,
    /// Pitchforks: where the median starts.
    #[serde(skip_serializing_if = "Fork::is_original")]
    pub fork: Fork,
    /// Pitchforks: the bands between levels shaded in their colours.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
    /// Regression trend: how many standard deviations its outer lines sit
    /// from the middle; none is 2.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deviation: Option<f64>,
    /// The background's opacity in percent (issue #109): the bands between
    /// a Fib's or a pitchfork's levels and a position's zones. 0 is none
    /// (TradingView's Background off); none is the tool's usual
    /// (`usual_shade`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shade: Option<u8>,
    /// The Text tool and callouts: how wide the text runs before it wraps,
    /// in font sizes, so sizing the text keeps its lines. None is as wide
    /// as its longest line (issue #160).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrap: Option<f32>,
}

/// A pitchfork's style, as TradingView's: where its median line starts.
/// Original: at the first point. Schiff: halfway in price between the
/// first and second points, at the first's time. Modified Schiff: halfway
/// between them in time and price. The tines always run through the
/// second and third points, parallel to the median.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fork {
    #[default]
    Original,
    Schiff,
    ModifiedSchiff,
}

impl Fork {
    pub const ALL: [Fork; 3] = [Fork::Original, Fork::Schiff, Fork::ModifiedSchiff];

    fn is_original(&self) -> bool {
        *self == Fork::Original
    }

    pub fn name(self) -> &'static str {
        match self {
            Fork::Original => nt!("Original"),
            Fork::Schiff => nt!("Schiff"),
            Fork::ModifiedSchiff => nt!("Modified Schiff"),
        }
    }
}

/// How a long or short position is sized, as TradingView's tool: the
/// account, the risk (a share of it or an amount) and the lot size the
/// quantity rounds down to (0: any).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sizing {
    pub account: f64,
    pub risk: f64,
    pub risk_pct: bool,
    pub lot: f64,
}

impl Default for Sizing {
    fn default() -> Self {
        Sizing {
            account: 10_000.0,
            risk: 1.0,
            risk_pct: true,
            lot: 0.0,
        }
    }
}

impl Sizing {
    /// The quantity for an entry and a stop, and the risk it then takes
    /// (after rounding to the lot). None when entry and stop meet.
    pub fn qty(&self, entry: f64, stop: f64) -> Option<(f64, f64)> {
        let per = (entry - stop).abs();
        let amount = if self.risk_pct {
            self.account * self.risk / 100.0
        } else {
            self.risk
        };
        // NaN fails these too.
        if per.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
            || amount.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
            || !amount.is_finite()
        {
            return None;
        }
        let mut q = amount / per;
        if self.lot > 0.0 {
            q = (q / self.lot + 1e-9).floor() * self.lot;
        }
        Some((q, q * per))
    }

    /// A quantity as it's read: to the lot's decimals, else by its size.
    pub fn qty_text(&self, q: f64) -> String {
        let d = if self.lot > 0.0 {
            (0..8)
                .find(|&d| ((self.lot * 10f64.powi(d)).round() - self.lot * 10f64.powi(d)).abs() < 1e-9)
                .unwrap_or(8) as usize
        } else if q >= 100.0 {
            0
        } else if q >= 1.0 {
            2
        } else {
            4
        };
        format::price(q, d)
    }
}

/// Where the text on a line or a box sits: along it (left, middle,
/// right) and to its side (above, on it or inside, below).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextAt {
    pub along: Along,
    pub side: Side,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Along {
    Start,
    Middle,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Above,
    On,
    Below,
}

impl TextAt {
    /// Where the tool puts its text until it's moved.
    pub fn usual(tool: Tool) -> TextAt {
        use Tool::*;
        let (along, side) = match tool {
            HorizontalLine | HorizontalRay | CrossLine => (Along::End, Side::Above),
            Rectangle => (Along::Start, Side::Above),
            _ => (Along::Middle, Side::Above),
        };
        TextAt { along, side }
    }
}

/// One level of a Fib retracement or extension.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FibLevel {
    pub value: f64,
    pub color: Rgba,
    pub on: bool,
}

impl FibLevel {
    /// TradingView's levels for the tool. The retracement starts with
    /// those above 1 off, as it has always been drawn here. A time zone's
    /// take the drawing's colour (`DrawStyle::standard_levels`).
    pub fn standard(tool: Tool) -> Vec<FibLevel> {
        let list: &[(f64, u32)] = match tool {
            Tool::Pitchfork => &PITCHFORK_LEVELS,
            Tool::FibTimeZone => &TIME_ZONES,
            _ => &FIB_LEVELS,
        };
        list.iter()
            .map(|&(value, col)| FibLevel {
                value,
                color: Rgba::hex(col),
                on: match tool {
                    Tool::FibRetracement => value <= 1.0,
                    // TradingView's: halfway and the tines.
                    Tool::Pitchfork => value == 0.5 || value == 1.0,
                    _ => true,
                },
            })
            .collect()
    }
}

/// A pitchfork's levels: fractions of the distance from the median to a
/// tine (1 is the tines), on both sides.
pub const PITCHFORK_LEVELS: [(f64, u32); 9] = [
    (0.25, 0xFFB74D),
    (0.382, 0x81C784),
    (0.5, 0x089981),
    (0.618, 0x089981),
    (0.75, 0x00BCD4),
    (1.0, 0x2962FF),
    (1.5, 0x9575CD),
    (1.75, 0xE91E63),
    (2.0, 0xF23645),
];

/// Fib time zones: multiples of the bars between the two points.
pub const TIME_ZONES: [(f64, u32); 11] = [
    (0.0, 0),
    (1.0, 0),
    (2.0, 0),
    (3.0, 0),
    (5.0, 0),
    (8.0, 0),
    (13.0, 0),
    (21.0, 0),
    (34.0, 0),
    (55.0, 0),
    (89.0, 0),
];

impl DrawStyle {
    /// The levels to draw, in the order they were set.
    pub fn fib_levels(&self, tool: Tool) -> Vec<FibLevel> {
        match &self.levels {
            Some(l) => l.clone(),
            // A pitchfork drawn before levels: its tines, in its colour.
            None if tool == Tool::Pitchfork => vec![FibLevel {
                value: 1.0,
                color: self.color,
                on: true,
            }],
            None => self.standard_levels(tool),
        }
    }

    /// Whether the levels are kept even when they're the standard ones: a
    /// pitchfork's are, as none means one drawn before levels.
    pub fn keeps_levels(tool: Tool) -> bool {
        tool == Tool::Pitchfork
    }

    /// The tool's standard levels for this style: a time zone's are all in
    /// the drawing's colour, so they follow it until the levels are edited.
    pub fn standard_levels(&self, tool: Tool) -> Vec<FibLevel> {
        let mut v = FibLevel::standard(tool);
        if tool == Tool::FibTimeZone {
            for l in &mut v {
                l.color = self.color;
            }
        }
        v
    }

    /// The background's opacity, 0 to 1 (`shade`).
    pub fn shade(&self, tool: Tool) -> f32 {
        self.shade.unwrap_or_else(|| usual_shade(tool)).min(100) as f32 / 100.0
    }

    /// The regression trend's deviations.
    pub fn deviation(&self) -> f64 {
        self.deviation.filter(|d| d.is_finite()).unwrap_or(2.0)
    }
}

impl Default for DrawStyle {
    fn default() -> Self {
        DrawStyle {
            color: Rgba::hex(0x2962FF),
            width: 2,
            line: LineStyle::Solid,
            fill: Rgba::hex(0x2962FF).transp(80),
            extend_left: false,
            extend_right: false,
            font: 14,
            labels: true,
            levels: None,
            bold: false,
            italic: false,
            text_color: None,
            angle: 0.0,
            text_at: None,
            sizing: None,
            stats: false,
            fork: Fork::Original,
            background: false,
            deviation: None,
            shade: None,
            wrap: None,
        }
    }
}

impl DrawStyle {
    /// How wide the text runs on screen before it wraps.
    fn wrap_width(&self) -> Option<f32> {
        let w = self.wrap.filter(|w| w.is_finite())?;
        Some(w.clamp(WRAP.0, WRAP.1) * self.font.max(6) as f32)
    }

    /// Wrapping on for text this wide now: a short one gets room to type,
    /// a long one lines of a readable length.
    pub fn wrap_at(&mut self, width: f32) {
        self.wrap = Some((width / self.font.max(6) as f32).clamp(8.0, 18.0));
    }

    /// Where this drawing's text sits.
    pub fn text_at(&self, tool: Tool) -> TextAt {
        self.text_at.unwrap_or_else(|| TextAt::usual(tool))
    }

    /// The colour of a line's or a box's text.
    pub fn text_color(&self) -> Rgba {
        self.text_color.unwrap_or(self.color)
    }

    pub(crate) fn text_font(&self) -> FontId {
        let size = self.font.max(6) as f32;
        if self.bold {
            theme::semibold(size)
        } else {
            theme::medium(size)
        }
    }
}

/// What can be typed for one of a drawing's points in the drawing bar's
/// Coordinates panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coord {
    Both,
    Price,
    Time,
}

impl Tool {
    /// What can be typed for each of a drawing's `n` points, in order;
    /// empty for tools placed some other way (brushes, paths, positions,
    /// which have their own panel).
    pub fn coords(self, n: usize) -> Vec<Coord> {
        use Tool::*;
        let k = match self.points() {
            1..=7 => self.points().min(n),
            _ => return Vec::new(),
        };
        match self {
            LongPosition | ShortPosition => Vec::new(),
            HorizontalLine => vec![Coord::Price; k],
            // Only their times count.
            VerticalLine
            | AnchoredVwap
            | AnchoredVolumeProfile
            | FixedRangeVolumeProfile
            | RegressionTrend
            | FibTimeZone => vec![Coord::Time; k],
            // The third point is a price: the second line's, or the flat one's.
            ParallelChannel | FlatTopBottom => (0..k)
                .map(|i| if i == 2 { Coord::Price } else { Coord::Both })
                .collect(),
            _ => vec![Coord::Both; k],
        }
    }
}

/// The open time of the bar `t` falls in: the bars', or past either end
/// a whole number of `step`s from them. `t` itself without bars.
pub fn bar_open(bars: &[Bar], step: i64, t: i64) -> i64 {
    let (Some(first), Some(last)) = (bars.first(), bars.last()) else {
        return t;
    };
    let step = step.max(1);
    if t < first.time {
        first.time - (first.time - t + step - 1) / step * step
    } else if t >= last.time {
        last.time + (t - last.time) / step * step
    } else {
        bars[bars.partition_point(|b| b.time <= t) - 1].time
    }
}

impl Tool {
    /// Tools whose text runs along them or sits on their box, placed from
    /// the drawing bar's Text panel.
    pub fn carries_text(self) -> bool {
        use Tool::*;
        matches!(
            self,
            TrendLine
                | Ray
                | ExtendedLine
                | Arrow
                | HorizontalLine
                | HorizontalRay
                | VerticalLine
                | CrossLine
                | ParallelChannel
                | Rectangle
        )
    }
}

impl DrawStyle {
    /// TradingView's defaults per tool.
    pub fn for_tool(tool: Tool) -> DrawStyle {
        use Tool::*;
        let d = DrawStyle::default();
        match tool {
            HorizontalLine | HorizontalRay | VerticalLine | CrossLine => DrawStyle { width: 1, ..d },
            Rectangle | Ellipse | Triangle => DrawStyle {
                color: Rgba::hex(0x9C27B0),
                fill: Rgba::hex(0x9C27B0).transp(80),
                ..d
            },
            FibRetracement | FibExtension => DrawStyle {
                color: Rgba::hex(0x787B86),
                width: 1,
                ..d
            },
            // TradingView's: shaded, halfway lines and the tines.
            Pitchfork => DrawStyle {
                color: Rgba::hex(0xF23645),
                levels: Some(FibLevel::standard(Pitchfork)),
                background: true,
                ..d
            },
            Brush => DrawStyle {
                color: Rgba::hex(0x00BCD4),
                ..d
            },
            Text => DrawStyle {
                color: Rgba::hex(0x2962FF),
                ..d
            },
            ArrowUp => DrawStyle {
                color: Rgba::hex(0x089981),
                ..d
            },
            ArrowDown => DrawStyle {
                color: Rgba::hex(0xF23645),
                ..d
            },
            AnchoredVwap => DrawStyle {
                color: Rgba::hex(0x1E88E5),
                width: 2,
                ..d
            },
            FixedRangeVolumeProfile | AnchoredVolumeProfile => DrawStyle {
                color: Rgba::hex(0x2962FF),
                fill: Rgba::hex(0xFBC02D),
                width: 1,
                ..d
            },
            LongPosition | ShortPosition => DrawStyle {
                color: Rgba::hex(0x089981),
                fill: Rgba::hex(0xF23645),
                width: 1,
                ..d
            },
            PriceRange | DateRange | DatePriceRange => DrawStyle {
                color: Rgba::hex(0x2962FF),
                fill: Rgba::hex(0x2962FF).transp(80),
                width: 1,
                ..d
            },
            RegressionTrend => DrawStyle {
                fill: Rgba::hex(0x2962FF).transp(88),
                width: 1,
                ..d
            },
            FibTimeZone => DrawStyle {
                color: Rgba::hex(0x787B86),
                width: 1,
                ..d
            },
            Abcd => DrawStyle {
                color: Rgba::hex(0x089981),
                fill: Rgba::hex(0x089981).transp(85),
                ..d
            },
            HeadShoulders | Xabcd => DrawStyle {
                fill: Rgba::hex(0x2962FF).transp(85),
                ..d
            },
            ElliottImpulse | ElliottCorrection | ElliottTriangle => DrawStyle {
                color: Rgba::hex(0x2962FF),
                ..d
            },
            Highlighter => DrawStyle {
                color: Rgba::hex(0xFFEB3B).transp(50),
                width: 2,
                ..d
            },
            _ => d,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Drawing {
    pub id: u64,
    pub tool: Tool,
    pub pts: Vec<Anchor>,
    pub style: DrawStyle,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub hidden: bool,
    /// The intervals it shows on; none is all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_on: Option<Visibility>,
    /// The group it's in (`groups.rs`), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<super::groups::Tag>,
}

impl Drawing {
    /// Whether it shows on a chart of `tf` (hidden or not).
    pub fn shows_on(&self, tf: Timeframe) -> bool {
        self.visible_on.as_ref().is_none_or(|v| v.shows(tf))
    }

    /// Recolours the line or outline. Its text follows the colour until it
    /// has one of its own, but not its opacity: an outline made see-through
    /// leaves the text as it was (issue #167).
    pub fn set_color(&mut self, c: Rgba) {
        let was = self.style.color;
        let texts = self.tool.carries_text() || !self.text.is_empty() && !self.tool.is_text();
        if texts && self.style.text_color.is_none() && c.a() != was.a() && was.a() > 0 {
            self.style.text_color = Some(was);
        }
        self.style.color = c;
    }
}

/// One unit's part of a drawing's visibility: on or off, and the counts
/// (from–to) it shows on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub on: bool,
    pub from: u32,
    pub to: u32,
}

/// Which intervals a drawing shows on, as TradingView's Visibility tab: a
/// range of counts for each unit, each unit on or off.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Visibility {
    pub seconds: Span,
    pub minutes: Span,
    pub hours: Span,
    pub days: Span,
    pub weeks: Span,
    pub months: Span,
}

impl Default for Visibility {
    fn default() -> Visibility {
        let all = |u| {
            let (from, to) = Visibility::limits(u);
            Span { on: true, from, to }
        };
        Visibility {
            seconds: all(Unit::Second),
            minutes: all(Unit::Minute),
            hours: all(Unit::Hour),
            days: all(Unit::Day),
            weeks: all(Unit::Week),
            months: all(Unit::Month),
        }
    }
}

impl Visibility {
    pub const UNITS: [Unit; 6] = [
        Unit::Second,
        Unit::Minute,
        Unit::Hour,
        Unit::Day,
        Unit::Week,
        Unit::Month,
    ];

    /// The counts a unit's range can take (TradingView's).
    pub fn limits(u: Unit) -> (u32, u32) {
        match u {
            Unit::Second | Unit::Minute => (1, 59),
            Unit::Hour => (1, 24),
            Unit::Day => (1, 366),
            Unit::Week => (1, 52),
            Unit::Month => (1, 12),
        }
    }

    pub fn span(&self, u: Unit) -> &Span {
        match u {
            Unit::Second => &self.seconds,
            Unit::Minute => &self.minutes,
            Unit::Hour => &self.hours,
            Unit::Day => &self.days,
            Unit::Week => &self.weeks,
            Unit::Month => &self.months,
        }
    }

    pub fn span_mut(&mut self, u: Unit) -> &mut Span {
        match u {
            Unit::Second => &mut self.seconds,
            Unit::Minute => &mut self.minutes,
            Unit::Hour => &mut self.hours,
            Unit::Day => &mut self.days,
            Unit::Week => &mut self.weeks,
            Unit::Month => &mut self.months,
        }
    }

    /// Whether it shows on `tf`. A range that reaches its unit's top takes
    /// larger counts too (a 120-minute chart is in "1–59 minutes"); one
    /// past the top (`and_below`) ends where it says.
    pub fn shows(&self, tf: Timeframe) -> bool {
        let s = self.span(tf.unit);
        let top = Visibility::limits(tf.unit).1;
        s.on && tf.count >= s.from && (tf.count <= s.to || s.to == top)
    }

    /// Only on `tf`.
    pub fn only(tf: Timeframe) -> Visibility {
        let mut v = Visibility::default();
        for u in Visibility::UNITS {
            v.span_mut(u).on = u == tf.unit;
        }
        let s = v.span_mut(tf.unit);
        (s.from, s.to) = (tf.count, tf.count);
        v
    }

    /// On `tf` and every longer interval.
    pub fn and_above(tf: Timeframe) -> Visibility {
        let mut v = Visibility::default();
        for u in Visibility::UNITS {
            v.span_mut(u).on = u >= tf.unit;
        }
        v.span_mut(tf.unit).from = tf.count;
        v
    }

    /// On `tf` and every shorter interval, by length whatever the unit: "1h
    /// and below" takes 45 and 60 minutes, not 90.
    pub fn and_below(tf: Timeframe) -> Visibility {
        // (A month is 31 days here: 4 weeks fit in it, 5 don't.)
        let length = |u: Unit| match u {
            Unit::Month => 31 * 86_400_000,
            u => Timeframe::new(1, u).millis().unwrap_or(i64::MAX),
        };
        let most = length(tf.unit) * tf.count as i64;
        let mut v = Visibility::default();
        for u in Visibility::UNITS {
            let count = most / length(u);
            let s = v.span_mut(u);
            s.on = count > 0;
            if s.on {
                s.to = u32::try_from(count).unwrap_or(u32::MAX);
            }
        }
        v
    }

    /// Also on `tf`: its unit's range reaches just far enough.
    pub fn add(&mut self, tf: Timeframe) {
        let s = self.span_mut(tf.unit);
        if s.on {
            (s.from, s.to) = (s.from.min(tf.count), s.to.max(tf.count));
        } else {
            *s = Span {
                on: true,
                from: tf.count,
                to: tf.count,
            };
        }
    }

    /// None when it's every interval (what a drawing keeps).
    pub fn or_all(self) -> Option<Visibility> {
        (self != Visibility::default()).then_some(self)
    }
}

/// The choices of the eye's panel, each about one interval: the chart's, or
/// for new drawings (Settings → Drawings) the one they're made on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shows {
    Only,
    Below,
    Above,
    #[default]
    All,
}

impl Shows {
    /// In the panel's order.
    pub const ALL: [Shows; 4] = [Shows::Only, Shows::Below, Shows::Above, Shows::All];

    /// What a drawing keeps for this choice made on `tf`.
    pub fn on(self, tf: Timeframe) -> Option<Visibility> {
        match self {
            Shows::Only => Visibility::only(tf).or_all(),
            Shows::Below => Visibility::and_below(tf).or_all(),
            Shows::Above => Visibility::and_above(tf).or_all(),
            Shows::All => None,
        }
    }

    /// The choice `v` is on `tf`, if it's one of them.
    pub fn of(v: &Option<Visibility>, tf: Timeframe) -> Option<Shows> {
        let v = v.clone().and_then(Visibility::or_all);
        [Shows::All, Shows::Only, Shows::Below, Shows::Above]
            .into_iter()
            .find(|s| s.on(tf) == v)
    }

    /// Its name where no interval is at hand (an English key).
    pub fn name(self) -> &'static str {
        match self {
            Shows::Only => nt!("Only this interval"),
            Shows::Below => nt!("This interval and below"),
            Shows::Above => nt!("This interval and above"),
            Shows::All => nt!("All intervals"),
        }
    }
}

/// What a drawing template keeps: the look, and the text typed on the
/// drawing when the user chose to keep it. Its JSON is the style's with a
/// `text` beside it, so templates from before the text was kept still read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrawingTemplate {
    #[serde(flatten)]
    pub style: DrawStyle,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

impl DrawingTemplate {
    /// `d`'s look, and its text when `keep_text` (off by default in the
    /// Save template dialog: most templates are for the look alone).
    pub fn of(d: &Drawing, keep_text: bool) -> DrawingTemplate {
        DrawingTemplate {
            style: d.style.clone(),
            text: if keep_text { d.text.clone() } else { String::new() },
        }
    }

    /// Puts the look and the text on `d`. One without text leaves `d`'s own.
    pub fn apply(self, d: &mut Drawing) {
        d.style = self.style;
        if !self.text.is_empty() {
            d.text = self.text;
        }
    }
}

/// What part of a drawing the pointer is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Point(usize),
    Body,
}

/// A tool's background opacity in percent, before it's changed.
pub fn usual_shade(tool: Tool) -> u8 {
    match tool {
        Tool::Pitchfork => 18,
        Tool::LongPosition | Tool::ShortPosition => 24,
        _ => 12,
    }
}

/// TradingView's Fibonacci levels and colours.
pub const FIB_LEVELS: [(f64, u32); 11] = [
    (0.0, 0x787B86),
    (0.236, 0xF23645),
    (0.382, 0xFF9800),
    (0.5, 0x4CAF50),
    (0.618, 0x089981),
    (0.786, 0x00BCD4),
    (1.0, 0x787B86),
    (1.618, 0x2962FF),
    (2.618, 0xF23645),
    (3.618, 0x9C27B0),
    (4.236, 0xE91E63),
];

/// The levels a Fib draws: those switched on, lowest value first.
fn shown_levels(d: &Drawing) -> Vec<FibLevel> {
    let mut v: Vec<_> = d
        .style
        .fib_levels(d.tool)
        .into_iter()
        .filter(|l| l.on && l.value.is_finite())
        .collect();
    v.sort_by(|a, b| a.value.total_cmp(&b.value));
    v
}

/// Where a Fib's level 0 is and the price one level spans. Retracement:
/// 1 at the start, 0 at the end. Extension: from the third point by the
/// first leg's height.
fn fib_base_span(d: &Drawing) -> (f64, f64) {
    if d.tool == Tool::FibExtension && d.pts.len() >= 3 {
        (d.pts[2].p, d.pts[1].p - d.pts[0].p)
    } else {
        (d.pts[1].p, d.pts[0].p - d.pts[1].p)
    }
}

/// Maps times to x and back, using the bars (fractional between bars,
/// extrapolated past either end with the interval's length).
pub struct TimeMap<'a> {
    pub bars: &'a [Bar],
    pub step: i64,
    pub x: XMap,
}

impl TimeMap<'_> {
    pub fn index(&self, t: i64) -> f64 {
        let b = self.bars;
        if b.is_empty() {
            return 0.0;
        }
        let step = self.step.max(1) as f64;
        // Saturating: a script may put a drawing at any time at all.
        if t <= b[0].time {
            return t.saturating_sub(b[0].time) as f64 / step;
        }
        let last = b.len() - 1;
        if t >= b[last].time {
            return last as f64 + t.saturating_sub(b[last].time) as f64 / step;
        }
        match b.binary_search_by_key(&t, |x| x.time) {
            Ok(i) => i as f64,
            Err(i) => {
                let (a, c) = (b[i - 1].time, b[i].time);
                (i - 1) as f64 + (t - a) as f64 / (c - a).max(1) as f64
            }
        }
    }

    pub fn x(&self, t: i64) -> f32 {
        self.x.x(self.index(t))
    }

    /// The time of the bar nearest to `x` (extrapolated past the ends).
    pub fn time(&self, x: f32) -> i64 {
        let i = self.x.index(x).round();
        let b = self.bars;
        if b.is_empty() {
            return 0;
        }
        let last = b.len() as f64 - 1.0;
        if i < 0.0 {
            b[0].time + (i * self.step as f64) as i64
        } else if i > last {
            b[b.len() - 1].time + ((i - last) * self.step as f64) as i64
        } else {
            b[i as usize].time
        }
    }

    /// The bar index nearest to `x`, if it's a real bar.
    pub fn bar(&self, x: f32) -> Option<usize> {
        let i = self.x.index(x).round();
        (i >= 0.0 && (i as usize) < self.bars.len()).then_some(i as usize)
    }
}

fn dist_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    if len2 < 1e-6 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// The visible segment of a line through a→b, extended to the rect edges
/// as asked.
fn extend(a: Pos2, b: Pos2, left: bool, right: bool, r: Rect) -> (Pos2, Pos2) {
    let d = b - a;
    if d.x.abs() < 1e-3 {
        // Vertical: extend to top/bottom.
        let (lo, hi) = if a.y < b.y { (a, b) } else { (b, a) };
        let lo = if left || right { pos2(lo.x, r.top()) } else { lo };
        let hi = if left || right { pos2(hi.x, r.bottom()) } else { hi };
        return (lo, hi);
    }
    let slope = d.y / d.x;
    let (l, rr) = if a.x <= b.x { (a, b) } else { (b, a) };
    let at = |x: f32| pos2(x, l.y + (x - l.x) * slope);
    let p0 = if left { at(r.left() - 10.0) } else { l };
    let p1 = if right { at(r.right() + 10.0) } else { rr };
    (p0, p1)
}

/// Where a ray from a through b leaves the rect (drawn and hit alike,
/// whichever way it points).
fn ray_end(a: Pos2, b: Pos2, r: Rect) -> Pos2 {
    if (b.x - a.x).abs() < 1e-3 {
        // Straight up or down: toward b.
        pos2(a.x, if b.y < a.y { r.top() } else { r.bottom() })
    } else if b.x >= a.x {
        extend(a, b, false, true, r).1
    } else {
        extend(a, b, true, false, r).0
    }
}

/// Screen geometry helpers for one frame.
pub struct Geo<'a> {
    pub tm: TimeMap<'a>,
    pub y: YMap,
    pub rect: Rect,
    pub decimals: usize,
    /// The chart it's on, for the smaller bars of a volume profile.
    pub chart: Option<&'a super::Chart>,
}

impl Geo<'_> {
    pub fn pos(&self, a: Anchor) -> Pos2 {
        pos2(self.tm.x(a.t), self.y.y(a.p))
    }

    pub fn anchor(&self, p: Pos2) -> Anchor {
        Anchor {
            t: self.tm.time(p.x),
            p: self.y.value(p.y),
        }
    }
}

fn stroke(d: &Drawing, sel: bool) -> Stroke {
    Stroke::new(d.style.width as f32 + if sel { 0.5 } else { 0.0 }, c32(d.style.color))
}

fn line(p: &Painter, a: Pos2, b: Pos2, s: Stroke, style: LineStyle) {
    // Cut to the view first: a steep line extended to the edges can reach
    // millions of points off it, and dashing all of that stalls the frame.
    let r = super::geom::Bounds::of(p.clip_rect(), 10.0);
    let q = |v: Pos2| super::geom::P::new(v.x as f64, v.y as f64);
    let Some((t0, t1)) = super::geom::clip_t(q(a), q(b), super::geom::Reach::Segment, &r) else {
        return;
    };
    let d = b - a;
    let (mut a, b) = (a + d * t0 as f32, a + d * t1 as f32);
    // Dashes keep their places from the line's start, so they don't crawl
    // as the chart pans.
    let period = match style {
        LineStyle::Solid => 0.0,
        LineStyle::Dashed => 12.0,
        LineStyle::Dotted => 4.0,
    };
    if period > 0.0 && t0 > 0.0 {
        a -= d.normalized() * (t0 as f32 * d.length()).rem_euclid(period);
    }
    match style {
        LineStyle::Solid => {
            p.line_segment([a, b], s);
        }
        LineStyle::Dashed => {
            p.extend(Shape::dashed_line(&[a, b], s, 7.0, 5.0));
        }
        LineStyle::Dotted => {
            p.extend(Shape::dotted_line(&[a, b], s.color, 4.0, s.width * 0.6));
        }
    }
}

fn label(p: &Painter, at: Pos2, align: Align2, text: &str, fg: Color32, bg: Color32) {
    let g = p.layout_no_wrap(text.to_string(), theme::medium(12.0), fg);
    let r = align.anchor_size(at, g.size() + vec2(12.0, 6.0));
    p.rect_filled(r, CornerRadius::same(4), bg);
    p.galley(r.min + vec2(6.0, 3.0), g, fg);
}

/// A text, its size, whether it's bold and the width it wraps to (as bits).
type SizeKey = (String, u8, bool, u32);

thread_local! {
    /// Text sizes as last laid out: hit-testing and handles have no painter
    /// to measure with.
    static TEXT_SIZES: std::cell::RefCell<std::collections::HashMap<SizeKey, Vec2>> = Default::default();
}

/// The narrowest and widest text wraps to, in font sizes.
const WRAP: (f32, f32) = (3.0, 80.0);

/// What a drawn text's size is remembered by.
fn size_key(text: &str, style: &DrawStyle) -> SizeKey {
    let wrap = style.wrap_width().map_or(0, f32::to_bits);
    (text.to_string(), style.font, style.bold, wrap)
}

/// Lays out a drawing's text, its lines set to `align`, and remembers its
/// size. Text that wraps takes the whole width it was given.
fn layout_text(
    p: &Painter,
    text: &str,
    style: &DrawStyle,
    color: Color32,
    align: egui::Align,
) -> std::sync::Arc<egui::Galley> {
    let wrap = style.wrap_width();
    let mut job = egui::text::LayoutJob::simple(
        text.to_string(),
        style.text_font(),
        color,
        wrap.unwrap_or(f32::INFINITY),
    );
    job.halign = align;
    for s in &mut job.sections {
        s.format.italics = style.italic;
    }
    let galley = p.layout_job(job);
    let size = vec2(wrap.unwrap_or(galley.size().x), galley.size().y);
    TEXT_SIZES.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > 512 {
            m.clear();
        }
        m.insert(size_key(text, style), size);
    });
    galley
}

/// A drawing text's size as last drawn, or a guess before that.
fn text_size(text: &str, style: &DrawStyle) -> Vec2 {
    TEXT_SIZES
        .with(|m| m.borrow().get(&size_key(text, style)).copied())
        .unwrap_or_else(|| {
            let f = style.font.max(6) as f32;
            let wide = |l: &str| l.chars().count().max(1) as f32 * f * 0.6;
            let lines = || text.split('\n').map(wide);
            match style.wrap_width() {
                Some(w) => vec2(w, lines().map(|l| (l / w).ceil()).sum::<f32>() * f * 1.25),
                None => vec2(lines().fold(0.0, f32::max), lines().count() as f32 * f * 1.25),
            }
        })
}

/// What the Text tool shows (a placeholder until something is typed).
fn shown_text(d: &Drawing) -> &str {
    if d.text.is_empty() { tr("Text") } else { d.text.as_str() }
}

/// The Text tool's box: its anchor is the bottom-left corner, and it turns
/// about it. `to_screen` maps a point of the box (x right, y down from the
/// anchor) onto the chart.
struct TextBox {
    anchor: Pos2,
    size: Vec2,
    rot: egui::emath::Rot2,
}

/// How far the turning handle sits above the text.
const TURN_GAP: f32 = 16.0;
/// How far the width handle sits right of the text, clear of the one that
/// sizes it.
const WRAP_GAP: f32 = 13.0;

impl TextBox {
    fn of(d: &Drawing, g: &Geo) -> Option<TextBox> {
        let a = d.pts.first()?;
        Some(TextBox {
            anchor: g.pos(*a),
            size: text_size(shown_text(d), &d.style),
            rot: egui::emath::Rot2::from_angle(d.style.angle.to_radians()),
        })
    }

    fn to_screen(&self, local: Vec2) -> Pos2 {
        self.anchor + self.rot * local
    }

    fn contains(&self, p: Pos2, slack: f32) -> bool {
        let l = self.rot.inverse() * (p - self.anchor);
        l.x >= -slack && l.x <= self.size.x + slack && l.y >= -self.size.y - slack && l.y <= slack
    }

    /// The handles: the anchor (moves it), the right end of the baseline
    /// (sizes the text), the knob above it (turns it) and the bar at its
    /// side (the width it wraps to).
    fn handles(&self) -> [Pos2; 4] {
        [
            self.anchor,
            self.to_screen(vec2(self.size.x, 0.0)),
            self.to_screen(vec2(self.size.x / 2.0, -self.size.y - TURN_GAP)),
            self.to_screen(vec2(self.size.x + WRAP_GAP, -self.size.y / 2.0)),
        ]
    }
}

/// Which handle sets the width a tool's text wraps to.
fn wrap_handle(tool: Tool) -> Option<usize> {
    match tool {
        Tool::Text => Some(3),
        Tool::Callout => Some(2),
        _ => None,
    }
}

/// A callout's bubble: it moves by itself, from where it's held, while
/// the point it's about stays.
pub fn is_bubble(tool: Tool, part: Part) -> bool {
    tool == Tool::Callout && part == Part::Point(1)
}

pub fn is_wrap_handle(tool: Tool, part: Part) -> bool {
    matches!(part, Part::Point(k) if wrap_handle(tool) == Some(k))
}

/// Handles that aren't one of the drawing's points (`drag_text` moves them):
/// the Text tool's size, turn and width, and a callout's width.
pub fn is_text_handle(tool: Tool, k: usize) -> bool {
    tool == Tool::Text && k >= 1 || wrap_handle(tool) == Some(k)
}

/// The width of a Text drawing or a callout as its text wraps now, without
/// the callout's padding.
pub fn text_width(d: &Drawing) -> f32 {
    text_size(shown_text(d), &d.style).x
}

/// A Text drawing's handle dragged to `p`: 1 sizes the text, 2 turns it
/// (snapping to level, upright, 45° and the angles in `snaps`, in degrees),
/// 3 sets the width it wraps to, as a callout's 2 does (about its middle).
pub fn drag_text(d: &mut Drawing, k: usize, p: Pos2, g: &Geo, snaps: &[f32]) {
    if d.tool == Tool::Callout {
        if let Some(r) = bubble_rect(d, g, shown_text(d)) {
            let wide = 2.0 * ((p.x - r.center().x).abs() - BUBBLE_PAD.x);
            d.style.wrap = Some((wide / d.style.font.max(6) as f32).clamp(WRAP.0, WRAP.1));
        }
        return;
    }
    let Some(b) = TextBox::of(d, g) else { return };
    let v = p - b.anchor;
    match k {
        1 => {
            // The text's width grows with its size, so the size follows how
            // far along the baseline the handle is pulled.
            let per_size = b.size.x / d.style.font.max(6) as f32;
            let along = (b.rot.inverse() * v).x;
            if per_size > 0.0 {
                d.style.font = (along / per_size).round().clamp(8.0, 120.0) as u8;
            }
        }
        2 => {
            let knob = vec2(b.size.x / 2.0, -b.size.y - TURN_GAP);
            let mut deg = (v.y.atan2(v.x) - knob.y.atan2(knob.x)).to_degrees();
            deg = (deg + 540.0).rem_euclid(360.0) - 180.0;
            let fixed = [0.0, 45.0, 90.0, 135.0, 180.0, -45.0, -90.0, -135.0, -180.0];
            let near = fixed
                .iter()
                .chain(snaps)
                .map(|&s| (s, ((deg - s + 540.0).rem_euclid(360.0) - 180.0).abs()))
                .filter(|&(_, off)| off <= 3.0)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((s, _)) = near {
                deg = s;
            }
            if deg <= -180.0 {
                deg += 360.0;
            }
            d.style.angle = deg;
        }
        3 => {
            let along = (b.rot.inverse() * v).x - WRAP_GAP;
            d.style.wrap = Some((along / d.style.font.max(6) as f32).clamp(WRAP.0, WRAP.1));
        }
        _ => {}
    }
}

/// The on-screen angles (degrees, both ways) of the chart's straight
/// lines, for the Text tool to snap to while it turns.
pub fn line_angles(drawings: &[Drawing], g: &Geo) -> Vec<f32> {
    use Tool::*;
    drawings
        .iter()
        .filter(|d| !d.hidden && matches!(d.tool, TrendLine | Ray | ExtendedLine | Arrow | ParallelChannel))
        .filter(|d| d.pts.len() >= 2)
        .flat_map(|d| {
            let v = g.pos(d.pts[1]) - g.pos(d.pts[0]);
            let a = v.y.atan2(v.x).to_degrees();
            let back = if a > 0.0 { a - 180.0 } else { a + 180.0 };
            [a, back]
        })
        .collect()
}

/// The room a horizontal line's price label takes at the right edge.
fn price_label_room(d: &Drawing, g: &Geo) -> f32 {
    if d.style.labels && matches!(d.tool, Tool::HorizontalLine | Tool::HorizontalRay) {
        format::price(d.pts[0].p, g.decimals).chars().count() as f32 * 7.5 + 20.0
    } else {
        0.0
    }
}

/// Where a line's or a box's text goes: its centre on screen, its turn
/// (radians, so it reads along the line) and whether it sits on the line
/// itself (it then gets a backing so the line doesn't run through it).
fn carried_text(d: &Drawing, g: &Geo, size: Vec2) -> Option<(Pos2, f32, bool)> {
    use Tool::*;
    let pts: Vec<Pos2> = d.pts.iter().map(|a| g.pos(*a)).collect();
    let r = g.rect;
    let at = d.style.text_at(d.tool);
    if d.tool == Rectangle {
        let rect = Rect::from_two_pos(*pts.first()?, *pts.get(1)?);
        let inset = if at.side == Side::On { 6.0 } else { 0.0 };
        let x = match at.along {
            Along::Start => rect.left() + inset + size.x / 2.0,
            Along::Middle => rect.center().x,
            Along::End => rect.right() - inset - size.x / 2.0,
        };
        let y = match at.side {
            Side::Above => rect.top() - 4.0 - size.y / 2.0,
            Side::On => rect.center().y,
            Side::Below => rect.bottom() + 4.0 + size.y / 2.0,
        };
        return Some((pos2(x, y), 0.0, false));
    }
    let first = *pts.first()?;
    let (mut a, mut b) = match d.tool {
        HorizontalLine | CrossLine => (
            pos2(r.left(), first.y),
            pos2(r.right() - price_label_room(d, g), first.y),
        ),
        HorizontalRay => (first, pos2(r.right() - price_label_room(d, g), first.y)),
        // Read from the bottom up, as TradingView does.
        VerticalLine => (pos2(first.x, r.bottom()), pos2(first.x, r.top())),
        _ => (first, *pts.get(1)?),
    };
    if b.x < a.x {
        std::mem::swap(&mut a, &mut b);
    }
    let len = (b - a).length();
    if len < 1.0 {
        return None;
    }
    let dir = (b - a) / len;
    let up = vec2(dir.y, -dir.x);
    let pad = 8.0;
    let room = len >= size.x + 2.0 * pad;
    let centre = match at.along {
        Along::Start if room => a + dir * (size.x / 2.0 + pad),
        Along::End if room => b - dir * (size.x / 2.0 + pad),
        _ => a + (b - a) / 2.0,
    };
    let off = size.y / 2.0 + 3.0 + d.style.width as f32 / 2.0;
    let centre = match at.side {
        Side::Above => centre + up * off,
        Side::On => centre,
        Side::Below => centre - up * off,
    };
    Some((centre, dir.y.atan2(dir.x), at.side == Side::On))
}

/// Paints a line's or a box's text where `carried_text` puts it.
fn paint_carried_text(p: &Painter, d: &Drawing, g: &Geo, color: Color32, bg: Color32) {
    let align = match d.style.text_at(d.tool).along {
        Along::Start => egui::Align::Min,
        Along::Middle => egui::Align::Center,
        Along::End => egui::Align::Max,
    };
    let galley = layout_text(p, &d.text, &d.style, color, align);
    let size = galley.size();
    let Some((centre, angle, on_line)) = carried_text(d, g, size) else {
        return;
    };
    let rot = egui::emath::Rot2::from_angle(angle);
    if on_line {
        let h = size / 2.0 + vec2(4.0, 2.0);
        let corners = [vec2(-h.x, -h.y), vec2(h.x, -h.y), vec2(h.x, h.y), vec2(-h.x, h.y)]
            .map(|c| centre + rot * c)
            .to_vec();
        p.add(Shape::convex_polygon(corners, bg, Stroke::NONE));
    }
    // (Centred and right-set lines start left of the galley's origin.)
    let top_left = centre - rot * (size / 2.0 + vec2(galley.rect.left(), 0.0));
    p.add(egui::epaint::TextShape::new(top_left, galley, color).with_angle(angle));
}

/// Whether `p` is on a line's or a box's text.
fn on_carried_text(d: &Drawing, g: &Geo, p: Pos2) -> bool {
    if d.text.is_empty() || !d.tool.carries_text() {
        return false;
    }
    let size = text_size(&d.text, &d.style);
    carried_text(d, g, size).is_some_and(|(centre, angle, _)| {
        let l = egui::emath::Rot2::from_angle(angle).inverse() * (p - centre);
        l.x.abs() <= size.x / 2.0 + 3.0 && l.y.abs() <= size.y / 2.0 + 3.0
    })
}

/// Long/short position geometry: entry, target and stop prices and the
/// x span.
fn position_parts(d: &Drawing, g: &Geo) -> Option<(f32, f32, f64, f64, f64)> {
    let (e, t, s) = (d.pts.first()?, d.pts.get(1)?, d.pts.get(2)?);
    let x0 = g.tm.x(e.t);
    let x1 = g.tm.x(t.t).max(x0 + 4.0);
    Some((x0, x1, e.p, t.p, s.p))
}

/// A pitchfork on screen: where its median starts, the second and third
/// points, and the median's direction (from the start through the middle
/// of the second and third).
struct ForkGeo {
    start: Pos2,
    b: Pos2,
    c: Pos2,
    mid: Pos2,
}

impl ForkGeo {
    fn of(d: &Drawing, pts: &[Pos2]) -> Option<ForkGeo> {
        let (a, b) = (*pts.first()?, *pts.get(1)?);
        let c = pts.get(2).copied().unwrap_or(b);
        let start = match d.style.fork {
            Fork::Original => a,
            Fork::Schiff => pos2(a.x, (a.y + b.y) / 2.0),
            Fork::ModifiedSchiff => pos2((a.x + b.x) / 2.0, (a.y + b.y) / 2.0),
        };
        Some(ForkGeo {
            start,
            b,
            c,
            mid: pos2((b.x + c.x) / 2.0, (b.y + c.y) / 2.0),
        })
    }

    /// From `q`, along the median's direction to past the right edge.
    fn far(&self, q: Pos2, r: Rect) -> Pos2 {
        let dir = self.mid - self.start;
        if dir.x.abs() < 1e-3 {
            q
        } else {
            let k = (r.right() + 10.0 - q.x) / dir.x;
            q + dir * k.max(0.0)
        }
    }

    /// Where a level's two lines start: `value` of the way from the
    /// middle to each tine's point.
    fn level(&self, value: f64) -> [Pos2; 2] {
        let v = value as f32;
        [self.mid + (self.b - self.mid) * v, self.mid + (self.c - self.mid) * v]
    }

    /// Every line drawn, as segments: the median, then each level's two.
    fn segments(&self, d: &Drawing, r: Rect) -> Vec<(Pos2, Pos2)> {
        let mut v = vec![(self.start, self.far(self.mid, r))];
        for l in shown_levels(d) {
            for q in self.level(l.value) {
                v.push((q, self.far(q, r)));
            }
        }
        v
    }
}

/// A regression trend's fit over the bars between its points: the first
/// and last bar's index, the line's price at each, the standard deviation
/// of the closes around it and Pearson's R.
struct Fit {
    i0: usize,
    i1: usize,
    at0: f64,
    at1: f64,
    sd: f64,
    r: f64,
}

fn regression(d: &Drawing, g: &Geo) -> Option<Fit> {
    let n = g.tm.bars.len();
    if n < 2 || d.pts.len() < 2 {
        return None;
    }
    let idx = |t: i64| g.tm.index(t).round().clamp(0.0, (n - 1) as f64) as usize;
    let (a, b) = (idx(d.pts[0].t), idx(d.pts[1].t));
    let (i0, i1) = (a.min(b), a.max(b));
    if i1 - i0 < 1 {
        return None;
    }
    let ys: Vec<f64> = g.tm.bars[i0..=i1].iter().map(|b| b.close).collect();
    let m = ys.len() as f64;
    let mx = (m - 1.0) / 2.0;
    let my = ys.iter().sum::<f64>() / m;
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for (k, y) in ys.iter().enumerate() {
        let (dx, dy) = (k as f64 - mx, y - my);
        sxy += dx * dy;
        sxx += dx * dx;
        syy += dy * dy;
    }
    let slope = sxy / sxx;
    let at = |k: f64| my + slope * (k - mx);
    let var = ys
        .iter()
        .enumerate()
        .map(|(k, y)| (y - at(k as f64)).powi(2))
        .sum::<f64>()
        / m;
    let r = if syy > 0.0 { sxy / (sxx * syy).sqrt() } else { 0.0 };
    Some(Fit {
        i0,
        i1,
        at0: at(0.0),
        at1: at(m - 1.0),
        sd: var.sqrt(),
        r,
    })
}

/// The regression trend's three lines on screen (upper, middle, lower),
/// extended right when asked.
fn regression_lines(d: &Drawing, g: &Geo, f: &Fit) -> [(Pos2, Pos2); 3] {
    let dev = f.sd * d.style.deviation();
    let (x0, x1) = (g.tm.x.x(f.i0 as f64), g.tm.x.x(f.i1 as f64));
    [dev, 0.0, -dev].map(|off| {
        let (a, b) = (pos2(x0, g.y.y(f.at0 + off)), pos2(x1, g.y.y(f.at1 + off)));
        extend(a, b, false, d.style.extend_right, g.rect)
    })
}

/// A flat top/bottom: the trend line's two points and the flat line's
/// ends (over the same span, at the third point's price).
fn flat_parts(pts: &[Pos2]) -> Option<[Pos2; 4]> {
    let (a, b) = (*pts.first()?, *pts.get(1)?);
    let y = pts.get(2).map_or(a.y, |c| c.y);
    Some([a, b, pos2(b.x, y), pos2(a.x, y)])
}

/// A Fib time zone's lines: each level shown and its x.
fn time_zones(d: &Drawing, g: &Geo) -> Vec<(FibLevel, f32)> {
    let (Some(a), Some(b)) = (d.pts.first(), d.pts.get(1)) else {
        return Vec::new();
    };
    let (ia, ib) = (g.tm.index(a.t), g.tm.index(b.t));
    let step = ib - ia;
    shown_levels(d)
        .into_iter()
        .filter(|l| step.abs() >= 0.5 || l.value == 0.0)
        .map(|l| (l, g.tm.x.x(ia + step * l.value)))
        .collect()
}

/// The head and shoulders' neckline price at bar index `i` (through the
/// two lows, or highs, either side of the head) and its measured target:
/// the head's distance from the neckline, from the neckline at the last
/// point the other way.
fn neckline(d: &Drawing, g: &Geo) -> Option<(impl Fn(f64) -> f64, f64)> {
    let p = &d.pts;
    if p.len() < 5 {
        return None;
    }
    let (i2, i4) = (g.tm.index(p[2].t), g.tm.index(p[4].t));
    let (p2, p4) = (p[2].p, p[4].p);
    let at = move |i: f64| {
        if (i4 - i2).abs() < 1e-9 {
            p2
        } else {
            p2 + (p4 - p2) * (i - i2) / (i4 - i2)
        }
    };
    let target = p.get(6).map_or(f64::NAN, |last| {
        at(g.tm.index(last.t)) - (p[3].p - at(g.tm.index(p[3].t)))
    });
    Some((at, target))
}

/// Text in the drawing's colour, with a backing in the chart's, above a
/// point (or below it).
fn tag(p: &Painter, at: Pos2, above: bool, text: &str, color: Color32, bg: Color32) {
    let g = p.layout_no_wrap(text.to_string(), theme::semibold(12.0), color);
    let align = if above {
        Align2::CENTER_BOTTOM
    } else {
        Align2::CENTER_TOP
    };
    let at = at + vec2(0.0, if above { -6.0 } else { 6.0 });
    let r = align.anchor_size(at, g.size() + vec2(8.0, 2.0));
    p.rect_filled(r, CornerRadius::same(3), bg.gamma_multiply(0.85));
    p.galley(r.min + vec2(4.0, 1.0), g, color);
}

/// How long a span of time is, as the measures show it.
fn span_text(ms: i64) -> String {
    let span = ms.abs();
    let (days, hours, mins) = (span / 86_400_000, span / 3_600_000 % 24, span / 60_000 % 60);
    match (days, hours, mins) {
        (d, 0, _) if d > 0 => format!("{d}d"),
        (d, h, _) if d > 0 => format!("{d}d {h}h"),
        (_, h, 0) if h > 0 => format!("{h}h"),
        (_, h, m) if h > 0 => format!("{h}h {m}m"),
        (_, _, m) => format!("{m}m"),
    }
}

/// A line's stats: the change, its percent, the bars and time between its
/// points and its angle on screen.
fn stats_text(d: &Drawing, g: &Geo) -> Option<String> {
    let (a, b) = (d.pts.first()?, d.pts.get(1)?);
    let dp = b.p - a.p;
    let pct = if a.p != 0.0 { dp / a.p * 100.0 } else { 0.0 };
    let bars = (g.tm.index(b.t) - g.tm.index(a.t)).round() as i64;
    let v = g.pos(*b) - g.pos(*a);
    let angle = (-v.y).atan2(v.x.abs().max(1e-6)).to_degrees();
    let sign = if dp >= 0.0 { "+" } else { "−" };
    Some(trf!(
        "{sign}{} ({})\n{bars} bars, {} · {:.1}°",
        format::price(dp.abs(), g.decimals),
        format::signed_pct(pct),
        span_text(b.t - a.t),
        angle
    ))
}

/// A box of text in the drawing's colour with white text: a callout's or
/// a price label's, sized by its font.
fn bubble_galley(p: &Painter, d: &Drawing, text: &str) -> std::sync::Arc<egui::Galley> {
    layout_text(p, text, &d.style, Color32::WHITE, egui::Align::Min)
}

/// Its padding around the text.
const BUBBLE_PAD: Vec2 = vec2(8.0, 5.0);

/// A callout's box (centred on its second point) or a price label's
/// (above and right of its point, its tail at the bottom left).
fn bubble_rect(d: &Drawing, g: &Geo, text: &str) -> Option<Rect> {
    let size = text_size(text, &d.style) + BUBBLE_PAD * 2.0;
    match d.tool {
        Tool::Callout => Some(Rect::from_center_size(g.pos(*d.pts.get(1)?), size)),
        _ => {
            let at = g.pos(*d.pts.first()?);
            Some(Rect::from_min_size(at + vec2(0.0, -10.0 - size.y), size))
        }
    }
}

/// What a price label shows.
fn price_label_text(d: &Drawing, g: &Geo) -> String {
    d.pts
        .first()
        .map(|a| format::price(a.p, g.decimals))
        .unwrap_or_default()
}

/// Paints a drawing. `sel` draws its handles.
pub fn paint(p: &Painter, d: &Drawing, g: &Geo, sel: bool, bg: Color32) {
    use Tool::*;
    if d.hidden {
        return;
    }
    let s = stroke(d, sel);
    let pts: Vec<Pos2> = d.pts.iter().map(|a| g.pos(*a)).collect();
    let r = g.rect;
    let fill = c32(d.style.fill);
    match d.tool {
        TrendLine | Ray | ExtendedLine | Arrow if pts.len() >= 2 => {
            let (l, rt) = match d.tool {
                Ray => (false, true),
                ExtendedLine => (true, true),
                _ => (d.style.extend_left, d.style.extend_right),
            };
            let (a, b) = if d.tool == Ray {
                // A ray goes from the first point through the second.
                (pts[0], ray_end(pts[0], pts[1], r))
            } else {
                extend(pts[0], pts[1], l, rt, r)
            };
            line(p, a, b, s, d.style.line);
            if d.tool == Arrow {
                let dir = (pts[1] - pts[0]).normalized();
                let n = vec2(-dir.y, dir.x);
                let size = 8.0 + d.style.width as f32 * 2.0;
                let tip = pts[1];
                p.add(Shape::convex_polygon(
                    vec![
                        tip,
                        tip - dir * size + n * size * 0.5,
                        tip - dir * size - n * size * 0.5,
                    ],
                    s.color,
                    Stroke::NONE,
                ));
            }
        }
        HorizontalLine | HorizontalRay if !pts.is_empty() => {
            let x0 = if d.tool == HorizontalRay { pts[0].x } else { r.left() };
            styled_hline(p, x0, r.right(), pts[0].y, s, d.style.line);
            if d.style.labels {
                let text = format::price(d.pts[0].p, g.decimals);
                label(
                    p,
                    pos2(r.right() - 4.0, pts[0].y - 2.0),
                    Align2::RIGHT_BOTTOM,
                    &text,
                    Color32::WHITE,
                    s.color,
                );
            }
        }
        VerticalLine if !pts.is_empty() => {
            line(p, pos2(pts[0].x, r.top()), pos2(pts[0].x, r.bottom()), s, d.style.line);
        }
        CrossLine if !pts.is_empty() => {
            line(p, pos2(pts[0].x, r.top()), pos2(pts[0].x, r.bottom()), s, d.style.line);
            line(p, pos2(r.left(), pts[0].y), pos2(r.right(), pts[0].y), s, d.style.line);
        }
        ParallelChannel if pts.len() >= 2 => {
            let off = if pts.len() >= 3 { pts[2].y - pts[0].y } else { 0.0 };
            let (a, b) = (pts[0], pts[1]);
            let (c, e) = (a + vec2(0.0, off), b + vec2(0.0, off));
            p.add(Shape::convex_polygon(vec![a, b, e, c], fill, Stroke::NONE));
            line(p, a, b, s, d.style.line);
            line(p, c, e, s, d.style.line);
            let mid = Stroke::new(1.0, s.color.gamma_multiply(0.6));
            p.extend(Shape::dashed_line(
                &[a + vec2(0.0, off / 2.0), b + vec2(0.0, off / 2.0)],
                mid,
                5.0,
                4.0,
            ));
        }
        FibRetracement | FibExtension if pts.len() >= 2 => {
            // Retracement: 1 at the start, 0 at the end. Extension: levels
            // from the third point by the first leg's height.
            let (x0, x1) = (pts[0].x.min(pts[pts.len() - 1].x), pts[0].x.max(pts[pts.len() - 1].x));
            let (base, span) = fib_base_span(d);
            let x1 = if d.style.extend_right { r.right() } else { x1 };
            if d.tool == FibExtension && pts.len() >= 2 {
                let tl = Stroke::new(1.0, s.color.gamma_multiply(0.7));
                p.extend(Shape::dashed_line(&pts, tl, 5.0, 4.0));
            }
            let mut prev: Option<(f32, Rgba)> = None;
            let shade = d.style.shade(d.tool);
            for FibLevel {
                value: lvl, color: col, ..
            } in shown_levels(d)
            {
                let price = base + span * lvl;
                let y = g.y.y(price);
                let c = c32(col);
                if let Some((py, pc)) = prev
                    && shade > 0.0
                {
                    let band = Rect::from_x_y_ranges(x0..=x1, py.min(y)..=py.max(y));
                    p.rect_filled(band, CornerRadius::ZERO, c32(pc).to_opaque().gamma_multiply(shade));
                }
                p.hline(x0..=x1, y, Stroke::new(1.0, c));
                if d.style.labels {
                    p.text(
                        pos2(x0 - 4.0, y),
                        Align2::RIGHT_CENTER,
                        format!("{lvl} ({})", format::price(price, g.decimals)),
                        theme::regular(11.0),
                        c,
                    );
                }
                prev = Some((y, col));
            }
            if d.tool == FibRetracement {
                p.extend(Shape::dashed_line(
                    &[pts[0], pts[1]],
                    Stroke::new(1.0, s.color.gamma_multiply(0.7)),
                    5.0,
                    4.0,
                ));
            }
        }
        Pitchfork if pts.len() >= 2 => {
            let Some(f) = ForkGeo::of(d, &pts) else { return };
            let levels = shown_levels(d);
            let shade = d.style.shade(d.tool);
            if d.style.background && shade > 0.0 {
                // Bands from the median out, each in the colour of the
                // level at its outer edge.
                let mut inner = [f.mid, f.mid];
                for l in levels.iter().filter(|l| l.value > 0.0) {
                    let outer = f.level(l.value);
                    for k in 0..2 {
                        let (q0, q1) = (inner[k], outer[k]);
                        p.add(Shape::convex_polygon(
                            vec![q0, f.far(q0, r), f.far(q1, r), q1],
                            c32(l.color).gamma_multiply(shade),
                            Stroke::NONE,
                        ));
                    }
                    inner = outer;
                }
            }
            line(p, f.start, f.far(f.mid, r), s, d.style.line);
            for l in &levels {
                let ls = Stroke::new(s.width, c32(l.color));
                for q in f.level(l.value) {
                    line(p, q, f.far(q, r), ls, d.style.line);
                }
            }
            // The handle: across the second and third points (as far as
            // the widest level reaches), in the median's colour; a Schiff's
            // start joins the first point with a dashed line.
            if f.start != pts[0] {
                let thin = Stroke::new(1.0, s.color.gamma_multiply(0.7));
                p.extend(Shape::dashed_line(&[pts[0], f.start], thin, 4.0, 3.0));
            }
            let reach = levels.iter().map(|l| l.value).fold(1.0_f64, f64::max);
            let [eb, ec] = f.level(reach);
            line(p, eb, ec, s, d.style.line);
        }
        Path | Brush if pts.len() >= 2 => {
            p.add(Shape::Path(PathShape::line(
                pts.clone(),
                PathStroke::new(s.width, s.color),
            )));
        }
        Highlighter if pts.len() >= 2 => {
            p.add(Shape::Path(PathShape::line(
                pts.clone(),
                PathStroke::new(highlighter_width(&d.style), c32(d.style.color)),
            )));
        }
        RegressionTrend => {
            if let Some(f) = regression(d, g) {
                let [up, mid, lo] = regression_lines(d, g, &f);
                p.add(Shape::convex_polygon(vec![up.0, up.1, lo.1, lo.0], fill, Stroke::NONE));
                line(p, up.0, up.1, s, d.style.line);
                line(p, lo.0, lo.1, s, d.style.line);
                line(
                    p,
                    mid.0,
                    mid.1,
                    Stroke::new(s.width, s.color.gamma_multiply(0.8)),
                    LineStyle::Dashed,
                );
                if d.style.labels {
                    // Pearson's R, by the middle line's end (kept on the pane).
                    let end = pos2(g.tm.x.x(f.i1 as f64), g.y.y(f.at1));
                    let at = pos2(
                        end.x.min(r.right() - 30.0),
                        end.y.min(r.bottom() - 24.0).max(r.top() + 4.0),
                    );
                    tag(p, at, false, &format!("R {:.2}", f.r), s.color, bg);
                }
            } else if pts.len() >= 2 {
                line(p, pts[0], pts[1], s, LineStyle::Dashed);
            }
        }
        FlatTopBottom if pts.len() >= 2 => {
            let Some([a, b, e, c]) = flat_parts(&pts) else { return };
            // Filled while the lines don't cross.
            if pts.len() >= 3 && (a.y - c.y) * (b.y - e.y) >= 0.0 {
                p.add(Shape::convex_polygon(vec![a, b, e, c], fill, Stroke::NONE));
            }
            line(p, a, b, s, d.style.line);
            if pts.len() >= 3 {
                line(p, c, e, s, d.style.line);
            }
        }
        FibTimeZone if !pts.is_empty() => {
            if pts.len() >= 2 {
                let thin = Stroke::new(1.0, s.color.gamma_multiply(0.7));
                p.extend(Shape::dashed_line(&[pts[0], pts[1]], thin, 5.0, 4.0));
            }
            for (l, x) in time_zones(d, g) {
                let c = c32(l.color);
                line(
                    p,
                    pos2(x, r.top()),
                    pos2(x, r.bottom()),
                    Stroke::new(s.width, c),
                    d.style.line,
                );
                if d.style.labels {
                    p.text(
                        pos2(x + 4.0, r.bottom() - 4.0),
                        Align2::LEFT_BOTTOM,
                        format!("{}", l.value),
                        theme::regular(11.0),
                        c,
                    );
                }
            }
        }
        Abcd if pts.len() >= 2 => {
            for t in pts.windows(3) {
                p.add(Shape::convex_polygon(t.to_vec(), fill, Stroke::NONE));
            }
            for w in pts.windows(2) {
                line(p, w[0], w[1], s, d.style.line);
            }
            let thin = Stroke::new(1.0, s.color.gamma_multiply(0.7));
            let ratio = |x: f64, y: f64| if x.abs() > 0.0 { (y / x).abs() } else { 0.0 };
            let q = &d.pts;
            // BC as a share of AB on the A–C line, CD of BC on B–D.
            for k in 0..pts.len().saturating_sub(2) {
                let (x, y) = (pts[k], pts[k + 2]);
                p.extend(Shape::dashed_line(&[x, y], thin, 5.0, 4.0));
                let v = ratio(q[k + 1].p - q[k].p, q[k + 2].p - q[k + 1].p);
                tag(p, x + (y - x) / 2.0, false, &format!("{v:.3}"), s.color, bg);
            }
            // Where D makes AB = CD, in price and time.
            if pts.len() >= 3 {
                let price = q[2].p + (q[1].p - q[0].p);
                let i = g.tm.index(q[2].t) + g.tm.index(q[1].t) - g.tm.index(q[0].t);
                let (x0, x1, y) = (pts[2].x, g.tm.x.x(i), g.y.y(price));
                p.extend(Shape::dashed_line(
                    &[pos2(x0.min(x1), y), pos2(x0.max(x1), y)],
                    thin,
                    3.0,
                    3.0,
                ));
                tag(
                    p,
                    pos2(x0.max(x1), y),
                    q[1].p < q[0].p,
                    &trf!("AB=CD {}", format::price(price, g.decimals)),
                    s.color,
                    bg,
                );
            }
            for (k, name) in ["A", "B", "C", "D"].iter().enumerate().take(pts.len()) {
                tag(p, pts[k], peak(&pts, k), name, s.color, bg);
            }
        }
        Xabcd if pts.len() >= 2 => {
            // The two triangles, XAB and BCD.
            for k in [0, 2] {
                if let Some(t) = pts.get(k..k + 3) {
                    p.add(Shape::convex_polygon(t.to_vec(), fill, Stroke::NONE));
                }
            }
            for w in pts.windows(2) {
                line(p, w[0], w[1], s, d.style.line);
            }
            // Each leg as a share of the one it retraces, on a dashed line
            // between their ends: AB/XA on X–B, BC/AB on A–C, CD/BC on
            // B–D, and AD/XA (D against the whole XA leg) on X–D.
            let thin = Stroke::new(1.0, s.color.gamma_multiply(0.7));
            let q = &d.pts;
            // (a, b, c): the leg b→c against a→b, shown between a's and c's points.
            for (a, b, c) in [(0, 1, 2), (1, 2, 3), (2, 3, 4), (0, 1, 4)] {
                let (Some(&x), Some(&y)) = (pts.get(a), pts.get(c)) else {
                    continue;
                };
                let leg = q[b].p - q[a].p;
                let v = if leg.abs() > 0.0 {
                    ((q[c].p - q[b].p) / leg).abs()
                } else {
                    0.0
                };
                p.extend(Shape::dashed_line(&[x, y], thin, 5.0, 4.0));
                tag(p, x + (y - x) / 2.0, false, &format!("{v:.3}"), s.color, bg);
            }
            for (k, name) in ["X", "A", "B", "C", "D"].iter().enumerate().take(pts.len()) {
                tag(p, pts[k], peak(&pts, k), name, s.color, bg);
            }
        }
        HeadShoulders if pts.len() >= 2 => {
            if pts.len() >= 3 {
                for k in (0..pts.len() - 2).step_by(2) {
                    p.add(Shape::convex_polygon(pts[k..k + 3].to_vec(), fill, Stroke::NONE));
                }
            }
            for w in pts.windows(2) {
                line(p, w[0], w[1], s, d.style.line);
            }
            if let Some((at, target)) = neckline(d, g) {
                // The neckline over the whole pattern.
                let (i0, i1) = (g.tm.index(d.pts[0].t), g.tm.index(d.pts[d.pts.len() - 1].t));
                let ends = [i0, i1].map(|i| pos2(g.tm.x.x(i), g.y.y(at(i))));
                line(p, ends[0], ends[1], s, LineStyle::Dashed);
                if target.is_finite() {
                    let x = pts[6].x;
                    let y = g.y.y(target);
                    let thin = Stroke::new(1.0, s.color.gamma_multiply(0.8));
                    p.extend(Shape::dashed_line(&[pts[6], pos2(x, y)], thin, 3.0, 3.0));
                    p.hline(x - 24.0..=x + 24.0, y, Stroke::new(s.width, s.color));
                    let top = d.pts[3].p > at(g.tm.index(d.pts[3].t));
                    tag(
                        p,
                        pos2(x, y),
                        !top,
                        &trf!("Target {}", format::price(target, g.decimals)),
                        s.color,
                        bg,
                    );
                }
            }
            for (k, name) in [(1, tr("Left shoulder")), (3, tr("Head")), (5, tr("Right shoulder"))] {
                if k < pts.len() {
                    tag(p, pts[k], peak(&pts, k), name, s.color, bg);
                }
            }
        }
        ElliottImpulse | ElliottCorrection | ElliottTriangle if pts.len() >= 2 => {
            for w in pts.windows(2) {
                line(p, w[0], w[1], s, d.style.line);
            }
            // The start has no label.
            let names: &[&str] = match d.tool {
                ElliottImpulse => &["1", "2", "3", "4", "5"],
                ElliottCorrection => &["A", "B", "C"],
                _ => &["A", "B", "C", "D", "E"],
            };
            for (k, name) in (1..pts.len()).zip(names) {
                tag(p, pts[k], peak(&pts, k), name, s.color, bg);
            }
        }
        Callout if pts.len() >= 2 => {
            let galley = bubble_galley(p, d, shown_text(d));
            if let Some(rect) = bubble_rect(d, g, shown_text(d)) {
                let col = c32(d.style.color);
                let tip = pts[0];
                if !rect.contains(tip) {
                    let n = (tip - rect.center()).normalized();
                    let side = vec2(-n.y, n.x) * 7.0;
                    p.add(Shape::convex_polygon(
                        vec![tip, rect.center() + side, rect.center() - side],
                        col,
                        Stroke::NONE,
                    ));
                }
                p.rect_filled(rect, CornerRadius::same(5), col);
                let ink = d.style.text_color.map_or(Color32::WHITE, c32);
                p.galley_with_override_text_color(rect.min + BUBBLE_PAD, galley, ink);
            }
        }
        PriceLabel if !pts.is_empty() => {
            let text = price_label_text(d, g);
            let galley = bubble_galley(p, d, &text);
            if let Some(rect) = bubble_rect(d, g, &text) {
                let col = c32(d.style.color);
                let tip = pts[0];
                p.add(Shape::convex_polygon(
                    vec![
                        tip,
                        rect.left_bottom() + vec2(14.0, -1.0),
                        rect.left_bottom() + vec2(4.0, -1.0),
                    ],
                    col,
                    Stroke::NONE,
                ));
                p.rect_filled(rect, CornerRadius::same(5), col);
                p.galley(rect.min + BUBBLE_PAD, galley, Color32::WHITE);
                p.circle_filled(tip, 2.5, col);
            }
        }
        Triangle if pts.len() >= 2 => {
            let poly = pts.clone();
            if poly.len() >= 3 {
                p.add(Shape::convex_polygon(poly.clone(), fill, Stroke::NONE));
            }
            p.add(Shape::Path(PathShape::closed_line(
                poly,
                PathStroke::new(s.width, s.color),
            )));
        }
        Rectangle | PriceRange | DateRange | DatePriceRange if pts.len() >= 2 => {
            let rect = Rect::from_two_pos(pts[0], pts[1]);
            p.rect_filled(rect, CornerRadius::ZERO, fill);
            if d.tool == Rectangle {
                p.rect_stroke(rect, CornerRadius::ZERO, s, egui::StrokeKind::Middle);
            } else {
                measure(p, d, g, pts[0], pts[1], s);
            }
        }
        Ellipse if pts.len() >= 2 => {
            let rect = Rect::from_two_pos(pts[0], pts[1]);
            let ring = ellipse_ring(rect);
            p.add(Shape::convex_polygon(ring.clone(), fill, Stroke::NONE));
            p.add(Shape::Path(PathShape::closed_line(
                ring,
                PathStroke::new(s.width, s.color),
            )));
        }
        LongPosition | ShortPosition => {
            if let Some((x0, x1, e, t, st)) = position_parts(d, g) {
                let (ye, yt, ys) = (g.y.y(e), g.y.y(t), g.y.y(st));
                // The colours are the drawing's: target (its colour) and
                // stop (its second colour).
                let (tc, sc) = position_colors(&d.style);
                let shade = d.style.shade(d.tool);
                let (green, red) = (tc.gamma_multiply(shade), sc.gamma_multiply(shade));
                p.rect_filled(
                    Rect::from_x_y_ranges(x0..=x1, ye.min(yt)..=ye.max(yt)),
                    CornerRadius::ZERO,
                    green,
                );
                p.rect_filled(
                    Rect::from_x_y_ranges(x0..=x1, ye.min(ys)..=ye.max(ys)),
                    CornerRadius::ZERO,
                    red,
                );
                p.hline(x0..=x1, ye, Stroke::new(1.0, POSITION_ENTRY));
                let pct = |a: f64| (a / e - 1.0) * 100.0;
                let rr = if (e - st).abs() > 0.0 {
                    ((t - e) / (e - st)).abs()
                } else {
                    0.0
                };
                let cx = (x0 + x1) / 2.0;
                let (up_t, up_s) = (yt < ye, ys < ye);
                let place = |up: bool| if up { Align2::CENTER_BOTTOM } else { Align2::CENTER_TOP };
                label(
                    p,
                    pos2(cx, yt + if up_t { -4.0 } else { 4.0 }),
                    place(up_t),
                    &trf!(
                        "Target: {} ({})",
                        format::price(t, g.decimals),
                        format::signed_pct(pct(t))
                    ),
                    Color32::WHITE,
                    tc,
                );
                label(
                    p,
                    pos2(cx, ys + if up_s { -4.0 } else { 4.0 }),
                    place(up_s),
                    &trf!(
                        "Stop: {} ({})",
                        format::price(st, g.decimals),
                        format::signed_pct(pct(st))
                    ),
                    Color32::WHITE,
                    sc,
                );
                // The size: how much to buy or sell so the stop loses the
                // risk asked for, and what that wins at the target. Only
                // while the position is selected or pointed at (or being
                // placed), so a chart full of them stays readable, unless
                // "Always show stats" is on (TradingView's option, off by
                // default).
                if sel || d.style.stats {
                    let sizing = d.style.sizing.unwrap_or_default();
                    let mut text = trf!("Risk/reward ratio: {rr:.2}");
                    if let Some((q, risk)) = sizing.qty(e, st) {
                        text.push('\n');
                        text.push_str(&trf!("Qty: {}", sizing.qty_text(q)));
                        text.push('\n');
                        text.push_str(&trf!(
                            "Risk: {} · Reward: {}",
                            format::price(risk, 2),
                            format::price(q * (t - e).abs(), 2)
                        ));
                    }
                    // Right of the position, or left of it when that would
                    // run under the price scale.
                    let w = p
                        .layout_no_wrap(text.clone(), theme::medium(12.0), Color32::WHITE)
                        .size()
                        .x
                        + 12.0;
                    let (at, align) = if x1 + 6.0 + w > g.rect.right() && x0 - 6.0 - w > g.rect.left() {
                        (pos2(x0 - 6.0, ye), Align2::RIGHT_CENTER)
                    } else {
                        (pos2(x1 + 6.0, ye), Align2::LEFT_CENTER)
                    };
                    label(p, at, align, &text, Color32::WHITE, Color32::from_gray(90));
                }
            }
        }
        AnchoredVwap if !d.pts.is_empty() => {
            let line = vwap_points(d, g);
            if line.len() >= 2 {
                p.add(Shape::Path(PathShape::line(
                    line.clone(),
                    PathStroke::new(s.width, s.color),
                )));
            }
            if let (true, Some(end)) = (d.style.labels, line.last()) {
                label(
                    p,
                    *end + vec2(6.0, 0.0),
                    Align2::LEFT_CENTER,
                    tr("VWAP"),
                    Color32::WHITE,
                    s.color,
                );
            }
            p.circle_filled(line.first().copied().unwrap_or(pts[0]), 3.0, s.color);
        }
        FixedRangeVolumeProfile | AnchoredVolumeProfile if !d.pts.is_empty() => {
            if let Some((prof, x0, x1)) = range_profile(d, g) {
                let look = profile_look(&d.style);
                let width = ((x1 - x0) * 0.3).max(40.0);
                super::profile::paint_profile(p, &prof, &look, &g.y, x0, width, false, (x0, x1));
                let (top, bot) = g.y.span(prof.lo + prof.step * prof.rows() as f64, prof.lo);
                let frame = Rect::from_x_y_ranges(x0..=x1, top..=bot);
                p.rect_stroke(
                    frame,
                    CornerRadius::ZERO,
                    Stroke::new(1.0, s.color.gamma_multiply(0.5)),
                    egui::StrokeKind::Middle,
                );
            }
        }
        Text if !pts.is_empty() => {
            let color = c32(d.style.color);
            let galley = layout_text(p, shown_text(d), &d.style, color, egui::Align::Min);
            let b = TextBox {
                anchor: pts[0],
                size: text_size(shown_text(d), &d.style),
                rot: egui::emath::Rot2::from_angle(d.style.angle.to_radians()),
            };
            if sel {
                // Its box, and the stalk up to the turning knob.
                let edge = Stroke::new(1.0, color.gamma_multiply(0.5));
                let corners = [
                    vec2(0.0, 0.0),
                    vec2(b.size.x, 0.0),
                    vec2(b.size.x, -b.size.y),
                    vec2(0.0, -b.size.y),
                ]
                .map(|c| b.to_screen(c));
                p.add(Shape::closed_line(corners.to_vec(), edge));
                p.line_segment([b.to_screen(vec2(b.size.x / 2.0, -b.size.y)), b.handles()[2]], edge);
            }
            p.add(
                egui::epaint::TextShape::new(b.to_screen(vec2(0.0, -b.size.y)), galley, color)
                    .with_angle(d.style.angle.to_radians()),
            );
        }
        ArrowUp | ArrowDown if !pts.is_empty() => {
            let up = d.tool == ArrowUp;
            let tip = pts[0];
            let sz = 10.0;
            let dir = if up { -1.0 } else { 1.0 };
            let base = tip + vec2(0.0, -dir * sz);
            p.add(Shape::convex_polygon(
                vec![
                    tip,
                    base + vec2(sz * 0.7, 0.0),
                    base + vec2(sz * 0.25, 0.0),
                    base + vec2(sz * 0.25, -dir * sz),
                    base + vec2(-sz * 0.25, -dir * sz),
                    base + vec2(-sz * 0.25, 0.0),
                    base + vec2(-sz * 0.7, 0.0),
                ]
                .into_iter()
                .collect::<Vec<_>>(),
                s.color,
                Stroke::NONE,
            ));
            if !d.text.is_empty() {
                p.text(
                    tip + vec2(0.0, dir * -26.0),
                    Align2::CENTER_CENTER,
                    &d.text,
                    theme::medium(12.0),
                    c32(d.style.text_color()),
                );
            }
        }
        _ => {
            for w in pts.windows(2) {
                line(p, w[0], w[1], s, d.style.line);
            }
        }
    }
    if d.style.stats
        && d.tool.has_stats()
        && pts.len() >= 2
        && let Some(text) = stats_text(d, g)
    {
        let galley = p.layout_no_wrap(text, theme::medium(12.0), s.color.to_opaque());
        let size = galley.size() + vec2(14.0, 8.0);
        // Beside the second point, away from the line.
        let below = pts[1].y >= pts[0].y;
        let at = pts[1] + vec2(10.0, if below { 10.0 } else { -10.0 - size.y });
        let mut box_ = Rect::from_min_size(at, size);
        box_ = box_.translate(vec2((r.right() - 4.0 - box_.right()).min(0.0), 0.0));
        p.rect_filled(box_, CornerRadius::same(5), bg.gamma_multiply(0.92));
        p.rect_stroke(
            box_,
            CornerRadius::same(5),
            Stroke::new(1.0, s.color.gamma_multiply(0.6)),
            egui::StrokeKind::Inside,
        );
        p.galley(box_.min + vec2(7.0, 4.0), galley, s.color.to_opaque());
    }
    // Lines and boxes carry their text where the drawing bar puts it;
    // other tools' sits above their first point.
    if !d.text.is_empty() && d.tool.carries_text() {
        paint_carried_text(p, d, g, c32(d.style.text_color()), bg);
    } else if !d.text.is_empty()
        && !matches!(d.tool, Text | ArrowUp | ArrowDown | Callout)
        && let Some(&first) = pts.first()
    {
        p.text(
            first + vec2(0.0, -4.0),
            Align2::LEFT_BOTTOM,
            &d.text,
            theme::medium(d.style.font as f32 * 0.9),
            c32(d.style.text_color()),
        );
    }
    if sel {
        let hover = p.ctx().pointer_hover_pos();
        for (i, q) in handle_points(d, g).into_iter().enumerate() {
            let over = hover.is_some_and(|h| h.distance(q) <= 8.0);
            if wrap_handle(d.tool) == Some(i) {
                let turn = if d.tool == Text { d.style.angle } else { 0.0 };
                paint_side_handle(p, q, c32(d.style.color), turn, over);
                continue;
            }
            // A callout's bubble is held anywhere; no dot over its text.
            if is_bubble(d.tool, Part::Point(i)) {
                continue;
            }
            let knob = d.tool == Text && i == 2;
            paint_handle(p, q, c32(d.style.color), knob, over);
        }
    }
}

/// A handle's ring: the drawing's colour, or grey for a very light one,
/// which would vanish around the white.
fn handle_ring(color: Color32) -> Color32 {
    let [r, g, b, _] = color.to_array();
    if (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000 > 200 {
        Color32::from_gray(70)
    } else {
        color.to_opaque()
    }
}

/// The handle at the side of a text that sets the width it wraps to: an
/// upright white bar in a ring, turned with the text (degrees).
fn paint_side_handle(p: &Painter, q: Pos2, color: Color32, turn: f32, hover: bool) {
    let ring = handle_ring(color);
    let rot = egui::emath::Rot2::from_angle(turn.to_radians());
    let bar = |half: f32, width: f32, c: Color32| {
        let (a, b) = (q - rot * vec2(0.0, half), q + rot * vec2(0.0, half));
        p.line_segment([a, b], Stroke::new(width, c));
        p.circle_filled(a, width / 2.0, c);
        p.circle_filled(b, width / 2.0, c);
    };
    let grow = if hover { 1.0 } else { 0.0 };
    if hover {
        bar(5.0, 15.0, ring.gamma_multiply(0.22));
    }
    bar(4.5, 7.0 + grow, ring);
    bar(4.5, 3.0 + grow, Color32::WHITE);
}

/// One of a selected drawing's handles: a small white dot in a ring of the
/// drawing's colour, a little bigger with a halo
/// under the pointer. The text's turning knob carries a turn arrow.
fn paint_handle(p: &Painter, q: Pos2, color: Color32, knob: bool, hover: bool) {
    let ring = handle_ring(color);
    let rad = if knob { 8.5 } else { 5.5 } + if hover { 1.0 } else { 0.0 };
    if hover {
        p.circle_filled(q, rad + 4.0, ring.gamma_multiply(0.22));
    }
    p.circle_filled(q, rad, ring);
    if knob {
        // Filled in the ring's colour with a white turn arrow on top.
        p.text(
            q,
            Align2::CENTER_CENTER,
            egui_phosphor::regular::ARROW_CLOCKWISE,
            theme::regular(rad * 1.3),
            Color32::WHITE,
        );
    } else {
        p.circle_filled(q, rad - 2.0, Color32::WHITE);
    }
}

/// Whether point `k` of a zigzag is a high (its label goes above): higher
/// than the point before it, or than the one after for the first.
fn peak(pts: &[Pos2], k: usize) -> bool {
    let y = pts[k].y;
    match (k.checked_sub(1).and_then(|i| pts.get(i)), pts.get(k + 1)) {
        (Some(prev), _) => y < prev.y,
        (None, Some(next)) => y < next.y,
        _ => true,
    }
}

/// A highlighter's stroke: wide, by its width step.
fn highlighter_width(st: &DrawStyle) -> f32 {
    6.0 + st.width.clamp(1, 4) as f32 * 5.0
}

/// Saved before these tools had colours of their own: the default style's.
fn old_default(st: &DrawStyle) -> bool {
    st.color == Rgba::hex(0x2962FF) && st.fill == Rgba::hex(0x2962FF).transp(80)
}

/// The grey of a Long or Short position's entry line (and its tag on the
/// price scale while the position is moved).
pub const POSITION_ENTRY: Color32 = Color32::from_gray(140);

/// A long or short position's target and stop colours: its colour and its
/// second colour (green and red to start with).
pub fn position_colors(st: &DrawStyle) -> (Color32, Color32) {
    if old_default(st) {
        return (Color32::from_rgb(8, 153, 129), Color32::from_rgb(242, 54, 69));
    }
    (c32(st.color).to_opaque(), c32(st.fill).to_opaque())
}

/// A volume profile drawing's look: up volume in its colour, down volume
/// in its second colour, the value area stronger, as TradingView's.
fn profile_look(st: &DrawStyle) -> super::profile::ProfileLook {
    let mut look = super::profile::ProfileLook::default();
    let down = if st.fill == Rgba::hex(0x2962FF).transp(80) {
        Rgba::hex(0xFBC02D)
    } else {
        st.fill
    };
    let with = |c: Rgba, a: u32| c32(Rgba((c.0 & 0xFFFF_FF00) | a));
    look.up = with(st.color, 0x4D);
    look.va_up = with(st.color, 0xB3);
    look.down = with(down, 0x4D);
    look.va_down = with(down, 0xB3);
    look
}

/// The bars a volume-profile tool covers: between its two points, or
/// from its point to the last bar.
fn tool_range(d: &Drawing, tm: &TimeMap) -> Option<(usize, usize)> {
    let n = tm.bars.len();
    if n == 0 {
        return None;
    }
    let idx = |t: i64| tm.index(t).round().clamp(0.0, (n - 1) as f64) as usize;
    let a = idx(d.pts.first()?.t);
    let b = match (d.tool, d.pts.get(1)) {
        (Tool::FixedRangeVolumeProfile, Some(q)) => idx(q.t),
        _ => n - 1,
    };
    Some((a.min(b), a.max(b)))
}

/// The same, for a drawing that's a volume profile.
pub fn profile_range(d: &Drawing, bars: &[Bar], tf: opentern_core::Timeframe) -> Option<(usize, usize)> {
    if !matches!(d.tool, Tool::FixedRangeVolumeProfile | Tool::AnchoredVolumeProfile) {
        return None;
    }
    let tm = TimeMap {
        bars,
        step: tf.millis().unwrap_or(30 * 86_400_000),
        x: XMap {
            right: 0.0,
            right_index: 0.0,
            bar_w: 1.0,
        },
    };
    tool_range(d, &tm)
}

fn range_profile(d: &Drawing, g: &Geo) -> Option<(opentern_series::profile::Profile, f32, f32)> {
    let (a, b) = tool_range(d, &g.tm)?;
    let prof = match g.chart {
        Some(c) => volume_profile(&c.profile_bars(a, b), 24, 0.7, c.symbol.tick_size),
        None => volume_profile(&g.tm.bars[a..=b], 24, 0.7, 0.0),
    }?;
    let half = g.tm.x.bar_w / 2.0;
    Some((prof, g.tm.x.x(a as f64) - half, g.tm.x.x(b as f64) + half))
}

/// The anchored VWAP's line on screen.
fn vwap_points(d: &Drawing, g: &Geo) -> Vec<Pos2> {
    let Some((a, _)) = tool_range(d, &g.tm) else {
        return Vec::new();
    };
    opentern_series::profile::anchored_vwap(g.tm.bars, a)
        .into_iter()
        .enumerate()
        .map(|(k, v)| pos2(g.tm.x.x((a + k) as f64), g.y.y(v)))
        .collect()
}

/// The measuring tools' labels: price change, bars, time.
fn measure(p: &Painter, d: &Drawing, g: &Geo, a: Pos2, b: Pos2, s: Stroke) {
    let (pa, pb) = (d.pts[0].p, d.pts[1].p);
    let dp = pb - pa;
    let pct = if pa != 0.0 { dp / pa * 100.0 } else { 0.0 };
    let bars = (g.tm.index(d.pts[1].t) - g.tm.index(d.pts[0].t)).round() as i64;
    let span = (d.pts[1].t - d.pts[0].t).abs();
    let days = span / 86_400_000;
    let hours = span / 3_600_000 % 24;
    let mins = span / 60_000 % 60;
    let time = if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    };
    let text = match d.tool {
        Tool::PriceRange => format!("{} ({})", format::price(dp, g.decimals), format::signed_pct(pct)),
        Tool::DateRange => trf!("{bars} bars, {time}"),
        _ => trf!(
            "{} ({})\n{bars} bars, {time}",
            format::price(dp, g.decimals),
            format::signed_pct(pct)
        ),
    };
    // Up in the drawing's colour, down in red.
    let col = if dp >= 0.0 {
        s.color.to_opaque()
    } else {
        Color32::from_rgb(242, 54, 69)
    };
    let r = Rect::from_two_pos(a, b);
    p.arrow(pos2(r.center().x, a.y), vec2(0.0, b.y - a.y), Stroke::new(1.0, s.color));
    p.arrow(pos2(a.x, r.center().y), vec2(b.x - a.x, 0.0), Stroke::new(1.0, s.color));
    let at = pos2(r.center().x, r.bottom() + 6.0);
    let g2 = p.layout(text, theme::medium(12.0), Color32::WHITE, 300.0);
    let lr = Align2::CENTER_TOP.anchor_size(at, g2.size() + vec2(14.0, 8.0));
    p.rect_filled(lr, CornerRadius::same(5), col);
    p.galley(lr.min + vec2(7.0, 4.0), g2, Color32::WHITE);
}

/// The quick measure, as on TradingView: a blue (up) or red (down) box
/// with arrows, and a label with the change, its percent and ticks, the
/// bars and time between, and the volume traded.
pub fn paint_measure(
    p: &Painter,
    sym: &opentern_core::Symbol,
    bars: &[opentern_core::Bar],
    g: &Geo,
    a: Anchor,
    b: Anchor,
) {
    let tick = sym.tick_size;
    let (pa, pb) = (pos2(g.tm.x(a.t), g.y.y(a.p)), pos2(g.tm.x(b.t), g.y.y(b.p)));
    let up = b.p >= a.p;
    let col = measure_color(up);
    let r = Rect::from_two_pos(pa, pb);
    p.rect_filled(r, CornerRadius::ZERO, col.gamma_multiply(0.2));
    let s = Stroke::new(1.0, col);
    // Arrows with small fixed heads (egui's scale with the length).
    let arrow = |from: Pos2, to: Pos2| {
        let d = to - from;
        if d.length() < 8.0 {
            return;
        }
        let u = d.normalized();
        let n = vec2(-u.y, u.x);
        p.line_segment([from, to], s);
        p.line_segment([to, to - u * 6.0 + n * 4.0], s);
        p.line_segment([to, to - u * 6.0 - n * 4.0], s);
    };
    arrow(pos2(r.center().x, pa.y), pos2(r.center().x, pb.y));
    arrow(pos2(pa.x, r.center().y), pos2(pb.x, r.center().y));
    let dp = b.p - a.p;
    let pct = if a.p != 0.0 { dp / a.p * 100.0 } else { 0.0 };
    let ticks = if tick > 0.0 { (dp / tick).round() } else { 0.0 };
    let (i0, i1) = (g.tm.index(a.t), g.tm.index(b.t));
    let nb = (i1 - i0).round() as i64;
    let span = (b.t - a.t).abs();
    let (days, hours, mins) = (span / 86_400_000, span / 3_600_000 % 24, span / 60_000 % 60);
    let time = match (days, hours, mins) {
        (d, 0, _) if d > 0 => format!("{d}d"),
        (d, h, _) if d > 0 => format!("{d}d {h}h"),
        (_, h, 0) if h > 0 => format!("{h}h"),
        (_, h, m) if h > 0 => format!("{h}h {m}m"),
        (_, _, m) => format!("{m}m"),
    };
    let (lo, hi) = (
        i0.min(i1).round().max(0.0) as usize,
        i1.max(i0).round().max(0.0) as usize,
    );
    let vol: f64 = bars
        .iter()
        .skip(lo)
        .take((hi + 1).saturating_sub(lo))
        .map(|b| b.volume)
        .sum();
    let sign = if dp >= 0.0 { "" } else { "−" };
    let mut text = trf!(
        "{sign}{} ({}) {sign}{}\n{nb} bars, {time}",
        format::grouped(dp.abs(), g.decimals),
        format::signed_pct(pct),
        format::grouped(ticks.abs(), 0),
    );
    if vol > 0.0 {
        text.push_str(&trf!("\nVol {}", format::compact_for(vol, sym)));
    }
    let mut job = egui::text::LayoutJob::simple(text, theme::medium(12.0), Color32::WHITE, f32::INFINITY);
    job.halign = egui::Align::Center;
    let galley = p.layout_job(job);
    let size = galley.size() + vec2(20.0, 12.0);
    // Above an up move, below a down one, as TradingView; flipped or
    // pulled in when that would leave the pane.
    let above = Align2::CENTER_BOTTOM.anchor_size(pos2(r.center().x, r.top() - 8.0), size);
    let below = Align2::CENTER_TOP.anchor_size(pos2(r.center().x, r.bottom() + 8.0), size);
    let mut at = match (up, above.top() >= g.rect.top(), below.bottom() <= g.rect.bottom()) {
        (true, true, _) | (false, true, false) => above,
        (false, _, true) | (true, false, true) => below,
        _ => Align2::CENTER_TOP.anchor_size(pos2(r.center().x, g.rect.top() + 6.0), size),
    };
    let dx = (g.rect.left() + 4.0 - at.left()).max(0.0) - (at.right() - g.rect.right() + 4.0).max(0.0);
    at = at.translate(vec2(dx, 0.0));
    p.rect_filled(at, CornerRadius::same(4), col);
    p.galley(pos2(at.center().x, at.top() + 6.0), galley, Color32::WHITE);
}

/// TradingView's measure colours.
pub fn measure_color(up: bool) -> Color32 {
    if up {
        Color32::from_rgb(41, 98, 255)
    } else {
        Color32::from_rgb(242, 54, 69)
    }
}

/// Where a drawing's draggable handles are on screen.
pub fn handle_points(d: &Drawing, g: &Geo) -> Vec<Pos2> {
    match d.tool {
        Tool::AnchoredVwap => vwap_points(d, g).into_iter().take(1).collect(),
        Tool::Brush => d.pts.first().map(|a| vec![g.pos(*a)]).unwrap_or_default(),
        Tool::HorizontalLine => d
            .pts
            .first()
            .map(|a| vec![pos2(g.rect.center().x, g.y.y(a.p))])
            .unwrap_or_default(),
        Tool::VerticalLine => d
            .pts
            .first()
            .map(|a| vec![pos2(g.tm.x(a.t), g.rect.center().y)])
            .unwrap_or_default(),
        Tool::ParallelChannel if d.pts.len() >= 3 => {
            let (a, b) = (g.pos(d.pts[0]), g.pos(d.pts[1]));
            let off = g.pos(d.pts[2]).y - a.y;
            vec![a, b, pos2((a.x + b.x) / 2.0, (a.y + b.y) / 2.0 + off)]
        }
        Tool::Text => TextBox::of(d, g).map(|b| b.handles().to_vec()).unwrap_or_default(),
        // Its points, then the middle of its box's right side.
        Tool::Callout => {
            let side = bubble_rect(d, g, shown_text(d)).map(|r| r.right_center());
            d.pts.iter().map(|a| g.pos(*a)).chain(side).collect()
        }
        // Its two corners first (as drawn), the other two, then the middle
        // of each side: top (first point's price), right, bottom, left.
        Tool::Rectangle if d.pts.len() >= 2 => {
            let (a, b) = (g.pos(d.pts[0]), g.pos(d.pts[1]));
            let (mx, my) = ((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
            vec![
                a,
                b,
                pos2(b.x, a.y),
                pos2(a.x, b.y),
                pos2(mx, a.y),
                pos2(b.x, my),
                pos2(mx, b.y),
                pos2(a.x, my),
            ]
        }
        Tool::Highlighter => d.pts.first().map(|a| vec![g.pos(*a)]).unwrap_or_default(),
        // On the middle line's ends: only the times count.
        Tool::RegressionTrend => match regression(d, g) {
            Some(f) => {
                let (x0, x1) = (g.tm.x.x(f.i0 as f64), g.tm.x.x(f.i1 as f64));
                let (a, b) = (pos2(x0, g.y.y(f.at0)), pos2(x1, g.y.y(f.at1)));
                // In the order of the points.
                if g.tm.index(d.pts[0].t) <= g.tm.index(d.pts[1].t) {
                    vec![a, b]
                } else {
                    vec![b, a]
                }
            }
            None => d.pts.iter().map(|a| g.pos(*a)).collect(),
        },
        Tool::FlatTopBottom if d.pts.len() >= 3 => {
            let (a, b) = (g.pos(d.pts[0]), g.pos(d.pts[1]));
            vec![a, b, pos2((a.x + b.x) / 2.0, g.y.y(d.pts[2].p))]
        }
        Tool::LongPosition | Tool::ShortPosition if d.pts.len() >= 3 => {
            let x0 = g.tm.x(d.pts[0].t);
            let x1 = g.tm.x(d.pts[1].t);
            vec![
                pos2(x0, g.y.y(d.pts[0].p)),
                pos2(x0, g.y.y(d.pts[1].p)),
                pos2(x0, g.y.y(d.pts[2].p)),
                pos2(x1, g.y.y(d.pts[0].p)),
            ]
        }
        _ => d.pts.iter().map(|a| g.pos(*a)).collect(),
    }
}

/// How finely the pointer is on a drawing, the finest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grip {
    /// One of its handles.
    Handle,
    /// Something thin: a line, an edge, a level, its text.
    Line,
    /// A highlighter's wide stroke, away from its middle.
    Stroke,
    /// The inside of a shape.
    Inside,
}

/// Where the pointer is on a drawing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub part: Part,
    pub grip: Grip,
}

/// The drawing under `p`: the one rule for hover, clicks, drags and the
/// eraser. The finest hit wins, whatever the order (a line under a filled
/// box is still there to take, issue #180); between two alike, the one in
/// front. The handles of a selected drawing are on show, so they come
/// first of all, unless it's locked and they do nothing.
pub fn under<'a>(
    drawings: &'a [Drawing],
    tf: Timeframe,
    g: &Geo,
    p: Pos2,
    selected: impl Fn(u64) -> bool,
) -> Option<(&'a Drawing, Hit)> {
    drawings
        .iter()
        .rev()
        .filter(|d| d.shows_on(tf))
        .filter_map(|d| hit(d, g, p).map(|h| (d, h)))
        .min_by_key(|(d, h)| match h.grip {
            Grip::Handle if selected(d.id) && !d.locked => Grip::Handle,
            // (Any other handle counts as the line it's on.)
            grip => grip.max(Grip::Line),
        })
}

/// Where on `d`, if anywhere, `p` is.
pub fn hit(d: &Drawing, g: &Geo, p: Pos2) -> Option<Hit> {
    use Tool::*;
    if d.hidden {
        return None;
    }
    const NEAR: f32 = 7.0;
    let on = |part, grip| Some(Hit { part, grip });
    for (i, h) in handle_points(d, g).into_iter().enumerate() {
        if h.distance(p) <= NEAR + 1.0 && !is_bubble(d.tool, Part::Point(i)) {
            return on(Part::Point(i), Grip::Handle);
        }
    }
    // A callout's bubble moves alone; its tail takes the anchor along.
    if d.tool == Callout && bubble_rect(d, g, shown_text(d)).is_some_and(|b| b.expand(2.0).contains(p)) {
        return on(Part::Point(1), Grip::Line);
    }
    if on_carried_text(d, g, p) {
        return on(Part::Body, Grip::Line);
    }
    let pts: Vec<Pos2> = d.pts.iter().map(|a| g.pos(*a)).collect();
    let r = g.rect;
    let near_seg = |a: Pos2, b: Pos2| dist_to_segment(p, a, b) <= NEAR;
    // A shape: on its outline, inside it, or off it.
    let shape = |outline: &[Pos2]| {
        let n = outline.len();
        if (0..n).any(|i| near_seg(outline[i], outline[(i + 1) % n])) {
            Some(Grip::Line)
        } else {
            point_in_poly(p, outline).then_some(Grip::Inside)
        }
    };
    let corners = |q: Rect| [q.left_top(), q.right_top(), q.right_bottom(), q.left_bottom()];
    let line = |hit: bool| hit.then_some(Grip::Line);
    let grip = match d.tool {
        TrendLine | Arrow if pts.len() >= 2 => {
            let (a, b) = extend(pts[0], pts[1], d.style.extend_left, d.style.extend_right, r);
            line(near_seg(a, b))
        }
        Ray if pts.len() >= 2 => line(near_seg(pts[0], ray_end(pts[0], pts[1], r))),
        ExtendedLine if pts.len() >= 2 => {
            let (a, b) = extend(pts[0], pts[1], true, true, r);
            line(near_seg(a, b))
        }
        HorizontalLine if !pts.is_empty() => line((p.y - pts[0].y).abs() <= NEAR),
        HorizontalRay if !pts.is_empty() => line((p.y - pts[0].y).abs() <= NEAR && p.x >= pts[0].x - NEAR),
        VerticalLine if !pts.is_empty() => line((p.x - pts[0].x).abs() <= NEAR),
        CrossLine if !pts.is_empty() => line((p.x - pts[0].x).abs() <= NEAR || (p.y - pts[0].y).abs() <= NEAR),
        ParallelChannel if pts.len() >= 3 => {
            let off = vec2(0.0, pts[2].y - pts[0].y);
            let (a, b) = (pts[0], pts[1]);
            line(near_seg(a + off / 2.0, b + off / 2.0)).or_else(|| shape(&[a, b, b + off, a + off]))
        }
        Rectangle | PriceRange | DateRange | DatePriceRange if pts.len() >= 2 => {
            let rect = Rect::from_two_pos(pts[0], pts[1]);
            // A measure's two arrows, through its middle.
            let (c, arrows) = (rect.center(), d.tool != Rectangle);
            line(
                arrows
                    && (near_seg(pos2(c.x, rect.top()), pos2(c.x, rect.bottom()))
                        || near_seg(pos2(rect.left(), c.y), pos2(rect.right(), c.y))),
            )
            .or_else(|| shape(&corners(rect)))
        }
        Ellipse if pts.len() >= 2 => shape(&ellipse_ring(Rect::from_two_pos(pts[0], pts[1]))),
        FibRetracement | FibExtension if pts.len() >= 2 => {
            // Every level that's drawn, even those past 0 and 1.
            let (a, b) = (pts[0], pts[pts.len() - 1]);
            let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
            let x1 = if d.style.extend_right { r.right() } else { x1 };
            let (base, span) = fib_base_span(d);
            let ys: Vec<f32> = shown_levels(d)
                .into_iter()
                .map(|l| g.y.y(base + span * l.value))
                .collect();
            let on_line =
                ys.iter().any(|&y| near_seg(pos2(x0, y), pos2(x1, y))) || pts.windows(2).any(|w| near_seg(w[0], w[1]));
            line(on_line).or_else(|| {
                let (lo, hi) = ys
                    .iter()
                    .fold((a.y.min(b.y), a.y.max(b.y)), |(l, h), &y| (l.min(y), h.max(y)));
                Rect::from_x_y_ranges(x0..=x1, lo..=hi)
                    .contains(p)
                    .then_some(Grip::Inside)
            })
        }
        Pitchfork if pts.len() >= 3 => line(
            near_seg(pts[1], pts[2])
                || ForkGeo::of(d, &pts).is_some_and(|f| f.segments(d, r).into_iter().any(|(a, b)| near_seg(a, b))),
        )
        .or_else(|| point_in_poly(p, &[pts[0], pts[1], pts[2]]).then_some(Grip::Inside)),
        Path | Brush | Abcd | Xabcd | HeadShoulders | ElliottImpulse | ElliottCorrection | ElliottTriangle => {
            line(pts.windows(2).any(|w| near_seg(w[0], w[1])))
        }
        Highlighter => {
            let reach = highlighter_width(&d.style) / 2.0 + 2.0;
            let off = pts
                .windows(2)
                .map(|w| dist_to_segment(p, w[0], w[1]))
                .fold(f32::MAX, f32::min);
            (off <= reach).then_some(if off <= NEAR { Grip::Line } else { Grip::Stroke })
        }
        RegressionTrend => regression(d, g).and_then(|f| {
            let [up, mid, lo] = regression_lines(d, g, &f);
            line(near_seg(mid.0, mid.1)).or_else(|| shape(&[up.0, up.1, lo.1, lo.0]))
        }),
        FlatTopBottom => flat_parts(&pts).and_then(|q| {
            line(near_seg(q[0], q[1]) || near_seg(q[2], q[3])).or_else(|| point_in_poly(p, &q).then_some(Grip::Inside))
        }),
        FibTimeZone => line(time_zones(d, g).iter().any(|(_, x)| (p.x - x).abs() <= NEAR)),
        Callout => line(pts.len() >= 2 && near_seg(pts[0], pts[1])),
        PriceLabel => line(bubble_rect(d, g, &price_label_text(d, g)).is_some_and(|b| b.expand(2.0).contains(p))),
        Triangle if pts.len() >= 3 => shape(&pts),
        LongPosition | ShortPosition => position_parts(d, g).and_then(|(x0, x1, e, t, s)| {
            let ys = [g.y.y(e), g.y.y(t), g.y.y(s)];
            let (lo, hi) = (
                ys.iter().cloned().fold(f32::MAX, f32::min),
                ys.iter().cloned().fold(f32::MIN, f32::max),
            );
            line(near_seg(pos2(x0, ys[0]), pos2(x1, ys[0])))
                .or_else(|| shape(&corners(Rect::from_x_y_ranges(x0..=x1, lo..=hi))))
        }),
        Text => line(TextBox::of(d, g).is_some_and(|b| b.contains(p, 3.0))),
        ArrowUp | ArrowDown if !pts.is_empty() => line(pts[0].distance(p) <= 16.0),
        AnchoredVwap => line(vwap_points(d, g).windows(2).any(|w| near_seg(w[0], w[1]))),
        FixedRangeVolumeProfile | AnchoredVolumeProfile => range_profile(d, g).and_then(|(prof, x0, x1)| {
            let (top, bot) = g.y.span(prof.lo + prof.step * prof.rows() as f64, prof.lo);
            shape(&corners(Rect::from_x_y_ranges(x0..=x1, top..=bot)))
        }),
        _ => None,
    };
    on(Part::Body, grip?)
}

/// An ellipse in `rect`, as the many-sided shape it's drawn with.
fn ellipse_ring(rect: Rect) -> Vec<Pos2> {
    let half = rect.size() / 2.0;
    (0..64)
        .map(|i| {
            let a = i as f32 / 64.0 * std::f32::consts::TAU;
            rect.center() + vec2(a.cos() * half.x, a.sin() * half.y)
        })
        .collect()
}

fn point_in_poly(p: Pos2, poly: &[Pos2]) -> bool {
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    inside
}

/// Moves part of a drawing to a new anchor (or the whole drawing by the
/// difference between `from` and `to`).
pub fn drag(d: &mut Drawing, part: Part, from: Anchor, to: Anchor, tm: &TimeMap) {
    let bubble = is_bubble(d.tool, part);
    match part {
        _ if part == Part::Body || bubble => {
            let di = tm.index(to.t) - tm.index(from.t);
            let dp = to.p - from.p;
            for a in d.pts.iter_mut().skip(usize::from(bubble)) {
                let i = tm.index(a.t) + di;
                a.t = time_at(tm, i);
                a.p += dp;
            }
        }
        Part::Body => {}
        Part::Point(k) => match d.tool {
            Tool::LongPosition | Tool::ShortPosition if d.pts.len() >= 3 => match k {
                0 => {
                    // The entry moves the whole thing in time, and its price.
                    let di = tm.index(to.t) - tm.index(d.pts[0].t);
                    let t1 = time_at(tm, tm.index(d.pts[1].t) + di);
                    d.pts[0] = to;
                    d.pts[1].t = t1;
                    d.pts[2].t = t1;
                }
                1 => d.pts[1].p = to.p,
                2 => d.pts[2].p = to.p,
                _ => {
                    d.pts[1].t = to.t;
                    d.pts[2].t = to.t;
                }
            },
            // A rectangle's corners move a time and a price, its sides one.
            Tool::Rectangle if d.pts.len() >= 2 => match k {
                0 => d.pts[0] = to,
                1 => d.pts[1] = to,
                2 => (d.pts[1].t, d.pts[0].p) = (to.t, to.p),
                3 => (d.pts[0].t, d.pts[1].p) = (to.t, to.p),
                4 => d.pts[0].p = to.p,
                5 => d.pts[1].t = to.t,
                6 => d.pts[1].p = to.p,
                _ => d.pts[0].t = to.t,
            },
            Tool::HorizontalLine => {
                if let Some(a) = d.pts.first_mut() {
                    a.p = to.p;
                }
            }
            Tool::VerticalLine => {
                if let Some(a) = d.pts.first_mut() {
                    a.t = to.t;
                }
            }
            Tool::FlatTopBottom if k == 2 && d.pts.len() >= 3 => {
                // The flat line's handle moves its price only.
                d.pts[2] = Anchor { t: d.pts[0].t, p: to.p };
            }
            Tool::ParallelChannel if k == 2 && d.pts.len() >= 3 => {
                // The middle handle of the second line sets the channel width.
                let mid_p = (d.pts[0].p + d.pts[1].p) / 2.0;
                let off = to.p - mid_p;
                d.pts[2] = Anchor {
                    t: d.pts[0].t,
                    p: d.pts[0].p + off,
                };
            }
            _ => {
                if let Some(a) = d.pts.get_mut(k) {
                    *a = to;
                }
            }
        },
    }
}

pub(super) fn time_at(tm: &TimeMap, i: f64) -> i64 {
    let b = tm.bars;
    if b.is_empty() {
        return 0;
    }
    let last = b.len() as f64 - 1.0;
    let i = i.round();
    if i < 0.0 {
        b[0].time + (i * tm.step as f64) as i64
    } else if i > last {
        b[b.len() - 1].time + ((i - last) * tm.step as f64) as i64
    } else {
        b[i as usize].time
    }
}

/// A new drawing's first points, from where it was started.
pub fn start(id: u64, tool: Tool, a: Anchor, style: DrawStyle, tm: &TimeMap, visible_span: f64) -> Drawing {
    let pts = match tool {
        Tool::LongPosition | Tool::ShortPosition => {
            let sign = if tool == Tool::LongPosition { 1.0 } else { -1.0 };
            let t1 = time_at(tm, tm.index(a.t) + 20.0);
            let move_ = (visible_span * 0.08).max(a.p.abs() * 0.002);
            vec![
                a,
                Anchor {
                    t: t1,
                    p: a.p + sign * move_ * 2.0,
                },
                Anchor {
                    t: t1,
                    p: a.p - sign * move_,
                },
            ]
        }
        t if t.points() == 1 => vec![a],
        _ => vec![a, a],
    };
    Drawing {
        id,
        tool,
        pts,
        style,
        text: String::new(),
        locked: false,
        hidden: false,
        visible_on: None,
        group: None,
    }
}

/// Snaps a price to the nearest open/high/low/close of the bar under the
/// pointer, when it's within reach (the magnet).
pub fn magnet(bar: Option<&Bar>, price: f64, y: &YMap, py: f32) -> f64 {
    let Some(b) = bar else { return price };
    let mut best = (f32::MAX, price);
    for v in [b.open, b.high, b.low, b.close] {
        let d = (y.y(v) - py).abs();
        if d < best.0 {
            best = (d, v);
        }
    }
    if best.0 <= 30.0 { best.1 } else { price }
}

#[cfg(test)]
mod tests {

    /// No shortcut twice; TradingView's are kept. The tools added once
    /// the Alt Shift letters ran out have none.
    #[test]
    fn every_tool_has_its_own_shortcut() {
        let mut seen = std::collections::HashSet::new();
        for t in Tool::ALL {
            if t.shortcut().is_empty() {
                assert!(
                    Tool::ALL.iter().position(|x| *x == t) > Tool::ALL.iter().position(|x| *x == Tool::Cross),
                    "{t:?}"
                );
                continue;
            }
            assert!(seen.insert(t.shortcut()), "{t:?} shares {}", t.shortcut());
        }
        for g in Group::ALL {
            for t in g.tools() {
                assert!(Tool::ALL.contains(t), "{t:?} missing from Tool::ALL");
            }
        }
    }

    use super::*;

    /// A drawing's intervals: every one by default (and kept as none), a
    /// unit's range, a range reaching the top taking longer counts, and
    /// the two quick picks.
    #[test]
    fn visibility_picks_its_intervals() {
        let tf = |s: &str| Timeframe::parse(s).unwrap();
        let all = Visibility::default();
        for s in ["1s", "1", "15", "45", "1h", "4h", "1D", "1W", "1M", "12M", "120"] {
            assert!(all.shows(tf(s)), "{s}");
        }
        assert_eq!(all.clone().or_all(), None);
        let above = Visibility::and_above(tf("4h"));
        assert_eq!(
            ["15", "1h", "3h", "4h", "12h", "1D", "1W", "1M"].map(|s| above.shows(tf(s))),
            [false, false, false, true, true, true, true, true]
        );
        let shows = |of: &str, on: &[&str]| {
            let v = Visibility::and_below(tf(of));
            on.iter().map(|s| v.shows(tf(s))).collect::<Vec<_>>()
        };
        assert_eq!(
            shows("1h", &["1s", "1", "45", "60", "90", "120", "1h", "2h", "1D", "1M"]),
            [true, true, true, true, false, false, true, false, false, false]
        );
        assert_eq!(
            shows("1W", &["15", "4h", "24h", "1D", "7D", "8D", "1W", "2W", "1M"]),
            [true, true, true, true, true, false, true, false, false]
        );
        assert_eq!(
            shows("90", &["45", "90", "91", "1h", "2h"]),
            [true, true, false, true, false]
        );
        assert_eq!(shows("1M", &["4W", "5W", "1M", "3M"]), [true, false, true, false]);
        assert_eq!(shows("1", &["30s", "60s", "90s", "2"]), [true, true, false, false]);
        let only = Visibility::only(tf("4h"));
        assert_eq!(
            ["3h", "4h", "6h", "1D"].map(|s| only.shows(tf(s))),
            [false, true, false, false]
        );
        let mut v = Visibility::default();
        v.minutes.to = 59;
        v.minutes.from = 30;
        assert!(
            !v.shows(tf("15")) && v.shows(tf("30")) && v.shows(tf("90")),
            "1–59 takes 90 minutes"
        );
        v.minutes.to = 45;
        assert!(!v.shows(tf("90")));
        // Saved only when set, and drawings from before read as every interval.
        let mut d: Drawing = serde_json::from_str(r#"{"id":1,"tool":"TrendLine","pts":[],"style":{}}"#).unwrap();
        assert!(d.shows_on(tf("1")) && !serde_json::to_string(&d).unwrap().contains("visible_on"));
        d.visible_on = above.or_all();
        let back: Drawing = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back, d);
        assert!(!back.shows_on(tf("15")) && back.shows_on(tf("1D")));
    }

    fn part(d: &Drawing, g: &Geo, p: Pos2) -> Option<Part> {
        hit(d, g, p).map(|h| h.part)
    }

    fn bars() -> Vec<Bar> {
        (0..10)
            .map(|i| Bar {
                time: i * 3_600_000,
                open: 1.0,
                high: 2.0,
                low: 0.5,
                close: 1.5,
                quote_volume: None,
                volume: 1.0,
            })
            .collect()
    }

    fn geo(b: &[Bar]) -> Geo<'_> {
        Geo {
            tm: TimeMap {
                bars: b,
                step: 3_600_000,
                x: XMap {
                    right: 1000.0,
                    right_index: 10.0,
                    bar_w: 100.0,
                },
            },
            y: YMap {
                top: 0.0,
                bottom: 100.0,
                lo: 0.0,
                hi: 10.0,
                log: false,
                invert: false,
            },
            rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 100.0)),
            decimals: 2,
            chart: None,
        }
    }

    #[test]
    fn time_maps_between_and_beyond_bars() {
        let b = bars();
        let g = geo(&b);
        assert_eq!(g.tm.index(3 * 3_600_000), 3.0);
        assert_eq!(g.tm.index(3 * 3_600_000 + 1_800_000), 3.5);
        assert_eq!(g.tm.index(12 * 3_600_000), 12.0);
        assert_eq!(g.tm.index(-2 * 3_600_000), -2.0);
        assert_eq!(g.tm.time(g.tm.x(5 * 3_600_000)), 5 * 3_600_000);
        assert_eq!(g.tm.time(g.tm.x(14 * 3_600_000)), 14 * 3_600_000);
    }

    #[test]
    fn hits_lines_and_handles_and_moves() {
        let b = bars();
        let g = geo(&b);
        let a0 = Anchor {
            t: 2 * 3_600_000,
            p: 2.0,
        };
        let a1 = Anchor {
            t: 6 * 3_600_000,
            p: 6.0,
        };
        let mut d = Drawing {
            id: 1,
            tool: Tool::TrendLine,
            pts: vec![a0, a1],
            style: DrawStyle::default(),
            text: String::new(),
            locked: false,
            hidden: false,
            visible_on: None,
            group: None,
        };
        let p0 = g.pos(a0);
        assert_eq!(part(&d, &g, p0), Some(Part::Point(0)));
        let mid = g.pos(Anchor {
            t: 4 * 3_600_000,
            p: 4.0,
        });
        assert_eq!(part(&d, &g, mid), Some(Part::Body));
        assert_eq!(part(&d, &g, mid + vec2(0.0, 30.0)), None);
        // Moving the body shifts both points by one bar and one unit.
        drag(
            &mut d,
            Part::Body,
            Anchor {
                t: 4 * 3_600_000,
                p: 4.0,
            },
            Anchor {
                t: 5 * 3_600_000,
                p: 5.0,
            },
            &g.tm,
        );
        assert_eq!(
            d.pts[0],
            Anchor {
                t: 3 * 3_600_000,
                p: 3.0
            }
        );
        assert_eq!(
            d.pts[1],
            Anchor {
                t: 7 * 3_600_000,
                p: 7.0
            }
        );
        d.hidden = true;
        assert_eq!(part(&d, &g, g.pos(d.pts[0])), None);
    }

    #[test]
    fn every_tool_is_in_one_group_and_long_position_has_three_points() {
        for g in Group::ALL {
            for t in g.tools() {
                assert_eq!(t.group(), Some(g));
            }
        }
        let b = bars();
        let g = geo(&b);
        let d = start(
            1,
            Tool::LongPosition,
            Anchor { t: 0, p: 5.0 },
            DrawStyle::default(),
            &g.tm,
            10.0,
        );
        assert_eq!(d.pts.len(), 3);
        assert!(d.pts[1].p > 5.0 && d.pts[2].p < 5.0);
    }

    #[test]
    fn magnet_snaps_when_close() {
        let b = bars();
        let g = geo(&b);
        // high = 2.0 sits at y = 80; a pointer at 78 snaps to it.
        assert_eq!(magnet(b.first(), 2.2, &g.y, 78.0), 2.0);
        assert_eq!(magnet(b.first(), 9.0, &g.y, 10.0), 9.0);
    }

    /// Drawings saved before levels were editable keep TradingView's set;
    /// edited levels are drawn on, in value order, and saved.
    #[test]
    fn fib_levels_default_edit_and_round_trip() {
        let old = r#"{"id":1,"tool":"FibRetracement","pts":[{"t":0,"p":110.0},{"t":60000,"p":100.0}],
            "style":{"color":0,"width":1,"line":"Solid","fill":0,"extend_left":false,
            "extend_right":false,"font":14,"labels":true}}"#;
        let mut d: Drawing = serde_json::from_str(old).unwrap();
        assert!(d.style.levels.is_none());
        let shown: Vec<f64> = shown_levels(&d).iter().map(|l| l.value).collect();
        assert_eq!(shown, [0.0, 0.236, 0.382, 0.5, 0.618, 0.786, 1.0]);
        assert_eq!(
            FibLevel::standard(Tool::FibExtension).iter().filter(|l| l.on).count(),
            11
        );
        // An untouched style saves no levels at all.
        assert!(!serde_json::to_string(&d.style).unwrap().contains("levels"));

        let mut levels = d.style.fib_levels(d.tool);
        levels.retain(|l| l.value != 0.236);
        levels.iter_mut().find(|l| l.value == 1.618).unwrap().on = true;
        levels.push(FibLevel {
            value: -0.27,
            color: Rgba::hex(0x2962FF),
            on: true,
        });
        d.style.levels = Some(levels);
        let shown: Vec<f64> = shown_levels(&d).iter().map(|l| l.value).collect();
        assert_eq!(shown, [-0.27, 0.0, 0.382, 0.5, 0.618, 0.786, 1.0, 1.618]);
        // 0 at the end point, 1 at the start.
        assert_eq!(fib_base_span(&d), (100.0, 10.0));

        let back: Drawing = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back, d);

        // Every level removed stays removed, also after a save.
        d.style.levels = Some(Vec::new());
        assert!(shown_levels(&d).is_empty());
        let back: Drawing = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert!(shown_levels(&back).is_empty());
    }

    fn text_at(tool: Tool, pts: Vec<Anchor>, text: &str) -> Drawing {
        Drawing {
            id: 1,
            tool,
            pts,
            style: DrawStyle::for_tool(tool),
            text: text.into(),
            locked: false,
            hidden: false,
            visible_on: None,
            group: None,
        }
    }

    /// The Text tool's handles: the right end of its baseline sizes it,
    /// the knob above turns it (snapping to level and to a trend line's
    /// slope); a turned text is hit where it's drawn.
    #[test]
    fn text_sizes_turns_and_is_hit_where_drawn() {
        let b = bars();
        let g = geo(&b);
        let mut d = text_at(
            Tool::Text,
            vec![Anchor {
                t: 2 * 3_600_000,
                p: 5.0,
            }],
            "Breakout",
        );
        let tb = TextBox::of(&d, &g).unwrap();
        let [anchor, size_h, turn_h, _] = tb.handles();
        assert_eq!(anchor, g.pos(d.pts[0]));
        assert_eq!(part(&d, &g, size_h), Some(Part::Point(1)));
        assert_eq!(part(&d, &g, turn_h), Some(Part::Point(2)));

        // Twice as far along the baseline: twice the size.
        let font = d.style.font as f32;
        drag_text(&mut d, 1, anchor + (size_h - anchor) * 2.0, &g, &[]);
        assert!((d.style.font as f32 - font * 2.0).abs() <= 1.0, "{}", d.style.font);

        // The knob straight above the anchor's right: turned -90° would put
        // it left; a nudge off level snaps back to 0.
        let tb = TextBox::of(&d, &g).unwrap();
        drag_text(&mut d, 2, tb.handles()[2] + vec2(2.0, 0.0), &g, &[]);
        assert_eq!(d.style.angle, 0.0, "snaps level");
        // Near a line's slope, it takes the slope.
        let knob = tb.handles()[2] - tb.anchor;
        let turn = |deg: f32| tb.anchor + egui::emath::Rot2::from_angle(deg.to_radians()) * knob;
        drag_text(&mut d, 2, turn(-28.5), &g, &[-30.0]);
        assert_eq!(d.style.angle, -30.0, "snaps to the line");
        drag_text(&mut d, 2, turn(-20.0), &g, &[-30.0]);
        assert!((d.style.angle + 20.0).abs() < 0.01, "free between: {}", d.style.angle);

        // Turned, its box turns with it.
        let tb = TextBox::of(&d, &g).unwrap();
        let mid = tb.to_screen(vec2(tb.size.x * 0.8, -tb.size.y / 2.0));
        assert_eq!(part(&d, &g, mid), Some(Part::Body));
        let level = tb.anchor + vec2(tb.size.x * 0.8, -tb.size.y / 2.0);
        assert_eq!(part(&d, &g, level), None, "not where it would be level");
    }

    /// Text of several lines is as tall as its lines; the bar at its side
    /// sets the width it wraps to, which stays in proportion when the text
    /// is sized. A callout's works about its middle (issue #160).
    #[test]
    fn text_wraps_to_the_width_its_side_is_dragged_to() {
        let b = bars();
        let g = geo(&b);
        let at = |i: i64, p: f64| Anchor { t: i * 3_600_000, p };
        let mut d = text_at(Tool::Text, vec![at(2, 5.0)], "One\nTwo");
        let one = text_size("One", &d.style);
        assert_eq!(text_size("One\nTwo", &d.style).y, one.y * 2.0);
        d.text = "Watching for a retest before adding".into();
        let tb = TextBox::of(&d, &g).unwrap();
        let side = tb.handles()[3];
        assert_eq!(part(&d, &g, side), Some(Part::Point(3)));
        assert_eq!(
            part(&d, &g, tb.handles()[1]),
            Some(Part::Point(1)),
            "clear of the size's handle"
        );
        drag_text(&mut d, 3, tb.to_screen(vec2(120.0 + WRAP_GAP, -4.0)), &g, &[]);
        assert!((text_width(&d) - 120.0).abs() < 0.5, "{}", text_width(&d));
        assert!(text_size(&d.text, &d.style).y > one.y * 1.5, "it wraps");
        let tb = TextBox::of(&d, &g).unwrap();
        drag_text(&mut d, 1, tb.anchor + vec2(240.0, 0.0), &g, &[]);
        assert_eq!(d.style.font, 28);
        assert!((text_width(&d) - 240.0).abs() < 0.5, "the same lines, twice the size");

        let mut c = text_at(Tool::Callout, vec![at(1, 5.0), at(3, 6.0)], "Watching for a retest");
        let q = handle_points(&c, &g);
        assert_eq!(q.len(), 3);
        assert!(is_text_handle(Tool::Callout, 2) && !is_text_handle(Tool::Callout, 1));
        let to = pos2(q[1].x + 60.0, q[1].y);
        drag_text(&mut c, 2, to, &g, &[]);
        assert_eq!(handle_points(&c, &g)[2], to, "its side follows the pointer");
        assert_eq!(c.pts[1], at(3, 6.0), "and its middle stays");

        // Old drawings load without a width, and keep none.
        let json = serde_json::to_string(&DrawStyle::default()).unwrap();
        assert!(!json.contains("wrap"));
        assert_eq!(serde_json::from_str::<DrawStyle>(&json).unwrap().wrap, None);
    }

    /// A trend line's text runs along it, above by default, and selects
    /// the line when clicked; old drawings load with the usual place.
    #[test]
    fn positions_size_to_the_risk() {
        let s = Sizing::default();
        // 1% of 10,000 is 100; a 50 stop takes 2.
        let (q, risk) = s.qty(1000.0, 950.0).unwrap();
        assert!((q - 2.0).abs() < 1e-9 && (risk - 100.0).abs() < 1e-9);
        let lots = Sizing {
            risk: 130.0,
            risk_pct: false,
            lot: 1.0,
            ..s
        };
        let (q, risk) = lots.qty(100.0, 90.0).unwrap();
        assert_eq!(q, 13.0);
        assert_eq!(risk, 130.0);
        let (q, _) = Sizing { lot: 5.0, ..lots }.qty(100.0, 90.0).unwrap();
        assert_eq!(q, 10.0, "rounds down to the lot");
        assert!(s.qty(100.0, 100.0).is_none(), "no stop distance");
        assert_eq!(Sizing { lot: 0.01, ..s }.qty_text(1.5), "1.50");
    }

    #[test]
    fn line_text_runs_along_the_line() {
        let b = bars();
        let g = geo(&b);
        let mut d = text_at(
            Tool::TrendLine,
            vec![
                Anchor { t: 3_600_000, p: 2.0 },
                Anchor {
                    t: 8 * 3_600_000,
                    p: 8.0,
                },
            ],
            "Support",
        );
        let size = text_size(&d.text, &d.style);
        let (a, z) = (g.pos(d.pts[0]), g.pos(d.pts[1]));
        let (centre, angle, on) = carried_text(&d, &g, size).unwrap();
        let slope = (z - a).y.atan2((z - a).x);
        assert!((angle - slope).abs() < 1e-4, "along the line");
        assert!(!on);
        let mid = a + (z - a) / 2.0;
        assert!(centre.y < mid.y, "above it");
        assert_eq!(part(&d, &g, centre), Some(Part::Body));

        d.style.text_at = Some(TextAt {
            along: Along::End,
            side: Side::On,
        });
        let (centre, _, on) = carried_text(&d, &g, size).unwrap();
        assert!(on, "on the line gets a backing");
        assert!(centre.distance(z) < centre.distance(a), "by the end");
        assert!(dist_to_segment(centre, a, z) < 0.5);

        // A vertical line reads upward.
        let v = text_at(
            Tool::VerticalLine,
            vec![Anchor {
                t: 3 * 3_600_000,
                p: 5.0,
            }],
            "FOMC",
        );
        let (_, angle, _) = carried_text(&v, &g, size).unwrap();
        assert!((angle + std::f32::consts::FRAC_PI_2).abs() < 1e-4);

        let old: DrawStyle = serde_json::from_str(r#"{"color":0,"width":1}"#).unwrap();
        assert_eq!(old.text_at(Tool::HorizontalLine), TextAt::usual(Tool::HorizontalLine));
        assert!(!old.bold && !old.italic && old.angle == 0.0);
        // The text follows the line's colour until it has its own.
        let mut st = DrawStyle::default();
        assert_eq!(st.text_color(), st.color);
        st.text_color = Some(Rgba::hex(0xFF0000));
        st.color = Rgba::hex(0x00FF00);
        assert_eq!(st.text_color(), Rgba::hex(0xFF0000));
    }

    fn drawing(tool: Tool, pts: Vec<Anchor>) -> Drawing {
        text_at(tool, pts, "")
    }

    fn h(k: i64) -> i64 {
        k * 3_600_000
    }

    /// Pitchforks drawn before styles and levels look as they did (the
    /// tines only, in the drawing's colour); Schiff styles move the
    /// median's start; levels sit between the median and the tines.
    #[test]
    fn pitchfork_styles_and_levels() {
        let b = bars();
        let g = geo(&b);
        let old = r#"{"id":1,"tool":"Pitchfork","pts":[{"t":0,"p":2.0},{"t":7200000,"p":8.0},{"t":14400000,"p":4.0}],
            "style":{"color":4278190335,"width":2}}"#;
        let mut d: Drawing = serde_json::from_str(old).unwrap();
        let shown = shown_levels(&d);
        assert_eq!(shown.iter().map(|l| l.value).collect::<Vec<_>>(), [1.0]);
        assert_eq!(shown[0].color, d.style.color, "follows the drawing's colour");
        let json = serde_json::to_string(&d.style).unwrap();
        assert!(!json.contains("fork") && !json.contains("background") && !json.contains("levels"));

        let pts: Vec<Pos2> = d.pts.iter().map(|a| g.pos(*a)).collect();
        let f = ForkGeo::of(&d, &pts).unwrap();
        assert_eq!(f.start, pts[0]);
        assert_eq!(f.mid, pos2((pts[1].x + pts[2].x) / 2.0, (pts[1].y + pts[2].y) / 2.0));
        // Level 1 is the tines; 0.5 halfway to them.
        assert_eq!(f.level(1.0), [pts[1], pts[2]]);
        let [h0, _] = f.level(0.5);
        assert!((h0 - (f.mid + (pts[1] - f.mid) * 0.5)).length() < 1e-3);
        d.style.fork = Fork::Schiff;
        let f = ForkGeo::of(&d, &pts).unwrap();
        assert_eq!(f.start, pos2(pts[0].x, (pts[0].y + pts[1].y) / 2.0));
        d.style.fork = Fork::ModifiedSchiff;
        let f = ForkGeo::of(&d, &pts).unwrap();
        assert_eq!(f.start, pos2((pts[0].x + pts[1].x) / 2.0, (pts[0].y + pts[1].y) / 2.0));
        // The lines are hit, past the three points.
        let (q, far) = f.segments(&d, g.rect)[1];
        assert_eq!(part(&d, &g, q + (far - q) * 0.8), Some(Part::Body));

        let mut levels = d.style.standard_levels(Tool::Pitchfork);
        levels.iter_mut().find(|l| l.value == 0.5).unwrap().on = true;
        d.style.levels = Some(levels);
        d.style.background = true;
        let back: Drawing = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back, d);
        assert_eq!(shown_levels(&back).len(), 2);

        // A new one is TradingView's: shaded, green halfway lines, blue tines.
        let new = DrawStyle::for_tool(Tool::Pitchfork);
        let on: Vec<_> = new.fib_levels(Tool::Pitchfork).into_iter().filter(|l| l.on).collect();
        assert_eq!(on.iter().map(|l| l.value).collect::<Vec<_>>(), [0.5, 1.0]);
        assert_eq!(on[1].color, Rgba::hex(0x2962FF));
        assert!(new.background);
    }

    /// A regression over a straight line fits it exactly (no deviation, R
    /// of 1), whichever way round its points were placed.
    #[test]
    fn regression_fits_the_closes() {
        let b: Vec<Bar> = (0..10)
            .map(|i| Bar {
                time: h(i),
                open: 1.0,
                high: 9.0,
                low: 0.0,
                close: 1.0 + i as f64 * 0.5,
                quote_volume: None,
                volume: 1.0,
            })
            .collect();
        let g = geo(&b);
        let d = drawing(
            Tool::RegressionTrend,
            vec![Anchor { t: h(8), p: 0.0 }, Anchor { t: h(2), p: 0.0 }],
        );
        let f = regression(&d, &g).unwrap();
        assert_eq!((f.i0, f.i1), (2, 8));
        assert!((f.at0 - 2.0).abs() < 1e-9 && (f.at1 - 5.0).abs() < 1e-9);
        assert!(f.sd < 1e-9 && (f.r - 1.0).abs() < 1e-9);
        let hp = handle_points(&d, &g);
        assert_eq!(hp[0], pos2(g.tm.x.x(8.0), g.y.y(5.0)), "handles in the points' order");
        assert_eq!(d.style.deviation(), 2.0);
    }

    /// The head and shoulders' target: the head's height over the neckline,
    /// from the neckline at the last point the other way.
    #[test]
    fn head_and_shoulders_target() {
        let b = bars();
        let g = geo(&b);
        let ps = [3.0, 6.0, 4.0, 9.0, 5.0, 6.5, 3.0];
        let d = drawing(
            Tool::HeadShoulders,
            ps.iter()
                .enumerate()
                .map(|(i, &p)| Anchor { t: h(i as i64), p })
                .collect(),
        );
        let (at, target) = neckline(&d, &g).unwrap();
        // Neckline: 4 at bar 2 and 5 at bar 4, so 4.5 under the head (bar 3)
        // and 6 at the end (bar 6). The head stands 4.5 over it.
        assert!((at(3.0) - 4.5).abs() < 1e-9);
        assert!((target - (6.0 - 4.5)).abs() < 1e-9);
    }

    /// Time zones fall at Fibonacci multiples of the bars between the points.
    #[test]
    fn fib_time_zones_step_in_bars() {
        let b = bars();
        let g = geo(&b);
        let d = drawing(
            Tool::FibTimeZone,
            vec![Anchor { t: h(1), p: 5.0 }, Anchor { t: h(2), p: 5.0 }],
        );
        let xs: Vec<f32> = time_zones(&d, &g).iter().map(|z| z.1).collect();
        let want: Vec<f32> = [1.0, 2.0, 3.0, 4.0, 6.0, 9.0, 14.0, 22.0, 35.0, 56.0, 90.0]
            .iter()
            .map(|&i| g.tm.x.x(i))
            .collect();
        assert_eq!(xs, want);
        assert_eq!(part(&d, &g, pos2(g.tm.x.x(4.0) + 2.0, 50.0)), Some(Part::Body));
    }

    /// A flat top/bottom's third handle moves the flat line's price only.
    #[test]
    fn flat_line_moves_in_price() {
        let b = bars();
        let g = geo(&b);
        let mut d = drawing(
            Tool::FlatTopBottom,
            vec![
                Anchor { t: h(1), p: 2.0 },
                Anchor { t: h(5), p: 6.0 },
                Anchor { t: h(3), p: 8.0 },
            ],
        );
        let hp = handle_points(&d, &g);
        assert_eq!(hp[2], pos2((hp[0].x + hp[1].x) / 2.0, g.y.y(8.0)));
        drag(
            &mut d,
            Part::Point(2),
            Anchor { t: h(3), p: 8.0 },
            Anchor { t: h(7), p: 9.0 },
            &g.tm,
        );
        assert_eq!(d.pts[2], Anchor { t: h(1), p: 9.0 });
        assert_eq!(
            part(&d, &g, g.pos(Anchor { t: h(3), p: 6.0 })),
            Some(Part::Body),
            "between the lines"
        );
    }

    /// A typed time moves to the open of the bar it's in, also past
    /// either end; with no bars it stays as typed.
    #[test]
    fn typed_times_move_to_their_bar() {
        let b = bars();
        let h = 3_600_000;
        assert_eq!(bar_open(&b, h, 3 * h), 3 * h);
        assert_eq!(bar_open(&b, h, 3 * h + 1), 3 * h);
        assert_eq!(bar_open(&b, h, 4 * h - 1), 3 * h);
        assert_eq!(bar_open(&b, h, 12 * h + 5), 12 * h, "past the last");
        assert_eq!(bar_open(&b, h, -1), -h, "before the first");
        assert_eq!(bar_open(&b, h, -2 * h), -2 * h);
        assert_eq!(bar_open(&[], h, 7), 7);
    }

    /// What the Coordinates panel offers per tool.
    #[test]
    fn coordinates_per_tool() {
        use Coord::*;
        assert_eq!(Tool::HorizontalLine.coords(1), [Price]);
        assert_eq!(Tool::HorizontalRay.coords(1), [Both]);
        assert_eq!(Tool::TrendLine.coords(2), [Both, Both]);
        assert_eq!(Tool::VerticalLine.coords(1), [Time]);
        assert_eq!(Tool::RegressionTrend.coords(2), [Time, Time]);
        assert_eq!(Tool::ParallelChannel.coords(3), [Both, Both, Price]);
        assert_eq!(Tool::HeadShoulders.coords(7).len(), 7);
        for none in [Tool::LongPosition, Tool::Path, Tool::Brush, Tool::Highlighter] {
            assert!(none.coords(5).is_empty(), "{none:?}");
        }
    }
}
