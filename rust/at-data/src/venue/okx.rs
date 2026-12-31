//! OKX spot and perpetual. Errors come as 200 too, with the reason in `code`.
use super::*;

pub struct Okx { perp: bool }
pub static PERP: Okx = Okx { perp: true };
pub static SPOT: Okx = Okx { perp: false };

const API: &str = "https://www.okx.com/api/v5";

impl Market for Okx {
    fn kind(&'static self) -> Kind { Kind::Exchange(self) }
    fn id(&self) -> Id { Id { venue: "OKX", market: if self.perp { "PERP" } else { "SPOT" }, before: "", after: "USDT" } }
    fn more_chars(&self) -> &'static str { "" }
    fn folder(&self) -> (&'static str, &'static str) { ("okx", if self.perp { "perp" } else { "spot" }) }
    fn door(&self) -> &'static str { "okx" }
    fn symbol(&self, base: &str) -> String { format!("{base}-USDT{}", if self.perp { "-SWAP" } else { "" }) }
    fn registry_name(&self, base: &str) -> String { format!("{base}/USDT{}", if self.perp { ":USDT" } else { "" }) }
    fn calendar_id(&self) -> &'static str { "24x7" }
    /// From daily up, the bars that open at UTC midnight (plain 1D opens at Hong Kong midnight).
    fn bar_name(&self, tf: &str) -> Option<&'static str> {
        Some(match tf { "1m" => "1m", "3m" => "3m", "5m" => "5m", "15m" => "15m", "30m" => "30m", "1h" => "1H", "2h" => "2H", "4h" => "4H", "6h" => "6Hutc", "12h" => "12Hutc", "1d" => "1Dutc", "1w" => "1Wutc", "1M" => "1Mutc", _ => return None })
    }
    fn collects(&self) -> bool { true }
}

impl Exchange for Okx {
    fn chart_name(&self) -> &'static str { if self.perp { "okx_perp" } else { "okx" } }
    fn page(&self) -> i64 { 300 }
    fn bars_url(&self, base: &str, tf: &str, s: Span) -> Res<String> {
        let bar = self.bar_name(tf).ok_or_else(|| no_tf(self.door(), tf))?;
        let path = if s.left <= 1000 { "candles" } else { "history-candles" };      // candles goes back only 1,440 bars
        Ok(format!("{API}/market/{path}?instId={}&bar={bar}&before={}&after={}&limit={}", self.symbol(base), s.since - 1, s.since + s.n * s.step, s.n))
    }
    fn chart_url(&self, base: &str, bar: &str, before: Option<i64>, n: i64) -> String {
        format!("{API}/market/{}?instId={}&bar={bar}{}&limit={n}", if before.is_some() { "history-candles" } else { "candles" }, self.symbol(base), before.map_or(String::new(), |t| format!("&after={t}")))
    }
    /// Volume is in coins: for perpetuals volCcy, not the number of contracts (vol); for spot vol is already coins (its volCcy is dollars).
    fn read_bars(&self, v: &Value, open_too: bool, now_ms: i64) -> Res<Vec<Row>> {
        let vol = if self.perp { 6 } else { 5 };
        rows(v, if v["code"] == "0" { &v["data"] } else { &Value::Null }, |x| {
            if !x.as_array().is_some_and(|a| a.len() == 9) || !(x[8] == "0" || x[8] == "1") { return None }
            if x[8] == "0" && !open_too { return Some(None) }                  // a bar the exchange has not confirmed yet
            row(ms(&x[0])?, [&x[1], &x[2], &x[3], &x[4], &x[vol]], now_ms).map(Some)
        })
    }
    fn answers_window_only(&self) -> bool { true }
    fn clock_of(&self) -> Place { Place::OkxPerp }
    fn clock(&self) -> Feed<Option<i64>> { Some((format!("{API}/public/time"), read_clock)) }
    fn prices(&self) -> Feed<Prices> { if self.perp { Some((format!("{API}/market/tickers?instType=SWAP"), |v| prices(&v["data"], ["instId", "last", "ts"]))) } else { None } }
    fn prices_on_request(&self) -> bool { false }
    fn day(&self, base: &str) -> Feed<Option<(f64, f64)>> { Some((format!("{API}/market/ticker?instId={}", self.symbol(base)), |v| moved(&v["data"][0]["last"], &v["data"][0]["open24h"]))) }
    /// Quantities of perpetuals come in contracts (lot).
    fn trades(&self, base: &str, n: i64) -> TradeFeed {
        Some((format!("{API}/market/trades?instId={}&limit={n}", self.symbol(base)), |v, lot| {
            let mut out = v["data"].as_array()?.iter().map(|x| Some((ms(&x["ts"])?, num(&x["px"])?, num(&x["sz"])? * lot, x["side"] == "buy"))).collect::<Option<Vec<_>>>()?;
            out.reverse();
            Some(out)
        }))
    }
    fn listing(&self, base: &str) -> Feed<Res<HashMap<String, f64>>> {
        let url = |kind: &str| format!("{API}/public/instruments?instType={kind}&instId={}", self.symbol(base));
        Some(if self.perp { (url("SWAP"), |v| live(v, |x| num(&x["ctVal"]).filter(|c| *c > 0.0))) } else { (url("SPOT"), |v| live(v, |_| Some(1.0))) })
    }
}
fn live(v: &Value, lot: fn(&Value) -> Option<f64>) -> Res<HashMap<String, f64>> { Ok(listed(v, "data")?.iter().filter(|x| x["state"] == "live").filter_map(|x| Some((x["instId"].as_str()?.into(), lot(x)?))).collect()) }
