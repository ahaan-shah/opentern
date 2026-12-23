//! Every chart open on any desk, for the Editor's "Run on": a script can go
//! on a chart another desk (or workspace) has while it's edited here. One
//! that's on screen takes it at once, any other as it next comes up.

use super::{Desks, Piece};
use crate::app::App;
use crate::chart::{Chart, new_session_id};
use crate::i18n::msg;
use crate::multi::{LayoutState, Slot};
use crate::workspaces::Ws;
use opentern_core::Symbol;

/// One of those charts.
#[derive(Clone, Debug)]
pub(crate) struct ChartAt {
    /// `Chart::key`.
    pub key: u64,
    pub symbol: Symbol,
    /// "BTCUSDT 1h".
    pub name: String,
    /// The desk's name, and the workspace's where the desk has several.
    pub place: String,
    /// The one Run uses unless told otherwise.
    pub here: bool,
}

/// A workspace's charts: key, symbol, interval.
pub(super) type Row = Vec<(u64, Symbol, String)>;

fn row(c: &Chart) -> (u64, Symbol, String) {
    (c.key, c.symbol.clone(), c.tf.label())
}

/// The charts on screen, in the grid's order.
pub(super) fn shown(chart: &Chart, slots: &[Option<Slot>], active: usize) -> Row {
    let at = |i: usize| match slots.get(i).and_then(Option::as_ref) {
        _ if i == active => Some(row(chart)),
        Some(s) => Some(row(&s.chart)),
        None => None,
    };
    (0..slots.len().max(1)).filter_map(at).collect()
}

/// A workspace's that isn't shown. One that hasn't been in this run gets
/// its key now, and keeps it as it comes up (`Chart::back`).
fn kept(l: &mut LayoutState) -> Row {
    let grid = l.grid.count().max(1);
    let windows = l.windows.iter_mut().map(|w| &mut w.chart);
    let all = l.charts.iter_mut().take(grid).chain(windows);
    all.map(|c| {
        if c.key == 0 {
            c.key = new_session_id();
        }
        (c.key, c.symbol.clone(), c.tf.label())
    })
    .collect()
}

/// A row's workspaces with a chart in sight: their names and charts. `now`
/// is the shown one's charts, when the row is on screen.
fn rows(list: &mut [Ws], current: usize, now: Option<Row>, on_desk: bool, own: bool) -> Vec<(String, Row)> {
    let mut out = Vec::new();
    let mut now = now;
    for (i, w) in list.iter_mut().enumerate() {
        let shown = (i == current).then(|| now.take()).flatten();
        let has = match &shown {
            Some(_) => on_desk || own,
            None => {
                let own = w.work.as_ref().and_then(|w| w.panels.as_ref()?.own.as_ref());
                own.map_or(on_desk, |n| n.has(Piece::Charts))
            }
        };
        let all = shown.or_else(|| w.saved.as_mut().map(kept)).unwrap_or_default();
        let all: Row = all.into_iter().filter(|c| has && !c.1.ticker().is_empty()).collect();
        if let Some(c) = all.first() {
            out.push((w.name.clone().unwrap_or_else(|| c.1.ticker().to_string()), all));
        }
    }
    out
}

impl Desks {
    fn has_charts(&self, k: usize) -> bool {
        let d = &self.list[k];
        let tree = d.base.as_ref().or(d.tree.as_ref());
        tree.is_none_or(|n| n.has(Piece::Charts))
    }
}

impl App {
    /// Every open chart, this desk's first.
    pub(crate) fn open_charts(&mut self) -> Vec<ChartAt> {
        let me = self.desks.current;
        let active = self.chart.key;
        let mut desks: Vec<usize> = (0..self.desks.list.len()).filter(|k| *k != me).collect();
        desks.insert(0, me);
        let mut out = Vec::new();
        for k in desks {
            let on = self.desks.has_charts(k);
            // (The shown workspace may have the chart, not the desk.)
            let own = self.desks.list[k].tree.as_ref().is_some_and(|n| n.has(Piece::Charts));
            let list = if k == me {
                // (Its own chart, even one that isn't in sight: it shows over
                // the desk when a script goes on it.)
                let now = shown(&self.chart, &self.slots, self.active);
                rows(&mut self.ws.list, self.ws.current, Some(now), on, true)
            } else if let Some((ws, now)) = self.desks.window_row(k) {
                rows(&mut ws.list, ws.current, Some(now), on, own)
            } else {
                match self.parked_row(k) {
                    Some(ws) => rows(&mut ws.list, ws.current, None, on, false),
                    None => continue,
                }
            };
            let desk = self.desks.list[k].title();
            let several = list.len() > 1;
            for (ws, charts) in list {
                let place = if several {
                    format!("{desk} · {ws}")
                } else {
                    desk.clone()
                };
                out.extend(charts.into_iter().map(|(key, symbol, tf)| ChartAt {
                    key,
                    name: format!("{} {tf}", symbol.ticker()),
                    symbol,
                    place: place.clone(),
                    here: key == active,
                }));
            }
        }
        out
    }

    /// Puts `file` on that chart: the poll of the chart it's for takes it
    /// (`sync_scripts`), now or when it's next on screen. One already on it
    /// follows the file by itself.
    pub(crate) fn run_on_chart(&mut self, file: &str, to: &ChartAt) {
        let waiting = (to.key, file.to_string());
        if !self.desks.to_run.contains(&waiting) {
            self.desks.to_run.push(waiting);
        }
        let (chart, place) = (&to.name, &to.place);
        self.editor.status = msg!("Running {file} on {chart} in {place}.");
        self.egui_ctx.request_repaint();
    }

    /// The scripts sent to this chart from elsewhere.
    pub(crate) fn take_sent_scripts(&mut self) -> Vec<String> {
        if self.desks.to_run.is_empty() {
            return Vec::new();
        }
        let key = self.chart.key;
        let (mine, rest) = std::mem::take(&mut self.desks.to_run)
            .into_iter()
            .partition(|(k, _)| *k == key);
        self.desks.to_run = rest;
        let mine: Vec<(u64, String)> = mine;
        mine.into_iter().map(|(_, f)| f).collect()
    }
}
