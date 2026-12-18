//! Where an agent's CLI can be besides the PATH: the folders of package
//! managers, and inside the agent's own desktop app (OpenCode and Codex ship
//! their CLI with it; Antigravity's app has no `agy`; Claude's copy is left
//! alone, its terms being unclear). Read from OpenCode's source (2.6.1; its
//! Rune app's channels from `packages/desktop`, Dec 2026) and from paths in
//! Codex's public issues; `docs/notes/agents.md` → "Finding the CLIs".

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
    /// `%ProgramData%` (Chocolatey).
    pub program_data: PathBuf,
    /// Linux's `$XDG_DATA_HOME` and `$XDG_CONFIG_HOME` (`~/.local/share`,
    /// `~/.config`).
    pub data: PathBuf,
    pub config: PathBuf,
}

impl Places {
    pub fn this() -> Option<Places> {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = var("HOME").or_else(|| var("USERPROFILE"))?;
        let abs = |k: &str| var(k).filter(|p| p.is_absolute());
        Some(Places {
            os: Os::this(),
            root: PathBuf::from("/"),
            roaming: var("APPDATA").unwrap_or_else(|| home.join("AppData/Roaming")),
            local: var("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData/Local")),
            program_data: var("ProgramData").unwrap_or_else(|| PathBuf::from("C:/ProgramData")),
            data: abs("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share")),
            config: abs("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")),
            home,
        })
    }

    /// Folders installers put commands in. An app opened from the Dock or a
    /// launcher often doesn't have them on its PATH.
    pub fn bins(&self) -> Vec<PathBuf> {
        let h = |p: &str| self.home.join(p);
        let mut dirs = vec![
            h(".local/bin"),
            h("bin"),
            h(".claude/local"),
            h(".npm-global/bin"),
            h(".cargo/bin"),
            // OpenCode's install script.
            h(".opencode/bin"),
            h(".bun/bin"),
            h(".volta/bin"),
            h(".yarn/bin"),
            h(".asdf/shims"),
            h(".nodenv/shims"),
        ];
        // npm's own global folder, when it was moved (`npm config set
        // prefix`).
        if let Some(prefix) = self.npm_prefix() {
            dirs.push(if self.os == Os::Windows {
                prefix
            } else {
                prefix.join("bin")
            });
        }
        match self.os {
            Os::Windows => {
                dirs.extend([
                    self.roaming.join("npm"),
                    self.local.join("agy/bin"),
                    self.local.join("Programs/OpenAI/Codex/bin"),
                    self.local.join("Microsoft/WinGet/Links"),
                    self.local.join("pnpm"),
                    self.local.join("mise/shims"),
                    h("scoop/shims"),
                    self.program_data.join("chocolatey/bin"),
                ]);
                // nvm for Windows: npm's commands sit in each version's folder.
                dirs.extend(newest(&self.roaming.join("nvm")));
            }
            Os::Mac => dirs.extend([
                self.root.join("usr/local/bin"),
                self.root.join("opt/homebrew/bin"),
                self.root.join("opt/local/bin"),
                h("Library/pnpm"),
                h(".local/share/mise/shims"),
                h(".nix-profile/bin"),
                self.root.join("run/current-system/sw/bin"),
                self.root.join("nix/var/nix/profiles/default/bin"),
            ]),
            Os::Linux => dirs.extend([
                self.root.join("usr/local/bin"),
                self.root.join("usr/bin"),
                self.root.join("snap/bin"),
                self.root.join("home/linuxbrew/.linuxbrew/bin"),
                h(".linuxbrew/bin"),
                self.data.join("pnpm"),
                self.data.join("mise/shims"),
                h(".nix-profile/bin"),
                self.root.join("run/current-system/sw/bin"),
                self.root.join("nix/var/nix/profiles/default/bin"),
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
            Agent::Claude | Agent::Antigravity => Vec::new(),
        };
        found.into_iter().find(|p| is_program(p))
    }

    fn apps(&self, name: &str) -> [PathBuf; 2] {
        [&self.root, &self.home].map(|r| r.join("Applications").join(name).join("Contents"))
    }

    /// npm's global folder when it was moved: `prefix=` in `~/.npmrc`.
    fn npm_prefix(&self) -> Option<PathBuf> {
        let text = std::fs::read_to_string(self.home.join(".npmrc")).ok()?;
        let line = text.lines().map(str::trim).find_map(|l| l.strip_prefix("prefix"))?;
        let value = line.trim_start().strip_prefix('=')?.trim().trim_matches('"');
        let value = value.replace("${HOME}", &self.home.to_string_lossy());
        let p = match value.strip_prefix("~/") {
            Some(rest) => self.home.join(rest),
            None => PathBuf::from(value),
        };
        p.is_absolute().then_some(p)
    }

    /// OpenCode's desktop app brings its CLI as `opencode-cli`, in every
    /// build: the Electron app and Rune's (2.6+), on its stable, beta and dev
    /// channels and pull requests' builds, each installed and keeping its
    /// files under its own name. They're found by those names' beginnings,
    /// so a channel added later is found too.
    fn opencode(&self) -> Vec<PathBuf> {
        let exe = if self.os == Os::Windows {
            "opencode-cli.exe"
        } else {
            "opencode-cli"
        };
        // The copies each app runs itself, in its data folder (Rune:
        // `rune-opencode`, `.stable`, `.beta`, `.pr-<N>`; Electron: its
        // `ai.opencode.desktop`, `.dev`, `.beta`), newest first. They come
        // first: on Windows running the installed one would hold up its
        // updates, and an AppImage leaves nothing else.
        let data = match self.os {
            Os::Mac => vec![self.home.join("Library/Application Support")],
            Os::Windows => vec![self.roaming.clone()],
            Os::Linux => vec![self.data.clone(), self.config.clone()],
        };
        let mut copies: Vec<PathBuf> = data
            .iter()
            .flat_map(|d| named(d, &["rune-opencode", "opencode-rune", "ai.opencode.desktop"]))
            .flat_map(|d| folders(&d.join("cli")))
            .map(|d| d.join(exe))
            .collect();
        copies.sort_by_cached_key(|p| std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()));
        let installed: Vec<PathBuf> = match self.os {
            // `OpenCode.app`, `OpenCode Dev.app`, `OpenCode (Rune) Beta.app`,
            // `OpenCode (Rune) · <branch>.app`.
            Os::Mac => [&self.root, &self.home]
                .iter()
                .flat_map(|r| named(&r.join("Applications"), &["opencode"]))
                .filter(|a| name(a).to_lowercase().ends_with(".app"))
                .map(|a| a.join("Contents/Resources").join(exe))
                .collect(),
            // `Programs\ai.opencode.desktop`, `ai.opencode.desktop.dev`, the
            // beta's own folder, older `OpenCode` and `@opencodedesktop`.
            Os::Windows => named(
                &self.local.join("Programs"),
                &["ai.opencode", "opencode", "@opencodedesktop"],
            )
            .into_iter()
            .flat_map(|d| [d.join(exe), d.join("resources").join(exe)])
            .collect(),
            // The packages: `/usr/share/opencode` (stable), `opencode-dev`,
            // `opencode-rune` (beta); Electron's under `/opt/OpenCode…`.
            Os::Linux => named(&self.root.join("usr/share"), &["opencode"])
                .into_iter()
                .map(|d| d.join(exe))
                .chain(
                    named(&self.root.join("opt"), &["opencode"])
                        .into_iter()
                        .flat_map(|d| [d.join("resources").join(exe), d.join(exe)]),
                )
                .collect(),
        };
        copies.extend(installed);
        copies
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
}

/// Whether `exe` is OpenCode's desktop app, not its CLI: the Linux packages
/// install the app itself as `/usr/bin/opencode`.
pub fn is_opencode_app(exe: &Path) -> bool {
    let real = exe.canonicalize().unwrap_or_else(|_| exe.to_path_buf());
    // A link to the app's own CLI (macOS's "Install CLI" makes one) is the
    // CLI, though the CLI's folder holds `opencode-cli`: it is that file.
    if name(&real).to_lowercase().starts_with("opencode-cli") {
        return false;
    }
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

/// The folders in `dir` whose names start with one of `starts` (any case),
/// the shortest name first: the stable build's own name (`opencode`,
/// `OpenCode.app`) before its channels'.
fn named(dir: &Path, starts: &[&str]) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = folders(dir)
        .into_iter()
        .filter(|p| {
            let n = name(p).to_lowercase();
            starts.iter().any(|s| n.starts_with(s))
        })
        .collect();
    v.sort_by_cached_key(|p| (name(p).len(), name(p)));
    v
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
            program_data: dir.join("ProgramData"),
            data: dir.join("me/.local/share"),
            config: dir.join("me/.config"),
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
            (Os::Linux, Agent::OpenCode, "usr/share/opencode/opencode-cli"),
            (
                Os::Linux,
                Agent::OpenCode,
                "me/.local/share/rune-opencode.stable/cli/2.6.1-x64-ab12/opencode-cli",
            ),
            (Os::Linux, Agent::Codex, "usr/lib/chatgpt/resources/codex"),
            // OpenCode's Rune app on each channel (issue #139), and Electron's.
            (Os::Linux, Agent::OpenCode, "usr/share/opencode-dev/opencode-cli"),
            (Os::Linux, Agent::OpenCode, "usr/share/opencode-rune/opencode-cli"),
            (
                Os::Linux,
                Agent::OpenCode,
                "me/.local/share/rune-opencode/cli/2.6.4-x64-cd34/opencode-cli",
            ),
            (
                Os::Linux,
                Agent::OpenCode,
                "me/.local/share/rune-opencode.beta/cli/2.6.4-x64-ef56/opencode-cli",
            ),
            (
                Os::Linux,
                Agent::OpenCode,
                "me/.config/ai.opencode.desktop.dev/cli/1.19.6/opencode-cli",
            ),
            (Os::Linux, Agent::OpenCode, "opt/OpenCode Dev/resources/opencode-cli"),
            (
                Os::Mac,
                Agent::OpenCode,
                "Applications/OpenCode Dev.app/Contents/Resources/opencode-cli",
            ),
            (
                Os::Mac,
                Agent::OpenCode,
                "Applications/OpenCode (Rune) Beta.app/Contents/Resources/opencode-cli",
            ),
            (
                Os::Mac,
                Agent::OpenCode,
                "me/Library/Application Support/rune-opencode/cli/2.6.4-arm64-ab12/opencode-cli",
            ),
            (
                Os::Windows,
                Agent::OpenCode,
                "me/AppData/Local/Programs/ai.opencode.desktop.dev/opencode-cli.exe",
            ),
            (
                Os::Windows,
                Agent::OpenCode,
                "me/AppData/Local/Programs/OpenCode (Rune) Beta/opencode-cli.exe",
            ),
            (
                Os::Windows,
                Agent::OpenCode,
                "me/AppData/Roaming/rune-opencode/cli/2.6.4-x64-ab12/opencode-cli.exe",
            ),
            (
                Os::Windows,
                Agent::OpenCode,
                "me/AppData/Roaming/rune-opencode.beta/cli/2.6.4-x64-ab12/opencode-cli.exe",
            ),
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
    fn unfinished_copies_dont_count() {
        let p = places("staging", Os::Windows);
        file(&p.local.join("OpenAI/Codex/bin/.staging-ab/codex.exe"), BIG);
        assert_eq!(p.desktop(Agent::Codex), None);
        let _ = std::fs::remove_dir_all(&p.root);
    }

    #[test]
    fn claudes_app_is_left_alone() {
        let p = places("claude", Os::Linux);
        file(&p.home.join(".config/Claude/claude-code/2.1.351/claude"), BIG);
        assert_eq!(p.desktop(Agent::Claude), None);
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

    /// macOS's "Install CLI" links `/usr/local/bin/opencode` to the app's
    /// own `opencode-cli`: that's the CLI, though `opencode-cli` sits there.
    #[cfg(unix)]
    #[test]
    fn a_link_to_the_apps_cli_is_the_cli() {
        let p = places("cli-link", Os::Mac);
        let cli = p.root.join("Applications/OpenCode.app/Contents/Resources/opencode-cli");
        file(&cli, BIG);
        file(&p.root.join("Applications/OpenCode.app/Contents/MacOS/OpenCode"), BIG);
        let link = p.root.join("usr/local/bin/opencode");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&cli, &link).unwrap();
        assert!(!is_opencode_app(&link));
        let _ = std::fs::remove_dir_all(&p.root);
    }

    /// The stable app wins over its channels, and the newest copy the apps
    /// made over an older one.
    #[test]
    fn opencodes_builds_in_order() {
        let p = places("order", Os::Linux);
        for d in ["opencode-rune", "opencode-dev", "opencode"] {
            file(&p.root.join("usr/share").join(d).join("opencode-cli"), BIG);
        }
        assert_eq!(
            p.desktop(Agent::OpenCode),
            Some(p.root.join("usr/share/opencode/opencode-cli"))
        );
        let old = p.data.join("rune-opencode.stable/cli/2.6.1-x64-a/opencode-cli");
        file(&old, BIG);
        std::thread::sleep(std::time::Duration::from_millis(20));
        let new = p.data.join("rune-opencode/cli/2.6.4-x64-b/opencode-cli");
        file(&new, BIG);
        assert_eq!(p.desktop(Agent::OpenCode), Some(new));
        let _ = std::fs::remove_dir_all(&p.root);
    }

    /// Package managers' folders: Snap, Scoop, Chocolatey, nvm for
    /// Windows, and npm's own folder moved in `~/.npmrc`.
    #[test]
    fn package_managers_folders() {
        let p = places("bins", Os::Linux);
        assert!(p.bins().contains(&p.root.join("snap/bin")));
        file(&p.home.join(".npmrc"), 0);
        std::fs::write(p.home.join(".npmrc"), "fund=false\nprefix = ~/.npm-packages\n").unwrap();
        assert!(p.bins().contains(&p.home.join(".npm-packages/bin")));
        let _ = std::fs::remove_dir_all(&p.root);
        let w = places("bins-win", Os::Windows);
        std::fs::create_dir_all(w.roaming.join("nvm/v22.11.0")).unwrap();
        let bins = w.bins();
        for d in [
            w.home.join("scoop/shims"),
            w.program_data.join("chocolatey/bin"),
            w.roaming.join("nvm/v22.11.0"),
        ] {
            assert!(bins.contains(&d), "{d:?}");
        }
        let _ = std::fs::remove_dir_all(&w.root);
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
