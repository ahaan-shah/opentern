//! What of a desk the user can see: why a panel is out of sight, bringing
//! it into sight when that's asked for, and where a chat's tools work while
//! the user goes elsewhere. The agent's answers say what `covered` says,
//! never what a call hoped to do.

use super::Piece;
use crate::app::App;
use crate::claude::control::{norm, st};
use crate::claude::tools::error;
use crate::i18n::tr;
use crate::shell::Widget;
use serde_json::{Value, json};

/// Where a chat's tools work: the window it was written to in, and the desk
/// and chart that were there after its last call.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Place {
    window: Option<u64>,
    desk: u64,
    /// `Chart::key`.
    chart: u64,
    /// In words, for the agent.
    name: String,
}

impl Place {
    fn same(&self, o: &Place) -> bool {
        (self.window, self.desk, self.chart) == (o.window, o.desk, o.chart)
    }
}

/// How the answer to a call that was held back begins.
pub(crate) const NOT_DONE: &str = "Nothing was done:";

/// Whether a call changes the chart, the workspace or the desk the user is
/// on. (Reads, and what's the same everywhere, go ahead wherever they are.)
pub(crate) fn acts_here(tool: &str, a: &Value) -> bool {
    let action = norm(st(a, "action"));
    let reads = matches!(
        action.as_str(),
        "" | "get" | "list" | "view" | "values" | "status" | "results" | "templates"
    );
    match tool {
        "add_script_to_chart" => st(a, "desk").is_empty(),
        "add_indicator" | "remove_from_chart" | "open_symbol" | "set_timeframe" | "open_panel" => true,
        "chart_view" | "indicator" | "drawings" | "replay" | "layouts" | "workspaces" | "strategy_settings"
        | "strategy_lab" | "appearance" => !reads,
        // One that names its desk means that one.
        "desk" => {
            let there = matches!(
                action.as_str(),
                "switch" | "show" | "go" | "visit" | "back" | "new" | "create"
            );
            !reads && !there && st(a, "desk").is_empty()
        }
        _ => false,
    }
}

/// The answer to one that would have changed the wrong place.
pub(crate) fn not_there(left: Option<&(String, String)>) -> Value {
    let (from, to) = left.cloned().unwrap_or_default();
    error(format!(
        "{NOT_DONE} the user went from {from} to {to} since your last call, and this would have acted there. \
         If that's where they want it, call it again; if not, ask them before you take them back."
    ))
}

/// An answer about another place than the call before it.
pub(crate) fn said_there(mut r: Value, left: Option<&(String, String)>) -> Value {
    if let Some((_, to)) = left
        && let Some(c) = r["content"].as_array_mut()
        && let Some(t) = c.iter_mut().find(|x| x["type"] == "text")
    {
        let said = t["text"].as_str().unwrap_or("").to_string();
        t["text"] = json!(format!(
            "{said}\n\n(The user went somewhere else since your last call. The tools work there now: {to}.)"
        ));
    }
    r
}

impl App {
    /// Why the user can't see `p` on this desk; none when they can.
    pub(crate) fn covered(&self, p: Piece) -> Option<String> {
        if p == Piece::Charts && self.active_in_window() {
            return None;
        }
        let main = self.desk_tree().is_none();
        let page = match () {
            _ if self.settings.is_some() => Some("Settings is open over it"),
            _ if self.overview_open() && p != Piece::Overview => Some("the market overview is open over it"),
            _ => None,
        };
        // (Beside the overview the main desk keeps its side panel.)
        let beside = main && self.settings.is_none() && matches!(p, Piece::Widget(_));
        if let Some(why) = page.filter(|_| !beside) {
            return Some(why.into());
        }
        if !self.on_desk(p) {
            let over = match p {
                Piece::Charts => self.desks.glance,
                Piece::Tab(x) => self.layout.tab == Some(x),
                Piece::Widget(x) => self.layout.widget == Some(x),
                Piece::Overview => self.overview_open(),
                _ => false,
            };
            return (!over).then(|| format!("it isn't on the desk \"{}\"", self.desks.now().title()));
        }
        if main && p == Piece::Overview {
            return (!self.overview_open()).then(|| "it's closed".into());
        }
        let tree = self.arrangement();
        let whole = (self.desks.max).filter(|m| tree.has(*m) && !tree.stack_of(*m).contains(&p));
        // (Beside a dock that fills the main desk the other one still opens.)
        if let Some(m) = whole.filter(|_| !main || p == Piece::Charts) {
            return Some(format!("{} has the whole desk", m.title()));
        }
        if p.is_bar() {
            return None;
        }
        if tree.is_folded(p) {
            return Some("its panel is collapsed".into());
        }
        let front = tree.stack_front(p).filter(|f| *f != p)?;
        Some(format!("it's a tab behind {}", front.title()))
    }

    /// Brings `p` into sight because somebody asked for just that: from
    /// behind a tab, a fold, a panel over the whole desk, Settings or the
    /// overview; over a desk that doesn't have it. `Err`: why it still isn't.
    pub(crate) fn reveal(&mut self, p: Piece) -> Result<(), String> {
        match p {
            Piece::Charts => self.show_chart(),
            Piece::Overview if !self.desk_shows_its_own(p) => self.set_overview(true),
            _ => {
                self.settings = None;
                let main = self.desk_tree().is_none();
                if !main || !matches!(p, Piece::Widget(_)) {
                    self.layout.overview = false;
                }
                if self.on_desk(p) {
                    self.fold_panel(p, false);
                }
                match p {
                    Piece::Tab(x) => {
                        self.layout.tab = Some(x);
                        self.last_tab = x;
                    }
                    Piece::Widget(x) => self.layout.widget = Some(x),
                    _ => {}
                }
            }
        }
        self.egui_ctx.request_repaint();
        match self.covered(p) {
            None => Ok(()),
            Some(why) => Err(format!("{} couldn't be brought forward: {why}.", p.title())),
        }
    }

    /// One of the user's own desks with `p` as a panel of its own.
    fn desk_shows_its_own(&self, p: Piece) -> bool {
        self.desk_tree().is_some_and(|n| n.has(p))
    }

    /// Whether showing `p` for a job nobody asked to see would take away
    /// what the user looks at: a panel over the whole desk, or the charts or
    /// the agent's chat, whose tab it shares.
    pub(crate) fn in_the_way(&self, p: Piece) -> bool {
        let tree = self.arrangement();
        if (self.desks.max).is_some_and(|m| tree.has(m) && !tree.stack_of(m).contains(&p)) {
            return true;
        }
        let kept = [Piece::Charts, Piece::Widget(Widget::Claude)];
        let front = tree.stack_front(p).filter(|f| *f != p && !tree.is_folded(p));
        self.desk_tree().is_some() && front.is_some_and(|f| kept.contains(&f))
    }

    // ------------------------------------------------- a chat's place

    fn place_now(&self) -> Place {
        let c = &self.chart;
        let desk = self.desks.now();
        let chart = match c.symbol.ticker() {
            "" => tr("Untitled").to_string(),
            t => format!("{t} {}", c.tf.label()),
        };
        Place {
            window: self.desks.who,
            desk: desk.id,
            chart: c.key,
            name: format!("{chart} on the desk \"{}\"", desk.title()),
        }
    }

    /// The chat's tools work here from now on.
    pub(crate) fn chat_goes_here(&mut self, chat: u64) {
        let now = self.place_now();
        if let Some(c) = self.claude.chat_mut(chat) {
            c.at = Some(now);
        }
    }

    /// One of the chat's calls ran here: what it changed about the place was
    /// meant.
    pub(crate) fn chat_was_here(&mut self, chat: u64) {
        let now = self.place_now();
        if let Some(at) = self.claude.chat_mut(chat).and_then(|c| c.at.as_mut())
            && at.window == now.window
        {
            *at = now;
        }
    }

    /// Where the user went since the chat's last call: from, to.
    pub(crate) fn chat_left(&self, chat: u64) -> Option<(String, String)> {
        let at = self.claude.chats.iter().find(|c| c.id == chat)?.at.as_ref()?;
        let now = self.place_now();
        (at.window == now.window && !at.same(&now)).then(|| (at.name.clone(), now.name))
    }

    /// The window a chat's tools work in: the one it was written to in,
    /// while that's open, whichever the user clicks meanwhile.
    pub(crate) fn chat_window(&self, chat: u64) -> Option<u64> {
        let at = self
            .claude
            .chats
            .iter()
            .find(|c| c.id == chat)
            .and_then(|c| c.at.as_ref());
        match at {
            Some(p) if self.desks.has_window(p.window) => p.window,
            _ => self.desks.front_window(),
        }
    }
}
