//! Alerts while Opentern is closed: `opentern --daemon` watches the
//! workspace's active alerts with no window, and sends them as the app
//! would (desktop notification, sound, webhook, Telegram, email).
//!
//! One evaluator at a time per workspace. The app holds `app.lock` while
//! it runs; the background process holds `alerts.lock`, looks at
//! `app.lock` a few times a second and leaves as soon as the app opens
//! (the app waits for it, then takes over). Closing the app starts it
//! again when Settings → Alerts → "When Opentern is closed" is "Keep
//! checking alerts" and an alert is active; "Keep checking, even after a
//! restart" also adds it to the system's login items. It exits by itself once
//! no alert is active.

use crate::alerts::Alerts;
use crate::watcher::Priced;
use opentern_core::Store;
use opentern_data::{Event, Hub};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Settings: keep running in the background (default on), start at login
/// (default off). Values "on" / "off".
pub const BACKGROUND: &str = "alerts_background";
pub const AT_LOGIN: &str = "alerts_at_login";
/// Settings: open Opentern's window at login (default off). Not moved by
/// Export and import: login items belong to the computer.
pub const OPEN_AT_LOGIN: &str = "open_at_login";
/// Alerts that fired while the app was closed, for its notification.
pub const FIRED_AWAY: &str = "alerts_fired_away";

const APP_LOCK: &str = "app.lock";
const DAEMON_LOCK: &str = "alerts.lock";

pub fn background_on(store: &Store) -> bool {
    store.value(BACKGROUND).as_deref() != Some("off")
}

fn open_lock(dir: &Path, name: &str) -> Option<File> {
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(name))
        .ok()
}

/// Whether some process holds `name` in `dir` right now.
fn held(dir: &Path, name: &str) -> bool {
    let Some(f) = open_lock(dir, name) else { return false };
    match f.try_lock() {
        Ok(()) => {
            let _ = f.unlock();
            false
        }
        Err(_) => true,
    }
}

/// The app's side: holds `app.lock` for as long as it runs, after the
/// background process (if any) has stepped down. `None` when another
/// window already has this workspace open.
pub fn take_app_lock(dir: &Path) -> Option<File> {
    let f = open_lock(dir, APP_LOCK)?;
    f.try_lock().ok()?;
    // The background process checks every 250 ms; give it time to go so
    // the alerts the app loads are the latest.
    let start = Instant::now();
    while held(dir, DAEMON_LOCK) && start.elapsed() < Duration::from_millis(1500) {
        std::thread::sleep(Duration::from_millis(25));
    }
    Some(f)
}

/// Starts the background process for `dir` (the app is closing).
pub fn spawn(dir: &Path, demo: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--daemon").arg("--data-dir").arg(dir);
    if demo {
        cmd.arg("--demo");
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // Its own process group: closing the terminal the app was started
    // from doesn't take it down.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    match cmd.spawn() {
        Ok(_) => crate::diag::crumb("alerts: background process started"),
        Err(e) => crate::diag::crumb(format!("alerts: couldn't start the background process: {e}")),
    }
}

/// `opentern --daemon`: watches the alerts until the app opens or none is
/// active. Returns the exit code.
#[cfg(not(target_os = "macos"))]
pub fn run(dir: PathBuf, demo: bool) -> i32 {
    watch(dir, demo)
}

/// macOS tells a process about its notifications (clicked, Stop, cleared)
/// on the main thread's run loop: it keeps turning here while the alerts
/// are watched on another thread.
#[cfg(target_os = "macos")]
pub fn run(dir: PathBuf, demo: bool) -> i32 {
    use core_foundation_sys::runloop::{CFRunLoopRunInMode, kCFRunLoopDefaultMode};
    let worker = match std::thread::Builder::new()
        .name("alerts".into())
        .spawn(move || watch(dir, demo))
    {
        Ok(w) => w,
        Err(_) => return 1,
    };
    while !worker.is_finished() {
        let start = Instant::now();
        // Returns at once when nothing is waiting on the run loop.
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.25, 0) };
        if start.elapsed() < Duration::from_millis(10) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    worker.join().unwrap_or(1)
}

fn watch(dir: PathBuf, demo: bool) -> i32 {
    // The app is restarting to apply an import: it'll take over from here.
    if opentern_core::transfer::pending(&dir) {
        return 0;
    }
    let Some(lock) = open_lock(&dir, DAEMON_LOCK) else {
        return 1;
    };
    if lock.try_lock().is_err() {
        // Another one is already watching this workspace.
        return 0;
    }
    // Started by the closing app: wait for it to finish closing.
    let start = Instant::now();
    while held(&dir, APP_LOCK) {
        if start.elapsed() > Duration::from_secs(30) {
            return 0;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let mut store = match Store::open(&dir) {
        Ok(s) => s,
        Err(e) => {
            crate::diag::note("ALERTS", &format!("couldn't open the workspace: {e}"));
            return 1;
        }
    };
    if !background_on(&store) {
        return 0;
    }
    crate::i18n::set(crate::i18n::Lang::saved(&store));
    let scripts = crate::settings::Folders::load(&store)
        .scripts
        .unwrap_or_else(|| dir.join("scripts"));
    let mut alerts = Alerts::load(&store, scripts);
    alerts.away = true;
    if alerts.snoozed || !alerts.list.iter().any(|(a, _)| a.active) {
        return 0;
    }
    let (wake_tx, wake_rx) = crossbeam_channel::bounded::<()>(1);
    let hub = Hub::start(
        dir.join("cache"),
        demo,
        std::sync::Arc::new(move || {
            let _ = wake_tx.try_send(());
        }),
    );
    // Keys for the providers that need one (the keychain).
    if !demo {
        let settings: Vec<(String, Option<String>)> = crate::dialogs::providers::SETTINGS
            .iter()
            .map(|k| (k.to_string(), store.value(k)))
            .collect();
        hub.send(opentern_data::Request::Credentials(
            crate::dialogs::providers::load_credentials(&crate::keychain::System, &settings),
        ));
    }
    crate::diag::crumb(format!(
        "alerts: watching {} in the background",
        alerts.list.iter().filter(|(a, _)| a.active).count()
    ));
    let mut last_app_check = Instant::now();
    let mut quoted = Vec::new();
    // What a bare ticker in a script means, as in the app.
    let (lists, _) = crate::app::App::load_watchlists(&store);
    let known: Vec<opentern_core::Symbol> = lists.iter().flat_map(|w| w.symbols()).collect();
    loop {
        let _ = wake_rx.recv_timeout(Duration::from_millis(250));
        if last_app_check.elapsed() >= Duration::from_millis(200) {
            last_app_check = Instant::now();
            if held(&dir, APP_LOCK) {
                crate::diag::crumb("alerts: the app opened, handing over");
                // Opening Opentern is a way to stop a ring, too.
                crate::sound::stop_all();
                break;
            }
        }
        alerts.take_reports(&mut store);
        take(&mut alerts, &mut store, hub.poll());
        let active: Vec<_> = alerts
            .list
            .iter()
            .filter(|(a, _)| a.active)
            .map(|(a, _)| a.clone())
            .collect();
        if active.is_empty() {
            // The last one fired: it may still be ringing, waiting for its
            // notification to be cleared.
            if crate::sound::any_ringing() {
                continue;
            }
            crate::diag::crumb("alerts: none active, stopping");
            break;
        }
        alerts.watcher.sync(active.iter(), &|r| hub.send(r));
        alerts
            .watcher
            .sync_series(&|text| crate::feeds::resolve(text, known.iter().cloned()), &|r| {
                hub.send(r)
            });
        // Extended-hours prices the bars may not have (the night's).
        let symbols = alerts.watcher.extended_symbols();
        if symbols != quoted {
            quoted = symbols.clone();
            hub.send(opentern_data::Request::Quotes { symbols });
        }
        check(&mut alerts, &mut store, false);
    }
    alerts.flush();
    alerts.take_reports(&mut store);
    drop(lock);
    0
}

/// Takes in a batch of events. Price alerts see each price of it, as in the
/// app (`App::take_events`); the newest is left for the look after the batch.
fn take(alerts: &mut Alerts, store: &mut Store, events: Vec<Event>) {
    let watched = alerts.goes_by_price();
    let mut seen = Priced::default();
    for e in events {
        if watched && seen.again(&e) {
            check(alerts, store, true);
        }
        let _ = alerts.watcher.apply(e);
    }
}

/// Fires what's due; `prices`: only the alerts on the price itself.
fn check(alerts: &mut Alerts, store: &mut Store, prices: bool) {
    for h in alerts.evaluate_some(store, prices, |a, w, now| w.probe(a, now)) {
        let a = &alerts.list[h.i].0;
        let symbol = h.symbol.as_deref().unwrap_or(&a.symbol);
        let w = &alerts.watcher;
        let price = w
            .price_beside(a, symbol)
            .or_else(|| w.price(a, symbol))
            .unwrap_or(f64::NAN);
        alerts.fire(store, h.i, price, None, h.message, h.symbol.as_deref());
        let away: u64 = store.value(FIRED_AWAY).and_then(|v| v.parse().ok()).unwrap_or(0);
        let _ = store.set_value(FIRED_AWAY, &(away + 1).to_string());
    }
}

// ------------------------------------------------------------ at login

/// What a login item starts: the background alerts process, or the app.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Login {
    Alerts,
    App,
}

impl Login {
    /// The item's file / label stem: "opentern-alerts", "opentern" (or
    /// the development copy's own, so it never replaces the real app's).
    /// Linux and macOS name their login items by it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn stem(self) -> String {
        let app = opentern_core::app_name();
        match self {
            Login::Alerts => format!("{app}-alerts"),
            Login::App => app.to_string(),
        }
    }

    /// The name people see in their system's startup list (Linux and
    /// Windows show it).
    #[cfg(any(target_os = "linux", windows))]
    fn title(self) -> String {
        let app = if opentern_core::dev_copy() {
            "Opentern Dev"
        } else {
            "Opentern"
        };
        match self {
            Login::Alerts => format!("{app} alerts"),
            Login::App => app.to_string(),
        }
    }
}

/// Adds or removes the background process from the system's login items.
pub fn set_at_login(dir: &Path, separate: bool, on: bool) -> Result<(), String> {
    set_login(Login::Alerts, dir, separate, on)
}

/// Adds or removes `what` from the system's login items; `separate` adds
/// the workspace folder when it isn't the default one.
pub fn set_login(what: Login, dir: &Path, separate: bool, on: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut args = Vec::new();
    if what == Login::Alerts {
        args.push("--daemon".to_string());
    }
    if separate {
        args.push("--data-dir".into());
        args.push(dir.display().to_string());
    }
    login::set(what, &exe, &args, on)
}

#[cfg(target_os = "linux")]
mod login {
    use super::Login;
    use std::path::{Path, PathBuf};

    fn file(what: Login) -> Option<PathBuf> {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(config.join("autostart").join(format!("{}.desktop", what.stem())))
    }

    fn quote(s: &str) -> String {
        if s.chars().any(|c| c.is_whitespace() || "\"'\\$`".contains(c)) {
            format!(
                "\"{}\"",
                s.replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('$', "\\$")
                    .replace('`', "\\`")
            )
        } else {
            s.to_string()
        }
    }

    pub fn set(what: Login, exe: &Path, args: &[String], on: bool) -> Result<(), String> {
        let path = file(what).ok_or("No home folder.")?;
        if !on {
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            };
        }
        let mut exec = quote(&exe.display().to_string());
        for a in args {
            exec.push(' ');
            exec.push_str(&quote(a));
        }
        let name = what.title();
        let comment = match what {
            Login::Alerts => "Keeps your Opentern alerts running",
            Login::App => "Opens Opentern",
        };
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nComment={comment}\nExec={exec}\nIcon=opentern\nTerminal=false\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n"
        );
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, text).map_err(|e| e.to_string())
    }

    #[cfg(test)]
    pub fn entry_path(what: Login) -> Option<PathBuf> {
        file(what)
    }
}

#[cfg(target_os = "macos")]
mod login {
    use super::Login;
    use std::path::{Path, PathBuf};

    /// "io.github.ahaan-shah.opentern.alerts" (as before) or "….opentern".
    fn label(what: Login) -> String {
        format!("io.github.ahaan-shah.{}", what.stem().replacen('-', ".", 1))
    }

    fn file(what: Login) -> Option<PathBuf> {
        let home = std::env::var_os("HOME").map(PathBuf::from)?;
        Some(home.join("Library/LaunchAgents").join(format!("{}.plist", label(what))))
    }

    fn esc(s: &str) -> String {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    }

    pub fn set(what: Login, exe: &Path, args: &[String], on: bool) -> Result<(), String> {
        let path = file(what).ok_or("No home folder.")?;
        let label = label(what);
        if !on {
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            };
        }
        let mut items = format!("<string>{}</string>", esc(&exe.display().to_string()));
        for a in args {
            items.push_str(&format!("<string>{}</string>", esc(a)));
        }
        let text = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>Label</key><string>{label}</string><key>ProgramArguments</key><array>{items}</array><key>RunAtLoad</key><true/></dict></plist>\n"
        );
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, text).map_err(|e| e.to_string())
    }
}

/// One argument quoted for a Windows command line: backslashes before a
/// quote are doubled, so `D:\` stays `D:\` and doesn't swallow the closing
/// quote (Windows paths can't hold a `"` themselves, but one is escaped).
#[cfg(any(windows, test))]
fn win_quote(arg: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                slashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                slashes = 0;
            }
        }
        if c != '\\' {
            out.push(c);
        }
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

#[cfg(windows)]
mod login {
    use super::Login;
    use std::os::windows::process::CommandExt;
    use std::path::Path;

    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    pub fn set(what: Login, exe: &Path, args: &[String], on: bool) -> Result<(), String> {
        let name = what.title();
        let name = name.as_str();
        let mut cmd = std::process::Command::new("reg");
        cmd.creation_flags(CREATE_NO_WINDOW);
        if on {
            let mut value = super::win_quote(&exe.display().to_string());
            for a in args {
                value.push(' ');
                value.push_str(&super::win_quote(a));
            }
            cmd.args(["add", KEY, "/v", name, "/t", "REG_SZ", "/d", &value, "/f"]);
        } else {
            cmd.args(["delete", KEY, "/v", name, "/f"]);
        }
        match cmd.output() {
            Ok(o) if o.status.success() || !on => Ok(()),
            Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_string()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod login {
    pub fn set(_: super::Login, _: &std::path::Path, _: &[String], _: bool) -> Result<(), String> {
        Err("Not supported on this system.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder ending in a backslash (a drive, or a tab-completed path)
    /// used to end in `\"`, which Windows reads as a quote inside the
    /// argument (issue #79).
    #[test]
    fn windows_login_arguments_keep_their_closing_quote() {
        assert_eq!(win_quote(r"D:\"), r#""D:\\""#);
        assert_eq!(win_quote(r"C:\Trading\ws\"), r#""C:\Trading\ws\\""#);
        assert_eq!(
            win_quote(r"C:\Program Files\Opentern\opentern.exe"),
            r#""C:\Program Files\Opentern\opentern.exe""#
        );
        assert_eq!(win_quote("--data-dir"), r#""--data-dir""#);
        assert_eq!(win_quote(r#"a\"b"#), r#""a\\\"b""#);
    }

    #[test]
    fn the_app_lock_shows_as_held_and_frees_on_drop() {
        let dir = std::env::temp_dir().join(format!("opentern-locks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!held(&dir, APP_LOCK));
        let lock = take_app_lock(&dir).expect("lock");
        assert!(held(&dir, APP_LOCK));
        // A second window on the same workspace doesn't get it.
        assert!(take_app_lock(&dir).is_none());
        drop(lock);
        assert!(!held(&dir, APP_LOCK));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A spike in the middle of a batch fires, once, with its price in the
    /// message; prices that never get there fire nothing.
    #[test]
    fn every_price_of_a_batch_counts_in_the_background() {
        use opentern_data::{Request, hub::Status};
        use opentern_engine::alerts::{Alert, Condition, Freq, Op};
        let dir = std::env::temp_dir().join(format!("opentern-daemon-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = Store::open(&dir).unwrap();
        let mut alerts = Alerts::load(&store, dir.join("scripts"));
        let sym = opentern_core::starter_watchlist().remove(0);
        // Says nothing outside the log.
        let mut add = |tf: &str, op, value, freq| {
            let a = Alert {
                symbol: sym.id.clone(),
                sym: Some(sym.clone()),
                tf: tf.into(),
                condition: Condition::Price { op, value },
                freq,
                message: "at {{close}}".into(),
                notify: false,
                sound: false,
                ..Alert::default()
            };
            alerts.save(&mut store, a).unwrap();
        };
        add("1h", Op::CrossingUp, 10.0, Freq::Once);
        add("1h", Op::CrossingUp, 20.0, Freq::OncePerBar);
        // Another interval of the symbol, its bar a newer one.
        add("5m", Op::CrossingUp, 1000.0, Freq::Once);
        let sent = std::cell::RefCell::new(Vec::new());
        let list: Vec<Alert> = alerts.list.iter().map(|(a, _)| a.clone()).collect();
        alerts.watcher.sync(list.iter(), &|r| sent.borrow_mut().push(r));
        let hour = 3_600_000;
        let bar = |time: i64, c: f64| opentern_core::Bar {
            time,
            open: c,
            high: c,
            low: c,
            close: c,
            quote_volume: None,
            volume: 1.0,
        };
        let mut feeds = Vec::new();
        for r in sent.borrow().iter() {
            if let Request::Open { chart, tf, .. } = r {
                let time = if tf.label() == "1h" { hour } else { hour + 300_000 };
                feeds.push((*chart, time));
            }
        }
        assert_eq!(feeds.len(), 2, "a feed per interval");
        feeds.sort_by_key(|f| f.1);
        for &(chart, time) in &feeds {
            let (bars, complete) = (vec![bar(time, 9.0)], true);
            take(&mut alerts, &mut store, vec![Event::Bars { chart, bars, complete }]);
            let status = Status::Live;
            take(&mut alerts, &mut store, vec![Event::Status { chart, status }]);
        }
        check(&mut alerts, &mut store, false);
        // The other interval stays at 9 throughout.
        let mut batch = |prices: &[f64]| -> Vec<String> {
            let before = store.alert_log(50).len();
            let mut events = vec![Event::Tick {
                chart: feeds[1].0,
                bar: bar(feeds[1].1, 9.0),
            }];
            events.extend(prices.iter().map(|&p| Event::Tick {
                chart: feeds[0].0,
                bar: bar(feeds[0].1, p),
            }));
            take(&mut alerts, &mut store, events);
            check(&mut alerts, &mut store, false);
            assert_eq!(alerts.log.len(), store.alert_log(50).len());
            let new = alerts.log.len() - before;
            alerts.log[..new].iter().map(|f| f.message.clone()).collect()
        };
        assert!(batch(&[9.0, 9.5, 9.0]).is_empty(), "never crossed");
        assert_eq!(batch(&[9.0, 12.0, 9.0]), ["at 12"]);
        assert!(batch(&[9.0, 12.0, 9.0]).is_empty(), "only once");
        assert_eq!(batch(&[9.0, 21.0, 9.0, 22.0, 9.0]), ["at 21"], "once per bar");
        assert_eq!(store.value(FIRED_AWAY).as_deref(), Some("2"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The whole loop on demo data: an alert that's already true fires
    /// once, is logged and switched off, and the process stops.
    #[test]
    fn fires_in_the_background_and_stops_when_nothing_is_left() {
        use opentern_engine::alerts::{Alert, Condition, Freq, Op};
        // SAFETY: tests that read OPENTERN_HEADLESS all want it set.
        unsafe { std::env::set_var("OPENTERN_HEADLESS", "1") };
        let dir = std::env::temp_dir().join(format!("opentern-daemon-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = Store::open(&dir).unwrap();
        let a = Alert {
            name: "Above zero".into(),
            symbol: "BINANCE:BTCUSDT".into(),
            tf: "1h".into(),
            condition: Condition::Price {
                op: Op::GreaterThan,
                value: 0.0,
            },
            freq: Freq::Once,
            sym: opentern_core::starter_watchlist().into_iter().next(),
            ..Alert::default()
        };
        store.save_alert(0, &serde_json::to_string(&a).unwrap()).unwrap();
        drop(store);
        let (tx, rx) = crossbeam_channel::bounded(1);
        let d = dir.clone();
        std::thread::spawn(move || {
            let _ = tx.send(run(d, true));
        });
        let code = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("still running after 20 s");
        assert_eq!(code, 0);
        let store = Store::open(&dir).unwrap();
        assert_eq!(store.alert_log(10).len(), 1);
        let (_, json) = store.alerts().remove(0);
        let saved: Alert = serde_json::from_str(&json).unwrap();
        assert!(!saved.active);
        assert_eq!(saved.fired, 1);
        assert_eq!(store.value(FIRED_AWAY).as_deref(), Some("1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn login_entry_is_written_and_removed() {
        let home = std::env::temp_dir().join(format!("opentern-login-{}", std::process::id()));
        // SAFETY: this test is the only one reading XDG_CONFIG_HOME.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", &home) };
        let exe = Path::new("/opt/Open tern/opentern");
        login::set(Login::Alerts, exe, &["--daemon".into()], true).unwrap();
        let path = login::entry_path(Login::Alerts).unwrap();
        assert!(path.ends_with("autostart/opentern-alerts.desktop"), "{path:?}");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("Exec=\"/opt/Open tern/opentern\" --daemon"), "{text}");
        // The window's own entry sits beside it, and goes on its own.
        login::set(Login::App, exe, &[], true).unwrap();
        let app = login::entry_path(Login::App).unwrap();
        assert!(app.ends_with("autostart/opentern.desktop"), "{app:?}");
        let text = std::fs::read_to_string(&app).unwrap();
        assert!(text.contains("Exec=\"/opt/Open tern/opentern\"\n"), "{text}");
        assert!(text.contains("Name=Opentern\n"), "{text}");
        login::set(Login::Alerts, exe, &[], false).unwrap();
        assert!(!path.exists());
        assert!(app.exists());
        login::set(Login::App, exe, &[], false).unwrap();
        assert!(!app.exists());
        let _ = std::fs::remove_dir_all(&home);
    }
}
