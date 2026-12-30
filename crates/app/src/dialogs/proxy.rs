//! Settings → General → Proxy (`opentern_core::net`): every outside
//! connection goes through it, not just the data providers. The address
//! goes to the workspace settings, a password to the OS keychain.

use crate::app::App;
use crate::i18n::{msg, nt, tr, trf, trm};
use crate::keychain::Saving;
use crate::theme::Theme;
use crate::tip::Tip;
use egui::Ui;
use opentern_data::creds::keys;

/// The proxy's address, without its password (`opentern_core::net`).
pub const PROXY: &str = "proxy";

/// Puts the proxy typed in Settings in place, for the app and the background
/// alerts alike: before anything can connect. Its address, when it has a
/// login: the password comes from the keychain, for [`with_password`].
/// Until then the proxy refuses; nothing goes around it.
pub(crate) fn apply_saved(store: &opentern_core::Store) -> Option<String> {
    match store.read_value(PROXY) {
        Ok(address) => {
            opentern_core::net::set_typed(address.as_deref());
            address.filter(|a| a.contains('@'))
        }
        // There may be one: an address that leads nowhere, not direct.
        Err(_) => {
            opentern_core::net::set_typed(Some("unreadable"));
            None
        }
    }
}

/// Puts in place the proxy at `address` with its password.
pub(crate) fn with_password(address: &str, password: &str) {
    opentern_core::net::set_typed(Some(&opentern_core::net::join_password(address, password)));
}

pub struct ProxyForm {
    /// The proxy typed (its password shows only as saved).
    proxy: String,
    password: bool,
    /// `keychain.news` when that was last looked at.
    news: u64,
    /// The address as saved (only that one is checked for answering).
    saved_proxy: String,
    error: String,
    /// Just saved (shows "Saved." until it's changed again).
    saved: bool,
    saving: Option<Saving>,
}

impl ProxyForm {
    pub fn new(app: &mut App) -> ProxyForm {
        let address = app.store.value(PROXY).unwrap_or_default();
        if address.contains('@') {
            app.look_for_keys(&[keys::PROXY_PASSWORD]);
        }
        ProxyForm {
            password: address.contains('@') && app.key_saved(keys::PROXY_PASSWORD) == Some(true),
            news: app.keychain.news,
            proxy: address.clone(),
            saved_proxy: address,
            error: String::new(),
            saved: false,
            saving: None,
        }
    }

    /// Takes in what the keychain has said since.
    fn catch_up(&mut self, app: &App) {
        if self.news != app.keychain.news {
            self.news = app.keychain.news;
            self.password = self.saved_proxy.contains('@') && app.key_saved(keys::PROXY_PASSWORD) == Some(true);
        }
        match Saving::finished(&mut self.saving) {
            Some(Ok(())) => {
                let address = app.store.value(PROXY).unwrap_or_default();
                self.password = address.contains('@') && app.key_saved(keys::PROXY_PASSWORD) == Some(true);
                self.proxy = address.clone();
                self.saved_proxy = address;
                self.saved = true;
                self.error.clear();
            }
            Some(Err(e)) => {
                self.saved = false;
                self.error = e;
            }
            None => {}
        }
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) {
        self.catch_up(app);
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
            Saving::hold(&self.saving, ui);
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
                if let Err(e) = self.save(app) {
                    self.saved = false;
                    self.error = e;
                }
                self.catch_up(app);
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

    /// Starts saving; `catch_up` sees to what comes of it.
    fn save(&mut self, app: &mut App) -> Result<(), String> {
        let proxy = self.proxy.trim().to_string();
        if !proxy.is_empty() && opentern_core::net::parse(&proxy).is_none() {
            return Err(nt!("Use an address like socks5://127.0.0.1:7890 or http://127.0.0.1:7890").into());
        }
        // The address in settings, a password in the keychain (kept when
        // the address is typed again without it).
        let (address, password) = opentern_core::net::split_password(&proxy);
        let address = if proxy.is_empty() { String::new() } else { address };
        let keep = password.is_none() && address.contains('@');
        let keys = match &password {
            Some(p) => vec![(keys::PROXY_PASSWORD, p.trim().to_string())],
            // Only one with a name had a password to remove: without that,
            // no keychain is needed.
            None if !keep && self.saved_proxy.contains('@') => vec![(keys::PROXY_PASSWORD, String::new())],
            None => Vec::new(),
        };
        self.saving = Some(app.save_keys(
            keys,
            |e| msg!("Couldn't save to your keychain: {e}"),
            move |app| {
                app.store
                    .set_value(PROXY, &address)
                    .map_err(|e| msg!("Couldn't save: {e}"))?;
                app.keychain.proxies += 1;
                match &password {
                    Some(p) => with_password(&address, p),
                    None => opentern_core::net::set_typed(Some(&address)),
                }
                if keep {
                    app.send_credentials(true);
                } else {
                    // Reconnect the charts through the new route at once.
                    app.each_desk(App::open_chart_data);
                }
                Ok(())
            },
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Driver;
    use crate::keychain::tests::stand_in;

    fn save(d: &mut Driver, form: &mut ProxyForm, proxy: &str) {
        form.proxy = proxy.into();
        form.save(&mut d.app).unwrap();
        for _ in 0..500 {
            form.catch_up(&d.app);
            if form.saving.is_none() {
                return;
            }
            d.frame(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("still saving");
    }

    /// Only a proxy with a password needs the keychain; its password goes
    /// there and nowhere else, and leaves with it.
    #[test]
    fn a_proxys_password_is_in_the_keychain_only() {
        let mut d = Driver::new("proxy-password");
        let k = stand_in(&mut d);
        let mut form = ProxyForm::new(&mut d.app);
        *k.refuses.lock().unwrap() = Some("There's no keychain to use.");
        save(&mut d, &mut form, "http://127.0.0.1:9");
        assert!(form.saved, "{}", form.error);
        save(&mut d, &mut form, "http://me:made-up@127.0.0.1:9");
        assert!(!form.saved && !form.error.is_empty() && !form.error.contains("made-up"));
        assert_eq!(d.app.store.value(PROXY).as_deref(), Some("http://127.0.0.1:9"));
        *k.refuses.lock().unwrap() = None;
        save(&mut d, &mut form, "http://me:made-up@127.0.0.1:9");
        assert!(form.saved && form.password && form.error.is_empty());
        assert_eq!(form.proxy, "http://me@127.0.0.1:9");
        assert_eq!(d.app.store.value(PROXY).as_deref(), Some("http://me@127.0.0.1:9"));
        assert_eq!(k.saved(keys::PROXY_PASSWORD).as_deref(), Some("made-up"));
        save(&mut d, &mut form, "");
        assert!(form.saved && !form.password);
        assert_eq!(k.saved(keys::PROXY_PASSWORD), None);
        opentern_core::net::set_typed(None);
    }
}
