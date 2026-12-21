//! Settings → Data providers: where each market's prices come from, then
//! each market's sources that need an account. Secrets go to the OS
//! keychain; the rest (sources, account ids, URLs, flags) to the
//! workspace settings. Each section says where to get its key.

use crate::app::App;
use crate::i18n::{msg, nt, tr, trf, trm};
use crate::theme::Theme;
use crate::widgets as w;
use egui::Ui;
use opentern_core::secrets;
use opentern_data::Credentials;
use opentern_data::check::{Keyed, Problem};
use opentern_data::creds::{Market, Source, keys};
use std::sync::{Arc, Mutex};

pub const ALPACA_SIP: &str = "alpaca_sip";
pub const OANDA_ACCOUNT: &str = "oanda_account";
pub const OANDA_LIVE: &str = "oanda_live";
pub const IBKR_URL: &str = "ibkr_url";
/// The non-secret provider settings.
pub const SETTINGS: [&str; 7] = [
    Market::Us.setting(),
    Market::India.setting(),
    Market::Forex.setting(),
    ALPACA_SIP,
    OANDA_ACCOUNT,
    OANDA_LIVE,
    IBKR_URL,
];

/// The sources whose keys can be removed, as indexes into `forget`.
const KEYED: [Source; 3] = [Source::Alpaca, Source::Oanda, Source::Upstox];

fn keyed_index(s: Source) -> Option<usize> {
    KEYED.iter().position(|k| *k == s)
}

/// A source's place in `Providers::snapshot`'s settings.
fn setting_index(s: Source) -> Option<usize> {
    match s {
        Source::Alpaca => Some(0),
        Source::Oanda => Some(1),
        Source::Upstox => Some(2),
        Source::Ibkr => Some(3),
        Source::Auto | Source::Yahoo => None,
    }
}

/// Each checked provider and what's wrong with it, if anything.
type Checked = Vec<(Keyed, Option<Problem>)>;

/// A market's Test: its source's two latest daily bars.
enum Probe {
    Idle,
    Running(std::sync::mpsc::Receiver<Result<(), String>>),
    Done(Result<(), String>),
}

pub struct Providers {
    can_check: bool,
    /// Each market's pick (`Market::ALL`'s order).
    sources: [Source; 3],
    probes: [Probe; 3],
    /// Saved keys to remove on Save (`KEYED`'s order); Undo until then.
    forget: [bool; 3],
    /// Markets that used a source whose keys are being removed: put back
    /// on Undo.
    restore: Vec<(Market, Source)>,
    alpaca_key: String,
    alpaca_secret: String,
    alpaca_sip: bool,
    oanda_token: String,
    oanda_account: String,
    oanda_live: bool,
    upstox_token: String,
    ibkr_on: bool,
    ibkr_url: String,
    /// Which secrets are already saved (their fields show dots; paste to replace).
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

fn market_index(m: Market) -> usize {
    Market::ALL.iter().position(|x| *x == m).unwrap_or(0)
}

/// A market's name in Settings.
fn market_name(m: Market) -> &'static str {
    match m {
        Market::Us => tr("US stocks"),
        Market::India => tr("Indian stocks"),
        Market::Forex => tr("Forex"),
    }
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
    let mut c = Credentials {
        alpaca,
        oanda,
        upstox: secrets::get(keys::UPSTOX_TOKEN),
        ibkr: get(IBKR_URL).filter(|u| !u.is_empty()),
        ..Default::default()
    };
    for m in Market::ALL {
        c.set_source(m, Source::parse(&get(m.setting()).unwrap_or_default()));
    }
    c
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
            can_check: self.key_checks(),
            sources: Market::ALL.map(|m| Source::parse(&v(m.setting()))),
            probes: [Probe::Idle, Probe::Idle, Probe::Idle],
            forget: [false; 3],
            restore: Vec::new(),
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

fn secret_field(ui: &mut Ui, value: &mut String, saved: bool, hint: &str) -> bool {
    let hint = if saved {
        crate::widgets::saved_secret(ui)
    } else {
        egui::RichText::new(hint)
    };
    ui.add(
        crate::widgets::field(value)
            .password(true)
            .hint_text(hint)
            .desired_width(ui.available_width().min(260.0)),
    )
    .changed()
}

fn note(ui: &mut Ui, t: &Theme, text: &str) {
    ui.label(egui::RichText::new(text).color(t.text3).size(11.5));
}

/// One group of the form, on a card.
fn card(ui: &mut Ui, t: &Theme, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(t.card)
        .stroke(egui::Stroke::new(1.0, t.border.gamma_multiply(0.7)))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin {
            left: 16,
            right: 12,
            top: 10,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// A card's top: the source's name, and "Remove saved keys" at the right
/// when `removable`. True when that was pressed.
fn card_head(ui: &mut Ui, t: &Theme, name: &str, removable: bool) -> bool {
    let mut pressed = false;
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        ui.label(
            egui::RichText::new(name)
                .font(crate::theme::semibold(13.5))
                .color(t.text),
        );
        if removable {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                pressed = w::secondary(ui, tr("Remove saved keys")).clicked();
            });
        }
    });
    ui.add_space(2.0);
    pressed
}

impl Providers {
    /// Starts a due key check on its own thread (reading the keychain
    /// there too); the form shows what it finds.
    fn start_check(&mut self, ctx: &egui::Context) {
        let Some(settings) = self.check_due.take() else { return };
        self.checks = Default::default();
        let (out, ctx) = (self.checks.clone(), ctx.clone());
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

    /// Whether the form has what a source needs (unsaved edits
    /// included, keys about to be removed left out).
    fn ready(&self, src: Source) -> bool {
        let typed = |v: &String| !v.trim().is_empty();
        let kept = |s: Source| keyed_index(s).is_none_or(|i| !self.forget[i]);
        kept(src)
            && match src {
                Source::Auto | Source::Yahoo => true,
                Source::Alpaca => {
                    (self.have[0] || typed(&self.alpaca_key)) && (self.have[1] || typed(&self.alpaca_secret))
                }
                Source::Oanda => (self.have[2] || typed(&self.oanda_token)) && typed(&self.oanda_account),
                Source::Upstox => self.have[3] || typed(&self.upstox_token),
                Source::Ibkr => self.ibkr_on,
            }
    }

    /// The source a market's prices would come from with the form as it
    /// is: `Auto` resolved as the hub does.
    fn resolved(&self, m: Market) -> Source {
        match self.sources[market_index(m)] {
            Source::Auto => self.resolved_auto(m),
            s => s,
        }
    }

    /// What `Auto` stands for in a market with the form as it is.
    fn resolved_auto(&self, m: Market) -> Source {
        if self.ready(m.keyed()) {
            m.keyed()
        } else {
            Source::Yahoo
        }
    }

    /// What a source still needs, in its own words.
    fn needs(src: Source) -> &'static str {
        match src {
            Source::Alpaca => nt!("Enter the Alpaca key ID and secret key."),
            Source::Oanda => nt!("Enter the OANDA API token and account ID."),
            Source::Upstox => nt!("Enter the Upstox access token."),
            Source::Ibkr => nt!("Enable the IBKR gateway first."),
            Source::Auto | Source::Yahoo => "",
        }
    }

    /// The form's problems before Save or a Test: a picked source without
    /// what it needs, half a pair of keys, a gateway URL that isn't one.
    fn validate(&self) -> Result<(), String> {
        for src in self.sources {
            self.usable(src)?;
        }
        let typed = |v: &String| !v.trim().is_empty();
        if !self.forget[0] && (typed(&self.alpaca_key) || typed(&self.alpaca_secret)) && !self.ready(Source::Alpaca) {
            return Err(Self::needs(Source::Alpaca).into());
        }
        if !self.forget[1] && typed(&self.oanda_token) && !self.ready(Source::Oanda) {
            return Err(Self::needs(Source::Oanda).into());
        }
        if self.ibkr_on {
            self.gateway_url()?;
        }
        Ok(())
    }

    /// Whether a picked source has what it needs (`Auto` always does).
    fn usable(&self, src: Source) -> Result<(), String> {
        if src != Source::Auto && !self.ready(src) {
            return Err(Self::needs(src).into());
        }
        if src == Source::Ibkr {
            self.gateway_url()?;
        }
        Ok(())
    }

    fn gateway_url(&self) -> Result<(), String> {
        let url = self.ibkr_url.trim();
        let ok = ["https://", "http://"].iter().any(|prefix| {
            url.strip_prefix(prefix)
                .is_some_and(|s| !s.is_empty() && !s.starts_with('/'))
        });
        if ok {
            Ok(())
        } else {
            Err(nt!("The gateway URL should look like https://localhost:5000").into())
        }
    }

    /// Tests a market's source with the form as it is (typed keys used,
    /// saved ones read on the thread). An edit drops the receiver, so a
    /// slow reply can't vouch for different settings.
    fn test(&self, m: Market, ctx: egui::Context) -> Probe {
        let src = self.resolved(m);
        if let Err(e) = self.usable(src) {
            return Probe::Done(Err(e));
        }
        let typed = |v: &String| Some(v.trim().to_string()).filter(|v| !v.is_empty());
        let (key, secret, sip) = (typed(&self.alpaca_key), typed(&self.alpaca_secret), self.alpaca_sip);
        let (token, account, live) = (typed(&self.oanda_token), typed(&self.oanda_account), self.oanda_live);
        let upstox = typed(&self.upstox_token);
        let ibkr = self.ibkr_on.then(|| self.ibkr_url.trim().to_string());
        let (tx, rx) = std::sync::mpsc::channel();
        let started = std::thread::Builder::new().name("test-source".into()).spawn(move || {
            // Only the tested source's keys are read from the keychain.
            let saved = |typed: Option<String>, name: &str| typed.or_else(|| secrets::get(name));
            let mut c = Credentials::default();
            match src {
                Source::Alpaca => {
                    let k = saved(key, keys::ALPACA_KEY);
                    let s = saved(secret, keys::ALPACA_SECRET);
                    c.alpaca = k.zip(s).map(|(k, s)| (k, s, sip));
                }
                Source::Oanda => {
                    let t = saved(token, keys::OANDA_TOKEN);
                    c.oanda = t.zip(account).map(|(t, a)| (t, a, live));
                }
                Source::Upstox => c.upstox = saved(upstox, keys::UPSTOX_TOKEN),
                Source::Ibkr => c.ibkr = ibkr,
                Source::Auto | Source::Yahoo => {}
            }
            c.set_source(m, src);
            let _ = tx.send(opentern_data::hub::check_source(&c, m).map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
        match started {
            Ok(_) => Probe::Running(rx),
            Err(e) => Probe::Done(Err(e.to_string())),
        }
    }

    /// A market's row: its source, Test, and beside it what the test found
    /// (or what the picked source still needs).
    fn source_row(&mut self, ui: &mut Ui, t: &Theme, lw: f32, m: Market) {
        let i = market_index(m);
        if let Probe::Running(rx) = &self.probes[i] {
            match rx.try_recv() {
                Ok(r) => self.probes[i] = Probe::Done(r),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.probes[i] = Probe::Idle,
                Err(_) => {}
            }
        }
        let busy = matches!(self.probes[i], Probe::Running(_));
        let auto = trf!("Auto ({})", self.resolved_auto(m).name());
        let label = |src: Source| -> String {
            match src {
                Source::Auto => auto.clone(),
                s => s.name().to_string(),
            }
        };
        let shown = match &self.probes[i] {
            Probe::Done(Ok(())) => Some((tr("Prices received.").to_string(), t.pos)),
            Probe::Done(Err(e)) => Some((trm(e).to_string(), t.neg)),
            _ if self.sources[i] != Source::Auto && !self.ready(self.sources[i]) => {
                Some((tr(Self::needs(self.sources[i])).to_string(), t.text3))
            }
            _ => None,
        };
        let mut pick = self.sources[i];
        let mut test = false;
        super::form_row_w(ui, t, lw, market_name(m), |ui| {
            w::combo(("data-source", i))
                .width(ui.available_width().min(170.0))
                .selected_text(label(pick))
                .show_ui(ui, |ui| {
                    for src in m.sources() {
                        w::option_value(ui, &mut pick, *src, label(*src));
                    }
                });
            ui.add_space(6.0);
            let text = if busy { tr("Testing") } else { tr("Test") };
            test = w::button(ui, w::Kind::Secondary, self.can_check && !busy, None, text)
                .on_hover_text(trf!(
                    "Loads {} from this source",
                    m.sample().split(':').nth(1).unwrap_or_default()
                ))
                .clicked();
            if let Some((text, color)) = shown {
                // A service's error can be long: it wraps in what's left.
                ui.add_space(8.0);
                ui.add(egui::Label::new(egui::RichText::new(text).color(color).size(11.5)).wrap());
            }
        });
        self.sources[i] = pick;
        if test {
            self.probes[i] = self.test(m, ui.ctx().clone());
        }
    }

    /// A keyed source's card: its name (and "Remove saved keys" when it
    /// has some), then its fields; once Remove is pressed, the note that
    /// Save removes the keys, and Undo.
    fn keyed_card(&mut self, ui: &mut Ui, t: &Theme, src: Source, saved: bool, body: impl FnOnce(&mut Self, &mut Ui)) {
        let Some(i) = keyed_index(src) else { return };
        card(ui, t, |ui| {
            let remove = card_head(ui, t, src.name(), saved && !self.forget[i]);
            if remove {
                self.forget[i] = true;
                for m in Market::ALL {
                    let k = market_index(m);
                    if self.sources[k] == src {
                        self.restore.push((m, src));
                        self.sources[k] = Source::Auto;
                    }
                }
            }
            if !self.forget[i] {
                body(self, ui);
                return;
            }
            ui.horizontal_wrapped(|ui| {
                note(ui, t, &trf!("Save removes the {} keys from this computer.", src.name()));
                if w::secondary(ui, tr("Undo")).clicked() {
                    self.forget[i] = false;
                    let sources = &mut self.sources;
                    self.restore.retain(|(m, was)| {
                        if *was != src {
                            return true;
                        }
                        let k = market_index(*m);
                        if sources[k] == Source::Auto {
                            sources[k] = *was;
                        }
                        false
                    });
                }
            });
        });
    }

    /// The form: where each market's prices come from, then each market's
    /// sources that need an account (IBKR, for both stock markets, last).
    fn fields(&mut self, ui: &mut Ui, t: &Theme) {
        self.start_check(ui.ctx());
        let before = self.snapshot();
        // Labels take less room when the form is narrow (Settings beside
        // the widget panel in a small window).
        let lw = (ui.available_width() * 0.3).clamp(110.0, 160.0);
        let form_row = |ui: &mut Ui, t: &Theme, label: &str, control: &mut dyn FnMut(&mut Ui)| {
            super::form_row_w(ui, t, lw, label, |ui| control(ui))
        };
        super::section(ui, t, tr("Sources"));
        card(ui, t, |ui| {
            for m in Market::ALL {
                self.source_row(ui, t, lw, m);
            }
        });
        super::section(ui, t, tr("US stocks"));
        let saved = self.have[0] || self.have[1];
        self.keyed_card(ui, t, Source::Alpaca, saved, |me, ui| {
            note(
                ui,
                t,
                tr("Free real-time prices (IEX). Keys: app.alpaca.markets → API keys."),
            );
            form_row(ui, t, tr("Key ID"), &mut |ui| {
                secret_field(ui, &mut me.alpaca_key, me.have[0], "PK…");
            });
            form_row(ui, t, tr("Secret key"), &mut |ui| {
                secret_field(ui, &mut me.alpaca_secret, me.have[1], "");
            });
            form_row(ui, t, tr("Feed"), &mut |ui| {
                crate::widgets::checkbox(ui, &mut me.alpaca_sip, tr("My plan includes SIP"))
                    .on_hover_text(tr("SIP: prices from all US exchanges, not just IEX"));
            });
            me.problem(ui, t, Keyed::Alpaca);
        });
        super::section(ui, t, tr("Indian stocks"));
        let saved = self.have[3];
        self.keyed_card(ui, t, Source::Upstox, saved, |me, ui| {
            note(
                ui,
                t,
                tr(
                    "Real-time Indian prices with an Upstox account. Make an app at upstox.com/developer and paste \
                     its access token (it lasts until the next morning).",
                ),
            );
            form_row(ui, t, tr("Access token"), &mut |ui| {
                secret_field(ui, &mut me.upstox_token, me.have[3], "");
            });
            me.problem(ui, t, Keyed::Upstox);
        });
        super::section(ui, t, tr("Forex"));
        let saved = self.have[2];
        self.keyed_card(ui, t, Source::Oanda, saved, |me, ui| {
            note(
                ui,
                t,
                tr("Token: OANDA → My Services → Manage API Access. Use symbols like OANDA:EURUSD."),
            );
            form_row(ui, t, tr("API token"), &mut |ui| {
                secret_field(ui, &mut me.oanda_token, me.have[2], "");
            });
            form_row(ui, t, tr("Account ID"), &mut |ui| {
                ui.add(
                    crate::widgets::field(&mut me.oanda_account)
                        .hint_text("101-…")
                        .desired_width(ui.available_width().min(260.0)),
                );
            });
            form_row(ui, t, tr("Account"), &mut |ui| {
                crate::widgets::radio(ui, &mut me.oanda_live, false, tr("Practice"));
                crate::widgets::radio(ui, &mut me.oanda_live, true, tr("Live"));
            });
            me.problem(ui, t, Keyed::Oanda);
        });
        super::section(ui, t, tr("US and Indian stocks"));
        card(ui, t, |ui| {
            card_head(ui, t, "Interactive Brokers", false);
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
        });
        let after = self.snapshot();
        if after != before {
            self.saved = false;
            self.error.clear();
            // A test or a key check of other settings no longer says
            // anything: drop the results these edits touch.
            let touched = |src: Source| setting_index(src).is_some_and(|k| before.1[k] != after.1[k]);
            for i in 0..Market::ALL.len() {
                if before.0[i] != after.0[i] || touched(before.2[i]) || touched(after.2[i]) {
                    self.probes[i] = Probe::Idle;
                }
            }
            let mut checks = self.checks.lock().unwrap_or_else(|e| e.into_inner());
            checks.retain(|(k, _)| {
                let src = match k {
                    Keyed::Alpaca => Source::Alpaca,
                    Keyed::Oanda => Source::Oanda,
                    Keyed::Upstox => Source::Upstox,
                    Keyed::Ibkr => Source::Ibkr,
                };
                !touched(src)
            });
        }
    }

    /// The form's state for spotting edits: each market's pick, each
    /// source's settings (Alpaca, OANDA, Upstox, IBKR) and what each market
    /// resolves to.
    fn snapshot(&self) -> ([Source; 3], [String; 4], [Source; 3]) {
        let f = |b: bool| if b { "1" } else { "0" };
        (
            self.sources,
            [
                format!(
                    "{}\n{}\n{}\n{}",
                    self.alpaca_key,
                    self.alpaca_secret,
                    f(self.alpaca_sip),
                    f(self.forget[0])
                ),
                format!(
                    "{}\n{}\n{}\n{}",
                    self.oanda_token,
                    self.oanda_account,
                    f(self.oanda_live),
                    f(self.forget[1])
                ),
                format!("{}\n{}", self.upstox_token, f(self.forget[2])),
                format!("{}\n{}", f(self.ibkr_on), self.ibkr_url),
            ],
            Market::ALL.map(|m| self.resolved(m)),
        )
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
        self.fields(ui, t);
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

    /// Writes the keychain: typed keys saved, removed ones deleted.
    fn update_keys(&mut self, mut put: impl FnMut(&str, &str) -> Result<(), String>) -> Result<(), String> {
        let fields = [
            (0, keys::ALPACA_KEY, 0),
            (0, keys::ALPACA_SECRET, 1),
            (1, keys::OANDA_TOKEN, 2),
            (2, keys::UPSTOX_TOKEN, 3),
        ];
        for (group, key, have) in fields {
            let value = match have {
                0 => &mut self.alpaca_key,
                1 => &mut self.alpaca_secret,
                2 => &mut self.oanda_token,
                _ => &mut self.upstox_token,
            };
            let forget = self.forget[group];
            if forget || !value.trim().is_empty() {
                put(key, if forget { "" } else { value.trim() })?;
                self.have[have] = !forget;
                value.clear();
            }
        }
        if self.forget[0] {
            self.alpaca_sip = false;
        }
        if self.forget[1] {
            self.oanda_account.clear();
            self.oanda_live = false;
        }
        self.forget = [false; 3];
        self.restore.clear();
        Ok(())
    }

    fn save(&mut self, app: &mut App) -> Result<(), String> {
        self.validate()?;
        let put = |k: &str, v: &str| secrets::set(k, v.trim()).map_err(|e| msg!("Couldn't save to your keychain: {e}"));
        self.update_keys(put)?;
        let url = if self.ibkr_on { self.ibkr_url.trim() } else { "" };
        let flag = |b: bool| if b { "1" } else { "0" };
        let sources = Market::ALL.map(|m| (m.setting(), self.sources[market_index(m)].value()));
        for (k, v) in sources.into_iter().chain([
            (ALPACA_SIP, flag(self.alpaca_sip)),
            (OANDA_ACCOUNT, self.oanda_account.trim()),
            (OANDA_LIVE, flag(self.oanda_live)),
            (IBKR_URL, url),
        ]) {
            app.store.set_value(k, v).map_err(|e| msg!("Couldn't save: {e}"))?;
        }
        // New keys and sources take effect at once: hand them over and
        // reopen the chart.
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

    fn pick(form: &mut Providers, m: Market, src: Source) {
        form.sources[market_index(m)] = src;
    }

    /// A source picked without its keys isn't saved; with them, every
    /// market's pick is kept and read back.
    #[test]
    fn each_market_keeps_its_source() {
        let mut d = crate::drive::Driver::new("market-sources");
        let mut form = d.app.providers_form();
        assert_eq!(form.sources, [Source::Auto; 3]);
        for m in Market::ALL {
            assert_eq!(form.resolved(m), Source::Yahoo);
        }
        pick(&mut form, Market::Us, Source::Alpaca);
        form.alpaca_key = "example".into();
        assert!(form.save(&mut d.app).is_err());
        assert!(d.app.store.value(Market::Us.setting()).is_none());
        // Half a pair is refused under Auto too.
        pick(&mut form, Market::Us, Source::Auto);
        assert!(form.validate().is_err());
        form.alpaca_key.clear();
        pick(&mut form, Market::Us, Source::Yahoo);
        pick(&mut form, Market::India, Source::Yahoo);
        pick(&mut form, Market::Forex, Source::Oanda);
        assert!(form.validate().is_err(), "OANDA without a token");
        pick(&mut form, Market::Forex, Source::Yahoo);
        form.save(&mut d.app).unwrap();
        let back = d.app.providers_form();
        assert_eq!(back.sources, [Source::Yahoo; 3]);
        let c = load_credentials(&d.app.provider_settings());
        for m in Market::ALL {
            assert_eq!(c.source(m), Source::Yahoo);
        }
    }

    /// Auto follows the keys typed in the form, as the hub will.
    #[test]
    fn auto_follows_the_keys_in_the_form() {
        let d = crate::drive::Driver::new("market-auto");
        let mut form = d.app.providers_form();
        form.upstox_token = "token".into();
        assert_eq!(form.resolved(Market::India), Source::Upstox);
        form.oanda_token = "token".into();
        assert_eq!(form.resolved(Market::Forex), Source::Yahoo, "no account yet");
        form.oanda_account = "101-1".into();
        assert_eq!(form.resolved(Market::Forex), Source::Oanda);
        assert_eq!(form.resolved(Market::Us), Source::Yahoo);
        form.have[0..2].fill(true);
        assert_eq!(form.resolved(Market::Us), Source::Alpaca);
        form.forget[0] = true;
        assert_eq!(form.resolved(Market::Us), Source::Yahoo);
    }

    #[test]
    fn ibkr_needs_a_gateway() {
        let mut d = crate::drive::Driver::new("market-ibkr");
        let mut form = d.app.providers_form();
        pick(&mut form, Market::India, Source::Ibkr);
        assert!(form.save(&mut d.app).is_err());
        form.ibkr_on = true;
        form.ibkr_url = "https://".into();
        assert!(form.save(&mut d.app).is_err());
        form.ibkr_url = "https://localhost:5000".into();
        form.save(&mut d.app).unwrap();
        let back = d.app.providers_form();
        assert_eq!(back.sources[market_index(Market::India)], Source::Ibkr);
        assert!(back.ibkr_on);
    }

    /// Switching sources never touches the keychain; Remove deletes only
    /// that source's keys, and Undo puts the market's pick back.
    #[test]
    fn only_remove_deletes_saved_keys() {
        let d = crate::drive::Driver::new("market-forget");
        let mut form = d.app.providers_form();
        form.have.fill(true);
        form.alpaca_sip = true;
        pick(&mut form, Market::Us, Source::Yahoo);
        form.update_keys(|_, _| panic!("switching must keep keys")).unwrap();
        form.forget[0] = true;
        assert!(!form.ready(Source::Alpaca));
        let mut removed = Vec::new();
        form.update_keys(|name, value| {
            assert!(value.is_empty());
            removed.push(name.to_string());
            Ok(())
        })
        .unwrap();
        assert_eq!(removed, [keys::ALPACA_KEY, keys::ALPACA_SECRET]);
        assert_eq!(form.have, [false, false, true, true]);
        assert!(!form.alpaca_sip && form.forget == [false; 3]);
        assert_eq!(form.sources[market_index(Market::Us)], Source::Yahoo);
    }

    /// What a picked source still needs shows beside its Test, on the
    /// same line.
    #[test]
    fn the_hint_sits_beside_test() {
        let mut d = crate::drive::Driver::new("source-hint");
        let mut form = d.app.providers_form();
        pick(&mut form, Market::Us, Source::Alpaca);
        let mut page = crate::settings::SettingsPage::new(crate::settings::Cat::Providers);
        page.providers = Some(form);
        d.app.settings = Some(page);
        d.frame(vec![]);
        d.frame(vec![]);
        // US stocks is the first row: its Test is the topmost.
        let test = d
            .text_rects("Test")
            .into_iter()
            .min_by(|a, b| a.top().total_cmp(&b.top()))
            .expect("Test");
        let hint = d
            .text_rect("Enter the Alpaca key ID and secret key.")
            .expect("the hint");
        assert!(hint.left() > test.right(), "{hint:?} right of {test:?}");
        assert!(
            (hint.center().y - test.center().y).abs() < 4.0,
            "{hint:?} beside {test:?}"
        );
    }

    /// Remove sends a market using that source back to Auto; Undo puts it
    /// back (Settings, driven by clicks).
    #[test]
    fn remove_and_undo_in_settings() {
        let mut d = crate::drive::Driver::new("market-undo");
        let mut form = d.app.providers_form();
        form.have[3] = true;
        pick(&mut form, Market::India, Source::Upstox);
        let mut page = crate::settings::SettingsPage::new(crate::settings::Cat::Providers);
        page.providers = Some(form);
        d.app.settings = Some(page);
        d.frame(vec![]);
        let india = market_index(Market::India);
        let form = |d: &crate::drive::Driver| {
            d.app
                .settings
                .as_ref()
                .and_then(|s| s.providers.as_ref())
                .map(|f| (f.sources[india], f.forget))
        };
        // Upstox's section is below the fold: scroll to it.
        for _ in 0..20 {
            if d.text_rect("Remove saved keys")
                .is_some_and(|r| r.bottom() < d.at(0.0, 0.95).y)
            {
                break;
            }
            let p = d.at(0.6, 0.5);
            d.scroll(p, -120.0);
        }
        let at = d.text_rect("Remove saved keys").expect("Upstox's Remove").center();
        d.click(at);
        d.frame(vec![]);
        assert_eq!(form(&d), Some((Source::Auto, [false, false, true])));
        let at = d.text_rect("Undo").expect("Undo").center();
        d.click(at);
        d.frame(vec![]);
        assert_eq!(form(&d), Some((Source::Upstox, [false; 3])));
    }
}
