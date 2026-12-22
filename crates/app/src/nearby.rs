//! Nearby devices (`opentern_core::nearby`), the receiving side. It lives as
//! long as the app, so a paired device can send whenever Opentern is open
//! and findable, and it shows the popup that asks Trust, then what's
//! arriving. Nothing listens until a device has been paired, or while the
//! Receive page (Settings → Export and import) is pairing a new one.

use crate::app::App;
use crate::i18n::{nt, tr, trf, trm};
use crate::icons::ph;
use crate::transfer::{self as page, Link, Review};
use crate::widgets;
use opentern_core::nearby::{self, Identity, Incoming, Peer, Service};
use opentern_core::{handoff, transfer};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The paired devices (JSON list of [`Peer`]) in the workspace's settings.
pub const PAIRED_KEY: &str = "nearby_paired";
/// "0" when the person turned "Findable by trusted devices" off.
pub const FINDABLE_KEY: &str = "nearby_findable";
/// How long a restart waits for the sender to hear "accepted".
const RESTART_WAIT: Duration = Duration::from_secs(3);

pub struct Nearby {
    /// Off in headless runs (tests turn it on).
    pub(crate) enabled: bool,
    pub(crate) port: u16,
    /// This device's name, as others see it.
    pub(crate) name: String,
    identity: Option<Arc<Identity>>,
    service: Option<Service>,
    peers: Vec<Peer>,
    pub(crate) findable: bool,
    loaded: bool,
    /// What the service was last told about pairing.
    pairing_set: bool,
    /// The pairing window closed by itself while the Receive page showed.
    pub(crate) pairing_closed: bool,
    pub(crate) problem: Option<String>,
    pub(crate) popup: Option<Popup>,
    /// A request the person put away: whatever still comes for it is refused.
    dismissed: Option<u64>,
    /// Accepted and staged: restart once the sender has heard.
    restart: Option<(u64, Instant)>,
}

impl Default for Nearby {
    fn default() -> Nearby {
        Nearby {
            enabled: !crate::app::headless(),
            port: nearby::PORT,
            name: handoff::device_name(),
            identity: None,
            service: None,
            peers: Vec::new(),
            findable: true,
            loaded: false,
            pairing_set: false,
            pairing_closed: false,
            problem: None,
            popup: None,
            dismissed: None,
            restart: None,
        }
    }
}

pub(crate) struct Popup {
    pub(crate) id: u64,
    pub(crate) peer: String,
    pub(crate) phase: Phase,
}

pub(crate) enum Phase {
    /// A new device: the code, and whether Trust has been pressed.
    Trust {
        code: String,
        trusted: bool,
    },
    Receiving(f32),
    Review(Box<Review>),
}

impl App {
    /// This workspace's device key, made on first use.
    pub(crate) fn nearby_identity(&mut self) -> Option<Arc<Identity>> {
        if self.nearby.identity.is_none() {
            match Identity::load_or_create(self.store.dir()) {
                Ok(i) => self.nearby.identity = Some(Arc::new(i)),
                Err(e) => crate::diag::crumb(format!("device key: {e}")),
            }
        }
        self.nearby.identity.clone()
    }

    fn nearby_load(&mut self) {
        if self.nearby.loaded {
            return;
        }
        self.nearby.loaded = true;
        self.nearby.peers = nearby::parse_peers(&self.store.value(PAIRED_KEY).unwrap_or_default());
        self.nearby.findable = self.store.value(FINDABLE_KEY).as_deref() != Some("0");
    }

    pub(crate) fn nearby_peers(&mut self) -> &[Peer] {
        self.nearby_load();
        &self.nearby.peers
    }

    /// Keeps a device both sides just paired (a newer pairing replaces an
    /// older one with the same key; the oldest goes past the limit).
    pub(crate) fn nearby_keep(&mut self, peer: Peer) {
        self.nearby_load();
        self.nearby.peers.retain(|p| p.key != peer.key);
        self.nearby.peers.push(peer);
        while self.nearby.peers.len() > nearby::MAX_PAIRED {
            self.nearby.peers.remove(0);
        }
        self.nearby_save();
    }

    pub(crate) fn nearby_forget(&mut self, key: &str) {
        self.nearby_load();
        self.nearby.peers.retain(|p| p.key != key);
        self.nearby_save();
    }

    pub(crate) fn nearby_set_findable(&mut self, on: bool) {
        self.nearby_load();
        self.nearby.findable = on;
        let _ = self.store.set_value(FINDABLE_KEY, if on { "1" } else { "0" });
        if let Some(s) = &self.nearby.service {
            s.set_findable(on);
        }
    }

    pub(crate) fn nearby_save(&mut self) {
        let json = serde_json::to_string(&self.nearby.peers).unwrap_or_default();
        let result = self.store.set_value(PAIRED_KEY, &json).map_err(|e| e.to_string());
        self.saving(crate::saving::Unsaved::Paired, result);
        if let Some(s) = &self.nearby.service {
            s.set_paired(&self.nearby.peers);
        }
    }

    /// Whether the Receive page is showing and open to new devices.
    fn nearby_pairing_wanted(&self) -> bool {
        !self.nearby.pairing_closed
            && self.settings.as_ref().is_some_and(|s| {
                s.cat == crate::settings::Cat::Transfer && s.transfer.as_ref().is_some_and(|t| t.visible())
            })
    }

    /// Starts or stops the service as needed and handles what it heard.
    pub(crate) fn poll_nearby(&mut self, ctx: &egui::Context) {
        if !self.nearby.enabled {
            return;
        }
        self.nearby_load();
        let pairing = self.nearby_pairing_wanted();
        // One window per workspace answers (another holds the same key).
        let single = self.app_lock.is_some() || crate::app::headless();
        let paired = self.nearby.findable && !self.nearby.peers.is_empty();
        let want = single && (paired || pairing || self.nearby.popup.is_some() || self.nearby.restart.is_some());
        if want && self.nearby.service.is_none() {
            if let Some(me) = self.nearby_identity() {
                let file = transfer::nearby_file(self.store.dir());
                // Left by a run that ended mid-way.
                let _ = std::fs::remove_file(&file);
                let _ = std::fs::remove_file(file.with_extension("part"));
                let wake = ctx.clone();
                let s = Service::start(me, self.nearby.name.clone(), file, self.nearby.port, move || {
                    wake.request_repaint()
                });
                s.set_paired(&self.nearby.peers);
                s.set_findable(self.nearby.findable);
                self.nearby.service = Some(s);
                self.nearby.pairing_set = false;
                self.nearby.problem = None;
            }
        } else if !want && self.nearby.service.is_some() {
            // Every socket closes with it.
            self.nearby.service = None;
            self.nearby.pairing_set = false;
        }
        let Some(s) = &self.nearby.service else { return };
        if pairing != self.nearby.pairing_set {
            s.set_pairing(pairing);
            self.nearby.pairing_set = pairing;
        }
        for e in s.poll() {
            self.nearby_event(e, ctx);
        }
        if let Some((_, at)) = self.nearby.restart
            && at.elapsed() > RESTART_WAIT
        {
            self.nearby.restart = None;
            self.updater.relaunch(ctx);
        }
    }

    /// Whether anything is listening (tests).
    #[cfg(test)]
    pub(crate) fn nearby_running(&self) -> bool {
        self.nearby.service.is_some()
    }

    fn nearby_answer(&self, id: u64, yes: bool) {
        if let Some(s) = &self.nearby.service {
            s.answer(id, yes);
        }
    }

    fn nearby_event(&mut self, e: Incoming, ctx: &egui::Context) {
        let current = |n: &Nearby, id: u64| n.popup.as_ref().is_some_and(|p| p.id == id);
        match e {
            Incoming::Request { id, peer, key, code } => {
                if code.is_none() {
                    // A paired device that's been renamed.
                    let hex = Peer::new(&peer, key).key;
                    if let Some(p) = self.nearby.peers.iter_mut().find(|p| p.key == hex)
                        && p.name != peer
                    {
                        p.name = peer.clone();
                        self.nearby_save();
                    }
                }
                let phase = match code {
                    Some(code) => Phase::Trust { code, trusted: false },
                    None => Phase::Receiving(0.0),
                };
                self.nearby.popup = Some(Popup { id, peer, phase });
                ctx.send_viewport_cmd_to(
                    egui::ViewportId::ROOT,
                    egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational),
                );
            }
            Incoming::Paired { peer, .. } => self.nearby_keep(peer),
            Incoming::Progress { id, progress } => {
                if let Some(p) = self.nearby.popup.as_mut().filter(|p| p.id == id)
                    && matches!(p.phase, Phase::Trust { .. } | Phase::Receiving(_))
                {
                    p.phase = Phase::Receiving(progress);
                }
            }
            Incoming::Arrived { id, path } => {
                if !current(&self.nearby, id) {
                    self.nearby_answer(id, false);
                    return;
                }
                let peer = self.nearby.popup.as_ref().map(|p| p.peer.clone()).unwrap_or_default();
                match Review::open(&path, peer) {
                    Ok(r) => {
                        if let Some(p) = &mut self.nearby.popup {
                            p.phase = Phase::Review(Box::new(r));
                        }
                    }
                    Err(e) => {
                        self.nearby_answer(id, false);
                        self.nearby.popup = None;
                        self.notify(ph::WARNING, nt!("Couldn't import"), &e, None);
                    }
                }
            }
            Incoming::Ended { id } => {
                if self.nearby.restart.is_some_and(|(r, _)| r == id) {
                    self.nearby.restart = None;
                    self.updater.relaunch(ctx);
                    return;
                }
                if current(&self.nearby, id) {
                    let mid_way = !matches!(self.nearby.popup.as_ref().map(|p| &p.phase), Some(Phase::Review(_)));
                    let peer = self.nearby.popup.take().map(|p| p.peer).unwrap_or_default();
                    if mid_way {
                        self.notify(ph::WIFI_HIGH, &trf!("{peer} stopped sending"), "", None);
                    }
                }
                if self.nearby.dismissed == Some(id) {
                    self.nearby.dismissed = None;
                }
            }
            Incoming::PairingClosed => {
                // Only when it closed by itself: leaving the page closes it too.
                if self.nearby_pairing_wanted() {
                    self.nearby.pairing_closed = true;
                    self.nearby.pairing_set = false;
                }
            }
            Incoming::Problem(m) => {
                crate::diag::crumb(format!("nearby: {m}"));
                self.nearby.problem = Some(nt!("Couldn't use the local network.").into());
            }
        }
    }

    /// The popup: Trust for a new device, then what's arriving, then what's
    /// in it to Accept or Decline. It asks for an answer: Esc and clicks
    /// outside don't count as one.
    pub(crate) fn nearby_popup(&mut self, ctx: &egui::Context) {
        let Some(mut popup) = self.nearby.popup.take() else {
            return;
        };
        let t = self.t();
        if let Phase::Review(r) = &mut popup.phase
            && r.staged()
        {
            // Told before the restart, so the sender says "Sent".
            self.nearby_answer(popup.id, true);
            self.nearby.restart = Some((popup.id, Instant::now()));
        }
        let mut answer: Option<bool> = None;
        let dir = self.store.dir().to_path_buf();
        egui::Modal::new(egui::Id::new("nearby-popup"))
            .backdrop_color(egui::Color32::from_black_alpha(if t.dark { 150 } else { 70 }))
            .frame(crate::dialogs::dialog_frame(&t))
            .show(ctx, |ui| {
                let slots = crate::dialogs::sheen_slots(ui);
                ui.set_width(540.0);
                let peer = popup.peer.clone();
                match &mut popup.phase {
                    Phase::Trust { code, trusted } => {
                        ui.vertical_centered(|ui| {
                            ui.add_space(6.0);
                            page::link(
                                ui,
                                &t,
                                (&peer, ph::MONITOR),
                                (tr("This device"), ph::MONITOR),
                                Link::Waiting,
                            );
                            ui.add_space(14.0);
                            page::title(ui, &t, &trf!("Trust {peer}?"));
                            ui.add_space(4.0);
                            page::line(ui, &t, tr("Check that both screens show this code."));
                            ui.add_space(16.0);
                            page::short_code(ui, &t, code);
                            ui.add_space(20.0);
                            if *trusted {
                                page::pulse_line(ui, &t, &trf!("Waiting for {peer}"));
                            } else {
                                ui.horizontal(|ui| {
                                    page::centered_buttons(ui, 170.0);
                                    if widgets::secondary(ui, tr("Decline")).clicked() {
                                        answer = Some(false);
                                    }
                                    if widgets::primary(ui, tr("Trust")).clicked() {
                                        answer = Some(true);
                                        *trusted = true;
                                    }
                                });
                            }
                            ui.add_space(4.0);
                        });
                    }
                    Phase::Receiving(progress) => {
                        ui.vertical_centered(|ui| {
                            ui.add_space(6.0);
                            page::link(
                                ui,
                                &t,
                                (&peer, ph::MONITOR),
                                (tr("This device"), ph::MONITOR),
                                Link::Progress(*progress),
                            );
                            ui.add_space(14.0);
                            page::title(ui, &t, &trf!("Receiving from {peer}"));
                            ui.add_space(6.0);
                            page::line(ui, &t, format!("{:.0}%", *progress * 100.0));
                            ui.add_space(18.0);
                            if widgets::secondary(ui, tr("Decline")).clicked() {
                                answer = Some(false);
                            }
                            ui.add_space(4.0);
                        });
                    }
                    Phase::Review(r) => {
                        if r.show(ui, self, &t, &dir, tr("Accept and restart"), tr("Decline")) {
                            answer = Some(false);
                        }
                    }
                }
                crate::dialogs::finish_sheen(ui, &t, &slots);
            });
        match answer {
            Some(false) => {
                self.nearby_answer(popup.id, false);
                self.nearby.dismissed = Some(popup.id);
                let _ = std::fs::remove_file(transfer::nearby_file(self.store.dir()));
            }
            Some(true) => {
                self.nearby_answer(popup.id, true);
                self.nearby.popup = Some(popup);
            }
            None => self.nearby.popup = Some(popup),
        }
    }

    /// `OPENTERN_STILL=nearby:<trust|receiving|review:<file>>`: the popup.
    pub(crate) fn nearby_still(&mut self, what: &str) {
        let (head, arg) = what.split_once(':').unwrap_or((what, ""));
        let peer = "Laptop".to_string();
        let phase = match head {
            "trust" => Phase::Trust {
                code: "4821".into(),
                trusted: false,
            },
            "receiving" => Phase::Receiving(0.62),
            "review" => match Review::open(std::path::Path::new(arg), peer.clone()) {
                Ok(r) => Phase::Review(Box::new(r)),
                Err(e) => {
                    eprintln!("{e}");
                    return;
                }
            },
            _ => return,
        };
        self.nearby.popup = Some(Popup { id: 0, peer, phase });
    }

    /// `trm` for the service's problem line.
    pub(crate) fn nearby_problem(&self) -> Option<String> {
        self.nearby.problem.as_deref().map(|m| trm(m).into_owned())
    }
}
