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
use crate::tip::Tip;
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
    /// Added, and when: the dialog shows it for a moment, then closes.
    ready: Option<f64>,
    /// Stays on "is ready" (`OPENTERN_STILL=add-agent-ready:<agent>`).
    hold: bool,
}

/// How long the dialog shows an agent was added before it closes.
const READY_FOR: f64 = 1.6;

impl AddAgent {
    pub fn new(agent: Option<Agent>) -> AddAgent {
        AddAgent {
            agent,
            checked: 0.0,
            ready: None,
            hold: false,
        }
    }

    /// Shows the agent as added, and stays (for screenshots).
    pub fn hold_ready(&mut self) {
        self.ready = Some(0.0);
        self.hold = true;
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

    /// Installing and signing in to `a`. True once it's added and shown so.
    fn set_up(&mut self, ui: &mut Ui, app: &mut App, t: &Theme, a: Agent, now: f64) -> bool {
        if let Some(at) = self.ready {
            ready(ui, t, a, at, now);
            return !self.hold && now - at >= READY_FOR;
        }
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
                app.claude.just_added = Some((a, now));
                app.notify(ph::CHECK_CIRCLE, &trf!("{} added", a.product()), "", None);
                self.ready = Some(now);
                ready(ui, t, a, now, now);
                return false;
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
            dialog_head(ui, t, a);
            ui.add_space(10.0);
            match &status {
                Status::Checking => {
                    title(ui, a);
                    ui.add_space(14.0);
                    agent::spinner(ui, 22.0, a, a.tint(t));
                    ui.ctx().request_repaint();
                }
                Status::Missing => {
                    title(ui, a);
                    ui.add_space(8.0);
                    problem(ui, t, ph::WARNING, &trf!("{} isn't installed", a.product()));
                    ui.add_space(14.0);
                    if w::button(
                        ui,
                        Kind::Primary,
                        true,
                        Some(ph::ARROW_SQUARE_OUT),
                        &trf!("Install {}", a.product()),
                    )
                    .clicked()
                    {
                        crate::app::open_url(a.install_url());
                    }
                    ui.add_space(12.0);
                    waiting(ui, t, &trf!("Looking for {}", a.product()));
                }
                Status::Out(command) => {
                    title(ui, a);
                    ui.add_space(8.0);
                    problem(ui, t, ph::WARNING, &super::acp::signed_out(a));
                    ui.add_space(14.0);
                    ui.label(RichText::new(tr("Run this in a terminal")).color(t.text2).size(12.5));
                    ui.add_space(8.0);
                    let width = ui.available_width().min(360.0);
                    super::login_box(ui, t, command, width, egui::Id::new(("add-agent-login", a)));
                    ui.add_space(12.0);
                    waiting(ui, t, tr("Waiting for you to sign in"));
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

/// The agent at the top of the dialog: its logo on a halo, or OpenCode's
/// wordmark (its logo can't sit over its name).
fn dialog_head(ui: &mut Ui, t: &Theme, a: Agent) {
    if a.has_wordmark() {
        ui.add_space(14.0);
        let h = 24.0;
        let (r, _) = ui.allocate_exact_size(vec2(h * super::mark::WORDMARK_ASPECT, h), Sense::hover());
        agent::wordmark(ui.painter(), r.left(), r.center().y, h, t.text);
        ui.add_space(4.0);
    } else {
        super::halo(ui, t, a, 34.0);
    }
}

/// The agent's name under its logo (none under a wordmark).
fn title(ui: &mut Ui, a: Agent) {
    if !a.has_wordmark() {
        ui.label(RichText::new(a.product()).font(theme::semibold(15.0)));
    }
}

/// Added: the logo with a check that pops in, and its name.
fn ready(ui: &mut Ui, t: &Theme, a: Agent, at: f64, now: f64) {
    let k = ((now - at) as f32 / 0.45).clamp(0.0, 1.0);
    ui.ctx().request_repaint();
    ui.vertical_centered(|ui| {
        ui.add_space(6.0);
        let r = super::agent_head(ui, t, a, 34.0);
        // The check: grows past its size and settles; on the logo's
        // corner, or under a wordmark (nothing goes on that).
        let pop = crate::motion::ease_out_back(k);
        let c = if a.has_wordmark() {
            pos2(r.center().x, r.bottom() + 20.0)
        } else {
            pos2(r.right() - 12.0, r.bottom() - 12.0)
        };
        if a.has_wordmark() {
            ui.add_space(14.0);
        }
        ui.painter().circle_filled(c, 12.5 * pop, ui.visuals().window_fill);
        ui.painter().circle_filled(c, 10.5 * pop, t.pos);
        if pop > 0.3 {
            ui.painter().text(
                c,
                Align2::CENTER_CENTER,
                ph::CHECK,
                theme::semibold(12.0 * pop.min(1.2)),
                crate::motion::with_alpha(t.bg, ((pop - 0.3) / 0.4).clamp(0.0, 1.0)),
            );
        }
        ui.add_space(10.0);
        let rise = crate::motion::ease_out(((now - at) as f32 / 0.35).clamp(0.0, 1.0));
        ui.label(
            RichText::new(trf!("{} is ready", a.product()))
                .font(theme::semibold(15.0))
                .color(crate::motion::with_alpha(t.text, rise)),
        );
        ui.add_space(64.0);
    });
}

/// What's in the way, with its icon, in the warning colour (centred).
fn problem(ui: &mut Ui, t: &Theme, icon: &str, text: &str) {
    let font = theme::medium(12.5);
    let w = ui
        .painter()
        .layout_no_wrap(text.to_string(), font.clone(), t.text)
        .size()
        .x;
    let (r, _) = ui.allocate_exact_size(vec2(w + 46.0, 30.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 8, t.warn.gamma_multiply(0.12));
    p.text(
        pos2(r.left() + 20.0, r.center().y),
        Align2::CENTER_CENTER,
        icon,
        theme::regular(14.0),
        t.warn,
    );
    p.text(
        pos2(r.left() + 32.0, r.center().y),
        Align2::LEFT_CENTER,
        text,
        font,
        t.text,
    );
}

/// The dialog checks again by itself: a small spinner saying for what.
fn waiting(ui: &mut Ui, t: &Theme, text: &str) {
    ui.horizontal(|ui| {
        let w = ui
            .painter()
            .layout_no_wrap(text.to_string(), theme::regular(12.0), t.text3)
            .size()
            .x
            + 20.0;
        ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add(egui::Spinner::new().size(12.0).color(t.text3));
        ui.label(RichText::new(text).color(t.text3).size(12.0));
    });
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
        if a == Agent::OpenCode {
            self.opencode_catalog(super::opencode::WHILE_SHOWN);
        }
        let exe = self.claude.cli_for(a);
        let status = match &exe {
            None => Status::Missing,
            Some(_) => self.claude_status(a),
        };
        let version = exe.as_deref().and_then(|e| self.agent_version(a, e));
        let mut remove = false;
        let mut again = false;
        // Just added: the card glows, then settles.
        let now = ui.input(|i| i.time);
        let glow = match self.claude.just_added {
            Some((x, at)) if x == a && now - at < 2.4 => {
                ui.ctx().request_repaint();
                1.0 - crate::motion::ease_in_out(((now - at - 0.6) / 1.8).clamp(0.0, 1.0) as f32)
            }
            _ => 0.0,
        };
        egui::Frame::new()
            .fill(crate::motion::lerp_color(t.card, super::style::tint(t), glow * 0.6))
            .stroke(Stroke::new(
                1.0 + glow,
                crate::motion::lerp_color(t.border.gamma_multiply(0.7), t.accent, glow),
            ))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin {
                left: 18,
                right: 12,
                top: 14,
                bottom: 16,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                remove = card_head(ui, t, a, &status, version.as_deref(), exe.as_deref());
                match &exe {
                    None => {
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if w::button(
                                ui,
                                Kind::Primary,
                                true,
                                Some(ph::ARROW_SQUARE_OUT),
                                &trf!("Install {}", a.product()),
                            )
                            .clicked()
                            {
                                crate::app::open_url(a.install_url());
                            }
                            again = w::secondary(ui, tr("Check again")).clicked();
                        });
                    }
                    Some(_) => {
                        if let Status::Out(command) = &status {
                            ui.add_space(12.0);
                            let width = (ui.available_width() - 6.0).min(420.0);
                            super::login_box(ui, t, command, width, egui::Id::new(("agent-card-login", a)));
                            ui.add_space(8.0);
                            again = w::secondary(ui, tr("Check again")).clicked();
                        }
                        self.card_accounts(ui, t, a);
                        self.card_model_effort(ui, t, a);
                    }
                }
            });
        if again {
            self.claude.forget_cli(a);
            self.claude.auth.remove(&a);
        }
        remove
    }

    /// The card's accounts, side by side, when there's more than one: a
    /// click uses one, the pencil (or a double click) names it.
    fn card_accounts(&mut self, ui: &mut Ui, t: &Theme, a: Agent) {
        let list = accounts::list(a);
        if list.len() < 2 {
            return;
        }
        ui.add_space(16.0);
        section(ui, t, tr("Accounts"));
        let current = accounts::current(a);
        let mut pick = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let n = list.len() as f32;
            let tile_w = ((ui.available_width() - 8.0 * (n - 1.0)) / n).clamp(180.0, 260.0);
            for acc in &list {
                let path = accounts::folder(a, &acc.dir)
                    .map(|f| home_short(&f))
                    .unwrap_or_default();
                if self.account_tile(ui, t, a, acc, &path, acc.dir == current, tile_w) {
                    pick = Some(acc.dir.clone());
                }
            }
        });
        if let Some(dir) = pick.filter(|d| *d != current) {
            self.claude_set_account(a, &dir);
        }
    }

    /// One account: true when clicked (to use it).
    #[allow(clippy::too_many_arguments)]
    fn account_tile(
        &mut self,
        ui: &mut Ui,
        t: &Theme,
        a: Agent,
        acc: &accounts::Account,
        path: &str,
        on: bool,
        width: f32,
    ) -> bool {
        let (r, resp) = ui.allocate_exact_size(vec2(width, 54.0), Sense::click());
        let id = resp.id;
        let hover = crate::motion::hover_if(&resp, ui.rect_contains_pointer(r));
        let lit = crate::motion::toggle(ui.ctx(), id.with("on"), on, crate::motion::MICRO);
        let p = ui.painter().clone();
        p.rect_filled(r, 10, crate::motion::with_alpha(t.hover_wash(), hover * (1.0 - lit)));
        p.rect_filled(r, 10, crate::motion::with_alpha(super::style::tint(t), lit));
        p.rect_stroke(
            r,
            10,
            Stroke::new(1.0 + 0.5 * lit, crate::motion::lerp_color(t.border, t.accent, lit)),
            egui::StrokeKind::Inside,
        );
        // The radio.
        let dot = pos2(r.left() + 18.0, r.center().y);
        p.circle_stroke(
            dot,
            6.5,
            Stroke::new(1.5, crate::motion::lerp_color(t.text3, t.accent, lit)),
        );
        if lit > 0.0 {
            p.circle_filled(dot, 3.5 * lit, t.accent);
        }
        let x = r.left() + 34.0;
        let pen = egui::Rect::from_center_size(pos2(r.right() - 18.0, r.top() + 18.0), vec2(24.0, 24.0));
        let editing = self
            .claude
            .renaming_account
            .as_ref()
            .is_some_and(|(ra, d, _)| *ra == a && *d == acc.dir);
        let name_rect = egui::Rect::from_min_max(pos2(x, r.top() + 8.0), pos2(pen.left() - 4.0, r.top() + 28.0));
        if editing {
            self.account_rename_field(ui, t, name_rect, acc);
        } else {
            let font = theme::semibold(13.0);
            let name = crate::format::elide_to(&p, &acc.shown(), &font, name_rect.width());
            p.text(pos2(x, r.top() + 18.0), Align2::LEFT_CENTER, name, font, t.text);
        }
        let font = theme::regular(11.5);
        let shown = crate::format::elide_to(&p, path, &font, r.right() - 12.0 - x);
        p.text(pos2(x, r.top() + 37.0), Align2::LEFT_CENTER, shown, font, t.text3);
        let mut clicked = resp.clicked() && !editing;
        let rename = if editing {
            false
        } else {
            let pr = ui.interact(pen, id.with("pen"), Sense::click());
            let shown = hover.max(crate::motion::hover_if(&pr, pr.hovered()));
            if shown > 0.0 {
                p.text(
                    pen.center(),
                    Align2::CENTER_CENTER,
                    ph::PENCIL_SIMPLE,
                    theme::regular(14.0),
                    crate::motion::with_alpha(if pr.hovered() { t.text } else { t.text3 }, shown),
                );
            }
            let pr = pr.tip(tr("Rename")).on_hover_cursor(egui::CursorIcon::PointingHand);
            if pr.clicked() {
                clicked = false;
            }
            pr.clicked() || resp.double_clicked()
        };
        if rename {
            self.claude.renaming_account = Some((a, acc.dir.clone(), acc.shown()));
        }
        resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(
            accounts::folder(a, &acc.dir)
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default(),
        );
        clicked && !rename
    }

    /// The field an account's name is typed in, in the name's place (as a
    /// chat's title is renamed), all of it selected at first: Enter or
    /// clicking away keeps it (empty, or the folder's name: no name of its
    /// own), Esc puts it back.
    fn account_rename_field(&mut self, ui: &mut Ui, t: &Theme, rect: egui::Rect, acc: &accounts::Account) {
        let Some((a, dir, mut text)) = self.claude.renaming_account.clone() else {
            return;
        };
        let field_id = egui::Id::new(("account-rename", a, &dir));
        let font = theme::semibold(13.0);
        let line = ui.fonts_mut(|f| f.row_height(&font));
        ui.painter()
            .rect_filled(rect.expand2(vec2(5.0, 1.0)), 6, t.hover_wash());
        let field = egui::Rect::from_min_max(
            pos2(rect.left(), rect.center().y - line / 2.0),
            pos2(rect.right(), rect.center().y + line / 2.0),
        );
        // A child: the field mustn't move the tiles after it.
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(field));
        let resp = child.add(
            egui::TextEdit::singleline(&mut text)
                .id(field_id)
                .font(font)
                .text_color(t.text)
                .char_limit(40)
                .frame(egui::Frame::NONE)
                .margin(Margin::ZERO)
                .desired_width(field.width()),
        );
        if !resp.has_focus() && !resp.lost_focus() {
            resp.request_focus();
            let all = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(text.chars().count()),
            );
            let mut state = egui::TextEdit::load_state(ui.ctx(), field_id).unwrap_or_default();
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), field_id);
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.claude.renaming_account = None;
        } else if resp.lost_focus() {
            let name = if text.trim() == tr(&acc.label) {
                ""
            } else {
                text.as_str()
            };
            accounts::rename(a, &dir, name);
            self.claude.renaming_account = None;
            self.claude.dirty = true;
            self.claude_save();
        } else {
            self.claude.renaming_account = Some((a, dir, text));
        }
    }

    /// The model new chats start on, and its effort, side by side (one
    /// under the other on a narrow card).
    fn card_model_effort(&mut self, ui: &mut Ui, t: &Theme, a: Agent) {
        let model = self.claude.model_for(a).to_string();
        let ticked = if model.is_empty() {
            self.claude.default_model(a).unwrap_or_default()
        } else {
            model.clone()
        };
        let levels = self.claude.levels_for(a, &ticked);
        let picked = self.claude.effort_for(a).to_string();
        let now = self.claude.effort_shown(a, &ticked, &picked);
        let models = self.claude.models_for(a);
        let name = self.claude.current_label(a, &model);
        let hint = self.claude.model_source(a, &ticked).map(|(p, _)| format!("· {p}"));
        ui.add_space(16.0);
        let wide = ui.available_width() >= 500.0;
        let gap = 28.0;
        let col = if wide && levels.all.len() > 1 {
            (ui.available_width() - gap) / 2.0
        } else {
            ui.available_width()
        };
        let mut set_model = None;
        let mut set_effort = None;
        let mut opened = false;
        let mut model_col = |ui: &mut Ui| {
            ui.allocate_ui_with_layout(vec2(col, 60.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(col);
                let (head, _) = ui.allocate_exact_size(vec2(col, 26.0), Sense::hover());
                ui.painter().text(
                    pos2(head.left(), head.center().y),
                    Align2::LEFT_CENTER,
                    tr("Model"),
                    theme::medium(12.5),
                    t.text2,
                );
                let resp = model_button(ui, t, &name, hint.as_deref(), col);
                egui::Popup::menu(&resp).gap(4.0).width(col.max(240.0)).show(|ui| {
                    opened = true;
                    ui.spacing_mut().item_spacing.y = 2.0;
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        if let Some(k) = super::model_rows(ui, t, &self.claude, a, &models, &ticked) {
                            set_model = Some(k);
                            ui.close();
                        }
                    });
                });
            });
        };
        let mut effort_col = |ui: &mut Ui| {
            ui.allocate_ui_with_layout(vec2(col, 60.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(col);
                set_effort = super::effort::card_slider(ui, t, &levels.all, now.as_deref());
            });
        };
        if col < ui.available_width() {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                model_col(ui);
                effort_col(ui);
            });
        } else {
            model_col(ui);
            if levels.all.len() > 1 {
                ui.add_space(12.0);
                effort_col(ui);
            }
        }
        if opened && a == Agent::OpenCode {
            self.opencode_catalog(super::opencode::ON_OPENING);
        }
        if let Some(k) = set_model {
            *self.claude.model_mut(a) = k;
            self.claude.dirty = true;
        }
        if let Some(l) = set_effort {
            self.claude.efforts.insert(a, l);
            self.claude.dirty = true;
        }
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

/// The card's top: logo and name (OpenCode: its wordmark), the version
/// beside it and where the CLI is under it; its status and Remove at the
/// right. True when Remove was clicked.
fn card_head(ui: &mut Ui, t: &Theme, a: Agent, status: &Status, version: Option<&str>, exe: Option<&Path>) -> bool {
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(head)
            .layout(Layout::right_to_left(Align::Center)),
    );
    let remove = w::tool_button(&mut right, t, ph::TRASH, tr("Remove"), false, 28.0)
        .tip(tr("Takes it out of Opentern. Its chats stay."))
        .clicked();
    right.add_space(8.0);
    let (dot, text) = match status {
        Status::In => (t.pos, tr("Signed in")),
        Status::Out(_) => (t.warn, tr("Signed out")),
        Status::Missing => (t.text3, tr("Not installed")),
        Status::Checking => (t.text3, tr("Checking")),
    };
    let font = theme::medium(12.0);
    let text_w = right
        .painter()
        .layout_no_wrap(text.to_string(), font.clone(), t.text)
        .size()
        .x;
    let (pill, _) = right.allocate_exact_size(vec2(text_w + 30.0, 24.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(pill, 12, dot.gamma_multiply(0.14));
    p.circle_filled(pos2(pill.left() + 12.0, pill.center().y), 3.5, dot);
    p.text(
        pos2(pill.left() + 21.0, pill.center().y),
        Align2::LEFT_CENTER,
        text,
        font,
        t.text,
    );
    let room = pill.left() - 16.0;
    let (top, low) = (head.top() + 12.0, head.top() + 32.0);
    let mut x = head.left();
    if a.has_wordmark() {
        x += agent::wordmark(p, x, top, 16.0, t.text) + 10.0;
    } else {
        let logo = egui::Rect::from_center_size(pos2(x + 14.0, head.center().y), vec2(28.0, 28.0));
        agent::paint(ui, logo, a, a.tint(t), 0.0);
        x += 40.0;
        let g = p.text(
            pos2(x, top),
            Align2::LEFT_CENTER,
            a.product(),
            theme::semibold(15.0),
            t.text,
        );
        x = g.right() + 8.0;
    }
    if let Some(v) = version {
        p.text(
            pos2(x, top + 1.0),
            Align2::LEFT_CENTER,
            v,
            theme::regular(12.0),
            t.text3,
        );
    }
    if let Some(exe) = exe {
        let left = if a.has_wordmark() {
            head.left()
        } else {
            head.left() + 40.0
        };
        let font = theme::regular(11.5);
        let shown = crate::format::elide_to(p, &home_short(exe), &font, room - left);
        let g = p.text(pos2(left, low), Align2::LEFT_CENTER, shown, font, t.text3);
        ui.interact(g, egui::Id::new(("agent-card-path", a)), Sense::hover())
            .tip(exe.to_string_lossy());
    }
    remove
}

/// A small heading inside a card.
fn section(ui: &mut Ui, t: &Theme, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    ui.painter()
        .text(r.left_center(), Align2::LEFT_CENTER, text, theme::medium(12.5), t.text2);
    ui.add_space(4.0);
}

/// The button that opens a card's model menu: the model's name, who
/// serves it, a caret.
fn model_button(ui: &mut Ui, t: &Theme, name: &str, hint: Option<&str>, width: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(width, 34.0), Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let hover = crate::motion::hover_if(&resp, resp.hovered() || open);
    let p = ui.painter();
    p.rect_filled(r, 9, crate::motion::with_alpha(t.hover_wash(), 0.6 + 0.4 * hover));
    p.rect_stroke(
        r,
        9,
        Stroke::new(1.0, crate::motion::lerp_color(t.border, t.text3, hover)),
        egui::StrokeKind::Inside,
    );
    let caret = p.text(
        pos2(r.right() - 12.0, r.center().y),
        Align2::RIGHT_CENTER,
        ph::CARET_DOWN,
        theme::regular(13.0),
        t.text2,
    );
    let font = theme::medium(13.0);
    let hint_font = theme::regular(12.0);
    let hint_w = hint.map_or(0.0, |h| {
        p.layout_no_wrap(h.to_string(), hint_font.clone(), t.text3).size().x + 6.0
    });
    let room = caret.left() - 8.0 - (r.left() + 12.0);
    let name = crate::format::elide_to(p, name, &font, (room - hint_w).max(room * 0.6));
    let g = p.text(
        pos2(r.left() + 12.0, r.center().y),
        Align2::LEFT_CENTER,
        name,
        font,
        t.text,
    );
    if let Some(h) = hint
        && g.right() + hint_w <= caret.left() - 8.0
    {
        p.text(
            pos2(g.right() + 6.0, r.center().y),
            Align2::LEFT_CENTER,
            h,
            hint_font,
            t.text3,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A path with the home folder shown as `~` (Unix-like systems only).
pub(super) fn home_short(p: &Path) -> String {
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
        for _ in 0..60 {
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
        assert!(
            d.text_rect(&trf!("{} is ready", Agent::Codex.product())).is_some(),
            "signed in: added, and it says so"
        );
        assert!(
            d.app
                .notes
                .list
                .iter()
                .any(|n| n.title == trf!("{} added", Agent::Codex.product()))
        );
        let start = std::time::Instant::now();
        while d.app.modal.is_some() && start.elapsed().as_secs_f64() < 10.0 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            d.frame(vec![]);
        }
        assert!(d.app.modal.is_none(), "then it closes");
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

    /// Esc while an account is being named leaves the name, not Settings.
    #[test]
    fn esc_in_a_rename_keeps_settings_open() {
        let mut d = crate::drive::Driver::new("agents-esc-rename");
        d.screen = vec2(1000.0, 640.0);
        accounts::TEST_ACCOUNTS.with(|t| *t.borrow_mut() = vec!["/x/.codex-work".into()]);
        d.app.claude_load();
        d.app.claude.added = vec![Agent::Codex];
        d.app.claude.codex_cli = Some(Some(std::path::PathBuf::from("codex")));
        d.app.claude.auth.insert(Agent::Codex, auth::Auth::In);
        d.app.settings = Some(SettingsPage::new(Cat::Agents));
        d.app.claude.renaming_account = Some((Agent::Codex, "/x/.codex-work".into(), "work".into()));
        for _ in 0..6 {
            d.frame(vec![]);
        }
        assert!(d.app.typing_last, "the name's field has the keys");
        d.key(egui::Key::Escape, egui::Modifiers::NONE);
        d.frame(vec![]);
        assert!(d.app.claude.renaming_account.is_none(), "the rename is left");
        assert!(d.app.settings.is_some(), "Settings stays");
        d.key(egui::Key::Escape, egui::Modifiers::NONE);
        d.frame(vec![]);
        assert!(d.app.settings.is_none(), "a second Esc closes it");
        accounts::TEST_ACCOUNTS.with(|t| t.borrow_mut().clear());
    }
}
