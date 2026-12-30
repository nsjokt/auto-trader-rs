//! M108.5: the close of each finished session against the second source — what is asked and when, the three outcomes, and every way the answer can fail. Prices and clock are made up, except tests/data/naver_minute_005930_20261229.json = seven rows of a real answer (that day's close was published as 181,100; the last trade of the evening, on another exchange, was 180,400).
mod common;
use at_data::{calendar::{day, iso, Calendar, DAY_MS}, collect::{Cfg, Job}, door::Raw, venue::Place};
use common::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

const ID: &str = "KR:005930.EQ";
fn cal() -> &'static dyn Calendar { Place::Kr.stocks().unwrap().calendar() }
fn close(d: i64) -> i64 { cal().session(d).unwrap().1 }
fn done(d: i64) -> i64 { close(d) + cal().final_after() }
fn dec(d: i64) -> i64 { day(2026, 12, d) }
/// YYYYMMDD of a day
fn ymd(d: i64) -> String { iso(d).replace('-', "") }
fn sessions(from: i64, to: i64) -> Vec<i64> { (from..=to).filter(|d| cal().session(*d).is_some()).collect() }

/// Both sources. first = (close, volume) of a day where it is not (900, 5), in the shares of that day; second = what the other one answers when asked for a day (default: a row with 900).
#[derive(Clone, Default)]
struct Two { first: Arc<Mutex<BTreeMap<i64, (f64, i64)>>>, second: Arc<Mutex<BTreeMap<i64, Raw>>>, splits: Arc<Mutex<Vec<(i64, f64)>>>, down: Arc<Mutex<Option<Raw>>> }
fn row(d: i64, hhmm: &str, px: Value) -> Value { json!({"localDateTime": format!("{}{hhmm}00", ymd(d)), "currentPrice": px, "openPrice": px, "highPrice": px, "lowPrice": px, "accumulatedTradingVolume": 7}) }
impl Two {
    fn answer(&self, u: &str) -> Raw {
        if u.contains("/minute?") {
            let t = arg(u, "startDateTime").unwrap();
            assert_eq!((arg(u, "endDateTime"), t.len()), (Some(t), 12), "{u}");
            if let Some(r) = self.down.lock().unwrap().clone() { return r }
            let d = day(t[..4].parse().unwrap(), t[4..6].parse().unwrap(), t[6..8].parse().unwrap());
            return self.second.lock().unwrap().get(&d).cloned().unwrap_or_else(|| ok(json!([row(d, &t[8..], json!(900.0))])))
        }
        assert!(u.contains("/chart/005930.KS?"), "{u}");
        let (l, first, splits) = (sessions(dec(1), cal().day_of(now())).into_iter().filter(|d| cal().session(*d).unwrap().0 <= now()).collect::<Vec<_>>(), self.first.lock().unwrap(), self.splits.lock().unwrap());
        let k = |d: i64| splits.iter().filter(|s| s.0 > d && s.0 <= cal().day_of(now())).map(|s| s.1).product::<f64>();
        let of = |d: &i64| first.get(d).copied().unwrap_or((900.0, 5));
        let px: Vec<Value> = l.iter().map(|d| json!(of(d).0 / k(*d))).collect();
        let events: serde_json::Map<String, Value> = splits.iter().filter(|s| l.contains(&s.0)).map(|s| (s.0.to_string(), json!({"date": s.0 * 86_400, "numerator": s.1, "denominator": 1.0}))).collect();
        ok(json!({"chart": {"error": null, "result": [{"meta": {"symbol": "005930.KS", "currency": "KRW", "dataGranularity": "1d", "exchangeTimezoneName": "Asia/Seoul"}, "timestamp": l.iter().map(|d| d * DAY_MS / 1000).collect::<Vec<_>>(), "events": {"splits": events},
            "indicators": {"quote": [{"open": px, "high": px, "low": px, "close": px, "volume": l.iter().map(|d| of(d).1).collect::<Vec<_>>()}], "adjclose": [{"adjclose": px}]}}]}}))
    }
    fn says(&self, d: i64, r: Raw) { self.second.lock().unwrap().insert(d, r); }
    fn price(&self, d: i64, px: f64) { self.says(d, ok(json!([row(d, "1530", json!(px))]))) }
    fn world(&self, name: &str) -> World { let t = self.clone(); world(name, &[(ID, "1d")], None, |c| cfg(c, None), move |u| t.answer(u)) }
    /// The same folder, a new process.
    fn again(&self, w: World, table: Option<&str>) -> World {
        let (d, t) = (w.d.clone(), self.clone());
        drop(w);
        let p = table.map(|x| { let p = d.join("bars.txt"); std::fs::write(&p, x).unwrap(); p });
        open(d.clone(), d.join("instruments.yaml"), |c| cfg(c, p), move |u| t.answer(u))
    }
}
fn cfg(c: Cfg, corrected: Option<std::path::PathBuf>) -> Cfg { let d = c.root.parent().unwrap().to_path_buf(); Cfg { files: Some(d.join("ohlcv")), state: Some(d), corrected, ..c } }
/// All that is due now; returned = the days (with the minute) the second source was asked for.
fn go(w: &World) -> Vec<String> { (0..14).flat_map(|_| w.step()).filter_map(|u| Some(u.split_once("startDateTime=")?.1[..12].to_string())).collect() }
fn day_of(w: &World, d: i64) -> Value { w.stat(&key(ID, "1d"))["second_source"]["days"].as_array().unwrap().iter().find(|x| x["day"] == iso(d)).cloned().unwrap_or(Value::Null) }
fn told(w: &World) -> Vec<String> { w.s.alerts(now()) }
fn stored(w: &World) -> Value { w.bars(&key(ID, "1d")).last().unwrap()[4].clone() }

#[test]
fn the_real_answer_gives_the_close_of_the_regular_session_and_not_the_evening_price() {
    let x = Place::Kr.stocks().unwrap().second_source().unwrap();
    let v: Value = serde_json::from_slice(&std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/naver_minute_005930_20261229.json")).unwrap()).unwrap();
    assert_eq!((x.by.url("005930", close(dec(29))), x.by.read(&v, close(dec(29))), v[6]["currentPrice"].as_f64()), ("https://api.stock.naver.com/chart/domestic/item/005930/minute?startDateTime=202612291530&endDateTime=202612291530".into(), Ok(181_100.0), Some(180_400.0)));
    let evening = json!(v.as_array().unwrap()[4..]);
    let e = x.by.read(&evening, close(dec(29))).unwrap_err();
    assert!(e.contains("20261229153000") && e.contains("(3 lines") && e.contains("20261229154000"), "{e}");
    assert!(x.by.read(&v, close(dec(28))).is_err() && x.by.read(&v, close(day(2026, 11, 19))).is_err());
    // the exam day closes an hour later, and the first day of a year as usual
    assert!(x.by.url("005930", close(day(2026, 11, 19))).contains("=202611191630&") && x.by.url("005930", close(day(2027, 1, 4))).contains("=202701041530&"));
}

#[test]
fn a_finished_session_is_compared_once_and_only_a_difference_is_told() {
    // (the second price, outcome): 1 won is rounding
    for (px, out) in [(900.0, "equal"), (901.0, "equal"), (899.0, "equal"), (902.0, "different"), (1000.0, "different"), (800.0, "different")] {
        at(done(dec(29)) - 1);
        let (t, d) = (Two::default(), dec(29));
        t.price(d, px);
        t.price(dec(28), 900.0);
        let w = t.world("cmp_once");
        assert_eq!(go(&w), ["202612281530"], "the session under way is not asked for");
        at(done(d));
        assert_eq!(go(&w), ["202612291530"]);
        let s = day_of(&w, d);
        assert_eq!((&s["outcome"], &s["ours"], &s["theirs"], &s["why"], &s["again_at"]), (&json!(out), &json!(900.0), &json!(px), &json!(""), &Value::Null));
        let l = told(&w);
        assert_eq!(l.len(), (out == "different") as usize, "{l:?}");
        if out == "different" { assert_eq!(l[0], format!("[marketdata] KR:005930.EQ 1d 2026-12-29 the close differs from the second source: saved 900 · naver_minute {px} — see which one is right. If the saved one is wrong, add a line for that day to config/corrected_bars.txt (docs/DEVELOPMENT.md)")) }
        for h in 1..12 { at(done(d) + h * H); assert!(go(&w).is_empty() && told(&w).is_empty(), "once") }
        let s = w.stat(&key(ID, "1d"));
        assert!(stored(&w) == 900.0 && s["errors"] == 0 && s["stale"] == false && s["last_error"] == "", "{s}");
    }
}

/// Every answer that is no price of that very close: shown as not compared with its reason, asked four times that evening with growing gaps, never told for one day, and nothing about the bars changes.
#[test]
fn what_is_no_answer_is_not_compared_and_holds_nothing_up() {
    let d = dec(29);
    let cases: [(&str, Raw); 14] = [
        ("HTTP 500", Raw { status: 500, body: b"{}".to_vec(), ..Default::default() }), ("HTTP 404", Raw { status: 404, body: b"no".to_vec(), ..Default::default() }), ("timed out", Raw { err: "timed out".into(), ..Default::default() }),
        ("HTTP 429", Raw { status: 429, retry_after: Some(300), ..Default::default() }), ("empty answer", ok(json!([]))), ("unknown shape", ok(json!({"message": "x"}))), ("HTTP 200", Raw { status: 200, body: b"[{\"currentPrice\": NaN}]".to_vec(), ..Default::default() }),
        ("the answer has no value for the close 20261229153000 (2 lines", ok(json!([row(d, "1519", json!(900)), row(d, "1540", json!(900))]))), ("(1 lines, \"20261229195900\"", ok(json!([row(d, "1959", json!(900))]))), ("20261228153000", ok(json!([row(dec(28), "1530", json!(900))]))),
        ("odd closing price 0", ok(json!([row(d, "1530", json!(0))]))), ("odd closing price \"900\"", ok(json!([row(d, "1530", json!("900"))]))), ("odd closing price null", ok(json!([row(d, "1530", Value::Null)]))),
        ("more than one value", ok(json!([row(d, "1530", json!(900)), row(d, "1530", json!(901))]))),
    ];
    for (why, raw) in cases {
        at(done(d));
        let t = Two::default();
        t.says(d, raw);
        let w = t.world("cmp_bad");
        let mut asked = vec![];
        let mut l = vec![];
        while now() < done(dec(30)) { for _ in go(&w) { asked.push((now() - done(d)) / M) } l.extend(told(&w)); at(now() + 5 * M) }
        assert_eq!(asked, [0, 10, 50, 210], "{why}");
        assert_eq!(l, Vec::<String>::new(), "{why}");
        let s = day_of(&w, d);
        assert!(s["outcome"] == "not compared" && s["theirs"].is_null() && s["again_at"].is_null() && s["asked"] == 4 && s["why"].as_str().unwrap().contains(why), "{why}: {s}");
        let s = w.stat(&key(ID, "1d"));
        assert!(stored(&w) == 900.0 && s["errors"] == 0 && s["errors_run"] == 0 && s["stale"] == false && s["last_error"] == "", "{s}");
        // the next session is a new question
        at(done(dec(30)));
        assert_eq!(go(&w), ["202612301530"]);
        assert_eq!((&day_of(&w, dec(30))["outcome"], w.stat(&key(ID, "1d"))["second_source"]["missed_in_a_row"].clone()), (&json!("equal"), json!(0)));
    }
}

#[test]
fn a_late_answer_the_same_evening_counts() {
    at(done(dec(29)));
    let t = Two::default();
    t.says(dec(29), ok(json!([])));
    let w = t.world("cmp_late");
    assert_eq!(go(&w).len(), 1);
    t.price(dec(29), 950.0);
    at(now() + 10 * M);
    assert_eq!(go(&w).len(), 1);
    assert!(day_of(&w, dec(29))["outcome"] == "different" && told(&w).len() == 1);
}

#[test]
fn the_exam_day_is_asked_at_its_own_close() {
    let d = day(2026, 11, 19);
    at(close(dec(1)));
    let t = Two::default();
    t.says(d, ok(json!([row(d, "1530", json!(700)), row(d, "1630", json!(900))])));
    let x = Place::Kr.stocks().unwrap().second_source().unwrap();
    assert_eq!(x.by.read(&serde_json::from_slice(&t.answer(&x.by.url("005930", close(d))).body).unwrap(), close(d)), Ok(900.0));
}

/// Nobody traded: our bar has no volume. A price the second source does have is compared, none is not held against the check.
#[test]
fn halted_days_say_nothing_about_the_check() {
    let l = sessions(dec(14), dec(24));
    at(done(l[0]));
    let t = Two::default();
    for d in &l[1..] { t.first.lock().unwrap().insert(*d, (900.0, 0)); t.says(*d, ok(json!([]))) }
    let w = t.world("cmp_halt");
    for d in &l { at(done(*d)); go(&w); for m in [10, 50, 210] { at(done(*d) + m * M); go(&w); } assert!(told(&w).is_empty()) }
    let s = day_of(&w, l[8]);
    assert!(l.len() == 9 && s["outcome"] == "not compared" && s["no_trade"] == true && s["why"].as_str().unwrap().contains("a day without trades") && w.stat(&key(ID, "1d"))["second_source"]["missed_in_a_row"] == 0, "{s}");
    t.first.lock().unwrap().insert(dec(28), (900.0, 0));      // the source repeats the day before without a volume although there was trading: one of its known faults
    t.price(dec(28), 930.0);
    at(done(dec(28)));
    go(&w);
    assert!(day_of(&w, dec(28))["outcome"] == "different" && told(&w).len() == 1);
}

/// After a split the second source may give an old day in either unit. The split day itself is in the new unit for both.
#[test]
fn a_split_is_never_a_false_alarm() {
    // (ratio, what the other says about the day before, outcome): asked two days late, after the split
    for (ratio, old, out) in [(2.0, 900.0, "equal"), (2.0, 450.0, "not compared"), (1.2, 750.0, "not compared"), (1.2, 899.0, "equal"), (50.0, 18.0, "not compared")] {
        at(done(dec(23)));
        let t = Two::default();
        let w = t.world("cmp_split");
        go(&w);
        t.splits.lock().unwrap().push((dec(28), ratio));
        t.first.lock().unwrap().insert(dec(28), (900.0 / ratio, 5));
        t.price(dec(28), 900.0 / ratio);
        t.price(dec(24), old);
        at(done(dec(28)));
        let w = t.again(w, None);
        assert_eq!(go(&w), ["202612281530", "202612241530"], "the newest first");
        let s = day_of(&w, dec(24));
        assert_eq!((&s["outcome"], &s["ours"], s["why"].as_str().unwrap().contains("unit")), (&json!(out), &json!(900.0), out != "equal"), "{ratio} {old}");
        assert!(day_of(&w, dec(28))["outcome"] == "equal" && told(&w).is_empty());
    }
    // on the day of the split both are in the new unit: another price is another price
    at(done(dec(24)));
    let t = Two::default();
    let w = t.world("cmp_split_day");
    go(&w);
    t.splits.lock().unwrap().push((dec(28), 2.0));
    t.first.lock().unwrap().insert(dec(28), (450.0, 5));
    t.price(dec(28), 500.0);
    at(done(dec(28)));
    go(&w);
    let l = told(&w);
    assert!(day_of(&w, dec(28))["outcome"] == "different" && l.len() == 1 && l[0].contains("saved 450 · naver_minute 500"), "{l:?}");
    // a split our source does not know (yet): a ratio no day's trading makes. The largest move of a day is no split
    for (px, out) in [(450.0, "not compared"), (1800.0, "not compared"), (600.0, "not compared"), (630.0, "different"), (1280.0, "different")] {
        at(done(dec(29)));
        let t = Two::default();
        t.price(dec(29), px);
        let w = t.world("cmp_unit");
        assert_eq!(go(&w).len(), 1);
        let s = day_of(&w, dec(29));
        assert_eq!((&s["outcome"], &s["theirs"], told(&w).len()), (&json!(out), &json!(px), (out == "different") as usize));
    }
}

#[test]
fn a_restart_neither_asks_nor_tells_again() {
    at(done(dec(29)));
    let t = Two::default();
    t.price(dec(29), 950.0);
    let w = t.world("cmp_restart");
    assert_eq!((go(&w).len(), told(&w).len()), (1, 1));
    for _ in 0..3 { at(now() + M) }
    let mut w = w;
    for _ in 0..2 {
        w = t.again(w, None);
        assert!(go(&w).is_empty() && told(&w).is_empty() && told(&w).is_empty() && day_of(&w, dec(29))["outcome"] == "different");
        at(now() + H);
    }
    // stopped before anybody was told: then it is told
    at(done(dec(30)));
    t.price(dec(30), 950.0);
    go(&w);
    w = t.again(w, None);
    assert!(go(&w).is_empty());
    let l = told(&w);
    assert!(l.len() == 1 && l[0].contains("2026-12-30"), "{l:?}");
    // between two asks: the count and the gap go on
    let d = day(2027, 1, 4);
    at(done(d));
    t.says(d, ok(json!([])));
    assert_eq!(go(&w).len(), 1);
    w = t.again(w, None);
    at(done(d) + 10 * M - 1);
    assert!(go(&w).is_empty());
    at(done(d) + 10 * M);
    assert_eq!((go(&w).len(), &day_of(&w, d)["asked"]), (1, &json!(2)));
}

/// The outbox could not be written: what stands is told again, as with every other alert.
#[test]
fn an_alert_that_could_not_be_left_is_repeated() {
    at(done(dec(29)));
    let t = Two::default();
    t.price(dec(29), 950.0);
    let w = t.world("cmp_outbox");
    go(&w);
    std::fs::write(w.d.join("alert_outbox"), "in the way").unwrap();
    let l = told(&w);
    w.s.send(&l);
    std::fs::remove_file(w.d.join("alert_outbox")).unwrap();
    assert_eq!(told(&w), l);
    assert!(l.len() == 1 && told(&w).is_empty());
}

/// The service was down for days: each is compared if the second source still has it, else it says so — at the first ask, a lost day does not come back. An error is not "lost".
#[test]
fn days_missed_while_it_was_down() {
    at(done(dec(21)));
    let t = Two::default();
    let w = t.world("cmp_down");
    go(&w);
    t.says(dec(22), ok(json!([])));
    t.price(dec(23), 950.0);
    t.says(dec(24), Raw { status: 500, ..Default::default() });
    at(done(dec(28)));
    let w = t.again(w, None);
    assert_eq!(go(&w), ["202612281530", "202612241530"], "two a minute");
    at(now() + M);
    assert_eq!(go(&w), ["202612231530", "202612221530"]);
    let s = |d: i64| { let s = day_of(&w, dec(d)); (s["outcome"].as_str().unwrap().to_string(), s["again_at"].is_null()) };
    assert_eq!([21, 22, 23, 24, 28].map(s), [("equal".into(), true), ("not compared".into(), true), ("different".into(), true), ("not compared".into(), false), ("equal".into(), true)]);
    let l = told(&w);
    assert!(l.len() == 1 && l[0].contains("2026-12-23"), "a missed day that differs is told: {l:?}");
    t.price(dec(24), 900.0);
    at(now() + 10 * M);
    assert_eq!((go(&w), s(24).0), (vec!["202612241530".to_string()], "equal".into()));
    // months: only the last ten sessions are looked at
    at(done(day(2027, 3, 31)));
    let w = t.again(w, None);
    assert_eq!(go(&w), ["202703311530", "202703301530"], "two a minute");
    for _ in 0..12 { at(now() + M); go(&w); }
    let l = w.stat(&key(ID, "1d"))["second_source"]["days"].as_array().unwrap().clone();
    assert!(l.len() == 10 && l[9]["day"] == "2027-03-31" && l.iter().all(|x| x["outcome"] == "equal"), "{l:?}");
}

/// Our own source skipped a session and went on: there is nothing to compare, and nobody is asked.
#[test]
fn a_session_without_a_stored_bar() {
    at(done(dec(23)));
    let hole = Arc::new(Mutex::new(false));
    let (t, h) = (Two::default(), hole.clone());
    let t2 = t.clone();
    let w = world("cmp_hole", &[(ID, "1d")], None, |c| cfg(c, None), move |u| {
        let r = t2.answer(u);
        if u.contains("/minute?") || !*h.lock().unwrap() { return r }
        let mut v: Value = serde_json::from_slice(&r.body).unwrap();
        let q = &mut v["chart"]["result"][0];
        let i = q["timestamp"].as_array().unwrap().iter().position(|x| *x == dec(24) * 86_400).unwrap();
        for p in ["/timestamp", "/indicators/quote/0/open", "/indicators/quote/0/high", "/indicators/quote/0/low", "/indicators/quote/0/close", "/indicators/quote/0/volume", "/indicators/adjclose/0/adjclose"] { q.pointer_mut(p).unwrap().as_array_mut().unwrap().remove(i); }
        ok(v)
    });
    go(&w);
    *hole.lock().unwrap() = true;
    at(done(dec(24)));
    assert_eq!(go(&w), Vec::<String>::new(), "not before our bar is stored");
    at(done(dec(28)));
    assert_eq!(go(&w), ["202612281530"]);
    let s = day_of(&w, dec(24));
    assert!(s["outcome"] == "not compared" && s["ours"].is_null() && s["why"] == "no saved bar" && s["asked"] == 0, "{s}");
}

#[test]
fn five_sessions_without_a_comparison_are_told_once_and_the_recovery_too() {
    let l = [21, 22, 23, 24, 28, 29, 30].map(dec);
    at(done(dec(18)));
    let t = Two::default();
    let mut w = t.world("cmp_dead");
    go(&w);
    *t.down.lock().unwrap() = Some(Raw { status: 429, retry_after: Some(120), ..Default::default() });
    let mut all = vec![];
    for (i, d) in l.iter().enumerate() {
        if i == 5 { w = t.again(w, None) }      // a restart in the middle does not tell it again
        for m in [0, 10, 50, 210] { at(done(*d) + m * M); go(&w); all.extend(told(&w).into_iter().map(|a| (iso(*d), a))) }
        let s = w.stat(&key(ID, "1d"))["second_source"].clone();
        assert_eq!((&s["missed_in_a_row"], &s["dead"]), (&json!(i + 1), &json!(i >= 4)), "{d}");
        assert!(stored(&w) == 900.0 && w.stat(&key(ID, "1d"))["errors"] == 0);
    }
    assert!(all.len() == 1 && all[0].0 == "2026-12-28" && all[0].1.starts_with("[marketdata] KR:005930.EQ 1d not compared with the second source for 5 sessions or more in a row — the comparison has stopped, look into it. Last reason: HTTP 429"), "{all:?}");
    *t.down.lock().unwrap() = None;
    let d = day(2027, 1, 4);
    at(done(d));
    go(&w);
    assert_eq!((told(&w), told(&w), &w.stat(&key(ID, "1d"))["second_source"]["dead"]), (vec!["[marketdata] KR:005930.EQ 1d cleared: second source".to_string()], vec![], &json!(false)));
    // a door that never opens: the day is never asked for, and that is no comparison either
    at(done(dec(18)));
    let t = Two::default();
    *t.down.lock().unwrap() = Some(Raw { status: 429, retry_after: Some(40 * 86_400), ..Default::default() });
    let w = t.world("cmp_shut");
    let mut n = 0;
    for d in l { at(done(d)); n += go(&w).len(); all.extend(told(&w).into_iter().map(|a| (iso(d), a))) }
    assert!(n == 1 && all.len() == 2 && all[1].0 == "2026-12-29" && all[1].1.contains("not asked yet"), "{n} {all:?}");
}

/// A day of the table of corrected bars is compared with the corrected close. A line added after a difference ends it without another question.
#[test]
fn a_corrected_day_is_compared_with_the_corrected_value() {
    let line = |px: i64| format!("{ID} 2026-12-29 | {px} {px} {px} {px} 5 | 900 900 900 900 | http://x");
    at(done(dec(28)));
    let t = Two::default();
    t.price(dec(29), 950.0);
    let w = t.world("cmp_table");
    go(&w);
    let w = t.again(w, Some(&line(950)));
    at(done(dec(29)));
    go(&w);
    assert_eq!((stored(&w), &day_of(&w, dec(29))["outcome"], told(&w).len()), (json!(950.0), &json!("equal"), 0));
    // the bar was stored and told as different first; the store keeps it until the rebuild
    let t = Two::default();
    t.price(dec(29), 950.0);
    let w = t.world("cmp_table_late");
    assert_eq!((go(&w).len(), told(&w).len()), (1, 1));
    let w = t.again(w, Some(&line(940)));
    assert!(day_of(&w, dec(29))["outcome"] == "different" && day_of(&w, dec(29))["ours"] == 940.0 && told(&w).is_empty(), "another value that differs is the same alert");
    let w = t.again(w, Some(&line(950)));
    assert!(go(&w).is_empty() && told(&w).is_empty());
    let s = day_of(&w, dec(29));
    assert_eq!((stored(&w), &s["outcome"], &s["ours"], &s["theirs"]), (json!(900.0), &json!("equal"), &json!(950.0), &json!(950.0)));
    // the record is lost: the day is compared anew, with the line and not with the bar the store still has
    std::fs::remove_file(w.d.join("market/second_source.json")).unwrap();
    let w = t.again(w, Some(&line(950)));
    assert_eq!((go(&w).len(), &day_of(&w, dec(29))["ours"], &day_of(&w, dec(29))["outcome"], stored(&w)), (1, &json!(950.0), &json!("equal"), json!(900.0)));
    // still being asked when the line came
    let t = Two::default();
    t.says(dec(29), ok(json!([])));
    let w = t.world("cmp_table_wait");
    go(&w);
    let w = t.again(w, Some(&line(950)));
    t.price(dec(29), 950.0);
    at(now() + 10 * M);
    go(&w);
    assert_eq!(day_of(&w, dec(29))["outcome"], "equal");
}

#[test]
fn a_record_that_cannot_be_read_or_written_is_told() {
    let out = |w: &World| std::fs::read_dir(w.d.join("alert_outbox")).map_or(String::new(), |l| l.map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap()).collect());
    let good = r#"{"KR:005930.EQ":{"20816":{"again_at":null,"asked":1,"day":"2026-12-29","no_trade":false,"ours":900.0,"outcome":"equal","theirs":900.0,"told":false,"why":""}}}"#;
    for (text, broken) in [(good, false), ("", true), ("[]", true), ("{\"KR:005930.EQ\"", true), (&good.replace("\"equal\"", "\"fine\""), true), (&good.replace("20816", "x"), true), (&good.replace("\"theirs\":900.0", "\"theirs\":null"), true), (&good.replace("\"theirs\":900.0", "\"theirs\":-1"), true), (&good.replace("\"asked\":1,", ""), true)] {
        at(done(dec(29)));
        let t = Two::default();
        let w = t.world("cmp_file");
        w.step();      // the bar only
        let p = w.d.join("market/second_source.json");
        assert!(!p.exists());
        std::fs::write(&p, text).unwrap();
        let w = t.again(w, None);
        assert_eq!((go(&w).len(), out(&w).contains("second_source.json")), (broken as usize, broken), "{text}");
        assert!(day_of(&w, dec(29))["outcome"] == "equal" && stored(&w) == 900.0);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), good);
    }
    at(done(dec(29)));
    let t = Two::default();
    let w = t.world("cmp_write");
    std::fs::create_dir(w.d.join("market/second_source.json")).unwrap();
    let w = t.again(w, None);
    assert!(out(&w).contains("second_source.json"));
    go(&w);
    let l = told(&w);
    assert!(l.len() == 1 && l[0].starts_with("[marketdata] record of comparisons with the second source could not be saved — ") && day_of(&w, dec(29))["outcome"] == "equal" && told(&w).is_empty(), "{l:?}");
    std::fs::remove_dir(w.d.join("market/second_source.json")).unwrap();
    told(&w);
    assert_eq!((told(&w), told(&w)), (vec!["[marketdata] record of comparisons with the second source cleared: records".to_string()], vec![]));
}

/// While the second source keeps us waiting, bars go on being asked for and stored; and a market without one is never asked.
#[test]
fn the_collection_does_not_wait_for_it() {
    at(done(dec(29)));
    let t = Two::default();
    let w = t.world("cmp_wait");
    w.step();
    let held: Vec<Job> = w.s.plan(now());
    assert!(matches!(held[..], [Job::Second(..)]));
    at(now() + 10 * M);
    assert!(w.s.plan(now()).is_empty(), "it is due again, but the first question is still out");
    at(done(dec(30)));
    let next = w.s.plan(now());
    assert!(matches!(next[..], [Job::Stock(..)]), "one question at a time to the second source, and the bar of the next day meanwhile");
    for j in next.into_iter().chain(held) { w.s.work(j) }
    assert!(stored(&w) == 900.0 && w.bars(&key(ID, "1d")).last().unwrap()[0] == cal().session(dec(30)).unwrap().0 && go(&w) == ["202612301530"]);
    assert_eq!(day_of(&w, dec(29))["outcome"], "equal");
    let us = Place::Us.stocks().unwrap();
    assert!(us.second_source().is_none());
    let t0 = us.calendar().session(dec(24)).unwrap().1 + us.calendar().final_after();
    at(t0);
    let w = world("cmp_us", &[("US:XLE.EQ", "1d")], None, |c| c, |u| { assert!(!u.contains("naver"), "{u}"); let open = |d: i64| Place::Us.stocks().unwrap().calendar().session(dec(d)).unwrap().0 / 1000;
        ok(json!({"chart": {"error": null, "result": [{"meta": {"symbol": "XLE", "currency": "USD", "dataGranularity": "1d", "exchangeTimezoneName": "America/New_York"}, "timestamp": [open(23), open(24)],
            "indicators": {"quote": [{"open": [9.0, 9.0], "high": [9.0, 9.0], "low": [9.0, 9.0], "close": [9.0, 9.0], "volume": [5, 5]}], "adjclose": [{"adjclose": [9.0, 9.0]}]}}]}})) });
    assert!(go(&w).is_empty() && w.stat(&key("US:XLE.EQ", "1d"))["last_closed"] == us.calendar().session(dec(24)).unwrap().0 && w.stat(&key("US:XLE.EQ", "1d"))["second_source"].is_null());
    told(&w);
    assert!(!w.d.join("market/second_source.json").exists());
}
