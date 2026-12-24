//! Settings → General → Proxy (`opentern_core::net`): every outside
//! connection goes through it, not just the data providers. The address
//! goes to the workspace settings, a password to the OS keychain.

use crate::app::App;
use crate::i18n::{msg, nt, tr, trf, trm};
use crate::theme::Theme;
use crate::tip::Tip;
use egui::Ui;
use opentern_core::secrets;
use opentern_data::creds::keys;

/// The proxy's address, without its password (`opentern_core::net`).
pub const PROXY: &str = "proxy";

pub struct ProxyForm {
    /// The proxy typed (its password shows only as saved).
    proxy: String,
    password: bool,
    /// The address as saved (only that one is checked for answering).
    saved_proxy: String,
    error: String,
    /// Just saved (shows "Saved." until it's changed again).
    saved: bool,
}

impl ProxyForm {
    pub fn new(app: &App) -> ProxyForm {
        let address = app.store.value(PROXY).unwrap_or_default();
        ProxyForm {
            password: address.contains('@') && secrets::get(keys::PROXY_PASSWORD).is_some(),
            proxy: address.clone(),
            saved_proxy: address,
            error: String::new(),
            saved: false,
        }
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) {
        let tip = tr(
            "For networks that block the data sources. Every connection goes through it; one that doesn't \
             answer stops loading rather than connecting directly. Leave it empty to use your computer's \
             proxy, if it has one, while it answers.",
        );
        let hint = if self.password {
            tr("Password saved in your keychain")
        } else {
            "socks5://127.0.0.1:7890"
        };
        ui.horizontal(|ui| {
            let field = ui
                .add(
                    crate::widgets::field(&mut self.proxy)
                        .hint_text(hint)
                        .desired_width(ui.available_width().min(260.0)),
                )
                .tip(tip);
            if field.changed() {
                self.saved = false;
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if crate::widgets::secondary(ui, tr("Save")).clicked() || enter {
                match self.save(app) {
                    Ok(()) => {
                        self.saved = true;
                        self.error.clear();
                    }
                    Err(e) => {
                        self.saved = false;
                        self.error = e;
                    }
                }
            }
        });
        // What connections go through now.
        let typed = self.proxy.trim();
        let line = if !self.error.is_empty() {
            Some((trm(&self.error).into_owned(), t.neg))
        } else if typed.is_empty() {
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
        } else if self.saved {
            Some((tr("Saved.").to_string(), t.text3))
        } else {
            None
        };
        if line.is_none() && (!typed.is_empty() || opentern_core::net::system_now().is_some()) {
            // An answer is on its way from the background check.
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        }
        if let Some((text, color)) = line {
            ui.add_space(6.0);
            ui.label(egui::RichText::new(text).color(color).size(11.5));
        }
    }

    fn save(&mut self, app: &mut App) -> Result<(), String> {
        let put = |k: &str, v: &str| secrets::set(k, v.trim()).map_err(|e| msg!("Couldn't save to your keychain: {e}"));
        let proxy = self.proxy.trim().to_string();
        if !proxy.is_empty() && opentern_core::net::parse(&proxy).is_none() {
            return Err(nt!("Use an address like socks5://127.0.0.1:7890 or http://127.0.0.1:7890").into());
        }
        // The address in settings, a password in the keychain (kept when
        // the address is typed again without it).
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
        self.password = password.is_some();
        self.saved_proxy = address;
        // Reconnect the chart through the new route at once.
        app.open_chart_data();
        Ok(())
    }
}
