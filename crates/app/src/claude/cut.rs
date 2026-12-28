//! A turn the user cut short, in the chat: "Interrupted" (Stop), or
//! "Steered" (Ctrl+Enter, for the message that goes next). Nothing failed,
//! so neither looks like an error. Each lands with a short motion of its own
//! and then keeps still.

use super::{Agent, Item, process, style};
use crate::app::App;
use crate::i18n::{nt, tr};
use crate::icons::ph;
use crate::motion;
use crate::theme::{self, Theme};
use egui::{Align2, Color32, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use std::time::Duration;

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
            Cut::Interrupted => HOLD + FADE,
        }
    }
}

/// The arrow's turn.
const TURN: f32 = 0.45;
/// "Interrupted" lands, stays lit till `HOLD`, and goes calm over `FADE`.
const LAND: f32 = 0.34;
const PING: f32 = 0.7;
const HOLD: f32 = 1.5;
const FADE: f32 = 0.9;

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
        // Lit and still: nothing to draw until it fades.
        if self.cut == Cut::Interrupted && (PING..HOLD).contains(&age) {
            ctx.request_repaint_after(Duration::from_secs_f32(HOLD - age));
        } else {
            ctx.request_repaint();
        }
        Some(age)
    }
}

/// "Interrupted", where the agent's status was: a chip that lights up as it
/// lands. `age` while it's new.
pub(super) fn interrupted(ui: &mut Ui, t: &Theme, age: Option<f32>) {
    let age = age.unwrap_or(f32::INFINITY);
    let landed = (age / LAND).min(1.0);
    let come = motion::ease_out(landed);
    let lit = come * (1.0 - motion::smooth((age - HOLD) / FADE));
    let ink = motion::lerp_color(t.text2, t.text, lit);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let p = ui.painter();
    let word = p.layout_no_wrap(tr("Interrupted").to_string(), theme::medium(12.5), ink);
    let chip = Rect::from_min_size(row.min, vec2(32.0 + word.size().x + 14.0, 30.0));
    let round = chip.height() / 2.0;
    p.rect_filled(chip, round, style::surface(t));
    // It opens out from its icon.
    let wash = chip.with_max_x(chip.left() + chip.height() + (chip.width() - chip.height()) * come);
    p.rect(
        wash,
        round,
        motion::with_alpha(t.accent, lit * if t.dark { 0.26 } else { 0.2 }),
        Stroke::new(1.0, motion::with_alpha(t.accent, lit * 0.7)),
        egui::StrokeKind::Inside,
    );
    let c = pos2(chip.left() + 16.0, chip.center().y);
    let ping = (age / PING).min(1.0);
    if ping < 1.0 {
        let ring = Stroke::new(1.5, motion::with_alpha(t.accent, 0.6 * (1.0 - ping)));
        // (It goes a little past the messages' edge.)
        let mut p = p.clone();
        p.set_clip_rect(ui.clip_rect().expand2(vec2(8.0, 0.0)));
        p.circle_stroke(c, 8.0 + 14.0 * motion::ease_out(ping), ring);
    }
    let tint = motion::lerp_color(t.text2, t.accent, lit);
    glyph(
        p,
        c,
        ph::STOP_CIRCLE,
        16.0,
        tint,
        0.0,
        0.4 + 0.6 * motion::ease_out_back(landed),
    );
    let at = pos2(
        chip.left() + 32.0 - 6.0 * (1.0 - come),
        chip.center().y - word.size().y / 2.0,
    );
    p.galley_with_override_text_color(at, word, motion::with_alpha(ink, come));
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
    glyph(p, pos2(left + 7.0, y), ph::ARROW_BEND_UP_RIGHT, 14.0, tint, turn, 1.0);
    p.galley(pos2(left + 19.0, y - word.size().y / 2.0), word, ink);
}

/// An icon centred on `c`, turned and scaled about it.
fn glyph(p: &egui::Painter, c: Pos2, icon: &str, size: f32, ink: Color32, turn: f32, scale: f32) {
    let g = p.layout_no_wrap(icon.to_string(), theme::regular(size), ink);
    let at = Align2::CENTER_CENTER.anchor_size(Pos2::ZERO, g.size()).min;
    let mut s =
        egui::Shape::Text(egui::epaint::TextShape::new(at, g, ink).with_angle_and_anchor(turn, Align2::CENTER_CENTER));
    s.transform(egui::emath::TSTransform::new(c.to_vec2(), scale));
    p.add(s);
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
