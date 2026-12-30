//! 청산 기록: 금액 계산 · 쪽 넘기기 · 겹쳐 받아도 한 줄 · 멈췄다 이어짐 · 못 받은 종목과 하루 넘긴 구간 · 끊긴 파일.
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
/// 가짜 거래소: 종목마다 청산 시각들. 한 쪽 = 최신부터 page 개, after 보다 앞의 것만.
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
    // 인버스는 계약당 USD — 가격을 다시 곱하면 6만 배가 된다(#517)
    assert_eq!(one("BTC-USD-SWAP", "62884.10", "270.9").unwrap()[5..8], [Cell::F(62884.10), Cell::F(270.9 * 100.0 / 62884.10), Cell::F(270.9 * 100.0)]);
    assert_eq!(one("ETH-USDC-SWAP", "1661.72", "2").unwrap()[2..8], [s("ETHUSDC"), s("buy"), s("short"), Cell::F(1661.72), Cell::F(2.0 * 0.001), Cell::F(2.0 * 0.001 * 1661.72)]);
    assert!(one("NEW-USDT-SWAP", "2", "3").is_none());      // 계약 크기를 모르면 0달러로 적지 않는다
    assert!(one("SOL-USDT-SWAP", "0", "1").is_none() && one("SOL-USDT-SWAP", "1", "").is_none());
}

#[test]
fn pages_back_to_the_last_time_and_keeps_one_of_each() {
    let d = dir("pages");
    mark(&d, T / MIN - 60, T / MIN - 60).unwrap();      // 한 시간 전까지 살아 있었다
    let mut ev: Vec<_> = (0..23).map(|i| (T - i * 3 * MIN, "5")).collect();
    ev.extend([(T - 9 * MIN, "7"), (T - 9 * MIN, "8"), (T - 9 * MIN, "9"), (T - 9 * MIN, "10"), (T - 100 * MIN, "1")]);      // 쪽보다 많은 같은 밀리초
    let x = okx(&[("A-USDT", ev), ("B-USDT", vec![])]);
    x.borrow_mut().page = 5;
    let mut l = Liq::open(&d, T);
    assert_eq!(sweep(&mut l, &x, T).new, 27);      // 10분 겹쳐서 — 100분 전 것은 뺀다
    assert_eq!(sweep(&mut l, &x, T + 5 * MIN).new, 0);
    // 다시 떠도 중복 0. 옛 웹소켓이 적은 같은 체결(src 만 다름)도 한 줄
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
    // 두 시간 멈춤 = 그 사이를 다시 받고 기록한다(살아 있던 분은 비워 둔다)
    x.borrow_mut().ev.get_mut("A-USDT").unwrap().push((T + 60 * MIN, "2"));
    let mut l = Liq::open(&d, T + 125 * MIN);
    assert_eq!(sweep(&mut l, &x, T + 125 * MIN).new, 1);
    assert!(std::fs::read_to_string(d.join("alive_20261226.txt")).unwrap().ends_with("10:05\n12:05\n"));
    let log = std::fs::read_to_string(d.join("backfill_log.jsonl")).unwrap();
    let e: Value = serde_json::from_str(log.lines().nth(1).unwrap()).unwrap();
    assert_eq!(e, json!({"since": "2026-12-26T10:05:00+00:00", "until": "2026-12-26T12:05:00+00:00", "rows": 1, "failed": [], "ok": true}));
    // 하루를 넘기면 못 받는 구간이 생긴다
    let mut l = Liq::open(&d, T + 125 * MIN + 30 * 60 * MIN);
    let s = sweep(&mut l, &x, T + 125 * MIN + 30 * 60 * MIN);
    assert_eq!(s.lost, Some((T + 125 * MIN, T + 125 * MIN + 370 * MIN)));
    let e: Value = serde_json::from_str(std::fs::read_to_string(d.join("backfill_log.jsonl")).unwrap().lines().last().unwrap()).unwrap();
    assert_eq!((&e["lost"], &e["ok"]), (&json!(["2026-12-26T12:05:00+00:00", "2026-12-26T18:15:00+00:00"]), &json!(false)));
    // 하루 넘게 돈 뒤의 새 상장은 빈 구간이 아니다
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
    assert_eq!(std::fs::read_dir(d.with_file_name("alert_outbox")).unwrap().count(), 1);      // 하루가 지나기 전에 한 번 알린다
    // 다시 떠도 못 받던 곳부터
    x.borrow_mut().down.clear();
    let mut l = Liq::open(&d, T + 210 * MIN);
    assert_eq!(sweep(&mut l, &x, T + 210 * MIN).new, 1);
    assert_eq!((status(&d)["behind"].clone(), times(&d, "20261226")), (json!({}), vec![T + MIN, T + MIN]));
    // 거의 다 못 받은 바퀴는 살아 있던 것이 아니다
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
    // 연결이 끊기면 남은 종목을 하나씩 기다리지 않는다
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
    assert_eq!(std::fs::read(d.join("liq_20261226.parquet.broken0")).unwrap(), "PAR1 cut while writing".as_bytes());      // 버리지 않는다
    assert_eq!(std::fs::read_dir(d.with_file_name("alert_outbox")).unwrap().count(), 1);      // 하루치가 옆으로 치워진 것을 알린다
    // 되풀이해 적어도 한 번, 마지막 분은 가장 늦은 날의 것
    mark(&d, T / MIN - 1, T / MIN + 1).unwrap();
    assert_eq!(std::fs::read_to_string(d.join("alive_20261226.txt")).unwrap(), "09:57\n09:58\n09:59\n10:00\n10:01\n");
    mark(&d, T / MIN - 1440, T / MIN - 1440).unwrap();
    assert_eq!(last_alive(&d).unwrap(), Some(T / MIN + 1));
    // 자정을 넘는 줄은 날마다 제 파일로
    let n = 1_798_243_200_000 + 1440 * MIN;
    let x = okx(&[("A-USDT", vec![(n - 1, "1"), (n, "1")])]);
    sweep(&mut Liq::open(&d, n), &x, n);
    assert_eq!((times(&d, "20261226"), times(&d, "20261227")), (vec![T, n - 1], vec![n]));
}

/// 값이 이상한 답은 '청산 없음'이 아니고, 어디까지 받았는지 모르면 하루치를 다시 받는다.
#[test]
fn odd_answers_and_lost_place() {
    let d = dir("odd");
    let x = okx(&[("A-USDT", vec![(T, "none")]), ("B-USDT", vec![(T, "1"), (T - 1, "none")])]);
    let s = sweep(&mut Liq::open(&d, T), &x, T);
    assert_eq!((s.new, s.failed), (1, vec!["A-USDT".to_string()]));
    assert_eq!(status(&d)["behind"], json!({"A-USDT": T}));
    // B 를 20시간째 못 받던 상태 파일이 깨짐 → 다시 떠도 그 20시간을 받는다
    let d = dir("place");
    let x = okx(&[("B-USDT", vec![(T - 20 * 60 * MIN, "1")])]);
    mark(&d, T / MIN, T / MIN).unwrap();
    std::fs::write(d.join("collector_status.json"), "{\"behind").unwrap();
    assert_eq!(sweep(&mut Liq::open(&d, T), &x, T).new, 1);
    // 한 바퀴도 못 돌면 세 시간 뒤부터, 되풀이하지 않고 알린다
    let (d, box_) = (dir("stuck"), |d: &Path| std::fs::read_dir(d.with_file_name("alert_outbox")).map_or(0, |l| l.count()));
    let mut l = Liq::open(&d, T);
    for (h, n) in [(1, 0), (4, 1), (5, 1), (17, 2)] { l.stuck(T + h * 60 * MIN, "the list HTTP 503").unwrap(); assert_eq!(box_(&d), n, "{h} hours") }
}

/// 진짜 curl 로: 끊긴 주소가 있어도 답이 제 주소에 붙는다.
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
    assert!(cut.contains("mpty reply") && !half.contains("[1,2]"), "{cut} / {half}");      // 반쪽 본문이 200 으로 보이지 않는다
    assert_eq!(got, [(200, "{\"a\":1}\n".into(), None), (0, cut, None), (0, half, None), (429, "late".into(), Some(3.0)), (200, "{\"a\":1}\n".into(), None)]);
    let none = at_jobs::web::many(&[at], 0, 5);      // curl 이 아예 못 돌았다
    assert!(none.len() == 1 && none[0].0 == 0 && !none[0].1.is_empty(), "{none:?}");
}

/// 거래소는 거절도 200 으로 준다.
#[test]
fn a_refusal_inside_200_is_an_error() {
    let ask = |b: &'static str| at_jobs::web::json(&|_| Ok((200, b.into())), "u");
    assert!(ask(r#"{"code":"50011","msg":"Too Many Requests","data":[]}"#).unwrap_err().contains("50011"));
    assert!(ask(r#"{"retCode":10006,"retMsg":"rate","result":{}}"#).unwrap_err().contains("10006"));
    for ok in [r#"{"code":"0","data":[]}"#, r#"{"retCode":0,"result":{}}"#, "[]", r#"{"code":"ABC"}"#] { assert!(ask(ok).is_ok(), "{ok}") }
}
