//! The coding agents the panel can talk to: Claude Code, Codex and
//! Antigravity, each the CLI the user installed and signed in to. Names,
//! logos, colours and where to find each CLI live here; the protocols are
//! in `process.rs` (Claude Code), `codex.rs` and `acp.rs` (Antigravity).
//!
//! Codex's mark is Phosphor's `OPEN_AI_LOGO` glyph (MIT, bundled with the
//! icon font). OpenAI and Codex are trademarks of OpenAI; the mark is used
//! only to name the integration with the user's own Codex CLI. Antigravity's
//! mark is in `mark.rs`.
//!
//! OpenCode's logo is drawn from the shapes in its brand files
//! (opencode.ai/brand), in their colours: the light set on light themes,
//! the dark set on dark ones. OpenCode and its logo are trademarks of
//! Anomaly, used only to name the integration with the user's own OpenCode.
//! Their rules, kept here: whole pixels in steps of 4 × 5, at least 16 × 20
//! px, never recoloured, turned or put beside other words. So where the
//! other agents show their logo and name, OpenCode shows its wordmark
//! (`wordmark`), and its spinner pulses instead of turning.

use super::{locate, mark};
use crate::icons::ph;
use crate::theme::Theme;
use egui::{Align2, Color32, Rect, Response, Sense, Ui, vec2};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Agent {
    #[default]
    Claude,
    Codex,
    Antigravity,
    OpenCode,
}

impl Agent {
    pub const ALL: [Agent; 4] = [Agent::Claude, Agent::Codex, Agent::Antigravity, Agent::OpenCode];

    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "Claude",
            Agent::Codex => "Codex",
            Agent::Antigravity => "Antigravity",
            Agent::OpenCode => "OpenCode",
        }
    }

    /// The CLI's name, as people know it.
    pub fn product(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Antigravity => "Antigravity CLI",
            Agent::OpenCode => "OpenCode",
        }
    }

    /// What the CLI is called in a terminal.
    pub fn command(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Antigravity => "agy",
            Agent::OpenCode => "opencode",
        }
    }

    /// The CLI's own install page, linked when it isn't found.
    pub fn install_url(self) -> &'static str {
        match self {
            Agent::Claude => "https://code.claude.com/docs/en/setup",
            Agent::Codex => "https://developers.openai.com/codex/cli",
            Agent::Antigravity => "https://antigravity.google/docs/getting-started?tab=cli",
            Agent::OpenCode => "https://opencode.ai/docs/#install",
        }
    }

    /// The env var that points at the CLI (also lets headless tests run it).
    pub fn env(self) -> &'static str {
        match self {
            Agent::Claude => "OPENTERN_CLAUDE",
            Agent::Codex => "OPENTERN_CODEX",
            Agent::Antigravity => "OPENTERN_AGY",
            Agent::OpenCode => "OPENTERN_OPENCODE",
        }
    }

    /// The agent's colour: Claude's terracotta; Codex and OpenCode are
    /// monochrome; Antigravity a calm blue.
    pub fn accent(self, t: &Theme) -> Color32 {
        match self {
            Agent::Claude => mark::CLAUDE,
            Agent::Codex | Agent::OpenCode => t.text,
            Agent::Antigravity => AGY,
        }
    }

    /// Text and icons drawn on the accent.
    pub fn on_accent(self, t: &Theme) -> Color32 {
        match self {
            Agent::Claude | Agent::Antigravity => Color32::WHITE,
            Agent::Codex | Agent::OpenCode => t.bg,
        }
    }

    /// Whether its name is shown as its wordmark, not beside its logo.
    pub fn has_wordmark(self) -> bool {
        self == Agent::OpenCode
    }

    /// The theme in the agent's colours, for its panel.
    pub fn theme(self, t: &Theme) -> Theme {
        let mut own = *t;
        own.accent = self.accent(t);
        own.on_accent = self.on_accent(t);
        own
    }

    /// The logo's own colour (the Codex mark follows the text colour).
    pub fn tint(self, t: &Theme) -> Color32 {
        self.accent(t)
    }

    /// Where the CLI is: its env var, then the PATH, then the places the
    /// installers put it (a desktop launch may not have them on the PATH),
    /// then the copy inside the agent's own desktop app.
    pub fn find(self) -> Option<PathBuf> {
        if let Some(p) = std::env::var_os(self.env()) {
            return Some(PathBuf::from(p)).filter(|p| p.is_file());
        }
        let path: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        let places = locate::Places::this();
        let mut dirs = path.clone();
        dirs.extend(places.iter().flat_map(|p| p.bins()));
        if let Some(exe) = self.find_in(&dirs, cfg!(windows)) {
            let node = cfg!(windows) || path.iter().any(|d| d.join("node").is_file());
            if self == Agent::Codex && !node {
                return Some(locate::codex_without_node(&exe).unwrap_or(exe));
            }
            return Some(exe);
        }
        places?.desktop(self)
    }

    /// Whether the CLI's bare name runs `exe` in a terminal.
    pub fn on_path(self, exe: &std::path::Path) -> bool {
        let dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        self.first_in(&dirs, cfg!(windows)).is_some_and(|f| f == exe)
    }

    /// What the bare name runs, looking through `dirs` in order. On Windows
    /// an npm shim counts: PowerShell picks its `.ps1`, which the default
    /// policy refuses to run, so the caller shows the full path instead.
    fn first_in(self, dirs: &[PathBuf], windows: bool) -> Option<PathBuf> {
        let name = self.command();
        let names = if windows {
            vec![format!("{name}.ps1"), format!("{name}.exe"), format!("{name}.cmd")]
        } else {
            vec![name.to_string()]
        };
        dirs.iter()
            .flat_map(|d| names.iter().map(move |n| d.join(n)))
            .find(|p| p.is_file())
    }

    fn find_in(self, dirs: &[PathBuf], windows: bool) -> Option<PathBuf> {
        let name = self.command();
        let is_cli = |p: &PathBuf| p.is_file() && !(self == Agent::OpenCode && locate::is_opencode_app(p));
        if !windows {
            return dirs.iter().map(|d| d.join(name)).find(is_cli);
        }
        // A native install wins from any folder, even with an npm shim
        // earlier on the PATH.
        let exe = format!("{name}.exe");
        if let Some(p) = dirs.iter().map(|d| d.join(&exe)).find(is_cli) {
            return Some(p);
        }
        // A shim like npm's `claude.cmd` would run us through cmd.exe, which
        // can't carry our arguments (JSON, newlines). The packages carry the
        // real binary, so run that.
        let cmd = format!("{name}.cmd");
        dirs.iter()
            .filter(|d| d.join(&cmd).is_file())
            .find_map(|d| self.npm_binary(d).or_else(|| locate::shim_target(&d.join(&cmd))))
    }

    /// The native binary inside an npm global install whose shims are in
    /// `dir`. Claude Code's postinstall copies it over a small placeholder
    /// (`bin/claude.exe`); Codex keeps it in a platform package, nested or
    /// hoisted (older versions: in its own `vendor`).
    fn npm_binary(self, dir: &std::path::Path) -> Option<PathBuf> {
        let at = |parts: &[&str]| parts.iter().fold(dir.join("node_modules"), |p, s| p.join(s));
        let (arch, triple) = if cfg!(target_arch = "aarch64") {
            ("arm64", "aarch64-pc-windows-msvc")
        } else {
            ("x64", "x86_64-pc-windows-msvc")
        };
        let pkg = format!("codex-win32-{arch}");
        let tail = ["vendor", triple, "bin", "codex.exe"];
        let found = match self {
            Agent::Claude => vec![at(&["@anthropic-ai", "claude-code", "bin", "claude.exe"])],
            // 2.x is `@opencode/cli`; 1.x was `opencode-ai`.
            Agent::OpenCode => vec![
                at(&["@opencode", "cli", "bin", "opencode.exe"]),
                at(&["opencode-ai", "bin", "opencode.exe"]),
            ],
            // Installed natively, never through npm.
            Agent::Antigravity => Vec::new(),
            Agent::Codex => [
                &["@openai", "codex", "node_modules", "@openai", &pkg][..],
                &["@openai", &pkg][..],
                &["@openai", "codex"][..],
            ]
            .iter()
            .map(|root| at(&[*root, &tail[..]].concat()))
            .collect(),
        };
        found
            .into_iter()
            .find(|p| p.metadata().is_ok_and(|m| m.is_file() && m.len() > 1 << 20))
    }
}

/// Antigravity's accent.
pub const AGY: Color32 = Color32::from_rgb(0x4C, 0x8D, 0xF6);

/// Paints an agent's logo in `rect`, tinted, turned by `angle` radians.
pub fn paint(ui: &Ui, rect: Rect, agent: Agent, color: Color32, angle: f32) {
    match agent {
        Agent::OpenCode => opencode(ui.painter(), rect, color, angle),
        Agent::Claude => mark::paint(ui, rect, color, angle),
        Agent::Antigravity => mark::paint_mark(ui, rect, mark::Mark::Antigravity, color, angle),
        Agent::Codex => {
            let size = rect.height() * 1.02;
            let galley =
                ui.painter()
                    .layout_no_wrap(ph::OPEN_AI_LOGO.to_string(), egui::FontId::proportional(size), color);
            // Turn about the glyph's centre: its top-left goes round it.
            let half = galley.size() / 2.0;
            let c = rect.center() + vec2(0.0, size * 0.02);
            let pos = c - egui::emath::Rot2::from_angle(angle) * half;
            ui.painter()
                .add(egui::epaint::TextShape::new(pos, galley, color).with_angle(angle));
        }
    }
}

/// Paints an agent's logo upright on any painter (an overlay layer).
pub fn paint_flat(p: &egui::Painter, rect: Rect, agent: Agent, color: Color32) {
    match agent {
        Agent::OpenCode => opencode(p, rect, color, 0.0),
        Agent::Claude => mark::paint_flat(p, rect, color),
        Agent::Antigravity => mark::paint_mark_flat(p, rect, mark::Mark::Antigravity, color),
        Agent::Codex => {
            let size = rect.height() * 1.02;
            p.text(
                rect.center() + vec2(0.0, size * 0.02),
                Align2::CENTER_CENTER,
                ph::OPEN_AI_LOGO,
                egui::FontId::proportional(size),
                color,
            );
        }
    }
}

/// OpenCode's two sets of colours: (outline, inner shade), for a light
/// background and for a dark one (opencode.ai/brand).
const OPENCODE_LIGHT: (Color32, Color32) = (Color32::from_rgb(0x1F, 0x1F, 0x1F), Color32::from_rgb(0xD2, 0xD2, 0xD2));
const OPENCODE_DARK: (Color32, Color32) = (Color32::from_rgb(0xEE, 0xEE, 0xEE), Color32::from_rgb(0x4B, 0x4B, 0x4B));

/// Whether `color` (the text colour the logo stands in for) is on a dark
/// background: light text means a dark theme.
fn on_dark(color: Color32) -> bool {
    let [r, g, b, _] = color.to_array();
    u32::from(r) + u32::from(g) + u32::from(b) > 3 * 128
}

/// OpenCode's logo, as large as fits `rect` in its own steps of 4 × 5
/// pixels, centred on whole pixels. `color` picks the set (and its alpha
/// fades it); a turning `angle` (the spinner) pulses it instead.
fn opencode(p: &egui::Painter, rect: Rect, color: Color32, angle: f32) {
    let ppp = p.ctx().pixels_per_point();
    // At least 16 × 20 pixels, as their rules ask.
    let steps = ((rect.height() * ppp / 5.0).floor()).max(4.0);
    let (w, h) = (steps * 4.0 / ppp, steps * 5.0 / ppp);
    let snap = |v: f32| (v * ppp).round() / ppp;
    let min = egui::pos2(snap(rect.center().x - w / 2.0), snap(rect.center().y - h / 2.0));
    let r = Rect::from_min_size(min, vec2(w, h));
    let (edge, shade) = if on_dark(color) { OPENCODE_DARK } else { OPENCODE_LIGHT };
    let pulse = if angle == 0.0 {
        1.0
    } else {
        0.55 + 0.45 * (angle * 1.6).cos().abs()
    };
    let fade = |c: Color32| c.gamma_multiply(color.a() as f32 / 255.0 * pulse);
    // The frame is a quarter of the width thick; the shade fills the lower
    // two thirds of the opening.
    let k = w / 4.0;
    let inner = Rect::from_min_max(r.min + vec2(k, k), r.max - vec2(k, k));
    let lower = Rect::from_min_max(egui::pos2(inner.left(), inner.top() + inner.height() / 3.0), inner.max);
    p.rect_filled(lower, 0.0, fade(shade));
    for part in [
        Rect::from_min_max(r.min, egui::pos2(r.right(), inner.top())),
        Rect::from_min_max(egui::pos2(r.left(), inner.bottom()), r.max),
        Rect::from_min_max(
            egui::pos2(r.left(), inner.top()),
            egui::pos2(inner.left(), inner.bottom()),
        ),
        Rect::from_min_max(
            egui::pos2(inner.right(), inner.top()),
            egui::pos2(r.right(), inner.bottom()),
        ),
    ] {
        p.rect_filled(part, 0.0, fade(edge));
    }
}

/// An agent's wordmark (only OpenCode has one: `has_wordmark`), its left
/// edge at `left`, centred on `y`, about `height` tall (never under their
/// 21 pixels); `color` picks light or dark. Returns how wide it was.
pub fn wordmark(p: &egui::Painter, left: f32, y: f32, height: f32, color: Color32) -> f32 {
    let dark = on_dark(color);
    let Some(tex) = mark::wordmark(p.ctx(), dark) else {
        return 0.0;
    };
    let ppp = p.ctx().pixels_per_point();
    let px = (height * ppp).max(21.0).round();
    let h = px / ppp;
    let w = (px * mark::WORDMARK_ASPECT).round() / ppp;
    let top = ((y - h / 2.0) * ppp).round() / ppp;
    let left = (left * ppp).round() / ppp;
    let r = Rect::from_min_size(egui::pos2(left, top), vec2(w, h));
    p.image(
        tex.id(),
        r,
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        Color32::from_white_alpha(color.a()),
    );
    w
}

/// The spinner while the agent works: its logo, turning.
pub fn spinner(ui: &mut Ui, size: f32, agent: Agent, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let t = ui.input(|i| i.time) as f32;
    paint(ui, rect, agent, color, t * 2.2);
    crate::motion::while_working(ui.ctx());
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: PathBuf, len: u64) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(&path).unwrap().set_len(len).unwrap();
    }

    #[test]
    fn windows_runs_the_binary_inside_an_npm_install() {
        let root = std::env::temp_dir().join(format!("opentern-agent-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (npm, local) = (root.join("npm"), root.join("local"));
        let big = 2 << 20;
        let (arch, triple) = if cfg!(target_arch = "aarch64") {
            ("arm64", "aarch64-pc-windows-msvc")
        } else {
            ("x64", "x86_64-pc-windows-msvc")
        };
        let m = npm.join("node_modules");
        file(npm.join("claude.cmd"), 10);
        file(npm.join("codex.cmd"), 10);
        // Claude's placeholder before its postinstall has run: not usable.
        let claude = m
            .join("@anthropic-ai")
            .join("claude-code")
            .join("bin")
            .join("claude.exe");
        file(claude.clone(), 500);
        let dirs = [npm.clone(), local.clone()];
        assert_eq!(Agent::Claude.find_in(&dirs, true), None);
        file(claude.clone(), big);
        assert_eq!(Agent::Claude.find_in(&dirs, true), Some(claude));
        // Codex's platform package, nested under the wrapper.
        let codex = m
            .join("@openai")
            .join("codex")
            .join("node_modules")
            .join("@openai")
            .join(format!("codex-win32-{arch}"))
            .join("vendor")
            .join(triple)
            .join("bin")
            .join("codex.exe");
        file(codex.clone(), big);
        assert_eq!(Agent::Codex.find_in(&dirs, true), Some(codex));
        // OpenCode 1.x from npm (`opencode-ai`); 2.x is `@opencode/cli`.
        file(npm.join("opencode.cmd"), 10);
        let opencode = m.join("opencode-ai").join("bin").join("opencode.exe");
        file(opencode.clone(), big);
        assert_eq!(Agent::OpenCode.find_in(&dirs, true), Some(opencode));
        let v2 = m.join("@opencode").join("cli").join("bin").join("opencode.exe");
        file(v2.clone(), big);
        assert_eq!(Agent::OpenCode.find_in(&dirs, true), Some(v2));
        // A native install wins even when it comes later.
        file(local.join("claude.exe"), big);
        assert_eq!(Agent::Claude.find_in(&dirs, true), Some(local.join("claude.exe")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
