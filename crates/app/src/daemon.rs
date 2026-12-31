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
use crate::keychain::{self, Store as _};
use crate::watcher::Priced;
use opentern_core::Store;
use opentern_data::creds::keys::PROXY_PASSWORD;
use opentern_data::{Credentials, Event, Hub};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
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
    watch(dir, demo, Arc::new(keychain::System))
}

/// macOS tells a process about its notifications (clicked, Stop, cleared)
/// on the main thread's run loop: it keeps turning here while the alerts
/// are watched on another thread.
#[cfg(target_os = "macos")]
pub fn run(dir: PathBuf, demo: bool) -> i32 {
    use core_foundation_sys::runloop::{CFRunLoopRunInMode, kCFRunLoopDefaultMode};
    let worker = match std::thread::Builder::new()
        .name("alerts".into())
        .spawn(move || watch(dir, demo, Arc::new(keychain::System)))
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

/// What the keychain had.
struct Keys {
    /// The proxy's password, once it could be read.
    password: Option<String>,
    credentials: Option<Credentials>,
}

/// How soon keys that couldn't be read are looked for again where the
/// keychain doesn't say when it's unlocked; longer each time (`wait_for`).
const AGAIN: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 30_000 });

/// Reads the proxy's password (when it has a login) and the providers' keys
/// (with their `settings`) on a thread of its own: the keychain can be slow,
/// or wait for somebody to unlock it. At login it often is locked still, so
/// what it couldn't give is waited for, without asking twice.
fn read_keys(
    keychain: Arc<dyn keychain::Store>,
    login: bool,
    settings: Option<Vec<(String, Option<String>)>>,
) -> crossbeam_channel::Receiver<Keys> {
    use crate::dialogs::providers::read_credentials;
    let (tx, rx) = crossbeam_channel::unbounded();
    let _ = std::thread::Builder::new().name("alert-keys".into()).spawn(move || {
        let load = |k: &dyn keychain::Store| match &settings {
            Some(s) => {
                let (c, unread) = read_credentials(k, s);
                (Some(c), unread)
            }
            None => (None, Vec::new()),
        };
        let read = if login { keychain.read(PROXY_PASSWORD) } else { Ok(None) };
        if read.is_err() {
            crate::diag::note(
                "ALERTS",
                "Couldn't read the proxy's password from the keychain. The proxy may refuse connections until \
                 it can be read; none go around it.",
            );
        }
        let quiet = keychain::Quiet(&*keychain);
        let (credentials, mut unread) = match &read {
            Ok(_) => load(&*keychain),
            Err(_) => load(&quiet),
        };
        if !unread.is_empty() {
            crate::diag::note("ALERTS", "Couldn't read the data providers' keys from the keychain.");
        }
        unread.extend(read.is_err().then_some(PROXY_PASSWORD));
        let password = read.ok().flatten();
        if tx.send(Keys { password, credentials }).is_err() || unread.is_empty() {
            return;
        }
        let (tell, words) = std::sync::mpsc::channel();
        let _ = tell.send(keychain::Word::Keys(unread));
        keychain::wait_for(&*keychain, &tell, &words, Some(AGAIN), |found| {
            crate::diag::note("ALERTS", "The keychain answers now.");
            let password = found
                .contains(&PROXY_PASSWORD)
                .then(|| quiet.get(PROXY_PASSWORD))
                .flatten();
            let (credentials, unread) = load(&quiet);
            // (Those still missing are waited for already.)
            let _ = tell.send(keychain::Word::Keys(unread));
            tx.send(Keys { password, credentials }).is_ok()
        });
    });
    rx
}

fn watch(dir: PathBuf, demo: bool, keychain: Arc<dyn keychain::Store>) -> i32 {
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
    // Before anything can connect. The proxy only changes in the app, and
    // the watcher is gone while that runs: the next one reads it anew.
    let proxy = crate::dialogs::proxy::apply_saved(&store);
    crate::i18n::set(crate::i18n::Lang::saved(&store));
    let scripts = crate::settings::Folders::load(&store)
        .scripts
        .unwrap_or_else(|| dir.join("scripts"));
    let mut alerts = Alerts::load(&store, scripts);
    alerts.away = true;
    if alerts.snoozed || !alerts.list.iter().any(|(a, _)| a.active) {
        return 0;
    }
    let settings = (!demo).then(|| {
        crate::dialogs::providers::SETTINGS
            .iter()
            .map(|k| (k.to_string(), store.value(k)))
            .collect()
    });
    let keys = read_keys(keychain, proxy.is_some(), settings);
    let password = |k: &Keys| {
        if let (Some(address), Some(p)) = (&proxy, &k.password) {
            crate::dialogs::proxy::with_password(address, p);
        }
    };
    // Nothing connects until the keychain has answered, one way or the
    // other: a proxy with a login is no use before its password, and each
    // market's prices should come from the source it's set to.
    let mut first = None;
    while first.is_none() {
        match keys.recv_timeout(Duration::from_millis(200)) {
            Ok(k) => {
                password(&k);
                first = Some(k);
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                if held(&dir, APP_LOCK) {
                    return 0;
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
    }
    let (wake_tx, wake_rx) = crossbeam_channel::bounded::<()>(1);
    let hub = Hub::start(
        dir.join("cache"),
        demo,
        Arc::new(move || {
            let _ = wake_tx.try_send(());
        }),
    );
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
        // (The first time round, the keys that came before the hub.)
        while let Some(k) = first.take().or_else(|| keys.try_recv().ok()) {
            password(&k);
            if let Some(c) = k.credentials {
                hub.send(opentern_data::Request::Credentials(c));
            }
        }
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
    for h in alerts.evaluate_some(store, prices, |a, k, w, now, from| w.look(a, k, &a.symbol, now, from)) {
        let a = &alerts.list[h.i].0;
        let symbol = h.symbol.as_deref().unwrap_or(&a.symbol);
        let w = &alerts.watcher;
        let price = h
            .price
            .or_else(|| w.price_beside(a, symbol))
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
        // (A process another test is just starting can keep it a moment.)
        eventually("free", || !held(&dir, APP_LOCK));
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

    /// "Once per bar close" goes by what the candle closed at: its close is in
    /// the message, not the next one's price, and after a gap (sleep, a lost
    /// connection) nothing is judged before the bars are in again, when each
    /// candle that closed meanwhile is, and the newest that met it rings.
    /// Every kind of condition, and a watchlist's.
    #[test]
    fn candles_are_judged_on_their_closes_after_a_gap_too() {
        use opentern_data::{Request, hub::Status};
        use opentern_engine::alerts::{Alert, Condition, Dir, Freq, ListTarget, Op, StudySpec};
        let dir = std::env::temp_dir().join(format!("opentern-daemon-gap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = Store::open(&dir).unwrap();
        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        std::fs::write(
            dir.join("scripts/above.pine"),
            "//@version=6\nindicator(\"Above\")\nif close > 100\n    alert(\"above\")\nplot(close)\n",
        )
        .unwrap();
        let mut alerts = Alerts::load(&store, dir.join("scripts"));
        let sym = opentern_core::starter_watchlist().remove(0);
        let op = Op::GreaterThan;
        let mut add = |name: &str, condition, study: Option<&str>, list: bool| {
            let a = Alert {
                name: name.into(),
                symbol: if list { String::new() } else { sym.id.clone() },
                sym: Some(sym.clone()),
                tf: "1h".into(),
                condition,
                freq: Freq::OncePerBarClose,
                message: "{{close}}".into(),
                notify: false,
                sound: false,
                study_spec: study.map(|id| StudySpec {
                    id: id.into(),
                    inputs: serde_json::json!({"len": 1, "length": 1}),
                    until: None,
                }),
                list: list.then(|| ListTarget {
                    name: "Mine".into(),
                    symbols: vec![sym.clone()],
                }),
                ..Alert::default()
            };
            alerts.save(&mut store, a).unwrap();
        };
        add("price", Condition::Price { op, value: 100.0 }, None, false);
        let line = Condition::Line {
            op,
            t1: 0,
            p1: 100.0,
            t2: 1,
            p2: 100.0,
            extend: true,
            drawing: None,
        };
        add("line", line, None, false);
        let dir_up = Dir::Up;
        let up = |pct| Condition::Move {
            dir: dir_up,
            pct,
            bars: 1,
        };
        add("move", up(5.0), None, false);
        add("list", up(5.0), None, true);
        let plot = |value| Condition::Plot {
            uid: 1,
            study: "SMA".into(),
            plot: 0,
            title: "SMA".into(),
            op,
            value,
        };
        add("plot", plot(Some(100.0)), Some("pine:above.pine"), false);
        let script = Condition::Script {
            uid: 1,
            study: "Above".into(),
            title: None,
        };
        add("script", script, Some("pine:above.pine"), false);
        // Four of them at once, and a price that crosses between two of one
        // batch while the plot holds.
        let part = |k: usize, alerts: &Alerts| {
            let a = &alerts.list[k].0;
            (a.condition.clone(), a.study_spec.clone())
        };
        let mut four = alerts.list[0].0.clone();
        (four.id, four.name) = (0, "together".into());
        four.set_conditions([0, 2, 4, 5].map(|k| part(k, &alerts)));
        alerts.save(&mut store, four.clone()).unwrap();
        (four.name, four.freq) = ("spike".into(), Freq::EveryTime);
        let op = Op::CrossingUp;
        let mut plot = part(4, &alerts);
        if let Condition::Plot { value, .. } = &mut plot.0 {
            *value = Some(1.0);
        }
        four.set_conditions([(Condition::Price { op, value: 1000.0 }, None), plot]);
        alerts.save(&mut store, four).unwrap();
        // As a start reads them.
        let mut alerts = Alerts::load(&store, dir.join("scripts"));
        assert_eq!(alerts.list[6].0.parts(), 4);
        let sent = std::cell::RefCell::new(Vec::new());
        let list: Vec<Alert> = alerts.list.iter().map(|(a, _)| a.clone()).collect();
        alerts.watcher.sync(list.iter(), &|r| sent.borrow_mut().push(r));
        let chart = match &sent.borrow()[..] {
            [Request::Open { chart, .. }] => *chart,
            _ => panic!("one session"),
        };
        let hour = 3_600_000;
        // Hours that are far from over: nothing settles by the clock.
        let t0 = crate::alerts::now_ms() / hour * hour;
        let bar = |k: i64, c: f64| opentern_core::Bar {
            time: t0 + k * hour,
            open: c,
            high: c,
            low: c,
            close: c,
            quote_volume: None,
            volume: 1.0,
        };
        let tick = |k, c| Event::Tick { chart, bar: bar(k, c) };
        let status = |status| Event::Status { chart, status };
        let bars = |closes: &[f64]| Event::Bars {
            chart,
            bars: closes.iter().enumerate().map(|(k, c)| bar(k as i64 - 2, *c)).collect(),
            complete: true,
        };
        let loaded = |pauses| Event::Loaded { chart, pauses };
        let now = Some(opentern_data::awake::pauses());
        let mut look = |events: Vec<Event>| -> Vec<(String, String)> {
            let had = alerts.log.len();
            take(&mut alerts, &mut store, events);
            check(&mut alerts, &mut store, false);
            let mut new: Vec<_> = alerts.log[..alerts.log.len() - had]
                .iter()
                .map(|f| (f.name.clone(), f.message.clone()))
                .collect();
            // (The script says its own.)
            new.sort();
            new
        };
        let all = |close: &str| -> Vec<(String, String)> {
            ["line", "list", "move", "plot", "price", "script", "together"]
                .iter()
                .map(|n| (n.to_string(), if *n == "script" { "above" } else { close }.to_string()))
                .collect()
        };
        let live = Status::Live;
        // An hour before was above: history.
        let first = look(vec![bars(&[110.0, 90.0, 90.0]), loaded(now), status(live.clone())]);
        assert!(first.is_empty(), "{first:?}");
        // It closes at 110. The next price comes in the same batch: 80.
        assert_eq!(look(vec![tick(0, 110.0), tick(1, 80.0)]), all("110"));
        assert!(look(vec![tick(1, 120.0)]).is_empty(), "not closed yet");
        // The computer slept: a price from before isn't looked at.
        let slept = look(vec![loaded(Some(u64::MAX)), tick(2, 130.0)]);
        assert!(slept.is_empty(), "{slept:?}");
        // Hour 1 closed at 85, hour 2 at 95, hour 3 at 109, hour 4 at 70.
        let lost = || status(Status::Offline("x".into()));
        let after = [110.0, 90.0, 110.0, 85.0, 95.0, 109.0, 70.0, 90.0];
        assert!(look(vec![lost(), bars(&after)]).is_empty(), "not live yet");
        // A stream that's back before the download: still a hole.
        assert!(look(vec![status(live.clone())]).is_empty());
        assert_eq!(look(vec![bars(&after), loaded(now), status(live.clone())]), all("109"));
        assert!(look(vec![tick(5, 90.0)]).is_empty(), "once");
        // It closes while it's reconnecting.
        let mut more = after.to_vec();
        more.extend([111.0, 60.0]);
        more[7] = 100.0;
        assert_eq!(look(vec![lost(), bars(&more), loaded(now), status(live)]), all("111"));
        let spike = look(vec![tick(7, 1100.0), tick(7, 90.0)]);
        assert_eq!(spike, [("spike".to_string(), "90".to_string())]);
        assert!(look(vec![tick(7, 91.0)]).is_empty(), "one cross, one ring");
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

    // ------------------------------------------------ through the proxy
    //
    // The proxy is one for the whole process, and other tests set it: the
    // watcher (and an email) runs in a process of its own here, this test
    // binary again with one ignored test. Nothing leaves this computer:
    // the stand-in proxy opens no connection.

    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;

    /// Set for a process of its own: the workspace it works in.
    const ALONE: &str = "OPENTERN_TEST_ALONE";
    const LOGIN: &str = "someone";
    const PASSWORD: &str = "made-up-3f9a";

    /// The keychain in there: locked until the file "unlocked" is, and slow.
    struct Locked(PathBuf);
    impl keychain::Store for Locked {
        fn read(&self, key: &str) -> Result<Option<String>, String> {
            if !self.0.join("unlocked").exists() {
                return Err("The keychain wasn't unlocked.".into());
            }
            std::thread::sleep(Duration::from_secs(2));
            Ok((key == PROXY_PASSWORD).then(|| PASSWORD.to_string()))
        }
        fn peek(&self, key: &str) -> Result<Option<String>, String> {
            self.read(key)
        }
        fn has(&self, _: &str) -> Option<bool> {
            None
        }
        fn set(&self, _: &str, _: &str) -> Result<(), String> {
            Err("Not here.".into())
        }
    }

    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn alone(test: &str, dir: &Path, demo: bool) -> Child {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", &format!("daemon::tests::{test}"), "--ignored", "--nocapture"])
            .env(ALONE, dir)
            // It really sends; the keychain is a stand-in all the same, and
            // the real one's bus out of reach.
            .env_remove("OPENTERN_HEADLESS")
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/bus")
            .stdin(std::process::Stdio::null());
        if demo {
            cmd.env("OPENTERN_DEMO", "1");
        }
        for k in ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"] {
            cmd.env_remove(k).env_remove(k.to_lowercase());
        }
        Child(cmd.spawn().unwrap())
    }

    #[test]
    #[ignore = "run by the tests below, in a process of its own"]
    fn a_watcher_alone() {
        let Some(dir) = std::env::var_os(ALONE).map(PathBuf::from) else {
            return;
        };
        crate::diag::init(&dir);
        let demo = std::env::var_os("OPENTERN_DEMO").is_some();
        assert_eq!(watch(dir.clone(), demo, Arc::new(Locked(dir))), 0);
    }

    /// Notes the head of every request, and refuses it: 407 without the
    /// login it wants, else 403 (or, for email's port, plays the server).
    struct Proxy {
        port: u16,
        seen: Arc<Mutex<Vec<String>>>,
    }

    impl Proxy {
        fn start(wants: Option<String>) -> Proxy {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = l.local_addr().unwrap().port();
            let seen = Arc::new(Mutex::new(Vec::new()));
            let s = seen.clone();
            std::thread::spawn(move || {
                for mut c in l.incoming().flatten() {
                    let _ = c.set_read_timeout(Some(Duration::from_secs(5)));
                    let line = |c: &mut std::net::TcpStream, end: &[u8]| {
                        let (mut got, mut b) = (Vec::new(), [0u8; 1]);
                        while !got.ends_with(end) && c.read(&mut b).is_ok_and(|n| n == 1) {
                            got.push(b[0]);
                        }
                        String::from_utf8_lossy(&got).into_owned()
                    };
                    let head = line(&mut c, b"\r\n\r\n");
                    let let_in = wants.as_ref().is_none_or(|w| head.contains(w.as_str()));
                    let mail = head.contains(":587 ");
                    s.lock().unwrap().push(head);
                    let answer = match (let_in, mail) {
                        (false, _) => "407 Proxy Authentication Required",
                        (true, false) => "403 Forbidden",
                        (true, true) => "200 Connection established",
                    };
                    let length = if answer.starts_with('2') {
                        ""
                    } else {
                        "Content-Length: 0\r\n"
                    };
                    let _ = c.write_all(format!("HTTP/1.1 {answer}\r\n{length}\r\n").as_bytes());
                    if let_in && mail {
                        let _ = c.write_all(b"220 mail.example.invalid\r\n");
                        let hello = line(&mut c, b"\r\n");
                        let _ = c.write_all(b"250-mail.example.invalid\r\n250 STARTTLS\r\n");
                        let next = line(&mut c, b"\r\n");
                        s.lock().unwrap().push(format!("{hello}{next}"));
                    }
                }
            });
            Proxy { port, seen }
        }

        fn count(&self, what: &str) -> usize {
            self.seen.lock().unwrap().iter().filter(|h| h.contains(what)).count()
        }
    }

    /// Something outside, as far as the proxy goes: this machine by an
    /// address that isn't among those that skip it. Counts who comes
    /// directly. (macOS has no 127.0.0.2: nobody gets there at all.)
    fn outside() -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let Ok(l) = TcpListener::bind("127.0.0.2:0") else {
            return ("127.0.0.2:9".into(), count);
        };
        let at = l.local_addr().unwrap().to_string();
        let n = count.clone();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = c.read(&mut buf);
                let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            }
        });
        (at, count)
    }

    /// A workspace with one alert that always fires, to a webhook there.
    fn firing(name: &str, webhook: &str, proxy: Option<&str>) -> PathBuf {
        use opentern_engine::alerts::{Alert, Condition, Freq, Op};
        let dir = std::env::temp_dir().join(format!("opentern-proxied-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = Store::open(&dir).unwrap();
        let a = Alert {
            symbol: "BINANCE:BTCUSDT".into(),
            tf: "1h".into(),
            condition: Condition::Price {
                op: Op::GreaterThan,
                value: 0.0,
            },
            freq: Freq::EveryTime,
            sym: opentern_core::starter_watchlist().into_iter().next(),
            webhook: format!("http://{webhook}/hook"),
            notify: false,
            sound: false,
            ..Alert::default()
        };
        store.save_alert(0, &serde_json::to_string(&a).unwrap()).unwrap();
        set_proxy(&mut store, proxy);
        dir
    }

    fn set_proxy(store: &mut Store, proxy: Option<&str>) {
        let key = crate::dialogs::proxy::PROXY;
        store.set_value(key, proxy.unwrap_or_default()).unwrap();
    }

    fn eventually(what: &str, f: impl Fn() -> bool) {
        let start = Instant::now();
        while !f() {
            assert!(start.elapsed() < Duration::from_secs(60), "never: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    const HOW: std::sync::atomic::Ordering = std::sync::atomic::Ordering::SeqCst;

    /// A proxy set while the app was open: the watcher from before has
    /// left, and the next one uses it for what it sends.
    #[test]
    fn the_next_watcher_uses_the_proxy_set_meanwhile() {
        let (at, direct) = outside();
        let dir = firing("next", &at, None);
        let mut first = alone("a_watcher_alone", &dir, true);
        // (So the count does see what goes direct.)
        if !at.ends_with(":9") {
            eventually("direct without a proxy", || direct.load(HOW) > 0);
        }
        let app = std::cell::RefCell::new(None);
        eventually("the app's lock", || {
            *app.borrow_mut() = take_app_lock(&dir);
            app.borrow().is_some()
        });
        let start = Instant::now();
        while first.0.try_wait().unwrap().is_none() {
            assert!(start.elapsed() < Duration::from_secs(60), "it didn't hand over");
            std::thread::sleep(Duration::from_millis(20));
        }
        // (What it sent last may still be on its way to the count.)
        std::thread::sleep(Duration::from_millis(300));
        let before = direct.load(HOW);
        for typed in ["http://127.0.0.1", "127.0.0.1"] {
            let proxy = Proxy::start(None);
            set_proxy(
                &mut Store::open(&dir).unwrap(),
                Some(&format!("{typed}:{}", proxy.port)),
            );
            app.borrow_mut().take();
            eventually("the lock is free", || !held(&dir, APP_LOCK));
            let next = alone("a_watcher_alone", &dir, true);
            eventually("through the proxy", || proxy.count(&at) > 1);
            assert_eq!(direct.load(HOW), before, "nothing went direct");
            drop(next);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Prices too: the first thing it asks for already goes that way.
    #[test]
    fn the_watchers_prices_come_through_the_proxy() {
        let proxy = Proxy::start(None);
        let dir = firing(
            "prices",
            "127.0.0.2:9",
            Some(&format!("http://127.0.0.1:{}", proxy.port)),
        );
        let watcher = alone("a_watcher_alone", &dir, false);
        eventually("prices through the proxy", || proxy.count("binance") > 0);
        drop(watcher);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A proxy that's down, or an address that isn't one: nothing goes
    /// around it, and the alert says it failed.
    #[test]
    fn a_dead_proxy_is_never_gone_around() {
        let (at, direct) = outside();
        let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        for (name, typed) in [
            ("dead", format!("http://127.0.0.1:{dead}")),
            ("dead-socks", format!("socks5://127.0.0.1:{dead}")),
            ("no-address", "nonsense".into()),
        ] {
            let dir = firing(name, &at, Some(&typed));
            let watcher = alone("a_watcher_alone", &dir, true);
            eventually("a failed webhook", || {
                let list = Store::open(&dir).unwrap().alerts();
                list.iter().any(|(_, json)| json.contains("\"Webhook\""))
            });
            assert_eq!(direct.load(HOW), 0, "{typed}");
            drop(watcher);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Locked at login: the proxy refuses what comes without the password,
    /// nothing goes around it, the log says why without the login, and it
    /// works once the keychain is unlocked.
    #[test]
    fn a_proxy_password_that_cant_be_read_is_waited_for() {
        use base64::Engine;
        let right = base64::engine::general_purpose::STANDARD.encode(format!("{LOGIN}:{PASSWORD}"));
        let (at, direct) = outside();
        let proxy = Proxy::start(Some(right.clone()));
        let typed = format!("http://{LOGIN}@127.0.0.1:{}", proxy.port);
        let dir = firing("locked", &at, Some(&typed));
        let watcher = alone("a_watcher_alone", &dir, true);
        eventually("refused", || proxy.count(&at) > 1);
        assert_eq!((direct.load(HOW), proxy.count(&right)), (0, 0));
        let log = || std::fs::read_to_string(dir.join("opentern-diagnostics.log")).unwrap_or_default();
        assert!(log().contains("Couldn't read the proxy's password"), "{}", log());
        std::fs::write(dir.join("unlocked"), "").unwrap();
        eventually("let in", || proxy.count(&right) > 1);
        assert_eq!(direct.load(HOW), 0);
        assert!(!log().contains(LOGIN) && !log().contains(PASSWORD), "{}", log());
        drop(watcher);
        // Readable from the start, if slowly: nothing is sent before it.
        let proxy = Proxy::start(Some(right.clone()));
        let typed = format!("http://{LOGIN}@127.0.0.1:{}", proxy.port);
        set_proxy(&mut Store::open(&dir).unwrap(), Some(&typed));
        let watcher = alone("a_watcher_alone", &dir, true);
        eventually("let in at once", || proxy.count(&right) > 1);
        assert!(proxy.seen.lock().unwrap().iter().all(|h| h.contains(&right)));
        assert_eq!(direct.load(HOW), 0);
        drop(watcher);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "run by the test below, in a process of its own"]
    fn an_email_alone() {
        if std::env::var_os(ALONE).is_none() {
            return;
        }
        let to = |host: &str, port| crate::alerts::EmailTo {
            host: host.into(),
            port,
            user: "me@example.invalid".into(),
            to: "you@example.invalid".into(),
        };
        let send = |e| crate::alerts::send_email(&e, PASSWORD, "Test", "Test").unwrap_err();
        let (at, direct) = outside();
        let port = at.rsplit_once(':').unwrap().1.parse().unwrap();
        // A dead proxy: no email, whichever way it's encrypted.
        let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        opentern_core::net::set_typed(Some(&format!("http://127.0.0.1:{dead}")));
        send(to("127.0.0.2", port));
        send(to("127.0.0.2", 465));
        assert_eq!(direct.load(HOW), 0, "went around the proxy");
        // One that works: the server's name goes to the proxy to look up,
        // and nothing more is said before it's encrypted.
        let proxy = Proxy::start(None);
        opentern_core::net::set_typed(Some(&format!("http://127.0.0.1:{}", proxy.port)));
        let error = send(to("mail.example.invalid", 587));
        assert!(!error.contains(PASSWORD), "{error}");
        assert_eq!(proxy.count("CONNECT mail.example.invalid:587 "), 1);
        eventually("STARTTLS", || proxy.count("STARTTLS") == 1);
        assert_eq!(proxy.count("AUTH") + proxy.count(PASSWORD), 0);
        // The computer's own proxy, which refuses: straight there instead,
        // as mail is often none of its business.
        opentern_core::net::set_typed(None);
        let own = Proxy::start(Some("nobody has this".into()));
        // SAFETY: this process runs only this test.
        unsafe { std::env::set_var("HTTPS_PROXY", format!("http://127.0.0.1:{}", own.port)) };
        send(to("127.0.0.2", port));
        assert_eq!(own.count("CONNECT 127.0.0.2:"), 1, "asked first");
        if !at.ends_with(":9") {
            eventually("direct", || direct.load(HOW) == 1);
        }
    }

    #[test]
    fn alert_emails_go_through_the_proxy() {
        let mut child = alone("an_email_alone", Path::new("-"), true);
        assert!(child.0.wait().unwrap().success());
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
