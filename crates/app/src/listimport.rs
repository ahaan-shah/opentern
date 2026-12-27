//! Importing a watchlist from a file (Discussions #125): TradingView's
//! exported lists (`###Section,NASDAQ:AAPL,NYSE:IBM`), a plain list of
//! tickers (one a line, or separated by commas, spaces or semicolons), or
//! a CSV/TSV table (the column headed Symbol, Ticker, Instrument and the
//! like). Yahoo's spellings (`RELIANCE.NS`, `EURUSD=X`) are read as ours,
//! pairs written with a separator (`ETH/BTC`, `SUI-USDC`) are joined with
//! their quote kept, and an exchange or ending we don't know
//! (`VAYUVIW:AAPL`, `AAPL.EFEIF`) falls back to the bare ticker
//! (`candidates`), as the maintainer asked.
//!
//! Each ticker is looked up with symbol search, one at a time (Yahoo
//! blocks bursts), and added to the list in the file's order as it's
//! found, so the rows come in as it goes. A file is untrusted input: it's
//! capped in size and in symbols, and only tokens that look like tickers
//! are asked about. Copied text (Import → Paste) can be anything, a message
//! or a password too, so `parse_copied` is stricter. Ctrl+Z in the list
//! takes an import out again, or stops it while it runs.

use crate::app::App;
use crate::i18n::{nt, tr, trf};
use crate::icons::ph;
use crate::theme::Theme;
use crate::tip::Tip;
use crate::watchlists::Item;
use egui::{Sense, Ui, vec2};
use std::path::Path;

/// Lookups for an import are numbered from here (above the agent's,
/// `claude::tools::SEARCH_BASE`; at or above the hub's `SEARCH_ALL`, so
/// every one is answered).
pub const IMPORT_BASE: u64 = 1 << 44;
const _: () = assert!(IMPORT_BASE > crate::claude::tools::SEARCH_BASE);

/// A file bigger than this isn't a watchlist.
const MAX_BYTES: u64 = 2 << 20;
/// The most symbols one file adds.
pub const MAX_SYMBOLS: usize = 1000;

/// One thing a file asks for, in its order.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Section(String),
    Symbol(String),
}

/// An import under way: the file's entries are placed in order; the one
/// at `next` is being looked up (`seq`).
pub struct ListImport {
    /// The list they go into.
    list: i64,
    entries: Vec<Entry>,
    next: usize,
    seq: u64,
    /// The spellings of the symbol at `next` still to try (`candidates`).
    tries: Vec<String>,
    /// The one being searched for now.
    trying: String,
    added: usize,
    /// What it put in the list, for Ctrl+Z.
    placed: Vec<Item>,
    missed: Vec<String>,
}

impl ListImport {
    /// The list it fills.
    pub fn list(&self) -> i64 {
        self.list
    }

    /// How far it's got: (looked up, symbols in the file).
    pub fn progress(&self) -> (usize, usize) {
        let done = self.entries[..self.next.min(self.entries.len())]
            .iter()
            .filter(|e| matches!(e, Entry::Symbol(_)))
            .count();
        let all = self.entries.iter().filter(|e| matches!(e, Entry::Symbol(_))).count();
        (done, all)
    }
}

/// Headers a symbol column goes by in brokers' and sites' exports.
const SYMBOL_HEADERS: [&str; 10] = [
    "symbol",
    "code",
    "symbols",
    "ticker",
    "tickers",
    "ticker symbol",
    "instrument",
    "tradingsymbol",
    "trading symbol",
    "scrip",
];

/// What a file asks for, in order, without repeats.
pub fn parse(text: &str) -> Vec<Entry> {
    read(text, |part| part.split_whitespace().map(str::to_string).collect())
}

/// The same for copied text. A sentence is not a list: from words with
/// small letters among them, only those written as tickers count. Whatever
/// is taken for a ticker is searched for online, so what looks like a
/// password isn't.
pub fn parse_copied(text: &str) -> Vec<Entry> {
    read(text, |part| {
        let words: Vec<&str> = part.split_whitespace().map(bare_word).collect();
        let sentence = words.len() > 1 && part.chars().any(char::is_lowercase);
        let takes = |w: &&str| if sentence { written_as_ticker(w) } else { plain_case(w) };
        words.into_iter().filter(takes).map(str::to_string).collect()
    })
}

/// A word without the brackets, quotes and full stop a sentence puts round
/// it: `(AAPL)`, `“TSLA”.`
fn bare_word(w: &str) -> &str {
    w.trim_matches(|c| "()[]{}<>\"'“”‘’«»?*".contains(c) || c == '.' || c == ':')
}

/// `$nvda`, `NASDAQ:AAPL`, `BTCUSDT.P`, `TSLA`; not `Friday` or `I`.
fn written_as_ticker(w: &str) -> bool {
    if let Some(tag) = w.strip_prefix('$') {
        return tag.chars().any(|c| c.is_ascii_alphabetic()) && plain_case(tag);
    }
    !w.chars().any(char::is_lowercase) && w.chars().filter(|c| c.is_ascii_alphabetic()).count() > 1 && plain_case(w)
}

/// Whether a word's letters are cased as a ticker's may be: all alike,
/// `Aapl`, or `kPEPE`. A password mixes them, and an access key is longer
/// than any ticker.
fn plain_case(w: &str) -> bool {
    let t = w.rsplit_once(':').map_or(w, |(_, t)| t);
    let small: Vec<bool> = (t.chars().filter(|c| c.is_alphabetic()))
        .map(char::is_lowercase)
        .collect();
    t.len() <= 24 && small.get(1..).is_none_or(|rest| rest.windows(2).all(|w| w[0] == w[1]))
}

/// The table's symbol column, or a plain list, each of its parts (between
/// commas, tabs and line ends) split by `words`.
fn read(text: &str, words: impl Fn(&str) -> Vec<String>) -> Vec<Entry> {
    let text = text.trim_start_matches('\u{feff}');
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    // A table is read by its symbol column; one without a header we know
    // is read as a plain list (numbers aren't tickers, so they drop out).
    let delim = ['\t', ';', ',']
        .into_iter()
        .max_by_key(|d| lines.first().map_or(0, |l| l.matches(*d).count()))
        .unwrap_or(',');
    let col = lines.first().and_then(|l| {
        cells(l, delim)
            .map(|c| c.to_lowercase())
            .position(|h| SYMBOL_HEADERS.contains(&h.as_str()))
    });
    let raw: Vec<Entry> = if let Some(col) = col {
        lines[1..]
            .iter()
            .filter_map(|l| cells(l, delim).nth(col))
            .map(Entry::Symbol)
            .collect()
    } else {
        let mut out = Vec::new();
        for part in text.split([',', ';', '\n', '\r', '\t']) {
            let part = part.trim();
            if let Some(name) = part.strip_prefix("###") {
                let name = name.trim();
                if !name.is_empty() {
                    out.push(Entry::Section(name.chars().take(80).collect()));
                }
                continue;
            }
            out.extend(words(part).into_iter().map(Entry::Symbol));
        }
        out
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut symbols = 0;
    for e in raw {
        match e {
            Entry::Section(s) => out.push(Entry::Section(s)),
            Entry::Symbol(s) => {
                let Some(t) = ticker(&s) else { continue };
                if symbols < MAX_SYMBOLS && seen.insert(t.clone()) {
                    symbols += 1;
                    out.push(Entry::Symbol(t));
                }
            }
        }
    }
    // A section with nothing under it isn't worth making.
    let mut k = 0;
    while k < out.len() {
        let empty = matches!(out[k], Entry::Section(_)) && !matches!(out.get(k + 1), Some(Entry::Symbol(_)));
        if empty {
            out.remove(k);
        } else {
            k += 1;
        }
    }
    out
}

/// A row's cells, unquoted.
fn cells(line: &str, delim: char) -> impl Iterator<Item = String> + '_ {
    line.split(delim)
        .map(|c| c.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_string())
}

/// A token as a search query, if it looks like a ticker: `NASDAQ:AAPL`,
/// `BTCUSDT.P`, `GC1!`, `BRK.B`; Yahoo's `RELIANCE.NS`, `500325.BO`,
/// `EURUSD=X` become `NSE:RELIANCE`, `BSE:500325`, `FX:EURUSD`.
pub fn ticker(token: &str) -> Option<String> {
    let t = token
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .trim_start_matches('$')
        .to_uppercase();
    let ok = |s: &str| {
        !s.is_empty()
            && s.len() <= 40
            && s.chars().any(|c| c.is_ascii_alphabetic())
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '!' | '&' | '^' | '='))
    };
    let t = join_pair(&t);
    let t = if let Some(x) = t.strip_suffix(".NS") {
        format!("NSE:{x}")
    } else if let Some(x) = t.strip_suffix(".BO") {
        format!("BSE:{x}")
    } else if let Some(x) = t.strip_suffix("=X")
        && x.len() == 6
    {
        format!("FX:{x}")
    } else {
        t
    };
    match t.split_once(':') {
        // After an exchange a code may be all digits (BSE:500325).
        Some((ex, rest)) => (ex.chars().any(|c| c.is_ascii_alphabetic())
            && ex.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && ok(&format!("X{rest}"))
            && !rest.is_empty())
        .then_some(t.clone()),
        None => ok(&t).then_some(t),
    }
}

/// What crypto pairs are quoted in, for `BTC-USDT` and `SUI_BTC` (a dash
/// alone could be a share class: `BRK-B`).
const QUOTES: [&str; 24] = [
    "USDT", "USDC", "USD", "FDUSD", "BUSD", "TUSD", "DAI", "USDE", "USD1", "PYUSD", "EUR", "GBP", "TRY", "BRL", "JPY",
    "AUD", "INR", "BTC", "ETH", "BNB", "SOL", "XRP", "DOGE", "TRX",
];

/// A pair written with a separator: `BTC/USDT`, `ETH-BTC`, `SUI_USDC` and
/// `BINANCE:BTC/USDT.P` become `BTCUSDT`, `ETHBTC`, `SUIUSDC`,
/// `BINANCE:BTCUSDT.P`. The quote stays what it was: a USDC pair is never
/// taken for the USDT one.
fn join_pair(t: &str) -> String {
    let (prefix, rest) = match t.split_once(':') {
        Some((e, r)) => (format!("{e}:"), r),
        None => (String::new(), t),
    };
    let (pair, perp) = match rest.strip_suffix(".P") {
        Some(p) => (p, ".P"),
        None => (rest, ""),
    };
    let Some(at) = pair.find(['/', '-', '_']) else {
        return t.to_string();
    };
    let (base, quote) = (&pair[..at], &pair[at + 1..]);
    let word = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric());
    let slash = pair.as_bytes()[at] == b'/';
    if word(base) && word(quote) && (slash || QUOTES.contains(&quote)) {
        format!("{prefix}{base}{quote}{perp}")
    } else {
        t.to_string()
    }
}

/// What to search for, in turn, until one is found: as written, then
/// without an exchange we don't know (`VAYUVIW:AAPL`), then without
/// endings Opentern doesn't use (`AAPL.EFEIF`; `BRK.B.US` → `BRK.B` →
/// `BRK`). A perpetual's `.P` stays: it's another market than the spot pair.
pub fn candidates(q: &str) -> Vec<String> {
    let mut out = vec![q.to_string()];
    let bare = q.split_once(':').map_or(q, |(_, t)| t);
    out.push(bare.to_string());
    let mut t = bare;
    while let Some(at) = t.rfind(['.', '-', '_']) {
        if &t[at..] == ".P" || at == 0 {
            break;
        }
        t = &t[..at];
        out.push(t.to_string());
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|c| c.chars().any(|c| c.is_ascii_alphabetic()) && seen.insert(c.clone()));
    out.truncate(5);
    out
}

/// The search result a query means: the same id, or for a bare ticker the
/// best-ranked market with that ticker. Nothing else: a near miss would add
/// the wrong market.
/// TradingView's class shares (`BRK.B`) are Yahoo's (`BRK-B`), as our ids
/// spell them.
pub fn best(query: &str, results: &[opentern_core::Symbol]) -> Option<opentern_core::Symbol> {
    let norm = |s: &str| s.to_uppercase().replace('-', ".");
    let q = norm(query);
    if q.contains(':') {
        return results.iter().find(|s| norm(&s.id) == q).cloned();
    }
    results
        .iter()
        .find(|s| norm(&s.id) == q || norm(s.ticker()) == q)
        .cloned()
}

/// A list waiting for Ctrl+V, and the last frame that showed it: with the
/// panel closed it stops waiting.
pub struct ListPaste {
    list: i64,
    seen: Option<u64>,
}

/// The text pasted this frame.
fn pasted(ui: &Ui) -> Option<String> {
    ui.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::Paste(s) => Some(s.clone()),
            _ => None,
        })
    })
}

impl App {
    /// Import from file: the system's picker, then `import_list_file`.
    pub(crate) fn pick_list_file(&mut self) {
        if crate::app::headless() || self.list_import.is_some() || self.list_pick.is_some() {
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        // Made here (some platforms need the UI thread), awaited on another.
        let fut = rfd::AsyncFileDialog::new()
            .set_title(tr("Import from file"))
            .add_filter(tr("Lists"), &["txt", "csv", "tsv"])
            .add_filter(tr("All files"), &["*"])
            .pick_file();
        let ctx = self.egui_ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(pollster::block_on(fut).map(|h| h.path().to_path_buf()));
            ctx.request_repaint();
        });
        self.list_pick = Some((self.watchlists[self.active_list].id, rx));
    }

    /// Whether the open list is taking a file in.
    pub(crate) fn importing_list(&self) -> bool {
        self.list_pick.is_some() || self.list_import.is_some()
    }

    /// Reads `path` and starts adding its symbols to the list `list`.
    pub(crate) fn import_list_file(&mut self, list: i64, path: &Path) {
        let read = || -> Result<String, String> {
            let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
            if len > MAX_BYTES {
                return Err(nt!("That file is too big for a list.").into());
            }
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        };
        match read() {
            Ok(text) => self.import_entries(list, parse(&text), tr("No symbols in that file.")),
            Err(e) => self.notify(ph::WARNING, nt!("Couldn't import"), &e, None),
        }
    }

    /// Import → Paste: the open list makes room for what's copied.
    pub(crate) fn ask_for_paste(&mut self) {
        if !self.importing_list() {
            let list = self.watchlists[self.active_list].id;
            self.list_paste = Some(ListPaste { list, seen: None });
        }
    }

    /// Where the rows of list `shown` were, a place to paste into: Ctrl+V
    /// loads what's copied as a file does, Esc or × brings the rows back.
    /// False when that list isn't waiting for any.
    pub(crate) fn paste_area(&mut self, ui: &mut Ui, t: &Theme, shown: Option<i64>) -> bool {
        let pass = ui.ctx().cumulative_pass_nr();
        // (Another list was opened, or the panel closed.)
        self.list_paste
            .take_if(|p| Some(p.list) != shown || p.seen.is_some_and(|s| pass.saturating_sub(s) > 2));
        let Some(waiting) = &mut self.list_paste else {
            return false;
        };
        let first = waiting.seen.replace(pass).is_none();
        let id = egui::Id::new("list-paste");
        let r = ui.available_rect_before_wrap().shrink2(vec2(2.0, 6.0));
        ui.advance_cursor_after_rect(r);
        let area = ui.interact(r, id, Sense::click());
        if first || area.clicked() {
            area.request_focus();
        }
        // Esc is the list's, not the app's.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    escape: true,
                    ..Default::default()
                },
            )
        });
        let focused = ui.memory(|m| m.has_focus(id));
        let any = egui::Event::Paste(String::new());
        let ready = focused
            || (area.contains_pointer() && crate::listnav::free(ui.ctx()) && !crate::listnav::claims(ui.ctx(), &any));

        let p = ui.painter();
        let line = if ready { t.accent } else { t.text3 };
        p.rect_filled(r, 12.0, crate::motion::with_alpha(line, 0.06));
        let edge = egui::Stroke::new(1.2, crate::motion::with_alpha(line, 0.7));
        crate::desk::dashed(p, r.shrink(0.5), 12.0, edge);
        let mid = r.center() - vec2(0.0, 6.0);
        crate::widgets::paint_icon(p, mid - vec2(0.0, 34.0), ph::CLIPBOARD_TEXT, 30.0, line);
        p.text(
            mid,
            egui::Align2::CENTER_CENTER,
            tr("Paste your list"),
            crate::theme::semibold(14.0),
            t.text,
        );
        let keys = if cfg!(target_os = "macos") { "Cmd V" } else { "Ctrl V" };
        crate::tip::caps(p, t, mid + vec2(0.0, 27.0), keys);

        let at = egui::Rect::from_center_size(r.right_top() + vec2(-18.0, 18.0), vec2(24.0, 24.0));
        let x = ui.interact(at, id.with("x"), Sense::click()).tip(tr("Cancel"));
        let c = crate::motion::lerp_color(t.text3, t.text, crate::motion::hover(&x));
        crate::widgets::paint_icon(ui.painter(), at.center(), ph::X, 14.0, c);

        let esc = focused && ui.input(|i| i.key_pressed(egui::Key::Escape));
        if x.clicked() || esc {
            self.list_paste = None;
        } else if ready && let Some(text) = pasted(ui) {
            self.import_copied(shown.unwrap_or_default(), &text);
        }
        if self.list_paste.is_none() {
            // Back to the rows, for the arrows and Ctrl+Z.
            ui.memory_mut(|m| m.surrender_focus(id));
            crate::watchlists::take_keys(ui.ctx());
            ui.ctx().request_repaint();
        }
        true
    }

    pub(crate) fn import_copied(&mut self, list: i64, text: &str) {
        // (Untrusted, as a file is.)
        if text.len() as u64 > MAX_BYTES {
            let much = tr("That's too much text for a list.");
            self.notify(ph::WARNING, nt!("Couldn't import"), much, None);
            return;
        }
        self.import_entries(list, parse_copied(text), tr("No symbols in what you copied."));
    }

    /// Starts adding `entries` to list `list`; `none` says so when there's
    /// no symbol among them.
    fn import_entries(&mut self, list: i64, entries: Vec<Entry>, none: &str) {
        if !entries.iter().any(|e| matches!(e, Entry::Symbol(_))) {
            self.notify(ph::WARNING, nt!("Couldn't import"), none, None);
            return;
        }
        crate::diag::crumb(format!("importing {} list entries", entries.len()));
        self.list_paste = None;
        self.list_import = Some(ListImport {
            list,
            entries,
            next: 0,
            seq: 0,
            tries: Vec::new(),
            trying: String::new(),
            added: 0,
            placed: Vec::new(),
            missed: Vec::new(),
        });
        self.import_step();
    }

    /// Ctrl+Z while list `list` is taking one in: it stops there, and what
    /// it had added goes out again.
    pub(crate) fn stop_import(&mut self, list: i64) {
        if let Some(imp) = self.list_import.take_if(|i| i.list == list) {
            self.take_out(list, &imp.placed);
        }
    }

    /// Takes what an import put in `list` out again.
    pub(crate) fn take_out(&mut self, list: i64, placed: &[Item]) {
        let Some(l) = self.watchlists.iter_mut().find(|l| l.id == list) else {
            return;
        };
        for x in placed.iter().rev() {
            let same = |i: &Item| match (i, x) {
                (Item::Symbol(a), Item::Symbol(b)) => a.id == b.id,
                // (It may have been folded since.)
                (Item::Section { section: a, .. }, Item::Section { section: b, .. }) => a == b,
                _ => false,
            };
            if let Some(k) = l.items.iter().rposition(same) {
                l.items.remove(k);
            }
        }
        self.save_watchlists();
    }

    /// The picker's answer.
    pub(crate) fn poll_list_import(&mut self) {
        let Some((list, rx)) = &self.list_pick else { return };
        let Ok(got) = rx.try_recv() else { return };
        let list = *list;
        self.list_pick = None;
        if let Some(path) = got {
            self.import_list_file(list, &path);
        }
    }

    /// Places sections until the next symbol, and asks for it; finishes
    /// when there's nothing left.
    fn import_step(&mut self) {
        let Some(imp) = self.list_import.as_mut() else { return };
        let Some(k) = self.watchlists.iter().position(|w| w.id == imp.list) else {
            // The list was deleted.
            self.list_import = None;
            return;
        };
        while let Some(e) = imp.entries.get(imp.next) {
            match e {
                Entry::Section(name) => {
                    let head = Item::Section {
                        section: name.clone(),
                        collapsed: false,
                    };
                    self.watchlists[k].items.push(head.clone());
                    imp.placed.push(head);
                    imp.next += 1;
                }
                Entry::Symbol(q) => {
                    imp.tries = candidates(q);
                    imp.tries.reverse();
                    self.import_ask();
                    return;
                }
            }
        }
        let Some(imp) = self.list_import.take() else { return };
        self.save_watchlists();
        crate::watchlists::keep_import(&self.egui_ctx, imp.list, imp.placed);
        let title = match imp.added {
            0 => tr("Nothing was added").to_string(),
            1 => tr("Added 1 symbol").to_string(),
            n => trf!("Added {n} symbols"),
        };
        let body = if imp.missed.is_empty() {
            String::new()
        } else {
            const SHOWN: usize = 12;
            let mut list = imp.missed.iter().take(SHOWN).cloned().collect::<Vec<_>>().join(", ");
            if imp.missed.len() > SHOWN {
                let n = imp.missed.len() - SHOWN;
                list = trf!("{list} and {n} more");
            }
            trf!("No match for {list}")
        };
        let icon = if imp.added == 0 { ph::WARNING } else { ph::LIST_PLUS };
        self.notify(icon, &title, &body, None);
    }

    /// Searches for the next spelling of the symbol at `next`.
    fn import_ask(&mut self) {
        let Some(imp) = self.list_import.as_mut() else { return };
        let Some(q) = imp.tries.pop() else { return };
        self.import_seq += 1;
        imp.seq = IMPORT_BASE + self.import_seq;
        imp.trying = q.clone();
        self.hub.send(opentern_data::Request::Search {
            seq: imp.seq,
            query: q,
            filter: Default::default(),
        });
    }

    /// A lookup came back: its symbol goes in (unless the list has it), or
    /// the next spelling is tried.
    pub(crate) fn import_found(&mut self, seq: u64, results: &[opentern_core::Symbol]) {
        let Some(imp) = self.list_import.as_mut().filter(|i| i.seq == seq) else {
            return;
        };
        let Some(Entry::Symbol(q)) = imp.entries.get(imp.next).cloned() else {
            return;
        };
        let found = best(&imp.trying, results);
        if found.is_none() && !imp.tries.is_empty() {
            return self.import_ask();
        }
        imp.next += 1;
        let list = imp.list;
        match found {
            Some(s) => {
                if let Some(w) = self.watchlists.iter_mut().find(|w| w.id == list)
                    && !w.items.iter().any(|i| matches!(i, Item::Symbol(x) if x.id == s.id))
                {
                    w.items.push(Item::Symbol(s.clone()));
                    if let Some(imp) = self.list_import.as_mut() {
                        imp.added += 1;
                        imp.placed.push(Item::Symbol(s));
                    }
                    // Rows (and their prices) come in as it goes; saved
                    // now and then, and at the end.
                    if self.list_import.as_ref().is_some_and(|i| i.added % 10 == 1) {
                        self.save_watchlists();
                    }
                }
            }
            None => {
                if let Some(imp) = self.list_import.as_mut() {
                    imp.missed.push(q);
                }
            }
        }
        self.import_step();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn syms(e: &[Entry]) -> Vec<&str> {
        e.iter()
            .filter_map(|e| match e {
                Entry::Symbol(s) => Some(s.as_str()),
                Entry::Section(_) => None,
            })
            .collect()
    }

    #[test]
    fn tradingview_lists_keep_their_sections() {
        let e = parse("###Tech,NASDAQ:AAPL,NASDAQ:MSFT,###Crypto,BINANCE:BTCUSDT,BINANCE:BTCUSDT.P,###Empty");
        assert_eq!(
            e,
            vec![
                Entry::Section("Tech".into()),
                Entry::Symbol("NASDAQ:AAPL".into()),
                Entry::Symbol("NASDAQ:MSFT".into()),
                Entry::Section("Crypto".into()),
                Entry::Symbol("BINANCE:BTCUSDT".into()),
                Entry::Symbol("BINANCE:BTCUSDT.P".into()),
            ]
        );
    }

    #[test]
    fn plain_lists_in_any_spacing() {
        let e = parse("aapl\nmsft, nvda; $TSLA\r\n  SPY QQQ\nAAPL\n");
        assert_eq!(syms(&e), ["AAPL", "MSFT", "NVDA", "TSLA", "SPY", "QQQ"]);
    }

    #[test]
    fn tables_use_their_symbol_column() {
        let csv = "\u{feff}Name,Symbol,Price\n\"Apple Inc.\",AAPL,190.1\nReliance,RELIANCE.NS,2900\nHDFC Bank,500180.BO,1600\nEuro,EURUSD=X,1.08\n";
        assert_eq!(syms(&parse(csv)), ["AAPL", "NSE:RELIANCE", "BSE:500180", "FX:EURUSD"]);
        // Zerodha's holdings, tab separated.
        let tsv = "Instrument\tQty.\tAvg. cost\nINFY\t10\t1500\nTCS\t2\t3500\n";
        assert_eq!(syms(&parse(tsv)), ["INFY", "TCS"]);
        // No header it knows: the first column, numbers and words skipped.
        let bare = "MSFT,100\nGOOGL,20\n";
        assert_eq!(syms(&parse(bare)), ["MSFT", "GOOGL"]);
    }

    #[test]
    fn junk_isnt_asked_about() {
        let e = parse("12345, NASDAQ:, :AAPL, <script>, a b c, ../../etc, OK");
        assert_eq!(syms(&e), ["A", "B", "C", "OK"]);
        assert_eq!(ticker("COMEX:GC1!").as_deref(), Some("COMEX:GC1!"));
        assert_eq!(ticker("NYSE:BRK.B").as_deref(), Some("NYSE:BRK.B"));
        assert_eq!(ticker(&"X".repeat(41)), None);
        let many: String = (0..3000).map(|i| format!("T{i},")).collect();
        assert_eq!(syms(&parse(&many)).len(), MAX_SYMBOLS);
    }

    #[test]
    fn pairs_keep_their_quote() {
        let t = |s: &str| ticker(s).unwrap();
        assert_eq!(t("btc/usdt"), "BTCUSDT");
        assert_eq!(t("BTC-USDC"), "BTCUSDC");
        assert_eq!(t("ETH_BTC"), "ETHBTC");
        assert_eq!(t("SUI/BTC"), "SUIBTC");
        assert_eq!(t("PEPE/TRY"), "PEPETRY");
        assert_eq!(t("BTC-USD"), "BTCUSD");
        assert_eq!(t("BINANCE:BTC/USDT.P"), "BINANCE:BTCUSDT.P");
        assert_eq!(t("ETHBTC"), "ETHBTC");
        // A share class isn't a pair.
        assert_eq!(t("BRK-B"), "BRK-B");
        assert_eq!(t("RDS_A"), "RDS_A");
        // A USDC pair isn't the USDT one.
        let s = |id: &str| opentern_core::Symbol {
            id: id.into(),
            ..opentern_core::starter_watchlist()[0].clone()
        };
        let results = [s("BINANCE:BTCUSDT"), s("BINANCE:BTCUSDT.P"), s("COINBASE:BTCUSD")];
        assert!(best("BTCUSDC", &results).is_none());
        assert_eq!(best("BTCUSD", &results).unwrap().id, "COINBASE:BTCUSD");
        assert_eq!(best("BTCUSDT.P", &results).unwrap().id, "BINANCE:BTCUSDT.P");
    }

    #[test]
    fn any_prefix_or_ending_falls_back_to_the_ticker() {
        assert_eq!(candidates("VAYUVIW:AAPL"), ["VAYUVIW:AAPL", "AAPL"]);
        assert_eq!(candidates("AAPL.EFEIF"), ["AAPL.EFEIF", "AAPL"]);
        assert_eq!(
            candidates("XETR:BRK.B.US"),
            ["XETR:BRK.B.US", "BRK.B.US", "BRK.B", "BRK"]
        );
        assert_eq!(candidates("NASDAQ:AAPL"), ["NASDAQ:AAPL", "AAPL"]);
        assert_eq!(candidates("AAPL"), ["AAPL"]);
        // A perpetual stays one.
        assert_eq!(candidates("BYBIT:BTCUSDT.P"), ["BYBIT:BTCUSDT.P", "BTCUSDT.P"]);
    }

    #[test]
    fn only_the_same_market_counts() {
        let s = |id: &str| opentern_core::Symbol {
            id: id.into(),
            ..opentern_core::starter_watchlist()[0].clone()
        };
        let results = [
            s("NASDAQ:AAPLX"),
            s("BMFBOVESPA:AAPL34"),
            s("NASDAQ:AAPL"),
            s("NEO:AAPL"),
            s("NYSE:BRK-B"),
        ];
        assert_eq!(best("AAPL", &results).unwrap().id, "NASDAQ:AAPL");
        assert_eq!(best("NEO:AAPL", &results).unwrap().id, "NEO:AAPL");
        assert!(best("NYSE:AAPL", &results).is_none());
        assert!(best("AAPLY", &results).is_none());
        assert_eq!(best("BRK.B", &results).unwrap().id, "NYSE:BRK-B");
        assert_eq!(best("NYSE:BRK.B", &results).unwrap().id, "NYSE:BRK-B");
    }

    /// A new list offers the import; a TradingView file fills it in order,
    /// with its sections, skipping what it has and what isn't found.
    #[test]
    fn a_file_fills_a_new_list() {
        use crate::drive::Driver;
        let mut d = Driver::new("list-import");
        d.frame(vec![]);
        let name = d.app.watchlists[d.app.active_list].name.clone();
        let title = d.text_rect(&name).expect("the list's name");
        d.click(title.center());
        let new = d.text_rect(tr("New list")).expect("its menu");
        d.click(new.center());
        d.frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        d.frame(vec![]);
        assert!(d.app.watchlists[d.app.active_list].items.is_empty());
        let button = format!("{}  {}", ph::FILE_ARROW_UP, tr("Import from file"));
        assert!(d.text_rect(&button).is_some(), "the empty list's button");
        let file = d.dir.join("list.txt");
        std::fs::write(
            &file,
            "###Majors,BINANCE:BTCUSDT,NASDAQ:AAPL,###Index,NSE:NIFTY,NOPE:ZZZ,AAPL,ETH/USDT,VAYUVIW:NVDA,SPY.EFEIF",
        )
        .unwrap();
        let id = d.app.watchlists[d.app.active_list].id;
        d.app.import_list_file(id, &file);
        assert!(d.app.importing_list());
        d.wait(|a| !a.importing_list());
        let items: Vec<String> = d.app.watchlists[d.app.active_list]
            .items
            .iter()
            .map(|i| match i {
                Item::Section { section, .. } => format!("#{section}"),
                Item::Symbol(s) => s.id.clone(),
            })
            .collect();
        assert_eq!(
            items,
            [
                "#Majors",
                "BINANCE:BTCUSDT",
                "NASDAQ:AAPL",
                "#Index",
                "NSE:NIFTY",
                "BINANCE:ETHUSDT",
                "NASDAQ:NVDA",
                "AMEX:SPY"
            ]
        );
        // Saved: it's there after a restart.
        let (lists, _) = App::load_watchlists(&d.app.store);
        assert_eq!(lists.iter().find(|l| l.id == id).unwrap().items.len(), 8);
        assert_eq!(
            d.app.notes.list.last().map(|n| n.body.as_str()),
            Some("No match for NOPE:ZZZ")
        );
        assert_eq!(d.app.panics, 0);
    }

    /// The list's menu has Import → File and Paste; pasted text is
    /// read as a file's would be: a CSV or TSV by its symbol column, or a
    /// plain list, and an empty clipboard says so.
    #[test]
    fn the_clipboard_imports_tables_and_plain_lists() {
        use crate::drive::Driver;
        let mut d = Driver::new("list-import-clipboard");
        d.frame(vec![]);
        let name = d.app.watchlists[d.app.active_list].name.clone();
        let title = d
            .text_rects(&name)
            .into_iter()
            .min_by(|a, b| a.top().total_cmp(&b.top()))
            .expect("the list's name");
        d.click(title.center());
        let import = d.text_rect(tr("Import")).expect("Import in the menu");
        d.move_to(import.center());
        d.frame(vec![]);
        assert!(d.text_rect(tr("File")).is_some(), "Import → File");
        assert!(d.text_rect(tr("Paste")).is_some(), "Import → Paste");
        assert!(d.text_rect(tr("Import from file")).is_none(), "one Import, not two");
        let id = d.app.watchlists[d.app.active_list].id;
        let ids = |d: &Driver| -> Vec<String> {
            d.app.watchlists[d.app.active_list]
                .items
                .iter()
                .filter_map(|i| match i {
                    Item::Symbol(s) => Some(s.id.clone()),
                    _ => None,
                })
                .collect()
        };
        let pasted = [
            (
                "Ticker;Quantidade\nBINANCE:ETHUSDT;2\nNASDAQ:AAPL;10\n",
                vec!["BINANCE:ETHUSDT", "NASDAQ:AAPL"],
            ),
            (
                "Symbol\tLast\nAMEX:SPY\t500\nNSE:NIFTY\t24000\n",
                vec!["AMEX:SPY", "NSE:NIFTY"],
            ),
            (
                "BINANCE:BTCUSDT, NASDAQ:NVDA\nFX:EURUSD",
                vec!["BINANCE:BTCUSDT", "NASDAQ:NVDA", "FX:EURUSD"],
            ),
        ];
        for (text, want) in pasted {
            d.app.watchlists[d.app.active_list].items.clear();
            d.app.import_copied(id, text);
            d.wait(|a| !a.importing_list());
            assert_eq!(ids(&d), want, "{text:?}");
        }
        // Nothing to import: it says so and changes nothing.
        d.app.import_copied(id, "  \n");
        assert!(!d.app.importing_list());
        // The newest note comes first.
        assert_eq!(
            d.app.notes.list.first().map(|n| n.body.as_str()),
            Some(tr("No symbols in what you copied."))
        );
        assert_eq!(d.app.panics, 0);
    }

    /// Copied text can be anything: a sentence gives only what's written
    /// as a ticker, and a password isn't searched for.
    #[test]
    fn copied_sentences_and_passwords_are_not_lists() {
        let got = |text: &str| -> Vec<String> {
            (parse_copied(text).into_iter())
                .map(|e| match e {
                    Entry::Symbol(s) => s,
                    Entry::Section(s) => format!("###{s}"),
                })
                .collect()
        };
        let none: [&str; 0] = [];
        assert_eq!(
            got("Lunch with Sam on Friday at 5, I will bring all the notes. Call me."),
            none
        );
        assert_eq!(got("Xk9mPq2vLw"), none);
        assert_eq!(got("a1b2c3d4e5f6a7b8c9d0e1f2a3b4"), none);
        assert_eq!(got("https://example.com/reset?token=abc123"), none);
        assert_eq!(
            got("I'd buy AAPL and (TSLA) tomorrow, maybe $nvda or NSE:TCS too."),
            ["AAPL", "TSLA", "NVDA", "NSE:TCS"]
        );
        // A table without a header: the names beside the tickers don't count.
        assert_eq!(got("Apple Inc\tAAPL\t10\nCoca Cola Co\tKO\t5"), ["AAPL", "KO"]);
        // Lists stay lists, however they're written.
        assert_eq!(got("aapl, tsla\nBrk.b"), ["AAPL", "TSLA", "BRK.B"]);
        assert_eq!(got("AAPL TSLA NVDA"), ["AAPL", "TSLA", "NVDA"]);
        assert_eq!(
            got("1. AAPL\n2. MSFT\n- GC1!\nkPEPE"),
            ["AAPL", "MSFT", "GC1!", "KPEPE"]
        );
        assert_eq!(
            got("###My picks,NASDAQ:AAPL,BINANCE:BTCUSDT.P"),
            ["###My picks", "NASDAQ:AAPL", "BINANCE:BTCUSDT.P"]
        );
        // A file is as it was.
        assert_eq!(parse("aapl tsla").len(), 2);
    }

    /// Ctrl+Z takes an import out again and leaves the rest; after Clear
    /// list, once more brings back what was cleared. While it runs, it
    /// stops it.
    #[test]
    fn undo_takes_an_import_out_again() {
        use crate::drive::Driver;
        let mut d = Driver::new("list-import-undo");
        d.frame(vec![]);
        let k = d.app.active_list;
        let id = d.app.watchlists[k].id;
        let before = d.app.watchlists[k].items.clone();
        let undo = |d: &mut Driver| {
            crate::watchlists::take_keys(&d.ctx.clone());
            (0..2).for_each(|_| d.frame(vec![]));
            d.key(egui::Key::Z, egui::Modifiers::COMMAND);
            d.frame(vec![]);
        };
        let text = "###Picks,NASDAQ:MSFT,NASDAQ:AAPL,NSE:TCS";
        // Cleared, then the wrong thing pasted: back in two steps.
        let name = d.app.watchlists[k].name.clone();
        let title = (d.text_rects(&name).into_iter()).min_by(|a, b| a.top().total_cmp(&b.top()));
        d.click(title.expect("the list's name").center());
        d.frame(vec![]);
        let clear = d.text_rect(tr("Clear list")).expect("Clear list");
        d.click(clear.center());
        d.frame(vec![]);
        d.app.import_copied(id, text);
        d.wait(|a| !a.importing_list());
        assert_eq!(d.app.watchlists[k].items.len(), 4);
        undo(&mut d);
        assert!(d.app.watchlists[k].items.is_empty());
        undo(&mut d);
        assert_eq!(d.app.watchlists[k].items, before);
        // Into a list with NASDAQ:AAPL in it already: that one stays.
        d.app.import_copied(id, text);
        d.wait(|a| !a.importing_list());
        assert_eq!(d.app.watchlists[k].items.len(), before.len() + 3);
        undo(&mut d);
        assert_eq!(d.app.watchlists[k].items, before);
        // Half way through a long one.
        let long: Vec<String> = (0..400).map(|n| format!("NYSE:QZ{n}")).collect();
        d.app.import_copied(id, &format!("NASDAQ:MSFT,{}", long.join(",")));
        d.wait(|a| a.watchlists[k].items.len() > before.len());
        assert!(d.app.importing_list());
        undo(&mut d);
        assert!(!d.app.importing_list());
        assert_eq!(d.app.watchlists[k].items, before);
        assert_eq!(d.app.panics, 0);
    }

    /// Issue #169: Clear list while an import runs. The list stays empty,
    /// and Ctrl+Z brings back what was in it, not the import's end.
    #[test]
    fn clearing_the_list_ends_its_import() {
        use crate::drive::Driver;
        use egui::{Key, Modifiers};
        let mut d = Driver::new("list-import-clear");
        d.frame(vec![]);
        let k = d.app.active_list;
        let id = d.app.watchlists[k].id;
        let had = d.app.watchlists[k].items.len();
        let long: Vec<String> = (0..400).map(|n| format!("NYSE:QZ{n}")).collect();
        d.app.import_copied(id, &format!("NASDAQ:MSFT,{}", long.join(",")));
        d.wait(|a| a.watchlists[k].items.len() > had);
        assert!(d.app.importing_list());
        let name = d.app.watchlists[k].name.clone();
        let title = (d.text_rects(&name).into_iter()).min_by(|a, b| a.top().total_cmp(&b.top()));
        d.click(title.expect("the list's name").center());
        d.frame(vec![]);
        let clear = d.text_rect(tr("Clear list")).expect("Clear list");
        let before = d.app.watchlists[k].items.clone();
        d.click(clear.center());
        for _ in 0..60 {
            d.frame(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(d.app.watchlists[k].items.is_empty() && !d.app.importing_list());
        d.key(Key::Z, Modifiers::COMMAND);
        d.frame(vec![]);
        assert!(before.len() > had);
        let now = &d.app.watchlists[k].items;
        assert!(now.len() >= before.len() && now[..had] == before[..had]);
        assert_eq!(d.app.panics, 0);
    }

    /// Import → Paste makes the list a place to paste into: nothing goes in
    /// until Ctrl+V, what's in the list already isn't added twice, and Esc,
    /// × or another list leaves everything as it was.
    #[test]
    fn paste_waits_for_ctrl_v() {
        use crate::drive::Driver;
        use egui::{Event, Key, Modifiers};
        let mut d = Driver::new("list-paste-area");
        d.frame(vec![]);
        let k = d.app.active_list;
        let before = d.app.watchlists[k].items.clone();
        let paste = |d: &mut Driver, text: &str| {
            d.frame(vec![Event::Paste(text.into())]);
            d.frame(vec![]);
        };
        let ask = |d: &mut Driver| {
            let name = d.app.watchlists[k].name.clone();
            let title = (d.text_rects(&name).into_iter()).min_by(|a, b| a.top().total_cmp(&b.top()));
            d.click(title.expect("the list's name").center());
            d.frame(vec![]);
            for label in ["Import", "Paste"] {
                let r = d.text_rect(tr(label)).expect(label);
                d.click(r.center());
                (0..3).for_each(|_| d.frame(vec![]));
            }
            assert!(d.text_rect(tr("Paste your list")).is_some());
            assert!(d.app.list_paste.is_some() && !d.app.importing_list());
        };
        // Ctrl+V in the list by itself does nothing.
        paste(&mut d, "NASDAQ:MSFT");
        assert_eq!(d.app.watchlists[k].items, before);
        // Esc, ×, and what isn't a list.
        ask(&mut d);
        d.key(Key::Escape, Modifiers::NONE);
        d.frame(vec![]);
        assert!(d.app.list_paste.is_none() && d.text_rect(tr("Paste your list")).is_none());
        ask(&mut d);
        paste(&mut d, "see you on Friday");
        assert!(d.app.list_paste.is_some(), "it waits on");
        // (NASDAQ:AAPL is in the starter list.)
        paste(&mut d, "NASDAQ:MSFT, NASDAQ:AAPL, NSE:TCS");
        assert!(d.app.list_paste.is_none());
        d.wait(|a| !a.importing_list());
        let now = d.app.watchlists[k].items.clone();
        assert_eq!(now[..before.len()], before[..], "what was there stays");
        assert_eq!(now.len(), before.len() + 2, "no symbol twice");
        // Ctrl+Z is the list's right away.
        d.frame(vec![]);
        d.key(Key::Z, Modifiers::COMMAND);
        d.frame(vec![]);
        assert_eq!(d.app.watchlists[k].items, before);
        // Another list: this one stops waiting.
        d.app.ask_for_paste();
        d.frame(vec![]);
        d.app.watchlists.push(crate::watchlists::Watchlist {
            id: 77,
            name: "Other".into(),
            items: Vec::new(),
        });
        d.app.active_list = d.app.watchlists.len() - 1;
        d.frame(vec![]);
        assert!(d.app.list_paste.is_none());
        assert_eq!(d.app.panics, 0);
    }

    /// Against the real services: US, Indian and crypto tickers in a
    /// broker-style CSV, found as the same markets.
    #[test]
    #[ignore]
    fn a_csv_resolves_live() {
        use crate::drive::Driver;
        let mut d = Driver::live("list-import-live");
        let file = d.dir.join("holdings.csv");
        std::fs::write(
            &file,
            "Name,Symbol,Qty\nApple,AAPL,1\nMicrosoft,MSFT,1\nReliance,RELIANCE.NS,1\nInfosys,NSE:INFY,1\nBerkshire,BRK.B,1\nSolana,BINANCE:SOLUSDT,1\nPair,ETH/BTC,1\nPair,SUI-BTC,1\nPair,BTC_USDC,1\nOdd,VAYUVIW:TSLA,1\nOdd,MSFT.EFEIF,1\nNope,ZZZZQQ,1\n",
        )
        .unwrap();
        let id = d.app.watchlists[d.app.active_list].id;
        d.app.watchlists[d.app.active_list].items.clear();
        d.app.import_list_file(id, &file);
        d.wait(|a| !a.importing_list());
        let ids: Vec<String> = d.app.watchlists[d.app.active_list]
            .symbols()
            .iter()
            .map(|s| s.id.clone())
            .collect();
        println!("{ids:?}");
        assert!(ids.contains(&"NASDAQ:AAPL".to_string()), "{ids:?}");
        assert!(ids.contains(&"NSE:RELIANCE".to_string()), "{ids:?}");
        assert!(ids.contains(&"BINANCE:SOLUSDT".to_string()), "{ids:?}");
        assert!(ids.contains(&"NYSE:BRK-B".to_string()), "{ids:?}");
        for id in ["BINANCE:ETHBTC", "BINANCE:SUIBTC", "BINANCE:BTCUSDC", "NASDAQ:TSLA"] {
            assert!(ids.contains(&id.to_string()), "{id} in {ids:?}");
        }
        assert!(!ids.iter().any(|i| i.contains("ZZZZQQ")));
    }
}
