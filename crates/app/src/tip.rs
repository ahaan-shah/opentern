//! Tooltips: a small raised card that points at what it's about. Every one
//! goes through here (`.tip(..)`, never egui's `on_hover_text`), so they all
//! look alike. A tip is its text; [`titled`], [`row`] and [`keys`] shape it.

use crate::theme::{self, Theme};
use egui::text::{LayoutJob, TextFormat};
use egui::{
    Color32, Context, CornerRadius, Frame, Galley, Id, LayerId, Margin, Pos2, Rect, RectAlign, Response, Sense, Shadow,
    Shape, Stroke, Tooltip, Ui, Vec2, pos2, vec2,
};
use std::sync::Arc;

/// The widest a tip's text gets.
const MOST: f32 = 280.0;
const LINE: f32 = 17.0;
/// How far the pointer sticks out, and the room between it and what it's
/// about.
const CARET: f32 = 5.5;
const GAP: f32 = CARET + 2.0;
/// Something wider is pointed at where the pointer came in.
const WIDE: f32 = 180.0;
/// Something taller has its tip beside the pointer.
const TALL: f32 = 72.0;

const KEYS: char = '\u{1f}';
const TITLE: char = '\u{1e}';

/// `text` with a shortcut after it, drawn as keys ("Ctrl Z").
pub fn keys(text: &str, shortcut: &str) -> String {
    match shortcut {
        "" => text.to_string(),
        s => format!("{text}{KEYS}{s}"),
    }
}

/// `body` under a heading.
pub fn titled(title: &str, body: &str) -> String {
    format!("{title}{TITLE}{body}")
}

/// A line of its own: what it is on the left, its value on the right.
pub fn row(name: &str, value: &str) -> String {
    format!("{name}\t{value}")
}

/// Someone else's text (a script's, a file's) as it is.
pub fn plain(text: &str) -> String {
    text.replace(['\t', KEYS, TITLE], " ")
}

pub trait Tip {
    /// Shows `text` while the pointer rests on this.
    fn tip(self, text: impl AsRef<str>) -> Response;
    /// The same while it's disabled.
    fn tip_off(self, text: impl AsRef<str>) -> Response;
    /// Beside it, where the next one is right under it (a rail).
    fn tip_beside(self, text: impl AsRef<str>) -> Response;
    /// A tip with its own contents.
    fn tip_ui(self, add: impl FnOnce(&mut Ui)) -> Response;
}

impl Tip for Response {
    fn tip(self, text: impl AsRef<str>) -> Response {
        on(&self, Tooltip::for_enabled(&self), false, |ui| draw(ui, text.as_ref()));
        self
    }

    fn tip_off(self, text: impl AsRef<str>) -> Response {
        on(&self, Tooltip::for_disabled(&self), false, |ui| draw(ui, text.as_ref()));
        self
    }

    fn tip_beside(self, text: impl AsRef<str>) -> Response {
        on(&self, Tooltip::for_enabled(&self), true, |ui| draw(ui, text.as_ref()));
        self
    }

    fn tip_ui(self, add: impl FnOnce(&mut Ui)) -> Response {
        on(&self, Tooltip::for_enabled(&self), false, add);
        self
    }
}

/// A tip for something painted by hand: at `rect`, or by the pointer.
pub fn at(ctx: &Context, layer: LayerId, id: Id, rect: Option<Rect>, text: &str) {
    let Some(rect) = rect.or_else(|| by_pointer(ctx)) else {
        return;
    };
    let tip = Tooltip::always_open(ctx.clone(), layer, id, rect);
    show(ctx, tip, rect, false, true, |ui| draw(ui, text));
}

fn by_pointer(ctx: &Context) -> Option<Rect> {
    let p = ctx.pointer_hover_pos()?;
    Some(Rect::from_center_size(p, vec2(12.0, 22.0)))
}

fn on(resp: &Response, tip: Tooltip<'_>, beside: bool, add: impl FnOnce(&mut Ui)) {
    if !tip.popup.is_open() {
        return;
    }
    let ctx = &resp.ctx;
    let mut rect = resp.rect;
    let tall = rect.height() > TALL;
    if tall {
        rect = by_pointer(ctx).unwrap_or(rect);
    } else if rect.width() > WIDE
        && let Some(p) = ctx.pointer_hover_pos()
    {
        let key = resp.id.with("tip-x");
        let kept = ctx.data(|d| d.get_temp::<f32>(key));
        let x = match kept.filter(|_| resp.is_tooltip_open()) {
            Some(x) => x,
            None => p.x,
        };
        ctx.data_mut(|d| d.insert_temp(key, x));
        let x = x.clamp(rect.left() + 8.0, rect.right() - 8.0);
        rect = Rect::from_x_y_ranges(x - 8.0..=x + 8.0, rect.y_range());
    }
    show(ctx, tip, rect, beside, !tall, add);
}

fn show(ctx: &Context, mut tip: Tooltip<'_>, rect: Rect, beside: bool, caret: bool, add: impl FnOnce(&mut Ui)) {
    use RectAlign as A;
    const UNDER: [A; 8] = [
        A::BOTTOM,
        A::BOTTOM_START,
        A::BOTTOM_END,
        A::TOP,
        A::TOP_START,
        A::TOP_END,
        A::RIGHT,
        A::LEFT,
    ];
    const BESIDE: [A; 6] = [A::RIGHT, A::LEFT, A::BOTTOM, A::TOP, A::RIGHT_START, A::LEFT_START];
    let t = theme::now(ctx);
    let places: &[A] = if beside { &BESIDE } else { &UNDER };
    let fill = fill(&t);
    let edge = t.edge().lerp_to_gamma(t.text, 0.07);
    let frame = Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, edge))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(10, 7))
        .shadow(Shadow {
            offset: [0, 6],
            blur: 20,
            spread: 0,
            color: t.shadow(),
        });
    tip.popup = tip
        .popup
        .anchor(rect)
        .align(places[0])
        .align_alternatives(places)
        .gap(GAP)
        .frame(frame);
    let mut measuring = false;
    let shown = tip.show(|ui| {
        measuring = ui.is_sizing_pass();
        add(ui);
    });
    if let Some(r) = shown.filter(|_| caret && !measuring) {
        point_at(ctx, r.response.layer_id, r.response.rect, rect, fill, edge);
    }
}

/// A step up from the menus and dialogs, so it stands off either.
fn fill(t: &Theme) -> Color32 {
    if t.dark {
        t.card.lerp_to_gamma(t.text, 0.055)
    } else {
        Color32::WHITE
    }
}

/// The little pointer, on whichever side of the card `to` is. A second tip
/// under the first has none.
fn point_at(ctx: &Context, layer: LayerId, card: Rect, to: Rect, fill: Color32, edge: Color32) {
    const HALF: f32 = 6.5;
    let near = |d: f32| (d - GAP).abs() < 1.5;
    // (Where it starts on the card's edge, and which way it points.)
    let (base, out) = if near(card.top() - to.bottom()) {
        (pos2(to.center().x, card.top()), Vec2::UP)
    } else if near(to.top() - card.bottom()) {
        (pos2(to.center().x, card.bottom()), Vec2::DOWN)
    } else if near(card.left() - to.right()) {
        (pos2(card.left(), to.center().y), Vec2::LEFT)
    } else if near(to.left() - card.right()) {
        (pos2(card.right(), to.center().y), Vec2::RIGHT)
    } else {
        return;
    };
    let room = 9.0 + HALF;
    let base = if out.x == 0.0 {
        pos2(base.x.clamp(card.left() + room, card.right() - room), base.y)
    } else if card.height() > 2.0 * room {
        pos2(base.x, base.y.clamp(card.top() + room, card.bottom() - room))
    } else {
        pos2(base.x, card.center().y)
    };
    let side = out.rot90();
    // From the middle of the card's own hairline.
    let at = |along: f32, up: f32| -> Pos2 { base + side * along + out * (up - 0.5) };
    let edges = vec![
        at(-HALF, 0.0),
        at(-1.7, CARET - 1.1),
        at(-0.8, CARET - 0.3),
        at(0.0, CARET),
        at(0.8, CARET - 0.3),
        at(1.7, CARET - 1.1),
        at(HALF, 0.0),
    ];
    let mut inside = edges.clone();
    inside.extend([at(HALF, -1.0), at(-HALF, -1.0)]);
    let p = ctx.layer_painter(layer);
    p.add(Shape::convex_polygon(inside, fill, Stroke::NONE));
    p.add(Shape::line(edges, Stroke::new(1.0, edge)));
}

enum Block {
    Text(Arc<Galley>),
    /// Names and values.
    Rows(Vec<(Arc<Galley>, Arc<Galley>)>),
    /// A line and its keys.
    Keys(Arc<Galley>, Vec<Arc<Galley>>),
}

const CAP_PAD: f32 = 5.0;
const CAP_GAP: f32 = 3.0;
const ROW: f32 = 19.0;
/// The least between a name and its value, or a line and its keys.
const APART: f32 = 20.0;

impl Block {
    fn size(&self) -> Vec2 {
        match self {
            Block::Text(g) => g.size(),
            Block::Rows(all) => {
                let w = |f: fn(&(Arc<Galley>, Arc<Galley>)) -> f32| all.iter().map(f).fold(0.0, f32::max);
                let w = w(|r| r.0.size().x) + APART + w(|r| r.1.size().x);
                vec2(w, ROW * all.len() as f32)
            }
            Block::Keys(g, caps) => {
                let caps: f32 = caps.iter().map(|c| cap_w(c) + CAP_GAP).sum();
                vec2(g.size().x + 12.0 + caps - CAP_GAP, g.size().y.max(18.0))
            }
        }
    }
}

/// A key is as wide as its name, and never narrower than tall.
fn cap_w(g: &Galley) -> f32 {
    (g.size().x + 2.0 * CAP_PAD).max(18.0)
}

fn cap(p: &egui::Painter, t: &Theme, key: Rect, g: &Arc<Galley>) {
    p.rect(
        key,
        CornerRadius::same(5),
        crate::motion::with_alpha(t.text, 0.07),
        Stroke::new(1.0, crate::motion::with_alpha(t.text, 0.10)),
        egui::StrokeKind::Inside,
    );
    p.galley(key.center() - g.size() / 2.0, g.clone(), t.text2);
}

/// A shortcut drawn as keys outside a tip, a little larger, around `mid`.
pub fn caps(p: &egui::Painter, t: &Theme, mid: Pos2, shortcut: &str) {
    let named = |k: &str| p.layout_no_wrap(k.to_string(), theme::medium(12.5), t.text2);
    let keys: Vec<Arc<Galley>> = shortcut.split(' ').map(named).collect();
    let wide = |g: &Galley| (g.size().x + 14.0).max(24.0);
    let all: f32 = keys.iter().map(|g| wide(g)).sum::<f32>() + 4.0 * (keys.len() as f32 - 1.0);
    let mut x = mid.x - all / 2.0;
    for g in &keys {
        cap(p, t, Rect::from_min_size(pos2(x, mid.y - 12.0), vec2(wide(g), 24.0)), g);
        x += wide(g) + 4.0;
    }
}

/// `text` in lines about as long as each other, not one long one and a word.
fn paragraph(ui: &Ui, text: &str, font: egui::FontId, color: Color32) -> Arc<Galley> {
    let within = |most: f32| {
        let format = TextFormat {
            line_height: Some(LINE),
            ..TextFormat::simple(font.clone(), color)
        };
        let mut job = LayoutJob::single_section(text.to_string(), format);
        job.wrap.max_width = most;
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let g = within(MOST);
    let lines = g.rows.len();
    if lines == text.lines().count().max(1) {
        return g;
    }
    let (mut short, mut long) = (MOST * 0.45, MOST);
    while long - short > 4.0 {
        let mid = (short + long) / 2.0;
        if within(mid).rows.len() > lines {
            short = mid;
        } else {
            long = mid;
        }
    }
    within(long)
}

fn blocks(ui: &Ui, t: &Theme, text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let (title, body) = match text.split_once(TITLE) {
        Some((a, b)) => (Some(a), b),
        None => (None, text),
    };
    if let Some(s) = title.filter(|s| !s.is_empty()) {
        out.push(Block::Text(paragraph(ui, s, theme::semibold(12.5), t.text)));
    }
    let alone = title.is_none() && !body.contains(['\n', '\t']);
    let soft = crate::motion::lerp_color(t.text2, t.text, 0.55);
    if let Some((s, caps)) = body.split_once(KEYS) {
        let cap = |c: &str| ui.painter().layout_no_wrap(c.to_string(), theme::medium(11.0), t.text2);
        let caps = caps.split_whitespace().map(cap).collect();
        out.push(Block::Keys(paragraph(ui, s, theme::regular(12.5), t.text), caps));
        return out;
    }
    let mut lines: Vec<&str> = Vec::new();
    let close = |lines: &mut Vec<&str>, out: &mut Vec<Block>| {
        if !lines.is_empty() {
            let text = std::mem::take(lines).join("\n");
            let g = paragraph(ui, &text, theme::regular(12.5), t.text);
            // One line is a name; more are to be read, a shade softer.
            let g = match alone && g.rows.len() == 1 {
                true => g,
                false => paragraph(ui, &text, theme::regular(12.5), soft),
            };
            out.push(Block::Text(g));
        }
    };
    for l in body.trim_end().split('\n') {
        let Some((name, value)) = l.split_once('\t') else {
            lines.push(l);
            continue;
        };
        close(&mut lines, &mut out);
        let g = |s: &str, f, c| ui.painter().layout_no_wrap(s.to_string(), f, c);
        let r = (
            g(name, theme::regular(12.5), t.text2),
            g(value, theme::medium(12.5), t.text),
        );
        match out.last_mut() {
            Some(Block::Rows(all)) => all.push(r),
            _ => out.push(Block::Rows(vec![r])),
        }
    }
    close(&mut lines, &mut out);
    out
}

fn draw(ui: &mut Ui, text: &str) {
    let t = theme::now(ui.ctx());
    let blocks = blocks(ui, &t, text);
    let gap = |k: usize| match (k, &blocks[k]) {
        (0, _) => 0.0,
        (_, Block::Rows(_)) => 3.0,
        // (Text under a title or rows.)
        (k, _) if matches!(blocks[k - 1], Block::Rows(_)) => 5.0,
        _ => 2.0,
    };
    let mut size = Vec2::ZERO;
    for (k, b) in blocks.iter().enumerate() {
        let s = b.size();
        size = vec2(size.x.max(s.x), size.y + s.y + gap(k));
    }
    let (r, _) = ui.allocate_exact_size(vec2(size.x.ceil(), size.y.ceil()), Sense::hover());
    let p = ui.painter();
    let mut y = r.top();
    for (k, b) in blocks.iter().enumerate() {
        y += gap(k);
        let h = b.size().y;
        match b {
            Block::Text(g) => {
                p.galley(pos2(r.left(), y), g.clone(), t.text);
            }
            Block::Rows(all) => {
                for (k, (name, value)) in all.iter().enumerate() {
                    let c = y + ROW * (k as f32 + 0.5);
                    p.galley(pos2(r.left(), c - name.size().y / 2.0), name.clone(), t.text2);
                    let x = r.right() - value.size().x;
                    p.galley(pos2(x, c - value.size().y / 2.0), value.clone(), t.text);
                }
            }
            Block::Keys(g, caps) => {
                let c = y + h / 2.0;
                p.galley(pos2(r.left(), c - g.size().y / 2.0), g.clone(), t.text);
                let mut x = r.right();
                for g in caps.iter().rev() {
                    let key = Rect::from_min_size(pos2(x - cap_w(g), c - 9.0), vec2(cap_w(g), 18.0));
                    cap(p, &t, key, g);
                    x = key.left() - CAP_GAP;
                }
            }
        }
        y += h;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Driver;

    /// Rests the pointer on `r` until its tip is up.
    fn rest(d: &mut Driver, r: Rect) {
        d.move_to(r.center());
        (0..60).for_each(|_| d.frame(vec![]));
    }

    /// The one card at a tip's surface, and nothing else on screen is.
    fn card(d: &mut Driver) -> Option<Rect> {
        let mut found = None;
        d.ctx.memory(|m| {
            let layers = m.layer_ids().filter(|l| l.order == egui::Order::Tooltip);
            for l in layers.filter(|l| m.areas().is_visible(l)) {
                found = m.area_rect(l.id);
            }
        });
        found
    }

    /// Under its button and centred on it, with the shortcut as keys.
    #[test]
    fn a_tip_points_at_its_button() {
        let mut d = Driver::new("tip-points");
        d.screen = vec2(1300.0, 800.0);
        (0..5).for_each(|_| d.frame(vec![]));
        let add = d.text_rects(crate::icons::ph::PLUS);
        let add = *add.iter().find(|r| r.top() < 40.0).expect("New workspace");
        rest(&mut d, add);
        let text = d.text_rect("New workspace").expect("its name");
        let last = d.app.keys.label(crate::keys::Action::NewWorkspace);
        let last = last.split(' ').next_back().unwrap();
        let cap = d.text_rect(last).expect("its key, on its own");
        assert!(cap.left() > text.right());
        let card = card(&mut d).unwrap();
        assert!((card.center().x - add.center().x).abs() < 2.0, "{card:?} {add:?}");
        assert!(card.top() > add.bottom());
        assert!(card.contains(text.center()) && card.contains(cap.center()));
    }

    /// Lines come out about as long as each other, and never too wide.
    #[test]
    fn long_tips_wrap_evenly() {
        let mut d = Driver::new("tip-wraps");
        d.frame(vec![]);
        let text = "Counts only the shares the public can trade, as NSE does, and leaves out promoters.";
        let ctx = d.ctx.clone();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let g = paragraph(ui, text, theme::regular(12.5), Color32::WHITE);
            assert!(g.rows.len() >= 2 && g.size().x <= MOST);
            let last = g.rows.last().unwrap().rect().width();
            assert!(last > g.size().x * 0.6, "{last} of {}", g.size().x);
            let one = paragraph(ui, "Templates", theme::regular(12.5), Color32::WHITE);
            assert_eq!(one.rows.len(), 1);
            // Names and values, under a title, then a line to read.
            let t = theme::now(ui.ctx());
            let text = titled(
                "NVDA",
                &format!("{}\n{}\nClick to open", row("Change", "+1%"), row("Share", "3%")),
            );
            let all = blocks(ui, &t, &text);
            assert!(matches!(&all[..], [Block::Text(_), Block::Rows(r), Block::Text(_)] if r.len() == 2));
            // Someone else's text stays as it is.
            assert_eq!(blocks(ui, &t, &plain("a\tb\u{1f}c")).len(), 1);
        });
        out.textures_delta.clear();
    }

    /// Every tooltip is one of these.
    #[test]
    fn none_goes_around() {
        fn walk(dir: &std::path::Path, bad: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, bad);
                } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("tip.rs") {
                    let s = std::fs::read_to_string(&p).unwrap();
                    let own = ["hover_text", "on_hover_ui", "Tooltip::"].iter().any(|w| s.contains(w));
                    own.then(|| bad.push(p.display().to_string()));
                }
            }
        }
        let mut bad = Vec::new();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut bad);
        assert!(bad.is_empty(), "use crate::tip::Tip: {bad:?}");
    }
}
