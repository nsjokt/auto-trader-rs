//! 라이브 호가·현재가 — 시세 서비스(at-data serve 의 /book·/price)에서 받는다. 서비스가 끊겼을 때만 거래소에서 직접(direct.rs, --direct true).
//! 둘 다 안 되거나 값이 이상하면 오류: 부르는 쪽은 진입을 안 하고, 감시는 다음 틱에 다시 본다.
use crate::direct::{self, Fetch};
use at_core::fill::Level;
use serde_json::Value;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

pub type Res<T> = Result<T, String>;
const TIMEOUT: Duration = Duration::from_secs(12);      // 전체 한도 — 서비스 쪽 거래소 시간 초과(ccxt 10초)보다 길게
const MAX_BODY: usize = 1 << 20;
const RETRY: Duration = Duration::from_secs(30);        // 끊긴 서비스를 다시 두드리는 간격 — 요청마다 시간 초과를 기다리면 손절 감시가 그만큼 늦는다
const FX_KEEP: Duration = Duration::from_secs(300);      // 직접 받은 환율(시세 서비스와 같은 5분)

const LIMITED_S: u64 = 60;                               // 직접 물었다가 막힌 거래소를 쉬게 하는 시간(시세 서비스의 문과 같다)

pub struct Quotes { pub held: RefCell<HashSet<String>>, pub gap: Duration, open: Cell<bool>, opened: Cell<Option<Instant>>, seen: RefCell<HashMap<String, Box<dyn Any + Send>>>, limited: RefCell<HashMap<String, Instant>>, host: String, direct: Option<Fetch>, pub down: Cell<Option<Instant>>, tried: Cell<Option<Instant>>, fx: Cell<Option<(Instant, f64)>> }      // held = 지금 보유한 종목 · gap = 막힌 거래소에 보유 종목을 직접 묻는 간격 · open = 이번 바퀴에 물어도 되나 · opened = 마지막으로 그렇게 물은 바퀴의 때 · seen = 이번 바퀴에 받은 답 · limited = 직접 묻다 막힌 때 · down = 끊긴 때 · tried = 마지막으로 두드려 실패한 때

impl Quotes {
    /// base = "http://marketdata:8090"
    pub fn new(base: &str) -> Self { Quotes { held: Default::default(), gap: RETRY, open: Cell::new(true), opened: Cell::new(None), seen: Default::default(), limited: Default::default(), host: base.trim_start_matches("http://").trim_end_matches('/').to_string(), direct: None, down: Cell::new(None), tried: Cell::new(None), fx: Cell::new(None) } }
    pub fn with_direct(mut self, f: Fetch) -> Self { self.direct = Some(f); self }
    /// 시세 서비스가 끊긴 지 몇 초(응답이 오면 0). 오래 끊기면 새 진입을 막는다(live.rs) — 봉도 같이 안 온다.
    pub fn down_s(&self) -> f64 { self.down.get().map_or(0.0, |t| t.elapsed().as_secs_f64()) }

    /// 한 바퀴(감시 또는 봉 판단)의 시작: 지금 보유한 종목을 알린다. 반환 = 이번 바퀴를 돌까. false = 거래소가 막은 동안이고 앞 바퀴가 물은 지 30초가 안 됐다 → 아무것도 보지 말고 쉰다.
    /// must = 미룰 수 없는 바퀴(봉 마감 판단)라 간격과 상관없이 돈다.
    #[must_use]
    pub fn round(&self, held: impl Iterator<Item = String>, must: bool) -> bool {
        *self.held.borrow_mut() = held.collect();
        self.seen.borrow_mut().clear();
        self.open.set(must || self.opened.get().is_none_or(|t| t.elapsed() >= self.gap));
        self.open.get()
    }

    /// 살아 있는지만 묻는다. 직접 받는 길이 없으면 안 묻는다 — 끊긴 동안 요청마다 시간 초과를 기다리게 된다.
    pub fn pulse(&self) { if self.direct.is_some() { let _ = self.get("/health"); } }      // 끊김은 get 이 down 에 적는다

    /// 끊긴 것으로 알고 있으면 30초를 기다리지 않고 지금 두드린다(봉 판단 직전에만).
    pub fn look(&self) { if self.down.get().is_some() { self.tried.set(None); self.pulse() } }

    /// 시세 서비스 먼저. 안 되면(끊김·거래소 조회 실패·이상한 값) 직접. 서비스가 거절한 종목(404)은 직접 묻지 않는다.
    /// 거래소가 "그만 물으라"고 막은 동안에는 보유 종목만 30초에 한 번(12-27 사용자 결정 32) — 같은 IP 로 계속 물으면 차단이 길어지고, 아주 끊으면 손절을 못 본다.
    /// 묻는 때 = 판단하는 때: 도는 바퀴는 필요한 것을 모두 묻고, 그 사이에는 판단도 쉰다(live.rs). 판단은 도는데 묻기만 막으면 어떤 값이 빠진 채 판단·정산한다(검수 12~15 가 네 번 다른 값으로 같은 일).
    /// 같은 바퀴에 같은 것을 또 물으면 그 답을 준다.
    fn or<T: Clone + Send + 'static>(&self, what: &str, id: &str, svc: impl FnOnce() -> Res<T>, direct: impl FnOnce(Fetch) -> Res<T>) -> Res<T> {
        match (svc(), self.direct) {
            (Err(e), Some(f)) if !e.contains(": 404 ") => {
                let venue = id.split(':').next().unwrap_or("").to_string();
                if limited(&e) || self.limited.borrow().get(&venue).is_some_and(|t| t.elapsed().as_secs() < LIMITED_S) {
                    if !self.held.borrow().iter().any(|h| h == id || id.is_empty()) {      // id 없음 = 환율: 보유가 있으면 닫는 데 필요하다
                        return Err(format!("{e} · while the exchange blocks us, symbols that are not held are not asked for directly")) }
                    let key = format!("{what} {id}");
                    if let Some(r) = self.seen.borrow().get(&key).and_then(|x| x.downcast_ref::<Res<T>>()) { return r.clone() }
                    if !self.open.get() { return Err(format!("{e} · while the exchange blocks us, direct questions only once every {} s", self.gap.as_secs())) }
                    if self.seen.borrow().is_empty() { self.opened.set(Some(Instant::now())) }
                    let r = self.straight(&venue, &e, direct(f));
                    self.seen.borrow_mut().insert(key, Box::new(r.clone()));
                    return r
                }
                self.straight(&venue, &e, direct(f))
            }
            (r, _) => r,
        }
    }

    /// 직접 물은 답: 막혔으면 그 거래소를 쉬게 한다.
    fn straight<T>(&self, venue: &str, e: &str, r: Res<T>) -> Res<T> {
        r.map_err(|d| { if limited(&d) { self.limited.borrow_mut().insert(venue.into(), Instant::now()); } format!("{e} · direct failed too: {d}") })
    }

    fn get(&self, path: &str) -> Res<Value> {
        if self.direct.is_some() && self.tried.get().is_some_and(|t| t.elapsed() < RETRY) { return Err(format!("market data service down for {:.0} s", self.down_s())) }
        let r = self.ask(path);
        let cut = r.as_ref().is_err_and(|e| !e.1);
        if cut && self.down.get().is_none() { eprintln!("market data service down: {}", r.as_ref().unwrap_err().0); self.down.set(Some(Instant::now())) }
        if !cut && self.down.get().is_some() { eprintln!("market data service is back (after {:.0} s)", self.down_s()); self.down.set(None) }
        self.tried.set(cut.then(Instant::now));
        r.map_err(|e| e.0)
    }

    /// 오류의 둘째 칸 = 서비스가 대답은 했다(거절·거래소 조회 실패). false = 끊김·시간 초과.
    fn ask(&self, path: &str) -> Result<Value, (String, bool)> {
        let (code, body) = self.raw(path).map_err(|e| (e, false))?;
        if code != 200 { return Err((format!("market data service {path}: {code} {}", String::from_utf8_lossy(&body[..body.len().min(200)])), true)) }
        serde_json::from_slice(&body).map_err(|x| (format!("market data service {path}: {x}"), true))
    }

    fn raw(&self, path: &str) -> Res<(u16, Vec<u8>)> {
        let end = Instant::now() + TIMEOUT;
        let e = |x: std::io::Error| format!("market data service {}{path}: {x}", self.host);
        let addr = self.host.to_socket_addrs().map_err(e)?.next().ok_or_else(|| format!("no address for the market data service {}", self.host))?;
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(e)?;
        s.set_write_timeout(Some(Duration::from_secs(3))).map_err(e)?;
        s.write_all(format!("GET {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", self.host).as_bytes()).map_err(e)?;
        let (mut buf, mut b) = (vec![], [0u8; 16384]);
        loop {
            if let Some(r) = parse(&buf)? { return Ok(r) }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() { return Err(format!("market data service {path}: no answer in time")) }
            s.set_read_timeout(Some(left)).map_err(e)?;
            let n = s.read(&mut b).map_err(e)?;
            if n == 0 { return Err(format!("market data service {path}: the answer broke off ({} bytes)", buf.len())) }
            buf.extend_from_slice(&b[..n]);
            if buf.len() > MAX_BODY { return Err(format!("market data service {path}: answer too large")) }
        }
    }

    /// (매수 호가 내림차순, 매도 호가 오름차순). 한쪽이 비어 있으면 빈 채로 — 엔진의 거래 가능 확인이 막는다.
    pub fn book(&self, inst_id: &str) -> Res<(Vec<Level>, Vec<Level>)> { self.or("book", inst_id, || self.svc_book(inst_id), |f| direct::book(f, inst_id)) }
    fn svc_book(&self, inst_id: &str) -> Res<(Vec<Level>, Vec<Level>)> {
        let v = self.get(&format!("/book?inst_id={inst_id}&depth=20"))?;
        direct::sides(&v, 1.0).ok_or_else(|| format!("{inst_id} odd order book shape"))
    }

    pub fn price(&self, inst_id: &str) -> Res<f64> { self.or("price", inst_id, || self.svc_price(inst_id), |f| direct::price(f, inst_id)) }
    fn svc_price(&self, inst_id: &str) -> Res<f64> {
        let v = self.get(&format!("/price?inst_id={inst_id}"))?;
        v["px"].as_f64().filter(|p| *p > 0.0).ok_or_else(|| format!("{inst_id} odd price: {v}"))
    }
}

impl Quotes {
    /// 달러/원 환율. 0 이하·이상한 값·고정값(모든 출처 실패) = 오류(그 틱은 판단하지 않는다).
    pub fn fx(&self) -> Res<f64> {
        let kept = || self.fx.get().filter(|x| x.0.elapsed() < FX_KEEP).map(|x| x.1);
        self.or("fx", "", || self.svc_fx(), |f| {
            if let Some(r) = kept() { return Ok(r) }
            let r = direct::fx(f)?;
            self.fx.set(Some((Instant::now(), r)));
            Ok(r)
        }).or_else(|e| kept().ok_or(e))
    }
    fn svc_fx(&self) -> Res<f64> {
        let v = self.get("/fx")?;
        if v["source"] == "constant" { return Err("every exchange-rate source failed (fixed value) — no decision".into()) }
        v["rate"].as_f64().filter(|r| direct::won(*r)).ok_or_else(|| format!("odd exchange rate {}", v["rate"]))
    }
    /// 무기한 펀딩 정산 이력(start ≤ 시각 ≤ end, 오래된 것부터).
    pub fn funding(&self, inst_id: &str, start: i64, end: i64) -> Res<Vec<(i64, f64)>> { self.or(&format!("funding {start} {end}"), inst_id, || self.svc_funding(inst_id, start, end), |f| direct::funding(f, inst_id, start, end)) }
    fn svc_funding(&self, inst_id: &str, start: i64, end: i64) -> Res<Vec<(i64, f64)>> {
        let v = self.get(&format!("/funding?inst_id={inst_id}&start={start}&end={end}"))?;
        let bad = || format!("{inst_id} odd funding history shape");
        let e = v["events"].as_array().ok_or_else(bad)?.iter().map(|x| Ok((x[0].as_i64().ok_or_else(bad)?, x[1].as_f64().ok_or_else(bad)?))).collect::<Res<Vec<_>>>()?;
        direct::settled(inst_id, e, start, end)
    }
}

/// Is this error an exchange saying we ask too much: the door of the market data service is resting (door.rs), or the exchange's 429, 418 or OKX 50011.
fn limited(e: &str) -> bool { ["쉬는 중(", "resting (", "HTTP 429", "HTTP 418", "error: 429", "error: 418", "\"50011"].iter().any(|k| e.contains(k)) }

/// 다 왔으면 (상태, 본문). uvicorn JSON 응답은 항상 Content-Length 를 준다 — 없으면 오류(조각 전송은 다루지 않는다).
fn parse(buf: &[u8]) -> Res<Option<(u16, Vec<u8>)>> {
    let Some(h) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { return Ok(None) };
    let head = String::from_utf8_lossy(&buf[..h]).to_ascii_lowercase();
    let code = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or("odd HTTP status line")?;
    let n: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|x| x.trim().parse().ok()).ok_or("no Content-Length")?;
    if n > MAX_BODY { return Err("answer too large".into()) }
    Ok(buf.get(h + 4..h + 4 + n).map(|b| (code, b.to_vec())))
}
