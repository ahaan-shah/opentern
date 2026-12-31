//! The agent takes back what it did (the `undo` tool). Before a tool call
//! that changes something, what it may change is kept ([`Kept`]); once the
//! call is answered, what really changed goes on the chat's list. Undoing
//! puts that back, newest first, and refuses when somebody changed the same
//! thing since (it would be lost).
//!
//! Not covered: workspaces, saved layouts, paper orders, the Strategy Lab
//! and files. Where the chart is scrolled to isn't a change.

use super::control::{flag, num, st};
use super::tools::{error, pretty, text};
use crate::app::App;
use crate::chart::draw::Drawing;
use crate::chart::style::ChartStyle;
use crate::chart::{SavedStudy, StudyTemplate};
use crate::screener::ScreenSetup;
use crate::shell::{Tab, Widget};
use crate::theme::Theme;
use crate::watchlists::{Flagged, Watchlist};
use opentern_core::{Symbol, Timeframe};
use opentern_engine::alerts::{Alert, Also};
use serde_json::{Value, json};

/// How many changes back a run of the app remembers.
const MOST: usize = 60;

/// The template kinds the agent saves and deletes (drawings' are kept by
/// the `drawings` tool).
const TEMPLATES: [&str; 3] = ["chart", "indicators", "screener"];

/// A chart's look as it's kept: the style, the one its workspace gave it,
/// and whether it's the chart's own.
type ChartLook = (ChartStyle, Option<ChartStyle>, bool);

/// Every chart's look, and the app's.
#[derive(Clone, PartialEq)]
pub struct Look {
    workspace: usize,
    theme: &'static str,
    red_up: bool,
    /// The look new charts get.
    app: Option<ChartStyle>,
    /// The charts on screen, by key; the ones a smaller grid hides; and each
    /// other workspace's.
    charts: Vec<(u64, ChartLook)>,
    hidden: Vec<(ChartStyle, bool)>,
    others: Vec<Vec<(ChartStyle, bool)>>,
}

/// A template: its kind, name and JSON.
type Saved = (String, String, String);

/// Something a tool call may change, as it was.
#[derive(Clone)]
pub enum Kept {
    Studies {
        chart: u64,
        set: StudyTemplate,
    },
    Drawings {
        chart: u64,
        symbol: String,
        list: Vec<Drawing>,
    },
    Series {
        chart: u64,
        symbol: Symbol,
        tf: Timeframe,
    },
    Look(Box<Look>),
    Lists {
        lists: Vec<Watchlist>,
        open: usize,
        flags: Vec<Flagged>,
    },
    Screen(Box<ScreenSetup>),
    Alerts(Vec<Alert>),
    Panel {
        tab: Option<Tab>,
        height: f32,
        max: bool,
        widget: Option<Widget>,
        width: f32,
        overview: Overview,
    },
    /// The desk's panels: a desk of the user's own, or where the main one's
    /// docks are.
    Desk {
        id: u64,
        tree: Box<crate::desk::Node>,
    },
    Templates(Vec<Saved>),
    /// Saved input presets, and the properties of these strategies (file,
    /// overrides), which a preset sets too.
    Presets {
        list: Vec<Saved>,
        props: Vec<(String, Value)>,
    },
}

/// The market overview, as it's shown.
#[derive(Clone, PartialEq)]
pub struct Overview {
    open: bool,
    market: opentern_data::overview::Market,
    period: opentern_data::overview::Period,
    chart: Option<crate::analysis::Chart>,
    sector: Option<String>,
    lines: std::collections::HashMap<String, bool>,
}

/// What makes an indicator the same one: what its settings dialog sets.
/// Not the volume bars' colours or the look's version, which follow the
/// chart by themselves.
fn study_key(s: &SavedStudy) -> impl PartialEq + '_ {
    let l = &s.look;
    let mut plots = l.plots.clone();
    for p in plots.iter_mut().filter(|p| l.bar_colors.as_ref() == Some(&p.colors)) {
        p.colors.clear();
    }
    (
        (&s.id, &s.inputs, s.visible, s.pane, s.range),
        (plots, &l.hlines, &l.fills, l.labels_on_scale, l.precision, l.intervals),
    )
}

/// An alert without what firing changes.
fn alert_key(a: &Alert) -> Alert {
    Alert {
        fired: 0,
        last_fired: None,
        failures: Vec::new(),
        sym: None,
        study_spec: None,
        more: (a.more.iter())
            .map(|m| Also {
                condition: m.condition.clone(),
                study_spec: None,
            })
            .collect(),
        ..a.clone()
    }
}

impl Kept {
    /// The chart it's on, for what belongs to one.
    fn chart(&self) -> Option<u64> {
        match self {
            Kept::Studies { chart, .. } | Kept::Drawings { chart, .. } | Kept::Series { chart, .. } => Some(*chart),
            _ => None,
        }
    }

    fn same(&self, other: &Kept) -> bool {
        match (self, other) {
            (Kept::Studies { set: a, .. }, Kept::Studies { set: b, .. }) => {
                a.studies.iter().map(study_key).eq(b.studies.iter().map(study_key))
            }
            (Kept::Drawings { symbol: s, list: a, .. }, Kept::Drawings { symbol: r, list: b, .. }) => s == r && a == b,
            (Kept::Series { symbol: s, tf: a, .. }, Kept::Series { symbol: r, tf: b, .. }) => s.id == r.id && a == b,
            (Kept::Look(a), Kept::Look(b)) => a == b,
            (
                Kept::Lists { lists, open, flags },
                Kept::Lists {
                    lists: l,
                    open: o,
                    flags: f,
                },
            ) => lists == l && open == o && flags == f,
            (Kept::Screen(a), Kept::Screen(b)) => a == b,
            (Kept::Alerts(a), Kept::Alerts(b)) => a.iter().map(alert_key).eq(b.iter().map(alert_key)),
            (
                Kept::Panel {
                    tab,
                    height,
                    max,
                    widget,
                    width,
                    overview,
                },
                Kept::Panel {
                    tab: t,
                    height: h,
                    max: m,
                    widget: w,
                    width: x,
                    overview: o,
                },
            ) => tab == t && height == h && max == m && widget == w && width == x && overview == o,
            (Kept::Desk { id, tree, .. }, Kept::Desk { id: i, tree: t, .. }) => id == i && tree.plain() == t.plain(),
            (Kept::Templates(a), Kept::Templates(b)) => a == b,
            (Kept::Presets { list, props }, Kept::Presets { list: l, props: p }) => list == l && props == p,
            _ => false,
        }
    }

    /// Its name in an answer.
    fn name(&self) -> &'static str {
        match self {
            Kept::Studies { .. } => "the indicators",
            Kept::Drawings { .. } => "the drawings",
            Kept::Series { .. } => "the symbol or interval",
            Kept::Look(_) => "the look",
            Kept::Lists { .. } => "the watchlists",
            Kept::Screen(_) => "the screener's setup",
            Kept::Alerts(_) => "the alerts",
            Kept::Panel { .. } => "the panels",
            Kept::Desk { .. } => "the desk",
            Kept::Templates(_) => "the templates",
            Kept::Presets { .. } => "the presets or the strategy's settings",
        }
    }
}

/// A call under way.
pub struct Doing {
    chat: u64,
    request: String,
    id: Value,
    what: String,
    before: Vec<Kept>,
}

/// A change that can be taken back: what it changed, before and after.
pub struct Undo {
    chat: u64,
    what: String,
    changed: Vec<(Kept, Kept)>,
}

#[derive(Clone, Copy)]
enum Area {
    Studies,
    Drawings,
    Series,
    Look,
    Lists,
    Screen,
    Alerts,
    Panel,
    Desk,
    Templates,
    Presets,
}

/// What a tool may change.
fn areas(tool: &str, a: &Value) -> &'static [Area] {
    use Area::*;
    match (tool, st(a, "action")) {
        (_, "list" | "get" | "show" | "view" | "results" | "themes" | "templates") if tool != "indicator" => &[],
        ("add_indicator" | "add_script_to_chart" | "remove_from_chart", _) => &[Studies],
        ("indicator", "defaults") => &[Studies, Presets],
        ("indicator", act) if act != "get" => &[Studies],
        ("drawings", _) => &[Drawings],
        ("open_symbol" | "set_timeframe", _) => &[Series],
        ("chart_view", "chart_type" | "alert_lines") => &[Look],
        ("chart_view", "indicator_template") => &[Studies],
        ("appearance", _) => &[Look],
        ("templates", "apply") => &[Studies, Look, Screen],
        ("templates", _) => &[Templates],
        ("watchlist", _) => &[Lists],
        ("screener", "to_watchlist") => &[Lists],
        ("screener", _) => &[Screen],
        ("alerts", _) => &[Alerts],
        ("strategy_settings", _) if a.get("range").is_some() => &[Studies],
        ("open_panel" | "market_overview", _) => &[Panel],
        ("desk", "add" | "move" | "remove" | "resize") => &[Desk, Panel],
        _ => &[],
    }
}

impl App {
    /// The theme in use, or the one it's changing to.
    pub(crate) fn theme_now(&self) -> Theme {
        Theme {
            red_up: self.store.settings().red_up,
            ..Theme::by_name(self.theme.target_name())
        }
    }

    /// The place of the chart with this key (`Chart::key`), if it's on screen.
    fn chart_at(&self, id: u64) -> Option<usize> {
        if self.chart.key == id {
            return Some(self.active);
        }
        self.slots
            .iter()
            .position(|s| s.as_ref().is_some_and(|s| s.chart.key == id))
    }

    /// Where the chart with this key is, when it isn't on screen but comes
    /// back as itself: in another workspace, or hidden by a smaller grid.
    fn chart_away(&mut self, id: u64) -> Option<String> {
        let current = self.ws.current;
        let holds = |w: &crate::workspaces::Ws| w.saved.as_ref().is_some_and(|s| s.all_charts().any(|c| c.key == id));
        let there = (self.ws.list.iter().enumerate()).position(|(i, w)| i != current && holds(w));
        if let Some(i) = there {
            return Some(format!("in workspace {}; switch to it first.", i + 1));
        }
        let hidden = self.multi.hidden().any(|c| c.key == id);
        hidden.then(|| "on a chart this grid has no room for; pick a bigger grid first.".to_string())
    }

    fn keep(&mut self, area: Area, chart: u64) -> Option<Kept> {
        let at = self.chart_at(chart);
        Some(match area {
            Area::Studies => Kept::Studies {
                chart,
                set: self.with_slot(at?, |a| StudyTemplate {
                    version: 1,
                    studies: a.chart.saved_studies(),
                    panes: a.chart.panes.clone(),
                })?,
            },
            Area::Drawings => self.with_slot(at?, |a| Kept::Drawings {
                chart,
                symbol: a.chart.symbol.id.clone(),
                list: a.chart.drawings.clone(),
            })?,
            Area::Series => self.with_slot(at?, |a| Kept::Series {
                chart,
                symbol: a.chart.symbol.clone(),
                tf: a.chart.tf,
            })?,
            Area::Look => Kept::Look(Box::new(self.keep_look())),
            Area::Lists => Kept::Lists {
                lists: self.watchlists.clone(),
                open: self.active_list,
                flags: self.flags.clone(),
            },
            Area::Screen => Kept::Screen(Box::new(self.screener.setup.clone())),
            Area::Alerts => Kept::Alerts(self.alerts.list.iter().map(|(a, _)| a.clone()).collect()),
            Area::Panel => Kept::Panel {
                tab: self.layout.tab,
                height: self.layout.panel_h,
                max: self.panel_whole(),
                widget: self.layout.widget,
                width: self.layout.widget_w,
                overview: Overview {
                    open: self.layout.overview,
                    market: self.overview.market,
                    period: self.overview.period,
                    chart: self.overview.chart,
                    sector: self.overview.sector.clone(),
                    lines: self.overview.charts.shown.clone(),
                },
            },
            Area::Desk => {
                let tree = self.desk_kept(chart)?;
                Kept::Desk {
                    id: chart,
                    tree: Box::new(tree),
                }
            }
            Area::Templates => {
                let kinds = TEMPLATES.map(str::to_string);
                Kept::Templates(self.keep_templates(&kinds))
            }
            Area::Presets => {
                let runs = self.scripts.iter().filter(|r| r.kind == "strategy");
                Kept::Presets {
                    list: self.keep_templates(&self.store.template_kinds(crate::presets::KIND)),
                    props: runs
                        .map(|r| (r.file.clone(), self.strategy_overrides(&r.file)))
                        .collect(),
                }
            }
        })
    }

    fn keep_templates(&self, kinds: &[String]) -> Vec<Saved> {
        let of = |kind: &String| {
            let list = self.store.templates(kind).iter();
            let kind = kind.clone();
            list.map(move |t| (kind.clone(), t.name.clone(), t.json.clone()))
        };
        kinds.iter().flat_map(of).collect()
    }

    /// Templates as they were in `was`: those made since (they're in
    /// `then`) go, those changed or deleted come back.
    fn templates_back(&mut self, was: &[Saved], then: &[Saved]) {
        for (kind, name, _) in then {
            if !was.iter().any(|(k, n, _)| k == kind && n == name)
                && let Err(e) = self.store.delete_template(kind, name)
            {
                self.couldnt_save(e);
            }
        }
        for t in was.iter().filter(|t| !then.contains(t)) {
            if let Err(e) = self.store.save_template(&t.0, &t.1, &t.2) {
                self.couldnt_save(e);
            }
        }
    }

    /// Every look, in the theme's colours (a chart takes them when it's next
    /// drawn, which isn't a change).
    fn keep_look(&mut self) -> Look {
        let t = self.theme_now();
        let themed = |s: &ChartStyle| {
            let mut s = s.clone();
            s.follow_theme(&t);
            s
        };
        let mut charts = Vec::new();
        self.each_chart(|a| {
            let c = &a.chart;
            charts.push((
                c.key,
                (themed(&c.style), c.style_given.as_ref().map(themed), c.style_own),
            ));
        });
        let current = self.ws.current;
        let others = self.ws.list.iter().enumerate().map(|(i, w)| {
            let saved = w.saved.iter().filter(|_| i != current).flat_map(|s| s.all_charts());
            saved.map(|c| (themed(&c.style), c.own_style)).collect()
        });
        Look {
            workspace: current,
            theme: self.theme.target_name(),
            red_up: t.red_up,
            app: self.app_chart_look().as_ref().map(themed),
            others: others.collect(),
            hidden: self.multi.hidden().map(|c| (themed(&c.style), c.own_style)).collect(),
            charts,
        }
    }

    /// The same area as it is now; `None` when its chart is gone.
    fn keep_again(&mut self, k: &Kept) -> Option<Kept> {
        match k {
            Kept::Studies { chart, .. } => self.keep(Area::Studies, *chart),
            Kept::Drawings { chart, .. } => self.keep(Area::Drawings, *chart),
            Kept::Series { chart, .. } => self.keep(Area::Series, *chart),
            Kept::Look(_) => self.keep(Area::Look, 0),
            Kept::Lists { .. } => self.keep(Area::Lists, 0),
            Kept::Screen(_) => self.keep(Area::Screen, 0),
            Kept::Alerts(_) => self.keep(Area::Alerts, 0),
            Kept::Panel { .. } => self.keep(Area::Panel, 0),
            Kept::Desk { id, .. } => self.keep(Area::Desk, *id),
            Kept::Templates(_) => self.keep(Area::Templates, 0),
            Kept::Presets { props, .. } => Some(Kept::Presets {
                list: self.keep_templates(&self.store.template_kinds(crate::presets::KIND)),
                props: (props.iter())
                    .map(|(f, _)| (f.clone(), self.strategy_overrides(f)))
                    .collect(),
            }),
        }
    }

    /// Before a tool call runs. One that runs again once its bars are in
    /// keeps what it started from.
    pub(super) fn undo_before(&mut self, chat: u64, request: &str, id: &Value, tool: &str, a: &Value) {
        let areas = areas(tool, a);
        let known = |d: &Doing| d.chat == chat && d.request == request && d.id == *id;
        if areas.is_empty() || self.claude.doing.iter().any(known) {
            return;
        }
        let chart = match tool {
            "desk" => self.desk_asked(a),
            _ => self.chart.key,
        };
        let before = areas.iter().filter_map(|x| self.keep(*x, chart)).collect();
        let what = super::tool_label(tool, a, false).unwrap_or_else(|| tool.to_string());
        self.claude.doing.push(Doing {
            chat,
            request: request.to_string(),
            id: id.clone(),
            what,
            before,
        });
    }

    /// A tool call has its answer: what it changed can be taken back.
    pub(super) fn undo_after(&mut self, chat: u64, request: &str, id: &Value) {
        let known = |d: &Doing| d.chat == chat && d.request == request && d.id == *id;
        let Some(i) = self.claude.doing.iter().position(known) else {
            return;
        };
        let d = self.claude.doing.remove(i);
        let mut changed = Vec::new();
        for b in d.before {
            if let Some(now) = self.keep_again(&b)
                && !now.same(&b)
            {
                changed.push((b, now));
            }
        }
        if changed.is_empty() {
            return;
        }
        self.claude.undo.push(Undo {
            chat,
            what: d.what,
            changed,
        });
        if self.claude.undo.len() > MOST {
            self.claude.undo.remove(0);
        }
    }

    pub(super) fn tool_undo(&mut self, chat: u64, a: &Value) -> Value {
        let mine = |u: &&Undo| u.chat == chat;
        if st(a, "action") == "list" {
            let list: Vec<&str> = self
                .claude
                .undo
                .iter()
                .rev()
                .filter(mine)
                .map(|u| u.what.as_str())
                .collect();
            return pretty(&json!({"newest_first": list}));
        }
        let force = flag(a, "force") == Some(true);
        let steps = num(a, "steps").unwrap_or(1.0).clamp(1.0, MOST as f64) as usize;
        let mut done: Vec<String> = Vec::new();
        for _ in 0..steps {
            let Some(i) = self.claude.undo.iter().rposition(|u| u.chat == chat) else {
                break;
            };
            if let Err(e) = self.undo_check(i, force) {
                if done.is_empty() {
                    return error(e);
                }
                return text(format!("Took back: {}. Then stopped: {e}", done.join("; ")));
            }
            let u = self.claude.undo.remove(i);
            for (before, after) in &u.changed {
                self.put_back(before, after);
            }
            done.push(u.what);
        }
        if done.is_empty() {
            return error("There's nothing of yours in this chat to take back.");
        }
        text(format!("Took back: {}.", done.join("; ")))
    }

    /// Whether change `i` can go without losing anything newer.
    fn undo_check(&mut self, i: usize, force: bool) -> Result<(), String> {
        let u = &self.claude.undo[i];
        let what = u.what.clone();
        let after: Vec<Kept> = u.changed.iter().map(|(_, a)| a.clone()).collect();
        for k in after {
            let Some(now) = self.keep_again(&k) else {
                // Its chart may only be out of sight: the change can still go
                // once it's back.
                if let Some(where_) = k.chart().and_then(|c| self.chart_away(c)) {
                    return Err(format!("\"{what}\" was {where_}"));
                }
                self.claude.undo.remove(i);
                return Err(format!(
                    "\"{what}\" was on a chart that isn't on screen any more, so it can't be taken back."
                ));
            };
            // Even forced: put back here, it would land on this workspace's charts.
            if let (Kept::Look(a), Kept::Look(b)) = (&k, &now)
                && a.workspace != b.workspace
            {
                return Err(format!(
                    "\"{what}\" was in workspace {}; switch to it first.",
                    a.workspace + 1
                ));
            }
            // An alert's changes are put back one by one.
            if force || matches!(k, Kept::Alerts(_)) {
                continue;
            }
            if !now.same(&k) {
                return Err(format!(
                    "Since \"{what}\", {} changed again (by the user or another chat), and that would be lost. Ask the user, then call undo with \"force\": true.",
                    k.name()
                ));
            }
        }
        Ok(())
    }

    fn put_back(&mut self, before: &Kept, after: &Kept) {
        match before {
            Kept::Studies { chart, set } => {
                let Some(at) = self.chart_at(*chart) else { return };
                self.with_slot(at, |a| {
                    a.agent_adds_study();
                    a.chart.apply_study_template(set);
                    // The scripts' old runs go before they start again.
                    a.scripts.clear();
                    a.sync_scripts();
                });
            }
            Kept::Drawings { chart, symbol, list } => {
                let Some(at) = self.chart_at(*chart) else { return };
                self.with_slot(at, |a| {
                    if a.chart.symbol.id == *symbol {
                        a.chart.push_undo();
                        a.chart.drawings = list.clone();
                        a.chart.drawings_changed += 1;
                    }
                });
            }
            Kept::Series { chart, symbol, tf } => {
                let Some(at) = self.chart_at(*chart) else { return };
                self.activate(at);
                if self.chart.tf != *tf {
                    self.set_interval_synced(*tf);
                }
                if self.chart.symbol.id != symbol.id {
                    self.open_symbol_synced(symbol.clone());
                }
            }
            Kept::Look(l) => self.put_look_back(l),
            Kept::Lists { lists, open, flags } => {
                self.watchlists = lists.clone();
                self.active_list = (*open).min(self.watchlists.len().saturating_sub(1));
                self.save_watchlists();
                self.flags = flags.clone();
                self.save_flags();
            }
            Kept::Screen(s) => {
                let rows = |s: &ScreenSetup| (s.universe.clone(), s.tf.clone(), s.scripts.clone());
                let again = rows(s) != rows(&self.screener.setup);
                self.screener.setup = (**s).clone();
                self.screener.editing = None;
                self.save_screener();
                if again && self.layout.tab == Some(Tab::Screener) {
                    self.run_screener();
                }
            }
            Kept::Alerts(was) => {
                let Kept::Alerts(then) = after else { return };
                let of = |l: &[Alert], id: i64| l.iter().find(|a| a.id == id).cloned();
                // Made by the call: they go. Changed or deleted: as before.
                for a in then.iter().filter(|a| of(was, a.id).is_none()) {
                    self.delete_alert(a.id);
                }
                for a in was {
                    if of(then, a.id).is_none_or(|t| alert_key(&t) != alert_key(a)) {
                        self.save_alert(a.clone());
                    }
                }
            }
            Kept::Panel {
                tab,
                height,
                max,
                widget,
                width,
                overview,
            } => {
                let (o, v) = (&mut self.overview, overview.clone());
                (o.market, o.period, o.chart) = (v.market, v.period, v.chart);
                (o.sector, o.charts.shown) = (v.sector, v.lines);
                self.save_overview();
                if self.layout.overview != v.open {
                    self.set_overview(v.open);
                }
                let l = &mut self.layout;
                (l.tab, l.panel_h) = (*tab, *height);
                (l.widget, l.widget_w) = (*widget, *width);
                if let Some(t) = tab {
                    self.last_tab = *t;
                }
                if *max && !self.panel_whole() {
                    self.size_panel(super::control::PanelSize::Max);
                } else if !*max && self.panel_whole() {
                    self.leave_whole();
                }
            }
            Kept::Desk { id, tree, .. } => self.desk_back(*id, tree),
            Kept::Templates(was) => {
                let Kept::Templates(then) = after else { return };
                self.templates_back(was, then);
            }
            Kept::Presets { list, props } => {
                let Kept::Presets { list: then, .. } = after else {
                    return;
                };
                self.templates_back(list, then);
                for (file, over) in props {
                    if self.strategy_overrides(file) != *over {
                        self.set_strategy_overrides(file, over.clone());
                    }
                }
            }
        }
    }

    /// A chart as it is: symbol and interval, indicators, drawings.
    pub(crate) fn chart_kept(&mut self, key: u64) -> Vec<Kept> {
        let areas = [Area::Series, Area::Studies, Area::Drawings];
        areas.into_iter().filter_map(|a| self.keep(a, key)).collect()
    }

    /// What changed on a copy of the chart with key `to`, put on the chart
    /// itself.
    pub(crate) fn chart_took(&mut self, was: &[Kept], now: &[Kept], to: u64) {
        for (a, b) in was.iter().zip(now).filter(|(a, b)| !a.same(b)) {
            let mut b = b.clone();
            if let Kept::Studies { chart, .. } | Kept::Drawings { chart, .. } | Kept::Series { chart, .. } = &mut b {
                *chart = to;
            }
            self.put_back(&b, a);
        }
    }

    fn put_look_back(&mut self, l: &Look) {
        if self.store.settings().red_up != l.red_up {
            self.set_red_up(l.red_up);
        }
        if self.theme.target_name() != l.theme {
            let ctx = self.egui_ctx.clone();
            self.set_theme(&ctx, l.theme);
        }
        self.each_chart(|a| {
            if let Some((_, (style, given, own))) = l.charts.iter().find(|(key, _)| *key == a.chart.key) {
                a.set_chart_style(style.clone());
                a.chart.style_given = given.clone();
                a.chart.style_own = *own;
            }
        });
        for (c, (style, own)) in self.multi.hidden().zip(&l.hidden) {
            c.style = style.clone();
            c.own_style = *own;
        }
        let current = self.ws.current;
        for (i, w) in self.ws.list.iter_mut().enumerate().filter(|(i, _)| *i != current) {
            let Some(was) = l.others.get(i) else { continue };
            let charts = w.saved.iter_mut().flat_map(|s| s.all_charts_mut());
            for (c, (style, own)) in charts.zip(was) {
                c.style = style.clone();
                c.own_style = *own;
            }
        }
        if let Some(app) = &l.app {
            self.set_app_chart_look(app);
        } else if self.app_chart_look().is_some() {
            let mut own = ChartStyle::default();
            own.follow_theme(&self.theme_now());
            self.set_app_chart_look(&own);
        }
        self.ws.changed += 1;
        if self.layout_autosave {
            self.save_other_workspaces();
        }
    }

    /// Up and down colours the other way round, everywhere.
    pub(crate) fn set_red_up(&mut self, on: bool) {
        let mut s = self.store.settings().clone();
        s.red_up = on;
        if let Err(e) = self.store.set_settings(s) {
            self.couldnt_save(e);
        }
    }
}
