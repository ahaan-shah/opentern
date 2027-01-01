//! The agent's hands: tools that do what the user does with clicks
//! (chart view, indicators' inputs, drawings, bar replay, snapshots,
//! watchlists, the screener, strategy settings, the Strategy Lab, paper
//! trading, alerts and the bottom panel). `tools.rs` lists them and routes
//! calls here. Each area is one tool with an `action`, which keeps the tool
//! list short (it goes with every request).
//!
//! Slow work answers later (`Wait`): loading older history, a screener or
//! lab run, a snapshot. `App::poll_tool_waits` replies when it's done.

use super::tools::{Then, error, pretty, text};
use crate::app::App;
use crate::chart::draw::{Anchor, DrawStyle, Drawing, Tool};
use crate::desk::Piece;
use crate::shell::Tab;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// Something a tool call waits for before it answers.
pub enum Wait {
    /// Bars back to `from` on the active chart (or any bars at all), then
    /// the call `name(args)` runs again.
    History {
        from: i64,
        name: String,
        args: Value,
        /// How many bars there were when older ones were last asked for.
        asked_at: Option<usize>,
    },
    /// What the call `name(args)` reads, coming in: prices nothing on
    /// screen follows, a chart that was asleep (`follow.rs`).
    Live {
        name: String,
        args: Value,
    },
    Screener,
    Lab,
    /// A picture of the charts, or of the whole desk.
    Snapshot {
        desk: bool,
    },
    /// The Seasonality tab's monthly bars.
    Seasonal {
        from: Option<i16>,
        to: Option<i16>,
    },
    /// A market's overview board, then the call runs again.
    Overview {
        market: opentern_data::overview::Market,
        args: Value,
    },
    /// A custom index's board (after a save or rebalance), answered with
    /// `note` first.
    Index {
        ticker: String,
        rebalance: bool,
        note: String,
        /// `get`'s own, when it asked for a chart of it.
        args: Value,
    },
    /// A symbol's headlines (`news.rs`).
    News {
        seq: u64,
        symbol: String,
        top: usize,
    },
    /// The order book coming in, then the `order_flow` read.
    OrderFlow {
        args: Value,
    },
    /// Another symbol's or interval's bars from the hub (`analyst.rs`).
    Fetch {
        seq: u64,
        symbol: String,
        args: Value,
    },
    /// A desk that's being deleted, or getting a window of its own.
    Desk(crate::desk::Settles),
    /// The Pine debugger's run of `file`.
    Debug {
        file: String,
        args: Value,
    },
    /// A replay going forward bar by bar, so the user sees it move: how
    /// many are left, at a time, and done; and when the last ones came.
    Steps {
        left: usize,
        each: usize,
        done: usize,
        last: Option<Instant>,
    },
}

/// Between the steps of a replay the agent moves forward, and how many
/// times it moves at most.
const STEP_EVERY: Duration = Duration::from_millis(40);
const STEP_MOVES: usize = 20;

/// How many symbols added to a watchlist the agent's cursor puts in.
pub(super) const WATCH_SHOWN: usize = 10;

/// What an `open_panel` call comes to.
pub(crate) struct PanelPlan {
    /// It's about the bottom panel (else only the side one).
    pub bottom: bool,
    /// The tab that's open after it (none: closed).
    pub tab: Option<Tab>,
    pub size: Option<PanelSize>,
    /// The side panel's width.
    pub side: Option<f32>,
    /// The side panel to open (none: closed).
    pub widget: Option<Option<crate::shell::Widget>>,
    /// The Object tree's Data window.
    pub data: bool,
}

pub struct Waiting {
    pub chat: u64,
    pub request: String,
    pub id: Value,
    pub wait: Wait,
    pub since: Instant,
}

/// Several symbols being looked up for one call (watchlist adds).
pub struct Batch {
    pub chat: u64,
    pub request: String,
    pub id: Value,
    pub left: usize,
    pub added: Vec<String>,
    pub missed: Vec<String>,
    /// Lookups for a custom index's members, saved once all are back.
    pub index: Option<super::markets::IndexJob>,
}

/// Letters and digits only, lowercased: "Heikin Ashi" = "heikin_ashi".
pub fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// `TrendLine` → `trend_line`.
pub(super) fn snake(s: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// A time as the agent writes it: ms or seconds since 1970, an RFC 3339
/// timestamp, or a date / date-time read as UTC.
pub fn parse_time(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_f64() {
        return Some(if n.abs() > 1e11 { n as i64 } else { (n * 1000.0) as i64 });
    }
    let s = v.as_str()?.trim();
    if let Ok(t) = s.parse::<jiff::Timestamp>() {
        return Some(t.as_millisecond());
    }
    let utc = jiff::tz::TimeZone::UTC;
    if let Ok(dt) = s.replace(' ', "T").parse::<jiff::civil::DateTime>() {
        return dt.to_zoned(utc).ok().map(|z| z.timestamp().as_millisecond());
    }
    s.parse::<jiff::civil::Date>()
        .ok()
        .and_then(|d| d.to_zoned(utc).ok())
        .map(|z| z.timestamp().as_millisecond())
}

pub fn iso(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .map(|t| t.to_string())
        .unwrap_or_default()
}

pub(crate) fn num(a: &Value, k: &str) -> Option<f64> {
    a.get(k)
        .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())))
}

pub(crate) fn flag(a: &Value, k: &str) -> Option<bool> {
    a.get(k).and_then(Value::as_bool)
}

pub(crate) fn st<'a>(a: &'a Value, k: &str) -> &'a str {
    a.get(k).and_then(Value::as_str).unwrap_or("").trim()
}

/// A list argument given as an array or as one comma-separated string.
pub(crate) fn list(a: &Value, k: &str) -> Vec<String> {
    match a.get(k) {
        Some(Value::Array(v)) => v
            .iter()
            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
        Some(Value::String(s)) => s
            .split(',')
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// A flag by its colour, or its list's name ("Red list").
fn flag_named(s: &str) -> Option<crate::watchlists::Flag> {
    let n = norm(s);
    crate::watchlists::Flag::ALL
        .into_iter()
        .find(|f| norm(f.name()) == n || norm(f.list_name()) == n)
}

/// The drawing tools the agent can use, by their snake_case name.
pub(super) fn drawing_tools() -> impl Iterator<Item = Tool> {
    Tool::ALL.into_iter().filter(|t| t.is_drawing())
}

impl App {
    /// Whether the active chart lacks bars back to `from` (or any bars)
    /// and could load them.
    pub(crate) fn needs_history(&self, from: i64) -> bool {
        match self.chart.bars.first() {
            None => true,
            Some(b) => !self.chart.complete && !self.chart.replaying() && b.time > from,
        }
    }

    /// Defers the call until the chart has bars back to `from`. `None`:
    /// it's already there (or was waited for), go ahead.
    pub(crate) fn wait_for_history(
        &mut self,
        (chat, request, id): (u64, &str, &Value),
        from: i64,
        name: &str,
        a: &Value,
    ) -> Option<()> {
        if a.get("_waited").is_some() || !self.needs_history(from) {
            return None;
        }
        self.claude.waiting.push(Waiting {
            chat,
            request: request.to_string(),
            id: id.clone(),
            wait: Wait::History {
                from,
                name: name.to_string(),
                args: a.clone(),
                asked_at: None,
            },
            since: Instant::now(),
        });
        Some(())
    }

    pub(crate) fn tool_answer(&mut self, chat: u64, request: &str, id: &Value, result: Value) {
        let result = self.aside(chat, result);
        let left = self.chat_left(chat);
        self.chat_was_here(chat);
        let result = crate::desk::said_there(result, left.as_ref());
        self.undo_after(chat, request, id);
        match self.claude.clients.get(&chat) {
            Some(c) => c.mcp_reply(request, json!({"jsonrpc": "2.0", "id": id, "result": result})),
            #[cfg(test)]
            None => self.claude.answers.push(result),
            #[cfg(not(test))]
            None => {}
        }
    }

    /// Answers the calls whose wait is over. Every frame.
    pub(crate) fn poll_tool_waits(&mut self) {
        self.poll_leads();
        if self.claude.waiting.is_empty() {
            return;
        }
        let all = std::mem::take(&mut self.claude.waiting);
        // (The others are answered in the windows their chats work in.)
        let (waiting, mut keep): (Vec<Waiting>, Vec<Waiting>) =
            (all.into_iter()).partition(|w| self.chat_window(w.chat) == self.desks.who);
        for mut w in waiting {
            let age = w.since.elapsed();
            let result = match &mut w.wait {
                Wait::History {
                    from,
                    name,
                    args,
                    asked_at,
                } => {
                    if !self.needs_history(*from) || age > Duration::from_secs(45) {
                        let mut args = args.clone();
                        args["_waited"] = json!(true);
                        let name = name.clone();
                        match self.claude_tool(w.chat, &w.request, &w.id, &name, &args) {
                            Some(r) => Some(r),
                            // It's answered later, by whatever it waits for.
                            None => continue,
                        }
                    } else {
                        // Older bars, a page at a time, once the last page is in.
                        let n = self.chart.bars.len();
                        if n > 0 && *asked_at != Some(n) {
                            *asked_at = Some(n);
                            self.hub.send(opentern_data::Request::More { chart: self.chart.id });
                        }
                        None
                    }
                }
                Wait::Live { name, args } => {
                    if self.live_for(name, args) || App::waited_enough(age) {
                        let (name, mut args) = (name.clone(), args.clone());
                        args["_live"] = json!(true);
                        match self.claude_tool(w.chat, &w.request, &w.id, &name, &args) {
                            Some(r) => Some(r),
                            None => continue,
                        }
                    } else {
                        None
                    }
                }
                Wait::Screener => {
                    if !self.screener.busy() {
                        self.agent_reveals(super::cursor::Scene::Screened);
                        Some(self.screener_results(50))
                    } else if age > Duration::from_secs(180) {
                        Some(error(format!(
                            "The screener is still loading ({}). Call screener with action results later.",
                            self.screener.status
                        )))
                    } else {
                        None
                    }
                }
                Wait::Lab => {
                    if !self.lab_busy() {
                        self.agent_reveals(super::cursor::Scene::Lab);
                        Some(self.lab_results())
                    } else if age > Duration::from_secs(600) {
                        Some(text(
                            "The Strategy Lab is still running. Call strategy_lab with action results later.",
                        ))
                    } else {
                        None
                    }
                }
                Wait::Seasonal { from, to } => {
                    let (from, to) = (*from, *to);
                    match self.seasonal_report(from, to) {
                        Some(r) => Some(super::markets::seasonal_answer(r)),
                        None if age > Duration::from_secs(60) => {
                            Some(error("The monthly history is still loading. Try again in a moment."))
                        }
                        None => None,
                    }
                }
                Wait::Overview { market, args } => {
                    let (market, args) = (*market, args.clone());
                    if self.overview.boards.contains_key(&market)
                        || (!self.overview.loading(market) && self.overview.errors.contains_key(&market))
                        || age > Duration::from_secs(90)
                    {
                        Some(match norm(st(&args, "action")).as_str() {
                            "get" => self.overview_answer(&args),
                            _ => self.overview_shown(&args),
                        })
                    } else {
                        None
                    }
                }
                Wait::Index {
                    ticker,
                    rebalance,
                    note,
                    args,
                } => {
                    let (ticker, rebalance, note, args) = (ticker.clone(), *rebalance, note.clone(), args.clone());
                    if self.index_settled(&ticker, rebalance) || age > super::markets::INDEX_WAIT {
                        let mut r = self.index_answer(&ticker, &args).unwrap_or_default();
                        if !note.is_empty()
                            && let Some(t) = r["content"][0]["text"].as_str()
                        {
                            r["content"][0]["text"] = json!(format!("{note}\n{t}"));
                        }
                        Some(r)
                    } else {
                        None
                    }
                }
                Wait::News { seq, symbol, top } => {
                    let (seq, symbol, top) = (*seq, symbol.clone(), *top);
                    match self.news_answer(seq, &symbol, top) {
                        None if age > super::news::NEWS_WAIT => {
                            Some(error("The news sites didn't answer. Try again in a moment."))
                        }
                        r => r,
                    }
                }
                Wait::OrderFlow { args } => {
                    let args = args.clone();
                    if self.order_flow_settled() || age > super::flow::FLOW_WAIT {
                        Some(self.order_flow_answer(&args))
                    } else {
                        None
                    }
                }
                Wait::Steps { left, each, done, last } => {
                    if last.is_none_or(|t| t.elapsed() >= STEP_EVERY) {
                        *last = Some(Instant::now());
                        for _ in 0..(*each).min(*left) {
                            if !self.chart.replay_step() {
                                *left = 0;
                                break;
                            }
                            *left -= 1;
                            *done += 1;
                        }
                    }
                    (*left == 0).then(|| self.stepped(*done))
                }
                Wait::Fetch { seq, symbol, args } => {
                    let (seq, symbol, args) = (*seq, symbol.clone(), args.clone());
                    match self.claude.fetched.remove(&seq) {
                        Some(r) => Some(self.fetched_answer(&symbol, &args, r)),
                        None if age > Duration::from_secs(90) => {
                            Some(error(format!("{symbol}'s bars didn't come. Try again in a moment.")))
                        }
                        None => None,
                    }
                }
                Wait::Debug { file, args } => {
                    let (file, args) = (file.clone(), args.clone());
                    match self.debug_answer(&file, &args) {
                        None if age > Duration::from_secs(300) => {
                            Some(error("The debugger is still running. Call debug_script again later."))
                        }
                        r => r,
                    }
                }
                Wait::Desk(what) => {
                    let what = what.clone();
                    self.desk_settled(w.chat, &what)
                }
                Wait::Snapshot { desk } => {
                    let desk = *desk;
                    match self.claude.picture.take() {
                        Some(p) => Some(self.pictured(p, desk)),
                        None if age > Duration::from_secs(8) => {
                            (self.snap, self.shot) = (None, None);
                            Some(error(
                                "Couldn't take a picture: Opentern's window isn't being drawn (minimised, perhaps).",
                            ))
                        }
                        None => None,
                    }
                }
            };
            match result {
                Some(r) => self.tool_answer(w.chat, &w.request, &w.id, r),
                None => keep.push(w),
            }
        }
        // Calls made while answering (a rerun that waits again) go after.
        keep.append(&mut self.claude.waiting);
        self.claude.waiting = keep;
        if !self.claude.waiting.is_empty() {
            let soon = if self.stepping() {
                STEP_EVERY / 2
            } else {
                Duration::from_millis(100)
            };
            self.egui_ctx.request_repaint_after(soon);
        }
    }

    /// A replay is going forward for a tool call.
    pub(super) fn stepping(&self) -> bool {
        self.claude.waiting.iter().any(|w| matches!(w.wait, Wait::Steps { .. }))
    }

    fn stepped(&self, n: usize) -> Value {
        let mut s = self.replay_status();
        s["stepped"] = json!(n);
        pretty(&s)
    }

    /// A study on the active chart by its title (with or without inputs)
    /// or its script's file.
    pub(crate) fn find_study(&self, name: &str) -> Option<u64> {
        let n = name.trim().to_lowercase();
        if n.is_empty() {
            return None;
        }
        let by_file = self
            .scripts
            .iter()
            .find(|r| r.file.to_lowercase() == n)
            .and_then(|r| r.uid);
        by_file.or_else(|| {
            let studies = &self.chart.studies;
            studies
                .iter()
                .find(|s| s.title(true).to_lowercase() == n || s.title(false).to_lowercase() == n)
                .or_else(|| studies.iter().find(|s| s.meta().name.to_lowercase() == n))
                .or_else(|| studies.iter().find(|s| s.title(true).to_lowercase().contains(&n)))
                .map(|s| s.uid)
        })
    }

    /// How many bars fit across the plot at the current zoom.
    pub(crate) fn visible_bars(&self) -> f64 {
        (self.plot_width() / self.chart.view.bar_w) as f64
    }

    /// Average time between bars, for asking for older history.
    fn bar_spacing(&self) -> f64 {
        let b = &self.chart.bars;
        match (self.chart.tf.millis(), b.len()) {
            (Some(ms), _) => ms as f64,
            (None, n) if n > 1 => (b[n - 1].time - b[0].time) as f64 / (n - 1) as f64,
            _ => 86_400_000.0,
        }
    }

    /// What the chart shows now: dates, bar count and price range.
    pub(crate) fn view_note(&self) -> String {
        let bars = &self.chart.bars;
        if bars.is_empty() {
            return "The chart has no bars yet.".into();
        }
        let last = bars.len() - 1;
        let right = self.chart.view.right;
        let left = right - self.visible_bars();
        let i0 = (left.ceil().max(0.0) as usize).min(last);
        let i1 = (right.floor().max(0.0) as usize).min(last);
        if right < 0.0 || left > last as f64 {
            return "No bars are in view (scrolled past the data). Use reset or go_to.".into();
        }
        let (lo, hi) = bars[i0..=i1]
            .iter()
            .fold((f64::MAX, f64::MIN), |(l, h), b| (l.min(b.low), h.max(b.high)));
        let d = self.chart.symbol.precision();
        let scale = match self.chart.panes.first() {
            Some(p) if !p.scale.auto => format!(
                "; price scale fixed at {} to {}",
                crate::format::price(p.scale.lo, d),
                crate::format::price(p.scale.hi, d)
            ),
            _ => "; price scale fits the bars".into(),
        };
        let latest = if i1 == last { " (the latest bar)" } else { "" };
        let older = if i0 == 0 && !self.chart.complete {
            "; older history loads when you pan further back"
        } else {
            ""
        };
        format!(
            "Showing {} bars, {} to {}{latest}; their low {} and high {}{scale}{older}. {} bars loaded in all.",
            i1 - i0 + 1,
            iso(bars[i0].time),
            iso(bars[i1].time),
            crate::format::price(lo, d),
            crate::format::price(hi, d),
            bars.len()
        )
    }

    // ------------------------------------------------------- chart_view

    pub(crate) fn tool_chart_view(&mut self, ctx: (u64, &str, &Value), a: &Value) -> Option<Value> {
        // Going to a date, panning, zooming and back to the latest glide
        // there, as the user's own scroll would.
        let before = (self.chart.view.right, self.chart.view.bar_w);
        let r = self.tool_chart_view_now(ctx, a);
        let after = (self.chart.view.right, self.chart.view.bar_w);
        let moves = matches!(st(a, "action"), "go_to" | "pan" | "zoom" | "reset");
        let ok = r.as_ref().is_some_and(|r| !r["isError"].as_bool().unwrap_or(false));
        if moves && ok && self.agent_anim && after != before {
            self.chart.agent.glide(before, after);
        }
        r
    }

    fn tool_chart_view_now(&mut self, ctx: (u64, &str, &Value), a: &Value) -> Option<Value> {
        Some(match st(a, "action") {
            "chart_type" => {
                let want = norm(st(a, "type"));
                match crate::chart::style::SeriesKind::ALL
                    .into_iter()
                    .find(|k| norm(k.name()) == want || norm(&format!("{k:?}")) == want)
                {
                    Some(k) => {
                        let mut s = self.chart.style.clone();
                        s.kind = k;
                        self.set_chart_style(s);
                        text(format!("The chart shows {} now.", k.name()))
                    }
                    None => error(format!(
                        "No chart type \"{}\". Use one of: {}.",
                        st(a, "type"),
                        crate::chart::style::SeriesKind::ALL.map(|k| k.name()).join(", ")
                    )),
                }
            }
            "go_to" => {
                let Some(from) = a.get("from").and_then(parse_time) else {
                    return Some(error("go_to needs \"from\" (a date like 2024-03-15, or a UTC time)."));
                };
                let to = a.get("to").and_then(parse_time);
                if self.wait_for_history(ctx, from, "chart_view", a).is_some() {
                    return None;
                }
                let bars = &self.chart.bars;
                if bars.is_empty() {
                    return Some(error("The chart has no bars yet."));
                }
                let i0 = bars.partition_point(|b| b.time < from).min(bars.len() - 1);
                let i1 = match to {
                    Some(t) => bars.partition_point(|b| b.time <= t).saturating_sub(1).max(i0),
                    None => (i0 + 60).min(bars.len() - 1),
                };
                let width = self.chart_ui.main_rect.width();
                let width = if width > 50.0 { width } else { 900.0 };
                let span = (i1 - i0 + 1) as f32;
                self.chart.view.bar_w = (width / (span + 6.0)).clamp(0.4, 80.0);
                self.chart.view.right = i1 as f64 + 3.0;
                for p in &mut self.chart.panes {
                    p.scale.auto = true;
                }
                let note = if bars[0].time > from {
                    " (that's as far back as this symbol's history goes)"
                } else {
                    ""
                };
                text(format!(
                    "Showing {} to {}{note}.",
                    iso(bars[i0].time),
                    iso(bars[i1].time)
                ))
            }
            "range" | "date_range" => {
                // ("date_range" is a yes or no for sync: a word here.)
                let want = ["range", "name", "date_range"].map(|k| st(a, k));
                let want = norm(want.into_iter().find(|w| !w.is_empty()).unwrap_or(""));
                let all = &crate::shell::RANGES;
                match all.iter().find(|r| norm(r.label) == want) {
                    Some(r) => {
                        self.show_range(r);
                        text(format!("On the chart: {}.", r.tip))
                    }
                    None => error(format!(
                        "range is one of {}.",
                        all.iter().map(|r| r.label).collect::<Vec<_>>().join(", ")
                    )),
                }
            }
            "view" => text(self.view_note()),
            "pan" => {
                let Some(n) = num(a, "bars").filter(|n| n.is_finite() && *n != 0.0) else {
                    return Some(error(
                        "pan needs \"bars\": how many bars to move (negative = back in time, positive = towards the latest).",
                    ));
                };
                if self.chart.bars.is_empty() {
                    return Some(error("The chart has no bars yet."));
                }
                // Going back past the first bar: load older history first.
                let left = self.chart.view.right + n - self.visible_bars();
                if left < 0.0 {
                    let first = self.chart.bars[0].time;
                    let from = first - (-left * self.bar_spacing()) as i64;
                    if self.wait_for_history(ctx, from, "chart_view", a).is_some() {
                        return None;
                    }
                }
                let last = self.chart.last_index();
                let span = self.visible_bars();
                let max = self.chart.max_right(self.plot_width());
                self.chart.view.right = (self.chart.view.right + n).min(max).max((span * 0.1).min(last));
                text(self.view_note())
            }
            "zoom" => {
                if self.chart.bars.is_empty() {
                    return Some(error("The chart has no bars yet."));
                }
                let width = self.plot_width();
                let span = self.visible_bars();
                let want = match (num(a, "bars"), num(a, "factor")) {
                    (Some(b), _) if b >= 2.0 => b,
                    (_, Some(f)) if f > 0.0 && f.is_finite() => span / f,
                    _ => {
                        return Some(error(
                            "zoom needs \"bars\" (how many bars to show) or \"factor\" (2 = zoom in twice as close, 0.5 = out).",
                        ));
                    }
                };
                // Around the middle of the view, as a pinch would.
                let mid = self.chart.view.right - span / 2.0;
                let bar_w = (width / want as f32).clamp(0.4, 80.0);
                self.chart.view.bar_w = bar_w;
                let span = (width / bar_w) as f64;
                self.chart.view.right = (mid + span / 2.0).min(self.chart.last_index() + span * 0.9);
                text(self.view_note())
            }
            "price_range" => {
                let (lo, hi) = (num(a, "low"), num(a, "high"));
                let Some(p) = self.chart.panes.first_mut() else {
                    return Some(error("The chart has no price pane."));
                };
                match (lo, hi) {
                    (Some(lo), Some(hi)) if lo.is_finite() && hi.is_finite() && hi > lo => {
                        if self.chart.log && lo <= 0.0 {
                            return Some(error("A log scale needs a low above 0."));
                        }
                        p.scale.auto = false;
                        p.scale.lo = lo;
                        p.scale.hi = hi;
                    }
                    (None, None) => p.scale.auto = true,
                    _ => {
                        return Some(error(
                            "price_range needs \"low\" < \"high\" (or neither, to fit the bars again).",
                        ));
                    }
                }
                self.chart.touch();
                text(self.view_note())
            }
            "reset" => {
                self.chart.reset_view();
                text("Back to the latest bars.")
            }
            "scale" => {
                if let Some(v) = flag(a, "log") {
                    self.chart.log = v;
                    if v {
                        self.chart.percent = false;
                    }
                }
                if let Some(v) = flag(a, "percent") {
                    self.chart.percent = v;
                    if v {
                        self.chart.log = false;
                    }
                }
                if let Some(v) = flag(a, "auto")
                    && let Some(p) = self.chart.panes.first_mut()
                {
                    p.scale.auto = v;
                }
                if let Some(v) = flag(a, "invert") {
                    self.chart.invert = v;
                }
                if let Some(v) = flag(a, "price_only") {
                    let mut s = self.chart.style.clone();
                    s.price_only = v;
                    self.set_chart_style(s);
                }
                self.chart.touch();
                text(format!(
                    "Scale: {}{}{}{}.",
                    if self.chart.log {
                        "log"
                    } else if self.chart.percent {
                        "percent"
                    } else {
                        "linear"
                    },
                    if self.chart.panes.first().is_some_and(|p| p.scale.auto) {
                        ", auto"
                    } else {
                        ""
                    },
                    if self.chart.style.price_only {
                        ", price chart only"
                    } else {
                        ""
                    },
                    if self.chart.invert { ", inverted" } else { "" }
                ))
            }
            "layout" => {
                use crate::multi::Grid;
                let n = num(a, "charts").unwrap_or(1.0).round() as usize;
                let named = norm(st(a, "grid"));
                let g = Grid::ALL
                    .into_iter()
                    .find(|g| !named.is_empty() && norm(&format!("{g:?}")) == named)
                    .or_else(|| Grid::ALL.into_iter().find(|g| g.count() == n));
                match g {
                    Some(g) => {
                        self.set_grid(g);
                        text(format!(
                            "{} chart{} in the layout. Tools act on the active chart (number {}).",
                            g.count(),
                            if g.count() == 1 { "" } else { "s" },
                            self.active + 1
                        ))
                    }
                    None => error("Layouts hold 1 to 8 charts."),
                }
            }
            "activate" => {
                let k = num(a, "chart").unwrap_or(1.0).round() as usize;
                if k == 0 || k > self.chart_count() {
                    return Some(error(format!(
                        "There are {} charts; pick 1 to {}.",
                        self.chart_count(),
                        self.chart_count()
                    )));
                }
                self.activate(k - 1);
                text(format!(
                    "Chart {k} ({} {}) is active.",
                    self.chart.symbol.id,
                    self.chart.tf.label()
                ))
            }
            "compare" => {
                use crate::chart::CompareMode;
                let mode = match norm(st(a, "mode")).as_str() {
                    "scale" | "overlay" => CompareMode::Scale,
                    "pane" => CompareMode::Pane,
                    _ => CompareMode::Percent,
                };
                return self.search_then(ctx, st(a, "symbol"), Then::Compare(mode));
            }
            "remove_compare" => {
                let s = st(a, "symbol").to_uppercase();
                match self
                    .chart
                    .compares
                    .iter()
                    .position(|c| c.symbol.id.to_uppercase() == s || c.symbol.ticker().to_uppercase() == s)
                {
                    Some(i) => {
                        self.remove_compare(i);
                        text(format!("Removed {s} from the chart."))
                    }
                    None => error(format!("{s} isn't compared on this chart.")),
                }
            }
            "indicator_template" => {
                let name = st(a, "name");
                let all: Vec<String> = self
                    .store
                    .templates("indicators")
                    .iter()
                    .map(|t| t.name.clone())
                    .collect();
                match all.iter().find(|n| n.eq_ignore_ascii_case(name)) {
                    Some(n) => {
                        let n = n.clone();
                        self.apply_indicator_template(&n);
                        text(format!("Applied the {n} template."))
                    }
                    None if all.is_empty() => error("There are no indicator templates yet."),
                    None => error(format!("Templates: {}.", all.join(", "))),
                }
            }
            other => error(format!(
                "chart_view has no action \"{other}\". Use chart_type, go_to, view, pan, zoom, price_range, reset, scale, layout, activate, compare, remove_compare or indicator_template."
            )),
        })
    }

    // -------------------------------------------------------- indicator

    // --------------------------------------------------------- drawings

    /// A point given as {time | bars_ago, price}; price may be a number or
    /// "open"/"high"/"low"/"close" of the bar at that time.
    pub(super) fn anchor_of(&self, p: &Value) -> Result<Anchor, String> {
        let bars = &self.chart.bars;
        let last = bars.last().ok_or("The chart has no bars yet.")?;
        let t = if let Some(k) = p.get("bars_ago").and_then(Value::as_f64) {
            let k = k.round();
            if k < 0.0 {
                // Ahead of the latest bar.
                last.time.saturating_add((-k * self.bar_spacing()) as i64)
            } else {
                let i = (bars.len() - 1).checked_sub(k as usize);
                let i = i.ok_or_else(|| format!("bars_ago {k} is before the first loaded bar."))?;
                bars[i].time
            }
        } else if p.get("time").is_none() {
            // Only a price (a horizontal line): the latest bar.
            last.time
        } else {
            let t = p
                .get("time")
                .and_then(parse_time)
                .ok_or("A point's \"time\" must be a date, a UTC time or ms since 1970.")?;
            // On a bar: snap to its open time.
            let i = bars.partition_point(|b| b.time <= t);
            if i > 0 && t <= last.time { bars[i - 1].time } else { t }
        };
        let bar = bars.get(bars.partition_point(|b| b.time < t)).filter(|b| b.time == t);
        let price = match p.get("price") {
            Some(Value::String(s)) if bar.is_some() => {
                let b = bar.expect("checked");
                match norm(s).as_str() {
                    "open" => b.open,
                    "high" => b.high,
                    "low" => b.low,
                    "close" => b.close,
                    _ => s.trim().parse().map_err(|_| format!("\"{s}\" isn't a price."))?,
                }
            }
            Some(v) => v
                .as_f64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                .ok_or("A point's price must be a number, or open/high/low/close of its bar.")?,
            None => return Err("Each point needs a \"price\".".into()),
        };
        Ok(Anchor { t, p: price })
    }

    fn drawing_from(&self, d: &Value, id: u64) -> Result<Drawing, String> {
        let want = norm(st(d, "tool"));
        let tool = drawing_tools()
            .find(|t| norm(&format!("{t:?}")) == want)
            .ok_or_else(|| {
                format!(
                    "No drawing tool \"{}\". Use one of: {}.",
                    st(d, "tool"),
                    drawing_tools()
                        .map(|t| snake(&format!("{t:?}")))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?;
        let pts: Vec<Anchor> = d
            .get("points")
            .and_then(Value::as_array)
            .ok_or("Each drawing needs \"points\".")?
            .iter()
            .map(|p| self.anchor_of(p))
            .collect::<Result<_, _>>()?;
        let need = match tool {
            Tool::LongPosition | Tool::ShortPosition => 3,
            Tool::Path | Tool::Brush | Tool::Highlighter => 2,
            t => t.points(),
        };
        let ok = match tool {
            Tool::Path | Tool::Brush | Tool::Highlighter => pts.len() >= need,
            _ => pts.len() == need,
        };
        if !ok {
            let what = match tool {
                Tool::LongPosition | Tool::ShortPosition => {
                    "3 points: entry, then target and stop (both at the time the box ends)".to_string()
                }
                Tool::Path | Tool::Brush | Tool::Highlighter => "2 or more points".to_string(),
                _ => format!("{need} point{}", if need == 1 { "" } else { "s" }),
            };
            return Err(format!("{} takes {what}.", tool.name()));
        }
        let mut style = self
            .draw_styles
            .get(&tool)
            .cloned()
            .unwrap_or_else(|| DrawStyle::for_tool(tool));
        super::more::style_from(tool, d, &mut style)?;
        Ok(Drawing {
            id,
            tool,
            pts,
            style,
            text: st(d, "text").to_string(),
            locked: flag(d, "locked").unwrap_or(false),
            hidden: false,
            visible_on: None,
            group: None,
        })
    }

    pub(crate) fn tool_drawings(&mut self, ctx: (u64, &str, &Value), a: &Value) -> Option<Value> {
        Some(match st(a, "action") {
            "add" => {
                let items: Vec<Value> = match a.get("drawings") {
                    Some(Value::Array(v)) => v.clone(),
                    _ if a.get("tool").is_some() => vec![a.clone()],
                    _ => return Some(error("add needs \"drawings\": a list of {tool, points, …}.")),
                };
                // Points far back need those bars loaded first.
                let earliest = items
                    .iter()
                    .flat_map(|d| d["points"].as_array().cloned().unwrap_or_default())
                    .filter_map(|p| p.get("time").and_then(parse_time))
                    .min()
                    .unwrap_or(i64::MAX);
                if self.wait_for_history(ctx, earliest, "drawings", a).is_some() {
                    return None;
                }
                let mut made = Vec::new();
                let mut id = self.chart.next_drawing_id();
                for (k, d) in items.iter().enumerate() {
                    match self.drawing_from(d, id) {
                        Ok(dr) => {
                            made.push(dr);
                            id += 1;
                        }
                        Err(e) => {
                            return Some(error(format!(
                                "Drawing {} wasn't added (nor any after it in this call): {e}",
                                k + 1
                            )));
                        }
                    }
                }
                self.chart.push_undo();
                let ids: Vec<u64> = made.iter().map(|d| d.id).collect();
                if self.agent_anim {
                    let tag = self.claude.tag(ctx.0);
                    self.chart.agent.add(&tag, ids.iter().copied());
                    self.egui_ctx.request_repaint();
                }
                self.chart.drawings.extend(made);
                self.chart.drawings_changed += 1;
                self.layout.hide_drawings = false;
                pretty(&json!({"added": ids, "note": "The user can undo with Ctrl+Z."}))
            }
            "remove" => {
                let ids = match self.drawing_ids(a) {
                    Ok(v) => v,
                    Err(e) => return Some(error(e)),
                };
                self.chart.push_undo();
                let before = self.chart.drawings.len();
                self.chart.drawings.retain(|d| !ids.contains(&d.id));
                self.chart.drawings_changed += 1;
                if self.chart_ui.draw.all_selected().iter().any(|s| ids.contains(s)) {
                    self.chart_ui.draw.select(None);
                }
                text(format!("Removed {}.", before - self.chart.drawings.len()))
            }
            "clear" => {
                let n = self.chart.drawings.len();
                self.chart.push_undo();
                self.chart.drawings.clear();
                self.chart.drawings_changed += 1;
                self.chart_ui.draw.select(None);
                text(format!(
                    "Removed all {n} drawings on this symbol (Ctrl+Z brings them back)."
                ))
            }
            _ => {
                let list: Vec<Value> = self
                    .chart
                    .drawings
                    .iter()
                    .map(|d| {
                        json!({
                            "id": d.id,
                            "tool": snake(&format!("{:?}", d.tool)),
                            "points": d.pts.iter().map(|p| json!({"time": iso(p.t), "price": p.p})).collect::<Vec<_>>(),
                            "text": d.text,
                            "hidden": d.hidden,
                            "on_this_interval": d.shows_on(self.chart.tf),
                            "locked": d.locked,
                            "group": d.group.as_ref().map(|g| json!({"id": g.id, "name": g.name})),
                            "style": super::more::style_json(d),
                        })
                    })
                    .collect();
                pretty(&json!({"symbol": self.chart.symbol.id, "drawings": list}))
            }
        })
    }

    /// Those of `ids` with a point or a side in view, left to right.
    pub(super) fn drawings_in_view(&self, ids: &[u64]) -> Vec<u64> {
        let right = self.chart.view.right;
        let left = right - self.visible_bars();
        let mut out: Vec<(f64, u64)> = self
            .chart
            .drawings
            .iter()
            .filter(|d| ids.contains(&d.id) && !d.hidden && d.shows_on(self.chart.tf))
            // One it only just added, and never got to draw, just goes.
            .filter(|d| !self.chart.agent.waits(d.id))
            .filter_map(|d| {
                let at = d.pts.iter().filter_map(|p| self.chart.crosshair_index(p.t));
                let (lo, hi) = at.fold((f64::MAX, f64::MIN), |(l, h), i| (l.min(i), h.max(i)));
                (lo <= right && hi >= left).then_some((lo, d.id))
            })
            .collect();
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.into_iter().map(|(_, id)| id).collect()
    }

    // ----------------------------------------------------------- replay

    fn replay_status(&self) -> Value {
        let c = &self.chart;
        let Some(r) = c.replay.as_ref().filter(|r| r.now.is_some()) else {
            return json!({"replaying": false});
        };
        let b = c.bars.last();
        json!({
            "replaying": true,
            "playing": r.playing,
            "speed": crate::chart::replay::SPEEDS[r.speed.min(5)].1,
            "bars_left": r.left(),
            "all_charts_together": c.replay_ui.sync == Some(true),
            "current_bar": b.map(|b| json!({
                "time": iso(b.time), "open": b.open, "high": b.high, "low": b.low, "close": b.close, "volume": b.volume,
            })),
        })
    }

    pub(crate) fn tool_replay(&mut self, ctx: (u64, &str, &Value), a: &Value) -> Option<Value> {
        Some(match st(a, "action") {
            "start" => {
                let Some(t) = a.get("time").and_then(parse_time) else {
                    return Some(error("start needs \"time\": the last bar to show before stepping."));
                };
                if self.chart.replaying() {
                    self.chart.exit_replay();
                }
                if self.wait_for_history(ctx, t, "replay", a).is_some() {
                    return None;
                }
                let bars = &self.chart.bars;
                if bars.is_empty() {
                    return Some(error("The chart has no bars yet."));
                }
                let i = bars.partition_point(|b| b.time <= t).saturating_sub(1);
                if i + 1 >= bars.len() {
                    return Some(error("That's the latest bar; start earlier."));
                }
                self.chart.replay_from(i);
                pretty(&self.replay_status())
            }
            "step" => {
                if !self.chart.replaying() {
                    return Some(error("Start a replay first."));
                }
                let n = num(a, "bars").unwrap_or(1.0).clamp(1.0, 1000.0) as usize;
                if self.agent_anim && n > 1 {
                    let (chat, request, id) = ctx;
                    self.claude.waiting.push(Waiting {
                        chat,
                        request: request.to_string(),
                        id: id.clone(),
                        wait: Wait::Steps {
                            left: n,
                            each: n.div_ceil(STEP_MOVES),
                            done: 0,
                            last: None,
                        },
                        since: Instant::now(),
                    });
                    self.egui_ctx.request_repaint();
                    return None;
                }
                let mut stepped = 0;
                while stepped < n && self.chart.replay_step() {
                    stepped += 1;
                }
                self.stepped(stepped)
            }
            "back" => {
                let n = num(a, "bars").unwrap_or(1.0).clamp(1.0, 1000.0) as usize;
                if !self.chart.replaying() {
                    return Some(error("Start a replay first."));
                }
                for _ in 0..n {
                    if !self.chart.replay_back() {
                        break;
                    }
                }
                pretty(&self.replay_status())
            }
            "play" | "pause" => {
                let play = st(a, "action") == "play";
                let speed = st(a, "speed").to_string();
                let Some(r) = self.chart.replay.as_mut().filter(|r| !r.selecting) else {
                    return Some(error("Start a replay first."));
                };
                r.playing = play;
                if let Some(k) = crate::chart::replay::speed_named(&speed) {
                    r.speed = k;
                }
                self.egui_ctx.request_repaint();
                pretty(&self.replay_status())
            }
            "stop" => {
                self.chart.exit_replay();
                text("Replay over; the chart is live again.")
            }
            _ => pretty(&self.replay_status()),
        })
    }

    // --------------------------------------------------------- snapshot

    pub(crate) fn tool_snapshot(&mut self, (chat, request, id): (u64, &str, &Value), a: &Value) -> Option<Value> {
        use crate::snapshot::Snap;
        // For the user, as the camera button's menu does: a file in the
        // snapshots folder (they get a notification) or the clipboard.
        let kind = match norm(st(a, "to")).as_str() {
            "" | "agent" | "me" => Snap::Agent,
            "file" | "folder" | "download" | "save" => Snap::Save,
            "clipboard" | "copy" => Snap::Copy,
            o => {
                return Some(error(format!(
                    "to is file or clipboard, not \"{o}\" (none: a picture for you)."
                )));
            }
        };
        let desk = match norm(st(a, "of")).as_str() {
            "" | "charts" | "chart" => false,
            "desk" | "window" | "screen" | "app" | "all" => true,
            o => return Some(error(format!("of is charts or desk, not \"{o}\"."))),
        };
        // The agent looks at the window: all of it has to be there.
        self.cursor.finish();
        if crate::app::headless() && !cfg!(test) && std::env::var_os("OPENTERN_CLAUDE").is_none() {
            return Some(error("There's no window to take a picture of."));
        }
        if self
            .claude
            .waiting
            .iter()
            .any(|w| matches!(w.wait, Wait::Snapshot { .. }))
        {
            return Some(error("Another picture is being taken. Call it again in a moment."));
        }
        self.claude.picture = None;
        if desk {
            self.snapshot_desk(kind);
        } else {
            self.snapshot_charts(kind);
        }
        self.claude.waiting.push(Waiting {
            chat,
            request: request.to_string(),
            id: id.clone(),
            wait: Wait::Snapshot { desk },
            since: Instant::now(),
        });
        None
    }

    /// The answer to a picture that was asked for: what's in it, and whether
    /// the user sees that too.
    fn pictured(&self, p: crate::snapshot::Taken, desk: bool) -> Value {
        use crate::snapshot::Taken;
        let on = self.desks.now().title();
        let what = if desk {
            format!("the desk \"{on}\" as the user sees it now")
        } else {
            let one = |c: &crate::chart::Chart| match c.symbol.ticker() {
                "" => "a blank chart".to_string(),
                _ => format!("{} {}", c.symbol.id, c.tf.label()),
            };
            let shown = match self.active_in_window() {
                true => 1,
                false => self.grid_count(),
            };
            let others = self.slots.iter().take(shown).flatten().filter(|_| shown > 1);
            let all: Vec<String> = std::iter::once(one(&self.chart))
                .chain(others.map(|s| one(&s.chart)))
                .collect();
            let seen = match self.covered(crate::desk::Piece::Charts) {
                Some(why) => format!(". The user can't see it now: {why}"),
                None => String::new(),
            };
            let many = if all.len() > 1 { "the charts" } else { "the chart" };
            format!("{many} on the desk \"{on}\": {}{seen}", all.join(", "))
        };
        match p {
            Taken::Png(png) => json!({"content": [
                {"type": "image", "data": png, "mimeType": "image/png"},
                {"type": "text", "text": format!("This is {what}.")},
            ]}),
            Taken::Saved(path) => text(format!("Saved a picture of {what}. It's {}.", path.display())),
            Taken::Copied => text(format!("Copied a picture to the clipboard: {what}.")),
            Taken::Failed(e) => error(format!("Couldn't take the picture: {e}")),
        }
    }

    // -------------------------------------------------------- watchlist

    pub(super) fn list_index(&self, name: &str) -> Option<usize> {
        if name.is_empty() {
            return Some(self.active_list);
        }
        self.watchlists
            .iter()
            .position(|w| w.name.eq_ignore_ascii_case(name))
            .or_else(|| self.watchlists.iter().position(|w| norm(&w.name) == norm(name)))
    }

    /// The symbol a call names, found among the watchlists' when it leaves
    /// the exchange out; the chart's when it names none.
    fn symbol_named(&self, s: &str) -> String {
        if s.is_empty() || self.chart.symbol.ticker().eq_ignore_ascii_case(s) {
            return self.chart.symbol.id.clone();
        }
        let up = s.to_uppercase();
        if up.contains(':') {
            return up;
        }
        let known: Vec<opentern_core::Symbol> = self.watchlists.iter().flat_map(|w| w.symbols()).collect();
        opentern_data::expr::resolve(&up, &known)
    }

    /// The symbols whose prices a call reads, on screen or not.
    pub(crate) fn tool_quotes(&self, tool: &str, a: &Value) -> Vec<opentern_core::Symbol> {
        match (tool, st(a, "action")) {
            ("watchlist", "show") => self
                .list_index(st(a, "name"))
                .map(|k| self.watchlists[k].symbols())
                .unwrap_or_default(),
            ("watchlist", "list") => {
                let mut all = self.watchlists[self.active_list].symbols();
                all.extend(self.flags.iter().map(|f| f.symbol.clone()));
                all
            }
            ("paper_trading", "order" | "close") => {
                vec![opentern_core::Symbol::bare(&self.symbol_named(st(a, "symbol")))]
            }
            ("custom_index", "get") => self.index_named(st(a, "name")).map(|d| d.members).unwrap_or_default(),
            ("custom_index", "compare" | "list") => {
                let members = self.indices.defs.iter().flat_map(|d| d.members.iter().cloned());
                members.collect()
            }
            _ => Vec::new(),
        }
    }

    fn watchlist_json(&self, k: usize) -> Value {
        use crate::watchlists::Item;
        let w = &self.watchlists[k];
        let items: Vec<Value> = w
            .items
            .iter()
            .map(|i| match i {
                Item::Section { section, .. } => json!({"section": section}),
                Item::Symbol(s) => {
                    let q = self.quote(&s.id);
                    json!({
                        "symbol": s.id,
                        "last": q.map(|q| q.0),
                        "change_pct": q.filter(|q| q.1 != 0.0).map(|q| ((q.0 / q.1 - 1.0) * 10_000.0).round() / 100.0),
                    })
                }
            })
            .collect();
        json!({"name": w.name, "active": k == self.active_list, "items": items})
    }

    pub(crate) fn tool_watchlist(&mut self, ctx: (u64, &str, &Value), a: &Value) -> Option<Value> {
        use crate::watchlists::{Item, Watchlist};
        let name = st(a, "name");
        Some(match st(a, "action") {
            "list" => pretty(&json!({
                "lists": self.watchlists.iter().enumerate().map(|(k, w)| json!({
                    "name": w.name, "symbols": w.symbols().len(), "active": k == self.active_list,
                })).collect::<Vec<_>>(),
                "open": self.watchlist_json(self.active_list),
                "flags": self.flags_json(),
            })),
            "show" => match self.list_index(name) {
                Some(k) => pretty(&self.watchlist_json(k)),
                None => error(format!("No watchlist called \"{name}\".")),
            },
            "create" => {
                if name.is_empty() {
                    return Some(error("create needs a \"name\"."));
                }
                let id = self.watchlists.iter().map(|w| w.id).max().unwrap_or(0) + 1;
                self.watchlists.push(Watchlist {
                    id,
                    name: name.to_string(),
                    items: Vec::new(),
                });
                self.active_list = self.watchlists.len() - 1;
                self.show_flagged(None);
                self.save_watchlists();
                if list(a, "symbols").is_empty() {
                    text(format!("Made the watchlist {name}; it's open."))
                } else {
                    return self.watch_add(ctx, a, id);
                }
            }
            "switch" => match self.list_index(name) {
                Some(k) => {
                    self.active_list = k;
                    self.show_flagged(None);
                    self.save_watchlists();
                    text(format!("{} is open.", self.watchlists[k].name))
                }
                None if let Some(f) = flag_named(name) => {
                    if self.flagged(f).is_empty() {
                        return Some(error(format!("Nothing is flagged {}.", f.name().to_lowercase())));
                    }
                    self.show_flagged(Some(f));
                    text(format!("{} is open.", f.list_name()))
                }
                None => error(format!("No watchlist called \"{name}\".")),
            },
            "rename" => {
                let new = st(a, "new_name");
                match self.list_index(name) {
                    Some(k) if !new.is_empty() => {
                        self.watchlists[k].name = new.to_string();
                        self.save_watchlists();
                        text(format!("Renamed it {new}."))
                    }
                    Some(_) => error("rename needs \"new_name\"."),
                    None => error(format!("No watchlist called \"{name}\".")),
                }
            }
            "delete" => match self.list_index(name) {
                _ if self.watchlists.len() <= 1 => error("That's the only watchlist; it can't go."),
                Some(k) if !name.is_empty() => {
                    let gone = self.watchlists.remove(k).name;
                    // The list that was open stays open.
                    if k < self.active_list {
                        self.active_list -= 1;
                    }
                    self.active_list = self.active_list.min(self.watchlists.len() - 1);
                    self.save_watchlists();
                    text(format!("Deleted {gone}."))
                }
                _ => error("delete needs the list's \"name\"."),
            },
            "add" => {
                let Some(k) = self.list_index(name) else {
                    return Some(error(format!("No watchlist called \"{name}\".")));
                };
                let id = self.watchlists[k].id;
                return self.watch_add(ctx, a, id);
            }
            "remove" => {
                let Some(k) = self.list_index(name) else {
                    return Some(error(format!("No watchlist called \"{name}\".")));
                };
                let gone = self.watch_matches(k, a);
                let w = &mut self.watchlists[k];
                let before = w.items.len();
                w.items
                    .retain(|i| !matches!(i, Item::Symbol(s) if gone.contains(&s.id)));
                let n = before - w.items.len();
                self.save_watchlists();
                text(format!("Removed {n} symbol{}.", if n == 1 { "" } else { "s" }))
            }
            "add_section" => {
                let Some(k) = self.list_index(st(a, "list")) else {
                    return Some(error(format!("No watchlist called \"{}\".", st(a, "list"))));
                };
                if name.is_empty() {
                    return Some(error("add_section needs the section's \"name\"."));
                }
                self.watchlists[k].items.push(Item::Section {
                    section: name.to_string(),
                    collapsed: false,
                });
                self.save_watchlists();
                text(format!("Added the section {name}; symbols added next go under it."))
            }
            "flag" => self.watch_flag(ctx.0, a),
            other => error(format!(
                "watchlist has no action \"{other}\". Use list, show, create, switch, rename, delete, add, remove, add_section or flag."
            )),
        })
    }

    fn flags_json(&self) -> Value {
        use crate::watchlists::Flag;
        let mut o = serde_json::Map::new();
        for f in Flag::ALL {
            let ids: Vec<String> = self.flagged(f).into_iter().map(|s| s.id).collect();
            if !ids.is_empty() {
                o.insert(f.name().to_lowercase(), json!(ids));
            }
        }
        Value::Object(o)
    }

    /// A symbol the app has in front of it: in a watchlist, flagged, in the
    /// screener's table or on a chart.
    pub(super) fn known_symbol(&self, name: &str) -> Option<opentern_core::Symbol> {
        let charts = self.slots.iter().flatten().map(|s| &s.chart);
        let charts = std::iter::once(&self.chart).chain(charts).map(|c| c.symbol.clone());
        let lists = self.watchlists.iter().flat_map(|w| w.symbols());
        let flags = self.flags.iter().map(|f| f.symbol.clone());
        let all: Vec<_> = charts
            .chain(lists)
            .chain(flags)
            .chain(self.screener.symbols())
            .collect();
        let by_id = all.iter().find(|s| s.id.eq_ignore_ascii_case(name));
        by_id
            .or_else(|| all.iter().find(|s| s.ticker().eq_ignore_ascii_case(name)))
            .cloned()
    }

    /// Flags symbols, or takes their flags off.
    fn watch_flag(&mut self, chat: u64, a: &Value) -> Value {
        use super::cursor::{Spot, Step};
        let (names, color) = (list(a, "symbols"), st(a, "color"));
        if names.is_empty() {
            return error("flag needs \"symbols\", e.g. [\"BTCUSDT\"].");
        }
        let flag = match norm(color).as_str() {
            "none" | "off" | "remove" => None,
            _ => match flag_named(color) {
                Some(f) => Some(f),
                None => {
                    return error("color is red, blue, green, orange, purple, cyan, pink, or none to take flags off.");
                }
            },
        };
        let (mut done, mut missed, mut steps) = (Vec::new(), Vec::new(), Vec::new());
        for n in names {
            let Some(s) = self.known_symbol(&n) else {
                missed.push(n);
                continue;
            };
            if self.flag_of(&s.id) != flag {
                self.set_flag(&s, flag);
                if flag.is_some() && steps.len() < WATCH_SHOWN {
                    steps.push(Step::add(Spot::flag(&s.id)));
                }
            }
            done.push(s.id);
        }
        if self.agent_anim && self.widget_shows(crate::shell::Widget::Watchlist) {
            self.agent_steps(chat, steps);
        }
        let missed = match missed.is_empty() {
            true => String::new(),
            false => format!(
                " Not known here (add them to a watchlist first): {}.",
                missed.join(", ")
            ),
        };
        if done.is_empty() {
            return error(format!("Nothing was flagged.{missed}"));
        }
        let how = flag.map_or("Not flagged any more".to_string(), |f| {
            format!("Flagged {}", f.name().to_lowercase())
        });
        text(format!("{how}: {}.{missed}", done.join(", ")))
    }

    /// The ids in list `k` a `remove` call names.
    pub(super) fn watch_matches(&self, k: usize, a: &Value) -> Vec<String> {
        let gone: Vec<String> = list(a, "symbols").iter().map(|s| s.to_uppercase()).collect();
        let named = |s: &opentern_core::Symbol| {
            gone.contains(&s.id.to_uppercase()) || gone.contains(&s.ticker().to_uppercase())
        };
        let symbols = self.watchlists[k].symbols();
        symbols.iter().filter(|s| named(s)).map(|s| s.id.clone()).collect()
    }

    /// Looks up each symbol and adds the matches to watchlist `list`.
    fn watch_add(&mut self, (chat, request, id): (u64, &str, &Value), a: &Value, list_id: i64) -> Option<Value> {
        let symbols = list(a, "symbols");
        if symbols.is_empty() {
            return Some(error("add needs \"symbols\", e.g. [\"BTCUSDT\", \"NASDAQ:AAPL\"]."));
        }
        self.claude.batch_seq += 1;
        let b = self.claude.batch_seq;
        self.claude.batches.insert(
            b,
            Batch {
                chat,
                request: request.to_string(),
                id: id.clone(),
                left: symbols.len(),
                added: Vec::new(),
                missed: Vec::new(),
                index: None,
            },
        );
        for s in symbols {
            self.search_then(
                (chat, request, id),
                &s,
                Then::Watch {
                    batch: b,
                    list: list_id,
                },
            );
        }
        None
    }

    /// One watchlist lookup came back.
    pub(crate) fn watch_found(&mut self, batch: u64, list_id: i64, query: &str, found: Option<opentern_core::Symbol>) {
        use crate::watchlists::Item;
        let Some(b) = self.claude.batches.get_mut(&batch) else {
            return;
        };
        b.left = b.left.saturating_sub(1);
        let (chat, nth) = (b.chat, b.added.len());
        let mut new = None;
        match found {
            Some(s) => {
                b.added.push(s.id.clone());
                if let Some(w) = self.watchlists.iter_mut().find(|w| w.id == list_id)
                    && !w.items.iter().any(|i| matches!(i, Item::Symbol(x) if x.id == s.id))
                {
                    new = Some(s.id.clone());
                    w.items.push(Item::Symbol(s));
                }
            }
            None => b.missed.push(query.to_string()),
        }
        let left = b.left;
        // The agent's cursor puts the first ones in, on the list on screen.
        if let Some(id) = new
            && self.agent_anim
            && nth < WATCH_SHOWN
            && let Some(k) = self.watchlists.iter().position(|w| w.id == list_id)
            && self.agent_sees_list(k)
        {
            use super::cursor::{Spot, Step};
            self.agent_steps(chat, vec![Step::add(Spot::watch(&id))]);
        }
        if left > 0 {
            return;
        }
        let Some(b) = self.claude.batches.remove(&batch) else {
            return;
        };
        self.save_watchlists();
        let name = self
            .watchlists
            .iter()
            .find(|w| w.id == list_id)
            .map(|w| w.name.clone())
            .unwrap_or_default();
        let mut msg = format!("Added to {name}: {}.", b.added.join(", "));
        if b.added.is_empty() {
            msg = format!("Nothing was added to {name}.");
        }
        if !b.missed.is_empty() {
            msg.push_str(&format!(" No match for: {}.", b.missed.join(", ")));
        }
        let result = if b.added.is_empty() { error(msg) } else { text(msg) };
        self.tool_answer(b.chat, &b.request, &b.id, result);
    }

    // --------------------------------------------------------- screener

    pub(crate) fn screener_results(&self, top: usize) -> Value {
        use crate::screener::Field;
        let sc = &self.screener;
        let setup = &sc.setup;
        let members = || sc.rows.iter().filter(|r| !r.whole);
        let mut rows: Vec<&crate::screener::Row> = members().filter(|r| r.passes(&setup.filters)).collect();
        rows.sort_by(|a, b| {
            b.get(Field::Change)
                .partial_cmp(&a.get(Field::Change))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let row = |r: &crate::screener::Row| {
            let mut o = serde_json::Map::new();
            o.insert("symbol".into(), json!(r.symbol.id));
            for f in Field::all(&setup.scripts) {
                let v = r.get(f);
                if v.is_finite() {
                    o.insert(f.key(), json!(crate::format::sound(v)));
                }
            }
            Value::Object(o)
        };
        let out: Vec<Value> = rows.iter().take(top).map(|r| row(r)).collect();
        let errors: Vec<Value> = sc
            .rows
            .iter()
            .filter_map(|r| r.error.as_ref().map(|e| json!({"symbol": r.symbol.id, "error": e})))
            .collect();
        let mut v = json!({
            "status": sc.status,
            "universe": self.universe_name(),
            "timeframe": setup.tf,
            "symbols": members().count(),
            "passing_filters": rows.len(),
            "rows": out,
            "errors": errors,
            "fields": "change, perf_week, perf_month, sma50, sma200 and atr are percentages; rsi is RSI(14); script, script_2, … are the script columns",
            "scripts": Field::all(&setup.scripts).into_iter().filter_map(|f| match f {
                Field::Script(i) => Some(json!({"column": f.key(), "name": self.screen_col_name(i as usize)})),
                _ => None,
            }).collect::<Vec<_>>(),
        });
        // A custom index's own figures, beside its members'.
        if let Some(r) = sc.whole() {
            v["index"] = row(r);
            let moved = |up: bool| {
                let by = members().map(|r| r.get(Field::Change));
                by.filter(|c| if up { *c > 0.0 } else { *c < 0.0 }).count()
            };
            v["members_up"] = json!(moved(true));
            v["members_down"] = json!(moved(false));
        }
        pretty(&v)
    }

    /// A screener column by the agent's name for it (`rsi`, `script_2`), or
    /// the one it has in the table.
    fn screen_field(&self, name: &str) -> Result<crate::screener::Field, String> {
        use crate::screener::Field;
        let fields = Field::all(&self.screener.setup.scripts);
        let want = norm(name);
        let found = fields.iter().copied().find(|x| {
            norm(&x.key()) == want
                || norm(x.name()) == want && !matches!(x, Field::Script(_))
                || matches!(x, Field::Script(i) if norm(&self.screen_col_name(*i as usize)) == want)
        });
        found.ok_or_else(|| {
            format!(
                "No screener field \"{name}\". Fields: {}.",
                fields.iter().map(|x| x.key()).collect::<Vec<_>>().join(", ")
            )
        })
    }

    /// The columns kept out of the table after a call's `columns`, `hide`
    /// and `show`, if it has any.
    pub(super) fn screen_hidden(&self, a: &Value) -> Result<Option<Vec<crate::screener::Field>>, String> {
        use crate::screener::Field;
        if ["columns", "hide", "show"]
            .iter()
            .all(|k| a.get(k).is_none_or(Value::is_null))
        {
            return Ok(None);
        }
        let all = Field::all(&self.screener.setup.scripts);
        let named = |k: &str| -> Result<Vec<Field>, String> {
            let mut out = Vec::new();
            for n in list(a, k) {
                match norm(&n).as_str() {
                    // The symbol's own column always shows.
                    "symbol" => {}
                    "all" => out.extend(&all),
                    "scripts" | "indicators" => out.extend(all.iter().filter(|f| matches!(f, Field::Script(_)))),
                    _ => out.push(self.screen_field(&n)?),
                }
            }
            Ok(out)
        };
        let mut hidden = self.screener.setup.hidden.clone();
        if a.get("columns").is_some_and(|v| !v.is_null()) {
            let keep = named("columns")?;
            hidden = all.iter().copied().filter(|f| !keep.contains(f)).collect();
        }
        for f in named("hide")? {
            if !hidden.contains(&f) {
                hidden.push(f);
            }
        }
        let back = named("show")?;
        hidden.retain(|f| !back.contains(f));
        Ok(Some(hidden))
    }

    pub(crate) fn tool_screener(&mut self, (chat, request, id): (u64, &str, &Value), a: &Value) -> Option<Value> {
        use crate::screener::{Field, Filter, Op, ScreenScript, ScriptCol};
        self.poll_screener();
        let action = st(a, "action");
        if matches!(action, "set" | "run") {
            let u = st(a, "universe");
            if !u.is_empty() {
                match self.screen_universe_named(u) {
                    Ok(u) => self.screener.setup.universe = u,
                    Err(e) => return Some(error(e)),
                }
            }
            let tf = st(a, "timeframe");
            if !tf.is_empty() {
                match opentern_core::Timeframe::parse(tf) {
                    Some(t) => self.screener.setup.tf = t.label(),
                    None => return Some(error(format!("\"{tf}\" isn't a timeframe."))),
                }
            }
            // Script columns: `scripts` (a list) or `script` (one; null clears).
            let cols: Option<Vec<Value>> = match (a.get("scripts"), a.get("script")) {
                (Some(Value::Array(v)), _) => Some(v.clone()),
                (_, Some(Value::Null)) => Some(Vec::new()),
                (_, Some(v)) => Some(vec![v.clone()]),
                _ => None,
            };
            if let Some(cols) = cols {
                let mut out = Vec::new();
                for c in cols.iter().take(crate::screener::MAX_SCRIPTS) {
                    let plot = num(c, "plot").unwrap_or(0.0) as usize;
                    let b = st(c, "builtin");
                    let f = st(c, "file");
                    let script = if !f.is_empty() {
                        ScreenScript::Pine(f.to_string(), plot)
                    } else if !b.is_empty() {
                        let all = opentern_series::builtins::all();
                        match opentern_series::builtins::by_id(&b.to_lowercase())
                            .or_else(|| all.iter().find(|m| norm(m.name) == norm(b) || norm(m.short) == norm(b)))
                        {
                            Some(m) => ScreenScript::Builtin(m.id.to_string(), plot),
                            None => return Some(error(format!("There's no built-in called \"{b}\"."))),
                        }
                    } else {
                        return Some(error("Each script needs a \"builtin\" or a \"file\"."));
                    };
                    let inputs = c.get("inputs").and_then(Value::as_object).map(|o| {
                        let mut ins = opentern_series::study::Inputs::default();
                        for (k, v) in o {
                            let val = match v {
                                Value::Bool(b) => opentern_series::study::Value::Bool(*b),
                                Value::Number(n) if n.is_i64() => {
                                    opentern_series::study::Value::Int(n.as_i64().unwrap_or(0))
                                }
                                Value::Number(n) => opentern_series::study::Value::Float(n.as_f64().unwrap_or(0.0)),
                                Value::String(t) => opentern_series::study::Value::Text(t.clone()),
                                _ => continue,
                            };
                            ins.set(k, val);
                        }
                        ins
                    });
                    out.push(ScriptCol { script, inputs });
                }
                let n = out.len();
                self.screener.setup.scripts = out;
                let gone = |f: &Field| matches!(f, Field::Script(i) if *i as usize >= n);
                let setup = &mut self.screener.setup;
                setup
                    .filters
                    .retain(|f| !gone(&f.field) && !f.against.as_ref().is_some_and(gone));
                setup.hidden.retain(|f| !gone(f));
                self.screener.editing = None;
            }
            match self.screen_hidden(a) {
                Ok(Some(h)) => self.screener.setup.hidden = h,
                Ok(None) => {}
                Err(e) => return Some(error(e)),
            }
            if let Some(fs) = a.get("filters").and_then(Value::as_array) {
                let mut out = Vec::new();
                for f in fs {
                    let field = match self.screen_field(st(f, "field")) {
                        Ok(x) => x,
                        Err(e) => return Some(error(e)),
                    };
                    let op = match norm(st(f, "op")).as_str() {
                        "below" | "lt" | "lessthan" => Op::Below,
                        "crossedabove" | "crossesabove" | "crossabove" | "crossedup" | "crossup" => Op::CrossedAbove,
                        "crossedbelow" | "crossesbelow" | "crossbelow" | "crosseddown" | "crossdown" => {
                            Op::CrossedBelow
                        }
                        "above" | "gt" | "greaterthan" | "" => Op::Above,
                        other => {
                            return Some(error(format!(
                                "No filter op \"{other}\". Ops: above, below, crossed_above, crossed_below."
                            )));
                        }
                    };
                    let against = match st(f, "against") {
                        "" => None,
                        a => match self.screen_field(a) {
                            Ok(x) => Some(x),
                            Err(e) => return Some(error(e)),
                        },
                    };
                    let value = num(f, "value");
                    if value.is_none() && against.is_none() {
                        return Some(error("Each filter needs a numeric \"value\" or an \"against\" field."));
                    }
                    out.push(Filter {
                        field,
                        op,
                        value: value.unwrap_or(0.0),
                        against,
                        within: (num(f, "within").unwrap_or(1.0) as u32).clamp(1, crate::screener::MAX_WITHIN),
                        closed: flag(f, "closed").unwrap_or(false),
                    });
                }
                self.screener.setup.filters = out;
            }
            if let Some(on) = flag(a, "live") {
                self.screener.setup.live = on;
            }
            self.save_screener();
        }
        Some(match action {
            "run" => {
                if self.universe(&self.screener.setup.universe).is_none() {
                    return Some(error(format!("Nothing to screen. {}", self.universes_there())));
                }
                self.run_screener();
                self.agent_opens(chat, Piece::Tab(Tab::Screener));
                if !self.screener.busy() {
                    return Some(self.screener_results(50));
                }
                self.claude.waiting.push(Waiting {
                    chat,
                    request: request.to_string(),
                    id: id.clone(),
                    wait: Wait::Screener,
                    since: Instant::now(),
                });
                return None;
            }
            "to_watchlist" => self.tool_screen_list(chat, a),
            "results" => self.screener_results(num(a, "top").unwrap_or(50.0) as usize),
            _ => {
                let s = &self.screener.setup;
                pretty(&json!({
                    "universe": self.universe_name(),
                    "timeframe": s.tf,
                    "live": s.live,
                    "filters": s.filters.iter().map(|f| {
                        let mut o = json!({"field": f.field.key(), "op": f.op.key()});
                        match f.against {
                            Some(a) => o["against"] = json!(a.key()),
                            None => o["value"] = json!(f.value),
                        }
                        if f.op.crosses() {
                            o["within"] = json!(f.within);
                        }
                        if f.closed {
                            o["closed"] = json!(true);
                        }
                        o
                    }).collect::<Vec<_>>(),
                    "scripts": s.scripts.iter().enumerate().filter(|(_, c)| c.script != ScreenScript::None).map(|(i, c)| {
                        let mut o = match &c.script {
                            ScreenScript::Builtin(id, p) => json!({"builtin": id, "plot": p}),
                            ScreenScript::Pine(f, p) => json!({"file": f, "plot": p}),
                            ScreenScript::None => json!({}),
                        };
                        o["column"] = json!(Field::Script(i as u8).key());
                        o["name"] = json!(self.screen_col_name(i));
                        if let Some(ins) = &c.inputs {
                            o["inputs"] = serde_json::to_value(&ins.values).unwrap_or(Value::Null);
                        }
                        o
                    }).collect::<Vec<_>>(),
                    "watchlists": self.watchlists.iter().map(|w| w.name.clone()).collect::<Vec<_>>(),
                    "custom_indices": self.indices.defs.iter().map(|d| d.name.clone()).collect::<Vec<_>>(),
                    "fields": Field::all(&s.scripts).iter().map(|x| x.key()).collect::<Vec<_>>(),
                    "hidden_columns": s.hidden.iter().map(|x| x.key()).collect::<Vec<_>>(),
                }))
            }
        })
    }

    // ------------------------------------------------ strategy_settings

    pub(crate) fn tool_strategy_settings(&mut self, a: &Value) -> Value {
        let f = st(a, "file");
        let run = self
            .scripts
            .iter()
            .find(|r| !f.is_empty() && (r.file == f || r.file.ends_with(f)))
            .or_else(|| {
                let uid = self.strategies.current().map(|r| r.uid);
                self.scripts.iter().find(|r| r.uid.is_some() && r.uid == uid)
            });
        let Some(run) = run else {
            return error("There's no strategy on the chart. Add a strategy script first.");
        };
        let (file, props, uid) = (run.file.clone(), run.props.clone(), run.uid);
        if let Some(r) = a.get("range").and_then(Value::as_str) {
            use crate::chart::range::TestRange;
            let range = match r.trim() {
                "chart" | "" => None,
                r => match TestRange::parse(r) {
                    Some(r) => Some(r),
                    None => {
                        return error(
                            "range is chart, 3m, 1y, 5y, all, or two dates like 2025-01-01..2025-12-31 (both included).",
                        );
                    }
                },
            };
            let Some(uid) = uid.filter(|_| run.kind == "strategy") else {
                return error("That script isn't a strategy on the chart.");
            };
            self.chart.set_range(uid, range);
        }
        if flag(a, "reset") == Some(true) {
            self.set_strategy_overrides(&file, json!({}));
        } else if let Some(set) = a.get("set").and_then(Value::as_object) {
            let mut over = self.strategy_overrides(&file);
            for (k, v) in set {
                over[k] = v.clone();
            }
            self.set_strategy_overrides(&file, over);
        }
        let over = self.strategy_overrides(&file);
        let p = opentern_engine::Props::from_json(
            &opentern_engine::merge_json(&props, &over),
            self.chart.symbol.tick_size,
            crate::pine_host::min_qty_of(&self.chart.symbol),
        );
        pretty(&json!({
            "file": file,
            "settings": p.to_json(),
            "changed_from_script": over,
            "dates": uid.map(|u| self.range_json(u)),
            "note": "Changing settings reruns the strategy; call strategy_report for the new results.",
        }))
    }

    // ----------------------------------------------------- strategy_lab

    pub(crate) fn tool_strategy_lab(&mut self, (chat, request, id): (u64, &str, &Value), a: &Value) -> Option<Value> {
        let action = st(a, "action");
        if matches!(action, "set" | "run")
            && let Err(e) = self.lab_configure(a)
        {
            return Some(error(e));
        }
        Some(match action {
            "run" => {
                if self.lab_busy() {
                    return Some(error("The lab is already running."));
                }
                self.lab_run();
                self.agent_opens(chat, Piece::Tab(Tab::Lab));
                if !self.lab_busy() {
                    // It didn't start: the status says why.
                    return Some(error(self.lab.status.clone()));
                }
                self.claude.waiting.push(Waiting {
                    chat,
                    request: request.to_string(),
                    id: id.clone(),
                    wait: Wait::Lab,
                    since: Instant::now(),
                });
                return None;
            }
            "results" => self.lab_results(),
            "apply" => {
                let rank = num(a, "rank").unwrap_or(1.0).max(1.0) as usize;
                match self.lab_apply_rank(rank) {
                    Ok(m) => text(m),
                    Err(e) => error(e),
                }
            }
            "stop" => {
                self.lab_stop();
                text("Stopped.")
            }
            _ => self.lab_describe(),
        })
    }

    // ---------------------------------------------------- paper_trading

    pub(crate) fn tool_paper(&mut self, a: &Value) -> Value {
        use opentern_engine::paper::{Kind, Ticket};
        let r = match st(a, "action") {
            "order" => {
                let symbol = self.symbol_named(st(a, "symbol"));
                let buy = !matches!(norm(st(a, "side")).as_str(), "sell" | "short");
                let Some(qty) = num(a, "qty") else {
                    return error("order needs \"qty\".");
                };
                let price = num(a, "price").unwrap_or(0.0);
                let kind = match norm(st(a, "type")).as_str() {
                    "" | "market" => Kind::Market,
                    "limit" => Kind::Limit(price),
                    "stop" => Kind::Stop(price),
                    "stoplimit" => Kind::StopLimit {
                        stop: price,
                        limit: num(a, "limit").unwrap_or(0.0),
                        armed: false,
                    },
                    "trailing" | "trailingstop" => Kind::Trailing {
                        offset: num(a, "offset").unwrap_or(0.0),
                        best: 0.0,
                    },
                    other => return error(format!("No order type \"{other}\".")),
                };
                if matches!(kind, Kind::Market) && self.last_price(&symbol).is_none() {
                    return error(format!(
                        "No price for {symbol} yet. Open it on the chart (open_symbol) first, then order."
                    ));
                }
                let ticket = Ticket {
                    currency: self.currency_of(&symbol),
                    symbol: symbol.clone(),
                    buy,
                    qty,
                    kind,
                    take_profit: num(a, "take_profit"),
                    stop_loss: num(a, "stop_loss"),
                };
                self.paper_place(ticket).map(|(oid, waits)| {
                    format!(
                        "Paper {} order {oid} for {qty} {symbol} {}.",
                        if buy { "buy" } else { "sell" },
                        match kind {
                            Kind::Market if waits =>
                                "waits for the market to open, and fills at the first price then (not filled yet)",
                            Kind::Market => "filled",
                            _ => "placed",
                        }
                    )
                })
            }
            "cancel" => match num(a, "order_id") {
                Some(o) if self.paper.account.cancel(o as u64) => Ok(format!("Cancelled order {o}.")),
                _ => Err("No working order with that order_id.".into()),
            },
            "modify" => match (num(a, "order_id"), num(a, "price")) {
                (Some(o), Some(p)) => self
                    .paper
                    .account
                    .modify(o as u64, p)
                    .map(|_| format!("Order {o} moved to {p}.")),
                _ => Err("modify needs \"order_id\" and \"price\".".into()),
            },
            "close" => {
                let symbol = self.symbol_named(st(a, "symbol"));
                match (self.paper.account.position(&symbol).is_some(), self.last_price(&symbol)) {
                    (false, _) => Err(format!("No open position in {symbol}.")),
                    (true, None) => Err(format!("No price for {symbol} yet.")),
                    (true, Some(_)) => self.paper_flatten(&symbol).map(|at| match at {
                        Some(p) => format!("Closed {symbol} at {p}."),
                        None => format!(
                            "{symbol} closes at the first price once its market opens (still open; cancel the order to keep it)."
                        ),
                    }),
                }
            }
            "create_account" | "account_settings" => {
                let new = st(a, "action") == "create_account";
                let acc = &self.paper.account;
                let name = match st(a, "name") {
                    "" if new => None,
                    "" => Some(acc.name.clone()),
                    n => Some(n.trim().to_string()),
                };
                let name = name.unwrap_or_else(|| {
                    (2..)
                        .map(|k| format!("Paper account {k}"))
                        .find(|n| !self.paper_name_taken(n, true))
                        .expect("a free name")
                });
                if self.paper_name_taken(&name, new) {
                    return error(format!("There's already an account named \"{name}\"."));
                }
                let traded = !(acc.fills.is_empty() && acc.positions.is_empty() && acc.orders.is_empty());
                let currency = match a.get("currency").and_then(Value::as_str) {
                    Some(c) => {
                        let c = c.trim().to_uppercase();
                        if !new && traded && c != acc.currency {
                            return error(
                                "This account has traded; reset it (reset_account) before changing its currency.",
                            );
                        }
                        c
                    }
                    None => acc.currency.clone(),
                };
                let capital = num(a, "capital").unwrap_or(acc.initial);
                if !(capital > 0.0 && capital.is_finite()) {
                    return error("capital has to be above zero.");
                }
                let form = crate::dialogs::paper_account::PaperAccountForm {
                    new,
                    name: name.clone(),
                    capital,
                    commission: num(a, "commission").unwrap_or(acc.commission_pct).clamp(0.0, 100.0),
                    slippage: num(a, "slippage").unwrap_or(acc.slippage_pct).clamp(0.0, 10.0),
                    leverage: num(a, "leverage").unwrap_or(acc.leverage).clamp(1.0, 100.0),
                    currency,
                    currency_locked: !new && traded,
                };
                self.apply_paper_account(&form);
                Ok(if new {
                    format!("Made {name}; it's the account in use now.")
                } else {
                    format!("Saved {name}'s settings.")
                })
            }
            "switch_account" => {
                let want = st(a, "name").trim();
                if want == self.paper.account.name {
                    Ok(format!("{want} is already in use."))
                } else {
                    match self.paper.others.iter().position(|x| x.name.eq_ignore_ascii_case(want)) {
                        Some(k) => {
                            self.switch_account(k);
                            Ok(format!("Using {}.", self.paper.account.name))
                        }
                        None => Err(format!("No account named \"{want}\".")),
                    }
                }
            }
            "reset_account" => {
                self.paper.account.reset();
                Ok(format!(
                    "Reset {}: back to its starting capital, nothing held.",
                    self.paper.account.name
                ))
            }
            "delete_account" => {
                if self.paper.others.is_empty() {
                    return error("That's the only account; make another first.");
                }
                let name = self.paper.account.name.clone();
                self.delete_account();
                Ok(format!("Deleted {name}; using {} now.", self.paper.account.name))
            }
            _ => {
                let acc = &self.paper.account;
                let price = |s: &str| self.last_price(s);
                let settings = |a: &opentern_engine::paper::Account| {
                    json!({
                        "name": a.name, "capital": a.initial,
                        "currency": if a.currency.is_empty() { "each symbol's own" } else { a.currency.as_str() },
                        "commission_pct": a.commission_pct, "slippage_pct": a.slippage_pct, "leverage": a.leverage,
                    })
                };
                return pretty(&json!({
                    "account": acc.name,
                    "settings": settings(acc),
                    "margin_used": acc.margin_used(),
                    "buying_power": acc.buying_power().max(0.0),
                    "initial": acc.initial,
                    "balance": acc.balance,
                    "equity": acc.equity(price),
                    "unrealized": acc.unrealized(price),
                    "positions": acc.positions.iter().map(|p| json!({
                        "symbol": p.symbol, "qty": p.qty, "avg_price": p.avg, "last": price(&p.symbol),
                    })).collect::<Vec<_>>(),
                    "orders": acc.orders.iter().map(|o| json!({
                        "order_id": o.id, "symbol": o.symbol, "side": if o.buy { "buy" } else { "sell" },
                        "qty": o.qty, "type": o.kind.name(), "price": o.kind.price(o.buy),
                        "take_profit": o.take_profit, "stop_loss": o.stop_loss,
                        "waits_for_open": o.kind == opentern_engine::paper::Kind::Market,
                    })).collect::<Vec<_>>(),
                    "recent_fills": acc.fills.iter().rev().take(20).map(|f| json!({
                        "symbol": f.symbol, "side": if f.buy { "buy" } else { "sell" }, "qty": f.qty,
                        "price": f.price, "time": iso(f.time), "realized": f.realized,
                    })).collect::<Vec<_>>(),
                    "other_accounts": self.paper.others.iter().map(settings).collect::<Vec<_>>(),
                }));
            }
        };
        match r {
            Ok(m) => {
                self.paper.status = m.clone();
                self.save_paper_now();
                text(m)
            }
            Err(e) => error(e),
        }
    }

    // ----------------------------------------------------------- alerts

    pub(crate) fn tool_alerts(&mut self, a: &Value) -> Value {
        let find = |app: &App| num(a, "id").and_then(|id| app.alerts.list.iter().position(|(x, _)| x.id == id as i64));
        match st(a, "action") {
            "create" => match self.alert_from(a) {
                Ok(alert) => {
                    let on = match &alert.list {
                        Some(l) => format!("each of {} ({} symbols)", l.name, l.symbols.len()),
                        None => alert.symbol.clone(),
                    };
                    let (n, what) = (self.alerts.list.len(), alert.summary());
                    self.save_alert(alert);
                    if self.alerts.list.len() == n {
                        return error("The alert couldn't be saved.");
                    }
                    text(format!("Alert on {on}: {what}."))
                }
                Err(e) => error(e),
            },
            "edit" => match find(self) {
                Some(i) => {
                    let mut x = self.alerts.list[i].0.clone();
                    if let Err(e) = self.alert_edited(&mut x, a) {
                        return error(e);
                    }
                    let what = x.summary();
                    self.save_alert(x);
                    text(format!("Changed the alert: {what}."))
                }
                None => error("No alert with that id."),
            },
            "delete" => match find(self) {
                Some(i) => {
                    let id = self.alerts.list[i].0.id;
                    self.delete_alert(id);
                    text("Deleted.")
                }
                None => error("No alert with that id."),
            },
            "pause" | "resume" => match find(self) {
                Some(i) => {
                    let mut x = self.alerts.list[i].0.clone();
                    x.active = st(a, "action") == "resume";
                    self.save_alert(x);
                    text(if st(a, "action") == "resume" {
                        "Resumed."
                    } else {
                        "Paused."
                    })
                }
                None => error("No alert with that id."),
            },
            _ => pretty(&json!(
                self.alerts
                    .list
                    .iter()
                    .map(|(x, _)| json!({
                        "id": x.id,
                        "name": x.name,
                        "symbol": x.symbol,
                        "watchlist": x.list.as_ref().map(|l| &l.name),
                        "timeframe": x.tf,
                        "condition": (!x.several()).then(|| x.condition.summary()),
                        "conditions": x.several().then(|| x.conditions().map(|c| c.summary()).collect::<Vec<_>>()),
                        "freq": x.freq.key(),
                        "message": x.message,
                        "extended_hours": crate::watcher::extendable(x).then(|| x.ext == Some(true)),
                        "expires": x.expires.map(iso),
                        "active": x.active,
                        "fired": x.fired,
                        "last_fired": x.last_fired.map(iso),
                    }))
                    .collect::<Vec<_>>()
            )),
        }
    }

    // -------------------------------------------------------- open_panel

    /// What an `open_panel` call asks for.
    pub(super) fn panel_plan(&self, a: &Value) -> Result<PanelPlan, String> {
        let said = |k: &str| match a.get(k) {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_str().map_or_else(|| v.to_string(), str::to_string)),
        };
        let want = norm(st(a, "tab"));
        let size = match said("size") {
            None => None,
            Some(s) => Some(PanelSize::parse(&s).ok_or_else(|| {
                format!("No size \"{s}\": small, half, large, max, or the panel's share in percent.")
            })?),
        };
        let side = match said("side_width") {
            None => None,
            Some(s) => Some(self.side_width(&s).ok_or_else(|| {
                format!("No side_width \"{s}\": narrow, normal, wide, max, or its share of the window in percent.")
            })?),
        };
        let shows = norm(st(a, "side"));
        let widget = match shows.as_str() {
            "" => None,
            s => Some(side_named(s).ok_or_else(|| {
                format!(
                    "No side panel \"{}\": watchlist, alerts, object_tree, data_window, hotlists, order_flow, calendar, news, notifications, agent or none.",
                    st(a, "side")
                )
            })?),
        };
        let asked = !want.is_empty() || size.is_some();
        let only_side = side.is_some() || widget.is_some();
        let tab = match want.as_str() {
            "none" | "close" => None,
            "" if only_side && !asked => self.layout.tab,
            "" if size.is_none() => None,
            "" => Some(self.layout.tab.unwrap_or(self.last_tab)),
            _ => Some(
                Tab::ALL
                    .into_iter()
                    .find(|t| {
                        let n = norm(t.title());
                        n == want || n.starts_with(&want) || norm(&format!("{t:?}")) == want
                    })
                    .ok_or_else(|| {
                        format!(
                            "No tab \"{}\". Tabs: {}.",
                            st(a, "tab"),
                            Tab::ALL.map(|t| t.title()).join(", ")
                        )
                    })?,
            ),
        };
        Ok(PanelPlan {
            bottom: asked || !only_side,
            tab,
            size,
            side,
            widget,
            data: matches!(shows.as_str(), "datawindow" | "data"),
        })
    }

    fn side_width(&self, s: &str) -> Option<f32> {
        use crate::shell::{SIDE_MAX, SIDE_MIN, SIDE_W};
        Some(match norm(s).as_str() {
            "narrow" | "small" | "min" => SIDE_MIN + 20.0,
            "normal" | "medium" | "default" => SIDE_W,
            "wide" | "large" => 430.0,
            "max" | "widest" | "maximum" => SIDE_MAX,
            _ => {
                let p: f32 = s.trim().trim_end_matches('%').trim().parse().ok()?;
                let window = self.egui_ctx.content_rect().width();
                (1.0..=100.0)
                    .contains(&p)
                    .then(|| (window * p / 100.0).clamp(SIDE_MIN, SIDE_MAX))?
            }
        })
    }

    pub(crate) fn tool_open_panel(&mut self, a: &Value) -> Value {
        use super::cursor::Spot;
        let plan = match self.panel_plan(a) {
            Ok(p) => p,
            Err(e) => return error(e),
        };
        if self.desk_tree().is_some() {
            return self.open_on_desk(plan);
        }
        let now = self.egui_ctx.input(|i| i.time);
        let mut said = Vec::new();
        if (plan.bottom && plan.tab.is_some()) || plan.widget.flatten().is_some() {
            self.settings = None;
        }
        if plan.bottom && plan.tab.is_some() {
            self.layout.overview = false;
        }
        if plan.bottom {
            let was = (self.layout.tab, self.panel_shown());
            self.layout.tab = plan.tab;
            match plan.tab {
                None => said.push("The bottom panel is closed.".to_string()),
                Some(t) => {
                    self.last_tab = t;
                    if let Some(s) = plan.size {
                        self.size_panel(s);
                        if self.agent_anim && was.0.is_some() {
                            self.cursor.glide(Spot::PanelEdge, was.1, now);
                        }
                    }
                    let how = match self.panel_share() {
                        None => "it has the window to itself; the chart is hidden".to_string(),
                        Some(p) => format!("the panel takes {p}% of the height, the chart the rest"),
                    };
                    said.push(format!("{} is open; {how}.", t.title()));
                }
            }
        }
        if let Some(x) = plan.widget {
            let was = std::mem::replace(&mut self.layout.widget, x);
            match x {
                Some(crate::shell::Widget::ObjectTree) => {
                    use crate::side::ObjTab;
                    self.side.obj_tab = if plan.data { ObjTab::Data } else { ObjTab::Tree };
                }
                Some(crate::shell::Widget::Watchlist) if was != x => self.show_flagged(None),
                _ => {}
            }
            said.push(match x {
                Some(x) => format!("{} is open on the right.", x.title()),
                None => "The side panel is closed.".to_string(),
            });
        }
        if let Some(w) = plan.side {
            let was = std::mem::replace(&mut self.layout.widget_w, w);
            let window = self.egui_ctx.content_rect().width().max(1.0);
            let share = (w / window * 100.0).round();
            match self.layout.widget {
                Some(x) => {
                    if self.agent_anim {
                        self.cursor.glide(Spot::SideEdge, was, now);
                    }
                    said.push(format!(
                        "The side panel ({}) takes {share}% of the window's width.",
                        x.title()
                    ));
                }
                None => said.push(format!(
                    "The side panel is closed; it will take {share}% of the window's width when the user opens it."
                )),
            }
        }
        text(said.join(" "))
    }
}

/// The side panel `open_panel`'s `side` names.
fn side_named(s: &str) -> Option<Option<crate::shell::Widget>> {
    use crate::shell::Widget;
    Some(Some(match s {
        "none" | "close" | "closed" => return Some(None),
        "watchlist" | "watchlists" => Widget::Watchlist,
        "alerts" | "alert" => Widget::Alerts,
        "objecttree" | "objects" | "datawindow" | "data" => Widget::ObjectTree,
        "hotlists" | "hotlist" | "movers" => Widget::Hotlists,
        "orderflow" | "dom" | "orderbook" => Widget::Dom,
        "calendar" => Widget::Calendar,
        "news" => Widget::News,
        "notifications" => Widget::Notifications,
        "agent" | "chat" | "claude" => Widget::Claude,
        _ => return None,
    }))
}

/// How tall `open_panel` makes the bottom panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PanelSize {
    /// All of the window under the top bar: no chart.
    Max,
    /// This share of the height it has with the chart.
    Share(f32),
}

impl PanelSize {
    fn parse(s: &str) -> Option<PanelSize> {
        Some(match norm(s).as_str() {
            "small" => PanelSize::Share(0.3),
            "half" | "medium" | "split" | "restore" => PanelSize::Share(0.5),
            "large" | "tall" => PanelSize::Share(0.7),
            "max" | "maximize" | "maximise" | "maximized" | "maximised" | "full" => PanelSize::Max,
            _ => {
                let p: f32 = s.trim().trim_end_matches('%').trim().parse().ok()?;
                match p {
                    p if !(5.0..=100.0).contains(&p) => return None,
                    100.0 => PanelSize::Max,
                    p => PanelSize::Share(p / 100.0),
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_names() {
        assert_eq!(parse_time(&json!("1970-01-02")), Some(86_400_000));
        assert_eq!(parse_time(&json!("1970-01-01 01:00")), Some(3_600_000));
        assert_eq!(parse_time(&json!("1970-01-01T00:00:01Z")), Some(1000));
        assert_eq!(parse_time(&json!(1_700_000_000)), Some(1_700_000_000_000));
        assert_eq!(parse_time(&json!(1_700_000_000_000i64)), Some(1_700_000_000_000));
        assert_eq!(snake("FibRetracement"), "fib_retracement");
        assert_eq!(norm("Heikin Ashi"), norm("heikin_ashi"));
        assert_eq!(list(&json!({"s": "A, B"}), "s"), ["A", "B"]);
        assert_eq!(PanelSize::parse("Half"), Some(PanelSize::Share(0.5)));
        assert_eq!(PanelSize::parse("40%"), Some(PanelSize::Share(0.4)));
        assert_eq!(PanelSize::parse("maximize"), Some(PanelSize::Max));
        assert_eq!(PanelSize::parse("2000"), None);
        assert_eq!(PanelSize::parse("huge"), None);
    }
}

#[cfg(test)]
mod drive_tests {
    use crate::drive::Driver;
    use serde_json::{Value, json};

    /// A tool call: its answer now, or the next deferred one.
    fn call(d: &mut Driver, name: &str, args: Value) -> Value {
        let n = d.app.claude.answers.len();
        if let Some(r) = d.app.claude_tool(1, "r", &json!(1), name, &args) {
            return r;
        }
        eprintln!("waiting on {name} {args}");
        d.wait(|a| a.claude.answers.len() > n);
        d.app.claude.answers[n].clone()
    }

    fn ok(r: &Value) -> String {
        let t = r["content"][0]["text"].as_str().unwrap_or("").to_string();
        assert!(!r["isError"].as_bool().unwrap_or(false), "tool failed: {t}");
        t
    }

    /// A point ahead of the latest bar is drawn there, and deleting a
    /// watchlist leaves the open one open.
    #[test]
    fn points_ahead_and_a_list_deleted_before_the_open_one() {
        let mut d = Driver::new("agent-ahead");
        d.wait(|a| a.chart.bars.len() > 50);
        let r = call(
            &mut d,
            "drawings",
            json!({"action": "add", "drawings": [{"tool": "trend_line",
                "points": [{"bars_ago": 10, "price": "low"}, {"bars_ago": -5, "price": 100}]}]}),
        );
        ok(&r);
        let (last, step) = (d.app.chart.bars.last().unwrap().time, d.app.bar_spacing() as i64);
        assert_eq!(d.app.chart.drawings[0].pts[1].t, last + 5 * step);
        for n in ["One", "Two", "Three"] {
            ok(&call(&mut d, "watchlist", json!({"action": "create", "name": n})));
        }
        assert_eq!(d.app.watchlists[d.app.active_list].name, "Three");
        ok(&call(&mut d, "watchlist", json!({"action": "delete", "name": "One"})));
        assert_eq!(d.app.watchlists[d.app.active_list].name, "Three");
        ok(&call(&mut d, "watchlist", json!({"action": "delete", "name": "Three"})));
        assert_eq!(d.app.watchlists[d.app.active_list].name, "Two");
    }

    /// Groups: made, added to, renamed, taken out of and broken up, seen in
    /// the list, and the agent's own undo puts them back.
    #[test]
    fn the_agent_groups_drawings() {
        let mut d = Driver::new("agent-groups");
        d.wait(|a| a.chart.bars.len() > 50);
        let draw = |d: &mut Driver, a: serde_json::Value| call(d, "drawings", a);
        let line = |k: i64| json!({"tool": "horizontal_line", "points": [{"price": 100 + k}]});
        ok(&draw(
            &mut d,
            json!({"action": "add", "drawings": [line(0), line(1), line(2), line(3)]}),
        ));
        let ids: Vec<u64> = d.app.chart.drawings.iter().map(|x| x.id).collect();
        let group = |d: &Driver, id: u64| {
            let x = d.app.chart.drawings.iter().find(|x| x.id == id).unwrap();
            x.group.as_ref().map(|g| g.name.clone())
        };
        let named = |s: &str| Some(s.to_string());
        assert!(draw(&mut d, json!({"action": "group", "ids": [ids[0]]}))["isError"] == true);
        ok(&draw(
            &mut d,
            json!({"action": "group", "ids": [ids[0], ids[2]], "name": "Levels"}),
        ));
        assert_eq!((group(&d, ids[0]), group(&d, ids[1])), (named("Levels"), None));
        let list = ok(&draw(&mut d, json!({"action": "list"})));
        assert!(list.contains("\"name\":\"Levels\""), "{list}");
        // One more into it, by its name; then one out.
        ok(&draw(
            &mut d,
            json!({"action": "group", "ids": [ids[3]], "group": "levels"}),
        ));
        assert_eq!(group(&d, ids[3]), named("Levels"));
        ok(&draw(&mut d, json!({"action": "ungroup", "ids": [ids[0]]})));
        assert_eq!((group(&d, ids[0]), group(&d, ids[2])), (None, named("Levels")));
        let id = d.app.chart.drawings.iter().find_map(|x| x.group.as_ref()).unwrap().id;
        ok(&draw(
            &mut d,
            json!({"action": "rename_group", "group": id, "name": "Zones"}),
        ));
        assert_eq!(group(&d, ids[3]), named("Zones"));
        // All of a group at once.
        ok(&draw(
            &mut d,
            json!({"action": "edit", "group": "Zones", "hidden": true}),
        ));
        assert_eq!(d.app.chart.drawings.iter().filter(|x| x.hidden).count(), 2);
        ok(&draw(&mut d, json!({"action": "ungroup", "group": "Zones"})));
        assert!(d.app.chart.drawings.iter().all(|x| x.group.is_none()));
        assert!(draw(&mut d, json!({"action": "ungroup", "group": "Zones"}))["isError"] == true);
        // Each was one step of undo.
        d.app.chart.undo();
        assert_eq!(group(&d, ids[2]), named("Zones"));
        d.app.chart.undo();
        d.app.chart.undo();
        assert_eq!(group(&d, ids[2]), named("Levels"));
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn the_agent_uses_workspaces_and_the_newer_drawing_tools() {
        use crate::chart::draw::{Along, Side, Tool};
        let mut d = Driver::new("agent-newer");
        // Workspaces.
        ok(&call(&mut d, "workspaces", json!({"action": "new"})));
        assert_eq!(d.app.ws.list.len(), 2);
        assert!(d.app.modal.is_none(), "no search window for the agent");
        ok(&call(
            &mut d,
            "workspaces",
            json!({"action": "rename", "number": 2, "name": "Scratch"}),
        ));
        let l = ok(&call(&mut d, "workspaces", json!({"action": "list"})));
        assert!(l.contains("Scratch") && l.contains("\"shown\":true"), "{l}");
        ok(&call(&mut d, "workspaces", json!({"action": "switch", "number": 1})));
        assert_eq!(d.app.ws.current, 0);
        ok(&call(
            &mut d,
            "workspaces",
            json!({"action": "move", "number": 2, "to": 1}),
        ));
        assert_eq!(d.app.ws_title(0), "Scratch");
        ok(&call(&mut d, "workspaces", json!({"action": "close", "number": 1})));
        assert_eq!(d.app.ws.list.len(), 1);

        // A line with text placed, a position sized, a Fib with levels.
        let r = ok(&call(
            &mut d,
            "drawings",
            json!({"action": "add", "drawings": [
                {"tool": "trend_line", "points": [{"bars_ago": 40, "price": "low"}, {"bars_ago": 5, "price": "high"}],
                 "text": "Support", "text_position": {"along": "end", "side": "below"}, "bold": true},
                {"tool": "long_position", "points": [{"bars_ago": 20, "price": 100.0}, {"bars_ago": 5, "price": 120.0}, {"bars_ago": 5, "price": 90.0}],
                 "sizing": {"account": 5000, "risk": 2, "lot": 1}, "stop_color": "#AA0000"},
                {"tool": "fib_retracement", "points": [{"bars_ago": 30, "price": "low"}, {"bars_ago": 2, "price": "high"}],
                 "levels": [0, 0.5, {"value": 0.618, "color": "orange"}, 1]}
            ]}),
        ));
        assert!(r.contains("added"), "{r}");
        let ds = &d.app.chart.drawings;
        let at = ds[0].style.text_at(Tool::TrendLine);
        assert_eq!((at.along, at.side), (Along::End, Side::Below));
        assert!(ds[0].style.bold);
        assert_eq!(ds[2].style.levels.as_ref().map(|l| l.len()), Some(4));
        let list = ok(&call(&mut d, "drawings", json!({"action": "list"})));
        // 2% of 5,000 is 100; a 10 stop takes 10, in whole lots.
        assert!(list.contains("\"qty\":10.0"), "{list}");
        assert!(list.contains("#AA0000"), "the stop colour: {list}");

        // Edit one, set a default, back to the cursor after drawing.
        let id = d.app.chart.drawings[0].id;
        ok(&call(
            &mut d,
            "drawings",
            json!({"action": "edit", "id": id, "color": "#FF0000", "text": "Floor", "locked": true}),
        ));
        let e = &d.app.chart.drawings[0];
        assert_eq!((e.text.as_str(), e.locked), ("Floor", true));
        ok(&call(
            &mut d,
            "drawings",
            json!({"action": "defaults", "tool": "ray", "width": 3, "after_drawing": "cursor"}),
        ));
        assert_eq!(d.app.draw_styles[&Tool::Ray].width, 3);
        assert!(d.app.back_to_cursor);
        ok(&call(
            &mut d,
            "drawings",
            json!({"action": "template", "id": id, "name": "Red", "do": "save"}),
        ));
        // The look alone by default; the text too only when asked.
        let r = ok(&call(
            &mut d,
            "drawings",
            json!({"action": "template", "id": id, "name": "Floor", "do": "save", "keep_text": true}),
        ));
        assert!(r.contains("look and text"), "{r}");
        let t = ok(&call(
            &mut d,
            "drawings",
            json!({"action": "templates", "tool": "trend_line"}),
        ));
        let list: serde_json::Value = serde_json::from_str(&t).unwrap();
        let names = list[0]["templates"].as_array().unwrap();
        assert!(names.contains(&json!("Red")), "{t}");
        assert!(names.contains(&json!({"name": "Floor", "text": "Floor"})), "{t}");

        // Alert lines and alerts.
        let r = ok(&call(
            &mut d,
            "chart_view",
            json!({"action": "alert_lines", "on": true, "line_style": "solid"}),
        ));
        assert!(r.contains("\"alert_lines\":true"), "{r}");
        ok(&call(&mut d, "alerts", json!({"action": "create", "value": 100.0})));
        let aid = d.app.alerts.list[0].0.id;
        ok(&call(
            &mut d,
            "alerts",
            json!({"action": "move", "id": aid, "price": 105.0}),
        ));
        assert!(d.app.alerts.list[0].0.condition.summary().contains("105"));
        let no = call(&mut d, "alerts", json!({"action": "delete_all"}));
        assert!(no["isError"].as_bool().unwrap_or(false), "asks to confirm");
        ok(&call(
            &mut d,
            "alerts",
            json!({"action": "delete_all", "confirm": true}),
        ));
        assert!(d.app.alerts.list.is_empty());
        assert_eq!(d.app.panics, 0);
    }

    #[test]
    fn the_agent_sets_up_paper_accounts() {
        let mut d = Driver::new("agent-paper-accounts");
        let r = ok(&call(
            &mut d,
            "paper_trading",
            json!({"action": "create_account", "name": "Euro swing", "capital": 5000, "currency": "eur", "commission": 0.1, "slippage": 0.05, "leverage": 2}),
        ));
        assert!(r.contains("Euro swing"), "{r}");
        let a = &d.app.paper.account;
        assert_eq!(
            (
                a.name.as_str(),
                a.initial,
                a.currency.as_str(),
                a.commission_pct,
                a.slippage_pct,
                a.leverage
            ),
            ("Euro swing", 5000.0, "EUR", 0.1, 0.05, 2.0)
        );
        // The chart's BTCUSDT is priced in dollars: the account gets a
        // dollar → euro rate from the forex quote, then can trade.
        d.wait(|a| a.paper.account.fx.contains_key("USDT"));
        let rate = d.app.paper.account.fx["USDT"];
        assert!(rate > 0.0);
        ok(&call(
            &mut d,
            "paper_trading",
            // Demo rates are made up (hundreds of euros to the dollar).
            json!({"action": "order", "side": "buy", "qty": 0.0001}),
        ));
        let acc: Value =
            serde_json::from_str(&ok(&call(&mut d, "paper_trading", json!({"action": "account"})))).unwrap();
        assert_eq!(acc["settings"]["currency"], "EUR");
        assert!(acc["margin_used"].as_f64().unwrap() > 0.0, "{acc}");
        // Traded: the currency stays; other settings change.
        let e = call(
            &mut d,
            "paper_trading",
            json!({"action": "account_settings", "currency": "USD"}),
        );
        assert!(e["isError"].as_bool().unwrap_or(false));
        ok(&call(
            &mut d,
            "paper_trading",
            json!({"action": "account_settings", "capital": 6000, "leverage": 1}),
        ));
        assert_eq!(
            (d.app.paper.account.initial, d.app.paper.account.leverage),
            (6000.0, 1.0)
        );
        // Switch, reset, delete.
        ok(&call(
            &mut d,
            "paper_trading",
            json!({"action": "switch_account", "name": "Paper account"}),
        ));
        assert_eq!(d.app.paper.account.name, "Paper account");
        ok(&call(
            &mut d,
            "paper_trading",
            json!({"action": "switch_account", "name": "euro swing"}),
        ));
        ok(&call(&mut d, "paper_trading", json!({"action": "reset_account"})));
        let a = &d.app.paper.account;
        assert!(a.positions.is_empty() && a.fills.is_empty());
        assert_eq!((a.balance, a.currency.as_str(), a.commission_pct), (6000.0, "EUR", 0.1));
        ok(&call(&mut d, "paper_trading", json!({"action": "delete_account"})));
        assert_eq!(d.app.paper.account.name, "Paper account");
        assert!(d.app.paper.others.is_empty());
        let e = call(&mut d, "paper_trading", json!({"action": "delete_account"}));
        assert!(e["isError"].as_bool().unwrap_or(false));
    }

    #[test]
    fn the_agent_drives_the_app() {
        let mut d = Driver::new("agent-tools");
        let n = d.app.chart.bars.len();
        assert!(n > 100);

        // Chart view.
        ok(&call(
            &mut d,
            "chart_view",
            json!({"action": "chart_type", "type": "heikin_ashi"}),
        ));
        assert_eq!(d.app.chart.style.kind, crate::chart::style::SeriesKind::HeikinAshi);
        ok(&call(
            &mut d,
            "chart_view",
            json!({"action": "chart_type", "type": "Candles"}),
        ));
        let t40 = super::iso(d.app.chart.bars[n - 40].time);
        let t20 = super::iso(d.app.chart.bars[n - 20].time);
        ok(&call(
            &mut d,
            "chart_view",
            json!({"action": "go_to", "from": t40, "to": t20}),
        ));
        assert!((d.app.chart.view.right - (n - 20) as f64).abs() < 5.0);
        // Pan, zoom and the price scale, as the mouse would.
        let right = d.app.chart.view.right;
        let v = ok(&call(&mut d, "chart_view", json!({"action": "pan", "bars": -10})));
        assert!((d.app.chart.view.right - (right - 10.0)).abs() < 1e-6, "{v}");
        assert!(v.starts_with("Showing "), "{v}");
        let v = ok(&call(&mut d, "chart_view", json!({"action": "zoom", "bars": 50})));
        let w = d.app.chart_ui.main_rect.width();
        let w = if w > 50.0 { w } else { 900.0 };
        assert!((w / d.app.chart.view.bar_w - 50.0).abs() < 1.0, "{v}");
        ok(&call(&mut d, "chart_view", json!({"action": "zoom", "factor": 0.5})));
        ok(&call(
            &mut d,
            "chart_view",
            json!({"action": "price_range", "low": 10, "high": 20}),
        ));
        let p = &d.app.chart.panes[0].scale;
        assert!(!p.auto && p.lo == 10.0 && p.hi == 20.0);
        let v = ok(&call(&mut d, "chart_view", json!({"action": "view"})));
        assert!(v.contains("fixed at"), "{v}");
        ok(&call(&mut d, "chart_view", json!({"action": "price_range"})));
        assert!(d.app.chart.panes[0].scale.auto);
        let e = call(&mut d, "chart_view", json!({"action": "pan"}));
        assert!(e["isError"].as_bool().unwrap_or(false));
        ok(&call(&mut d, "chart_view", json!({"action": "scale", "log": true})));
        assert!(d.app.chart.log);

        // A range of bars.
        let csv = ok(&call(&mut d, "get_bars", json!({"from": t40, "to": t20})));
        assert_eq!(csv.lines().count(), 22, "{csv}");

        // Indicators: add, read and change inputs, hide.
        ok(&call(&mut d, "add_indicator", json!({"id": "rsi"})));
        let got = ok(&call(&mut d, "indicator", json!({"action": "get", "name": "RSI"})));
        assert!(got.contains("\"length\"") || got.contains("Length"), "{got}");
        ok(&call(
            &mut d,
            "indicator",
            json!({"action": "set", "name": "RSI", "inputs": {"Length": 21}}),
        ));
        let rsi = d.app.chart.studies.iter().find(|s| s.meta().id == "rsi").unwrap();
        assert!(rsi.title(true).contains("21"), "{}", rsi.title(true));
        ok(&call(&mut d, "indicator", json!({"action": "hide", "name": "RSI"})));

        // Drawings: several at once, on bars' highs and lows.
        let r = ok(&call(
            &mut d,
            "drawings",
            json!({"action": "add", "drawings": [
                {"tool": "rectangle", "points": [{"bars_ago": 12, "price": "high"}, {"bars_ago": 9, "price": "low"}], "text": "Engulfing", "color": "green"},
                {"tool": "arrow_up", "points": [{"bars_ago": 9, "price": "low"}], "text": "Here"},
                {"tool": "trend_line", "points": [{"time": t40, "price": 100}, {"time": t20, "price": 110}]},
            ]}),
        ));
        assert!(r.contains("added"));
        assert_eq!(d.app.chart.drawings.len(), 3);
        assert_eq!(d.app.chart.drawings[0].text, "Engulfing");
        assert_eq!(d.app.chart.drawings[0].pts[0].p, d.app.chart.bars[n - 13].high);
        let bad = call(
            &mut d,
            "drawings",
            json!({"action": "add", "drawings": [{"tool": "trend_line", "points": [{"bars_ago": 1, "price": 1}]}]}),
        );
        assert!(bad["isError"].as_bool().unwrap_or(false));
        ok(&call(&mut d, "drawings", json!({"action": "remove", "ids": [3]})));
        assert_eq!(d.app.chart.drawings.len(), 2);

        // Replay: start back in time, step, stop.
        let start = super::iso(d.app.chart.bars[n - 30].time);
        let r = ok(&call(&mut d, "replay", json!({"action": "start", "time": start})));
        assert!(r.contains("\"replaying\":true"), "{r}");
        assert_eq!(d.app.chart.bars.len(), n - 29);
        ok(&call(&mut d, "replay", json!({"action": "step", "bars": 5})));
        assert_eq!(d.app.chart.bars.len(), n - 24);
        ok(&call(&mut d, "replay", json!({"action": "stop"})));
        assert!(!d.app.chart.replaying());

        // Watchlists: a new list, filled by lookups.
        let r = ok(&call(
            &mut d,
            "watchlist",
            json!({"action": "create", "name": "Majors", "symbols": ["BTCUSDT", "ETHUSDT"]}),
        ));
        assert!(r.contains("BTCUSDT"), "{r}");
        let list = d.app.watchlists.iter().find(|w| w.name == "Majors").unwrap();
        assert_eq!(list.symbols().len(), 2);
        ok(&call(
            &mut d,
            "watchlist",
            json!({"action": "remove", "name": "Majors", "symbols": ["ETHUSDT"]}),
        ));
        assert_eq!(d.app.watchlist().len(), 1);

        // The screener on that list.
        let r = ok(&call(
            &mut d,
            "screener",
            json!({"action": "run", "universe": "Majors", "timeframe": "1D", "filters": [{"field": "rsi", "op": "above", "value": 0}]}),
        ));
        assert!(r.contains("\"symbols\":1"), "{r}");
        assert_eq!(d.app.layout.tab, Some(crate::shell::Tab::Screener));
        // Two indicators with their own settings, and cross filters: on a
        // value, against another column, within bars, closed bars only.
        ok(&call(
            &mut d,
            "screener",
            json!({"action": "set",
            "scripts": [{"builtin": "rsi", "inputs": {"length": 7}}, {"builtin": "macd", "plot": 1}],
            "filters": [
                {"field": "script", "op": "crossed_above", "value": 70, "within": 3, "closed": true},
                {"field": "rsi", "op": "crossed_below", "against": "script_2"},
            ]}),
        ));
        use crate::screener::{Field, Op};
        let f = &d.app.screener.setup.filters;
        assert_eq!(
            (f[0].op, f[0].value, f[0].within, f[0].closed),
            (Op::CrossedAbove, 70.0, 3, true)
        );
        assert_eq!((f[1].op, f[1].against), (Op::CrossedBelow, Some(Field::Script(1))));
        let r = ok(&call(&mut d, "screener", json!({"action": "get"})));
        assert!(
            r.contains("\"crossed_above\"") && r.contains("\"against\":\"script_2\""),
            "{r}"
        );
        assert!(r.contains("RSI 7"), "{r}");
        let bad = call(
            &mut d,
            "screener",
            json!({"action": "set", "filters": [{"field": "rsi", "op": "sideways", "value": 1}]}),
        );
        assert!(bad["isError"] == json!(true), "{bad}");

        // Paper trading and alerts.
        ok(&call(
            &mut d,
            "paper_trading",
            json!({"action": "order", "side": "buy", "qty": 1}),
        ));
        assert_eq!(d.app.paper.account.positions.len(), 1);
        ok(&call(&mut d, "paper_trading", json!({"action": "close"})));
        assert!(d.app.paper.account.positions.is_empty());
        ok(&call(
            &mut d,
            "alerts",
            json!({"action": "create", "value": 123.0, "op": "crossing_up"}),
        ));
        assert_eq!(d.app.alerts.list.len(), 1);
        ok(&call(&mut d, "open_panel", json!({"tab": "paper"})));
        assert_eq!(d.app.layout.tab, Some(crate::shell::Tab::Paper));
    }

    #[test]
    fn the_agent_tunes_a_strategy() {
        let mut d = Driver::new("agent-lab");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("cross.pine"),
            "//@version=5\nstrategy(\"Cross\", overlay = true)\n\
             fast = input.int(5, \"Fast\", minval = 1)\nslow = input.int(20, \"Slow\", minval = 1)\n\
             f = ta.sma(close, fast)\ns = ta.sma(close, slow)\n\
             if ta.crossover(f, s)\n    strategy.entry(\"L\", strategy.long)\nif ta.crossunder(f, s)\n    strategy.close(\"L\")\n",
        )
        .unwrap();
        ok(&call(&mut d, "add_script_to_chart", json!({"file": "cross.pine"})));
        d.wait(|a| a.strategies.runs.iter().any(|r| !r.broker.trades.is_empty()));

        // Its dates, which it can take back.
        let r = ok(&call(&mut d, "strategy_settings", json!({"range": "3m"})));
        assert!(r.contains(r#""range":"3m""#), "{r}");
        let range = |d: &Driver| d.app.chart.saved_studies().iter().find_map(|s| s.range);
        assert!(range(&d).is_some());
        d.wait(|a| a.strategies.runs.iter().any(|r| !r.loading && r.broker.span.is_some()));
        let r = ok(&call(&mut d, "strategy_report", json!({})));
        assert!(r.contains(r#""loading":false"#), "{r}");
        ok(&call(&mut d, "undo", json!({})));
        assert_eq!(range(&d), None);
        d.wait(|a| (a.strategies.runs.iter()).any(|r| r.broker.span.is_none() && !r.broker.trades.is_empty()));

        let r = ok(&call(
            &mut d,
            "strategy_settings",
            json!({"set": {"initial_capital": 5000}}),
        ));
        assert!(r.contains("5000"), "{r}");
        d.wait(|a| {
            a.strategies
                .runs
                .first()
                .is_some_and(|r| r.broker.props.initial_capital == 5000.0)
        });

        let r = ok(&call(
            &mut d,
            "strategy_lab",
            json!({"action": "run", "mode": "optimize", "objective": "net_profit",
                   "params": [{"input": "Fast", "from": 3, "to": 9, "step": 2}, {"input": "slow", "from": 15, "to": 30, "step": 5}]}),
        ));
        assert!(r.contains("\"runs\":16"), "{r}");
        ok(&call(&mut d, "strategy_lab", json!({"action": "apply", "rank": 1})));
        let r = ok(&call(
            &mut d,
            "strategy_lab",
            json!({"action": "run", "mode": "monte_carlo", "mc_runs": 10}),
        ));
        assert!(r.contains("chance_of_loss_pct"), "{r}");
        let r = call(
            &mut d,
            "strategy_lab",
            json!({"action": "set", "mc_method": "with replacement"}),
        );
        assert!(r.to_string().contains("shuffle or bootstrap"), "{r}");
        let r = ok(&call(
            &mut d,
            "strategy_lab",
            json!({"action": "run", "mode": "walk_forward", "in_sample": 200, "out_sample": 50}),
        ));
        assert!(r.contains("\"in_net\":") && r.contains("\"out_net_pct\":"), "{r}");
    }

    #[test]
    fn the_agent_reads_and_opens_the_market_overview() {
        let mut d = Driver::new("agent-overview");
        // get waits for the board, then answers.
        let r = ok(&call(
            &mut d,
            "market_overview",
            json!({"action": "get", "market": "india", "period": "1M", "top": 3}),
        ));
        let v: Value = serde_json::from_str(&r).unwrap();
        assert_eq!(v["universe"], "NIFTY 500", "{r}");
        assert_eq!(v["gainers"].as_array().unwrap().len(), 3);
        assert_eq!(v["largest"][0]["symbol"], "NSE:RELIANCE");
        let g = &v["gainers"].as_array().unwrap();
        assert!(g[0]["change_pct"].as_f64() >= g[2]["change_pct"].as_f64());
        let r = ok(&call(
            &mut d,
            "market_overview",
            json!({"action": "get", "market": "india", "sector": "auto"}),
        ));
        assert!(r.contains("\"sector\":\"Automobiles\""), "{r}");
        let r = call(
            &mut d,
            "market_overview",
            json!({"action": "get", "market": "india", "sector": "nosuch"}),
        );
        assert!(r["isError"] == true && r.to_string().contains("Finance"), "{r}");
        // open shows it; close shows the charts.
        ok(&call(
            &mut d,
            "market_overview",
            json!({"action": "open", "market": "us stocks", "period": "ytd"}),
        ));
        assert!(d.app.overview_open());
        assert_eq!(d.app.overview.market, opentern_data::overview::Market::Us);
        assert_eq!(d.app.overview.period, opentern_data::overview::Period::Ytd);
        ok(&call(&mut d, "market_overview", json!({"action": "close"})));
        assert!(!d.app.overview_open());
    }

    #[test]
    fn every_index_shows_on_one_map() {
        let mut d = Driver::new("indices-map");
        for (name, syms) in [
            ("Big Tech", json!(["AAPL", "NVDA", "QQQ"])),
            ("Chips", json!(["NVDA", "SPY"])),
        ] {
            ok(&call(
                &mut d,
                "custom_index",
                json!({"action": "create", "name": name, "symbols": syms, "weighting": "equal"}),
            ));
        }
        d.app.layout.tab = Some(crate::shell::Tab::Indices);
        d.app.indices.map = true;
        let texts = d.texts();
        for want in ["Big Tech ›", "Chips ›", "1D", "YTD"] {
            assert!(texts.iter().any(|t| t == want), "{want} missing: {texts:?}");
        }
        let mb = d.app.indices_map_board();
        // Each index's members, sized by weight within it.
        assert_eq!(mb.board.members.len(), 5);
        assert_eq!(mb.board.members.iter().filter(|m| m.sector == "Chips").count(), 2);
        let w: f64 = mb.weights[3..].iter().sum();
        assert!((w - 100.0).abs() < 1e-6, "{w}");
        // An index's own change, not its tiles' average.
        assert!(mb.changes["Big Tech"][0].is_finite());
        assert!(mb.board.members.iter().all(|m| m.change[0].is_finite()));
    }

    /// Real indices of real stocks (network): every chart's number is the
    /// table's, and Contribution adds up to the index's own move.
    #[test]
    #[ignore]
    fn live_index_charts_match_the_table() {
        use crate::analysis::contributions;
        use crate::indices::Metric;
        use opentern_data::overview::Period;
        let mut d = Driver::live("analysis-live");
        for (name, syms) in [
            (
                "Banks",
                json!([
                    "NSE:HDFCBANK",
                    "NSE:ICICIBANK",
                    "NSE:SBIN",
                    "NSE:KOTAKBANK",
                    "NSE:AXISBANK"
                ]),
            ),
            ("IT", json!(["NSE:TCS", "NSE:INFY", "NSE:HCLTECH", "NSE:WIPRO"])),
            ("US Tech", json!(["AAPL", "MSFT", "NVDA", "GOOGL"])),
        ] {
            ok(&call(
                &mut d,
                "custom_index",
                json!({"action": "create", "name": name, "symbols": syms}),
            ));
        }
        d.app.layout.tab = Some(crate::shell::Tab::Indices);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(240);
        loop {
            d.frame(vec![]);
            let tickers: Vec<String> = d.app.indices.defs.iter().map(|x| x.ticker.clone()).collect();
            let done = tickers.iter().all(|t| {
                d.app.indices.by_ticker(t).is_some_and(|x| x.ready())
                    && d.app.index_board(t).is_some_and(|b| b.waiting == 0)
            });
            if done {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "indices never loaded");
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let pairs = [
            (Metric::Ret1M, Period::Month),
            (Metric::Ret3M, Period::Quarter),
            (Metric::Ret6M, Period::HalfYear),
            (Metric::Ret1Y, Period::Year),
        ];
        let mut bad = Vec::new();
        let tickers: Vec<String> = d.app.indices.defs.iter().map(|x| x.ticker.clone()).collect();
        for t in &tickers {
            let board = d.app.index_board(t).unwrap();
            let set = d.app.indices.index_set(t).unwrap();
            let bench = set.bench.as_ref().unwrap();
            println!("{t}: {} members", set.items.len());
            for it in &set.items {
                let row = board.rows.iter().find(|r| r.symbol.id == it.key).unwrap();
                for (m, p) in pairs {
                    let (a, b) = (it.change(p), row.values.get(&m).copied().unwrap_or(f64::NAN));
                    if a.is_finite() != b.is_finite() || (a.is_finite() && (a - b).abs() > 1e-6) {
                        bad.push(format!("{t} {} {}: chart {a:.4} table {b:.4}", it.key, p.label()));
                    }
                }
                let day = it.change(Period::Day);
                if (day - row.change).abs() > 1e-6 {
                    bad.push(format!("{t} {} 1D: chart {day:.4} table {:.4}", it.key, row.change));
                }
            }
            for (m, p) in pairs {
                let (a, b) = (bench.change(p), board.index.get(&m).copied().unwrap_or(f64::NAN));
                if a.is_finite() != b.is_finite() || (a.is_finite() && (a - b).abs() > 1e-6) {
                    bad.push(format!("{t} index {}: chart {a:.4} table {b:.4}", p.label()));
                }
            }
            for p in Period::ALL {
                let sum: f64 = contributions(&set, p).iter().map(|c| c.1).sum();
                println!(
                    "  {:>3}  index {:+7.2}%  contributions {:+7.2}%",
                    p.label(),
                    bench.change(p),
                    sum
                );
            }
        }
        let cmp = d.app.indices.compare_set();
        for it in &cmp.items {
            let board = d.app.index_board(&it.key).unwrap();
            for (m, p) in pairs {
                let (a, b) = (it.change(p), board.index.get(&m).copied().unwrap_or(f64::NAN));
                if a.is_finite() != b.is_finite() || (a.is_finite() && (a - b).abs() > 1e-6) {
                    bad.push(format!("compare {} {}: chart {a:.4} table {b:.4}", it.key, p.label()));
                }
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// Every chart, on an index, on Compare and on the market overview,
    /// at a day and a year: drawn, hovered all over and clicked, with
    /// clicks landing where they should.
    #[test]
    fn every_chart_draws_hovers_and_clicks() {
        use crate::analysis::Chart;
        use crate::indices::View;
        use opentern_data::overview::{Market, Period};
        let mut d = Driver::new("analysis-charts");
        for (name, syms) in [
            ("Big Tech", json!(["AAPL", "NVDA", "MSFT", "QQQ"])),
            ("Funds", json!(["SPY", "QQQ"])),
        ] {
            ok(&call(
                &mut d,
                "custom_index",
                json!({"action": "create", "name": name, "symbols": syms, "weighting": "equal"}),
            ));
        }
        let sweep = |d: &mut Driver| {
            for y in (40..900).step_by(37) {
                for x in (0..1400).step_by(53) {
                    d.move_to(egui::pos2(x as f32, y as f32));
                }
            }
        };
        for compare in [false, true] {
            for c in Chart::ALL {
                if compare && c == Chart::Contribution {
                    continue;
                }
                for p in [Period::Day, Period::Year] {
                    d.app.layout.tab = Some(crate::shell::Tab::Indices);
                    d.app.indices.compare = compare;
                    d.app.indices.map = false;
                    d.app.indices.period = p;
                    if !compare {
                        d.app.indices.open = d.app.indices.defs.first().map(|x| x.ticker.clone());
                    }
                    d.app.indices.view = View::of(Some(c));
                    d.frame(vec![]);
                    sweep(&mut d);
                }
            }
        }
        // Compare follows the index page's chart; Contribution shows the
        // table there and stays picked for the index.
        d.app.indices.compare = true;
        d.app.indices.view = View::of(Some(Chart::Rotation));
        assert_eq!(d.app.compare_view(), View::Chart(Chart::Rotation));
        d.app.indices.view = View::of(Some(Chart::Contribution));
        assert_eq!(d.app.compare_view(), View::Table);
        d.frame(vec![]);
        assert_eq!(d.app.indices.view, View::Chart(Chart::Contribution));
        // The market: by sector, then one sector's stocks.
        d.app.set_overview(true);
        d.wait(|a| a.overview.boards.contains_key(&Market::Us));
        for sector in [None, Some("Technology")] {
            for c in [
                Chart::Performance,
                Chart::Ranking,
                Chart::Returns,
                Chart::Rotation,
                Chart::Correlation,
                Chart::Contribution,
            ] {
                for p in [Period::Day, Period::Month] {
                    d.app.set_overview(true);
                    d.app.overview.sector = sector.map(str::to_string);
                    d.app.overview.chart = Some(c);
                    d.app.overview.period = p;
                    d.frame(vec![]);
                    sweep(&mut d);
                }
            }
        }
        // A chart opened from All: Esc goes back to All, then out.
        d.app.set_overview(true);
        d.app.overview.sector = None;
        d.app.overview.chart = Some(Chart::Ranking);
        d.app.overview.from_all = true;
        d.frame(vec![]);
        d.key(egui::Key::Escape, egui::Modifiers::NONE);
        assert_eq!(d.app.overview.chart, Some(Chart::All));
        assert!(d.app.layout.overview, "still open");
        d.key(egui::Key::Escape, egui::Modifiers::NONE);
        assert!(!d.app.layout.overview, "All: Esc leaves");
        // The same in the Indices tab.
        d.app.layout.tab = Some(crate::shell::Tab::Indices);
        d.app.indices.compare = true;
        d.app.indices.view = View::Chart(Chart::Rotation);
        d.app.indices.from_all = true;
        d.frame(vec![]);
        d.key(egui::Key::Escape, egui::Modifiers::NONE);
        assert_eq!(d.app.indices.view, View::Chart(Chart::All));
        // A sector's bar in Leaders and laggards zooms into it.
        d.app.set_overview(true);
        d.app.overview.sector = None;
        d.app.overview.chart = Some(Chart::Ranking);
        for _ in 0..60 {
            d.frame(vec![]);
        }
        let first = d
            .text_rect("Technology")
            .or_else(|| d.text_rect("Finance"))
            .expect("a sector's name");
        d.click(first.center());
        assert!(d.app.overview.sector.is_some(), "a click on a sector zooms into it");
        // The heatmap button brings the map back.
        d.app.overview.chart = Some(Chart::Performance);
        d.frame(vec![]);
        assert!(d.app.layout.overview);
    }

    #[test]
    fn indices_search_and_the_map_toggle() {
        use egui::{Key, Modifiers};
        let mut d = Driver::new("indices-search");
        for (name, syms) in [
            ("Big Tech", json!(["AAPL", "NVDA"])),
            ("Chips", json!(["NVDA", "SPY"])),
            ("Funds", json!(["SPY", "QQQ"])),
        ] {
            ok(&call(
                &mut d,
                "custom_index",
                json!({"action": "create", "name": name, "symbols": syms, "weighting": "equal"}),
            ));
        }
        d.app.layout.tab = Some(crate::shell::Tab::Indices);
        d.app.indices.compare = true;
        d.frame(vec![]);
        // The search square sits on Compare's row, to its right.
        let compare = d.text_rect("Compare").expect("Compare card");
        let glass = d
            .text_rects(crate::icons::ph::MAGNIFYING_GLASS)
            .into_iter()
            .find(|r| (r.center().y - compare.center().y).abs() < 4.0 && r.left() > compare.right())
            .expect("search button");
        d.click(glass.center());
        assert_eq!(d.app.indices.search.as_deref(), Some(""));
        d.frame(vec![egui::Event::Text("chi".into())]);
        d.frame(vec![]);
        // In the list (left of where the board starts); the board's
        // Compare table names every index.
        let list_edge = glass.right() + 20.0;
        let in_list = |d: &mut Driver, name: &str| d.text_rects(name).iter().any(|r| r.left() < list_edge);
        assert!(in_list(&mut d, "Chips"));
        assert!(!in_list(&mut d, "Big Tech"));
        assert!(!in_list(&mut d, "Funds"));
        d.key(Key::Escape, Modifiers::NONE);
        assert!(d.app.indices.search.is_none());
        assert!(in_list(&mut d, "Big Tech"));

        // The map button toggles, and closing it returns to Compare.
        let compare = d.text_rect("Compare").unwrap();
        let plus = d
            .text_rects(crate::icons::ph::PLUS)
            .into_iter()
            .find(|r| r.bottom() < compare.top() && r.left() < 400.0 && r.top() > crate::workspaces::BAR_H)
            .expect("new index button");
        let map = plus.center() - egui::vec2(30.0, 0.0);
        d.click(map);
        assert!(d.app.indices.map);
        d.click(map);
        assert!(!d.app.indices.map);
        assert!(d.app.indices.compare);
    }

    #[test]
    fn the_agent_reads_seasonality_and_runs_custom_indices() {
        let mut d = Driver::new("agent-markets");
        let r = ok(&call(&mut d, "seasonality", json!({})));
        let v: Value = serde_json::from_str(&r).unwrap();
        assert!(!v["returns_pct"].as_array().unwrap().is_empty(), "{r}");
        assert_eq!(v["per_column"].as_array().unwrap().len(), 13);
        let newest = v["years_available"][1].as_i64().unwrap();
        let r = ok(&call(
            &mut d,
            "seasonality",
            json!({"from_year": newest, "to_year": newest}),
        ));
        let v: Value = serde_json::from_str(&r).unwrap();
        assert_eq!(v["returns_pct"].as_array().unwrap().len(), 1, "{r}");
        assert_eq!(d.app.seasonal.range, Some((newest as i16, newest as i16)));

        // Make an index, read its board, change it, compare, delete.
        let r = ok(&call(
            &mut d,
            "custom_index",
            json!({"action": "create", "name": "Big Tech", "symbols": ["AAPL", "NVDA", "NOSUCHTHINGXYZ"], "weighting": "equal"}),
        ));
        assert!(r.contains("No match for: NOSUCHTHINGXYZ"), "{r}");
        let v: Value = serde_json::from_str(r.split_once('\n').unwrap().1).unwrap();
        assert_eq!(v["members"].as_array().unwrap().len(), 2, "{r}");
        assert!(v["value"].as_f64().is_some(), "{r}");
        assert!(d.app.indices.defs[0].ready());
        let r = ok(&call(
            &mut d,
            "custom_index",
            json!({"action": "get", "name": "BIGTECH"}),
        ));
        assert!(r.contains("\"P/E\""), "{r}");
        // Untick a member: still listed, left out, the index rebuilt.
        let r = ok(&call(
            &mut d,
            "custom_index",
            json!({"action": "exclude", "name": "Big Tech", "symbols": ["NVDA"]}),
        ));
        assert!(r.contains("\"left_out\":true"), "{r}");
        assert!(d.app.indices.defs[0].ready());
        assert_eq!(d.app.indices.defs[0].segments[0].members.len(), 1);
        let r = call(
            &mut d,
            "custom_index",
            json!({"action": "exclude", "name": "Big Tech", "symbols": ["AAPL"]}),
        );
        assert!(r["isError"].as_bool().unwrap_or(false), "the last member stays");
        ok(&call(
            &mut d,
            "custom_index",
            json!({"action": "include", "name": "Big Tech", "symbols": ["NVDA"]}),
        ));
        assert_eq!(d.app.indices.defs[0].segments[0].members.len(), 2);
        let r = ok(&call(
            &mut d,
            "custom_index",
            json!({"action": "get", "name": "Big Tech"}),
        ));
        assert!(r.contains("history_years") && !r.contains("index_starts"), "{r}");
        ok(&call(
            &mut d,
            "custom_index",
            json!({"action": "edit", "name": "Big Tech", "remove": ["NVDA"], "new_name": "Apple only"}),
        ));
        assert_eq!(d.app.indices.defs[0].name, "Apple only");
        assert_eq!(d.app.indices.defs[0].members.len(), 1);
        ok(&call(
            &mut d,
            "custom_index",
            json!({"action": "rebalance", "name": "Apple only"}),
        ));
        let r = call(&mut d, "custom_index", json!({"action": "open", "name": "compare"}));
        assert!(r["isError"].as_bool().unwrap_or(false), "one index can't be compared");
        ok(&call(
            &mut d,
            "custom_index",
            json!({"action": "open", "name": "Apple only", "view": "map"}),
        ));
        assert_eq!(d.app.layout.tab, Some(crate::shell::Tab::Indices));
        assert!(ok(&call(&mut d, "custom_index", json!({"action": "compare"}))).contains("Apple only"));
        ok(&call(
            &mut d,
            "custom_index",
            json!({"action": "delete", "name": "Apple only"}),
        ));
        assert!(d.app.indices.defs.is_empty());
    }

    /// The Calendar and Order flow tools read what the panels show.
    #[test]
    fn the_agent_reads_the_calendar_and_order_flow() {
        let mut d = Driver::new("agent-calendar-flow");
        d.wait(|a| !a.chart.bars.is_empty());
        let cal: Value = serde_json::from_str(&ok(&call(&mut d, "calendar", json!({"days": 365})))).unwrap();
        let markets: Vec<&str> = cal["holidays"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| m["market"].as_str())
            .collect();
        assert_eq!(markets, ["US", "India"]);
        assert!(
            !cal["holidays"][0]["days"].as_array().unwrap().is_empty(),
            "a year has US holidays"
        );
        assert!(
            cal["corporate"].as_str().unwrap().starts_with("None"),
            "a coin has no dividends"
        );
        let cal: Value =
            serde_json::from_str(&ok(&call(&mut d, "calendar", json!({"markets": ["Hong Kong", "nse"]})))).unwrap();
        assert_eq!(cal["holidays"][0]["market"], "Hong Kong");
        assert_eq!(cal["holidays"][1]["market"], "India");
        let bad = call(&mut d, "calendar", json!({"markets": ["Atlantis"]}));
        assert!(bad["isError"].as_bool().unwrap_or(false));

        // The feed starts for the read (the panel is closed) and is waited for.
        assert!(d.app.layout.widget != Some(crate::shell::Widget::Dom));
        let book: Value =
            serde_json::from_str(&ok(&call(&mut d, "order_flow", json!({"action": "book", "levels": 5})))).unwrap();
        assert_eq!(book["bids"].as_array().unwrap().len(), 5);
        assert_eq!(book["asks"].as_array().unwrap().len(), 5);
        let (bid, ask) = (
            book["bids"][0]["price"].as_f64().unwrap(),
            book["asks"][0]["price"].as_f64().unwrap(),
        );
        assert!(bid < ask, "{bid} < {ask}");
        assert!(book["bids"][1]["price"].as_f64().unwrap() < bid, "best first");
        let total = book["bids"][4]["total"].as_f64().unwrap();
        let sum: f64 = book["bids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["amount"].as_f64().unwrap())
            .sum();
        assert!((total - sum).abs() < 1e-6, "running total {total} vs {sum}");
        for action in ["delta", "traded", "trades"] {
            let v: Value = serde_json::from_str(&ok(&call(&mut d, "order_flow", json!({"action": action})))).unwrap();
            assert!(v["totals"].is_object(), "{action}: {v}");
        }
        let bad = call(&mut d, "order_flow", json!({"action": "delta", "window": "2h"}));
        assert!(bad["isError"].as_bool().unwrap_or(false));
        ok(&call(&mut d, "order_flow", json!({"action": "open", "tab": "delta"})));
        assert_eq!(d.app.layout.widget, Some(crate::shell::Widget::Dom));
        assert_eq!(d.app.panics, 0);
    }

    /// The agent draws the newer tools: a Schiff pitchfork with levels, a
    /// regression with its deviation, a line with stats, patterns by
    /// their points; wrong options are refused plainly.
    #[test]
    fn the_agent_draws_patterns_and_pitchfork_styles() {
        use crate::chart::draw::{Fork, Tool};
        let mut d = Driver::new("agent-patterns");
        d.wait(|a| a.chart.bars.len() > 60);
        let pt = |k: i64, p: &str| json!({"bars_ago": k, "price": p});
        let r = ok(&call(
            &mut d,
            "drawings",
            json!({"action": "add", "drawings": [
                {"tool": "pitchfork", "points": [pt(40, "low"), pt(30, "high"), pt(20, "low")],
                 "pitchfork_style": "modified_schiff", "levels": [0.5, 1], "background": true},
                {"tool": "regression_trend", "points": [pt(50, "close"), pt(5, "close")], "deviation": 1.5},
                {"tool": "trend_line", "points": [pt(30, "low"), pt(3, "high")], "stats": true},
                {"tool": "head_shoulders", "points": [pt(40, "low"), pt(35, "high"), pt(30, "low"), pt(25, "high"), pt(20, "low"), pt(15, "high"), pt(10, "low")]},
                {"tool": "elliott_impulse", "points": [pt(30, "low"), pt(25, "high"), pt(20, "low"), pt(15, "high"), pt(10, "low"), pt(5, "high")]},
                {"tool": "elliott_correction", "points": [pt(30, "high"), pt(25, "low"), pt(20, "high"), pt(15, "low")]},
                {"tool": "elliott_triangle", "points": [pt(30, "high"), pt(26, "low"), pt(22, "high"), pt(18, "low"), pt(14, "high"), pt(10, "low")]},
                {"tool": "xabcd", "points": [pt(30, "low"), pt(25, "high"), pt(20, "low"), pt(15, "high"), pt(10, "low")]},
                {"tool": "abcd", "points": [pt(30, "low"), pt(25, "high"), pt(20, "low"), pt(15, "high")]},
                {"tool": "fib_time_zone", "points": [pt(40, "low"), pt(35, "low")], "levels": [0, 1, 2, 3, 5]},
                {"tool": "callout", "points": [pt(10, "high"), pt(5, "high")], "text": "Breakout"},
                {"tool": "price_label", "points": [pt(2, "close")]},
                {"tool": "flat_top_bottom", "points": [pt(30, "low"), pt(10, "low"), pt(30, "high")]},
                {"tool": "highlighter", "points": [pt(30, "high"), pt(20, "high"), pt(10, "high")]}
            ]}),
        ));
        assert!(r.contains("added"), "{r}");
        let ds = &d.app.chart.drawings;
        assert_eq!(ds.len(), 14);
        assert_eq!(ds[0].style.fork, Fork::ModifiedSchiff);
        assert!(ds[0].style.background);
        assert_eq!(ds[0].style.levels.as_ref().map(|l| l.len()), Some(2));
        assert_eq!(
            ds[0].style.levels.as_ref().unwrap()[0].color,
            opentern_series::Rgba::hex(0x089981)
        );
        assert_eq!(ds[1].style.deviation(), 1.5);
        assert!(ds[2].style.stats);
        assert_eq!(ds[3].tool, Tool::HeadShoulders);
        let list = ok(&call(&mut d, "drawings", json!({"action": "list"})));
        assert!(list.contains("\"pitchfork_style\":\"modified_schiff\""), "{list}");
        assert!(list.contains("\"deviation\":1.5"), "{list}");

        for (bad, says) in [
            (
                json!({"tool": "pitchfork", "points": [pt(40, "low"), pt(30, "high"), pt(20, "low")], "pitchfork_style": "inside"}),
                "pitchfork_style is",
            ),
            (
                json!({"tool": "head_shoulders", "points": [pt(40, "low"), pt(30, "high")]}),
                "7 points",
            ),
            (
                json!({"tool": "rectangle", "points": [pt(40, "low"), pt(30, "high")], "stats": true}),
                "stats is for",
            ),
        ] {
            let r = call(&mut d, "drawings", json!({"action": "add", "drawings": [bad]}));
            let t = r["content"][0]["text"].as_str().unwrap_or("");
            assert!(r["isError"].as_bool().unwrap_or(false) && t.contains(says), "{t}");
        }
        assert_eq!(d.app.chart.drawings.len(), 14);
    }
}
