//! Settings → Notifications (issue #44): the alert sound (tone, repeat,
//! volume), what alerts do while Opentern is closed, and where Telegram and
//! email alerts go. The bot token and the email password go to the OS
//! keychain; the rest to settings. An alert turns each on for itself in
//! its dialog, and may pick its own tone and repeat there.

use crate::alerts::{EMAIL_HOST, EMAIL_PASSWORD, EMAIL_PORT, EMAIL_TO, EMAIL_USER, TELEGRAM_CHAT, TELEGRAM_TOKEN};
use crate::app::App;
use crate::dialogs::{form_row, section};
use crate::i18n::{msg, nt, tr, trm};
use crate::icons::ph;
use crate::sound::{self, Repeat, Spec, Tone};
use crate::theme::{self, Theme};
use crate::widgets;
use egui::Ui;
use std::sync::{Arc, Mutex};

const FIELD_W: f32 = 300.0;

pub struct NotifyPage {
    token: String,
    chat: String,
    has_token: bool,
    /// Server, port, your address, send to.
    email: [String; 4],
    email_password: String,
    has_password: bool,
    telegram_status: Arc<Mutex<String>>,
    email_status: Arc<Mutex<String>>,
}

impl NotifyPage {
    pub fn new(app: &App) -> NotifyPage {
        let get = |k: &str| app.store.value(k).unwrap_or_default();
        NotifyPage {
            token: String::new(),
            chat: get(TELEGRAM_CHAT),
            has_token: opentern_core::secrets::get(TELEGRAM_TOKEN).is_some(),
            email: [get(EMAIL_HOST), get(EMAIL_PORT), get(EMAIL_USER), get(EMAIL_TO)],
            email_password: String::new(),
            has_password: opentern_core::secrets::get(EMAIL_PASSWORD).is_some(),
            telegram_status: Default::default(),
            email_status: Default::default(),
        }
    }

    /// Keeps the bot token in the OS keychain and the chat id in settings.
    fn save_telegram(&mut self, app: &mut App) -> Result<(), String> {
        let token = self.token.trim();
        if !token.is_empty() {
            opentern_core::secrets::set(TELEGRAM_TOKEN, token)
                .map_err(|e| msg!("Couldn't save the token in your keychain: {e}"))?;
            self.has_token = true;
            self.token.clear();
        } else if !self.has_token {
            return Err(nt!("Paste your Telegram bot token.").into());
        }
        if self.chat.trim().is_empty() {
            return Err(nt!("Enter the Telegram chat id to send alerts to.").into());
        }
        app.store
            .set_value(TELEGRAM_CHAT, self.chat.trim())
            .map_err(|e| msg!("Couldn't save the chat id: {e}"))
    }

    /// Keeps the SMTP password in the OS keychain, the rest in settings.
    fn save_email(&mut self, app: &mut App) -> Result<(), String> {
        let [host, port, user, to] = self.email.clone().map(|s| s.trim().to_string());
        if host.is_empty() || user.is_empty() || to.is_empty() {
            return Err(nt!("Fill in the SMTP server, your address and where to send.").into());
        }
        if port.parse::<u16>().is_err() {
            return Err(nt!("The port should be a number, usually 587 or 465.").into());
        }
        let pw = self.email_password.trim();
        if !pw.is_empty() {
            opentern_core::secrets::set(EMAIL_PASSWORD, pw)
                .map_err(|e| msg!("Couldn't save the password in your keychain: {e}"))?;
            self.has_password = true;
            self.email_password.clear();
        } else if !self.has_password {
            return Err(nt!("Paste the email password (an app password).").into());
        }
        for (k, v) in [
            (EMAIL_HOST, host),
            (EMAIL_PORT, port),
            (EMAIL_USER, user),
            (EMAIL_TO, to),
        ] {
            app.store
                .set_value(k, &v)
                .map_err(|e| msg!("Couldn't save the email settings: {e}"))?;
        }
        Ok(())
    }
}

fn status_line(ui: &mut Ui, t: &Theme, status: &Arc<Mutex<String>>) {
    let s = status.lock().map(|s| s.clone()).unwrap_or_default();
    if !s.is_empty() {
        ui.label(egui::RichText::new(trm(&s)).font(theme::regular(12.5)).color(t.text2));
    }
}

fn set(status: &Arc<Mutex<String>>, s: impl Into<String>) {
    if let Ok(mut m) = status.lock() {
        *m = s.into();
    }
}

impl App {
    pub(crate) fn notifications_page(&mut self, ui: &mut Ui, t: &Theme, page: &mut NotifyPage) {
        section(ui, t, tr("Sound"));
        ui.add_space(4.0);
        self.sound_settings(ui, t);
        ui.add_space(22.0);
        section(ui, t, tr("When Opentern is closed"));
        ui.add_space(4.0);
        self.alert_settings(ui, t);
        ui.add_space(22.0);
        section(ui, t, tr("Telegram"));
        ui.add_space(4.0);
        self.telegram_settings(ui, t, page);
        ui.add_space(22.0);
        section(ui, t, tr("Email"));
        ui.add_space(4.0);
        self.email_settings(ui, t, page);
    }

    fn sound_settings(&mut self, ui: &mut Ui, t: &Theme) {
        let mut spec = sound::defaults(&self.store);
        let before = spec;
        form_row(ui, t, tr("Tone"), |ui| {
            tone_picker(ui, "settings-tone", &mut spec.tone);
            if widgets::tool_button(ui, t, ph::PLAY, tr("Play"), false, 30.0).clicked() {
                sound::preview(spec);
            }
        });
        form_row(ui, t, tr("Repeat"), |ui| {
            widgets::combo("settings-repeat")
                .width(200.0)
                .selected_text(spec.repeat.label())
                .show_ui(ui, |ui| {
                    for r in Repeat::ALL {
                        widgets::option_value(ui, &mut spec.repeat, r, r.label());
                    }
                });
        });
        form_row(ui, t, tr("Volume"), |ui| {
            let mut v = (spec.volume * 100.0).round() as i32;
            if widgets::slider(ui, t, &mut v, 0..=100, "%").drag_stopped() {
                sound::preview(Spec {
                    volume: v as f32 / 100.0,
                    ..spec
                });
            }
            spec.volume = v as f32 / 100.0;
        });
        if spec.tone != before.tone {
            let _ = self.store.set_value(sound::TONE_KEY, spec.tone.key());
            sound::preview(spec);
        }
        if spec.repeat != before.repeat {
            let _ = self.store.set_value(sound::REPEAT_KEY, &spec.repeat.code().to_string());
        }
        if spec.volume != before.volume {
            let _ = self.store.set_value(sound::VOLUME_KEY, &format!("{:.2}", spec.volume));
        }
        if let Some(p) = sound::problem() {
            ui.add_space(6.0);
            ui.label(egui::RichText::new(trm(&p)).font(theme::regular(12.5)).color(t.warn));
        }
    }

    fn telegram_settings(&mut self, ui: &mut Ui, t: &Theme, page: &mut NotifyPage) {
        form_row(ui, t, tr("Bot token"), |ui| {
            let hint = if page.has_token {
                widgets::saved_secret(ui)
            } else {
                egui::RichText::new(tr("From @BotFather"))
            };
            ui.add(
                widgets::field(&mut page.token)
                    .password(true)
                    .hint_text(hint)
                    .desired_width(FIELD_W),
            );
        });
        form_row(ui, t, tr("Chat id"), |ui| {
            ui.add(
                widgets::field(&mut page.chat)
                    .hint_text(tr("Your chat id (e.g. from @userinfobot)"))
                    .desired_width(FIELD_W),
            );
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if widgets::secondary(ui, tr("Save")).clicked() {
                // A new token goes to the keychain, not Opentern: say so.
                let token = !page.token.trim().is_empty();
                match page.save_telegram(self) {
                    Ok(()) if token => set(&page.telegram_status, nt!("Saved in your keychain.")),
                    Ok(()) => set(&page.telegram_status, nt!("Saved.")),
                    Err(e) => set(&page.telegram_status, e),
                }
            }
            if widgets::secondary(ui, tr("Send a test message")).clicked() {
                match page.save_telegram(self) {
                    Ok(()) => {
                        set(&page.telegram_status, nt!("Sending"));
                        let (status, chat, ctx) = (
                            page.telegram_status.clone(),
                            page.chat.trim().to_string(),
                            ui.ctx().clone(),
                        );
                        let _ = std::thread::Builder::new().name("test-telegram".into()).spawn(move || {
                            let r =
                                crate::alerts::telegram_send(Some(&chat), "🟢 <b>Opentern</b> Telegram alerts work.");
                            set(
                                &status,
                                match r {
                                    Ok(()) => nt!("Sent. Check Telegram.").into(),
                                    Err(e) => e,
                                },
                            );
                            ctx.request_repaint();
                        });
                    }
                    Err(e) => set(&page.telegram_status, e),
                }
            }
            status_line(ui, t, &page.telegram_status);
        });
    }

    fn email_settings(&mut self, ui: &mut Ui, t: &Theme, page: &mut NotifyPage) {
        let rows = [
            (tr("SMTP server"), "smtp.gmail.com"),
            (tr("Port"), "587"),
            (tr("Your address"), "you@example.com"),
            (tr("Send to"), "you@example.com"),
        ];
        for (k, (label, hint)) in rows.iter().enumerate() {
            form_row(ui, t, label, |ui| {
                ui.add(
                    widgets::field(&mut page.email[k])
                        .hint_text(*hint)
                        .desired_width(FIELD_W),
                );
            });
        }
        form_row(ui, t, tr("Password"), |ui| {
            let hint = if page.has_password {
                widgets::saved_secret(ui)
            } else {
                egui::RichText::new(tr("An app password, not your login"))
            };
            ui.add(
                widgets::field(&mut page.email_password)
                    .password(true)
                    .hint_text(hint)
                    .desired_width(FIELD_W),
            )
            .on_hover_text(tr(
                "Gmail, Outlook and most providers need an app password: make one in your account's security settings.",
            ));
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if widgets::secondary(ui, tr("Save")).clicked() {
                let password = !page.email_password.trim().is_empty();
                match page.save_email(self) {
                    Ok(()) if password => set(&page.email_status, nt!("Saved in your keychain.")),
                    Ok(()) => set(&page.email_status, nt!("Saved.")),
                    Err(e) => set(&page.email_status, e),
                }
            }
            if widgets::secondary(ui, tr("Send a test email")).clicked() {
                match page.save_email(self) {
                    Ok(()) => match (self.email_to(), opentern_core::secrets::get(EMAIL_PASSWORD)) {
                        (Some(to), Some(pw)) => {
                            set(&page.email_status, nt!("Sending"));
                            let (status, ctx) = (page.email_status.clone(), ui.ctx().clone());
                            let _ = std::thread::Builder::new().name("test-email".into()).spawn(move || {
                                let r = crate::alerts::send_email(&to, &pw, "Opentern test", "Email alerts work.");
                                set(
                                    &status,
                                    match r {
                                        Ok(()) => nt!("Sent. Check your inbox.").into(),
                                        Err(e) => e.replace(&pw, "…"),
                                    },
                                );
                                ctx.request_repaint();
                            });
                        }
                        _ => set(&page.email_status, nt!("Fill in every field first.")),
                    },
                    Err(e) => set(&page.email_status, e),
                }
            }
            status_line(ui, t, &page.email_status);
        });
    }
}

/// The tones, by name.
pub(crate) fn tone_picker(ui: &mut Ui, id: &str, tone: &mut Tone) -> bool {
    let mut changed = false;
    widgets::combo(id)
        .width(200.0)
        .selected_text(tr(tone.name()))
        .show_ui(ui, |ui| {
            for x in Tone::ALL {
                changed |= widgets::option_value(ui, tone, x, tr(x.name())).changed();
            }
        });
    changed
}

#[cfg(test)]
mod tests {
    use crate::drive::Driver;
    use crate::settings::Cat;

    #[test]
    fn notifications_come_after_shortcuts_and_hold_the_alert_settings() {
        let i = |c: Cat| Cat::ALL.iter().position(|x| *x == c).unwrap();
        assert_eq!(i(Cat::Notifications), i(Cat::Shortcuts) + 1);
        let mut d = Driver::new("settings-notifications");
        d.app.open_settings(Cat::General);
        d.frame(vec![]);
        let texts = d.texts().join("\n");
        assert!(
            !texts.contains("When Opentern is closed"),
            "moved out of General: {texts}"
        );
        d.app.open_settings(Cat::Notifications);
        d.frame(vec![]);
        d.frame(vec![]);
        let texts = d.texts().join("\n");
        for want in [
            "Tone",
            "Repeat",
            "Volume",
            "Until I stop it",
            "When Opentern is closed",
            "Keep checking, even after your computer restarts",
            "Bot token",
            "SMTP server",
        ] {
            assert!(texts.contains(want), "{want} missing: {texts}");
        }
        // The default sound: a calm tone, until stopped.
        let spec = crate::sound::defaults(&d.app.store);
        assert_eq!(spec.tone, crate::sound::Tone::Chime);
        assert_eq!(spec.repeat, crate::sound::Repeat::Until);
    }

    /// A saved token or password shows as a filled box's dots, never the
    /// secret and no "saved in your keychain" line.
    #[test]
    fn a_saved_secret_shows_as_dots() {
        let mut d = Driver::new("settings-saved-secret");
        d.app.open_settings(Cat::Notifications);
        d.frame(vec![]);
        {
            let n = d.app.settings.as_mut().unwrap().notify.as_mut().unwrap();
            n.has_token = true;
            n.has_password = true;
        }
        d.frame(vec![]);
        d.frame(vec![]);
        let texts = d.texts().join("\n");
        assert!(texts.contains(&"•".repeat(24)), "{texts}");
        assert!(
            !texts.contains("From @BotFather") && !texts.contains("keychain"),
            "{texts}"
        );
    }
}
