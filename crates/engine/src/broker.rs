//! The broker emulator. Driven bar by bar:
//!
//! 1. [`Broker::open_bar`] fills what was ordered on the previous bar:
//!    market orders at this bar's open, then stops and limits along the
//!    intrabar path TradingView assumes (open → the nearer of high/low →
//!    the other → close).
//! 2. The strategy runs on the bar's close and places orders with
//!    [`Broker::submit`] (it can read the position meanwhile).
//! 3. [`Broker::close_bar`] fills market orders at the close when
//!    `process_orders_on_close` is set, and records equity.
//!
//! Pine strategies with `calc_on_order_fills` use a resumable intrabar path
//! and recalculate between groups of fills.

use opentern_core::Bar;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QtyType {
    Fixed,
    Cash,
    PercentOfEquity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Commission {
    Percent,
    CashPerContract,
    CashPerOrder,
}

/// `strategy(...)`'s properties (TradingView's defaults).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Props {
    pub initial_capital: f64,
    pub qty_type: QtyType,
    pub qty_value: f64,
    /// Extra entries allowed in the same direction (0 = one position).
    pub pyramiding: u32,
    pub commission: Commission,
    pub commission_value: f64,
    /// Ticks added against every market and stop fill.
    pub slippage: u32,
    pub process_orders_on_close: bool,
    pub calc_on_order_fills: bool,
    /// Runs on every update of a live bar, its orders kept between updates;
    /// off, a live bar's orders are as if it ran once, at the close.
    pub calc_on_every_tick: bool,
    /// The symbol's tick size (for slippage and tick-based exits).
    pub mintick: f64,
    /// Margin for longs and shorts, percent (100 = no leverage).
    pub margin_long: f64,
    pub margin_short: f64,
    /// `strategy.risk.allow_entry_in`: only longs (`Some(true)`) or only
    /// shorts (`Some(false)`); an entry the other way closes the position.
    pub allow_entry_in: Option<bool>,
    /// The smallest tradable quantity (`syminfo.mincontract`): sizes
    /// worked out from cash or equity are rounded down to it, as are
    /// margin-call liquidations. 0 = fractional.
    #[serde(default)]
    pub min_qty: f64,
    /// Pine v6's `strategy.exit`: given both `limit` and `profit` (or
    /// `stop` and `loss`), the level price reaches first wins. v5 always
    /// took the absolute price.
    #[serde(default = "yes")]
    pub nearest_exit: bool,
    /// `close_entries_rule = "ANY"`: an exit closes the entry it names.
    /// Otherwise the oldest entries close first ("FIFO").
    #[serde(default)]
    pub close_any: bool,
    /// `backtest_fill_limits_assumption`: ticks the price must go past a
    /// limit for it to fill.
    #[serde(default)]
    pub limit_ticks: u32,
    /// `fill_orders_on_standard_ohlc`: on a Heikin Ashi chart, orders fill
    /// at the bars as they traded, not the chart's (the script still runs
    /// on the chart's). The runtime hands the broker those bars.
    #[serde(default)]
    pub standard_ohlc: bool,
    /// `use_bar_magnifier`: historical bars fill along the lower-timeframe
    /// bars inside them ([`magnifier_tf`]) where there are some.
    #[serde(default)]
    pub magnifier: bool,
    /// `risk_free_rate`, percent a year: what Sharpe and Sortino measure
    /// returns against.
    #[serde(default = "two")]
    pub risk_free_rate: f64,
    /// How margin calls work (Opentern's own setting; not in Pine).
    #[serde(default)]
    pub margin_calls: MarginCalls,
}

fn yes() -> bool {
    true
}

fn two() -> f64 {
    2.0
}

/// How margin calls work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarginCalls {
    /// Below the maintenance margin (half the margin in use), sell enough to
    /// cover the full margin, where equity crossed that line; a reversal a
    /// little short of margin opens smaller.
    #[default]
    Maintenance,
    /// As TradingView: below the full margin, sell four times the shortfall
    /// at that price; only the margin counts for whether an entry is
    /// affordable. A reversal whose margin is covered opens at full size even
    /// when the exit's commission leaves it short (a margin call trims it);
    /// one whose margin isn't covered doesn't fill at all, and the position
    /// stays.
    Strict,
}

/// The lower timeframe the bar magnifier looks inside a chart bar with:
/// TradingView's table (a chart timeframe takes the row at or below it).
/// None for second charts and shorter, which it doesn't magnify.
pub fn magnifier_tf(chart: opentern_core::Timeframe) -> Option<opentern_core::Timeframe> {
    const MIN: i64 = 60_000;
    const DAY: i64 = 1_440 * MIN;
    // A month (no fixed length) takes the longest row.
    let ms = chart.millis().unwrap_or(i64::MAX);
    let ltf = [
        (7 * DAY, "1D"),
        (3 * DAY, "4h"),
        (DAY, "1h"),
        (240 * MIN, "30"),
        (60 * MIN, "10"),
        (30 * MIN, "5"),
        (15 * MIN, "2"),
        (10 * MIN, "1"),
        (5 * MIN, "30S"),
        (MIN, "10S"),
        (30_000, "5S"),
    ]
    .into_iter()
    .find(|(at, _)| ms >= *at)?
    .1;
    opentern_core::Timeframe::parse(ltf)
}

/// `syminfo.mincontract` by `syminfo.type`: whole shares and contracts;
/// crypto and forex trade in fractions.
pub fn min_qty_for(kind: &str) -> f64 {
    match kind {
        "crypto" | "forex" => 0.0,
        _ => 1.0,
    }
}

impl Default for Props {
    fn default() -> Self {
        Props {
            initial_capital: 1_000_000.0,
            qty_type: QtyType::Fixed,
            qty_value: 1.0,
            pyramiding: 0,
            commission: Commission::Percent,
            commission_value: 0.0,
            slippage: 0,
            process_orders_on_close: false,
            calc_on_order_fills: false,
            calc_on_every_tick: false,
            mintick: 0.01,
            margin_long: 100.0,
            margin_short: 100.0,
            allow_entry_in: None,
            min_qty: 0.0,
            nearest_exit: true,
            close_any: false,
            limit_ticks: 0,
            standard_ohlc: false,
            magnifier: false,
            risk_free_rate: two(),
            margin_calls: MarginCalls::Maintenance,
        }
    }
}

/// `base` with `over`'s keys replaced (both JSON objects).
pub fn merge_json(base: &serde_json::Value, over: &serde_json::Value) -> serde_json::Value {
    let mut out = base.as_object().cloned().unwrap_or_default();
    if let Some(o) = over.as_object() {
        for (k, v) in o {
            out.insert(k.clone(), v.clone());
        }
    }
    serde_json::Value::Object(out)
}

impl Props {
    /// From Pine/Python `strategy(...)` arguments as JSON, for a symbol
    /// with this tick size and minimum quantity ([`min_qty_for`]).
    /// `pine_version` (set by the Pine compiler) picks v5's or v6's rules.
    pub fn from_json(v: &serde_json::Value, mintick: f64, min_qty: f64) -> Props {
        let d = Props::default();
        let f = |k: &str, def: f64| v.get(k).and_then(|x| x.as_f64()).unwrap_or(def);
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("");
        let v6 = f("pine_version", 6.0) >= 6.0;
        // Margin defaults to 100% in Pine v6 and to 0 (never checked) in v5.
        let margin = if v6 { 100.0 } else { 0.0 };
        Props {
            initial_capital: f("initial_capital", d.initial_capital),
            qty_type: match s("default_qty_type") {
                "cash" | "strategy.cash" => QtyType::Cash,
                "percent_of_equity" | "strategy.percent_of_equity" => QtyType::PercentOfEquity,
                _ => QtyType::Fixed,
            },
            qty_value: f("default_qty_value", 1.0),
            pyramiding: f("pyramiding", 0.0) as u32,
            commission: match s("commission_type") {
                "cash_per_contract" | "strategy.commission.cash_per_contract" => Commission::CashPerContract,
                "cash_per_order" | "strategy.commission.cash_per_order" => Commission::CashPerOrder,
                _ => Commission::Percent,
            },
            commission_value: f("commission_value", 0.0),
            slippage: f("slippage", 0.0) as u32,
            process_orders_on_close: v
                .get("process_orders_on_close")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
            calc_on_order_fills: v.get("calc_on_order_fills").and_then(|x| x.as_bool()).unwrap_or(false),
            calc_on_every_tick: v.get("calc_on_every_tick").and_then(|x| x.as_bool()).unwrap_or(false),
            mintick: if mintick > 0.0 { mintick } else { d.mintick },
            margin_long: f("margin_long", margin),
            margin_short: f("margin_short", margin),
            allow_entry_in: None,
            min_qty,
            nearest_exit: v6,
            close_any: s("close_entries_rule").eq_ignore_ascii_case("any"),
            limit_ticks: f("backtest_fill_limits_assumption", 0.0).max(0.0) as u32,
            standard_ohlc: v
                .get("fill_orders_on_standard_ohlc")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
            magnifier: v.get("use_bar_magnifier").and_then(|x| x.as_bool()).unwrap_or(false),
            risk_free_rate: f("risk_free_rate", d.risk_free_rate),
            margin_calls: if s("margin_calls") == "strict" {
                MarginCalls::Strict
            } else {
                MarginCalls::Maintenance
            },
        }
    }

    /// The `strategy(...)` arguments these properties come from (the
    /// inverse of [`Props::from_json`], minus `mintick`).
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "initial_capital": self.initial_capital,
            "default_qty_type": match self.qty_type {
                QtyType::Fixed => "fixed",
                QtyType::Cash => "cash",
                QtyType::PercentOfEquity => "percent_of_equity",
            },
            "default_qty_value": self.qty_value,
            "pyramiding": self.pyramiding,
            "commission_type": match self.commission {
                Commission::Percent => "percent",
                Commission::CashPerContract => "cash_per_contract",
                Commission::CashPerOrder => "cash_per_order",
            },
            "commission_value": self.commission_value,
            "slippage": self.slippage,
            "process_orders_on_close": self.process_orders_on_close,
            "calc_on_order_fills": self.calc_on_order_fills,
            "calc_on_every_tick": self.calc_on_every_tick,
            "margin_long": self.margin_long,
            "margin_short": self.margin_short,
            "close_entries_rule": if self.close_any { "ANY" } else { "FIFO" },
            "backtest_fill_limits_assumption": self.limit_ticks,
            "fill_orders_on_standard_ohlc": self.standard_ohlc,
            "use_bar_magnifier": self.magnifier,
            "risk_free_rate": self.risk_free_rate,
            "margin_calls": match self.margin_calls {
                MarginCalls::Maintenance => "maintenance",
                MarginCalls::Strict => "strict",
            },
        })
    }

    /// The keys of `self.to_json()` that differ from `base`'s.
    pub fn diff_json(&self, base: &Props) -> serde_json::Value {
        let (a, b) = (self.to_json(), base.to_json());
        let mut out = serde_json::Map::new();
        if let (Some(a), Some(b)) = (a.as_object(), b.as_object()) {
            for (k, v) in a {
                if b.get(k) != Some(v) {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
        serde_json::Value::Object(out)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderKind {
    /// `strategy.entry`: reverses an opposite position; honours pyramiding.
    Entry,
    /// `strategy.order`: adds to or reduces the position as is.
    Order,
    /// `strategy.exit`: a bracket (stop and/or limit) on open entries.
    Exit,
    /// `strategy.close` / `strategy.close_all` (empty id): at market.
    Close,
}

/// An exit's side (long), quantity, average entry price, target and stop.
type ExitLevels = (bool, f64, f64, Option<f64>, Option<f64>);

/// What an order in a one-cancels-all group does to the others when it fills.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OcaType {
    #[default]
    None,
    Cancel,
    Reduce,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub id: String,
    pub kind: OrderKind,
    pub long: bool,
    /// Contracts; `None` uses the strategy's default size.
    pub qty: Option<f64>,
    pub limit: Option<f64>,
    pub stop: Option<f64>,
    /// Exits: which entry they close ("" = all).
    pub from_entry: String,
    /// Exits and closes: how much of the position, in percent.
    pub qty_percent: f64,
    /// Exits: profit target / stop loss in ticks from the entry price.
    pub profit_ticks: Option<f64>,
    pub loss_ticks: Option<f64>,
    pub comment: String,
    /// `strategy.close(..., immediately = true)`: fill at this close.
    pub immediately: bool,
    /// Exits: a trailing stop. It activates `trail_points` ticks into
    /// profit (or at `trail_price`) and then trails the best price by
    /// `trail_offset` ticks.
    #[serde(default)]
    pub trail_points: Option<f64>,
    #[serde(default)]
    pub trail_price: Option<f64>,
    #[serde(default)]
    pub trail_offset: Option<f64>,
    /// The best price since the trailing stop activated, and the position
    /// it's of (`Broker::run_of`): the next one starts afresh (state).
    #[serde(default)]
    pub trail_best: Option<f64>,
    #[serde(default)]
    pub trail_run: Option<usize>,
    /// Exits: comments for the target, the stop and the trailing stop.
    #[serde(default)]
    pub comment_profit: String,
    #[serde(default)]
    pub comment_loss: String,
    #[serde(default)]
    pub comment_trailing: String,
    #[serde(default)]
    pub oca_name: String,
    #[serde(default)]
    pub oca_type: OcaType,
    /// A stop-limit whose stop has been reached: a plain limit from here on.
    #[serde(default)]
    pub armed: bool,
}

impl Order {
    pub fn market(id: &str, kind: OrderKind, long: bool) -> Order {
        Order {
            id: id.to_string(),
            kind,
            long,
            qty: None,
            limit: None,
            stop: None,
            from_entry: String::new(),
            qty_percent: 100.0,
            profit_ticks: None,
            loss_ticks: None,
            comment: String::new(),
            immediately: false,
            trail_points: None,
            trail_price: None,
            trail_offset: None,
            trail_best: None,
            trail_run: None,
            comment_profit: String::new(),
            comment_loss: String::new(),
            comment_trailing: String::new(),
            oca_name: String::new(),
            oca_type: OcaType::None,
            armed: false,
        }
    }

    /// Placed again in `old`'s stead: its trailing stop goes on from there.
    pub fn follow(&mut self, old: &Order) {
        self.trail_best = old.trail_best;
        self.trail_run = old.trail_run;
    }

    fn has_trail(&self) -> bool {
        self.trail_offset.is_some() && (self.trail_points.is_some() || self.trail_price.is_some())
    }
}

/// An open entry (positions are a FIFO list of entries).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lot {
    pub id: String,
    pub long: bool,
    pub qty: f64,
    /// The size when it was entered (exits' `qty_percent` refers to it).
    #[serde(default)]
    pub orig_qty: f64,
    pub price: f64,
    pub bar: usize,
    pub time: i64,
    /// Entry commission still to be attributed to the closing trade(s).
    pub commission: f64,
    pub comment: String,
    /// Best and worst price seen while open (for run-up and drawdown).
    pub hi: f64,
    pub lo: f64,
    /// The fill the position started with, and the one the entries called
    /// `id` did, counted from when there was none.
    #[serde(default)]
    pub run: usize,
    #[serde(default)]
    pub id_run: usize,
}

/// A closed trade, as in the Strategy Report's List of trades.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trade {
    pub entry_id: String,
    pub exit_id: String,
    pub long: bool,
    pub qty: f64,
    pub entry_price: f64,
    pub entry_bar: usize,
    pub entry_time: i64,
    pub exit_price: f64,
    pub exit_bar: usize,
    pub exit_time: i64,
    /// Net of commission.
    pub pnl: f64,
    pub pnl_pct: f64,
    pub commission: f64,
    /// The entry's share of `commission`.
    #[serde(default)]
    pub entry_commission: f64,
    /// Largest unrealised profit / loss while open (money).
    pub runup: f64,
    pub drawdown: f64,
    pub entry_comment: String,
    pub exit_comment: String,
}

/// A fill, for the chart's trade markers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fill {
    pub bar: usize,
    pub time: i64,
    pub price: f64,
    /// Signed: + bought, − sold.
    pub qty: f64,
    pub id: String,
    pub comment: String,
    /// True for exits (closing fills).
    pub exit: bool,
    /// For an opening reversal leg, the index of its closing fill in the broker's fill log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reversal_close: Option<usize>,
}

/// `strategy.risk.*` rules, and what they've led to.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Risk {
    /// Money, or percent of peak equity (`true`).
    pub max_drawdown: Option<(f64, bool)>,
    pub max_intraday_loss: Option<(f64, bool)>,
    pub max_cons_loss_days: Option<u32>,
    pub max_intraday_filled_orders: Option<u32>,
    pub max_position_size: Option<f64>,
    /// No more trading at all, or until the next day.
    pub stopped: bool,
    pub stopped_today: bool,
    fills_at_open: usize,
    equity_at_open: Option<f64>,
    peak_today: f64,
    loss_days: u32,
}

impl Risk {
    fn watching(&self) -> bool {
        self.max_drawdown.is_some()
            || self.max_intraday_loss.is_some()
            || self.max_cons_loss_days.is_some()
            || self.max_intraday_filled_orders.is_some()
    }
}

/// The price that triggers a fill and the price credited by the broker.
#[derive(Clone, Copy)]
struct PriceHit {
    tick: f64,
    fill: f64,
}

#[derive(Clone, Debug, PartialEq)]
struct BarExecution {
    path: Vec<f64>,
    vertex: usize,
    last_vertex: usize,
    at_vertex: bool,
    price: f64,
    /// A resumed path starts at the last update's already processed close.
    previous_tick: bool,
    margin_due: bool,
    on_close: bool,
    /// Orders created or changed at this point cannot execute here.
    deferred: Vec<(String, OrderKind)>,
    /// The opening leg and the fill index of its already executed closing leg.
    reversal: Option<(Order, f64, usize)>,
    /// Orders carried into a bar fill at its open before the open tick, so
    /// orders their callbacks send can still fill on that tick (TradingView,
    /// the closing_tick oracle: a market close sent from the entry's fill
    /// filled at the same open).
    open_tick: OpenTick,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum OpenTick {
    /// Nothing has filled at the open yet.
    Waiting,
    /// Orders filled at the open; the next group gets the open tick.
    Due,
    Used,
}

#[derive(Clone, Copy)]
enum PathOrder {
    Market,
    Price {
        fill: f64,
    },
    ArmLimit,
    Exit {
        fill: f64,
        qty: f64,
        buy: bool,
        kind: usize,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Broker {
    pub props: Props,
    pub lots: Vec<Lot>,
    pub trades: Vec<Trade>,
    pub fills: Vec<Fill>,
    /// Orders waiting to fill.
    pub pending: Vec<Order>,
    pub net_profit: f64,
    pub commission_paid: f64,
    /// Equity at each bar's close, and its intrabar best and worst.
    pub equity: Vec<f64>,
    pub equity_hi: Vec<f64>,
    pub equity_lo: Vec<f64>,
    /// Signed position size at each bar's close.
    pub position: Vec<f64>,
    /// Largest close-to-close drawdown and run-up of equity so far
    /// (`strategy.max_drawdown` / `max_runup`).
    #[serde(default)]
    pub max_drawdown: f64,
    #[serde(default)]
    pub max_runup: f64,
    /// The same, as a percentage of the peak or trough.
    #[serde(default)]
    pub max_drawdown_pct: f64,
    #[serde(default)]
    pub max_runup_pct: f64,
    /// Margin calls so far, and the quantity each one liquidated.
    #[serde(default)]
    pub margin_calls: Vec<f64>,
    bar: usize,
    /// Orders sized from cash or equity use the closing price in ordinary
    /// execution and the current path price during fill callbacks.
    #[serde(default)]
    mark: f64,
    time: i64,
    last_close: f64,
    #[serde(default)]
    peak: Option<f64>,
    #[serde(default)]
    trough: Option<f64>,
    #[serde(default)]
    pub risk: Risk,
    /// The dates it trades in (ms, the end left out): bars that start
    /// outside them are read by the script but nothing is ordered or filled
    /// on them. `None`: every bar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<(i64, i64)>,
    #[serde(skip)]
    execution: Option<BarExecution>,
}

impl Broker {
    pub fn new(props: Props) -> Broker {
        Broker {
            props,
            ..Default::default()
        }
    }

    /// Whether the bar it's on is one of the dates it trades in.
    fn trading(&self) -> bool {
        self.span.is_none_or(|(from, to)| (from..to).contains(&self.time))
    }

    /// Which of `bars` it traded on: what a report counts.
    pub fn window(&self, bars: &[Bar]) -> std::ops::Range<usize> {
        let n = bars.len().min(self.equity.len());
        let Some((from, to)) = self.span else { return 0..n };
        let a = bars[..n].partition_point(|b| b.time < from);
        a..bars[..n].partition_point(|b| b.time < to).max(a)
    }

    /// The price at which the position would be margin-called.
    pub fn liquidation_price(&self) -> Option<f64> {
        let pos = self.position_size();
        let mut r = self.margin_ratio(pos > 0.0);
        if pos == 0.0 || r == 0.0 {
            return None;
        }
        // Where `margin_call` acts: below the maintenance margin, or
        // (Strict) as soon as it's below the full one.
        if self.props.margin_calls == MarginCalls::Maintenance {
            r *= crate::paper::MAINTENANCE;
        }
        // Equity at p equals the margin p needs.
        let cash = self.equity_net(0.0);
        let p = cash / (pos.abs() * r - pos);
        (p.is_finite() && p > 0.0).then_some(p)
    }

    /// The equity the open position ties up at `price`.
    pub fn capital_held(&self, price: f64) -> f64 {
        let pos = self.position_size();
        pos.abs() * price * self.margin_ratio(pos > 0.0)
    }

    /// A new trading day, before its first bar's `open_bar`.
    pub fn new_day(&mut self) {
        let now = self.equity_at(self.last_close);
        let now = if now.is_finite() {
            now
        } else {
            self.props.initial_capital
        };
        if let Some(was) = self.risk.equity_at_open {
            self.risk.loss_days = match now < was {
                true => self.risk.loss_days + 1,
                // A day without trading doesn't end a losing streak.
                false if now == was => self.risk.loss_days,
                false => 0,
            };
        }
        self.risk.equity_at_open = Some(now);
        self.risk.peak_today = now;
        self.risk.fills_at_open = self.fills.len();
        self.risk.stopped_today = false;
    }

    /// Closes everything and stops trading when a risk rule is broken at
    /// `price`.
    fn check_risk(&mut self, price: f64) {
        if !self.risk.watching() || self.risk.stopped || !price.is_finite() {
            return;
        }
        let eq = self.equity_at(price);
        let peak = self
            .peak
            .unwrap_or(self.props.initial_capital)
            .max(self.props.initial_capital);
        self.risk.peak_today = self.risk.peak_today.max(eq);
        let over = |rule: Option<(f64, bool)>, peak: f64| {
            rule.is_some_and(|(v, pct)| peak - eq >= if pct { peak * v / 100.0 } else { v } && peak > eq)
        };
        let r = &self.risk;
        let stop = over(r.max_drawdown, peak) || r.max_cons_loss_days.is_some_and(|n| n > 0 && r.loss_days >= n);
        let today = over(r.max_intraday_loss, r.peak_today)
            || r.max_intraday_filled_orders
                .is_some_and(|n| self.fills.len() - r.fills_at_open >= n as usize);
        if !(stop || today && !r.stopped_today) {
            return;
        }
        self.risk.stopped |= stop;
        self.risk.stopped_today = true;
        self.pending.clear();
        let q = self.open_qty("");
        if q > 0.0 {
            let p = self.slip(price, self.position_size() < 0.0);
            self.close("", q, p, "Risk management", "Risk management");
        }
    }

    /// Whether the closing leg of a reversal broke a risk rule: the other
    /// side doesn't open then, whether it fills in the bar or at its close.
    fn stopped_by(&mut self, price: f64) -> bool {
        self.check_risk(price);
        self.halted()
    }

    /// Whether a risk rule forbids new orders now.
    pub fn halted(&self) -> bool {
        self.risk.stopped || self.risk.stopped_today
    }

    /// Signed position size: + long, − short.
    pub fn position_size(&self) -> f64 {
        self.lots.iter().map(|l| if l.long { l.qty } else { -l.qty }).sum()
    }

    pub fn position_avg_price(&self) -> f64 {
        let q: f64 = self.lots.iter().map(|l| l.qty).sum();
        if q == 0.0 {
            return f64::NAN;
        }
        self.lots.iter().map(|l| l.qty * l.price).sum::<f64>() / q
    }

    pub fn open_profit(&self, price: f64) -> f64 {
        self.lots
            .iter()
            .map(|l| (price - l.price) * l.qty * if l.long { 1.0 } else { -1.0 })
            .sum()
    }

    pub fn equity_at(&self, price: f64) -> f64 {
        self.props.initial_capital + self.net_profit + self.open_profit(price)
    }

    /// Equity net of the open entries' commission, as TradingView counts
    /// it when it sizes orders and checks margin (checked on BTCUSDT 1D:
    /// a reversal at 100% of equity sizes to the 0.00001).
    fn equity_net(&self, price: f64) -> f64 {
        self.equity_at(price) - self.lots.iter().map(|l| l.commission).sum::<f64>()
    }

    pub fn wins(&self) -> usize {
        self.trades.iter().filter(|t| t.pnl > 0.0).count()
    }

    pub fn losses(&self) -> usize {
        self.trades.iter().filter(|t| t.pnl < 0.0).count()
    }

    /// Places or replaces (same id and kind) an order. An entry without a
    /// quantity gets the default size now, at this bar's close (TradingView
    /// sizes it when placed, not at the fill: 100% of equity at the close
    /// can be more than the account has at the next open).
    pub fn submit(&mut self, mut o: Order) {
        if self.halted() || !self.trading() {
            return;
        }
        if o.qty.is_none() && matches!(o.kind, OrderKind::Entry | OrderKind::Order) && self.mark > 0.0 {
            o.qty = Some(self.default_qty(self.mark));
        }
        if let Some(old) = self.pending.iter().find(|p| p.id == o.id && p.kind == o.kind) {
            // The same stop-limit placed again is still armed.
            o.armed |= old.armed && old.stop == o.stop && old.limit == o.limit && old.long == o.long;
        }
        if let Some(execution) = &mut self.execution {
            // A restated order keeps its queue position and eligibility.
            if self.pending.contains(&o) {
                return;
            }
            execution.deferred.push((o.id.clone(), o.kind));
        }
        self.pending.retain(|p| !(p.id == o.id && p.kind == o.kind));
        self.pending.push(o);
    }

    pub fn cancel(&mut self, id: &str) {
        self.pending.retain(|p| p.id != id || p.kind == OrderKind::Close);
    }

    pub fn cancel_all(&mut self) {
        self.pending.retain(|p| p.kind == OrderKind::Close);
    }

    pub(crate) fn commission(&self, qty: f64, price: f64) -> f64 {
        let v = self.props.commission_value;
        match self.props.commission {
            Commission::Percent => qty * price * v / 100.0,
            Commission::CashPerContract => qty * v,
            Commission::CashPerOrder => v,
        }
    }

    /// The strategy's default order size if it filled at `price`
    /// (`strategy.default_entry_qty`), rounded down to the minimum quantity
    /// when worked out from cash or equity.
    pub fn default_qty(&self, price: f64) -> f64 {
        let v = self.props.qty_value;
        let q = match self.props.qty_type {
            QtyType::Fixed => v,
            QtyType::Cash => {
                if price > 0.0 {
                    v / price
                } else {
                    0.0
                }
            }
            QtyType::PercentOfEquity => {
                if price > 0.0 {
                    // The position and its entry commission together make
                    // up the share of equity (checked against TradingView
                    // for percent commission).
                    let cash = self.equity_net(price) * v / 100.0;
                    let c = self.props.commission_value;
                    match self.props.commission {
                        Commission::Percent => cash / (price * (1.0 + c / 100.0)),
                        Commission::CashPerContract => cash / (price + c),
                        Commission::CashPerOrder => (cash - c).max(0.0) / price,
                    }
                } else {
                    0.0
                }
            }
        };
        if self.props.qty_type == QtyType::Fixed {
            q
        } else {
            self.round_qty(q)
        }
    }

    /// `q` rounded down to the minimum quantity (a hair of float error
    /// doesn't cost a whole contract).
    fn round_qty(&self, q: f64) -> f64 {
        let m = self.props.min_qty;
        if m > 0.0 { (q / m + 1e-9).floor() * m } else { q }
    }

    fn margin_ratio(&self, long: bool) -> f64 {
        let m = if long {
            self.props.margin_long
        } else {
            self.props.margin_short
        };
        m.max(0.0) / 100.0
    }

    /// The margin the open position ties up at `price`.
    fn margin_used(&self, price: f64) -> f64 {
        self.lots
            .iter()
            .map(|l| l.qty * price * self.margin_ratio(l.long))
            .sum()
    }

    /// Equity minus the margin the open position ties up, at `price`.
    fn available_funds(&self, price: f64) -> f64 {
        self.equity_net(price) - self.margin_used(price)
    }

    /// An order's commission per contract and per order at `price`.
    fn commission_parts(&self, price: f64) -> (f64, f64) {
        let v = self.props.commission_value;
        match self.props.commission {
            Commission::Percent => (price * v / 100.0, 0.0),
            Commission::CashPerContract => (v, 0.0),
            Commission::CashPerOrder => (0.0, v),
        }
    }

    /// The most the account can pay the margin and commission for at
    /// `price`, rounded down to the minimum quantity (unlimited with no
    /// margin set: Pine v5's default).
    fn affordable_qty(&self, long: bool, price: f64) -> f64 {
        let r = self.margin_ratio(long);
        if r == 0.0 {
            return f64::INFINITY;
        }
        let (unit, fixed) = self.commission_parts(price);
        let have = self.available_funds(price) - fixed;
        let q = (have / (price * r + unit)).max(0.0);
        let m = self.props.min_qty;
        if m > 0.0 { (q / m + 1e-9).floor() * m } else { q }
    }

    /// Whether the account can pay the margin and commission for `qty`
    /// more at `price`.
    fn affordable(&self, long: bool, qty: f64, price: f64) -> bool {
        let r = self.margin_ratio(long);
        if r == 0.0 {
            return true;
        }
        let (unit, fixed) = match self.props.margin_calls {
            MarginCalls::Maintenance => self.commission_parts(price),
            MarginCalls::Strict => (0.0, 0.0),
        };
        let need = qty * (price * r + unit) + fixed;
        let have = self.available_funds(price);
        need <= have + 1e-9 * have.abs().max(1.0)
    }

    /// Strict: a reversal to `o` at `price` that the account can't cover
    /// the margin of, counted before the old side is closed. TradingView
    /// leaves the position as it is (BTCUSDT 1D, no commission, 27 Apr
    /// 2018: sized at a close of 9,266, filled at 9,267.03, the short kept).
    /// One that opens nothing (`allow_entry_in`) needs no margin.
    fn strict_reversal_short(&self, o: &Order, price: f64) -> bool {
        let pos = self.position_size();
        if self.props.margin_calls != MarginCalls::Strict
            || o.kind != OrderKind::Entry
            || !((pos > 0.0 && !o.long) || (pos < 0.0 && o.long))
            || !self.may_open(o.long)
        {
            return false;
        }
        let r = self.margin_ratio(o.long);
        let qty = self.entry_qty(o, price, 0.0);
        let have = self.equity_net(price);
        r > 0.0 && qty * price * r > have + 1e-9 * have.abs().max(1.0)
    }

    /// Whether `strategy.risk.allow_entry_in` lets entries open this way.
    fn may_open(&self, long: bool) -> bool {
        self.props.allow_entry_in.is_none_or(|only| only == long)
    }

    /// What entry `o` opens at `price` beside a position of `held`: at most
    /// up to `strategy.risk.max_position_size`.
    fn entry_qty(&self, o: &Order, price: f64, held: f64) -> f64 {
        let qty = o.qty.unwrap_or_else(|| self.default_qty(price));
        self.risk.max_position_size.map_or(qty, |max| qty.min(max - held))
    }

    /// Equity at `price` above the maintenance margin (`MAINTENANCE` of the
    /// margin in use, as the paper broker has it); below zero calls.
    fn over_maintenance(&self, price: f64) -> f64 {
        self.equity_net(price) - self.margin_used(price) * crate::paper::MAINTENANCE
    }

    /// A margin call: once equity falls below the maintenance margin, enough
    /// of the position is sold to bring it back to the full margin. It sells
    /// where equity crossed that line on the way from `from` to `to` (both
    /// move with the price, so the line is found exactly), or at `to` when
    /// it was already below at `from` (a gap).
    ///
    /// TradingView calls as soon as equity is below the full margin and
    /// sells four times the shortfall; at 100% margin that turned every
    /// commission into a call. Brokers ask for less to hold a position than
    /// to open it.
    fn margin_call(&mut self, from: f64, to: f64) {
        let pos = self.position_size();
        if pos == 0.0 || !to.is_finite() || to <= 0.0 || self.margin_ratio(pos > 0.0) == 0.0 {
            return;
        }
        if self.props.margin_calls == MarginCalls::Strict {
            self.strict_margin_call(to);
            return;
        }
        let end = self.over_maintenance(to);
        if end >= 0.0 {
            return;
        }
        let start = if from.is_finite() && from > 0.0 && from != to {
            self.over_maintenance(from)
        } else {
            end
        };
        let price = if start > 0.0 {
            from + (to - from) * start / (start - end)
        } else {
            to
        };
        let short = self.margin_used(price) - self.equity_net(price);
        let r = self.margin_ratio(pos > 0.0);
        let (unit, fixed) = self.commission_parts(price);
        let per = price * r - unit;
        let mut size = if per > 0.0 {
            (short + fixed) / per
        } else {
            f64::INFINITY
        };
        let m = self.props.min_qty;
        if m > 0.0 && size.is_finite() {
            size = (size / m - 1e-9).ceil() * m;
        }
        let size = size.min(pos.abs());
        if size <= 0.0 {
            return;
        }
        let closed = self.close("", size, price, "Margin call", "Margin call");
        if closed > 0.0 {
            self.margin_calls.push(closed);
        }
    }

    /// TradingView's margin call: when available funds go negative at
    /// `price`, it liquidates four times the quantity that covers the
    /// shortfall (so the next bars don't call again), at that price.
    fn strict_margin_call(&mut self, price: f64) {
        let pos = self.position_size();
        let r = self.margin_ratio(pos > 0.0);
        let avail = self.available_funds(price);
        if avail >= 0.0 {
            return;
        }
        let m = self.props.min_qty;
        let cover = (avail / r / price).abs();
        let cover = if m > 0.0 { (cover / m).trunc() * m } else { cover };
        let size = (cover * 4.0).min(pos.abs());
        if size <= 0.0 {
            return;
        }
        let closed = self.close("", size, price, "Margin call", "Margin call");
        if closed > 0.0 {
            self.margin_calls.push(closed);
        }
    }

    /// Slippage is for market and stop orders; a limit fills at its price
    /// or better.
    fn fill_price(&self, o: &Order, price: f64) -> f64 {
        if o.kind == OrderKind::Close {
            let long = self.position_size() > 0.0;
            self.slip(price, !long)
        } else if o.limit.is_some() {
            price
        } else {
            self.slip(price, o.long)
        }
    }

    /// Where a limit triggers and what it fills for on the way from `a` to `b`.
    fn limit_hit(&self, limit: f64, buy: bool, a: f64, b: f64) -> Option<PriceHit> {
        let tick = Self::trigger(Some(self.limit_level(limit, buy)), None, buy, a, b)?;
        Some(PriceHit {
            tick,
            fill: if buy { limit.min(a) } else { limit.max(a) },
        })
    }

    fn limit_level(&self, limit: f64, buy: bool) -> f64 {
        let past = self.props.limit_ticks as f64 * self.props.mintick;
        // A hair's width of rounding isn't a missed fill.
        let past = (past - self.props.mintick * 1e-6).max(0.0);
        if buy { limit - past } else { limit + past }
    }

    fn path_limit_hit(&self, limit: f64, buy: bool, cursor: &BarExecution, end: f64) -> Option<PriceHit> {
        let mut hit = self.limit_hit(limit, buy, cursor.price, end)?;
        // The verification level is a trigger within the bar, including
        // for other orders evaluated after reaching that same tick.
        if !(cursor.vertex == 0 && cursor.at_vertex && !cursor.on_close) && cursor.price == self.limit_level(limit, buy)
        {
            hit.fill = limit;
        }
        Some(hit)
    }

    pub(crate) fn slip(&self, price: f64, buy: bool) -> f64 {
        let s = self.props.slippage as f64 * self.props.mintick;
        if buy { price + s } else { price - s }
    }

    /// Opens or adds to a position; returns the quantity filled.
    fn open(&mut self, o: &Order, qty: f64, price: f64, reversal_close: Option<usize>) -> f64 {
        if qty <= 0.0 || !qty.is_finite() {
            return 0.0;
        }
        // An entry the account can't pay the margin for isn't opened; the
        // new side of a reversal opens at what it can pay for (the old
        // side's exit commission can leave a full-size reversal a hair
        // short).
        let qty = if self.affordable(o.long, qty, price) {
            qty
        } else if reversal_close.is_none() {
            return 0.0;
        } else if self.props.margin_calls == MarginCalls::Strict {
            // TradingView opens it at full size; a margin call then trims it.
            qty
        } else {
            self.affordable_qty(o.long, price).min(qty)
        };
        if qty <= 0.0 {
            return 0.0;
        }
        let commission = self.commission(qty, price);
        self.commission_paid += commission;
        let fill = self.fills.len();
        let (run, id_run) = (self.run_of(""), self.run_of(&o.id));
        self.lots.push(Lot {
            run: run.unwrap_or(fill),
            id_run: id_run.unwrap_or(fill),
            id: o.id.clone(),
            long: o.long,
            qty,
            orig_qty: qty,
            price,
            bar: self.bar,
            time: self.time,
            commission,
            comment: o.comment.clone(),
            hi: price,
            lo: price,
        });
        self.fills.push(Fill {
            bar: self.bar,
            time: self.time,
            price,
            qty: if o.long { qty } else { -qty },
            id: o.id.clone(),
            comment: o.comment.clone(),
            exit: false,
            reversal_close,
        });
        qty
    }

    /// Closes up to `qty` at `price`, oldest entries first (with
    /// `close_any`, only the entries called `from`);
    /// returns the quantity closed.
    fn close(&mut self, from: &str, qty: f64, price: f64, exit_id: &str, comment: &str) -> f64 {
        let mut left = qty;
        let mut i = 0;
        let mut sold = 0.0;
        let mut long = true;
        while i < self.lots.len() && left > 1e-12 {
            if self.props.close_any && !from.is_empty() && self.lots[i].id != from {
                i += 1;
                continue;
            }
            let lot = self.lots[i].clone();
            let q = lot.qty.min(left);
            let share = q / lot.qty;
            let entry_comm = lot.commission * share;
            let exit_comm = self.commission(q, price);
            self.commission_paid += exit_comm;
            let dir = if lot.long { 1.0 } else { -1.0 };
            let gross = (price - lot.price) * q * dir;
            let pnl = gross - entry_comm - exit_comm;
            // The exit price counts too (an exit at the open of a gap bar).
            let (hi, lo) = (lot.hi.max(price), lot.lo.min(price));
            let (best, worst) = if lot.long { (hi, lo) } else { (lo, hi) };
            self.trades.push(Trade {
                entry_id: lot.id.clone(),
                exit_id: exit_id.to_string(),
                long: lot.long,
                qty: q,
                entry_price: lot.price,
                entry_bar: lot.bar,
                entry_time: lot.time,
                exit_price: price,
                exit_bar: self.bar,
                exit_time: self.time,
                pnl,
                pnl_pct: if lot.price != 0.0 {
                    (price / lot.price - 1.0) * 100.0 * dir
                } else {
                    0.0
                },
                commission: entry_comm + exit_comm,
                entry_commission: entry_comm,
                runup: ((best - lot.price) * q * dir).max(0.0),
                drawdown: ((worst - lot.price) * q * dir).min(0.0),
                entry_comment: lot.comment.clone(),
                exit_comment: comment.to_string(),
            });
            self.net_profit += pnl;
            sold += q;
            long = lot.long;
            left -= q;
            if q >= lot.qty - 1e-12 {
                self.lots.remove(i);
            } else {
                self.lots[i].qty -= q;
                self.lots[i].commission -= entry_comm;
                i += 1;
            }
        }
        if sold > 0.0 {
            self.fills.push(Fill {
                bar: self.bar,
                time: self.time,
                price,
                qty: if long { -sold } else { sold },
                id: exit_id.to_string(),
                comment: comment.to_string(),
                exit: true,
                reversal_close: None,
            });
        }
        sold
    }

    /// Which position the entries called `from` ("" = all) are: the same as
    /// long as one of them has been open throughout.
    fn run_of(&self, from: &str) -> Option<usize> {
        if from.is_empty() {
            return self.lots.first().map(|l| l.run);
        }
        self.lots.iter().find(|l| l.id == from).map(|l| l.id_run)
    }

    fn open_qty(&self, from: &str) -> f64 {
        self.lots
            .iter()
            .filter(|l| from.is_empty() || l.id == from)
            .map(|l| l.qty)
            .sum()
    }

    /// Executes an entry/order/close that has triggered at `price`;
    /// returns the quantity filled.
    fn execute(&mut self, o: &Order, price: f64) -> f64 {
        self.execute_at_price(o, self.fill_price(o, price), None)
    }

    fn execute_at_price(&mut self, o: &Order, p: f64, reversal_close: Option<usize>) -> f64 {
        match o.kind {
            OrderKind::Close => {
                let open = self.open_qty(&o.id);
                let q = match o.qty {
                    Some(q) => q.min(open),
                    None => open * o.qty_percent / 100.0,
                };
                self.close(
                    &o.id,
                    q,
                    p,
                    &format!("Close entry(s) order {}", if o.id.is_empty() { "all" } else { &o.id }),
                    &o.comment,
                )
            }
            OrderKind::Entry => {
                let pos = self.position_size();
                let opposite = (pos > 0.0 && !o.long) || (pos < 0.0 && o.long);
                // strategy.risk.allow_entry_in: an entry the other way only
                // closes the position.
                if !self.may_open(o.long) {
                    if opposite {
                        let q = self.open_qty("");
                        return self.close("", q, p, &o.id, &o.comment);
                    }
                    return 0.0;
                }
                if self.strict_reversal_short(o, p) {
                    return 0.0;
                }
                let close_index = self.fills.len();
                let mut filled = 0.0;
                if opposite {
                    // Reverse: close everything first.
                    let q = self.open_qty("");
                    filled += self.close("", q, p, &o.id, &o.comment);
                    if self.stopped_by(p) {
                        return filled;
                    }
                } else if pos != 0.0 {
                    // `pyramiding` is the most entries in one direction
                    // (0 and 1 both mean one).
                    if self.lots.len() as u32 >= self.props.pyramiding.max(1) {
                        return 0.0;
                    }
                }
                let qty = self.entry_qty(o, p, self.position_size().abs());
                let reversal_close = (filled > 0.0).then_some(close_index).or(reversal_close);
                filled + self.open(o, qty, p, reversal_close)
            }
            OrderKind::Order => {
                let pos = self.position_size();
                let mut qty = o.qty.unwrap_or_else(|| self.default_qty(p));
                let close_index = self.fills.len();
                let mut filled = 0.0;
                // Against the position, an order reduces it first.
                if (pos > 0.0 && !o.long) || (pos < 0.0 && o.long) {
                    let q = qty.min(pos.abs());
                    filled += self.close("", q, p, &o.id, &o.comment);
                    qty -= q;
                }
                if qty > 1e-12 && !(filled > 0.0 && self.stopped_by(p)) {
                    let reversal_close = (filled > 0.0).then_some(close_index).or(reversal_close);
                    filled += self.open(o, qty, p, reversal_close);
                }
                filled
            }
            OrderKind::Exit => 0.0,
        }
    }

    /// One-cancels-all: what a fill of `o` does to the other orders.
    /// Fills market orders at `price`, in the order they were placed. Each
    /// fill's OCA group cancels or reduces the orders after it in the batch
    /// as well as `others`: two orders of one group never both fill at one
    /// open or close.
    fn fill_batch(&mut self, mut batch: Vec<Order>, price: f64, others: &mut Vec<Order>) {
        let mut i = 0;
        while i < batch.len() {
            if self.halted() {
                break;
            }
            let o = batch[i].clone();
            let filled = self.execute(&o, price);
            Self::oca(&o, filled, others);
            let mut after = batch.split_off(i + 1);
            Self::oca(&o, filled, &mut after);
            batch.extend(after);
            i += 1;
        }
    }

    fn oca(o: &Order, filled: f64, others: &mut Vec<Order>) {
        if o.oca_name.is_empty() || filled <= 0.0 {
            return;
        }
        match o.oca_type {
            OcaType::None => {}
            OcaType::Cancel => others.retain(|x| x.oca_name != o.oca_name),
            OcaType::Reduce => {
                for x in others.iter_mut().filter(|x| x.oca_name == o.oca_name) {
                    if let Some(q) = x.qty.as_mut() {
                        *q -= filled;
                    }
                }
                others.retain(|x| x.oca_name != o.oca_name || x.qty.is_none_or(|q| q > 1e-12));
            }
        }
    }

    fn exit_hit(
        &self,
        o: &Order,
        levels: ExitLevels,
        a: f64,
        b: f64,
        cursor: Option<&BarExecution>,
    ) -> Option<(PriceHit, f64, bool, usize)> {
        let (long, qty, _, limit, stop) = levels;
        let buy = !long;
        let best = o.trail_best.filter(|_| o.trail_run == self.run_of(&o.from_entry));
        let trail_stop = best.map(|best| {
            let off = o.trail_offset.unwrap_or(0.0) * self.props.mintick;
            if long { best - off } else { best + off }
        });
        let stop_hit = |s| Self::trigger(None, Some(s), buy, a, b).map(|p| PriceHit { tick: p, fill: p });
        let hit_l = limit.and_then(|l| match cursor {
            Some(cursor) => self.path_limit_hit(l, buy, cursor, b),
            None => self.limit_hit(l, buy, a, b),
        });
        let hit_s = stop.and_then(stop_hit);
        let hit_t = trail_stop.and_then(stop_hit);
        [(hit_l, 0), (hit_s, 1), (hit_t, 2)]
            .into_iter()
            .filter_map(|(h, k)| h.map(|p| (p, k)))
            .min_by(|x, y| {
                let distance = |hit: PriceHit| ((if cursor.is_some() { hit.tick } else { hit.fill }) - a).abs();
                distance(x.0).total_cmp(&distance(y.0))
            })
            .map(|(p, k)| (p, qty, buy, k))
    }

    fn fill_exit(&mut self, o: &Order, p: f64, qty: f64, buy: bool, kind: usize) -> f64 {
        let price = if kind == 0 { p } else { self.slip(p, buy) };
        let comment = match kind {
            0 if !o.comment_profit.is_empty() => &o.comment_profit,
            1 if !o.comment_loss.is_empty() => &o.comment_loss,
            2 if !o.comment_trailing.is_empty() => &o.comment_trailing,
            _ => &o.comment,
        };
        self.close(&o.from_entry, qty, price, &o.id, comment)
    }

    fn update_trail(t: f64, levels: Option<ExitLevels>, run: Option<usize>, o: &mut Order, a: f64, b: f64) {
        // A trailing stop follows one position (`run`): the next one starts
        // afresh, as on TradingView, also when it opens the moment the last
        // one closed.
        if run != o.trail_run {
            (o.trail_best, o.trail_run) = (None, run);
        }
        if let Some((long, _, avg, _, _)) = levels
            && o.has_trail()
        {
            let dir = if long { 1.0 } else { -1.0 };
            let act = o
                .trail_price
                .unwrap_or_else(|| avg + dir * o.trail_points.unwrap_or(0.0) * t);
            let best_here = if long { a.max(b) } else { a.min(b) };
            o.trail_best = match o.trail_best {
                Some(best) => Some(if long { best.max(best_here) } else { best.min(best_here) }),
                None if (long && best_here >= act) || (!long && best_here <= act) => Some(best_here),
                None => None,
            };
        }
    }

    /// Stop/limit trigger for an order going `long` (buying) over a path
    /// segment from `a` to `b`: the fill price, if it triggers.
    fn trigger(limit: Option<f64>, stop: Option<f64>, buy: bool, a: f64, b: f64) -> Option<f64> {
        let (lo, hi) = (a.min(b), a.max(b));
        // A price already through the level at the segment start fills at
        // the start (a gap).
        let at = |level: f64, better_when_below: bool| -> Option<f64> {
            if better_when_below {
                // Fills when price falls to the level.
                if a <= level {
                    Some(a)
                } else if lo <= level {
                    Some(level)
                } else {
                    None
                }
            } else if a >= level {
                Some(a)
            } else if hi >= level {
                Some(level)
            } else {
                None
            }
        };
        match (limit, stop) {
            (Some(l), None) => at(l, buy),
            (None, Some(s)) => at(s, !buy),
            (Some(_), Some(s)) => at(s, !buy),
            (None, None) => Some(a),
        }
    }

    /// An exit order's side, quantity, the covered lots' average price, and
    /// its target and stop prices.
    fn exit_levels(&self, o: &Order) -> Option<ExitLevels> {
        let lots: Vec<&Lot> = self
            .lots
            .iter()
            .filter(|l| o.from_entry.is_empty() || l.id == o.from_entry)
            .collect();
        let first = lots.first()?;
        let long = first.long;
        // qty_percent is of the size entered (two 50% exits close it all);
        // an explicit qty wins.
        let open: f64 = lots.iter().map(|l| l.qty).sum();
        let entered: f64 = lots
            .iter()
            .map(|l| if l.orig_qty > 0.0 { l.orig_qty } else { l.qty })
            .sum();
        let qty = match o.qty {
            Some(q) => q.min(open),
            None => (entered * o.qty_percent / 100.0).min(open),
        };
        let avg = lots.iter().map(|l| l.qty * l.price).sum::<f64>() / lots.iter().map(|l| l.qty).sum::<f64>();
        let t = self.props.mintick;
        let dir = if long { 1.0 } else { -1.0 };
        let profit = o.profit_ticks.map(|p| avg + dir * p * t);
        let loss = o.loss_ticks.map(|p| avg - dir * p * t);
        // Both an absolute and a relative level: v6 uses the one price
        // reaches first (the nearer one); v5 the absolute one.
        let first = |abs: Option<f64>, rel: Option<f64>, lower: bool| match (abs, rel) {
            (Some(a), Some(r)) if self.props.nearest_exit => Some(if lower { a.min(r) } else { a.max(r) }),
            (Some(a), _) => Some(a),
            (None, r) => r,
        };
        let limit = first(o.limit, profit, long);
        let stop = first(o.stop, loss, !long);
        Some((long, qty, avg, limit, stop))
    }

    /// Fills what was ordered on the previous bar against this bar.
    pub fn open_bar(&mut self, index: usize, bar: &Bar) {
        self.open_bar_on(index, bar, &Self::path(bar));
    }

    /// [`Broker::open_bar`] along `path`, the prices the bar went through
    /// from its open (the bar magnifier's: each lower-timeframe bar's own
    /// open → high/low → close, one after another). The same walk as with
    /// `calc_on_order_fills`, without running the script between fills:
    /// orders fill in the order price reaches them, and one that follows
    /// another (an entry's exit) only sees the prices after it.
    pub fn open_bar_on(&mut self, index: usize, bar: &Bar, path: &[f64]) {
        self.bar = index;
        self.time = bar.time;
        if !self.trading() {
            // What was still waiting on the last day never fills.
            self.pending.clear();
        } else if !(self.pending.is_empty() && self.lots.is_empty() && !self.risk.watching()) {
            self.begin_fill_bar_on(index, bar, path.to_vec());
            while self.next_bar_fill_group() {}
            self.execution = None;
        }
        // What the script orders now is sized at the close.
        self.mark = bar.close;
    }

    /// The prices a run of lower-timeframe bars went through, each one
    /// open → high/low → close as [`Broker::open_bar`] assumes for a bar.
    pub fn intrabar_path(bars: &[Bar]) -> Vec<f64> {
        bars.iter().flat_map(Self::path).collect()
    }

    fn path(bar: &Bar) -> [f64; 4] {
        if (bar.high - bar.open).abs() <= (bar.open - bar.low).abs() {
            [bar.open, bar.high, bar.low, bar.close]
        } else {
            [bar.open, bar.low, bar.high, bar.close]
        }
    }

    /// Starts the resumable execution used by strategies that recalculate on fills.
    pub fn begin_fill_bar(&mut self, index: usize, bar: &Bar) {
        self.begin_fill_bar_on(index, bar, Self::path(bar).to_vec());
    }

    /// [`Broker::begin_fill_bar`] along `path` (see [`Broker::open_bar_on`]).
    pub fn begin_fill_bar_on(&mut self, index: usize, bar: &Bar, path: Vec<f64>) {
        self.bar = index;
        self.time = bar.time;
        self.mark = bar.open;
        if self.trading() {
            for lot in &mut self.lots {
                lot.hi = lot.hi.max(bar.open);
                lot.lo = lot.lo.min(bar.open);
            }
        } else {
            self.pending.clear();
        }
        let last_vertex = path.len().saturating_sub(1);
        self.execution = Some(BarExecution {
            path,
            vertex: 0,
            last_vertex,
            at_vertex: true,
            price: bar.open,
            previous_tick: false,
            margin_due: true,
            on_close: false,
            deferred: Vec::new(),
            reversal: None,
            open_tick: OpenTick::Waiting,
        });
    }

    pub fn fill_bar_started(&self) -> bool {
        self.execution.is_some()
    }

    /// Carry the effects of an earlier update on the same bar into the broker
    /// from the preceding confirmed bar. Close samples and their statistics
    /// stay at the confirmed prefix until this step records its own close.
    pub fn resume_fill_bar(&mut self, last: &Self, previous: &Bar, bar: &Bar) {
        debug_assert_eq!(previous.time, bar.time);
        self.props.clone_from(&last.props);
        self.risk.clone_from(&last.risk);
        self.pending.clone_from(&last.pending);
        self.lots.clone_from(&last.lots);
        self.fills.extend_from_slice(&last.fills[self.fills.len()..]);
        self.trades.extend_from_slice(&last.trades[self.trades.len()..]);
        self.margin_calls
            .extend_from_slice(&last.margin_calls[self.margin_calls.len()..]);
        self.net_profit = last.net_profit;
        self.commission_paid = last.commission_paid;
        self.bar = last.bar;
        self.time = last.time;
        self.mark = previous.close;

        // A snapshot exposes only newly extended extremes and its new close.
        let mut path = [previous.close; 4];
        let mut last_vertex = 0;
        if previous != bar {
            let [_, first, second, close] = Self::path(&Bar {
                open: previous.close,
                high: if bar.high > previous.high {
                    bar.high
                } else {
                    previous.close
                },
                low: if bar.low < previous.low {
                    bar.low
                } else {
                    previous.close
                },
                ..*bar
            });
            for price in [first, second] {
                if price != previous.close {
                    last_vertex += 1;
                    path[last_vertex] = price;
                }
            }
            if last_vertex == 0 || path[last_vertex] != close {
                last_vertex += 1;
                path[last_vertex] = close;
            }
        }
        self.execution = Some(BarExecution {
            path: path.to_vec(),
            vertex: 0,
            last_vertex,
            at_vertex: last_vertex == 0,
            price: previous.close,
            previous_tick: true,
            margin_due: false,
            on_close: false,
            deferred: Vec::new(),
            reversal: None,
            open_tick: OpenTick::Used,
        });
    }

    /// Advances to the next tick that fills orders. Orders at that tick
    /// fill before the next recalculation.
    pub fn next_bar_fill_group(&mut self) -> bool {
        if !self.trading() {
            return false;
        }
        let mut cursor = self
            .execution
            .take()
            .expect("begin_fill_bar must precede next_bar_fill_group");
        let mut filled = self.advance_to_fill_group(&mut cursor);
        if filled || cursor.on_close {
            let before = self.fills.len();
            self.check_risk(cursor.price);
            filled |= self.fills.len() != before;
        }
        self.execution = Some(cursor);
        filled
    }

    /// Allows the optional same-close order pass after the closing calculation.
    pub fn begin_close_fills(&mut self) {
        let cursor = self
            .execution
            .as_mut()
            .expect("begin_fill_bar must precede begin_close_fills");
        cursor.on_close = true;
        if cursor.previous_tick {
            // With no new tick, allow this calculation's submissions at
            // the close. Orders already waiting keep waiting for a new tick.
            let submitted = std::mem::take(&mut cursor.deferred);
            cursor.deferred.extend(self.pending.iter().filter_map(|o| {
                let was_submitted = submitted.iter().any(|(id, kind)| *kind == o.kind && *id == o.id);
                (!was_submitted).then(|| (o.id.clone(), o.kind))
            }));
            cursor.previous_tick = false;
        } else {
            cursor.deferred.clear();
        }
    }

    pub fn finish_fill_bar(&mut self, bar: &Bar) {
        self.execution = None;
        self.record_close(bar);
    }

    fn path_order(&self, o: &Order, cursor: &BarExecution, end: f64) -> Option<(f64, PathOrder)> {
        let a = cursor.price;
        let market = o.kind == OrderKind::Close || (o.kind != OrderKind::Exit && o.limit.is_none() && o.stop.is_none());
        if cursor.on_close && !(self.props.process_orders_on_close || (market && o.immediately)) {
            return None;
        }
        if market {
            return (cursor.at_vertex || o.immediately).then_some((a, PathOrder::Market));
        }
        if o.kind == OrderKind::Exit {
            let (hit, qty, buy, kind) = self.exit_hit(o, self.exit_levels(o)?, a, end, Some(cursor))?;
            return (qty > 1e-12).then_some((
                hit.tick,
                PathOrder::Exit {
                    fill: hit.fill,
                    qty,
                    buy,
                    kind,
                },
            ));
        }
        match (o.limit, o.stop) {
            (Some(_), Some(stop)) if !o.armed => {
                Self::trigger(None, Some(stop), o.long, a, end).map(|tick| (tick, PathOrder::ArmLimit))
            }
            (Some(limit), _) => self
                .path_limit_hit(limit, o.long, cursor, end)
                .map(|hit| (hit.tick, PathOrder::Price { fill: hit.fill })),
            (None, stop) => {
                Self::trigger(None, stop, o.long, a, end).map(|tick| (tick, PathOrder::Price { fill: tick }))
            }
        }
    }

    fn advance_to_fill_group(&mut self, cursor: &mut BarExecution) -> bool {
        if cursor.open_tick == OpenTick::Due {
            cursor.open_tick = OpenTick::Used;
            cursor.deferred.clear();
        }
        let filled = self.advance_within_bar(cursor);
        if filled && cursor.open_tick == OpenTick::Waiting {
            cursor.open_tick = if cursor.vertex == 0 && cursor.at_vertex && !cursor.previous_tick {
                OpenTick::Due
            } else {
                OpenTick::Used
            };
        }
        filled
    }

    fn advance_within_bar(&mut self, cursor: &mut BarExecution) -> bool {
        let mut filled_here = false;
        loop {
            if let Some((order, price, close_index)) = cursor.reversal.take()
                && !self.halted()
            {
                let filled = self.execute_at_price(&order, price, Some(close_index));
                Self::oca(&order, filled, &mut self.pending);
                if filled > 0.0 {
                    return true;
                }
            }
            let end = if cursor.at_vertex {
                cursor.price
            } else {
                cursor.path[cursor.vertex + 1]
            };
            let next = self
                .pending
                .iter()
                .enumerate()
                .filter_map(|(i, o)| {
                    let (price, action) = self.path_order(o, cursor, end)?;
                    if !price.is_finite()
                        || (price == cursor.price
                            && (cursor.previous_tick
                                || (!o.immediately
                                    && cursor.deferred.iter().any(|(id, kind)| *kind == o.kind && *id == o.id))))
                    {
                        return None;
                    }
                    Some((i, price, action))
                })
                .min_by(|a, b| {
                    let priority = |action| !matches!(action, PathOrder::Market);
                    (a.1 - cursor.price)
                        .abs()
                        .total_cmp(&(b.1 - cursor.price).abs())
                        .then_with(|| priority(a.2).cmp(&priority(b.2)))
                });
            if let Some((i, price, action)) = next
                && (cursor.at_vertex || price != end)
            {
                if filled_here && price != cursor.price {
                    return true;
                }
                self.move_fill_price(cursor, price);
                if matches!(action, PathOrder::ArmLimit) {
                    self.pending[i].armed = true;
                    continue;
                }
                let order = self.pending.remove(i);
                let filled = match action {
                    PathOrder::Exit { fill, qty, buy, kind } => self.fill_exit(&order, fill, qty, buy, kind),
                    PathOrder::Price { fill } => self.execute_at_fill(&order, fill, cursor),
                    PathOrder::Market => self.execute_at_fill(&order, price, cursor),
                    PathOrder::ArmLimit => unreachable!(),
                };
                Self::oca(&order, filled, &mut self.pending);
                if filled > 0.0 {
                    // A reversal's opening leg fills in the same group: the
                    // script never sees the flat position between the legs
                    // (TradingView, shared_tick oracle). Risk rules still
                    // apply after the closing leg.
                    if let Some((order, price, close_index)) = cursor.reversal.take() {
                        self.check_risk(cursor.price);
                        if !self.halted() {
                            let opened = self.execute_at_price(&order, price, Some(close_index));
                            Self::oca(&order, opened, &mut self.pending);
                        }
                    }
                    filled_here = true;
                }
                continue;
            }
            // Return before moving the cursor or handling a margin event.
            // In particular, consecutive OHLC vertices can have equal prices.
            if filled_here {
                return true;
            }
            if !cursor.at_vertex {
                self.move_fill_price(cursor, end);
                cursor.vertex += 1;
                cursor.at_vertex = true;
                cursor.margin_due = true;
                cursor.deferred.clear();
                continue;
            }
            if cursor.margin_due {
                cursor.margin_due = false;
                let before = self.fills.len();
                let from = match cursor.vertex {
                    0 => cursor.price,
                    v => cursor.path[v - 1],
                };
                self.margin_call(from, cursor.price);
                self.check_risk(cursor.price);
                if self.fills.len() != before {
                    return true;
                }
            }
            if cursor.vertex == cursor.last_vertex {
                return false;
            }
            self.update_fill_trails(cursor.price, cursor.price);
            cursor.at_vertex = false;
        }
    }

    fn move_fill_price(&mut self, cursor: &mut BarExecution, price: f64) {
        let a = cursor.price;
        if cursor.previous_tick {
            self.update_fill_trails(price, price);
            cursor.previous_tick = false;
        } else if a != price {
            self.update_fill_trails(a, price);
        }
        if a == price {
            return;
        }
        for lot in &mut self.lots {
            lot.hi = lot.hi.max(price);
            lot.lo = lot.lo.min(price);
        }
        cursor.deferred.clear();
        cursor.price = price;
        self.mark = price;
    }

    fn update_fill_trails(&mut self, a: f64, price: f64) {
        for i in 0..self.pending.len() {
            if self.pending[i].has_trail() {
                let levels = self.exit_levels(&self.pending[i]);
                let run = self.run_of(&self.pending[i].from_entry);
                Self::update_trail(self.props.mintick, levels, run, &mut self.pending[i], a, price);
            }
        }
    }

    fn execute_at_fill(&mut self, order: &Order, price: f64, cursor: &mut BarExecution) -> f64 {
        let pos = self.position_size();
        let opposite = (pos > 0.0 && !order.long) || (pos < 0.0 && order.long);
        let execution_price = self.fill_price(order, price);
        if self.strict_reversal_short(order, execution_price) {
            return 0.0;
        }
        if opposite && matches!(order.kind, OrderKind::Entry | OrderKind::Order) {
            let qty = match order.kind {
                OrderKind::Order => order.qty.unwrap_or_else(|| self.default_qty(execution_price)),
                _ => pos.abs(),
            };
            let close_index = self.fills.len();
            let closed = self.close("", qty.min(pos.abs()), execution_price, &order.id, &order.comment);
            if closed > 0.0 {
                if order.kind == OrderKind::Entry {
                    if self.may_open(order.long) {
                        cursor.reversal = Some((order.clone(), execution_price, close_index));
                    }
                } else if qty - closed > 1e-12 {
                    let mut rest = order.clone();
                    rest.qty = Some(qty - closed);
                    cursor.reversal = Some((rest, execution_price, close_index));
                }
                return closed;
            }
        }
        self.execute_at_price(order, execution_price, None)
    }

    fn track_extremes(&mut self, eq: f64) {
        let (peak, trough) = match (self.peak, self.trough) {
            (Some(p), Some(t)) => (p.max(eq), t.min(eq)),
            _ => (eq.max(self.props.initial_capital), eq.min(self.props.initial_capital)),
        };
        self.max_drawdown = self.max_drawdown.max(peak - eq);
        self.max_runup = self.max_runup.max(eq - trough);
        if peak > 0.0 {
            self.max_drawdown_pct = self.max_drawdown_pct.max((peak - eq) / peak * 100.0);
        }
        if trough > 0.0 {
            self.max_runup_pct = self.max_runup_pct.max((eq - trough) / trough * 100.0);
        }
        self.peak = Some(peak);
        self.trough = Some(trough);
    }

    /// End of the bar: market orders fill at the close when the strategy
    /// processes orders on close (or `immediately`); equity is recorded.
    pub fn close_bar(&mut self, bar: &Bar) {
        if !self.trading() {
            self.record_close(bar);
            return;
        }
        let now: Vec<Order> = self
            .pending
            .iter()
            .filter(|o| {
                let market =
                    o.kind == OrderKind::Close || (o.kind != OrderKind::Exit && o.limit.is_none() && o.stop.is_none());
                market && (self.props.process_orders_on_close || o.immediately)
            })
            .cloned()
            .collect();
        if !now.is_empty() {
            self.pending.retain(|o| !now.contains(o));
            let mut rest = std::mem::take(&mut self.pending);
            self.fill_batch(now, bar.close, &mut rest);
            // (A rule broken in between takes the waiting orders with it.)
            if !self.halted() {
                self.pending = rest;
            }
        }
        self.check_risk(bar.close);
        self.record_close(bar);
    }

    fn record_close(&mut self, bar: &Bar) {
        if !self.trading() {
            // Flat before the first day; as the last one left it after.
            let eq = self.equity.last().copied().unwrap_or(self.props.initial_capital);
            self.equity.push(eq);
            self.equity_hi.push(eq);
            self.equity_lo.push(eq);
            self.position.push(self.position_size());
            return;
        }
        self.last_close = bar.close;
        let eq = self.equity_at(bar.close);
        // Intrabar extremes of equity: open positions at the bar's high/low.
        let (a, b) = (self.equity_at(bar.high), self.equity_at(bar.low));
        self.track_extremes(eq);
        self.equity.push(eq);
        self.equity_hi.push(a.max(b).max(eq));
        self.equity_lo.push(a.min(b).min(eq));
        self.position.push(self.position_size());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn props_round_trip_through_json() {
        let p = Props {
            initial_capital: 5000.0,
            qty_type: QtyType::PercentOfEquity,
            qty_value: 10.0,
            pyramiding: 2,
            commission: Commission::CashPerOrder,
            commission_value: 1.5,
            slippage: 3,
            process_orders_on_close: true,
            calc_on_order_fills: true,
            calc_on_every_tick: true,
            mintick: 0.5,
            margin_long: 50.0,
            margin_short: 25.0,
            allow_entry_in: None,
            min_qty: 0.0,
            nearest_exit: true,
            close_any: true,
            limit_ticks: 2,
            standard_ohlc: true,
            magnifier: true,
            risk_free_rate: 4.5,
            margin_calls: MarginCalls::Strict,
        };
        assert_eq!(Props::from_json(&p.to_json(), 0.5, 0.0), p);
        let base = Props::default();
        let d = p.diff_json(&base);
        assert_eq!(d.as_object().map(|o| o.len()), Some(18));
        let mut q = base.clone();
        q.slippage = 2;
        assert_eq!(q.diff_json(&base), serde_json::json!({"slippage": 2}));
        let merged = merge_json(
            &serde_json::json!({"initial_capital": 100.0, "slippage": 1}),
            &q.diff_json(&base),
        );
        assert_eq!(merged, serde_json::json!({"initial_capital": 100.0, "slippage": 2}));
    }

    fn bar(t: i64, o: f64, h: f64, l: f64, c: f64) -> Bar {
        Bar {
            time: t,
            open: o,
            high: h,
            low: l,
            close: c,
            quote_volume: None,
            volume: 1.0,
        }
    }

    /// Runs bars through the broker; `orders(i, broker)` places orders on
    /// bar i's close.
    fn run(bars: &[Bar], props: Props, mut orders: impl FnMut(usize, &mut Broker)) -> Broker {
        let mut b = Broker::new(props);
        for (i, x) in bars.iter().enumerate() {
            b.open_bar(i, x);
            orders(i, &mut b);
            b.close_bar(x);
        }
        b
    }

    /// Bars outside the dates are flat before and frozen after, whatever
    /// the orders; inside, everything is as in a run of those bars alone.
    #[test]
    fn nothing_trades_outside_the_dates() {
        let bars: Vec<Bar> = (0..60)
            .map(|i| {
                let p = 100.0 + (i % 7) as f64 * 3.0 + i as f64 * 0.1;
                bar(i as i64 * 1000, p, p + 4.0, p - 5.0, p + 1.0)
            })
            .collect();
        let orders = |i: i64, b: &mut Broker| match i % 9 {
            1 => b.submit(Order::market("L", OrderKind::Entry, true)),
            4 => b.submit(Order::market("S", OrderKind::Entry, false)),
            6 => {
                let mut o = Order::market("X", OrderKind::Exit, false);
                o.stop = Some(118.0);
                b.submit(o);
            }
            _ => {}
        };
        for (props, on_fills) in [
            (Props::default(), false),
            (Props::default(), true),
            (
                Props {
                    process_orders_on_close: true,
                    ..Props::default()
                },
                false,
            ),
        ] {
            let run = |bars: &[Bar], span: Option<(i64, i64)>| {
                let mut b = Broker::new(props.clone());
                b.span = span;
                for (i, x) in bars.iter().enumerate() {
                    if on_fills {
                        b.begin_fill_bar(i, x);
                        while b.next_bar_fill_group() {}
                        orders(x.time / 1000, &mut b);
                        b.begin_close_fills();
                        while b.next_bar_fill_group() {}
                        b.finish_fill_bar(x);
                    } else {
                        b.open_bar(i, x);
                        orders(x.time / 1000, &mut b);
                        b.close_bar(x);
                    }
                }
                b
            };
            let all = run(&bars, Some((19_000, 41_000)));
            let alone = run(&bars[19..41], None);
            assert_eq!(all.window(&bars), 19..41);
            assert!(all.trades.len() > 2 && !alone.lots.is_empty());
            let times =
                |b: &Broker| -> Vec<_> { b.trades.iter().map(|t| (t.entry_time, t.exit_time, t.pnl)).collect() };
            assert_eq!(times(&all), times(&alone));
            assert_eq!(all.equity[19..41], alone.equity[..]);
            assert_eq!(all.position[19..41], alone.position[..]);
            assert_eq!(all.lots[0].hi, alone.lots[0].hi);
            let last = alone.equity[21];
            assert!(all.equity[..19].iter().all(|e| *e == all.props.initial_capital));
            assert!(all.equity[41..].iter().chain(&all.equity_lo[41..]).all(|e| *e == last));
            assert_eq!(all.equity.len(), bars.len());
            assert_eq!(
                (all.max_drawdown, all.max_runup, all.net_profit),
                (alone.max_drawdown, alone.max_runup, alone.net_profit)
            );
            // The report counts the same bars: everything but where buy and
            // hold starts, which is the first day with dates.
            let (mut a, mut b) = (
                crate::Report::new(&all, &bars),
                crate::Report::new(&alone, &bars[19..41]),
            );
            assert_eq!(a.buy_hold_pct, (bars[40].close / bars[19].open - 1.0) * 100.0);
            for r in [&mut a, &mut b] {
                (r.buy_hold_pct, r.buy_hold_pnl, r.outperformance) = (0.0, 0.0, 0.0);
            }
            assert_eq!(format!("{a:?}"), format!("{b:?}"));
        }
    }

    #[test]
    fn market_entry_fills_next_open_and_close_fills_the_open_after() {
        let bars = [
            bar(0, 10.0, 11.0, 9.0, 10.0),
            bar(1, 12.0, 13.0, 11.0, 12.5),
            bar(2, 14.0, 15.0, 13.0, 14.0),
            bar(3, 15.0, 16.0, 14.0, 15.0),
        ];
        let b = run(&bars, Props::default(), |i, b| {
            if i == 0 {
                b.submit(Order::market("L", OrderKind::Entry, true));
            }
            if i == 1 {
                b.submit(Order::market("L", OrderKind::Close, true));
            }
        });
        assert_eq!(b.trades.len(), 1);
        let t = &b.trades[0];
        assert_eq!(
            (t.entry_price, t.entry_bar, t.exit_price, t.exit_bar),
            (12.0, 1, 14.0, 2)
        );
        assert_eq!(t.pnl, 2.0);
        // Run-up: bar 1's high (13) and the exit at 14 → 2; worst low 11 → -1.
        // Bar 2's high came after the exit, so it doesn't count.
        assert_eq!((t.runup, t.drawdown), (2.0, -1.0));
        assert_eq!(b.position, vec![0.0, 1.0, 0.0, 0.0]);
        assert_eq!(b.equity[1], 1_000_000.0 + 0.5);
    }

    #[test]
    fn entry_in_the_other_direction_reverses() {
        let bars = [
            bar(0, 10.0, 10.0, 10.0, 10.0),
            bar(1, 10.0, 10.0, 10.0, 10.0),
            bar(2, 8.0, 8.0, 8.0, 8.0),
            bar(3, 8.0, 8.0, 8.0, 8.0),
        ];
        let b = run(&bars, Props::default(), |i, b| match i {
            0 => b.submit(Order::market("L", OrderKind::Entry, true)),
            1 => b.submit(Order::market("S", OrderKind::Entry, false)),
            _ => {}
        });
        assert_eq!(b.trades.len(), 1);
        assert_eq!(b.trades[0].pnl, -2.0);
        assert_eq!(b.position_size(), -1.0);
        assert_eq!(b.lots[0].price, 8.0);
    }

    #[test]
    fn pyramiding_limits_entries() {
        let bars: Vec<Bar> = (0..6).map(|i| bar(i, 10.0, 10.0, 10.0, 10.0)).collect();
        let b = run(&bars, Props::default(), |_, b| {
            b.submit(Order::market("L", OrderKind::Entry, true))
        });
        assert_eq!(b.position_size(), 1.0, "pyramiding 0 allows one entry");
        let props = Props {
            pyramiding: 2,
            ..Props::default()
        };
        let b = run(&bars, props, |_, b| {
            b.submit(Order::market("L", OrderKind::Entry, true))
        });
        assert_eq!(b.position_size(), 2.0, "pyramiding 2 allows two entries");
    }

    #[test]
    fn exit_bracket_fills_stop_or_limit_along_the_intrabar_path() {
        // Entry at 100; target 110, stop 95. Bar 2's open is nearer its
        // high, so the path is O→H→L: the high (111) hits the target first.
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(1, 100.0, 101.0, 99.0, 100.0),
            bar(2, 108.0, 111.0, 90.0, 92.0),
        ];
        let b = run(&bars, Props::default(), |i, b| {
            if i == 0 {
                b.submit(Order::market("L", OrderKind::Entry, true));
                let mut x = Order::market("X", OrderKind::Exit, true);
                x.from_entry = "L".into();
                x.limit = Some(110.0);
                x.stop = Some(95.0);
                b.submit(x);
            }
        });
        assert_eq!(b.trades.len(), 1);
        assert_eq!(b.trades[0].exit_price, 110.0);
        // Same bar but opening near the low: O→L→H, so the stop goes first.
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(1, 100.0, 101.0, 99.0, 100.0),
            bar(2, 92.0, 111.0, 90.0, 92.0),
        ];
        let b = run(&bars, Props::default(), |i, b| {
            if i == 0 {
                b.submit(Order::market("L", OrderKind::Entry, true));
                let mut x = Order::market("X", OrderKind::Exit, true);
                x.from_entry = "L".into();
                x.limit = Some(110.0);
                x.stop = Some(95.0);
                b.submit(x);
            }
        });
        // It gapped below the stop: filled at the open.
        assert_eq!(b.trades[0].exit_price, 92.0);
    }

    /// Orders inside a bar fill in the order price reaches them, and an
    /// entry's exits see only the prices after it filled, with or without
    /// `calc_on_order_fills`.
    #[test]
    fn exits_inside_a_bar_follow_their_entry() {
        type Fills = Vec<(String, f64)>;
        let stop = |id: &str, kind, long, at: f64| Order {
            stop: Some(at),
            ..Order::market(id, kind, long)
        };
        let limit = |id: &str, kind, long, at: f64| Order {
            limit: Some(at),
            ..Order::market(id, kind, long)
        };
        let run = |walk: bool, bars: &[Bar], first: &[Order], second: &[Order]| -> Fills {
            let mut b = Broker::new(Props {
                mintick: 1.0,
                margin_long: 0.0,
                margin_short: 0.0,
                ..Props::default()
            });
            for (i, x) in bars.iter().enumerate() {
                if walk {
                    b.begin_fill_bar(i, x);
                    while b.next_bar_fill_group() {}
                } else {
                    b.open_bar(i, x);
                }
                for o in [first, second].get(i).copied().unwrap_or_default() {
                    b.submit(o.clone());
                }
                if walk {
                    b.finish_fill_bar(x);
                } else {
                    b.close_bar(x);
                }
            }
            b.fills.iter().map(|f| (f.id.clone(), f.price)).collect()
        };
        let flat = bar(0, 100.0, 100.0, 100.0, 100.0);
        let fills = |l: &[(&str, f64)]| -> Fills { l.iter().map(|(i, p)| (i.to_string(), *p)).collect() };
        for walk in [false, true] {
            // Up through the entry at 105, never back to its stop at 103.
            let up = bar(1, 100.0, 110.0, 99.0, 109.0);
            let mut x = stop("X", OrderKind::Exit, true, 103.0);
            x.from_entry = "L".into();
            let got = run(walk, &[flat, up], &[stop("L", OrderKind::Entry, true, 105.0), x], &[]);
            assert_eq!(got, fills(&[("L", 105.0)]), "walk {walk}");
            // Down through the entry at 95, then short of its target at 97.
            let down = bar(1, 100.0, 101.0, 90.0, 96.0);
            let mut x = limit("X", OrderKind::Exit, true, 97.0);
            x.from_entry = "L".into();
            let got = run(walk, &[flat, down], &[limit("L", OrderKind::Entry, true, 95.0), x], &[]);
            assert_eq!(got, fills(&[("L", 95.0)]), "walk {walk}");
            // A fall reaches the long's stop at 95 before the reversal's at
            // 90, though the reversal was placed first; the stop isn't
            // the short's.
            let fall = bar(2, 100.0, 101.0, 85.0, 86.0);
            let got = run(
                walk,
                &[flat, bar(1, 100.0, 101.0, 99.0, 100.0), fall],
                &[Order::market("L", OrderKind::Entry, true)],
                &[
                    stop("S", OrderKind::Entry, false, 90.0),
                    stop("X", OrderKind::Exit, true, 95.0),
                ],
            );
            assert_eq!(got, fills(&[("L", 100.0), ("X", 95.0), ("S", 90.0)]), "walk {walk}");
        }
    }

    #[test]
    fn tick_based_exits_commission_and_slippage() {
        let props = Props {
            mintick: 0.5,
            slippage: 2,
            commission: Commission::Percent,
            commission_value: 0.1,
            ..Props::default()
        };
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(1, 100.0, 100.0, 100.0, 100.0),
            bar(2, 100.0, 106.0, 100.0, 105.0),
        ];
        let b = run(&bars, props, |i, b| {
            if i == 0 {
                b.submit(Order::market("L", OrderKind::Entry, true));
                let mut x = Order::market("TP", OrderKind::Exit, true);
                x.profit_ticks = Some(8.0);
                b.submit(x);
            }
        });
        let t = &b.trades[0];
        // Market entry with 2 ticks of slippage: 101; target 8 ticks above.
        assert_eq!(t.entry_price, 101.0);
        assert_eq!(t.exit_price, 105.0);
        let comm = 101.0 * 0.001 + 105.0 * 0.001;
        assert!((t.commission - comm).abs() < 1e-12);
        assert!((t.pnl - (4.0 - comm)).abs() < 1e-12);
    }

    #[test]
    fn percent_of_equity_and_process_on_close() {
        let props = Props {
            initial_capital: 1000.0,
            qty_type: QtyType::PercentOfEquity,
            qty_value: 50.0,
            process_orders_on_close: true,
            ..Props::default()
        };
        let bars = [bar(0, 10.0, 10.0, 10.0, 10.0), bar(1, 20.0, 20.0, 20.0, 20.0)];
        let b = run(&bars, props, |i, b| {
            if i == 0 {
                b.submit(Order::market("L", OrderKind::Entry, true));
            }
        });
        // Filled at bar 0's close: 50% of 1000 at 10 = 50 contracts.
        assert_eq!(b.lots[0].qty, 50.0);
        assert_eq!(b.lots[0].bar, 0);
        assert_eq!(b.equity[1], 1000.0 + 50.0 * 10.0);
    }

    #[test]
    fn trailing_stop_activates_then_trails() {
        let props = Props {
            mintick: 1.0,
            ..Props::default()
        };
        // Entry at 100; activates 5 ticks up (105), trails by 3.
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(1, 100.0, 101.0, 99.0, 100.0),
            bar(2, 101.0, 110.0, 101.0, 109.0),
            bar(3, 109.0, 112.0, 108.0, 111.0),
            bar(4, 111.0, 111.0, 104.0, 105.0),
        ];
        let b = run(&bars, props, |i, b| {
            if i == 0 {
                b.submit(Order::market("L", OrderKind::Entry, true));
                let mut x = Order::market("T", OrderKind::Exit, true);
                x.trail_points = Some(5.0);
                x.trail_offset = Some(3.0);
                x.comment_trailing = "trail".into();
                b.submit(x);
            }
        });
        assert_eq!(b.trades.len(), 1);
        // Best price 112 on bar 3 → stop 109; bar 4 falls through it.
        let t = &b.trades[0];
        assert_eq!((t.exit_price, t.exit_bar), (109.0, 4));
        assert_eq!(t.exit_comment, "trail");
    }

    #[test]
    fn a_trailing_stop_starts_afresh_for_the_next_position() {
        let props = Props {
            mintick: 1.0,
            ..Props::default()
        };
        // The first long's trail activates (best 110, stop 107), then a
        // reversal closes it. The next long, at 100, must not inherit it.
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(1, 100.0, 101.0, 99.0, 100.0),
            bar(2, 101.0, 110.0, 101.0, 109.0),
            bar(3, 109.0, 109.0, 108.0, 108.0),
            bar(4, 108.0, 108.0, 100.0, 100.0),
            bar(5, 100.0, 101.0, 99.0, 100.0),
            bar(6, 100.0, 101.0, 99.0, 100.0),
        ];
        let b = run(&bars, props, |i, b| {
            if i == 0 || i == 4 {
                b.submit(Order::market("L", OrderKind::Entry, true));
            }
            if i == 2 {
                b.submit(Order::market("S", OrderKind::Entry, false));
            }
            if i <= 4 {
                let mut x = Order::market("T", OrderKind::Exit, true);
                x.from_entry = "L".into();
                x.trail_points = Some(5.0);
                x.trail_offset = Some(3.0);
                // Placed again each bar, as a script does.
                if let Some(old) = b.pending.iter().find(|p| p.id == "T") {
                    x.follow(old);
                }
                b.pending.retain(|p| p.id != "T");
                b.submit(x);
            }
        });
        // L closed by S, S closed by the second L; that L is still open.
        assert_eq!(
            b.trades.len(),
            2,
            "{:?}",
            b.trades.iter().map(|t| &t.exit_id).collect::<Vec<_>>()
        );
        assert_eq!(b.lots.len(), 1);
    }

    /// A trailing stop is one position's, whichever way the next one opens:
    /// at the open after a close at the close, or by a reversal of an exit
    /// that covers every entry (`from_entry` left out).
    #[test]
    fn a_trailing_stop_ends_with_its_position() {
        let trail = |from: &str| {
            let mut x = Order::market("T", OrderKind::Exit, true);
            x.from_entry = from.into();
            x.trail_points = Some(5.0);
            x.trail_offset = Some(3.0);
            x
        };
        // Long from 100, up to 110 (the trail at 107), closed at bar 2's
        // close; in again at bar 3's open, 104.
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(1, 100.0, 101.0, 99.0, 100.0),
            bar(2, 101.0, 110.0, 101.0, 109.0),
            bar(3, 104.0, 105.0, 103.0, 104.0),
            bar(4, 104.0, 105.0, 103.0, 104.0),
        ];
        let props = Props {
            mintick: 1.0,
            ..Props::default()
        };
        for from in ["L", ""] {
            let b = run(&bars, props.clone(), |i, b| {
                if i == 0 {
                    b.submit(Order::market("L", OrderKind::Entry, true));
                    b.submit(trail(from));
                }
                if i == 2 {
                    let mut c = Order::market("L", OrderKind::Close, true);
                    c.immediately = true;
                    b.submit(c);
                    b.submit(Order::market("L", OrderKind::Entry, true));
                }
            });
            assert_eq!(b.trades.len(), 1, "{from:?}: {:?}", b.trades);
            assert_eq!(b.trades[0].exit_price, 109.0);
            assert_eq!(b.lots.len(), 1);
        }
        // Reversed to short at 109: the long's best price, 110, isn't its.
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(1, 100.0, 101.0, 99.0, 100.0),
            bar(2, 101.0, 110.0, 108.0, 109.0),
            bar(3, 109.0, 110.0, 107.0, 108.0),
            bar(4, 108.0, 115.0, 107.0, 114.0),
        ];
        let b = run(&bars, props, |i, b| match i {
            0 => {
                b.submit(Order::market("L", OrderKind::Entry, true));
                b.submit(trail(""));
            }
            2 => b.submit(Order::market("S", OrderKind::Entry, false)),
            _ => {}
        });
        assert_eq!(b.trades.len(), 1, "{:?}", b.trades);
        assert_eq!(b.trades[0].exit_id, "S");
        assert_eq!(b.position_size(), -1.0);
    }

    /// Strict margin leaves a reversal the account can't cover alone, but
    /// counts only what would really open: nothing where entries may only
    /// go the other way, and no more than the largest position allowed.
    /// The same in the bar as at its close.
    #[test]
    fn strict_margin_counts_what_a_reversal_opens() {
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(1, 100.0, 100.0, 100.0, 100.0),
            bar(2, 100.0, 100.0, 100.0, 100.0),
            bar(3, 100.0, 100.0, 100.0, 100.0),
        ];
        let end = |on_close: bool, only: Option<bool>, max: Option<f64>| {
            let props = Props {
                initial_capital: 1000.0,
                margin_long: 100.0,
                margin_short: 100.0,
                margin_calls: MarginCalls::Strict,
                process_orders_on_close: on_close,
                allow_entry_in: only,
                ..Props::default()
            };
            let b = run(&bars, props, |i, b| {
                b.risk.max_position_size = max;
                let mut o = Order::market(if i == 0 { "L" } else { "S" }, OrderKind::Entry, i == 0);
                o.qty = Some(if i == 0 { 5.0 } else { 20.0 });
                if i <= 1 {
                    b.submit(o);
                }
            });
            b.position_size()
        };
        for on_close in [false, true] {
            assert_eq!(end(on_close, None, None), 5.0, "too big: the long stays");
            assert_eq!(end(on_close, Some(true), None), 0.0, "only longs: it's closed");
            assert_eq!(end(on_close, None, Some(5.0)), -5.0, "20 cut to 5 fits");
        }
    }

    /// A risk rule that the closing leg of a reversal breaks keeps the other
    /// side from opening, in the bar and at its close, and no order waits on.
    #[test]
    fn a_broken_rule_stops_a_reversal_halfway() {
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(1, 100.0, 100.0, 100.0, 100.0),
            bar(2, 100.0, 100.0, 100.0, 100.0),
            bar(3, 100.0, 100.0, 100.0, 100.0),
        ];
        for (on_close, kind) in [
            (false, OrderKind::Entry),
            (true, OrderKind::Entry),
            (false, OrderKind::Order),
            (true, OrderKind::Order),
        ] {
            let props = Props {
                process_orders_on_close: on_close,
                ..Props::default()
            };
            let b = run(&bars, props, |i, b| {
                b.risk.max_intraday_filled_orders = Some(2);
                if i == 0 {
                    b.submit(Order::market("L", OrderKind::Entry, true));
                }
                if i == 1 {
                    let mut s = Order::market("S", kind, false);
                    s.qty = Some(2.0);
                    b.submit(s);
                    let mut far = Order::market("B", OrderKind::Entry, true);
                    far.limit = Some(1.0);
                    b.submit(far);
                }
            });
            assert_eq!(b.fills.len(), 2, "{on_close} {kind:?}: {:?}", b.fills);
            assert_eq!(b.position_size(), 0.0);
            assert!(b.pending.is_empty(), "{on_close} {kind:?}");
        }
    }

    #[test]
    fn two_half_exits_close_the_whole_position() {
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(1, 100.0, 100.0, 100.0, 100.0),
            bar(2, 100.0, 106.0, 100.0, 105.0),
            bar(3, 105.0, 112.0, 105.0, 111.0),
        ];
        let props = Props {
            qty_value: 10.0,
            ..Props::default()
        };
        let b = run(&bars, props, |i, b| {
            if i == 0 {
                b.submit(Order::market("L", OrderKind::Entry, true));
                for (id, lim) in [("TP1", 105.0), ("TP2", 110.0)] {
                    let mut x = Order::market(id, OrderKind::Exit, true);
                    x.from_entry = "L".into();
                    x.qty_percent = 50.0;
                    x.limit = Some(lim);
                    b.submit(x);
                }
            }
        });
        assert_eq!(b.trades.len(), 2);
        assert_eq!((b.trades[0].qty, b.trades[0].exit_price), (5.0, 105.0));
        assert_eq!((b.trades[1].qty, b.trades[1].exit_price), (5.0, 110.0));
        assert_eq!(b.position_size(), 0.0);
    }

    #[test]
    fn oca_cancel_and_allow_entry_in() {
        // Two stop entries in one OCA group: the first to trigger cancels
        // the other.
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(1, 100.0, 106.0, 99.0, 105.0),
            bar(2, 105.0, 105.0, 80.0, 81.0),
        ];
        let b = run(&bars, Props::default(), |i, b| {
            if i == 0 {
                for (id, long, stop) in [("Up", true, 105.0), ("Down", false, 90.0)] {
                    let mut o = Order::market(id, OrderKind::Entry, long);
                    o.stop = Some(stop);
                    o.oca_name = "break".into();
                    o.oca_type = OcaType::Cancel;
                    b.submit(o);
                }
            }
        });
        assert_eq!(b.position_size(), 1.0);
        assert!(b.pending.is_empty());
        // Longs only: a short entry just closes the long.
        let props = Props {
            allow_entry_in: Some(true),
            ..Props::default()
        };
        let bars: Vec<Bar> = (0..4).map(|i| bar(i, 10.0, 10.0, 10.0, 10.0)).collect();
        let b = run(&bars, props, |i, b| match i {
            0 => b.submit(Order::market("L", OrderKind::Entry, true)),
            1 => b.submit(Order::market("S", OrderKind::Entry, false)),
            _ => {}
        });
        assert_eq!(b.position_size(), 0.0);
        assert_eq!(b.trades.len(), 1);
    }

    /// TradingView's table of the lower timeframe the magnifier uses.
    #[test]
    fn magnifier_timeframes_follow_tradingviews_table() {
        let tf = |s: &str| opentern_core::Timeframe::parse(s).unwrap();
        let ltf = |s: &str| magnifier_tf(tf(s)).map(|t| t.label());
        for (chart, inside) in [
            ("1W", "1D"),
            ("1M", "1D"),
            ("3D", "4h"),
            ("1D", "1h"),
            ("4h", "30m"),
            ("1h", "10m"),
            ("2h", "10m"),
            ("30", "5m"),
            ("15", "2m"),
            ("10", "1m"),
            ("5", "30s"),
            ("1", "10s"),
            ("30S", "5s"),
        ] {
            assert_eq!(ltf(chart).as_deref(), Some(inside), "{chart}");
        }
        assert_eq!(ltf("1S"), None);
    }

    /// The bar magnifier: a bracket whose stop and limit both lie inside a
    /// bar exits where the lower-timeframe bars reach first, not where the
    /// open → high → low → close guess says.
    #[test]
    fn intrabar_paths_decide_which_exit_fills() {
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(1, 100.0, 100.0, 100.0, 100.0),
            // Open as close to the high as the low: the guess goes up first.
            bar(2, 100.0, 106.0, 94.0, 100.0),
        ];
        let exit = |magnified: bool| {
            let mut b = Broker::new(Props::default());
            for (i, x) in bars.iter().enumerate() {
                if i == 2 && magnified {
                    // It fell to 94 first, then rallied to 106.
                    let inside = [bar(20, 100.0, 100.5, 94.0, 95.0), bar(21, 95.0, 106.0, 95.0, 100.0)];
                    b.open_bar_on(i, x, &Broker::intrabar_path(&inside));
                } else {
                    b.open_bar(i, x);
                }
                if i == 0 {
                    b.submit(Order::market("L", OrderKind::Entry, true));
                }
                if i == 1 {
                    let mut x = Order::market("X", OrderKind::Exit, false);
                    x.from_entry = "L".into();
                    x.stop = Some(95.0);
                    x.limit = Some(105.0);
                    b.submit(x);
                }
                b.close_bar(x);
            }
            b.trades.first().map(|t| t.exit_price)
        };
        assert_eq!(exit(false), Some(105.0), "the guess: the high first");
        assert_eq!(exit(true), Some(95.0), "the lower timeframe: the low first");
    }

    /// Market orders of one OCA group that fill at the same price (the
    /// open, or the close with process_orders_on_close): the first fills,
    /// the rest are cancelled (or reduced), as on TradingView (issue #51).
    #[test]
    fn oca_holds_among_orders_filling_together() {
        let bars: Vec<Bar> = (0..3).map(|i| bar(i, 10.0, 10.0, 10.0, 10.0)).collect();
        let pair = |b: &mut Broker, kind: OcaType| {
            for id in ["A", "B"] {
                let mut o = Order::market(id, OrderKind::Order, true);
                o.qty = Some(1.0);
                o.oca_name = "one".into();
                o.oca_type = kind;
                b.submit(o);
            }
        };
        for close in [false, true] {
            let props = Props {
                process_orders_on_close: close,
                ..Props::default()
            };
            let b = run(&bars, props.clone(), |i, b| {
                if i == 0 {
                    pair(b, OcaType::Cancel);
                }
            });
            assert_eq!(b.position_size(), 1.0, "cancel, on close {close}");
            assert!(b.pending.is_empty());
            // Reduce: the second loses what the first filled (1 of 1).
            let b = run(&bars, props.clone(), |i, b| {
                if i == 0 {
                    pair(b, OcaType::Reduce);
                }
            });
            assert_eq!(b.position_size(), 1.0, "reduce, on close {close}");
            // No group: both fill.
            let b = run(&bars, props, |i, b| {
                if i == 0 {
                    pair(b, OcaType::None);
                }
            });
            assert_eq!(b.position_size(), 2.0, "no group, on close {close}");
        }
    }

    #[test]
    fn a_margin_call_sells_where_equity_crosses_the_maintenance_margin() {
        // The Pine manual's example: TSLA daily, 300% of equity, 25% margin.
        // The order is sized at the signal bar's close (4.396), rounded down
        // to whole shares, and fills at the next open (4.43). TradingView
        // calls at 3.9 (equity below the full margin); here it holds until
        // equity is below half of it.
        let props = Props {
            qty_type: QtyType::PercentOfEquity,
            qty_value: 300.0,
            margin_long: 25.0,
            min_qty: 1.0,
            mintick: 0.001,
            ..Props::default()
        };
        let mut bars = vec![
            bar(0, 4.3, 4.4, 4.3, 4.396),
            bar(1, 4.43, 4.5, 4.40, 4.45),
            bar(2, 4.2, 4.25, 3.9, 4.0),
        ];
        let entry = |i: usize, b: &mut Broker| {
            if i == 0 {
                b.submit(Order::market("Long", OrderKind::Entry, true));
            }
        };
        let b = run(&bars, props.clone(), entry);
        assert_eq!(b.fills[0].qty, 682_438.0);
        assert_eq!(b.fills[0].price, 4.43);
        assert!(b.margin_calls.is_empty(), "equity 638,308 over a maintenance of 83,172");
        let told = b.liquidation_price().unwrap();
        // A fall to 3.0: equity is 1,000,000 − 682,438 × (4.43 − p), the
        // maintenance 682,438 × p × 12.5%; they meet at p = 3.3564…
        bars.push(bar(3, 3.9, 3.9, 3.0, 3.1));
        let b = run(&bars, props, entry);
        let q = 682_438.0;
        let p = (q * 4.43 - 1_000_000.0) / (q * (1.0 - 0.125));
        let t = &b.trades[0];
        assert_eq!(t.exit_id, "Margin call");
        assert!((t.exit_price - p).abs() < 1e-9, "{} vs {p}", t.exit_price);
        assert!((told - p).abs() < 1e-9, "the script was told {told}, called at {p}");
        // It sells enough to cover the full margin again.
        let left = b.position_size();
        let equity = 1_000_000.0 - q * (4.43 - p);
        assert!(equity >= left * p * 0.25 - 1e-6);
        assert!(equity < (left + 1.0) * p * 0.25);
        assert_eq!(b.margin_calls, vec![q - left]);
    }

    #[test]
    fn strict_margin_calls_are_tradingviews() {
        // The Pine manual's example: at 3.9 available funds are −27,069.19
        // → cover 27,763 shares, × 4 = 111,052 sold at 3.9.
        let props = Props {
            qty_type: QtyType::PercentOfEquity,
            qty_value: 300.0,
            margin_long: 25.0,
            min_qty: 1.0,
            mintick: 0.001,
            margin_calls: MarginCalls::Strict,
            ..Props::default()
        };
        let bars = [
            bar(0, 4.3, 4.4, 4.3, 4.396),
            bar(1, 4.43, 4.5, 4.40, 4.45),
            bar(2, 4.2, 4.25, 3.9, 4.0),
        ];
        let b = run(&bars, props, |i, b| {
            if i == 0 {
                b.submit(Order::market("Long", OrderKind::Entry, true));
            }
        });
        assert_eq!(b.margin_calls, vec![111_052.0]);
        let t = &b.trades[0];
        assert_eq!((t.qty, t.exit_price, t.exit_bar), (111_052.0, 3.9, 2));
        // A full-size reversal with commission opens at full size, then a
        // margin call trims it (checked on BTCUSDT 1D: every trade to the
        // cent).
        let flat = [
            bar(0, 10.0, 10.0, 10.0, 10.0),
            bar(1, 10.0, 10.0, 10.0, 10.0),
            bar(2, 10.0, 10.0, 10.0, 10.0),
            bar(3, 10.0, 10.0, 10.0, 10.0),
        ];
        let props = Props {
            initial_capital: 1000.0,
            qty_type: QtyType::PercentOfEquity,
            qty_value: 100.0,
            commission: Commission::Percent,
            commission_value: 0.1,
            min_qty: 0.00001,
            margin_calls: MarginCalls::Strict,
            ..Props::default()
        };
        let mut sized = 0.0;
        let b = run(&flat, props, |i, b| {
            if i == 0 {
                b.submit(Order::market("L", OrderKind::Entry, true));
            }
            if i == 1 {
                sized = b.default_qty(10.0);
                b.submit(Order::market("S", OrderKind::Entry, false));
            }
        });
        assert!(!b.margin_calls.is_empty());
        let shorts: f64 = b.trades.iter().filter(|t| !t.long).map(|t| t.qty).sum();
        assert!((shorts - b.position_size() - sized).abs() < 1e-9, "opened at full size");
        // A reversal whose margin isn't covered doesn't fill: short 100 at
        // 10, a long sized at a close of 10 (100) fills at an open of 10.5,
        // costing 1,050 of 950. The short stays (BTCUSDT 1D, 27 Apr 2018)
        let bars = [
            bar(0, 10.0, 10.0, 10.0, 10.0),
            bar(1, 10.0, 10.0, 10.0, 10.0),
            bar(2, 10.5, 10.5, 10.5, 10.5),
            bar(3, 10.5, 10.5, 10.5, 10.5),
        ];
        let props = Props {
            initial_capital: 1000.0,
            qty_type: QtyType::PercentOfEquity,
            qty_value: 100.0,
            margin_calls: MarginCalls::Strict,
            ..Props::default()
        };
        let b = run(&bars, props, |i, b| {
            if i == 0 {
                b.submit(Order::market("S", OrderKind::Entry, false));
            }
            if i == 1 {
                let mut o = Order::market("L", OrderKind::Entry, true);
                o.qty = Some(b.default_qty(10.0));
                b.submit(o);
            }
        });
        // (Its own margin call at 10.5 still trims it.)
        assert!(b.position_size() < 0.0, "the short stays");
        assert!(b.fills.iter().all(|f| f.id != "L"), "the long never filled");
        assert!(b.trades.iter().all(|t| t.exit_comment == "Margin call"));
    }

    #[test]
    fn an_entry_the_account_cant_pay_for_isnt_opened() {
        // 100% of equity sized at a close of 10 is 100 shares; the next bar
        // opens at 10.5, so they'd cost 1,050 of a 1,000 account.
        let bars = [
            bar(0, 10.0, 10.0, 10.0, 10.0),
            bar(1, 10.5, 10.5, 10.5, 10.5),
            bar(2, 10.5, 10.5, 10.5, 10.5),
        ];
        let props = Props {
            initial_capital: 1000.0,
            qty_type: QtyType::PercentOfEquity,
            qty_value: 100.0,
            min_qty: 1.0,
            ..Props::default()
        };
        let entry = |i: usize, b: &mut Broker| {
            if i == 0 {
                b.submit(Order::market("L", OrderKind::Entry, true));
            }
        };
        let b = run(&bars, props.clone(), entry);
        assert_eq!(b.position_size(), 0.0);
        assert!(b.pending.is_empty(), "the order is used up");
        // Pine v5's default margin (0) never checks.
        let v5 = Props {
            margin_long: 0.0,
            margin_short: 0.0,
            ..props
        };
        let b = run(&bars, v5, entry);
        assert_eq!(b.position_size(), 100.0);
    }

    #[test]
    fn a_reversal_a_hair_short_of_margin_opens_at_what_it_can_pay_for() {
        // 100% of equity with 0.1% commission, flat at 10. The short is
        // sized on equity net of the long's entry commission; the long's
        // exit commission then leaves it a hair short of margin. TradingView
        // opens it anyway and margin-calls the shortfall at once (an extra
        // trade and commission); here it opens a little smaller.
        let bars = [
            bar(0, 10.0, 10.0, 10.0, 10.0),
            bar(1, 10.0, 10.0, 10.0, 10.0),
            bar(2, 10.0, 10.0, 10.0, 10.0),
            bar(3, 10.0, 10.0, 10.0, 10.0),
        ];
        let props = Props {
            initial_capital: 1000.0,
            qty_type: QtyType::PercentOfEquity,
            qty_value: 100.0,
            commission: Commission::Percent,
            commission_value: 0.1,
            min_qty: 0.00001,
            ..Props::default()
        };
        let mut sized = 0.0;
        let b = run(&bars, props, |i, b| {
            if i == 0 {
                b.submit(Order::market("L", OrderKind::Entry, true));
            }
            if i == 1 {
                let paid: f64 = b.lots.iter().map(|l| l.commission).sum();
                assert!(paid > 0.0);
                sized = b.default_qty(10.0);
                let want = (b.equity_at(10.0) - paid) / (10.0 * 1.001);
                assert!((sized - (want * 1e5).floor() / 1e5).abs() < 1e-9, "{sized} vs {want}");
                b.submit(Order::market("S", OrderKind::Entry, false));
            }
        });
        assert!(b.margin_calls.is_empty());
        assert_eq!(b.trades.len(), 1, "only the long closed");
        let short = -b.position_size();
        assert!(short > 0.0 && short < sized, "{short} vs {sized}");
        // It's the most the account could pay for.
        let equity = 1000.0 + b.net_profit;
        let cost = |q: f64| q * 10.0 * 1.001;
        assert!(cost(short) <= equity + 1e-9);
        assert!(cost(short + 0.00001) > equity);
    }

    #[test]
    fn a_losing_short_at_full_size_is_margin_called() {
        // Short 100 at 10 with 1,000 and 100% margin. Equity is
        // 2,000 − 100p and the maintenance 50p: they meet at 13.33…, where
        // it buys back enough to cover the full margin: 2,000 − 1,333.33 ≥
        // (100 − x) × 13.33 → x = 50.
        let bars = [
            bar(0, 10.0, 10.0, 10.0, 10.0),
            bar(1, 10.0, 10.0, 10.0, 10.0),
            bar(2, 10.0, 12.0, 10.0, 12.0),
            bar(3, 12.0, 15.0, 12.0, 15.0),
        ];
        let props = Props {
            initial_capital: 1000.0,
            qty_type: QtyType::PercentOfEquity,
            qty_value: 100.0,
            min_qty: 1.0,
            ..Props::default()
        };
        let b = run(&bars, props, |i, b| {
            if i == 0 {
                b.submit(Order::market("S", OrderKind::Entry, false));
            }
        });
        assert_eq!(b.margin_calls, vec![50.0], "not at 12 (equity 800, maintenance 600)");
        assert!((b.trades[0].exit_price - 40.0 / 3.0).abs() < 1e-9);
        assert_eq!(b.position_size(), -50.0);
    }

    #[test]
    fn v6_exit_uses_the_level_reached_first() {
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(1, 100.0, 100.0, 100.0, 100.0),
            bar(2, 100.0, 112.0, 100.0, 111.0),
        ];
        let exit = |i: usize, b: &mut Broker| {
            if i == 0 {
                b.submit(Order::market("L", OrderKind::Entry, true));
                let mut x = Order::market("X", OrderKind::Exit, true);
                x.limit = Some(110.0);
                x.profit_ticks = Some(5.0);
                b.submit(x);
            }
        };
        let v6 = Props {
            mintick: 1.0,
            ..Props::default()
        };
        assert_eq!(run(&bars, v6.clone(), exit).trades[0].exit_price, 105.0);
        let v5 = Props {
            nearest_exit: false,
            ..v6
        };
        assert_eq!(run(&bars, v5, exit).trades[0].exit_price, 110.0);
    }

    #[test]
    fn version_picks_the_default_margin() {
        let v5 = Props::from_json(&serde_json::json!({"pine_version": 5}), 0.01, 1.0);
        assert_eq!((v5.margin_long, v5.margin_short, v5.nearest_exit), (0.0, 0.0, false));
        let v6 = Props::from_json(&serde_json::json!({"pine_version": 6}), 0.01, 1.0);
        assert_eq!((v6.margin_long, v6.margin_short, v6.nearest_exit), (100.0, 100.0, true));
        let set = Props::from_json(&serde_json::json!({"pine_version": 5, "margin_long": 50}), 0.01, 1.0);
        assert_eq!((set.margin_long, set.margin_short), (50.0, 0.0));
    }

    #[test]
    fn percent_of_equity_leaves_room_for_the_commission() {
        // 100% of 10,000 at a close of 100 with 0.1% commission: the
        // position plus its commission is the equity, rounded down to the
        // lot step (BTCUSDT's 0.00001, as TradingView does).
        let props = Props {
            initial_capital: 10_000.0,
            qty_type: QtyType::PercentOfEquity,
            qty_value: 100.0,
            commission_value: 0.1,
            min_qty: 0.00001,
            process_orders_on_close: true,
            ..Props::default()
        };
        let bars = [bar(0, 100.0, 100.0, 100.0, 100.0)];
        let b = run(&bars, props, |_, b| {
            b.submit(Order::market("L", OrderKind::Entry, true))
        });
        assert_eq!(b.lots[0].qty, 99.90009);
    }
}
