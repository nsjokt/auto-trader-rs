//! The gate and the address table: only requests under our own name, requests caused by another site are refused, control needs the token (design 4.2).
mod common;
use at_data::httpd::{Req, Resp};
use at_web::ctx::Ctx;
use at_web::route::{all, App, Grade, Route, Weight, HEAVY_MAX, SOLO_PER_MIN};
use common::*;
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;

fn hi(_: &Ctx, _: &Req, a: &[&str]) -> Resp { Resp::json(200, &json!(a)) }
static OPEN: AtomicBool = AtomicBool::new(false);
static IN: AtomicUsize = AtomicUsize::new(0);
fn wait(_: &Ctx, _: &Req, _: &[&str]) -> Resp { IN.fetch_add(1, SeqCst); while !OPEN.load(SeqCst) { std::thread::sleep(std::time::Duration::from_millis(2)) } Resp::json(200, &json!(1)) }
fn boom(_: &Ctx, q: &Req, _: &[&str]) -> Resp { if q.arg("ok").is_none() { panic!("panic for the test") } Resp::json(200, &json!(1)) }
const fn r(method: &'static str, path: &'static str, grade: Grade, weight: Weight, call: fn(&Ctx, &Req, &[&str]) -> Resp) -> Route { Route { method, path, grade, weight, call } }
const T: &[Route] = &[
    r("GET", "/read", Grade::Read, Weight::Light, hi), r("GET", "/x/{a}/y/{b}", Grade::Read, Weight::Light, hi), r("GET", "/x/{a}/y/fixed", Grade::Read, Weight::Light, boom), r("GET", "/tail/{*}", Grade::Read, Weight::Light, hi),
    r("POST", "/read", Grade::Screen, Weight::Light, hi), r("DELETE", "/x/{a}/y/{b}", Grade::Screen, Weight::Light, hi), r("POST", "/ctl", Grade::Control, Weight::Light, hi),
    r("GET", "/heavy1", Grade::Read, Weight::Heavy, wait), r("GET", "/heavy2", Grade::Read, Weight::Heavy, wait), r("GET", "/heavyboom", Grade::Read, Weight::Heavy, boom),
    r("POST", "/solo", Grade::Read, Weight::Solo(409), wait), r("POST", "/solo2", Grade::Read, Weight::Solo(429), boom),
];
fn t(root: &Tmp) -> App { App::new(ctx(&root.0), vec![T]) }

#[test]
fn only_our_names() {
    let d = Tmp::new();
    let a = t(&d);
    let code = |h: &str| ["GET", "POST"].map(|m| a.handle(&req(&format!("{m} /read"), &[("host", h)])).status);
    for h in ["evil.example", "evil.example:8000", "127.0.0.1.evil.example", "evil-ts.net", "ts.net.evil.example", "", "[bad", "[1.2.3.4]", "a@b", "a:b", "a/b", ":80"] { assert_eq!(code(h), [421, 421], "{h}"); }
    for h in ["127.0.0.1:8000", "127.0.0.1", "localhost:8012", "[::1]:8000", "[::1]", "dashboard:8000", "mymac", "mymac.tail1234.ts.net", "MyMac.tail1234.TS.NET:80"] { assert_eq!(code(h), [200, 200], "{h}"); }
    let mut q = req("GET /read", &[]);
    q.headers.clear();
    assert_eq!(a.handle(&q).status, 400);
}

#[test]
fn writes_from_other_sites_are_refused() {
    let d = Tmp::new();
    let a = t(&d);
    let code = |m: &str, h: &[(&str, &str)]| a.handle(&req(&format!("{m} /read"), h)).status;
    let us = ("host", "127.0.0.1:8000");
    for bad in [&[us, ("origin", "http://a.example")][..], &[us, ("origin", "null")], &[us, ("origin", "")], &[us, ("referer", "http://a.example/x")], &[us, ("origin", "http://127.0.0.1:9000")], &[us, ("origin", "http://a.example"), ("referer", "http://127.0.0.1:8000/x")],
        &[us, ("origin", "http://a.example"), ("x-forwarded-host", "mymac.tail1234.ts.net")]] { assert_eq!(code("POST", bad), 403, "{bad:?}"); }
    for ok in [&[us][..], &[us, ("origin", "http://127.0.0.1:8000")], &[us, ("referer", "http://127.0.0.1:8000/app/board?x=1")], &[us, ("referer", "http://127.0.0.1:8000?x=1")], &[us, ("origin", "https://mymac.tail1234.ts.net"), ("x-forwarded-host", "mymac.tail1234.ts.net")]] { assert_eq!(code("POST", ok), 200, "{ok:?}"); }
    for h in [&[("host", "evil.example"), ("origin", "http://evil.example")][..], &[us, ("origin", "null"), ("x-forwarded-host", "")]] { assert_eq!(code("POST", h), 421, "{h:?}"); }
    assert_eq!([code("GET", &[us, ("origin", "http://a.example")]), code("HEAD", &[us, ("origin", "http://a.example")])], [200, 200]);
    assert_eq!(a.handle(&req("DELETE /x/1/y/2", &[us, ("origin", "http://a.example")])).status, 403);
}

#[test]
fn control_needs_the_token() {
    let d = Tmp::new();
    let mut a = t(&d);
    let code = |a: &App, h: &[(&str, &str)]| a.handle(&req("POST /ctl", h)).status;
    for bad in ["", "t0ken", "Bearer t0ke", "Bearer t0kenn", "Bearer t0kex", "Basic t0ken", "bearer t0ken", "Bearer  t0ken", "Bearer t0kenBearer t0ken"] { assert_eq!(code(&a, &[("authorization", bad)]), 401, "{bad}"); }
    assert_eq!([code(&a, &[]), code(&a, &[("authorization", "Bearer t0ken")])], [401, 200]);
    assert_eq!(code(&a, &[("authorization", "Bearer t0ken"), ("origin", "http://a.example")]), 403);
    assert_eq!(a.handle(&req("POST /read", &[])).status, 200);      // screen memory without a token
    a.cx.read_only = true;
    assert_eq!([code(&a, &[("authorization", "Bearer t0ken")]), a.handle(&req("POST /read", &[])).status, a.handle(&req("GET /read", &[])).status], [503, 503, 200]);
    a.cx.read_only = false;
    a.cx.token = String::new();
    assert_eq!([code(&a, &[]), code(&a, &[("authorization", "Bearer ")])], [503, 503]);
}

#[test]
fn paths_and_methods() {
    let d = Tmp::new();
    let a = t(&d);
    let go = |l: &str| { let r = a.handle(&req(l, &[])); (r.status, val(&r)) };
    assert_eq!(go("GET /x/1/y/a b"), (200, json!(["1", "a b"])));
    assert_eq!(go("GET /tail/a/b"), (200, json!(["a/b"])));
    assert_eq!(go("HEAD /read").0, 200);
    for (l, c) in [("GET /none", 404), ("GET /x//y/2", 404), ("GET /x/1/y", 404), ("GET /x/1/y/2/3", 404), ("GET /tail", 404), ("GET /read/", 404), ("GET /ctl", 405), ("DELETE /read", 405)] { assert_eq!(go(l).0, c, "{l}"); }
}

#[test]
fn heavy_and_solo_take_turns() {
    let d = Tmp::new();
    let a = Arc::new(t(&d));
    for _ in 0..HEAVY_MAX + 1 { let a = a.clone(); assert!(std::thread::spawn(move || a.handle(&req("GET /heavyboom", &[]))).join().is_err()); }      // a request that panics frees its place too
    let run = |l: &'static str| { let a = a.clone(); std::thread::spawn(move || a.handle(&req(l, &[])).status) };
    let mut on: Vec<_> = (0..HEAVY_MAX).map(|i| run(["GET /heavy1", "GET /heavy2"][i % 2])).collect();      // counted together even at different addresses
    on.push(run("POST /solo"));
    while IN.load(SeqCst) < HEAVY_MAX + 1 { std::thread::sleep(std::time::Duration::from_millis(2)) }
    let code = |l: &str| a.handle(&req(l, &[])).status;
    assert_eq!([code("GET /heavyboom?ok=1"), code("POST /solo"), code("GET /read"), code("POST /solo2?ok=1")], [503, 409, 200, 200]);
    OPEN.store(true, SeqCst);
    for t in on { assert_eq!(t.join().unwrap(), 200); }
    assert_eq!([code("GET /heavy1"), code("POST /solo")], [200, 200]);
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| code("POST /solo2")));
    for _ in 2..SOLO_PER_MIN { assert_eq!(code("POST /solo2?ok=1"), 200); }
    assert_eq!(code("POST /solo2?ok=1"), 429);
    let mut b = t(&d);
    let at = Arc::new(std::sync::Mutex::new(NOW));
    let clock = at.clone();
    b.cx.now = Box::new(move || *clock.lock().unwrap());
    for _ in 0..SOLO_PER_MIN { b.handle(&req("POST /solo2?ok=1", &[])); }
    let later = |s: f64| { *at.lock().unwrap() = NOW + s; b.handle(&req("POST /solo2?ok=1", &[])).status };
    assert_eq!([later(59.0), later(60.0)], [429, 200]);
}

#[test]
fn every_write_route_has_grade() {
    let mut seen = std::collections::HashSet::new();
    for x in all().into_iter().flatten() {
        assert!(x.method == "GET" || x.grade != Grade::Read || x.path == "/api/indicators/compute", "{} {}", x.method, x.path);
        assert!(seen.insert((x.method, x.path)), "twice: {}", x.path);
    }
    assert!(seen.len() > 5);
}

/// The proxy changes Host to 127.0.0.1 and writes the name the browser called into X-Forwarded-Host — that name must be ours too.
#[test]
fn forwarded_host_must_be_ours_too() {
    let d = Tmp::new();
    let a = t(&d);
    let us = ("host", "127.0.0.1:8000");
    let code = |m: &str, h: &[(&str, &str)]| a.handle(&req(&format!("{m} /read"), &[&[us], h].concat())).status;
    for m in ["GET", "POST"] { for bad in ["evil.example", "evil.example:8000", "", "127.0.0.1.evil.example"] { assert_eq!(code(m, &[("origin", &format!("http://{bad}")), ("x-forwarded-host", bad)]), 421, "{m} {bad}"); } }
    let ts = ("x-forwarded-host", "mymac.tail1234.ts.net");
    assert_eq!([code("GET", &[ts]), code("POST", &[ts, ("origin", "https://mymac.tail1234.ts.net")]), code("POST", &[ts, ("origin", "http://evil.example")])], [200, 200, 403]);
}

/// A browser puts Sec-Fetch-Site: cross-site on a request caused by someone else's page — so one image tag cannot make us ask the exchange over and over. Coming in by a link, and messenger or curl (no header), stay as they are.
#[test]
fn reads_started_by_another_site_are_refused() {
    let d = Tmp::new();
    let a = t(&d);
    let code = |site: &str, mode: &str| a.handle(&req("GET /read", &[("host", "127.0.0.1:8000"), ("sec-fetch-site", site), ("sec-fetch-mode", mode)])).status;
    assert_eq!([code("cross-site", "no-cors"), code("cross-site", "cors")], [403; 2]);
    assert_eq!([code("same-origin", "cors"), code("cross-site", "navigate"), code("none", "navigate"), code("same-site", "no-cors")], [200; 4]);
}
