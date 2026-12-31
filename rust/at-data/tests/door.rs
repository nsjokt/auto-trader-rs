//! The request door: whatever the exchange answers, the weight sent in an hour stays under our cap, and nothing goes out while resting. Clock and exchange are fake.
use at_data::door::*;
use serde_json::json;

const M: i64 = 60_000;
const H: i64 = 60 * M;
const CAP: f64 = 2400.0 * 0.4;

fn kl(i: usize, limit: u32, bar: Option<(i64, i64)>) -> Ask { Ask { key: format!("bn/kl/S{i}"), url: format!("https://fapi.binance.com/fapi/v1/klines?symbol=S{i}USDT&interval=1h&limit={limit}"), bar, first: false } }
fn weight(a: &Ask) -> f64 { if a.url.ends_with("limit=1000") { 5.0 } else { 1.0 } }

/// Runs 60 series (20 of 1m bars, 40 of 1h bars) every 0.2 s for an hour — the caller has no code of its own that spaces the requests. Returns the requests sent (time, weight).
fn hour(limit: u32, answer: impl Fn(&Ask, i64) -> Got) -> Vec<(i64, f64)> {
    let (mut g, mut sent, t0) = (Gate::new(0.4), vec![], 1000 * H);
    let step = |i: usize| if i < 20 { M } else { H };
    let mut have: Vec<i64> = (0..60).map(|i| t0 - step(i)).collect();      // close of the last stored bar = one bar ago → at t0 all 60 close at once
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
    let gated = hour(1000, |_, _| Got::Useless);                      // the gate quarantines 1,000 bars every time (12-24)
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
    g.got(&a, &Got::Limited(None, "HTTP 429".into()), 1000);          // a short refusal of another request sent alongside does not cut a long rest
    assert!(matches!(g.turn(&kl(2, 2, None), 99_999), Turn::No(w) if w.contains("418 banned")));      // other symbols too, with the reason exactly as in the refusal's body
    let spot = Ask { key: "x".into(), url: "https://api.binance.com/api/v3/ticker/price".into(), bar: None, first: false };
    assert_eq!((g.turn(&spot, 1000), g.turn(&kl(2, 2, None), 100_000)), (Turn::Go, Turn::Go));
    assert_eq!(g.status(2000)["binance_perp"]["until"], 100_000);
}

#[test]
fn sixty_closes_at_once_are_not_held_back_by_a_backfill() {
    let ok = hour(2, |_, _| Got::Useful);
    assert_eq!(ok.iter().filter(|x| x.0 == 1000 * H + 8000).count(), 60);      // close + 8 s, all at the same moment
    assert_eq!(ok.len(), 40 + 20 * 60);
    let (mut g, t0) = (Gate::new(0.4), 1000 * H);
    let mut n = 0.0;
    for now in (t0 - M / 2..t0).step_by(200) { for i in 0..8 { let a = kl(100 + i, 1000, None); if g.turn(&a, now) == Turn::Go { n += weight(&a); g.got(&a, &Got::Useful, now) } } }
    assert!(n > CAP * 0.45 && n <= CAP * 0.5, "{n}");                // a backfill gets only half of our share
    assert!((0..60).all(|i| g.turn(&kl(i, 2, Some((t0, H))), t0 + 8_000) == Turn::Go));
    assert!(matches!(g.turn(&kl(99, 1000, None), t0 + 8_000), Turn::Wait(t) if t > t0 + 8_000));
    let ask = |first| Ask { key: "px".into(), url: "https://fapi.binance.com/fapi/v1/ticker/price".into(), bar: None, first };
    assert!(matches!(g.turn(&ask(false), t0 + 8_000), Turn::Wait(_)) && g.turn(&ask(true), t0 + 8_000) == Turn::Go);      // the price an engine waits for goes first too
}

#[test]
fn the_wait_grows_but_never_past_the_next_close() {
    let (mut g, c) = (Gate::new(1.0), 1000 * H);
    let next = |g: &mut Gate, a: &Ask, r: Got, now: i64| { g.got(a, &r, now); (now..now + 2 * M).step_by(100).find(|t| g.turn(a, *t) == Turn::Go).unwrap() - now };
    let b = kl(1, 2, Some((c, H)));
    assert_eq!([3000, 5000, 9000, 25_000].map(|t| next(&mut g, &b, Got::Useless, c + t)), [1000, 2000, 2000, 2000]);      // every 2 s during the 30 s an engine waits
    let slow: Vec<i64> = (0..6).map(|k| next(&mut g, &b, Got::Useless, c + 5 * M + k * 2 * M)).collect();
    assert_eq!(slow, [4000, 8000, 16_000, 32_000, 60_000, 60_000]);
    let near = c + H - 10_000;                                       // 10 s before the next close → close + 8 s
    assert_eq!(next(&mut g, &b, Got::Useless, near), 18_000);
    assert_eq!(g.turn(&kl(1, 2, Some((c + H, H))), near + 18_000), Turn::Go);
    let f = kl(2, 2, Some((c, H)));                                  // for errors the gap grows even right after a close
    assert_eq!([8000, 9000, 11_000, 15_000].map(|t| next(&mut g, &f, Got::Failed, c + t)), [1000, 2000, 4000, 8000]);
    let new = kl(2, 2, Some((c + H, H)));                            // a new bar is a new question
    assert_eq!(g.turn(&new, c + H + 8_000), Turn::Go);
    assert_eq!(next(&mut g, &new, Got::Failed, c + H + 8_000), 1000);
}

#[test]
fn only_known_addresses_leave_and_curl_lives_in_one_file() {
    let mut g = Gate::new(0.4);
    for u in ["https://fapi.binance.com/fapi/v1/order", "https://evil.example/x", "http://fapi.binance.com/fapi/v1/time", "https://fapi.binance.com/fapi/v1/klines?symbol=A\"\noutput=x", "https://fapi.binance.com.evil/fapi/v1/time", ""] { assert!(matches!(g.turn(&Ask { key: "k".into(), url: u.into(), bar: None, first: false }, 0), Turn::No(_)), "{u}") }
    let okx = |i| Ask { key: format!("o{i}"), url: format!("https://www.okx.com/api/v5/market/candles?instId=A{i}"), bar: Some((0, H)), first: false };
    assert_eq!((0..40).filter(|i| g.turn(&okx(*i), 3000) == Turn::Go).count(), 16);      // 40 % of 40 per 2 s
    assert_eq!(g.turn(&okx(50), 3000), Turn::Wait(5000));
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let with: Vec<String> = [src.clone(), src.join("venue")].iter().flat_map(|d| std::fs::read_dir(d).unwrap()).map(|e| e.unwrap().path()).filter(|p| p.is_file() && std::fs::read_to_string(p).unwrap().contains("Command::new")).map(|p| p.file_name().unwrap().to_string_lossy().into()).collect();
    assert_eq!(with, ["door.rs"]);
    assert!(include_str!("../src/door.rs").contains(r#""--no-progress-meter", "--parallel""#));      // this breaks only with the curl 7.88 of the operating image, so this Mac's curl cannot reproduce it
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
    let r = d.ask(&asks, 0, |_, v| (true, Ok(v)));                    // the second got an answer of no use → it is not asked again yet
    assert!(r[0].is_ok() && r[1].as_ref().unwrap_err().contains("the same question"), "{r:?}");
    let lost = [kl(8, 2, None)];
    assert_eq!(d.ask(&lost, 0, |_, v| (true, Ok(v))), [Err("no answer".into())]);
    assert!(!d.free(&lost[0]));                                       // an address that got no answer at all is spaced too
    let r = d.ask(&[kl(7, 2, None)], 0, |_, v| (true, Ok(v)));
    assert!(r[0].as_ref().unwrap_err().contains("Too many requests"), "{r:?}");      // the refusal's body is not thrown away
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
        assert_eq!((b[0].size, a[0].size), (2.0, 0.5));              // 20 and 5 contracts = 2 and 0.5 coins
    }
    assert_eq!(sent.lock().unwrap().iter().filter(|u| u.contains("instruments")).count(), 1);
    assert!(d.lend(|get| at_runtime::direct::price(get, "OKX:XUSDT.PERP")).unwrap_err().contains("no such instrument"));
    assert!(d.lend(|get| at_runtime::direct::price(get, "UPBIT:KRW-X.SPOT")).unwrap_err().contains("empty answer"));
    assert!(d.lend(|get| at_runtime::direct::price(get, "UPBIT:KRW-X.SPOT")).unwrap_err().contains("the same question"));      // an empty price is an answer of no use (unlike empty funding)
    let e = d.lend(|get| at_runtime::direct::price(get, "OKX:XUSDT.PERP")).unwrap_err();      // an error inside a 200 is spaced too
    assert!(e.contains("the same question"), "{e}");
}

#[test]
fn the_same_question_is_the_same_whatever_time_range_it_asks() {
    let k = |u: &str| Ask::of(format!("https://fapi.binance.com/fapi/v1/klines?{u}")).key;
    assert_eq!(k("symbol=A&interval=1h&startTime=1&limit=2"), k("symbol=A&interval=1h&startTime=9&limit=1000"));
    assert_ne!(k("symbol=A&interval=1h"), k("symbol=B&interval=1h"));
    assert_ne!(k("symbol=A&interval=1h"), k("symbol=A&interval=2h"));
}

/// The real curl: one connection refused, one to our own server — the one that answered is handed over first and nothing gets mixed.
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
    curl(&[cut], &mut |_, r| half.push((r.status, r.err.is_empty())));      // a 200 whose body was cut off counts as not received
    assert_eq!(half, [(0, false)]);
}
