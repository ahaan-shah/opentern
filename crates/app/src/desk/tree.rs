//! What a desk holds and where each piece of it sits: splits inside splits,
//! with a stack of pieces (or a thin bar) at each end. Plain geometry, no
//! drawing: `desk/build.rs` drags pieces round it, `desk/mod.rs` shows it.

use crate::i18n::nt;
use crate::icons::ph;
use crate::shell::{GAP, RANGE_H, TOOLBAR_W, TOP_H, Tab, Widget};
use egui::{Pos2, Rect, pos2, vec2};
use serde::{Deserialize, Serialize};

/// The height of a stack's tabs, when it holds more than one piece, and of
/// the chart toolbar: side by side their lower edges are one line.
pub const STACK_H: f32 = TOP_H + 4.0;
/// A stack's tabs: squares with an icon, this far apart and from its edge.
pub const TAB: f32 = 28.0;
pub const TAB_GAP: f32 = 2.0;
pub const TAB_PAD: f32 = 5.0;
/// What stays of the drawing tools while they're hidden: a strip to bring
/// them back by.
pub const FOLDED: f32 = 14.0;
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

    /// Whether a bar can stand upright (the others only lie flat).
    fn stands(self) -> bool {
        self == Piece::DrawBar
    }

    /// `open`: how far out the drawing tools are, 0 to 1.
    pub fn thickness(self, upright: bool, open: f32) -> f32 {
        match self {
            Piece::DrawBar if upright => FOLDED + (TOOLBAR_W - FOLDED) * open,
            Piece::DrawBar => FOLDED + (44.0 - FOLDED) * open,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    const ALL: [Side; 4] = [Side::Left, Side::Right, Side::Top, Side::Bottom];

    fn across(self) -> bool {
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
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Empty,
    /// A bar, and whether it stands upright.
    Bar(Piece, bool),
    Stack(Vec<Piece>, usize),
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
}

impl Node {
    pub fn one(p: Piece) -> Node {
        if p.is_bar() {
            Node::Bar(p)
        } else {
            Node::Stack { pieces: vec![p], on: 0 }
        }
    }

    fn split(across: bool, parts: Vec<(f32, Node)>) -> Node {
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
                (0.34, Node::Stack { pieces: tabs, on: 3 }),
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
                Node::Stack { mut pieces, on } => {
                    pieces.retain(|p| !p.is_bar() && new(p));
                    match pieces.len() {
                        0 => Node::Empty,
                        n => Node::Stack {
                            pieces,
                            on: on.min(n - 1),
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
        go(self, &mut Vec::new()).tidy(false)
    }

    /// Something other than bars is on it.
    pub fn has_panel(&self) -> bool {
        self.pieces().iter().any(|p| !p.is_bar())
    }

    /// `p` is on the desk and in front of its stack.
    pub fn in_front(&self, p: Piece) -> bool {
        let mut yes = false;
        self.walk(&mut |n| match n {
            Node::Bar(x) => yes |= *x == p,
            Node::Stack { pieces, on } => yes |= pieces.get(*on) == Some(&p),
            _ => {}
        });
        yes
    }

    /// Brings `p` to the front of its stack; false when it isn't here.
    pub fn bring(&mut self, p: Piece) -> bool {
        match self {
            Node::Stack { pieces, on } => match pieces.iter().position(|x| *x == p) {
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

    /// Nothing but bars in it (and no room kept for something else).
    fn bars_only(&self) -> bool {
        match self {
            Node::Bar(_) => true,
            Node::Empty | Node::Stack { .. } => false,
            Node::Split { parts, .. } => parts.iter().all(|(_, n)| n.bars_only()),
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
        let Some(Node::Stack { pieces: all, on }) = self.at(&path) else {
            return Node::one(first);
        };
        let front = all[(*on).min(all.len() - 1)];
        let mine: Vec<Piece> = all.iter().copied().filter(|p| pieces.contains(p)).collect();
        let whole = mine.len() == all.len() && mine.contains(&Piece::Charts);
        let mut node = Node::Stack {
            on: mine.iter().position(|p| *p == front).unwrap_or(0),
            pieces: mine,
        };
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

    /// `p` as it comes from the tray: the charts with their toolbar, unless
    /// the desk (`on`) has that already.
    pub fn fresh(p: Piece, on: Option<&Node>) -> Node {
        if p == Piece::Charts && on.is_none_or(|n| !n.has(Piece::ChartBar)) {
            return Node::split(false, vec![(0.0, Node::Bar(Piece::ChartBar)), (1.0, Node::one(p))]);
        }
        Node::one(p)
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

    /// Only bars along this whole side, so it sits flush with the window.
    fn bar_along(&self, side: Side) -> bool {
        match self {
            Node::Empty | Node::Stack { .. } => false,
            Node::Bar(_) => true,
            Node::Split { across, parts } if *across == side.across() => {
                let end = if side.first() { parts.first() } else { parts.last() };
                end.is_some_and(|(_, n)| n.bar_along(side))
            }
            Node::Split { parts, .. } => parts.iter().all(|(_, n)| n.bar_along(side)),
        }
    }

    /// The least room it needs across, or down.
    fn least(&self, across: bool, open: f32) -> f32 {
        match self {
            Node::Bar(p) => p.thickness(across, open),
            Node::Empty | Node::Stack { .. } => match across {
                true => MIN_W,
                false => MIN_H,
            },
            Node::Split { across: way, parts } => {
                let each = parts.iter().map(|(_, n)| n.least(across, open));
                if *way == across {
                    let gaps = parts.windows(2).filter(|w| !w[0].1.bars_only() && !w[1].1.bars_only());
                    each.sum::<f32>() + GAP * gaps.count() as f32
                } else {
                    each.fold(0.0, f32::max)
                }
            }
        }
    }

    // -------------------------------------------------------- laying out

    /// Every tile and every seam in `area`, with a gap round the panels.
    pub fn lay(&self, area: Rect) -> (Vec<Tile>, Vec<Seam>) {
        self.lay_open(area, 1.0)
    }

    /// The same with the drawing tools this far out (0: hidden, 1: open).
    pub fn lay_open(&self, area: Rect, open: f32) -> (Vec<Tile>, Vec<Seam>) {
        let inset = |s| if self.bar_along(s) { 0.0 } else { GAP };
        let r = Rect::from_min_max(
            area.min + vec2(inset(Side::Left), inset(Side::Top)),
            area.max - vec2(inset(Side::Right), inset(Side::Bottom)),
        );
        let (mut tiles, mut seams) = (Vec::new(), Vec::new());
        self.lay_in(r, false, open, Vec::new(), &mut tiles, &mut seams);
        (tiles, seams)
    }

    fn lay_in(&self, r: Rect, upright: bool, open: f32, path: Path, tiles: &mut Vec<Tile>, seams: &mut Vec<Seam>) {
        let mut tile = |what| {
            tiles.push(Tile {
                path: path.clone(),
                rect: r,
                what,
            });
        };
        let (across, parts) = match self {
            Node::Empty => return tile(Shown::Empty),
            Node::Bar(p) => return tile(Shown::Bar(*p, upright)),
            Node::Stack { pieces, on } => return tile(Shown::Stack(pieces.clone(), (*on).min(pieces.len() - 1))),
            Node::Split { across, parts } => (*across, parts),
        };
        let fixed = |n: &Node| n.bars_only().then(|| n.least(across, open));
        // No gap beside a bar: it has its own padding.
        let gap = |a: &Node, b: &Node| {
            if fixed(a).is_some() || fixed(b).is_some() {
                0.0
            } else {
                GAP
            }
        };
        let (start, len) = if across {
            (r.left(), r.width())
        } else {
            (r.top(), r.height())
        };
        let gaps: f32 = parts.windows(2).map(|w| gap(&w[0].1, &w[1].1)).sum();
        let bars: f32 = parts.iter().filter_map(|(_, n)| fixed(n)).sum();
        let room = (len - gaps - bars).max(0.0);
        let wants: Vec<(f32, f32)> = parts
            .iter()
            .filter(|(_, n)| fixed(n).is_none())
            .map(|(w, n)| (*w, n.least(across, open)))
            .collect();
        let mut sizes = share_out(room, &wants).into_iter();
        let slice = |a: f32, b: f32| {
            if across {
                Rect::from_min_max(pos2(a, r.top()), pos2(b, r.bottom()))
            } else {
                Rect::from_min_max(pos2(r.left(), a), pos2(r.right(), b))
            }
        };
        let mut x = start;
        // The last panel's place in the split and where it starts, for the
        // seam before the next one (bars between them move along).
        let mut before: Option<(usize, f32, f32)> = None;
        for (k, (_, n)) in parts.iter().enumerate() {
            let size = fixed(n).unwrap_or_else(|| sizes.next().unwrap_or(0.0));
            if k > 0 {
                x += gap(&parts[k - 1].1, n);
            }
            let end = x + size;
            if fixed(n).is_none() {
                if let Some((at, from, to)) = before {
                    // On the gap, or the edge of the bar between the two.
                    let c = if x - to > GAP + 0.5 { x } else { (to + x) / 2.0 };
                    seams.push(Seam {
                        path: path.clone(),
                        at,
                        across,
                        rect: slice(c - GAP / 2.0, c + GAP / 2.0),
                        span: (from, end),
                    });
                }
                before = Some((k, x, end));
            }
            let mut p = path.clone();
            p.push(k);
            n.lay_in(slice(x, end), across, open, p, tiles, seams);
            x = end;
        }
    }

    /// Moves a seam so it sits at `to` (halves and thirds of the room it
    /// divides pull it in, unless `free`). True when it landed on one.
    pub fn slide(&mut self, seam: &Seam, to: f32, free: bool) -> bool {
        let (from, end) = seam.span;
        let len = end - from;
        let least = (if seam.across { MIN_W } else { MIN_H }).min(len * 0.45);
        let mut at = (to - from).clamp(least, len - least) / len;
        let mut caught = false;
        if !free {
            for stop in [1.0 / 4.0, 1.0 / 3.0, 0.5, 2.0 / 3.0, 3.0 / 4.0] {
                if ((at - stop) * len).abs() < 9.0 {
                    at = stop;
                    caught = true;
                }
            }
        }
        let Some(Node::Split { parts, .. }) = self.at_mut(&seam.path) else {
            return false;
        };
        let Some(next) = (seam.at + 1..parts.len()).find(|k| !parts[*k].1.bars_only()) else {
            return false;
        };
        let both = parts[seam.at].0 + parts[next].0;
        parts[seam.at].0 = both * at;
        parts[next].0 = both * (1.0 - at);
        caught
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
            Node::Stack { pieces, on } => {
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
                }) = load.core()
                else {
                    return;
                };
                let (mine, front) = (std::mem::take(mine), *front);
                if let Node::Stack { pieces, on } = n {
                    let at = (*at).min(pieces.len());
                    pieces.splice(at..at, mine);
                    *on = at + front;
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

/// Where `p` would go if let go at `at`: along the desk's edge near the rim,
/// beside a tile near its edges, into it in the middle. `None` off the desk.
pub fn place_at(tree: Option<&Node>, p: Piece, at: Pos2, area: Rect) -> Option<Place> {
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
    let (tiles, _) = tree.lay(area);
    // On tabs there already: one more of them (only the very edge of the
    // desk is still its rim there).
    let tabs = tiles.iter().find(|x| {
        let strip = x.rect.with_max_y(x.rect.top() + STACK_H);
        !p.is_bar() && matches!(&x.what, Shown::Stack(v, _) if v.len() > 1) && strip.contains(at)
    });
    let rim = if tabs.is_some() { 10.0 } else { RIM };
    if let Some((s, d)) = nearest(area, false)
        && d < rim
        && !matches!(tree, Node::Stack { .. } | Node::Empty)
    {
        return Some(Place::Beside(Vec::new(), s));
    }
    if let Some(x) = tabs {
        // Between the two tabs it's held over.
        let k = (at.x - x.rect.left() - TAB_PAD) / (TAB + TAB_GAP);
        return Some(Place::Into(x.path.clone(), k.round().max(0.0) as usize));
    }
    // The panel under the pointer, else the one nearest it (a gap, a bar).
    let tile = tiles
        .iter()
        .filter(|t| !matches!(t.what, Shown::Bar(..)))
        .min_by(|a, b| a.rect.distance_to_pos(at).total_cmp(&b.rect.distance_to_pos(at)))?;
    if tile.what == Shown::Empty && !p.is_bar() {
        return Some(Place::Fill(tile.path.clone()));
    }
    let (side, depth) = nearest(tile.rect, true)?;
    if depth > MIDDLE && !p.is_bar() {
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
        tiles.iter().find_map(|t| match &t.what {
            Shown::Stack(v, _) if v.iter().any(f) => Some(t.path.clone()),
            _ => None,
        })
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

    /// Drops `p` at a point of the desk, as fractions of it.
    fn drop(tree: &mut Option<Node>, p: Piece, x: f32, y: f32) {
        let base = tree.as_ref().and_then(|n| n.without(p));
        let at = area().min + vec2(area().width() * x, area().height() * y);
        let place = place_at(base.as_ref(), p, at, area()).expect("on the desk");
        let mut n = base.unwrap_or(Node::Empty);
        n.put(p, &place);
        *tree = n.tidy(true);
    }

    fn rect_of(tree: &Option<Node>, p: Piece) -> Rect {
        let (tiles, _) = tree.as_ref().unwrap().lay(area());
        let found = tiles.iter().find(|t| match &t.what {
            Shown::Bar(x, _) => *x == p,
            Shown::Stack(v, _) => v.contains(&p),
            Shown::Empty => false,
        });
        found.unwrap_or_else(|| panic!("{p:?} isn't there")).rect
    }

    #[test]
    fn the_first_piece_takes_the_whole_desk() {
        let mut d = None;
        drop(&mut d, Piece::Charts, 0.1, 0.8);
        assert_eq!(rect_of(&d, Piece::Charts), area().shrink(GAP));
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
        for p in [Piece::DrawBar, Piece::RangeBar, WATCH, EDITOR] {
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

    /// Hidden drawing tools leave a strip, and the panels take the rest.
    #[test]
    fn hidden_tools_leave_a_strip() {
        let n = Node::with_usual(Node::with_usual(None, Piece::Charts), Piece::DrawBar).unwrap();
        let wide = |open| {
            let (tiles, _) = n.lay_open(area(), open);
            let r = |p| tiles.iter().find(|x| x.what == Shown::Bar(p, true)).unwrap().rect;
            r(Piece::DrawBar).width()
        };
        assert_eq!((wide(1.0), wide(0.0)), (TOOLBAR_W, FOLDED));
    }

    #[test]
    fn a_tab_goes_between_the_ones_it_is_dropped_on() {
        let n = Node::Stack {
            pieces: vec![AGENT, EDITOR, WATCH],
            on: 0,
        };
        let at = area().min + vec2(GAP + TAB_PAD + TAB + 1.0, GAP + 10.0);
        let place = place_at(Some(&n), Piece::Tab(Tab::Lab), at, area()).unwrap();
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
        drop(&mut d, Piece::ChartBar, 0.5, 0.1);
        let n = d.unwrap();
        assert!(!n.has_panel() && n.clone().tidy(false).is_none());
        assert!(matches!(
            place_at(Some(&n), WATCH, area().center(), area()),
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
                    d = d.and_then(|n: Node| n.without(p));
                    continue;
                }
                drop(&mut d, p, next(100) as f32 / 100.0, next(100) as f32 / 100.0);
                let n = d.as_ref().unwrap();
                assert_eq!(n.pieces().iter().filter(|x| **x == p).count(), 1);
                let (tiles, _) = n.lay(area());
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
