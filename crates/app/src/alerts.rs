//! Alerts in the app: evaluated as prices arrive (whether or not the
//! symbol is on the chart, for price alerts), fired into the Alerts log, a
//! toast, and the channels the alert asks for. Desktop notifications,
//! webhooks, Telegram and email are sent from a background thread, so a
//! slow network never stalls a frame, and each says back whether it worked
//! (a failure shows on the alert's row, issue #44). The sound is
//! Opentern's own (`sound.rs`), apart from the notification. The Telegram
//! bot token and the email password live in the OS keychain; the rest in
//! settings (Settings → Notifications).

use crate::app::App;
use crate::chart::draw::Tool;
use crate::i18n::{msg, nt, tr, trc, trf, trm};
use crate::saving::Unsaved;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crossbeam_channel::{Receiver, Sender, unbounded};
use egui::{Align, Align2, CornerRadius, Layout, Sense, Ui, pos2, vec2};
use opentern_core::Timeframe;
use opentern_engine::alerts::{Alert, BETWEEN, Closed, Condition, Failure, Freq, Seen, Sight, Watch};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const TELEGRAM_TOKEN: &str = "telegram-bot-token";
pub const TELEGRAM_CHAT: &str = "telegram_chat_id";
/// Email: the SMTP password in the keychain; server, port, login and
/// recipient in settings.
pub const EMAIL_PASSWORD: &str = "email-smtp-password";
pub const EMAIL_HOST: &str = "email_smtp_host";
pub const EMAIL_PORT: &str = "email_smtp_port";
pub const EMAIL_USER: &str = "email_smtp_user";
pub const EMAIL_TO: &str = "email_to";

/// Where an alert's email goes.
#[derive(Clone, Debug)]
pub struct EmailTo {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub to: String,
}

/// Sends one email over SMTP (STARTTLS on 587 and others, TLS on 465).
pub fn send_email(e: &EmailTo, password: &str, subject: &str, body: &str) -> Result<(), String> {
    use lettre::message::header::ContentType;
    use lettre::transport::smtp::authentication::Credentials;
    use lettre::transport::smtp::client::{Tls, TlsParameters};
    use lettre::{Message, SmtpTransport, Transport};
    let from = e
        .user
        .parse()
        .map_err(|_| msg!("\"{}\" isn't an email address.", e.user))?;
    let to = e.to.parse().map_err(|_| msg!("\"{}\" isn't an email address.", e.to))?;
    let msg = Message::builder()
        .from(from)
        .to(to)
        .subject(subject)
        .header(ContentType::TEXT_PLAIN)
        .body(body.to_string())
        .map_err(|err| err.to_string())?;
    // Encrypted or not at all, and the certificate is always the server's own.
    let tls = TlsParameters::new(e.host.clone()).map_err(|err| msg!("Couldn't reach {}: {err}", e.host))?;
    let tls = if e.port == 465 {
        Tls::Wrapper(tls)
    } else {
        Tls::Required(tls)
    };
    let limit = std::time::Duration::from_secs(20);
    // lettre knows no proxies and always connects by itself.
    let direct = (e.host.clone(), e.port);
    let (host, port) = match opentern_core::net::route() {
        opentern_core::net::Route::Direct => direct,
        opentern_core::net::Route::Proxy(_) => match opentern_core::net::forward(&e.host, e.port, limit) {
            Ok(port) => ("127.0.0.1".to_string(), port),
            // The computer's own proxy is often for web pages only and
            // refuses mail. One typed in Settings is never gone around.
            Err(_) if opentern_core::net::typed().is_none() => direct,
            Err(err) => return Err(msg!("Couldn't reach {}: {err}", e.host)),
        },
    };
    let mailer = SmtpTransport::builder_dangerous(host)
        .port(port)
        .tls(tls)
        .credentials(Credentials::new(e.user.clone(), password.to_string()))
        .timeout(Some(limit))
        .build();
    mailer.send(&msg).map(|_| ()).map_err(|err| err.to_string())
}

/// One fired alert, as kept in the log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fired {
    pub alert_id: i64,
    pub name: String,
    pub symbol: String,
    pub time: i64,
    pub message: String,
}

/// What the delivery thread sends.
pub struct Delivery {
    pub alert_id: i64,
    pub title: String,
    pub body: String,
    pub notify: bool,
    /// The alert's sound, when it has Sound on.
    pub sound: Option<crate::sound::Spec>,
    /// Sent by the background helper: Opentern's window is closed.
    pub away: bool,
    pub webhook: String,
    pub telegram: bool,
    pub telegram_chat: Option<String>,
    /// The Telegram message, in Telegram's HTML ([`telegram_text`]).
    pub telegram_text: String,
    pub email_on: bool,
    pub email: Option<EmailTo>,
}

/// How one way of telling the person went.
pub struct Report {
    pub alert_id: i64,
    /// "Notification", "Sound", "Webhook", "Telegram" or "Email".
    pub channel: &'static str,
    /// Short and plain, with no URL, token or password in it.
    pub error: Option<String>,
}

/// An alert that fired: its place in the list, a script's message (else
/// empty), for a watchlist alert the symbol it fired on, and what the candle
/// closed at when it fired for one that's over (else the price now is it).
pub struct Hit {
    pub i: usize,
    pub message: String,
    pub symbol: Option<String>,
    pub price: Option<f64>,
}

pub struct Alerts {
    pub list: Vec<(Alert, Watch)>,
    pub log: Vec<Fired>,
    /// Last values fed per alert and symbol (only new values are fed).
    fed: HashMap<(i64, String), (f64, f64, i64, bool)>,
    /// When the next bar an alert waits for has settled (ms).
    next_close: Option<i64>,
    /// A watchlist alert's memory for each of its symbols (the list's own
    /// `Watch` is for single-symbol alerts).
    subs: HashMap<(i64, String), Watch>,
    /// Script alerts already seen, per alert and symbol: (bar time, message).
    seen: HashMap<(i64, String), HashSet<(i64, String)>>,
    /// The bar that was forming when they were last looked at.
    since: HashMap<(i64, String), i64>,
    /// `awake::pauses` at the last look.
    pauses: u64,
    tx: Option<Sender<Delivery>>,
    delivery: Option<std::thread::JoinHandle<()>>,
    /// What the delivery thread says back.
    reports: Option<Receiver<Report>>,
    /// The background helper is sending (the window is closed).
    pub away: bool,
    /// Alerts whose symbol or study isn't on the chart.
    pub watcher: crate::watcher::Watcher,
    /// The Alerts panel shows what fired instead of the alerts.
    pub history: bool,
    /// No sounds: alerts still fire, are logged and sent.
    pub quiet: bool,
    /// None is watched until they're woken.
    pub snoozed: bool,
    /// An alert's row clicked once (its id, symbol and when): its chart
    /// opens once a double-click, which edits it instead, can't follow.
    open_soon: Option<(i64, String, f64)>,
    /// The pass the list last drew in: a click waiting from before the list
    /// was left is dropped, not opened the next time it shows.
    list_pass: u64,
    /// Alerts as they are in `list` but not in the store: saving them failed.
    pub(crate) unsaved: HashSet<i64>,
}

/// The two switches above the list, in the store (the background process
/// keeps to them too).
const QUIET: &str = "alerts_quiet";
const SNOOZED: &str = "alerts_snoozed";

/// An alert the list shows as Triggered: a once-only alert that fired
/// and turned itself off (an expired one shows as Expired instead).
fn is_triggered(a: &Alert, now: i64) -> bool {
    !a.expired(now) && !a.active && a.fired > 0 && a.freq == Freq::Once
}

pub fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

type Deliverer = (Sender<Delivery>, Receiver<Report>, std::thread::JoinHandle<()>);

/// The delivery thread, handed over when the window closed.
static SENDING: std::sync::Mutex<Option<std::thread::JoinHandle<()>>> = std::sync::Mutex::new(None);

/// Waits, up to `limit`, for alerts still being sent when the window
/// closed, so closing it right after one fires doesn't cut off its email,
/// Telegram message or webhook (issue #70). Called once the window is gone.
pub fn finish_sending(limit: std::time::Duration) {
    let Some(h) = SENDING.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    let end = std::time::Instant::now() + limit;
    while !h.is_finished() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    if h.is_finished() {
        let _ = h.join();
    }
}

/// Starts the delivery thread (nothing is sent in headless runs).
fn deliverer() -> Option<Deliverer> {
    if std::env::var_os("OPENTERN_HEADLESS").is_some() {
        return None;
    }
    let (tx, rx) = unbounded::<Delivery>();
    let (report_tx, report_rx) = unbounded::<Report>();
    let handle = std::thread::Builder::new()
        .name("alert-delivery".into())
        .spawn(move || {
            for d in rx {
                for r in deliver(&d) {
                    let _ = report_tx.send(r);
                }
            }
        })
        .ok()?;
    Some((tx, report_rx, handle))
}

/// A reason short enough for a row: its first line, clipped.
fn clip(s: &str) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.chars().count() > 80 {
        format!("{}…", line.chars().take(79).collect::<String>())
    } else {
        line.to_string()
    }
}

/// Why a request failed, in a few words.
fn http_reason(e: &ureq::Error) -> String {
    use ureq::Error as E;
    match e {
        E::StatusCode(n) => format!("HTTP {n}"),
        E::Timeout(_) => nt!("Timed out").into(),
        E::HostNotFound => nt!("Host not found").into(),
        E::Io(io) if io.kind() == std::io::ErrorKind::ConnectionRefused => nt!("Connection refused").into(),
        E::Io(io) if io.kind() == std::io::ErrorKind::TimedOut => nt!("Timed out").into(),
        E::ConnectionFailed | E::Io(_) => nt!("Couldn't connect").into(),
        _ if e.to_string().to_lowercase().contains("tls") => nt!("Secure connection failed").into(),
        _ => nt!("Couldn't send").into(),
    }
}

fn deliver(d: &Delivery) -> Vec<Report> {
    let mut out = Vec::new();
    let mut tell = |channel: &'static str, r: Result<(), String>| {
        out.push(Report {
            alert_id: d.alert_id,
            channel,
            error: r.err(),
        })
    };
    if let Some(spec) = d.sound {
        crate::sound::ring(d.alert_id, spec);
        tell("Sound", crate::sound::problem().map_or(Ok(()), Err));
    }
    // Away and ringing until stopped: a notification to clear it with,
    // even with notifications off for this alert.
    let until = d.sound.is_some_and(|s| s.repeat == crate::sound::Repeat::Until);
    if d.notify || (d.away && until) {
        tell("Notification", show_notification(d));
    }
    if !d.webhook.trim().is_empty() {
        let json = serde_json::from_str::<serde_json::Value>(&d.body).is_ok();
        let r = opentern_core::net::agent()
            .post(d.webhook.trim())
            .header(
                "Content-Type",
                if json {
                    "application/json"
                } else {
                    "text/plain; charset=utf-8"
                },
            )
            .send(&d.body);
        // The URL may hold a secret: say which host failed, not the URL.
        if let Err(e) = &r {
            let host = d.webhook.split('/').nth(2).unwrap_or("webhook");
            crate::diag::crumb(format!("webhook to {host} failed: {e}"));
        }
        tell("Webhook", r.map(|_| ()).map_err(|e| http_reason(&e)));
    }
    if d.telegram {
        tell("Telegram", send_telegram(d));
    }
    if d.email_on {
        let r = match (&d.email, opentern_core::secrets::get(EMAIL_PASSWORD)) {
            (Some(e), Some(pw)) => send_email(e, &pw, &d.title, &d.body).map_err(|err| {
                let err = err.replace(&pw, "…");
                crate::diag::crumb(format!("email to {} failed: {err}", e.host));
                clip(&err)
            }),
            _ => Err(nt!("Not set up").into()),
        };
        tell("Email", r);
    }
    out
}

fn send_telegram(d: &Delivery) -> Result<(), String> {
    telegram_send(d.telegram_chat.as_deref(), &d.telegram_text)
}

/// Escapes text for Telegram's HTML.
fn tg_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A fired alert as a Telegram message: a coloured dot and a headline
/// that says what happened ("🟢 BTCUSDT crossed up 45,627.68"), a box with
/// the rest (where, the price now), and the person's own message quoted.
pub(crate) fn telegram_text(a: &Alert, price: f64, day: Option<f64>, note: &str, list: Option<&str>) -> String {
    use opentern_engine::alerts::{Dir, Op};
    let ticker = a.symbol.rsplit(':').next().unwrap_or(&a.symbol);
    let exchange = a.symbol.split_once(':').map(|x| x.0).unwrap_or("");
    let tick = alert_symbol(a, &a.symbol).map(|s| s.tick_size).unwrap_or(0.0);
    let d = if tick > 0.0 {
        crate::format::decimals_for(tick, 0)
    } else {
        crate::widgets::decimals_of(price).max(2)
    };
    let n = |v: f64| {
        format!(
            "<b>{}</b>",
            crate::format::grouped(v, d.max(crate::widgets::decimals_of(v)))
        )
    };
    let what = |o: Op, x: String, up: Option<bool>| -> (&'static str, String) {
        match (o, up) {
            (Op::CrossingUp, _) | (Op::Crossing, Some(true)) => ("🟢", trf!("crossed up {}", x)),
            (Op::CrossingDown, _) | (Op::Crossing, Some(false)) => ("🔴", trf!("crossed down {}", x)),
            (Op::Crossing, None) => ("🟠", trf!("crossed {}", x)),
            (Op::GreaterThan, _) => ("🟢", trf!("is above {}", x)),
            (Op::LessThan, _) => ("🔴", trf!("is below {}", x)),
        }
    };
    let (dot, head) = match &a.condition {
        // Several: each on a line of its own under the ticker.
        _ if a.several() => {
            let all: Vec<String> = a.conditions().map(|c| tg_escape(&condition(c))).collect();
            ("🟠", format!("\n{}", all.join("\n")))
        }
        Condition::Price { op, value } => what(*op, n(*value), Some(price >= *value)),
        Condition::Line { op, .. } => what(*op, tr("the line").to_string(), None),
        Condition::Plot {
            title,
            op,
            value: Some(v),
            ..
        } => {
            // A study's level reads as set ("70"), not in the price's decimals.
            let level = crate::format::grouped(*v, crate::widgets::decimals_of(*v));
            let (dot, h) = what(*op, format!("<b>{level}</b>"), None);
            (dot, format!("{} {h}", tg_escape(title)))
        }
        Condition::Plot { title, op, .. } => {
            let (dot, h) = what(*op, tr("the price").to_string(), None);
            (dot, format!("{} {h}", tg_escape(title)))
        }
        Condition::Script { .. } => ("🟠", tg_escape(&condition(&a.condition))),
        Condition::Move { dir, pct, bars } => (
            match dir {
                Dir::Up => "🟢",
                Dir::Down => "🔴",
                Dir::Either => "🟠",
            },
            tg_escape(&moved(*dir, *pct, *bars).to_lowercase()),
        ),
    };
    // Label and value rows under the headline, in monospace so the values
    // line up: inline code, which has no box or copy button.
    let mut rows: Vec<(String, String)> = vec![(tr("now").to_string(), crate::format::grouped(price, d))];
    if let Some(p) = day.filter(|p| p.is_finite()) {
        let arrow = if p > 0.0 {
            "▲"
        } else if p < 0.0 {
            "▼"
        } else {
            "•"
        };
        rows.push((
            tr("today").to_string(),
            format!("{arrow} {}", crate::format::signed_pct(p)),
        ));
    }
    if !exchange.is_empty() {
        rows.push((tr("exchange").to_string(), exchange.to_string()));
    }
    if let Some(tf) = interval(a) {
        rows.push((tr("interval").to_string(), tf.to_string()));
    }
    if let Some(l) = list {
        rows.push((tr("list").to_string(), l.to_string()));
    }
    let w = rows.iter().map(|(k, _)| k.chars().count()).max().unwrap_or(0) + 3;
    let rows: Vec<String> = rows
        .iter()
        .map(|(k, v)| format!("<code>{}</code>", tg_escape(&format!("{:<w$}{v}", format!("{k}:")))))
        .collect();
    // One line break: Telegram already leaves a gap above the monospace
    // rows, and a blank line on top read as two.
    let gap = if a.several() { "" } else { " " };
    let mut out = format!("{dot} <b>{}</b>{gap}{head}\n{}", tg_escape(ticker), rows.join("\n"));
    let note: String = note.trim().chars().take(3000).collect();
    if !note.is_empty() {
        out += &format!("\n{}", tg_escape(&note));
    }
    out
}

/// Sends a Telegram message with the bot in the keychain.
pub(crate) fn telegram_send(chat: Option<&str>, text: &str) -> Result<(), String> {
    let (Some(chat), Some(token)) = (chat, opentern_core::secrets::get(TELEGRAM_TOKEN)) else {
        return Err(nt!("Not set up").into());
    };
    let url = format!("https://api.telegram.org/bot{token}/sendMessage");
    let r = opentern_core::net::agent()
        .post(&url)
        .config()
        .http_status_as_error(false)
        .build()
        .send_form([("chat_id", chat), ("text", text), ("parse_mode", "HTML")]);
    match r {
        Ok(resp) if resp.status().is_success() => Ok(()),
        // Telegram says why ("Bad Request: chat not found").
        Ok(mut resp) => {
            let status = resp.status().as_u16();
            let body = resp.body_mut().read_to_string().unwrap_or_default();
            let why = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v["description"].as_str().map(str::to_string))
                .unwrap_or_else(|| format!("HTTP {status}"));
            let why = clip(&why.replace(&token, "…"));
            crate::diag::crumb(format!("telegram failed: {why}"));
            Err(why)
        }
        Err(e) => {
            // Never log the URL (it holds the token).
            crate::diag::crumb(format!("telegram failed: {}", e.to_string().replace(&token, "…")));
            Err(http_reason(&e))
        }
    }
}

/// The desktop notification. One for an alert that rings is cleared to
/// stop the sound: then it also stays up until cleared, when the window is
/// closed (Windows' reminder toast, a Linux notification that never
/// expires; macOS keeps it in Notification Center).
#[cfg(not(any(windows, target_os = "macos")))]
fn show_notification(d: &Delivery) -> Result<(), String> {
    let mut n = notify_rust::Notification::new();
    n.summary(&d.title).body(&d.body).appname("Opentern");
    {
        if d.away && d.sound.is_some() {
            n.urgency(notify_rust::Urgency::Critical);
            n.timeout(notify_rust::Timeout::Never);
        }
        if d.sound.is_some() {
            // Shown and watched on its own thread: waiting for it to close
            // mustn't hold up the next alert.
            let (tx, rx) = std::sync::mpsc::channel();
            let key = d.alert_id;
            std::thread::Builder::new()
                .name("alert-notification".into())
                .spawn(move || match n.show() {
                    Ok(handle) => {
                        let _ = tx.send(Ok(()));
                        handle.on_close(move |reason: notify_rust::CloseReason| {
                            if matches!(
                                reason,
                                notify_rust::CloseReason::Dismissed | notify_rust::CloseReason::CloseAction
                            ) {
                                crate::sound::stop(key);
                            }
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                    }
                })
                .map_err(|e| e.to_string())?;
            return rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap_or_else(|_| Err(nt!("Timed out").into()))
                .map_err(|e| {
                    crate::diag::crumb(format!("desktop notification failed: {e}"));
                    clip(&e)
                });
        }
    }
    n.show().map(|_| ()).map_err(|e| {
        crate::diag::crumb(format!("desktop notification failed: {e}"));
        clip(&e.to_string())
    })
}

/// macOS: sent in Opentern's name (the library's own fallback is Finder,
/// so a click opened Finder). One for a ringing alert has a Stop button
/// and is watched: a click, Stop, or clearing it from Notification Center
/// stops the sound (the library sees it go from the delivered list). That
/// needs the main thread's run loop turning: the app's does; the
/// background helper keeps its own turning (`daemon::run`).
#[cfg(target_os = "macos")]
fn show_notification(d: &Delivery) -> Result<(), String> {
    use std::time::{Duration, Instant};
    static SENDER: std::sync::Once = std::sync::Once::new();
    SENDER.call_once(|| {
        let bundled = std::env::current_exe().is_ok_and(|p| p.to_string_lossy().contains(".app/Contents/MacOS/"));
        if bundled {
            let _ = mac_notification_sys::set_application("io.github.ahaan-shah.opentern");
        }
    });
    if d.sound.is_none() {
        // (Not through notify-rust: since 4.18 it drops the error.)
        return mac_notification_sys::Notification::new()
            .title(&d.title)
            .message(&d.body)
            .send()
            .map(|_| ())
            .map_err(|e| {
                crate::diag::crumb(format!("desktop notification failed: {e}"));
                clip(&e.to_string())
            });
    }
    let (title, body, key, stop) = (d.title.clone(), d.body.clone(), d.alert_id, tr("Stop").to_string());
    std::thread::Builder::new()
        .name("alert-notification".into())
        .spawn(move || {
            let started = Instant::now();
            let r = mac_notification_sys::Notification::new()
                .title(&title)
                .message(&body)
                .close_button(&stop)
                .wait_for_click(true)
                .send();
            match r {
                // Gone at once: never shown (notifications off for Opentern),
                // so nothing could be cleared. The ring ends on its own.
                Ok(mac_notification_sys::NotificationResponse::None) if started.elapsed() < Duration::from_secs(3) => {
                    crate::diag::crumb("desktop notification wasn't shown");
                    std::thread::sleep(Duration::from_secs(10 * 60));
                    crate::sound::stop(key);
                }
                Ok(_) => crate::sound::stop(key),
                Err(e) => {
                    crate::diag::crumb(format!("desktop notification failed: {e}"));
                    std::thread::sleep(Duration::from_secs(10 * 60));
                    crate::sound::stop(key);
                }
            }
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(windows)]
fn show_notification(d: &Delivery) -> Result<(), String> {
    use tauri_winrt_notification::{Scenario, Toast, ToastDismissalReason};
    let mut toast = Toast::new(Toast::POWERSHELL_APP_ID)
        .title(&d.title)
        .text1(&d.body)
        // Opentern plays its own sound.
        .sound(None);
    if d.sound.is_some() {
        let key = d.alert_id;
        if d.away {
            // Stays on screen until cleared (it needs a button for that).
            toast = toast.scenario(Scenario::Reminder).add_button(tr("Stop"), "stop");
        }
        toast = toast
            .on_dismissed(move |reason| {
                if reason == Some(ToastDismissalReason::UserCanceled) {
                    crate::sound::stop(key);
                }
                Ok(())
            })
            .on_activated(move |_| {
                crate::sound::stop(key);
                Ok(())
            });
    }
    toast.show().map_err(|e| {
        crate::diag::crumb(format!("desktop notification failed: {e:?}"));
        clip(&format!("{e:?}"))
    })
}

impl Alerts {
    pub fn load(store: &opentern_core::Store, scripts: std::path::PathBuf) -> Alerts {
        let list = store
            .alerts()
            .into_iter()
            .filter_map(|(id, json)| {
                let mut a: Alert = serde_json::from_str(&json).ok()?;
                a.id = id;
                Some((a, Watch::default()))
            })
            .collect();
        let log = store
            .alert_log(500)
            .into_iter()
            .filter_map(|(_, _, json)| serde_json::from_str(&json).ok())
            .collect();
        crate::sound::init(store.dir().join("cache"));
        let (tx, reports, delivery) = match deliverer() {
            Some((tx, rx, h)) => (Some(tx), Some(rx), Some(h)),
            None => (None, None, None),
        };
        Alerts {
            list,
            log,
            fed: HashMap::new(),
            next_close: None,
            subs: HashMap::new(),
            seen: HashMap::new(),
            since: HashMap::new(),
            pauses: opentern_data::awake::pauses(),
            tx,
            delivery,
            reports,
            away: false,
            watcher: crate::watcher::Watcher::new(scripts),
            history: false,
            quiet: store.value(QUIET).is_some_and(|v| v == "1"),
            snoozed: store.value(SNOOZED).is_some_and(|v| v == "1"),
            open_soon: None,
            list_pass: 0,
            unsaved: HashSet::new(),
        }
    }

    /// The window is closing: nothing more to send, and what's still being
    /// sent is left for `finish_sending`, once the window is gone.
    pub fn hand_off(&mut self) {
        self.tx = None;
        *SENDING.lock().unwrap_or_else(|e| e.into_inner()) = self.delivery.take();
    }

    /// Waits for messages still being sent (the background process,
    /// before it exits).
    pub fn flush(&mut self) {
        self.tx = None;
        if let Some(h) = self.delivery.take() {
            let _ = h.join();
        }
    }

    /// What the delivery thread said back: a failure is kept on its alert
    /// (and shown on its row) until that way works again.
    pub fn take_reports(&mut self, store: &mut opentern_core::Store) {
        let got: Vec<Report> = self
            .reports
            .as_ref()
            .map(|r| r.try_iter().collect())
            .unwrap_or_default();
        for r in got {
            self.record(store, r);
        }
    }

    pub(crate) fn record(&mut self, store: &mut opentern_core::Store, r: Report) {
        let Some((a, _)) = self.list.iter().find(|(a, _)| a.id == r.alert_id) else {
            return;
        };
        let mut a = a.clone();
        a.failures.retain(|f| f.channel != r.channel);
        if let Some(reason) = r.error {
            a.failures.push(Failure {
                channel: r.channel.into(),
                reason,
                time: now_ms(),
            });
        }
        if let Some((old, _)) = self.list.iter().find(|(x, _)| x.id == a.id)
            && old.failures != a.failures
        {
            let _ = self.save(store, a);
        }
    }

    /// Sounds off or on, for every alert.
    pub(crate) fn set_quiet(&mut self, store: &mut opentern_core::Store, on: bool) {
        self.quiet = on;
        let _ = store.set_value(QUIET, if on { "1" } else { "0" });
        if on {
            crate::sound::stop_all();
        }
    }

    /// Stops watching, or starts again from what's there now: what crossed
    /// in between doesn't fire.
    pub(crate) fn set_snoozed(&mut self, store: &mut opentern_core::Store, on: bool) {
        self.snoozed = on;
        let _ = store.set_value(SNOOZED, if on { "1" } else { "0" });
        self.fed.clear();
        self.subs.clear();
        self.seen.clear();
        self.since.clear();
        self.list.iter_mut().for_each(|(_, w)| *w = Watch::default());
        if on {
            crate::sound::stop_all();
        }
    }

    /// Saves again the alerts that couldn't be.
    pub(crate) fn retry(&mut self, store: &mut opentern_core::Store) -> Result<(), String> {
        let mut result = Ok(());
        for id in std::mem::take(&mut self.unsaved) {
            if let Some(a) = self.list.iter().find(|(a, _)| a.id == id).map(|(a, _)| a.clone())
                && let Err(e) = self.save(store, a)
            {
                result = Err(e);
            }
        }
        result
    }

    /// Saves an alert (new ones get their id) and keeps it in the list. When
    /// that fails, a new one isn't added; a change to an old one holds, and
    /// is saved later (`retry`): an only-once alert that fired stays off.
    pub fn save(&mut self, store: &mut opentern_core::Store, mut a: Alert) -> Result<(), String> {
        if a.created == 0 {
            a.created = now_ms();
        }
        let json = match serde_json::to_string(&a) {
            Ok(j) => j,
            Err(e) => {
                crate::diag::crumb(format!("couldn't save an alert: {e}"));
                return Err(e.to_string());
            }
        };
        let result = match store.save_alert(a.id, &json) {
            Ok(id) => {
                a.id = id;
                self.unsaved.remove(&id);
                Ok(())
            }
            Err(e) => {
                crate::diag::crumb(format!("couldn't save an alert: {e}"));
                if a.id == 0 {
                    return Err(e.to_string());
                }
                self.unsaved.insert(a.id);
                Err(e.to_string())
            }
        };
        let id = a.id;
        // Firing saves it too (its count): what it watches is the
        // same then, and it keeps its memory, or "once per bar"
        // fired again on the next price. An edit, or a resume,
        // starts it afresh.
        let same = |x: &Alert| {
            x.conditions().eq(a.conditions())
                && x.freq == a.freq
                && x.tf == a.tf
                && x.symbol == a.symbol
                && x.list == a.list
                && x.active == a.active
        };
        match self.list.iter_mut().find(|(x, _)| x.id == id) {
            Some((x, _)) if same(x) => *x = a,
            Some(slot) => {
                *slot = (a, Watch::default());
                self.fed.retain(|k, _| k.0 != id);
                self.seen.retain(|k, _| k.0 != id);
                self.since.retain(|k, _| k.0 != id);
                self.subs.retain(|k, _| k.0 != id);
            }
            None => self.list.push((a, Watch::default())),
        }
        result
    }

    /// `evaluate_some` for every alert.
    #[cfg(test)]
    pub fn evaluate(
        &mut self,
        store: &mut opentern_core::Store,
        mut probe: impl FnMut(&Alert, &mut crate::watcher::Watcher, i64) -> crate::watcher::Probe,
    ) -> Vec<Hit> {
        self.evaluate_some(store, false, |a, _, w, now, _| crate::watcher::Look {
            probe: probe(a, w, now),
            closes: Vec::new(),
        })
    }

    /// Whether an alert that goes by the price itself is on.
    pub fn goes_by_price(&self) -> bool {
        let on = |a: &Alert| a.active && a.conditions().any(Condition::on_price);
        !self.snoozed && self.list.iter().any(|(a, _)| on(a))
    }

    /// The first bar alert `a` has yet to judge (on `symbol`, for a watchlist
    /// alert); None when it doesn't go by bars that closed, or hasn't looked.
    fn from(&self, i: usize, symbol: &str) -> Option<i64> {
        let (a, w) = &self.list[i];
        let key = (a.id, symbol.to_string());
        if !a.several() && matches!(a.condition, Condition::Script { .. }) {
            return self.since.get(&key).copied();
        }
        if a.freq != Freq::OncePerBarClose && !a.several() {
            return None;
        }
        match a.list {
            None => w.from(),
            Some(_) => self.subs.get(&key).and_then(Watch::from),
        }
    }

    /// Feeds every active alert what it sees now (`look`; a watchlist
    /// alert asks the watcher for each of its symbols) and returns the ones
    /// that fire, with a script's message if it has one. Expired alerts are
    /// switched off and saved. `prices`: only the alerts on the price itself.
    /// `look` is told which of its conditions, and from when on it wants the
    /// bars that closed.
    pub fn evaluate_some(
        &mut self,
        store: &mut opentern_core::Store,
        prices: bool,
        mut look: impl FnMut(&Alert, usize, &mut crate::watcher::Watcher, i64, Option<i64>) -> crate::watcher::Look,
    ) -> Vec<Hit> {
        use crate::watcher::{Look, Probe};
        if self.snoozed {
            return Vec::new();
        }
        let now = now_ms();
        let pauses = opentern_data::awake::pauses();
        if std::mem::replace(&mut self.pauses, pauses) != pauses {
            let own = self.list.iter_mut().map(|(_, w)| w);
            own.chain(self.subs.values_mut()).for_each(Watch::paused);
        }
        let mut fire: Vec<Hit> = Vec::new();
        let mut expired = Vec::new();
        // When bars waited for settle: worth a look then, with no price in.
        let mut settle: Vec<i64> = Vec::new();
        for i in 0..self.list.len() {
            let a = &self.list[i].0;
            if !a.active || (prices && !a.conditions().any(Condition::on_price)) {
                continue;
            }
            if a.expired(now) {
                expired.push(i);
                continue;
            }
            if a.several() {
                self.evaluate_all(i, prices, now, &mut look, &mut settle, &mut fire);
                continue;
            }
            let id = a.id;
            // (symbol, what it sees): one for a plain alert, one per symbol
            // for a watchlist alert.
            let seen_now: Vec<(Option<String>, Look)> = match &a.list {
                None => {
                    let from = self.from(i, "");
                    vec![(None, look(&self.list[i].0, 0, &mut self.watcher, now, from))]
                }
                Some(l) => {
                    let ids: Vec<String> = l.symbols.iter().map(|s| s.id.clone()).collect();
                    ids.into_iter()
                        .map(|id| {
                            let from = self.from(i, &id);
                            let l = self.watcher.look(&self.list[i].0, 0, &id, now, from);
                            (Some(id), l)
                        })
                        .collect()
                }
            };
            for (symbol, Look { probe, closes }) in seen_now {
                let key = (id, symbol.clone().unwrap_or_default());
                match probe {
                    Probe::Nothing => {}
                    Probe::Script(raised, on) => {
                        let (forming, a) = (on.time, &self.list[i].0);
                        let Condition::Script { title, .. } = &a.condition else {
                            continue;
                        };
                        let close_only = a.freq == Freq::OncePerBarClose;
                        // Alerts from history don't fire when the alert is
                        // made or the app starts; only new ones do. Nor when
                        // the script runs over it again with more to go by (a
                        // feed that came in, older bars): what bars that were
                        // over say then is no news.
                        // One that waits for closes has the newest bar once it
                        // has settled, and then not again: the closing print
                        // can still change what the script says of it.
                        let settled = close_only && now >= on.settles;
                        let waits = now >= on.ends && !settled;
                        if close_only && !settled {
                            settle.push(on.settles);
                        }
                        let since = self.since.insert(key.clone(), forming + i64::from(settled));
                        let seen = self.seen.entry(key).or_default();
                        // Several bars went by at once (a lost connection):
                        // only the newest of what they raised is news.
                        let gap = since
                            .zip(Timeframe::parse(&a.tf).and_then(|tf| tf.millis()))
                            .is_some_and(|(s, step)| forming - s >= 2 * step);
                        let before = fire.len();
                        for r in raised {
                            let wanted = match title {
                                Some(t) => &r.title == t,
                                None => r.title.is_empty(),
                            };
                            let over = r.closed.unwrap_or(r.at < forming || settled) && (r.at < forming || !waits);
                            if !wanted || (close_only && !over) {
                                continue;
                            }
                            if seen.insert((r.time, r.message.clone())) && since.is_some_and(|s| r.at >= s) {
                                let over = r.at < forming || settled;
                                let bar = closes.iter().find(|c| over && c.time == r.at);
                                fire.push(Hit {
                                    i,
                                    message: r.message,
                                    symbol: symbol.clone(),
                                    price: bar.map(|c| c.price),
                                });
                            }
                        }
                        if gap && fire.len() > before {
                            fire.drain(before..fire.len() - 1);
                        }
                    }
                    Probe::Values(v, l, b) => {
                        let closed = now >= b.settles;
                        if !closed && self.list[i].0.freq == Freq::OncePerBarClose {
                            settle.push(b.settles);
                        }
                        let b = b.time;
                        if self.fed.get(&key) == Some(&(v, l, b, closed)) {
                            continue;
                        }
                        self.fed.insert(key.clone(), (v, l, b, closed));
                        let (a, w) = &mut self.list[i];
                        let w = match symbol {
                            None => w,
                            Some(_) => self.subs.entry(key).or_default(),
                        };
                        let price = if a.freq == Freq::OncePerBarClose {
                            w.feed_closes(a, &closes, (v, l), now, (b, closed))
                                .map(|c| Some(c.price))
                        } else {
                            w.feed(a, v, l, now, b, closed).then_some(None)
                        };
                        if let Some(price) = price {
                            fire.push(Hit {
                                i,
                                message: String::new(),
                                symbol,
                                price,
                            });
                        }
                    }
                }
            }
        }
        for i in expired {
            let mut a = self.list[i].0.clone();
            a.active = false;
            let _ = self.save(store, a);
        }
        if !prices {
            self.next_close = settle.into_iter().min();
        }
        // An "only once" watchlist alert stops at its first symbol.
        let mut once = HashSet::new();
        fire.retain(|h| self.list[h.i].0.freq != Freq::Once || once.insert(h.i));
        fire
    }

    /// An alert with several conditions: they're all looked at together, once
    /// each knows what it sees.
    fn evaluate_all(
        &mut self,
        i: usize,
        prices: bool,
        now: i64,
        look: &mut impl FnMut(&Alert, usize, &mut crate::watcher::Watcher, i64, Option<i64>) -> crate::watcher::Look,
        settle: &mut Vec<i64>,
        fire: &mut Vec<Hit>,
    ) {
        use crate::watcher::{Look, OnBar, Probe};
        let a = &self.list[i].0;
        let symbols: Vec<Option<String>> = match &a.list {
            None => vec![None],
            Some(l) => l.symbols.iter().map(|s| Some(s.id.clone())).collect(),
        };
        // Between two prices of a batch the studies haven't caught up.
        let glimpse = prices && !a.on_price();
        for symbol in symbols {
            let from = self.from(i, symbol.as_deref().unwrap_or(""));
            let mut sights: Vec<Sight> = Vec::new();
            let mut bar: Option<OnBar> = None;
            for k in 0..self.list[i].0.parts() {
                let a = &self.list[i].0;
                if glimpse && !a.part(k).on_price() {
                    continue;
                }
                let Look { probe, closes } = match &symbol {
                    None => look(a, k, &mut self.watcher, now, from),
                    Some(s) => self.watcher.look(a, k, s, now, from),
                };
                let (seen, on) = match probe {
                    Probe::Nothing => break,
                    Probe::Values(v, l, on) => (Seen::Values(v, l), on),
                    Probe::Script(raised, on) => (Seen::Raised(raised_for(a, k, raised, on, now)), on),
                };
                bar.get_or_insert(on);
                sights.push(Sight { seen, closes });
                if glimpse {
                    let (a, own) = &mut self.list[i];
                    let w = match &symbol {
                        None => own,
                        Some(s) => self.subs.entry((a.id, s.clone())).or_default(),
                    };
                    w.glimpse(a, k, &sights[sights.len() - 1], on.time);
                }
            }
            let (a, own) = &mut self.list[i];
            let Some(on) = bar.filter(|_| !glimpse && sights.len() == a.parts()) else {
                continue;
            };
            let closed = now >= on.settles;
            if !closed && a.freq == Freq::OncePerBarClose {
                settle.push(on.settles);
            }
            let w = match &symbol {
                None => own,
                Some(s) => self.subs.entry((a.id, s.clone())).or_default(),
            };
            if let Some(r) = w.feed_all(a, &sights, now, (on.time, closed)) {
                fire.push(Hit {
                    i,
                    message: String::new(),
                    symbol,
                    price: r.price,
                });
            }
        }
    }

    /// Fires alert `i` (on `symbol`, for a watchlist alert): counts it,
    /// logs it, and sends it where it asks. `price` fills `{{close}}`; a
    /// script's own message wins.
    pub fn fire(
        &mut self,
        store: &mut opentern_core::Store,
        i: usize,
        price: f64,
        day: Option<f64>,
        script_message: String,
        symbol: Option<&str>,
    ) -> Fired {
        let now = now_ms();
        let a = &mut self.list[i].0;
        a.fired += 1;
        a.last_fired = Some(now);
        if a.freq == Freq::Once {
            a.active = false;
        }
        let saved = a.clone();
        let mut a = a.clone();
        let list = a.list.as_ref().map(|l| l.name.clone());
        if let Some(s) = symbol {
            a.symbol = s.to_string();
        }
        let ticker = a.symbol.rsplit(':').next().unwrap_or(&a.symbol).to_string();
        let exchange = a.symbol.split_once(':').map(|x| x.0).unwrap_or("").to_string();
        let time = jiff::Timestamp::from_millisecond(now)
            .map(|t| t.to_string())
            .unwrap_or_default();
        let message = if !script_message.is_empty() {
            script_message
        } else if a.message.trim().is_empty() {
            format!("{} — {}", ticker, a.summary())
        } else {
            opentern_engine::alerts::fill_message(&a.message, &ticker, &exchange, &a.tf, price, &time)
        };
        // Kept in English, sent in the interface's language.
        let custom = message != format!("{ticker} — {}", a.summary());
        let body = if !custom {
            format!("{ticker} — {}", watched(&a))
        } else {
            message.clone()
        };
        // "BTCUSDT 1h": a study's alert per interval says which one fired.
        let on = interval(&a).map_or(ticker.clone(), |tf| format!("{ticker} {tf}"));
        let name = match (&list, a.name.is_empty()) {
            (_, false) => a.name.clone(),
            (Some(l), true) => format!("{on} · {l}"),
            (None, true) => on,
        };
        let f = Fired {
            alert_id: a.id,
            name: name.clone(),
            symbol: a.symbol.clone(),
            time: now,
            message: message.clone(),
        };
        if let Ok(j) = serde_json::to_string(&f)
            && let Err(e) = store.log_alert(a.id, now, &j)
        {
            crate::diag::crumb(format!("couldn't log an alert: {e}"));
        }
        self.log.insert(0, f.clone());
        self.log.truncate(500);
        crate::diag::crumb(format!("alert {} fired", a.id));
        if let Some(tx) = &self.tx {
            let chat = a
                .telegram
                .then(|| store.value(TELEGRAM_CHAT))
                .flatten()
                .filter(|c| !c.trim().is_empty());
            let email = a.email.then(|| email_to(store)).flatten();
            let _ = tx.send(Delivery {
                alert_id: a.id,
                title: format!("Opentern: {name}"),
                body,
                notify: a.notify,
                sound: (a.sound && !self.quiet).then(|| crate::sound::for_alert(store, &a)),
                away: self.away,
                webhook: a.webhook.clone(),
                telegram: a.telegram,
                telegram_chat: chat,
                telegram_text: telegram_text(&a, price, day, if custom { &message } else { "" }, list.as_deref()),
                email_on: a.email,
                email,
            });
        }
        let _ = self.save(store, saved);
        f
    }
}

/// The details alert `a` keeps of `id`: its symbol, or for a watchlist
/// alert the list's.
pub(crate) fn alert_symbol<'a>(a: &'a Alert, id: &str) -> Option<&'a opentern_core::Symbol> {
    let listed = a.list.as_ref().and_then(|l| l.symbols.iter().find(|s| s.id == id));
    listed.or(a.sym.as_ref().filter(|s| s.id == id))
}

/// [`Condition::summary`] in the interface's language.
pub(crate) fn condition(c: &Condition) -> String {
    let op = |o: &opentern_engine::alerts::Op| tr(o.name()).to_lowercase();
    match c {
        Condition::Price { op: o, value } => trf!("Price {} {}", op(o), num(*value)),
        Condition::Line { op: o, .. } => trf!("Price {} the line", op(o)),
        Condition::Plot {
            title,
            op: o,
            value: Some(v),
            ..
        } => format!("{title} {} {}", op(o), num(*v)),
        Condition::Plot { title, op: o, .. } => trf!("{title} {} the price", op(o)),
        Condition::Script { study, title: None, .. } => trf!("{study}: any alert() call"),
        Condition::Script { .. } => c.summary(),
        Condition::Move { dir, pct, bars } => moved(*dir, *pct, *bars),
    }
}

/// Everything an alert watches, on one line.
pub(crate) fn watched(a: &Alert) -> String {
    let all: Vec<String> = a.conditions().map(condition).collect();
    all.join(BETWEEN)
}

/// What condition `k`'s script raised that it goes by: "Once per bar close"
/// only once the bar it came on is over (as a single one's, `evaluate_some`).
fn raised_for(
    a: &Alert,
    k: usize,
    raised: Vec<crate::watcher::Raised>,
    on: crate::watcher::OnBar,
    now: i64,
) -> Vec<(i64, (i64, String))> {
    let Condition::Script { title, .. } = a.part(k) else {
        return Vec::new();
    };
    let settled = now >= on.settles;
    let waits = now >= on.ends && !settled;
    let wanted = |r: &crate::watcher::Raised| {
        let its = match title {
            Some(t) => &r.title == t,
            None => r.title.is_empty(),
        };
        let gone = r.at < on.time;
        its && (a.freq != Freq::OncePerBarClose || (r.closed.unwrap_or(gone || settled) && (gone || !waits)))
    };
    raised
        .into_iter()
        .filter(wanted)
        .map(|r| (r.at, (r.time, r.message)))
        .collect()
}

/// A move as people read it: "Moving up 5% in 3 bars".
fn moved(dir: opentern_engine::alerts::Dir, pct: f64, bars: u32) -> String {
    use opentern_engine::alerts::Dir;
    let p = num(pct);
    match (dir, bars) {
        (Dir::Up, 1) => trf!("Moving up {}% in 1 bar", p),
        (Dir::Up, bars) => trf!("Moving up {}% in {bars} bars", p),
        (Dir::Down, 1) => trf!("Moving down {}% in 1 bar", p),
        (Dir::Down, bars) => trf!("Moving down {}% in {bars} bars", p),
        (Dir::Either, 1) => trf!("Moving up or down {}% in 1 bar", p),
        (Dir::Either, bars) => trf!("Moving up or down {}% in {bars} bars", p),
    }
}

/// A study's or a script's interval, which changes what it sees: shown
/// with the alert. So does the candle several conditions share.
fn interval(a: &Alert) -> Option<&str> {
    (a.several() || a.on_study()).then_some(a.tf.as_str())
}

/// What an alert is called where it's listed: the first line of its
/// message, else its name (the agent's alerts have one).
fn title(a: &Alert) -> Option<&str> {
    let message = a.message.lines().map(str::trim).find(|l| !l.is_empty());
    message.or(Some(a.name.trim()).filter(|n| !n.is_empty()))
}

/// What an alert watches, led by its ticker ("SPX price crossing 7788.6"),
/// for the alerts list, whose rows are titled by the message.
fn condition_on(ticker: &str, c: &Condition) -> String {
    let op = |o: &opentern_engine::alerts::Op| tr(o.name()).to_lowercase();
    match c {
        Condition::Price { op: o, value } => trf!("{ticker} price {} {}", op(o), num(*value)),
        Condition::Line { op: o, .. } => trf!("{ticker} price {} the line", op(o)),
        Condition::Plot {
            title,
            op: o,
            value: Some(v),
            ..
        } => format!("{ticker} {title} {} {}", op(o), num(*v)),
        Condition::Plot { title, op: o, .. } => trf!("{ticker} {title} {} the price", op(o)),
        Condition::Script { study, title: None, .. } => trf!("{ticker} {study}: any alert() call"),
        Condition::Script { .. } => format!("{ticker} {}", c.summary()),
        Condition::Move { dir, pct, bars } => format!("{ticker} {}", moved(*dir, *pct, *bars).to_lowercase()),
    }
}

fn num(v: f64) -> String {
    let s = format!("{v:.8}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A fired alert's message as people read it: the default one ("BTCUSDT —
/// Price crossing 81650") is kept in English and translated here; the
/// user's own and a script's stay as written.
pub(crate) fn shown(symbol: &str, message: &str) -> String {
    let ticker = symbol.rsplit(':').next().unwrap_or(symbol);
    match message.split_once(" — ") {
        Some((t, rest)) if t == ticker => {
            let whole = trm(rest);
            if whole != rest || !rest.contains(BETWEEN) {
                return format!("{t} — {whole}");
            }
            let each: Vec<_> = rest.split(BETWEEN).map(trm).collect();
            format!("{t} — {}", each.join(BETWEEN))
        }
        _ => message.to_string(),
    }
}

/// The email settings, if they're filled in.
pub(crate) fn email_to(store: &opentern_core::Store) -> Option<EmailTo> {
    let get = |k: &str| store.value(k).filter(|v| !v.trim().is_empty());
    Some(EmailTo {
        host: get(EMAIL_HOST)?,
        port: get(EMAIL_PORT).and_then(|p| p.trim().parse().ok()).unwrap_or(587),
        user: get(EMAIL_USER)?,
        to: get(EMAIL_TO)?,
    })
}

/// Where the last new alert's "Notify me" choices are kept.
pub const NOTIFY_KEY: &str = "alert_notify";

/// The "Notify me" choices a new alert starts with: the last created
/// one's, so Telegram picked once isn't missed in a rush the next time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct NotifyChoices {
    notify: bool,
    sound: bool,
    tone: Option<String>,
    repeat: Option<u32>,
    webhook: String,
    telegram: bool,
    email: bool,
}

impl NotifyChoices {
    fn of(a: &Alert) -> NotifyChoices {
        NotifyChoices {
            notify: a.notify,
            sound: a.sound,
            tone: a.tone.clone(),
            repeat: a.repeat,
            webhook: a.webhook.trim().to_string(),
            telegram: a.telegram,
            email: a.email,
        }
    }
}

/// Which remembered ways of telling the person aren't set up any more
/// (they start off, with the line saying where to set them up).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct NotSetUp {
    pub telegram: bool,
    pub email: bool,
}

impl App {
    /// Telegram's bot token and chat are set in Settings → Notifications
    /// (a token the keychain hasn't answered for yet counts as set).
    pub(crate) fn telegram_ready(&self) -> bool {
        self.telegram_chat_set() && self.key_saved(TELEGRAM_TOKEN) != Some(false)
    }

    fn telegram_chat_set(&self) -> bool {
        self.store.value(TELEGRAM_CHAT).is_some_and(|c| !c.trim().is_empty())
    }

    /// Looks whether Telegram's token and the email password are saved,
    /// where the rest of the setup is there.
    pub(crate) fn look_for_alert_keys(&mut self) {
        if self.telegram_chat_set() {
            self.look_for_keys(&[TELEGRAM_TOKEN]);
        }
        if self.email_to().is_some() {
            self.look_for_keys(&[EMAIL_PASSWORD]);
        }
    }

    /// Email's server and password are set in Settings → Notifications.
    pub(crate) fn email_ready(&self) -> bool {
        self.email_to().is_some() && self.key_saved(EMAIL_PASSWORD) != Some(false)
    }

    /// Gives a new alert the last new alert's "Notify me" choices. A
    /// Telegram or email no longer set up starts off.
    pub(crate) fn last_notify(&self, a: &mut Alert) -> NotSetUp {
        let Some(c) = self
            .store
            .value(NOTIFY_KEY)
            .and_then(|v| serde_json::from_str::<NotifyChoices>(&v).ok())
        else {
            return NotSetUp::default();
        };
        let off = NotSetUp {
            telegram: c.telegram && !self.telegram_ready(),
            email: c.email && !self.email_ready(),
        };
        a.notify = c.notify;
        a.sound = c.sound;
        a.tone = c.tone;
        a.repeat = c.repeat;
        a.webhook = c.webhook;
        a.telegram = c.telegram && !off.telegram;
        a.email = c.email && !off.email;
        off
    }

    /// Keeps a new alert's "Notify me" choices for the next one.
    pub(crate) fn remember_notify(&mut self, a: &Alert) {
        if let Ok(v) = serde_json::to_string(&NotifyChoices::of(a)) {
            self.save_value(NOTIFY_KEY, &v);
        }
    }
}

impl App {
    /// Saves an alert (new ones get their id) and keeps it in the list.
    /// It also keeps what's needed to watch it with no chart: the
    /// symbol's details and, for plot and script alerts, the study.
    pub(crate) fn save_alert(&mut self, mut a: Alert) {
        self.fill_alert_context(&mut a);
        let new = a.id == 0;
        if new && a.ext.is_none() && crate::watcher::extendable(&a) {
            a.ext = Some(self.chart.ext);
        }
        match self.alerts.save(&mut self.store, a) {
            Err(e) if new => self.couldnt_save(e),
            Err(e) => {
                self.saving(Unsaved::Alerts, Err(e));
            }
            Ok(()) => {}
        }
    }

    /// Fills an alert's symbol details and study from the charts showing
    /// them (unchanged when no chart has them).
    pub(crate) fn fill_alert_context(&self, a: &mut Alert) {
        let mut moved = vec![false; a.parts()];
        for c in crate::desk::charts(&self.chart, &self.slots, &self.desks) {
            let own = c.symbol.id == a.symbol;
            if own {
                a.sym = Some(c.symbol.clone());
            }
            for (k, moved) in moved.iter_mut().enumerate() {
                match a.part(k) {
                    Condition::Plot { uid, .. } | Condition::Script { uid, .. } => {
                        if let Some(s) = c.studies.iter().find(|s| s.uid == *uid) {
                            let spec = opentern_engine::alerts::StudySpec {
                                id: s.meta().id.to_string(),
                                inputs: serde_json::to_value(&s.inst.inputs).unwrap_or_default(),
                                until: s.until(),
                            };
                            a.set_spec(k, Some(spec));
                        }
                    }
                    // Where its line is now (the active chart's word first).
                    line @ Condition::Line { drawing, .. } if own && !*moved => {
                        if c.drawings.iter().any(|d| Some(d.id) == *drawing) {
                            *moved = true;
                            let now = followed(line, &c.drawings);
                            if let Some(slot) = a.part_mut(k) {
                                *slot = now;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if a.sym.is_none() {
            a.sym = self
                .watchlists
                .iter()
                .flat_map(|w| w.symbols())
                .find(|s| s.id == a.symbol);
        }
    }

    /// Before the app closes: every alert keeps its symbol and study as
    /// they are now, for the background process.
    pub(crate) fn refresh_alert_context(&mut self) {
        for i in 0..self.alerts.list.len() {
            let mut a = self.alerts.list[i].0.clone();
            self.fill_alert_context(&mut a);
            if a != self.alerts.list[i].0 {
                let _ = self.alerts.save(&mut self.store, a);
            }
        }
    }

    /// The active chart's price alerts, for their tags on the price scale
    /// and (when Alert lines are on) their lines. Rebuilt only when
    /// something they show changes.
    pub(crate) fn alert_lines(&mut self) {
        use std::hash::{Hash, Hasher};
        let on = self.chart.style.alert_lines || self.chart.style.alert_tags;
        let shows = |a: &Alert| on && a.active && a.symbol == self.chart.symbol.id;
        let price_alerts = || {
            let all = self.alerts.list.iter().map(|(a, _)| a).filter(|a| shows(a));
            all.flat_map(|a| {
                let each = a.conditions().enumerate();
                each.filter_map(move |(k, c)| match c {
                    Condition::Price { value, .. } => Some((a, k, *value)),
                    _ => None,
                })
            })
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for (a, k, value) in price_alerts() {
            (a.id, k, value.to_bits(), &a.name, &a.message, a.part(k).summary()).hash(&mut h);
        }
        let sig = h.finish();
        if sig == self.chart.alerts_sig {
            return;
        }
        let lines = price_alerts()
            .map(|(a, part, price)| crate::chart::AlertLine {
                id: (a.id, part),
                price,
                label: title(a).map_or_else(|| condition(a.part(part)), str::to_string),
            })
            .collect();
        self.chart.alerts = lines;
        self.chart.alerts_sig = sig;
    }

    /// An alert line or tag dragged to `price`: that condition of the alert
    /// watches that price now, and undo puts the old one back.
    pub(crate) fn move_alert(&mut self, id: (i64, usize), price: f64) {
        if let Some(was) = self.set_alert_price(id, price)
            && was != price
        {
            self.chart.push_alert_undo(crate::chart::AlertMove {
                id,
                price: was,
                from: price,
            });
        }
    }

    /// One step of undo or redo: the step that takes it back, or none when
    /// the alert is gone, or its conditions have changed since.
    fn cross_alert(&mut self, m: crate::chart::AlertMove) -> Option<crate::chart::AlertMove> {
        let (a, _) = self.alerts.list.iter().find(|(a, _)| a.id == m.id.0)?;
        if a.several() && !matches!(a.part(m.id.1), Condition::Price { value, .. } if *value == m.from) {
            return None;
        }
        let was = self.set_alert_price(m.id, m.price)?;
        Some(crate::chart::AlertMove {
            id: m.id,
            price: was,
            from: m.price,
        })
    }

    /// Sets the price one of an alert's conditions watches; the price it
    /// had, or none when there's no such one.
    fn set_alert_price(&mut self, (id, part): (i64, usize), price: f64) -> Option<f64> {
        let (a, _) = self.alerts.list.iter().find(|(a, _)| a.id == id)?;
        let mut a = a.clone();
        let Some(Condition::Price { value, .. }) = a.part_mut(part) else {
            return None;
        };
        let was = std::mem::replace(value, price);
        if was != price {
            self.save_alert(a);
        }
        Some(was)
    }

    /// Ctrl+Z (and the top bar's Undo): the chart's last step back, a
    /// drawing change, an alert moved on the chart or a symbol the user
    /// changed. An alert deleted since is skipped, so a press always undoes something if it can.
    pub(crate) fn undo_step(&mut self) {
        while let Some(step) = self.chart.undo() {
            match step {
                crate::chart::Undone::Drawings => return,
                crate::chart::Undone::Symbol(change) => return self.cross_symbols(true, change),
                crate::chart::Undone::AlertPrice(m) => {
                    if let Some(back) = self.cross_alert(m) {
                        self.chart.kept_alert(true, back);
                        return;
                    }
                }
            }
        }
    }

    /// Ctrl+Y (and the top bar's Redo), the same way.
    pub(crate) fn redo_step(&mut self) {
        while let Some(step) = self.chart.redo() {
            match step {
                crate::chart::Undone::Drawings => return,
                crate::chart::Undone::Symbol(change) => return self.cross_symbols(false, change),
                crate::chart::Undone::AlertPrice(m) => {
                    if let Some(back) = self.cross_alert(m) {
                        self.chart.kept_alert(false, back);
                        return;
                    }
                }
            }
        }
    }

    /// A bin beside "+": its menu deletes the triggered alerts only, or
    /// every alert (red, as it can't be undone).
    fn delete_all_button(&mut self, ui: &mut Ui, t: &Theme) {
        let resp = crate::widgets::tool_button(ui, t, crate::icons::ph::TRASH, tr("Delete alerts"), false, 26.0);
        let mut delete: Option<Vec<i64>> = None;
        egui::Popup::menu(&resp)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                // Only while the menu is open, not on every frame.
                let now = now_ms();
                let triggered: Vec<i64> = self
                    .alerts
                    .list
                    .iter()
                    .filter(|(a, _)| is_triggered(a, now))
                    .map(|(a, _)| a.id)
                    .collect();
                ui.set_width(220.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                let n = triggered.len();
                let hint = if n > 0 { n.to_string() } else { String::new() };
                if crate::widgets::menu_row(
                    ui,
                    t,
                    Some(crate::icons::ph::ALARM),
                    tr("Delete only triggered"),
                    &hint,
                    false,
                    n > 0,
                )
                .clicked()
                {
                    delete = Some(triggered);
                    ui.close();
                }
                crate::widgets::menu_rule(ui, t);
                if crate::widgets::menu_danger(ui, t, Some(crate::icons::ph::TRASH), tr("Delete all"))
                    .tip(tr("Delete every alert. This can't be undone."))
                    .clicked()
                {
                    delete = Some(self.alerts.list.iter().map(|(a, _)| a.id).collect());
                    ui.close();
                }
            });
        for id in delete.unwrap_or_default() {
            self.delete_alert(id);
        }
    }

    pub(crate) fn delete_alert(&mut self, id: i64) {
        if let Err(e) = self.store.delete_alert(id) {
            // It would be back at the next start: it stays.
            self.couldnt_save(e);
            return;
        }
        self.alerts.list.retain(|(a, _)| a.id != id);
        crate::sound::stop(id);
    }

    /// Whether the active chart can answer for this alert itself: its
    /// symbol, live (not its cached bars before the data comes, not a
    /// replay of the past: both fired alerts), and (plot and script
    /// alerts) its study on the alert's interval. Otherwise the watcher
    /// answers, on the alert's own bars.
    fn on_chart(&self, a: &Alert) -> bool {
        if a.list.is_some()
            || a.symbol != self.chart.symbol.id
            || self.chart.status != opentern_data::hub::Status::Live
            || !(match crate::watcher::needs_bars(a) {
                true => self.chart.fresh.bars(),
                false => self.chart.fresh.price(),
            })
            || self.chart.replaying()
        {
            return false;
        }
        // Told which hours to watch: the chart's bars, when they have those
        // and no others.
        if a.ext.is_some_and(|e| e != self.chart.shows_ext())
            && opentern_core::calendar::has_extended_hours(&self.chart.symbol)
        {
            return false;
        }
        // Several are looked at on the same bars: the chart's own ones, not
        // bricks, with every study there.
        if a.several() {
            let there = |c: &Condition| match c {
                Condition::Plot { uid, .. } | Condition::Script { uid, .. } => {
                    self.chart.studies.iter().any(|s| s.uid == *uid)
                }
                _ => true,
            };
            use crate::chart::style::SeriesKind::{Kagi, LineBreak, PointFigure, Renko};
            let bricks = matches!(self.chart.style.kind, Renko | LineBreak | Kagi | PointFigure);
            return a.tf == self.chart.tf.label() && !bricks && a.conditions().all(there);
        }
        match &a.condition {
            // A study's values depend on the interval (RSI on 5 minutes
            // isn't RSI on 1 hour): the chart's, when it shows the alert's.
            Condition::Plot { uid, .. } | Condition::Script { uid, .. } => {
                a.tf == self.chart.tf.label() && self.chart.studies.iter().any(|s| s.uid == *uid)
            }
            // Counted in the alert's own bars: the chart's, when it shows
            // that interval.
            Condition::Move { .. } => a.tf == self.chart.tf.label(),
            // "Once per bar" counts the alert's bars too (a week starts on
            // Monday, NSE's hours at 9:15); once, or every time, needs none.
            _ => matches!(a.freq, Freq::Once | Freq::EveryTime) || a.tf == self.chart.tf.label(),
        }
    }

    /// A Python study's alert while the chart shows its symbol on another
    /// interval: only the chart can run Python, so the alert waits for its
    /// interval to come back (said on its row).
    fn waits_for_interval(&self, a: &Alert) -> bool {
        let on = |uid: u64| {
            let its = |c: &Condition| matches!(c, Condition::Plot { uid: u, .. } | Condition::Script { uid: u, .. } if *u == uid);
            a.conditions().any(its)
        };
        a.list.is_none()
            && a.symbol == self.chart.symbol.id
            && a.tf != self.chart.tf.label()
            && self.chart.studies.iter().any(|s| {
                on(s.uid)
                    && s.meta()
                        .id
                        .split_once(':')
                        .and_then(|(_, f)| crate::scripting::Lang::of(f))
                        .is_some_and(|l| !l.in_process())
            })
    }

    /// A Python study whose last answer lacks the chart's newest bar.
    fn python_behind(&self, uid: u64, plot: usize) -> bool {
        let run = self.scripts.iter().find(|r| r.uid == Some(uid));
        run.and_then(|r| r.output.as_ref()?.plots.get(plot))
            .is_some_and(|p| p.values.len() < self.chart.bars.len())
    }

    /// The chart's view of an alert's condition `k`: the value it watches, the
    /// level, and the bar.
    fn chart_probe(&self, a: &Alert, k: usize, now: i64) -> crate::watcher::Probe {
        use crate::watcher::{Probe, untrue};
        let condition = a.part(k);
        let Some(close) = self.chart.bars.last().map(|b| b.close) else {
            return Probe::Nothing;
        };
        // Price and line alerts watch the traded price, as the watcher
        // does: a Heikin Ashi or Renko close differs, and the alert
        // switches between the two as the chart changes symbol.
        let Some(price) = self.chart.last_price() else {
            return Probe::Nothing;
        };
        // The bar they're counted in, as it traded too; a study's is the
        // chart's.
        let b = match condition {
            Condition::Plot { .. } => self.chart.bars.last().map(|b| b.time),
            _ => self.chart.raw_time(),
        };
        let mut b = b.unwrap_or(0);
        let mut price = price;
        if self.chart.shows_ext()
            && a.on_price()
            && let Some(x) =
                crate::watcher::beside(self.chart.extended_now(), self.chart.raw_time(), self.chart.tf, now)
        {
            (price, b) = x;
        }
        let c = &self.chart;
        let on_bar = |time| crate::watcher::OnBar::of(&c.symbol, c.tf, time, c.shows_ext());
        let b = on_bar(b);
        match condition {
            Condition::Price { value, .. } => Probe::Values(price, *value, b),
            Condition::Line { .. } => match followed(condition, &c.drawings).line_price(now) {
                Some(l) => Probe::Values(price, l, b),
                None => untrue(a, price, b),
            },
            // Nor while it runs over its history again: a bar that closes
            // meanwhile is news once it's back.
            Condition::Plot { uid, .. } | Condition::Script { uid, .. }
                if self.waits_for_feeds(*uid) || self.chart.computing(*uid) =>
            {
                Probe::Nothing
            }
            // Python works at its own pace: a bar that closed is judged once
            // it has seen the next one.
            Condition::Plot { uid, plot, .. } if a.freq == Freq::OncePerBarClose && self.python_behind(*uid, *plot) => {
                Probe::Nothing
            }
            Condition::Plot { uid, plot, value, .. } => {
                let v = self
                    .chart
                    .studies
                    .iter()
                    .find(|s| s.uid == *uid)
                    .and_then(|s| s.inst.out.plots.get(*plot)?.last().copied());
                // Against the close the study saw.
                match v {
                    Some(v) => Probe::Values(v, value.unwrap_or(close), b),
                    None => Probe::Nothing,
                }
            }
            Condition::Move { .. } => {
                let closes = self.chart.raw_closes(condition.move_bars() + 1);
                match condition.move_from(&closes) {
                    Some((v, l)) => Probe::Values(v, l, b),
                    None => untrue(a, price, b),
                }
            }
            Condition::Script { uid, .. } => {
                let forming = self.chart.bars.last().map(|b| b.time).unwrap_or(i64::MAX);
                self.chart
                    .studies
                    .iter()
                    .find(|s| s.uid == *uid)
                    // (Its dates are over: quiet, as with Opentern closed.)
                    .filter(|s| s.until().is_none_or(|t| forming < t))
                    .and_then(|s| crate::watcher::script_alerts(&s.inst))
                    .map_or(Probe::Nothing, |l| Probe::Script(l, on_bar(forming)))
            }
        }
    }

    /// The chart's bars that closed in `span`, as the alert's condition `k`
    /// sees them.
    fn chart_closed(&self, a: &Alert, k: usize, span: (i64, i64)) -> Vec<Closed> {
        let c = &self.chart;
        let plot = match a.part(k) {
            Condition::Plot { uid, plot, .. } => {
                let study = c.studies.iter().find(|s| s.uid == *uid);
                Some(study.and_then(|s| s.inst.out.plots.get(*plot)).map_or(&[][..], |p| p))
            }
            _ => None,
        };
        let bars = if plot.is_some() { &c.bars } else { c.live_bars() };
        let end = |t| crate::strategy::bar_end(&c.symbol, c.tf, t, c.shows_ext());
        followed(a.part(k), &c.drawings).closed(span, bars, c.live_bars(), plot, end)
    }

    /// The chart's view of an alert's condition `k`, with the bars that closed
    /// from `from` on.
    fn chart_look(&self, a: &Alert, k: usize, now: i64, from: Option<i64>) -> crate::watcher::Look {
        let probe = self.chart_probe(a, k, now);
        crate::watcher::Look::with(probe, from, now, |span| self.chart_closed(a, k, span))
    }

    /// Watchlist alerts follow their list: a symbol added or removed there
    /// is watched or dropped (saved, for the background process). A list
    /// that's gone or renamed leaves its alert's symbols as they were.
    fn follow_lists(&mut self) {
        let mut changed = Vec::new();
        for (a, _) in &self.alerts.list {
            let Some(l) = &a.list else { continue };
            let Some(w) = self.watchlists.iter().find(|w| w.name == l.name) else {
                continue;
            };
            // Compared by id first: this runs every logic pass.
            let ids = w.items.iter().filter_map(|i| match i {
                crate::watchlists::Item::Symbol(s) => Some(s.id.as_str()),
                _ => None,
            });
            let max = crate::dialogs::alert::MAX_LIST;
            if !ids.take(max).eq(l.symbols.iter().map(|s| s.id.as_str())) {
                let mut a = a.clone();
                if let Some(l) = &mut a.list {
                    l.symbols = w.symbols().into_iter().take(max).collect();
                }
                changed.push(a);
            }
        }
        for a in changed {
            let _ = self.alerts.save(&mut self.store, a);
        }
    }

    /// Every frame: checks alerts against new values and fires them. The
    /// chart answers for alerts on its symbol and studies; the watcher
    /// follows the rest (other symbols, studies no longer on the chart).
    pub(crate) fn poll_alerts(&mut self) {
        self.alerts.take_reports(&mut self.store);
        self.follow_lists();
        let off: Vec<Alert> = self
            .alerts
            .list
            .iter()
            .map(|(a, _)| a)
            .filter(|a| a.active && !self.alerts.snoozed && !self.on_chart(a))
            .cloned()
            .collect();
        let hub = self.hub.sender();
        self.alerts.watcher.set_scripts_dir(self.scripts_dir());
        self.alerts.watcher.sync(off.iter(), &|r| {
            let _ = hub.send(r);
        });
        self.alerts.watcher.sync_series(
            &|text| {
                let listed = self.watchlists.iter().flat_map(|w| w.symbols());
                crate::feeds::resolve(text, listed)
            },
            &|r| {
                let _ = hub.send(r);
            },
        );
        self.check_alerts(false);
    }

    /// Looks at the alerts and fires what's due; `prices`: only those that
    /// go by the price itself (between two prices of one batch, when the
    /// studies haven't been stepped yet).
    pub(crate) fn check_alerts(&mut self, prices: bool) {
        let now = now_ms();
        let mut looks: HashMap<(i64, usize), crate::watcher::Look> = HashMap::new();
        for (i, (a, _)) in self.alerts.list.iter().enumerate() {
            let asked = |k: &usize| !prices || a.part(*k).on_price();
            let parts: Vec<usize> = (0..a.parts()).filter(asked).collect();
            if a.active && !self.alerts.snoozed && !parts.is_empty() && self.on_chart(a) {
                let from = self.alerts.from(i, "");
                for k in parts {
                    looks.insert((a.id, k), self.chart_look(a, k, now, from));
                }
            }
        }
        let fire = self
            .alerts
            .evaluate_some(&mut self.store, prices, |a, k, w, now, from| {
                match looks.remove(&(a.id, k)) {
                    Some(l) => l,
                    None => w.look(a, k, &a.symbol, now, from),
                }
            });
        // A market that shut brings no price to wake up for.
        if let Some(at) = self.alerts.next_close {
            let wait = std::time::Duration::from_millis((at - now).max(0) as u64 + 50);
            self.egui_ctx.request_repaint_after(wait);
        }
        for h in fire {
            self.fire_hit(h);
        }
    }

    #[cfg(test)]
    fn fire_alert(&mut self, i: usize, message: String, symbol: Option<String>) {
        self.fire_hit(Hit {
            i,
            message,
            symbol,
            price: None,
        });
    }

    fn fire_hit(&mut self, hit: Hit) {
        let Hit {
            i,
            message: script_message,
            symbol: on,
            price: closed,
        } = hit;
        let symbol = on.clone().unwrap_or_else(|| self.alerts.list[i].0.symbol.clone());
        let a = &self.alerts.list[i].0;
        let on_chart = || {
            let c = &self.chart;
            let night = || crate::watcher::beside(c.extended_now(), c.raw_time(), c.tf, now_ms()).map(|p| p.0);
            (self.on_chart(a) && c.shows_ext() && a.on_price())
                .then(night)
                .flatten()
        };
        let price = closed
            .or_else(|| self.alerts.watcher.price_beside(a, &symbol))
            .or_else(on_chart)
            .or_else(|| self.chart_price(&symbol))
            .or_else(|| self.alerts.watcher.price(a, &symbol))
            .or_else(|| self.quote(&symbol).map(|q| q.0))
            .unwrap_or(f64::NAN);
        // The day's change, when the symbol's quote is in (watchlists).
        let day = self
            .quote(&symbol)
            .filter(|q| q.1 > 0.0 && price.is_finite())
            .map(|q| (price / q.1 - 1.0) * 100.0);
        let f = self
            .alerts
            .fire(&mut self.store, i, price, day, script_message, on.as_deref());
        let body = shown(&f.symbol, &f.message);
        let id = self.alerts.list[i].0.id;
        self.claude_alert_fired(id, &f.name, &body);
        let rings = self.alerts.list[i].0.sound && !self.alerts.quiet;
        self.notify_alert_fired(&f.name, &body, rings.then_some(id), (id, f.symbol.clone()));
        self.egui_ctx.request_repaint();
    }

    /// Shows the chart of what fired (`symbol`: for a watchlist alert, the
    /// one it fired on). An indicator's or a script's alert brings its
    /// interval along; with the alert gone, just the symbol.
    ///
    /// It never changes the charts the user is working on: a chart already
    /// showing it (the active one, or another workspace's) is shown, else it
    /// opens in a new workspace.
    pub(crate) fn open_alert_chart(&mut self, alert: i64, symbol: &str) {
        if symbol.is_empty() {
            return;
        }
        let a = self.alerts.list.iter().map(|(a, _)| a).find(|a| a.id == alert);
        let sym = a
            .and_then(|a| alert_symbol(a, symbol))
            .cloned()
            .unwrap_or_else(|| opentern_core::Symbol::bare(symbol));
        let tf = a.filter(|a| a.on_study()).and_then(|a| Timeframe::parse(&a.tf));
        let fits = |c: &crate::chart::ChartState| c.symbol.id == sym.id && tf.is_none_or(|tf| tf == c.tf);
        if self.chart.symbol.id == sym.id && tf.is_none_or(|tf| tf == self.chart.tf) {
            return self.show_chart();
        }
        let current = self.ws.current;
        let shown =
            self.ws.list.iter().enumerate().position(|(i, w)| {
                i != current && w.saved.as_ref().and_then(|l| l.charts.get(l.active)).is_some_and(fits)
            });
        if let Some(i) = shown {
            self.switch_workspace(i);
            return self.show_chart();
        }
        self.open_in_new_workspace(sym);
        if let Some(tf) = tf {
            self.set_interval(tf);
        }
    }

    /// Alerts that fired while the app was closed: one notification.
    pub(crate) fn alerts_fired_away(&mut self) {
        let key = crate::daemon::FIRED_AWAY;
        let n: u64 = self.store.value(key).and_then(|v| v.parse().ok()).unwrap_or(0);
        if n == 0 {
            return;
        }
        let _ = self.store.set_value(key, "0");
        let title = if n == 1 {
            nt!("An alert fired while Opentern was closed").to_string()
        } else {
            msg!("{n} alerts fired while Opentern was closed")
        };
        self.notify(crate::icons::ph::ALARM, &title, "", None);
    }

    /// The window is closing: alerts carry on in the background process
    /// if that's on and any is active.
    pub(crate) fn alerts_on_exit(&mut self) {
        self.alerts.hand_off();
        self.refresh_alert_context();
        let Some(lock) = self.app_lock.take() else { return };
        drop(lock);
        let active = !self.alerts.snoozed && self.alerts.list.iter().any(|(a, _)| a.active);
        let importing = opentern_core::transfer::pending(self.store.dir());
        if active && !importing && crate::daemon::background_on(&self.store) && !crate::app::headless() {
            crate::daemon::spawn(self.store.dir(), self.demo);
        }
    }

    /// The email settings, if they're filled in.
    pub(crate) fn email_to(&self) -> Option<EmailTo> {
        email_to(&self.store)
    }

    /// The Alerts widget: every alert, its state, and what it does.
    pub(crate) fn alerts_widget(&mut self, ui: &mut Ui, t: &Theme) {
        use crate::icons::ph;
        let history = self.alerts.history;
        ui.horizontal(|ui| {
            let title = if history {
                trc("alerts", "History")
            } else {
                tr("Alerts")
            };
            ui.label(egui::RichText::new(title).font(theme::semibold(14.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(self.desks.corner);
                if history {
                    if crate::widgets::tool_button(ui, t, ph::CLOCK_COUNTER_CLOCKWISE, tr("Back to alerts"), true, 26.0)
                        .clicked()
                    {
                        self.alerts.history = false;
                    }
                    if !self.alerts.log.is_empty()
                        && crate::widgets::tool_button(ui, t, ph::TRASH, tr("Clear history"), false, 26.0).clicked()
                    {
                        if let Err(e) = self.store.clear_alert_log() {
                            crate::diag::crumb(format!("couldn't clear the alert log: {e}"));
                        }
                        self.alerts.log.clear();
                    }
                    return;
                }
                if crate::widgets::tool_button(ui, t, ph::PLUS, tr("Create alert (Alt+A)"), false, 26.0).clicked() {
                    self.open_alert_dialog(None);
                }
                if !self.alerts.list.is_empty() {
                    self.delete_all_button(ui, t);
                }
                if crate::widgets::tool_button(ui, t, ph::CLOCK_COUNTER_CLOCKWISE, tr("Show history"), false, 26.0)
                    .clicked()
                {
                    self.alerts.history = true;
                }
                // (One that's on can be turned off with no alerts left, before
                // the next one is made.)
                let any = !self.alerts.list.is_empty();
                if any || self.alerts.quiet || self.alerts.snoozed {
                    let switch = |ui: &mut Ui, id: &str| {
                        let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                        ui.interact(r, ui.id().with(id), Sense::click())
                    };
                    let (quiet, snoozed) = (self.alerts.quiet, self.alerts.snoozed);
                    let (glyph, tip) = match snoozed {
                        true => (ph::MOON_STARS, tr("Resume all")),
                        false => (ph::MOON, tr("Snooze all")),
                    };
                    if any || snoozed {
                        let r = switch(ui, "snooze-all");
                        if crate::widgets::live_button(ui, t, r, glyph, tip, snoozed, 1.0).clicked() {
                            self.alerts.set_snoozed(&mut self.store, !snoozed);
                        }
                    }
                    let (glyph, tip) = match quiet {
                        true => (ph::SPEAKER_SLASH, tr("Turn sounds back on")),
                        false => (ph::SPEAKER_HIGH, tr("Quiet: alerts fire without a sound")),
                    };
                    if any || quiet {
                        let r = switch(ui, "quiet-all");
                        if crate::widgets::live_button(ui, t, r, glyph, tip, quiet, 1.0).clicked() {
                            self.alerts.set_quiet(&mut self.store, !quiet);
                        }
                    }
                }
            });
        });
        ui.add_space(6.0);
        if history {
            self.alert_history(ui, t);
            return;
        }
        if self.alerts.list.is_empty() {
            crate::widgets::empty_state(ui, t, crate::icons::ph::ALARM, tr("No alerts yet"));
            return;
        }
        let mut edit = None;
        let mut delete = None;
        let mut toggle = None;
        let mut sound = None;
        let mut clicked = None;
        let now = now_ms();
        // ↑ ↓ walk the alerts, Enter shows the chart.
        let (mut keys, nav) = crate::listnav::List::<i64>::begin(
            ui,
            egui::Id::new("alerts-keys"),
            ui.available_rect_before_wrap(),
            crate::listnav::Claim::default(),
        );
        let entered = nav
            .enter
            .and_then(|id| self.alerts.list.iter().find(|(a, _)| a.id == id))
            .filter(|(a, _)| !a.symbol.is_empty())
            .map(|(a, _)| (a.id, a.symbol.clone()));
        egui::ScrollArea::vertical().id_salt("alerts-list").show(ui, |ui| {
            // Rounded rows that light up under the pointer, as the
            // watchlist's; no rules between them.
            ui.spacing_mut().item_spacing.y = 2.0;
            for (a, _) in self.alerts.list.iter().rev() {
                // One line for each condition.
                let more = a.more.len() as f32 * 17.0;
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 70.0 + more), Sense::click());
                keys.row(ui, t, a.id, r, false);
                let p = ui.painter();
                // Pointer inside, not `hovered()`: the buttons would steal it.
                let inside = ui.rect_contains_pointer(r);
                // A click shows its chart (a watchlist alert has no one symbol).
                if inside && !a.symbol.is_empty() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let hover = crate::motion::hover_if(&resp, inside);
                p.rect_filled(
                    r,
                    CornerRadius::same(8),
                    crate::motion::with_alpha(t.hover_wash(), hover),
                );
                let (state, c) = if a.expired(now) {
                    (tr("Expired"), t.text3)
                } else if a.active && !self.alerts.snoozed {
                    (tr("Active"), t.pos)
                } else if is_triggered(a, now) {
                    (tr("Triggered"), t.warn)
                } else {
                    (tr("Snoozed"), t.text3)
                };
                // Its message (else its name), what it watches with the
                // ticker, then its state: each line its own step down, with
                // room above and below. With neither, the ticker is the title.
                let (y1, y2, y3) = (r.top() + 19.0, r.top() + 38.0, r.top() + 55.0 + more);
                let dot = crate::motion::tween_color(ui.ctx(), ui.id().with((a.id, "dot")), c, 0.25);
                p.circle_filled(pos2(r.left() + 13.0, y1), 3.5, dot);
                let ticker = a.symbol.rsplit(':').next().unwrap_or(&a.symbol);
                let (name, what) = match title(a) {
                    Some(m) => (m.to_string(), condition_on(ticker, &a.condition)),
                    None => (ticker.to_string(), condition(&a.condition)),
                };
                let what = match interval(a).filter(|_| !a.several()) {
                    Some(tf) => format!("{what} · {tf}"),
                    None => what,
                };
                // Clear of the buttons that show on hover.
                let room = r.width() - 28.0 - if inside { 112.0 } else { 8.0 };
                let font = theme::medium(13.5);
                let name = crate::format::elide_to(p, &name, &font, room);
                p.text(pos2(r.left() + 26.0, y1), Align2::LEFT_CENTER, name, font, t.text);
                let font = theme::regular(12.5);
                let rest = a.more.iter().map(|m| condition(&m.condition));
                for (k, what) in std::iter::once(what).chain(rest).enumerate() {
                    let what = crate::format::elide_to(p, &what, &font, r.width() - 34.0);
                    let at = pos2(r.left() + 26.0, y2 + k as f32 * 17.0);
                    p.text(at, Align2::LEFT_CENTER, what, font.clone(), t.text2);
                }
                let failed = a.failures.first().map(|f| {
                    let more = a.failures.len() - 1;
                    let one = format!("{} {}: {}", crate::icons::ph::WARNING, tr(&f.channel), trm(&f.reason));
                    if more > 0 { format!("{one} +{more}") } else { one }
                });
                let (line, c) = match (self.alerts.watcher.error(a.id), failed) {
                    _ if a.active && !self.alerts.snoozed && self.waits_for_interval(a) => {
                        (trf!("Paused until the chart is back on {}", a.tf), t.warn)
                    }
                    (Some(e), _) if a.active && !self.alerts.snoozed => (trm(e).into_owned(), t.warn),
                    // A way of telling you that didn't work last time (issue #44).
                    (_, Some(f)) => (f, t.warn),
                    _ => {
                        // The interval several share, with their trigger.
                        let mut freq = tr(a.freq.name()).to_string();
                        if let Some(tf) = interval(a).filter(|_| a.several()) {
                            freq = format!("{freq} · {tf}");
                        }
                        (trf!("{state} · {} · fired {}×", freq, a.fired), t.text3)
                    }
                };
                if !a.failures.is_empty() {
                    let tip: Vec<String> = a
                        .failures
                        .iter()
                        .map(|f| {
                            let when = jiff::Timestamp::from_millisecond(f.time)
                                .map(|ts| crate::i18n::date(&ts.to_zoned(jiff::tz::TimeZone::system()), "%-d %b %H:%M"))
                                .unwrap_or_default();
                            format!("{}: {} · {when}", tr(&f.channel), trm(&f.reason))
                        })
                        .collect();
                    resp.clone().tip(tip.join("\n"));
                }
                p.text(
                    pos2(r.left() + 26.0, y3),
                    Align2::LEFT_CENTER,
                    line,
                    theme::regular(11.5),
                    c,
                );
                if hover > 0.0 {
                    // Sound, snooze, edit and delete, on hover. One that
                    // ended by itself (triggered, expired) starts again.
                    let snooze = match a.active {
                        true => (ph::MOON, tr("Snooze"), 0),
                        false if a.expired(now) || is_triggered(a, now) => (ph::PLAY, tr("Resume"), 0),
                        false => (ph::MOON_STARS, tr("Resume"), 0),
                    };
                    let sounds = match a.sound {
                        true => (ph::SPEAKER_HIGH, tr("Quiet: fires without a sound"), 3),
                        false => (ph::SPEAKER_SLASH, tr("Turn its sound on"), 3),
                    };
                    let mut x = r.right() - 4.0;
                    for (glyph, tip, what) in [
                        (ph::TRASH, tr("Delete"), 2),
                        (ph::PENCIL_SIMPLE, tr("Edit"), 1),
                        snooze,
                        sounds,
                    ] {
                        // (While they're all snoozed, only the switch above
                        // wakes them: this one would change nothing to see.)
                        if what == 0 && self.alerts.snoozed {
                            continue;
                        }
                        let br = egui::Rect::from_center_size(pos2(x - 13.0, y1), vec2(26.0, 26.0));
                        x -= 28.0;
                        let b = ui.interact(br, ui.id().with((a.id, what)), Sense::click());
                        if crate::widgets::live_button(ui, t, b, glyph, tip, false, hover).clicked() {
                            match what {
                                0 => toggle = Some(a.id),
                                1 => edit = Some(a.id),
                                3 => sound = Some(a.id),
                                _ => delete = Some(a.id),
                            }
                        }
                    }
                }
                if resp.double_clicked() {
                    edit = Some(a.id);
                } else if resp.clicked() && !a.symbol.is_empty() {
                    clicked = Some((a.id, a.symbol.clone()));
                }
            }
            keys.end(ui);
        });
        if let Some((id, symbol)) = entered {
            self.open_alert_chart(id, &symbol);
        }
        // A click shows the alert's chart, but only once a double-click
        // can't follow: that edits the alert, and shouldn't also open a
        // workspace behind the dialog.
        let time = ui.input(|i| i.time);
        let wait = ui.ctx().options(|o| o.input_options.max_double_click_delay);
        let pass = ui.ctx().cumulative_pass_nr();
        if pass > self.alerts.list_pass + 1 {
            self.alerts.open_soon = None;
        }
        self.alerts.list_pass = pass;
        if edit.is_some() {
            self.alerts.open_soon = None;
        } else if let Some((id, symbol)) = clicked {
            self.alerts.open_soon = Some((id, symbol, time));
        }
        if let Some((_, _, at)) = &self.alerts.open_soon {
            let left = at + wait - time;
            if left > 0.0 {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
            } else if let Some((id, symbol, _)) = self.alerts.open_soon.take() {
                self.open_alert_chart(id, &symbol);
            }
        }
        if let Some(id) = toggle
            && let Some((a, _)) = self.alerts.list.iter().find(|(a, _)| a.id == id)
        {
            let mut a = a.clone();
            a.active = !a.active;
            if a.active && a.expired(now) {
                a.expires = None;
            }
            self.save_alert(a);
        }
        if let Some(id) = sound
            && let Some((a, _)) = self.alerts.list.iter().find(|(a, _)| a.id == id)
        {
            let mut a = a.clone();
            a.sound = !a.sound;
            if !a.sound {
                crate::sound::stop(id);
            }
            self.save_alert(a);
        }
        if let Some(id) = edit
            && let Some((a, _)) = self.alerts.list.iter().find(|(a, _)| a.id == id)
        {
            self.open_alert_dialog(Some(a.clone()));
        }
        if let Some(id) = delete {
            self.delete_alert(id);
        }
    }

    /// What fired, newest first: the alert's name and when, then its message.
    fn alert_history(&mut self, ui: &mut Ui, t: &Theme) {
        if self.alerts.log.is_empty() {
            crate::widgets::empty_state(
                ui,
                t,
                crate::icons::ph::CLOCK_COUNTER_CLOCKWISE,
                tr("Nothing has fired yet"),
            );
            return;
        }
        const ROW: f32 = 52.0;
        let tz = self.chart.tz.clone();
        let n = self.alerts.log.len();
        let mut open = None;
        // ↑ ↓ walk what fired, Enter shows its chart.
        let (mut keys, nav) = crate::listnav::List::<usize>::begin(
            ui,
            egui::Id::new("alert-history-keys"),
            ui.available_rect_before_wrap(),
            crate::listnav::Claim::default(),
        );
        if let Some(f) = nav.enter.and_then(|k| self.alerts.log.get(k))
            && !f.symbol.is_empty()
        {
            open = Some((f.alert_id, f.symbol.clone()));
        }
        keys.order((0..n).collect());
        egui::ScrollArea::vertical()
            .id_salt("alert-history")
            .auto_shrink([false; 2])
            .show_rows(ui, ROW, n, |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let start = range.start;
                let mut first = None;
                for k in range {
                    let f = &self.alerts.log[k];
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                    first.get_or_insert(r);
                    keys.row(ui, t, k, r, false);
                    let p = ui.painter();
                    p.rect_filled(
                        r,
                        CornerRadius::same(8),
                        crate::motion::with_alpha(t.hover_wash(), crate::motion::hover(&resp)),
                    );
                    let time = jiff::Timestamp::from_millisecond(f.time)
                        .map(|ts| crate::i18n::date(&ts.to_zoned(tz.clone()), "%d %b %H:%M:%S"))
                        .unwrap_or_default();
                    let (y1, y2) = (r.top() + 17.0, r.top() + 36.0);
                    let small = theme::regular(11.5);
                    let tw = p.layout_no_wrap(time.clone(), small.clone(), t.text3).size().x;
                    p.text(pos2(r.right() - 10.0, y1), Align2::RIGHT_CENTER, time, small, t.text3);
                    let font = theme::medium(13.5);
                    let name = crate::format::elide_to(p, &f.name, &font, r.width() - tw - 30.0);
                    p.text(pos2(r.left() + 10.0, y1), Align2::LEFT_CENTER, name, font, t.text);
                    let font = theme::regular(12.5);
                    let message = shown(&f.symbol, &f.message);
                    let what = crate::format::elide_to(p, &message, &font, r.width() - 20.0);
                    p.text(pos2(r.left() + 10.0, y2), Align2::LEFT_CENTER, &what, font, t.text2);
                    // A click shows its chart; cut short, the whole message
                    // on hover. A line kept without its symbol opens nothing.
                    let opens = !f.symbol.is_empty();
                    let tip = if what != message {
                        Some(message)
                    } else {
                        opens.then(|| tr("Open chart").to_string())
                    };
                    let resp = match tip {
                        Some(tip) => resp.tip(tip),
                        None => resp,
                    };
                    if opens {
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.clicked() {
                            open = Some((f.alert_id, f.symbol.clone()));
                        }
                    }
                }
                if let Some(first) = first {
                    keys.scroll_rows(ui, start, first, ROW);
                }
                keys.end(ui);
            });
        if let Some((id, symbol)) = open {
            self.open_alert_chart(id, &symbol);
        }
    }
}

/// A line's condition where its drawing is now, if it moved.
fn followed(c: &Condition, drawings: &[crate::chart::draw::Drawing]) -> Condition {
    let Condition::Line { op, drawing, .. } = c else {
        return c.clone();
    };
    let on = drawing.and_then(|id| drawings.iter().find(|d| d.id == id));
    on.and_then(|d| line_condition(d, *op)).unwrap_or_else(|| c.clone())
}

/// A line drawing as an alert condition (`None` for other tools).
pub fn line_condition(d: &crate::chart::draw::Drawing, op: opentern_engine::alerts::Op) -> Option<Condition> {
    let (a, b) = (d.pts.first()?, d.pts.get(1).or(d.pts.first())?);
    let (extend, t1, p1, t2, p2) = match d.tool {
        Tool::TrendLine => (false, a.t, a.p, b.t, b.p),
        Tool::Ray | Tool::ExtendedLine => (true, a.t, a.p, b.t, b.p),
        Tool::HorizontalLine | Tool::HorizontalRay => (true, 0, a.p, 1, a.p),
        _ => return None,
    };
    Some(Condition::Line {
        op,
        t1,
        p1,
        t2,
        p2,
        extend,
        drawing: Some(d.id),
    })
}

#[cfg(test)]
mod tests {

    #[test]
    fn email_errors_are_plain() {
        let to = EmailTo {
            host: "smtp.example.invalid".into(),
            port: 587,
            user: "not an address".into(),
            to: "you@example.com".into(),
        };
        let e = send_email(&to, "pw", "s", "b").unwrap_err();
        assert!(e.contains("isn't an email address"), "{e}");
    }

    use super::*;

    #[test]
    fn failure_reasons_are_short_and_keep_no_secret() {
        assert_eq!(http_reason(&ureq::Error::StatusCode(502)), "HTTP 502");
        assert_eq!(http_reason(&ureq::Error::HostNotFound), "Host not found");
        let refused = ureq::Error::Io(std::io::Error::from(std::io::ErrorKind::ConnectionRefused));
        assert_eq!(http_reason(&refused), "Connection refused");
        assert_eq!(clip("\n  first line\nsecond"), "first line");
        let long = "x".repeat(200);
        assert_eq!(clip(&long).chars().count(), 80);
        // Telegram's own words, with the token taken out.
        let token = "123:SECRET";
        assert!(!clip(&format!("Unauthorized for bot{token}").replace(token, "…")).contains("SECRET"));
    }

    fn above(price: f64) -> Alert {
        Alert {
            symbol: "BINANCE:BTCUSDT".into(),
            condition: Condition::Price {
                op: opentern_engine::alerts::Op::Crossing,
                value: price,
            },
            freq: Freq::EveryTime,
            active: true,
            sound: true,
            webhook: "https://example.invalid/hook".into(),
            ..Alert::default()
        }
    }

    /// Quiet takes only the sound away: it fires, is logged, and goes to
    /// the webhook as before.
    #[test]
    fn quiet_alerts_still_fire_and_are_sent() {
        let mut d = crate::drive::Driver::new("alert-quiet");
        d.app.save_alert(above(100.0));
        let (tx, rx) = unbounded();
        d.app.alerts.tx = Some(tx);
        let fire = |d: &mut crate::drive::Driver| {
            d.app.fire_alert(0, String::new(), None);
            rx.recv().unwrap()
        };
        assert!(fire(&mut d).sound.is_some());
        d.app.alerts.set_quiet(&mut d.app.store, true);
        let sent = fire(&mut d);
        assert!(sent.sound.is_none() && sent.webhook.ends_with("/hook"));
        assert_eq!((d.app.alerts.log.len(), d.app.alerts.list[0].0.fired), (2, 2));
        // Kept for the next launch, and the background process.
        let again = Alerts::load(&d.app.store, d.app.scripts_dir());
        assert!(again.quiet && !again.snoozed);
        // One alert of its own.
        d.app.alerts.set_quiet(&mut d.app.store, false);
        let mut a = d.app.alerts.list[0].0.clone();
        a.sound = false;
        d.app.save_alert(a);
        assert!(fire(&mut d).sound.is_none());
    }

    /// Snoozed, nothing is watched; woken, what crossed meanwhile doesn't
    /// fire, and what crosses after does.
    #[test]
    fn snoozed_alerts_wake_up_fresh() {
        let mut d = crate::drive::Driver::new("alert-snooze");
        d.app.save_alert(above(100.0));
        let look = |d: &mut crate::drive::Driver, price: f64| {
            let see = |_: &Alert, _: &mut crate::watcher::Watcher, now| {
                crate::watcher::Probe::Values(price, 100.0, crate::watcher::OnBar::open(now))
            };
            d.app.alerts.evaluate(&mut d.app.store, see).len()
        };
        assert_eq!((look(&mut d, 90.0), look(&mut d, 110.0)), (0, 1));
        d.app.alerts.set_snoozed(&mut d.app.store, true);
        assert_eq!((look(&mut d, 90.0), look(&mut d, 110.0), look(&mut d, 90.0)), (0, 0, 0));
        d.frame(vec![]);
        assert!(d.app.alerts.watcher.symbols().next().is_none(), "nothing is followed");
        d.app.alerts.set_snoozed(&mut d.app.store, false);
        assert_eq!((look(&mut d, 110.0), look(&mut d, 90.0)), (0, 1));
    }

    /// The switches above the list and the buttons on a row.
    #[test]
    fn the_panels_buttons_do_what_they_say() {
        use crate::icons::ph;
        let mut d = crate::drive::Driver::new("alert-buttons");
        d.app.save_alert(above(1.0));
        d.app.layout.widget = Some(crate::shell::Widget::Alerts);
        for _ in 0..12 {
            d.frame(vec![]);
        }
        let press = |d: &mut crate::drive::Driver, at: egui::Pos2| {
            d.click(at);
            for _ in 0..40 {
                d.frame(vec![]);
            }
        };
        // Snooze all and Quiet are left of History, 26 wide each.
        let history = d.text_rect(ph::CLOCK_COUNTER_CLOCKWISE).unwrap().center();
        // (The drawing tools have a bin of their own, far to the left.)
        let bins = d.text_rects(ph::TRASH).into_iter().map(|r| r.center().x - history.x);
        let step = bins.filter(|x| *x > 0.0).fold(f32::MAX, f32::min);
        let (snooze, quiet) = (history - vec2(step, 0.0), history - vec2(2.0 * step, 0.0));
        press(&mut d, quiet);
        assert!(d.app.alerts.quiet);
        press(&mut d, snooze);
        assert!(d.app.alerts.snoozed && d.texts().iter().any(|s| s.contains("Snoozed")));
        press(&mut d, snooze);
        press(&mut d, quiet);
        assert!(!d.app.alerts.snoozed && !d.app.alerts.quiet);
        // The row's, under the pointer.
        let row = d
            .text_rects("BTCUSDT")
            .into_iter()
            .max_by(|a, b| a.top().total_cmp(&b.top()));
        d.move_to(row.unwrap().center());
        for _ in 0..12 {
            d.frame(vec![]);
        }
        let moons = d.text_rects(ph::MOON).into_iter();
        let moon = moons.max_by(|a, b| a.top().total_cmp(&b.top())).unwrap().center();
        press(&mut d, moon - vec2(28.0, 0.0));
        assert!(!d.app.alerts.list[0].0.sound);
        press(&mut d, moon);
        assert!(!d.app.alerts.list[0].0.active);
        assert!(d.texts().iter().any(|s| s.contains("Snoozed")));
        // All snoozed: the row has no moon of its own, and what's where it
        // was (Quiet now) leaves the alert on.
        d.app.alerts.list[0].0.active = true;
        d.app.alerts.set_snoozed(&mut d.app.store, true);
        d.move_to(moon + vec2(-90.0, 0.0));
        for _ in 0..40 {
            d.frame(vec![]);
        }
        let list = |d: &mut crate::drive::Driver, s: &str| {
            d.text_rects(s)
                .into_iter()
                .filter(|r| r.center().x > history.x - 3.0 * step)
                .collect::<Vec<_>>()
        };
        assert_eq!(list(&mut d, ph::PENCIL_SIMPLE).len(), 1, "the row's buttons show");
        assert!(list(&mut d, ph::MOON).is_empty());
        press(&mut d, moon);
        assert!(d.app.alerts.list[0].0.active);
        // Issue #169: with no alerts left the switches that are on stay, to
        // turn off; once off they go.
        d.app.alerts.set_quiet(&mut d.app.store, true);
        d.app.alerts.list.clear();
        for _ in 0..12 {
            d.frame(vec![]);
        }
        let on = list(&mut d, ph::MOON_STARS)[0].center();
        press(&mut d, on);
        assert!(!d.app.alerts.snoozed && d.app.alerts.quiet);
        assert!(list(&mut d, ph::MOON).is_empty());
        let on = list(&mut d, ph::SPEAKER_SLASH)[0].center();
        press(&mut d, on);
        assert!(!d.app.alerts.quiet && list(&mut d, ph::SPEAKER_HIGH).is_empty());
        assert_eq!(d.app.panics, 0);
    }

    /// A way of telling the person that failed shows on the alert's row,
    /// and goes once it works again.
    #[test]
    fn a_failed_delivery_shows_on_the_row_until_it_works() {
        let mut d = crate::drive::Driver::new("alert-failure-row");
        d.app.save_alert(Alert {
            symbol: "BINANCE:BTCUSDT".into(),
            message: "Breakout".into(),
            webhook: "https://example.invalid/hook".into(),
            ..Alert::default()
        });
        let id = d.app.alerts.list[0].0.id;
        d.app.layout.widget = Some(crate::shell::Widget::Alerts);
        let fail = |error: Option<&str>| Report {
            alert_id: id,
            channel: "Webhook",
            error: error.map(str::to_string),
        };
        d.app.alerts.record(&mut d.app.store, fail(Some("HTTP 502")));
        d.frame(vec![]);
        let texts = d.texts().join("\n");
        assert!(texts.contains("Webhook: HTTP 502"), "{texts}");
        // Kept with the alert (the background helper's show on opening).
        let saved = d.app.store.alerts();
        assert!(saved.iter().any(|(_, j)| j.contains("HTTP 502")));
        d.app.alerts.record(&mut d.app.store, fail(None));
        d.frame(vec![]);
        let texts = d.texts().join("\n");
        assert!(!texts.contains("HTTP 502"), "{texts}");
        assert!(texts.contains("fired"), "{texts}");
    }

    /// The bin's menu: Delete only triggered takes the once-only alerts
    /// that fired and nothing else (it's off when there are none), Delete
    /// all takes the rest. Gone from the store too.
    #[test]
    fn the_bin_deletes_triggered_alerts_or_all() {
        let mut d = crate::drive::Driver::new("alert-bin-menu");
        let alert = |message: &str, active: bool, fired: u32| Alert {
            symbol: "BINANCE:BTCUSDT".into(),
            message: message.into(),
            active,
            fired,
            freq: Freq::Once,
            // Far off, so nothing fires and no notification covers the bin.
            condition: Condition::Price {
                op: opentern_engine::alerts::Op::Crossing,
                value: 10_000_000.0,
            },
            ..Alert::default()
        };
        d.app.save_alert(alert("Live one", true, 0));
        d.app.save_alert(alert("Went off", false, 1));
        d.app.save_alert(alert("Paused one", false, 0));
        d.app.layout.widget = Some(crate::shell::Widget::Alerts);
        // Past the panel's slide-in, which takes no clicks.
        for _ in 0..30 {
            d.frame(vec![]);
        }
        let messages = |d: &crate::drive::Driver| {
            let mut m: Vec<String> = d.app.alerts.list.iter().map(|(a, _)| a.message.clone()).collect();
            m.sort();
            m
        };
        // The panel's bin: the topmost on the right (the toolbar has one
        // for drawings, and a row shows its own while pointed at).
        let open_menu = |d: &mut crate::drive::Driver| {
            let bin = d
                .text_rects(crate::icons::ph::TRASH)
                .into_iter()
                .filter(|r| r.left() > d.screen.x / 2.0)
                .min_by(|a, b| a.top().total_cmp(&b.top()))
                .expect("the bin");
            // A click toggles it: once more if it was still open.
            for _ in 0..2 {
                d.click(bin.center());
                d.frame(vec![]);
                if d.text_rect(tr("Delete all")).is_some() {
                    return;
                }
            }
        };
        open_menu(&mut d);
        let only = d.text_rect(tr("Delete only triggered")).expect("its menu");
        assert!(d.text_rect(tr("Delete all")).is_some());
        assert!(d.texts().iter().any(|t| t == "1"), "how many fired");
        d.click(only.center());
        d.frame(vec![]);
        assert_eq!(messages(&d), ["Live one", "Paused one"]);
        assert_eq!(d.app.store.alerts().len(), 2, "gone from the store");
        // None left that fired: the item is off, a click does nothing.
        open_menu(&mut d);
        let only = d.text_rect(tr("Delete only triggered")).expect("its menu");
        d.click(only.center());
        d.frame(vec![]);
        assert_eq!(messages(&d), ["Live one", "Paused one"]);
        open_menu(&mut d);
        let all = d.text_rect(tr("Delete all")).expect("its menu");
        d.click(all.center());
        d.frame(vec![]);
        assert!(d.app.alerts.list.is_empty());
        assert!(d.app.store.alerts().is_empty());
        assert_eq!(d.app.panics, 0);
    }

    /// An alert that fired keeps its memory: "once per bar" means once,
    /// though firing saves it (its count).
    #[test]
    fn once_per_bar_fires_once_even_after_saving() {
        let dir = std::env::temp_dir().join(format!("opentern-alerts-once-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = opentern_core::Store::open(&dir).unwrap();
        let mut alerts = Alerts::load(&store, dir.join("scripts"));
        let _ = alerts.save(
            &mut store,
            Alert {
                symbol: "TEST:X".into(),
                tf: "1h".into(),
                condition: Condition::Price {
                    op: opentern_engine::alerts::Op::GreaterThan,
                    value: 10.0,
                },
                freq: Freq::OncePerBar,
                ..Alert::default()
            },
        );
        let bar = 3_600_000;
        let mut fired = 0;
        for price in [11.0, 11.5, 12.0, 12.5] {
            for h in alerts.evaluate(&mut store, |_, _, _| {
                crate::watcher::Probe::Values(price, 10.0, crate::watcher::OnBar::open(bar))
            }) {
                alerts.fire(&mut store, h.i, price, None, h.message, None);
                fired += 1;
            }
        }
        assert_eq!(fired, 1, "fired again in the same bar");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A script that runs over its history again with more to go by (a feed
    /// that came in, older bars) fires nothing for bars that were over: it
    /// used to fire them all.
    #[test]
    fn a_script_run_again_over_history_fires_only_what_is_new() {
        use crate::watcher::{OnBar, Probe, Raised};
        let dir = std::env::temp_dir().join(format!("opentern-alerts-again-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = opentern_core::Store::open(&dir).unwrap();
        let mut alerts = Alerts::load(&store, dir.join("scripts"));
        let script = |freq| Alert {
            symbol: "TEST:X".into(),
            tf: "1h".into(),
            condition: Condition::Script {
                uid: 1,
                study: "S".into(),
                title: None,
            },
            freq,
            ..Alert::default()
        };
        let _ = alerts.save(&mut store, script(Freq::OncePerBar));
        let _ = alerts.save(&mut store, script(Freq::OncePerBarClose));
        // (bar, the chart's bar it came on, whether it had closed)
        let raised = |list: &[(i64, i64, bool)]| {
            list.iter()
                .map(|&(time, at, closed)| Raised {
                    time,
                    at,
                    closed: Some(closed),
                    message: "x".into(),
                    title: String::new(),
                })
                .collect::<Vec<_>>()
        };
        let mut fires = |list: &[(i64, i64, bool)], forming: i64| -> Vec<usize> {
            alerts
                .evaluate(&mut store, |_, _, _| Probe::Script(raised(list), OnBar::open(forming)))
                .iter()
                .map(|h| h.i)
                .collect()
        };
        assert!(fires(&[(3, 3, true), (10, 10, false)], 10).is_empty(), "history");
        // Its history says more now, and so does the bar that's forming.
        let more = [(1, 1, true), (3, 3, true), (8, 8, true), (9, 9, true), (10, 10, false)];
        assert!(fires(&more, 10).is_empty());
        // That bar closes: news for the one that waits for closes.
        let mut next = more;
        next[4].2 = true;
        assert_eq!(fires(&next, 11), [1]);
        assert!(fires(&next, 11).is_empty());
        // A longer interval's bar that's still forming, stamped before both:
        // only when it's over is it news for that one.
        assert_eq!(fires(&[(7, 11, false)], 11), [0]);
        assert_eq!(fires(&[(7, 12, true)], 12), [1]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// "Once per bar close" fires once the market has shut on the bar, with
    /// no next one in, and not again when its close is corrected or the next
    /// bar comes (issue #171).
    #[test]
    fn a_close_fires_when_the_market_shuts() {
        use crate::watcher::{OnBar, Probe, Raised};
        let dir = std::env::temp_dir().join(format!("opentern-alerts-close-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = opentern_core::Store::open(&dir).unwrap();
        let mut alerts = Alerts::load(&store, dir.join("scripts"));
        let alert = |condition| Alert {
            symbol: "TEST:X".into(),
            tf: "1D".into(),
            condition,
            freq: Freq::OncePerBarClose,
            ..Alert::default()
        };
        let op = opentern_engine::alerts::Op::GreaterThan;
        let _ = alerts.save(&mut store, alert(Condition::Price { op, value: 10.0 }));
        let script = Condition::Script {
            uid: 1,
            study: "S".into(),
            title: None,
        };
        let _ = alerts.save(&mut store, alert(script));
        let now = now_ms();
        let open = OnBar {
            time: 5,
            ends: now + 60_000,
            settles: now + 120_000,
        };
        let shut = OnBar { ends: now - 1, ..open };
        let settled = OnBar {
            settles: now - 1,
            ..shut
        };
        // The price, and the script's message with it, on the newest bar.
        let mut look = |price: f64, bar: OnBar| -> (Vec<usize>, Option<i64>) {
            let hits = alerts.evaluate(&mut store, |a, _, _| match a.condition {
                Condition::Price { value, .. } => Probe::Values(price, value, bar),
                _ => {
                    let said = Raised {
                        time: bar.time,
                        at: bar.time,
                        closed: Some(bar.ends < now),
                        message: format!("at {price}"),
                        title: String::new(),
                    };
                    Probe::Script(vec![said], bar)
                }
            });
            (hits.iter().map(|h| h.i).collect(), alerts.next_close)
        };
        assert_eq!(look(11.0, open), (vec![], Some(open.settles)));
        assert_eq!(look(11.0, shut).0, [0; 0], "its closing print isn't in");
        assert_eq!(look(11.5, settled), (vec![0, 1], None), "both, once");
        assert_eq!(look(11.6, settled).0, [0; 0], "a correction is no news");
        let next = OnBar { time: 6, ..open };
        assert_eq!(look(12.0, next).0, [0; 0], "nor is the next bar");
        assert_eq!(look(12.0, OnBar { time: 6, ..settled }).0, [0, 1]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Telegram gets a dot, a headline that says what happened, a box with
    /// where and the price now, and the person's message quoted.
    #[test]
    fn telegram_messages_lead_with_what_happened() {
        use opentern_engine::alerts::{Dir, Op};
        let price = |op, value| Alert {
            symbol: "BINANCE:BTCUSDT".into(),
            tf: "1h".into(),
            condition: Condition::Price { op, value },
            ..Alert::default()
        };
        let t = telegram_text(&price(Op::Crossing, 45627.68), 45712.3, Some(2.413), "", None);
        assert_eq!(
            t,
            "🟢 <b>BTCUSDT</b> crossed up <b>45,627.68</b>\n\
             <code>now:       45,712.30</code>\n\
             <code>today:     ▲ +2.41%</code>\n\
             <code>exchange:  BINANCE</code>"
        );
        let t = telegram_text(
            &price(Op::Crossing, 44900.0),
            44862.15,
            None,
            "Watch <the> 4h & more",
            None,
        );
        assert!(t.starts_with("🔴 <b>BTCUSDT</b> crossed down <b>44,900.00</b>"), "{t}");
        assert!(t.ends_with("BINANCE</code>\nWatch &lt;the&gt; 4h &amp; more"), "{t}");
        assert!(!t.contains("today"), "no change known: {t}");
        let rsi = Alert {
            symbol: "BINANCE:ETHUSDT".into(),
            tf: "4h".into(),
            condition: Condition::Plot {
                uid: 1,
                study: "RSI".into(),
                plot: 0,
                title: "RSI".into(),
                op: Op::GreaterThan,
                value: Some(70.0),
            },
            ..Alert::default()
        };
        let t = telegram_text(&rsi, 2486.1, None, "", None);
        assert!(t.starts_with("🟢 <b>ETHUSDT</b> RSI is above <b>70</b>"), "{t}");
        assert!(t.contains("<code>interval:  4h</code>"), "{t}");
        let mv = Alert {
            symbol: "BINANCE:SOLUSDT".into(),
            condition: Condition::Move {
                dir: Dir::Down,
                pct: 5.0,
                bars: 1,
            },
            ..Alert::default()
        };
        let t = telegram_text(&mv, 94.2, None, "", Some("Crypto"));
        assert!(t.starts_with("🔴 <b>SOLUSDT</b> moving down 5% in 1 bar"), "{t}");
        assert!(t.contains("<code>list:      Crypto</code>"), "{t}");
    }

    /// A watchlist alert on a change in %: each symbol is watched on its
    /// own, and only the one that moved fires, named in the log.
    #[test]
    fn a_watchlist_alert_fires_per_symbol() {
        use opentern_core::{Bar, Symbol};
        use opentern_engine::alerts::{Dir, ListTarget};
        let dir = std::env::temp_dir().join(format!("opentern-alerts-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = opentern_core::Store::open(&dir).unwrap();
        let mut alerts = Alerts::load(&store, dir.join("scripts"));
        let syms = vec![Symbol::bare("TEST:AAA"), Symbol::bare("TEST:BBB")];
        let _ = alerts.save(
            &mut store,
            Alert {
                tf: "1D".into(),
                condition: Condition::Move {
                    dir: Dir::Up,
                    pct: 5.0,
                    bars: 1,
                },
                freq: Freq::OncePerBar,
                list: Some(ListTarget {
                    name: "Mine".into(),
                    symbols: syms.clone(),
                }),
                ..Alert::default()
            },
        );
        let sent = std::cell::RefCell::new(Vec::new());
        let list: Vec<Alert> = alerts.list.iter().map(|(a, _)| a.clone()).collect();
        alerts.watcher.sync(list.iter(), &|r| sent.borrow_mut().push(r));
        let sessions: Vec<(u64, String)> = sent
            .borrow()
            .iter()
            .filter_map(|r| match r {
                opentern_data::Request::Open { chart, symbol, .. } => Some((*chart, symbol.id.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(sessions.len(), 2, "a session per symbol");
        let day = 86_400_000;
        let now = now_ms() / day * day;
        let bar = |t: i64, c: f64| Bar {
            time: t,
            open: c,
            high: c,
            low: c,
            close: c,
            quote_volume: None,
            volume: 1.0,
        };
        for (session, id) in &sessions {
            // AAA up 8% today, BBB up 1%.
            let today = if id == "TEST:AAA" { 108.0 } else { 101.0 };
            alerts.watcher.apply(opentern_data::Event::Bars {
                chart: *session,
                bars: vec![bar(now - day, 100.0), bar(now, today)],
                complete: true,
            });
            alerts.watcher.apply(opentern_data::Event::Status {
                chart: *session,
                status: opentern_data::hub::Status::Live,
            });
        }
        let hits = alerts.evaluate(&mut store, |a, w, now| w.probe(a, now));
        let on: Vec<_> = hits.iter().map(|h| h.symbol.clone()).collect();
        assert_eq!(on, [Some("TEST:AAA".to_string())]);
        let f = alerts.fire(
            &mut store,
            hits[0].i,
            108.0,
            None,
            String::new(),
            hits[0].symbol.as_deref(),
        );
        assert_eq!(f.symbol, "TEST:AAA");
        assert!(f.message.starts_with("AAA — Moving up 5%"), "{}", f.message);
        // The alert itself still covers the whole list.
        assert!(alerts.list[0].0.symbol.is_empty());
        assert_eq!(alerts.list[0].0.list.as_ref().unwrap().symbols.len(), 2);
        // Once per bar: not again today.
        assert!(alerts.evaluate(&mut store, |a, w, now| w.probe(a, now)).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A price alert told to watch extended hours goes by the night's price
    /// where the bars have none (Yahoo's), and one told not to doesn't.
    #[test]
    fn a_price_alert_hears_the_night() {
        use opentern_core::calendar::Extended;
        use opentern_data::{Event, Request, hub::Status, yahoo::Ext};
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        // The day closed at 100; at 23:30 New York it trades at 104.
        let (close, now) = (ms("2026-12-23T20:55:00Z"), ms("2026-12-24T04:30:00Z"));
        let alert = |id, ext| Alert {
            id,
            symbol: "NASDAQ:AAPL".into(),
            tf: "5m".into(),
            condition: Condition::Price {
                op: opentern_engine::alerts::Op::GreaterThan,
                value: 103.0,
            },
            ext,
            ..Alert::default()
        };
        let mut w = crate::watcher::Watcher::new(std::env::temp_dir());
        let list = [alert(1, Some(true)), alert(2, Some(false)), alert(3, None)];
        let sent = std::cell::RefCell::new(Vec::new());
        w.sync(list.iter(), &|r| sent.borrow_mut().push(r));
        let feeds: Vec<(u64, bool)> = sent
            .borrow()
            .iter()
            .filter_map(|r| match r {
                Request::Open { chart, ext, .. } => Some((*chart, *ext)),
                _ => None,
            })
            .collect();
        assert_eq!(feeds.len(), 2, "one with extended hours, one without");
        assert_eq!(feeds.iter().filter(|f| f.1).count(), 1);
        for (chart, _) in feeds {
            let bar = opentern_core::Bar {
                time: close,
                open: 100.0,
                high: 100.0,
                low: 100.0,
                close: 100.0,
                quote_volume: None,
                volume: 1.0,
            };
            w.apply(Event::Bars {
                chart,
                bars: vec![bar],
                complete: true,
            });
            w.apply(Event::Status {
                chart,
                status: Status::Live,
            });
        }
        let mut sees = |k: usize| match w.probe(&list[k], now) {
            crate::watcher::Probe::Values(price, _, bar) => (price, bar.time),
            _ => panic!("nothing seen"),
        };
        assert_eq!(sees(0), (100.0, close), "not traded tonight");
        w.apply(Event::Extended {
            id: "NASDAQ:AAPL".into(),
            ext: Some(Ext {
                session: Extended::Night,
                price: 104.0,
                base: 100.0,
                at: now,
            }),
        });
        let mut sees = |k: usize| match w.probe(&list[k], now) {
            crate::watcher::Probe::Values(price, _, bar) => (price, bar.time),
            _ => panic!("nothing seen"),
        };
        assert_eq!(sees(0), (104.0, now));
        assert_eq!(sees(1).0, 100.0);
        assert_eq!(sees(2).0, 100.0);
        assert_eq!(w.extended_symbols().len(), 1);
    }

    /// A study alert is answered by the chart only while the chart shows
    /// the alert's interval; on another one the watcher answers on the
    /// alert's own bars (issue #52: switching the chart to 5 minutes used
    /// to judge a 1-hour RSI alert on 5-minute RSI).
    #[test]
    fn a_study_alert_keeps_its_interval_when_the_chart_changes() {
        use opentern_core::Timeframe;
        let mut d = crate::drive::Driver::new("alerts-study-interval");
        d.app.add_study(opentern_series::builtins::by_id("rsi").unwrap());
        d.wait(|a| a.chart.status == opentern_data::hub::Status::Live);
        let uid = d.app.chart.studies.last().unwrap().uid;
        let tf = d.app.chart.tf;
        let plot = Alert {
            symbol: d.app.chart.symbol.id.clone(),
            tf: tf.label(),
            condition: Condition::Plot {
                uid,
                study: "RSI".into(),
                plot: 0,
                title: "RSI".into(),
                op: opentern_engine::alerts::Op::GreaterThan,
                value: Some(70.0),
            },
            ..Alert::default()
        };
        let script = Alert {
            condition: Condition::Script {
                uid,
                study: "RSI".into(),
                title: None,
            },
            ..plot.clone()
        };
        assert!(d.app.on_chart(&plot) && d.app.on_chart(&script));
        let other = ["5m", "1h", "1D"]
            .into_iter()
            .filter_map(Timeframe::parse)
            .find(|t| *t != tf)
            .unwrap();
        d.app.set_interval(other);
        d.wait(|a| a.chart.tf == other && a.chart.status == opentern_data::hub::Status::Live);
        assert!(
            d.app.chart.studies.iter().any(|s| s.uid == uid),
            "the study stays on the chart"
        );
        assert!(!d.app.on_chart(&plot) && !d.app.on_chart(&script));
        // A built-in runs in the watcher: nothing waits for the chart.
        assert!(!d.app.waits_for_interval(&plot));
        d.app.set_interval(tf);
        d.wait(|a| a.chart.tf == tf && a.chart.status == opentern_data::hub::Status::Live);
        assert!(d.app.on_chart(&plot) && d.app.on_chart(&script));
    }

    /// A Python study's alert can't move to the watcher: while the chart
    /// shows another interval it waits, and its row says until when.
    #[test]
    fn a_python_alert_waits_for_its_interval() {
        use opentern_core::Timeframe;
        if opentern_script::python::interpreter().is_none() {
            eprintln!("no Python; skipping");
            return;
        }
        let mut d = crate::drive::Driver::new("alerts-python-interval");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("up.py"),
            "from opentern import *\nindicator('Up')\ndef compute(bars):\n    plot(bars.close, 'Close')\n",
        )
        .unwrap();
        d.app.add_script("up.py");
        d.wait(|a| a.chart.studies.iter().any(|s| s.meta().id == "py:up.py"));
        d.wait(|a| a.chart.status == opentern_data::hub::Status::Live);
        let uid = d
            .app
            .chart
            .studies
            .iter()
            .find(|s| s.meta().id == "py:up.py")
            .unwrap()
            .uid;
        let tf = d.app.chart.tf;
        let a = Alert {
            symbol: d.app.chart.symbol.id.clone(),
            tf: tf.label(),
            condition: Condition::Plot {
                uid,
                study: "Up".into(),
                plot: 0,
                title: "Close".into(),
                op: opentern_engine::alerts::Op::GreaterThan,
                value: Some(1e12),
            },
            active: true,
            ..Alert::default()
        };
        assert!(d.app.on_chart(&a) && !d.app.waits_for_interval(&a));
        let other = ["5m", "1h", "1D"]
            .into_iter()
            .filter_map(Timeframe::parse)
            .find(|t| *t != tf)
            .unwrap();
        d.app.set_interval(other);
        d.wait(|a| a.chart.tf == other);
        assert!(!d.app.on_chart(&a) && d.app.waits_for_interval(&a));
        d.app.set_interval(tf);
        d.wait(|a| a.chart.tf == tf && a.chart.status == opentern_data::hub::Status::Live);
        assert!(d.app.on_chart(&a) && !d.app.waits_for_interval(&a));
        assert_eq!(d.app.panics, 0);
    }

    /// A price alert counted per bar is the chart's only on its own
    /// interval; else the watcher counts the alert's real bars.
    #[test]
    fn once_per_bar_counts_the_alerts_own_bars() {
        let d = crate::drive::Driver::new("alert-own-bars");
        let tf = d.app.chart.tf.label();
        let a = |freq, tf: &str| Alert {
            symbol: d.app.chart.symbol.id.clone(),
            tf: tf.into(),
            freq,
            ..Alert::default()
        };
        let other = if tf == "1W" { "1D" } else { "1W" };
        for freq in [Freq::OncePerBar, Freq::OncePerBarClose] {
            assert!(d.app.on_chart(&a(freq, &tf)) && !d.app.on_chart(&a(freq, other)));
        }
        for freq in [Freq::Once, Freq::EveryTime] {
            assert!(d.app.on_chart(&a(freq, &tf)) && d.app.on_chart(&a(freq, other)));
        }
    }

    /// Closing the window waits for alerts still being sent, but not for
    /// ever (issue #70).
    #[test]
    fn closing_waits_for_sends_under_way() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};
        let sent = std::sync::Arc::new(AtomicBool::new(false));
        let s = sent.clone();
        *super::SENDING.lock().unwrap() = Some(std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            s.store(true, Ordering::SeqCst);
        }));
        super::finish_sending(Duration::from_secs(10));
        assert!(sent.load(Ordering::SeqCst), "waited for it");
        // One that hangs is given up on.
        *super::SENDING.lock().unwrap() = Some(std::thread::spawn(|| std::thread::sleep(Duration::from_secs(30))));
        let t = Instant::now();
        super::finish_sending(Duration::from_millis(200));
        assert!(t.elapsed() < Duration::from_secs(5));
    }

    /// What fired opens its chart in a new workspace, never over the one in
    /// use: a history row, the alert's card and the alert's row all show it;
    /// a chart already showing it is reused, not opened again. An
    /// indicator's alert brings its interval, a price alert takes the
    /// chart's.
    #[test]
    fn what_fired_opens_its_chart() {
        use opentern_engine::alerts::Op;
        let mut d = crate::drive::Driver::new("alert-opens-chart");
        d.app.layout.widget = Some(crate::shell::Widget::Alerts);
        d.frame(vec![]);
        let pick = |t: &str| {
            opentern_core::starter_watchlist()
                .into_iter()
                .find(|s| s.ticker() == t)
                .unwrap()
        };
        let (eth, btc, sol) = (pick("ETHUSDT"), pick("BTCUSDT"), pick("SOLUSDT"));
        let (h1, h4) = (Timeframe::parse("1h").unwrap(), Timeframe::parse("4h").unwrap());
        let alert = |sym: &opentern_core::Symbol, message: &str, condition: Condition| Alert {
            symbol: sym.id.clone(),
            tf: "4h".into(),
            message: message.into(),
            condition,
            sym: Some(sym.clone()),
            ..Default::default()
        };
        let rsi = Condition::Plot {
            uid: 1,
            study: "RSI".into(),
            plot: 0,
            title: "RSI".into(),
            op: Op::CrossingUp,
            value: Some(70.0),
        };
        let level = Condition::Price {
            op: Op::Crossing,
            value: 1.0,
        };
        d.app.save_alert(alert(&eth, "ETH momentum", rsi));
        let id = d.app.alerts.list.last().unwrap().0.id;
        d.app.open_symbol(btc.clone());
        d.app.set_interval(h1);
        let settle = |d: &mut crate::drive::Driver| {
            for _ in 0..3 {
                d.frame(vec![]);
            }
        };
        settle(&mut d);
        // Past the double-click window (the driver's clock: 1/60 s a frame).
        let settle_long = |d: &mut crate::drive::Driver| {
            for _ in 0..30 {
                d.frame(vec![]);
            }
        };
        // Back to the workspace in use, which must still show BTCUSDT 1h.
        let home = |d: &mut crate::drive::Driver| {
            d.app.switch_workspace(0);
            settle(d);
            assert_eq!(d.app.chart.symbol.id, btc.id, "the workspace in use is untouched");
            assert_eq!(d.app.chart.tf, h1);
        };
        let shown = |d: &crate::drive::Driver, sym: &opentern_core::Symbol, tf, workspaces| {
            assert_eq!(d.app.chart.symbol.id, sym.id);
            assert_eq!(d.app.chart.tf, tf);
            assert_eq!(d.app.ws.list.len(), workspaces);
            assert_ne!(d.app.ws.current, 0);
        };
        // A history row: a new workspace.
        d.app.alerts.history = true;
        d.app.alerts.log.insert(
            0,
            Fired {
                alert_id: id,
                name: "ETH fired".into(),
                symbol: eth.id.clone(),
                time: 1_764_000_000_000,
                message: "RSI crossing up 70".into(),
            },
        );
        settle(&mut d);
        let row = d.text_rect("ETH fired").expect("history row");
        d.click(row.center());
        shown(&d, &eth, h4, 2);
        // Again: that workspace, not another one.
        d.click(row.center());
        shown(&d, &eth, h4, 2);
        // The card, from the workspace in use.
        home(&mut d);
        d.app.alerts.history = false;
        d.app
            .notify_alert_fired("ETH card", "RSI crossing up 70", None, (id, eth.id.clone()));
        // A card shows from its second frame (it's measured first).
        d.frame(vec![]);
        let card = d.text_rect("ETH card").expect("card");
        d.click(card.center());
        shown(&d, &eth, h4, 2);
        assert!(d.text_rect("ETH card").is_none(), "put away");
        // The alert's row, once a double-click (which edits it) can't
        // follow; a double-click edits it without opening anything.
        home(&mut d);
        let row = d.text_rect("ETH momentum").expect("alert row");
        // Well after the card's click, or egui counts a triple-click.
        settle_long(&mut d);
        d.click(row.center());
        d.click(row.center());
        settle_long(&mut d);
        assert_eq!(d.app.ws.current, 0, "editing opens no workspace");
        assert!(d.app.modal.is_some(), "the edit dialog");
        d.app.modal = None;
        d.frame(vec![]);
        d.click(row.center());
        assert_eq!(d.app.ws.current, 0, "not before a double-click could follow");
        settle_long(&mut d);
        shown(&d, &eth, h4, 2);
        // A price alert on a symbol not shown anywhere: a new workspace, at
        // the chart's interval.
        home(&mut d);
        d.app.save_alert(alert(&sol, "SOL level", level));
        settle(&mut d);
        let row = d.text_rect("SOL level").expect("alert row");
        d.click(row.center());
        settle_long(&mut d);
        shown(&d, &sol, h1, 3);
        home(&mut d);
        // A click and then the panel left before a double-click could
        // follow: nothing opens, then or when the panel is back (issue #117).
        settle_long(&mut d);
        let row = d.text_rect("SOL level").expect("alert row");
        d.click(row.center());
        d.app.layout.widget = None;
        settle_long(&mut d);
        d.app.layout.widget = Some(crate::shell::Widget::Alerts);
        settle_long(&mut d);
        assert_eq!(d.app.ws.current, 0, "a click from before isn't opened later");
    }

    /// Several conditions on the chart and off it: they ring together, a line
    /// each in the panel, their prices on the scale, each dragged alone.
    #[test]
    fn several_conditions_ring_together() {
        use opentern_engine::alerts::{Also, Op};
        let mut d = crate::drive::Driver::new("alerts-several");
        d.app.add_study(opentern_series::builtins::by_id("rsi").unwrap());
        d.wait(|a| a.chart.status == opentern_data::hub::Status::Live && !a.chart.bars.is_empty());
        let uid = d.app.chart.studies.last().unwrap().uid;
        let (symbol, tf) = (d.app.chart.symbol.id.clone(), d.app.chart.tf);
        let last = d.app.chart.bars.last().unwrap().close;
        let price = |op, value| Condition::Price { op, value };
        let rsi = |op, value| Also {
            condition: Condition::Plot {
                uid,
                study: "RSI".into(),
                plot: 0,
                title: "RSI".into(),
                op,
                value: Some(value),
            },
            study_spec: None,
        };
        let also = |condition| Also {
            condition,
            study_spec: None,
        };
        let make = |more: Vec<Also>| Alert {
            symbol: symbol.clone(),
            tf: tf.label(),
            condition: price(Op::GreaterThan, 0.0),
            more,
            ..Alert::default()
        };
        // Not while RSI is under 101; at once when all are true.
        d.app.save_alert(make(vec![rsi(Op::GreaterThan, 101.0)]));
        d.app.save_alert(make(vec![rsi(Op::GreaterThan, -1.0)]));
        assert!(d.app.on_chart(&d.app.alerts.list[0].0));
        d.wait(|a| a.alerts.log.len() == 1);
        let ticker = d.app.chart.symbol.ticker().to_string();
        let f = d.app.alerts.log[0].clone();
        assert_eq!(
            f.message,
            format!("{ticker} — Price greater than 0 · RSI greater than -1")
        );
        assert_eq!(f.name, format!("{ticker} {}", tf.label()));
        assert!(!d.app.alerts.list[1].0.active, "only once");
        let text = telegram_text(&d.app.alerts.list[1].0, last, None, "", None);
        let lines: Vec<&str> = text.lines().take(3).collect();
        assert_eq!(
            lines,
            [
                format!("🟠 <b>{ticker}</b>").as_str(),
                "Price greater than 0",
                "RSI greater than -1"
            ]
        );
        // On another interval than the chart's: the watcher runs RSI.
        let mut far = make(vec![rsi(Op::GreaterThan, -1.0)]);
        far.tf = if tf.label() == "1h" { "4h" } else { "1h" }.into();
        assert!(!d.app.on_chart(&far));
        d.app.save_alert(far);
        d.wait(|a| a.alerts.log.len() == 2);

        // Two prices, two tags; dragging the second leaves the first.
        for (a, _) in &mut d.app.alerts.list {
            a.active = false;
        }
        let mut two = make(vec![
            rsi(Op::GreaterThan, 101.0),
            also(price(Op::CrossingUp, last * 1.01)),
        ]);
        two.condition = price(Op::CrossingDown, last * 0.99);
        d.app.save_alert(two);
        let id = d.app.alerts.list.last().unwrap().0.id;
        d.app.layout.widget = Some(crate::shell::Widget::Alerts);
        for _ in 0..30 {
            d.frame(vec![]);
        }
        let ids: Vec<_> = d.app.chart.alerts.iter().map(|a| a.id).collect();
        assert_eq!(ids, [(id, 0), (id, 2)]);
        let at = |d: &crate::drive::Driver, k: usize| match d.app.alerts.list.last().unwrap().0.part(k) {
            Condition::Price { value, .. } => *value,
            _ => panic!("a price"),
        };
        let (first, second) = (at(&d, 0), at(&d, 2));
        let tag = d.app.chart_ui.alert_tags.iter().find(|t| t.0 == (id, 2)).unwrap().1;
        d.drag(tag.center(), tag.center() + vec2(0.0, 30.0));
        let moved = at(&d, 2);
        assert!(moved < second && at(&d, 0) == first);
        d.app.undo_step();
        assert_eq!(at(&d, 2), second);
        d.app.redo_step();
        assert_eq!(at(&d, 2), moved);
        // Its price isn't the one that was moved any more: undo leaves it.
        d.app.set_alert_price((id, 2), last * 1.02);
        d.app.undo_step();
        assert_eq!(at(&d, 2), last * 1.02);

        // The panel: a line each, one under the other.
        for _ in 0..3 {
            d.frame(vec![]);
        }
        let mut line = |s: &str| {
            let r = d.all_texts().into_iter().find(|(t, _)| t.starts_with(s));
            r.unwrap_or_else(|| panic!("{s}: {:?}", d.texts())).1.center().y
        };
        let ys = [
            line("Price crossing down"),
            line("RSI greater than 101"),
            line("Price crossing up"),
            line("Active · Only once · "),
        ];
        assert!(ys.windows(2).all(|y| y[0] + 10.0 < y[1]), "{ys:?}");
        assert_eq!(d.app.panics, 0);
    }

    /// A line moved on the chart is where the background process looks for it.
    #[test]
    fn a_moved_line_is_kept_with_its_alert() {
        use opentern_engine::alerts::{Also, Op};
        let mut d = crate::drive::Driver::new("alerts-line-moved");
        d.wait(|a| !a.chart.bars.is_empty());
        d.app.add_horizontal_line(100.0);
        let line = line_condition(d.app.chart.drawings.last().unwrap(), Op::CrossingUp).unwrap();
        d.app.save_alert(Alert {
            symbol: d.app.chart.symbol.id.clone(),
            more: vec![Also {
                condition: line,
                study_spec: None,
            }],
            ..Alert::default()
        });
        d.app.chart.drawings.last_mut().unwrap().pts[0].p = 120.0;
        d.app.refresh_alert_context();
        let kept = d.app.alerts.list.last().unwrap().0.clone();
        assert_eq!(kept.part(1).line_price(5), Some(120.0));
        let (_, json) = d.app.store.alerts().pop().unwrap();
        assert_eq!(serde_json::from_str::<Alert>(&json).unwrap().more, kept.more);
    }

    #[test]
    fn a_message_of_several_is_put_in_words_piece_by_piece() {
        assert_eq!(
            shown("BINANCE:BTCUSDT", "BTCUSDT — Price crossing 5 · Mine: Buy · strong"),
            "BTCUSDT — Price crossing 5 · Mine: Buy · strong"
        );
        assert_eq!(shown("BINANCE:BTCUSDT", "my own · words"), "my own · words");
    }
}
