//! Touch gestures the desktop doesn't need: a long press counts as a right
//! click, and the back button closes what's open before it leaves the app.
//!
//! Both are Android-only: `crate::app` calls them from behind
//! `#[cfg(target_os = "android")]`, so the desktop build is untouched.

use crate::app::App;
use egui::{Event, PointerButton, Pos2, TouchPhase};

/// How long a finger must rest before it counts as a right click.
const HOLD: f64 = 0.45;
/// How far it may wander meanwhile: past this it's a drag or a pinch.
/// Fingers shake, so this is generous (points, not pixels).
const SLOP: f32 = 30.0;

#[derive(Clone, Copy)]
struct Hold {
    down: bool,
    /// A drag or a second finger: this gesture is never a long press.
    cancelled: bool,
    /// Where the finger came down, for the slop; `pos` follows it.
    start: Pos2,
    pos: Pos2,
    since: f64,
    fired: bool,
}

impl Default for Hold {
    fn default() -> Self {
        Self {
            down: false,
            cancelled: false,
            start: Pos2::ZERO,
            pos: Pos2::ZERO,
            since: 0.0,
            fired: false,
        }
    }
}

/// Called before egui takes the frame's input: a finger held still becomes a
/// right click, so the chart's menu (and the others) can open on a phone.
pub fn before_pass(ctx: &egui::Context, raw: &mut egui::RawInput) {
    let id = egui::Id::new("opentern-long-press");
    let now = raw.time.unwrap_or_else(|| ctx.input(|i| i.time));
    let mut h: Hold = ctx.data(|d| d.get_temp(id)).unwrap_or_default();

    for e in &raw.events {
        if let Event::Touch { phase, pos, .. } = e {
            match phase {
                TouchPhase::Start if h.down => h.cancelled = true,
                TouchPhase::Start => {
                    h = Hold {
                        down: true,
                        cancelled: false,
                        start: *pos,
                        pos: *pos,
                        since: now,
                        fired: false,
                    };
                }
                TouchPhase::Move if h.down => {
                    if pos.distance(h.start) > SLOP {
                        h.cancelled = true;
                    } else {
                        // Follow the finger: the menu opens where it is now.
                        h.pos = *pos;
                    }
                }
                TouchPhase::End | TouchPhase::Cancel => h.down = false,
                TouchPhase::Move => {}
            }
        }
    }

    if h.down && !h.cancelled && !h.fired && now - h.since >= HOLD {
        h.fired = true;
        // The press is cancelled far away, so the tap that started this
        // doesn't also click what's under the finger, and the real release
        // later can't land on the menu that's about to open there.
        let away = egui::pos2(-1.0e5, -1.0e5);
        raw.events.push(Event::PointerButton {
            pos: away,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        });
        raw.events.push(Event::PointerButton {
            pos: h.pos,
            button: PointerButton::Secondary,
            pressed: true,
            modifiers: Default::default(),
        });
        raw.events.push(Event::PointerButton {
            pos: h.pos,
            button: PointerButton::Secondary,
            pressed: false,
            modifiers: Default::default(),
        });
    }
    if h.down && !h.cancelled && !h.fired {
        // Keep frames coming while a finger rests, so the timer can fire.
        ctx.request_repaint_after(std::time::Duration::from_millis(40));
    }
    ctx.data_mut(|d| d.insert_temp(id, h));
}

/// The back button: close the topmost thing, or leave the app.
pub fn back(app: &mut App, ctx: &egui::Context) {
    if !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::BrowserBack)) {
        return;
    }
    if egui::Popup::is_any_open(ctx) {
        egui::Popup::close_all(ctx);
        return;
    }
    if let Some(mut modal) = app.modal.take() {
        // Settings dialogs preview their changes: cancel puts them back.
        match &mut modal {
            crate::dialogs::Modal::Study(s) => s.cancel(app),
            crate::dialogs::Modal::ChartSettings(s) => s.cancel(app),
            _ => {}
        }
        return;
    }
    if app.settings.is_some() {
        app.settings = None;
        return;
    }
    if app.overview_open() {
        app.set_overview(false);
        return;
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
}
