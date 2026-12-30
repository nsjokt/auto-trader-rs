//! 요청 문: 거래소가 무엇을 답하든 1시간 동안 나간 무게가 우리 상한 아래이고, 쉬는 동안에는 하나도 나가지 않는다. 시계와 거래소는 가짜.
use at_data::door::*;
use serde_json::json;

const M: i64 = 60_000;
const H: i64 = 60 * M;
const CAP: f64 = 2400.0 * 0.4;

fn kl(i: usize, limit: u32, bar: Option<(i64, i64)>) -> Ask { Ask { key: format!("bn/kl/S{i}"), url: format!("https://fapi.binance.com/fapi/v1/klines?symbol=S{i}USDT&interval=1h&limit={limit}"), bar, first: false } }
fn weight(a: &Ask) -> f64 { if a.url.ends_with("limit=1000") { 5.0 } else { 1.0 } }

/// 시리즈 60개(1분봉 20·1시간봉 40)를 0.2초마다 1시간 동안 돌린다 — 간격을 재는 코드가 부르는 쪽에는 하나도 없다. 반환 = 나간 요청 (시각, 무게).
fn hour(limit: u32, answer: impl Fn(&Ask, i64) -> Got) -> Vec<(i64, f64)> {
    let (mut g, mut sent, t0) = (Gate::new(0.4), vec![], 1000 * H);
    let step = |i: usize| if i < 20 { M } else { H };
    let mut have: Vec<i64> = (0..60).map(|i| t0 - step(i)).collect();      // 마지막으로 저장한 봉의 마감 = 한 봉 전 → t0 에 60개가 한꺼번에 닫힌다
    for now in (t0..t0 + H).step_by(200) {
        for i in 0..60 {
            let closed = now / step(i) * step(i);
            if have[i] >= closed || now < closed + 8000 { continue }
            let a = kl(i, limit, Some((closed, step(i))));
            if g.turn(&a, now) != Turn::Go { continue }
            sent.push((now, weight(&a)));
            let r = answer(&a, now);
            if r == Got::Useful { have[i] = closed }
            g.got(&a, &r, now);
        }
    }
    sent
}
fn busiest(sent: &[(i64, f64)]) -> f64 {
    let (mut lo, mut sum, mut top) = (0, 0.0, 0.0_f64);
    for (t, w) in sent { sum += w; while sent[lo].0 <= t - M { sum -= sent[lo].1; lo += 1 } top = top.max(sum) }
    top
}

#[test]
fn an_hour_of_useless_answers_stays_under_our_share() {
    let empty = hour(2, |_, _| Got::Useless);
    assert!(busiest(&empty) <= CAP, "{}", busiest(&empty));
    let gated = hour(1000, |_, _| Got::Useless);                      // 관문이 1,000봉을 매번 격리한다(12-24)
    assert!(busiest(&gated) <= CAP && gated.len() < 20_000, "{} {}", busiest(&gated), gated.len());
    let down = hour(2, |_, _| Got::Failed);
    assert!(busiest(&down) <= CAP && down.len() < 60 * 70 + 20 * 60 * 7, "{} {}", busiest(&down), down.len());
}

#[test]
fn after_a_429_nothing_leaves_until_the_exchange_says() {
    for (after, rest) in [(None, 60_000), (Some(7), 7_000)] {
        let sent = hour(2, |_, _| Got::Limited(after, "HTTP 429".into()));
        assert!(sent.windows(2).all(|w| w[1].0 - w[0].0 >= rest) && sent.len() as i64 <= H / rest, "{after:?} {}", sent.len());
    }
    let mut g = Gate::new(0.4);
    let a = kl(1, 2, None);
    g.got(&a, &Got::Limited(Some(100), "HTTP 418 banned".into()), 0);
    g.got(&a, &Got::Limited(None, "HTTP 429".into()), 1000);          // 함께 나갔던 다른 요청의 짧은 거절이 긴 쉼을 줄이지 않는다
    assert!(matches!(g.turn(&kl(2, 2, None), 99_999), Turn::No(w) if w.contains("418 banned")));      // 다른 종목도, 까닭은 거절 본문 그대로
    let spot = Ask { key: "x".into(), url: "https://api.binance.com/api/v3/ticker/price".into(), bar: None, first: false };
    assert_eq!((g.turn(&spot, 1000), g.turn(&kl(2, 2, None), 100_000)), (Turn::Go, Turn::Go));
    assert_eq!(g.status(2000)["binance_perp"]["until"], 100_000);
}

#[test]
fn sixty_closes_at_once_are_not_held_back_by_a_backfill() {
    let ok = hour(2, |_, _| Got::Useful);
    assert_eq!(ok.iter().filter(|x| x.0 == 1000 * H + 8000).count(), 60);      // 마감 + 8초, 같은 순간에 모두
    assert_eq!(ok.len(), 40 + 20 * 60);
    let (mut g, t0) = (Gate::new(0.4), 1000 * H);
    let mut n = 0.0;
    for now in (t0 - M / 2..t0).step_by(200) { for i in 0..8 { let a = kl(100 + i, 1000, None); if g.turn(&a, now) == Turn::Go { n += weight(&a); g.got(&a, &Got::Useful, now) } } }
    assert!(n > CAP * 0.45 && n <= CAP * 0.5, "{n}");                // 백필은 우리 몫의 절반까지만
    assert!((0..60).all(|i| g.turn(&kl(i, 2, Some((t0, H))), t0 + 8_000) == Turn::Go));
    assert!(matches!(g.turn(&kl(99, 1000, None), t0 + 8_000), Turn::Wait(t) if t > t0 + 8_000));
    let ask = |first| Ask { key: "px".into(), url: "https://fapi.binance.com/fapi/v1/ticker/price".into(), bar: None, first };
    assert!(matches!(g.turn(&ask(false), t0 + 8_000), Turn::Wait(_)) && g.turn(&ask(true), t0 + 8_000) == Turn::Go);      // 엔진이 기다리는 현재가도 먼저
}

#[test]
fn the_wait_grows_but_never_past_the_next_close() {
    let (mut g, c) = (Gate::new(1.0), 1000 * H);
    let next = |g: &mut Gate, a: &Ask, r: Got, now: i64| { g.got(a, &r, now); (now..now + 2 * M).step_by(100).find(|t| g.turn(a, *t) == Turn::Go).unwrap() - now };
    let b = kl(1, 2, Some((c, H)));
    assert_eq!([3000, 5000, 9000, 25_000].map(|t| next(&mut g, &b, Got::Useless, c + t)), [1000, 2000, 2000, 2000]);      // 엔진이 기다리는 30초 동안은 2초마다
    let slow: Vec<i64> = (0..6).map(|k| next(&mut g, &b, Got::Useless, c + 5 * M + k * 2 * M)).collect();
    assert_eq!(slow, [4000, 8000, 16_000, 32_000, 60_000, 60_000]);
    let near = c + H - 10_000;                                       // 다음 마감 10초 전 → 마감 + 8초
    assert_eq!(next(&mut g, &b, Got::Useless, near), 18_000);
    assert_eq!(g.turn(&kl(1, 2, Some((c + H, H))), near + 18_000), Turn::Go);
    let f = kl(2, 2, Some((c, H)));                                  // 오류는 마감 직후라도 간격이 벌어진다
    assert_eq!([8000, 9000, 11_000, 15_000].map(|t| next(&mut g, &f, Got::Failed, c + t)), [1000, 2000, 4000, 8000]);
    let new = kl(2, 2, Some((c + H, H)));                            // 새 봉은 새 질문
    assert_eq!(g.turn(&new, c + H + 8_000), Turn::Go);
    assert_eq!(next(&mut g, &new, Got::Failed, c + H + 8_000), 1000);
}

#[test]
fn only_known_addresses_leave_and_curl_lives_in_one_file() {
    let mut g = Gate::new(0.4);
    for u in ["https://fapi.binance.com/fapi/v1/order", "https://evil.example/x", "http://fapi.binance.com/fapi/v1/time", "https://fapi.binance.com/fapi/v1/klines?symbol=A\"\noutput=x", "https://fapi.binance.com.evil/fapi/v1/time", ""] { assert!(matches!(g.turn(&Ask { key: "k".into(), url: u.into(), bar: None, first: false }, 0), Turn::No(_)), "{u}") }
    let okx = |i| Ask { key: format!("o{i}"), url: format!("https://www.okx.com/api/v5/market/candles?instId=A{i}"), bar: Some((0, H)), first: false };
    assert_eq!((0..40).filter(|i| g.turn(&okx(*i), 3000) == Turn::Go).count(), 16);      // 40회/2초의 40%
    assert_eq!(g.turn(&okx(50), 3000), Turn::Wait(5000));
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let with: Vec<String> = [src.clone(), src.join("venue")].iter().flat_map(|d| std::fs::read_dir(d).unwrap()).map(|e| e.unwrap().path()).filter(|p| p.is_file() && std::fs::read_to_string(p).unwrap().contains("Command::new")).map(|p| p.file_name().unwrap().to_string_lossy().into()).collect();
    assert_eq!(with, ["door.rs"]);
    assert!(include_str!("../src/door.rs").contains(r#""--no-progress-meter", "--parallel""#));      // 운영 이미지의 curl 7.88 에서만 나는 고장이라 이 맥의 curl 로는 재현되지 않는다
}

fn raw(status: u16, body: &str) -> Raw { Raw { status, body: body.into(), ..Default::default() } }

#[test]
fn the_door_hears_what_the_caller_made_of_the_answer() {
    use std::sync::{Arc, Mutex};
    let sent = Arc::new(Mutex::new(vec![]));
    let s = sent.clone();
    let d = Door::new(0.4, Box::new(move |u, each| {
        s.lock().unwrap().push(u.len());
        for (i, u) in u.iter().enumerate() { each(i, if u.contains("S7") { Raw { retry_after: Some(30), used: Some(2399.0), ..raw(429, r#"{"code":-1003,"msg":"Too many requests"}"#) } } else if u.contains("S8") { continue } else { raw(200, "[1]") }) }
    }), || 5 * H);
    let asks = [kl(1, 2, None), kl(2, 2, None)];
    let r = d.ask(&asks, 0, |i, v| (i == 0, Ok(v)));
    assert_eq!(r, [Ok(json!([1])), Ok(json!([1]))]);
    let r = d.ask(&asks, 0, |_, v| (true, Ok(v)));                    // 둘째는 소용없는 답이었다 → 아직 다시 묻지 않는다
    assert!(r[0].is_ok() && r[1].as_ref().unwrap_err().contains("the same question"), "{r:?}");
    let lost = [kl(8, 2, None)];
    assert_eq!(d.ask(&lost, 0, |_, v| (true, Ok(v))), [Err("no answer".into())]);
    assert!(!d.free(&lost[0]));                                       // 답이 아예 안 온 주소도 간격에 센다
    let r = d.ask(&[kl(7, 2, None)], 0, |_, v| (true, Ok(v)));
    assert!(r[0].as_ref().unwrap_err().contains("Too many requests"), "{r:?}");      // 거절 본문을 버리지 않는다
    assert!(d.ask(&asks[..1], 0, |_, v| (true, Ok(v)))[0].as_ref().unwrap_err().contains("resting"));
    assert_eq!(*sent.lock().unwrap(), [2, 1, 1, 1]);
    let v = &d.status()["binance_perp"];
    assert_eq!((v["requests"]["hour"].as_u64(), v["ip_weight_1m"].as_f64(), v["resting"].as_bool(), v["until"].as_i64()), (Some(5), Some(2399.0), Some(true), Some(5 * H + 30_000)), "{v}");
}

#[test]
fn lent_to_the_bot_functions_it_still_counts_and_remembers_contract_sizes() {
    let sent = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let s = sent.clone();
    let d = std::sync::Arc::new(Door::new(1.0, Box::new(move |u, each| {
        s.lock().unwrap().extend(u.iter().cloned());
        for (i, u) in u.iter().enumerate() {
            each(i, raw(200, if u.contains("instruments") { r#"{"code":"0","data":[{"instId":"ETH-USDT-SWAP","ctVal":"0.1"}]}"# } else if u.contains("books") { r#"{"code":"0","data":[{"bids":[["9","20"]],"asks":[["10","5"]]}]}"# } else if u.contains("upbit") { "[]" } else { r#"{"code":"51001","data":[],"msg":"no such instrument"}"# }))
        }
    }), || 5 * H));
    for _ in 0..2 {
        let (b, a) = d.lend(|get| at_runtime::direct::book(get, "OKX:ETHUSDT.PERP")).unwrap();
        assert_eq!((b[0].size, a[0].size), (2.0, 0.5));              // 계약 20·5개 = 2·0.5 코인
    }
    assert_eq!(sent.lock().unwrap().iter().filter(|u| u.contains("instruments")).count(), 1);
    assert!(d.lend(|get| at_runtime::direct::price(get, "OKX:XUSDT.PERP")).unwrap_err().contains("no such instrument"));
    assert!(d.lend(|get| at_runtime::direct::price(get, "UPBIT:KRW-X.SPOT")).unwrap_err().contains("empty answer"));
    assert!(d.lend(|get| at_runtime::direct::price(get, "UPBIT:KRW-X.SPOT")).unwrap_err().contains("the same question"));      // 빈 현재가는 소용없는 답이다(빈 펀딩과 다르다)
    let e = d.lend(|get| at_runtime::direct::price(get, "OKX:XUSDT.PERP")).unwrap_err();      // 200 에 담긴 오류도 간격에 센다
    assert!(e.contains("the same question"), "{e}");
}

#[test]
fn the_same_question_is_the_same_whatever_time_range_it_asks() {
    let k = |u: &str| Ask::of(format!("https://fapi.binance.com/fapi/v1/klines?{u}")).key;
    assert_eq!(k("symbol=A&interval=1h&startTime=1&limit=2"), k("symbol=A&interval=1h&startTime=9&limit=1000"));
    assert_ne!(k("symbol=A&interval=1h"), k("symbol=B&interval=1h"));
    assert_ne!(k("symbol=A&interval=1h"), k("symbol=A&interval=2h"));
}

/// 진짜 curl: 하나는 거절되는 연결, 하나는 우리 서버 — 답이 온 것은 먼저 넘어오고 섞이지 않는다.
#[test]
fn curl_hands_over_each_answer_as_it_lands() {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap();
    std::thread::spawn(move || at_data::httpd::serve(l, Default::default(), |_, _| 0, |r| {
        if r.path == "/slow" { std::thread::sleep(std::time::Duration::from_millis(1500)) }
        at_data::httpd::Resp::json(if r.path == "/no" { 429 } else { 200 }, &json!({"path": r.path}))
    }));
    let (t0, mut got) = (std::time::Instant::now(), vec![]);
    curl(&["slow", "a", "no"].map(|p| format!("http://{at}/{p}")), &mut |i, r| got.push((i, r.status, String::from_utf8(r.body).unwrap(), t0.elapsed().as_millis() < 1200)));
    got.sort();
    assert_eq!(got, [(0, 200, r#"{"path":"/slow"}"#.into(), false), (1, 200, r#"{"path":"/a"}"#.into(), true), (2, 429, r#"{"path":"/no"}"#.into(), true)]);
    let mut dead = vec![];
    curl(&["http://127.0.0.1:1/x".into()], &mut |i, r| dead.push((i, r.status, r.err.is_empty())));
    assert_eq!(dead, [(0, 0, false)]);
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let cut = format!("http://{}/x", l.local_addr().unwrap());
    std::thread::spawn(move || { let mut c = l.accept().unwrap().0; let _ = std::io::Read::read(&mut c, &mut [0; 4096]); let _ = std::io::Write::write_all(&mut c, b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\n[1]"); });
    let mut half = vec![];
    curl(&[cut], &mut |_, r| half.push((r.status, r.err.is_empty())));      // 200 을 받고 본문이 끊긴 답은 받지 못한 것
    assert_eq!(half, [(0, false)]);
}
