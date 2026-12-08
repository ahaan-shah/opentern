//! Our own title bar on Windows and Linux (issue #63): the window drops the
//! system's, and the workspace row takes its place, as it does on macOS
//! (where the system's own buttons sit in the row instead). The row's empty
//! part moves the window (a double-click maximizes it), its right end has
//! minimize, maximize and close, and the window's edges resize it.
//! Settings → General → Window brings the system's back, per computer (a
//! tiling desktop has no title bar to match): a flag file in
//! `opentern_core::config_dir()`, not the workspace, so Export and import
//! doesn't carry it to another computer.

use crate::i18n::{tr, trc};
use crate::icons::ph;
use crate::theme::Theme;
use egui::{CursorIcon, Pos2, Rect, ResizeDirection, Ui, ViewportCommand};

/// The flag file's name in `opentern_core::config_dir()`: the system's
/// title bar is wanted on this computer.
const FLAG: &str = "system-title-bar";

/// How far in from the window's edge a press resizes it (points).
const EDGE: f32 = 5.0;

/// Whether this computer wants the system's title bar (always on macOS,
/// whose own buttons are in the row already).
pub fn system_wanted() -> bool {
    cfg!(target_os = "macos") || opentern_core::config_dir().is_some_and(|d| d.join(FLAG).exists())
}

/// Remembers the choice for this computer.
pub fn set_system_wanted(on: bool) -> std::io::Result<()> {
    let Some(dir) = opentern_core::config_dir() else {
        return Ok(());
    };
    let flag = dir.join(FLAG);
    if on {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(flag, "")
    } else {
        match std::fs::remove_file(flag) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// Whether the window is in a state where our controls show: not
/// fullscreen (no title bar there on any system, as on macOS).
pub fn shown(ctx: &egui::Context) -> bool {
    !ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
}

fn maximized(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}

/// Minimize, maximize (or restore) and close, right to left (the row lays
/// out its right-hand group first, and counts them as its buttons).
/// Smaller than the bars' buttons: they're the window's, not the app's.
pub fn buttons(ui: &mut Ui, t: &Theme) {
    let ctx = ui.ctx().clone();
    ui.spacing_mut().item_spacing.x = 0.0;
    if button(ui, t, ph::X, tr("Close")).clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
    let max = maximized(&ctx);
    let (icon, tip) = if max {
        (ph::BROWSERS, trc("window", "Restore"))
    } else {
        (ph::SQUARE, trc("window", "Maximize"))
    };
    if button(ui, t, icon, tip).clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
    }
    if button(ui, t, ph::MINUS, trc("window", "Minimize")).clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

/// One window button: a small icon with the bars' hover wash.
fn button(ui: &mut Ui, t: &Theme, icon: &str, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(28.0, 24.0), egui::Sense::click());
    let hover = crate::motion::toggle(ui.ctx(), resp.id, resp.hovered(), crate::motion::MICRO);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(
            rect,
            egui::CornerRadius::same(6),
            crate::motion::with_alpha(t.hover_wash(), hover),
        );
        let color = crate::motion::lerp_color(t.text2, t.text, hover.max(0.35));
        p.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            icon,
            crate::theme::regular(13.5),
            color,
        );
    }
    resp.on_hover_text(tip)
}

/// The empty part of the workspace row moves the window; a double-click
/// maximizes or restores it. Read from the pointer rather than a widget
/// (the pills' scroll area takes drags itself): `movable` is the row's own
/// say (`App::titlebar_drag`: not over a pill, button or menu, decided
/// before the press and kept until release).
pub fn drag_area(ui: &mut Ui, rect: Rect, movable: bool) {
    let ctx = ui.ctx().clone();
    let sent = ui.id().with("titlebar-drag-sent");
    let (down, origin, at, dragging, double) = ctx.input(|i| {
        let p = &i.pointer;
        (
            p.primary_down(),
            p.press_origin(),
            p.interact_pos(),
            p.is_decidedly_dragging(),
            p.button_double_clicked(egui::PointerButton::Primary),
        )
    });
    if !down {
        ui.data_mut(|d| d.remove::<bool>(sent));
    }
    if !movable {
        return;
    }
    if double && at.is_some_and(|p| rect.contains(p)) {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized(&ctx)));
    } else if down
        && dragging
        && origin.is_some_and(|p| rect.contains(p))
        && !ui.data(|d| d.get_temp::<bool>(sent).unwrap_or(false))
    {
        ui.data_mut(|d| d.insert_temp(sent, true));
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

/// The side of the window a point near its edge resizes.
pub fn edge_at(screen: Rect, p: Pos2) -> Option<ResizeDirection> {
    if !screen.contains(p) {
        return None;
    }
    let (l, r) = (p.x - screen.left() < EDGE, screen.right() - p.x < EDGE);
    let (top, bottom) = (p.y - screen.top() < EDGE, screen.bottom() - p.y < EDGE);
    Some(match (l, r, top, bottom) {
        (true, _, true, _) => ResizeDirection::NorthWest,
        (_, true, true, _) => ResizeDirection::NorthEast,
        (true, _, _, true) => ResizeDirection::SouthWest,
        (_, true, _, true) => ResizeDirection::SouthEast,
        (true, ..) => ResizeDirection::West,
        (_, true, ..) => ResizeDirection::East,
        (_, _, true, _) => ResizeDirection::North,
        (_, _, _, true) => ResizeDirection::South,
        _ => return None,
    })
}

fn cursor(d: ResizeDirection) -> CursorIcon {
    match d {
        ResizeDirection::North => CursorIcon::ResizeNorth,
        ResizeDirection::South => CursorIcon::ResizeSouth,
        ResizeDirection::East => CursorIcon::ResizeEast,
        ResizeDirection::West => CursorIcon::ResizeWest,
        ResizeDirection::NorthEast => CursorIcon::ResizeNorthEast,
        ResizeDirection::NorthWest => CursorIcon::ResizeNorthWest,
        ResizeDirection::SouthEast => CursorIcon::ResizeSouthEast,
        ResizeDirection::SouthWest => CursorIcon::ResizeSouthWest,
    }
}

/// Without the system's frame nothing else resizes the window: near an
/// edge the pointer shows the resize cursor and a press hands the resize
/// to the system. Not while maximized or fullscreen. Run it after the
/// frame's widgets, so its cursor wins at the very edge.
pub fn resize_edges(ctx: &egui::Context) {
    if maximized(ctx) || !shown(ctx) {
        return;
    }
    let screen = ctx.content_rect();
    let Some(d) = ctx.pointer_hover_pos().and_then(|p| edge_at(screen, p)) else {
        return;
    };
    ctx.set_cursor_icon(cursor(d));
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(d));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    #[test]
    fn edges_and_corners_resize_their_way() {
        let s = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 640.0));
        assert_eq!(edge_at(s, pos2(2.0, 300.0)), Some(ResizeDirection::West));
        assert_eq!(edge_at(s, pos2(998.0, 300.0)), Some(ResizeDirection::East));
        assert_eq!(edge_at(s, pos2(500.0, 1.0)), Some(ResizeDirection::North));
        assert_eq!(edge_at(s, pos2(500.0, 638.0)), Some(ResizeDirection::South));
        assert_eq!(edge_at(s, pos2(1.0, 1.0)), Some(ResizeDirection::NorthWest));
        assert_eq!(edge_at(s, pos2(999.0, 639.0)), Some(ResizeDirection::SouthEast));
        assert_eq!(edge_at(s, pos2(500.0, 300.0)), None, "the middle is the app's");
        assert_eq!(edge_at(s, pos2(1200.0, 300.0)), None, "outside the window");
    }
}
