//! Market data for Opentern. The UI talks to a [`Hub`]; providers fetch
//! history and stream live bars; a local cache keeps what's been
//! downloaded; the resampler builds any interval from a shorter one.

pub mod alpaca;
pub mod asset;
pub mod awake;
mod basket;
pub mod binance;
pub mod bitfinex;
pub mod book;
pub mod builder;
pub mod bybit;
pub mod cache;
pub mod check;
pub mod coinbase;
pub mod creds;
pub mod demo;
pub mod earnings;
pub mod expr;
pub mod feeds;
pub mod footprint;
pub mod fundamentals;
#[cfg(test)]
mod fuzz;
pub mod gemini;
pub mod hub;
pub mod hyperliquid;
pub mod ibkr;
pub mod kraken;
mod limits;
mod lists;
mod night;
pub mod nyfed;
pub mod oanda;
pub mod oi;
pub mod okx;
pub mod overview;
mod pricefeed;
pub mod provider;
pub mod resample;
mod sane;
mod shared;
pub mod upstox;
pub mod yahoo;

pub use creds::Credentials;
pub use hub::{Event, Hub, Request, Status, Waker};
