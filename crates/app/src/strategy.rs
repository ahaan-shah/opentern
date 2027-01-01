//! Strategies on the chart: their broker runs (a Pine strategy's own broker,
//! or a Python strategy's orders replayed through one), the trades drawn on
//! the chart, and the Strategy Report tab with TradingView's layout and
//! metrics (`opentern_engine::Report`; formulas in `docs/metrics.md`).

use crate::app::App;
use crate::chart::range::TestRange;
use crate::chart::{MarkFill, TradeMarkStyle, TradeMarks};
use crate::claude::cursor;
use crate::i18n::{nt, tr, trf, trm};
use crate::shell::small_button;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use egui::{Align, Align2, Color32, CornerRadius, Layout, Sense, Stroke, Ui, pos2, vec2};
use opentern_core::{Bar, Symbol, Timeframe};
use opentern_engine::{Broker, Order, OrderKind, Props, Report, Trade};
use opentern_pine::PineStudy;
use opentern_series::study::Instance;
use std::sync::Arc;

/// What the dates button needs beside its text.
const PILL: f32 = 34.0;

pub struct StrategyRun {
    pub uid: u64,
    pub name: String,
    pub broker: Broker,
    pub report: Report,
    pub curves: crate::equity::Curves,
    /// It's from before the dates asked for: their history, or the run over
    /// it, is on its way.
    pub loading: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ReportTab {
    #[default]
    Overview,
    Performance,
    Trades,
    Ratios,
    List,
    Properties,
}

impl ReportTab {
    const ALL: [ReportTab; 6] = [
        ReportTab::Overview,
        ReportTab::Performance,
        ReportTab::Trades,
        ReportTab::Ratios,
        ReportTab::List,
        ReportTab::Properties,
    ];

    /// A shorter name for narrow windows.
    fn short(self) -> &'static str {
        match self {
            ReportTab::Overview => nt!("Overview"),
            ReportTab::Performance => nt!("Performance"),
            ReportTab::Trades => nt!("Trades"),
            ReportTab::Ratios => nt!("Ratios"),
            ReportTab::List => nt!("List"),
            ReportTab::Properties => nt!("Properties"),
        }
    }

    fn title(self) -> &'static str {
        match self {
            ReportTab::Overview => nt!("Overview"),
            ReportTab::Performance => nt!("Performance"),
            ReportTab::Trades => nt!("Trades analysis"),
            ReportTab::Ratios => nt!("Risk/performance ratios"),
            ReportTab::List => nt!("List of trades"),
            ReportTab::Properties => nt!("Properties"),
        }
    }
}

#[derive(Default)]
pub struct Strategies {
    pub runs: Vec<StrategyRun>,
    pub(crate) key: (u64, u64, u64, bool),
    /// The chart, symbol and interval the runs are of.
    place: Option<(u64, String, Timeframe)>,
    pub selected: Option<u64>,
    pub tab: ReportTab,
    /// How the Overview's equity chart is looked at.
    pub equity: crate::equity::View,
    /// Its lines' colours (none for the theme's), from settings key
    /// `report_colors`, read once.
    pub colors: Option<[Option<opentern_series::Rgba>; 3]>,
    /// Whether the chart's start (`report_start`) has been read.
    pub start_read: bool,
}

impl Strategies {
    pub fn current(&self) -> Option<&StrategyRun> {
        self.runs
            .iter()
            .find(|r| Some(r.uid) == self.selected)
            .or_else(|| self.runs.first())
    }
}

/// The broker of a strategy study's state, whatever language it's in.
pub(crate) fn broker_of(state: &dyn std::any::Any) -> Option<&Broker> {
    match state.downcast_ref::<PineStudy>() {
        Some(p) => p.broker(),
        None => state
            .downcast_ref::<opentern_script::ScriptStudy>()
            .and_then(|s| s.broker()),
    }
}

pub(crate) fn is_pine_strategy(inst: &Instance) -> bool {
    inst.latest_state()
        .and_then(|state| state.downcast_ref::<PineStudy>())
        .and_then(PineStudy::broker)
        .is_some()
}

/// Whether the last of `bars` can still change (`bar_end`). A daily stock bar
/// after 16:00 is finished; one with extended hours (`ext`) goes on until
/// those end. A chart asks `Chart::last_forming`, which knows of a replay.
pub(crate) fn last_bar_forming(symbol: &Symbol, tf: Timeframe, bars: &[Bar], ext: bool) -> bool {
    let now = jiff::Timestamp::now().as_millisecond();
    bars.last().is_some_and(|b| forming_at(symbol, tf, b.time, ext, now))
}

/// Late prices go on changing a bar as long after its end as they're late:
/// a future's newest bar on 5 minutes, always over on the clock, was closed
/// to scripts with half its trades still to come.
pub(crate) fn forming_at(symbol: &Symbol, tf: Timeframe, t: i64, ext: bool, now: i64) -> bool {
    forming_late(symbol, tf, t, ext, now, opentern_data::hub::late(symbol))
}

/// [`forming_at`], for prices that come `late` (ms).
fn forming_late(symbol: &Symbol, tf: Timeframe, t: i64, ext: bool, now: i64, late: i64) -> bool {
    now < bar_end(symbol, tf, t, ext) + late
}

/// When `symbol`'s `tf` bar stamped `t` stops changing for good
/// (`bartime::bar_closes`). `ext`: its bars have extended hours.
pub(crate) fn bar_end(symbol: &Symbol, tf: Timeframe, t: i64, ext: bool) -> i64 {
    use jiff::{civil::Weekday, tz::TimeZone};
    use opentern_core::{bartime, calendar::Market};
    let tz = TimeZone::get(&symbol.timezone).unwrap_or(TimeZone::UTC);
    let end = bartime::bar_closes(tf, t, &tz, Market::of(symbol), ext);
    if !tf.is_intraday() && opentern_data::hub::london_days(symbol) {
        // Its last day is still taking prices until London's midnight, but
        // for Friday's.
        let day = bartime::forex_day(end - 1);
        let london = TimeZone::get("Europe/London").unwrap_or(TimeZone::UTC);
        if bartime::date_of(day).weekday() != Weekday::Friday {
            return bartime::midnight(day + 1, &london);
        }
    }
    end
}

/// When an alert that waits for the close takes the bar stamped `t` as closed
/// if no newer one has come: its end, a minute for the closing print, and as
/// long as the symbol's prices are late. (A daily bar with extended hours
/// asked for goes on until those end.)
pub(crate) fn settles_at(symbol: &Symbol, tf: Timeframe, t: i64, ext: bool) -> i64 {
    const PRINT: i64 = 60_000;
    let after = if ext && !tf.is_intraday() { 4 * 3_600_000 } else { 0 };
    bar_end(symbol, tf, t, ext) + after + PRINT + opentern_data::hub::late(symbol)
}

/// What's left of the bar stamped `t` (ms), for the countdown. None once it's
/// over, unless the market trades right on: then the next bar is due, and
/// the countdown waits for it at 00:00 (negative here), for a bar's length
/// at most (a pair that stopped trading long ago has none).
pub(crate) fn countdown_at(symbol: &Symbol, tf: Timeframe, t: i64, ext: bool, now: i64) -> Option<i64> {
    countdown_late(symbol, tf, t, ext, now, opentern_data::hub::late(symbol))
}

/// [`countdown_at`], for prices that come `late` (ms).
fn countdown_late(symbol: &Symbol, tf: Timeframe, t: i64, ext: bool, now: i64, late: i64) -> Option<i64> {
    use opentern_core::calendar::{self, Market, State};
    /// How much later still a quiet symbol's next bar may come.
    const QUIET: i64 = 5 * 60_000;
    let end = bar_end(symbol, tf, t, ext);
    let m = Market::of(symbol);
    let goes_on = || calendar::state(m, end) == State::Open || (ext && calendar::trading(m, end));
    let left = end - now;
    // Late prices: the newest bar is one that's over on the clock, several
    // on short intervals (issue #179: ES1! on 5m, 10 minutes behind, looked
    // closed beside its own 15m). It's the trading interval's that counts
    // down, while the market is open.
    if late > 0
        && left <= 0
        && let Some(ms) = tf.millis().filter(|_| tf.is_intraday())
    {
        let behind = now - end <= late + ms.max(QUIET);
        let current = t + (now - t).div_euclid(ms) * ms;
        let left = bar_end(symbol, tf, current, ext) - now;
        return (behind && left > 0 && goes_on() && calendar::state(m, now) == State::Open).then_some(left);
    }
    (left > 0 || (now - end < end - t && goes_on())).then_some(left)
}

/// The broker to show for a strategy study. Pine's latest state includes
/// the fills and script executions permitted by the bar's current phase.
pub(crate) fn closed_broker(inst: &Instance, bars: &[Bar], forming: bool) -> Option<Broker> {
    let latest = inst.latest_state();
    if !forming || is_pine_strategy(inst) {
        return latest.and_then(broker_of).cloned();
    }
    let mut b = inst.state().and_then(broker_of).cloned()?;
    if let Some(i) = bars.len().checked_sub(1) {
        b.open_bar(i, &bars[i]);
        b.close_bar(&bars[i]);
    }
    Some(b)
}

/// A Python strategy's per-bar orders, filled bar by bar by the broker
/// (orders from a still-forming last bar are left out, as above).
/// `span`: the dates it trades in (`Broker::span`).
pub fn replay(
    props: Props,
    intents: &[serde_json::Value],
    bars: &[Bar],
    forming: bool,
    span: Option<(i64, i64)>,
) -> Broker {
    let last = if forming {
        bars.len().saturating_sub(1)
    } else {
        bars.len()
    };
    let mut by_bar: Vec<Vec<&serde_json::Value>> = vec![Vec::new(); bars.len()];
    for it in intents {
        if let Some(i) = it.get("bar").and_then(|b| b.as_u64())
            && let Some(v) = by_bar.get_mut(i as usize)
            && (i as usize) < last
        {
            v.push(it);
        }
    }
    let mut b = Broker::new(props);
    b.span = span;
    let num = |it: &serde_json::Value, k: &str| it.get(k).and_then(|x| x.as_f64());
    let text = |it: &serde_json::Value, k: &str| it.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    for (i, bar) in bars.iter().enumerate() {
        b.open_bar(i, bar);
        for it in &by_bar[i] {
            let id = text(it, "id");
            let long = it.get("long").and_then(|x| x.as_bool()).unwrap_or(true);
            let kind = match it.get("type").and_then(|x| x.as_str()) {
                Some("entry") => OrderKind::Entry,
                Some("order") => OrderKind::Order,
                Some("exit") => OrderKind::Exit,
                Some("close") | Some("close_all") => OrderKind::Close,
                _ => continue,
            };
            if kind == OrderKind::Close && !b.lots.iter().any(|l| id.is_empty() || l.id == id) {
                continue;
            }
            // A size that's given and isn't more than 0 orders nothing.
            if ["qty", "qty_percent"]
                .iter()
                .any(|k| num(it, k).is_some_and(|q| q <= 0.0))
            {
                continue;
            }
            let mut o = Order::market(&id, kind, long);
            o.qty = num(it, "qty");
            o.limit = num(it, "limit");
            o.stop = num(it, "stop");
            o.from_entry = text(it, "from_entry");
            o.qty_percent = num(it, "qty_percent").unwrap_or(100.0);
            o.profit_ticks = num(it, "profit");
            o.loss_ticks = num(it, "loss");
            o.comment = text(it, "comment");
            if o.comment.is_empty() {
                o.comment = id.clone();
            }
            b.submit(o);
        }
        b.close_bar(bar);
    }
    b
}

pub(crate) fn qty_text(q: f64) -> String {
    let s = format!("{:.6}", q.abs());
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// What the chart draws for a strategy run.
pub fn marks(b: &Broker) -> TradeMarks {
    // Keep indices aligned with the broker's fill log while composing reversals.
    let mut fills: Vec<Option<MarkFill>> = Vec::with_capacity(b.fills.len());
    for f in &b.fills {
        let mut mark = MarkFill {
            bar: f.bar,
            price: f.price,
            qty: f.qty,
            id: f.id.clone(),
            comment: f.comment.clone(),
            exit: f.exit,
        };
        if let Some(closing) = f.reversal_close.and_then(|index| fills.get_mut(index))
            && let Some(exit) = closing.as_ref().filter(|leg| leg.exit)
        {
            mark.qty += exit.qty;
            *closing = Some(mark);
            fills.push(None);
        } else {
            fills.push(Some(mark));
        }
    }
    let links = b
        .trades
        .iter()
        .map(|t| (t.entry_bar, t.entry_price, t.exit_bar, t.exit_price, t.pnl > 0.0))
        .collect();
    let pos = b.position_size();
    TradeMarks {
        fills: fills.into_iter().flatten().collect(),
        style: TradeMarkStyle::default(),
        links,
        position: (pos != 0.0).then(|| (b.position_avg_price(), pos > 0.0)),
    }
}

impl App {
    /// Rebuilds the strategy runs when the data, the studies or a Python
    /// result changed (never every frame), and the chart's trade marks.
    pub(crate) fn refresh_strategies(&mut self) {
        let py: u64 = self.scripts.iter().map(|r| r.out_seq).sum();
        let forming = self.chart.last_forming();
        let key = (self.chart.data_version, self.chart.changed, py, forming);
        if key == self.strategies.key {
            return;
        }
        self.strategies.key = key;
        let place = Some((self.chart.id, self.chart.symbol.id.clone(), self.chart.tf));
        let mut before = std::mem::take(&mut self.strategies.runs);
        if std::mem::replace(&mut self.strategies.place, place.clone()) != place {
            before.clear();
        }
        let mut runs = Vec::new();
        for s in &self.chart.studies {
            if s.range.is_some() && (self.chart.computing(s.uid) || self.python_lags(s.uid)) {
                // The report from before stays up until the new one is in.
                runs.push(match before.iter().position(|r| r.uid == s.uid) {
                    Some(k) => StrategyRun {
                        loading: true,
                        ..before.swap_remove(k)
                    },
                    None => StrategyRun {
                        uid: s.uid,
                        name: s.meta().short.to_string(),
                        broker: Broker::default(),
                        report: Report::default(),
                        curves: Default::default(),
                        loading: true,
                    },
                });
                continue;
            }
            let pine = closed_broker(&s.inst, &self.chart.bars, forming);
            let broker = match pine {
                Some(b) => b,
                None => {
                    let Some(run) = self
                        .scripts
                        .iter()
                        .find(|r| r.uid == Some(s.uid) && r.kind == "strategy")
                    else {
                        continue;
                    };
                    let Some(out) = &run.output else { continue };
                    let over = self.strategy_overrides(&run.file);
                    let props = Props::from_json(
                        &opentern_engine::merge_json(&run.props, &over),
                        self.chart.symbol.tick_size,
                        crate::pine_host::min_qty_of(&self.chart.symbol),
                    );
                    replay(props, &out.intents, &self.chart.bars, forming, s.trade)
                }
            };
            let report = Report::new(&broker, &self.chart.bars);
            let curves = crate::equity::Curves::new(&broker, &self.chart.bars);
            runs.push(StrategyRun {
                uid: s.uid,
                name: s.meta().short.to_string(),
                broker,
                report,
                curves,
                loading: false,
            });
        }
        self.strategies.runs = runs;
        if let Some((uid, still)) = self.strategies.current().map(|r| r.uid).zip(self.still_dates.take()) {
            let (range, open) = still.split_once(':').unwrap_or((&still, ""));
            for what in ["menu", "pick"].into_iter().filter(|w| *w == open) {
                self.egui_ctx
                    .data_mut(|d| d.insert_temp(egui::Id::new(("report-dates", what)), true));
            }
            self.chart.set_range(uid, TestRange::parse(range));
        }
        // (Marks count bars, and those are changing.)
        self.chart.marks = self.strategies.current().filter(|r| !r.loading).and_then(|run| {
            let study = self.chart.studies.iter().find(|s| s.uid == run.uid && s.visible)?;
            let mut marks = marks(&run.broker);
            if let Some(script) = self.scripts.iter().find(|s| s.uid == Some(run.uid)) {
                marks.style = self.strategy_mark_style(&script.file);
            }
            marks.style.trades &= study.shown(self.chart.tf);
            Some(Arc::new(marks))
        });
    }

    /// Whether Python strategy `uid`'s orders are still those of the bars
    /// from before older ones came in.
    fn python_lags(&self, uid: u64) -> bool {
        let first = self.chart.bars.first().map(|b| b.time);
        let run = self.scripts.iter().find(|r| r.uid == Some(uid) && !r.lang.in_process());
        run.is_some_and(|r| r.ran_from != first)
    }

    /// How much room [`App::dates_button`] takes.
    pub(crate) fn dates_width(&self, ui: &Ui, uid: u64) -> f32 {
        crate::widgets::widest(ui, theme::medium(12.5), [self.dates_text(uid).as_str()]) + PILL
    }

    /// The dates button: what strategy `uid` trades over, and its menu.
    pub(crate) fn dates_button(&mut self, ui: &mut Ui, t: &Theme, uid: u64) {
        let Some(s) = self.chart.studies.iter().find(|s| s.uid == uid) else {
            return;
        };
        let (range, waits) = (s.range, self.chart.computing(uid) && s.range.is_some());
        let text = self.dates_text(uid);
        let g = ui.painter().layout_no_wrap(text, theme::medium(12.5), t.text);
        let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + PILL, 26.0), Sense::click());
        let calendar = egui::Id::new("report-dates");
        let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp))
            || egui::Popup::is_id_open(ui.ctx(), calendar);
        let hover = crate::motion::toggle(ui.ctx(), resp.id, resp.hovered() || open, crate::motion::MICRO);
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(7), t.hover_wash());
        p.rect_filled(
            rect,
            CornerRadius::same(7),
            crate::motion::with_alpha(t.hover_wash(), hover),
        );
        let color = crate::motion::lerp_color(t.text2, t.text, hover);
        p.galley_with_override_text_color(pos2(rect.left() + 10.0, rect.center().y - g.size().y / 2.0), g, color);
        let end = pos2(rect.right() - 14.0, rect.center().y);
        if waits {
            crate::widgets::paint_spinner(ui, egui::Rect::from_center_size(end, vec2(12.0, 12.0)), t.text3);
        } else {
            crate::widgets::paint_icon(p, end, crate::icons::ph::CARET_DOWN, 11.0, color);
        }
        cursor::mark(ui, cursor::Spot::ReportDates, rect);
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        // (Stills.)
        let start =
            |what: &str| ui.data_mut(|d| d.remove_temp::<bool>(egui::Id::new(("report-dates", what))).is_some());
        if start("menu") {
            egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&resp));
        }
        let mut pick = start("pick");
        let mut chosen = None;
        egui::Popup::menu(&resp).align(egui::RectAlign::BOTTOM_END).show(|ui| {
            use crate::widgets as w;
            ui.set_width(170.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            if w::menu_item(ui, t, None, tr("Chart's candles"), "", range.is_none()).clicked() {
                chosen = Some(None);
            }
            for r in TestRange::CHOICES {
                if w::menu_item(ui, t, None, tr(r.name()), "", range == Some(r)).clicked() {
                    chosen = Some(Some(r));
                }
            }
            w::menu_rule(ui, t);
            let picked = matches!(range, Some(TestRange::Dates(..)));
            if w::menu_item(ui, t, None, tr("Pick dates"), "", picked).clicked() {
                pick = true;
                ui.close();
            }
            if chosen.is_some() {
                ui.close();
            }
        });
        let now = match range {
            Some(TestRange::Dates(a, b)) => Some((a, b)),
            _ => None,
        };
        if pick {
            egui::Popup::open_id(ui.ctx(), calendar);
        }
        if let Some((a, b)) = crate::chart::goto::dates_picker(&resp, calendar, &self.chart, t, now) {
            chosen = Some(Some(TestRange::Dates(a, b)));
        }
        if let Some(short) = self
            .chart
            .testing
            .short
            .clone()
            .filter(|_| range.is_some() && !waits && !open)
        {
            resp.tip(trm(&short));
        }
        if let Some(r) = chosen
            && r != range
        {
            self.chart.set_range(uid, r);
        }
    }

    /// "31 Dec 2025 – 31 Dec 2026".
    pub(crate) fn dates_text(&self, uid: u64) -> String {
        let s = self.chart.studies.iter().find(|s| s.uid == uid);
        let Some((a, b)) = s.and_then(|s| self.chart.range_days(s)) else {
            return "—".into();
        };
        let text = |d: jiff::civil::Date| {
            d.to_zoned(jiff::tz::TimeZone::UTC)
                .map(|z| crate::i18n::date(&z, "%-d %b %Y"))
                .unwrap_or_default()
        };
        format!("{} – {}", text(a), text(b))
    }

    pub(crate) fn report_tab(&mut self, ui: &mut Ui, t: &Theme) {
        if self.strategies.runs.is_empty() {
            crate::widgets::empty_state(ui, t, crate::icons::ph::CHART_LINE_UP, tr("No strategy on the chart"));
            return;
        }
        let narrow = ui.available_width() < 980.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if self.strategies.runs.len() > 1 {
                let current = self.strategies.current().map(|r| (r.uid, r.name.clone()));
                let name = current.as_ref().map(|c| c.1.as_str()).unwrap_or("");
                // A long script name leaves room for the tabs.
                let most = ui.available_width() * 0.4;
                let w = (crate::widgets::widest(ui, theme::medium(13.0), [name]) + 46.0).clamp(70.0, most.max(70.0));
                crate::widgets::combo("report-strategy")
                    .width(w)
                    .truncate()
                    .selected_text(name)
                    .show_ui(ui, |ui| {
                        for r in &self.strategies.runs {
                            if crate::widgets::option(ui, current.as_ref().map(|c| c.0) == Some(r.uid), &r.name)
                                .clicked()
                            {
                                self.strategies.selected = Some(r.uid);
                                self.strategies.key = (0, 0, 0, false);
                            }
                        }
                    });
                ui.add_space(8.0);
            } else if let Some(r) = self.strategies.current()
                && !narrow
            {
                ui.label(egui::RichText::new(&r.name).font(theme::semibold(13.0)));
                ui.add_space(10.0);
            }
            // The buttons on the right keep their room; the tabs scroll in
            // what's left, so the row never stretches the report.
            let list = self.strategies.tab == ReportTab::List;
            let dates = self.strategies.current().map(|r| r.uid);
            let pill = dates.map_or(0.0, |uid| {
                let text = self.dates_text(uid);
                crate::widgets::widest(ui, theme::medium(12.5), [text.as_str()]) + PILL + 6.0
            });
            let buttons: f32 = if narrow {
                26.0 + if list { 34.0 } else { 0.0 }
            } else {
                let font = theme::medium(12.5);
                let names = [tr("Strategy settings")].into_iter().chain(list.then(|| tr("Export")));
                names
                    .map(|n| crate::widgets::widest(ui, font.clone(), [n]) + 26.0)
                    .sum()
            };
            let room = (ui.available_width() - buttons - pill - 10.0 - self.desks.corner).max(60.0);
            crate::widgets::tab_scroll(ui, "report-tabs", self.strategies.tab, room, |ui, reveal| {
                ui.horizontal(|ui| {
                    for tab in ReportTab::ALL {
                        let title = tr(if narrow { tab.short() } else { tab.title() });
                        let active = self.strategies.tab == tab;
                        let r = small_button(ui, t, title, active);
                        if active && reveal {
                            r.scroll_to_me(Some(Align::Center));
                        }
                        if r.clicked() {
                            self.strategies.tab = tab;
                        }
                    }
                });
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(self.desks.corner);
                if let Some(uid) = dates {
                    self.dates_button(ui, t, uid);
                    ui.add_space(4.0);
                }
                // Short of room, the two buttons here become icons.
                let settings = if narrow {
                    crate::widgets::tool_button(ui, t, crate::icons::ph::GEAR_SIX, "", false, 26.0)
                } else {
                    small_button(ui, t, tr("Strategy settings"), false)
                };
                cursor::mark(ui, cursor::Spot::ReportSettings, settings.rect);
                if settings
                    .tip(tr(
                        "Strategy settings: capital, order size, commission, slippage and margin",
                    ))
                    .clicked()
                    && let Some(uid) = self.strategies.current().map(|r| r.uid)
                {
                    self.open_strategy_props(uid);
                }
                if self.strategies.tab == ReportTab::List {
                    let export = if narrow {
                        crate::widgets::tool_button(ui, t, crate::icons::ph::DOWNLOAD_SIMPLE, "", false, 26.0)
                    } else {
                        small_button(ui, t, tr("Export"), false)
                    };
                    ui.add_space(4.0);
                    if export
                        .tip(tr("Export: save the list of trades as a CSV file"))
                        .clicked()
                    {
                        self.export_trades();
                    }
                }
            });
        });
        ui.add_space(8.0);
        let cur = self.strategies.current().map(|r| r.uid);
        let Some(run) = self.strategies.runs.iter().find(|r| Some(r.uid) == cur) else {
            return;
        };
        if run.loading && run.curves.len() == 0 {
            // Its first report: nothing to show yet.
            let r = ui.available_rect_before_wrap();
            let spot = egui::Rect::from_center_size(r.center(), vec2(20.0, 20.0));
            crate::widgets::paint_spinner(ui, spot, t.text3);
            return;
        }
        let ccy = if self.chart.symbol.currency.is_empty() {
            "USD".to_string()
        } else {
            self.chart.symbol.currency.clone()
        };
        let ctx = Fmt {
            ccy,
            tz: self.chart.tz.clone(),
        };
        if self.strategies.colors.is_none() {
            let saved = self.store.value(crate::equity::COLORS_KEY).unwrap_or_default();
            self.strategies.colors = Some(crate::equity::parse_colors(&saved));
        }
        let colors = crate::equity::colors(t, &self.strategies.colors.unwrap_or_default());
        let mut jump = None;
        match self.strategies.tab {
            ReportTab::Overview => {
                let mut view = std::mem::take(&mut self.strategies.equity);
                // All bars (the report's own span), or the first trade if
                // that was last picked.
                if !std::mem::replace(&mut self.strategies.start_read, true) {
                    view.from_first_trade = self.store.value(crate::equity::START_KEY).as_deref() == Some("first");
                }
                let from_first = view.from_first_trade;
                // Another strategy starts zoomed out.
                if view.of != run.uid {
                    view.range = None;
                    view.of = run.uid;
                }
                jump = overview(ui, t, run, &mut view, colors, &ctx).map(|i| (run.curves.at + i, true));
                if view.from_first_trade != from_first {
                    let start = if view.from_first_trade { "first" } else { "all" };
                    self.save_value(crate::equity::START_KEY, start);
                }
                self.strategies.equity = view;
            }
            ReportTab::Performance => performance(ui, t, &run.report, &ctx),
            ReportTab::Trades => trades_analysis(ui, t, &run.report, &ctx),
            ReportTab::Ratios => ratios(ui, t, &run.report, &ctx),
            ReportTab::List => {
                let alpha = cursor::swept(ui, cursor::Scene::Report);
                jump = cursor::faded(ui, alpha, |ui| list_of_trades(ui, t, &run.broker, &ctx));
            }
            ReportTab::Properties => {
                let sym = self.chart.symbol.id.clone();
                let tf = self.chart.tf.label();
                properties(ui, t, run, &sym, &tf, &ctx)
            }
        }
        if let Some((i, clicked)) = jump {
            // One from before older bars came in is found by its time.
            let run = self.strategies.runs.iter().find(|r| Some(r.uid) == cur && r.loading);
            let i = match run.and_then(|r| r.curves.time.get(i.saturating_sub(r.curves.at))) {
                Some(&at) => self.chart.bars.partition_point(|b| b.time < at),
                _ => i,
            };
            if clicked {
                self.show_chart();
            }
            self.show_bar(i);
        }
    }

    /// Scrolls the price chart so bar `i` is in the middle, at its zoom.
    fn show_bar(&mut self, i: usize) {
        let span = (self.plot_width() / self.chart.view.bar_w) as f64;
        self.chart.view.right = (i as f64 + span / 2.0).min(self.chart.latest_right());
        for p in &mut self.chart.panes {
            p.scale.auto = true;
        }
    }

    fn export_trades(&mut self) {
        let Some(run) = self.strategies.current() else { return };
        let dir = self.store.dir().join("exports");
        let name: String = run
            .name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == ' ' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let path = dir.join(format!("{name} trades.csv"));
        let csv = trades_csv(&run.broker, &self.chart.tz);
        let result = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, csv));
        self.tell_export(nt!("Trades saved"), path, result);
    }
}

/// TradingView's "List of trades" columns, one row per entry and exit.
pub fn trades_csv(b: &Broker, tz: &jiff::tz::TimeZone) -> String {
    let mut out =
        String::from("Trade #,Type,Signal,Date/Time,Price,Contracts,Profit,Profit %,Cum. Profit,Run-up,Drawdown\n");
    use opentern_engine::quant::export::amount;
    let mut cum = 0.0;
    let q = |s: &str| {
        let s = opentern_engine::quant::export::cell(s);
        if s.starts_with('"') { s } else { format!("\"{s}\"") }
    };
    for (k, tr) in b.trades.iter().enumerate() {
        cum += tr.pnl;
        let side = if tr.long { "long" } else { "short" };
        let pct = pct_of_entry(tr);
        for (kind, signal, time, price) in [
            ("Entry", &tr.entry_comment, tr.entry_time, tr.entry_price),
            ("Exit", &tr.exit_comment, tr.exit_time, tr.exit_price),
        ] {
            let signal = if signal.is_empty() {
                if kind == "Entry" { &tr.entry_id } else { &tr.exit_id }
            } else {
                signal
            };
            out += &format!(
                "{},{kind} {side},{},{},{price},{},{},{:.2},{},{},{}\n",
                k + 1,
                q(signal),
                time_text(time, tz),
                tr.qty.abs(),
                amount(tr.pnl),
                pct,
                amount(cum),
                amount(tr.runup),
                amount(tr.drawdown),
            );
        }
    }
    out
}

fn pct_of_entry(t: &Trade) -> f64 {
    let base = t.entry_price * t.qty;
    if base == 0.0 { 0.0 } else { t.pnl / base * 100.0 }
}

pub(crate) fn time_text(ms: i64, tz: &jiff::tz::TimeZone) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .map(|ts| ts.to_zoned(tz.clone()).strftime("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

pub(crate) struct Fmt {
    pub ccy: String,
    pub tz: jiff::tz::TimeZone,
}

impl Fmt {
    pub fn money(&self, v: f64) -> String {
        if !v.is_finite() {
            return "—".into();
        }
        format!("{} {}", grouped(v, 2), self.ccy)
    }
}

/// 1234567.891 → "1,234,567.89"; negatives with a real minus sign.
pub(crate) fn grouped(v: f64, dec: usize) -> String {
    let s = format!("{:.*}", dec, v.abs());
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let mut g = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            g.push(',');
        }
        g.push(c);
    }
    let sign = if v < 0.0 && s.chars().any(|c| c.is_ascii_digit() && c != '0') {
        "−"
    } else {
        ""
    };
    if frac.is_empty() {
        format!("{sign}{g}")
    } else {
        format!("{sign}{g}.{frac}")
    }
}

pub(crate) fn pct(v: f64) -> String {
    if v.is_finite() {
        format!("{}%", grouped(v, 2))
    } else {
        "—".into()
    }
}

pub(crate) fn num(v: f64, dec: usize) -> String {
    if v.is_finite() { grouped(v, dec) } else { "—".into() }
}

pub(crate) fn tone(t: &Theme, v: f64) -> Color32 {
    if v > 0.0 {
        t.up()
    } else if v < 0.0 {
        t.down()
    } else {
        t.text
    }
}

// ------------------------------------------------------------- overview

/// The headline numbers and the equity chart. Returns the bar to show on
/// the price chart when the chart was clicked.
fn overview(
    ui: &mut Ui,
    t: &Theme,
    run: &StrategyRun,
    view: &mut crate::equity::View,
    colors: [Color32; 3],
    f: &Fmt,
) -> Option<usize> {
    let r = &run.report;
    let cap = r.initial_capital;
    let net = r.all.net_profit;
    let mut cards: Vec<(&str, String, String, Color32)> = vec![
        (tr("Total P&L"), f.money(net), pct(net / cap * 100.0), tone(t, net)),
        (
            tr("Max drawdown"),
            f.money(r.max_drawdown_intrabar),
            pct(r.max_drawdown_intrabar_pct),
            t.text,
        ),
        (
            tr("Total trades"),
            r.all.total_trades.to_string(),
            String::new(),
            t.text,
        ),
        (
            tr("Profitable trades"),
            pct(r.all.percent_profitable),
            format!("{}/{}", r.all.winners, r.all.total_trades),
            t.text,
        ),
        (tr("Profit factor"), num(r.all.profit_factor, 3), String::new(), t.text),
    ];
    if r.open_trades > 0 {
        cards.push((tr("Open P&L"), f.money(r.open_pnl), String::new(), tone(t, r.open_pnl)));
    }
    // A grid that fits the panel: as many cards per row as there's room for.
    // Short panels get one-line cards so the equity curve keeps its room.
    let compact = ui.available_height() < 320.0;
    let gap = if compact { 8.0 } else { 10.0 };
    let min_w = if compact { 200.0 } else { 170.0 };
    let avail = ui.available_width();
    // Each card's width with and without its second figure, rounded up so a
    // live figure (Open P&L) doesn't nudge every card as its digits change.
    let round = |w: f32| (w / 8.0).ceil() * 8.0;
    let full: Vec<f32> = cards
        .iter()
        .map(|(label, value, sub, _)| round(kpi_need(ui, compact, label, value, sub)))
        .collect();
    let base: Vec<f32> = cards
        .iter()
        .map(|(label, value, _, _)| round(kpi_need(ui, compact, label, value, "")))
        .collect();
    // One row when everything fits at full size, and always in a short
    // panel (the equity curve keeps its room). Else as many as `min_w` allows.
    let one_row = compact || full.iter().sum::<f32>() + gap * (cards.len() - 1) as f32 <= avail;
    let per_row = if one_row {
        cards.len()
    } else {
        (((avail + gap) / (min_w + gap)).floor() as usize).clamp(1, cards.len())
    };
    let w = (avail - gap * (per_row - 1) as f32) / per_row as f32;
    for (k, row) in cards.chunks(per_row).enumerate() {
        let at = k * per_row..k * per_row + row.len();
        let widths = if row.len() == per_row {
            share(avail - gap * (row.len() - 1) as f32, &full[at.clone()], &base[at])
        } else {
            vec![w; row.len()]
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (i, ((label, value, sub, c), w)) in row.iter().zip(widths).enumerate() {
                let alpha = cursor::part(ui, cursor::Scene::Report, k * per_row + i);
                cursor::faded(ui, alpha, |ui| kpi(ui, t, w, compact, label, value, sub, *c));
            }
        });
        ui.add_space(gap * 0.6);
    }
    ui.add_space(4.0);
    let h = ui.available_height();
    if h < 90.0 {
        ui.label(egui::RichText::new(tr("Make the panel taller to see the equity curve.")).color(t.text3));
        return None;
    }
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), h));
    // The curve the agent looks at draws in from the left.
    let mut chart = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    chart.set_clip_rect(cursor::clip(ui, cursor::Scene::Report, rect).intersect(ui.clip_rect()));
    let chart = if cursor::swept(ui, cursor::Scene::Report) < 1.0 {
        &mut chart
    } else {
        ui
    };
    crate::equity::show(chart, t, &run.broker, &run.curves, view, colors, f, rect)
}

/// Splits `room` between cards that need `full` with their second figure
/// and `base` without it. Labels and values come first; second figures get
/// what's left, in card order, and whatever remains is shared by size.
fn share(room: f32, full: &[f32], base: &[f32]) -> Vec<f32> {
    let by_size = |w: &[f32]| {
        let total: f32 = w.iter().sum();
        w.iter().map(|x| room * x / total.max(1.0)).collect::<Vec<_>>()
    };
    if full.iter().sum::<f32>() <= room {
        return by_size(full);
    }
    if base.iter().sum::<f32>() > room {
        return by_size(base);
    }
    let mut w = base.to_vec();
    let mut left = room - base.iter().sum::<f32>();
    for (k, (f, b)) in full.iter().zip(base).enumerate() {
        if f - b <= left {
            w[k] = *f;
            left -= f - b;
        }
    }
    let total: f32 = w.iter().sum();
    w.iter().map(|x| x + left * x / total.max(1.0)).collect()
}

/// The width a `kpi` card needs to show everything at full size.
fn kpi_need(ui: &Ui, compact: bool, label: &str, value: &str, sub: &str) -> f32 {
    let p = ui.painter();
    let width = |s: &str, font| p.layout_no_wrap(s.to_string(), font, Color32::WHITE).size().x;
    let label_w = width(label, theme::regular(11.5));
    let sub_w = if sub.is_empty() {
        0.0
    } else {
        width(sub, theme::regular(11.5))
    };
    if compact {
        let value_w = width(value, theme::semibold(13.0));
        let sub_w = if sub.is_empty() { 0.0 } else { sub_w + 6.0 };
        20.0 + label_w + 16.0 + value_w + sub_w
    } else {
        let value_w = width(value, theme::semibold(15.0));
        let sub_w = if sub.is_empty() { 0.0 } else { sub_w + 8.0 };
        24.0 + label_w.max(value_w + sub_w)
    }
}

/// A headline number in a card of width `w` (one line when `compact`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn kpi(ui: &mut Ui, t: &Theme, w: f32, compact: bool, label: &str, value: &str, sub: &str, color: Color32) {
    let (r, resp) = ui.allocate_exact_size(vec2(w, if compact { 34.0 } else { 54.0 }), Sense::hover());
    let p = ui.painter_at(r);
    p.rect(
        r,
        CornerRadius::same(8),
        t.card,
        Stroke::new(1.0, t.border),
        egui::StrokeKind::Inside,
    );
    if compact {
        // The value keeps its room (smaller if need be); the label is cut
        // short before it.
        let room = r.width() - 20.0;
        let mut g = p.layout_no_wrap(value.to_string(), theme::semibold(13.0), color);
        for size in [12.0, 11.0] {
            if g.size().x <= room * 0.7 {
                break;
            }
            g = p.layout_no_wrap(value.to_string(), theme::semibold(size), color);
        }
        let vw = g.size().x;
        let font = theme::regular(11.5);
        // The second figure goes after the value while the label keeps
        // some room; else into the tooltip.
        let label_w = p.layout_no_wrap(label.to_string(), font.clone(), t.text3).size().x;
        let sub_g = (!sub.is_empty()).then(|| p.layout_no_wrap(sub.to_string(), font.clone(), t.text2));
        let sw = sub_g.as_ref().map_or(0.0, |s| s.size().x + 6.0);
        let sub_g = sub_g.filter(|_| room - vw - sw - 10.0 >= label_w.min(60.0));
        let used = vw + if sub_g.is_some() { sw } else { 0.0 };
        let vtop = r.center().y - g.size().y / 2.0;
        let vh = g.size().y;
        let x = r.right() - 10.0 - used;
        p.galley(pos2(x, vtop), g, color);
        let shown_sub = sub_g.is_some();
        if let Some(s) = sub_g {
            let sy = vtop + vh - s.size().y - 1.0;
            p.galley(pos2(x + vw + 6.0, sy), s, t.text2);
        }
        let shown = crate::format::elide_to(&p, label, &font, (room - used - 10.0).max(0.0));
        p.text(
            r.left_center() + vec2(10.0, 0.0),
            Align2::LEFT_CENTER,
            shown,
            font,
            t.text3,
        );
        if !sub.is_empty() && !shown_sub {
            resp.tip(sub);
        }
        return;
    }
    // Everything stays inside the card: the label and the value step down in
    // size until they fit (a label longer still is cut short, whole in the
    // tooltip); the second figure goes beside it, else on the label's line,
    // else into the tooltip.
    let room = r.width() - 24.0;
    let mut label_g = p.layout_no_wrap(label.to_string(), theme::regular(11.5), t.text3);
    for size in [11.0, 10.5] {
        if label_g.size().x <= room {
            break;
        }
        label_g = p.layout_no_wrap(label.to_string(), theme::regular(size), t.text3);
    }
    let cut = label_g.size().x > room;
    if cut {
        let font = theme::regular(10.5);
        let shown = crate::format::elide_to(&p, label, &font, room);
        label_g = p.layout_no_wrap(shown, font, t.text3);
    }
    let label_w = label_g.size().x;
    p.galley(r.left_top() + vec2(12.0, 9.0), label_g, t.text3);
    let mut g = p.layout_no_wrap(value.to_string(), theme::semibold(15.0), color);
    for size in [14.0, 13.0, 12.0, 11.0] {
        if g.size().x <= room {
            break;
        }
        g = p.layout_no_wrap(value.to_string(), theme::semibold(size), color);
    }
    let vw = g.size().x;
    let vy = 27.0 + (15.0 - g.size().y.min(15.0)) / 2.0;
    p.galley(r.left_top() + vec2(12.0, vy), g, color);
    let mut tip = if cut { label.to_string() } else { String::new() };
    if !sub.is_empty() {
        let sub_g = p.layout_no_wrap(sub.to_string(), theme::regular(11.5), t.text2);
        let sw = sub_g.size().x;
        if vw + 8.0 + sw <= room {
            p.galley(r.left_top() + vec2(12.0 + vw + 8.0, 30.0), sub_g, t.text2);
        } else if label_w + 10.0 + sw <= room {
            p.galley(pos2(r.right() - 12.0 - sw, r.top() + 9.0), sub_g, t.text2);
        } else {
            tip = if cut {
                format!("{label}\n{sub}")
            } else {
                sub.to_string()
            };
        }
    }
    if !tip.is_empty() {
        resp.tip(tip);
    }
}

/// A metrics table: a label column and value columns (All / Long / Short).
pub(crate) fn table(ui: &mut Ui, t: &Theme, id: &str, headers: &[&str], rows: &[(&str, Vec<(String, Color32)>)]) {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            let w = ui.available_width();
            let label_w = (w * 0.34).clamp(200.0, 320.0);
            let col_w = ((w - label_w) / headers.len().max(1) as f32).min(200.0);
            let row_h = 28.0;
            let head = |ui: &mut Ui| {
                let (r, _) = ui.allocate_exact_size(vec2(w, row_h), Sense::hover());
                for (k, h) in headers.iter().enumerate() {
                    let x = r.left() + label_w + col_w * (k + 1) as f32 - 8.0;
                    ui.painter().text(
                        pos2(x, r.center().y),
                        Align2::RIGHT_CENTER,
                        *h,
                        theme::medium(12.0),
                        t.text3,
                    );
                }
                ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, t.border));
            };
            head(ui);
            let scene = if id.starts_with("lab") {
                cursor::Scene::Lab
            } else {
                cursor::Scene::Report
            };
            for (nth, (label, vals)) in rows.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(w, row_h), Sense::hover());
                let alpha = cursor::part(ui, scene, nth);
                cursor::wash(ui, t, r, alpha);
                let mut p = ui.painter().clone();
                p.multiply_opacity(alpha);
                p.rect_filled(
                    r,
                    CornerRadius::same(4),
                    crate::motion::with_alpha(t.hover_wash(), crate::motion::hover(&resp)),
                );
                p.text(
                    pos2(r.left() + 8.0, r.center().y),
                    Align2::LEFT_CENTER,
                    *label,
                    theme::regular(13.0),
                    t.text2,
                );
                for (k, (v, c)) in vals.iter().enumerate() {
                    let x = r.left() + label_w + col_w * (k + 1) as f32 - 8.0;
                    p.text(pos2(x, r.center().y), Align2::RIGHT_CENTER, v, theme::medium(13.0), *c);
                }
                p.hline(r.x_range(), r.bottom(), Stroke::new(1.0, t.border.gamma_multiply(0.5)));
            }
        });
}

fn performance(ui: &mut Ui, t: &Theme, r: &Report, f: &Fmt) {
    let cap = r.initial_capital;
    let sides = [&r.all, &r.long, &r.short];
    let three = |g: &dyn Fn(&opentern_engine::report::Side) -> f64, money: bool| -> Vec<(String, Color32)> {
        sides
            .iter()
            .map(|s| {
                let v = g(s);
                (if money { f.money(v) } else { num(v, 2) }, t.text)
            })
            .collect()
    };
    let signed = |v: f64| (f.money(v), tone(t, v));
    let one = |s: String| vec![(s, t.text), (String::new(), t.text), (String::new(), t.text)];
    let rows: Vec<(&str, Vec<(String, Color32)>)> = vec![
        (tr("Initial capital"), one(f.money(cap))),
        (
            tr("Open P&L"),
            vec![signed(r.open_pnl), (String::new(), t.text), (String::new(), t.text)],
        ),
        (tr("Net P&L"), sides.iter().map(|s| signed(s.net_profit)).collect()),
        (
            tr("Net P&L %"),
            sides
                .iter()
                .map(|s| (pct(s.net_profit / cap * 100.0), tone(t, s.net_profit)))
                .collect(),
        ),
        (tr("Gross profit"), three(&|s| s.gross_profit, true)),
        (tr("Gross loss"), three(&|s| s.gross_loss, true)),
        (tr("Profit factor"), three(&|s| s.profit_factor, false)),
        (tr("Commission paid"), three(&|s| s.commission, true)),
        (tr("Expected payoff"), three(&|s| s.avg_trade, true)),
        (
            tr("Buy & hold return"),
            one(format!("{}  {}", f.money(r.buy_hold_pnl), pct(r.buy_hold_pct))),
        ),
        (
            tr("Strategy outperformance"),
            vec![
                signed(r.outperformance),
                (String::new(), t.text),
                (String::new(), t.text),
            ],
        ),
        (
            tr("Max equity run-up"),
            one(format!(
                "{}  {}",
                f.money(r.max_runup_intrabar),
                pct(r.max_runup_intrabar_pct)
            )),
        ),
        (
            tr("Max equity drawdown"),
            one(format!(
                "{}  {}",
                f.money(r.max_drawdown_intrabar),
                pct(r.max_drawdown_intrabar_pct)
            )),
        ),
        (tr("Max contracts held"), three(&|s| s.max_contracts, false)),
    ];
    table(ui, t, "perf", &[tr("All"), tr("Long"), tr("Short")], &rows);
}

fn trades_analysis(ui: &mut Ui, t: &Theme, r: &Report, f: &Fmt) {
    let sides = [&r.all, &r.long, &r.short];
    let col = |g: &dyn Fn(&opentern_engine::report::Side) -> String| -> Vec<(String, Color32)> {
        sides.iter().map(|s| (g(s), t.text)).collect()
    };
    let rows: Vec<(&str, Vec<(String, Color32)>)> = vec![
        (tr("Total trades"), col(&|s| s.total_trades.to_string())),
        (
            tr("Total open trades"),
            vec![
                (r.open_trades.to_string(), t.text),
                (String::new(), t.text),
                (String::new(), t.text),
            ],
        ),
        (tr("Winning trades"), col(&|s| s.winners.to_string())),
        (tr("Losing trades"), col(&|s| s.losers.to_string())),
        (tr("Even trades"), col(&|s| s.even.to_string())),
        (tr("Percent profitable"), col(&|s| pct(s.percent_profitable))),
        (tr("Avg P&L"), col(&|s| f.money(s.avg_trade))),
        (tr("Avg P&L %"), col(&|s| pct(s.avg_trade_pct))),
        (tr("Avg winning trade"), col(&|s| f.money(s.avg_win))),
        (tr("Avg losing trade"), col(&|s| f.money(s.avg_loss))),
        (tr("Ratio avg win / avg loss"), col(&|s| num(s.win_loss_ratio, 3))),
        (tr("Largest winning trade"), col(&|s| f.money(s.largest_win))),
        (
            tr("Largest winning trade, % of gross profit"),
            col(&|s| pct(s.largest_win_pct_of_gross)),
        ),
        (tr("Largest losing trade"), col(&|s| f.money(s.largest_loss))),
        (
            tr("Largest losing trade, % of gross loss"),
            col(&|s| pct(s.largest_loss_pct_of_gross)),
        ),
        (tr("Avg # bars in trades"), col(&|s| num(s.avg_bars, 0))),
        (tr("Avg # bars in winning trades"), col(&|s| num(s.avg_bars_win, 0))),
        (tr("Avg # bars in losing trades"), col(&|s| num(s.avg_bars_loss, 0))),
    ];
    table(ui, t, "trades", &[tr("All"), tr("Long"), tr("Short")], &rows);
}

fn ratios(ui: &mut Ui, t: &Theme, r: &Report, f: &Fmt) {
    let v = |s: String| vec![(s, t.text)];
    let rows: Vec<(&str, Vec<(String, Color32)>)> = vec![
        (tr("Sharpe ratio"), v(num(r.sharpe, 3))),
        (tr("Sortino ratio"), v(num(r.sortino, 3))),
        (tr("Profit factor"), v(num(r.all.profit_factor, 3))),
        (tr("CAGR"), v(pct(r.cagr))),
        (tr("Return on initial capital"), v(pct(r.return_on_capital))),
        (tr("Account size required"), v(f.money(r.account_size_required))),
        (tr("Return on account size required"), v(pct(r.return_on_account_size))),
        (
            tr("Net profit as % of largest loss"),
            v(pct(r.net_profit_pct_of_largest_loss)),
        ),
        (tr("Return of max drawdown"), v(num(r.return_of_max_drawdown, 2))),
        (tr("Avg equity drawdown"), v(f.money(r.avg_drawdown))),
        (tr("Avg drawdown duration (bars)"), v(num(r.avg_drawdown_bars, 0))),
        (tr("Avg equity run-up"), v(f.money(r.avg_runup))),
        (tr("Avg run-up duration (bars)"), v(num(r.avg_runup_bars, 0))),
        (tr("Avg margin used"), v(f.money(r.avg_margin_used))),
        (tr("Max margin used"), v(f.money(r.max_margin_used))),
        (tr("Margin efficiency"), v(pct(r.margin_efficiency))),
        (tr("Margin calls"), v(r.margin_calls.to_string())),
    ];
    table(ui, t, "ratios", &[tr("Value")], &rows);
}

/// The trades, newest first. A click or ↑ ↓ shows that trade on the
/// chart: returns its middle bar, and whether it was clicked (or Enter).
fn list_of_trades(ui: &mut Ui, t: &Theme, b: &Broker, f: &Fmt) -> Option<(usize, bool)> {
    if b.trades.is_empty() {
        ui.label(egui::RichText::new(tr("No closed trades yet.")).color(t.text3));
        return None;
    }
    let mut jump = None;
    let middle = |idx: usize| b.trades.get(idx).map(|tr| (tr.entry_bar + tr.exit_bar) / 2);
    let cols: [(&str, f32, bool); 10] = [
        (tr("Trade #"), 64.0, false),
        (tr("Type"), 92.0, false),
        (tr("Signal"), 190.0, false),
        (tr("Date/Time"), 136.0, false),
        (tr("Price"), 120.0, true),
        (tr("Contracts"), 110.0, true),
        (tr("Profit"), 190.0, true),
        (tr("Cum. profit"), 150.0, true),
        (tr("Run-up"), 130.0, true),
        (tr("Drawdown"), 130.0, true),
    ];
    let total: f32 = cols.iter().map(|c| c.1).sum();
    let row_h = 22.0;
    let mut cum = Vec::with_capacity(b.trades.len());
    let mut acc = 0.0;
    for tr in &b.trades {
        acc += tr.pnl;
        cum.push(acc);
    }
    egui::ScrollArea::horizontal().id_salt("trades-h").show(ui, |ui| {
        ui.set_min_width(total);
        let (hr, _) = ui.allocate_exact_size(vec2(total, 26.0), Sense::hover());
        let mut x = hr.left();
        for (name, w, right) in cols {
            let (pos, al) = if right {
                (pos2(x + w - 8.0, hr.center().y), Align2::RIGHT_CENTER)
            } else {
                (pos2(x + 8.0, hr.center().y), Align2::LEFT_CENTER)
            };
            ui.painter().text(pos, al, name, theme::medium(12.0), t.text3);
            x += w;
        }
        ui.painter()
            .hline(hr.x_range(), hr.bottom(), Stroke::new(1.0, t.border));
        let n = b.trades.len();
        let (mut keys, nav) = crate::listnav::List::<usize>::begin(
            ui,
            egui::Id::new("trades-keys"),
            ui.available_rect_before_wrap(),
            crate::listnav::Claim::default(),
        );
        if let Some(idx) = nav.moved.or(nav.enter) {
            jump = middle(idx).map(|i| (i, nav.enter.is_some()));
        }
        keys.order((0..n).rev().collect());
        let stride = row_h * 2.0 + ui.spacing().item_spacing.y;
        // Newest first; two lines per trade (exit, then entry).
        egui::ScrollArea::vertical()
            .id_salt("trades-v")
            .auto_shrink([false; 2])
            .show_rows(ui, row_h * 2.0, n, |ui, range| {
                let start = range.start;
                let mut first = None;
                for k in range {
                    let idx = n - 1 - k;
                    let tr = &b.trades[idx];
                    let (r, resp) = ui.allocate_exact_size(vec2(total, row_h * 2.0), Sense::click());
                    first.get_or_insert(r);
                    keys.row(ui, t, idx, r, false);
                    if resp.clicked() {
                        jump = middle(idx).map(|i| (i, true));
                    }
                    let p = ui.painter();
                    p.rect_filled(
                        r,
                        CornerRadius::same(4),
                        crate::motion::with_alpha(t.hover_wash(), crate::motion::hover(&resp)),
                    );
                    let side = if tr.long { "long" } else { "short" };
                    let pnl_c = tone(t, tr.pnl);
                    let lines: [[(String, Color32); 10]; 2] = [
                        [
                            (format!("{}", idx + 1), t.text),
                            (trf!("Exit {side}"), t.text2),
                            (
                                if tr.exit_comment.is_empty() {
                                    tr.exit_id.clone()
                                } else {
                                    tr.exit_comment.clone()
                                },
                                t.text2,
                            ),
                            (time_text(tr.exit_time, &f.tz), t.text2),
                            (grouped(tr.exit_price, 2), t.text),
                            (qty_text(tr.qty), t.text),
                            (format!("{}  {}", f.money(tr.pnl), pct(pct_of_entry(tr))), pnl_c),
                            (f.money(cum[idx]), tone(t, cum[idx])),
                            (f.money(tr.runup), t.text2),
                            (f.money(tr.drawdown), t.text2),
                        ],
                        [
                            (String::new(), t.text),
                            (trf!("Entry {side}"), t.text2),
                            (
                                if tr.entry_comment.is_empty() {
                                    tr.entry_id.clone()
                                } else {
                                    tr.entry_comment.clone()
                                },
                                t.text2,
                            ),
                            (time_text(tr.entry_time, &f.tz), t.text2),
                            (grouped(tr.entry_price, 2), t.text),
                            (String::new(), t.text),
                            (String::new(), t.text),
                            (String::new(), t.text),
                            (String::new(), t.text),
                            (String::new(), t.text),
                        ],
                    ];
                    for (li, line) in lines.iter().enumerate() {
                        let cy = r.top() + row_h * (li as f32 + 0.5);
                        let mut x = r.left();
                        for ((_, w, right), (text, c)) in cols.iter().zip(line.iter()) {
                            let (pos, al) = if *right {
                                (pos2(x + w - 8.0, cy), Align2::RIGHT_CENTER)
                            } else {
                                (pos2(x + 8.0, cy), Align2::LEFT_CENTER)
                            };
                            // Elided to the column, so nothing runs into the next.
                            let font = theme::regular(12.5);
                            let shown = crate::format::elide_to(p, text, &font, w - 14.0);
                            p.text(pos, al, shown, font, *c);
                            x += w;
                        }
                    }
                    p.hline(r.x_range(), r.bottom(), Stroke::new(1.0, t.border.gamma_multiply(0.5)));
                }
                if let Some(first) = first {
                    keys.scroll_rows(ui, start, first, stride);
                }
                keys.end(ui);
            });
    });
    jump
}

#[allow(clippy::too_many_arguments)]
fn properties(ui: &mut Ui, t: &Theme, run: &StrategyRun, sym: &str, tf: &str, f: &Fmt) {
    let p = &run.broker.props;
    let bars = &run.curves.time;
    let range = match (bars.first(), bars.last()) {
        (Some(a), Some(b)) => format!("{} — {}", time_text(*a, &f.tz), time_text(*b, &f.tz)),
        _ => "—".into(),
    };
    let size = match p.qty_type {
        opentern_engine::QtyType::Fixed => trf!("{} contracts", qty_text(p.qty_value)),
        opentern_engine::QtyType::Cash => f.money(p.qty_value),
        opentern_engine::QtyType::PercentOfEquity => trf!("{}% of equity", num(p.qty_value, 2)),
    };
    let commission = match p.commission {
        opentern_engine::Commission::Percent => format!("{}%", num(p.commission_value, 4)),
        opentern_engine::Commission::CashPerContract => trf!("{} per contract", f.money(p.commission_value)),
        opentern_engine::Commission::CashPerOrder => trf!("{} per order", f.money(p.commission_value)),
    };
    let v = |s: String| vec![(s, t.text)];
    let rows: Vec<(&str, Vec<(String, Color32)>)> = vec![
        (tr("Symbol"), v(sym.to_string())),
        (tr("Timeframe"), v(tf.to_string())),
        (tr("Trading range"), v(range)),
        (tr("Bars"), v(bars.len().to_string())),
        (tr("Initial capital"), v(f.money(p.initial_capital))),
        (tr("Order size"), v(size)),
        (tr("Pyramiding"), v(format!("{} orders", p.pyramiding.max(1)))),
        (tr("Commission"), v(commission)),
        (tr("Slippage"), v(format!("{} ticks", p.slippage))),
        (
            tr("Margin for long positions"),
            v(format!("{}%", num(p.margin_long, 0))),
        ),
        (
            tr("Margin for short positions"),
            v(format!("{}%", num(p.margin_short, 0))),
        ),
        (
            tr("Fill orders on bar close"),
            v(if p.process_orders_on_close { tr("On") } else { tr("Off") }.into()),
        ),
    ];
    table(ui, t, "props", &[tr("Value")], &rows);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dates button: picked from its menu, loaded, kept with the layout
    /// and the interval, read and set by the agent, and off again.
    #[test]
    fn the_dates_button() {
        let mut d = crate::drive::Driver::new("report-dates");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("dates.pine"),
            "//@version=6\nstrategy(\"Dates\", overlay = true)\n\
             if ta.crossover(close, ta.sma(close, 9))\n    strategy.entry(\"L\", strategy.long)\n\
             if ta.crossunder(close, ta.sma(close, 9))\n    strategy.close(\"L\")\n",
        )
        .unwrap();
        d.app.set_interval(Timeframe::parse("4h").unwrap());
        d.app.add_script("dates.pine");
        d.app.layout.tab = Some(crate::shell::Tab::Report);
        d.wait(|a| a.strategies.runs.iter().any(|r| !r.broker.trades.is_empty()));
        for _ in 0..20 {
            d.frame(vec![]);
        }
        let uid = d.app.strategies.runs[0].uid;
        let plain = format!("{:?}", d.app.strategies.runs[0].report.all);
        let text = d.app.dates_text(uid);
        let pill = d.text_rect(&text).expect("the button");
        d.click(pill.center());
        for name in ["Chart's candles", "3 months", "1 year", "5 years", "Pick dates"] {
            assert!(d.text_rect(name).is_some(), "{name}");
        }
        let year = d.text_rect("1 year").unwrap();
        d.click(year.center());
        assert_eq!(
            d.app.chart.studies.iter().find(|s| s.uid == uid).unwrap().range,
            Some(TestRange::Year)
        );
        let ready = |a: &App| a.strategies.runs.iter().any(|r| !r.loading && r.broker.span.is_some());
        d.wait(ready);
        let year = d.app.range_json(uid);
        assert_eq!(
            (year["range"].as_str(), year["loading"].as_bool()),
            (Some("1y"), Some(false))
        );
        let run = &d.app.strategies.runs[0];
        let from = run.broker.span.unwrap().0;
        assert!(run.broker.trades.len() > 20 && run.broker.trades.iter().all(|t| t.entry_time >= from));
        assert!(run.curves.time[0] >= from);
        let csv = trades_csv(&run.broker, &d.app.chart.tz);
        assert_eq!(csv.lines().count(), 1 + 2 * run.broker.trades.len());
        assert_eq!(d.app.chart.marks.as_ref().unwrap().links.len(), run.broker.trades.len());
        // Another interval and a restart keep them.
        d.app.set_interval(Timeframe::parse("1D").unwrap());
        d.wait(ready);
        assert!(d.app.strategies.runs[0].curves.time.len() > 300);
        d.app.save_layout_now();
        let json = d.app.store.layout_json(d.app.layout_id).unwrap().unwrap();
        assert!(json.contains("\"range\":\"1y\""));
        let state = d.app.chart.state();
        assert!(state.studies.iter().any(|s| s.range == Some(TestRange::Year)));
        // The agent sets others, and takes them back.
        let r = d
            .app
            .tool_strategy_settings(&serde_json::json!({"range": "2026-01-01..2026-03-31"}));
        assert!(r.to_string().contains("2026-03-31"), "{r}");
        d.wait(|a| ready(a) && a.strategies.runs[0].broker.span.unwrap().1 != i64::MAX);
        let b = &d.app.strategies.runs[0].broker;
        let to = b.span.unwrap().1;
        assert!(b.fills.iter().all(|f| f.time < to));
        let bad = d.app.tool_strategy_settings(&serde_json::json!({"range": "soon"}));
        assert!(bad.to_string().contains("two dates"));
        d.app.tool_strategy_settings(&serde_json::json!({"range": "chart"}));
        d.wait(|a| a.strategies.runs.iter().any(|r| !r.loading && r.broker.span.is_none()));
        assert_ne!(plain, "");
    }

    fn at(s: &str) -> i64 {
        s.parse::<jiff::Timestamp>().unwrap().as_millisecond()
    }

    /// What's left on the countdown of `id`'s bar stamped `bar`, in minutes.
    fn left(id: &str, tf: &str, bar: &str, ext: bool, now: &str) -> Option<i64> {
        let tf = Timeframe::parse(tf).unwrap();
        countdown_at(&Symbol::bare(id), tf, at(bar), ext, at(now)).map(|ms| ms / 60_000)
    }

    /// Every case that's wrong, not the first one only.
    fn all(cases: &[(Option<i64>, Option<i64>, &str)]) {
        let wrong: Vec<_> = cases.iter().filter(|(got, want, _)| got != want).collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Issue #171: ES1! on 1W showed 08:01:13 to go on Sunday 27 Dec 2026,
    /// with the week over since Thursday (Christmas Eve, an early close).
    #[test]
    fn a_finished_candle_has_no_countdown() {
        let (es, week) = ("CME_MINI:ES1!", "2026-12-21T00:00:00Z");
        let (aapl, tcs) = ("NASDAQ:AAPL", "NSE:TCS");
        all(&[
            (left(es, "1W", week, false, "2026-12-27T15:58:47Z"), None, "issue #171"),
            // Wednesday noon: to Thursday 13:15 New York.
            (
                left(es, "1W", week, false, "2026-12-23T17:00:00Z"),
                Some(25 * 60 + 15),
                "the week before Christmas",
            ),
            // In the daily break: over, and back at 18:00 with the next.
            (
                left(es, "1D", "2026-12-22T00:00:00Z", false, "2026-12-22T22:30:00Z"),
                None,
                "17:30",
            ),
            (
                left(es, "1D", "2026-12-23T00:00:00Z", false, "2026-12-22T23:30:00Z"),
                Some(22 * 60 + 30),
                "18:30",
            ),
            (
                left(es, "4h", "2026-12-22T20:00:00Z", false, "2026-12-22T21:00:00Z"),
                Some(60),
                "cut short at 17:00",
            ),
            // Stocks: the week ends Thursday at 13:00, a day at 16:00.
            (
                left(aapl, "1W", week, false, "2026-12-24T17:00:00Z"),
                Some(60),
                "early close",
            ),
            (left(aapl, "1W", week, false, "2026-12-24T18:30:00Z"), None, "after it"),
            (
                left(aapl, "1D", "2026-12-22T00:00:00Z", false, "2026-12-22T20:00:00Z"),
                Some(60),
                "15:00",
            ),
            (
                left(aapl, "1D", "2026-12-22T00:00:00Z", false, "2026-12-22T21:30:00Z"),
                None,
                "16:30",
            ),
            (
                left(aapl, "4h", "2026-12-22T18:30:00Z", false, "2026-12-22T20:00:00Z"),
                Some(60),
                "13:30's 4h",
            ),
            (
                left(aapl, "1h", "2026-12-22T20:30:00Z", false, "2026-12-22T20:45:00Z"),
                Some(15),
                "the last half hour",
            ),
            (
                left(aapl, "1h", "2026-12-22T20:30:00Z", false, "2026-12-22T21:15:00Z"),
                None,
                "shut, EXT off",
            ),
            // EXT on: 24h from 20:00 to 20:00, over once after hours are.
            (
                left(aapl, "24h", "2026-12-22T01:00:00Z", true, "2026-12-22T22:00:00Z"),
                Some(180),
                "24h, 17:00",
            ),
            (
                left(aapl, "24h", "2026-12-22T09:00:00Z", true, "2026-12-22T22:00:00Z"),
                Some(180),
                "24h from 4:00",
            ),
            (
                left(aapl, "24h", "2026-12-24T09:00:00Z", true, "2026-12-24T21:00:00Z"),
                Some(60),
                "early close + 4h",
            ),
            (
                left(aapl, "24h", "2026-12-24T09:00:00Z", true, "2026-12-25T01:30:00Z"),
                None,
                "the holiday",
            ),
            // A month: December's last session is Thursday the 31st.
            (
                left(aapl, "1M", "2026-12-01T00:00:00Z", false, "2026-12-31T20:00:00Z"),
                Some(60),
                "month",
            ),
            (
                left(aapl, "1M", "2026-12-01T00:00:00Z", false, "2026-12-31T22:00:00Z"),
                None,
                "month over",
            ),
            // India: Christmas Friday is a holiday; 15:30 India is 10:00 UTC.
            (
                left(tcs, "1W", week, false, "2026-12-24T09:00:00Z"),
                Some(60),
                "NSE week",
            ),
            (
                left(tcs, "1W", week, false, "2026-12-25T06:00:00Z"),
                None,
                "NSE Christmas",
            ),
            (
                left(tcs, "4h", "2026-12-22T07:45:00Z", false, "2026-12-22T09:00:00Z"),
                Some(60),
                "NSE 4h",
            ),
            (
                left("BSE:TCS", "1D", "2026-12-22T00:00:00Z", false, "2026-12-22T11:00:00Z"),
                None,
                "BSE evening",
            ),
            // Tokyo stops for lunch, 11:30 to 12:30 (02:30 UTC).
            (
                left("TVC:NI225", "1h", "2026-12-22T02:00:00Z", false, "2026-12-22T02:10:00Z"),
                Some(20),
                "lunch",
            ),
            // Currencies: a week ends Friday 17:00 New York.
            (
                left(
                    "OANDA:EURUSD",
                    "1W",
                    "2026-12-14T00:00:00Z",
                    false,
                    "2026-12-18T21:00:00Z",
                ),
                Some(60),
                "pair",
            ),
            (
                left(
                    "OANDA:EURUSD",
                    "1W",
                    "2026-12-14T00:00:00Z",
                    false,
                    "2026-12-19T12:00:00Z",
                ),
                None,
                "weekend",
            ),
            // Yahoo's days for pairs are London's, but Friday ends at 17:00.
            (
                left("FX:EURUSD", "1D", "2026-12-16T00:00:00Z", false, "2026-12-16T23:00:00Z"),
                Some(60),
                "London",
            ),
            (
                left("FX:EURUSD", "1D", "2026-12-18T00:00:00Z", false, "2026-12-18T21:00:00Z"),
                Some(60),
                "Friday",
            ),
        ]);
    }

    /// The clocks changed on Sunday 1 Nov 2026 in New York (and on 25 Oct in
    /// London): closes stay at the exchange's local time.
    #[test]
    fn countdowns_follow_the_clocks() {
        let week = "2026-10-26T00:00:00Z";
        all(&[
            (
                left("NASDAQ:AAPL", "1W", week, false, "2026-10-30T19:00:00Z"),
                Some(60),
                "EDT",
            ),
            (
                left(
                    "NASDAQ:AAPL",
                    "1W",
                    "2026-11-02T00:00:00Z",
                    false,
                    "2026-11-06T20:00:00Z",
                ),
                Some(60),
                "EST",
            ),
            (
                left("CME_MINI:ES1!", "1W", week, false, "2026-10-30T20:00:00Z"),
                Some(60),
                "futures, EDT",
            ),
            (
                left(
                    "CME_MINI:ES1!",
                    "1D",
                    "2026-11-02T00:00:00Z",
                    false,
                    "2026-11-01T23:00:00Z",
                ),
                Some(23 * 60),
                "EST",
            ),
        ]);
    }

    /// Crypto never closes: to the bar's end, then 00:00 until the next one
    /// is in, but not for a pair that stopped trading.
    #[test]
    fn crypto_counts_down_as_ever() {
        let btc = "BINANCE:BTCUSDT";
        all(&[
            (
                left(btc, "1W", "2026-12-21T00:00:00Z", false, "2026-12-27T16:00:00Z"),
                Some(480),
                "Sunday",
            ),
            (
                left(btc, "1D", "2026-12-25T00:00:00Z", false, "2026-12-25T23:00:00Z"),
                Some(60),
                "Christmas",
            ),
            (
                left(btc, "1h", "2026-12-25T10:00:00Z", false, "2026-12-25T11:01:00Z"),
                Some(-1),
                "next not in yet",
            ),
            (
                left(btc, "1h", "2026-12-25T10:00:00Z", false, "2026-12-25T13:01:00Z"),
                None,
                "gone",
            ),
        ]);
    }

    /// The newest bar of `s` on `tf` that a source `late` (ms) has sent by
    /// `now`.
    fn newest_bar(s: &Symbol, tf: Timeframe, now: i64, late: i64) -> i64 {
        use opentern_core::{Unit, bartime, calendar::Market};
        const DAY: i64 = 86_400_000;
        let m = Market::of(s);
        let day = bartime::local_day_in(m, now);
        let mut windows = (day - 7..=day + 1).flat_map(|d| {
            match m {
                Market::Crypto => vec![(d * DAY, (d + 1) * DAY)],
                _ => opentern_core::calendar::windows_on(m, bartime::date_of(d)),
            }
            .into_iter()
            .map(move |w| (d, w))
        });
        let seen = now - late;
        let (d, (open, close)) = windows.rfind(|(_, w)| w.0 <= seen).unwrap();
        let date = bartime::date_of(d);
        match tf.unit {
            Unit::Day => d * DAY,
            Unit::Week => (d - i64::from(date.weekday().to_monday_zero_offset())) * DAY,
            Unit::Month => (d - i64::from(date.day()) + 1) * DAY,
            _ => {
                let ms = tf.millis().unwrap();
                open + (seen.min(close - 1) - open) / ms * ms
            }
        }
    }

    /// Issue #179: ES1!, 10 minutes late, had no countdown on 5m (as if its
    /// market were shut) beside a 15m that did. At one moment every interval
    /// says the same, for every kind of market.
    #[test]
    fn every_interval_agrees_on_whether_it_trades() {
        const INTRADAY: [&str; 9] = ["1m", "2m", "3m", "5m", "10m", "15m", "30m", "1h", "4h"];
        let now = at("2026-12-29T00:56:45Z");
        let es = Symbol::bare("CME_MINI:ES1!");
        let of = |tf: &str| {
            let tf = Timeframe::parse(tf).unwrap();
            countdown_late(&es, tf, newest_bar(&es, tf, now, 600_000), false, now, 600_000)
        };
        assert_eq!((of("5m"), of("15m")), (Some(195_000), Some(195_000)), "the issue's own");
        let mut wrong = Vec::new();
        for (id, late, open, shut) in [
            // (18:15 on Sunday, the evening, 16:59; the break, Saturday,
            // Christmas.)
            (
                "CME_MINI:ES1!",
                10,
                &["2026-12-27T23:15:00Z", "2026-12-29T00:56:45Z", "2026-12-29T21:59:00Z"][..],
                &["2026-12-29T22:05:00Z", "2026-12-26T17:00:00Z", "2026-12-25T17:00:00Z"][..],
            ),
            (
                "COMEX:GC1!",
                10,
                &["2026-12-29T03:07:00Z"][..],
                &["2026-12-29T22:30:00Z"][..],
            ),
            ("FX:EURUSD", 0, &["2026-12-29T17:01:30Z"], &["2026-12-26T17:00:00Z"]),
            ("NASDAQ:AAPL", 0, &["2026-12-29T20:59:00Z"], &["2026-12-29T22:00:00Z"]),
            (
                "BMFBOVESPA:PETR4",
                15,
                &["2026-12-29T17:01:00Z"],
                &["2026-12-29T23:30:00Z"],
            ),
            ("NSE:TCS", 0, &["2026-12-29T06:01:00Z"], &["2026-12-29T12:00:00Z"]),
            ("TVC:NI225", 0, &["2026-12-29T01:01:00Z"], &["2026-12-29T08:00:00Z"]),
            ("BINANCE:BTCUSDT", 0, &["2026-12-26T17:01:00Z"], &[]),
        ] {
            let s = Symbol::bare(id);
            let late = late * 60_000;
            for (now, open) in open.iter().map(|t| (t, true)).chain(shut.iter().map(|t| (t, false))) {
                // (A week or month goes on over a night.)
                let long: &[&str] = if open { &["1D", "1W", "1M"] } else { &["1D"] };
                for name in INTRADAY.iter().chain(long) {
                    let tf = Timeframe::parse(name).unwrap();
                    let bar = newest_bar(&s, tf, at(now), late);
                    let left = countdown_late(&s, tf, bar, false, at(now), late);
                    if left.is_some_and(|l| l > 0) != open {
                        wrong.push((id, *now, *name, open, left));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        // One that stopped coming has none.
        let five = Timeframe::parse("5m").unwrap();
        let old = now - 3_600_000;
        assert_eq!(
            countdown_late(&es, five, old - old % 300_000, false, now, 600_000),
            None
        );
    }

    /// A bar whose late prices are still coming isn't closed to scripts.
    #[test]
    fn a_late_bar_is_forming_until_its_prices_are_in() {
        let five = Timeframe::parse("5m").unwrap();
        let forming = |id: &str, bar: &str, now: &str, late: i64| {
            forming_late(&Symbol::bare(id), five, at(bar), false, at(now), late * 60_000)
        };
        let bar = "2026-12-29T00:45:00Z";
        assert!(forming("COMEX:GC1!", bar, "2026-12-29T00:56:00Z", 10));
        assert!(!forming("COMEX:GC1!", bar, "2026-12-29T01:00:01Z", 10));
        // Ones that aren't late close on time.
        assert!(!forming(
            "NASDAQ:AAPL",
            "2026-12-29T15:45:00Z",
            "2026-12-29T15:50:01Z",
            0
        ));
    }

    /// "Once per bar close" has Friday's close on Friday (issue #171).
    #[test]
    fn a_close_settles_when_its_market_shuts() {
        let settles = |id: &str, tf: &str, bar: &str, ext| {
            let t = settles_at(&Symbol::bare(id), Timeframe::parse(tf).unwrap(), at(bar), ext);
            jiff::Timestamp::from_millisecond(t).unwrap().to_string()
        };
        let (aapl, fri) = ("NASDAQ:AAPL", "2026-12-18T00:00:00Z");
        assert_eq!(settles(aapl, "1D", fri, false), "2026-12-18T21:01:00Z");
        assert_eq!(settles(aapl, "1D", fri, true), "2026-12-19T01:01:00Z");
        assert_eq!(
            settles(aapl, "1h", "2026-12-18T20:30:00Z", false),
            "2026-12-18T21:01:00Z"
        );
        assert_eq!(
            settles("BINANCE:BTCUSDT", "1h", "2026-12-18T20:00:00Z", false),
            "2026-12-18T21:01:00Z"
        );
        let gold = Symbol {
            kind: opentern_core::AssetKind::Commodity,
            ..Symbol::bare("COMEX:GC1!")
        };
        let t = settles_at(&gold, Timeframe::parse("1D").unwrap(), at(fri), false);
        let late = if opentern_data::hub::delayed_minutes(&gold).is_some() {
            11
        } else {
            1
        };
        assert_eq!(t, at("2026-12-18T22:00:00Z") + late * 60_000);
    }

    /// Whether the newest candle can still change.
    #[test]
    fn a_candle_is_finished_when_its_market_is() {
        let forming = |id: &str, tf: &str, bar: &str, ext: bool, now: &str| {
            Some(i64::from(forming_at(
                &Symbol::bare(id),
                Timeframe::parse(tf).unwrap(),
                at(bar),
                ext,
                at(now),
            )))
        };
        let (yes, no) = (Some(1), Some(0));
        let aapl = "NASDAQ:AAPL";
        all(&[
            (
                forming(aapl, "5m", "2026-12-22T13:00:00Z", true, "2026-12-22T13:02:00Z"),
                yes,
                "pre-market",
            ),
            (
                forming(aapl, "1h", "2026-12-22T22:00:00Z", true, "2026-12-22T22:30:00Z"),
                yes,
                "after hours",
            ),
            (
                forming(aapl, "1h", "2026-12-22T20:30:00Z", false, "2026-12-22T21:10:00Z"),
                no,
                "closed, EXT off",
            ),
            (
                forming(aapl, "1D", "2026-12-22T00:00:00Z", true, "2026-12-22T22:30:00Z"),
                no,
                "a day after 16:00",
            ),
            (
                forming(aapl, "1W", "2026-12-14T00:00:00Z", false, "2026-12-16T03:00:00Z"),
                yes,
                "midweek, at night",
            ),
            (
                forming(aapl, "1M", "2026-12-01T00:00:00Z", false, "2026-12-15T03:00:00Z"),
                yes,
                "a month, at night",
            ),
            (
                forming(aapl, "1M", "2026-11-01T00:00:00Z", false, "2026-12-01T15:00:00Z"),
                no,
                "last month",
            ),
            (
                forming("TVC:NI225", "1D", "2026-12-22T00:00:00Z", false, "2026-12-22T03:00:00Z"),
                yes,
                "over lunch",
            ),
            (
                forming(
                    "CME_MINI:ES1!",
                    "1D",
                    "2026-12-22T00:00:00Z",
                    false,
                    "2026-12-22T22:30:00Z",
                ),
                no,
                "daily break",
            ),
            (
                forming(
                    "CME_MINI:ES1!",
                    "1D",
                    "2026-12-22T00:00:00Z",
                    false,
                    "2026-12-22T21:30:00Z",
                ),
                yes,
                "16:30",
            ),
            (
                forming(
                    "CME_MINI:ES1!",
                    "1W",
                    "2026-12-21T00:00:00Z",
                    false,
                    "2026-12-27T23:30:00Z",
                ),
                no,
                "Sunday evening",
            ),
            (
                forming(
                    "BINANCE:BTCUSDT",
                    "1D",
                    "2026-12-22T00:00:00Z",
                    false,
                    "2026-12-22T23:59:00Z",
                ),
                yes,
                "crypto",
            ),
        ]);
    }

    /// Headline cards (issue #67): second figures go where they fit, in
    /// order, after every label and value has its room.
    #[test]
    fn cards_share_the_row() {
        let close = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01);
        // Everything fits: by size.
        assert!(close(&share(600.0, &[200.0, 100.0], &[150.0, 100.0]), &[400.0, 200.0]));
        // Room for the first second figure only.
        let w = share(420.0, &[200.0, 100.0, 200.0], &[100.0, 100.0, 100.0]);
        assert!(w[0] >= 200.0 && w[2] < 200.0, "{w:?}");
        assert!((w.iter().sum::<f32>() - 420.0).abs() < 0.01);
        // Not even the labels fit: by their size.
        assert!(close(&share(100.0, &[300.0, 100.0], &[150.0, 50.0]), &[75.0, 25.0]));
    }

    /// A card's label stays inside it, smaller or cut short if need be.
    #[test]
    fn a_cards_label_stays_inside_it() {
        let ctx = egui::Context::default();
        theme::install_fonts(&ctx, theme::FONTS[0].name);
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        let t = theme::now(&ctx);
        for w in [110.0, 150.0, 155.0, 200.0] {
            for label in [
                "Net P&L",
                "Backtest's max drawdown",
                "Maximaler Drawdown, schlechteste 5 %",
            ] {
                let mut card = egui::Rect::NOTHING;
                let mut out = ctx.run_ui(Default::default(), |ui| {
                    card = egui::Rect::from_min_size(ui.cursor().min, vec2(w, 54.0));
                    kpi(ui, &t, w, false, label, "58.13%", "", t.text);
                });
                out.textures_delta.clear();
                let mut texts = 0;
                for s in &out.shapes {
                    if let egui::Shape::Text(s) = &s.shape {
                        texts += 1;
                        let right = s.pos.x + s.galley.size().x;
                        assert!(right <= card.right() - 11.0, "{w} {:?}: {right}", s.galley.text());
                    }
                }
                assert_eq!(texts, 2);
            }
        }
    }

    fn flat_forming_bars() -> [Bar; 2] {
        std::array::from_fn(|i| Bar {
            time: i as i64 * 60_000,
            open: 100.0,
            high: 100.0,
            low: 100.0,
            close: 100.0,
            quote_volume: None,
            volume: 1.0,
        })
    }

    #[test]
    fn coof_only_projection_excludes_orders_from_the_ordinary_forming_calculation() {
        let source = r#"//@version=6
strategy("COOF without a triggering fill", calc_on_order_fills=true, calc_on_every_tick=false, process_orders_on_close=true)
if bar_index == 1
    strategy.entry("S", strategy.long, qty=1)
"#;
        let script = opentern_pine::compile(source, "coof_without_trigger.pine", Default::default()).unwrap();
        let bars = flat_forming_bars();
        let tf = Timeframe::parse("1m").unwrap();
        let mut inst = Instance::with_factory(script.meta(), &script.meta().default_inputs(), script.factory());
        inst.recompute(&bars, &[], tf);

        let committed = inst.state().and_then(broker_of).unwrap();
        assert!(committed.pending.is_empty());
        assert!(committed.fills.is_empty());
        assert_eq!(committed.position_size(), 0.0);
        let latest = inst.latest_state().and_then(broker_of).unwrap();
        assert_eq!(
            (latest.props.calc_on_order_fills, latest.props.calc_on_every_tick),
            (true, false)
        );
        assert!(latest.fills.is_empty());

        let projected = closed_broker(&inst, &bars, true).unwrap();
        assert_eq!(
            projected.fills, committed.fills,
            "there was no fill to authorize a Pine callback on the forming bar"
        );
        assert!(projected.pending.is_empty());
        assert!(projected.trades.is_empty());
        assert_eq!(projected.position_size(), 0.0);

        inst.update_with_last(&bars, &[], tf, false);
        let closed = closed_broker(&inst, &bars, false).unwrap();
        assert_eq!(closed.fills.len(), 1);
        assert_eq!((closed.fills[0].id.as_str(), closed.fills[0].bar), ("S", 1));
        assert_eq!(closed.position_size(), 1.0);

        let mut history = inst.with_inputs(&inst.inputs);
        history.recompute_with_last(&bars, &[], tf, false);
        assert_eq!(closed_broker(&history, &bars, false).unwrap(), closed);
        let next = Bar {
            time: 120_000,
            ..bars[1]
        };
        let bars = [bars[0], bars[1], next];
        inst.update(&bars, &[], tf);
        assert_eq!(inst.state().and_then(broker_of), Some(&closed));
    }

    #[test]
    fn coof_only_projects_a_callback_exit_and_defers_the_ordinary_exit() {
        let bars = flat_forming_bars();
        let tf = Timeframe::parse("1m").unwrap();
        // E is waiting from the confirmed bar. The first execution on the
        // forming bar is its fill callback. The next ordinary calculation
        // may only run when the bar is confirmed.
        let [callback, mut ordinary] = [1, 2].map(|exit_execution| {
            let source = format!(
                r#"//@version=6
strategy("COOF exit timing", calc_on_order_fills=true, calc_on_every_tick=false)
if bar_index == 0 and barstate.isconfirmed
    strategy.entry("E", strategy.long, qty=1)
varip int executions = 0
if barstate.isrealtime and bar_index == 1
    executions += 1
    if executions == {exit_execution} and strategy.position_size > 0
        strategy.close("E", immediately=true)
"#
            );
            let script = opentern_pine::compile(&source, "coof_exit_timing.pine", Default::default()).unwrap();
            let mut inst = Instance::with_factory(script.meta(), &script.meta().default_inputs(), script.factory());
            inst.recompute(&bars, &[], tf);
            inst
        });

        assert_eq!(
            callback.state().and_then(broker_of),
            ordinary.state().and_then(broker_of)
        );
        let committed = callback.state().and_then(broker_of).unwrap();
        assert!(committed.fills.is_empty());
        assert_eq!(committed.pending.len(), 1);
        assert_eq!(committed.pending[0].id, "E");
        let callback_broker = closed_broker(&callback, &bars, true).unwrap();
        assert_eq!(callback_broker.fills.len(), 2);
        assert_eq!(callback_broker.trades.len(), 1);
        assert!(callback_broker.fills[1].exit);
        ordinary.update(&bars, &[], tf);
        let ordinary_broker = closed_broker(&ordinary, &bars, true).unwrap();
        assert_eq!(ordinary_broker.fills, callback_broker.fills[..1]);
        assert!(ordinary_broker.trades.is_empty());
        assert_eq!(ordinary_broker.position_size(), 1.0);

        ordinary.update_with_last(&bars, &[], tf, false);
        let closed = closed_broker(&ordinary, &bars, false).unwrap();
        assert_eq!(closed.fills, callback_broker.fills);
        assert_eq!(closed.trades, callback_broker.trades);
    }

    #[test]
    fn coof_only_carries_the_waiting_order_until_a_realtime_callback() {
        let source = r#"//@version=6
strategy("COOF carried cancellation", calc_on_order_fills=true, calc_on_every_tick=false, process_orders_on_close=false)
if bar_index == 0 and barstate.isconfirmed
    strategy.entry("E", strategy.long, qty=1, limit=99)
if barstate.isrealtime and not barstate.isconfirmed
    if strategy.position_size == 0
        strategy.cancel("E")
    else
        strategy.exit("X", "E", limit=101)
"#;
        let script = opentern_pine::compile(source, "coof_carried_cancellation.pine", Default::default()).unwrap();
        let inputs = script.meta().default_inputs();
        let tf = Timeframe::parse("1m").unwrap();
        let mut bars = flat_forming_bars();
        let mut live = Instance::with_factory(script.meta(), &inputs, script.factory());
        live.recompute(&bars, &[], tf);

        let committed = live.state().and_then(broker_of).unwrap();
        assert_eq!(committed.pending.len(), 1);
        assert_eq!(committed.pending[0].id, "E");
        let first = live.latest_state().and_then(broker_of).unwrap();
        assert!(first.fills.is_empty());
        assert_eq!(first.pending, committed.pending);

        bars[1].low = 98.0;
        bars[1].high = 103.0;
        bars[1].close = 101.0;
        live.update(&bars, &[], tf);
        let carried = closed_broker(&live, &bars, true).unwrap();

        let mut fresh = live.with_inputs(&inputs);
        fresh.recompute(&bars, &[], tf);
        let recomputed = fresh.latest_state().and_then(broker_of).unwrap();
        let fills: Vec<_> = recomputed
            .fills
            .iter()
            .map(|fill| (fill.id.as_str(), fill.bar, fill.price))
            .collect();
        assert_eq!(fills, [("E", 1, 99.0), ("X", 1, 101.0)]);
        assert_eq!(recomputed.trades.len(), 1);
        assert_eq!(carried.fills, recomputed.fills);
        assert_eq!(carried.trades, recomputed.trades);
        assert_eq!(carried.pending, recomputed.pending);
        assert_eq!(carried.position_size(), recomputed.position_size());
    }

    #[test]
    fn forming_fill_callback_trade_survives_projection_after_recompute() {
        let bars = [
            Bar {
                time: 0,
                open: 100.0,
                high: 100.0,
                low: 100.0,
                close: 100.0,
                quote_volume: None,
                volume: 1.0,
            },
            Bar {
                time: 60_000,
                open: 100.0,
                high: 102.0,
                low: 100.0,
                close: 102.0,
                quote_volume: None,
                volume: 1.0,
            },
        ];
        let tf = Timeframe::parse("1m").unwrap();
        for every_tick in [true, false] {
            let source = format!(
                r#"//@version=6
strategy("Forming callback trade", calc_on_every_tick={every_tick}, calc_on_order_fills=true)
if bar_index == 0
    strategy.entry("E", strategy.long, qty=1)
if barstate.isrealtime and strategy.position_size > 0
    strategy.exit("X", "E", limit=101)
"#
            );
            let script = opentern_pine::compile(&source, "forming_callback.pine", Default::default()).unwrap();
            let inputs = script.meta().default_inputs();
            let mut old = Instance::with_factory(script.meta(), &inputs, script.factory());
            old.recompute(&bars, &[], tf);
            assert!(old.state().and_then(broker_of).unwrap().fills.is_empty());

            let mut replacement = old.with_inputs(&inputs);
            replacement.show_meanwhile(old);
            let meanwhile = closed_broker(&replacement, &bars, true).unwrap();
            assert_eq!(meanwhile.trades.len(), 1);
            assert_eq!(meanwhile.fills.len(), 2);

            replacement.recompute(&bars, &[], tf);
            assert!(replacement.state().and_then(broker_of).unwrap().fills.is_empty());
            let latest = replacement.latest_state().and_then(broker_of).unwrap();
            assert_eq!(latest.fills, meanwhile.fills);
            assert_eq!(latest.trades, meanwhile.trades);
            let exit = &latest.fills[1];
            assert_eq!((exit.id.as_str(), exit.bar, exit.price), ("X", 1, 101.0));
            assert!(exit.exit);
            assert_eq!(latest.position_size(), 0.0);

            let projected = closed_broker(&replacement, &bars, true).unwrap();
            assert_eq!(projected.fills, latest.fills, "calc_on_every_tick={every_tick}");
            assert_eq!(projected.trades, latest.trades);
            assert_eq!(projected.position_size(), latest.position_size());
            assert_eq!(projected.equity, latest.equity);
            assert_eq!(meanwhile.equity, latest.equity);
            let chart_marks = marks(&projected);
            assert_eq!(chart_marks.fills.len(), 2);
            assert_eq!(chart_marks.links.len(), 1);
            assert_eq!(Report::new(&projected, &bars).all.total_trades, 1);
        }
    }

    #[test]
    fn forming_tick_execution_is_projected_only_when_enabled() {
        let bars: [Bar; 2] = std::array::from_fn(|i| Bar {
            time: i as i64 * 60_000,
            open: 100.0,
            high: 100.0,
            low: 100.0,
            close: 100.0,
            quote_volume: None,
            volume: 1.0,
        });
        let tf = Timeframe::parse("1m").unwrap();
        for every_tick in [false, true] {
            let source = format!(
                r#"//@version=6
strategy("Forming tick execution", calc_on_every_tick={every_tick}, calc_on_order_fills=false)
if bar_index == 0
    strategy.entry("E", strategy.long, qty=1)
if barstate.isrealtime and strategy.position_size > 0
    strategy.close("E", immediately=true)
"#
            );
            let script = opentern_pine::compile(&source, "forming_tick.pine", Default::default()).unwrap();
            let mut inst = Instance::with_factory(script.meta(), &script.meta().default_inputs(), script.factory());
            inst.recompute(&bars, &[], tf);
            let latest = inst.latest_state().and_then(broker_of).unwrap();
            let projected = closed_broker(&inst, &bars, true).unwrap();
            assert_eq!(&projected, latest);
            if every_tick {
                assert_eq!(projected.fills.len(), 2);
                assert_eq!(projected.trades.len(), 1);
            } else {
                assert_eq!(projected.fills.len(), 1);
                assert!(projected.trades.is_empty());
                assert_eq!(projected.position_size(), 1.0);
                inst.update_with_last(&bars, &[], tf, false);
                let closed = closed_broker(&inst, &bars, false).unwrap();
                assert_eq!(closed.fills.len(), 2);
                assert_eq!(closed.trades.len(), 1);
            }
        }
    }

    #[test]
    fn number_formatting() {
        assert_eq!(grouped(1234567.891, 2), "1,234,567.89");
        assert_eq!(grouped(-12.5, 2), "−12.50");
        assert_eq!(grouped(-0.001, 2), "0.00");
        assert_eq!(pct(f64::NAN), "—");
    }

    #[test]
    fn python_intents_replay_through_the_broker() {
        let bars: Vec<Bar> = (0..6)
            .map(|i| Bar {
                time: i * 60_000,
                open: 10.0 + i as f64,
                high: 11.0 + i as f64,
                low: 9.0 + i as f64,
                close: 10.5 + i as f64,
                quote_volume: None,
                volume: 1.0,
            })
            .collect();
        let intents = vec![
            serde_json::json!({"bar": 0, "type": "entry", "id": "L", "long": true, "qty": 2.0}),
            serde_json::json!({"bar": 3, "type": "close", "id": "L"}),
        ];
        let zero = vec![serde_json::json!({"bar": 0, "type": "entry", "id": "L", "long": true, "qty": 0.0})];
        assert!(replay(Props::default(), &zero, &bars, false, None).lots.is_empty());
        let b = replay(Props::default(), &intents, &bars, false, None);
        assert_eq!(b.trades.len(), 1);
        assert_eq!((b.trades[0].entry_price, b.trades[0].exit_price), (11.0, 14.0));
        assert_eq!(b.trades[0].qty, 2.0);
        let m = marks(&b);
        assert_eq!(m.fills.len(), 2);
        assert_eq!((m.fills[0].signal(), m.fills[0].qty), ("L", 2.0));
        let csv = trades_csv(&b, &jiff::tz::TimeZone::UTC);
        assert_eq!(csv.lines().count(), 3);
        assert!(csv.lines().nth(1).unwrap().starts_with("1,Entry long,\"L\""));
    }
}
