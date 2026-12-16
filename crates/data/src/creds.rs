//! Keys for the data providers that need an account. They come from the OS
//! keychain (the app reads them and hands them to the hub); `Debug` never
//! prints them.

/// A market whose prices can come from more than one source (Settings →
/// Data providers → Sources). Crypto isn't one: a pair's exchange is its
/// source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Market {
    Us,
    India,
    Forex,
}

/// Where a market's prices come from. `Auto` is the keyed source once its
/// keys are saved (Alpaca, Upstox, OANDA), else Yahoo; IBKR only when
/// picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Source {
    #[default]
    Auto,
    Yahoo,
    Alpaca,
    Upstox,
    Oanda,
    Ibkr,
}

impl Market {
    pub const ALL: [Market; 3] = [Market::Us, Market::India, Market::Forex];

    /// The market a symbol's exchange belongs to, when it has a choice of
    /// sources.
    pub fn of_exchange(exchange: &str) -> Option<Market> {
        match exchange {
            "NASDAQ" | "NYSE" | "AMEX" | "ARCA" | "BATS" => Some(Market::Us),
            "NSE" | "BSE" => Some(Market::India),
            "FX" => Some(Market::Forex),
            _ => None,
        }
    }

    /// The sources it can use, `Auto` first.
    pub fn sources(self) -> &'static [Source] {
        match self {
            Market::Us => &[Source::Auto, Source::Yahoo, Source::Alpaca, Source::Ibkr],
            Market::India => &[Source::Auto, Source::Yahoo, Source::Upstox, Source::Ibkr],
            Market::Forex => &[Source::Auto, Source::Yahoo, Source::Oanda],
        }
    }

    /// The keyed source `Auto` picks once its keys are in.
    pub fn keyed(self) -> Source {
        match self {
            Market::Us => Source::Alpaca,
            Market::India => Source::Upstox,
            Market::Forex => Source::Oanda,
        }
    }

    /// Its workspace setting.
    pub const fn setting(self) -> &'static str {
        match self {
            Market::Us => "source_us",
            Market::India => "source_india",
            Market::Forex => "source_forex",
        }
    }

    /// A liquid symbol to test a source with.
    pub fn sample(self) -> &'static str {
        match self {
            Market::Us => "NASDAQ:AAPL",
            Market::India => "NSE:RELIANCE",
            Market::Forex => "FX:EURUSD",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

impl Source {
    pub fn parse(value: &str) -> Self {
        match value {
            "yahoo" => Self::Yahoo,
            "alpaca" => Self::Alpaca,
            "upstox" => Self::Upstox,
            "oanda" => Self::Oanda,
            "ibkr" => Self::Ibkr,
            _ => Self::Auto,
        }
    }

    pub fn value(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Yahoo => "yahoo",
            Self::Alpaca => "alpaca",
            Self::Upstox => "upstox",
            Self::Oanda => "oanda",
            Self::Ibkr => "ibkr",
        }
    }

    /// Its name as Settings shows it (a brand: not translated; `Auto`
    /// is the app's to word).
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Yahoo => "Yahoo",
            Self::Alpaca => "Alpaca",
            Self::Upstox => "Upstox",
            Self::Oanda => "OANDA",
            Self::Ibkr => "IBKR",
        }
    }
}

#[derive(Clone, Default, PartialEq)]
pub struct Credentials {
    /// Each market's chosen source (`Market::index`); `source` resolves
    /// `Auto`.
    pub sources: [Source; 3],
    /// Alpaca market data: key id, secret, and whether the account has the
    /// paid SIP feed (else the free IEX feed).
    pub alpaca: Option<(String, String, bool)>,
    /// OANDA: API token, account id, and whether it's a live account (else
    /// practice).
    pub oanda: Option<(String, String, bool)>,
    /// Upstox access token (valid for a day).
    pub upstox: Option<String>,
    /// Interactive Brokers Client Portal gateway URL.
    pub ibkr: Option<String>,
}

impl Credentials {
    /// The source a market's prices come from now, `Auto` resolved.
    pub fn source(&self, m: Market) -> Source {
        match self.sources[m.index()] {
            Source::Auto if self.has(m.keyed()) => m.keyed(),
            Source::Auto => Source::Yahoo,
            s => s,
        }
    }

    /// Sets a market's choice.
    pub fn set_source(&mut self, m: Market, s: Source) {
        self.sources[m.index()] = s;
    }

    /// Whether a source has what it needs (keys, or IBKR's gateway).
    pub fn has(&self, s: Source) -> bool {
        match s {
            Source::Auto | Source::Yahoo => true,
            Source::Alpaca => self.alpaca.is_some(),
            Source::Upstox => self.upstox.is_some(),
            Source::Oanda => self.oanda.is_some(),
            Source::Ibkr => self.ibkr.is_some(),
        }
    }
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let set = |b: bool| if b { "set" } else { "not set" };
        f.debug_struct("Credentials")
            .field("sources", &self.sources)
            .field("alpaca", &set(self.alpaca.is_some()))
            .field("oanda", &set(self.oanda.is_some()))
            .field("upstox", &set(self.upstox.is_some()))
            .field("ibkr", &self.ibkr)
            .finish()
    }
}

/// Keychain entry names.
pub mod keys {
    pub const ALPACA_KEY: &str = "alpaca-key-id";
    pub const ALPACA_SECRET: &str = "alpaca-secret";
    pub const OANDA_TOKEN: &str = "oanda-token";
    pub const UPSTOX_TOKEN: &str = "upstox-token";
    /// The proxy's password, when it has one (its address is a setting).
    pub const PROXY_PASSWORD: &str = "proxy-password";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_secrets() {
        let c = Credentials {
            alpaca: Some(("KEYID".into(), "SECRETXYZ".into(), false)),
            upstox: Some("TOKEN123".into()),
            ..Default::default()
        };
        let s = format!("{c:?}");
        assert!(!s.contains("SECRETXYZ") && !s.contains("TOKEN123") && !s.contains("KEYID"));
        assert!(s.contains("alpaca: \"set\""));
    }

    #[test]
    fn auto_picks_the_keyed_source_once_its_keys_are_in() {
        let mut c = Credentials::default();
        for m in Market::ALL {
            assert_eq!(c.source(m), Source::Yahoo);
            assert!(m.sources().contains(&m.keyed()) && m.sources()[0] == Source::Auto);
        }
        c.alpaca = Some(("k".into(), "s".into(), false));
        c.upstox = Some("t".into());
        c.oanda = Some(("t".into(), "a".into(), false));
        assert_eq!(c.source(Market::Us), Source::Alpaca);
        assert_eq!(c.source(Market::India), Source::Upstox);
        assert_eq!(c.source(Market::Forex), Source::Oanda);
        // A pick is kept, keys or not: no silent fallback.
        c.set_source(Market::Us, Source::Yahoo);
        c.set_source(Market::India, Source::Ibkr);
        assert_eq!(c.source(Market::Us), Source::Yahoo);
        assert_eq!(c.source(Market::India), Source::Ibkr);
        for s in [
            Source::Auto,
            Source::Yahoo,
            Source::Alpaca,
            Source::Upstox,
            Source::Oanda,
            Source::Ibkr,
        ] {
            assert_eq!(Source::parse(s.value()), s);
        }
        assert_eq!(Market::of_exchange("NSE"), Some(Market::India));
        assert_eq!(Market::of_exchange("FX"), Some(Market::Forex));
        assert_eq!(Market::of_exchange("BINANCE"), None);
    }
}
