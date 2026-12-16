//! Settings → Data providers: keys for the sources that need an account.
//! Secrets go to the OS keychain; the rest (account ids, URLs, flags) to
//! the workspace settings. Each section says where to get its key.

use super::{Done, frame};
use crate::app::App;
use crate::i18n::{msg, nt, tr, trf, trm};
use crate::theme::Theme;
use egui::Ui;
use opentern_core::secrets;
use opentern_data::Credentials;
use opentern_data::check::{Keyed, Problem};
use opentern_data::creds::keys;
use std::sync::{Arc, Mutex};

const US_SOURCE: &str = "us_stock_source";
pub const ALPACA_SIP: &str = "alpaca_sip";
pub const OANDA_ACCOUNT: &str = "oanda_account";
pub const OANDA_LIVE: &str = "oanda_live";
pub const IBKR_URL: &str = "ibkr_url";
/// The non-secret provider settings.
pub const SETTINGS: [&str; 5] = [US_SOURCE, ALPACA_SIP, OANDA_ACCOUNT, OANDA_LIVE, IBKR_URL];

#[derive(Clone, Copy, Debug, PartialEq)]
enum UsSource {
    Auto,
    Yahoo,
    Alpaca,
}

impl UsSource {
    fn parse(value: &str) -> Self {
        match value {
            "yahoo" => Self::Yahoo,
            "alpaca" => Self::Alpaca,
            _ => Self::Auto,
        }
    }

    fn value(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Yahoo => "yahoo",
            Self::Alpaca => "alpaca",
        }
    }

    fn credentials(self, sip: bool, read: impl Fn(&str) -> Option<String>) -> Option<(String, String, bool)> {
        if self == Self::Yahoo {
            return None;
        }
        Some((read(keys::ALPACA_KEY)?, read(keys::ALPACA_SECRET)?, sip))
    }
}

/// Each checked provider and what's wrong with it, if anything.
type Checked = Vec<(Keyed, Option<Problem>)>;

pub struct Providers {
    us_source: UsSource,
    alpaca_key: String,
    alpaca_secret: String,
    alpaca_sip: bool,
    oanda_token: String,
    oanda_account: String,
    oanda_live: bool,
    upstox_token: String,
    ibkr_on: bool,
    ibkr_url: String,
    /// Which secrets are already saved (fields stay empty: paste to replace).
    have: [bool; 4],
    error: String,
    /// Saved from the Settings page (shows "Saved.").
    saved: bool,
    /// The settings to check the keys with, when a check is due: on
    /// opening and after Save (`opentern_data::check`).
    check_due: Option<Vec<(String, Option<String>)>>,
    /// What the last check found (filled by its thread).
    checks: Arc<Mutex<Checked>>,
}

/// The credentials in the keychain and settings (call off the UI thread:
/// a locked keychain may ask to be unlocked).
pub fn load_credentials(settings: &[(String, Option<String>)]) -> Credentials {
    let get = |k: &str| settings.iter().find(|(n, _)| n == k).and_then(|(_, v)| v.clone());
    let source = UsSource::parse(&get(US_SOURCE).unwrap_or_default());
    let alpaca = source.credentials(get(ALPACA_SIP).as_deref() == Some("1"), secrets::get);
    let oanda = match (secrets::get(keys::OANDA_TOKEN), get(OANDA_ACCOUNT)) {
        (Some(t), Some(a)) if !a.is_empty() => Some((t, a, get(OANDA_LIVE).as_deref() == Some("1"))),
        _ => None,
    };
    Credentials {
        alpaca,
        oanda,
        upstox: secrets::get(keys::UPSTOX_TOKEN),
        ibkr: get(IBKR_URL).filter(|u| !u.is_empty()),
    }
}

impl App {
    /// The non-secret provider settings, to read with the keychain.
    pub(crate) fn provider_settings(&self) -> Vec<(String, Option<String>)> {
        SETTINGS.iter().map(|k| (k.to_string(), self.store.value(k))).collect()
    }

    /// Reads the keys (on a background thread) and hands them to the hub.
    pub(crate) fn send_credentials(&self) {
        let settings = self.provider_settings();
        let tx = self.hub.sender();
        let proxy = self.store.value(super::proxy::PROXY).filter(|p| p.contains('@'));
        let _ = std::thread::Builder::new().name("credentials".into()).spawn(move || {
            if std::env::var_os("OPENTERN_HEADLESS").is_some() {
                return;
            }
            if let Some(p) = proxy
                && let Some(pass) = secrets::get(keys::PROXY_PASSWORD)
            {
                opentern_core::net::set_typed(Some(&opentern_core::net::join_password(&p, &pass)));
            }
            let c = load_credentials(&settings);
            let _ = tx.send(opentern_data::Request::Credentials(c));
        });
    }

    pub(crate) fn open_providers(&mut self) {
        self.modal = Some(super::Modal::Providers(Box::new(self.providers_form())));
    }

    /// The providers form, filled from the keychain and settings.
    pub(crate) fn providers_form(&self) -> Providers {
        let v = |k: &str| self.store.value(k).unwrap_or_default();
        let have = [
            keys::ALPACA_KEY,
            keys::ALPACA_SECRET,
            keys::OANDA_TOKEN,
            keys::UPSTOX_TOKEN,
        ]
        .map(|key| self.key_checks() && secrets::get(key).is_some());
        Providers {
            us_source: UsSource::parse(&v(US_SOURCE)),
            alpaca_key: String::new(),
            alpaca_secret: String::new(),
            alpaca_sip: v(ALPACA_SIP) == "1",
            oanda_token: String::new(),
            oanda_account: v(OANDA_ACCOUNT),
            oanda_live: v(OANDA_LIVE) == "1",
            upstox_token: String::new(),
            ibkr_on: !v(IBKR_URL).is_empty(),
            ibkr_url: if v(IBKR_URL).is_empty() {
                "https://localhost:5000".into()
            } else {
                v(IBKR_URL)
            },
            have,
            error: String::new(),
            saved: false,
            check_due: self.key_checks().then(|| self.provider_settings()),
            checks: Default::default(),
        }
    }

    /// Whether keys are checked against the services (not in demo mode,
    /// which fetches nothing, nor in headless runs).
    fn key_checks(&self) -> bool {
        !self.demo && std::env::var_os("OPENTERN_HEADLESS").is_none()
    }
}

fn secret_field(ui: &mut Ui, value: &mut String, saved: bool, hint: &str) {
    let hint = if saved {
        tr("Saved in your keychain (paste to replace)")
    } else {
        hint
    };
    ui.add(
        crate::widgets::field(value)
            .password(true)
            .hint_text(hint)
            .desired_width(ui.available_width().min(260.0)),
    );
}

fn note(ui: &mut Ui, t: &Theme, text: &str) {
    ui.label(egui::RichText::new(text).color(t.text3).size(11.5));
}

impl Providers {
    pub fn show(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) -> Done {
        let mut done = Done::Keep;
        // Room for the title, the note above the fields, an error and the
        // buttons; the fields scroll on short windows.
        let error = if self.error.is_empty() { 0.0 } else { 26.0 };
        let max_h = (ui.ctx().content_rect().height() - 270.0 - error).max(200.0);
        let close = frame(ui, t, tr("Data providers"), 480.0, |ui| {
            note(
                ui,
                t,
                tr(
                    "Crypto (Binance, Bybit, OKX, Coinbase, Kraken) and Yahoo need nothing. Add a key to use a source \
                 that needs an account. Keys stay in your system keychain.",
                ),
            );
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height(max_h)
                .show(ui, |ui| self.fields(ui, t));
            if !self.error.is_empty() {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(trm(&self.error)).color(t.neg));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::widgets::primary(ui, tr("Save")).clicked() {
                        match self.save(app) {
                            Ok(()) => done = Done::Close,
                            Err(e) => self.error = e,
                        }
                    }
                    if crate::widgets::secondary(ui, tr("Cancel")).clicked() {
                        done = Done::Close;
                    }
                });
            });
        });
        if close {
            done = Done::Close;
        }
        done
    }

    /// Starts a due key check on its own thread (reading the keychain
    /// there too); the form shows what it finds.
    fn start_check(&mut self, ctx: &egui::Context) {
        let Some(settings) = self.check_due.take() else { return };
        let (out, ctx) = (self.checks.clone(), ctx.clone());
        out.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let _ = std::thread::Builder::new().name("key-check".into()).spawn(move || {
            let found = opentern_data::check::check_all(&load_credentials(&settings));
            *out.lock().unwrap_or_else(|e| e.into_inner()) = found;
            ctx.request_repaint();
        });
    }

    /// What's wrong with a provider's key, under its section; nothing when
    /// it's fine or unchecked.
    fn problem(&self, ui: &mut Ui, t: &Theme, which: Keyed) {
        let found = self.checks.lock().unwrap_or_else(|e| e.into_inner());
        let Some((_, Some(p))) = found.iter().find(|(k, _)| *k == which) else {
            return;
        };
        let name = which.name();
        let text = match (p, which) {
            (Problem::Refused, Keyed::Upstox) => {
                tr("Upstox refused the token. It lasts until the next morning: paste a new one.").to_string()
            }
            (Problem::Refused, _) => trf!("{name} refused the key. Check it and save again."),
            (Problem::Unreachable, Keyed::Ibkr) => tr("Can't reach the IBKR gateway. Start it and log in.").to_string(),
            (Problem::Unreachable, _) => {
                trf!("Can't reach {name}. Check your connection or proxy (Settings → General).")
            }
            (Problem::NotLoggedIn, _) => {
                tr("The IBKR gateway isn't logged in. Log in to it in your browser.").to_string()
            }
            (Problem::Other(m), _) => trm(m).to_string(),
        };
        ui.label(egui::RichText::new(text).color(t.neg).size(11.5));
    }

    /// The form's sections (shared by the dialog and the Settings page).
    fn fields(&mut self, ui: &mut Ui, t: &Theme) {
        self.start_check(ui.ctx());
        // Labels take less room when the form is narrow (Settings beside
        // the widget panel in a small window).
        let lw = (ui.available_width() * 0.36).clamp(110.0, 170.0);
        let form_row = |ui: &mut Ui, t: &Theme, label: &str, control: &mut dyn FnMut(&mut Ui)| {
            super::form_row_w(ui, t, lw, label, |ui| control(ui))
        };
        super::section_beta(ui, t, tr("US stocks"));
        let auto = if self.has_alpaca_keys() { "Alpaca" } else { "Yahoo" };
        form_row(ui, t, tr("Source"), &mut |ui| {
            let automatic = format!("{} ({auto})", tr("Auto"));
            let label = |source| match source {
                UsSource::Auto => automatic.as_str(),
                UsSource::Yahoo => "Yahoo",
                UsSource::Alpaca => "Alpaca",
            };
            crate::widgets::combo("us-stock-source")
                .width(ui.available_width().min(220.0))
                .selected_text(label(self.us_source))
                .show_ui(ui, |ui| {
                    for value in [UsSource::Auto, UsSource::Yahoo, UsSource::Alpaca] {
                        crate::widgets::option_value(ui, &mut self.us_source, value, label(value));
                    }
                });
        });
        if self.us_source != UsSource::Yahoo {
            note(
                ui,
                t,
                tr("Free real-time prices (IEX). Keys: app.alpaca.markets → API keys."),
            );
            form_row(ui, t, tr("Key ID"), &mut |ui| {
                secret_field(ui, &mut self.alpaca_key, self.have[0], "PK…")
            });
            form_row(ui, t, tr("Secret key"), &mut |ui| {
                secret_field(ui, &mut self.alpaca_secret, self.have[1], "")
            });
            form_row(ui, t, tr("Feed"), &mut |ui| {
                crate::widgets::checkbox(ui, &mut self.alpaca_sip, tr("My plan includes SIP"))
                    .on_hover_text(tr("SIP: prices from all US exchanges, not just IEX"));
            });
            self.problem(ui, t, Keyed::Alpaca);
        }
        super::section_beta(ui, t, tr("OANDA · forex and CFDs"));
        note(
            ui,
            t,
            tr("Token: OANDA → My Services → Manage API Access. Use symbols like OANDA:EURUSD."),
        );
        form_row(ui, t, tr("API token"), &mut |ui| {
            secret_field(ui, &mut self.oanda_token, self.have[2], "")
        });
        form_row(ui, t, tr("Account ID"), &mut |ui| {
            ui.add(
                crate::widgets::field(&mut self.oanda_account)
                    .hint_text("101-…")
                    .desired_width(ui.available_width().min(260.0)),
            );
        });
        form_row(ui, t, tr("Account"), &mut |ui| {
            crate::widgets::radio(ui, &mut self.oanda_live, false, tr("Practice"));
            crate::widgets::radio(ui, &mut self.oanda_live, true, tr("Live"));
        });
        self.problem(ui, t, Keyed::Oanda);
        super::section_beta(ui, t, tr("Upstox · NSE and BSE"));
        note(
            ui,
            t,
            tr(
                "Real-time Indian prices with an Upstox account. Make an app at upstox.com/developer and paste \
                 its access token (it lasts until the next morning).",
            ),
        );
        form_row(ui, t, tr("Access token"), &mut |ui| {
            secret_field(ui, &mut self.upstox_token, self.have[3], "")
        });
        self.problem(ui, t, Keyed::Upstox);
        super::section_beta(ui, t, tr("Interactive Brokers"));
        note(
            ui,
            t,
            tr(
                "Run IBKR's Client Portal gateway and log in; then use symbols like IBKR:AAPL. Needs IBKR \
                 market-data subscriptions.",
            ),
        );
        form_row(ui, t, tr("Use the gateway"), &mut |ui| {
            crate::widgets::checkbox(ui, &mut self.ibkr_on, "");
        });
        if self.ibkr_on {
            form_row(ui, t, tr("Gateway URL"), &mut |ui| {
                ui.add(crate::widgets::field(&mut self.ibkr_url).desired_width(ui.available_width().min(260.0)));
            });
            self.problem(ui, t, Keyed::Ibkr);
        }
    }

    /// The Settings page's version: no frame, Save in line.
    pub fn page(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) {
        note(
            ui,
            t,
            tr(
                "Crypto (Binance, Bybit, OKX, Coinbase, Kraken) and Yahoo need nothing. Add a key to use a source \
             that needs an account. Keys stay in your system keychain.",
            ),
        );
        let before = (
            self.us_source,
            self.alpaca_sip,
            self.alpaca_key.clone(),
            self.alpaca_secret.clone(),
            self.oanda_token.clone(),
            self.upstox_token.clone(),
        );
        self.fields(ui, t);
        if before
            != (
                self.us_source,
                self.alpaca_sip,
                self.alpaca_key.clone(),
                self.alpaca_secret.clone(),
                self.oanda_token.clone(),
                self.upstox_token.clone(),
            )
        {
            self.saved = false;
            self.error.clear();
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if crate::widgets::primary(ui, tr("Save")).clicked() {
                match self.save(app) {
                    Ok(()) => {
                        self.saved = true;
                        self.error.clear();
                    }
                    Err(e) => self.error = e,
                }
            }
            if !self.error.is_empty() {
                ui.label(egui::RichText::new(trm(&self.error)).color(t.neg));
            } else if self.saved {
                ui.label(egui::RichText::new(tr("Saved.")).color(t.text3));
            }
        });
    }

    fn has_alpaca_keys(&self) -> bool {
        (self.have[0] || !self.alpaca_key.trim().is_empty()) && (self.have[1] || !self.alpaca_secret.trim().is_empty())
    }

    fn save(&mut self, app: &mut App) -> Result<(), String> {
        if self.us_source == UsSource::Alpaca && !self.has_alpaca_keys() {
            return Err(nt!("Enter the Alpaca key ID and secret key.").into());
        }
        let put = |k: &str, v: &str| secrets::set(k, v.trim()).map_err(|e| msg!("Couldn't save to your keychain: {e}"));
        if self.us_source != UsSource::Yahoo && !self.alpaca_key.trim().is_empty() {
            put(keys::ALPACA_KEY, &self.alpaca_key)?;
            self.have[0] = true;
            self.alpaca_key.clear();
        }
        if self.us_source != UsSource::Yahoo && !self.alpaca_secret.trim().is_empty() {
            put(keys::ALPACA_SECRET, &self.alpaca_secret)?;
            self.have[1] = true;
            self.alpaca_secret.clear();
        }
        if !self.oanda_token.trim().is_empty() {
            put(keys::OANDA_TOKEN, &self.oanda_token)?;
        }
        if !self.upstox_token.trim().is_empty() {
            put(keys::UPSTOX_TOKEN, &self.upstox_token)?;
        }
        let url = if self.ibkr_on { self.ibkr_url.trim() } else { "" };
        if self.ibkr_on && !url.starts_with("http") {
            return Err(nt!("The gateway URL should look like https://localhost:5000").into());
        }
        let flag = |b: bool| if b { "1" } else { "0" };
        for (k, v) in [
            (US_SOURCE, self.us_source.value()),
            (ALPACA_SIP, flag(self.alpaca_sip)),
            (OANDA_ACCOUNT, self.oanda_account.trim()),
            (OANDA_LIVE, flag(self.oanda_live)),
            (IBKR_URL, url),
        ] {
            app.store.set_value(k, v).map_err(|e| msg!("Couldn't save: {e}"))?;
        }
        // New keys take effect at once: hand them over and reopen the chart.
        if app.key_checks() {
            let settings = app.provider_settings();
            let c = load_credentials(&settings);
            app.hub.send(opentern_data::Request::Credentials(c));
            app.open_chart_data();
            self.check_due = Some(settings);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn us_source_save_requires_a_complete_pair_only_for_alpaca() {
        let mut d = crate::drive::Driver::new("us-stock-source");
        let mut form = d.app.providers_form();
        assert_eq!(form.us_source, UsSource::Auto);
        form.us_source = UsSource::Alpaca;
        form.alpaca_key = "example".into();
        assert!(form.save(&mut d.app).is_err());
        assert!(d.app.store.value(US_SOURCE).is_none());
        form.us_source = UsSource::Yahoo;
        form.save(&mut d.app).unwrap();
        assert_eq!(d.app.providers_form().us_source, UsSource::Yahoo);
        let mut form = d.app.providers_form();
        form.have[0..2].fill(true);
        form.us_source = UsSource::Alpaca;
        form.save(&mut d.app).unwrap();
        assert_eq!(d.app.providers_form().us_source, UsSource::Alpaca);
    }

    #[test]
    fn us_source_preserves_auto_and_can_skip_saved_keys() {
        let keys = |name: &str| Some(name.to_string());
        let expected = Some((keys::ALPACA_KEY.to_string(), keys::ALPACA_SECRET.to_string(), true));
        for source in [UsSource::Auto, UsSource::Yahoo, UsSource::Alpaca] {
            assert_eq!(UsSource::parse(source.value()), source);
        }
        for value in ["", "unknown", "auto", "alpaca"] {
            assert_eq!(UsSource::parse(value).credentials(true, keys), expected);
        }
        assert!(UsSource::Auto.credentials(false, |_| None).is_none());
        assert!(
            UsSource::Auto
                .credentials(false, |k| (k == keys::ALPACA_KEY).then(String::new))
                .is_none()
        );
        assert!(
            UsSource::Yahoo
                .credentials(true, |_| panic!("read inactive credentials"))
                .is_none()
        );
    }
}
