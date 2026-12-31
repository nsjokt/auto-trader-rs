//! The US calendar — the answers = the yearly holiday and early-close notices of the New York Stock Exchange (2015–2027) and its extra-closure notices (2018-12-05, 2025-01-09).
use at_data::venue::us::*;

fn utc(y: i64, m: i64, d: i64, h: i64, mi: i64) -> i64 { day(y, m, d) * DAY_MS + h * 3_600_000 + mi * 60_000 }

/// Every weekday it was closed. When 1/1 is a Saturday (2022, 2028) the Friday before is not a holiday; Juneteenth starts in 2022.
const CLOSED: [(i64, &str); 13] = [
    (2015, "01-01 01-19 02-16 04-03 05-25 07-03 09-07 11-26 12-25"),
    (2016, "01-01 01-18 02-15 03-25 05-30 07-04 09-05 11-24 12-26"),
    (2017, "01-02 01-16 02-20 04-14 05-29 07-04 09-04 11-23 12-25"),
    (2018, "01-01 01-15 02-19 03-30 05-28 07-04 09-03 11-22 12-05 12-25"),
    (2019, "01-01 01-21 02-18 04-19 05-27 07-04 09-02 11-28 12-25"),
    (2020, "01-01 01-20 02-17 04-10 05-25 07-03 09-07 11-26 12-25"),
    (2021, "01-01 01-18 02-15 04-02 05-31 07-05 09-06 11-25 12-24"),
    (2022, "01-17 02-21 04-15 05-30 06-20 07-04 09-05 11-24 12-26"),
    (2023, "01-02 01-16 02-20 04-07 05-29 06-19 07-04 09-04 11-23 12-25"),
    (2024, "01-01 01-15 02-19 03-29 05-27 06-19 07-04 09-02 11-28 12-25"),
    (2025, "01-01 01-09 01-20 02-17 04-18 05-26 06-19 07-04 09-01 11-27 12-25"),
    (2026, "01-01 01-19 02-16 04-03 05-25 06-19 07-03 09-07 11-26 12-25"),
    (2027, "01-01 01-18 02-15 03-26 05-31 06-18 07-05 09-06 11-25 12-24"),
];
const EARLY: &str = "2015-11-27 2015-12-24 2016-11-25 2017-07-03 2017-11-24 2018-07-03 2018-11-23 2018-12-24 2019-07-03 2019-11-29 2019-12-24 2020-11-27 2020-12-24 2021-11-26 2022-11-25 2023-07-03 2023-11-24 2024-07-03 2024-11-29 2024-12-24 2025-07-03 2025-11-28 2025-12-24 2026-11-27 2026-12-24 2027-11-26";

#[test]
fn holidays_and_early_closes_match_the_exchange_notices() {
    for (y, want) in CLOSED {
        let got: Vec<String> = (day(y, 1, 1)..day(y + 1, 1, 1)).filter(|d| (d + 3) % 7 < 5 && !is_trading_day(*d)).map(|d| iso(d)[5..].to_string()).collect();
        assert_eq!(got.join(" "), want, "{y}");
    }
    let got: Vec<String> = (day(2015, 1, 1)..day(2028, 1, 1)).filter(|d| session(*d).is_some_and(|(o, c)| c - o != 13 * 1_800_000)).map(iso).collect();
    assert_eq!(got.join(" "), EARLY);
    assert!(is_trading_day(day(2027, 12, 31)));                   // 2028-01-01 = Saturday
    assert!(!is_trading_day(day(2026, 12, 26)));                  // Saturday
}

#[test]
fn session_times_follow_new_york_daylight_saving() {
    assert_eq!(session(day(2026, 3, 6)), Some((utc(2026, 3, 6, 14, 30), utc(2026, 3, 6, 21, 0))));       // winter (Fri)
    assert_eq!(session(day(2026, 3, 9)), Some((utc(2026, 3, 9, 13, 30), utc(2026, 3, 9, 20, 0))));       // summer time from 3/8
    assert_eq!(session(day(2026, 10, 30)), Some((utc(2026, 10, 30, 13, 30), utc(2026, 10, 30, 20, 0))));
    assert_eq!(session(day(2026, 11, 2)), Some((utc(2026, 11, 2, 14, 30), utc(2026, 11, 2, 21, 0))));    // winter time from 11/1
    assert_eq!(session(day(2026, 12, 24)), Some((utc(2026, 12, 24, 14, 30), utc(2026, 12, 24, 18, 0))));
    assert_eq!(session(day(2026, 12, 25)), None);
    // The moments of change: 2026-03-08 07:00 UTC (02:00 winter time) · 2026-11-01 06:00 UTC (02:00 summer time)
    let mid = |d: i64| (utc(2026, d / 100, d % 100, 4, 30), day(2026, d / 100, d % 100));
    assert_eq!(ny_day(mid(308).0), mid(308).1 - 1);                // 23:30 winter time
    assert_eq!(ny_day(mid(309).0), mid(309).1);                    // 00:30 summer time
    assert_eq!(ny_day(mid(1101).0), mid(1101).1);
    assert_eq!(ny_day(mid(1102).0), mid(1102).1 - 1);
}

#[test]
fn questions_about_now() {
    let (o, c) = session(day(2026, 12, 23)).unwrap();
    assert!(!NY.is_open(o - 1) && NY.is_open(o) && NY.is_open(c - 1) && !NY.is_open(c));
    assert_eq!(NY.next_open(o), session(day(2026, 12, 24)).unwrap().0);
    assert_eq!(NY.next_open(o - 1), o);
    assert_eq!(NY.next_open(utc(2026, 12, 24, 19, 0)), utc(2026, 12, 28, 14, 30));                          // skips Christmas and the weekend
    assert_eq!(last_done(c + CLOSE_DELAY_MS), day(2026, 12, 23));
    assert_eq!(last_done(c + CLOSE_DELAY_MS - 1), day(2026, 12, 22));                                    // not yet during the 30 minutes after the close
    assert_eq!(last_done(utc(2026, 12, 27, 0, 0)), day(2026, 12, 24));
    assert_eq!(NY.opens(o, utc(2026, 12, 28, 14, 30)), [o, utc(2026, 12, 24, 14, 30), utc(2026, 12, 28, 14, 30)]);
    assert!(NY.opens(o + 1, o + 2).is_empty());
}

/// For a one-time comparison (normally not run): writes `date open close` per day to the file AT_OUT (0 0 on closed days).
#[test]
#[ignore]
fn dump() {
    let s: String = (day(2007, 1, 1)..day(2028, 1, 1)).map(|d| { let (o, c) = session(d).unwrap_or((0, 0)); format!("{} {o} {c}\n", iso(d)) }).collect();
    std::fs::write(std::env::var("AT_OUT").unwrap(), s).unwrap();
}
