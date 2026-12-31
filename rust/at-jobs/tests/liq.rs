//! Record of liquidations: amounts · paging · received twice is one row · going on after a stop · symbols that failed and spans past a day · cut-off files.
use at_jobs::daily::{append, last_alive, mark, read, Cell, Row};
use at_jobs::liq::{cols, key, parse, Liq, Swept};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const MIN: i64 = 60_000;
const T: i64 = 1_798_243_200_000 + 600 * MIN;      // 2026-12-26 10:00 UTC
fn dir(n: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("at_liq_{n}_{}", std::process::id())).join("liquidations");
    std::fs::remove_dir_all(d.parent().unwrap()).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn detail(ts: i64, px: &str, sz: &str) -> Value { json!({"bkPx": px, "sz": sz, "side": "buy", "posSide": "short", "ts": ts.to_string()}) }
/// Fake exchange: times of liquidations per symbol. One page = `page` of them from the newest, only those before `after`.
struct Okx { ev: HashMap<&'static str, Vec<(i64, &'static str)>>, page: usize, down: Vec<&'static str>, limited: u32, asked: Vec<String> }
fn okx(ev: &[(&'static str, Vec<(i64, &'static str)>)]) -> RefCell<Okx> { RefCell::new(Okx { ev: ev.iter().cloned().collect(), page: 100, down: vec![], limited: 0, asked: vec![] }) }
fn answer(x: &RefCell<Okx>, url: &str) -> (u16, String, Option<f64>) {
    let mut x = x.borrow_mut();
    x.asked.push(url.into());
    let ok = |v: Value| (200, json!({"code": "0", "data": v}).to_string(), None);
    if url.contains("/instruments?") { return ok(x.ev.keys().map(|f| json!({"instId": format!("{f}-SWAP"), "ctVal": "0.1"})).collect()) }
    let arg = |k: &str| url.split(['?', '&']).find_map(|p| p.strip_prefix(k)).map(String::from);
    let fam = arg("instFamily=").unwrap();
    if x.limited > 0 { x.limited -= 1; return (429, "{\"code\":\"50011\"}".into(), Some(0.7)) }
    if x.down.contains(&&fam[..]) { return (0, String::new(), None) }
    let after: i64 = arg("after=").map_or(i64::MAX, |a| a.parse().unwrap());
    let mut l: Vec<_> = x.ev[&fam[..]].iter().filter(|e| e.0 < after).cloned().collect();
    l.sort_by_key(|e| -e.0);
    l.truncate(x.page);
    ok(if l.is_empty() { json!([]) } else { json!([{"instId": format!("{fam}-SWAP"), "details": l.iter().map(|(t, sz)| detail(*t, "2", sz)).collect::<Vec<_>>()}]) })
}
fn sweep(l: &mut Liq, x: &RefCell<Okx>, now: i64) -> Swept { l.sweep(&|| now, &|u| u.iter().map(|u| answer(x, u)).collect(), &|_| {}, &|| false).unwrap() }
fn rows(d: &Path, day: &str) -> Vec<Row> { read(&d.join(format!("liq_{day}.parquet")), &cols()).unwrap() }
fn times(d: &Path, day: &str) -> Vec<i64> { rows(d, day).iter().map(|r| if let Cell::I(t) = r[0] { t } else { 0 }).collect() }
fn status(d: &Path) -> Value { serde_json::from_slice(&std::fs::read(d.join("collector_status.json")).unwrap()).unwrap() }

#[test]
fn amounts_in_coins_and_dollars() {
    let ct = HashMap::from([("SOL-USDT-SWAP".to_string(), 0.1), ("BTC-USD-SWAP".into(), 100.0), ("ETH-USDC-SWAP".into(), 0.001)]);
    let one = |inst: &str, px: &str, sz: &str| parse(&json!([{"instId": inst, "details": [detail(5, px, sz)]}]), &ct).0.pop();
    let s = |x: &str| Cell::S(x.into());
    assert_eq!(one("SOL-USDT-SWAP", "140.5", "170").unwrap(), [Cell::I(5), s("okx"), s("SOLUSDT"), s("buy"), s("short"), Cell::F(140.5), Cell::F(17.0), Cell::F(17.0 * 140.5), s("rest")]);
    // Inverse is USD per contract — multiplied by the price again it would be 60,000 times too large (#517)
    assert_eq!(one("BTC-USD-SWAP", "62884.10", "270.9").unwrap()[5..8], [Cell::F(62884.10), Cell::F(270.9 * 100.0 / 62884.10), Cell::F(270.9 * 100.0)]);
    assert_eq!(one("ETH-USDC-SWAP", "1661.72", "2").unwrap()[2..8], [s("ETHUSDC"), s("buy"), s("short"), Cell::F(1661.72), Cell::F(2.0 * 0.001), Cell::F(2.0 * 0.001 * 1661.72)]);
    assert!(one("NEW-USDT-SWAP", "2", "3").is_none());      // with an unknown contract size it is not written as 0 dollars
    assert!(one("SOL-USDT-SWAP", "0", "1").is_none() && one("SOL-USDT-SWAP", "1", "").is_none());
}

#[test]
fn pages_back_to_the_last_time_and_keeps_one_of_each() {
    let d = dir("pages");
    mark(&d, T / MIN - 60, T / MIN - 60).unwrap();      // it was alive until an hour ago
    let mut ev: Vec<_> = (0..23).map(|i| (T - i * 3 * MIN, "5")).collect();
    ev.extend([(T - 9 * MIN, "7"), (T - 9 * MIN, "8"), (T - 9 * MIN, "9"), (T - 9 * MIN, "10"), (T - 100 * MIN, "1")]);      // more in the same millisecond than a page holds
    let x = okx(&[("A-USDT", ev), ("B-USDT", vec![])]);
    x.borrow_mut().page = 5;
    let mut l = Liq::open(&d, T);
    assert_eq!(sweep(&mut l, &x, T).new, 27);      // with 10 minutes of overlap — the one from 100 minutes ago is left out
    assert_eq!(sweep(&mut l, &x, T + 5 * MIN).new, 0);
    // Started again: 0 duplicates. The same fill written by the old websocket (only src differs) is one row too
    let mut ws = parse(&json!([{"instId": "A-USDT-SWAP", "details": [detail(T + MIN, "2", "5")]}]), &HashMap::from([("A-USDT-SWAP".to_string(), 0.1)])).0;
    ws[0][8] = Cell::S("ws".into());
    append(&d, "liq", &cols(), ws, &key).unwrap();
    x.borrow_mut().ev.get_mut("A-USDT").unwrap().extend([(T + MIN, "5"), (T + 2 * MIN, "5")]);
    let mut l = Liq::open(&d, T + 6 * MIN);
    assert_eq!(sweep(&mut l, &x, T + 6 * MIN).new, 1);
    let r = rows(&d, "20261226");
    assert_eq!(r.len(), 29);
    assert_eq!(r.iter().filter(|r| r[8] == Cell::S("ws".into())).count(), 1);
    let s = status(&d);
    assert_eq!((&s["total_today"], &s["last_event_ts"], &s["behind"]), (&json!(29), &json!(T + 2 * MIN), &json!({})));
}

#[test]
fn quiet_minutes_are_filled_and_a_long_stop_is_written_down() {
    let d = dir("gap");
    let x = okx(&[("A-USDT", vec![(T, "1")])]);
    let mut l = Liq::open(&d, T);
    sweep(&mut l, &x, T);
    sweep(&mut l, &x, T + 5 * MIN);
    assert_eq!(std::fs::read_to_string(d.join("alive_20261226.txt")).unwrap(), "10:00\n10:01\n10:02\n10:03\n10:04\n10:05\n");
    assert!(!d.join("backfill_log.jsonl").exists());
    std::fs::write(d.join("backfill_log.jsonl"), "{\"since\": \"cut").unwrap();
    // Stopped for two hours = fetch and write that stretch again (the minutes alive stay empty)
    x.borrow_mut().ev.get_mut("A-USDT").unwrap().push((T + 60 * MIN, "2"));
    let mut l = Liq::open(&d, T + 125 * MIN);
    assert_eq!(sweep(&mut l, &x, T + 125 * MIN).new, 1);
    assert!(std::fs::read_to_string(d.join("alive_20261226.txt")).unwrap().ends_with("10:05\n12:05\n"));
    let log = std::fs::read_to_string(d.join("backfill_log.jsonl")).unwrap();
    let e: Value = serde_json::from_str(log.lines().nth(1).unwrap()).unwrap();
    assert_eq!(e, json!({"since": "2026-12-26T10:05:00+00:00", "until": "2026-12-26T12:05:00+00:00", "rows": 1, "failed": [], "ok": true}));
    // Past a day there is a stretch that cannot be had
    let mut l = Liq::open(&d, T + 125 * MIN + 30 * 60 * MIN);
    let s = sweep(&mut l, &x, T + 125 * MIN + 30 * 60 * MIN);
    assert_eq!(s.lost, Some((T + 125 * MIN, T + 125 * MIN + 370 * MIN)));
    let e: Value = serde_json::from_str(std::fs::read_to_string(d.join("backfill_log.jsonl")).unwrap().lines().last().unwrap()).unwrap();
    assert_eq!((&e["lost"], &e["ok"]), (&json!(["2026-12-26T12:05:00+00:00", "2026-12-26T18:15:00+00:00"]), &json!(false)));
    // A new listing after running for more than a day is not an empty stretch
    let now = T + 80 * 60 * MIN;
    let mut l = Liq::open(&dir("new"), T);
    sweep(&mut l, &x, T);
    for k in 1..=5 { sweep(&mut l, &x, T + k * 16 * 60 * MIN); }
    x.borrow_mut().ev.insert("NEW-USDT", vec![(now + MIN, "1")]);
    let s = sweep(&mut l, &x, now + 5 * MIN);
    assert_eq!((s.new, s.lost), (1, None));
}

#[test]
fn a_family_that_fails_is_caught_up_later() {
    let d = dir("behind");
    let x = okx(&[("A-USDT", vec![]), ("B-USDT", vec![]), ("C-USDT", vec![])]);
    let mut l = Liq::open(&d, T);
    sweep(&mut l, &x, T);
    x.borrow_mut().down = vec!["B-USDT"];
    for f in ["A-USDT", "B-USDT"] { x.borrow_mut().ev.insert(f, vec![(T + MIN, "1")]); }
    let s = sweep(&mut l, &x, T + 5 * MIN);
    assert_eq!((s.new, s.failed), (1, vec!["B-USDT".to_string()]));
    assert_eq!(status(&d)["behind"], json!({"B-USDT": T}));
    sweep(&mut l, &x, T + 60 * MIN);
    assert!(!d.with_file_name("alert_outbox").exists());
    sweep(&mut l, &x, T + 200 * MIN);
    sweep(&mut l, &x, T + 205 * MIN);
    assert_eq!(std::fs::read_dir(d.with_file_name("alert_outbox")).unwrap().count(), 1);      // tells once before the day is over
    // Started again, it goes on from what was failing
    x.borrow_mut().down.clear();
    let mut l = Liq::open(&d, T + 210 * MIN);
    assert_eq!(sweep(&mut l, &x, T + 210 * MIN).new, 1);
    assert_eq!((status(&d)["behind"].clone(), times(&d, "20261226")), (json!({}), vec![T + MIN, T + MIN]));
    // A round in which almost everything failed was not alive
    let before = last_alive(&d);
    x.borrow_mut().down = vec!["A-USDT", "B-USDT", "C-USDT"];
    assert_eq!(sweep(&mut l, &x, T + 215 * MIN).failed.len(), 3);
    assert_eq!(last_alive(&d), before);
}

#[test]
fn waits_when_told_and_asks_again() {
    let (d, x, waits) = (dir("limit"), okx(&[("A-USDT", vec![(T, "1")])]), RefCell::new(vec![]));
    x.borrow_mut().limited = 2;
    let s = Liq::open(&d, T).sweep(&|| T, &|u| u.iter().map(|u| answer(&x, u)).collect(), &|s| waits.borrow_mut().push(s), &|| false).unwrap();
    assert_eq!((s.new, s.failed.len(), waits.into_inner()), (1, 0, vec![0.7, 0.7]));
    // With the connection lost it does not wait for the remaining symbols one by one
    let names: Vec<&'static str> = (0..60).map(|i| &*Box::leak(format!("N{i:02}-USDT").into_boxed_str())).collect();
    let x = okx(&names.iter().map(|n| (*n, vec![])).collect::<Vec<_>>());
    x.borrow_mut().down = names;
    assert_eq!(sweep(&mut Liq::open(&dir("dead"), T), &x, T).failed.len(), 60);
    assert_eq!(x.borrow().asked.len(), 1 + 25);
}

#[test]
fn broken_files_do_not_stop_it() {
    let d = dir("broken");
    let x = okx(&[("A-USDT", vec![(T, "1")])]);
    std::fs::write(d.join("liq_20261226.parquet"), "PAR1 cut while writing").unwrap();
    std::fs::write(d.join("alive_20261226.txt"), "09:57\n09:58\n09:5").unwrap();
    std::fs::write(d.join("collector_status.json"), "{\"last").unwrap();
    assert_eq!(last_alive(&d).unwrap(), Some(T / MIN - 2));
    let mut l = Liq::open(&d, T);
    assert_eq!(sweep(&mut l, &x, T).new, 1);
    assert_eq!(std::fs::read_to_string(d.join("alive_20261226.txt")).unwrap(), "09:57\n09:58\n09:59\n10:00\n");
    assert_eq!(std::fs::read(d.join("liq_20261226.parquet.broken0")).unwrap(), "PAR1 cut while writing".as_bytes());      // it is not thrown away
    assert_eq!(std::fs::read_dir(d.with_file_name("alert_outbox")).unwrap().count(), 1);      // tells that a day's file was moved aside
    // Written again and again it is there once; the last minute is that of the latest day
    mark(&d, T / MIN - 1, T / MIN + 1).unwrap();
    assert_eq!(std::fs::read_to_string(d.join("alive_20261226.txt")).unwrap(), "09:57\n09:58\n09:59\n10:00\n10:01\n");
    mark(&d, T / MIN - 1440, T / MIN - 1440).unwrap();
    assert_eq!(last_alive(&d).unwrap(), Some(T / MIN + 1));
    // Rows past midnight go to the file of their day
    let n = 1_798_243_200_000 + 1440 * MIN;
    let x = okx(&[("A-USDT", vec![(n - 1, "1"), (n, "1")])]);
    sweep(&mut Liq::open(&d, n), &x, n);
    assert_eq!((times(&d, "20261226"), times(&d, "20261227")), (vec![T, n - 1], vec![n]));
}

/// An answer with odd values is not 'no liquidations', and when it is unknown how far it got, a whole day is fetched again.
#[test]
fn odd_answers_and_lost_place() {
    let d = dir("odd");
    let x = okx(&[("A-USDT", vec![(T, "none")]), ("B-USDT", vec![(T, "1"), (T - 1, "none")])]);
    let s = sweep(&mut Liq::open(&d, T), &x, T);
    assert_eq!((s.new, s.failed), (1, vec!["A-USDT".to_string()]));
    assert_eq!(status(&d)["behind"], json!({"A-USDT": T}));
    // The state file (B failing for 20 hours) is broken → started again, it fetches those 20 hours too
    let d = dir("place");
    let x = okx(&[("B-USDT", vec![(T - 20 * 60 * MIN, "1")])]);
    mark(&d, T / MIN, T / MIN).unwrap();
    std::fs::write(d.join("collector_status.json"), "{\"behind").unwrap();
    assert_eq!(sweep(&mut Liq::open(&d, T), &x, T).new, 1);
    // When not one round succeeds, it tells after three hours, without repeating itself
    let (d, box_) = (dir("stuck"), |d: &Path| std::fs::read_dir(d.with_file_name("alert_outbox")).map_or(0, |l| l.count()));
    let mut l = Liq::open(&d, T);
    for (h, n) in [(1, 0), (4, 1), (5, 1), (17, 2)] { l.stuck(T + h * 60 * MIN, "the list HTTP 503").unwrap(); assert_eq!(box_(&d), n, "{h} hours") }
}

/// With the real curl: even with a broken address each answer goes to its own address.
#[test]
fn many_keeps_each_answer_with_its_address() {
    use std::io::{BufRead, BufReader, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || for c in l.incoming() {
        let mut c = c.unwrap();
        let line = BufReader::new(c.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect::<Vec<_>>().swap_remove(0);
        if line.contains("cut") { continue }
        if line.contains("half") { write!(c, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 99\r\n\r\n[1,2]").unwrap(); continue }
        let (head, body) = if line.contains("busy") { ("429 X\r\nRetry-After: 3", "late") } else { ("200 OK", "{\"a\":1}\n") };
        write!(c, "HTTP/1.1 {head}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    });
    let got = at_jobs::web::many(&["/a", "/cut", "/half", "/busy", "/b"].map(|p| format!("{at}{p}")), 50, 5);
    let (cut, half) = (got[1].1.clone(), got[2].1.clone());
    assert!(cut.contains("mpty reply") && !half.contains("[1,2]"), "{cut} / {half}");      // half a body does not look like a 200
    assert_eq!(got, [(200, "{\"a\":1}\n".into(), None), (0, cut, None), (0, half, None), (429, "late".into(), Some(3.0)), (200, "{\"a\":1}\n".into(), None)]);
    let none = at_jobs::web::many(&[at], 0, 5);      // curl could not run at all
    assert!(none.len() == 1 && none[0].0 == 0 && !none[0].1.is_empty(), "{none:?}");
}

/// Exchanges give refusals as 200 too.
#[test]
fn a_refusal_inside_200_is_an_error() {
    let ask = |b: &'static str| at_jobs::web::json(&|_| Ok((200, b.into())), "u");
    assert!(ask(r#"{"code":"50011","msg":"Too Many Requests","data":[]}"#).unwrap_err().contains("50011"));
    assert!(ask(r#"{"retCode":10006,"retMsg":"rate","result":{}}"#).unwrap_err().contains("10006"));
    for ok in [r#"{"code":"0","data":[]}"#, r#"{"retCode":0,"result":{}}"#, "[]", r#"{"code":"ABC"}"#] { assert!(ask(ok).is_ok(), "{ok}") }
}
