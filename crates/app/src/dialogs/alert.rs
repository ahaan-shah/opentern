//! Create / edit an alert: the condition (the price, a study's plot, a
//! script's alert, or a drawn line), how often it fires, when it expires,
//! the message, and where it's sent.

use super::{Done, footer_rule, frame_icon};
use crate::alerts::{NotSetUp, line_condition, now_ms};
use crate::app::App;
use crate::i18n::{nt, tr, trf, trl, trm};
use crate::icons::ph;
use crate::sound::{Repeat, Tone};
use crate::theme::Theme;
use crate::tip::Tip;
use egui::{Ui, vec2};
use opentern_engine::alerts::{Alert, Condition, Dir, Freq, ListTarget, MAX_CONDITIONS, Op, StudySpec};
use opentern_series::study::PlotStyle;

/// Something an alert can watch: one of a group's items (the price, one
/// of an indicator's plots or alerts, a drawn line).
#[derive(Clone)]
struct Source {
    /// Its group in `AlertForm::groups`.
    group: usize,
    /// Its name within the group; empty when the group has only it.
    item: String,
    /// The condition with a placeholder operator/value.
    cond: Condition,
    /// Whether it can be checked on any symbol (a watchlist alert): a
    /// change in %, built-ins and in-process scripts; not a price level,
    /// a line, or a Python script.
    anywhere: bool,
    /// An edited alert's study, for one that's on no chart now.
    spec: Option<StudySpec>,
}

/// One of the alert's conditions, as picked: a source, and when it's true.
#[derive(Clone)]
pub(crate) struct Row {
    /// For its fields' ids, which stay its own as others come and go.
    key: usize,
    sel: usize,
    op: Op,
    pub(crate) value: f64,
    /// The value as typed (None until the form first shows it).
    value_text: Option<String>,
    /// Plots: compare with the price instead of a value.
    vs_price: bool,
    /// A change in %: which way, how much, and over how many bars (1 of
    /// 1D, the day's change, unless an edited alert has its own).
    dir: Dir,
    pct: f64,
    pct_text: Option<String>,
    bars: f64,
}

/// The most symbols a watchlist alert follows (each is a live data
/// session).
pub const MAX_LIST: usize = 100;

/// The intervals a study's or a script's alert can be checked on; the
/// chart's own is added when it isn't one of them.
const INTERVALS: [&str; 13] = [
    "1m", "3m", "5m", "15m", "30m", "45m", "1h", "2h", "3h", "4h", "1D", "1W", "1M",
];

pub struct AlertForm {
    alert: Alert,
    /// The chart's symbol (what "this symbol" means), and the watchlists
    /// with their symbol counts; `list` picks one of them instead.
    symbol: String,
    lists: Vec<(String, usize)>,
    list: Option<usize>,
    /// A study's or a script's intervals: one alert each, shortest first.
    /// With several conditions, the one they share.
    tfs: Vec<String>,
    /// What's picked first: the symbol's price, each indicator, each line.
    groups: Vec<String>,
    sources: Vec<Source>,
    /// Its conditions: it rings when all are true.
    pub(crate) rows: Vec<Row>,
    next_key: usize,
    /// The chart's price: what a new row's value starts at.
    price: f64,
    /// The person has picked a trigger, and what it was before a second
    /// condition made it "Once per bar close".
    freq_picked: bool,
    freq_before: Option<Freq>,
    expire: bool,
    expire_days: u32,
    /// An edited alert's expiry and the days left it showed as: kept
    /// unless the days are changed.
    kept_expiry: Option<(i64, u32)>,
    /// Telegram and email are set up (in Settings → Notifications).
    telegram_ready: bool,
    email_ready: bool,
    /// `keychain.news` when those were last looked at.
    news: u64,
    error: String,
    /// The webhook chip (None until the form first shows: on when a URL is set).
    webhook_on: Option<bool>,
    /// The last alert's Telegram or email, off because it isn't set up any
    /// more.
    not_set_up: NotSetUp,
}

#[cfg(test)]
impl AlertForm {
    /// What it watches, as picked.
    pub(crate) fn picked(&self) -> &Condition {
        &self.sources[self.rows[0].sel].cond
    }
}

/// A new alert's Telegram or email, once the keychain has said whether it's
/// set up: on becomes "off, not set up", and the other way round.
fn settle(ready: bool, on: &mut bool, off: &mut bool) {
    if !ready && *on || ready && *off {
        (*on, *off) = (ready, !ready);
    }
}

/// A plot's name in an alert: with its study's, unless that says it all
/// (RSI's is called RSI too).
pub(crate) fn plot_name(study: &str, plot: &str) -> String {
    match plot == study {
        true => study.to_string(),
        false => format!("{study} {plot}"),
    }
}

impl App {
    /// Opens the alert dialog for a new alert on the chart (or to edit one).
    pub(crate) fn open_alert_dialog(&mut self, edit: Option<Alert>) {
        self.alert_dialog(edit, None);
    }

    /// A new price alert at `price` (the "+" by the price scale).
    pub(crate) fn open_alert_at(&mut self, price: f64) {
        self.alert_dialog(None, Some(price));
    }

    /// A new alert on this line of the chart (its right-click menu).
    pub(crate) fn open_alert_on(&mut self, drawing: u64) {
        self.open_alert_dialog(None);
        if let Some(super::Modal::Alert(form)) = &mut self.modal {
            let on = |s: &Source| matches!(&s.cond, Condition::Line { drawing: Some(d), .. } if *d == drawing);
            form.rows[0].sel = form.sources.iter().position(on).unwrap_or(0);
        }
    }

    fn alert_dialog(&mut self, edit: Option<Alert>, at: Option<f64>) {
        let price = at.or_else(|| self.last_price(&self.chart.symbol.id)).unwrap_or(0.0);
        let mut groups = vec![self.chart.symbol.ticker().to_string()];
        let mut sources = vec![
            Source {
                group: 0,
                item: tr("Level").to_string(),
                cond: Condition::Price {
                    op: Op::Crossing,
                    value: price,
                },
                anywhere: false,
                spec: None,
            },
            Source {
                group: 0,
                item: tr("Change in %").to_string(),
                cond: Condition::Move {
                    dir: Dir::Up,
                    pct: 5.0,
                    bars: 1,
                },
                anywhere: true,
                spec: None,
            },
        ];
        for s in &self.chart.studies {
            let m = s.meta();
            let group = groups.len();
            let first = sources.len();
            // Python runs only with the app, on the chart's symbol.
            let run = self.scripts.iter().find(|r| r.uid == Some(s.uid));
            let anywhere = run.is_none_or(|r| r.pine.is_some() || r.lang.in_process());
            // Only what's on the chart: plots kept off it (display.none,
            // the data window only) are a script's workings.
            for (k, p) in m.plots.iter().enumerate() {
                if !p.visible || (matches!(p.style, PlotStyle::Hidden | PlotStyle::Shape) || p.style.colors_only()) {
                    continue;
                }
                sources.push(Source {
                    group,
                    item: crate::i18n::of_study(m, p.title).to_string(),
                    cond: Condition::Plot {
                        uid: s.uid,
                        study: m.short.to_string(),
                        plot: k,
                        title: plot_name(m.short, p.title),
                        op: Op::Crossing,
                        value: None,
                    },
                    anywhere,
                    spec: None,
                });
            }
            let any = |group| Source {
                group,
                item: tr("Any alert() call").to_string(),
                cond: Condition::Script {
                    uid: s.uid,
                    study: m.short.to_string(),
                    title: None,
                },
                anywhere,
                spec: None,
            };
            if let Some(script) = run.and_then(|r| r.pine.as_ref()) {
                for title in script.alert_conditions() {
                    sources.push(Source {
                        group,
                        item: title.clone(),
                        cond: Condition::Script {
                            uid: s.uid,
                            study: m.short.to_string(),
                            title: Some(title),
                        },
                        anywhere,
                        spec: None,
                    });
                }
                sources.push(any(group));
            } else if run.is_some_and(|r| r.lang.in_process()) {
                // Luau and JavaScript have alert() but no alertcondition.
                sources.push(any(group));
            }
            if sources.len() > first {
                groups.push(crate::i18n::of_study(m, m.short).to_string());
            }
        }
        for d in &self.chart.drawings {
            if let Some(cond) = line_condition(d, Op::Crossing) {
                sources.push(Source {
                    group: groups.len(),
                    item: String::new(),
                    cond,
                    anywhere: false,
                    spec: None,
                });
                groups.push(format!("{} #{}", tr(d.tool.name()), d.id));
            }
        }
        self.look_for_alert_keys();
        let (telegram_ready, email_ready) = (self.telegram_ready(), self.email_ready());
        let lists = self
            .watchlists
            .iter()
            .map(|w| (w.name.clone(), w.symbols().len()))
            .collect();
        let mut form = AlertForm {
            alert: Alert {
                symbol: self.chart.symbol.id.clone(),
                tf: self.chart.tf.label(),
                ..Alert::default()
            },
            symbol: self.chart.symbol.id.clone(),
            lists,
            list: None,
            tfs: vec![self.chart.tf.label()],
            groups,
            sources,
            rows: vec![Row::new(0, price)],
            next_key: 1,
            price,
            freq_picked: false,
            freq_before: None,
            expire: false,
            expire_days: 30,
            kept_expiry: None,
            telegram_ready,
            email_ready,
            news: self.keychain.news,
            error: String::new(),
            webhook_on: None,
            not_set_up: NotSetUp::default(),
        };
        if edit.is_none() {
            form.not_set_up = self.last_notify(&mut form.alert);
        }
        if let Some(a) = edit {
            form.rows = (0..a.parts()).map(|k| form.row_of(&a, k)).collect();
            form.next_key = form.rows.len();
            form.freq_picked = true;
            if let Some(l) = &a.list {
                form.list = form.lists.iter().position(|(n, _)| *n == l.name);
                if form.list.is_none() {
                    // Its list is gone or renamed: it stays offered as it was.
                    form.lists.push((l.name.clone(), l.symbols.len()));
                    form.list = Some(form.lists.len() - 1);
                }
            } else if !a.symbol.is_empty() {
                form.symbol = a.symbol.clone();
            }
            form.expire = a.expires.is_some();
            // The days it has left, not a fresh 30 (issue #70). One that
            // already expired gets a fresh expiry when saved.
            let now = now_ms();
            if let Some(at) = a.expires.filter(|&at| at > now) {
                let days = ((at - now) as f64 / 86_400_000.0).ceil().clamp(1.0, 365.0) as u32;
                form.expire_days = days;
                form.kept_expiry = Some((at, days));
            }
            form.tfs = vec![a.tf.clone()];
            form.alert = a;
        }
        self.modal = Some(super::Modal::Alert(Box::new(form)));
    }
}

impl Row {
    fn new(key: usize, price: f64) -> Row {
        Row {
            key,
            sel: 0,
            op: Op::Crossing,
            value: price,
            value_text: None,
            vs_price: false,
            dir: Dir::Up,
            pct: 5.0,
            pct_text: None,
            bars: 1.0,
        }
    }
}

fn same_source(a: &Condition, b: &Condition) -> bool {
    match (a, b) {
        (Condition::Price { .. }, Condition::Price { .. }) => true,
        (Condition::Plot { uid: u1, plot: p1, .. }, Condition::Plot { uid: u2, plot: p2, .. }) => u1 == u2 && p1 == p2,
        (Condition::Script { uid: u1, title: t1, .. }, Condition::Script { uid: u2, title: t2, .. }) => {
            u1 == u2 && t1 == t2
        }
        (Condition::Line { drawing: d1, .. }, Condition::Line { drawing: d2, .. }) => d1.is_some() && d1 == d2,
        (Condition::Move { .. }, Condition::Move { .. }) => true,
        _ => false,
    }
}

/// The expiry choices, in days.
const EXPIRY_DAYS: [u32; 5] = [1, 7, 30, 90, 365];

fn expiry_name(days: Option<u32>) -> String {
    match days {
        None => tr("Never").to_string(),
        Some(1) => tr("1 day").to_string(),
        Some(n) => trf!("{} days", n),
    }
}

/// A price to show in its field, its thousands grouped ("48,500.67").
fn grouped_text(v: f64) -> String {
    let s = number_text(v);
    let (sign, rest) = s.strip_prefix('-').map_or(("", s.as_str()), |r| ("-", r));
    let (int, frac) = rest.split_once('.').map_or((rest, None), |(i, f)| (i, Some(f)));
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    match frac {
        Some(f) => format!("{sign}{out}.{f}"),
        None => format!("{sign}{out}"),
    }
}

/// A text field with a unit at its right end (the quote currency, "%"),
/// set off by a hairline. With `switch`, the unit is a button (a caret
/// after it; only the caret with no unit), returned second.
fn suffixed_field(
    ui: &mut Ui,
    t: &Theme,
    text: &mut String,
    hint: &str,
    width: f32,
    unit: &str,
    switch: bool,
) -> (egui::Response, Option<egui::Response>) {
    let label = match (switch, unit.is_empty()) {
        (true, true) => ph::CARET_DOWN.to_string(),
        (true, false) => format!("{unit}  {}", ph::CARET_DOWN),
        (false, _) => unit.to_string(),
    };
    let font = crate::theme::medium(12.0);
    let galley = ui.painter().layout_no_wrap(label, font, t.text3);
    let unit_w = if unit.is_empty() && !switch {
        0.0
    } else {
        galley.size().x + 24.0
    };
    let r = ui.add(
        egui::TextEdit::singleline(text)
            .margin(egui::Margin {
                left: 12,
                right: (12.0 + unit_w) as i8,
                top: 8,
                bottom: 8,
            })
            .desired_width(width)
            .hint_text(hint),
    );
    let mut button = None;
    if unit_w > 0.0 {
        let x = r.rect.right() - unit_w;
        let area = egui::Rect::from_min_max(egui::pos2(x, r.rect.top()), r.rect.max);
        let mut col = t.text3;
        if switch {
            let b = ui
                .interact(area, r.id.with("unit"), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let hover = crate::motion::toggle(ui.ctx(), b.id, b.hovered(), crate::motion::MICRO);
            col = crate::motion::lerp_color(t.text3, t.text, hover);
            button = Some(b);
        }
        let p = ui.painter();
        p.vline(
            x,
            (r.rect.top() + 1.0)..=(r.rect.bottom() - 1.0),
            egui::Stroke::new(1.0, t.border),
        );
        let c = egui::pos2(x + unit_w / 2.0, r.rect.center().y);
        p.galley_with_override_text_color(c - galley.size() / 2.0, galley, col);
    }
    (r, button)
}

/// A price as typed: no trailing zeros ("164.595", "68270.49").
fn number_text(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let s = format!("{v:.8}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The intervals offered, shortest first: the usual ones, and those of `tfs`.
fn interval_choices(tfs: &[String]) -> Vec<String> {
    let mut choices: Vec<String> = INTERVALS.iter().map(|s| s.to_string()).collect();
    for tf in tfs {
        if !choices.contains(tf) {
            choices.push(tf.clone());
        }
    }
    choices.sort_by_key(|c| interval_len(c));
    choices
}

/// Months have no fixed length: last.
fn interval_len(tf: &str) -> i64 {
    let tf = opentern_core::Timeframe::parse(tf);
    tf.and_then(|t| t.millis()).unwrap_or(i64::MAX)
}

/// Intervals ticked in a list that stays open while ticking; at least
/// one stays ticked. Shown shortest first.
fn interval_picker(ui: &mut Ui, id: &str, w: f32, tfs: &mut Vec<String>) -> egui::Response {
    let choices = interval_choices(tfs);
    crate::widgets::combo(id)
        .width(w)
        .truncate()
        .close_on_click_outside()
        .selected_text(tfs.join(", "))
        .show_ui(ui, |ui| {
            for c in &choices {
                let mut on = tfs.contains(c);
                if crate::widgets::checkbox(ui, &mut on, c.as_str()).changed() && (on || tfs.len() > 1) {
                    if on {
                        tfs.push(c.clone());
                    } else {
                        tfs.retain(|x| x != c);
                    }
                    tfs.sort_by_key(|c| interval_len(c));
                }
            }
        })
        .response
}

impl Source {
    /// Its condition as `row` asks for it, or what's missing.
    fn asks(&self, row: &Row) -> Result<Condition, String> {
        let mut c = self.cond.clone();
        match &mut c {
            Condition::Price { op, value } => {
                if !row.value.is_finite() {
                    return Err(nt!("Enter a price.").into());
                }
                (*op, *value) = (row.op, row.value);
            }
            Condition::Line { op, .. } => *op = row.op,
            Condition::Plot { op, value, .. } => {
                (*op, *value) = (row.op, (!row.vs_price).then_some(row.value));
            }
            Condition::Script { .. } => {}
            Condition::Move { dir, pct, bars } => {
                if !(row.pct.is_finite() && row.pct > 0.0) {
                    return Err(nt!("Enter the change in %, more than 0.").into());
                }
                (*dir, *pct) = (row.dir, row.pct);
                *bars = row.bars.round().clamp(1.0, 500.0) as u32;
            }
        }
        Ok(c)
    }
}

/// The Watch menu of a condition. `each`: the price's level and its change in
/// % are two entries, not one.
fn watch_field(ui: &mut Ui, w: f32, row: &mut Row, sources: &[Source], entries: &[(usize, String)], each: bool) {
    let sel = row.sel;
    let icon = |k: usize| match sources[k].cond {
        Condition::Price { .. } | Condition::Move { .. } => ph::CHART_LINE,
        Condition::Line { .. } => ph::LINE_SEGMENT,
        Condition::Plot { .. } | Condition::Script { .. } => ph::FUNCTION,
    };
    let on = |k: usize| k == sel || (!each && sources[sel].group == 0 && sources[k].group == 0);
    let shown = entries.iter().find(|(k, _)| on(*k));
    let shown = shown.map(|(k, l)| format!("{}  {l}", icon(*k))).unwrap_or_default();
    crate::widgets::combo(("alert-source", row.key))
        .width(w)
        .truncate()
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (k, label) in entries {
                let on = on(*k);
                if crate::widgets::option(ui, on, format!("{}  {label}", icon(*k))).clicked() && !on {
                    row.sel = *k;
                }
            }
        });
}

/// When a condition is true: crossing, greater than…, or which way it moves.
/// `line`: with "Price" before it, for a row that doesn't say what crosses.
fn op_field(ui: &mut Ui, w: f32, row: &mut Row, moving: bool, line: bool) {
    let shown = match (moving, line) {
        (true, _) => tr(row.dir.name()).to_string(),
        (_, true) => trf!("Price {}", tr(row.op.name()).to_lowercase()),
        _ => tr(row.op.name()).to_string(),
    };
    crate::widgets::combo(("alert-op", row.key))
        .width(w)
        .truncate()
        .selected_text(shown)
        .show_ui(ui, |ui| {
            if moving {
                for d in Dir::ALL {
                    crate::widgets::option_value(ui, &mut row.dir, d, tr(d.name()));
                }
            } else {
                for o in Op::ALL {
                    crate::widgets::option_value(ui, &mut row.op, o, tr(o.name()));
                }
            }
        });
}

/// What a condition is compared with; whether its unit was clicked (`unit`,
/// a button with `switch`).
fn value_field(ui: &mut Ui, t: &Theme, w: f32, row: &mut Row, src: &Condition, unit: &str, switch: bool) -> bool {
    let value_text = row.value_text.get_or_insert_with(|| grouped_text(row.value));
    let pct_text = row.pct_text.get_or_insert_with(|| number_text(row.pct));
    let typed = |text: &str, to: &mut f64| {
        if let Ok(v) = text.trim().replace(',', "").parse::<f64>() {
            *to = v;
        }
    };
    let mut switched = false;
    ui.push_id(("alert-value", row.key), |ui| match src {
        Condition::Move { .. } => {
            let (r, b) = suffixed_field(ui, t, pct_text, "5", w, unit, switch);
            switched = b.is_some_and(|b| b.clicked());
            if r.changed() {
                let text = pct_text.trim().trim_end_matches('%').replace(',', ".");
                row.pct = text.parse::<f64>().unwrap_or(f64::NAN);
            }
        }
        // A study's plot against the price or a number: one box, "Price" (a
        // menu) or the number (its caret, the menu).
        Condition::Plot { .. } => {
            let pick = |ui: &mut Ui, vs: &mut bool| {
                crate::widgets::option_value(ui, vs, true, tr("Price"));
                crate::widgets::option_value(ui, vs, false, tr("A value"));
            };
            let vs_price = &mut row.vs_price;
            if *vs_price {
                crate::widgets::combo(("alert-vs", row.key))
                    .width(w)
                    .selected_text(tr("Price"))
                    .show_ui(ui, |ui| pick(ui, vs_price));
                return;
            }
            let (r, b) = suffixed_field(ui, t, value_text, "0", w, "", true);
            if let Some(b) = b {
                egui::Popup::menu(&b)
                    .align(egui::RectAlign::BOTTOM_END)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        ui.set_min_width(w * 0.5);
                        pick(ui, vs_price);
                    });
            }
            if r.changed() {
                typed(value_text, &mut row.value);
            }
        }
        _ => {
            let (r, b) = suffixed_field(ui, t, value_text, tr("Price"), w, unit, switch);
            switched = b.is_some_and(|b| b.clicked());
            if r.changed() {
                typed(value_text, &mut row.value);
            }
        }
    });
    switched
}

/// One of several conditions: what's watched, when it's, the value, and an ×
/// (whether that was clicked). What has no value leaves its room to the rest.
fn condition_row(
    ui: &mut Ui,
    t: &Theme,
    row: &mut Row,
    sources: &[Source],
    entries: &[(usize, String)],
    full: f32,
) -> bool {
    let (gap, x) = (8.0, 28.0);
    let each = ((full - x - gap * 3.0) / 3.0).floor();
    let mut gone = false;
    // Each field in its own room: a long name is cut, not the row widened,
    // and all of them stand on one line.
    let cell = |ui: &mut Ui, w: f32, add: &mut dyn FnMut(&mut Ui)| {
        let h = ui.spacing().interact_size.y;
        let (rect, _) = ui.allocate_exact_size(vec2(w, h), egui::Sense::hover());
        let layout = egui::Layout::top_down(egui::Align::Min);
        add(&mut ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout)));
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let src = sources[row.sel].cond.clone();
        match &src {
            Condition::Script { .. } => {
                let w = each * 3.0 + gap * 2.0;
                cell(ui, w, &mut |ui| watch_field(ui, w, row, sources, entries, true));
            }
            Condition::Line { .. } => {
                let w = each * 2.0 + gap;
                cell(ui, each, &mut |ui| watch_field(ui, each, row, sources, entries, true));
                cell(ui, w, &mut |ui| op_field(ui, w, row, false, true));
            }
            _ => {
                let moving = matches!(src, Condition::Move { .. });
                let unit = if moving { "%" } else { "" };
                cell(ui, each, &mut |ui| watch_field(ui, each, row, sources, entries, true));
                cell(ui, each, &mut |ui| op_field(ui, each, row, moving, false));
                cell(ui, each, &mut |ui| {
                    value_field(ui, t, each, row, &src, unit, false);
                });
            }
        }
        gone = crate::widgets::tool_button(ui, t, ph::X, tr("Remove"), false, x).clicked();
    });
    gone
}

/// "Add condition", a quiet line of text.
fn add_condition(ui: &mut Ui, t: &Theme) -> egui::Response {
    let text = format!("{}  {}", ph::PLUS, tr("Add condition"));
    let g = ui.painter().layout_no_wrap(text, crate::theme::medium(12.5), t.text3);
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 4.0, 24.0), egui::Sense::click());
    let hover = crate::motion::hover(&resp);
    let c = crate::motion::lerp_color(t.text3, t.text, hover);
    let at = egui::pos2(rect.left() + 2.0, rect.center().y - g.size().y / 2.0);
    ui.painter().galley_with_override_text_color(at, g, c);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The interval several conditions share: one of them.
fn interval_menu(ui: &mut Ui, w: f32, tfs: &mut Vec<String>) {
    let mut tf = tfs.first().cloned().unwrap_or_default();
    crate::widgets::combo("alert-one-tf")
        .width(w)
        .truncate()
        .selected_text(tf.as_str())
        .show_ui(ui, |ui| {
            for c in interval_choices(tfs) {
                crate::widgets::option_value(ui, &mut tf, c.clone(), c);
            }
        });
    if tfs.first() != Some(&tf) || tfs.len() > 1 {
        *tfs = vec![tf];
    }
}

impl AlertForm {
    /// The one condition's "When it's" and "Value".
    fn one_condition(&mut self, ui: &mut Ui, app: &App, t: &Theme, listed: bool) {
        use crate::widgets::{pair, stacked};
        let src = self.picked_in(0).clone();
        // The price: a level in its currency (crossing, greater than…) or
        // a change in % over the day (moving up, down). The unit at the
        // value's end switches between them, and When it's follows.
        let at = |f: &dyn Fn(&Condition) -> bool| self.sources.iter().position(|s| s.group == 0 && f(&s.cond));
        let level = at(&|c| matches!(c, Condition::Price { .. })).filter(|_| !listed);
        let moves = at(&|c| matches!(c, Condition::Move { .. }));
        let moving = matches!(src, Condition::Move { .. });
        let (unit, can_switch) = match &src {
            Condition::Move { .. } => ("%".to_string(), level.is_some() && moves.is_some()),
            Condition::Price { .. } => (self.shown_symbol(app).currency, level.is_some() && moves.is_some()),
            _ => (String::new(), false),
        };
        let row = std::cell::RefCell::new(&mut self.rows[0]);
        let mut switched = false;
        let mut op = |ui: &mut Ui, w: f32| op_field(ui, w, &mut row.borrow_mut(), moving, false);
        let mut value = |ui: &mut Ui, w: f32| {
            switched |= value_field(ui, t, w, &mut row.borrow_mut(), &src, &unit, can_switch);
        };
        match &src {
            Condition::Price { .. } | Condition::Move { .. } | Condition::Plot { .. } => {
                pair(ui, t, (tr("When it's"), &mut op), (tr("Value"), &mut value));
            }
            Condition::Line { .. } => {
                let full = ui.available_width();
                stacked(ui, t, tr("When the price is"), full, |ui| op(ui, full));
            }
            Condition::Script { .. } => {}
        }
        if switched && let (Some(l), Some(m)) = (level, moves) {
            self.rows[0].sel = if moving { l } else { m };
        }
    }

    /// An edited alert's condition `k`, on the matching source or one of its
    /// own.
    fn row_of(&mut self, a: &Alert, k: usize) -> Row {
        let cond = a.part(k);
        let mut row = Row::new(k, self.price);
        row.sel = match self.sources.iter().position(|s| same_source(&s.cond, cond)) {
            Some(at) => at,
            None => {
                self.sources.push(Source {
                    group: self.groups.len(),
                    item: String::new(),
                    cond: cond.clone(),
                    anywhere: a.list.is_some(),
                    spec: None,
                });
                self.groups.push(trl(&cond.summary()).into_owned());
                self.sources.len() - 1
            }
        };
        if cond.on_study() {
            self.sources[row.sel].spec = a.spec(k).cloned();
        }
        match cond {
            Condition::Price { op, value } => (row.op, row.value) = (*op, *value),
            Condition::Line { op, .. } => row.op = *op,
            Condition::Plot { op, value, .. } => {
                row.op = *op;
                row.vs_price = value.is_none();
                row.value = value.unwrap_or(self.price);
            }
            Condition::Script { .. } => {}
            Condition::Move { dir, pct, bars } => (row.dir, row.pct, row.bars) = (*dir, *pct, *bars as f64),
        }
        row
    }

    /// Whether another condition can go with those there: one symbol and one
    /// interval for all, so not on a watchlist or an alert per interval.
    fn takes_more(&self) -> bool {
        let one = self.list.is_none() && !(self.picks_interval() && self.tfs.len() > 1);
        self.rows.len() < MAX_CONDITIONS && (self.rows.len() > 1 || one)
    }

    /// One more condition: something not watched yet, the price first, then
    /// what's on the chart.
    fn add_row(&mut self) {
        if self.rows.len() == 1 {
            // A change in % was the day's: so it stays.
            if matches!(self.picked_in(0), Condition::Move { .. }) {
                self.tfs = vec![self.move_tf()];
            }
            if !self.freq_picked {
                self.freq_before = Some(self.alert.freq);
                self.alert.freq = Freq::OncePerBarClose;
            }
        }
        let free = |k: &usize| {
            let move_ = matches!(self.sources[*k].cond, Condition::Move { .. });
            !move_ && self.rows.iter().all(|r| r.sel != *k)
        };
        let mut row = Row::new(self.next_key, self.price);
        row.sel = (0..self.sources.len()).find(free).unwrap_or(0);
        self.next_key += 1;
        self.rows.push(row);
    }

    fn remove_row(&mut self, k: usize) {
        self.rows.remove(k);
        if self.rows.len() == 1
            && !self.freq_picked
            && let Some(f) = self.freq_before.take()
        {
            self.alert.freq = f;
        }
    }

    fn picked_in(&self, row: usize) -> &Condition {
        &self.sources[self.rows[row].sel].cond
    }

    /// The interval a change in % alone counts on: the day's, as the
    /// watchlist's. An alert made before with its own keeps it.
    fn move_tf(&self) -> String {
        let kept = self.alert.id != 0 && matches!(self.alert.condition, Condition::Move { .. });
        if kept { self.alert.tf.clone() } else { "1D".into() }
    }

    /// A still: `n` conditions, on what the chart has.
    pub(crate) fn still_rows(&mut self, n: usize) {
        let with = |f: &dyn Fn(&Condition) -> bool| self.sources.iter().position(|s| f(&s.cond));
        let line = with(&|c| matches!(c, Condition::Line { .. }));
        let mut plots: Vec<usize> = (0..self.sources.len())
            .filter(|k| matches!(self.sources[*k].cond, Condition::Plot { .. }))
            .collect();
        // The volume last: 55 says nothing of it.
        plots.sort_by_key(|k| matches!(&self.sources[*k].cond, Condition::Plot { study, .. } if study == "Vol"));
        let first = plots.first().copied();
        let picks = match n {
            1 => vec![first],
            _ => vec![line, first, plots.get(1).copied(), Some(0)],
        };
        while self.rows.len() < n.min(MAX_CONDITIONS) {
            self.add_row();
        }
        for (row, sel) in self.rows.iter_mut().zip(picks) {
            row.sel = sel.unwrap_or(row.sel);
            let plot = matches!(self.sources[row.sel].cond, Condition::Plot { .. });
            row.op = if plot { Op::GreaterThan } else { Op::CrossingUp };
            if plot {
                row.value = 55.0;
            }
        }
    }

    /// A still: an indicator's plot on two intervals, against the price
    /// if `price`, else a number.
    pub(crate) fn still_intervals(&mut self, price: bool) {
        self.rows[0].vs_price = price;
        if let Some(k) = self
            .sources
            .iter()
            .position(|s| matches!(s.cond, Condition::Plot { .. }))
        {
            self.rows[0].sel = k;
        }
        self.tfs = vec!["15m".into(), "1h".into()];
    }

    /// A still: a change in %, on the first watchlist if `list`.
    pub(crate) fn still_move(&mut self, list: bool) {
        let moves = |s: &Source| matches!(s.cond, Condition::Move { .. });
        self.rows[0].sel = self.sources.iter().position(moves).unwrap_or(0);
        self.alert.freq = Freq::OncePerBar;
        if list && !self.lists.is_empty() {
            self.list = Some(0);
        }
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) -> Done {
        let editing = self.alert.id != 0;
        if self.news != app.keychain.news {
            self.news = app.keychain.news;
            (self.telegram_ready, self.email_ready) = (app.telegram_ready(), app.email_ready());
            if !editing {
                let off = &mut self.not_set_up;
                settle(self.telegram_ready, &mut self.alert.telegram, &mut off.telegram);
                settle(self.email_ready, &mut self.alert.email, &mut off.email);
            }
        }
        let mut done = Done::Keep;
        let title = if editing { tr("Edit alert") } else { tr("Create alert") };
        // Room for the buttons; the form scrolls on short windows.
        let max_h = (ui.ctx().content_rect().height() - 210.0).max(200.0);
        let close = frame_icon(ui, t, Some(ph::ALARM), title, 520.0, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height(max_h)
                .show(ui, |ui| self.form(ui, app, t));
            self.buttons(ui, app, editing, &mut done);
        });
        if close {
            done = Done::Close;
        }
        done
    }

    /// The symbol shown with its logo: the chart's, or the edited alert's.
    fn shown_symbol(&self, app: &App) -> opentern_core::Symbol {
        if self.symbol == app.chart.symbol.id {
            app.chart.symbol.clone()
        } else {
            self.alert
                .sym
                .clone()
                .filter(|s| s.id == self.symbol)
                .unwrap_or_else(|| opentern_core::Symbol::bare(&self.symbol))
        }
    }

    /// What the Watch menu offers: the price (its level or its change in
    /// %, picked under "When it's"), then each indicator's plots and
    /// alerts, then each line. Each entry is a source and its label. With
    /// several conditions the price's change in % is one of its own: their
    /// values have no unit to switch by.
    fn watch_entries(&self, listed: bool) -> Vec<(usize, String)> {
        let offered = |k: usize| !listed || self.sources[k].anywhere;
        let mut out = Vec::new();
        for g in 0..self.groups.len() {
            let items: Vec<usize> = (0..self.sources.len())
                .filter(|&k| self.sources[k].group == g && offered(k))
                .collect();
            if g == 0 && self.rows.len() > 1 {
                for &k in &items {
                    let level = matches!(self.sources[k].cond, Condition::Price { .. });
                    out.push((k, if level { tr("Price") } else { tr("Change in %") }.to_string()));
                }
                continue;
            }
            if g == 0 {
                if let Some(&k) = items.first() {
                    out.push((k, tr("Price").to_string()));
                }
                continue;
            }
            for &k in &items {
                let item = &self.sources[k].item;
                let label = if items.len() == 1 || item.is_empty() || *item == self.groups[g] {
                    self.groups[g].clone()
                } else {
                    format!("{} · {item}", self.groups[g])
                };
                out.push((k, label));
            }
        }
        out
    }

    fn form(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) {
        use crate::widgets::{field, field_label, pair, stacked};
        let full = ui.available_width();
        let listed = self.list.is_some();
        let several = self.rows.len() > 1;
        // This symbol or every symbol in a watchlist, and what to watch.
        {
            let sym = self.shown_symbol(app);
            let ticker = sym.ticker().to_string();
            let entries = self.watch_entries(listed);
            // (Several conditions are one symbol's.)
            let lists = if several { &[][..] } else { &self.lists[..] };
            let list = &mut self.list;
            let name = |l: Option<usize>| match l {
                None => ticker.clone(),
                Some(k) => trf!("Every symbol in {}", lists[k].0),
            };
            let mut symbol_half = |ui: &mut Ui, w: f32| {
                // Room on the left for the logo (or a list's icon).
                let r = crate::widgets::combo("alert-symbol")
                    .width(w)
                    .selected_text(format!("       {}", name(*list)))
                    .show_ui(ui, |ui| {
                        crate::widgets::option_value(ui, list, None, name(None));
                        for k in 0..lists.len() {
                            crate::widgets::option_value(ui, list, Some(k), name(Some(k)));
                        }
                    })
                    .response;
                let c = egui::pos2(r.rect.left() + 20.0, r.rect.center().y);
                if list.is_some() {
                    ui.painter().text(
                        c,
                        egui::Align2::CENTER_CENTER,
                        ph::LIST_BULLETS,
                        crate::theme::regular(16.0),
                        t.text2,
                    );
                } else {
                    app.logos.paint(ui.painter(), t, &sym, c, 9.0);
                }
            };
            if several {
                stacked(ui, t, tr("Symbol"), full, |ui| symbol_half(ui, full));
            } else {
                let (row, sources) = (&mut self.rows[0], &self.sources);
                let mut watch_half = |ui: &mut Ui, w: f32| watch_field(ui, w, row, sources, &entries, false);
                pair(ui, t, (tr("Symbol"), &mut symbol_half), (tr("Watch"), &mut watch_half));
            }
            if let Some(k) = self.list
                && self.lists[k].1 > MAX_LIST
            {
                ui.label(
                    egui::RichText::new(trf!("Watches the first {MAX_LIST} symbols."))
                        .color(t.text3)
                        .size(11.5),
                );
            }
        }
        // A watchlist takes only what works on any symbol.
        let listed = self.list.is_some();
        if listed {
            if !self.sources[self.rows[0].sel].anywhere {
                self.rows[0].sel = self.sources.iter().position(|s| s.anywhere).unwrap_or(0);
            }
            if self.alert.freq == Freq::Once {
                self.alert.freq = Freq::OncePerBar;
            }
        }
        ui.add_space(4.0);
        if several {
            field_label(ui, t, tr("When all of these are true"));
            let entries = self.watch_entries(false);
            let mut gone = None;
            for (k, row) in self.rows.iter_mut().enumerate() {
                if condition_row(ui, t, row, &self.sources, &entries, full) {
                    gone = Some(k);
                }
            }
            if let Some(k) = gone {
                self.remove_row(k);
            }
        } else {
            self.one_condition(ui, app, t, listed);
        }
        if self.takes_more() {
            ui.add_space(2.0);
            if add_condition(ui, t).clicked() {
                self.add_row();
            }
        }
        ui.add_space(4.0);
        // A study or a script sees what its interval's bars show: its
        // intervals share the right half with Expires.
        let picks = self.picks_interval();
        let freq = &mut self.alert.freq;
        let (expire, days) = (&mut self.expire, &mut self.expire_days);
        let tfs = &mut self.tfs;
        let several = self.rows.len() > 1;
        let mut interval = |ui: &mut Ui, w: f32| {
            if several {
                interval_menu(ui, w, tfs);
                return;
            }
            let r = interval_picker(ui, "alert-tf", w, tfs);
            app.still_open(ui, &r, "alert-intervals");
        };
        let picked = &mut self.freq_picked;
        let mut trigger = |ui: &mut Ui, w: f32| {
            crate::widgets::combo("alert-freq")
                .width(w)
                .selected_text(tr(freq.name()))
                .show_ui(ui, |ui| {
                    for f in Freq::ALL {
                        // A watchlist alert fires per symbol: never just once.
                        if listed && f == Freq::Once {
                            continue;
                        }
                        *picked |= crate::widgets::option_value(ui, freq, f, tr(f.name())).clicked();
                    }
                });
        };
        let mut expires = |ui: &mut Ui, w: f32| {
            let mut choice = expire.then_some(*days);
            let mut offered: Vec<u32> = EXPIRY_DAYS.to_vec();
            if let Some(d) = choice
                && !offered.contains(&d)
            {
                offered.push(d);
                offered.sort_unstable();
            }
            crate::widgets::combo("alert-expires")
                .width(w)
                .selected_text(expiry_name(choice))
                .show_ui(ui, |ui| {
                    crate::widgets::option_value(ui, &mut choice, None, expiry_name(None));
                    for d in offered {
                        crate::widgets::option_value(ui, &mut choice, Some(d), expiry_name(Some(d)));
                    }
                });
            *expire = choice.is_some();
            if let Some(d) = choice {
                *days = d;
            }
        };
        let mut right: Vec<crate::widgets::Half<'_>> = Vec::new();
        if picks {
            right.push((tr("Interval"), &mut interval));
        }
        right.push((tr("Expires"), &mut expires));
        crate::widgets::halves(ui, t, (tr("Trigger"), &mut trigger), &mut right);
        ui.add_space(10.0);
        if self.extendable(app) {
            let mut on = self.alert.ext.unwrap_or(app.chart.ext);
            if crate::widgets::checkbox(ui, &mut on, tr("Extended trading hours"))
                .tip(tr("Also watch pre-market, after hours and overnight"))
                .changed()
            {
                self.alert.ext = Some(on);
            }
            ui.add_space(10.0);
        }
        ui.add(
            crate::widgets::area(&mut self.alert.message)
                .hint_text(tr("Something to remember"))
                .desired_rows(1)
                .desired_width(full),
        );
        crate::widgets::form_rule(ui, t);
        crate::widgets::field_label(ui, t, tr("Notify me"));
        let webhook_on = self.webhook_on.get_or_insert(!self.alert.webhook.trim().is_empty());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            crate::widgets::chip(ui, t, &mut self.alert.notify, ph::BELL, tr("Notification"));
            crate::widgets::chip(ui, t, &mut self.alert.sound, ph::SPEAKER_HIGH, tr("Sound"));
            crate::widgets::chip(ui, t, webhook_on, ph::WEBHOOKS_LOGO, tr("Webhook"));
            crate::widgets::chip(ui, t, &mut self.alert.telegram, ph::TELEGRAM_LOGO, tr("Telegram"));
            crate::widgets::chip(ui, t, &mut self.alert.email, ph::ENVELOPE_SIMPLE, tr("Email"));
        });
        if !*webhook_on {
            self.alert.webhook.clear();
        } else {
            ui.add_space(4.0);
            stacked(ui, t, tr("Webhook URL"), full, |ui| {
                ui.add(
                    field(&mut self.alert.webhook)
                        .hint_text(tr("https://…"))
                        .desired_width(full),
                );
            });
        }
        let quiet = |ui: &mut Ui, text: &str| {
            ui.label(egui::RichText::new(text).color(t.text3).size(11.5));
        };
        if (self.alert.telegram || self.not_set_up.telegram) && !self.telegram_ready {
            quiet(ui, tr("Set up Telegram in Settings → Notifications."));
        }
        if (self.alert.email || self.not_set_up.email) && !self.email_ready {
            quiet(ui, tr("Set up email in Settings → Notifications."));
        }
        if self.alert.sound {
            // Its own tone and repeat, or Settings' ("Default").
            let defaults = crate::sound::defaults(&app.store);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let gap = 8.0;
                ui.spacing_mut().item_spacing.x = gap;
                let play_w = 36.0;
                let w = ((full - play_w - gap * 2.0) / 2.0).floor();
                let mut tone = self.alert.tone.as_deref().and_then(Tone::from_key);
                let default_tone = trf!("Default ({})", tr(defaults.tone.name()));
                crate::widgets::combo("alert-tone")
                    .width(w)
                    .selected_text(tone.map_or(default_tone.clone(), |x| tr(x.name()).to_string()))
                    .show_ui(ui, |ui| {
                        crate::widgets::option_value(ui, &mut tone, None, default_tone.as_str());
                        for x in Tone::ALL {
                            crate::widgets::option_value(ui, &mut tone, Some(x), tr(x.name()));
                        }
                    });
                let mut repeat = self.alert.repeat.map(Repeat::from_code);
                let default_repeat = trf!("Default ({})", defaults.repeat.label());
                crate::widgets::combo("alert-repeat")
                    .width(w)
                    .selected_text(repeat.map_or(default_repeat.clone(), |r| r.label()))
                    .show_ui(ui, |ui| {
                        crate::widgets::option_value(ui, &mut repeat, None, default_repeat.as_str());
                        for r in Repeat::ALL {
                            crate::widgets::option_value(ui, &mut repeat, Some(r), r.label());
                        }
                    });
                let spec = crate::sound::Spec {
                    tone: tone.unwrap_or(defaults.tone),
                    ..defaults
                };
                if crate::widgets::button(ui, crate::widgets::Kind::Secondary, true, Some(ph::PLAY), "")
                    .tip(tr("Play"))
                    .clicked()
                {
                    crate::sound::preview(spec);
                }
                let new_tone = tone.map(|x| x.key().to_string());
                if new_tone != self.alert.tone && tone.is_some() {
                    crate::sound::preview(spec);
                }
                self.alert.tone = new_tone;
                self.alert.repeat = repeat.map(Repeat::code);
            });
        }
    }

    fn buttons(&mut self, ui: &mut Ui, app: &mut App, editing: bool, done: &mut Done) {
        let t = app.t();
        if !self.error.is_empty() {
            ui.add_space(8.0);
            ui.label(egui::RichText::new(trm(&self.error)).color(t.neg));
        }
        footer_rule(ui, &t);
        ui.horizontal(|ui| {
            if editing && crate::widgets::button(ui, crate::widgets::Kind::Danger, true, None, tr("Delete")).clicked() {
                app.delete_alert(self.alert.id);
                *done = Done::Close;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if editing { tr("Save") } else { tr("Create") };
                if crate::widgets::primary(ui, &format!("  {label}  ")).clicked() {
                    match self.build(app) {
                        Ok(a) => {
                            if self.alert.telegram && !self.telegram_ready {
                                self.error = nt!("Set up Telegram in Settings → Notifications first.").into();
                                return;
                            }
                            if self.alert.email && !self.email_ready {
                                self.error = nt!("Set up email in Settings → Notifications first.").into();
                                return;
                            }
                            if !editing {
                                app.remember_notify(&a);
                            }
                            for a in self.per_interval(a) {
                                app.save_alert(a);
                            }
                            *done = Done::Close;
                        }
                        Err(e) => self.error = e,
                    }
                }
                if crate::widgets::secondary(ui, tr("Cancel")).clicked() {
                    *done = Done::Close;
                }
            });
        });
    }

    /// Whether the watched source picks its intervals: a study or a
    /// script the watcher can run on any bars. A Python one runs only on
    /// the chart, so its alert stays on the chart's interval (on another
    /// it would wait for the chart to show it).
    /// Several conditions always have one, shared: a cross stays true for
    /// its candle.
    fn picks_interval(&self) -> bool {
        if self.rows.len() > 1 {
            let mut all = self.rows.iter().map(|r| &self.sources[r.sel]);
            return all.all(|s| s.anywhere || !s.cond.on_study());
        }
        let s = &self.sources[self.rows[0].sel];
        s.anywhere && s.cond.on_study()
    }

    /// A study's or a script's alert, once per picked interval; anything
    /// else is one. An edited alert stays itself on its own interval while
    /// that's still ticked (else on the first), and the others are new.
    fn per_interval(&self, a: Alert) -> Vec<Alert> {
        if a.several() || !self.picks_interval() || !a.condition.on_study() {
            return vec![a];
        }
        let own = self.tfs.iter().position(|tf| *tf == a.tf).unwrap_or(0);
        self.tfs
            .iter()
            .enumerate()
            .map(|(k, tf)| Alert {
                id: if k == own { a.id } else { 0 },
                tf: tf.clone(),
                ..a.clone()
            })
            .collect()
    }

    /// Whether what it watches trades outside regular hours (US stocks).
    fn extendable(&self, app: &App) -> bool {
        use opentern_core::calendar::has_extended_hours;
        match self.list {
            Some(k) => {
                let mut lists = app.watchlists.iter();
                match lists.find(|w| w.name == self.lists[k].0) {
                    Some(w) => w.symbols().iter().any(has_extended_hours),
                    None => crate::watcher::extendable(&self.alert),
                }
            }
            None if self.symbol == app.chart.symbol.id => has_extended_hours(&app.chart.symbol),
            None => crate::watcher::extendable(&self.alert),
        }
    }

    pub(crate) fn build(&self, app: &App) -> Result<Alert, String> {
        let mut a = self.alert.clone();
        match self.list {
            Some(k) => {
                let name = self.lists[k].0.clone();
                // The list's symbols now (kept as they were if it's gone).
                let symbols = match app.watchlists.iter().find(|w| w.name == name) {
                    Some(w) => w.symbols().into_iter().take(MAX_LIST).collect(),
                    None => a.list.as_ref().map(|l| l.symbols.clone()).unwrap_or_default(),
                };
                if symbols.is_empty() {
                    return Err(nt!("That watchlist has no symbols.").into());
                }
                a.list = Some(ListTarget { name, symbols });
                a.symbol = String::new();
                a.sym = None;
            }
            None => {
                a.list = None;
                if a.symbol.is_empty() {
                    a.symbol = self.symbol.clone();
                }
            }
        }
        let mut all = Vec::new();
        for row in &self.rows {
            let source = &self.sources[row.sel];
            all.push((source.asks(row)?, source.spec.clone()));
        }
        a.set_conditions(all);
        if a.several() {
            if self.picks_interval() {
                a.tf = self.tfs[0].clone();
            }
        } else if matches!(a.condition, Condition::Move { .. }) {
            a.tf = self.move_tf();
        }
        let now = now_ms();
        a.expires = self.expire.then(|| match self.kept_expiry {
            Some((at, days)) if days == self.expire_days && at > now => at,
            _ => now + self.expire_days as i64 * 86_400_000,
        });
        if !a.webhook.trim().is_empty() && !a.webhook.trim().starts_with("http") {
            return Err(nt!("The webhook URL should start with https://").into());
        }
        a.active = true;
        Ok(a)
    }
}

#[cfg(test)]
mod tests {
    use crate::dialogs::Modal;
    use crate::drive::Driver;
    use opentern_engine::alerts::Alert;

    /// An indicator is one choice under Watch, its plots a second list.
    #[test]
    fn indicators_group_their_plots() {
        let mut d = Driver::new("alert-groups");
        d.app
            .add_study(opentern_series::builtins::by_id("bb").expect("Bollinger Bands"));
        d.frame(vec![]);
        d.app.open_alert_dialog(None);
        let Some(Modal::Alert(f)) = &d.app.modal else {
            panic!("the alert dialog")
        };
        assert_eq!(f.groups[0], d.app.chart.symbol.ticker(), "the price first");
        let bb = f.groups.iter().position(|g| g == "BB").expect("BB is one choice");
        let plots: Vec<&str> = f
            .sources
            .iter()
            .filter(|s| s.group == bb)
            .map(|s| s.item.as_str())
            .collect();
        assert_eq!(plots.len(), 3, "{plots:?}");
        // The price: a level, or a change in %.
        assert_eq!(f.sources.iter().filter(|s| s.group == 0).count(), 2);
    }

    /// Telegram and email are set up in Settings → Notifications: an
    /// alert can't send to one that isn't, and says where to set it up.
    #[test]
    fn telegram_needs_setting_up_first() {
        let mut d = Driver::new("alert-telegram-setup");
        d.frame(vec![]);
        d.app.open_alert_dialog(None);
        let Some(Modal::Alert(f)) = &mut d.app.modal else {
            panic!("the alert dialog")
        };
        f.telegram_ready = false;
        f.alert.telegram = true;
        // It fades in.
        for _ in 0..30 {
            d.frame(vec![]);
        }
        let texts = d.texts().join("\n");
        assert!(
            texts.contains("Set up Telegram in Settings → Notifications."),
            "{texts}"
        );
        assert!(!texts.contains("Telegram bot token"), "no setup in the dialog: {texts}");
        let before = d.app.alerts.list.len();
        let r = d
            .all_texts()
            .into_iter()
            .find(|(s, _)| s.trim() == "Create")
            .map(|(_, r)| r)
            .expect("Create");
        d.click(r.center());
        for _ in 0..3 {
            d.frame(vec![]);
        }
        assert_eq!(d.app.alerts.list.len(), before, "not created");
        let texts = d.texts().join("\n");
        assert!(
            texts.contains("Set up Telegram in Settings → Notifications first."),
            "{texts}"
        );
    }

    /// The keychain answers once the dialog is open: a Telegram that isn't
    /// set up any more goes off then, and comes back if it is after all.
    #[test]
    fn a_late_answer_settles_telegram() {
        let mut d = Driver::new("alert-late-answer");
        let k = crate::keychain::tests::stand_in(&mut d);
        d.app.store.set_value(crate::alerts::TELEGRAM_CHAT, "1").unwrap();
        d.app.remember_notify(&Alert {
            telegram: true,
            ..Alert::default()
        });
        let form = |d: &Driver| match &d.app.modal {
            Some(Modal::Alert(f)) => (f.telegram_ready, f.alert.telegram, f.not_set_up.telegram),
            _ => panic!("the alert dialog"),
        };
        {
            let _stuck = k.stuck.lock().unwrap();
            d.app.open_alert_dialog(None);
            d.frame(vec![]);
            assert_eq!(form(&d), (true, true, false));
        }
        d.wait(|a| a.keychain.news == 1);
        assert_eq!(form(&d), (false, false, true));
        k.keys
            .lock()
            .unwrap()
            .insert(crate::alerts::TELEGRAM_TOKEN.into(), "made-up".into());
        d.app.look_for_alert_keys();
        d.wait(|a| a.keychain.news == 2);
        assert_eq!(form(&d), (true, true, false));
    }

    /// A new alert starts with the last new one's "Notify me" choices; a
    /// Telegram that isn't set up any more starts off, saying where to set
    /// it up. Editing an alert changes nothing for the next one.
    #[test]
    fn a_new_alert_starts_with_the_last_ones_choices() {
        let mut d = Driver::new("alert-last-choices");
        d.frame(vec![]);
        let create = |d: &mut Driver| {
            for _ in 0..30 {
                d.frame(vec![]);
            }
            let r = d
                .all_texts()
                .into_iter()
                .find(|(s, _)| s.trim() == "Create" || s.trim() == "Save")
                .map(|(_, r)| r)
                .expect("Create");
            d.click(r.center());
            for _ in 0..3 {
                d.frame(vec![]);
            }
        };
        d.app.open_alert_dialog(None);
        let Some(Modal::Alert(f)) = &mut d.app.modal else {
            panic!("the alert dialog")
        };
        assert!(
            f.alert.notify && f.alert.sound && !f.alert.telegram,
            "the defaults at first"
        );
        f.telegram_ready = true;
        f.alert.notify = false;
        f.alert.telegram = true;
        f.alert.tone = Some("chime".into());
        f.alert.webhook = "https://example.invalid/hook".into();
        create(&mut d);
        assert!(d.app.modal.is_none(), "created");
        let made = d.app.alerts.list.last().unwrap().0.clone();
        assert!(made.telegram && !made.notify);

        d.app.open_alert_dialog(None);
        let Some(Modal::Alert(f)) = &mut d.app.modal else {
            panic!("the alert dialog")
        };
        assert!(!f.alert.notify && f.alert.sound);
        assert_eq!(f.alert.tone.as_deref(), Some("chime"));
        assert_eq!(f.alert.webhook, "https://example.invalid/hook");
        if f.telegram_ready {
            assert!(f.alert.telegram);
        } else {
            assert!(!f.alert.telegram && f.not_set_up.telegram, "off: not set up here");
            for _ in 0..30 {
                d.frame(vec![]);
            }
            let texts = d.texts().join("\n");
            assert!(
                texts.contains("Set up Telegram in Settings → Notifications."),
                "{texts}"
            );
        }
        d.app.modal = None;

        // Editing doesn't change what the next one starts with.
        let mut edited = made.clone();
        edited.notify = true;
        edited.webhook.clear();
        d.app.open_alert_dialog(Some(edited));
        create(&mut d);
        d.app.open_alert_dialog(None);
        let Some(Modal::Alert(f)) = &d.app.modal else {
            panic!("the alert dialog")
        };
        assert!(!f.alert.notify && !f.alert.webhook.is_empty());

        // The agent's alerts are told the same way.
        d.app.modal = None;
        let n = d.app.alerts.list.len();
        let symbol = d.app.chart.symbol.id.clone();
        d.app
            .tool_alerts(&serde_json::json!({"action": "create", "symbol": symbol, "value": 1.0}));
        assert_eq!(d.app.alerts.list.len(), n + 1, "the agent's alert");
        let a = &d.app.alerts.list.last().unwrap().0;
        assert!(!a.notify && a.webhook == "https://example.invalid/hook");
    }

    /// Every symbol in a watchlist: only what works on any symbol is
    /// offered (a change in %, indicators), and "Only once" isn't.
    #[test]
    fn a_watchlist_alert_offers_what_works_everywhere() {
        let mut d = Driver::new("alert-list");
        d.app.add_study(opentern_series::builtins::by_id("rsi").expect("RSI"));
        d.frame(vec![]);
        d.app.open_alert_dialog(None);
        let Some(Modal::Alert(f)) = &mut d.app.modal else {
            panic!("the alert dialog")
        };
        assert_eq!(f.list, None, "this symbol first");
        f.list = Some(0);
        for _ in 0..3 {
            d.frame(vec![]);
        }
        let Some(Modal::Alert(mut f)) = d.app.modal.take() else {
            panic!("still open")
        };
        let src = f.sources[f.rows[0].sel].cond.clone();
        assert!(
            matches!(src, opentern_engine::alerts::Condition::Move { .. }),
            "{src:?}"
        );
        assert_eq!(f.alert.freq, opentern_engine::alerts::Freq::OncePerBar);
        assert!(!f.sources[0].anywhere, "a price level is the chart's symbol's");
        assert!(
            f.sources
                .iter()
                .any(|s| s.anywhere && matches!(s.cond, opentern_engine::alerts::Condition::Plot { .. }))
        );
        f.rows[0].pct = 3.0;
        let a = f.build(&d.app).expect("builds");
        let list = a.list.expect("a watchlist alert");
        assert_eq!(list.name, d.app.watchlists[0].name);
        assert_eq!(
            list.symbols.len(),
            d.app.watchlists[0].symbols().len().min(super::MAX_LIST)
        );
        assert!(a.symbol.is_empty());
        assert_eq!(
            a.condition,
            opentern_engine::alerts::Condition::Move {
                dir: opentern_engine::alerts::Dir::Up,
                pct: 3.0,
                bars: 1
            }
        );
        assert_eq!(a.tf, "1D", "the day's change");
        // Back to this symbol: a plain alert again.
        f.list = None;
        let a = f.build(&d.app).expect("builds");
        assert!(a.list.is_none());
        assert_eq!(a.symbol, d.app.chart.symbol.id);
    }

    /// An indicator's Value box picks the price or a number, as a price
    /// alert's picks its unit: "Price" is a menu; the number's caret opens
    /// the same menu to go back.
    #[test]
    fn a_plots_value_is_the_price_or_a_number() {
        use crate::icons::ph;
        let mut d = Driver::new("alert-plot-value");
        d.app.add_study(opentern_series::builtins::by_id("rsi").expect("RSI"));
        d.frame(vec![]);
        d.app.open_alert_dialog(None);
        let Some(Modal::Alert(f)) = &mut d.app.modal else {
            panic!("the alert dialog")
        };
        f.still_intervals(false);
        for _ in 0..30 {
            d.frame(vec![]);
        }
        let vs_price = |d: &Driver| match &d.app.modal {
            Some(Modal::Alert(f)) => f.rows[0].vs_price,
            _ => panic!("the alert dialog"),
        };
        assert!(!vs_price(&d));
        assert!(d.text_rect("Compared with").is_none(), "no row of its own");
        // The number's caret: the rightmost one in When it's row.
        let row = d.text_rect("Crossing").expect("When it's").center().y;
        let caret = d
            .text_rects(ph::CARET_DOWN)
            .into_iter()
            .filter(|r| (r.center().y - row).abs() < 12.0)
            .max_by(|a, b| a.center().x.total_cmp(&b.center().x))
            .expect("the Value box's caret");
        d.click(caret.center());
        d.frame(vec![]);
        let price = *d.text_rects("Price").last().expect("the menu");
        d.click(price.center());
        d.frame(vec![]);
        assert!(vs_price(&d), "back to the price");
        // "Price" is a menu now: pick a number again.
        let shown = d.text_rect("Price").expect("the Value box");
        d.click(shown.center());
        d.frame(vec![]);
        let value = d.text_rect("A value").expect("the menu");
        d.click(value.center());
        d.frame(vec![]);
        assert!(!vs_price(&d), "a number again");
        assert_eq!(d.app.panics, 0);
    }

    /// A study's alert on several intervals is one alert per interval; an
    /// edited one keeps the first. A price level stays one alert.
    #[test]
    fn an_alert_per_picked_interval() {
        use opentern_engine::alerts::Condition;
        let mut d = Driver::new("alert-intervals");
        d.app.add_study(opentern_series::builtins::by_id("rsi").expect("RSI"));
        d.frame(vec![]);
        d.app.open_alert_dialog(None);
        let Some(Modal::Alert(mut f)) = d.app.modal.take() else {
            panic!("the alert dialog")
        };
        assert_eq!(f.tfs, vec![d.app.chart.tf.label()], "the chart's interval first");
        f.rows[0].sel = f
            .sources
            .iter()
            .position(|s| matches!(s.cond, Condition::Plot { .. }))
            .expect("RSI's plot");
        f.tfs = vec!["15m".into(), "1h".into()];
        let a = f.build(&d.app).expect("builds");
        let each = f.per_interval(a.clone());
        assert_eq!(each.iter().map(|a| a.tf.as_str()).collect::<Vec<_>>(), ["15m", "1h"]);
        assert!(each.iter().all(|a| a.id == 0 && a.condition == each[0].condition));
        // Edited: it stays itself on its own interval while that's
        // ticked (a 1h alert given 15m too doesn't move to 15m), else on
        // the first.
        let edited = f.per_interval(Alert {
            id: 7,
            tf: "1h".into(),
            ..a.clone()
        });
        let ids: Vec<_> = edited.iter().map(|a| (a.tf.as_str(), a.id)).collect();
        assert_eq!(ids, [("15m", 0), ("1h", 7)]);
        let edited = f.per_interval(Alert {
            id: 7,
            tf: "4h".into(),
            ..a.clone()
        });
        let ids: Vec<_> = edited.iter().map(|a| (a.tf.as_str(), a.id)).collect();
        assert_eq!(ids, [("15m", 7), ("1h", 0)]);
        // A Python study runs only on the chart: no picker, one alert on
        // the chart's interval.
        f.sources[f.rows[0].sel].anywhere = false;
        assert!(!f.picks_interval());
        assert_eq!(f.per_interval(a.clone()).len(), 1);
        f.sources[f.rows[0].sel].anywhere = true;
        // A price level: one alert, whatever was ticked.
        f.rows[0].sel = 0;
        let a = f.build(&d.app).expect("builds");
        assert_eq!(f.per_interval(a).len(), 1);
    }

    /// Editing an alert keeps when it expires, unless its days are
    /// changed (issue #70).
    #[test]
    fn editing_an_alert_keeps_its_expiry() {
        use crate::alerts::now_ms;
        const DAY: i64 = 86_400_000;
        let mut d = Driver::new("alert-keeps-expiry");
        d.frame(vec![]);
        d.app.open_alert_dialog(None);
        let Some(Modal::Alert(f)) = d.app.modal.take() else {
            panic!("the alert dialog")
        };
        let mut a = f.build(&d.app).expect("builds");
        let at = now_ms() + 7 * DAY - 3_600_000;
        a.expires = Some(at);
        let edit = |d: &mut Driver, a: &opentern_engine::alerts::Alert| {
            d.app.open_alert_dialog(Some(a.clone()));
            let Some(Modal::Alert(f)) = d.app.modal.take() else {
                panic!("the alert dialog")
            };
            f
        };
        // Saved as it was: the same moment, shown as 7 days.
        let f = edit(&mut d, &a);
        assert_eq!(f.expire_days, 7);
        assert_eq!(f.build(&d.app).expect("builds").expires, Some(at));
        // The days changed: from now.
        let mut f = edit(&mut d, &a);
        f.expire_days = 3;
        let got = f.build(&d.app).expect("builds").expires.expect("expires");
        assert!((got - (now_ms() + 3 * DAY)).abs() < 60_000, "{got}");
        // Already expired: a fresh 30 days.
        a.expires = Some(now_ms() - DAY);
        let f = edit(&mut d, &a);
        assert_eq!(f.expire_days, 30);
        let got = f.build(&d.app).expect("builds").expires.expect("expires");
        assert!((got - (now_ms() + 30 * DAY)).abs() < 60_000, "{got}");
    }

    /// The unit at the value's end switches the price between a level in
    /// its currency (Crossing…) and a change in % (Moving up…).
    #[test]
    fn the_unit_switches_level_and_percent() {
        use crate::icons::ph;
        use opentern_engine::alerts::Condition;
        let mut d = Driver::new("alert-unit");
        d.frame(vec![]);
        d.app.open_alert_dialog(None);
        for _ in 0..30 {
            d.frame(vec![]);
        }
        let unit = |d: &mut Driver, u: &str| {
            d.all_texts()
                .into_iter()
                .find(|(s, _)| s.starts_with(u) && s.ends_with(ph::CARET_DOWN))
                .map(|(_, r)| r.center())
                .unwrap_or_else(|| panic!("the unit {u}"))
        };
        let cond = |d: &Driver| match &d.app.modal {
            Some(Modal::Alert(f)) => f.sources[f.rows[0].sel].cond.clone(),
            _ => panic!("the alert dialog"),
        };
        assert!(matches!(cond(&d), Condition::Price { .. }));
        assert!(d.texts().iter().any(|s| s == "Crossing"));
        let currency = d.app.chart.symbol.currency.clone();
        let at = unit(&mut d, &currency);
        d.click(at);
        d.frame(vec![]);
        assert!(matches!(cond(&d), Condition::Move { .. }));
        assert!(d.texts().iter().any(|s| s == "Moving up"), "{:?}", d.texts());
        let at = unit(&mut d, "%");
        d.click(at);
        d.frame(vec![]);
        assert!(matches!(cond(&d), Condition::Price { .. }));
    }

    /// A second condition by clicks: the rows, the trigger that starts on the
    /// close, up to four, and back to one, which looks as before. What's
    /// saved opens again as it was.
    #[test]
    fn conditions_come_and_go_by_clicks() {
        use crate::icons::ph;
        use opentern_engine::alerts::{Condition, Freq, Op};
        let mut d = Driver::new("alert-conditions");
        d.app.add_study(opentern_series::builtins::by_id("rsi").expect("RSI"));
        d.wait(|a| a.last_price(&a.chart.symbol.id).is_some());
        fn form(d: &mut Driver) -> &mut super::AlertForm {
            match &mut d.app.modal {
                Some(Modal::Alert(f)) => f,
                _ => panic!("the alert dialog"),
            }
        }
        let settle = |d: &mut Driver| (0..30).for_each(|_| d.frame(vec![]));
        let add = format!("{}  Add condition", ph::PLUS);
        let press = |d: &mut Driver, text: &str| {
            let r = d.text_rect(text).unwrap_or_else(|| panic!("{text}: {:?}", d.texts()));
            d.click(r.center());
            settle(d);
        };
        const ALL: &str = "When all of these are true";
        d.app.open_alert_dialog(None);
        settle(&mut d);
        assert!(d.text_rect("Watch").is_some() && d.text_rect(ALL).is_none());
        press(&mut d, &add);
        assert!(d.text_rect("Watch").is_none() && d.text_rect(ALL).is_some());
        assert!(d.text_rect("Interval").is_some(), "the one they share");
        assert_eq!(form(&mut d).rows.len(), 2);
        assert_eq!(form(&mut d).alert.freq, Freq::OncePerBarClose);
        assert!(
            matches!(form(&mut d).picked_in(1), Condition::Plot { .. }),
            "not the price twice"
        );
        press(&mut d, &add);
        press(&mut d, &add);
        assert_eq!(form(&mut d).rows.len(), 4);
        assert!(d.text_rect(&add).is_none(), "four at most");
        // The × of the last three, then as before.
        for left in [3, 2, 1] {
            let row = d.text_rect(ALL).expect("rows").center().y;
            let x = (d.text_rects(ph::X).into_iter())
                .filter(|r| r.center().y > row)
                .max_by(|a, b| a.center().y.total_cmp(&b.center().y))
                .expect("a row's ×");
            d.click(x.center());
            settle(&mut d);
            assert_eq!(form(&mut d).rows.len(), left);
        }
        assert!(d.text_rect("Watch").is_some() && d.text_rect(ALL).is_none());
        assert_eq!(form(&mut d).alert.freq, Freq::Once, "as it was");
        // A trigger that was picked stays.
        press(&mut d, "Only once");
        press(&mut d, "Every time");
        press(&mut d, &add);
        assert_eq!(form(&mut d).alert.freq, Freq::EveryTime);
        // The price crossing up, and RSI above 40.
        let f = form(&mut d);
        f.rows[0].op = Op::CrossingUp;
        let rsi = |s: &super::Source| matches!(&s.cond, Condition::Plot { study, .. } if study == "RSI");
        f.rows[1].sel = f.sources.iter().position(rsi).expect("RSI's plot");
        (f.rows[1].op, f.rows[1].value) = (Op::GreaterThan, 40.0);
        let n = d.app.alerts.list.len();
        let create = d.all_texts().into_iter().find(|(s, _)| s.trim() == "Create").unwrap().1;
        d.click(create.center());
        settle(&mut d);
        assert_eq!(d.app.alerts.list.len(), n + 1);
        let made = d.app.alerts.list.last().unwrap().0.clone();
        assert_eq!(made.parts(), 2);
        assert_eq!(made.tf, d.app.chart.tf.label());
        assert!(matches!(made.part(1), Condition::Plot { op: Op::GreaterThan, value: Some(v), .. } if *v == 40.0));
        assert_eq!(made.spec(1).map(|s| s.id.as_str()), Some("rsi"), "to run with no chart");
        assert!(made.spec(0).is_none());
        // Opened again, with RSI gone from the chart, and saved as it is.
        let uid = d.app.chart.studies.last().unwrap().uid;
        d.app.chart.studies.retain(|s| s.uid != uid);
        d.app.open_alert_dialog(Some(made.clone()));
        settle(&mut d);
        assert_eq!(form(&mut d).rows.len(), 2);
        let again = form(&mut d).alert.clone();
        assert_eq!(again, made);
        let Some(Modal::Alert(f)) = d.app.modal.take() else {
            panic!("the alert dialog")
        };
        assert_eq!(f.build(&d.app).unwrap(), made);
        // Only the price, by dropping the other.
        let mut f = f;
        f.remove_row(1);
        let one = f.build(&d.app).unwrap();
        assert!(!one.several() && one.condition == made.condition);
        assert_eq!(d.app.panics, 0);
    }

    /// One symbol and one interval for all: a watchlist's alert and one per
    /// interval keep their one condition. A change in % keeps being the day's.
    #[test]
    fn some_alerts_keep_one_condition() {
        use opentern_engine::alerts::Condition;
        let mut d = Driver::new("alert-one-condition");
        d.app.add_study(opentern_series::builtins::by_id("rsi").expect("RSI"));
        d.frame(vec![]);
        d.app.open_alert_dialog(None);
        let Some(Modal::Alert(mut f)) = d.app.modal.take() else {
            panic!("the alert dialog")
        };
        assert!(f.takes_more());
        f.list = Some(0);
        assert!(!f.takes_more());
        f.list = None;
        f.still_intervals(false);
        assert!(!f.takes_more(), "15m and 1h");
        f.tfs = vec!["1h".into()];
        assert!(f.takes_more());
        f.still_move(false);
        f.add_row();
        assert_eq!(f.tfs, ["1D"]);
        let a = f.build(&d.app).unwrap();
        assert!(matches!(a.condition, Condition::Move { bars: 1, .. }));
        assert_eq!((a.parts(), a.tf.as_str()), (2, "1D"));
        f.tfs = vec!["4h".into()];
        let a = f.build(&d.app).unwrap();
        assert_eq!(a.tf, "4h", "as picked");
        assert_eq!(f.per_interval(a).len(), 1);
    }

    /// Long names are cut to their field: the dialog stays as wide as it is,
    /// and each row stands on one line.
    #[test]
    fn long_names_leave_the_rows_in_line() {
        use crate::icons::ph;
        let mut d = Driver::new("alert-rows-width");
        d.app.add_study(opentern_series::builtins::by_id("rsi").expect("RSI"));
        d.wait(|a| !a.chart.bars.is_empty());
        d.app.add_horizontal_line(100.0);
        let edges = |d: &mut Driver, n: usize| -> (Vec<f32>, f32) {
            d.app.open_alert_dialog(None);
            if let Some(Modal::Alert(f)) = &mut d.app.modal {
                f.still_rows(n);
            }
            (0..30).for_each(|_| d.frame(vec![]));
            let create = d.all_texts().into_iter().find(|(s, _)| s.trim() == "Create").unwrap().1;
            let top = d.text_rect("Symbol").unwrap().center().y;
            let xs = d.text_rects(ph::X).into_iter().filter(|r| r.center().y > top);
            (xs.map(|r| r.center().x).collect(), create.center().x)
        };
        let (_, one) = edges(&mut d, 1);
        let (xs, four) = edges(&mut d, 4);
        assert_eq!(xs.len(), 4);
        assert!(xs.iter().all(|x| (x - xs[0]).abs() < 1.0), "{xs:?}");
        assert!((one - four).abs() < 1.0, "{one} {four}");
        // One row's fields and its × stand level, and the rows close together.
        let mid = |d: &mut Driver, s: &str| d.text_rects(s).last().unwrap().center().y;
        let (when, value) = (mid(&mut d, "Crossing up"), mid(&mut d, "Greater than"));
        let xs: Vec<f32> = d.text_rects(ph::X).iter().map(|r| r.center().y).collect();
        let near = |y: f32| xs.iter().any(|x| (x - y).abs() < 2.0);
        assert!(near(when) && near(value), "{when} {value} {xs:?}");
        assert!((when - value).abs() < 46.0, "{when} {value}");
    }
}
