//! Secrets (API keys and tokens) live in the operating system's keychain,
//! never in the workspace database or in logs.
//!
//! Every call here can wait: for the keychain to answer, or for somebody to
//! type an unlock password. Never call one on the UI thread (the app's
//! `keychain.rs` does it in the background).
//!
//! There is no other place to keep a secret: without a keychain, `get` is
//! `None` and `set` an error. Nothing falls back to a file or to memory.

/// What can go wrong, in words of our own.
pub const ERRORS: [&str; 4] = [MISSING, LOCKED, SILENT, BROKEN];
const MISSING: &str = "There's no keychain to use.";
const LOCKED: &str = "The keychain wasn't unlocked.";
const SILENT: &str = "The keychain didn't answer.";
pub const BROKEN: &str = "The keychain returned an error.";

#[cfg(all(unix, not(target_os = "macos")))]
#[path = "secrets/secret_service.rs"]
mod store;

#[cfg(any(target_os = "macos", windows))]
#[path = "secrets/native.rs"]
mod store;

/// A stored secret, if there is one (and the keychain is reachable).
pub fn get(key: &str) -> Option<String> {
    if off() {
        return None;
    }
    store::get(crate::app_name(), key)
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
}

/// Whether a secret is stored; `None` when the keychain can't say. On Linux
/// this never asks for an unlock password.
pub fn has(key: &str) -> Option<bool> {
    if off() {
        return Some(false);
    }
    store::has(crate::app_name(), key).ok()
}

/// Stores (or, with an empty value, removes) a secret. The error never has
/// the secret in it.
pub fn set(key: &str, value: &str) -> Result<(), String> {
    if off() {
        return Err(MISSING.into());
    }
    if value.is_empty() {
        store::remove(crate::app_name(), key)
    } else {
        store::set(crate::app_name(), key, value)
    }
}

/// Tests and drills never reach the keychain of whoever runs them.
fn off() -> bool {
    std::env::var_os("OPENTERN_HEADLESS").is_some()
}
