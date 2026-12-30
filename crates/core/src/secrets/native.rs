//! macOS's Keychain and Windows' Credential Manager, through keyring 3's
//! stores, which wrote every key saved so far.
//!
//! The stores are named directly rather than through `keyring::Entry`: that
//! picks a made-up in-memory store when a feature is missing, and this
//! doesn't compile without the real one.

use keyring::Error;
use keyring::credential::CredentialApi;

#[cfg(target_os = "macos")]
use keyring::macos::MacCredential as Credential;
#[cfg(windows)]
use keyring::windows::WinCredential as Credential;

fn entry(service: &str, key: &str) -> Result<Credential, String> {
    Credential::new_with_target(None, service, key).map_err(|e| e.to_string())
}

pub fn get(service: &str, key: &str) -> Result<Option<String>, String> {
    match entry(service, key)?.get_password() {
        Ok(s) => Ok(Some(s)),
        Err(Error::NoEntry) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

pub fn peek(service: &str, key: &str) -> Result<Option<String>, String> {
    if cfg!(target_os = "macos") {
        return Err(super::LOCKED.into());
    }
    get(service, key)
}

pub fn has(service: &str, key: &str) -> Result<bool, String> {
    get(service, key).map(|s| s.is_some_and(|s| !s.is_empty()))
}

pub fn set(service: &str, key: &str, value: &str) -> Result<(), String> {
    entry(service, key)?.set_password(value).map_err(|e| e.to_string())
}

pub fn remove(service: &str, key: &str) -> Result<(), String> {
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
        assert_eq!(has(&service, "example_key"), Ok(true));
        set(&service, "example_key", "made-up-new ✓").unwrap();
        assert_eq!(get(&service, "example_key"), Ok(Some("made-up-new ✓".into())));
        // And back in the older version.
        assert_eq!(old("example_key").get_password().unwrap(), "made-up-new ✓");
        remove(&service, "example_key").unwrap();
        assert_eq!(get(&service, "example_key"), Ok(None));
        assert_eq!(has(&service, "example_key"), Ok(false));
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
