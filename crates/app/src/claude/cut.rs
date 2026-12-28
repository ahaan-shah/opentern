//! A turn the user cut short, in the chat: "Interrupted" (Stop), or
//! "Steered" (Ctrl+Enter, for the message that goes next). Nothing failed,
//! so neither looks like an error. Each lands with a short motion of its own
//! and then keeps still.

use super::{Agent, Item, process};
use crate::app::App;
use crate::i18n::{nt, tr};
use crate::icons::ph;
use crate::motion;
use crate::theme::{self, Theme};
use egui::{Align2, Color32, Pos2, Rect, Sense, Ui, pos2, vec2};
use std::sync::Arc;

const STEERED: &str = nt!("Steered");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cut {
    Steered,
    Interrupted,
}

impl Cut {
    /// What `item` says of its turn, if it was cut short. Chats saved before
    /// 28 Dec 2026 have "Steered." and "Stopped.": the same two things.
    pub fn of(item: &Item) -> Option<Cut> {
        let Item::Note { text, line: false, .. } = item else {
            return None;
        };
        match text.as_str() {
            STEERED | "Steered." => Some(Cut::Steered),
            process::INTERRUPTED | "Stopped." => Some(Cut::Interrupted),
            _ => None,
        }
    }

    pub fn note(self) -> Item {
        let text = match self {
            Cut::Steered => STEERED,
            Cut::Interrupted => process::INTERRUPTED,
        };
        Item::Note {
            text: text.into(),
            error: false,
            line: false,
        }
    }

    /// How long its motion takes, in seconds.
    fn lasts(self) -> f32 {
        match self {
            Cut::Steered => TURN,
            Cut::Interrupted => FLOW,
        }
    }
}

/// The arrow's turn.
const TURN: f32 = 0.45;
/// The glow's way over "Interrupted", how far it reaches from its middle,
/// and the room for it left of the messages.
const FLOW: f32 = 1.1;
const REACH: egui::Vec2 = vec2(28.0, 13.0);
const MARGIN: f32 = 11.0;

/// The latest cut, while it still moves.
pub(super) struct Fresh {
    pub chat: u64,
    pub cut: Cut,
    /// When it was first on screen: the motion waits to be seen.
    from: Option<f64>,
    /// Kept still at this many seconds (pictures).
    held: Option<f32>,
}

impl Fresh {
    pub fn new(chat: u64, cut: Cut) -> Fresh {
        Fresh {
            chat,
            cut,
            from: None,
            held: None,
        }
    }

    /// Seconds into its motion, asking for the frames it needs; none once
    /// it's over.
    pub fn age(&mut self, ctx: &egui::Context) -> Option<f32> {
        if self.held.is_some() {
            return self.held;
        }
        let now = ctx.input(|i| i.time);
        let age = (now - *self.from.get_or_insert(now)) as f32;
        if age >= self.cut.lasts() {
            return None;
        }
        ctx.request_repaint();
        Some(age)
    }
}

/// "Interrupted", under what the agent wrote: a stop icon and the word, in
/// grey. A soft glow flows over both once, from the icon to the last letter.
/// `age` while it's new.
pub(super) fn interrupted(ui: &mut Ui, t: &Theme, age: Option<f32>) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let p = ui.painter();
    let lay = |s: &str, font| p.layout_no_wrap(s.to_string(), font, t.text2);
    let icon = lay(ph::STOP_CIRCLE, theme::regular(16.0));
    let word = lay(tr("Interrupted"), theme::medium(12.5));
    let y = |g: &egui::Galley| row.center().y - g.size().y / 2.0;
    // The icon's circle, not the room around it, is in line with the text.
    let icon_at = pos2(row.left() - icon.mesh_bounds.left(), y(&icon));
    let word_at = pos2(row.left() + icon.mesh_bounds.width() + 7.0, y(&word));
    let r = row.with_max_x(word_at.x + word.size().x);
    let mut parts = [(icon_at, icon), (word_at, word)];
    if let Some(age) = age {
        let way = motion::smooth(age / FLOW);
        let x = motion::lerp(r.left() - REACH.x, r.right() + REACH.x, way);
        // (Text's own colour: near white on dark, near black on light, where
        // a paler glow wouldn't show.)
        halo(ui, r, pos2(x, r.center().y), t.text, if t.dark { 0.25 } else { 0.2 });
        // What's ahead of it is fainter; behind it, its own grey. Coloured
        // corner by corner, so the word stays laid out as one, its letters
        // joined where the language joins them.
        let ink = |at: f32| {
            let d = (at - x) / REACH.x;
            let come = motion::smooth(1.0 - d);
            let lit = motion::lerp_color(t.text2, t.text, bump(d * d));
            motion::with_alpha(lit, motion::lerp(0.4, 1.0, come))
        };
        for (at, galley) in &mut parts {
            for line in &mut Arc::make_mut(galley).rows {
                let left = at.x + line.pos.x;
                let mesh = &mut Arc::make_mut(&mut line.row).visuals.mesh;
                for v in &mut mesh.vertices {
                    v.color = ink(left + v.pos.x);
                }
            }
        }
    }
    for (at, galley) in parts {
        p.galley(at, galley, t.text2);
    }
}

/// One in the middle, none from a distance of one on (`d2`: squared), soft
/// at both.
fn bump(d2: f32) -> f32 {
    (1.0 - d2).max(0.0).powi(2)
}

/// The glow behind `over`, its middle at `c`: soft in every direction. It
/// comes up at one end and goes at the other, and is narrower on its left
/// while the panel's edge is near, which would cut it.
fn halo(ui: &Ui, over: Rect, c: Pos2, ink: Color32, strength: f32) {
    const N: [u32; 2] = [20, 10];
    let left = (c.x - over.left() + MARGIN).min(REACH.x);
    if left <= 0.0 {
        return;
    }
    let come = motion::smooth(left / (1.5 * MARGIN)) * motion::smooth(1.0 - (c.x - over.right()) / MARGIN);
    let mut mesh = egui::Mesh::default();
    for j in 0..=N[1] {
        for i in 0..=N[0] {
            let k = vec2(i as f32 / N[0] as f32, j as f32 / N[1] as f32) * 2.0 - egui::Vec2::splat(1.0);
            let wide = if k.x < 0.0 { left } else { REACH.x };
            let a = strength * come * bump(k.length_sq());
            mesh.colored_vertex(c + k * vec2(wide, REACH.y), motion::with_alpha(ink, a));
            if i < N[0] && j < N[1] {
                let v = j * (N[0] + 1) + i;
                mesh.add_triangle(v, v + 1, v + N[0] + 1);
                mesh.add_triangle(v + 1, v + N[0] + 1, v + N[0] + 2);
            }
        }
    }
    let mut p = ui.painter().clone();
    p.set_clip_rect(ui.clip_rect().expand2(vec2(MARGIN, 0.0)));
    p.add(mesh);
}

/// "Steered", over the message that did it, ending at `right`: its arrow
/// turns onto the new way. (Left, where no message follows.)
pub(super) fn steered(ui: &mut Ui, t: &Theme, right: Option<f32>, age: Option<f32>) {
    let k = age.map_or(1.0, |a| (a / TURN).min(1.0));
    let come = motion::ease_out(k);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::hover());
    let p = ui.painter();
    let ink = motion::with_alpha(motion::lerp_color(t.text, t.text2, come), come);
    let word = p.layout_no_wrap(tr("Steered").to_string(), theme::regular(12.0), ink);
    let wide = 19.0 + word.size().x;
    let left = right.map_or(row.left() + 2.0, |r| (r - 6.0 - wide).max(row.left()));
    // (Low in its row: it belongs to what's under it.)
    let y = row.bottom() - 5.0;
    let tint = motion::with_alpha(motion::lerp_color(t.accent, t.text2, motion::smooth(k)), come);
    let turn = -std::f32::consts::FRAC_PI_2 * (1.0 - motion::ease_out_back(k));
    glyph(p, pos2(left + 7.0, y), ph::ARROW_BEND_UP_RIGHT, 14.0, tint, turn);
    p.galley(pos2(left + 19.0, y - word.size().y / 2.0), word, ink);
}

/// An icon centred on `c`, turned about it.
fn glyph(p: &egui::Painter, c: Pos2, icon: &str, size: f32, ink: Color32, turn: f32) {
    let g = p.layout_no_wrap(icon.to_string(), theme::regular(size), ink);
    let at = Align2::CENTER_CENTER.anchor_size(Pos2::ZERO, g.size()).min;
    let at = at + c.to_vec2();
    p.add(egui::epaint::TextShape::new(at, g, ink).with_angle_and_anchor(turn, Align2::CENTER_CENTER));
}

impl App {
    /// `OPENTERN_STILL=agent-cut:<steered|interrupted|stopping|steering>[:<seconds>]`:
    /// a sample chat cut short, its motion kept at that moment (without one,
    /// at rest; `:play` plays it).
    pub(crate) fn claude_cut_still(&mut self, what: &str) {
        let (what, at) = what.split_once(':').unwrap_or((what, ""));
        self.claude_load();
        self.layout.widget = Some(crate::shell::Widget::Claude);
        if self.claude.agent.is_none() {
            self.claude.added = vec![Agent::Claude];
            self.claude_switch(Agent::Claude, None, 0.0);
        }
        let id = self.new_chat();
        let steer = what.starts_with("steer");
        let cut = if steer { Cut::Steered } else { Cut::Interrupted };
        let next = "Only the daily chart, please.";
        let chat = self.claude.chat_mut(id).expect("just made");
        chat.items = vec![
            Item::User("Compare the last three sell-offs on BTC.".into()),
            Item::Assistant("I'll start with the weekly chart and mark each high and low. The first one".into()),
        ];
        match what {
            "steering" | "stopping" => {
                chat.busy = true;
                chat.thinking = true;
                chat.steered = steer;
                chat.stopping = !steer;
                if steer {
                    chat.queued.push(super::Queued {
                        text: next.into(),
                        ..Default::default()
                    });
                }
            }
            "steered" => {
                chat.items.extend([
                    cut.note(),
                    Item::User(next.into()),
                    Item::Assistant("Daily it is. Three sell-offs stand out.".into()),
                ]);
            }
            _ => chat.items.push(cut.note()),
        }
        let held = at.parse().ok();
        self.claude.cut = (at == "play" || held.is_some()).then(|| Fresh {
            held,
            ..Fresh::new(id, cut)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn note(text: &str) -> Item {
        serde_json::from_str(&format!(r#"{{"Note":{{"text":"{text}","error":true}}}}"#)).unwrap()
    }

    #[test]
    fn old_chats_have_the_new_look() {
        assert_eq!(Cut::of(&note("Stopped.")), Some(Cut::Interrupted));
        assert_eq!(Cut::of(&note("Steered.")), Some(Cut::Steered));
        assert_eq!(Cut::of(&note("Couldn't start")), None);
        for c in [Cut::Steered, Cut::Interrupted] {
            assert_eq!(Cut::of(&c.note()), Some(c));
        }
    }

    /// Each lands, shows its word, and then asks for nothing more.
    #[test]
    fn a_cut_lands_and_keeps_still() {
        let mut d = crate::drive::Driver::new("agent-cut");
        d.app.onboarding = None;
        d.app.modal = None;
        // (The panel is open and still: the motion waits for it.)
        d.app.layout.widget = Some(crate::shell::Widget::Claude);
        for _ in 0..60 {
            d.frame(vec![]);
        }
        for (what, word) in [("interrupted:play", "Interrupted"), ("steered:play", "Steered")] {
            d.app.claude_cut_still(what);
            d.app.claude.cli = Some(Some(d.dir.join("no-such-agent")));
            d.app.claude.auth.insert(Agent::Claude, super::super::auth::Auth::In);
            d.frame(vec![]);
            d.frame(vec![]);
            assert!(d.app.claude.cut.is_some(), "{word} moves");
            let first = d.text_rect(word).expect(word);
            if word == "Interrupted" {
                // In line with what the agent wrote over it.
                let said = d.text_rect("I'll start with the weekly chart and mark each high and low. The first one");
                let said = said.expect("its reply");
                let icon = d.text_rect(ph::STOP_CIRCLE).expect("its icon");
                assert!((icon.left() - said.left()).abs() < 3.0, "{icon:?} {said:?}");
                assert!(icon.right() <= first.left(), "{icon:?} {first:?}");
            }
            for _ in 0..180 {
                d.frame(vec![]);
            }
            assert!(d.app.claude.cut.is_none(), "{word} is done");
            let last = d.text_rect(word).expect(word);
            assert!((first.top() - last.top()).abs() < 0.5, "{first:?} {last:?}");
            // (The demo's prices ask for frames of their own now and then.)
            let longest = (0..60)
                .map(|_| {
                    d.frame(vec![]);
                    d.next_frame
                })
                .max()
                .unwrap();
            assert!(longest > Duration::from_millis(100), "{word}: {longest:?}");
        }
        // The tag stands right over its message.
        let tag = d.text_rect("Steered").unwrap();
        let said = d.text_rect("Only the daily chart, please.").unwrap();
        assert!(tag.bottom() < said.top() && said.top() - tag.bottom() < 24.0);
        assert!((tag.right() - said.right()).abs() < 20.0, "{tag:?} {said:?}");
    }
}
