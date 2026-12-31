//! The bar cache: `<workspace>/cache/bars.db`, separate from the workspace
//! database because it's disposable (deleting it only means downloading
//! again) and because each data thread opens its own connection to it.

use opentern_core::{AssetKind, Bar, Symbol, Timeframe};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

pub type Result<T> = std::result::Result<T, rusqlite::Error>;

pub struct Cache {
    conn: Connection,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS bars (
    sym TEXT NOT NULL,
    tf  TEXT NOT NULL,
    t   INTEGER NOT NULL,
    o   REAL NOT NULL,
    h   REAL NOT NULL,
    l   REAL NOT NULL,
    c   REAL NOT NULL,
    v   REAL NOT NULL,
    PRIMARY KEY (sym, tf, t)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS prints (
    sym  TEXT NOT NULL,
    t    INTEGER NOT NULL,
    rows BLOB NOT NULL,
    PRIMARY KEY (sym, t)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS symbols (
    id          TEXT PRIMARY KEY,
    source      TEXT NOT NULL,
    description TEXT NOT NULL,
    kind        TEXT NOT NULL,
    currency    TEXT NOT NULL,
    tick        REAL NOT NULL,
    tz          TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS earnings (
    sym      TEXT NOT NULL,
    t        INTEGER NOT NULL,
    eps      REAL NOT NULL,
    estimate REAL,
    surprise REAL,
    at       INTEGER,
    PRIMARY KEY (sym, t)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

fn kind_str(k: AssetKind) -> &'static str {
    match k {
        AssetKind::Crypto => "crypto",
        AssetKind::Stock => "stock",
        AssetKind::Fund => "fund",
        AssetKind::Index => "index",
        AssetKind::Forex => "forex",
        AssetKind::Futures => "futures",
        AssetKind::Commodity => "commodity",
    }
}

fn kind_from(s: &str) -> AssetKind {
    match s {
        "crypto" => AssetKind::Crypto,
        "fund" => AssetKind::Fund,
        "index" => AssetKind::Index,
        "forex" => AssetKind::Forex,
        "futures" => AssetKind::Futures,
        "commodity" => AssetKind::Commodity,
        _ => AssetKind::Stock,
    }
}

/// Checks a folder's cache file once per run (the first open waits for
/// it); a damaged one is moved aside to `bars.db.broken` so it's
/// downloaded again rather than half-read. Returns whether it was.
fn check_once(dir: &Path) -> bool {
    use std::sync::{Mutex, OnceLock};
    static CHECKED: OnceLock<Mutex<std::collections::HashSet<std::path::PathBuf>>> = OnceLock::new();
    let mut seen = CHECKED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if !seen.insert(dir.to_path_buf()) {
        return false;
    }
    repair(dir)
}

/// Moves a damaged cache file aside. Returns whether it was damaged.
fn repair(dir: &Path) -> bool {
    let path = dir.join("bars.db");
    if !path.exists() || healthy(&path) {
        return false;
    }
    let _ = std::fs::rename(&path, dir.join("bars.db.broken"));
    for side in ["bars.db-wal", "bars.db-shm"] {
        let _ = std::fs::remove_file(dir.join(side));
    }
    true
}

/// SQLite's own quick check of every page and index.
fn healthy(path: &Path) -> bool {
    let Ok(conn) = Connection::open(path) else { return false };
    conn.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))
        .is_ok_and(|s| s == "ok")
}

/// How much room the cache takes on disk, in bytes.
pub fn size(dir: &Path) -> u64 {
    ["bars.db", "bars.db-wal", "bars.db-shm"]
        .iter()
        .filter_map(|f| std::fs::metadata(dir.join(f)).ok())
        .map(|m| m.len())
        .sum()
}

/// Empties the bar cache and gives the room back (Settings → General).
/// Open charts keep what they show; prices download again when needed.
/// Symbol lists stay, so search keeps working offline, and so do earnings
/// reports: Yahoo lists some for a year only.
pub fn clear(dir: &Path) -> Result<()> {
    let c = Cache::open(dir)?;
    c.conn.execute_batch("DELETE FROM bars; DELETE FROM prints;")?;
    // VACUUM writes the smaller file through the WAL; the checkpoint after
    // it moves that into the file and truncates the WAL.
    let _ = c.conn.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);");
    Ok(())
}

impl Cache {
    /// The same cache on a connection of its own, for another thread.
    pub fn again(&self) -> Option<Cache> {
        Cache::open(Path::new(self.conn.path()?).parent()?).ok()
    }

    /// The earnings reports kept for a symbol, oldest first.
    pub fn earnings(&self, sym: &str) -> Result<Vec<crate::earnings::Earning>> {
        self.conn
            .prepare("SELECT t, eps, estimate, surprise, at FROM earnings WHERE sym = ?1 ORDER BY t")?
            .query_map([sym], |r| {
                Ok(crate::earnings::Earning {
                    time: r.get(0)?,
                    eps: r.get(1)?,
                    estimate: r.get(2)?,
                    surprise: r.get(3)?,
                    at: r.get(4)?,
                })
            })?
            .collect()
    }

    /// Keeps these reports for a symbol, in place of what it had.
    pub fn save_earnings(&self, sym: &str, all: &[crate::earnings::Earning]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM earnings WHERE sym = ?1", [sym])?;
        for e in all.iter().filter(|e| e.eps.is_some()) {
            tx.execute(
                "INSERT OR REPLACE INTO earnings (sym, t, eps, estimate, surprise, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![sym, e.time, e.eps, e.estimate, e.surprise, e.at],
            )?;
        }
        tx.commit()
    }

    pub fn open(dir: &Path) -> Result<Cache> {
        // One open at a time in this process: threads open the cache at
        // the same moment at launch, and its one-time upgrades (a column,
        // clearing old bars) would race ("duplicate column", or "database
        // is locked" when two upgrade a read to a write at once; SQLite
        // doesn't wait for that).
        static OPENING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = OPENING.lock().unwrap_or_else(|e| e.into_inner());
        let _ = std::fs::create_dir_all(dir);
        check_once(dir);
        let conn = Connection::open(dir.join("bars.db"))?;
        // Wait for other connections first: switching to WAL takes a lock,
        // and threads open the cache at the same moment at launch.
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(SCHEMA)?;
        let has_quote_volume = conn
            .prepare("SELECT 1 FROM pragma_table_info('bars') WHERE name = 'qv'")?
            .exists([])?;
        if !has_quote_volume {
            // As for `lot` below: another thread may have added it since.
            match conn.execute_batch("ALTER TABLE bars ADD COLUMN qv REAL") {
                Err(e) if e.to_string().contains("duplicate column") => {}
                r => r?,
            }
        }
        // Added later: the moment a report came out.
        let has_at: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('earnings') WHERE name = 'at'")?
            .exists([])?;
        if !has_at {
            match conn.execute_batch("ALTER TABLE earnings ADD COLUMN at INTEGER") {
                Err(e) if e.to_string().contains("duplicate column") => {}
                r => r?,
            }
        }
        // Added later: the symbol's minimum quantity (lot step).
        let has_lot: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('symbols') WHERE name = 'lot'")?
            .exists([])?;
        if !has_lot {
            // Several threads open the cache at once (a new workspace's
            // first launch): another may have added it since the check.
            match conn.execute_batch("ALTER TABLE symbols ADD COLUMN lot REAL NOT NULL DEFAULT 0") {
                Err(e) if e.to_string().contains("duplicate column") => {}
                r => r?,
            }
        }
        // Bars cached before splits were checked for (Nov 2026) may hold
        // unadjusted prices: download them once more.
        const BARS_VERSION: &str = "2";
        let c = Cache { conn };
        if c.meta("bars_version")?.as_deref() != Some(BARS_VERSION) {
            c.conn.execute("DELETE FROM bars", [])?;
            c.set_meta("bars_version", BARS_VERSION)?;
        }
        // Yahoo's "latest price" point used to be kept as a bar of its own
        // (Nov 2026): a flat, volume-less intraday bar at the session's
        // close or off the minute grid (`yahoo::fold_now_point`), and on
        // weekly and monthly charts a "week" or "month" starting on the day
        // it was fetched (weeks and months are built from days now, so
        // Yahoo's are fetched again whole). Remove those once.
        if c.meta("yahoo_now_points")?.is_none() {
            c.drop_yahoo_now_points()?;
            c.set_meta("yahoo_now_points", "1")?;
        }
        // Alpaca's intraday bars used to keep pre-market and after hours in
        // the regular-hours series (EXT off): remove those once (Nov 2026).
        if c.meta("us_regular_only")?.is_none() {
            c.drop_us_extended_bars()?;
            c.set_meta("us_regular_only", "1")?;
        }
        // An early close's auction saved as a bar of its own
        // (`yahoo::drop_close_prints`, Dec 2026): removed once.
        if c.meta("us_early_closes")?.is_none() {
            c.drop_us_extended_bars()?;
            c.set_meta("us_early_closes", "1")?;
        }
        // Bars saved before turnover was kept (Dec 2026) lack it: the
        // exchanges that report it serve their whole history again, so
        // their bars are fetched once more.
        if c.meta("turnover")?.is_none() {
            c.conn.execute(
                "DELETE FROM bars WHERE sym LIKE 'BINANCE:%' OR sym LIKE 'BYBIT:%' OR sym LIKE 'OKX:%'
                   OR sym LIKE 'KRAKEN:%'",
                [],
            )?;
            c.set_meta("turnover", "1")?;
        }
        // OANDA's 2h-and-longer bars saved before its days ran 17:00 to
        // 17:00 New York (Dec 2026) were on UTC days: fetched again.
        if c.meta("oanda_forex_day")?.is_none() {
            c.conn.execute(
                "DELETE FROM bars WHERE sym LIKE 'OANDA:%'
                   AND tf IN ('2h', '4h', '6h', '8h', '12h', '1D', '1W', '1M')",
                [],
            )?;
            c.set_meta("oanda_forex_day", "1")?;
        }
        // Extended-hours series saved before stray prints were trimmed
        // (`yahoo::trim_bad_prints`, Nov 2026): fetched again.
        if c.meta("ext_trimmed")?.is_none() {
            c.conn.execute("DELETE FROM bars WHERE sym LIKE '%#ext'", [])?;
            c.set_meta("ext_trimmed", "1")?;
        }
        // Yahoo's live point in pre-market and after hours was kept as a
        // flat, volume-less bar of its own at every poll (issue #15, Dec
        // 2026; `yahoo::fold_now_point`): those are at a trade's time, off
        // the minute grid. Removed once.
        if c.meta("ext_now_points")?.is_none() {
            c.conn.execute(
                "DELETE FROM bars WHERE sym LIKE '%#ext' AND v = 0 AND o = h AND h = l AND l = c
                   AND substr(tf, -1) IN ('s', 'm', 'h') AND t % 60000 != 0",
                [],
            )?;
            c.set_meta("ext_now_points", "1")?;
        }
        // Futures' Sunday evenings were kept as a daily bar of their own
        // (issue #179, Dec 2026; `yahoo::row_day`). Removed once.
        if c.meta("no_weekend_days")?.is_none() {
            c.drop_weekend_days()?;
            c.set_meta("no_weekend_days", "1")?;
        }
        // US stocks' nights (from 21:00 New York on 6 Dec 2026) weren't
        // asked for: Alpaca's free plan's and IBKR's extended-hours bars
        // since are fetched again with them.
        if c.meta("us_nights")?.is_none() {
            c.conn.execute(
                "DELETE FROM bars WHERE t >= 1796608800000 AND
                   (sym LIKE '%#alpaca-iex#ext' OR sym LIKE '%#ibkr#ext' OR sym LIKE 'IBKR:%#ext')",
                [],
            )?;
            c.set_meta("us_nights", "1")?;
        }
        // Coinbase answered some requests with bars from the future
        // (`Coinbase::window`, Dec 2026); ones saved before the fix go.
        if c.meta("coinbase_future")?.is_none() {
            c.conn.execute(
                "DELETE FROM bars WHERE sym LIKE 'COINBASE:%' AND t > ?1",
                params![crate::provider::now_ms()],
            )?;
            c.set_meta("coinbase_future", "1")?;
        }
        // Coinbase's history lost one bar at every 300 (a window one bar
        // short, Dec 2026), and Kraken's weeks and Hyperliquid's weeks and
        // "months" weren't Monday weeks and calendar months (issue #85):
        // fetched again; those weeks and months now come from days.
        if c.meta("whole_history")?.is_none() {
            c.conn.execute(
                "DELETE FROM bars WHERE sym LIKE 'COINBASE:%'
                   OR (sym LIKE 'KRAKEN:%' AND tf = '1W')
                   OR (sym LIKE 'HYPERLIQUID:%' AND tf IN ('1W', '1M'))",
                [],
            )?;
            c.set_meta("whole_history", "1")?;
        }
        // Yahoo's days for currency pairs closed at about their open (issue
        // #118, Dec 2026; `yahoo::fix_forex_days`): fetched again. Formulas
        // with a pair in them too.
        if c.meta("forex_closes")?.is_none() {
            c.conn.execute(
                "DELETE FROM bars WHERE sym LIKE '%FX:%' AND (tf GLOB '*D' OR tf GLOB '*W' OR tf GLOB '*M')",
                [],
            )?;
            c.set_meta("forex_closes", "1")?;
        }
        // The latest price at a weekend was kept as a Saturday or Sunday
        // (Dec 2026; `yahoo::fix_forex_days`): those go.
        if c.meta("forex_weekends")?.is_none() {
            c.conn.execute(
                "DELETE FROM bars WHERE sym LIKE '%FX:%' AND tf = '1D'
                   AND strftime('%w', t / 1000, 'unixepoch') IN ('0', '6')",
                [],
            )?;
            c.set_meta("forex_weekends", "1")?;
        }
        // Candles with a part missing, written as 0, were kept as they came
        // (issue #186, 31 Dec 2026; `sane`): put right once.
        if c.meta("impossible_bars")?.is_none() {
            c.mend_impossible_bars()?;
            c.set_meta("impossible_bars", "1")?;
        }
        Ok(c)
    }

    /// Footprint minutes kept for a symbol in `from..to`, by time
    /// (`footprint.rs` packs them).
    pub(crate) fn prints(&self, sym: &str, from: i64, to: i64) -> Result<Vec<(i64, Vec<u8>)>> {
        self.conn
            .prepare_cached("SELECT t, rows FROM prints WHERE sym = ?1 AND t >= ?2 AND t < ?3 ORDER BY t")?
            .query_map(params![sym, from, to], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    }

    pub(crate) fn save_prints(&self, sym: &str, minutes: &[(i64, Vec<u8>)]) -> Result<()> {
        if minutes.is_empty() {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut q = tx.prepare_cached("INSERT OR REPLACE INTO prints (sym, t, rows) VALUES (?1, ?2, ?3)")?;
            for (t, rows) in minutes {
                q.execute(params![sym, t, rows])?;
            }
        }
        tx.commit()
    }

    /// Keeps footprints to about `most` bytes: the oldest days go first.
    pub(crate) fn trim_prints(&self, most: i64) -> Result<()> {
        let mut days: Vec<(i64, i64)> = self
            .conn
            .prepare("SELECT t / 86400000, SUM(LENGTH(rows) + 24) FROM prints GROUP BY 1")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_>>()?;
        days.sort_unstable();
        let mut all: i64 = days.iter().map(|d| d.1).sum();
        for (day, size) in days {
            if all <= most {
                break;
            }
            self.conn
                .execute("DELETE FROM prints WHERE t / 86400000 = ?1", params![day])?;
            all -= size;
        }
        Ok(())
    }

    /// US stocks' intraday bars outside the regular session, from series
    /// that are meant to be regular hours only (not `#ext`).
    fn drop_us_extended_bars(&self) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let stray: Vec<(String, String, i64)> = tx
            .prepare(
                "SELECT sym, tf, t FROM bars WHERE substr(tf, -1) IN ('s', 'm', 'h') AND sym NOT LIKE '%#%'
                   AND (sym LIKE 'NASDAQ:%' OR sym LIKE 'NYSE:%' OR sym LIKE 'AMEX:%' OR sym LIKE 'IBKR:%')",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .filter(|(_, _, t)| !opentern_core::calendar::us_regular(*t))
            .collect();
        for (sym, tf, t) in stray {
            tx.execute(
                "DELETE FROM bars WHERE sym = ?1 AND tf = ?2 AND t = ?3",
                rusqlite::params![sym, tf, t],
            )?;
        }
        tx.commit()
    }

    /// Daily bars on a weekend of markets that have none: futures' and the
    /// dollar index's Sunday evening, dated by the clock.
    fn drop_weekend_days(&self) -> Result<()> {
        use opentern_core::calendar::Market;
        let syms: Vec<String> = self
            .conn
            .prepare("SELECT DISTINCT sym FROM bars WHERE tf = '1D'")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_>>()?;
        let evening = |s: &&String| Market::of(&Symbol::bare(s.split('#').next().unwrap_or(s))).opens_evening();
        for sym in syms.iter().filter(evening) {
            // (1 January 1970 was a Thursday: 2 is a Saturday, 3 a Sunday.)
            self.conn.execute(
                "DELETE FROM bars WHERE sym = ?1 AND tf = '1D' AND (t / 86400000) % 7 IN (2, 3)",
                [sym],
            )?;
        }
        Ok(())
    }

    /// Puts right the saved candles that can't be. Of days, weeks and months
    /// everything from the first recent one on goes, so the next look
    /// downloads the real ones; what a source may not have any more
    /// (intraday bars, and Kraken's and Hyperliquid's days) is mended where
    /// it is.
    fn mend_impossible_bars(&self) -> Result<()> {
        use crate::sane::Prices;
        // Older ones aren't of a day we watched: the source's history has
        // them so (an open of 0 in the sixties) and would send them again.
        const SEEN_FROM: i64 = 1_790_812_800_000; // 1 Oct 2026
        let tx = self.conn.unchecked_transaction()?;
        let series: Vec<(String, String, i64)> = tx
            .prepare("SELECT sym, tf, MIN(t) FROM bars WHERE o <= 0 OR h <= 0 OR l <= 0 OR c <= 0 GROUP BY sym, tf")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_>>()?;
        for (sym, tf, first) in series {
            let prices = Prices::of(&sym);
            // A formula's may be made from them (a future's are the ones
            // seen), and any number can be right there: made again.
            let days = tf.ends_with(['D', 'W', 'M']);
            if prices == Prices::Made {
                if days && crate::expr::is_expr(&sym) && sym.contains("1!") {
                    tx.execute("DELETE FROM bars WHERE sym = ?1 AND tf = ?2", params![sym, tf])?;
                }
                continue;
            }
            let again = days && !sym.starts_with("KRAKEN:") && !sym.starts_with("HYPERLIQUID:");
            // With the one before it, whose close says where the prices are.
            let odd: Vec<Bar> = tx
                .prepare(
                    "SELECT t, o, h, l, c, v, qv FROM bars WHERE sym = ?1 AND tf = ?2 AND t >= coalesce(
                       (SELECT MAX(t) FROM bars WHERE sym = ?1 AND tf = ?2 AND t < ?3), ?3) ORDER BY t",
                )?
                .query_map(params![sym, tf, first], row_bar)?
                .collect::<Result<_>>()?;
            let mut near = crate::sane::first_close(&odd);
            for b in odd {
                let mended = prices.mend(b, None, near);
                near = mended.map(|b| b.close).or(near);
                if !prices.missing(&b, near).contains(&true) {
                    continue;
                }
                if again && b.time >= SEEN_FROM {
                    tx.execute(
                        "DELETE FROM bars WHERE sym = ?1 AND tf = ?2 AND t >= ?3",
                        params![sym, tf, b.time],
                    )?;
                    break;
                }
                match mended {
                    Some(m) => tx.execute(
                        "UPDATE bars SET o = ?4, h = ?5, l = ?6, c = ?7 WHERE sym = ?1 AND tf = ?2 AND t = ?3",
                        params![sym, tf, b.time, m.open, m.high, m.low, m.close],
                    )?,
                    None => tx.execute(
                        "DELETE FROM bars WHERE sym = ?1 AND tf = ?2 AND t = ?3",
                        params![sym, tf, b.time],
                    )?,
                };
            }
        }
        tx.commit()
    }

    fn drop_yahoo_now_points(&self) -> Result<()> {
        use opentern_core::calendar::{Market, closes_at};
        const NOT_YAHOO: &str = "sym NOT LIKE 'BINANCE:%' AND sym NOT LIKE 'BYBIT:%' AND sym NOT LIKE 'OKX:%'
            AND sym NOT LIKE 'COINBASE:%' AND sym NOT LIKE 'KRAKEN:%' AND sym NOT LIKE 'OANDA:%'
            AND sym NOT LIKE 'IBKR:%'";
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            &format!("DELETE FROM bars WHERE tf IN ('1W', '1M') AND {NOT_YAHOO}"),
            [],
        )?;
        // Stocks only (forex and others have no volume, so flat bars are
        // real there), and never extended-hours series (#ext), whose bars
        // run past the close.
        let stray: Vec<(String, String, i64)> = tx
            .prepare(
                "SELECT sym, tf, t FROM bars WHERE v = 0 AND o = h AND h = l AND l = c
                   AND substr(tf, -1) IN ('s', 'm', 'h') AND sym NOT LIKE '%#%'
                   AND (sym LIKE 'NASDAQ:%' OR sym LIKE 'NYSE:%' OR sym LIKE 'AMEX:%'
                     OR sym LIKE 'NSE:%' OR sym LIKE 'BSE:%')",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_>>()?;
        for (sym, tf, t) in stray {
            let market = if sym.starts_with("NSE:") || sym.starts_with("BSE:") {
                Market::India
            } else {
                Market::Us
            };
            if t % 60_000 != 0 || closes_at(market, t) {
                tx.execute(
                    "DELETE FROM bars WHERE sym = ?1 AND tf = ?2 AND t = ?3",
                    params![sym, tf, t],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The newest `limit` bars, oldest first.
    pub fn last(&self, sym: &str, tf: Timeframe, limit: usize) -> Result<Vec<Bar>> {
        let mut q = self.conn.prepare_cached(
            "SELECT t, o, h, l, c, v, qv FROM bars WHERE sym = ?1 AND tf = ?2 ORDER BY t DESC LIMIT ?3",
        )?;
        let mut bars: Vec<Bar> = q
            .query_map(params![sym, tf.label(), limit as i64], row_bar)?
            .collect::<Result<_>>()?;
        bars.reverse();
        Ok(bars)
    }

    /// Up to `limit` bars older than `before`, oldest first.
    pub fn before(&self, sym: &str, tf: Timeframe, before: i64, limit: usize) -> Result<Vec<Bar>> {
        let mut q = self.conn.prepare_cached(
            "SELECT t, o, h, l, c, v, qv FROM bars WHERE sym = ?1 AND tf = ?2 AND t < ?3 ORDER BY t DESC LIMIT ?4",
        )?;
        let mut bars: Vec<Bar> = q
            .query_map(params![sym, tf.label(), before, limit as i64], row_bar)?
            .collect::<Result<_>>()?;
        bars.reverse();
        Ok(bars)
    }

    pub fn save(&self, sym: &str, tf: Timeframe, bars: &[Bar]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut q = tx.prepare_cached(
                "INSERT OR REPLACE INTO bars (sym, tf, t, o, h, l, c, v, qv) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            let tf = tf.label();
            for b in bars {
                q.execute(params![
                    sym,
                    tf,
                    b.time,
                    b.open,
                    b.high,
                    b.low,
                    b.close,
                    b.volume,
                    b.quote_volume
                ])?;
            }
        }
        tx.commit()
    }

    /// Forgets the cached bars of one series (when they've fallen too far
    /// behind to patch).
    pub fn clear(&self, sym: &str, tf: Timeframe) -> Result<()> {
        self.conn
            .execute("DELETE FROM bars WHERE sym = ?1 AND tf = ?2", params![sym, tf.label()])?;
        Ok(())
    }

    pub fn save_symbols(&self, source: &str, symbols: &[Symbol]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM symbols WHERE source = ?1", params![source])?;
        {
            let mut q = tx.prepare_cached(
                "INSERT OR REPLACE INTO symbols (id, source, description, kind, currency, tick, tz, lot)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for s in symbols {
                q.execute(params![
                    s.id,
                    source,
                    s.description,
                    kind_str(s.kind),
                    s.currency,
                    s.tick_size,
                    s.timezone,
                    s.min_qty
                ])?;
            }
        }
        tx.commit()
    }

    pub fn symbols(&self) -> Result<Vec<Symbol>> {
        self.symbols_where(false)
    }

    /// The pairs exchanges stopped trading (their own lists of them), kept
    /// apart so nothing takes them for trading ones; search offers them.
    pub fn delisted(&self) -> Result<Vec<Symbol>> {
        self.symbols_where(true)
    }

    fn symbols_where(&self, delisted: bool) -> Result<Vec<Symbol>> {
        let mut q = self.conn.prepare(
            "SELECT id, description, kind, currency, tick, tz, lot FROM symbols
             WHERE (substr(source, -length(?1)) = ?1) = ?2",
        )?;
        q.query_map(params![crate::lists::DELISTED, delisted], |r| {
            let mut s = Symbol {
                id: r.get(0)?,
                description: r.get(1)?,
                kind: kind_from(&r.get::<_, String>(2)?),
                currency: r.get(3)?,
                tick_size: r.get(4)?,
                min_qty: r.get(6)?,
                timezone: r.get(5)?,
            };
            // Pairs found by search before 0.3.9 were saved with a cent step.
            if s.kind == AssetKind::Forex {
                s.tick_size = s.tick_size.min(opentern_core::forex_tick(s.ticker()));
            }
            Ok(s)
        })?
        .collect()
    }

    /// A stored value (`None`: never set). A failed read is an error, not
    /// `None`: the one-time upgrades in [`Cache::open`] would take it for
    /// "not done yet" and clear bars again (issue #59).
    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| r.get(0))
            .optional()
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }
}

fn row_bar(r: &rusqlite::Row) -> rusqlite::Result<Bar> {
    Ok(Bar {
        time: r.get(0)?,
        open: r.get(1)?,
        high: r.get(2)?,
        low: r.get(3)?,
        close: r.get(4)?,
        quote_volume: r.get(6)?,
        volume: r.get(5)?,
    })
}

#[cfg(test)]
mod open_race_tests {
    use super::*;

    #[test]
    fn many_threads_can_open_a_new_cache_at_once() {
        for _ in 0..20 {
            let dir = tempfile::tempdir().unwrap();
            let p = dir.path().to_path_buf();
            let hs: Vec<_> = (0..8)
                .map(|_| {
                    let p = p.clone();
                    std::thread::spawn(move || Cache::open(&p).map(|_| ()).map_err(|e| e.to_string()))
                })
                .collect();
            for h in hs {
                h.join().unwrap().unwrap();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_turnover_survives_cache_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path()).unwrap();
        let tf = Timeframe::parse("1m").unwrap();
        let bar = Bar {
            time: 1,
            open: 1.0,
            high: 4.0,
            low: 1.0,
            close: 3.0,
            volume: 10.0,
            quote_volume: Some(21.5),
        };
        cache.save("BINANCE:TESTUSDT", tf, &[bar]).unwrap();
        assert_eq!(cache.last("BINANCE:TESTUSDT", tf, 10).unwrap(), vec![bar]);
    }

    /// Once: Coinbase bars from the future go; others' and past ones stay.
    #[test]
    fn coinbase_bars_from_the_future_go_once() {
        let dir = tempfile::tempdir().unwrap();
        let tf = Timeframe::parse("1h").unwrap();
        let now = crate::provider::now_ms();
        let bar = |time: i64| Bar {
            time,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 0.0,
            quote_volume: None,
        };
        {
            let c = Cache::open(dir.path()).unwrap();
            c.conn
                .execute("DELETE FROM meta WHERE key = 'coinbase_future'", [])
                .unwrap();
            let ahead = [bar(now - 3_600_000), bar(now + 3_600_000), bar(now + 7_200_000)];
            c.save("COINBASE:BTCUSD", tf, &ahead).unwrap();
            c.save("KRAKEN:BTCUSD", tf, &ahead).unwrap();
        }
        let c = Cache::open(dir.path()).unwrap();
        assert_eq!(c.last("COINBASE:BTCUSD", tf, 10).unwrap(), vec![bar(now - 3_600_000)]);
        assert_eq!(c.last("KRAKEN:BTCUSD", tf, 10).unwrap().len(), 3);
    }

    /// Once: futures' and the dollar index's "Sundays" go (issue #179);
    /// their other days, coins' and stocks' stay.
    #[test]
    fn weekend_days_of_evening_markets_go_once() {
        let dir = tempfile::tempdir().unwrap();
        let tf = Timeframe::parse("1D").unwrap();
        // Thursday 24 December 2026, and the days to Tuesday.
        let from = 1_798_070_400_000;
        let days: Vec<Bar> = (0..6)
            .map(|k| Bar {
                time: from + k * 86_400_000,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 0.0,
                quote_volume: None,
            })
            .collect();
        let ids = ["CME_MINI:ES1!", "TVC:DXY", "BINANCE:BTCUSDT", "CME:BTC1!"];
        {
            let c = Cache::open(dir.path()).unwrap();
            c.conn
                .execute("DELETE FROM meta WHERE key = 'no_weekend_days'", [])
                .unwrap();
            for id in ids {
                c.save(id, tf, &days).unwrap();
            }
        }
        let c = Cache::open(dir.path()).unwrap();
        let left = ids.map(|id| c.last(id, tf, 10).unwrap().len());
        assert_eq!(left, [4, 4, 6, 6]);
        let es: Vec<i64> = c.last(ids[0], tf, 10).unwrap().iter().map(|b| b.time).collect();
        assert_eq!(es, [0, 1, 4, 5].map(|k| days[k].time));
    }

    /// Once: candles saved with a part missing (issue #186). Days are
    /// downloaded again from there; intraday bars, which may not be there any
    /// more, and old days are mended; negative and zero ones that can be stay.
    #[test]
    fn impossible_bars_are_put_right_once() {
        let dir = tempfile::tempdir().unwrap();
        let tf = |s: &str| Timeframe::parse(s).unwrap();
        // 28 to 31 December 2026.
        let day = |k: i64| 1_798_416_000_000 + k * 86_400_000;
        let bar = |time: i64, o: f64, h: f64, l: f64, c: f64| Bar {
            time,
            open: o,
            high: h,
            low: l,
            close: c,
            volume: 0.0,
            quote_volume: None,
        };
        let days = [
            bar(-86_400_000 * 1000, 0.0, 50.0, 48.0, 49.0),
            bar(day(0), 7488.5, 7498.0, 7441.0, 7480.25),
            bar(day(1), 0.0, 0.0, 0.0, 7377.5),
            bar(day(2), 7400.0, 7410.0, 7390.0, 7405.0),
        ];
        let oil = [
            bar(1_587_340_800_000, 17.73, 17.85, -40.32, -37.63),
            bar(1_587_427_200_000, -14.0, 13.86, -16.74, 10.01),
        ];
        let rate = [bar(day(0), 0.003, 0.003, 0.0, 0.003), bar(day(1), 0.0, 0.0, 0.0, 0.0)];
        {
            let c = Cache::open(dir.path()).unwrap();
            c.conn
                .execute("DELETE FROM meta WHERE key = 'impossible_bars'", [])
                .unwrap();
            for id in ["CME_MINI:ES1!", "KRAKEN:BTCUSD", "BINANCE:BTCUSDT.P_OI"] {
                c.save(id, tf("1D"), &days).unwrap();
            }
            c.save("NASDAQ:AAPL#ext", tf("5m"), &days[1..]).unwrap();
            c.save("CME_MINI:ES1!/COMEX:GC1!", tf("1D"), &days).unwrap();
            c.save("NYMEX:CL1!", tf("1D"), &oil).unwrap();
            c.save("TVC:US03MY", tf("1D"), &rate).unwrap();
        }
        let c = Cache::open(dir.path()).unwrap();
        let last = |id: &str, t: &str| c.last(id, tf(t), 10).unwrap();
        let old = bar(days[0].time, 49.0, 50.0, 48.0, 49.0);
        let flat = bar(day(1), 7377.5, 7377.5, 7377.5, 7377.5);
        assert_eq!(last("CME_MINI:ES1!", "1D"), [old, days[1]]);
        assert_eq!(last("KRAKEN:BTCUSD", "1D"), [old, days[1], flat, days[3]]);
        assert_eq!(last("NASDAQ:AAPL#ext", "5m"), [days[1], flat, days[3]]);
        assert_eq!(last("BINANCE:BTCUSDT.P_OI", "1D"), days);
        assert!(last("CME_MINI:ES1!/COMEX:GC1!", "1D").is_empty());
        assert_eq!(last("NYMEX:CL1!", "1D"), oil);
        assert_eq!(last("TVC:US03MY", "1D"), rate);
    }

    /// Once: Coinbase's history (with holes) and Kraken's and Hyperliquid's
    /// own weeks and months go; other bars stay.
    #[test]
    fn coinbase_holes_and_odd_weeks_go_once() {
        let dir = tempfile::tempdir().unwrap();
        let tf = |s: &str| Timeframe::parse(s).unwrap();
        let bar = Bar {
            time: 1_700_000_000_000,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 0.0,
            quote_volume: None,
        };
        let all = [
            ("COINBASE:BTCUSD", "1h", false),
            ("COINBASE:BTCUSD", "1D", false),
            ("KRAKEN:BTCUSD", "1W", false),
            ("KRAKEN:BTCUSD", "1D", true),
            ("HYPERLIQUID:BTCUSDC.P", "1W", false),
            ("HYPERLIQUID:BTCUSDC.P", "1M", false),
            ("HYPERLIQUID:BTCUSDC.P", "1D", true),
            ("BINANCE:BTCUSDT", "1W", true),
        ];
        {
            let c = Cache::open(dir.path()).unwrap();
            c.conn
                .execute("DELETE FROM meta WHERE key = 'whole_history'", [])
                .unwrap();
            for (sym, t, _) in all {
                c.save(sym, tf(t), &[bar]).unwrap();
            }
        }
        let c = Cache::open(dir.path()).unwrap();
        for (sym, t, kept) in all {
            assert_eq!(c.last(sym, tf(t), 10).unwrap().len(), usize::from(kept), "{sym} {t}");
        }
        // Only once: bars saved after stay.
        c.save("COINBASE:BTCUSD", tf("1h"), &[bar]).unwrap();
        drop(c);
        let c = Cache::open(dir.path()).unwrap();
        assert_eq!(c.last("COINBASE:BTCUSD", tf("1h"), 10).unwrap().len(), 1);
    }

    /// Once: US stocks' regular-hours series lose bars outside the session
    /// (Alpaca kept them); `#ext` series and crypto keep theirs.
    #[test]
    fn us_regular_series_drop_extended_bars_once() {
        let dir = tempfile::tempdir().unwrap();
        let tf = Timeframe::parse("1m").unwrap();
        let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let bar = |t: &str| Bar {
            time: ms(t),
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            quote_volume: None,
            volume: 1.0,
        };
        // Monday 30 Nov 2026: 13:00Z is pre-market, 15:00Z regular.
        let bars = [bar("2026-11-30T13:00:00Z"), bar("2026-11-30T15:00:00Z")];
        {
            let c = Cache::open(dir.path()).unwrap();
            for sym in ["NASDAQ:AAPL", "NASDAQ:AAPL#ext", "BINANCE:BTCUSDT"] {
                c.save(sym, tf, &bars).unwrap();
            }
            c.conn
                .execute("DELETE FROM meta WHERE key IN ('us_regular_only', 'ext_trimmed')", [])
                .unwrap();
        }
        let c = Cache::open(dir.path()).unwrap();
        let n = |sym: &str| -> i64 {
            c.conn
                .query_row("SELECT count(*) FROM bars WHERE sym = ?1", [sym], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(n("NASDAQ:AAPL"), 1, "the pre-market bar is gone");
        assert_eq!(n("NASDAQ:AAPL#ext"), 0, "extended series fetched again, trimmed");
        assert_eq!(n("BINANCE:BTCUSDT"), 2);
    }

    #[test]
    fn clearing_empties_bars_keeps_symbols_and_shrinks_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let tf = Timeframe::parse("1m").unwrap();
        let bars: Vec<Bar> = (0..20_000)
            .map(|i| Bar {
                time: i * 60_000,
                open: 1.0,
                high: 2.0,
                low: 0.5,
                close: 1.5,
                quote_volume: None,
                volume: 3.0,
            })
            .collect();
        let c = Cache::open(dir.path()).unwrap();
        c.save("BINANCE:BTCUSDT", tf, &bars).unwrap();
        c.save_symbols("binance", &[Symbol::bare("BINANCE:BTCUSDT")]).unwrap();
        let before = size(dir.path());
        // Another connection stays open meanwhile, as a chart's would.
        clear(dir.path()).unwrap();
        assert!(c.last("BINANCE:BTCUSDT", tf, 10).unwrap().is_empty());
        assert!(size(dir.path()) < before / 4, "{} → {}", before, size(dir.path()));
        assert_eq!(c.symbols().unwrap().len(), 1);
    }

    /// An exchange's list of pairs it stopped trading stays apart from its
    /// trading ones: search finds them, nothing takes them for trading.
    #[test]
    fn delisted_pairs_are_kept_apart() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::open(dir.path()).unwrap();
        c.save_symbols("binance", &[Symbol::bare("BINANCE:BTCUSDT")]).unwrap();
        c.save_symbols("binance_delisted", &[Symbol::bare("BINANCE:CREAMUSDT")])
            .unwrap();
        let ids = |l: Vec<Symbol>| l.into_iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(ids(c.symbols().unwrap()), ["BINANCE:BTCUSDT"]);
        assert_eq!(ids(c.delisted().unwrap()), ["BINANCE:CREAMUSDT"]);
    }

    #[test]
    fn a_damaged_cache_is_moved_aside_and_started_again() {
        let dir = tempfile::tempdir().unwrap();
        let tf = Timeframe::parse("1m").unwrap();
        let bars: Vec<Bar> = (0..3000)
            .map(|i| Bar {
                time: i * 60_000,
                open: 1.0,
                high: 2.0,
                low: 0.5,
                close: 1.5,
                quote_volume: None,
                volume: 3.0,
            })
            .collect();
        {
            let c = Cache::open(dir.path()).unwrap();
            c.save("BINANCE:BTCUSDT", tf, &bars).unwrap();
        }
        assert!(!repair(dir.path()), "a sound file stays");
        // Scribble over a page in the middle (a crash mid-write, a bad disk).
        let path = dir.path().join("bars.db");
        let mut bytes = std::fs::read(&path).unwrap();
        assert!(bytes.len() > 40_000);
        bytes[16_384..32_768].fill(0xA5);
        std::fs::write(&path, bytes).unwrap();
        assert!(repair(dir.path()));
        assert!(dir.path().join("bars.db.broken").exists());
        let c = Cache::open(dir.path()).unwrap();
        assert!(c.last("BINANCE:BTCUSDT", tf, 10).unwrap().is_empty());
        c.save("BINANCE:BTCUSDT", tf, &bars[..5]).unwrap();
        assert_eq!(c.last("BINANCE:BTCUSDT", tf, 10).unwrap().len(), 5);
    }

    #[test]
    fn yahoos_stray_bars_are_removed_once() {
        let dir = tempfile::tempdir().unwrap();
        let tf = |s: &str| Timeframe::parse(s).unwrap();
        let bar = |t: i64, flat: bool| Bar {
            time: t,
            open: 1.0,
            high: if flat { 1.0 } else { 2.0 },
            low: if flat { 1.0 } else { 0.5 },
            close: 1.0,
            quote_volume: None,
            volume: if flat { 0.0 } else { 5.0 },
        };
        let close = 1_794_430_800_000; // 11 Nov 2026 21:00 UTC, NYSE's close
        let quiet = close - 3_600_000; // 15:00 New York: in session
        {
            let c = Cache::open(dir.path()).unwrap();
            let m15 = tf("15m");
            c.save(
                "NASDAQ:NVDA",
                m15,
                &[bar(quiet, true), bar(close - 900_000, false), bar(close, true)],
            )
            .unwrap();
            c.save(
                "NASDAQ:NVDA",
                tf("1m"),
                &[bar(close - 60_000, false), bar(close + 26_000, true)],
            )
            .unwrap();
            c.save("NASDAQ:NVDA#ext", m15, &[bar(close, true)]).unwrap();
            c.save("FX:EURUSD", m15, &[bar(close, true)]).unwrap();
            c.save("BINANCE:BTCUSDT", m15, &[bar(close, true)]).unwrap();
            c.save("NASDAQ:NVDA", tf("1W"), &[bar(1_794_182_400_000, false)])
                .unwrap();
            c.save("BINANCE:BTCUSDT", tf("1W"), &[bar(1_794_182_400_000, false)])
                .unwrap();
            c.conn
                .execute("DELETE FROM meta WHERE key = 'yahoo_now_points'", [])
                .unwrap();
        }
        let c = Cache::open(dir.path()).unwrap();
        let times = |s: &str, t: &str| c.last(s, tf(t), 10).unwrap().iter().map(|b| b.time).collect::<Vec<_>>();
        assert_eq!(times("NASDAQ:NVDA", "15m"), vec![quiet, close - 900_000]);
        assert_eq!(times("NASDAQ:NVDA", "1m"), vec![close - 60_000]);
        assert_eq!(times("NASDAQ:NVDA#ext", "15m"), vec![close]);
        assert_eq!(times("FX:EURUSD", "15m"), vec![close]);
        assert_eq!(times("BINANCE:BTCUSDT", "15m"), vec![close]);
        assert!(times("NASDAQ:NVDA", "1W").is_empty());
        assert_eq!(times("BINANCE:BTCUSDT", "1W").len(), 1);
    }

    /// Issue #15: Yahoo's live point in pre-market, saved as a bar at every
    /// poll; only those go (a quiet bar on the grid, or one with volume, stays).
    #[test]
    fn extended_hours_now_points_are_removed_once() {
        let dir = tempfile::tempdir().unwrap();
        let m15 = Timeframe::parse("15m").unwrap();
        let bar = |t: i64, flat: bool, v: f64| Bar {
            time: t,
            open: 1.0,
            high: if flat { 1.0 } else { 2.0 },
            low: 1.0,
            close: 1.0,
            quote_volume: None,
            volume: v,
        };
        let grid = 1_797_593_400_000; // 18 Dec 2026 11:30 UTC, pre-market
        let kept = vec![grid, grid + 900_000, grid + 1_800_000];
        {
            let c = Cache::open(dir.path()).unwrap();
            let all = [
                bar(grid, true, 0.0),
                bar(grid + 383_000, true, 0.0),
                bar(grid + 900_000, false, 0.0),
                bar(grid + 1_163_000, true, 0.0),
                bar(grid + 1_800_000, true, 4.0),
            ];
            c.save("NASDAQ:AMZN#ext", m15, &all).unwrap();
            c.save("NASDAQ:AMZN", m15, &[bar(grid + 383_000, true, 0.0)]).unwrap();
            c.conn
                .execute("DELETE FROM meta WHERE key = 'ext_now_points'", [])
                .unwrap();
        }
        let c = Cache::open(dir.path()).unwrap();
        let times = |s: &str| c.last(s, m15, 10).unwrap().iter().map(|b| b.time).collect::<Vec<_>>();
        assert_eq!(times("NASDAQ:AMZN#ext"), kept);
        assert_eq!(
            times("NASDAQ:AMZN"),
            vec![grid + 383_000],
            "not an extended-hours series"
        );
    }

    #[test]
    fn saves_loads_and_pages() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::open(dir.path()).unwrap();
        let tf = Timeframe::parse("1m").unwrap();
        let bars: Vec<Bar> = (0..10)
            .map(|i| Bar {
                time: i * 60_000,
                open: 1.0,
                high: 2.0,
                low: 0.5,
                close: i as f64,
                quote_volume: None,
                volume: 1.0,
            })
            .collect();
        c.save("BINANCE:BTCUSDT", tf, &bars).unwrap();
        let last = c.last("BINANCE:BTCUSDT", tf, 3).unwrap();
        assert_eq!(last.iter().map(|b| b.close).collect::<Vec<_>>(), vec![7.0, 8.0, 9.0]);
        let older = c.before("BINANCE:BTCUSDT", tf, last[0].time, 2).unwrap();
        assert_eq!(older.iter().map(|b| b.close).collect::<Vec<_>>(), vec![5.0, 6.0]);
        // Saving again replaces (a forming bar that has since closed).
        let mut fixed = bars[9];
        fixed.close = 99.0;
        c.save("BINANCE:BTCUSDT", tf, &[fixed]).unwrap();
        assert_eq!(c.last("BINANCE:BTCUSDT", tf, 1).unwrap()[0].close, 99.0);
    }
}
