//! Symbol search: type a ticker or a name; results come from the
//! exchanges' symbol lists and Yahoo's search, narrowed by kind, exchange
//! and (for coins) spot or perpetual, as TradingView's are. The filter is
//! kept between searches. Enter picks the highlighted one.

use super::{Done, frame};
use crate::app::App;
use crate::i18n::{nt, tr, trf};
use crate::motion;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use egui::{Align2, CornerRadius, Key, Sense, Ui, pos2, vec2};
use opentern_core::{AssetKind, SearchFilter, Symbol};

/// What picking a symbol does.
#[derive(Clone, Copy, PartialEq)]
pub enum Pick {
    Chart,
    Watchlist,
    /// Into a section of a list (its header's menu): the end of the
    /// section headed at `header` in list `list`.
    Section {
        list: i64,
        header: usize,
    },
    /// Compare on the active chart: same % scale, own scale or own pane.
    Compare {
        mode: crate::chart::CompareMode,
    },
    /// An indicator's symbol input: the pick goes to `picked`.
    Input,
}

pub struct SymbolSearch {
    pub purpose: Pick,
    /// What was picked, for `Pick::Input`.
    pub picked: Option<Symbol>,
    pub query: String,
    pub results: Vec<Symbol>,
    pub seq: u64,
    /// The query number `results` fully answer.
    pub got: u64,
    /// The query number `results` answer at least in part (the symbols
    /// already known, before the network's answer).
    pub quick: u64,
    sent: Option<String>,
    /// Enter was pressed before this query's results came back.
    enter_pending: bool,
    /// When (`ctx` time) that Enter was pressed.
    enter_at: f64,
    /// Move the text cursor here next frame (after a completion).
    cursor_to: Option<usize>,
    /// Where the text cursor is (a char index).
    cursor: usize,
    /// The arrow keys moved the highlight since the query changed.
    moved: bool,
    /// The watchlists' and recent symbols when the query last changed:
    /// they're lifted to the top, and starring or unstarring one mustn't
    /// move the rows (the highlight would land on another symbol).
    lift: Option<(String, std::collections::HashSet<String>)>,
    pub(crate) filter: SearchFilter,
    /// The filter as last kept by the app (None until read from it).
    kept: Option<SearchFilter>,
    selected: usize,
    focused: bool,
    /// Prices for rows the feed doesn't follow: id → (last, previous close).
    pub peek: std::collections::HashMap<String, (f64, f64)>,
    /// Rows whose prices were asked for.
    peeked: std::collections::HashSet<String>,
    /// When (`ctx` time) prices were last asked for.
    peek_at: f64,
}

/// Rows from the top whose prices are fetched.
const PEEK_ROWS: usize = 14;
/// The kind-and-exchange column's width, and the day change's.
const TAG_W: f32 = 140.0;
const CHANGE_W: f32 = 64.0;

/// How long Enter waits for the network's matches when nothing shown has
/// the ticker typed (seconds). The ticker typed opens at once.
const ENTER_WAIT: f64 = 3.0;

const FILTERS: [(&str, Option<AssetKind>); 8] = [
    (nt!("All"), None),
    (nt!("Crypto"), Some(AssetKind::Crypto)),
    (nt!("Stocks"), Some(AssetKind::Stock)),
    (nt!("Funds"), Some(AssetKind::Fund)),
    (nt!("Indices"), Some(AssetKind::Index)),
    (nt!("Forex"), Some(AssetKind::Forex)),
    (nt!("Futures"), Some(AssetKind::Futures)),
    (nt!("Commodities"), Some(AssetKind::Commodity)),
];

use AssetKind::{Commodity, Crypto, Forex, Fund, Stock};

/// The exchanges the filter offers: id prefix, name, and the kinds they
/// list. Indices and futures come from too many places to pick between.
const VENUES: [(&str, &str, &[AssetKind]); 20] = [
    ("BINANCE", "Binance", &[Crypto]),
    ("BYBIT", "Bybit", &[Crypto]),
    ("OKX", "OKX", &[Crypto]),
    ("COINBASE", "Coinbase", &[Crypto]),
    ("KRAKEN", "Kraken", &[Crypto]),
    ("BITFINEX", "Bitfinex", &[Crypto]),
    ("GEMINI", "Gemini", &[Crypto]),
    ("HYPERLIQUID", "Hyperliquid", &[Crypto]),
    ("NASDAQ", "NASDAQ", &[Stock, Fund]),
    ("NYSE", "NYSE", &[Stock, Fund]),
    ("AMEX", "AMEX", &[Stock, Fund]),
    ("NSE", "NSE", &[Stock, Fund]),
    ("BSE", "BSE", &[Stock, Fund]),
    (opentern_core::b3::EXCHANGE, "B3", &[Stock, Fund]),
    ("FX", "FX", &[Forex]),
    ("OANDA", "OANDA", &[Forex, Commodity]),
    ("COMEX", "COMEX", &[Commodity]),
    ("NYMEX", "NYMEX", &[Commodity]),
    ("CBOT", "CBOT", &[Commodity]),
    ("ICEUS", "ICE US", &[Commodity]),
];

/// The exchanges to pick from under `kind` (all of them for All).
fn venues(
    kind: Option<AssetKind>,
) -> impl Iterator<Item = &'static (&'static str, &'static str, &'static [AssetKind])> {
    VENUES.iter().filter(move |v| kind.is_none_or(|k| v.2.contains(&k)))
}

/// An exchange's name as people know it ("BINANCE" → "Binance"); its
/// prefix when it isn't one the filter offers.
pub(crate) fn venue_name(id: &str) -> &str {
    VENUES.iter().find(|v| v.0 == id).map_or(id, |v| v.1)
}

/// Spot or perpetual: a choice for coins only.
fn has_types(kind: Option<AssetKind>) -> bool {
    kind.is_none_or(|k| k == Crypto)
}

/// What's left of the filter once its kind is `kind`: an exchange or a
/// type that doesn't go with it is dropped.
fn fit(f: &mut SearchFilter) {
    let kind = f.kind;
    f.exchanges.retain(|e| venues(kind).any(|v| v.0 == e));
    if !has_types(f.kind) {
        f.perp = None;
    }
}

const TYPES: [(Option<bool>, &str); 3] = [
    (None, nt!("All types")),
    (Some(false), nt!("Spot")),
    (Some(true), nt!("Perpetual")),
];

/// A filter's dropdown: what it's set to and a caret. `width` keeps it
/// one size whatever it shows.
fn filter_chip(ui: &mut Ui, t: &Theme, label: &str, width: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
    let hover = motion::toggle(ui.ctx(), resp.id.with("h"), resp.hovered(), motion::MICRO);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect(
            rect,
            CornerRadius::same(8),
            motion::lerp_color(t.field(), t.hovered(t.field()), hover),
            egui::Stroke::new(1.0, t.edge()),
            egui::StrokeKind::Inside,
        );
        let fg = t.text2.lerp_to_gamma(t.text, hover * 0.5);
        let font = theme::medium(12.5);
        let text = crate::format::elide_to(p, label, &font, width - 40.0);
        p.text(
            pos2(rect.left() + 12.0, rect.center().y),
            Align2::LEFT_CENTER,
            text,
            font,
            fg,
        );
        p.text(
            pos2(rect.right() - 14.0, rect.center().y),
            Align2::CENTER_CENTER,
            crate::icons::ph::CARET_DOWN,
            theme::regular(12.0),
            fg,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The tags row's height, with the gap above it.
const TAGS_H: f32 = 32.0;

/// A picked filter as a tag: its name on the accent wash and a × that
/// takes it off. True when the × was clicked.
fn filter_tag(ui: &mut Ui, t: &Theme, label: &str) -> bool {
    let font = theme::medium(12.0);
    let g = ui.painter().layout_no_wrap(label.to_string(), font, t.accent_ink());
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 40.0, 26.0), Sense::hover());
    let x_rect = egui::Rect::from_center_size(pos2(rect.right() - 14.0, rect.center().y), vec2(20.0, 20.0));
    let x = ui
        .interact(x_rect, resp.id.with("x"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect(
            rect,
            CornerRadius::same(7),
            t.accent_soft(),
            egui::Stroke::new(1.0, t.accent_edge()),
            egui::StrokeKind::Inside,
        );
        p.galley(
            pos2(rect.left() + 10.0, rect.center().y - g.size().y / 2.0),
            g,
            t.accent_ink(),
        );
        let h = motion::hover(&x);
        p.circle_filled(x_rect.center(), 8.0, motion::with_alpha(t.accent_ink(), 0.15 * h));
        p.text(
            x_rect.center(),
            Align2::CENTER_CENTER,
            crate::icons::ph::X,
            theme::regular(11.0),
            t.accent_ink(),
        );
    }
    x.clicked()
}

/// In a formula, the term the cursor (a char index) is in, with what's
/// before and after it: "BTC|USDT/ETHUSDT" gives ("", "BTCUSDT", "/ETHUSDT").
/// None when the query isn't a formula (a plain search).
pub fn term_at(q: &str, cursor: usize) -> Option<(String, String, String)> {
    let sep = |c: char| matches!(c, '+' | '*' | '/' | '(' | ')' | ' ');
    let chars: Vec<char> = q.chars().collect();
    let cur = cursor.min(chars.len());
    let start = chars[..cur].iter().rposition(|c| sep(*c)).map(|i| i + 1).unwrap_or(0);
    let end = chars[cur..]
        .iter()
        .position(|c| sep(*c))
        .map(|i| cur + i)
        .unwrap_or(chars.len());
    let prefix: String = chars[..start].iter().collect();
    let term: String = chars[start..end].iter().collect();
    let suffix: String = chars[end..].iter().collect();
    // A formula: an operator or bracket outside this term ("A - B" too).
    let outside = format!("{prefix} {suffix}");
    let formula = outside.contains(['+', '*', '/', '(', ')']) || outside.contains(" - ");
    formula.then_some((prefix, term, suffix))
}

/// One row of results.
enum Row<'a> {
    /// The formula as typed, resolved: opens it.
    Formula(Symbol),
    /// A symbol; `complete` means picking it finishes the formula's last term.
    Sym(&'a Symbol, bool),
}

fn kind_name(s: &Symbol) -> &'static str {
    match s.kind {
        AssetKind::Crypto if s.ticker().ends_with(".P") => "perpetual",
        AssetKind::Crypto if opentern_core::oi_perp(&s.id).is_some() => "open interest",
        AssetKind::Crypto => "crypto",
        AssetKind::Stock => "stock",
        AssetKind::Fund => "fund",
        AssetKind::Index => "index",
        AssetKind::Forex => "forex",
        AssetKind::Futures => "futures",
        AssetKind::Commodity if s.exchange() == "OANDA" => "spot",
        AssetKind::Commodity => "futures",
    }
}

impl SymbolSearch {
    pub fn new(query: &str) -> SymbolSearch {
        SymbolSearch {
            purpose: Pick::Chart,
            picked: None,
            query: query.to_string(),
            results: opentern_core::starter_watchlist(),
            seq: 0,
            got: 0,
            quick: 0,
            sent: None,
            enter_pending: false,
            enter_at: 0.0,
            cursor_to: None,
            cursor: query.chars().count(),
            moved: false,
            lift: None,
            filter: SearchFilter::default(),
            kept: None,
            selected: 0,
            focused: false,
            peek: Default::default(),
            peeked: Default::default(),
            peek_at: f64::NEG_INFINITY,
        }
    }

    /// Symbol search that adds to the active watchlist.
    pub fn adding() -> SymbolSearch {
        SymbolSearch {
            purpose: Pick::Watchlist,
            ..SymbolSearch::new("")
        }
    }

    /// Symbol search that adds to a list's section, at its end.
    pub fn adding_to_section(list: i64, header: usize) -> SymbolSearch {
        SymbolSearch {
            purpose: Pick::Section { list, header },
            ..SymbolSearch::new("")
        }
    }

    /// Symbol search that compares a symbol on the active chart.
    pub fn for_compare() -> SymbolSearch {
        SymbolSearch {
            purpose: Pick::Compare {
                mode: crate::chart::CompareMode::Percent,
            },
            ..SymbolSearch::new("")
        }
    }

    /// Symbol search for an indicator's symbol input.
    pub fn for_input() -> SymbolSearch {
        SymbolSearch {
            purpose: Pick::Input,
            ..SymbolSearch::new("")
        }
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) -> Done {
        let mut done = Done::Keep;
        let mut pick: Option<Symbol> = None;
        let title = match self.purpose {
            Pick::Chart => tr("Symbol search"),
            Pick::Watchlist | Pick::Section { .. } => tr("Add to watchlist"),
            Pick::Compare { .. } => tr("Compare symbol"),
            Pick::Input => tr("Symbol search"),
        };
        if frame(ui, t, title, 700.0, |ui| {
            // Keys first, so the text field doesn't eat them.
            // Shifted keys first: a plain `consume_key` ignores Shift.
            let (star_key, back, tab, up, down, enter) = ui.input_mut(|i| {
                (
                    i.consume_key(egui::Modifiers::SHIFT, Key::Enter),
                    i.consume_key(egui::Modifiers::SHIFT, Key::Tab),
                    i.consume_key(egui::Modifiers::NONE, Key::Tab),
                    i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                    i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                    i.consume_key(egui::Modifiers::NONE, Key::Enter),
                )
            });
            // The filter last used, kept between searches and runs.
            if self.kept.is_none() {
                self.filter = app.search_filter();
                self.kept = Some(self.filter.clone());
            }
            // Tab and Shift+Tab step through the kinds.
            if tab || back {
                let at = FILTERS.iter().position(|(_, f)| *f == self.filter.kind).unwrap_or(0);
                let n = FILTERS.len();
                self.filter.kind = FILTERS[if tab { (at + 1) % n } else { (at + n - 1) % n }].1;
            }
            let r = ui.add(
                crate::widgets::field(&mut self.query)
                    .hint_text(tr("Symbol or formula, e.g. BTCUSDT, AAPL, BTCUSDT/ETHUSDT"))
                    .font(theme::regular(15.0))
                    .desired_width(f32::INFINITY)
                    .margin(vec2(10.0, 8.0)),
            );
            // Tickers read in capitals, as on TradingView.
            if r.changed() && self.query.is_ascii() {
                self.query.make_ascii_uppercase();
            }
            if let Some(at) = self.cursor_to.take()
                && let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), r.id)
            {
                let c = egui::text::CCursor::new(at);
                state.cursor.set_char_range(Some(egui::text::CCursorRange::one(c)));
                state.store(ui.ctx(), r.id);
                self.cursor = at;
            } else if let Some(c) = egui::TextEdit::load_state(ui.ctx(), r.id).and_then(|s| s.cursor.char_range()) {
                self.cursor = c.primary.index.0;
            }
            // Typing always goes to the search field.
            if !r.has_focus() {
                r.request_focus();
                if !self.focused {
                    // Put the cursor after what was typed to open the dialog.
                    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), r.id) {
                        let end = egui::text::CCursor::new(self.query.chars().count());
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                        state.store(ui.ctx(), r.id);
                    }
                    self.focused = true;
                }
            }
            let completing = term_at(&self.query, self.cursor);
            // A new search when the text changes, or the cursor moves to
            // another term of a formula.
            let ask = format!(
                "{}\u{0}{}\u{0}{:?}",
                self.query,
                completing.as_ref().map(|c| c.1.as_str()).unwrap_or(""),
                self.filter
            );
            if self.sent.as_deref() != Some(ask.as_str()) {
                self.seq += 1;
                self.sent = Some(ask);
                // Typing again cancels an Enter still waiting.
                self.enter_pending = false;
                // Mid-formula, search for the term being typed.
                let what = completing.as_ref().map(|c| c.1.as_str()).unwrap_or(&self.query);
                app.search(self.seq, what, &self.filter);
                // Mid-formula with a term started, Enter takes the first match;
                // otherwise the formula itself.
                self.selected = usize::from(
                    completing
                        .as_ref()
                        .is_some_and(|c| !c.1.is_empty() && !c.1.contains(':')),
                );
                self.moved = false;
                if completing.is_none()
                    && opentern_data::expr::is_expr(&self.query)
                    && let Some(f) = opentern_data::expr::symbol(&self.query, &opentern_core::starter_watchlist())
                {
                    self.results = vec![f];
                    self.got = self.seq;
                }
            }
            ui.add_space(6.0);
            if let Pick::Compare { mode } = &mut self.purpose {
                use crate::chart::CompareMode as M;
                ui.horizontal(|ui| {
                    crate::widgets::segmented(
                        ui,
                        t,
                        mode,
                        &[
                            (M::Percent, tr(M::Percent.label())),
                            (M::Scale, tr(M::Scale.label())),
                            (M::Pane, tr(M::Pane.label())),
                        ],
                    );
                    let tip = match mode {
                        M::Percent => tr("Percent change, on the chart's scale"),
                        M::Scale => tr("Over the chart, with its own scale"),
                        M::Pane => tr("In a pane of its own, below"),
                    };
                    ui.label(egui::RichText::new(tip).font(theme::regular(12.0)).color(t.text3));
                });
                ui.add_space(4.0);
            }
            let tags_h = self.filters_row(ui, t, app);
            fit(&mut self.filter);
            if self.kept.as_ref() != Some(&self.filter) {
                self.selected = 0;
                app.set_search_filter(&self.filter);
                self.kept = Some(self.filter.clone());
            }
            ui.add_space(6.0);
            // Mid-formula: the formula so far (if it reads), then symbols to
            // finish its last term with.
            let formula = completing
                .as_ref()
                .and_then(|_| opentern_data::expr::symbol(&self.query, &opentern_core::starter_watchlist()));
            let mut shown: Vec<Row> = Vec::new();
            if let Some(f) = formula {
                shown.push(Row::Formula(f));
            }
            // Nothing typed: each tab shows its recent picks (the starter
            // list until there are some).
            // With an exchange picked, its own list instead.
            let recents: Vec<Symbol> = if self.query.trim().is_empty() && self.filter.exchanges.is_empty() {
                app.recent_symbols()
                    .iter()
                    .filter(|s| self.filter.admits(s))
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
            // Symbols already in a watchlist or picked lately come first
            // among those that match from the start (an exact ticker still
            // leads).
            let lifted: Vec<Symbol>;
            let source = if recents.is_empty() {
                let what = completing
                    .as_ref()
                    .map(|c| c.1.as_str())
                    .unwrap_or(&self.query)
                    .trim()
                    .to_uppercase();
                if self.lift.as_ref().is_none_or(|(q, _)| *q != what) {
                    let mut mine: std::collections::HashSet<String> =
                        app.recent_symbols().iter().map(|s| s.id.clone()).collect();
                    mine.extend(
                        app.watchlists
                            .iter()
                            .flat_map(|w| w.items.iter())
                            .filter_map(|i| match i {
                                crate::watchlists::Item::Symbol(s) => Some(s.id.clone()),
                                _ => None,
                            }),
                    );
                    self.lift = Some((what.clone(), mine));
                }
                let mine = &self.lift.as_ref().expect("set above").1;
                let mut l = self.results.clone();
                if !what.is_empty() {
                    l.sort_by_key(|s| {
                        let tk = s.ticker().to_uppercase();
                        if tk == what {
                            0
                        } else if mine.contains(&s.id)
                            && (tk.starts_with(&what) || s.description.to_uppercase().starts_with(&what))
                        {
                            1
                        } else {
                            2
                        }
                    });
                }
                lifted = l;
                &lifted
            } else {
                &recents
            };
            for s in source.iter().filter(|s| self.filter.admits(s)) {
                if completing.is_some() && opentern_data::expr::is_expr(&s.id) {
                    continue;
                }
                shown.push(Row::Sym(s, completing.is_some()));
            }
            // The last term already names a symbol: Enter opens the formula.
            if let Some((_, term, _)) = &completing
                && !self.moved
                && self.got == self.seq
                && matches!(shown.first(), Some(Row::Formula(_)))
                && self.results.iter().any(|s| s.ticker() == term.as_str())
            {
                self.selected = 0;
            }
            // Mid-formula with a term typed and its matches not back yet:
            // Enter waits for the first match rather than taking the formula
            // row, which is all there is to show until then.
            let awaiting_match = self.got != self.seq
                && !self.moved
                && completing
                    .as_ref()
                    .is_some_and(|c| !c.1.is_empty() && !c.1.contains(':'));
            if !awaiting_match && self.selected >= shown.len() {
                self.selected = shown.len().saturating_sub(1);
            }
            if up {
                self.selected = self.selected.saturating_sub(1);
                self.moved = true;
            }
            if down && self.selected + 1 < shown.len() {
                self.selected += 1;
                self.moved = true;
            }
            let mut chosen: Option<usize> = None;
            // Enter picks from this query's results, so a quick Enter
            // never opens a symbol left over from the last query (the
            // formula row is worked out here, so it never waits).
            let local = !awaiting_match && matches!(shown.get(self.selected), Some(Row::Formula(_)));
            // A held Enter fires only once this query's results are in, never
            // on the next frame's leftovers from an older query.
            // The network gets `ENTER_WAIT` to add its matches; after that
            // Enter takes the highlighted one of what's shown (a slow or
            // blocked service never holds it up).
            let now = ui.input(|i| i.time);
            let waited = self.enter_pending && self.quick == self.seq && now - self.enter_at >= ENTER_WAIT;
            // The very ticker typed ("ANT", "NSE:ANT") opens at once, never
            // a near one the network suggests instead.
            let typed = self.query.trim().to_uppercase();
            let exact = (completing.is_none() && !self.moved && self.quick == self.seq && !typed.is_empty())
                .then(|| {
                    shown.iter().position(|r| {
                        matches!(r, Row::Sym(s, _) if s.ticker().to_uppercase() == typed || s.id.to_uppercase() == typed)
                    })
                })
                .flatten();
            if let Some(k) = exact
                && (enter || self.enter_pending)
            {
                self.selected = k;
            }
            let ready =
                self.got == self.seq || local || waited || exact.is_some() || (self.moved && self.quick == self.seq);
            if enter && !self.query.trim().is_empty() && !ready {
                if !self.enter_pending {
                    self.enter_at = now;
                }
                self.enter_pending = true;
            } else if (enter || (self.enter_pending && ready)) && self.selected < shown.len() {
                chosen = Some(self.selected);
            }
            if self.enter_pending && !ready {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
            if self.got == self.seq {
                self.enter_pending = false;
            }
            // Prices for the top rows the feed doesn't already follow, asked
            // once this query's results show (at most every quarter second).
            let now = ui.input(|i| i.time);
            if self.quick == self.seq && now - self.peek_at > 0.25 {
                let want: Vec<Symbol> = shown
                    .iter()
                    .filter_map(|r| match r {
                        Row::Sym(s, _) => Some(*s),
                        Row::Formula(_) => None,
                    })
                    .take(PEEK_ROWS)
                    .filter(|s| !self.peeked.contains(&s.id) && app.quote(&s.id).is_none())
                    .cloned()
                    .collect();
                if !want.is_empty() {
                    self.peek_at = now;
                    self.peeked.extend(want.iter().map(|s| s.id.clone()));
                    app.hub.send(opentern_data::hub::Request::Peek {
                        seq: self.seq,
                        symbols: want,
                    });
                }
            }
            let words = completing
                .as_ref()
                .map(|c| c.1.clone())
                .unwrap_or_else(|| self.query.clone());
            let starring = !matches!(self.purpose, Pick::Watchlist | Pick::Section { .. });
            let mut star_row: Option<usize> = star_key.then_some(self.selected);
            // A fixed height: the dialog doesn't jump as results come and go, and
            // a short list is never clipped by last frame's size. Tags take
            // their room from the list, so the dialog keeps its size.
            let list_h = (380.0 - tags_h).max(200.0);
            egui::ScrollArea::vertical()
                .auto_shrink([false; 2])
                .min_scrolled_height(list_h)
                .max_height(list_h)
                .show(ui, |ui| {
                    if shown.is_empty() {
                        ui.add_space(12.0);
                        ui.label(egui::RichText::new(tr("No symbols match.")).color(t.text3));
                        // A kept filter can hide what's typed.
                        if !self.filter.is_empty() {
                            ui.add_space(6.0);
                            if crate::widgets::text_link(ui, t, tr("Clear filters")).clicked() {
                                self.filter = SearchFilter::default();
                            }
                        }
                    }
                    for (i, row) in shown.iter().enumerate() {
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
                        // By the pointer, not `hovered()`: the star takes the hover over its part.
                        let hov = motion::toggle(ui.ctx(), resp.id, ui.rect_contains_pointer(rect), motion::MICRO);
                        let lit = if i == self.selected { 1.0 } else { hov };
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(8), motion::with_alpha(t.hover_wash(), lit));
                        let p = ui.painter().clone();
                        let y = rect.center().y;
                        let (sym, ticker, desc, right) = match row {
                            Row::Formula(f) => (
                                f,
                                f.description.clone(),
                                tr("Open this formula").to_string(),
                                "formula".to_string(),
                            ),
                            Row::Sym(s, complete) => (
                                *s,
                                s.ticker().to_string(),
                                s.description.clone(),
                                if *complete && i == self.selected {
                                    trf!("{}  insert", crate::icons::ph::ARROW_ELBOW_DOWN_LEFT)
                                } else {
                                    format!("{}  ·  {}", tr(kind_name(s)), s.exchange())
                                },
                            ),
                        };
                        app.logos.paint(&p, t, sym, pos2(rect.left() + 21.0, y), 10.0);
                        // The star (add to or take out of the open watchlist)
                        // shows on the hovered and highlighted rows, and on
                        // symbols already in the list.
                        let mut edge = rect.right() - 10.0;
                        if let Row::Sym(s, false) = row
                            && starring
                        {
                            let r = egui::Rect::from_center_size(pos2(rect.right() - 20.0, y), vec2(26.0, 26.0));
                            let star = ui.interact(r, resp.id.with("star"), Sense::click());
                            let on = app.watching(&s.id);
                            let near = i == self.selected || ui.rect_contains_pointer(rect);
                            if on {
                                crate::widgets::filled_star(&p, r.center(), 6.5, t.warn);
                            } else if near {
                                let c = crate::motion::lerp_color(t.text3, t.text, crate::motion::hover(&star));
                                p.text(
                                    r.center(),
                                    Align2::CENTER_CENTER,
                                    crate::icons::ph::STAR,
                                    theme::regular(14.0),
                                    c,
                                );
                            }
                            star.clone().tip(if on {
                                tr("Remove from watchlist (Shift+Enter)")
                            } else {
                                tr("Add to watchlist (Shift+Enter)")
                            });
                            if star.clicked() {
                                star_row = Some(i);
                            }
                            edge = r.left() - 2.0;
                        }
                        // Fixed columns, so prices and changes line up down the list.
                        let tag_font = theme::regular(12.0);
                        let right = crate::format::elide_to(&p, &right, &tag_font, TAG_W);
                        let right = p.text(pos2(edge, y), Align2::RIGHT_CENTER, right, tag_font, t.text3);
                        // Price and day change: the feed's when it follows the
                        // symbol, else fetched for the search.
                        let change_x = edge - TAG_W - 14.0;
                        let mut room = right.left() - 14.0;
                        // A pair its exchange stopped trading: tagged where
                        // its price would be (it has none).
                        let delisted = matches!(row, Row::Sym(s, _) if opentern_data::hub::is_delisted(&s.id));
                        if delisted {
                            let g = p.layout_no_wrap(tr("Delisted").to_string(), theme::regular(11.0), t.warn);
                            let r = egui::Rect::from_min_size(
                                pos2(change_x - g.size().x - 10.0, y - g.size().y / 2.0 - 1.0),
                                g.size() + vec2(10.0, 2.0),
                            );
                            p.rect_filled(r, CornerRadius::same(4), t.warn.gamma_multiply(0.14));
                            p.galley(r.min + vec2(5.0, 1.0), g, t.warn);
                            room = r.left() - 16.0;
                        }
                        if let Row::Sym(s, _) = row
                            && !delisted
                            && let Some((last, prev)) = app.quote(&s.id).or_else(|| self.peek.get(&s.id).copied())
                            && last.is_finite()
                            && last > 0.0
                        {
                            let nf = theme::regular(12.5);
                            if prev > 0.0 {
                                let pct = (last / prev - 1.0) * 100.0;
                                let c = if pct > 0.0 {
                                    t.up()
                                } else if pct < 0.0 {
                                    t.down()
                                } else {
                                    t.text3
                                };
                                p.text(
                                    pos2(change_x, y),
                                    Align2::RIGHT_CENTER,
                                    crate::format::signed_pct(pct),
                                    nf.clone(),
                                    c,
                                );
                            }
                            let d = s.precision_at(last).max(if last < 1.0 { 4 } else { 2 });
                            let pr = p.text(
                                pos2(change_x - CHANGE_W, y),
                                Align2::RIGHT_CENTER,
                                crate::format::grouped(last, d),
                                nf,
                                t.text,
                            );
                            room = pr.left() - 16.0;
                        }
                        // Each column elided to its own room, so nothing overlaps.
                        let (tf, df) = (theme::semibold(13.5), theme::regular(13.0));
                        let formula_row = matches!(row, Row::Formula(_));
                        let desc_x = if formula_row {
                            let w = p.layout_no_wrap(ticker.clone(), tf.clone(), t.text).size().x;
                            (rect.left() + 40.0 + w + 16.0).min(room - 60.0)
                        } else {
                            rect.left() + 170.0
                        };
                        let tick = crate::format::elide_to(&p, &ticker, &tf, desc_x - rect.left() - 48.0);
                        let hl = if formula_row { "" } else { words.as_str() };
                        let g = ui.fonts_mut(|f| f.layout_job(marked(&tick, hl, tf.clone(), t.text, t.accent)));
                        p.galley(pos2(rect.left() + 40.0, y - g.size().y / 2.0), g, t.text);
                        let desc = crate::format::elide_to(&p, &desc, &df, room - desc_x);
                        let g = ui.fonts_mut(|f| f.layout_job(marked(&desc, hl, df.clone(), t.text2, t.accent)));
                        p.galley(pos2(desc_x, y - g.size().y / 2.0), g, t.text2);
                        // Only arrow keys bring the selection into view, so
                        // the wheel and the scrollbar scroll freely.
                        if i == self.selected && (up || down) {
                            resp.scroll_to_me(None);
                        }
                        if resp.clicked() {
                            chosen = Some(i);
                        }
                    }
                });
            match chosen.and_then(|i| shown.get(i)) {
                Some(Row::Formula(f)) => pick = Some(f.clone()),
                Some(Row::Sym(s, true)) => {
                    // Finish the formula's last term with this symbol.
                    if let Some((prefix, _, suffix)) = &completing {
                        self.query = format!("{prefix}{}{suffix}", s.id);
                        self.cursor_to = Some(prefix.chars().count() + s.id.chars().count());
                    }
                }
                Some(Row::Sym(s, false)) => pick = Some((*s).clone()),
                None => {}
            }
            if let Some(Row::Sym(s, false)) = star_row.and_then(|i| shown.get(i))
                && starring
            {
                app.toggle_watch(s);
            }
        }) {
            done = Done::Close;
        }
        if let Some(s) = pick {
            // Picked knowing it's delisted: open it, not the same coin elsewhere.
            if opentern_data::hub::is_delisted(&s.id) {
                opentern_data::hub::keep(&s.id);
            }
            app.remember_symbol(&s);
            match self.purpose {
                Pick::Chart => {
                    app.open_symbol_by_hand(s);
                    app.show_picked();
                }
                Pick::Watchlist => app.add_to_watchlist(s),
                Pick::Section { list, header } => app.add_to_section(list, header, s),
                Pick::Compare { mode } => app.add_compare(s, mode),
                Pick::Input => self.picked = Some(s),
            }
            done = Done::Close;
        }
        done
    }
}

impl SymbolSearch {
    /// The kinds as tabs, then the exchanges and (for coins) the type as
    /// dropdowns: on the same row when they fit, else under it. What's
    /// picked shows below as tags, each with a × to take it off. Returns
    /// the height the tags took.
    fn filters_row(&mut self, ui: &mut Ui, t: &Theme, app: &mut App) -> f32 {
        let opts: Vec<(Option<AssetKind>, &str)> = FILTERS.iter().map(|(l, f)| (*f, tr(l))).collect();
        let all_ex = tr("All exchanges");
        let chip_font = theme::medium(12.5);
        // Each dropdown as wide as its longest label, so nothing shifts.
        let n = VENUES.len();
        let many = trf!("{n} exchanges");
        let ex_w = crate::widgets::widest(
            ui,
            chip_font.clone(),
            VENUES.iter().map(|v| v.1).chain([all_ex, many.as_str()]),
        ) + 40.0;
        let ty_w = crate::widgets::widest(ui, chip_font.clone(), TYPES.iter().map(|(_, l)| tr(l))) + 40.0;
        let chips_w = ex_w + ty_w + 8.0;
        // The tabs at their tightest (`segmented_within`'s least padding).
        let tabs_w = opts
            .iter()
            .map(|o| crate::widgets::widest(ui, chip_font.clone(), [o.1]) + 12.0)
            .sum::<f32>()
            + 6.0;
        let avail = ui.available_width();
        let one_row = tabs_w + 16.0 + chips_w <= avail;
        let mut kind = self.filter.kind;
        let mut chips = |ui: &mut Ui, this: &mut Self| {
            let kind = this.filter.kind;
            if venues(kind).count() > 1 {
                let picked = &this.filter.exchanges;
                let label = match picked.len() {
                    0 => all_ex.to_string(),
                    1 => venue_name(&picked[0]).to_string(),
                    n => trf!("{n} exchanges"),
                };
                let resp = filter_chip(ui, t, &label, ex_w);
                app.still_open(ui, &resp, "search-exchange");
                // Several can be picked: it stays open until clicked away.
                egui::Popup::menu(&resp)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        // A fixed width: menu rows take all that's offered.
                        let w = ex_w.max(190.0);
                        ui.set_width(w);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        // A box's edge shows on the menu's surface.
                        ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, t.text3);
                        egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                            let none = this.filter.exchanges.is_empty();
                            if crate::widgets::menu_item(ui, t, None, all_ex, "", none).clicked() {
                                this.filter.exchanges.clear();
                            }
                            let mut group: Option<AssetKind> = None;
                            for v in venues(kind) {
                                // Under All, each kind's exchanges under its name.
                                let first = v.2[0];
                                if kind.is_none() && group != Some(first) && !v.2.iter().any(|k| Some(*k) == group) {
                                    group = Some(first);
                                    crate::widgets::menu_rule(ui, t);
                                    let name = FILTERS.iter().find(|f| f.1 == Some(first)).map_or("", |f| f.0);
                                    crate::widgets::menu_heading(ui, t, tr(name));
                                }
                                let mut on = this.filter.exchanges.iter().any(|e| e == v.0);
                                ui.horizontal(|ui| {
                                    ui.set_min_height(30.0);
                                    ui.add_space(8.0);
                                    if crate::widgets::checkbox(ui, &mut on, v.1).changed() {
                                        if on {
                                            this.filter.exchanges.push(v.0.to_string());
                                        } else {
                                            this.filter.exchanges.retain(|e| e != v.0);
                                        }
                                    }
                                });
                            }
                        });
                    });
            }
            if has_types(kind) {
                let label = TYPES.iter().find(|x| x.0 == this.filter.perp).map_or("", |x| tr(x.1));
                let resp = filter_chip(ui, t, label, ty_w);
                app.still_open(ui, &resp, "search-type");
                // Under the dropdown's right edge: the dialog's last control.
                egui::Popup::menu(&resp).align(egui::RectAlign::BOTTOM_END).show(|ui| {
                    ui.set_width(ty_w.max(150.0));
                    for (v, l) in TYPES {
                        if crate::widgets::menu_item(ui, t, None, tr(l), "", this.filter.perp == v).clicked() {
                            this.filter.perp = v;
                        }
                    }
                });
            }
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let max = if one_row { avail - chips_w - 16.0 } else { avail };
            crate::widgets::segmented_within(ui, t, &mut kind, &opts, max);
            if one_row {
                // The dropdowns at the row's end, the type always last.
                let used = ui.min_rect().width();
                let shown =
                    if venues(kind).count() > 1 { ex_w } else { 0.0 } + if has_types(kind) { ty_w + 8.0 } else { 0.0 };
                ui.add_space((avail - used - shown - 8.0).max(0.0));
                self.filter.kind = kind;
                fit(&mut self.filter);
                chips(ui, self);
            }
        });
        if !one_row {
            self.filter.kind = kind;
            fit(&mut self.filter);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                chips(ui, self);
            });
        }
        self.tags(ui, t)
    }

    /// What's picked, as tags under the tabs (exchanges in the order
    /// picked, then the type), and "Clear all" for two or more. Returns
    /// the height they took (they wrap onto more rows when many).
    fn tags(&mut self, ui: &mut Ui, t: &Theme) -> f32 {
        if !self.has_tags() {
            return 0.0;
        }
        ui.add_space(TAGS_H - 26.0);
        let r = ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            let mut off: Option<String> = None;
            let mut perp_off = false;
            let n = self.filter.exchanges.len() + usize::from(self.filter.perp.is_some());
            for e in &self.filter.exchanges {
                if filter_tag(ui, t, venue_name(e)) {
                    off = Some(e.clone());
                }
            }
            if let Some(p) = self.filter.perp
                && filter_tag(ui, t, tr(if p { "Perpetual" } else { "Spot" }))
            {
                perp_off = true;
            }
            if n >= 2 {
                ui.add_space(4.0);
                if crate::widgets::text_link(ui, t, tr("Clear all")).clicked() {
                    self.filter.exchanges.clear();
                    self.filter.perp = None;
                }
            }
            if let Some(e) = off {
                self.filter.exchanges.retain(|x| *x != e);
            }
            if perp_off {
                self.filter.perp = None;
            }
        });
        TAGS_H - 26.0 + r.response.rect.height()
    }

    fn has_tags(&self) -> bool {
        !self.filter.exchanges.is_empty() || self.filter.perp.is_some()
    }
}

/// `text` with the first place `query` matches it (a word's start if
/// there is one, ignoring case; each word of a several-word query) drawn
/// in `hi`.
fn marked(
    text: &str,
    query: &str,
    font: egui::FontId,
    color: egui::Color32,
    hi: egui::Color32,
) -> egui::text::LayoutJob {
    let upper = text.to_uppercase();
    // Byte ranges to mark; only when upper-casing kept the byte offsets.
    let mut marks: Vec<(usize, usize)> = Vec::new();
    if upper.len() == text.len() {
        for w in query.split_whitespace() {
            let w = w.to_uppercase();
            if w.is_empty() {
                continue;
            }
            let found: Vec<usize> = upper.match_indices(w.as_str()).map(|(i, _)| i).collect();
            let at = found
                .iter()
                .find(|&&i| i == 0 || upper[..i].ends_with(|c: char| !c.is_alphanumeric()))
                .or(found.first());
            if let Some(&i) = at
                && !marks.iter().any(|&(a, b)| i < b && a < i + w.len())
            {
                marks.push((i, i + w.len()));
            }
        }
    }
    marks.sort();
    let mut job = egui::text::LayoutJob::default();
    let fmt = |c| egui::TextFormat::simple(font.clone(), c);
    let mut at = 0;
    for (a, b) in marks {
        job.append(&text[at..a], 0.0, fmt(color));
        job.append(&text[a..b], 0.0, fmt(hi));
        at = b;
    }
    job.append(&text[at..], 0.0, fmt(color));
    job
}

#[cfg(test)]
mod tests {
    use super::term_at;

    fn t(q: &str, at: usize) -> Option<(String, String, String)> {
        term_at(q, at)
    }

    #[test]
    fn formula_terms() {
        let s = |a: &str, b: &str, c: &str| Some((a.to_string(), b.to_string(), c.to_string()));
        assert_eq!(t("BTCUSDT/ETH", 11), s("BTCUSDT/", "ETH", ""));
        assert_eq!(t("BTCUSDT/", 8), s("BTCUSDT/", "", ""));
        assert_eq!(t("BTCUSDT/BINANCE:ETHUSDT", 3), s("", "BTCUSDT", "/BINANCE:ETHUSDT"));
        assert_eq!(t("(AAPL + MS", 10), s("(AAPL + ", "MS", ""));
        assert_eq!(t("AAPL - MS", 9), s("AAPL - ", "MS", ""));
        assert_eq!(t("BRK-B", 5), None);
        assert_eq!(t("BTCUSDT", 7), None);
        assert_eq!(t("(A + B)", 7), s("(A + B)", "", ""));
    }
}
