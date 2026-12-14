//! Checking the keyed providers' keys, so Settings → Data providers says at
//! once when one is wrong or its service can't be reached, not only when a
//! chart fails. Each check is one cheap request that needs the key.
//!
//! **Adding a keyed provider** (one that needs a key, a token, an account
//! or a gateway):
//! 1. its keys in `Credentials` (`creds.rs`), loaded in the app's
//!    `dialogs/providers.rs`, with a section there saying where to get them;
//! 2. a variant in `Keyed` and in `Keyed::ALL`: `name` and `check` then
//!    won't compile until it has a name and a check (a method on the
//!    provider doing one cheap request with the key, like `Oanda::check`);
//! 3. if it has a list of symbols to search, an entry in `lists::SOURCES`
//!    (its `key` decides when the list is fetched again).
//!
//! Settings shows a `Problem` under the provider's section; the texts are
//! the app's (`dialogs/providers.rs`), so they're translated.

use crate::creds::Credentials;
use crate::provider::{Error, KEY_REFUSED, REGION_BLOCKED};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Keyed {
    Alpaca,
    Oanda,
    Upstox,
    Ibkr,
}

/// What's wrong with a provider's key or its service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The service refused the key (401 or 403).
    Refused,
    /// The service didn't answer: the connection, the proxy, or (IBKR)
    /// the gateway isn't running.
    Unreachable,
    /// The IBKR gateway answers but isn't logged in.
    NotLoggedIn,
    /// Anything else, as the service said it (an English message: show it
    /// with `trm`).
    Other(String),
}

impl Keyed {
    pub const ALL: [Keyed; 4] = [Keyed::Alpaca, Keyed::Oanda, Keyed::Upstox, Keyed::Ibkr];

    /// Its name as Settings shows it (a brand: not translated).
    pub fn name(self) -> &'static str {
        match self {
            Keyed::Alpaca => "Alpaca",
            Keyed::Oanda => "OANDA",
            Keyed::Upstox => "Upstox",
            Keyed::Ibkr => "IBKR",
        }
    }

    /// Checks its key: None when it has none, else what's wrong, if anything.
    pub fn check(self, c: &Credentials) -> Option<Option<Problem>> {
        let done = |r: crate::provider::Result<()>| r.err().map(problem);
        Some(match self {
            Keyed::Alpaca => {
                let (k, s, sip) = c.alpaca.as_ref()?;
                done(crate::alpaca::Alpaca::new(k, s, *sip).check())
            }
            Keyed::Oanda => {
                let (t, a, live) = c.oanda.as_ref()?;
                done(crate::oanda::Oanda::new(t, a, *live).check())
            }
            Keyed::Upstox => done(crate::upstox::Upstox::new(c.upstox.as_ref()?).check()),
            Keyed::Ibkr => match crate::ibkr::Ibkr::new(c.ibkr.as_ref()?).logged_in() {
                Ok(true) => None,
                Ok(false) => Some(Problem::NotLoggedIn),
                Err(e) => Some(problem(e)),
            },
        })
    }
}

fn problem(e: Error) -> Problem {
    match e {
        Error::Offline => Problem::Unreachable,
        Error::Bad(m) if m == KEY_REFUSED => Problem::Refused,
        Error::Blocked => Problem::Other(REGION_BLOCKED.to_string()),
        Error::Bad(m) | Error::Down(m) => Problem::Other(m),
    }
}

/// Every provider that has a key, checked at once (each on its own
/// thread): what's wrong with each, None when it's fine. Off the UI thread.
pub fn check_all(c: &Credentials) -> Vec<(Keyed, Option<Problem>)> {
    std::thread::scope(|s| {
        let runs: Vec<_> = Keyed::ALL.iter().map(|k| (*k, s.spawn(move || k.check(c)))).collect();
        runs.into_iter()
            .filter_map(|(k, h)| Some((k, h.join().ok()??)))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_keys_no_checks() {
        assert!(check_all(&Credentials::default()).is_empty());
    }

    #[test]
    fn errors_become_problems() {
        assert_eq!(problem(Error::Offline), Problem::Unreachable);
        assert_eq!(problem(Error::Bad(KEY_REFUSED.into())), Problem::Refused);
        assert_eq!(problem(Error::Bad("x".into())), Problem::Other("x".into()));
    }
}
