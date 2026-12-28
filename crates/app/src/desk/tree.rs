//! What a desk holds and where each piece of it sits: splits inside splits,
//! with a stack of pieces (or a thin bar) at each end. Plain geometry, no
//! drawing: `desk/build.rs` drags pieces round it, `desk/mod.rs` shows it.

use crate::i18n::nt;
use crate::icons::ph;
use crate::shell::{GAP, RAIL_W, RANGE_H, STRIP_H, TOOLBAR_W, TOP_H, Tab, Widget};
use egui::{Pos2, Rect, pos2, vec2};
use serde::{Deserialize, Serialize};

/// The height of a stack's tabs, when it holds more than one piece, and of
/// the chart toolbar beside them: their lower edges are one line.
pub const STACK_H: f32 = TOP_H + 1.0;
/// Between the title row and the panels: it has room of its own.
pub(crate) const TOP_GAP: f32 = 2.0;
/// A stack's tabs: squares with an icon, this far apart and from its edge.
pub const TAB: f32 = 28.0;
pub const TAB_GAP: f32 = 2.0;
pub const TAB_PAD: f32 = 5.0;
/// A folded panel standing upright: a rail with its icon. (Lying flat it's
/// as tall as a stack's tabs.)
pub const RAIL: f32 = 40.0;
/// What a rail has besides its icons, along it: one panel's has the button
/// that opens it too.
const RAIL_ENDS: f32 = 10.0;
const RAIL_BUTTON: f32 = 42.0;
/// How near the desk's own edge a drop goes along the whole of it.
const RIM: f32 = 30.0;
/// How far into a panel its middle starts, as a share of its size: a piece
/// let go there joins it as a tab.
const MIDDLE: f32 = 0.27;
/// The least a panel gets, in a small window or when its edge is dragged
/// (a watchlist narrower than this has no room for its tickers).
const MIN_W: f32 = 236.0;
const MIN_H: f32 = 120.0;

/// One thing that can be put on a desk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Piece {
    Charts,
    Overview,
    Widget(Widget),
    Tab(Tab),
    /// The ticker, intervals, indicators and the rest of the top bar.
    ChartBar,
    DrawBar,
    /// The date ranges, the clock and the scale's switches.
    RangeBar,
}

impl Piece {
    /// Every piece, in the order the tray shows them.
    pub const ALL: [Piece; 20] = [
        Piece::Charts,
        Piece::ChartBar,
        Piece::DrawBar,
        Piece::RangeBar,
        Piece::Widget(Widget::Watchlist),
        Piece::Widget(Widget::Claude),
        Piece::Tab(Tab::Editor),
        Piece::Tab(Tab::Report),
        Piece::Tab(Tab::Lab),
        Piece::Tab(Tab::Paper),
        Piece::Widget(Widget::Dom),
        Piece::Widget(Widget::Alerts),
        Piece::Tab(Tab::Screener),
        Piece::Widget(Widget::Hotlists),
        Piece::Overview,
        Piece::Tab(Tab::Indices),
        Piece::Tab(Tab::Seasonality),
        Piece::Widget(Widget::News),
        Piece::Widget(Widget::Calendar),
        Piece::Widget(Widget::ObjectTree),
    ];

    pub fn title(self) -> &'static str {
        match self {
            Piece::Charts => nt!("Charts"),
            Piece::Overview => nt!("Overview"),
            // Its own title is too long for a tab.
            Piece::Widget(Widget::ObjectTree) => nt!("Object tree"),
            Piece::Widget(w) => w.title(),
            Piece::Tab(t) => t.title(),
            Piece::ChartBar => nt!("Chart toolbar"),
            Piece::DrawBar => nt!("Drawing tools"),
            Piece::RangeBar => nt!("Date ranges"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Piece::Charts => ph::CHART_LINE,
            Piece::Overview => ph::PRESENTATION_CHART,
            Piece::Widget(w) => w.icon(),
            Piece::Tab(Tab::Screener) => ph::FUNNEL,
            Piece::Tab(Tab::Seasonality) => ph::SUN_HORIZON,
            Piece::Tab(Tab::Indices) => ph::CHART_PIE_SLICE,
            Piece::Tab(Tab::Editor) => ph::CODE,
            Piece::Tab(Tab::Report) => ph::CHART_BAR,
            Piece::Tab(Tab::Lab) => ph::FLASK,
            Piece::Tab(Tab::Paper) => ph::WALLET,
            Piece::ChartBar => ph::SLIDERS_HORIZONTAL,
            Piece::DrawBar => ph::PENCIL_SIMPLE,
            Piece::RangeBar => ph::CLOCK,
        }
    }

    /// A thin strip along an edge, not a panel.
    pub fn is_bar(self) -> bool {
        matches!(self, Piece::ChartBar | Piece::DrawBar | Piece::RangeBar)
    }

    /// The chart toolbar and the date ranges are part of the charts' panel:
    /// they're on a desk only with it (`gathered` sees to that, wherever a
    /// desk is changed or read).
    pub fn of_charts(self) -> bool {
        matches!(self, Piece::ChartBar | Piece::RangeBar)
    }

    /// Whether a bar can stand upright (the others only lie flat).
    fn stands(self) -> bool {
        self == Piece::DrawBar
    }

    pub fn thickness(self, upright: bool, fit: &Fit) -> f32 {
        // (Hidden, they take no room: `gaps` has what's left between the
        // rest.)
        let tools = |full: f32| full * fit.tools;
        match self {
            Piece::DrawBar if upright => tools(TOOLBAR_W),
            Piece::DrawBar => tools(44.0),
            Piece::RangeBar => RANGE_H,
            _ => STACK_H,
        }
    }

    /// How much room it wants beside the others, across and down: a chart
    /// next to a watchlist takes most of the width.
    fn appetite(self) -> [f32; 2] {
        match self {
            Piece::Charts => [3.4, 1.7],
            Piece::Overview => [2.6, 1.7],
            Piece::Tab(Tab::Editor) => [2.4, 1.1],
            Piece::Tab(_) => [2.2, 1.0],
            Piece::Widget(Widget::Claude) => [2.2, 1.1],
            _ => [1.25, 1.0],
        }
    }
}

/// What a desk is laid out by, besides what's on it and the room there is.
#[derive(Clone, Copy, Debug)]
pub struct Fit {
    /// How far out the drawing tools are, 0 to 1.
    pub tools: f32,
    /// The main desk's two docks keep a size in points, whatever the window's
    /// (the charts take the rest).
    pub docks: Option<Docks>,
}

impl Default for Fit {
    fn default() -> Fit {
        Fit {
            tools: 1.0,
            docks: None,
        }
    }
}

/// How wide and how tall each dock is, with its icons.
#[derive(Clone, Copy, Debug)]
pub struct Docks {
    pub widgets: [f32; 2],
    pub tabs: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    const ALL: [Side; 4] = [Side::Left, Side::Right, Side::Top, Side::Bottom];

    pub fn across(self) -> bool {
        matches!(self, Side::Left | Side::Right)
    }

    fn first(self) -> bool {
        matches!(self, Side::Left | Side::Top)
    }

    /// How far `p` is from this side of `r`.
    fn depth(self, r: Rect, p: Pos2) -> f32 {
        match self {
            Side::Left => p.x - r.left(),
            Side::Right => r.right() - p.x,
            Side::Top => p.y - r.top(),
            Side::Bottom => r.bottom() - p.y,
        }
    }
}

/// A node's place: which part to take at each split, from the outside in.
pub type Path = Vec<usize>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Node {
    /// Room nothing was put in yet (only while a desk is being made).
    Empty,
    Bar(Piece),
    Stack {
        pieces: Vec<Piece>,
        #[serde(default)]
        on: usize,
        /// Folded to a rail (or a strip) with its icons.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        away: bool,
    },
    /// Parts side by side (`across`) or one above the other, each with its
    /// share of the room (a bar's is fixed, and its share ignored).
    Split {
        across: bool,
        parts: Vec<(f32, Node)>,
    },
}

/// Where a held piece would go.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// The empty room at this node (all of a blank desk's).
    Fill(Path),
    Beside(Path, Side),
    /// Another tab of the stack there, at this place among them (`LAST`:
    /// after them all).
    Into(Path, usize),
}

pub const LAST: usize = usize::MAX;

/// A node as laid out.
#[derive(Clone, Debug)]
pub struct Tile {
    pub path: Path,
    pub rect: Rect,
    pub what: Shown,
    /// What the chart toolbar and the date ranges take of it, above and
    /// below the chart (`Shown::Inside` has where they are).
    pub bars: [f32; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Empty,
    /// A bar, and whether it stands upright.
    Bar(Piece, bool),
    /// The toolbar or the date ranges in the charts' own tile.
    Inside(Piece),
    Stack(Vec<Piece>, usize),
    /// The same folded, and whether it stands upright.
    Folded(Vec<Piece>, usize, bool),
}

impl Shown {
    /// The panels in it; none for a bar.
    pub fn stack(&self) -> &[Piece] {
        match self {
            Shown::Stack(v, _) | Shown::Folded(v, ..) => v,
            _ => &[],
        }
    }
}

/// The gap between two parts of a split, which a drag moves.
#[derive(Clone, Debug)]
pub struct Seam {
    pub path: Path,
    /// The part before it.
    pub at: usize,
    pub across: bool,
    pub rect: Rect,
    /// The room its two sides share, along the split.
    pub span: (f32, f32),
    /// From its middle to where each side ends and starts.
    pub pads: [f32; 2],
    /// What the bars in each side's tile keep, whatever its size.
    pub bars: [f32; 2],
}

impl Seam {
    /// Where a drag to `to` puts it: halves, thirds and quarters of the room
    /// pull it in, unless `free`. True when it landed on one.
    pub fn caught(&self, to: f32, free: bool) -> (f32, bool) {
        let (from, end) = self.span;
        let len = end - from;
        let least = (if self.across { MIN_W } else { MIN_H }).min(len * 0.45);
        let at = (to - from).clamp(least, (len - least).max(least)) / len.max(1.0);
        let stops = [1.0 / 4.0, 1.0 / 3.0, 0.5, 2.0 / 3.0, 3.0 / 4.0];
        let near = stops.into_iter().find(|s| !free && ((at - s) * len).abs() < 9.0);
        (from + near.unwrap_or(at) * len, near.is_some())
    }
}

impl Node {
    pub fn one(p: Piece) -> Node {
        if p.is_bar() {
            Node::Bar(p)
        } else {
            Node::stack(vec![p], 0)
        }
    }

    /// The same pieces in the same places, whichever are in front and
    /// however the room is shared.
    pub fn same_places(&self, other: &Node) -> bool {
        match (self, other) {
            (Node::Stack { pieces: a, .. }, Node::Stack { pieces: b, .. }) => a == b,
            (Node::Split { across: a, parts: x }, Node::Split { across: b, parts: y }) => {
                a == b && x.len() == y.len() && x.iter().zip(y).all(|((_, m), (_, n))| m.same_places(n))
            }
            (a, b) => a == b,
        }
    }

    fn stack(pieces: Vec<Piece>, on: usize) -> Node {
        Node::Stack {
            pieces,
            on,
            away: false,
        }
    }

    pub fn split(across: bool, parts: Vec<(f32, Node)>) -> Node {
        Node::Split { across, parts }
    }

    /// The arrangement Opentern has always had, as a desk: what a copy of
    /// the main desk starts from.
    pub fn classic() -> Node {
        let tabs = Tab::ALL.into_iter().map(Piece::Tab).collect();
        let middle = Node::split(
            false,
            vec![
                (0.66, Node::one(Piece::Charts)),
                (0.0, Node::Bar(Piece::RangeBar)),
                (0.34, Node::stack(tabs, 3)),
            ],
        );
        Node::split(
            false,
            vec![
                (0.0, Node::Bar(Piece::ChartBar)),
                (
                    1.0,
                    Node::split(
                        true,
                        vec![
                            (0.0, Node::Bar(Piece::DrawBar)),
                            (0.78, middle),
                            (0.22, Node::one(Piece::Widget(Widget::Watchlist))),
                        ],
                    ),
                ),
            ],
        )
    }

    /// The main desk as it is until its docks are moved: all the widgets in
    /// one at the right, all the tabs in one below.
    pub fn main() -> Node {
        let tabs = Tab::ALL.into_iter().map(Piece::Tab).collect();
        let widgets = Widget::ALL.into_iter().map(Piece::Widget).collect();
        let card = Node::split(
            false,
            vec![
                (0.0, Node::Bar(Piece::ChartBar)),
                (1.0, Node::one(Piece::Charts)),
                (0.0, Node::Bar(Piece::RangeBar)),
            ],
        );
        let charts = Node::split(true, vec![(0.0, Node::Bar(Piece::DrawBar)), (1.0, card)]);
        let left = Node::split(false, vec![(0.66, charts), (0.34, Node::stack(tabs, 0))]);
        Node::split(true, vec![(0.78, left), (0.22, Node::stack(widgets, 0))])
    }

    /// A saved arrangement of the main desk, if it still has all of it: both
    /// docks whole, the charts and their bars (which had rows of their own
    /// before 28 Dec 2026).
    pub fn main_sound(self) -> Option<Node> {
        let n = self.sound()?;
        let (mut have, mut want) = (n.pieces(), Node::main().pieces());
        let whole = |all: Vec<Piece>| n.stack_of(all[0]).len() == all.len();
        let docks = whole(Tab::ALL.map(Piece::Tab).to_vec()) && whole(Widget::ALL.map(Piece::Widget).to_vec());
        let order = |p: &Piece| format!("{p:?}");
        have.sort_by_key(order);
        want.sort_by_key(order);
        (docks && have == want).then(|| n.gathered())
    }

    pub fn pieces(&self) -> Vec<Piece> {
        let mut out = Vec::new();
        self.walk(&mut |n| match n {
            Node::Bar(p) => out.push(*p),
            Node::Stack { pieces, .. } => out.extend(pieces),
            _ => {}
        });
        out
    }

    fn walk(&self, f: &mut impl FnMut(&Node)) {
        f(self);
        if let Node::Split { parts, .. } = self {
            parts.iter().for_each(|(_, n)| n.walk(f));
        }
    }

    pub fn has(&self, p: Piece) -> bool {
        self.pieces().contains(&p)
    }

    /// A saved tree as one the app could have made: each piece once, bars as
    /// bars, every share a real one. None with nothing to show.
    pub fn sound(self) -> Option<Node> {
        fn go(n: Node, seen: &mut Vec<Piece>) -> Node {
            let mut new = |p: &Piece| !seen.contains(p) && (seen.push(*p), true).1;
            match n {
                Node::Bar(p) if p.is_bar() && new(&p) => Node::Bar(p),
                Node::Stack { mut pieces, on, away } => {
                    pieces.retain(|p| !p.is_bar() && new(p));
                    match pieces.len() {
                        0 => Node::Empty,
                        n => Node::Stack {
                            pieces,
                            on: on.min(n - 1),
                            away,
                        },
                    }
                }
                Node::Split { across, parts } => {
                    let share = |w: f32| if w.is_finite() { w.clamp(0.02, 1.0) } else { 0.5 };
                    let parts = parts.into_iter().map(|(w, n)| (share(w), go(n, seen)));
                    Node::Split {
                        across,
                        parts: parts.collect(),
                    }
                }
                _ => Node::Empty,
            }
        }
        let n = go(self, &mut Vec::new()).tidy(false)?;
        // Something has to be open.
        Some(if n.slim() { n.unfolded() } else { n })
    }

    /// Something other than bars is on it.
    pub fn has_panel(&self) -> bool {
        self.pieces().iter().any(|p| !p.is_bar())
    }

    /// `p` is on the desk, in front of its stack and not folded away.
    pub fn in_front(&self, p: Piece) -> bool {
        let mut yes = false;
        self.walk(&mut |n| match n {
            Node::Bar(x) => yes |= *x == p,
            Node::Stack { pieces, on, away } => yes |= !away && pieces.get(*on) == Some(&p),
            _ => {}
        });
        yes
    }

    /// The front piece of every stack, and whether it's folded.
    pub fn fronts(&self) -> Vec<(Piece, bool)> {
        let mut out = Vec::new();
        self.walk(&mut |n| {
            if let Node::Stack { pieces, on, away } = n
                && let Some(p) = pieces.get(*on)
            {
                out.push((*p, *away));
            }
        });
        out
    }

    /// Puts the stacks as `fronts` said (what has moved since stays).
    pub fn show_fronts(&mut self, all: &[(Piece, bool)]) {
        for (p, away) in all {
            if self.bring(*p) {
                self.fold(*p, *away);
            }
        }
        if self.slim() {
            *self = std::mem::replace(self, Node::Empty).unfolded();
        }
    }

    /// Folds the stack with `p`, or opens it.
    pub fn fold(&mut self, p: Piece, to: bool) {
        match self {
            Node::Stack { pieces, away, .. } if pieces.contains(&p) => *away = to,
            Node::Split { parts, .. } => parts.iter_mut().for_each(|(_, n)| n.fold(p, to)),
            _ => {}
        }
    }

    pub fn is_folded(&self, p: Piece) -> bool {
        let mut yes = false;
        self.walk(&mut |n| yes |= matches!(n, Node::Stack { pieces, away: true, .. } if pieces.contains(&p)));
        yes
    }

    /// The front piece of the stack with `p`.
    pub fn stack_front(&self, p: Piece) -> Option<Piece> {
        match self.at(&self.path_of(p)?)? {
            Node::Stack { pieces, on, .. } => pieces.get(*on).copied(),
            _ => None,
        }
    }

    /// With every stack open.
    pub fn unfolded(mut self) -> Node {
        for (p, _) in self.fronts() {
            self.fold(p, false);
        }
        self
    }

    /// The desk's main thing, which the others are beside: the charts, else
    /// what has the most room when everything is open.
    /// (Of the open ones: something always is.)
    pub fn main_piece(&self) -> Option<Piece> {
        if self.has(Piece::Charts) && !self.is_folded(Piece::Charts) {
            return Some(Piece::Charts);
        }
        let (tiles, _) = self
            .clone()
            .unfolded()
            .lay(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 900.0)));
        let mut best: Option<(f32, Piece)> = None;
        for t in &tiles {
            if let Some(p) = t.what.stack().first()
                && !self.is_folded(*p)
                && best.is_none_or(|(a, _)| t.rect.area() > a + 1.0)
            {
                best = Some((t.rect.area(), *p));
            }
        }
        best.map(|(_, p)| p)
    }

    /// Which side of the main thing the stack with `p` is on; none for the
    /// main one itself.
    pub fn side_of(&self, p: Piece) -> Option<Side> {
        let (main, path) = (self.path_of(self.main_piece()?)?, self.path_of(p)?);
        let k = main.iter().zip(&path).position(|(a, b)| a != b)?;
        let Node::Split { across, .. } = self.at(&main[..k])? else {
            return None;
        };
        Some(match (across, path[k] < main[k]) {
            (true, true) => Side::Left,
            (true, false) => Side::Right,
            (false, true) => Side::Top,
            (false, false) => Side::Bottom,
        })
    }

    /// Brings `p` to the front of its stack; false when it isn't here.
    pub fn bring(&mut self, p: Piece) -> bool {
        match self {
            Node::Stack { pieces, on, .. } => match pieces.iter().position(|x| *x == p) {
                Some(k) => {
                    *on = k;
                    true
                }
                None => false,
            },
            Node::Split { parts, .. } => parts.iter_mut().any(|(_, n)| n.bring(p)),
            Node::Bar(x) => *x == p,
            Node::Empty => false,
        }
    }

    pub fn at(&self, path: &[usize]) -> Option<&Node> {
        match (path, self) {
            ([], n) => Some(n),
            ([k, rest @ ..], Node::Split { parts, .. }) => parts.get(*k)?.1.at(rest),
            _ => None,
        }
    }

    fn at_mut(&mut self, path: &[usize]) -> Option<&mut Node> {
        match path {
            [] => Some(self),
            [k, rest @ ..] => match self {
                Node::Split { parts, .. } => parts.get_mut(*k)?.1.at_mut(rest),
                _ => None,
            },
        }
    }

    /// Gives the stack with `p` this share of the whole desk, across or
    /// down; the parts beside it keep their proportions. False when it has
    /// nothing beside it that way.
    pub fn give(&mut self, p: Piece, across: bool, share: f32) -> bool {
        let Some(path) = self.path_of(p) else { return false };
        let area = Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0));
        let (tiles, _) = self.lay(area);
        let long = |path: &[usize]| {
            let mut all = Rect::NOTHING;
            for t in tiles.iter().filter(|t| t.path.starts_with(path)) {
                all = all.union(t.rect);
            }
            if across { all.width() } else { all.height() }
        };
        let whole = if across { area.width() } else { area.height() };
        for d in (0..path.len()).rev() {
            let (at, k) = (&path[..d], path[d]);
            let len = long(at);
            let Some(Node::Split { across: way, parts }) = self.at_mut(at) else {
                continue;
            };
            if *way != across || parts[k].1.slim() || len <= 0.0 {
                continue;
            }
            let others = parts.iter().enumerate().filter(|(i, (_, n))| *i != k && !n.slim());
            let others: f32 = others.map(|(_, (w, _))| *w).sum();
            if others <= 0.0 {
                continue;
            }
            let mine = (share * whole / len).clamp(0.08, 0.92);
            parts[k].0 = others * mine / (1.0 - mine);
            return true;
        }
        false
    }

    /// Without what changes by using it: which tab is in front, and what's
    /// folded.
    pub fn plain(&self) -> Node {
        match self {
            Node::Stack { pieces, .. } => Node::stack(pieces.clone(), 0),
            Node::Split { across, parts } => Node::split(*across, parts.iter().map(|(w, n)| (*w, n.plain())).collect()),
            n => n.clone(),
        }
    }

    /// Whether `p` can go on it: the charts' own bars only with charts
    /// (behind a tab or folded, they're on it too).
    pub fn takes(&self, p: Piece) -> bool {
        !p.of_charts() || self.has(Piece::Charts)
    }

    /// A desk with the toolbar and the date ranges where they
    /// go: in the charts' tile, above and below the chart. Without charts
    /// they go.
    pub fn gathered(self) -> Node {
        let own = [Piece::ChartBar, Piece::RangeBar];
        let [over, under] = own.map(|b| self.has(b).then_some((0.0, Node::Bar(b))));
        if over.is_none() && under.is_none() {
            return self;
        }
        if !self.has(Piece::Charts) {
            return self.without_all(&own).unwrap_or(Node::Empty);
        }
        let Some(mut n) = self.without_all(&own) else {
            return self;
        };
        if let Some(charts) = n.path_of(Piece::Charts).and_then(|x| n.at_mut(&x)) {
            let stack = std::mem::replace(charts, Node::Empty);
            let parts = [over, Some((1.0, stack)), under];
            *charts = Node::split(false, parts.into_iter().flatten().collect());
        }
        n.tidy(true).unwrap_or(self)
    }

    /// Nothing but bars in it (and no room kept for something else).
    fn bars_only(&self) -> bool {
        match self {
            Node::Bar(_) => true,
            Node::Empty | Node::Stack { .. } => false,
            Node::Split { parts, .. } => parts.iter().all(|(_, n)| n.bars_only()),
        }
    }

    /// Bars and folded stacks only: its size is its own.
    pub fn slim(&self) -> bool {
        match self {
            Node::Bar(_) => true,
            Node::Empty => false,
            Node::Stack { away, .. } => *away,
            Node::Split { parts, .. } => parts.iter().all(|(_, n)| n.slim()),
        }
    }

    /// Where the stack (or bar) with `p` is.
    pub fn path_of(&self, p: Piece) -> Option<Path> {
        match self {
            Node::Empty => None,
            Node::Bar(x) => (*x == p).then(Vec::new),
            Node::Stack { pieces, .. } => pieces.contains(&p).then(Vec::new),
            Node::Split { parts, .. } => parts.iter().enumerate().find_map(|(k, (_, n))| {
                let mut path = n.path_of(p)?;
                path.insert(0, k);
                Some(path)
            }),
        }
    }

    /// The pieces in one stack with `p`, itself too.
    pub fn stack_of(&self, p: Piece) -> Vec<Piece> {
        match self.path_of(p).and_then(|x| self.at(&x)) {
            Some(Node::Stack { pieces, .. }) => pieces.clone(),
            _ => vec![p],
        }
    }

    /// What comes along when these pieces of one stack are picked up: all
    /// of a stack with the charts in it takes the bars around it too.
    pub fn carry(&self, pieces: &[Piece]) -> Node {
        let first = pieces[0];
        let Some(mut path) = self.path_of(first) else {
            return Node::one(first);
        };
        let Some(Node::Stack { pieces: all, on, away }) = self.at(&path) else {
            return Node::one(first);
        };
        let front = all[(*on).min(all.len() - 1)];
        let mine: Vec<Piece> = all.iter().copied().filter(|p| pieces.contains(p)).collect();
        let whole = mine.len() == all.len() && mine.contains(&Piece::Charts);
        let on = mine.iter().position(|p| *p == front).unwrap_or(0);
        let away = *away && mine.len() == all.len();
        let mut node = Node::Stack { pieces: mine, on, away };
        while whole && let Some(k) = path.pop() {
            let Some(Node::Split { across, parts }) = self.at(&path) else {
                break;
            };
            let bar = |i: &usize| parts[*i].1.bars_only();
            let from = (0..k).rev().take_while(bar).last().unwrap_or(k);
            let to = (k + 1..parts.len()).take_while(bar).last().unwrap_or(k);
            if from < to {
                let each = (from..=to).map(|i| match i == k {
                    true => (1.0, node.clone()),
                    false => (0.0, parts[i].1.clone()),
                });
                node = Node::split(*across, each.collect());
            }
            if from > 0 || to + 1 < parts.len() {
                break;
            }
        }
        node
    }

    /// The charts at `path` with the bars round them, as parts `from` to
    /// `to` of the split at the path it gives (`k`: the one the charts are
    /// in). None when they're the whole desk.
    fn unit(&self, mut path: Path) -> Option<(Path, usize, usize, usize)> {
        while let Some(k) = path.pop() {
            let Some(Node::Split { parts, .. }) = self.at(&path) else {
                return None;
            };
            let bar = |i: &usize| parts[*i].1.bars_only();
            let from = (0..k).rev().take_while(bar).last().unwrap_or(k);
            let to = (k + 1..parts.len()).take_while(bar).last().unwrap_or(k);
            if from > 0 || to + 1 < parts.len() {
                return Some((path, from, k, to));
            }
        }
        None
    }

    /// `p` as it comes from the tray: the charts with their toolbar and date
    /// ranges, but for what the desk (`on`) has already.
    pub fn fresh(p: Piece, on: Option<&Node>) -> Node {
        let new = |b: Piece| p == Piece::Charts && on.is_none_or(|n| !n.has(b));
        let mut parts = vec![(1.0, Node::one(p))];
        if new(Piece::ChartBar) {
            parts.insert(0, (0.0, Node::Bar(Piece::ChartBar)));
        }
        if new(Piece::RangeBar) {
            parts.push((0.0, Node::Bar(Piece::RangeBar)));
        }
        match parts.len() {
            1 => Node::one(p),
            _ => Node::split(false, parts),
        }
    }

    /// `on` with `p` too, in its usual place (a click in the tray).
    pub fn with_usual(on: Option<Node>, p: Piece) -> Option<Node> {
        let place = usual_place(on.as_ref(), p);
        let load = Node::fresh(p, on.as_ref());
        let mut n = on.unwrap_or(Node::Empty);
        n.place(load, &place);
        n.tidy(true)
    }

    /// The stack in something picked up (the rest of it is bars).
    fn core(&mut self) -> Option<&mut Node> {
        match self {
            Node::Stack { .. } => Some(self),
            Node::Split { parts, .. } => parts.iter_mut().find_map(|(_, n)| n.core()),
            _ => None,
        }
    }

    fn appetite(&self) -> [f32; 2] {
        match self {
            Node::Empty => [1.0, 1.0],
            Node::Bar(_) => [0.0, 0.0],
            Node::Stack { pieces, .. } => pieces
                .iter()
                .map(|p| p.appetite())
                .fold([0.0, 0.0], |a, b| [a[0].max(b[0]), a[1].max(b[1])]),
            Node::Split { across, parts } => {
                parts
                    .iter()
                    .map(|(_, n)| n.appetite())
                    .fold([0.0_f32, 0.0_f32], |a, b| match across {
                        true => [a[0] + b[0], a[1].max(b[1])],
                        false => [a[0].max(b[0]), a[1] + b[1]],
                    })
            }
        }
    }

    /// Only bars along this whole side, so it sits flush with the window. So
    /// do the main desk's icons at the left or right.
    fn bar_along(&self, side: Side, fit: &Fit) -> bool {
        match self {
            Node::Empty => false,
            Node::Stack { pieces, .. } => fit.docks.is_some() && side.across() && !pieces.contains(&Piece::Charts),
            Node::Bar(_) => true,
            Node::Split { across, parts } if *across == side.across() => {
                let end = if side.first() { 0 } else { parts.len() - 1 };
                let inside = chart_tile(*across, parts).is_some_and(|(a, b)| (a..=b).contains(&end));
                !inside && parts[end].1.bar_along(side, fit)
            }
            Node::Split { parts, .. } => parts.iter().all(|(_, n)| n.bar_along(side, fit)),
        }
    }

    /// The least room it needs across, or down.
    fn least(&self, across: bool, fit: &Fit) -> f32 {
        match self {
            Node::Bar(p) => p.thickness(across, fit),
            Node::Stack { away: true, .. } => match (across, fit.docks.is_some()) {
                (true, true) => RAIL_W,
                (true, false) => RAIL,
                (false, true) => STRIP_H,
                (false, false) => STACK_H,
            },
            Node::Stack { pieces, .. } if fit.docks.is_some() && !across && pieces.contains(&Piece::Charts) => {
                crate::shell::CHART_MIN
            }
            Node::Empty | Node::Stack { .. } => match across {
                true => MIN_W,
                false => MIN_H,
            },
            Node::Split { across: way, parts } => {
                let each = parts.iter().map(|(_, n)| n.least(across, fit));
                if *way == across {
                    let tile = chart_tile(*way, parts);
                    each.sum::<f32>() + gaps(parts, tile, fit, [0.0; 2]).iter().sum::<f32>()
                } else {
                    each.fold(0.0, f32::max)
                }
            }
        }
    }

    /// A dock's own size, across or down: the largest of those in here side
    /// by side the other way. None for anything with the charts in it.
    fn dock(&self, across: bool, fit: &Fit) -> Option<f32> {
        let d = fit.docks?;
        let axis = usize::from(!across);
        match self {
            Node::Stack { away: true, .. } => Some(self.least(across, fit)),
            Node::Stack { pieces, .. } => match pieces.first()? {
                Piece::Widget(_) => Some(d.widgets[axis]),
                Piece::Tab(_) => Some(d.tabs[axis]),
                _ => None,
            },
            Node::Split { across: way, parts } => {
                let each: Option<Vec<f32>> = parts.iter().map(|(_, n)| n.dock(across, fit)).collect();
                let each = each?;
                Some(match *way == across {
                    true => each.iter().sum::<f32>() + GAP * (each.len() - 1) as f32,
                    false => each.into_iter().fold(0.0, f32::max),
                })
            }
            _ => None,
        }
    }

    /// How long a rail (or strip) needs to be for this much of it.
    fn rail_len(&self) -> f32 {
        match self {
            Node::Stack { pieces, .. } => {
                let button = if pieces.len() > 1 { 0.0 } else { RAIL_BUTTON };
                RAIL_ENDS + button + pieces.len() as f32 * (TAB + TAB_GAP)
            }
            Node::Split { parts, .. } => parts.iter().map(|(_, n)| n.rail_len()).sum(),
            _ => 0.0,
        }
    }

    /// Its panels as blocks in `r`, for an icon: no bars, every edge on a
    /// whole `px` and one `gap` between them all, so their sides line up.
    pub fn blocks(&self, r: Rect, gap: f32, px: f32) -> Vec<(Rect, Piece)> {
        let parts: Vec<&(f32, Node)> = match self {
            Node::Stack { pieces, on, .. } => {
                return vec![(r, pieces[(*on).min(pieces.len() - 1)])];
            }
            Node::Split { parts, .. } => parts.iter().filter(|(_, n)| !n.bars_only()).collect(),
            _ => return Vec::new(),
        };
        let across = matches!(self, Node::Split { across: true, .. });
        let (start, len) = match across {
            true => (r.left(), r.width()),
            false => (r.top(), r.height()),
        };
        let room = len - gap * (parts.len().max(1) - 1) as f32;
        // None so small that it can't be told from a line.
        let all: f32 = parts.iter().map(|(w, _)| w.max(0.01)).sum();
        let sizes: Vec<f32> = parts.iter().map(|(w, _)| (w.max(0.01) / all).max(0.28)).collect();
        let all: f32 = sizes.iter().sum();
        let snap = |v: f32| (v / px).round() * px;
        let (mut out, mut x) = (Vec::new(), start);
        for (k, ((_, n), size)) in parts.iter().zip(&sizes).enumerate() {
            let last = k + 1 == parts.len();
            let end = if last { start + len } else { snap(x + room * size / all) };
            let part = match across {
                true => Rect::from_x_y_ranges(x..=end, r.y_range()),
                false => Rect::from_x_y_ranges(r.x_range(), x..=end),
            };
            out.extend(n.blocks(part, gap, px));
            x = end + gap;
        }
        out
    }

    // -------------------------------------------------------- laying out

    /// Every tile and every seam in `area`, with a gap round the panels.
    pub fn lay(&self, area: Rect) -> (Vec<Tile>, Vec<Seam>) {
        self.lay_fit(area, &Fit::default())
    }

    pub fn lay_fit(&self, area: Rect, fit: &Fit) -> (Vec<Tile>, Vec<Seam>) {
        let margin = |s| if s == Side::Top { TOP_GAP } else { GAP };
        let flush = Side::ALL.map(|s| self.bar_along(s, fit));
        let inset = |s: Side| if flush[s as usize] { 0.0 } else { margin(s) };
        // The drawing tools leave it when they go from an edge they have.
        let owed = Side::ALL.map(|s| margin(s) - inset(s));
        let r = Rect::from_min_max(
            area.min + vec2(inset(Side::Left), inset(Side::Top)),
            area.max - vec2(inset(Side::Right), inset(Side::Bottom)),
        );
        let (mut tiles, mut seams) = (Vec::new(), Vec::new());
        self.lay_in(r, false, fit, owed, Vec::new(), &mut tiles, &mut seams);
        (tiles, seams)
    }

    /// `owed` is the margin at each side of `r` (as in `Side::ALL`) that is
    /// the desk's own edge and has only bars along it.
    #[allow(clippy::too_many_arguments)]
    fn lay_in(
        &self,
        r: Rect,
        upright: bool,
        fit: &Fit,
        owed: [f32; 4],
        path: Path,
        tiles: &mut Vec<Tile>,
        seams: &mut Vec<Seam>,
    ) {
        let mut tile = |what| {
            tiles.push(Tile {
                path: path.clone(),
                rect: r,
                what,
                bars: [0.0; 2],
            });
        };
        let (across, parts) = match self {
            Node::Empty => return tile(Shown::Empty),
            Node::Bar(p) => return tile(Shown::Bar(*p, upright)),
            Node::Stack { pieces, on, away } => {
                let on = (*on).min(pieces.len() - 1);
                return tile(match away {
                    true => Shown::Folded(pieces.clone(), on, upright),
                    false => Shown::Stack(pieces.clone(), on),
                });
            }
            Node::Split { across, parts } => (*across, parts),
        };
        let tile = chart_tile(across, parts);
        // Its first and last sides.
        let ends = if across { [0, 1] } else { [2, 3] };
        let (start, len) = if across {
            (r.left(), r.width())
        } else {
            (r.top(), r.height())
        };
        let before_each = gaps(parts, tile, fit, ends.map(|s| owed[s]));
        let gaps: f32 = before_each.iter().sum();
        let sizes = if across != upright && self.slim() {
            // Folded all together: one rail (or strip) after another.
            rails(parts, len - gaps, across, upright, fit)
        } else {
            sizes(parts, len - gaps, across, fit)
        };
        let slice = |a: f32, b: f32| {
            if across {
                Rect::from_min_max(pos2(a, r.top()), pos2(b, r.bottom()))
            } else {
                Rect::from_min_max(pos2(r.left(), a), pos2(r.right(), b))
            }
        };
        let along = across != upright && self.slim();
        let mut x = start;
        // The last panel's place in the split and where it starts, for the
        // seam before the next one (what's between them moves along).
        let mut before: Option<(usize, f32, f32, f32)> = None;
        for (k, (_, n)) in parts.iter().enumerate() {
            x += before_each[k];
            let mut p = path.clone();
            p.push(k);
            let mut end = x + sizes[k];
            // The charts' tile has its bars in it.
            let bars = match tile {
                Some((a, b)) if (a..=b).contains(&k) => {
                    if n.bars_only() {
                        continue;
                    }
                    let over: f32 = sizes[a..k].iter().sum();
                    let under: f32 = sizes[k + 1..=b].iter().sum();
                    end += over + under;
                    [over, under]
                }
                _ => [0.0; 2],
            };
            let own = bars[0] + bars[1];
            if !n.slim() {
                if let Some((at, from, to, kept)) = before {
                    // On the gap, or the edge of the bar between the two.
                    let c = if x - to > GAP + 0.5 { x } else { (to + x) / 2.0 };
                    seams.push(Seam {
                        path: path.clone(),
                        at,
                        across,
                        rect: slice(c - GAP / 2.0, c + GAP / 2.0),
                        span: (from, end),
                        pads: [c - to, x - c],
                        bars: [kept, own],
                    });
                }
                before = Some((k, x, end, own));
            }
            let up = if along { upright } else { across };
            let mut owed = owed;
            for (s, at) in ends.into_iter().zip([0, parts.len() - 1]) {
                if k != at {
                    owed[s] = 0.0;
                }
            }
            n.lay_in(slice(x, end), up, fit, owed, p, tiles, seams);
            if own > 0.0
                && let Some(t) = tiles.last_mut()
                && let Shown::Stack(v, on) = &t.what
                && v[*on] == Piece::Charts
            {
                t.bars = bars;
                let (top, path) = (if v.len() > 1 { x + STACK_H } else { x }, &path);
                for (p, k, r) in [
                    (Piece::ChartBar, k.wrapping_sub(1), slice(top, top + bars[0])),
                    (Piece::RangeBar, k + 1, slice(end - bars[1], end)),
                ] {
                    if r.height() > 0.0 {
                        tiles.push(Tile {
                            path: path.iter().copied().chain([k]).collect(),
                            rect: r,
                            what: Shown::Inside(p),
                            bars: [0.0; 2],
                        });
                    }
                }
            }
            x = end;
        }
    }

    /// Moves a seam so it sits at `to` (`Seam::caught`). True when it landed
    /// on a half or the like.
    pub fn slide(&mut self, seam: &Seam, to: f32, free: bool) -> bool {
        let (from, end) = seam.span;
        let (at, caught) = seam.caught(to, free);
        // (What the bars in a tile take isn't shared.)
        let [a, b] = [at - from, end - at];
        let [a, b] = [(a, 0), (b, 1)].map(|(v, k)| (v - seam.pads[k] - seam.bars[k]).max(1.0));
        let at = a / (a + b);
        let Some(Node::Split { parts, .. }) = self.at_mut(&seam.path) else {
            return false;
        };
        let Some(next) = (seam.at + 1..parts.len()).find(|k| !parts[*k].1.slim()) else {
            return false;
        };
        let both = parts[seam.at].0 + parts[next].0;
        parts[seam.at].0 = both * at;
        parts[next].0 = both * (1.0 - at);
        caught
    }

    /// What a seam of the main desk's divides: the docks on either side of
    /// it, by a piece of each.
    pub fn docks_at(&self, seam: &Seam) -> [Vec<Piece>; 2] {
        let Some(Node::Split { parts, .. }) = self.at(&seam.path) else {
            return [Vec::new(), Vec::new()];
        };
        let docks = |n: &Node| match n.has(Piece::Charts) {
            true => Vec::new(),
            false => n.fronts().into_iter().map(|(p, _)| p).collect(),
        };
        let next = (seam.at + 1..parts.len()).find(|k| !parts[*k].1.slim());
        [
            docks(&parts[seam.at].1),
            next.map_or(Vec::new(), |k| docks(&parts[k].1)),
        ]
    }

    // ----------------------------------------------- putting and taking

    /// The desk without `p`, tidied; `None` when nothing is left.
    pub fn without(&self, p: Piece) -> Option<Node> {
        self.without_all(&[p])
    }

    pub fn without_all(&self, all: &[Piece]) -> Option<Node> {
        let mut n = self.clone();
        all.iter().for_each(|p| n.take(*p));
        n.tidy(true)
    }

    /// The desk once `p` is taken off for good: without charts, their bars
    /// have nothing to work on and go too.
    pub fn dropped(&self, p: Piece) -> Option<Node> {
        if p == Piece::Charts {
            self.without_all(&[p, Piece::ChartBar, Piece::DrawBar, Piece::RangeBar])
        } else {
            self.without(p)
        }
    }

    fn take(&mut self, p: Piece) {
        match self {
            Node::Bar(x) if *x == p => *self = Node::Empty,
            Node::Stack { pieces, on, .. } => {
                if let Some(k) = pieces.iter().position(|x| *x == p) {
                    pieces.remove(k);
                    if *on > k || *on >= pieces.len() {
                        *on = on.saturating_sub(1);
                    }
                    if pieces.is_empty() {
                        *self = Node::Empty;
                    }
                }
            }
            Node::Split { parts, .. } => parts.iter_mut().for_each(|(_, n)| n.take(p)),
            _ => {}
        }
    }

    /// Closes up: empty room goes to its neighbours, a split of one part is
    /// that part, and a split inside one the same way joins it. While a
    /// desk is being made (`open`), one with only bars keeps the room
    /// beside them; kept as it is, it isn't a desk.
    pub fn tidy(self, open: bool) -> Option<Node> {
        let bars_only = !self.has_panel();
        if bars_only && !open {
            return None;
        }
        let mut room = bars_only;
        self.tidied(&mut room).filter(|n| *n != Node::Empty)
    }

    /// `room`: one empty part may stay (the first one met takes it).
    fn tidied(self, room: &mut bool) -> Option<Node> {
        let Node::Split { across, parts } = self else {
            return (self != Node::Empty || std::mem::take(room)).then_some(self);
        };
        let mut out: Vec<(f32, Node)> = Vec::new();
        for (w, n) in parts {
            match n.tidied(room) {
                None => {}
                Some(Node::Split {
                    across: same,
                    parts: inner,
                }) if same == across => {
                    // (A bar's size is its own: it takes no share.)
                    let share = |(x, n): &(f32, Node)| if n.bars_only() { 0.0 } else { *x };
                    let total: f32 = inner.iter().map(share).sum::<f32>().max(1e-6);
                    out.extend(inner.into_iter().map(|p| (w * share(&p) / total, p.1)));
                }
                Some(n) => out.push((w, n)),
            }
        }
        match out.len() {
            0 => None,
            1 => out.pop().map(|(_, n)| n),
            _ => Some(Node::split(across, out)),
        }
    }

    /// Puts `p` at `place`. Its share comes from what it wants beside what
    /// is there already.
    pub fn put(&mut self, p: Piece, place: &Place) {
        self.place(Node::one(p), place);
    }

    /// Puts what was picked up (`carry`, `fresh`) at `place`.
    pub fn place(&mut self, mut load: Node, place: &Place) {
        match place {
            Place::Fill(path) => {
                if let Some(n) = self.at_mut(path) {
                    *n = load;
                }
            }
            Place::Into(path, at) => {
                let Some(n) = self.at_mut(path) else { return };
                let Some(Node::Stack {
                    pieces: mine,
                    on: front,
                    ..
                }) = load.core()
                else {
                    return;
                };
                let (mine, front) = (std::mem::take(mine), *front);
                if let Node::Stack { pieces, on, away } = n {
                    let at = (*at).min(pieces.len());
                    pieces.splice(at..at, mine);
                    *on = at + front;
                    *away = false;
                }
                // The charts' bars go round the stack they joined.
                if !matches!(load, Node::Stack { .. }) {
                    let stack = std::mem::replace(n, Node::Empty);
                    if let Some(c) = load.core() {
                        *c = stack;
                    }
                    *n = load;
                }
            }
            Place::Beside(path, side) => self.put_beside(load, path, *side),
        }
    }

    fn put_beside(&mut self, new: Node, path: &[usize], side: Side) {
        let across = side.across();
        let axis = usize::from(!across);
        let Some(there) = self.at(path) else { return };
        let (mine, theirs) = (new.appetite()[axis], there.appetite()[axis].max(0.2));
        // What was there first is the main thing: the new one asks for less.
        let mine = mine * 0.75;
        // (A bar's size is its own: it takes no share.)
        let share = match new.bars_only() {
            true => 0.0,
            false => (mine / (mine + theirs)).clamp(0.17, 0.75),
        };
        // Beside the charts is beside their bars too, never between them.
        let charts = matches!(there, Node::Stack { pieces, .. } if pieces.contains(&Piece::Charts));
        if charts && !new.bars_only() {
            let Some((up, from, k, to)) = self.unit(path.to_vec()) else {
                return self.put_at(new, &[], side, share);
            };
            let Some(Node::Split { across: way, parts }) = self.at_mut(&up) else {
                return;
            };
            let w = parts[k].0;
            if *way == across {
                parts[k].0 = w * (1.0 - share);
                parts.insert(if side.first() { from } else { to + 1 }, (w * share, new));
            } else {
                let mut run: Vec<_> = parts.drain(from..=to).collect();
                let old = match run.len() {
                    1 => run.remove(0).1,
                    _ => Node::split(!across, run),
                };
                let (a, b) = ((share, new), (1.0 - share, old));
                let both = Node::split(across, if side.first() { vec![a, b] } else { vec![b, a] });
                parts.insert(from, (w, both));
            }
            return;
        }
        self.put_at(new, path, side, share);
    }

    fn put_at(&mut self, new: Node, path: &[usize], side: Side, share: f32) {
        let across = side.across();
        // Along a split that already runs this way: one more part at its end.
        if let Some(Node::Split { across: way, parts }) = self.at_mut(path)
            && *way == across
        {
            let panels = parts.iter().filter(|(_, n)| !n.bars_only());
            let total: f32 = panels.map(|(w, _)| *w).sum::<f32>().max(1e-6);
            let part = (total * share / (1.0 - share), new);
            if side.first() {
                parts.insert(0, part);
            } else {
                parts.push(part);
            }
            return;
        }
        // Beside a part of such a split: from that part's share.
        if let [up @ .., k] = path
            && let Some(Node::Split { across: way, parts }) = self.at_mut(up)
            && *way == across
        {
            let w = parts[*k].0;
            parts[*k].0 = w * (1.0 - share);
            parts.insert(if side.first() { *k } else { *k + 1 }, (w * share, new));
            return;
        }
        if let Some(n) = self.at_mut(path) {
            let old = std::mem::replace(n, Node::Empty);
            let (a, b) = ((share, new), (1.0 - share, old));
            *n = Node::split(across, if side.first() { vec![a, b] } else { vec![b, a] });
        }
    }
}

/// The charts' tile among the parts of a split, on a desk of one's own: the
/// charts with their toolbar right above and their date ranges right below
/// (`Node::gathered` puts them there), from the first of these to the last.
fn chart_tile(across: bool, parts: &[(f32, Node)]) -> Option<(usize, usize)> {
    if across {
        return None;
    }
    let open = |n: &Node| matches!(n, Node::Stack { pieces, away: false, .. } if pieces.contains(&Piece::Charts));
    let at = parts.iter().position(|(_, n)| open(n))?;
    let bar = |k: usize, p: Piece| parts.get(k).is_some_and(|(_, n)| *n == Node::Bar(p));
    let first = if at > 0 && bar(at - 1, Piece::ChartBar) {
        at - 1
    } else {
        at
    };
    let last = if bar(at + 1, Piece::RangeBar) { at + 1 } else { at };
    (first < last).then_some((first, last))
}

/// The gap before each part of a split. As the drawing tools go, the gap
/// they stood in for comes: between their neighbours, or the desk's margin
/// where it's `owed` (at the split's start and end). At any other end there's
/// one already, and they leave nothing.
fn gaps(parts: &[(f32, Node)], tile: Option<(usize, usize)>, fit: &Fit, owed: [f32; 2]) -> Vec<f32> {
    let gone = 1.0 - fit.tools;
    let last = parts.len() - 1;
    let tools = |k: usize| parts[k].1 == Node::Bar(Piece::DrawBar);
    let gap = |k: usize| match k {
        0 => 0.0,
        1 if tools(0) => owed[0] * gone,
        k if tools(k - 1) => GAP * gone,
        k if tools(k) && k == last => owed[1] * gone,
        k => gap_before(parts, k, tile),
    };
    (0..parts.len()).map(gap).collect()
}

/// The gap before a part of a split: none beside a bar, which has its own
/// padding, but for those in the charts' `tile`.
fn gap_before(parts: &[(f32, Node)], k: usize, tile: Option<(usize, usize)>) -> f32 {
    let inside = |i: usize| tile.is_some_and(|(a, b)| (a..=b).contains(&i));
    let bar = |i: usize| parts[i].1.bars_only() && !inside(i);
    let none = (inside(k - 1) && inside(k)) || bar(k - 1) || bar(k);
    if none { 0.0 } else { GAP }
}

/// Shares `room` between panels by their weights, none under its least
/// while there's room for that (else all by their leasts).
fn share_out(room: f32, wants: &[(f32, f32)]) -> Vec<f32> {
    let leasts: f32 = wants.iter().map(|(_, l)| l).sum();
    if leasts >= room {
        return wants.iter().map(|(_, l)| room * l / leasts.max(1e-6)).collect();
    }
    // Those that come out too small are set to their least, and the others
    // share the rest; again, as that can leave another too small.
    let mut set = vec![false; wants.len()];
    loop {
        let taken: f32 = wants.iter().zip(&set).filter(|(_, s)| **s).map(|((_, l), _)| l).sum();
        let total: f32 = wants.iter().zip(&set).filter(|(_, s)| !**s).map(|((w, _), _)| w).sum();
        let size = |w: f32| (room - taken) * w / total.max(1e-6);
        let small = (0..wants.len()).find(|&k| !set[k] && size(wants[k].0) < wants[k].1);
        match small {
            Some(k) => set[k] = true,
            None => {
                return wants
                    .iter()
                    .zip(&set)
                    .map(|((w, l), s)| if *s { *l } else { size(*w) })
                    .collect();
            }
        }
    }
}

/// The sizes of a split's parts along it: bars and folded panels have their
/// own, the main desk's docks theirs, and the rest share what's left.
fn sizes(parts: &[(f32, Node)], room: f32, across: bool, fit: &Fit) -> Vec<f32> {
    let slim = |n: &Node| n.slim().then(|| n.least(across, fit));
    let dock = |n: &Node| if n.slim() { None } else { n.dock(across, fit) };
    let own: f32 = parts.iter().filter_map(|(_, n)| slim(n)).sum();
    let mut room = (room - own).max(0.0);
    let docks: f32 = parts.iter().filter_map(|(_, n)| dock(n)).sum();
    let free = |n: &Node| !n.slim() && dock(n).is_none();
    let any = parts.iter().any(|(_, n)| free(n));
    // Docks give way before the charts get too small. With no charts among
    // them, the tabs' takes what the widgets' leaves.
    let least: f32 = parts
        .iter()
        .filter(|(_, n)| free(n))
        .map(|(_, n)| n.least(across, fit))
        .sum();
    let shrink = ((room - least).max(0.0) / docks.max(1.0)).min(1.0);
    let filler = (!any).then(|| {
        let open = || (0..parts.len()).filter(|k| !parts[*k].1.slim());
        let tabs = open().find(|k| matches!(parts[*k].1.fronts().first(), Some((Piece::Tab(_), _))));
        tabs.or(open().next())
    });
    let filler = filler.flatten().filter(|_| fit.docks.is_some());
    let size = |k: usize, n: &Node| dock(n).filter(|_| filler != Some(k)).map(|d| d * shrink);
    let taken: f32 = parts.iter().enumerate().filter_map(|(k, (_, n))| size(k, n)).sum();
    room = (room - taken).max(0.0);
    let rest = |k: usize, n: &Node| !n.slim() && size(k, n).is_none();
    let wants: Vec<(f32, f32)> = parts
        .iter()
        .enumerate()
        .filter(|(k, (_, n))| rest(*k, n))
        .map(|(_, (w, n))| (*w, n.least(across, fit)))
        .collect();
    let mut shares = share_out(room, &wants).into_iter();
    let each = parts.iter().enumerate();
    each.map(|(k, (_, n))| match slim(n).or_else(|| size(k, n)) {
        Some(own) => own,
        None => shares.next().unwrap_or(0.0),
    })
    .collect()
}

/// Folded panels one after another along one rail (or strip), each as long
/// as its icons need; lying flat they share all of it.
fn rails(parts: &[(f32, Node)], room: f32, across: bool, upright: bool, fit: &Fit) -> Vec<f32> {
    let bar = |n: &Node| n.bars_only().then(|| n.least(across, fit));
    let bars: f32 = parts.iter().filter_map(|(_, n)| bar(n)).sum();
    let long: f32 = parts.iter().map(|(_, n)| n.rail_len()).sum();
    let room = (room - bars).max(0.0);
    let k = if upright {
        (room / long.max(1.0)).min(1.0)
    } else {
        room / long.max(1.0)
    };
    parts
        .iter()
        .map(|(_, n)| bar(n).unwrap_or_else(|| n.rail_len() * k))
        .collect()
}

/// Where `p` would go if let go at `at`: along the desk's edge near the rim,
/// beside a tile near its edges, into it in the middle (never on the main
/// desk: its docks stay two). `None` off the desk.
pub fn place_at(tree: Option<&Node>, p: Piece, at: Pos2, area: Rect, fit: &Fit) -> Option<Place> {
    let joins = fit.docks.is_none() && !p.is_bar();
    if !area.contains(at) {
        return None;
    }
    let allowed = |s: &Side| !p.is_bar() || p.stands() || !s.across();
    // The nearest of the sides it may go along; in pixels at the rim, in
    // shares of a tile inside it.
    let nearest = |r: Rect, scaled: bool| {
        Side::ALL
            .into_iter()
            .filter(allowed)
            .map(|s| {
                let size = if s.across() { r.width() } else { r.height() };
                (s, s.depth(r, at) / if scaled { size.max(1.0) } else { 1.0 })
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    };
    let Some(tree) = tree else {
        if !p.is_bar() {
            return Some(Place::Fill(Vec::new()));
        }
        return nearest(area, true).map(|(s, _)| Place::Beside(Vec::new(), s));
    };
    let (tiles, _) = tree.lay_fit(area, fit);
    // On tabs there already: one more of them (only the very edge of the
    // desk is still its rim there).
    let tabs = tiles.iter().find(|x| {
        let strip = x.rect.with_max_y(x.rect.top() + STACK_H);
        joins && matches!(&x.what, Shown::Stack(v, _) if v.len() > 1) && strip.contains(at)
    });
    let rim = if tabs.is_some() { 10.0 } else { RIM };
    if let Some((s, d)) = nearest(area, false)
        && d < rim
        && !matches!(tree, Node::Stack { .. } | Node::Empty)
    {
        // The main desk's other dock lies there: they share the row.
        let there = tiles.iter().find(|x| {
            let dock = matches!(&x.what, Shown::Stack(v, _) | Shown::Folded(v, _, _) if v[0] != Piece::Charts);
            fit.docks.is_some()
                && !s.across()
                && dock
                && s.depth(x.rect, at) < rim + GAP
                && x.rect.x_range().contains(at.x)
        });
        return Some(match there {
            Some(x) if at.x < x.rect.center().x => Place::Beside(x.path.clone(), Side::Left),
            Some(x) => Place::Beside(x.path.clone(), Side::Right),
            None => Place::Beside(Vec::new(), s),
        });
    }
    if let Some(x) = tabs {
        // Between the two tabs it's held over.
        let k = (at.x - x.rect.left() - TAB_PAD) / (TAB + TAB_GAP);
        return Some(Place::Into(x.path.clone(), k.round().max(0.0) as usize));
    }
    // The panel under the pointer, else the one nearest it (a gap, a bar).
    let tile = tiles
        .iter()
        .filter(|t| !matches!(t.what, Shown::Bar(..) | Shown::Inside(_)))
        // (A folded dock is no place to aim at on the main desk.)
        .filter(|t| fit.docks.is_none() || !matches!(t.what, Shown::Folded(..)))
        .min_by(|a, b| a.rect.distance_to_pos(at).total_cmp(&b.rect.distance_to_pos(at)))?;
    if tile.what == Shown::Empty && !p.is_bar() {
        return Some(Place::Fill(tile.path.clone()));
    }
    // A folded panel is too thin to have sides: it's joined.
    if joins && matches!(tile.what, Shown::Folded(..)) && tile.rect.expand(2.0).contains(at) {
        return Some(Place::Into(tile.path.clone(), LAST));
    }
    let (side, depth) = nearest(tile.rect, true)?;
    if depth > MIDDLE && joins {
        return Some(Place::Into(tile.path.clone(), LAST));
    }
    Some(Place::Beside(tile.path.clone(), side))
}

/// Where a click in the tray puts `p`: bars along their usual edge, the
/// rest at the right or below, wherever that kind of piece already is.
pub fn usual_place(tree: Option<&Node>, p: Piece) -> Place {
    let all = Vec::new;
    let Some(tree) = tree else {
        return match p {
            Piece::DrawBar => Place::Beside(all(), Side::Left),
            Piece::RangeBar => Place::Beside(all(), Side::Bottom),
            Piece::ChartBar => Place::Beside(all(), Side::Top),
            _ => Place::Fill(all()),
        };
    };
    let area = Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 900.0));
    let (tiles, _) = tree.lay(area);
    if let Some(t) = tiles.iter().find(|t| t.what == Shown::Empty)
        && !p.is_bar()
    {
        return Place::Fill(t.path.clone());
    }
    let find = |f: &dyn Fn(&Piece) -> bool| {
        let mut found = tiles.iter().filter(|t| t.what.stack().iter().any(f));
        found.next().map(|t| t.path.clone())
    };
    let charts = find(&|x| *x == Piece::Charts);
    match p {
        Piece::ChartBar => Place::Beside(charts.unwrap_or_default(), Side::Top),
        Piece::DrawBar => Place::Beside(charts.unwrap_or_default(), Side::Left),
        Piece::RangeBar => Place::Beside(charts.unwrap_or_default(), Side::Bottom),
        Piece::Charts | Piece::Overview => Place::Beside(all(), Side::Left),
        Piece::Tab(_) => match find(&|x| matches!(x, Piece::Tab(_))) {
            Some(path) => Place::Into(path, LAST),
            None => Place::Beside(charts.unwrap_or_default(), Side::Bottom),
        },
        Piece::Widget(_) => match find(&|x| matches!(x, Piece::Widget(_))) {
            Some(path) => Place::Into(path, LAST),
            None => Place::Beside(all(), Side::Right),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WATCH: Piece = Piece::Widget(Widget::Watchlist);
    const AGENT: Piece = Piece::Widget(Widget::Claude);
    const EDITOR: Piece = Piece::Tab(Tab::Editor);

    fn area() -> Rect {
        Rect::from_min_size(pos2(0.0, 40.0), vec2(1400.0, 800.0))
    }

    /// The blocks of a desk's icon: one gap everywhere, and every side on
    /// the icon's own edge or in line with another's.
    #[test]
    fn a_desks_icon_lines_up() {
        let r = Rect::from_min_size(pos2(10.0, 10.0), vec2(20.0, 14.0));
        let below = Node::split(true, vec![(0.7, Node::one(EDITOR)), (0.3, Node::one(AGENT))]);
        let bars = Node::split(
            true,
            vec![(0.0, Node::Bar(Piece::DrawBar)), (1.0, Node::one(Piece::Charts))],
        );
        let n = Node::split(
            false,
            vec![(0.0, Node::Bar(Piece::ChartBar)), (0.9, bars), (0.1, below)],
        );
        for px in [1.0, 0.5] {
            let all = n.blocks(r, 2.0, px);
            assert_eq!(
                all.iter().map(|x| x.1).collect::<Vec<_>>(),
                [Piece::Charts, EDITOR, AGENT]
            );
            let [a, b, c] = [all[0].0, all[1].0, all[2].0];
            assert_eq!((a.left(), a.right(), a.top()), (r.left(), r.right(), r.top()));
            assert_eq!((b.left(), c.right()), (r.left(), r.right()));
            assert_eq!((b.bottom(), c.bottom(), b.top()), (r.bottom(), r.bottom(), c.top()));
            assert_eq!((b.top() - a.bottom(), c.left() - b.right()), (2.0, 2.0));
            assert!(b.height() >= 3.0 && c.width() >= 3.0);
            assert!(((b.right() / px) % 1.0).abs() < 1e-4);
        }
        let main = Node::main().blocks(r, 2.0, 1.0);
        assert_eq!(main.len(), 3);
    }

    /// Drops `p` at a point of the desk, as fractions of it.
    fn drop(tree: &mut Option<Node>, p: Piece, x: f32, y: f32) {
        let base = tree.as_ref().and_then(|n| n.without(p));
        let at = area().min + vec2(area().width() * x, area().height() * y);
        let place = place_at(base.as_ref(), p, at, area(), &Fit::default()).expect("on the desk");
        let mut n = base.unwrap_or(Node::Empty);
        n.put(p, &place);
        *tree = n.tidy(true).map(Node::gathered);
    }

    fn rect_of(tree: &Option<Node>, p: Piece) -> Rect {
        let (tiles, _) = tree.as_ref().unwrap().lay(area());
        let found = tiles.iter().find(|t| match &t.what {
            Shown::Bar(x, _) => *x == p,
            Shown::Stack(v, _) | Shown::Folded(v, _, _) => v.contains(&p),
            Shown::Empty => false,
            Shown::Inside(x) => *x == p,
        });
        found.unwrap_or_else(|| panic!("{p:?} isn't there")).rect
    }

    #[test]
    fn the_first_piece_takes_the_whole_desk() {
        let mut d = None;
        drop(&mut d, Piece::Charts, 0.1, 0.8);
        let all = area().shrink(GAP).with_min_y(area().top() + TOP_GAP);
        assert_eq!(rect_of(&d, Piece::Charts), all);
    }

    #[test]
    fn a_mangled_tree_is_put_right() {
        let twice = Node::Split {
            across: true,
            parts: vec![
                (f32::INFINITY, Node::one(Piece::Charts)),
                (-3.0, Node::one(Piece::Charts)),
                (
                    0.0,
                    Node::Stack {
                        pieces: vec![EDITOR, Piece::DrawBar],
                        on: 9,
                        away: false,
                    },
                ),
            ],
        };
        let n = twice.sound().expect("a desk");
        assert_eq!(n.pieces(), [Piece::Charts, EDITOR]);
        assert!(n.in_front(EDITOR));
        assert_eq!(Node::Bar(Piece::Charts).sound(), None);
        assert_eq!(
            Node::Split {
                across: true,
                parts: vec![]
            }
            .sound(),
            None
        );
    }

    #[test]
    fn pieces_go_where_they_are_dropped() {
        let mut d = None;
        drop(&mut d, Piece::Charts, 0.5, 0.5);
        drop(&mut d, WATCH, 0.95, 0.5);
        drop(&mut d, EDITOR, 0.4, 0.9);
        let (c, w, e) = (rect_of(&d, Piece::Charts), rect_of(&d, WATCH), rect_of(&d, EDITOR));
        assert!(
            w.left() > c.right() && w.height() > 780.0,
            "the watchlist is all down the right"
        );
        assert!(
            e.top() > c.bottom() && e.right() < w.left(),
            "the editor is under the chart only"
        );
        assert!(c.width() > 2.5 * w.width(), "the chart keeps most of the room");
        // Along the very bottom it goes under both.
        drop(&mut d, EDITOR, 0.4, 0.99);
        assert!(rect_of(&d, EDITOR).width() > 1380.0);
    }

    #[test]
    fn the_middle_of_a_piece_makes_tabs() {
        let mut d = None;
        drop(&mut d, AGENT, 0.5, 0.5);
        drop(&mut d, EDITOR, 0.5, 0.5);
        let n = d.as_ref().unwrap();
        assert!(n.in_front(EDITOR) && !n.in_front(AGENT) && n.has(AGENT));
        let mut n = n.clone();
        assert!(n.bring(AGENT) && n.in_front(AGENT));
        assert!(!n.bring(WATCH));
        // On the tabs themselves, too, right at the top of the desk.
        drop(&mut d, Piece::Tab(Tab::Screener), 0.4, 0.03);
        let n = d.as_ref().unwrap();
        assert!(matches!(n, Node::Stack { pieces, .. } if pieces.len() == 3), "{n:?}");
    }

    #[test]
    fn bars_lie_along_edges_at_their_own_size() {
        let mut d = None;
        drop(&mut d, Piece::DrawBar, 0.9, 0.5);
        assert_eq!(rect_of(&d, Piece::DrawBar).width(), TOOLBAR_W, "upright at the right");
        drop(&mut d, Piece::Charts, 0.3, 0.5);
        assert_eq!(
            rect_of(&d, Piece::DrawBar).right(),
            area().right(),
            "flush with the window"
        );
        // The same bar lies flat on top.
        drop(&mut d, Piece::DrawBar, 0.5, 0.02);
        let r = rect_of(&d, Piece::DrawBar);
        assert!(r.height() < 50.0 && r.width() > 1300.0);
        // A bar that only lies flat never stands up.
        drop(&mut d, Piece::RangeBar, 0.99, 0.6);
        assert!(rect_of(&d, Piece::RangeBar).height() < 40.0);
    }

    /// The charts bring their toolbar, take the bars round them along when
    /// they're moved, and leave none behind when they're taken off.
    #[test]
    fn the_charts_and_their_bars_go_together() {
        let mut n = Node::with_usual(None, Piece::Charts);
        assert!(n.as_ref().unwrap().has(Piece::ChartBar));
        assert!(n.as_ref().unwrap().has(Piece::RangeBar));
        for p in [Piece::DrawBar, WATCH, EDITOR] {
            n = Node::with_usual(n, p);
        }
        let n = n.unwrap();
        let load = n.carry(&[Piece::Charts]);
        assert_eq!(load.pieces().len(), 4, "{load:?}");
        let mut m = n.without_all(&load.pieces()).unwrap();
        assert!(!m.has(Piece::ChartBar));
        m.place(load.clone(), &Place::Beside(Vec::new(), Side::Right));
        let m = m.tidy(true).unwrap();
        let (tiles, _) = m.lay(area());
        assert_eq!(tiles.len(), 6);
        let d = Some(m);
        let (c, bar) = (rect_of(&d, Piece::Charts), rect_of(&d, Piece::ChartBar));
        assert!((bar.bottom() - c.top()).abs() < 0.6 && bar.height() == STACK_H);
        // Joining the editor as a tab, they keep the bars round the two.
        let mut m = n.without_all(&load.pieces()).unwrap();
        let at = m.path_of(EDITOR).unwrap();
        m.place(load, &Place::Into(at, 0));
        let m = m.tidy(true).unwrap();
        assert_eq!(m.stack_of(EDITOR), [Piece::Charts, EDITOR]);
        assert!(m.in_front(Piece::Charts) && m.has(Piece::RangeBar));
        let left = m.dropped(Piece::Charts).unwrap().pieces();
        assert!(left.len() == 2 && left.contains(&EDITOR) && left.contains(&WATCH));
    }

    /// The main desk's docks as they are at first.
    const DOCKS: Docks = Docks {
        widgets: [340.0, 300.0],
        tabs: [500.0, 260.0],
    };

    /// Every way the charts, the drawing tools, a side panel and the tabs
    /// can stand on a desk: the tools at each side of the charts or of all.
    fn combinations() -> Vec<(Node, Option<Docks>)> {
        let mut out = Vec::new();
        for docks in [None, Some(DOCKS)] {
            for bars in [true, false] {
                for (a, b, inner) in Side::ALL
                    .into_iter()
                    .flat_map(|a| Side::ALL.map(|b| [(a, b, true), (a, b, false)]))
                    .flatten()
                {
                    for pen in Side::ALL {
                        for (whole, away) in [(false, false), (false, true), (true, false), (true, true)] {
                            let mut n = match bars {
                                true => Node::fresh(Piece::Charts, None),
                                false => Node::one(Piece::Charts),
                            };
                            let tools = |n: &mut Node| {
                                n.place(Node::Bar(Piece::DrawBar), &Place::Beside(Vec::new(), pen));
                            };
                            if !whole {
                                tools(&mut n);
                            }
                            n.place(Node::one(EDITOR), &Place::Beside(Vec::new(), a));
                            let at = match inner {
                                true => n.path_of(Piece::Charts).unwrap(),
                                false => Vec::new(),
                            };
                            n.place(Node::stack(vec![WATCH, AGENT], 0), &Place::Beside(at, b));
                            if whole {
                                tools(&mut n);
                            }
                            n.fold(WATCH, away);
                            out.push((n.tidy(true).unwrap().gathered(), docks));
                        }
                    }
                }
            }
        }
        out
    }

    /// A desk's tiles with the drawing tools so far out: the panels' only,
    /// where they're drawn (the main desk's keep off its sides).
    fn panels(n: &Node, docks: Option<Docks>, tools: f32) -> Vec<Rect> {
        let (tiles, _) = n.lay_fit(area(), &Fit { tools, docks });
        let tiles = tiles.into_iter().filter(|t| !t.what.stack().is_empty());
        let kept = if docks.is_some() { GAP } else { 0.0 };
        tiles
            .map(|t| t.rect.intersect(area().shrink2(vec2(kept, 0.0))))
            .collect()
    }

    /// The cards at each edge of a desk share that edge, whatever stands
    /// where: the toolbar and the date ranges are in the charts' card, and
    /// the drawing tools take no room once they're away, nor jump there.
    #[test]
    fn cards_share_the_desks_edges() {
        let all = area();
        let edge = [
            all.left() + GAP,
            all.right() - GAP,
            all.top() + TOP_GAP,
            all.bottom() - GAP,
        ];
        let sides = |r: &Rect| [r.left(), r.right(), r.top(), r.bottom()];
        for (n, docks) in combinations() {
            let away = panels(&n, docks, 0.0);
            for r in &away {
                for (at, edge) in sides(r).into_iter().zip(edge) {
                    let off = (at - edge).abs();
                    assert!(off < 0.01 || off > 12.0, "{off} off an edge: {r:?} on {n:?}");
                }
            }
            for (k, e) in edge.into_iter().enumerate() {
                assert!(away.iter().any(|r| (sides(r)[k] - e).abs() < 0.01), "side {k} of {n:?}");
            }
            // Side by side they're a gap apart, and only that.
            for a in &away {
                for b in &away {
                    let near = [
                        (b.left() - a.right(), a.y_range().intersection(b.y_range()).span()),
                        (b.top() - a.bottom(), a.x_range().intersection(b.x_range()).span()),
                    ];
                    for (gap, beside) in near {
                        assert!(
                            beside < 1.0 || !(-1.0..20.0).contains(&gap) || (gap - GAP).abs() < 0.01,
                            "{gap} between {a:?} and {b:?} on {n:?}"
                        );
                    }
                }
            }
            // The last of it closes with the rest.
            for (a, b) in away.iter().zip(panels(&n, docks, 0.02)) {
                assert!(
                    (a.min - b.min).length() < 1.5 && (a.max - b.max).length() < 1.5,
                    "a jump on {n:?}"
                );
            }
        }
    }

    /// The top row starts where it does without the toolbar and the date
    /// ranges.
    #[test]
    fn the_toolbar_moves_no_card() {
        for (n, docks) in combinations().into_iter().filter(|(n, _)| n.has(Piece::ChartBar)) {
            let bare = n.without_all(&[Piece::ChartBar, Piece::RangeBar]).unwrap();
            for tools in [0.0, 1.0] {
                let top = |v: Vec<Rect>| v.iter().map(|r| r.top()).fold(f32::INFINITY, f32::min);
                let (with, without) = (panels(&n, docks, tools), panels(&bare, docks, tools));
                let first = top(with.clone());
                assert_eq!(first, top(without.clone()));
                for (a, b) in with.iter().zip(&without) {
                    assert_eq!(a.top() == first, b.top() == first, "{n:?}");
                }
            }
        }
        // As the main desk is at first, and a plan saved with rows of their own.
        let main = Node::main();
        assert!(main.clone().gathered().same_places(&main));
        let mut old = main.without_all(&[Piece::ChartBar, Piece::RangeBar]).unwrap();
        let under = old.path_of(Piece::Charts).map(|p| p[..p.len() - 1].to_vec()).unwrap();
        old.place(Node::Bar(Piece::RangeBar), &Place::Beside(under, Side::Bottom));
        old.place(Node::Bar(Piece::ChartBar), &Place::Beside(Vec::new(), Side::Top));
        assert!(old.main_sound().unwrap().same_places(&main));
    }

    #[test]
    fn a_tab_goes_between_the_ones_it_is_dropped_on() {
        let n = Node::Stack {
            pieces: vec![AGENT, EDITOR, WATCH],
            on: 0,
            away: false,
        };
        let at = area().min + vec2(GAP + TAB_PAD + TAB + 1.0, GAP + 10.0);
        let place = place_at(Some(&n), Piece::Tab(Tab::Lab), at, area(), &Fit::default()).unwrap();
        assert_eq!(place, Place::Into(Vec::new(), 1));
        let mut n = n;
        n.put(Piece::Tab(Tab::Lab), &place);
        assert_eq!(n.pieces()[1], Piece::Tab(Tab::Lab));
        assert!(n.in_front(Piece::Tab(Tab::Lab)));
    }

    #[test]
    fn taking_a_piece_closes_the_gap() {
        let mut d = None;
        drop(&mut d, Piece::Charts, 0.5, 0.5);
        drop(&mut d, WATCH, 0.95, 0.5);
        drop(&mut d, EDITOR, 0.4, 0.9);
        let n = d.unwrap().without(WATCH).unwrap().without(EDITOR).unwrap();
        assert_eq!(n, Node::one(Piece::Charts));
        assert_eq!(n.without(Piece::Charts), None);
        // Bars alone keep room for what's still to come, and aren't a desk.
        let mut d = None;
        drop(&mut d, Piece::DrawBar, 0.5, 0.1);
        let n = d.unwrap();
        assert!(!n.has_panel() && n.clone().tidy(false).is_none());
        assert!(matches!(
            place_at(Some(&n), WATCH, area().center(), area(), &Fit::default()),
            Some(Place::Fill(_))
        ));
    }

    #[test]
    fn seams_slide_and_catch_on_halves() {
        let mut d = None;
        drop(&mut d, Piece::Charts, 0.5, 0.5);
        drop(&mut d, WATCH, 0.95, 0.5);
        let mut n = d.unwrap();
        let (_, seams) = n.lay(area());
        assert_eq!(seams.len(), 1);
        assert!(n.slide(&seams[0], 705.0, false), "caught by the half");
        let (tiles, _) = n.lay(area());
        assert!((tiles[0].rect.width() - tiles[1].rect.width()).abs() < 1.0);
        n.slide(&seams[0], 5000.0, false);
        let (tiles, _) = n.lay(area());
        assert!(tiles[1].rect.width() > MIN_W - 6.0, "never squeezed to nothing");
        // Nor by a small window, whatever its share.
        let small = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 500.0));
        let (tiles, _) = n.lay(small);
        assert!(tiles[1].rect.width() >= MIN_W && tiles[0].rect.width() > tiles[1].rect.width());
    }

    /// A panel is given a share of the desk; the ones beside it keep their
    /// proportions, and folding one leaves its icons.
    #[test]
    fn a_panel_takes_the_share_it_is_given() {
        let mut d = None;
        drop(&mut d, Piece::Charts, 0.5, 0.5);
        drop(&mut d, WATCH, 0.98, 0.5);
        drop(&mut d, EDITOR, 0.4, 0.97);
        let share = |d: &Option<Node>, p: Piece| rect_of(d, p).size() / area().size();
        let n = d.as_mut().unwrap();
        assert!(n.give(WATCH, true, 0.4));
        assert!(n.give(EDITOR, false, 0.5));
        assert!((share(&d, WATCH).x - 0.4).abs() < 0.03, "{:?}", share(&d, WATCH));
        assert!((share(&d, EDITOR).y - 0.5).abs() < 0.05, "{:?}", share(&d, EDITOR));
        let n = d.as_mut().unwrap();
        assert!(!Node::one(Piece::Charts).give(Piece::Charts, true, 0.5), "all there is");
        n.fold(WATCH, true);
        assert!((rect_of(&d, WATCH).width() - RAIL).abs() < 2.0 * GAP + 1.0);
        let n = d.as_mut().unwrap();
        assert!(n.is_folded(WATCH) && !n.plain().is_folded(WATCH));
    }

    /// The toolbar and the date ranges are part of the charts' tile, wherever
    /// a desk had them: under its tabs, and only while the charts are in
    /// front. The drawing tools stay a strip of their own.
    #[test]
    fn the_charts_tile_has_its_bars_in_it() {
        let screen = Piece::Tab(Tab::Screener);
        let mut n = Node::classic();
        n.take(screen);
        let at = n.path_of(Piece::Charts).unwrap();
        n.place(Node::one(screen), &Place::Into(at, LAST));
        let mut d = Some(n.tidy(false).unwrap().gathered());
        d.as_mut().unwrap().bring(Piece::Charts);
        let [c, bar, days, pens] =
            [Piece::Charts, Piece::ChartBar, Piece::RangeBar, Piece::DrawBar].map(|p| rect_of(&d, p));
        assert_eq!(bar.top(), c.top() + STACK_H, "the tabs are above the toolbar");
        assert_eq!((bar.left(), bar.right()), (c.left(), c.right()));
        assert_eq!((days.bottom(), days.height()), (c.bottom(), RANGE_H));
        assert_eq!((pens.right(), pens.top()), (c.left(), c.top()));
        assert_eq!(rect_of(&d, EDITOR).top(), c.bottom() + GAP);
        // The same tile with another tab in front.
        d.as_mut().unwrap().bring(screen);
        assert_eq!(rect_of(&d, screen), c);
        let (tiles, _) = d.as_ref().unwrap().lay(area());
        assert!(!tiles.iter().any(|t| matches!(t.what, Shown::Inside(_))));
        // Again changes nothing, and nor does a desk without them.
        assert_eq!(d.clone().unwrap().gathered(), d.unwrap());
        let plain = Node::one(Piece::Charts);
        assert_eq!(plain.clone().gathered(), plain);

        // An edge goes where it's dragged, bars or not.
        let mut d = Node::fresh(Piece::Charts, None);
        d.place(Node::one(EDITOR), &Place::Beside(Vec::new(), Side::Bottom));
        let mut d = Some(d.gathered());
        let (_, seams) = d.as_ref().unwrap().lay(area());
        for to in [seams[0].rect.center().y, 330.0, 612.0] {
            d.as_mut().unwrap().slide(&seams[0], to, true);
            let at = (rect_of(&d, Piece::Charts).bottom() + rect_of(&d, EDITOR).top()) / 2.0;
            assert!((at - to).abs() < 0.6, "{at} for {to}");
        }
    }

    /// Every tile inside the desk and none over another, whatever is
    /// dropped, moved and taken away.
    #[test]
    fn any_order_of_drops_tiles_the_desk() {
        let mut seed = 7u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for _ in 0..300 {
            let mut d = None;
            for _ in 0..12 {
                let p = Piece::ALL[next(Piece::ALL.len())];
                if next(5) == 0 {
                    d = d.and_then(|n: Node| n.dropped(p));
                    continue;
                }
                if d.as_ref().is_some_and(|n| !n.takes(p)) || (d.is_none() && p.of_charts()) {
                    continue;
                }
                drop(&mut d, p, next(100) as f32 / 100.0, next(100) as f32 / 100.0);
                let n = d.as_ref().unwrap();
                assert_eq!(n.pieces().iter().filter(|x| **x == p).count(), 1);
                let (mut tiles, _) = n.lay(area());
                // The charts' own bars are in their tile, while they're in
                // front, and nowhere else on the desk.
                let charts = tiles.iter().find(|t| t.what.stack().contains(&Piece::Charts)).cloned();
                let inside = |t: &Tile| matches!(t.what, Shown::Inside(_));
                let own = [Piece::ChartBar, Piece::RangeBar];
                match &charts {
                    Some(c) => {
                        assert!(tiles.iter().filter(|t| inside(t)).all(|t| c.rect.contains_rect(t.rect)));
                        let want = if n.in_front(Piece::Charts) {
                            own.iter().filter(|b| n.has(**b)).count()
                        } else {
                            0
                        };
                        assert_eq!(tiles.iter().filter(|t| inside(t)).count(), want, "{n:?}");
                        assert!(
                            !tiles
                                .iter()
                                .any(|t| matches!(t.what, Shown::Bar(b, _) if own.contains(&b)))
                        );
                    }
                    None => assert!(!tiles.iter().any(inside)),
                }
                tiles.retain(|t| !inside(t));
                for (i, a) in tiles.iter().enumerate() {
                    assert!(area().expand(0.5).contains_rect(a.rect), "{a:?} sticks out");
                    for b in &tiles[i + 1..] {
                        let over = a.rect.shrink(0.5).intersect(b.rect.shrink(0.5));
                        assert!(!over.is_positive(), "{a:?} is over {b:?}");
                    }
                }
            }
            if let Some(n) = d.and_then(|n| n.tidy(false)) {
                assert!(!matches!(n, Node::Empty));
                let json = serde_json::to_string(&n).unwrap();
                assert_eq!(serde_json::from_str::<Node>(&json).unwrap().pieces(), n.pieces());
            }
        }
    }
}
