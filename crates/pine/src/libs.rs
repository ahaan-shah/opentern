//! Libraries that ship with the app, so `import TradingView/ta/14` works as
//! on TradingView. Each file is the library's published source, unchanged
//! (but for line endings), under MPL-2.0 (see its header,
//! `THIRD-PARTY-LICENSES.txt` and `docs/indicators.md`). Scripts import an
//! exact version, so old ones stay when a new one is added.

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
