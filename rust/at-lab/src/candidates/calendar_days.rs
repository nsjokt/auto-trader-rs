//! Example: rules of the calendar, on coins and on the stocks of two countries. Turn of the month, winter, January, the day before a holiday, after the futures roll, expiries, New York hours, Chinese holidays.
//! A rule is a run of days that are held: in at the open of the first one, out at the open after the last one.
use super::{Candidate, Set};
use crate::data::Bars;
use crate::sim::{Rules, Signals, PLAIN};
use at_data::calendar::{day, iso, DAY_MS};
use at_data::venue::{us::NY, Place};

const OPEN: Rules = Rules { open_first: true, ..PLAIN };
const fn set(name: &'static str, rule: f64, market: f64, stop: f64) -> Set { Set { name, tf: "1d", p: [rule, market, stop, 0.0], rules: OPEN } }
pub static IT: Candidate = Candidate { id: "calendar_days", what: "days of the calendar, held whatever the price says", market: "", signal, sets: &[
    set("month_turn_short", 1.0, 1.0, 0.0), set("winter", 2.0, 1.0, 0.0), set("january", 3.0, 1.0, 0.0),
    set("month_turn_us", 4.0, 1.0, 0.07), set("month_turn_kr", 4.0, 2.0, 0.07), set("month_turn_coin", 5.0, 0.0, 0.0),
    set("bond_month_end", 6.0, 1.0, 0.03), set("before_holiday", 7.0, 1.0, 0.0), set("after_roll", 8.0, 1.0, 0.05), set("january_kr", 9.0, 2.0, 0.0),
    Set { name: "china_holiday", tf: "1d", p: [10.0, 0.0, 0.0, 0.0], rules: Rules { stop: 0.08, path: "1h", ..OPEN } },
    set("overlap_dip", 11.0, 1.0, 0.0), set("expiry_kr", 12.0, 2.0, 0.0), set("expiry_month_kr", 13.0, 2.0, 0.0),
    Set { name: "new_york_day", tf: "1h", p: [14.0, 1.0, 0.0, 0.0], rules: Rules { stop: 0.04, ..OPEN } },
] };

/// Public holidays of China, first and last day, as registered (2019 to 2026).
const CHINA: &str = "2019-02-04 2019-02-10|2019-04-05 2019-04-07|2019-05-01 2019-05-04|2019-06-07 2019-06-09|2019-09-13 2019-09-15|2019-10-01 2019-10-07|\
2020-01-24 2020-02-02|2020-04-04 2020-04-06|2020-05-01 2020-05-05|2020-06-25 2020-06-27|2020-10-01 2020-10-08|\
2021-02-11 2021-02-17|2021-04-03 2021-04-05|2021-05-01 2021-05-05|2021-06-12 2021-06-14|2021-09-19 2021-09-21|2021-10-01 2021-10-07|\
2022-01-31 2022-02-06|2022-04-03 2022-04-05|2022-04-30 2022-05-04|2022-06-03 2022-06-05|2022-09-10 2022-09-12|2022-10-01 2022-10-07|\
2023-01-21 2023-01-27|2023-04-29 2023-05-03|2023-06-22 2023-06-24|2023-09-29 2023-10-06|\
2024-02-10 2024-02-17|2024-04-04 2024-04-06|2024-05-01 2024-05-05|2024-06-08 2024-06-10|2024-09-15 2024-09-17|2024-10-01 2024-10-07|\
2025-01-28 2025-02-04|2025-04-04 2025-04-06|2025-05-01 2025-05-05|2025-05-31 2025-06-02|2025-10-01 2025-10-08|\
2026-02-15 2026-02-23|2026-04-04 2026-04-06|2026-05-01 2026-05-05|2026-06-19 2026-06-21|2026-09-25 2026-09-27|2026-10-01 2026-10-07";
fn ymd(s: &str) -> (i64, i64, i64) { let n = |r: std::ops::Range<usize>| s[r].parse().expect("a date"); (n(0..4), n(5..7), n(8..10)) }

/// A day the market is open: its date, which session of the month it is (from 1), and how many follow in the month.
pub(crate) struct Day { pub d: i64, pub y: i64, pub m: i64, pub dom: i64, pub nth: usize, pub left: usize }
/// The sessions of a market around the bars, known beforehand, and which of them each bar is (None = before the first year the closed days are known for).
pub(crate) struct Days { pub l: Vec<Day>, pub at: Vec<Option<usize>> }
impl Days {
    /// market: 0 = open every day, 1 = New York, 2 = Korea. An error when the bars are not those of this market.
    pub fn new(b: &Bars, market: f64) -> Result<Days, String> {
        let of = |t: f64| (t / 86400.0).floor() as i64;
        let (Some(a), Some(z)) = (b.t.first(), b.t.last()) else { return Err("no bars".into()) };
        let korea = Place::ALL.iter().filter_map(|p| p.stocks()).find(|s| s.currency() == "KRW").ok_or("no stock market in won")?.calendar();
        let open = |d: i64| match market as u8 { 0 => true, 1 => d >= day(2007, 1, 1) && NY.session(d).is_some(), _ => korea.session(d).is_some() };
        let mut l: Vec<Day> = (of(*a) - 40..of(*z) + 40).filter(|d| open(*d)).map(|d| { let (y, m, dom) = ymd(&iso(d)); Day { d, y, m, dom, nth: 1, left: 0 } }).collect();
        let same = |a: &Day, b: &Day| (a.y, a.m) == (b.y, b.m);
        for i in 1..l.len() { if same(&l[i], &l[i - 1]) { l[i].nth = l[i - 1].nth + 1 } }
        for i in (1..l.len()).rev() { if same(&l[i], &l[i - 1]) { l[i - 1].left = l[i].left + 1 } }
        let at: Vec<Option<usize>> = b.t.iter().map(|t| l.binary_search_by_key(&of(*t), |x| x.d).ok()).collect();
        let from = l.first().map_or(i64::MAX, |x| x.d);
        let odd = (1..at.len()).filter(|k| of(b.t[k - 1]) >= from && b.t[*k] != b.t[k - 1] && at[k - 1].is_none_or(|p| at[*k] != Some(p + 1))).count();
        if odd > 3 + at.len() / 50 {      // a few at once are a storm or a typhoon, and the first bars must not be refused for what all bars are allowed
            return Err(format!("{odd} of {} days do not follow the calendar of this rule's market", at.len())) }
        Ok(Days { l, at })
    }
}
fn dow(d: i64) -> i64 { (d + 3).rem_euclid(7) }                                    // Monday = 0
/// The n-th weekday w of a month.
fn weekday(y: i64, m: i64, w: i64, n: i64) -> i64 { let a = day(y, m, 1); a + (w - dow(a)).rem_euclid(7) + 7 * (n - 1) }

/// Is session i of the calendar one of the held days?
fn held(rule: u8, l: &[Day], i: usize, china: &[(i64, i64)]) -> bool {
    let x = &l[i];
    match rule {
        1 => x.left == 0 || x.nth <= 3,
        2 => x.m >= 11 || x.m <= 4,
        3 => x.m == 1,
        4 => x.left <= 3 || x.nth <= 3,
        5 => x.dom >= 28 || x.dom <= 3,
        6 => x.left <= 2,
        7 => l.get(i + 1).is_some_and(|n| (x.d + 1..n.d).filter(|d| dow(*d) < 5).count() == 1),       // two closed in a row = a storm, which nobody knew the day before
        8 => (10..=14).contains(&x.nth),
        9 => x.m == 1 && x.nth <= 10,
        _ => china.iter().any(|h| (h.0 - 1..=h.1).contains(&x.d)),
    }
}

/// p = [number of the rule, market, out at the next open after a close this far below the entry, -].
fn signal(b: &Bars, p: &[f64; 4]) -> Signals {
    let (n, rule) = (b.t.len(), p[0] as u8);
    let mut s = Signals { dir: vec![0; n], exit: vec![false; n], ..Default::default() };
    if rule == 14 { new_york(b, &mut s); return s }
    let days = match Days::new(b, p[1]) { Ok(d) => d, Err(e) => return Signals { stop: e, ..s } };
    let china: Vec<(i64, i64)> = CHINA.split('|').map(|h| { let d = |s: &str| { let (y, m, d) = ymd(s); day(y, m, d) }; (d(&h[..10]), d(&h[11..])) }).collect();
    let mut entry = f64::NAN;
    for k in 0..n {
        let Some(i) = days.at[k].filter(|i| i + 1 < days.l.len()) else { continue };
        let (l, x) = (&days.l, &days.l[i]);
        // the last session on or before a date, in the month of that date
        let on = |f: i64| x.d <= f && f < l[i + 1].d && ymd(&iso(f)).1 == x.m;
        if rule > 10 {
            s.exit[k] = k > 0 && s.dir[k - 1] != 0;
            s.dir[k] = match rule {
                11 => i8::from((x.m % 3 == 0 && on(weekday(x.y, x.m, 4, 3)) || x.m == 6 && x.left == 0 && on(weekday(x.y, 7, 4, 1) - 7)) && b.c[k] / b.o[k] - 1.0 < -spread(b, k)),
                _ if k > 0 && (x.m % 3 == 0) == (rule == 12) && on(weekday(x.y, x.m, 3, 2)) => if b.c[k] > b.c[k - 1] { -1 } else { i8::from(b.c[k] < b.c[k - 1]) },
                _ => 0,
            };
            continue;
        }
        let (now, next) = (held(rule, l, i, &china), held(rule, l, i + 1, &china));
        if k > 0 && s.dir[k - 1] != 0 { entry = b.o[k] }
        s.exit[k] = now && (!next || p[2] > 0.0 && b.c[k] / entry - 1.0 <= -p[2]);
        s.dir[k] = i8::from(!now && next);
    }
    s
}
/// Spread of the twenty daily changes before bar k (no number while there are not that many).
fn spread(b: &Bars, k: usize) -> f64 {
    if k < 21 { return f64::NAN }
    let r: Vec<f64> = b.c[k - 21..k].windows(2).map(|w| w[1] / w[0] - 1.0).collect();
    let m = r.iter().sum::<f64>() / 20.0;
    (r.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / 19.0).sqrt()
}
/// From 9:00 to 16:00 in New York on days its exchange is open (also on days it closes early).
fn new_york(b: &Bars, s: &mut Signals) {
    let (mut last, mut nine) = (i64::MIN, None);
    for k in 0..b.t.len() {
        let end = ((b.t[k] + b.tf) * 1000.0) as i64;
        let d = NY.day_of(end);
        if d != last { (last, nine) = (d, NY.session(d).filter(|_| d >= day(2007, 1, 1)).map(|x| x.0 - DAY_MS / 48)) }      // once a day: the calendar takes longer than the rest
        s.dir[k] = i8::from(nine == Some(end));
        s.exit[k] = nine.is_none_or(|t| end < t || end >= t + 7 * DAY_MS / 24);
    }
}
