//! The strategy table — order, name and chart form on the screens. Symbols come from the config (config.yaml), whether it runs from the roster the bot writes.
use at_runtime::data::Res;
use serde_json::Value;
use std::sync::LazyLock;

pub struct Plan { pub id: &'static str, pub label: &'static str, pub preset: &'static str, pub interval: &'static str, pub venue: &'static str, pub coins: &'static [&'static str] }
/// First part of the engine name = id. No symbols = the ones traded lately. Built from the engine registration table (strategies with a screen plan, in engine order).
pub static PLANS: LazyLock<Vec<Plan>> = LazyLock::new(|| {
    at_engines::registry::strategies().iter().filter_map(|s| s.screen.as_ref().map(|c| Plan { id: s.decl.id, label: s.decl.label, preset: c.preset, interval: c.interval, venue: c.venue, coins: c.coins })).collect()
});

/// The longest id wins (an id can be the start of another).
pub fn of(engine: &str) -> Option<&'static Plan> { PLANS.iter().filter(|p| engine.starts_with(p.id)).max_by_key(|p| p.id.len()) }
impl Plan {
    /// A strategy that buys the price difference of two markets — its profit is not measured on one side's price.
    pub fn hedge(&self) -> bool { self.venue.is_empty() }
    /// An empty list for a strategy without fixed symbols.
    pub fn coins(&self, cfg: &Value) -> Res<Vec<String>> { if self.coins.is_empty() { Ok(vec![]) } else { list(cfg, self.coins) } }
}
/// Symbols listed in the config, in capitals. Strategy not in the config at all = an empty list; there but the list unreadable = an error.
pub fn list(cfg: &Value, path: &[&str]) -> Res<Vec<String>> {
    if path[..path.len() - 1].iter().fold(cfg, |v, k| &v[k]).is_null() { return Ok(vec![]) }
    path.iter().fold(cfg, |v, k| &v[k]).as_array().and_then(|l| l.iter().map(|c| c.as_str().map(str::to_uppercase)).collect()).ok_or_else(|| format!("{} of config.yaml is not a list of symbols", path.join(".")))
}

fn is_tf(t: &str) -> bool { t.len() > 1 && t.ends_with(['m', 'h', 'd']) && t[..t.len() - 1].bytes().all(|b| b.is_ascii_digit()) }
/// The bar interval in the engine name.
pub fn tf(engine: &str) -> &str { engine.split('_').find(|t| is_tf(t)).unwrap_or("1d") }
/// The exchange in the engine name. For a strategy on two exchanges the futures side.
pub fn venue(engine: &str) -> &str { engine.split('_').find_map(|t| match t { "upbit-binance" => Some("binance"), "okx" | "bybit" | "binance" | "upbit" => Some(t), _ => None }).unwrap_or("binance") }
