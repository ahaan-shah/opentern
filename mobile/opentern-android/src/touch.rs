//! Touch gestures the desktop doesn't need: a double tap counts as a right
//! click, and the back button closes what's open before it leaves the app.
//!
//! Both are Android-only: `crate::app` calls them from behind
//! `#[cfg(target_os = "android")]`, so the desktop build is untouched.

use crate::app::App;
use egui::{Event, PointerButton, Pos2, TouchPhase};

/// Two taps closer together than this (seconds), and this far apart
/// (points), are a double tap: the phone's right click.
const DOUBLE: f64 = 0.4;
const NEAR: f32 = 40.0;
/// A finger that wanders further than this is dragging, not tapping.
const SLOP: f32 = 30.0;

#[derive(Clone, Copy)]
struct Taps {
    /// A finger is down.
    down: bool,
    /// This touch has moved too far to be a tap, or is a second finger.
    moved: bool,
    start: Pos2,
    /// When and where the last clean tap ended.
    last: Option<(f64, Pos2)>,
}

impl Default for Taps {
    fn default() -> Self {
        Self {
            down: false,
            moved: false,
            start: Pos2::ZERO,
            last: None,
        }
    }
}

/// Called before egui takes the frame's input: the second tap of a double
/// tap becomes a right click, so the chart's menu (and the others) open.
pub fn before_pass(ctx: &egui::Context, raw: &mut egui::RawInput) {
    let id = egui::Id::new("opentern-double-tap");
    let now = raw.time.unwrap_or_else(|| ctx.input(|i| i.time));
    let mut s: Taps = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let mut extra: Vec<Event> = Vec::new();

    for e in &raw.events {
        if let Event::Touch { phase, pos, .. } = e {
            match phase {
                TouchPhase::Start => {
                    if s.down {
                        // A second finger: a pinch, never a tap.
                        s.moved = true;
                        continue;
                    }
                    s.down = true;
                    s.moved = false;
                    s.start = *pos;
                    let double = s
                        .last
                        .is_some_and(|(at, p)| now - at <= DOUBLE && pos.distance(p) <= NEAR);
                    if double {
                        s.last = None;
                        s.moved = true;
                        right_click(&mut extra, *pos);
                    }
                }
                TouchPhase::Move => {
                    if s.down && pos.distance(s.start) > SLOP {
                        s.moved = true;
                    }
                }
                TouchPhase::End | TouchPhase::Cancel => {
                    if s.down && !s.moved {
                        s.last = Some((now, *pos));
                    }
                    s.down = false;
                }
            }
        }
    }
    raw.events.extend(extra);
    ctx.data_mut(|d| d.insert_temp(id, s));
}

/// A right click at `at`. The tap's own press is released far away first,
/// so it doesn't also click what's under the finger and the real release
/// later can't land on the menu that's about to open there.
fn right_click(extra: &mut Vec<Event>, at: Pos2) {
    let away = egui::pos2(-1.0e5, -1.0e5);
    extra.push(Event::PointerButton {
        pos: away,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    });
    extra.push(Event::PointerButton {
        pos: at,
        button: PointerButton::Secondary,
        pressed: true,
        modifiers: Default::default(),
    });
    extra.push(Event::PointerButton {
        pos: at,
        button: PointerButton::Secondary,
        pressed: false,
        modifiers: Default::default(),
    });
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
