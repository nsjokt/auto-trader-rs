//! Binance spot and perpetual.
use super::*;

pub struct Binance { perp: bool }
pub static PERP: Binance = Binance { perp: true };
pub static SPOT: Binance = Binance { perp: false };

const TFS: [&str; 15] = ["1m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "6h", "8h", "12h", "1d", "3d", "1w", "1M"];

impl Binance {
    fn api(&self) -> &'static str { if self.perp { "https://fapi.binance.com/fapi/v1" } else { "https://api.binance.com/api/v3" } }
}

impl Market for Binance {
    fn kind(&'static self) -> Kind { Kind::Exchange(self) }
    fn id(&self) -> Id { Id { venue: "BINANCE", market: if self.perp { "PERP" } else { "SPOT" }, before: "", after: "USDT" } }
    fn more_chars(&self) -> &'static str { "" }
    fn folder(&self) -> (&'static str, &'static str) { ("binance", if self.perp { "perp" } else { "spot" }) }
    /// Spot and futures have separate limits.
    fn door(&self) -> &'static str { if self.perp { "binance_perp" } else { "binance_spot" } }
    fn symbol(&self, base: &str) -> String { format!("{base}USDT") }
    fn registry_name(&self, base: &str) -> String { format!("{base}/USDT{}", if self.perp { ":USDT" } else { "" }) }
    fn calendar_id(&self) -> &'static str { "24x7" }
    fn bar_name(&self, tf: &str) -> Option<&'static str> { TFS.into_iter().find(|x| *x == tf) }
    fn collects(&self) -> bool { true }
}

impl Exchange for Binance {
    fn chart_name(&self) -> &'static str { if self.perp { "binance_perp" } else { "binance" } }
    fn page(&self) -> i64 { 1000 }
    fn bars_url(&self, base: &str, tf: &str, s: Span) -> Res<String> { Ok(format!("{}/klines?symbol={}&interval={tf}&startTime={}&limit={}", self.api(), self.symbol(base), s.since, s.n)) }
    fn chart_url(&self, base: &str, bar: &str, before: Option<i64>, n: i64) -> String {
        format!("{}/klines?symbol={}&interval={bar}{}&limit={n}", self.api(), self.symbol(base), before.map_or(String::new(), |t| format!("&endTime={}", t - 1)))
    }
    /// open_too is not used: the answer has no "finished" mark, so the collecting side tells by the closing time.
    fn read_bars(&self, v: &Value, _open_too: bool, now_ms: i64) -> Res<Vec<Row>> {
        // There must be 12 fields with the closing time after the opening time — an answer shifted by one field looks plausible enough to pass the gate.
        // Equal only without a trade: that is how Binance answers for 2017-09-06T16:00
        let whole = |x: &Value| x.as_array().is_some_and(|a| a.len() == 12) && (ms(&x[6]) > ms(&x[0]) || ms(&x[6]) == ms(&x[0]) && x[8] == 0);
        rows(v, v, |x| whole(x).then(|| row(ms(&x[0])?, [&x[1], &x[2], &x[3], &x[4], &x[5]], now_ms)).flatten().map(Some))
    }
    fn answers_window_only(&self) -> bool { false }
    fn clock_of(&self) -> Place { if self.perp { Place::BnPerp } else { Place::BnSpot } }
    fn clock(&self) -> Feed<Option<i64>> { Some((format!("{}/time", self.api()), read_clock)) }
    fn prices(&self) -> Feed<Prices> { Some((format!("{}/ticker/price", self.api()), |v| prices(v, ["symbol", "price", "time"]))) }
    fn prices_on_request(&self) -> bool { false }
    fn day(&self, base: &str) -> Feed<Option<(f64, f64)>> { Some((format!("{}/ticker/24hr?symbol={}", self.api(), self.symbol(base)), |v| Some((num(&v["lastPrice"])?, num(&v["priceChangePercent"])?)))) }
    fn trades(&self, base: &str, n: i64) -> TradeFeed {
        Some((format!("{}/trades?symbol={}&limit={n}", self.api(), self.symbol(base)), |v, _| v.as_array()?.iter().map(|x| Some((ms(&x["time"])?, num(&x["price"])?, num(&x["qty"])?, !x["isBuyerMaker"].as_bool()?))).collect()))      // lot: the quantity is already in coins
    }
    /// Perpetuals have no way to ask for one symbol only (all of it = 1.2 MB, weight 1).
    fn listing(&self, base: &str) -> Feed<Res<HashMap<String, f64>>> {
        let one = if self.perp { String::new() } else { format!("?symbol={}", self.symbol(base)) };
        Some((format!("{}/exchangeInfo{one}", self.api()), |v| Ok(listed(v, "symbols")?.iter().filter(|x| x["status"] == "TRADING").filter_map(|x| Some((x["symbol"].as_str()?.into(), 1.0))).collect())))
    }
}
