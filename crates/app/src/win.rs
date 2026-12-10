//! The window's first appearance.
//!
//! eframe restores the saved window state while it is still creating the
//! window, and winit puts a window built maximized on screen before anything
//! is painted: `CreateWindowEx`, then `SW_MAXIMIZE` — `ShowWindow` shows it —
//! and only after that the builder's hidden flag is applied ("Need to set
//! FULLSCREEN or MAXIMIZED after CreateWindowEx" in winit's `window.rs`).
//! eframe also shows the window at the end of the pass that drew it, *before*
//! swapping that pass (`glow_integration`: `post_rendering` → `set_visible`,
//! then `swap_buffers`). So a start with a saved maximized state painted the
//! screen with an empty window, hid it again, and showed it once the app was
//! ready.
//!
//! Both are fixed from here: the flag is dropped from the saved state before
//! eframe reads it (`take_restore`), and the window stays out of DWM's
//! composition (`cloak_until_painted`) until the frame that drew it is up and
//! the window is maximized again — so it appears once, already the right size.
//! A timer reveals it after `SAFETY_NET` whatever happens, so a window that
//! stops drawing can never stay hidden.
//!
//! Fullscreen from maximized (issue #72) uses the same cloak: see
//! `fullscreen`.

use egui::{Context, Id};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindowVisible, IsZoomed};

const HANDLE: &str = "opentern-window-handle";
const CLOAKED_AT: &str = "opentern-cloaked-at";
const CLOAK_DONE: &str = "opentern-cloak-done";
const CLOAK_ASKED: &str = "opentern-cloak-asked";
const FROM_MAXIMIZED: &str = "opentern-fullscreen-from-maximized";
const SWITCH: &str = "opentern-fullscreen-switch";

/// Whether the saved state was maximized and should be put back once the first
/// frame is up: see `take_restore`.
static MAXIMIZED: AtomicBool = AtomicBool::new(false);
/// How long the window may stay cloaked, at most.
const SAFETY_NET: std::time::Duration = std::time::Duration::from_secs(3);

/// Drops `maximized:true` from eframe's saved window state before eframe reads
/// it, so the window is built hidden and plain; `cloak_until_painted` puts the
/// state back. Only the window's entry changes; everything else is written as
/// it was. Not for a separate workspace (`--data-dir`, `--demo`): eframe keeps
/// its window state elsewhere then, and this file belongs to the main one.
pub(crate) fn take_restore() {
    let Some(dir) = eframe::storage_dir(opentern_core::app_name()) else {
        return;
    };
    let path = dir.join("app.ron");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    // eframe pretty-prints its map, one entry a line; the window's settings
    // are a compact RON string on the `"window"` line.
    let mut found = false;
    let out: String = text
        .split_inclusive('\n')
        .map(|line| {
            if line.trim_start().starts_with("\"window\":") && line.contains("maximized:true") {
                found = true;
                line.replace("maximized:true", "maximized:false")
            } else {
                line.to_owned()
            }
        })
        .collect();
    if found && std::fs::write(&path, out).is_ok() {
        MAXIMIZED.store(true, Ordering::Relaxed);
    }
}

/// Keeps the window out of DWM's composition until it is really up. On the
/// pass that runs first it cloaks the window; by the time the next pass runs,
/// eframe has shown it and swapped the frame that drew it, so the saved
/// maximized state can be put back and the window revealed in one step.
pub(crate) fn cloak_until_painted(ctx: &Context, frame: &eframe::Frame) {
    remember_handle(ctx, frame);
    let Some(hwnd) = handle(ctx) else {
        return;
    };
    if ctx.data(|d| d.get_temp::<bool>(Id::new(CLOAK_DONE)).unwrap_or(false)) {
        return;
    }
    let now = ctx.input(|i| i.time);
    let at = ctx.data(|d| d.get_temp::<f64>(Id::new(CLOAKED_AT)));
    let Some(at) = at else {
        cloak(hwnd, true);
        ctx.data_mut(|d| d.insert_temp(Id::new(CLOAKED_AT), now));
        // The net: uncloaks it after `SAFETY_NET` no matter what, even if no
        // pass ever runs again. Uncloaking twice is harmless, so it keeps no
        // state that could go stale.
        let raw = hwnd as isize;
        std::thread::spawn(move || {
            std::thread::sleep(SAFETY_NET);
            cloak(raw as HWND, false);
        });
        // A pass right after this one is what reveals it; don't wait for the
        // next data tick to arrive.
        ctx.request_repaint();
        return;
    };
    // eframe has shown the window by now. A long silence (nothing drew for a
    // second) reveals it too.
    // SAFETY: a plain Win32 query on our own window.
    let shown = unsafe { IsWindowVisible(hwnd) } != 0;
    let late = now - at > 1.0;
    if !shown && !late {
        return;
    }
    // Maximize while still out of composition, and wait for Windows to have it.
    // SAFETY: a plain Win32 query on our own window.
    if MAXIMIZED.load(Ordering::Relaxed) && !late && unsafe { IsZoomed(hwnd) } == 0 {
        if !ctx.data(|d| d.get_temp::<bool>(Id::new(CLOAK_ASKED)).unwrap_or(false)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            ctx.data_mut(|d| d.insert_temp(Id::new(CLOAK_ASKED), true));
        }
        ctx.request_repaint();
        return;
    }
    MAXIMIZED.store(false, Ordering::Relaxed);
    cloak(hwnd, false);
    ctx.data_mut(|d| d.insert_temp(Id::new(CLOAK_DONE), true));
}

/// How long the window may stay cloaked while it goes in or out of
/// fullscreen, at most.
const SWITCH_NET: f64 = 0.5;

/// Fullscreen on or off for the main window, without the system's title bar
/// (issue #72). winit keeps a maximized window maximized when it goes
/// fullscreen, and fits a maximized window without a frame to the screen's
/// work area (`WM_NCCALCSIZE`): the window covered the screen but the
/// interface kept its maximized size, blank where the taskbar was. So a
/// maximized window leaves maximized first and is maximized again after
/// (`titlebar::fullscreen_steps`), out of DWM's composition in between so
/// the normal size it passes through isn't seen; `settle_fullscreen` shows
/// it once it has drawn at its new size.
pub(crate) fn fullscreen(ctx: &Context, on: bool) {
    let (maximized, size, screen) = ctx.input(|i| {
        let v = i.viewport();
        (
            v.maximized.unwrap_or(false),
            v.inner_rect.map(|r| r.size()),
            v.monitor_size,
        )
    });
    // Maximized to the whole screen already (the taskbar hides itself):
    // nothing is cut off, so nothing to work around.
    let cut = maximized && !matches!((size, screen), (Some(a), Some(b)) if near(a, b));
    // The maximized size it came from, to know when it's back.
    let from = ctx.data(|d| d.get_temp::<Option<egui::Vec2>>(Id::new(FROM_MAXIMIZED)));
    let steps = crate::titlebar::fullscreen_steps(on, cut, from.is_some());
    if steps.len() > 1
        && let Some(hwnd) = handle(ctx)
    {
        hide_briefly(hwnd);
        // Where it ends up: the whole screen, or the maximized size again.
        let target = if on { screen } else { from.flatten() };
        let at = ctx.input(|i| i.time);
        ctx.data_mut(|d| {
            d.insert_temp(
                Id::new(SWITCH),
                Switch {
                    target,
                    at,
                    there: false,
                },
            )
        });
        ctx.request_repaint();
    }
    ctx.data_mut(|d| {
        if on && cut {
            d.insert_temp(Id::new(FROM_MAXIMIZED), size);
        } else if !on {
            d.remove::<Option<egui::Vec2>>(Id::new(FROM_MAXIMIZED));
        }
    });
    for step in steps {
        ctx.send_viewport_cmd(step);
    }
}

/// Two sizes the same, give or take a point.
fn near(a: egui::Vec2, b: egui::Vec2) -> bool {
    (a - b).abs().max_elem() < 1.0
}

/// A switch in or out of fullscreen under way, the window cloaked.
#[derive(Clone, Copy)]
struct Switch {
    /// The inner size it ends at, if known.
    target: Option<egui::Vec2>,
    at: f64,
    /// A pass has run at that size (and drawn it).
    there: bool,
}

/// Shows the window again after `fullscreen`'s switch: on the pass after
/// the one that drew it at its new size, or after `SWITCH_NET`.
pub(crate) fn settle_fullscreen(ctx: &Context) {
    let Some(mut s) = ctx.data(|d| d.get_temp::<Switch>(Id::new(SWITCH))) else {
        return;
    };
    let (size, now) = ctx.input(|i| (i.viewport().inner_rect.map(|r| r.size()), i.time));
    if s.there || now - s.at > SWITCH_NET {
        if let Some(hwnd) = handle(ctx) {
            cloak(hwnd, false);
        }
        ctx.data_mut(|d| d.remove::<Switch>(Id::new(SWITCH)));
        // The pass that shows it.
        ctx.request_repaint();
        return;
    }
    s.there = matches!((size, s.target), (Some(a), Some(b)) if near(a, b));
    ctx.data_mut(|d| d.insert_temp(Id::new(SWITCH), s));
    ctx.request_repaint();
}

/// Cloaks the window, with a timer that uncloaks it after a second whatever
/// happens.
fn hide_briefly(hwnd: HWND) {
    cloak(hwnd, true);
    let raw = hwnd as isize;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(1));
        cloak(raw as HWND, false);
    });
}

fn cloak(hwnd: HWND, on: bool) {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
    let value: i32 = on.into();
    // SAFETY: a plain Win32 call; if DWM won't cloak it the window just stays
    // visible, as before.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK as u32,
            core::ptr::addr_of!(value).cast(),
            size_of::<i32>() as u32,
        );
    }
}

/// Keeps the window handle around, so the passes after the first have it too.
fn remember_handle(ctx: &Context, frame: &eframe::Frame) {
    if handle(ctx).is_some() {
        return;
    }
    use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};

    if let Ok(h) = frame.window_handle()
        && let RawWindowHandle::Win32(w) = h.as_raw()
    {
        ctx.data_mut(|d| d.insert_temp(Id::new(HANDLE), w.hwnd.get()));
    }
}

fn handle(ctx: &Context) -> Option<HWND> {
    ctx.data(|d| d.get_temp::<isize>(Id::new(HANDLE))).map(|h| h as HWND)
}
