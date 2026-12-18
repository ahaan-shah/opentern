//! Libraries that ship with the app, so `import TradingView/ta/14` works as
//! on TradingView. Each file is the library's published source, unchanged
//! (but for line endings), under MPL-2.0 (see its header,
//! `THIRD-PARTY-LICENSES.txt` and `docs/indicators.md`). Scripts import an
//! exact version, so old ones stay when a new one is added.

use std::borrow::Cow;

pub struct Lib {
    /// `publisher/name/version`.
    pub path: &'static str,
    pub source: &'static str,
}

macro_rules! lib {
    ($who:literal, $name:literal, $v:literal) => {
        Lib {
            path: concat!($who, "/", $name, "/", $v),
            source: include_str!(concat!("../libs/", $who, "/", $name, "-", $v, ".pine")),
        }
    };
}

/// Each library's versions together, oldest first.
pub const BUNDLED: &[Lib] = &[
    lib!("TradingView", "Color", 2),
    lib!("TradingView", "RelativeValue", 2),
    lib!("TradingView", "RelativeValue", 3),
    lib!("TradingView", "RelativeValue", 4),
    lib!("TradingView", "RiskMetrics", 2),
    lib!("TradingView", "RiskMetrics", 3),
    lib!("TradingView", "Strategy", 4),
    lib!("TradingView", "Strategy", 5),
    lib!("TradingView", "ta", 5),
    lib!("TradingView", "ta", 7),
    lib!("TradingView", "ta", 8),
    lib!("TradingView", "ta", 9),
    lib!("TradingView", "ta", 10),
    lib!("TradingView", "ta", 12),
    lib!("TradingView", "ta", 14),
    lib!("TradingView", "TechnicalRating", 3),
    lib!("TradingView", "ValueAtTime", 1),
    lib!("TradingView", "ValueAtTime", 2),
    lib!("TradingView", "ZigZag", 7),
    lib!("TradingView", "ZigZag", 8),
    lib!("TradingView", "ZigZag", 9),
    lib!("PineCoders", "Alerts", 1),
    lib!("PineCoders", "ConditionalAverages", 2),
    lib!("PineCoders", "getSeries", 3),
    lib!("PineCoders", "lower_tf", 4),
    lib!("PineCoders", "lower_tf", 5),
    lib!("PineCoders", "Strings", 1),
    lib!("PineCoders", "Strings", 2),
    lib!("PineCoders", "Time", 2),
    lib!("PineCoders", "Time", 4),
    lib!("PineCoders", "Time", 5),
    lib!("PineCoders", "VisibleChart", 4),
    lib!("PineCoders", "VisibleChart", 5),
    lib!("jdehorty", "KernelFunctions", 1),
    lib!("jdehorty", "KernelFunctions", 2),
    lib!("jdehorty", "MLExtensions", 1),
    lib!("jdehorty", "MLExtensions", 2),
    lib!("jdehorty", "MLExtensions", 3),
];

/// The bundled library an `import` path names, if any. A version of
/// `TradingView/ta` that isn't here is the next one up that is (scripts
/// written for the missing ones ran on `ta/9` before; the script's log says
/// which it got). The other libraries changed too much between versions.
pub fn bundled(path: &str) -> Option<&'static Lib> {
    if let Some(v) = path.strip_prefix("TradingView/ta/").and_then(|v| v.parse::<u32>().ok())
        && v > 0
    {
        return BUNDLED.iter().find(|l| {
            l.path
                .strip_prefix("TradingView/ta/")
                .and_then(|n| n.parse::<u32>().ok())
                .is_some_and(|n| n >= v)
        });
    }
    BUNDLED.iter().find(|l| l.path == path)
}

/// The versions bundled for `publisher/name`, for error messages.
pub fn bundled_versions(publisher_name: &str) -> Vec<&'static str> {
    BUNDLED
        .iter()
        .filter(|l| l.path.rsplit_once('/').is_some_and(|(pn, _)| pn == publisher_name))
        .map(|l| l.path)
        .collect()
}

/// The folder, in the scripts folder, that holds the user's libraries by
/// version: `libraries/<Author>/<Name>-<version>.pine`.
pub const USER_DIR: &str = "libraries";

/// The import path of a user's library file, if it sits where versions go
/// (`libraries/jdehorty/KernelFunctions-2.pine` is `jdehorty/KernelFunctions/2`).
/// The way back is [`versioned_file`]: the two agree on every name.
pub fn versioned_path(file: &str) -> Option<String> {
    let rest = file.strip_prefix(USER_DIR)?.strip_prefix('/')?;
    let (author, f) = rest.split_once('/')?;
    let (name, v) = f.strip_suffix(".pine")?.rsplit_once('-')?;
    (part(author) && part(name) && version(v)).then(|| format!("{author}/{name}/{v}"))
}

/// Where the user puts the library `import` names (`Author/Name/version`),
/// relative to the scripts folder.
pub fn versioned_file(path: &str) -> Option<String> {
    let mut p = path.split('/');
    let (author, name, v) = (p.next()?, p.next()?, p.next()?);
    (p.next().is_none() && part(author) && part(name) && version(v))
        .then(|| format!("{USER_DIR}/{author}/{name}-{v}.pine"))
}

/// An author or a library name, as one folder or file name.
fn part(s: &str) -> bool {
    !s.is_empty() && !s.contains(['/', '\\', '.', ':'])
}

/// A version as `import` writes it: digits, no sign or leading zero.
fn version(v: &str) -> bool {
    v.parse::<u32>().is_ok() && v.bytes().all(|b| b.is_ascii_digit()) && (v == "0" || !v.starts_with('0'))
}

/// The source `import path` reads, and a note when it isn't that exact
/// library. `own` is the user's libraries (see `Env::libraries`): keyed by
/// import path when versioned, else by `library()` title. In order: a
/// bundled library, the user's exact version, the next bundled
/// `TradingView/ta`, the user's nearest version of it (the next one up,
/// else the newest below), a library titled with its name, the same name
/// by someone else.
pub(crate) fn resolve<'a>(path: &str, own: &'a [(String, String)]) -> Option<(Cow<'a, str>, Option<String>)> {
    let bundled = bundled(path);
    if let Some(l) = bundled.filter(|l| l.path == path) {
        return Some((l.source.into(), None));
    }
    if let Some((_, s)) = own.iter().find(|(k, _)| k == path) {
        return Some((s.as_str().into(), None));
    }
    if let Some(l) = bundled {
        let note = format!(
            "Opentern doesn't have {path}; this script runs with {}, the next version.",
            l.path
        );
        return Some((l.source.into(), Some(note)));
    }
    let instead = |k: &str, s: &'a str| {
        let note = format!("Your scripts don't have {path}; this script runs with {k}.");
        Some((Cow::Borrowed(s), Some(note)))
    };
    let (publisher_name, want) = path.rsplit_once('/').unwrap_or((path, ""));
    let want: u32 = want.parse().unwrap_or(0);
    let versions = |pn: &str| {
        let mut v: Vec<(u32, &'a str, &'a str)> = own
            .iter()
            .filter_map(|(k, s)| {
                let (kpn, kv) = k.rsplit_once('/')?;
                (kpn == pn).then_some(())?;
                Some((kv.parse().ok()?, k.as_str(), s.as_str()))
            })
            .collect();
        v.sort_by_key(|x| x.0);
        v
    };
    let mine = versions(publisher_name);
    if let Some((_, k, s)) = mine.iter().find(|x| x.0 >= want).or(mine.last()) {
        return instead(k, s);
    }
    let name = path.split('/').nth(1).unwrap_or(path);
    if let Some((_, s)) = own.iter().find(|(k, _)| k == name) {
        return Some((s.as_str().into(), None));
    }
    own.iter()
        .filter(|(k, _)| k.contains('/') && k.split('/').nth(1) == Some(name))
        .max_by_key(|(k, _)| k.rsplit('/').next().and_then(|v| v.parse::<u32>().ok()))
        .and_then(|(k, s)| instead(k, s))
}

/// The library an error says is missing (`Author/Name/version`), when the
/// user can add it as their own (see [`versioned_file`]).
pub fn missing_library(error: &str) -> Option<String> {
    let after = |marker: &str| error.split_once(marker).map(|(_, r)| r);
    let rest = after("There's no library ").or_else(|| after("Opentern doesn't have "))?;
    let path = rest.split([' ', ';']).next()?.trim_end_matches('.');
    versioned_file(path).map(|_| path.to_string())
}
