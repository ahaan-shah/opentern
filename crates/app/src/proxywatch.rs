//! The red notice when the proxy stops answering (`opentern_core::net`):
//! a typed proxy means nothing loads until it's back; the computer's means
//! connections go direct meanwhile. The card stays until put away, and goes
//! by itself once the proxy answers again; put away, it comes back only
//! after the next time the proxy stops.

use crate::app::App;
use crate::i18n::nt;
use crate::icons::ph;
use opentern_core::net;
use std::time::Duration;

/// The notice's key (`App::notify_alert`).
const KEY: &str = "proxy";

/// Which proxy isn't answering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Down {
    /// The one typed in Settings: nothing loads.
    Typed,
    /// The computer's: connecting directly.
    Computer,
}

/// Asks in the background every 10 s (answers last 30 s) and wakes the UI
/// when the answer changes, so an idle app notices without redrawing.
pub fn start(ctx: &egui::Context) {
    if crate::app::headless() {
        return;
    }
    let ctx = ctx.clone();
    let _ = std::thread::Builder::new().name("proxy-watch".into()).spawn(move || {
        let mut last = None;
        loop {
            let now = match net::typed() {
                Some(u) => (net::check(&u) == Some(false)).then_some(Down::Typed),
                None => net::system()
                    .and_then(|u| net::check(&u))
                    .and_then(|ok| (!ok).then_some(Down::Computer)),
            };
            if now != last {
                last = now;
                ctx.request_repaint();
            }
            std::thread::sleep(Duration::from_secs(10));
        }
    });
}

/// What's known now, without waiting.
fn now() -> Option<Down> {
    match net::typed() {
        Some(u) => (net::answering_now(&u) == Some(false)).then_some(Down::Typed),
        None => net::system_now()
            .and_then(|u| net::answering_now(&u))
            .and_then(|ok| (!ok).then_some(Down::Computer)),
    }
}

impl App {
    /// Shows or clears the notice as the proxy stops or answers again.
    pub(crate) fn proxy_notice(&mut self) {
        if crate::app::headless() {
            return;
        }
        let now = now();
        self.proxy_changed(now);
    }

    pub(crate) fn proxy_changed(&mut self, now: Option<Down>) {
        if now == self.proxy_down {
            return;
        }
        self.proxy_down = now;
        match now {
            None => self.clear_alert(KEY),
            Some(Down::Typed) => self.notify_alert(
                KEY,
                ph::CLOUD_SLASH,
                nt!("Your proxy isn't answering"),
                nt!("Nothing loads until it's back. Check that it's running, or change or clear it in Settings → Data providers."),
            ),
            Some(Down::Computer) => self.notify_alert(
                KEY,
                ph::CLOUD_SLASH,
                nt!("Your computer's proxy isn't answering"),
                nt!("Connecting directly until it's back. Check that it's running, or set a proxy in Settings → Data providers."),
            ),
        }
    }
}
