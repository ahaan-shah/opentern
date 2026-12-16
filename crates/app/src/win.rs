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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, GetWindowRect, IsWindowVisible, IsZoomed, SW_SHOWMAXIMIZED, SW_SHOWNORMAL, SetWindowPlacement,
    WINDOWPLACEMENT,
};

const HANDLE: &str = "opentern-window-handle";
const CLOAKED_AT: &str = "opentern-cloaked-at";
const CLOAK_DONE: &str = "opentern-cloak-done";
const CLOAK_ASKED: &str = "opentern-cloak-asked";
const SAVED: &str = "opentern-pre-fullscreen-placement";
const PENDING: &str = "opentern-placement-to-settle";
const EXIT_QUIET: &str = "opentern-fullscreen-exit-quiet";
const WANT_MAX: &str = "opentern-fullscreen-exit-wants-maximized";
const QUIET_SUBCLASS: usize = 1;
/// Frames the exit keeps holding the window's shape for, redrawing each one.
/// The window has just changed size, and the frame that was drawn at the
/// fullscreen size is what the compositor would otherwise keep showing.
const EXIT_FRAMES: u32 = 3;

/// Set while the window is on its way out of fullscreen. read by the
/// subclass: winit restores the window as a plain one there (its saved
/// placement came from `unmaximize_in_place`, which wins the style fight in
/// fullscreen but makes that state the one winit restores), so the caption
/// styles are dropped and the frame is clamped to the work area until it is
/// back where it belongs.
static EXITING: AtomicBool = AtomicBool::new(false);
/// Which exit is under way, so an earlier exit's safety net can't let go of
/// a later one (fullscreen on and off twice within a second).
static EXIT_ID: AtomicU64 = AtomicU64::new(0);

/// Whether the saved state was maximized and should be put back once the first
/// frame is up: see `take_restore`.
static MAXIMIZED: AtomicBool = AtomicBool::new(false);
/// The file next to eframe's state that keeps where the window goes back to
/// when fullscreen ends, while it's fullscreen: eframe saves that state as a
/// plain window the size of the screen, so a restart in fullscreen forgot
/// it was maximized (issue #117).
const PLACE_FILE: &str = "pre-fullscreen-place";
/// That file, and what it held at startup (`showCmd` and the normal rect).
static KEPT: std::sync::Mutex<Option<(std::path::PathBuf, Option<Kept>)>> = std::sync::Mutex::new(None);

type Kept = (u32, [i32; 4]);

fn read_place(path: &std::path::Path) -> Option<Kept> {
    let text = std::fs::read_to_string(path).ok()?;
    let n: Vec<i32> = text.split_whitespace().map(str::parse).collect::<Result<_, _>>().ok()?;
    let [show, l, t, r, b] = n[..] else {
        return None;
    };
    Some((u32::try_from(show).ok()?, [l, t, r, b]))
}

/// Keeps (or forgets) the pre-fullscreen placement on disk, for a restart
/// while fullscreen.
fn keep_place(p: Option<&WINDOWPLACEMENT>) {
    let g = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let Some((path, _)) = g.as_ref() else {
        return;
    };
    match p {
        Some(p) => {
            let r = p.rcNormalPosition;
            let _ = std::fs::write(
                path,
                format!("{} {} {} {} {}\n", p.showCmd, r.left, r.top, r.right, r.bottom),
            );
        }
        None => {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Once, at startup: a window that came back fullscreen gets the placement
/// it had before fullscreen back as the one to return to; any other start
/// forgets it.
fn adopt_kept_place(ctx: &Context) {
    let Some(hwnd) = handle(ctx) else {
        return;
    };
    // Only once the window is up as eframe restored it, fullscreen included.
    if !ctx.data(|d| d.get_temp::<bool>(Id::new(CLOAK_DONE)).unwrap_or(false)) {
        return;
    }
    let Some(full) = ctx.input(|i| i.viewport().fullscreen) else {
        return;
    };
    let kept = {
        let mut g = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        match g.as_mut() {
            Some((_, k)) => k.take(),
            None => return,
        }
    };
    let Some((show, [left, top, right, bottom])) = kept else {
        return;
    };
    match placement(hwnd) {
        Some(mut p) if full => {
            p.showCmd = show;
            p.rcNormalPosition = windows_sys::Win32::Foundation::RECT {
                left,
                top,
                right,
                bottom,
            };
            ctx.data_mut(|d| d.insert_temp(Id::new(SAVED), p));
        }
        _ => keep_place(None),
    }
}

/// How long the window may stay cloaked, at most.
const SAFETY_NET: std::time::Duration = std::time::Duration::from_secs(3);

/// Drops `maximized:true` from eframe's saved window state before eframe reads
/// it, so the window is built hidden and plain; `cloak_until_painted` puts the
/// state back. Only the window's entry changes; everything else is written as
/// it was. `path` is eframe's state file (a separate workspace has its own).
pub(crate) fn take_restore(path: &std::path::Path) {
    let kept = path.with_file_name(PLACE_FILE);
    *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = Some((kept.clone(), read_place(&kept)));
    let Ok(text) = std::fs::read_to_string(path) else {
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
    if found && std::fs::write(path, out).is_ok() {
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
        // Back in before the last exit settled (issue #117): that exit lets go
        // of the window now, or its clamp to the work area holds the new
        // fullscreen short of the taskbar. The placement it was putting back
        // is still the one to return to.
        let resumed = cancel_exit(ctx);
        if !resumed {
            clear_saved(ctx);
        }
        // Asks the window itself (`IsZoomed`), not egui's `maximized`: that was
        // read before this pass, and `settle` may have maximized the window
        // since (issue #122).
        if unmaximize_in_place(ctx) || resumed {
            // The command matters as much as the Win32 call: it clears winit's
            // own MAXIMIZED flag, without which entering fullscreen writes
            // `WS_MAXIMIZE` straight back.
            ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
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

        // `rcNormalPosition` is in workspace coordinates, which start at the
        // work area: with the taskbar at the top or left, screen coordinates
        // would put the window off by its size (issue #117).
        let (dx, dy) = work_offset(hwnd);
        rect.left -= dx;
        rect.right -= dx;
        rect.top -= dy;
        rect.bottom -= dy;

        let mut now = WINDOWPLACEMENT {
            length: before.length,
            ..before
        };
        now.showCmd = SW_SHOWNORMAL as u32;
        now.rcNormalPosition = rect;
        if SetWindowPlacement(hwnd, &now) == 0 {
            return false;
        }

        // An exit cut short keeps the placement from before the first entry.
        if !has_saved(ctx) {
            ctx.data_mut(|d| d.insert_temp(Id::new(SAVED), before));
            keep_place(Some(&before));
        }
        true
    }
}

/// How far the window's monitor's work area is from its corner: what turns
/// screen coordinates into workspace ones.
fn work_offset(hwnd: HWND) -> (i32, i32) {
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    // SAFETY: plain Win32 queries on our own window; a failure means no offset.
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return (0, 0);
        }
        (
            info.rcWork.left - info.rcMonitor.left,
            info.rcWork.top - info.rcMonitor.top,
        )
    }
}

/// Stops an exit from fullscreen that hasn't settled yet: the window's
/// shape is let go and its animations are back. True when that exit still
/// had the pre-fullscreen placement to put back, which stays saved.
fn cancel_exit(ctx: &Context) -> bool {
    let pending = ctx.data(|d| d.get_temp::<bool>(Id::new(PENDING))).unwrap_or(false);
    let holding = ctx.data(|d| d.get_temp::<u32>(Id::new(EXIT_QUIET))).is_some();
    if holding || EXITING.load(Ordering::Relaxed) {
        // The safety net of the exit being cut short mustn't act on this one.
        EXIT_ID.fetch_add(1, Ordering::Relaxed);
        EXITING.store(false, Ordering::Relaxed);
        if let Some(hwnd) = handle(ctx) {
            use windows_sys::Win32::UI::Shell::RemoveWindowSubclass;
            transitions(hwnd, true);
            // SAFETY: removing our fixed-id subclass from the UI thread; a
            // window without it ignores the call.
            unsafe {
                RemoveWindowSubclass(hwnd, Some(quiet_proc), QUIET_SUBCLASS);
            }
        }
    }
    ctx.data_mut(|d| {
        d.remove_temp::<u32>(Id::new(EXIT_QUIET));
        d.remove_temp::<bool>(Id::new(WANT_MAX));
        d.remove_temp::<bool>(Id::new(PENDING));
    });
    pending && has_saved(ctx)
}

/// Whether the window is coming back from fullscreen and still has to be put
/// where it was.
pub(crate) fn has_saved(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<WINDOWPLACEMENT>(Id::new(SAVED))).is_some()
}

pub(crate) fn clear_saved(ctx: &Context) {
    keep_place(None);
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
/// of fullscreen, and holds the window in the shape winit is about to give
/// it: winit restores a plain window there (its saved placement is the one
/// `unmaximize_in_place` left behind), so the caption styles are refused and
/// the frame is clamped to the work area for those frames. The window itself
/// stays visible on the same pixels throughout; cloaking it instead showed
/// the desktop behind it, and letting the styles through painted the system's
/// title bar. `settle` lets go once the window is back where it belongs.
pub(crate) fn quiet_exit(ctx: &Context) {
    use windows_sys::Win32::UI::Shell::SetWindowSubclass;

    let Some(hwnd) = handle(ctx) else {
        return;
    };
    // Only the trip back to a maximized window needs holding: winit restores
    // the placement `unmaximize_in_place` left behind there, so the window is
    // briefly a plain one with the screen's rect. A window that went fullscreen
    // from a plain one has no such placement — winit restores it to its own
    // rect — and holding it would land it on the work area instead, which is
    // the maximized shape it never had.
    let wants_max = ctx
        .data(|d| d.get_temp::<WINDOWPLACEMENT>(Id::new(SAVED)))
        .is_some_and(|p| p.showCmd == SW_SHOWMAXIMIZED as u32);
    if !wants_max {
        return;
    }
    transitions(hwnd, false);
    let id = EXIT_ID.fetch_add(1, Ordering::Relaxed) + 1;
    EXITING.store(true, Ordering::Relaxed);
    // SAFETY: `quiet_proc` is a plain subclass on our own window; the fixed id
    // makes a repeated request harmless.
    unsafe {
        SetWindowSubclass(hwnd, Some(quiet_proc), QUIET_SUBCLASS, 0);
    }
    ctx.data_mut(|d| d.insert_temp(Id::new(EXIT_QUIET), 0u32));
    // The same net as at startup: whatever happens, the window is let go.
    let raw = hwnd as isize;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if EXIT_ID.load(Ordering::Relaxed) == id {
            EXITING.store(false, Ordering::Relaxed);
            transitions(raw as HWND, true);
        }
    });
}

/// Drops the caption styles winit writes back on the way out of fullscreen
/// and keeps the frame inside the work area, so the window never once looks
/// like a normal framed window — not even for a frame. Every message still
/// reaches winit's own window proc.
unsafe extern "system" fn quiet_proc(
    hwnd: HWND,
    msg: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
    _id: usize,
    _data: usize,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows_sys::Win32::UI::Shell::DefSubclassProc;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, STYLESTRUCT, SWP_NOMOVE, SWP_NOSIZE, WINDOWPOS, WM_STYLECHANGING, WM_WINDOWPOSCHANGING, WS_CAPTION,
        WS_THICKFRAME,
    };

    if !EXITING.load(Ordering::Relaxed) {
        // SAFETY: this is the matching subclass chain installed above.
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_STYLECHANGING && wparam as i32 == GWL_STYLE {
        // SAFETY: for WM_STYLECHANGING lparam points to a mutable STYLESTRUCT.
        let styles = unsafe { &mut *(lparam as *mut STYLESTRUCT) };
        styles.styleNew &= !(WS_CAPTION | WS_THICKFRAME);
    } else if msg == WM_WINDOWPOSCHANGING {
        // SAFETY: for WM_WINDOWPOSCHANGING lparam points to a mutable WINDOWPOS.
        let pos = unsafe { &mut *(lparam as *mut WINDOWPOS) };
        if pos.flags & (SWP_NOSIZE | SWP_NOMOVE) != (SWP_NOSIZE | SWP_NOMOVE) {
            // SAFETY: the monitor is ours; a failure just keeps the request.
            unsafe {
                let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(monitor, &mut info) != 0 {
                    pos.x = info.rcWork.left;
                    pos.y = info.rcWork.top;
                    pos.cx = info.rcWork.right - info.rcWork.left;
                    pos.cy = info.rcWork.bottom - info.rcWork.top;
                }
            }
        }
    }
    // SAFETY: this is the matching subclass chain installed above.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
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
    adopt_kept_place(ctx);
    let pending = ctx.data(|d| d.get_temp::<bool>(Id::new(PENDING))).unwrap_or(false);
    let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
    if pending && !full {
        if let Some(hwnd) = handle(ctx)
            && let Some(saved) = ctx.data(|d| d.get_temp::<WINDOWPLACEMENT>(Id::new(SAVED)))
        {
            // Whether the trip has to end maximized: letting go of the styles
            // before that would hand DWM a plain window to frame.
            let wants_max = saved.showCmd == SW_SHOWMAXIMIZED as u32;
            ctx.data_mut(|d| d.insert_temp(Id::new(WANT_MAX), wants_max));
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
    let wants_max = ctx.data(|d| d.get_temp::<bool>(Id::new(WANT_MAX)).unwrap_or(false));
    // SAFETY: a plain Win32 query on our own window.
    let zoomed = handle(ctx).map(|hwnd| unsafe { IsZoomed(hwnd) != 0 }).unwrap_or(true);
    // Holding the styles back only pays off once the window is what it will be:
    // maximized, if that's where it came from. Until then the frame stays free
    // of a caption and inside the work area, redrawing every pass so the
    // fullscreen-sized frame doesn't linger at the bottom.
    if passes >= 30 || (passes >= EXIT_FRAMES && settled && (zoomed || !wants_max)) {
        if let Some(hwnd) = handle(ctx) {
            use windows_sys::Win32::UI::Shell::RemoveWindowSubclass;

            transitions(hwnd, true);
            // Letting go of the subclass comes last: once the window is back,
            // nothing should still be holding its shape.
            EXITING.store(false, Ordering::Relaxed);
            // SAFETY: removing our fixed-id subclass from the UI thread; it is
            // also dropped with the window.
            unsafe {
                RemoveWindowSubclass(hwnd, Some(quiet_proc), QUIET_SUBCLASS);
            }
        }
        ctx.data_mut(|d| {
            d.remove_temp::<u32>(Id::new(EXIT_QUIET));
            d.remove_temp::<bool>(Id::new(WANT_MAX));
        });
    } else {
        ctx.data_mut(|d| d.insert_temp(Id::new(EXIT_QUIET), passes + 1));
        ctx.request_repaint();
    }
}
