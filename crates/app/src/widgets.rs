//! Small building blocks shared by the shell: toolbar buttons, dividers and
//! drag handles. Hover shading uses `t.hover_wash()` (a touch of the text
//! colour), which shows on every surface; `t.hover` alone nearly matches
//! cards in some themes.

use crate::icons::ph;
use crate::motion;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use opentern_series::study::within;

/// A square icon button, as in the drawing toolbar and the widget rail.
/// `active` marks the selected tool or open widget.
pub fn tool_button(ui: &mut Ui, t: &Theme, glyph: &str, tip: &str, active: bool, size: f32) -> Response {
    let (_, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    tool_button_look(ui, t, resp, glyph, tip, active)
}

/// A `tool_button`'s look on a response the caller made (a button laid
/// out by hand, or sensing drags too).
pub fn tool_button_look(ui: &Ui, t: &Theme, resp: Response, glyph: &str, tip: &str, active: bool) -> Response {
    let rect = resp.rect;
    let hover = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::MICRO);
    let on = motion::toggle(ui.ctx(), resp.id.with("on"), active, motion::MICRO);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let r = CornerRadius::same(7);
        p.rect_filled(rect, r, motion::with_alpha(t.hover_wash(), hover));
        p.rect_filled(rect, r, motion::with_alpha(t.accent_soft(), on));
        let color = motion::lerp_color(motion::lerp_color(t.text2, t.text, hover), t.accent, on);
        paint_icon(p, rect.center(), glyph, rect.height() * 0.56, color);
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    // On a rail the next button is right under it.
    let rail = ui.layout().is_vertical() && ui.max_rect().width() < 64.0;
    match tip {
        "" => resp,
        _ if rail => resp.tip_beside(tip),
        _ => resp.tip(tip),
    }
}

/// An icon button that answers the press: it gives way under the pointer
/// and springs back, and an icon that changes (pause to play) turns into
/// the new one. `on` lights it up; `alpha` fades it in with its row.
pub fn live_button(ui: &Ui, t: &Theme, resp: Response, glyph: &str, tip: &str, on: bool, alpha: f32) -> Response {
    let (rect, ctx) = (resp.rect, ui.ctx());
    let hover = motion::toggle(ctx, resp.id, resp.hovered(), motion::MICRO);
    let lit = motion::toggle(ctx, resp.id.with("on"), on, motion::MICRO);
    // Down fast, back up a little slower.
    let press = match resp.is_pointer_button_down_on() {
        true => motion::tween(ctx, resp.id.with("press"), 1.0, 0.07),
        false => motion::tween(ctx, resp.id.with("press"), 0.0, 0.26),
    };
    // The icon it showed before, and how many times that has changed.
    let key = resp.id.with("glyphs");
    let mut icons: (String, String, u32) = ui
        .data(|d| d.get_temp(key))
        .unwrap_or_else(|| (glyph.into(), String::new(), 0));
    if icons.0 != glyph {
        icons = (glyph.into(), std::mem::take(&mut icons.0), icons.2 + 1);
    }
    let n = icons.2 as f32;
    let turn = 1.0 - (n - motion::tween(ctx, resp.id.with("turn"), n, 0.3)).clamp(0.0, 1.0);
    if ui.is_rect_visible(rect) && alpha > 0.0 {
        let p = ui.painter();
        let shape = rect.shrink(1.0 + press);
        let r = CornerRadius::same(7);
        p.rect_filled(shape, r, motion::with_alpha(t.hover_wash(), hover * alpha));
        p.rect_filled(shape, r, motion::with_alpha(t.accent_soft(), lit * alpha));
        let color = motion::lerp_color(motion::lerp_color(t.text2, t.text, hover), t.accent, lit);
        let draw = |glyph: &str, size: f32, shown: f32| {
            let color = motion::with_alpha(color, alpha * shown.clamp(0.0, 1.0));
            let tall = rect.height() * 0.56;
            let mut s = if glyph == ph::PLAY {
                play_shape(Pos2::ZERO, tall, color)
            } else {
                let galley = p.layout_no_wrap(glyph.to_string(), theme::regular(tall), color);
                egui::Shape::galley((-galley.size() / 2.0).to_pos2(), galley, color)
            };
            let at = egui::emath::TSTransform::from_translation(rect.center().to_vec2());
            s.transform(at * egui::emath::TSTransform::from_scaling(size * (1.0 - 0.18 * press)));
            p.add(s);
        };
        if turn < 1.0 {
            draw(&icons.1, 1.0 - 0.5 * turn, 1.0 - 2.0 * turn);
        }
        draw(glyph, 0.5 + 0.5 * motion::ease_out_back(turn), turn);
    }
    ui.data_mut(|d| d.insert_temp(key, icons));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(tip)
}

/// A text (optionally icon + text) button for the top bar. `active` shows
/// it as selected, like the current interval.
pub fn bar_button(ui: &mut Ui, t: &Theme, icon: Option<&str>, text: &str, tip: &str, active: bool) -> Response {
    bar_button_in(ui, t, icon, text, tip, active, false)
}

/// A change in %, in a soft pill of its colour with an arrow for its
/// direction, ending at `end` (the middle of its right side). All are as wide
/// as "99.99%" needs, so a column of them lines up.
pub fn change_pill(p: &egui::Painter, t: &Theme, end: Pos2, pct: f64) {
    pill(p, t, pct, |w| pos2(end.x - w, end.y));
}

/// The same, starting at `at` (the middle of its left side); its rect.
pub fn change_pill_from(p: &egui::Painter, t: &Theme, at: Pos2, pct: f64) -> Rect {
    pill(p, t, pct, |_| at)
}

fn pill(p: &egui::Painter, t: &Theme, pct: f64, left: impl Fn(f32) -> Pos2) -> Rect {
    let text = crate::format::signed_pct(pct.abs());
    let text = text.trim_start_matches('+').to_string();
    let flat = text == crate::format::signed_pct(0.0);
    let ink = match pct >= 0.0 {
        _ if flat => t.text2,
        true => t.up(),
        false => t.down(),
    };
    let galley = p.layout_no_wrap(text, theme::semibold(12.0), ink);
    let size = vec2((galley.size().x + 31.0).max(76.0), 22.0);
    let at = left(size.x);
    let r = Rect::from_min_size(pos2(at.x, at.y - size.y / 2.0), size);
    p.rect_filled(r, CornerRadius::same(7), motion::with_alpha(ink, 0.13));
    let wide = galley.size().x + if flat { 0.0 } else { 13.0 };
    let mut x = r.center().x - wide / 2.0;
    if !flat {
        let up = if pct > 0.0 { 1.0 } else { -1.0 };
        let c = pos2(x + 4.0, at.y);
        let tip = c + vec2(3.2, -3.2 * up);
        let line = Stroke::new(1.4, ink);
        p.line_segment([c - vec2(3.2, -3.2 * up), tip], line);
        let head = vec![tip - vec2(5.0, 0.0), tip, tip + vec2(0.0, 5.0 * up)];
        p.add(egui::Shape::line(head, line));
        x += 13.0;
    }
    p.galley(pos2(x, at.y - galley.size().y / 2.0), galley, ink);
    r
}

/// A small chart of these prices: a line in the colour of where they went,
/// a wash under it that fades out, and a dot on the last one.
pub fn trend(p: &egui::Painter, t: &Theme, r: Rect, closes: &[f64]) {
    let (Some(first), Some(last)) = (closes.first(), closes.last()) else {
        return;
    };
    let ends = |(a, b): (f64, f64), c: &f64| (a.min(*c), b.max(*c));
    let (lo, hi) = closes.iter().fold((f64::INFINITY, f64::NEG_INFINITY), ends);
    let span = hi - lo;
    if closes.len() < 2 || !span.is_finite() {
        return;
    }
    let ink = if last >= first { t.up() } else { t.down() };
    let step = r.width() / (closes.len() - 1) as f32;
    let y = |c: f64| match span > 0.0 {
        true => r.bottom() - r.height() * ((c - lo) / span) as f32,
        false => r.center().y,
    };
    let pts: Vec<Pos2> = (0..closes.len())
        .map(|i| pos2(r.left() + step * i as f32, y(closes[i])))
        .collect();
    let mut wash = egui::Mesh::default();
    let floor = r.bottom() + 3.0;
    for (i, q) in pts.iter().enumerate() {
        let deep = 0.22 * ((floor - q.y) / (floor - r.top())).clamp(0.0, 1.0);
        wash.colored_vertex(*q, motion::with_alpha(ink, deep));
        wash.colored_vertex(pos2(q.x, floor), motion::with_alpha(ink, 0.0));
        if i > 0 {
            let k = 2 * i as u32;
            wash.add_triangle(k - 2, k - 1, k);
            wash.add_triangle(k - 1, k + 1, k);
        }
    }
    p.add(egui::Shape::mesh(wash));
    let end = pts[pts.len() - 1];
    p.add(egui::Shape::line(pts, Stroke::new(1.5, ink)));
    p.circle_filled(end, 4.0, motion::with_alpha(ink, 0.22));
    p.circle_filled(end, 2.0, ink);
}

/// The width of a `bar_square`, and the gap between them (`SQUARE_GAP`):
/// the top bar's right end and the window buttons line up in columns over
/// the right rail (8 points of the bar's margin + 15 = half the rail).
pub const SQUARE: f32 = 30.0;
pub const SQUARE_GAP: f32 = 2.0;

/// A `bar_button` with only an icon, exactly `SQUARE` wide, for buttons
/// that line up in columns (the top bar's right end, the window buttons).
pub fn bar_square(ui: &mut Ui, t: &Theme, icon: &str, tip: &str, active: bool) -> Response {
    bar_button_at(ui, t, Some(icon), "", tip, active, false, Some(SQUARE))
}

/// `bar_button` for a view that's open until it's clicked again (the
/// market overview, its heatmap): while `on`, it keeps its hover wash as
/// well as the accent, so it reads as selected and as the way out.
pub fn bar_toggle(ui: &mut Ui, t: &Theme, icon: Option<&str>, text: &str, tip: &str, on: bool) -> Response {
    bar_button_in(ui, t, icon, text, tip, on, true)
}

fn bar_button_in(
    ui: &mut Ui,
    t: &Theme,
    icon: Option<&str>,
    text: &str,
    tip: &str,
    active: bool,
    held: bool,
) -> Response {
    bar_button_at(ui, t, icon, text, tip, active, held, None)
}

#[allow(clippy::too_many_arguments)]
fn bar_button_at(
    ui: &mut Ui,
    t: &Theme,
    icon: Option<&str>,
    text: &str,
    tip: &str,
    active: bool,
    held: bool,
    width: Option<f32>,
) -> Response {
    // The icon at the toolbars' size (as `tool_button` draws it), the text
    // at the bar's.
    let mut job = egui::text::LayoutJob::default();
    let fmt = |font| egui::TextFormat {
        font_id: font,
        color: t.text,
        valign: egui::Align::Center,
        ..Default::default()
    };
    if let Some(i) = icon {
        job.append(i, 0.0, fmt(theme::regular(16.8)));
    }
    if !text.is_empty() {
        let gap = if icon.is_some() { 6.0 } else { 0.0 };
        job.append(text, gap, fmt(theme::medium(13.0)));
    }
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let h = 30.0;
    let w = width.unwrap_or((galley.size().x + 16.0).max(h));
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let hover = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::MICRO);
    let wash = hover.max(motion::toggle(
        ui.ctx(),
        resp.id.with("held"),
        held && active,
        motion::MICRO,
    ));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), wash));
        let color = if active {
            t.accent
        } else {
            motion::lerp_color(t.text2, t.text, hover.max(0.35))
        };
        p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, color);
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if tip.is_empty() { resp } else { resp.tip(tip) }
}

/// A square top-bar button showing a drawn icon (`paint` gets the icon's
/// rect and colour); `active` shows it selected, like the current
/// interval: the icon in the accent colour.
pub fn bar_icon_toggle(
    ui: &mut Ui,
    t: &Theme,
    tip: &str,
    active: bool,
    paint: impl FnOnce(&egui::Painter, Rect, Color32),
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    let hover = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::MICRO);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(7), motion::with_alpha(t.hover_wash(), hover));
        let c = if active {
            t.accent
        } else {
            motion::lerp_color(t.text2, t.text, hover.max(0.35))
        };
        paint(p, Rect::from_center_size(rect.center(), vec2(17.0, 17.0)), c);
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if tip.is_empty() { resp } else { resp.tip(tip) }
}

/// The widest of `texts` in `font`, so a list can make room for longer
/// languages.
pub fn widest<'a>(ui: &Ui, font: egui::FontId, texts: impl IntoIterator<Item = &'a str>) -> f32 {
    texts
        .into_iter()
        .map(|s| {
            ui.painter()
                .layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE)
                .size()
                .x
        })
        .fold(0.0, f32::max)
}

/// A row of tabs at most `room` wide that scrolls sideways when they don't
/// fit. `tabs` is told when to bring the open one into view: when it, the
/// language or the room changes (not every frame, so it can be scrolled away).
pub fn tab_scroll<K: Copy + PartialEq + Send + Sync + 'static>(
    ui: &mut Ui,
    id: &'static str,
    open: K,
    room: f32,
    tabs: impl FnOnce(&mut Ui, bool),
) {
    // Each row its own (a desk has several): two sharing it undid each
    // other's every frame.
    let seen_id = ui.id().with((id, "seen"));
    let now = (open, crate::i18n::current() as u8, room as i32);
    let reveal = ui.data(|d| d.get_temp(seen_id)) != Some(now);
    ui.data_mut(|d| d.insert_temp(seen_id, now));
    // The fade at an end that scrolls on only when there is one: it was
    // drawn over the last tab and the line under the row.
    let more_id = seen_id.with("more");
    let more = ui.data(|d| d.get_temp(more_id)).unwrap_or(false);
    ui.scope(|ui| {
        ui.style_mut().always_scroll_the_only_direction = true;
        if !more {
            ui.spacing_mut().scroll.fade.strength = 0.0;
        }
        let out = egui::ScrollArea::horizontal()
            .id_salt(id)
            .max_width(room)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| tabs(ui, reveal));
        let now_more = out.content_size.x > out.inner_rect.width() + 1.0;
        if now_more != more {
            ui.data_mut(|d| d.insert_temp(more_id, now_more));
        }
    });
}

/// A thin vertical rule between groups in a horizontal bar.
pub fn vdivider(ui: &mut Ui, t: &Theme) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, 22.0), Sense::hover());
    ui.painter()
        .vline(rect.center().x, rect.y_range(), Stroke::new(1.0, t.border));
}

/// A thin horizontal rule between groups in a vertical bar.
pub fn hdivider(ui: &mut Ui, t: &Theme, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 9.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range().shrink(6.0), rect.center().y, Stroke::new(1.0, t.border));
}

/// An invisible strip that can be dragged to resize a panel. Returns the
/// drag delta along its axis this frame (0 when idle) and paints a faint
/// accent line while hovered or dragged.
pub fn drag_handle(ui: &mut Ui, t: &Theme, rect: Rect, id: &str, vertical: bool) -> f32 {
    handle(ui, t, rect, id, vertical, !vertical)
}

/// A `drag_handle` that shows only on hover, as the side handles do: for
/// an edge inside a card (the Script Editor's Problems panel).
pub fn quiet_handle(ui: &mut Ui, t: &Theme, rect: Rect, id: &str, vertical: bool) -> f32 {
    handle(ui, t, rect, id, vertical, false)
}

fn handle(ui: &mut Ui, t: &Theme, rect: Rect, id: &str, vertical: bool, resting: bool) -> f32 {
    let resp = ui.interact(rect, ui.id().with(id), Sense::drag());
    let lit = motion::toggle(ui.ctx(), resp.id, resp.hovered() || resp.dragged(), motion::MICRO);
    // A faint grip in the middle (`resting`), so it's clear where to drag;
    // on hover the grip takes the accent and a thin line marks the edge.
    let c = rect.center();
    let grip = if vertical {
        Rect::from_center_size(c, egui::vec2(5.0, 44.0))
    } else {
        Rect::from_center_size(c, egui::vec2(44.0, 5.0))
    };
    let p = ui.painter();
    if lit > 0.0 {
        let line = motion::with_alpha(t.accent, lit * 0.75);
        if vertical {
            p.vline(c.x, rect.y_range(), Stroke::new(2.0, line));
        } else {
            p.hline(rect.x_range(), c.y, Stroke::new(2.0, line));
        }
    }
    // Side handles sit in the gap between cards, where a resting grip reads
    // as a scrollbar: they show on hover only.
    let rest = if resting {
        t.text3.gamma_multiply(0.55)
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(grip, CornerRadius::same(3), motion::lerp_color(rest, t.accent, lit));
    let resp = resp.on_hover_cursor(if vertical {
        egui::CursorIcon::ResizeHorizontal
    } else {
        egui::CursorIcon::ResizeVertical
    });
    let d = resp.drag_delta();
    if vertical { d.x } else { d.y }
}

// ------------------------------------------------------------- form controls
//
// After Magpie's widgets. Colours come from the active visuals (accent =
// `selection.stroke`, edges = `widgets.inactive.bg_stroke`), so these drop
// into any code without a theme to hand.

fn accent(v: &egui::Visuals) -> Color32 {
    // The theme puts its accent here at full strength (the selection
    // stroke has it at 60%, for focus rings).
    v.hyperlink_color
}

/// Text on an accent fill: near-black on a bright accent, white on a deep
/// one, so a button's label always reads.
pub fn ink_on(fill: Color32) -> Color32 {
    let l = |c: u8| {
        let c = c as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let lum = 0.2126 * l(fill.r()) + 0.7152 * l(fill.g()) + 0.0722 * l(fill.b());
    if lum > 0.36 {
        Color32::from_rgb(4, 21, 13)
    } else {
        Color32::WHITE
    }
}

/// A rounded checkbox: an accent square with a drawn tick when on.
/// Drop-in for `Ui::checkbox`.
pub fn checkbox(ui: &mut Ui, on: &mut bool, label: impl Into<egui::WidgetText>) -> Response {
    let v = ui.visuals().clone();
    let text = label.into();
    let galley = (!text.is_empty()).then(|| {
        text.into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
    });
    let box_s = 17.0;
    let w = box_s + galley.as_ref().map_or(0.0, |g| g.size().x + 8.0);
    let h = galley.as_ref().map_or(box_s, |g| g.size().y).max(24.0);
    let (rect, mut resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let k = motion::toggle(ui.ctx(), resp.id.with("on"), *on, motion::MICRO);
    let hover = motion::toggle(ui.ctx(), resp.id.with("h"), resp.hovered(), motion::MICRO);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let b = Rect::from_center_size(
            egui::pos2(rect.left() + box_s / 2.0, rect.center().y),
            vec2(box_s, box_s),
        );
        let edge = motion::lerp_color(v.widgets.inactive.bg_stroke.color, v.text_color(), hover * 0.35);
        p.rect(
            b,
            CornerRadius::same(5),
            motion::lerp_color(v.extreme_bg_color, accent(&v), k),
            Stroke::new(1.0, motion::lerp_color(edge, accent(&v), k)),
            egui::StrokeKind::Inside,
        );
        if k > 0.01 {
            let c = motion::with_alpha(ink_on(accent(&v)), k);
            let pts = [
                b.left_top() + vec2(4.4, 8.8),
                b.left_top() + vec2(7.2, 11.6),
                b.left_top() + vec2(12.8, 5.6),
            ];
            p.add(egui::Shape::line(pts.to_vec(), Stroke::new(1.8, c)));
        }
        if let Some(g) = galley {
            let pos = egui::pos2(b.right() + 8.0, rect.center().y - g.size().y / 2.0);
            p.galley(pos, g, v.text_color());
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Content that unfolds and folds with the tiles' glide: its height eases
/// with `open` (and it fades), clipped meanwhile; the full height is last
/// frame's. Everything that opens in place goes through here.
pub fn unfold(ui: &mut Ui, id: egui::Id, open: bool, add: impl FnOnce(&mut Ui)) {
    let k = motion::glide(ui.ctx(), id, open);
    unfold_by(ui, id, k, add);
}

/// [`unfold`], `k` open (0 to 1).
pub fn unfold_by(ui: &mut Ui, id: egui::Id, k: f32, add: impl FnOnce(&mut Ui)) {
    if k > 0.0 {
        let d = Drawer::begin(ui, id, k);
        add(ui);
        d.end(ui);
    }
}

/// A section's rows in a list drawn row by row, opening and folding as
/// [`unfold`]'s do, the rows below following. Begin it with [`drawer`] after
/// the section's head and end it with [`Drawer::end`] after its last row; in
/// between, the `Ui` is the section's own.
#[must_use]
pub struct Drawer {
    id: egui::Id,
    k: f32,
    full: f32,
    /// The list's `Ui`, while the section's stands in for it.
    list: Ui,
}

/// `None`: shut, its rows aren't drawn.
pub fn drawer(ui: &mut Ui, id: egui::Id, open: bool) -> Option<Drawer> {
    let k = motion::glide(ui.ctx(), id, open);
    (open || k > 0.0).then(|| Drawer::begin(ui, id, k))
}

impl Drawer {
    fn begin(ui: &mut Ui, id: egui::Id, k: f32) -> Drawer {
        // (Not measured yet: laid out unseen.)
        let full: f32 = ui.data(|d| d.get_temp(id.with("h"))).unwrap_or(0.0);
        let room = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), f32::INFINITY));
        let mut own = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(id)
                .max_rect(room)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        if k < 1.0 {
            own.multiply_opacity(k);
            let clip = own.clip_rect();
            own.set_clip_rect(clip.with_max_y(clip.max.y.min(room.top() + full * k)));
        }
        std::mem::swap(ui, &mut own);
        Drawer { id, k, full, list: own }
    }

    pub fn end(mut self, ui: &mut Ui) {
        std::mem::swap(ui, &mut self.list);
        let own = self.list;
        let h = own.min_rect().height();
        ui.data_mut(|d| d.insert_temp(self.id.with("h"), h));
        let shown = if self.k < 1.0 { (self.full * self.k).min(h) } else { h };
        ui.allocate_exact_size(vec2(own.max_rect().width(), shown), Sense::hover());
        // The gap under it opens along with it, so nothing jumps at either end.
        if self.k < 1.0 {
            ui.add_space(-ui.spacing().item_spacing.y * (1.0 - self.k));
        }
    }
}

/// A caret pointing right, turned down by `k` (0 shut, 1 open).
pub fn caret(p: &egui::Painter, at: egui::Pos2, k: f32, size: f32, color: Color32) {
    use std::f32::consts::FRAC_PI_2;
    let glyph = crate::icons::ph::CARET_DOWN.to_string();
    turned(p, at, &glyph, (k - 1.0) * FRAC_PI_2, size, color);
}

/// An icon turned about its own centre.
pub fn turned(p: &egui::Painter, at: egui::Pos2, glyph: &str, angle: f32, size: f32, color: Color32) {
    let galley = p.layout_no_wrap(glyph.to_string(), theme::regular(size), color);
    let from = at - egui::emath::Rot2::from_angle(angle) * (galley.size() / 2.0);
    p.add(egui::epaint::TextShape::new(from, galley, color).with_angle(angle));
}

/// A choice without the room for its buttons: the one picked and a caret,
/// the rest in its menu. Tab rows in small tiles fold into this.
pub fn folded<V: PartialEq + Copy>(
    ui: &mut Ui,
    id: egui::Id,
    current: &mut V,
    options: &[(V, &str)],
    max_w: f32,
) -> egui::InnerResponse<bool> {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let wd = (widest(ui, font, options.iter().map(|o| o.1)) + 46.0)
        .min(max_w)
        .max(44.0);
    let now = options.iter().find(|o| o.0 == *current).map_or("", |o| o.1);
    let h = ui.spacing().interact_size.y.max(26.0);
    let mut changed = false;
    // egui's combo cuts its text to the room it's given, not to its width.
    let r = ui
        .allocate_ui_with_layout(vec2(wd, h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            combo(id).selected_text(now).width(wd).truncate().show_ui(ui, |ui| {
                for (v, name) in options {
                    changed |= option_value(ui, current, *v, *name).changed();
                }
            })
        })
        .inner
        .response;
    egui::InnerResponse::new(changed, r)
}

/// A round radio button. Drop-in for `Ui::radio_value`.
pub fn radio<V: PartialEq>(ui: &mut Ui, current: &mut V, value: V, label: impl Into<egui::WidgetText>) -> Response {
    let v = ui.visuals().clone();
    let galley = label.into().into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    let d = 17.0;
    // The ring sits a little in from the edge, so a clip at the edge (a
    // scroll area's) doesn't shave its stroke.
    let inset = 2.0;
    let size = vec2(inset + d + 8.0 + galley.size().x, galley.size().y.max(24.0));
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    let mut sel = *current == value;
    if resp.clicked() && !sel {
        *current = value;
        sel = true;
        resp.mark_changed();
    }
    let k = motion::toggle(ui.ctx(), resp.id.with("on"), sel, motion::MICRO);
    let hover = motion::toggle(ui.ctx(), resp.id.with("h"), resp.hovered(), motion::MICRO);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let c = egui::pos2(rect.left() + inset + d / 2.0, rect.center().y);
        // A ring that turns the accent when picked, with an accent dot
        // growing in its middle (no solid disc with a dark dot).
        let a = accent(&v);
        let edge = motion::lerp_color(v.widgets.inactive.bg_stroke.color, v.text_color(), hover * 0.35);
        p.circle(
            c,
            d / 2.0 - 0.75,
            v.text_edit_bg_color(),
            Stroke::new(1.5, motion::lerp_color(edge, a, k)),
        );
        if k > 0.01 {
            p.circle_filled(c, 4.2 * k, a);
        }
        let pos = egui::pos2(rect.left() + inset + d + 8.0, rect.center().y - galley.size().y / 2.0);
        p.galley(pos, galley, v.text_color());
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A segmented control (dialog tabs and small either/or choices) with a
/// sliding highlight. Returns true when the choice changed.
pub fn segmented<V: PartialEq + Copy>(ui: &mut Ui, t: &Theme, current: &mut V, options: &[(V, &str)]) -> bool {
    segmented_within(ui, t, current, options, f32::INFINITY)
}

/// `segmented`, its options closer together (down to half the usual
/// padding) to stay within `max_w`; past that it folds into a dropdown.
pub fn segmented_within<V: PartialEq + Copy>(
    ui: &mut Ui,
    t: &Theme,
    current: &mut V,
    options: &[(V, &str)],
    max_w: f32,
) -> bool {
    let id = ui.next_auto_id().with("seg");
    let font = theme::medium(12.5);
    let galleys: Vec<_> = options
        .iter()
        .map(|(_, o)| ui.painter().layout_no_wrap(o.to_string(), font.clone(), t.text))
        .collect();
    let text: f32 = galleys.iter().map(|g| g.size().x).sum();
    let pad = ((max_w - 6.0 - text) / options.len().max(1) as f32).clamp(12.0, 24.0);
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + pad).collect();
    let total: f32 = widths.iter().sum::<f32>() + 6.0;
    if total > max_w + 1.0 {
        return folded(ui, id, current, options, max_w).inner;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(total, 32.0), Sense::hover());
    let p = ui.painter().clone();
    let track = if t.dark { t.bg } else { t.sidebar };
    p.rect(
        rect,
        CornerRadius::same(9),
        track,
        Stroke::new(1.0, motion::with_alpha(t.border, 0.7)),
        egui::StrokeKind::Inside,
    );
    let mut changed = false;
    let mut x = rect.left() + 3.0;
    let mut rects = Vec::new();
    let mut hovers = Vec::new();
    for (i, w) in widths.iter().enumerate() {
        let r = Rect::from_min_size(egui::pos2(x, rect.top() + 3.0), vec2(*w, rect.height() - 6.0));
        let resp = ui
            .interact(r, id.with(i), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        hovers.push(motion::hover(&resp));
        if resp.clicked() && *current != options[i].0 {
            *current = options[i].0;
            changed = true;
        }
        rects.push(r);
        x += w;
    }
    let sel = options.iter().position(|(v, _)| v == current);
    if let Some(target) = sel.and_then(|s| rects.get(s)) {
        let l = motion::tween(ui.ctx(), id.with("l"), target.left(), motion::STANDARD);
        let r = motion::tween(ui.ctx(), id.with("r"), target.right(), motion::STANDARD);
        let hl = Rect::from_x_y_ranges(l..=r, target.y_range());
        p.rect_filled(
            hl.translate(vec2(0.0, 1.0)),
            CornerRadius::same(7),
            Color32::from_black_alpha(if t.dark { 50 } else { 14 }),
        );
        let fill = if t.dark {
            t.elevated.lerp_to_gamma(t.text, 0.10)
        } else {
            t.card
        };
        p.rect_filled(hl, CornerRadius::same(7), fill);
    }
    for (i, (g, r)) in galleys.into_iter().zip(&rects).enumerate() {
        let c = if Some(i) == sel {
            t.text
        } else {
            motion::lerp_color(t.text2, t.text, 0.6 * hovers[i])
        };
        p.galley(r.center() - g.size() / 2.0, g, c);
    }
    changed
}

/// Button looks: a filled accent button for the main action, a quiet
/// bordered one for the rest, and a red-tinted one for deleting.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Secondary,
    Danger,
}

pub fn button(ui: &mut Ui, kind: Kind, enabled: bool, icon: Option<&str>, label: &str) -> Response {
    let v = ui.visuals().clone();
    let font = theme::medium(13.0);
    let text = match icon {
        Some(i) if !label.is_empty() => format!("{i}  {label}"),
        Some(i) => i.to_string(),
        None => label.to_string(),
    };
    let galley = if icon == Some(ph::PLAY) {
        // Its room only: the triangle is ours (`play_shape`).
        let mut job = egui::text::LayoutJob::default();
        let (glyph, label) = text.split_at(ph::PLAY.len());
        job.append(glyph, 0.0, egui::TextFormat::simple(font.clone(), Color32::TRANSPARENT));
        job.append(label, 0.0, egui::TextFormat::simple(font, Color32::PLACEHOLDER));
        ui.painter().layout_job(job)
    } else {
        ui.painter().layout_no_wrap(text, font, Color32::PLACEHOLDER)
    };
    // An icon alone is a square (the screener's +, settings and ×).
    let size = if label.is_empty() {
        vec2(32.0, 32.0)
    } else {
        vec2((galley.size().x + 28.0).max(72.0), 32.0)
    };
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let hover = motion::toggle(ui.ctx(), resp.id.with("h"), enabled && resp.hovered(), motion::MICRO);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let a = accent(&v);
        let neg = v.error_fg_color;
        let (bg, stroke, fg) = match kind {
            // Away from its own lightness: white on a near-white accent
            // showed nothing.
            Kind::Primary => {
                let light = ink_on(a) != Color32::WHITE;
                let (to, by) = match light {
                    true => (Color32::BLACK, 0.18),
                    false => (Color32::WHITE, 0.16),
                };
                (motion::lerp_color(a, to, by * hover), Stroke::NONE, ink_on(a))
            }
            Kind::Secondary => (
                motion::lerp_color(v.widgets.inactive.bg_fill, v.widgets.hovered.bg_fill, hover),
                Stroke::new(
                    1.0,
                    motion::lerp_color(v.widgets.inactive.bg_stroke.color, motion::with_alpha(a, 0.6), hover),
                ),
                v.text_color(),
            ),
            Kind::Danger => (
                motion::with_alpha(neg, 0.10 + 0.16 * hover),
                Stroke::new(1.0, motion::with_alpha(neg, 0.35 + 0.45 * hover)),
                neg,
            ),
        };
        let fade = if enabled { 1.0 } else { 0.45 };
        p.rect(
            rect,
            CornerRadius::same(8),
            motion::with_alpha(bg, fade * bg.a() as f32 / 255.0),
            stroke,
            egui::StrokeKind::Inside,
        );
        let (at, fg) = (rect.center() - galley.size() / 2.0, motion::with_alpha(fg, fade));
        let glyph = galley.rows.first().and_then(|r| r.glyphs.first());
        if let Some(g) = glyph.filter(|_| icon == Some(ph::PLAY)) {
            let c = pos2(at.x + g.pos.x + g.advance_width / 2.0, rect.center().y);
            p.add(play_shape(c, 14.0, fg));
        }
        p.galley(at, galley, fg);
    }
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// A [`button`] that's its icon alone where there's no room (`slim`), its
/// label in the tooltip.
pub fn button_in(ui: &mut Ui, slim: bool, kind: Kind, enabled: bool, icon: &str, label: &str) -> Response {
    if slim {
        button(ui, kind, enabled, Some(icon), "").tip(label)
    } else {
        button(ui, kind, enabled, Some(icon), label)
    }
}

pub fn primary(ui: &mut Ui, label: &str) -> Response {
    button(ui, Kind::Primary, true, None, label)
}

pub fn secondary(ui: &mut Ui, label: &str) -> Response {
    button(ui, Kind::Secondary, true, None, label)
}

/// A single-line text field with room to breathe (egui's default margin
/// makes fields shorter than the dropdowns beside them).
pub fn field(text: &mut dyn egui::TextBuffer) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).margin(vec2(12.0, 8.0))
}

/// What a password box holds while its secret is saved in the keychain
/// and nothing new is typed: the dots of a filled box, so it's clear the
/// key is there (pasting over them replaces it). Never the secret itself.
pub fn saved_secret(ui: &Ui) -> egui::RichText {
    egui::RichText::new("•".repeat(24)).color(ui.visuals().text_color())
}

/// Decimal places worth showing for `x` (up to 4): 2.5 → 1, 0.25 → 2.
pub fn decimals_of(x: f64) -> usize {
    (0..4)
        .find(|&d| ((x * 10f64.powi(d as i32)).round() - x * 10f64.powi(d as i32)).abs() < 1e-9)
        .unwrap_or(4)
}

/// A number box. A click puts the cursor where it lands (nothing gets
/// selected), typing edits the number, and ↑/↓ add or take away `step`,
/// kept within `min..=max`. `decimals` is how many places it shows (0 for
/// whole numbers). True when the value changed.
#[allow(clippy::too_many_arguments)]
pub fn number(ui: &mut Ui, id: egui::Id, value: &mut f64, step: f64, min: f64, max: f64, decimals: usize) -> bool {
    number_box(ui, id, value, (step, min, max), decimals, &|v| {
        format!("{v:.decimals$}")
    })
}

/// A number box that shows only the places its value has (up to `most`:
/// 0.25, 1500, 0.00012), with a unit after it ("%", "×") unless `unit` is
/// empty. Otherwise like [`number`].
#[allow(clippy::too_many_arguments)]
pub fn amount(
    ui: &mut Ui,
    id: egui::Id,
    value: &mut f64,
    step: f64,
    min: f64,
    max: f64,
    most: usize,
    unit: &str,
) -> bool {
    let show = |v: f64| {
        let s = format!("{v:.most$}");
        let s = if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s
        };
        if s == "-0" { "0".to_string() } else { s }
    };
    if unit.is_empty() {
        return number_box(ui, id, value, (step, min, max), most, &show);
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let changed = number_box(ui, id, value, (step, min, max), most, &show);
        ui.label(egui::RichText::new(unit).color(ui.visuals().weak_text_color()));
        changed
    })
    .inner
}

/// A box for a whole number of any integer type (bars, runs, lines), with
/// a unit after it unless `unit` is empty.
pub fn whole<T>(ui: &mut Ui, id: egui::Id, v: &mut T, step: f64, min: f64, max: f64, unit: &str) -> bool
where
    T: Copy + TryInto<i64> + TryFrom<i64>,
{
    let mut x = (*v).try_into().unwrap_or(0) as f64;
    if amount(ui, id, &mut x, step, min, max, 0, unit)
        && let Ok(n) = T::try_from(x as i64)
    {
        *v = n;
        return true;
    }
    false
}

/// [`number`] and [`amount`]: `decimals` is the most places a value keeps
/// (0: whole numbers), `fmt` how it's shown.
fn number_box(
    ui: &mut Ui,
    id: egui::Id,
    value: &mut f64,
    (step, min, max): (f64, f64, f64),
    decimals: usize,
    fmt: &dyn Fn(f64) -> String,
) -> bool {
    let key = id.with("typed");
    let focused = ui.memory(|m| m.has_focus(id));
    // While it has the cursor, the text as typed (it may be half a number).
    let mut text = if focused {
        ui.data_mut(|d| d.get_temp::<String>(key))
            .unwrap_or_else(|| fmt(*value))
    } else {
        fmt(*value)
    };
    let mut changed = false;
    if focused {
        let (up, down) = ui.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
            )
        });
        let by = if up {
            step
        } else if down {
            -step
        } else {
            0.0
        };
        if by != 0.0 {
            let base = text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .unwrap_or(*value);
            // Rounded to what it shows, so steps of 0.1 never drift.
            let places = decimals.max(decimals_of(step)) as i32;
            let k = 10f64.powi(places);
            let v = within(((base + by) * k).round() / k, min, max);
            if v != *value {
                *value = v;
                changed = true;
            }
            text = fmt(v);
        }
    }
    let w = ui
        .painter()
        .layout_no_wrap(text.clone(), egui::FontId::proportional(14.0), Color32::WHITE)
        .size()
        .x;
    let resp = ui.add(field(&mut text).id(id).desired_width((w + 34.0).clamp(56.0, 160.0)));
    if resp.changed()
        && let Ok(v) = text.trim().parse::<f64>()
        && v.is_finite()
    {
        let v = within(if decimals == 0 { v.round() } else { v }, min, max);
        if v != *value {
            *value = v;
            changed = true;
        }
    }
    if resp.has_focus() {
        ui.data_mut(|d| d.insert_temp(key, text));
    } else {
        ui.data_mut(|d| d.remove::<String>(key));
    }
    changed
}

/// A multi-line text field with the same padding as [`field`], so its
/// text and hint sit where a single-line field's do.
pub fn area(text: &mut dyn egui::TextBuffer) -> egui::TextEdit<'_> {
    egui::TextEdit::multiline(text).margin(vec2(12.0, 8.0))
}

/// While text in the field `id` is selected by dragging, scrolls the scroll
/// area it's in once the pointer passes `view`'s edges, faster the further
/// out, so the selection keeps growing (issue #111). Call inside the scroll
/// area, after the field.
pub fn drag_autoscroll(ui: &Ui, id: egui::Id, view: Rect) {
    if !ui.ctx().is_being_dragged(id) {
        return;
    }
    let Some(p) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    let dt = ui.input(|i| i.stable_dt).min(0.05);
    // Points a second, by how far past the edge the pointer is.
    let speed = |past: f32| {
        if past > 0.0 {
            (200.0 + past * 12.0).min(4000.0) * dt
        } else {
            0.0
        }
    };
    // Positive moves the content down: back up the text.
    let delta = vec2(
        speed(view.left() - p.x) - speed(p.x - view.right()),
        speed(view.top() - p.y) - speed(p.y - view.bottom()),
    );
    if delta != egui::Vec2::ZERO {
        ui.scroll_with_delta_animation(delta, egui::style::ScrollAnimation::none());
        ui.ctx().request_repaint();
    }
}

/// A field's name, above it: small, medium weight, muted.
pub fn field_label(ui: &mut Ui, t: &Theme, text: &str) {
    ui.add_space(2.0);
    ui.label(egui::RichText::new(text).font(theme::medium(12.5)).color(t.text2));
    ui.add_space(-2.0);
}

/// A labelled field in a stacked form: the name above, the control below,
/// `width` wide.
pub fn stacked(ui: &mut Ui, t: &Theme, label: &str, width: f32, control: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_width(width);
        field_label(ui, t, label);
        control(ui);
    });
}

/// One side of a [`pair`]: its label and what draws its control (given
/// the width it has).
pub type Half<'a> = (&'a str, &'a mut dyn FnMut(&mut Ui, f32));

/// Two stacked fields side by side, each half the row.
pub fn pair(ui: &mut Ui, t: &Theme, left: Half<'_>, right: Half<'_>) {
    halves(ui, t, left, &mut [right]);
}

/// A stacked field on the left half of the row, and the right half shared
/// by `right` (one or more, side by side): its edges line up with a
/// [`pair`] above or below.
pub fn halves(ui: &mut Ui, t: &Theme, left: Half<'_>, right: &mut [Half<'_>]) {
    let gap = 12.0;
    let w = ((ui.available_width() - gap) / 2.0).floor();
    let n = right.len().max(1) as f32;
    let each = ((w - gap * (n - 1.0)) / n).floor();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        stacked(ui, t, left.0, w, |ui| (left.1)(ui, w));
        for (label, control) in right.iter_mut() {
            stacked(ui, t, label, each, |ui| control(ui, each));
        }
    });
}

/// A toggle chip: icon and label in a pill, filled with a wash of the
/// accent while on. For picking any of a few options (where to notify).
pub fn chip(ui: &mut Ui, t: &Theme, on: &mut bool, icon: &str, label: &str) -> Response {
    let font = theme::medium(13.0);
    let g = ui.painter().layout_no_wrap(format!("{icon}  {label}"), font, t.text);
    let size = vec2(g.size().x + 26.0, 32.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let k = motion::toggle(ui.ctx(), resp.id.with("on"), *on, motion::MICRO);
    let hover = motion::toggle(ui.ctx(), resp.id.with("h"), resp.hovered(), motion::MICRO);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        // Off: the field look. On: the rich accent fill, its edge, and
        // the label and icon in the accent's ink.
        let off_fill = motion::lerp_color(t.field(), t.hovered(t.field()), hover);
        let fill = motion::lerp_color(off_fill, t.accent_soft(), k);
        let edge = motion::lerp_color(t.edge(), t.accent_edge(), k);
        p.rect(
            rect,
            CornerRadius::same(8),
            fill,
            Stroke::new(1.0, edge),
            egui::StrokeKind::Inside,
        );
        let off = t.text2.lerp_to_gamma(t.text, hover * 0.5);
        let fg = motion::lerp_color(off, t.accent_ink(), k);
        p.galley_with_override_text_color(rect.center() - g.size() / 2.0, g, fg);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A slider: a small solid handle on a slim rail that fills with the
/// accent, and the value as plain text beside it (egui's own had a large
/// hollow handle and a framed number box).
pub fn slider(ui: &mut Ui, t: &Theme, value: &mut i32, range: std::ops::RangeInclusive<i32>, suffix: &str) -> Response {
    ui.horizontal(|ui| {
        let (lo, hi) = (*range.start(), *range.end());
        let r = ui
            .scope(|ui| {
                ui.spacing_mut().interact_size.y = 16.0;
                // egui's own rail and handle stay unseen: its rail runs past
                // the handle at both ends.
                let w = &mut ui.visuals_mut().widgets;
                for s in [&mut w.inactive, &mut w.hovered, &mut w.active] {
                    s.bg_fill = Color32::TRANSPARENT;
                    s.fg_stroke = Stroke::NONE;
                    s.bg_stroke = Stroke::NONE;
                }
                ui.add(egui::Slider::new(value, range).show_value(false).trailing_fill(false))
            })
            .inner;
        // The handle: white with a soft ring, where egui puts its own.
        let rad = r.rect.height() / 2.5;
        let span = r.rect.x_range().shrink(rad);
        let k = if hi > lo {
            (*value - lo) as f32 / (hi - lo) as f32
        } else {
            0.0
        };
        let c = egui::pos2(span.min + k * (span.max - span.min), r.rect.center().y);
        let p = ui.painter();
        // The rail ends under the handle, whichever end it's at.
        let rail = |to: f32, col: Color32| {
            let r = Rect::from_x_y_ranges(span.min..=to, c.y - 2.0..=c.y + 2.0);
            p.rect_filled(r, CornerRadius::same(2), col);
        };
        rail(span.max, t.field().lerp_to_gamma(t.text, 0.12));
        rail(c.x, t.accent);
        p.circle_filled(c + vec2(0.0, 1.0), rad + 1.0, Color32::from_black_alpha(70));
        p.circle_filled(
            c,
            rad + motion::hover_if(&r, r.hovered() || r.dragged()),
            Color32::WHITE,
        );
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(format!("{value}{suffix}"))
                .font(theme::medium(13.0))
                .color(t.text),
        );
        r.on_hover_cursor(egui::CursorIcon::PointingHand)
    })
    .inner
}

/// Underlined text to click; green under the pointer.
pub fn text_link(ui: &mut Ui, t: &Theme, text: &str) -> Response {
    let font = theme::regular(13.0);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, t.text2);
    let (r, resp) = ui.allocate_exact_size(galley.size(), Sense::click());
    let lit = motion::toggle(ui.ctx(), resp.id, resp.hovered() || resp.has_focus(), motion::MICRO);
    let col = motion::lerp_color(t.text2, t.accent, lit);
    let p = ui.painter();
    p.galley_with_override_text_color(r.min, galley, col);
    p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, col));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A hairline across the whole of a dialog's body, with air around it.
pub fn form_rule(ui: &mut Ui, t: &Theme) {
    ui.add_space(6.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .hline(r.x_range(), r.center().y, Stroke::new(1.0, t.border));
    ui.add_space(6.0);
}

/// A search field with the magnifying glass drawn in its own gutter, so
/// the text cursor never sits on top of it.
pub fn search_field(ui: &mut Ui, t: &Theme, text: &mut String, hint: &str, width: f32) -> Response {
    let r = ui.add(
        egui::TextEdit::singleline(text)
            // A little air between the cursor and the hint.
            .hint_text(egui::RichText::new(format!(" {hint}")).color(t.text3))
            .desired_width(width)
            .margin(egui::Margin {
                left: 34,
                right: 10,
                top: 8,
                bottom: 8,
            }),
    );
    ui.painter().text(
        egui::pos2(r.rect.left() + 17.0, r.rect.center().y),
        Align2::CENTER_CENTER,
        crate::icons::ph::MAGNIFYING_GLASS,
        theme::regular(15.0),
        if r.has_focus() { t.text2 } else { t.text3 },
    );
    r
}

/// Runs `add` with egui's hover look eased in, for its own widgets, which
/// switch looks in one frame. `id` is the widget's.
fn easing(ui: &mut Ui, id: egui::Id, add: impl FnOnce(&mut Ui) -> Response) -> Response {
    let id = id.with("eased");
    let over = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let k = motion::toggle(ui.ctx(), id, over, motion::MICRO);
    let before = ui.visuals().widgets.clone();
    let (a, b) = (&before.inactive, &before.hovered);
    let mix = |x: Stroke, y: Stroke| {
        Stroke::new(
            motion::lerp(x.width, y.width, k),
            motion::lerp_color(x.color, y.color, k),
        )
    };
    let mut now = *b;
    now.bg_fill = motion::lerp_color(a.bg_fill, b.bg_fill, k);
    now.weak_bg_fill = motion::lerp_color(a.weak_bg_fill, b.weak_bg_fill, k);
    now.bg_stroke = mix(a.bg_stroke, b.bg_stroke);
    now.fg_stroke = mix(a.fg_stroke, b.fg_stroke);
    ui.visuals_mut().widgets.inactive = now;
    ui.visuals_mut().widgets.hovered = now;
    let resp = add(ui);
    ui.visuals_mut().widgets = before;
    let hovered = resp.hovered();
    if hovered != over {
        ui.data_mut(|d| d.insert_temp(id, hovered));
        ui.ctx().request_repaint();
    }
    resp
}

/// egui's combo box with a caret instead of the filled triangle. Stands in
/// for `egui::ComboBox::from_id_salt`.
pub fn combo(id: impl std::hash::Hash + std::fmt::Debug) -> Combo {
    let salt = egui::Id::new(id);
    let inner = egui::ComboBox::from_id_salt(salt)
        .height(320.0)
        .icon(|ui, rect, wv, open| {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                if open {
                    crate::icons::ph::CARET_UP
                } else {
                    crate::icons::ph::CARET_DOWN
                },
                theme::regular(12.0),
                wv.fg_stroke.color,
            );
        });
    Combo { inner, salt }
}

/// See [`combo`].
pub struct Combo {
    inner: egui::ComboBox,
    salt: egui::Id,
}

impl Combo {
    pub fn width(self, width: f32) -> Combo {
        Combo {
            inner: self.inner.width(width),
            ..self
        }
    }

    pub fn height(self, height: f32) -> Combo {
        Combo {
            inner: self.inner.height(height),
            ..self
        }
    }

    pub fn truncate(self) -> Combo {
        Combo {
            inner: self.inner.truncate(),
            ..self
        }
    }

    /// Stays open while clicking inside (a search field in the list);
    /// pick rows close it with `ui.close()`.
    pub fn close_on_click_outside(self) -> Combo {
        Combo {
            inner: self.inner.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
            ..self
        }
    }

    pub fn selected_text(self, text: impl Into<egui::WidgetText>) -> Combo {
        Combo {
            inner: self.inner.selected_text(text),
            ..self
        }
    }

    pub fn show_ui<R>(self, ui: &mut Ui, menu: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
        let id = ui.make_persistent_id(self.salt);
        let mut inner = None;
        let response = easing(ui, id, |ui| {
            let r = self.inner.show_ui(ui, menu);
            inner = r.inner;
            r.response
        });
        egui::InnerResponse { inner, response }
    }
}

/// Space kept clear on the right of menu rows for the floating scrollbar.
const MENU_GUTTER: f32 = 6.0;

/// A row in a dropdown or menu: soft hover, and for the current choice a
/// faint accent wash with a check mark. Drop-in for `Ui::selectable_label`.
pub fn option(ui: &mut Ui, selected: bool, text: impl Into<egui::WidgetText>) -> Response {
    let v = ui.visuals().clone();
    let a = accent(&v);
    let pad = 10.0;
    // Room for the check on every row, so a menu is as wide as its longest
    // choice (a narrow button no longer cuts "Dashed" to "Das…").
    let check_w = 22.0;
    let text = text.into();
    let natural = text
        .clone()
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
        .size()
        .x;
    let width = (ui.available_width() - MENU_GUTTER)
        .max(natural + pad * 2.0 + check_w)
        .max(60.0);
    let galley = text.into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        width - pad * 2.0 - check_w,
        egui::TextStyle::Body,
    );
    let height = (galley.size().y + 12.0).max(30.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let hover = motion::toggle(ui.ctx(), resp.id.with("hover"), resp.hovered(), motion::MICRO);
        let p = ui.painter();
        let radius = CornerRadius::same(7);
        if selected {
            // The rich selected fill (`Theme::accent_soft`), from the
            // visuals: the accent steeped into the dark (or the white).
            let base = if v.dark_mode {
                v.extreme_bg_color.lerp_to_gamma(Color32::BLACK, 0.3)
            } else {
                Color32::WHITE
            };
            let fill = base.lerp_to_gamma(a, if v.dark_mode { 0.19 } else { 0.13 } + 0.04 * hover);
            p.rect_filled(rect, radius, fill);
            p.text(
                egui::pos2(rect.right() - pad, rect.center().y),
                Align2::RIGHT_CENTER,
                crate::icons::ph::CHECK,
                theme::semibold(13.0),
                a,
            );
        } else if hover > 0.0 {
            let wash = if v.dark_mode { 0.075 } else { 0.06 };
            p.rect_filled(rect, radius, motion::with_alpha(v.text_color(), wash * hover));
        }
        let pos = egui::pos2(rect.left() + pad, rect.center().y - galley.size().y / 2.0);
        p.galley(pos, galley, v.text_color());
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Drop-in for `Ui::selectable_value`, drawn with [`option`].
pub fn option_value<V: PartialEq>(
    ui: &mut Ui,
    current: &mut V,
    value: V,
    text: impl Into<egui::WidgetText>,
) -> Response {
    let mut resp = option(ui, *current == value, text);
    if resp.clicked() && *current != value {
        *current = value;
        resp.mark_changed();
    }
    resp
}

/// Our own flag (a notched banner, as on watchlist rows), for an icon slot
/// that takes a glyph: `paint_icon` draws it.
pub const FLAG_ICON: &str = "\u{E000}flag";

/// An icon glyph in its outline weight, `size` like the font size;
/// `FLAG_ICON` is drawn as our flag's outline.
pub fn paint_icon(p: &egui::Painter, at: egui::Pos2, icon: &str, size: f32, color: Color32) {
    if icon == FLAG_ICON {
        crate::watchlists::paint_flag_outline(p, at, size * 0.85, color);
    } else if icon == ph::PLAY {
        p.add(play_shape(at, size, color));
    } else {
        p.text(at, Align2::CENTER_CENTER, icon, theme::regular(size), color);
    }
}

/// Run and Play: a triangle with soft, rounded corners, where the font's
/// (`ph::PLAY`) has sharp ones. The widgets here draw it for that glyph.
pub fn play_shape(at: Pos2, size: f32, color: Color32) -> egui::Shape {
    let k = size / 15.7;
    let c = at + vec2(0.8, 0.0) * k;
    let corners = [vec2(-4.2, -5.6), vec2(5.0, 0.0), vec2(-4.2, 5.6)].map(|v| c + v * k);
    let mut line = Vec::with_capacity(15);
    for i in 0..3 {
        let (a, p, b) = (corners[(i + 2) % 3], corners[i], corners[(i + 1) % 3]);
        let cut = |q: Pos2| p + (q - p).normalized() * 1.8 * k;
        let (from, to) = (cut(a).to_vec2(), cut(b).to_vec2());
        // A curve with the corner as its control point.
        line.extend((0..=4).map(|n| {
            let s = n as f32 / 4.0;
            (from * (1.0 - s) * (1.0 - s) + p.to_vec2() * 2.0 * s * (1.0 - s) + to * s * s).to_pos2()
        }));
    }
    egui::Shape::closed_line(line, Stroke::new(1.5 * k, color))
}

/// A menu row: icon, label, and an optional muted hint on the right (a
/// shortcut, a count). `selected` shows it in the accent colour.
pub fn menu_item(ui: &mut Ui, t: &Theme, icon: Option<&str>, label: &str, hint: &str, selected: bool) -> Response {
    menu_row(ui, t, icon, label, hint, selected, true)
}

pub fn menu_row(
    ui: &mut Ui,
    t: &Theme,
    icon: Option<&str>,
    label: &str,
    hint: &str,
    selected: bool,
    enabled: bool,
) -> Response {
    menu_row_tinted(ui, t, icon, label, hint, selected, enabled, None, 0.0)
}

/// A menu row whose icon is drawn by `paint` (rect, colour), leaving
/// `trail` points free at its right end for the caller's own button (a
/// star), as `menu_item_trailing`.
pub fn menu_item_painted_trailing(
    ui: &mut Ui,
    t: &Theme,
    paint: impl FnOnce(&egui::Painter, Rect, Color32),
    label: &str,
    selected: bool,
    trail: f32,
) -> Response {
    let resp = menu_row_tinted(ui, t, Some(" "), label, "", selected, true, None, trail);
    if ui.is_rect_visible(resp.rect) {
        let c = if selected { t.accent } else { t.text2 };
        let icon = Rect::from_center_size(
            egui::pos2(resp.rect.left() + 18.0, resp.rect.center().y),
            vec2(18.0, 18.0),
        );
        paint(ui.painter(), icon, c);
    }
    resp
}

/// A menu row that leaves `trail` points free at its right end for the
/// caller's own button (a star), with the hint before it.
pub fn menu_item_trailing(
    ui: &mut Ui,
    t: &Theme,
    icon: Option<&str>,
    label: &str,
    hint: &str,
    selected: bool,
    trail: f32,
) -> Response {
    menu_row_tinted(ui, t, icon, label, hint, selected, true, None, trail)
}

/// How wide a menu needs to be for this row to show whole.
pub fn menu_row_width(ui: &Ui, icon: bool, label: &str, hint: &str, trail: f32) -> f32 {
    let w = |s: &str, f| ui.painter().layout_no_wrap(s.to_string(), f, Color32::WHITE).size().x;
    let hint_w = if hint.is_empty() {
        0.0
    } else {
        HINT_GAP + w(hint, theme::regular(12.0))
    };
    10.0 + if icon { 26.0 } else { 0.0 } + w(label, theme::regular(13.5)) + hint_w + 10.0 + trail
}

/// The least room between a menu row's label and its hint.
const HINT_GAP: f32 = 16.0;

/// A menu row that opens a nested menu beside it: lined up with the other
/// rows, a caret at its end, and the nested menu `width` wide (left to
/// itself, egui's stretches across the screen). The row stays washed while
/// its menu is open.
pub fn submenu<R>(
    ui: &mut Ui,
    t: &Theme,
    icon: Option<&str>,
    label: &str,
    width: f32,
    content: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let wash = ui.painter().add(egui::Shape::Noop);
    let resp = menu_row_tinted(ui, t, icon, label, "", false, true, None, 14.0);
    if ui.is_rect_visible(resp.rect) {
        ui.painter().text(
            egui::pos2(resp.rect.right() - 16.0, resp.rect.center().y),
            Align2::CENTER_CENTER,
            ph::CARET_RIGHT,
            theme::regular(12.0),
            t.text3,
        );
    }
    let open = egui::containers::menu::SubMenu::new().show(ui, &resp, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 1.0;
        content(ui)
    });
    if open.is_some() {
        ui.painter().set(
            wash,
            egui::Shape::rect_filled(resp.rect, CornerRadius::same(8), t.hover_wash()),
        );
    }
    open.map(|r| r.inner)
}

/// A menu row in red, for removing or deleting.
pub fn menu_danger(ui: &mut Ui, t: &Theme, icon: Option<&str>, label: &str) -> Response {
    menu_row_tinted(ui, t, icon, label, "", false, true, Some(t.neg), 0.0)
}

/// [`menu_danger`] with its shortcut.
pub fn menu_danger_key(ui: &mut Ui, t: &Theme, icon: Option<&str>, label: &str, hint: &str) -> Response {
    menu_row_tinted(ui, t, icon, label, hint, false, true, Some(t.neg), 0.0)
}

#[allow(clippy::too_many_arguments)]
fn menu_row_tinted(
    ui: &mut Ui,
    t: &Theme,
    icon: Option<&str>,
    label: &str,
    hint: &str,
    selected: bool,
    enabled: bool,
    tint: Option<Color32>,
    trail: f32,
) -> Response {
    let width = ui.available_width().max(120.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width, 32.0), sense);
    // ↑ ↓ and Enter in menus (`listnav::menu_row`).
    let lit = crate::listnav::menu_row(ui, &mut resp, enabled);
    if ui.is_rect_visible(rect) {
        let hover = motion::toggle(ui.ctx(), resp.id.with("hover"), lit, motion::MICRO);
        let p = ui.painter();
        if selected {
            p.rect_filled(rect, CornerRadius::same(8), t.accent_soft());
        }
        p.rect_filled(rect, CornerRadius::same(8), motion::with_alpha(t.hover_wash(), hover));
        let base = if !enabled {
            t.text3
        } else if let Some(c) = tint {
            c
        } else if selected {
            t.accent
        } else {
            t.text
        };
        let mut x = rect.left() + 10.0;
        if let Some(i) = icon {
            paint_icon(
                p,
                egui::pos2(x + 8.0, rect.center().y),
                i,
                16.0,
                if selected || !enabled || tint.is_some() {
                    base
                } else {
                    t.text2
                },
            );
            x += 26.0;
        }
        // The hint first: the label gets what's left, and is shortened
        // with "…" rather than run under it (a long name, a long language).
        let mut end = rect.right() - 10.0 - trail;
        if !hint.is_empty() {
            let r = p.text(
                egui::pos2(end, rect.center().y),
                Align2::RIGHT_CENTER,
                hint,
                theme::regular(12.0),
                t.text3,
            );
            end = r.left() - HINT_GAP;
        }
        let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), theme::regular(13.5), base);
        job.wrap = egui::text::TextWrapping {
            max_width: (end - x).max(0.0),
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        let g = ui.painter().layout_job(job);
        p.galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, base);
    }
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// A small heading inside a menu.
pub fn menu_heading(ui: &mut Ui, t: &Theme, text: &str) {
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(egui::RichText::new(text).font(theme::semibold(11.0)).color(t.text3));
    });
}

/// A hairline between groups in a menu.
pub fn menu_rule(ui: &mut Ui, t: &Theme) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
    ui.painter()
        .hline(r.x_range().shrink(4.0), r.center().y, Stroke::new(1.0, t.border));
}

/// A calm "nothing here yet" block: a large faint icon, a title and a line
/// of help.
pub fn empty_state(ui: &mut Ui, t: &Theme, glyph: &str, title: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(18.0);
        ui.label(egui::RichText::new(glyph).font(theme::regular(34.0)).color(t.text3));
        ui.add_space(4.0);
        ui.label(egui::RichText::new(title).font(theme::semibold(14.0)).color(t.text));
        ui.add_space(12.0);
    });
}

/// A rounded progress bar whose fill eases towards `frac` (from Magpie's
/// `widgets::paint_progress`).
pub fn progress(ui: &mut Ui, t: &Theme, id: egui::Id, size: egui::Vec2, frac: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let f = motion::tween_from(ui.ctx(), id, 0.0, frac.clamp(0.0, 1.0), motion::CHART);
    let p = ui.painter();
    let r = CornerRadius::same((rect.height() / 2.0) as u8);
    p.rect_filled(rect, r, t.hover_wash());
    if f > 0.001 {
        let w = (rect.width() * f).max(rect.height());
        p.rect_filled(Rect::from_min_size(rect.min, vec2(w, rect.height())), r, t.accent);
    }
    resp
}

/// A solid star: the outline star's filled twin from the icon font, so it
/// is smooth at any size and lines up with `ph::STAR`. `r` is about the
/// outer radius (6.5 matches a 14-point outline star).
pub fn filled_star(p: &egui::Painter, c: egui::Pos2, r: f32, color: Color32) {
    p.text(
        c,
        Align2::CENTER_CENTER,
        crate::icons::ph::STAR,
        theme::filled(r * 2.2),
        color,
    );
}

/// Something is on its way: an arc that turns, `size` across. egui's own
/// looks the same but redraws the whole app at full speed.
pub fn spinner(ui: &mut Ui, size: f32, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::new(egui::WidgetType::ProgressIndicator));
    paint_spinner(ui, rect, color);
    resp
}

/// A [`spinner`] in a place already made for it.
pub fn paint_spinner(ui: &Ui, rect: Rect, color: Color32) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    motion::while_working(ui.ctx());
    let radius = rect.width().min(rect.height()) / 2.0 - 2.0;
    let time = ui.input(|i| i.time);
    // Turns once a second while its length swings.
    let start = time * std::f64::consts::TAU;
    let sweep = 240f64.to_radians() * time.sin();
    let n = (radius.round() as u32).clamp(8, 128);
    let points = (0..n)
        .map(|k| {
            let (sin, cos) = (start + sweep * k as f64 / n as f64).sin_cos();
            rect.center() + radius * vec2(cos as f32, sin as f32)
        })
        .collect();
    ui.painter().add(egui::Shape::line(points, Stroke::new(3.0, color)));
}

/// An icon button like `tool_button` whose icon turns while
/// `spinning`.
pub fn spin_button(ui: &mut Ui, t: &Theme, glyph: &str, tip: &str, spinning: bool) -> egui::Response {
    let size = 28.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let hover = motion::toggle(ui.ctx(), resp.id, resp.hovered() && !spinning, motion::MICRO);
    let p = ui.painter();
    p.rect_filled(rect, 7, motion::with_alpha(t.hover_wash(), hover));
    let color = if spinning {
        t.accent
    } else {
        motion::lerp_color(t.text2, t.text, hover)
    };
    let galley = p.layout_no_wrap(glyph.to_string(), theme::regular(size * 0.56), color);
    let angle = if spinning {
        motion::while_working(ui.ctx());
        (ui.input(|i| i.time) * 5.0) as f32
    } else {
        0.0
    };
    // Turn about the glyph's centre.
    let half = galley.size() / 2.0;
    let pos = rect.center() - egui::emath::Rot2::from_angle(angle) * half;
    p.add(egui::epaint::TextShape::new(pos, galley, color).with_angle(angle));
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.tip(tip)
}

/// A tick `size` wide, drawn up to `t` (0..1) along its stroke.
pub fn tick(p: &egui::Painter, c: egui::Pos2, size: f32, t: f32, color: Color32) {
    if t <= 0.0 {
        return;
    }
    let a = c + vec2(-0.46, 0.02) * size;
    let b = c + vec2(-0.14, 0.34) * size;
    let e = c + vec2(0.46, -0.32) * size;
    let (first, second) = ((b - a).length(), (e - b).length());
    let reach = (first + second) * t;
    let mut points = vec![a];
    if reach <= first {
        points.push(a + (b - a) * (reach / first));
    } else {
        points.push(b);
        points.push(b + (e - b) * ((reach - first) / second));
    }
    p.add(egui::Shape::line(points, Stroke::new(size * 0.135, color)));
}

/// How long a copy button stays a check.
const COPIED_FOR: f64 = 1.6;

/// A copy button in `rect`: when pressed, the two squares fade as a check
/// draws itself in, then it turns back. `id` holds when it was pressed.
pub fn copy_button(ui: &mut Ui, t: &Theme, text: &str, rect: Rect, id: egui::Id, icon: f32) {
    copy_button_tip(ui, t, text, rect, id, icon, None);
}

/// A copy button (`copy_button`) with a tooltip, if `tip` is given.
pub fn copy_button_tip(ui: &mut Ui, t: &Theme, text: &str, rect: Rect, id: egui::Id, icon: f32, tip: Option<&str>) {
    let mut resp = ui
        .interact(rect, id.with("copy"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if let Some(tip) = tip {
        resp = resp.tip(tip);
    }
    let now = ui.input(|i| i.time);
    if resp.clicked() {
        ui.ctx().copy_text(text.to_string());
        ui.ctx().data_mut(|d| d.insert_temp(id, now));
    }
    let at = ui.ctx().data(|d| d.get_temp::<f64>(id));
    let copied = at.is_some_and(|a| now - a < COPIED_FOR);
    if let Some(a) = at.filter(|_| copied) {
        let left = (COPIED_FOR - (now - a)).clamp(0.0, COPIED_FOR);
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    let k = motion::toggle(ui.ctx(), resp.id.with("copied"), copied, motion::STANDARD);
    let hover = motion::toggle(ui.ctx(), resp.id.with("h"), resp.hovered(), motion::MICRO);

    let p = ui.painter();
    p.rect_filled(
        resp.rect,
        CornerRadius::same(7),
        motion::with_alpha(t.hover_wash(), hover * (1.0 - k)),
    );
    if k < 0.99 {
        let c = motion::lerp_color(t.text2, t.text, hover);
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            ph::COPY,
            theme::regular(icon),
            motion::with_alpha(c, 1.0 - k),
        );
    }
    tick(p, rect.center(), icon * 0.9, k, t.accent);
}

/// A calendar button that opens a month to pick a day from: the month and
/// year with arrows, the weekdays, then the days (Monday first). The day
/// shown as picked is `value`, and today is `tz`'s; returns the day clicked.
pub fn date_picker(
    ui: &mut Ui,
    t: &Theme,
    id: egui::Id,
    value: Option<jiff::civil::Date>,
    tz: &jiff::tz::TimeZone,
) -> Option<jiff::civil::Date> {
    use jiff::civil::Date;
    let today = jiff::Zoned::now().with_time_zone(tz.clone()).date();
    let r = tool_button(ui, t, ph::CALENDAR_BLANK, crate::i18n::tr("Pick a date"), false, 32.0);
    let month_key = id.with("month");
    if r.clicked() {
        let first = value.unwrap_or(today).first_of_month();
        ui.data_mut(|d| d.insert_temp(month_key, first));
    }
    // For screenshots: `OPENTERN_STILL=…,calendar` opens the first one once.
    let shown = egui::Id::new("still-calendar-shown");
    if std::env::var("OPENTERN_STILL").is_ok_and(|s| s.split(',').any(|p| p == "calendar"))
        && !ui.data(|d| d.get_temp::<bool>(shown).unwrap_or(false))
    {
        ui.data_mut(|d| d.insert_temp(shown, true));
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&r));
    }
    let mut picked = None;
    egui::Popup::menu(&r)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let mut month: Date = ui
                .data(|d| d.get_temp(month_key))
                .unwrap_or_else(|| value.unwrap_or(today).first_of_month());
            if let Some(day) = month_grid(ui, t, &mut month, (value, None), today, true) {
                picked = Some(day);
                ui.close();
            }
            ui.data_mut(|d| d.insert_temp(month_key, month));
        });
    picked
}

/// A month to pick a day from: arrows for the month and the year, the
/// weekdays, then six weeks (Monday first). `picked` is the day chosen, or
/// a range's two ends; days after `today` can't be unless `later`. (Which
/// day it is depends on the zone the dates are in, so the caller says.) The
/// day clicked.
pub fn month_grid(
    ui: &mut Ui,
    t: &Theme,
    shown: &mut jiff::civil::Date,
    picked: (Option<jiff::civil::Date>, Option<jiff::civil::Date>),
    today: jiff::civil::Date,
    later: bool,
) -> Option<jiff::civil::Date> {
    use jiff::ToSpan;
    let (mut clicked, mut month) = (None, *shown);
    const CELL: egui::Vec2 = vec2(34.0, 30.0);
    ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
    // ‹ November 2026 ›
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let mut step = |ui: &mut Ui, glyph: &str, by: jiff::Span| {
            if tool_button(ui, t, glyph, "", false, 26.0).clicked() {
                month = month.checked_add(by).unwrap_or(month);
            }
        };
        step(ui, ph::CARET_DOUBLE_LEFT, -(1.year()));
        step(ui, ph::CARET_LEFT, -(1.month()));
        let (title, _) = ui.allocate_exact_size(vec2(CELL.x * 7.0 - 104.0, 30.0), Sense::hover());
        let z = shown.to_zoned(jiff::tz::TimeZone::UTC).ok();
        let text = z.map(|z| crate::i18n::date(&z, "%B %Y")).unwrap_or_default();
        ui.painter()
            .text(title.center(), Align2::CENTER_CENTER, text, theme::medium(13.0), t.text);
        step(ui, ph::CARET_RIGHT, 1.month());
        step(ui, ph::CARET_DOUBLE_RIGHT, 1.year());
    });
    // Mon … Sun, then six weeks of days.
    let start = month
        .checked_sub((month.weekday().to_monday_zero_offset() as i64).days())
        .unwrap_or(month);
    ui.horizontal(|ui| {
        for k in 0..7 {
            let (cell, _) = ui.allocate_exact_size(CELL, Sense::hover());
            let z = start
                .checked_add((k as i64).days())
                .ok()
                .and_then(|d| d.to_zoned(jiff::tz::TimeZone::UTC).ok());
            let name = z.map(|z| crate::i18n::date(&z, "%a")).unwrap_or_default();
            ui.painter().text(
                cell.center(),
                Align2::CENTER_CENTER,
                name,
                theme::regular(11.5),
                t.text3,
            );
        }
    });
    for week in 0..6 {
        ui.horizontal(|ui| {
            for k in 0..7 {
                let Ok(day) = start.checked_add(((week * 7 + k) as i64).days()) else {
                    continue;
                };
                let (cell, resp) = ui.allocate_exact_size(CELL, Sense::click());
                let hover = motion::toggle(ui.ctx(), resp.id, resp.hovered(), motion::MICRO);
                let p = ui.painter();
                let inner = cell.shrink2(vec2(2.0, 1.0));
                let radius = CornerRadius::same(7);
                let chosen = picked.0 == Some(day) || picked.1 == Some(day);
                let between = picked.0.is_some_and(|a| day > a) && picked.1.is_some_and(|b| day < b);
                let off = !later && day > today;
                if between {
                    p.rect_filled(
                        cell.shrink2(vec2(0.0, 1.0)),
                        0,
                        motion::with_alpha(t.accent_soft(), 0.5),
                    );
                } else if chosen {
                    p.rect_filled(inner, radius, t.accent_soft());
                } else if !off {
                    p.rect_filled(inner, radius, motion::with_alpha(t.hover_wash(), hover));
                }
                let color = if off {
                    motion::with_alpha(t.text3, 0.45)
                } else if chosen {
                    t.accent_ink()
                } else if day == today {
                    t.accent
                } else if day.month() != month.month() {
                    t.text3
                } else {
                    t.text
                };
                let font = if chosen || day == today {
                    theme::semibold(12.5)
                } else {
                    theme::regular(12.5)
                };
                p.text(
                    inner.center(),
                    Align2::CENTER_CENTER,
                    day.day().to_string(),
                    font,
                    color,
                );
                if !off && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    clicked = Some(day);
                }
            }
        });
    }
    *shown = month;
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #169: today in the month is the chart's (or the study's), not
    /// the computer's, and it's the last day that can be picked.
    #[test]
    fn the_month_marks_the_today_its_given() {
        let t = crate::theme::Theme::by_name("Tern Dark");
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, "Inter");
        let today: jiff::civil::Date = "2019-05-15".parse().unwrap();
        let mut colors = std::collections::HashMap::new();
        let mut time = 0.0;
        for later in [false, true] {
            let mut out = Vec::new();
            for _ in 0..3 {
                time += 1.0;
                let raw = egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                };
                let mut month = today.first_of_month();
                let mut o = ctx.run_ui(raw, |ui| {
                    month_grid(ui, &t, &mut month, (None, None), today, later);
                });
                o.textures_delta.clear();
                out = o.shapes;
            }
            for s in out {
                if let egui::Shape::Text(x) = s.shape {
                    let color = x.galley.job.sections[0].format.color;
                    let color = if color == Color32::PLACEHOLDER {
                        x.fallback_color
                    } else {
                        color
                    };
                    colors.insert(
                        (later, x.galley.text().to_string()),
                        x.override_text_color.unwrap_or(color),
                    );
                }
            }
        }
        let of = |later: bool, day: &str| colors[&(later, day.to_string())];
        assert_eq!((of(false, "15"), of(true, "15")), (t.accent, t.accent));
        assert_eq!((of(false, "14"), of(true, "16")), (t.text, t.text));
        assert_ne!(of(false, "16"), t.text, "tomorrow is off");
    }
    use crate::theme::THEMES;

    fn shapes(mut f: impl FnMut(&mut Ui), events: Vec<egui::Event>, ctx: &egui::Context) -> Vec<egui::Shape> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 200.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| f(ui));
        out.textures_delta.clear();
        out.shapes.into_iter().map(|s| s.shape).collect()
    }

    /// It looks as egui's own did, at any moment.
    #[test]
    fn the_spinner_looks_like_eguis() {
        let ctx = egui::Context::default();
        for time in [0.0, 0.4, 1.7, 5.2] {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 200.0))),
                time: Some(time),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                for size in [11.0, 32.0] {
                    let r = Rect::from_min_size(pos2(20.0, 20.0), vec2(size, size));
                    paint_spinner(ui, r, Color32::RED);
                    egui::Spinner::new().color(Color32::RED).paint_at(ui, r);
                }
            });
            out.textures_delta.clear();
            let lines: Vec<_> = out
                .shapes
                .iter()
                .filter(|s| matches!(s.shape, egui::Shape::Path(_)))
                .map(|s| format!("{:.2?}", s.shape))
                .collect();
            assert_eq!(lines.len(), 4);
            assert_eq!((&lines[0], &lines[2]), (&lines[1], &lines[3]), "at {time} s");
        }
    }

    /// At either end, and between, the handle covers the end of the green.
    #[test]
    fn the_slider_handle_covers_the_end_of_its_rail() {
        let ctx = egui::Context::default();
        theme::install_fonts(&ctx, "Inter");
        for v in [0, 1, 60, 99, 100] {
            let mut value = v;
            let all = shapes(
                |ui| {
                    slider(ui, &THEMES[0], &mut value, 0..=100, "%");
                },
                vec![],
                &ctx,
            );
            let (mut handle, mut green, mut widest) = (None, None, f32::MIN);
            for s in &all {
                match s {
                    egui::Shape::Circle(c) if c.fill == Color32::WHITE => handle = Some((c.center.x, c.radius)),
                    egui::Shape::Rect(r) if r.fill != Color32::TRANSPARENT && r.rect.height() < 6.0 => {
                        widest = widest.max(r.rect.right());
                        if r.fill == THEMES[0].accent {
                            green = Some(r.rect.right());
                        }
                    }
                    _ => {}
                }
            }
            let (x, r) = handle.expect("a handle");
            if v > 0 {
                assert!(green.is_some_and(|g| (g - x).abs() <= r), "{v}: {green:?} past {x}±{r}");
            }
            if v == 100 {
                assert!(widest <= x + r, "{widest} past {}", x + r);
            }
        }
    }

    /// Plain underlined text, green while the pointer is on it.
    #[test]
    fn a_text_link_lights_up() {
        let ctx = egui::Context::default();
        theme::install_fonts(&ctx, "Inter");
        let t = THEMES[0];
        let mut rect = Rect::NOTHING;
        let mut line = |events| {
            let mut col = Color32::TRANSPARENT;
            for _ in 0..40 {
                let all = shapes(|ui| rect = text_link(ui, &t, "Theme").rect, Vec::clone(&events), &ctx);
                for s in all {
                    if let egui::Shape::LineSegment { stroke, .. } = s {
                        col = stroke.color;
                    }
                }
            }
            (col, rect.center())
        };
        let (col, center) = line(vec![]);
        assert_eq!(col, t.text2);
        assert_eq!(line(vec![egui::Event::PointerMoved(center)]).0, t.accent);
    }

    /// A click puts the cursor in without selecting the number; ↑/↓ step
    /// it by the script's step, within its limits; typing sets it.
    #[test]
    fn number_box_steps_with_arrows_and_selects_nothing_on_click() {
        let ctx = egui::Context::default();
        theme::install_fonts(&ctx, "Inter");
        let id = egui::Id::new("n");
        let mut v = 2.5;
        let mut rect = Rect::NOTHING;
        let frame = |events: Vec<egui::Event>, v: &mut f64, rect: &mut Rect| {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 200.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                number(ui, id, v, 0.1, 0.0, 2.7, 1);
                *rect = ui.min_rect();
            });
            // No renderer here: drop the font atlas's upload.
            out.textures_delta.clear();
        };
        frame(vec![], &mut v, &mut rect);
        let at = rect.left_center() + vec2(14.0, 0.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(at)], &mut v, &mut rect);
        frame(vec![button(true)], &mut v, &mut rect);
        frame(vec![button(false)], &mut v, &mut rect);
        frame(vec![], &mut v, &mut rect);
        assert!(ctx.memory(|m| m.has_focus(id)), "the click focused it");
        let state = egui::TextEdit::load_state(&ctx, id).unwrap();
        let range = state.cursor.char_range().unwrap();
        assert_eq!(range.primary, range.secondary, "nothing selected");
        let key = |k| egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![key(egui::Key::ArrowUp)], &mut v, &mut rect);
        assert!((v - 2.6).abs() < 1e-12, "{v}");
        frame(vec![key(egui::Key::ArrowUp)], &mut v, &mut rect);
        frame(vec![key(egui::Key::ArrowUp)], &mut v, &mut rect);
        assert_eq!(v, 2.7, "kept within the maximum");
        frame(vec![key(egui::Key::ArrowDown)], &mut v, &mut rect);
        assert!((v - 2.6).abs() < 1e-12, "{v}");
        assert_eq!(decimals_of(0.25), 2);
        assert_eq!(decimals_of(3.0), 0);
    }

    /// A section's rows slide out and back: what's under them moves all the
    /// way without a jump, and no row shows over the section's head.
    #[test]
    fn a_drawers_rows_slide() {
        let ctx = egui::Context::default();
        let mut time = 0.0;
        // Where the row under the section is, and the highest shown ink.
        let mut frame = |open: bool, sliding: bool| {
            time += 1.0 / 60.0;
            let raw = egui::RawInput {
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(200.0, 400.0))),
                ..Default::default()
            };
            let (mut under, mut head, mut shown) = (0.0, 0.0, f32::INFINITY);
            let mut out = ctx.run_ui(raw, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                head = ui.allocate_exact_size(vec2(100.0, 20.0), Sense::hover()).0.bottom();
                let id = egui::Id::new("section");
                if sliding {
                    if let Some(d) = drawer(ui, id, open) {
                        for _ in 0..5 {
                            let (r, _) = ui.allocate_exact_size(vec2(100.0, 20.0), Sense::hover());
                            let seen = r.intersect(ui.clip_rect());
                            if seen.is_positive() {
                                shown = shown.min(seen.top());
                            }
                        }
                        d.end(ui);
                    }
                } else {
                    unfold(ui, id, open, |ui| {
                        ui.allocate_exact_size(vec2(100.0, 116.0), Sense::hover());
                    });
                }
                under = ui.allocate_exact_size(vec2(100.0, 20.0), Sense::hover()).0.top();
            });
            out.textures_delta.clear();
            assert!(shown >= head, "{shown} over the head at {head}");
            under
        };
        for sliding in [true, false] {
            let shut = frame(false, sliding);
            let mut ys = vec![shut];
            ys.extend((0..30).map(|_| frame(true, sliding)));
            assert_eq!(ys.last().unwrap() - shut, 120.0, "{ys:?}");
            assert!(ys.windows(2).all(|w| (-0.1..40.0).contains(&(w[1] - w[0]))), "{ys:?}");
            let mut ys = vec![shut + 120.0];
            ys.extend((0..30).map(|_| frame(false, sliding)));
            assert_eq!(*ys.last().unwrap(), shut, "{ys:?}");
            assert!(ys.windows(2).all(|w| (-0.1..40.0).contains(&(w[0] - w[1]))), "{ys:?}");
            // The other way of opening starts from its own state.
            motion::snap(&ctx, egui::Id::new("section"));
        }
    }
}
