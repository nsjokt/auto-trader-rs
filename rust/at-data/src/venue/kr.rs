//! Korean stocks (Yahoo daily bars) and the calendar of the Korea Exchange. KOSPI only: a KOSDAQ code has another source symbol (.KQ), is not found under .KS and is refused.
//! Holidays follow the lunar calendar, elections and government decisions, so they are a table (how to extend it: docs/DEVELOPMENT.md). Outside the table there is no session: it never guesses "open".
use super::*;
use crate::{calendar::{day, dow, iso, ymd, DAY_MS}, source::{naver::NaverMinutes, yahoo::Yahoo}};

pub struct KrStocks;
pub static KR: KrStocks = KrStocks;

impl Market for KrStocks {
    fn kind(&'static self) -> Kind { Kind::Stocks(self) }
    fn id(&self) -> Id { Id { venue: "KR", market: "EQ", before: "", after: "" } }
    fn more_chars(&self) -> &'static str { "" }
    fn folder(&self) -> (&'static str, &'static str) { ("kr", "equity") }
    /// The same source as US stocks: one quota, one rest after a refusal.
    fn door(&self) -> &'static str { "yahoo" }
    fn symbol(&self, base: &str) -> String { format!("{base}.KS") }
    fn registry_name(&self, base: &str) -> String { self.symbol(base) }
    fn calendar_id(&self) -> &'static str { "XKRX" }
    fn bar_name(&self, tf: &str) -> Option<&'static str> { (tf == "1d").then_some("1d") }
    fn collects(&self) -> bool { true }
}
impl Stocks for KrStocks {
    fn calendar(&self) -> &'static dyn Calendar { &Krx }
    fn country(&self) -> &'static str { "Korea" }
    fn currency(&self) -> &'static str { "KRW" }
    fn zone(&self) -> &'static str { "Asia/Seoul" }
    fn late_ms(&self) -> i64 { 6 * H }
    fn source(&self) -> &'static dyn Source { &Yahoo }
    /// 1 won: before 2026-03-27 the two differed by at most that or by 100 and more (2,254 days of 005930).
    fn second_source(&self) -> Option<Second> { Some(Second { by: &NaverMinutes, within: 1.0 }) }
    /// Securities transaction tax with the rural special tax: 0.30% until 2019, 0.15 to 0.25% after that, 0.20% from 2026. shortcut: ETFs pay none but are charged too, tell them apart when an ETF is judged close to the line.
    fn sale_tax(&self) -> f64 { 0.003 }
}

const H: i64 = 3_600_000;
/// Measured on 2026-12-30: the source shows the closing price 20 to 25 minutes after the close and the four prices stay; the volume still grows (by 0.6% in the hour after this).
const FINAL_AFTER_MS: i64 = H;

/// Weekdays without a session, year by year. The known range is from the first year to the last one.
/// 2010-2026 = weekdays without a trade in the recorded history of two symbols, corrected where the exchange is known to have been open or closed (tests/kr.rs lists each difference). 2027 = the government calendar plus the year-end day; the exchange's own list was not out yet.
const CLOSED: [(i64, &str); 18] = [
    (2010, "01-01 02-15 03-01 05-05 05-21 06-02 09-21 09-22 09-23 12-31"),
    (2011, "02-02 02-03 02-04 03-01 05-05 05-10 06-06 08-15 09-12 09-13 10-03 12-30"),
    (2012, "01-23 01-24 03-01 04-11 05-01 05-28 06-06 08-15 10-01 10-03 12-19 12-25 12-31"),
    (2013, "01-01 02-11 03-01 05-01 05-17 06-06 08-15 09-18 09-19 09-20 10-03 10-09 12-25 12-31"),
    (2014, "01-01 01-30 01-31 05-01 05-05 05-06 06-04 06-06 08-15 09-08 09-09 09-10 10-03 10-09 12-25 12-31"),
    (2015, "01-01 02-18 02-19 02-20 05-01 05-05 05-25 08-14 09-28 09-29 10-09 12-25 12-31"),
    (2016, "01-01 02-08 02-09 02-10 03-01 04-13 05-05 05-06 06-06 08-15 09-14 09-15 09-16 10-03 12-30"),
    (2017, "01-27 01-30 03-01 05-01 05-03 05-05 05-09 06-06 08-15 10-02 10-03 10-04 10-05 10-06 10-09 12-25 12-29"),
    (2018, "01-01 02-15 02-16 03-01 05-01 05-07 05-22 06-06 06-13 08-15 09-24 09-25 09-26 10-03 10-09 12-25 12-31"),
    (2019, "01-01 02-04 02-05 02-06 03-01 05-01 05-06 06-06 08-15 09-12 09-13 10-03 10-09 12-25 12-31"),
    (2020, "01-01 01-24 01-27 04-15 04-30 05-01 05-05 08-17 09-30 10-01 10-02 10-09 12-25 12-31"),
    (2021, "01-01 02-11 02-12 03-01 05-05 05-19 08-16 09-20 09-21 09-22 10-04 10-11 12-31"),
    (2022, "01-31 02-01 02-02 03-01 03-09 05-05 06-01 06-06 08-15 09-09 09-12 10-03 10-10 12-30"),
    (2023, "01-23 01-24 03-01 05-01 05-05 05-29 06-06 08-15 09-28 09-29 10-02 10-03 10-09 12-25 12-29"),
    (2024, "01-01 02-09 02-12 03-01 04-10 05-01 05-06 05-15 06-06 08-15 09-16 09-17 09-18 10-01 10-03 10-09 12-25 12-31"),
    (2025, "01-01 01-27 01-28 01-29 01-30 03-03 05-01 05-05 05-06 06-03 06-06 08-15 10-03 10-06 10-07 10-08 10-09 12-25 12-31"),
    (2026, "01-01 02-16 02-17 02-18 03-02 05-01 05-05 05-25 06-03 07-17 08-17 09-24 09-25 10-05 10-09 12-25 12-31"),
    (2027, "01-01 02-08 02-09 03-01 05-03 05-05 05-13 07-19 08-16 09-14 09-15 09-16 10-04 10-11 12-27 12-31"),
];
/// College-exam days: open and close an hour late. 2017 has two: the exam was put off a week, the late session of the first day stayed. A day that is only expected belongs here too — taking it for a normal day would store an unfinished bar.
const EXAM: &str = "2010-11-18 2011-11-10 2012-11-08 2013-11-07 2014-11-13 2015-11-12 2016-11-17 2017-11-16 2017-11-23 2018-11-15 2019-11-14 2020-12-03 2021-11-18 2022-11-17 2023-11-16 2024-11-14 2025-11-13 2026-11-19 2027-11-18";

/// A year without a line in the table has no session.
fn open_on(d: i64) -> bool {
    let (y, s) = (ymd(d).0, iso(d));
    dow(d) < 5 && CLOSED.iter().any(|x| x.0 == y && !x.1.contains(&s[5..]))
}

struct Krx;
impl Calendar for Krx {
    fn day_of(&self, ms: i64) -> i64 { (ms + 9 * H).div_euclid(DAY_MS) }
    fn session(&self, d: i64) -> Option<(i64, i64)> {
        if !open_on(d) { return None }
        let (midnight, exam) = (d * DAY_MS - 9 * H, EXAM.contains(&iso(d)) as i64 * H);
        let first = !(day(ymd(d).0, 1, 1)..d).any(open_on);      // the first session of a year opens an hour late and closes as usual
        let close = if d < day(2016, 8, 1) { 15 * H } else { 31 * H / 2 };
        Some((midnight + 9 * H + exam.max(first as i64 * H), midnight + close + exam))
    }
    fn final_after(&self) -> i64 { FINAL_AFTER_MS }
    fn known_to(&self) -> Option<i64> { Some(day(CLOSED[CLOSED.len() - 1].0, 12, 31)) }
}
