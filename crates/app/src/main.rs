#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![recursion_limit = "256"]

/// A shortcut label with the platform's command key: `shortcut!("K")` is
/// "Ctrl K" on Linux and Windows and "Cmd K" on macOS.
#[cfg(target_os = "macos")]
#[allow(unused_macros)]
macro_rules! shortcut {
    ($k:literal) => {
        concat!("Cmd ", $k)
    };
}
#[cfg(not(target_os = "macos"))]
#[allow(unused_macros)]
macro_rules! shortcut {
    ($k:literal) => {
        concat!("Ctrl ", $k)
    };
}

use crate::i18n::tr;
mod alerts;
mod analysis;
mod app;
mod backup;
mod chart;
mod check;
mod christmas;
mod claude;
mod complete;
mod crossfade;
mod daemon;
mod debugger;
mod desk;
mod diag;
mod dialogs;
mod dom;
mod drawbar;
mod drawmenu;
mod editor;
mod emoji;
mod equity;
mod favbar;
mod feeds;
mod follow;
mod footprint;
mod format;
mod i18n;
mod icons;
mod indices;
mod instance;
mod kept;
mod keychain;
mod keys;
mod lab;
mod layouts;
mod listimport;
mod listnav;
mod logos;
mod logos_bundled;
mod looking;
mod marks;
mod motion;
mod multi;
mod nearby;
mod notes;
mod notify_page;
mod objects;
mod onboarding;
mod overview;
mod paper;
mod pine_host;
mod popups;
mod presets;
mod proxywatch;
mod pywatch;
mod saving;
mod screener;
mod scripting;
mod seasonal;
mod sessions;
mod settings;
mod shell;
mod side;
mod snapshot;
mod sound;
mod sources;
mod strategy;
mod sysfonts;
mod theme;
mod timezones;
mod tip;
mod titlebar;
mod transfer;
mod universe;
mod updater;
mod watcher;
mod watchlists;
mod whatsnew;
mod widgets;
#[cfg(windows)]
mod win;
mod windows;
mod work;
mod workspaces;

use opentern_core::Store;
use std::path::PathBuf;

const HELP: &str = "\
opentern — a fast, local-first market analysis terminal

USAGE:
    opentern [OPTIONS]

OPTIONS:
    --data-dir <PATH>   Use a different workspace folder
    --demo              Made-up prices, no network: for trying things out
                        (in its own workspace unless --data-dir is given)
    --daemon            Watch alerts with no window (started by Opentern
                        when it closes, or at login)
    --check-pine <FILE> Compile a Pine script and run it on made-up candles,
                        with no window. Errors are file:line:column: message.
                        Exit code: 0 fine, 1 an error in it, 2 not checked
    --bars <CSV>        With --check-pine: run it on these candles instead
                        (columns time, open, high, low, close, volume)
    --licenses          Print the licenses of the libraries, fonts and icons it includes
    -V, --version       Print version
    -h, --help          Print this help
";

/// Everything bundled and its license (scripts/third-party-licenses.py).
const LICENSES: &str = include_str!("../../../THIRD-PARTY-LICENSES.txt");

fn main() -> eframe::Result<()> {
    #[cfg(windows)]
    if std::env::args().len() > 1 {
        attach_console();
    }
    // Before anything else: it opens no workspace and no window.
    if let Some(code) = check::from_args(std::env::args_os().skip(1)) {
        std::process::exit(code);
    }
    // Windows Firewall's rule, run as administrator by Settings → Export and
    // import. Nothing else happens in this run.
    if std::env::args().nth(1).as_deref() == Some("--allow-firewall") {
        let done = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| opentern_core::handoff::firewall::allow(&exe));
        std::process::exit(if done.is_ok() { 0 } else { 1 });
    }
    let mut args = std::env::args().skip(1);
    let mut data_dir: Option<PathBuf> = None;
    let mut demo = std::env::var_os("OPENTERN_DEMO").is_some();
    let mut daemon = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print_quietly(HELP);
                return Ok(());
            }
            "--licenses" => {
                print_quietly(LICENSES);
                return Ok(());
            }
            "-V" | "--version" => {
                println!("opentern {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            // Made absolute: the folder is written into login items and
            // handed to the background process, which start elsewhere.
            "--data-dir" => {
                data_dir = args
                    .next()
                    .map(|a| std::path::absolute(&a).unwrap_or_else(|_| PathBuf::from(a)))
            }
            "--demo" => demo = true,
            "--daemon" => daemon = true,
            other => {
                eprintln!("opentern: unknown option {other} (try --help)");
                std::process::exit(2);
            }
        }
    }

    // A custom workspace keeps its window and UI state with it, so a test
    // instance never touches the real app's saved state.
    // Demo mode gets a workspace of its own, so made-up prices never mix
    // with the real one's cache.
    if demo && data_dir.is_none() {
        let real = opentern_core::data_dir();
        data_dir = Some(real.with_file_name(format!(
            "{}-demo",
            real.file_name().and_then(|n| n.to_str()).unwrap_or("opentern")
        )));
    }
    let separate = data_dir.is_some();
    let dir = data_dir.unwrap_or_else(opentern_core::data_dir);
    diag::init(&dir);
    if daemon {
        std::process::exit(daemon::run(dir, demo));
    }
    // One window per workspace: a second launch brings the first forward.
    let relaunch = std::env::var_os(instance::RELAUNCH).is_some();
    // SAFETY: nothing else runs yet; the variable is for this start only.
    unsafe { std::env::remove_var(instance::RELAUNCH) };
    match instance::claim(&dir, relaunch) {
        instance::Outcome::Only => {}
        instance::Outcome::Surfaced => return Ok(()),
        instance::Outcome::Busy => {
            // Open, but not answering (still starting, or stuck).
            if !app::headless() {
                let _ = rfd::MessageDialog::new()
                    .set_title("Opentern")
                    .set_description(tr("Opentern is already open."))
                    .set_buttons(rfd::MessageButtons::Ok)
                    .show();
            }
            return Ok(());
        }
    }
    // An import waiting from the last run goes in before the workspace opens.
    if opentern_core::transfer::pending(&dir) {
        opentern_core::transfer::apply_pending(&dir);
    }
    let store = match Store::open(&dir) {
        Ok(s) => s,
        Err(e) => fatal(&format!(
            "Couldn't open your Opentern workspace in {}:\n{e}\n\nNothing in it has been changed.{}",
            dir.display(),
            if dir.join("backups").is_dir() {
                format!(
                    "\n\nThe last week's backups are in {}. To start from one, move opentern.db out of the \
                     workspace folder, open Opentern, then Settings → Export and import → From a file.",
                    dir.join("backups").display()
                )
            } else {
                String::new()
            }
        )),
    };
    // The day's backup of the workspace, off the UI thread (a database
    // that goes bad, or a change regretted, can be undone from it).
    if !demo && !app::headless() {
        let dir = dir.clone();
        std::thread::spawn(move || {
            if let Err(e) = opentern_core::transfer::daily_backup(&dir) {
                diag::note("Daily backup failed", &e.to_string());
            }
        });
    }
    // If a renderer fails to start and we retry with another, the first
    // attempt may already have taken the store; reopen it from disk then.
    let slot = std::rc::Rc::new(std::cell::RefCell::new(Some(store)));

    let icon = windows::window_icon();
    // eframe's file for the window and UI state: a separate workspace's is
    // in its folder (eframe takes the file's path, not its folder's).
    let window_state = if separate {
        Some(dir.join("app.ron"))
    } else {
        eframe::storage_dir(opentern_core::app_name()).map(|d| d.join("app.ron"))
    };
    // eframe centres the window after putting it back where it was, which
    // always moved it to the primary monitor (issue #100): centre only a
    // first launch.
    let restored = window_state
        .as_deref()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .is_some_and(|t| t.lines().any(|l| l.trim_start().starts_with("\"window\":")));
    // A window built maximized is shown by winit before it is hidden again, so
    // every start that restored a maximized window flashed; the flag is put
    // back once the first frame is up.
    #[cfg(windows)]
    if let Some(f) = &window_state {
        win::take_restore(f);
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(icon)
            .with_title(if opentern_core::dev_copy() {
                "Opentern Dev"
            } else {
                "Opentern"
            })
            .with_app_id(opentern_core::app_name())
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([1000.0, 640.0]),
        multisampling: 0,
        // Don't block in eglSwapBuffers waiting for vblank: on Wayland a hidden
        // window (another workspace) never gets frame callbacks, so a vsync'd
        // swap can hang the UI thread until the compositor says "not
        // responding". The app paces its own frames instead (see App::ui).
        glow_options: eframe::egui_glow::GlowConfiguration {
            vsync: false,
            ..Default::default()
        },
        centered: !restored,
        persist_window: true,
        persistence_path: separate.then(|| dir.join("app.ron")),
        ..Default::default()
    };
    // Keep native window controls, but let the workspace row occupy the
    // titlebar instead of placing a second row below it. Other platforms
    // and detached chart windows keep their normal decorations.
    #[cfg(target_os = "macos")]
    let options = eframe::NativeOptions {
        viewport: options
            .viewport
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false),
        ..options
    };
    // Windows and Linux: no system title bar; the workspace row is ours
    // (`titlebar.rs`), unless Settings → General → Window asks for it.
    #[cfg(not(target_os = "macos"))]
    let options = if titlebar::system_wanted() {
        options
    } else {
        eframe::NativeOptions {
            viewport: options.viewport.with_decorations(false),
            ..options
        }
    };

    let run = |options: eframe::NativeOptions| {
        let slot = slot.clone();
        let dir = dir.clone();
        eframe::run_native(
            "opentern",
            options,
            Box::new(move |cc| {
                let store = match slot.borrow_mut().take() {
                    Some(s) => s,
                    None => Store::open(&dir)?,
                };
                Ok(Box::new(app::App::new(cc, store, demo)))
            }),
        )
    };
    let result = run_with_fallback(options, run);
    // The window is gone: alerts that fired just before it closed finish
    // sending.
    alerts::finish_sending(std::time::Duration::from_secs(30));
    if let Err(e) = &result {
        fatal(&format!(
            "Opentern couldn't open its window:\n{e}\n\nThis usually means the graphics driver is missing or out of date."
        ));
    }
    result
}

/// Starts the UI. On Windows, OpenGL comes first (lightest), and if it can't
/// start (no usable driver: VMs, remote desktop, some older machines) we
/// retry with Direct3D 12, which always has a software fallback.
/// `OPENTERN_RENDERER=glow|wgpu` forces one.
#[cfg(windows)]
fn run_with_fallback(
    options: eframe::NativeOptions,
    run: impl Fn(eframe::NativeOptions) -> eframe::Result<()>,
) -> eframe::Result<()> {
    use eframe::Renderer;
    let wgpu_options = |mut o: eframe::NativeOptions| {
        o.renderer = Renderer::Wgpu;
        o.wgpu_options.surface.present_mode = eframe::wgpu::PresentMode::AutoNoVsync;
        o
    };
    match std::env::var("OPENTERN_RENDERER").ok().as_deref() {
        Some("wgpu") => return run(wgpu_options(options)),
        Some("glow") => {
            let mut o = options;
            o.renderer = Renderer::Glow;
            return run(o);
        }
        _ => {}
    }
    let mut glow = options.clone();
    glow.renderer = Renderer::Glow;
    match run(glow) {
        Ok(()) => Ok(()),
        Err(e) => {
            diag::note(
                "RENDERER",
                &format!("OpenGL failed to start ({e}); retrying with Direct3D"),
            );
            run(wgpu_options(options))
        }
    }
}

#[cfg(not(windows))]
fn run_with_fallback(
    options: eframe::NativeOptions,
    run: impl Fn(eframe::NativeOptions) -> eframe::Result<()>,
) -> eframe::Result<()> {
    run(options)
}

/// Prints to stdout, ignoring a closed pipe (`opentern --help | head`).
fn print_quietly(text: &str) {
    use std::io::Write;
    let _ = std::io::stdout().lock().write_all(text.as_bytes());
}

/// Reports an error that stops Opentern from starting, in a dialog as well
/// as on stderr (a Windows app has no console to print to), then exits.
fn fatal(msg: &str) -> ! {
    diag::note("COULDN'T START", msg);
    if !app::headless() {
        let log = diag::log_path()
            .map(|p| format!("\n\nDetails are in {}", p.display()))
            .unwrap_or_default();
        let _ = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(tr("Opentern couldn't start"))
            .set_description(format!("{msg}{log}"))
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
    std::process::exit(1);
}

/// A Windows GUI app has no console, so `opentern --version` from a terminal
/// would print nothing. Attach to the terminal it was started from, if any.
#[cfg(windows)]
fn attach_console() {
    // SAFETY: plain Win32 call with no pointers; failing (no parent console)
    // is harmless.
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS);
    }
}

#[cfg(test)]
mod drive;

/// macOS: whether a press in the (transparent) titlebar moves the window.
/// AppKit decides that before egui sees the press, so the workspace row
/// turns it off over its pills and buttons (`App::titlebar_drag`).
#[cfg(target_os = "macos")]
fn set_window_movable(handle: &impl raw_window_handle::HasWindowHandle, movable: bool) {
    use raw_window_handle::RawWindowHandle;
    let Ok(handle) = handle.window_handle() else { return };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: eframe creates the AppKit view on the main thread, and owns it
    // while the creation context or frame is borrowed. No pointer is retained.
    unsafe {
        let view = handle.ns_view.as_ptr().cast::<objc2::runtime::AnyObject>();
        let window: *mut objc2::runtime::AnyObject = objc2::msg_send![view, window];
        if !window.is_null() {
            let _: () = objc2::msg_send![window, setMovable: movable];
        }
    }
}
