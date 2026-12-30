//! M108.4: the table of corrected daily bars — its shape, what it does to an answer, and what the service makes of a good and a broken one. The whole history = corrected_history.rs.
mod common;
use at_data::{calendar::{day, iso, DAY_MS}, collect::Cfg, corrected::{self, lay, Entry, Table}, equity::*, venue::Place};
use at_runtime::data::read_open_close;
use common::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

const SAMSUNG: &str = "KR:005930.EQ";
const KODEX: &str = "KR:069500.EQ";
/// From this day on the second source holds the evening trading of another exchange too.
const PUBLISHED_ONLY: &str = "2026-03-27";

fn path() -> PathBuf { std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/corrected_bars.txt") }
fn table() -> Table { corrected::read(&path()).unwrap() }
fn cal() -> &'static dyn at_data::calendar::Calendar { Place::Kr.stocks().unwrap().calendar() }
fn done(y: i64, m: i64, d: i64) -> i64 { cal().session(day(y, m, d)).unwrap().1 + cal().final_after() }
fn on(y: &Daily, d: i64) -> Option<&Day> { y.days.iter().find(|x| x.day == d) }

#[test]
fn a_table_that_cannot_be_read_is_an_error() {
    let good = "KR:005930.EQ 2024-10-14 | 59500 61200 59400 60800 20886249 | 59500 61200 59400 59300 | naver";
    let e = &corrected::parse(&format!("# why\n\n{good}\n")).unwrap()[SAMSUNG][0];
    assert_eq!((e.day, e.px, e.volume, e.was, e.source.as_str()), (day(2024, 10, 14), [59500.0, 61200.0, 59400.0, 60800.0], 20_886_249, Some([59500.0, 61200.0, 59400.0, 59300.0]), "naver"));
    assert_eq!(corrected::parse(&good.replace("59500 61200 59400 59300", "-")).unwrap()[SAMSUNG][0].was, None);
    for (old, new, why) in [
        (good, "", "no corrected bar at all"), (good, "# only words", "no corrected bar at all"), (" | naver", "", "not 4 columns"), ("| naver", "|", "no source"), ("| naver", "| naver | x", "not 4 columns"),
        ("KR:005930.EQ", "KR:005930", "unknown stock"), ("KR:005930.EQ", "BINANCE:BTCUSDT.PERP", "unknown stock"), ("KR:005930.EQ ", "", "not a symbol and a day"),
        ("2024-10-14", "2024-10-32", "odd date"), ("2024-10-14", "2024-1-14", "odd date"), ("2024-10-14", "2024-x-10-14", "odd date"), ("2024-10-14", "2024-10-13", "not a session"), ("2024-10-14", "2024-10-09", "not a session"),
        (" 20886249", "", "not the 5 numbers"), ("20886249", "20886249 1", "not the 5 numbers"), ("20886249", "0", "odd volume"), ("20886249", "1.5", "odd volume"), ("60800", "60,800", "not a number"), ("60800", "NaN", "empty value"), ("60800", "61300", "out of line"), ("60800", "59300", "out of line"), ("59500 61200 59400 60800", "0 61200 0 60800", "0 or less"),
        ("59400 59300 |", "59400 |", "the original value is"), ("| 59500 61200 59400 59300", "|", "the original value is"), ("59400 59300", "59400 60800", "same"),
    ] {
        assert!(good.contains(old), "{old}");
        let r = corrected::parse(&good.replacen(old, new, 1));
        assert!(r.as_ref().is_err_and(|e| e.contains(why)), "{old} -> {new}: {r:?}");
    }
    let next = good.replace("10-14", "10-15");
    assert!(corrected::parse(&format!("{good}\n{next}")).is_ok());
    for two in [format!("{good}\n{good}"), format!("{next}\n{good}")] { let e = corrected::parse(&two).unwrap_err(); assert!(e.contains("line 2") && e.contains("out of order"), "{e}") }
    assert!(corrected::read(std::path::Path::new("/nowhere/bars.txt")).unwrap_err().contains("/nowhere/bars.txt"));
}

#[test]
fn the_shape_of_the_real_table() {
    let t = table();      // order, sessions, high and low are the reader's
    assert_eq!(t.keys().collect::<Vec<_>>(), [SAMSUNG, KODEX]);
    let mut n: BTreeMap<(&str, String), usize> = BTreeMap::new();
    for (id, l) in &t { for e in l {
        *n.entry((id, iso(e.day)[..4].into())).or_default() += 1;
        let step = match (id.as_str(), e.px[3]) { (KODEX, _) => 5.0, (_, x) if x >= 500_000.0 => 1000.0, (_, x) if x >= 100_000.0 && e.day < day(2023, 1, 25) => 500.0, (_, x) if x >= 50_000.0 => 100.0, _ => 50.0 };
        assert!(e.px.iter().all(|p| p % step == 0.0), "{id} {} {:?}", iso(e.day), e.px);
        assert!(e.day <= day(2026, 12, 29) && (iso(e.day).as_str() < PUBLISHED_ONLY || e.source.contains("http")), "{id} {}: the second source is not right any more there, name the published close (address)", iso(e.day));
    } }
    let of = |id: &str| n.iter().filter(|x| x.0 .0 == id).map(|x| format!("{} {}", x.0 .1, x.1)).collect::<Vec<_>>().join(" · ");
    assert_eq!((of(SAMSUNG).as_str(), of(KODEX).as_str()), ("2017 3 · 2020 2 · 2022 13 · 2023 8 · 2024 3 · 2025 3", "2018 1 · 2022 1 · 2023 11 · 2024 2"));
    let close = |d: i64| t[SAMSUNG].iter().find(|e| e.day == d).unwrap().px[3];      // published in the news of the day
    assert_eq!([day(2020, 3, 9), day(2022, 1, 3), day(2022, 3, 15), day(2023, 1, 31), day(2024, 10, 14), day(2025, 9, 19), day(2025, 10, 2)].map(close), [54_200.0, 78_600.0, 69_500.0, 61_000.0, 60_800.0, 79_700.0, 89_000.0]);
}

/// Six days of one price (close 100, adjusted 90): a dividend on day 3, a 2:1 split on day 5.
fn six() -> Daily {
    let d = |i: i64, f: f64| Day { day: i, open: 99.0, high: 102.0, low: 98.0, close: 100.0, adj: 100.0 * f, volume: Some(10) };
    Daily { days: vec![d(1, 0.9), d(2, 0.9), d(3, 0.95), d(4, 0.95), d(5, 0.95), d(6, 0.95)], dividends: vec![(3, 5.0)], splits: vec![(5, 2.0)] }
}
/// As traded: before the split twice the price and half the shares.
fn entry(day: i64, was: Option<[f64; 4]>) -> Entry { Entry { day, px: [198.0, 208.0, 196.0, 206.0], volume: 7, was, source: "x".into() } }
const WAS: Option<[f64; 4]> = Some([198.0, 204.0, 196.0, 200.0]);
fn text(y: &Daily) -> String { format!("{y:?}") }

#[test]
fn a_wrong_bar_is_replaced_and_a_missing_one_added_in_todays_shares_and_dividends() {
    let mut y = six();
    assert_eq!(lay(&mut y, &[entry(2, WAS)]), Vec::<String>::new());
    let d = &y.days[1];
    assert_eq!((y.days.len(), d.day, d.open, d.high, d.low, d.close, d.volume), (6, 2, 99.0, 104.0, 98.0, 103.0, Some(14)));
    assert!((d.adj - 103.0 * 0.9).abs() < 1e-9);
    y.days[1] = six().days[1].clone();
    assert_eq!(text(&y), text(&six()), "nothing else moved");
    // no row · an empty row
    let mut y = six();
    y.days.remove(1);
    assert_eq!(lay(&mut y, &[entry(2, None)]), Vec::<String>::new());
    assert!(y.days.len() == 6 && y.days[1].day == 2 && y.days[1].close == 103.0 && (y.days[1].adj - 103.0 * 0.9).abs() < 1e-9);
    let mut y = six();
    y.days[1] = Day { day: 2, open: f64::NAN, high: f64::NAN, low: f64::NAN, close: f64::NAN, adj: f64::NAN, volume: None };
    assert_eq!(lay(&mut y, &[entry(2, None)]), Vec::<String>::new());
    assert!(y.days.len() == 6 && y.days[1].close == 103.0 && (y.days[1].adj - 103.0 * 0.9).abs() < 1e-9);
}

#[test]
fn the_factor_is_that_of_the_same_dividend_period() {
    let adj = |day: i64, was: Option<[f64; 4]>, f: &dyn Fn(&mut Daily)| { let mut y = six(); f(&mut y); let odd = lay(&mut y, &[entry(day, was)]); (odd, on(&y, day).map(|d| (d.close, (d.adj / d.close * 1000.0).round()))) };
    let ok = |f: f64| (vec![], Some((103.0, f)));
    assert_eq!(adj(3, WAS, &|_| ()), ok(950.0), "the day of the dividend belongs to the days after it");
    assert_eq!(adj(3, None, &|y| { y.days.remove(2); }), ok(950.0));
    assert_eq!(adj(2, None, &|y| { y.days.remove(1); }), ok(900.0));
    assert_eq!(adj(4, WAS, &|y| y.days[2].adj = f64::NAN), ok(950.0), "a neighbour without an adjusted close says nothing");
    // alone in its period: unknown, so the answer stays as it came and a person is told
    let (odd, got) = adj(2, WAS, &|y| { y.days.remove(0); });
    assert!(odd.len() == 1 && odd[0].contains("1970-01-03") && odd[0].contains("no neighbouring bar") && got == Some((100.0, 900.0)), "{odd:?} {got:?}");
}

#[test]
fn an_entry_works_only_while_the_source_is_wrong_as_it_was() {
    let e = [entry(2, WAS)];
    // the source has corrected itself: its own bar stays, to the last digit
    let mut y = six();
    (y.days[1].high, y.days[1].close, y.days[1].adj, y.days[1].volume) = (104.0, 103.001, 91.7, Some(14));
    let own = text(&y);
    assert_eq!((lay(&mut y, &e), text(&y)), (vec![], own));
    // right prices with a wrong volume, a third price, a row that is gone or half empty: the checked values stay and a person is told
    for f in [(|y| (y.days[1].high, y.days[1].close) = (104.0, 103.0)) as fn(&mut Daily), |y| y.days[1].close = 101.0, |y| { y.days.remove(1); }, |y| y.days[1].open = f64::NAN] {
        let mut y = six();
        f(&mut y);
        let odd = lay(&mut y, &e);
        assert!(odd.len() == 1 && odd[0].contains("1970-01-03") && odd[0].contains("yet another value") && y.days.len() == 6 && (y.days[1].close, y.days[1].volume) == (103.0, Some(14)), "{odd:?}");
    }
    let mut y = six();      // a bar where there was none
    assert!(lay(&mut y, &[entry(2, None)]).len() == 1 && y.days[1].close == 103.0);
    // a later split halves what the source says about every old day: still the same bar
    let mut y = six();
    y.splits.push((6, 2.0));
    for d in &mut y.days { (d.open, d.high, d.low, d.close, d.adj, d.volume) = (d.open / 2.0, d.high / 2.0, d.low / 2.0, d.close / 2.0, d.adj / 2.0, Some(20)) }
    assert_eq!((lay(&mut y, &e), y.days[1].close, y.days[1].volume), (vec![], 51.5, Some(28)));
}

/// A short answer: a bar behind its end would be stored, and the days between could never follow (the store only adds).
#[test]
fn nothing_is_added_outside_the_answer() {
    for day in [0, 7] { let mut y = six(); assert_eq!((lay(&mut y, &[entry(day, None)]), text(&y)), (vec![], text(&six()))) }
    let mut y = Daily::default();
    assert!(lay(&mut y, &[entry(2, WAS)]).is_empty() && y.days.is_empty());
    let mut y = six();      // the last and the first day of the answer can be wrong too
    assert!(lay(&mut y, &[entry(1, WAS), entry(6, Some([99.0, 102.0, 98.0, 100.0]))]).is_empty() && y.days[0].close == 103.0 && y.days[5].close == 206.0);
}

// ---- the service

/// Three sessions of a stock, the middle one with this close.
fn three(sym: &str, close: f64) -> Value {
    let days = [day(2026, 12, 24), day(2026, 12, 28), day(2026, 12, 29)];
    let col = |a: f64, b: f64| json!([a, b, a]);
    json!({"chart": {"error": null, "result": [{"meta": {"symbol": sym, "currency": "KRW", "dataGranularity": "1d", "exchangeTimezoneName": "Asia/Seoul"}, "timestamp": days.map(|d| d * DAY_MS / 1000),
        "indicators": {"quote": [{"open": col(900.0, 900.0), "high": col(907.0, 907.0), "low": col(898.0, 898.0), "close": col(901.0, close), "volume": [5, 5, 5]}], "adjclose": [{"adjclose": col(901.0, close)}]}}]}})
}
fn small(name: &str, close: f64, corrected: Option<&str>) -> World {
    at(done(2026, 12, 29));
    let p = corrected.map(|t| { let p = dir("corrected_txt").join("bars.txt"); if !t.is_empty() { std::fs::write(&p, t).unwrap() } p });
    world(name, &[(SAMSUNG, "1d"), ("BINANCE:BTCUSDT.PERP", "1h")], None, |c| Cfg { files: Some(c.root.parent().unwrap().join("ohlcv")), state: Some(c.root.parent().unwrap().into()), corrected: p, ..c }, move |u| if u.contains("yahoo") { ok(three("005930.KS", close)) } else { good(u) })
}
const LINE: &str = "KR:005930.EQ 2026-12-28 | 900 907 898 905 5 | 900 907 898 899 | http://x";

#[test]
fn the_file_and_the_store_get_the_corrected_bar_and_a_third_value_is_told_once() {
    let closes = |w: &World| (read_open_close(&w.d.join("ohlcv/005930.KS_1d.parquet")).unwrap().0.iter().map(|r| r.1 .1).collect::<Vec<_>>(), w.bars(&key(SAMSUNG, "1d")).iter().map(|b| b[4].as_f64().unwrap()).collect::<Vec<_>>());
    for (close, table, held, told) in [(899.0, Some(LINE), 905.0, 0), (905.0, Some(LINE), 905.0, 0), (903.0, Some(LINE), 905.0, 1), (899.0, None, 899.0, 0), (899.0, Some("KR:069500.EQ 2026-12-28 | 900 907 898 905 5 | - | http://x"), 899.0, 0)] {
        let w = small("corrected_one", close, table);
        for _ in 0..3 { w.step(); }
        assert_eq!(closes(&w), (vec![901.0, held, 901.0], vec![901.0, held, 901.0]), "{close} {table:?}");
        let l: Vec<String> = w.s.alerts(now()).into_iter().filter(|a| a.contains(SAMSUNG)).collect();
        assert!(l.len() == told && l.iter().all(|a| a.contains("2026-12-28") && a.contains("903") && a.contains("corrected_bars.txt")), "{l:?}");
        assert!(!w.s.alerts(now()).iter().any(|a| a.contains(SAMSUNG)), "told once");
    }
}

/// Loud at the start, no stock is stored, coins go on.
#[test]
fn a_broken_table_stops_the_stocks_and_only_them() {
    for (text, why) in [("", "No such file"), (&LINE.replace("905 5", "905")[..], "line 1"), ("# cut off", "no corrected bar at all")] {
        let w = small("corrected_broken", 899.0, Some(text));
        let out: String = std::fs::read_dir(w.d.join("alert_outbox")).unwrap().map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap()).collect();
        assert!(out.contains("no stocks are collected") && out.contains(why), "{out}");
        for _ in 0..3 { w.step(); }
        let (s, coin) = (w.stat(&key(SAMSUNG, "1d")), w.stat(&key("BINANCE:BTCUSDT.PERP", "1h")));
        assert!(s["last_closed"].is_null() && s["errors"].as_u64() > Some(0) && s["last_error"].as_str().unwrap().contains(why), "{s}");
        assert!(coin["last_closed"].is_i64() && coin["errors"] == 0 && !w.d.join("ohlcv").exists(), "{coin}");
    }
}
