//! Naver: the minute bars of a Korean stock, asked for the one minute the session closes in. Not its daily bar: since 2026-03-27 that holds the evening trading of another exchange, and so do the minutes after the close.
//! Measured 2026-12-30: the minutes of the day before are served, those of 13 days before are an empty list with HTTP 200.
use super::*;
use at_core::fill::py_naive_str;

pub struct NaverMinutes;
/// YYYYMMDDHHMM in Seoul.
fn minute(ms: i64) -> String { py_naive_str((ms + 9 * 3_600_000) * 1000)[..16].chars().filter(char::is_ascii_digit).collect() }

impl Closes for NaverMinutes {
    fn name(&self) -> &'static str { "naver_minute" }
    fn url(&self, base: &str, close: i64) -> String { let t = minute(close); format!("https://api.stock.naver.com/chart/domestic/item/{base}/minute?startDateTime={t}&endDateTime={t}") }
    fn read(&self, v: &Value, close: i64) -> Res<f64> {
        let (l, at) = (v.as_array().ok_or("an answer of unknown shape")?, format!("{}00", minute(close)));
        match l.iter().filter(|x| x["localDateTime"] == at.as_str()).collect::<Vec<_>>()[..] {
            [x] => x["currentPrice"].as_f64().filter(|p| *p > 0.0).ok_or_else(|| format!("odd closing price {}", x["currentPrice"])),
            [] if l.is_empty() => Err("empty answer (a past day may already be deleted)".into()),
            [] => Err(format!("the answer has no value for the close {at} ({} lines, {} ~ {})", l.len(), l[0]["localDateTime"], l[l.len() - 1]["localDateTime"])),
            _ => Err(format!("more than one value for the close {at}")),
        }
    }
}
