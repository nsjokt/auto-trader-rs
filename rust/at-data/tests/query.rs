//! Query windows, holes, and adjustment for splits and dividends.
use at_data::query::*;
use at_data::store::Row;
use at_data::venue::us as cal;

const H: i64 = 3_600_000;
fn row(t: i64, close: f64) -> Row { Row { open_time: t, open: close, high: close, low: close, close, base_vol: 10.0, quote_vol: None, source: "rest".into(), ingested_at: t, gate_version: 1, flag: 0 } }
fn rows(ts: &[i64]) -> Vec<Row> { ts.iter().map(|t| row(t * H, 100.0)).collect() }
fn t(b: &Bars) -> Vec<i64> { b.rows.iter().map(|r| r.open_time / H).collect() }

#[test]
fn windows_count_missing_bars_and_report_them() {
    let mut d = rows(&[2, 3, 4, 7, 9]);                              // 5, 6 and 8 are missing
    (d[1].flag, d[4].flag) = (1, 8);
    let ask = |n, start: Option<i64>, end: Option<i64>, since: Option<i64>| bars(&d, H, None, Ask { n, start: start.map(|x| x * H), end: end.map(|x| x * H), since: since.map(|x| x * H) }, 11 * H);
    let all = ask(None, None, None, None);
    assert_eq!((t(&all), all.gaps.clone(), all.last_closed, all.lag_s, all.flags), (vec![2, 3, 4, 7, 9], vec![(5 * H, 6 * H), (8 * H, 8 * H)], Some(9 * H), Some(3600.0), 9));
    let b = ask(Some(4), None, None, None);                          // four slots, 6, 7, 8 and 9
    assert_eq!((t(&b), b.gaps, b.flags), (vec![7, 9], vec![(6 * H, 6 * H), (8 * H, 8 * H)], 8));
    assert_eq!(t(&ask(Some(1), None, None, None)), [9]);
    let b = ask(Some(100), None, None, None);                        // before the first bar is not a hole
    assert_eq!((b.rows.len(), b.gaps.len()), (5, 2));
    let b = ask(None, Some(3), Some(7), None);                       // [3, 7)
    assert_eq!((t(&b), b.gaps), (vec![3, 4], vec![(5 * H, 6 * H)]));
    assert_eq!(t(&ask(None, None, None, Some(4))), [7, 9]);
    assert_eq!(bars(&d, H, None, Ask { start: Some(3 * H + 1), ..Default::default() }, 0).rows[0].open_time, 4 * H);
    for b in [ask(None, Some(10), None, None), ask(None, None, None, Some(9)), ask(None, Some(1), Some(2), None)] { assert!(b.rows.is_empty() && b.gaps.is_empty(), "{b:?}") }
    assert_eq!(bars(&[], H, None, Ask::default(), 0), Bars::default());
}

#[test]
fn stock_gaps_follow_the_exchange_calendar() {
    let day = |m, d| cal::session(cal::day(2026, m, d)).unwrap().0;
    let d: Vec<Row> = [day(12, 21), day(12, 22), day(12, 24), day(12, 28)].map(|t| row(t, 100.0)).to_vec();      // the 23rd is missing. The 25th–27th are a holiday and a weekend
    let b = bars(&d, cal::DAY_MS, Some(cal::NY), Ask { n: Some(4), ..Default::default() }, 0);
    assert_eq!((b.rows.len(), b.gaps), (3, vec![(day(12, 23), day(12, 23))]));
    let b = bars(&d, cal::DAY_MS, Some(cal::NY), Ask { since: Some(day(12, 24)), ..Default::default() }, 0);
    assert_eq!((b.rows.len(), b.gaps), (1, vec![]));
}

#[test]
fn split_and_dividend_adjustment_by_hand() {
    // 2:1 split on the third day, dividend 1 on the fourth (raw close the day before = 50)
    let d = [row(1, 98.0), row(2, 100.0), row(3, 50.0), row(4, 49.0)];
    let acts = [Action { open_time: 3, dividend: 0.0, split: 2.0 }, Action { open_time: 4, dividend: 1.0, split: 0.0 }];
    let c = |x: Vec<Row>| x.iter().map(|r| (r.open, r.high, r.low, r.close, r.base_vol)).collect::<Vec<_>>();
    let k = |p: f64, v: f64| (p, p, p, p, v);
    assert_eq!(c(adjust(&d, &acts, false)), [k(49.0, 20.0), k(50.0, 20.0), k(50.0, 10.0), k(49.0, 10.0)]);
    assert_eq!(c(adjust(&d, &acts, true)), [k(98.0 * 0.5 * 0.98, 20.0), k(100.0 * 0.5 * 0.98, 20.0), k(50.0 * 0.98, 10.0), k(49.0, 10.0)]);
    let first = [Action { open_time: 1, dividend: 5.0, split: 0.0 }];                                             // with no bar before it there is nothing to change
    assert_eq!(adjust(&d, &first, true), d);
}
