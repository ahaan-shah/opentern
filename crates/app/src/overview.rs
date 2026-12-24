//! The market overview: a heatmap of a whole market (the S&P 500, the
//! NIFTY 500 or the largest coins) that takes the place of the charts and
//! the bottom panel. Tiles are sized by market cap, grouped by sector and
//! coloured by the change over the picked period; a click opens the chart,
//! a sector's name zooms into it, Esc goes back. Data from
//! `opentern_data::overview` (`Request::Overview`).

use crate::analysis::{self, Chart, ChartState, Item, Set};
use crate::app::App;
use crate::claude::cursor::{self, Spot};
use crate::i18n::{nt, tr, trf, trm};
use crate::icons::ph;
use crate::motion::{self, lerp_color, with_alpha};
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets as w;
use egui::{Align, Align2, Color32, CornerRadius, Id, Layout, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use opentern_data::overview::{Board, Market, Member, Period, Sizing};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How often an open map asks for fresh numbers.
const REFRESH: Duration = Duration::from_secs(180);
/// After a failure.
const RETRY: Duration = Duration::from_secs(30);
/// Prices between boards, while the market trades (`Request::OverviewPrices`).
const PRICES: Duration = Duration::from_secs(30);
const HEADER_H: f32 = 44.0;
const SECTOR_H: f32 = 18.0;
/// Space kept for the scrollbar when the map scrolls.
const SCROLL_GAP: f32 = 14.0;

#[derive(Default)]
pub struct Overview {
    pub market: Market,
    pub period: Period,
    /// The sector zoomed into.
    pub sector: Option<String>,
    /// A chart in the heatmap's place (by sector, or a sector's stocks).
    pub chart: Option<Chart>,
    /// The chart was opened from All: Esc goes back there.
    pub from_all: bool,
    pub charts: ChartState,
    /// The charts' data, on what it was built from.
    set: Option<(u64, std::sync::Arc<Set>)>,
    pub boards: HashMap<Market, Board>,
    pub errors: HashMap<Market, String>,
    /// When each market last failed.
    failed: HashMap<Market, Instant>,
    /// The request in flight per market, and when it was sent.
    asked: HashMap<Market, (u64, Instant)>,
    /// The prices request in flight per market, and when each market's
    /// prices were last asked for.
    pricing: HashMap<Market, u64>,
    priced: HashMap<Market, Instant>,
    /// When each market's prices last arrived (a board or a price round):
    /// the header warns when they're old while the market trades.
    got: HashMap<Market, Instant>,
    seq: u64,
    /// Screenshots: the tile to show as hovered (`overview-hover:<ticker>`).
    pub still_hover: Option<String>,
    /// Where last frame drew each tile (symbol id) and sector title, and
    /// the top-bar button (tests click them).
    pub(crate) drawn: std::cell::RefCell<Drawn>,
}

#[derive(Default)]
pub(crate) struct Drawn {
    pub tiles: Vec<(String, Rect)>,
    pub sectors: Vec<(String, Rect)>,
    pub button: Option<Rect>,
}

/// Which market it shows, and how.
#[derive(Clone)]
pub(crate) struct Shown {
    market: Market,
    period: Period,
    sector: Option<String>,
    chart: Option<Chart>,
    from_all: bool,
}

impl Overview {
    pub(crate) fn shown(&self) -> Shown {
        Shown {
            market: self.market,
            period: self.period,
            sector: self.sector.clone(),
            chart: self.chart,
            from_all: self.from_all,
        }
    }

    pub(crate) fn show(&mut self, s: Shown) {
        (self.market, self.period, self.sector) = (s.market, s.period, s.sector);
        (self.chart, self.from_all) = (s.chart, s.from_all);
    }

    pub fn load(store: &opentern_core::Store) -> Overview {
        let v: serde_json::Value = store
            .value("overview")
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Overview {
            market: v["market"].as_str().and_then(Market::from_key).unwrap_or_default(),
            period: v["period"].as_str().and_then(Period::from_label).unwrap_or_default(),
            chart: v["chart"]
                .as_str()
                .and_then(Chart::from_key)
                .filter(|c| *c != Chart::Map),
            ..Default::default()
        }
    }

    fn json(&self) -> String {
        serde_json::json!({
            "market": self.market.key(),
            "period": self.period.label(),
            "chart": self.chart.map(Chart::key),
        })
        .to_string()
    }

    pub fn loading(&self, m: Market) -> bool {
        self.asked.contains_key(&m)
    }
}

/// How far the colour scale reaches per period (± this % is full colour).
pub fn scale(p: Period) -> f64 {
    match p {
        Period::Day => 3.0,
        Period::Week => 6.0,
        Period::Month => 10.0,
        Period::Quarter => 20.0,
        Period::HalfYear => 25.0,
        Period::Ytd | Period::Year => 30.0,
    }
}

/// A tile's colour: the neutral tile for no change, then the up or down
/// colour, stronger the bigger the move. Dark themes go from a dark shade of
/// it to full colour, light ones from pale to deep (`light_fill`); never a
/// blend with grey, which left small moves a dusty teal and maroon.
pub fn fill(t: &Theme, change: f64, period: Period) -> Color32 {
    fill_from(t, change, period, 0.0)
}

/// The same for a bar or a bubble, alone on the page: on a light one the
/// palest shades would hardly show.
pub fn fill_alone(t: &Theme, change: f64, period: Period) -> Color32 {
    fill_from(t, change, period, 0.3)
}

fn fill_from(t: &Theme, change: f64, period: Period, least: f32) -> Color32 {
    if !change.is_finite() || change.abs() < 0.005 {
        return if t.dark {
            lerp_color(t.card, t.border, 0.85)
        } else {
            lerp_color(t.border, t.text3, least)
        };
    }
    let size = (change.abs() / scale(period)).min(1.0);
    let c = if change > 0.0 { t.up() } else { t.down() };
    if !t.dark {
        return light_fill(c, least + (1.0 - least) * size.powf(0.85) as f32);
    }
    let full = vivid(c);
    let soft = lerp_color(Color32::from_rgb(8, 10, 14), full, 0.46);
    lerp_color(soft, full, size.powf(0.75) as f32)
}

/// Light themes: `c`'s hue from pale (no move) to deep (`k` = 1), in even
/// steps of lightness, so a move twice as big looks it.
pub(crate) fn light_fill(c: Color32, k: f32) -> Color32 {
    // Lightness and chroma at no move, a third, two thirds and full.
    const COOL: [(f32, f32); 4] = [(0.950, 0.045), (0.800, 0.130), (0.620, 0.150), (0.440, 0.115)];
    const WARM: [(f32, f32); 4] = [(0.945, 0.032), (0.800, 0.115), (0.625, 0.195), (0.450, 0.170)];
    let hue = match oklch_of(c).2 {
        // Teals and limes lean to green, as in `vivid`.
        h if (120.0..200.0).contains(&h) => 155.0 + (h - 155.0) * 0.15,
        h => h,
    };
    let stops = if (100.0..290.0).contains(&hue) { COOL } else { WARM };
    let x = k.clamp(0.0, 1.0) * 3.0;
    let i = (x as usize).min(2);
    let ((l0, c0), (l1, c1)) = (stops[i], stops[i + 1]);
    let f = x - i as f32;
    oklch(l0 + (l1 - l0) * f, c0 + (c1 - c0) * f, hue)
}

/// One channel in linear light.
fn to_lin(x: u8) -> f32 {
    let x = x as f32 / 255.0;
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

/// A colour's lightness, chroma and hue (OKLCH, where even steps look even).
fn oklch_of(c: Color32) -> (f32, f32, f32) {
    let [r, g, b] = [c.r(), c.g(), c.b()].map(to_lin);
    let l = (0.41222146 * r + 0.53633255 * g + 0.051445995 * b).cbrt();
    let m = (0.2119035 * r + 0.6806995 * g + 0.10739696 * b).cbrt();
    let s = (0.08830246 * r + 0.28171885 * g + 0.6299787 * b).cbrt();
    let a = 1.9779985 * l - 2.4285922 * m + 0.4505937 * s;
    let bb = 0.025904037 * l + 0.78277177 * m - 0.80867577 * s;
    (
        0.21045426 * l + 0.7936178 * m - 0.004072047 * s,
        a.hypot(bb),
        bb.atan2(a).to_degrees().rem_euclid(360.0),
    )
}

/// The colour, with less chroma where a screen can't show that much.
fn oklch(l: f32, c: f32, h: f32) -> Color32 {
    let rgb = |c: f32| {
        let (a, b) = (c * h.to_radians().cos(), c * h.to_radians().sin());
        let l_ = (l + 0.39633778 * a + 0.21580376 * b).powi(3);
        let m_ = (l - 0.105561346 * a - 0.06385417 * b).powi(3);
        let s_ = (l - 0.08948418 * a - 1.2914855 * b).powi(3);
        [
            4.0767417 * l_ - 3.3077116 * m_ + 0.23096994 * s_,
            -1.268438 * l_ + 2.6097574 * m_ - 0.34131938 * s_,
            -0.0041960863 * l_ - 0.7034186 * m_ + 1.7076147 * s_,
        ]
    };
    let mut c = c;
    while c > 0.0 && rgb(c).iter().any(|x| !(-0.001..=1.001).contains(x)) {
        c -= 0.004;
    }
    let [r, g, b] = rgb(c.max(0.0)).map(|x| {
        let x = x.clamp(0.0, 1.0);
        let x = if x <= 0.0031308 {
            x * 12.92
        } else {
            1.055 * x.powf(1.0 / 2.4) - 0.055
        };
        (x * 255.0).round() as u8
    });
    Color32::from_rgb(r, g, b)
}

/// How bright a tile may get while white text still reads on it.
const TILE_LUMA: f32 = 152.0;

fn luma(c: Color32) -> f32 {
    0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32
}

/// A theme's up or down colour at full strength, for a surface as big as a
/// tile: candles are thin, so their teals and pastels look washed out there.
fn vivid(c: Color32) -> Color32 {
    // Hue, saturation and value of the colour as it's seen (egui's own
    // conversion goes through linear light, where a teal is fully saturated).
    let [r, g, b] = [c.r(), c.g(), c.b()].map(|x| x as f32 / 255.0);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let d = (hi - lo).max(1e-6);
    let sextant = if hi == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if hi == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    // Teals and limes lean to green: dark, they'd be petrol and olive.
    let hue = match sextant * 60.0 {
        h if (150.0..190.0).contains(&h) => 150.0 + (h - 150.0) * 0.28,
        h if (70.0..150.0).contains(&h) => 150.0 + (h - 150.0) * 0.5,
        h => h,
    };
    let sat = (d / hi.max(1e-6) * 1.08).clamp(0.70, 0.92);
    let val = hi.clamp(0.70, 0.97);
    let part = |n: f32| {
        let k = (n + hue / 60.0) % 6.0;
        ((val - val * sat * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u8
    };
    let full = Color32::from_rgb(part(5.0), part(3.0), part(1.0));
    lerp_color(Color32::BLACK, full, (TILE_LUMA / luma(full)).min(1.0))
}

/// What's written on a tile: white on dark fills; on light ones a very dark
/// shade of the tile's own colour.
pub fn ink(t: &Theme, fill: Color32) -> Color32 {
    if t.dark {
        return if luma(fill) > 200.0 { t.text } else { Color32::WHITE };
    }
    let (l, c, h) = oklch_of(fill);
    if l > 0.655 {
        oklch(0.27, c.min(0.07), h)
    } else {
        Color32::WHITE
    }
}

/// A letter disc (its wash and letter) on a tile of a light theme: a shade
/// of the tile, so only real logos bring in other colours.
fn disc(t: &Theme, fill: Color32, ink: Color32) -> Option<(Color32, Color32)> {
    if t.dark {
        return None;
    }
    Some(if ink == Color32::WHITE {
        (lerp_color(fill, Color32::WHITE, 0.20), ink)
    } else {
        let hue = oklch_of(fill).2;
        (lerp_color(fill, Color32::WHITE, 0.62), oklch(0.42, 0.10, hue))
    })
}

/// What a tile shows: the coin, not the pair.
pub fn short(m: &Member) -> String {
    opentern_data::asset::coin(&m.symbol).unwrap_or_else(|| m.symbol.ticker().to_string())
}

/// A market cap or volume in the market's style (Settings → General).
pub fn money(v: f64, currency: &str, market: Market) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    let sign = match currency {
        "INR" => "₹",
        "USD" => "$",
        _ => "",
    };
    let n = crate::format::big(v, market);
    // Crores read with a space: ₹9,04,393 Cr.
    let n = match n.strip_suffix("Cr") {
        Some(x) => format!("{x} Cr"),
        None => n,
    };
    format!("{sign}{n}")
}

fn price(v: f64) -> String {
    let d = if v >= 1.0 {
        2
    } else if v >= 0.01 {
        4
    } else {
        8
    };
    crate::format::grouped(v, d)
}

/// Least room a sector needs for its name over its tiles.
const SECTOR_MIN_W: f32 = 64.0;
const SECTOR_MIN_H: f32 = SECTOR_H + 24.0;

/// Where each sector goes (relative to the map's top left) for a view
/// `w` × `view_h`, and the map's full height. The map fills the view as
/// always; sectors too small there for their name move to a strip below
/// it (scrolled to), laid out the same way.
pub fn plan(weights: &[f64], w: f32, view_h: f32) -> (Vec<Rect>, f32) {
    let fits = |r: &Rect| r.width() - 3.0 >= SECTOR_MIN_W && r.height() - 3.0 >= SECTOR_MIN_H;
    let view = Rect::from_min_size(Pos2::ZERO, vec2(w, view_h));
    // Biggest first: drop the smallest until the rest all fit.
    let mut n = weights.len();
    let mut main = crate::indices::squarify(&weights[..n], view);
    while n > 1 && !main.iter().all(fits) {
        n -= 1;
        main = crate::indices::squarify(&weights[..n], view);
    }
    let rest = &weights[n..];
    if rest.is_empty() {
        return (main, view_h);
    }
    let mut h = (view_h * 0.25).max(SECTOR_MIN_H * 2.0);
    let strip = |h: f32| crate::indices::squarify(rest, Rect::from_min_size(pos2(0.0, view_h), vec2(w, h)));
    let mut below = strip(h);
    while h < view_h * 2.0 && !below.iter().all(fits) {
        h *= 1.1;
        below = strip(h);
    }
    main.extend(below);
    (main, view_h + h)
}

/// A sector: its name, total size, and members with their sizes.
pub type Group<'a> = (String, f64, Vec<(&'a Member, f64)>);

/// Members grouped by sector, biggest sector first; each sector's
/// members biggest first. Weights are what tiles are sized by.
pub fn sectors<'a>(b: &'a Board, only: Option<&str>) -> Vec<Group<'a>> {
    let weight = |m: &Member| match b.sizing {
        Sizing::Equal => 1.0,
        _ if m.cap.is_finite() && m.cap > 0.0 => m.cap,
        _ => 0.0,
    };
    let mut groups: Vec<Group> = Vec::new();
    for m in &b.members {
        if only.is_some_and(|s| s != m.sector) {
            continue;
        }
        let wt = weight(m);
        if wt <= 0.0 {
            continue;
        }
        match groups.iter_mut().find(|g| g.0 == m.sector) {
            Some(g) => {
                g.1 += wt;
                g.2.push((m, wt));
            }
            None => groups.push((m.sector.clone(), wt, vec![(m, wt)])),
        }
    }
    for g in &mut groups {
        g.2.sort_by(|a, b| b.1.total_cmp(&a.1));
    }
    groups.sort_by(|a, b| b.1.total_cmp(&a.1));
    groups
}

/// A sector's change over a period. Sized by market cap, it's how much
/// the members' total cap moved: each member weighted by its cap at the
/// start of the period (today's ÷ (1 + its change)), not today's, which
/// would count the winners for more than they were worth then. Otherwise
/// (equal or volume sizing) the plain weighted average.
pub fn weighted(members: &[(&Member, f64)], p: Period, sizing: Sizing) -> f64 {
    let (mut s, mut w) = (0.0, 0.0);
    for (m, wt) in members {
        let c = m.change(p);
        if !c.is_finite() || c <= -100.0 {
            continue;
        }
        let wt = if sizing == Sizing::MarketCap {
            wt / (1.0 + c / 100.0)
        } else {
            *wt
        };
        s += c * wt;
        w += wt;
    }
    if w > 0.0 { s / w } else { f64::NAN }
}

/// The overview's top-bar button.
pub fn button(ui: &mut Ui, t: &Theme, active: bool, keys: &crate::keys::Keymap) -> egui::Response {
    w::bar_toggle(
        ui,
        t,
        Some(ph::PRESENTATION_CHART),
        "",
        &keys.tip(tr("Overview"), crate::keys::Action::Overview),
        active,
    )
}

/// A button with the overview's little treemap. While `active` (the
/// heatmap is showing) it keeps its hover wash, like `w::bar_toggle`.
pub fn map_button(ui: &mut Ui, t: &Theme, active: bool, size: f32, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let hover = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::MICRO);
    let wash = hover.max(motion::toggle(ui.ctx(), resp.id.with("held"), active, motion::MICRO));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(7), with_alpha(t.hover_wash(), wash));
        let c = if active {
            t.accent
        } else {
            lerp_color(t.text2, t.text, hover.max(0.35))
        };
        // The size and weight of the Phosphor icons beside it (13 pt).
        let r = Rect::from_center_size(rect.center(), vec2(11.0, 11.0));
        let s = Stroke::new(1.0, c);
        p.rect_stroke(r, CornerRadius::same(1), s, egui::StrokeKind::Middle);
        let x = r.left() + r.width() * 0.55;
        p.vline(x, r.y_range(), s);
        p.hline(x..=r.right(), r.top() + r.height() * 0.48, s);
        p.hline(r.left()..=x, r.top() + r.height() * 0.62, s);
        let x2 = x + (r.right() - x) * 0.5;
        p.vline(x2, (r.top() + r.height() * 0.48)..=r.bottom(), s);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(tip)
}

impl App {
    pub(crate) fn overview_open(&self) -> bool {
        self.layout.overview && self.settings.is_none()
    }

    pub(crate) fn set_overview(&mut self, open: bool) {
        self.layout.overview = open;
        if open {
            self.settings = None;
            self.overview_fetch(self.overview.market);
        }
    }

    pub(crate) fn save_overview(&mut self) {
        self.save_value("overview", &self.overview.json());
    }

    /// Asks for a market's board unless one is on its way.
    pub(crate) fn overview_fetch(&mut self, m: Market) {
        if self
            .overview
            .asked
            .get(&m)
            .is_some_and(|(_, at)| at.elapsed() < Duration::from_secs(90))
        {
            return;
        }
        self.overview.seq += 1;
        let seq = self.overview.seq;
        self.overview.asked.insert(m, (seq, Instant::now()));
        self.hub.send(opentern_data::Request::Overview { seq, market: m });
    }

    /// A quote for `id` (the watchlist's feed, or a chart's newest bar)
    /// reaches every other place that shows that symbol's price: the
    /// market overview's tiles and the hotlist. One price per symbol at
    /// any moment, whichever fetch brought it.
    pub(crate) fn spread_quote(&mut self, id: &str, last: f64, prev: f64) {
        self.boards_quote(id, last, prev);
        self.hot_quote(id, last, prev);
    }

    fn boards_quote(&mut self, id: &str, last: f64, prev: f64) {
        if !(last.is_finite() && last > 0.0) {
            return;
        }
        let key = match id.strip_prefix("BINANCE:") {
            Some(pair) => pair.to_string(),
            None => opentern_data::yahoo::ticker(id),
        };
        for b in self.overview.boards.values_mut() {
            b.quote(&key, last, prev);
        }
    }

    fn hot_quote(&mut self, id: &str, last: f64, prev: f64) {
        if !(last.is_finite() && last > 0.0) {
            return;
        }
        for rows in self.lists.hot_rows() {
            for r in rows.iter_mut().filter(|r| r.symbol.id == id) {
                r.last = last;
                // Crypto hotlists rank by Binance's rolling 24 hours, not
                // the day's change: only the price is shared there.
                if !id.starts_with("BINANCE:") && prev.is_finite() && prev > 0.0 {
                    r.change_pct = (last / prev - 1.0) * 100.0;
                }
            }
        }
    }

    /// After the overview fetched a market's prices: symbols the quote feed
    /// covers show the feed's price (the price table is theirs); the rest
    /// go into the table and on to the hotlist, so a stock only on the map
    /// and in the hotlist still shows one price.
    pub(crate) fn share_board(&mut self, market: Market) {
        let Some(b) = self.overview.boards.get(&market) else {
            return;
        };
        let (mut feed, mut fetched) = (Vec::new(), Vec::new());
        for m in &b.members {
            let id = &m.symbol.id;
            if self.follow.has(id) {
                if let Some((last, prev)) = self.quote(id) {
                    feed.push((m.key.clone(), last, prev));
                }
            } else {
                let prev = m.price / (1.0 + m.change(Period::Day) / 100.0);
                if m.price > 0.0 && prev.is_finite() && prev > 0.0 {
                    fetched.push((id.clone(), m.price, prev));
                }
            }
        }
        if let Some(b) = self.overview.boards.get_mut(&market) {
            for (key, last, prev) in feed {
                b.quote(&key, last, prev);
            }
        }
        for (id, last, prev) in fetched {
            self.hot_quote(&id, last, prev);
            self.quote_at.insert(id.clone(), Instant::now());
            self.quotes.insert(id, (last, prev));
        }
    }

    /// The same for a newly fetched hotlist. Crypto rows' change is their
    /// exchange's rolling 24 hours, so only their price goes in, against
    /// the day's base the table already has.
    pub(crate) fn share_hotlist(&mut self, list: crate::side::HotList) {
        let Some(Ok(rows)) = self.lists.hot(list) else { return };
        let (mut feed, mut fetched) = (Vec::new(), Vec::new());
        for r in rows {
            let id = &r.symbol.id;
            let known = self.quote(id);
            if self.follow.has(id) {
                if let Some((last, prev)) = known {
                    feed.push((id.clone(), last, prev));
                }
            } else if r.symbol.kind == opentern_core::AssetKind::Crypto {
                if let Some((_, prev)) = known {
                    fetched.push((id.clone(), r.last, prev));
                }
            } else {
                let prev = r.last / (1.0 + r.change_pct / 100.0);
                if r.last > 0.0 && prev.is_finite() && prev > 0.0 {
                    fetched.push((id.clone(), r.last, prev));
                }
            }
        }
        for (id, last, prev) in feed {
            self.hot_quote(&id, last, prev);
        }
        for (id, last, prev) in fetched {
            self.boards_quote(&id, last, prev);
            self.quote_at.insert(id.clone(), Instant::now());
            self.quotes.insert(id, (last, prev));
        }
    }

    /// Newer prices for a market's tiles. A failure waits for the next
    /// round (the board's own refresh reports errors).
    pub(crate) fn overview_prices(
        &mut self,
        seq: u64,
        market: Market,
        result: Result<HashMap<String, opentern_data::overview::Price>, String>,
    ) {
        if self.overview.pricing.get(&market) != Some(&seq) {
            return;
        }
        self.overview.pricing.remove(&market);
        if let (Ok(prices), Some(b)) = (result, self.overview.boards.get_mut(&market)) {
            b.reprice(&prices);
            self.overview.got.insert(market, Instant::now());
            self.share_board(market);
        }
    }

    pub(crate) fn overview_event(&mut self, seq: u64, market: Market, result: Result<Board, String>) {
        if self.overview.asked.get(&market).is_none_or(|(s, _)| *s != seq) {
            return;
        }
        self.overview.asked.remove(&market);
        match result {
            Ok(b) => {
                self.overview.errors.remove(&market);
                self.overview.boards.insert(market, b);
                self.overview.priced.insert(market, Instant::now());
                self.overview.got.insert(market, Instant::now());
                // Prices asked before this board are older than it.
                self.overview.pricing.remove(&market);
                self.share_board(market);
            }
            Err(e) => {
                self.overview.errors.insert(market, e);
                self.overview.failed.insert(market, Instant::now());
            }
        }
    }

    /// Fresh numbers while the map shows. Every frame.
    pub(crate) fn poll_overview(&mut self, ctx: &egui::Context) {
        if !self.overview_shows() {
            return;
        }
        let m = self.overview.market;
        let now = jiff::Timestamp::now().as_millisecond();
        // A board is rebuilt every few minutes while the market trades, and
        // once after it closes; a closed market's numbers can't change
        // (checked again each minute, so the open is noticed).
        let fresh_for = self.overview.boards.get(&m).map_or(Duration::ZERO, |b| {
            if trading(m, now) || traded_since(m, b.at, now) {
                REFRESH.saturating_sub(Duration::from_millis((now - b.at).max(0) as u64))
            } else {
                Duration::from_secs(60)
            }
        });
        let retry_in = self
            .overview
            .failed
            .get(&m)
            .map_or(Duration::ZERO, |at| RETRY.saturating_sub(at.elapsed()));
        let left = fresh_for.max(retry_in);
        if left.is_zero() && !self.overview.loading(m) {
            self.overview_fetch(m);
        }
        // Prices in between, while the market trades; overnight only the
        // hover card's, at half the pace.
        let mut next = left;
        let night = m == Market::Us && opentern_core::calendar::us_night(now);
        let every = if night { PRICES * 2 } else { PRICES };
        if (trading(m, now) || night)
            && !self.overview.loading(m)
            && let Some(b) = self.overview.boards.get(&m)
        {
            let wait = self
                .overview
                .priced
                .get(&m)
                .map_or(Duration::ZERO, |at| every.saturating_sub(at.elapsed()));
            if wait.is_zero() && !self.overview.pricing.contains_key(&m) {
                let keys: Vec<String> = b
                    .members
                    .iter()
                    .filter(|x| !x.key.is_empty())
                    .map(|x| x.key.clone())
                    .collect();
                self.overview.priced.insert(m, Instant::now());
                if !keys.is_empty() {
                    self.overview.seq += 1;
                    let seq = self.overview.seq;
                    self.overview.pricing.insert(m, seq);
                    self.hub
                        .send(opentern_data::Request::OverviewPrices { seq, market: m, keys });
                }
            }
            next = next.min(wait.max(Duration::from_secs(1)));
        }
        ctx.request_repaint_after(next.max(Duration::from_secs(1)));
    }

    /// The page, in the chart area.
    pub(crate) fn overview_page(&mut self, ui: &mut Ui, t: &Theme) {
        let area = ui.max_rect();
        ui.painter().rect_filled(area, 0, t.bg);
        let head = Rect::from_min_size(area.min, vec2(area.width(), HEADER_H));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(
                    head.shrink2(vec2(10.0, 0.0))
                        .with_max_x(head.right() - 10.0 - self.desks.corner),
                )
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.set_clip_rect(head.intersect(ui.clip_rect()));
        self.overview_header(&mut child, t);
        let map = Rect::from_min_max(pos2(area.left() + 8.0, head.bottom()), area.max - vec2(8.0, 8.0));
        if map.width() < 40.0 || map.height() < 40.0 {
            return;
        }
        let m = self.overview.market;
        let Some(board) = self.overview.boards.get(&m).cloned() else {
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(map));
            c.add_space((map.height() * 0.35).max(0.0));
            match self.overview.errors.get(&m).cloned() {
                Some(e) if !self.overview.loading(m) => {
                    w::empty_state(&mut c, t, ph::CLOUD_SLASH, &trm(&e));
                    c.vertical_centered(|ui| {
                        if w::secondary(ui, tr("Try again")).clicked() {
                            self.overview.errors.remove(&m);
                            self.overview.failed.remove(&m);
                            self.overview_fetch(m);
                        }
                    });
                }
                _ => {
                    c.vertical_centered(|ui| ui.add(egui::Spinner::new().size(22.0).color(t.text3)));
                }
            }
            return;
        };
        if let Some(chart) = self.overview.chart {
            let set = self.market_set(&board);
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(map.shrink2(vec2(4.0, 0.0))));
            c.set_clip_rect(map.intersect(ui.clip_rect()));
            let period = self.overview.period;
            match analysis::show(&mut c, t, &set, chart, period, &mut self.overview.charts) {
                Some(analysis::Out::Chart(c)) => {
                    self.overview.chart = Some(c);
                    self.overview.from_all = true;
                    self.save_overview();
                }
                Some(analysis::Out::Open(key)) => match board.members.iter().find(|m| m.symbol.id == key) {
                    Some(m) if self.overview.sector.is_some() => self.open_on_chart(m.symbol.clone()),
                    _ => self.overview.sector = Some(key),
                },
                None => {}
            }
        } else if let Some(click) = self.heat_map_scrolled(ui, t, &board, map, &self.overview_spec(), m.key()) {
            match click {
                Click::Tile(sym) => self.open_on_chart(sym),
                Click::Sector(s) => self.overview.sector = Some(s),
            }
        }
        // Esc: out of a sector, then out of the overview.
        if self.modal.is_none()
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
            && self.overview.sector.take().is_none()
        {
            // A chart opened from All goes back to All; else out.
            if self.overview.from_all && self.overview.chart.is_some_and(|c| c != Chart::All) {
                self.overview.chart = Some(Chart::All);
                self.overview.from_all = false;
                self.save_overview();
            } else {
                self.set_overview(false);
            }
        }
    }

    fn overview_header(&mut self, ui: &mut Ui, t: &Theme) {
        // Its name where there's no room for more.
        let short = |m| match m {
            Market::Us => "NYSE",
            Market::India => "NSE",
            Market::Crypto => tr("Crypto"),
        };
        ui.spacing_mut().item_spacing.x = 4.0;
        let mut market = self.overview.market;
        let widest = w::widest(
            ui,
            egui::TextStyle::Body.resolve(ui.style()),
            Market::ALL.iter().map(|m| tr(m.label())),
        );
        let widest = (widest + 34.0).max(110.0);
        // The period buttons keep their room and the picker gives way; in a
        // small tile they fold into a dropdown, and in the smallest
        // everything does.
        let chips: f32 = Period::ALL
            .iter()
            .map(|p| w::widest(ui, theme::medium(13.0), [tr(p.label())]).max(14.0) + 20.0)
            .sum();
        let inner = ui.max_rect().width();
        let folds = inner < widest + chips + 212.0;
        let slim = inner < widest + 260.0;
        let label = if slim { short(market) } else { tr(market.label()) };
        let markets = Market::ALL.map(|m| (m, tr(m.label())));
        let combo = if slim {
            crate::shell::small_menu(ui, t, label, &mut market, &markets).response
        } else {
            w::combo("overview-market")
                .selected_text(label)
                .width(widest)
                .show_ui(ui, |ui| {
                    for (m, name) in markets {
                        w::option_value(ui, &mut market, m, name);
                    }
                })
                .response
        };
        cursor::mark(ui, Spot::OverMarket, combo.rect);
        if market != self.overview.market {
            self.overview.market = market;
            self.overview.sector = None;
            self.save_overview();
            if !self.overview.boards.contains_key(&market) {
                self.overview_fetch(market);
            }
        }
        ui.add_space(6.0);
        let narrow = ui.max_rect().width() < 700.0;
        if !narrow {
            ui.label(
                egui::RichText::new(self.overview.market.universe())
                    .font(theme::medium(12.5))
                    .color(t.text3),
            );
            ui.add_space(2.0);
        }
        if !slim {
            w::vdivider(ui, t);
        }
        // Stocks here have no valuation numbers.
        let offered = [
            Chart::All,
            Chart::Performance,
            Chart::Ranking,
            Chart::Returns,
            Chart::Rotation,
            Chart::Correlation,
            Chart::Contribution,
        ];
        let picked = if slim {
            let icon = match self.overview.chart {
                None => ph::SQUARES_FOUR,
                Some(_) => ph::CHART_BAR,
            };
            let views: Vec<(Option<Chart>, &str)> = std::iter::once((None, tr("Heatmap")))
                .chain(offered.iter().map(|c| (Some(*c), tr(c.name()))))
                .collect();
            let r = crate::shell::small_menu(ui, t, icon, &mut self.overview.chart, &views);
            cursor::mark(ui, Spot::OverMap, r.response.rect);
            cursor::mark(ui, Spot::OverChart, r.response.rect);
            r.inner
        } else {
            // The heatmap, or a chart in its place.
            let map = map_button(ui, t, self.overview.chart.is_none(), 30.0, tr("Heatmap"));
            cursor::mark(ui, Spot::OverMap, map.rect);
            let back = map.clicked() && self.overview.chart.take().is_some();
            let room = ui.available_width() - if folds { 110.0 } else { chips + 64.0 };
            // A narrower picker rather than no colour key on the right.
            let keyed = room - LEGEND_ROOM;
            let room = if self.overview.chart.is_none() && !folds && keyed >= 140.0 {
                keyed
            } else {
                room
            };
            let left = ui.cursor().min;
            let picked = analysis::picker(ui, t, "overview-chart", &mut self.overview.chart, &offered, room);
            let at = Rect::from_min_max(left, pos2(ui.min_rect().right(), ui.max_rect().bottom()));
            cursor::mark(ui, Spot::OverChart, at.shrink2(vec2(0.0, 8.0)));
            picked || back
        };
        if picked {
            self.overview.from_all = false;
            self.save_overview();
        }
        if !slim {
            w::vdivider(ui, t);
        }
        let chart = self.overview.chart;
        let changed = if folds {
            analysis::periods_folded(ui, t, &mut self.overview.period, chart)
        } else {
            analysis::periods(ui, t, &mut self.overview.period, chart)
        };
        if changed {
            self.save_overview();
        }
        if let Some(s) = self.overview.sector.clone() {
            w::vdivider(ui, t);
            let label = format!("{s}  {}", ph::X);
            let back = w::bar_button(ui, t, None, &label, tr("All sectors (Esc)"), false);
            cursor::mark(ui, Spot::OverBack, back.rect);
            if back.clicked() {
                self.overview.sector = None;
            }
        }
        // The legend on the right, while there's room.
        let room = ui.available_width();
        let m = self.overview.market;
        let busy = self.overview.loading(m) && self.overview.boards.contains_key(&m);
        let error = self.overview.errors.get(&m).map(|e| trm(e).into_owned());
        let board = self.overview.boards.get(&m);
        let now = jiff::Timestamp::now().as_millisecond();
        // Prices refresh every 30 s while the market trades; five minutes
        // without any is worth a word.
        let stale = self
            .overview
            .got
            .get(&m)
            .map(|at| at.elapsed())
            .filter(|d| *d >= crate::chart::STALE_AFTER && trading(m, now) && board.is_some());
        let extended = (m == Market::Us)
            .then(|| opentern_core::calendar::us_extended(jiff::Timestamp::now().as_millisecond()))
            .flatten();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if room > LEGEND_ROOM && !slim {
                legend(ui, t, self.overview.period, board);
            }
            if let Some(e) = extended.filter(|_| room > 330.0) {
                ui.add_space(6.0);
                extended_chip(ui, t, e);
            }
            let old = stale.map(|d| trf!("No new prices for {}", crate::format::span(d)));
            let warning = match (error.filter(|_| board.is_some()), old) {
                (Some(e), Some(o)) => Some(format!("{e}\n{o}")),
                (e, o) => e.or(o),
            };
            if busy {
                ui.add(egui::Spinner::new().size(13.0).color(t.text3));
            } else if let Some(w) = warning {
                ui.label(
                    egui::RichText::new(ph::WARNING_CIRCLE)
                        .font(theme::regular(14.0))
                        .color(t.warn),
                )
                .tip(w);
            }
        });
    }

    /// The market (or the sector zoomed into) for the charts: by sector,
    /// or the sector's stocks. Built again when the board, its prices or
    /// the zoom change.
    pub(crate) fn market_set(&mut self, board: &Board) -> std::sync::Arc<Set> {
        use std::hash::{Hash, Hasher};
        let only = self.overview.sector.clone();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (board.market.key(), &only, board.at, board.members.len()).hash(&mut h);
        for m in &board.members {
            m.price.to_bits().hash(&mut h);
        }
        let key = h.finish();
        if let Some((k, s)) = &self.overview.set
            && *k == key
        {
            return s.clone();
        }
        let set = std::sync::Arc::new(set_of(board, only.as_deref()));
        self.overview.set = Some((key, set.clone()));
        set
    }

    /// The map in `map`, scrolling down to the sectors too small for it.
    pub(crate) fn heat_map_scrolled(
        &self,
        ui: &mut Ui,
        t: &Theme,
        board: &Board,
        map: Rect,
        spec: &MapSpec,
        salt: &str,
    ) -> Option<Click> {
        let view_h = map.height();
        let full = if spec.only.is_none() {
            let weights: Vec<f64> = sectors(board, None).iter().map(|g| g.1).collect();
            let (_, h) = plan(&weights, map.width(), view_h);
            if h > view_h {
                plan(&weights, map.width() - SCROLL_GAP, view_h).1
            } else {
                h
            }
        } else {
            view_h
        };
        if full <= view_h {
            return self.heat_map(ui, t, board, map, view_h, spec);
        }
        // Sectors that didn't fit sit below: scroll down to them.
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(map));
        c.set_clip_rect(map.intersect(ui.clip_rect()));
        c.style_mut().spacing.scroll = egui::style::ScrollStyle::floating();
        theme::quieten(&mut c.style_mut().spacing.scroll, theme::scroll_shown(ui.ctx()));
        egui::ScrollArea::vertical()
            .id_salt((spec.id, salt))
            .scroll_source(egui::scroll_area::ScrollSource::MOUSE_WHEEL | egui::scroll_area::ScrollSource::SCROLL_BAR)
            .auto_shrink([false, false])
            .show(&mut c, |ui| {
                // Room on the right for the scrollbar, clear of the tiles.
                let w = ui.available_width().min(map.width()) - SCROLL_GAP;
                let (r, _) = ui.allocate_exact_size(vec2(w, full), Sense::hover());
                self.heat_map(ui, t, board, r, view_h, spec)
            })
            .inner
    }

    fn overview_spec(&self) -> MapSpec<'_> {
        MapSpec {
            id: "overview-map",
            period: self.overview.period,
            only: self.overview.sector.as_deref(),
            still_hover: self.overview.still_hover.as_deref(),
            sector_change: None,
            weights: None,
            drawn: Some(&self.overview.drawn),
        }
    }

    /// The map. Returns what was clicked.
    pub(crate) fn heat_map(
        &self,
        ui: &mut Ui,
        t: &Theme,
        board: &Board,
        area: Rect,
        view_h: f32,
        spec: &MapSpec,
    ) -> Option<Click> {
        let resp = ui.interact(area, Id::new(spec.id), Sense::click());
        // What shows of the map (it may scroll).
        let seen = area.intersect(ui.clip_rect());
        let hover = resp.hover_pos();
        let p = ui.painter_at(area);
        let period = spec.period;
        let only = spec.only;
        let groups = sectors(board, only);
        let mut click = None;
        let mut hot: Option<(&Member, Rect, Color32)> = None;
        let scratch = std::cell::RefCell::new(Drawn::default());
        let mut drawn = spec.drawn.unwrap_or(&scratch).borrow_mut();
        drawn.tiles.clear();
        drawn.sectors.clear();
        if groups.is_empty() {
            return None;
        }
        let weights: Vec<f64> = groups.iter().map(|g| g.1).collect();
        let gap = 3.0;
        let rects: Vec<Rect> = if only.is_some() {
            crate::indices::squarify(&weights, area)
        } else {
            plan(&weights, area.width(), view_h)
                .0
                .into_iter()
                .map(|r| r.translate(area.min.to_vec2()))
                .collect()
        };
        for ((name, _, members), r) in groups.iter().zip(rects) {
            let r = r.shrink(gap / 2.0);
            if r.width() < 2.0 || r.height() < 2.0 {
                continue;
            }
            // The sector's name across its top: a click zooms in.
            let titled = r.height() > SECTOR_H + 14.0 && r.width() > 36.0 && only.is_none();
            let body = if titled {
                let bar = Rect::from_min_size(r.min, vec2(r.width(), SECTOR_H));
                drawn.sectors.push((name.clone(), bar));
                cursor::mark(ui, Spot::sector(name), bar);
                let hovered = hover.is_some_and(|h| bar.contains(h));
                let font = theme::medium(11.5);
                let ch = match spec.sector_change.and_then(|c| c.get(name)) {
                    Some(c) => c[period.index()],
                    None => weighted(members, period, board.sizing),
                };
                let title = format!("{name} ›");
                let text = crate::format::elide_to(&p, &title, &font, r.width() - 8.0);
                let color = if hovered { t.text } else { t.text2 };
                p.text(
                    bar.left_center() + vec2(3.0, 0.0),
                    Align2::LEFT_CENTER,
                    &text,
                    font.clone(),
                    color,
                );
                let used = p.layout_no_wrap(text, font.clone(), color).size().x;
                if r.width() - used > 70.0 && ch.is_finite() {
                    let c = if ch >= 0.0 { t.up() } else { t.down() };
                    p.text(
                        bar.right_center() - vec2(3.0, 0.0),
                        Align2::RIGHT_CENTER,
                        crate::format::signed_pct(ch),
                        theme::medium(11.0),
                        with_alpha(c, 0.9),
                    );
                }
                if hovered {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if resp.clicked() {
                        click = Some(Click::Sector(name.clone()));
                    }
                }
                Rect::from_min_max(pos2(r.left(), r.top() + SECTOR_H), r.max)
            } else {
                r
            };
            let ws: Vec<f64> = members.iter().map(|(_, wt)| *wt).collect();
            for ((m, _), tr) in members.iter().zip(crate::indices::squarify(&ws, body)) {
                let tr = tr.shrink(0.5);
                if tr.width() < 0.5 || tr.height() < 0.5 {
                    continue;
                }
                drawn.tiles.push((m.symbol.id.clone(), tr));
                let c = m.change(period);
                let f = fill(t, c, period);
                // Opened by the agent: the tiles come in from the top left.
                let far = (tr.min - area.min) / area.size().max(vec2(1.0, 1.0));
                let mut p = p.clone();
                p.multiply_opacity(cursor::part(
                    ui,
                    cursor::Scene::Overview,
                    ((far.x + far.y) * 10.0) as usize,
                ));
                p.rect_filled(
                    tr,
                    CornerRadius::same(if tr.width().min(tr.height()) > 24.0 { 2 } else { 1 }),
                    f,
                );
                self.tile_label(&p, t, m, c, f, tr);
                if hover.is_some_and(|h| tr.contains(h)) || spec.still_hover == Some(short(m).as_str()) {
                    hot = Some((m, tr, f));
                }
            }
        }
        if let Some((m, r, f)) = hot {
            p.rect_stroke(
                r,
                CornerRadius::same(2),
                Stroke::new(1.5, with_alpha(ink(t, f), 0.85)),
                egui::StrokeKind::Inside,
            );
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if resp.clicked() && click.is_none() {
                click = Some(Click::Tile(m.symbol.clone()));
            }
            let still = spec.still_hover.map(|_| r.center());
            if let Some(h) = hover.or(still) {
                self.hover_card(ui, t, board, m, h, seen, spec);
            }
        }
        click
    }

    fn tile_label(&self, p: &egui::Painter, t: &Theme, m: &Member, change: f64, fill: Color32, r: Rect) {
        let side = r.width().min(r.height());
        let ink = ink(t, fill);
        let soft = with_alpha(ink, 0.88);
        let name = short(m);
        let pct = crate::format::signed_pct(change).replace('-', "−");
        if side >= 58.0 && r.width() >= 64.0 {
            let lr = (side * 0.17).clamp(8.0, 22.0);
            let big = (side * 0.14).clamp(10.0, 21.0);
            let small = (big * 0.78).max(9.5);
            let block = lr * 2.0 + 6.0 + big + 3.0 + small;
            let top = r.center().y - block / 2.0;
            self.logos
                .paint_on(p, t, &m.symbol, pos2(r.center().x, top + lr), lr, disc(t, fill, ink));
            let font = theme::semibold(big);
            let label = crate::format::elide_to(p, &name, &font, r.width() - 10.0);
            p.text(
                pos2(r.center().x, top + lr * 2.0 + 6.0),
                Align2::CENTER_TOP,
                label,
                font,
                ink,
            );
            p.text(
                pos2(r.center().x, top + lr * 2.0 + 9.0 + big),
                Align2::CENTER_TOP,
                pct,
                theme::medium(small),
                soft,
            );
        } else if side >= 30.0 && r.width() >= 40.0 {
            let font = theme::semibold(10.0);
            let label = crate::format::elide_to(p, &name, &font, r.width() - 6.0);
            p.text(r.center() - vec2(0.0, 6.0), Align2::CENTER_CENTER, label, font, ink);
            p.text(
                r.center() + vec2(0.0, 6.5),
                Align2::CENTER_CENTER,
                pct,
                theme::medium(9.0),
                soft,
            );
        } else if r.height() >= 14.0 && r.width() >= 74.0 && r.width() > r.height() * 2.5 {
            // Wide and short: one line.
            let font = theme::semibold(9.5);
            let line = format!("{name}  {pct}");
            let label = crate::format::elide_to(p, &line, &font, r.width() - 8.0);
            p.text(r.center(), Align2::CENTER_CENTER, label, font, ink);
        } else if side >= 18.0 {
            self.logos
                .paint_on(p, t, &m.symbol, r.center(), (side * 0.32).min(10.0), disc(t, fill, ink));
        }
    }

    /// The card beside the pointer: name, line, price, change, size.
    #[allow(clippy::too_many_arguments)]
    fn hover_card(&self, ui: &Ui, t: &Theme, board: &Board, m: &Member, at: Pos2, area: Rect, spec: &MapSpec) {
        let p = ui
            .ctx()
            .layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("overview-card")));
        let w = 236.0;
        let period = spec.period;
        let change = m.change(period);
        let size_label = match board.sizing {
            Sizing::Volume => tr("24h volume"),
            _ => tr("Market cap"),
        };
        let mut rows: Vec<(String, String, Color32)> = vec![
            (tr("Price").into(), price(m.price), t.text),
            (
                trf!("Change {}", tr(period.label())),
                crate::format::signed_pct(change),
                if change >= 0.0 { t.up() } else { t.down() },
            ),
        ];
        if let Some(e) = m.ext.filter(|e| e.fresh(jiff::Timestamp::now().as_millisecond())) {
            let ch = e.change();
            rows.push((
                tr(e.session.label()).into(),
                format!("{}  {}", price(e.price), crate::format::signed_pct(ch)),
                if ch >= 0.0 { t.up() } else { t.down() },
            ));
        }
        // Its weight, for a member of an index.
        let weight = spec.weights.and_then(|ws| {
            let k = board.members.iter().position(|x| std::ptr::eq(x, m))?;
            ws.get(k).copied().filter(|w| w.is_finite())
        });
        if let Some(wt) = weight {
            rows.push((tr("Weight").into(), format!("{wt:.1}%"), t.text));
        } else if board.sizing != Sizing::Equal {
            rows.push((size_label.into(), money(m.cap, &board.currency, board.market), t.text));
        }
        let line_h = if m.closes.len() > 2 { 40.0 } else { 0.0 };
        let h = 16.0 + 34.0 + 8.0 + line_h + rows.len() as f32 * 21.0 + 10.0;
        let mut pos = at + vec2(16.0, 18.0);
        let screen = ui.ctx().content_rect();
        if pos.x + w > area.right().min(screen.right()) - 4.0 {
            pos.x = at.x - 16.0 - w;
        }
        if pos.y + h > screen.bottom() - 4.0 {
            pos.y = (at.y - 18.0 - h).max(screen.top() + 4.0);
        }
        let card = Rect::from_min_size(pos, vec2(w, h));
        p.rect_filled(
            card.translate(vec2(0.0, 6.0)).expand(2.0),
            CornerRadius::same(12),
            Color32::from_black_alpha(if t.dark { 70 } else { 22 }),
        );
        p.rect(
            card,
            CornerRadius::same(10),
            t.elevated,
            Stroke::new(1.0, t.border),
            egui::StrokeKind::Inside,
        );
        let x = card.left() + 14.0;
        let mut y = card.top() + 16.0;
        self.logos.paint(&p, t, &m.symbol, pos2(x + 13.0, y + 13.0), 13.0);
        let tx = x + 34.0;
        let tw = card.right() - 14.0 - tx;
        let f = theme::semibold(13.0);
        p.text(
            pos2(tx, y - 1.0),
            Align2::LEFT_TOP,
            crate::format::elide_to(&p, &short(m), &f, tw),
            f,
            t.text,
        );
        // Coins have no name apart from their ticker (shown above).
        let sub = if m.name.is_empty() || m.name.eq_ignore_ascii_case(&short(m)) {
            m.sector.clone()
        } else if m.industry.is_empty() || m.industry == m.name {
            format!("{} · {}", m.name, m.sector)
        } else {
            format!("{} · {}", m.name, m.industry)
        };
        let f = theme::regular(11.0);
        p.text(
            pos2(tx, y + 16.0),
            Align2::LEFT_TOP,
            crate::format::elide_to(&p, &sub, &f, tw),
            f,
            t.text3,
        );
        y += 34.0 + 8.0;
        if line_h > 0.0 {
            let r = Rect::from_min_size(pos2(x, y), vec2(w - 28.0, line_h - 10.0));
            let (lo, hi) = m
                .closes
                .iter()
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), c| (l.min(*c), h.max(*c)));
            let span = (hi - lo).max(hi.abs() * 1e-6).max(1e-9);
            let n = m.closes.len() as f32 - 1.0;
            let pts: Vec<Pos2> = m
                .closes
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    pos2(
                        r.left() + r.width() * i as f32 / n,
                        r.bottom() - (c - lo) / span * r.height(),
                    )
                })
                .collect();
            let up = m.closes.last() >= m.closes.first();
            p.add(egui::Shape::line(
                pts,
                Stroke::new(1.4, if up { t.up() } else { t.down() }),
            ));
            y += line_h;
        }
        for (k, v, c) in rows {
            p.text(pos2(x, y), Align2::LEFT_TOP, k, theme::regular(12.0), t.text2);
            p.text(
                pos2(card.right() - 14.0, y),
                Align2::RIGHT_TOP,
                v,
                theme::medium(12.0),
                c,
            );
            y += 21.0;
        }
    }
}

/// See [`App::market_set`].
pub(crate) fn set_of(board: &Board, only: Option<&str>) -> Set {
    let today = analysis::now();
    let sizing = board.sizing;
    let size_text = |v: f64| {
        if sizing == Sizing::Equal || !v.is_finite() {
            String::new()
        } else {
            money(v, &board.currency, board.market)
        }
    };
    let groups = sectors(board, None);
    let hist =
        |m: &Member| analysis::with_now(m.history.iter().map(|(d, c)| (*d, *c as f64)).collect(), m.price, today);
    // What a group was worth when each period began, counting the members
    // `weighted` counts (those with a change).
    let start_of = |members: &[(&Member, f64)]| {
        let mut out = [0.0; opentern_data::overview::PERIODS];
        for p in Period::ALL {
            for (m, wt) in members {
                let c = m.change(p);
                if c.is_finite() && c > -100.0 {
                    out[p.index()] += if sizing == Sizing::MarketCap {
                        wt / (1.0 + c / 100.0)
                    } else {
                        *wt
                    };
                }
            }
        }
        out
    };
    let per_period = |members: &[(&Member, f64)]| {
        let mut c = [f64::NAN; opentern_data::overview::PERIODS];
        for p in Period::ALL {
            c[p.index()] = weighted(members, p, sizing);
        }
        c
    };
    // Every member's line once; sectors and the market are baskets of them.
    let lines: HashMap<&str, Vec<(i64, f64)>> = groups
        .iter()
        .flat_map(|g| g.2.iter())
        .filter(|(m, _)| only.is_none_or(|s| s == m.sector))
        .map(|(m, _)| (m.symbol.id.as_str(), hist(m)))
        .collect();
    let basket_of = |members: &[(&Member, f64)]| {
        let parts: Vec<(&[(i64, f64)], f64)> = members
            .iter()
            .filter_map(|(m, w)| lines.get(m.symbol.id.as_str()).map(|l| (l.as_slice(), *w)))
            .filter(|(l, _)| l.len() > 1)
            .collect();
        analysis::basket(&parts)
    };
    // Each period's line from the members `weighted` counts for it.
    let lines_of = |members: &[(&Member, f64)]| {
        let per: [analysis::Hist; opentern_data::overview::PERIODS] = std::array::from_fn(|i| {
            let p = Period::ALL[i];
            let with: Vec<(&Member, f64)> = members
                .iter()
                .filter(|(m, _)| m.change(p).is_finite())
                .copied()
                .collect();
            basket_of(&with)
        });
        Some(Box::new(per))
    };
    let size_label = match sizing {
        Sizing::Volume => nt!("24h volume"),
        _ => nt!("Market cap"),
    };
    match only {
        Some(sector) => {
            let Some(g) = groups.iter().find(|g| g.0 == sector) else {
                return Set::default();
            };
            let items =
                g.2.iter()
                    .map(|(m, w)| Item {
                        key: m.symbol.id.clone(),
                        name: short(m),
                        size: *w,
                        size_text: size_text(m.cap),
                        change: m.change,
                        history: lines.get(m.symbol.id.as_str()).cloned().unwrap_or_default(),
                        values: HashMap::new(),
                        start: Some(start_of(&[(*m, *w)])),
                        lines: None,
                    })
                    .collect();
            let bench = Item {
                key: g.0.clone(),
                name: tr(&g.0).to_string(),
                size: g.1,
                size_text: size_text(g.1),
                change: per_period(&g.2),
                history: basket_of(&g.2),
                values: HashMap::new(),
                start: None,
                lines: lines_of(&g.2),
            };
            Set {
                id: format!("overview:{}:{sector}", board.market.key()),
                items,
                bench: Some(bench),
                parts: true,
                size_label,
                from_last: false,
            }
        }
        None => {
            let items = groups
                .iter()
                .map(|g| Item {
                    key: g.0.clone(),
                    name: tr(&g.0).to_string(),
                    size: g.1,
                    size_text: size_text(g.1),
                    change: per_period(&g.2),
                    history: basket_of(&g.2),
                    values: HashMap::new(),
                    start: Some(start_of(&g.2)),
                    lines: lines_of(&g.2),
                })
                .collect();
            let all: Vec<(&Member, f64)> = groups.iter().flat_map(|g| g.2.iter().copied()).collect();
            let bench = Item {
                key: String::new(),
                name: board.market.universe().to_string(),
                size: all.iter().map(|x| x.1).sum(),
                size_text: String::new(),
                change: per_period(&all),
                history: basket_of(&all),
                values: HashMap::new(),
                start: None,
                lines: lines_of(&all),
            };
            Set {
                id: format!("overview:{}", board.market.key()),
                items,
                bench: Some(bench),
                parts: true,
                size_label,
                from_last: false,
            }
        }
    }
}

pub enum Click {
    Tile(opentern_core::Symbol),
    Sector(String),
}

/// What a heatmap shows besides its board: the market overview's, or the
/// custom indices' (`indices::indices_map`).
pub(crate) struct MapSpec<'a> {
    pub id: &'static str,
    pub period: Period,
    /// The sector zoomed into.
    pub only: Option<&'a str>,
    /// Screenshots: the tile to show as hovered.
    pub still_hover: Option<&'a str>,
    /// Each sector's own change per period (an index's), in place of its
    /// tiles' weighted average.
    pub sector_change: Option<&'a HashMap<String, [f64; opentern_data::overview::PERIODS]>>,
    /// Each member's weight in its sector, in percent (by position in
    /// `Board::members`): the hover card shows it instead of the size.
    pub weights: Option<&'a [f64]>,
    pub drawn: Option<&'a std::cell::RefCell<Drawn>>,
}

/// Whether a market's prices move now (US stocks include pre-market and
/// after hours, for the hover card's figure).
fn trading(m: Market, now_ms: i64) -> bool {
    opentern_core::calendar::trading(cal_market(m), now_ms)
}

/// Whether the market traded after a board built at `at`: a session (US:
/// with its after hours) ended in between. Only asked while it's closed.
fn traded_since(m: Market, at: i64, now_ms: i64) -> bool {
    opentern_core::calendar::closed_between(cal_market(m), at, now_ms)
}

fn cal_market(m: Market) -> opentern_core::calendar::Market {
    use opentern_core::calendar as cal;
    match m {
        Market::Crypto => cal::Market::Crypto,
        Market::Us => cal::Market::Us,
        Market::India => cal::Market::India,
    }
}

/// ☀ Pre-market / ☾ After hours / Overnight, while US stocks trade outside
/// the regular session.
fn extended_chip(ui: &mut Ui, t: &Theme, e: opentern_core::calendar::Extended) {
    let col = crate::chart::extended_color(t, e);
    let icon = crate::chart::extended_icon(e);
    ui.label(
        egui::RichText::new(format!("{icon} {}", tr(e.label())))
            .font(theme::medium(12.0))
            .color(col),
    )
    .tip(tr(
        "Tiles show the regular session. Hover one for its extended-hours price.",
    ));
}

const LEGEND_ROOM: f32 = 150.0;

/// −3% ▮▮▮▮▮▮▮ +3%, for the period's scale.
pub(crate) fn legend(ui: &mut Ui, t: &Theme, period: Period, board: Option<&Board>) {
    let s = scale(period);
    let label = |v: f64| {
        format!(
            "{}{}%",
            if v > 0.0 {
                "+"
            } else if v < 0.0 {
                "−"
            } else {
                ""
            },
            v.abs()
        )
    };
    let f = theme::regular(11.0);
    ui.label(egui::RichText::new(label(s)).font(f.clone()).color(t.text3));
    let (r, resp) = ui.allocate_exact_size(vec2(7.0 * 12.0, 10.0), Sense::hover());
    let p = ui.painter();
    for (i, k) in [1.0, 0.6, 0.25, 0.0, -0.25, -0.6, -1.0].iter().enumerate() {
        // Laid out right to left.
        let x = r.right() - (i as f32 + 1.0) * 12.0;
        let cell = Rect::from_min_size(pos2(x + 1.0, r.top()), vec2(10.0, r.height()));
        p.rect_filled(cell, CornerRadius::same(2), fill(t, k * s, period));
    }
    ui.label(egui::RichText::new(label(-s)).font(f).color(t.text3));
    if let Some(b) = board {
        let sized = match b.sizing {
            Sizing::MarketCap => trf!("Sized by market cap, from {}", b.source),
            Sizing::Volume => trf!("Sized by 24h volume, from {}", b.source),
            Sizing::Equal => tr("Market caps didn't load, so every tile is the same size").into(),
        };
        resp.tip(sized);
    }
}

#[cfg(test)]
mod tests {
    /// Against real boards (network): the charts' numbers agree with the
    /// heatmap's and with each other. Prints the market's own move per
    /// period, to hold against the index (S&P 500, NIFTY 500).
    #[test]
    #[ignore]
    fn live_market_charts_add_up() {
        use crate::analysis::{changes_of, contributions, now};
        let dir = std::env::temp_dir().join(format!("opentern-live-charts-{}", std::process::id()));
        for m in [Market::Us, Market::India] {
            let b = opentern_data::overview::board(m, &dir, false).expect("a board");
            let set = super::set_of(&b, None);
            // Every member's own line ends at its change.
            let mut off = Vec::new();
            for x in &b.members {
                let h =
                    crate::analysis::with_now(x.history.iter().map(|(d, c)| (*d, *c as f64)).collect(), x.price, now());
                let l = changes_of(&h, now());
                for p in Period::ALL {
                    if (l[p.index()] - x.change(p)).abs() > 0.01 && x.change(p).is_finite() {
                        off.push(format!(
                            "{} {} {:+.2} vs {:+.2}",
                            x.symbol.id,
                            p.label(),
                            l[p.index()],
                            x.change(p)
                        ));
                    }
                }
            }
            println!(
                "  members whose line is off: {} {:?}",
                off.len(),
                &off[..off.len().min(6)]
            );
            let bench = set.bench.as_ref().unwrap();
            let line: Vec<f64> = Period::ALL
                .iter()
                .map(|p| changes_of(bench.lines.as_ref().map_or(&bench.history, |l| &l[p.index()]), now())[p.index()])
                .collect();
            println!("{m:?}: {} members, {} sectors", b.members.len(), set.items.len());
            for p in Period::ALL {
                let sum: f64 = contributions(&set, p).iter().map(|c| c.1).sum();
                println!(
                    "  {:>3}  market {:+7.2}%  its line {:+7.2}%  contributions {:+7.2}%",
                    p.label(),
                    bench.change(p),
                    line[p.index()],
                    sum
                );
                // The market's line ends at its move, and so do its
                // contributions.
                assert!(
                    (line[p.index()] - bench.change(p)).abs() < 0.05,
                    "{p:?}: line {} vs {}",
                    line[p.index()],
                    bench.change(p)
                );
                assert!(
                    (sum - bench.change(p)).abs() < 0.05,
                    "{p:?}: {sum} vs {}",
                    bench.change(p)
                );
            }
            // Every sector's chart change is the heatmap's sector label.
            for g in sectors(&b, None) {
                let it = set.items.iter().find(|i| i.key == g.0).unwrap();
                for p in Period::ALL {
                    let want = weighted(&g.2, p, b.sizing);
                    assert!(
                        (it.change(p) - want).abs() < 1e-9 || (!want.is_finite() && !it.change(p).is_finite()),
                        "{}",
                        g.0
                    );
                }
                let l: Vec<f64> = Period::ALL
                    .iter()
                    .map(|p| changes_of(it.lines.as_ref().map_or(&it.history, |l| &l[p.index()]), now())[p.index()])
                    .collect();
                println!(
                    "    {:<24} 1M {:+6.2}% (line {:+6.2}%)  1Y {:+6.2}% (line {:+6.2}%)",
                    g.0,
                    it.change(Period::Month),
                    l[Period::Month.index()],
                    it.change(Period::Year),
                    l[Period::Year.index()]
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    /// Even a small move is clearly green or red in every theme, a bigger
    /// one is stronger, and what's written on both reads.
    #[test]
    fn heatmap_tiles_are_never_dull() {
        for t in crate::theme::THEMES {
            for sign in [1.0, -1.0] {
                let steps = [0.05, 0.3, 1.0, 2.0, 3.0].map(|v| fill(t, v * sign, Period::Day));
                for c in steps {
                    let (hi, lo) = (c.r().max(c.g()).max(c.b()), c.r().min(c.g()).min(c.b()));
                    assert!(
                        hi - lo > if t.dark { 55 } else { 20 },
                        "{} {sign}: {c:?} is grey",
                        t.name
                    );
                    let least = if t.dark { 2.4 } else { 3.2 };
                    assert!(
                        contrast(ink(t, c), c) > least,
                        "{} {sign}: {c:?} hides its text",
                        t.name
                    );
                }
                for two in steps.windows(2) {
                    let (a, b) = (luma(two[0]), luma(two[1]));
                    let far = if t.dark { b > a + 5.0 } else { a > b + 5.0 };
                    assert!(far, "{} {sign}: {two:?}", t.name);
                }
            }
        }
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let y = |c: Color32| 0.2126 * to_lin(c.r()) + 0.7152 * to_lin(c.g()) + 0.0722 * to_lin(c.b());
        let (a, b) = (y(a) + 0.05, y(b) + 0.05);
        (a / b).max(b / a)
    }

    /// Light themes: moves as far apart look as far apart, whatever colours
    /// the user picked for up and down.
    #[test]
    fn light_tiles_spread_evenly() {
        let own = [
            "#089981", "#F23645", "#2962FF", "#FF9800", "#9C27B0", "#7CB342", "#26C6DA",
        ];
        for c in own.map(|h| Color32::from_hex(h).unwrap()) {
            let l: Vec<f32> = (0..=10).map(|k| oklch_of(light_fill(c, k as f32 / 10.0)).0).collect();
            for two in l.windows(2) {
                let step = two[0] - two[1];
                assert!((0.03..0.08).contains(&step), "{c:?}: {l:?}");
            }
        }
        // There and back.
        for c in own.map(|h| Color32::from_hex(h).unwrap()) {
            let (l, ch, h) = oklch_of(c);
            let back = oklch(l, ch, h);
            let off = |a: u8, b: u8| a.abs_diff(b) < 6;
            assert!(
                off(c.r(), back.r()) && off(c.g(), back.g()) && off(c.b(), back.b()),
                "{c:?} {back:?}"
            );
        }
    }

    #[test]
    fn a_closed_market_is_rebuilt_once_after_its_close() {
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        // Thu 19 Nov 2026. US: regular 14:30–21:00 UTC, after hours to 01:00.
        let us = Market::Us;
        assert!(traded_since(us, ms("2026-11-19T20:58:00Z"), ms("2026-11-20T02:00:00Z")));
        assert!(traded_since(us, ms("2026-11-20T00:59:00Z"), ms("2026-11-20T02:00:00Z")));
        assert!(!traded_since(
            us,
            ms("2026-11-20T01:01:00Z"),
            ms("2026-11-20T06:00:00Z")
        ));
        // Built Friday night, looked at on Sunday: nothing traded.
        assert!(!traded_since(
            us,
            ms("2026-11-21T02:00:00Z"),
            ms("2026-11-22T18:00:00Z")
        ));
        // India: 09:15–15:30 IST = 03:45–10:00 UTC.
        let india = Market::India;
        assert!(traded_since(
            india,
            ms("2026-11-19T09:58:00Z"),
            ms("2026-11-19T12:00:00Z")
        ));
        assert!(!traded_since(
            india,
            ms("2026-11-19T10:02:00Z"),
            ms("2026-11-19T20:00:00Z")
        ));
        assert!(trading(Market::Crypto, ms("2026-11-21T10:00:00Z")));
    }

    #[test]
    fn a_sectors_change_is_its_total_caps() {
        let m = |cap: f64, ch: f64| Member {
            symbol: opentern_core::Symbol::bare("X"),
            name: String::new(),
            sector: "S".into(),
            industry: String::new(),
            cap,
            price: 1.0,
            change: [ch; opentern_data::overview::PERIODS],
            closes: Vec::new(),
            history: Default::default(),
            key: String::new(),
            ext: None,
        };
        // Worth 100 and 100 a year ago; 200 and 100 now: the sector is up
        // 50% (not 66.7%, today's caps as weights).
        let (a, b) = (m(200.0, 100.0), m(100.0, 0.0));
        let ch = weighted(&[(&a, 200.0), (&b, 100.0)], Period::Year, Sizing::MarketCap);
        assert!((ch - 50.0).abs() < 1e-9, "{ch}");
        let eq = weighted(&[(&a, 1.0), (&b, 1.0)], Period::Year, Sizing::Equal);
        assert!((eq - 50.0).abs() < 1e-9);
    }

    #[test]
    fn small_sectors_move_below_the_map() {
        // Sectors that fit: the map is the view, laid out as ever.
        let even = [5.0, 4.0, 3.0, 2.0];
        let (rects, h) = plan(&even, 1000.0, 600.0);
        assert_eq!(h, 600.0);
        let view = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 600.0));
        assert_eq!(rects, crate::indices::squarify(&even, view));
        // Tiny ones go to a strip below, and every sector has room for
        // its name.
        let mut w = vec![400.0, 300.0, 200.0, 100.0];
        w.extend([0.3, 0.2, 0.2, 0.1]);
        let (rects, h) = plan(&w, 1000.0, 600.0);
        assert!(h > 600.0);
        assert_eq!(rects.len(), w.len());
        for r in &rects[..4] {
            assert!(r.bottom() <= 600.5);
        }
        for r in &rects {
            assert!(
                r.width() - 3.0 >= SECTOR_MIN_W && r.height() - 3.0 >= SECTOR_MIN_H,
                "{r:?}"
            );
        }
        for r in &rects[4..] {
            assert!(r.top() >= 599.5 && r.bottom() <= h + 0.5);
        }
    }
}
