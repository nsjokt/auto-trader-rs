//! The server body: broken, large or slow requests do not kill it (design 4.1). Raw requests are sent over a socket.
use at_data::httpd::*;
use serde_json::json;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

fn small() -> Limits { Limits { head_s: 1, body_s: 1, ..Default::default() } }
fn start(l: Limits, f: impl Fn(Req) -> Resp + Send + Sync + 'static) -> u16 {
    let s = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = s.local_addr().unwrap().port();
    std::thread::spawn(move || serve(s, l, |_, p| if p == "/big" { 300 << 10 } else { 64 << 10 }, f));
    port
}
/// A server that sends the request back as it is.
fn echo(l: Limits) -> u16 {
    start(l, |q| if q.path == "/panic" { panic!("panic for the test") } else { Resp::json(200, &json!({"m": q.method, "p": q.path, "q": q.query, "h": q.headers, "n": q.body.len(), "b": String::from_utf8_lossy(&q.body[..q.body.len().min(99)])})) })
}
fn open(port: u16) -> TcpStream { let s = TcpStream::connect(("127.0.0.1", port)).unwrap(); s.set_read_timeout(Some(Duration::from_secs(20))).unwrap(); s }
fn rest(mut s: &TcpStream) -> String { let mut b = vec![]; let _ = s.read_to_end(&mut b); String::from_utf8_lossy(&b).into() }
fn raw(port: u16, req: impl AsRef<[u8]>) -> String { let mut s = open(port); s.write_all(req.as_ref()).unwrap(); rest(&s) }
fn code(r: &str) -> u16 { r.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0) }
fn get(port: u16, path: &str) -> String { raw(port, format!("GET {path} HTTP/1.1\r\nHost: t\r\n\r\n")) }

#[test]
fn head_too_big() {
    let p = echo(small());
    let head = |n: usize| { let h = "GET / HTTP/1.1\r\nHost: t\r\nX: "; format!("{h}{}\r\n\r\n", "a".repeat(n - h.len())) };
    assert_eq!(code(&raw(p, head(8 << 10))), 200);
    assert_eq!(code(&raw(p, head((8 << 10) + 1))), 431);
    assert_eq!(code(&raw(p, "a".repeat(9 << 10))), 431);      // headers that never end
    assert_eq!(code(&get(p, "/")), 200);
}

#[test]
fn body_over_cap_refused_before_read() {
    let p = echo(Limits { body_s: 30, ..small() });
    let t = Instant::now();
    assert_eq!(code(&raw(p, "POST /x HTTP/1.1\r\nContent-Length: 70000\r\n\r\n")), 413);
    assert_eq!(code(&raw(p, "POST /x HTTP/1.1\r\nContent-Length: 99999999999999999999999999\r\n\r\n")), 413);
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    let body = "b".repeat(70_000);                             // the limit differs by address. The 413 arrives unbroken even for a large body that was sent whole
    let post = |path: &str| {
        let (mut s, mut b) = (open(p), String::new());
        s.write_all(format!("POST {path} HTTP/1.1\r\nContent-Length: 70000\r\n\r\n{body}").as_bytes()).unwrap();
        s.read_to_string(&mut b).expect("if the connection is cut hard after the answer, the answer can vanish");
        b
    };
    assert_eq!(code(&post("/x")), 413);
    assert!(post("/big").contains("\"n\":70000"));
}

#[test]
fn slow_or_short_requests_give_the_worker_back() {
    let p = echo(Limits { workers: 1, ..small() });
    let t = Instant::now();
    assert_eq!(code(&raw(p, "POST /x HTTP/1.1\r\nContent-Length: 100\r\n\r\n0123456789")), 408);
    assert!((900..3000).contains(&t.elapsed().as_millis()), "{:?}", t.elapsed());
    let mut s = open(p);                                       // sent byte by byte, the socket timeout starts anew every time — it must be cut by total time
    let t = Instant::now();
    for b in "GET / HTTP/1.1\r\nHost: slow-slow-slow".bytes() { if s.write_all(&[b]).is_err() || t.elapsed() > Duration::from_secs(3) { break } std::thread::sleep(Duration::from_millis(100)) }
    assert_eq!(code(&get(p, "/")), 200);
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    let s = open(p);                                           // close without sending anything, close in the middle
    drop(s);
    let mut s = open(p);
    s.write_all(b"POST /x HTTP/1.1\r\nContent-Length: 100\r\n\r\nabc").unwrap();
    s.shutdown(Shutdown::Write).unwrap();
    assert_eq!(code(&rest(&s)), 400);
    assert_eq!(code(&get(p, "/")), 200);
}

#[test]
fn unclear_requests_are_refused() {
    let p = echo(small());
    let r = |s: &str| code(&raw(p, format!("{s}\r\n\r\n")));
    assert_eq!((r("POST /x HTTP/1.1"), r("POST /x HTTP/1.1\r\nTransfer-Encoding: chunked")), (200, 501));
    assert_eq!((r("PUT / HTTP/1.1"), r("OPTIONS /api/x HTTP/1.1")), (405, 405));
    for bad in ["", "GET", "GET /", "GET  / HTTP/1.1", "GET / HTTP/2", "get / HTTP/1.1", "GET http://a/ HTTP/1.1", "GET /%zz HTTP/1.1", "GET /%ff HTTP/1.1", "GET /a%00 HTTP/1.1", "GET /%4 HTTP/1.1", "GET / HTTP/1.1\r\nno colon", "GET / HTTP/1.1\r\n folded: x",
        "GET / HTTP/1.1\r\nHost: a\r\nHost: b", "GET / HTTP/1.1\r\nHost : a", "GET / HTTP/1.1\r\nContent-Length: -1", "GET / HTTP/1.1\r\nContent-Length: +1", "GET / HTTP/1.1\nHost: a", &format!("GET /?{} HTTP/1.1", "a=1&".repeat(33)), &format!("GET /?a={} HTTP/1.1", "b".repeat(2049))] {
        assert_eq!(r(bad), 400, "{bad:?}");
    }
    assert_eq!(code(&raw(p, b"\x00\xff\x01\x02\r\n\r\n")), 400);
    assert_eq!(code(&get(p, "/")), 200);
}

#[test]
fn queue_full_503() {
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (g, busy) = (gate.clone(), Arc::new(AtomicUsize::new(0)));
    let b = busy.clone();
    let p = start(Limits { workers: 2, queue: 3, ..small() }, move |_| { b.fetch_add(1, Ordering::SeqCst); drop(g.1.wait_while(g.0.lock().unwrap(), |open| !*open).unwrap()); Resp::json(200, &json!({})) });
    let send = || { let mut s = open(p); s.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap(); s };
    let mut held = vec![send(), send()];
    while busy.load(Ordering::SeqCst) < 2 { std::thread::sleep(Duration::from_millis(5)) }
    held.extend([send(), send(), send()]);
    let r = get(p, "/");
    assert!(code(&r) == 503 && r.contains("Retry-After: 1\r\n"), "{r}");
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    assert!(held.iter().all(|s| code(&rest(s)) == 200));       // everyone in the queue gets an answer
    assert_eq!(code(&get(p, "/")), 200);
}

#[test]
fn handler_panic_isolated() {
    let p = echo(Limits { workers: 1, ..small() });
    let r = get(p, "/panic");
    assert!(code(&r) == 500 && !r.contains("for the test"), "{r}");
    assert_eq!(code(&get(p, "/")), 200);
}

#[test]
fn one_request_per_connection() {
    let n = Arc::new(AtomicUsize::new(0));
    let k = n.clone();
    let p = start(small(), move |_| { k.fetch_add(1, Ordering::SeqCst); Resp::json(200, &json!({})) });
    let r = raw(p, "GET /1 HTTP/1.1\r\n\r\nGET /2 HTTP/1.1\r\n\r\n");
    assert!(r.contains("Connection: close\r\n") && r.matches("HTTP/1.1 ").count() == 1 && n.load(Ordering::SeqCst) == 1, "{r}");
}

#[test]
fn what_the_handler_sees_and_sends() {
    let p = echo(small());
    assert!(get(p, "/a%252e%252e/b").contains(r#""p":"/a%2e%2e/b""#));      // decoded only once
    let r = get(p, "/x+y?a=1+2&b=%EA%B0%80&c&a=3");
    assert!(r.contains(r#""p":"/x+y""#) && r.contains(r#""q":[["a","1 2"],["b","가"],["c",""],["a","3"]]"#), "{r}");
    let r = raw(p, "DELETE /d HTTP/1.1\r\nX-One:  v \r\nContent-Length: 2\r\n\r\nhi and more");
    assert!(r.contains(r#""h":[["x-one","v"],"#) && r.contains(r#""b":"hi""#), "{r}");
    let r = raw(p, "HEAD / HTTP/1.1\r\n\r\n");
    assert!(code(&r) == 200 && r.ends_with("\r\n\r\n") && !r.contains("Content-Length: 0"), "{r}");
    let f = std::env::temp_dir().join(format!("at_httpd_{}", std::process::id()));
    std::fs::write(&f, "0123456789").unwrap();
    let g = f.clone();
    let p = start(small(), move |q| Resp { status: if q.path == "/304" { 304 } else { 200 }, headers: vec![("Location", format!("/{}", q.arg("to").unwrap_or("")))], body: Body::File(if q.path == "/no" { "/no/such".into() } else { g.clone() }, 10) });
    let r = get(p, "/f?to=a%0d%0aSet-Cookie:%20x=1");
    assert!(r.contains("Content-Length: 10\r\n") && r.ends_with("\r\n\r\n0123456789") && !r.contains("\nSet-Cookie"), "{r}");      // a line break in a value does not become a header
    assert_eq!((code(&get(p, "/no")), get(p, "/304").ends_with("\r\n\r\n")), (404, true));
    std::fs::remove_file(f).unwrap();
}

/// A peer that reads a little at a time is cut off after write_s too (file or bytes).
#[test]
fn a_reader_that_trickles_cannot_hold_the_only_worker() {
    let big = std::env::temp_dir().join(format!("at_httpd_big_{}", std::process::id()));
    std::fs::File::create(&big).unwrap().set_len(64 << 20).unwrap();
    let file = big.clone();
    let port = start(Limits { workers: 1, write_s: 1, ..small() }, move |q| match q.path.as_str() {
        "/bytes" => Resp { status: 200, headers: vec![], body: Body::Bytes(vec![b'x'; 64 << 20]) },
        "/file" => Resp { status: 200, headers: vec![], body: Body::File(file.clone(), 64 << 20) },
        _ => Resp::json(200, &json!({})),
    });
    for path in ["/bytes", "/file"] {
        let mut slow = open(port);
        slow.write_all(format!("GET {path} HTTP/1.1\r\n\r\n").as_bytes()).unwrap();
        let h = std::thread::spawn(move || { let mut b = [0u8; 65536]; for _ in 0..160 { if slow.read(&mut b).unwrap_or(0) == 0 { break } std::thread::sleep(Duration::from_millis(50)) } });
        std::thread::sleep(Duration::from_millis(2500));
        let t = std::time::Instant::now();
        assert_eq!(code(&get(port, "/")), 200, "{path}");
        assert!(t.elapsed() < Duration::from_secs(3), "{path} {:?}", t.elapsed());
        h.join().unwrap();
    }
    let _ = std::fs::remove_file(big);
}
