//! What a market is about, whatever it's quoted in or wrapped as: the coin
//! of a pair or perpetual on any exchange (`BTCFDUSD`, `ARBUSD`,
//! `1000PEPEUSDT.P`, `kPEPEUSDC.P`, open interest), or the share,
//! commodity, index or currency a perpetual or a token follows
//! (Hyperliquid's `XYZ_TSLAUSDC.P`, Binance's `XAUUSDT.P`, Bybit's
//! `AAPLXUSDT`). News, logos, the market overview and the related-pairs
//! lookup all ask here, so a new kind of ticker is taught once.

use opentern_core::{AssetKind, Follows, Symbol, oi_perp, perp_follows, split_quote};

/// What a market follows when it isn't its own thing (a coin, or a stock
/// on its exchange).
#[derive(Clone, Debug, PartialEq)]
pub enum Underlying {
    /// A US share or fund, by its ticker ("TSLA", "BRK.B").
    UsShare(String),
    /// A commodity, index, currency pair or other listed thing, as the
    /// symbol we chart it as, its description its plain name ("Gold").
    Listed(Symbol),
    /// No symbol of its own (a private company, a gauge): its ticker on
    /// the market, and its name when known ("OAI", "OpenAI").
    Unlisted { ticker: String, name: Option<&'static str> },
}

/// A crypto market's coin, upper case: `BTC` from `BINANCE:BTCFDUSD`,
/// `KRAKEN:XBTUSD`, `COINBASE:BTC-USD`, `BYBIT:BTCUSDT.P` or its open
/// interest; `PEPE` from `1000PEPEUSDT.P` and `kPEPEUSDC.P`. None for
/// anything that isn't crypto, and for a Hyperliquid builder dex's market
/// ([`underlying`] says what that is).
pub fn coin(s: &Symbol) -> Option<String> {
    if let Some(perp) = oi_perp(&s.id) {
        return coin(&Symbol {
            kind: AssetKind::Crypto,
            ..Symbol::bare(perp)
        });
    }
    if s.kind != AssetKind::Crypto {
        return None;
    }
    let ex = s.exchange();
    let t = s.ticker();
    let t = t.strip_suffix(".P").unwrap_or(t);
    if ex == "HYPERLIQUID" && t.contains('_') {
        return None;
    }
    let flat: String = t.chars().filter(|c| !matches!(c, '-' | '/' | '_' | ':')).collect();
    let upper = flat.to_ascii_uppercase();
    // Surest first: the quote the exchange gave, then the coin its
    // description names (when it's how the ticker starts), then the
    // quotes we know.
    let cur = s.currency.trim().to_ascii_uppercase();
    let described = s
        .description
        .split(" / ")
        .next()
        .map(str::trim)
        .filter(|b| !b.is_empty() && b.len() < flat.len() && upper.starts_with(&b.to_ascii_uppercase()))
        .map(str::len);
    let n = if !cur.is_empty() && upper.len() > cur.len() && upper.ends_with(&cur) {
        flat.len() - cur.len()
    } else if let Some(n) = described {
        n
    } else {
        split_quote(ex, &flat).map_or(flat.len(), |(b, _)| b.len())
    };
    let base = unscaled(&flat[..n], ex == "HYPERLIQUID").to_ascii_uppercase();
    let base = match base.as_str() {
        "XBT" => "BTC".to_string(),
        "XDG" => "DOGE".to_string(),
        _ => base,
    };
    (!base.is_empty() && base.chars().all(|c| c.is_ascii_alphanumeric())).then_some(base)
}

/// A coin counted in thousands or millions (`1000PEPE`, `10000SATS`,
/// `1MBABYDOGE`, Hyperliquid's `kPEPE`): the coin itself. `1INCH` stays.
fn unscaled(b: &str, hyperliquid: bool) -> &str {
    if hyperliquid
        && let Some(c) = b
            .strip_prefix('k')
            .filter(|c| c.starts_with(|ch: char| ch.is_ascii_uppercase()))
    {
        return c;
    }
    ["1000000", "10000", "1000", "1M"]
        .iter()
        .find_map(|m| {
            b.strip_prefix(m)
                .filter(|c| c.len() >= 2 && c.starts_with(|ch: char| ch.is_ascii_alphabetic()))
        })
        .unwrap_or(b)
}

/// What `s` follows, if it isn't its own thing: open interest its
/// perpetual's; a perpetual on a share, commodity or currency pair (as the
/// exchange's list marks it in the description); a tokenized share; a
/// Hyperliquid builder dex's market. None for coins and for everything
/// that is what it says (stocks, indices, futures on their exchange).
pub fn underlying(s: &Symbol) -> Option<Underlying> {
    if let Some(perp) = oi_perp(&s.id) {
        return underlying(&Symbol {
            id: perp.to_string(),
            ..s.clone()
        });
    }
    if let Some(f) = perp_follows(s) {
        let base = s
            .description
            .split(" / ")
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_uppercase();
        if base.is_empty() || !base.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        return match f {
            Follows::Stock => Some(Underlying::UsShare(
                match base.as_str() {
                    "BRKB" => "BRK.B",
                    "BRKA" => "BRK.A",
                    b => b,
                }
                .to_string(),
            )),
            Follows::Commodity => {
                let c = Symbol {
                    kind: AssetKind::Commodity,
                    ..Symbol::bare(&format!("PERP:{base}"))
                };
                let name = commodity_name(opentern_core::commodity_of(&c)?);
                Some(Underlying::Listed(Symbol {
                    description: name.into(),
                    ..c
                }))
            }
            Follows::Forex => {
                let pair = if base.len() == 3 { format!("{base}USD") } else { base };
                Some(Underlying::Listed(forex(&pair)))
            }
        };
    }
    if s.kind == AssetKind::Crypto
        && let Some(c) = coin(s)
        && let Some((_, share)) = TOKENIZED.iter().find(|(t, _)| t.eq_ignore_ascii_case(&c))
    {
        return Some(Underlying::UsShare(share.to_string()));
    }
    let c = crate::hyperliquid::underlying(s)?.to_ascii_uppercase();
    let listed = |id: &str, kind, name: &str| {
        Some(Underlying::Listed(Symbol {
            kind,
            description: name.into(),
            ..Symbol::bare(id)
        }))
    };
    match c.as_str() {
        "GOLD" => listed("COMEX:GC1!", AssetKind::Commodity, "Gold"),
        "SILVER" => listed("COMEX:SI1!", AssetKind::Commodity, "Silver"),
        "COPPER" => listed("COMEX:HG1!", AssetKind::Commodity, "Copper"),
        "PLATINUM" => listed("NYMEX:PL1!", AssetKind::Commodity, "Platinum"),
        "PALLADIUM" => listed("NYMEX:PA1!", AssetKind::Commodity, "Palladium"),
        "CL" | "WTI" => listed("NYMEX:CL1!", AssetKind::Commodity, "WTI Crude Oil"),
        "BRENTOIL" | "BRENT" => listed("ICEEUR:BRN1!", AssetKind::Commodity, "Brent Crude Oil"),
        "NATGAS" => listed("NYMEX:NG1!", AssetKind::Commodity, "Natural Gas"),
        "HO" => listed("NYMEX:HO1!", AssetKind::Commodity, "Heating Oil"),
        "EUR" => Some(Underlying::Listed(forex("EURUSD"))),
        "GBP" => Some(Underlying::Listed(forex("GBPUSD"))),
        "JPY" => Some(Underlying::Listed(forex("USDJPY"))),
        "SP500" => listed("SP:SPX", AssetKind::Index, "S&P 500"),
        "XYZ100" => listed("NASDAQ:NDX", AssetKind::Index, "Nasdaq 100"),
        "JP225" => listed("TVC:NI225", AssetKind::Index, "Nikkei 225"),
        "KR200" => listed("TVC:KOSPI", AssetKind::Index, "KOSPI"),
        "NIFTY" => listed("NSE:NIFTY", AssetKind::Index, "Nifty 50"),
        "2Y" | "10Y" | "30Y" => listed("TVC:US10Y", AssetKind::Index, "US Treasury yields"),
        "RELIANCE" => listed("NSE:RELIANCE", AssetKind::Stock, "Reliance Industries"),
        n if UNLISTED.contains(&n) || !n.chars().all(|ch| ch.is_ascii_alphanumeric()) => Some(Underlying::Unlisted {
            name: crate::hyperliquid::name_of(n),
            ticker: c,
        }),
        _ => Some(Underlying::UsShare(c)),
    }
}

/// A currency pair as a symbol: `EURUSD` → `FX:EURUSD`, "EUR/USD".
fn forex(pair: &str) -> Symbol {
    let description = if pair.len() == 6 {
        format!("{}/{}", &pair[..3], &pair[3..])
    } else {
        pair.to_string()
    };
    Symbol {
        kind: AssetKind::Forex,
        description,
        ..Symbol::bare(&format!("FX:{pair}"))
    }
}

/// A commodity's plain name, from `commodity_of`'s ("wti" → "WTI Crude Oil").
fn commodity_name(c: &str) -> &'static str {
    match c {
        "gold" => "Gold",
        "silver" => "Silver",
        "platinum" => "Platinum",
        "palladium" => "Palladium",
        "copper" => "Copper",
        "wti" => "WTI Crude Oil",
        "brent" => "Brent Crude Oil",
        "natgas" => "Natural Gas",
        "gasoline" => "Gasoline",
        "heating-oil" => "Heating Oil",
        "wheat" => "Wheat",
        "corn" => "Corn",
        "soybeans" => "Soybeans",
        "coffee" => "Coffee",
        "sugar" => "Sugar",
        "cocoa" => "Cocoa",
        "cotton" => "Cotton",
        "cattle" => "Live Cattle",
        _ => "Commodities",
    }
}

/// Hyperliquid's builder-dex markets that aren't a listed company, a
/// commodity, a currency or an index we know: private companies, crypto
/// gauges, foreign shares with no US ticker. Their logo is a letter, never
/// a look-alike; their news is searched by name.
const UNLISTED: [&str; 26] = [
    "OAI",
    "ANTH",
    "ANT",
    "SPCX",
    "MINIMAX",
    "ZHIPU",
    "SHEIN",
    "UNITREE",
    "CXMT",
    "JIO",
    "TOTAL2",
    "OTHERS",
    "BTCD",
    "BVIV",
    "PURRDAT",
    "ANSEM",
    "SMSN",
    "SKHX",
    "SKHY",
    "SOFTBANK",
    "HYUNDAI",
    "KIOXIA",
    "XIAOMI",
    "TCNT",
    "CAMBRICON",
    "GIGADEV",
];

/// US shares and funds traded as tokens on crypto exchanges (Bybit's
/// xStocks, Binance's bStocks): the coin and the share it follows. Taken
/// from the exchanges' own lists (Dec 2026: Bybit's `symbolType: xstocks`,
/// Binance's products named "… (bStocks)"), never guessed from the suffix:
/// BB, CVX and BEAMX are coins of their own. Private companies are left out
/// (a letter, as on Hyperliquid). New listings: add them here.
const TOKENIZED: [(&str, &str); 116] = [
    ("AAOIB", "AAOI"),
    ("AAPLB", "AAPL"),
    ("AAPLX", "AAPL"),
    ("ADBEB", "ADBE"),
    ("AGPUB", "AGPU"),
    ("ALABB", "ALAB"),
    ("AMATB", "AMAT"),
    ("AMCB", "AMC"),
    ("AMDB", "AMD"),
    ("AMZNB", "AMZN"),
    ("AMZNX", "AMZN"),
    ("APPB", "APP"),
    ("ARMB", "ARM"),
    ("ASMLB", "ASML"),
    ("ASTSB", "ASTS"),
    ("AVGOB", "AVGO"),
    ("AXTIB", "AXTI"),
    ("BABAB", "BABA"),
    ("BEB", "BE"),
    ("BMNRB", "BMNR"),
    ("BNCB", "BNC"),
    ("BOTB", "BOT"),
    ("BRKBB", "BRK.B"),
    ("CBRSB", "CBRS"),
    ("COHRB", "COHR"),
    ("COINB", "COIN"),
    ("COINX", "COIN"),
    ("CRCLB", "CRCL"),
    ("CRCLX", "CRCL"),
    ("CRDOB", "CRDO"),
    ("CRMB", "CRM"),
    ("CRWDB", "CRWD"),
    ("CRWVB", "CRWV"),
    ("CYPHB", "CYPH"),
    ("DELLB", "DELL"),
    ("DJTB", "DJT"),
    ("DRAMB", "DRAM"),
    ("EWJB", "EWJ"),
    ("EWTB", "EWT"),
    ("EWYB", "EWY"),
    ("EWZB", "EWZ"),
    ("EWZSB", "EWZS"),
    ("FLNCB", "FLNC"),
    ("FWDIB", "FWDI"),
    ("GLWB", "GLW"),
    ("GMEB", "GME"),
    ("GOOGLB", "GOOGL"),
    ("GOOGLX", "GOOGL"),
    ("GPROB", "GPRO"),
    ("GSB", "GS"),
    ("HIMSB", "HIMS"),
    ("HOODB", "HOOD"),
    ("HOODX", "HOOD"),
    ("HPEB", "HPE"),
    ("IBMB", "IBM"),
    ("INTCB", "INTC"),
    ("INTWB", "INTW"),
    ("IRENB", "IREN"),
    ("IWMB", "IWM"),
    ("JPMB", "JPM"),
    ("KORUB", "KORU"),
    ("LITEB", "LITE"),
    ("LLYB", "LLY"),
    ("MCDX", "MCD"),
    ("MDBB", "MDB"),
    ("MELIB", "MELI"),
    ("METAB", "META"),
    ("METAX", "META"),
    ("MRNAB", "MRNA"),
    ("MRVLB", "MRVL"),
    ("MSFTB", "MSFT"),
    ("MSTRB", "MSTR"),
    ("MUB", "MU"),
    ("MUUB", "MUU"),
    ("MVLLB", "MVLL"),
    ("NBISB", "NBIS"),
    ("NFLXB", "NFLX"),
    ("NOKB", "NOK"),
    ("NUB", "NU"),
    ("NVDAB", "NVDA"),
    ("NVDAX", "NVDA"),
    ("ORCLB", "ORCL"),
    ("PDDB", "PDD"),
    ("PLTRB", "PLTR"),
    ("PYPLB", "PYPL"),
    ("QCOMB", "QCOM"),
    ("QNTB", "QNT"),
    ("QQQB", "QQQ"),
    ("RDDTB", "RDDT"),
    ("RKLBB", "RKLB"),
    ("SECZB", "SECZ"),
    ("SHAZB", "SHAZ"),
    ("SKDDB", "SKDD"),
    ("SKUUB", "SKUU"),
    ("SMCIB", "SMCI"),
    ("SMHB", "SMH"),
    ("SNDKB", "SNDK"),
    ("SNXXB", "SNXX"),
    ("SOXLB", "SOXL"),
    ("SOXSB", "SOXS"),
    ("SPYB", "SPY"),
    ("SQQQB", "SQQQ"),
    ("STXB", "STX"),
    ("TENCENTB", "TENCENT"),
    ("TMFB", "TMF"),
    ("TQQQB", "TQQQ"),
    ("TSLAB", "TSLA"),
    ("TSLAX", "TSLA"),
    ("TSMB", "TSM"),
    ("USARB", "USAR"),
    ("USDEB", "USDE"),
    ("UVXYB", "UVXY"),
    ("VSTB", "VST"),
    ("WDCB", "WDC"),
    ("WENB", "WEN"),
    ("ZMB", "ZM"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use opentern_core::perp_description;

    fn crypto(id: &str) -> Symbol {
        Symbol {
            kind: AssetKind::Crypto,
            ..Symbol::bare(id)
        }
    }

    fn with(id: &str, description: &str, currency: &str) -> Symbol {
        Symbol {
            description: description.into(),
            currency: currency.into(),
            ..crypto(id)
        }
    }

    #[test]
    fn coins_from_any_pair() {
        let c = |id: &str| coin(&crypto(id));
        for (id, want) in [
            ("BINANCE:BTCUSDT", "BTC"),
            ("BINANCE:BTCFDUSD", "BTC"),
            ("BINANCE:ETHTRY", "ETH"),
            ("BINANCE:LINKETH", "LINK"),
            ("BINANCE:1000PEPEUSDT.P", "PEPE"),
            ("BYBIT:10000SATSUSDT.P", "SATS"),
            ("BINANCE:1MBABYDOGEUSDT", "BABYDOGE"),
            ("BINANCE:1INCHUSDT", "1INCH"),
            ("KRAKEN:SOLGBP", "SOL"),
            ("KRAKEN:BTCCAD", "BTC"),
            ("KRAKEN:XBTUSD", "BTC"),
            // Coins ending in B or T in dollars: not BUSD or TUSD pairs.
            ("COINBASE:ARBUSD", "ARB"),
            ("KRAKEN:DOTUSD", "DOT"),
            ("COINBASE:BTC-USD", "BTC"),
            ("OKX:ETH-USDT", "ETH"),
            ("HYPERLIQUID:BTCUSDC.P", "BTC"),
            ("HYPERLIQUID:kPEPEUSDC.P", "PEPE"),
            ("HYPERLIQUID:HYPEUSDT0.P", "HYPE"),
            ("BINANCE:BTCUSDT.P_OI", "BTC"),
        ] {
            assert_eq!(c(id).as_deref(), Some(want), "{id}");
        }
        // A quote we don't list: the exchange's own word for it, or the
        // coin its description names.
        assert_eq!(coin(&with("BINANCE:BTCVAI", "", "VAI")).as_deref(), Some("BTC"));
        assert_eq!(coin(&with("BINANCE:BTCVAI", "BTC / VAI", "")).as_deref(), Some("BTC"));
        // A description with the coin's name, not its ticker, is passed by.
        assert_eq!(
            coin(&with("BINANCE:BTCUSDT", "Bitcoin / TetherUS", "")).as_deref(),
            Some("BTC")
        );
        assert_eq!(coin(&Symbol::bare("NASDAQ:AAPL")), None);
        assert_eq!(c("HYPERLIQUID:XYZ_TSLAUSDC.P"), None);
    }

    #[test]
    fn what_markets_follow() {
        let u = |id: &str| underlying(&crypto(id));
        assert_eq!(
            u("HYPERLIQUID:XYZ_TSLAUSDC.P"),
            Some(Underlying::UsShare("TSLA".into()))
        );
        let listed = |id: &str| match u(id) {
            Some(Underlying::Listed(s)) => (s.id, s.kind, s.description),
            other => panic!("{id}: {other:?}"),
        };
        assert_eq!(
            listed("HYPERLIQUID:XYZ_GOLDUSDC.P"),
            ("COMEX:GC1!".into(), AssetKind::Commodity, "Gold".into())
        );
        assert_eq!(
            listed("HYPERLIQUID:XYZ_SP500USDC.P_OI"),
            ("SP:SPX".into(), AssetKind::Index, "S&P 500".into())
        );
        assert_eq!(
            listed("HYPERLIQUID:XYZ_EURUSDC.P"),
            ("FX:EURUSD".into(), AssetKind::Forex, "EUR/USD".into())
        );
        assert_eq!(
            u("HYPERLIQUID:PARA_OAIUSDH.P"),
            Some(Underlying::Unlisted {
                ticker: "OAI".into(),
                name: Some("OpenAI")
            })
        );
        assert_eq!(u("BYBIT:AAPLXUSDT"), Some(Underlying::UsShare("AAPL".into())));
        assert_eq!(u("KRAKEN:TSLAxUSD"), Some(Underlying::UsShare("TSLA".into())));
        assert_eq!(u("BINANCE:BBUSDT"), None, "BounceBit is a coin");
        assert_eq!(u("BINANCE:BTCUSDT.P"), None);
        let perp = |id: &str, base: &str, f| Symbol {
            description: perp_description(base, "USDT", Some(f)),
            ..crypto(id)
        };
        assert_eq!(
            underlying(&perp("BINANCE:NVDAUSDT.P", "NVDA", Follows::Stock)),
            Some(Underlying::UsShare("NVDA".into()))
        );
        match underlying(&perp("BINANCE:XAUUSDT.P", "XAU", Follows::Commodity)) {
            Some(Underlying::Listed(s)) => assert_eq!((s.kind, s.description.as_str()), (AssetKind::Commodity, "Gold")),
            other => panic!("{other:?}"),
        }
        assert_eq!(underlying(&Symbol::bare("NASDAQ:TSLA")), None);
    }
}
