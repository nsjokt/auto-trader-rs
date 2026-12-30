//! 바이낸스 현물·무기한.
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
    /// 현물과 선물의 한도가 따로다.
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
    /// open_too 는 쓰지 않는다: 답에 끝났다는 표시가 없어, 모으는 쪽이 닫는 시각으로 가른다.
    fn read_bars(&self, v: &Value, _open_too: bool, now_ms: i64) -> Res<Vec<Row>> {
        // 12칸이고 닫는 시각이 여는 시각 뒤여야 한다 — 칸이 하나 밀린 답은 값이 그럴듯해서 관문을 지나간다
        rows(v, v, |x| (x.as_array().is_some_and(|a| a.len() == 12) && ms(&x[6]) > ms(&x[0])).then(|| row(ms(&x[0])?, [&x[1], &x[2], &x[3], &x[4], &x[5]], now_ms)).flatten().map(Some))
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
    /// 무기한은 한 종목만 묻는 길이 없다(전체 1.2MB, 무게 1).
    fn listing(&self, base: &str) -> Feed<Res<HashMap<String, f64>>> {
        let one = if self.perp { String::new() } else { format!("?symbol={}", self.symbol(base)) };
        Some((format!("{}/exchangeInfo{one}", self.api()), |v| Ok(listed(v, "symbols")?.iter().filter(|x| x["status"] == "TRADING").filter_map(|x| Some((x["symbol"].as_str()?.into(), 1.0))).collect())))
    }
}
