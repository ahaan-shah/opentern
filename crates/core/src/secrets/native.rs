//! macOS's Keychain and Windows' Credential Manager, through keyring 3's
//! stores, which wrote every key saved so far.
//!
//! The stores are named directly rather than through `keyring::Entry`: that
//! picks a made-up in-memory store when a feature is missing, and this
//! doesn't compile without the real one.

use keyring::Error;
use keyring::credential::CredentialApi;

use std::sync::{RwLock, RwLockReadGuard};

#[cfg(target_os = "macos")]
use keyring::macos::MacCredential as Credential;
#[cfg(windows)]
use keyring::windows::WinCredential as Credential;

fn entry(service: &str, key: &str) -> Result<Credential, String> {
    Credential::new_with_target(None, service, key).map_err(|e| e.to_string())
}

/// Whether macOS may show its dialogs is one switch for the whole program:
/// calls that may ask share this, and [`peek`], which turns it off, takes it
/// alone.
static DIALOGS: RwLock<()> = RwLock::new(());

fn may_ask() -> RwLockReadGuard<'static, ()> {
    DIALOGS.read().unwrap_or_else(|e| e.into_inner())
}

fn value(service: &str, key: &str) -> Result<Option<String>, String> {
    match entry(service, key)?.get_password() {
        Ok(s) => Ok(Some(s)),
        Err(Error::NoEntry) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

pub fn get(service: &str, key: &str) -> Result<Option<String>, String> {
    let _ask = may_ask();
    value(service, key)
}

/// Windows never asks. On macOS a call that would is refused instead.
#[cfg(windows)]
pub fn peek(service: &str, key: &str) -> Result<Option<String>, String> {
    value(service, key)
}

#[cfg(target_os = "macos")]
pub fn peek(service: &str, key: &str) -> Result<Option<String>, String> {
    use security_framework::os::macos::keychain::SecKeychain;
    use std::sync::TryLockError;
    // (A dialog is up, perhaps: this one can wait.)
    let _alone = match DIALOGS.try_write() {
        Ok(g) => g,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => return Err(super::LOCKED.into()),
    };
    // Back on when this goes, before the lock does.
    let _quiet = SecKeychain::disable_user_interaction().map_err(|_| super::BROKEN.to_string())?;
    value(service, key).map_err(|_| super::LOCKED.into())
}

/// Neither says when it was unlocked: the app looks again when it's returned
/// to.
pub struct Watch;

pub fn watch(_news: impl Fn() + Send + 'static) -> Option<Watch> {
    None
}

pub fn set(service: &str, key: &str, value: &str) -> Result<(), String> {
    let _ask = may_ask();
    entry(service, key)?.set_password(value).map_err(|e| e.to_string())
}

pub fn remove(service: &str, key: &str) -> Result<(), String> {
    let _ask = may_ask();
    let e = entry(service, key)?;
    match e.delete_credential() {
        // macOS doesn't say whether it was deleted.
        Ok(()) => match e.get_credential() {
            Err(Error::NoEntry) => Ok(()),
            _ => Err("The key is still in your keychain.".into()),
        },
        Err(Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// The real keychain of whoever runs this, so only on CI's own machines, and
/// under a made-up name that's cleaned up.
#[cfg(test)]
mod tests {
    use super::*;

    struct Clean<'a>(&'a str);
    impl Drop for Clean<'_> {
        fn drop(&mut self) {
            let _ = remove(self.0, "example_key");
            let _ = remove(self.0, "another_key");
        }
    }

    #[test]
    fn a_key_from_an_older_version_is_read_replaced_and_removed() {
        if std::env::var_os("CI").is_none() {
            return;
        }
        let service = format!("opentern-test-{}", std::process::id());
        let _clean = Clean(&service);
        // As every version until 0.4.1 did.
        let old = |key: &str| keyring::Entry::new(&service, key).unwrap();
        old("example_key").set_password("made-up-old").unwrap();
        old("another_key").set_password("made-up-other").unwrap();
        assert_eq!(get(&service, "example_key"), Ok(Some("made-up-old".into())));
        // (It gives way to the other test's calls.)
        let look = |key: &str| {
            for _ in 0..200 {
                match peek(&service, key) {
                    Err(e) if e == super::super::LOCKED => std::thread::sleep(std::time::Duration::from_millis(50)),
                    r => return r,
                }
            }
            Err("locked all along".into())
        };
        assert_eq!(look("example_key"), Ok(Some("made-up-old".into())));
        assert_eq!(look("a_third_key"), Ok(None));
        set(&service, "example_key", "made-up-new ✓").unwrap();
        assert_eq!(get(&service, "example_key"), Ok(Some("made-up-new ✓".into())));
        // And back in the older version.
        assert_eq!(old("example_key").get_password().unwrap(), "made-up-new ✓");
        remove(&service, "example_key").unwrap();
        assert_eq!(get(&service, "example_key"), Ok(None));
        // Asking is allowed again after a look that didn't.
        #[cfg(target_os = "macos")]
        assert!(security_framework::os::macos::keychain::SecKeychain::user_interaction_allowed().unwrap());
        assert!(matches!(old("example_key").get_password(), Err(Error::NoEntry)));
        // Removing what isn't there is fine; the other key stayed.
        remove(&service, "example_key").unwrap();
        assert_eq!(get(&service, "another_key"), Ok(Some("made-up-other".into())));
    }

    #[test]
    fn an_error_never_has_the_secret_in_it() {
        if std::env::var_os("CI").is_none() {
            return;
        }
        let service = format!("opentern-test-long-{}", std::process::id());
        let _clean = Clean(&service);
        // Too long for Windows; macOS takes it.
        let long = "canary".repeat(1000);
        if let Err(e) = set(&service, "example_key", &long) {
            assert!(!e.contains("canary"), "{e}");
        }
    }
}
