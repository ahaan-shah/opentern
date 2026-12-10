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
use crate::theme::Theme;
use crate::widgets as w;
use egui::{
    Color32, CornerRadius, CursorIcon, Painter, Pos2, Rect, ResizeDirection, Stroke, Ui, ViewportCommand, vec2,
};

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

/// Fullscreen on or off for the window being drawn (Shift F and the top
/// bar's button).
pub fn toggle_fullscreen(ctx: &egui::Context, own_titlebar: bool) {
    let on = !ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
    #[cfg(windows)]
    if own_titlebar && ctx.viewport_id() == egui::ViewportId::ROOT {
        crate::win::fullscreen(ctx, on);
        return;
    }
    let _ = own_titlebar;
    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(on));
}

/// The steps into or out of fullscreen for our window on Windows (issue
/// #72; see `win::fullscreen`): a maximized window leaves maximized first,
/// and goes back to it after. `from_maximized`: it was maximized when it
/// went fullscreen.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn fullscreen_steps(on: bool, maximized: bool, from_maximized: bool) -> Vec<ViewportCommand> {
    match (on, maximized, from_maximized) {
        (true, true, _) => vec![ViewportCommand::Maximized(false), ViewportCommand::Fullscreen(true)],
        (true, false, _) => vec![ViewportCommand::Fullscreen(true)],
        (false, _, true) => vec![ViewportCommand::Fullscreen(false), ViewportCommand::Maximized(true)],
        (false, _, false) => vec![ViewportCommand::Fullscreen(false)],
    }
}

fn maximized(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}

/// Minimize, maximize (or restore) and close, right to left (the row lays
/// out its right-hand group first, and counts them as its buttons). Each
/// sits over the top bar's full screen, snapshot and Settings, the same
/// size (`w::bar_square`; the row's right margin matches the bar's).
pub fn buttons(ui: &mut Ui, t: &Theme) {
    let ctx = ui.ctx().clone();
    ui.spacing_mut().item_spacing.x = w::SQUARE_GAP;
    if w::bar_icon_toggle(ui, t, tr("Close"), false, close_glyph).clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
    let max = maximized(&ctx);
    let (glyph, tip): (fn(&Painter, Rect, Color32), _) = if max {
        (restore_glyph, trc("window", "Restore"))
    } else {
        (maximize_glyph, trc("window", "Maximize"))
    };
    if w::bar_icon_toggle(ui, t, tip, false, glyph).clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
    }
    if w::bar_icon_toggle(ui, t, trc("window", "Minimize"), false, minimize_glyph).clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

// The window buttons' glyphs, drawn with round ends and corners: the font's
// ×, – and boxes end square at this size and looked harder than the bar's
// other icons. `r` is the 17-point icon box.

/// The line weight of the bar's icons.
const GLYPH: f32 = 1.25;

/// A line with round ends.
fn soft_line(p: &Painter, a: Pos2, b: Pos2, c: Color32) {
    p.line_segment([a, b], Stroke::new(GLYPH, c));
    p.circle_filled(a, GLYPH / 2.0, c);
    p.circle_filled(b, GLYPH / 2.0, c);
}

fn close_glyph(p: &Painter, r: Rect, c: Color32) {
    let (o, d) = (r.center(), 4.6);
    soft_line(p, o + vec2(-d, -d), o + vec2(d, d), c);
    soft_line(p, o + vec2(-d, d), o + vec2(d, -d), c);
}

fn minimize_glyph(p: &Painter, r: Rect, c: Color32) {
    let o = r.center();
    soft_line(p, o + vec2(-5.5, 0.0), o + vec2(5.5, 0.0), c);
}

fn maximize_glyph(p: &Painter, r: Rect, c: Color32) {
    let b = Rect::from_center_size(r.center(), vec2(10.5, 10.5));
    p.rect_stroke(
        b,
        CornerRadius::same(3),
        Stroke::new(GLYPH, c),
        egui::StrokeKind::Middle,
    );
}

/// Two boxes, the back one showing above and right of the front one.
fn restore_glyph(p: &Painter, r: Rect, c: Color32) {
    let o = r.center();
    let front = Rect::from_min_max(o + vec2(-5.25, -2.75), o + vec2(2.75, 5.25));
    p.rect_stroke(
        front,
        CornerRadius::same(2),
        Stroke::new(GLYPH, c),
        egui::StrokeKind::Middle,
    );
    // The back box's top and right edges, its corners rounded.
    let (l, top, right, bottom, rad) = (
        front.left() + 2.5,
        front.top() - 2.5,
        front.right() + 2.5,
        front.bottom() - 2.5,
        2.5,
    );
    let mut pts = vec![Pos2::new(l, front.top())];
    corner(&mut pts, Pos2::new(l + rad, top + rad), rad, 180.0);
    corner(&mut pts, Pos2::new(right - rad, top + rad), rad, 270.0);
    corner(&mut pts, Pos2::new(right - rad, bottom - rad), rad, 0.0);
    p.add(egui::Shape::line(pts.clone(), Stroke::new(GLYPH, c)));
    p.circle_filled(pts[0], GLYPH / 2.0, c);
    p.circle_filled(pts[pts.len() - 1], GLYPH / 2.0, c);
}

/// A quarter circle's points, clockwise on screen from `from` degrees.
fn corner(pts: &mut Vec<Pos2>, centre: Pos2, rad: f32, from: f32) {
    for k in 0..=6 {
        let a = (from + 90.0 * k as f32 / 6.0).to_radians();
        pts.push(centre + vec2(a.cos(), a.sin()) * rad);
    }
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

    /// Issue #72: a maximized window isn't maximized while fullscreen, and
    /// is maximized again after.
    #[test]
    fn fullscreen_leaves_maximized_and_comes_back() {
        use ViewportCommand as V;
        assert_eq!(
            fullscreen_steps(true, true, false),
            [V::Maximized(false), V::Fullscreen(true)]
        );
        assert_eq!(
            fullscreen_steps(false, false, true),
            [V::Fullscreen(false), V::Maximized(true)]
        );
        // A normal window just goes fullscreen and back.
        assert_eq!(fullscreen_steps(true, false, false), [V::Fullscreen(true)]);
        assert_eq!(fullscreen_steps(false, false, false), [V::Fullscreen(false)]);
    }
}
