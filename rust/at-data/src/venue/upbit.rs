//! Upbit's won market. Its bars only pass through to charts: minutes without a trade are left out, and the rule that fills them in (synth.py of the Python days) was not brought over.
use super::*;
use crate::calendar as cal;

pub struct Upbit;
pub static KRW: Upbit = Upbit;

const API: &str = "https://api.upbit.com/v1";

impl Market for Upbit {
    fn kind(&'static self) -> Kind { Kind::Exchange(self) }
    fn id(&self) -> Id { Id { venue: "UPBIT", market: "SPOT", before: "KRW-", after: "" } }
    fn more_chars(&self) -> &'static str { "" }
    fn folder(&self) -> (&'static str, &'static str) { ("upbit", "spot") }
    fn door(&self) -> &'static str { "upbit" }
    fn symbol(&self, base: &str) -> String { format!("KRW-{base}") }
    fn registry_name(&self, base: &str) -> String { format!("{base}/KRW") }
    fn calendar_id(&self) -> &'static str { "24x7" }
    fn bar_name(&self, tf: &str) -> Option<&'static str> {
        Some(match tf { "1m" => "minutes/1", "3m" => "minutes/3", "5m" => "minutes/5", "15m" => "minutes/15", "30m" => "minutes/30", "1h" => "minutes/60", "4h" => "minutes/240", "1d" => "days", "1w" => "weeks", "1M" => "months", _ => return None })
    }
    fn collects(&self) -> bool { false }
}

impl Exchange for Upbit {
    fn chart_name(&self) -> &'static str { "upbit" }
    fn page(&self) -> i64 { 200 }
    fn bars_url(&self, base: &str, _tf: &str, _s: Span) -> Res<String> { Err(no_bars(base)) }
    fn chart_url(&self, base: &str, bar: &str, before: Option<i64>, n: i64) -> String {
        format!("{API}/candles/{bar}?market={}&count={n}{}", self.symbol(base), before.map_or(String::new(), |t| format!("&to={}Z", at_core::fill::py_naive_str(t * 1000)[..19].replace(' ', "T").replace(':', "%3A"))))
    }
    /// open_too is not used: only charts read this.
    fn read_bars(&self, v: &Value, _open_too: bool, now_ms: i64) -> Res<Vec<Row>> {
        rows(v, v, |x| row(iso_ms(x["candle_date_time_utc"].as_str()?)?, [&x["opening_price"], &x["high_price"], &x["low_price"], &x["trade_price"], &x["candle_acc_trade_volume"]], now_ms).map(Some))
    }
    fn answers_window_only(&self) -> bool { false }
    fn clock_of(&self) -> Place { Place::Upbit }
    fn clock(&self) -> Feed<Option<i64>> { None }
    fn prices(&self) -> Feed<Prices> { Some((format!("{API}/ticker/all?quote_currencies=KRW"), |v| prices(v, ["market", "trade_price", "trade_timestamp"]))) }
    /// Only the Korea premium engines look at it
    fn prices_on_request(&self) -> bool { true }
    fn day(&self, base: &str) -> Feed<Option<(f64, f64)>> { Some((format!("{API}/ticker?markets={}", self.symbol(base)), |v| moved(&v[0]["trade_price"], &v[0]["prev_closing_price"]))) }
    fn trades(&self, _base: &str, _n: i64) -> TradeFeed { None }
    fn listing(&self, _base: &str) -> Feed<Res<HashMap<String, f64>>> { None }
}

/// "2026-12-26T03:00:00" → ms
fn iso_ms(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();      // not a number = None → read_bars makes the whole answer an error
    Some(cal::day(n(0, 4)?, n(5, 7)?, n(8, 10)?) * cal::DAY_MS + (n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?) * 1000)
}
