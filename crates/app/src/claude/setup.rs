//! Settings → Agents: the coding agents the panel shows. Each is added
//! once, by the user: its CLI found, then signed in (in their own
//! terminal, as the panel's gate asks), and its card then shows what it's
//! set up with. The panel lists only the agents added here.
//!
//! Nothing here runs at launch: the sign-in checks and `--version` run
//! only while this page, the add dialog or the panel is open.

use super::{Agent, Status, accounts, agent, auth};
use crate::app::App;
use crate::dialogs::{Done, Modal, frame};
use crate::i18n::{tr, trf};
use crate::icons::ph;
use crate::settings::{Cat, SettingsPage};
use crate::theme::{self, Theme};
use crate::widgets::{self as w, Kind};
use egui::{Align, Align2, CornerRadius, Layout, Margin, RichText, Sense, Stroke, Ui, pos2, vec2};
use std::path::Path;

/// How often the add dialog looks again: for the CLI (a file check) and
/// for the sign-in (a short CLI run, once the last one answered).
const FIND_EVERY: f64 = 2.0;
const SIGN_IN_EVERY: f64 = 4.0;

/// The "Add agent" dialog: pick an agent, then install it and sign in,
/// each step shown only while it's needed. Signed in, it's added.
pub struct AddAgent {
    pub agent: Option<Agent>,
    /// When the CLI or the sign-in was last looked at.
    checked: f64,
}

impl AddAgent {
    pub fn new(agent: Option<Agent>) -> AddAgent {
        AddAgent { agent, checked: 0.0 }
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App, t: &Theme) -> Done {
        let now = ui.input(|i| i.time);
        let mut done = Done::Keep;
        let closed = frame(ui, t, tr("Add agent"), 420.0, |ui| match self.agent {
            None => self.pick(ui, app, t, now),
            Some(a) => {
                if self.set_up(ui, app, t, a, now) {
                    done = Done::Close;
                }
            }
        });
        if closed {
            done = Done::Close;
        }
        done
    }

    /// A row per agent not added yet.
    fn pick(&mut self, ui: &mut Ui, app: &mut App, t: &Theme, now: f64) {
        ui.spacing_mut().item_spacing.y = 6.0;
        for a in Agent::ALL {
            if app.claude.added.contains(&a) {
                continue;
            }
            let installed = app.claude.cli_for(a).is_some();
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
            let hover = crate::motion::hover(&resp);
            let p = ui.painter();
            p.rect(
                r,
                CornerRadius::same(12),
                crate::motion::lerp_color(t.card, t.hover_wash(), hover * 0.6),
                Stroke::new(1.0, t.border.gamma_multiply(0.7)),
                egui::StrokeKind::Inside,
            );
            if a.has_wordmark() {
                agent::wordmark(ui.painter(), r.left() + 18.0, r.center().y, 16.0, t.text);
            } else {
                let logo = egui::Rect::from_center_size(pos2(r.left() + 28.0, r.center().y), vec2(22.0, 22.0));
                agent::paint(ui, logo, a, a.tint(t), 0.0);
                ui.painter().text(
                    pos2(r.left() + 52.0, r.center().y),
                    Align2::LEFT_CENTER,
                    a.product(),
                    theme::semibold(13.5),
                    t.text,
                );
            }
            let p = ui.painter();
            if installed {
                p.text(
                    pos2(r.right() - 18.0 + 3.0 * hover, r.center().y),
                    Align2::CENTER_CENTER,
                    ph::CARET_RIGHT,
                    theme::regular(14.0),
                    crate::motion::lerp_color(t.text3, t.text, hover),
                );
            } else {
                p.text(
                    pos2(r.right() - 16.0, r.center().y),
                    Align2::RIGHT_CENTER,
                    tr("Not installed"),
                    theme::regular(11.5),
                    t.text3,
                );
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.agent = Some(a);
                self.checked = now;
            }
        }
    }

    /// Installing and signing in to `a`. True once it's added.
    fn set_up(&mut self, ui: &mut Ui, app: &mut App, t: &Theme, a: Agent, now: f64) -> bool {
        let mut back = false;
        let mut again = false;
        let ctx = ui.ctx().clone();
        let status = if app.claude.cli_for(a).is_none() {
            Status::Missing
        } else {
            app.claude_status(a)
        };
        let wait = match status {
            Status::In => {
                app.agent_added(a);
                return true;
            }
            Status::Missing => FIND_EVERY,
            Status::Out(_) => SIGN_IN_EVERY,
            Status::Checking => f64::INFINITY,
        };
        if now - self.checked >= wait {
            again = true;
        } else if wait.is_finite() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait - (now - self.checked) + 0.05));
        }
        ui.vertical_centered(|ui| {
            ui.add_space(6.0);
            super::halo(ui, t, a, 34.0);
            ui.add_space(10.0);
            match &status {
                Status::Checking => {
                    ui.label(RichText::new(a.product()).font(theme::semibold(15.0)));
                    ui.add_space(14.0);
                    agent::spinner(ui, 22.0, a, a.tint(t));
                    ui.ctx().request_repaint();
                }
                Status::Missing => {
                    ui.label(RichText::new(trf!("{} isn't installed", a.product())).font(theme::semibold(15.0)));
                    ui.add_space(12.0);
                    if w::button(
                        ui,
                        Kind::Secondary,
                        true,
                        Some(ph::ARROW_SQUARE_OUT),
                        &trf!("Install {}", a.product()),
                    )
                    .clicked()
                    {
                        crate::app::open_url(a.install_url());
                    }
                }
                Status::Out(command) => {
                    ui.label(RichText::new(trf!("Sign in to {}", a.product())).font(theme::semibold(15.0)));
                    ui.add_space(12.0);
                    ui.label(RichText::new(tr("Run this in a terminal")).color(t.text2).size(12.5));
                    ui.add_space(8.0);
                    let width = ui.available_width().min(360.0);
                    super::login_box(ui, t, command, width, egui::Id::new(("add-agent-login", a)));
                }
                Status::In => {}
            }
            ui.add_space(18.0);
        });
        // A fixed-size row: a bare right-to-left layout takes the whole
        // dialog's height.
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), 32.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                if !matches!(status, Status::Checking) && w::secondary(ui, tr("Check again")).clicked() {
                    again = true;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if w::secondary(ui, tr("Back")).clicked() {
                        back = true;
                    }
                });
            },
        );
        if back {
            self.agent = None;
        } else if again && !matches!(status, Status::Checking) {
            self.checked = now;
            app.claude.forget_cli(a);
            app.claude.auth.remove(&a);
        }
        false
    }
}

/// An added agent's CLI version, asked once a run while Settings shows it.
pub enum Version {
    Asking(crossbeam_channel::Receiver<Option<String>>),
    Known(Option<String>),
}

impl App {
    /// Settings → Agents, with the add dialog open (on `agent`, when it
    /// isn't added yet).
    pub(crate) fn open_agent_setup(&mut self, agent: Option<Agent>) {
        self.claude_load();
        match &mut self.settings {
            Some(s) => s.cat = Cat::Agents,
            None => self.settings = Some(SettingsPage::new(Cat::Agents)),
        }
        let agent = agent.filter(|a| !self.claude.added.contains(a));
        if agent.is_some() || self.claude.added.len() < Agent::ALL.len() {
            self.modal = Some(Modal::AddAgent(Box::new(AddAgent::new(agent))));
        }
    }

    /// `a` set up: the panel lists it from now on.
    pub(crate) fn agent_added(&mut self, a: Agent) {
        self.claude_load();
        if !self.claude.added.contains(&a) {
            self.claude.added.push(a);
            self.claude.dirty = true;
            self.claude_save();
        }
    }

    /// Takes `a` out of the panel (its CLI and chats stay). The panel
    /// moves to another added agent, or back to the picker.
    pub(crate) fn agent_removed(&mut self, a: Agent, now: f64) {
        self.claude_load();
        self.claude.added.retain(|x| *x != a);
        if self.claude.agent == Some(a) {
            match self.claude.added.first().copied() {
                Some(next) => self.claude_switch(next, None, now),
                None => {
                    self.claude.agent = None;
                    self.claude.active = None;
                }
            }
        }
        self.claude.dirty = true;
        self.claude_save();
    }

    pub(crate) fn agents_page(&mut self, ui: &mut Ui, t: &Theme) {
        self.claude_load();
        let now = ui.input(|i| i.time);
        let added = self.claude.added.clone();
        let mut add = false;
        if added.is_empty() {
            ui.add_space(40.0);
            w::empty_state(ui, t, ph::SPARKLE, tr("No agents yet"));
            ui.vertical_centered(|ui| {
                add = w::button(ui, Kind::Primary, true, Some(ph::PLUS), tr("Add agent")).clicked();
            });
        } else {
            let mut remove = None;
            for a in &added {
                if self.agent_card(ui, t, *a) {
                    remove = Some(*a);
                }
                ui.add_space(12.0);
            }
            if added.len() < Agent::ALL.len() {
                add = w::button(ui, Kind::Secondary, true, Some(ph::PLUS), tr("Add agent")).clicked();
            }
            if let Some(a) = remove {
                self.agent_removed(a, now);
            }
        }
        if add {
            self.open_agent_setup(None);
        }
    }

    /// An added agent's card: whether it's signed in, and what it runs.
    /// True when Remove was clicked.
    fn agent_card(&mut self, ui: &mut Ui, t: &Theme, a: Agent) -> bool {
        let exe = self.claude.cli_for(a);
        let status = match &exe {
            None => Status::Missing,
            Some(_) => self.claude_status(a),
        };
        let version = exe.as_deref().and_then(|e| self.agent_version(a, e));
        let mut remove = false;
        let mut again = false;
        egui::Frame::new()
            .fill(t.card)
            .stroke(Stroke::new(1.0, t.border.gamma_multiply(0.7)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin {
                left: 16,
                right: 10,
                top: 10,
                bottom: 12,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.set_height(34.0);
                    if a.has_wordmark() {
                        let (r, _) = ui.allocate_exact_size(vec2(1.0, 22.0), Sense::hover());
                        let w = agent::wordmark(ui.painter(), r.left(), r.center().y, 16.0, t.text);
                        ui.add_space(w);
                    } else {
                        let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                        agent::paint(ui, r, a, a.tint(t), 0.0);
                        ui.add_space(4.0);
                        ui.label(RichText::new(a.product()).font(theme::semibold(14.0)).color(t.text));
                    }
                    ui.add_space(6.0);
                    let (dot, text) = match &status {
                        Status::In => (Some(t.pos), tr("Signed in")),
                        Status::Out(_) => (Some(t.warn), tr("Signed out")),
                        Status::Missing => (None, tr("Not installed")),
                        Status::Checking => (None, tr("Checking")),
                    };
                    if let Some(c) = dot {
                        let (r, _) = ui.allocate_exact_size(vec2(8.0, 14.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 3.5, c);
                    }
                    ui.label(RichText::new(text).font(theme::regular(12.5)).color(t.text2));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        remove = w::tool_button(ui, t, ph::TRASH, tr("Remove"), false, 28.0)
                            .on_hover_text(tr("Takes it out of Opentern. Its chats stay."))
                            .clicked();
                    });
                });
                ui.add_space(4.0);
                let label_w = 120.0;
                match &exe {
                    None => {
                        crate::dialogs::form_row_w(ui, t, label_w, tr("Install"), |ui| {
                            if w::button(ui, Kind::Secondary, true, Some(ph::ARROW_SQUARE_OUT), a.product()).clicked() {
                                crate::app::open_url(a.install_url());
                            }
                            again = w::secondary(ui, tr("Check again")).clicked();
                        });
                    }
                    Some(exe) => {
                        let shown = version.unwrap_or_else(|| "—".into());
                        crate::dialogs::form_row_w(ui, t, label_w, tr("Version"), |ui| {
                            ui.label(RichText::new(shown).font(theme::regular(13.0)).color(t.text));
                        });
                        crate::dialogs::form_row_w(ui, t, label_w, tr("Location"), |ui| {
                            let full = exe.to_string_lossy().to_string();
                            ui.add(
                                egui::Label::new(
                                    RichText::new(home_short(exe)).font(theme::regular(13.0)).color(t.text),
                                )
                                .truncate(),
                            )
                            .on_hover_text(full);
                        });
                        let accounts = accounts::list(a);
                        if accounts.len() > 1 {
                            let mut current = accounts::current(a);
                            let shown = accounts::label(a, &current);
                            crate::dialogs::form_row_w(ui, t, label_w, tr("Account"), |ui| {
                                w::combo(("agent-account", a))
                                    .selected_text(tr(&shown))
                                    .width(200.0)
                                    .show_ui(ui, |ui| {
                                        for acc in &accounts {
                                            w::option_value(ui, &mut current, acc.dir.clone(), tr(&acc.label));
                                        }
                                    });
                            });
                            if current != accounts::current(a) {
                                self.claude_set_account(a, &current);
                            }
                        }
                        // What new chats start with (the panel's menus change
                        // them too).
                        let mut model = self.claude.model_for(a).to_string();
                        let shown = self.claude.current_label(a, &model);
                        let models = self.claude.models_for(a);
                        crate::dialogs::form_row_w(ui, t, label_w, tr("Model"), |ui| {
                            w::combo(("agent-model", a))
                                .selected_text(shown)
                                .width(260.0)
                                .show_ui(ui, |ui| {
                                    for (id, name) in &models {
                                        w::option_value(ui, &mut model, id.clone(), name.as_str());
                                    }
                                });
                        });
                        if model != self.claude.model_for(a) {
                            *self.claude.model_mut(a) = model.clone();
                            self.claude.dirty = true;
                        }
                        let levels = self.claude.levels_for(a, &model);
                        if !levels.all.is_empty() {
                            let picked = self.claude.effort_for(a).to_string();
                            let mut level = self.claude.effort_shown(a, &model, &picked).unwrap_or_default();
                            let before = level.clone();
                            crate::dialogs::form_row_w(ui, t, label_w, tr("Effort"), |ui| {
                                w::combo(("agent-effort", a))
                                    .selected_text(if level.is_empty() {
                                        tr("Default").to_string()
                                    } else {
                                        super::effort::name(&level)
                                    })
                                    .width(160.0)
                                    .show_ui(ui, |ui| {
                                        for l in &levels.all {
                                            w::option_value(ui, &mut level, l.clone(), super::effort::name(l));
                                        }
                                    });
                            });
                            if level != before {
                                self.claude.efforts.insert(a, level);
                                self.claude.dirty = true;
                            }
                        }
                        if let Status::Out(command) = &status {
                            crate::dialogs::form_row_w(ui, t, label_w, tr("Sign in"), |ui| {
                                let width = ui.available_width().min(380.0);
                                super::login_box(ui, t, command, width, egui::Id::new(("agent-card-login", a)));
                            });
                            crate::dialogs::form_row_w(ui, t, label_w, "", |ui| {
                                again = w::secondary(ui, tr("Check again")).clicked();
                            });
                        }
                    }
                }
            });
        if again {
            self.claude.forget_cli(a);
            self.claude.auth.remove(&a);
        }
        remove
    }

    /// `a`'s version, asked once a run (`<cli> --version`, off the UI thread).
    fn agent_version(&mut self, a: Agent, exe: &Path) -> Option<String> {
        if crate::app::headless() && std::env::var_os(a.env()).is_none() {
            return None;
        }
        let ctx = self.egui_ctx.clone();
        let v = self.claude.versions.entry(a).or_insert_with(|| {
            Version::Asking(auth::version(a, exe, move || {
                ctx.request_repaint_after(crate::app::STREAM_FRAME)
            }))
        });
        if let Version::Asking(rx) = v {
            match rx.try_recv() {
                Ok(found) => *v = Version::Known(found),
                Err(crossbeam_channel::TryRecvError::Empty) => return None,
                Err(_) => *v = Version::Known(None),
            }
        }
        match v {
            Version::Known(found) => found.clone(),
            Version::Asking(_) => None,
        }
    }
}

/// A path with the home folder shown as `~` (Unix-like systems only).
fn home_short(p: &Path) -> String {
    let full = p.to_string_lossy().to_string();
    if cfg!(windows) {
        return full;
    }
    match std::env::var_os("HOME").map(std::path::PathBuf::from) {
        Some(home) if p.starts_with(&home) => {
            format!("~/{}", p.strip_prefix(&home).unwrap_or(p).to_string_lossy())
        }
        _ => full,
    }
}

/// The version number in a `--version` answer ("2.1.332 (Claude Code)",
/// "codex-cli 0.172.0").
pub fn version_in(out: &str) -> Option<String> {
    out.lines().next()?.split_whitespace().find_map(|word| {
        let v = word.trim_start_matches('v').trim_end_matches(',');
        let ok = v.starts_with(|c: char| c.is_ascii_digit())
            && v.contains('.')
            && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
        ok.then(|| v.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_from_each_cli() {
        assert_eq!(version_in("2.1.332 (Claude Code)").as_deref(), Some("2.1.332"));
        assert_eq!(version_in("codex-cli 0.172.0\n").as_deref(), Some("0.172.0"));
        assert_eq!(version_in("agy version v1.5.22").as_deref(), Some("1.5.22"));
        assert_eq!(version_in("2.5.0").as_deref(), Some("2.5.0"));
        assert_eq!(version_in("usage: unknown flag"), None);
    }

    /// No agents at first; Add agent opens the dialog, a pick that's
    /// installed and signed in is added, and the panel then shows only it.
    #[test]
    fn adding_and_removing_an_agent() {
        let mut d = crate::drive::Driver::new("agents-setup");
        d.app.claude.cli = Some(Some(std::path::PathBuf::from("claude")));
        d.app.claude.auth.insert(Agent::Claude, super::super::auth::Auth::In);
        d.app.claude.codex_cli = Some(Some(std::path::PathBuf::from("codex")));
        d.app.claude.auth.insert(Agent::Codex, super::super::auth::Auth::In);
        d.app.open_settings(Cat::Agents);
        for _ in 0..10 {
            d.frame(vec![]);
        }
        assert!(d.app.claude.added.is_empty());
        let add = format!("{}  {}", ph::PLUS, tr("Add agent"));
        let r = d.text_rect(&add).expect("Add agent");
        d.click(r.center());
        assert!(matches!(d.app.modal, Some(Modal::AddAgent(_))), "the dialog opens");
        let r = d.text_rect(Agent::Codex.product()).expect("the Codex row");
        d.click(r.center());
        for _ in 0..4 {
            d.frame(vec![]);
        }
        assert_eq!(d.app.claude.added, vec![Agent::Codex]);
        assert!(d.app.modal.is_none(), "signed in: added and closed");
        // The panel, with one agent, goes straight into it.
        d.app.settings = None;
        d.app.layout.widget = Some(crate::shell::Widget::Claude);
        for _ in 0..10 {
            d.frame(vec![]);
        }
        assert_eq!(d.app.claude.agent, Some(Agent::Codex));
        // Saved, and loaded again.
        d.app.claude_save();
        let text = std::fs::read_to_string(d.dir.join("claude").join("chats.json")).unwrap();
        assert!(text.contains("\"added\":[\"Codex\"]"), "{text}");
        // Removed: back to no agents.
        d.app.agent_removed(Agent::Codex, 0.0);
        assert!(d.app.claude.added.is_empty());
        assert_eq!(d.app.claude.agent, None);
    }
}
