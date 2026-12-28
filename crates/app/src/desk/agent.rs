//! Desks and the agent: what it's told about the one the user is on, its
//! `desk` tool, and how its other tools keep to that desk. A tool whose
//! panel isn't there works out of sight, and its answer says so (`aside`).
//! A visit takes the user, the chat and the chart to a desk made for the
//! job; it comes back by itself once the agent is done.

use super::tree::{LAST, Place, Side, usual_place};
use super::{MAIN, Node, Piece};
use crate::app::App;
use crate::claude::control::{PanelPlan, PanelSize, Wait, Waiting, flag, norm, st};
use crate::claude::tools::{error, json_text, text};
use crate::claude::undo::Kept;
use crate::i18n::{tr, trf};
use crate::icons::ph;
use crate::motion;
use crate::shell::{SIDE_MIN, Tab, Widget};
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets as w;
use crate::workspaces::{UNTITLED, Ws};
use egui::{CornerRadius, Rect, Sense, Ui, pos2, vec2};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// How long the user sees what a visit came to before it goes back.
const LINGER: Duration = Duration::from_millis(2500);

/// The agent took the user to another desk for a job.
pub(crate) struct Visit {
    chat: u64,
    /// The window it's in.
    who: Option<u64>,
    /// The desks, by id, and the chart's key on each.
    home: (u64, u64),
    there: (u64, u64),
    /// The chart as it came: what changes on it goes home too.
    came: Vec<Kept>,
    /// The chat the user was in, and how much they had said in the agent's.
    was: (Option<u64>, usize),
    /// When the agent was done.
    over: Option<Instant>,
}

/// A desk that's to be gone, or in a window, before the call that asked for
/// it is answered.
#[derive(Clone, Debug)]
pub struct Settles {
    desk: u64,
    name: String,
    gone: bool,
    /// The chat was on it.
    along: bool,
}

/// Where a panel is asked to go.
#[derive(Clone, Copy, PartialEq)]
enum Spot {
    Side(Side),
    Tab,
}

/// A panel by the name an agent gives it.
pub(crate) fn piece_named(s: &str) -> Option<Piece> {
    let n = norm(s);
    let known = match n.as_str() {
        "" => return None,
        "chart" => Piece::Charts,
        "toolbar" | "topbar" => Piece::ChartBar,
        "drawingtoolbar" | "drawings" | "drawingbar" => Piece::DrawBar,
        "daterange" | "rangebar" | "ranges" => Piece::RangeBar,
        "claude" | "chat" | "codex" => Piece::Widget(Widget::Claude),
        "dom" | "orderbook" | "depth" => Piece::Widget(Widget::Dom),
        "watchlists" => Piece::Widget(Widget::Watchlist),
        "objects" | "datawindow" => Piece::Widget(Widget::ObjectTree),
        "movers" => Piece::Widget(Widget::Hotlists),
        "lab" | "optimizer" | "stratlab" => Piece::Tab(Tab::Lab),
        "report" | "tester" | "strategytester" => Piece::Tab(Tab::Report),
        "scripteditor" | "pineeditor" | "code" => Piece::Tab(Tab::Editor),
        "marketoverview" | "heatmap" => Piece::Overview,
        "customindices" | "index" => Piece::Tab(Tab::Indices),
        _ => {
            let named = |f: &dyn Fn(&str) -> bool| Piece::ALL.into_iter().find(|p| f(&norm(p.title())));
            return named(&|t| t == n).or_else(|| named(&|t| n.len() > 2 && t.starts_with(&n)));
        }
    };
    Some(known)
}

fn names() -> String {
    Piece::ALL.map(Piece::title).join(", ")
}

fn side_named(s: &str) -> Option<Side> {
    Some(match norm(s).as_str() {
        "left" => Side::Left,
        "right" | "side" => Side::Right,
        "top" | "above" | "up" => Side::Top,
        "bottom" | "below" | "under" | "down" => Side::Bottom,
        _ => return None,
    })
}

fn side_word(s: Option<Side>) -> &'static str {
    match s {
        None => "middle",
        Some(Side::Left) => "left",
        Some(Side::Right) => "right",
        Some(Side::Top) => "top",
        Some(Side::Bottom) => "bottom",
    }
}

fn spot_of(a: &Value) -> Result<Option<Spot>, String> {
    let s = ["where", "place", "side", "position"].map(|k| st(a, k));
    let Some(s) = s.into_iter().find(|s| !s.is_empty()) else {
        return Ok(None);
    };
    match norm(s).as_str() {
        "tab" | "tabs" | "tabbed" | "stack" | "with" => Ok(Some(Spot::Tab)),
        _ => match side_named(s) {
            Some(side) => Ok(Some(Spot::Side(side))),
            None => Err(format!("No place \"{s}\": left, right, top, bottom or tab.")),
        },
    }
}

/// A size as a share of the desk: 35, "35%" or 0.35.
fn share_of(a: &Value) -> Result<Option<f32>, String> {
    let said = match a.get("size") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) => s.trim().trim_end_matches('%').trim().parse::<f32>().ok(),
        Some(v) => v.as_f64().map(|v| v as f32),
    };
    match said {
        Some(v) if v > 0.0 && v < 1.0 => Ok(Some(v)),
        Some(v) if (1.0..100.0).contains(&v) => Ok(Some(v / 100.0)),
        _ => Err("size is a share of the desk in percent, like 35.".into()),
    }
}

/// The panel a word means on this desk: its name, or the side it's on
/// ("right", "middle"): that stack's front one.
fn found(tree: &Node, word: &str) -> Result<Piece, String> {
    if matches!(norm(word).as_str(), "middle" | "main" | "center" | "centre") {
        return tree.main_piece().ok_or_else(|| "The desk is empty.".to_string());
    }
    if let Some(side) = side_named(word) {
        let there = tree.fronts().into_iter().find(|(p, _)| tree.side_of(*p) == Some(side));
        return there
            .map(|(p, _)| p)
            .ok_or_else(|| format!("Nothing is at the {} of this desk.", side_word(Some(side))));
    }
    let p = piece_named(word).ok_or_else(|| format!("No panel \"{word}\". Panels: {}.", names()))?;
    match tree.has(p) {
        true => Ok(p),
        false => Err(format!("{} isn't on this desk.", p.title())),
    }
}

/// Why `p` can't go on a desk without charts.
fn needs_charts(p: Piece) -> String {
    format!(
        "{} is part of the charts' panel, so it goes only on a desk that has Charts: add Charts first (it brings the chart toolbar and the date ranges).",
        p.title()
    )
}

/// The place that comes to on `tree` for `p`.
fn place_on(tree: &Node, p: Piece, spot: Option<Spot>, beside: Option<Piece>) -> Result<Place, String> {
    if p.is_bar() {
        if spot == Some(Spot::Tab) {
            return Err(format!("{} is a bar: it goes along a side, not in a tab.", p.title()));
        }
        if p != Piece::DrawBar && (spot.is_some() || beside.is_some()) {
            return Err(format!(
                "{} is part of the charts' panel: it goes where they go.",
                p.title()
            ));
        }
    }
    let near = beside.and_then(|x| tree.path_of(x));
    let tab = |x: Piece| match x.is_bar() {
        true => Err(format!("{} is a bar and has no tabs.", x.title())),
        false => Ok(Place::Into(tree.path_of(x).unwrap_or_default(), LAST)),
    };
    match (spot, beside) {
        (None, None) => Ok(usual_place(Some(tree), p)),
        (None, Some(x)) if p.is_bar() => Ok(Place::Beside(tree.path_of(x).unwrap_or_default(), Side::Top)),
        (None | Some(Spot::Tab), Some(x)) => tab(x),
        (Some(Spot::Tab), None) => match usual_place(Some(tree), p) {
            into @ Place::Into(..) => Ok(into),
            _ => tab(tree.main_piece().unwrap_or(Piece::Charts)),
        },
        (Some(Spot::Side(s)), _) => {
            // A bar without a neighbour goes along the charts.
            let charts = tree.path_of(Piece::Charts).filter(|_| p.is_bar());
            Ok(Place::Beside(near.or(charts).unwrap_or_default(), s))
        }
    }
}

/// `tree` with these pieces of it somewhere else.
fn moved(tree: &Node, pieces: &[Piece], spot: Option<Spot>, beside: Option<Piece>) -> Result<Node, String> {
    let load = tree.carry(pieces);
    let going = load.pieces();
    let Some(mut rest) = tree.without_all(&going) else {
        return Err("It's all there is on the desk.".into());
    };
    // Beside one that's going too is beside another of its stack.
    let beside = match beside {
        Some(x) if going.contains(&x) => {
            let other = tree.stack_of(x).into_iter().find(|y| !going.contains(y));
            Some(other.ok_or("That's the panel that moves: name another one to put it beside.")?)
        }
        x => x,
    };
    let place = place_on(&rest, pieces[0], spot, beside)?;
    rest.place(load, &place);
    rest.tidy(false)
        .ok_or_else(|| "That leaves nothing on the desk.".into())
}

/// The way a panel put there is sized: across at a side, down above or
/// below.
fn way(tree: &Node, p: Piece, spot: Option<Spot>) -> Option<bool> {
    match spot {
        Some(Spot::Side(s)) => Some(s.across()),
        _ => tree.side_of(p).map(Side::across),
    }
}

/// What's on a desk, in a few words.
fn brief(tree: &Node) -> String {
    let stacks = tree.fronts().into_iter().map(|(front, folded)| {
        let mut all = tree.stack_of(front);
        all.retain(|p| *p != front);
        all.insert(0, front);
        let list: Vec<&str> = all.iter().map(|p| p.title()).collect();
        let folded = if folded { ", collapsed" } else { "" };
        format!("{}: {}{folded}", side_word(tree.side_of(front)), list.join(" + "))
    });
    stacks.collect::<Vec<_>>().join("; ")
}

fn panels(tree: &Node) -> String {
    let all = tree.pieces().into_iter().filter(|p| !p.is_bar());
    all.map(Piece::title).collect::<Vec<_>>().join(", ")
}

impl App {
    /// The desk has it, in sight or behind a tab. The main one has
    /// everything.
    pub(crate) fn on_desk(&self, p: Piece) -> bool {
        self.desk_tree().is_none_or(|n| n.has(p))
    }

    /// A call works in `p`: the user sees it there when the desk has it and
    /// nothing they look at goes for it. Otherwise it works out of sight, and
    /// the answer says so. (One asked to be shown is for `reveal`.)
    pub(crate) fn agent_opens(&mut self, chat: u64, p: Piece) {
        self.claude.aside.push((chat, p));
        if !self.on_desk(p) || self.in_the_way(p) {
            return;
        }
        match p {
            Piece::Tab(x) => {
                self.layout.tab = Some(x);
                self.last_tab = x;
            }
            Piece::Widget(x) => self.layout.widget = Some(x),
            _ => {}
        }
        if self.desk_tree().is_some() && !p.is_bar() {
            self.fold_panel(p, false);
        }
    }

    /// `open_panel` on a desk of the user's own, which has no bottom or side
    /// panel but tiles: what's asked for comes into sight where it is, or
    /// over the desk when it isn't on it.
    pub(crate) fn open_on_desk(&mut self, plan: PanelPlan) -> Value {
        let mut said = Vec::new();
        if plan.bottom {
            match plan.tab {
                None => said.push(self.put_drawer_away(true)),
                Some(x) => match self.open_sized(Piece::Tab(x), plan.size) {
                    Ok(s) => said.push(s),
                    Err(e) => return error(e),
                },
            }
        }
        match plan.widget {
            Some(Some(x)) => {
                if x == Widget::ObjectTree {
                    use crate::side::ObjTab;
                    self.side.obj_tab = if plan.data { ObjTab::Data } else { ObjTab::Tree };
                }
                if x == Widget::Watchlist && !self.widget_shows(x) {
                    self.show_flagged(None);
                }
                let share = plan.side.map(|w| w / self.egui_ctx.content_rect().width().max(1.0));
                match self.open_sized(Piece::Widget(x), share.map(PanelSize::Share)) {
                    Ok(s) => said.push(s),
                    Err(e) => return error(e),
                }
            }
            Some(None) => said.push(self.put_drawer_away(false)),
            None if plan.side.is_some() => {
                said.push("This desk has no side panel to size: desk resize sizes one of its panels.".into());
            }
            None => {}
        }
        text(said.join(" "))
    }

    fn open_sized(&mut self, p: Piece, size: Option<PanelSize>) -> Result<String, String> {
        self.reveal(p)?;
        let (title, on) = (p.title(), self.on_desk(p));
        let mut s = match on {
            true => format!("{title} is open, in front."),
            false => format!(
                "{title} is open over the desk, which doesn't have it and stays as it was (desk fold puts it away)."
            ),
        };
        match size {
            None => {}
            Some(_) if !on => s.push_str(" Its size there is the user's."),
            Some(PanelSize::Max) => {
                if self.desks.max.is_none() {
                    self.toggle_whole(p);
                }
                s.push_str(" It has the whole desk for now; desk restore brings the rest back.");
            }
            Some(PanelSize::Share(v)) => match self.size_on_desk(self.desks.current, p, None, v) {
                Ok(()) => s.push_str(&format!(
                    " It takes {}% of the desk's way it's sized in.",
                    (v * 100.0).round()
                )),
                Err(e) => s.push_str(&format!(" It keeps its size: {e}")),
            },
        }
        Ok(s)
    }

    /// The panel from below (or from the side) that's open over the desk.
    fn put_drawer_away(&mut self, below: bool) -> String {
        let open = match below {
            true => self.layout.tab.map(Piece::Tab),
            false => self.layout.widget.map(Piece::Widget),
        };
        match open.filter(|p| !self.on_desk(*p)) {
            Some(p) => {
                match below {
                    true => self.layout.tab = None,
                    false => self.layout.widget = None,
                }
                format!("{} is away.", p.title())
            }
            None => "Nothing is open over the desk; its own panels stay (desk fold or remove puts one away).".into(),
        }
    }

    /// An answer, with what the user didn't see (said once per chat, desk
    /// and panel).
    pub(crate) fn aside(&mut self, chat: u64, mut r: Value) -> Value {
        let mut mine = Vec::new();
        self.claude.aside.retain(|(c, p)| {
            if *c == chat {
                mine.push(*p);
            }
            *c != chat
        });
        let desk = self.desks.now();
        let (id, name) = (desk.id, desk.title());
        for p in mine {
            let title = p.title();
            if self.on_desk(p) {
                if let Some(why) = self.covered(p)
                    && self.claude.told.insert((chat, id, p))
                    && let Some(t) = r["content"][0]["text"].as_str()
                {
                    r["content"][0]["text"] = json!(format!(
                        "{t}\n\n(Done in the background: the user can't see {title} now, {why}. Give them the results here; desk unfold brings it forward if they'd want it.)"
                    ));
                }
                continue;
            }
            if !self.claude.told.insert((chat, id, p)) {
                continue;
            }
            let there = self.desks_with(p);
            let there = match there.first() {
                Some(d) => format!(" The desk \"{d}\" has it: desk visit takes them there."),
                None => String::new(),
            };
            if let Some(t) = r["content"][0]["text"].as_str() {
                r["content"][0]["text"] = json!(format!(
                    "{t}\n\n(Done in the background: {title} isn't on the desk \"{name}\", so give the user the results here.{there} If they'd want it in view, offer to put it on this one: desk add.)"
                ));
            }
        }
        r
    }

    /// The other desks made with `p` on them, by name (the main one has
    /// everything, so it says nothing).
    fn desks_with(&self, p: Piece) -> Vec<String> {
        let d = &self.desks;
        let others = d.list.iter().enumerate().filter(|(k, _)| *k != d.current);
        let with = others.filter(|(_, x)| x.tree.as_ref().is_some_and(|n| n.has(p)));
        with.map(|(_, x)| x.title()).collect()
    }

    /// The lines about desks in each message's context.
    pub(crate) fn desk_context(&self) -> String {
        let d = &self.desks;
        let mut s = match self.desk_tree() {
            None => format!("Desk: {} (the main one, with every panel).", d.now().title()),
            Some(n) => format!("Desk: {} ({}).", d.now().title(), brief(n)),
        };
        let n = self.ws.list.len();
        if n > 1 {
            s.push_str(&format!(" Workspace {} of {n}.", self.ws.current + 1));
        }
        match self.covered(Piece::Charts) {
            None if self.glancing() => s.push_str(" A chart is open over it (desk fold Charts puts it away)."),
            Some(why) if self.desk_has_charts() => s.push_str(&format!(" The user can't see the charts now: {why}.")),
            _ => {}
        }
        let others: Vec<String> = d
            .list
            .iter()
            .enumerate()
            .filter(|(k, _)| *k != d.current)
            .map(|(k, x)| {
                let has = x.tree.as_ref().map_or("every panel".to_string(), panels);
                let away = if d.elsewhere(k) { "; in its own window" } else { "" };
                format!("{} ({has}{away})", x.title())
            })
            .collect();
        if !others.is_empty() {
            s.push_str(&format!("\nOther desks: {}.", others.join("; ")));
        }
        if let Some(v) = &d.visit
            && let Some(home) = d.list.iter().find(|x| x.id == v.home.0)
        {
            s.push_str(&format!("\nVisiting from {}.", home.title()));
        }
        s.push('\n');
        s
    }

    /// The desk a call names, else the one on screen.
    fn desk_named(&self, a: &Value) -> Result<usize, String> {
        let d = &self.desks;
        let said = ["desk", "to"].map(|k| st(a, k));
        let Some(want) = said.into_iter().find(|s| !s.is_empty()) else {
            return Ok(d.current);
        };
        let n = norm(want);
        if n == "main" {
            return Ok(0);
        }
        let titles: Vec<String> = d.list.iter().map(|x| norm(&x.title())).collect();
        let at = titles.iter().position(|t| *t == n);
        at.or_else(|| titles.iter().position(|t| t.starts_with(&n)))
            .ok_or_else(|| {
                let all: Vec<String> = d.list.iter().map(super::Desk::title).collect();
                format!("No desk \"{want}\". Desks: {}.", all.join(", "))
            })
    }

    /// Desk `k` as it's arranged now.
    fn tree_of(&self, k: usize) -> Node {
        let d = &self.desks.list[k];
        match &d.tree {
            Some(n) => n.clone(),
            None if k == self.desks.current => self.arrangement(),
            None => d.plan.clone().unwrap_or_else(Node::main),
        }
    }

    /// Keeps desk `k` arranged as `tree`.
    pub(crate) fn arrange_desk(&mut self, k: usize, tree: Node) {
        let tree = tree.gathered();
        if self.desks.list[k].tree.is_none() {
            self.desks.list[k].plan = Some(tree.unfolded()).filter(|n| !n.same_places(&Node::main()));
        } else {
            self.desks.list[k].tree = Some(tree);
        }
        if k == self.desks.current {
            self.leave_whole();
            self.ws.changed += 1;
        }
        self.save_desks();
    }

    /// Gives the panel `p` of desk `k` that share of it.
    fn size_on_desk(&mut self, k: usize, p: Piece, across: Option<bool>, share: f32) -> Result<(), String> {
        let mut tree = self.tree_of(k);
        let across = across
            .or_else(|| way(&tree, p, None))
            .ok_or("Size one of the panels beside it instead: this one has the rest.")?;
        if self.desks.list[k].tree.is_some() {
            if !tree.give(p, across, share) {
                return Err(format!("{} has nothing beside it to share with.", p.title()));
            }
            self.arrange_desk(k, tree);
            return Ok(());
        }
        // The main desk's docks have a size of their own.
        let upright = self.dock_upright(p);
        if across != upright {
            return Err("That dock takes the whole of that way.".into());
        }
        let window = self.egui_ctx.content_rect().size();
        let l = &mut self.layout;
        let (field, all) = match (p, upright) {
            (Piece::Widget(_), true) => (&mut l.widget_w, window.x),
            (Piece::Widget(_), false) => (&mut l.widget_h, window.y),
            (Piece::Tab(_), true) => (&mut l.panel_w, window.x),
            (Piece::Tab(_), false) => (&mut l.panel_h, window.y),
            _ => return Err("The charts have what the docks leave: size those.".into()),
        };
        *field = (all * share).max(if upright { SIDE_MIN } else { 140.0 });
        Ok(())
    }

    /// The id of the desk a call is about.
    pub(crate) fn desk_asked(&self, a: &Value) -> u64 {
        let k = self.desk_named(a).unwrap_or(self.desks.current);
        self.desks.list[k].id
    }

    pub(crate) fn desk_kept(&self, id: u64) -> Option<Node> {
        let d = self.desks.list.iter().find(|d| d.id == id)?;
        let main = || d.plan.clone().unwrap_or_else(Node::main);
        Some(d.tree.clone().unwrap_or_else(main))
    }

    /// An undo: desk `id` arranged as it was.
    pub(crate) fn desk_back(&mut self, id: u64, tree: &Node) {
        if let Some(k) = self.desks.list.iter().position(|d| d.id == id) {
            self.arrange_desk(k, tree.clone());
        }
    }

    /// This chat is on screen, here: in its panel, or over the desk.
    fn agent_in_sight(&mut self, chat: u64) {
        self.claude.show_chat(chat);
        if !self.widget_shows(Widget::Claude) {
            self.layout.widget = Some(Widget::Claude);
        }
    }

    /// `tool_*`: the `desk` tool. None when it's answered once the chart
    /// that came along has its bars.
    pub(crate) fn tool_desk(&mut self, (chat, request, id): (u64, &str, &Value), a: &Value) -> Option<Value> {
        if self.desks.build.is_some() || self.desks.building {
            return Some(error(
                "The user is arranging a desk right now. Try again once they're done.",
            ));
        }
        let action = norm(st(a, "action"));
        // About panels on a desk in another window: done there.
        const PANELS: [&str; 17] = [
            "", "get", "list", "add", "put", "move", "remove", "takeoff", "resize", "size", "fold", "collapse",
            "close", "unfold", "expand", "open", "maximize",
        ];
        if (PANELS.contains(&action.as_str()) || matches!(action.as_str(), "focus" | "restore"))
            && let Ok(k) = self.desk_named(a)
            && let Some(w) = self.window_with(k)
        {
            return self.with_desk(w, |app| app.tool_desk((chat, request, id), a));
        }
        let r = match action.as_str() {
            "" | "get" | "list" => self.desk_get(a),
            "add" | "put" | "move" => self.desk_add(a),
            "remove" | "takeoff" => self.desk_remove(a),
            "resize" | "size" => self.desk_resize(a),
            "fold" | "collapse" | "close" => self.desk_fold(a, true),
            "unfold" | "expand" | "open" => self.desk_fold(a, false),
            "maximize" | "focus" => self.desk_maximize(a),
            "restore" => self.desk_restore(a),
            "switch" | "show" | "go" => self.desk_switch(chat, a),
            "new" | "create" => self.desk_new(chat, a),
            "rename" => self.desk_name(a),
            "duplicate" | "copy" => self.desk_copy(chat, a),
            "delete" => match self.desk_delete(a) {
                Ok(gone) => return self.desk_settles((chat, request, id), gone),
                Err(e) => Err(e),
            },
            "window" => match self.desk_window_of(a) {
                Ok(there) => return self.desk_settles((chat, request, id), there),
                Err(e) => Err(e),
            },
            "back" => match self.desks.visit.is_some() {
                true => {
                    self.end_visit();
                    Ok(format!("Back. {}", self.desk_context().trim()))
                }
                false => Err("The user isn't visiting another desk.".into()),
            },
            "visit" => match self.desk_visit(chat, a) {
                Ok(said) => {
                    let say = json!({"text": said});
                    if self.wait_for_history((chat, request, id), i64::MAX, "_say", &say).is_some() {
                        return None;
                    }
                    Ok(said)
                }
                Err(e) => Err(e),
            },
            _ => Err("Actions: get, add, move, remove, resize, fold, unfold, maximize, restore, switch, visit, back, new, rename, duplicate, delete, window.".into()),
        };
        Some(match r {
            Ok(t) if t.starts_with('{') => json_text(&serde_json::from_str(&t).unwrap_or_default()),
            Ok(t) => text(t),
            Err(e) => error(e),
        })
    }

    /// Puts a script on another desk's chart, as Run on does.
    pub(crate) fn script_elsewhere(&mut self, file: &str, desk: &str) -> Value {
        let k = match self.desk_named(&json!({"desk": desk})) {
            Ok(k) => k,
            Err(e) => return error(e),
        };
        let title = self.desks.list[k].title();
        let of = |c: &super::ChartAt| c.place == title || c.place.starts_with(&format!("{title} · "));
        let Some(to) = self.open_charts().into_iter().find(of) else {
            return error(format!("{title} has no chart."));
        };
        self.run_there(file, &to);
        match self.editor.broken.get(file) {
            Some(e) => error(format!("{file} doesn't compile, so it wasn't added: {e}")),
            None => text(format!("{file} is on {} in {}.", to.name, to.place)),
        }
    }

    fn desk_get(&self, a: &Value) -> Result<String, String> {
        let k = self.desk_named(a)?;
        let (d, tree) = (&self.desks.list[k], self.tree_of(k));
        let area = Rect::from_min_size(pos2(0.0, 0.0), self.desks.area.size().max(vec2(900.0, 560.0)));
        let fit = self.desk_fit(&self.egui_ctx);
        let (tiles, _) = tree.lay_fit(area, &fit);
        let mut list = Vec::new();
        for (front, folded) in tree.fronts() {
            let stack = tree.stack_of(front);
            let tile = tiles.iter().find(|t| t.what.stack().contains(&front)).map(|t| t.rect);
            let pct = |v: f32, of: f32| (v / of * 100.0).round() as u32;
            let mut o = json!({
                "panels": stack.iter().map(|p| p.title()).collect::<Vec<_>>(),
                "at": side_word(tree.side_of(front)),
            });
            if stack.len() > 1 {
                o["in_front"] = json!(front.title());
            }
            if folded {
                o["collapsed"] = json!(true);
            } else if let Some(r) = tile {
                o["width_pct"] = json!(pct(r.width(), area.width()));
                o["height_pct"] = json!(pct(r.height(), area.height()));
            }
            list.push(o);
        }
        let bars: Vec<&str> = tree
            .pieces()
            .into_iter()
            .filter(|p| p.is_bar())
            .map(Piece::title)
            .collect();
        let off: Vec<&str> = match d.tree {
            Some(_) => Piece::ALL
                .into_iter()
                .filter(|p| !tree.has(*p))
                .map(Piece::title)
                .collect(),
            None => Vec::new(),
        };
        let others = self.desks.list.iter().enumerate().filter(|(i, _)| *i != k);
        let others: Vec<Value> = others
            .map(|(i, x)| {
                json!({
                    "name": x.title(),
                    "panels": x.tree.as_ref().map_or("every panel".to_string(), panels),
                    "own_window": self.desks.elsewhere(i),
                })
            })
            .collect();
        Ok(json!({
            "desk": d.title(),
            "on_screen": k == self.desks.current,
            "main": d.id == MAIN,
            "stacks": list,
            "bars": bars,
            "drawing_tools_hidden": (k == self.desks.current).then(|| self.tools_away()),
            "not_on_it": off,
            "maximized": self.desks.max.filter(|_| k == self.desks.current).map(Piece::title),
            "other_desks": others,
        })
        .to_string())
    }

    /// `add` and `move`: a panel that's on the desk already moves.
    pub(super) fn desk_add(&mut self, a: &Value) -> Result<String, String> {
        let k = self.desk_named(a)?;
        let name = self.desks.list[k].title();
        let tree = self.tree_of(k);
        let main = self.desks.list[k].tree.is_none();
        let word = st(a, "panel");
        // A side's name is all that's there; else one panel (on the main
        // desk its whole dock).
        let whole = side_named(word).is_some() || matches!(norm(word).as_str(), "middle" | "main");
        let p = match whole {
            true => found(&tree, word)?,
            false => piece_named(word).ok_or_else(|| format!("Say which panel: {}.", names()))?,
        };
        let (spot, share) = (spot_of(a)?, share_of(a)?);
        let beside = match st(a, "beside") {
            "" => None,
            b => Some(found(&tree, b)?),
        };
        if main && (p.is_bar() || p == Piece::Overview) {
            return Err(format!(
                "{} has its own place on {name}. On a desk of the user's own it can go anywhere (new, or duplicate this one).",
                p.title()
            ));
        }
        if tree.has(p) {
            if spot.is_none() && beside.is_none() {
                if k == self.desks.current && !p.is_bar() {
                    self.reveal(p)?;
                }
                if let Some(share) = share {
                    self.size_on_desk(k, p, None, share)?;
                }
                return Ok(format!(
                    "{} is on {name} already ({}).",
                    p.title(),
                    side_word(tree.side_of(p))
                ));
            }
            if main && (spot.is_none() || spot == Some(Spot::Tab)) {
                return Err(format!(
                    "On {name} the two docks keep their tabs: they and the charts move to a side."
                ));
            }
            let pieces = if whole || main { tree.stack_of(p) } else { vec![p] };
            let new = moved(&tree, &pieces, spot, beside)?;
            self.arrange_desk(k, new);
        } else {
            if !tree.takes(p) {
                return Err(needs_charts(p));
            }
            let place = place_on(&tree, p, spot, beside)?;
            let mut new = tree.clone();
            new.place(Node::fresh(p, Some(&tree)), &place);
            let new = new.tidy(false).ok_or("That can't go there.")?;
            self.arrange_desk(k, new);
            if k == self.desks.current && !p.is_bar() {
                // It was open over the desk.
                self.desks.glance &= p != Piece::Charts;
                self.reveal(p)?;
            }
        }
        if let Some(share) = share {
            let across = way(&self.tree_of(k), p, spot);
            self.size_on_desk(k, p, across, share)?;
        }
        Ok(format!("{name} now: {}.", brief(&self.tree_of(k))))
    }

    pub(super) fn desk_remove(&mut self, a: &Value) -> Result<String, String> {
        let k = self.desk_named(a)?;
        let name = self.desks.list[k].title();
        if self.desks.list[k].tree.is_none() {
            return Err(format!(
                "{name} keeps every panel; fold collapses a dock. A copy (duplicate) can have just the ones the user wants."
            ));
        }
        let p = found(&self.tree_of(k), st(a, "panel"))?;
        if k == self.desks.current {
            self.leave_whole();
            self.take_off(p);
        } else if let Some(n) = self.tree_of(k).dropped(p).filter(Node::has_panel) {
            self.arrange_desk(k, n);
            // It was the open one there: it doesn't come up over that desk.
            let open = &mut self.desks.list[k].open;
            open.tab = open.tab.filter(|x| Piece::Tab(*x) != p);
            open.widget = open.widget.filter(|x| Piece::Widget(*x) != p);
            self.save_desks();
        }
        if self.tree_of(k).has(p) {
            return Err(format!(
                "{} is the last panel on {name}: a desk isn't empty.",
                p.title()
            ));
        }
        Ok(format!("{name} now: {}.", brief(&self.tree_of(k))))
    }

    fn desk_resize(&mut self, a: &Value) -> Result<String, String> {
        let k = self.desk_named(a)?;
        let p = found(&self.tree_of(k), st(a, "panel"))?;
        let share = share_of(a)?.ok_or("Give a size: its share of the desk in percent.")?;
        self.size_on_desk(k, p, None, share)?;
        Ok(format!("{} takes {}% of the desk.", p.title(), (share * 100.0).round()))
    }

    /// What's open, folded or whole is only told of a desk that's on screen.
    fn on_screen_here(&self, a: &Value) -> Result<(), String> {
        let k = self.desk_named(a)?;
        if k == self.desks.current {
            return Ok(());
        }
        let name = self.desks.list[k].title();
        Err(format!("{name} isn't on screen: switch or visit first."))
    }

    fn desk_restore(&mut self, a: &Value) -> Result<String, String> {
        self.on_screen_here(a)?;
        if self.desks.max.is_none() {
            return Ok("No panel had the whole desk.".into());
        }
        self.leave_whole();
        Ok("Every panel is back.".into())
    }

    /// Opens a panel over the desk that doesn't have it, or puts it away
    /// again. The desk stays as it is.
    fn desk_over(&mut self, p: Piece, away: bool) -> Result<String, String> {
        let (name, title) = (self.desks.now().title(), p.title());
        if !away {
            self.reveal(p)?;
            return Ok(format!(
                "{title} is open over {name}, which doesn't have it and stays as it was. fold puts it away again; add puts it on the desk."
            ));
        }
        let open = match p {
            Piece::Charts => std::mem::take(&mut self.desks.glance),
            Piece::Tab(x) => self.layout.tab.take_if(|t| *t == x).is_some(),
            Piece::Widget(x) => self.layout.widget.take_if(|w| *w == x).is_some(),
            _ => {
                let was = self.overview_open();
                self.set_overview(false);
                was
            }
        };
        match open {
            true => Ok(format!("{title} is away; {name} is as it was.")),
            false => Err(format!("{title} isn't on {name}, and isn't open over it.")),
        }
    }

    fn desk_fold(&mut self, a: &Value, away: bool) -> Result<String, String> {
        self.on_screen_here(a)?;
        let word = st(a, "panel");
        let p = match (found(&self.arrangement(), word), piece_named(word)) {
            (Ok(p), _) => p,
            (Err(_), Some(p)) if !p.is_bar() && !self.on_desk(p) => return self.desk_over(p, away),
            (Err(e), _) => return Err(e),
        };
        if p == Piece::DrawBar {
            self.show_tools(!away);
            return match (self.tools_away(), away) {
                (true, _) => Ok("The drawing tools are hidden; a button in the charts' corner opens them.".into()),
                (_, false) => Ok("The drawing tools are back beside the charts.".into()),
                _ => Err("The drawing tools hide only beside charts, and this desk has none.".into()),
            };
        }
        if p.is_bar() {
            return Err(format!(
                "{} is part of the charts and stays; remove takes it off.",
                p.title()
            ));
        }
        if away && p == Piece::Charts && self.desk_tree().is_none() {
            return Err("The charts stay open on the main desk; maximize gives another panel all of it.".into());
        }
        if !away {
            self.reveal(p)?;
            return Ok(format!("{} is open, in front.", p.title()));
        }
        self.fold_panel(p, true);
        match self.arrangement().is_folded(p) {
            false => Err(format!("{} is the only open panel, so it stays open.", p.title())),
            true => Ok(format!("{} is collapsed to its icons.", p.title())),
        }
    }

    fn desk_maximize(&mut self, a: &Value) -> Result<String, String> {
        self.on_screen_here(a)?;
        let p = found(&self.arrangement(), st(a, "panel"))?;
        if p.is_bar() {
            return Err("A bar can't have the whole desk.".into());
        }
        self.leave_whole();
        self.reveal(p)?;
        self.toggle_whole(p);
        Ok(format!(
            "{} has the whole desk; restore brings the rest back.",
            p.title()
        ))
    }

    fn desk_switch(&mut self, chat: u64, a: &Value) -> Result<String, String> {
        let k = self.desk_named(a)?;
        let name = self.desks.list[k].title();
        // Asked to be here: it doesn't go back by itself.
        self.desks.visit = None;
        if k != self.desks.current {
            let away = self.desks.elsewhere(k);
            self.switch_desk(k);
            if away {
                if let Some(w) = self.window_with(k) {
                    self.with_desk(w, |a| {
                        a.agent_in_sight(chat);
                        a.chat_goes_here(chat);
                    });
                }
                return Ok(format!(
                    "{name} is in a window of its own, in front now. The next calls work there."
                ));
            }
            if self.desks.current != k {
                return Err("The desk on screen couldn't be saved, so the user stays on it.".into());
            }
        }
        self.agent_in_sight(chat);
        Ok(format!("The user is on {name} now. {}", self.where_it_is()))
    }

    /// The desk and the chart on it, after going somewhere.
    fn where_it_is(&self) -> String {
        let c = &self.chart;
        format!(
            "{} Active chart: {}, {}.",
            self.desk_context().trim().replace('\n', " "),
            c.symbol.id,
            c.tf.label()
        )
    }

    pub(super) fn desk_new(&mut self, chat: u64, a: &Value) -> Result<String, String> {
        let mut tree: Option<Node> = None;
        let all = a.get("panels").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut sizes = Vec::new();
        for item in &all {
            let one = match item {
                Value::String(s) => json!({"panel": s}),
                v => v.clone(),
            };
            let word = st(&one, "panel");
            let p = piece_named(word).ok_or_else(|| format!("No panel \"{word}\". Panels: {}.", names()))?;
            if tree.as_ref().is_some_and(|n| n.has(p)) {
                continue;
            }
            let load = Node::fresh(p, tree.as_ref());
            let Some(n) = tree.as_mut() else {
                tree = Some(load);
                continue;
            };
            let spot = spot_of(&one)?;
            let beside = match st(&one, "beside") {
                "" => None,
                b => Some(found(n, b)?),
            };
            let place = place_on(n, p, spot, beside)?;
            n.place(load, &place);
            if let Some(s) = share_of(&one)? {
                sizes.push((p, spot, s));
            }
        }
        // (Named in any order: the bars may come before the charts.)
        let lone = |n: &Node| n.pieces().into_iter().find(|p| !n.takes(*p));
        if let Some(p) = tree.as_ref().and_then(lone) {
            return Err(needs_charts(p));
        }
        let tree = tree.and_then(|n| n.tidy(false)).filter(Node::has_panel);
        let tree = tree.map(Node::gathered);
        let Some(mut tree) = tree else {
            return Err(format!(
                "Give panels: names, or {{panel, where, beside, size}}; the first takes the whole desk and each next one goes beside. Panels: {}.",
                names()
            ));
        };
        for (p, spot, s) in sizes {
            if let Some(across) = way(&tree, p, spot) {
                tree.give(p, across, s);
            }
        }
        let name = match st(a, "name") {
            "" => self.next_desk_name(),
            n => n.to_string(),
        };
        self.name_is_free(&name, None)?;
        self.desks.visit = None;
        let before = self.desks.list.len();
        self.add_desk(&name, tree);
        if self.desks.list.len() == before {
            return Err("The desk on screen couldn't be saved, so the new one wasn't made.".into());
        }
        self.agent_in_sight(chat);
        let mut said = format!(
            "The user is on the new desk {name}: {}.",
            brief(&self.tree_of(self.desks.current))
        );
        if !self.on_desk(Piece::Widget(Widget::Claude)) {
            said.push_str(" The agent isn't on it, so this chat is open over it.");
        }
        Ok(said)
    }

    fn desk_name(&mut self, a: &Value) -> Result<String, String> {
        let k = self.desk_named(a)?;
        let name = ["name", "new_name"].map(|k| st(a, k));
        let name = { name }
            .into_iter()
            .find(|n| !n.is_empty())
            .ok_or("Give its new name.")?;
        let was = self.desks.list[k].title();
        self.name_is_free(name, Some(k))?;
        self.rename_desk(k, name);
        match self.desks.list[k].title() {
            now if now == name => Ok(format!("{was} is called {now} now.")),
            now => Err(format!("It's still called {now}.")),
        }
    }

    /// Calls name desks by what they're called: no two the same.
    fn name_is_free(&self, name: &str, but: Option<usize>) -> Result<(), String> {
        let mut others = self.desks.list.iter().enumerate().filter(|(i, _)| Some(*i) != but);
        match others.any(|(_, d)| norm(&d.title()) == norm(name)) {
            true => Err(format!("There's a desk called {name} already.")),
            false => Ok(()),
        }
    }

    fn desk_copy(&mut self, chat: u64, a: &Value) -> Result<String, String> {
        let k = self.desk_named(a)?;
        let tree = match &self.desks.list[k].tree {
            Some(n) => n.clone(),
            None => Node::classic(),
        };
        let name = match st(a, "name") {
            "" => self.next_desk_name(),
            n => n.to_string(),
        };
        self.name_is_free(&name, None)?;
        self.desks.visit = None;
        let before = self.desks.list.len();
        self.add_desk(&name, tree);
        if self.desks.list.len() == before {
            return Err("The desk on screen couldn't be saved, so no copy was made.".into());
        }
        self.agent_in_sight(chat);
        let brief = brief(&self.tree_of(self.desks.current));
        Ok(format!("The user is on {name}, a copy: {brief}."))
    }

    /// The answer to a delete or a new window, once it's happened: from a
    /// desk in a window of its own it's done between frames.
    fn desk_settles(&mut self, (chat, request, id): (u64, &str, &Value), what: Settles) -> Option<Value> {
        if let Some(r) = self.desk_settled(chat, &what) {
            return Some(r);
        }
        self.claude.waiting.push(Waiting {
            chat,
            request: request.to_string(),
            id: id.clone(),
            wait: Wait::Desk(what),
            since: Instant::now(),
        });
        self.egui_ctx.request_repaint();
        None
    }

    /// What became of it; none while it's still to be done.
    pub(crate) fn desk_settled(&mut self, chat: u64, what: &Settles) -> Option<Value> {
        let k = self.desks.list.iter().position(|d| d.id == what.desk);
        let name = &what.name;
        let done = match (what.gone, k) {
            (true, k) => k.is_none(),
            (false, Some(k)) => self.desks.in_a_window(k),
            (false, None) => return Some(error(format!("{name} was deleted meanwhile."))),
        };
        if !done {
            if self.desks.asked_about(what.desk) {
                return None;
            }
            return Some(error(match what.gone {
                true => {
                    format!("{name} is still there: what's on it couldn't be saved, and deleting it would lose that.")
                }
                false => format!("{name} couldn't get a window of its own."),
            }));
        }
        if what.gone {
            return Some(text(format!("{name} is gone.")));
        }
        // The chat's desk went to the window: its tools go along.
        if what.along
            && let Some(w) = k.and_then(|k| self.window_with(k))
        {
            self.with_desk(w, |a| a.chat_goes_here(chat));
        }
        Some(text(format!("{name} is in a window of its own.")))
    }

    fn desk_delete(&mut self, a: &Value) -> Result<Settles, String> {
        let k = self.desk_named(a)?;
        if st(a, "desk").is_empty() {
            return Err("Say which desk.".into());
        }
        let name = self.desks.list[k].title();
        if self.desks.list[k].id == MAIN {
            return Err(format!("{name} is the main desk: it can't be deleted."));
        }
        if flag(a, "confirm") != Some(true) {
            return Err(format!(
                "This deletes the desk {name} and its workspaces (their saved layouts go to the main desk), and can't be undone. Ask the user first, then call again with \"confirm\": true."
            ));
        }
        let desk = self.desks.list[k].id;
        self.desks.visit = None;
        self.delete_desk(k);
        Ok(Settles {
            desk,
            name,
            gone: true,
            along: false,
        })
    }

    fn desk_window_of(&mut self, a: &Value) -> Result<Settles, String> {
        let k = self.desk_named(a)?;
        if !self.desks.elsewhere(k) && !self.desks.may_have_window(k) {
            return Err("There's no other desk to leave in this window: make one first.".into());
        }
        self.desks.visit = None;
        let (desk, name) = (self.desks.list[k].id, self.desks.list[k].title());
        let along = k == self.desks.current;
        self.open_desk_window(k);
        Ok(Settles {
            desk,
            name,
            gone: false,
            along,
        })
    }

    // --------------------------------------------------------- visits

    pub(super) fn desk_visit(&mut self, chat: u64, a: &Value) -> Result<String, String> {
        if st(a, "desk").is_empty() {
            return Err("Say which desk.".into());
        }
        let k = self.desk_named(a)?;
        let name = self.desks.list[k].title();
        if k == self.desks.current {
            return Err(format!("The user is on {name} already."));
        }
        if self.desks.elsewhere(k) {
            return Err(format!(
                "{name} is in a window of its own. switch works there from now on; or stay and work in the background."
            ));
        }
        self.end_visit();
        if k == self.desks.current {
            self.agent_in_sight(chat);
            return Ok(format!("Back on {name}. {}", self.where_it_is()));
        }
        let home = (self.desks.now().id, self.chart.key);
        let there = self.desks.list[k].id;
        let came = self.chart_kept(self.chart.key);
        let was = (self.claude.chat_shown(), self.claude.said_in(chat));
        let mut chart = self.chart.state();
        // A chart of its own, not the same one twice.
        chart.key = 0;
        self.switch_desk(k);
        if self.desks.current != k {
            return Err("The desk on screen couldn't be saved, so the user stays on it.".into());
        }
        let mut layout = self.blank_state();
        layout.charts = vec![chart];
        let work = self.work_now();
        self.add_workspace_with(Ws {
            saved: Some(layout),
            layout_id: UNTITLED,
            layout_name: tr("Untitled").to_string(),
            work: Some(work),
            ..Ws::default()
        });
        self.agent_in_sight(chat);
        self.desks.visit = Some(Visit {
            chat,
            who: self.desks.who,
            home,
            there: (there, self.chart.key),
            came,
            was,
            over: None,
        });
        Ok(format!(
            "The user is on {name} with this chart, and goes back by themself with what you changed on it once you've answered (or: back). {}",
            self.where_it_is()
        ))
    }

    /// Home again: the chart's workspace there closes, and what changed on
    /// the chart is on the one it was a copy of.
    pub(crate) fn end_visit(&mut self) {
        let Some(v) = self.desks.visit.take() else { return };
        // The user went on to another desk by themself: it stays as it is.
        if self.desks.now().id != v.there.0 {
            return;
        }
        let now = self.chart_kept(v.there.1);
        let on = (0..self.ws.list.len()).find(|i| match *i == self.ws.current {
            true => !now.is_empty(),
            false => {
                let mut charts = self.ws.list[*i].saved.iter().flat_map(|s| s.all_charts());
                charts.any(|c| c.key == v.there.1)
            }
        });
        if let Some(i) = on {
            self.close_workspace(i);
        }
        let Some(k) = self.desks.list.iter().position(|d| d.id == v.home.0) else {
            return;
        };
        self.switch_desk(k);
        if self.desks.current == k {
            // An agent that worked in the background brought its chat up:
            // the user's own is back, unless they went on in this one.
            if let (Some(id), said) = v.was
                && self.claude.chat_shown() == Some(v.chat)
                && self.claude.said_in(v.chat) == said
            {
                self.claude.show_chat(id);
            }
            self.chart_took(&v.came, &now, v.home.1);
        }
    }

    /// Visits whose agent is done go home. Every logic pass.
    pub(crate) fn poll_visit(&mut self) {
        let Some(v) = &self.desks.visit else { return };
        if self.desks.who != v.who {
            let who = v.who;
            if let Some(k) = self.desks.windows.iter().position(|w| Some(w.at.key) == who) {
                self.with_desk(k, App::poll_visit);
            } else if who.is_some() {
                self.desks.visit = None;
            }
            return;
        }
        if self.desks.now().id != v.there.0 {
            self.desks.visit = None;
            return;
        }
        let busy = |c: &crate::claude::Chat| c.id == v.chat && (c.busy || !c.queued.is_empty());
        let busy = self.claude.chats.iter().any(busy);
        let hands = self.egui_ctx.input(|i| i.pointer.any_down());
        let asking = self.modal.is_some() || self.desks.build.is_some() || self.desks.building;
        let Some(v) = &mut self.desks.visit else { return };
        if busy {
            v.over = None;
            return;
        }
        let over = *v.over.get_or_insert_with(Instant::now);
        let left = LINGER.saturating_sub(over.elapsed());
        if !left.is_zero() || hands || asking {
            self.egui_ctx
                .request_repaint_after(left.max(Duration::from_millis(200)));
            return;
        }
        self.end_visit();
    }

    /// During a visit, beside the desk's name: back to where it came from.
    pub(crate) fn visit_button(&mut self, ui: &mut Ui, t: &Theme) -> Option<Rect> {
        let v = self.desks.visit.as_ref()?;
        let home = self.desks.list.iter().find(|d| d.id == v.home.0)?.title();
        let galley = ui.painter().layout_no_wrap(home.clone(), theme::medium(12.0), t.accent);
        let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 34.0, 24.0), Sense::click());
        let resp = resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .tip(trf!("Back to {home}"));
        let p = ui.painter();
        let wash = 0.75 + 0.25 * motion::hover(&resp);
        p.rect_filled(r, CornerRadius::same(7), motion::with_alpha(t.accent_soft(), wash));
        w::paint_icon(p, pos2(r.left() + 14.0, r.center().y), ph::ARROW_LEFT, 13.0, t.accent);
        p.galley(
            pos2(r.left() + 25.0, r.center().y - galley.size().y / 2.0),
            galley,
            t.accent,
        );
        if resp.clicked() {
            self.end_visit();
        }
        Some(r)
    }

    #[cfg(test)]
    pub(crate) fn visiting(&self) -> bool {
        self.desks.visit.is_some()
    }
}
