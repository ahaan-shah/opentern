//! Diagnostics: a breadcrumb trail of recent user actions, a watchdog that
//! notices when a frame stalls, and a panic hook. Both write to
//! `<data dir>/opentern-diagnostics.log` so a freeze or crash leaves a trace.

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

static START: OnceLock<Instant> = OnceLock::new();
static LOG: OnceLock<PathBuf> = OnceLock::new();
static CRUMBS: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
/// Milliseconds since start at which the current frame began (0 = idle).
static FRAME_BEGIN: AtomicU64 = AtomicU64::new(0);

const STALL: Duration = Duration::from_secs(2);

fn now_ms() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// Records a user action for the diagnostics trail.
pub fn crumb(s: impl Into<String>) {
    let s = format!("{:>8.1}s  {}", now_ms() as f64 / 1000.0, s.into());
    if let Ok(mut c) = CRUMBS.lock() {
        c.push_back(s);
        while c.len() > 30 {
            c.pop_front();
        }
    }
}

pub fn frame_begin() {
    FRAME_BEGIN.store(now_ms(), Ordering::Relaxed);
}

/// A frame (or a logic pass, `what`) this long is a hitch people see.
const SLOW: u64 = 100;
/// When a slow one was last written (ms since start), to keep the log
/// short when something is slow every frame.
static SLOW_NOTED: AtomicU64 = AtomicU64::new(0);

/// Ends a frame begun with [`frame_begin`]; one that took [`SLOW`] ms or
/// more goes in the log with the recent actions (at most once a minute).
pub fn frame_end(what: &str) {
    let begin = FRAME_BEGIN.swap(0, Ordering::Relaxed);
    if begin == 0 {
        return;
    }
    let now = now_ms();
    let took = now.saturating_sub(begin);
    let last = SLOW_NOTED.load(Ordering::Relaxed);
    // Starting up (fonts, the first layout) is slow on purpose.
    if took >= SLOW && now > 10_000 && (last == 0 || now - last >= 60_000) {
        SLOW_NOTED.store(now, Ordering::Relaxed);
        write_report("SLOW", &format!("A {what} took {took} ms."));
    }
}

fn write_report(title: &str, detail: &str) {
    let crumbs = CRUMBS
        .lock()
        .map(|c| c.iter().cloned().collect::<Vec<_>>().join("\n"))
        .unwrap_or_default();
    let crumbs = if crumbs.is_empty() {
        String::new()
    } else {
        format!("Recent actions:\n{crumbs}\n")
    };
    let report = format!(
        "==== {title} · opentern {} · {} ====\n{detail}\n{crumbs}\n",
        env!("CARGO_PKG_VERSION"),
        jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S")
    );
    eprint!("{report}");
    if let Some(path) = LOG.get()
        && let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path)
    {
        let _ = f.write_all(report.as_bytes());
    }
}

/// Writes a one-off entry (like which renderer started) to the log.
pub fn note(title: &str, detail: &str) {
    write_report(title, detail);
}

pub fn log_path() -> Option<PathBuf> {
    LOG.get().cloned()
}

/// Installs the panic hook and starts the stall watchdog.
pub fn init(data_dir: &std::path::Path) {
    START.get_or_init(Instant::now);
    let _ = std::fs::create_dir_all(data_dir);
    let log = data_dir.join("opentern-diagnostics.log");
    // It only ever grows: past 1 MB the old part moves to `.old.log`
    // (replacing the one before), so the pair stays under 2 MB.
    if std::fs::metadata(&log).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = std::fs::rename(&log, data_dir.join("opentern-diagnostics.old.log"));
    }
    let _ = LOG.set(log);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        write_report(
            "PANIC",
            &format!("{info}\n{}", std::backtrace::Backtrace::force_capture()),
        );
        default_hook(info);
    }));
    std::thread::Builder::new()
        .name("opentern-watchdog".into())
        .spawn(|| {
            let mut reported = 0;
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let begin = FRAME_BEGIN.load(Ordering::Relaxed);
                if begin != 0 && begin != reported && now_ms().saturating_sub(begin) > STALL.as_millis() as u64 {
                    reported = begin;
                    write_report(
                        "UI STALLED",
                        &format!("A frame has been running for over {}s.", STALL.as_secs()),
                    );
                }
            }
        })
        .ok();
}
