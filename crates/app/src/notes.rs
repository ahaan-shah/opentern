//! Notifications: what happened while you were looking elsewhere (alerts
//! fired, a snapshot saved, an update available, a long run finished), in
//! the Notifications widget; each pops up as a card for a few seconds.

use crate::app::App;
use crate::i18n::{tr, trm};
use crate::icons::ph;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use egui::{CornerRadius, Sense, Ui, pos2, vec2};
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct Note {
    pub time: i64,
    pub icon: &'static str,
    pub title: String,
    pub body: String,
    /// A file or folder the note is about (opened on click).
    pub path: Option<std::path::PathBuf>,
    /// Something wrong right now (the proxy isn't answering): tinted red,
    /// its card stays until put away or until the app clears it by this key.
    pub alert: Option<&'static str>,
    /// An alert that fired with its sound on (its id): the card stays while
    /// it rings, and putting it away stops the sound.
    pub ring: Option<i64>,
    /// An alert that fired: its id and the symbol it fired on (a click
    /// shows its chart).
    pub fired: Option<(i64, String)>,
    /// About an update that waits (a click points to its pill).
    pub update: bool,
}

/// A card on screen.
struct Toast {
    note: Note,
    born: Instant,
    /// Muted from its card: the sound stopped, the card stays until put away.
    muted: bool,
}

#[derive(Default)]
pub struct Notes {
    pub list: Vec<Note>,
    pub unread: usize,
    toasts: Vec<Toast>,
}

/// What was pressed on a card.
enum Press {
    Close,
    Mute,
}

/// Where the cards start, from the window's top.
const TOP: f32 = crate::workspaces::BAR_H + 8.0;

impl App {
    /// Adds a notification, and pops it up for a few seconds.
    pub fn notify(&mut self, icon: &'static str, title: &str, body: &str, path: Option<std::path::PathBuf>) {
        let n = Note {
            time: jiff::Timestamp::now().as_millisecond(),
            icon,
            title: title.into(),
            body: body.into(),
            path,
            alert: None,
            ring: None,
            fired: None,
            update: false,
        };
        self.push_note(n);
    }

    /// `notify`, unless the same is still up: then that stays longer.
    pub(crate) fn notify_once(&mut self, icon: &'static str, title: &str) {
        if let Some(x) = self.notes.toasts.iter_mut().find(|x| x.note.title == title) {
            // (Not faded in again.)
            let now = Instant::now();
            x.born = now.checked_sub(std::time::Duration::from_millis(200)).unwrap_or(now);
            return;
        }
        self.notify(icon, title, "", None);
    }

    /// The update that waits: a click on its card makes the update pill
    /// pulse, so it's easy to find.
    pub fn notify_update(&mut self, title: &str, body: &str) {
        let n = Note {
            time: jiff::Timestamp::now().as_millisecond(),
            icon: ph::ARROW_CIRCLE_UP,
            title: title.into(),
            body: body.into(),
            path: None,
            alert: None,
            ring: None,
            fired: None,
            update: true,
        };
        self.push_note(n);
    }

    /// An alert that fired (`fired`: its id and the symbol it fired on): its
    /// card, ringing until put away or muted when `ring` (the alert's id) is set.
    pub fn notify_alert_fired(&mut self, title: &str, body: &str, ring: Option<i64>, fired: (i64, String)) {
        let n = Note {
            time: jiff::Timestamp::now().as_millisecond(),
            icon: ph::ALARM,
            title: title.into(),
            body: body.into(),
            path: None,
            alert: None,
            ring,
            fired: Some(fired),
            update: false,
        };
        // One card per ringing alert: a new firing takes the old one's place.
        if let Some(id) = ring {
            self.notes.toasts.retain(|x| x.note.ring != Some(id));
        }
        self.push_note(n);
    }

    /// A notification about something wrong right now: tinted red, and its
    /// card stays until put away or until [`App::clear_alert`] with `key`.
    pub fn notify_alert(&mut self, key: &'static str, icon: &'static str, title: &str, body: &str) {
        self.clear_alert(key);
        let n = Note {
            time: jiff::Timestamp::now().as_millisecond(),
            icon,
            title: title.into(),
            body: body.into(),
            path: None,
            alert: Some(key),
            ring: None,
            fired: None,
            update: false,
        };
        self.push_note(n);
    }

    /// Puts away the card of the alert with `key` (the problem is over);
    /// the entry stays in the Notifications list.
    pub fn clear_alert(&mut self, key: &'static str) {
        let before = self.notes.toasts.len();
        self.notes.toasts.retain(|x| x.note.alert != Some(key));
        if self.notes.toasts.len() != before {
            self.egui_ctx.request_repaint();
        }
    }

    fn push_note(&mut self, n: Note) {
        self.notes.toasts.push(Toast {
            note: n.clone(),
            born: Instant::now(),
            muted: false,
        });
        self.notes.list.insert(0, n);
        self.notes.list.truncate(200);
        if !self.widget_shows(crate::shell::Widget::Notifications) {
            self.notes.unread += 1;
        }
        self.egui_ctx.request_repaint();
    }

    /// What a click on a notification opens: its file or folder, or the
    /// chart of the alert that fired.
    fn open_note(&mut self, n: Note) {
        if let Some(p) = n.path {
            crate::app::open_path(&p);
        }
        if let Some((id, symbol)) = n.fired {
            self.open_alert_chart(id, &symbol);
        }
        if n.update && self.updater.prompt() {
            self.update_pulse = Some(Instant::now());
            self.egui_ctx.request_repaint();
        }
    }

    /// Every notification pops up as a small card in the window's top right
    /// corner, in the dialogs' look (their border, glow and shadow), newest
    /// on top. A card stays while the pointer is on it; a click opens what
    /// it's about, or puts it away. An alert's card stays while its sound
    /// plays (and once muted), and putting it away stops the sound.
    pub(crate) fn note_toasts(&mut self, ctx: &egui::Context) {
        const SHOWN: f32 = 6.0;
        // A ring that finished by itself: its card fades from now.
        for x in &mut self.notes.toasts {
            if let Some(id) = x.note.ring
                && !x.muted
                && crate::sound::ringing(id)
            {
                x.born = Instant::now();
            }
        }
        let stays = |x: &Toast| x.note.alert.is_some() || x.muted;
        self.notes
            .toasts
            .retain(|x| stays(x) || x.born.elapsed().as_secs_f32() < SHOWN);
        if self.notes.toasts.is_empty() {
            return;
        }
        // Cards that have faded in only wait to be put away, or for their
        // ring to end.
        let moving = self
            .notes
            .toasts
            .iter()
            .any(|x| !stays(x) || x.born.elapsed().as_secs_f32() < 0.2);
        if moving {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        let t = self.t();
        const W: f32 = 320.0;
        let screen = ctx.content_rect();
        let right = screen.right() - 12.0;
        // Clear of the title row: its buttons, and the update pill.
        let mut y = screen.top() + TOP;
        let mut open = None;
        let mut close = None;
        let mut mute = None;
        let mut held = None;
        let n = self.notes.toasts.len();
        for (k, x) in self.notes.toasts.iter().enumerate().rev().take(4) {
            let note = &x.note;
            let age = x.born.elapsed().as_secs_f32();
            let alpha = if stays(x) {
                (age / 0.15).clamp(0.0, 1.0)
            } else {
                (age / 0.15).min((SHOWN - age) / 0.5).clamp(0.0, 1.0)
            };
            let ringing = note.ring.is_some_and(|id| !x.muted && crate::sound::ringing(id));
            let area = egui::Area::new(egui::Id::new(("note-card", k, note.time)))
                .fixed_pos(pos2(right - W, y))
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    ui.set_opacity(alpha.max(if ringing { 1.0 } else { 0.0 }));
                    card(ui, &t, note, k + 1 == n, ringing)
                });
            let hovered = area.response.contains_pointer();
            if hovered {
                held = Some(k);
            }
            match area.inner {
                Some(Press::Close) => close = Some(k),
                Some(Press::Mute) => mute = Some(k),
                None if area.response.interact(Sense::click()).clicked() => open = Some(k),
                None => {}
            }
            y += area.response.rect.height() + 10.0;
        }
        if let Some(k) = held {
            // Kept fully shown while it's being read.
            // (In a computer's first moments there's no 200 ms ago.)
            let now = Instant::now();
            self.notes.toasts[k].born = now.checked_sub(std::time::Duration::from_millis(200)).unwrap_or(now);
        }
        if let Some(k) = mute {
            let x = &mut self.notes.toasts[k];
            x.muted = true;
            if let Some(id) = x.note.ring {
                crate::sound::stop(id);
            }
        }
        if let Some(k) = close.or(open) {
            let x = self.notes.toasts.remove(k);
            if let Some(id) = x.note.ring {
                crate::sound::stop(id);
            }
            if open.is_some() {
                self.open_note(x.note);
            }
        }
    }

    pub(crate) fn notifications_widget(&mut self, ui: &mut Ui, t: &Theme) {
        self.notes.unread = 0;
        if self.notes.list.is_empty() {
            crate::widgets::empty_state(ui, t, crate::icons::ph::BELL_SIMPLE, tr("All caught up"));
            return;
        }
        let mut open = None;
        egui::ScrollArea::vertical()
            .id_salt("notes")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Rounded rows, as the watchlist's; no rules between them.
                ui.spacing_mut().item_spacing.y = 2.0;
                let w = ui.available_width();
                for n in &self.notes.list {
                    let when = jiff::Timestamp::from_millisecond(n.time)
                        .map(|ts| ts.to_zoned(jiff::tz::TimeZone::system()).strftime("%H:%M").to_string())
                        .unwrap_or_default();
                    // Icon in a soft disc; title and time on one line, the
                    // body under the title, aligned with it.
                    let text_x = 44.0;
                    let body = (!n.body.is_empty()).then(|| {
                        ui.painter().layout(
                            n.body.clone(),
                            theme::regular(12.0),
                            t.text2,
                            (w - text_x - 10.0).max(60.0),
                        )
                    });
                    let h = 16.0 + 18.0 + body.as_ref().map(|g| g.size().y + 2.0).unwrap_or(0.0) + 12.0;
                    let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
                    let p = ui.painter();
                    let opens = n.path.is_some() || n.fired.is_some() || (n.update && self.updater.prompt());
                    let hover = crate::motion::hover_if(&resp, ui.rect_contains_pointer(r) && opens);
                    if hover > 0.0 {
                        p.rect_filled(r, 8, crate::motion::with_alpha(t.hover_wash(), hover));
                    }
                    let disc = egui::pos2(r.left() + 20.0, r.top() + 14.0 + 11.0);
                    let (soft, ink) = tint(t, n);
                    p.circle_filled(disc, 14.0, soft);
                    p.text(disc, egui::Align2::CENTER_CENTER, n.icon, theme::regular(14.0), ink);
                    let ty = r.top() + 14.0 + 9.0;
                    let time = p.text(
                        egui::pos2(r.right() - 10.0, ty),
                        egui::Align2::RIGHT_CENTER,
                        when,
                        theme::regular(11.5),
                        t.text3,
                    );
                    let font = theme::semibold(12.5);
                    let title = crate::format::elide_to(p, &n.title, &font, time.left() - (r.left() + text_x) - 8.0);
                    p.text(
                        egui::pos2(r.left() + text_x, ty),
                        egui::Align2::LEFT_CENTER,
                        title,
                        font,
                        t.text,
                    );
                    if let Some(g) = body {
                        p.galley(egui::pos2(r.left() + text_x, ty + 11.0), g, t.text2);
                    }
                    if resp.clicked() && opens {
                        open = Some(n.clone());
                    }
                }
            });
        if let Some(n) = open {
            self.open_note(n);
        }
        let _ = ph::BELL;
    }
}

/// One notification card: its icon in a soft disc, the title, the text
/// under it, and × on hover. Returns `Some(true)` when × was pressed.
fn card(ui: &mut Ui, t: &Theme, n: &Note, _newest: bool, ringing: bool) -> Option<Press> {
    const W: f32 = 320.0;
    let mut press = None;
    let fill = if n.alert.is_some() {
        t.popup().lerp_to_gamma(t.neg, if t.dark { 0.18 } else { 0.10 })
    } else {
        t.popup()
    };
    let frame = egui::Frame::new()
        .fill(fill)
        .stroke(crate::dialogs::border_stroke(t))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(egui::Margin::same(14))
        .shadow(egui::Shadow {
            offset: [0, 12],
            blur: 32,
            spread: 0,
            color: t.shadow(),
        });
    let resp = frame.show(ui, |ui| {
        let slots = crate::dialogs::sheen_slots(ui);
        ui.set_width(W - 28.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (disc, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
            let (soft, ink) = tint(t, n);
            ui.painter().circle_filled(disc.center(), 15.0, soft);
            ui.painter().text(
                disc.center(),
                egui::Align2::CENTER_CENTER,
                n.icon,
                theme::regular(15.0),
                ink,
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                // Clear of the × (and the mute button while it rings).
                ui.set_width(W - 28.0 - 42.0 - 22.0 - if ringing { 24.0 } else { 0.0 });
                ui.add_space(if n.body.is_empty() { 7.0 } else { 1.0 });
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(trm(&n.title))
                            .font(theme::semibold(13.5))
                            .color(t.text),
                    )
                    .wrap(),
                );
                if !n.body.is_empty() {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(trm(&n.body))
                                .font(theme::regular(12.5))
                                .color(t.text2),
                        )
                        .wrap(),
                    );
                }
            });
        });
        let inside = ui.min_rect().expand(14.0);
        crate::dialogs::sheen(ui, t, &slots[..slots.len() - 1], inside, 13);
        let border = crate::dialogs::border_stroke(t);
        ui.painter().set(
            slots[slots.len() - 1],
            egui::Shape::Rect(egui::epaint::RectShape::new(
                inside.expand(border.width),
                CornerRadius::same(14),
                egui::Color32::TRANSPARENT,
                border,
                egui::StrokeKind::Inside,
            )),
        );
        // × in the corner while the pointer is on the card, or while it
        // rings; then the mute button too.
        if ui.rect_contains_pointer(inside) || ringing {
            let mut button = |at: f32, glyph: &str, tip: &str, what: Press| {
                let x = egui::Rect::from_center_size(inside.right_top() + vec2(at, 18.0), vec2(22.0, 22.0));
                let r = ui.interact(x, ui.id().with((glyph, n.time)), Sense::click()).tip(tip);
                #[cfg(test)]
                ui.ctx()
                    .data_mut(|d| d.insert_temp(egui::Id::new(("note-button", glyph)), x));
                let c = crate::motion::lerp_color(t.text3, t.text, crate::motion::hover(&r));
                ui.painter()
                    .text(x.center(), egui::Align2::CENTER_CENTER, glyph, theme::regular(13.0), c);
                if r.clicked() {
                    press = Some(what);
                }
            };
            button(-18.0, ph::X, tr("Close"), Press::Close);
            if ringing {
                button(-42.0, ph::SPEAKER_SLASH, tr("Mute"), Press::Mute);
            }
        }
    });
    let _ = resp;
    press
}

/// A note's icon disc and icon colours: the accent's, or red for an alert.
fn tint(t: &Theme, n: &Note) -> (egui::Color32, egui::Color32) {
    if n.alert.is_some() {
        let soft = if t.dark {
            t.bg.lerp_to_gamma(t.neg, 0.22)
        } else {
            egui::Color32::WHITE.lerp_to_gamma(t.neg, 0.14)
        };
        (soft, t.neg)
    } else {
        (t.accent_soft(), t.accent)
    }
}

#[cfg(test)]
mod tests {
    use super::TOP;
    use crate::proxywatch::Down;
    use std::time::{Duration, Instant};

    fn alerts(d: &crate::drive::Driver) -> usize {
        d.app.notes.toasts.iter().filter(|x| x.note.alert.is_some()).count()
    }

    #[test]
    fn the_proxy_notice_stays_until_put_away_or_the_proxy_is_back() {
        let mut d = crate::drive::Driver::new("proxy-notice");
        d.frame(vec![]);
        d.app.proxy_changed(Some(Down::Typed));
        // Long past an ordinary card's few seconds: still there.
        for x in &mut d.app.notes.toasts {
            x.born = Instant::now() - Duration::from_secs(60);
        }
        d.frame(vec![]);
        assert_eq!(alerts(&d), 1);
        assert_eq!(d.app.notes.list[0].title, "Your proxy isn't answering");
        // Still down: no second card, no second entry.
        let entries = d.app.notes.list.len();
        d.app.proxy_changed(Some(Down::Typed));
        assert_eq!((alerts(&d), d.app.notes.list.len()), (1, entries));
        // Back: it goes by itself (the entry stays in the list).
        d.app.proxy_changed(None);
        d.frame(vec![]);
        assert_eq!(alerts(&d), 0);
        assert_eq!(d.app.notes.list.len(), entries);

        // The computer's proxy: its own words; a click puts it away, and
        // it stays away while the proxy is still down.
        d.app.proxy_changed(Some(Down::Computer));
        d.frame(vec![]);
        assert_eq!(d.app.notes.list[0].title, "Your computer's proxy isn't answering");
        let right = d.ctx.content_rect().right() - 12.0;
        let top = d.ctx.content_rect().top() + TOP;
        d.click(egui::pos2(right - 220.0, top + 30.0));
        assert_eq!(alerts(&d), 0, "put away");
        d.app.proxy_changed(Some(Down::Computer));
        assert_eq!(alerts(&d), 0, "not again for the same stop");
        // Back, then down again: a new card.
        d.app.proxy_changed(None);
        d.app.proxy_changed(Some(Down::Computer));
        assert_eq!(alerts(&d), 1);
    }

    /// A click on the "Update available" card points out the update pill:
    /// it pulses for a few seconds.
    #[test]
    fn the_update_card_points_to_the_pill() {
        let mut d = crate::drive::Driver::new("update-card");
        d.frame(vec![]);
        d.app.updater.phase = crate::updater::Phase::Available(opentern_core::update::Release {
            version: "9.9.9".into(),
            page: String::new(),
            notes: String::new(),
            assets: Vec::new(),
            tag: "v9.9.9".into(),
            gh: false,
        });
        d.app
            .notify_update("Update available", "Opentern 9.9.9 is ready to install.");
        d.frame(vec![]);
        assert!(d.app.update_pulse.is_none());
        let right = d.ctx.content_rect().right() - 12.0;
        let top = d.ctx.content_rect().top() + TOP;
        d.click(egui::pos2(right - 220.0, top + 30.0));
        assert!(d.app.update_pulse.is_some(), "pulsing");
        assert!(d.app.notes.toasts.is_empty(), "the card is put away");
        // It stops by itself.
        d.app.update_pulse = Some(Instant::now() - Duration::from_secs(10));
        d.frame(vec![]);
        assert!(d.app.update_pulse.is_none());
    }

    /// The update has its own words in the title row, clear of everything
    /// there, in any language and at the smallest size; a click works it.
    #[test]
    fn the_update_pill_is_in_the_title_row() {
        use crate::i18n::{tr, trf};
        use crate::updater::Phase;
        use opentern_core::update::Step;
        let release = || opentern_core::update::Release {
            version: "9.9.9".into(),
            page: String::new(),
            notes: String::new(),
            assets: Vec::new(),
            tag: "v9.9.9".into(),
            gh: false,
        };
        for lang in ["en", "de", "ru", "ja"] {
            let mut d = crate::drive::Driver::new(&format!("update-pill-{lang}"));
            d.app.onboarding = None;
            d.app.modal = None;
            crate::i18n::set(crate::i18n::Lang::from_code(lang).unwrap());
            let settle = |d: &mut crate::drive::Driver| (0..40).for_each(|_| d.frame(vec![]));
            settle(&mut d);
            assert!(d.text_rect(tr("Update available")).is_none());
            let mut widths = Vec::new();
            for (phase, step, progress, says) in [
                (
                    Phase::Available(release()),
                    Step::Checking,
                    0.0,
                    tr("Update available").to_string(),
                ),
                (
                    Phase::Installing(release()),
                    Step::Downloading(0.0),
                    0.04,
                    trf!("Updating {percent}%", percent = 4),
                ),
                (
                    Phase::Installing(release()),
                    Step::Downloading(0.0),
                    0.62,
                    trf!("Updating {percent}%", percent = 62),
                ),
                (
                    Phase::Installing(release()),
                    Step::Installing,
                    1.0,
                    tr("Updating").to_string(),
                ),
                (
                    Phase::Retry(release(), "it broke".into()),
                    Step::Checking,
                    0.0,
                    tr("Update failed").to_string(),
                ),
                (
                    Phase::Ready(release()),
                    Step::Checking,
                    0.0,
                    tr("Restart Opentern").to_string(),
                ),
            ] {
                (d.app.updater.phase, d.app.updater.step, d.app.updater.progress) = (phase, step, progress);
                settle(&mut d);
                let r = d.text_rect(&says).unwrap_or_else(|| panic!("{lang}: {says}"));
                assert!(r.bottom() < crate::workspaces::BAR_H, "{lang}: {says} {r:?}");
                assert!(r.right() < d.screen.x - 100.0, "left of the window's buttons");
                let own = d
                    .ctx
                    .data(|m| m.get_temp::<egui::Rect>(egui::Id::new("update-pill-at")))
                    .unwrap();
                assert!(own.contains_rect(r), "{lang}: {says} {r:?} in {own:?}");
                widths.push(own.width());
            }
            assert_eq!(widths[1], widths[2], "the progress doesn't move it");
            crate::i18n::set(crate::i18n::Lang::from_code("en").unwrap());
        }
    }

    /// An alert with its sound on: its card stays while it rings; Mute
    /// stops the sound and leaves the card; × puts it away.
    #[test]
    fn a_ringing_alert_card_stays_until_muted_or_put_away() {
        let mut d = crate::drive::Driver::new("ringing-card");
        d.frame(vec![]);
        let spec = crate::sound::Spec {
            tone: crate::sound::Tone::Chime,
            repeat: crate::sound::Repeat::Until,
            volume: 0.5,
        };
        crate::sound::ring(7101, spec);
        d.app.notify_alert_fired(
            "BTCUSDT",
            "Price crossing 100",
            Some(7101),
            (7101, "BINANCE:BTCUSDT".into()),
        );
        for x in &mut d.app.notes.toasts {
            x.born = Instant::now() - Duration::from_secs(60);
        }
        d.frame(vec![]);
        d.frame(vec![]);
        assert_eq!(d.app.notes.toasts.len(), 1, "still up while it rings");
        // The card is in the window's top right corner.
        let card = d.text_rect("BTCUSDT").expect("card drawn");
        let screen = d.ctx.content_rect();
        assert!(
            card.top() < screen.top() + 60.0 && card.right() > screen.right() - 340.0,
            "{card:?}"
        );
        let rect = |d: &crate::drive::Driver, glyph: &str| {
            d.app
                .egui_ctx
                .data(|x| x.get_temp::<egui::Rect>(egui::Id::new(("note-button", glyph))))
                .expect("button drawn")
        };
        let mute = rect(&d, crate::icons::ph::SPEAKER_SLASH);
        d.click(mute.center());
        d.frame(vec![]);
        assert!(!crate::sound::ringing(7101), "muted");
        for x in &mut d.app.notes.toasts {
            x.born = Instant::now() - Duration::from_secs(60);
        }
        d.frame(vec![]);
        assert_eq!(d.app.notes.toasts.len(), 1, "the card stays once muted");
        // Ringing again, then put away: the sound stops with it.
        crate::sound::ring(7101, spec);
        d.app.notify_alert_fired(
            "BTCUSDT",
            "Price crossing 100",
            Some(7101),
            (7101, "BINANCE:BTCUSDT".into()),
        );
        assert_eq!(d.app.notes.toasts.len(), 1, "one card per alert");
        d.frame(vec![]);
        let x = rect(&d, crate::icons::ph::X);
        d.click(x.center());
        d.frame(vec![]);
        assert!(d.app.notes.toasts.is_empty());
        assert!(!crate::sound::ringing(7101), "put away stops the sound");
    }
}
