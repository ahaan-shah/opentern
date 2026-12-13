//! `keyring` for Android.
//!
//! Android has no OS keychain reachable from a native activity without
//! going through the Java keystore, so entries live in a JSON file inside
//! the app's private data directory (`OPENTERN_DATA_DIR`, set before the
//! store opens). That directory is sandboxed by the OS: no other app can
//! read it. The file is created with mode 0600.
//!
//! The API is the small part of `keyring` 3 that `opentern-core` uses.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug)]
pub enum Error {
    NoEntry,
    PlatformFailure(String),
    BadEncoding,
    TooLong,
    Invalid(String),
    Ambiguous,
    NoStorageAccess(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NoEntry => write!(f, "no matching entry"),
            Error::PlatformFailure(e) => write!(f, "platform failure: {e}"),
            Error::BadEncoding => write!(f, "the password is not valid UTF-8"),
            Error::TooLong => write!(f, "the password is too long"),
            Error::Invalid(e) => write!(f, "invalid entry: {e}"),
            Error::Ambiguous => write!(f, "more than one matching entry"),
            Error::NoStorageAccess(e) => write!(f, "no storage access: {e}"),
        }
    }
}

impl std::error::Error for Error {}

pub struct Entry {
    service: String,
    user: String,
}

impl Entry {
    pub fn new(service: &str, user: &str) -> Result<Self, Error> {
        Ok(Self {
            service: service.to_owned(),
            user: user.to_owned(),
        })
    }

    pub fn get_password(&self) -> Result<String, Error> {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let map = read();
        map.get(&self.key())
            .cloned()
            .ok_or(Error::NoEntry)
    }

    pub fn set_password(&self, password: &str) -> Result<(), Error> {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut map = read();
        map.insert(self.key(), password.to_owned());
        write(&map)
    }

    pub fn delete_credential(&self) -> Result<(), Error> {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut map = read();
        if map.remove(&self.key()).is_none() {
            return Err(Error::NoEntry);
        }
        write(&map)
    }

    fn key(&self) -> String {
        // Unit separator: cannot occur in a service or user name.
        format!("{}\u{1f}{}", self.service, self.user)
    }
}

static LOCK: Mutex<()> = Mutex::new(());

fn path() -> PathBuf {
    let base = std::env::var_os("OPENTERN_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".opentern")))
        .unwrap_or_else(|| PathBuf::from("/data/local/tmp/opentern"));
    base.join("secrets.json")
}

fn read() -> BTreeMap<String, String> {
    std::fs::read(path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn write(map: &BTreeMap<String, String>) -> Result<(), Error> {
    let p = path();
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Error::NoStorageAccess(e.to_string()))?;
    }
    let bytes = serde_json::to_vec_pretty(map).map_err(|e| Error::PlatformFailure(e.to_string()))?;
    std::fs::write(&p, bytes).map_err(|e| Error::NoStorageAccess(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}
