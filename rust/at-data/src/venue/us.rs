//! US stocks (daily bars from Yahoo) and the New York calendar — daylight saving, holidays and early closes are computed from rules. Right from 2007 on. Day = New York date counted from 1970-01-01, time = UTC ms.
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
    /// Yahoo is slow to show a new day
    fn late_ms(&self) -> i64 { 6 * H }
    fn source(&self) -> &'static dyn Source { &Yahoo }
    fn second_source(&self) -> Option<Second> { None }
    /// The fee of the SEC, about 0.003%, is far below the assumed broker fee.
    fn sale_tax(&self) -> f64 { 0.0 }
}

struct NewYork;
pub const NY: &dyn Calendar = &NewYork;
impl Calendar for NewYork {
    fn day_of(&self, ms: i64) -> i64 { ny_day(ms) }
    fn session(&self, d: i64) -> Option<(i64, i64)> { session(d) }
    fn final_after(&self) -> i64 { CLOSE_DELAY_MS }
    fn known_to(&self) -> Option<i64> { None }
}
/// The latest trading day whose daily bar is final (30 minutes past the close).
pub fn last_done(ms: i64) -> i64 { NY.last_done(ms) }

const H: i64 = 3_600_000;
/// When a daily bar is final = close of the regular session + 30 minutes.
pub const CLOSE_DELAY_MS: i64 = H / 2;
/// Extra closures no rule gives (state funerals, hurricanes) — add here when the exchange announces a new one.
const CLOSED: [(i64, i64, i64); 5] = [(2007, 1, 2), (2012, 10, 29), (2012, 10, 30), (2018, 12, 5), (2025, 1, 9)];

/// Two days before Easter (Gregorian formula — Meeus/Jones/Butcher)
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
    let near = |x: i64| x + match dow(x) { 5 => -1, 6 => 1, _ => 0 };      // Sat → Fri, Sun → Mon
    match m {
        1 => { let n = day(y, 1, 1); d == n + (dow(n) == 6) as i64 || d == on_or_after(n, 0) + 14 }      // when 1/1 is a Saturday the Friday before is not a holiday (exchange rule 7.2)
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

/// Close at 13:00: the day after Thanksgiving · 12/24 · 7/3 (in years when 7/4 is a weekday holiday = Mon–Thu).
fn early_close(d: i64) -> bool {
    let (y, m, dd) = ymd(d);
    d == thanksgiving(y) + 1 || (m, dd) == (12, 24) || (m, dd) == (7, 3) && dow(d) < 4
}

/// Hours New York is behind UTC. Daylight saving = second Sunday of March 02:00 (07:00 UTC) ~ first Sunday of November 02:00 (06:00 UTC).
fn behind(ms: i64) -> i64 {
    let y = ymd(ms.div_euclid(DAY_MS)).0;
    let (a, b) = (on_or_after(day(y, 3, 1), 6) + 7, on_or_after(day(y, 11, 1), 6));
    if (a * DAY_MS + 7 * H..b * DAY_MS + 6 * H).contains(&ms) { 4 * H } else { 5 * H }
}
pub fn ny_day(ms: i64) -> i64 { (ms - behind(ms)).div_euclid(DAY_MS) }

/// The regular session of that day (open, close). A closed day = None.
pub fn session(d: i64) -> Option<(i64, i64)> {
    let z = d * DAY_MS + behind(d * DAY_MS + 12 * H);
    is_trading_day(d).then(|| (z + 19 * H / 2, z + if early_close(d) { 13 * H } else { 16 * H }))
}
