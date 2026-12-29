//! 알림 보내기: 남긴 순서·재시도·멈춤·버림 · 두 번 보내지 않음 · 비밀값 가림 · curl 로 나가는 요청의 모양(가짜 서버).
use at_jobs::alerts::{flush, put, redact, Discord, Reply};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::io::{Read, Write};
use std::path::PathBuf;

const T: f64 = 1_766_707_200.0;      // 2025-12-26 00:00 UTC = 09:00 KST
fn dir(n: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("at_jobs_{n}_{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn code(c: u16) -> Reply { Reply { code: c, ..Default::default() } }
fn letter(d: &std::path::Path, name: &str, t: f64, level: &str, text: &str) { std::fs::write(d.join(name), json!({"t": t, "level": level, "text": text, "source": null}).to_string()).unwrap() }
fn names(d: &std::path::Path) -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| n != ".lock").collect();
    v.sort();
    v
}

#[test]
fn sends_in_order_and_only_once() {
    let d = dir("order");
    letter(&d, "0000000000002_1_000000.json", T - 60.0, "info", "둘째");
    letter(&d, "0000000000001_1_000000.json", T - 120.0, "error", "첫째");
    letter(&d, "0000000000003_desk1_000000.json", T - 60.0, "warning", "데스크");
    letter(&d, "0000000000004_desk1_000000.json", T - 700.0, "warning", "늦은 데스크");
    let sent = RefCell::new(vec![]);
    let post = |user: &str, level: &str, text: &str| { sent.borrow_mut().push(format!("{user}|{level}|{text}")); code(204) };
    let r = flush(&d, T, Some(&post)).unwrap();
    assert_eq!((r.sent, r.left, r.dropped, r.busy), (4, 0, 0, false));
    assert_eq!(*sent.borrow(), ["auto_trader|error|⏪ 늦게 전달(원래 12-26 08:58 KST) 첫째", "auto_trader|info|⏪ 늦게 전달(원래 12-26 08:59 KST) 둘째",
                                "auto_trader|warning|데스크", "auto_trader|warning|⏪ 늦게 전달(원래 12-26 08:48 KST) 늦은 데스크"]);      // 데스크의 알림은 10분 안이면 제때다
    assert_eq!(flush(&d, T, Some(&post)).unwrap().sent, 0);
    assert_eq!(sent.borrow().len(), 4);
}

#[test]
fn urgent_retries_once_and_failed_stays() {
    let d = dir("retry");
    letter(&d, "1.json", T, "error", "a");
    let n = RefCell::new(0);
    let r = flush(&d, T, Some(&|_: &str, _: &str, _: &str| { *n.borrow_mut() += 1; code(if *n.borrow() == 1 { 502 } else { 200 }) })).unwrap();
    assert_eq!((r.sent, *n.borrow()), (1, 2));
    // 급하지 않은 것·429 가 오래 기다리라 할 때·답을 못 받음(시간 초과 = 갔을 수도 있다) = 이번에는 다시 안 한다. 파일은 남는다
    for (level, reply) in [("warning", code(502)), ("error", Reply { code: 429, wait: Some("5.1".into()), ..Default::default() }), ("error", code(0))] {
        letter(&d, "1.json", T, level, "a");
        let n = RefCell::new(0);
        let r = flush(&d, T, Some(&|_: &str, _: &str, _: &str| { *n.borrow_mut() += 1; reply.clone() })).unwrap();
        assert_eq!((r.sent, r.left, *n.borrow()), (0, 1, 1), "{level} {}", reply.code);
    }
    letter(&d, "1.json", T, "emergency", "a");
    let n = RefCell::new(0);
    flush(&d, T, Some(&|_: &str, _: &str, _: &str| { *n.borrow_mut() += 1; Reply { code: 429, wait: Some("0.01".into()), ..Default::default() } })).unwrap();
    assert_eq!(*n.borrow(), 2);
}

#[test]
fn outage_stops_but_one_bad_letter_does_not() {
    let d = dir("stop");
    for i in 1..=5 { letter(&d, &format!("{i}.json"), T, "info", &i.to_string()) }
    let n = RefCell::new(0);
    let r = flush(&d, T, Some(&|_: &str, _: &str, _: &str| { *n.borrow_mut() += 1; code(0) })).unwrap();
    assert_eq!((r.left, *n.borrow()), (5, 2));                    // 연속 두 번 실패 = 장애로 보고 멈춘다
    // 디스코드가 글 자체를 거절(400)하는 것은 장애가 아니다: 앞에 둘이 있어도 뒤의 것은 간다
    let r = flush(&d, T, Some(&|_: &str, _: &str, t: &str| code(if t.ends_with('1') || t.ends_with('2') { 400 } else { 204 }))).unwrap();
    assert_eq!((r.sent, r.left), (3, 2));
    // 실패가 이어지지 않으면 멈추지 않는다
    for i in 3..=6 { letter(&d, &format!("{i}.json"), T, "info", &i.to_string()) }
    let r = flush(&d, T, Some(&|_: &str, _: &str, t: &str| code(if t.ends_with('4') || t.ends_with('6') { 204 } else { 503 }))).unwrap();
    assert_eq!((r.sent, r.left), (0, 6));
    std::fs::remove_file(d.join("2.json")).unwrap();
    let r = flush(&d, T, Some(&|_: &str, _: &str, t: &str| code(if t.ends_with('3') || t.ends_with('5') { 204 } else { 503 }))).unwrap();
    assert_eq!((r.sent, r.left), (2, 3));                         // 1 실패 → 3 성공 → 4 실패 → 5 성공 → 6 실패
}

#[test]
fn broken_and_old_letters_do_not_block() {
    let d = dir("bad");
    std::fs::write(d.join("1.json"), "{\"t\": 1").unwrap();                                   // 반쯤 쓰임
    letter(&d, "2.json", T, "nope", "수준 이상");
    letter(&d, "3.json", 1e17, "info", "시각 이상");
    std::fs::write(d.join("4.json"), json!({"t": T, "level": "info", "text": "보낸 곳 이상", "source": 3}).to_string()).unwrap();
    letter(&d, "5.json", T - 48.0 * 3600.0 - 1.0, "error", "이틀 지남");
    letter(&d, "6.json", T - 48.0 * 3600.0, "error", "딱 이틀");
    std::fs::write(d.join("7.tmp"), "쓰는 중").unwrap();
    let sent = RefCell::new(vec![]);
    let r = flush(&d, T, Some(&|_: &str, _: &str, t: &str| { sent.borrow_mut().push(t.to_string()); code(204) })).unwrap();
    assert_eq!((r.sent, r.left, r.dropped), (1, 0, 5));
    assert!(sent.borrow()[0].ends_with("딱 이틀"));
    assert_eq!(names(&d), ["1.bad", "2.bad", "3.bad", "4.bad", "7.tmp"]);
}

#[test]
fn locked_box_is_left_alone_and_no_channel_keeps_letters() {
    let d = dir("lock");
    letter(&d, "1.json", T, "info", "a");
    let held = std::fs::File::options().append(true).create(true).open(d.join(".lock")).unwrap();
    held.lock().unwrap();
    let never = |_: &str, _: &str, _: &str| -> Reply { panic!("보내면 안 된다") };
    let r = flush(&d, T, Some(&never)).unwrap();
    assert_eq!((r.busy, r.left), (true, 1));
    held.unlock().unwrap();
    let r = flush(&d, T, None).unwrap();
    assert_eq!((r.busy, r.sent, r.left), (false, 0, 1));
    assert_eq!(flush(&d.join("없음"), T, None).unwrap().left, 0);
}

#[test]
fn put_keeps_the_python_format_and_the_limit() {
    let d = dir("put").join("box");
    put(&d, T + 0.5, "scheduler", "error", "잡 `x` 실패").unwrap();
    put(&d, T + 0.5, "scheduler", "error", "같은 밀리초").unwrap();
    let n = names(&d);
    assert!(n.len() == 2 && n[0].starts_with("1766707200500_jobs") && n[0].ends_with(".json"), "{n:?}");
    let v: Value = serde_json::from_slice(&std::fs::read(d.join(&n[0])).unwrap()).unwrap();
    assert_eq!(v, json!({"t": T + 0.5, "level": "error", "text": "잡 `x` 실패", "source": "scheduler"}));      // 남긴 순서 = 이름 순서
    let sent = RefCell::new(vec![]);
    flush(&d, T + 60.0, Some(&|u: &str, _: &str, t: &str| { sent.borrow_mut().push(format!("{u}|{t}")); code(204) })).unwrap();
    assert_eq!(*sent.borrow(), ["scheduler|잡 `x` 실패", "scheduler|같은 밀리초"]);      // 실행기의 알림은 이 길 하나뿐이다 = 늦은 것이 아니다
    for i in 0..200 { letter(&d, &format!("{i}.json"), T, "info", "") }
    assert!(put(&d, T, "s", "error", "x").unwrap_err().contains("가득"));
    assert_eq!(names(&d).len(), 200);
}

#[test]
fn secrets_are_masked() {
    let u = "https://discord.com/api/webhooks/123/abc-DEF_9";
    assert_eq!(redact(&format!("Cannot connect ({u}) x")), "Cannot connect (…/webhooks/<redacted>) x");
    assert_eq!(redact("https://ptb.discordapp.com/api/webhooks/1/z"), "…/webhooks/<redacted>");
    assert_eq!(redact("https://hooks.slack.com/services/T/B/x 끝"), "https://hooks.slack.com/<redacted> 끝");
    assert_eq!(redact("/bot123:AA-b/get"), "/bot<redacted>/get");
    assert_eq!(redact(&format!("t 1234567:{} 끝", "a".repeat(30))), "t <redacted-token> 끝");
    assert_eq!(redact("xoxb-1-a xapp-1-b"), "xox?-<redacted> xapp-<redacted>");
    let plain = "잡 `x` 실패 12:30 bot 1234567:짧음 https://discord.com/channels/1 📊";
    assert_eq!(redact(plain), plain);
}

/// 요청 하나를 받아 적고 정한 답을 주는 서버.
fn server(answer: &'static str) -> (String, std::thread::JoinHandle<String>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/api/webhooks/1/sec\"ret", l.local_addr().unwrap());
    (url, std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let (mut got, mut b) = (vec![], [0u8; 65536]);
        loop {
            let n = s.read(&mut b).unwrap();
            got.extend_from_slice(&b[..n]);
            let text = String::from_utf8_lossy(&got).into_owned();
            if let Some((h, _)) = text.split_once("\r\n\r\n") {
                let len: usize = h.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").map(|x| x.trim().parse().unwrap())).unwrap();
                if got.len() >= h.len() + 4 + len || n == 0 { s.write_all(answer.as_bytes()).unwrap(); return text }
            }
        }
    }))
}

#[test]
fn request_and_answer_through_curl() {
    let (url, h) = server("HTTP/1.1 429 X\r\nRetry-After: 1.5\r\nContent-Length: 5\r\n\r\n{\"a\"}");
    let text = format!("따옴표 \" 역슬래시 \\ 줄\n바꿈 {}", "가".repeat(3900));
    let r = Discord { url }.say("scheduler", "error", &text);
    assert_eq!((r.code, r.wait.as_deref(), r.body.as_str()), (429, Some("1.5"), "{\"a\"}"));
    let req = h.join().unwrap();
    let (head, body) = req.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("POST /api/webhooks/1/sec") && head.contains("Content-Type: application/json"), "{head}");
    let v: Value = serde_json::from_str(body).unwrap();
    let desc = v["embeds"][0]["description"].as_str().unwrap();
    assert!(desc.starts_with("❌ [ERROR] 따옴표 \" 역슬래시 \\ 줄\n바꿈 가") && desc.ends_with("가 …(잘림)"));
    assert_eq!((desc.chars().count(), &v["username"], &v["embeds"][0]["color"]), (3900, &json!("scheduler"), &json!(0xE74C3C)));
}

#[test]
fn file_goes_with_its_text() {
    let (url, h) = server("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    let f = dir("file").join("보고.md");
    std::fs::write(&f, "# 본문\n\"표\"; 끝").unwrap();
    assert!(Discord { url }.file("auto_trader", "요약 \"a\"; b\\c\n둘째 줄", &f).ok());
    let req = h.join().unwrap();
    let part = req.split("name=\"payload_json\"").nth(1).unwrap();
    assert!(part.starts_with("\r\nContent-Type: application/json\r\n\r\n"), "{part}");
    let v: Value = serde_json::from_str(part.split("\r\n").nth(3).unwrap()).unwrap();
    assert_eq!(v, json!({"username": "auto_trader", "content": "요약 \"a\"; b\\c\n둘째 줄"}));
    assert!(req.contains("name=\"file\"; filename=\"보고.md\"") && req.contains("# 본문\n\"표\"; 끝"), "{req}");
}

#[test]
fn unreachable_is_code_zero_without_the_address() {
    let r = Discord { url: "http://127.0.0.1:1/api/webhooks/1/secret".into() }.say("a", "info", "x");
    assert!(r.code == 0 && !r.ok() && !r.body.is_empty() && !r.body.contains("secret"), "{}", r.body);
}

#[test]
fn one_transient_failure_does_not_swap_the_order() {
    use at_jobs::alerts::{flush, Post, Reply};
    use serde_json::json;
    use std::cell::RefCell;
    let d = std::env::temp_dir().join(format!("at_jobs_rev_order_{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let t = 1_766_707_200.0;
    for (name, text) in [("0000000000001_desk1_000000.json", "엔진 멈춤"), ("0000000000002_desk1_000001.json", "엔진 정상")] {
        std::fs::write(d.join(name), json!({"t": t - 5.0, "level": "warning", "text": text, "source": null}).to_string()).unwrap();
    }
    let (got, calls) = (RefCell::new(Vec::<String>::new()), RefCell::new(0));
    let post = |_: &str, _: &str, text: &str| {
        *calls.borrow_mut() += 1;
        if *calls.borrow() == 1 { return Reply { code: 503, ..Default::default() } }
        got.borrow_mut().push(text.to_string());
        Reply { code: 204, ..Default::default() }
    };
    flush(&d, t, Some(&post as Post)).unwrap();
    flush(&d, t + 60.0, Some(&post as Post)).unwrap();
    assert_eq!(*got.borrow(), ["엔진 멈춤", "엔진 정상"]);
}
