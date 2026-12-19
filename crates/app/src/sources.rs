//! Pine source for the built-ins that have a Pine twin in the conformance
//! corpus (`crates/pine/tests/corpus`, checked bar for bar against the Rust
//! ports). The editor opens these read-only, like TradingView's "Source
//! code", and can copy one into the scripts folder.

/// A built-in written in Pine and shipped with the app, at the path
/// `@opentern/<file>` (never a real folder: the pipeline reads its source
/// from the app, not the disk). It runs like a
/// script (it needs `request.security`, which only scripts have), and the
/// Indicators dialog lists it with the other built-ins.
pub struct Bundled {
    pub file: &'static str,
    pub name: &'static str,
    pub category: opentern_series::study::Category,
    pub source: &'static str,
}

pub const BUNDLED: &[Bundled] = &[
    Bundled {
        file: "@opentern/correlation_coefficient.pine",
        name: "Correlation Coefficient",
        category: opentern_series::study::Category::Oscillators,
        source: include_str!("../assets/scripts/correlation_coefficient.pine"),
    },
    Bundled {
        file: "@opentern/bollinger_bars.pine",
        name: "Bollinger Bars",
        category: opentern_series::study::Category::Bands,
        source: include_str!("../assets/scripts/bollinger_bars.pine"),
    },
    Bundled {
        file: "@opentern/seasonality.pine",
        name: "Seasonality",
        category: opentern_series::study::Category::Trend,
        source: include_str!("../assets/scripts/seasonality.pine"),
    },
    // The chart's perpetual's `…_OI` ticker (`opentern_data::oi`).
    Bundled {
        file: "@opentern/open_interest.pine",
        name: "Open Interest",
        category: opentern_series::study::Category::Volume,
        source: include_str!("../assets/scripts/open_interest.pine"),
    },
    // These use TradingView's own libraries (`opentern_pine::libs`).
    Bundled {
        file: "@opentern/cumulative_volume_delta.pine",
        name: "Cumulative Volume Delta",
        category: opentern_series::study::Category::Volume,
        source: include_str!("../assets/scripts/cumulative_volume_delta.pine"),
    },
    Bundled {
        file: "@opentern/up_down_volume.pine",
        name: "Up/Down Volume",
        category: opentern_series::study::Category::Volume,
        source: include_str!("../assets/scripts/up_down_volume.pine"),
    },
    Bundled {
        file: "@opentern/technical_ratings.pine",
        name: "Technical Ratings",
        category: opentern_series::study::Category::Oscillators,
        source: include_str!("../assets/scripts/technical_ratings.pine"),
    },
];

/// A bundled script's source, by its path (`@opentern/…`).
pub fn bundled_source(file: &str) -> Option<&'static str> {
    BUNDLED.iter().find(|b| b.file == file).map(|b| b.source)
}

/// A script's source: bundled, else from `dir`.
pub fn script_source(dir: &std::path::Path, file: &str) -> std::io::Result<String> {
    match bundled_source(file) {
        Some(s) => Ok(s.to_string()),
        None => std::fs::read_to_string(dir.join(file)),
    }
}

/// (built-in id, Pine source). Only ids that name a built-in are used.
pub const SOURCES: &[(&str, &str)] = &[
    ("ad", include_str!("../../pine/tests/corpus/ad.pine")),
    ("alligator", include_str!("../../pine/tests/corpus/alligator.pine")),
    ("alma", include_str!("../../pine/tests/corpus/alma.pine")),
    ("ao", include_str!("../../pine/tests/corpus/ao.pine")),
    ("aroon", include_str!("../../pine/tests/corpus/aroon.pine")),
    ("atr", include_str!("../../pine/tests/corpus/atr.pine")),
    ("bb", include_str!("../../pine/tests/corpus/bb.pine")),
    ("bbp", include_str!("../../pine/tests/corpus/bbp.pine")),
    ("bbpb", include_str!("../../pine/tests/corpus/bbpb.pine")),
    ("bbw", include_str!("../../pine/tests/corpus/bbw.pine")),
    ("bop", include_str!("../../pine/tests/corpus/bop.pine")),
    ("cci", include_str!("../../pine/tests/corpus/cci.pine")),
    ("chaikin_osc", include_str!("../../pine/tests/corpus/chaikin_osc.pine")),
    ("chop", include_str!("../../pine/tests/corpus/chop.pine")),
    ("chop_zone", include_str!("../../pine/tests/corpus/chop_zone.pine")),
    ("ckstop", include_str!("../../pine/tests/corpus/ckstop.pine")),
    ("cmf", include_str!("../../pine/tests/corpus/cmf.pine")),
    ("cmo", include_str!("../../pine/tests/corpus/cmo.pine")),
    ("coppock", include_str!("../../pine/tests/corpus/coppock.pine")),
    ("crsi", include_str!("../../pine/tests/corpus/crsi.pine")),
    ("dc", include_str!("../../pine/tests/corpus/dc.pine")),
    ("dema", include_str!("../../pine/tests/corpus/dema.pine")),
    ("dmi", include_str!("../../pine/tests/corpus/dmi.pine")),
    ("dmi_ta", include_str!("../../pine/tests/corpus/dmi_ta.pine")),
    ("dpo", include_str!("../../pine/tests/corpus/dpo.pine")),
    ("efi", include_str!("../../pine/tests/corpus/efi.pine")),
    ("ema", include_str!("../../pine/tests/corpus/ema.pine")),
    ("ema_cross", include_str!("../../pine/tests/corpus/ema_cross.pine")),
    ("env", include_str!("../../pine/tests/corpus/env.pine")),
    ("eom", include_str!("../../pine/tests/corpus/eom.pine")),
    ("fisher", include_str!("../../pine/tests/corpus/fisher.pine")),
    ("fractals", include_str!("../../pine/tests/corpus/fractals.pine")),
    ("hma", include_str!("../../pine/tests/corpus/hma.pine")),
    ("hv", include_str!("../../pine/tests/corpus/hv.pine")),
    ("ichimoku", include_str!("../../pine/tests/corpus/ichimoku.pine")),
    ("kc", include_str!("../../pine/tests/corpus/kc.pine")),
    ("kst", include_str!("../../pine/tests/corpus/kst.pine")),
    ("kvo", include_str!("../../pine/tests/corpus/kvo.pine")),
    ("lsma", include_str!("../../pine/tests/corpus/lsma.pine")),
    ("ma_cross", include_str!("../../pine/tests/corpus/ma_cross.pine")),
    ("ma_ribbon", include_str!("../../pine/tests/corpus/ma_ribbon.pine")),
    ("macd", include_str!("../../pine/tests/corpus/macd.pine")),
    (
        "majority_rule",
        include_str!("../../pine/tests/corpus/majority_rule.pine"),
    ),
    ("mass", include_str!("../../pine/tests/corpus/mass.pine")),
    ("mcginley", include_str!("../../pine/tests/corpus/mcginley.pine")),
    ("median", include_str!("../../pine/tests/corpus/median.pine")),
    ("mfi", include_str!("../../pine/tests/corpus/mfi.pine")),
    ("mom", include_str!("../../pine/tests/corpus/mom.pine")),
    ("net_volume", include_str!("../../pine/tests/corpus/net_volume.pine")),
    ("obv", include_str!("../../pine/tests/corpus/obv.pine")),
    ("obv_var", include_str!("../../pine/tests/corpus/obv_var.pine")),
    ("pivots_hl", include_str!("../../pine/tests/corpus/pivots_hl.pine")),
    ("ppo", include_str!("../../pine/tests/corpus/ppo.pine")),
    ("psar", include_str!("../../pine/tests/corpus/psar.pine")),
    ("pvt", include_str!("../../pine/tests/corpus/pvt.pine")),
    ("rci", include_str!("../../pine/tests/corpus/rci.pine")),
    ("rci_ribbon", include_str!("../../pine/tests/corpus/rci_ribbon.pine")),
    ("roc", include_str!("../../pine/tests/corpus/roc.pine")),
    ("rsi", include_str!("../../pine/tests/corpus/rsi.pine")),
    ("rsi_v6", include_str!("../../pine/tests/corpus/rsi_v6.pine")),
    ("rvgi", include_str!("../../pine/tests/corpus/rvgi.pine")),
    ("rvi", include_str!("../../pine/tests/corpus/rvi.pine")),
    ("sma", include_str!("../../pine/tests/corpus/sma.pine")),
    ("smi", include_str!("../../pine/tests/corpus/smi.pine")),
    ("smi_ergodic", include_str!("../../pine/tests/corpus/smi_ergodic.pine")),
    (
        "smi_ergodic_osc",
        include_str!("../../pine/tests/corpus/smi_ergodic_osc.pine"),
    ),
    ("smma", include_str!("../../pine/tests/corpus/smma.pine")),
    ("stderr", include_str!("../../pine/tests/corpus/stderr.pine")),
    ("stdev", include_str!("../../pine/tests/corpus/stdev.pine")),
    ("stoch", include_str!("../../pine/tests/corpus/stoch.pine")),
    ("stochrsi", include_str!("../../pine/tests/corpus/stochrsi.pine")),
    ("supertrend", include_str!("../../pine/tests/corpus/supertrend.pine")),
    ("tema", include_str!("../../pine/tests/corpus/tema.pine")),
    (
        "trend_strength",
        include_str!("../../pine/tests/corpus/trend_strength.pine"),
    ),
    ("trix", include_str!("../../pine/tests/corpus/trix.pine")),
    ("tsi", include_str!("../../pine/tests/corpus/tsi.pine")),
    ("twap", include_str!("../../pine/tests/corpus/twap.pine")),
    ("uo", include_str!("../../pine/tests/corpus/uo.pine")),
    (
        "volatility_stop",
        include_str!("../../pine/tests/corpus/volatility_stop.pine"),
    ),
    ("volume_24h", include_str!("../../pine/tests/corpus/volume_24h.pine")),
    ("vortex", include_str!("../../pine/tests/corpus/vortex.pine")),
    ("vosc", include_str!("../../pine/tests/corpus/vosc.pine")),
    ("vwap", include_str!("../../pine/tests/corpus/vwap.pine")),
    ("vwma", include_str!("../../pine/tests/corpus/vwma.pine")),
    ("willr", include_str!("../../pine/tests/corpus/willr.pine")),
    ("wma", include_str!("../../pine/tests/corpus/wma.pine")),
    ("woodies_cci", include_str!("../../pine/tests/corpus/woodies_cci.pine")),
];

/// The Pine source of a built-in, if it has one.
pub fn of(id: &str) -> Option<&'static str> {
    SOURCES.iter().find(|(k, _)| *k == id).map(|(_, s)| *s)
}
