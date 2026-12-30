//! 2차 독립 검수의 재현 시험(고치기 전에는 실패한다)과, 그 고침을 지키는 시험.
mod common;
use at_data::{collect::{Cfg, Job, Svc}, door::{Ask, Door, Raw}, httpd, http};
use common::*;
use serde_json::{json, Value};
use std::sync::{atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering::Relaxed}, Arc, Mutex, OnceLock};
use std::time::Duration;

const BTC: &str = "BINANCE:BTCUSDT.PERP";
const ETH: &str = "BINANCE:ETHUSDT.PERP";
const SOL: &str = "BINANCE:SOLUSDT.PERP";
fn same<T>(x: T) -> T { x }
fn get(w: &World, target: &str) -> (u16, Value) {
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    let query = q.split('&').filter(|x| !x.is_empty()).map(|x| { let (a, b) = x.split_once('=').unwrap(); (a.to_string(), b.to_string()) }).collect();
    let r = http::handle(&w.s, &httpd::Req { method: "GET".into(), path: path.into(), query, headers: vec![], body: vec![], peer: "127.0.0.1".parse().unwrap() });
    let httpd::Body::Bytes(b) = r.body else { panic!() };
    (r.status, serde_json::from_slice(&b).unwrap())
}

/// 결함 1 — /funding: 정산이 없는 구간(빈 목록 = 정상 답)을 한 번 물으면, 같은 종목의 다른 구간 질문이 502 로 거절된다.
/// 원본(service.py funding)은 둘 다 200. 김프 엔진은 보유 중 "진입~지금"(8시간 안이면 빈 목록)과 "최근 이틀"(마지막 요율)을 같은 종목에 묻는다.
#[test]
fn an_empty_funding_window_does_not_refuse_the_next_funding_question() {
    let last = T0 - 4 * H;      // 마지막 정산
    let w = world("fund", &[(BTC, "1h")], Some(T0), same, move |u| {
        if !u.contains("fundingRate") { return good(u) }
        let (a, b) = (int(u, "startTime").unwrap(), int(u, "endTime").unwrap());
        ok(if a <= last && last <= b { json!([{"symbol": "SOLUSDT", "fundingTime": last, "fundingRate": "0.0001"}]) } else { json!([]) })
    });
    at(T0);
    let held = format!("/funding?inst_id={SOL}&start={}&end={T0}", T0 - H);              // 진입 1시간째: 정산 없음
    let two_days = format!("/funding?inst_id={SOL}&start={}&end={T0}", T0 - 2 * D);      // 마지막으로 정산된 요율
    assert_eq!(get(&w, &held), (200, json!({"events": []})));
    assert_eq!(get(&w, &two_days), (200, json!({"events": [[last, 0.0001]]})), "right after a question for an empty span, another span of the same symbol is rejected");
}

/// 같은 결함이 풀리지 않고 커진다: 5초마다 두 질문을 1분 동안 — 원본은 24번 모두 200.
#[test]
fn a_held_position_keeps_getting_its_funding_answers() {
    let last = T0 - 4 * H;
    let w = world("fund2", &[(BTC, "1h")], Some(T0), same, move |u| {
        if !u.contains("fundingRate") { return good(u) }
        let (a, b) = (int(u, "startTime").unwrap(), int(u, "endTime").unwrap());
        ok(if a <= last && last <= b { json!([{"symbol": "SOLUSDT", "fundingTime": last, "fundingRate": "0.0001"}]) } else { json!([]) })
    });
    let mut refused = 0;
    for i in 0..12 {
        at(T0 + i * 5_000);
        for from in [now() - H, now() - 2 * D] { if get(&w, &format!("/funding?inst_id={SOL}&start={from}&end={}", now())).0 != 200 { refused += 1 } }
    }
    assert_eq!(refused, 0, "{refused} of 24 are 502 (each time the engine asks the exchange directly — outside our request limits)");
}

/// 결함 2 — 일 하나가 패닉하면 그 묶음의 시리즈가 받는 중 표시(busy)에 남아 다시는 수집되지 않는다(재시작 전까지).
/// 원본은 시리즈마다 예외를 잡고(_collect_one) 끝난 표시를 지운다(add_done_callback). 패닉은 가짜 거래소가 일으킨다 — 실제 자료로 패닉이 나는 길은 찾지 못했다.
#[test]
fn a_panic_in_one_job_does_not_stop_its_series_for_good() {
    static BOOM: AtomicBool = AtomicBool::new(false);
    let w = world("panic", &[(BTC, "1h"), (ETH, "1h")], Some(T0), same, |u| { if u.contains("klines") && BOOM.swap(false, Relaxed) { panic!("fake panic") } good(u) });
    w.step();
    at(T0 + H + 8_000);
    BOOM.store(true, Relaxed);
    for j in w.s.plan(now()) { let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| w.s.work(j))); }
    assert!(!BOOM.load(Relaxed), "there was no panic");
    w.run(T0 + H + 10 * M);      // 그 뒤 10분
    assert_eq!([BTC, ETH].map(|i| w.stat(&key(i, "1h"))["last_closed"].as_i64()), [Some(T0), Some(T0)], "10 minutes after the panic closed bars are still not fetched");
}

static SVC: OnceLock<Arc<Svc>> = OnceLock::new();
static AGAIN: Mutex<Option<bool>> = Mutex::new(None);

/// 결함 3 — 같은 거래소의 느린 요청 하나(curl 한도 5초)가 끝날 때까지, 이미 "아직 없음" 답을 받은 다른 종목을 다시 묻지 못한다(묶음 전체가 끝나야 busy 가 풀린다).
/// 원본은 종목마다 따로 끝난다(12-22 "느린 하나가 나머지를 막지 않는다"). 여기서는 BTC 가 빈 답을 받은 2.5초 뒤(다시 물을 때가 지남), ETH 의 답이 아직 오는 중일 때 할 일을 뽑아 본다.
#[test]
fn a_slow_answer_does_not_hold_back_the_retry_of_its_neighbour() {
    let d = dir("slow");
    fill(&d.join("market"), &[(BTC, "1h"), (ETH, "1h")], T0, 30);
    let door = Door::new(0.4, Box::new(|urls, each| for (i, u) in urls.iter().enumerate() {
        if u.contains("/time") { each(i, good(u)); continue }
        if u.contains("BTCUSDT") { each(i, ok(json!([]))); continue }      // 닫힌 봉이 아직 안 나옴 → 1초 뒤 다시
        at(now() + 2_500);                                                  // ETH 의 답이 오는 중
        let jobs = SVC.get().unwrap().plan(now());
        *AGAIN.lock().unwrap() = Some(jobs.iter().any(|j| matches!(j, Job::Bars(v, _) if v.iter().any(|(k, _)| k.0 == BTC))));
        at(now() + 2_500);
        each(i, Raw { err: "Operation timed out".into(), ..Default::default() });
    }), now);
    let s = Svc::open(Cfg { root: d.join("market"), registry: registry(&d, &[(BTC, "1h"), (ETH, "1h")]), ..Default::default() }, Arc::new(door)).unwrap();
    SVC.set(s.clone()).ok().unwrap();
    for j in s.plan(now()) { s.work(j) }      // 시계
    at(T0 + H + 8_000);
    for j in s.plan(now()) { s.work(j) }
    assert_eq!(*AGAIN.lock().unwrap(), Some(true), "while the answer for ETH is awaited, BTC is not asked again");
    // 위에서 다시 뽑힌 BTC 는 아직 받는 중이다 — 먼저 묶음이 끝났다고 그 표시까지 지우지 않는다
    at(now() + 5_000);
    let next = s.plan(now());
    let asked = |id| next.iter().any(|j| matches!(j, Job::Bars(v, _) if v.iter().any(|(k, _)| k.0 == id)));
    assert_eq!((asked(BTC), asked(ETH)), (false, true));
}

/// 결함 4 — 한 묶음에 우리 상한보다 많은 요청이 몰리면(OKX 봉 주소는 2초에 16번) 넘친 종목이 "수집 실패" 로 세어진다(묻지도 않았는데 errors·errors_run 이 오른다).
#[test]
fn waiting_for_our_own_turn_is_not_counted_as_a_failed_collection() {
    let ids: Vec<String> = (0..20).map(|i| format!("OKX:C{i}USDT.PERP")).collect();
    let series: Vec<(&str, &str)> = ids.iter().map(|i| (i.as_str(), "1d")).collect();
    let t = T0.div_euclid(D) * D;
    let w = world("turn", &series, Some(t), same, good);
    w.step();
    at(t + D + 8_000);
    w.run(t + D + 4_000);
    let errors: u64 = ids.iter().map(|i| w.stat(&key(i, "1d"))["errors"].as_u64().unwrap()).sum();
    assert_eq!(errors, 0, "the exchange never failed, yet collecting failed {errors} times");
}

/// 대조(통과해야 한다): 패닉이 없으면 같은 흐름에서 두 봉이 들어온다 · 묶음이 끝난 뒤 2.5초면 빈 답을 받은 종목이 다시 뽑힌다.
#[test]
fn control_without_the_panic_and_without_the_slow_answer() {
    let w = world("ctl1", &[(BTC, "1h"), (ETH, "1h")], Some(T0), same, good);
    w.step();
    at(T0 + H + 8_000);
    w.run(T0 + H + 10 * M);
    assert_eq!([BTC, ETH].map(|i| w.stat(&key(i, "1h"))["last_closed"].as_i64()), [Some(T0), Some(T0)]);
    at(T0);
    let w = world("ctl2", &[(BTC, "1h"), (ETH, "1h")], Some(T0), same, |u| if u.contains("BTCUSDT") { ok(json!([])) } else if u.contains("klines") { Raw { err: "Operation timed out".into(), ..Default::default() } } else { good(u) });
    w.step();
    at(T0 + H + 8_000);
    w.step();
    at(now() + 2_500);
    assert!(w.s.plan(now()).iter().any(|j| matches!(j, Job::Bars(v, _) if v.iter().any(|(k, _)| k.0 == BTC))));
}

thread_local! { static TRIP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) } }
/// 시계를 읽는 순간 패닉 — 요청 문 바깥(일 자체)에서 나는 패닉을 흉내낸다.
fn trip() -> i64 { if TRIP.replace(false) { panic!("panic of the fake clock") } now() }

#[test]
fn a_panic_outside_the_door_also_frees_the_work() {
    let d = dir("trip");
    fill(&d.join("market"), &[(BTC, "1h")], T0, 30);
    let door = Door::new(0.4, Box::new(|urls, each| for (i, u) in urls.iter().enumerate() { each(i, good(u)) }), trip);
    let s = Svc::open(Cfg { root: d.join("market"), registry: registry(&d, &[(BTC, "1h")]), ..Default::default() }, Arc::new(door)).unwrap();
    let go = |bad: bool| s.plan(now()).into_iter().map(|j| { let n = match j { Job::Clock(_) => "clock", Job::Bars(..) => "bars", Job::Again(..) => "again", Job::Stock(..) => "stocks", Job::Second(..) => unreachable!("no stock here") }; TRIP.set(bad); s.work(j); assert!(!TRIP.replace(false), "there was no panic"); n }).collect::<Vec<_>>();
    at(T0 + 61_000);
    assert_eq!(go(true), ["clock"]);
    at(T0 + 122_000);
    assert_eq!(go(false), ["clock"]);
    at(T0 + 123_000);
    assert_eq!((go(true), go(false)), (vec!["again"], vec!["again"]));
    at(T0 + H + 8_000);
    assert_eq!((go(true), go(false)), (vec!["clock", "bars"], vec!["bars"]));
    let st = &s.status()[0];
    assert_eq!((st["errors"].as_u64(), st["last_error"].as_str(), st["last_closed"].as_i64()), (Some(2), Some("panic"), Some(T0)));
}

/// 답을 다루다 패닉한 질문도 간격을 둔다 — 안 그러면 0.2초마다 거래소에 다시 묻는다.
#[test]
fn a_panic_over_an_answer_waits_like_a_failure() {
    let door = Door::new(0.4, Box::new(|urls, each| for (i, u) in urls.iter().enumerate() { if u.contains("ETHUSDT") { panic!("fake panic") } each(i, ok(json!([1]))) }), now);
    let ask = |s: &str| Ask::of(format!("https://fapi.binance.com/fapi/v1/klines?symbol={s}&interval=1h&limit=5"));
    let r = door.ask(&[ask("BTCUSDT"), ask("SOLUSDT"), ask("ETHUSDT")], 0, |i, _| if i == 0 { panic!("fake panic") } else { (true, Ok(i)) });
    assert_eq!((r[0].is_err(), r[1].clone(), r[2].is_err()), (true, Ok(1), true));
    assert_eq!(["BTCUSDT", "SOLUSDT", "ETHUSDT"].map(|s| door.free(&ask(s))), [false, true, false]);
}

static SINCE: AtomicI64 = AtomicI64::new(T0);
static BROKEN: AtomicBool = AtomicBool::new(false);
static ASKED: AtomicUsize = AtomicUsize::new(0);
fn wall() -> i64 { if BROKEN.load(Relaxed) { panic!("panic of the fake clock") } SINCE.load(Relaxed) }
fn until(what: &str, f: impl Fn() -> bool) { for _ in 0..200 { if f() { return } std::thread::sleep(Duration::from_millis(50)) } panic!("not done within 10 s: {what}") }

/// 실제로 도는 고리: 고리 자체가 패닉하는 동안에도 죽지 않고, 풀리면 다시 묻는다. 뒤에서 도는 일은 패닉을 한 번 알린다.
#[test]
fn the_loops_outlive_a_panic() {
    let d = dir("loop");
    let door = Door::new(0.4, Box::new(|urls, each| for (i, u) in urls.iter().enumerate() { ASKED.fetch_add(1, Relaxed); each(i, good(u)) }), wall);
    let s = Svc::open(Cfg { root: d.join("market"), registry: registry(&d, &[(BTC, "1h")]), state: Some(d.join("state")), ..Default::default() }, Arc::new(door)).unwrap();
    let n = Arc::new(AtomicUsize::new(0));
    let m = n.clone();
    s.every("test", Duration::from_millis(10), move |_| if m.fetch_add(1, Relaxed) < 2 { panic!("fake panic") });
    until("repeats after a panic too", || n.load(Relaxed) > 5);
    let t = s.clone();
    std::thread::spawn(move || t.run());
    until("first question", || ASKED.load(Relaxed) > 0);
    BROKEN.store(true, Relaxed);
    std::thread::sleep(Duration::from_millis(700));      // 고리가 세 바퀴쯤 패닉한다
    BROKEN.store(false, Relaxed);
    SINCE.fetch_add(61_000, Relaxed);
    let was = ASKED.load(Relaxed);
    until("the loop is alive", || ASKED.load(Relaxed) > was && s.idle() == 0);
    let told: Vec<String> = std::fs::read_dir(d.join("state/alert_outbox")).unwrap().map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap()).filter(|x| x.contains("test")).collect();
    assert_eq!(told.len(), 1, "{told:?}");
}

/// 고리가 5분(30번) 내리 못 돌면 알리고 끝낸다. 시각만 뛴 것(잠자기)은 멈춤이 아니다.
#[test]
fn a_stuck_loop_ends_the_process_but_a_long_sleep_does_not() {
    static T: AtomicI64 = AtomicI64::new(T0);
    let d = dir("stuck");
    let door = Door::new(0.4, Box::new(|urls, each| for (i, u) in urls.iter().enumerate() { each(i, good(u)) }), || T.load(Relaxed));
    let s = Svc::open(Cfg { root: d.join("market"), registry: registry(&d, &[(BTC, "1h")]), state: Some(d.join("state")), ..Default::default() }, Arc::new(door)).unwrap();
    let (ended, seen) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let e = ended.clone();
    s.watch(Duration::from_millis(20), move || { e.fetch_add(1, Relaxed); });      // 30번 = 0.6초
    let v = seen.clone();
    s.every("count", Duration::from_millis(20), move |_| { v.fetch_add(1, Relaxed); });
    while seen.load(Relaxed) < 90 { T.fetch_add(8 * H, Relaxed); s.plan(s.now()); std::thread::sleep(Duration::from_millis(5)); }      // 바퀴마다 8시간씩 자고 깬다
    assert_eq!(ended.load(Relaxed), 0);
    let n = seen.load(Relaxed);
    until("a loop that stands still is ended", || ended.load(Relaxed) == 1);
    assert!((25..60).contains(&(seen.load(Relaxed) - n)), "{}", seen.load(Relaxed) - n);
    let told = std::fs::read_dir(d.join("state/alert_outbox")).unwrap().filter(|f| std::fs::read_to_string(f.as_ref().unwrap().path()).unwrap().contains("stood still for more than 5 minutes")).count();
    assert_eq!(told, 1);
}

/// 수집 고리가 1분 넘게 안 돌면 /health 가 500 — 도커가 알아본다.
#[test]
fn health_fails_when_the_collecting_loop_stops() {
    let w = world("beat", &[(BTC, "1h")], Some(T0), same, good);
    let code = |t: i64| { at(t); get(&w, "/health") };
    assert_eq!(code(T0 + 60_000), (200, json!({"ok": true, "series": 1})));
    assert_eq!(code(T0 + 60_001), (500, json!({"ok": false, "series": 1})));
    w.step();
    assert_eq!(code(T0 + 120_001).0, 200);
}
