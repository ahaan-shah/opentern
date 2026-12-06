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

pub const ALPACA_SIP: &str = "alpaca_sip";
pub const OANDA_ACCOUNT: &str = "oanda_account";
pub const OANDA_LIVE: &str = "oanda_live";
pub const IBKR_URL: &str = "ibkr_url";
/// The proxy's address, without its password (`opentern_core::net`).
pub const PROXY: &str = "proxy";
/// The non-secret provider settings.
pub const SETTINGS: [&str; 4] = [ALPACA_SIP, OANDA_ACCOUNT, OANDA_LIVE, IBKR_URL];

/// Each checked provider and what's wrong with it, if anything.
type Checked = Vec<(Keyed, Option<Problem>)>;

pub struct Providers {
    alpaca_key: String,
    alpaca_secret: String,
    alpaca_sip: bool,
    oanda_token: String,
    oanda_account: String,
    oanda_live: bool,
    upstox_token: String,
    ibkr_on: bool,
    ibkr_url: String,
    /// The proxy typed (its password shows only as saved).
    proxy: String,
    proxy_password: bool,
    /// The address as saved (only that one is checked for answering).
    saved_proxy: String,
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
    let alpaca = match (secrets::get(keys::ALPACA_KEY), secrets::get(keys::ALPACA_SECRET)) {
        (Some(k), Some(s)) => Some((k, s, get(ALPACA_SIP).as_deref() == Some("1"))),
        _ => None,
    };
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
        let proxy = self.store.value(PROXY).filter(|p| p.contains('@'));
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
            secrets::get(keys::ALPACA_KEY).is_some(),
            secrets::get(keys::ALPACA_SECRET).is_some(),
            secrets::get(keys::OANDA_TOKEN).is_some(),
            secrets::get(keys::UPSTOX_TOKEN).is_some(),
        ];
        Providers {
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
            proxy: v(PROXY),
            saved_proxy: v(PROXY),
            proxy_password: v(PROXY).contains('@') && secrets::get(keys::PROXY_PASSWORD).is_some(),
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
            (Problem::Unreachable, _) => trf!("Can't reach {name}. Check your connection or proxy."),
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
        super::section_beta(ui, t, tr("Alpaca · US stocks"));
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
        super::section_caps(ui, t, tr("Proxy"));
        let proxy_tip = tr(
            "For networks that block the data sources. Every connection goes through it; one that doesn't \
             answer stops loading rather than connecting directly. Leave it empty to use your computer's \
             proxy, if it has one, while it answers.",
        );
        let pass = self.proxy_password;
        form_row(ui, t, tr("Address"), &mut |ui| {
            let hint = if pass {
                tr("Password saved in your keychain")
            } else {
                "socks5://127.0.0.1:7890"
            };
            ui.add(
                crate::widgets::field(&mut self.proxy)
                    .hint_text(hint)
                    .desired_width(ui.available_width().min(260.0)),
            )
            .on_hover_text(proxy_tip);
        });
        // What connections go through now.
        let typed = self.proxy.trim();
        let line = if typed.is_empty() {
            match opentern_core::net::system_now() {
                Some(u) => match opentern_core::net::answering_now(&u) {
                    Some(true) => Some((trf!("Using your computer's proxy: {u}"), t.text3)),
                    Some(false) => Some((
                        trf!("Your computer's proxy ({u}) isn't answering: connecting directly"),
                        t.text3,
                    )),
                    None => None,
                },
                None => None,
            }
        } else if typed == self.saved_proxy.as_str() && opentern_core::net::answering_now(typed) == Some(false) {
            Some((tr("The proxy isn't answering").to_string(), t.warn))
        } else {
            None
        };
        if line.is_none() && (!typed.is_empty() || opentern_core::net::system_now().is_some()) {
            // An answer is on its way from the background check.
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        }
        if let Some((text, color)) = line {
            ui.label(egui::RichText::new(text).color(color).size(11.5));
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
            self.alpaca_key.clone(),
            self.alpaca_secret.clone(),
            self.oanda_token.clone(),
            self.upstox_token.clone(),
        );
        self.fields(ui, t);
        if before
            != (
                self.alpaca_key.clone(),
                self.alpaca_secret.clone(),
                self.oanda_token.clone(),
                self.upstox_token.clone(),
            )
        {
            self.saved = false;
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

    fn save(&mut self, app: &mut App) -> Result<(), String> {
        let put = |k: &str, v: &str| secrets::set(k, v.trim()).map_err(|e| msg!("Couldn't save to your keychain: {e}"));
        if !self.alpaca_key.trim().is_empty() {
            put(keys::ALPACA_KEY, &self.alpaca_key)?;
        }
        if !self.alpaca_secret.trim().is_empty() {
            put(keys::ALPACA_SECRET, &self.alpaca_secret)?;
        }
        if !self.oanda_token.trim().is_empty() {
            put(keys::OANDA_TOKEN, &self.oanda_token)?;
        }
        if !self.upstox_token.trim().is_empty() {
            put(keys::UPSTOX_TOKEN, &self.upstox_token)?;
        }
        let proxy = self.proxy.trim().to_string();
        if !proxy.is_empty() && opentern_core::net::parse(&proxy).is_none() {
            return Err(nt!("Use an address like socks5://127.0.0.1:7890 or http://127.0.0.1:7890").into());
        }
        let url = if self.ibkr_on { self.ibkr_url.trim() } else { "" };
        if self.ibkr_on && !url.starts_with("http") {
            return Err(nt!("The gateway URL should look like https://localhost:5000").into());
        }
        let flag = |b: bool| if b { "1" } else { "0" };
        for (k, v) in [
            (ALPACA_SIP, flag(self.alpaca_sip)),
            (OANDA_ACCOUNT, self.oanda_account.trim()),
            (OANDA_LIVE, flag(self.oanda_live)),
            (IBKR_URL, url),
        ] {
            app.store.set_value(k, v).map_err(|e| msg!("Couldn't save: {e}"))?;
        }
        // The proxy: its address in settings, a password in the keychain
        // (kept when the address is typed again without it).
        let (address, password) = opentern_core::net::split_password(&proxy);
        let address = if proxy.is_empty() { String::new() } else { address };
        let password = match password {
            Some(p) => {
                put(keys::PROXY_PASSWORD, &p)?;
                Some(p)
            }
            None if address.contains('@') => secrets::get(keys::PROXY_PASSWORD),
            None => {
                put(keys::PROXY_PASSWORD, "")?;
                None
            }
        };
        app.store
            .set_value(PROXY, &address)
            .map_err(|e| msg!("Couldn't save: {e}"))?;
        let full = match &password {
            Some(p) => opentern_core::net::join_password(&address, p),
            None => address.clone(),
        };
        opentern_core::net::set_typed(Some(&full));
        self.proxy = address.clone();
        self.proxy_password = password.is_some();
        self.saved_proxy = address;
        // New keys take effect at once: hand them over and reopen the chart.
        let c = load_credentials(&app.provider_settings());
        app.hub.send(opentern_data::Request::Credentials(c));
        app.open_chart_data();
        if app.key_checks() {
            self.check_due = Some(app.provider_settings());
        }
        Ok(())
    }
}
