//! What a workspace has open besides its charts: the Editor's files, and its
//! panels: which are in front, folded or maximized, and what each one shows.
//! Each workspace keeps its own, so one can be a script and another the
//! screener, with or without charts on the desk. Where the panels are, and
//! how big, is the desk's. The agent's chat is the window's: it stays as the
//! user goes from one workspace or desk to another. The files themselves are
//! open once (`Editor::docs`); those only other workspaces show wait in
//! `Editor::aside`, unsaved changes and all.

use crate::analysis::Chart;
use crate::app::App;
use crate::desk::{Open, Piece};
use crate::screener::ScreenSetup;
use crate::watchlists::Flag;
use opentern_data::feeds::{HotKind, HotMarket};
use opentern_data::overview::{Market, Period};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Work {
    /// The Editor's tabs, by their keys, and the one shown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The chat its window had open (0: none, a new one's box), to open the
    /// window with after a restart; going to a workspace leaves the chat as
    /// it is. None before the chats were first read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat: Option<u64>,
    /// None, as saved before 0.4: the panels stay as they are.
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::saving::if_it_reads"
    )]
    pub panels: Option<Panels>,
}

/// The panels of a workspace, and the view each one is on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Panels {
    /// The main desk's docks (none: folded), or what's open over another.
    pub(crate) open: Open,
    /// Each stack's front piece on a desk of one's own, and whether it's
    /// folded.
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::saving::each_that_reads"
    )]
    pub(crate) fronts: Vec<(Piece, bool)>,
    /// The one with the whole desk, and what was open before it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) max: Option<Piece>,
    pub(crate) before: Open,
    /// The watchlist, by its id, or a flag's.
    list: i64,
    flag: Option<Flag>,
    /// By their keys.
    overview: (String, String, Option<String>),
    sector: Option<String>,
    from_all: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    screen: Option<ScreenSetup>,
    index: crate::indices::Shown,
    seasonal: crate::seasonal::View,
    years: Option<(i16, i16)>,
    hot: (u8, u8),
    calendar: crate::side::CalTab,
    objects: crate::side::ObjTab,
    flow: Option<crate::dom::DomTab>,
    report: crate::strategy::ReportTab,
}

const HOT_MARKETS: [HotMarket; 3] = [HotMarket::Crypto, HotMarket::UsStocks, HotMarket::India];
const HOT_KINDS: [HotKind; 3] = [HotKind::Gainers, HotKind::Losers, HotKind::Volume];

impl Work {
    pub(crate) fn is_clean(&self) -> bool {
        self.files.is_empty() && self.chat.unwrap_or(0) == 0
    }
}

impl App {
    /// The shown workspace's.
    pub(crate) fn work_now(&self) -> Work {
        let (files, file) = self.editor.open_files();
        Work {
            files,
            file,
            chat: self.claude.chat_shown(),
            panels: Some(self.panels_now()),
        }
    }

    fn panels_now(&self) -> Panels {
        let o = &self.overview;
        let at = |x: usize| x as u8;
        Panels {
            open: Open {
                widget: self.layout.widget,
                tab: self.layout.tab,
                chart: self.desks.glance,
            },
            fronts: self.desk_tree().map(|n| n.fronts()).unwrap_or_default(),
            max: self.desks.max,
            before: self.desks.before,
            list: self.watchlists.get(self.active_list).map_or(0, |l| l.id),
            flag: self.flag_view,
            overview: (
                o.market.key().to_string(),
                o.period.label().to_string(),
                o.chart.map(|c| c.key().to_string()),
            ),
            sector: o.sector.clone(),
            from_all: o.from_all,
            screen: self.screener.loaded.then(|| self.screener.setup.clone()),
            index: self.indices.shown(),
            seasonal: self.seasonal.view,
            years: self.seasonal.range,
            hot: (
                at(HOT_MARKETS.iter().position(|m| *m == self.side.market).unwrap_or(0)),
                at(HOT_KINDS.iter().position(|k| *k == self.side.kind).unwrap_or(0)),
            ),
            calendar: self.side.cal_tab,
            objects: self.side.obj_tab,
            flow: self.dom.tab(),
            report: self.strategies.tab,
        }
    }

    fn show_panels(&mut self, p: &Panels) {
        self.show_open(p.open, p.max, p.before, &p.fronts);
        if let Some(k) = self.watchlists.iter().position(|l| l.id == p.list) {
            self.active_list = k;
        }
        self.show_flagged(p.flag);
        let o = &mut self.overview;
        let (market, period, chart) = &p.overview;
        o.market = Market::from_key(market).unwrap_or(o.market);
        o.period = Period::from_label(period).unwrap_or(o.period);
        o.chart = chart.as_deref().and_then(Chart::from_key);
        (o.sector, o.from_all) = (p.sector.clone(), p.from_all);
        if let Some(s) = &p.screen {
            self.show_screen(s);
        }
        self.indices.show(&p.index);
        (self.seasonal.view, self.seasonal.range) = (p.seasonal, p.years);
        let pick = |k: u8| usize::from(k);
        self.side.market = HOT_MARKETS[pick(p.hot.0).min(2)];
        self.side.kind = HOT_KINDS[pick(p.hot.1).min(2)];
        (self.side.cal_tab, self.side.obj_tab) = (p.calendar, p.objects);
        if let Some(tab) = p.flow {
            self.show_flow_tab(tab);
        }
        self.strategies.tab = p.report;
    }

    /// Opens what a workspace had open, but not its chat: the one the user is
    /// in goes along with them. Files that are gone are left out.
    pub(crate) fn show_work(&mut self, w: &Work) {
        if self.work_now() == *w {
            return;
        }
        self.show_files(&w.files, w.file.as_deref());
        if let Some(p) = &w.panels {
            self.show_panels(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::drive::Driver;

    /// Each workspace has its own files open; one with unsaved changes
    /// keeps them while another is shown, and they're there after a restart.
    #[test]
    fn each_workspace_keeps_its_own_files() {
        let mut d = Driver::new("ws-files");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        for f in ["one.pine", "two.pine", "three.pine"] {
            std::fs::write(root.join(f), "//@version=6\n").unwrap();
        }
        let open = |d: &Driver| d.app.work_now().files;
        d.app.open_in_editor("one.pine");
        d.app.open_in_editor("two.pine");
        // Beside charts it starts with what was open.
        d.app.new_workspace();
        assert!(d.app.modal.is_none(), "nothing is asked");
        assert_eq!(open(&d), ["one.pine", "two.pine"]);
        d.app.open_in_editor("three.pine");
        let a = d.app.editor.active;
        d.app.editor.docs[a].text.push_str("plot(close)\n");
        d.app.switch_workspace(0);
        d.frame(vec![]);
        assert_eq!(open(&d), ["one.pine", "two.pine"]);
        assert_eq!(d.app.work_now().file.as_deref(), Some("two.pine"));
        d.app.switch_workspace(1);
        d.frame(vec![]);
        let doc = d.app.editor.doc().unwrap();
        assert!(doc.key == "three.pine" && doc.dirty(), "as it was left");
        assert!(d.app.save_script());

        d.app.switch_workspace(0);
        d.app.on_exit_for_tests();
        let dir = d.dir.clone();
        std::mem::forget(d);
        let mut d = Driver::open(dir);
        assert_eq!(open(&d), ["one.pine", "two.pine"]);
        d.app.switch_workspace(1);
        assert_eq!(open(&d), ["one.pine", "two.pine", "three.pine"]);
        std::fs::remove_file(root.join("one.pine")).unwrap();
        d.app.switch_workspace(0);
        assert_eq!(open(&d), ["two.pine"], "the one that's gone is left out");
        assert_eq!(d.app.panics, 0);
    }

    /// The agent's chat stays as the user goes to other workspaces and
    /// desks, new ones too, with what's typed in its box and while it works.
    /// After a restart it's the one last open, whatever a workspace had.
    #[test]
    fn the_chat_goes_along() {
        let mut d = Driver::new("ws-chat");
        d.app.claude_load();
        d.app.claude.at_work(true);
        d.app.claude.show_chat(1);
        let shown = |d: &Driver| d.app.claude.chat_shown();
        d.app.claude.input = "half a thought".into();
        d.app.claude.attached = vec!["notes.txt".into()];
        d.app.new_workspace();
        d.frame(vec![]);
        assert_eq!(shown(&d), Some(1), "a new workspace goes on in it");
        d.app.switch_workspace(0);
        d.frame(vec![]);
        assert_eq!(shown(&d), Some(1));
        assert!(d.app.claude.chat().unwrap().busy, "still at work");
        assert_eq!(d.app.claude.input, "half a thought");
        assert_eq!(d.app.claude.attached, ["notes.txt"]);

        // A new chat, asked for here, is the one there too.
        let two = d.app.claude_add_chat("Two");
        d.app.switch_workspace(1);
        d.frame(vec![]);
        assert_eq!(shown(&d), Some(two), "not the one it had before");
        // Another desk, and a new one.
        let agent = crate::desk::Piece::Widget(crate::shell::Widget::Claude);
        d.app.add_desk("Agent", crate::desk::Node::one(agent));
        d.frame(vec![]);
        assert_eq!(shown(&d), Some(two));
        // No charts and no file: the workspaces say the chat they show.
        d.app.new_workspace();
        d.frame(vec![]);
        assert_eq!(shown(&d), Some(two));
        assert_eq!((d.app.ws_title(0), d.app.ws_title(1)), ("Two".into(), "Two".into()));
        let three = d.app.claude_add_chat("Three");
        d.app.switch_desk(0);
        d.frame(vec![]);
        assert_eq!(shown(&d), Some(three));

        // One in its own window starts in it, then keeps its own.
        d.app.open_desk_window(1);
        assert_eq!(d.app.with_window(0, |a| a.claude.chat_shown()), Some(three));
        d.app.with_window(0, |a| a.claude.show_chat(two));
        assert_eq!(shown(&d), Some(three));
        d.app.claude.at_work(false);
        for _ in 0..3 {
            d.frame(vec![]);
        }

        d.app.on_exit_for_tests();
        let dir = d.dir.clone();
        std::mem::forget(d);
        let mut d = Driver::open(dir);
        d.app.claude_load();
        assert_eq!(shown(&d), Some(three), "the last one open");
        assert_eq!(d.app.with_window(0, |a| a.claude.chat_shown()), Some(two));
        d.app.switch_workspace(0);
        assert_eq!(shown(&d), Some(three));
        assert_eq!(d.app.panics, 0);
    }

    /// Unsaved changes in a workspace that isn't shown are asked about on
    /// the way out too.
    #[test]
    fn unsaved_files_elsewhere_are_not_lost() {
        let mut d = Driver::new("ws-files-unsaved");
        let root = d.app.scripts_dir();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("one.pine"), "//@version=6\n").unwrap();
        d.app.new_workspace();
        d.app.open_in_editor("one.pine");
        d.app.editor.docs[0].text.push('x');
        d.app.switch_workspace(0);
        assert!(d.app.editor.docs.is_empty());
        assert_eq!(d.app.editor.unsaved_aside(), 1);
        d.app.editor.gather_unsaved();
        assert!(d.app.editor.docs[0].dirty());
    }
}
