//! Reproduction tests of the second independent review (they fail before the fix), and tests that keep the fixes.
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

/// Defect 1 — /funding: after one question for a span without a settlement (an empty list = a proper answer), a question for another span of the same symbol is refused with 502.
/// The Python original gave 200 to both. While holding, the Korea premium engine asks for "entry to now" (an empty list within 8 hours) and "the last two days" (latest rate) of the same symbol.
#[test]
fn an_empty_funding_window_does_not_refuse_the_next_funding_question() {
    let last = T0 - 4 * H;      // the last settlement
    let w = world("fund", &[(BTC, "1h")], Some(T0), same, move |u| {
        if !u.contains("fundingRate") { return good(u) }
        let (a, b) = (int(u, "startTime").unwrap(), int(u, "endTime").unwrap());
        ok(if a <= last && last <= b { json!([{"symbol": "SOLUSDT", "fundingTime": last, "fundingRate": "0.0001"}]) } else { json!([]) })
    });
    at(T0);
    let held = format!("/funding?inst_id={SOL}&start={}&end={T0}", T0 - H);              // one hour after entry: no settlement
    let two_days = format!("/funding?inst_id={SOL}&start={}&end={T0}", T0 - 2 * D);      // the last settled rate
    assert_eq!(get(&w, &held), (200, json!({"events": []})));
    assert_eq!(get(&w, &two_days), (200, json!({"events": [[last, 0.0001]]})), "right after a question for an empty span, another span of the same symbol is rejected");
}

/// The same defect grows instead of clearing: both questions every 5 s for a minute — the original gave 200 all 24 times.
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

/// Defect 2 — when one job panics, the series of its batch keep their "in progress" mark (busy) and are never collected again (until a restart).
/// The Python original caught exceptions per series and always cleared the mark. The panic comes from the fake exchange — no way to panic on real data was found.
#[test]
fn a_panic_in_one_job_does_not_stop_its_series_for_good() {
    static BOOM: AtomicBool = AtomicBool::new(false);
    let w = world("panic", &[(BTC, "1h"), (ETH, "1h")], Some(T0), same, |u| { if u.contains("klines") && BOOM.swap(false, Relaxed) { panic!("fake panic") } good(u) });
    w.step();
    at(T0 + H + 8_000);
    BOOM.store(true, Relaxed);
    for j in w.s.plan(now()) { let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| w.s.work(j))); }
    assert!(!BOOM.load(Relaxed), "there was no panic");
    w.run(T0 + H + 10 * M);      // 10 minutes more
    assert_eq!([BTC, ETH].map(|i| w.stat(&key(i, "1h"))["last_closed"].as_i64()), [Some(T0), Some(T0)], "10 minutes after the panic closed bars are still not fetched");
}

static SVC: OnceLock<Arc<Svc>> = OnceLock::new();
static AGAIN: Mutex<Option<bool>> = Mutex::new(None);

/// Defect 3 — until one slow request to the same exchange ends (curl's limit 5 s), another symbol that already got "not yet" cannot be asked again (busy is released only when the whole batch ends).
/// In the original each symbol ended on its own (12-22, "one slow answer does not hold up the rest"). Here the jobs are picked 2.5 s after BTC got an empty answer (it is due again) while ETH's answer is still coming.
#[test]
fn a_slow_answer_does_not_hold_back_the_retry_of_its_neighbour() {
    let d = dir("slow");
    fill(&d.join("market"), &[(BTC, "1h"), (ETH, "1h")], T0, 30);
    let door = Door::new(0.4, Box::new(|urls, each| for (i, u) in urls.iter().enumerate() {
        if u.contains("/time") { each(i, good(u)); continue }
        if u.contains("BTCUSDT") { each(i, ok(json!([]))); continue }      // the closed bar is not out yet → again in 1 s
        at(now() + 2_500);                                                  // ETH's answer is on its way
        let jobs = SVC.get().unwrap().plan(now());
        *AGAIN.lock().unwrap() = Some(jobs.iter().any(|j| matches!(j, Job::Bars(v, _) if v.iter().any(|(k, _)| k.0 == BTC))));
        at(now() + 2_500);
        each(i, Raw { err: "Operation timed out".into(), ..Default::default() });
    }), now);
    let s = Svc::open(Cfg { root: d.join("market"), registry: registry(&d, &[(BTC, "1h"), (ETH, "1h")]), ..Default::default() }, Arc::new(door)).unwrap();
    SVC.set(s.clone()).ok().unwrap();
    for j in s.plan(now()) { s.work(j) }      // the clock
    at(T0 + H + 8_000);
    for j in s.plan(now()) { s.work(j) }
    assert_eq!(*AGAIN.lock().unwrap(), Some(true), "while the answer for ETH is awaited, BTC is not asked again");
    // BTC, picked again above, is still being fetched — the end of the earlier batch must not clear its mark
    at(now() + 5_000);
    let next = s.plan(now());
    let asked = |id| next.iter().any(|j| matches!(j, Job::Bars(v, _) if v.iter().any(|(k, _)| k.0 == id)));
    assert_eq!((asked(BTC), asked(ETH)), (false, true));
}

/// Defect 4 — when more requests than our cap fall into one batch (OKX's bar address: 16 per 2 s), the symbols left over are counted as "collection failed" (errors and errors_run grow though nothing was asked).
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

/// The contrast (must pass): without a panic both bars come in through the same flow · 2.5 s after the batch ended the symbol with the empty answer is picked again.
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
/// Panics when the clock is read — stands for a panic outside the request door (in the job itself).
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

/// A question whose answer caused a panic is spaced too — otherwise the exchange is asked every 0.2 s.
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

/// The loop as it really runs: it does not die while the loop itself panics, and asks again once that clears. The background work tells of a panic once.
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
    std::thread::sleep(Duration::from_millis(700));      // the loop panics for about three rounds
    BROKEN.store(false, Relaxed);
    SINCE.fetch_add(61_000, Relaxed);
    let was = ASKED.load(Relaxed);
    until("the loop is alive", || ASKED.load(Relaxed) > was && s.idle() == 0);
    let told: Vec<String> = std::fs::read_dir(d.join("state/alert_outbox")).unwrap().map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap()).filter(|x| x.contains("test")).collect();
    assert_eq!(told.len(), 1, "{told:?}");
}

/// When the loop has not gone round for 5 minutes (30 looks) in a row, it tells and ends. Time that merely jumped (sleep) is not standing still.
#[test]
fn a_stuck_loop_ends_the_process_but_a_long_sleep_does_not() {
    static T: AtomicI64 = AtomicI64::new(T0);
    let d = dir("stuck");
    let door = Door::new(0.4, Box::new(|urls, each| for (i, u) in urls.iter().enumerate() { each(i, good(u)) }), || T.load(Relaxed));
    let s = Svc::open(Cfg { root: d.join("market"), registry: registry(&d, &[(BTC, "1h")]), state: Some(d.join("state")), ..Default::default() }, Arc::new(door)).unwrap();
    let (ended, seen) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let e = ended.clone();
    s.watch(Duration::from_millis(20), move || { e.fetch_add(1, Relaxed); });      // 30 looks = 0.6 s
    let v = seen.clone();
    s.every("count", Duration::from_millis(20), move |_| { v.fetch_add(1, Relaxed); });
    while seen.load(Relaxed) < 90 { T.fetch_add(8 * H, Relaxed); s.plan(s.now()); std::thread::sleep(Duration::from_millis(5)); }      // sleeps 8 hours and wakes on every round
    assert_eq!(ended.load(Relaxed), 0);
    let n = seen.load(Relaxed);
    until("a loop that stands still is ended", || ended.load(Relaxed) == 1);
    assert!((25..60).contains(&(seen.load(Relaxed) - n)), "{}", seen.load(Relaxed) - n);
    let told = std::fs::read_dir(d.join("state/alert_outbox")).unwrap().filter(|f| std::fs::read_to_string(f.as_ref().unwrap().path()).unwrap().contains("stood still for more than 5 minutes")).count();
    assert_eq!(told, 1);
}

/// When the collecting loop has not gone round for over a minute, /health is 500 — so that Docker notices.
#[test]
fn health_fails_when_the_collecting_loop_stops() {
    let w = world("beat", &[(BTC, "1h")], Some(T0), same, good);
    let code = |t: i64| { at(t); get(&w, "/health") };
    assert_eq!(code(T0 + 60_000), (200, json!({"ok": true, "series": 1})));
    assert_eq!(code(T0 + 60_001), (500, json!({"ok": false, "series": 1})));
    w.step();
    assert_eq!(code(T0 + 120_001).0, 200);
}
