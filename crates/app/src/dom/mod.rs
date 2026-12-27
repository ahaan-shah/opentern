//! The Order flow panel: three calm tabs on one live feed
//! (`opentern_data::book`).
//! - **Book**: what's waiting. Price, amount and running total, grouped.
//! - **Delta**: what changed. Amount added or pulled at each price, and the
//!   traded balance there, over a short window.
//! - **DOM**: a still price ladder to trade from (paper only). Bids, what
//!   sold and bought at each price, asks; Trade turns clicking on.
//!
//! The feed runs only while the panel is open. Nothing is shown that the
//! exchange didn't send: an unsupported market, a dropped connection or a
//! stale book say so, and Trade pauses until the book is live again.

pub(crate) mod view;

use crate::app::App;
use crate::i18n::{nt, tr, trc, trf, trm};
use crate::icons::ph;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use egui::{Align2, Color32, CornerRadius, Rect, Sense, Stroke, Ui, pos2, vec2};
use opentern_data::book::{Feed, Side, Snapshot, Status, Unsupported};
use opentern_engine::paper::{Kind, Ticket};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use view::{Grid, amount, signed};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DomTab {
    #[default]
    Book,
    Delta,
    Dom,
}

/// What's remembered (Settings in the gear menu, the tab, grouping).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DomSettings {
    pub tab: DomTab,
    /// Grouping per symbol.
    pub groups: BTreeMap<String, f64>,
    /// The Delta tab's window and the DOM's Change, in seconds.
    pub window: i64,
    /// Amounts in the quote currency (value) instead of the coin.
    pub quote: bool,
    /// DOM columns beyond Bids, Price and Asks.
    pub change: bool,
    pub traded: bool,
    pub total: bool,
    pub net: bool,
    /// The ladder follows the price (never while the pointer is on it).
    pub auto_center: bool,
    pub big: bool,
    /// The DOM's order size (0: a preset for the price).
    pub qty: f64,
}

impl Default for DomSettings {
    fn default() -> Self {
        DomSettings {
            tab: DomTab::Book,
            groups: BTreeMap::new(),
            window: 30,
            quote: false,
            change: false,
            traded: true,
            total: false,
            net: false,
            auto_center: true,
            big: true,
            qty: 0.0,
        }
    }
}

const KEY: &str = "dom_settings";
const ROW: f32 = 20.0;
/// A book with nothing new for this long counts as stale.
const STALE_MS: i64 = 5000;
/// After the ladder moves, clicks wait this long (no surprise orders).
const SETTLE: Duration = Duration::from_millis(400);
pub(crate) const WINDOWS: [(i64, &str); 4] = [(5, "5s"), (30, "30s"), (60, "1m"), (300, "5m")];

#[derive(Default)]
pub struct Dom {
    feed: Option<Feed>,
    seen: Option<Instant>,
    settings: Option<DomSettings>,
    /// The ladder's top row, per tab (Delta, DOM): (symbol, k, row).
    anchor: [Option<(String, i64, i64)>; 2],
    /// Bumped whenever the DOM's rows move.
    moved: u64,
    moved_at: Option<Instant>,
    /// Where a press started: (buy, row, `moved` then).
    press: Option<(bool, i64, u64)>,
    /// Trade (click to order) is on. Never remembered: off at launch.
    pub(crate) trade: bool,
    scroll: f32,
    /// For screenshots (`dom:trade`): sample orders, a position and a
    /// hovered bid, in the throwaway workspace a still runs in.
    still_sample: bool,
    note: Option<(String, Instant)>,
}

/// The columns of the DOM tab.
#[derive(Clone, Copy, PartialEq)]
enum Col {
    Bids,
    Sold,
    Price,
    Bought,
    Asks,
    Total,
    Net,
}

impl Dom {
    /// The tab it's on, once it has been open.
    pub(crate) fn tab(&self) -> Option<DomTab> {
        self.settings.as_ref().map(|s| s.tab)
    }

    /// For screenshots: open on `tab` (not saved).
    pub(crate) fn still(&mut self, tab: DomTab, trade: bool) {
        self.settings = Some(DomSettings {
            tab,
            ..DomSettings::default()
        });
        self.trade = trade;
        self.still_sample = trade;
    }
}

impl App {
    /// Every frame: the feed stops a moment after the panel closes.
    pub(crate) fn dom_tick(&mut self) {
        if self.dom.feed.is_some() && self.dom.seen.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            self.dom.feed = None;
            self.dom.trade = false;
        }
    }

    /// The panel on tab `tab`, as a workspace had it.
    pub(crate) fn show_flow_tab(&mut self, tab: DomTab) {
        self.dom_settings();
        if let Some(s) = self.dom.settings.as_mut() {
            s.tab = tab;
        }
    }

    fn dom_settings(&mut self) -> DomSettings {
        if self.dom.settings.is_none() {
            self.dom.settings = Some(
                self.store
                    .value(KEY)
                    .and_then(|j| serde_json::from_str(&j).ok())
                    .unwrap_or_default(),
            );
        }
        self.dom.settings.clone().unwrap_or_default()
    }

    fn save_dom_settings(&mut self, s: DomSettings) {
        if let Ok(j) = serde_json::to_string(&s) {
            self.save_value(KEY, &j);
        }
        self.dom.settings = Some(s);
    }

    /// The feed for the active chart's symbol, started if it isn't running
    /// (and kept a few seconds more), and its latest snapshot. The panel
    /// and the agent's `order_flow` tool both read it.
    pub(crate) fn dom_feed(&mut self) -> Arc<Snapshot> {
        let sym = self.chart.symbol.clone();
        let last = self.last_price(&sym.id).unwrap_or(f64::NAN);
        self.dom.seen = Some(Instant::now());
        if self.dom.feed.as_ref().is_none_or(|f| f.symbol != sym.id) {
            // A new symbol turns Trade off; the first open keeps it (stills).
            if self.dom.feed.is_some() {
                self.dom.trade = false;
            }
            let ctx = self.egui_ctx.clone();
            self.dom.feed = Some(Feed::start(
                &sym,
                self.demo,
                last,
                Arc::new(move || crate::app::stream_frame(&ctx)),
            ));
            self.dom.anchor = [None, None];
            self.dom.press = None;
        }
        let feed = self.dom.feed.as_ref().expect("started above");
        if self.demo {
            feed.hint(last);
        }
        feed.snapshot()
    }

    /// The price grid the tabs group by: `want` if it's one of the
    /// choices, else the one picked for this symbol, else the default.
    /// Also the choices.
    pub(crate) fn dom_grid(&mut self, snap: &Snapshot, want: Option<f64>) -> (Grid, Vec<f64>) {
        let sym = self.chart.symbol.clone();
        let last = self.last_price(&sym.id).unwrap_or(f64::NAN);
        let reference = snap
            .last
            .map(|l| l.price)
            .or_else(|| snap.bids.first().map(|b| b.0))
            .unwrap_or(last);
        let tick = book_tick(snap, sym.tick_size);
        let choices = view::group_choices(tick, reference);
        let set = self.dom_settings();
        let fits = |g: &f64| choices.iter().any(|c| (c - g).abs() < tick * 0.5);
        let group = want
            .filter(fits)
            .or_else(|| set.groups.get(&sym.id).copied().filter(fits))
            .unwrap_or_else(|| view::default_group(tick, reference));
        (Grid::new(tick, group), choices)
    }

    /// Shows the panel, on `tab` if given.
    pub(crate) fn dom_open(&mut self, tab: Option<DomTab>) {
        self.layout.widget = Some(crate::shell::Widget::Dom);
        if let Some(tab) = tab {
            let mut set = self.dom_settings();
            set.tab = tab;
            self.save_dom_settings(set);
        }
    }

    pub(crate) fn dom_widget(&mut self, ui: &mut Ui, t: &Theme) {
        let sym = self.chart.symbol.clone();
        let last = self.last_price(&sym.id).unwrap_or(f64::NAN);
        let snap = self.dom_feed();
        // Stale is judged by the clock, so look again in a moment.
        ui.ctx().request_repaint_after(Duration::from_millis(1000));
        let mut set = self.dom_settings();
        let before = set.clone();
        ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
        let live = snap.status == Status::Live && jiff::Timestamp::now().as_millisecond() - snap.heard < STALE_MS;
        let reset = self.dom_tabs(ui, t, &mut set, &snap, live);
        if reset && let Some(f) = &self.dom.feed {
            f.reset_traded();
        }
        ui.add_space(8.0);
        match &snap.status {
            Status::Unsupported(why) => {
                let text = match why {
                    Unsupported::Market => tr("There's no free order book for this market. Crypto exchanges have one."),
                };
                self.dom_message(ui, t, text);
            }
            _ if snap.bids.is_empty() && snap.asks.is_empty() => {
                let text = match snap.status {
                    Status::Reconnecting => tr("Reconnecting"),
                    _ => tr("Connecting"),
                };
                self.dom_message(ui, t, text);
            }
            _ => {
                let (g, choices) = self.dom_grid(&snap, set.groups.get(&sym.id).copied());
                match set.tab {
                    DomTab::Book => self.dom_book(ui, t, &snap, &mut set, g, &choices, live),
                    DomTab::Delta => self.dom_delta(ui, t, &snap, &mut set, g, &choices, live),
                    DomTab::Dom => self.dom_ladder(ui, t, &snap, &mut set, g, &choices, live, last),
                }
            }
        }
        if set != before {
            self.save_dom_settings(set);
        }
    }

    /// A plain line in the middle of the panel.
    fn dom_message(&self, ui: &mut Ui, t: &Theme, text: &str) {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            ui.add(egui::Label::new(egui::RichText::new(text).color(t.text3).size(12.5)).wrap());
        });
    }

    /// The tab strip and the gear menu. True when "Reset traded" was picked.
    fn dom_tabs(&mut self, ui: &mut Ui, t: &Theme, set: &mut DomSettings, snap: &Snapshot, live: bool) -> bool {
        let mut reset = false;
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
        let mut x = r.left();
        let tabs = [
            (DomTab::Book, tr("Book")),
            (DomTab::Delta, tr("Delta")),
            (DomTab::Dom, tr("DOM")),
        ];
        let font = theme::medium(13.0);
        let text_w = |s: &str| {
            ui.painter()
                .layout_no_wrap(s.to_string(), font.clone(), t.text)
                .size()
                .x
        };
        // Tabs closer together where the panel is narrow; the dot and ⚙
        // keep their 56 px on the right.
        let names: f32 = tabs.iter().map(|(_, n)| text_w(n)).sum();
        let pad = ((w - 56.0 - names) / 3.0).clamp(6.0, 18.0);
        for (tab, name) in tabs {
            let gw = text_w(name);
            let cell = Rect::from_min_size(pos2(x, r.top()), vec2(gw + pad, r.height()));
            let resp = ui
                .interact(cell, ui.id().with(("dom-tab", name)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let on = set.tab == tab;
            let hover = crate::motion::hover(&resp);
            let c = if on {
                t.text
            } else {
                crate::motion::lerp_color(t.text3, t.text2, hover)
            };
            ui.painter()
                .text(cell.center(), Align2::CENTER_CENTER, name, font.clone(), c);
            if on {
                ui.painter().rect_filled(
                    Rect::from_min_max(
                        pos2(cell.left() + pad / 2.0, r.bottom() - 2.0),
                        pos2(cell.right() - pad / 2.0, r.bottom()),
                    ),
                    CornerRadius::same(1),
                    t.accent,
                );
            }
            if resp.clicked() {
                set.tab = tab;
            }
            x = cell.right();
        }
        let gear = Rect::from_min_size(pos2(r.right() - 28.0, r.top() + 1.0), vec2(28.0, 28.0));
        if !matches!(snap.status, Status::Unsupported(_)) {
            let dot = Rect::from_center_size(pos2(gear.left() - 10.0, gear.center().y), vec2(16.0, 24.0));
            self.dom_status(ui, t, snap, live, dot);
        }
        let resp = ui.interact(gear, ui.id().with("dom-gear"), Sense::click());
        let resp = crate::widgets::tool_button_look(ui, t, resp, ph::GEAR_SIX, tr("Order flow settings"), false);
        egui::Popup::menu(&resp).show(|ui| {
            ui.set_width(232.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            let sym = &self.chart.symbol;
            let quote = if sym.currency.is_empty() {
                tr("Value").to_string()
            } else {
                sym.currency.clone()
            };
            let coin = sym
                .ticker()
                .trim_end_matches(".P")
                .strip_suffix(sym.currency.as_str())
                .filter(|c| !c.is_empty())
                .unwrap_or(tr("Amount"))
                .to_string();
            crate::widgets::menu_heading(ui, t, tr("Amounts in"));
            crate::widgets::segmented(ui, t, &mut set.quote, &[(false, coin.as_str()), (true, quote.as_str())]);
            crate::widgets::menu_heading(ui, t, tr("Window"));
            crate::widgets::segmented(ui, t, &mut set.window, &WINDOWS);
            if set.tab == DomTab::Dom {
                crate::widgets::menu_rule(ui, t);
                crate::widgets::checkbox(ui, &mut set.change, tr("Change"));
                crate::widgets::checkbox(ui, &mut set.traded, tr("Sold and bought"));
                crate::widgets::checkbox(ui, &mut set.total, tr("Total"));
                crate::widgets::checkbox(ui, &mut set.net, tr("B−S"));
                crate::widgets::checkbox(ui, &mut set.auto_center, tr("Auto-center"));
            }
            crate::widgets::checkbox(ui, &mut set.big, tr("Highlight big orders"));
            crate::widgets::menu_rule(ui, t);
            let since = clock(snap.since, &self.chart.tz);
            if crate::widgets::menu_item(
                ui,
                t,
                Some(ph::ARROW_COUNTER_CLOCKWISE),
                tr("Reset traded"),
                &since,
                false,
            )
            .tip(tr("Start Sold and Bought again from now"))
            .clicked()
            {
                reset = true;
                ui.close();
            }
        });
        ui.painter()
            .hline(r.x_range(), r.bottom() + 0.5, Stroke::new(1.0, t.border));
        reset
    }

    /// The small status dot, with what it means on hover.
    fn dom_status(&self, ui: &mut Ui, t: &Theme, snap: &Snapshot, live: bool, r: Rect) {
        let resp = ui.interact(r, ui.id().with("dom-status"), Sense::hover());
        let (c, word) = match snap.status {
            Status::Live if live => (t.pos, tr("Live")),
            Status::Live => (t.warn, tr("Stale")),
            Status::Resyncing => (t.warn, tr("Resyncing")),
            Status::Reconnecting => (t.warn, tr("Reconnecting")),
            _ => (t.text3, tr("Connecting")),
        };
        ui.painter().circle_filled(r.center(), 3.5, c);
        let venue = self.chart.symbol.exchange().to_string();
        let tip = if self.demo {
            trf!("{word} · made-up book (demo)")
        } else {
            trf!("{word} · {venue}")
        };
        resp.tip(tip);
    }

    fn group_combo(&self, ui: &mut Ui, g: Grid, choices: &[f64], set: &mut DomSettings) {
        let sym = self.chart.symbol.id.clone();
        let label = group_label(g.group());
        let width = menu_width(ui, &label).min(60.0);
        crate::widgets::combo("dom-group")
            .width(width)
            .selected_text(label)
            .show_ui(ui, |ui| {
                for c in choices {
                    if crate::widgets::option(ui, (c - g.group()).abs() < g.tick * 0.5, group_label(*c)).clicked() {
                        set.groups.insert(sym.clone(), *c);
                    }
                }
            })
            .response
            .tip(tr("Price grouping"));
    }

    /// A header row; each name explains itself on hover.
    fn dom_header(ui: &mut Ui, t: &Theme, cells: &[(Rect, &str, Align2, String)]) {
        for (r, name, align, tip) in cells {
            let pos = match align.x() {
                egui::Align::Min => r.left_center() + vec2(6.0, 0.0),
                egui::Align::Max => r.right_center() - vec2(6.0, 0.0),
                _ => r.center(),
            };
            // A name too long for its column ends in "…" (its tip explains it).
            let mut job = egui::text::LayoutJob::simple_singleline(name.to_string(), theme::medium(11.0), t.text3);
            job.wrap = egui::text::TextWrapping::truncate_at_width((r.width() - 8.0).max(8.0));
            let g = ui.painter().layout_job(job);
            let at = align.anchor_size(pos, g.size()).min;
            ui.painter().galley(at, g, t.text3);
            if !tip.is_empty() {
                ui.interact(*r, ui.id().with(("dom-head", *name)), Sense::hover())
                    .tip(tip.as_str());
            }
        }
    }

    // ---------------------------------------------------------------- Book

    #[allow(clippy::too_many_arguments)]
    fn dom_book(
        &mut self,
        ui: &mut Ui,
        t: &Theme,
        s: &Snapshot,
        set: &mut DomSettings,
        g: Grid,
        choices: &[f64],
        live: bool,
    ) {
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = MENU_PAD;
            self.group_combo(ui, g, choices, set);
        });
        ui.add_space(6.0);
        let w = ui.available_width();
        let (hr, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
        let c1 = Rect::from_min_max(hr.min, pos2(hr.left() + w * 0.42, hr.bottom()));
        let c2 = Rect::from_min_max(pos2(c1.right(), hr.top()), pos2(hr.left() + w * 0.72, hr.bottom()));
        let c3 = Rect::from_min_max(pos2(c2.right(), hr.top()), hr.max);
        Self::dom_header(
            ui,
            t,
            &[
                (c1, tr("Price"), Align2::LEFT_CENTER, String::new()),
                (
                    c2,
                    tr("Amount"),
                    Align2::RIGHT_CENTER,
                    tr("Waiting at this price").into(),
                ),
                (
                    c3,
                    tr("Total"),
                    Align2::RIGHT_CENTER,
                    tr("Running total from the best price").into(),
                ),
            ],
        );
        ui.painter()
            .hline(hr.x_range(), hr.bottom(), Stroke::new(1.0, t.border));
        let mid_h = 34.0;
        let n = (((ui.available_height() - mid_h - 4.0) / ROW / 2.0).floor() as usize).max(2);
        let (bids, asks) = view::levels(s, g, n);
        let (rect, _) = ui.allocate_exact_size(vec2(w, n as f32 * ROW * 2.0 + mid_h), Sense::hover());
        let dim = if live { 1.0 } else { 0.45 };
        let p = ui.painter_at(rect);
        let max_total = bids.iter().chain(&asks).map(|l| l.2).fold(0.0, f64::max).max(1e-12);
        let big = big_cut(bids.iter().chain(&asks).map(|l| l.1));
        let dec = decimals(g.group(), &self.chart.symbol);
        let row_at = |i: usize, mid: bool| {
            let y = rect.top() + i as f32 * ROW + if mid { mid_h } else { 0.0 };
            Rect::from_min_size(pos2(rect.left(), y), vec2(w, ROW))
        };
        let paint = |r: Rect, (price, q, tot): (f64, f64, f64), bid: bool| {
            let side = if bid { t.up() } else { t.down() };
            let bw = (tot / max_total) as f32 * w;
            p.rect_filled(
                Rect::from_min_max(pos2(r.right() - bw, r.top() + 1.0), pos2(r.right(), r.bottom() - 1.0)),
                CornerRadius::ZERO,
                side.gamma_multiply(0.10 * dim),
            );
            p.text(
                pos2(c1.left() + 6.0, r.center().y),
                Align2::LEFT_CENTER,
                crate::format::price(price, dec),
                theme::regular(12.0),
                side.gamma_multiply(dim),
            );
            let strong = set.big && q >= big;
            p.text(
                pos2(c2.right() - 6.0, r.center().y),
                Align2::RIGHT_CENTER,
                shown(q, price, set.quote),
                if strong {
                    theme::semibold(12.0)
                } else {
                    theme::regular(12.0)
                },
                t.text.gamma_multiply(dim),
            );
            p.text(
                pos2(c3.right() - 6.0, r.center().y),
                Align2::RIGHT_CENTER,
                shown(tot, price, set.quote),
                theme::regular(12.0),
                t.text2.gamma_multiply(dim),
            );
        };
        for (k, level) in asks.iter().enumerate() {
            paint(row_at(n - 1 - k, false), *level, false);
        }
        for (k, level) in bids.iter().enumerate() {
            paint(row_at(n + k, true), *level, true);
        }
        // The middle: the last price, big, and the spread.
        let m = Rect::from_min_size(pos2(rect.left(), rect.top() + n as f32 * ROW), vec2(w, mid_h));
        p.rect_filled(m.shrink2(vec2(0.0, 2.0)), CornerRadius::same(6), t.hover_wash());
        let (bb, ba) = (s.bids.first().map(|b| b.0), s.asks.first().map(|a| a.0));
        let prec = self.chart.symbol.precision();
        if let Some(l) = s.last {
            let (arrow, c) = match l.side {
                Some(Side::Buy) => (" ▲", t.up()),
                Some(Side::Sell) => (" ▼", t.down()),
                None => ("", t.text3),
            };
            let gal = p.layout_no_wrap(
                crate::format::price(l.price, prec),
                theme::semibold(15.5),
                t.text.gamma_multiply(dim),
            );
            let at = pos2(m.left() + 8.0, m.center().y - gal.size().y / 2.0);
            let gw = gal.size().x;
            p.galley(at, gal, t.text);
            p.text(
                pos2(at.x + gw, m.center().y),
                Align2::LEFT_CENTER,
                arrow,
                theme::regular(11.0),
                c,
            );
        }
        if let (Some(b), Some(a)) = (bb, ba) {
            p.text(
                pos2(m.right() - 8.0, m.center().y),
                Align2::RIGHT_CENTER,
                trf!("Spread {}", crate::format::price(a - b, prec)),
                theme::regular(11.5),
                t.text3,
            );
        }
    }

    // --------------------------------------------------------------- Delta

    #[allow(clippy::too_many_arguments)]
    fn dom_delta(
        &mut self,
        ui: &mut Ui,
        t: &Theme,
        s: &Snapshot,
        set: &mut DomSettings,
        g: Grid,
        choices: &[f64],
        live: bool,
    ) {
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = MENU_PAD;
            let group = menu_width(ui, &group_label(g.group())).min(60.0) + 2.0 * MENU_PAD;
            let room = ui.available_width() - group - ui.spacing().item_spacing.x;
            crate::widgets::segmented_within(ui, t, &mut set.window, &WINDOWS, room);
            self.group_combo(ui, g, choices, set);
        });
        ui.add_space(6.0);
        let w = ui.available_width();
        let n = (((ui.available_height() - 22.0 - 26.0) / ROW).floor() as usize).max(4);
        let focus = focus_row(s, g);
        let top = self.dom_anchor(0, g, n, centre_row(s, g), false, true);
        let rows = view::ladder(s, g, top, n, set.window);
        // A one-line summary of the rows shown.
        let sum = |f: &dyn Fn(&view::Row) -> f64| rows.iter().map(f).sum::<f64>();
        let (bc, ac, tr_) = (
            sum(&|r| r.bid_change),
            sum(&|r| r.ask_change),
            sum(&|r| r.win_bought - r.win_sold),
        );
        let price = focus.map_or(0.0, |f| g.price(f));
        // Name and value side by side, or, when that's too wide, each
        // name over its value in thirds.
        let items: Vec<_> = [(tr("Bids"), bc), (tr("Asks"), ac), (tr("Traded"), tr_)]
            .into_iter()
            .map(|(name, v)| {
                let p = ui.painter();
                let g1 = p.layout_no_wrap(format!("{name} "), theme::regular(11.5), t.text3);
                let val = signed_shown(v, price, set.quote);
                let c = if v > 0.0 {
                    t.up()
                } else if v < 0.0 {
                    t.down()
                } else {
                    t.text3
                };
                let g2 = p.layout_no_wrap(if val.is_empty() { "0".into() } else { val }, theme::semibold(11.5), c);
                (g1, g2, c)
            })
            .collect();
        let one_line = items.iter().map(|(g1, g2, _)| g1.size().x + g2.size().x).sum::<f32>() + 2.0 + 28.0 <= w;
        let (sr, _) = ui.allocate_exact_size(vec2(w, if one_line { 22.0 } else { 34.0 }), Sense::hover());
        let p = ui.painter();
        let mut x = sr.left() + 2.0;
        for (i, (g1, g2, c)) in items.into_iter().enumerate() {
            if one_line {
                let (w1, w2) = (g1.size().x, g2.size().x);
                p.galley(pos2(x, sr.center().y - g1.size().y / 2.0), g1, t.text3);
                p.galley(pos2(x + w1, sr.center().y - g2.size().y / 2.0), g2, c);
                x += w1 + w2 + 14.0;
            } else {
                let x = sr.left() + 2.0 + i as f32 * w / 3.0;
                p.galley(pos2(x, sr.top() + 1.0), g1, t.text3);
                p.galley(pos2(x, sr.top() + 17.0), g2, c);
            }
        }
        let win = WINDOWS.iter().find(|(s, _)| *s == set.window).map_or("30s", |w| w.1);
        let (hr, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
        let cw = [0.30, 0.235, 0.235, 0.23];
        let mut xs = vec![hr.left()];
        for f in cw {
            xs.push(xs.last().unwrap() + f * w);
        }
        let cell = |i: usize, r: Rect| Rect::from_x_y_ranges(xs[i]..=xs[i + 1], r.y_range());
        Self::dom_header(
            ui,
            t,
            &[
                (cell(0, hr), tr("Price"), Align2::LEFT_CENTER, String::new()),
                (
                    cell(1, hr),
                    tr("Bids"),
                    Align2::RIGHT_CENTER,
                    trf!("Bids added (+) or pulled (−) in the last {win}"),
                ),
                (
                    cell(2, hr),
                    tr("Asks"),
                    Align2::RIGHT_CENTER,
                    trf!("Asks added (+) or pulled (−) in the last {win}"),
                ),
                (
                    cell(3, hr),
                    tr("Traded"),
                    Align2::RIGHT_CENTER,
                    trf!("Bought minus sold here in the last {win}"),
                ),
            ],
        );
        ui.painter()
            .hline(hr.x_range(), hr.bottom(), Stroke::new(1.0, t.border));
        let (rect, _) = ui.allocate_exact_size(vec2(w, n as f32 * ROW), Sense::hover());
        let p = ui.painter_at(rect);
        let dim = if live { 1.0 } else { 0.45 };
        let dec = decimals(g.group(), &self.chart.symbol);
        let best_bid = s.bids.first().map(|b| g.bid_row(b.0));
        for (i, r) in rows.iter().enumerate() {
            let rr = Rect::from_min_size(pos2(rect.left(), rect.top() + i as f32 * ROW), vec2(w, ROW));
            let above = best_bid.is_none_or(|b| r.row > b);
            let pc = if Some(r.row) == focus {
                t.text
            } else if above {
                t.down()
            } else {
                t.up()
            };
            if Some(r.row) == focus {
                p.rect_filled(rr, CornerRadius::same(4), t.hover_wash());
            }
            p.text(
                pos2(xs[0] + 6.0, rr.center().y),
                Align2::LEFT_CENTER,
                crate::format::price(r.price, dec),
                theme::regular(12.0),
                pc.gamma_multiply(dim),
            );
            for (k, v) in [r.bid_change, r.ask_change, r.win_bought - r.win_sold]
                .into_iter()
                .enumerate()
            {
                let c = cell(k + 1, rr);
                let text = signed_shown(v, r.price, set.quote);
                if text.is_empty() {
                    continue;
                }
                p.text(
                    pos2(c.right() - 6.0, rr.center().y),
                    Align2::RIGHT_CENTER,
                    text,
                    theme::regular(11.5),
                    // The sign says it; the colour only helps.
                    if v > 0.0 { t.up() } else { t.down() }.gamma_multiply(0.85 * dim),
                );
            }
        }
    }

    /// The top row of the Delta (0) or DOM (1) ladder. It stays put while
    /// prices move, unless auto-center is on, the pointer is off the
    /// ladder and the price has drifted out of the middle half.
    fn dom_anchor(&mut self, which: usize, g: Grid, n: usize, focus: Option<i64>, hovered: bool, auto: bool) -> i64 {
        let sym = self.chart.symbol.id.clone();
        let half = (n as i64 / 2) * g.k;
        let fresh = |f: i64| f + half;
        let current = self.dom.anchor[which]
            .as_ref()
            .filter(|(s, k, _)| *s == sym && *k == g.k)
            .map(|a| a.2);
        let top = match (current, focus) {
            (Some(top), Some(f)) => {
                let rows_down = (top - f) / g.k;
                let off = rows_down < n as i64 * 3 / 10 || rows_down > n as i64 * 7 / 10;
                if auto && !hovered && off { fresh(f) } else { top }
            }
            (Some(top), None) => top,
            (None, Some(f)) => fresh(f),
            (None, None) => 0,
        };
        if current != Some(top) {
            self.dom.anchor[which] = Some((sym, g.k, top));
            if which == 1 {
                self.dom.moved += 1;
                self.dom.moved_at = Some(Instant::now());
            }
        }
        top
    }

    // ----------------------------------------------------------------- DOM

    #[allow(clippy::too_many_arguments)]
    fn dom_ladder(
        &mut self,
        ui: &mut Ui,
        t: &Theme,
        s: &Snapshot,
        set: &mut DomSettings,
        g: Grid,
        choices: &[f64],
        live: bool,
        last: f64,
    ) {
        let sym = self.chart.symbol.clone();
        let reference = s.last.map_or(last, |l| l.price);
        let presets = qty_presets(reference);
        if set.qty.is_nan() || set.qty <= 0.0 {
            set.qty = presets.get(1).copied().unwrap_or(1.0);
        }
        let can_trade = live && last.is_finite();
        let mut recenter = false;
        // The controls must fit the panel: a wider row widens everything
        // under it, past the panel's edge. Narrow, the size menu shrinks,
        // then the menus go to a line of their own.
        let gap = ui.spacing().item_spacing.x;
        let trade_w = trade_width(ui, t);
        let group = menu_width(ui, &group_label(g.group())).min(60.0) + 2.0 * MENU_PAD;
        let need = menu_width(ui, &amount(set.qty));
        let full = ui.available_width();
        let split = trade_w + gap + need + 2.0 * MENU_PAD + gap + group > full;
        let room = if split { full } else { full - trade_w - gap } - group - gap;
        let qty_w = need.max(70.0);
        let center = room - 26.0 - gap >= qty_w + 2.0 * MENU_PAD;
        let qty_w = if center {
            qty_w
        } else {
            (room - 2.0 * MENU_PAD).clamp(need, qty_w)
        };
        let mut center_button = |ui: &mut Ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::widgets::tool_button(ui, t, ph::CROSSHAIR_SIMPLE, tr("Center on the last price"), false, 26.0)
                    .clicked()
                {
                    recenter = true;
                }
            });
        };
        if split {
            ui.horizontal(|ui| {
                self.trade_toggle(ui, t, can_trade);
                center_button(ui);
            });
            ui.add_space(6.0);
        }
        ui.horizontal(|ui| {
            if !split {
                self.trade_toggle(ui, t, can_trade);
            }
            ui.spacing_mut().button_padding.x = MENU_PAD;
            crate::widgets::combo("dom-qty")
                .width(qty_w)
                .selected_text(amount(set.qty))
                .show_ui(ui, |ui| {
                    let id = ui.id().with("dom-qty-field");
                    crate::widgets::number(ui, id, &mut set.qty, presets[0], 1e-8, 1e9, 6);
                    for q in &presets {
                        crate::widgets::option_value(ui, &mut set.qty, *q, amount(*q));
                    }
                })
                .response
                .tip(tr("Order size"));
            self.group_combo(ui, g, choices, set);
            if center && !split {
                center_button(ui);
            }
        });
        if recenter {
            self.dom.anchor[1] = None;
        }
        ui.add_space(6.0);
        let w = ui.available_width();
        // Columns, the rest only where there's room for them.
        let mut cols = vec![Col::Bids];
        if set.traded && w >= 280.0 {
            cols.push(Col::Sold);
        }
        cols.push(Col::Price);
        if set.traded && w >= 280.0 {
            cols.push(Col::Bought);
        }
        cols.push(Col::Asks);
        if set.total && w >= 380.0 {
            cols.push(Col::Total);
        }
        if set.net && w >= 440.0 {
            cols.push(Col::Net);
        }
        let weight = |c: Col| match c {
            Col::Bids | Col::Asks => 1.2,
            Col::Price => 1.05,
            Col::Sold | Col::Bought => 0.95,
            Col::Total => 0.9,
            Col::Net => 0.75,
        };
        let total_w: f32 = cols.iter().map(|c| weight(*c)).sum();
        let mut xs = vec![ui.cursor().left()];
        for c in &cols {
            xs.push(xs.last().unwrap() + weight(*c) / total_w * w);
        }
        let at = |c: Col| cols.iter().position(|x| *x == c);
        let col_rect = |c: Col, r: Rect| at(c).map(|i| Rect::from_x_y_ranges(xs[i]..=xs[i + 1], r.y_range()));
        let since = clock(s.since, &self.chart.tz);
        let win = WINDOWS.iter().find(|(x, _)| *x == set.window).map_or("30s", |w| w.1);
        let (hr, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
        let mut head = Vec::new();
        for c in &cols {
            let r = col_rect(*c, hr).unwrap();
            let (name, align, tip) = match c {
                Col::Bids => (
                    tr("Bids"),
                    Align2::RIGHT_CENTER,
                    if self.dom.trade {
                        tr("Waiting to buy. Click a row here to buy at that price.").to_string()
                    } else {
                        tr("Waiting to buy").to_string()
                    },
                ),
                Col::Sold => (
                    tr("Sold"),
                    Align2::RIGHT_CENTER,
                    trf!("Sold here by sellers hitting bids, since {since}"),
                ),
                Col::Price => (tr("Price"), Align2::CENTER_CENTER, String::new()),
                Col::Bought => (
                    tr("Bought"),
                    Align2::LEFT_CENTER,
                    trf!("Bought here by buyers lifting asks, since {since}"),
                ),
                Col::Asks => (
                    tr("Asks"),
                    Align2::LEFT_CENTER,
                    if self.dom.trade {
                        tr("Waiting to sell. Click a row here to sell at that price.").to_string()
                    } else {
                        tr("Waiting to sell").to_string()
                    },
                ),
                Col::Total => (
                    tr("Total"),
                    Align2::RIGHT_CENTER,
                    tr("Running total from the best price").to_string(),
                ),
                Col::Net => (
                    tr("B−S"),
                    Align2::RIGHT_CENTER,
                    trf!("Bought minus sold here, since {since}"),
                ),
            };
            let tip = if set.change && matches!(c, Col::Bids | Col::Asks) {
                format!(
                    "{tip}\n{}",
                    trf!("Small numbers: added (+) or pulled (−) in the last {win}")
                )
            } else {
                tip
            };
            head.push((r, name, align, tip));
        }
        Self::dom_header(ui, t, &head);
        ui.painter()
            .hline(hr.x_range(), hr.bottom(), Stroke::new(1.0, t.border));
        if self.dom.still_sample
            && can_trade
            && (reference - last).abs() < last * 0.002
            && self.paper.account.orders.is_empty()
            && let Some(f) = focus_row(s, g)
        {
            let (b, a) = (g.price(f - 5 * g.k), g.price(f + 6 * g.k));
            self.dom_order(true, b, Kind::Limit(b), set.qty);
            self.dom_order(false, a, Kind::Limit(a), set.qty);
            self.dom_order(true, last, Kind::Market, set.qty);
        }
        // The footer: the position and orders on this symbol, if any.
        let orders: Vec<(u64, f64, bool, f64)> = self
            .paper
            .account
            .orders
            .iter()
            .filter(|o| o.symbol == sym.id)
            .filter_map(|o| o.kind.price(o.buy).map(|p| (o.id, p, o.buy, o.qty)))
            .collect();
        // (A market order waiting for the open has no row of its own.)
        let working = self.paper.account.orders.iter().filter(|o| o.symbol == sym.id).count();
        let position = self.paper.account.position(&sym.id).cloned();
        let foot_h = if position.is_none() && working == 0 {
            0.0
        } else if footer_fits(ui, t, position.as_ref(), working, last) {
            40.0
        } else {
            70.0
        };
        let note_h = if self
            .dom
            .note
            .as_ref()
            .is_some_and(|n| n.1.elapsed() < Duration::from_secs(4))
        {
            20.0
        } else {
            0.0
        };
        let n = (((ui.available_height() - foot_h - note_h) / ROW).floor() as usize).max(4);
        let (rect, resp) = ui.allocate_exact_size(vec2(w, n as f32 * ROW), Sense::click());
        let hovered = resp.hovered() || resp.is_pointer_button_down_on();
        // Scrolling moves the ladder a row at a time.
        if hovered {
            self.dom.scroll += ui.input(|i| i.smooth_scroll_delta.y);
        } else {
            self.dom.scroll = 0.0;
        }
        let focus = focus_row(s, g);
        let mut top = self.dom_anchor(1, g, n, centre_row(s, g), hovered, set.auto_center);
        if self.dom.scroll.abs() >= ROW {
            let steps = (self.dom.scroll / ROW).trunc();
            self.dom.scroll -= steps * ROW;
            top += steps as i64 * g.k;
            self.dom.anchor[1] = Some((sym.id.clone(), g.k, top));
            self.dom.moved += 1;
            self.dom.moved_at = Some(Instant::now());
        }
        let rows = view::ladder(s, g, top, n, set.window);
        let dim = if live { 1.0 } else { 0.45 };
        let p = ui.painter_at(rect);
        let dec = decimals(g.group(), &sym);
        let max_q = rows.iter().map(|r| r.bid.max(r.ask)).fold(0.0, f64::max).max(1e-12);
        let big = big_cut(rows.iter().flat_map(|r| [r.bid, r.ask]));
        let best_bid = s.bids.first().map(|b| g.bid_row(b.0));
        let best_ask = s.asks.first().map(|a| g.ask_row(a.0));
        let row_rect = |i: usize| Rect::from_min_size(pos2(rect.left(), rect.top() + i as f32 * ROW), vec2(w, ROW));
        let small = theme::regular(10.0);
        let mut tags: Vec<(Rect, u64)> = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            let rr = row_rect(i);
            let is_last = Some(r.row) == focus;
            if is_last {
                p.rect_filled(rr, CornerRadius::same(4), t.hover_wash());
            }
            // Price, with B / A on the best bid and ask.
            if let Some(c) = col_rect(Col::Price, rr) {
                let above = best_bid.is_none_or(|b| r.row > b);
                let pc = if is_last {
                    t.text
                } else if above {
                    t.down()
                } else {
                    t.up()
                };
                let font = if is_last {
                    theme::semibold(12.5)
                } else {
                    theme::regular(12.0)
                };
                let gal = p.layout_no_wrap(crate::format::price(r.price, dec), font, pc.gamma_multiply(dim));
                let pw = gal.size().x;
                p.galley(c.center() - gal.size() / 2.0, gal, pc);
                let mark = if Some(r.row) == best_bid {
                    Some(("B", t.up()))
                } else if Some(r.row) == best_ask {
                    Some(("A", t.down()))
                } else {
                    None
                };
                if let Some((m, mc)) = mark {
                    p.text(
                        pos2(c.center().x + pw / 2.0 + 3.0, c.center().y),
                        Align2::LEFT_CENTER,
                        m,
                        theme::semibold(9.0),
                        mc.gamma_multiply(0.9 * dim),
                    );
                }
            }
            for (bid, q, chg) in [(true, r.bid, r.bid_change), (false, r.ask, r.ask_change)] {
                let Some(c) = col_rect(if bid { Col::Bids } else { Col::Asks }, rr) else {
                    continue;
                };
                if q > 0.0 {
                    let side = if bid { t.up() } else { t.down() };
                    let strong = set.big && q >= big;
                    let bw = ((q / max_q) as f32 * (c.width() - 8.0)).max(1.5);
                    let bar = if bid {
                        Rect::from_min_max(
                            pos2(c.right() - 3.0 - bw, rr.top() + 3.0),
                            pos2(c.right() - 3.0, rr.bottom() - 3.0),
                        )
                    } else {
                        Rect::from_min_max(
                            pos2(c.left() + 3.0, rr.top() + 3.0),
                            pos2(c.left() + 3.0 + bw, rr.bottom() - 3.0),
                        )
                    };
                    p.rect_filled(
                        bar,
                        CornerRadius::same(2),
                        side.gamma_multiply(if strong { 0.38 } else { 0.22 } * dim),
                    );
                    let (pos, align) = if bid {
                        (c.right_center() - vec2(7.0, 0.0), Align2::RIGHT_CENTER)
                    } else {
                        (c.left_center() + vec2(7.0, 0.0), Align2::LEFT_CENTER)
                    };
                    p.text(
                        pos,
                        align,
                        shown(q, r.price, set.quote),
                        if strong {
                            theme::semibold(12.0)
                        } else {
                            theme::regular(12.0)
                        },
                        t.text.gamma_multiply(dim),
                    );
                }
                if set.change {
                    let text = signed_shown(chg, r.price, set.quote);
                    if !text.is_empty() {
                        let (pos, align) = if bid {
                            (c.left_center() + vec2(4.0, 0.0), Align2::LEFT_CENTER)
                        } else {
                            (c.right_center() - vec2(4.0, 0.0), Align2::RIGHT_CENTER)
                        };
                        p.text(pos, align, text, small.clone(), t.text3.gamma_multiply(dim));
                    }
                }
            }
            for (col, v) in [(Col::Sold, r.sold), (Col::Bought, r.bought)] {
                if let Some(c) = col_rect(col, rr)
                    && v > 0.0
                {
                    let (pos, align) = if col == Col::Sold {
                        (c.right_center() - vec2(6.0, 0.0), Align2::RIGHT_CENTER)
                    } else {
                        (c.left_center() + vec2(6.0, 0.0), Align2::LEFT_CENTER)
                    };
                    p.text(
                        pos,
                        align,
                        shown(v, r.price, set.quote),
                        theme::regular(12.0),
                        t.text2.gamma_multiply(dim),
                    );
                }
            }
            if let Some(c) = col_rect(Col::Total, rr) {
                let tot = if r.bid_total > 0.0 { r.bid_total } else { r.ask_total };
                p.text(
                    c.right_center() - vec2(6.0, 0.0),
                    Align2::RIGHT_CENTER,
                    shown(tot, r.price, set.quote),
                    theme::regular(11.5),
                    t.text3.gamma_multiply(dim),
                );
            }
            if let Some(c) = col_rect(Col::Net, rr) {
                let v = r.bought - r.sold;
                let text = signed_shown(v, r.price, set.quote);
                if !text.is_empty() {
                    let col = if v > 0.0 { t.up() } else { t.down() };
                    p.text(
                        c.right_center() - vec2(6.0, 0.0),
                        Align2::RIGHT_CENTER,
                        text,
                        theme::regular(11.5),
                        col.gamma_multiply(dim),
                    );
                }
            }
            // Your working orders on this row, with × to cancel.
            for (id, op, buy, q) in &orders {
                let row = if *buy { g.bid_row(*op) } else { g.ask_row(*op) };
                if row != r.row {
                    continue;
                }
                let Some(c) = col_rect(if *buy { Col::Bids } else { Col::Asks }, rr) else {
                    continue;
                };
                let text = format!("{} ×", amount(*q));
                let gal = p.layout_no_wrap(text, theme::semibold(10.0), Color32::WHITE);
                let tw = gal.size().x + 10.0;
                let tag = if *buy {
                    Rect::from_min_size(pos2(c.left() + 3.0, rr.top() + 3.0), vec2(tw, ROW - 6.0))
                } else {
                    Rect::from_min_size(pos2(c.right() - 3.0 - tw, rr.top() + 3.0), vec2(tw, ROW - 6.0))
                };
                let fill = if *buy { t.buy() } else { t.down() };
                p.rect_filled(tag, CornerRadius::same(4), fill);
                let ink = crate::widgets::ink_on(fill);
                p.galley_with_override_text_color(tag.center() - gal.size() / 2.0, gal, ink);
                tags.push((tag, *id));
            }
        }
        // Your average price as a dashed line.
        if let Some(pos) = &position
            && let Some(i) = rows.iter().position(|r| r.row == g.bid_row(pos.avg))
        {
            let y = row_rect(i).center().y;
            p.extend(egui::Shape::dashed_line(
                &[pos2(rect.left(), y), pos2(rect.right(), y)],
                Stroke::new(1.0, t.accent.gamma_multiply(0.8)),
                4.0,
                3.0,
            ));
            p.text(
                pos2(rect.right() - 4.0, y - 1.0),
                Align2::RIGHT_BOTTOM,
                tr("AVG"),
                theme::semibold(9.0),
                t.accent,
            );
        }
        // Clicking: a press and release on the same cell, the ladder still.
        let mut pointer = resp.hover_pos();
        if self.dom.still_sample
            && pointer.is_none()
            && let Some(f) = focus
            && let Some(i) = rows.iter().position(|r| r.row == f - 2 * g.k)
        {
            pointer = col_rect(Col::Bids, row_rect(i)).map(|c| c.center());
        }
        let cell_at = |pt: egui::Pos2| -> Option<(bool, usize)> {
            let i = ((pt.y - rect.top()) / ROW).floor() as usize;
            if i >= rows.len() {
                return None;
            }
            let rr = row_rect(i);
            if col_rect(Col::Bids, rr).is_some_and(|c| c.contains(pt)) {
                Some((true, i))
            } else if col_rect(Col::Asks, rr).is_some_and(|c| c.contains(pt)) {
                Some((false, i))
            } else {
                None
            }
        };
        let settled = self.dom.moved_at.is_none_or(|m| m.elapsed() >= SETTLE);
        let armed = self.dom.trade && can_trade && settled;
        let on_tag = pointer.and_then(|pt| tags.iter().find(|(r, _)| r.contains(pt)).map(|x| x.1));
        if ui.input(|i| i.pointer.primary_pressed()) {
            self.dom.press = pointer
                .and_then(cell_at)
                .map(|(buy, i)| (buy, rows[i].row, self.dom.moved));
        }
        if let Some(pt) = pointer {
            if on_tag.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                resp.clone().tip(tr("Cancel this order"));
            } else if let Some((buy, i)) = cell_at(pt) {
                let rr = row_rect(i);
                let c = col_rect(if buy { Col::Bids } else { Col::Asks }, rr).unwrap();
                if armed {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    p.rect_stroke(
                        c.shrink(1.5),
                        CornerRadius::same(4),
                        Stroke::new(1.0, if buy { t.buy() } else { t.down() }),
                        egui::StrokeKind::Inside,
                    );
                    let price = rows[i].price;
                    let kind = order_kind(buy, price, last);
                    self.dom_preview(ui, t, buy, kind, set.qty, &sym, c);
                } else if self.dom.trade && !can_trade {
                    resp.clone().tip(tr("Trading pauses until the book is live"));
                }
            }
        }
        if resp.clicked() {
            let press = self.dom.press.take();
            if let Some(id) = on_tag {
                self.paper_cancel(id);
                self.save_paper_now();
            } else if let (Some(pt), Some((pbuy, prow, pmoved))) = (pointer, press)
                && let Some((buy, i)) = cell_at(pt)
                && armed
                && buy == pbuy
                && rows[i].row == prow
                && pmoved == self.dom.moved
            {
                let price = rows[i].price;
                self.dom_order(buy, price, order_kind(buy, price, last), set.qty);
            }
        }
        if note_h > 0.0
            && let Some((text, _)) = &self.dom.note
        {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(trm(text)).color(t.text3).size(11.5));
        }
        if foot_h > 0.0 {
            self.dom_footer(ui, t, &sym, position.as_ref(), working, last);
        }
    }

    /// The Trade switch: off, the ladder is only to read; on, a click
    /// places a paper order.
    fn trade_toggle(&mut self, ui: &mut Ui, t: &Theme, can: bool) {
        let label = tr("Trade");
        let paper = tr("PAPER");
        let f1 = theme::medium(12.5);
        let f2 = theme::semibold(9.0);
        let g1 = ui.painter().layout_no_wrap(label.to_string(), f1.clone(), t.text);
        let g2 = ui.painter().layout_no_wrap(paper.to_string(), f2.clone(), t.warn);
        let wd = trade_width(ui, t);
        let (r, resp) = ui.allocate_exact_size(vec2(wd, 26.0), Sense::click());
        let on = self.dom.trade;
        let hover = crate::motion::hover(&resp);
        let p = ui.painter();
        let border = if on {
            t.accent
        } else {
            crate::motion::lerp_color(t.border, t.text3, hover)
        };
        p.rect(
            r,
            CornerRadius::same(7),
            if on {
                t.accent.gamma_multiply(0.10)
            } else {
                Color32::TRANSPARENT
            },
            Stroke::new(1.0, border),
            egui::StrokeKind::Inside,
        );
        let mut x = r.left() + 10.0;
        let c1 = if on {
            t.accent
        } else if can {
            t.text2
        } else {
            t.text3
        };
        p.text(pos2(x, r.center().y), Align2::LEFT_CENTER, label, f1, c1);
        x += g1.size().x + 6.0;
        let pr = Rect::from_min_size(pos2(x - 3.0, r.center().y - 7.0), vec2(g2.size().x + 6.0, 14.0));
        p.rect_stroke(
            pr,
            CornerRadius::same(3),
            Stroke::new(1.0, t.warn.gamma_multiply(0.7)),
            egui::StrokeKind::Inside,
        );
        p.text(pr.center(), Align2::CENTER_CENTER, paper, f2, t.warn);
        let tip = if on {
            tr("Trade is on: click a bid to buy there, an ask to sell there. Paper trading only.")
        } else {
            tr("Turn on to trade from the ladder (paper only)")
        };
        if resp.tip(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.dom.trade = !self.dom.trade;
        }
    }

    /// What a click would place, beside the cell.
    #[allow(clippy::too_many_arguments)]
    fn dom_preview(
        &self,
        ui: &Ui,
        t: &Theme,
        buy: bool,
        kind: Kind,
        qty: f64,
        sym: &opentern_core::Symbol,
        cell: Rect,
    ) {
        let price = kind.price(buy).unwrap_or(0.0);
        let text = trf!(
            "{} {} {} @ {}",
            if buy { tr("Buy") } else { tr("Sell") },
            crate::paper::order_name(kind.name()).to_lowercase(),
            amount(qty),
            crate::format::price(price, sym.precision())
        );
        let layer = egui::LayerId::new(egui::Order::Tooltip, ui.id().with("dom-preview"));
        let p = ui.ctx().layer_painter(layer);
        let f = theme::medium(12.0);
        let tag = tr("PAPER");
        let g1 = p.layout_no_wrap(tag.to_string(), theme::semibold(9.0), t.warn);
        let g2 = p.layout_no_wrap(text, f, t.text);
        let size = vec2(g1.size().x + 10.0 + g2.size().x + 20.0, 26.0);
        let screen = ui.ctx().content_rect();
        let mut at = if buy {
            pos2(cell.right() + 6.0, cell.top() - 3.0)
        } else {
            pos2(cell.left() - 6.0 - size.x, cell.top() - 3.0)
        };
        at.x = at.x.clamp(screen.left() + 4.0, screen.right() - size.x - 4.0);
        let r = Rect::from_min_size(at, size);
        p.rect(
            r,
            CornerRadius::same(7),
            t.popup(),
            Stroke::new(1.0, t.border),
            egui::StrokeKind::Inside,
        );
        let pr = Rect::from_min_size(pos2(r.left() + 7.0, r.center().y - 7.0), vec2(g1.size().x + 6.0, 14.0));
        p.rect_stroke(
            pr,
            CornerRadius::same(3),
            Stroke::new(1.0, t.warn.gamma_multiply(0.7)),
            egui::StrokeKind::Inside,
        );
        p.galley(pr.center() - g1.size() / 2.0, g1, t.warn);
        p.galley(pos2(pr.right() + 7.0, r.center().y - g2.size().y / 2.0), g2, t.text);
    }

    fn dom_order(&mut self, buy: bool, price: f64, kind: Kind, qty: f64) {
        let sym = self.chart.symbol.id.clone();
        if self.last_price(&sym).is_none() {
            self.dom.note = Some((nt!("No price yet for this symbol.").into(), Instant::now()));
            return;
        }
        let ticket = Ticket {
            currency: self.currency_of(&sym),
            symbol: sym,
            buy,
            qty,
            kind,
            take_profit: None,
            stop_loss: None,
        };
        let what = crate::i18n::msg!(
            "{} {} {} at {}",
            if buy { "Buy" } else { "Sell" },
            kind.name().to_lowercase(),
            amount(qty),
            crate::format::price(price, self.chart.symbol.precision())
        );
        let note = match self.paper_place(ticket) {
            Ok((_, true)) => nt!("Waits for the market to open.").into(),
            Ok(_) => crate::i18n::msg!("{what} placed."),
            Err(e) => e,
        };
        self.dom.note = Some((note, Instant::now()));
    }

    fn dom_footer(
        &mut self,
        ui: &mut Ui,
        t: &Theme,
        sym: &opentern_core::Symbol,
        position: Option<&opentern_engine::paper::Position>,
        orders: usize,
        last: f64,
    ) {
        ui.add_space(6.0);
        let w = ui.available_width();
        ui.painter().hline(
            ui.cursor().left()..=ui.cursor().left() + w,
            ui.cursor().top(),
            Stroke::new(1.0, t.border),
        );
        ui.add_space(6.0);
        // The position on the left, the buttons on the right; on two lines
        // when one won't hold both.
        let pill = position.map(|pos| {
            let long = pos.qty > 0.0;
            let label = if long {
                trf!("Long {}", amount(pos.qty.abs()))
            } else {
                trf!("Short {}", amount(pos.qty.abs()))
            };
            let c = if long { t.up() } else { t.down() };
            let gal = ui.painter().layout_no_wrap(label, theme::semibold(11.5), c);
            let pnl = last.is_finite().then(|| {
                let pnl = (last - pos.avg) * pos.qty;
                let pc = if pnl >= 0.0 { t.up() } else { t.down() };
                let text = format!(
                    "{}{}",
                    if pnl >= 0.0 { "+" } else { "−" },
                    crate::format::price(pnl.abs(), 2)
                );
                (ui.painter().layout_no_wrap(text, theme::semibold(12.0), pc), pc)
            });
            (gal, c, pnl, pos.avg)
        });
        let close = trc("position", "Close");
        let cancel = trf!("Cancel {orders}");
        let one_line = footer_fits(ui, t, position, orders, last);
        let (mut do_close, mut do_cancel) = (false, false);
        let mut buttons = |ui: &mut Ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if position.is_some()
                    && crate::widgets::bar_button(ui, t, None, close, tr("Close the position at market"), false)
                        .clicked()
                {
                    do_close = true;
                }
                if orders > 0
                    && crate::widgets::bar_button(
                        ui,
                        t,
                        None,
                        &cancel,
                        tr("Cancel the working orders on this symbol"),
                        false,
                    )
                    .clicked()
                {
                    do_cancel = true;
                }
            });
        };
        ui.horizontal(|ui| {
            ui.set_min_height(28.0);
            if let Some((gal, c, pnl, avg)) = pill {
                let (r, _) = ui.allocate_exact_size(gal.size() + vec2(12.0, 8.0), Sense::hover());
                ui.painter()
                    .rect_filled(r, CornerRadius::same(5), c.gamma_multiply(0.16));
                ui.painter().galley(r.center() - gal.size() / 2.0, gal, c);
                if let Some((g, pc)) = pnl {
                    let (r, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
                    ui.painter().galley(r.min, g, pc);
                    resp.tip(trf!("Average {}", crate::format::price(avg, sym.precision())));
                }
            }
            if one_line {
                buttons(ui);
            }
        });
        if !one_line {
            ui.horizontal(|ui| {
                ui.set_min_height(30.0);
                buttons(ui);
            });
        }
        if do_close {
            self.paper_close(&sym.id);
            if self.paper.account.closes_later(&sym.id) {
                self.dom.note = Some((self.paper.status.clone(), Instant::now()));
            }
        }
        if do_cancel {
            let ids: Vec<u64> = self
                .paper
                .account
                .orders
                .iter()
                .filter(|o| o.symbol == sym.id)
                .map(|o| o.id)
                .collect();
            for id in ids {
                self.paper.account.cancel(id);
            }
            self.save_paper_now();
        }
    }
}

/// The row the ladders centre on: between the best bid and ask, so both
/// show even where the spread is wide (a thin book: Coinbase's BTC-USDT can
/// be $30 apart), else the last trade's.
pub(crate) fn centre_row(s: &Snapshot, g: Grid) -> Option<i64> {
    match (s.bids.first(), s.asks.first()) {
        (Some(b), Some(a)) if a.0 > b.0 => Some(g.bid_row((b.0 + a.0) / 2.0)),
        _ => focus_row(s, g),
    }
}

/// The row of the last trade (else the best bid), marked on the ladders.
pub(crate) fn focus_row(s: &Snapshot, g: Grid) -> Option<i64> {
    s.last
        .map(|l| g.bid_row(l.price))
        .or_else(|| s.bids.first().map(|b| g.bid_row(b.0)))
        .or_else(|| s.asks.first().map(|a| g.ask_row(a.0)))
}

/// Below the market a buy is a limit, above it a stop (and the other way
/// for sells), as on TradingView's DOM.
fn order_kind(buy: bool, price: f64, last: f64) -> Kind {
    if (buy && price <= last) || (!buy && price >= last) {
        Kind::Limit(price)
    } else {
        Kind::Stop(price)
    }
}

/// The book's own tick: the smallest gap between its top levels, unless
/// the symbol's is smaller.
fn book_tick(s: &Snapshot, sym_tick: f64) -> f64 {
    let gap = |side: &[(f64, f64)]| {
        side.windows(2)
            .take(60)
            .map(|w| (w[0].0 - w[1].0).abs())
            .filter(|d| *d > 0.0)
            .fold(f64::INFINITY, f64::min)
    };
    let seen = gap(&s.bids).min(gap(&s.asks));
    // Round what's seen to 1, 2 or 5 of a power of ten (floating noise).
    let nice = if seen.is_finite() {
        let p = 10f64.powf(seen.log10().floor());
        [1.0, 2.0, 5.0, 10.0]
            .into_iter()
            .map(|m| m * p)
            .min_by(|a, b| (a - seen).abs().total_cmp(&(b - seen).abs()))
            .unwrap_or(seen)
    } else {
        f64::INFINITY
    };
    let st = if sym_tick > 0.0 { sym_tick } else { f64::INFINITY };
    let t = nice.min(st);
    if t.is_finite() { t } else { 0.01 }
}

/// Decimals for prices on a grid of `group`.
fn decimals(group: f64, sym: &opentern_core::Symbol) -> usize {
    crate::widgets::decimals_of(group).min(sym.precision().max(crate::widgets::decimals_of(group)))
}

/// The Trade toggle's width.
fn trade_width(ui: &Ui, t: &Theme) -> f32 {
    let w = |s: &str, font| ui.painter().layout_no_wrap(s.to_string(), font, t.text).size().x;
    10.0 + w(tr("Trade"), theme::medium(12.5)) + 6.0 + w(tr("PAPER"), theme::semibold(9.0)) + 10.0 + 10.0
}

/// Whether the DOM's footer (position and P&L, then its buttons) fits on
/// one line of the panel.
fn footer_fits(
    ui: &Ui,
    t: &Theme,
    position: Option<&opentern_engine::paper::Position>,
    orders: usize,
    last: f64,
) -> bool {
    let gap = ui.spacing().item_spacing.x;
    let width = |s: String, font| ui.painter().layout_no_wrap(s, font, t.text).size().x;
    let mut need = 0.0;
    if let Some(pos) = position {
        let label = if pos.qty > 0.0 {
            trf!("Long {}", amount(pos.qty.abs()))
        } else {
            trf!("Short {}", amount(pos.qty.abs()))
        };
        need += width(label, theme::semibold(11.5)) + 12.0 + gap;
        if last.is_finite() {
            let pnl = ((last - pos.avg) * pos.qty).abs();
            need += width(format!("+{}", crate::format::price(pnl, 2)), theme::semibold(12.0)) + gap;
        }
        need += width(trc("position", "Close").to_string(), theme::medium(13.0)) + 16.0 + gap;
    }
    if orders > 0 {
        need += width(trf!("Cancel {orders}"), theme::medium(13.0)) + 16.0 + gap;
    }
    need <= ui.available_width()
}

/// Padding inside the panel's menus: tighter than elsewhere, so a narrow
/// panel's rows fit.
const MENU_PAD: f32 = 8.0;

/// What a menu showing `text` needs inside its padding: the text, the
/// arrow and the gap between.
fn menu_width(ui: &Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let w = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, Color32::WHITE)
        .size()
        .x;
    w + ui.spacing().icon_width + ui.spacing().icon_spacing + 2.0
}

fn group_label(g: f64) -> String {
    crate::format::price(g, crate::widgets::decimals_of(g))
}

/// An amount in coins, or its value at `price`.
fn shown(q: f64, price: f64, quote: bool) -> String {
    amount(if quote { q * price } else { q })
}

fn signed_shown(v: f64, price: f64, quote: bool) -> String {
    signed(if quote { v * price } else { v })
}

/// What counts as a big order: three times the median of what's shown.
fn big_cut(qs: impl Iterator<Item = f64>) -> f64 {
    let mut v: Vec<f64> = qs.filter(|q| *q > 0.0).collect();
    if v.len() < 4 {
        return f64::INFINITY;
    }
    v.sort_by(f64::total_cmp);
    v[v.len() / 2] * 3.0
}

/// Order sizes worth about 50 to 10,000 in the quote currency, rounded
/// to 1, 2 or 5 of a power of ten.
fn qty_presets(price: f64) -> Vec<f64> {
    if !(price > 0.0 && price.is_finite()) {
        return vec![0.1, 1.0, 10.0, 100.0];
    }
    let mut out: Vec<f64> = Vec::new();
    for value in [50.0, 250.0, 1000.0, 5000.0, 10000.0] {
        let raw = value / price;
        let p = 10f64.powf(raw.log10().floor());
        let nice = [1.0, 2.0, 5.0, 10.0]
            .into_iter()
            .map(|m| m * p)
            .min_by(|a, b| (a - raw).abs().total_cmp(&(b - raw).abs()))
            .unwrap_or(raw);
        if !out.iter().any(|x| (x - nice).abs() < nice * 1e-9) {
            out.push(nice);
        }
    }
    out
}

fn clock(ms: i64, tz: &jiff::tz::TimeZone) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .map(|ts| ts.to_zoned(tz.clone()).strftime("%H:%M").to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_pick_limit_or_stop_at_the_exact_row_price() {
        let g = Grid::new(0.01, 5.0);
        let row = g.bid_row(59_472.31);
        let price = g.price(row);
        assert_eq!(price, 59_470.0, "the row's own price, a whole tick multiple");
        assert!(matches!(order_kind(true, price, 59_492.86), Kind::Limit(p) if p == 59_470.0));
        assert!(
            matches!(order_kind(true, 59_500.0, 59_492.86), Kind::Stop(_)),
            "a buy above is a stop"
        );
        assert!(matches!(order_kind(false, 59_500.0, 59_492.86), Kind::Limit(_)));
        assert!(matches!(order_kind(false, 59_480.0, 59_492.86), Kind::Stop(_)));
    }

    /// The real panel on demo data: the tabs draw, Trade off ignores
    /// clicks, Trade on places a paper limit at the row's exact price.
    #[test]
    fn the_ladder_trades_only_when_asked() {
        let mut d = crate::drive::Driver::new("dom");
        d.app.layout.widget = Some(crate::shell::Widget::Dom);
        d.wait(|a| a.dom.feed.as_ref().is_some_and(|f| !f.snapshot().bids.is_empty()));
        // The coarsest grouping: the demo price moves in real time, and on a
        // loaded machine it passed a few fine rows between two clicks (the
        // order filled, or became a stop). Coarse rows are far apart.
        let snap = d.app.dom.feed.as_ref().unwrap().snapshot();
        let (_, choices) = d.app.dom_grid(&snap, None);
        let coarsest = *choices.last().expect("group choices");
        let groups: BTreeMap<String, f64> = [(d.app.chart.symbol.id.clone(), coarsest)].into();
        for tab in [DomTab::Book, DomTab::Delta, DomTab::Dom] {
            d.app.dom.settings = Some(DomSettings {
                tab,
                auto_center: false,
                groups: groups.clone(),
                ..DomSettings::default()
            });
            for _ in 0..20 {
                d.frame(vec![]);
            }
            assert!(d.texts().iter().any(|t| t == crate::i18n::tr("Price")), "{tab:?} draws");
        }
        // A bid row well under the market, read just before each click (the
        // demo book keeps moving). Only the ladder's own price column
        // counts, not other numbers on screen.
        fn deep_row(d: &mut crate::drive::Driver) -> (f64, egui::Pos2) {
            d.frame(vec![]);
            let best = d.app.dom.feed.as_ref().unwrap().snapshot().bids[0].0;
            let bids_x = d.text_rects(crate::i18n::tr("Bids"))[0].center().x;
            let price = d.text_rects(crate::i18n::tr("Price"))[0];
            let mut below: Vec<(f64, f32)> = d
                .labelled_rects()
                .into_iter()
                .filter(|(_, r, _)| (r.center().x - price.center().x).abs() < 40.0 && r.top() > price.bottom())
                .filter_map(|(s, r, _)| s.parse::<f64>().ok().map(|p| (p, r.center().y)))
                .filter(|(p, _)| *p < best - 1e-9)
                .collect();
            below.sort_by(|a, b| b.0.total_cmp(&a.0));
            assert!(below.len() > 8, "the ladder shows rows under the market: {below:?}");
            let row = below[8];
            (row.0, egui::pos2(bids_x, row.1))
        }
        let (_, at) = deep_row(&mut d);
        d.click(at);
        assert!(d.app.paper.account.orders.is_empty(), "Trade is off");
        d.app.dom.trade = true;
        std::thread::sleep(SETTLE + Duration::from_millis(50));
        let (row_price, at) = deep_row(&mut d);
        d.click(at);
        let o = d.app.paper.account.orders.first().expect("an order");
        assert!(o.buy);
        assert!(
            matches!(o.kind, Kind::Limit(p) if (p - row_price).abs() < 1e-9),
            "{:?} vs {}",
            o.kind,
            row_price
        );
        // It shows on its row; its × cancels it.
        let tag = format!("{} ×", amount(o.qty));
        for _ in 0..3 {
            d.frame(vec![]);
        }
        let at = d.text_rects(&tag).first().copied().expect("the order's tag").center();
        d.click(at);
        assert!(d.app.paper.account.orders.is_empty(), "× cancels");
        assert_eq!(d.app.panics, 0);
    }

    /// A thin book (Coinbase's BTC-USDT: $28 between the best bid and ask,
    /// the last trade by the bid): the ladder centres between the two, so a
    /// 27-row ladder in $2 steps shows both; on the last trade it showed no
    /// asks.
    #[test]
    fn a_wide_spread_still_shows_both_sides() {
        let mut s = Snapshot::new(Status::Live);
        s.bids = vec![(60133.33, 0.009), (60132.11, 0.007)];
        s.asks = vec![(60161.14, 0.005), (60161.15, 0.002)];
        s.last = Some(opentern_data::book::Trade {
            time: 0,
            price: 60133.33,
            qty: 0.01,
            side: Some(opentern_data::book::Side::Sell),
        });
        let g = Grid::new(0.01, 2.0);
        let n = 27;
        for centre in [focus_row(&s, g), centre_row(&s, g)] {
            let top = centre.unwrap() + (n / 2) * g.k;
            let rows = view::ladder(&s, g, top, n as usize, 30);
            let (bids, asks) = (rows.iter().any(|r| r.bid > 0.0), rows.iter().any(|r| r.ask > 0.0));
            if centre == centre_row(&s, g) {
                assert!(bids && asks, "both sides show");
            } else {
                assert!(bids && !asks, "the old centre lost the asks");
            }
        }
        // A one-tick spread centres where it always did.
        s.asks = vec![(60133.34, 0.5)];
        assert_eq!(centre_row(&s, g), focus_row(&s, g));
    }

    #[test]
    fn presets_and_ticks_are_sensible() {
        let q = qty_presets(60_000.0);
        assert_eq!(q[0], 0.001);
        assert!(q.iter().all(|x| *x > 0.0 && x * 60_000.0 <= 20_000.0));
        assert_eq!(qty_presets(0.1)[0], 500.0);
        let mut s = opentern_data::book::Snapshot::new(Status::Live);
        s.bids = vec![(100.03, 1.0), (100.02, 1.0), (99.99, 1.0)];
        assert!((book_tick(&s, 0.0) - 0.01).abs() < 1e-12);
        assert!(
            (book_tick(&s, 0.001) - 0.001).abs() < 1e-12,
            "the symbol's finer tick wins"
        );
        assert_eq!(big_cut([1.0, 1.0, 2.0].into_iter()), f64::INFINITY, "too few to judge");
        assert_eq!(big_cut([1.0, 1.0, 2.0, 3.0, 9.0].into_iter()), 6.0);
    }
}
