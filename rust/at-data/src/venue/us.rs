//! 미국 주식(야후 일봉)과 뉴욕 달력 — 서머타임·휴장·조기 마감을 규칙으로 계산한다. 2007년부터 맞다. 날 = 1970-01-01 부터 센 뉴욕 날짜, 시각 = UTC ms.
use super::*;
use crate::{calendar::{dow, on_or_after, ymd}, source::yahoo::Yahoo};
pub use crate::calendar::{day, iso, DAY_MS};

pub struct UsStocks;
pub static US: UsStocks = UsStocks;

impl Market for UsStocks {
    fn kind(&'static self) -> Kind { Kind::Stocks(self) }
    fn id(&self) -> Id { Id { venue: "US", market: "EQ", before: "", after: "" } }
    fn more_chars(&self) -> &'static str { "-" }
    fn folder(&self) -> (&'static str, &'static str) { ("us", "equity") }
    fn door(&self) -> &'static str { "yahoo" }
    fn symbol(&self, base: &str) -> String { base.into() }
    fn registry_name(&self, base: &str) -> String { base.into() }
    fn calendar_id(&self) -> &'static str { "XNYS" }
    fn bar_name(&self, tf: &str) -> Option<&'static str> { (tf == "1d").then_some("1d") }
    fn collects(&self) -> bool { true }
}
impl Stocks for UsStocks {
    fn calendar(&self) -> &'static dyn Calendar { NY }
    fn country(&self) -> &'static str { "US" }
    fn currency(&self) -> &'static str { "USD" }
    fn zone(&self) -> &'static str { "America/New_York" }
    /// 야후 반영이 늦다
    fn late_ms(&self) -> i64 { 6 * H }
    fn source(&self) -> &'static dyn Source { &Yahoo }
    fn second_source(&self) -> Option<Second> { None }
}

struct NewYork;
pub const NY: &dyn Calendar = &NewYork;
impl Calendar for NewYork {
    fn day_of(&self, ms: i64) -> i64 { ny_day(ms) }
    fn session(&self, d: i64) -> Option<(i64, i64)> { session(d) }
    fn final_after(&self) -> i64 { CLOSE_DELAY_MS }
    fn known_to(&self) -> Option<i64> { None }
}
/// 일봉이 확정된(마감 + 30분이 지난) 가장 최근 거래일.
pub fn last_done(ms: i64) -> i64 { NY.last_done(ms) }

const H: i64 = 3_600_000;
/// 일봉이 확정되는 때 = 정규장 마감 + 30분(core/marketdata/equity.py·core/exec/calendar.py 와 같은 값).
pub const CLOSE_DELAY_MS: i64 = H / 2;
/// 규칙으로 나오지 않는 임시 휴장(대통령 국장·태풍) — 거래소가 새로 공지하면 여기에 더한다.
const CLOSED: [(i64, i64, i64); 5] = [(2007, 1, 2), (2012, 10, 29), (2012, 10, 30), (2018, 12, 5), (2025, 1, 9)];

/// 부활절 이틀 전(그레고리력 계산식 — Meeus/Jones/Butcher)
fn good_friday(y: i64) -> i64 {
    let (a, b, c) = (y % 19, y / 100, y % 100);
    let h = (19 * a + b - b / 4 - (b - (b + 8) / 25 + 1) / 3 + 15) % 30;
    let l = (32 + 2 * (b % 4) + 2 * (c / 4) - h - c % 4) % 7;
    let k = h + l - 7 * ((a + 11 * h + 22 * l) / 451) + 114;
    day(y, k / 31, k % 31 + 1) - 2
}
fn thanksgiving(y: i64) -> i64 { on_or_after(day(y, 11, 1), 3) + 21 }

fn holiday(d: i64) -> bool {
    let (y, m, _) = ymd(d);
    let near = |x: i64| x + match dow(x) { 5 => -1, 6 => 1, _ => 0 };      // 토 → 금, 일 → 월
    match m {
        1 => { let n = day(y, 1, 1); d == n + (dow(n) == 6) as i64 || d == on_or_after(n, 0) + 14 }      // 1/1 이 토요일이면 앞 금요일을 쉬지 않는다(거래소 규칙 7.2)
        2 => d == on_or_after(day(y, 2, 1), 0) + 14,
        3 | 4 => d == good_friday(y),
        5 => d == on_or_after(day(y, 5, 25), 0),
        6 => y >= 2022 && d == near(day(y, 6, 19)),
        7 => d == near(day(y, 7, 4)),
        9 => d == on_or_after(day(y, 9, 1), 0),
        11 => d == thanksgiving(y),
        12 => d == near(day(y, 12, 25)),
        _ => false,
    }
}

pub fn is_trading_day(d: i64) -> bool { dow(d) < 5 && !holiday(d) && !CLOSED.contains(&ymd(d)) }

/// 13:00 마감: 추수감사절 다음 날 · 12/24 · 7/3(7/4 가 평일에 쉬는 해 = 월~목).
fn early_close(d: i64) -> bool {
    let (y, m, dd) = ymd(d);
    d == thanksgiving(y) + 1 || (m, dd) == (12, 24) || (m, dd) == (7, 3) && dow(d) < 4
}

/// 뉴욕이 UTC 보다 늦은 시간. 서머타임 = 3월 둘째 일요일 02:00(07:00 UTC) ~ 11월 첫 일요일 02:00(06:00 UTC).
fn behind(ms: i64) -> i64 {
    let y = ymd(ms.div_euclid(DAY_MS)).0;
    let (a, b) = (on_or_after(day(y, 3, 1), 6) + 7, on_or_after(day(y, 11, 1), 6));
    if (a * DAY_MS + 7 * H..b * DAY_MS + 6 * H).contains(&ms) { 4 * H } else { 5 * H }
}
pub fn ny_day(ms: i64) -> i64 { (ms - behind(ms)).div_euclid(DAY_MS) }

/// 그 날 정규장 (개장, 마감). 쉬는 날 = None.
pub fn session(d: i64) -> Option<(i64, i64)> {
    let z = d * DAY_MS + behind(d * DAY_MS + 12 * H);
    is_trading_day(d).then(|| (z + 19 * H / 2, z + if early_close(d) { 13 * H } else { 16 * H }))
}
