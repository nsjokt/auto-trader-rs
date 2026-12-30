//! Korean stocks (M108.3): the holiday table against the recorded trading days, the hours of a session, and what the service makes of real and broken answers.
//! tests/data/krx_days.txt = the source's rows of two symbols (they agree on every day), taken 2026-12-29: a line a year, a character a day — "." no row, "0" a row without a trade, "9" a trade in a row stamped 09:00, "X" in one stamped 10:00.
//! tests/data/<symbol>.json = a few real days cut out of the same answers.
mod common;
use at_data::{calendar::{day, iso, Calendar, DAY_MS}, collect::{registered_stocks, Cfg}, door::Raw, equity::*, store::{Series, Store}, venue::{Place, Stocks}};
use at_runtime::data::read_open_close;
use common::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

/// The market's source reads its own answer.
fn parse(s: &dyn Stocks, base: &str, v: &Value) -> Result<Daily, String> { s.source().read(s, base, v) }
fn kr() -> &'static dyn Stocks { Place::Kr.stocks().unwrap() }
fn cal() -> &'static dyn Calendar { kr().calendar() }
/// UTC ms of a time in Seoul
fn kst(y: i64, m: i64, d: i64, h: i64, mi: i64) -> i64 { day(y, m, d) * DAY_MS + (h - 9) * H + mi * M }
fn hours(y: i64, m: i64, d: i64) -> Option<(i64, i64)> { cal().session(day(y, m, d)).map(|(o, c)| { let t = |x: i64| (x - kst(y, m, d, 0, 0)) / M; (t(o) / 60 * 100 + t(o) % 60, t(c) / 60 * 100 + t(c) % 60) }) }
/// When the bar of that day is final.
fn done(y: i64, m: i64, d: i64) -> i64 { cal().session(day(y, m, d)).unwrap().1 + cal().final_after() }
fn real(sym: &str) -> Value { serde_json::from_slice(&std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/data/{sym}.json"))).unwrap()).unwrap() }
fn series(base: &str) -> Series { Series::new("kr", "equity", base, "1d").unwrap() }

#[test]
fn the_table_and_the_recorded_days_agree_in_both_directions() {
    let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/krx_days.txt")).unwrap();
    let (mut holes, mut extra, mut late, mut n) = (vec![], vec![], 0, 0);
    for l in text.lines() {
        let (y, row) = l.split_once(' ').unwrap();
        for (i, c) in row.chars().enumerate() {
            let d = day(y.parse().unwrap(), 1, 1) + i as i64;
            n += 1;
            match (cal().session(d), "9X".contains(c)) {
                (Some(_), false) => holes.push(iso(d)),
                (None, true) => extra.push(iso(d)),
                (Some((o, _)), true) if c == 'X' => { late += 1; assert_eq!((o + 9 * H) % DAY_MS, 10 * H, "{} is stamped 10:00", iso(d)) }
                _ => {}
            }
        }
    }
    assert_eq!((n, late), (day(2026, 12, 29) - day(2010, 1, 1) + 1, 5));
    assert!(extra.is_empty(), "closed by the table, traded in the record: {extra:?}");
    // the source has no row for these, the exchange was open: the index closed at 2,388.71 · 2,472.37 (the election first set for that day had been moved) · 2,988.77 · 2,610.81
    assert_eq!(holes, ["2017-09-22", "2017-12-20", "2022-01-03", "2022-05-09"]);
    // the other way round: a holiday the source fills with the price of the day before and no volume
    assert!(text.lines().nth(5).unwrap()[5..].as_bytes()[(day(2015, 8, 14) - day(2015, 1, 1)) as usize] == b'0' && hours(2015, 8, 14).is_none());
    let closed = |y: i64| (day(y, 1, 1)..day(y + 1, 1, 1)).filter(|d| (d + 3) % 7 < 5 && cal().session(*d).is_none()).map(|d| iso(d)[5..].to_string()).collect::<Vec<_>>();
    assert_eq!(closed(2026).last().unwrap(), "12-31");
    assert_eq!(closed(2027).join(" "), "01-01 02-08 02-09 03-01 05-03 05-05 05-13 07-19 08-16 09-14 09-15 09-16 10-04 10-11 12-27 12-31");
}

#[test]
fn hours_of_a_session() {
    assert_eq!([hours(2016, 7, 29), hours(2016, 8, 1), hours(2026, 12, 30)], [Some((900, 1500)), Some((900, 1530)), Some((900, 1530))]);
    // the first session of a year: an hour late at the open only
    assert_eq!([hours(2010, 1, 4), hours(2022, 1, 3), hours(2022, 1, 4), hours(2027, 1, 4), hours(2027, 1, 5)], [Some((1000, 1500)), Some((1000, 1530)), Some((900, 1530)), Some((1000, 1530)), Some((900, 1530))]);
    // the exam: an hour late at both ends
    assert_eq!([hours(2015, 11, 12), hours(2017, 11, 16), hours(2017, 11, 23), hours(2026, 11, 19), hours(2026, 11, 20), hours(2027, 11, 18)], [Some((1000, 1600)), Some((1000, 1630)), Some((1000, 1630)), Some((1000, 1630)), Some((900, 1530)), Some((1000, 1630))]);
    let exams: Vec<String> = (day(2010, 1, 1)..day(2028, 1, 1)).filter(|d| cal().session(*d).is_some_and(|(o, c)| (o + 9 * H) % DAY_MS == 10 * H && ((c + 9 * H) % DAY_MS) % (H / 2) == 0 && (c - o) == if *d < day(2016, 8, 1) { 6 * H } else { 13 * H / 2 })).map(iso).collect();
    assert_eq!(exams.join(" "), "2010-11-18 2011-11-10 2012-11-08 2013-11-07 2014-11-13 2015-11-12 2016-11-17 2017-11-16 2017-11-23 2018-11-15 2019-11-14 2020-12-03 2021-11-18 2022-11-17 2023-11-16 2024-11-14 2025-11-13 2026-11-19 2027-11-18");
    assert_eq!(cal().last_done(kst(2026, 11, 19, 16, 29)), day(2026, 11, 18));      // on a normal day this bar would be final long before
}

#[test]
fn outside_the_table_there_is_no_session_and_no_endless_search() {
    let c = cal();
    assert_eq!((c.known_to(), c.session(day(2009, 12, 30)), c.session(day(2028, 1, 3)), c.session(i64::MIN)), (Some(day(2027, 12, 31)), None, None, None));
    assert_eq!((c.next_open(kst(2027, 12, 30, 9, 0)), c.last_done(kst(2031, 5, 5, 12, 0)), c.last_done(kst(2009, 6, 1, 12, 0))), (i64::MAX, day(2027, 12, 30), i64::MIN));
    assert_eq!([kst(2027, 12, 1, 0, 0) - 1, kst(2027, 12, 31, 23, 59), kst(2028, 1, 1, 0, 0)].map(|t| c.days_left(t)), [Some(31), Some(0), Some(-1)]);
}

/// 50:1 on 2018-05-04. The source gives all prices in today's shares; the store keeps the price of the day, the engine file the adjusted one with its unit.
#[test]
fn the_split_in_both_places() {
    let (d, y) = (dir("kr_split"), parse(kr(), "005930", &real("005930.KS")).unwrap());
    let mut w = Store { root: d.join("market") }.writer().unwrap();
    let (files, kept) = keep(&mut w, &series("005930"), Some(&d), "005930.KS", &y, kst(2018, 4, 26, 0, 0), done(2018, 5, 9));
    assert_eq!((files, kept.map(|a| (a.added, a.rejected))), (Ok(8), Ok((8, 0))));
    let got: Vec<(i64, f64, f64)> = w.read(&series("005930")).unwrap().iter().map(|r| (cal().day_of(r.open_time), r.close, r.base_vol)).collect();
    assert_eq!((got[1], got[4], got[5]), ((day(2018, 4, 27), 2_650_000.0, 606_216.0), (day(2018, 5, 3), 2_650_000.0, 0.0), (day(2018, 5, 4), 51_900.0, 39_565_391.0)));
    assert_eq!(w.actions(&series("005930")).unwrap().iter().map(|a| (cal().day_of(a.open_time), a.dividend, a.split)).collect::<Vec<_>>(), [(day(2018, 5, 4), 0.0, 50.0)]);
    let (rows, unit) = read_open_close(&d.join("005930.KS_1d.parquet")).unwrap();
    let on = |d: &str| rows.iter().find(|r| r.0 == d).unwrap().1 .1;
    assert!(unit == Some(50.0) && (on("2018-05-03") - 42_337.09765625).abs() < 1e-6 && (on("2018-05-04") - 41_458.41015625).abs() < 1e-6, "{rows:?}");
}

/// Real: 2024-10-14 came with a close below its low. It may not hold back the two years after it, and it may not vanish in silence.
#[test]
fn an_old_malformed_bar_is_left_out_and_told_a_new_one_waits() {
    let (d, y) = (dir("kr_bad"), parse(kr(), "005930", &real("005930.KS")).unwrap());
    let mut w = Store { root: d }.writer().unwrap();
    let (s, from) = (series("005930"), kst(2024, 10, 1, 0, 0));
    let a = store(&mut w, &s, &y, from, done(2024, 10, 17)).unwrap();
    assert_eq!((a.added, a.rejected), (2, 0), "the good days before it are kept");
    let a = store(&mut w, &s, &y, from, done(2024, 10, 17)).unwrap();
    assert!((a.added, a.rejected) == (0, 4) && a.why.contains("2024-10-14") && a.why.contains("high and low out of line"), "it may still be corrected: {a:?}");
    let later = done(2024, 11, 14);      // its open is more than 30 days ago now
    let a = store(&mut w, &s, &y, from, later).unwrap();
    assert!((a.added, a.rejected) == (3, 1) && a.why.contains("2024-10-14") && a.why.contains("high and low out of line"), "{a:?}");
    assert_eq!(w.read(&s).unwrap().iter().map(|r| iso(cal().day_of(r.open_time))[8..].to_string()).collect::<Vec<_>>(), ["10", "11", "15", "16", "17"]);
    assert_eq!(store(&mut w, &s, &y, from, later).unwrap(), Default::default());      // told once
}

/// Real: a dividend of 2007 dated on a Sunday. Before the days we store it is no reason to store nothing; inside them it is.
#[test]
fn a_dividend_on_a_day_without_a_bar() {
    let y = parse(kr(), "069500", &real("069500.KS")).unwrap();
    assert!(y.raw(kr(), 0, done(2026, 12, 29)).unwrap_err().contains("2007-04-29"));
    let mut w = Store { root: dir("kr_div") }.writer().unwrap();
    assert_eq!(store(&mut w, &series("069500"), &y, kst(2017, 1, 1, 0, 0), done(2026, 12, 29)).unwrap().added, 6);
}

#[test]
fn a_traded_day_the_calendar_calls_closed() {
    let find = |to: i64, close: Value, volume: Value| { let mut v = source("X.KS", &[to - 1, to]); let q = &mut v["chart"]["result"][0]["indicators"]["quote"][0]; (q["close"][1], q["volume"][1]) = (close, volume); parse(kr(), "X", &v).unwrap().off_calendar(cal(), day(2017, 1, 1)) };
    let d = day(2026, 12, 25);
    assert_eq!((find(d, json!(5.0), json!(1)), find(d, json!(5.0), json!(0)), find(d, json!(5.0), json!(null)), find(d, json!(null), json!(1))), (vec![d], vec![], vec![], vec![]));
    assert_eq!((find(day(2016, 12, 25), json!(5.0), json!(1)), find(day(2028, 1, 3), json!(5.0), json!(1)), find(d - 1, json!(5.0), json!(1))), (vec![], vec![], vec![]));      // before the series · nobody knows · a session
}

// ---- the service

/// The source's answer: a bar on each of these days, stamped 09:00 in Seoul.
fn source(sym: &str, days: &[i64]) -> Value {
    let col = |x: f64| days.iter().map(|d| x + (*d % 5) as f64).collect::<Vec<_>>();
    json!({"chart": {"error": null, "result": [{"meta": {"symbol": sym, "currency": "KRW", "dataGranularity": "1d", "exchangeTimezoneName": "Asia/Seoul"}, "timestamp": days.iter().map(|d| d * DAY_MS / 1000).collect::<Vec<_>>(),
        "indicators": {"quote": [{"open": col(900.0), "high": col(907.0), "low": col(898.0), "close": col(901.0), "volume": days.iter().map(|_| 5).collect::<Vec<_>>()}], "adjclose": [{"adjclose": col(901.0)}]}}]}})
}
const ID: &str = "KR:005930.EQ";
type Extra = Arc<Mutex<Vec<i64>>>;
/// A service that collects one Korean stock. The source has every session up to now (the one under way too) and the extra days.
fn service(name: &str, t: i64) -> (World, Extra) {
    at(t);
    let extra: Extra = Default::default();
    let more = extra.clone();
    let w = world(name, &[(ID, "1d")], None, |c| Cfg { files: Some(c.root.parent().unwrap().join("ohlcv")), ..c }, move |u| {
        if u.contains("/minute?") { return ok(json!([])) }      // the second source (compare.rs) has nothing: no test here is about it
        assert!(u.contains("/chart/005930.KS?"), "{u}");
        let mut l: Vec<i64> = (day(2026, 11, 2)..=cal().day_of(now())).filter(|d| cal().session(*d).is_some_and(|x| x.0 <= now())).chain(more.lock().unwrap().clone()).collect();
        l.sort();
        ok(source("005930.KS", &l))
    });
    (w, extra)
}
fn last(w: &World) -> Option<String> { w.stat(&key(ID, "1d"))["last_closed"].as_i64().map(|t| iso(cal().day_of(t))) }
fn file_to(w: &World) -> String { iso(at_data::collect::files_day(&w.d.join("ohlcv/005930.KS_1d.parquet"))) }

#[test]
fn the_bar_of_today_is_kept_when_it_is_final_under_the_name_the_chart_reads() {
    let (w, _) = service("kr_day", done(2026, 12, 29) - 1);
    w.step();
    assert_eq!((last(&w).unwrap(), file_to(&w)), ("2026-12-28".into(), "2026-12-28".into()), "the source gives today's bar while it still changes");
    assert!(!w.d.join("ohlcv/005930_1d.parquet").exists());
    assert_eq!(w.bars(&key(ID, "1d")).last().unwrap()[0], cal().session(day(2026, 12, 28)).unwrap().0);
    at(done(2026, 12, 29));
    w.step();
    assert_eq!((last(&w).unwrap(), file_to(&w)), ("2026-12-29".into(), "2026-12-29".into()));
    // exam day: a normal day's bar would be final now, this one is still traded
    let (w, _) = service("kr_exam", kst(2026, 11, 19, 16, 0) + cal().final_after() - 1);
    w.step();
    assert_eq!(last(&w).unwrap(), "2026-11-18");
    // over the year end to the late first open
    let (w, _) = service("kr_year", kst(2027, 1, 4, 9, 30));
    w.step();
    assert_eq!(last(&w).unwrap(), "2026-12-30");
    at(done(2027, 1, 4));
    w.step();
    assert_eq!(w.bars(&key(ID, "1d")).last().unwrap()[0], kst(2027, 1, 4, 10, 0));
    assert_eq!(w.stat(&key(ID, "1d"))["stale"], false);
    // a restart reads the file under the same name: nothing is asked again
    let d = w.d.clone();
    let reg = d.join("instruments.yaml");
    drop(w);
    let w = open(d, reg, |c| Cfg { files: Some(c.root.parent().unwrap().join("ohlcv")), ..c }, |u| if u.contains("/minute?") { ok(json!([])) } else { panic!("{u}") });
    assert!(w.step().iter().all(|u| u.contains("/minute?")));
}

#[test]
fn an_answer_that_is_not_whole_changes_nothing_and_is_told() {
    let edit = |f: &dyn Fn(&mut Value)| { let mut v = source("005930.KS", &[day(2026, 12, 28), day(2026, 12, 29)]); f(&mut v["chart"]["result"][0]); ok(v) };
    let cases: [(&str, Raw); 10] = [
        ("HTTP 500", Raw { status: 500, body: b"{}".to_vec(), ..Default::default() }), ("not daily bars of", ok(json!({}))), ("not daily bars of", ok(json!({"chart": {"error": null, "result": []}}))), ("timestamp", edit(&|r| r["timestamp"] = Value::Null)),
        ("differ in length", edit(&|r| { r["indicators"]["quote"][0]["close"].as_array_mut().unwrap().pop(); })), ("Asia/Tokyo", edit(&|r| r["meta"]["exchangeTimezoneName"] = json!("Asia/Tokyo"))),
        ("USD", edit(&|r| r["meta"]["currency"] = json!("USD"))), ("another symbol", edit(&|r| r["meta"]["symbol"] = json!("005930.KQ"))), ("price column", edit(&|r| r["indicators"]["adjclose"] = Value::Null)),
        ("the answer has no finished daily bar", ok(source("005930.KS", &[]))),
    ];
    for (what, answer) in cases {
        at(done(2026, 12, 29));
        let w = world("kr_bad_answer", &[(ID, "1d")], None, |c| Cfg { files: Some(c.root.parent().unwrap().join("ohlcv")), ..c }, move |_| answer.clone());
        w.step();
        let s = w.stat(&key(ID, "1d"));
        assert!(s["errors"] == 1 && s["last_closed"].is_null() && s["last_error"].as_str().unwrap().contains(what) && !w.d.join("ohlcv").exists(), "{what}: {s}");
    }
    // an answer that stops before the last session is no answer to "is the last session there": it stays late and is told
    at(done(2026, 12, 29));
    let w = world("kr_short", &[(ID, "1d")], None, |c| c, |_| ok(source("005930.KS", &[day(2026, 12, 24), day(2026, 12, 28)])));
    w.step();
    at(now() + kr().late_ms() - 1);
    assert_eq!((last(&w).unwrap(), w.stat(&key(ID, "1d"))["stale"].clone()), ("2026-12-28".into(), json!(false)));
    at(now() + 1);
    assert_eq!(w.stat(&key(ID, "1d"))["stale"], true);
    assert!(w.s.alerts(now()).iter().any(|a| a.contains(ID) && a.contains("bars are late")));
}

#[test]
fn a_bar_on_a_closed_day_is_told_and_the_others_are_stored() {
    let (w, extra) = service("kr_closed", done(2026, 12, 28));
    w.step();
    assert!(w.s.alerts(now()).is_empty() && w.stat(&key(ID, "1d"))["last_error"] == "");
    extra.lock().unwrap().push(day(2026, 12, 25));
    at(done(2026, 12, 29));
    w.step();
    let (s, l) = (w.stat(&key(ID, "1d")), w.s.alerts(now()));
    assert!(last(&w).unwrap() == "2026-12-29" && s["last_error"].as_str().unwrap().contains("2026-12-25"), "{s}");
    assert!(l.len() == 1 && l[0].contains(ID) && l[0].contains("2026-12-25") && l[0].contains("holiday table"), "{l:?}");
    assert!(!w.bars(&key(ID, "1d")).iter().any(|b| cal().day_of(b[0].as_i64().unwrap()) == day(2026, 12, 25)));
    assert!(w.s.alerts(now()).is_empty(), "told once");
}

#[test]
fn the_end_of_the_table_is_told_a_month_before_and_makes_the_series_late_after() {
    let t = kst(2027, 12, 1, 0, 0);
    let (w, _) = service("kr_end", t - 1);
    w.step();
    let stale = || w.stat(&key(ID, "1d"))["stale"].clone();
    assert_eq!((w.s.alerts(t - 1), stale()), (vec![], json!(false)));
    at(t);
    let l = w.s.alerts(t);
    assert!(l.len() == 1 && l[0].contains("Korea") && l[0].contains("2027-12-31") && w.s.alerts(t).is_empty(), "{l:?}");
    at(done(2027, 12, 30));
    w.step();
    at(kst(2027, 12, 31, 23, 59));
    assert_eq!((last(&w).unwrap(), stale(), w.s.alerts(now())), ("2027-12-30".into(), json!(false), vec![]));
    at(kst(2028, 1, 1, 0, 0));
    let l = w.s.alerts(now());
    assert!(stale() == true && l.len() == 2 && l.iter().any(|a| a.contains("ended")) && l.iter().any(|a| a.contains("bars are late")), "{l:?}");
}

/// One source, two countries: they share its quota and its rest, and neither hides the other in what is shown.
#[test]
fn two_countries_share_one_source() {
    at(done(2026, 12, 29));
    let refuse = Arc::new(Mutex::new(false));
    let no = refuse.clone();
    let w = world("kr_us", &[("US:XLE.EQ", "1d"), (ID, "1d")], None, |c| c, move |u| if *no.lock().unwrap() { Raw { status: 429, retry_after: Some(600), ..Default::default() } } else if u.contains("XLE") {
        let mut v = source("XLE", &[day(2026, 12, 24), day(2026, 12, 28)]);
        (v["chart"]["result"][0]["meta"]["exchangeTimezoneName"], v["chart"]["result"][0]["meta"]["currency"]) = (json!("America/New_York"), json!("USD"));
        v["chart"]["result"][0]["timestamp"] = [24, 28].iter().map(|d| day(2026, 12, *d) * 86_400 + 52_200).collect();
        ok(v)
    } else { ok(source("005930.KS", &[day(2026, 12, 28), day(2026, 12, 29)])) });
    for _ in 0..3 { w.step(); }
    let s = w.s.status();
    assert_eq!(s.as_array().unwrap().iter().map(|x| (x["venue"].as_str().unwrap(), x["last_closed"].is_i64(), x["stale"].as_bool().unwrap())).collect::<Vec<_>>(), [("kr", true, false), ("us", true, false)]);
    let v = w.s.venues();
    assert_eq!((v.as_object().unwrap().keys().filter(|k| *k != "naver_minute").count(), &v["yahoo"]["requests"]["hour"], &v["yahoo"]["paused"]), (1, &json!(2), &json!(false)));
    *refuse.lock().unwrap() = true;
    at(done(2026, 12, 30));
    w.step();
    at(now() + 1000);
    assert_eq!(w.step(), Vec::<String>::new());
    assert_eq!(w.s.venues()["yahoo"]["paused"], true);
    let l = w.s.alerts(now());
    assert!(l.iter().filter(|a| a.contains("resting")).count() == 1, "{l:?}");
}

#[test]
fn the_registry_names_its_stocks() {
    let real = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/instruments.yaml");
    let v = at_runtime::yaml::read(&real).unwrap();
    for x in v["instruments"].as_array().unwrap() {
        let (p, base) = at_data::venue::parse_id(x["inst_id"].as_str().unwrap()).unwrap();
        if p.stocks().is_some() { assert_eq!((&x["venue"], &x["market"], &x["base"], &x["venue_symbol"], &x["calendar_id"]), (&json!(p.folder().0), &json!(p.folder().1), &json!(base), &json!(p.registry_name(base)), &json!(p.calendar_id()))) }
    }
    let all = registered_stocks(&real).unwrap();
    assert!(all.iter().any(|x| x.0 == Place::Kr) && all.iter().any(|x| x.0 == Place::Us) && all.iter().all(|x| x.0.stocks().is_some()));
    for bad in ["instruments: []\n", "instruments:\n- inst_id: MOON:X.EQ\n", "instruments:\n- tfs: [1d]\n"] { let p = dir("kr_reg").join("r.yaml"); std::fs::write(&p, bad).unwrap(); assert!(registered_stocks(&p).is_err(), "{bad}") }
    assert!(registered_stocks(std::path::Path::new("/nowhere.yaml")).is_err());
}

/// The first fill comes in parts of 60 bars: what each part left out is counted once and still told after the last one.
#[test]
fn a_bar_left_out_of_an_early_part_is_told_after_the_last() {
    at(done(2026, 12, 29));
    let all: Vec<i64> = (day(2026, 6, 1)..=day(2026, 12, 29)).filter(|d| cal().session(*d).is_some()).collect();
    let (n, second) = (all.len(), iso(all[62]));
    assert!(n > 2 * PART + 2);
    let w = world("kr_parts", &[(ID, "1d")], None, |c| c, move |_| { let mut v = source("005930.KS", &all); v["chart"]["result"][0]["indicators"]["quote"][0]["high"][3] = json!(1.0); v["chart"]["result"][0]["indicators"]["quote"][0]["high"][62] = json!(1.0); ok(v) });
    w.step();
    let s = w.stat(&key(ID, "1d"));
    assert!(last(&w).unwrap() == "2026-12-29" && s["appended"] == n - 2 && s["rejected"] == 2 && s["last_error"].as_str().unwrap().contains(&second), "{s}");
}
