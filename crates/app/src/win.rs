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

use egui::{Context, Id};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, GetWindowRect, IsWindowVisible, IsZoomed, SW_SHOWNORMAL, SetWindowPlacement, WINDOWPLACEMENT,
};

const HANDLE: &str = "opentern-window-handle";
const CLOAKED_AT: &str = "opentern-cloaked-at";
const CLOAK_DONE: &str = "opentern-cloak-done";
const CLOAK_ASKED: &str = "opentern-cloak-asked";
const SAVED: &str = "opentern-pre-fullscreen-placement";
const PENDING: &str = "opentern-placement-to-settle";
const EXIT_QUIET: &str = "opentern-fullscreen-exit-quiet";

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
pub(crate) fn remember_handle(ctx: &Context, frame: &eframe::Frame) {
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

// ------------------------------------------------------------- fullscreen
//
// An undecorated maximized window keeps `WS_MAXIMIZE`, and winit's
// `WM_NCCALCSIZE` clamps its client area to the work area (rust-windowing/
// winit#4756), which leaves the taskbar's height unpainted across the bottom
// of a fullscreen window. Clearing the style bit from outside doesn't hold
// either: entering fullscreen makes winit recompute the style from its own
// `MAXIMIZED` flag and put `WS_MAXIMIZE` straight back.
//
// So the window is talked out of being maximized *in place*: the normal rect
// is set to where the window already is, so the restore that follows lands on
// the same pixels and shows nothing — and the real placement is kept to be put
// back when fullscreen ends.

/// Fullscreen on or off for our window (issue #72). A maximized window is
/// talked out of being maximized in place on the way in, and put back exactly
/// where it was on the way out.
pub(crate) fn fullscreen(ctx: &Context, on: bool) {
    use egui::ViewportCommand;

    if on {
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if maximized && unmaximize_in_place(ctx) {
            // The command matters as much as the Win32 call: it clears winit's
            // own MAXIMIZED flag, without which entering fullscreen writes
            // `WS_MAXIMIZE` straight back.
            ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
        } else {
            clear_saved(ctx);
        }
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(true));
        return;
    }
    // winit restores the normal window — caption styles and all — before the
    // maximize below lands; keep DWM from animating that in-between state onto
    // the screen.
    quiet_exit(ctx);
    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
    if has_saved(ctx) {
        // winit restores the maximized size but drops the normal rect, so put
        // the maximized state back in this same pass — nothing is drawn
        // between the two — and fix the normal rect on the next frame, once
        // its restore has landed.
        ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
        expect_settle(ctx);
    }
}

fn placement(hwnd: HWND) -> Option<WINDOWPLACEMENT> {
    let mut p = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        flags: 0,
        showCmd: 0,
        ptMinPosition: Default::default(),
        ptMaxPosition: Default::default(),
        rcNormalPosition: Default::default(),
    };
    // SAFETY: a plain Win32 query on our own window.
    unsafe { (GetWindowPlacement(hwnd, &mut p) != 0).then_some(p) }
}

/// Stops the window being maximized without moving or resizing it, and keeps
/// the placement it should go back to. False when it wasn't maximized (or
/// there's no handle yet, e.g. in tests).
///
/// The caller still has to send `ViewportCommand::Maximized(false)`: that is
/// what clears winit's own flag, and without it fullscreen puts `WS_MAXIMIZE`
/// back and the clamp returns.
pub(crate) fn unmaximize_in_place(ctx: &Context) -> bool {
    let Some(hwnd) = handle(ctx) else {
        return false;
    };
    // SAFETY: plain Win32 calls on our own window; every failure keeps the
    // window as it is and reports it, so the caller can just go direct.
    unsafe {
        if IsZoomed(hwnd) == 0 {
            return false;
        }
        let Some(before) = placement(hwnd) else {
            return false;
        };
        // Where the window is right now — for a maximized window that's the
        // screen, not the size it would restore to.
        let mut rect = windows_sys::Win32::Foundation::RECT::default();
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return false;
        }

        let mut now = WINDOWPLACEMENT {
            length: before.length,
            ..before
        };
        now.showCmd = SW_SHOWNORMAL as u32;
        now.rcNormalPosition = rect;
        if SetWindowPlacement(hwnd, &now) == 0 {
            return false;
        }

        ctx.data_mut(|d| d.insert_temp(Id::new(SAVED), before));
        true
    }
}

/// Whether the window is coming back from fullscreen and still has to be put
/// where it was.
pub(crate) fn has_saved(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<WINDOWPLACEMENT>(Id::new(SAVED))).is_some()
}

pub(crate) fn clear_saved(ctx: &Context) {
    ctx.data_mut(|d| {
        d.remove_temp::<WINDOWPLACEMENT>(Id::new(SAVED));
        d.remove_temp::<bool>(Id::new(PENDING));
    });
}

/// Notes that winit is about to restore the window, so the placement can be
/// fixed on the next frame — after its restore has landed.
pub(crate) fn expect_settle(ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(Id::new(PENDING), true));
}

/// Keeps DWM's restore/maximize animations off the window for the trip out
/// of fullscreen: winit puts the caption styles back and restores the normal
/// placement before our maximize lands, and the transition animations paint
/// that in-between state — a flash of the system's frame. The window itself
/// stays visible on the same pixels throughout; cloaking it instead showed
/// the desktop behind it for a couple of frames. `settle` turns the
/// animations back on once the window is back where it belongs.
pub(crate) fn quiet_exit(ctx: &Context) {
    let Some(hwnd) = handle(ctx) else {
        return;
    };
    transitions(hwnd, false);
    ctx.data_mut(|d| d.insert_temp(Id::new(EXIT_QUIET), 0u32));
    // The same net as at startup: whatever happens, the animations come back.
    let raw = hwnd as isize;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(1));
        transitions(raw as HWND, true);
    });
}

/// DWM's minimize/maximize/restore animations for this window.
fn transitions(hwnd: HWND, on: bool) {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
    let value: i32 = (!on).into();
    // SAFETY: a plain Win32 call on our own window; if DWM refuses it the
    // animations just stay as they were.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            core::ptr::addr_of!(value).cast(),
            size_of::<i32>() as u32,
        );
    }
}

/// Puts the window back exactly as it was before fullscreen, maximized state
/// and normal rect included. Called once the window is out of fullscreen:
/// winit restores the maximized size but loses `rcNormalPosition`, so a later
/// "restore" would jump to the whole screen instead of the old window size.
pub(crate) fn settle(ctx: &Context) {
    let pending = ctx.data(|d| d.get_temp::<bool>(Id::new(PENDING))).unwrap_or(false);
    let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
    if pending && !full {
        if let Some(hwnd) = handle(ctx)
            && let Some(saved) = ctx.data(|d| d.get_temp::<WINDOWPLACEMENT>(Id::new(SAVED)))
        {
            // SAFETY: putting back the placement this module took from the same
            // window; if it fails the window just keeps winit's own restore.
            unsafe {
                SetWindowPlacement(hwnd, &saved);
            }
        }
        clear_saved(ctx);
    }
    // Animations back on a pass after the window is back where it belongs:
    // by then every restore and maximize of the trip has landed.
    let Some(passes) = ctx.data(|d| d.get_temp::<u32>(Id::new(EXIT_QUIET))) else {
        return;
    };
    let settled = !ctx.data(|d| d.get_temp::<bool>(Id::new(PENDING))).unwrap_or(false);
    if passes >= 1 && settled {
        if let Some(hwnd) = handle(ctx) {
            transitions(hwnd, true);
        }
        ctx.data_mut(|d| d.remove_temp::<u32>(Id::new(EXIT_QUIET)));
    } else {
        ctx.data_mut(|d| d.insert_temp(Id::new(EXIT_QUIET), passes + 1));
        ctx.request_repaint();
    }
}
