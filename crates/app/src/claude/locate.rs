//! Where an agent's CLI can be besides the PATH: the folders of package
//! managers, and inside the agent's own desktop app (OpenCode, Codex and
//! Claude ship their CLI with it; Antigravity's app has no `agy`). Read from
//! OpenCode's source (2.6.1) and from paths in Codex's and Claude Code's
//! public issues; `docs/notes/agents.md` → "Finding the CLIs".

use super::agent::Agent;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    Linux,
}

impl Os {
    pub fn this() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux
        }
    }
}

/// The folders everything is looked for under.
pub struct Places {
    pub os: Os,
    /// "/" (a test's own folder otherwise).
    pub root: PathBuf,
    pub home: PathBuf,
    /// `%APPDATA%` and `%LOCALAPPDATA%`.
    pub roaming: PathBuf,
    pub local: PathBuf,
}

impl Places {
    pub fn this() -> Option<Places> {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = var("HOME").or_else(|| var("USERPROFILE"))?;
        Some(Places {
            os: Os::this(),
            root: PathBuf::from("/"),
            roaming: var("APPDATA").unwrap_or_else(|| home.join("AppData/Roaming")),
            local: var("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData/Local")),
            home,
        })
    }

    /// Folders installers put commands in. An app opened from the Dock or a
    /// launcher often doesn't have them on its PATH.
    pub fn bins(&self) -> Vec<PathBuf> {
        let h = |p: &str| self.home.join(p);
        let mut dirs = vec![
            h(".local/bin"),
            h(".claude/local"),
            h(".npm-global/bin"),
            h(".cargo/bin"),
            // OpenCode's install script.
            h(".opencode/bin"),
            h(".bun/bin"),
            h(".volta/bin"),
            h(".yarn/bin"),
        ];
        match self.os {
            Os::Windows => dirs.extend([
                self.roaming.join("npm"),
                self.local.join("agy/bin"),
                self.local.join("Programs/OpenAI/Codex/bin"),
                self.local.join("Microsoft/WinGet/Links"),
                self.local.join("pnpm"),
                self.local.join("mise/shims"),
            ]),
            Os::Mac => dirs.extend([
                self.root.join("usr/local/bin"),
                self.root.join("opt/homebrew/bin"),
                h("Library/pnpm"),
                h(".local/share/mise/shims"),
            ]),
            Os::Linux => dirs.extend([
                self.root.join("usr/local/bin"),
                self.root.join("usr/bin"),
                self.root.join("home/linuxbrew/.linuxbrew/bin"),
                h(".local/share/pnpm"),
                h(".local/share/mise/shims"),
            ]),
        }
        if self.os != Os::Windows {
            // Node version managers keep a folder per version.
            dirs.extend(newest(&h(".nvm/versions/node")).into_iter().map(|d| d.join("bin")));
            let fnm = match self.os {
                Os::Mac => h("Library/Application Support/fnm/node-versions"),
                _ => h(".local/share/fnm/node-versions"),
            };
            dirs.extend(newest(&fnm).into_iter().map(|d| d.join("installation/bin")));
        }
        dirs
    }

    /// The CLI inside the agent's desktop app.
    pub fn desktop(&self, agent: Agent) -> Option<PathBuf> {
        let found = match agent {
            Agent::OpenCode => self.opencode(),
            Agent::Codex => self.codex(),
            Agent::Claude => self.claude(),
            Agent::Antigravity => Vec::new(),
        };
        found.into_iter().find(|p| is_program(p))
    }

    fn apps(&self, name: &str) -> [PathBuf; 2] {
        [&self.root, &self.home].map(|r| r.join("Applications").join(name).join("Contents"))
    }

    fn opencode(&self) -> Vec<PathBuf> {
        // The copies the app runs itself, in its data folder. On Windows they
        // come first: running the installed one would hold up its updates.
        let copies = |data: &Path| by_time(&data.join("cli"));
        match self.os {
            Os::Mac => self
                .apps("OpenCode.app")
                .map(|c| c.join("Resources/opencode-cli"))
                .to_vec(),
            Os::Windows => {
                let exe = "opencode-cli.exe";
                let mut v: Vec<PathBuf> = ["rune-opencode.stable", "ai.opencode.desktop"]
                    .iter()
                    .flat_map(|d| copies(&self.roaming.join(d)))
                    .map(|d| d.join(exe))
                    .collect();
                for app in ["ai.opencode.desktop", "OpenCode", "@opencodedesktop"] {
                    let dir = self.local.join("Programs").join(app);
                    v.extend([dir.join(exe), dir.join("resources").join(exe)]);
                }
                v
            }
            Os::Linux => {
                let mut v = vec![
                    self.root.join("usr/share/opencode/opencode-cli"),
                    self.root.join("opt/OpenCode/resources/opencode-cli"),
                ];
                // An AppImage leaves only its copy.
                for data in [".local/share/rune-opencode.stable", ".config/ai.opencode.desktop"] {
                    v.extend(
                        copies(&self.home.join(data))
                            .into_iter()
                            .map(|d| d.join("opencode-cli")),
                    );
                }
                v
            }
        }
    }

    /// Codex's app is called ChatGPT since autumn 2026.
    fn codex(&self) -> Vec<PathBuf> {
        match self.os {
            Os::Mac => ["ChatGPT.app", "Codex.app"]
                .iter()
                .flat_map(|a| self.apps(a))
                .flat_map(|c| {
                    [
                        "Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
                        "Resources/codex-cli/bin/codex",
                        "Resources/codex",
                    ]
                    .map(|p| c.join(p))
                })
                .collect(),
            // Windows keeps other programs out of the Store package; the app
            // puts a copy that runs in a folder per version.
            Os::Windows => {
                let bin = self.local.join("OpenAI/Codex/bin");
                let mut v: Vec<PathBuf> = by_time(&bin).into_iter().map(|d| d.join("codex.exe")).collect();
                v.push(bin.join("codex.exe"));
                v
            }
            Os::Linux => vec![self.root.join("usr/lib/chatgpt/resources/codex")],
        }
    }

    /// Claude's app downloads Claude Code into its data folder the first
    /// time its Code tab opens, a folder per version.
    fn claude(&self) -> Vec<PathBuf> {
        let roots = match self.os {
            Os::Mac => vec![self.home.join("Library/Application Support/Claude")],
            Os::Linux => vec![self.home.join(".config/Claude")],
            Os::Windows => {
                let package = |d: &PathBuf| name(d).to_lowercase().starts_with("claude_");
                let mut v: Vec<PathBuf> = folders(&self.local.join("Claude-Data"))
                    .into_iter()
                    .filter(package)
                    .collect();
                v.extend(
                    folders(&self.local.join("Packages"))
                        .into_iter()
                        .filter(package)
                        .map(|d| d.join("LocalCache/Roaming/Claude")),
                );
                v.push(self.roaming.join("Claude"));
                v
            }
        };
        let mut found = Vec::new();
        for version in roots.iter().flat_map(|r| newest(&r.join("claude-code"))) {
            if self.os == Os::Windows {
                found.push(version.join("claude.exe"));
                found.extend(by_time(&version).into_iter().map(|d| d.join("claude.exe")));
            } else {
                found.push(version.join("claude.app/Contents/MacOS/claude"));
                found.push(version.join("claude"));
            }
        }
        found
    }
}

/// Whether `exe` is OpenCode's desktop app, not its CLI: the Linux packages
/// install the app itself as `/usr/bin/opencode`.
pub fn is_opencode_app(exe: &Path) -> bool {
    let real = exe.canonicalize().unwrap_or_else(|_| exe.to_path_buf());
    let Some(dir) = real.parent() else { return false };
    ["opencode-cli", "opencode-cli.exe", "resources/opencode-cli.exe"]
        .iter()
        .any(|f| dir.join(f).is_file())
        || dir
            .parent()
            .is_some_and(|p| p.join("share/opencode/opencode-cli").is_file())
}

/// Codex's own program behind npm's `codex.js`, which needs `node` on the
/// PATH: an app opened from the Dock may not have it.
pub fn codex_without_node(exe: &Path) -> Option<PathBuf> {
    let js = exe.canonicalize().ok()?;
    if name(&js) != "codex.js" {
        return None;
    }
    // …/@openai/codex/bin/codex.js
    let package = js.parent()?.parent()?;
    let (os, triple) = if cfg!(target_os = "macos") {
        ("darwin", "apple-darwin")
    } else {
        ("linux", "unknown-linux-musl")
    };
    let (arch, cpu) = if cfg!(target_arch = "aarch64") {
        ("arm64", "aarch64")
    } else {
        ("x64", "x86_64")
    };
    let platform = format!("codex-{os}-{arch}");
    [package.join("node_modules/@openai"), package.parent()?.to_path_buf()]
        .iter()
        .map(|d| {
            d.join(&platform)
                .join("vendor")
                .join(format!("{cpu}-{triple}"))
                .join("bin/codex")
        })
        .find(|p| is_program(p))
}

/// The program a Windows `.cmd` shim (npm, pnpm, Yarn) starts, if it starts
/// one directly and not a script.
pub fn shim_target(cmd: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(cmd).ok()?;
    let dir = cmd.parent()?;
    text.split('"')
        .filter_map(|s| s.strip_prefix("%~dp0").or_else(|| s.strip_prefix("%dp0%")))
        .filter(|s| s.to_lowercase().ends_with(".exe") && !s.to_lowercase().ends_with("\\node.exe"))
        .map(|s| {
            s.split(['\\', '/'])
                .filter(|p| !p.is_empty())
                .fold(dir.to_path_buf(), |d, p| d.join(p))
        })
        .find(|p| is_program(p))
}

/// A whole program: installers leave small placeholders.
fn is_program(p: &Path) -> bool {
    p.metadata().is_ok_and(|m| m.is_file() && m.len() > 1 << 20)
}

fn name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The folders in `dir`, without hidden ones (unfinished downloads).
fn folders(dir: &Path) -> Vec<PathBuf> {
    let Ok(all) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    all.flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && !name(p).starts_with('.'))
        .collect()
}

/// Folders named by version ("2.1.351", "v24.1.0"), newest first.
fn newest(dir: &Path) -> Vec<PathBuf> {
    let mut v = folders(dir);
    v.sort_by_cached_key(|p| {
        let parts: Vec<u64> = name(p)
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse().ok())
            .collect();
        std::cmp::Reverse(parts)
    });
    v
}

/// Folders by when they were last changed, newest first.
fn by_time(dir: &Path) -> Vec<PathBuf> {
    let mut v = folders(dir);
    v.sort_by_cached_key(|p| std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const BIG: u64 = 2 << 20;

    fn file(path: &Path, len: u64) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(path).unwrap().set_len(len).unwrap();
    }

    /// Its own empty computer.
    fn places(test: &str, os: Os) -> Places {
        let dir = std::env::temp_dir().join(format!("opentern-locate-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Places {
            os,
            root: dir.clone(),
            home: dir.join("me"),
            roaming: dir.join("me/AppData/Roaming"),
            local: dir.join("me/AppData/Local"),
        }
    }

    #[test]
    fn desktop_apps_bring_their_cli() {
        let cases = [
            (
                Os::Mac,
                Agent::OpenCode,
                "Applications/OpenCode.app/Contents/Resources/opencode-cli",
            ),
            (
                Os::Mac,
                Agent::OpenCode,
                "me/Applications/OpenCode.app/Contents/Resources/opencode-cli",
            ),
            (Os::Mac, Agent::Codex, "Applications/Codex.app/Contents/Resources/codex"),
            (
                Os::Mac,
                Agent::Codex,
                "Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
            ),
            (
                Os::Mac,
                Agent::Claude,
                "me/Library/Application Support/Claude/claude-code/2.1.351/claude.app/Contents/MacOS/claude",
            ),
            (
                Os::Windows,
                Agent::OpenCode,
                "me/AppData/Local/Programs/ai.opencode.desktop/opencode-cli.exe",
            ),
            (
                Os::Windows,
                Agent::OpenCode,
                "me/AppData/Local/Programs/OpenCode/resources/opencode-cli.exe",
            ),
            (
                Os::Windows,
                Agent::Codex,
                "me/AppData/Local/OpenAI/Codex/bin/994e8469124a0d31/codex.exe",
            ),
            (
                Os::Windows,
                Agent::Claude,
                "me/AppData/Local/Claude-Data/claude_abc/claude-code/2.1.351/0f3a/claude.exe",
            ),
            (
                Os::Windows,
                Agent::Claude,
                "me/AppData/Local/Packages/Claude_abc/LocalCache/Roaming/Claude/claude-code/2.1.9/claude.exe",
            ),
            (
                Os::Windows,
                Agent::Claude,
                "me/AppData/Roaming/Claude/claude-code/2.1.9/claude.exe",
            ),
            (Os::Linux, Agent::OpenCode, "usr/share/opencode/opencode-cli"),
            (
                Os::Linux,
                Agent::OpenCode,
                "me/.local/share/rune-opencode.stable/cli/2.6.1-x64-ab12/opencode-cli",
            ),
            (Os::Linux, Agent::Codex, "usr/lib/chatgpt/resources/codex"),
            (Os::Linux, Agent::Claude, "me/.config/Claude/claude-code/2.1.351/claude"),
        ];
        for (i, (os, agent, path)) in cases.into_iter().enumerate() {
            let p = places(&format!("app{i}"), os);
            assert_eq!(p.desktop(agent), None, "{path}");
            let exe = p.root.join(path);
            file(&exe, 100);
            assert_eq!(p.desktop(agent), None, "a placeholder: {path}");
            file(&exe, BIG);
            assert_eq!(p.desktop(agent), Some(exe), "{path}");
            let _ = std::fs::remove_dir_all(&p.root);
        }
    }

    #[test]
    fn the_newest_version_wins_and_unfinished_copies_dont() {
        let p = places("newest", Os::Linux);
        let at = |v: &str| p.home.join(".config/Claude/claude-code").join(v).join("claude");
        for v in ["2.1.99", "2.1.351", "2.1.100"] {
            file(&at(v), BIG);
        }
        assert_eq!(p.desktop(Agent::Claude), Some(at("2.1.351")));
        let _ = std::fs::remove_dir_all(&p.root);

        let p = places("staging", Os::Windows);
        file(&p.local.join("OpenAI/Codex/bin/.staging-ab/codex.exe"), BIG);
        assert_eq!(p.desktop(Agent::Codex), None);
        let _ = std::fs::remove_dir_all(&p.root);
    }

    #[test]
    fn version_managers_folders_are_looked_in() {
        let p = places("nvm", Os::Mac);
        for v in ["v9.0.0", "v24.1.0"] {
            file(&p.home.join(".nvm/versions/node").join(v).join("bin/opencode"), BIG);
        }
        let first = p.bins().into_iter().map(|d| d.join("opencode")).find(|f| f.is_file());
        assert_eq!(first, Some(p.home.join(".nvm/versions/node/v24.1.0/bin/opencode")));
        let _ = std::fs::remove_dir_all(&p.root);
    }

    #[test]
    fn opencodes_window_isnt_its_cli() {
        let p = places("gui", Os::Linux);
        let exe = p.root.join("usr/bin/opencode");
        file(&exe, BIG);
        assert!(!is_opencode_app(&exe));
        file(&p.root.join("usr/share/opencode/opencode-cli"), BIG);
        assert!(is_opencode_app(&exe));
        let _ = std::fs::remove_dir_all(&p.root);
    }

    #[test]
    fn a_shim_leads_to_its_program() {
        let p = places("shim", Os::Windows);
        let npm = p.roaming.join("npm");
        let exe = npm.join("node_modules/@opencode/cli/bin/opencode.exe");
        file(&exe, BIG);
        let cmd = npm.join("opencode.cmd");
        let npm_shim = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\"%dp0%\\node_modules\\@opencode\\cli\\bin\\opencode.exe\"   %*\r\n";
        std::fs::write(&cmd, npm_shim).unwrap();
        assert_eq!(shim_target(&cmd), Some(exe.clone()));
        // Before its postinstall the program is a placeholder.
        file(&exe, 229);
        assert_eq!(shim_target(&cmd), None);
        // A script run by Node isn't a program of its own.
        file(&npm.join("node.exe"), BIG);
        let js = "@IF EXIST \"%~dp0\\node.exe\" (\r\n  \"%~dp0\\node.exe\"  \"%~dp0\\x\\codex.js\" %*\r\n)";
        std::fs::write(&cmd, js).unwrap();
        assert_eq!(shim_target(&cmd), None);
        let _ = std::fs::remove_dir_all(&p.root);
    }

    #[cfg(unix)]
    #[test]
    fn codex_from_npm_runs_without_node() {
        let p = places("codexjs", Os::this());
        let lib = p.home.join("lib/node_modules/@openai");
        let js = lib.join("codex/bin/codex.js");
        file(&js, 5000);
        let link = p.home.join("bin/codex");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&js, &link).unwrap();
        assert_eq!(codex_without_node(&link), None);
        let (os, triple) = if cfg!(target_os = "macos") {
            ("darwin", "apple-darwin")
        } else {
            ("linux", "unknown-linux-musl")
        };
        let (arch, cpu) = if cfg!(target_arch = "aarch64") {
            ("arm64", "aarch64")
        } else {
            ("x64", "x86_64")
        };
        // Beside the package (Bun) and nested in it (npm).
        for dir in [lib.clone(), lib.join("codex/node_modules/@openai")] {
            let exe = dir.join(format!("codex-{os}-{arch}/vendor/{cpu}-{triple}/bin/codex"));
            file(&exe, BIG);
            let real = p.root.canonicalize().unwrap().join(exe.strip_prefix(&p.root).unwrap());
            assert_eq!(codex_without_node(&link), Some(real));
        }
        let _ = std::fs::remove_dir_all(&p.root);
    }
}
