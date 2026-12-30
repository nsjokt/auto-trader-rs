//! 작은 HTTP/1.1 서버 몸통 — 시세 서비스와 화면 서버(at-web)가 함께 쓴다. 연결마다 요청 하나, 답하면 닫는다(한가한 연결이 일하는 스레드를 붙들지 않게).
use at_runtime::data::Res;
use serde_json::{json, Value};
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Shutdown, TcpListener, TcpStream};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_ARGS: usize = 32;
const MAX_ARG: usize = 2048;

/// head = 요청 줄 + 머리말 바이트, head_s·body_s = 다 읽을 때까지, write_s = 한 번 쓰기, queue = 일하는 스레드를 기다리는 줄. 본문 상한은 주소마다 달라 serve 의 body_cap 이 정한다.
#[derive(Clone, Debug)]
pub struct Limits { pub head: usize, pub head_s: u64, pub body_s: u64, pub write_s: u64, pub workers: usize, pub queue: usize }
impl Default for Limits { fn default() -> Self { Limits { head: 8 << 10, head_s: 5, body_s: 10, write_s: 30, workers: 16, queue: 64 } } }

/// path = 퍼센트를 한 번만 푼 것, headers = 소문자 이름.
#[derive(Clone, Debug)]
pub struct Req { pub method: String, pub path: String, pub query: Vec<(String, String)>, pub headers: Vec<(String, String)>, pub body: Vec<u8>, pub peer: IpAddr }
impl Req {
    pub fn arg(&self, name: &str) -> Option<&str> { self.query.iter().find(|x| x.0 == name).map(|x| x.1.as_str()) }
    pub fn header(&self, name: &str) -> Option<&str> { self.headers.iter().find(|x| x.0 == name).map(|x| x.1.as_str()) }
}

pub enum Body { Bytes(Vec<u8>), File(PathBuf, u64) }
pub struct Resp { pub status: u16, pub headers: Vec<(&'static str, String)>, pub body: Body }
impl Resp {
    pub fn json(status: u16, v: &Value) -> Self { Resp { status, headers: vec![("Content-Type", "application/json".into())], body: Body::Bytes(v.to_string().into_bytes()) } }
    pub fn error(status: u16, why: &str) -> Self { Self::json(status, &json!({"error": why})) }
}

fn reason(s: u16) -> &'static str {
    match s {
        200 => "OK", 204 => "No Content", 302 => "Found", 304 => "Not Modified", 307 => "Temporary Redirect", 400 => "Bad Request", 401 => "Unauthorized", 403 => "Forbidden", 404 => "Not Found", 405 => "Method Not Allowed",
        408 => "Request Timeout", 409 => "Conflict", 411 => "Length Required", 413 => "Content Too Large", 421 => "Misdirected Request", 429 => "Too Many Requests", 431 => "Request Header Fields Too Large",
        500 => "Internal Server Error", 501 => "Not Implemented", 502 => "Bad Gateway", 503 => "Service Unavailable", _ => "-",
    }
}

/// 이 연결을 받아 끝없이 돈다(부른 스레드가 받는 스레드가 된다). body_cap(메서드, 경로) = 본문 상한 바이트. handle 이 패닉하면 그 요청만 500.
pub fn serve(listener: TcpListener, limits: Limits, body_cap: impl Fn(&str, &str) -> usize + Send + Sync + 'static, handle: impl Fn(Req) -> Resp + Send + Sync + 'static) -> Res<()> {
    let (tx, rx) = mpsc::sync_channel::<TcpStream>(limits.queue);
    let (rx, job) = (Arc::new(Mutex::new(rx)), Arc::new((limits.clone(), body_cap, handle)));
    for i in 0..limits.workers {
        let (rx, job) = (rx.clone(), job.clone());
        std::thread::Builder::new().name(format!("http-{i}")).spawn(move || loop {
            let next = rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
            let Ok(s) = next else { return };
            let _ = catch_unwind(AssertUnwindSafe(|| one(&s, &job.0, &job.1, &job.2)));      // 스레드가 죽으면 줄이 영영 안 빠진다. 패닉 까닭은 Rust 가 표준 오류에 적는다
        }).map_err(|e| format!("http thread: {e}"))?;
    }
    let mut bad = None;      // 같은 까닭은 한 번만 적는다
    for s in listener.incoming() {
        match s {
            Ok(s) => if let Err(mpsc::TrySendError::Full(s)) = tx.try_send(s) {
                let mut r = Resp::error(503, "too many requests waiting");
                r.headers.push(("Retry-After", "1".into()));
                send(&s, 1, false, r);
                linger(&s, 50);      // shortcut: 받는 스레드가 직접 거절한다(거절 하나에 최대 0.05초), 바깥에 여는 서버가 되면 거절 스레드를 따로 둔다
            },
            Err(e) => { if bad.replace(e.kind()) != Some(e.kind()) { eprintln!("accepting a connection failed: {e}") } std::thread::sleep(Duration::from_millis(100)) }      // limit of open files and the like — looping without a pause would use the whole CPU
        }
    }
    Ok(())
}

fn one(s: &TcpStream, l: &Limits, body_cap: &impl Fn(&str, &str) -> usize, handle: &impl Fn(Req) -> Resp) {
    let (r, head_only) = match read(s, l, body_cap) {
        Ok(None) => return,      // 아무것도 보내지 않고 닫은 연결
        Ok(Some(q)) => { let h = q.method == "HEAD"; (catch_unwind(AssertUnwindSafe(|| handle(q))).unwrap_or_else(|_| Resp::error(500, "server error")), h) }
        Err((code, why)) => { let mut r = Resp::error(code, why); if code == 405 { r.headers.push(("Allow", "GET, HEAD, POST, DELETE".into())) } (r, false) }
    };
    send(s, l.write_s, head_only, r);
    linger(s, 500);
}

type Refuse = (u16, &'static str);

/// 끝 시각까지만 읽는다 — 소켓 시간 제한은 한 바이트마다 다시 시작해서 느리게 보내는 쪽을 못 막는다.
fn some(mut s: &TcpStream, buf: &mut [u8], until: Instant) -> Result<usize, Refuse> {
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() { return Err((408, "the request was not sent in full")) }
        let _ = s.set_read_timeout(Some(left));      // 끊긴 연결에서만 실패한다 — 바로 아래 읽기가 알아챈다
        match s.read(buf) {
            Ok(n) => return Ok(n),
            Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => return Ok(0),      // 상대가 끊음 = 더 올 것이 없음. 덜 온 요청은 부르는 쪽이 400 으로 답한다
        }
    }
}

fn read(s: &TcpStream, l: &Limits, body_cap: &impl Fn(&str, &str) -> usize) -> Result<Option<Req>, Refuse> {
    let secs = |n| Instant::now() + Duration::from_secs(n);
    let (mut got, mut buf, until) = (vec![], [0u8; 4096], secs(l.head_s));
    let end = loop {
        let find = got.windows(4).position(|w| w == b"\r\n\r\n");
        if find.unwrap_or(got.len().saturating_sub(3)) > l.head { return Err((431, "request header too large")) }
        if let Some(i) = find { break i }
        match some(s, &mut buf, until)? { 0 if got.is_empty() => return Ok(None), 0 => return Err((400, "the request broke off in the middle")), n => got.extend_from_slice(&buf[..n]) }
    };
    let mut body = got.split_off(end + 4);
    let mut q = parse(&got[..end]).ok_or((400, "broken request"))?;
    q.peer = s.peer_addr().map_or(q.peer, |a| a.ip());
    if !["GET", "HEAD", "POST", "DELETE"].contains(&q.method.as_str()) { return Err((405, "no such method")) }
    if q.header("transfer-encoding").is_some() { return Err((501, "a body sent in chunks is not taken")) }
    let n = match q.header("content-length") {
        Some(v) if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) => v.parse().unwrap_or(usize::MAX),
        Some(_) => return Err((400, "odd Content-Length")),
        None => 0,
    };
    if n > body_cap(&q.method, &q.path) { return Err((413, "body too large")) }
    let until = secs(l.body_s);
    while body.len() < n { match some(s, &mut buf, until)? { 0 => return Err((400, "the body broke off in the middle")), k => body.extend_from_slice(&buf[..k]) } }
    body.truncate(n);
    q.body = body;
    Ok(Some(q))
}

/// 요청 줄과 머리말. 조금이라도 어긋나면 None — 두 가지로 읽힐 수 있는 요청(같은 Host 둘, 이어진 줄)은 받지 않는다.
fn parse(head: &[u8]) -> Option<Req> {
    let head = std::str::from_utf8(head).ok()?;
    if head.chars().any(|c| c.is_control() && !"\r\n\t".contains(c)) { return None }
    let mut lines = head.split("\r\n");
    let line: Vec<&str> = lines.next()?.split(' ').collect();
    let [method, target, "HTTP/1.1" | "HTTP/1.0"] = line[..] else { return None };
    if method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase()) || !target.starts_with('/') { return None }
    let mut headers: Vec<(String, String)> = vec![];
    for l in lines {
        let (k, v) = l.split_once(':')?;
        if k.is_empty() || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) || v.contains(['\r', '\n']) { return None }
        let k = k.to_ascii_lowercase();
        if ["host", "content-length", "origin", "authorization"].contains(&k.as_str()) && headers.iter().any(|h| h.0 == k) { return None }
        headers.push((k, v.trim().into()));
    }
    let (path, args) = target.split_once('?').unwrap_or((target, ""));
    let query = args.split('&').filter(|a| !a.is_empty()).map(|a| { let (k, v) = a.split_once('=').unwrap_or((a, "")); Some((unescape(k, true)?, unescape(v, true)?)) }).collect::<Option<Vec<_>>>()?;
    if query.len() > MAX_ARGS || query.iter().any(|(k, v)| k.len().max(v.len()) > MAX_ARG) { return None }
    let path = unescape(path, false).filter(|p| !p.chars().any(char::is_control))?;
    Some(Req { method: method.into(), path, query, headers, body: vec![], peer: IpAddr::from([0, 0, 0, 0]) })
}

/// 퍼센트 풀기 한 번. 두 번 풀면 %252e%252e 가 경로 검사를 지나친 뒤 .. 이 된다.
fn unescape(s: &str, plus: bool) -> Option<String> {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::with_capacity(s.len()), 0);
    while i < b.len() {
        match b[i] {
            b'%' => { let h = |c: Option<&u8>| (*c? as char).to_digit(16); out.push((h(b.get(i + 1))? * 16 + h(b.get(i + 2))?) as u8); i += 2 }
            b'+' if plus => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// 답 보내기. 받는 쪽이 먼저 끊은 것은 오류가 아니다.
fn send(s: &TcpStream, write_s: u64, head_only: bool, mut r: Resp) {
    let until = Instant::now() + Duration::from_secs(write_s);
    let mut file = None;
    if let Body::File(p, _) = &r.body { match std::fs::File::open(p) { Ok(f) => file = Some(f), Err(e) if e.kind() == ErrorKind::NotFound => r = Resp::error(404, "none"), Err(e) => { eprintln!("{}: {e}", p.display()); r = Resp::error(500, "could not open the file") } } }
    let len = match &r.body { Body::Bytes(b) => b.len() as u64, Body::File(_, n) => *n };
    let mut h = format!("HTTP/1.1 {} {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n", r.status, reason(r.status));
    if ![204, 304].contains(&r.status) { h += &format!("Content-Length: {len}\r\n") }
    for (k, v) in &r.headers { h += &format!("{k}: {}\r\n", v.replace(|c: char| c.is_control(), "")) }      // 값에 줄바꿈이 섞이면 머리말을 지어 넣을 수 있다
    h += "\r\n";
    if !all(s, h.as_bytes(), until) || head_only || [204, 304].contains(&r.status) { return }
    match (&r.body, file) {
        (Body::Bytes(b), _) => { all(s, b, until); }
        (Body::File(..), Some(f)) => { let (mut f, mut buf) = (f.take(len), [0u8; 16 << 10]); while matches!(f.read(&mut buf), Ok(n) if n > 0 && all(s, &buf[..n], until)) {} }
        _ => {}
    }
}

/// until 까지 모두 보낸다. 소켓 시간 제한만으로는 조금씩만 읽는 상대가 쓸 때마다 시간을 새로 받아 스레드를 끝없이 붙든다. 작게 나누는 까닭 = 큰 쓰기 하나 안에서도 자리가 날 때마다 시간이 새로 간다.
fn all(mut s: &TcpStream, b: &[u8], until: Instant) -> bool {
    b.chunks(16 << 10).all(|mut c| {
        while !c.is_empty() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || s.set_write_timeout(Some(left)).is_err() { return false }
            match s.write(c) { Ok(n) if n > 0 => c = &c[n..], Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {} _ => return false }
        }
        true
    })
}

/// 받지 않은 바이트를 남기고 닫으면 운영체제가 연결을 끊어 버려 답(413·503)이 받는 쪽에 닿기 전에 사라진다 — 쓰기를 닫고 상대가 닫을 때까지 잠깐 읽어 버린다.
fn linger(s: &TcpStream, ms: u64) {
    let _ = s.shutdown(Shutdown::Write);      // 이미 끊긴 연결
    let (until, mut buf) = (Instant::now() + Duration::from_millis(ms), [0u8; 4096]);
    while matches!(some(s, &mut buf, until), Ok(n) if n > 0) {}
}
