//! Each exchange's book and trades protocol. Sync rules, from the
//! exchanges' docs (Nov 2026):
//! - Binance spot: buffer `@depth` updates, fetch a REST snapshot, drop
//!   updates with `u` ≤ `lastUpdateId`; afterwards an update whose `U` is
//!   past the book's id + 1 is a gap. Aggressor: `m` ("is the buyer the
//!   market maker?") true means a seller hit the bid.
//! - Binance perpetuals: the same, but the first update must straddle the
//!   snapshot (`U` ≤ id ≤ `u`) and each next `pu` must equal the last `u`.
//! - Bybit: a snapshot on subscribe, then deltas with `u` one up each
//!   time; a new snapshot resets. Aggressor: `S`, the taker's side.
//! - OKX: a snapshot, then updates whose `prevSeqId` must equal the last
//!   `seqId`, plus a CRC32 checksum over the top 25 levels. Aggressor:
//!   `side`, the taker's side.
//! - Coinbase (Advanced Trade): a per-connection `sequence_num` on every
//!   message; any gap restarts. `market_trades` `side` is the MAKER's side,
//!   so the aggressor is the other one.
//! - Kraken (v2): a snapshot, then updates checked by a CRC32 over the top
//!   10 levels; the book is cut to the depth asked for. Aggressor: `side`,
//!   the taker's.
//! - Hyperliquid: the top levels sent whole every block. Aggressor: `side`
//!   ("Side is aggressing side for trades": B buy, A sell).
//! - Bitfinex (v2): a snapshot of the top 250 price levels, then updates
//!   (`count` 0 removes; `amount` > 0 a bid, < 0 an ask); with the
//!   checksum flag a CRC32 (signed) of the top 25 bids and asks,
//!   interleaved, each "price:amount" as sent (asks' amounts negative),
//!   comes every few seconds. Aggressor: the `te` trade's `amount` sign
//!   (positive a buy).
//! - Gemini (v2 market data): the whole book first, then changes;
//!   no sequence or checksum, so a crossed book (best bid at or over the
//!   best ask) restarts it. Aggressor: `side`, the taker's.

use super::{Flow, Side, State, Trade, Unsupported, Venue};
use crate::provider::{self, Error, Result, num};
use opentern_core::Symbol;
use std::collections::BTreeMap;
use std::time::Duration;

type Socket = (provider::Socket, std::net::TcpStream);
type Sockets = Vec<Socket>;
/// A REST snapshot: its update id, bids, asks.
type Levels = (u64, Vec<(f64, f64)>, Vec<(f64, f64)>);

pub(crate) fn for_symbol(sym: &Symbol) -> std::result::Result<Box<dyn Venue>, Unsupported> {
    // Open interest has no order book.
    if opentern_core::oi_perp(&sym.id).is_some() {
        return Err(Unsupported::Market);
    }
    let pair = sym.ticker().trim_end_matches(".P").to_string();
    let perp = crate::binance::is_perp(sym);
    Ok(match sym.exchange() {
        "BINANCE" => Box::new(Binance::new(pair, perp)),
        "BYBIT" => Box::new(Bybit { pair, perp, last: None }),
        "OKX" => {
            let inst = crate::okx::inst_id(sym);
            // Perpetuals count contracts: turned into coins (`Okx::swap`).
            if inst.ends_with("-SWAP") {
                Box::new(Okx::swap(inst))
            } else {
                Box::new(Okx::new(inst))
            }
        }
        "COINBASE" => Box::new(Coinbase {
            product: crate::coinbase::product(sym),
            seq: None,
        }),
        "KRAKEN" => {
            let (rest, ws) = crate::kraken::pairs(sym);
            Box::new(Kraken {
                rest,
                ws,
                decimals: None,
            })
        }
        "BITFINEX" => Box::new(Bitfinex::new(crate::bitfinex::symbol(sym))),
        "GEMINI" => Box::new(Gemini {
            pair: crate::gemini::pair(sym),
            have: false,
        }),
        "HYPERLIQUID" => Box::new(Hyperliquid {
            coin: crate::hyperliquid::coin(sym),
            have: false,
        }),
        _ => return Err(Unsupported::Market),
    })
}

fn json(text: &str) -> Option<serde_json::Value> {
    serde_json::from_str(text).ok()
}

/// `[[price, amount, …], …]` with numbers or numeric strings.
pub(crate) fn pairs(v: &serde_json::Value) -> Vec<(f64, f64)> {
    v.as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| Some((num(r.get(0)?)?, num(r.get(1)?)?)))
                .collect()
        })
        .unwrap_or_default()
}

fn rfc3339_ms(v: &serde_json::Value) -> Option<i64> {
    v.as_str()?.parse::<jiff::Timestamp>().ok().map(|t| t.as_millisecond())
}

// ---------------------------------------------------------------- Binance

/// One `depthUpdate`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Depth {
    pub first: u64,
    pub last: u64,
    pub prev: Option<u64>,
    pub bids: Vec<(f64, f64)>,
    pub asks: Vec<(f64, f64)>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Accept {
    Skip,
    Apply,
    Gap,
}

/// Binance's update-id rules once a snapshot is in.
pub(crate) struct BinanceSeq {
    pub perp: bool,
    pub id: u64,
    pub started: bool,
}

impl BinanceSeq {
    pub(crate) fn accept(&mut self, d: &Depth) -> Accept {
        if self.perp {
            if !self.started {
                if d.last < self.id {
                    return Accept::Skip;
                }
                if d.first <= self.id && d.last >= self.id {
                    self.started = true;
                    self.id = d.last;
                    return Accept::Apply;
                }
                return Accept::Gap;
            }
            if d.prev != Some(self.id) {
                return Accept::Gap;
            }
            self.id = d.last;
            return Accept::Apply;
        }
        if d.last <= self.id {
            return Accept::Skip;
        }
        if d.first > self.id + 1 {
            return Accept::Gap;
        }
        self.id = d.last;
        Accept::Apply
    }
}

pub(crate) struct Binance {
    pair: String,
    perp: bool,
    agent: provider::Shared,
    seq: Option<BinanceSeq>,
    waiting: Vec<Depth>,
}

impl Binance {
    fn new(pair: String, perp: bool) -> Binance {
        Binance {
            pair,
            perp,
            agent: provider::Shared,
            seq: None,
            waiting: Vec::new(),
        }
    }

    fn snapshot(&self) -> Result<Levels> {
        let v = if self.perp {
            crate::binance::get_futures(&self.agent, &format!("/fapi/v1/depth?symbol={}&limit=1000", self.pair))?
        } else {
            crate::binance::get(&self.agent, &format!("/api/v3/depth?symbol={}&limit=5000", self.pair))?
        };
        let id = v["lastUpdateId"]
            .as_u64()
            .ok_or_else(|| Error::Bad("Binance: unexpected order book reply".into()))?;
        Ok((id, pairs(&v["bids"]), pairs(&v["asks"])))
    }

    fn apply(d: &Depth, st: &mut State) {
        for (p, q) in &d.bids {
            st.set(true, *p, *q);
        }
        for (p, q) in &d.asks {
            st.set(false, *p, *q);
        }
    }
}

pub(crate) fn binance_depth(d: &serde_json::Value) -> Option<Depth> {
    Some(Depth {
        first: d["U"].as_u64()?,
        last: d["u"].as_u64()?,
        prev: d["pu"].as_u64(),
        bids: pairs(&d["b"]),
        asks: pairs(&d["a"]),
    })
}

pub(crate) fn binance_trade(d: &serde_json::Value) -> Option<Trade> {
    Some(Trade {
        time: d["T"].as_i64()?,
        price: num(&d["p"])?,
        qty: num(&d["q"])?,
        side: Some(if d["m"].as_bool()? { Side::Sell } else { Side::Buy }),
    })
}

impl Venue for Binance {
    fn open(&mut self) -> Result<Sockets> {
        self.seq = None;
        self.waiting.clear();
        let l = self.pair.to_lowercase();
        // Futures depth streams moved to /public (checked Nov 2026: /market
        // sends no depth); trades stay on /market.
        if self.perp {
            Ok(vec![
                crate::binance::futures_websocket(&format!("/public/stream?streams={l}@depth@100ms"))?,
                crate::binance::futures_websocket(&format!("/market/stream?streams={l}@aggTrade"))?,
            ])
        } else {
            Ok(vec![crate::binance::spot_websocket(&format!(
                "/stream?streams={l}@depth@100ms/{l}@trade"
            ))?])
        }
    }

    fn on_text(&mut self, text: &str, st: &mut State) -> Result<Flow> {
        let Some(v) = json(text) else { return Ok(Flow::Ok) };
        let d = &v["data"];
        match d["e"].as_str() {
            Some("trade" | "aggTrade") => {
                if let Some(t) = binance_trade(d) {
                    st.trade(t);
                }
            }
            Some("depthUpdate") => {
                let Some(dep) = binance_depth(d) else {
                    return Ok(Flow::Ok);
                };
                st.heard();
                if self.seq.is_none() {
                    self.waiting.push(dep);
                    // The snapshot must not be older than the first update.
                    let mut snap = self.snapshot()?;
                    let mut tries = 0;
                    while snap.0 < self.waiting[0].first && tries < 3 {
                        std::thread::sleep(Duration::from_millis(300));
                        snap = self.snapshot()?;
                        tries += 1;
                    }
                    if snap.0 < self.waiting[0].first {
                        return Ok(Flow::Resync("snapshot older than the updates"));
                    }
                    st.replace(&snap.1, &snap.2);
                    let mut seq = BinanceSeq {
                        perp: self.perp,
                        id: snap.0,
                        started: false,
                    };
                    for w in std::mem::take(&mut self.waiting) {
                        match seq.accept(&w) {
                            Accept::Skip => {}
                            Accept::Apply => Self::apply(&w, st),
                            Accept::Gap => return Ok(Flow::Resync("gap after the snapshot")),
                        }
                    }
                    self.seq = Some(seq);
                    st.live();
                    return Ok(Flow::Ok);
                }
                let seq = self.seq.as_mut().expect("synced");
                match seq.accept(&dep) {
                    Accept::Skip => {}
                    Accept::Apply => Self::apply(&dep, st),
                    Accept::Gap => return Ok(Flow::Resync("update id gap")),
                }
            }
            _ => {}
        }
        Ok(Flow::Ok)
    }

    fn ping(&self) -> Option<(&'static str, Duration)> {
        None
    }
}

// ------------------------------------------------------------------ Bybit

pub(crate) struct Bybit {
    pair: String,
    perp: bool,
    last: Option<u64>,
}

impl Venue for Bybit {
    fn open(&mut self) -> Result<Sockets> {
        self.last = None;
        let path = if self.perp {
            "/v5/public/linear"
        } else {
            "/v5/public/spot"
        };
        let (mut ws, tcp) = provider::websocket("stream.bybit.com", 443, path)?;
        let sub = serde_json::json!({"op": "subscribe", "args": [
            format!("orderbook.1000.{}", self.pair), format!("publicTrade.{}", self.pair)]});
        provider::send_text(&mut ws, &sub.to_string())?;
        Ok(vec![(ws, tcp)])
    }

    fn on_text(&mut self, text: &str, st: &mut State) -> Result<Flow> {
        let Some(v) = json(text) else { return Ok(Flow::Ok) };
        if v["success"].as_bool() == Some(false) {
            return Err(Error::Bad(format!(
                "Bybit: {}",
                v["ret_msg"].as_str().unwrap_or("error")
            )));
        }
        let topic = v["topic"].as_str().unwrap_or("");
        if topic.starts_with("orderbook.") {
            bybit_book(&v, &mut self.last, st)
        } else {
            if topic.starts_with("publicTrade.") {
                for t in v["data"].as_array().into_iter().flatten() {
                    let side = match t["S"].as_str() {
                        Some("Buy") => Some(Side::Buy),
                        Some("Sell") => Some(Side::Sell),
                        _ => None,
                    };
                    if let (Some(time), Some(price), Some(qty)) = (t["T"].as_i64(), num(&t["p"]), num(&t["v"])) {
                        st.trade(Trade { time, price, qty, side });
                    }
                }
            }
            Ok(Flow::Ok)
        }
    }

    fn ping(&self) -> Option<(&'static str, Duration)> {
        Some((r#"{"op":"ping"}"#, Duration::from_secs(20)))
    }
}

pub(crate) fn bybit_book(v: &serde_json::Value, last: &mut Option<u64>, st: &mut State) -> Result<Flow> {
    let d = &v["data"];
    let Some(u) = d["u"].as_u64() else { return Ok(Flow::Ok) };
    st.heard();
    match v["type"].as_str() {
        Some("snapshot") => {
            st.replace(&pairs(&d["b"]), &pairs(&d["a"]));
            *last = Some(u);
            st.live();
        }
        Some("delta") => {
            match *last {
                None => return Ok(Flow::Ok),
                Some(l) if u != l + 1 => return Ok(Flow::Resync("update id gap")),
                _ => {}
            }
            for (p, q) in pairs(&d["b"]) {
                st.set(true, p, q);
            }
            for (p, q) in pairs(&d["a"]) {
                st.set(false, p, q);
            }
            *last = Some(u);
        }
        _ => {}
    }
    Ok(Flow::Ok)
}

// -------------------------------------------------------------------- OKX

pub(crate) struct Okx {
    inst: String,
    seq: Option<i64>,
    /// The levels as sent, for the checksum.
    raw: [BTreeMap<u64, (String, String)>; 2],
    /// Coins per contract, for a perpetual (its amounts count contracts):
    /// None until OKX says (`ctVal`), 1 for spot.
    coins: Option<f64>,
}

impl Okx {
    pub(crate) fn new(inst: String) -> Okx {
        Okx {
            inst,
            seq: None,
            raw: [BTreeMap::new(), BTreeMap::new()],
            coins: Some(1.0),
        }
    }

    /// A perpetual swap, its amounts turned into coins with the contract's
    /// size (asked for on connecting).
    pub(crate) fn swap(inst: String) -> Okx {
        Okx {
            coins: None,
            ..Okx::new(inst)
        }
    }

    /// A swap whose contract size is already known (tests).
    #[cfg(test)]
    pub(crate) fn swap_sized(inst: String, coins: f64) -> Okx {
        Okx {
            coins: Some(coins),
            ..Okx::new(inst)
        }
    }

    /// Coins per contract of a swap, from OKX's instrument list: only when
    /// the contract is sized in the coin itself.
    pub(super) fn contract_size(inst: &str) -> Result<f64> {
        let v = crate::okx::Okx::default().get(&format!("/api/v5/public/instruments?instType=SWAP&instId={inst}"))?;
        let d = &v["data"][0];
        let base = inst.split('-').next().unwrap_or_default();
        match (num(&d["ctVal"]), d["ctValCcy"].as_str()) {
            (Some(c), Some(ccy)) if c > 0.0 && ccy.eq_ignore_ascii_case(base) => Ok(c),
            _ => Err(Error::Bad(format!("OKX: no contract size for {inst}"))),
        }
    }

    fn set(&mut self, bid: bool, row: &serde_json::Value, st: &mut State) {
        let (Some(ps), Some(qs)) = (row.get(0).and_then(|x| x.as_str()), row.get(1).and_then(|x| x.as_str())) else {
            return;
        };
        let (Ok(p), Ok(q)) = (ps.parse::<f64>(), qs.parse::<f64>()) else {
            return;
        };
        let side = &mut self.raw[if bid { 0 } else { 1 }];
        if q == 0.0 {
            side.remove(&p.to_bits());
        } else {
            side.insert(p.to_bits(), (ps.to_string(), qs.to_string()));
        }
        st.set(bid, p, q * self.coins.unwrap_or(1.0));
    }

    /// CRC32 of the top 25 levels, bid and ask interleaved, "px:sz".
    pub(crate) fn checksum(&self) -> i32 {
        let bids: Vec<&(String, String)> = self.raw[0].values().rev().take(25).collect();
        let asks: Vec<&(String, String)> = self.raw[1].values().take(25).collect();
        let mut parts: Vec<&str> = Vec::new();
        for i in 0..25 {
            if let Some((p, q)) = bids.get(i) {
                parts.push(p);
                parts.push(q);
            }
            if let Some((p, q)) = asks.get(i) {
                parts.push(p);
                parts.push(q);
            }
        }
        crc32fast::hash(parts.join(":").as_bytes()) as i32
    }

    pub(crate) fn on_book(&mut self, v: &serde_json::Value, st: &mut State) -> Flow {
        let Some(d) = v["data"].get(0) else { return Flow::Ok };
        st.heard();
        let snapshot = v["action"].as_str() == Some("snapshot");
        let seq = d["seqId"].as_i64();
        if snapshot {
            self.raw = [BTreeMap::new(), BTreeMap::new()];
            st.replace(&[], &[]);
        } else {
            let Some(last) = self.seq else { return Flow::Ok };
            if d["prevSeqId"].as_i64() != Some(last) {
                return Flow::Resync("sequence gap");
            }
        }
        for (bid, k) in [(true, "bids"), (false, "asks")] {
            for row in d[k].as_array().into_iter().flatten() {
                self.set(bid, row, st);
            }
        }
        // OKX sends 0 now that the checksum is retired (seen Nov 2026).
        if let Some(want) = d["checksum"].as_i64().filter(|c| *c != 0)
            && self.checksum() != want as i32
        {
            return Flow::Resync("checksum mismatch");
        }
        self.seq = seq;
        if snapshot {
            st.live();
        }
        Flow::Ok
    }
}

impl Venue for Okx {
    fn open(&mut self) -> Result<Sockets> {
        self.seq = None;
        if self.coins.is_none() {
            self.coins = Some(Okx::contract_size(&self.inst)?);
        }
        let (mut ws, tcp) = provider::websocket("ws.okx.com", 443, "/ws/v5/public")?;
        let sub = serde_json::json!({"op": "subscribe", "args": [
            {"channel": "books", "instId": self.inst}, {"channel": "trades", "instId": self.inst}]});
        provider::send_text(&mut ws, &sub.to_string())?;
        Ok(vec![(ws, tcp)])
    }

    fn on_text(&mut self, text: &str, st: &mut State) -> Result<Flow> {
        let Some(v) = json(text) else { return Ok(Flow::Ok) };
        if v["event"].as_str() == Some("error") {
            return Err(Error::Bad(format!("OKX: {}", v["msg"].as_str().unwrap_or("error"))));
        }
        match v["arg"]["channel"].as_str() {
            Some("books") => return Ok(self.on_book(&v, st)),
            Some("trades") => {
                for t in v["data"].as_array().into_iter().flatten() {
                    let side = match t["side"].as_str() {
                        Some("buy") => Some(Side::Buy),
                        Some("sell") => Some(Side::Sell),
                        _ => None,
                    };
                    let time = t["ts"].as_str().and_then(|s| s.parse().ok());
                    if let (Some(time), Some(price), Some(qty)) = (time, num(&t["px"]), num(&t["sz"])) {
                        let qty = qty * self.coins.unwrap_or(1.0);
                        st.trade(Trade { time, price, qty, side });
                    }
                }
            }
            _ => {}
        }
        Ok(Flow::Ok)
    }

    fn ping(&self) -> Option<(&'static str, Duration)> {
        Some(("ping", Duration::from_secs(20)))
    }
}

// --------------------------------------------------------------- Coinbase

pub(crate) struct Coinbase {
    product: String,
    seq: Option<u64>,
}

impl Coinbase {
    #[cfg(test)]
    pub(crate) fn for_test(product: &str) -> Coinbase {
        Coinbase {
            product: product.into(),
            seq: None,
        }
    }

    pub(crate) fn on_message(&mut self, v: &serde_json::Value, st: &mut State) -> Result<Flow> {
        if v["type"].as_str() == Some("error") {
            return Err(Error::Bad(format!(
                "Coinbase: {}",
                v["message"].as_str().unwrap_or("error")
            )));
        }
        if let Some(n) = v["sequence_num"].as_u64() {
            if let Some(p) = self.seq
                && n != p + 1
            {
                return Ok(Flow::Resync("message sequence gap"));
            }
            self.seq = Some(n);
        }
        match v["channel"].as_str() {
            Some("l2_data") => {
                st.heard();
                for ev in v["events"].as_array().into_iter().flatten() {
                    let rows = ev["updates"].as_array().cloned().unwrap_or_default();
                    let level = |r: &serde_json::Value| Some((num(&r["price_level"])?, num(&r["new_quantity"])?));
                    if ev["type"].as_str() == Some("snapshot") {
                        let side = |s: &str| -> Vec<(f64, f64)> {
                            rows.iter()
                                .filter(|r| r["side"].as_str() == Some(s))
                                .filter_map(level)
                                .collect()
                        };
                        st.replace(&side("bid"), &side("offer"));
                        st.live();
                    } else {
                        for r in &rows {
                            if let Some((p, q)) = level(r) {
                                st.set(r["side"].as_str() == Some("bid"), p, q);
                            }
                        }
                    }
                }
            }
            Some("market_trades") => {
                for ev in v["events"].as_array().into_iter().flatten() {
                    // The first message repeats recent trades: not since now.
                    if ev["type"].as_str() == Some("snapshot") {
                        continue;
                    }
                    for t in ev["trades"].as_array().into_iter().flatten() {
                        // `side` is the maker's; the aggressor is the other.
                        let side = match t["side"].as_str() {
                            Some("BUY") => Some(Side::Sell),
                            Some("SELL") => Some(Side::Buy),
                            _ => None,
                        };
                        let time = rfc3339_ms(&t["time"]).unwrap_or_else(provider::now_ms);
                        if let (Some(price), Some(qty)) = (num(&t["price"]), num(&t["size"])) {
                            st.trade(Trade { time, price, qty, side });
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(Flow::Ok)
    }
}

impl Venue for Coinbase {
    fn open(&mut self) -> Result<Sockets> {
        self.seq = None;
        let (mut ws, tcp) = provider::websocket("advanced-trade-ws.coinbase.com", 443, "/")?;
        for ch in ["level2", "market_trades", "heartbeats"] {
            let sub = serde_json::json!({"type": "subscribe", "product_ids": [self.product], "channel": ch});
            provider::send_text(&mut ws, &sub.to_string())?;
        }
        Ok(vec![(ws, tcp)])
    }

    fn on_text(&mut self, text: &str, st: &mut State) -> Result<Flow> {
        match json(text) {
            Some(v) => self.on_message(&v, st),
            None => Ok(Flow::Ok),
        }
    }

    fn ping(&self) -> Option<(&'static str, Duration)> {
        None
    }
}

// ----------------------------------------------------------------- Kraken

const KRAKEN_DEPTH: usize = 1000;

pub(crate) struct Kraken {
    rest: String,
    ws: String,
    /// Price and amount decimals, for the checksum.
    decimals: Option<(usize, usize)>,
}

/// Kraken's checksum: the top 10 asks (lowest first) then bids (highest
/// first), each price and amount without the point or leading zeros.
pub(crate) fn kraken_checksum(st: &State, pdec: usize, qdec: usize) -> u32 {
    let digits = |x: f64, d: usize| -> String {
        let s = format!("{x:.d$}").replace('.', "");
        let t = s.trim_start_matches('0');
        if t.is_empty() { "0".into() } else { t.to_string() }
    };
    let mut s = String::new();
    for (k, q) in st.asks.iter().take(10) {
        s.push_str(&digits(super::price_of(*k), pdec));
        s.push_str(&digits(*q, qdec));
    }
    for (k, q) in st.bids.iter().rev().take(10) {
        s.push_str(&digits(super::price_of(*k), pdec));
        s.push_str(&digits(*q, qdec));
    }
    crc32fast::hash(s.as_bytes())
}

impl Kraken {
    pub(crate) fn on_book(&mut self, v: &serde_json::Value, st: &mut State) -> Flow {
        let Some(d) = v["data"].get(0) else { return Flow::Ok };
        st.heard();
        let rows = |k: &str| -> Vec<(f64, f64)> {
            d[k].as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| Some((num(&r["price"])?, num(&r["qty"])?)))
                .collect()
        };
        let snapshot = v["type"].as_str() == Some("snapshot");
        if snapshot {
            st.replace(&rows("bids"), &rows("asks"));
        } else {
            for (p, q) in rows("bids") {
                st.set(true, p, q);
            }
            for (p, q) in rows("asks") {
                st.set(false, p, q);
            }
        }
        st.truncate(KRAKEN_DEPTH);
        if let (Some(want), Some((pd, qd))) = (d["checksum"].as_u64(), self.decimals)
            && kraken_checksum(st, pd, qd) as u64 != want
        {
            return Flow::Resync("checksum mismatch");
        }
        if snapshot {
            st.live();
        }
        Flow::Ok
    }
}

impl Venue for Kraken {
    fn open(&mut self) -> Result<Sockets> {
        if self.decimals.is_none() {
            let v = provider::get_json(
                &provider::agent(),
                &format!("https://api.kraken.com/0/public/AssetPairs?pair={}", self.rest),
            )?;
            self.decimals = v["result"].as_object().and_then(|m| m.values().next()).and_then(|p| {
                Some((
                    p["pair_decimals"].as_u64()? as usize,
                    p["lot_decimals"].as_u64()? as usize,
                ))
            });
        }
        let (mut ws, tcp) = provider::websocket("ws.kraken.com", 443, "/v2")?;
        let book = serde_json::json!({"method": "subscribe", "params": {"channel": "book", "symbol": [self.ws], "depth": KRAKEN_DEPTH}});
        let trade = serde_json::json!({"method": "subscribe", "params": {"channel": "trade", "symbol": [self.ws], "snapshot": false}});
        provider::send_text(&mut ws, &book.to_string())?;
        provider::send_text(&mut ws, &trade.to_string())?;
        Ok(vec![(ws, tcp)])
    }

    fn on_text(&mut self, text: &str, st: &mut State) -> Result<Flow> {
        let Some(v) = json(text) else { return Ok(Flow::Ok) };
        if v["method"].as_str() == Some("subscribe") && v["success"].as_bool() == Some(false) {
            return Err(Error::Bad(format!(
                "Kraken: {}",
                v["error"].as_str().unwrap_or("error")
            )));
        }
        match v["channel"].as_str() {
            Some("book") => return Ok(self.on_book(&v, st)),
            Some("trade") => {
                for t in v["data"].as_array().into_iter().flatten() {
                    let side = match t["side"].as_str() {
                        Some("buy") => Some(Side::Buy),
                        Some("sell") => Some(Side::Sell),
                        _ => None,
                    };
                    let time = rfc3339_ms(&t["timestamp"]).unwrap_or_else(provider::now_ms);
                    if let (Some(price), Some(qty)) = (num(&t["price"]), num(&t["qty"])) {
                        st.trade(Trade { time, price, qty, side });
                    }
                }
            }
            _ => {}
        }
        Ok(Flow::Ok)
    }

    fn ping(&self) -> Option<(&'static str, Duration)> {
        Some((r#"{"method":"ping"}"#, Duration::from_secs(30)))
    }
}

// --------------------------------------------------------------- Bitfinex

pub(crate) struct Bitfinex {
    symbol: String,
    book: Option<i64>,
    trades: Option<i64>,
}

impl Bitfinex {
    pub(crate) fn new(symbol: String) -> Bitfinex {
        Bitfinex {
            symbol,
            book: None,
            trades: None,
        }
    }
}

/// A number as Bitfinex's checksum writes it (JavaScript's): the shortest
/// text that reads back the same, exponent form below 1e-6.
pub(crate) fn js_number(x: f64) -> String {
    if x != 0.0 && x.abs() < 1e-6 {
        format!("{x:e}")
    } else {
        format!("{x}")
    }
}

/// Bitfinex's checksum: the top 25 bids (highest first) and asks (lowest
/// first) interleaved, "price:amount" each, asks' amounts negative.
pub(crate) fn bitfinex_checksum(st: &State) -> i32 {
    let bids: Vec<_> = st.bids.iter().rev().take(25).collect();
    let asks: Vec<_> = st.asks.iter().take(25).collect();
    let mut parts = Vec::with_capacity(100);
    for i in 0..25 {
        if let Some((k, q)) = bids.get(i) {
            parts.push(js_number(super::price_of(**k)));
            parts.push(js_number(**q));
        }
        if let Some((k, q)) = asks.get(i) {
            parts.push(js_number(super::price_of(**k)));
            parts.push(js_number(-**q));
        }
    }
    crc32fast::hash(parts.join(":").as_bytes()) as i32
}

impl Bitfinex {
    fn level(&self, r: &serde_json::Value, st: &mut State) {
        let (Some(p), Some(c), Some(a)) = (num(&r[0]), num(&r[1]), num(&r[2])) else {
            return;
        };
        st.set(a > 0.0, p, if c == 0.0 { 0.0 } else { a.abs() });
    }

    fn trade(r: &serde_json::Value, st: &mut State) {
        let (Some(time), Some(amount), Some(price)) = (r[1].as_i64(), num(&r[2]), num(&r[3])) else {
            return;
        };
        let side = if amount > 0.0 { Side::Buy } else { Side::Sell };
        st.trade(Trade {
            time,
            price,
            qty: amount.abs(),
            side: Some(side),
        });
    }

    pub(crate) fn on_value(&mut self, v: &serde_json::Value, st: &mut State) -> Result<Flow> {
        if let Some(event) = v["event"].as_str() {
            match event {
                "subscribed" => {
                    let id = v["chanId"].as_i64();
                    match v["channel"].as_str() {
                        Some("book") => self.book = id,
                        Some("trades") => self.trades = id,
                        _ => {}
                    }
                }
                "error" => {
                    return Err(Error::Bad(format!(
                        "Bitfinex: {}",
                        v["msg"].as_str().unwrap_or("error")
                    )));
                }
                // 20051: the server restarts; 20060: maintenance starts.
                "info" if matches!(v["code"].as_i64(), Some(20051 | 20060)) => {
                    return Ok(Flow::Resync("server restarting"));
                }
                _ => {}
            }
            return Ok(Flow::Ok);
        }
        let Some(chan) = v.get(0).and_then(|c| c.as_i64()) else {
            return Ok(Flow::Ok);
        };
        let body = &v[1];
        if Some(chan) == self.book {
            st.heard();
            match body {
                serde_json::Value::String(s) if s == "cs" => {
                    if let Some(want) = v[2].as_i64()
                        && st.status == super::Status::Live
                        && bitfinex_checksum(st) as i64 != want
                    {
                        return Ok(Flow::Resync("checksum mismatch"));
                    }
                }
                serde_json::Value::Array(rows) if rows.first().is_some_and(|r| r.is_array()) => {
                    let (mut bids, mut asks) = (Vec::new(), Vec::new());
                    for r in rows {
                        if let (Some(p), Some(a)) = (num(&r[0]), num(&r[2])) {
                            if a > 0.0 { &mut bids } else { &mut asks }.push((p, a.abs()));
                        }
                    }
                    st.replace(&bids, &asks);
                    st.live();
                }
                serde_json::Value::Array(_) => self.level(body, st),
                _ => {}
            }
        } else if Some(chan) == self.trades {
            match body {
                serde_json::Value::String(s) if s == "te" => Self::trade(&v[2], st),
                // The snapshot: recent trades (they only set the last price).
                serde_json::Value::Array(rows) => {
                    for r in rows.iter().rev() {
                        Self::trade(r, st);
                    }
                }
                _ => {}
            }
        }
        Ok(Flow::Ok)
    }
}

impl Venue for Bitfinex {
    fn open(&mut self) -> Result<Sockets> {
        (self.book, self.trades) = (None, None);
        let (mut ws, tcp) = provider::websocket(crate::bitfinex::WS_HOST, 443, "/ws/2")?;
        // 131072: send a checksum of the book every few seconds.
        provider::send_text(&mut ws, r#"{"event":"conf","flags":131072}"#)?;
        let book = serde_json::json!({"event": "subscribe", "channel": "book", "symbol": self.symbol, "prec": "P0", "freq": "F0", "len": "250"});
        let trades = serde_json::json!({"event": "subscribe", "channel": "trades", "symbol": self.symbol});
        provider::send_text(&mut ws, &book.to_string())?;
        provider::send_text(&mut ws, &trades.to_string())?;
        Ok(vec![(ws, tcp)])
    }

    fn on_text(&mut self, text: &str, st: &mut State) -> Result<Flow> {
        match json(text) {
            Some(v) => self.on_value(&v, st),
            None => Ok(Flow::Ok),
        }
    }

    fn ping(&self) -> Option<(&'static str, Duration)> {
        Some((r#"{"event":"ping"}"#, Duration::from_secs(20)))
    }
}

// ----------------------------------------------------------------- Gemini

pub(crate) struct Gemini {
    pair: String,
    have: bool,
}

impl Gemini {
    pub(crate) fn on_value(&mut self, v: &serde_json::Value, st: &mut State) -> Result<Flow> {
        match v["type"].as_str() {
            Some("l2_updates") => {
                st.heard();
                let rows: Vec<(bool, f64, f64)> = v["changes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| Some((c[0].as_str()? == "buy", num(&c[1])?, num(&c[2])?)))
                    .collect();
                if !self.have {
                    let (bids, asks): (Vec<_>, Vec<_>) = rows.iter().partition(|r| r.0);
                    let levels = |side: Vec<&(bool, f64, f64)>| side.iter().map(|r| (r.1, r.2)).collect::<Vec<_>>();
                    st.replace(&levels(bids), &levels(asks));
                    self.have = true;
                    st.live();
                } else {
                    for (bid, p, q) in rows {
                        st.set(bid, p, q);
                    }
                }
                // The first message carries the latest trades too.
                for t in v["trades"].as_array().into_iter().flatten() {
                    Self::trade(t, st);
                }
                if let (Some((b, _)), Some((a, _))) = (st.bids.last_key_value(), st.asks.first_key_value())
                    && super::price_of(*b) >= super::price_of(*a)
                {
                    return Ok(Flow::Resync("crossed book"));
                }
            }
            Some("trade") => Self::trade(v, st),
            Some("heartbeat") => st.heard(),
            _ if v["result"].as_str() == Some("error") => {
                return Err(Error::Bad(format!(
                    "Gemini: {}",
                    v["message"].as_str().or(v["reason"].as_str()).unwrap_or("error")
                )));
            }
            _ => {}
        }
        Ok(Flow::Ok)
    }

    fn trade(t: &serde_json::Value, st: &mut State) {
        let side = match t["side"].as_str() {
            Some("buy") => Some(Side::Buy),
            Some("sell") => Some(Side::Sell),
            _ => None,
        };
        let time = t["timestamp"].as_i64().unwrap_or_else(provider::now_ms);
        if let (Some(price), Some(qty)) = (num(&t["price"]), num(&t["quantity"])) {
            st.trade(Trade { time, price, qty, side });
        }
    }
}

#[cfg(test)]
impl Gemini {
    pub(crate) fn for_test(pair: &str) -> Gemini {
        Gemini {
            pair: pair.into(),
            have: false,
        }
    }
}

impl Venue for Gemini {
    fn open(&mut self) -> Result<Sockets> {
        self.have = false;
        let (mut ws, tcp) = provider::websocket(crate::gemini::WS_HOST, 443, "/v2/marketdata")?;
        let sub = serde_json::json!({"type": "subscribe", "subscriptions": [{"name": "l2", "symbols": [self.pair]}]});
        provider::send_text(&mut ws, &sub.to_string())?;
        Ok(vec![(ws, tcp)])
    }

    fn on_text(&mut self, text: &str, st: &mut State) -> Result<Flow> {
        match json(text) {
            Some(v) => self.on_value(&v, st),
            None => Ok(Flow::Ok),
        }
    }

    fn ping(&self) -> Option<(&'static str, Duration)> {
        None
    }
}

// ------------------------------------------------------------ Hyperliquid

pub(crate) struct Hyperliquid {
    coin: String,
    have: bool,
}

impl Venue for Hyperliquid {
    fn open(&mut self) -> Result<Sockets> {
        self.have = false;
        let (mut ws, tcp) = provider::websocket("api.hyperliquid.xyz", 443, "/ws")?;
        for kind in ["l2Book", "trades"] {
            let sub = serde_json::json!({"method": "subscribe", "subscription": {"type": kind, "coin": self.coin}});
            provider::send_text(&mut ws, &sub.to_string())?;
        }
        Ok(vec![(ws, tcp)])
    }

    fn on_text(&mut self, text: &str, st: &mut State) -> Result<Flow> {
        let Some(v) = json(text) else { return Ok(Flow::Ok) };
        match v["channel"].as_str() {
            Some("l2Book") => {
                let side = |i: usize| -> Vec<(f64, f64)> {
                    v["data"]["levels"][i]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|r| Some((num(&r["px"])?, num(&r["sz"])?)))
                        .collect()
                };
                let (bids, asks) = (side(0), side(1));
                st.heard();
                if self.have {
                    st.refresh(&bids, &asks);
                } else {
                    st.replace(&bids, &asks);
                    self.have = true;
                    st.live();
                }
            }
            Some("trades") => {
                for t in v["data"].as_array().into_iter().flatten() {
                    let side = match t["side"].as_str() {
                        Some("B") => Some(Side::Buy),
                        Some("A") => Some(Side::Sell),
                        _ => None,
                    };
                    if let (Some(time), Some(price), Some(qty)) = (t["time"].as_i64(), num(&t["px"]), num(&t["sz"])) {
                        st.trade(Trade { time, price, qty, side });
                    }
                }
            }
            Some("error") => return Err(Error::Bad("Hyperliquid refused the subscription".into())),
            _ => {}
        }
        Ok(Flow::Ok)
    }

    fn ping(&self) -> Option<(&'static str, Duration)> {
        Some((r#"{"method":"ping"}"#, Duration::from_secs(30)))
    }
}
