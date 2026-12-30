//! Who gives the prices of stocks (M108.5): one file per provider in source/, chosen by a market (`Stocks::source`, `Stocks::second_source`). A provider can serve several countries. Nothing is sent from here (door.rs), and the rest of the code names no provider (tests/markets.rs).
use crate::{equity::Daily, venue::Stocks};
use at_runtime::data::Res;
use serde_json::Value;

pub mod naver;
pub mod yahoo;

/// Gives all daily bars of a symbol in one answer.
pub trait Source: Sync {
    /// What the store writes beside a bar that came from here.
    fn mark(&self) -> &'static str;
    /// sym = `Market::symbol`.
    fn url(&self, sym: &str, now_ms: i64) -> Res<String>;
    fn read(&self, s: &dyn Stocks, base: &str, v: &Value) -> Res<Daily>;
}

/// Gives the close of one regular session, as traded that day. close = the instant that session closes (UTC ms).
pub trait Closes: Sync {
    /// Its name in messages and at the door. Its own there: a refusal of the check must not make anything else wait.
    fn name(&self) -> &'static str;
    fn url(&self, base: &str, close: i64) -> String;
    /// An answer without that very price is an error, never a price near it.
    fn read(&self, v: &Value, close: i64) -> Res<f64>;
}

/// within = the largest difference that still is the same price, in the currency of the market that names it. It stands here because a market without a second source has nothing to say about it, and one with a second source cannot leave it out.
pub struct Second { pub by: &'static dyn Closes, pub within: f64 }
