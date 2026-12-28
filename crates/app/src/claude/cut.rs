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
use egui::{Align2, Color32, Galley, Pos2, Rect, Sense, Ui, pos2, vec2};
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
/// The glow's way over "Interrupted", and how near (points) a letter's middle
/// is to it to glow.
const FLOW: f32 = 1.1;
const REACH: f32 = 18.0;
/// Its stop square, the room up to the word, and how much of the word's grey
/// it takes: a filled shape looks heavier than letters.
const SQUARE: f32 = 7.0;
const GAP: f32 = 4.0;
const WEIGHT: f32 = 0.8;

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

/// "Interrupted", under what the agent wrote: a small stop square and the
/// word, in grey. The square and then each letter brighten a little, once, one
/// flowing into the next: there to be noticed, not to draw the eye (so no
/// bloom). `age` while it's new.
pub(super) fn interrupted(ui: &mut Ui, t: &Theme, age: Option<f32>) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let p = ui.painter();
    let lay = |s: &str| p.layout_no_wrap(s.to_string(), theme::medium(12.5), t.text2);
    let word = lay(tr("Interrupted"));
    let y = row.center().y - word.size().y / 2.0;
    // The square is centred on the capitals as they're drawn (the line has
    // room under them for descenders), on whole pixels so its edges are even.
    let mid = y + baseline(&word) + middle(&lay("I"));
    let ppp = ui.pixels_per_point();
    let snap = |v: f32| (v * ppp).round() / ppp;
    let side = snap(SQUARE);
    let at = pos2(snap(row.left()), snap(mid - side / 2.0));
    let square = Rect::from_min_size(at, egui::Vec2::splat(side));
    let word_at = pos2(square.right() + GAP - word.mesh_bounds.left(), y);
    let end = word_at.x + word.size().x;
    let ink = |c: f32| {
        let Some(age) = age else { return t.text2 };
        // Nearly even, starting and ending softly.
        let way = age / FLOW;
        let way = motion::lerp(way, motion::smooth(way), 0.5);
        let x = motion::lerp(row.left() - REACH, end + REACH, way);
        let near = (c - x) / REACH;
        let glow = (1.0 - near * near).max(0.0).powi(2);
        // Letters it hasn't reached are a little fainter. (Towards the text's
        // own colour: lighter on dark, darker on light.)
        let come = motion::lerp(0.75, 1.0, motion::smooth(1.0 - near));
        motion::with_alpha(motion::lerp_color(t.text2, t.text, 0.5 * glow), come)
    };
    p.rect_filled(square, 2.0, motion::with_alpha(ink(square.center().x), WEIGHT));
    p.galley(word_at, by_letter(word_at.x, &word, ink), t.text2);
}

/// Where `galley`'s first letter stands, down from its top.
fn baseline(galley: &Galley) -> f32 {
    let line = galley.rows.first();
    line.map_or(0.0, |l| l.pos.y + l.row.glyphs.first().map_or(0.0, |g| g.pos.y))
}

/// The middle of one drawn letter, from where it stands.
fn middle(letter: &Galley) -> f32 {
    letter.mesh_bounds.center().y - baseline(letter)
}

/// `galley` (drawn from `left`) with each letter in one colour, by where its
/// middle is. It stays laid out as one, so joined letters stay joined, and a
/// mark has its letter's colour.
fn by_letter(left: f32, galley: &Arc<Galley>, colour: impl Fn(f32) -> Color32) -> Arc<Galley> {
    let mut galley = galley.clone();
    for line in &mut Arc::make_mut(&mut galley).rows {
        let left = left + line.pos.x;
        let row = Arc::make_mut(&mut line.row);
        let mut now = Color32::TRANSPARENT;
        for g in &row.glyphs {
            // Accents, and Hindi's vowel signs.
            let mark = matches!(g.chr, '\u{300}'..='\u{36f}' | '\u{900}'..='\u{903}' | '\u{93a}'..='\u{94f}');
            if g.advance_width > 0.0 && !mark {
                now = colour(left + g.pos.x + g.advance_width / 2.0);
            }
            if !g.uv_rect.is_nothing() {
                let from = g.first_vertex as usize;
                for v in &mut row.visuals.mesh.vertices[from..from + 4] {
                    v.color = now;
                }
            }
        }
    }
    galley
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

    /// A letter has one colour at a time, whatever its width.
    #[test]
    fn letters_are_coloured_whole() {
        let d = crate::drive::Driver::new("agent-cut-letters");
        let word = d
            .ctx
            .fonts_mut(|f| f.layout_no_wrap("Interrupted".into(), theme::medium(12.5), Color32::WHITE));
        let shaded = by_letter(100.0, &word, |x| Color32::from_gray((x - 100.0) as u8));
        assert_eq!(shaded.size(), word.size());
        let vertices = &shaded.rows[0].visuals.mesh.vertices;
        assert_eq!(vertices.len(), 11 * 4);
        let letters: Vec<Color32> = vertices.chunks(4).map(|v| v[0].color).collect();
        assert!(vertices.chunks(4).all(|v| v.iter().all(|c| c.color == v[0].color)));
        assert!(letters.windows(2).all(|c| c[0].r() < c[1].r()), "{letters:?}");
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
                let near = Rect::from_x_y_ranges(said.left() - 2.0..=first.left(), first.y_range());
                let square = d.filled_rects().into_iter().map(|(r, _)| r);
                let square = square.filter(|r| near.contains_rect(*r)).last().expect("its square");
                assert!((square.left() - said.left()).abs() <= 0.5, "{square:?} {said:?}");
                // In the middle of the capital I.
                let word = d
                    .ctx
                    .fonts_mut(|f| f.layout_no_wrap("I".into(), theme::medium(12.5), Color32::WHITE));
                let mid = first.top() + word.mesh_bounds.center().y;
                assert!((square.center().y - mid).abs() <= 0.5, "{square:?} {mid}");
                assert_eq!(square.min, square.min.round(), "on whole pixels");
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
