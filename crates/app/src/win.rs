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

use egui::{Context, Id};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindowVisible, IsZoomed};

const HANDLE: &str = "opentern-window-handle";
const CLOAKED_AT: &str = "opentern-cloaked-at";
const CLOAK_DONE: &str = "opentern-cloak-done";
const CLOAK_ASKED: &str = "opentern-cloak-asked";

/// Whether the saved state was maximized and should be put back once the first
/// frame is up: see `take_restore`.
static MAXIMIZED: AtomicBool = AtomicBool::new(false);

/// Drops `maximized:true` from eframe's saved window state before eframe reads
/// it, so the window is built hidden and plain; `cloak_until_painted` puts the
/// state back. Only that field changes; everything else is written as it was.
pub(crate) fn take_restore() {
    let Some(dir) = eframe::storage_dir(opentern_core::app_name()) else {
        return;
    };
    let Ok(text) = std::fs::read_to_string(dir.join("app.ron")) else {
        return;
    };
    if !text.contains("maximized:true") {
        return;
    }
    let _ = std::fs::write(dir.join("app.ron"), text.replace("maximized:true", "maximized:false"));
    MAXIMIZED.store(true, Ordering::Relaxed);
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
        // A pass right after this one is what reveals it; don't wait for the
        // next data tick to arrive.
        ctx.request_repaint();
        return;
    };
    // eframe has shown the window by now. A long silence (nothing drew for a
    // second) reveals it too, so it can never stay hidden.
    let shown = unsafe { IsWindowVisible(hwnd) } != 0;
    let late = now - at > 1.0;
    if !shown && !late {
        return;
    }
    // Maximize while still out of composition, and wait for Windows to have it.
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
