//! The agent CLIs go through the app's proxy (`opentern_core::net`) by way
//! of the relay (`opentern_core::relay`): an HTTP proxy on 127.0.0.1 with a
//! one-time token, which then speaks whatever the real proxy is. Only for
//! the CLIs the panel starts; nothing else on the computer changes.

use std::process::Command;
use std::sync::Arc;

/// Keeps the relay running while held: keep it as long as the CLI runs.
pub type Lease = Option<Arc<opentern_core::relay::Relay>>;

const PROXY_VARS: [&str; 6] = [
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "ALL_PROXY",
    "all_proxy",
];

/// This computer, which never goes through a proxy.
const LOCAL: &str = "localhost,127.0.0.1,::1";

/// Points `cmd` at the relay when there's a proxy (typed in Settings, or
/// the computer's); with none, leaves it as it is and starts nothing.
pub fn apply(cmd: &mut Command) -> Lease {
    let typed = opentern_core::net::typed().is_some();
    if !typed && opentern_core::net::system_now().is_none() {
        return None;
    }
    let relay = match opentern_core::relay::shared() {
        Ok(r) => r,
        Err(e) => {
            crate::diag::note("proxy relay", &format!("didn't start: {e}"));
            if typed {
                // No quiet direct connection past a typed proxy: point the
                // CLI at a port nothing answers on, so it fails instead.
                for k in PROXY_VARS {
                    cmd.env(k, "http://127.0.0.1:9");
                }
                cmd.env("NO_PROXY", LOCAL);
                cmd.env("no_proxy", LOCAL);
            }
            return None;
        }
    };
    let url = relay.url();
    for k in PROXY_VARS {
        cmd.env(k, &url);
    }
    // A typed proxy is used for everything (it may be there for privacy);
    // the computer's own exceptions still apply to the computer's proxy.
    let mut no_proxy = String::new();
    if !typed {
        for k in ["NO_PROXY", "no_proxy"] {
            if let Ok(v) = std::env::var(k)
                && !v.trim().is_empty()
            {
                no_proxy = v.trim().trim_end_matches(',').to_string();
                break;
            }
        }
    }
    if !no_proxy.is_empty() {
        no_proxy.push(',');
    }
    no_proxy.push_str(LOCAL);
    cmd.env("NO_PROXY", &no_proxy);
    cmd.env("no_proxy", &no_proxy);
    Some(relay)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A variable the CLI gets. Windows' names ignore case (HTTPS_PROXY
    /// and https_proxy are one), so compare as it does.
    fn env(cmd: &Command, k: &str) -> Option<String> {
        cmd.get_envs()
            .filter(|(n, _)| {
                if cfg!(windows) {
                    n.eq_ignore_ascii_case(k)
                } else {
                    *n == k
                }
            })
            .last()
            .and_then(|(_, v)| v.map(|v| v.to_string_lossy().to_string()))
    }

    #[test]
    fn a_typed_proxy_reaches_the_cli_only_as_the_relay() {
        opentern_core::net::set_typed(Some("socks5://me:secret@127.0.0.1:9"));
        let mut cmd = Command::new("true");
        let lease = apply(&mut cmd);
        opentern_core::net::set_typed(None);
        let relay = lease.expect("a relay");
        for k in PROXY_VARS {
            let v = env(&cmd, k).unwrap();
            assert_eq!(v, relay.url());
            assert!(v.contains("@127.0.0.1:"), "{v}");
            assert!(!v.contains("secret"), "the proxy's password stays in the app");
        }
        assert_eq!(env(&cmd, "NO_PROXY").as_deref(), Some(LOCAL));
    }

    /// The real Claude Code and Codex on this computer, each with a
    /// throwaway home, a made-up key and no keychain (so no account of
    /// anyone's is used), behind a typed proxy that records where it was
    /// asked to go: each should reach its service through the relay.
    /// Not agy: it finds its sign-in even so (Dec 2026) and would send a
    /// real message on the account.
    #[test]
    #[ignore]
    fn real_clis_go_through_the_relay() {
        use std::io::{Read, Write};
        use std::net::{TcpListener, TcpStream};
        use std::sync::Mutex;
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let a = asked.clone();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let a = a.clone();
                std::thread::spawn(move || {
                    let mut c = c;
                    let mut head = Vec::new();
                    let mut b = [0u8; 1];
                    while !head.ends_with(b"\r\n\r\n") {
                        if c.read(&mut b).unwrap_or(0) == 0 {
                            return;
                        }
                        head.push(b[0]);
                    }
                    let target = String::from_utf8_lossy(&head)
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("")
                        .to_string();
                    a.lock().unwrap().push(target.clone());
                    let Ok(up) = TcpStream::connect(&target) else { return };
                    c.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
                    let (mut c2, mut up2) = (c.try_clone().unwrap(), up.try_clone().unwrap());
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut c2, &mut up2);
                    });
                    let (mut up, mut c) = (up, c);
                    let _ = std::io::copy(&mut up, &mut c);
                });
            }
        });
        opentern_core::net::set_typed(Some(&format!("http://127.0.0.1:{port}")));
        let home = std::env::temp_dir().join(format!("opentern-relay-clis-{}", std::process::id()));
        let _ = std::fs::create_dir_all(home.join(".codex"));
        let runs: [(&str, &[&str]); 2] = [
            ("claude", &["-p", "hi"]),
            ("codex", &["exec", "--skip-git-repo-check", "hi"]),
        ];
        for (exe, args) in runs {
            asked.lock().unwrap().clear();
            let mut cmd = Command::new(exe);
            cmd.args(args)
                .current_dir(&home)
                .env("HOME", &home)
                .env("CODEX_HOME", home.join(".codex"))
                .env_remove("CLAUDE_CONFIG_DIR")
                .env_remove("DBUS_SESSION_BUS_ADDRESS")
                .env_remove("XDG_RUNTIME_DIR")
                .env("ANTHROPIC_API_KEY", "sk-ant-made-up")
                .env("OPENAI_API_KEY", "sk-made-up")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            super::super::process::not_nested(&mut cmd);
            let _lease = apply(&mut cmd);
            let Ok(mut child) = cmd.spawn() else {
                eprintln!("{exe}: not installed");
                continue;
            };
            let end = std::time::Instant::now() + std::time::Duration::from_secs(40);
            while std::time::Instant::now() < end && child.try_wait().ok().flatten().is_none() {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            let _ = child.kill();
            let out = child.wait_with_output().unwrap();
            let tail = |b: &[u8]| {
                String::from_utf8_lossy(b)
                    .chars()
                    .rev()
                    .take(300)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect::<String>()
            };
            eprintln!(
                "{exe}: through the proxy: {:?}\n  stdout: {}\n  stderr: {}",
                asked.lock().unwrap(),
                tail(&out.stdout).trim(),
                tail(&out.stderr).trim()
            );
        }
        opentern_core::net::set_typed(None);
        let _ = std::fs::remove_dir_all(&home);
    }
}
