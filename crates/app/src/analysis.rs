//! Charts over a set of series: the market overview's sectors (or one
//! sector's stocks), every custom index side by side, or one index's
//! members. Performance, Leaders and laggards, Returns by period,
//! Rotation, Correlation, Valuation and Contribution; the Map stays with
//! the callers (the heatmaps they already draw).
//!
//! A caller builds a [`Set`] (cached on its own version, as building one
//! reads every member's history), keeps a [`ChartState`], and calls
//! [`show`]; a click on an item comes back as its key.

use crate::claude::cursor::{self, Spot};
use crate::i18n::{nt, tr, trf};
use crate::indices::Metric;
use crate::motion::{self, lerp_color, with_alpha};
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets as w;
use egui::{Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use opentern_data::overview::{PERIODS, Period};
use std::collections::{BTreeSet, HashMap};

/// A line: (Unix seconds, value), oldest first.
pub type Hist = Vec<(i64, f64)>;

/// What the area shows instead of the table (or the heatmap).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Chart {
    Map,
    /// Every chart at once, small; a click opens one.
    All,
    Performance,
    Ranking,
    Returns,
    Rotation,
    Correlation,
    Valuation,
    Contribution,
}

impl Chart {
    pub const ALL: [Chart; 9] = [
        Chart::Map,
        Chart::All,
        Chart::Performance,
        Chart::Ranking,
        Chart::Returns,
        Chart::Rotation,
        Chart::Correlation,
        Chart::Valuation,
        Chart::Contribution,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Chart::Map => nt!("Map"),
            Chart::All => nt!("All"),
            Chart::Performance => nt!("Performance"),
            Chart::Ranking => nt!("Leaders and laggards"),
            Chart::Returns => nt!("Returns by period"),
            Chart::Rotation => nt!("Rotation"),
            Chart::Correlation => nt!("Correlation"),
            Chart::Valuation => nt!("Valuation"),
            Chart::Contribution => nt!("Contribution"),
        }
    }

    /// Its name where room is short.
    fn short(self) -> &'static str {
        match self {
            Chart::Ranking => nt!("Leaders"),
            Chart::Returns => nt!("Returns"),
            c => c.name(),
        }
    }

    fn tip(self) -> &'static str {
        match self {
            Chart::Map => "",
            Chart::All => nt!("Every chart at once. Click one to open it"),
            Chart::Performance => nt!("Each one's change over the period, from the same start"),
            Chart::Ranking => nt!("Ranked by their change over the period"),
            Chart::Returns => nt!("The change over every period at once"),
            Chart::Rotation => nt!(
                "Relative rotation, from weekly closes: strength against the benchmark across, and whether that strength is rising up the side. Tails show the last six weeks"
            ),
            Chart::Correlation => nt!("How closely their daily moves went together over the period, from −1 to 1"),
            Chart::Valuation => nt!("A valuation or quality measure across, the change over the period up the side"),
            Chart::Contribution => nt!("How much each one added to or took from the total move"),
        }
    }

    /// Saved by this (the overview's settings).
    pub fn key(self) -> &'static str {
        match self {
            Chart::Map => "map",
            Chart::All => "all",
            Chart::Performance => "performance",
            Chart::Ranking => "ranking",
            Chart::Returns => "returns",
            Chart::Rotation => "rotation",
            Chart::Correlation => "correlation",
            Chart::Valuation => "valuation",
            Chart::Contribution => "contribution",
        }
    }

    pub fn from_key(s: &str) -> Option<Chart> {
        Chart::ALL.into_iter().find(|c| c.key() == s)
    }

    /// The shortest period it can show: a day is one step for a line, and
    /// too few moves to correlate.
    pub fn min_period(self) -> Period {
        match self {
            Chart::Performance => Period::Week,
            Chart::Correlation => Period::Month,
            _ => Period::Day,
        }
    }

    /// Whether the period buttons mean anything for it.
    pub fn uses_period(self) -> bool {
        self != Chart::Rotation
    }
}

/// One line, bar or bubble.
#[derive(Clone, Debug, Default)]
pub struct Item {
    /// What a click gives back: a symbol id, a sector's name, an index's
    /// ticker.
    pub key: String,
    pub name: String,
    /// What sizes it (market cap, weight, volume); NaN when unknown.
    pub size: f64,
    /// `size` as the hover card shows it.
    pub size_text: String,
    /// Percent change per period (`Period::index`); NaN when unknown.
    pub change: [f64; PERIODS],
    /// Daily closes (or levels), oldest first, by UTC day number.
    pub history: Vec<(i64, f64)>,
    /// Valuation and quality measures, where known.
    pub values: HashMap<Metric, f64>,
    /// What it was worth when each period began (for Contribution), when
    /// the caller knows better than `size / (1 + change)`: a sector counts
    /// only its members with a change.
    pub start: Option<[f64; PERIODS]>,
    /// A line per period, where the line for a period is made of other
    /// members than the whole history (a sector counts only the members
    /// with a change over it, as the heatmap does). Performance draws it.
    pub lines: Option<Box<[Hist; PERIODS]>>,
}

impl Item {
    /// What Performance draws for `p`.
    fn line(&self, p: Period) -> &[(i64, f64)] {
        match &self.lines {
            Some(l) => &l[p.index()],
            None => &self.history,
        }
    }
}

impl Item {
    pub fn change(&self, p: Period) -> f64 {
        self.change[p.index()]
    }
}

/// What a chart shows.
#[derive(Clone, Debug, Default)]
pub struct Set {
    /// Keeps each chart's animations and toggles apart.
    pub id: String,
    /// Biggest first.
    pub items: Vec<Item>,
    /// What the items are part of (an index, a sector, the market): the
    /// dashed line, Rotation's benchmark, Contribution's total. None in
    /// Compare (Rotation measures against their average there).
    pub bench: Option<Item>,
    /// The items add up to the bench (Contribution makes sense).
    pub parts: bool,
    /// What `Item::size` is ("Market cap", "Weight").
    pub size_label: &'static str,
    /// Periods measured back from each line's latest close (the Indices
    /// table's way) rather than from now (the heatmap's).
    pub from_last: bool,
}

impl Set {
    /// What a line's periods are measured back from.
    fn asof(&self, h: &[(i64, f64)], now: i64) -> i64 {
        match h.last() {
            Some(l) if self.from_last => l.0,
            _ => now,
        }
    }
}

/// What a chart remembers between frames.
#[derive(Clone, Debug)]
pub struct ChartState {
    /// Valuation's measure across.
    pub metric: Metric,
    /// Performance: lines turned on or off by hand (by key), over the
    /// default (the bench and the biggest few).
    pub shown: HashMap<String, bool>,
}

impl Default for ChartState {
    fn default() -> Self {
        ChartState {
            metric: Metric::Pe,
            shown: HashMap::new(),
        }
    }
}

// ------------------------------------------------------------ data helpers

/// Now, in Unix seconds.
pub fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// A time's UTC day number.
fn day(t: i64) -> i64 {
    t.div_euclid(86_400)
}

fn civil(t: i64) -> jiff::civil::Date {
    jiff::Timestamp::from_second(t)
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
        .to_zoned(jiff::tz::TimeZone::UTC)
        .date()
}

/// Where a period starts, as `overview::changes` measures it (to the
/// second: a US bar stamped at the 14:30 UTC open a month ago today is
/// still ahead of 11:45 UTC): the last close at or before it is the base.
pub fn base_time(p: Period, now: i64) -> i64 {
    let zone = jiff::Timestamp::from_second(now)
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
        .to_zoned(jiff::tz::TimeZone::UTC);
    let back = |s: jiff::Span| zone.checked_sub(s).map(|z| z.timestamp().as_second()).unwrap_or(0);
    match p {
        Period::Day => now - 86_400,
        Period::Week => back(jiff::Span::new().days(7)),
        Period::Month => back(jiff::Span::new().months(1)),
        Period::Quarter => back(jiff::Span::new().months(3)),
        Period::HalfYear => back(jiff::Span::new().months(6)),
        Period::Year => back(jiff::Span::new().years(1)),
        Period::Ytd => {
            jiff::civil::date(zone.year(), 1, 1)
                .to_zoned(jiff::tz::TimeZone::UTC)
                .map(|z| z.timestamp().as_second())
                .unwrap_or(0)
                - 1
        }
    }
}

/// The value at or before `t`.
fn at(h: &[(i64, f64)], t: i64) -> Option<f64> {
    let k = h.partition_point(|p| p.0 <= t);
    k.checked_sub(1).map(|i| h[i].1)
}

/// The part of a history the period covers, from its base close. A day:
/// from the last close of an earlier day than the latest one's.
fn window(h: &[(i64, f64)], p: Period, now: i64) -> &[(i64, f64)] {
    let Some(last) = h.last() else { return h };
    let from = if p == Period::Day {
        let d = day(last.0);
        h.iter().rposition(|x| day(x.0) < d).unwrap_or(0)
    } else {
        h.partition_point(|x| x.0 <= base_time(p, now)).saturating_sub(1)
    };
    &h[from..]
}

/// `history` with the latest price as its last point (today's, in place
/// of a close already there for today).
pub fn with_now(mut h: Vec<(i64, f64)>, price: f64, now: i64) -> Vec<(i64, f64)> {
    if price.is_finite() && price > 0.0 {
        match h.last_mut() {
            Some(l) if day(l.0) >= day(now) => l.1 = price,
            // Before the open the price is the last close itself (kept as
            // an f32), not a new day.
            Some(l) if (price / l.1 - 1.0).abs() < 1e-6 => {}
            _ => h.push((now, price)),
        }
    }
    h
}

/// A basket's level over time: each day's move is its members' moves
/// weighted by what each was worth the day before (`weight` is today's,
/// carried back along its price), so with market caps it's how the
/// members' total cap moved, exactly. Members join on their first day and
/// missing days carry the last close. A day's point takes its members' time.
pub fn basket(members: &[(&[(i64, f64)], f64)]) -> Vec<(i64, f64)> {
    let mut days: std::collections::BTreeMap<i64, i64> = std::collections::BTreeMap::new();
    for (h, _) in members {
        for (t, _) in h.iter() {
            let e = days.entry(day(*t)).or_insert(*t);
            *e = (*e).min(*t);
        }
    }
    let now: Vec<f64> = members
        .iter()
        .map(|(h, _)| h.last().map_or(f64::NAN, |p| p.1))
        .collect();
    let mut idx = vec![0usize; members.len()];
    let mut prev: Vec<Option<f64>> = vec![None; members.len()];
    let mut level = 100.0;
    let mut out = Vec::with_capacity(days.len());
    for (d, t) in days {
        let (mut num, mut den) = (0.0, 0.0);
        for (i, (h, wt)) in members.iter().enumerate() {
            while idx[i] < h.len() && day(h[idx[i]].0) < d {
                idx[i] += 1;
            }
            let cur = (idx[i] < h.len() && day(h[idx[i]].0) == d).then(|| h[idx[i]].1);
            // A member without a close that day counts as unchanged, as a
            // holding would: its move lands on its next close.
            if let Some(p) = prev[i]
                && p > 0.0
                && now[i] > 0.0
                && wt.is_finite()
            {
                let worth = wt * p / now[i];
                if let Some(c) = cur {
                    num += worth * (c / p - 1.0);
                }
                den += worth;
            }
            if cur.is_some() {
                prev[i] = cur;
            }
        }
        if den > 0.0 {
            level *= 1.0 + num / den;
        }
        out.push((t, level));
    }
    out
}

/// Percent change per period from a history ending now.
pub fn changes_of(h: &[(i64, f64)], now: i64) -> [f64; PERIODS] {
    let mut out = [f64::NAN; PERIODS];
    let Some(last) = h.last().map(|p| p.1) else {
        return out;
    };
    for p in Period::ALL {
        let w = window(h, p, now);
        if p != Period::Day && h.first().is_some_and(|f| f.0 > base_time(p, now)) {
            continue;
        }
        if let Some(b) = w.first().map(|x| x.1).filter(|b| *b > 0.0) {
            out[p.index()] = (last / b - 1.0) * 100.0;
        }
    }
    out
}

fn valuation_metrics(set: &Set) -> Vec<Metric> {
    use Metric::*;
    [
        Pe,
        EvEbitda,
        RevGrowth,
        GrossMargin,
        EbitdaMargin,
        EbitMargin,
        PatMargin,
        Rsi,
        Sma50,
        Sma200,
    ]
    .into_iter()
    .filter(|m| {
        set.items
            .iter()
            .filter(|i| i.values.get(m).is_some_and(|v| v.is_finite()))
            .count()
            >= 2
    })
    .collect()
}

// ------------------------------------------------------------ controls

/// The chart picker: the chart shown, or "Charts" in a quiet colour
/// while the table (or heatmap) is.
pub fn picker(ui: &mut Ui, t: &Theme, id: &str, chart: &mut Option<Chart>, offered: &[Chart], max_w: f32) -> bool {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let widest = w::widest(ui, font.clone(), offered.iter().map(|c| tr(c.name())));
    let wd = (widest + 56.0).clamp(110.0, 250.0).min(max_w.max(96.0));
    let text = match chart {
        Some(c) => {
            let full = w::widest(ui, font, [tr(c.name())]) + 56.0 <= wd;
            egui::RichText::new(tr(if full { c.name() } else { c.short() })).color(t.text)
        }
        None => egui::RichText::new(tr("Charts")).color(t.text2),
    };
    let mut picked = None;
    // egui's combo cuts its text to the room it's given, not to its width.
    // The combo's own height (`interact_size`), centred in the row.
    let h = ui.available_height().max(ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(vec2(wd, h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        w::combo(id).selected_text(text).width(wd).truncate().show_ui(ui, |ui| {
            for c in offered {
                let r = w::option(ui, *chart == Some(*c), tr(c.name()));
                let tip = c.tip();
                let r = if tip.is_empty() { r } else { r.tip(tr(tip)) };
                if r.clicked() {
                    picked = Some(*c);
                }
            }
        });
    });
    match picked {
        Some(c) if *chart != Some(c) => {
            *chart = Some(c);
            true
        }
        _ => false,
    }
}

/// The period buttons, as the overview's; the ones a chart can't show
/// are dimmed and do nothing.
pub fn periods(ui: &mut Ui, t: &Theme, period: &mut Period, chart: Option<Chart>) -> bool {
    let off = chart.is_some_and(|c| !c.uses_period());
    let now = now();
    let shown = shown_period(*period, chart);
    let mut changed = false;
    for p in Period::ALL {
        let usable = !off && long_enough(p, chart, now);
        let tip = match chart {
            _ if usable => String::new(),
            Some(c) if off => tr(c.tip()).to_string(),
            Some(c) => trf!("{} starts at {}", tr(c.name()), tr(c.min_period().label())),
            None => String::new(),
        };
        let r = period_chip(ui, t, tr(p.label()), usable && shown == p, usable);
        cursor::mark(ui, Spot::OverPeriod(p), r.rect);
        let r = if tip.is_empty() { r } else { r.tip(tip) };
        if usable && r.clicked() && *period != p {
            *period = p;
            changed = true;
        }
    }
    changed
}

/// The periods in a dropdown, for a small tile; only those the chart shows.
pub fn periods_folded(ui: &mut Ui, t: &Theme, period: &mut Period, chart: Option<Chart>) -> bool {
    if chart.is_some_and(|c| !c.uses_period()) {
        return false;
    }
    let now = now();
    let options: Vec<(Period, &str)> = Period::ALL
        .into_iter()
        .filter(|p| long_enough(*p, chart, now))
        .map(|p| (p, tr(p.label())))
        .collect();
    let mut shown = shown_period(*period, chart);
    let r = crate::shell::small_menu(ui, t, tr(shown.label()), &mut shown, &options);
    for (p, _) in &options {
        cursor::mark(ui, Spot::OverPeriod(*p), r.response.rect);
    }
    if r.inner {
        *period = shown;
    }
    r.inner
}

/// One period button: the picked one on a soft accent fill, the ones a
/// chart can't show dimmed.
fn period_chip(ui: &mut Ui, t: &Theme, label: &str, on: bool, usable: bool) -> egui::Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), theme::medium(13.0), t.text);
    let h = 26.0;
    let sense = if usable { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2((galley.size().x + 16.0).max(32.0), h), sense);
    let hover = if usable { motion::hover(&resp) } else { 0.0 };
    let lit = motion::toggle(ui.ctx(), resp.id.with("on"), on, motion::MICRO);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let r = CornerRadius::same(7);
        p.rect_filled(rect, r, with_alpha(t.hover_wash(), hover * (1.0 - lit)));
        p.rect_filled(rect, r, with_alpha(t.accent_soft(), lit));
        let c = if !usable {
            with_alpha(t.text3, 0.55)
        } else {
            lerp_color(lerp_color(t.text2, t.text, hover.max(0.35)), t.accent_ink(), lit)
        };
        p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, c);
    }
    if usable {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// The period a chart draws: the one picked, or its shortest.
pub fn shown_period(p: Period, chart: Option<Chart>) -> Period {
    if long_enough(p, chart, now()) {
        p
    } else {
        chart.map_or(Period::Day, Chart::min_period)
    }
}

/// Whether `p` reaches as far back as the chart's shortest period. YTD
/// depends on the date: in January it's days, too few to correlate.
fn long_enough(p: Period, chart: Option<Chart>, now: i64) -> bool {
    let min = chart.map_or(Period::Day, Chart::min_period);
    match p {
        Period::Ytd if min != Period::Day => base_time(p, now) <= base_time(min, now),
        _ => p.index() >= min.index(),
    }
}

// ------------------------------------------------------------ drawing

/// What a click in a chart asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// An item, by its key.
    Open(String),
    /// A chart, big (from All).
    Chart(Chart),
}

/// Draws `chart` in the space left in `ui`.
pub fn show(ui: &mut Ui, t: &Theme, set: &Set, chart: Chart, period: Period, st: &mut ChartState) -> Option<Out> {
    let rect = ui.available_rect_before_wrap();
    ui.allocate_rect(rect, Sense::hover());
    if rect.width() < 120.0 || rect.height() < 80.0 {
        return None;
    }
    if set.items.is_empty() {
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        c.add_space((rect.height() * 0.3).max(0.0));
        w::empty_state(&mut c, t, crate::icons::ph::CHART_LINE, tr("Nothing to chart yet"));
        return None;
    }
    if chart == Chart::All {
        return all(ui, t, set, period, st, rect).map(Out::Chart);
    }
    draw(ui, t, set, chart, period, st, rect).map(Out::Open)
}

/// One chart in `rect`; a click on an item gives its key.
fn draw(
    ui: &mut Ui,
    t: &Theme,
    set: &Set,
    chart: Chart,
    period: Period,
    st: &mut ChartState,
    rect: Rect,
) -> Option<String> {
    let period = shown_period(period, Some(chart));
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    c.set_clip_rect(rect.intersect(ui.clip_rect()));
    let ui = &mut c;
    match chart {
        Chart::Map | Chart::All => None,
        Chart::Performance => performance(ui, t, set, period, st, rect),
        Chart::Ranking => ranking(ui, t, set, period, rect),
        Chart::Returns => returns(ui, t, set, period, rect),
        Chart::Rotation => rotation(ui, t, set, rect),
        Chart::Correlation => correlation(ui, t, set, period, rect),
        Chart::Valuation => valuation(ui, t, set, period, st, rect),
        Chart::Contribution => contribution(ui, t, set, period, rect),
    }
}

/// While All draws its cards: charts drop their legends and pickers, keep
/// to what fits, and leave clicks to the card.
fn preview(ui: &Ui) -> bool {
    ui.ctx()
        .data(|d| d.get_temp::<bool>(Id::new("analysis-preview")))
        .unwrap_or(false)
}

/// Every chart the set can draw, as cards: Performance across the top,
/// the rest in rows that share the width. Cards are tall enough to read
/// whole; the page scrolls when they don't all fit. A click on a card
/// opens its chart.
fn all(ui: &mut Ui, t: &Theme, set: &Set, period: Period, st: &mut ChartState, rect: Rect) -> Option<Chart> {
    let mut rest = vec![Chart::Ranking, Chart::Returns, Chart::Rotation, Chart::Correlation];
    if !valuation_metrics(set).is_empty() {
        rest.push(Chart::Valuation);
    }
    if set.parts {
        rest.push(Chart::Contribution);
    }
    let gap = 12.0;
    let width = rect.width() - 12.0;
    let cols = (((width + gap) / (360.0 + gap)).floor() as usize).clamp(1, 3);
    let mut rows: Vec<Vec<Chart>> = vec![vec![Chart::Performance]];
    rows.extend(rest.chunks(cols).map(<[Chart]>::to_vec));
    // Two rows to a screen when there's room, never so short a chart
    // can't be read.
    let card_h = ((rect.height() - gap) / 2.0).clamp(280.0, 380.0);
    let total = rows.len() as f32 * (card_h + gap) - gap;
    let mut open = None;
    ui.ctx().data_mut(|d| d.insert_temp(Id::new("analysis-preview"), true));
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    c.set_clip_rect(rect.intersect(ui.clip_rect()));
    c.style_mut().spacing.scroll = egui::style::ScrollStyle::floating();
    theme::quieten(&mut c.style_mut().spacing.scroll, theme::scroll_shown(ui.ctx()));
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt((&set.id, "all"))
        .auto_shrink([false, false]);
    // Screenshots: a still can start the page scrolled (`analysis-scroll:<px>`).
    if let Some(y) = ui.ctx().data_mut(|d| d.remove_temp::<f32>(Id::new("analysis-scroll"))) {
        scroll = scroll.vertical_scroll_offset(y);
    }
    scroll.show(&mut c, |ui| {
        let (area, _) = ui.allocate_exact_size(vec2(width, total), Sense::hover());
        let clicked = ui.input(|i| i.pointer.primary_clicked());
        for (r, row) in rows.iter().enumerate() {
            let y = area.top() + r as f32 * (card_h + gap);
            let n = row.len() as f32;
            let cw = (width - gap * (n - 1.0)) / n;
            for (k, chart) in row.iter().enumerate() {
                let cell = Rect::from_min_size(pos2(area.left() + k as f32 * (cw + gap), y), vec2(cw, card_h));
                if !ui.is_rect_visible(cell) {
                    continue;
                }
                let id = Id::new((&set.id, "all-card", *chart));
                let over = ui.rect_contains_pointer(cell);
                let hover = motion::toggle(ui.ctx(), id, over, motion::MICRO);
                let pr = ui.painter().clone();
                pr.rect(
                    cell,
                    CornerRadius::same(12),
                    t.card,
                    Stroke::new(1.0, lerp_color(t.border.gamma_multiply(0.7), t.text3, hover * 0.7)),
                    egui::StrokeKind::Inside,
                );
                let title = pr.text(
                    cell.left_top() + vec2(14.0, 12.0),
                    Align2::LEFT_TOP,
                    tr(chart.name()),
                    theme::semibold(13.0),
                    t.text,
                );
                // The period it shows, when not the one picked (or
                // Rotation's weeks).
                let note = if *chart == Chart::Rotation {
                    Some(tr("Weekly").to_string())
                } else {
                    let shown = shown_period(period, Some(*chart));
                    (shown != period).then(|| tr(shown.label()).to_string())
                };
                if let Some(n) = note {
                    pr.text(
                        title.right_center() + vec2(8.0, 0.0),
                        Align2::LEFT_CENTER,
                        n,
                        theme::regular(12.0),
                        t.text3,
                    );
                }
                pr.text(
                    cell.right_top() + vec2(-14.0, 12.0),
                    Align2::RIGHT_TOP,
                    crate::icons::ph::ARROWS_OUT_SIMPLE,
                    theme::regular(13.0),
                    with_alpha(t.text3, 0.35 + 0.65 * hover),
                );
                let inner = Rect::from_min_max(cell.min + vec2(12.0, 38.0), cell.max - vec2(12.0, 10.0));
                draw(ui, t, set, *chart, period, st, inner);
                if over {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if clicked {
                        open = Some(*chart);
                    }
                }
            }
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(Id::new("analysis-preview"), false));
    open
}

/// The colour of the `k`th item (a line, a tail).
fn color(t: &Theme, k: usize) -> Color32 {
    let c = crate::chart::profile::SEASON_COLORS[k % crate::chart::profile::SEASON_COLORS.len()];
    let c = Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    if t.dark { lerp_color(c, Color32::WHITE, 0.12) } else { c }
}

/// How far an entrance has come, 0 → 1, restarting when `what` changes.
fn entrance(ui: &Ui, what: impl std::hash::Hash + std::fmt::Debug) -> f32 {
    motion::ease_out(motion::tween_from(
        ui.ctx(),
        Id::new(("analysis-in", what)),
        0.0,
        1.0,
        motion::EMPHASIS * 1.4,
    ))
}

fn pct(v: f64) -> String {
    crate::format::signed_pct(v)
}

fn up_down(t: &Theme, v: f64) -> Color32 {
    if !v.is_finite() {
        t.text2
    } else if v >= 0.0 {
        t.up()
    } else {
        t.down()
    }
}

/// A hover card beside `at` (kept inside `bounds`): a title, then rows of
/// label and value, as the heatmap's card.
fn card(ui: &Ui, t: &Theme, at: Pos2, bounds: Rect, title: &str, sub: &str, rows: &[(String, String, Color32)]) {
    let p = ui
        .ctx()
        .layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("analysis-card")));
    let tf = theme::semibold(13.0);
    let rf = theme::regular(12.0);
    let vf = theme::medium(12.0);
    let mut wd = p.layout_no_wrap(title.to_string(), tf.clone(), t.text).size().x;
    if !sub.is_empty() {
        wd = wd.max(
            p.layout_no_wrap(sub.to_string(), theme::regular(11.0), t.text3)
                .size()
                .x,
        );
    }
    for (k, v, _) in rows {
        let kw = p.layout_no_wrap(k.clone(), rf.clone(), t.text2).size().x;
        let vw = p.layout_no_wrap(v.clone(), vf.clone(), t.text).size().x;
        wd = wd.max(kw + vw + 24.0);
    }
    let wd = (wd + 28.0).clamp(160.0, 300.0);
    let head = if sub.is_empty() { 24.0 } else { 40.0 };
    let h = 14.0 + head + rows.len() as f32 * 21.0 + 8.0;
    let screen = ui.ctx().content_rect();
    let mut pos = at + vec2(16.0, 14.0);
    if pos.x + wd > bounds.right().min(screen.right()) - 4.0 {
        pos.x = at.x - 16.0 - wd;
    }
    if pos.y + h > screen.bottom() - 4.0 {
        pos.y = (at.y - 14.0 - h).max(screen.top() + 4.0);
    }
    let r = Rect::from_min_size(pos, vec2(wd, h));
    p.rect_filled(
        r.translate(vec2(0.0, 6.0)).expand(2.0),
        CornerRadius::same(12),
        Color32::from_black_alpha(if t.dark { 70 } else { 22 }),
    );
    p.rect(
        r,
        CornerRadius::same(10),
        t.elevated,
        Stroke::new(1.0, t.border),
        egui::StrokeKind::Inside,
    );
    let x = r.left() + 14.0;
    let mut y = r.top() + 13.0;
    p.text(
        pos2(x, y),
        Align2::LEFT_TOP,
        crate::format::elide_to(&p, title, &tf, wd - 28.0),
        tf,
        t.text,
    );
    if !sub.is_empty() {
        let f = theme::regular(11.0);
        p.text(
            pos2(x, y + 18.0),
            Align2::LEFT_TOP,
            crate::format::elide_to(&p, sub, &f, wd - 28.0),
            f,
            t.text3,
        );
    }
    y += head;
    for (k, v, c) in rows {
        p.text(pos2(x, y), Align2::LEFT_TOP, k, rf.clone(), t.text2);
        p.text(pos2(r.right() - 14.0, y), Align2::RIGHT_TOP, v, vf.clone(), *c);
        y += 21.0;
    }
}

/// The usual rows of an item's card: its change, its size.
fn item_rows(t: &Theme, set: &Set, it: &Item, p: Period) -> Vec<(String, String, Color32)> {
    let ch = it.change(p);
    let mut rows = vec![(trf!("Change {}", tr(p.label())), pct(ch), up_down(t, ch))];
    if !it.size_text.is_empty() {
        rows.push((tr(set.size_label).to_string(), it.size_text.clone(), t.text));
    }
    rows
}

/// Value ticks on a percent axis.
fn ticks(lo: f64, hi: f64, height: f32) -> Vec<f64> {
    crate::chart::scale::price_ticks(lo, hi, height, 48.0).0
}

fn axis_pct(v: f64) -> String {
    if v.abs() < 1e-9 {
        return "0%".into();
    }
    let dp = if v.abs() >= 10.0 || v == 0.0 { 0 } else { 1 };
    let s = format!("{v:.dp$}%");
    if v > 0.0 { format!("+{s}") } else { s }
}

/// Rows that scroll when they don't fit: calls `draw` with the rect of
/// the whole list (taller than `area` when it scrolls).
fn rows_area<R>(ui: &mut Ui, id: Id, area: Rect, height: f32, draw: impl FnOnce(&mut Ui, Rect) -> R) -> R {
    if height <= area.height() + 0.5 {
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(area));
        return draw(&mut c, Rect::from_min_size(area.min, vec2(area.width(), area.height())));
    }
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(area));
    c.set_clip_rect(area.intersect(ui.clip_rect()));
    c.style_mut().spacing.scroll = egui::style::ScrollStyle::floating();
    theme::quieten(&mut c.style_mut().spacing.scroll, theme::scroll_shown(ui.ctx()));
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show(&mut c, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(area.width() - 12.0, height), Sense::hover());
            draw(ui, r)
        })
        .inner
}

// ------------------------------------------------------------ performance

/// Lines shown when nobody has picked: the bench and the biggest eight.
/// Whether Performance draws this line (`None`: the bench).
pub fn line_on(st: &ChartState, k: Option<usize>, key: &str) -> bool {
    st.shown.get(key).copied().unwrap_or(k.is_none_or(shown_by_default))
}

/// The part of an item's history a period covers.
pub fn period_line<'a>(set: &Set, item: &'a Item, p: Period) -> &'a [(i64, f64)] {
    window(&item.history, p, set.asof(&item.history, now()))
}

/// Performance's line for an item: % from the period's start.
pub fn rebased(set: &Set, item: &Item, p: Period) -> Hist {
    let h = item.line(p);
    let w = window(h, p, set.asof(h, now()));
    match w.first().map(|x| x.1).filter(|b| *b > 0.0) {
        Some(b) => w.iter().map(|(t, v)| (*t, (v / b - 1.0) * 100.0)).collect(),
        None => Vec::new(),
    }
}

/// What Rotation measures against: the bench, or the items' average.
pub fn bench_line(set: &Set) -> Hist {
    match &set.bench {
        Some(b) => b.history.clone(),
        None => {
            let lines = set.items.iter().filter(|i| i.history.len() > 1);
            basket(&lines.map(|i| (i.history.as_slice(), 1.0)).collect::<Vec<_>>())
        }
    }
}

fn shown_by_default(k: usize) -> bool {
    k < 8
}

fn performance(ui: &mut Ui, t: &Theme, set: &Set, p: Period, st: &mut ChartState, rect: Rect) -> Option<String> {
    let now = now();
    let in_k = entrance(ui, (&set.id, "perf", p));
    // A card's legend lists only the lines drawn, as many as fit.
    let small = preview(ui);
    let with_legend = rect.width() >= if small { 380.0 } else { 420.0 };
    let legend_w = if !with_legend {
        0.0
    } else if small {
        (rect.width() * 0.3).clamp(120.0, 160.0)
    } else {
        (rect.width() * 0.26).clamp(130.0, 200.0)
    };
    let plot = Rect::from_min_max(
        rect.min + vec2(46.0, 8.0),
        pos2(
            rect.right() - legend_w - if with_legend { 14.0 } else { 6.0 },
            rect.bottom() - 22.0,
        ),
    );
    if plot.width() < 60.0 || plot.height() < 40.0 {
        return None;
    }
    // (index in items or None for the bench, the rebased line).
    let rebased = |h: &[(i64, f64)]| -> Vec<(i64, f64)> {
        let w = window(h, p, set.asof(h, now));
        let Some(b) = w.first().map(|x| x.1).filter(|b| *b > 0.0) else {
            return Vec::new();
        };
        w.iter().map(|(d, v)| (*d, (v / b - 1.0) * 100.0)).collect()
    };
    let on = |k: usize, key: &str| st.shown.get(key).copied().unwrap_or(shown_by_default(k));
    // A name hovered in the legend (last frame): its line shows even when
    // it's turned off, for a look without adding it.
    let legend_hover = ui
        .ctx()
        .data(|d| d.get_temp::<Option<String>>(Id::new((&set.id, "perf-legend-hover"))))
        .flatten();
    let peek = |key: &str| legend_hover.as_deref() == Some(key);
    let mut lines: Vec<(Option<usize>, Hist)> = Vec::new();
    if let Some(b) = &set.bench {
        let l = rebased(b.line(p));
        if l.len() >= 2 && (st.shown.get(&b.key).copied().unwrap_or(true) || peek(&b.key)) {
            lines.push((None, l));
        }
    }
    for (k, it) in set.items.iter().enumerate() {
        if !on(k, &it.key) && !peek(&it.key) {
            continue;
        }
        let l = rebased(it.line(p));
        if l.len() >= 2 {
            lines.push((Some(k), l));
        }
    }
    // Lines are already cut to the period; from now, the base close may
    // sit before the period's start (a weekend).
    let start = if set.from_last { i64::MIN } else { base_time(p, now) };
    let (d0, d1) = lines
        .iter()
        .filter_map(|(_, l)| Some((l.first()?.0, l.last()?.0)))
        .fold((i64::MAX, i64::MIN), |a, b| (a.0.min(b.0.max(start)), a.1.max(b.1)));
    let (mut lo, mut hi) = (0.0_f64, 0.0_f64);
    for (_, l) in &lines {
        for (_, v) in l {
            lo = lo.min(*v);
            hi = hi.max(*v);
        }
    }
    let pad = ((hi - lo) * 0.08).max(0.5);
    let (lo, hi) = (
        motion::tween(
            ui.ctx(),
            Id::new((&set.id, "perf-lo")),
            (lo - pad) as f32,
            motion::STANDARD,
        ) as f64,
        motion::tween(
            ui.ctx(),
            Id::new((&set.id, "perf-hi")),
            (hi + pad) as f32,
            motion::STANDARD,
        ) as f64,
    );
    let p_ = ui.painter_at(rect);
    let x_of = |d: i64| plot.left() + plot.width() * ((d - d0) as f64 / (d1 - d0).max(1) as f64).clamp(0.0, 1.0) as f32;
    let y_of = |v: f64| plot.bottom() - ((v - lo) / (hi - lo).max(1e-9)) as f32 * plot.height();
    let axis = theme::regular(11.0);
    let grid = Stroke::new(1.0, t.border.gamma_multiply(0.7));
    for v in ticks(lo, hi, plot.height()) {
        let y = y_of(v);
        if v.abs() > 1e-9 {
            p_.hline(plot.x_range(), y, grid);
        }
        p_.text(
            pos2(plot.left() - 8.0, y),
            Align2::RIGHT_CENTER,
            axis_pct(v),
            axis.clone(),
            t.text3,
        );
    }
    p_.hline(plot.x_range(), y_of(0.0), Stroke::new(1.0, t.text3.gamma_multiply(0.7)));
    // Dates under the plot: about one per 90 px.
    if d1 > d0 {
        let n = ((plot.width() / 90.0) as i64).clamp(2, 8);
        let span = d1 - d0;
        let pattern = if span <= 62 * 86_400 { "%-d %b" } else { "%b %Y" };
        for k in 0..=n {
            let d = d0 + span * k / n;
            let z = civil(d).to_zoned(jiff::tz::TimeZone::UTC);
            if let Ok(z) = z {
                let align = match k {
                    0 => Align2::LEFT_TOP,
                    k if k == n => Align2::RIGHT_TOP,
                    _ => Align2::CENTER_TOP,
                };
                p_.text(
                    pos2(x_of(d), plot.bottom() + 6.0),
                    align,
                    crate::i18n::date(&z, pattern),
                    axis.clone(),
                    t.text3,
                );
            }
        }
    }
    // The pointer: the nearest line within reach is picked out.
    let hover = ui
        .ctx()
        .pointer_hover_pos()
        .filter(|h| plot.expand(4.0).contains(*h) && ui.rect_contains_pointer(rect));
    let mut near: Option<(usize, f32)> = None;
    if let Some(h) = hover {
        for (n, (_, l)) in lines.iter().enumerate() {
            let k = l.partition_point(|x| x_of(x.0) < h.x);
            for j in [k.saturating_sub(1), k.min(l.len() - 1)] {
                let dist = (y_of(l[j].1) - h.y).abs();
                if dist < 10.0 && near.is_none_or(|b| dist < b.1) {
                    near = Some((n, dist));
                }
            }
        }
    }
    let focus: Option<Option<usize>> = near.map(|(n, _)| lines[n].0).or_else(|| {
        legend_hover.as_ref().and_then(|key| {
            if set.bench.as_ref().is_some_and(|b| &b.key == key) {
                Some(None)
            } else {
                set.items.iter().position(|i| &i.key == key).map(Some)
            }
        })
    });
    let reveal = Rect::from_min_max(rect.min, pos2(plot.left() + plot.width() * in_k + 2.0, rect.bottom()));
    let lp = ui.painter_at(reveal.intersect(rect));
    for (who, l) in lines.iter().rev() {
        let pts: Vec<Pos2> = l.iter().map(|(d, v)| pos2(x_of(*d), y_of(*v))).collect();
        let dim = focus.is_some_and(|f| f != *who);
        match who {
            None => {
                let c = if dim { with_alpha(t.text, 0.25) } else { t.text };
                lp.extend(egui::Shape::dashed_line(&pts, Stroke::new(1.6, c), 6.0, 4.0));
            }
            Some(k) => {
                let c = color(t, *k);
                let c = if dim { with_alpha(c, 0.18) } else { c };
                let wd = if focus == Some(*who) { 2.4 } else { 1.6 };
                lp.add(egui::Shape::line(pts, Stroke::new(wd, c)));
            }
        }
    }
    // Legend: a row per line (the bench first), click to show or hide.
    let mut legend: Vec<(Option<usize>, &Item)> = Vec::new();
    if let Some(b) = &set.bench {
        legend.push((None, b));
    }
    legend.extend(set.items.iter().enumerate().map(|(k, i)| (Some(k), i)));
    if !with_legend {
        legend.clear();
    }
    if small {
        legend.retain(|(who, it)| match who {
            None => st.shown.get(&it.key).copied().unwrap_or(true),
            Some(k) => on(*k, &it.key),
        });
        legend.truncate(((rect.height() - 8.0) / 24.0).floor().max(1.0) as usize);
    }
    let lrect = Rect::from_min_max(pos2(rect.right() - legend_w, rect.top() + 4.0), rect.max);
    let row_h = 24.0;
    let mut toggled: Option<(String, bool)> = None;
    let mut over: Option<String> = None;
    rows_area(
        ui,
        Id::new((&set.id, "perf-legend")),
        lrect,
        row_h * legend.len() as f32,
        |ui, r| {
            for (n, (who, it)) in legend.iter().enumerate() {
                let row = Rect::from_min_size(pos2(r.left(), r.top() + n as f32 * row_h), vec2(r.width(), row_h));
                if !ui.is_rect_visible(row) {
                    continue;
                }
                let resp = ui.interact(row, Id::new((&set.id, "perf-row", &it.key)), Sense::click());
                let is_on = match who {
                    None => st.shown.get(&it.key).copied().unwrap_or(true),
                    Some(k) => on(*k, &it.key),
                };
                if !small {
                    cursor::mark(ui, Spot::line(&it.key), row);
                }
                let hv = motion::hover(&resp);
                let pr = ui.painter();
                pr.rect_filled(
                    row.shrink2(vec2(0.0, 1.0)),
                    CornerRadius::same(6),
                    with_alpha(t.hover_wash(), hv),
                );
                let c = match who {
                    None => t.text,
                    Some(k) => color(t, *k),
                };
                let dot = pos2(row.left() + 12.0, row.center().y);
                if is_on {
                    pr.circle_filled(dot, 4.0, c);
                } else {
                    pr.circle_stroke(dot, 3.5, Stroke::new(1.2, with_alpha(c, 0.7)));
                }
                let ch = it.change(p);
                let vf = theme::medium(11.5);
                let val = pct(ch);
                let vw = pr.layout_no_wrap(val.clone(), vf.clone(), t.text).size().x;
                let nf = if who.is_none() {
                    theme::semibold(12.0)
                } else {
                    theme::regular(12.0)
                };
                let name = crate::format::elide_to(pr, &it.name, &nf, row.width() - vw - 36.0);
                let tc = if is_on { t.text } else { t.text3 };
                pr.text(
                    pos2(row.left() + 24.0, row.center().y),
                    Align2::LEFT_CENTER,
                    name,
                    nf,
                    tc,
                );
                pr.text(
                    pos2(row.right() - 6.0, row.center().y),
                    Align2::RIGHT_CENTER,
                    val,
                    vf,
                    if is_on { up_down(t, ch) } else { t.text3 },
                );
                if resp.hovered() {
                    over = Some(it.key.clone());
                }
                // On a card a click opens the chart instead.
                if !small {
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.clicked() {
                        toggled = Some((it.key.clone(), !is_on));
                    }
                }
            }
        },
    );
    ui.ctx()
        .data_mut(|d| d.insert_temp(Id::new((&set.id, "perf-legend-hover")), over));
    if let Some((k, v)) = toggled {
        st.shown.insert(k, v);
    }
    // Readout at the pointer's day.
    let h = hover?;
    let tm = d0 + (((h.x - plot.left()) / plot.width()).clamp(0.0, 1.0) as f64 * (d1 - d0) as f64).round() as i64;
    // The nearest close's time, on the longest line.
    let day = lines
        .iter()
        .max_by_key(|(_, l)| l.len())
        .and_then(|(_, l)| l.iter().map(|x| x.0).min_by_key(|x| (x - tm).abs()))
        .unwrap_or(tm);
    let x = x_of(day);
    p_.vline(x, plot.y_range(), Stroke::new(1.0, t.text3));
    let mut vals: Vec<(String, f64, Color32)> = Vec::new();
    for (who, l) in &lines {
        let Some(v) = at(l, day) else { continue };
        if l.first().is_some_and(|f| f.0 > day) {
            continue;
        }
        let (name, c) = match who {
            None => (set.bench.as_ref().map_or(String::new(), |b| b.name.clone()), t.text),
            Some(k) => (set.items[*k].name.clone(), color(t, *k)),
        };
        p_.circle_filled(pos2(x, y_of(v)), 3.5, c);
        vals.push((name, v, c));
    }
    vals.sort_by(|a, b| b.1.total_cmp(&a.1));
    let date = civil(day)
        .to_zoned(jiff::tz::TimeZone::UTC)
        .map(|z| crate::i18n::date(&z, "%a %-d %b %Y"))
        .unwrap_or_default();
    let rows: Vec<(String, String, Color32)> = vals.iter().take(12).map(|(n, v, c)| (n.clone(), pct(*v), *c)).collect();
    if !rows.is_empty() {
        card_dots(ui, t, h, plot, &date, &rows, &vals);
    }
    if let Some((n, _)) = near {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        if ui.input(|i| i.pointer.primary_clicked()) {
            return lines[n].0.map(|k| set.items[k].key.clone());
        }
    }
    None
}

/// Performance's readout: a dot in each line's colour, then name and change.
fn card_dots(
    ui: &Ui,
    t: &Theme,
    at: Pos2,
    bounds: Rect,
    title: &str,
    rows: &[(String, String, Color32)],
    vals: &[(String, f64, Color32)],
) {
    let p = ui
        .ctx()
        .layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("analysis-card")));
    let nf = theme::medium(12.0);
    let mut wd = p
        .layout_no_wrap(title.to_string(), theme::regular(11.5), t.text3)
        .size()
        .x;
    for (n, v, _) in vals.iter().take(rows.len()) {
        let a = p.layout_no_wrap(n.clone(), nf.clone(), t.text).size().x;
        let b = p.layout_no_wrap(pct(*v), nf.clone(), t.text).size().x;
        wd = wd.max(a + b + 44.0);
    }
    let wd = (wd + 24.0).clamp(150.0, 280.0);
    let row = 20.0;
    let h = 12.0 + row * rows.len() as f32 + 30.0;
    let screen = ui.ctx().content_rect();
    let mut pos = pos2(at.x + 14.0, at.y - h / 2.0);
    if pos.x + wd > bounds.right().min(screen.right()) - 4.0 {
        pos.x = at.x - 14.0 - wd;
    }
    pos.y = pos
        .y
        .clamp(screen.top() + 4.0, (screen.bottom() - h - 4.0).max(screen.top() + 4.0));
    let r = Rect::from_min_size(pos, vec2(wd, h));
    p.rect_filled(
        r.translate(vec2(0.0, 6.0)).expand(2.0),
        CornerRadius::same(12),
        Color32::from_black_alpha(if t.dark { 60 } else { 18 }),
    );
    p.rect(
        r,
        CornerRadius::same(8),
        t.elevated,
        Stroke::new(1.0, t.border),
        egui::StrokeKind::Inside,
    );
    for (k, (n, v, c)) in vals.iter().take(rows.len()).enumerate() {
        let cy = r.top() + 12.0 + row * (k as f32 + 0.5);
        p.circle_filled(pos2(r.left() + 16.0, cy), 4.0, *c);
        let name = crate::format::elide_to(&p, n, &nf, wd - 90.0);
        p.text(pos2(r.left() + 26.0, cy), Align2::LEFT_CENTER, name, nf.clone(), t.text);
        p.text(
            pos2(r.right() - 12.0, cy),
            Align2::RIGHT_CENTER,
            pct(*v),
            nf.clone(),
            up_down(t, *v),
        );
    }
    p.text(
        pos2(r.center().x, r.bottom() - 10.0),
        Align2::CENTER_BOTTOM,
        title,
        theme::regular(11.5),
        t.text3,
    );
}

// ------------------------------------------------------------ ranking

fn ranking(ui: &mut Ui, t: &Theme, set: &Set, p: Period, rect: Rect) -> Option<String> {
    let mut rows: Vec<(usize, f64)> = set
        .items
        .iter()
        .enumerate()
        .map(|(k, i)| (k, i.change(p)))
        .filter(|(_, c)| c.is_finite())
        .collect();
    rows.sort_by(|a, b| b.1.total_cmp(&a.1));
    if rows.is_empty() {
        return None;
    }
    let small = preview(ui);
    // A card shows the leaders and the laggards that fit.
    if small {
        let fit = ((rect.height() - 22.0) / 20.0).floor().max(2.0) as usize;
        if rows.len() > fit {
            let top = fit.div_ceil(2);
            let bottom = rows.split_off(rows.len() - (fit - top));
            rows.truncate(top);
            rows.extend(bottom);
        }
    }
    let in_k = entrance(ui, (&set.id, "rank", p));
    let bench = set.bench.as_ref().map(|b| b.change(p)).filter(|c| c.is_finite());
    let name_font = theme::regular(12.5);
    let label_w = rows
        .iter()
        .map(|(k, _)| {
            ui.painter()
                .layout_no_wrap(set.items[*k].name.clone(), name_font.clone(), t.text)
                .size()
                .x
        })
        .fold(0.0_f32, f32::max)
        .min(rect.width() * 0.3)
        .min(170.0);
    let top_pad = if bench.is_some() { 22.0 } else { 4.0 };
    let area = Rect::from_min_max(rect.min + vec2(0.0, top_pad), rect.max);
    let row_h = (area.height() / rows.len() as f32).clamp(if small { 18.0 } else { 22.0 }, 34.0);
    let total_h = row_h * rows.len() as f32;
    let mx = rows
        .iter()
        .map(|r| r.1.abs())
        .chain(bench.map(f64::abs))
        .fold(0.0_f64, f64::max)
        .max(1e-9);
    let any_neg = rows.iter().any(|r| r.1 < 0.0);
    let any_pos = rows.iter().any(|r| r.1 > 0.0);
    let value_w = 62.0;
    let mut clicked = None;
    let hover_id = Id::new((&set.id, "rank-hover"));
    let mut hovered: Option<(usize, Pos2)> = None;
    let bars_l = area.left() + label_w + 14.0 + if any_neg { value_w } else { 0.0 };
    let bars_r = area.right() - 14.0 - if any_pos { value_w } else { 0.0 };
    let zero = if any_neg && any_pos {
        bars_l + (bars_r - bars_l) / 2.0
    } else if any_neg {
        bars_r
    } else {
        bars_l
    };
    let half = if any_neg && any_pos {
        (bars_r - bars_l) / 2.0
    } else {
        bars_r - bars_l
    };
    // The bench's change as a dashed line, named above.
    if let (Some(b), Some(bi)) = (bench, set.bench.as_ref()) {
        let x = zero + (b / mx) as f32 * half * in_k;
        let pr = ui.painter_at(rect);
        let bottom = (area.top() + total_h).min(rect.bottom());
        pr.extend(egui::Shape::dashed_line(
            &[pos2(x, area.top()), pos2(x, bottom)],
            Stroke::new(1.0, t.text3),
            4.0,
            3.0,
        ));
        pr.text(
            pos2(x, rect.top() + 2.0),
            if b >= 0.0 { Align2::LEFT_TOP } else { Align2::RIGHT_TOP },
            format!("{}  {}", bi.name, pct(b)),
            theme::regular(11.0),
            t.text3,
        );
    }
    rows_area(ui, Id::new((&set.id, "rank")), area, total_h, |ui, r| {
        let pr = ui.painter().clone();
        pr.vline(zero, r.top()..=r.top() + total_h, Stroke::new(1.0, t.border));
        for (rank, (k, ch)) in rows.iter().enumerate() {
            let it = &set.items[*k];
            let target = r.top() + rank as f32 * row_h;
            let y = motion::tween(
                ui.ctx(),
                Id::new((&set.id, "rank-y", &it.key)),
                target - r.top(),
                motion::STANDARD,
            ) + r.top();
            let row = Rect::from_min_size(pos2(r.left(), y), vec2(r.width(), row_h));
            if !ui.is_rect_visible(row) {
                continue;
            }
            let resp = ui.interact(row, Id::new((&set.id, "rank-row", &it.key)), Sense::click());
            let hv = motion::hover(&resp);
            pr.rect_filled(
                row.shrink2(vec2(0.0, 1.0)),
                CornerRadius::same(6),
                with_alpha(t.hover_wash(), hv),
            );
            let name = crate::format::elide_to(&pr, &it.name, &name_font, label_w);
            pr.text(
                pos2(r.left() + label_w + 4.0, row.center().y),
                Align2::RIGHT_CENTER,
                name,
                name_font.clone(),
                t.text,
            );
            let wd = motion::tween(
                ui.ctx(),
                Id::new((&set.id, "rank-w", &it.key)),
                (ch.abs() / mx) as f32 * half,
                motion::STANDARD,
            ) * in_k;
            let bh = (row_h - 10.0).clamp(10.0, 20.0);
            let bar = if *ch >= 0.0 {
                Rect::from_min_size(pos2(zero, row.center().y - bh / 2.0), vec2(wd.max(1.5), bh))
            } else {
                Rect::from_min_size(
                    pos2(zero - wd.max(1.5), row.center().y - bh / 2.0),
                    vec2(wd.max(1.5), bh),
                )
            };
            let fill = crate::overview::fill_alone(t, *ch, p);
            pr.rect_filled(bar, CornerRadius::same(4), lerp_color(fill, t.text, 0.08 * hv));
            let (vx, align) = if *ch >= 0.0 {
                (bar.right() + 8.0, Align2::LEFT_CENTER)
            } else {
                (bar.left() - 8.0, Align2::RIGHT_CENTER)
            };
            pr.text(
                pos2(vx, row.center().y),
                align,
                pct(*ch),
                theme::medium(12.0),
                up_down(t, *ch),
            );
            if resp.hovered() {
                hovered = Some((*k, resp.hover_pos().unwrap_or(row.center())));
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                clicked = Some(it.key.clone());
            }
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(hover_id, hovered.map(|h| h.0)));
    if let Some((k, at)) = hovered {
        let it = &set.items[k];
        card(ui, t, at, rect, &it.name, "", &item_rows(t, set, it, p));
    }
    clicked
}

// ------------------------------------------------------------ returns grid

fn returns(ui: &mut Ui, t: &Theme, set: &Set, sort: Period, rect: Rect) -> Option<String> {
    let mut order: Vec<usize> = (0..set.items.len()).collect();
    order.sort_by(|a, b| {
        let (x, y) = (set.items[*a].change(sort), set.items[*b].change(sort));
        match (x.is_finite(), y.is_finite()) {
            (true, true) => y.total_cmp(&x),
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => std::cmp::Ordering::Equal,
        }
    });
    let in_k = entrance(ui, (&set.id, "returns"));
    let name_font = theme::regular(12.5);
    // A card shows the top and the bottom that fit.
    if preview(ui) {
        let fit = ((rect.height() - 34.0) / 24.0).floor().max(3.0) as usize - usize::from(set.bench.is_some());
        if order.len() > fit {
            let top = fit.div_ceil(2);
            let bottom = order.split_off(order.len() - (fit - top));
            order.truncate(top);
            order.extend(bottom);
        }
    }
    let mut names: Vec<&Item> = order.iter().map(|k| &set.items[*k]).collect();
    if let Some(b) = &set.bench {
        names.insert(0, b);
    }
    let label_w = names
        .iter()
        .map(|it| {
            ui.painter()
                .layout_no_wrap(it.name.clone(), name_font.clone(), t.text)
                .size()
                .x
        })
        .fold(0.0_f32, f32::max)
        .min(rect.width() * 0.28)
        .min(170.0);
    let head_h = 24.0;
    let cols = Period::ALL.len() as f32;
    let left = rect.left() + label_w + 14.0;
    let cw = ((rect.right() - 8.0 - left) / cols).max(30.0);
    let pr = ui.painter_at(rect);
    for (j, p) in Period::ALL.iter().enumerate() {
        let x = left + cw * (j as f32 + 0.5);
        let on = *p == sort;
        pr.text(
            pos2(x, rect.top() + head_h / 2.0),
            Align2::CENTER_CENTER,
            tr(p.label()),
            if on { theme::semibold(12.0) } else { theme::medium(12.0) },
            if on { t.text } else { t.text3 },
        );
        if on {
            pr.hline(
                (x - 10.0)..=(x + 10.0),
                rect.top() + head_h - 2.0,
                Stroke::new(2.0, t.accent),
            );
        }
    }
    let area = Rect::from_min_max(pos2(rect.left(), rect.top() + head_h + 2.0), rect.max);
    let row_h = (area.height() / names.len() as f32).clamp(24.0, 34.0);
    let gap = if set.bench.is_some() { 6.0 } else { 0.0 };
    let total = row_h * names.len() as f32 + gap;
    let mut clicked = None;
    let mut hovered: Option<(usize, usize, Pos2)> = None;
    rows_area(ui, Id::new((&set.id, "returns")), area, total, |ui, r| {
        let pr = ui.painter().clone();
        for (n, it) in names.iter().enumerate() {
            let is_bench = set.bench.is_some() && n == 0;
            let y = r.top() + n as f32 * row_h + if n > 0 { gap } else { 0.0 };
            let row = Rect::from_min_size(pos2(r.left(), y), vec2(r.width(), row_h));
            if !ui.is_rect_visible(row) {
                continue;
            }
            let resp = ui.interact(row, Id::new((&set.id, "ret-row", &it.key, n)), Sense::click());
            let nf = if is_bench {
                theme::semibold(12.5)
            } else {
                name_font.clone()
            };
            let name = crate::format::elide_to(&pr, &it.name, &nf, label_w);
            pr.text(
                pos2(r.left() + label_w + 4.0, row.center().y),
                Align2::RIGHT_CENTER,
                name,
                nf,
                t.text,
            );
            let a = (in_k * (names.len() as f32 + 7.0) - n as f32 * 0.6).clamp(0.0, 1.0);
            for (j, p) in Period::ALL.iter().enumerate() {
                let cell = Rect::from_min_size(pos2(left + cw * j as f32, y), vec2(cw, row_h)).shrink(1.5);
                let v = it.change(*p);
                let fill = crate::overview::fill(t, v, *p);
                let over = resp
                    .hover_pos()
                    .is_some_and(|h| cell.expand(1.5).x_range().contains(h.x));
                let fill = if over { lerp_color(fill, t.text, 0.12) } else { fill };
                pr.rect_filled(cell, CornerRadius::same(5), with_alpha(fill, a));
                if cell.width() > 36.0 {
                    let dp = if cell.width() > 54.0 { 1 } else { 0 };
                    let s = if v.is_finite() {
                        format!("{}{:.dp$}%", if v > 0.0 { "+" } else { "" }, v)
                    } else {
                        "—".into()
                    };
                    pr.text(
                        cell.center(),
                        Align2::CENTER_CENTER,
                        s,
                        if is_bench {
                            theme::semibold(12.0)
                        } else {
                            theme::medium(12.0)
                        },
                        with_alpha(crate::overview::ink(t, fill), a),
                    );
                }
                if over && let Some(h) = resp.hover_pos() {
                    hovered = Some((n, j, h));
                }
            }
            if !is_bench && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                clicked = Some(it.key.clone());
            }
        }
    });
    if let Some((n, j, at)) = hovered {
        let it = names[n];
        let p = Period::ALL[j];
        let mut rows = vec![(
            trf!("Change {}", tr(p.label())),
            pct(it.change(p)),
            up_down(t, it.change(p)),
        )];
        if let Some(b) = set.bench.as_ref().filter(|b| b.key != it.key) {
            let d = it.change(p) - b.change(p);
            if d.is_finite() {
                rows.push((trf!("Against {}", b.name), pct(d), up_down(t, d)));
            }
        }
        card(ui, t, at, rect, &it.name, "", &rows);
    }
    clicked
}

// ------------------------------------------------------------ rotation

/// Weekly closes: the last close of each week (weeks start on Monday).
fn weekly(h: &[(i64, f64)]) -> Vec<(i64, f64)> {
    let mut out: Vec<(i64, f64)> = Vec::new();
    for (d, v) in h {
        let wk = (day(*d) + 3).div_euclid(7);
        match out.last_mut() {
            Some(l) if l.0 == wk => l.1 = *v,
            _ => out.push((wk, *v)),
        }
    }
    out
}

const RRG_RATIO: usize = 10;
const RRG_MOM: usize = 5;
const RRG_TAIL: usize = 6;

/// The last `RRG_TAIL` points of (RS-Ratio, RS-Momentum): strength
/// against the bench over its 10-week average, and that over its own
/// 5-week average, both around 100.
pub fn rrg(item: &[(i64, f64)], bench: &[(i64, f64)]) -> Vec<(f64, f64)> {
    let (a, b) = (weekly(item), weekly(bench));
    let bm: HashMap<i64, f64> = b.into_iter().collect();
    let rs: Vec<f64> = a
        .iter()
        .filter_map(|(wk, v)| bm.get(wk).filter(|x| **x > 0.0).map(|x| 100.0 * v / x))
        .collect();
    if rs.len() < RRG_RATIO + RRG_MOM + 1 {
        return Vec::new();
    }
    let sma = |v: &[f64], i: usize, n: usize| v[i + 1 - n..=i].iter().sum::<f64>() / n as f64;
    let ratio: Vec<f64> = (RRG_RATIO - 1..rs.len())
        .map(|i| 100.0 * rs[i] / sma(&rs, i, RRG_RATIO))
        .collect();
    let mom: Vec<(f64, f64)> = (RRG_MOM - 1..ratio.len())
        .map(|i| (ratio[i], 100.0 * ratio[i] / sma(&ratio, i, RRG_MOM)))
        .collect();
    mom[mom.len().saturating_sub(RRG_TAIL)..].to_vec()
}

fn rotation(ui: &mut Ui, t: &Theme, set: &Set, rect: Rect) -> Option<String> {
    let bench = bench_line(set);
    let tails: Vec<(usize, Vec<(f64, f64)>)> = set
        .items
        .iter()
        .enumerate()
        .map(|(k, i)| (k, rrg(&i.history, &bench)))
        .filter(|(_, v)| v.len() >= 2)
        .collect();
    if tails.is_empty() {
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        c.add_space((rect.height() * 0.3).max(0.0));
        w::empty_state(
            &mut c,
            t,
            crate::icons::ph::CHART_SCATTER,
            tr("Not enough weeks of history yet"),
        );
        return None;
    }
    let in_k = entrance(ui, (&set.id, "rrg"));
    // A card has no scales: the plot takes it all.
    let small = preview(ui);
    let plot = if small {
        rect.shrink(2.0)
    } else {
        Rect::from_min_max(rect.min + vec2(46.0, 22.0), rect.max - vec2(10.0, 22.0))
    };
    // Each axis reaches just past the farthest point drawn: every head,
    // and the tails of the biggest few (the rest are drawn as a dot), so
    // nothing is pinned to an edge and many dots still spread out.
    let tails_for = if small { 6 } else { 12 };
    let span = |f: fn(&(f64, f64)) -> f64| {
        tails
            .iter()
            .flat_map(|(k, v)| {
                let from = if *k < tails_for { 0 } else { v.len().saturating_sub(1) };
                v[from..].iter()
            })
            .map(|p| (f(p) - 100.0).abs())
            .fold(0.25_f64, f64::max)
            * 1.15
    };
    let tw = |name: &str, v: f64| {
        motion::tween(
            ui.ctx(),
            Id::new((&set.id, "rrg-reach", name)),
            v as f32,
            motion::STANDARD,
        ) as f64
    };
    let (reach_x, reach_y) = (tw("x", span(|p| p.0)), tw("y", span(|p| p.1)));
    let c = plot.center();
    let x_of = |v: f64| c.x + (((v - 100.0) / reach_x) as f32).clamp(-0.98, 0.98) * plot.width() / 2.0;
    let y_of = |v: f64| c.y - (((v - 100.0) / reach_y) as f32).clamp(-0.98, 0.98) * plot.height() / 2.0;
    let pr = ui.painter_at(rect);
    let quads = [
        (
            tr("Leading"),
            t.up(),
            Rect::from_min_max(pos2(c.x, plot.top()), pos2(plot.right(), c.y)),
            Align2::RIGHT_TOP,
        ),
        (
            tr("Weakening"),
            t.warn,
            Rect::from_min_max(c, plot.max),
            Align2::RIGHT_BOTTOM,
        ),
        (
            tr("Lagging"),
            t.down(),
            Rect::from_min_max(pos2(plot.left(), c.y), pos2(c.x, plot.bottom())),
            Align2::LEFT_BOTTOM,
        ),
        (
            tr("Improving"),
            t.text2,
            Rect::from_min_max(plot.min, c),
            Align2::LEFT_TOP,
        ),
    ];
    // Names keep clear of the corners' names and of one another.
    let mut taken: Vec<Rect> = Vec::new();
    for (name, col, r, align) in quads {
        pr.rect_filled(r, CornerRadius::ZERO, with_alpha(col, if t.dark { 0.05 } else { 0.06 }));
        let at = match align {
            Align2::RIGHT_TOP => r.right_top() + vec2(-10.0, 8.0),
            Align2::RIGHT_BOTTOM => r.right_bottom() + vec2(-10.0, -8.0),
            Align2::LEFT_BOTTOM => r.left_bottom() + vec2(10.0, -8.0),
            _ => r.left_top() + vec2(10.0, 8.0),
        };
        taken.push(pr.text(at, align, name, theme::semibold(12.0), with_alpha(col, 0.85)));
    }
    let line = Stroke::new(1.0, t.border);
    pr.hline(plot.x_range(), c.y, line);
    pr.vline(c.x, plot.y_range(), line);
    let axis = theme::regular(11.0);
    // A small one keeps to the quarters' names.
    let roomy = plot.width() >= 320.0 && plot.height() >= 160.0;
    if roomy && !small {
        pr.text(
            pos2(plot.right(), plot.bottom() + 6.0),
            Align2::RIGHT_TOP,
            tr("Relative strength →"),
            axis.clone(),
            t.text3,
        );
        pr.text(
            pos2(rect.left() + 2.0, rect.top() + 2.0),
            Align2::LEFT_TOP,
            tr("Momentum ↑"),
            axis.clone(),
            t.text3,
        );
    }
    for k in [-0.5, 0.0, 0.5] {
        if !roomy || small {
            break;
        }
        let (vx, vy) = (100.0 + reach_x * k, 100.0 + reach_y * k);
        pr.text(
            pos2(x_of(vx), plot.bottom() + 6.0),
            Align2::CENTER_TOP,
            format!("{vx:.1}"),
            axis.clone(),
            t.text3,
        );
        pr.text(
            pos2(plot.left() - 8.0, y_of(vy)),
            Align2::RIGHT_CENTER,
            format!("{vy:.1}"),
            axis.clone(),
            t.text3,
        );
    }
    // The pointer picks the nearest head (or tail point).
    let hover = ui
        .ctx()
        .pointer_hover_pos()
        .filter(|h| plot.contains(*h) && ui.rect_contains_pointer(rect));
    let pt = |x: f64, y: f64| {
        let p = pos2(x_of(x), y_of(y));
        c + (p - c) * in_k
    };
    let mut near: Option<(usize, f32)> = None;
    if let Some(h) = hover {
        for (n, (_, v)) in tails.iter().enumerate() {
            for (j, (x, y)) in v.iter().enumerate() {
                let d = pt(*x, *y).distance(h) - if j + 1 == v.len() { 4.0 } else { 0.0 };
                if d < 14.0 && near.is_none_or(|b| d < b.1) {
                    near = Some((n, d));
                }
            }
        }
    }
    // The biggest few keep their tails (the rest are a dot each, so many
    // stay readable); names go where they don't run into anything, the
    // biggest first. The one under the pointer is drawn last, on top.
    let names_for = if small { 8 } else { 24 };
    let mut order: Vec<usize> = (0..tails.len()).collect();
    if let Some((h, _)) = near {
        order.retain(|n| *n != h);
        order.push(h);
    }
    let heads: Vec<Pos2> = tails
        .iter()
        .map(|(_, v)| v.last().map_or(c, |(x, y)| pt(*x, *y)))
        .collect();
    for (n, (k, v)) in order.iter().map(|n| (*n, &tails[*n])) {
        let dim = near.is_some_and(|(m, _)| m != n);
        let hot = near.is_some_and(|(m, _)| m == n);
        let col = color(t, *k);
        let col = if dim { with_alpha(col, 0.2) } else { col };
        if *k < tails_for || hot {
            let pts: Vec<Pos2> = v.iter().map(|(x, y)| pt(*x, *y)).collect();
            pr.add(egui::Shape::line(pts.clone(), Stroke::new(1.4, with_alpha(col, 0.7))));
            for q in pts.iter().rev().skip(1) {
                pr.circle_filled(*q, 2.0, with_alpha(col, 0.6));
            }
        }
        let r = if hot {
            6.5
        } else if *k < tails_for {
            5.0
        } else {
            3.5
        };
        pr.circle_filled(heads[n], r, col);
    }
    for &h in &heads {
        taken.push(Rect::from_center_size(h, vec2(8.0, 8.0)));
    }
    for n in order {
        let (k, _) = &tails[n];
        let hot = near.is_some_and(|(m, _)| m == n);
        if near.is_some() && !hot || (!hot && *k >= names_for) {
            continue;
        }
        let it = &set.items[*k];
        let f = if hot {
            theme::semibold(11.5)
        } else {
            theme::regular(11.0)
        };
        let g = pr.layout_no_wrap(it.name.clone(), f, t.text);
        let sz = g.size();
        let head = heads[n];
        let spots = [
            Rect::from_min_size(head + vec2(7.0, -sz.y - 3.0), sz),
            Rect::from_min_size(head + vec2(7.0, 3.0), sz),
            Rect::from_min_size(head + vec2(-7.0 - sz.x, -sz.y - 3.0), sz),
            Rect::from_min_size(head + vec2(-7.0 - sz.x, 3.0), sz),
        ];
        let inside = |r: &Rect| plot.contains_rect(*r);
        let free = spots
            .iter()
            .find(|r| inside(r) && !taken.iter().any(|o| o.expand(1.5).intersects(**r)))
            .or_else(|| hot.then(|| spots.iter().find(|r| inside(r)).unwrap_or(&spots[0])));
        if let Some(r) = free {
            taken.push(*r);
            if hot {
                pr.rect_filled(r.expand(2.0), CornerRadius::same(4), with_alpha(t.elevated, 0.9));
            }
            pr.galley(r.min, g, t.text);
        }
    }
    let (n, _) = near?;
    let (k, v) = &tails[n];
    let it = &set.items[*k];
    let (x, y) = *v.last()?;
    let quad = match (x >= 100.0, y >= 100.0) {
        (true, true) => tr("Leading"),
        (true, false) => tr("Weakening"),
        (false, false) => tr("Lagging"),
        (false, true) => tr("Improving"),
    };
    let rows = vec![
        (tr("Relative strength").to_string(), format!("{x:.2}"), t.text),
        (tr("Momentum").to_string(), format!("{y:.2}"), t.text),
    ];
    card(ui, t, pt(x, y), rect, &it.name, quad, &rows);
    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    ui.input(|i| i.pointer.primary_clicked()).then(|| it.key.clone())
}

// ------------------------------------------------------------ correlation

/// At most this many (the biggest): a bigger grid can't be read.
const CORR_MAX: usize = 20;

/// Pearson correlation of daily changes, over the days both moved.
pub fn correlation_of(a: &[(i64, f64)], b: &[(i64, f64)]) -> f64 {
    let ra: HashMap<i64, f64> = a.windows(2).map(|w| (day(w[1].0), w[1].1 / w[0].1 - 1.0)).collect();
    let pairs: Vec<(f64, f64)> = b
        .windows(2)
        .filter_map(|w| ra.get(&day(w[1].0)).map(|x| (*x, w[1].1 / w[0].1 - 1.0)))
        .filter(|(x, y)| x.is_finite() && y.is_finite())
        .collect();
    if pairs.len() < 5 {
        return f64::NAN;
    }
    let n = pairs.len() as f64;
    let (mx, my) = pairs.iter().fold((0.0, 0.0), |s, p| (s.0 + p.0 / n, s.1 + p.1 / n));
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for (x, y) in &pairs {
        sxy += (x - mx) * (y - my);
        sxx += (x - mx).powi(2);
        syy += (y - my).powi(2);
    }
    if sxx <= 0.0 || syy <= 0.0 {
        return f64::NAN;
    }
    sxy / (sxx * syy).sqrt()
}

fn correlation(ui: &mut Ui, t: &Theme, set: &Set, p: Period, rect: Rect) -> Option<String> {
    let now = now();
    let picked: Vec<usize> = (0..set.items.len())
        .filter(|k| set.items[*k].history.len() > 5)
        .take(if preview(ui) { CORR_MAX / 2 } else { CORR_MAX })
        .collect();
    let n = picked.len();
    if n < 2 {
        return None;
    }
    let wins: Vec<&[(i64, f64)]> = picked
        .iter()
        .map(|k| {
            let h = &set.items[*k].history;
            window(h, p, set.asof(h, now))
        })
        .collect();
    // Worked out once per set and period.
    let key = Id::new((&set.id, "corr", p, n));
    let m: std::sync::Arc<Vec<f64>> = match ui.ctx().data(|d| d.get_temp::<std::sync::Arc<Vec<f64>>>(key)) {
        Some(m) if m.len() == n * n => m,
        _ => {
            let mut m = vec![1.0; n * n];
            for i in 0..n {
                for j in 0..i {
                    let c = correlation_of(wins[i], wins[j]);
                    m[i * n + j] = c;
                    m[j * n + i] = c;
                }
            }
            let m = std::sync::Arc::new(m);
            ui.ctx().data_mut(|d| d.insert_temp(key, m.clone()));
            m
        }
    };
    let in_k = entrance(ui, (&set.id, "corr", p));
    let name_font = theme::regular(12.0);
    let label_w = picked
        .iter()
        .map(|k| {
            ui.painter()
                .layout_no_wrap(set.items[*k].name.clone(), name_font.clone(), t.text)
                .size()
                .x
        })
        .fold(0.0_f32, f32::max)
        .min(if preview(ui) { 110.0 } else { 150.0 });
    let bottom_h = 18.0;
    // Room for the names and the colour scale (narrow on a card).
    let avail_w = rect.width() - label_w - 24.0 - if preview(ui) { 56.0 } else { 120.0 };
    let cs = ((rect.height() - bottom_h - 8.0) / n as f32)
        .min(avail_w / n as f32)
        .clamp(10.0, 60.0);
    // Names shrink with the cells, and give way when too small to read.
    let names = cs >= 11.0;
    let name_font = theme::regular(if cs < 18.0 { 10.0 } else { 12.0 });
    let label_w = if names { label_w } else { 0.0 };
    let left = rect.left() + label_w + 12.0;
    let top = rect.top() + 4.0;
    let pr = ui.painter_at(rect);
    let neutral = if t.dark {
        lerp_color(t.card, t.border, 0.85)
    } else {
        lerp_color(t.border, t.text3, 0.35)
    };
    let shade = |c: f64| {
        if !c.is_finite() {
            return neutral;
        }
        let end = if c >= 0.0 { t.up() } else { t.down() };
        if !t.dark {
            return crate::overview::light_fill(end, c.abs() as f32);
        }
        let k = c.abs().clamp(0.0, 1.0).powf(1.2) as f32;
        lerp_color(neutral, lerp_color(end, Color32::BLACK, 0.2), k * 0.9)
    };
    let hover = ui.ctx().pointer_hover_pos().filter(|_| ui.rect_contains_pointer(rect));
    let cell_at = |h: Pos2| -> Option<(usize, usize)> {
        let i = ((h.y - top) / cs).floor();
        let j = ((h.x - left) / cs).floor();
        (i >= 0.0 && j >= 0.0 && (i as usize) < n && (j as usize) <= i as usize).then_some((i as usize, j as usize))
    };
    let hot = hover.and_then(cell_at);
    for i in 0..n {
        let it = &set.items[picked[i]];
        let lit = hot.is_some_and(|(a, b)| a == i || b == i);
        if names {
            let name = crate::format::elide_to(&pr, &it.name, &name_font, label_w);
            pr.text(
                pos2(left - 8.0, top + cs * (i as f32 + 0.5)),
                Align2::RIGHT_CENTER,
                name,
                name_font.clone(),
                if lit { t.text } else { t.text2 },
            );
        }
        for j in 0..=i {
            let r = Rect::from_min_size(pos2(left + cs * j as f32, top + cs * i as f32), vec2(cs, cs)).shrink(1.0);
            let a = (in_k * 2.0 - (i + j) as f32 / (2 * n) as f32).clamp(0.0, 1.0);
            if i == j {
                pr.rect_filled(r, CornerRadius::same(3), with_alpha(t.hover_wash(), a));
                continue;
            }
            let c = m[i * n + j];
            let fill = shade(c);
            let fill = if hot == Some((i, j)) {
                lerp_color(fill, t.text, 0.15)
            } else {
                fill
            };
            pr.rect_filled(r, CornerRadius::same(4), with_alpha(fill, a));
            if cs >= 34.0 && c.is_finite() {
                pr.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    format!("{c:.2}"),
                    theme::regular(11.0),
                    with_alpha(crate::overview::ink(t, fill), a),
                );
            }
        }
    }
    // Column names under the grid: the first few letters, as much as fits.
    for j in 0..n {
        if !names {
            break;
        }
        let it = &set.items[picked[j]];
        let lit = hot.is_some_and(|(a, b)| a == j || b == j);
        let f = theme::regular(10.5);
        let s = crate::format::elide_to(&pr, &it.name, &f, cs - 2.0);
        let s = if s.is_empty() {
            it.name.chars().take(1).collect()
        } else {
            s
        };
        pr.text(
            pos2(left + cs * (j as f32 + 0.5), top + cs * n as f32 + 4.0),
            Align2::CENTER_TOP,
            s,
            f,
            if lit { t.text } else { t.text3 },
        );
    }
    // The scale, on the right.
    let lx = left + cs * n as f32 + 24.0;
    if lx + 44.0 < rect.right() {
        let bar = Rect::from_min_size(
            pos2(lx, top + 6.0),
            vec2(12.0, (cs * n as f32 * 0.6).clamp(60.0, 180.0)),
        );
        let steps = 24;
        for s in 0..steps {
            let v = 1.0 - 2.0 * s as f64 / (steps - 1) as f64;
            let y0 = bar.top() + bar.height() * s as f32 / steps as f32;
            pr.rect_filled(
                Rect::from_min_size(
                    pos2(bar.left(), y0),
                    vec2(bar.width(), bar.height() / steps as f32 + 0.5),
                ),
                CornerRadius::ZERO,
                shade(v),
            );
        }
        for (v, y) in [(1.0, bar.top()), (0.0, bar.center().y), (-1.0, bar.bottom())] {
            pr.text(
                pos2(bar.right() + 6.0, y),
                Align2::LEFT_CENTER,
                format!("{v:.0}"),
                theme::regular(11.0),
                t.text3,
            );
        }
        if set.items.len() > n {
            let r = pr.text(
                pos2(bar.left(), bar.bottom() + 16.0),
                Align2::LEFT_TOP,
                crate::icons::ph::INFO,
                theme::regular(13.0),
                t.text3,
            );
            let resp = ui.interact(r.expand(3.0), Id::new((&set.id, "corr-info")), Sense::hover());
            resp.tip(trf!("The {n} largest"));
        }
    }
    let (i, j) = hot?;
    if i == j {
        return None;
    }
    let (a, b) = (&set.items[picked[i]], &set.items[picked[j]]);
    let c = m[i * n + j];
    let rows = vec![(
        tr("Correlation").to_string(),
        if c.is_finite() { format!("{c:.2}") } else { "—".into() },
        t.text,
    )];
    card(
        ui,
        t,
        hover?,
        rect,
        &format!("{}  ·  {}", a.name, b.name),
        tr(p.label()),
        &rows,
    );
    None
}

// ------------------------------------------------------------ valuation

fn valuation(ui: &mut Ui, t: &Theme, set: &Set, p: Period, st: &mut ChartState, rect: Rect) -> Option<String> {
    let metrics = valuation_metrics(set);
    if metrics.is_empty() {
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        c.add_space((rect.height() * 0.3).max(0.0));
        w::empty_state(
            &mut c,
            t,
            crate::icons::ph::CHART_SCATTER,
            tr("No valuation numbers yet"),
        );
        return None;
    }
    // The measure picked, or the first there is while it hasn't loaded
    // (the pick itself is kept: P/E comes back once the numbers do).
    let mut metric = if metrics.contains(&st.metric) {
        st.metric
    } else {
        metrics[0]
    };
    // The measure across, picked where its name would be (a card shows
    // the one picked, by name).
    let small = preview(ui);
    let bar = Rect::from_min_size(rect.min, vec2(rect.width(), 30.0));
    if small {
        ui.painter_at(rect).text(
            pos2(rect.right() - 2.0, rect.top() + 2.0),
            Align2::RIGHT_TOP,
            tr(metric.name()),
            theme::regular(11.0),
            t.text3,
        );
    } else {
        let mut c = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        w::combo(("analysis-metric", &set.id))
            .selected_text(tr(metric.name()))
            .width(150.0)
            .show_ui(&mut c, |ui| {
                for m in &metrics {
                    if w::option_value(ui, &mut metric, *m, tr(m.name())).clicked() {
                        st.metric = *m;
                    }
                }
            });
    }

    let pts: Vec<(usize, f64, f64)> = set
        .items
        .iter()
        .enumerate()
        .filter_map(|(k, it)| {
            let x = *it.values.get(&metric)?;
            let y = it.change(p);
            (x.is_finite() && y.is_finite()).then_some((k, x, y))
        })
        .collect();
    if pts.is_empty() {
        return None;
    }
    let in_k = entrance(ui, (&set.id, "val"));
    let frame = Rect::from_min_max(
        rect.min + vec2(52.0, if small { 22.0 } else { 42.0 }),
        rect.max - vec2(16.0, 24.0),
    );
    if frame.width() < 100.0 || frame.height() < 70.0 {
        return None;
    }
    // Many bubbles get smaller ones, so they don't pile up.
    let crowd = (pts_count(set, metric, p) as f32).max(1.0);
    let r_max = (frame.width().min(frame.height()) * 0.09 * (12.0 / crowd).sqrt().clamp(0.45, 1.0)).clamp(8.0, 34.0);
    // Bubbles stay inside the frame.
    let plot = frame.shrink(r_max * 0.8);
    // Ratios run away (a P/E of 900): the axis keeps to the middle 90%
    // once there are enough, and the rest sit at its edge.
    let span = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        let q = |f: f64| v[((v.len() - 1) as f64 * f).round() as usize];
        let (lo, hi) = if v.len() >= 10 {
            (q(0.05), q(0.95))
        } else {
            (v[0], v[v.len() - 1])
        };
        let pad = ((hi - lo) * 0.1).max(hi.abs().max(1.0) * 0.02);
        (lo - pad, hi + pad)
    };
    let (x0, x1) = span(pts.iter().map(|p| p.1).collect());
    let (y0, y1) = span(pts.iter().map(|p| p.2).chain([0.0]).collect());
    let tw = |name: &str, v: f64| {
        motion::tween(ui.ctx(), Id::new((&set.id, "val-ax", name)), v as f32, motion::STANDARD) as f64
    };
    let (x0, x1, y0, y1) = (tw("x0", x0), tw("x1", x1), tw("y0", y0), tw("y1", y1));
    let x_of = |v: f64| plot.left() + (((v - x0) / (x1 - x0).max(1e-9)) as f32).clamp(0.0, 1.0) * plot.width();
    let y_of = |v: f64| plot.bottom() - (((v - y0) / (y1 - y0).max(1e-9)) as f32).clamp(0.0, 1.0) * plot.height();
    let pr = ui.painter_at(rect);
    let axis = theme::regular(11.0);
    let grid = Stroke::new(1.0, t.border.gamma_multiply(0.7));
    for v in ticks(y0, y1, plot.height()) {
        pr.hline(frame.x_range(), y_of(v), grid);
        pr.text(
            pos2(frame.left() - 8.0, y_of(v)),
            Align2::RIGHT_CENTER,
            axis_pct(v),
            axis.clone(),
            t.text3,
        );
    }
    if y0 < 0.0 && y1 > 0.0 {
        pr.hline(
            frame.x_range(),
            y_of(0.0),
            Stroke::new(1.0, t.text3.gamma_multiply(0.7)),
        );
    }
    for v in ticks(x0, x1, plot.width() * 0.6) {
        pr.text(
            pos2(x_of(v), frame.bottom() + 6.0),
            Align2::CENTER_TOP,
            metric.format(v),
            axis.clone(),
            t.text3,
        );
    }
    pr.text(
        pos2(rect.left() + 2.0, rect.top() + 15.0),
        Align2::LEFT_CENTER,
        trf!("Change {}", tr(p.label())),
        axis.clone(),
        t.text3,
    );
    // Medians, dashed: the quarters to read it by.
    let med = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    if pts.len() >= 4 {
        let mx = x_of(med(pts.iter().map(|p| p.1).collect()));
        let my = y_of(med(pts.iter().map(|p| p.2).collect()));
        let dash = Stroke::new(1.0, t.text3.gamma_multiply(0.6));
        pr.extend(egui::Shape::dashed_line(
            &[pos2(mx, frame.top()), pos2(mx, frame.bottom())],
            dash,
            4.0,
            4.0,
        ));
        pr.extend(egui::Shape::dashed_line(
            &[pos2(frame.left(), my), pos2(frame.right(), my)],
            dash,
            4.0,
            4.0,
        ));
    }
    let biggest = pts
        .iter()
        .map(|(k, _, _)| set.items[*k].size)
        .filter(|s| s.is_finite() && *s > 0.0)
        .fold(0.0_f64, f64::max);
    let radius = |k: usize| {
        let s = set.items[k].size;
        if biggest > 0.0 && s.is_finite() && s > 0.0 {
            (6.0 + (s / biggest).sqrt() as f32 * (r_max - 6.0)).max(6.0)
        } else {
            8.0
        }
    };
    let hover = ui
        .ctx()
        .pointer_hover_pos()
        .filter(|h| plot.expand(20.0).contains(*h) && ui.rect_contains_pointer(rect));
    // Biggest first, so small ones sit on top.
    let mut order: Vec<&(usize, f64, f64)> = pts.iter().collect();
    order.sort_by(|a, b| radius(b.0).total_cmp(&radius(a.0)));
    let placed: Vec<(usize, Pos2, f32)> = order
        .iter()
        .map(|(k, x, y)| {
            let key = &set.items[*k].key;
            let cx = motion::tween(
                ui.ctx(),
                Id::new((&set.id, "val-x", key)),
                x_of(*x) - plot.left(),
                motion::STANDARD,
            );
            let cy = motion::tween(
                ui.ctx(),
                Id::new((&set.id, "val-y", key)),
                y_of(*y) - plot.top(),
                motion::STANDARD,
            );
            (*k, plot.min + vec2(cx, cy), radius(*k) * in_k)
        })
        .collect();
    let hot = hover.and_then(|h| {
        placed
            .iter()
            .rev()
            .find(|(_, c, r)| c.distance(h) <= r.max(6.0))
            .map(|(k, c, _)| (*k, *c))
    });
    for (k, c, r) in &placed {
        let ch = set.items[*k].change(p);
        let fill = crate::overview::fill_alone(t, ch, p);
        let is_hot = hot.is_some_and(|h| h.0 == *k);
        let fill = if is_hot { lerp_color(fill, t.text, 0.12) } else { fill };
        pr.circle(*c, *r, with_alpha(fill, 0.92), Stroke::new(1.5, t.bg));
    }
    // Names inside a bubble when they fit, else beside it where nothing
    // else is; the biggest first, the hovered one always (on top).
    let names_for = if preview(ui) { 10 } else { 30 };
    let mut taken: Vec<Rect> = placed
        .iter()
        .map(|(_, c, r)| Rect::from_center_size(*c, vec2(r * 1.6, r * 1.6)))
        .collect();
    let mut by_size: Vec<&(usize, Pos2, f32)> = placed.iter().collect();
    by_size.sort_by_key(|x| x.0);
    if let Some((h, _)) = hot
        && let Some(i) = by_size.iter().position(|x| x.0 == h)
    {
        let x = by_size.remove(i);
        by_size.insert(0, x);
    }
    let f = theme::medium(11.0);
    for (n, (k, c, r)) in by_size.into_iter().enumerate() {
        let it = &set.items[*k];
        let is_hot = hot.is_some_and(|h| h.0 == *k);
        if !is_hot && (n >= names_for || hot.is_some()) {
            continue;
        }
        let fill = crate::overview::fill_alone(t, it.change(p), p);
        let g = pr.layout_no_wrap(it.name.clone(), f.clone(), t.text);
        let sz = g.size();
        if sz.x + 6.0 <= r * 2.0 && !is_hot {
            pr.text(
                *c,
                Align2::CENTER_CENTER,
                &it.name,
                f.clone(),
                crate::overview::ink(t, fill),
            );
            continue;
        }
        let spots = [
            Rect::from_min_size(*c + vec2(r + 4.0, -sz.y / 2.0), sz),
            Rect::from_min_size(*c + vec2(-r - 4.0 - sz.x, -sz.y / 2.0), sz),
            Rect::from_min_size(*c + vec2(-sz.x / 2.0, -r - 3.0 - sz.y), sz),
            Rect::from_min_size(*c + vec2(-sz.x / 2.0, r + 3.0), sz),
        ];
        let own = Rect::from_center_size(*c, vec2(r * 1.6, r * 1.6));
        let clear =
            |q: &Rect| frame.expand(6.0).contains_rect(*q) && !taken.iter().any(|o| *o != own && o.intersects(*q));
        let spot = spots.iter().find(|q| clear(q)).or(is_hot.then_some(&spots[0]));
        if let Some(q) = spot {
            if is_hot {
                pr.rect_filled(q.expand(2.0), CornerRadius::same(4), with_alpha(t.elevated, 0.9));
            }
            pr.galley(q.min, g, if is_hot { t.text } else { t.text2 });
            taken.push(*q);
        }
    }
    let (k, at) = hot?;
    let it = &set.items[k];
    let mut rows = vec![(tr(metric.name()).to_string(), metric.format(it.values[&metric]), t.text)];
    rows.extend(item_rows(t, set, it, p));
    card(ui, t, at, rect, &it.name, "", &rows);
    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    ui.input(|i| i.pointer.primary_clicked()).then(|| it.key.clone())
}

/// How many bubbles Valuation draws.
fn pts_count(set: &Set, metric: Metric, p: Period) -> usize {
    set.items
        .iter()
        .filter(|it| it.values.get(&metric).is_some_and(|v| v.is_finite()) && it.change(p).is_finite())
        .count()
}

// ------------------------------------------------------------ contribution

/// Each item's share of the total move, in percentage points: its change
/// weighted by what it was worth when the period began.
pub fn contributions(set: &Set, p: Period) -> Vec<(usize, f64)> {
    let mut start = Vec::new();
    for (k, it) in set.items.iter().enumerate() {
        let c = it.change(p);
        let worth = match it.start {
            Some(s) => s[p.index()],
            None => it.size / (1.0 + c / 100.0),
        };
        if c.is_finite() && c > -100.0 && worth.is_finite() && worth > 0.0 {
            start.push((k, worth, c));
        }
    }
    let total: f64 = start.iter().map(|s| s.1).sum();
    if total <= 0.0 {
        return Vec::new();
    }
    start.into_iter().map(|(k, w, c)| (k, w / total * c)).collect()
}

/// At most this many bars either side; the rest as one "Others".
const CONTRIB_SIDE: usize = 8;

fn contribution(ui: &mut Ui, t: &Theme, set: &Set, p: Period, rect: Rect) -> Option<String> {
    if !set.parts {
        return None;
    }
    let mut parts = contributions(set, p);
    if parts.is_empty() {
        return None;
    }
    parts.sort_by(|a, b| b.1.total_cmp(&a.1));
    let sum: f64 = parts.iter().map(|x| x.1).sum();
    // The total is the bench's own move; whatever the members' moves don't
    // explain (an index rebalanced during the period) shows as its own bar.
    let total = set
        .bench
        .as_ref()
        .map(|b| b.change(p))
        .filter(|c| c.is_finite())
        .unwrap_or(sum);
    let rest = total - sum;
    // (item, or None for "N others" (count) or the rebalances (count 0), value)
    let mut bars: Vec<(Option<usize>, f64, usize)> = Vec::new();
    let side = if preview(ui) { 5 } else { CONTRIB_SIDE };
    if parts.len() > side * 2 + 1 {
        let (pos, rest): (Vec<_>, Vec<_>) = parts.iter().partition::<Vec<&(usize, f64)>, _>(|x| x.1 >= 0.0);
        let top: Vec<&(usize, f64)> = pos.iter().take(side).copied().collect();
        let bottom: Vec<&(usize, f64)> = rest.iter().rev().take(side).rev().copied().collect();
        let kept: BTreeSet<usize> = top.iter().chain(&bottom).map(|x| x.0).collect();
        bars.extend(top.iter().map(|x| (Some(x.0), x.1, 1)));
        let others: Vec<&(usize, f64)> = parts.iter().filter(|x| !kept.contains(&x.0)).collect();
        if !others.is_empty() {
            bars.push((None, others.iter().map(|x| x.1).sum(), others.len()));
        }
        bars.extend(bottom.iter().map(|x| (Some(x.0), x.1, 1)));
    } else {
        bars.extend(parts.iter().map(|x| (Some(x.0), x.1, 1)));
    }
    if rest.abs() >= 0.01 {
        bars.push((None, rest, 0));
    }
    let in_k = entrance(ui, (&set.id, "contrib", p));
    let names: Vec<String> = bars
        .iter()
        .map(|(who, _, count)| match who {
            Some(k) => set.items[*k].name.clone(),
            None if *count == 0 => tr("Rebalances").to_string(),
            None => trf!("{count} others"),
        })
        .collect();
    let total_name = set
        .bench
        .as_ref()
        .map_or_else(|| tr("Total").to_string(), |b| b.name.clone());
    let slant = names.iter().chain([&total_name]).any(|s| {
        ui.painter()
            .layout_no_wrap(s.clone(), theme::medium(11.0), t.text)
            .size()
            .x
            > (rect.width() - 54.0) / (bars.len() + 1) as f32 - 4.0
    });
    // Too short for names under the bars: they're in the hover card.
    // Slanted names get the room their slant needs (and are cut to it).
    let small = rect.height() < 190.0;
    let label_h = if small {
        8.0
    } else if slant {
        70.0
    } else {
        26.0
    };
    let plot = Rect::from_min_max(rect.min + vec2(46.0, 18.0), rect.max - vec2(8.0, label_h));
    if plot.height() < 40.0 {
        return None;
    }
    let (mut lo, mut hi, mut run) = (0.0_f64, 0.0_f64, 0.0);
    for b in &bars {
        run += b.1;
        lo = lo.min(run);
        hi = hi.max(run);
    }
    lo = lo.min(total);
    hi = hi.max(total);
    let pad = ((hi - lo) * 0.1).max(0.01);
    let (lo, hi) = (lo - pad, hi + pad);
    let y_of = |v: f64| plot.bottom() - ((v - lo) / (hi - lo)) as f32 * plot.height();
    let cols = bars.len() + 1;
    let cw = plot.width() / cols as f32;
    let pr = ui.painter_at(rect);
    let axis = theme::regular(11.0);
    for v in ticks(lo, hi, plot.height()) {
        pr.hline(plot.x_range(), y_of(v), Stroke::new(1.0, t.border.gamma_multiply(0.6)));
        pr.text(
            pos2(plot.left() - 8.0, y_of(v)),
            Align2::RIGHT_CENTER,
            axis_pct(v),
            axis.clone(),
            t.text3,
        );
    }
    pr.hline(plot.x_range(), y_of(0.0), Stroke::new(1.0, t.text3.gamma_multiply(0.7)));
    let hover = ui
        .ctx()
        .pointer_hover_pos()
        .filter(|h| plot.expand2(vec2(0.0, label_h)).contains(*h) && ui.rect_contains_pointer(rect));
    let hot_col = hover.map(|h| ((h.x - plot.left()) / cw).floor() as i64);
    let mut run = 0.0;
    let mut clicked = None;
    let n = bars.len();
    for (c, (who, v, _)) in bars.iter().enumerate() {
        // Bars grow one after another.
        let k = (in_k * (n as f32 + 3.0) / 3.0 - c as f32 / 3.0).clamp(0.0, 1.0);
        let x = plot.left() + cw * c as f32;
        let (a, b) = (run, run + v * k as f64);
        run += v;
        let r = Rect::from_x_y_ranges(
            (x + cw * 0.16)..=(x + cw * 0.84),
            y_of(a.max(b)).min(y_of(a.min(b)) - 1.0)..=y_of(a.min(b)),
        );
        let hot = hot_col == Some(c as i64);
        let fill = match who {
            Some(_) => crate::overview::fill_alone(t, v * 4.0, p),
            None => lerp_color(t.card, t.text3, 0.45),
        };
        let fill = if hot { lerp_color(fill, t.text, 0.12) } else { fill };
        pr.rect_filled(r, CornerRadius::same(3), fill);
        if c + 1 < n {
            pr.hline(
                (x + cw * 0.84)..=(x + cw * 1.16),
                y_of(run),
                Stroke::new(1.0, t.text3.gamma_multiply(0.6)),
            );
        }
        if cw >= 34.0 && k >= 0.999 {
            let (y, align) = if *v >= 0.0 {
                (r.top() - 3.0, Align2::CENTER_BOTTOM)
            } else {
                (r.bottom() + 3.0, Align2::CENTER_TOP)
            };
            let dp = if cw >= 48.0 { 2 } else { 1 };
            pr.text(
                pos2(r.center().x, y),
                align,
                format!("{}{:.dp$}", if *v > 0.0 { "+" } else { "" }, v),
                theme::medium(10.5),
                up_down(t, *v),
            );
        }
        let name = names[c].clone();
        if !small {
            name_under(
                ui,
                t,
                &pr,
                &name,
                pos2(x + cw / 2.0, plot.bottom() + 6.0),
                slant,
                label_h,
                hot,
            );
        }
        if hot && let Some(h) = hover {
            let (title, mut rows) = match who {
                Some(k) => {
                    let it = &set.items[*k];
                    (it.name.clone(), item_rows(t, set, it, p))
                }
                None => (name.clone(), Vec::new()),
            };
            rows.push((tr("Contribution").to_string(), pct(*v), up_down(t, *v)));
            card(ui, t, h, rect, &title, "", &rows);
            if let Some(k) = who {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                if ui.input(|i| i.pointer.primary_clicked()) {
                    clicked = Some(set.items[*k].key.clone());
                }
            }
        }
    }
    // The total, from zero.
    let x = plot.left() + cw * n as f32;
    let tk = (in_k * (n as f32 + 3.0) / 3.0 - n as f32 / 3.0).clamp(0.0, 1.0) as f64;
    let r = Rect::from_x_y_ranges(
        (x + cw * 0.12)..=(x + cw * 0.88),
        y_of((total * tk).max(0.0))..=y_of((total * tk).min(0.0)),
    );
    let whole = if t.dark {
        up_down(t, total)
    } else {
        // As deep as the scale goes: it stands apart from what adds up to it.
        crate::overview::fill(t, crate::overview::scale(p).copysign(total), p)
    };
    pr.rect_filled(r, CornerRadius::same(3), whole);
    if tk >= 0.999 {
        pr.text(
            pos2(
                r.center().x,
                if total >= 0.0 { r.top() - 3.0 } else { r.bottom() + 3.0 },
            ),
            if total >= 0.0 {
                Align2::CENTER_BOTTOM
            } else {
                Align2::CENTER_TOP
            },
            pct(total),
            theme::semibold(11.0),
            up_down(t, total),
        );
    }
    let hot = hot_col == Some(n as i64);
    if !small {
        name_under(
            ui,
            t,
            &pr,
            &total_name,
            pos2(x + cw / 2.0, plot.bottom() + 6.0),
            slant,
            label_h,
            true,
        );
    }
    if hot && let Some(h) = hover {
        card(
            ui,
            t,
            h,
            rect,
            &total_name,
            "",
            &[(trf!("Change {}", tr(p.label())), pct(total), up_down(t, total))],
        );
    }
    clicked
}

/// A bar's name under it: level, or slanted when some don't fit level.
#[allow(clippy::too_many_arguments)]
fn name_under(ui: &Ui, t: &Theme, pr: &egui::Painter, name: &str, at: Pos2, slant: bool, room: f32, strong: bool) {
    let f = if strong {
        theme::medium(11.0)
    } else {
        theme::regular(11.0)
    };
    let c = if strong { t.text } else { t.text2 };
    if !slant {
        pr.text(at, Align2::CENTER_TOP, name, f, c);
        return;
    }
    // The slant's depth (width × sin, plus the glyphs' own height) fits
    // `room` below `at`; its reach to the left stays in the painter.
    let (sin, cos) = (0.6_f32.sin(), 0.6_f32.cos());
    let deep = (room - 8.0 - 11.0 * cos) / sin;
    let wide = (at.x + 4.0 - pr.clip_rect().left() - 2.0) / cos;
    let s = crate::format::elide_to(pr, name, &f, deep.min(wide).max(12.0));
    let galley = ui.painter().layout_no_wrap(s, f, c);
    let angle = -0.6_f32;
    // Ends at the bar's middle, rising to the left.
    let wd = galley.size().x;
    let start = at + vec2(4.0 - wd * angle.cos(), -wd * angle.sin() + 2.0);
    pr.add(egui::epaint::TextShape::new(start, galley, c).with_angle(angle));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Closes a day apart, at 14:30 UTC.
    fn h(v: &[f64]) -> Vec<(i64, f64)> {
        v.iter()
            .enumerate()
            .map(|(i, x)| ((1000 + i as i64) * 86_400 + 52_200, *x))
            .collect()
    }

    #[test]
    fn a_basket_moves_by_what_its_members_were_worth() {
        // A doubles, B stays: worth 200 and 100 now, 100 and 100 before.
        let a = h(&[100.0, 200.0]);
        let b = h(&[50.0, 50.0]);
        let l = basket(&[(&a, 200.0), (&b, 100.0)]);
        assert!((l[1].1 / l[0].1 - 1.5).abs() < 1e-9, "{l:?}");
    }

    #[test]
    fn a_late_member_joins_without_a_jump() {
        let a = h(&[100.0, 110.0, 121.0]);
        let b = vec![(1001 * 86_400 + 52_200, 5.0), (1002 * 86_400 + 52_200, 5.0)];
        let l = basket(&[(&a, 100.0), (&b, 100.0)]);
        // Day 1: only A moved (+10%); day 2: A +10%, B flat, equal worth → +5%.
        assert!((l[1].1 / l[0].1 - 1.1).abs() < 1e-9);
        let a_worth = 100.0 * 110.0 / 121.0;
        let want = (a_worth * 0.1) / (a_worth + 100.0);
        assert!((l[2].1 / l[1].1 - 1.0 - want).abs() < 1e-9, "{l:?}");
    }

    #[test]
    fn a_missing_day_counts_as_unchanged() {
        // B has no close on day 1; over both days the basket moves as the
        // two holdings' total worth did.
        let a = h(&[100.0, 110.0, 110.0]);
        let b = vec![(1000 * 86_400 + 52_200, 50.0), (1002 * 86_400 + 52_200, 60.0)];
        let l = basket(&[(&a, 110.0), (&b, 60.0)]);
        let want = (110.0 + 60.0) / (100.0 + 50.0);
        assert!((l[2].1 / l[0].1 - want).abs() < 1e-9, "{l:?}");
    }

    #[test]
    fn contributions_add_up_to_the_capped_total() {
        let item = |size: f64, ch: f64| Item {
            size,
            change: [ch; PERIODS],
            ..Default::default()
        };
        let set = Set {
            items: vec![item(200.0, 100.0), item(100.0, 0.0)],
            ..Default::default()
        };
        let c = contributions(&set, Period::Year);
        let total: f64 = c.iter().map(|x| x.1).sum();
        assert!((total - 50.0).abs() < 1e-9, "{c:?}");
    }

    #[test]
    fn moving_together_correlates() {
        let a = h(&[100.0, 101.0, 99.0, 103.0, 102.0, 104.0, 101.0, 105.0]);
        let b: Vec<(i64, f64)> = a.iter().map(|(d, v)| (*d, v * 2.0)).collect();
        assert!((correlation_of(&a, &b) - 1.0).abs() < 1e-9);
        let c: Vec<(i64, f64)> = a.windows(1).map(|w| (w[0].0, 10_000.0 / w[0].1)).collect();
        assert!(correlation_of(&a, &c) < -0.9);
    }

    #[test]
    fn a_stronger_series_leads() {
        // 40 weeks: the item gains on the bench lately, faster and faster.
        let days: Vec<i64> = (0..280).collect();
        let bench: Vec<(i64, f64)> = days.iter().map(|d| (d * 86_400, 100.0)).collect();
        let item: Vec<(i64, f64)> = days
            .iter()
            .map(|d| {
                (
                    d * 86_400,
                    if *d < 200 {
                        100.0
                    } else {
                        100.0 + ((*d - 200) as f64).powi(2) * 0.004
                    },
                )
            })
            .collect();
        let tail = rrg(&item, &bench);
        let (x, y) = *tail.last().unwrap();
        assert!(x > 100.0 && y > 100.0, "{tail:?}");
    }

    #[test]
    fn periods_start_where_the_overview_measures_from() {
        // 4 Dec 2026, 11:45 UTC: a month back is 4 Nov 11:45, before that
        // day's US bar (14:30), so 3 Nov's close is the base, as the
        // heatmap measures.
        let now = jiff::civil::datetime(2026, 12, 4, 11, 45, 0, 0)
            .to_zoned(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second();
        let bar = |d: i8| {
            jiff::civil::datetime(2026, 11, d, 14, 30, 0, 0)
                .to_zoned(jiff::tz::TimeZone::UTC)
                .unwrap()
                .timestamp()
                .as_second()
        };
        let h = vec![(bar(3), 100.0), (bar(4), 110.0), (bar(5), 110.0), (now, 121.0)];
        let c = changes_of(&h, now);
        assert!((c[Period::Month.index()] - 21.0).abs() < 1e-9, "{c:?}");
        assert!((c[Period::Day.index()] - 10.0).abs() < 1e-9, "{c:?}");
        assert_eq!(civil(base_time(Period::Ytd, now)), jiff::civil::date(2025, 12, 31));
    }

    #[test]
    fn a_young_year_is_too_short_for_some_charts() {
        let on = |m: i8, d: i8, c: Option<Chart>| {
            let now = jiff::civil::datetime(2027, m, d, 12, 0, 0, 0)
                .to_zoned(jiff::tz::TimeZone::UTC)
                .unwrap()
                .timestamp()
                .as_second();
            long_enough(Period::Ytd, c, now)
        };
        let (line, corr) = (Some(Chart::Performance), Some(Chart::Correlation));
        assert!(!on(1, 1, line) && !on(1, 7, line) && on(1, 8, line));
        assert!(!on(1, 1, corr) && !on(1, 31, corr) && on(2, 1, corr));
        assert!(on(12, 31, line) && on(12, 31, corr));
        // The rest start anywhere.
        assert!(on(1, 1, None) && on(1, 1, Some(Chart::Ranking)) && on(1, 1, Some(Chart::Returns)));
    }
}
