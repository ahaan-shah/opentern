//! Create / edit an alert: the condition (the price, a study's plot, a
//! script's alert, or a drawn line), how often it fires, when it expires,
//! the message, and where it's sent.

use super::{Done, frame};
use crate::alerts::{TELEGRAM_CHAT, TELEGRAM_TOKEN, line_condition, now_ms};
use crate::app::App;
use crate::i18n::{msg, nt, tr, trf, trl, trm};
use crate::theme::Theme;
use egui::{Ui, vec2};
use opentern_engine::alerts::{Alert, Condition, Dir, Freq, ListTarget, Op};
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
}

/// The most symbols a watchlist alert follows (each is a live data
/// session).
pub const MAX_LIST: usize = 100;

/// The intervals a change in % can be counted on.
const MOVE_INTERVALS: [&str; 8] = ["1m", "5m", "15m", "30m", "1h", "4h", "1D", "1W"];

pub struct AlertForm {
    alert: Alert,
    /// The chart's symbol (what "this symbol" means), and the watchlists
    /// with their symbol counts; `list` picks one of them instead.
    symbol: String,
    lists: Vec<(String, usize)>,
    list: Option<usize>,
    /// A change in %: which way, how much, over how many bars.
    dir: Dir,
    pct: f64,
    pct_text: Option<String>,
    bars: f64,
    /// What's picked first: the symbol's price, each indicator, each line.
    groups: Vec<String>,
    sources: Vec<Source>,
    sel: usize,
    op: Op,
    pub(crate) value: f64,
    /// Plot alerts: compare with the price instead of a value.
    vs_price: bool,
    expire: bool,
    expire_days: u32,
    token: String,
    chat: String,
    has_token: bool,
    /// Email: server, port, login, password (to the keychain), recipient.
    email: [String; 4],
    email_password: String,
    has_password: bool,
    /// The test email's outcome, filled in by its thread.
    email_status: std::sync::Arc<std::sync::Mutex<String>>,
    error: String,
    /// The value as typed (None until the form first shows it).
    value_text: Option<String>,
    /// The webhook chip (None until the form first shows: on when a URL is set).
    webhook_on: Option<bool>,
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
                        title: format!("{} {}", m.short, p.title),
                        op: Op::Crossing,
                        value: None,
                    },
                    anywhere,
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
                });
                groups.push(format!("{} #{}", tr(d.tool.name()), d.id));
            }
        }
        let has_token = opentern_core::secrets::get(TELEGRAM_TOKEN).is_some();
        let chat = self.store.value(TELEGRAM_CHAT).unwrap_or_default();
        let has_password = opentern_core::secrets::get(crate::alerts::EMAIL_PASSWORD).is_some();
        let v = |k: &str| self.store.value(k).unwrap_or_default();
        let email = [
            v(crate::alerts::EMAIL_HOST),
            match v(crate::alerts::EMAIL_PORT) {
                p if p.is_empty() => "587".into(),
                p => p,
            },
            v(crate::alerts::EMAIL_USER),
            v(crate::alerts::EMAIL_TO),
        ];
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
            dir: Dir::Up,
            pct: 5.0,
            pct_text: None,
            bars: 1.0,
            groups,
            sources,
            sel: 0,
            op: Op::Crossing,
            value: price,
            vs_price: false,
            expire: false,
            expire_days: 30,
            token: String::new(),
            chat,
            has_token,
            email,
            email_password: String::new(),
            has_password,
            email_status: Default::default(),
            error: String::new(),
            value_text: None,
            webhook_on: None,
        };
        if let Some(a) = edit {
            // Find the matching source, or add the alert's own.
            let k = form.sources.iter().position(|s| same_source(&s.cond, &a.condition));
            form.sel = match k {
                Some(k) => k,
                None => {
                    form.sources.push(Source {
                        group: form.groups.len(),
                        item: String::new(),
                        cond: a.condition.clone(),
                        anywhere: a.list.is_some(),
                    });
                    form.groups.push(trl(&a.condition.summary()).into_owned());
                    form.sources.len() - 1
                }
            };
            match &a.condition {
                Condition::Price { op, value } => {
                    form.op = *op;
                    form.value = *value;
                }
                Condition::Line { op, .. } => form.op = *op,
                Condition::Plot { op, value, .. } => {
                    form.op = *op;
                    form.vs_price = value.is_none();
                    form.value = value.unwrap_or(price);
                }
                Condition::Script { .. } => {}
                Condition::Move { dir, pct, bars } => {
                    form.dir = *dir;
                    form.pct = *pct;
                    form.bars = *bars as f64;
                }
            }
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
            form.alert = a;
        }
        self.modal = Some(super::Modal::Alert(Box::new(form)));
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

/// A price as typed: no trailing zeros ("164.595", "68270.49").
fn number_text(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let s = format!("{v:.8}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

impl AlertForm {
    /// A still: a change in %, on the first watchlist if `list`.
    pub(crate) fn still_move(&mut self, list: bool) {
        self.sel = self
            .sources
            .iter()
            .position(|s| matches!(s.cond, Condition::Move { .. }))
            .unwrap_or(0);
        self.alert.freq = Freq::OncePerBar;
        if list && !self.lists.is_empty() {
            self.list = Some(0);
        }
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) -> Done {
        let editing = self.alert.id != 0;
        let mut done = Done::Keep;
        let title = if editing { tr("Edit alert") } else { tr("Create alert") };
        // Room for the buttons; the form scrolls on short windows.
        let max_h = (ui.ctx().content_rect().height() - 190.0).max(200.0);
        let close = frame(ui, t, title, 500.0, |ui| {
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

    fn form(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) {
        {
            use crate::widgets::{field, pair, stacked};
            let full = ui.available_width();
            // This symbol, or every symbol in a watchlist.
            if !self.lists.is_empty() {
                let ticker = self.symbol.rsplit(':').next().unwrap_or(&self.symbol).to_string();
                let name = |l: Option<usize>, lists: &[(String, usize)]| match l {
                    None => ticker.clone(),
                    Some(k) => trf!("Every symbol in {}", lists[k].0),
                };
                stacked(ui, t, tr("Symbol"), full, |ui| {
                    crate::widgets::combo("alert-symbol")
                        .width(full)
                        .selected_text(name(self.list, &self.lists))
                        .show_ui(ui, |ui| {
                            crate::widgets::option_value(ui, &mut self.list, None, name(None, &self.lists));
                            for k in 0..self.lists.len() {
                                crate::widgets::option_value(ui, &mut self.list, Some(k), name(Some(k), &self.lists));
                            }
                        });
                    if let Some(k) = self.list
                        && self.lists[k].1 > MAX_LIST
                    {
                        ui.label(
                            egui::RichText::new(trf!("Watches the first {MAX_LIST} symbols."))
                                .color(t.text3)
                                .size(11.5),
                        );
                    }
                });
                // A watchlist takes only what works on any symbol.
                if self.list.is_some() {
                    if !self.sources[self.sel].anywhere {
                        self.sel = self.sources.iter().position(|s| s.anywhere).unwrap_or(0);
                    }
                    if self.alert.freq == Freq::Once {
                        self.alert.freq = Freq::OncePerBar;
                    }
                }
            }
            let listed = self.list.is_some();
            let has_lists = !self.lists.is_empty();
            // The price, an indicator or a line; then, for an indicator,
            // which of its plots or alerts.
            stacked(ui, t, tr("Watch"), full, |ui| {
                let (groups, sources) = (&self.groups, &self.sources);
                let offered = |k: &usize| !listed || sources[*k].anywhere;
                // The symbol is picked above: the first group is its price.
                let label = |g: usize| match g {
                    0 if has_lists => tr("Price").to_string(),
                    g => groups[g].clone(),
                };
                let mut group = sources[self.sel].group;
                crate::widgets::combo("alert-source")
                    .width(full)
                    .selected_text(label(group))
                    .show_ui(ui, |ui| {
                        for k in 0..groups.len() {
                            if (0..sources.len()).any(|i| sources[i].group == k && offered(&i)) {
                                crate::widgets::option_value(ui, &mut group, k, label(k));
                            }
                        }
                    });
                if group != sources[self.sel].group {
                    self.sel = (0..sources.len())
                        .find(|k| sources[*k].group == group && offered(k))
                        .unwrap_or(0);
                }
                let items: Vec<usize> = (0..sources.len())
                    .filter(|k| sources[*k].group == group && offered(k))
                    .collect();
                if items.len() > 1 {
                    ui.add_space(6.0);
                    crate::widgets::combo("alert-item")
                        .width(full)
                        .selected_text(sources[self.sel].item.as_str())
                        .show_ui(ui, |ui| {
                            for k in items {
                                crate::widgets::option_value(ui, &mut self.sel, k, sources[k].item.as_str());
                            }
                        });
                }
            });
            let src = self.sources[self.sel].cond.clone();
            let value_text = self.value_text.get_or_insert_with(|| number_text(self.value));
            let value = &mut self.value;
            let mut value_field = |ui: &mut Ui, w: f32| {
                let r = ui.add(field(value_text).desired_width(w).hint_text(tr("Price")));
                if r.changed()
                    && let Ok(v) = value_text.trim().replace(',', "").parse::<f64>()
                {
                    *value = v;
                }
            };
            let op = &mut self.op;
            let mut op_field = |ui: &mut Ui, w: f32| {
                crate::widgets::combo("alert-op")
                    .width(w)
                    .selected_text(tr(op.name()))
                    .show_ui(ui, |ui| {
                        for o in Op::ALL {
                            crate::widgets::option_value(ui, op, o, tr(o.name()));
                        }
                    });
            };
            match &src {
                Condition::Price { .. } => {
                    pair(ui, t, (tr("When it's"), &mut op_field), (tr("Value"), &mut value_field))
                }
                Condition::Plot { .. } => {
                    pair(
                        ui,
                        t,
                        (tr("When it's"), &mut op_field),
                        (tr("Compared with"), &mut |ui: &mut Ui, _w: f32| {
                            ui.horizontal(|ui| {
                                ui.set_min_height(32.0);
                                crate::widgets::radio(ui, &mut self.vs_price, true, tr("Price"));
                                crate::widgets::radio(ui, &mut self.vs_price, false, tr("A value"));
                            });
                        }),
                    );
                    if !self.vs_price {
                        stacked(ui, t, tr("Value"), full, |ui| value_field(ui, full));
                    }
                }
                Condition::Line { .. } => {
                    stacked(ui, t, tr("When the price is"), full, |ui| op_field(ui, full));
                }
                Condition::Script { .. } => {}
                Condition::Move { .. } => {
                    let dir = &mut self.dir;
                    let pct_text = self.pct_text.get_or_insert_with(|| number_text(self.pct));
                    let pct = &mut self.pct;
                    pair(
                        ui,
                        t,
                        (tr("When it's"), &mut |ui: &mut Ui, w: f32| {
                            crate::widgets::combo("alert-dir")
                                .width(w)
                                .selected_text(tr(dir.name()))
                                .show_ui(ui, |ui| {
                                    for d in Dir::ALL {
                                        crate::widgets::option_value(ui, dir, d, tr(d.name()));
                                    }
                                });
                        }),
                        (tr("By %"), &mut |ui: &mut Ui, w: f32| {
                            let r = ui.add(field(pct_text).desired_width(w).hint_text("5"));
                            if r.changed() {
                                *pct = pct_text
                                    .trim()
                                    .trim_end_matches('%')
                                    .replace(',', ".")
                                    .parse::<f64>()
                                    .unwrap_or(f64::NAN);
                            }
                        }),
                    );
                    let bars = &mut self.bars;
                    let tf = &mut self.alert.tf;
                    pair(
                        ui,
                        t,
                        (tr("Within (bars)"), &mut |ui: &mut Ui, _w: f32| {
                            crate::widgets::number(ui, egui::Id::new("alert-bars"), bars, 1.0, 1.0, 500.0, 0);
                        }),
                        (tr("Of"), &mut |ui: &mut Ui, w: f32| {
                            let mut choices: Vec<String> = MOVE_INTERVALS.iter().map(|s| s.to_string()).collect();
                            if !choices.contains(tf) {
                                choices.insert(0, tf.clone());
                            }
                            crate::widgets::combo("alert-move-tf")
                                .width(w)
                                .selected_text(tf.as_str())
                                .show_ui(ui, |ui| {
                                    for c in choices {
                                        crate::widgets::option_value(ui, tf, c.clone(), c.as_str());
                                    }
                                });
                        }),
                    );
                }
            }
            let freq = &mut self.alert.freq;
            let (expire, days) = (&mut self.expire, &mut self.expire_days);
            pair(
                ui,
                t,
                (tr("Trigger"), &mut |ui: &mut Ui, w: f32| {
                    crate::widgets::combo("alert-freq")
                        .width(w)
                        .selected_text(tr(freq.name()))
                        .show_ui(ui, |ui| {
                            for f in Freq::ALL {
                                // A watchlist alert fires per symbol: never just once.
                                if listed && f == Freq::Once {
                                    continue;
                                }
                                crate::widgets::option_value(ui, freq, f, tr(f.name()));
                            }
                        });
                }),
                (tr("Expires"), &mut |ui: &mut Ui, _w: f32| {
                    ui.horizontal(|ui| {
                        ui.set_min_height(32.0);
                        crate::widgets::checkbox(ui, expire, if *expire { tr("After") } else { tr("Never") });
                        if *expire {
                            ui.add_sized([96.0, 32.0], egui::DragValue::new(days).range(1..=365).suffix(" days"));
                        }
                    });
                }),
            );
            crate::widgets::form_rule(ui, t);
            stacked(ui, t, tr("Message"), full, |ui| {
                ui.add(
                    crate::widgets::area(&mut self.alert.message)
                        .hint_text(tr("Something to remember"))
                        .desired_rows(2)
                        .desired_width(full),
                );
            });
            crate::widgets::form_rule(ui, t);
            crate::widgets::field_label(ui, t, tr("Notify me"));
            let webhook_on = self.webhook_on.get_or_insert(!self.alert.webhook.trim().is_empty());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                use crate::icons::ph;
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
            if self.alert.telegram {
                stacked(ui, t, tr("Telegram bot token"), full, |ui| {
                    let hint = if self.has_token {
                        tr("Saved in your keychain (paste to replace)")
                    } else {
                        tr("From @BotFather")
                    };
                    ui.add(
                        crate::widgets::field(&mut self.token)
                            .password(true)
                            .hint_text(hint)
                            .desired_width(full),
                    );
                });
                stacked(ui, t, tr("Telegram chat id"), full, |ui| {
                    ui.add(
                        crate::widgets::field(&mut self.chat)
                            .hint_text(tr("Your chat id (e.g. from @userinfobot)"))
                            .desired_width(full),
                    );
                });
            }
            if self.alert.email {
                let hints = [
                    (tr("SMTP server"), "smtp.gmail.com"),
                    (tr("Port"), "587"),
                    (tr("Your address"), "you@example.com"),
                    (tr("Send to"), "you@example.com"),
                ];
                for (k, (label, hint)) in hints.iter().enumerate() {
                    stacked(ui, t, label, full, |ui| {
                        ui.add(
                            crate::widgets::field(&mut self.email[k])
                                .hint_text(*hint)
                                .desired_width(full),
                        );
                    });
                }
                stacked(ui, t, tr("Password"), full, |ui| {
                    let hint = if self.has_password {
                        tr("Saved in your keychain (paste to replace)")
                    } else {
                        tr("An app password, not your login")
                    };
                    ui.add(
                        crate::widgets::field(&mut self.email_password)
                            .password(true)
                            .hint_text(hint)
                            .desired_width(full),
                    );
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if crate::widgets::secondary(ui, tr("Send a test email")).clicked() {
                        let status = self.email_status.clone();
                        let set = move |s: String| {
                            if let Ok(mut m) = status.lock() {
                                *m = s;
                            }
                        };
                        match self.save_email(app) {
                            Ok(()) => match (
                                app.email_to(),
                                opentern_core::secrets::get(crate::alerts::EMAIL_PASSWORD),
                            ) {
                                (Some(to), Some(pw)) => {
                                    set(nt!("Sending…").into());
                                    let ctx = ui.ctx().clone();
                                    let _ = std::thread::Builder::new().name("test-email".into()).spawn(move || {
                                        let r =
                                            crate::alerts::send_email(&to, &pw, "Opentern test", "Email alerts work.");
                                        set(match r {
                                            Ok(()) => nt!("Sent. Check your inbox.").into(),
                                            Err(e) => e.replace(&pw, "…"),
                                        });
                                        ctx.request_repaint();
                                    });
                                }
                                _ => set(nt!("Fill in every field first.").into()),
                            },
                            Err(e) => set(e),
                        }
                    }
                    let status = self.email_status.lock().map(|s| s.clone()).unwrap_or_default();
                    if !status.is_empty() {
                        ui.label(egui::RichText::new(trm(&status)).color(t.text3).size(11.5));
                    }
                });
                ui.label(
                    egui::RichText::new(
                        tr("Gmail, Outlook and most providers need an app password: make one in your account's security settings."),
                    )
                    .color(t.text3)
                    .size(11.5),
                );
            }
        }
    }

    fn buttons(&mut self, ui: &mut Ui, app: &mut App, editing: bool, done: &mut Done) {
        let t = app.t();
        let src = self.sources[self.sel].cond.clone();
        {
            if !self.error.is_empty() {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(trm(&self.error)).color(t.neg));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if editing
                    && crate::widgets::button(ui, crate::widgets::Kind::Danger, true, None, tr("Delete")).clicked()
                {
                    app.delete_alert(self.alert.id);
                    *done = Done::Close;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if editing { tr("Save") } else { tr("Create") };
                    if crate::widgets::primary(ui, &format!("  {label}  ")).clicked() {
                        match self.build(&src, app) {
                            Ok(a) => {
                                if self.alert.telegram
                                    && let Err(e) = self.save_telegram(app)
                                {
                                    self.error = e;
                                    return;
                                }
                                if self.alert.email
                                    && let Err(e) = self.save_email(app)
                                {
                                    self.error = e;
                                    return;
                                }
                                app.save_alert(a);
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
    }

    fn build(&self, src: &Condition, app: &App) -> Result<Alert, String> {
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
        a.condition = match src.clone() {
            Condition::Price { .. } => {
                if !(self.value.is_finite()) {
                    return Err(nt!("Enter a price.").into());
                }
                Condition::Price {
                    op: self.op,
                    value: self.value,
                }
            }
            Condition::Line {
                t1,
                p1,
                t2,
                p2,
                extend,
                drawing,
                ..
            } => Condition::Line {
                op: self.op,
                t1,
                p1,
                t2,
                p2,
                extend,
                drawing,
            },
            Condition::Plot {
                uid,
                study,
                plot,
                title,
                ..
            } => Condition::Plot {
                uid,
                study,
                plot,
                title,
                op: self.op,
                value: (!self.vs_price).then_some(self.value),
            },
            s @ Condition::Script { .. } => s,
            Condition::Move { .. } => {
                if !(self.pct.is_finite() && self.pct > 0.0) {
                    return Err(nt!("Enter the change in %, more than 0.").into());
                }
                Condition::Move {
                    dir: self.dir,
                    pct: self.pct,
                    bars: self.bars.round().clamp(1.0, 500.0) as u32,
                }
            }
        };
        a.expires = self.expire.then(|| now_ms() + self.expire_days as i64 * 86_400_000);
        if !a.webhook.trim().is_empty() && !a.webhook.trim().starts_with("http") {
            return Err(nt!("The webhook URL should start with https://").into());
        }
        a.active = true;
        Ok(a)
    }

    /// Keeps the SMTP password in the OS keychain, the rest in settings.
    fn save_email(&mut self, app: &mut App) -> Result<(), String> {
        let [host, port, user, to] = self.email.clone().map(|s| s.trim().to_string());
        if host.is_empty() || user.is_empty() || to.is_empty() {
            return Err(nt!("Fill in the SMTP server, your address and where to send, or turn email off.").into());
        }
        if port.parse::<u16>().is_err() {
            return Err(nt!("The port should be a number, usually 587 or 465.").into());
        }
        let pw = self.email_password.trim();
        if !pw.is_empty() {
            opentern_core::secrets::set(crate::alerts::EMAIL_PASSWORD, pw)
                .map_err(|e| msg!("Couldn't save the password in your keychain: {e}"))?;
            self.has_password = true;
            self.email_password.clear();
        } else if !self.has_password {
            return Err(nt!("Paste the email password (an app password), or turn email off.").into());
        }
        for (k, v) in [
            (crate::alerts::EMAIL_HOST, host),
            (crate::alerts::EMAIL_PORT, port),
            (crate::alerts::EMAIL_USER, user),
            (crate::alerts::EMAIL_TO, to),
        ] {
            app.store
                .set_value(k, &v)
                .map_err(|e| msg!("Couldn't save the email settings: {e}"))?;
        }
        Ok(())
    }

    /// Keeps the bot token in the OS keychain and the chat id in settings.
    fn save_telegram(&mut self, app: &mut App) -> Result<(), String> {
        let token = self.token.trim();
        if !token.is_empty() {
            opentern_core::secrets::set(TELEGRAM_TOKEN, token)
                .map_err(|e| msg!("Couldn't save the token in your keychain: {e}"))?;
            self.has_token = true;
            self.token.clear();
        } else if !self.has_token {
            return Err(nt!("Paste your Telegram bot token, or turn Telegram off.").into());
        }
        if self.chat.trim().is_empty() {
            return Err(nt!("Enter the Telegram chat id to send alerts to.").into());
        }
        app.store
            .set_value(TELEGRAM_CHAT, self.chat.trim())
            .map_err(|e| msg!("Couldn't save the chat id: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use crate::dialogs::Modal;
    use crate::drive::Driver;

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
        let src = f.sources[f.sel].cond.clone();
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
        f.pct = 3.0;
        f.bars = 2.0;
        let a = f.build(&src, &d.app).expect("builds");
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
                bars: 2
            }
        );
        // Back to this symbol: a plain alert again.
        f.list = None;
        let a = f.build(&src, &d.app).expect("builds");
        assert!(a.list.is_none());
        assert_eq!(a.symbol, d.app.chart.symbol.id);
    }
}
