//! Secrets (API keys and tokens) live in the operating system's keychain,
//! never in the workspace database or in logs.
//!
//! Every call here can wait: for the keychain to answer, or for somebody to
//! type an unlock password. Never call one on the UI thread (the app's
//! `keychain.rs` does it in the background).
//!
//! There is no other place to keep a secret: without a keychain, `get` is
//! `None` and `set` an error. Nothing falls back to a file or to memory.

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard};

/// What can go wrong, in words of our own.
pub const ERRORS: [&str; 4] = [MISSING, LOCKED, SILENT, BROKEN];
const MISSING: &str = "There's no keychain to use.";
pub const LOCKED: &str = "The keychain wasn't unlocked.";
const SILENT: &str = "The keychain didn't answer.";
pub const BROKEN: &str = "The keychain returned an error.";

#[cfg(all(unix, not(target_os = "macos")))]
#[path = "secrets/secret_service.rs"]
mod store;

#[cfg(any(target_os = "macos", windows))]
#[path = "secrets/native.rs"]
mod store;

pub use store::Watch;

/// The keys whose unlock dialog was dismissed or left unanswered, or that
/// couldn't be read for another reason: while there is one, nothing asks
/// again by itself.
static UNREAD: Mutex<Unread> = Mutex::new(Unread(BTreeSet::new()));

struct Unread(BTreeSet<String>);

impl Unread {
    fn heard<T>(&mut self, key: &str, r: &Result<T, String>) {
        match r {
            Ok(_) => {
                self.0.remove(key);
            }
            // (No keychain at all: nobody was asked.)
            Err(e) if e == MISSING => {}
            Err(_) => {
                self.0.insert(key.into());
            }
        }
    }
}

fn unread() -> MutexGuard<'static, Unread> {
    UNREAD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Reads with `ask`, or with `quiet` when somebody was asked already and
/// didn't unlock it.
fn once<T>(
    unread: impl Fn() -> MutexGuard<'static, Unread>,
    key: &str,
    ask: impl FnOnce() -> Result<T, String>,
    quiet: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    // (Not held while somebody types a password.)
    let asked = !unread().0.is_empty();
    let r = if asked { quiet() } else { ask() };
    unread().heard(key, &r);
    r
}

/// Somebody wants a key now (a Test button): the next read may ask for the
/// unlock password again.
pub fn ask_again() {
    unread().0.clear();
}

/// A stored secret, if there is one (and the keychain is reachable).
pub fn get(key: &str) -> Option<String> {
    read(key).ok().flatten()
}

/// [`get`], telling "there's none" from "the keychain can't say". It may ask
/// for the unlock password, but only once: dismissed, it stays dismissed
/// until the keychain is unlocked ([`ask_again`]).
pub fn read(key: &str) -> Result<Option<String>, String> {
    if off() {
        return Err(MISSING.into());
    }
    let name = crate::app_name();
    let r = once(unread, key, || store::get(name, key), || store::peek(name, key));
    Ok(r?.filter(|s| !s.is_empty()))
}

/// [`read`] without ever asking for an unlock password.
pub fn peek(key: &str) -> Result<Option<String>, String> {
    if off() {
        return Err(MISSING.into());
    }
    let r = store::peek(crate::app_name(), key);
    if r.is_ok() {
        unread().heard(key, &r);
    }
    Ok(r?.filter(|s| !s.is_empty()))
}

/// Tells when it may be worth another [`peek`]: calls `news` whenever the
/// keychain says something changed, until what this gives back is dropped.
/// Only Linux's does; elsewhere, and without a D-Bus, it's `None`.
pub fn watch(news: impl Fn() + Send + 'static) -> Option<Watch> {
    if off() { None } else { store::watch(news) }
}

/// Whether a secret is stored; `None` when the keychain can't say. On Linux
/// this never asks for an unlock password.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn has(key: &str) -> Option<bool> {
    if off() {
        return Some(false);
    }
    store::has(crate::app_name(), key).ok()
}

/// Whether a secret is stored; `None` when the keychain can't say. (macOS
/// can ask for this too, so it's a [`read`].)
#[cfg(any(target_os = "macos", windows))]
pub fn has(key: &str) -> Option<bool> {
    if off() {
        return Some(false);
    }
    read(key).ok().map(|s| s.is_some())
}

/// Stores (or, with an empty value, removes) a secret. The error never has
/// the secret in it.
pub fn set(key: &str, value: &str) -> Result<(), String> {
    if off() {
        return Err(MISSING.into());
    }
    let r = if value.is_empty() {
        store::remove(crate::app_name(), key)
    } else {
        store::set(crate::app_name(), key, value)
    };
    unread().heard(key, &r);
    r
}

/// Tests and drills never reach the keychain of whoever runs them.
fn off() -> bool {
    std::env::var_os("OPENTERN_HEADLESS").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Dismissed once, the dialog doesn't come back for any key, however
    /// often one is wanted; unlocked, or wanted by somebody, it may again.
    #[test]
    fn a_dismissed_unlock_stays_dismissed() {
        static ASKED: Mutex<Unread> = Mutex::new(Unread(BTreeSet::new()));
        let (dialogs, locked) = (Cell::new(0), Cell::new(true));
        let answer = || match locked.get() {
            true => Err(LOCKED.to_string()),
            false => Ok(()),
        };
        let read = |key: &str| {
            let ask = || {
                dialogs.set(dialogs.get() + usize::from(locked.get()));
                answer()
            };
            once(|| ASKED.lock().unwrap(), key, ask, answer)
        };
        for key in ["a", "b", "a", "c"] {
            assert_eq!(read(key), Err(LOCKED.into()));
        }
        assert_eq!(dialogs.get(), 1);
        locked.set(false);
        for key in ["a", "b", "c"] {
            assert_eq!(read(key), Ok(()));
        }
        // Locked again, days later: once more.
        locked.set(true);
        assert!(read("b").is_err() && read("b").is_err());
        assert_eq!(dialogs.get(), 2);
        // No keychain yet: nobody was asked, so the first real one may.
        ASKED.lock().unwrap().0.clear();
        ASKED.lock().unwrap().heard("a", &Err::<(), _>(MISSING.into()));
        assert!(read("a").is_err());
        assert_eq!(dialogs.get(), 3);
    }
}
