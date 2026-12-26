//! The smaller side widgets: Hotlists (top movers), News for the chart's
//! symbol, and the Calendar (market holidays and early closes, and the
//! symbol's dividends and splits).

use crate::app::App;
use crate::i18n::{date, tr, trf, trm};
use crate::icons::ph;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use egui::{Sense, Ui, pos2, vec2};
use opentern_data::Request;
use opentern_data::feeds::{HotKind, HotMarket, HotRow, NewsItem};
use std::time::{Duration, Instant};

pub struct Side {
    pub market: HotMarket,
    pub kind: HotKind,
    /// The Calendar's folded sections, by title (settings key
    /// `calendar_folded`; read on first use).
    folded: Option<std::collections::HashSet<String>>,
    /// The Calendar's view.
    pub cal_tab: CalTab,
    /// The Object tree widget's view: the tree or the Data window.
    pub obj_tab: ObjTab,
    /// The markets it follows, by key (settings key `calendar_markets`;
    /// read on first use).
    cal_markets: Option<Vec<String>>,
    /// Sessions, worked out once a minute (`sessions.rs`).
    pub(crate) sessions: crate::sessions::Cache,
}

/// The Object tree widget's views.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ObjTab {
    #[default]
    Tree,
    Data,
}

/// The Calendar's views.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CalTab {
    /// Trading sessions: the forex sessions' clock and the markets'
    /// hours (`sessions.rs`).
    #[default]
    Sessions,
    Upcoming,
    Holidays,
    /// The chart's symbol: its dividends and splits.
    Symbol,
}

impl Default for Side {
    fn default() -> Self {
        Side {
            market: HotMarket::Crypto,
            kind: HotKind::Gainers,
            folded: None,
            cal_tab: CalTab::default(),
            obj_tab: ObjTab::default(),
            cal_markets: None,
            sessions: Default::default(),
        }
    }
}

/// A hotlist: its market and what it ranks by.
pub(crate) type HotList = (HotMarket, HotKind);

/// What Hotlists and News fetched, for every window: two of them on the
/// same list ask once, and going back to one asks when it's due.
#[derive(Default)]
pub(crate) struct Lists {
    seq: u64,
    hot: Vec<(HotList, Fetched<HotRow>)>,
    news: Vec<(String, Fetched<NewsItem>)>,
}

/// A list as last fetched.
struct Fetched<T> {
    seq: u64,
    /// When it was last asked for.
    asked: Option<Instant>,
    /// The answer is still out.
    out: bool,
    /// When the rows shown came.
    came: Option<Instant>,
    got: Option<Result<Vec<T>, String>>,
}

impl<T> Default for Fetched<T> {
    fn default() -> Self {
        Fetched {
            seq: 0,
            asked: None,
            out: false,
            came: None,
            got: None,
        }
    }
}

impl<T> Fetched<T> {
    /// Asks again every `every` seconds, or `RETRY` after a failure (the
    /// connection may be back). The time until then.
    fn wait(&self, every: u64) -> Duration {
        let every = if matches!(self.got, Some(Err(_))) { RETRY } else { every };
        self.asked.map_or(Duration::ZERO, |at| {
            Duration::from_secs(every).saturating_sub(at.elapsed())
        })
    }

    fn ask(&mut self, seq: u64) {
        (self.seq, self.asked, self.out) = (seq, Some(Instant::now()), true);
    }

    fn take(&mut self, result: Result<Vec<T>, String>) {
        self.out = false;
        self.came = Some(Instant::now());
        self.got = Some(result);
    }
}

/// How many symbols' headlines are kept.
const NEWS_KEPT: usize = 24;
/// Where the lists' request numbers start.
const HOT_SEQ: u64 = 1 << 50;
const NEWS_SEQ: u64 = 1 << 51;

/// The entry for `key`, made if there's none.
fn entry<K: PartialEq + Clone, T>(list: &mut Vec<(K, Fetched<T>)>, key: &K) -> usize {
    list.iter().position(|(k, _)| k == key).unwrap_or_else(|| {
        list.push((key.clone(), Fetched::default()));
        list.len() - 1
    })
}

impl Lists {
    pub(crate) fn hot(&self, list: HotList) -> Option<&Result<Vec<HotRow>, String>> {
        self.hot.iter().find(|(k, _)| *k == list)?.1.got.as_ref()
    }

    /// Every hotlist's rows that came.
    pub(crate) fn hot_rows(&mut self) -> impl Iterator<Item = &mut Vec<HotRow>> {
        let got = self.hot.iter_mut().filter_map(|(_, f)| f.got.as_mut());
        got.filter_map(|r| r.as_mut().ok())
    }

    #[cfg(test)]
    pub(crate) fn put_hot(&mut self, list: HotList, rows: Vec<HotRow>) {
        let k = entry(&mut self.hot, &list);
        self.hot[k].1.take(Ok(rows));
    }

    /// How many lists were asked for in this run.
    #[cfg(test)]
    pub(crate) fn asked(&self) -> u64 {
        self.seq
    }
}

/// Seconds before a failed list asks again.
const RETRY: u64 = 15;

fn ago(ms: i64) -> String {
    let s = (jiff::Timestamp::now().as_millisecond() - ms).max(0) / 1000;
    match s {
        s if s < 3600 => trf!("{}m ago", (s / 60).max(1)),
        s if s < 86_400 => trf!("{}h ago", s / 3600),
        s => trf!("{}d ago", s / 86_400),
    }
}

impl App {
    /// A hotlist or headlines came.
    pub(crate) fn lists_event(&mut self, e: opentern_data::Event) {
        match e {
            opentern_data::Event::Hotlist { seq, result } => {
                if let Some((list, f)) = self.lists.hot.iter_mut().find(|(_, f)| f.seq == seq) {
                    let list = *list;
                    f.take(result);
                    self.share_hotlist(list);
                }
            }
            // One the agent asked for.
            opentern_data::Event::News { seq, result } if seq >= crate::claude::news::NEWS_BASE => {
                self.claude.news.insert(seq, result);
            }
            opentern_data::Event::News { seq, result } => {
                if let Some((_, f)) = self.lists.news.iter_mut().find(|(_, f)| f.seq == seq) {
                    f.take(result);
                }
            }
            _ => {}
        }
    }

    /// Asks for a hotlist when it's due: every minute while something shows
    /// it. How long until it's due again.
    pub(crate) fn ask_hotlist(&mut self, list: HotList) -> Duration {
        let k = entry(&mut self.lists.hot, &list);
        let hot = &mut self.lists.hot[k].1;
        if hot.wait(60).is_zero() {
            // Prices from a while ago aren't shown while the new ones come.
            if hot.came.is_some_and(|at| at.elapsed() >= crate::chart::STALE_AFTER) {
                hot.got = None;
            }
            self.lists.seq += 1;
            hot.ask(HOT_SEQ + self.lists.seq);
            self.hub.send(Request::Hotlist {
                seq: hot.seq,
                market: list.0,
                kind: list.1,
            });
        }
        hot.wait(60)
    }

    pub(crate) fn hotlists_widget(&mut self, ui: &mut Ui, t: &Theme) {
        let sd = &mut self.side;
        let markets = [
            (HotMarket::Crypto, tr("Crypto")),
            (HotMarket::UsStocks, "NYSE · NASDAQ"),
            (HotMarket::India, "NSE · BSE"),
        ];
        crate::shell::small_buttons(ui, t, "hot-market", &mut sd.market, &markets);
        // India has no volume list.
        let india = sd.market == HotMarket::India;
        if india && sd.kind == HotKind::Volume {
            sd.kind = HotKind::Gainers;
        }
        let kinds = [
            (HotKind::Gainers, tr("Gainers")),
            (HotKind::Losers, tr("Losers")),
            (HotKind::Volume, tr("Volume leaders")),
        ];
        crate::shell::small_buttons(ui, t, "hot-kind", &mut sd.kind, &kinds[..if india { 2 } else { 3 }]);
        // Every minute while open.
        let list = (sd.market, sd.kind);
        ui.ctx().request_repaint_after(self.ask_hotlist(list));
        ui.add_space(6.0);
        let mut open = None;
        match self.lists.hot(list) {
            None => {
                ui.label(egui::RichText::new(tr("Loading…")).color(t.text3));
            }
            Some(Err(e)) => {
                ui.label(egui::RichText::new(trm(e)).color(t.text3));
            }
            Some(Ok(rows)) => {
                // The exchanges' change is over a rolling 24 hours; Yahoo's
                // is since the previous session's close.
                let (chg, tip) = match self.side.market {
                    HotMarket::Crypto => (tr("Chg% 24h"), tr("Change over the last 24 hours")),
                    _ => (tr("Chg% today"), tr("Change since the previous close")),
                };
                let (cols, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
                let p = ui.painter();
                let head = |p: &egui::Painter, x: f32, align: egui::Align2, text: &str| {
                    p.text(
                        egui::pos2(x, cols.center().y),
                        align,
                        text,
                        theme::medium(11.5),
                        t.text3,
                    )
                };
                head(p, cols.left() + 6.0, egui::Align2::LEFT_CENTER, tr("Symbol"));
                // The changes take what they need, the price ends before them,
                // and a name too long for the rest is cut.
                let changes: Vec<String> = rows.iter().map(|r| crate::format::signed_pct(r.change_pct)).collect();
                let font = theme::regular(12.5);
                let widest = crate::widgets::widest(ui, font.clone(), changes.iter().map(String::as_str));
                let widest = widest.max(crate::widgets::widest(ui, theme::medium(11.5), [chg]));
                let last = 6.0 + widest + 14.0;
                // (The rows below end before their scrollbar.)
                let right = cols.right() - ui.spacing().scroll.allocated_width();
                head(p, right - last, egui::Align2::RIGHT_CENTER, tr("Last"));
                let r = head(p, right - 6.0, egui::Align2::RIGHT_CENTER, chg);
                ui.interact(r, ui.id().with("hot-chg"), Sense::hover()).tip(tip);
                egui::ScrollArea::vertical()
                    .id_salt("hot")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for r in rows {
                            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
                            ui.painter().rect_filled(
                                rect,
                                6,
                                crate::motion::with_alpha(t.hover_wash(), crate::motion::hover(&resp)),
                            );
                            let p = ui.painter();
                            let col = if r.change_pct >= 0.0 { t.up() } else { t.down() };
                            p.text(
                                rect.right_center() - vec2(6.0, 0.0),
                                egui::Align2::RIGHT_CENTER,
                                crate::format::signed_pct(r.change_pct),
                                theme::regular(12.5),
                                col,
                            );
                            let price = p.text(
                                rect.right_center() - vec2(last, 0.0),
                                egui::Align2::RIGHT_CENTER,
                                crate::format::price(r.last, if r.last < 1.0 { 5 } else { 2 }),
                                font.clone(),
                                t.text2,
                            );
                            let name = theme::medium(12.5);
                            let room = price.left() - rect.left() - 14.0;
                            p.text(
                                rect.left_center() + vec2(6.0, 0.0),
                                egui::Align2::LEFT_CENTER,
                                crate::format::elide_to(p, r.symbol.ticker(), &name, room),
                                name,
                                t.text,
                            );
                            // Crypto rows come from several exchanges: which one.
                            let venue = crate::dialogs::symbol::venue_name(r.symbol.exchange());
                            let resp = match (r.symbol.description.is_empty(), r.symbol.kind) {
                                (true, _) => resp,
                                (false, opentern_core::AssetKind::Crypto) => {
                                    resp.tip(format!("{} · {venue}", r.symbol.description))
                                }
                                (false, _) => resp.tip(&r.symbol.description),
                            };
                            if resp.clicked() {
                                open = Some(r.symbol.clone());
                            }
                        }
                    });
            }
        }
        if let Some(s) = open {
            self.pick_symbol(s);
        }
    }

    pub(crate) fn news_widget(&mut self, ui: &mut Ui, t: &Theme) {
        let id = self.chart.symbol.id.clone();
        // Every 5 minutes.
        let k = entry(&mut self.lists.news, &id);
        let news = &mut self.lists.news[k].1;
        if news.wait(300).is_zero() {
            self.lists.seq += 1;
            news.ask(NEWS_SEQ + self.lists.seq);
            self.hub.send(Request::News {
                seq: news.seq,
                symbol: self.chart.symbol.clone(),
            });
        }
        ui.ctx().request_repaint_after(news.wait(300));
        // Turns while a refresh is out, and long enough to be seen.
        let spinning = news.out || news.asked.is_some_and(|at| at.elapsed() < Duration::from_millis(700));
        let mut refresh = false;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(trf!("About {}", self.chart.symbol.ticker())).color(t.text3));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                refresh =
                    crate::widgets::spin_button(ui, t, crate::icons::ph::ARROWS_CLOCKWISE, tr("Refresh"), spinning)
                        .clicked()
                        && !spinning;
            });
        });
        if refresh {
            // A failure shows "Loading…" again; headlines stay until new ones come.
            if matches!(news.got, Some(Err(_))) {
                news.got = None;
            }
            news.asked = None;
        }
        ui.add_space(4.0);
        let mut open = None;
        match &news.got {
            None => {
                ui.label(egui::RichText::new(tr("Loading…")).color(t.text3));
            }
            Some(Err(e)) => {
                ui.label(egui::RichText::new(trm(e)).color(t.text3));
            }
            Some(Ok(items)) if items.is_empty() => {
                ui.label(egui::RichText::new(tr("No headlines right now.")).color(t.text3));
            }
            Some(Ok(items)) => {
                egui::ScrollArea::vertical()
                    .id_salt("news")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for n in items {
                            let r = egui::Frame::new()
                                .inner_margin(egui::Margin::symmetric(4, 6))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(egui::RichText::new(&n.title).font(theme::medium(12.5)).color(t.text));
                                    ui.label(
                                        egui::RichText::new(format!("{} · {}", n.publisher, ago(n.time)))
                                            .color(t.text3)
                                            .size(11.5),
                                    );
                                });
                            let resp = r
                                .response
                                .interact(Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            ui.painter().rect_filled(
                                r.response.rect,
                                6,
                                crate::motion::with_alpha(t.hover_wash(), crate::motion::hover(&resp)),
                            );
                            if resp.clicked() {
                                open = Some(n.link.clone());
                            }
                        }
                    });
            }
        }
        if let Some(link) = open {
            crate::app::open_url(&link);
        }
        // The headlines of symbols left longest ago go.
        if self.lists.news.len() > NEWS_KEPT {
            self.lists.news.sort_by_key(|(_, f)| std::cmp::Reverse(f.asked));
            self.lists.news.truncate(NEWS_KEPT);
        }
    }

    /// The markets the Calendar follows (settings key `calendar_markets`;
    /// US and India until picked).
    pub(crate) fn cal_picked(&mut self) -> Vec<&'static CalMarket> {
        if self.side.cal_markets.is_none() {
            let saved: Option<Vec<String>> = self
                .store
                .value(MARKETS_KEY)
                .and_then(|s| serde_json::from_str(&s).ok());
            self.side.cal_markets = Some(saved.unwrap_or_else(|| vec!["us".into(), "india".into()]));
        }
        let keys = self.side.cal_markets.as_deref().unwrap_or_default();
        CAL_MARKETS.iter().filter(|m| keys.iter().any(|k| k == m.key)).collect()
    }

    fn cal_toggle(&mut self, key: &str) {
        let _ = self.cal_picked();
        let list = self.side.cal_markets.get_or_insert_with(Vec::new);
        match list.iter().position(|k| k == key) {
            Some(i) => {
                list.remove(i);
            }
            None => list.push(key.to_string()),
        }
        let json = serde_json::to_string(list).unwrap_or_default();
        self.save_value(MARKETS_KEY, &json);
    }

    /// The market picker at the top right of the Calendar: the markets
    /// followed, and a menu to tick them and the forex sessions (those
    /// only show in Sessions).
    pub(crate) fn calendar_picker(&mut self, ui: &mut Ui, t: &Theme) {
        let picked = self.cal_picked();
        let fx = self.fx_picked();
        let mut names: Vec<&str> = picked.iter().map(|m| tr(m.short)).collect();
        if !fx.is_empty() && self.side.cal_tab == CalTab::Sessions {
            names.insert(0, tr("Forex"));
        }
        let label = match names.len() {
            0 => tr("Markets").to_string(),
            1..=3 => names.join(" · "),
            n => format!("{} · {} +{}", names[0], names[1], n - 2),
        };
        // The names while there's room beside the title, else a globe.
        let named = format!("{label}  {}", ph::CARET_DOWN);
        let fits = crate::widgets::widest(ui, theme::medium(12.5), [named.as_str()]) + 24.0 <= ui.available_width();
        let short = format!("{}  {}", ph::GLOBE, ph::CARET_DOWN);
        let resp = crate::shell::small_button(ui, t, if fits { &named } else { &short }, false);
        let resp = if fits { resp } else { resp.tip(label) };
        self.still_open(ui, &resp, "calendar-markets");
        let mut toggle = None;
        let mut fx_toggle = None;
        let sessions = self.side.cal_tab == CalTab::Sessions;
        // As tall as the window allows; the rest scrolls.
        let max_h = (ui.ctx().content_rect().height() - 80.0).max(200.0);
        egui::Popup::menu(&resp)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                // A fixed width: a right-to-left layout here would take
                // all the room offered.
                const W: f32 = 250.0;
                ui.set_width(W);
                ui.spacing_mut().item_spacing.y = 0.0;
                // A box's edge shows on the menu's surface.
                ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, t.text3);
                egui::ScrollArea::vertical()
                    .id_salt("calendar-markets")
                    .max_height(max_h)
                    .show(ui, |ui| {
                        ui.set_width(W);
                        // The forex sessions only show in Sessions: first there.
                        if sessions {
                            crate::widgets::menu_heading(ui, t, tr("Forex sessions"));
                            for s in &opentern_series::builtins::FX_SESSIONS {
                                let mut on = fx.iter().any(|f| f.key == s.key);
                                let row = ui
                                    .horizontal(|ui| {
                                        ui.add_space(8.0);
                                        if crate::widgets::checkbox(ui, &mut on, tr(s.name)).changed() {
                                            fx_toggle = Some(s.key);
                                        }
                                    })
                                    .response;
                                // Its colour on the clock and the chart.
                                let c =
                                    egui::Color32::from_rgb((s.color >> 16) as u8, (s.color >> 8) as u8, s.color as u8);
                                ui.painter().circle_filled(
                                    pos2(row.rect.left() + W - 12.0, row.rect.center().y),
                                    4.0,
                                    c,
                                );
                            }
                        }
                        // Every market under its region, as listed.
                        let mut first = !sessions;
                        for region in REGIONS {
                            if !first {
                                crate::widgets::menu_rule(ui, t);
                            }
                            first = false;
                            crate::widgets::menu_heading(ui, t, tr(region));
                            for m in CAL_MARKETS.iter().filter(|m| m.region == region) {
                                let mut on = picked.iter().any(|p| p.key == m.key);
                                let row = ui
                                    .horizontal(|ui| {
                                        ui.add_space(8.0);
                                        if crate::widgets::checkbox(ui, &mut on, tr(m.name)).changed() {
                                            toggle = Some(m.key);
                                        }
                                    })
                                    .response;
                                ui.painter().text(
                                    pos2(row.rect.left() + W - 8.0, row.rect.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    m.note,
                                    theme::regular(11.5),
                                    t.text3,
                                );
                            }
                        }
                    });
            });
        if let Some(k) = toggle {
            self.cal_toggle(k);
        }
        if let Some(k) = fx_toggle {
            self.fx_toggle(k);
        }
    }

    pub(crate) fn calendar_widget(&mut self, ui: &mut Ui, t: &Theme) {
        if self.side.folded.is_none() {
            let saved = self.store.value(FOLDED_KEY).unwrap_or_default();
            self.side.folded = Some(serde_json::from_str(&saved).unwrap_or_default());
        }
        // Every stock gets its own view (earnings, even with no dividends or
        // splits), and anything else that has events (a fund's dividends).
        let corporate = opentern_data::earnings::applies(&self.chart.symbol)
            || self
                .chart
                .corporate
                .as_ref()
                .is_some_and(|c| !c.dividends.is_empty() || !c.splits.is_empty() || !c.earnings.is_empty());
        if !corporate && self.side.cal_tab == CalTab::Symbol {
            self.side.cal_tab = CalTab::Upcoming;
        }
        let ticker = self.chart.symbol.ticker().to_string();
        let mut options = vec![
            (CalTab::Sessions, tr("Sessions")),
            (CalTab::Upcoming, tr("Upcoming")),
            (CalTab::Holidays, tr("Holidays")),
        ];
        if corporate {
            options.push((CalTab::Symbol, ticker.as_str()));
        }
        crate::widgets::segmented_within(ui, t, &mut self.side.cal_tab, &options, ui.available_width());
        ui.add_space(8.0);
        let picked = self.cal_picked();
        let mut toggled: Vec<String> = Vec::new();
        egui::ScrollArea::vertical()
            .id_salt("calendar")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0;
                match self.side.cal_tab {
                    CalTab::Sessions => self.calendar_sessions(ui, t),
                    CalTab::Upcoming => self.calendar_upcoming(ui, t, &picked),
                    CalTab::Holidays => {
                        let today = jiff::Timestamp::now().to_zoned(self.chart.tz.clone()).date();
                        calendar_holidays(ui, t, &picked, today, self.side.folded.as_ref(), &mut toggled)
                    }
                    CalTab::Symbol => self.calendar_symbol(ui, t),
                }
            });
        if !toggled.is_empty() {
            let set = self.side.folded.get_or_insert_with(Default::default);
            for name in toggled {
                if !set.remove(&name) {
                    set.insert(name);
                }
            }
            let json = serde_json::to_string(&set.iter().collect::<Vec<_>>()).unwrap_or_default();
            self.save_value(FOLDED_KEY, &json);
        }
    }

    /// What's coming for the markets followed: economic releases, holidays,
    /// early closes and special sessions (one row when several markets
    /// share one), and the chart's dividends, in this computer's time:
    /// Today, This week, then Later.
    fn calendar_upcoming(&mut self, ui: &mut Ui, t: &Theme, picked: &[&'static CalMarket]) {
        use opentern_core::calendar::{Special, upcoming};
        use opentern_core::economy::{Region, releases};
        if picked.is_empty() {
            crate::widgets::empty_state(ui, t, ph::CALENDAR_BLANK, tr("Pick the markets to follow"));
            return;
        }
        // The chart's time zone (Exchange, UTC, this computer's or a city).
        let tz = self.chart.tz.clone();
        let now = jiff::Timestamp::now();
        let now_ms = now.as_millisecond();
        let today = now.to_zoned(tz.clone()).date();
        const DAYS: i64 = 45;
        let end = today.checked_add(jiff::Span::new().days(DAYS)).unwrap_or(today);
        // The week ends on Sunday.
        let week_end = today
            .checked_add(jiff::Span::new().days((7 - today.weekday().to_monday_one_offset() as i64) % 7))
            .unwrap_or(today);
        let local = |ms: i64| {
            jiff::Timestamp::from_millisecond(ms)
                .map(|ts| ts.to_zoned(tz.clone()))
                .ok()
        };
        let mut rows: Vec<CalRow> = Vec::new();
        // Economic releases.
        let mut regions: Vec<Region> = Vec::new();
        for m in picked {
            if let Some(r) = Region::of(m.market)
                && !regions.contains(&r)
            {
                regions.push(r);
            }
        }
        let from = today.yesterday().unwrap_or(today);
        let to = end.tomorrow().unwrap_or(end);
        for r in releases(&regions, from, to) {
            let (day, sort) = match r.at.and_then(local) {
                Some(z) => (z.date(), z.timestamp().as_millisecond()),
                // No set time: its own day, after the timed ones.
                None => (r.day, i64::MAX / 2),
            };
            if day < today || day > end {
                continue;
            }
            rows.push(CalRow {
                day,
                sort,
                flags: vec![r.region.flag()],
                title: release_name(r.name).to_string(),
                sub: String::new(),
                at: r.at,
                impact: r.impact,
                pill: None,
                mark: None,
            });
        }
        // Holidays, early closes and special sessions; one row when several
        // markets keep the same one.
        for m in picked {
            for (d, what) in upcoming(m.market, today, DAYS + 1) {
                let (title, pill, tone) = match &what {
                    Special::Holiday(n) => (tr(n).to_string(), tr("Closed").to_string(), t.text2),
                    Special::EarlyClose(at) => (
                        tr("Early close").to_string(),
                        trf!("Closes {}", at.strftime("%H:%M")),
                        t.warn,
                    ),
                    Special::Session(n, open, close) => (
                        tr(n).to_string(),
                        format!("{}–{}", open.strftime("%H:%M"), close.strftime("%H:%M")),
                        t.accent,
                    ),
                };
                // The same day off under two names ("Christmas Day",
                // "Christmas"): one row, the shorter name.
                let same = |a: &str, b: &str| {
                    let (a, b) = (a.to_lowercase(), b.to_lowercase());
                    a.contains(&b) || b.contains(&a)
                };
                match rows.iter_mut().find(|r| {
                    r.day == d
                        && r.impact == 0
                        && !r.flags.is_empty()
                        && same(&r.title, &title)
                        && r.pill.as_ref().is_some_and(|p| p.0 == pill)
                }) {
                    Some(r) => {
                        r.flags.push(m.flag);
                        r.sub = format!("{} · {}", r.sub, tr(m.short));
                        if title.chars().count() < r.title.chars().count() {
                            r.title = title;
                        }
                    }
                    None => rows.push(CalRow {
                        day: d,
                        sort: i64::MIN / 2,
                        flags: vec![m.flag],
                        title,
                        sub: tr(m.short).to_string(),
                        at: None,
                        impact: 0,
                        pill: Some((pill, tone)),
                        mark: None,
                    }),
                }
            }
        }
        // The chart's own dividends and earnings ahead. Their dates are the
        // exchange's days (kept as UTC midnight), so never shifted.
        if let Some(c) = &self.chart.corporate {
            let day_of = |ms: i64| {
                jiff::Timestamp::from_millisecond(ms)
                    .ok()
                    .map(|t| t.to_zoned(jiff::tz::TimeZone::UTC).date())
            };
            let ticker = self.chart.symbol.ticker().to_string();
            let cur = currency_prefix(&self.chart.symbol);
            let mut add = |ms: i64, mark: char, title: String, sub: String| {
                if let Some(d) = day_of(ms)
                    && d >= today
                    && d <= end
                {
                    rows.push(CalRow {
                        day: d,
                        sort: i64::MIN / 4,
                        flags: Vec::new(),
                        title,
                        sub,
                        at: None,
                        impact: 0,
                        pill: None,
                        mark: Some(mark),
                    });
                }
            };
            for (ts, v) in &c.dividends {
                add(*ts, 'D', trf!("{} dividend", ticker), format!("{cur}{}", amount(*v)));
            }
            for e in c.earnings.iter().filter(|e| e.eps.is_none()) {
                let sub = e
                    .estimate
                    .map(|est| trf!("EPS estimate {}", eps2(est)))
                    .unwrap_or_default();
                add(e.time, 'e', trf!("{} earnings", ticker), sub);
            }
        }
        rows.sort_by_key(|r| (r.day, r.sort));
        if rows.is_empty() {
            crate::widgets::empty_state(ui, t, ph::CALENDAR_CHECK, tr("Nothing coming up"));
            return;
        }
        // The next timed release still to come, today: its countdown.
        let next = rows
            .iter()
            .position(|r| r.day == today && r.at.is_some_and(|a| a > now_ms));
        if next.is_some() {
            ui.ctx().request_repaint_after(Duration::from_secs(20));
        }
        let mut group = None;
        for (i, r) in rows.iter().enumerate() {
            let g = if r.day == today {
                0
            } else if r.day <= week_end {
                1
            } else {
                2
            };
            if group != Some(g) {
                group = Some(g);
                ui.add_space(if i == 0 { 0.0 } else { 8.0 });
                let (name, c) = match g {
                    0 => (tr("Today"), t.accent),
                    1 => (tr("This week"), t.text3),
                    _ => (tr("Later"), t.text3),
                };
                ui.label(egui::RichText::new(name).font(theme::medium(12.0)).color(c));
                ui.add_space(2.0);
            }
            let when = match g {
                0 => {
                    r.at.and_then(local)
                        .map(|z| z.strftime("%H:%M").to_string())
                        .unwrap_or_default()
                }
                1 => tr(&r.day.strftime("%a").to_string()).to_string(),
                _ => day_month(&r.day.to_zoned(tz.clone()).unwrap_or_else(|_| now.to_zoned(tz.clone()))),
            };
            // Further out the time moves under the name.
            let mut sub = r.sub.clone();
            if g > 0
                && let Some(z) = r.at.and_then(local)
            {
                sub = z.strftime("%H:%M").to_string();
            }
            let countdown = (Some(i) == next).then(|| until(r.at.unwrap_or(now_ms) - now_ms));
            let past = r.day == today && r.at.is_some_and(|a| a <= now_ms);
            cal_row(ui, t, &self.logos, r, &when, &sub, countdown.as_deref(), past);
        }
    }

    /// The chart's dividends, splits and earnings: anything still to come
    /// first, then the rest newest first by year, each with its disc as on
    /// the chart.
    fn calendar_symbol(&mut self, ui: &mut Ui, t: &Theme) {
        let none = tr("No dividends, splits or earnings");
        let Some(c) = &self.chart.corporate else {
            crate::widgets::empty_state(ui, t, ph::CALENDAR_BLANK, none);
            return;
        };
        // The events' dates are the exchange's days, kept as UTC midnight.
        let utc = jiff::tz::TimeZone::UTC;
        let today = jiff::Timestamp::now().to_zoned(utc.clone()).date();
        let cur = currency_prefix(&self.chart.symbol);
        // Yahoo lists Indian bonus issues as splits too.
        let split = if matches!(self.chart.symbol.exchange(), "NSE" | "BSE") {
            tr("Split or bonus")
        } else {
            tr("Split")
        };
        // (when, disc, what, value, value's colour, more on hover)
        let mut ev: Vec<(i64, char, &str, String, egui::Color32, String)> = Vec::new();
        for (ts, v) in &c.dividends {
            ev.push((
                *ts,
                'D',
                tr("Dividend"),
                format!("{cur}{}", amount(*v)),
                t.text,
                String::new(),
            ));
        }
        for (ts, ratio) in &c.splits {
            let value = if *ratio >= 1.0 {
                format!("{}:1", amount(*ratio))
            } else {
                format!("1:{}", amount(1.0 / ratio))
            };
            ev.push((*ts, 'S', split, value, t.text, String::new()));
        }
        for e in &c.earnings {
            let (kind, value, col) = match (e.eps, e.estimate) {
                (None, est) => ('e', est.map(|x| trf!("Est. {}", eps2(x))).unwrap_or_default(), t.text3),
                (Some(eps), Some(est)) if eps < est => ('m', trf!("EPS {}", eps2(eps)), t.down()),
                (Some(eps), Some(_)) => ('E', trf!("EPS {}", eps2(eps)), t.up()),
                (Some(eps), None) => ('E', trf!("EPS {}", eps2(eps)), t.text),
            };
            let when = e.when(&self.chart.symbol).map(crate::chart::ui::earnings_when);
            let estimate = e.estimate.map(|x| trf!("Estimate {}", eps2(x)));
            let lines: Vec<String> = when.map(String::from).into_iter().chain(estimate).collect();
            let mut tip = lines.join("\n");
            if let Some(sp) = e.surprise {
                tip.push_str(&trf!("\nSurprise {}{:.2}%", if sp >= 0.0 { "+" } else { "" }, sp));
            }
            ev.push((e.time, kind, tr("Earnings"), value, col, tip));
        }
        if ev.is_empty() {
            crate::widgets::empty_state(ui, t, ph::CALENDAR_BLANK, none);
            return;
        }
        let day = |ms: i64| {
            jiff::Timestamp::from_millisecond(ms)
                .map(|x| x.to_zoned(utc.clone()))
                .ok()
        };
        // Still to come, soonest first; then the past, newest first.
        let (mut ahead, mut past): (Vec<_>, Vec<_>) = ev
            .into_iter()
            .partition(|e| day(e.0).is_some_and(|z| z.date() >= today));
        ahead.sort_by_key(|e| e.0);
        past.sort_by_key(|e| std::cmp::Reverse(e.0));
        let heading = |ui: &mut Ui, text: String, color: egui::Color32, first: bool| {
            ui.add_space(if first { 0.0 } else { 8.0 });
            ui.label(egui::RichText::new(text).font(theme::medium(12.0)).color(color));
            ui.add_space(2.0);
        };
        if !ahead.is_empty() {
            heading(ui, tr("Upcoming").to_string(), t.accent, true);
            for (ms, kind, what, value, col, tip) in &ahead {
                if let Some(z) = day(*ms) {
                    corporate_row(ui, t, *kind, &day_month(&z), what, value, *col, true, tip);
                }
            }
        }
        let mut year = None;
        for (ms, kind, what, value, col, tip) in past.iter().take(40) {
            let Some(z) = day(*ms) else { continue };
            if year != Some(z.year()) {
                heading(ui, z.year().to_string(), t.text3, year.is_none() && ahead.is_empty());
                year = Some(z.year());
            }
            corporate_row(ui, t, *kind, &day_month(&z), what, value, *col, false, tip);
        }
    }
}

/// A section title with a quieter note on the right.
const FOLDED_KEY: &str = "calendar_folded";
const MARKETS_KEY: &str = "calendar_markets";

/// A market the Calendar can follow.
pub(crate) struct CalMarket {
    /// Saved as this.
    pub(crate) key: &'static str,
    pub(crate) market: opentern_core::calendar::Market,
    /// In the picker's label and under merged rows ("USA").
    pub(crate) short: &'static str,
    /// In the picker's menu and as a Holidays section ("USA").
    pub(crate) name: &'static str,
    /// Its exchanges, quieter beside the name.
    pub(crate) note: &'static str,
    /// Its flag (flag-icons' code).
    pub(crate) flag: &'static str,
    /// The menu's heading it falls under.
    region: &'static str,
}

/// The picker's headings, in order.
pub(crate) const REGIONS: [&str; 3] = ["Americas", "Europe", "Asia-Pacific"];

/// Every market the Calendar knows, as the picker lists them.
pub(crate) const CAL_MARKETS: &[CalMarket] = {
    use opentern_core::calendar::{Market as M, Venue as V};
    const fn m(
        key: &'static str,
        market: M,
        short: &'static str,
        name: &'static str,
        note: &'static str,
        flag: &'static str,
        region: &'static str,
    ) -> CalMarket {
        CalMarket {
            key,
            market,
            short,
            name,
            note,
            flag,
            region,
        }
    }
    const EU: &str = "Europe";
    const AP: &str = "Asia-Pacific";
    const AM: &str = "Americas";
    &[
        m("us", M::Us, "USA", "USA", "NYSE · NASDAQ", "us", AM),
        m("india", M::India, "India", "India", "NSE · BSE", "in", AP),
        m("london", M::Exchange(V::London), "London", "London", "LSE", "gb", EU),
        m(
            "frankfurt",
            M::Exchange(V::Frankfurt),
            "Frankfurt",
            "Frankfurt",
            "Xetra",
            "de",
            EU,
        ),
        m("paris", M::Exchange(V::Paris), "Paris", "Paris", "Euronext", "fr", EU),
        m("zurich", M::Exchange(V::Zurich), "Zurich", "Zurich", "SIX", "ch", EU),
        m("tokyo", M::Exchange(V::Tokyo), "Tokyo", "Tokyo", "JPX", "jp", AP),
        m(
            "hongkong",
            M::Exchange(V::HongKong),
            "Hong Kong",
            "Hong Kong",
            "HKEX",
            "hk",
            AP,
        ),
        m(
            "shanghai",
            M::Exchange(V::Shanghai),
            "Shanghai",
            "Shanghai",
            "SSE",
            "cn",
            AP,
        ),
        m("seoul", M::Exchange(V::Seoul), "Seoul", "Seoul", "KRX", "kr", AP),
        m("taipei", M::Exchange(V::Taipei), "Taipei", "Taipei", "TWSE", "tw", AP),
        m(
            "singapore",
            M::Exchange(V::Singapore),
            "Singapore",
            "Singapore",
            "SGX",
            "sg",
            AP,
        ),
        m("sydney", M::Exchange(V::Sydney), "Sydney", "Sydney", "ASX", "au", AP),
        m(
            "toronto",
            M::Exchange(V::Toronto),
            "Toronto",
            "Toronto",
            "TSX",
            "ca",
            AM,
        ),
        m(
            "saopaulo",
            M::Exchange(V::SaoPaulo),
            "São Paulo",
            "São Paulo",
            "B3",
            "br",
            AM,
        ),
    ]
};

/// One row of Upcoming.
struct CalRow {
    /// Its day here.
    day: jiff::civil::Date,
    /// Its order within the day: markets first, then by time.
    sort: i64,
    flags: Vec<&'static str>,
    title: String,
    sub: String,
    /// When (ms), for a timed release.
    at: Option<i64>,
    /// A release's 1–3; 0 for anything else.
    impact: u8,
    /// A market day's pill and its colour.
    pill: Option<(String, egui::Color32)>,
    /// The chart symbol's own event, drawn as on the chart: `D`, `S`, `e`.
    mark: Option<char>,
}

/// An economic release's name, translated.
fn release_name(n: &str) -> &str {
    match n {
        "Fed rate decision" => tr("Fed rate decision"),
        "CPI" => tr("CPI"),
        "Jobs report" => tr("Jobs report"),
        "GDP" => tr("GDP"),
        "PCE inflation" => tr("PCE inflation"),
        "RBI rate decision" => tr("RBI rate decision"),
        "ECB rate decision" => tr("ECB rate decision"),
        "BoE rate decision" => tr("BoE rate decision"),
        "BoJ rate decision" => tr("BoJ rate decision"),
        _ => n,
    }
}

/// How long until something, for a countdown ("in 2 h 14 min").
fn until(ms: i64) -> String {
    let m = (ms.max(0) + 59_999) / 60_000;
    match m {
        0..=1 => tr("in a minute").to_string(),
        2..=59 => trf!("in {m} min"),
        _ => trf!("in {} h {} min", m / 60, m % 60),
    }
}

/// An Upcoming row: when, flags, the name with a line under it, and the
/// release's impact dots or the market day's pill.
#[allow(clippy::too_many_arguments)]
fn cal_row(
    ui: &mut Ui,
    t: &Theme,
    logos: &crate::logos::Logos,
    r: &CalRow,
    when: &str,
    sub: &str,
    countdown: Option<&str>,
    past: bool,
) {
    let w = ui.available_width();
    let two = countdown.is_some() || !sub.is_empty();
    let h = if two { 40.0 } else { 30.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let p = ui.painter();
    let cy = rect.center().y;
    // The date lines up with the group's heading.
    p.text(
        pos2(rect.left(), cy),
        egui::Align2::LEFT_CENTER,
        when,
        theme::regular(12.0),
        t.text2,
    );
    // One flag slot, so every name starts in the same column: a second
    // market's flag tucks in behind the first, to its left.
    let fx = rect.left() + 72.0;
    for (k, f) in r.flags.iter().enumerate().rev() {
        let c = pos2(fx - k as f32 * 7.0, cy);
        if r.flags.len() > 1 {
            p.circle_filled(c, 8.0, t.bg);
        }
        logos.paint_flag(p, t, f, c, 7.0);
    }
    if let Some(kind) = r.mark {
        crate::chart::ui::corporate_mark(p, pos2(fx, cy), 7.0, kind);
    }
    let x = fx + 7.0 + 11.0;
    // Right side: dots or a pill.
    let mut right = rect.right() - 4.0;
    if r.impact > 0 {
        for k in (0..3).rev() {
            let on = k < r.impact;
            p.circle_filled(
                pos2(right - 2.5, cy),
                2.4,
                if on {
                    t.warn
                } else {
                    crate::motion::with_alpha(t.text3, 0.4)
                },
            );
            right -= 7.0;
        }
        right -= 6.0;
        ui.interact(
            egui::Rect::from_x_y_ranges(right..=rect.right(), rect.y_range()),
            ui.id().with(("impact", r.day, &r.title)),
            Sense::hover(),
        )
        .tip(match r.impact {
            3 => tr("Usually moves markets a lot"),
            2 => tr("Usually moves markets some"),
            _ => tr("Usually moves markets little"),
        });
    } else if let Some((pill, tone)) = &r.pill {
        let font = theme::medium(11.0);
        let pw = p.layout_no_wrap(pill.clone(), font.clone(), *tone).size().x + 14.0;
        let pr = egui::Rect::from_center_size(pos2(right - pw / 2.0, cy), vec2(pw, 20.0));
        p.rect_filled(pr, 10, crate::motion::with_alpha(*tone, 0.14));
        p.text(pr.center(), egui::Align2::CENTER_CENTER, pill, font, *tone);
        right = pr.left() - 8.0;
    }
    let max_w = (right - x).max(20.0);
    let title_font = theme::medium(13.0);
    let shown = crate::format::elide_to(p, &r.title, &title_font, max_w);
    let ty = if two { rect.top() + 4.0 } else { cy - 8.0 };
    p.text(
        pos2(x, ty),
        egui::Align2::LEFT_TOP,
        &shown,
        title_font,
        if past { t.text3 } else { t.text },
    );
    if let Some(c) = countdown {
        p.text(
            pos2(x, rect.bottom() - 5.0),
            egui::Align2::LEFT_BOTTOM,
            c,
            theme::semibold(11.5),
            t.accent,
        );
    } else if !sub.is_empty() {
        let f = theme::regular(11.5);
        p.text(
            pos2(x, rect.bottom() - 5.0),
            egui::Align2::LEFT_BOTTOM,
            crate::format::elide_to(p, sub, &f, max_w),
            f,
            t.text3,
        );
    }
    if shown != r.title {
        resp.tip(&r.title);
    }
}

/// Each followed market's holidays, early closes and special sessions
/// for the next four months, in a section that folds.
fn calendar_holidays(
    ui: &mut Ui,
    t: &Theme,
    picked: &[&'static CalMarket],
    today: jiff::civil::Date,
    folded: Option<&std::collections::HashSet<String>>,
    toggled: &mut Vec<String>,
) {
    use opentern_core::calendar::{Special, upcoming};
    if picked.is_empty() {
        crate::widgets::empty_state(ui, t, ph::CALENDAR_BLANK, tr("Pick the markets to follow"));
        return;
    }
    for m in picked {
        let name = tr(m.name);
        let shut = folded.is_some_and(|f| f.contains(name));
        let fold = egui::Id::new(("calendar-fold", name));
        if section_head(ui, t, name, m.note, Some((fold, !shut))) {
            toggled.push(name.to_string());
        }
        let Some(rows) = crate::widgets::drawer(ui, fold, !shut) else {
            ui.add_space(4.0);
            continue;
        };
        let list = upcoming(m.market, today, 120);
        if list.is_empty() {
            ui.label(egui::RichText::new(tr("No holidays in the next four months.")).color(t.text3));
        }
        for (d, what) in list.iter().take(8) {
            let (title, pill, tone) = match what {
                Special::Holiday(n) => (tr(n).to_string(), tr("Closed").to_string(), t.text2),
                Special::EarlyClose(at) => (
                    tr("Early close").to_string(),
                    trf!("Closes {}", at.strftime("%H:%M")),
                    t.warn,
                ),
                Special::Session(n, open, close) => (
                    tr(n).to_string(),
                    format!("{}–{}", open.strftime("%H:%M"), close.strftime("%H:%M")),
                    t.accent,
                ),
            };
            let sub = format!(
                "{} · {}",
                tr(&d.strftime("%A").to_string()),
                relative_days((*d - today).get_days())
            );
            holiday_row(ui, t, *d, *d == today, &title, &sub, &pill, tone);
        }
        ui.add_space(8.0);
        rows.end(ui);
        ui.add_space(4.0);
    }
}

/// A section's title row. With `folds` (its drawer, and whether it's open),
/// it's a toggle: a caret before the title, and a click (returned) folds or
/// opens it.
fn section_head(ui: &mut Ui, t: &Theme, title: &str, note: &str, folds: Option<(egui::Id, bool)>) -> bool {
    let w = ui.available_width();
    let sense = if folds.is_some() {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 24.0), sense);
    let p = ui.painter();
    let mut x = rect.left();
    if let Some((fold, open)) = folds {
        let hover = crate::motion::hover_if(&resp, ui.rect_contains_pointer(rect));
        let color = crate::motion::lerp_color(t.text3, t.text2, hover);
        let turn = crate::motion::glide(ui.ctx(), fold, open);
        crate::widgets::caret(p, pos2(x + 6.0, rect.center().y), turn, 11.0, color);
        x += 16.0;
    }
    p.text(
        pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        theme::semibold(13.0),
        t.text,
    );
    p.text(
        rect.right_center(),
        egui::Align2::RIGHT_CENTER,
        note,
        theme::regular(11.5),
        t.text3,
    );
    ui.add_space(4.0);
    folds.is_some() && resp.clicked()
}

/// "Today", "Tomorrow", "in 5 days", "in 3 weeks".
fn relative_days(n: i32) -> String {
    match n {
        ..=0 => tr("Today").into(),
        1 => tr("Tomorrow").into(),
        2..=13 => trf!("in {n} days"),
        _ => trf!("in {} weeks", (n + 3) / 7),
    }
}

/// A holiday or early close: a date tile, the name and when, and a pill.
#[allow(clippy::too_many_arguments)]
fn holiday_row(
    ui: &mut Ui,
    t: &Theme,
    d: jiff::civil::Date,
    today: bool,
    title: &str,
    sub: &str,
    pill: &str,
    tone: egui::Color32,
) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 46.0), Sense::hover());
    let p = ui.painter();
    // Date tile.
    let tile = egui::Rect::from_min_size(rect.left_top() + vec2(0.0, 5.0), vec2(36.0, 36.0));
    p.rect_filled(tile, 8, if today { t.accent_soft() } else { t.hover_wash() });
    p.text(
        tile.center_top() + vec2(0.0, 6.0),
        egui::Align2::CENTER_TOP,
        tr(&d.strftime("%b").to_string()).to_uppercase(),
        theme::semibold(8.5),
        if today { t.accent } else { t.text3 },
    );
    p.text(
        tile.center_bottom() - vec2(0.0, 5.0),
        egui::Align2::CENTER_BOTTOM,
        d.day().to_string(),
        theme::semibold(14.0),
        if today { t.accent } else { t.text },
    );
    // Pill on the right.
    let pill_font = theme::medium(11.0);
    let pw = p.layout_no_wrap(pill.to_string(), pill_font.clone(), tone).size().x + 14.0;
    let pill_rect = egui::Rect::from_center_size(egui::pos2(rect.right() - pw / 2.0, rect.center().y), vec2(pw, 20.0));
    p.rect_filled(pill_rect, 10, crate::motion::with_alpha(tone, 0.14));
    p.text(pill_rect.center(), egui::Align2::CENTER_CENTER, pill, pill_font, tone);
    // Name and when, cut to fit.
    let x = tile.right() + 10.0;
    let max_w = (pill_rect.left() - 8.0 - x).max(20.0);
    let title_font = theme::medium(13.0);
    let shown = crate::format::elide_to(p, title, &title_font, max_w);
    let cut = shown != title;
    p.text(
        egui::pos2(x, rect.top() + 6.0),
        egui::Align2::LEFT_TOP,
        shown,
        title_font,
        t.text,
    );
    let sub_font = theme::regular(11.5);
    p.text(
        egui::pos2(x, rect.bottom() - 7.0),
        egui::Align2::LEFT_BOTTOM,
        crate::format::elide_to(p, sub, &sub_font, max_w),
        sub_font,
        t.text3,
    );
    if cut {
        ui.interact(rect, ui.id().with(("holiday", d)), Sense::hover())
            .tip(title);
    }
}

/// One dividend, split or earnings report: its disc, date, kind and
/// value on a line.
#[allow(clippy::too_many_arguments)]
fn corporate_row(
    ui: &mut Ui,
    t: &Theme,
    kind: char,
    date: &str,
    what: &str,
    value: &str,
    value_color: egui::Color32,
    upcoming: bool,
    tip: &str,
) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 28.0), Sense::hover());
    if !tip.is_empty() {
        resp.tip(tip);
    }
    let p = ui.painter();
    let cy = rect.center().y;
    crate::chart::ui::corporate_mark(p, pos2(rect.left() + 7.0, cy), 7.0, kind);
    p.text(
        pos2(rect.left() + 24.0, cy),
        egui::Align2::LEFT_CENTER,
        date,
        theme::regular(12.5),
        if upcoming { t.accent } else { t.text2 },
    );
    p.text(
        pos2(rect.left() + 82.0, cy),
        egui::Align2::LEFT_CENTER,
        what,
        theme::regular(12.5),
        t.text,
    );
    p.text(
        pos2(rect.right() - 4.0, cy),
        egui::Align2::RIGHT_CENTER,
        value,
        theme::medium(12.5),
        value_color,
    );
}

/// What goes before a dividend amount.
fn currency_prefix(sym: &opentern_core::Symbol) -> &'static str {
    match (sym.currency.as_str(), sym.exchange()) {
        ("INR", _) | (_, "NSE" | "BSE") => "₹",
        ("BRL", _) | (_, opentern_core::b3::EXCHANGE) => "R$",
        ("USD", _) | (_, "NASDAQ" | "NYSE" | "AMEX" | "ARCA") => "$",
        ("EUR", _) => "€",
        ("GBP", _) => "£",
        _ => "",
    }
}

/// "2 Nov": the day without its leading zero, in the language's order.
fn day_month(z: &jiff::Zoned) -> String {
    date(z, "%d %b").trim_start_matches('0').to_string()
}

/// Earnings per share, to the cent: 2.9106 → "2.91".
fn eps2(v: f64) -> String {
    format!("{v:.2}")
}

/// 25 → "25.00", 0.2375 → "0.2375".
fn amount(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0');
    match s.split_once('.') {
        Some((_, f)) if f.len() >= 2 => s.to_string(),
        _ => format!("{v:.2}"),
    }
}

#[cfg(test)]
mod calendar_tests {
    use super::*;

    /// The picker's ticks are saved, and with none the Calendar asks for
    /// some instead of showing an empty list.
    #[test]
    fn calendar_markets_are_picked_and_kept() {
        let mut d = crate::drive::Driver::new("calendar-markets");
        d.app.layout.widget = Some(crate::shell::Widget::Calendar);
        // Sessions (the first view) still has the forex sessions.
        d.app.side.cal_tab = CalTab::Upcoming;
        d.frame(vec![]);
        let keys = |d: &crate::drive::Driver| {
            d.app
                .store
                .value(MARKETS_KEY)
                .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        };
        assert_eq!(d.app.cal_picked().len(), 2, "US and India to start");
        d.app.cal_toggle("london");
        assert_eq!(keys(&d), Some(vec!["us".into(), "india".into(), "london".into()]));
        for k in ["us", "india", "london"] {
            d.app.cal_toggle(k);
        }
        d.frame(vec![]);
        d.frame(vec![]);
        assert!(d.text_rect(tr("Pick the markets to follow")).is_some());
        assert!(
            d.all_texts().iter().any(|(t, _)| t.starts_with(tr("Markets"))),
            "the picker says what to do"
        );
    }

    /// A stock with earnings but no dividends or splits (ABNB) gets its own
    /// view, each event with its disc; a coin gets none.
    #[test]
    fn every_stock_gets_its_own_view() {
        let mut d = crate::drive::Driver::new("calendar-stock-view");
        d.app.layout.widget = Some(crate::shell::Widget::Calendar);
        d.app.chart.symbol = opentern_core::Symbol {
            kind: opentern_core::AssetKind::Stock,
            ..opentern_core::Symbol::bare("NASDAQ:ABNB")
        };
        let day = 86_400_000;
        let now = jiff::Timestamp::now().as_millisecond() / day * day;
        d.app.chart.corporate = Some(opentern_data::yahoo::Corporate {
            dividends: Vec::new(),
            splits: Vec::new(),
            earnings: vec![
                opentern_data::earnings::Earning {
                    at: None,
                    time: now - 90 * day,
                    eps: Some(0.26),
                    estimate: Some(0.30),
                    surprise: Some(-13.3),
                },
                opentern_data::earnings::Earning {
                    at: None,
                    time: now + 40 * day,
                    eps: None,
                    estimate: Some(0.8212),
                    surprise: None,
                },
            ],
        });
        d.app.side.cal_tab = CalTab::Symbol;
        d.frame(vec![]);
        d.frame(vec![]);
        let texts: Vec<String> = d.all_texts().into_iter().map(|t| t.0).collect();
        assert!(texts.iter().any(|t| t == "ABNB"), "its tab");
        assert!(texts.iter().any(|t| t == "EPS 0.26"), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Est. 0.82"), "to the cent");
        assert_eq!(d.app.side.cal_tab, CalTab::Symbol);
        // A coin: no such view, back to Upcoming.
        d.app.chart.symbol = opentern_core::Symbol {
            kind: opentern_core::AssetKind::Crypto,
            ..opentern_core::Symbol::bare("BINANCE:BTCUSDT")
        };
        d.app.chart.corporate = None;
        d.frame(vec![]);
        assert_eq!(d.app.side.cal_tab, CalTab::Upcoming);
    }

    #[test]
    fn countdowns_read_plainly() {
        assert_eq!(until(30_000), "in a minute");
        assert_eq!(until(14 * 60_000), "in 14 min");
        assert_eq!(until((2 * 60 + 14) * 60_000), "in 2 h 14 min");
    }
}
